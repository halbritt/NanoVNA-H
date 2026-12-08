use core::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};

use vna_hal::Cdc;

use crate::fmt::{self, Arg, Decimal, Sink};

use super::backend::{Connection, DisplayRead, Region, Uart};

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

pub enum Event<'a> {
    Byte(u8),
    Region(Region<'a>),
}

pub struct Wire<'a, C, U> {
    usb: &'a mut C,
    uart: &'a mut U,
    connection: Connection,
    quiet: bool,
}

impl<'a, C: Cdc, U: Uart> Wire<'a, C, U> {
    pub fn new(usb: &'a mut C, uart: &'a mut U, connection: Connection) -> Self {
        Self {
            usb,
            uart,
            connection,
            quiet: false,
        }
    }

    pub(super) fn quiet(&mut self) -> Wire<'_, C, U> {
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

    pub fn reset_uart_queues(&mut self) {
        self.uart.reset_queues();
    }

    pub async fn write(&mut self, src: &[u8]) -> Result<(), Error> {
        if self.quiet {
            return Ok(());
        }
        self.write_raw(src).await
    }

    async fn write_raw(&mut self, mut src: &[u8]) -> Result<(), Error> {
        while !src.is_empty() {
            let sent = match self.connection {
                Connection::Usb => self.usb.write(src).await.map_err(|_| Error::Usb)?,
                Connection::Serial => self
                    .uart
                    .write(src, None)
                    .await
                    .map_err(|_| Error::Serial)?,
            };
            src = after_write(src, sent)?;
        }
        Ok(())
    }

    pub async fn print(&mut self, pattern: &[u8], args: &[Arg<'_>]) -> Result<(), Error> {
        if self.quiet {
            return Ok(());
        }
        let mut field = PrintBuffer {
            bytes: [0; 128],
            used: 0,
        };
        fmt::format(&mut field, pattern, args, Decimal::Dot).map_err(Error::Format)?;
        self.write(&field.bytes[..field.used]).await
    }

    async fn read(&mut self) -> Result<u8, Error> {
        let mut byte = [0];
        let count = match self.connection {
            Connection::Usb => self.usb.read(&mut byte).await.map_err(|_| Error::Usb)?,
            Connection::Serial => self
                .uart
                .read(&mut byte, None)
                .await
                .map_err(|_| Error::Serial)?,
        };
        if count != 1 {
            return Err(Error::InvalidTransfer);
        }
        Ok(byte[0])
    }

    /// Cdc reads and display notification waits must leave pending input
    /// untouched if cancelled before returning Ready.
    pub async fn next<'b>(&mut self, display: &'b impl DisplayRead) -> Result<Event<'b>, Error> {
        if self.connection == Connection::Serial {
            return self.read().await.map(Event::Byte);
        }
        let mut read = pin!(self.read());
        let mut region = pin!(display.next_region());
        poll_fn(|cx| match read.as_mut().poll(cx) {
            Poll::Ready(byte) => Poll::Ready(byte.map(Event::Byte)),
            Poll::Pending => region
                .as_mut()
                .poll(cx)
                .map(|region| Ok(Event::Region(region))),
        })
        .await
    }

    pub(super) async fn bridge(&mut self, bytes: &[u8], timeout_ms: u32) -> Result<(), Error> {
        if self.connection != Connection::Usb {
            return Ok(());
        }
        for mut part in [bytes, NEWLINE] {
            while !part.is_empty() {
                let sent = self
                    .uart
                    .write(part, Some(timeout_ms))
                    .await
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
                .read(&mut response, Some(timeout_ms))
                .await
                .map_err(|_| Error::Serial)?;
            if count == 0 {
                return Ok(());
            }
            self.write_raw(response.get(..count).ok_or(Error::InvalidTransfer)?)
                .await?;
        }
    }
}

fn after_write(src: &[u8], count: usize) -> Result<&[u8], Error> {
    if count == 0 {
        return Err(Error::InvalidTransfer);
    }
    src.get(count..).ok_or(Error::InvalidTransfer)
}

struct PrintBuffer {
    bytes: [u8; 128],
    used: usize,
}
impl Sink for PrintBuffer {
    fn write(&mut self, bytes: &[u8]) -> Result<(), fmt::Error> {
        let end = self.used.checked_add(bytes.len()).ok_or(fmt::Error::Sink)?;
        self.bytes
            .get_mut(self.used..end)
            .ok_or(fmt::Error::Sink)?
            .copy_from_slice(bytes);
        self.used = end;
        Ok(())
    }
}

pub async fn send_region<C: Cdc, U: Uart>(
    wire: &mut Wire<'_, C, U>,
    region: Region<'_>,
) -> Result<(), Error> {
    let opcode = if region.fill {
        b"fill\r\n"
    } else {
        b"bulk\r\n"
    };
    let mut header = [0u8; 14];
    header[..6].copy_from_slice(opcode);
    for (bytes, value) in
        header[6..]
            .chunks_exact_mut(2)
            .zip([region.x, region.y, region.width, region.height])
    {
        bytes.copy_from_slice(&value.to_le_bytes());
    }
    wire.write(&header).await?;
    wire.write(region.pixels).await?;
    wire.write(b"ch> \r\n").await
}
