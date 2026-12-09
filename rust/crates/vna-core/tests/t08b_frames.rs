//! Author test of `vna_core::plot` against the C plot.c at the baseline.
//!
//! `src/plot/oracle.c` compiles the firmware sources into a host library. For
//! each state the C side draws through its own plot.c; the port draws the same
//! state through the same C cell primitives, formatter, math and font tables,
//! which other tasks own. Every display operation must be equal: the position
//! and pixels of every cell sent, screen fills, panel text with its colors and
//! the battery bitmap. Redraw requests and the properties that drawing changes
//! (marker positions) are compared after every step, and trace values, trace
//! names and marker picking are compared directly.
//!
//! The host build keeps the arithmetic as written. The firmware is built with
//! -ffast-math, so `tests/t08b_probe/f072_check.sh` also compares the port's
//! first frame of 768 states with the F072 image itself under Unicorn; that
//! comparison leaves NaN samples out (see `without_nan`).
//!
//! `T08B_CASES` sets the number of random states per board (default 400).

#![cfg(target_os = "linux")]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use critical_section as _;
use vna_core::app::{
    AppState, H_TOUCH_CALIBRATION, H4_TOUCH_CALIBRATION, default_config, props_mode, redraw,
    vna_mode,
};
use vna_core::plot::{
    Arg, Board, CELL_BYTES, Decimal, H, H4, Math, NoOverlay, Platform, Plot, Rect, Screen, Sink,
    System, kind, smith_format_name, type_name, value,
};
use vna_core::storage::Properties;

// ---------------------------------------------------------------- Oracle --

unsafe extern "C" {
    fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}
const RTLD_NOW: c_int = 2;

/// `t08b_arg` of oracle.c.
#[repr(C)]
struct CArg {
    kind: u8,
    integer: u32,
    number: f32,
    string: *const c_char,
}

