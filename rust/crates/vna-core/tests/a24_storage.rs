//! Storage layout A24 (src/storage/a24.rs): the format and losses of power.
//!
//! Where the expected values come from:
//! - The flash content after complete operations is that of tests/a24_model.py,
//!   a model in Python written from the description of the format.
//! - After a cut, the test knows what was saved before and what the cut
//!   operation was saving. A slot may hold only one of those records or be
//!   empty, and only the slot of the cut save may change at all. The
//!   configuration may hold only the record from before or the one being
//!   saved. A cut clear removes all or nothing.
//!
//! The flash of the test follows the F072 reference manual in two points that
//! the layout relies on: a halfword is programmed only when it is erased, but
//! for a zero over a zero; and what a cut leaves in the halfword or page that
//! was in work is not firm. Such cells are read again at each restart, with
//! none, some or all of their bits programmed, until the page is erased
//! completely or the halfword is programmed completely.
//!
//! A run without settings cuts each operation at each flash event, but inside
//! a program call of more than 64 halfwords (the coefficients) only at the
//! first and last two and at one in 61. `A24_CUTS=all` cuts at every event;
//! that run is for an optimized build:
//!
//! ```text
//! A24_CUTS=all CARGO_PROFILE_DEV_OPT_LEVEL=2 cargo test -p vna-core --test a24_storage
//! ```

use std::io::Write as _;
use std::process::{Command, Stdio};

use vna_core::storage::{Error, Flash, ImageError, a24};

const PAGE: usize = 2048;
const SLOTS: usize = a24::SLOTS as usize;
const START: u32 = a24::START;
const REGION: usize = (a24::END - a24::START) as usize;
const PAGES: usize = REGION / PAGE;
const RECORD: usize = a24::RECORD;
const CONFIG: usize = a24::CONFIG;
/// The C record: 208 B before the coefficients, then 4,040 B of them.
const PREFIX: usize = 208;
const COEFFICIENTS: usize = 4040;
const PROPERTIES_MAGIC: u32 = 0x434f_4e54;
const CONFIG_MAGIC: u32 = 0x434f_4e56;
/// No operation of the layout needs this many flash events. More fails the test.
const EVENT_LIMIT: u64 = 20_000;
/// More reads of the flash than this in one operation fail the test.
const VIEW_LIMIT: u64 = 100_000;

#[derive(Clone)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

/// How the cells that a cut left unfinished read after the next restart.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Decay {
    /// All their bits read as programmed.
    Programmed,
    /// All their bits read as erased.
    Erased,
    /// Each bit reads one way or the other.
    Mixed,
}

/// Why the flash did not do an erase or a program.
#[derive(Debug, PartialEq)]
enum Stopped {
    PowerOff,
    /// The page did not erase completely.
    Worn,
}
use Stopped::PowerOff;

/// A fault of the flash model, to show that the test sees its effect.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    /// A completed second program of a commit word does not make it firm, as
    /// if the firmware did not program it again.
    CommitNotFirm,
    /// This page of the region does not erase: one bit stays programmed.
    Worn(usize),
    /// The halfword that this flash event of the operation programs keeps
    /// one of its bits erased.
    Stuck(u64),
}

/// What the flash port does with a halfword whose cell already reads the
/// value that the call programs.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Equal {
    /// It programs the halfword: one flash event.
    Written,
    /// It leaves the halfword out: no flash event, and a cell that is not
    /// firm stays so. This is `vna_flash_program` of the board at wt/rp-t13
    /// a0295fa (rust/backend/board_glue.c:255, `if (dst[i] == data[i])
    /// continue;`), found by review R24c.
    Skipped,
    /// It leaves the halfword out, but 0x0000 is always programmed: the
    /// guarantee that rule 2 of a24.rs needs from the port.
    SkippedButZero,
}

#[derive(Clone)]
struct Cells {
    data: Vec<u8>,
    /// The flash events (a page erase, a halfword) that still complete.
    budget: u64,
    off: bool,
    events: u64,
    rng: Rng,
    /// Halfwords whose program was cut: offset and the value with all bits
    /// programmed. The zero bits of the value are not firm.
    torn: Vec<(usize, u16)>,
    /// Pages whose erase was cut, with the content before the erase. The zero
    /// bits of that content are not firm.
    half_erased: Vec<Option<Vec<u8>>>,
    fault: Fault,
    equal: Equal,
    /// The fault `Stuck` changed a halfword.
    fired: bool,
    /// The reads since the start of the operation.
    views: std::cell::Cell<u64>,
    /// The first event and the length of each program call of the operation.
    calls: Vec<(u64, u64)>,
}

impl Cells {
    fn new(data: Vec<u8>, seed: u64) -> Self {
        assert_eq!(data.len(), REGION);
        Self {
            data,
            budget: u64::MAX,
            off: false,
            events: 0,
            rng: Rng(seed | 1),
            torn: Vec::new(),
            half_erased: vec![None; PAGES],
            fault: Fault::None,
            equal: Equal::Written,
            fired: false,
            views: std::cell::Cell::new(0),
            calls: Vec::new(),
        }
    }

    fn erased(seed: u64) -> Self {
        Self::new(vec![0xff; REGION], seed)
    }

    fn offset(&self, address: u32, length: usize) -> usize {
        let offset = address.wrapping_sub(START) as usize;
        assert!(
            address >= START && offset + length <= REGION,
            "access outside the region: {address:#010x}, {length} B"
        );
        offset
    }

    fn event(&mut self) -> bool {
        self.events += 1;
        assert!(
            self.events <= EVENT_LIMIT,
            "an operation used more than {EVENT_LIMIT} flash events"
        );
        if self.budget == 0 {
            self.off = true;
            return false;
        }
        self.budget -= 1;
        true
    }

    fn halfword(&self, offset: usize) -> u16 {
        u16::from_le_bytes([self.data[offset], self.data[offset + 1]])
    }

    fn set_halfword(&mut self, offset: usize, value: u16) {
        self.data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    /// The bits of `mask` that read as erased now.
    fn fade(&mut self, mask: u64, decay: Decay) -> u64 {
        match decay {
            Decay::Programmed => 0,
            Decay::Erased => mask,
            Decay::Mixed => {
                // Few, half or most of the bits.
                let (a, b) = (self.rng.next(), self.rng.next());
                mask & match self.rng.below(3) {
                    0 => a & b,
                    1 => a,
                    _ => a | b,
                }
            }
        }
    }

    fn read_unfinished(&mut self, decay: Decay) {
        for index in 0..self.torn.len() {
            let (offset, value) = self.torn[index];
            let erased = self.fade(u64::from(!value), decay) as u16;
            self.set_halfword(offset, value | erased);
        }
        for page in 0..PAGES {
            let Some(before) = self.half_erased[page].clone() else {
                continue;
            };
            for (index, byte) in before.iter().enumerate() {
                let erased = self.fade(u64::from(!byte), decay) as u8;
                self.data[page * PAGE + index] = byte | erased;
            }
        }
    }

    /// Power returns. The cells that a cut left unfinished are read again.
    fn restart(&mut self, decay: Decay) {
        self.off = false;
        self.budget = u64::MAX;
        self.events = 0;
        self.views.set(0);
        self.read_unfinished(decay);
    }

    fn unfinished(&self, offset: usize, length: usize) -> bool {
        (offset / PAGE..(offset + length).div_ceil(PAGE))
            .any(|page| self.half_erased[page].is_some())
            || self
                .torn
                .iter()
                .any(|&(at, _)| at >= offset && at < offset + length)
    }
}

impl Flash for Cells {
    type Error = Stopped;

    fn view(&self, address: u32, length: usize) -> Result<&[u8], Stopped> {
        self.views.set(self.views.get() + 1);
        assert!(
            self.views.get() <= VIEW_LIMIT,
            "an operation read the flash more than {VIEW_LIMIT} times"
        );
        let offset = self.offset(address, length);
        Ok(&self.data[offset..offset + length])
    }

