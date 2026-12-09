"""Per-subject emulation drivers producing strictly well-formed candidates.

Each driver reads input columns from the parsed fixture rows, invokes the
target-compiled production Rust function under TargetEmu, and returns the
replacement tokens for OUTPUTS columns ONLY using canonical fixture.py forms.
"""

import struct
from pathlib import Path

LAYOUT_NAMES = [
    "config_t",
    "config_t.magic",
    "config_t._harmonic_freq_threshold",
    "config_t._IF_freq",
    "config_t._touch_cal",
    "config_t._vna_mode",
    "config_t._dac_value",
    "config_t._vbat_offset",
    "config_t._bandwidth",
    "config_t._lever_mode",
    "config_t._brightness",
    "config_t._lcd_palette",
    "config_t._serial_speed",
    "config_t._xtal_freq",
    "config_t._measure_r",
    "config_t._band_mode",
    "config_t._reserved",
    "config_t.checksum",
    "properties_t",
    "properties_t.magic",
    "properties_t._frequency0",
    "properties_t._frequency1",
    "properties_t._cal_frequency0",
    "properties_t._cal_frequency1",
    "properties_t._var_freq",
    "properties_t._mode",
    "properties_t._sweep_points",
    "properties_t._current_trace",
    "properties_t._active_marker",
    "properties_t._previous_marker",
    "properties_t._power",
    "properties_t._cal_power",
    "properties_t._measure",
    "properties_t._cal_sweep_points",
    "properties_t._cal_status",
    "properties_t._trace",
    "properties_t._markers",
    "properties_t._reserved",
    "properties_t._velocity_factor",
    "properties_t._electrical_delay",
    "properties_t._var_delay",
    "properties_t._s21_offset",
    "properties_t._portz",
    "properties_t._cal_load_r",
    "properties_t._reserved1",
    "properties_t._cal_data",
    "properties_t.checksum",
    "trace_t",
    "trace_t.enabled",
    "trace_t.type",
    "trace_t.channel",
    "trace_t.smith_format",
    "trace_t.scale",
    "trace_t.refpos",
    "marker_t",
    "marker_t.enabled",
    "marker_t.reserved",
    "marker_t.index",
    "marker_t.frequency",
]
LAYOUT_INDEX = {name: i for i, name in enumerate(LAYOUT_NAMES)}

CONST_NAMES = [
    "CONFIG_MAGIC",
    "PROPERTIES_MAGIC",
    "FLASH_START_ADDRESS",
    "FLASH_TOTAL_SIZE",
    "FLASH_PAGESIZE",
    "SAVEAREA_MAX",
    "SAVE_CONFIG_SIZE",
    "SAVE_PROP_CONFIG_SIZE",
    "SAVE_FULL_AREA_SIZE",
    "SAVE_CONFIG_ADDR",
    "SAVE_PROP_CONFIG_ADDR",
    "SWEEP_POINTS_MAX",
    "TRACES_MAX",
    "MARKERS_MAX",
    "CAL_TYPE_COUNT",
    "AUDIO_ADC_FREQ",
    "AUDIO_SAMPLES_COUNT",
    "AUDIO_BUFFER_LEN",
    "FREQUENCY_OFFSET",
    "CALSTAT_APPLY",
    "TRC_LOGMAG",
    "TRC_PHASE",
    "TRC_SMITH",
]
CONST_INDEX = {name: i for i, name in enumerate(CONST_NAMES)}

