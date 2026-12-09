"""Instrument states and operation sequences for the measurement modules.

Inputs only: every expected value comes from the firmware (firmware.py).

A case is a dict: name, h4, points, f0, f1, time, active, vf, r and length (f32
bit patterns), markers [(index, frequency)] * 8, data (name, [S11, S21], each a
list of (re, im) bit patterns) and ops:
  ("mode", m) ("flag", f) ("prepare",) ("draw", x0, y0) ("marker", index, hz)
  ("data", name, data) ("time", on)
"""

import cmath
import math
import random
import struct

NAN = float("nan")
INF = float("inf")

# For each plot.c value function that measure.c tests against a limit: that limit
# and the real part of an S-parameter (imaginary part 0) on which the firmware
# returns exactly the limit. check.py asserts it on the C image.
AT_THRESHOLD = {
    "logmag": (-50.0, 0x3B4F3DA9),     # S21_MEASURE_FILTER_THRESHOLD, measure.c
    "resistance": (0.5, 0xBF7AEE42),   # "RL <= 0.5f", lc_match_calc
    "swr": (1.1, 0x3D430C34),          # "vswr <= 1.1f", lc_match_calc
}


def bits(x):
    try:
        return struct.unpack("<I", struct.pack("<f", x))[0]
    except OverflowError:
        return 0x7F800000 if x > 0 else 0xFF800000


def data_sets(case):
    """The [S11, S21] sample lists the case uses, in order."""
    return [case["data"][1]] + [op[2] for op in case["ops"] if op[0] == "data"]


def equalize_nans(cases):
    """Where both parts of a sample are NaN, give the imaginary part the bits of
    the real part; return how many cases that changed. Which of two different
    NaNs survives re*re + im*im depends on the operand order, which neither
    compiler promises, and the bit-level log reads the survivor, so the C and the
    Rust can then decide differently (COMPAT.md, "Measure input with two NaN
    payloads"). With equal NaNs every difference is a failure."""
    def nan(word):
        return word & 0x7FFFFFFF > 0x7F800000

    changed = 0
    for case in cases:
        found = False
        for data in data_sets(case):
            for channel in data:
                for i, (re, im) in enumerate(channel):
                    if nan(re) and nan(im) and re != im:
                        channel[i] = (re, re)
                        found = True
        changed += found
    return changed


def frequency(f0, f1, points, i):  # getFrequency (main.c)
    steps, span = points - 1, f1 - f0
    return f0 + span // steps * i + (steps // 2 + span % steps * i) // steps


# -- device models: f in Hz -> (S11, S21) -------------------------------------

def _series_element(z):  # z between the two ports
    return z / (z + 100), 100 / (z + 100)


def _shunt_element(z):  # z from the through line to ground
    return -50 / (50 + 2 * z), 2 * z / (2 * z + 50)


def _rlc(f, r, l, c):
    w = 2 * math.pi * f
    return complex(r, w * l - 1 / (w * c))


def series_lc(r=10.0, l=1e-6, c=100e-12):
    return lambda f: _series_element(_rlc(f, r, l, c))


def shunt_lc(r=5.0, l=1e-6, c=100e-12):
    return lambda f: _shunt_element(_rlc(f, r, l, c))


def crystal(rm=20.0, lm=10e-3, cm=25.33e-15, cp=5e-12):
    def model(f):
        motional = _rlc(f, rm, lm, cm)
        parallel = 1 / complex(0, 2 * math.pi * f * cp)
        return _series_element(motional * parallel / (motional + parallel))
    return model


def _reflected(s21):
    return complex(math.sqrt(max(0.0, 1 - abs(s21) ** 2)), 0), s21


def bandpass(f0=10e6, q=10.0, order=3, gain=1.0):
    return lambda f: _reflected(gain / (1 + 1j * q * (f / f0 - f0 / f)) ** order)


def lowpass(fc=10e6, order=5, gain=1.0):
    return lambda f: _reflected(gain / (1 + 1j * f / fc) ** order)


def highpass(fc=10e6, order=5, gain=1.0):
    return lambda f: _reflected(gain * (1j * f / fc) ** order / (1 + 1j * f / fc) ** order)


