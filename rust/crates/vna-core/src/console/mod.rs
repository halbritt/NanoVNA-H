//! Console protocol for the instrument thread's input and sweep service points.

pub mod backend;
#[cfg(feature = "diagnostic")]
pub mod diag;
pub mod dispatch;
pub mod input;
pub mod wire;

mod file;
mod handlers;

use core::cell::{Cell, RefCell};
use vna_hal::board::Capabilities;

use self::{
    backend::{Backend, Connection, Region},
    dispatch::{Activity, Admission, Command, CommandSpec, SCRIPT, lookup},
    handlers::Context,
    input::{Echo, LINE_BYTES, Line, Tokens},
    wire::{BUSY, ERASE, Error, GREETING, NEWLINE, PROMPT, Wire},
};

#[derive(Clone, Copy)]
struct PendingCommand {
    command: &'static CommandSpec,
    wait_break: bool,
}

/// The caller owns the instrument state and both ports for each service point.
/// One pending line is retained until the sweep loop runs it or an ownership
/// change requires a busy reply. Reads never wait for input.
#[derive(Default)]
pub struct Console {
    line: RefCell<Line>,
    pending: Cell<Option<PendingCommand>>,
    connected: Cell<Option<Connection>>,
    generation: Cell<u32>,
}

impl Console {
    /// Whether `Frontend::poll_console` should report a stored sweep-thread command.
    pub fn has_pending(&self) -> bool {
        self.pending.get().is_some()
    }

    /// Whether a queued command has BREAK in its table entry, for DMA recovery.
    pub fn break_pending(&self) -> bool {
        self.pending
            .get()
            .is_some_and(|pending| pending.command.flags & dispatch::BREAK != 0)
    }

    /// Whether a queued command kept WAIT and requested BREAK when admitted.
    /// A direct command deferred for stack safety does not qualify.
    pub fn wait_break_pending(&self) -> bool {
        self.pending.get().is_some_and(|pending| pending.wait_break)
    }

    /// A command that C admits immediately may run when the current point is complete.
    pub fn waiting_for_point(&self) -> bool {
        self.pending
            .get()
            .is_some_and(|pending| pending.command.flags & dispatch::WAIT == 0)
    }

