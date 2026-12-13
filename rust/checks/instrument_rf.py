"""Inject H4 RF faults at the I2Cv2 register boundary of the linked image."""

import json
import struct
from pathlib import Path

from boot import TIMER
from boundary import I2c
from instrument_flash import load_oracle

SYNTH, CODEC = 0x60, 0x18

# AppState layout, derived from the Embassy full-DWARF pair
# (CARGO_PROFILE_RELEASE_DEBUG=2 build of nanovna-h4-embassy
# --features instrument, readelf --debug-dump=info, 2026-12-11):
# AppState<401> byte_size 22812 with sweep_mode@0, capture@1,
# dma_recovery@5, props@28, config@16280, measured@16396;
# Properties<401> byte_size 16252 (power@31, calibration_power@32,
# calibration_data@208, checksum@16248); Config byte_size 116
# (mode@20, bandwidth@26, band_mode@108); DmaRecovery Idle=0,
# DisplayGrid=1, FrozenGrid=2, Verify=3.  The within-record offsets
# match the C-oracle layout-F303.vec used by instrument_flash, so
# PROPS_SIZE comes from that oracle and the two nm symbols the
# Embassy link already exports (T13_APP, and config as the
# `.set config, T13_APP + CONFIG_OFFSET` alias in main_arm.rs)
# must satisfy config - T13_APP == 28 + PROPS_SIZE; the classes
# below assert it instead of assuming the retained addresses.
PROPS_SIZE = load_oracle()[1]["properties_t"][1]
APP_PROPS_OFFSET = 28


def app_layout(symbols):
    """(T13_APP, config, properties) addresses, layout-checked."""
    app, config = symbols["T13_APP"], symbols["config"]
    assert config - app == APP_PROPS_OFFSET + PROPS_SIZE, (
        f"AppState layout changed: config-T13_APP={config - app}, "
        f"expected props@{APP_PROPS_OFFSET} + {PROPS_SIZE} B record "
        "(re-derive from the DWARF pair, see header comment)"
    )
    return app, config, app + APP_PROPS_OFFSET


class RfBus(I2c):
    def __init__(self, uc, *, boot_nack):
        super().__init__(uc, 6, addresses=(CODEC, SYNTH))
        self.reject_address = SYNTH if boot_nack else None
        self.registers = {}
        self.selects_before_fault = None
        self.transfers = []
        self.timings = []
        self.sleeps = []

    def write(self, uc, access, address, size, value, arg):
        super().write(uc, access, address, size, value, arg)
        offset = address - self.base
        if offset == 0x10:
            self.timings.append(value)
        elif offset == 4 and value & (1 << 13):
            slave = (value >> 1) & 0x7f
            count = (value >> 16) & 0xff
            self.failing = slave == self.reject_address
            if self.selects_before_fault is not None and slave == CODEC and count == 5:
                self.failing |= self.selects_before_fault == 0
                self.selects_before_fault = max(0, self.selects_before_fault - 1)
            tick, = struct.unpack("<I", uc.mem_read(TIMER + 0x24, 4))
            timing, = struct.unpack("<I", uc.mem_read(self.base + 0x10, 4))
            self.transfers.append((slave, count, timing, tick, self.failing, bytearray()))
        elif offset == 0x28:
            slave, _, _, _, _, payload = self.transfers[-1]
            payload.append(value & 0xff)
            if slave == SYNTH and self.remaining == 0:
                self.registers.update(enumerate(payload[1:], start=payload[0]))

    def reset_trace(self):
        self.transfers.clear()
        self.timings.clear()
        self.sleeps.clear()

    def clk1(self, harmonic=1):
        registers = self.registers

        def ratio(base):
            p3 = ((registers[base + 5] & 0xf0) << 12) | (
                registers[base] << 8
            ) | registers[base + 1]
            p1 = ((registers[base + 2] & 3) << 16) | (
                registers[base + 3] << 8
            ) | registers[base + 4]
            p2 = ((registers[base + 5] & 15) << 16) | (
                registers[base + 6] << 8
            ) | registers[base + 7]
            return (p1 + 512 + p2 / p3) / 128

        control = registers[17]
        pll = 34 if control & 0x20 else 26
        rdiv = 1 << ((registers[52] >> 4) & 7)
        frequency = 26_000_000 * ratio(pll) / ratio(50) / rdiv * harmonic
        return frequency, control & 3