    fn erase_page(&mut self, address: u32) -> Result<(), Stopped> {
        let offset = self.offset(address, PAGE);
        assert!(offset.is_multiple_of(PAGE), "erase at {address:#010x}");
        if self.off {
            return Err(PowerOff);
        }
        let page = offset / PAGE;
        if !self.event() {
            // The content with all bits programmed is that before the first
            // cut erase, with the torn halfwords at their full value.
            let torn: Vec<_> = self
                .torn
                .iter()
                .copied()
                .filter(|&(at, _)| at / PAGE == page)
                .collect();
            for (at, value) in torn {
                self.set_halfword(at, value);
            }
            self.torn.retain(|&(at, _)| at / PAGE != page);
            if self.half_erased[page].is_none() {
                self.half_erased[page] = Some(self.data[offset..offset + PAGE].to_vec());
            }
            self.read_unfinished(Decay::Mixed);
            return Err(PowerOff);
        }
        self.data[offset..offset + PAGE].fill(0xff);
        self.half_erased[page] = None;
        self.torn.retain(|&(at, _)| at / PAGE != page);
        if self.fault == Fault::Worn(page) {
            self.data[offset + 100] = 0xf7;
            return Err(Stopped::Worn);
        }
        Ok(())
    }

    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), Stopped> {
        let offset = self.offset(address, 2 * halfwords.len());
        assert!(offset.is_multiple_of(2), "program at {address:#010x}");
        if self.off {
            return Err(PowerOff);
        }
        // The halfwords that the port leaves out are no flash events.
        let equal = self.equal;
        let left_out = |old: u16, new: u16| match equal {
            Equal::Written => false,
            Equal::Skipped => old == new,
            Equal::SkippedButZero => old == new && new != 0,
        };
        let programmed = halfwords
            .iter()
            .enumerate()
            .filter(|&(index, &new)| !left_out(self.halfword(offset + 2 * index), new))
            .count();
        self.calls.push((self.events, programmed as u64));
        for (index, &new) in halfwords.iter().enumerate() {
            let at = offset + 2 * index;
            assert!(
                self.half_erased[at / PAGE].is_none(),
                "program in a page whose erase was cut, at {at:#x}"
            );
            let old = self.halfword(at);
            assert!(
                old == 0xffff || (old == 0 && new == 0),
                "program of {new:#06x} over {old:#06x} at {at:#x}"
            );
            assert!(
                (old == 0 && new == 0) || !self.torn.iter().any(|&(torn, _)| torn == at),
                "program in a halfword whose program was cut, at {at:#x}"
            );
            if left_out(old, new) {
                continue;
            }
            if !self.event() {
                if old == 0xffff && new != 0xffff {
                    self.torn.push((at, new));
                    let erased = self.fade(u64::from(!new), Decay::Mixed) as u16;
                    self.set_halfword(at, new | erased);
                }
                // A zero over a zero: a torn word stays torn, a firm word firm.
                return Err(PowerOff);
            }
            let mut value = new;
            if self.fault == Fault::Stuck(self.events - 1) && old == 0xffff && new != 0xffff {
                // The lowest bit that the program clears stays erased.
                value |= 1 << new.trailing_ones();
                self.fired = true;
            }
            self.set_halfword(at, value);
            if self.fault != Fault::CommitNotFirm || old == 0xffff {
                self.torn.retain(|&(torn, _)| torn != at);
            }
        }
        Ok(())
    }
}

fn c_checksum(bytes: &[u8]) -> u32 {
    bytes.chunks_exact(4).fold(0u32, |sum, word| {
        sum.rotate_left(1)
            .wrapping_add(u32::from_le_bytes(word.try_into().unwrap()))
    })
}

fn seal(mut bytes: Vec<u8>, magic: u32) -> Vec<u8> {
    let end = bytes.len() - 4;
    bytes[..4].copy_from_slice(&magic.to_le_bytes());
    let sum = c_checksum(&bytes[..end]);
    bytes[end..].copy_from_slice(&sum.to_le_bytes());
    bytes
}

fn halfwords(bytes: &[u8]) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}

/// A sealed C record with random content and with a sweep point count and a
/// calibration point count in range.
fn record(rng: &mut Rng) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..RECORD).map(|_| rng.next() as u8).collect();
    // Some erased words, which the metadata copy does not program.
    for word in 0..6 {
        let at = 40 + 4 * (rng.below(40) as usize + word);
        bytes[at..at + 4].fill(0xff);
    }
    let points = 21 + rng.below(81) as u16;
    bytes[26..28].copy_from_slice(&points.to_le_bytes());
    // From the random byte that is there: the sequence of the generator, and
    // with it the content of all other bytes, is as before this count was
    // checked.
    let calibration = 2 + u16::from(bytes[34]) % 100;
    bytes[34..36].copy_from_slice(&calibration.to_le_bytes());
    seal(bytes, PROPERTIES_MAGIC)
}

fn config(rng: &mut Rng) -> Vec<u8> {
    seal(
        (0..CONFIG).map(|_| rng.next() as u8).collect(),
        CONFIG_MAGIC,
    )
}

#[derive(Clone, Debug)]
enum Op {
    Slot(usize, Vec<u8>),
    Config(Vec<u8>),
    Clear,
}

impl Op {
    fn name(&self) -> String {
        match self {
            Op::Slot(slot, _) => format!("save slot {slot}"),
            Op::Config(_) => "save config".into(),
            Op::Clear => "clear".into(),
        }
    }
}

fn run(flash: &mut Cells, op: &Op) -> Result<(), Error<Stopped>> {
    flash.events = 0;
    flash.views.set(0);
    flash.calls.clear();
    match op {
        Op::Slot(slot, record) => a24::save_slot(flash, *slot as u16, &halfwords(record)),
        Op::Config(config) => a24::save_config(flash, &halfwords(config)),
        Op::Clear => a24::clear(flash),
    }
}

/// What the firmware reads from the flash.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    slots: [Option<Vec<u8>>; SLOTS],
    config: Option<Vec<u8>>,
}

impl Seen {
    fn nothing(&self) -> bool {
        self.config.is_none() && self.slots.iter().all(Option::is_none)
    }
}

/// Recall each slot and the configuration.
fn observe(flash: &Cells) -> Seen {
    read(flash, false)
}

/// As `observe`, and the slot labels must agree with the recalls.
fn observe_with_labels(flash: &Cells) -> Seen {
    read(flash, true)
}

fn read(flash: &Cells, labels: bool) -> Seen {
    let slots = std::array::from_fn(|slot| {
        let mut record = vec![0xa5; RECORD];
        let label = labels.then(|| a24::slot_label(flash, slot as u16));
        match a24::recall_slot(flash, slot as u16, &mut record) {
            Ok(()) => {
                let word = |at: usize| u32::from_le_bytes(record[at..at + 4].try_into().unwrap());
                if let Some(label) = label {
                    assert_eq!(label, Some([word(4), word(8)]), "label of slot {slot}");
                }
                assert_eq!(word(0), PROPERTIES_MAGIC);
                assert_eq!(c_checksum(&record[..RECORD - 4]), word(RECORD - 4));
                Some(record)
            }
            Err(error) => {
                assert!(
                    label.is_none_or(|label| label.is_none()),
                    "slot {slot} has a label but {error:?}"
                );
                assert!(
                    record.iter().all(|&byte| byte == 0xa5),
                    "a failed recall of slot {slot} changed the record"
                );
                None
            }
        }
    });
    let mut record = vec![0x5a; CONFIG];
    let config = match a24::recall_config(flash, &mut record) {
        Ok(()) => Some(record),
        Err(_) => {
            assert!(record.iter().all(|&byte| byte == 0x5a));
            None
        }
    };
    Seen { slots, config }
}

/// What each slot and the configuration may hold.
#[derive(Clone)]
struct Truth {
    slots: [Vec<Option<Vec<u8>>>; SLOTS],
    config: Vec<Option<Vec<u8>>>,
    /// A clear was cut: all may be gone, but only all together.
    cleared: bool,
}

fn allow<T: PartialEq>(set: &mut Vec<T>, value: T) {
    if !set.contains(&value) {
        set.push(value);
    }
}

impl Truth {
    fn exact(seen: &Seen) -> Self {
        Self {
            slots: std::array::from_fn(|slot| vec![seen.slots[slot].clone()]),
            config: vec![seen.config.clone()],
            cleared: false,
        }
    }

    /// The operation was cut: it may have had its effect or not, and the slot
    /// of a save may be empty.
    fn cut(&mut self, op: &Op) {
        match op {
            Op::Slot(slot, record) => {
                allow(&mut self.slots[*slot], None);
                allow(&mut self.slots[*slot], Some(record.clone()));
            }
            Op::Config(config) => allow(&mut self.config, Some(config.clone())),
            Op::Clear => self.cleared = true,
        }
    }

    fn judge(&self, seen: &Seen) -> Result<(), String> {
        if self.cleared && seen.nothing() {
            return Ok(());
        }
        for (slot, allowed) in self.slots.iter().enumerate() {
            if !allowed.contains(&seen.slots[slot]) {
                return Err(match seen.slots[slot] {
                    None => format!("slot {slot} is lost"),
                    Some(_) => format!("slot {slot} holds a record that it may not hold"),
                });
            }
        }
        if !self.config.contains(&seen.config) {
            return Err(match seen.config {
                None => "the configuration is lost".into(),
                Some(_) => "the configuration holds a record that it may not hold".into(),
            });
        }
        Ok(())
    }

