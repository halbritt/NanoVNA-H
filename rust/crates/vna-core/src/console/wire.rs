use vna_hal::{Cdc, Monotonic, Ticks, Uart};

use crate::fmt::{self, Arg, Decimal, Sink};

use super::backend::{Connection, Region};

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

/// Retain the wire across service points so stalls survive command boundaries.
pub struct Wire<'a> {
    usb: &'a mut dyn Cdc,
    uart: &'a mut dyn Serial,
    clock: &'a dyn Monotonic,
    connection: Connection,
    generation: u32,
    stalled: bool,
    discarded: bool,
    quiet: bool,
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
            usb,
            uart,
            clock,
            connection,
            generation,
            stalled: false,
            discarded: false,
            quiet: false,
        }
    }

    pub(super) fn select(&mut self, connection: Connection) {
        if self.connection != connection {
            self.connection = connection;
            self.usb.reset(connection == Connection::Usb);
            self.uart.reset();
            self.stalled = false;
            self.discarded = false;
            self.generation = self.usb.generation();
        }
    }

    pub(super) fn connected(&self) -> bool {
        self.connection == Connection::Serial || self.usb.connected()
    }

    pub(super) fn session_generation(&self) -> u32 {
        if self.connection == Connection::Usb {
            self.usb.generation()
        } else {
            0
        }
    }

    pub(super) fn begin_reply(&mut self) {
        self.begin_reply_for(self.usb.generation());
    }

    pub(super) fn begin_reply_for(&mut self, generation: u32) {
        if self.generation != generation {
            self.generation = generation;
            self.stalled = false;
        }
        self.begin_reply_in_session();
    }

    // Keep the generation observed when the console accepted this session.
    pub(super) fn begin_reply_in_session(&mut self) {
        self.discarded = false;
    }

    pub(super) fn reply_discarded(&self) -> bool {
        self.discarded
    }

    pub(super) fn set_quiet(&mut self, quiet: bool) -> bool {
        core::mem::replace(&mut self.quiet, quiet)
    }

    pub fn connection(&self) -> Connection {
        self.connection
    }

    pub fn serial_baud(&mut self, baud: u32) -> Result<(), Error> {
        self.uart
            .set_console_baud(baud)
            .then_some(())
            .ok_or(Error::Serial)
    }

    pub fn write(&mut self, mut src: &[u8]) -> Result<(), Error> {
        if self.quiet || self.discarded {
            return Ok(());
        }
        if self.connection == Connection::Serial {
            while !src.is_empty() {
                let sent = self.uart.write(src, SERIAL_WRITE_TIMEOUT);
                src = after_write(src, sent)?;
            }
        } else {
            self.write_usb(src)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn usb_session_active(&self, generation: u32) -> bool {
        self.usb.connected() && self.usb.generation() == generation
    }

    fn write_usb(&mut self, mut src: &[u8]) -> Result<(), Error> {
        while !src.is_empty() {
            if !self.usb_session_active(self.generation) {
                self.stalled = false;
                self.discarded = true;
                break;
            }

            // Accept the first available prefix as the probe when stalled.
            // A partial timed write may report progress and a timeout together.
            let probe = self.stalled;
            let started = self.clock.now();
            let timeout = if probe {
                Ticks::ZERO
            } else {
                CONSOLE_WRITE_TIMEOUT
            };
            let sent = self.usb.write(src, timeout);
            if sent > src.len() {
                return Err(Error::InvalidTransfer);
            }
            if !self.usb_session_active(self.generation) {
                self.stalled = false;
                self.discarded = true;
                break;
            }
            if sent == 0
                || (!probe
                    && sent < src.len()
                    && self.clock.now().elapsed_since(started).0 >= timeout.0)
            {
                self.stalled = true;
                self.discarded = true;
                break;
            }
            self.stalled = false;
            src = after_write(src, sent)?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn write_word(&mut self, word: u32) -> Result<(), Error> {
        #[repr(align(4))]
        struct AlignedWord([u8; 4]);
        self.write(&AlignedWord(word.to_le_bytes()).0)
    }

    pub fn print(&mut self, pattern: &[u8], args: &[Arg<'_>]) -> Result<(), Error> {
        if self.quiet || self.discarded {
            return Ok(());
        }
        let mut sink = FormatWriter {
            wire: self,
            error: None,
        };
        match fmt::format(&mut sink, pattern, args, Decimal::Dot) {
            Ok(_) => Ok(()),
            Err(fmt::Error::Sink) if sink.wire.discarded => Ok(()),
            Err(error) => Err(sink.error.unwrap_or(Error::Format(error))),
        }
    }

    pub(super) fn try_read(&mut self) -> Result<Option<u8>, Error> {
        let mut byte = [0];
        let count = match self.connection {
            Connection::Usb => self.usb.read(&mut byte),
            Connection::Serial => self.uart.read(&mut byte, Ticks::ZERO),
        };
        match count {
            0 => Ok(None),
            1 => Ok(Some(byte[0])),
            _ => Err(Error::InvalidTransfer),
        }
    }

    pub(super) fn bridge(&mut self, bytes: &[u8], timeout_ms: u32) -> Result<(), Error> {
        if self.connection != Connection::Usb {
            return Ok(());
        }
        let timeout = Ticks::from_ms(timeout_ms);
        for mut part in [bytes, NEWLINE] {
            while !part.is_empty() {
                let sent = self.uart.write(part, timeout);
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
            let count = self.uart.read(&mut response, timeout);
            if count == 0 {
                return Ok(());
            }
            self.write(response.get(..count).ok_or(Error::InvalidTransfer)?)?;
            if self.discarded {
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
    wire: &'a mut Wire<'io>,
    error: Option<Error>,
}

impl Sink for FormatWriter<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), fmt::Error> {
        match self.wire.write(bytes) {
            Ok(()) if self.wire.discarded => Err(fmt::Error::Sink),
            Ok(()) => Ok(()),
            Err(error) => {
                self.error = Some(error);
                Err(fmt::Error::Sink)
            }
        }
    }
}

pub fn send_region(wire: &mut Wire<'_>, region: Region<'_>) -> Result<(), Error> {
    if wire.connection() != Connection::Usb {
        return Ok(());
    }
    wire.begin_reply();
    let [a, b, c, d, end, lf] = *if region.fill {
        b"fill\r\n"
    } else {
        b"bulk\r\n"
    };
    let [x0, x1] = region.x.to_le_bytes();
    let [y0, y1] = region.y.to_le_bytes();
    let [w0, w1] = region.width.to_le_bytes();
    let [h0, h1] = region.height.to_le_bytes();
    let header = [a, b, c, d, end, lf, x0, x1, y0, y1, w0, w1, h0, h1];
    wire.write(&header)?;
    wire.write(region.pixels)?;
    wire.write(b"ch> \r\n")
}