def cable(length=3.0, vf=0.66, z0=75.0, loss=(0.002, 0.02, 0.003), short=False):
    def model(f):
        ghz = f * 1e-9
        alpha = loss[0] + loss[1] * math.sqrt(ghz) + loss[2] * ghz  # Np/m
        gl = complex(alpha, 2 * math.pi * f / (vf * 299792458)) * length
        z = z0 * cmath.tanh(gl) if short else z0 / cmath.tanh(gl)
        return (z - 50) / (z + 50), 0j
    return model


def load(r, x):
    z = complex(r, x)
    return lambda f: ((z - 50) / (z + 50), 0.05 + 0j)


def conductance_circle(rng):
    """A different load at every point on or next to Re(1/Z) = 1/50, where the
    high-impedance L network's discriminant is zero and rounding gives its sign."""
    def model(_f):
        g = 0.02 * (1 + rng.choice((0, 0, 1e-7, -1e-7, 1e-5)))
        z = 1 / complex(g, rng.uniform(-0.06, 0.06))
        return (z - 50) / (z + 50), 0j
    return model


def antenna(r=36.0, l=2e-6, c=62.8e-12):
    def model(f):
        z = _rlc(f, r, l, c)
        return (z - 50) / (z + 50), 0j
    return model


def constant(s11, s21):
    return lambda f: (s11, s21)


def no_crossing_interior_dip(r=55.0, x_min=-12.0, x_edge=-95.0, f_min=15e6, half_span=5e6):
    """Negative reactance with no zero crossing and |X| minimized strictly inside."""
    def model(f):
        x = x_min + (x_edge - x_min) * ((f - f_min) / half_span) ** 2
        z = complex(r, x)
        return (z - 50) / (z + 50), 0j
    return model


def alternating_reactance(r=50.0, x=0.5):
    """Reactance that alternates sign at every sample (for CW f0 == f1 sweeps)."""
    sign = 1

    def model(_f):
        nonlocal sign
        z = complex(r, sign * x)
        sign = -sign
        return (z - 50) / (z + 50), 0.05 + 0j

    return model


def sampled(model, f0, f1, points):
    out = [[], []]
    for i in range(points):
        values = model(max(frequency(f0, f1, points, i), 1))
        for channel, value in zip(out, values):
            channel.append((bits(value.real), bits(value.imag)))
    return out


# -- cases ---------------------------------------------------------------------

