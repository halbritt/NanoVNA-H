"""Fixture text format (nanovna-fixture 1), deterministic generator, helpers.

A fixture file is UTF-8 text.  Lines starting with '#' are header or comment
lines; every other line is one row of whitespace-separated tokens.  The header
names the subject, target, governing oracle, seed and the typed columns:

    # nanovna-fixture 1
    # subject: dsp.gamma
    # target: F072
    # oracle: arm-image
    # seed: 0x00000000000000a1
    # columns: class:str acc_samp_s:f32 ... gamma0:f32 gamma1:f32
    # rows: 1234

Column types:
    str      token without whitespace
    u32 i32 i64 u64 i16   decimal integer
    x32 x64  unsigned integer in hexadecimal with 0x prefix
    f32      IEEE-754 binary32, the bit pattern as 0x + 8 hex digits
    f64      IEEE-754 binary64, the bit pattern as 0x + 16 hex digits
    bytes    raw bytes as lowercase hex without prefix ("-" when empty)
    T[N]     N tokens of type T; N is a number or the name of an earlier
             column, optionally multiplied by a number (i16[96*nblocks])
"""

import hashlib
import os
import struct

FORMAT = "nanovna-fixture 1"
MASK64 = (1 << 64) - 1


class SplitMix64:
    """SplitMix64 (Steele, Lea, Flood 2014).  The input generator for every
    fixture; simple enough to re-implement in a Rust test when needed."""

    def __init__(self, seed):
        self.state = seed & MASK64

    def next(self):
        self.state = (self.state + 0x9E3779B97F4A7C15) & MASK64
        z = self.state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
        return z ^ (z >> 31)

    def below(self, n):
        """Uniform integer in [0, n) (rejection sampling, no modulo bias)."""
        if n <= 0:
            raise ValueError(n)
        limit = (1 << 64) - ((1 << 64) % n)
        while True:
            v = self.next()
            if v < limit:
                return v % n

    def between(self, lo, hi):
        return lo + self.below(hi - lo + 1)

    def i16(self):
        return ((self.next() >> 48) ^ 0x8000) - 0x8000

    def choice(self, seq):
        return seq[self.below(len(seq))]


def f32_bits(x):
    return struct.unpack("<I", struct.pack("<f", x))[0]


def f32_value(bits):
    return struct.unpack("<f", struct.pack("<I", bits & 0xFFFFFFFF))[0]


def f64_bits(x):
    return struct.unpack("<Q", struct.pack("<d", x))[0]


def tok_f32(bits):
    return "0x%08x" % (bits & 0xFFFFFFFF)


def tok_f64(x):
    return "0x%016x" % f64_bits(x)


def tok_x32(v):
    return "0x%08x" % (v & 0xFFFFFFFF)


def tok_x64(v):
    return "0x%016x" % (v & MASK64)


def tok_bytes(b):
    return b.hex() if b else "-"


class Fixture:
    """Collects rows and writes one fixture file deterministically."""

    def __init__(self, relpath, subject, target, oracle, seed, columns, notes=()):
        self.relpath = relpath
        self.subject = subject
        self.target = target
        self.oracle = oracle
        self.seed = seed
        self.columns = columns
        self.notes = list(notes)
        self.rows = []

    def add(self, *tokens):
        flat = []
        for t in tokens:
            if isinstance(t, (list, tuple)):
                flat.extend(str(x) for x in t)
            else:
                flat.append(str(t))
        for tok in flat:
            if not tok or any(c.isspace() for c in tok):
                raise ValueError(f"{self.relpath}: bad token {tok!r}")
        self.rows.append(" ".join(flat))

    def text(self):
        head = [f"# {FORMAT}",
                f"# subject: {self.subject}",
                f"# target: {self.target}",
                f"# oracle: {self.oracle}",
                "# seed: " + ("none" if self.seed is None else tok_x64(self.seed)),
                "# columns: " + " ".join(self.columns),
                f"# rows: {len(self.rows)}"]
        head += [f"# note: {n}" for n in self.notes]
        return "\n".join(head + self.rows) + "\n"

    def write(self, root):
        path = os.path.join(root, self.relpath)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        data = self.text().encode("utf-8")
        with open(path, "wb") as fh:
            fh.write(data)
        return {"path": self.relpath, "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data),
                "subject": self.subject, "target": self.target, "oracle": self.oracle,
                "seed": None if self.seed is None else tok_x64(self.seed), "rows": len(self.rows)}


def write_binary(root, relpath, data, subject, target, oracle, source):
    path = os.path.join(root, relpath)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as fh:
        fh.write(data)
    return {"path": relpath, "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data),
            "subject": subject, "target": target, "oracle": oracle, "seed": None, "source": source}


def parse(path):
    """Read a fixture file: returns (header dict, column specs, rows of tokens)."""
    header, rows = {}, []
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            line = line.rstrip("\n")
            if line.startswith("#"):
                body = line[1:].strip()
                if ":" in body:
                    k, v = body.split(":", 1)
                    if k.strip() == "note":
                        header.setdefault("note", []).append(v.strip())
                    else:
                        header[k.strip()] = v.strip()
                continue
            if line:
                rows.append(line.split())
    columns = [c.split(":", 1) for c in header["columns"].split()]
    return header, columns, rows


def split_row(columns, tokens):
    """Map one row onto its columns; array columns become lists of tokens."""
    out, i = {}, 0
    for name, typ in columns:
        if "[" in typ:
            _base, count = typ[:-1].split("[")
            n = 1
            for part in count.split("*"):
                n *= int(part) if part.isdigit() else int(out[part])
            out[name] = tokens[i:i + n]
            i += n
        else:
            out[name] = tokens[i]
            i += 1
    if i != len(tokens):
        raise ValueError(f"row has {len(tokens)} tokens, columns consume {i}")
    return out
