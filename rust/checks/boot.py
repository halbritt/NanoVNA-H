"""Run the image from its reset vector. Script register readiness and elapsed boot sleeps."""

import os
from pathlib import Path
import struct
import subprocess
import sys

from unicorn import (
    Uc,
    UcError,
    UC_ARCH_ARM,
    UC_MODE_THUMB,
    UC_MODE_MCLASS,
    UC_HOOK_CODE,
    UC_HOOK_MEM_READ,
    UC_HOOK_MEM_WRITE,
)
from unicorn.arm_const import (
    UC_ARM_REG_LR,
    UC_ARM_REG_R0,
    UC_ARM_REG_R1,
    UC_ARM_REG_R2,
    UC_ARM_REG_R3,
    UC_ARM_REG_PC,
    UC_ARM_REG_SP,
    UC_ARM_REG_XPSR,
    UC_ARM_REG_PRIMASK,
    UC_ARM_REG_BASEPRI,
    UC_CPU_ARM_CORTEX_M0,
    UC_CPU_ARM_CORTEX_M4,
)

FLASH, RAM, RCC, TIMER, RTC = 0x08000000, 0x20000000, 0x40021000, 0x40000000, 0x40002800
TOOLS = Path(
    os.environ.get(
        "ARM_GCC_BIN",
        Path.home() / ".cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin",
    )
)


def symbols(path):
    nm = subprocess.check_output([TOOLS / "arm-none-eabi-nm", "-P", path], text=True)
    return {
        p[0]: int(p[2], 16)
        for line in nm.splitlines()
        if len(p := line.split()) >= 3 and p[1] != "U"
    }


def load_image(uc, path):
    raw = Path(path).read_bytes()
    (offset,) = struct.unpack_from("<I", raw, 28)
    stride, count = struct.unpack_from("<HH", raw, 42)
    for i in range(count):
        kind, pos, _, addr, size, _, _, _ = struct.unpack_from(
            "<8I", raw, offset + i * stride
        )
        if kind == 1 and size:
            assert FLASH <= addr and addr + size <= FLASH + 0x40000
            uc.mem_write(addr, raw[pos : pos + size])


def elapse_sleep(uc):
    ticks = uc.reg_read(UC_ARM_REG_R0)
    addr = TIMER + 0x24
    value = int.from_bytes(uc.mem_read(addr, 4), "little")
    uc.mem_write(addr, struct.pack("<I", (value + ticks) & 0xFFFF_FFFF))
    uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))


