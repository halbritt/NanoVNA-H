"""Compare S0_h4 raw capture with the compiled stock F303 capture handler."""

import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import zlib

from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, arm_const as arm

from verify_f303 import (
    H4_FRAME_BYTES, H4_HEIGHT, H4_WIDTH, RAMRD_RE, S0_H4_COMMANDS,
    parse_console_replies, verify_bundle,
)

TESTS = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(TESTS / "reference-c" / "arm"))
from armexec import ArmImage  # noqa: E402


# cb6427c9 F303 production load image, as pinned in reference-c/run.sh.
STOCK_H4_SHA256 = "27f04d97de38d83ed37bd26868fda08506741401e0ba5407b1a5f63777c3d1af"
ROW_BYTES = H4_WIDTH * 2
STOCK_ROWS = 2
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

    def __init__(self, image, frame):
        self.image = image
        self.frame = frame
        self.selected = False
        self.data_mode = True
        self.rx_pending = False
        self.dma_done = False
        self.spi_bytes = []
        self.windows = []
        self.stream_chunks = []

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
        require(rx_port == tx_port == SPI_DR and rx_len == tx_len == len(payload)
                and rx_dest == self.image.addr("spi_buffer")
                and self.image.read(tx_src, 1) == b"\xff",
                "unexpected C capture DMA endpoints or byte count")
        self.image.write(rx_dest, payload)
        for channel in (DMA_RX, DMA_TX):
            self.image.write(channel + 4, bytes(4))
        self.dma_done = True
        self.windows.append((x0, x1, y0, y1, len(payload), zlib.crc32(payload)))

    def stream_write(self, uc, _address, _size, _data):
        stream, buf, size = (uc.reg_read(reg) for reg in (arm.UC_ARM_REG_R0, arm.UC_ARM_REG_R1, arm.UC_ARM_REG_R2))
        require(stream == self.stream and buf == self.image.addr("spi_buffer"),
                "unexpected compiled shell stream or buffer")
        require(not self.selected and len(self.windows) == len(self.stream_chunks) + 1,
                "C shell write did not follow a completed LCD read")
        require(size == self.windows[-1][4], "C shell write length differs from LCD DMA length")
        self.stream_chunks.append(self.image.read(buf, size))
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--c-elf", required=True, type=Path)
    parser.add_argument("--arm-objcopy", required=True, type=Path)
    parser.add_argument("--rust-bundle", required=True, type=Path)
    parser.add_argument("--host-sim-bin", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True)

    load_image = args.out / "stock-h4.bin"
    subprocess.run([args.arm_objcopy, "-O", "binary", args.c_elf, load_image], check=True)
    require(sha256(load_image) == STOCK_H4_SHA256, "C ELF does not contain the pinned stock H4 image")
    scenario = TESTS / "host-sim" / "scenarios" / "S0_h4.scn"
    errors, stats = verify_bundle(args.rust_bundle, scenario, args.host_sim_bin)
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
    report = {
        "c_elf_sha256": sha256(args.c_elf),
        "c_load_image_sha256": sha256(load_image),
        "rust_host_sim_sha256": sha256(args.host_sim_bin),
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
    }
    (args.out / "comparison.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"H4 raw capture: {len(c_capture)} matching bytes, "
          f"C {len(windows)} two-row reads and stream writes, "
          f"Rust {report['rust_ramrd_windows']} single-row reads")
    for name, control in report["controls"].items():
        print(f"{name} control rejected at byte {control['first_mismatched_byte']}")


if __name__ == "__main__":
    main()
