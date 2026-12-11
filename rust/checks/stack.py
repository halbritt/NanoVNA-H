"""F072 stack observations on linked Thumb code and a generated FAT12 RAM disk."""

import struct
import sys
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ
from unicorn import arm_const as reg
from boot import FLASH, RAM, TIMER, run, elapse_sleep
from spi_model import SdCard, SpiDma


def disk_image():
    disk = bytearray(2880 * 512)
    disk[:3] = b"\xeb\x3c\x90"
    disk[3:11] = b"MSDOS5.0"
    struct.pack_into("<HBHBHHBHHH", disk, 11, 512, 1, 1, 2, 224, 2880, 0xF0, 9, 18, 2)
    disk[510:512] = b"\x55\xaa"
    for fat in (1, 10):
        disk[512 * fat : 512 * fat + 3] = b"\xf0\xff\xff"
    return disk


def experiment(path):
    uc, syms = run(path, False)
    media = disk_image()
    wr = lambda a, n: uc.mem_write(a, struct.pack("<I", n))
    rd = lambda a: int.from_bytes(uc.mem_read(a, 4), "little")
    registers = (
        reg.UC_ARM_REG_R0,
        reg.UC_ARM_REG_R1,
        reg.UC_ARM_REG_R2,
        reg.UC_ARM_REG_R3,
    )
    hooks = {
        syms[name]: name
        for name in (
            "disk_status",
            "disk_initialize",
            "disk_ioctl",
            "disk_read",
            "disk_write",
        )
    }
    assert len(hooks) == 5, (
        "use the full-boundary ELF so optimized hook aliases do not mask reads/writes"
    )
    measuring = None
    lows = {}
    nested = False
    wait_start = syms["vna_wait_for_interrupt"]
    wait_end = min(a for a in syms.values() if a > wait_start)
    wfi = wait_start + bytes(uc.mem_read(wait_start, wait_end - wait_start)).index(b"\x30\xbf")
    timeout_observed = []
    direct_disk_hooks = True
    card = SdCard(media, init_busy_replies=1)
    sleeping = None
    slow_card_stack = []
    spi = SpiDma(uc, card.exchange)
    calls = set()
    stages = {
        value: key
        for key, value in syms.items()
        if any(t in key for t in ("modal_wait", "console_service", "file_command"))
        or key
        in ("f_mount", "f_open", "f_read", "f_write", "f_unlink", "vna_spi_begin")
    }

    def instruction(_, pc, size, arg):
        nonlocal sleeping
        if measuring:
            sp = uc.reg_read(reg.UC_ARM_REG_SP)
            lows[measuring] = min(lows.get(measuring, sp), sp)
        if measuring == "vna_wait_for_interrupt" and pc == wfi:
            assert uc.reg_read(reg.UC_ARM_REG_PRIMASK) == 1
            uc.reg_write(reg.UC_ARM_REG_PC, pc + 2 | 1)  # earlier interrupt ends WFI
        if measuring == "Vector7C" and pc == syms["vna_audio_timeout"]:
            timeout_observed.append(pc)
        if nested and pc == syms["_port_irq_epilogue"]:
            # A higher-priority handler interrupted handler mode. Supply the
            # corresponding hardware EXC_RETURN to the real ChibiOS epilogue.
            uc.reg_write(registers[0], 0xFFFFFFF1)
        if measuring == "modal/console/SD/FatFs":
            if pc in stages:
                calls.add(stages[pc])
            if pc == syms["chThdSleep"]:
                if uc.reg_read(registers[0]) == 1000 and card.commands[-1:] == [41]:
                    # Run the real 10-ms card retry through the outgoing context save.
                    sleeping = (uc.context_save(), bytes(uc.mem_read(RAM, 0x4000)))
                else:
                    elapse_sleep(uc)
                    return
            if (
                sleeping is not None
                and syms["_port_switch"] <= pc < syms["_port_switch"] + 32
            ):
                # Thumb "mov sp,r3" switches to the idle thread. Both callee-save
                # pushes on the caller's stack have already executed here.
                if bytes(uc.mem_read(pc, 2)) == b"\x9d\x46":
                    slow_card_stack.append(ptop - uc.reg_read(reg.UC_ARM_REG_SP))
                    state, memory = sleeping
                    sleeping = None
                    uc.mem_write(RAM, memory)
                    uc.context_restore(state)
                    elapse_sleep(uc)
                    return
            if pc == syms["vna_stream_read"]:
                assert uc.reg_read(registers[0]) == 0
                uc.mem_write(uc.reg_read(registers[1]), b"F")
            if pc in (syms["vna_cdc_connected"], syms["vna_stream_read"]):
                uc.reg_write(registers[0], 1)
                uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR))
                return
            if rd(syms["E5_RESULT"]):
                uc.emu_stop()
                return
        if not direct_disk_hooks or pc not in hooks:
            return
        name = hooks[pc]
        drive, buf, lba, n = (uc.reg_read(r) for r in registers)
        assert drive == 0
        if name in ("disk_read", "disk_write"):
            start = lba * 512
            assert n > 0 and start + n * 512 <= len(media)
            if name == "disk_read":
                uc.mem_write(buf, bytes(media[start : start + n * 512]))
            else:
                media[start : start + n * 512] = uc.mem_read(buf, n * 512)
        if name == "disk_ioctl":
            assert buf == 0  # CTRL_SYNC
        uc.reg_write(registers[0], 0)
        uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR))

    uc.hook_add(UC_HOOK_CODE, instruction)
    ptop = syms["__process_stack_end__"]
    mtop = syms["__main_stack_end__"]
    at_idle = uc.context_save()

    def call(name, *params, msp=None, irq=None):
        nonlocal measuring
        uc.context_restore(at_idle)
        uc.reg_write(reg.UC_ARM_REG_PRIMASK, 0)
        if msp is not None:
            uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
            uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | (16 + irq))
            uc.reg_write(reg.UC_ARM_REG_MSP, msp)
        for r, v in zip(registers, params):
            uc.reg_write(r, v)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        measuring = name
        uc.emu_start(syms[name] | 1, FLASH, count=1_000_000)
        measuring = None
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH, f"{name} did not return"
        return uc.reg_read(registers[0])

    w = syms["spi_buffer"]
    fs, fp = w + 2048, w + 3072
    name, out, count = w, w + 128, w + 32
    uc.mem_write(name, b"0:/E5STACK.BIN\0")
    empty = w + 48
    uc.mem_write(empty, b"0:\0")
    assert call("f_mount", fs, empty, 1) == 0
    assert call("f_open", fp, name, 0x0B) == 0
    pattern = bytes((i * 53 + 7) % 251 for i in range(953))
    uc.mem_write(out, pattern)
    assert call("f_write", fp, out, len(pattern), count) == 0 and rd(count) == len(
        pattern
    )
    assert call("f_sync", fp) == 0
    assert call("f_close", fp) == 0
    assert call("f_open", fp, name, 1) == 0
    assert call("f_lseek", fp, 101) == 0
    assert (
        call("f_read", fp, out, len(pattern), count) == 0
        and rd(count) == len(pattern) - 101
    )
    assert uc.mem_read(out, len(pattern) - 101) == pattern[101:]
    assert call("f_close", fp) == 0
    assert call("f_opendir", fp, empty) == 0
    assert call("f_readdir", fp, out) == 0
    assert call("f_closedir", fp) == 0
    assert call("f_unlink", name) == 0
    assert call("f_open", fp, name, 1) == 4  # FR_NO_FILE
    assert call("f_mount", 0, empty, 0) == 0
    direct_disk_hooks = False
    uc.context_restore(at_idle)
    wr(syms["E5_COMMAND"], 1)
    measuring = "modal/console/SD/FatFs"
    uc.emu_start(uc.reg_read(reg.UC_ARM_REG_PC) | 1, FLASH, count=1_000_000)
    measuring = None
    assert rd(syms["E5_RESULT"]) == 1, (card.commands, card.reads, card.writes, calls)
    assert card.reads and card.writes and spi.submissions
    for name in (
        "modal_wait",
        "console_service",
        "file_command",
        "f_mount",
        "f_open",
        "f_read",
        "f_write",
        "f_unlink",
        "vna_spi_begin",
    ):
        assert any(name in call for call in calls), name
    print(
        f"Modal command completed through FatFs, Rust SD and board DMA: {card.reads} sector reads, {card.writes} writes"
    )
    assert len(slow_card_stack) == 1, slow_card_stack
    print(f"PSP slow-card retry including kernel context save {slow_card_stack[0]} B")
    observed = {name: ptop - sp for name, sp in lows.items()}
    for name, n in sorted(observed.items()):
        print(f"PSP {name} {n} B")
    # Trigger the actual audio vector on a completed first half. A model with
    # stationary CNDTR has no ADC/DMA timing jitter.
    dma = 0x40020000
    wr(dma, 4 << 12)
    wr(dma + 0x44 + 4, 48)  # channel 4 CNDTR
    audio_before = rd(syms["BOOT_AUDIO"])
    audio_ring = syms["audio_dma"]
    uc.mem_write(audio_ring, struct.pack("<h", 1234))
    audio_vector = "__wrap_Vector6C"
    assert rd(FLASH + 4 * (16 + 11)) == syms[audio_vector] | 1
    call(audio_vector, msp=mtop, irq=11)
    assert (
        rd(syms["BOOT_AUDIO"]) & 0xFFFF == 1234
        and rd(syms["BOOT_AUDIO"]) != audio_before
    )
    # The EXTI, ADC watchdog and USB interrupts also enter at priority three.
    # Script the pending flags so each vector actually serves an event.
    exti_pr = 0x40010414
    wr(exti_pr, 2)
    call("Vector54", msp=mtop, irq=5)
    wr(exti_pr, 12)
    call("Vector58", msp=mtop, irq=6)
    wr(0x40012400, 1 << 7)
    call("Vector70", msp=mtop, irq=12)
    # The retained USB RESET path reinitializes EP0 and calls the event callback.
    generation = rd(syms["usb_generation"])
    wr(0x40005C44, 1 << 10)
    call("VectorBC", msp=mtop, irq=31)
    assert rd(syms["usb_generation"]) != generation
    bases = {
        n: mtop - lows[n]
        for n in [audio_vector, "Vector54", "Vector58", "Vector70", "VectorBC"]
    }
    for vector, depth in bases.items():
        print(f"MSP {vector} {depth} B")
    deepest_base = max(bases.values())
    # Model preemption at the deepest observed instruction of any level-3 handler. Hardware stacks 8 words, plus up to one pad word.
    call("vna_wait_for_interrupt")
    assert rd(TIMER + 0x0c) & 2
    nested = True
    nested_top = (mtop - deepest_base - 32) & ~7
    wr(TIMER + 0x10, 2)
    wr(TIMER + 0x24, rd(TIMER + 0x34))  # programmed one-shot compare
    call("Vector7C", msp=nested_top, irq=15)
    assert timeout_observed == [syms["vna_audio_timeout"]]
    # USART1 RXNE on F072. Read status in the real retained IRQ handler.
    usart = 0x40013800
    wr(usart + 0x1C, 1 << 5)
    wr(usart + 0x24, 0x51)
    uc.hook_add(
        UC_HOOK_MEM_READ,
        lambda *args: wr(usart + 0x1C, rd(usart + 0x1C) & ~(1 << 5)),
        begin=usart + 0x24,
        end=usart + 0x24,
    )
    call("VectorAC", msp=nested_top, irq=27)
    combined = max(mtop - lows[n] for n in ("Vector7C", "VectorAC"))
    pmax = max(observed.values())
    print(
        f"MSP deepest level-3 handler {deepest_base} B; with TIM2 {mtop - lows['Vector7C']} B; with USART1 {mtop - lows['VectorAC']} B"
    )
    print(
        f"Observed fixture maxima: PSP {pmax} B plus 36 B hardware and 32 B ChibiOS artificial frame = {pmax + 68} B; MSP {combined} B including nested frame."
    )
    assert (
        pmax + 68 < ptop - syms["__process_stack_base__"]
        and combined < mtop - syms["__main_stack_base__"]
    )