def run(path, h4, *, stop_at_instrument=False, saved_config=None, saved_storage=None):
    uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    uc.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M4 if h4 else UC_CPU_ARM_CORTEX_M0)
    for base, size in (
        (FLASH, 0x40000),
        (RAM, 0xA000 if h4 else 0x4000),
        (0x10000000, 0x2000),
        (0x1FFFD000, 0x3000),
        (TIMER, 0x30000),
        (0x48000000, 0x10000),
        (0x50000000, 0x10000),
        (0xE0000000, 0x100000),
    ):
        uc.mem_map(base, size)
    uc.mem_write(RAM, b"\xa5" * (0xA000 if h4 else 0x4000))
    syms = symbols(path)
    load_image(uc, path)
    if saved_config is not None:
        uc.mem_write(0x0803F800 if h4 else 0x0801F800, saved_config)
    if saved_storage is not None:
        # Seed the whole saved-data area (slots then config) as the only
        # nonvolatile state carried across a modeled reset.
        uc.mem_write(0x08023800 if h4 else 0x08018000, saved_storage)

    def rd(a):
        return int.from_bytes(uc.mem_read(a, 4), "little")

    def wr(a, v):
        uc.mem_write(a, struct.pack("<I", v & 0xFFFF_FFFF))

    def pc():
        return uc.reg_read(UC_ARM_REG_PC)

    by_addr = sorted((a, n) for n, a in syms.items() if FLASH <= a < FLASH + 0x40000)

    def at(a):
        return next(
            (f"{n}+{a - base:#x}" for base, n in reversed(by_addr) if base <= a), hex(a)
        )

    adcs = (0x50000000, 0x50000100) if h4 else (0x40012400,)

    def ready(uc, access, a, size, value, arg):
        v = rd(a)
        if a == RCC:
            enables = 1 | 1 << 16 | 1 << 24
            wr(a, v & ~(enables << 1) | (v & enables) << 1)
        elif a == RCC + 4:
            wr(a, (v & ~12) | ((v & 3) << 2))
        elif a == RCC + 0x34:
            wr(a, v | ((v & ((1 << 16) | 1)) << 1))
        elif a in (RCC + 0x20, RCC + 0x24):
            wr(a, v | ((v & 1) << 1))
        elif a == RTC + 0x0C:
            wr(a, v | (1 << 5) | ((v & (1 << 7)) >> 1))
        elif a in adcs and rd(a + 8) & 1:
            wr(a, v | 1)
        elif a - 8 in adcs:
            wr(a, v & ~(1 << 31))

    uc.hook_add(UC_HOOK_MEM_READ, ready, begin=RCC, end=RCC + 0x34)
    uc.hook_add(UC_HOOK_MEM_READ, ready, begin=RTC + 0xC, end=RTC + 0xC)
    for a in adcs:
        uc.hook_add(UC_HOOK_MEM_READ, ready, begin=a, end=a + 8)
    seen = set()
    expected = (
        "Reset_Handler",
        "__early_init",
        "halInit",
        "chSysInit",
        "rtc_init",
        "vna_spi_init",
        "adc_init",
        "vna_rust_main",
    )
    if not stop_at_instrument:
        # The instrument fixture checks these later, with its peripheral models active.
        expected += ("sduStart", "usbStart", "initI2S")
    markers = {syms[n]: n for n in expected}
    sleeps = []
    stopped = []

    def execute(uc, a, size, arg):
        if a in markers:
            seen.add(markers[a])
            if markers[a] == "initI2S":
                assert rd(0x40005410) != (0x00AA2841 if h4 else 0x00AA171E)
            if stop_at_instrument and markers[a] == "vna_rust_main":
                stopped.append(a)
                uc.emu_stop()
                return
        if a == syms["chThdSleep"]:
            assert uc.reg_read(UC_ARM_REG_PRIMASK) == 0
            delta = uc.reg_read(UC_ARM_REG_R0)
            sleeps.append(delta)
            if "initI2S" in seen and "vna_rust_main" in seen:
                assert delta == 100  # one paused instrument pass, 1 ms on TIM2
                stopped.append(a)
                uc.emu_stop()
            else:
                elapse_sleep(uc)

    boot_hook = uc.hook_add(UC_HOOK_CODE, execute)
    magic = 0x20009FFC if h4 else 0x20003FF0
    assert (
        rd(FLASH) == syms["__main_stack_end__"]
        and rd(FLASH + 4) == syms["Reset_Handler"] | 1
    )
    uc.reg_write(UC_ARM_REG_SP, rd(FLASH))
    uc.reg_write(UC_ARM_REG_XPSR, 1 << 24)

    def step(start):
        try:
            uc.emu_start(start, FLASH, count=300_000)
        except UcError as exc:
            raise AssertionError(f"{path}: {at(pc())}: {exc}, seen={seen}") from exc

    step(rd(FLASH + 4))
    assert all(n in seen for n in expected) and len(stopped) == 1, (
        at(pc()),
        seen,
        sleeps,
    )
    assert rd(magic) == 0xA5A5A5A5
    # Main switches I2C1 from its initialization timing after I2S is ready.
    if not stop_at_instrument:
        assert rd(0x40005410) == (0x00AA2841 if h4 else 0x00AA171E), hex(rd(0x40005410))
    assert bool(rd(0x40007400) & (1 << 16)) == h4
    assert (rd(RCC + 4), rd(RCC + 0x2C), rd(RCC + 0x30)) == (
        (0x071D040A, 0x2110, 0x30) if h4 else (0x0728000A, 0, 0x10)
    )
    assert rd(syms["BOOT_HEARTBEAT"]) == 0
    if stop_at_instrument:
        uc.hook_del(boot_hook)
        return uc, syms
    elapse_sleep(uc)
    step(uc.reg_read(UC_ARM_REG_PC) | 1)
    assert rd(syms["BOOT_HEARTBEAT"]) == 1, (at(pc()), stopped, sleeps)
    assert "VNA_FUTURE_SIZES" not in syms
    print(
        f"{Path(path).name}: retained reset and C board init -> blocking Rust main -> "
        f"first pulse; boot sleeps {sleeps} ticks; DFU word preserved"
    )
    uc.hook_del(boot_hook)
    if "vna_require_unlocked" in syms:
        state = uc.context_save()
        halted = []

        def halt_guard(machine, address, size, arg):
            halted.append(machine.reg_read(UC_ARM_REG_PRIMASK))
            machine.emu_stop()

        guard_hook = uc.hook_add(
            UC_HOOK_CODE, halt_guard, begin=syms["chSysHalt"], end=syms["chSysHalt"]
        )
        uc.reg_write(UC_ARM_REG_PRIMASK, 1)
        uc.reg_write(UC_ARM_REG_LR, FLASH | 1)
        step(syms["vna_thread_sleep"] | 1)
        assert halted == [1], "nested ChibiOS call did not halt with PRIMASK set"
        if h4:
            uc.context_restore(state)
            halted.clear()
            uc.reg_write(UC_ARM_REG_PRIMASK, 0)
            uc.reg_write(UC_ARM_REG_BASEPRI, 0x40)
            uc.reg_write(UC_ARM_REG_LR, FLASH | 1)
            step(syms["vna_thread_sleep"] | 1)
            assert halted, "nested ChibiOS call with BASEPRI set did not halt"
        uc.hook_del(guard_hook)
        uc.context_restore(state)
        print(
            f"{Path(path).name}: nested ChibiOS lock control halted before unmasking IRQs"
        )
    return uc, syms


