//! Shared by `math_golden.rs` and `dsp_golden.rs`: the record format of the
//! vector files and the generators `vectors.py` uses for large inputs.

/// `(name, hexadecimal fields)` for every record line.
pub fn records(text: &'static str) -> impl Iterator<Item = (&'static str, Vec<u64>)> {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let name = fields.next().expect("record name");
            let values = fields
                .map(|f| u64::from_str_radix(f, 16).expect("hexadecimal field"))
                .collect();
            (name, values)
        })
}

/// Bit equality, with all NaNs equal: payloads depend on the float runtime.
pub fn same(got: u32, want: u32) -> bool {
    got == want || (f32::from_bits(got).is_nan() && f32::from_bits(want).is_nan())
}

/// The xorshift32 stream of `vectors.py`.
pub struct Stream(pub u32);

impl Stream {
    pub fn next_word(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// 64-bit FNV-1a.
pub fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, byte| {
        (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
