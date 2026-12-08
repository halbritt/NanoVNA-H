use vna_hal::Cdc;

use crate::fmt::Arg;

use super::{
    backend::{Directory, DisplayRead, ScreenRead, SdError, SdFiles, SdReader, Uart},
    wire::{Error, Wire},
};

pub(super) async fn list(
    files: &impl SdFiles,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    pattern: &[u8],
) -> Result<(), Error> {
    let mut directory = match files.list(pattern).await {
        Ok(directory) => directory,
        Err(SdError::NoCard) => return wire.write(b"err: no card\r\n").await,
        Err(_) => return Ok(()),
    };
    let mut result = Ok(());
    while let Ok(Some(entry)) = directory.next().await {
        if entry.name[0] == 0 {
            break;
        }
        result = wire
            .print(
                b"%s %u\r\n",
                &[Arg::Str(&entry.name), Arg::Unsigned(entry.size)],
            )
            .await;
        if result.is_err() {
            break;
        }
    }
    let close = directory.close().await;
    result?;
    close.map_err(|_| Error::Storage)
}

pub(super) async fn read(
    files: &impl SdFiles,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    name: &[u8],
) -> Result<(), Error> {
    let mut file = match files.open(name).await {
        Ok(file) => file,
        Err(SdError::NoCard) => return wire.write(b"err: no card\r\n").await,
        Err(_) => return wire.write(b"err: no file\r\n").await,
    };
    let transfer = file_bytes(&mut file, wire).await;
    let close = file.close().await;
    transfer?;
    close.map_err(|_| Error::Storage)
}

async fn file_bytes(
    file: &mut impl SdReader,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
) -> Result<(), Error> {
    let mut left = file.len();
    wire.write(&left.to_le_bytes()).await?;
    let mut buffer = [0; 128];
    while left != 0 {
        let size = (left as usize).min(buffer.len());
        let got = file
            .read(&mut buffer[..size])
            .await
            .map_err(|_| Error::Storage)?;
        if got == 0 || got > size {
            return Err(Error::Storage);
        }
        wire.write(&buffer[..got]).await?;
        left -= got as u32;
    }
    Ok(())
}

pub(super) async fn delete(
    files: &impl SdFiles,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    name: &[u8],
) -> Result<(), Error> {
    let result = match files.remove(name).await {
        Ok(()) => &b"OK"[..],
        Err(SdError::NoCard) => return wire.write(b"err: no card\r\n").await,
        Err(_) => &b"err"[..],
    };
    wire.print(b"delete: %s %s\r\n", &[Arg::Str(name), Arg::Str(result)])
        .await
}

pub(super) async fn capture(
    display: &impl DisplayRead,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    compressed: bool,
) -> Result<(), Error> {
    let mut view = display.capture().await.map_err(|_| Error::Display)?;
    let (width, height) = view.dimensions();
    if compressed {
        return compressed_capture(&mut view, wire).await;
    }
    for y in 0..height {
        let row = view.row(y).await.map_err(|_| Error::Display)?;
        if row.len() != usize::from(width) * 2 {
            return Err(Error::Display);
        }
        wire.write(row).await?;
    }
    Ok(())
}

async fn compressed_capture(
    view: &mut impl ScreenRead,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
) -> Result<(), Error> {
    let (width, height) = view.dimensions();
    if width > 480 {
        return Err(Error::Display);
    }
    let width_bytes = width.to_le_bytes();
    let height_bytes = height.to_le_bytes();
    wire.write(&[
        b'B',
        b'M',
        width_bytes[0],
        width_bytes[1],
        height_bytes[0],
        height_bytes[1],
        8,
        1,
        64,
        0,
    ])
    .await?;
    let palette = view.palette();
    let mut palette_bytes = [0; 64];
    for (bytes, color) in palette_bytes.chunks_exact_mut(2).zip(palette) {
        bytes.copy_from_slice(&color.to_le_bytes());
    }
    wire.write(&palette_bytes).await?;
    let mut indices = [0u8; 480];
    let mut packed = [0u8; 484];
    for y in 0..height {
        let row = view.row(y).await.map_err(|_| Error::Display)?;
        let width = usize::from(width);
        if row.len() != width * 2 {
            return Err(Error::Display);
        }
        for (slot, pair) in indices.iter_mut().zip(row.chunks_exact(2)) {
            let pixel = u16::from_le_bytes([pair[0], pair[1]]);
            *slot = palette
                .iter()
                .position(|&color| color == pixel)
                .unwrap_or(0) as u8;
        }
        let size = packbits(&indices[..width], &mut packed)?;
        wire.write(&(size as u16).to_le_bytes()).await?;
        wire.write(&packed[..size]).await?;
    }
    Ok(())
}

/// Reproduce the firmware's PackBits split: a run of two stays in a
/// preceding literal packet, while a run at a packet boundary can use RLE.
fn packbits(mut input: &[u8], output: &mut [u8]) -> Result<usize, Error> {
    let mut out = 0;
    let mut literal: Option<usize> = None;
    while let Some(&byte) = input.first() {
        let mut run = input.iter().take(128).take_while(|&&b| b == byte).count();
        if literal.is_some() && run < 3 {
            run = 1;
        }
        if run > 1 {
            output
                .get_mut(out..out + 2)
                .ok_or(Error::Display)?
                .copy_from_slice(&[(1i16 - run as i16) as u8, byte]);
            out += 2;
            literal = None;
        } else {
            let header = if let Some(header) = literal {
                header
            } else {
                let header = out;
                out += 1;
                header
            };
            *output.get_mut(out).ok_or(Error::Display)? = byte;
            output[header] = (out - header - 1) as u8;
            literal = (out - header < 128).then_some(header);
            out += 1;
        }
        input = &input[run..];
    }
    Ok(out)
}
