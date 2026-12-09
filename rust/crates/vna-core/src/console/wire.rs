use core::cell::{Cell, RefCell};
use vna_hal::{Cdc, Monotonic, Ticks, Uart};

use crate::fmt::{self, Arg, Decimal, Sink};

use super::backend::Connection;

pub const PROMPT: &[u8] = b"ch> ";
pub const NEWLINE: &[u8] = b"\r\n";
pub const BUSY: &[u8] = b"err: busy\r\n";
pub const ERASE: &[u8] = b"\x08 \x08\0";
pub const GREETING: &[u8] = b"\r\nNanoVNA Shell\r\n";

const CONSOLE_WRITE_TIMEOUT: Ticks = Ticks::from_ms(100);
const SERIAL_WRITE_TIMEOUT: Ticks = Ticks(u32::MAX);

/// Object-safe UART operations for the console's board-independent wire.
pub trait Serial {
    fn reset(&mut self);
    fn set_console_baud(&mut self, baud: u32) -> bool;
    fn read(&mut self, dst: &mut [u8], timeout: Ticks) -> usize;
    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize;
}

impl<T: Uart> Serial for T {
    fn reset(&mut self) {
        Uart::reset(self);
    }

    fn set_console_baud(&mut self, baud: u32) -> bool {
        self.set_baud(baud).is_ok()
    }

    fn read(&mut self, dst: &mut [u8], timeout: Ticks) -> usize {
        Uart::read(self, dst, timeout)
    }

    fn write(&mut self, src: &[u8], timeout: Ticks) -> usize {
        Uart::write(self, src, timeout)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Error {
    Serial,
    InvalidTransfer,
    Format(fmt::Error),
    Display,
    Storage,
}

/// The selected display stream is available after the console greeting while USB is active.
/// The instrument writes through its retained CDC or UART driver.
pub trait DisplayOutput {
    fn connected(&self) -> bool;
    fn generation(&self) -> u32;
    fn now(&self) -> Ticks;
    fn transmit(&self, src: &[u8], timeout: Ticks) -> usize;
    fn transmit_serial(&self, src: &[u8]) -> usize;

    fn active(&self, generation: u32) -> bool {
        self.connected() && self.generation() == generation
    }
}

/// Retain the wire across service points so stalls survive command boundaries.
pub struct Wire<'a> {
    usb: RefCell<&'a mut dyn Cdc>,
    uart: RefCell<&'a mut dyn Serial>,
    clock: &'a dyn Monotonic,
    connection: Cell<Connection>,
    generation: Cell<u32>,
    stalled: Cell<bool>,
    discarded: Cell<bool>,
    quiet: Cell<bool>,
}

impl DisplayOutput for Wire<'_> {
    fn connected(&self) -> bool {
        self.usb_connected()
    }

    fn generation(&self) -> u32 {
        self.usb.borrow().generation()
    }

    fn now(&self) -> Ticks {
        self.clock.now()
    }

    fn transmit(&self, src: &[u8], timeout: Ticks) -> usize {
        self.usb.borrow_mut().write(src, timeout)
    }
    fn transmit_serial(&self, src: &[u8]) -> usize {
        self.uart.borrow_mut().write(src, SERIAL_WRITE_TIMEOUT)
    }
}

impl<'a> Wire<'a> {
    pub fn new(
        usb: &'a mut dyn Cdc,
        uart: &'a mut dyn Serial,
        clock: &'a dyn Monotonic,
        connection: Connection,
    ) -> Self {
        let generation = usb.generation();
        Self {
            usb: RefCell::new(usb),
            uart: RefCell::new(uart),
            clock,
            connection: Cell::new(connection),
            generation: Cell::new(generation),
            stalled: Cell::new(false),
            discarded: Cell::new(false),
            quiet: Cell::new(false),
        }
    }

    pub(super) fn select(&self, connection: Connection) {
        if self.connection.get() != connection {
            self.connection.set(connection);
            self.usb.borrow_mut().reset(connection == Connection::Usb);
            self.uart.borrow_mut().reset();
            self.stalled.set(false);
            self.discarded.set(false);
            self.generation.set(self.usb.borrow().generation());
        }
    }

    /// The USB peripheral can disconnect independently of the selected shell transport.
    pub fn usb_connected(&self) -> bool {
        self.usb.borrow().connected()
    }

    pub(super) fn connected(&self) -> bool {
        self.connection.get() == Connection::Serial || self.usb_connected()
    }

    pub(super) fn session_generation(&self) -> u32 {
        if self.connection.get() == Connection::Usb {
            self.usb.borrow().generation()
        } else {
            0
        }
    }

    pub(super) fn begin_reply(&self) {
        self.begin_reply_for(self.usb.borrow().generation());
    }

    pub(super) fn begin_reply_for(&self, generation: u32) {
        if self.generation.get() != generation {
            self.generation.set(generation);
            self.stalled.set(false);
        }
        self.begin_reply_in_session();
    }

    // Keep the generation observed when the console accepted this session.
    pub(super) fn begin_reply_in_session(&self) {
        self.discarded.set(false);
    }

    pub(super) fn reply_discarded(&self) -> bool {
        self.discarded.get()
    }

