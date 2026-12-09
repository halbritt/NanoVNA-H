//! Strict parser for `nanovna-scenario 1` scripts (shared with T12a).
//! Refuses unknown/repeated header directives, bad durations, missing `end`,
//! or trailing lines with a clear parse error (CLI exit 2).

use crate::limits::{DEFAULT_WAIT_LIMIT_TICKS, MAX_WAIT_LIMIT_TICKS};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoardKind {
    F072,
    F303,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToneDutSpec {
    pub refl: f64,
    pub trans: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Directive {
    RunFor { line: usize, ticks: u64 },
    RunUntilConsoleWait { line: usize, limit_ticks: u64 },
    Send { line: usize, bytes: Vec<u8> },
    Frame { line: usize, name: String },
    ExpectCapture { line: usize },
    ExpectMagnitudeScan { line: usize, s11: Option<f64>, s21: Option<f64>, tol: f64 },
    ExpectMagnitudeData { line: usize, mag: f64, points: usize, tol: f64 },
    ExpectReply { line: usize, bytes: Vec<u8> },
    ExpectFlashRecord { line: usize, at: u32, size: u32, magic: u32 },
    ExpectFlashErased { line: usize, at: u32, size: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scenario {
    pub name: String,
    pub board: BoardKind,
    pub dut: ToneDutSpec,
    pub directives: Vec<Directive>,
}

enum Token {
    Word(String),
    Quoted(Vec<u8>),
}

fn tokenize(line: &str, lineno: usize) -> Result<Vec<Token>, String> {
    let bytes = line.as_bytes();
    for &b in bytes {
        if b != b'\t' && b != b'\r' && b != b'\n' && !(0x20..=0x7e).contains(&b) {
            return Err(format!("line {lineno}: non-ASCII or control byte 0x{b:02x}"));
        }
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        }
        if i >= bytes.len() || matches!(bytes[i], b'#' | b'\r' | b'\n') {
            break;
        }
        if bytes[i] == b'"' {
            i += 1;
            let mut raw = Vec::new();
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    i += 1;
                    closed = true;
                    break;
                }
                if bytes[i] == b'\\' {
                    i += 1;
                    if i >= bytes.len() {
                        return Err(format!("line {lineno}: unterminated escape"));
                    }
                    raw.push(b'\\');
                    raw.push(bytes[i]);
                    i += 1;
                } else {
                    if bytes[i] < 0x20 || bytes[i] > 0x7e {
                        return Err(format!(
                            "line {lineno}: raw control or non-ASCII byte 0x{:02x} in a string (use \\xHH)",
                            bytes[i]
                        ));
                    }
                    raw.push(bytes[i]);
                    i += 1;
                }
            }
            if !closed {
                return Err(format!("line {lineno}: unterminated string"));
            }
            if i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'#' | b'\r' | b'\n') {
                return Err(format!("line {lineno}: text after quoted string"));
            }
            out.push(Token::Quoted(raw));
        } else {
            let start = i;
            while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'#' | b'\r' | b'\n') {
                if bytes[i] == b'"' {
                    return Err(format!("line {lineno}: unexpected quote inside token"));
                }
                i += 1;
            }
            out.push(Token::Word(line[start..i].to_string()));
        }
    }
    Ok(out)
}

fn unescape(b: &[u8], lineno: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= b.len() {
            return Err(format!("line {lineno}: trailing backslash"));
        }
        match b[i] {
            b'r' => { out.push(b'\r'); i += 1; }
            b'n' => { out.push(b'\n'); i += 1; }
            b't' => { out.push(b'\t'); i += 1; }
            b'\\' => { out.push(b'\\'); i += 1; }
            b'"' => { out.push(b'"'); i += 1; }
            b'x' => {
                if i + 2 >= b.len() {
                    return Err(format!("line {lineno}: short \\xHH escape"));
                }
                let hex = std::str::from_utf8(&b[i + 1..i + 3])
                    .map_err(|_| format!("line {lineno}: invalid hex escape"))?;
                let v = u8::from_str_radix(hex, 16)
                    .map_err(|_| format!("line {lineno}: bad hex escape \\x{hex}"))?;
                out.push(v);
                i += 3;
            }
            c => return Err(format!("line {lineno}: unknown escape \\{}", c as char)),
        }
    }
    Ok(out)
}

