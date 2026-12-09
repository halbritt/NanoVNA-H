"""Inject H4 RF faults at the I2Cv2 register boundary of the linked image."""

import json
import struct
from pathlib import Path

from boot import TIMER
from boundary import I2c

SYNTH, CODEC = 0x60, 0x18


class RfBus(I2c):
    def __init__(self, uc):
        super().__init__(uc, 6, addresses=(CODEC, SYNTH))
        self.reject_address = SYNTH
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
            self.transfers[-1][-1].append(value & 0xff)

    def reset_trace(self):
        self.transfers.clear()
        self.timings.clear()
        self.sleeps.clear()

    def clk1(self, harmonic=1):
        registers = {}
        for slave, _, _, _, failed, payload in self.transfers:
            if not failed and slave == SYNTH and payload:
                registers.update(enumerate(payload[1:], start=payload[0]))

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
    def __init__(self, bus):
        self.bus = bus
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
            assert len(codec_init) == self.coordinated["boot_h4_codec_i2c_writes"]
            assert [e[-1] for e in codec_init[:3]] == [b"\x00\x00", b"\x01\x01", b"\x04\x43"]
            assert reset_ticks in bus.sleeps
            assert codec_init[2][3] - codec_init[1][3] >= reset_ticks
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

    def before_audio_interrupt(self):
        if self.pass_number == 14 and self.bus.transfers:
            assert not self.bus.transfers[-1][4], "acquisition continued after codec select NACK"

    def next_pass(self, passes, wakeups, usb, output):
        if passes <= self.pass_number:
            return None
        self.pass_number = passes
        bus = self.bus

        def reply(command, result=b""):
            expected = command + b"\r\n" + result + b"ch> "
            assert output.endswith(expected), output[-1024:]

        if passes == 0:
            assert bus.timings == [self.working], bus.timings
            bus.reset_trace()
        elif passes == 1:
            assert not wakeups, "RF recovery waited for an audio callback"
            self.check_reinit()
            print("H4 retry without DMA: synth before 31 codec writes, reset sleep 101 ticks", flush=True)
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
            bus.reset_trace()
            usb.extend(b"power 3\r")
        elif passes == 7:
            reply(b"power 3")
            assert len(bus.transfers) == self.generator["redundant_set_power_i2c_txns"]
            self.audio = True
            return "idle audio"
        elif passes == 8:
            self.audio = False
            assert wakeups > self.previous_wakeups + 1, "missing DMA verification"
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
            return "done"
        return None
