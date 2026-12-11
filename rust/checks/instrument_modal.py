"""Drive the real UI and read its console reply from the linked ChibiOS output queue."""

import os
import struct
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_WRITE, arm_const as reg
from boot import FLASH
from stack import disk_image

# Consistent with rust/crates/vna-app/src/version_spec.rs: check raw UTF-8
# bytes for displayable ASCII (0x20..=0x7e) BEFORE ordinary-space trimming.
def normalize_version(raw):
    if raw is None:
        return b"1.2.50-h1"
    raw_bytes = raw.encode("utf-8")
    if any(b < 0x20 or b > 0x7e for b in raw_bytes):
        raise ValueError(
            "VERSION must contain only displayable ASCII (0x20..=0x7e) before trimming"
        )
    return raw_bytes.strip(b" ") or b"1.2.50-h1"


VERSION = normalize_version(os.environ.get("VERSION"))


class ModalConsole:
    def __init__(self, h4, scenario):
        self.script = scenario.startswith("script-")
        self.display = scenario.startswith("script-display")
        self.serial = scenario.endswith("-uart")
        self.h4 = h4
        self.expect_record = bytearray()
        self.record_parts = 0
        width, height, menu_height = (480, 320, 305) if h4 else (320, 240, 233)

        def tap(x, y):
            return f"touch {x} {y}\rrelease\r".encode()

        def menu(count, index):
            row = menu_height // max(count, 8)
            return tap(width - 30, row * index + row // 2)

        self.steps = [b"pause\r", b"sweep 1000000 2000000 3\r", b"pause\r", tap(140, 80)]
        if self.display:
            self.steps.insert(3, b"refresh on\r")
        if self.script:
            # CONFIG, MORE, COMMAND, LOAD, first file.
            self.steps.extend((menu(9, 7), menu(9 if h4 else 8, 2), menu(9, 7),
                               menu(8, 4), tap(45, 10)))
        else:
            # SD CARD, S1P, one filename key, then ENTER.
            side = width // 10
            self.steps.extend((menu(9, 6), menu(8, 1),
                               tap(side // 2, height - 32 - 4 * side + side // 2),
                               tap(width - side // 2, height - 32 - side // 2)))
        self.stage = 0
        self.primed = False
        self.embassy_primed = False
        self.injected = False
        self.recovery = False
        self.queue = 0
        self.sleep = None
        self.switch_depth = 0
        self.received = bytearray()
        self.observed = bytearray()
        self.in_dialog = False
        self.checked_reply = False
        self.ram_size = 0xa000 if h4 else 0x4000
        self.allowance = 104 + 16 if h4 else 36

    def media(self):
        media = disk_image()
        script = b"msg 0 CHECKPOINT\r\n"
        for sector in (1, 10):
            media[sector * 512 + 3:sector * 512 + 5] = b"\xff\x0f"
        struct.pack_into("<11sB14xHI", media, 19 * 512, b"CHECK   CMD", 32, 2, len(script))
        media[33 * 512:33 * 512 + len(script)] = script
        return media

    def next_pass(self, rx):
        if not self.primed:
            return "prime"
        if rx:
            return None
        if self.stage < len(self.steps):
            rx.extend(self.steps[self.stage])
            self.stage += 1
        elif self.injected and not self.recovery:
            rx.extend(b"version\r")
            self.recovery = True
        elif self.recovery:
            return "done"
        return None

    def on_delay(self, ticks, rx):
        if self.stage == len(self.steps) and not self.injected:
            # Script msg 0 polls every 50 ms. The post-save notice sleeps 2 s.
            if ticks == (5000 if self.script else 200000):
                self.injected = True
                rx.extend(b"trace\rtouch 180 70\rrelease\r" if self.script else b"version\r")

    def observe_dialog(self, uc, symbols):
        address, = [pc for name, pc in symbols.items() if "message_box" in name]

        def enter(machine, pc, size, arg):
            self.in_dialog = True
            caller = machine.reg_read(reg.UC_ARM_REG_LR) & ~1

            def leave(machine, pc, size, arg):
                self.in_dialog = False
                machine.hook_del(hook)

            hook = machine.hook_add(UC_HOOK_CODE, leave, begin=caller, end=caller)

        uc.hook_add(UC_HOOK_CODE, enter, begin=address, end=address)

    def observe_write(self, data):
        if self.script and data == b"err: busy\r\n":
            assert self.in_dialog
            self.checked_reply = True
        # Match the executed version command reply immediately after its echoed
        # command line, not 1-byte console input echoes inside the modal dialog.
        if self.observed.endswith(b"version\r\n") and data == VERSION:
            assert not self.in_dialog, "version executed within the message box"
            self.checked_reply = True
        self.observed.extend(data)

    def transfer_record(self, data, records):
        if not records.observe(data):
            return False
        # The title/background fill arrives first. Exercise one complete
        # glyph, including its longer borrowed pixel slice, under backpressure.
        if (self.in_dialog and self.stage == len(self.steps) and not self.expect_record
                and len(data) == 14 and data.startswith(b"bulk\r\n")):
            self.record_parts = 3
        if self.record_parts:
            self.expect_record.extend(data)
            self.record_parts -= 1
            return True
        return False

    def on_enqueue(self, uc):
        # Snapshot before the queue links the thread. Execute the actual sleep
        # and register save to check both the kernel guard and the stack tail.
        wait = uc.reg_read(reg.UC_ARM_REG_R1)
        if wait and (self.injected or self.expect_record):
            assert self.sleep is None and self.queue
            assert wait == 0xffffffff if self.serial else 0 < wait <= 10000
            self.sleep = uc.context_save(), bytes(uc.mem_read(0x20000000, self.ram_size))

    def drain(self, uc, symbols):
        # Stand in for the host consuming endpoint buffers. Their lengths and
        # payloads come from the firmware's actual ChibiOS buffer queue.
        if self.serial:
            self.drain_uart(uc, symbols)
            return
        context = uc.context_save()
        scratch = 0x21004000
        uc.mem_map(scratch, 8192)

        def call(name, *args):
            uc.context_restore(context)
            uc.reg_write(reg.UC_ARM_REG_PSP, scratch + 8192)
            for register, value in zip((reg.UC_ARM_REG_R0, reg.UC_ARM_REG_R1), args):
                uc.reg_write(register, value)
            uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
            uc.emu_start(symbols[name] | 1, FLASH, count=150000)
            assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH, name
            return uc.reg_read(reg.UC_ARM_REG_R0)

        try:
            while True:
                call("obqTryFlushI", self.queue)
                packet = call("obqGetFullBufferI", self.queue, scratch)
                if not packet:
                    break
                count = int.from_bytes(uc.mem_read(scratch, 4), "little")
                assert 0 < count <= 64
                self.received.extend(uc.mem_read(packet, count))
                call("obqReleaseEmptyBufferI", self.queue)
        finally:
            uc.context_restore(context)
            uc.mem_unmap(scratch, 8192)

    def drain_uart(self, uc, symbols):
        # Each hardware TX-empty interrupt moves one queued byte into TDR.
        # Model the shift register emptying, and read the actual TDR write.
        saved = uc.context_save()
        irq = 37 if self.h4 else 27
        usart = 0x40013800
        read = lambda address: int.from_bytes(uc.mem_read(address, 4), "little")
        vector = read(FLASH + (16 + irq) * 4)
        def sent(machine, access, addr, size, value, arg):
            self.received.append(value & 255)
            machine.mem_write(usart + 0x1c, bytes(4))
        def epilogue(machine, pc, size, arg):
            machine.reg_write(reg.UC_ARM_REG_R0, 0xfffffff1)
        tdr = uc.hook_add(UC_HOOK_MEM_WRITE, sent, begin=usart + 0x28, end=usart + 0x28)
        exit_pc = symbols["_port_irq_epilogue"]
        exit_hook = uc.hook_add(UC_HOOK_CODE, epilogue, begin=exit_pc, end=exit_pc)
        try:
            for _ in range(66):
                if not (read(usart) & 0x80):
                    return
                uc.context_restore(saved)
                uc.reg_write(reg.UC_ARM_REG_PRIMASK, 0)
                uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
                uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | (irq + 16))
                uc.reg_write(reg.UC_ARM_REG_MSP, symbols["__main_stack_end__"])
                uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
                uc.mem_write(usart + 0x1c, (0x80).to_bytes(4, "little"))
                uc.emu_start(vector | 1, FLASH, count=150000)
                assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
            raise AssertionError("USART TX queue did not drain")
        finally:
            uc.hook_del(tdr)
            uc.hook_del(exit_hook)
            uc.context_restore(saved)

    def wake_writer(self, uc, symbols):
        # Model the USB completion before the timeout. Resume *inside* the
        # original write after its wait; it must copy and queue the bytes.
        saved, ram = self.sleep
        uc.mem_write(0x20000000, ram)
        uc.context_restore(saved)
        self.sleep = None
        self.drain(uc, symbols)
        uc.reg_write(reg.UC_ARM_REG_R0, 0)  # MSG_OK
        uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR))

    def judged_start(self, data):
        """True when this write opens the judged (post-prime) stream.

        Display scenarios capture the in-dialog bulk glyph record
        (the transfer_record start condition); the others capture
        the first write after the dialog injection.  The Embassy
        driver primes the TX ring at this point, where the retained
        driver had primed the output queue before the steps and
        forged every earlier write at the stream seam.
        """
        if self.display:
            return (self.in_dialog and self.stage == len(self.steps)
                    and not self.expect_record
                    and len(data) == 14 and data.startswith(b"bulk\r\n"))
        return self.injected and not self.embassy_primed

    def expected_received(self):
        version = b"version\r\n" + VERSION + b"\r\nch> "
        expected = (b"trace\r\nerr: busy\r\nch> touch 180 70\r\nch> release\r\nch> "
                    if self.script else version) + version
        if self.display:
            assert self.expect_record and self.record_parts == 0
            expected = bytes(self.expect_record)
        return expected

    def verify(self, uc, symbols, card):
        assert self.injected and self.recovery and self.switch_depth and card.reads
        assert self.checked_reply or self.display
        if not self.script:
            assert card.writes
        self.drain(uc, symbols)
        # Saturation was established with zero-filled fixture packets. Every
        # subsequent byte, from the first echo to the final prompt, is data.
        received = bytes(self.received).lstrip(b"\0")
        assert received == self.expected_received(), (received, self.expected_received())
        total = self.switch_depth + self.allowance
        assert total <= 1744, (self.switch_depth, self.allowance)
        assert bytes(uc.mem_read(symbols["__process_stack_base__"], 4)) == b"\x55" * 4
        transport = "USART" if self.serial else "CDC"
        print(f"Nested {transport}: {len(received)} exact bytes, context switch PSP "
              f"{self.switch_depth} + {self.allowance} = {total}/1744 B")

    def verify_embassy(self, uc, symbols, card, depth):
        """verify() with Embassy stack accounting.

        Same byte and dialog judges; the retained PSP switch depth
        has no Embassy counterpart (one MSP, no thread switch), so
        the depth charged here is the live MSP depth observed at
        the judged write's wait, plus the 104 B exception frame,
        against the placed .stack the paint tail also asserts.
        """
        assert self.injected and self.recovery and depth and card.reads
        assert self.checked_reply or self.display
        if not self.script:
            assert card.writes
        received = bytes(self.received).lstrip(b"\0")
        assert received == self.expected_received(), (received, self.expected_received())
        placed = symbols["__stack_end__"] - symbols["__stack_base__"]
        assert depth + 104 <= placed, (depth, placed)
        assert bytes(uc.mem_read(symbols["__stack_base__"], 4)) == b"\x55" * 4
        transport = "USART" if self.serial else "CDC"
        print(f"Nested {transport} (embassy): {len(received)} exact bytes, "
              f"judged-write MSP depth {depth} + 104 = {depth + 104}/{placed} B")