    /// The operation ran to its end: its effect must be there. What has no
    /// unfinished cells is firm from here on.
    fn done(&mut self, op: &Op, seen: &Seen, flash: &Cells) -> Result<(), String> {
        let mut expected = self.clone();
        match op {
            Op::Slot(slot, record) => expected.slots[*slot] = vec![Some(record.clone())],
            Op::Config(config) => expected.config = vec![Some(config.clone())],
            Op::Clear => {
                if !seen.nothing() {
                    return Err("records are left after a complete clear".into());
                }
            }
        }
        if !matches!(op, Op::Clear) {
            // An earlier cut clear may have removed all the rest.
            let mut rest = seen.clone();
            match op {
                Op::Slot(slot, _) => rest.slots[*slot] = None,
                Op::Config(_) => rest.config = None,
                Op::Clear => {}
            }
            if !(self.cleared && rest.nothing()) {
                expected.cleared = false;
                expected.judge(seen)?;
            }
        }
        for slot in 0..SLOTS {
            let block = slot * 2 * PAGE;
            if flash.unfinished(block, 2 * PAGE) {
                allow(&mut self.slots[slot], seen.slots[slot].clone());
            } else {
                self.slots[slot] = vec![seen.slots[slot].clone()];
            }
        }
        self.config = vec![seen.config.clone()];
        self.cleared = false;
        Ok(())
    }
}

/// Five saved slots and a configuration, written by complete operations, so
/// that both metadata pages are in use.
fn seeded(rng: &mut Rng, start: Cells) -> (Cells, Truth) {
    let mut flash = start;
    // Each slot once, not in the order of the addresses.
    for slot in (0..SLOTS).map(|index| (3 + 3 * index) % SLOTS) {
        run(&mut flash, &Op::Slot(slot, record(rng))).unwrap();
    }
    run(&mut flash, &Op::Config(config(rng))).unwrap();
    let seen = observe(&flash);
    assert!(seen.config.is_some() && seen.slots.iter().all(Option::is_some));
    let truth = Truth::exact(&seen);
    (flash, truth)
}

fn events(flash: &Cells, op: &Op) -> u64 {
    cut_points(flash, op, true).len() as u64
}

fn every_event() -> bool {
    std::env::var_os("A24_CUTS").is_some_and(|value| value == "all")
}

/// The flash events of an operation at which the test cuts: all of them, or
/// with `all` false the thinner set that the head of this file describes.
fn cut_points(flash: &Cells, op: &Op, all: bool) -> Vec<u64> {
    let mut flash = flash.clone();
    run(&mut flash, op).unwrap();
    let skipped = |event: u64| {
        flash.calls.iter().any(|&(first, length)| {
            let index = event.wrapping_sub(first);
            length > 64 && event >= first && index >= 2 && index < length - 2 && index % 61 != 0
        })
    };
    (0..flash.events)
        .filter(|&event| all || !skipped(event))
        .collect()
}

/// The region as the C firmware leaves it: the end of the 32 KiB with the
/// five C records from 0x08018000 + n * 0x1800 and the C configuration page
/// at 0x0801F800.
fn c_content(rng: &mut Rng) -> Vec<u8> {
    c_area(rng).split_off(0x8000 - REGION)
}

/// The 32 KiB that the C firmware keeps its records in, from 0x08018000.
fn c_area(rng: &mut Rng) -> Vec<u8> {
    let mut area = vec![0xff; 0x8000];
    for slot in 0..5 {
        let at = slot * 0x1800;
        area[at..at + RECORD].copy_from_slice(&record(rng));
    }
    area[0x7800..0x7800 + CONFIG].copy_from_slice(&config(rng));
    area
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn model_line(op: &Op) -> String {
    match op {
        Op::Slot(slot, record) => format!("slot {slot} {}\n", hex(record)),
        Op::Config(config) => format!("config {}\n", hex(config)),
        Op::Clear => "clear\n".to_string(),
    }
}

fn unhex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// The content of the region after each operation, from the Python model.
fn model(start: &[u8], ops: &[Op]) -> Vec<String> {
    let lines: String = ops.iter().map(model_line).collect();
    model_run(format!("start {}\n{lines}", hex(start)), ops.len())
}

/// Run the Python model on its input lines; it prints `count` images.
fn model_run(input: String, count: usize) -> Vec<String> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/a24_model.py");
    let mut child = Command::new("python3")
        .args(["-I", script, &SLOTS.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3 runs the model");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "the model failed");
    let lines: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), count);
    lines
}

fn first_difference(left: &str, right: &str) -> String {
    let at = left
        .bytes()
        .zip(right.bytes())
        .position(|(a, b)| a != b)
        .unwrap_or(left.len().min(right.len()))
        / 2;
    format!("first different byte at {:#010x}", START as usize + at)
}

fn script(rng: &mut Rng, length: usize) -> Vec<Op> {
    (0..length)
        .map(|step| match rng.below(10) {
            // One clear in the middle, so that the saves after it start
            // from erased pages again.
            _ if step == length / 2 => Op::Clear,
            0..=6 => Op::Slot(rng.below(SLOTS as u64) as usize, record(rng)),
            _ => Op::Config(config(rng)),
        })
        .collect()
}

#[test]
fn complete_operations_give_the_image_of_the_model() {
    let mut rng = Rng(0xa24_0001);
    for (name, start) in [
        ("erased", vec![0xff; REGION]),
        ("C content", c_content(&mut rng)),
    ] {
        let ops = script(&mut rng, 26);
        let expected = model(&start, &ops);
        let mut flash = Cells::new(start, 1);
        let mut saved = Seen {
            slots: Default::default(),
            config: None,
        };
        assert_eq!(
            observe_with_labels(&flash),
            saved,
            "{name}: records before any save"
        );
        for (step, (op, image)) in ops.iter().zip(&expected).enumerate() {
            run(&mut flash, op).unwrap_or_else(|error| panic!("{name} step {step}: {error:?}"));
            let written = hex(&flash.data);
            assert!(
                written == *image,
                "{name} step {step} {}: {}",
                op.name(),
                first_difference(&written, image)
            );
            match op {
                Op::Slot(slot, record) => saved.slots[*slot] = Some(record.clone()),
                Op::Config(config) => saved.config = Some(config.clone()),
                Op::Clear => {
                    saved = Seen {
                        slots: Default::default(),
                        config: None,
                    };
                    // All is erased but the page that says so.
                    let left = flash.data.iter().filter(|&&byte| byte != 0xff).count();
                    assert!(left <= 18, "{left} bytes are not erased after a clear");
                    assert!(
                        flash.data[..SLOTS * 2 * PAGE]
                            .iter()
                            .all(|&byte| byte == 0xff)
                    );
                }
            }
            assert_eq!(observe_with_labels(&flash), saved, "{name} step {step}");
        }
    }
}

/// Cut `op` at each of its flash events, restart with each of `decays`, and
/// check what is readable. With one of the decays, in turn, run the operation
/// again to its end: the repeat must succeed after a cut at any event.
fn cut_everywhere(name: &str, flash: &Cells, truth: &Truth, op: &Op, decays: &[Decay]) -> u64 {
    let total = events(flash, op);
    let mut cuts = 0;
    for budget in cut_points(flash, op, every_event()) {
        let mut cut = flash.clone();
        cut.budget = budget;
        cut.rng = Rng(0x9e37_79b9_7f4a_7c15 ^ budget << 8 | 1);
        assert!(
            run(&mut cut, op).is_err(),
            "{name}: no cut at event {budget}"
        );
        let mut widened = truth.clone();
        widened.cut(op);
        for (index, &decay) in decays.iter().enumerate() {
            let mut flash = cut.clone();
            flash.restart(decay);
            let seen = observe(&flash);
            widened.judge(&seen).unwrap_or_else(|error| {
                panic!("{name}: cut at event {budget} of {total}, {decay:?}: {error}")
            });
            cuts += 1;
            if index as u64 != budget % decays.len() as u64 {
                continue;
            }
            run(&mut flash, op).unwrap_or_else(|error| {
                panic!("{name}: the repeat after a cut at event {budget} failed: {error:?}")
            });
            let mut after = widened.clone();
            after
                .done(op, &observe(&flash), &flash)
                .unwrap_or_else(|error| {
                    panic!("{name}: after the repeat of a cut at event {budget}: {error}")
                });
        }
    }
    cuts
}

const DECAYS: [Decay; 3] = [Decay::Programmed, Decay::Erased, Decay::Mixed];

fn depth() -> &'static str {
    if every_event() {
        ", a cut at every flash event"
    } else {
        ", the coefficient run thinned (A24_CUTS=all cuts at every event)"
    }
}

/// The start of the single-cut tests and the operation that each one cuts.
fn single_cuts(name: &str, op: impl Fn(&mut Rng) -> Op, decays: &[Decay]) {
    let mut rng = Rng(0xa24_0002);
    let (flash, truth) = seeded(&mut rng, Cells::erased(2));
    let cuts = cut_everywhere(name, &flash, &truth, &op(&mut rng), decays);
    println!("{name}: {cuts} restarts checked{}", depth());
}

#[test]
fn a_cut_at_each_flash_event_of_a_slot_save_keeps_the_other_records() {
    single_cuts("save slot 2", |rng| Op::Slot(2, record(rng)), &DECAYS);
}

