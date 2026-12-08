"""Per-subject emulation drivers producing strictly well-formed candidates.

Each driver reads input columns from the parsed fixture rows, invokes the
target-compiled production Rust function under TargetEmu, and returns the
replacement tokens for OUTPUTS columns ONLY using canonical fixture.py forms.
"""

import struct


def tok_x32(v):
    return f"0x{v & 0xFFFFFFFF:08x}"


def tok_f32(bits):
    return f"0x{bits & 0xFFFFFFFF:08x}"


def replace_outputs(columns, raw_rows, split_row_fn, output_cols, computed_rows):
    """Build candidate rows keeping every non-output column token verbatim."""
    out_set = set(output_cols)
    out_rows = []
    for raw_row, comp in zip(raw_rows, computed_rows):
        vals = split_row_fn(columns, raw_row)
        tokens = []
        idx = 0
        for col, _typ in columns:
            val = vals[col]
            n = len(val) if isinstance(val, list) else 1
            if col in out_set:
                rep = comp[col]
                if isinstance(rep, (list, tuple)):
                    tokens.extend(str(x) for x in rep)
                else:
                    tokens.append(str(rep))
            else:
                tokens.extend(raw_row[idx : idx + n])
            idx += n
        out_rows.append(" ".join(tokens))
    return out_rows


def write_candidate(fixture_path, candidate_path, candidate_data_lines):
    """Copy fixture header lines verbatim and emit candidate data rows."""
    header_lines = []
    with open(fixture_path, encoding="utf-8") as fh:
        for line in fh:
            if line.startswith("#"):
                header_lines.append(line.rstrip("\n"))
    candidate_path.parent.mkdir(parents=True, exist_ok=True)
    text = "\n".join(header_lines + candidate_data_lines) + "\n"
    candidate_path.write_text(text, encoding="utf-8")


def run_storage_checksum(emu, columns, raw_rows, split_row_fn):
    """Drive vna_core::storage::checksum_step via emu_checksum_step."""
    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        init = int(v["init"], 16)
        byte_len = int(v["len"], 10)
        word_count = (byte_len + 3) // 4
        data = b"" if v["data"] == "-" else bytes.fromhex(v["data"])
        if len(data) != word_count * 4:
            raise ValueError(
                f"checksum row data length {len(data)} != ceil({byte_len}/4)*4"
            )
        emu.scratch_reset()
        if word_count == 0:
            ptr = 4  # aligned non-null sentinel; slice is empty (&[])
        else:
            ptr = emu.alloc(data, align=4)
        got = emu.call(
            "emu_checksum_step",
            args=[("u32", init), ("ptr", ptr), ("u32", word_count)],
            result="u32",
            writable=(),
        )
        results.append({"checksum": tok_x32(got)})
    return results


# Subject catalog: fixture relative paths, shim feature group, required symbols,
# and driver function.
SUBJECTS = {
    "storage.checksum": {
        "group": "storage",
        "fixtures": {
            "F072": "storage/checksum.vec",
            "F303": "storage/checksum.vec",
        },
        "symbols": ["emu_checksum_step"],
        "outputs": ("checksum",),
        "driver": run_storage_checksum,
    },
}