macro_rules! oracle {
    ($($name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {
        struct Oracle {
            $($name: unsafe extern "C" fn($($ty),*) $(-> $ret)?,)*
        }

        impl Oracle {
            fn load(handle: *mut c_void) -> Self {
                Self {
                    $($name: {
                        let name = concat!("t08b_", stringify!($name), "\0");
                        // SAFETY: oracle.c exports the symbol with this signature.
                        unsafe {
                            let symbol = dlsym(handle, name.as_ptr().cast());
                            assert!(!symbol.is_null(), "oracle misses {name}");
                            std::mem::transmute::<
                                *mut c_void,
                                unsafe extern "C" fn($($ty),*) $(-> $ret)?,
                            >(symbol)
                        }
                    },)*
                }
            }
        }
    };
}

oracle! {
    config_size() -> usize;
    props_size() -> usize;
    reset();
    load(cfg: *const u8, props: *const u8, samples: *const f32, slot: u16, smooth: u8, vbat: i16);
    measured(samples: *const f32);
    set_vbat(vbat: i16);
    props_out(out: *mut u8);
    log(len: *mut usize) -> *const u16;
    log_clear();
    update_frequencies();
    request(mask: u16);
    requests() -> u16;
    draw_all();
    redraw_marker(marker: c_int);
    set_marker_index(marker: c_int, index: c_int);
    marker_search();
    marker_search_dir(from: c_int, dir: c_int);
    nearest(x: c_int, y: c_int, t: c_int) -> c_int;
    distance(t: c_int, index: c_int, x: c_int, y: c_int) -> c_int;
    toggle_store();
    set_trace_scale(t: c_int, scale: f32);
    set_trace_refpos(t: c_int, refpos: f32);
    set_trace_enable(t: c_int, enable: c_int);
    set_palette(i: c_int, color: c_int);
    set_area(w: c_int, h: c_int);
    menu_cells();
    battery_redraw();
    value(kind: c_int, channel: c_int, index: c_int) -> f32;
    trace_default(kind: c_int, refpos: *mut f32, scale: *mut f32);
    type_name(kind: c_int, smith: c_int) -> *const c_char;
    smith_name(format: c_int) -> *const c_char;
    cell_clear(cell: *mut u16, color: u16);
    cell_line(cell: *mut u16, x0: c_int, y0: c_int, x1: c_int, y1: c_int, color: u16);
    cell_bitmap(cell: *mut u16, x: c_int, y: c_int, w: u32, h: u32, bits: *const u8, color: u16);
    cell_glyph(cell: *mut u16, small: c_int, x: c_int, y: c_int, ch: c_int, color: u16,
               shadow: u16) -> c_int;
    format(bytes: *mut u8, size: *mut usize, pattern: *const c_char, args: *const CArg,
           count: c_int, separator: c_int) -> c_int;
    sqrtf(x: f32) -> f32;
    log10f_x_10(x: f32) -> f32;
    atan2f_deg(y: f32, x: f32) -> f32;
    f32_to_i32(x: f32) -> i32;
    markers(len: *mut usize) -> *const u8;
    reference(len: *mut usize) -> *const u8;
}

const H_BOARD: usize = 0;
const H4_BOARD: usize = 1;

/// The only changes to the C sources, `(from, to)` in plot.c.
const PATCHES: [(&str, &str); 3] = [
    // Host only: `cell_blit_bitmap` clips an image's top with unsigned 32-bit
    // pointer arithmetic. It wraps to the right address on the MCU and 4 GiB
    // away on a 64-bit host (plot.c:275).
    ("bmp-= y*((w+7)>>3);", "bmp-= (int32_t)(y*((w+7)>>3));"),
    // Host only: a zero span makes `grid_width` zero. ARM's `x % 0` is x
    // (H.elf __aeabi_uidivmod returns the numerator); x86 traps.
    (
        "return (((x << GRID_BITS) + grid_offset) % grid_width) < (1<<GRID_BITS);",
        "return (grid_width ? ((x << GRID_BITS) + grid_offset) % grid_width : (x << GRID_BITS) + grid_offset) < (1<<GRID_BITS);",
    ),
    // The order the F072 image computes, which -ffast-math chose: H.elf
    // 0x8009c98 multiplies by 0x3b360b61 (1/360) and then divides.
    (
        "return vna_atan2f_deg(i, r) / (360.0f * deltaf);",
        "return vna_atan2f_deg(i, r) * (1.0f / 360.0f) / deltaf;",
    ),
];

/// The directory of the C baseline. The helper verifies it on every call.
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

fn patch_sources(baseline: &Path, scratch: &Path) {
    let mut plot = std::fs::read_to_string(baseline.join("plot.c")).unwrap();
    for (from, to) in PATCHES {
        assert_eq!(plot.matches(from).count(), 1, "plot.c changed: {from}");
        plot = plot.replace(from, to);
    }
    std::fs::write(scratch.join("plot.c"), plot).unwrap();
}

/// The oracle library of a board, built on first use.
fn oracle(board: usize) -> &'static Oracle {
    static ORACLES: [OnceLock<Oracle>; 2] = [const { OnceLock::new() }; 2];
    ORACLES[board].get_or_init(|| {
        let target = ["F072", "F303"][board];
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let baseline = c_baseline();
        let scratch = std::env::current_exe()
            .unwrap()
            .with_file_name(format!("t08b-oracle-{target}-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        patch_sources(&baseline, &scratch);
        let library = scratch.join("oracle.so");
        let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
        compiler.args([
            "-std=c11",
            "-O2",
            // The host build rules of the verification owner (T02): no fused
            // multiply-add, ARM's unsigned char, wrapping integers, and the
            // firmware's reading of unsuffixed constants as float.
            "-ffp-contract=off",
            "-funsigned-char",
            "-fshort-enums",
            "-fwrapv",
            "-fsingle-precision-constant",
            "-fPIC",
            "-shared",
            "-fvisibility=hidden",
            "-Wl,-Bsymbolic",
            "-Wl,--no-undefined",
            "-ffunction-sections",
            "-fdata-sections",
            "-Wl,--gc-sections",
            "-Wno-int-to-pointer-cast",
        ]);
        compiler.arg("-I").arg(baseline.join("tests/host/stubs"));
        // The patched sources come before the baseline's own.
        compiler.arg("-I").arg(&scratch).arg("-I").arg(&baseline);
        compiler
            .arg("-I")
            .arg(baseline.join(format!("NANOVNA_STM32_{target}")));
        if target == "F303" {
            compiler.arg("-DNANOVNA_F303");
        }
        let built = compiler
            .arg(crate_dir.join("src/plot/oracle.c"))
            .arg("-o")
            .arg(&library)
            .arg("-lm")
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "C plot oracle did not compile:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let path = CString::new(library.to_str().unwrap()).unwrap();
        // SAFETY: loads the library just built; it has no initializers that
        // touch this process beyond its own data.
        let handle = unsafe { dlopen(path.as_ptr(), RTLD_NOW) };
        // SAFETY: dlerror returns a message after a failed dlopen.
        assert!(!handle.is_null(), "{:?}", unsafe {
            CStr::from_ptr(dlerror())
        });
        std::fs::remove_dir_all(&scratch).unwrap();
        Oracle::load(handle)
    })
}

fn c_table(board: usize, get: unsafe extern "C" fn(*mut usize) -> *const u8) -> &'static [u8] {
    let _ = oracle(board);
    let mut length = 0;
    // SAFETY: the table lives as long as the library, which is never unloaded.
    unsafe {
        let data = get(&mut length);
        std::slice::from_raw_parts(data, length)
    }
}

/// Formatter results by call, as written by f072_frames.py.
type Formats = std::collections::HashMap<String, (Vec<u8>, usize)>;

thread_local! {
    /// While dumping frames: the formatter calls made, and the F072 image's
    /// results to use in place of the host formatter's.
    static FORMAT_CALLS: std::cell::RefCell<Option<std::collections::BTreeSet<String>>> =
        const { std::cell::RefCell::new(None) };
    static IMAGE_FORMATS: std::cell::RefCell<Formats> = std::cell::RefCell::default();
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A formatter call as one line of text.
fn format_key(pattern: &[u8], args: &[Arg<'_>], decimal: Decimal) -> String {
    let mut key = format!(
        "{} {}",
        matches!(decimal, Decimal::Comma) as u8,
        hex(pattern)
    );
    for &arg in args {
        key += &match arg {
            Arg::Signed(v) => format!(" i{:08x}", v as u32),
            Arg::Unsigned(v) => format!(" i{v:08x}"),
            Arg::Char(v) => format!(" i{v:08x}"),
            Arg::Float(v) => format!(" f{:08x}", v.to_bits()),
            Arg::Str(v) => format!(" s{}", hex(v.split(|&b| b == 0).next().unwrap_or(v))),
            Arg::NullStr => unreachable!("the plot passes no null string"),
        };
    }
    key
}

/// How `vna_core::fmt` answered the formatter calls of the port.
#[derive(Default)]
struct Landed {
    served: usize,
    /// Calls with a value beyond 32 bits, which C converts undefined and
    /// `vna_core::fmt` saturates: not compared.
    too_large: usize,
    /// The calls whose text or count differs from the reference, each with what
    /// `vna_core::fmt` printed.
    differing: std::collections::BTreeSet<String>,
}

thread_local! {
    /// When set, every formatter call of the port is also made with
    /// `vna_core::fmt` and compared with the reference.
    static LANDED: std::cell::RefCell<Option<Landed>> = const { std::cell::RefCell::new(None) };
}

/// Whether a call has a value beyond 32 bits: `%f` of a finite value of 2^32 or
/// more, or `%F` of one still that large after its largest SI prefix.
fn has_too_large_value(pattern: &[u8], args: &[Arg<'_>]) -> bool {
    let mut args = args.iter();
    let mut bytes = pattern.iter();
    while let Some(&byte) = bytes.next() {
        if byte != b'%' {
            continue;
        }
        let Some(&kind) = bytes.find(|b| !b"-+ jb.0123456789".contains(b)) else {
            break;
        };
        if kind == b'%' {
            continue;
        }
        let Some(&arg) = args.next() else {
            break;
        };
        let fixed = 4_294_967_296.0f32;
        let limit = if kind == b'F' { fixed * 1e24 } else { fixed };
        if let Arg::Float(v) = arg
            && v.is_finite()
            && v.abs() >= limit
        {
            return true;
        }
    }
    false
}

fn compare_landed(
    pattern: &[u8],
    args: &[Arg<'_>],
    decimal: Decimal,
    reference: &(Vec<u8>, usize),
) {
    LANDED.with_borrow_mut(|report| {
        let Some(report) = report else { return };
        if has_too_large_value(pattern, args) {
            report.too_large += 1;
            return;
        }
        let mut text = [0; 256];
        let length = vna_core::fmt::format_buf(&mut text, pattern, args, decimal)
            .expect("a pattern the formatter takes");
        report.served += 1;
        if text[..length] != reference.0[..] || length != reference.1 {
            let printed = String::from_utf8_lossy(&text[..length]);
            let key = format_key(pattern, args, decimal);
            report.differing.insert(format!("{key} {printed:?}"));
        }
    });
}

/// One formatter call of the port: the formatted bytes and the count returned.
fn c_format(board: usize, pattern: &[u8], args: &[Arg<'_>], decimal: Decimal) -> (Vec<u8>, usize) {
    let result = reference_format(board, pattern, args, decimal);
    compare_landed(pattern, args, decimal, &result);
    result
}

/// The C formatter, or the F072 image's result when those are loaded.
fn reference_format(
    board: usize,
    pattern: &[u8],
    args: &[Arg<'_>],
    decimal: Decimal,
) -> (Vec<u8>, usize) {
    let dumping = FORMAT_CALLS.with(|calls| calls.borrow().is_some());
    if dumping {
        let key = format_key(pattern, args, decimal);
        FORMAT_CALLS.with(|calls| calls.borrow_mut().as_mut().unwrap().insert(key.clone()));
        let image = IMAGE_FORMATS.with(|formats| {
            let formats = formats.borrow();
            // With the image's results loaded, every call must have one.
            (!formats.is_empty()).then(|| formats.get(&key).cloned().expect("call not in table"))
        });
        if let Some(result) = image {
            return result;
        }
    }
    let pattern = CString::new(pattern).unwrap();
    let mut strings = Vec::new();
    let args: Vec<CArg> = args
        .iter()
        .map(|&arg| {
            let mut c = CArg {
                kind: b'i',
                integer: 0,
                number: 0.0,
                string: std::ptr::null(),
            };
            match arg {
                Arg::Signed(v) => c.integer = v as u32,
                Arg::Unsigned(v) => c.integer = v,
                Arg::Char(v) => c.integer = u32::from(v),
                Arg::Float(v) => {
                    c.kind = b'f';
                    c.number = v;
                }
                Arg::Str(v) => {
                    let end = v.iter().position(|&b| b == 0).unwrap_or(v.len());
                    strings.push(CString::new(&v[..end]).unwrap());
                    c.kind = b's';
                    c.string = strings.last().unwrap().as_ptr();
                }
                Arg::NullStr => unreachable!("the plot passes no null string"),
            }
            c
        })
        .collect();
    let mut bytes = [0u8; 256];
    let mut size = 0;
    let separator = match decimal {
        Decimal::Dot => b'.',
        Decimal::Comma => b',',
    };
    // SAFETY: the buffer holds the 256 bytes the stream is limited to, and the
    // arguments and their strings live through the call.
    let count = unsafe {
        (oracle(board).format)(
            bytes.as_mut_ptr(),
            &mut size,
            pattern.as_ptr(),
            args.as_ptr(),
            args.len() as c_int,
            c_int::from(separator),
        )
    };
    (bytes[..size].to_vec(), count as usize)
}

// ------------------------------------------------- The port's platform --

thread_local! {
    /// While set, the port formats with `vna_core::fmt` itself, and this counts
    /// its calls with a value beyond 32 bits.
    static LANDED_FORMATS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Whether the port's call goes to `vna_core::fmt`.
fn landed_formats(pattern: &[u8], args: &[Arg<'_>]) -> bool {
    let beyond = LANDED_FORMATS.get();
    LANDED_FORMATS.set(beyond.map(|n| n + usize::from(has_too_large_value(pattern, args))));
    beyond.is_some()
}

/// The traits of the port served by the C leaf functions of one board.
struct Host<const BOARD: usize>;

thread_local! {
    /// Convert float to integer as the F072 does, for the image comparison.
    static ARM_CONVERSIONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl<const B: usize> Math for Host<B> {
    fn sqrtf(x: f32) -> f32 {
        // SAFETY: a pure function.
        unsafe { (oracle(B).sqrtf)(x) }
    }
    fn log10f_x_10(x: f32) -> f32 {
        // SAFETY: a pure function.
        unsafe { (oracle(B).log10f_x_10)(x) }
    }
    fn atan2f_deg(y: f32, x: f32) -> f32 {
        // SAFETY: a pure function.
        unsafe { (oracle(B).atan2f_deg)(y, x) }
    }
    fn f32_to_i32(x: f32) -> i32 {
        if ARM_CONVERSIONS.get() {
            // __aeabi_f2iz saturates, a NaN by its sign.
            if x.is_nan() {
                return if x.is_sign_negative() {
                    i32::MIN
                } else {
                    i32::MAX
                };
            }
            return x as i32;
        }
        // SAFETY: a pure function.
        unsafe { (oracle(B).f32_to_i32)(x) }
    }
}

impl<const B: usize> Platform for Host<B> {
    fn markers() -> &'static [u8] {
        c_table(B, oracle(B).markers)
    }
    fn reference() -> &'static [u8] {
        c_table(B, oracle(B).reference)
    }
    fn format(sink: &mut dyn Sink, pattern: &[u8], args: &[Arg<'_>], decimal: Decimal) -> usize {
        if landed_formats(pattern, args) {
            return vna_core::fmt::format(sink, pattern, args, decimal).unwrap();
        }
        let (bytes, count) = c_format(B, pattern, args, decimal);
        let _ = sink.write(&bytes);
        count
    }
    fn format_buf(buffer: &mut [u8], pattern: &[u8], args: &[Arg<'_>], decimal: Decimal) -> usize {
        if landed_formats(pattern, args) {
            return vna_core::fmt::format_buf(buffer, pattern, args, decimal).unwrap();
        }
        let (bytes, _) = c_format(B, pattern, args, decimal);
        let length = bytes.len().min(buffer.len().saturating_sub(1));
        buffer[..length].copy_from_slice(&bytes[..length]);
        length
    }
    fn clear(cell: &mut [u8; CELL_BYTES], color: u16) {
        // SAFETY: the cell is an aligned buffer of CELL by CELL pixels.
        unsafe { (oracle(B).cell_clear)(cell.as_mut_ptr().cast(), color) }
    }
    fn pixel(cell: &mut [u8; CELL_BYTES], x: usize, y: usize, color: u16) {
        assert!(x < 32 && y < 32, "pixel ({x}, {y}) outside the cell");
        cell[(y * 32 + x) * 2..][..2].copy_from_slice(&color.to_le_bytes());
    }
    fn line(cell: &mut [u8; CELL_BYTES], x0: i32, y0: i32, x1: i32, y1: i32, color: u16) {
        // SAFETY: cell_drawline clips to the cell.
        unsafe { (oracle(B).cell_line)(cell.as_mut_ptr().cast(), x0, y0, x1, y1, color) }
    }
    fn bitmap(
        cell: &mut [u8; CELL_BYTES],
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        bits: &[u8],
        color: u16,
    ) {
        assert!(bits.len() >= (h * w.div_ceil(8)) as usize, "short bitmap");
        // SAFETY: cell_blit_bitmap clips to the cell and reads h rows.
        unsafe {
            (oracle(B).cell_bitmap)(cell.as_mut_ptr().cast(), x, y, w, h, bits.as_ptr(), color)
        }
    }
    fn glyph(
        cell: &mut [u8; CELL_BYTES],
        small: bool,
        x: i32,
        y: i32,
        ch: u8,
        color: u16,
        shadow: u16,
    ) -> i32 {
        // SAFETY: the glyph drawing clips to the cell.
        unsafe {
            (oracle(B).cell_glyph)(
                cell.as_mut_ptr().cast(),
                c_int::from(small),
                x,
                y,
                c_int::from(ch),
                color,
                shadow,
            )
        }
    }
}

// ------------------------------------------------- The port's display --

const OP_CELL: u16 = 1;
const OP_FILL: u16 = 2;
const OP_TEXT: u16 = 3;
const OP_BITMAP: u16 = 4;
const OP_BACKUP: u16 = 5;

#[repr(C, align(4))]
struct Aligned([u8; CELL_BYTES]);

/// What a cell buffer holds before the port draws into it, so that a pixel it
/// leaves alone differs from C.
const STALE: u8 = 0xa5;

/// A bus fault of the port's display.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    /// Stops once this many cells arrived; the next one, if any was drawn, is
    /// lost.
    After(usize),
    /// Every cell is drawn and sent, and the fault shows on the last one.
    AtEnd,
}

/// The display and board services of the port, recording what oracle.c
/// records for C.
struct Env {
    log: Vec<u16>,
    battery: i16,
    slot: u16,
    /// Negative control: flip one bit of a pixel of this cell number.
    corrupt: Option<usize>,
    /// How the display fails, if it does.
    fault: Option<Fault>,
    cells: usize,
}

impl Env {
    fn send_cell(&mut self, r: Rect, cell: &[u8; CELL_BYTES]) {
        self.log.extend([OP_CELL, r.x, r.y, r.w, r.h]);
        let start = self.log.len();
        let pixels = usize::from(r.w) * usize::from(r.h);
        let (cell, _) = cell.as_chunks::<2>();
        self.log
            .extend(cell[..pixels].iter().map(|&p| u16::from_le_bytes(p)));
        if self.corrupt == Some(self.cells) {
            self.log[start + pixels / 2] ^= 1;
        }
        self.cells += 1;
    }
}

impl Screen for Env {
    /// As the driver does it: two buffers in turn.
    fn stream_cells(
        &mut self,
        next: &mut dyn FnMut(&mut [u8; CELL_BYTES]) -> Option<Rect>,
    ) -> bool {
        if self.fault == Some(Fault::After(0)) {
            return false;
        }
        // The cells of the larger screen, 480 by 320; a pass draws each once.
        const CELLS: usize = 15 * 10;
        let mut buffers = [Aligned([0; CELL_BYTES]), Aligned([0; CELL_BYTES])];
        for (arrived, turn) in (0..2).cycle().take(CELLS + 1).enumerate() {
            buffers[turn].0.fill(STALE);
            let Some(rect) = next(&mut buffers[turn].0) else {
                return self.fault != Some(Fault::AtEnd);
            };
            if self.fault == Some(Fault::After(arrived)) {
                return false;
            }
            self.send_cell(rect, &buffers[turn].0);
        }
        panic!("the plot drew more cells than the screen holds");
    }
    fn fill(&mut self, r: Rect, color: u16) {
        self.log.extend([OP_FILL, r.x, r.y, r.w, r.h, color]);
    }
    fn small_text(&mut self, x: u16, y: u16, text: &[u8], color: u16, background: u16) {
        let length = text.len() as u16;
        self.log
            .extend([OP_TEXT, x, y, color, background, 1, length]);
        self.log.extend(text.iter().map(|&b| u16::from(b)));
    }
    fn bitmap(&mut self, r: Rect, bits: &[u8], color: u16, background: u16) {
        let length = r.h * r.w.div_ceil(8);
        self.log
            .extend([OP_BITMAP, r.x, r.y, r.w, r.h, color, background, length]);
        self.log
            .extend(bits[..usize::from(length)].iter().map(|&b| u16::from(b)));
    }
}

impl System for Env {
    fn battery_millivolts(&mut self) -> i16 {
        self.battery
    }
    fn last_save_slot(&self) -> u16 {
        self.slot
    }
    fn update_backup<const N: usize>(&mut self, _: &AppState<N>) {
        self.log.push(OP_BACKUP);
    }
}

/// One record of a log, for the failure message.
fn records(log: &[u16]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < log.len() {
        let w = &log[at..];
        let (length, text) = match w[0] {
            OP_CELL => {
                let pixels = usize::from(w[3]) * usize::from(w[4]);
                (
                    5 + pixels,
                    format!("cell x={} y={} w={} h={}", w[1], w[2], w[3], w[4]),
                )
            }
            OP_FILL => (
                6,
                format!(
                    "fill x={} y={} w={} h={} color={:04x}",
                    w[1], w[2], w[3], w[4], w[5]
                ),
            ),
            OP_TEXT => {
                let n = usize::from(w[6]);
                let text: Vec<u8> = w[7..7 + n].iter().map(|&b| b as u8).collect();
                (
                    7 + n,
                    format!(
                        "text x={} y={} fg={:04x} bg={:04x} small={} {:?}",
                        w[1],
                        w[2],
                        w[3],
                        w[4],
                        w[5],
                        String::from_utf8_lossy(&text)
                    ),
                )
            }
            OP_BITMAP => (
                8 + usize::from(w[7]),
                format!(
                    "bitmap x={} y={} w={} h={} {:?}",
                    w[1],
                    w[2],
                    w[3],
                    w[4],
                    &w[8..8 + usize::from(w[7])]
                ),
            ),
            OP_BACKUP => (1, "backup".to_string()),
            other => panic!("bad record {other}"),
        };
        out.push((at, text));
        at += length;
    }
    out
}

fn describe_difference(c: &[u16], rust: &[u16]) -> String {
    let (cr, rr) = (records(c), records(rust));
    let word = c
        .iter()
        .zip(rust)
        .position(|(a, b)| a != b)
        .unwrap_or(c.len().min(rust.len()));
    let record = cr.iter().rposition(|&(at, _)| at <= word).unwrap_or(0);
    let mut text = format!(
        "C has {} operations, Rust {}; first difference in operation {record}:\n  C    {}\n  Rust {}",
        cr.len(),
        rr.len(),
        cr.get(record).map_or("(none)", |r| &r.1),
        rr.get(record).map_or("(none)", |r| &r.1),
    );
    if let Some(&(at, _)) = cr.get(record)
        && c.get(at) == Some(&OP_CELL)
        && word >= at + 5
    {
        let width = usize::from(c[at + 3]);
        let mut differing = Vec::new();
        for i in 0..width * usize::from(c[at + 4]) {
            if c.get(at + 5 + i) != rust.get(at + 5 + i) {
                differing.push((
                    i % width,
                    i / width,
                    c.get(at + 5 + i).copied(),
                    rust.get(at + 5 + i).copied(),
                ));
            }
        }
        text += &format!(
            "\n  {} pixels differ, first (x, y, C, Rust): {:04x?}",
            differing.len(),
            &differing[..differing.len().min(8)]
        );
    }
    text
}

// ------------------------------------------------------------- States --

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n)) as u32
    }
    fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }
    fn float(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * (self.below(1 << 24) as f32 / (1 << 24) as f32)
    }
    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u32) as usize]
    }
}

const SPECIAL: [f32; 18] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::MAX,
    1e30,
    -1e30,
    1e-30,
    1e-44,
    0.999_999_9,
    -0.999_999_9,
    1.000_000_1,
    5.5,
    -123_456.0,
    2e9,
];

/// Two channels of reflection and transmission data. `style` 0 is a smooth
/// resonance, 1 noise, 2 a resonance with special values, 3 mostly special.
fn data<const N: usize>(rng: &mut Rng, style: u32) -> [[[f32; 2]; N]; 2] {
    let mut out = [[[0.0; 2]; N]; 2];
    for (channel, samples) in out.iter_mut().enumerate() {
        let turns = rng.float(0.2, 6.0);
        let phase = rng.float(0.0, 6.3);
        let center = rng.float(0.2, 0.8);
        let width = rng.float(0.02, 0.4);
        let depth = rng.float(0.1, 1.1);
        for (i, sample) in samples.iter_mut().enumerate() {
            let t = i as f32 / N as f32;
            let bell = 1.0 / (1.0 + ((t - center) / width).powi(2));
            let magnitude = if channel == 0 {
                1.0 - depth * bell
            } else {
                depth * bell
            };
            let angle = phase + turns * std::f32::consts::TAU * t + (t - center).atan();
            *sample = [magnitude * angle.cos(), magnitude * angle.sin()];
            match style {
                1 => *sample = [rng.float(-1.5, 1.5), rng.float(-1.5, 1.5)],
                2 if rng.chance(8) => sample[rng.below(2) as usize] = rng.pick(&SPECIAL),
                3 => *sample = [rng.pick(&SPECIAL), rng.pick(&SPECIAL)],
                _ => {}
            }
        }
    }
    out
}

/// A state and the board services of one case.
struct Case<const N: usize> {
    state: Box<AppState<N>>,
    slot: u16,
    battery: i16,
    smooth: u8,
}

const FREQUENCIES: [u32; 9] = [
    0,
    600,
    50_000,
    1_000_000,
    27_000_000,
    144_000_000,
    900_000_000,
    1_500_000_000,
    2_700_000_000,
];

/// The reference position and scale of a type in the C `trace_info_list`.
fn c_defaults(board: usize, kind: u8) -> (f32, f32) {
    let (mut refpos, mut scale) = (0.0, 0.0);
    // SAFETY: reads one entry of a constant table into two floats.
    unsafe { (oracle(board).trace_default)(c_int::from(kind), &mut refpos, &mut scale) };
    (refpos, scale)
}

fn default_case<const N: usize>(board: usize, rng: &mut Rng) -> Case<N> {
    let mut state = Box::new(AppState::<N>::zeroed());
    let touch = [H_TOUCH_CALIBRATION, H4_TOUCH_CALIBRATION][board];
    state.init(&default_config(touch));
    state.load_default_properties();
    state.props.sweep_points = N as u16;
    state.measured = data(rng, 0);
    Case {
        state,
        slot: 0,
        battery: 3900,
        smooth: 0,
    }
}

/// A random but valid state: everything the plot reads is varied.
fn random_case<const N: usize>(board: usize, rng: &mut Rng) -> Case<N> {
    let mut case = default_case::<N>(board, rng);
    let state = &mut *case.state;
    let config = &mut state.config;
    for bit in [
        vna_mode::SEARCH,
        vna_mode::SHOW_GRID,
        vna_mode::DOT_GRID,
        vna_mode::SEPARATOR,
    ] {
        if rng.chance(30) {
            config.mode ^= 1 << bit;
        }
    }
    config.lever_mode = rng.below(6) as u8;
    config.bandwidth = rng.pick(&[0, 1, 3, 9, 33, 99, 363, 1999]);
    if rng.chance(20) {
        for color in &mut config.palette {
            *color = rng.next() as u16;
        }
    }

    let props = &mut state.props;
    let mut start = rng.pick(&FREQUENCIES);
    let mut stop = rng.pick(&FREQUENCIES);
    if rng.chance(10) {
        stop = start; // CW
    } else if rng.chance(50) {
        start = rng.below(2_700_000_000);
        stop = start.saturating_add(rng.pick(&[1, 101, 4000, 1_000_000, 900_000_000]));
    }
    (props.sweep_start, props.sweep_stop) = (start.min(stop), start.max(stop));
    props.sweep_points = match rng.below(5) {
        0 => rng.pick(&[11, 21, 51]),
        1 => 11 + rng.below(N as u32 - 10) as u16,
        _ => N as u16,
    };
    props.frequency_step = rng.below(1_000_000);
    props.set_calibration_grid(props.sweep());
    if rng.chance(30) {
        props.calibration_stop = props.calibration_stop.saturating_add(1000);
    }
    props.calibration_status = if rng.chance(50) {
        rng.next() as u16 & 0x1FFF
    } else {
        0
    };
    props.mode = 0;
    if rng.chance(30) {
        props.mode |= props_mode::DOMAIN_TIME;
        props.mode |= rng.pick(&[
            props_mode::TD_FUNC_BANDPASS,
            props_mode::TD_FUNC_LOWPASS_IMPULSE,
            props_mode::TD_FUNC_LOWPASS_STEP,
        ]);
    }
    for flag in [
        props_mode::TD_CENTER_SPAN,
        props_mode::TD_MARKER_TRACK,
        props_mode::TD_MARKER_DELTA,
    ] {
        if rng.chance(25) {
            props.mode |= flag;
        }
    }
    props.power = rng.pick(&[0, 1, 2, 3, 255]);
    props.calibration_power = if rng.chance(50) {
        props.power
    } else {
        rng.pick(&[0, 3, 255])
    };
    for trace in &mut props.traces {
        trace.enabled = u8::from(rng.chance(70));
        trace.kind = rng.below(u32::from(kind::COUNT)) as u8;
        trace.channel = rng.below(2) as u8;
        trace.smith_format = rng.below(13) as u8;
        let (refpos, scale) = c_defaults(board, trace.kind);
        trace.reference_position = if rng.chance(50) {
            refpos
        } else {
            rng.float(-2.0, 10.0)
        };
        trace.scale = if rng.chance(50) {
            scale
        } else {
            rng.pick(&[
                1e-12, 1e-9, 1e-3, 0.1, 0.125, 1.0, 2.5, 10.0, 90.0, 1000.0, 1e6,
            ])
        };
    }
    for marker in &mut props.markers {
        marker.enabled = u8::from(rng.chance(40));
        marker.index = rng.below(u32::from(props.sweep_points)) as u16;
        marker.frequency = 0;
    }
    let enabled: Vec<i8> = (0..8)
        .filter(|&m| props.markers[m as usize].enabled != 0)
        .collect();
    props.active_marker = if enabled.is_empty() || rng.chance(10) {
        -1
    } else {
        rng.pick(&enabled)
    };
    props.previous_marker = if enabled.is_empty() || rng.chance(40) {
        -1
    } else {
        rng.pick(&enabled)
    };
    let shown: Vec<i8> = (0..4)
        .filter(|&t| props.traces[t as usize].enabled != 0)
        .collect();
    props.current_trace = if shown.is_empty() {
        -1
    } else {
        rng.pick(&shown)
    };
    if rng.chance(40) {
        props.electrical_delay = [rng.float(-2e-9, 2e-9), rng.float(-2e-8, 2e-8)];
    }
    if rng.chance(30) {
        props.transmission_offset = rng.float(-30.0, 30.0);
    }
    if rng.chance(20) {
        props.port_impedance = rng.pick(&[1.0, 25.0, 75.0, 300.0, 0.0]);
    }
    props.velocity_factor = rng.pick(&[1, 66, 70, 100]);
    props.measurement = 0;

    let style = rng.pick(&[0, 0, 0, 1, 2, 3]);
    state.measured = data(rng, style);
    case.slot = rng.pick(&[0, 1, 4, 6, 0xFFFF]);
    case.battery = rng.pick(&[0, -5, 3200, 3399, 3400, 3750, 4100, 4300]);
    case.smooth = rng.pick(&[0, 0, 1, 4, 8]);
    case.state.set_smooth_factor(case.smooth);
    case
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Boot,
    Redraw(u16),
    Data(u64),
    Marker(i8, u16),
    Drag(i8),
    Search,
    SearchDir(u16, i16),
    Store,
    Area(u16, u16),
    Menu,
    Battery(i16),
    Scale(u8, f32),
    Refpos(u8, f32),
    Enable(u8, bool),
    Palette(u8, u16),
}

fn random_steps<Bd: Board>(rng: &mut Rng, points: u16, count: usize) -> Vec<Step> {
    let mut steps = vec![Step::Boot];
    for _ in 0..count {
        let index = rng.below(u32::from(points)) as u16;
        let marker = rng.below(8) as i8;
        let t = rng.below(4) as u8;
        steps.push(match rng.below(15) {
            0 => Step::Redraw(rng.next() as u16 & 0x7FF),
            1 | 2 => Step::Data(rng.next() | 1),
            3 => Step::Marker(marker, index),
            4 => Step::Drag(marker),
            5 => Step::Search,
            6 => Step::SearchDir(index, rng.pick(&[-1, 1])),
            7 => Step::Store,
            8 => rng.pick(&[
                Step::Area(0, 0),
                Step::Area(Bd::AREA_WIDTH as u16, Bd::AREA_HEIGHT as u16),
                Step::Area(
                    (Bd::LCD_WIDTH - Bd::OFFSET_X - Bd::MENU_BUTTON_WIDTH) as u16,
                    Bd::AREA_HEIGHT as u16,
                ),
            ]),
            9 => Step::Menu,
            10 => Step::Battery(rng.pick(&[0, 3300, 3401, 3900, 4200])),
            11 => Step::Scale(t, rng.pick(&[0.0, 0.001, 0.2, 1.0, 10.0, 90.0, -5.0])),
            12 => Step::Refpos(t, rng.pick(&[0.0, 1.0, 4.0, 7.5, 8.0, -1.0, 20.0])),
            13 => Step::Enable(t, rng.chance(50)),
            _ => Step::Palette(rng.below(10) as u8, rng.next() as u16),
        });
    }
    steps
}

// ------------------------------------------------------------- Running --

/// The two sides of one board. The library has one set of C globals.
struct Rig<Bd: Board, const B: usize, const N: usize> {
    plot: Box<Plot<Bd, Host<B>, N>>,
    case: Case<N>,
    env: Env,
    board: PhantomData<Bd>,
}

impl<Bd: Board, const B: usize, const N: usize> Rig<Bd, B, N> {
    fn new(mut case: Case<N>) -> Self {
        let c = oracle(B);
        let image = case.state.props.encode().to_vec();
        let config = case.state.config.encode().to_vec();
        // SAFETY: the buffers have the sizes of the C objects, checked here.
        unsafe {
            assert_eq!((c.config_size)(), config.len());
            assert_eq!((c.props_size)(), image.len());
            (c.reset)();
            (c.load)(
                config.as_ptr(),
                image.as_ptr(),
                case.state.measured.as_ptr().cast(),
                case.slot,
                case.smooth,
                case.battery,
            );
        }
        let mut plot = Box::new(Plot::<Bd, Host<B>, N>::zeroed());
        plot.init();
        let env = Env {
            log: Vec::new(),
            battery: case.battery,
            slot: case.slot,
            corrupt: None,
            fault: None,
            cells: 0,
        };
        Self {
            plot,
            case,
            env,
            board: PhantomData,
        }
    }

    /// Runs a step on both sides.
    fn apply(&mut self, step: Step) {
        let c = oracle(B);
        let plot = &mut *self.plot;
        let state = &mut *self.case.state;
        let env = &mut self.env;
        // SAFETY: the oracle was loaded with a valid state; every call below
        // stays within what the firmware does with it.
        unsafe {
            match step {
                Step::Boot => {
                    (c.update_frequencies)();
                    state.update_frequencies(plot);
                    (c.request)(redraw::PLOT | redraw::ALL);
                    state.request_to_redraw(redraw::PLOT | redraw::ALL);
                }
                Step::Redraw(mask) => {
                    (c.request)(mask);
                    state.request_to_redraw(mask);
                }
                Step::Data(seed) => {
                    let mut rng = Rng(seed);
                    let style = rng.pick(&[0, 0, 1, 2]);
                    state.measured = data(&mut rng, style);
                    (c.measured)(state.measured.as_ptr().cast());
                    (c.request)(redraw::PLOT);
                    state.request_to_redraw(redraw::PLOT);
                }
                Step::Marker(marker, index) => {
                    (c.set_marker_index)(c_int::from(marker), c_int::from(index));
                    state.set_marker_index(plot, marker, i32::from(index));
                }
                Step::Drag(marker) => {
                    (c.redraw_marker)(c_int::from(marker));
                    plot.redraw_marker(state, env, &mut NoOverlay, marker);
                }
                Step::Search => {
                    // C reads the active marker without checking it.
                    if state.props.active_marker >= 0 {
                        (c.marker_search)();
                        plot.marker_search(state);
                    }
                }
                Step::SearchDir(from, dir) => {
                    if state.props.active_marker >= 0 {
                        (c.marker_search_dir)(c_int::from(from), c_int::from(dir));
                        plot.marker_search_dir(state, from as i16, dir);
                    }
                }
                Step::Scale(t, scale) => {
                    (c.set_trace_scale)(c_int::from(t), scale);
                    state.set_trace_scale(usize::from(t), scale);
                }
                Step::Refpos(t, refpos) => {
                    (c.set_trace_refpos)(c_int::from(t), refpos);
                    state.set_trace_refpos(usize::from(t), refpos);
                }
                Step::Enable(t, enable) => {
                    (c.set_trace_enable)(c_int::from(t), c_int::from(enable));
                    state.set_trace_enable(usize::from(t), enable);
                }
                Step::Palette(i, color) => {
                    (c.set_palette)(c_int::from(i), c_int::from(color));
                    state.config.palette[usize::from(i)] = color;
                    state.request_to_redraw(redraw::ALL);
                }
                Step::Store => {
                    (c.toggle_store)();
                    plot.toggle_stored_trace(state);
                    (c.request)(redraw::AREA);
                    state.request_to_redraw(redraw::AREA);
                }
                Step::Area(w, h) => {
                    (c.set_area)(c_int::from(w), c_int::from(h));
                    plot.set_area_size(w, h);
                    (c.request)(redraw::AREA | redraw::FREQUENCY);
                    state.request_to_redraw(redraw::AREA | redraw::FREQUENCY);
                }
                Step::Menu => {
                    (c.menu_cells)();
                    plot.request_to_draw_cells_behind_menu(state);
                }
                Step::Battery(millivolts) => {
                    (c.set_vbat)(millivolts);
                    env.battery = millivolts;
                    (c.battery_redraw)();
                    plot.request_battery_redraw(state, millivolts);
                }
            }
            if !matches!(step, Step::Drag(_)) {
                (c.draw_all)();
                plot.draw_all(state, env, &mut NoOverlay);
            }
        }
    }

    /// Compares what the two sides drew and kept since the last call.
    fn compare(&mut self) -> Result<(), String> {
        let c = oracle(B);
        let mut length = 0;
        let mut props = vec![0u8; Properties::<N>::SIZE];
        // SAFETY: the log is valid until the next drawing; props has the size
        // of the C object.
        let (expected, requests) = unsafe {
            let log = (c.log)(&mut length);
            (c.props_out)(props.as_mut_ptr());
            (
                std::slice::from_raw_parts(log, length).to_vec(),
                (c.requests)(),
            )
        };
        // SAFETY: clears the log.
        unsafe { (c.log_clear)() };
        let actual = std::mem::take(&mut self.env.log);
        if expected != actual {
            return Err(describe_difference(&expected, &actual));
        }
        if requests != self.case.state.redraw_requests() {
            return Err(format!(
                "redraw requests: C {requests:04x}, Rust {:04x}",
                self.case.state.redraw_requests()
            ));
        }
        let mine = self.case.state.props.encode();
        let end = Properties::<N>::CHECKSUM_OFFSET;
        if let Some(at) = props[..end]
            .iter()
            .zip(&mine[..end])
            .position(|(a, b)| a != b)
        {
            return Err(format!(
                "properties differ at byte {at}: C {:02x}, Rust {:02x}",
                props[at], mine[at]
            ));
        }
        Ok(())
    }

    /// Trace values, names and marker picking at random places.
    fn compare_functions(&mut self, rng: &mut Rng) -> Result<(), String> {
        let c = oracle(B);
        let state = &*self.case.state;
        let points = state.props.sweep_points;
        for _ in 0..40 {
            let k = rng.below(u32::from(kind::COUNT)) as u8;
            let channel = rng.below(2) as u8;
            let i = rng.below(u32::from(points)) as usize;
            if k == kind::SMITH || k == kind::POLAR {
                continue;
            }
            // SAFETY: a pure function of the loaded state.
            let expected = unsafe { (c.value)(c_int::from(k), c_int::from(channel), i as c_int) };
            let actual = value::<Host<B>, N>(k, state, channel, i);
            if expected.to_bits() != actual.to_bits() && !(expected.is_nan() && actual.is_nan()) {
                return Err(format!(
                    "value of type {k}, channel {channel}, point {i}, data {:?}: C {expected:e}, Rust {actual:e}",
                    state.measured[usize::from(channel)][i]
                ));
            }
        }
        for t in 0..4 {
            if state.props.traces[t].enabled == 0 {
                continue;
            }
            let x = rng.below(Bd::LCD_WIDTH as u32) as i32 - 5;
            let y = rng.below(Bd::LCD_HEIGHT as u32) as i32 - 5;
            // SAFETY: reads the point positions of an enabled trace.
            let (nearest, distance) = unsafe {
                (
                    (c.nearest)(x, y, t as c_int),
                    (c.distance)(t as c_int, 3, x, y),
                )
            };
            let mine = self
                .plot
                .search_nearest_index(points, x, y, t)
                .map_or(-1, i32::from);
            let apart = self.plot.distance_to_index(t, 3, x as i16, y as i16);
            if nearest != mine || distance != apart {
                return Err(format!(
                    "picking on trace {t} at ({x}, {y}): C index {nearest} distance {distance}, Rust index {mine} distance {apart}"
                ));
            }
        }
        Ok(())
    }
}

/// The C globals of a board allow one test at a time.
static LOCKS: [Mutex<()>; 2] = [Mutex::new(()), Mutex::new(())];

fn lock(board: usize) -> std::sync::MutexGuard<'static, ()> {
    LOCKS[board]
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn run_case<Bd: Board, const B: usize, const N: usize>(
    case: Case<N>,
    steps: &[Step],
    rng: &mut Rng,
) -> Result<(), String> {
    let mut rig = Rig::<Bd, B, N>::new(case);
    for (number, &step) in steps.iter().enumerate() {
        rig.apply(step);
        rig.compare()
            .map_err(|e| format!("step {number} {step:?}: {e}"))?;
    }
    rig.compare_functions(rng)
}

fn describe_state<const N: usize>(case: &Case<N>) -> String {
    let p = &case.state.props;
    format!(
        "sweep {:?} mode {:04x} vna {:04x} traces {:?} markers {:?} active {} previous {} current {}",
        p.sweep(),
        p.mode,
        case.state.config.mode,
        p.traces,
        p.markers,
        p.active_marker,
        p.previous_marker,
        p.current_trace
    )
}

/// The channel, data style and domain of the per-type states.
const VARIANTS: [(u8, u32, u16); 4] = [
    (0, 0, 0),
    (1, 2, 0),
    (0, 3, 0),
    (1, 0, props_mode::DOMAIN_TIME),
];

/// One trace of the given type with two markers, the second for a delta.
fn typed_case<const N: usize>(
    board: usize,
    rng: &mut Rng,
    (k, smith): (u8, u8),
    (channel, style, domain): (u8, u32, u16),
) -> Case<N> {
    let mut case = default_case::<N>(board, rng);
    let p = &mut case.state.props;
    p.mode = domain;
    for (t, trace) in p.traces.iter_mut().enumerate() {
        trace.enabled = u8::from(t == 0);
    }
    let (refpos, scale) = c_defaults(board, k);
    p.traces[0].kind = k;
    p.traces[0].channel = channel;
    p.traces[0].smith_format = smith;
    p.traces[0].reference_position = refpos;
    p.traces[0].scale = scale;
    p.markers[0].index = N as u16 / 3;
    p.markers[1].enabled = 1;
    p.markers[1].index = N as u16 / 2;
    p.previous_marker = 1;
    case.state.measured = data(rng, style);
    case
}

/// Every trace type and Smith marker format.
fn types() -> impl Iterator<Item = (u8, u8)> {
    (0..kind::COUNT).flat_map(|k| {
        let formats = if k == kind::SMITH { 13 } else { 1 };
        (0..formats).map(move |smith| (k, smith))
    })
}

/// Every trace type, Smith format and channel, with ordinary and special data.
fn every_type<Bd: Board, const B: usize, const N: usize>() -> usize {
    let mut rng = Rng(0x5eed);
    let mut cases = 0;
    for kind in types() {
        for variant in VARIANTS {
            let case = typed_case::<N>(B, &mut rng, kind, variant);
            let steps = [
                Step::Boot,
                Step::Data(rng.next() | 1),
                Step::Drag(0),
                Step::Search,
            ];
            run_case::<Bd, B, N>(case, &steps, &mut rng)
                .unwrap_or_else(|e| panic!("type and format {kind:?} variant {variant:?}: {e}"));
            cases += 1;
        }
    }
    cases
}

/// The verification owner's redraw sequence: a full redraw, then one marker
/// move, one scale change, one trace turned off and one color change, each in
/// its own pass, for both default and two-trace screens.
fn redraw_sequence<Bd: Board, const B: usize, const N: usize>() -> usize {
    let mut rng = Rng(0x511);
    let mut cases = 0;
    for kind in [(kind::LOGMAG, 0), (kind::SMITH, 1), (kind::POLAR, 0)] {
        let mut case = typed_case::<N>(B, &mut rng, kind, VARIANTS[0]);
        case.state.props.traces[1].enabled = 1;
        let steps = [
            Step::Boot,
            Step::Marker(0, N as u16 - 1),
            Step::Scale(0, 2.5),
            Step::Enable(1, false),
            Step::Palette(5, 0x07E0),
            Step::Enable(0, false),
        ];
        run_case::<Bd, B, N>(case, &steps, &mut rng).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        cases += 1;
    }
    cases
}

/// Sweeps of 2, 3, 11 and all points.
fn small_sweeps<Bd: Board, const B: usize, const N: usize>() -> usize {
    let mut rng = Rng(0x56);
    let mut cases = 0;
    for points in [2, 3, 11, N as u16] {
        for kind in [
            (kind::LOGMAG, 0),
            (kind::PHASE, 0),
            (kind::SWR, 0),
            (kind::SMITH, 0),
        ] {
            let mut case = typed_case::<N>(B, &mut rng, kind, VARIANTS[0]);
            case.state.props.sweep_points = points;
            case.state
                .props
                .set_calibration_grid(case.state.props.sweep());
            for marker in &mut case.state.props.markers {
                marker.index = marker.index.min(points - 1);
            }
            let steps = [
                Step::Boot,
                Step::Data(rng.next() | 1),
                Step::Drag(0),
                Step::Search,
            ];
            run_case::<Bd, B, N>(case, &steps, &mut rng)
                .unwrap_or_else(|e| panic!("{points} points {kind:?}: {e}"));
            cases += 1;
        }
    }
    cases
}

/// The generator of random state `number`.
fn random_seed(number: usize) -> Rng {
    Rng(0x9e37_79b9_7f4a_7c15 ^ (number as u64 + 1))
}

fn random_states<Bd: Board, const B: usize, const N: usize>() -> usize {
    let count: usize = std::env::var("T08B_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(400);
    let mut failures = Vec::new();
    for number in 0..count {
        let mut rng = random_seed(number);
        let case = random_case::<N>(B, &mut rng);
        let steps = random_steps::<Bd>(&mut rng, case.state.props.sweep_points, 8);
        let state = describe_state(&case);
        if let Err(e) = run_case::<Bd, B, N>(case, &steps, &mut rng) {
            failures.push(format!("random case {number}: {e}\n  {state}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {count} random cases differ:\n{}",
        failures.len(),
        failures[..failures.len().min(5)].join("\n")
    );
    count
}

#[test]
fn h_every_trace_type() {
    // matrix: UI-TRACE H [effect]
    // matrix: UI-S11FMT H [effect]
    // matrix: UI-S21FMT H [effect]
    // matrix: UI-MARKERS H [effect]
    // matrix: UI-SMITH H [effect]
    let _guard = lock(H_BOARD);
    println!("{} cases", every_type::<H, H_BOARD, 101>());
}

#[test]
fn h4_every_trace_type() {
    // matrix: UI-TRACE H4 [effect]
    // matrix: UI-S11FMT H4 [effect]
    // matrix: UI-S21FMT H4 [effect]
    // matrix: UI-MARKERS H4 [effect]
    // matrix: UI-SMITH H4 [effect]
    let _guard = lock(H4_BOARD);
    println!("{} cases", every_type::<H4, H4_BOARD, 401>());
}

#[test]
fn h_random_states() {
    // matrix: UI-TRACE H [query,effect]
    // matrix: UI-S11FMT H [query,effect]
    // matrix: UI-S21FMT H [query,effect]
    // matrix: UI-MARKERS H [query,effect]
    // matrix: UI-SMITH H [query,effect]
    let _guard = lock(H_BOARD);
    println!("{} cases", random_states::<H, H_BOARD, 101>());
}

#[test]
fn h4_random_states() {
    // matrix: UI-TRACE H4 [query,effect]
    // matrix: UI-S11FMT H4 [query,effect]
    // matrix: UI-S21FMT H4 [query,effect]
    // matrix: UI-MARKERS H4 [query,effect]
    // matrix: UI-SMITH H4 [query,effect]
    let _guard = lock(H4_BOARD);
    println!("{} cases", random_states::<H4, H4_BOARD, 401>());
}

/// `vna_core::fmt` takes every call the plot makes over every trace type and the
/// random states of both boards, and prints what the C formatter prints. The two
/// exceptions are where the host build of C differs from the device: the F072
/// image prints 885499.9375 as "886k" and 2.5e31 as "25000008Y", as
/// `vna_core::fmt` does.
#[test]
fn the_landed_formatter_prints_what_c_prints() {
    LANDED.set(Some(Landed::default()));
    {
        let _guard = lock(H_BOARD);
        every_type::<H, H_BOARD, 101>();
        random_states::<H, H_BOARD, 101>();
    }
    {
        let _guard = lock(H4_BOARD);
        every_type::<H4, H4_BOARD, 401>();
        random_states::<H4, H4_BOARD, 401>();
    }
    let report = LANDED.take().unwrap();
    println!(
        "{} formatter calls, {} with a value beyond 32 bits",
        report.served, report.too_large
    );
    assert!(report.served > 1000 && report.too_large * 100 < report.served);
    let differing: Vec<String> = report.differing.into_iter().collect();
    assert_eq!(
        differing,
        [
            r#"0 2520362e3346 f49582fbf "  886k""#,
            r#"0 252e33462573 f739dc5ae s1e "25000008Y\u{1e}""#,
        ]
    );
}

/// A value beyond 32 bits is drawn as the largest that fits, with the rest of
/// its line: the port, formatting with `vna_core::fmt`, draws a Smith trace of
/// 1e19 exactly as C draws one of 4294967040.
#[test]
fn a_value_beyond_32_bits_is_drawn_saturated() {
    let _guard = lock(H_BOARD);
    let (bound, beyond) = (4_294_967_040.0f32, 1.0e19f32);
    let case = |value| {
        let lin = (kind::SMITH, 0);
        let mut case = typed_case::<101>(H_BOARD, &mut Rng(5), lin, (0, 0, 0));
        case.state.measured[0] = [[value, 0.0]; 101];
        case
    };
    let mut rig = Rig::<H, H_BOARD, 101>::new(case(bound));
    rig.case.state.measured = case(beyond).state.measured;
    LANDED_FORMATS.set(Some(0));
    rig.apply(Step::Boot);
    assert_ne!(LANDED_FORMATS.take(), Some(0), "no such value was printed");
    rig.compare().unwrap();
}

/// The oracle's formatter must be the firmware's: with float support, which
/// the F072 image shows as "-5.20dB". Without it both sides would print "f"
/// and agree on nothing.
#[test]
fn oracle_formats_floats() {
    let _guard = lock(H_BOARD);
    let args = [Arg::Float(-5.2), Arg::Str(b"dB")];
    let (text, count) = c_format(H_BOARD, b"%.2f%s", &args, Decimal::Dot);
    assert_eq!((text.as_slice(), count), (b"-5.20dB".as_slice(), 7));
}

#[test]
fn h_redraw_sequence_and_small_sweeps() {
    // matrix: UI-TRACE H [effect]
    let _guard = lock(H_BOARD);
    let cases = redraw_sequence::<H, H_BOARD, 101>() + small_sweeps::<H, H_BOARD, 101>();
    println!("{cases} cases");
}

#[test]
fn h4_redraw_sequence_and_small_sweeps() {
    // matrix: UI-TRACE H4 [effect]
    let _guard = lock(H4_BOARD);
    let cases = redraw_sequence::<H4, H4_BOARD, 401>() + small_sweeps::<H4, H4_BOARD, 401>();
    println!("{cases} cases");
}

#[test]
fn names_match() {
    // matrix: UI-TRACE H [query]
    // matrix: UI-S11FMT H [query]
    // matrix: UI-S21FMT H [query]
    // matrix: UI-SMITH H [query]
    let _guard = lock(H_BOARD);
    let c = oracle(H_BOARD);
    // SAFETY: the names are static strings.
    let text = |p: *const c_char| unsafe { CStr::from_ptr(p) }.to_bytes();
    for k in 0..kind::COUNT {
        for smith in 0..13 {
            // SAFETY: both indexes are in range.
            let expected = text(unsafe { (c.type_name)(c_int::from(k), c_int::from(smith)) });
            assert_eq!(type_name(k, smith), expected, "type {k} smith {smith}");
        }
    }
    for smith in 0..13 {
        // SAFETY: the index is in range.
        let expected = text(unsafe { (c.smith_name)(c_int::from(smith)) });
        assert_eq!(smith_format_name(smith), expected, "format {smith}");
    }
}

#[test]
fn defaults_match() {
    // matrix: UI-TRACE H,H4 [query]
    // matrix: UI-S11FMT H,H4 [query]
    // matrix: UI-S21FMT H,H4 [query]
    for board in [H_BOARD, H4_BOARD] {
        let _guard = lock(board);
        for k in 0..kind::COUNT {
            let expected = c_defaults(board, k);
            assert_eq!(vna_core::plot::defaults(k), expected, "type {k}");
        }
        // The two sides do not agree by reading one value for every type.
        assert_ne!(c_defaults(board, 0), c_defaults(board, 1));
    }
}

/// A current trace outside the live ones, which the firmware does not set,
/// neither stores nor searches the stored slot.
#[test]
fn only_a_live_trace_is_stored_or_searched() {
    let mut state = Box::new(AppState::<101>::zeroed());
    state.props.sweep_points = 101;
    state.props.active_marker = 0;
    state.props.markers[0].index = 7;
    state.props.current_trace = 4;
    let mut plot = Box::new(Plot::<H, Host<H_BOARD>, 101>::zeroed());
    plot.toggle_stored_trace(&mut state);
    assert_eq!(plot.stored_traces(), 0);
    plot.marker_search(&mut state);
    plot.marker_search_dir(&mut state, 7, 1);
    assert_eq!(state.props.markers[0].index, 7);
    // For a live trace both act.
    state.props.current_trace = 0;
    plot.toggle_stored_trace(&mut state);
    assert_eq!(plot.stored_traces(), 1);
    plot.marker_search(&mut state);
    assert_eq!(state.props.markers[0].index, 0);
}

/// A pass that the display loses in part stays requested, and the next pass
/// draws what C draws in one: after no cell, after two cells and after a fault
/// on the last cell, for a full redraw and for the cells that new data moves.
#[test]
fn a_lost_pass_is_drawn_again() {
    let _guard = lock(H_BOARD);
    let faults = [Fault::After(0), Fault::After(2), Fault::AtEnd];
    for step in [Step::Redraw(redraw::ALL), Step::Data(9)] {
        for fault in faults {
            let mut rng = Rng(5);
            let mut rig = Rig::<H, H_BOARD, 101>::new(default_case(H_BOARD, &mut rng));
            rig.apply(Step::Boot);
            rig.compare().unwrap();
            rig.env.fault = Some(fault);
            rig.apply(step);
            let arrived = std::mem::take(&mut rig.env.log).len();
            let requests = rig.case.state.redraw_requests();
            assert_ne!(
                requests & redraw::CELLS,
                0,
                "{step:?} {fault:?}: not requested"
            );
            rig.env.fault = None;
            rig.plot
                .draw_all(&mut rig.case.state, &mut rig.env, &mut NoOverlay);
            assert!(rig.env.log.len() > arrived || fault == Fault::AtEnd);
            rig.compare()
                .unwrap_or_else(|e| panic!("{step:?} {fault:?}: {e}"));
        }
    }
}

/// The comparison must see one flipped bit of one pixel, and a state that
/// differs by a small trace offset.
#[test]
fn negative_controls() {
    let _guard = lock(H_BOARD);
    let mut rng = Rng(7);
    let mut rig = Rig::<H, H_BOARD, 101>::new(default_case(H_BOARD, &mut rng));
    rig.env.corrupt = Some(17);
    rig.apply(Step::Boot);
    let difference = rig.compare().expect_err("a flipped pixel was not seen");
    assert!(difference.contains("1 pixels differ"), "{difference}");

    let mut rig = Rig::<H, H_BOARD, 101>::new(default_case(H_BOARD, &mut rng));
    // Only the port's state changes: the trace moves by a tenth of a division.
    rig.case.state.props.traces[0].reference_position += 0.1;
    rig.apply(Step::Boot);
    rig.compare().expect_err("a moved trace was not seen");
}

// ------------------------------------------- Values for the F072 image --

thread_local! {
    /// The math library calls of the value being computed: which, the
    /// arguments and the result.
    static CALLS: std::cell::RefCell<Vec<(u8, u32, u32, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The H math, recording each call.
struct Recording;

impl Recording {
    fn record(which: u8, a: f32, b: f32, result: f32) -> f32 {
        CALLS.with(|calls| {
            calls
                .borrow_mut()
                .push((which, a.to_bits(), b.to_bits(), result.to_bits()))
        });
        result
    }
}

impl Math for Recording {
    fn sqrtf(x: f32) -> f32 {
        Self::record(0, x, 0.0, Host::<H_BOARD>::sqrtf(x))
    }
    fn log10f_x_10(x: f32) -> f32 {
        Self::record(1, x, 0.0, Host::<H_BOARD>::log10f_x_10(x))
    }
    fn atan2f_deg(y: f32, x: f32) -> f32 {
        Self::record(2, y, x, Host::<H_BOARD>::atan2f_deg(y, x))
    }
    fn f32_to_i32(x: f32) -> i32 {
        Host::<H_BOARD>::f32_to_i32(x)
    }
}

/// Writes inputs, the port's values and its math calls to `$T08B_VALUES`, for
/// tests/t08b_probe/f072_values.py to compare with the F072 image.
#[test]
#[ignore = "input for tests/t08b_probe/f072_values.py"]
fn dump_values() {
    let _guard = lock(H_BOARD);
    let path = std::env::var("T08B_VALUES").expect("set T08B_VALUES to the output file");
    let mut out = String::new();
    let mut rng = Rng(0x0f07_2000);
    for k in (0..kind::COUNT).filter(|&k| k != kind::SMITH && k != kind::POLAR) {
        for _ in 0..1500 {
            let mut state = Box::new(AppState::<101>::zeroed());
            let points = 2 + rng.below(100) as u16;
            let start = rng.pick(&FREQUENCIES[..8]);
            let stop = start + rng.pick(&[0, 1, 1000, 2_000_000, 900_000_000]);
            state.set_frequencies(start, stop, points);
            (state.props.sweep_start, state.props.sweep_stop) = (start, stop);
            state.props.sweep_points = points;
            state.props.port_impedance = rng.pick(&[1.0, 25.0, 49.9, 50.0, 75.0, 300.0]);
            let style = rng.pick(&[0, 1, 1, 2]);
            state.measured = data(&mut rng, style);
            let channel = rng.below(2) as u8;
            let anywhere = rng.below(u32::from(points));
            let i = rng.pick(&[0, 1, u32::from(points) - 1, anywhere]) as usize;
            CALLS.with(|calls| calls.borrow_mut().clear());
            let result = value::<Recording, 101>(k, &state, channel, i);
            let samples = &state.measured[usize::from(channel)];
            out += &format!(
                "{k} {channel} {i} {start} {stop} {points} {}",
                state.props.port_impedance.to_bits()
            );
            for j in [i.wrapping_sub(1), i, i + 1] {
                let [re, im] = samples.get(j).copied().unwrap_or_default();
                out += &format!(" {} {}", re.to_bits(), im.to_bits());
            }
            out += &format!(" {}", result.to_bits());
            CALLS.with(|calls| {
                for (which, a, b, r) in calls.borrow().iter() {
                    out += &format!(" {which}:{a}:{b}:{r}");
                }
            });
            out.push('\n');
        }
    }
    std::fs::write(&path, out).unwrap();
}

/// Replaces the samples that would give a NaN. A host build and the ARM
/// soft-float library give NaNs of opposite sign for the same operation, and
/// the sign decides where the point is drawn (float to integer conversion
/// saturates a NaN by its sign, and the software square root and logarithm
/// return finite values that depend on it), so the comparison with the image
/// cannot cover NaN. Returns whether data changed.
fn without_nan<const N: usize>(case: &mut Case<N>, rng: &mut Rng) -> bool {
    let sweep = case.state.props.sweep();
    case.state
        .set_frequencies(sweep.start, sweep.stop, sweep.points);
    let clean = data::<N>(rng, 0);
    let traces: Vec<(u8, u8)> = case
        .state
        .props
        .traces
        .iter()
        .filter(|t| t.enabled != 0)
        .map(|t| (t.kind, t.channel))
        .collect();
    let mut changed = false;
    loop {
        let mut again = false;
        for &(k, channel) in &traces {
            let c = usize::from(channel);
            for i in 0..N {
                // Round grids place the sample itself and read it in many ways.
                let nan = if k == kind::SMITH || k == kind::POLAR {
                    let [re, im] = case.state.measured[c][i];
                    !(re.abs() < 100.0 && im.abs() < 100.0 && re.abs() != 1.0 && im != 0.0)
                } else {
                    CALLS.with(|calls| calls.borrow_mut().clear());
                    let result = value::<Recording, N>(k, &case.state, channel, i);
                    let nan = |bits| f32::from_bits(bits).is_nan();
                    result.is_nan()
                        || CALLS.with(|calls| {
                            calls.borrow().iter().any(|&(_, a, b, _)| nan(a) || nan(b))
                        })
                };
                if !nan {
                    continue;
                }
                // Group delay reads the neighbors too.
                let near = i.saturating_sub(1)..(i + 2).min(N);
                for (sample, &good) in case.state.measured[c][near.clone()]
                    .iter_mut()
                    .zip(&clean[c][near])
                {
                    if *sample != good {
                        *sample = good;
                        (again, changed) = (true, true);
                    }
                }
            }
        }
        if !again {
            return changed;
        }
    }
}

/// Writes states and the port's first frame of each to `$T08B_FRAMES`, and the
/// formatter calls to `$T08B_FRAMES.calls`, for tests/t08b_probe/f072_frames.py
/// to compare with the F072 image. `$T08B_FORMATS` gives the image's formatter
/// results to draw with.
#[test]
#[ignore = "input for tests/t08b_probe/f072_frames.py"]
fn dump_frames() {
    let _guard = lock(H_BOARD);
    ARM_CONVERSIONS.set(true);
    let path = std::env::var("T08B_FRAMES").expect("set T08B_FRAMES to the output file");
    if let Ok(formats) = std::env::var("T08B_FORMATS") {
        let table = std::fs::read_to_string(formats).unwrap();
        let formats: Formats = table
            .lines()
            .map(|line| {
                let (key, result) = line.split_once('\t').unwrap();
                let (count, bytes) = result.split_once(' ').unwrap();
                let bytes = (0..bytes.len() / 2)
                    .map(|i| u8::from_str_radix(&bytes[2 * i..2 * i + 2], 16).unwrap())
                    .collect();
                (key.to_string(), (bytes, count.parse().unwrap()))
            })
            .collect();
        eprintln!("{} image formatter results loaded", formats.len());
        IMAGE_FORMATS.set(formats);
        // The image is then the reference of `vna_core::fmt` as well.
        LANDED.set(Some(Landed::default()));
    }
    FORMAT_CALLS.set(Some(Default::default()));
    let mut rng = Rng(0x5eed);
    let mut cases = Vec::new();
    for kind in types() {
        for variant in VARIANTS {
            cases.push(typed_case::<101>(H_BOARD, &mut rng, kind, variant));
        }
    }
    cases.extend((0..600).map(|number| random_case::<101>(H_BOARD, &mut random_seed(number))));
    let mut out = Vec::new();
    let (mut changed, total) = (0, cases.len());
    for mut case in cases {
        changed += usize::from(without_nan(&mut case, &mut rng));
        let mut rig = Rig::<H, H_BOARD, 101>::new(case);
        rig.apply(Step::Boot);
        // SAFETY: clears the C log, which this test does not use.
        unsafe { (oracle(H_BOARD).log_clear)() };
        let case = &mut rig.case;
        out.extend((u16::from(case.smooth)).to_le_bytes());
        out.extend(case.slot.to_le_bytes());
        out.extend(case.battery.to_le_bytes());
        out.extend(case.state.config.encode());
        out.extend(case.state.props.encode());
        for value in case.state.measured.iter().flatten().flatten() {
            out.extend(value.to_le_bytes());
        }
        out.extend((rig.env.log.len() as u32).to_le_bytes());
        out.extend(rig.env.log.iter().flat_map(|w| w.to_le_bytes()));
    }
    eprintln!("{changed} of {total} states had samples replaced to avoid NaN");
    std::fs::write(&path, out).unwrap();
    let calls: Vec<String> = FORMAT_CALLS.take().unwrap().into_iter().collect();
    std::fs::write(format!("{path}.calls"), calls.join("\n")).unwrap();
    if let Some(report) = LANDED.take() {
        eprintln!(
            "landed formatter against the image: {} calls, {} beyond 32 bits, {} differ",
            report.served,
            report.too_large,
            report.differing.len()
        );
        assert!(report.differing.is_empty(), "{:#?}", report.differing);
    }
}