#[test]
fn a_cut_in_a_save_of_the_first_or_last_slot_keeps_the_other_records() {
    // The slots next to the firmware and next to the metadata pages.
    single_cuts(
        "save slot 0",
        |rng| Op::Slot(0, record(rng)),
        &[Decay::Mixed],
    );
    single_cuts(
        "save slot 4",
        |rng| Op::Slot(SLOTS - 1, record(rng)),
        &[Decay::Mixed],
    );
}

#[test]
fn a_cut_at_each_flash_event_of_a_config_save_keeps_the_records() {
    single_cuts("save config", |rng| Op::Config(config(rng)), &DECAYS);
}

#[test]
fn a_cut_at_each_flash_event_of_a_clear_removes_all_or_nothing() {
    single_cuts("clear", |_| Op::Clear, &DECAYS);
}

#[test]
fn a_cut_at_each_flash_event_of_the_first_saves_keeps_the_records() {
    // No metadata page is valid at the start: erased flash and C content.
    let mut rng = Rng(0xa24_0003);
    let mut cuts = 0;
    for start in [vec![0xff; REGION], c_content(&mut rng)] {
        let mut flash = Cells::new(start, 3);
        let mut truth = Truth::exact(&observe(&flash));
        assert!(observe(&flash).nothing());
        for op in [
            Op::Config(config(&mut rng)),
            Op::Slot(1, record(&mut rng)),
            Op::Slot(SLOTS - 1, record(&mut rng)),
        ] {
            cuts += cut_everywhere("first saves", &flash, &truth, &op, &DECAYS);
            run(&mut flash, &op).unwrap();
            truth.done(&op, &observe(&flash), &flash).unwrap();
        }
    }
    println!("first saves: {cuts} restarts checked{}", depth());
}

/// The case of review R24: the cut is inside the commit word of a new
/// metadata page. The page reads as committed at the next start and the word
/// fades later. The next operation must not depend on that word.
fn fading_commit_word(fault: Fault, equal: Equal) -> Result<u64, String> {
    let mut rng = Rng(0xa24_0004);
    let mut start = Cells::erased(4);
    start.equal = equal;
    let (flash, truth) = seeded(&mut rng, start);
    let mut cuts = 0;
    for first in [Op::Slot(1, record(&mut rng)), Op::Config(config(&mut rng))] {
        let mut torn = flash.clone();
        torn.fault = fault;
        torn.budget = events(&flash, &first) - 1;
        assert!(run(&mut torn, &first).is_err());
        let mut truth = truth.clone();
        truth.cut(&first);
        // The new page is current now, by a commit word that is not firm.
        torn.restart(Decay::Programmed);
        let seen = observe(&torn);
        truth.judge(&seen)?;
        match &first {
            Op::Slot(slot, record) => assert_eq!(seen.slots[*slot].as_ref(), Some(record)),
            Op::Config(config) => assert_eq!(seen.config.as_ref(), Some(config)),
            Op::Clear => unreachable!(),
        }
        // And it is not current when the word has faded.
        let mut faded = torn.clone();
        faded.restart(Decay::Erased);
        let seen = observe(&faded);
        truth.judge(&seen)?;
        match &first {
            Op::Slot(slot, _) => assert_eq!(seen.slots[*slot], None),
            Op::Config(config) => assert_ne!(seen.config.as_ref(), Some(config)),
            Op::Clear => unreachable!(),
        }
        for second in [
            Op::Slot(3, record(&mut rng)),
            Op::Slot(1, record(&mut rng)),
            Op::Config(config(&mut rng)),
            Op::Clear,
        ] {
            let total = events(&torn, &second);
            for budget in cut_points(&torn, &second, every_event()) {
                let mut cut = torn.clone();
                cut.budget = budget;
                cut.rng = Rng(0x51ed_270b ^ budget << 8 | 1);
                assert!(run(&mut cut, &second).is_err());
                let mut truth = truth.clone();
                truth.cut(&second);
                for decay in [Decay::Erased, Decay::Mixed] {
                    let mut flash = cut.clone();
                    flash.restart(decay);
                    truth.judge(&observe(&flash)).map_err(|error| {
                        format!(
                            "{} cut at event {budget} of {total} after a torn commit of {}, {decay:?}: {error}",
                            second.name(),
                            first.name()
                        )
                    })?;
                    cuts += 1;
                }
            }
        }
    }
    Ok(cuts)
}

#[test]
fn a_commit_word_that_fades_costs_no_other_record() {
    let cuts = fading_commit_word(Fault::None, Equal::Written).unwrap();
    println!(
        "second cuts after a torn metadata commit: {cuts} restarts checked{}",
        depth()
    );
}

/// Review R24c. The flash port of the board leaves out a halfword whose cell
/// reads the new value. With that rule alone the second program of a commit
/// word (rule 2 of a24.rs) is never executed. The port must program 0x0000
/// in every case; with that guarantee the double cut costs nothing.
#[test]
fn a_port_that_always_programs_zero_keeps_the_records_through_a_double_cut() {
    let cuts = fading_commit_word(Fault::None, Equal::SkippedButZero).unwrap();
    println!(
        "second cuts after a torn metadata commit, port that leaves out equal words but zero: \
         {cuts} restarts checked{}",
        depth()
    );
}

#[test]
fn control_a_port_that_leaves_out_the_commit_zero_loses_a_record() {
    // The port rule of wt/rp-t13 a0295fa. The commit word reads zero, so the
    // port does not program it again and it stays weak: after a cut in the
    // erase of the spare page, a record that no operation touched is gone.
    let error = fading_commit_word(Fault::None, Equal::Skipped).unwrap_err();
    println!("with a port that leaves out the commit zero: {error}");
    assert!(error.contains("is lost"), "{error}");
}

#[test]
fn control_a_commit_word_that_stays_weak_is_reported() {
    // Without the second program of the commit word (rule 2 of a24.rs) the
    // spare page is erased while the current page can still fade.
    let error = fading_commit_word(Fault::CommitNotFirm, Equal::Written).unwrap_err();
    assert!(error.contains("is lost"), "{error}");
}

/// Review R24c: what the C firmware reads after a return to it. This layout
/// reads no C record, and it erases C data only in the pages that it writes.
/// A C record in other pages stays valid for the C firmware: the first save
/// leaves the C configuration, and a clear removes only the records that
/// have a byte in the pages of this layout. A C record below the first slot
/// is where the firmware image is; no storage operation changes it.
///
/// The expected result follows from the addresses alone: the C records at
/// 0x08018000 + n * 0x1800 and 0x0801F800, and the pages that each operation
/// erases by the rules of a24.rs.
#[test]
fn c_records_stay_valid_until_their_pages_are_erased() {
    let mut rng = Rng(0xa24_000e);
    let area = c_area(&mut rng);
    let head = area.len() - REGION;
    let mut flash = Cells::new(area[head..].to_vec(), 5);
    // What is valid for the C firmware: its five slots, then its configuration.
    let c_valid = |flash: &Cells| {
        let mut area = area.clone();
        area[head..].copy_from_slice(&flash.data);
        let valid = |at: usize, length: usize, magic: u32| {
            seal(area[at..at + length].to_vec(), magic) == area[at..at + length]
        };
        let mut found: Vec<bool> = (0..5)
            .map(|slot| valid(slot * 0x1800, RECORD, PROPERTIES_MAGIC))
            .collect();
        found.push(valid(0x7800, CONFIG, CONFIG_MAGIC));
        found
    };
    // The same list from the pages of the region that were erased.
    let untouched = |erased: &[usize]| {
        let free = |at: usize, length: usize| {
            !erased.iter().any(|&page| {
                let start = head + page * PAGE;
                at < start + PAGE && at + length > start
            })
        };
        let mut expected: Vec<bool> = (0..5).map(|slot| free(slot * 0x1800, RECORD)).collect();
        expected.push(free(0x7800, CONFIG));
        expected
    };
    let (first_metadata, second_metadata) = (PAGES - 2, PAGES - 1);
    assert_eq!(c_valid(&flash), [true; 6]);
    assert!(observe(&flash).nothing());

    // The first save writes the metadata page 0x0801F000, where C slot 4
    // ends. The C configuration at 0x0801F800 stays.
    run(&mut flash, &Op::Config(config(&mut rng))).unwrap();
    let mut erased = vec![first_metadata];
    assert_eq!(c_valid(&flash), untouched(&erased));
    assert_eq!(c_valid(&flash)[4..], [false, true]);

    // The second save takes the page of the C configuration.
    run(&mut flash, &Op::Config(config(&mut rng))).unwrap();
    erased.push(second_metadata);
    assert_eq!(c_valid(&flash), untouched(&erased));
    assert_eq!(c_valid(&flash)[4..], [false, false]);

    // A save of slot 1 erases its two pages, with a part of one or two C slots.
    let before = c_valid(&flash);
    run(&mut flash, &Op::Slot(1, record(&mut rng))).unwrap();
    erased.extend([2, 3]);
    assert_eq!(c_valid(&flash), untouched(&erased));
    assert_ne!(c_valid(&flash), before);

    // A clear erases every slot page and the other metadata page. Only a C
    // record that ends below the first slot is left.
    run(&mut flash, &Op::Clear).unwrap();
    let below: Vec<bool> = (0..5)
        .map(|slot| slot * 0x1800 + RECORD <= head)
        .chain([false])
        .collect();
    assert_eq!(c_valid(&flash), below);
    assert_eq!(untouched(&(0..PAGES).collect::<Vec<_>>()), below);
    assert!(below[0] && !below[2..].contains(&true));
}