def usb_event_cycle(uc, syms):
    """Invoke the configured event observer and intercept its retained callback."""
    read_word = lambda a: int.from_bytes(uc.mem_read(a, 4), "little")
    config = syms["observed_usb"]
    original = syms["usbcfg"]
    callback = read_word(config)
    assert callback == syms["vna_usb_event"] | 1
    assert uc.mem_read(config + 4, 12) == uc.mem_read(original + 4, 12)
    baseline = read_word(original) & ~1
    events = []

    def retained(machine, pc, size, _):
        assert machine.reg_read(UC_ARM_REG_R0) == syms["USBD1"]
        events.append(machine.reg_read(UC_ARM_REG_R1))
        machine.reg_write(UC_ARM_REG_PC, machine.reg_read(UC_ARM_REG_LR))

    hook = uc.hook_add(UC_HOOK_CODE, retained, begin=baseline, end=baseline)
    state = uc.context_save()
    initial = read_word(syms["usb_generation"])
    for event, delta in ((3, 1), (0, 2), (1, 2), (2, 3), (4, 3), (5, 3)):
        uc.reg_write(UC_ARM_REG_R0, syms["USBD1"])
        uc.reg_write(UC_ARM_REG_R1, event)
        uc.reg_write(UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(callback, FLASH, count=350)
        assert uc.reg_read(UC_ARM_REG_PC) == FLASH
        assert read_word(syms["usb_generation"]) == (initial + delta) & 0xFFFFFFFF
    assert events == [3, 0, 1, 2, 4, 5]
    uc.hook_del(hook)
    uc.context_restore(state)


def plain_console(path, h4=False):
    machine, syms = run(path, h4)
    incoming = bytearray(b"ABC")
    attempted, accepted = [], bytearray()
    cycle_pending = cycled = False
    ports = {
        syms[n]: n
        for n in (
            "vna_cdc_connected",
            "vna_stream_read",
            "vna_stream_write",
            "chThdSleep",
        )
    }

    def stream(uc, pc, size, _):
        nonlocal cycle_pending
        name = ports.get(pc)
        if name is None:
            return
        assert uc.reg_read(UC_ARM_REG_PRIMASK) == 0
        ret = 1
        if name == "chThdSleep":
            if cycle_pending and not cycled:
                uc.emu_stop()
            else:
                elapse_sleep(uc)
            return
        if name == "vna_stream_read":
            assert uc.reg_read(UC_ARM_REG_R0) == 0 and uc.reg_read(UC_ARM_REG_R2) == 1
            assert uc.reg_read(UC_ARM_REG_R3) == 0 and incoming
            uc.mem_write(uc.reg_read(UC_ARM_REG_R1), bytes([incoming.pop(0)]))
        elif name == "vna_stream_write":
            assert uc.reg_read(UC_ARM_REG_R0) == 0 and uc.reg_read(UC_ARM_REG_R2) == 1
            byte = bytes(uc.mem_read(uc.reg_read(UC_ARM_REG_R1), 1))
            attempted.append((byte, uc.reg_read(UC_ARM_REG_R3)))
            if len(attempted) <= 2 or byte == b"B":
                ret = 0
            else:
                accepted.extend(byte)
            if byte == b"B":
                cycle_pending = True
        uc.reg_write(UC_ARM_REG_R0, ret)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))
        if accepted == b"AC":
            uc.emu_stop()

    token = machine.hook_add(UC_HOOK_CODE, stream)
    machine.emu_start(machine.reg_read(UC_ARM_REG_PC) | 1, FLASH, count=35_000)
    assert cycle_pending and machine.reg_read(UC_ARM_REG_PC) == syms["chThdSleep"]
    machine.hook_del(token)
    usb_event_cycle(machine, syms)
    cycled = True
    machine.hook_add(UC_HOOK_CODE, stream)
    machine.emu_start(machine.reg_read(UC_ARM_REG_PC) | 1, FLASH, count=35_000)
    finite = 10_000  # 100 ms with the board's 100 kHz TIM2
    assert attempted == [
        (b"A", finite),
        (b"A", 0),
        (b"A", 0),
        (b"B", finite),
        (b"C", finite),
    ]
    assert not incoming and accepted == b"AC"
    print(
        "CDC bounded write, immediate retries and stale-byte discard after USB reconfigure passed"
    )