SLOT0_FIELD_SPECS = {
    "_frequency0": (0, "u32"),
    "_frequency1": (1, "u32"),
    "_sweep_points": (2, "u32"),
    "_power": (3, "u32"),
    "_cal_status": (4, "u32"),
    "_markers[0].index": (33, "u32"),
    "_markers[0].frequency": (34, "u32"),
    "_electrical_delay[0]": (35, "f32"),
    "_electrical_delay[1]": (36, "f32"),
    "_s21_offset": (37, "f32"),
}
for _t in range(4):
    SLOT0_FIELD_SPECS[f"_trace[{_t}].enabled"] = (5 + _t * 5 + 0, "u32")
    SLOT0_FIELD_SPECS[f"_trace[{_t}].type"] = (5 + _t * 5 + 1, "u32")
    SLOT0_FIELD_SPECS[f"_trace[{_t}].channel"] = (5 + _t * 5 + 2, "u32")
    SLOT0_FIELD_SPECS[f"_trace[{_t}].scale"] = (5 + _t * 5 + 3, "f32")
    SLOT0_FIELD_SPECS[f"_trace[{_t}].refpos"] = (5 + _t * 5 + 4, "f32")
for _m in range(8):
    SLOT0_FIELD_SPECS[f"_markers[{_m}].enabled"] = (25 + _m, "u32")

CONFIG_FIELD_SPECS = {
    "_bandwidth": (0, "u32"),
    "_xtal_freq": (1, "u32"),
    "_harmonic_freq_threshold": (2, "u32"),
    "_IF_freq": (3, "i32"),
}

STATE_STR = {0: "valid", 1: "erased", 2: "invalid"}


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


def validate_candidate_strict(fixture_path, candidate_path, fixture_mod):
    """Enforce strict well-formedness (exact fixture header + canonical tokens)."""
    import re

    hex8 = re.compile(r"^0x[0-9a-f]{8}$")
    hex16 = re.compile(r"^0x[0-9a-f]{16}$")
    int_re = re.compile(r"^-?[0-9]+$")
    bounds = {
        "u32": (0, 2**32 - 1),
        "i32": (-(2**31), 2**31 - 1),
        "i64": (-(2**63), 2**63 - 1),
        "u64": (0, 2**64 - 1),
        "i16": (-(2**15), 2**15 - 1),
    }
    fx_hdr = [l for l in Path(fixture_path).read_text(encoding="utf-8").splitlines() if l.startswith("#")]
    cd_lines = Path(candidate_path).read_text(encoding="utf-8").splitlines()
    cd_hdr = [l for l in cd_lines if l.startswith("#")]
    if cd_hdr != fx_hdr:
        raise RuntimeError(f"strict candidate check failed: header mismatch in {candidate_path}")
    header, columns, rows = fixture_mod.parse(str(candidate_path))
    if len(rows) != int(header["rows"]):
        raise RuntimeError(f"strict candidate check failed: row count {len(rows)} != {header['rows']}")
    for r_i, row in enumerate(rows):
        vals = fixture_mod.split_row(columns, row)
        for name, typ in columns:
            base = typ.split("[", 1)[0]
            items = vals[name] if isinstance(vals[name], list) else [vals[name]]
            for tok in items:
                if base in bounds:
                    if not int_re.match(tok):
                        raise RuntimeError(f"{candidate_path} row {r_i} {name}: bad int {tok!r}")
                    lo, hi = bounds[base]
                    if not (lo <= int(tok, 10) <= hi):
                        raise RuntimeError(f"{candidate_path} row {r_i} {name}: out of range {tok!r}")
                elif base in ("x32", "f32"):
                    if not hex8.match(tok):
                        raise RuntimeError(f"{candidate_path} row {r_i} {name}: bad {base} {tok!r}")
                elif base in ("x64", "f64"):
                    if not hex16.match(tok):
                        raise RuntimeError(f"{candidate_path} row {r_i} {name}: bad {base} {tok!r}")
                elif base == "bytes":
                    if tok != "-" and (len(tok) % 2 != 0 or any(c not in "0123456789abcdef" for c in tok)):
                        raise RuntimeError(f"{candidate_path} row {r_i} {name}: bad bytes {tok!r}")
                elif base != "str" or not tok:
                    raise RuntimeError(f"{candidate_path} row {r_i} {name}: bad {typ} {tok!r}")


def _storage_sizes(emu):
    emu.scratch_reset()
    out_addr = emu.alloc(12, align=4)
    emu.call("emu_storage_sizes", args=[("ptr", out_addr)], outputs=[(out_addr, 12)])
    return struct.unpack("<3I", emu.read(out_addr, 12))