#[test]
fn cut_states_start_the_next_operation() {
    let mut rng = Rng(0xa24_0005);
    let (mut cuts, mut complete) = (0, 0);
    for sequence in 0..60u64 {
        let start = if sequence % 2 == 0 {
            vec![0xff; REGION]
        } else {
            c_content(&mut rng)
        };
        let mut flash = Cells::new(start, 0x100 + sequence);
        let mut truth = Truth::exact(&observe(&flash));
        for step in 0..24 {
            let op = match rng.below(12) {
                0 => Op::Clear,
                1..=3 => Op::Config(config(&mut rng)),
                _ => Op::Slot(rng.below(SLOTS as u64) as usize, record(&mut rng)),
            };
            let name = format!("sequence {sequence} step {step} {}", op.name());
            if rng.below(5) < 3 {
                flash.budget = rng.below(events(&flash, &op));
                assert!(run(&mut flash, &op).is_err(), "{name}");
                truth.cut(&op);
                let decay = DECAYS[rng.below(3) as usize];
                flash.restart(decay);
                truth
                    .judge(&observe_with_labels(&flash))
                    .unwrap_or_else(|error| panic!("{name}, cut, {decay:?}: {error}"));
                cuts += 1;
            } else {
                run(&mut flash, &op).unwrap_or_else(|error| panic!("{name}: {error:?}"));
                truth
                    .done(&op, &observe(&flash), &flash)
                    .unwrap_or_else(|error| panic!("{name}, complete: {error}"));
                // A restart between operations: unfinished cells of an
                // earlier cut are read again.
                let decay = DECAYS[rng.below(3) as usize];
                flash.restart(decay);
                truth
                    .judge(&observe(&flash))
                    .unwrap_or_else(|error| panic!("{name}, restart, {decay:?}: {error}"));
                complete += 1;
            }
        }
    }
    println!("sequences: {cuts} cut and {complete} complete operations");
    assert!(cuts > 600 && complete > 400);
}

#[test]
fn control_the_judge_reports_each_kind_of_loss() {
    let mut rng = Rng(0xa24_0006);
    let (flash, truth) = seeded(&mut rng, Cells::erased(6));
    let op = Op::Slot(1, record(&mut rng));
    let total = events(&flash, &op);
    let mut cut = flash.clone();
    cut.budget = total / 2;
    assert!(run(&mut cut, &op).is_err());
    cut.restart(Decay::Mixed);
    let mut widened = truth.clone();
    widened.cut(&op);
    widened.judge(&observe(&cut)).unwrap();

    // A bit of another slot's coefficients changes.
    let mut damaged = cut.clone();
    damaged.data[3 * 2 * PAGE + 100] ^= 4;
    assert_eq!(
        widened.judge(&observe(&damaged)).unwrap_err(),
        "slot 3 is lost"
    );

    // Both metadata pages are gone.
    let mut damaged = cut.clone();
    damaged.data[SLOTS * 2 * PAGE..].fill(0xff);
    assert_eq!(
        widened.judge(&observe(&damaged)).unwrap_err(),
        "slot 0 is lost"
    );

    // Only the configuration changes: a bit of it and the CRC do not agree.
    let mut damaged = flash.clone();
    let current = if a24_sequence(&damaged, 0) > a24_sequence(&damaged, 1) {
        0
    } else {
        1
    };
    damaged.data[SLOTS * 2 * PAGE + current * PAGE + 32 + SLOTS * 216 + 50] ^= 1;
    assert_eq!(
        truth.judge(&observe(&damaged)).unwrap_err(),
        "the configuration is lost"
    );

    // The slot of the cut save holds a record that nobody saved there.
    let mut other = cut.clone();
    run(&mut other, &Op::Slot(1, record(&mut rng))).unwrap();
    assert_eq!(
        widened.judge(&observe(&other)).unwrap_err(),
        "slot 1 holds a record that it may not hold"
    );

    // The configuration holds a record that nobody was saving.
    let mut other = cut.clone();
    run(&mut other, &Op::Config(config(&mut rng))).unwrap();
    assert_eq!(
        widened.judge(&observe(&other)).unwrap_err(),
        "the configuration holds a record that it may not hold"
    );

    // A cut clear removes one slot only.
    let mut partial = flash.clone();
    partial.budget = 3;
    assert!(run(&mut partial, &Op::Clear).is_err());
    partial.restart(Decay::Programmed);
    let mut widened = truth.clone();
    widened.cut(&Op::Clear);
    widened.judge(&observe(&partial)).unwrap();
    partial.data[..2 * PAGE].fill(0xff);
    assert_eq!(
        widened.judge(&observe(&partial)).unwrap_err(),
        "slot 0 is lost"
    );

    // A complete save that did not store the record.
    let mut truth = truth.clone();
    assert_eq!(
        truth.done(&op, &observe(&flash), &flash).unwrap_err(),
        "slot 1 holds a record that it may not hold"
    );
    // A complete clear that left a record.
    assert_eq!(
        truth
            .done(&Op::Clear, &observe(&flash), &flash)
            .unwrap_err(),
        "records are left after a complete clear"
    );
}

/// The sequence number in the header of a metadata page, as written.
fn a24_sequence(flash: &Cells, page: usize) -> u32 {
    let at = SLOTS * 2 * PAGE + page * PAGE + 8;
    u32::from_le_bytes(flash.data[at..at + 4].try_into().unwrap())
}

/// The sequence numbers pass from 0xFFFFFFFF to 0, and the page with 0 is
/// then the newer one. A slot whose transaction is 0xFFFFFFFF, the value of
/// an erased word, is read as any other.
#[test]
fn the_sequence_number_wraps_to_zero() {
    let mut rng = Rng(0xa24_0008);
    let first = [
        Op::Slot(0, record(&mut rng)),
        Op::Slot(1, record(&mut rng)),
        Op::Config(config(&mut rng)),
    ];
    let later = [
        Op::Config(config(&mut rng)),
        Op::Slot(2, record(&mut rng)),
        Op::Slot(0, record(&mut rng)),
        Op::Slot(3, record(&mut rng)),
        Op::Config(config(&mut rng)),
        Op::Slot(1, record(&mut rng)),
    ];
    // After the first operations the model gives the current metadata page
    // the sequence number of a device near the end of the range.
    let mut input = format!("start {}\n", hex(&vec![0xff; REGION]));
    input.extend(first.iter().map(model_line));
    input += "header sequence fffffffd\n";
    input.extend(later.iter().map(model_line));
    let images = model_run(input, first.len() + 1 + later.len());

    let mut flash = Cells::erased(12);
    let mut saved = Seen {
        slots: Default::default(),
        config: None,
    };
    let mut step = |flash: &mut Cells, op: &Op, image: &String| {
        run(flash, op).unwrap();
        let written = hex(&flash.data);
        assert!(
            written == *image,
            "{}: {}",
            op.name(),
            first_difference(&written, image)
        );
        match op {
            Op::Slot(slot, record) => saved.slots[*slot] = Some(record.clone()),
            Op::Config(config) => saved.config = Some(config.clone()),
            Op::Clear => unreachable!(),
        }
        assert_eq!(observe_with_labels(flash), saved, "{}", op.name());
    };
    for (op, image) in first.iter().zip(&images) {
        step(&mut flash, op, image);
    }
    let mut flash = Cells::new(unhex(&images[first.len()]), 13);
    let mut newest = Vec::new();
    for (index, (op, image)) in later.iter().zip(&images[first.len() + 1..]).enumerate() {
        step(&mut flash, op, image);
        // The first operation here writes the second page, and so on in turn.
        newest.push(a24_sequence(&flash, (index + 1) % 2));
    }
    assert_eq!(newest, [0xffff_fffe, 0xffff_ffff, 0, 1, 2, 3]);
}