def case(name, data, f0, f1, ops, h4=False, points=None, **state):
    points = points or len(data[1][0])
    markers = [((i + 1) * points // 9, frequency(f0, f1, points, (i + 1) * points // 9))
               for i in range(8)]
    out = dict(name=name, h4=h4, points=points, f0=f0, f1=f1, time=0, active=0, vf=70,
               r=bits(50.0), length=bits(0.0), markers=markers, data=data, ops=ops)
    out.update(state)
    return out


def run_mode(mode, cells=((0, 64),)):
    return [("mode", mode), ("prepare",)] + [("draw", x, y) for x, y in cells]


def shape(name, model, f0, f1, modes, points=101, ops=(), cells=((0, 64),), **state):
    data = (name, sampled(model, f0, f1, points))
    steps = [op for mode in modes for op in run_mode(mode, cells)]
    return case(name, data, f0, f1, steps + list(ops), h4=points > 101, **state)


LC_CELLS = ((0, 0), (0, 64), (32, 96), (96, 128))


def moved(f0, f1, points, index):
    """The user moves the active marker, as redraw_marker flags it."""
    return [("marker", index, frequency(f0, f1, points, index)), ("flag", 2), ("prepare",),
            ("draw", 0, 64), ("draw", 32, 128)]


def golden():
    """The committed vectors: every module on the shapes it is made for, and the
    edges of its control flow."""
    mhz = 1_000_000
    cases = []
    add = cases.append

    # L/C match: one load of each branch of lc_match_calc.
    for name, r, x in (("hi", 100, 50), ("lo", 10, -30), ("both", 20, 80), ("inband", 52, 40),
                       ("matched", 51, 1), ("highq", 5, 900), ("tiny_r", 0.2, 10),
                       ("open", 1e9, 0), ("resistive_lo", 12, 0), ("resistive_hi", 400, 0)):
        c = shape("lc_" + name, load(r, x), mhz, 30 * mhz, [], points=101)
        c["ops"] = [("mode", 1), ("prepare",)] + [("draw", *cell) for cell in LC_CELLS]
        if name == "hi":
            c["ops"] += moved(mhz, 30 * mhz, 101, 70) + moved(mhz, 30 * mhz, 101, 0)
        add(c)
    add(shape("lc_no_marker", load(100, 50), mhz, 30 * mhz, [1], active=-1))
    c = shape("lc_circle", conductance_circle(random.Random(5)), mhz, 30 * mhz, [1])
    # Loads for which the discriminant rounds below zero in single precision.
    for index, s11 in zip((1, 8, 15), ((-0.664378821849823, 0.4722071588039398),
                                       (-0.5459687113761902, -0.4978823959827423),
                                       (-0.6602053642272949, -0.4736393690109253))):
        c["data"][1][0][index] = (bits(s11[0]), bits(s11[1]))
    for index in range(1, 101, 7):
        c["ops"] += [("marker", index, frequency(mhz, 30 * mhz, 101, index)), ("flag", 2),
                     ("prepare",), ("draw", 32, 128)]
    add(c)

    # Exactly on a limit, where <= and < part.
    for name, mode in (("logmag", 5), ("resistance", 1), ("swr", 1)):
        at = struct.unpack("<f", struct.pack("<I", AT_THRESHOLD[name][1]))[0]
        s11, s21 = (0j, complex(at)) if name == "logmag" else (complex(at), 0.05 + 0j)
        add(shape("at_" + name, constant(s11, s21), mhz, 30 * mhz, [mode], points=21))

    # S21 resonators.
    add(shape("series_lc", series_lc(), 5 * mhz, 30 * mhz, [3, 2, 4]))
    add(shape("series_lc_25ohm", series_lc(r=3), 12 * mhz, 20 * mhz, [3], r=bits(25.0)))
    add(shape("shunt_lc", shunt_lc(), 5 * mhz, 30 * mhz, [2, 3, 4]))
    add(shape("crystal", crystal(), 9_980_000, 10_050_000, [4, 3, 2, 5]))
    add(shape("crystal_h4", crystal(), 9_990_000, 10_040_000, [4], points=401, r=bits(75.0)))
    # No resonance inside the sweep, a negative motional resistance.
    add(shape("series_off_band", series_lc(), 40 * mhz, 60 * mhz, [3, 4, 2]))
    add(shape("gain", constant(0j, 1.5 + 0.2j), mhz, 2 * mhz, [2, 3, 4]))

    # Filters.
    add(shape("bandpass", bandpass(), 5 * mhz, 20 * mhz, [5]))
    add(shape("bandpass_h4", bandpass(q=20), 7 * mhz, 14 * mhz, [5], points=401))
    add(shape("lowpass", lowpass(), 100_000, 40 * mhz, [5]))
    add(shape("highpass", highpass(), 100_000, 40 * mhz, [5, 3, 4]))  # S21 peaks at the last point
    add(shape("no_filter", bandpass(gain=1e-4), 5 * mhz, 20 * mhz, [5]))
    add(shape("one_sided", bandpass(f0=19.9e6), 5 * mhz, 20 * mhz, [5]))

    # Cables: velocity factor assumed or computed from an entered length.
    start, stop = 50_000, 200 * mhz
    for name, state in (("cable", {}), ("cable_length", {"length": bits(3.0)}),
                        ("cable_no_marker", {"active": -1})):
        c = shape(name, cable(), start, stop, [6], **state)
        if name == "cable":
            c["ops"] += moved(start, stop, 101, 80) + [("flag", 1), ("prepare",), ("draw", 0, 64)]
        add(c)
    add(shape("cable_h4", cable(length=1.2, z0=45), start, 400 * mhz, [6, 7], points=401, vf=66))
    add(shape("cable_short_sweep", cable(length=0.05), start, 100 * mhz, [6, 7]))

    # Resonances.
    add(shape("antenna", antenna(), 10 * mhz, 20 * mhz, [7, 6]))
    add(shape("many_resonances", cable(length=30), mhz, 100 * mhz, [7]))
    add(shape("many_resonances_h4", cable(length=20), mhz, 100 * mhz, [7], points=401))
    add(shape("off_resonance", antenna(), 30 * mhz, 40 * mhz, [7]))

    # Flat, empty, non-finite and degenerate data, through every module.
    every = [1, 2, 3, 4, 5, 6, 7]
    add(shape("flat", constant(0.3 + 0.2j, 0.05 + 0j), mhz, 30 * mhz, every))
    add(shape("zero", constant(0j, 0j), mhz, 30 * mhz, every, points=21))
    add(shape("open_circuit", constant(1 + 0j, 1 + 0j), mhz, 30 * mhz, every, points=21))
    add(shape("nan", constant(complex(NAN, NAN), complex(NAN, NAN)), mhz, 30 * mhz, every, points=21))
    add(shape("infinite", constant(complex(INF, -INF), complex(INF, 1)), mhz, 30 * mhz, every, points=21))
    for name, model, f0, f1 in (("nan_holes_series", series_lc(), 5 * mhz, 30 * mhz),
                                ("nan_holes_cable", cable(), 50_000, 200 * mhz)):
        c = shape(name, model, f0, f1, every)
        for channel in c["data"][1]:
            for i in (0, 17, 18, 40, 41, 42, 64, 100):
                channel[i] = (bits(NAN), channel[i][1])
        add(c)
    add(shape("cw", antenna(), 14 * mhz, 14 * mhz, every, points=21))

    # Mode changes, time domain and flags.
    other = ("cable_again", sampled(cable(length=5), start, stop, 101))
    c = shape("mode_changes", cable(), start, stop, [6])
    c["ops"] = [("draw", 0, 64), ("prepare",)]
    for mode in (1, 4, 5, 6, 7, 0):
        c["ops"] += [("mode", mode), ("draw", 0, 64), ("prepare",), ("draw", 0, 64)]
    c["ops"] += [("mode", 8), ("mode", 6), ("time", 1), ("prepare",), ("draw", 0, 64),
                 ("time", 0), ("prepare",), ("draw", 0, 64),
                 ("data", *other), ("prepare",), ("draw", 0, 64),
                 ("flag", 2), ("prepare",), ("draw", 0, 64),
                 ("flag", 1), ("prepare",), ("draw", 0, 64)]
    add(c)

    # Directed H4 (points=401) cases for modes 1..6: normal, near branch/clamp, degenerate.
    h4_cells = ((0, 64), (32, 128), (64, 160))

    # MEAS-LC (mode 1): 4-solution normal (lo+hi), 1-solution series branch, Q>=100 clamp, R<=0.5 clamp.
    add(shape("lc_h4_lo_hi", load(20, 80), mhz, 30 * mhz, [1], points=401, cells=LC_CELLS))
    add(shape("lc_h4_single_series", load(47.0, 20.0), mhz, 30 * mhz, [1], points=401, cells=LC_CELLS))
    add(shape("lc_h4_high_q_clamp", load(5.0, 600.0), mhz, 30 * mhz, [1], points=401, cells=LC_CELLS))
    add(shape("lc_h4_no_match", load(0.25, 15.0), mhz, 30 * mhz, [1], points=401, cells=LC_CELLS))

    # MEAS-SHUNT (mode 2): 50-ohm normal, 75-ohm branch, negative-R clamp (gain), off-band no crossing.
    add(shape("shunt_h4", shunt_lc(), 5 * mhz, 30 * mhz, [2], points=401, cells=h4_cells))
    add(shape("shunt_h4_75ohm", shunt_lc(r=12.0, l=2e-6, c=47e-12), 5 * mhz, 35 * mhz, [2], points=401, cells=h4_cells, r=bits(75.0)))
    add(shape("shunt_h4_gain", constant(0j, 1.5 + 0.2j), mhz, 2 * mhz, [2], points=401, cells=h4_cells))
    add(shape("shunt_h4_off_band", shunt_lc(), 40 * mhz, 60 * mhz, [2], points=401, cells=h4_cells))

    # MEAS-SERIES (mode 3): 50-ohm normal, 25-ohm fixture branch, sweep-end peak guard, off-band no crossing.
    add(shape("series_h4", series_lc(), 5 * mhz, 30 * mhz, [3], points=401, cells=h4_cells))
    add(shape("series_h4_25ohm", series_lc(r=3), 5 * mhz, 30 * mhz, [3], points=401, cells=h4_cells, r=bits(25.0)))
    add(shape("series_h4_edge_peak", highpass(), 100_000, 40 * mhz, [3], points=401, cells=h4_cells))
    add(shape("series_h4_off_band", series_lc(), 40 * mhz, 60 * mhz, [3], points=401, cells=h4_cells))

    # MEAS-XTAL (mode 4): 50-ohm normal with full overlay, Fp-without-Fs branch, off-band Not found.
    add(shape("crystal_h4_50ohm", crystal(rm=15.0, lm=8e-3, cm=30e-15, cp=4e-12), 10_250_000, 10_330_000, [4], points=401, cells=h4_cells))
    add(shape("crystal_h4_fp_no_fs", crystal(), 10_010_000, 10_060_000, [4], points=401, cells=h4_cells))
    add(shape("crystal_h4_off_band", series_lc(), 40 * mhz, 60 * mhz, [4], points=401, cells=h4_cells))

    # MEAS-FILTER (mode 5): low-pass edge only, high-pass edge only, below -50 dB threshold.
    add(shape("filter_h4_lowpass", lowpass(), 100_000, 40 * mhz, [5], points=401, cells=h4_cells))
    add(shape("filter_h4_highpass", highpass(), 100_000, 40 * mhz, [5], points=401, cells=h4_cells))
    add(shape("filter_h4_no_filter", bandpass(gain=1e-4), 5 * mhz, 20 * mhz, [5], points=401, cells=h4_cells))

    # MEAS-CABLE (mode 6): entered length (VF solve), active=-1 marker skip, short sweep (f1==0).
    add(shape("cable_h4_entered_length", cable(length=2.5, vf=0.68, z0=75.0), start, stop, [6], points=401, cells=h4_cells, length=bits(2.5)))
    add(shape("cable_h4_no_marker", cable(length=3.0, z0=50.0), start, stop, [6], points=401, cells=h4_cells, active=-1))
    add(shape("cable_h4_short_no_zero", cable(length=0.05), start, 100 * mhz, [6], points=401, cells=h4_cells))

    # MEAS-RESONANCE (mode 7): three H4 cases reaching no-crossing with min |X| at index 0
    # ("Not found"), one interior-min |X| fallback (reports 1 entry), and f0==f1 crossings
    # rejected by sample_at's span == 0 check ("Not found" after 400 marker moves).
    add(shape("resonance_h4_off_band", antenna(), 30 * mhz, 40 * mhz, [7], points=401, cells=h4_cells))
    add(shape("resonance_h4_flat", constant(0.3 + 0.2j, 0.05 + 0j), mhz, 30 * mhz, [7], points=401, cells=h4_cells))
    add(shape("resonance_h4_cw", antenna(), 14 * mhz, 14 * mhz, [7], points=401, cells=h4_cells))
    add(shape("resonance_h4_no_crossing_interior", no_crossing_interior_dip(), 10 * mhz, 22 * mhz, [7], points=401, cells=h4_cells))
    add(shape("resonance_h4_cw_crossings", alternating_reactance(), 14 * mhz, 14 * mhz, [7], points=401, cells=h4_cells))
    return cases


# -- random cases ---------------------------------------------------------------

def _random_model(rng, f0, f1):
    middle = math.sqrt(max(f0, 1) * max(f1, 1))
    f = middle * math.exp(rng.uniform(-0.7, 0.7))
    c = math.exp(rng.uniform(math.log(1e-12), math.log(1e-8)))
    l = 1 / ((2 * math.pi * f) ** 2 * c)
    r = math.exp(rng.uniform(math.log(0.1), math.log(300)))
    q = math.exp(rng.uniform(0, 4))
    order = rng.randrange(1, 7)
    gain = math.exp(rng.uniform(-8, 0.5))
    length = math.exp(rng.uniform(math.log(0.02), math.log(60)))
    kind = rng.randrange(13)
    if kind == 0:
        return series_lc(r, l, c)
    if kind == 1:
        return shunt_lc(r, l, c)
    if kind == 2:
        cm = 1e-14
        return crystal(r, 1 / ((2 * math.pi * f) ** 2 * cm), cm, cm * rng.uniform(50, 500))
    if kind == 3:
        return bandpass(f, q, order, gain)
    if kind == 4:
        return lowpass(f, order, gain)
    if kind == 5:
        return highpass(f, order, gain)
    if kind == 6:
        return cable(length, rng.uniform(0.5, 1), rng.uniform(25, 120), short=rng.random() < 0.3)
    if kind == 7:
        return antenna(r, l, c)
    if kind == 8:
        return load(math.exp(rng.uniform(math.log(0.05), math.log(5000))),
                    rng.uniform(-1, 1) * math.exp(rng.uniform(0, math.log(8000))))
    if kind == 9:  # near the matched and one-element branches
        return load(rng.uniform(44, 57), rng.uniform(-60, 60) * rng.choice((0.01, 0.1, 1)))
    if kind == 11:
        return conductance_circle(rng)
    if kind == 10:
        return lambda _f: (complex(rng.uniform(-1.2, 1.2), rng.uniform(-1.2, 1.2)),
                           complex(rng.uniform(-1.2, 1.2), rng.uniform(-1.2, 1.2)))
    return None  # any bit pattern


def _random_data(rng, name, f0, f1, points):
    model = _random_model(rng, f0, f1)
    if model is None:
        def word():
            if rng.random() < 0.5:
                return rng.getrandbits(32)
            return bits(rng.choice((0.0, -0.0, 1.0, -1.0, 0.5, NAN, INF, -INF, 1e-45, 3e38)))
        return name, [[(word(), word()) for _ in range(points)] for _ in range(2)]
    data = sampled(model, f0, f1, points)
    noise = rng.choice((0.0, 0.0, 1e-6, 1e-3, 0.05))
    if noise:
        for channel in data:
            for i, pair in enumerate(channel):
                channel[i] = tuple(bits(struct.unpack("<f", struct.pack("<I", w))[0]
                                        + rng.gauss(0, noise)) for w in pair)
    if rng.random() < 0.1:
        for _ in range(rng.randrange(1, 12)):
            channel, i = rng.randrange(2), rng.randrange(points)
            data[channel][i] = (bits(rng.choice((NAN, INF, 0.0))), data[channel][i][1])
    return name, data


def random_case(rng, number):
    h4 = rng.random() < 0.3
    limit = 401 if h4 else 101
    points = rng.choice((limit, limit, rng.randrange(21, limit + 1), 21))
    f0 = int(math.exp(rng.uniform(math.log(50_000), math.log(1.4e9))))
    span = rng.choice((int(f0 * rng.uniform(0.001, 0.05)), int(f0 * rng.uniform(0.1, 3)),
                       int(1e9 * rng.random()), rng.randrange(0, 2 * points), 0))
    f1 = min(f0 + span, 2_700_000_000)
    data = _random_data(rng, "r%d" % number, f0, f1, points)
    markers = []
    for _ in range(8):
        index = rng.randrange(points)
        markers.append((index, frequency(f0, f1, points, index) if rng.random() < 0.95 else 0))
    ops = []
    for step in range(rng.randrange(2, 8)):
        choice = rng.random()
        if step == 0 or choice < 0.5:
            ops.append(("mode", rng.choice((1, 2, 3, 4, 5, 6, 7, 1, 2, 3, 4, 5, 6, 7, 0, 8, 200))))
        elif choice < 0.65:
            index = rng.randrange(points)
            ops += [("marker", index, frequency(f0, f1, points, index)), ("flag", 2)]
        elif choice < 0.8:
            name = "r%d_%d" % (number, sum(op[0] == "data" for op in ops) + 1)
            if sum(op[0] == "data" for op in ops) < 3:
                ops += [("data", *_random_data(rng, name, f0, f1, points)), ("flag", 1)]
        elif choice < 0.85:
            ops.append(("time", rng.randrange(2)))
        else:
            ops.append(("flag", rng.randrange(4)))
        if rng.random() < 0.2:
            ops.append(("draw", 32 * rng.randrange(10), 32 * rng.randrange(8)))
        ops.append(("prepare",))
        ops += [("draw", 0, 64), ("draw", 32 * rng.randrange(10), 32 * rng.randrange(8))]
    return dict(name="random%d" % number, h4=h4, points=points, f0=f0, f1=f1,
                time=int(rng.random() < 0.03),
                active=rng.choice((-1, 0, 0, 1, 2, 3, 4, 5, 6, 7)),
                vf=rng.choice((rng.randrange(1, 101), 70, 66, 0)),
                r=bits(rng.choice((50.0, 50.0, 25.0, 75.0, rng.uniform(0.1, 1000), 0.0, -10.0))),
                length=bits(rng.choice((0.0, 0.0, 0.0, rng.uniform(0.01, 100), -1.0))),
                markers=markers, data=data, ops=ops)


def random_cases(count, seed):
    rng = random.Random(seed)
    return [random_case(rng, i) for i in range(count)]