fn parse_duration_ticks(tok: &str, lineno: usize) -> Result<u64, String> {
    let parse_strict_digits = |n: &str| -> Result<u64, String> {
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("line {lineno}: bad duration {tok}"));
        }
        n.parse::<u64>().map_err(|_| format!("line {lineno}: bad duration {tok}"))
    };
    let (num_s, ticks) = if let Some(n) = tok.strip_suffix("us") {
        let v = parse_strict_digits(n)?;
        if v % 10 != 0 {
            return Err(format!("line {lineno}: duration {tok} is not a whole number of 10 us ticks"));
        }
        (n, v / 10)
    } else if let Some(n) = tok.strip_suffix("ms") {
        let v = parse_strict_digits(n)?;
        (n, v.checked_mul(100).ok_or_else(|| format!("line {lineno}: duration overflow"))?)
    } else if let Some(n) = tok.strip_suffix('s') {
        let v = parse_strict_digits(n)?;
        (n, v.checked_mul(100_000).ok_or_else(|| format!("line {lineno}: duration overflow"))?)
    } else {
        return Err(format!("line {lineno}: duration {tok} missing us/ms/s suffix"));
    };
    if num_s.is_empty() || ticks == 0 || ticks > MAX_WAIT_LIMIT_TICKS {
        return Err(format!("line {lineno}: duration {tok} out of allowed bounds"));
    }
    Ok(ticks)
}

fn parse_kv_f64(tok: &str, key: &str, lineno: usize) -> Result<f64, String> {
    let val = tok
        .strip_prefix(key)
        .and_then(|s| s.strip_prefix('='))
        .ok_or_else(|| format!("line {lineno}: expected {key}=<float>, got {tok}"))?;
    let f: f64 = val.parse().map_err(|_| format!("line {lineno}: bad float {tok}"))?;
    if !f.is_finite() || f < 0.0 {
        return Err(format!("line {lineno}: non-finite or negative {tok}"));
    }
    Ok(f)
}

fn parse_kv_u32(tok: &str, key: &str, lineno: usize) -> Result<u32, String> {
    let val = tok
        .strip_prefix(key)
        .and_then(|s| s.strip_prefix('='))
        .ok_or_else(|| format!("line {lineno}: expected {key}=N, got {tok}"))?;
    let parsed = if let Some(hex) = val.strip_prefix("0x").or_else(|| val.strip_prefix("0X")) {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("line {lineno}: bad {tok}"));
        }
        u32::from_str_radix(hex, 16)
    } else {
        if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("line {lineno}: bad u32 {tok}"));
        }
        val.parse::<u32>()
    };
    parsed.map_err(|_| format!("line {lineno}: bad u32 {tok}"))
}

