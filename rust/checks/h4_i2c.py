"""Compare the linked H4 instrument's I2C1 transactions with the later C fixture."""

import json
from pathlib import Path
import sys

from unicorn import UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, arm_const as reg

from boot import FLASH, TIMER, run

CR1, CR2, TIMINGR, ISR, ICR, RXDR, TXDR = (
    0x40005400 + offset for offset in (0, 4, 16, 24, 28, 36, 40)
)
BUSY, TXIS, TC, RXNE, STOPF, TCR = (1 << bit for bit in (15, 1, 6, 2, 5, 7))
NACK, BERR, ARLO, OVR = (1 << bit for bit in (4, 8, 9, 10))
RD, START, RELOAD, AUTOEND = (1 << bit for bit in (10, 13, 24, 25))
TIMINGS = (0x01545064, 0x00AA2841)


class Bus:
    def __init__(self, uc, address, *, stall=0, busy_polls=0, fault_on=0, fault=0):
        self.address = address
        self.stall, self.busy_polls = stall, busy_polls
        self.fault_on, self.fault = fault_on, fault
        self.remaining = self.command = self.polls = 0
        self.starts = self.berr_clears = self.pe_low_apb_reads = 0
        self.sent = bytearray()
        self.disabled = False
        self.hooks = [
            uc.hook_add(UC_HOOK_MEM_WRITE, self.write, begin=CR1, end=TXDR),
            uc.hook_add(UC_HOOK_MEM_READ, self.read, begin=CR1, end=RXDR),
        ]

    def write(self, uc, access, address, size, value, arg):
        if address == CR1 and not value & 1:
            self.disabled = True
            self.remaining = self.command = 0
        elif address == CR2:
            assert word(uc, CR1) & 1 and not value & (1 << 14), hex(value)
            assert value & 1023 == self.address << 1, hex(value)
            assert value & START or self.command & RELOAD, hex(value)
            self.starts += bool(value & START)
            self.command, self.remaining = value, (value >> 16) & 255
        elif address == ICR:
            self.berr_clears += value == BERR
        elif address == TXDR:
            assert self.remaining and not self.command & RD
            self.sent.append(value)
            self.remaining -= 1
        else:
            assert address != TIMINGR, "recovery must preserve TIMINGR"

    def read(self, uc, access, address, size, value, arg):
        if address == CR1:
            self.pe_low_apb_reads += self.disabled and not word(uc, CR1) & 1
        elif address == ISR:
            if not self.command:
                status = (
                    BUSY if self.stall == BUSY or self.polls < self.busy_polls else 0
                )
            else:
                if self.remaining:
                    flag = RXNE if self.command & RD else TXIS
                elif self.command & RELOAD:
                    flag = TCR
                else:
                    flag = STOPF if self.command & AUTOEND else TC
                status = flag if self.stall != flag else 0
                if status != STOPF:
                    status |= BUSY
                if flag == self.fault_on:
                    status |= self.fault
            write_word(uc, ISR, status)
        elif address == RXDR:
            assert self.remaining and self.command & RD
            self.remaining -= 1
            write_word(uc, RXDR, 0x78)

    def close(self, uc):
        for hook in self.hooks:
            uc.hook_del(hook)


def word(uc, address):
    return int.from_bytes(uc.mem_read(address, 4), "little")


def write_word(uc, address, value):
    uc.mem_write(address, (value & 0xFFFFFFFF).to_bytes(4, "little"))


