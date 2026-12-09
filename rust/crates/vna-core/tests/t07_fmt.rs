use std::{
    env,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

use vna_core::fmt::{self, Arg, Decimal, Error, Sink};

const FULL: u8 = 128;
const TEXT: &[u8] = b"NanoVNA\x1d split\0hidden";

#[derive(Clone, Copy)]
struct Case {
    pattern: &'static [u8],
    kind: u8,
    bits: u32,
    comma: bool,
    cap: u8,
}

impl Case {
    fn new(pattern: &'static [u8], kind: u8, bits: u32) -> Self {
        Self {
            pattern,
            kind,
            bits,
            comma: false,
            cap: FULL,
        }
    }

    fn emit(self, request: &mut impl Write) {
        request
            .write_all(&[self.kind, self.comma as u8, self.cap])
            .unwrap();
        request.write_all(&self.bits.to_le_bytes()).unwrap();
        request.write_all(&[self.pattern.len() as u8]).unwrap();
        request.write_all(self.pattern).unwrap();
    }

    fn arguments(self) -> ([Arg<'static>; 4], usize) {
        let float = Arg::Float(f32::from_bits(self.bits));
        let signed = Arg::Signed(self.bits as i32);
        let (args, len) = match self.kind {
            b'd' => ([signed; 4], 1),
            b'u' => ([Arg::Unsigned(self.bits); 4], 1),
            b'f' | b'b' => ([float; 4], 1),
            b'c' => ([Arg::Char(self.bits as u8); 4], 1),
            b's' => ([Arg::Str(TEXT); 4], 1),
            b'n' => ([Arg::NullStr; 4], 1),
            b'm' => (
                [
                    Arg::Signed(-12),
                    Arg::Unsigned(310_000_000),
                    float,
                    Arg::Str(b"Hz"),
                ],
                4,
            ),
            b'%' => ([Arg::NullStr; 4], 0),
            other => panic!("bad oracle case kind {other}"),
        };
        (args, len)
    }

    fn decimal(self) -> Decimal {
        if self.comma {
            Decimal::Comma
        } else {
            Decimal::Dot
        }
    }
}

fn corpus() -> Vec<Case> {
    let mut cases = Vec::new();
    for number in [0, 1, -1, 12, -12, 2_000_000_000, -2_000_000_000] {
        for pattern in [
            b"%d".as_slice(),
            b"%D",
            b"%i",
            b"%I",
            b"%+08d",
            b"% 06d",
            b"%-06d",
            b"%+jd",
            b"%j08i",
        ] {
            cases.push(Case::new(pattern, b'd', number as u32));
        }
    }
    for number in [0, 8, 15, 255, 65_535, u32::MAX] {
        for pattern in [
            b"%u".as_slice(),
            b"%U",
            b"%x",
            b"%08X",
            b"%o",
            b"%O",
            b"%-09u",
            b"%+020x",
        ] {
            cases.push(Case::new(pattern, b'u', number));
        }
    }
    for number in [
        0,
        1,
        999,
        1_000,
        1_001,
        123_456,
        999_999,
        1_000_000,
        123_456_789,
        1_000_000_000,
        u32::MAX,
    ] {
        for pattern in [
            b"%q".as_slice(),
            b"%15q",
            b"%.1q",
            b"%.3q",
            b"%.0q",
            b"%-15q",
            b"%015q",
        ] {
            cases.push(Case::new(pattern, b'u', number));
        }
        if number < 1_000_000 {
            cases.push(Case::new(b"%.15q", b'u', number));
        }
        if number >= 1_000_000 {
            cases.push(Case::new(b"%.6q", b'u', number));
        }
    }
    for pattern in [b"%s".as_slice(), b"%023s", b"%-9.6s", b"%.0s", b"%27s"] {
        cases.push(Case::new(pattern, b's', 0));
        cases.push(Case::new(pattern, b'n', 0));
    }
    for char_byte in [0, b'A', 0x19, 0x1d, 0x80, 0xff] {
        cases.push(Case::new(b"%-06c", b'c', u32::from(char_byte)));
    }
    cases.push(Case::new(b"begin %% [%4%]\r\n", b'%', 0));
    cases.push(Case::new(b"before\0ignored %q", b'%', 0));
    cases.push(Case::new(b"[%z]", b'%', 0));
    cases.push(Case::new(b"%b.3f", b'b', 0x3a03_126e));
    for pattern in [b"%0.0f".as_slice(), b"%0F"] {
        cases.push(Case::new(pattern, b'f', 10.0f32.to_bits()));
    }
    for value in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -f32::NAN] {
        cases.push(Case::new(b"%+010f", b'f', value.to_bits()));
    }
    cases.push(Case::new(
        b"[%+05d] %.3q %+jF %s",
        b'm',
        0.00123f32.to_bits(),
    ));

    let mut floats = vec![
        0.0f32,
        -0.0,
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        0.49999997,
        0.5,
        0.50000006,
        0.125,
        0.625,
        -1.9999999,
        2.25,
        1.005,
        9.995,
        99.95,
        999.5,
        999.99994,
        1_000.0,
        1_000.00006,
        4_294_967_040.0,
        f32::MIN_POSITIVE,
        f32::from_bits(1),
    ];
    // Exercise both sides of each prefix and nearest representable values at
    // the three thresholds that change engineering precision.
    for power in -28..=26 {
        let value = 10.0f32.powi(power);
        for delta in [-1i32, 0, 1] {
            floats.push(f32::from_bits(value.to_bits().wrapping_add_signed(delta)));
        }
    }
    let mut word = 0x0bad_f00du32;
    for _ in 0..2500 {
        word ^= word << 13;
        word ^= word >> 17;
        word ^= word << 5;
        let value = f32::from_bits(word);
        if value.is_finite() && value.abs() < 1e29 {
            floats.push(value);
        }
    }
    for value in floats {
        let bits = value.to_bits();
        for (pattern, kind) in [
            (b"%F".as_slice(), b'f'),
            (b"%bF", b'b'),
            (b"%+jb.6F", b'b'),
            (b"% 6.3F", b'f'),
            (b"%4.2F", b'f'),
            (b"%-14.7F", b'f'),
        ] {
            cases.push(Case::new(pattern, kind, bits));
            cases.push(Case {
                comma: true,
                ..Case::new(pattern, kind, bits)
            });
        }
        if !value.is_finite() || value.abs() < 4_294_967_296.0 {
            for (pattern, kind) in [
                (b"%f".as_slice(), b'f'),
                (b"%0.1f", b'f'),
                (b"%+b.3f", b'b'),
                (b"%+07.2f", b'f'),
                (b"%.0f", b'f'),
                (b"%.10f", b'f'),
                (b"%11.4f", b'f'),
            ] {
                cases.push(Case::new(pattern, kind, bits));
                cases.push(Case {
                    comma: true,
                    ..Case::new(pattern, kind, bits)
                });
            }
        }
    }

    for cap in 0..18 {
        cases.push(Case {
            cap,
            ..Case::new(b"prefix:%s:end", b's', 0)
        });
        cases.push(Case {
            cap,
            ..Case::new(b"%15q", b'u', 3_001_000_001)
        });
        cases.push(Case {
            cap,
            comma: true,
            ..Case::new(b"%+9.3f", b'f', 1.125f32.to_bits())
        });
    }
    cases
}

fn c_baseline() -> PathBuf {
    let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../checks/c-baseline");
    let printed = Command::new(helper).output().unwrap();
    assert!(
        printed.status.success(),
        "{helper} failed: {}",
        String::from_utf8_lossy(&printed.stderr)
    );
    PathBuf::from(String::from_utf8(printed.stdout).unwrap().trim_end())
}

fn oracle(target: &str, cases: &[Case]) -> Vec<u8> {
    static RUN: AtomicUsize = AtomicUsize::new(0);
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let baseline = c_baseline();
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let run = RUN.fetch_add(1, Ordering::Relaxed);
    let dir = cache.join(format!("t07-fmt-{target}-{}-{run}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let result = OracleDirectory(dir);
    let executable = result.0.join("oracle");
    let config = baseline.join(format!("NANOVNA_STM32_{target}"));
    let compiler = env::var_os("CC").unwrap_or_else(|| "gcc".into());
    let object = result.0.join("oracle.o");
    let mut command = Command::new(&compiler);
    command.args([
        "-std=c11",
        "-Os",
        "-ffast-math",
        "-funsigned-char",
        "-fsingle-precision-constant",
    ]);
    if target == "F303" {
        command.args(["-DNANOVNA_F303", "-DARM_MATH_CM4"]);
    } else {
        command.arg("-DARM_MATH_CM0");
    }
    let build = command
        .arg("-I")
        .arg(baseline.join("tests/host/stubs"))
        .arg("-I")
        .arg(&baseline)
        .arg("-I")
        .arg(config)
        .arg("-c")
        .arg(here.join("tests/t07_fmt_oracle.c"))
        .arg("-o")
        .arg(&object)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    // Apply C arithmetic optimizations without linking x86 crtfastmath,
    // which globally flushes subnormals unlike the firmware build.
    let link = Command::new(compiler)
        .arg(object)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        link.status.success(),
        "{}",
        String::from_utf8_lossy(&link.stderr)
    );

    let input = result.0.join("cases");
    {
        let mut request = BufWriter::new(File::create(&input).unwrap());
        for &case in cases {
            case.emit(&mut request);
        }
        request.flush().unwrap();
    }
    let output = Command::new(executable)
        .stdin(File::open(input).unwrap())
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    output.stdout
}

struct OracleDirectory(std::path::PathBuf);
impl Drop for OracleDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Bytes(Vec<u8>);
impl Sink for Bytes {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.0.extend_from_slice(bytes);
        Ok(())
    }
}

fn verify(target: &str) {
    let corpus = corpus();
    let result = oracle(target, &corpus);
    let mut result = result.as_slice();
    for case in &corpus {
        let (args, count) = case.arguments();
        let cap = usize::from(case.cap);
        let mut buffer = [0x55; FULL as usize + 1];
        let used = fmt::format_buf(
            &mut buffer[..cap],
            case.pattern,
            &args[..count],
            case.decimal(),
        )
        .expect("valid corpus case");
        let len = usize::from(result[0]);
        let expected = &result[1..=len];
        assert!(
            &buffer[..used] == expected,
            "{target} {:?} {:08x} comma={} cap={cap}: Rust {:?} C {:?}",
            String::from_utf8_lossy(case.pattern),
            case.bits,
            case.comma,
            &buffer[..used],
            expected
        );
        if cap > 0 {
            assert_eq!(buffer[used], 0);
        }
        assert_eq!(buffer[cap], 0x55);
        if case.cap == FULL {
            let mut sink = Bytes(Vec::new());
            assert_eq!(
                fmt::format(&mut sink, case.pattern, &args[..count], case.decimal()).ok(),
                Some(len)
            );
            assert_eq!(sink.0, expected);
        }
        result = &result[len + 1..];
    }
    assert!(result.is_empty());
    println!(
        "{target}: {} bounded and streaming oracle cases",
        corpus.len()
    );
}

#[test]
fn f072_formatter_matches_c() {
    verify("F072");
}

#[test]
fn f303_formatter_matches_c() {
    verify("F303");
}

#[test]
fn formatter_propagates_failed_writes_and_bad_arguments() {
    struct Broken;
    impl Sink for Broken {
        fn write(&mut self, _: &[u8]) -> Result<(), Error> {
            Err(Error::Sink)
        }
    }
    assert!(matches!(
        fmt::format(&mut Broken, b"x", &[], Decimal::Dot),
        Err(Error::Sink)
    ));
    let mut sink = Bytes(Vec::new());
    assert!(matches!(
        fmt::format(&mut sink, b"%d", &[], Decimal::Dot),
        Err(Error::MissingArgument)
    ));
    assert!(matches!(
        fmt::format(&mut sink, b"%q", &[Arg::Signed(-1)], Decimal::Dot),
        Err(Error::ArgumentType)
    ));
    assert!(matches!(
        fmt::format(&mut sink, b"%", &[], Decimal::Dot),
        Err(Error::InvalidFormat)
    ));
}

#[test]
fn oracle_rejects_wrong_decimal_separator() {
    let case = Case::new(b"%.2f", b'f', 1.25f32.to_bits());
    let c_output = oracle("F072", &[case]);
    assert_eq!(c_output, b"\x041.25");
    let (args, count) = case.arguments();
    let mut sink = Bytes(Vec::new());
    fmt::format(&mut sink, case.pattern, &args[..count], Decimal::Comma).unwrap();
    assert_eq!(sink.0, b"1,25");
    assert_ne!(sink.0, &c_output[1..]);
}

#[test]
fn rejects_asterisk_width_and_precision() {
    let mut sink = Bytes(Vec::new());
    let args = [Arg::Signed(-7), Arg::Float(1.25)];
    for pattern in [b"%0*d".as_slice(), b"%.*f", b"%.*q", b"%*.*f"] {
        assert_eq!(
            fmt::format(&mut sink, pattern, &args, Decimal::Dot),
            Err(Error::InvalidFormat)
        );
    }
    assert!(sink.0.is_empty());
}

#[test]
fn out_of_range_floats_saturate_and_preserve_columns() {
    let cases = [
        (
            b"left [%+.0f] %u".as_slice(),
            1.8e19,
            Decimal::Dot,
            b"left [+4294967040] 7\0".as_slice(),
        ),
        (
            b"left [%+.0f] %u",
            -4_294_967_296.0,
            Decimal::Dot,
            b"left [-4294967040] 7\0",
        ),
        (
            b"left [%+.0F] %u",
            -f32::MAX,
            Decimal::Dot,
            b"left [-4294967040Y] 7\0",
        ),
        (
            b"left [%+.0F] %u",
            5.0e33,
            Decimal::Dot,
            b"left [+4294967040Y] 7\0",
        ),
        (
            b"left [%.3f] %u",
            5.0e9,
            Decimal::Dot,
            b"left [4294967040.000] 7\0",
        ),
        (
            b"left [%+.3f] %u",
            1.8e19,
            Decimal::Comma,
            b"left [+4294967040,000] 7\0",
        ),
    ];
    for (pattern, value, decimal, expected) in cases {
        let args = [Arg::Float(value), Arg::Unsigned(7)];
        let (_, bytes) = expected.split_last().unwrap();
        let mut sink = Bytes(Vec::new());
        assert_eq!(
            fmt::format(&mut sink, pattern, &args, decimal),
            Ok(bytes.len())
        );
        assert_eq!(sink.0, bytes);

        let mut buffer = [0xff; 32];
        assert_eq!(
            fmt::format_buf(&mut buffer, pattern, &args, decimal),
            Ok(bytes.len())
        );
        assert_eq!(&buffer[..expected.len()], expected);
    }
}

#[test]
fn formats_minimum_i32_without_signed_overflow() {
    // The C formatter negates this value as int32_t, which is undefined.
    let mut sink = Bytes(Vec::new());
    fmt::format(&mut sink, b"%d", &[Arg::Signed(i32::MIN)], Decimal::Dot).unwrap();
    assert_eq!(sink.0, b"-2147483648");
}

#[test]
fn frequency_precision_stops_at_the_last_digit() {
    // With two or more separators, C skips input bytes without reducing its
    // remaining count and can copy indeterminate bytes at high precision.
    let mut sink = Bytes(Vec::new());
    fmt::format(
        &mut sink,
        b"%.15q",
        &[Arg::Unsigned(1_000_000)],
        Decimal::Dot,
    )
    .unwrap();
    assert_eq!(sink.0, b"1.000000M");
}
