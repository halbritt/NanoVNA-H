//! Text and icons drawn directly on the screen: the frequency line, the
//! calibration status and the battery (plot.c:1656–1778).

use super::board::Board;
use super::seam::{Arg, Platform, Rect, Screen, System};
use super::value::{distance_of_index, time_of_index};
use super::{Plot, color, decimal};
use crate::app::{AppState, LM_FREQ_0, LM_FREQ_1, Stimulus, props_mode};
use crate::cal;

/// Calibration status rows start here, in the left margin.
const CAL_Y: u16 = 100;
const BATTERY_WARNING: i16 = 3400;

impl<Bd: Board, P: Platform, const N: usize> Plot<Bd, P, N> {
    /// `lcd_printf` in the small font. The longest line, a frequency label,
    /// has 25 bytes.
    fn screen_print<S: Screen>(
        &self,
        state: &AppState<N>,
        screen: &mut S,
        x: i32,
        pattern: &[u8],
        args: &[Arg<'_>],
    ) {
        let mut line = [0; 40];
        let length = P::format_buf(&mut line, pattern, args, decimal(state));
        screen.small_text(
            x as u16,
            Bd::FREQUENCIES_Y as u16,
            line.get(..length).unwrap_or(&[]),
            self.pen,
            state.config.palette[color::BACKGROUND],
        );
    }

    /// `draw_freq_label`.
    fn frequency_label<S: Screen>(
        &self,
        state: &AppState<N>,
        screen: &mut S,
        x: i32,
        lever: u8,
        label: &[u8],
        kind: Stimulus,
    ) {
        let mark = if state.config.lever_mode == lever {
            0x18
        } else {
            b' '
        };
        let args = [
            Arg::Char(mark),
            Arg::Str(label),
            Arg::Unsigned(state.sweep_frequency(kind)),
        ];
        self.screen_print(state, screen, x, b"%c%s %15qHz", &args);
    }

    /// `draw_frequencies`: the line below the plot.
    #[inline(never)]
    pub(super) fn draw_frequencies<S: Screen>(&mut self, state: &AppState<N>, screen: &mut S) {
        let palette = &state.config.palette;
        self.pen = palette[color::FOREGROUND];
        let below = Rect {
            x: 0,
            y: (Bd::HEIGHT + 1) as u16,
            w: Bd::LCD_WIDTH as u16,
            h: (Bd::LCD_HEIGHT - Bd::HEIGHT - 1) as u16,
        };
        screen.fill(below, palette[color::BACKGROUND]);
        let sweep = &state.props.sweep();
        let (left, right) = (Bd::OFFSET_X, Bd::FREQUENCIES_X2);
        if state.props.mode & props_mode::DOMAIN_MODE == props_mode::DOMAIN_FREQ {
            if sweep.start == sweep.stop {
                self.frequency_label(state, screen, left, LM_FREQ_0, b"CW", Stimulus::Cw);
            } else if state.props.mode & props_mode::TD_CENTER_SPAN == 0 {
                self.frequency_label(state, screen, left, LM_FREQ_0, b"START", Stimulus::Start);
                self.frequency_label(state, screen, right, LM_FREQ_1, b"STOP", Stimulus::Stop);
            } else {
                self.frequency_label(state, screen, left, LM_FREQ_0, b"CENTER", Stimulus::Center);
                self.frequency_label(state, screen, right, LM_FREQ_1, b"SPAN", Stimulus::Span);
            }
        } else {
            let velocity = state.props.velocity_factor;
            let args = [Arg::Signed(i32::from(velocity))];
            self.screen_print(state, screen, left, b"START 0s    VF = %d%%", &args);
            let last = i32::from(sweep.points) - 1;
            let args = [
                Arg::Float(time_of_index::<Bd>(last, sweep)),
                Arg::Float(distance_of_index::<Bd>(last, sweep, velocity)),
            ];
            self.screen_print(state, screen, right, b"STOP %Fs (%Fm)", &args);
        }
        self.pen = palette[color::BANDWIDTH_TEXT];
        let args = [
            Arg::Unsigned(AppState::<N>::bandwidth_frequency(state.config.bandwidth)),
            Arg::Unsigned(u32::from(sweep.points)),
        ];
        self.screen_print(state, screen, Bd::FREQUENCIES_X3, b"BW:%uHz %up", &args);
    }

    /// `draw_cal_status`: the column of letters at the left.
    #[inline(never)]
    pub(super) fn draw_cal_status<E: Screen + System>(&mut self, state: &AppState<N>, env: &mut E) {
        let palette = &state.config.palette;
        let background = palette[color::BACKGROUND];
        let mut ink = palette[color::CAL_DISABLED];
        let panel = Rect {
            x: 0,
            y: CAL_Y,
            w: Bd::OFFSET_X as u16,
            h: (10 * Bd::SMALL_LINE) as u16,
        };
        env.fill(panel, background);
        let status = state.props.calibration_status;
        let applied = status & cal::APPLY != 0;
        let mut y = CAL_Y;
        if applied {
            let last = env.last_save_slot();
            let slot = if last == u16::MAX {
                b'*'
            } else {
                b'0'.wrapping_add(last as u8)
            };
            let (letter, index) = if status & cal::INTERPOLATED != 0 {
                (b'c', color::CAL_INTERPOLATED)
            } else {
                (b'C', color::FOREGROUND)
            };
            env.small_text(0, y, &[letter, slot], color::of(palette, index), background);
            ink = palette[color::FOREGROUND];
        }
        // Each present error term adds its letter.
        const TERMS: [(u8, u16); 9] = [
            (b'O', cal::OPEN),
            (b'S', cal::SHORT),
            (b'D', cal::LOAD),
            (b'R', cal::REFLECTION_TRACKING),
            (b'S', cal::SOURCE_MATCH),
            (b'T', cal::TRANSMISSION_TRACKING),
            (b't', cal::THRU),
            (b'X', cal::ISOLATION),
            (b'E', cal::ENHANCED_RESPONSE),
        ];
        let line = Bd::SMALL_LINE as u16;
        for (letter, bit) in TERMS {
            if status & bit != 0 {
                y += line;
                env.small_text(0, y, &[letter], ink, background);
            }
        }
        let power = state.props.power;
        if applied && state.props.calibration_power != power {
            ink = palette[color::CAL_DISABLED];
        }
        y += line;
        // Output power 2 to 8 mA, or automatic.
        let level = if power > 3 { b'a' } else { b'2' + 2 * power };
        env.small_text(0, y, &[b'P', level], ink, background);
        y += Bd::FONT_LINE as u16;
        let smooth = state.smooth_factor();
        if smooth > 0 {
            ink = palette[color::FOREGROUND];
            y += line;
            // The factor is at most 8.
            env.small_text(0, y, &[b's', b'0'.wrapping_add(smooth)], ink, background);
        }
        self.pen = ink;
    }

    /// `draw_battery_status`: an 8-pixel-wide battery icon with one row per
    /// 100 mV from 3.4 to 4.1 V.
    #[inline(never)]
    pub(super) fn draw_battery<E: Screen + System>(&mut self, state: &AppState<N>, env: &mut E) {
        let millivolts = env.battery_millivolts();
        if millivolts <= 0 {
            self.last_battery = 0;
            return;
        }
        self.last_battery = millivolts;
        let index = if millivolts < BATTERY_WARNING {
            color::BATTERY_LOW
        } else {
            color::BATTERY_NORMAL
        };
        let mut icon: [u8; 17] = [
            0x00, 0x3C, 0x3C, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x81, 0xFF,
        ];
        let mut level = 4100;
        for (row, bits) in icon.iter_mut().enumerate().take(15).skip(4) {
            *bits = 0x81;
            if row % 4 != 0 {
                if level <= millivolts {
                    *bits = 0xBD;
                }
                level -= 100;
            }
        }
        let rect = Rect {
            x: Bd::BATTERY_X,
            y: Bd::BATTERY_Y,
            w: 8,
            h: icon.len() as u16,
        };
        let palette = &state.config.palette;
        self.pen = color::of(palette, index);
        env.bitmap(rect, &icon, self.pen, palette[color::BACKGROUND]);
    }
}
