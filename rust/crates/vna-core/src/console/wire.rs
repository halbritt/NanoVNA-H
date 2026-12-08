use crate::fmt::{self, Arg, Decimal, Sink};

use super::backend::{Connection, Region, Uart, Usb};

pub const PROMPT: &[u8] = b"ch> ";
pub const NEWLINE: &[u8] = b"\r\n";
pub const BUSY: &[u8] = b"err: busy\r\n";
pub const ERASE: &[u8] = b"\x08 \x08\0";
pub const GREETING: &[u8] = b"\r\nNanoVNA Shell\r\n";

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Error {
    Usb,
    Serial,
    InvalidTransfer,
    Format(fmt::Error),
    Display,
    Storage,
}

pub struct Wire<'a> {
    usb: &'a mut dyn Usb,
    uart: &'a mut dyn Uart,
    connection: Connection,
    quiet: bool,
}

impl<'a> Wire<'a> {
    pub fn new(usb: &'a mut dyn Usb, uart: &'a mut dyn Uart, connection: Connection) -> Self {
        Self {
            usb,
            uart,
            connection,
            quiet: false,
        }
    }

    pub(super) fn select(&mut self, connection: Connection) {
        self.connection = connection;
    }

    pub(super) fn connected(&self) -> bool {
        self.connection == Connection::Serial || self.usb.connected()
    }

    pub(super) fn reset_queues(&mut self) {
        self.usb.reset_queues();
        self.uart.reset_queues();
    }

    pub(super) fn quiet(&mut self) -> Wire<'_> {
        Wire {
            usb: self.usb,
            uart: self.uart,
            connection: self.connection,
            quiet: true,
        }
    }

    pub fn connection(&self) -> Connection {
        self.connection
    }

    pub fn serial_baud(&mut self, baud: u32) -> Result<(), Error> {
        self.uart.set_baud(baud).map_err(|_| Error::Serial)
    }

    pub fn write(&mut self, src: &[u8]) -> Result<(), Error> {
        if self.quiet {
            return Ok(());
        }
        self.write_raw(src)
    }

    fn write_raw(&mut self, mut src: &[u8]) -> Result<(), Error> {
        while !src.is_empty() {
            let sent = match self.connection {
                Connection::Usb => self.usb.write(src).map_err(|_| Error::Usb)?,
                Connection::Serial => self.uart.write(src, None).map_err(|_| Error::Serial)?,
            };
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
        if self.quiet {
            return Ok(());
        }
        let mut sink = FormatWriter {
            wire: self,
            error: None,
        };
        fmt::format(&mut sink, pattern, args, Decimal::Dot)
            .map(|_| ())
            .map_err(|error| sink.error.unwrap_or(Error::Format(error)))
    }

    pub(super) fn try_read(&mut self) -> Result<Option<u8>, Error> {
        match self.connection {
            Connection::Usb => self.usb.try_read().map_err(|_| Error::Usb),
            Connection::Serial => self.uart.try_read().map_err(|_| Error::Serial),
        }
    }

    pub(super) fn bridge(&mut self, bytes: &[u8], timeout_ms: u32) -> Result<(), Error> {
        if self.connection != Connection::Usb {
            return Ok(());
        }
        for mut part in [bytes, NEWLINE] {
            while !part.is_empty() {
                let sent = self
                    .uart
                    .write(part, Some(timeout_ms))
                    .map_err(|_| Error::Serial)?;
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
            let count = self
                .uart
                .read(&mut response, timeout_ms)
                .map_err(|_| Error::Serial)?;
            if count == 0 {
                return Ok(());
            }
            self.write_raw(response.get(..count).ok_or(Error::InvalidTransfer)?)?;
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
        match self.wire.write_raw(bytes) {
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