/// The CRC of a slot finds a change of the coefficients that the checksum of
/// the C record does not find.
#[test]
fn the_crc_finds_a_change_that_the_c_checksum_misses() {
    let mut rng = Rng(0xa24_000f);
    let mut flash = Cells::erased(17);
    let saved = record(&mut rng);
    run(&mut flash, &Op::Slot(1, saved.clone())).unwrap();
    let word = |bytes: &[u8], at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    // Two words of the coefficients change so that the C checksum of the
    // record stays the same: the second one takes back what the first one
    // adds to the sum.
    let at = 1000;
    let mut changed = saved.clone();
    changed[at] ^= 1;
    let drift = c_checksum(&changed[..at + 8]).wrapping_sub(c_checksum(&saved[..at + 8]));
    let next = word(&saved, at + 4).wrapping_sub(drift);
    changed[at + 4..at + 8].copy_from_slice(&next.to_le_bytes());
    assert_eq!(c_checksum(&changed[..RECORD - 4]), word(&saved, RECORD - 4));
    assert_ne!(changed, saved);
    assert_eq!(changed[..PREFIX], saved[..PREFIX]);
    // The flash holds the changed coefficients under the old tag.
    let slot = 1;
    let block = slot * 2 * PAGE;
    flash.data[block..block + COEFFICIENTS].copy_from_slice(&changed[PREFIX..RECORD - 4]);
    let mut output = vec![0; RECORD];
    assert_eq!(
        a24::recall_slot(&flash, 1, &mut output),
        Err(Error::Image(ImageError::Checksum))
    );
    assert_eq!(a24::slot_label(&flash, 1), None);
    // Control: with the saved coefficients the slot is read.
    flash.data[block..block + COEFFICIENTS].copy_from_slice(&saved[PREFIX..RECORD - 4]);
    assert_eq!(a24::recall_slot(&flash, 1, &mut output), Ok(()));
    assert_eq!(output, saved);
}

