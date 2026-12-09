//! Shared `nanovna-fixture 1` parser and column-rule verifier for `vna-core`
//! integration tests (`docs/rust-port/VERIFICATION.md`,
//! `tests/reference-c/py/{fixture,verify}.py`).
//!
//! `Fixture::parse` checks every token of every row against its declared
//! column type using the `verify.py::check_type` rules (`str`, `u32`, `i32`,
//! `u64`, `i64`, `i16`, `x32`, `x64`, `f32`, `f64`, `bytes`). Compared with
//! `fixture.py`, `Fixture::parse` is intentionally stricter on four structural
//! forms absent from committed fixtures: empty header values (`# target: `),
//! `\r` anywhere including notes/headers, `# rows: 0`, and dynamic array
//! widths (`T[u]`, `i16[96*nblocks]`).
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Resolves a path relative to `rust/fixtures/`.
pub fn fixture_path(relpath: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(relpath)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub typ: String,
    pub offset: usize,
    pub width: usize,
}

impl Column {
    fn base_type(&self) -> &str {
        self.typ
            .split_once('[')
            .map_or(self.typ.as_str(), |(b, _)| b)
    }
}

#[derive(Clone, Debug)]
pub struct Fixture {
    pub subject: String,
    pub target: String,
    pub oracle: String,
    pub seed: String,
    pub notes: Vec<String>,
    columns: Vec<Column>,
    total_tokens: usize,
    rows: Vec<Vec<String>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    row_index: usize,
    tokens: &'a [String],
}

const KNOWN_BASE_TYPES: [&str; 11] = [
    "str", "u32", "i32", "u64", "i64", "i16", "x32", "x64", "f32", "f64", "bytes",
];

fn is_valid_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_lowercase() || bytes[0] == b'_')
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

fn is_printable_str_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn is_lower_hex(s: &str, digits: usize) -> bool {
    s.len() == digits + 2
        && s.starts_with("0x")
        && s.as_bytes()[2..]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

fn is_valid_bytes_token(s: &str) -> bool {
    s == "-"
        || (!s.is_empty()
            && s.len().is_multiple_of(2)
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

fn is_strict_unsigned_decimal(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    !bytes.is_empty()
        && bytes.iter().all(u8::is_ascii_digit)
        && (bytes.len() == 1 || bytes[0] != b'0')
}

fn is_strict_signed_decimal(tok: &str) -> bool {
    if tok == "0" {
        return true;
    }
    let digits = tok.strip_prefix('-').unwrap_or(tok);
    let bytes = digits.as_bytes();
    !bytes.is_empty() && bytes[0] != b'0' && bytes.iter().all(u8::is_ascii_digit)
}

fn check_unsigned<T: std::str::FromStr>(tok: &str) -> Result<(), &'static str> {
    if !is_strict_unsigned_decimal(tok) {
        return Err("invalid strict unsigned decimal");
    }
    tok.parse::<T>()
        .map(|_| ())
        .map_err(|_| "unsigned integer out of range")
}

fn check_signed<T: std::str::FromStr>(tok: &str) -> Result<(), &'static str> {
    if !is_strict_signed_decimal(tok) {
        return Err("invalid strict signed decimal");
    }
    tok.parse::<T>()
        .map(|_| ())
        .map_err(|_| "signed integer out of range")
}

fn validate_token(base: &str, tok: &str) -> Result<(), &'static str> {
    match base {
        "str" if is_printable_str_token(tok) => Ok(()),
        "str" => Err("expected printable ASCII [!-~]+"),
        "u32" => check_unsigned::<u32>(tok),
        "u64" => check_unsigned::<u64>(tok),
        "i16" => check_signed::<i16>(tok),
        "i32" => check_signed::<i32>(tok),
        "i64" => check_signed::<i64>(tok),
        "x32" | "f32" if is_lower_hex(tok, 8) => Ok(()),
        "x32" | "f32" => Err("expected 0x + 8 lowercase hex digits"),
        "x64" | "f64" if is_lower_hex(tok, 16) => Ok(()),
        "x64" | "f64" => Err("expected 0x + 16 lowercase hex digits"),
        "bytes" if is_valid_bytes_token(tok) => Ok(()),
        "bytes" => Err("expected \"-\" or non-empty even-length lowercase hex"),
        _ => Err("unknown column base type"),
    }
}

