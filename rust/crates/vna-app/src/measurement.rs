//! The measurement overlay reads the same live grid as the plot.
use vna_core::{
    app::{AppState, PlotHooks, props_mode},
    fmt,
    measure::{self, Measure},
    plot,
    storage::H4_POINTS,
};

pub struct Measurements(pub(crate) Measure);
impl Measurements {
    pub const fn new() -> Self {
        Self(Measure::new())
    }
    pub(crate) fn mode<const N: usize>(
        &mut self,
        state: &mut AppState<N>,
        plot: &mut impl PlotHooks,
        mode: u8,
    ) {
        self.0.set_mode(
            &mut View::Edit(state, &mut |s, m, i| s.set_marker_index(plot, m, i.into())),
            mode,
        );
    }
}
impl Default for Measurements {
    fn default() -> Self {
        Self::new()
    }
}
enum View<'a, const N: usize> {
    Read(&'a AppState<N>),
    Edit(
        &'a mut AppState<N>,
        &'a mut dyn FnMut(&mut AppState<N>, i8, u16),
    ),
}
impl<const N: usize> View<'_, N> {
    fn state(&self) -> &AppState<N> {
        match self {
            Self::Read(s) => s,
            Self::Edit(s, _) => s,
        }
    }
}
impl<const N: usize> measure::Instrument for View<'_, N> {
    fn measure_mode(&self) -> u8 {
        self.state().props.measurement
    }
    fn set_measure_mode(&mut self, mode: u8) {
        if let Self::Edit(state, _) = self {
            state.props.measurement = mode;
        }
    }
    fn time_domain(&self) -> bool {
        self.state().props.mode & props_mode::DOMAIN_MODE == props_mode::DOMAIN_TIME
    }
    fn sweep_points(&self) -> u16 {
        self.state().props.sweep_points
    }
    fn sweep_range(&self) -> (u32, u32) {
        let p = &self.state().props;
        (p.sweep_start, p.sweep_stop)
    }
    fn frequency(&self, index: u16) -> u32 {
        self.state().frequency(index)
    }
    fn frequency_step(&self) -> u32 {
        self.state().frequency_step()
    }
    fn sample(&self, channel: usize, index: u16) -> [f32; 2] {
        self.state()
            .measured
            .get(channel)
            .and_then(|row| row.get(usize::from(index)))
            .copied()
            .unwrap_or([0.0; 2])
    }
    fn active_marker(&self) -> i8 {
        self.state().props.active_marker
    }
    fn marker_index(&self, marker: i8) -> u16 {
        self.state()
            .props
            .markers
            .get(marker as usize)
            .map_or(0, |m| m.index)
    }
    fn marker_frequency(&self, marker: i8) -> u32 {
        self.state().marker_frequency(marker.into())
    }
    fn set_marker_index(&mut self, marker: i8, index: u16) {
        if let Self::Edit(s, move_marker) = self {
            move_marker(s, marker, index);
        }
    }
    fn measure_resistance(&self) -> f32 {
        self.state().config.measurement_resistance
    }
    fn velocity_factor(&self) -> u8 {
        self.state().props.velocity_factor
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use measure::Instrument;

    #[test]
    fn lookups_outside_the_capture_have_no_sample() {
        let mut state = AppState::<2>::zeroed();
        state.measured[1][1] = [0.25, -0.5];
        let view = View::Read(&state);
        assert_eq!(view.sample(1, 1), [0.25, -0.5]);
        assert_eq!(view.sample(1, 2), [0.0; 2]);
        assert_eq!(view.sample(2, 0), [0.0; 2]);
    }
}

struct Text<'a>(&'a mut dyn plot::CellText);
impl measure::CellText for Text<'_> {
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[fmt::Arg<'_>]) {
        self.0.print(x, y, pattern, args);
    }
}
fn board<const N: usize>() -> &'static measure::Board {
    if N == H4_POINTS {
        &measure::Board::H4
    } else {
        &measure::Board::H
    }
}
impl<const N: usize> plot::Overlay<N> for Measurements {
    fn set_flag(&mut self, flag: u8) {
        self.0.set_flag(flag);
    }
    #[inline(never)]
    fn prepare<P: PlotHooks>(
        &mut self,
        state: &mut AppState<N>,
        plot: &mut P,
    ) -> Option<plot::Invalidation> {
        let board = board::<N>();
        let change = self.0.prepare(
            &mut View::Edit(state, &mut |s, m, i| s.set_marker_index(plot, m, i.into())),
            board,
        );
        let [x0, y0, x1, y1] = change.area(&board.layout)?;
        Some(plot::Invalidation {
            x0,
            y0,
            x1,
            y1,
            markers: change.markers,
        })
    }
    #[inline(never)]
    fn draw(&mut self, state: &AppState<N>, text: &mut dyn plot::CellText, x0: i32, y0: i32) {
        self.0
            .draw(&View::Read(state), &mut Text(text), board::<N>(), x0, y0);
    }
}