/// A cut in the erase of the spare metadata page can leave a page that reads
/// with a zero commit word and a larger sequence number, because bits of the
/// number read as erased. The CRC covers the number: the page is not read.
#[test]
fn a_half_erased_page_with_a_larger_sequence_number_is_not_current() {
    let mut rng = Rng(0xa24_000e);
    let (flash, truth) = seeded(&mut rng, Cells::erased(16));
    let before = observe(&flash);
    let current = usize::from(a24_sequence(&flash, 1) > a24_sequence(&flash, 0));
    let spare = SLOTS * 2 + (1 - current);
    // The spare page holds an older state: its configuration is another.
    let mut older = flash.clone();
    older.data[(SLOTS * 2 + current) * PAGE..][..PAGE].fill(0xff);
    assert_ne!(observe(&older).config, before.config);
    for op in [
        Op::Config(config(&mut rng)),
        Op::Slot(3, record(&mut rng)),
        Op::Clear,
    ] {
        let name = op.name();
        // The second flash event of each operation is the erase of the spare
        // page, after the second program of the current commit word.
        let mut cut = flash.clone();
        cut.budget = 1;
        assert!(run(&mut cut, &op).is_err());
        assert!(cut.half_erased[spare].is_some(), "{name}");
        cut.restart(Decay::Programmed);
        assert!(cut.data == flash.data, "{name}");
        // One programmed bit of the sequence number reads as erased.
        let at = spare * PAGE + 9;
        assert_eq!(cut.data[at], 0);
        cut.data[at] = 0x40;
        assert!(a24_sequence(&cut, 1 - current) > a24_sequence(&cut, current));
        assert_eq!(observe_with_labels(&cut), before, "{name}");
        run(&mut cut, &op).unwrap();
        truth
            .clone()
            .done(&op, &observe(&cut), &cut)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// A metadata page or a slot tag with a right CRC is still not read when it
/// has another magic, version, length or slot number, or no commit word. The
/// model writes such headers and tags; the firmware never does.
#[test]
fn a_header_or_a_tag_of_another_format_is_not_read() {
    let mut rng = Rng(0xa24_000d);
    let (flash, _) = seeded(&mut rng, Cells::erased(14));
    let before = observe_with_labels(&flash);
    assert!(before.config.is_some() && before.slots.iter().all(Option::is_some));
    let read = |line: &str| {
        let input = format!("start {}\n{line}\n", hex(&flash.data));
        observe_with_labels(&Cells::new(unhex(&model_run(input, 1)[0]), 15))
    };
    // Controls: a header or a tag that the model writes again with the same
    // content, or with another sequence number, is read as before.
    for line in [
        "header version 1",
        "header sequence 12345678",
        "tag 1 slot 1",
    ] {
        assert_eq!(read(line), before, "{line}");
    }
    let nothing = Seen {
        slots: Default::default(),
        config: None,
    };
    for line in [
        "header magic 45384d58",
        "header version 2",
        "header length 4a8",
        "header commit ffff",
        "header commit 100",
    ] {
        assert_eq!(read(line), nothing, "{line}");
    }
    let mut without_slot_1 = before.clone();
    without_slot_1.slots[1] = None;
    for line in [
        "tag 1 magic 45384358",
        "tag 1 version 2",
        "tag 1 slot 3",
        "tag 1 transaction 0",
        "tag 1 commit ffff",
        "tag 1 commit 100",
    ] {
        assert_eq!(read(line), without_slot_1, "{line}");
    }
}

/// A page that does not erase stops the operation with nothing lost when it
/// is the spare metadata page, which each operation erases first. When it is
/// a page of the slot, only that slot is lost.
#[test]
fn a_page_that_does_not_erase_costs_no_other_record() {
    let mut rng = Rng(0xa24_0009);
    let (flash, truth) = seeded(&mut rng, Cells::erased(10));
    let before = observe(&flash);
    truth.judge(&before).unwrap();
    assert!(before.config.is_some() && before.slots.iter().all(Option::is_some));
    let current = usize::from(a24_sequence(&flash, 1) > a24_sequence(&flash, 0));
    let spare = SLOTS * 2 + (1 - current);
    for op in [
        Op::Slot(2, record(&mut rng)),
        Op::Config(config(&mut rng)),
        Op::Clear,
    ] {
        let name = op.name();
        let mut worn = flash.clone();
        worn.fault = Fault::Worn(spare);
        for _attempt in 0..2 {
            assert_eq!(
                run(&mut worn, &op),
                Err(Error::Flash(Stopped::Worn)),
                "{name}"
            );
            assert_eq!(observe_with_labels(&worn), before, "{name}");
        }
        // With a page that erases again, the operation runs to its end.
        worn.fault = Fault::None;
        run(&mut worn, &op).unwrap();
        truth
            .clone()
            .done(&op, &observe(&worn), &worn)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    for page in [4, 5] {
        let mut worn = flash.clone();
        worn.fault = Fault::Worn(page);
        assert_eq!(
            run(&mut worn, &Op::Slot(2, record(&mut rng))),
            Err(Error::Flash(Stopped::Worn))
        );
        let mut expected = before.clone();
        expected.slots[2] = None;
        assert_eq!(observe_with_labels(&worn), expected, "page {page}");
    }
    // A clear whose last erases fail has removed all the same.
    for page in [SLOTS * 2 + current, 0, SLOTS * 2 - 1] {
        let mut worn = flash.clone();
        worn.fault = Fault::Worn(page);
        assert_eq!(run(&mut worn, &Op::Clear), Err(Error::Flash(Stopped::Worn)));
        assert!(observe_with_labels(&worn).nothing(), "page {page}");
    }
}

/// A cell that does not take its value is found by the read after the
/// program. The operation stops with `Verify` and costs what a cut costs.
#[test]
fn a_cell_that_does_not_program_is_reported_and_costs_no_other_record() {
    let mut rng = Rng(0xa24_000a);
    let (flash, truth) = seeded(&mut rng, Cells::erased(11));
    let (mut reported, mut without_effect) = (0, 0);
    for op in [
        Op::Slot(2, record(&mut rng)),
        Op::Config(config(&mut rng)),
        Op::Clear,
    ] {
        let name = op.name();
        let mut widened = truth.clone();
        widened.cut(&op);
        for event in cut_points(&flash, &op, every_event()) {
            let mut stuck = flash.clone();
            stuck.fault = Fault::Stuck(event);
            let result = run(&mut stuck, &op);
            if !stuck.fired {
                // An erase, a zero over a zero or a halfword of ones.
                assert_eq!(result, Ok(()), "{name}: event {event}");
                without_effect += 1;
                continue;
            }
            assert_eq!(result, Err(Error::Verify), "{name}: event {event}");
            widened
                .judge(&observe(&stuck))
                .unwrap_or_else(|error| panic!("{name}: event {event}: {error}"));
            reported += 1;
        }
    }
    println!(
        "cells that do not program: {reported} reported, {without_effect} events without effect{}",
        depth()
    );
    // The page erases of the three operations are among the latter: three
    // of the slot save, one of the configuration save, and the clear erases
    // two metadata pages and all slot pages.
    assert!(reported > 500 && without_effect >= 6 + 2 * SLOTS);
}

#[test]
#[should_panic(expected = "program of 0x1234 over 0x0000")]
fn control_the_flash_refuses_a_program_over_data() {
    let mut flash = Cells::erased(7);
    flash.program(START, &[0]).unwrap();
    flash.program(START, &[0]).unwrap();
    let _ = flash.program(START, &[0x1234]);
}

#[test]
#[should_panic(expected = "program in a page whose erase was cut")]
fn control_the_flash_refuses_a_program_after_a_cut_erase() {
    let mut flash = Cells::erased(8);
    flash.program(START, &[0x1234]).unwrap();
    flash.budget = 0;
    assert_eq!(flash.erase_page(START), Err(PowerOff));
    flash.restart(Decay::Erased);
    assert!(flash.data[..PAGE].iter().all(|&byte| byte == 0xff));
    let _ = flash.program(START, &[0x1234]);
}

#[test]
fn control_unfinished_cells_read_differently_after_each_restart() {
    let mut flash = Cells::erased(9);
    flash.budget = 0;
    assert_eq!(flash.program(START + 64, &[0x00f0]), Err(PowerOff));
    let mut values = Vec::new();
    for decay in [Decay::Programmed, Decay::Erased, Decay::Mixed, Decay::Mixed] {
        flash.restart(decay);
        let value = flash.halfword(64);
        assert_eq!(value & 0x00f0, 0x00f0, "a bit that was not in work changed");
        values.push(value);
    }
    assert_eq!(values[0], 0x00f0);
    assert_eq!(values[1], 0xffff);
    assert!(values[2] != values[3] || values[2] != 0x00f0);
    // A complete program of zero is not possible here; a complete erase is.
    flash.erase_page(START).unwrap();
    flash.restart(Decay::Programmed);
    assert_eq!(flash.halfword(64), 0xffff);
}

#[test]
fn reads_refuse_what_c_refuses() {
    let mut rng = Rng(0xa24_000a);
    let mut flash = Cells::erased(10);
    // A valid image with a sweep point count outside the range: C shows the
    // label (get_properties, data_storage.c:112) and refuses the recall
    // (caldata_recall, data_storage.c:137).
    // The last slot stays empty here; `beyond` is no slot.
    let (last, beyond) = (SLOTS as u16 - 1, SLOTS as u16);
    for (index, points) in [20u16, 102, 21, 101].into_iter().enumerate() {
        let slot = index % 3;
        let mut bytes = record(&mut rng);
        bytes[26..28].copy_from_slice(&points.to_le_bytes());
        let bytes = seal(bytes, PROPERTIES_MAGIC);
        a24::save_slot(&mut flash, slot as u16, &halfwords(&bytes)).unwrap();
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(
            a24::slot_label(&flash, slot as u16),
            Some([word(4), word(8)])
        );
        let mut output = vec![0; RECORD];
        let result = a24::recall_slot(&flash, slot as u16, &mut output);
        if (21..=101).contains(&points) {
            assert_eq!(result, Ok(()));
            assert_eq!(output, bytes);
        } else {
            assert_eq!(
                result,
                Err(Error::Image(ImageError::SweepPoints)),
                "{points} points"
            );
            assert!(output.iter().all(|&byte| byte == 0));
        }
    }
    // A calibration point count outside 2..=101: C recalls such a record.
    // The Rust firmware refuses it in both layouts (decision
    // compat-cal-points-recall, tests/t05_author.rs), and shows its label.
    let mut flash = Cells::erased(11);
    for (index, points) in [0u16, 1, 102, 0xffff, 2, 101].into_iter().enumerate() {
        let slot = index % 3;
        let mut bytes = record(&mut rng);
        bytes[34..36].copy_from_slice(&points.to_le_bytes());
        let bytes = seal(bytes, PROPERTIES_MAGIC);
        a24::save_slot(&mut flash, slot as u16, &halfwords(&bytes)).unwrap();
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(
            a24::slot_label(&flash, slot as u16),
            Some([word(4), word(8)])
        );
        let mut output = vec![0; RECORD];
        let result = a24::recall_slot(&flash, slot as u16, &mut output);
        if (2..=101).contains(&points) {
            assert_eq!(result, Ok(()));
            assert_eq!(output, bytes);
        } else {
            assert_eq!(
                result,
                Err(Error::Image(ImageError::CalibrationPoints)),
                "{points} calibration points"
            );
            assert!(output.iter().all(|&byte| byte == 0));
        }
    }
    let good = halfwords(&record(&mut rng));
    assert_eq!(
        a24::save_slot(&mut flash, beyond, &good),
        Err(Error::InvalidSlot)
    );
    assert_eq!(a24::slot_label(&flash, beyond), None);
    assert_eq!(a24::slot_label(&flash, last), None);
    let mut output = vec![0; RECORD];
    assert_eq!(
        a24::recall_slot(&flash, beyond, &mut output),
        Err(Error::InvalidSlot)
    );
    assert!(a24::recall_slot(&flash, last, &mut output).is_err());
    // A record or a buffer of another size is refused before any flash event.
    let before = flash.data.clone();
    flash.events = 0;
    assert!(a24::save_slot(&mut flash, last, &good[1..]).is_err());
    assert!(a24::save_config(&mut flash, &good[..CONFIG / 2 + 1]).is_err());
    assert!(a24::recall_slot(&flash, 2, &mut output[1..]).is_err());
    assert_eq!((flash.events, &flash.data), (0, &before));
    // No configuration was saved: the page holds erased bytes there.
    let mut output = vec![0; CONFIG];
    assert!(a24::recall_config(&flash, &mut output).is_err());
    // A record that does not carry the C magic or the C checksum is stored as
    // given, and the reads refuse it as C refuses such an image.
    let sealed = record(&mut rng);
    for (at, error) in [
        (0, ImageError::Magic),
        (30, ImageError::Checksum),
        (2000, ImageError::Checksum),
        (RECORD - 1, ImageError::Checksum),
    ] {
        let mut bytes = sealed.clone();
        bytes[at] ^= 0x10;
        a24::save_slot(&mut flash, last, &halfwords(&bytes)).unwrap();
        assert_eq!(a24::slot_label(&flash, last), None, "byte {at}");
        let mut output = vec![0; RECORD];
        assert_eq!(
            a24::recall_slot(&flash, last, &mut output),
            Err(Error::Image(error)),
            "byte {at}"
        );
        assert!(output.iter().all(|&byte| byte == 0));
    }
    a24::save_slot(&mut flash, last, &halfwords(&sealed)).unwrap();
    let mut output = vec![0; RECORD];
    assert_eq!(a24::recall_slot(&flash, last, &mut output), Ok(()));
    assert_eq!(output, sealed);
    let sealed = config(&mut rng);
    for at in [0, 50, CONFIG - 1] {
        let mut bytes = sealed.clone();
        bytes[at] ^= 0x10;
        a24::save_config(&mut flash, &halfwords(&bytes)).unwrap();
        let mut output = vec![0; CONFIG];
        assert!(
            a24::recall_config(&flash, &mut output).is_err(),
            "byte {at}"
        );
    }
    a24::save_config(&mut flash, &halfwords(&sealed)).unwrap();
    let mut output = vec![0; CONFIG];
    assert_eq!(a24::recall_config(&flash, &mut output), Ok(()));
    assert_eq!(output, sealed);
}

/// The `Storage` type in front of the two layouts. With the feature
/// `a24-storage` the F072 board uses a24.rs; the F303 board never does.
mod storage_api {
    use super::*;
    use vna_core::storage::{self, H4Properties, HProperties, Layout, Recall, Storage};

    /// Plain flash memory for a region: a program needs erased halfwords.
    struct Ram {
        start: u32,
        data: Vec<u8>,
    }

    impl Ram {
        fn new(start: u32, end: u32) -> Self {
            Self {
                start,
                data: vec![0xff; (end - start) as usize],
            }
        }
    }

    impl Flash for Ram {
        type Error = ();

        fn view(&self, address: u32, length: usize) -> Result<&[u8], ()> {
            let offset = address.checked_sub(self.start).ok_or(())? as usize;
            self.data.get(offset..offset + length).ok_or(())
        }

        fn erase_page(&mut self, address: u32) -> Result<(), ()> {
            let offset = address.checked_sub(self.start).ok_or(())? as usize;
            assert!(offset.is_multiple_of(PAGE));
            self.data
                .get_mut(offset..offset + PAGE)
                .ok_or(())?
                .fill(0xff);
            Ok(())
        }

        fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), ()> {
            let offset = address.checked_sub(self.start).ok_or(())? as usize;
            let cells = self
                .data
                .get_mut(offset..offset + 2 * halfwords.len())
                .ok_or(())?;
            for (cell, new) in cells.chunks_exact_mut(2).zip(halfwords) {
                assert!(cell == [0xff, 0xff] || (cell == [0, 0] && *new == 0));
                cell.copy_from_slice(&new.to_le_bytes());
            }
            Ok(())
        }
    }

    fn h_record(rng: &mut Rng) -> Box<HProperties> {
        let mut record = Box::<HProperties>::default();
        record.sweep_start = rng.next() as u32;
        record.sweep_stop = rng.next() as u32;
        record.sweep_points = 21 + rng.below(81) as u16;
        record.calibration_points = record.sweep_points;
        record.calibration_data[2][50] = [rng.next() as u32 as f32, 0.25];
        record.calibration_data[4][100] = [-1.5, rng.next() as u32 as f32];
        record
    }

    #[test]
    fn the_f303_board_keeps_the_c_layout() {
        assert!(!Layout::<{ storage::H4_POINTS }>::SPLIT);
        assert_eq!(storage::H4.storage_start(), 0x0802_3800);
        assert_eq!(storage::H4.slot_address(1), Some(0x0802_7800));
        let mut flash = Ram::new(0x0802_3800, 0x0804_0000);
        let mut store = Storage::new(storage::H4);
        let mut record = Box::<H4Properties>::default();
        record.sweep_start = 50_000;
        record.sweep_stop = 900_000_000;
        record.sweep_points = 401;
        record.calibration_points = 401;
        record.calibration_data[4][400] = [1.5, -2.5];
        store.save_slot(&mut flash, 1, &mut record).unwrap();
        // The C record is at the C address, with the C magic and checksum.
        let image = flash.view(0x0802_7800, 16252).unwrap().to_vec();
        assert_eq!(image, seal(record.encode().to_vec(), PROPERTIES_MAGIC));
        assert_eq!(store.slot_label(&flash, 1), Some([50_000, 900_000_000]));
        assert_eq!(store.slot_label(&flash, 0), None);
        assert_eq!(store.slot_label(&flash, 7), None);
        let mut output = Box::<H4Properties>::default();
        assert_eq!(
            store.recall_slot(&flash, 1, &mut output),
            Ok(Recall::Loaded)
        );
        assert_eq!(output.encode(), &image[..]);
        // A damaged image has no label.
        flash.data[0x4000 + 300] ^= 0x10;
        assert_eq!(store.slot_label(&flash, 1), None);
    }

    /// A flash that no call may reach.
    struct Untouched;

    impl Flash for Untouched {
        type Error = ();

        fn view(&self, address: u32, _: usize) -> Result<&[u8], ()> {
            panic!("a read at {address:#010x}")
        }

        fn erase_page(&mut self, address: u32) -> Result<(), ()> {
            panic!("an erase at {address:#010x}")
        }

        fn program(&mut self, address: u32, _: &[u16]) -> Result<(), ()> {
            panic!("a program at {address:#010x}")
        }
    }

    /// Review R24c: a save to a slot that the board does not have is refused
    /// before the record gets its magic and its checksum. On both boards and
    /// both layouts it calls no flash function and changes nothing.
    #[test]
    fn a_save_to_a_slot_that_does_not_exist_changes_nothing() {
        // Not the magic and the checksum of a sealed record.
        const MARKS: (u32, u32) = (0x1234_5678, 0x9abc_def0);
        let mut rng = Rng(0xa24_000d);
        let mut record = h_record(&mut rng);
        (record.magic, record.checksum) = MARKS;
        for slot in [storage::H.slots(), storage::H.slots() + 1, 0x8000, u16::MAX] {
            let mut store = Storage::new(storage::H);
            assert_eq!(
                store.save_slot(&mut Untouched, slot, &mut record),
                Err(storage::Error::InvalidSlot)
            );
            assert_eq!((record.magic, record.checksum), MARKS, "H slot {slot}");
            assert_eq!(store.last_slot(), Some(0));
        }

        let mut record = Box::<H4Properties>::default();
        record.sweep_start = rng.next() as u32;
        (record.magic, record.checksum) = MARKS;
        for slot in [storage::H4.slots(), 0x8000, u16::MAX] {
            let mut store = Storage::new(storage::H4);
            assert_eq!(
                store.save_slot(&mut Untouched, slot, &mut record),
                Err(storage::Error::InvalidSlot)
            );
            assert_eq!((record.magic, record.checksum), MARKS, "H4 slot {slot}");
            assert_eq!(store.last_slot(), Some(0));
        }
        // A slot that the board has is sealed and written: the test flash
        // refuses the first call.
        let caught = std::panic::catch_unwind(move || {
            let _ = Storage::new(storage::H4).save_slot(&mut Untouched, 0, &mut record);
        });
        assert!(caught.is_err());
    }

    #[cfg(not(feature = "a24-storage"))]
    #[test]
    fn without_the_feature_the_f072_board_keeps_the_c_layout() {
        assert!(!Layout::<{ storage::H_POINTS }>::SPLIT);
        assert_eq!(storage::H.storage_start(), 0x0801_8000);
        assert_eq!(storage::H.slot_address(4), Some(0x0801_e000));
        let mut rng = Rng(0xa24_000b);
        let mut flash = Ram::new(0x0801_8000, 0x0802_0000);
        let mut store = Storage::new(storage::H);
        let mut record = h_record(&mut rng);
        store.save_slot(&mut flash, 4, &mut record).unwrap();
        let image = flash.view(0x0801_e000, RECORD).unwrap().to_vec();
        assert_eq!(image, seal(record.encode().to_vec(), PROPERTIES_MAGIC));
        assert_eq!(
            store.slot_label(&flash, 4),
            Some([record.sweep_start, record.sweep_stop])
        );
        assert_eq!(store.slot_label(&flash, 3), None);
        assert_eq!(store.slot_label(&flash, 5), None);
        // As in C, the label does not look at the sweep point count.
        record.sweep_points = 102;
        store.save_slot(&mut flash, 3, &mut record).unwrap();
        assert!(store.slot_label(&flash, 3).is_some());
        assert!(store.recall_slot(&flash, 3, &mut record).is_err());
        // Another magic or one changed bit: no label.
        flash.data[3 * 0x1800] ^= 1;
        assert_eq!(store.slot_label(&flash, 3), None);
        flash.data[4 * 0x1800 + 2000] ^= 0x80;
        assert_eq!(store.slot_label(&flash, 4), None);
    }

    #[cfg(feature = "a24-storage")]
    #[test]
    fn with_the_feature_the_f072_board_keeps_split_records() {
        assert!(Layout::<{ storage::H_POINTS }>::SPLIT);
        assert_eq!(storage::H.storage_start(), a24::START);
        assert_eq!(storage::H.slots(), a24::SLOTS);
        assert_eq!(storage::H.slot_address(0), None);
        let mut rng = Rng(0xa24_000c);
        let mut flash = Cells::erased(12);
        let mut store = Storage::new(storage::H);
        assert_eq!(store.last_slot(), Some(0));
        let mut ops = Vec::new();
        let mut records = Vec::new();
        for slot in [2u16, 0, 2] {
            let mut record = h_record(&mut rng);
            store.save_slot(&mut flash, slot, &mut record).unwrap();
            assert_eq!(store.last_slot(), Some(slot));
            // `Storage` seals the record with the C magic and checksum.
            let sealed = seal(record.encode().to_vec(), PROPERTIES_MAGIC);
            ops.push(Op::Slot(slot as usize, sealed));
            records.push((slot, record));
        }
        let mut config = storage::Config::zeroed();
        config.harmonic_threshold = 290_000_000;
        config.bandwidth = 7;
        store.save_config(&mut flash, &mut config).unwrap();
        ops.push(Op::Config(seal(config.encode().to_vec(), CONFIG_MAGIC)));
        // The flash holds what the model of the split layout gives, also
        // after a clear: the page of the empty snapshot stays.
        ops.push(Op::Clear);
        let expected = model(&vec![0xff; REGION], &ops);
        assert!(hex(&flash.data) == expected[ops.len() - 2]);
        let mut cleared = flash.clone();
        Storage::new(storage::H).clear(&mut cleared).unwrap();
        assert!(hex(&cleared.data) == expected[ops.len() - 1]);
        assert!(cleared.data.iter().any(|&byte| byte != 0xff));

        let (slot, record) = &mut records[2];
        let mut output = Box::<HProperties>::default();
        assert_eq!(
            store.recall_slot(&flash, *slot, &mut output),
            Ok(Recall::Loaded)
        );
        assert_eq!(output.encode(), record.encode());
        assert_eq!(
            store.slot_label(&flash, 2),
            Some([record.sweep_start, record.sweep_stop])
        );
        assert_eq!(store.slot_label(&flash, 1), None);
        assert!(store.recall_slot(&flash, 1, &mut output).is_err());
        assert_eq!(store.last_slot(), None);
        let mut loaded = storage::Config::zeroed();
        store.recall_config(&flash, &mut loaded).unwrap();
        assert_eq!(
            (loaded.harmonic_threshold, loaded.bandwidth),
            (290_000_000, 7)
        );

        // A save that fails on the selected slot leaves no slot selected.
        store.recall_slot(&flash, 0, &mut output).unwrap();
        assert_eq!(store.last_slot(), Some(0));
        flash.budget = 40;
        assert!(store.save_slot(&mut flash, 0, &mut output).is_err());
        assert_eq!(store.last_slot(), None);
        flash.restart(Decay::Mixed);

        store.recall_slot(&flash, 2, &mut output).unwrap();
        store.clear(&mut flash).unwrap();
        assert_eq!(store.last_slot(), None);
        assert!(observe_with_labels(&flash).nothing());
        assert!(store.recall_config(&flash, &mut loaded).is_err());
    }
}
