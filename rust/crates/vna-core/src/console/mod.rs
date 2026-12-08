//! Allocation-free console protocol and the single USB/USART console task.

pub mod backend;
pub mod dispatch;
pub mod input;
pub mod wire;

mod file;
mod handlers;

use vna_hal::{Cdc, board::Capabilities};

use crate::fmt::Arg;

use self::{
    backend::{Backend, Connection, Uart},
    dispatch::{SCRIPT, lookup},
    input::{Echo, Line, Tokens},
    wire::{BUSY, ERASE, Error, Event, GREETING, NEWLINE, PROMPT, Wire, send_region},
};

/// Process a complete command line, excluding echo and prompt.
pub async fn execute<B: Backend, C: Cdc, U: Uart>(
    backend: &B,
    wire: &mut Wire<'_, C, U>,
    board: Capabilities,
    input: &[u8],
) -> Result<(), Error> {
    let words = match Tokens::parse(input) {
        Ok(Some(words)) => words,
        Ok(None) => return Ok(()),
        Err(_) => return wire.write(b"too many arguments, max 4\r\n").await,
    };
    let Some(command) = lookup(words.name) else {
        if words.name.is_empty() {
            return Ok(());
        }
        return wire.print(b"%s?\r\n", &[Arg::Str(words.name)]).await;
    };
    let Some(_permit) = backend.admit(command).await else {
        return wire.write(BUSY).await;
    };
    handlers::command(backend, wire, board, command.command, words.args()).await
}

/// Use the same parser for SD script lines. The returned token bundle is
/// borrowed from the script's line buffer. The UI owner runs it at a safe point.
pub fn script_command(bytes: &[u8]) -> Option<(&'static dispatch::CommandSpec, Tokens<'_>)> {
    let words = Tokens::parse(bytes).ok()??;
    let command = lookup(words.name)?;
    (command.flags & SCRIPT != 0).then_some((command, words))
}

/// Execute a script line from the UI owner with its workspace held. Quiet
/// shell replies do not replace the interactive stream or its input.
pub async fn execute_script<B: Backend, C: Cdc, U: Uart>(
    backend: &B,
    wire: &mut Wire<'_, C, U>,
    board: Capabilities,
    input: &[u8],
) -> Result<(), Error> {
    let Some((command, tokens)) = script_command(input) else {
        return Ok(());
    };
    // The UI task owns the script window, including its deferred redraw.
    handlers::command(
        backend,
        &mut wire.quiet(),
        board,
        command.command,
        tokens.args(),
    )
    .await
}

pub async fn run<B: Backend, C: Cdc, U: Uart>(
    backend: &B,
    usb: &mut C,
    uart: &mut U,
    board: Capabilities,
) -> Result<(), Error> {
    loop {
        let mode = backend.connection();
        if mode == Connection::Usb && !usb.connected() {
            backend.wait_connection().await;
            continue;
        }
        let mut wire = Wire::new(usb, uart, mode);
        let result = session(backend, &mut wire, board).await;
        match result {
            Ok(()) => {
                wire.reset_uart_queues();
                backend.reset_usb_queues();
            }
            Err(Error::Usb) if !usb.connected() => continue,
            Err(error) => return Err(error),
        }
    }
}

/// A connected interval. Mode changes are observed at command boundaries.
pub async fn session<B: Backend, C: Cdc, U: Uart>(
    backend: &B,
    wire: &mut Wire<'_, C, U>,
    board: Capabilities,
) -> Result<(), Error> {
    let mut line = Line::default();
    wire.write(GREETING).await?;
    wire.write(PROMPT).await?;
    while wire.connection() == backend.connection() {
        match wire.next(backend).await? {
            Event::Byte(byte) => match line.push(byte) {
                Echo::None => {}
                Echo::Byte(byte) => wire.write(core::slice::from_ref(&byte)).await?,
                Echo::Erase => wire.write(ERASE).await?,
                Echo::Complete => {
                    wire.write(NEWLINE).await?;
                    execute(backend, wire, board, line.bytes()).await?;
                    line.reset();
                    if wire.connection() == backend.connection() {
                        wire.write(PROMPT).await?;
                    }
                }
            },
            Event::Region(frame) => send_region(wire, frame).await?,
        }
    }
    Ok(())
}