pub fn parse_f32_hex(tok: &str, ctx: &str) -> Result<u32, String> {
    if !is_lower_hex(tok, 8) {
        return Err(format!(
            "{ctx}: expected 0x + 8 lowercase hex digits for f32, got {tok:?}"
        ));
    }
    u32::from_str_radix(&tok[2..], 16).map_err(|e| format!("{ctx}: bad f32 hex {tok:?}: {e}"))
}

pub fn parse_f64_hex(tok: &str, ctx: &str) -> Result<f64, String> {
    if !is_lower_hex(tok, 16) {
        return Err(format!(
            "{ctx}: expected 0x + 16 lowercase hex digits for f64, got {tok:?}"
        ));
    }
    u64::from_str_radix(&tok[2..], 16)
        .map(f64::from_bits)
        .map_err(|e| format!("{ctx}: bad f64 hex {tok:?}: {e}"))
}

pub fn parse_strict_u32(tok: &str, ctx: &str) -> Result<u32, String> {
    if !is_strict_unsigned_decimal(tok) {
        return Err(format!("{ctx}: invalid strict decimal u32 {tok:?}"));
    }
    tok.parse()
        .map_err(|e| format!("{ctx}: u32 out of range {tok:?}: {e}"))
}

pub fn parse_strict_usize(tok: &str, ctx: &str) -> Result<usize, String> {
    if !is_strict_unsigned_decimal(tok) {
        return Err(format!("{ctx}: invalid strict decimal count {tok:?}"));
    }
    tok.parse()
        .map_err(|e| format!("{ctx}: count out of range {tok:?}: {e}"))
}

fn parse_columns(spec: &str, where_label: &str) -> Result<(Vec<Column>, usize), String> {
    if spec.is_empty() {
        return Err(format!("{where_label}: empty columns header"));
    }
    let mut cols: Vec<Column> = Vec::new();
    let mut offset = 0usize;
    for tok in spec.split(' ') {
        let Some((name, typ)) = tok.split_once(':') else {
            return Err(format!("{where_label}: bad column specification {tok:?}"));
        };
        if !is_valid_ident(name) {
            return Err(format!("{where_label}: bad column name {name:?}"));
        }
        if cols.iter().any(|c| c.name == name) {
            return Err(format!("{where_label}: column {name:?} appears twice"));
        }
        let (base, width) = if let Some((base, rest)) = typ.split_once('[') {
            let Some(count) = rest.strip_suffix(']') else {
                return Err(format!("{where_label}: bad array column {tok:?}"));
            };
            let n = parse_strict_usize(count, &format!("{where_label}: column {name}"))?;
            (base, n)
        } else {
            (typ, 1)
        };
        if !KNOWN_BASE_TYPES.contains(&base) {
            return Err(format!("{where_label}: unknown column type {typ:?}"));
        }
        cols.push(Column {
            name: name.to_owned(),
            typ: typ.to_owned(),
            offset,
            width,
        });
        offset = offset
            .checked_add(width)
            .ok_or_else(|| format!("{where_label}: column token count overflow"))?;
    }
    Ok((cols, offset))
}

