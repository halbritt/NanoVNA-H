"""Measure a linked NanoVNA instrument pass on its thread stack in Unicorn."""

import argparse
from collections import deque
import math
import re
import struct
from pathlib import Path

from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
from unicorn import arm_const as reg

from boot import FLASH, RTC, TIMER, elapse_sleep, run
from boundary import I2c
from instrument_flash import (
    BAUD,
    CR,
    ERASED_SLOT,
    GRID,
    KEYS,
    LOCK,
    NEIGHBOR_GRID,
    NEIGHBOR_SLOT,
    PAGE,
    SLOT,
    THRESHOLD,
    FlashModel,
    check_config,
    check_slot,
    load_oracle,
    programmed_halfwords,
)
from instrument_modal import ModalConsole, VERSION
from instrument_rf import RfBus, RfPower, RfRecovery
from instrument_display import DisplayRecords
from spi_model import SdCard, SpiDma
from stack import disk_image


def listing_media():
    media = disk_image()
    # Clusters 2 and 3 each end a one-sector file in this FAT12 image.
    for fat_sector in (1, 10):
        offset = fat_sector * 512 + 3
        media[offset : offset + 3] = b"\xff\xff\xff"
    entries = (
        (b"BETA    S1P", 2, 7),
        (b"SKIP    TXT", 0, 0),
        (b"ALPHA   S1P", 3, 311),
    )
    for slot, (name, cluster, size) in enumerate(entries):
        struct.pack_into(
            "<11sB14xHI", media, 19 * 512 + 32 * slot, name, 0x20, cluster, size
        )
    return media


# The H4 scan scenario feeds pure 12 kHz IF tones (nanovna.h: AUDIO_ADC_FREQ_K
# 192, FREQUENCY_IF_K 12), so the DSP table step is 1/16 cycle per frame and
# each 48-frame half-buffer holds exactly three cycles. Expected gammas are
# computed from the fed integer samples with the C definitions in dsp.c,
# not from firmware output: the int16 table at 32700 scale (dsp.c
# generate_DSP_Table, truncation like the C float-to-int conversion), the
# F303 int64 accumulation (dsp_process), and gamma = Samp/Ref exactly as in
# calculate_gamma. The 32700 scale cancels in the ratio; the firmware f32
# division is then judged against this exact-reference gamma with the T02
# F303 bound 10.001 * 2**-24 * |gamma| (VERIFICATION.md section 3.3), plus
# 1e-9 on text replies for the 9-decimal %f rounding.
SCAN_GAMMAS = (0.5 + 0.0j, 0.0 + 0.25j)  # reflection (S11), transmission (S21)
SCAN_START, SCAN_STOP = 10_000_000, 12_000_000
REFLECTION_SELECT = bytes([0x37, 0x04, 0x00, 0x04, 0xC0])
TRANSMISSION_SELECT = bytes([0x37, 0x40, 0x00, 0x10, 0x0C])


def scan_tone(gamma, reference=8000):
    """One 48-frame half-buffer whose measured lane has phasor ratio gamma."""
    pairs = []
    for n in range(48):
        angle = 2.0 * math.pi * n / 16.0
        ref = round(reference * math.cos(angle))
        smp = round(reference * (gamma.real * math.cos(angle) + gamma.imag * math.sin(angle)))
        pairs.append((ref, smp))
    return pairs


def _f32(value):
    return struct.unpack("<f", struct.pack("<f", value))[0]


def expected_gamma(pairs):
    """Exact-reference gamma over one fed half-buffer (dsp.c definitions).

    Table entries replicate the C int16 truncation at 32700 scale and the
    sums are exact integers, as in the F303 int64 accumulator; only the
    final Samp/Ref division is floating point.
    """
    ss = sc = rs = rc = 0
    for n, (ref, smp) in enumerate(pairs):
        angle = 2.0 * math.pi * (n + 0.5) / 16.0
        sin_t = int(_f32(math.sin(angle)) * 32700)
        cos_t = int(_f32(math.cos(angle)) * 32700)
        ss += smp * sin_t
        sc += smp * cos_t
        rs += ref * sin_t
        rc += ref * cos_t
    rr = rs * rs + rc * rc
    return complex((sc * rc + ss * rs) / rr, (ss * rc - sc * rs) / rr)


def scan_bound(want, text):
    """T02 F303 exact-reference bound, plus text %f rounding when text."""
    return 10.001 * 2**-24 * abs(want) + (1e-9 if text else 0.0)


