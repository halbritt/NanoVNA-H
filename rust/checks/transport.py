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

    on_wait = None
    resume_wait = None

    def call(fn, *args, irq=None):
        nonlocal resume_wait
        uc.context_restore(state)
        uc.reg_write(reg.UC_ARM_REG_PRIMASK, 0)
        if irq is not None:
            uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
            uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | (irq + 16))
            uc.reg_write(reg.UC_ARM_REG_MSP, syms["__main_stack_end__"])
        for r, x in zip(regs, args):
            uc.reg_write(r, x)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        start = (syms[fn] if isinstance(fn, str) else fn) | 1
        while True:
            uc.emu_start(start, FLASH, count=150_000)
            if resume_wait is None:
                break
            # Enqueue data on the interrupt stack; do not overwrite the paused
            # queue reader's process stack. Then resume its satisfied wait.
            handle, resume_wait = resume_wait, None
            frame = uc.context_save()
            message = handle()
            uc.context_restore(frame)
            uc.reg_write(regs[0], 0 if message is None else message)
            start = uc.reg_read(reg.UC_ARM_REG_LR)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH, (
            fn,
            hex(uc.reg_read(reg.UC_ARM_REG_PC)),
        )
        return uc.reg_read(regs[0])

    queues = {}
    waits = []

    def observe(uc, pc, size, arg):
        nonlocal on_wait, resume_wait
        name = entries[pc]
        if name == "chThdEnqueueTimeoutS":
            ticks = uc.reg_read(regs[1])
            if ticks:
                # No interrupt controller advances the kernel's finite blocked wait.
                # The interrupt fixture satisfies selected waits; the others expire.
                assert ticks != 0xFFFF_FFFF
                waits.append(ticks)
                if on_wait is not None:
                    resume_wait, on_wait = on_wait, None
                    uc.emu_stop()
                    return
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

    def usb_packet(data):
        block = call("ibqGetEmptyBufferI", usb_in, irq=irq_usb)
        assert block
        uc.mem_write(block, data)
        call("ibqPostFullBufferI", usb_in, len(data), irq=irq_usb)

    irq_usb = 20 if h4 else 31
    on_wait = lambda: usb_packet(b"ABC")
    assert call("vna_stream_read", 0, buf, 3, 23) == 3
    assert uc.mem_read(buf, 3) == b"ABC"

    # The first satisfied byte can be returned. The remaining bytes belong
    # to the reconfigured session and must survive for the next read.
    def reconfigured_packet():
        call(rd(config), driver, 2, irq=irq_usb)
        usb_packet(b"XYZ")

    on_wait = reconfigured_packet
    assert call("vna_stream_read", 0, buf, 3, 23) == 1
    assert uc.mem_read(buf, 1) == b"X"
    assert call("vna_stream_read", 0, buf, 2, 0) == 2
    assert uc.mem_read(buf, 2) == b"YZ"

    def suspend():
        uc.mem_write(driver, b"\x05")
        call(rd(config), driver, 3, irq=irq_usb)
        return 0xFFFF_FFFE  # MSG_RESET on a suspended queue

    on_wait = suspend
    assert call("vna_stream_read", 0, buf, 2, 23) == 0
    assert call("vna_cdc_connected") == 0
    uc.mem_write(driver, b"\x04")
    call(rd(config), driver, 2)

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




