use super::*;
use vna_core::{
    plot::H4,
    storage::H4_POINTS,
    ui::{self, Host},
};

fn prime_console(
    port: &mut Port<'_, TestHal<H4>, H4_POINTS>,
    app: &mut AppState<H4_POINTS>,
    io: &Signals,
) {
    port.service_nested(app);
    io.output.borrow_mut().clear();
}

fn config_replied(io: &Signals) -> bool {
    let text = b"usage: config";
    io.output
        .borrow()
        .windows(text.len())
        .any(|bytes| bytes == text)
}

#[test]
fn queued_config_replies_before_healthy_acquisition_then_the_next_pass_acquires() {
    for run_mode in [sweep_mode::ENABLE, sweep_mode::ONCE] {
        with_board::<H4, H4_POINTS>(
            |_, _| {},
            |app, port, io| {
                app.clear_sweep_mode(sweep_mode::ENABLE | sweep_mode::ONCE);
                app.set_sweep_mode(run_mode | sweep_mode::UI_MODE);
                prime_console(port, app, io);
                io.input.borrow_mut().extend(b"config\r");
                ui::message(&mut Device::new(app, port), 2000, None, None);
                assert!(port.idle_console().unwrap().0.has_pending());
                assert!(!config_replied(io));
                port.process_input(app);
                assert!(
                    !port.command_break,
                    "the UI pass cleared the transient break hint"
                );
                app.clear_sweep_mode(sweep_mode::UI_MODE);

                let point = app.sweep_point();
                let callbacks = io.dma_callbacks.get();
                let selections = io.codec_selections.borrow().len();
                step(app, port);
                let acquired = io.codec_selections.borrow().len() - selections;
                let delivered = io.dma_callbacks.get() - callbacks;
                std::println!(
                    "queued config: run mode {run_mode}, {acquired} codec selections, {delivered} callbacks, point {point} -> {}, replied={}",
                    app.sweep_point(),
                    config_replied(io)
                );
                assert!(config_replied(io));
                assert_eq!((acquired, delivered, app.sweep_point()), (0, 0, point));
                assert_ne!(app.sweep_mode() & run_mode, 0);

                step(app, port);
                assert!(io.codec_selections.borrow().len() > selections);
                assert!(io.dma_callbacks.get() > callbacks);
                assert!(app.sweep_point() > point);
                std::println!(
                    "next pass: {} codec selections, {} callbacks, point {}",
                    io.codec_selections.borrow().len() - selections,
                    io.dma_callbacks.get() - callbacks,
                    app.sweep_point()
                );
            },
        );
    }
}

#[test]
fn config_first_seen_in_acquisition_replies_after_the_complete_point() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            prime_console(port, app, io);
            assert!(!port.idle_console().unwrap().0.has_pending());
            io.input.borrow_mut().extend(b"config\r");
            let selections = io.codec_selections.borrow().len();
            let callbacks = io.dma_callbacks.get();
            step(app, port);
            let acquired = io.codec_selections.borrow().len() - selections;
            let delivered = io.dma_callbacks.get() - callbacks;
            std::println!(
                "mid-point config: {acquired} codec selections, {delivered} callbacks, replied={}",
                config_replied(io)
            );
            assert_eq!(acquired, 2);
            assert!(delivered > 0);
            assert!(config_replied(io));
        },
    );
}

#[test]
fn workspace_wait_is_admitted_in_unclaimed_timed_and_idle_ui() {
    for timed in [true, false] {
        with_board::<H4, H4_POINTS>(
            |_, _| {},
            |app, port, io| {
                prime_console(port, app, io);
                app.set_sweep_mode(sweep_mode::UI_MODE);
                io.input.borrow_mut().extend(b"sd_list\r");
                let sd_bytes = io.sd_bytes.get();
                if timed {
                    ui::message(&mut Device::new(app, port), 2000, None, None);
                } else {
                    port.process_input(app);
                }
                let pending = port.idle_console().unwrap().0.has_pending();
                std::println!(
                    "idle workspace: timed={timed}, pending={pending}, output={:?}",
                    std::string::String::from_utf8_lossy(&io.output.borrow())
                );
                assert_eq!(&*io.output.borrow(), b"sd_list\r\n");
                assert!(pending);
                assert_eq!(io.sd_bytes.get(), sd_bytes);
                app.clear_sweep_mode(sweep_mode::UI_MODE);
                port.service_top(app);
                assert!(!port.idle_console().unwrap().0.has_pending());
                assert!(io.output.borrow().ends_with(b"ch> "));
            },
        );
    }
}

fn input_pass(
    port: &mut Port<'_, TestHal<H4>, H4_POINTS>,
    app: &mut AppState<H4_POINTS>,
    io: &Signals,
    touch: bool,
) {
    if touch {
        port.input_bits |= app::op::TOUCH;
        io.touch_samples
            .borrow_mut()
            .extend([4095, 2200, 1500, 4095, 4095, 2200, 1500, 4095, 0]);
    } else {
        port.input_bits |= app::op::LEVER;
        io.buttons.set(ui::input::button::PUSH);
    }
    port.process_input(app);
    assert_eq!(port.ui.mode(), ui::mode::MENU);
}

