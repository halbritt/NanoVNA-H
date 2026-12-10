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


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--plain":
        plain_console(sys.argv[2])
    else:
        plain_console(sys.argv[1], False)
        plain_console(sys.argv[2], True)