def _shim_entries(emu, mapping):
    return None if emu.is_linked_elf else mapping


def run_storage_checksum(emu, columns, raw_rows, split_row_fn, **_kw):
    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        init = int(v["init"], 16)
        byte_len = int(v["len"], 10)
        word_count = (byte_len + 3) // 4
        data = b"" if v["data"] == "-" else bytes.fromhex(v["data"])
        if len(data) != word_count * 4:
            raise ValueError(f"checksum row data length {len(data)} != {word_count * 4}")
        emu.scratch_reset()
        ptr = 4 if word_count == 0 else emu.alloc(data, align=4)
        got = emu.call(
            "emu_checksum_step",
            args=[("u32", init), ("ptr", ptr), ("u32", word_count)],
            result="u32",
            entries=_shim_entries(emu, {"8vna_core7storage13checksum_step": 1}),
        )
        results.append({"checksum": tok_x32(got)})
    return results


def run_storage_layout(emu, columns, raw_rows, split_row_fn, target, **_kw):
    board_id = 0 if target == "F072" else 1
    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        idx = LAYOUT_INDEX[v["name"]]
        emu.scratch_reset()
        out_addr = emu.alloc(8, align=4)
        ok = emu.call(
            "emu_layout_entry",
            args=[("u32", board_id), ("u32", idx), ("ptr", out_addr)],
            result="u32",
            outputs=[(out_addr, 8)],
        )
        if ok != 1:
            raise RuntimeError(f"emu_layout_entry failed for {v['name']}")
        off, sz = struct.unpack("<2I", emu.read(out_addr, 8))
        results.append({"offset": str(off), "size": str(sz)})
    return results


def run_storage_constants(emu, columns, raw_rows, split_row_fn, target, math_emu=None, **_kw):
    board_id = 0 if target == "F072" else 1
    _props_sz, _cfg_sz, app_sz = _storage_sizes(emu)
    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        idx = CONST_INDEX[v["name"]]
        if v["name"] == "AUDIO_ADC_FREQ" and math_emu is not None:
            # Read production vna_core::dsp::AUDIO_ADC_FREQ directly when math-dsp ELF is loaded.
            math_emu.scratch_reset()
            val = math_emu.call("emu_dsp_audio_adc_freq", args=[], result="u32")
            results.append({"value": tok_x32(val)})
            continue
        emu.scratch_reset()
        app_addr = emu.alloc(bytes(app_sz), align=8)
        out_addr = emu.alloc(4, align=4)
        ok = emu.call(
            "emu_constant",
            args=[("u32", board_id), ("u32", idx), ("ptr", app_addr), ("ptr", out_addr)],
            result="u32",
            writable=[(app_addr, app_sz)],
            outputs=[(out_addr, 4)],
        )
        if ok != 1:
            raise RuntimeError(f"emu_constant failed for {v['name']}")
        (val,) = struct.unpack("<I", emu.read(out_addr, 4))
        results.append({"value": tok_x32(val)})
    return results


