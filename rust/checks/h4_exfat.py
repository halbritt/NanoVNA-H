"""Exercise a production H4 linked exFAT/LFN save, close, remount, list, and read check."""

import argparse
from collections import deque
import math
import os
from pathlib import Path
import struct
import subprocess
from tempfile import TemporaryDirectory

from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
from unicorn import arm_const as reg

from boot import FLASH, RTC, TIMER, elapse_sleep, run
from boundary import I2c
from instrument_modal import VERSION
from spi_model import SdCard, SpiDma

ROOT = Path(__file__).resolve().parents[1]
RTC_DATE_BCD = 0x261209
RTC_TIME_BCD = 0x163044
# 2026-12-09 16:30:44 in MS-DOS/FAT packed timestamp format ((2026-1980)<<25 | ... | 44>>1).
EXPECTED_FATTIME = ((2026 - 1980) << 25) | (12 << 21) | (9 << 16) | (16 << 11) | (30 << 5) | (44 >> 1)
SWEEP_START_HZ = 10_000_000
SWEEP_STOP_HZ = 22_000_000
SWEEP_POINTS = 121
# Three cycles over 48 samples @ 192 kHz = 12 kHz IF, yielding non-zero Re and Im S11.
AUDIO_BLOCK = [
    (
        int(round(12000 * math.cos(2 * math.pi * 3 * k / 48))),
        int(round(6000 * math.cos(2 * math.pi * 3 * k / 48) - 3000 * math.sin(2 * math.pi * 3 * k / 48))),
    )
    for k in range(48)
]
KEYPAD_STEM = b"H4_EXFAT-LFN_121PT"
MANUAL_LFN = b"H4_EXFAT-LFN_121PT.s1p"
AUTO_LFN = b"VNA_261209_163044.s1p"
TEXT_KEYS = b"1234567890QWERTYUIOPASDFGHJKL_-ZXCVBNM\x1a\x16"


class ExfatSdCard(SdCard):
    """SDHC SPI card model supporting single/multi-block transfers and fault injection."""

    def __init__(self, media, *, fail_write_after=None, fail_read_after=None):
        super().__init__(media)
        self.fail_write_after = fail_write_after
        self.fail_read_after = fail_read_after
        self.multi_read = None
        self.multi_write = False
        self.cmd18_reads = 0
        self.cmd25_writes = 0

    def _csd_bytes(self):
        sectors = len(self.media) // 512
        c_size = sectors // 1024 - 1
        assert (c_size + 1) * 1024 == sectors and 0 <= c_size < (1 << 22)
        csd = bytearray(16)
        csd[0] = 0x40
        csd[7] = (c_size >> 16) & 0x3F
        csd[8] = (c_size >> 8) & 0xFF
        csd[9] = c_size & 0xFF
        csd[14] = 0x1F
        return bytes(csd)

    def _inject_write_fault(self):
        return self.fail_write_after is not None and self.writes >= self.fail_write_after

    def _inject_read_fault(self):
        return self.fail_read_after is not None and self.reads >= self.fail_read_after

    def exchange(self, selected, data, receive):
        n = len(data)
        ff = b"\xff" * n
        if selected is None:
            assert data == ff and not self.reply
            self.idle_bytes += n
            return ff
        assert selected == "sd"
        if receive:
            assert data == ff
            if self.multi_read is not None and not self.reply:
                if self._inject_read_fault():
                    self.reply.append(0x01)
                else:
                    offset = self.multi_read
                    assert offset + 512 <= len(self.media)
                    self.reply.append(0xFE)
                    self.reply.extend(self.media[offset : offset + 512])
                    self.reply.extend(b"\xff\xff\xff")
                    self.multi_read = offset + 512
                    self.reads += 1
                    self.cmd18_reads += 1
            return bytes(self.reply.popleft() if self.reply else 0xFF for _ in range(n))
        assert not self.reply
        if self.stage in ("token", "multi_token"):
            if self.multi_write and data == b"\xfd":
                self.stage = None
                self.multi_write = False
            else:
                expected_tok = b"\xfc" if self.multi_write else b"\xfe"
                assert data == expected_tok, (data, expected_tok)
                self.stage = "data"
        elif self.stage == "data":
            assert n == 512
            self.pending_write = data
            self.stage = "crc"
        elif self.stage == "crc":
            assert data == b"\xff\xff"
            if self._inject_write_fault():
                self.reply.append(0x0D)  # Data rejected due to write error.
            else:
                self.media[self.write_at : self.write_at + 512] = self.pending_write
                self.reply.append(0x05)
                self.writes += 1
                if self.multi_write:
                    self.cmd25_writes += 1
                    self.write_at += 512
            self.stage = "multi_token" if self.multi_write else None
        else:
            assert n == 6 and data[0] & 0xC0 == 0x40, data
            cmd = data[0] & 63
            arg = int.from_bytes(data[1:5], "big")
            self.commands.append(cmd)
            if cmd == 0:
                assert self.idle_bytes >= 10 and data[5] == 0x95
                self.multi_read = None
                self.multi_write = False
                self.reply.append(1)
            elif cmd == 8:
                assert arg == 0x1AA and data[5] == 0x87
                self.reply.extend(b"\x01\x00\x00\x01\xaa")
            elif cmd == 55:
                self.reply.append(1)
            elif cmd == 41:
                assert self.commands[-2:] == [55, 41] and arg == 1 << 30
                self.reply.append(int(self.init_busy_replies > 0))
                self.init_busy_replies = max(self.init_busy_replies - 1, 0)
            elif cmd == 58:
                self.reply.extend(b"\x00\x40\x00\x00\x00")
            elif cmd == 9:
                self.reply.extend(b"\x00\xfe" + self._csd_bytes() + b"\xff\xff")
            elif cmd == 12:
                self.multi_read = None
                self.reply.extend(b"\xff\x00")
            elif cmd in (17, 18, 24, 25):
                offset = arg * 512
                assert offset + 512 <= len(self.media), (cmd, arg, len(self.media))
                self.reply.append(0)
                if cmd == 17:
                    if self._inject_read_fault():
                        self.reply.append(0x01)
                    else:
                        self.reply.append(0xFE)
                        self.reply.extend(self.media[offset : offset + 512])
                        self.reply.extend(b"\xff\xff")
                        self.reads += 1
                elif cmd == 18:
                    if self._inject_read_fault():
                        self.reply.append(0x01)
                    else:
                        self.reply.append(0xFE)
                        self.reply.extend(self.media[offset : offset + 512])
                        self.reply.extend(b"\xff\xff\xff")
                        self.multi_read = offset + 512
                        self.reads += 1
                        self.cmd18_reads += 1
                else:
                    self.write_at = offset
                    self.multi_write = cmd == 25
                    self.stage = "multi_token" if self.multi_write else "token"
            else:
                raise AssertionError(f"unexpected SD command {cmd}")
        return ff