impl Fixture {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Self::parse(&text, &path.display().to_string())
    }

    pub fn parse(text: &str, where_label: &str) -> Result<Self, String> {
        if text.is_empty() {
            return Err(format!("{where_label}: empty file"));
        }
        if !text.ends_with('\n') {
            return Err(format!(
                "{where_label}: the last line does not end with a newline"
            ));
        }
        if text.contains('\r') {
            return Err(format!("{where_label}: CR line endings are not allowed"));
        }
        let lines: Vec<&str> = text[..text.len() - 1].split('\n').collect();
        if lines[0] != "# nanovna-fixture 1" {
            return Err(format!(
                "{where_label}: line 1 is {:?}, expected \"# nanovna-fixture 1\"",
                lines[0]
            ));
        }

        const KEYS: [&str; 6] = ["subject", "target", "oracle", "seed", "columns", "rows"];
        let mut header = BTreeMap::new();
        let mut idx = 1usize;
        for key in KEYS {
            let prefix = format!("# {key}: ");
            let Some(&line) = lines.get(idx) else {
                return Err(format!(
                    "{where_label}: line {} is EOF, expected {prefix:?}",
                    idx + 1
                ));
            };
            let Some(value) = line.strip_prefix(&prefix) else {
                return Err(format!(
                    "{where_label}: line {} is {:?}, expected {prefix:?}",
                    idx + 1,
                    line
                ));
            };
            if value.is_empty() {
                return Err(format!("{where_label}: empty header {key:?}"));
            }
            header.insert(key, value);
            idx += 1;
        }
        let mut notes = Vec::new();
        while idx < lines.len() {
            if let Some(note) = lines[idx].strip_prefix("# note: ") {
                notes.push(note.to_owned());
                idx += 1;
            } else {
                break;
            }
        }

        let (columns, total_tokens) = parse_columns(header["columns"], where_label)?;
        let expected_rows =
            parse_strict_usize(header["rows"], &format!("{where_label}: rows header"))?;
        if expected_rows == 0 {
            return Err(format!("{where_label}: fixture has 0 rows"));
        }

        let data_lines = &lines[idx..];
        let mut rows = Vec::with_capacity(data_lines.len());
        for (row_idx, &line) in data_lines.iter().enumerate() {
            let line_no = idx + row_idx + 1;
            if line.trim().is_empty() {
                return Err(format!("{where_label}:{line_no}: blank line among rows"));
            }
            if line.starts_with('#') {
                return Err(format!(
                    "{where_label}:{line_no}: header or comment line among rows"
                ));
            }
            let tokens: Vec<String> = line.split(' ').map(str::to_owned).collect();
            if tokens
                .iter()
                .any(|t| t.is_empty() || t.bytes().any(|b| b.is_ascii_whitespace()))
            {
                return Err(format!(
                    "{where_label}:{line_no}: tokens must be separated by single ASCII spaces"
                ));
            }
            if tokens.len() != total_tokens {
                return Err(format!(
                    "{where_label}:{line_no}: row has {} tokens, columns take {total_tokens}",
                    tokens.len()
                ));
            }
            for col in &columns {
                let base = col.base_type();
                for tok in &tokens[col.offset..col.offset + col.width] {
                    validate_token(base, tok).map_err(|reason| {
                        format!(
                            "{where_label}:{line_no}: column {:?} ({base}): {reason}, got {tok:?}",
                            col.name
                        )
                    })?;
                }
            }
            rows.push(tokens);
        }
        if rows.len() != expected_rows {
            return Err(format!(
                "{where_label}: rows header says {expected_rows}, file has {} rows",
                rows.len()
            ));
        }

        Ok(Self {
            subject: header["subject"].to_owned(),
            target: header["target"].to_owned(),
            oracle: header["oracle"].to_owned(),
            seed: header["seed"].to_owned(),
            notes,
            columns,
            total_tokens,
            rows,
        })
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn column(&self, name: &str, expected_type: &str) -> Result<&Column, String> {
        let col = self
            .columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| format!("{}: missing column {name:?}", self.subject))?;
        if col.typ != expected_type {
            return Err(format!(
                "{}: column {name:?} has type {:?}, expected {expected_type:?}",
                self.subject, col.typ
            ));
        }
        Ok(col)
    }

    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        self.rows.iter().enumerate().map(|(row_index, tokens)| Row {
            row_index,
            tokens: tokens.as_slice(),
        })
    }
}

impl<'a> Row<'a> {
    pub fn index(&self) -> usize {
        self.row_index
    }

