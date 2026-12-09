"""Exercise the linked board stream functions and ChibiOS queues on each CPU."""

import struct
import sys
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ
from unicorn import arm_const as reg
from boot import FLASH, TIMER, run


def exercise(path, h4):
    uc, syms = run(path, h4)
    state = uc.context_save()
    regs = [reg.UC_ARM_REG_R0, reg.UC_ARM_REG_R1, reg.UC_ARM_REG_R2, reg.UC_ARM_REG_R3]

    def rd(a):
        return int.from_bytes(uc.mem_read(a, 4), "little")

    def wr(a, n):
        uc.mem_write(a, struct.pack("<I", n & 0xFFFF_FFFF))

    def call(fn, *args, irq=None):
        uc.context_restore(state)
        uc.reg_write(reg.UC_ARM_REG_PRIMASK, 0)
        if irq is not None:
            uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
            uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | (irq + 16))
            uc.reg_write(reg.UC_ARM_REG_MSP, syms["__main_stack_end__"])
        for r, x in zip(regs, args):
            uc.reg_write(r, x)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(
            (syms[fn] if isinstance(fn, str) else fn) | 1, FLASH, count=150_000
        )
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH, (
            fn,
            hex(uc.reg_read(reg.UC_ARM_REG_PC)),
        )
        return uc.reg_read(regs[0])

    queues = {}
    waits = []

    def observe(uc, pc, size, arg):
        name = entries[pc]
        if name == "chThdEnqueueTimeoutS":
            ticks = uc.reg_read(regs[1])
            if ticks:
                # No interrupt controller advances the kernel's finite blocked wait.
                # Execute the real immediate path. Only model expiry for a positive wait.
                assert ticks != 0xFFFF_FFFF
                waits.append(ticks)
                wr(TIMER + 0x24, rd(TIMER + 0x24) + ticks)
                uc.reg_write(regs[0], 0xFFFF_FFFF)  # MSG_TIMEOUT
                uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR))
        elif name == "_port_irq_epilogue":
            uc.reg_write(regs[0], 0xFFFF_FFF1)
        else:
            queues[name] = uc.reg_read(regs[0])

    entries = {
        syms[n]: n
        for n in (
            "ibqReadTimeout",
            "obqWriteTimeout",
            "iqReadTimeout",
            "oqWriteTimeout",
            "chThdEnqueueTimeoutS",
            "_port_irq_epilogue",
        )
    }
    for pc in entries:
        uc.hook_add(UC_HOOK_CODE, observe, begin=pc, end=pc)
    driver, config = syms["USBD1"], syms["observed_usb"]
    buf = syms["spi_buffer"]
    assert call("vna_stream_read", 0, buf, 1, 10) == 0
    assert call("vna_stream_write", 0, buf, 1, 10) == 0 and not waits
    # hal_usb_lld.h puts usbstate_t first in USBDriver; USB_ACTIVE is 4.
    uc.mem_write(driver, b"\x04")
    assert call("vna_cdc_connected") == 1
    # Set endpoints up through the actual configured callback and its original handler.
    call(rd(config), driver, 2)
    assert call("vna_stream_read", 0, buf, 1, 0) == 0
    usb_in = queues["ibqReadTimeout"]
    block = call("ibqGetEmptyBufferI", usb_in)
    assert block
    uc.mem_write(block, b"VNA")
    call("ibqPostFullBufferI", usb_in, 3)
    assert call("vna_stream_read", 0, buf, 5, 0) == 3 and uc.mem_read(buf, 3) == b"VNA"
    assert call("vna_stream_write", 0, buf, 3, 15) == 3
    usb_out = queues["obqWriteTimeout"]
    assert call("obqTryFlushI", usb_out) != 0
    wire = call("obqGetFullBufferI", usb_out, buf + 32)
    assert wire and rd(buf + 32) == 3 and uc.mem_read(wire, 3) == b"VNA"
    call("obqReleaseEmptyBufferI", usb_out)
    assert call("vna_stream_read", 0, buf, 1, 17) == 0 and waits == [17]

    # USART1 RDR and RXNE are supplied by the model. Run the real vector and queues.
    irq = 37 if h4 else 27
    usart = 0x40013800
    wr(usart + 0x1C, 1 << 5)
    wr(usart + 0x24, 0x51)
    uc.hook_add(
        UC_HOOK_MEM_READ,
        lambda *args: wr(usart + 0x1C, rd(usart + 0x1C) & ~(1 << 5)),
        begin=usart + 0x24,
        end=usart + 0x24,
    )
    call(rd(FLASH + 4 * (16 + irq)), irq=irq)
    # The first immediate copy consumes 5 ticks before the remaining bytes
    # are requested. The kernel wait receives only the unused budget.
    clock_reads = 0

    def advance_after_copy(uc, *args):
        nonlocal clock_reads
        clock_reads += 1
        if clock_reads == 2:
            wr(TIMER + 0x24, rd(TIMER + 0x24) + 5)

    timer_hook = uc.hook_add(
        UC_HOOK_MEM_READ, advance_after_copy, begin=TIMER + 0x24, end=TIMER + 0x24
    )
    assert call("vna_stream_read", 1, buf, 4, 23) == 1 and uc.mem_read(buf, 1) == b"Q"
    uc.hook_del(timer_hook)
    assert waits[-1] == 18
    for uart in (0, 1):
        # TX has finite queue space and no physical transmitter draining it here.
        uc.mem_write(buf, bytes(range(256)) * 4)
        n = call("vna_stream_write", uart, buf, 1024, 0)
        assert 0 < n < 1024, (uart, n)
        assert call("vna_stream_write", uart, buf, 4, 0) == 0
        wr(TIMER + 0x24, 0xFFFF_FFF8)
        assert call("vna_stream_write", uart, buf, 4, 29) == 0 and waits[-1] == 29
        assert rd(TIMER + 0x24) == 21
    assert set(queues) == {
        "ibqReadTimeout",
        "obqWriteTimeout",
        "iqReadTimeout",
        "oqWriteTimeout",
    }
    print(
        f"{path.split('/')[-1]}: both real streams reached all four concrete queues; payload, partial transfer, immediate and finite timeout passed"
    )


if __name__ == "__main__":
    exercise(sys.argv[1], False)
    exercise(sys.argv[2], True)
