"""Fixture text format (nanovna-fixture 1), deterministic generator, helpers.

A fixture file is UTF-8 text with LF line ends.  It starts with the format
line and six header lines in this order, then optional note lines, then one
row per line: tokens separated by single spaces, no blank lines, a final LF.
parse() rejects anything else (FormatError, with the line number).  The header
names the subject, target, governing oracle, seed and the typed columns:

    # nanovna-fixture 1
    # subject: dsp.gamma
    # target: F072
    # oracle: arm-image
    # seed: 0x00000000000000a1
    # columns: class:str acc_samp_s:f32 ... gamma0:f32 gamma1:f32
    # rows: 1234

Column types (token grammar enforced by verify.check_type):
    str      printable ASCII without whitespace
    u32 i32 i64 u64 i16   decimal integer, no sign on zero, no leading zeros
    x32 x64  unsigned integer: 0x + exactly 8 (x64: 16) lowercase hex digits
    f32      IEEE-754 binary32, the bit pattern as 0x + 8 lowercase hex digits
    f64      IEEE-754 binary64, the bit pattern as 0x + 16 lowercase hex digits
    bytes    raw bytes as lowercase hex without prefix ("-" when empty)
    T[N]     N tokens of type T; N is a number or the name of an earlier
             column, optionally multiplied by a number (i16[96*nblocks])
"""

import hashlib
import os
import re
import struct

FORMAT = "nanovna-fixture 1"
HEADER_KEYS = ("subject", "target", "oracle", "seed", "columns", "rows")
_COLUMN = re.compile(r"[a-z_][a-z0-9_]*:[a-z][a-z0-9]*(?:\[[a-z0-9_*]+\])?")
_COUNT = re.compile(r"0|[1-9][0-9]{0,6}")


class FormatError(ValueError):
    """A fixture or candidate file that does not follow the format."""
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


def parse(path, what="fixture"):
    """Read a fixture file strictly: returns (header dict, column specs, rows of tokens).

    The layout must be exactly the one Fixture.text() writes.  Header values
    are kept as text; notes are collected under header["note"]."""
    try:
        with open(path, "rb") as fh:
            data = fh.read()
    except OSError as exc:
        raise FormatError(f"{what} {path}: cannot read ({exc.strerror})") from None
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        raise FormatError(f"{what} {path}: not UTF-8 text") from None
    return parse_text(text, f"{what} {path}")


def parse_text(text, where="fixture"):
    if not text:
        raise FormatError(f"{where}: empty file")
    if not text.endswith("\n"):
        raise FormatError(f"{where}: the last line does not end with a newline")
    lines = text[:-1].split("\n")
    if lines[0] != f"# {FORMAT}":
        raise FormatError(f"{where}: line 1 is {lines[0][:60]!r}, expected '# {FORMAT}'")
    header, n = {}, 1
    for key in HEADER_KEYS:
        prefix = f"# {key}: "
        if n >= len(lines) or not lines[n].startswith(prefix):
            got = repr(lines[n][:60]) if n < len(lines) else "the end of the file"
            raise FormatError(f"{where}: line {n + 1} is {got}, expected '{prefix}...'")
        header[key] = lines[n][len(prefix):]
        n += 1
    notes = []
    while n < len(lines) and lines[n].startswith("# note: "):
        notes.append(lines[n][len("# note: "):])
        n += 1
    if notes:
        header["note"] = notes
    columns = parse_columns(header["columns"], where)
    rows = []
    for k in range(n, len(lines)):
        line = lines[k]
        if not line.strip():
            raise FormatError(f"{where}: line {k + 1} is blank")
        if line.startswith("#"):
            raise FormatError(f"{where}: line {k + 1}: header or comment line among the rows")
        if line != " ".join(line.split()):
            raise FormatError(f"{where}: line {k + 1}: tokens must be separated by single spaces")
        rows.append(line.split(" "))
    if not _COUNT.fullmatch(header["rows"]):
        raise FormatError(f"{where}: the rows header {header['rows']!r} is not a count")
    if int(header["rows"]) != len(rows):
        raise FormatError(f"{where}: the rows header says {header['rows']}, the file has {len(rows)} rows")
    return header, columns, rows


def parse_columns(spec, where="fixture"):
    columns = []
    for tok in spec.split(" "):
        if not _COLUMN.fullmatch(tok):
            raise FormatError(f"{where}: bad column specification {tok!r}")
        name, typ = tok.split(":", 1)
        if any(name == c[0] for c in columns):
            raise FormatError(f"{where}: column {name} appears twice")
        columns.append([name, typ])
    return columns


def split_row(columns, tokens):
    """Map one row onto its columns; array columns become lists of tokens.
    Raises FormatError when the row has the wrong number of tokens or an
    array count refers to a value that is not a small count."""
    out, i = {}, 0
    for name, typ in columns:
        if "[" in typ:
            count = typ[:-1].split("[", 1)[1]
            n = 1
            for part in count.split("*"):
                ref = part if _COUNT.fullmatch(part) else out.get(part)
                if not isinstance(ref, str) or not _COUNT.fullmatch(ref):
                    raise FormatError(f"column {name}: count {part} = {ref!r} is not a count")
                n *= int(ref)
            if i + n > len(tokens):
                raise FormatError(f"row has {len(tokens)} tokens, column {name} needs {i + n}")
            out[name] = tokens[i:i + n]
            i += n
        else:
            if i >= len(tokens):
                raise FormatError(f"row has {len(tokens)} tokens, column {name} is missing")
            out[name] = tokens[i]
            i += 1
    if i != len(tokens):
        raise FormatError(f"row has {len(tokens)} tokens, the columns take {i}")
    return out