    fn slice(&self, col: &Column) -> Result<&'a [String], String> {
        let end = col.offset + col.width;
        self.tokens.get(col.offset..end).ok_or_else(|| {
            format!(
                "row {}: column {:?} out of bounds ({}..{} of {})",
                self.row_index,
                col.name,
                col.offset,
                end,
                self.tokens.len()
            )
        })
    }

    fn check_scalar(&self, col: &Column, expected_type: &str) -> Result<&'a str, String> {
        if col.typ != expected_type || col.width != 1 {
            return Err(format!(
                "row {}: column {:?} has type {:?}, expected scalar {expected_type:?}",
                self.row_index, col.name, col.typ
            ));
        }
        Ok(self.slice(col)?[0].as_str())
    }

    fn check_array(&self, col: &Column, base: &str) -> Result<&'a [String], String> {
        let prefix = format!("{base}[");
        if !col.typ.starts_with(&prefix) {
            return Err(format!(
                "row {}: column {:?} has type {:?}, expected {base}[N]",
                self.row_index, col.name, col.typ
            ));
        }
        self.slice(col)
    }

    pub fn str(&self, col: &Column) -> Result<&'a str, String> {
        let tok = self.check_scalar(col, "str")?;
        if !is_printable_str_token(tok) {
            return Err(format!(
                "row {} {}: invalid str token {tok:?}",
                self.row_index, col.name
            ));
        }
        Ok(tok)
    }

    pub fn strs(&self, col: &Column) -> Result<Vec<&'a str>, String> {
        let slice = self.check_array(col, "str")?;
        let mut out = Vec::with_capacity(slice.len());
        for (i, tok) in slice.iter().enumerate() {
            if !is_printable_str_token(tok) {
                return Err(format!(
                    "row {} {}[{i}]: invalid str token {tok:?}",
                    self.row_index, col.name
                ));
            }
            out.push(tok.as_str());
        }
        Ok(out)
    }

    pub fn u32(&self, col: &Column) -> Result<u32, String> {
        let tok = self.check_scalar(col, "u32")?;
        parse_strict_u32(tok, &format!("row {} {}", self.row_index, col.name))
    }

    pub fn u32s(&self, col: &Column) -> Result<Vec<u32>, String> {
        let slice = self.check_array(col, "u32")?;
        slice
            .iter()
            .enumerate()
            .map(|(i, tok)| {
                parse_strict_u32(tok, &format!("row {} {}[{i}]", self.row_index, col.name))
            })
            .collect()
    }

    pub fn f32_bits(&self, col: &Column) -> Result<u32, String> {
        let tok = self.check_scalar(col, "f32")?;
        parse_f32_hex(tok, &format!("row {} {}", self.row_index, col.name))
    }

    pub fn f32_bits_vec(&self, col: &Column) -> Result<Vec<u32>, String> {
        let slice = self.check_array(col, "f32")?;
        slice
            .iter()
            .enumerate()
            .map(|(i, tok)| {
                parse_f32_hex(tok, &format!("row {} {}[{i}]", self.row_index, col.name))
            })
            .collect()
    }

    pub fn f32_pair(&self, col: &Column) -> Result<[f32; 2], String> {
        let bits = self.f32_bits_vec(col)?;
        if bits.len() != 2 {
            return Err(format!(
                "row {} {}: expected f32[2], got {} values",
                self.row_index,
                col.name,
                bits.len()
            ));
        }
        Ok([f32::from_bits(bits[0]), f32::from_bits(bits[1])])
    }

    pub fn f64(&self, col: &Column) -> Result<f64, String> {
        let tok = self.check_scalar(col, "f64")?;
        parse_f64_hex(tok, &format!("row {} {}", self.row_index, col.name))
    }

    pub fn f64_vec(&self, col: &Column) -> Result<Vec<f64>, String> {
        let slice = self.check_array(col, "f64")?;
        slice
            .iter()
            .enumerate()
            .map(|(i, tok)| {
                parse_f64_hex(tok, &format!("row {} {}[{i}]", self.row_index, col.name))
            })
            .collect()
    }
}

