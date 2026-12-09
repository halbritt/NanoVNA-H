//! `vna_core::dsp` against records computed by the C firmware
//! (`math_dsp_oracle/vectors.py`). Author tests, not acceptance.

#[path = "math_dsp_oracle/support.rs"]
mod support;

use std::collections::BTreeMap;
use support::{Stream, fnv, records, same};
use vna_core::dsp::{
    Accumulate, AudioBlock, F072Accumulator, F303Accumulator, FRAMES, SinCosTable, Sums,
};

/// The audio half buffers of `vectors.py`: 0 random, 1 +full, 2 -full, 3 small.
fn block(kind: u64, stream: &mut Stream) -> AudioBlock {
    let mut sample = || match kind {
        0 => ((stream.next_word() >> 16) as i32 - 32768) as i16,
        1 => i16::MAX,
        2 => i16::MIN,
        _ => ((stream.next_word() >> 27) as i32 - 16) as i16,
    };
    let mut block = [[0; 2]; FRAMES];
    for frame in &mut block {
        let reference = sample();
        *frame = [reference, sample()];
    }
    block
}

/// Fields: offset, kind, seed, block count.
fn run<A: Accumulate>(accumulator: &mut A, v: &[u64]) {
    let mut table = SinCosTable::ZERO;
    table.generate(v[0] as i32);
    let mut stream = Stream(v[2] as u32);
    for _ in 0..v[3] {
        accumulator.process(&table, &block(v[1], &mut stream));
    }
}

fn f072(v: &[u64]) -> F072Accumulator {
    let value = |i: usize| f32::from_bits(v[i] as u32);
    F072Accumulator::from_sums(Sums {
        samp_s: value(0),
        samp_c: value(1),
        ref_s: value(2),
        ref_c: value(3),
    })
}

fn f303(v: &[u64]) -> F303Accumulator {
    F303Accumulator::from_sums(Sums {
        samp_s: v[0] as i64,
        samp_c: v[1] as i64,
        ref_s: v[2] as i64,
        ref_c: v[3] as i64,
    })
}

fn assert_pair(name: &str, v: &[u64], got: [f32; 2]) {
    let want = &v[v.len() - 2..];
    for (got, want) in got.iter().zip(want) {
        assert!(
            same(got.to_bits(), *want as u32),
            "{name} {v:x?}: got {:#010x}",
            got.to_bits()
        );
    }
}

/// The records `vectors.py` writes, by kind.
const RECORDS: [(&str, usize); 9] = [
    ("amplitude_f072", 120),
    ("amplitude_f303", 120),
    ("amplitude_ref_f072", 120),
    ("amplitude_ref_f303", 120),
    ("gamma_f072", 120),
    ("gamma_f303", 120),
    ("process_f072", 60),
    ("process_f303", 60),
    ("table", 58),
];

#[test]
fn matches_the_c_firmware() {
    // matrix: ACQ-DSP H,H4 [effect]
    // matrix: BRD-M4DSP H4 [effect]
    let mut seen = BTreeMap::new();
    for (name, v) in records(include_str!("dsp_vectors.txt")) {
        *seen.entry(name).or_insert(0) += 1;
        match name {
            "table" => {
                let mut table = SinCosTable::ZERO;
                table.generate(v[0] as i32);
                let bytes = table.entries().as_flattened();
                assert_eq!(
                    fnv(bytes.iter().flat_map(|x| x.to_le_bytes())),
                    v[1],
                    "offset {}",
                    v[0] as i32
                );
            }
            "process_f072" => {
                let mut accumulator = f072(&v[4..8]);
                run(&mut accumulator, &v);
                let s = accumulator.sums();
                let got = [s.samp_s, s.samp_c, s.ref_s, s.ref_c].map(|x| u64::from(x.to_bits()));
                assert_eq!(got, v[8..12], "{name} {v:x?}");
            }
            "process_f303" => {
                let mut accumulator = f303(&v[4..8]);
                run(&mut accumulator, &v);
                let s = accumulator.sums();
                let got = [s.samp_s, s.samp_c, s.ref_s, s.ref_c].map(|x| x as u64);
                assert_eq!(got, v[8..12], "{name} {v:x?}");
            }
            "gamma_f072" => assert_pair(name, &v, f072(&v).gamma()),
            "amplitude_f072" => assert_pair(name, &v, f072(&v).amplitude()),
            "amplitude_ref_f072" => assert_pair(name, &v, f072(&v).amplitude_ref()),
            "gamma_f303" => assert_pair(name, &v, f303(&v).gamma()),
            "amplitude_f303" => assert_pair(name, &v, f303(&v).amplitude()),
            "amplitude_ref_f303" => assert_pair(name, &v, f303(&v).amplitude_ref()),
            _ => panic!("unknown record {name}"),
        }
    }
    // Guards against a truncated or partly generated file.
    assert_eq!(seen, BTreeMap::from(RECORDS));
}

/// WI-6 guards, stated independently of the C records.
#[test]
fn gamma_is_zero_without_a_usable_reference() {
    for reference in [0.0, -0.0, f32::NAN, f32::INFINITY, f32::MAX] {
        let accumulator = F072Accumulator::from_sums(Sums {
            samp_s: 1.0,
            samp_c: 2.0,
            ref_s: reference,
            ref_c: 0.0,
        });
        assert_eq!(accumulator.gamma(), [0.0, 0.0], "reference {reference}");
    }
    let mut empty = F303Accumulator::new();
    assert_eq!(empty.gamma(), [0.0, 0.0]);
    // A quadrature reference is a valid reference (direct conjugate division).
    empty = F303Accumulator::from_sums(Sums {
        samp_s: 6,
        samp_c: 0,
        ref_s: 3,
        ref_c: 0,
    });
    assert_eq!(empty.gamma(), [2.0, 0.0]);
    empty.reset();
    assert_eq!(empty.sums(), Sums::default());
}
