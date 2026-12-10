"""Record and check the linked H4 instrument's I2C1 transactions.

Default mode runs the retained H4 ELF (boot.run to vna_rust_main).
--embassy runs the Embassy H4 ELF instead: boot.embassy_machine
from the reset vector to the vna_embassy_platform_ready marker,
where the M3 I2c1Port setup has loaded the init TIMINGR. Both
modes then drive the same C-ABI vna_i2c_transfer /
vna_i2c_working_timing symbols through the identical bus model,
cases and expectations below.
"""

import argparse
import hashlib
import json
from pathlib import Path

from unicorn import UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, arm_const as reg

from boot import FLASH, TIMER, embassy_machine, embassy_run_to, run

CR1, CR2, TIMINGR, ISR, ICR, RXDR, TXDR = (
    0x40005400 + offset for offset in (0, 4, 16, 24, 28, 36, 40)
)
BUSY, TXIS, TC, RXNE, STOPF, TCR = (1 << bit for bit in (15, 1, 6, 2, 5, 7))
NACK, BERR, ARLO, OVR = (1 << bit for bit in (4, 8, 9, 10))
RD, START, RELOAD, AUTOEND = (1 << bit for bit in (10, 13, 24, 25))
TIMINGS = (0x01545064, 0x00AA2841)
C_SOURCE = "4837afc9748ef1850fb997988d2f70001d916ee9"
CLEAR_FLAGS = STOPF | NACK | BERR | ARLO | OVR
RX_PATTERN = b"\x78\xa5"
RX_SENTINEL = 0xAA


class Bus:
    def __init__(
        self,
        uc,
        *,
        stall=0,
        busy_polls=0,
        fault_on=0,
        fault=0,
        rx_feed=RX_PATTERN,
        rxne_stall_after=0,
    ):
        self.stall, self.busy_polls = stall, busy_polls
        self.fault_on, self.fault = fault_on, fault
        self.rx_feed, self.rxne_stall_after = rx_feed, rxne_stall_after
        self.remaining = self.command = self.sticky_faults = 0
        self.hooks = [
            uc.hook_add(UC_HOOK_MEM_WRITE, self.write, begin=CR1, end=TXDR),
            uc.hook_add(UC_HOOK_MEM_READ, self.read, begin=CR1, end=RXDR),
        ]

    def start_capture(self):
        self.polls = self.berr_clears = self.pe_low_apb_reads = 0
        self.rx_reads = 0
        self.phases, self.events = [], []

    def release_stimulus(self):
        # Preserve controller state and sticky flags for the following transfer.
        self.stall = self.busy_polls = self.fault_on = self.fault = 0

    def write(self, uc, access, address, size, value, arg):
        if address == CR1:
            enabled = bool(value & 1)
            self.events.append(["pe", enabled])
            if not enabled:
                self.remaining = self.command = 0
        elif address == CR2:
            assert word(uc, CR1) & 1 and not value & (1 << 14), hex(value)
            assert value & START or self.command & RELOAD, hex(value)
            assert not value & ((1 << 11) | (1 << 12)), hex(value)
            self.command, self.remaining = value, (value >> 16) & 0xFF
            self.events.append(["phase", len(self.phases)])
            self.phases.append(
                dict(
                    address=(value & 0x3FF) >> 1,
                    direction="read" if value & RD else "write",
                    nbytes=self.remaining,
                    start=bool(value & START),
                    reload=bool(value & RELOAD),
                    autoend=bool(value & AUTOEND),
                    payload=[],
                )
            )
        elif address == ICR:
            self.sticky_faults &= ~value
            if value == BERR:
                self.berr_clears += 1
            else:
                self.events.append(["clear", value])
        elif address == TXDR:
            assert self.remaining and not self.command & RD
            self.phases[-1]["payload"].append(value)
            self.remaining -= 1
        else:
            assert address != TIMINGR, "recovery must preserve TIMINGR"

    def read(self, uc, access, address, size, value, arg):
        if address == CR1:
            if self.events and self.events[-1] == ["pe", False]:
                assert not word(uc, CR1) & 1
                self.pe_low_apb_reads += 1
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
                held = self.stall == flag and (
                    flag != RXNE or self.rx_reads >= self.rxne_stall_after
                )
                status = 0 if held else flag
                if status != STOPF:
                    status |= BUSY
                if flag == self.fault_on:
                    self.sticky_faults |= self.fault
            write_word(uc, ISR, status | self.sticky_faults)
        elif address == RXDR:
            assert self.remaining and self.command & RD
            payload = self.phases[-1]["payload"]
            value = self.rx_feed[len(payload) % len(self.rx_feed)]
            payload.append(value)
            self.rx_reads += 1
            self.remaining -= 1
            write_word(uc, RXDR, value)

    def close(self, uc):
        for hook in self.hooks:
            uc.hook_del(hook)