def run_storage_device(emu, columns, raw_rows, split_row_fn, fixtures_dir, **_kw):
    props_sz, cfg_sz, _app_sz = _storage_sizes(emu)
    flash_bytes = (Path(fixtures_dir) / "device/F072/storage-area.bin").read_bytes()
    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        region = v["region"]
        emu.scratch_reset()
        img_addr = emu.alloc(flash_bytes, align=4)
        ck_addr = emu.alloc(4, align=4)
        if region == "config":
            cfg_addr = emu.alloc(bytes(cfg_sz), align=4)
            st = emu.call(
                "emu_device_check_config",
                args=[("ptr", img_addr), ("u32", len(flash_bytes)), ("ptr", cfg_addr), ("ptr", ck_addr)],
                result="u32",
                writable=[(cfg_addr, cfg_sz)],
                outputs=[(ck_addr, 4)],
                entries=_shim_entries(emu, {"8vna_core7storage6recall": 1, "region_payload_checksum": 1}),
            )
        elif region.startswith("slot"):
            slot = int(region[4:], 10)
            props_addr = emu.alloc(bytes(props_sz), align=4)
            st = emu.call(
                "emu_device_check_slot",
                args=[
                    ("ptr", img_addr),
                    ("u32", len(flash_bytes)),
                    ("u32", slot),
                    ("ptr", props_addr),
                    ("ptr", ck_addr),
                ],
                result="u32",
                writable=[(props_addr, props_sz)],
                outputs=[(ck_addr, 4)],
                entries=_shim_entries(emu, {"8vna_core7storage6recall": 1, "region_payload_checksum": 1}),
            )
        else:
            raise ValueError(f"unknown device region: {region}")
        (ck,) = struct.unpack("<I", emu.read(ck_addr, 4))
        results.append({"computed_checksum": tok_x32(ck), "state": STATE_STR[st]})
    return results


def run_storage_device_fields(emu, columns, raw_rows, split_row_fn, fixtures_dir, **_kw):
    props_sz, cfg_sz, _app_sz = _storage_sizes(emu)
    flash_bytes = (Path(fixtures_dir) / "device/F072/storage-area.bin").read_bytes()
    emu.scratch_reset()
    img_addr = emu.alloc(flash_bytes, align=4)
    props_addr = emu.alloc(bytes(props_sz), align=4)
    cfg_addr = emu.alloc(bytes(cfg_sz), align=4)
    ck_addr = emu.alloc(4, align=4)
    st0 = emu.call(
        "emu_device_check_slot",
        args=[("ptr", img_addr), ("u32", len(flash_bytes)), ("u32", 0), ("ptr", props_addr), ("ptr", ck_addr)],
        result="u32",
        outputs=[(props_addr, props_sz), (ck_addr, 4)],
        entries=_shim_entries(
            emu,
            {
                "8vna_core7storage6recall": 1,
                "region_payload_checksum": 1,
                "8vna_core7storage13checksum_step": 2,
            },
        ),
    )
    stc = emu.call(
        "emu_device_check_config",
        args=[("ptr", img_addr), ("u32", len(flash_bytes)), ("ptr", cfg_addr), ("ptr", ck_addr)],
        result="u32",
        outputs=[(cfg_addr, cfg_sz), (ck_addr, 4)],
        entries=_shim_entries(
            emu,
            {
                "8vna_core7storage6recall": 1,
                "region_payload_checksum": 1,
                "8vna_core7storage13checksum_step": 2,
            },
        ),
    )
    if st0 != 0 or stc != 0:
        raise RuntimeError(f"device recall failed: slot0={st0}, config={stc}")

    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        region, field = v["region"], v["field"]
        if region == "slot0":
            idx, fmt = SLOT0_FIELD_SPECS[field]
            val = emu.call(
                "emu_device_read_slot0_field",
                args=[("ptr", props_addr), ("u32", idx)],
                result="u32",
            )
        elif region == "config":
            idx, fmt = CONFIG_FIELD_SPECS[field]
            val = emu.call(
                "emu_device_read_config_field",
                args=[("ptr", cfg_addr), ("u32", idx)],
                result="u32",
            )
        else:
            raise ValueError(f"unknown device_fields region: {region}")
        if fmt == "f32":
            tok = tok_f32(val)
        elif fmt == "i32":
            tok = str(struct.unpack("<i", struct.pack("<I", val))[0])
        else:
            tok = str(val)
        results.append({"stored": tok})
    return results


def run_dsp_table(emu, columns, raw_rows, split_row_fn, **_kw):
    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        offset = int(v["offset"], 10)
        emu.scratch_reset()
        out_addr = emu.alloc(192, align=4)
        emu.call(
            "emu_dsp_table",
            args=[("u32", offset & 0xFFFFFFFF), ("ptr", out_addr)],
            outputs=[(out_addr, 192)],
            entries=_shim_entries(emu, {"8vna_core4math4trig7sincosf": 48}),
        )
        vals = struct.unpack("<96h", emu.read(out_addr, 192))
        results.append({"table": [str(x) for x in vals]})
    return results