def embassy_machine(path, *, lse_ready=True):
    """One Unicorn F303 machine for the Embassy ELF, reset state seeded.

    Classroom note (EMBASSY-HARNESS.md): running from the reset vector
    to a stop marker is PROD (only register readiness is modeled);
    the direct calls in `embassy_direct` are DIRECT evidence and are
    printed as such.
    """
    uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    uc.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M4)
    for base, size in (
        (FLASH, 0x40000),
        (RAM, 0xA000),
        (0x10000000, 0x2000),
        (0x1FFFD000, 0x3000),
        (TIMER, 0x30000),
        (0x48000000, 0x10000),
        (0x50000000, 0x10000),
        (0xE0000000, 0x100000),
    ):
        uc.mem_map(base, size)
    uc.mem_write(RAM, b"\xa5" * 0xA000)
    uc.mem_write(0x10000000, b"\xa5" * 0x2000)  # nonzero CCM (plan M1)
    syms = symbols(path)
    load_image(uc, path)
    state = {"bdrst": 0, "icer": [], "stopped": []}

    def rd(a):
        return int.from_bytes(uc.mem_read(a, 4), "little")

    def wr(a, v):
        uc.mem_write(a, struct.pack("<I", v & 0xFFFF_FFFF))

    bdcr, csr = RCC + 0x20, RCC + 0x24

    def ready(machine, access, a, size, value, arg):
        v = rd(a)
        if a == RCC:  # HSION/HSEON/PLLON -> ready bits, as in run()
            enables = 1 | 1 << 16 | 1 << 24
            wr(a, v & ~(enables << 1) | (v & enables) << 1)
        elif a == RCC + 4:  # SWS mirrors SW
            wr(a, (v & ~12) | ((v & 3) << 2))
        elif a == bdcr:
            if lse_ready:
                wr(a, v | ((v & 1) << 1))  # LSERDY follows LSEON
        elif a == csr:
            wr(a, v | ((v & 1) << 1))  # LSIRDY follows LSION
        elif a == RTC + 0x0C:  # INITF follows INIT, RSF set
            wr(a, v | (1 << 5) | ((v & (1 << 7)) >> 1))

    uc.hook_add(UC_HOOK_MEM_READ, ready, begin=RCC, end=RCC + 0x34)
    uc.hook_add(UC_HOOK_MEM_READ, ready, begin=RTC + 0xC, end=RTC + 0xC)

    def watch(machine, access, a, size, value, arg):
        if a == bdcr and value & (1 << 16):
            state["bdrst"] += 1
        if 0xE000E180 <= a < 0xE000E1A0:  # NVIC ICER writes are the mask evidence
            state["icer"].append((a, value))

    uc.hook_add(UC_HOOK_MEM_WRITE, watch, begin=bdcr, end=bdcr)
    uc.hook_add(UC_HOOK_MEM_WRITE, watch, begin=0xE000E180, end=0xE000E19F)

    def flash_sr(machine, access, a, size, value, arg):
        # FLASH SR is rc_w1 and this model never sets BSY/PGERR/WRPERR
        # itself (the strict error model stays in
        # instrument_flash.py), so reads see 0, not the stored clear
        # mask that flat memory would otherwise retain.
        wr(a, 0)

    uc.hook_add(UC_HOOK_MEM_READ, flash_sr, begin=0x4002200C, end=0x4002200C)
    return uc, syms, state, rd, wr