/// Exact comparison of `|Fraction(got) - Fraction(exact)| <= Fraction(tol)`
/// for finite binary32 `got` and finite binary64 `exact`, `tol >= 0`, using
/// Knuth's error-free TwoSum (`a + b = s + e` exactly in IEEE-754 binary64).
pub fn within_bound(got: f32, exact: f64, tol: f64) -> Result<bool, String> {
    if !exact.is_finite() || !tol.is_finite() || tol < 0.0 {
        return Err(format!(
            "within_bound requires finite exact/tol with tol >= 0, got exact={exact:e} tol={tol:e}"
        ));
    }
    if !got.is_finite() {
        return Ok(false);
    }
    let a = f64::from(got);
    let b = -exact;
    let s = a + b;
    if !s.is_finite() {
        return Err(format!(
            "bound comparison overflowed f64: got={got:e} exact={exact:e}"
        ));
    }
    let v = s - a;
    let e = (a - (s - v)) + (b - v);
    let (hi, lo) = if s < 0.0 || (s == 0.0 && e < 0.0) {
        (-s, -e)
    } else {
        (s, e)
    };
    let ok = if hi < tol {
        true
    } else if hi == tol {
        lo <= 0.0
    } else if lo >= 0.0 {
        false
    } else if tol >= hi * 0.5 {
        // Sterbenz's lemma: `hi - tol` is exact.
        (hi - tol) <= -lo
    } else {
        false
    };
    Ok(ok)
}

/// Evaluates one binary32 output against `verify.py::_judge_value_rule`:
/// `exact` (bit for bit), `nan_any` (any NaN matches NaN), `bound`
/// (finite, `|got - exact| <= tol`), and refuses every unknown rule name.
pub fn check_value_rule(
    rule: &str,
    want_bits: u32,
    got_bits: u32,
    exact: f64,
    tol: f64,
) -> Result<(), String> {
    let want = f32::from_bits(want_bits);
    let got = f32::from_bits(got_bits);
    match rule {
        "exact" => {
            if got_bits == want_bits {
                Ok(())
            } else {
                let note = if exact.is_finite() && tol.is_finite() && tol > 0.0 {
                    if within_bound(got, exact, tol).unwrap_or(false) {
                        " (inside the derived bound)"
                    } else {
                        " (outside the derived bound)"
                    }
                } else {
                    ""
                };
                Err(format!(
                    "rule exact: got {got_bits:#010x} ({got:e}) != want {want_bits:#010x} ({want:e}){note}"
                ))
            }
        }
        "nan_any" => {
            if got_bits == want_bits || (got.is_nan() && want.is_nan()) {
                Ok(())
            } else {
                Err(format!(
                    "rule nan_any: got {got_bits:#010x} ({got:e}) != want {want_bits:#010x}"
                ))
            }
        }
        "bound" => {
            if !got.is_finite() {
                Err(format!("rule bound: got {got_bits:#010x} is not finite"))
            } else if within_bound(got, exact, tol)? {
                Ok(())
            } else {
                let err = (f64::from(got) - exact).abs();
                Err(format!(
                    "rule bound: got {got_bits:#010x} ({got:e}), exact {exact:e}, error {err:.4e} > tol {tol:.4e}"
                ))
            }
        }
        other => Err(format!("unknown rule {other:?}")),
    }
}

#[cfg(test)]
mod controls {
    use super::*;

    const VALID_SAMPLE: &str = "\
# nanovna-fixture 1
# subject: test.sample
# target: F072
# oracle: unit
# seed: 0x0000000000000001
# columns: class:str dir:u32 vals:f32[2] rule:str[2] exact:f64[2] tol:f64[2]
# rows: 1
# note: minimal valid fixture
ok 0 0x3f800000 0x00000000 exact exact 0x3ff0000000000000 0x0000000000000000 0x0000000000000000 0x0000000000000000
";