def scan_frequencies(start, stop, points):
    """getFrequency grid (main.c set_frequencies, compiled variant)."""
    if points <= 1:
        return [start]
    steps = points - 1
    delta, error = divmod(stop - start, steps)
    return [start + delta * i + (steps // 2 + error * i) // steps for i in range(points)]


SCAN_ROW_RE = re.compile(
    rb"(\d+) (-?\d+\.\d{9}) (-?\d+\.\d{9}) (-?\d+\.\d{9}) (-?\d+\.\d{9}) "
)


def check_scan_values(rows, points, gammas, text):
    """rows: per point (frequency, (s11, s21)) parsed from a scan reply."""
    assert len(rows) == points, f"{len(rows)} rows for {points} points"
    for (freq, pair), want_freq in zip(rows, scan_frequencies(SCAN_START, SCAN_STOP, points)):
        assert freq == want_freq, (freq, want_freq)
        for got, want in zip(pair, gammas):
            assert abs(got - want) <= scan_bound(want, text), (got, want)


def check_scan_text(segment, points, gammas):
    # C prints "%u %f %f %f %f \r\n" per point (main.c cmd_scan): CRLF line
    # endings, single-space separators, one trailing space, 9 decimals.
    assert segment.endswith(b"\r\n"), segment[-16:]
    rows = []
    for line in segment[:-2].split(b"\r\n"):
        match = SCAN_ROW_RE.fullmatch(line)
        assert match, line
        freq, s11r, s11i, s21r, s21i = match.groups()
        rows.append((int(freq), (complex(float(s11r), float(s11i)),
                                 complex(float(s21r), float(s21i)))))
    check_scan_values(rows, points, gammas, text=True)


def check_scan_binary(segment, points, gammas):
    mask, count = struct.unpack_from("<HH", segment, 0)
    assert (mask, count) == (0x87, points), (mask, count)
    assert len(segment) == 4 + points * 20, len(segment)
    rows = []
    for i in range(points):
        freq, s11r, s11i, s21r, s21i = struct.unpack_from("<Iffff", segment, 4 + i * 20)
        rows.append((freq, (complex(s11r, s11i), complex(s21r, s21i))))
    check_scan_values(rows, points, gammas, text=False)


def check_scan_framing(stream, marks_ends, commands):
    """Exact contiguous framing: banner, then echo + segment + prompt each."""
    banner = b"\r\nNanoVNA Shell\r\nch> "
    assert stream.startswith(banner), stream[:32]
    assert marks_ends[0][0] == len(banner), marks_ends[0][0]
    for i, ((mark, end), command) in enumerate(zip(marks_ends, commands)):
        echo = command[:-1] + b"\r\n"
        assert stream[mark:mark + len(echo)] == echo, (i, stream[mark:mark + 40])
        assert stream[end:end + 4] == b"ch> ", (i, stream[end:end + 8])
        if i + 1 < len(marks_ends):
            assert marks_ends[i + 1][0] == end + 4, (i, marks_ends[i + 1][0], end)
    assert marks_ends[-1][1] + 4 == len(stream), (marks_ends[-1][1], len(stream))


def fill_output_queue(uc, symbols, serial=False):
    """Fill the linked CDC output queue on a separate fixture stack."""
    saved = uc.context_save()
    scratch = 0x21002000
    uc.mem_map(scratch, 8192)
    registers = (
        reg.UC_ARM_REG_R0,
        reg.UC_ARM_REG_R1,
        reg.UC_ARM_REG_R2,
        reg.UC_ARM_REG_R3,
    )

    def call(address, *args):
        uc.context_restore(saved)
        uc.reg_write(reg.UC_ARM_REG_PSP, scratch + 8192)
        for register, value in zip(registers, args):
            uc.reg_write(register, value)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(address | 1, FLASH, count=150000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
        return uc.reg_read(reg.UC_ARM_REG_R0)

    try:
        driver = symbols["USBD1"]
        uc.mem_write(driver, b"\x04")  # USB_ACTIVE, as in checks/transport.py.
        callback = int.from_bytes(uc.mem_read(symbols["observed_usb"], 4), "little")
        call(callback, driver, 2)  # USB_EVENT_CONFIGURED
        accepted = call(symbols["vna_stream_write"], int(serial), scratch, 1024, 0)
        assert 0 < accepted < 1024
        assert call(symbols["vna_stream_write"], int(serial), scratch, 1, 0) == 0
    finally:
        uc.context_restore(saved)
        uc.mem_unmap(scratch, 8192)


def check_audio_wait_entry(uc, symbols, h4):
    saved = uc.context_save()
    halts = []

    def stop(machine, pc, size, arg):
        halts.append(pc)
        machine.emu_stop()

    halt = symbols["chSysHalt"]
    hook = uc.hook_add(UC_HOOK_CODE, stop, begin=halt, end=halt)
    try:
        masks = [(reg.UC_ARM_REG_PRIMASK, 1), (reg.UC_ARM_REG_XPSR, (1 << 24) | 16)]
        if h4:
            masks.append((reg.UC_ARM_REG_BASEPRI, 0x40))
        for register, value in masks:
            uc.context_restore(saved)
            uc.reg_write(register, value)
            uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
            uc.emu_start(symbols["vna_wait_for_interrupt"] | 1, FLASH, count=120)
            assert halts == [halt], (register, value)
            halts.clear()
    finally:
        uc.hook_del(hook)
        uc.context_restore(saved)


def measure_audio_wait_frames(uc, symbols, h4):
    # Run the linked code twice. Preserve the original kernel queue for the
    # subsequent instrument run; the second call reuses the first alarm.
    saved = uc.context_save()
    ram = 0x20000000
    memory = bytes(uc.mem_read(ram, 0xa000 if h4 else 0x4000))
    timer = bytes(uc.mem_read(TIMER, 0x50))
    start = symbols["vna_wait_for_interrupt"]
    end = min(addr for addr in symbols.values() if addr > start)
    wfi = start + bytes(uc.mem_read(start, end - start)).index(b"\x30\xbf")
    top = uc.reg_read(reg.UC_ARM_REG_PSP)
    low = top
    arms = 0

    def trace(machine, pc, size, arg):
        nonlocal low, arms
        low = min(low, machine.reg_read(reg.UC_ARM_REG_PSP))
        if pc == symbols["chVTDoSetI"]:
            arms += 1
        if pc == wfi:
            assert machine.reg_read(reg.UC_ARM_REG_PRIMASK) == 1
            machine.reg_write(reg.UC_ARM_REG_PC, pc + 2 | 1)

    hook = uc.hook_add(UC_HOOK_CODE, trace)
    depths = []
    try:
        for _ in range(2):
            low = top
            uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
            uc.emu_start(start | 1, FLASH, count=2000)
            assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
            assert uc.reg_read(reg.UC_ARM_REG_PRIMASK) == 0
            depths.append(top - low)
        assert arms == 1 and depths[0] >= depths[1] > 0
    finally:
        uc.hook_del(hook)
        uc.mem_write(ram, memory)
        uc.mem_write(TIMER, timer)
        uc.context_restore(saved)
    print(f"Audio wait PSP increment: first {depths[0]} B, armed {depths[1]} B")


def experiment(
    path,
    diagnostic=False,
    *,
    h4=False,
    scenario="version",
    capture_unavailable=False,
    flash_phase=0,
    flash_seed=None,
    flash_defaults=None,
):
    dma_test = scenario == "dma-recovery"
    scan_test = scenario == "scan"
    rf_recovery_test = scenario == "rf-recovery"
    rf_power_test = scenario.startswith("rf-power-")
    rf_test = rf_recovery_test or rf_power_test
    flash_test = scenario == "flash-persistence"
    assert h4 or not (dma_test or scan_test or rf_test or flash_test)
    if flash_test and flash_phase == 0:
        # Save on one modeled machine, then boot fresh machines that
        # preserve only the saved-data flash area (instrument_flash).
        constants, layout = load_oracle()
        size = constants["SAVE_FULL_AREA_SIZE"]
        # Dirty (non-erased) target pages force the save path to erase:
        # with an all-0xFF seed a missing erase would be invisible.
        seed = bytearray(b"\xff" * size)
        slot_bytes = constants["SAVE_PROP_CONFIG_SIZE"]
        for dirty in (SLOT, NEIGHBOR_SLOT):
            seed[dirty * slot_bytes : (dirty + 1) * slot_bytes] = bytes(slot_bytes)
        seed[size - PAGE :] = bytes(PAGE)
        saved, defaults = experiment(
            path,
            diagnostic,
            h4=h4,
            scenario=scenario,
            flash_phase=1,
            flash_seed=bytes(seed),
        )
        experiment(
            path,
            diagnostic,
            h4=h4,
            scenario=scenario,
            flash_phase=2,
            flash_seed=saved,
            flash_defaults=defaults,
        )
        corrupted = bytearray(saved)
        checksum_at = (
            constants["SAVE_CONFIG_ADDR"]
            - constants["SAVE_PROP_CONFIG_ADDR"]
            + layout["config_t.checksum"][0]
        )
        corrupted[checksum_at] ^= 1
        experiment(
            path,
            diagnostic,
            h4=h4,
            scenario=scenario,
            flash_phase=3,
            flash_seed=bytes(corrupted),
            flash_defaults=defaults,
        )
        print("H4 flash persistence: save, reset restore and checksum fallback passed")
        return
    uc, symbols = run(
        path,
        h4,
        stop_at_instrument=True,
        saved_storage=flash_seed if flash_test else None,
    )
    modal = ModalConsole(h4, scenario) if scenario in ("script-busy", "save-wait", "script-display", "script-display-uart") else None
    saved_baud = None
    if scenario == "version" or (modal and modal.serial):
        # Seal the actual default config with a non-default rate and cold boot
        # again. The Rust constructor has to restore this record before sdStart.
        saved_baud = 57600
        config = bytearray(uc.mem_read(symbols["config"], 116))
        struct.pack_into("<I", config, 0, 0x434F4E56)
        struct.pack_into("<I", config, 96, saved_baud)
        if scenario == "version":
            config[20] |= 1 << 6  # VNA_MODE_BACKUP
            config[29] = 18  # Flash brightness, distinct from the RTC value.
        if modal and modal.serial:
            config[20] |= 4  # Config.mode, VNA_MODE_CONNECTION
        checksum = 0
        for (word,) in struct.iter_unpack("<I", config[:-4]):
            checksum = (((checksum << 1) | (checksum >> 31)) + word) & 0xffffffff
        struct.pack_into("<I", config, 112, checksum)
        uc, symbols = run(path, h4, stop_at_instrument=True, saved_config=bytes(config))
        assert int.from_bytes(uc.mem_read(symbols["config"] + 96, 4), "little") == saved_baud
        if scenario == "version":
            # The constructor restored flash. The instrument must apply backup
            # registers before handing control to the retained console startup.
            assert uc.mem_read(symbols["config"] + 29, 1)[0] == 18
            mode = struct.unpack_from("<H", config, 20)[0]
            uc.mem_write(RTC + 0x50, struct.pack("<5I", 37 << 25, 0, 0, 0, mode))

    flash = None
    flash_result = None
    flash_defaults_out = None
    flash_neighbor = None
    flash_code = None
    flash_stage = 0
    if flash_test:
        constants, layout = load_oracle()
        storage_start = constants["SAVE_PROP_CONFIG_ADDR"]
        config_size = layout["config_t"][1]
        boot_config = bytes(uc.mem_read(symbols["config"], config_size))
        baud_at = layout["config_t._serial_speed"][0]
        threshold_at = layout["config_t._harmonic_freq_threshold"][0]
        if flash_phase == 1:
            flash_defaults_out = boot_config
        elif flash_phase == 2:
            # The constructor restored the Phase 1 record before startup.
            saved_baud = BAUD
            assert struct.unpack_from("<I", boot_config, baud_at)[0] == BAUD
            assert struct.unpack_from("<I", boot_config, threshold_at)[0] == THRESHOLD
        else:
            # Corrupted checksum: boot keeps the default config image.
            assert boot_config == flash_defaults
        flash_code = bytes(uc.mem_read(FLASH, storage_start - FLASH))
        flash = FlashModel(storage_start, flash_seed)
        flash.install(uc)

    check_audio_wait_entry(uc, symbols, h4)
    if scenario == "version":
        measure_audio_wait_frames(uc, symbols, h4)

    def word(address):
        return int.from_bytes(uc.mem_read(address, 4), "little")

    if h4:
        # Unicorn maps the startup's CPACR write into MMIO. Enable the same
        # coprocessors in its CPU model before the first hard-float instruction.
        cpacr = word(0xE000ED88)
        assert cpacr & (0xF << 20) == 0xF << 20
        uc.reg_write(reg.UC_ARM_REG_C1_C0_2, cpacr)
        uc.reg_write(reg.UC_ARM_REG_FPEXC, 1 << 30)

    def write(address, value):
        uc.mem_write(address, struct.pack("<I", value & 0xFFFFFFFF))

    def regs():
        return [
            uc.reg_read(r)
            for r in (reg.UC_ARM_REG_R0, reg.UC_ARM_REG_R1, reg.UC_ARM_REG_R2)
        ]

    def finish(result):
        uc.reg_write(reg.UC_ARM_REG_R0, result)
        uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR))

    ptop = symbols["__process_stack_end__"]
    pbase = symbols["__process_stack_base__"]
    mtop = symbols["__main_stack_end__"]
    mbase = symbols["__main_stack_base__"]
    reserve = ptop - pbase
    if diagnostic:
        # Same instructions with an isolated emulator-only PSP for paths exceeding the reservation.
        region = 0x21000000
        uc.mem_map(region, 8192)
        uc.mem_write(region, b"\xa5" * 8192)
        pbase, ptop = region, region + 8192
        uc.reg_write(reg.UC_ARM_REG_PSP, ptop)
    lows = [ptop, mtop]
    exception_low = ptop
    location = [0, 0]
    scheduling = None
    irq = False
    wakeups = 0
    pushed = False
    button_pass = None
    button_reads = 0
    display_cells = 0
    usb_input = bytearray()
    rtc_writes = []
    rtc_init_polls = 0
    if scenario == "version":
        usb_input.extend(b"time b 0x230229 0x123456\rtime\rtime b 0x23fa7f 0xaa6aff\rtime\rtime d 11\rversion\rinfo\r")

        def rtc_write(machine, access, address, size, value, unused):
            assert size == 4
            rtc_writes.append((address, value))
        def rtc_busy(machine, access, address, size, value, unused):
            nonlocal rtc_init_polls
            if len(rtc_writes) == 4:
                # Hold INITF low on the third command, after the two successful writes.
                flags, = struct.unpack("<I", machine.mem_read(address, 4))
                machine.mem_write(address, struct.pack("<I", flags & ~(1 << 6)))
                rtc_init_polls += 1

        uc.hook_add(UC_HOOK_MEM_WRITE, rtc_write, begin=RTC, end=RTC + 7)
        uc.hook_add(UC_HOOK_MEM_READ, rtc_busy, begin=RTC + 0x0c, end=RTC + 0x0c)
    output = bytearray()
    dma_phase = 0
    scan_phase = 0
    scan_queued = False
    scan_mark = 0
    scan_segments = []
    scan_channel = 0
    scan_sent_at = 0
    scan_swapped = False
    scan_commands = (
        b"scan 10000000 12000000 21 7\r",
        b"scan_bin 10000000 12000000 21 7\r",
        b"scan 10000000 12000000 401 7\r",
        b"scan_bin 10000000 12000000 401 7\r",
        b"scan 10000000 12000000 21 7\r",  # channel-swap control
    )
    scan_points = (21, 21, 401, 401, 21)
    scan_binary = (False, True, False, True, False)
    # Swapped tones make every binary phase and the last text phase
    # distinguishable from the preceding reply, so a stale dump fails.
    scan_swap_phases = (1, 3, 4)
    scan_phases = []  # (output mark, segment end, bus mark, wakeup mark)
    scan_bus_mark = 0
    scan_wakeup_mark = 0
    late_wait_ticks = 0
    dump_start_waits = 0
    freq_start_writes = 0
    queue_waits = []
    filling_queue = False
    unknown = b"no_such_cmd"
    command_sent = False
    frame_bytes = (480 * 320 if h4 else 320 * 240) * 2
    session_generation = symbols.get("usb_generation")
    if session_generation:
        write(session_generation, 1)
    card = SdCard(modal.media() if modal else listing_media() if scenario == "sd-list" else disk_image())
    startup = []
    boot_colors = set()

    def exchange(chip, data, receiving):
        nonlocal display_cells
        if chip == "display":
            if len(data) >= 512 and not receiving:
                display_cells += 1
            if not startup and not receiving and len(data) >= 32:
                boot_colors.update(c for c in (b"\x07\xff", b"\xff\xff") if c in data)
            return bytes(len(data))
        return card.exchange(chip, data, receiving)

    spi = SpiDma(uc, exchange)
    records = DisplayRecords(uc, symbols, spi) if modal and modal.display else None
    spi.submissions = deque(maxlen=256)
    bus = RfBus(uc, boot_nack=rf_recovery_test) if rf_test else I2c(uc, 0, addresses=(0x18, 0x60))
    rf = None
    if rf_recovery_test:
        rf = RfRecovery(bus, symbols, card)
    elif rf_power_test:
        rf = RfPower(bus, symbols, scenario)

    def stack_write(machine, access, addr, size, value, arg):
        nonlocal scheduling
        index = 1 if irq else 0
        top = mtop if irq else ptop
        if addr < lows[index] and addr < top:
            lows[index] = addr
            location[index] = machine.reg_read(reg.UC_ARM_REG_PC)
        if (irq and addr < mbase) or (not irq and addr < pbase):
            scheduling = "overflow"
            machine.emu_stop()

    # In Unicorn 2.1.4 a write hook in a Thumb-2 IT block can perturb ITSTATE.
    # On H4 read the stack paint after the run, as the board does at a halt.
    if not h4:
        uc.hook_add(
            UC_HOOK_MEM_WRITE,
            stack_write,
            begin=mbase,
            end=symbols["__process_stack_end__"] - 1,
        )
        if diagnostic:
            uc.hook_add(UC_HOOK_MEM_WRITE, stack_write, begin=pbase, end=ptop - 1)

    adc_bases = (0x50000000, 0x50000100) if h4 else (0x40012400,)
    adc_control = {base + 8 for base in adc_bases}
    adc_data = {base + 0x40 for base in adc_bases}

    def mmio(machine, access, addr, size, value, arg):
        if addr == TIMER + 0x24:
            write(addr, word(addr) + 1)
        elif addr in adc_control:  # End regular conversions, calibration and stop.
            write(addr, word(addr) & ~((1 << 31) | (1 << 4) | (1 << 2)))
        elif addr in adc_data:  # Finite nonzero VBAT/VREF and no physical touch.
            write(addr, 1600)

    write(0x1FFFF7BA, 1600)
    for address in {TIMER + 0x24} | adc_control | adc_data:
        uc.hook_add(UC_HOOK_MEM_READ, mmio, begin=address, end=address)
    write(0x40013008, 2)
    # A regular tone with finite reference power is sufficient to exercise both DSP lanes.
    block = [(8000, 4000), (0, 0), (-8000, -4000), (0, 0)] * 24
    uc.mem_write(
        symbols["audio_dma"], b"".join(struct.pack("<hh", *pair) for pair in block)
    )
    names = [
        "sd_lld_setbaudrate",
        "sduStart",
        "usbStart",
        "initI2S",
        "vna_cdc_connected",
        "vna_stream_read",
        "vna_stream_write",
        "chThdSleep",
        "vna_stack_guards",
        "vna_gpio_get",
        "chSysHalt",
    ]
    ports = {symbols[n]: n for n in names}
    if rf_recovery_test:
        notice, = (addr for name, addr in symbols.items() if "saved_notice" in name)
        ports[notice] = "rf save notice"
    if scenario == "version":
        ports[symbols["vna_start_console"]] = "console start"
    if modal:
        modal.observe_dialog(uc, symbols)
        ports[symbols["oqWriteTimeout" if modal.serial else "obqWriteTimeout"]] = "output queue"
        if modal.display:
            ports[symbols["vna_uart_display_write"]] = "UART display"
        ports[symbols["_port_switch"] + (8 if h4 else 12)] = "saved switch"
    if scenario == "queue-full" or modal:
        ports[symbols["chThdEnqueueTimeoutS"]] = "queue wait"
    start = symbols["vna_wait_for_interrupt"]
    end = min(addr for addr in symbols.values() if addr > start)
    code = bytes(uc.mem_read(start, end - start))
    wfi = start + code.index(b"\x30\xbf")
    # DSB immediately before WFI; CPSIE i after it releases the pending IRQ.
    assert bytes(uc.mem_read(wfi - 4, 4)) == b"\xbf\xf3\x4f\x8f"
    resumed = start + code.index(b"\x62\xb6", wfi - start + 2) + 2
    ports[wfi - 4] = "handoff window"
    ports[wfi] = "WFI"
    ports[resumed] = "unmasked"
    ports[symbols["chVTDoSetI"]] = "arm timer"
    ports[symbols["vna_audio_timeout"]] = "deadline callback"
    if flash_test:
        ports[symbols["flash_erase_pages"]] = "flash erase"
        ports[symbols["vna_flash_program"]] = "flash program"

    seen_bauds = []
    arms = timeouts = waits = 0
    armed = False
    pending_irq = None

    def boundary(machine, pc, size, arg):
        nonlocal scheduling, button_reads, pending_irq, armed, arms, timeouts, waits
        nonlocal button_pass, dma_phase, late_wait_ticks, dump_start_waits, freq_start_writes
        nonlocal scan_phase, scan_queued, scan_mark, scan_swapped, scan_bus_mark, scan_wakeup_mark
        nonlocal flash_stage, flash_result, flash_neighbor
        name = ports[pc]
        if name == "rf save notice":
            rf.save_notices += 1
            return
        if name == "output queue":
            modal.queue = machine.reg_read(reg.UC_ARM_REG_R0)
            return
        if filling_queue and name in (
            "vna_cdc_connected",
            "vna_stream_write",
            "queue wait",
        ):
            return
        if name == "console start":
            brightness = uc.mem_read(symbols["config"] + 29, 1)[0]
            assert brightness == 37, f"RTC brightness at console start: {brightness}"
            startup.append(name)
        elif name == "sd_lld_setbaudrate":
            if saved_baud is not None:
                assert machine.reg_read(reg.UC_ARM_REG_R1) == saved_baud
                seen_bauds.append(saved_baud)
        elif name in ("sduStart", "usbStart", "initI2S"):
            if name == "sduStart":
                assert len(boot_colors) == 2, "USB started before both boot text colors"
            if rf and name == "initI2S":
                rf.audio_started()
            startup.append(name)
        elif name == "chThdSleep":
            ticks = machine.reg_read(reg.UC_ARM_REG_R0)
            if startup and startup[-1] != "initI2S" and ticks in (10000, 20000):
                startup.append(ticks)
            if modal:
                modal.on_delay(ticks, usb_input)
            elapse_sleep(machine)
            if rf:
                bus.sleeps.append(ticks)
                if rf.audio and 0 < ticks <= 25:
                    scheduling = "sleep audio"
                    machine.emu_stop()
            elif dma_test and 0 < ticks <= 25:
                if dma_phase == 4:
                    late_wait_ticks += ticks
                elif dma_phase == 6:
                    scheduling = "sleep audio"
                    machine.emu_stop()
            elif h4 and not dma_test and not flash_test and not modal and wakeups and 0 < ticks <= 100:
                # The codec also runs during scheduler sleeps. After the modeled
                # full CDC queue wait, the firmware can be waiting for a new DMA
                # callback without entering the ordinary acquisition WFI.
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
        elif name in ("vna_stream_write", "UART display"):
            if name == "UART display":
                source, count, _ = regs()
                assert modal.serial
            else:
                uart, source, count = regs()
                assert bool(uart) == bool(modal and modal.serial)
            if records:
                data = bytes(machine.mem_read(source, count))
                if modal.transfer_record(data, records):
                    return
                finish(count)
                return
            if modal and modal.injected:
                modal.observe_write(bytes(machine.mem_read(source, count)))
                return  # Execute the linked USB writer.
            assert count <= 4096 and len(output) + count <= frame_bytes + 4096
            if (
                scenario == "queue-full"
                and not queue_waits
                and output.endswith(unknown + b"\r\n")
            ):
                # Let the first formatted reply write use the real full queue.
                prefix = bytes(machine.mem_read(source, count))
                assert prefix and (unknown + b"?\r\n").startswith(prefix)
                return
            output.extend(uc.mem_read(source, count))
            finish(count)
        elif name == "saved switch":
            if modal.sleep:
                depth = ptop - machine.reg_read(reg.UC_ARM_REG_PSP)
                modal.switch_depth = max(modal.switch_depth, depth)
                scheduling = "wake writer"
                machine.emu_stop()
        elif name == "queue wait":
            if modal:
                modal.on_enqueue(machine)
                return
            ticks = machine.reg_read(reg.UC_ARM_REG_R1)
            if ticks:
                assert wakeups and command_sent and 0 < ticks <= 10000
                queue_waits.append((ticks, ptop - machine.reg_read(reg.UC_ARM_REG_PSP)))
                write(TIMER + 0x24, word(TIMER + 0x24) + ticks)
                finish(0xFFFFFFFF)  # Model the bounded ChibiOS wait expiring.
        elif name == "arm timer":
            _, delay, callback = regs()
            if callback & ~1 == symbols["vna_audio_timeout"]:
                assert not armed and delay == 100
                armed = True
                arms += 1
        elif name == "deadline callback":
            assert irq and armed
            armed = False
            timeouts += 1
        elif name == "handoff window":
            if dma_test and dma_phase == 0 and waits >= 40:
                raise AssertionError("H4 acquisition did not return within 40 timer alarms without DMA")
            if dma_test and dma_phase == 8 and waits - dump_start_waits >= 40:
                raise AssertionError("H4 dump did not return within 40 timer alarms without DMA")
            assert armed and pending_irq is None
            assert machine.reg_read(reg.UC_ARM_REG_PRIMASK) == 1
            assert not h4 or machine.reg_read(reg.UC_ARM_REG_BASEPRI) == 0
            assert word(TIMER + 0x0c) & 2
            deadline = word(TIMER + 0x34)
            remaining = (deadline - word(TIMER + 0x24)) & 0xffffffff
            if waits == 0:
                assert 0 < remaining <= 100
            force_timer = dma_test or (not rf and waits == 0) or (rf and not rf.audio)
            if force_timer or remaining <= 25 or remaining > 0x7fffffff:
                # Deliver no audio. TIM2 becomes pending before WFI, including
                # the first call which has no other wake source.
                if remaining <= 100:
                    write(TIMER + 0x24, deadline)
                write(TIMER + 0x10, word(TIMER + 0x10) | 2)
                pending_irq = "deadline"
            else:
                pending_irq = "audio"
        elif name == "WFI":
            assert pending_irq and machine.reg_read(reg.UC_ARM_REG_PRIMASK) == 1
            waits += 1
            # A pending enabled IRQ completes WFI under PRIMASK. Execute the
            # firmware's real unlock before delivering its handler.
            machine.reg_write(reg.UC_ARM_REG_PC, pc + 2 | 1)
        elif name == "unmasked":
            if pending_irq:
                assert machine.reg_read(reg.UC_ARM_REG_PRIMASK) == 0
                assert not h4 or machine.reg_read(reg.UC_ARM_REG_BASEPRI) == 0
                scheduling, pending_irq = pending_irq, None
                machine.emu_stop()
        elif name == "flash erase":
            assert machine.reg_read(reg.UC_ARM_REG_R1) == PAGE
            flash.erase_entries += 1
        elif name == "flash program":
            flash.program_entries += 1
        elif name == "vna_gpio_get":
            if pushed and machine.reg_read(reg.UC_ARM_REG_R0) == 2:
                button_reads += 1
        elif name == "vna_stack_guards":
            if modal:
                scheduling = modal.next_pass(usb_input)
                if scheduling:
                    machine.emu_stop()
                return
            if scan_test:
                if not scan_queued:
                    if scan_phase == 0 and not bytes(output).endswith(b"\r\nNanoVNA Shell\r\nch> "):
                        return  # queue the first scan only at the banner prompt
                    scan_swapped = scan_phase in scan_swap_phases
                    scan_mark = len(output)
                    scan_bus_mark = len(bus.sent)
                    scan_wakeup_mark = wakeups
                    usb_input.extend(scan_commands[scan_phase])
                    scan_queued = True
                    return
                echo = scan_commands[scan_phase][:-1] + b"\r\n"
                if len(output) - scan_mark < len(echo):
                    return
                assert output[scan_mark:scan_mark + len(echo)] == echo, (
                    f"scan phase {scan_phase}: bytes before echo "
                    f"{output[scan_mark:scan_mark + 40]!r}")
                start = scan_mark + len(echo)
                if scan_binary[scan_phase]:
                    end = start + 4 + scan_points[scan_phase] * 20
                    if len(output) < end + 4:
                        return
                    assert output[end:end + 4] == b"ch> ", (
                        f"scan phase {scan_phase}: binary reply not prompt-terminated")
                    assert len(output) == end + 4, (
                        f"scan phase {scan_phase}: trailing bytes after prompt")
                    segment = bytes(output[start:end])
                else:
                    at = bytes(output).find(b"\r\nch> ", start)
                    if at < 0:
                        return
                    end = at + 2
                    assert len(output) == end + 4, (
                        f"scan phase {scan_phase}: trailing bytes after prompt")
                    segment = bytes(output[start:end])
                scan_segments.append(segment)
                scan_phases.append((scan_mark, end, scan_bus_mark, scan_wakeup_mark))
                scan_phase += 1
                scan_queued = False
                if scan_phase == len(scan_commands):
                    scheduling = "done"
                    machine.emu_stop()
                return
            passes = word(symbols["BOOT_HEARTBEAT"])
            if rf:
                if passes > rf.pass_number:
                    scheduling = rf.next_pass(passes, wakeups, usb_input, output) or "rf next pass"
                    machine.emu_stop()
                return
            if dma_test:
                if passes <= dma_phase:
                    return
                dma_phase = passes
                if passes == 1:
                    assert timeouts and not wakeups
                    usb_input.extend(b"pause\r")
                elif passes == 2:
                    usb_input.extend(b"sweep 10000000 12000000 21\r")
                elif passes == 3:
                    freq_start_writes = len(bus.sent)
                    usb_input.extend(b"freq 10000000\rdata 0\r")
                elif passes == 4:
                    assert output.endswith(
                        b"freq 10000000\r\nTrace unavailable\r\nch> "
                        b"data 0\r\nTrace unavailable\r\nch> "
                    ), output
                    assert len(bus.sent) == freq_start_writes, "freq wrote to I2C during DMA recovery"
                    scheduling = "idle audio"
                    machine.emu_stop()
                elif passes == 5:
                    assert 2000 <= late_wait_ticks < 3000 and wakeups == 1
                    usb_input.extend(b"data 0\r")
                elif passes == 6:
                    assert output.count(b"Trace unavailable\r\n") == 3, output
                    scheduling = "idle audio"
                    machine.emu_stop()
                elif passes == 7:
                    usb_input.extend(b"data 0\r")
                elif passes == 8:
                    reply = output.rsplit(b"data 0\r\n", 1)[-1]
                    rows = reply.removesuffix(b"ch> ").splitlines()
                    assert len(rows) == 21, reply
                    assert all(len(row.split()) == 2 for row in rows), reply
                    for row in rows:
                        tuple(map(float, row.split()))
                    dump_start_waits = waits
                    usb_input.extend(b"dump\r")
                elif passes == 9:
                    assert output.endswith(b"dump\r\nAcquisition unavailable\r\nch> "), output
                    assert waits > dump_start_waits
                    usb_input.extend(b"data 0\r")
                elif passes == 10:
                    recovered, after_dump = output.rsplit(b"data 0\r\n", 2)[-2:]
                    assert after_dump == recovered.split(b"dump\r\n")[0], output
                    scheduling = "done"
                    machine.emu_stop()
                return
            if flash_test:
                if passes <= flash_stage:
                    return
                flash_stage = passes
                slot_size = constants["SAVE_PROP_CONFIG_SIZE"]
                props_size = layout["properties_t"][1]
                config_addr = constants["SAVE_CONFIG_ADDR"]
                slot_addr = storage_start + SLOT * slot_size
                neighbor_addr = storage_start + NEIGHBOR_SLOT * slot_size
                if flash_phase == 1:
                    if passes == 1:
                        usb_input.extend(b"pause\r")
                    elif passes == 2:
                        usb_input.extend(
                            f"sweep {NEIGHBOR_GRID[0]} {NEIGHBOR_GRID[1]} {NEIGHBOR_GRID[2]}\rsave {NEIGHBOR_SLOT}\r".encode()
                        )
                    elif passes == 3:
                        neighbor = bytes(uc.mem_read(neighbor_addr, props_size))
                        check_slot(neighbor, constants, layout, NEIGHBOR_GRID)
                        flash_neighbor = bytes(uc.mem_read(neighbor_addr, slot_size))
                        flash.reset_counters()
                        usb_input.extend(
                            f"sweep {GRID[0]} {GRID[1]} {GRID[2]}\rthreshold {THRESHOLD}\rusart_cfg {BAUD}\r".encode()
                        )
                    elif passes == 4:
                        usb_input.extend(f"saveconfig\rsave {SLOT}\r".encode())
                    elif passes == 5:
                        assert not usb_input
                        assert b"saveconfig\r\nConfig saved\r\nch> " in output, output
                        assert b"Save failed" not in output
                        assert f"save {SLOT}\r\nch> ".encode() in output, output
                        config_image = bytes(uc.mem_read(config_addr, config_size))
                        slot_image = bytes(uc.mem_read(slot_addr, props_size))
                        check_config(config_image, constants, layout)
                        check_slot(slot_image, constants, layout, GRID)
                        # Erased tails past each record stay 0xFF.
                        assert set(uc.mem_read(config_addr + config_size, PAGE - config_size)) == {0xFF}
                        assert set(uc.mem_read(slot_addr + props_size, slot_size - props_size)) == {0xFF}
                        # Neighbor slot and untouched slots are preserved.
                        assert bytes(uc.mem_read(neighbor_addr, slot_size)) == flash_neighbor
                        for other in range(constants["SAVEAREA_MAX"]):
                            if other not in (SLOT, NEIGHBOR_SLOT):
                                assert set(uc.mem_read(storage_start + other * slot_size, slot_size)) == {0xFF}
                        assert bytes(uc.mem_read(FLASH, storage_start - FLASH)) == flash_code
                        pages = (props_size + PAGE - 1) // PAGE
                        assert flash.erases == [config_addr] + [slot_addr + PAGE * k for k in range(pages)], flash.erases
                        assert flash.stores == programmed_halfwords((config_addr, config_image), (slot_addr, slot_image))
                        assert flash.erase_entries == len(flash.erases) and flash.program_entries == 2
                        assert flash.keys == list(KEYS) * (len(flash.erases) + 2)
                        assert word(CR) & LOCK
                        flash.check_shadow(uc)
                        flash_result = flash.storage(uc)
                        scheduling = "done"
                        machine.emu_stop()
                elif flash_phase == 2:
                    if passes == 1:
                        usb_input.extend(b"pause\r")
                    elif passes == 2:
                        usb_input.extend(f"usart_cfg\rthreshold\rrecall {SLOT}\r".encode())
                    elif passes == 3:
                        usb_input.extend(b"sweep\r")
                    elif passes == 4:
                        assert not usb_input
                        assert f"Serial: {BAUD} baud\r\n".encode() in output, output
                        assert f"current: {THRESHOLD}\r\n".encode() in output, output
                        assert b"Err, default load" not in output
                        assert f"{GRID[0]} {GRID[1]} {GRID[2]}\r\n".encode() in output, output
                        flash.check_idle()
                        assert flash.storage(uc) == flash_seed
                        flash.check_shadow(uc)
                        scheduling = "done"
                        machine.emu_stop()
                else:
                    if passes == 1:
                        usb_input.extend(b"pause\r")
                    elif passes == 2:
                        usb_input.extend(f"usart_cfg\rrecall {ERASED_SLOT}\rrecall {SLOT}\r".encode())
                    elif passes == 3:
                        usb_input.extend(b"sweep\r")
                    elif passes == 4:
                        assert not usb_input
                        default_baud = struct.unpack_from("<I", flash_defaults, layout["config_t._serial_speed"][0])[0]
                        assert default_baud != BAUD
                        assert f"Serial: {default_baud} baud\r\n".encode() in output, output
                        assert output.count(b"Err, default load\r\n") == 1, output
                        assert f"{GRID[0]} {GRID[1]} {GRID[2]}\r\n".encode() in output, output
                        flash.check_idle()
                        assert flash.storage(uc) == flash_seed
                        flash.check_shadow(uc)
                        scheduling = "done"
                        machine.emu_stop()
                return
            # A query can yield at the first completed point. Accumulate the
            # required audio blocks before the button interrupts a later pass.
            minimum = 1 if scenario in ("capture", "sd-list") else 100
            if pushed and passes > button_pass and wakeups > minimum:
                scheduling = "done"
            elif passes >= 1 and not pushed and wakeups > minimum:
                button_pass = passes
                scheduling = "button"
            if scheduling:
                machine.emu_stop()
        else:
            raise AssertionError(f"kernel halt at {pc:#x}, PSP {ptop - lows[0]}")

    for address in ports:
        uc.hook_add(UC_HOOK_CODE, boundary, begin=address, end=address)

    def interrupt(name, argument, number):
        nonlocal irq, exception_low
        psp = uc.reg_read(reg.UC_ARM_REG_PSP)
        # Model architectural eight-word exception entry and required eight-byte alignment.
        frame = 104 if h4 and uc.reg_read(reg.UC_ARM_REG_CONTROL) & 4 else 32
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

    # The scan scenario acquires 401-point grids, which need more
    # scheduling slices than the short scenarios above.
    for _ in range(30000 if scan_test else 6000):
        scheduling = None
        pc = uc.reg_read(reg.UC_ARM_REG_PC)
        uc.emu_start(pc | 1, FLASH, count=95000000 if modal else (24000000 if h4 else 8000000))
        if scheduling == "prime":
            filling_queue = True
            try:
                fill_output_queue(uc, symbols, modal.serial)
            finally:
                filling_queue = False
            modal.primed = True
            continue
        if scheduling == "wake writer":
            irq = modal.serial
            try:
                modal.wake_writer(uc, symbols)
            finally:
                irq = False
            continue
        if scheduling == "rf next pass":
            continue
        if scheduling == "overflow":
            break
        if scheduling == "done":
            break
        if scheduling == "deadline":
            interrupt("chSysTimerHandlerI", 0, 28 if h4 else 15)
            assert not armed
            write(TIMER + 0x10, word(TIMER + 0x10) & ~2)
        elif scheduling in ("audio", "idle audio", "sleep audio"):
            if scan_test:
                # The codec select on the modeled I2C bus names the channel
                # the next audio halves belong to; rewrite both halves with
                # that channel's tone before the interrupt consumes them.
                window = bytes(bus.sent[max(0, scan_sent_at - 4):])
                scan_sent_at = len(bus.sent)
                refl = window.rfind(REFLECTION_SELECT)
                tran = window.rfind(TRANSMISSION_SELECT)
                if refl >= 0 or tran >= 0:
                    scan_channel = 1 if tran > refl else 0
                gamma = SCAN_GAMMAS[scan_channel ^ (1 if scan_swapped else 0)]
                pairs = scan_tone(gamma) * 2
                uc.mem_write(symbols["audio_dma"], b"".join(struct.pack("<hh", *pair) for pair in pairs))
            elif rf:
                rf.before_audio_interrupt()
            wakeups += 1
            half = wakeups & 1
            write(0x40020048, 192 if half else 96)
            if scheduling != "sleep audio":
                write(TIMER + 0x24, word(TIMER + 0x24) + 25)
            interrupt("i2s_lld_serve_rx_interrupt", 2 if half else 4, 14 if h4 else 11)
            if (
                not modal
                and not (dma_test or scan_test or rf_test or flash_test)
                and scenario != "version"
                and not command_sent
            ):
                # The WFI was reached inside the instrument's audio acquisition wait.
                if scenario == "queue-full":
                    filling_queue = True
                    try:
                        fill_output_queue(uc, symbols)
                    finally:
                        filling_queue = False
                command = {
                    "capture": b"capture",
                    "sd-list": b"sd_list *.s1p\rsd_list *.bmp",
                    "queue-full": unknown,
                }[scenario]
                usb_input.extend(command + b"\rversion\r")
                command_sent = True
        elif scheduling == "button":
            pushed = True
            write(0x48000010, 1 << 2)
            interrupt("handle_button_interrupt", 2, 8 if h4 else 6)
        else:
            pc = uc.reg_read(reg.UC_ARM_REG_PC)
            near = max((v, k) for k, v in symbols.items() if FLASH <= v <= pc)
            raise AssertionError(
                f"instruction cap at {near[1]}+{pc - near[0]:#x}; audio={wakeups}, cells={display_cells}, USB={output[:120]!r}"
            )
    else:
        raise AssertionError("interrupt budget expired")
    assert (rf or timeouts) and arms in (timeouts, timeouts + 1)
    assert rf or dma_test or arms < waits
    print(f"Audio wait: {waits} waits, {arms} one-shots, {timeouts} timer IRQs")
    if saved_baud is not None:
        assert seen_bauds == [saved_baud], seen_bauds
        state = uc.context_save()
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(symbols["vna_uart_clock"] | 1, FLASH, count=32)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
        clock_hz = uc.reg_read(reg.UC_ARM_REG_R0)
        uc.context_restore(state)
        assert word(0x4001380c) == clock_hz // saved_baud
    expected_startup = ["sduStart", 10000, "usbStart", 20000, "initI2S"]
    if scenario == "version":
        expected_startup.insert(0, "console start")
    assert startup == expected_startup, startup
    if h4:
        for index, (base, top) in enumerate(((pbase, ptop), (mbase, mtop))):
            paint = 0xA5 if diagnostic and index == 0 else 0x55
            memory = bytes(uc.mem_read(base, top - base))
            assert memory[:4] == bytes([paint]) * 4, "stack guard overwritten"
            lows[index] = base + len(memory) - len(memory.lstrip(bytes([paint])))
    p_loc = " (stack paint)" if h4 else f" at {location[0]:#x}"
    m_loc = " (stack paint)" if h4 else f" at {location[1]:#x}"
    print(
        f"{Path(path).name} {scenario} {'diagnostic PSP' if diagnostic else 'normal PSP'}: {scheduling}; PSP write {ptop - lows[0]} B{p_loc}, observed exception depth {ptop - exception_low} B, reserved {reserve} B; MSP write {mtop - lows[1]} B{m_loc}; audio {wakeups}, display transfers {display_cells}, button reads {button_reads}, USB {output[:120]!r}"
    )
    # Interrupts use a basic frame on M0 and can use the extended FP frame on
    # M4. Hardware rounds the interrupted PSP down to an eight-byte boundary.
    frame = 104 if h4 else 32
    deepest_entry = ptop - ((lows[0] & ~7) - frame)
    observed_entry = ptop - exception_low  # Already includes the exception frame.
    required = max(deepest_entry, observed_entry)
    assert required <= 1744, (
        f"{scenario}: {required} B exceeds the 1744 B PSP limit "
        f"(stack low-water plus aligned exception {deepest_entry}, observed exception {observed_entry})"
    )
    print(f"PSP with exception: {required}/1744 B")
    if rf:
        assert scheduling == "done" and not usb_input
        return
    if flash_test:
        assert scheduling == "done" and not usb_input and display_cells
        print(
            f"H4 flash phase {flash_phase}: {len(flash.erases)} modeled page erases, "
            f"{len(flash.stores)} halfword program stores, audio {wakeups}"
        )
        return (flash_result, flash_defaults_out) if flash_phase == 1 else None
    if dma_test:
        assert scheduling == "done" and not usb_input and wakeups > 2 and display_cells
        print(f"H4 missing DMA bounded; late retry waited {late_wait_ticks} ticks; restored DMA published 21 points")
        print("H4 freq returned Trace unavailable without I2C writes")
        print(f"H4 dump timed out after {waits - dump_start_waits} timer alarms; retained trace matched")
        return
    if scan_test:
        assert scheduling == "done" and not usb_input and len(scan_segments) == 5
        check_scan_framing(bytes(output),
                            [(mark, end) for mark, end, _, _ in scan_phases],
                            scan_commands)
        # Each phase freshly acquired: codec selects and audio deliveries
        # advanced by at least one per measured point and channel.
        bus_marks = [rec[2] for rec in scan_phases] + [len(bus.sent)]
        wake_marks = [rec[3] for rec in scan_phases] + [wakeups]
        select_deltas = []
        for i, points in enumerate(scan_points):
            span = bytes(bus.sent[bus_marks[i]:bus_marks[i + 1]])
            delta = (span.count(REFLECTION_SELECT), span.count(TRANSMISSION_SELECT),
                     wake_marks[i + 1] - wake_marks[i])
            select_deltas.append(delta)
            # Phase 0 may also finish the boot sweep's current point; after
            # the first scan pauses the sweep, selects are exact per point.
            if i == 0:
                assert points <= delta[0] <= points + 1 and points <= delta[1] <= points + 1, (i, delta)
            else:
                assert delta[0] == points and delta[1] == points, (i, delta)
            assert delta[2] >= points, (i, delta)
        print(f"scan per-phase (refl selects, tran selects, audio): {select_deltas}")
        want = [expected_gamma(scan_tone(g)) for g in SCAN_GAMMAS]
        for design, replicated in zip(SCAN_GAMMAS, want):
            assert abs(design - replicated) < 1e-3, (design, replicated)
        normal, swapped = want, [want[1], want[0]]
        check_scan_text(scan_segments[0], 21, normal)
        check_scan_binary(scan_segments[1], 21, swapped)
        check_scan_text(scan_segments[2], 401, normal)
        check_scan_binary(scan_segments[3], 401, swapped)
        check_scan_text(scan_segments[4], 21, swapped)
        # Discriminating controls: every mutated expectation or stream must
        # be rejected (swapped/stale channels, 4e-4 numeric drift, LF-only
        # or tab-delimited rows, leading or trailing extra output).
        drifted = [want[0] + 4e-4, want[1]]
        controls = (
            lambda: check_scan_text(scan_segments[0], 21, swapped),
            lambda: check_scan_binary(scan_segments[1], 21, normal),
            lambda: check_scan_binary(scan_segments[3], 401, normal),
            lambda: check_scan_text(scan_segments[0], 21, drifted),
            lambda: check_scan_binary(scan_segments[3], 401, [drifted[1], drifted[0]]),
            lambda: check_scan_text(scan_segments[0].replace(b"\r\n", b"\n"), 21, normal),
            lambda: check_scan_text(scan_segments[0].replace(b" ", b"\t"), 21, normal),
            lambda: check_scan_framing(
                bytes(output[:scan_phases[0][0]]) + b"err: busy\r\nch> " + bytes(output[scan_phases[0][0]:]),
                [(mark, end) for mark, end, _, _ in scan_phases], scan_commands),
            lambda: check_scan_framing(
                bytes(output) + b"ch> GARBAGE",
                [(mark, end) for mark, end, _, _ in scan_phases], scan_commands),
        )
        for control in controls:
            try:
                control()
            except AssertionError:
                pass
            else:
                raise AssertionError("scan judge accepted a mutated control")
        print(f"H4 scan/scan_bin at mask 7 matched C-exact gamma {want} on 21 and 401 points in both forms; "
              "swapped binary stimuli and framing/format/drift controls distinguished fresh acquisition")
        return
    if modal:
        assert scheduling == "done" and bus.sent and not usb_input
        irq = modal.serial
        try:
            modal.verify(uc, symbols, card)
        finally:
            irq = False
        if records:
            fills, bulks, total = records.verify()
            print(f"LCD SPI matched {fills} fills and {bulks} bulk records ({total} wire bytes)")
        return
    assert (
        scheduling == "done"
        and wakeups > (1 if scenario in ("capture", "sd-list") else 100)
        and display_cells
        and button_reads
        and VERSION in output
    )
    assert bus.sent and not usb_input
    assert word(symbols["BOOT_HEARTBEAT"]) >= 2
    if scenario == "version":
        assert rtc_writes == [
            (RTC, 0x123456), (RTC + 4, 0x230229), (RTC, 0xaa6aff), (RTC + 4, 0x23fa7f),
        ], rtc_writes
        assert rtc_init_polls >= 4 * 65536 - 1, rtc_init_polls
        assert b"ch> time d 11\r\nerr: rtc write failed\r\nch> version\r\n" + VERSION + b"\r\nch> info\r\nBoard: NanoVNA-H" in output, output
        assert b"Version: " + VERSION + b" [" in output, output
        assert b"2023/02/29 12:34:56\r\n" in output, output
        assert b"2023/1A/3F 2A:6A:7F\r\n" in output, output
    if scenario == "capture":
        reply = b"err: unavailable\r\n" if capture_unavailable else bytes(frame_bytes)
        assert b"capture\r\n" + reply + b"ch> version\r\n" + VERSION + b"\r\nch> " in output
        print(
            "CDC capture: unavailable"
            if capture_unavailable
            else f"CDC capture: {frame_bytes} pixel bytes"
        )
    elif scenario == "sd-list":
        expected = (
            b"\r\nNanoVNA Shell\r\nch> sd_list *.s1p\r\n"
            b"BETA.S1P 7\r\nALPHA.S1P 311\r\nch> sd_list *.bmp\r\n"
            b"ch> version\r\n" + VERSION + b"\r\nch> "
        )
        assert output == expected, output
        assert card.reads and not card.writes
        print(f"CDC sd_list: {len(output)} exact bytes, {card.reads} sector reads")
    elif scenario == "queue-full":
        assert (
            len(queue_waits) == 1
            and unknown + b"\r\nversion\r\n" + VERSION + b"\r\nch> " in output
        )
        ticks, depth = queue_waits[0]
        print(
            f"Full CDC queue: timed kernel wait {ticks} ticks at PSP depth {depth} B; version reply recovered"
        )


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("elf", type=Path)
    args.add_argument("--diagnostic-psp", action="store_true")
    args.add_argument("--h4", action="store_true", help="use the STM32F303 board model")
    args.add_argument(
        "--scenario",
        choices=("version", "capture", "queue-full", "sd-list", "script-busy",
                 "save-wait", "script-display", "script-display-uart", "dma-recovery",
                 "scan", "rf-recovery", "rf-power-auto", "rf-power-stale",
                 "flash-persistence"),
        default="version",
    )
    args.add_argument(
        "--capture-unavailable",
        action="store_true",
        help="require the pre-LCD-binding capture rejection instead of pixel data",
    )
    v = args.parse_args()
    if v.capture_unavailable and v.scenario != "capture":
        args.error("--capture-unavailable requires --scenario capture")
    experiment(
        v.elf,
        v.diagnostic_psp,
        h4=v.h4,
        scenario=v.scenario,
        capture_unavailable=v.capture_unavailable,
    )
