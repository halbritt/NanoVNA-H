//! Console protocol for the instrument thread's input and sweep service points.

pub mod backend;
pub mod dispatch;
pub mod input;
pub mod wire;

mod file;
mod handlers;

use vna_hal::board::Capabilities;

use crate::fmt::Arg;

use self::{
    backend::{Backend, Connection},
    dispatch::{Admission, CommandSpec, SCRIPT, lookup},
    handlers::Context,
    input::{Echo, LINE_BYTES, Line, Tokens},
    wire::{BUSY, ERASE, Error, GREETING, NEWLINE, PROMPT, Wire},
};

/// The caller owns the instrument state and both ports for each service point.
/// One pending line is retained until the sweep loop runs it or an ownership
/// change requires a busy reply. Reads never wait for input.
#[derive(Default)]
pub struct Console {
    line: Line,
    pending: Option<&'static CommandSpec>,
    connected: Option<Connection>,
}

impl Console {
    pub fn poll(
        &mut self,
        backend: &mut dyn Backend,
        wire: &mut Wire<'_>,
        board: &Capabilities,
    ) -> Result<(), Error> {
        let connection = backend.connection();
        wire.select(connection);
        if self.connected.is_some() && self.connected != Some(connection) {
            wire.reset_queues();
            self.clear_connection();
        }
        if !wire.connected() {
            self.clear_connection();
            return Ok(());
        }
        if self.connected.is_none() {
            wire.write(GREETING)?;
            wire.write(PROMPT)?;
            self.connected = Some(connection);
        }
        if let Some(command) = self.pending {
            if command.admission(backend.activity()) == Admission::Busy {
                let result = wire.write(BUSY);
                return self.finish(backend, wire, result);
            }
            return Ok(());
        }
        for _ in 0..LINE_BYTES {
            let Some(byte) = wire.try_read()? else {
                break;
            };
            match self.line.push(byte) {
                Echo::None => (),
                Echo::Byte(byte) => wire.write(&[byte])?,
                Echo::Erase => wire.write(ERASE)?,
                Echo::Complete => {
                    wire.write(NEWLINE)?;
                    return self.admit(backend, wire, board);
                }
            }
        }
        Ok(())
    }

    /// Run a deferred command at the instrument loop's sweep service point.
    pub fn dispatch(
        &mut self,
        backend: &mut dyn Backend,
        wire: &mut Wire<'_>,
        board: &Capabilities,
    ) -> Result<(), Error> {
        let Some(command) = self.pending else {
            return Ok(());
        };
        if self.connected != Some(backend.connection()) {
            return Ok(());
        }
        wire.select(backend.connection());
        if !wire.connected() {
            self.clear_connection();
            return Ok(());
        }
        let activity = backend.activity();
        let result = if command.admission(activity) == Admission::Busy {
            wire.write(BUSY)
        } else if activity.ui {
            return Ok(());
        } else {
            let mut words = Tokens::default();
            if words.parse(self.line.bytes()) == Ok(true) {
                command.run(
                    &mut Context {
                        backend,
                        wire,
                        board,
                    },
                    words.args(),
                )
            } else {
                Ok(())
            }
        };
        self.finish(backend, wire, result)
    }

    fn admit(
        &mut self,
        backend: &mut dyn Backend,
        wire: &mut Wire<'_>,
        board: &Capabilities,
    ) -> Result<(), Error> {
        let mut words = Tokens::default();
        let result = match parse(self.line.bytes(), &mut words, wire) {
            Ok(Some(command)) => match command.admission(backend.activity()) {
                Admission::Busy => wire.write(BUSY),
                Admission::SweepUi { break_sweep } => {
                    if break_sweep {
                        backend.break_sweep();
                    }
                    self.pending = Some(command);
                    return Ok(());
                }
                Admission::Direct { break_sweep } => {
                    if break_sweep {
                        backend.break_sweep();
                    }
                    command.run(
                        &mut Context {
                            backend,
                            wire,
                            board,
                        },
                        words.args(),
                    )
                }
            },
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        self.finish(backend, wire, result)
    }

    fn finish(
        &mut self,
        backend: &dyn Backend,
        wire: &mut Wire<'_>,
        result: Result<(), Error>,
    ) -> Result<(), Error> {
        self.pending = None;
        self.line.reset();
        result?;
        if self.connected == Some(backend.connection()) {
            wire.write(PROMPT)?;
        }
        Ok(())
    }

    fn clear_connection(&mut self) {
        self.pending = None;
        self.line.reset();
        self.connected = None;
    }
}

fn parse<'a>(
    input: &'a [u8],
    words: &mut Tokens<'a>,
    wire: &mut Wire<'_>,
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
        wire.print(b"%s?\r\n", &[Arg::Str(words.name)])?;
    }
    Ok(None)
}

/// Execute an already framed line at a sweep service point, without echo.
pub fn execute(
    backend: &mut dyn Backend,
    wire: &mut Wire<'_>,
    board: &Capabilities,
    input: &[u8],
) -> Result<(), Error> {
    let mut words = Tokens::default();
    let Some(command) = parse(input, &mut words, wire)? else {
        return Ok(());
    };
    let break_sweep = match command.admission(backend.activity()) {
        Admission::Busy => return wire.write(BUSY),
        Admission::Direct { break_sweep } | Admission::SweepUi { break_sweep } => break_sweep,
    };
    if break_sweep {
        backend.break_sweep();
    }
    command.run(
        &mut Context {
            backend,
            wire,
            board,
        },
        words.args(),
    )
}

/// Parse an SD script line with the same command table as interactive input.
pub fn script_command<'a>(bytes: &'a [u8], words: &mut Tokens<'a>) -> Option<&'static CommandSpec> {
    if !words.parse(bytes).ok()? {
        return None;
    }
    let command = lookup(words.name)?;
    (command.flags & SCRIPT != 0).then_some(command)
}

/// The UI owner holds the workspace for the script. Only the script's shell
/// replies are suppressed, so interactive transport state stays available.
pub fn execute_script(
    backend: &mut dyn Backend,
    wire: &mut Wire<'_>,
    board: &Capabilities,
    input: &[u8],
) -> Result<(), Error> {
    let mut words = Tokens::default();
    let Some(command) = script_command(input, &mut words) else {
        return Ok(());
    };
    let mut wire = wire.quiet();
    command.run(
        &mut Context {
            backend,
            wire: &mut wire,
            board,
        },
        words.args(),
    )
}