    #[test]
    fn refuses_wrong_header() {
        assert!(Fixture::parse(VALID_SAMPLE, "valid").is_ok());
        // Empty file, missing trailing LF, CRLF line endings.
        assert!(Fixture::parse("", "empty").is_err());
        assert!(Fixture::parse(VALID_SAMPLE.trim_end_matches('\n'), "no-lf").is_err());
        assert!(Fixture::parse(&VALID_SAMPLE.replace('\n', "\r\n"), "crlf").is_err());
        // Wrong format version.
        let bad_fmt = VALID_SAMPLE.replacen("# nanovna-fixture 1", "# nanovna-fixture 999", 1);
        assert!(Fixture::parse(&bad_fmt, "bad-fmt").is_err());
        // Missing header key.
        let missing_seed = VALID_SAMPLE.replacen("# seed: 0x0000000000000001\n", "", 1);
        assert!(Fixture::parse(&missing_seed, "missing-seed").is_err());
        // Swapped header order.
        let swapped = VALID_SAMPLE.replacen(
            "# subject: test.sample\n# target: F072\n",
            "# target: F072\n# subject: test.sample\n",
            1,
        );
        assert!(Fixture::parse(&swapped, "swapped").is_err());
        // Duplicate column, unknown column type, unsupported dynamic count.
        let dup_col = VALID_SAMPLE.replacen("dir:u32", "class:u32", 1);
        assert!(Fixture::parse(&dup_col, "dup-col").is_err());
        let bad_typ = VALID_SAMPLE.replacen("dir:u32", "dir:bogus", 1);
        assert!(Fixture::parse(&bad_typ, "bad-typ").is_err());
        let dyn_col = VALID_SAMPLE.replacen("vals:f32[2]", "vals:f32[2*dir]", 1);
        assert!(Fixture::parse(&dyn_col, "dyn-col").is_err());
    }

    #[test]
    fn refuses_short_and_malformed_rows() {
        // Short row (drops last token) and long row (adds one token).
        let short_row = VALID_SAMPLE.replacen(" 0x0000000000000000\n", "\n", 1);
        assert!(Fixture::parse(&short_row, "short-row").is_err());
        let long_row = format!("{} extra\n", VALID_SAMPLE.trim_end_matches('\n'));
        assert!(Fixture::parse(&long_row, "long-row").is_err());
        // Blank line, comment among rows, double space, tab.
        let blank_line = format!("{VALID_SAMPLE}\n");
        assert!(Fixture::parse(&blank_line, "blank").is_err());
        let comment_in_rows = format!("{VALID_SAMPLE}# late comment\n");
        assert!(Fixture::parse(&comment_in_rows, "comment").is_err());
        let double_space = VALID_SAMPLE.replacen("ok 0 ", "ok  0 ", 1);
        assert!(Fixture::parse(&double_space, "double-space").is_err());
        let tab_sep = VALID_SAMPLE.replacen("ok 0 ", "ok\t0 ", 1);
        assert!(Fixture::parse(&tab_sep, "tab").is_err());

        // Strict token parsing refuses uppercase/short hex and leading-zero decimal.
        assert!(parse_f32_hex("0x3F800000", "upper").is_err());
        assert!(parse_f32_hex("0x3f8000", "short").is_err());
        assert!(parse_f32_hex("3f800000", "no-prefix").is_err());
        assert!(parse_f64_hex("0x3ff00000", "short64").is_err());
        assert!(parse_strict_u32("01", "leading-zero").is_err());
        assert!(parse_strict_u32("-0", "signed-zero").is_err());
    }

    #[test]
    fn refuses_wrong_row_count() {
        // Header claims more rows than present.
        let too_few = VALID_SAMPLE.replacen("# rows: 1\n", "# rows: 2\n", 1);
        assert!(Fixture::parse(&too_few, "too-few").is_err());
        // Header claims fewer rows than present.
        let data_line = VALID_SAMPLE.lines().last().unwrap();
        let too_many = format!("{VALID_SAMPLE}{data_line}\n");
        assert!(Fixture::parse(&too_many, "too-many").is_err());
        // Zero rows or leading-zero row count.
        let zero_rows = VALID_SAMPLE.replacen("# rows: 1\n", "# rows: 0\n", 1);
        assert!(Fixture::parse(&zero_rows, "zero-rows").is_err());
        let leading_zero = VALID_SAMPLE.replacen("# rows: 1\n", "# rows: 01\n", 1);
        assert!(Fixture::parse(&leading_zero, "leading-zero").is_err());
    }