def word(uc, address):
    return int.from_bytes(uc.mem_read(address, 4), "little")


def write_word(uc, address, value):
    uc.mem_write(address, (value & 0xFFFFFFFF).to_bytes(4, "little"))


def transfer(uc, syms, bus, start_tick, tx, rn, *, address=0x60):
    bus.start_capture()
    enabled_before = bool(word(uc, CR1) & 1)
    faults_before = bus.sticky_faults
    syscnt = TIMER + 0x24
    write_word(uc, syscnt, start_tick)

    def tick(*_):
        bus.polls += 1
        write_word(uc, syscnt, start_tick + bus.polls - 1)

    clock = uc.hook_add(UC_HOOK_MEM_READ, tick, begin=syscnt, end=syscnt)
    # Call the same C ABI entry point as the Rust instrument's I2cPort.
    # Retained images name the process stack end; the Embassy image
    # has the single MSP stack end instead.
    sp = syms.get("__process_stack_end__", syms.get("__stack_end__")) - 16
    txbuf, rxbuf = sp - 1024, sp - 512
    if tx:
        uc.mem_write(txbuf, tx)
    if rn:
        uc.mem_write(rxbuf, bytes([RX_SENTINEL]) * rn)
    rx_initial = list(uc.mem_read(rxbuf, rn)) if rn else []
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
    result = uc.reg_read(reg.UC_ARM_REG_R0)
    phases = bus.phases
    received = list(uc.mem_read(rxbuf, rn)) if rn else []
    return result, dict(
        ok=result == 0,
        polls=bus.polls,
        elapsed_ticks=bus.polls,
        starts=sum(phase["start"] for phase in phases),
        bytes_sent=sum(
            len(phase["payload"]) for phase in phases if phase["direction"] == "write"
        ),
        berr_clears=bus.berr_clears,
        pe_enabled_after=bool(word(uc, CR1) & 1),
        pe_low_apb_reads=bus.pe_low_apb_reads,
        trace=dict(
            pe_enabled_before=enabled_before,
            faults_before=faults_before,
            faults_after=bus.sticky_faults,
            events=bus.events,
            phases=phases,
            rx_buffer_initial=rx_initial,
            rx_buffer=received,
        ),
    )


def phase(
    address, direction, size, payload, *, start=True, reload=False, autoend=False
):
    return dict(
        address=address,
        direction=direction,
        nbytes=size,
        payload=list(payload),
        start=start,
        reload=reload,
        autoend=autoend,
    )


def check_trace(observed, expected, *, error=0, attempted=True, before=True):
    # From C's i2c_begin/send/receive and wait at 4837afc. PE-off follows
    # the last failed poll. Only a subsequent i2c_begin turns it back on.
    events = [["pe", True], ["clear", CLEAR_FLAGS]] if attempted else []
    events.extend(["phase", i] for i in range(len(expected)))
    if attempted and error:
        events.append(["pe", False])
    trace = observed["trace"]
    assert trace["phases"] == expected, (expected, trace["phases"])
    assert trace["events"] == events, (events, trace["events"])
    data = [
        byte
        for item in expected
        if item["direction"] == "read"
        for byte in item["payload"]
    ]
    initial = trace["rx_buffer_initial"]
    assert initial == [RX_SENTINEL] * len(trace["rx_buffer"])
    assert trace["rx_buffer"] == data + initial[len(data) :]
    assert trace["pe_enabled_before"] == before
    assert observed["pe_enabled_after"] == (not attempted or error == 0)
    assert observed["pe_low_apb_reads"] == (3 if attempted and error else 0)


def judge_bus_fields(observed):
    phases = observed["trace"]["phases"]
    return dict(
        start_events=[
            dict(
                addr_7bit=f"0x{item['address']:02x}",
                dir=item["direction"],
                nbytes=item["nbytes"],
                autoend=item["autoend"],
            )
            for item in phases
            if item["start"]
        ],
        tx_bytes=[
            f"0x{byte:02x}"
            for item in phases
            if item["direction"] == "write"
            for byte in item["payload"]
        ],
    )