    // On the hard-float H4, inlining keeps the next line parser's scratch
    // on the stack throughout the current SD command.
    #[cfg_attr(target_abi = "eabihf", inline(never))]
    fn poll_once(
        &self,
        backend: &mut dyn Backend,
        wire: &Wire<'_>,
        board: &Capabilities,
    ) -> Result<bool, Error> {
        if self.read_line(backend, wire)? {
            self.admit::<false>(backend, wire, board)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn poll(
        &self,
        backend: &mut dyn Backend,
        wire: &Wire<'_>,
        board: &Capabilities,
    ) -> Result<(), Error> {
        self.poll_once(backend, wire, board)?;
        Ok(())
    }

    /// Service a sweep or UI callback while the main dispatcher is below it on the stack.
    pub fn poll_nested(
        &self,
        backend: &mut dyn Backend,
        wire: &Wire<'_>,
        board: &Capabilities,
    ) -> Result<(), Error> {
        if self.read_line(backend, wire)? {
            self.admit::<true>(backend, wire, board)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn read_line(&self, backend: &dyn Backend, wire: &Wire<'_>) -> Result<bool, Error> {
        if backend
            .activity()
            .intersects(Activity::CONSOLE_COMMAND_ACTIVE)
        {
            return Ok(false);
        }
        let connection = backend.connection();
        wire.select(connection);
        if !wire.connected() {
            self.clear_connection();
            return Ok(false);
        }
        let generation = wire.session_generation();
        if self.connected.get() != Some(connection) || self.generation.get() != generation {
            self.clear_connection();
            self.connected.set(Some(connection));
            self.generation.set(generation);
            wire.begin_reply_for(generation);
            wire.write(GREETING)?;
            wire.write(PROMPT)?;
            if !self.same_session(backend, wire) {
                self.clear_connection();
                return Ok(false);
            }
        }
        if let Some(pending) = self.pending.get() {
            if refuse_pending(pending.command, backend.activity()) {
                self.cancel_pending(backend, wire)?;
                return Ok(false);
            }
            return Ok(false);
        }
        for _ in 0..LINE_BYTES {
            let Some(byte) = wire.try_read()? else {
                break;
            };
            let echo = self.line.borrow_mut().push(byte);
            wire.begin_reply_in_session();
            match echo {
                Echo::None => (),
                Echo::Byte(byte) => wire.write(&[byte])?,
                Echo::Erase => wire.write(ERASE)?,
                Echo::Complete => {
                    wire.write(NEWLINE)?;
                    if !self.same_session(backend, wire) {
                        self.clear_connection();
                        return Ok(false);
                    }
                    return Ok(true);
                }
            }
            if wire.session_generation() != generation {
                self.clear_connection();
                break;
            }
        }
        Ok(false)
    }

    /// Stream a remote frame after the console has greeted the current USB session.
    pub fn send_region(&self, wire: &Wire<'_>, region: Region<'_>) -> Result<(), Error> {
        self.send_display_record(wire, wire, &region.header(), region.pixels).map(|_| ())
    }

    /// A region can interrupt a quiet SD script or another reply. Its raw
    /// record shares the console's USB stall state without changing echo mode.
    /// Returns whether USB was active when the LCD attempted the record.
    #[inline(always)]
    pub fn send_display_record(
        &self,
        wire: &Wire<'_>,
        out: &impl wire::DisplayOutput,
        header: &[u8; 14],
        pixels: &[u8],
    ) -> Result<bool, Error> {
        if !out.connected() {
            return Ok(false);
        }
        let connection = wire.connection();
        if self.connected.get() != Some(connection) {
            return Ok(true);
        }
        // C gates a display record on the physical USB state and sends it to
        // the selected shell stream, including USART1 (main.c:3014-3022).
        if connection == Connection::Serial {
            Wire::write_serial(out, header)?;
            Wire::write_serial(out, pixels)?;
            Wire::write_serial(out, b"ch> \r\n")?;
            return Ok(true);
        }
        let generation = self.generation.get();
        if out.generation() == generation {
            let discarded = wire.reply_discarded();
            wire.begin_reply_for(generation);
            let result = (|| {
                wire.write_usb(out, header)?;
                wire.write_usb(out, pixels)?;
                wire.write_usb(out, b"ch> \r\n")
            })();
            wire.finish_region(discarded);
            result?;
        }
        Ok(true)
    }

    /// Run a deferred command at the instrument loop's sweep service point.
    pub fn dispatch(
        &self,
        backend: &mut dyn Backend,
        wire: &Wire<'_>,
        board: &Capabilities,
    ) -> Result<(), Error> {
        if backend
            .activity()
            .intersects(Activity::CONSOLE_COMMAND_ACTIVE)
        {
            return Ok(());
        }
        while let Some(PendingCommand { command, .. }) = self.pending.get() {
            if !self.same_session(backend, wire) {
                self.clear_connection();
                break;
            }
            let activity = backend.activity();
            if refuse_pending(command, activity) {
                return self.cancel_pending(backend, wire);
            }
            if activity.intersects(Activity::UI) {
                break;
            }
            let mut words = Tokens::default();
            wire.begin_reply_in_session();
            let line = self.line.borrow();
            let result = if words.parse(line.bytes()) == Ok(true) {
                run(backend, wire, board, command, words.args())
            } else {
                Ok(())
            };
            drop(line);
            self.finish(backend, wire, result)?;
            while self.pending.get().is_none() && self.poll_once(backend, wire, board)? {}
        }
        Ok(())
    }

    /// Call when a UI workspace or remote modal claim takes effect.
    pub fn cancel_pending(&self, backend: &dyn Backend, wire: &Wire<'_>) -> Result<(), Error> {
        if self.pending.get().is_none()
            || backend
                .activity()
                .intersects(Activity::CONSOLE_COMMAND_ACTIVE)
        {
            return Ok(());
        }
        if !self.same_session(backend, wire) {
            self.clear_connection();
            return Ok(());
        }
        wire.begin_reply_in_session();
        let result = wire.write(BUSY);
        self.finish(backend, wire, result)
    }

    /// Physical input can hold the UI open while a workspace waiter is queued.
    pub fn cancel_pending_workspace(
        &self,
        backend: &dyn Backend,
        wire: &Wire<'_>,
    ) -> Result<(), Error> {
        if self
            .pending
            .get()
            .is_some_and(|pending| pending.command.flags & dispatch::WORKSPACE != 0)
        {
            self.cancel_pending(backend, wire)?;
        }
        Ok(())
    }

    fn admit<const NESTED: bool>(
        &self,
        backend: &mut dyn Backend,
        wire: &Wire<'_>,
        board: &Capabilities,
    ) -> Result<(), Error> {
        wire.begin_reply_in_session();
        let mut words = Tokens::default();
        let line = self.line.borrow();
        let activity = backend.activity();
        let command = parse(line.bytes(), &mut words, wire)
            .map(|command| command.map(|spec| spec.for_board(board)));
        let result = match command {
            Ok(Some(command)) => match if NESTED {
                command.nested_admission(activity)
            } else {
                command.admission(activity)
            } {
                Admission::Busy => wire.write(BUSY),
                Admission::SweepUi { break_sweep } => {
                    if break_sweep {
                        backend.break_sweep();
                    }
                    self.pending.set(Some(PendingCommand {
                        command,
                        wait_break: break_sweep && command.retains_wait(activity),
                    }));
                    return Ok(());
                }
                Admission::Direct { break_sweep } => {
                    if break_sweep {
                        backend.break_sweep();
                    }
                    if NESTED {
                        // nested_admission admits exactly touch and release here.
                        handlers::remote_input(
                            &mut Context {
                                backend,
                                wire,
                                board,
                            },
                            command.command,
                            words.args(),
                        )
                    } else {
                        run(backend, wire, board, command, words.args())
                    }
                }
            },
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        drop(line);
        self.finish(backend, wire, result)
    }

    fn finish(
        &self,
        backend: &dyn Backend,
        wire: &Wire<'_>,
        result: Result<(), Error>,
    ) -> Result<(), Error> {
        self.pending.set(None);
        self.line.borrow_mut().reset();
        if self.same_session(backend, wire) {
            return result.and(wire.write(PROMPT));
        }
        result
    }

    fn same_session(&self, backend: &dyn Backend, wire: &Wire<'_>) -> bool {
        self.connected.get() == Some(backend.connection())
            && self.generation.get() == wire.session_generation()
            && wire.connected()
    }

    fn clear_connection(&self) {
        self.pending.set(None);
        self.line.borrow_mut().reset();
        self.connected.set(None);
    }
}

fn refuse_pending(command: &CommandSpec, activity: Activity) -> bool {
    blocked(activity)
        || (activity.intersects(Activity::INPUT_WAIT) && !command.retains_wait(activity))
}

fn blocked(activity: Activity) -> bool {
    activity
        .intersects(Activity::WORKSPACE_BUSY | Activity::REMOTE_MODAL | Activity::MEASUREMENT_IO)
}

fn run(
    backend: &mut dyn Backend,
    wire: &Wire<'_>,
    board: &Capabilities,
    command: &CommandSpec,
    args: &[&[u8]],
) -> Result<(), Error> {
    backend.set_console_command_active(true);
    let result = command.run(
        &mut Context {
            backend,
            wire,
            board,
        },
        args,
    );
    backend.set_console_command_active(false);
    result
}

fn parse<'a>(
    input: &'a [u8],
    words: &mut Tokens<'a>,
    wire: &Wire<'_>,
) -> Result<Option<&'static CommandSpec>, Error> {
    match words.parse(input) {
        Ok(true) => (),
        Ok(false) => return Ok(None),
        Err(_) => {
            wire.write(b"too many arguments, max 4\r\n")?;
            return Ok(None);
        }
    };
    if let Some(command) = lookup(words.name) {
        return Ok(Some(command));
    }
    if !words.name.is_empty() {
        wire.write(words.name)?;
        wire.write(b"?\r\n")?;
    }
    Ok(None)
}

/// Parse an SD script line with the same command table as interactive input.
pub fn script_command<'a>(bytes: &'a [u8], words: &mut Tokens<'a>) -> Option<&'static CommandSpec> {
    if !words.parse(bytes).ok()? {
        return None;
    }
    let command = lookup(words.name)?;
    (command.flags & SCRIPT != 0).then_some(command)
}

pub type ScriptOperation<'a> = dyn FnMut(&mut dyn Backend, &Wire<'_>) -> Result<(), Error> + 'a;

pub trait ScriptHost: Backend {
    /// Borrow the live wire for a script command that cannot enter a UI wait.
    fn with_script_wire(&mut self, operation: &mut ScriptOperation<'_>) -> Result<(), Error>;
}

/// The UI owns the workspace. A message wait leaves the console available
/// for interactive commands, while other script handlers suppress their replies.
pub fn execute_script(
    host: &mut dyn ScriptHost,
    board: &Capabilities,
    input: &[u8],
) -> Result<(), Error> {
    if let Some(message) = run_script_line(host, board, input)? {
        // Release the command parser's stack before a message waits for input.
        message.show(host);
    }
    Ok(())
}

#[inline(never)]
fn run_script_line<'a>(
    host: &mut dyn ScriptHost,
    board: &Capabilities,
    input: &'a [u8],
) -> Result<Option<handlers::Message<'a>>, Error> {
    let mut words = Tokens::default();
    let Some(command) = script_command(input, &mut words) else {
        return Ok(None);
    };
    if command.command == Command::Msg {
        return Ok(handlers::Message::parse(words.args()));
    }
    host.with_script_wire(&mut |backend, wire| {
        let quiet = wire.set_quiet(true);
        let result = command.run(
            &mut Context {
                backend,
                wire,
                board,
            },
            words.args(),
        );
        wire.set_quiet(quiet);
        result
    })?;
    Ok(None)
}