def run_dsp_accumulate(
    emu, columns, raw_rows, split_row_fn, target, use_f303_on_f072=False, **_kw
):
    use_f303 = (target == "F303") or use_f303_on_f072
    acc_size = 32 if use_f303 else 16
    reset_sym = "emu_f303_acc_reset" if use_f303 else "emu_f072_acc_reset"
    proc_sym = "emu_f303_acc_process" if use_f303 else "emu_f072_acc_process"
    if use_f303_on_f072:
        read_sym, read_size = "emu_f303_acc_read_f32", 16
    elif use_f303:
        read_sym, read_size = "emu_f303_acc_read", 32
    else:
        read_sym, read_size = "emu_f072_acc_read", 16

    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        offset = int(v["offset"], 10)
        repeat = int(v["repeat"], 10)
        nblocks = int(v["nblocks"], 10)
        samples = [int(x, 10) for x in v["samples"]]

        emu.scratch_reset()
        table_addr = emu.alloc(192, align=4)
        acc_addr = emu.alloc(acc_size, align=8)
        out_addr = emu.alloc(read_size, align=8)
        block_addrs = []
        for k in range(nblocks):
            blk = struct.pack("<96h", *samples[96 * k : 96 * (k + 1)])
            block_addrs.append(emu.alloc(blk, align=4))

        emu.call(
            "emu_dsp_table",
            args=[("u32", offset & 0xFFFFFFFF), ("ptr", table_addr)],
            outputs=[(table_addr, 192)],
            entries=_shim_entries(emu, {"8vna_core4math4trig7sincosf": 48}),
        )
        emu.call(
            reset_sym,
            args=[("ptr", acc_addr)],
            outputs=[(acc_addr, acc_size)],
        )
        proc_entries = (
            None
            if use_f303
            else _shim_entries(
                emu,
                {
                    "8vna_core3dsp11accumulator14correlate_f072": 2,
                    "__aeabi_i2f": 4,
                    "__aeabi_fadd": 4,
                },
            )
        )
        for _ in range(repeat):
            for blk_addr in block_addrs:
                emu.call(
                    proc_sym,
                    args=[("ptr", acc_addr), ("ptr", table_addr), ("ptr", blk_addr)],
                    writable=[(acc_addr, acc_size)],
                    entries=proc_entries,
                )
        emu.call(
            read_sym,
            args=[("ptr", acc_addr), ("ptr", out_addr)],
            outputs=[(out_addr, read_size)],
        )
        raw = emu.read(out_addr, read_size)
        if target == "F072":
            words = struct.unpack("<4I", raw)
            results.append({"acc": [tok_f32(w) for w in words]})
        else:
            vals = struct.unpack("<4q", raw)
            results.append({"acc": [str(x) for x in vals]})
    return results


def run_dsp_gamma(emu, columns, raw_rows, split_row_fn, target, **_kw):
    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        emu.scratch_reset()
        if target == "F072":
            a = [int(x, 16) for x in v["acc"]]
            re_bits, im_bits = emu.call(
                "emu_gamma_f072",
                args=[("f32", a[0]), ("f32", a[1]), ("f32", a[2]), ("f32", a[3])],
                result="f32x2",
                entries=_shim_entries(emu, {"8vna_core3dsp11accumulator5gamma": 1}),
            )
        else:
            a = [int(x, 10) for x in v["acc"]]
            sums_addr = emu.alloc(struct.pack("<4q", *a), align=8)
            re_bits, im_bits = emu.call(
                "emu_gamma_f303",
                args=[("ptr", sums_addr)],
                result="f32x2",
                entries=_shim_entries(
                    emu,
                    {
                        "__aeabi_l2f": 4,
                        "8vna_core3dsp11accumulator5gamma": 1,
                    },
                ),
            )
        results.append({"gamma": [tok_f32(re_bits), tok_f32(im_bits)]})
    return results