def embassy_transport(path):
    """M2 Embassy re-point (docs/rust-port/EMBASSY-HARNESS.md transport table).

    Boots the Embassy ELF to the platform marker (PROD, as in
    boot.py --embassy), then calls the real foreground `Cdc` and
    `Uart` ends through their C-ABI wrappers (DIRECT). The TIM7
    (CDC) and USART1-IRQ ring ends, bus events and TIM2 counting
    are harness-driven
    because Unicorn has no USB, USART-IRQ or timer model (SEAM,
    named per case below). USART bytes and baud go to the real
    register addresses and the real register file model.
    The end-to-end USB byte path is not claimed here: it is the
    host endpoint test (`tests/usb_endpoint.rs` in the board
    package), wired separately in `rust/run check-embassy`.
    """
    from boot import embassy_machine, embassy_run_to

    uc, syms, state, rd, wr = embassy_machine(path)
    embassy_run_to(uc, syms, state, "vna_embassy_platform_ready")
    done = []
    regs = [reg.UC_ARM_REG_R0, reg.UC_ARM_REG_R1, reg.UC_ARM_REG_R2, reg.UC_ARM_REG_R3]
    scratch = 0x20009E00
    cnt = TIMER + 0x24
    # advance: ticks added on each TIM2 CNT read (timeout model).
    # action: (reads_remaining, fn) fired once from a CNT read.
    model = {"advance": 0, "action": None, "stop": None}

    def on_cnt(machine, access, address, size, value, arg):
        if model["advance"]:
            wr(cnt, rd(cnt) + model["advance"])
        if model["action"] is not None:
            left, fn = model["action"]
            if left <= 1:
                model["action"], model["stop"] = None, fn
                machine.emu_stop()
            else:
                model["action"] = (left - 1, fn)

    uc.hook_add(UC_HOOK_MEM_READ, on_cnt, begin=cnt, end=cnt)

    def call(name, *args):
        for register, value in zip(regs, args):
            uc.reg_write(register, value)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        pc = syms[name] | 1
        for _ in range(400):
            uc.emu_start(pc, FLASH, count=2_000_000)
            pc = uc.reg_read(reg.UC_ARM_REG_PC)
            if pc == FLASH:
                return uc.reg_read(regs[0])
            if model["stop"] is not None:
                handler, model["stop"] = model["stop"], None
                frame = uc.context_save()
                handler()
                uc.context_restore(frame)
                pc |= 1  # re-execute the CNT load that stopped
                continue
            # Unicorn stops past WFI (0xBF30); the wake is not modeled.
            assert int.from_bytes(uc.mem_read(pc - 2, 2), "little") == 0xBF30, (name, hex(pc))
            pc |= 1
        raise AssertionError(f"{name} did not return")

    def generation():
        return rd(syms["usb_generation"])

    # --- CDC echo through the real foreground ends (SEAM ring ends) ---
    call("vna_embassy_usb_bus_event", 1)  # configured
    gen0 = generation()
    assert gen0 != 0, "configured event must bump usb_generation"
    uc.mem_write(scratch, b"VNA")
    assert call("vna_embassy_usb_rx_push", scratch, 3) == 3
    assert call("vna_embassy_cdc_read", scratch + 32, 5) == 3
    assert uc.mem_read(scratch + 32, 3) == b"VNA"
    assert call("vna_embassy_cdc_write", scratch, 3, 0) == 3
    assert call("vna_embassy_usb_tx_pop", scratch + 32, 64) == 3
    assert uc.mem_read(scratch + 32, 3) == b"VNA"
    done.append("SEAM CDC echo: rx_push -> Cdc::read and Cdc::write -> tx_pop over the 64/128 B rings")

    # --- Cdc::reset(enabled) flush, no re-enumeration (DIRECT) ---
    assert call("vna_embassy_usb_rx_push", scratch, 3) == 3
    assert call("vna_embassy_cdc_write", scratch, 3, 0) == 3
    call("vna_embassy_cdc_reset", 1)
    assert call("vna_embassy_cdc_read", scratch + 32, 5) == 0, "reset must flush RX"
    assert call("vna_embassy_usb_tx_pop", scratch + 32, 64) == 0, "reset must flush TX"
    assert generation() == gen0, "Cdc::reset must not re-enumerate (generation unchanged)"
    call("vna_embassy_cdc_reset", 0)
    assert call("vna_embassy_cdc_write", scratch, 1, 0) == 0, "disabled CDC must not queue"
    call("vna_embassy_cdc_reset", 1)
    done.append("DIRECT Cdc::reset(true/false): both rings flushed, generation untouched, disabled write queues nothing")

    # --- Full TX ring: 100 ms stalled-host timeout (DIRECT + TIM2 model) ---
    uc.mem_write(scratch, bytes(range(128)))
    assert call("vna_embassy_cdc_write", scratch, 128, 0) == 128, "TX ring takes its full 128 B"
    assert call("vna_embassy_cdc_write", scratch, 1, 0) == 0
    wr(cnt, 1_000_000)
    model["advance"] = 1000  # each CNT read moves the modeled clock 10 ms
    assert call("vna_embassy_cdc_write", scratch, 4, 10_000) == 0, "stalled write must give up"
    elapsed = rd(cnt) - 1_000_000
    assert elapsed >= 10_000, f"write returned before its 100 ms budget ({elapsed} ticks)"
    model["advance"] = 0
    done.append(f"DIRECT stalled-host timeout: full 128 B ring, 100 ms write returned 0 after {elapsed} modeled ticks, interrupts left enabled (WFI stepped, wake not modeled)")

    # --- Generation bump ends a stalled write early (SEAM bus event) ---
    # The TX ring is still full. On the third CNT read (inside the
    # first wait) the harness delivers a fresh configured event
    # through the same board fn the device Handler calls.
    wr(cnt, 2_000_000)
    model["advance"] = 100
    model["action"] = (3, lambda: call("vna_embassy_usb_bus_event", 1))
    assert call("vna_embassy_cdc_write", scratch, 4, 10_000) == 0
    elapsed = rd(cnt) - 2_000_000
    assert generation() != gen0 and elapsed < 10_000, (elapsed, generation())
    model["advance"] = 0
    gen0 = generation()
    done.append(f"SEAM generation recovery: stalled write abandoned after {elapsed} modeled ticks on a mid-wait configured event")

    # --- Bus reset flushes the rings, new session writes again ---
    call("vna_embassy_usb_bus_event", 0)  # reset: flush + bump
    assert call("vna_embassy_usb_tx_pop", scratch + 32, 64) == 0, "bus reset must flush TX"
    call("vna_embassy_usb_bus_event", 1)
    assert call("vna_embassy_cdc_write", scratch, 3, 0) == 3
    assert call("vna_embassy_usb_tx_pop", scratch + 32, 64) == 3
    done.append("SEAM bus reset: rings flushed, generation bumped, next session writes succeed")

    # --- USART1: ring transfer, partial, reset (DIRECT + SEAM ends) ---
    uc.mem_write(scratch, b"Q")
    assert call("vna_embassy_uart_rx_push", scratch, 1) == 1
    assert call("vna_embassy_uart_read", scratch + 32, 4, 0) == 1
    assert uc.mem_read(scratch + 32, 1) == b"Q"
    uc.mem_write(scratch, bytes(range(64)))
    assert call("vna_embassy_uart_write", scratch, 64, 0) == 64, "UART TX ring takes its full 64 B"
    assert call("vna_embassy_uart_write", scratch, 1, 0) == 0
    call("vna_embassy_uart_reset")
    assert call("vna_embassy_uart_tx_pop", scratch + 32, 64) == 0, "UART reset must flush TX"
    done.append("SEAM USART1: rx_push -> Uart::read, Uart::write -> tx_pop at 64 B capacity, reset flushes")

    # --- USART1 finite read/write timeouts expire on the budget ---
    wr(cnt, 3_000_000)
    model["advance"] = 1000
    assert call("vna_embassy_uart_read", scratch, 4, 5_000) == 0
    assert rd(cnt) - 3_000_000 >= 5_000, "USART read returned before its budget"
    model["advance"] = 0
    done.append("DIRECT USART1 read timeout: empty ring, 50 ms budget expired before return (modeled TIM2)")

    # --- USART1 unbounded transmit_serial: drains only via the IRQ end ---
    assert call("vna_embassy_uart_write", scratch, 64, 0) == 64
    drained = []
    def drain_tx():
        drained.append(call("vna_embassy_uart_tx_pop", scratch + 64, 64))
    model["action"] = (2, drain_tx)  # inside the first wait_for_interrupt
    assert call("vna_embassy_uart_write", scratch, 4, 0xFFFF_FFFF) == 4, "unbounded write must queue all bytes once space frees"
    assert drained == [64]
    assert call("vna_embassy_uart_tx_pop", scratch + 64, 64) == 4
    done.append("DIRECT USART1 unbounded write (Ticks::MAX): waited in the TIM2 WFI loop until the IRQ-end drain freed space, then queued all bytes")

    # --- Baud validation + BRR (DIRECT, direct register path) ---
    usart1_brr = 0x4001380C
    for baud, want_ok, want_brr in (
        (0, 0, None),
        (1_000, 0, None),        # divisor 72000 > 65535
        (1_098, 0, None),        # divisor 65573 > 65535
        (5_000_000, 0, None),    # divisor 14 < 16
        (115_200, 1, 625),       # 72 MHz / 115200
        (38_400, 1, 1875),
        (4_500_000, 1, 16),      # divisor exactly 16
        (1_099, 1, 65_514),      # divisor 65514 <= 65535
    ):
        before = rd(usart1_brr)
        got = call("vna_embassy_uart_set_baud", baud)
        assert got == want_ok, (baud, got, want_ok)
        if want_brr is None:
            assert rd(usart1_brr) == before, f"rejected baud {baud} moved BRR"
        else:
            assert rd(usart1_brr) == want_brr, (baud, rd(usart1_brr), want_brr)
    done.append("DIRECT Uart::set_baud: 16..=65535 divisor validation at the boundaries, rejected bauds leave BRR untouched, accepted bauds write the exact oversampling-16 BRR")

    for line in done:
        print(f"embassy-transport: PASS {line}")
    print(
        "embassy-transport: NOT-RUN real TIM7 executor and USB/USART peripheral "
        "interrupts (no Unicorn model; pump futures are host-exercised only for "
        "USB in tests/usb_endpoint.rs, and the USART1 PAC IRQ handler itself "
        "does not run here, only its ring ends through the seam); the direct "
        "BRR write above is the only baud path, taken with the IRQ masked in "
        "the firmware; PA12 100 ms disconnect pulse timing; WFI wake "
        "delivery; recall of a TX byte already in TDR on reset"
    )


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--embassy":
        embassy_transport(sys.argv[2])
    else:
        exercise(sys.argv[1], False)
        exercise(sys.argv[2], True)