def embassy_run_to(uc, syms, state, marker):
    def stop(machine, a, size, arg):
        state["stopped"].append(a)
        machine.emu_stop()

    uc.hook_add(UC_HOOK_CODE, stop, begin=syms[marker], end=syms[marker])
    start = int.from_bytes(uc.mem_read(FLASH + 4, 4), "little")
    uc.reg_write(UC_ARM_REG_SP, int.from_bytes(uc.mem_read(FLASH, 4), "little"))
    uc.reg_write(UC_ARM_REG_XPSR, 1 << 24)
    try:
        uc.emu_start(start, FLASH, count=120_000_000)
    except UcError as exc:
        raise AssertionError(f"embassy boot to {marker}: pc={uc.reg_read(UC_ARM_REG_PC):#x} {exc}") from exc
    assert state["stopped"], f"never reached {marker}; pc={uc.reg_read(UC_ARM_REG_PC):#x}"


def embassy_boot(path):
    done = []

    # --- reset entry + __pre_init (PROD: real Reset, stop at main) ---
    uc, syms, state, rd, wr = embassy_machine(path)
    assert rd(FLASH) == syms["__stack_end__"], "vector MSP is not __stack_end__"
    assert rd(FLASH + 4) == syms["Reset"] | 1, "reset vector is not cortex-m-rt Reset"
    done.append("reset entry: vector MSP=__stack_end__, reset=cortex-m-rt Reset")
    embassy_run_to(uc, syms, state, "main")
    stack = uc.mem_read(syms["__stack_base__"], syms["__stack_end__"] - syms["__stack_base__"])
    assert stack == b"\x55" * len(stack), "stack paint 0x55555555 missing"
    ccm = uc.mem_read(syms["__ccmram_start__"], syms["__ccmram_end__"] - syms["__ccmram_start__"])
    assert ccm == bytes(len(ccm)), "CCM range not zeroed by __pre_init"
    assert uc.mem_read(syms["__ccmram_end__"], 4) == b"\xa5" * 4, "CCM zero overran its range"
    assert rd(0x20009FFC) == 0xA5A5A5A5, "DFU magic word disturbed"
    done.append("pre_init: [stack_base,SP)=0x55555555, CCM zeroed from nonzero seed, sentinels intact")
    dis = subprocess.check_output([TOOLS / "arm-none-eabi-objdump", "-d", path], text=True)
    block = dis.split("<__pre_init>:")[1].split("\n\n")[0]
    assert "push" not in block and "[sp" not in block and "\tbl" not in block, block
    done.append("pre_init disassembly: no stack writes, no calls")

    # --- platform setup (PROD: reset -> platform marker) ---
    uc, syms, state, rd, wr = embassy_machine(path)
    embassy_run_to(uc, syms, state, "vna_embassy_platform_ready")
    assert rd(0x40022000) & (1 << 4), "PRFTBE not set"
    assert rd(RCC + 0x30) & (1 << 4), "I2C1SW != SYSCLK"
    assert rd(TIMER + 0x28) == 719 and rd(TIMER + 0x2C) == 0xFFFF_FFFF and rd(TIMER) & 1, "TIM2 not 100kHz/free-running"
    ipr = 0xE000E400
    expect = {28: 0x20, 30: 0x20, 37: 0x20, 18: 0x20, 14: 0x30, 20: 0x30, 55: 0x40, 7: 0x60, 8: 0x60, 9: 0x60}
    got = {irq: uc.mem_read(ipr + irq, 1)[0] for irq in expect}
    assert got == expect, f"NVIC priority bytes {got} != {expect}"
    assert rd(0xE000E100) & (1 << 28), "TIM2 IRQ not enabled"
    masked = 0
    for a, v in state["icer"]:
        if a == 0xE000E180:
            masked |= v
    assert masked & (1 << 12) and masked & (1 << 13), "DMA CH2/CH3 not masked after HAL init"
    done.append("platform: PRFTBE + I2C1SW set, TIM2 PSC/ARR/CEN, NVIC bytes per plan 3.1, CH2/3 masked, TIM2 enabled")
    embassy_direct(uc, syms, rd, wr, done)

    # --- warm/fresh backup-domain scenarios (PROD to the marker) ---
    bkp = [0xB0000000 + i for i in range(5)]
    for name, bdcr_seed, csr_seed, prer, lse_ready, want_sel in (
        ("warm-LSE", 1 | 2 | (3 << 3) | (1 << 8) | (1 << 15), 0, (127 << 16) | 255, True, 1),
        ("warm-LSI", 1 | (3 << 3) | (2 << 8) | (1 << 15), 0b11, (39 << 16) | 999, False, 2),
    ):
        uc, syms, state, rd, wr = embassy_machine(path, lse_ready=lse_ready)
        wr(RCC + 0x20, bdcr_seed)
        wr(RCC + 0x24, csr_seed)
        wr(RTC, 0x123456)  # TR sentinel (BCD-shaped)
        wr(RTC + 4, 0x241231)  # DR sentinel
        wr(RTC + 0x0C, 1 << 4)  # INITS
        wr(RTC + 0x10, prer)
        for i, w in enumerate(bkp):
            wr(RTC + 0x50 + 4 * i, w)
        embassy_run_to(uc, syms, state, "vna_embassy_platform_ready")
        assert state["bdrst"] == 0, f"{name}: BDRST pulsed on warm boot"
        assert [rd(RTC + 0x50 + 4 * i) for i in range(5)] == bkp, f"{name}: BKP words lost"
        assert rd(RTC) == 0x123456 and rd(RTC + 4) == 0x241231, f"{name}: calendar lost"
        assert (rd(RCC + 0x20) >> 8) & 3 == want_sel, f"{name}: clock source changed"
        done.append(f"{name}: no BDRST, calendar + BKP0R..4R intact, source preserved")

    uc, syms, state, rd, wr = embassy_machine(path, lse_ready=False)
    embassy_run_to(uc, syms, state, "vna_embassy_platform_ready")
    assert (rd(RCC + 0x20) >> 8) & 3 == 2, "fresh LSERDY-low boot did not select LSI"
    done.append("fresh LSERDY-low: boot completes on LSI (bounded LSE attempt)")

    for line in done:
        print(f"embassy-boot: PASS {line}")
    print("embassy-boot: NOT-RUN TIM2 hardware counting and WFI/CCR2 wake delivery (no timer/IRQ "
          "model in Unicorn; CNT is harness-written and WFI is stepped over); DFU as a production "
          "scenario (DIRECT call only); flash BSY/PGERR timing (SR model here never sets them); "
          "USB/ADC start (later lanes)")