def create_exfat_image(scratch_dir, size_mib=4):
    image_path = Path(scratch_dir) / "exfat_card.img"
    image_path.write_bytes(bytes(size_mib * 1024 * 1024))
    mkfs = subprocess.run(
        ["/usr/sbin/mkfs.exfat", "-c", "4K", "-L", "VNAH4", str(image_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert mkfs.returncode == 0, f"mkfs.exfat failed: {mkfs.stdout}\n{mkfs.stderr}"
    run_fsck_exfat(image_path)
    return image_path, bytearray(image_path.read_bytes())


def run_fsck_exfat(image_path):
    fsck = subprocess.run(
        ["/usr/sbin/fsck.exfat", "-n", str(image_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert fsck.returncode == 0, f"fsck.exfat failed: {fsck.stdout}\n{fsck.stderr}"


def _between(text, start, end):
    first = text.index(start)
    stop = text.index(end, first)
    return text[first:stop]


def expected_s1p_from_c_baseline(scratch_dir, audio_block, start_hz, stop_hz, points):
    """Compile the pinned C baseline DSP and Touchstone formatter as an independent oracle."""
    baseline = Path(subprocess.check_output([ROOT / "checks/c-baseline"], text=True).strip())
    ui_src = (baseline / "ui.c").read_text(encoding="utf-8")
    dsp_src = (baseline / "dsp.c").read_text(encoding="utf-8")
    math_src = (baseline / "vna_math.c").read_text(encoding="utf-8")
    save_snp_inc = _between(ui_src, "static const char s1_file_header", "// Read decimal digits")
    inc_dir = Path(scratch_dir) / "c_oracle"
    inc_dir.mkdir(exist_ok=True)
    (inc_dir / "save_snp.inc").write_text(save_snp_inc, encoding="utf-8")
    (inc_dir / "dsp_base.c").write_text(dsp_src, encoding="utf-8")
    (inc_dir / "vna_math_base.c").write_text(math_src, encoding="utf-8")
    (inc_dir / "dsp.h").write_text(  # c-source-guard: allow (host M4 intrinsic shim for baseline dsp_base.c)
        """#pragma once
#include <stdint.h>
static inline int16_t _lo16(int32_t v) { return (int16_t)(v & 0xffff); }
static inline int16_t _hi16(int32_t v) { return (int16_t)(v >> 16); }
static inline int64_t __smlalbb(int64_t acc, int32_t x, int32_t y) { return acc + (int64_t)_lo16(x) * (int64_t)_lo16(y); }
static inline int64_t __smlalbt(int64_t acc, int32_t x, int32_t y) { return acc + (int64_t)_lo16(x) * (int64_t)_hi16(y); }
static inline int64_t __smlaltb(int64_t acc, int32_t x, int32_t y) { return acc + (int64_t)_hi16(x) * (int64_t)_lo16(y); }
static inline int64_t __smlaltt(int64_t acc, int32_t x, int32_t y) { return acc + (int64_t)_hi16(x) * (int64_t)_hi16(y); }
""",
        encoding="utf-8",
    )
    pairs_c = ", ".join(f"{ref}, {smp}" for ref, smp in audio_block)
    driver_c = f"""
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "hal.h"
#undef STM32_I2C1_CLOCK
#include "nanovna.h"
#define _base_sequential_stream_methods \\
    size_t (*write)(void *, const uint8_t *, size_t); \\
    size_t (*read)(void *, uint8_t *, size_t); \\
    msg_t (*put)(void *, uint8_t); \\
    msg_t (*get)(void *);
typedef struct {{ _base_sequential_stream_methods }} HostStreamVMT;
typedef struct {{ const HostStreamVMT *vmt; }} HostStream;
static inline msg_t streamPut(void *ptr, uint8_t byte) {{
    return ((HostStream *)ptr)->vmt->put(ptr, byte);
}}
#define CHPRINTF_USE_FLOAT TRUE
#include "chprintf.c"
#define FILE_SAVE_CALLBACK(name) FRESULT name(FIL *f, uint8_t format)
#define FMT_S1P_FILE 0
pixel_t spi_buffer[SPI_BUFFER_SIZE];
properties_t current_props;
config_t config;
float measured[2][SWEEP_POINTS_MAX][2];
static uint8_t out_buf[65536];
static size_t out_len = 0;
FRESULT f_write(FIL *f, const void *buf, UINT len, UINT *bw) {{
    (void)f;
    if (out_len + len > sizeof(out_buf)) return FR_DISK_ERR;
    memcpy(out_buf + out_len, buf, len);
    out_len += len;
    *bw = len;
    return FR_OK;
}}
freq_t getFrequency(uint16_t idx) {{
    uint32_t span = {stop_hz}u - {start_hz}u;
    return {start_hz}u + (freq_t)(((uint64_t)span * idx) / ({points}u - 1u));
}}
#include "save_snp.inc"
void vna_sincosf(float angle, float *s, float *c);
void generate_DSP_Table(int offset);
void reset_dsp_accumerator(void);
void dsp_process(int16_t *capture, size_t length);
void calculate_gamma(float *gamma);
int main(void) {{
    int16_t block[] = {{ {pairs_c} }};
    current_props._sweep_points = {points};
    generate_DSP_Table(FREQUENCY_OFFSET);
    reset_dsp_accumerator();
    dsp_process(block, sizeof(block) / sizeof(block[0]));
    float gamma[2] = {{0.0f, 0.0f}};
    calculate_gamma(gamma);
    for (uint16_t i = 0; i < sweep_points; ++i) {{
        measured[0][i][0] = gamma[0];
        measured[0][i][1] = gamma[1];
    }}
    FIL fil;
    if (save_snp(&fil, FMT_S1P_FILE) != FR_OK) return 2;
    fwrite(out_buf, 1, out_len, stdout);
    return 0;
}}
"""
    driver_path = inc_dir / "oracle.c"
    exe_path = inc_dir / "oracle"
    driver_path.write_text(driver_c, encoding="utf-8")
    cc = os.environ.get("CC", "cc")
    compiled = subprocess.run(
        [
            cc, "-std=c11", "-O2", "-ffast-math", "-fno-associative-math",
            "-ffp-contract=off", "-DNANOVNA_F303", "-D__USE_DSP__",
            "-I", str(inc_dir),
            "-I", str(baseline / "tests/host/stubs"),
            "-I", str(baseline),
            "-I", str(baseline / "NANOVNA_STM32_F303"),
            str(driver_path),
            str(inc_dir / "dsp_base.c"),
            str(inc_dir / "vna_math_base.c"),
            "-lm",
            "-o", str(exe_path),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert compiled.returncode == 0, f"c oracle build failed:\n{compiled.stderr}"
    return subprocess.check_output([str(exe_path)])


def _exfat_entry_set_checksum(raw_set):
    checksum = 0
    for idx, byte in enumerate(raw_set):
        if idx in (2, 3):
            continue
        checksum = (((checksum & 1) << 15) | (checksum >> 1)) + byte
        checksum &= 0xFFFF
    return checksum


def inspect_exfat_image(media, expected_files):
    """Independently parse exFAT metadata, LFN entries, timestamps, bitmap, and bytes."""
    assert media[3:11] == b"EXFAT   ", "not an exFAT volume"
    (
        fat_off,
        _fat_len,
        heap_off,
        cluster_count,
        root_cluster,
        _serial,
        _rev,
        vol_flags,
    ) = struct.unpack_from("<IIIIIIHH", media, 80)
    assert (vol_flags & 0x0002) == 0, f"dirty exFAT VolumeFlags={vol_flags:#x}"
    bps_shift, spc_shift = media[108], media[109]
    sector_size = 1 << bps_shift
    sectors_per_cluster = 1 << spc_shift
    cluster_size = sector_size * sectors_per_cluster

    def cluster_slice(cluster):
        assert 2 <= cluster < 2 + cluster_count, cluster
        start = (heap_off + (cluster - 2) * sectors_per_cluster) * sector_size
        return media[start : start + cluster_size]

    def fat_next(cluster):
        pos = fat_off * sector_size + cluster * 4
        return struct.unpack_from("<I", media, pos)[0]

    def walk_chain(first_cluster, no_fat_chain, size_bytes):
        needed = max(1, (size_bytes + cluster_size - 1) // cluster_size)
        if no_fat_chain:
            return [first_cluster + i for i in range(needed)]
        chain = [first_cluster]
        while True:
            nxt = fat_next(chain[-1])
            if nxt == 0xFFFFFFFF:
                break
            chain.append(nxt)
            assert len(chain) <= needed + 1, "FAT chain longer than expected"
        assert len(chain) == needed, (len(chain), needed)
        return chain

    root_bytes = bytearray()
    cur = root_cluster
    while cur != 0xFFFFFFFF:
        root_bytes.extend(cluster_slice(cur))
        cur = fat_next(cur)

    bitmap_info = None
    found = {}
    i = 0
    total_entries = len(root_bytes) // 32
    while i < total_entries:
        entry = root_bytes[i * 32 : (i + 1) * 32]
        etype = entry[0]
        if etype == 0x00:
            break
        if etype == 0x81:
            bm_cluster, bm_len = struct.unpack_from("<IQ", entry, 20)
            bitmap_info = (bm_cluster, bm_len)
        elif etype == 0x85:
            sec_count = entry[1]
            assert sec_count >= 2 and i + sec_count < total_entries
            raw_set = root_bytes[i * 32 : (i + 1 + sec_count) * 32]
            stored_sum = struct.unpack_from("<H", entry, 2)[0]
            calc_sum = _exfat_entry_set_checksum(raw_set)
            assert stored_sum == calc_sum, (stored_sum, calc_sum)
            crt_time, mod_time = struct.unpack_from("<II", entry, 8)
            stream = raw_set[32:64]
            assert stream[0] == 0xC0, stream[0]
            gen_flags = stream[1]
            name_len = stream[3]
            valid_len = struct.unpack_from("<Q", stream, 8)[0]
            first_cluster = struct.unpack_from("<I", stream, 20)[0]
            data_len = struct.unpack_from("<Q", stream, 24)[0]
            name_units = bytearray()
            for part_idx in range(1, sec_count):
                fn_entry = raw_set[(1 + part_idx) * 32 : (2 + part_idx) * 32]
                assert fn_entry[0] == 0xC1, fn_entry[0]
                name_units.extend(fn_entry[2:32])
            lfn = name_units[: name_len * 2].decode("utf-16-le")
            no_fat_chain = bool(gen_flags & 0x02)
            chain = walk_chain(first_cluster, no_fat_chain, data_len) if data_len else []
            payload = b"".join(cluster_slice(c) for c in chain)[:data_len]
            found[lfn] = {
                "name": lfn,
                "secondary_count": sec_count,
                "name_entries": sec_count - 1,
                "create_fattime": crt_time,
                "mod_fattime": mod_time,
                "valid_len": valid_len,
                "data_len": data_len,
                "first_cluster": first_cluster,
                "clusters": chain,
                "no_fat_chain": no_fat_chain,
                "bytes": payload,
            }
            i += 1 + sec_count
            continue
        i += 1

    assert bitmap_info is not None, "exFAT allocation bitmap entry missing"
    bm_cluster, bm_len = bitmap_info
    bm_chain = walk_chain(bm_cluster, True, bm_len)
    bitmap = b"".join(cluster_slice(c) for c in bm_chain)[:bm_len]

    for target_name, (expected_bytes, expected_fattime) in expected_files.items():
        assert target_name in found, (target_name, list(found))
        info = found[target_name]
        assert info["data_len"] == len(expected_bytes), (target_name, info["data_len"], len(expected_bytes))
        assert info["valid_len"] == len(expected_bytes), (target_name, info["valid_len"], len(expected_bytes))
        assert info["bytes"] == expected_bytes, f"on-disk payload mismatch for {target_name}"
        if expected_fattime is not None:
            assert info["create_fattime"] == expected_fattime, (
                hex(info["create_fattime"]),
                hex(expected_fattime),
            )
            assert info["mod_fattime"] == expected_fattime, (
                hex(info["mod_fattime"]),
                hex(expected_fattime),
            )
        for c in info["clusters"]:
            bit_idx = c - 2
            assert (bitmap[bit_idx >> 3] & (1 << (bit_idx & 7))) != 0, f"cluster {c} not marked allocated"
    return found


def h4_tap(x, y):
    return f"touch {x} {y}\rrelease\r".encode()


def h4_menu(count, index):
    row = 305 // max(count, 8)
    return h4_tap(480 - 30, row * index + row // 2)


def h4_keypad_text(stem_bytes):
    side = 480 // 10
    top = 320 - 32 - 4 * side
    out = bytearray()
    for ch in stem_bytes:
        idx = TEXT_KEYS.index(ch)
        col, row = idx % 10, idx // 10
        out.extend(h4_tap(col * side + side // 2, top + row * side + side // 2))
    enter_idx = TEXT_KEYS.index(0x16)
    out.extend(h4_tap((enter_idx % 10) * side + side // 2, top + (enter_idx // 10) * side + side // 2))
    return bytes(out)


def parse_checked_sd_read(raw_stream, command_line):
    prefix = command_line + b"\r\n"
    idx = raw_stream.index(prefix) + len(prefix)
    pos = idx
    payload = bytearray()
    while True:
        chunk_len = int.from_bytes(raw_stream[pos : pos + 2], "little")
        pos += 2
        if chunk_len in (0, 0xFFFF):
            return bytes(payload), chunk_len == 0, raw_stream[pos:]
        assert 1 <= chunk_len <= 512, chunk_len
        payload.extend(raw_stream[pos : pos + chunk_len])
        pos += chunk_len


def parse_legacy_sd_read(raw_stream, command_line):
    prefix = command_line + b"\r\n"
    idx = raw_stream.index(prefix) + len(prefix)
    pos = idx
    size = int.from_bytes(raw_stream[pos : pos + 4], "little")
    pos += 4
    payload = bytes(raw_stream[pos : pos + size])
    assert len(payload) == size, (len(payload), size)
    return payload, raw_stream[pos + size :]


def run_h4_session(
    elf_path,
    media_bytes,
    steps,
    *,
    label,
    fail_write_after=None,
    fail_read_after=None,
    fail_on_close=False,
):
    """Run one production H4 Unicorn pass from reset through boot, UI/console steps, and stack check."""
    uc, symbols = run(elf_path, True, stop_at_instrument=True)
    word = lambda address: int.from_bytes(uc.mem_read(address, 4), "little")
    write = lambda address, value: uc.mem_write(address, struct.pack("<I", value & 0xFFFFFFFF))
    regs = lambda: [uc.reg_read(r) for r in (reg.UC_ARM_REG_R0, reg.UC_ARM_REG_R1, reg.UC_ARM_REG_R2)]
    finish = lambda result: (
        uc.reg_write(reg.UC_ARM_REG_R0, result),
        uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR)),
    )

    cpacr = word(0xE000ED88)
    assert cpacr & (0xF << 20) == 0xF << 20
    uc.reg_write(reg.UC_ARM_REG_C1_C0_2, cpacr)
    uc.reg_write(reg.UC_ARM_REG_FPEXC, 1 << 30)

    pbase, ptop = symbols["__process_stack_base__"], symbols["__process_stack_end__"]
    mbase, mtop = symbols["__main_stack_base__"], symbols["__main_stack_end__"]
    lows = [ptop, mtop]
    exception_low = ptop
    scheduling = None
    irq = False
    wakeups = 0
    step_index = 0
    done_pass = None
    usb_input = bytearray()
    output = bytearray()
    message_boxes = []
    fatfs_events = []
    fattimes = []
    armed_close_fault = [False]

    session_gen = symbols.get("usb_generation")
    if session_gen:
        write(session_gen, 1)

    card = ExfatSdCard(bytearray(media_bytes), fail_write_after=fail_write_after, fail_read_after=fail_read_after)

    def exchange(chip, data, receiving):
        if chip == "display":
            return bytes(len(data))
        return card.exchange(chip, data, receiving)

    spi = SpiDma(uc, exchange)
    spi.submissions = deque(maxlen=256)
    bus = I2c(uc, 0, addresses=(0x18, 0x60))

    adc_bases = (0x50000000, 0x50000100)
    adc_control = {base + 8 for base in adc_bases}
    adc_data = {base + 0x40 for base in adc_bases}

    def mmio(machine, access, addr, size, value, arg):
        if addr == TIMER + 0x24:
            write(addr, word(addr) + 1)
        elif addr in adc_control:
            write(addr, word(addr) & ~((1 << 31) | (1 << 4) | (1 << 2)))
        elif addr in adc_data:
            write(addr, 1600)

    write(0x1FFFF7BA, 1600)
    for address in {TIMER + 0x24} | adc_control | adc_data:
        uc.hook_add(UC_HOOK_MEM_READ, mmio, begin=address, end=address)
    write(0x40013008, 2)
    uc.mem_write(symbols["audio_dma"], b"".join(struct.pack("<hh", *pair) for pair in AUDIO_BLOCK))

    msg_box_addr, = [pc for name, pc in symbols.items() if "message_box" in name]
    start = symbols["vna_wait_for_interrupt"]
    end = min(addr for addr in symbols.values() if addr > start)
    code = bytes(uc.mem_read(start, end - start))
    wfi = start + code.index(b"\x30\xbf")
    assert bytes(uc.mem_read(wfi - 4, 4)) == b"\xbf\xf3\x4f\x8f"
    resumed = start + code.index(b"\x62\xb6", wfi - start + 2) + 2

    ports = {
        symbols["vna_cdc_connected"]: "vna_cdc_connected",
        symbols["vna_stream_read"]: "vna_stream_read",
        symbols["vna_stream_write"]: "vna_stream_write",
        symbols["chThdSleep"]: "chThdSleep",
        symbols["vna_stack_guards"]: "vna_stack_guards",
        symbols["chSysHalt"]: "chSysHalt",
        symbols["chThdEnqueueTimeoutS"]: "queue wait",
        symbols["chVTDoSetI"]: "arm timer",
        symbols["vna_audio_timeout"]: "deadline callback",
        msg_box_addr: "message_box",
        symbols["f_mount"]: "f_mount",
        symbols["f_open"]: "f_open",
        symbols["f_write"]: "f_write",
        symbols["f_close"]: "f_close",
        symbols["get_fattime"]: "get_fattime",
        wfi - 4: "handoff window",
        wfi: "WFI",
        resumed: "unmasked",
    }

    armed = False
    pending_irq = None
    waits = 0

    def watch_return(machine, op_name, dest):
        caller = machine.reg_read(reg.UC_ARM_REG_LR) & ~1

        def on_ret(m, pc, sz, arg):
            ret = m.reg_read(reg.UC_ARM_REG_R0)
            dest.append(ret if op_name == "get_fattime" else (op_name, ret))
            m.hook_del(hk)

        hk = machine.hook_add(UC_HOOK_CODE, on_ret, begin=caller, end=caller)

    def boundary(machine, pc, size, arg):
        nonlocal scheduling, pending_irq, armed, waits, step_index, done_pass
        name = ports[pc]
        if name == "message_box":
            _, hdr_ptr, hdr_len, txt_ptr = (
                machine.reg_read(reg.UC_ARM_REG_R0),
                machine.reg_read(reg.UC_ARM_REG_R1),
                machine.reg_read(reg.UC_ARM_REG_R2),
                machine.reg_read(reg.UC_ARM_REG_R3),
            )
            txt_len = int.from_bytes(machine.mem_read(machine.reg_read(reg.UC_ARM_REG_SP), 4), "little")
            message_boxes.append((
                bytes(machine.mem_read(hdr_ptr, hdr_len)),
                bytes(machine.mem_read(txt_ptr, txt_len)),
            ))
            return
        if name in ("f_mount", "f_open", "f_write", "f_close"):
            if name == "f_close" and fail_on_close and not armed_close_fault[0]:
                armed_close_fault[0] = True
                card.fail_write_after = card.writes
            watch_return(machine, name, fatfs_events)
            return
        if name == "get_fattime":
            watch_return(machine, name, fattimes)
            return
        if name == "chThdSleep":
            ticks = machine.reg_read(reg.UC_ARM_REG_R0)
            elapse_sleep(machine)
            if wakeups and 0 < ticks <= 100:
                scheduling = "sleep audio"
                machine.emu_stop()
        elif name == "vna_cdc_connected":
            finish(1)
        elif name == "vna_stream_read":
            _, dest, count = regs()
            count = min(len(usb_input), count)
            if count:
                uc.mem_write(dest, bytes(usb_input[:count]))
                del usb_input[:count]
            finish(count)
        elif name == "vna_stream_write":
            uart, source, count = regs()
            assert not uart
            output.extend(uc.mem_read(source, count))
            finish(count)
        elif name == "queue wait":
            ticks = machine.reg_read(reg.UC_ARM_REG_R1)
            if ticks:
                write(TIMER + 0x24, word(TIMER + 0x24) + ticks)
                finish(0xFFFFFFFF)
        elif name == "arm timer":
            _, delay, callback = regs()
            if callback & ~1 == symbols["vna_audio_timeout"]:
                assert not armed and delay == 100
                armed = True
        elif name == "deadline callback":
            assert irq and armed
            armed = False
        elif name == "handoff window":
            assert armed and pending_irq is None
            deadline = word(TIMER + 0x34)
            remaining = (deadline - word(TIMER + 0x24)) & 0xFFFFFFFF
            if waits == 0 or remaining <= 25 or remaining > 0x7FFFFFFF:
                if remaining <= 100:
                    write(TIMER + 0x24, deadline)
                write(TIMER + 0x10, word(TIMER + 0x10) | 2)
                pending_irq = "deadline"
            else:
                pending_irq = "audio"
        elif name == "WFI":
            waits += 1
            machine.reg_write(reg.UC_ARM_REG_PC, pc + 2 | 1)
        elif name == "unmasked":
            if pending_irq:
                scheduling, pending_irq = pending_irq, None
                machine.emu_stop()
        elif name == "vna_stack_guards":
            passes = word(symbols["BOOT_HEARTBEAT"])
            if passes >= 1 and wakeups >= 2 and not usb_input:
                if step_index < len(steps):
                    nxt = steps[step_index]
                    if callable(nxt):
                        nxt(output, card)
                        step_index += 1
                    else:
                        usb_input.extend(nxt)
                        step_index += 1
                elif done_pass is None:
                    done_pass = passes + 1
                elif passes >= done_pass:
                    scheduling = "done"
                    machine.emu_stop()
        else:
            raise AssertionError(f"{label}: kernel halt at {pc:#x}")

    for address in ports:
        uc.hook_add(UC_HOOK_CODE, boundary, begin=address, end=address)

    def interrupt(name, argument, number):
        nonlocal irq, exception_low
        psp = uc.reg_read(reg.UC_ARM_REG_PSP)
        frame = 104 if uc.reg_read(reg.UC_ARM_REG_CONTROL) & 4 else 32
        exception_low = min(exception_low, (psp & ~7) - frame)
        context = uc.context_save()
        irq = True
        uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
        uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | (16 + number))
        uc.reg_write(reg.UC_ARM_REG_MSP, mtop)
        uc.reg_write(reg.UC_ARM_REG_R0, argument)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(symbols[name] | 1, FLASH, count=150000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
        uc.context_restore(context)
        irq = False

    for _ in range(12000):
        scheduling = None
        pc = uc.reg_read(reg.UC_ARM_REG_PC)
        uc.emu_start(pc | 1, FLASH, count=36000000)
        if scheduling == "done":
            break
        if scheduling == "deadline":
            interrupt("chSysTimerHandlerI", 0, 28)
            assert not armed
            write(TIMER + 0x10, word(TIMER + 0x10) & ~2)
        elif scheduling in ("audio", "sleep audio"):
            wakeups += 1
            half = wakeups & 1
            write(0x40020048, 192 if half else 96)
            if scheduling != "sleep audio":
                write(TIMER + 0x24, word(TIMER + 0x24) + 25)
            interrupt("i2s_lld_serve_rx_interrupt", 2 if half else 4, 14)
        else:
            near = max((v, k) for k, v in symbols.items() if FLASH <= v <= pc)
            raise AssertionError(f"{label}: stopped at {near[1]}+{pc - near[0]:#x} ({scheduling}); USB={output[-160:]!r}")
    else:
        raise AssertionError(f"{label}: interrupt budget expired")

    assert scheduling == "done" and not usb_input and bus.sent
    for index, (base, top) in enumerate(((pbase, ptop), (mbase, mtop))):
        memory = bytes(uc.mem_read(base, top - base))
        assert memory[:4] == b"\x55" * 4, f"{label}: stack guard overwritten"
        lows[index] = base + len(memory) - len(memory.lstrip(b"\x55"))
    deepest_entry = ptop - ((lows[0] & ~7) - 104)
    observed_entry = ptop - exception_low
    required = max(deepest_entry, observed_entry)
    assert required <= 1744, f"{label}: PSP {required} B > 1744 B"
    return {
        "media": bytes(card.media),
        "output": bytes(output),
        "card": card,
        "message_boxes": message_boxes,
        "fatfs_events": fatfs_events,
        "fattimes": fattimes,
        "psp": required,
        "msp": mtop - lows[1],
        "wakeups": wakeups,
    }


def verify_oracle_sensitivity(media_bytes, expected_s1p):
    """Discriminating negative control on the independent on-disk inspector itself."""
    good_files = {
        MANUAL_LFN.decode(): (expected_s1p, EXPECTED_FATTIME),
        AUTO_LFN.decode(): (expected_s1p, EXPECTED_FATTIME),
    }
    parsed = inspect_exfat_image(media_bytes, good_files)
    info = parsed[MANUAL_LFN.decode()]

    # 1. Single-byte content corruption in the first data cluster must be caught.
    pos = media_bytes.index(expected_s1p[:32])
    bad_byte = bytearray(media_bytes)
    bad_byte[pos + 5] ^= 0x01
    try:
        inspect_exfat_image(bad_byte, good_files)
    except AssertionError:
        pass
    else:
        raise AssertionError("exFAT inspector failed to reject 1-byte file corruption")

    # 2. Wrong LFN expectation must be caught.
    try:
        inspect_exfat_image(media_bytes, {"H4_EXFAT-LFN_WRONG.s1p": (expected_s1p, EXPECTED_FATTIME)})
    except AssertionError:
        pass
    else:
        raise AssertionError("exFAT inspector failed to reject wrong LFN")

    # 3. Wrong RTC timestamp expectation must be caught.
    try:
        inspect_exfat_image(media_bytes, {MANUAL_LFN.decode(): (expected_s1p, EXPECTED_FATTIME ^ 1)})
    except AssertionError:
        pass
    else:
        raise AssertionError("exFAT inspector failed to reject wrong RTC timestamp")

    return info


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    args = parser.parse_args()

    cache_root = Path(os.environ.get("CARGO_TARGET_DIR", args.elf.parent)).resolve()
    cache_root.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix="h4-exfat-", dir=cache_root) as scratch_dir:
        expected_s1p = expected_s1p_from_c_baseline(
            scratch_dir, AUDIO_BLOCK, SWEEP_START_HZ, SWEEP_STOP_HZ, SWEEP_POINTS
        )
        assert len(expected_s1p) > 4096, f"expected multi-cluster S1P > 4096 B, got {len(expected_s1p)}"
        image_path, blank_media = create_exfat_image(scratch_dir, size_mib=4)

        # Pass 1: production RTC setup + 121-pt sweep + manual 22-char LFN save
        # + AUTO_NAME 21-char RTC LFN save + same-boot sd_list/sd_read checked.
        steps_p1 = [
            f"time b {RTC_DATE_BCD:#x} {RTC_TIME_BCD:#x}\rtime\r".encode(),
            f"sweep {SWEEP_START_HZ} {SWEEP_STOP_HZ} {SWEEP_POINTS}\rpause\r".encode(),
            h4_tap(140, 80),
            h4_menu(9, 6),
            h4_menu(8, 1),
            h4_keypad_text(KEYPAD_STEM),
            b"sd_list *.s1p\r",
            b"sd_read " + MANUAL_LFN + b" checked\r",
            # Reopening the menu resumes menu_sdcard directly; toggle AUTO_NAME ON then SAVE S1P.
            h4_tap(140, 80),
            h4_menu(8, 5),
            h4_menu(8, 1),
            b"sd_list *.s1p\r",
            b"sd_read " + AUTO_LFN + b" checked\r",
            b"version\r",
        ]
        p1 = run_h4_session(args.elf, blank_media, steps_p1, label="exfat-write")
        assert p1["message_boxes"] == [
            (b"SD CARD SAVE", MANUAL_LFN),
            (b"SD CARD SAVE", AUTO_LFN),
        ], p1["message_boxes"]
        assert ("f_close", 0) in p1["fatfs_events"], p1["fatfs_events"]
        assert all(rc == 0 for op, rc in p1["fatfs_events"] if op == "f_close"), p1["fatfs_events"]
        assert EXPECTED_FATTIME in p1["fattimes"], [hex(t) for t in p1["fattimes"]]
        assert b"2026/12/09 16:30:44\r\n" in p1["output"], p1["output"]
        assert f"{MANUAL_LFN.decode()} {len(expected_s1p)}\r\n".encode() in p1["output"]
        assert f"{AUTO_LFN.decode()} {len(expected_s1p)}\r\n".encode() in p1["output"]
        p1_manual, ok1, _ = parse_checked_sd_read(p1["output"], b"sd_read " + MANUAL_LFN + b" checked")
        p1_auto, ok2, _ = parse_checked_sd_read(p1["output"], b"sd_read " + AUTO_LFN + b" checked")
        assert ok1 and p1_manual == expected_s1p
        assert ok2 and p1_auto == expected_s1p

        # Independent on-disk exFAT verification + fsck.exfat + inspector sensitivity check.
        saved_media = p1["media"]
        image_path.write_bytes(saved_media)
        run_fsck_exfat(image_path)
        manual_info = verify_oracle_sensitivity(saved_media, expected_s1p)

        # Pass 2: fresh cold-boot remount from zero RAM state + list + legacy sd_read + missing-file negative control.
        steps_p2 = [
            b"sd_list *.s1p\r",
            b"sd_read " + MANUAL_LFN + b"\r",
            b"sd_read MISSING_EXFAT_LFN22.s1p checked\r",
            b"sd_read " + AUTO_LFN + b"\r",
            b"version\r",
        ]
        p2 = run_h4_session(args.elf, saved_media, steps_p2, label="exfat-remount")
        assert not p2["card"].writes, "remount read pass unexpectedly wrote to card"
        assert f"{MANUAL_LFN.decode()} {len(expected_s1p)}\r\n".encode() in p2["output"]
        assert f"{AUTO_LFN.decode()} {len(expected_s1p)}\r\n".encode() in p2["output"]
        leg_manual, rest = parse_legacy_sd_read(p2["output"], b"sd_read " + MANUAL_LFN)
        assert leg_manual == expected_s1p
        assert rest.startswith(b"ch> sd_read MISSING_EXFAT_LFN22.s1p checked\r\nerr: no file\r\nch> "), rest[:120]
        leg_auto, _ = parse_legacy_sd_read(p2["output"], b"sd_read " + AUTO_LFN)
        assert leg_auto == expected_s1p

        # Pass 2b: mid-transfer read fault on checked LFN read must return 0xFFFF trailer (not 0x0000).
        p2_fault = run_h4_session(
            args.elf,
            saved_media,
            [b"sd_read " + MANUAL_LFN + b" checked\r", b"version\r"],
            label="exfat-read-fault",
            fail_read_after=6,
        )
        partial, ok_fault, _ = parse_checked_sd_read(p2_fault["output"], b"sd_read " + MANUAL_LFN + b" checked")
        assert not ok_fault and len(partial) < len(expected_s1p), (ok_fault, len(partial))

        # Pass 3: discriminating firmware negative control — SD write rejection during UI LFN save.
        p3 = run_h4_session(
            args.elf,
            blank_media,
            [
                f"sweep {SWEEP_START_HZ} {SWEEP_STOP_HZ} 21\rpause\r".encode(),
                h4_tap(140, 80),
                h4_menu(9, 6),
                h4_menu(8, 1),
                h4_keypad_text(KEYPAD_STEM),
                b"sd_list *.s1p\rversion\r",
            ],
            label="exfat-write-fault",
            fail_write_after=0,
        )
        assert p3["message_boxes"] == [(b"SD CARD SAVE", b"  Fail write  ")], p3["message_boxes"]
        assert p3["media"] == blank_media, "failed write mutated blank card"
        assert b"ch> sd_list *.s1p\r\nch> version\r\n" in p3["output"], p3["output"]

        # Pass 3b: close-time write failure -> FatFs close error & volume detach,
        # then swap in a healthy modeled exFAT card and complete a clean LFN save in the same boot.
        def insert_healthy_card(_out, card):
            card.media[:] = blank_media
            card.fail_write_after = None
            card.reply.clear()
            card.multi_read = None
            card.multi_write = False
            card.stage = None

        p3_close = run_h4_session(
            args.elf,
            blank_media,
            [
                f"sweep {SWEEP_START_HZ} {SWEEP_STOP_HZ} 21\rpause\r".encode(),
                h4_tap(140, 80),
                h4_menu(9, 6),
                h4_menu(8, 1),
                h4_keypad_text(KEYPAD_STEM),
                insert_healthy_card,
                h4_tap(140, 80),
                h4_menu(8, 1),
                h4_keypad_text(KEYPAD_STEM),
                b"sd_list *.s1p\rversion\r",
            ],
            label="exfat-close-detach",
            fail_on_close=True,
        )
        close_rcs = [rc for op, rc in p3_close["fatfs_events"] if op == "f_close"]
        assert len(close_rcs) >= 2 and close_rcs[0] != 0 and close_rcs[-1] == 0, p3_close["fatfs_events"]
        assert p3_close["message_boxes"] == [
            (b"SD CARD SAVE", b"  Fail write  "),
            (b"SD CARD SAVE", MANUAL_LFN),
        ], p3_close["message_boxes"]
        assert MANUAL_LFN in p3_close["output"] and (b"version\r\n" + VERSION + b"\r\n") in p3_close["output"]

        max_psp = max(p1["psp"], p2["psp"], p2_fault["psp"], p3["psp"], p3_close["psp"])
        print(
            f"H4 exFAT/LFN passed: {MANUAL_LFN.decode()} ({len(expected_s1p)} B, "
            f"{len(manual_info['clusters'])} clusters, {manual_info['name_entries']} x 0xC1 entries, "
            f"fattime {manual_info['create_fattime']:#010x}) & {AUTO_LFN.decode()}; "
            f"fsck.exfat clean; cold remount + negative controls passed; max PSP {max_psp}/1744 B"
        )


def embassy_exfat(path):
    """Embassy probe LFN case 17 on FAT12/FAT32/exFAT images.

    Each run mounts through Spi1Dma+SdCard+FatFs (stack.py
    embassy_sd_case), writes the 20-char LFN file, remounts cold,
    reads it back, checks the directory entry and unlinks it. The
    retained full-session evidence (UI keypad save, sweep S1P
    oracle, fault injection) has no Embassy probe analog yet and
    stays NOT-RUN below.
    """
    from stack import disk_image, embassy_sd_case

    done = []
    with TemporaryDirectory(prefix="h4-exfat-embassy-") as scratch:
        fat32_path = Path(scratch) / "fat32.img"
        # 36 MiB at 1 sector/cluster stays above the 65525-cluster
        # FAT32 floor FatFs keys on (host t09a_fatfs.rs fat32 size).
        fat32_path.write_bytes(bytes(36 * 1024 * 1024))
        mkfs = subprocess.run(
            ["/usr/sbin/mkfs.vfat", "-F", "32", "-S", "512", "-s", "1",
             "-n", "VNAH4", str(fat32_path)],
            capture_output=True, text=True, check=False,
        )
        assert mkfs.returncode == 0, f"mkfs.vfat failed: {mkfs.stdout}\n{mkfs.stderr}"
        _, exfat_media = create_exfat_image(scratch, size_mib=4)
        images = [
            ("FAT12", disk_image(), SdCard),
            ("FAT32", bytearray(fat32_path.read_bytes()), ExfatSdCard),
            ("exFAT", exfat_media, ExfatSdCard),
        ]
        for label, media, card_cls in images:
            card = card_cls(media)
            card, spi, used = embassy_sd_case(path, media, 17, card)
            assert card.reads and card.writes and spi.submissions
            done.append(
                f"{label}: LFN write/remount/read/unlink via Spi1Dma "
                f"({card.reads} reads, {card.writes} writes, MSP {used} B)"
            )
    for line in done:
        print(f"embassy-h4_exfat: PASS {line}")
    print(
        "embassy-h4_exfat: NOT-RUN retained full-session LFN saves "
        "(keypad/AUTO_NAME UI, 121-pt sweep S1P C-baseline oracle, "
        "fsck.exfat of the written image, write/read fault injection, "
        "fattime == RTC value): no Embassy instrument-session harness "
        "yet (M6/L9); probe case 17 is the storage-layer evidence"
    )


if __name__ == "__main__":
    import sys

    if len(sys.argv) == 3 and sys.argv[1] == "--embassy":
        embassy_exfat(Path(sys.argv[2]))
    else:
        main()