def embassy_sd_case(path, media, case, card):
    """Run one Embassy probe SD case (src/probe.rs sd_modal) on `media`.

    Boots the size-probe Embassy ELF to the probe marker, installs
    the SpiDma register model fed by `card`, runs the case, and
    returns (card, spi, stack_used_bytes). Stack use is the MSP
    high-water from the 0x55555555 paint __pre_init leaves in
    [__stack_base__, __stack_end__): boot + case together, which is
    the honest single-MSP bound (bound.py P4 is the static twin).
    TIM2 CNT reads advance time so BoardClock::delay (the ACMD41
    10 ms retry) terminates; WFI is a Unicorn no-op here.
    """
    from unicorn import UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
    from boot import embassy_machine, embassy_run_to

    uc, syms, state, rd, wr = embassy_machine(path)
    # The probe constructs the M4 ADC before its marker; without the
    # readiness model boot stalls in ADC calibration (boundary.py).
    from boundary import AdcModel

    AdcModel(uc, wr)
    embassy_run_to(uc, syms, state, "vna_embassy_probe_ready")
    uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR))
    spi = SpiDma(uc, card.exchange)
    uc.hook_add(
        UC_HOOK_MEM_READ,
        lambda u, a, addr, s, v, x: wr(addr, (rd(addr) + 257) & 0xFFFF_FFFF),
        begin=TIMER + 0x24,
        end=TIMER + 0x24,
    )
    uc.hook_add(
        UC_HOOK_MEM_WRITE,
        lambda u, *a: u.emu_stop(),
        begin=syms["E5_RESULT"],
        end=syms["E5_RESULT"],
    )
    wr(syms["E5_RESULT"], 0)
    wr(syms["E5_COMMAND"], case)
    # Unicorn halts emulation at WFI (BoardClock::delay waits in
    # WFI); resume past each halt like the retained harness steps
    # over its WFI, until the case reports or stops progressing.
    last_pc, stalls = None, 0
    for _ in range(200_000):
        uc.emu_start(uc.reg_read(reg.UC_ARM_REG_PC) | 1, FLASH, count=2_000_000)
        if rd(syms["E5_RESULT"]):
            break
        pc = uc.reg_read(reg.UC_ARM_REG_PC)
        stalls = stalls + 1 if pc == last_pc else 0
        last_pc = pc
        if stalls > 1000:
            break
    result = rd(syms["E5_RESULT"])
    assert result == 1, (
        f"embassy SD case {case}: E5_RESULT={result} "
        f"PROBE_VALUE={rd(syms['PROBE_VALUE'])} "
        f"pc={uc.reg_read(reg.UC_ARM_REG_PC):#x} cmds={card.commands} "
        f"reads={card.reads} writes={card.writes}"
    )
    base, end = syms["__stack_base__"], syms["__stack_end__"]
    paint = bytes(uc.mem_read(base, end - base))
    first_used = next(
        (i for i in range(0, len(paint), 4) if paint[i : i + 4] != b"\x55" * 4),
        len(paint),
    )
    assert first_used > 0, "stack paint fully overwritten: MSP overflowed .stack"
    return card, spi, (end - base) - first_used