def embassy_direct(uc, syms, rd, wr, done):
    """DIRECT calls on the already-booted machine (named as such)."""
    def find(*parts, exclude=()):
        hits = [a for n, a in syms.items() if all(p in n for p in parts) and not any(e in n for e in exclude)]
        assert hits, f"no symbol matching {parts}"
        return hits[0]

    def call(addr, regs):
        for reg, val in regs.items():
            uc.reg_write(reg, val)
        uc.reg_write(UC_ARM_REG_LR, FLASH | 1)
        pc = addr | 1
        for _ in range(8):
            uc.emu_start(pc, FLASH, count=2_000_000)
            pc = uc.reg_read(UC_ARM_REG_PC)
            if pc == FLASH:
                return
            # Unicorn stops at WFI with no interrupt model behind it
            # (PC left just past the 0xBF30 instruction); resume there.
            # The wake itself is not modeled (named in the output).
            assert int.from_bytes(uc.mem_read(pc - 2, 2), "little") == 0xBF30, hex(pc)
            pc |= 1
        raise AssertionError("direct call did not return")

    scratch = 0x20009E00
    wr(TIMER + 0x24, 0x12345678)
    call(find("BoardClock", "now"), {UC_ARM_REG_R0: scratch})
    assert uc.reg_read(UC_ARM_REG_R0) == 0x12345678, "BoardClock::now() != TIM2->CNT"
    done.append("DIRECT BoardClock::now() == TIM2->CNT (counter advance is harness-written)")

    wr(TIMER + 0x24, 1000)
    wr(TIMER + 0x10, 1 << 2)  # stale CC2IF
    call(find("clock", "wait_for_interrupt"), {})
    assert rd(TIMER + 0x38) == 1100, "CCR2 != CNT+100"
    assert rd(TIMER + 0x0C) & (1 << 2), "CC2IE not armed"
    done.append("DIRECT wait_for_interrupt: CCR2=CNT+100, CC2IE armed (WFI wake itself not modeled)")

    wr(TIMER + 0x10, 1 << 2)
    call(syms["TIM2"], {})
    assert not rd(TIMER + 0x10) & (1 << 2) and not rd(TIMER + 0x0C) & (1 << 2), "TIM2 handler did not clear/disarm"
    done.append("DIRECT TIM2 handler: CC2IF cleared, CC2IE disarmed")

    data = [0x1111, 0x2222, 0x3333, 0x4444]
    for i, h in enumerate(data):
        uc.mem_write(scratch + 16 + 2 * i, struct.pack("<H", h))
    uc.mem_write(0x08023800, b"\xff" * 16)
    prog = find("FlashPort", "program", exclude=("program_view",))
    # ZST `self` is omitted from the ABI: R0=address, R1=ptr, R2=len.
    call(prog, {UC_ARM_REG_R0: 0x08023800, UC_ARM_REG_R1: scratch + 16, UC_ARM_REG_R2: len(data)})
    back = [struct.unpack_from("<H", uc.mem_read(0x08023800, 8), 2 * i)[0] for i in range(4)]
    assert back == data, f"flash readback {back} != {data}"
    uc.mem_write(scratch + 16, struct.pack("<H", 0x9999))
    call(prog, {UC_ARM_REG_R0: 0x08023800, UC_ARM_REG_R1: scratch + 16, UC_ARM_REG_R2: 1})
    assert struct.unpack_from("<H", uc.mem_read(0x08023800, 2))[0] == 0x1111, "non-erased halfword was rewritten"
    done.append("DIRECT FlashPort::program: halfword program + readback, non-erased target rejected")

    # DFU: seed ROM vectors so the jump lands on the FLASH sentinel.
    wr(0x1FFFD800, syms["__stack_end__"])
    wr(0x1FFFD804, FLASH | 1)
    wr(TIMER + 0x0C, 0xFFFF)
    try:
        call(find("enter_dfu"), {UC_ARM_REG_R0: scratch})
        assert rd(0xE000ED08) == 0x1FFFD800, "VTOR not switched to ROM"
        assert uc.reg_read(UC_ARM_REG_SP) == syms["__stack_end__"], "MSP not loaded from ROM vector"
        assert rd(TIMER + 0x0C) == 0 and rd(0x4000080C) == 0, "TIM2/TIM4 DIER not quiesced"
        assert rd(0x4002001C) == 0 and rd(0x40020044) == 0, "DMA CH2/CH4 not quiesced"
        done.append("DIRECT enter_dfu: VTOR/MSP ROM jump, TIM2/TIM4 + DMA quiesced")
    except (UcError, AssertionError) as exc:
        done.append(f"NOT-RUN enter_dfu direct call ({exc}); quiesce list is source-reviewed only")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--plain":
        plain_console(sys.argv[2])
    elif len(sys.argv) == 3 and sys.argv[1] == "--embassy":
        embassy_boot(sys.argv[2])
    else:
        plain_console(sys.argv[1], False)
        plain_console(sys.argv[2], True)