    #[test]
    fn refuses_unknown_rule_and_checks_boundaries() {
        let pos_zero = 0.0f32.to_bits();
        let neg_zero = (-0.0f32).to_bits();
        let one = 1.0f32.to_bits();
        let one_plus_ulp = one + 1;
        let qnan1 = 0x7fc0_0000u32;
        let qnan2 = 0xffc0_0123u32;
        let pos_inf = f32::INFINITY.to_bits();

        // Unknown rule names are always refused.
        for unknown in ["", "approx", "zero", "EXACT", "bound "] {
            let err = check_value_rule(unknown, one, one, 1.0, 1.0)
                .expect_err("unknown rule must be refused");
            assert!(err.contains("unknown rule"), "{err}");
        }

        // exact: bit-for-bit, distinguishing -0.0 from +0.0 and rejecting 1 ULP.
        assert!(check_value_rule("exact", one, one, 1.0, 0.0).is_ok());
        assert!(check_value_rule("exact", one, one_plus_ulp, 1.0, 1e-4).is_err());
        assert!(check_value_rule("exact", pos_zero, neg_zero, 0.0, 0.0).is_err());
        assert!(check_value_rule("exact", pos_inf, pos_inf, 0.0, 0.0).is_ok());

        // nan_any: any NaN payload/sign matches NaN; finite and Inf fail.
        assert!(check_value_rule("nan_any", qnan1, qnan2, 0.0, 0.0).is_ok());
        assert!(check_value_rule("nan_any", qnan1, pos_zero, 0.0, 0.0).is_err());
        assert!(check_value_rule("nan_any", qnan1, pos_inf, 0.0, 0.0).is_err());

        // bound: exact rational |got - exact| <= tol; non-finite got and invalid tol fail.
        assert!(check_value_rule("bound", one, one, 1.0, 1e-7).is_ok());
        assert!(check_value_rule("bound", one, pos_inf, 1.0, 1e30).is_err());
        assert!(check_value_rule("bound", one, qnan1, 1.0, 1e30).is_err());
        assert!(check_value_rule("bound", one, one, 1.0, -1.0).is_err());
        assert!(check_value_rule("bound", one, one, 1.0, f64::NAN).is_err());
        assert!(check_value_rule("bound", one, one, f64::INFINITY, 1.0).is_err());

        // Exact power-of-2 TwoSum boundary: got = 1.0, exact = 2^-54 => err = 1 - 2^-54.
        // prev(1.0) = 1 - 2^-53 < 1 - 2^-54 < 1.0: tol = prev(1.0) rejects, tol = 1.0 accepts.
        let exact_edge = f64::from_bits((1023 - 54) << 52);
        let prev_one = f64::from_bits(1.0f64.to_bits() - 1);
        assert!(!within_bound(1.0f32, exact_edge, prev_one).unwrap());
        assert!(within_bound(1.0f32, exact_edge, 1.0).unwrap());
        // Tie: got = 1.0, exact = 2^-53 => err = prev(1.0) == tol => accepts.
        let exact_tie = f64::from_bits((1023 - 53) << 52);
        assert!(within_bound(1.0f32, exact_tie, prev_one).unwrap());
    }

    fn single_col_fixture(typ: &str, tok: &str) -> String {
        format!(
            "\
# nanovna-fixture 1
# subject: test.typecheck
# target: F072
# oracle: unit
# seed: 0x0000000000000001
# columns: val:{typ}
# rows: 1
{tok}
"
        )
    }

