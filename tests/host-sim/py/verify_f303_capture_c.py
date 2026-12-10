"""Compare H4 raw and compressed (RLE8) captures with compiled stock F303 C."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import zlib

from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, arm_const as arm

HERE = Path(__file__).resolve().parent
TESTS = HERE.parents[1]
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(TESTS / "reference-c" / "arm"))

from verify_f303 import (  # noqa: E402
    H4_CONFIG_ADDR, H4_CONFIG_PALETTE_OFFSET, H4_FLASH_START, H4_FRAME_BYTES, H4_HEIGHT, H4_WIDTH,
    PROMPT, RAMRD_RE, RLE8_HEADER_BYTES, RLE8_PALETTE_BYTES, S0_H4_COMMANDS, S0_H4_RLE8_COLOR_CMDS,
    S0_H4_RLE8_COMMANDS, decode_rle8_to_rgb565, parse_console_replies, parse_console_replies_rle8,
    parse_rle8_stream, rehash_bundle, verify_bundle, verify_rle8_bundle,
)
from armexec import ArmImage  # noqa: E402


# cb6427c9 F303 production load image, as pinned in reference-c/run.sh.
STOCK_H4_SHA256 = "27f04d97de38d83ed37bd26868fda08506741401e0ba5407b1a5f63777c3d1af"
ROW_BYTES = H4_WIDTH * 2
STOCK_ROWS = 2
RLE8_DMA_OFFSET = 64  # &spi_buffer[32] (uint16_t spi_buffer[]) in cb6427c:main.c:898
RLE8_PREAMBLE_CHUNKS = 3  # screenshot_header (8 B), palette_size (2 B), config._lcd_palette (64 B)
SPI1, DMA1, GPIOB = 0x40013000, 0x40020000, 0x48000400
SPI_SR, SPI_DR = SPI1 + 8, SPI1 + 12
DMA_RX, DMA_TX = DMA1 + 0x1C, DMA1 + 0x30
GPIO_BSRR = GPIOB + 0x18
CS, DC = 1 << 6, 1 << 7
SPI_TXE, SPI_RXNE = 2, 1
DMA_ENABLE, DMA_TO_SPI, DMA_INCREMENT = 1, 1 << 4, 1 << 7
DMA_TRANSFER_FIELDS = 0x4FF1  # direction, increment, widths, circular, MEM2MEM, enable


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class CapturePeripheral:
    """Immediate SPI/DMA completion for the stock ST7796S readback path."""

    def __init__(self, image, frame, mode="raw"):
        require(mode in ("raw", "rle8"), f"unknown CapturePeripheral mode {mode!r}")
        self.image = image
        self.frame = frame
        self.mode = mode
        self.selected = False
        self.data_mode = True
        self.rx_pending = False
        self.dma_done = False
        self.spi_bytes = []
        self.windows = []
        self.stream_chunks = []
        self.stream_chunk_meta = []

        for register_base in (SPI1, DMA1, GPIOB):
            image.uc.mem_map(register_base & ~0xFFF, 0x1000)
        # Start at the post-init peripheral boundary, with the SPI DR mapped
        # to both DMA channels as in the stock spi_init.
        for channel in (DMA_RX, DMA_TX):
            image.write(channel + 8, struct.pack("<I", SPI_DR))
        for kind, address, callback in (
            (UC_HOOK_MEM_READ, SPI_SR, self.read_spi),
            (UC_HOOK_MEM_READ, SPI_DR, self.read_spi),
            (UC_HOOK_MEM_WRITE, SPI_DR, self.write_spi),
            (UC_HOOK_MEM_WRITE, GPIO_BSRR, self.write_gpio),
            (UC_HOOK_MEM_WRITE, DMA_TX, self.start_dma),
        ):
            image.uc.hook_add(kind, callback, begin=address, end=address)

        # Let compiled shell_write dispatch through its normal stream vtable.
        # The sink returns the full byte count, as an accepting stream would.
        sink = image.alloc(b"\x70\x47")  # bx lr
        vtable = image.alloc(struct.pack("<I", sink | 1))
        self.stream = image.alloc(struct.pack("<I", vtable))
        image.write(image.addr("shell_stream"), struct.pack("<I", self.stream))
        image.uc.hook_add(UC_HOOK_CODE, self.stream_write, begin=sink, end=sink)

    def read_spi(self, _uc, _access, address, size, _value, _data):
        if address == SPI_SR:
            status = SPI_TXE | (SPI_RXNE if self.rx_pending else 0)
            self.image.write(address, status.to_bytes(size, "little"))
        else:
            self.rx_pending = False
            self.image.write(address, bytes(size))

    def write_spi(self, _uc, _access, _address, size, value, _data):
        require(self.selected and size == 1 and not self.dma_done,
                "unexpected CPU SPI write during capture")
        self.spi_bytes.append((self.data_mode, value))
        self.rx_pending = True

    def write_gpio(self, _uc, _access, _address, size, value, _data):
        require(size == 4, "LCD GPIO write did not use BSRR word access")
        if value == CS:
            require(self.selected and self.dma_done, "LCD CS rose before RAMRD DMA completed")
            self.selected = self.dma_done = False
            self.spi_bytes.clear()
        elif value == CS << 16:
            self.selected = True
        elif value == DC:
            self.data_mode = True
        elif value == DC << 16:
            self.data_mode = False
        else:
            raise ValueError(f"unexpected LCD GPIO BSRR value {value:#x}")

    def start_dma(self, _uc, _access, _address, size, mode, _data):
        if not mode & DMA_ENABLE:
            return
        require(size == 4 and self.selected and not self.dma_done and not self.rx_pending,
                "LCD DMA started outside a selected read or before draining the dummy byte")
        require(len(self.spi_bytes) == 12
                and [i for i, (data_mode, _) in enumerate(self.spi_bytes) if not data_mode] == [0, 5, 10],
                "expected CASET, RASET, RAMRD and one dummy byte before DMA")
        setup = bytes(value for _, value in self.spi_bytes)
        caset, x0, x1, raset, y0, y1, ramrd, dummy = struct.unpack(">BHHBHHBB", setup)
        require((caset, raset, ramrd, dummy) == (0x2A, 0x2B, 0x2E, 0xFF), setup.hex())
        require(0 <= x0 <= x1 < H4_WIDTH and 0 <= y0 <= y1 < H4_HEIGHT,
                f"invalid C RAMRD window {(x0, x1, y0, y1)}")
        payload = b"".join(
            self.frame[y * ROW_BYTES + x0 * 2:y * ROW_BYTES + (x1 + 1) * 2]
            for y in range(y0, y1 + 1)
        )

        rx_mode, rx_len, rx_port, rx_dest = struct.unpack("<4I", self.image.read(DMA_RX, 16))
        tx_len, tx_port, tx_src = struct.unpack("<3I", self.image.read(DMA_TX + 4, 12))
        require((mode & DMA_TRANSFER_FIELDS) == (DMA_ENABLE | DMA_TO_SPI)
                and (rx_mode & DMA_TRANSFER_FIELDS) == (DMA_ENABLE | DMA_INCREMENT),
                f"unexpected C capture DMA modes RX={rx_mode:#x} TX={mode:#x}")
        want_rx_dest = self.image.addr("spi_buffer") + (RLE8_DMA_OFFSET if self.mode == "rle8" else 0)
        require(rx_port == tx_port == SPI_DR and rx_len == tx_len == len(payload)
                and rx_dest == want_rx_dest
                and self.image.read(tx_src, 1) == b"\xff",
                "unexpected C capture DMA endpoints or byte count")
        self.image.write(rx_dest, payload)
        for channel in (DMA_RX, DMA_TX):
            self.image.write(channel + 4, bytes(4))
        self.dma_done = True
        self.windows.append((x0, x1, y0, y1, len(payload), zlib.crc32(payload)))

    def stream_write(self, uc, _address, _size, _data):
        stream, buf, size = (uc.reg_read(reg) for reg in (arm.UC_ARM_REG_R0, arm.UC_ARM_REG_R1, arm.UC_ARM_REG_R2))
        require(stream == self.stream, "unexpected compiled shell stream")
        require(not self.selected, "C shell write occurred while LCD CS was selected")
        chunk = self.image.read(buf, size)
        if self.mode == "raw":
            require(buf == self.image.addr("spi_buffer"), "unexpected compiled shell buffer")
            require(len(self.windows) == len(self.stream_chunks) + 1,
                    "C shell write did not follow a completed LCD read")
            require(size == self.windows[-1][4], "C shell write length differs from LCD DMA length")
        else:
            idx = len(self.stream_chunks)
            if idx == 0:
                require(len(self.windows) == 0 and size == 8,
                        f"RLE8 header write expected 8 B before LCD reads (got {size} B, wins={len(self.windows)})")
            elif idx == 1:
                require(len(self.windows) == 0 and size == 2,
                        f"RLE8 palette-size write expected 2 B before LCD reads (got {size} B)")
            elif idx == 2:
                pal_addr = self.image.addr("config") + H4_CONFIG_PALETTE_OFFSET
                require(len(self.windows) == 0 and buf == pal_addr and size == RLE8_PALETTE_BYTES,
                        f"RLE8 palette write expected 64 B from config._lcd_palette ({pal_addr:#x}), got {buf:#x}+{size}")
            else:
                row_idx = idx - RLE8_PREAMBLE_CHUNKS
                require(buf == self.image.addr("spi_buffer"),
                        f"RLE8 row {row_idx} shell write buffer {buf:#x} != spi_buffer")
                require(len(self.windows) == row_idx + 1,
                        f"RLE8 row {row_idx} shell write did not follow single-row LCD read (wins={len(self.windows)})")
                require(size >= 3, f"RLE8 row {row_idx} shell write too short ({size} B)")
                (packed_len,) = struct.unpack_from("<H", chunk, 0)
                require(size == packed_len + 2,
                        f"RLE8 row {row_idx} shell write size {size} != packed_len+2 ({packed_len + 2})")
        self.stream_chunks.append(chunk)
        self.stream_chunk_meta.append((buf, size))
        uc.reg_write(arm.UC_ARM_REG_R0, size)


def run_stock_capture(elf, frame):
    require(len(frame) == H4_FRAME_BYTES, "incorrect H4 framebuffer size")
    image = ArmImage(elf, "F303")
    peripheral = CapturePeripheral(image, frame)
    batches = H4_HEIGHT // STOCK_ROWS
    image.call(
        "cmd_capture", iargs=(0, 0),
        writable=[(SPI1, 16), (GPIO_BSRR, 4), (DMA_RX, 16), (DMA_TX, 16)],
        entries={
            "lcd_read_memory": batches, "lcd_setWindow": batches,
            "lcd_send_command": 3 * batches, "shell_write": batches,
        },
    )
    wanted = [(0, H4_WIDTH - 1, y, y + STOCK_ROWS - 1, ROW_BYTES * STOCK_ROWS)
              for y in range(0, H4_HEIGHT, STOCK_ROWS)]
    require([window[:5] for window in peripheral.windows] == wanted,
            "C RAMRD windows were not the full framebuffer in ordered two-row reads")
    require(len(peripheral.stream_chunks) == batches, "incomplete C capture stream")
    return b"".join(peripheral.stream_chunks), peripheral.windows


def run_stock_rle8_capture(elf, frame, *, color_cmds=(), palette_override=None, capture_arg=b"1"):
    require(len(frame) == H4_FRAME_BYTES, "incorrect H4 framebuffer size")
    image = ArmImage(elf, "F303")
    cfg_addr = image.addr("config")
    cfg_size = image.sym_size("config")
    pal_addr = cfg_addr + H4_CONFIG_PALETTE_OFFSET
    if color_cmds:
        redraw_addr = image.addr("redraw_request")
        redraw_size = image.sym_size("redraw_request")
        for idx_str, rgb_str in color_cmds:
            a0 = image.alloc(idx_str.encode("ascii") + b"\0")
            a1 = image.alloc(rgb_str.encode("ascii") + b"\0")
            argv = image.alloc(struct.pack("<2I", a0, a1))
            image.call(
                "cmd_color",
                iargs=(2, argv),
                writable=[(cfg_addr, cfg_size), (redraw_addr, redraw_size)],
                # RGBHEX(my_atoui(argv[1])) expands its argument 4x in cb6427c:nanovna.h:1214 (+1 for argv[0]).
                entries={"my_atoui": 5, "request_to_redraw": 1},
            )
        require(struct.unpack("<H", image.read(redraw_addr, 2))[0] != 0,
                "compiled C cmd_color did not set redraw_request")
    if palette_override is not None:
        require(len(palette_override) == RLE8_PALETTE_BYTES, "palette_override must be 64 bytes")
        image.write(pal_addr, palette_override)
    effective_palette = image.read(pal_addr, RLE8_PALETTE_BYTES)

    peripheral = CapturePeripheral(image, frame, mode="rle8")
    arg0 = image.alloc(capture_arg + b"\0")
    argv = image.alloc(struct.pack("<I", arg0))
    image.call(
        "cmd_capture",
        iargs=(1, argv),
        writable=[
            (SPI1, 16), (GPIO_BSRR, 4), (DMA_RX, 16), (DMA_TX, 16),
            (image.addr("spi_buffer"), image.sym_size("spi_buffer")),
        ],
        entries={
            "capture_rle8": 1,
            "lcd_read_memory": H4_HEIGHT,
            "lcd_setWindow": H4_HEIGHT,
            "lcd_send_command": 3 * H4_HEIGHT,
            "packbits": H4_HEIGHT,
            "shell_write": RLE8_PREAMBLE_CHUNKS + H4_HEIGHT,
        },
    )
    wanted = [(0, H4_WIDTH - 1, y, y, ROW_BYTES) for y in range(H4_HEIGHT)]
    require([w[:5] for w in peripheral.windows] == wanted,
            "C RLE8 RAMRD windows were not the full framebuffer in ordered single-row reads")
    require(len(peripheral.stream_chunks) == RLE8_PREAMBLE_CHUNKS + H4_HEIGHT,
            "incomplete C RLE8 capture stream")
    return (
        b"".join(peripheral.stream_chunks),
        [len(chunk) for chunk in peripheral.stream_chunks],
        peripheral.windows,
        effective_palette,
    )


def first_byte_difference(left, right):
    for i, (a, b) in enumerate(zip(left, right)):
        if a != b:
            return i
    if len(left) != len(right):
        return min(len(left), len(right))
    return None


def diagnose_rle8_mismatch(rust_bytes, c_bytes, *, body_only=False):
    """Return a structured first-mismatch diagnosis (never canonicalizes differences)."""
    if body_only:
        rust_body = rust_bytes[RLE8_HEADER_BYTES + RLE8_PALETTE_BYTES :]
        c_body = c_bytes[RLE8_HEADER_BYTES + RLE8_PALETTE_BYTES :]
        offset = first_byte_difference(rust_body, c_body)
        if offset is None:
            return None
        abs_offset = RLE8_HEADER_BYTES + RLE8_PALETTE_BYTES + offset
    else:
        abs_offset = first_byte_difference(rust_bytes, c_bytes)
        if abs_offset is None:
            return None

    diag = {
        "first_mismatched_byte": abs_offset,
        "rust_bytes_len": len(rust_bytes),
        "stock_c_bytes_len": len(c_bytes),
        "rust_byte": rust_bytes[abs_offset] if abs_offset < len(rust_bytes) else None,
        "stock_c_byte": c_bytes[abs_offset] if abs_offset < len(c_bytes) else None,
    }
    if abs_offset < 8:
        diag["section"] = "header"
        return diag
    if abs_offset < RLE8_HEADER_BYTES:
        diag["section"] = "palette_size"
        return diag
    if abs_offset < RLE8_HEADER_BYTES + RLE8_PALETTE_BYTES:
        diag["section"] = "palette"
        diag["palette_index"] = (abs_offset - RLE8_HEADER_BYTES) // 2
        return diag

    # Locate exact row, row-length vs PackBits offset, and decoded palette index diff if parseable.
    try:
        r_parsed, r_end = parse_rle8_stream(rust_bytes, 0)
        c_parsed, c_end = parse_rle8_stream(c_bytes, 0)
        if r_end != len(rust_bytes) or c_end != len(c_bytes):
            diag["section"] = "stream_length"
            return diag
    except ValueError as exc:
        diag["section"] = "framing_error"
        diag["parse_error"] = str(exc)
        return diag

    for y in range(H4_HEIGHT):
        r_len = r_parsed["row_lengths"][y]
        c_len = c_parsed["row_lengths"][y]
        r_pay = r_parsed["row_payloads"][y]
        c_pay = c_parsed["row_payloads"][y]
        if r_len != c_len or r_pay != c_pay:
            diag["row"] = y
            diag["rust_row_len"] = r_len
            diag["stock_c_row_len"] = c_len
            diag["section"] = "row_length" if r_len != c_len else "row_packbits"
            pay_diff = first_byte_difference(r_pay, c_pay)
            diag["row_packbits_byte_offset"] = pay_diff
            r_idx = r_parsed["row_indices"][y]
            c_idx = c_parsed["row_indices"][y]
            idx_diff = first_byte_difference(r_idx, c_idx)
            diag["decoded_indices_equal"] = idx_diff is None
            if idx_diff is not None:
                diag["first_mismatched_column"] = idx_diff
                diag["rust_palette_index"] = r_idx[idx_diff]
                diag["stock_c_palette_index"] = c_idx[idx_diff]
            return diag
    diag["section"] = "stream_length"
    return diag


def first_difference(left, right):
    require(len(left) == len(right) == H4_FRAME_BYTES, "incorrect raw capture payload size")
    return next((i for i, (a, b) in enumerate(zip(left, right)) if a != b), None)


def controls(elf, frame, rust_capture, out):
    rows = [frame[i:i + ROW_BYTES] for i in range(0, len(frame), ROW_BYTES)]
    other = next((i for i, row in enumerate(rows) if row != rows[0]), None)
    pixel = next((i for i in range(0, len(frame), 2) if frame[i] != frame[i + 1]), None)
    require(other is not None and pixel is not None, "frame lacks row or pixel byte-order variation")
    rows[0], rows[other] = rows[other], rows[0]
    reversed_pixel = frame[:pixel] + frame[pixel:pixel + 2][::-1] + frame[pixel + 2:]
    results = {}
    for name, altered_frame, change in (
        ("row-swap", b"".join(rows), {"swapped_rows": [0, other]}),
        ("pixel-byte-swap", reversed_pixel, {"pixel_byte_offset": pixel}),
    ):
        captured, _ = run_stock_capture(elf, altered_frame)
        (out / f"control-{name}.bin").write_bytes(captured)
        offset = first_difference(rust_capture, captured)
        require(captured == altered_frame and offset is not None
                and offset == first_difference(frame, altered_frame),
                f"compiled C {name} control did not reject the altered input")
        results[name] = {**change, "first_mismatched_byte": offset, "row": offset // ROW_BYTES,
                         "column": offset % ROW_BYTES // 2,
                         "stock_c_byte": captured[offset], "rust_byte": rust_capture[offset]}
    return results


def _encode_packbits_literals_only(row_indices):
    out = bytearray()
    for pos in range(0, len(row_indices), 128):
        chunk = row_indices[pos : pos + 128]
        out.append(len(chunk) - 1)
        out.extend(chunk)
    return bytes(out)


def rle8_controls(elf, frame, rust_default_rle8, default_palette_bytes, out):
    rows = [frame[i : i + ROW_BYTES] for i in range(0, len(frame), ROW_BYTES)]
    other = next((i for i, row in enumerate(rows) if row != rows[0]), None)
    pixel = next((i for i in range(0, len(frame), 2) if frame[i] != frame[i + 1]), None)
    require(other is not None and pixel is not None, "frame lacks row or pixel variation")

    results = {}
    # 1. Row swap through compiled stock C capture_rle8.
    swapped = list(rows)
    swapped[0], swapped[other] = swapped[other], swapped[0]
    c_row_swap, _, _, _ = run_stock_rle8_capture(elf, b"".join(swapped))
    (out / "control-rle8-row-swap.bin").write_bytes(c_row_swap)
    diag = diagnose_rle8_mismatch(rust_default_rle8, c_row_swap)
    require(diag is not None and diag.get("row") == 0 and not diag.get("decoded_indices_equal", True),
            f"rle8-row-swap control failed to discriminate at row 0: {diag}")
    results["rle8-row-swap"] = {"swapped_rows": [0, other], **diag}

    # 2. Pixel byte swap through compiled stock C capture_rle8 (creates off-palette pixel -> index 0).
    reversed_pixel = frame[:pixel] + frame[pixel : pixel + 2][::-1] + frame[pixel + 2 :]
    c_px_swap, _, _, _ = run_stock_rle8_capture(elf, reversed_pixel)
    (out / "control-rle8-pixel-byte-swap.bin").write_bytes(c_px_swap)
    diag = diagnose_rle8_mismatch(rust_default_rle8, c_px_swap)
    require(diag is not None and diag.get("row") == pixel // ROW_BYTES
            and diag.get("first_mismatched_column") == (pixel % ROW_BYTES) // 2
            and diag.get("stock_c_palette_index") == 0,
            f"rle8-pixel-byte-swap control failed to discriminate: {diag}")
    results["rle8-pixel-byte-swap"] = {"pixel_byte_offset": pixel, **diag}

    # 3. Palette entry change via compiled stock C cmd_color on unchanged framebuffer.
    c_pal_chg, _, _, _ = run_stock_rle8_capture(elf, frame, color_cmds=[("6", "0x123456")])
    (out / "control-rle8-palette-entry-change.bin").write_bytes(c_pal_chg)
    diag_full = diagnose_rle8_mismatch(rust_default_rle8, c_pal_chg)
    diag_body = diagnose_rle8_mismatch(rust_default_rle8, c_pal_chg, body_only=True)
    require(diag_full is not None and diag_full.get("section") == "palette"
            and diag_full.get("palette_index") == 6,
            f"rle8-palette-entry-change full mismatch unexpected: {diag_full}")
    require(diag_body is not None and diag_body.get("rust_palette_index") == 6
            and diag_body.get("stock_c_palette_index") == 0,
            f"rle8-palette-entry-change body mismatch unexpected: {diag_body}")
    results["rle8-palette-entry-change"] = {"full": diag_full, "body_only": diag_body}

    # 4. Duplicate palette entry earlier in table (unused slot 3 = slot 6 yellow): decoded RGB565 is
    #    byte-identical to `frame`, yet palette bytes AND emitted indices (6 -> 3) both diverge.
    dup_pal = bytearray(default_palette_bytes)
    dup_pal[3 * 2 : 3 * 2 + 2] = default_palette_bytes[6 * 2 : 6 * 2 + 2]
    c_dup, _, _, _ = run_stock_rle8_capture(elf, frame, palette_override=bytes(dup_pal))
    (out / "control-rle8-palette-duplicate-order.bin").write_bytes(c_dup)
    dup_parsed, _ = parse_rle8_stream(c_dup, 0)
    require(decode_rle8_to_rgb565(dup_parsed) == frame,
            "rle8-palette-duplicate-order control should remain RGB565-identical to original frame")
    diag_full = diagnose_rle8_mismatch(rust_default_rle8, c_dup)
    diag_body = diagnose_rle8_mismatch(rust_default_rle8, c_dup, body_only=True)
    require(diag_full is not None and diag_full.get("section") == "palette"
            and diag_full.get("palette_index") == 3,
            f"rle8-palette-duplicate-order full mismatch unexpected: {diag_full}")
    require(diag_body is not None and diag_body.get("rust_palette_index") == 6
            and diag_body.get("stock_c_palette_index") == 3,
            f"rle8-palette-duplicate-order body mismatch unexpected: {diag_body}")
    results["rle8-palette-duplicate-order"] = {
        "decoded_rgb565_identical": True, "full": diag_full, "body_only": diag_body,
    }

    # 5. Equivalent alternate PackBits encoding on row 0 (same palette, same 480x320 indices, same
    #    RGB565 frame, but pure-literal PackBits instead of stock C RLE): must reject on wire diff.
    r_parsed, _ = parse_rle8_stream(rust_default_rle8, 0)
    lit_row0 = _encode_packbits_literals_only(r_parsed["row_indices"][0])
    require(len(lit_row0) != r_parsed["row_lengths"][0], "row 0 has no RLE compression to replace")
    r0_off = RLE8_HEADER_BYTES + RLE8_PALETTE_BYTES
    r0_end = r0_off + 2 + r_parsed["row_lengths"][0]
    alt_stream = rust_default_rle8[:r0_off] + struct.pack("<H", len(lit_row0)) + lit_row0 + rust_default_rle8[r0_end:]
    (out / "control-rle8-packbits-reencode.bin").write_bytes(alt_stream)
    alt_parsed, alt_end = parse_rle8_stream(alt_stream, 0)
    require(alt_end == len(alt_stream) and alt_parsed["row_indices"] == r_parsed["row_indices"]
            and decode_rle8_to_rgb565(alt_parsed) == frame,
            "alternate PackBits stream did not decode identically")
    diag = diagnose_rle8_mismatch(alt_stream, rust_default_rle8)
    require(diag is not None and diag.get("row") == 0 and diag.get("section") == "row_length"
            and diag.get("decoded_indices_equal") is True,
            f"rle8-packbits-reencode-equivalent control failed: {diag}")
    results["rle8-packbits-reencode-equivalent"] = diag

    # 6. Framing negative controls (header magic, palette byte count, bpp, truncated row, trailing byte).
    framing_results = {}
    bad_magic = bytearray(rust_default_rle8); bad_magic[0] ^= 1
    bad_pal_sz = bytearray(rust_default_rle8); bad_pal_sz[8] = 62
    bad_bpp = bytearray(rust_default_rle8); bad_bpp[6] = 4
    trunc_row = rust_default_rle8[:-1]
    for fname, blob, needle in (
        ("bad-magic", bytes(bad_magic), "signature"),
        ("bad-palette-size", bytes(bad_pal_sz), "palette byte count"),
        ("bad-bpp", bytes(bad_bpp), "bpp="),
        ("truncated-row", trunc_row, "truncated"),
    ):
        try:
            parse_rle8_stream(blob, 0)
        except ValueError as exc:
            require(needle in str(exc), f"framing control {fname} wrong error: {exc}")
            framing_results[fname] = str(exc)
        else:
            raise ValueError(f"framing control {fname} unexpectedly passed")
    console_extra = PROMPT + b"capture 1\r\n" + rust_default_rle8 + b"X" + PROMPT
    cerrs = []
    parse_console_replies_rle8(console_extra, [b"capture 1"], H4_FRAME_BYTES, cerrs)
    require(cerrs and "not followed by 'ch> '" in cerrs[0], f"extra-byte framing control failed: {cerrs}")
    framing_results["extra-byte-before-prompt"] = cerrs[0]
    results["rle8-framing"] = framing_results
    return results


def rle8_bundle_and_alias_controls(
    elf, rle8_bundle, scenario, host_sim_bin, rust_default_rle8, alt_stream, out, expected_spi_timing
):
    """Exercise standalone comparator rejection on scenario/reply/receipt tampering and alias-mismatch retention."""
    tmp_root = out / "_rle8_ctrl_tmp"
    shutil.rmtree(tmp_root, ignore_errors=True)
    tmp_root.mkdir(parents=True)
    scn_text = scenario.read_text("utf-8")
    try:
        def expect_reject(name, mutate_fn, needle, *, custom_scn_fn=None):
            mdir = tmp_root / f"bundle_{name}"
            mout = tmp_root / f"out_{name}"
            shutil.copytree(rle8_bundle, mdir)
            scn_to_use = scenario
            if custom_scn_fn is not None:
                scn_to_use = tmp_root / f"scn_{name}.scn"
                scn_to_use.write_text(custom_scn_fn(scn_text), "utf-8")
                man_p = mdir / "manifest.json"
                man_obj = json.loads(man_p.read_text("utf-8"))
                man_obj["scenario_sha256"] = sha256(scn_to_use)
                man_p.write_text(json.dumps(man_obj, indent=2) + "\n", "utf-8")
            if mutate_fn is not None:
                mutate_fn(mdir)
            rehash_bundle(mdir)
            mout.mkdir(parents=True)
            try:
                compare_rle8_bundle(
                    elf, mdir, host_sim_bin, mout, expected_spi_timing=expected_spi_timing,
                    scenario=scn_to_use, run_controls=False,
                )
            except ValueError as exc:
                msg = str(exc)
                require(needle in msg, f"rle8-bundle-validation {name} wrong error (want {needle!r}): {msg}")
                return msg.splitlines()[0]
            raise ValueError(f"rle8-bundle-validation {name} unexpectedly passed")

        def mut_nonempty_color6(d):
            raw = (d / "console.bin").read_bytes()
            needle = b"ch> color 6 0x808080\r\nch> "
            require(needle in raw, "missing color 6 prompt anchor")
            (d / "console.bin").write_bytes(raw.replace(needle, b"ch> color 6 0x808080\r\nERROR\r\nch> ", 1))

        def mut_nonempty_pause(d):
            raw = (d / "console.bin").read_bytes()
            needle = b"ch> pause\r\nch> "
            require(needle in raw, "missing pause prompt anchor")
            (d / "console.bin").write_bytes(raw.replace(needle, b"ch> pause\r\nERROR\r\nch> ", 1))

        def mut_missing_empty_receipts(d):
            lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
            kept = [l for l in lines if " expect-reply -> pass 0 bytes" not in l]
            require(len(lines) - len(kept) == 4, "expected 4 empty expect-reply receipts")
            (d / "events.log").write_text("".join(kept), "utf-8")

        def mut_misassociated_receipt(d):
            lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
            c6 = next(i for i, l in enumerate(lines) if ' send "color 6 0x808080\\r" ' in l)
            moved = lines.pop(c6 + 2)
            cap1 = next(i for i, l in enumerate(lines) if ' send "capture 1\\r" ' in l)
            lines.insert(cap1 + 2, moved)
            (d / "events.log").write_text("".join(lines), "utf-8")

        def mut_missing_color6_receipt(d):
            lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
            c6 = next(i for i, l in enumerate(lines) if ' send "color 6 0x808080\\r" ' in l)
            require(" expect-reply -> pass 0 bytes" in lines[c6 + 2], "missing color 6 receipt")
            lines.pop(c6 + 2)
            (d / "events.log").write_text("".join(lines), "utf-8")

        def mut_reply_receipt_before_wait(d):
            lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
            c6 = next(i for i, l in enumerate(lines) if ' send "color 6 0x808080\\r" ' in l)
            lines[c6 + 1], lines[c6 + 2] = lines[c6 + 2], lines[c6 + 1]
            (d / "events.log").write_text("".join(lines), "utf-8")

        def mut_bad_saveconfig_reply(d):
            raw = (d / "console.bin").read_bytes()
            needle = b"ch> saveconfig\r\nConfig saved\r\nch> "
            require(needle in raw, "missing saveconfig reply anchor")
            (d / "console.bin").write_bytes(raw.replace(needle, b"ch> saveconfig\r\nConfig error\r\nch> ", 1))

        def mut_wrong_saveconfig_receipt_len(d):
            ev = (d / "events.log").read_text("utf-8")
            ev2, n = re.subn(r"expect-reply -> pass 14 bytes", "expect-reply -> pass 13 bytes", ev, count=1)
            require(n == 1, "missing saveconfig receipt anchor")
            (d / "events.log").write_text(ev2, "utf-8")

        def mut_flash_receipt_before_save(d):
            lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
            fl = next(i for i, l in enumerate(lines) if " expect-flash record " in l)
            moved = lines.pop(fl)
            c27 = next(i for i, l in enumerate(lines) if ' send "color 27 0xabcdef\\r" ' in l)
            lines.insert(c27 + 3, moved)
            (d / "events.log").write_text("".join(lines), "utf-8")

        def mut_flash_receipt_before_wait(d):
            lines = (d / "events.log").read_text("utf-8").splitlines(keepends=True)
            fl = next(i for i, l in enumerate(lines) if " expect-flash record " in l)
            moved = lines.pop(fl)
            sc = next(i for i, l in enumerate(lines) if ' send "saveconfig\\r" ' in l)
            lines.insert(sc + 1, moved)
            (d / "events.log").write_text("".join(lines), "utf-8")

        def scn_invalid_wait(txt):
            old = 'send "pause\\r"\nrun until console-wait\n'
            require(old in txt, "missing pause wait anchor")
            return txt.replace(old, 'send "pause\\r"\nrun until console-wait unexpected-token\n', 1)

        def scn_board_f072(txt):
            require("board F303\n" in txt, "missing board F303 anchor")
            return txt.replace("board F303\n", "board F072\n", 1)

        def scn_omit_flash(txt):
            lines = txt.splitlines(keepends=True)
            kept = [l for l in lines if not l.startswith("expect-flash ")]
            require(len(lines) - len(kept) == 1, "missing expect-flash anchor")
            return "".join(kept)

        validation_results = {
            "nonempty-color6-reply": expect_reject("nonempty_color6", mut_nonempty_color6, "cmd[7] b'color 6 0x808080\\r' reply"),
            "nonempty-pause-reply": expect_reject("nonempty_pause", mut_nonempty_pause, "cmd[5] b'pause\\r' reply"),
            "missing-empty-reply-receipts": expect_reject("missing_empty_receipts", mut_missing_empty_receipts, "expect-reply receipts mismatch at receipt#0"),
            "missing-color6-receipt": expect_reject("missing_color6_receipt", mut_missing_color6_receipt, "expect-reply receipts mismatch at receipt#2"),
            "reply-receipt-before-wait": expect_reject("reply_receipt_before_wait", mut_reply_receipt_before_wait, "expect-reply receipt not preceded by send + console-wait"),
            "misassociated-reply-receipt": expect_reject("misassociated_receipt", mut_misassociated_receipt, "expect-reply receipts mismatch at receipt#0"),
            "bad-saveconfig-reply": expect_reject("bad_saveconfig_reply", mut_bad_saveconfig_reply, "cmd[12] b'saveconfig\\r' reply"),
            "wrong-saveconfig-receipt-len": expect_reject("wrong_saveconfig_len", mut_wrong_saveconfig_receipt_len, "expect-reply receipts mismatch at receipt#4"),
            "flash-receipt-before-save": expect_reject("flash_receipt_before_save", mut_flash_receipt_before_save, "expect-flash receipts mismatch at receipt#0"),
            "flash-receipt-before-wait": expect_reject("flash_receipt_before_wait", mut_flash_receipt_before_wait, "expect-flash receipt not preceded by send + console-wait"),
            "invalid-wait-syntax": expect_reject("invalid_wait_syntax", None, "runner parse-scenario rejected", custom_scn_fn=scn_invalid_wait),
            "wrong-board-f072": expect_reject("wrong_board_f072", None, "scenario board 'F072' != 'F303'", custom_scn_fn=scn_board_f072),
            "undeclared-flash-receipt": expect_reject("undeclared_flash_receipt", None, "scenario expect-flash records", custom_scn_fn=scn_omit_flash),
        }

        # Alias mismatch retention control: replace both default `capture 1` and `capture rle`
        # replies with equivalent literal-only PackBits so standalone contract passes and the
        # compiled alias comparison triggers, retaining BOTH original C and Rust streams + JSON.
        alias_bundle = tmp_root / "bundle_alias_mismatch"
        alias_out = out / "control-rle8-alias-mismatch"
        shutil.rmtree(alias_out, ignore_errors=True)
        shutil.copytree(rle8_bundle, alias_bundle)
        raw_console = (alias_bundle / "console.bin").read_bytes()
        for prefix in (b"ch> capture 1\r\n", b"ch> capture rle\r\n"):
            pat = prefix + rust_default_rle8 + PROMPT
            require(pat in raw_console, f"missing default stream anchor {prefix!r}")
            raw_console = raw_console.replace(pat, prefix + alt_stream + PROMPT, 1)
        (alias_bundle / "console.bin").write_bytes(raw_console)
        rehash_bundle(alias_bundle)
        alias_out.mkdir(parents=True)
        try:
            compare_rle8_bundle(
                elf, alias_bundle, host_sim_bin, alias_out, expected_spi_timing=expected_spi_timing,
                scenario=scenario, run_controls=False,
            )
        except ValueError as exc:
            require("capture rle" in str(exc), f"alias mismatch control wrong error: {exc}")
        else:
            raise ValueError("rle8-alias-mismatch-retention control unexpectedly passed")

        diag_path = alias_out / "rle8-mismatch-capture-rle.json"
        rust_retained = alias_out / "rust-rle8-capture-rle.bin"
        c_retained = alias_out / "c-rle8-capture-rle.bin"
        require(diag_path.is_file() and rust_retained.is_file() and c_retained.is_file(),
                "alias mismatch branch did not retain diagnostic JSON and both C/Rust streams")
        diag = json.loads(diag_path.read_text("utf-8"))
        require(diag.get("first_mismatched_byte") == 74 and diag.get("decoded_indices_equal") is True,
                f"alias mismatch diagnostic unexpected: {diag}")
        require(rust_retained.read_bytes() == alt_stream,
                "retained rust-rle8-capture-rle.bin does not match original mutated Rust stream")
        require(c_retained.read_bytes() == rust_default_rle8,
                "retained c-rle8-capture-rle.bin does not match original compiled stock C stream")
        alias_retention_result = {
            "diagnostic": diag,
            "rust_retained_bytes": len(alt_stream),
            "rust_retained_sha256": sha256(rust_retained),
            "c_retained_bytes": len(rust_default_rle8),
            "c_retained_sha256": sha256(c_retained),
            "retained_streams_match_inputs": True,
        }
        return validation_results, alias_retention_result
    finally:
        shutil.rmtree(tmp_root, ignore_errors=True)


def compare_rle8_bundle(
    elf, rle8_bundle, host_sim_bin, out, expected_spi_timing=None, *, scenario=None, run_controls=True
):
    if scenario is None:
        scenario = TESTS / "host-sim" / "scenarios" / "S0_h4_rle8.scn"
    errors, stats = verify_rle8_bundle(
        rle8_bundle, scenario, host_sim_bin, expected_spi_timing=expected_spi_timing
    )
    require(not errors, "\n".join(errors))
    console = (rle8_bundle / "console.bin").read_bytes()
    replies = parse_console_replies_rle8(console, S0_H4_RLE8_COMMANDS, H4_FRAME_BYTES, errors)
    require(not errors, "\n".join(errors))

    flash = (rle8_bundle / "flash.bin").read_bytes()
    cfg_off = H4_CONFIG_ADDR - H4_FLASH_START
    rust_custom_pal = flash[cfg_off + H4_CONFIG_PALETTE_OFFSET : cfg_off + H4_CONFIG_PALETTE_OFFSET + RLE8_PALETTE_BYTES]

    rust_ramrd_lines = [
        line for line in (rle8_bundle / "lcd.trace").read_text("utf-8").splitlines()
        if RAMRD_RE.fullmatch(line.partition(" ")[2])
    ]
    require(len(rust_ramrd_lines) == 5 * H4_HEIGHT,
            f"expected {5 * H4_HEIGHT} RLE8 bundle RAMRD lines, got {len(rust_ramrd_lines)}")
    rust_ramrd_crcs = [
        int(RAMRD_RE.fullmatch(line.partition(" ")[2]).group(6), 16)
        for line in rust_ramrd_lines
    ]

    # Verify raw `capture` on default.rgb565 inside S0_h4_rle8 against compiled stock C cmd_capture(0, 0),
    # and non-numeric `capture rle` against compiled stock C cmd_capture(1, ["rle"]).
    default_frame = (rle8_bundle / "default.rgb565").read_bytes()
    c_raw_default, _ = run_stock_capture(elf, default_frame)
    if replies[2] != c_raw_default:
        (out / "rust-rle8-raw-default.bin").write_bytes(replies[2])
        (out / "c-rle8-raw-default.bin").write_bytes(c_raw_default)
        raise ValueError("S0_h4_rle8 raw capture reply differs from compiled stock C")
    c_rle_alias, _, c_rle_alias_windows, _ = run_stock_rle8_capture(elf, default_frame, capture_arg=b"rle")
    (out / "rust-rle8-capture-rle.bin").write_bytes(replies[4])
    (out / "c-rle8-capture-rle.bin").write_bytes(c_rle_alias)
    (out / "c-rle8-capture-rle-ramrd.trace").write_text(
        "\n".join(
            f"2E x={x0}..{x1} y={y0}..{y1} px={length // 2} crc={crc:08x}"
            for x0, x1, y0, y1, length, crc in c_rle_alias_windows
        ) + "\n",
        "utf-8",
    )
    alias_mismatch = diagnose_rle8_mismatch(replies[4], c_rle_alias)
    if alias_mismatch is not None:
        (out / "rle8-mismatch-capture-rle.json").write_text(json.dumps(alias_mismatch, indent=2) + "\n", "utf-8")
        raise ValueError(f"stock C and Rust RLE8 capture (capture rle) differ: {json.dumps(alias_mismatch)}")
    require(
        [w[5] & 0xFFFFFFFF for w in c_rle_alias_windows] == rust_ramrd_crcs[2 * H4_HEIGHT : 3 * H4_HEIGHT],
        "capture rle: C RAMRD row CRCs differ from Rust lcd.trace RAMRD CRCs",
    )
    require(replies[3] == replies[4], "S0_h4_rle8 `capture rle` differs from `capture 1`")

    case_specs = [
        ("default", 3, 1, "default.rgb565", (), None),
        ("unmapped", 9, 3, "unmapped.rgb565", S0_H4_RLE8_COLOR_CMDS, rust_custom_pal),
        ("custom", 10, 4, "custom.rgb565", S0_H4_RLE8_COLOR_CMDS, rust_custom_pal),
    ]
    cases_report = {}
    default_c_pal = None
    for case_name, cmd_idx, ramrd_slot, frame_name, color_cmds, expect_flash_pal in case_specs:
        frame = (rle8_bundle / frame_name).read_bytes()
        rust_stream = replies[cmd_idx]
        c_stream, chunk_sizes, c_windows, c_pal = run_stock_rle8_capture(elf, frame, color_cmds=color_cmds)
        if case_name == "default":
            default_c_pal = c_pal
        (out / f"rust-rle8-{case_name}.bin").write_bytes(rust_stream)
        (out / f"c-rle8-{case_name}.bin").write_bytes(c_stream)
        (out / f"c-rle8-{case_name}-ramrd.trace").write_text(
            "\n".join(
                f"2E x={x0}..{x1} y={y0}..{y1} px={length // 2} crc={crc:08x}"
                for x0, x1, y0, y1, length, crc in c_windows
            ) + "\n",
            "utf-8",
        )
        if expect_flash_pal is not None:
            require(c_pal == expect_flash_pal,
                    f"{case_name}: compiled stock C cmd_color palette differs from Rust flash.bin Config.palette")
        c_crcs = [w[5] & 0xFFFFFFFF for w in c_windows]
        r_crcs = rust_ramrd_crcs[ramrd_slot * H4_HEIGHT : (ramrd_slot + 1) * H4_HEIGHT]
        require(c_crcs == r_crcs, f"{case_name}: C RAMRD row CRCs differ from Rust lcd.trace RAMRD CRCs")

        mismatch = diagnose_rle8_mismatch(rust_stream, c_stream)
        if mismatch is not None:
            (out / f"rle8-mismatch-{case_name}.json").write_text(json.dumps(mismatch, indent=2) + "\n", "utf-8")
            raise ValueError(f"stock C and Rust RLE8 capture ({case_name}) differ: {json.dumps(mismatch)}")

        parsed, _ = parse_rle8_stream(c_stream, 0)
        require(parsed["palette_bytes"] == c_pal, f"{case_name}: stream palette bytes != C config._lcd_palette")
        if case_name != "unmapped":
            require(decode_rle8_to_rgb565(parsed) == frame, f"{case_name}: lossless RGB565 decode mismatch")
        cases_report[case_name] = {
            "frame_sha256": hashlib.sha256(frame).hexdigest(),
            "palette_sha256": hashlib.sha256(c_pal).hexdigest(),
            "stream_sha256": hashlib.sha256(c_stream).hexdigest(),
            "stream_bytes": len(c_stream),
            "c_ramrd_windows": len(c_windows),
            "c_stream_chunks": len(chunk_sizes),
            "preamble_chunk_bytes": chunk_sizes[:RLE8_PREAMBLE_CHUNKS],
            "min_row_bytes": min(parsed["row_lengths"]),
            "max_row_bytes": max(parsed["row_lengths"]),
            "lit_packets": parsed["lit_packets"],
            "rle_packets": parsed["rle_packets"],
            "used_indices": sorted({b for row in parsed["row_indices"] for b in row}),
            "unmapped_pixels": stats["rle8"][case_name]["unmapped_pixels"],
            "capture_rle_alias_identical": (replies[3] == replies[4]) if case_name == "default" else None,
            "capture_rle_alias_stream_sha256": hashlib.sha256(c_rle_alias).hexdigest() if case_name == "default" else None,
        }

    ctrl = {}
    if run_controls:
        ctrl = rle8_controls(elf, default_frame, replies[3], default_c_pal, out)
        alt_stream = (out / "control-rle8-packbits-reencode.bin").read_bytes()
        bundle_val, alias_ret = rle8_bundle_and_alias_controls(
            elf, rle8_bundle, scenario, host_sim_bin, replies[3], alt_stream, out, expected_spi_timing
        )
        ctrl["rle8-bundle-validation"] = bundle_val
        ctrl["rle8-alias-mismatch-retention"] = alias_ret

    return {
        "scenario_sha256": sha256(scenario),
        "rust_bundle_manifest_sha256": sha256(rle8_bundle / "manifest.json"),
        "rust_console_sha256": sha256(rle8_bundle / "console.bin"),
        "rust_lcd_trace_sha256": sha256(rle8_bundle / "lcd.trace"),
        "rust_flash_sha256": sha256(rle8_bundle / "flash.bin"),
        "raw_default_capture_sha256": hashlib.sha256(c_raw_default).hexdigest(),
        "expect_replies_verified": stats.get("expect_replies_verified"),
        "expect_reply_receipts_verified": stats.get("expect_reply_receipts_verified"),
        "expect_flash_receipts_verified": stats.get("expect_flash_receipts_verified"),
        "cases": cases_report,
        "controls": ctrl,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--c-elf", required=True, type=Path)
    parser.add_argument("--arm-objcopy", required=True, type=Path)
    parser.add_argument("--rust-bundle", type=Path, default=None)
    parser.add_argument("--rle8-bundle", type=Path, default=None)
    parser.add_argument("--rle8-scenario", type=Path, default=None)
    parser.add_argument("--host-sim-bin", required=True, type=Path)
    parser.add_argument("--expected-spi-timing", default=None)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    require(args.rust_bundle is not None or args.rle8_bundle is not None,
            "at least one of --rust-bundle or --rle8-bundle is required")
    args.out.mkdir(parents=True)

    load_image = args.out / "stock-h4.bin"
    subprocess.run([args.arm_objcopy, "-O", "binary", args.c_elf, load_image], check=True)
    require(sha256(load_image) == STOCK_H4_SHA256, "C ELF does not contain the pinned stock H4 image")

    report = {
        "c_elf_sha256": sha256(args.c_elf),
        "c_load_image_sha256": sha256(load_image),
        "rust_host_sim_sha256": sha256(args.host_sim_bin),
    }
    if args.rust_bundle is not None:
        scenario = TESTS / "host-sim" / "scenarios" / "S0_h4.scn"
        errors, stats = verify_bundle(
            args.rust_bundle, scenario, args.host_sim_bin, expected_spi_timing=args.expected_spi_timing
        )
        require(not errors, "\n".join(errors))
        console = (args.rust_bundle / "console.bin").read_bytes()
        replies = parse_console_replies(console, S0_H4_COMMANDS, H4_FRAME_BYTES, errors)
        require(not errors, "\n".join(errors))
        rust_capture = replies[S0_H4_COMMANDS.index(b"capture")]
        frame = (args.rust_bundle / "main.rgb565").read_bytes()
        c_capture, windows = run_stock_capture(args.c_elf, frame)
        (args.out / "shared-frame.rgb565").write_bytes(frame)
        (args.out / "rust-capture.bin").write_bytes(rust_capture)
        (args.out / "c-capture.bin").write_bytes(c_capture)
        rust_windows = [
            line for line in (args.rust_bundle / "lcd.trace").read_text().splitlines()
            if RAMRD_RE.fullmatch(line.partition(" ")[2])
        ]
        require(len(rust_windows) == stats["lcd_ramrd_verified_rows"],
                "exported Rust RAMRD trace does not match the verified record count")
        for name, trace in (
            ("c-ramrd.trace", [
                f"2E x={x0}..{x1} y={y0}..{y1} px={length // 2} crc={crc:08x}"
                for x0, x1, y0, y1, length, crc in windows
            ]),
            ("rust-ramrd.trace", rust_windows),
        ):
            (args.out / name).write_text("\n".join(trace) + "\n")

        offset = first_difference(rust_capture, c_capture)
        require(offset is None, f"stock C and Rust raw capture differ at byte {offset}")
        report.update({
            "rust_bundle_manifest_sha256": sha256(args.rust_bundle / "manifest.json"),
            "rust_console_sha256": sha256(args.rust_bundle / "console.bin"),
            "rust_lcd_trace_sha256": sha256(args.rust_bundle / "lcd.trace"),
            "scenario_sha256": sha256(scenario),
            "frame_sha256": sha256(args.out / "shared-frame.rgb565"),
            "capture_sha256": sha256(args.out / "c-capture.bin"),
            "capture_bytes": len(c_capture),
            "c_ramrd_windows": len(windows),
            "c_rows_per_ramrd": STOCK_ROWS,
            "c_stream_chunks": len(windows),
            "c_stream_chunk_bytes": [window[4] for window in windows],
            "rust_ramrd_windows": len(rust_windows),
            "rust_rows_per_ramrd": 1,
            "controls": controls(args.c_elf, frame, rust_capture, args.out),
        })
        print(f"H4 raw capture: {len(c_capture)} matching bytes, "
              f"C {len(windows)} two-row reads and stream writes, "
              f"Rust {report['rust_ramrd_windows']} single-row reads")
        for name, control in report["controls"].items():
            print(f"{name} control rejected at byte {control['first_mismatched_byte']}")

    if args.rle8_bundle is not None:
        rle8_report = compare_rle8_bundle(
            args.c_elf, args.rle8_bundle, args.host_sim_bin, args.out,
            expected_spi_timing=args.expected_spi_timing,
            scenario=args.rle8_scenario,
        )
        report["rle8"] = rle8_report
        (args.out / "rle8-comparison.json").write_text(json.dumps(rle8_report, indent=2) + "\n")
        for cname, cinfo in rle8_report["cases"].items():
            print(
                f"H4 RLE8 capture ({cname}): {cinfo['stream_bytes']} matching bytes "
                f"(C {cinfo['c_ramrd_windows']} single-row reads, {cinfo['c_stream_chunks']} stream writes, "
                f"lit={cinfo['lit_packets']}, rle={cinfo['rle_packets']}, unmapped_px={cinfo['unmapped_pixels']})"
            )
        print(f"H4 RLE8 controls passed: {', '.join(rle8_report['controls'].keys())}")

    (args.out / "comparison.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