pub fn parse_scenario(text: &str) -> Result<Scenario, String> {
    let mut header_step = 0u8;
    let mut name = String::new();
    let mut board = BoardKind::F072;
    let mut dut = ToneDutSpec { refl: 0.0, trans: 0.0 };
    let mut directives = Vec::new();
    let mut seen_frames = std::collections::BTreeSet::new();
    let mut ended = false;

    let has_trailing_nl = text.ends_with('\n');
    let mut parts: Vec<&str> = if text.is_empty() { Vec::new() } else { text.split('\n').collect() };
    if has_trailing_nl {
        parts.pop();
    }
    let total_lines = parts.len();
    for (idx, mut raw_line) in parts.into_iter().enumerate() {
        let lineno = idx + 1;
        let is_terminated = (lineno < total_lines) || has_trailing_nl;
        if is_terminated {
            if let Some(stripped) = raw_line.strip_suffix('\r') {
                raw_line = stripped;
            }
        }
        if raw_line.as_bytes().contains(&b'\r') {
            return Err(format!("line {lineno}: bare carriage return (CR) inside line"));
        }
        let toks = tokenize(raw_line, lineno)?;
        if toks.is_empty() {
            continue;
        }
        if ended {
            return Err(format!("line {lineno}: directive after 'end'"));
        }
        let w = |i: usize| match toks.get(i) {
            Some(Token::Word(s)) => Some(s.as_str()),
            _ => None,
        };
        match header_step {
            0 => {
                if lineno != 1 || toks.len() != 2 || w(0) != Some("nanovna-scenario") || w(1) != Some("1") {
                    return Err(format!("line {lineno}: first line must be 'nanovna-scenario 1'"));
                }
                header_step = 1;
            }
            1 => {
                if toks.len() != 2 || w(0) != Some("scenario") || w(1).is_none() {
                    return Err(format!("line {lineno}: expected 'scenario NAME'"));
                }
                let sname = w(1).unwrap();
                if sname.is_empty()
                    || sname.len() >= 64
                    || !sname.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    return Err(format!("line {lineno}: bad scenario name '{sname}'"));
                }
                name = sname.to_string();
                header_step = 2;
            }
            2 => {
                if toks.len() != 2 || w(0) != Some("board") {
                    return Err(format!("line {lineno}: expected 'board F072|F303'"));
                }
                board = match w(1) {
                    Some("F072") => BoardKind::F072,
                    Some("F303") => BoardKind::F303,
                    other => return Err(format!("line {lineno}: unknown board '{}'", other.unwrap_or("<quoted>"))),
                };
                header_step = 3;
            }
            3 => {
                if toks.len() != 4 || w(0) != Some("dut") || w(1) != Some("tone") || w(2).is_none() || w(3).is_none() {
                    return Err(format!("line {lineno}: expected 'dut tone refl=X trans=Y'"));
                }
                dut = ToneDutSpec {
                    refl: parse_kv_f64(w(2).unwrap(), "refl", lineno)?,
                    trans: parse_kv_f64(w(3).unwrap(), "trans", lineno)?,
                };
                header_step = 4;
            }
            _ => match w(0) {
                Some("end") if toks.len() == 1 => ended = true,
                Some("run") if w(1) == Some("for") && toks.len() == 3 && w(2).is_some() => {
                    let ticks = parse_duration_ticks(w(2).unwrap(), lineno)?;
                    directives.push(Directive::RunFor { line: lineno, ticks });
                }
                Some("run") if w(1) == Some("until") && w(2) == Some("console-wait") => {
                    let limit_ticks = if toks.len() == 3 {
                        DEFAULT_WAIT_LIMIT_TICKS
                    } else if toks.len() == 5 && w(3) == Some("limit") && w(4).is_some() {
                        parse_duration_ticks(w(4).unwrap(), lineno)?
                    } else {
                        return Err(format!("line {lineno}: bad 'run until console-wait' syntax"));
                    };
                    directives.push(Directive::RunUntilConsoleWait { line: lineno, limit_ticks });
                }
                Some("send") if toks.len() == 2 => match &toks[1] {
                    Token::Quoted(raw) => {
                        let bytes = unescape(raw, lineno)?;
                        if bytes.is_empty() {
                            return Err(format!("line {lineno}: empty send"));
                        }
                        directives.push(Directive::Send { line: lineno, bytes });
                    }
                    _ => return Err(format!("line {lineno}: 'send' requires a quoted string")),
                },
                Some("frame") if toks.len() == 2 && w(1).is_some() => {
                    let fname = w(1).unwrap().to_string();
                    if fname.is_empty()
                        || fname.len() >= 64
                        || !fname.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
                    {
                        return Err(format!("line {lineno}: bad frame name '{fname}'"));
                    }
                    if !seen_frames.insert(fname.clone()) {
                        return Err(format!("line {lineno}: repeated frame '{fname}'"));
                    }
                    directives.push(Directive::Frame { line: lineno, name: fname });
                }
                Some("expect-capture") if toks.len() == 1 => {
                    directives.push(Directive::ExpectCapture { line: lineno });
                }
                Some("expect-magnitude") if w(1) == Some("scan") => {
                    let (mut s11, mut s21, mut tol) = (None, None, None);
                    for tok in &toks[2..] {
                        let Token::Word(tok) = tok else {
                            return Err(format!("line {lineno}: unexpected string"));
                        };
                        if tok.starts_with("s11=") {
                            if s11.is_some() { return Err(format!("line {lineno}: duplicate s11=")); }
                            s11 = Some(parse_kv_f64(tok, "s11", lineno)?);
                        } else if tok.starts_with("s21=") {
                            if s21.is_some() { return Err(format!("line {lineno}: duplicate s21=")); }
                            s21 = Some(parse_kv_f64(tok, "s21", lineno)?);
                        } else if tok.starts_with("tol=") {
                            if tol.is_some() { return Err(format!("line {lineno}: duplicate tol=")); }
                            tol = Some(parse_kv_f64(tok, "tol", lineno)?);
                        } else {
                            return Err(format!("line {lineno}: unknown scan key '{tok}'"));
                        }
                    }
                    let tol = tol.ok_or_else(|| format!("line {lineno}: missing tol="))?;
                    if s11.is_none() && s21.is_none() {
                        return Err(format!("line {lineno}: scan check needs s11= or s21="));
                    }
                    directives.push(Directive::ExpectMagnitudeScan { line: lineno, s11, s21, tol });
                }
                Some("expect-magnitude") if w(1) == Some("data") => {
                    let (mut mag, mut points, mut tol) = (None, None, None);
                    for tok in &toks[2..] {
                        let Token::Word(tok) = tok else {
                            return Err(format!("line {lineno}: unexpected string"));
                        };
                        if tok.starts_with("s=") {
                            if mag.is_some() { return Err(format!("line {lineno}: duplicate s=")); }
                            mag = Some(parse_kv_f64(tok, "s", lineno)?);
                        } else if let Some(p) = tok.strip_prefix("points=") {
                            if points.is_some() { return Err(format!("line {lineno}: duplicate points=")); }
                            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                                return Err(format!("line {lineno}: bad points={p}"));
                            }
                            let n: usize = p.parse().map_err(|_| format!("line {lineno}: bad points={p}"))?;
                            if n == 0 || n > 100_000 { return Err(format!("line {lineno}: points out of range")); }
                            points = Some(n);
                        } else if tok.starts_with("tol=") {
                            if tol.is_some() { return Err(format!("line {lineno}: duplicate tol=")); }
                            tol = Some(parse_kv_f64(tok, "tol", lineno)?);
                        } else {
                            return Err(format!("line {lineno}: unknown data key '{tok}'"));
                        }
                    }
                    directives.push(Directive::ExpectMagnitudeData {
                        line: lineno,
                        mag: mag.ok_or_else(|| format!("line {lineno}: missing s="))?,
                        points: points.ok_or_else(|| format!("line {lineno}: missing points="))?,
                        tol: tol.ok_or_else(|| format!("line {lineno}: missing tol="))?,
                    });
                }
                Some("expect-reply") if toks.len() == 2 => match &toks[1] {
                    Token::Quoted(raw) => {
                        let bytes = unescape(raw, lineno)?;
                        directives.push(Directive::ExpectReply { line: lineno, bytes });
                    }
                    _ => return Err(format!("line {lineno}: expected 'expect-reply \"BYTES\"'")),
                },
                Some("expect-flash") if w(1) == Some("record") && toks.len() == 5 => {
                    let at = parse_kv_u32(w(2).ok_or_else(|| format!("line {lineno}: expected at="))?, "at", lineno)?;
                    let size = parse_kv_u32(w(3).ok_or_else(|| format!("line {lineno}: expected size="))?, "size", lineno)?;
                    let magic = parse_kv_u32(w(4).ok_or_else(|| format!("line {lineno}: expected magic="))?, "magic", lineno)?;
                    if !at.is_multiple_of(4) || !size.is_multiple_of(4) || size < 8 {
                        return Err(format!("line {lineno}: record needs word-aligned at=/size= and size >= 8"));
                    }
                    directives.push(Directive::ExpectFlashRecord { line: lineno, at, size, magic });
                }
                Some("expect-flash") if w(1) == Some("erased") && toks.len() == 4 => {
                    let at = parse_kv_u32(w(2).ok_or_else(|| format!("line {lineno}: expected at="))?, "at", lineno)?;
                    let size = parse_kv_u32(w(3).ok_or_else(|| format!("line {lineno}: expected size="))?, "size", lineno)?;
                    if size == 0 {
                        return Err(format!("line {lineno}: size=0 checks nothing"));
                    }
                    directives.push(Directive::ExpectFlashErased { line: lineno, at, size });
                }
                _ => return Err(format!("line {lineno}: unknown or invalid directive '{}'", raw_line.trim())),
            },
        }
    }
    if header_step < 4 {
        return Err("incomplete scenario header (need nanovna-scenario 1, scenario, board, dut)".into());
    }
    if !ended {
        return Err("missing required 'end' directive".into());
    }
    Ok(Scenario { name, board, dut, directives })
}