#[test]
fn physical_lever_and_touch_cancel_only_the_stored_workspace_wait() {
    for touch in [false, true] {
        for line in [&b"sd_list\r"[..], b"config\r"] {
            with_board::<H4, H4_POINTS>(
                |_, _| {},
                |app, port, io| {
                    prime_console(port, app, io);
                    // The shell can queue work before the input pass starts.
                    io.input.borrow_mut().extend(line);
                    port.service_nested(app);
                    assert!(port.idle_console().unwrap().0.has_pending());
                    if touch && line == b"sd_list\r" {
                        // The held touch reaches one nested poll before release.
                        // It can read the next command only if the slot is already free.
                        io.input.borrow_mut().extend(b"capture\r");
                    }
                    app.set_sweep_mode(sweep_mode::UI_MODE);
                    input_pass(port, app, io, touch);

                    let pending = port.idle_console().unwrap().0.has_pending();
                    std::println!(
                        "physical transition: touch={touch}, pending={pending}, output={:?}",
                        std::string::String::from_utf8_lossy(&io.output.borrow())
                    );
                    if line == b"sd_list\r" {
                        assert!(!pending);
                        let expected: &[u8] = if touch {
                            b"sd_list\r\nerr: busy\r\nch> capture\r\nerr: busy\r\nch> "
                        } else {
                            b"sd_list\r\nerr: busy\r\nch> "
                        };
                        assert_eq!(&*io.output.borrow(), expected);
                    } else {
                        assert!(pending);
                        assert_eq!(&*io.output.borrow(), b"config\r\n");
                        app.clear_sweep_mode(sweep_mode::UI_MODE);
                        port.service_top(app);
                        assert!(config_replied(io));
                    }
                },
            );
        }
    }
}

#[test]
fn claimed_workspace_and_remote_modal_still_cancel_ordinary_wait() {
    for claim in [sweep_mode::UI_BUSY, sweep_mode::REMOTE_MODAL] {
        with_board::<H4, H4_POINTS>(
            |_, _| {},
            |app, port, io| {
                prime_console(port, app, io);
                app.set_sweep_mode(sweep_mode::UI_MODE);
                io.input.borrow_mut().extend(b"config\r");
                port.service_nested(app);
                assert!(port.idle_console().unwrap().0.has_pending());
                let mut dev = Device::new(app, port);
                if claim == sweep_mode::REMOTE_MODAL {
                    ui::remote_touch(&mut dev, true, 100, 100);
                    ui::input::touch_check(&mut dev);
                } else {
                    dev.ui_claim(claim);
                }
                assert_ne!(app.sweep_mode() & claim, 0);
                assert!(!port.idle_console().unwrap().0.has_pending());
                assert_eq!(&*io.output.borrow(), b"config\r\nerr: busy\r\nch> ");
            },
        );
    }
}

#[test]
fn queued_power_replies_before_the_first_healthy_point() {
    for run_mode in [sweep_mode::ENABLE, sweep_mode::ONCE] {
        with_board::<H4, H4_POINTS>(
            |_, _| {},
            |app, port, io| {
                app.set_sweep_points(port, 21);
                app.clear_sweep_mode(sweep_mode::ENABLE | sweep_mode::ONCE);
                app.set_sweep_mode(run_mode | sweep_mode::UI_MODE);
                app.props.power = 0;
                prime_console(port, app, io);
                io.input.borrow_mut().extend(b"power 2\r");
                ui::message(&mut Device::new(app, port), 2000, None, None);
                assert!(port.idle_console().unwrap().0.wait_break_pending());
                assert_eq!(app.props.power, 0);
                assert_eq!(&*io.output.borrow(), b"power 2\r\n");
                port.process_input(app);
                assert!(!port.command_break);
                app.clear_sweep_mode(sweep_mode::UI_MODE);

                let before = (io.codec_selections.borrow().len(), io.dma_callbacks.get());
                let waits = io.dma_waits.get();
                let point = app.sweep_point();
                step(app, port);
                assert_eq!(app.props.power, 2);
                assert_eq!(&*io.output.borrow(), b"power 2\r\nch> ");
                assert_eq!(io.acquisition_at_prompt.get(), before);
                assert_eq!(
                    (io.codec_selections.borrow().len(), io.dma_callbacks.get()),
                    before
                );
                assert_eq!(io.dma_waits.get(), waits);
                assert_eq!(app.sweep_point(), point);
                assert_ne!(app.sweep_mode() & run_mode, 0);
                std::println!("queued power in mode {run_mode} replied before any DMA wait or codec selection");

                step(app, port);
                assert!(io.codec_selections.borrow().len() > before.0);
                assert!(io.dma_callbacks.get() > before.1);
                assert!(app.sweep_point() > point);
            },
        );
    }
}

#[test]
fn power_admitted_during_acquisition_replies_after_both_channels_of_one_point() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            app.set_sweep_points(port, 21);
            app.props.power = 0;
            prime_console(port, app, io);
            assert!(!port.idle_console().unwrap().0.has_pending());
            io.input.borrow_mut().extend(b"power 2\r");
            let selections = io.codec_selections.borrow().len();
            let callbacks = io.dma_callbacks.get();

            step(app, port);

            let after = (io.codec_selections.borrow().len(), io.dma_callbacks.get());
            assert_eq!(after.0 - selections, 2);
            assert!(after.1 > callbacks);
            assert_eq!(io.acquisition_at_prompt.get(), after);
            assert_eq!(app.measured[0][0], [0.5, -0.25]);
            assert_eq!(app.measured[1][0], [0.5, -0.25]);
            assert_eq!(app.props.power, 2);
            assert_eq!(&*io.output.borrow(), b"power 2\r\nch> ");
            std::println!(
                "mid-point power replied after {} codec selections and {} DMA callbacks",
                after.0 - selections, after.1 - callbacks
            );
        },
    );
}