def judge_case(observed):
    trace, retry = observed["trace"], observed.get("retry")
    recovery_retry = None
    if retry is not None:
        recovery_retry = dict(
            ok=retry["ok"],
            pe_enabled_after=retry["pe_enabled_after"],
            **judge_bus_fields(retry),
        )
    return dict(
        **{k: v for k, v in observed.items() if k not in {"error", "trace", "retry"}},
        **judge_bus_fields(observed),
        rx_buf_init=[f"0x{byte:02x}" for byte in trace["rx_buffer_initial"]],
        rx_buf_after=[f"0x{byte:02x}" for byte in trace["rx_buffer"]],
        # Keep any received bytes even when the final STOP wait fails.
        rx_bytes=[
            f"0x{byte:02x}"
            for item in trace["phases"]
            if item["direction"] == "read"
            for byte in item["payload"]
        ],
        recovery_retry=recovery_retry,
    )


def main(image, *, candidate_path=None, trace_path=None, embassy=False):
    if embassy:
        uc, syms, state, _rd, _wr = embassy_machine(image)
        embassy_run_to(uc, syms, state, "vna_embassy_platform_ready")
    else:
        uc, syms = run(image, True, stop_at_instrument=True)
    init_timing = word(uc, TIMINGR)
    assert init_timing == TIMINGS[0]
    uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
    uc.emu_start(syms["vna_i2c_working_timing"] | 1, FLASH, count=200)
    working_timing = word(uc, TIMINGR)
    assert working_timing == TIMINGS[1]
    state = uc.context_save()

    transfer_data = b"\x21\x67"
    select = b"\x21"
    send = phase(0x60, "write", 2, transfer_data, autoend=True)
    send_stalled = phase(0x60, "write", 2, [], autoend=True)
    select_register = phase(0x18, "write", 1, select)
    read_register = phase(0x18, "read", 1, b"\x78", autoend=True)

    def check(
        case,
        expected,
        error=0,
        *,
        tx=transfer_data,
        rn=0,
        address=0x60,
        start_tick=0xFFFFFFF8,
        berr_clears=0,
        source_commit="c373b72",
        **stimulus,
    ):
        uc.context_restore(state)
        write_word(uc, CR1, 1)
        bus = Bus(uc, **stimulus)
        try:
            result, observed = transfer(
                uc, syms, bus, start_tick, tx, rn, address=address
            )
            assert result == error, (case, result, error)
            attempted = bool(tx or rn)
            check_trace(observed, expected, error=error, attempted=attempted)
            assert observed["elapsed_ticks"] == (2001 if error == 2 else int(attempted))
            assert observed["berr_clears"] == berr_clears
            record = dict(
                id=case, source_commit=source_commit, error=result, **observed
            )
            if attempted and error:
                bus.release_stimulus()
                result, retry = transfer(
                    uc,
                    syms,
                    bus,
                    start_tick + observed["elapsed_ticks"],
                    transfer_data,
                    0,
                )
                assert result == 0, (case, retry)
                check_trace(retry, [send], before=False)
                assert retry["polls"] == 1 and not retry["berr_clears"], (case, retry)
                assert (
                    retry["trace"]["faults_before"] == observed["trace"]["faults_after"]
                )
                assert not retry["trace"]["faults_after"], (case, retry)
                record["retry"] = retry
            actual.append(record)
        finally:
            bus.close(uc)
        assert word(uc, TIMINGR) == TIMINGS[1]

    actual = []
    check("tx_normal_wrap", [send])
    check(
        "rx_repeated_start",
        [select_register, read_register],
        tx=select,
        rn=1,
        address=0x18,
    )
    check("rx_only_single_start", [read_register], tx=b"", rn=1, address=0x18)
    # Compare the empty transfer here. The separate reload case exercises
    # the Rust length extension beyond C's 255-byte limit.
    check("invalid_len_rejected", [], 3, tx=b"", address=0x18, start_tick=100)
    for name, flag, expected in (
        ("busy", BUSY, []),
        ("txis", TXIS, [phase(0x18, "write", 1, [])]),
        ("tc", TC, [select_register]),
        ("rxne", RXNE, [select_register, phase(0x18, "read", 1, [], autoend=True)]),
        ("stopf", STOPF, [select_register, read_register]),
    ):
        check(
            f"timeout_{name}_20ms",
            expected,
            2,
            tx=select,
            rn=1,
            stall=flag,
            address=0x18,
            start_tick=0xFFFFFFFF - 500,
        )
    check(
        "timeout_stopf_20ms_rx_zero",
        [select_register, phase(0x18, "read", 1, b"\x00", autoend=True)],
        2,
        tx=select,
        rn=1,
        stall=STOPF,
        address=0x18,
        rx_feed=b"\x00",
        start_tick=0xFFFFFFFF - 500,
    )
    check(
        "timeout_rxne_20ms_partial_prefix",
        [select_register, phase(0x18, "read", 2, b"\x00", autoend=True)],
        2,
        tx=select,
        rn=2,
        stall=RXNE,
        address=0x18,
        rx_feed=b"\x00\x78",
        rxne_stall_after=1,
        start_tick=0xFFFFFFFF - 500,
    )
    check(
        "shared_single_deadline_busy_then_txis",
        [send_stalled],
        2,
        stall=TXIS,
        busy_polls=1201,
        start_tick=1000,
    )
    check(
        "spurious_berr_on_txis_succeeds",
        [send],
        fault_on=TXIS,
        fault=BERR,
        berr_clears=2,
        source_commit="0a0134a",
    )
    check(
        "spurious_berr_on_stopf_succeeds",
        [send],
        fault_on=STOPF,
        fault=BERR,
        berr_clears=1,
        source_commit="0a0134a",
    )
    check(
        "spurious_berr_does_not_extend_deadline",
        [send_stalled],
        2,
        stall=TXIS,
        fault_on=TXIS,
        fault=BERR,
        berr_clears=2000,
        source_commit="0a0134a",
        start_tick=0xFFFFFFFF - 500,
    )
    for name, fault, error in (
        ("late_final_byte_nack_stopf", NACK, 1),
        ("late_final_byte_arlo_stopf", ARLO, 3),
        ("late_final_byte_ovr_stopf", OVR, 3),
        ("berr_with_nack_stopf_aborts", BERR | NACK, 1),
    ):
        check(
            name,
            [send],
            error,
            fault_on=STOPF,
            fault=fault,
            berr_clears=int(bool(fault & BERR)),
            source_commit="c373b72+0a0134a",
        )
    check(
        "nack_on_tc_before_repeated_start",
        [select_register],
        1,
        tx=select,
        rn=1,
        address=0x18,
        fault_on=TC,
        fault=NACK,
        source_commit="c373b72+0a0134a",
    )

    # The C case also rejects 256 bytes. The established Rust HAL supports
    # reload across both phases.
    uc.context_restore(state)
    write_word(uc, CR1, 1)
    bus = Bus(uc, busy_polls=13)
    try:
        result, reload = transfer(uc, syms, bus, 0xFFFFFFF8, bytes(range(256)), 257)
    finally:
        bus.close(uc)
    assert result == 0 and reload["polls"] == 13, reload
    check_trace(
        reload,
        [
            phase(0x60, "write", 255, range(255), reload=True),
            phase(0x60, "write", 1, [255], start=False),
            phase(0x60, "read", 255, b"\x78\xa5" * 127 + b"\x78", reload=True),
            phase(0x60, "read", 2, b"\x78\xa5", start=False, autoend=True),
        ],
    )
    if trace_path:
        evidence = {
            "c_source": C_SOURCE,
            "image_sha256": hashlib.sha256(image.read_bytes()).hexdigest(),
            "cases": actual,
            "reload": reload,
        }
        trace_path.write_text(json.dumps(evidence, indent=2) + "\n")
    if candidate_path:
        projection = dict(
            schema="nanovna-h4-recovery-oracle/1",
            suite="i2c_v2_f303",
            c_commit=C_SOURCE,
            target="NANOVNA_F303",
            constants=dict(
                ch_cfg_st_frequency_hz=100000,
                stm32_i2c1_clock_mhz=72,
                stm32_i2c_speed_khz=900,
                stm32_i2c_init_t=f"0x{init_timing:08x}",
                stm32_i2c_timingr=f"0x{working_timing:08x}",
                deadline_ms=20,
                deadline_ticks=2000,
                rx_buf_sentinel=f"0x{RX_SENTINEL:02x}",
            ),
            cases=[judge_case(case) for case in actual],
        )
        candidate_path.write_text(json.dumps(projection, indent=2) + "\n")
    print(
        f"{len(actual)} H4 bus traces and all PE-reset retries matched independent expectations."
    )
    print(
        "Length difference: Rust rejects empty transfers and supports 256/257-byte reload; "
        "the C invalid-length case also rejects lengths above 255. Reload succeeded across timer wrap."
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument(
        "--candidate", type=Path, help="write f1a425d strict judge input"
    )
    parser.add_argument(
        "--trace", type=Path, help="write observed register and payload traces"
    )
    parser.add_argument(
        "--embassy",
        action="store_true",
        help="run on the Embassy H4 ELF (reset to platform marker)",
    )
    args = parser.parse_args()
    main(
        args.image,
        candidate_path=args.candidate,
        trace_path=args.trace,
        embassy=args.embassy,
    )