def transfer(uc, syms, start_tick, tx, rn, *, address=0x60, **stimulus):
    bus = Bus(uc, address, **stimulus)
    syscnt = TIMER + 0x24
    write_word(uc, syscnt, start_tick)

    def tick(*_):
        bus.polls += 1
        write_word(uc, syscnt, start_tick + bus.polls - 1)

    clock = uc.hook_add(UC_HOOK_MEM_READ, tick, begin=syscnt, end=syscnt)
    # Call the same C ABI entry point as the Rust instrument's I2cPort.
    sp = syms["__process_stack_end__"] - 16
    txbuf, rxbuf = sp - 1024, sp - 512
    if tx:
        uc.mem_write(txbuf, tx)
    if rn:
        uc.mem_write(rxbuf, bytes(rn))
    write_word(uc, sp, rn)
    for name, value in (
        (reg.UC_ARM_REG_SP, sp),
        (reg.UC_ARM_REG_LR, FLASH | 1),
        (reg.UC_ARM_REG_R0, address),
        (reg.UC_ARM_REG_R1, txbuf),
        (reg.UC_ARM_REG_R2, len(tx)),
        (reg.UC_ARM_REG_R3, rxbuf),
    ):
        uc.reg_write(name, value)
    try:
        uc.emu_start(syms["vna_i2c_transfer"] | 1, FLASH, count=250_000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH, "transfer failed to return"
    finally:
        uc.hook_del(clock)
        bus.close(uc)
    result = uc.reg_read(reg.UC_ARM_REG_R0)
    assert bus.sent == tx[: len(bus.sent)]
    if result == 0:
        assert bus.sent == tx and bytes(uc.mem_read(rxbuf, rn)) == b"\x78" * rn
    return result, dict(
        ok=result == 0,
        polls=bus.polls,
        elapsed_ticks=bus.polls,
        starts=bus.starts,
        bytes_sent=len(bus.sent),
        berr_clears=bus.berr_clears,
        pe_enabled_after=bool(word(uc, CR1) & 1),
        pe_low_apb_reads=bus.pe_low_apb_reads,
    )


def main(image, fixture_path):
    fixture = json.loads(Path(fixture_path).read_text())
    assert fixture["c_commit"] == "4837afc9748ef1850fb997988d2f70001d916ee9"
    assert (
        tuple(
            int(fixture["constants"][k], 16)
            for k in ("stm32_i2c_init_t", "stm32_i2c_timingr")
        )
        == TIMINGS
    )
    uc, syms = run(image, True, stop_at_instrument=True)
    assert word(uc, TIMINGR) == TIMINGS[0]
    uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
    uc.emu_start(syms["vna_i2c_working_timing"] | 1, FLASH, count=200)
    assert word(uc, TIMINGR) == TIMINGS[1]
    state = uc.context_save()

    def check(case, error, tx=b"\x21\x67", rn=0, start_tick=0xFFFFFFF8, **stimulus):
        uc.context_restore(state)
        write_word(uc, CR1, 1)
        result, observed = transfer(uc, syms, start_tick, tx, rn, **stimulus)
        assert result == error, (case, result, error)
        actual.append(dict(id=case, **observed))
        if error and observed["pe_low_apb_reads"]:
            result, retry = transfer(uc, syms, start_tick, tx, rn)
            assert result == 0 and retry["pe_enabled_after"], (case, retry)
        assert word(uc, TIMINGR) == TIMINGS[1]

    actual = []
    check("tx_normal_wrap", 0)
    check("rx_repeated_start", 0, tx=b"\x21", rn=1, address=0x18)
    check("invalid_len_rejected", 3, tx=b"", address=0x18, start_tick=100)
    for phase, flag in (
        ("busy", BUSY),
        ("txis", TXIS),
        ("tc", TC),
        ("rxne", RXNE),
        ("stopf", STOPF),
    ):
        check(
            f"timeout_{phase}_20ms",
            2,
            tx=b"\x21",
            rn=1,
            stall=flag,
            address=0x18,
            start_tick=0xFFFFFFFF - 500,
        )
    check(
        "shared_single_deadline_busy_then_txis",
        2,
        stall=TXIS,
        busy_polls=1201,
        start_tick=1000,
    )
    check("spurious_berr_on_txis_succeeds", 0, fault_on=TXIS, fault=BERR)
    check("spurious_berr_on_stopf_succeeds", 0, fault_on=STOPF, fault=BERR)
    check(
        "spurious_berr_does_not_extend_deadline",
        2,
        stall=TXIS,
        fault_on=TXIS,
        fault=BERR,
        start_tick=0xFFFFFFFF - 500,
    )
    for name, fault, error in (
        ("late_final_byte_nack_stopf", NACK, 1),
        ("late_final_byte_arlo_stopf", ARLO, 3),
        ("late_final_byte_ovr_stopf", OVR, 3),
        ("berr_with_nack_stopf_aborts", BERR | NACK, 1),
    ):
        check(name, error, fault_on=STOPF, fault=fault)
    check(
        "nack_on_tc_before_repeated_start",
        1,
        tx=b"\x21",
        rn=1,
        address=0x18,
        fault_on=TC,
        fault=NACK,
    )

    expected = [
        {k: v for k, v in case.items() if k != "source_commit"}
        for case in fixture["cases"]
    ]
    for reference, observed in zip(expected, actual, strict=True):
        assert observed == reference, (reference, observed)

    # The C case also rejects 256 bytes. The established Rust HAL supports
    # reload across both phases, and its address-only transfer is rejected above.
    result, reload = transfer(
        uc, syms, 0xFFFFFFF8, bytes(range(256)), 257, busy_polls=13
    )
    assert result == 0 and reload["starts"] == 2 and reload["polls"] == 13, reload
    print(
        f"{len(actual)} later C fixture records matched on the linked H4 instrument "
        "(the length case uses an empty transfer)."
    )
    print(
        "Length difference: Rust rejects empty transfers and supports 256/257-byte reload; "
        "the C invalid-length case also rejects lengths above 255. Reload succeeded across timer wrap."
    )


if __name__ == "__main__":
    main(*sys.argv[1:])