    #[test]
    fn refuses_malformed_tokens_in_unread_columns() {
        // Parse-time refusal without reading row accessors: unread image:f32[2] and str.
        let fx = format!(
            "{}# columns: class:str note:str image:f32[2]\n# rows: 1\nok plain 0x3f800000 0x00000000\n",
            "# nanovna-fixture 1\n# subject: test.unread\n# target: F072\n# oracle: unit\n# seed: 0x0000000000000001\n"
        );
        assert!(Fixture::parse(&fx, "valid-unread").is_ok());
        assert!(Fixture::parse(&fx.replacen("0x3f800000", "0x3F800000", 1), "upper-hex").is_err());
        assert!(Fixture::parse(&fx.replacen("0x3f800000", "0x3f80", 1), "short-hex").is_err());
        assert!(Fixture::parse(&fx.replacen("0x3f800000", "badhex", 1), "bad-hex").is_err());
        for bad_ws in ["\x0b", "\u{00a0}", "\x1c"] {
            let bad = fx.replacen("plain", &format!("a{bad_ws}b"), 1);
            assert!(Fixture::parse(&bad, "nonprintable-str").is_err());
        }
    }

    #[test]
    fn refuses_invalid_signed_and_unsigned_integers() {
        for (typ, good) in [
            ("i16", &["0", "-32768", "32767"][..]),
            ("i32", &["0", "-2147483648", "2147483647"][..]),
            (
                "i64",
                &["0", "-9223372036854775808", "9223372036854775807"][..],
            ),
            ("u32", &["0", "4294967295"][..]),
            ("u64", &["0", "18446744073709551615"][..]),
        ] {
            for tok in good {
                assert!(
                    Fixture::parse(&single_col_fixture(typ, tok), typ).is_ok(),
                    "{typ} should accept {tok:?}"
                );
            }
            for common_bad in ["-0", "+1", "01", "-01", "12x"] {
                assert!(
                    Fixture::parse(&single_col_fixture(typ, common_bad), typ).is_err(),
                    "{typ} must refuse {common_bad:?}"
                );
            }
        }
        assert!(Fixture::parse(&single_col_fixture("i16", "-32769"), "i16-min").is_err());
        assert!(Fixture::parse(&single_col_fixture("i16", "32768"), "i16-max").is_err());
        assert!(Fixture::parse(&single_col_fixture("i32", "-2147483649"), "i32-min").is_err());
        assert!(Fixture::parse(&single_col_fixture("i32", "2147483648"), "i32-max").is_err());
        assert!(Fixture::parse(
            &single_col_fixture("i64", "-9223372036854775809"),
            "i64-min"
        )
        .is_err());
        assert!(
            Fixture::parse(&single_col_fixture("i64", "9223372036854775808"), "i64-max").is_err()
        );
        assert!(Fixture::parse(&single_col_fixture("u32", "-1"), "u32-neg").is_err());
        assert!(Fixture::parse(&single_col_fixture("u32", "4294967296"), "u32-max").is_err());
        assert!(Fixture::parse(&single_col_fixture("u64", "-1"), "u64-neg").is_err());
        assert!(Fixture::parse(
            &single_col_fixture("u64", "18446744073709551616"),
            "u64-max"
        )
        .is_err());
    }

    #[test]
    fn refuses_invalid_hex_words_and_bytes() {
        for typ in ["x32", "f32"] {
            assert!(Fixture::parse(&single_col_fixture(typ, "0x00000000"), typ).is_ok());
            assert!(Fixture::parse(&single_col_fixture(typ, "0x0000000A"), typ).is_err());
            assert!(Fixture::parse(&single_col_fixture(typ, "0x0000000"), typ).is_err());
            assert!(Fixture::parse(&single_col_fixture(typ, "00000000"), typ).is_err());
        }
        for typ in ["x64", "f64"] {
            assert!(Fixture::parse(&single_col_fixture(typ, "0x0000000000000000"), typ).is_ok());
            assert!(Fixture::parse(&single_col_fixture(typ, "0x000000000000000F"), typ).is_err());
            assert!(Fixture::parse(&single_col_fixture(typ, "0x00000000"), typ).is_err());
        }
        for good_bytes in ["-", "00", "00ff", "deadbeef"] {
            assert!(Fixture::parse(&single_col_fixture("bytes", good_bytes), "bytes").is_ok());
        }
        for bad_bytes in ["0", "abc", "0x00", "ABCD", "--", "0g"] {
            assert!(
                Fixture::parse(&single_col_fixture("bytes", bad_bytes), "bytes").is_err(),
                "bytes must refuse {bad_bytes:?}"
            );
        }
    }
}