def run_math_sincos(emu, columns, raw_rows, split_row_fn, abi_override=None, **_kw):
    results = []
    for raw_row in raw_rows:
        v = split_row_fn(columns, raw_row)
        angle_bits = int(v["angle"], 16)
        emu.scratch_reset()
        s_bits, c_bits = emu.call(
            "emu_sincosf",
            args=[("f32", angle_bits)],
            result="f32x2",
            abi_override=abi_override,
            entries=_shim_entries(emu, {"8vna_core4math4trig7sincosf": 1}),
        )
        results.append({"sin": tok_f32(s_bits), "cos": tok_f32(c_bits)})
    return results


# Complete T02 milestone-1 + constants + device subject catalog.
SUBJECTS = {
    "storage.checksum": {
        "group": "storage",
        "fixtures": {"F072": "storage/checksum.vec", "F303": "storage/checksum.vec"},
        "symbols": ["emu_checksum_step"],
        "outputs": ("checksum",),
        "driver": run_storage_checksum,
    },
    "storage.layout": {
        "group": "storage",
        "fixtures": {
            "F072": "storage/layout-F072.vec",
            "F303": "storage/layout-F303.vec",
        },
        "symbols": ["emu_layout_entry"],
        "outputs": ("offset", "size"),
        "driver": run_storage_layout,
    },
    "storage.constants": {
        "group": "storage",
        "fixtures": {
            "F072": "storage/constants-F072.vec",
            "F303": "storage/constants-F303.vec",
        },
        "symbols": ["emu_storage_sizes", "emu_constant"],
        "outputs": ("value",),
        "driver": run_storage_constants,
    },
    "storage.device": {
        "group": "storage",
        "fixtures": {"F072": "storage/device-F072.vec"},
        "symbols": [
            "emu_storage_sizes",
            "emu_device_check_slot",
            "emu_device_check_config",
        ],
        "outputs": ("computed_checksum", "state"),
        "driver": run_storage_device,
    },
    "storage.device_fields": {
        "group": "storage",
        "fixtures": {"F072": "storage/device-F072-fields.vec"},
        "symbols": [
            "emu_storage_sizes",
            "emu_device_check_slot",
            "emu_device_check_config",
            "emu_device_read_slot0_field",
            "emu_device_read_config_field",
        ],
        "outputs": ("stored",),
        "driver": run_storage_device_fields,
    },
    "dsp.table": {
        "group": "math-dsp",
        "fixtures": {"F072": "dsp/table-F072.vec", "F303": "dsp/table-F303.vec"},
        "symbols": ["emu_dsp_table"],
        "outputs": ("table",),
        "driver": run_dsp_table,
    },
    "dsp.accumulate": {
        "group": "math-dsp",
        "fixtures": {
            "F072": "dsp/accumulate-F072.vec",
            "F303": "dsp/accumulate-F303.vec",
        },
        "symbols": [
            "emu_dsp_table",
            "emu_f072_acc_reset",
            "emu_f072_acc_process",
            "emu_f072_acc_read",
            "emu_f303_acc_reset",
            "emu_f303_acc_process",
            "emu_f303_acc_read",
            "emu_f303_acc_read_f32",
        ],
        "outputs": ("acc",),
        "driver": run_dsp_accumulate,
    },
    "dsp.gamma": {
        "group": "math-dsp",
        "fixtures": {"F072": "dsp/gamma-F072.vec", "F303": "dsp/gamma-F303.vec"},
        "symbols": ["emu_gamma_f072", "emu_gamma_f303"],
        "outputs": ("gamma",),
        "driver": run_dsp_gamma,
    },
    "math.sincos": {
        "group": "math-dsp",
        "fixtures": {
            "F072": "math/sincos-F072.vec",
            "F303": "math/sincos-F303.vec",
        },
        "symbols": ["emu_sincosf"],
        "outputs": ("sin", "cos"),
        "driver": run_math_sincos,
    },
}