class RfRecovery:
    def __init__(self, bus, symbols, card):
        self.bus = bus
        self.app, self.config, self.properties = app_layout(symbols)
        self.card = card
        self.save_notices = 0
        self.calibration = None
        fixture = (
            Path(__file__).resolve().parents[2]  # c-source-guard: allow (checked-in RF/DMA JSON fixture only)
            / "tests/reference-c-h4-4837afc/fixtures/h4-4837afc-rf-dma-recovery.json"
        )
        cases = {case["id"]: case for case in json.loads(fixture.read_text())["cases"]}
        self.coordinated = cases["rf_i2c_boot_and_band_change_coordinated_recovery"]
        self.generator = cases["rf_i2c_paused_generator_freq_and_power_replay"]
        self.initial, self.working = (int(v, 16) for v in self.coordinated["recovery_i2c_timings"])
        self.pass_number = -1
        self.audio = False
        self.previous_wakeups = 0

    def audio_started(self):
        transfers = self.bus.transfers
        writes = sum(event[0] == CODEC for event in transfers)
        print(f"H4 boot after first synth NACK: {writes} codec transactions", flush=True)
        assert writes == self.coordinated["codec_writes_skipped_when_synth_failed"], (
            "codec addressed after failed synth init"
        )
        assert len(transfers) == 1 and transfers[0][0] == SYNTH and transfers[0][4]
        self.bus.reject_address = None
        self.bus.reset_trace()

    def check_reinit(self, *, succeeds=True, replay=False):
        bus = self.bus
        assert bus.timings == [self.initial, self.working], bus.timings
        codec_init = [e for e in bus.transfers if e[0] == CODEC and e[2] == self.initial]
        assert codec_init and bus.transfers[0][0] == SYNTH
        first_codec = bus.transfers.index(codec_init[0])
        assert all(
            e[0] == SYNTH and e[2] == self.initial and not e[4]
            for e in bus.transfers[:first_codec]
        )
        assert codec_init == bus.transfers[first_codec:first_codec + len(codec_init)]
        expected_sleeps = self.coordinated[
            "recovery_success_sleeps_ms" if succeeds else "failed_codec_retry_sleeps_ms"
        ]
        sleeps_ms = [ticks // 100 for ticks in bus.sleeps if ticks in (1000, 20000)]
        assert sleeps_ms == expected_sleeps, bus.sleeps
        reset_ticks = self.coordinated["codec_post_reset_delay_ticks"]
        if succeeds:
            # Deliberate warm-init deviation (COMPAT.md): init_h4 first
            # powers the ADC/divider/PLL paths down (7 writes, Page 0
            # registers conf_data already writes, power bit cleared),
            # then the C reset + init sequence the fixture counts.
            prefix = [
                b"\x00\x00", b"\x51\x02", b"\x0b\x02", b"\x0c\x04",
                b"\x12\x02", b"\x13\x04", b"\x05\x00",
            ]
            assert len(codec_init) == self.coordinated["boot_h4_codec_i2c_writes"] + len(prefix)
            assert [e[-1] for e in codec_init[:len(prefix)]] == prefix
            assert [e[-1] for e in codec_init[len(prefix):len(prefix) + 3]] == [
                b"\x00\x00", b"\x01\x01", b"\x04\x43",
            ]
            assert reset_ticks in bus.sleeps
            assert codec_init[len(prefix) + 2][3] - codec_init[len(prefix) + 1][3] >= reset_ticks
            assert all(not e[4] for e in bus.transfers)
        else:
            assert len(codec_init) == 1 and codec_init[0][4]
            assert reset_ticks not in bus.sleeps
        remainder = bus.transfers[first_codec + len(codec_init):]
        if replay:
            assert remainder and all(e[2] == self.working for e in remainder)
        else:
            assert not remainder

    def check_output(self, frequency, power, *, harmonic=1):
        actual, drive = self.bus.clk1(harmonic)
        assert abs(actual - frequency) < 100 and drive == power, (actual, drive, frequency, power)
        print(f"H4 CLK1 register decode: {actual:.0f} Hz, drive bits {drive}", flush=True)

    def calibration_snapshot(self):
        image = self.bus.uc.mem_read(self.properties, PROPS_SIZE)
        return (
            bytes(image[12:20]), bytes(image[32:33]), bytes(image[34:38]),
            bytes(image[208:-4]), bytes(self.bus.uc.mem_read(self.config + 26, 2)),
        )

    def seed_calibration(self):
        # Seal a valid slot at the native H4 address. The actual recall command
        # must install it, including all five 401-point coefficient arrays.
        image = bytearray(self.bus.uc.mem_read(self.properties, PROPS_SIZE))
        struct.pack_into("<5I", image, 0, 0x434f4e54, 10_000_000, 12_000_000, 9_000_000, 13_000_000)
        struct.pack_into("<H", image, 26, 21)
        image[32] = 2
        struct.pack_into("<HH", image, 34, 401, 0x01e1)
        for term in range(5):
            for point in range(401):
                phase = (point + 1) / 4096
                real, imag = (1 + phase, -phase) if term in (2, 3) else (phase, -(term + 1) / 64)
                struct.pack_into("<ff", image, 208 + (term * 401 + point) * 8, real, imag)
        checksum = 0
        for word, in struct.iter_unpack("<I", image[:-4]):
            checksum = (((checksum << 1) | (checksum >> 31)) + word) & 0xffffffff
        struct.pack_into("<I", image, len(image) - 4, checksum)
        self.bus.uc.mem_write(0x08023800, bytes(image))
        return bytes(image[208:-4])

    def seed_paused_frequency_capture(self):
        uc = self.bus.uc
        # The C fixture starts with only CH0 valid and the RF fault latched.
        # Seed that capture and its grid before the instrument retries RF setup.
        assert uc.mem_read(self.app + 5, 1) == b"\x01"  # DisplayGrid from the calibration failure.
        uc.mem_write(self.app + 1, b"\x01")  # CH0 is the only captured channel.
        uc.mem_write(self.app + 5, b"\x00")  # Idle before the RF retry enters Verify.
        uc.mem_write(self.config + 116, struct.pack("<ff", 0.25, -0.125) * 21)
        mode, = struct.unpack("<H", uc.mem_read(self.config + 20, 2))
        uc.mem_write(self.config + 20, struct.pack("<H", mode | 1))  # Automatic file names.
        self.set_time_domain(False)

    def set_time_domain(self, enabled):
        address = self.properties + 24
        mode, = struct.unpack("<H", self.bus.uc.mem_read(address, 2))
        self.bus.uc.mem_write(address, struct.pack("<H", (mode & ~1) | int(enabled)))

    def sd_activity(self):
        return len(self.card.commands), self.card.reads, self.card.writes, self.card.idle_bytes

    def before_audio_interrupt(self):
        if self.pass_number == 14 and self.bus.transfers:
            assert not self.bus.transfers[-1][4], "acquisition continued after codec select NACK"

    def next_pass(self, passes, wakeups, usb, output):
        if passes <= self.pass_number:
            return None
        self.pass_number = passes
        bus = self.bus

        def tap(x, y):
            usb.extend(f"touch {x} {y}\rrelease\r".encode())

        def reply(command, result=b""):
            expected = command + b"\r\n" + result + b"ch> "
            assert output.endswith(expected), output[-1024:]

        if passes == 0:
            assert bus.timings == [self.working], bus.timings
            bus.reset_trace()
        elif passes == 1:
            assert not wakeups, "RF recovery waited for an audio callback"
            self.check_reinit()
            print("H4 retry without DMA: synth before 38 codec writes, reset sleep 101 ticks", flush=True)
            usb.extend(b"pause\rsweep 10000000 12000000 21\r")
        elif passes == 2:
            self.audio = True
            return "idle audio"
        elif passes == 3:
            self.audio = False
            assert wakeups > 1, "the initial grid still lacks verified DMA"
            bus.reset_trace()
            usb.extend(b"power 1\rfreq 40000000\r")
        elif passes == 4:
            reply(b"freq 40000000")
            self.check_output(40_000_000, 1)
            bus.reject_address = SYNTH
            bus.reset_trace()
            usb.extend(b"power 3\r")
        elif passes == 5:
            reply(b"power 3")
            assert bus.transfers[-1][0] == SYNTH and bus.transfers[-1][4]
            bus.reject_address = None
            bus.reset_trace()
            self.previous_wakeups = wakeups
        elif passes == 6:
            assert wakeups == self.previous_wakeups
            self.check_reinit(replay=True)
            self.check_output(
                self.generator["replayed_freq_hz"], self.generator["replayed_clk1_drive_bits"]
            )
            self.audio = True
            return "idle audio"
        elif passes == 7:
            self.audio = False
            assert wakeups > self.previous_wakeups + 1, "missing DMA verification"
            assert bus.uc.mem_read(self.app + 5, 1) == b"\x00"  # DmaRecovery::Idle
            bus.reset_trace()
            usb.extend(b"power 3\r")
        elif passes == 8:
            reply(b"power 3")
            assert len(bus.transfers) == self.generator["redundant_set_power_i2c_txns"], (
                "redundant paused power transferred I2C after DMA verification", bus.transfers
            )
            print("H4 repeated power after DMA verification issued zero transfers", flush=True)
            bus.reject_address = SYNTH
            usb.extend(b"freq 50000000\r")
        elif passes == 9:
            reply(b"freq 50000000")
            assert bus.transfers[-1][0] == SYNTH and bus.transfers[-1][4]
            bus.reject_address = None
            bus.reset_trace()
        elif passes == 10:
            self.check_reinit(replay=True)
            self.check_output(
                self.generator["replayed_new_freq_hz"], self.generator["replayed_new_freq_power"]
            )
            bus.reject_address = CODEC
            bus.reset_trace()
            usb.extend(b"freq 700000000\r")
        elif passes == 11:
            reply(b"freq 700000000")
            assert len(bus.transfers) == 1, bus.transfers
            slave, count, timing, _, failed, _ = bus.transfers[0]
            assert (slave, count, timing, failed) == (CODEC, 3, self.working, True)
            bus.reset_trace()
        elif passes == 12:
            self.check_reinit(succeeds=False)
            bus.reject_address = None
            bus.reset_trace()
        elif passes == 13:
            self.check_reinit(replay=True)
            self.check_output(700_000_000, 3, harmonic=3)
            self.audio = True
            return "idle audio"
        elif passes == 14:
            # Make valid DMA available if the instrument incorrectly starts it.
            self.audio = True
            self.previous_wakeups = wakeups
            bus.selects_before_fault = 1
            bus.reset_trace()
            usb.extend(b"scan_bin 700000000 701000000 2 7\r")
        elif passes == 15:
            self.audio = False
            assert bus.transfers[-1][0:2] == (CODEC, 5) and bus.transfers[-1][4]
            assert wakeups > self.previous_wakeups, "first channel was never acquired"
            selects = [e for e in bus.transfers if e[0:2] == (CODEC, 5)]
            assert [e[4] for e in selects] == [False, True]
            reply(b"scan_bin 700000000 701000000 2 7", b"Trace unavailable\r\n")
            bus.selects_before_fault = None
            usb.extend(b"data 0\r")
        elif passes == 16:
            reply(b"data 0", b"Trace unavailable\r\n")
            assert not usb
            self.audio = True
            return "idle audio"
        elif passes == 17:
            self.audio = False
            usb.extend(b"data 0\r")
        elif passes == 18:
            rows = output.rsplit(b"data 0\r\n", 1)[-1].removesuffix(b"ch> ").splitlines()
            assert len(rows) == 2 and all(len(row.split()) == 2 for row in rows), rows
            for row in rows:
                tuple(map(float, row.split()))
            print("H4 second-channel NACK withheld binary output; DMA restored the two-point grid",
                  flush=True)
            self.seed_terms = self.seed_calibration()
            usb.extend(b"recall 0\r")
        elif passes == 19:
            self.calibration = self.calibration_snapshot()
            grid, power, points_and_status, terms, _ = self.calibration
            assert grid == struct.pack("<II", 9_000_000, 13_000_000)
            assert power == b"\x02" and terms == self.seed_terms
            points, status = struct.unpack("<HH", points_and_status)
            assert points == 401 and status & 0x01e1 == 0x01e1
            self.previous_wakeups = wakeups
            bus.selects_before_fault = 0
            bus.reset_trace()
            usb.extend(b"cal open\r")
        elif passes == 20:
            reply(b"cal open", b"Trace unavailable\r\n")
            assert wakeups == self.previous_wakeups
            assert bus.transfers[-1][:2] == (CODEC, 5) and bus.transfers[-1][4]
            assert self.calibration_snapshot() == self.calibration
            print("H4 calibration NACK preserved 16,040 term bytes, grid, power, status and bandwidth",
                  flush=True)
            bus.selects_before_fault = None
            bus.reset_trace()
            usb.extend(b"resume\r")
        elif passes == 21:
            reply(b"resume")
            assert not bus.transfers
            assert bus.uc.mem_read(self.properties + 31, 1)[0] == 3
            usb.extend(b"power 2\r")
        elif passes == 22:
            reply(b"power 2")
            assert not bus.transfers, "power did not dispatch before RF recovery"
            assert wakeups == self.previous_wakeups
            assert bus.uc.mem_read(self.properties + 31, 1)[0] == 2
            print("H4 queued power dispatched ahead of RF recovery with zero DMA wakes", flush=True)
            usb.extend(b"pause\r")
        elif passes == 23:
            reply(b"pause")
            self.seed_paused_frequency_capture()
            self.sd_before = self.sd_activity()
            self.media_before = bytes(self.card.media)
        elif passes in (24, 28, 32):
            assert bus.uc.mem_read(self.app + 5, 1) == b"\x03"  # Verify
            tap(140, 80)
        elif passes == 25:
            tap(450, 6 * 33 + 16)  # SD CARD, retained when the menu reopens.
        elif passes in (26, 30, 34):
            save_item = 2 if passes == 26 else 1
            tap(450, save_item * 38 + 19)  # SAVE S2P or SAVE S1P
        elif passes in (27, 31):
            assert self.save_notices == (1 if passes == 27 else 2), (passes, self.save_notices, usb, output[-500:])
            assert self.sd_activity() == self.sd_before
            assert self.card.media == self.media_before
            assert wakeups == self.previous_wakeups
            self.set_time_domain(passes == 27)
        elif passes == 35:
            assert self.save_notices == 3
            assert self.card.writes > self.sd_before[2]
            header = b"!File created by NanoVNA\r\n# Hz S RI R 50\r\n"
            _, match, data = bytes(self.card.media).partition(header)
            assert match
            rows = data.split(b"\r\n", 21)[:21]
            assert len(rows) == 21
            for index, row in enumerate(rows):
                assert tuple(map(float, row.split())) == (10_000_000 + index * 100_000, 0.25, -0.125)
            assert wakeups == self.previous_wakeups
            print("H4 UI saved existing CH0 and rejected missing CH1/time-domain exports before SD traffic or DMA",
                  flush=True)
            return "done"
        return None

class RfPower:
    """Drive the real paused console and power menu on a healthy H4 bootstrap."""

    def __init__(self, bus, symbols, case):
        self.bus = bus
        self.app, self.config, self.properties = app_layout(symbols)
        self.case = case
        self.audio = False
        self.pass_number = -1

    def audio_started(self):
        self.check_clk1(26_000_000, 0)

    def before_audio_interrupt(self):
        raise AssertionError("paused power probe unexpectedly acquired DMA")

    def check_clk1(self, frequency, power):
        actual, drive = self.bus.clk1()
        assert abs(actual - frequency) < 1 and drive == power, (actual, drive, frequency, power)

    def next_pass(self, passes, wakeups, usb, output):
        self.pass_number = passes
        bus = self.bus
        app = self.app
        assert wakeups == 0

        def reply(command):
            assert output.endswith(command + b"\r\nch> "), output[-500:]

        def tap(x, y):
            usb.extend(f"touch {x} {y}\rrelease\r".encode())

        if passes == 0:
            assert bus.uc.mem_read(self.properties + 31, 1) == b"\xff"  # Boot AUTO.
            # Start before the first sweep, with acquisition held so the boot
            # synth cache remains untouched until the shell consumes pause.
            bus.uc.mem_write(app, b"\x00")
            bus.reset_trace()
            usb.extend(b"pause\r")
            if self.case == "rf-power-stale":
                usb.extend(b"power 1\rfreq 40000000\r")
        elif self.case == "rf-power-auto":
            if passes == 1:
                reply(b"pause")
                assert not bus.transfers
                usb.extend(b"power 255\r")
            elif passes == 2:
                reply(b"power 255")
                wrote_pll_reset = any(
                    slave == SYNTH and data and data[0] == 177
                    for slave, _, _, _, failed, data in bus.transfers if not failed
                )
                assert wrote_pll_reset, "clean boot AUTO did not program the paused synthesizer"
                assert bus.uc.mem_read(self.config + 108, 1) == b"\x02"
                # C 4837afc band_strategy_37H_SJWCH5351 selects 6 mA at 26 MHz.
                self.check_clk1(26_000_000, 2)
                print("H4 clean-boot AUTO moved CLK1 from 2 mA to 6 mA at 26 MHz", flush=True)
                return "done"
        elif passes == 1:
            reply(b"freq 40000000")
            self.check_clk1(40_000_000, 1)
            bus.reset_trace()
            usb.extend(b"resume\rpower 3\rpause\r")
        elif passes == 2:
            reply(b"pause")
            assert bus.uc.mem_read(self.properties + 31, 1) == b"\x03"
            assert not bus.transfers, "the running power request reached the hardware"
            self.check_clk1(40_000_000, 1)
            usb.extend(b"power 3\r")
        elif passes == 3:
            reply(b"power 3")
            assert bus.transfers, "paused console skipped a stale hardware drive"
            self.check_clk1(40_000_000, 3)
            print("H4 paused console corrected stale CLK1 drive from 1 to 3 at 40 MHz", flush=True)
            bus.reset_trace()
            usb.extend(b"resume\rpower 1\rpause\r")
        elif passes == 4:
            reply(b"pause")
            assert bus.uc.mem_read(self.properties + 31, 1) == b"\x01"
            assert not bus.transfers
            self.check_clk1(40_000_000, 3)
            tap(140, 80)
        elif passes == 5:
            tap(450, 3 * 33 + 16)  # CALIBRATE in the top menu.
        elif passes == 6:
            tap(450, 38 + 19)  # POWER in the calibration menu.
        elif passes == 7:
            tap(450, 2 * 38 + 19)  # 4 mA, the stored value for drive bits 1.
        elif passes == 8:
            assert bus.transfers, "paused UI skipped a stale hardware drive"
            self.check_clk1(40_000_000, 1)
            print("H4 paused UI corrected stale CLK1 drive from 3 to 1 at 40 MHz", flush=True)
            return "done"
        return None
