//! Deterministic scenario output writer (same file contract as T12a):
//! console.bin, NAME.rgb565, NAME.ppm, i2c.trace, lcd.trace, optional flash.bin,
//! events.log, SHA256SUMS, manifest.json.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::limits::SimLimits;

/// Pure-Rust SHA-256 (FIPS 180-4) so host-sim needs zero external crates.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (dst, add) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *dst = dst.wrapping_add(add);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

/// Convert big-endian RGB565 frame bytes to P6 PPM (left-aligned channels, matching T12a).
pub fn rgb565_to_ppm(rgb565: &[u8], width: usize, height: usize) -> Vec<u8> {
    assert_eq!(rgb565.len(), width * height * 2);
    let header = format!("P6\n{width} {height}\n255\n");
    let mut out = Vec::with_capacity(header.len() + width * height * 3);
    out.extend_from_slice(header.as_bytes());
    for px in rgb565.chunks_exact(2) {
        let c = u16::from_be_bytes([px[0], px[1]]);
        out.push(((c >> 8) & 0xF8) as u8);
        out.push(((c >> 3) & 0xFC) as u8);
        out.push(((c << 3) & 0xF8) as u8);
    }
    out
}

pub struct RecordBundle<'a> {
    pub scenario_name: &'a str,
    pub scenario_sha256: &'a str,
    pub board: &'a str,
    pub frame_width: usize,
    pub frame_height: usize,
    pub console: &'a [u8],
    pub frames: Vec<(&'a str, Vec<u8>)>,
    pub i2c_trace: &'a [u8],
    pub lcd_trace: &'a [u8],
    pub flash_bytes: Option<&'a [u8]>,
    pub events_log: &'a str,
    pub limits: SimLimits,
    pub spi_timing: &'a str,
    pub exit_status: i32,
}

impl RecordBundle<'_> {
    pub fn write_to(&self, out_dir: &Path) -> Result<(), String> {
        if out_dir.starts_with("/tmp") || out_dir.starts_with("/var/tmp") {
            return Err(format!("refusing output directory under /tmp: {}", out_dir.display()));
        }
        fs::create_dir_all(out_dir).map_err(|e| format!("mkdir {}: {e}", out_dir.display()))?;
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        files.insert("console.bin".into(), self.console.to_vec());
        files.insert("events.log".into(), self.events_log.as_bytes().to_vec());
        if let Some(fb) = self.flash_bytes {
            files.insert("flash.bin".into(), fb.to_vec());
        }
        files.insert(
            "i2c.trace".into(),
            [b"# tick=10us W <addr7> <bytes...>\n".as_slice(), self.i2c_trace].concat(),
        );
        files.insert(
            "lcd.trace".into(),
            [b"# tick=10us crc=CRC-32/ISO-HDLC\n".as_slice(), self.lcd_trace].concat(),
        );
        for (name, rgb565) in &self.frames {
            files.insert(format!("{name}.rgb565"), rgb565.clone());
            files.insert(
                format!("{name}.ppm"),
                rgb565_to_ppm(rgb565, self.frame_width, self.frame_height),
            );
        }

        let mut sums = String::new();
        for (fname, data) in &files {
            fs::write(out_dir.join(fname), data)
                .map_err(|e| format!("write {fname}: {e}"))?;
            sums.push_str(&format!("{}  {fname}\n", sha256_hex(data)));
        }
        fs::write(out_dir.join("SHA256SUMS"), &sums)
            .map_err(|e| format!("write SHA256SUMS: {e}"))?;

        let float_note = if self.board == "F303" {
            "Host x86-64 IEEE-754 floats; ARM F303 Cortex-M4F FPU bit-exactness is owned by T12 Unicorn"
        } else {
            "Host x86-64 IEEE-754 floats; ARM F072 libgcc bit-exactness is owned by T12 Unicorn"
        };
        let manifest = format!(
            "{{\n  \"board\": \"{}\",\n  \"exit_status\": {},\n  \"float_note\": \"{}\",\n  \"limits\": {{\n    \"max_console_bytes\": {},\n    \"max_interrupts_per_directive\": {},\n    \"max_loop_steps\": {},\n    \"max_trace_bytes\": {},\n    \"max_virtual_ticks\": {}\n  }},\n  \"scenario\": \"{}\",\n  \"scenario_sha256\": \"{}\",\n  \"schema\": \"nanovna-host-sim/1\",\n  \"spi_timing\": \"{}\",\n  \"tick_unit\": \"10us\"\n}}\n",
            self.board,
            self.exit_status,
            float_note,
            self.limits.max_console_bytes,
            self.limits.max_interrupts_per_directive,
            self.limits.max_loop_steps,
            self.limits.max_trace_bytes,
            self.limits.max_virtual_ticks,
            self.scenario_name,
            self.scenario_sha256,
            self.spi_timing,
        );
        fs::write(out_dir.join("manifest.json"), manifest)
            .map_err(|e| format!("write manifest.json: {e}"))?;
        Ok(())
    }
}
