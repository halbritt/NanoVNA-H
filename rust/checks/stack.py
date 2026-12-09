"""F072 stack observations on linked Thumb code and a generated FAT12 RAM disk."""

import struct
import sys
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ
from unicorn import arm_const as reg
from boot import FLASH, TIMER, run, elapse_sleep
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
    direct_disk_hooks = True
    card = SdCard(media)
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
        if measuring:
            sp = uc.reg_read(reg.UC_ARM_REG_SP)
            lows[measuring] = min(lows.get(measuring, sp), sp)
        if nested and pc == syms["_port_irq_epilogue"]:
            # A higher-priority handler interrupted handler mode. Supply the
            # corresponding hardware EXC_RETURN to the real ChibiOS epilogue.
            uc.reg_write(registers[0], 0xFFFFFFF1)
        if measuring == "modal/console/SD/FatFs":
            if pc in stages:
                calls.add(stages[pc])
            if pc == syms["chThdSleep"]:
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
    call("Vector6C", msp=mtop, irq=11)
    assert (
        rd(syms["BOOT_AUDIO"]) & 0xFFFF == 1234
        and rd(syms["BOOT_AUDIO"]) != audio_before
    )
    audio_depth = mtop - lows["Vector6C"]
    # Modelling preemption at the deepest observed audio instruction is
    # conservative for these paths. Hardware stacks 8 words, plus up to one pad word.
    nested = True
    nested_top = (mtop - audio_depth - 32) & ~7
    wr(TIMER + 0x10, 2)
    wr(TIMER + 0x24, rd(TIMER + 0x24) + 200)
    call("Vector7C", msp=nested_top, irq=15)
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
        f"MSP audio {audio_depth} B; audio + exception frame + TIM2 {mtop - lows['Vector7C']} B; audio + frame + USART1 {mtop - lows['VectorAC']} B"
    )
    print(
        f"Observed fixture maxima: PSP {pmax} B, plus up to 36 B for exception entry; MSP {combined} B including nested exception frame."
    )
    assert (
        pmax + 36 < ptop - syms["__process_stack_base__"]
        and combined < mtop - syms["__main_stack_base__"]
    )


if __name__ == "__main__":
    experiment(sys.argv[1])