    pub(super) fn finish_region(&self, discarded: bool) {
        if discarded {
            self.discarded.set(true);
        }
    }

    pub(super) fn set_quiet(&self, quiet: bool) -> bool {
        self.quiet.replace(quiet)
    }

    pub fn connection(&self) -> Connection {
        self.connection.get()
    }

    pub fn serial_baud(&self, baud: u32) -> Result<(), Error> {
        self.uart
            .borrow_mut()
            .set_console_baud(baud)
            .then_some(())
            .ok_or(Error::Serial)
    }

    pub fn write(&self, src: &[u8]) -> Result<(), Error> {
        if self.quiet.get() || self.discarded.get() {
            return Ok(());
        }
        if self.connection.get() == Connection::Serial {
            Self::write_serial(self, src)?;
        } else {
            self.write_usb(self, src)?;
        }
        Ok(())
    }

    pub(super) fn write_serial(out: &impl DisplayOutput, mut src: &[u8]) -> Result<(), Error> {
        while !src.is_empty() {
            let sent = out.transmit_serial(src);
            src = after_write(src, sent)?;
        }
        Ok(())
    }

    pub(super) fn write_usb(&self, out: &impl DisplayOutput, mut src: &[u8]) -> Result<(), Error> {
        let generation = self.generation.get();
        while !src.is_empty() && !self.discarded.get() {
            if !out.active(generation) {
                self.stalled.set(false);
                self.discarded.set(true);
                break;
            }

            // Accept the first available prefix as the probe when stalled.
            // A partial timed write may report progress and a timeout together.
            let probe = self.stalled.get();
            let started = out.now();
            let timeout = if probe {
                Ticks::ZERO
            } else {
                CONSOLE_WRITE_TIMEOUT
            };
            let sent = out.transmit(src, timeout);
            if sent > src.len() {
                return Err(Error::InvalidTransfer);
            }
            if !out.active(generation) {
                self.stalled.set(false);
                self.discarded.set(true);
                break;
            }
            if sent == 0
                || (!probe
                    && sent < src.len()
                    && out.now().elapsed_since(started).0 >= timeout.0)
            {
                self.stalled.set(true);
                self.discarded.set(true);
                break;
            }
            self.stalled.set(false);
            src = after_write(src, sent)?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn write_word(&self, word: u32) -> Result<(), Error> {
        #[repr(align(4))]
        struct AlignedWord([u8; 4]);
        self.write(&AlignedWord(word.to_le_bytes()).0)
    }

    pub fn print(&self, pattern: &[u8], args: &[Arg<'_>]) -> Result<(), Error> {
        if self.quiet.get() || self.discarded.get() {
            return Ok(());
        }
        let mut sink = FormatWriter {
            wire: self,
            error: None,
        };
        match fmt::format(&mut sink, pattern, args, Decimal::Dot) {
            Ok(_) => Ok(()),
            Err(fmt::Error::Sink) if sink.wire.reply_discarded() => Ok(()),
            Err(error) => Err(sink.error.unwrap_or(Error::Format(error))),
        }
    }

    pub(super) fn try_read(&self) -> Result<Option<u8>, Error> {
        let mut byte = [0];
        let count = match self.connection.get() {
            Connection::Usb => self.usb.borrow_mut().read(&mut byte),
            Connection::Serial => self.uart.borrow_mut().read(&mut byte, Ticks::ZERO),
        };
        match count {
            0 => Ok(None),
            1 => Ok(Some(byte[0])),
            _ => Err(Error::InvalidTransfer),
        }
    }

    pub(super) fn bridge(&self, bytes: &[u8], timeout_ms: u32) -> Result<(), Error> {
        if self.connection.get() != Connection::Usb {
            return Ok(());
        }
        let timeout = Ticks::from_ms(timeout_ms);
        for mut part in [bytes, NEWLINE] {
            while !part.is_empty() {
                let sent = self.uart.borrow_mut().write(part, timeout);
                if sent == 0 {
                    // Timed serial I/O may complete with a short write; C
                    // proceeds to the reply wait on timeout.
                    break;
                }
                part = after_write(part, sent)?;
            }
        }
        let mut response = [0; 64];
        loop {
            let count = self.uart.borrow_mut().read(&mut response, timeout);
            if count == 0 {
                return Ok(());
            }
            self.write(response.get(..count).ok_or(Error::InvalidTransfer)?)?;
            if self.discarded.get() {
                return Ok(());
            }
        }
    }
}

fn after_write(src: &[u8], count: usize) -> Result<&[u8], Error> {
    if count == 0 {
        return Err(Error::InvalidTransfer);
    }
    src.get(count..).ok_or(Error::InvalidTransfer)
}

struct FormatWriter<'a, 'io> {
    wire: &'a Wire<'io>,
    error: Option<Error>,
}

impl Sink for FormatWriter<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), fmt::Error> {
        match self.wire.write(bytes) {
            Ok(()) if self.wire.reply_discarded() => Err(fmt::Error::Sink),
            Ok(()) => Ok(()),
            Err(error) => {
                self.error = Some(error);
                Err(fmt::Error::Sink)
            }
        }
    }
}
