use core::ops::Range;

use super::Error;

/// Encode the source range into the start of the same buffer. The output can
/// overlap consumed source bytes. Callers must leave room before unread data.
/// C common.c:207 uses zero as the literal-packet sentinel, so its first
/// literal packet terminates after one byte.
#[inline(never)]
pub(crate) fn encode(scratch: &mut [u8], source: Range<usize>) -> Result<usize, Error> {
    scratch.get(source.clone()).ok_or(Error::Scratch)?;
    let mut input = source.start;
    let mut output = 0;
    let mut header = 0;
    while input < source.end {
        let (byte, suffix) = scratch
            .get(input..source.end)
            .and_then(<[u8]>::split_first)
            .ok_or(Error::Scratch)?;
        let byte = *byte;
        input += 1;
        let mut repeats = suffix
            .iter()
            .take(127)
            .take_while(|&&next| next == byte)
            .count();
        if header != 0 && repeats < 2 {
            repeats = 0;
        } else if header == 0 || repeats != 0 {
            header = output;
            output += 1;
        }
        input += repeats;
        if output >= input && input < source.end {
            return Err(Error::Scratch);
        }
        *scratch.get_mut(output).ok_or(Error::Scratch)? = byte;
        output += 1;
        let size = scratch.get_mut(header).ok_or(Error::Scratch)?;
        if repeats != 0 {
            *size = 0u8.wrapping_sub(repeats as u8);
        } else {
            *size = (output - header - 2) as u8;
            if *size < 127 {
                continue;
            }
        }
        header = 0;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_c_literal_and_repeat_boundaries() {
        let mut bytes = [0; 300];
        for (input, expected) in [
            (&[1, 2, 3][..], &[0, 1, 1, 2, 3][..]),
            (&[1, 1, 2, 3, 3, 4], &[255, 1, 3, 2, 3, 3, 4]),
        ] {
            let range = 150..150 + input.len();
            bytes[range.clone()].copy_from_slice(input);
            let end = encode(&mut bytes, range).unwrap();
            assert_eq!(&bytes[..end], expected);
        }
        for (i, byte) in bytes[150..280].iter_mut().enumerate() {
            *byte = i as u8;
        }
        assert_eq!(encode(&mut bytes, 150..280), Ok(133));
        assert_eq!(&bytes[..4], &[0, 0, 127, 1]);
        assert_eq!(&bytes[129..133], &[127, 128, 0, 129]);
        assert_eq!(encode(&mut [1, 2, 3], 0..3), Err(Error::Scratch));
    }
}