def embassy_stack(path):
    done = []
    media = disk_image()
    card = SdCard(media, init_busy_replies=1)
    card, spi, used = embassy_sd_case(path, media, 1, card)
    assert card.reads and card.writes and spi.submissions
    assert card.commands.count(41) >= 3, card.commands
    done.append(
        f"SD modal case 1 on FAT12 through Spi1Dma+SdCard+FatFs: "
        f"{card.reads} sector reads, {card.writes} writes, "
        f"{len(spi.submissions)} DMA submissions"
    )
    done.append(
        f"ACMD41 10 ms retry: {card.commands.count(41)} ACMD41 issued "
        f"(1 busy reply on first mount), completed within .stack"
    )
    done.append(f"MSP high-water (boot + modal, paint scan) {used} B of .stack")
    for line in done:
        print(f"embassy-stack: PASS {line}")
    print(
        "embassy-stack: NOT-RUN retained direct f_* call depths and "
        "PSP/MSP IRQ-vector maxima (ChibiOS two-stack model has no "
        "Embassy analog; single-MSP static bound is bound.py P4 in "
        "check-embassy), TIM2/WFI wake timing (CNT-read model only)"
    )


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--embassy":
        embassy_stack(sys.argv[2])
    else:
        experiment(sys.argv[1])
