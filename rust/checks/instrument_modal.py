"""Drive the real UI and read its console reply from the linked ChibiOS output queue."""

import struct
from unicorn import UC_HOOK_CODE, arm_const as reg
from boot import FLASH
from stack import disk_image


class ModalConsole:
    def __init__(self, h4, scenario):
        self.script = scenario == "script-busy"
        width, height, menu_height = (480, 320, 305) if h4 else (320, 240, 233)

        def tap(x, y):
            return f"touch {x} {y}\rrelease\r".encode()

        def menu(count, index):
            row = menu_height // max(count, 8)
            return tap(width - 30, row * index + row // 2)

        self.steps = [b"pause\r", b"sweep 1000000 2000000 3\r", b"pause\r", tap(140, 80)]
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
        self.injected = False
        self.recovery = False
        self.queue = 0
        self.sleep = None
        self.switch_depth = 0
        self.received = bytearray()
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
        if data == b"1.2.50":
            assert not self.in_dialog, "version executed within the message box"
            self.checked_reply = True

    def on_enqueue(self, uc):
        # Snapshot before the queue links the thread. Execute the actual sleep
        # and register save to check both the kernel guard and the stack tail.
        wait = uc.reg_read(reg.UC_ARM_REG_R1)
        if wait and self.injected:
            assert self.sleep is None and 0 < wait <= 10000 and self.queue
            self.sleep = uc.context_save(), bytes(uc.mem_read(0x20000000, self.ram_size))

    def drain(self, uc, symbols):
        # Stand in for the host consuming endpoint buffers. Their lengths and
        # payloads come from the firmware's actual ChibiOS buffer queue.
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

    def verify(self, uc, symbols, card):
        assert self.injected and self.recovery and self.checked_reply and self.switch_depth and card.reads
        if not self.script:
            assert card.writes
        self.drain(uc, symbols)
        # Saturation was established with zero-filled fixture packets. Every
        # subsequent byte, from the first echo to the final prompt, is data.
        received = bytes(self.received).lstrip(b"\0")
        version = b"version\r\n1.2.50\r\nch> "
        expected = (b"trace\r\nerr: busy\r\nch> touch 180 70\r\nch> release\r\nch> "
                    if self.script else version) + version
        assert received == expected, (received, expected)
        total = self.switch_depth + self.allowance
        assert total <= 1744, (self.switch_depth, self.allowance)
        assert bytes(uc.mem_read(symbols["__process_stack_base__"], 4)) == b"\x55" * 4
        print(f"Nested CDC: {len(received)} exact bytes, context switch PSP "
              f"{self.switch_depth} + {self.allowance} = {total}/1744 B")
