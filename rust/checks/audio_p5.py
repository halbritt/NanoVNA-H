"""P5 offline audio-path accounting for the Embassy H4 ELF (plan M3).

Honest scope (plan M3 P5 clause, VERIFICATION.md section 3.6 style):
DIRECT Unicorn calls on the already-booted Embassy machine verify
the half-buffer copy and its race rejects (vna_audio_copy C ABI),
the DMA1_CHANNEL4 handler's flag/serve path, HTIF+TCIF overrun
marking the next block discontinuous (AUDIO_LOST), and the I2S2
register setup (I2s2Audio::start). The full-IRQ instruction count
(handler entry + copy + gate + F303Accumulator process branch) is
measured, plus the longest PRIMASK-masked run seen on the paths
executed here (the gate result copy inside the IRQ and the
SinCosTable publish in BoardAudio::reference).

There is no frozen Cortex-M4F cycle model in this repository
(VERIFICATION.md section 3.6 defines the F072 E2 gate and states
its own model is not frozen), so modeled time uses an explicitly
stated pessimistic cap of 4 cycles/instruction at 72 MHz plus 24
cycles exception entry/return, and prints CPI 1/2/4 rows. NOT-RUN:
a frozen-model cycle claim, real IRQ latency/DWT timing, the
PCMSYNC waveform and channel association (M8 hardware), masked
sections inside TIM7 executor/USB code not executed here, and the
P2 ADC handler cost (L7 not landed).
"""

import subprocess
import sys
from pathlib import Path

from unicorn import UC_HOOK_CODE, UcError, arm_const as reg

from boot import FLASH, TIMER, TOOLS, embassy_machine, embassy_run_to

SPI2 = 0x40003800
DMA1 = 0x40020000
DMA_ISR, DMA_IFCR = DMA1, DMA1 + 0x04
CH4_CCR, CH4_CNDTR, CH4_CPAR, CH4_CMAR = (DMA1 + o for o in (0x44, 0x48, 0x4C, 0x50))
GIF, TCIF, HTIF, TEIF = 1, 1 << 1, 1 << 2, 1 << 3
SYSCLK = 72_000_000
CPI_CAP = 4
EXCEPTION_CYCLES = 24
# Acquisition<Sums> layout in this ELF, read from the deliver /
# cancel_pending disassembly (GATE+32 ready, +36 wait, +38 reset_at,
# +40 idle_callback; the Sums result occupies +0..32). The harness
# asserts the layout behaviourally (wait must decrement per block),
# so a layout change fails loudly instead of passing silently.
GATE_READY, GATE_WAIT, GATE_RESET, GATE_IDLE = 32, 36, 38, 40


def main(image):
    uc, syms, state, rd, wr = embassy_machine(image)
    embassy_run_to(uc, syms, state, "vna_embassy_platform_ready")
    done = []

    def find(*parts):
        hits = [a for n, a in syms.items() if all(p in n for p in parts)]
        assert hits, f"no symbol matching {parts}"
        return hits[0]

    def call(addr, regs=None, count=5_000_000):
        for r, v in (regs or {}).items():
            uc.reg_write(r, v)
        uc.reg_write(reg.UC_ARM_REG_SP, syms["__stack_end__"] - 16)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.reg_write(reg.UC_ARM_REG_PRIMASK, 0)
        try:
            uc.emu_start(addr | 1, FLASH, count=count)
        except UcError as exc:
            raise AssertionError(f"direct call {addr:#x}: {exc}") from exc
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH, "direct call did not return"

    class Counter:
        def __init__(self):
            self.insns = self.masked_run = self.max_masked = 0
            self.hook = uc.hook_add(UC_HOOK_CODE, self._count)

        def _count(self, u, a, s, _):
            self.insns += 1
            if u.reg_read(reg.UC_ARM_REG_PRIMASK):
                self.masked_run += 1
                self.max_masked = max(self.max_masked, self.masked_run)
            else:
                self.masked_run = 0

        def stop(self):
            uc.hook_del(self.hook)
            return self.insns, self.max_masked

    audio_dma = syms["audio_dma"]
    gate = find("5audio4GATE")
    lost_addr = find("AUDIO_LOST")
    seq_addr = find("AUDIO_SEQUENCE")
    sink_addr = find("AUDIO_SINK")
    scratch = 0x20009E00

    def half_word(half, i):
        ref = (1000 + 97 * half + i) & 0xFFFF
        meas = (-(500 + 31 * half + i)) & 0xFFFF
        return (meas << 16) | ref

    for half in (0, 1):
        for i in range(48):
            wr(audio_dma + 4 * (48 * half + i), half_word(half, i))

    # --- I2s2Audio::start register setup (i2s.c initI2S) ---
    call(find("I2s2Audio", "5start"))
    assert rd(SPI2 + 0x1C) == 0x0DB0, hex(rd(SPI2 + 0x1C))
    assert rd(SPI2 + 0x20) == 0
    assert rd(SPI2) == 0 and rd(SPI2 + 4) == 1, "SPI2 CR1/CR2(RXDMAEN)"
    assert rd(CH4_CNDTR) == 192 and rd(CH4_CPAR) == SPI2 + 0x0C
    assert rd(CH4_CMAR) == audio_dma
    assert rd(CH4_CCR) == 0x35A7, hex(rd(CH4_CCR))
    assert rd(0xE000E100) & (1 << 14), "DMA1_CHANNEL4 NVIC not enabled"
    assert uc.mem_read(0xE000E400 + 14, 1)[0] == 0x30, "CH4 priority byte != P3"
    done.append("start: I2SCFGR=0x0DB0 I2SPR=0 CR2=RXDMAEN, DMA 192 halfwords "
                "CPAR=SPI2.DR CMAR=audio_dma CCR=0x35A7, NVIC CH4 on at 0x30")

    # Publish the sink exactly as BoardAudio::start does before arming
    # (audio.rs start), standing in for its inlined trait method.
    wr(sink_addr, find("5audio7deliver") | 1)

    # --- vna_audio_copy: copy + race rejects (board_glue.c:41-55) ---
    def copy_case(name, flags, isr_flags, cndtr, want, want_half=None):
        sentinel = b"\xaa" * 192
        uc.mem_write(scratch, sentinel)
        wr(DMA_ISR, isr_flags << 12)
        wr(CH4_CNDTR, cndtr)
        call(syms["vna_audio_copy"], {reg.UC_ARM_REG_R0: flags, reg.UC_ARM_REG_R1: scratch})
        got = uc.reg_read(reg.UC_ARM_REG_R0)
        assert got == want, f"{name}: copy returned {got}, want {want}"
        if want_half is not None:
            expect = b"".join(
                half_word(want_half, i).to_bytes(4, "little") for i in range(48)
            )
            assert uc.mem_read(scratch, 192) == expect, f"{name}: snapshot mismatch"
        elif not want:
            pass  # a rejected copy may still have written dst (TEIF path)
        done.append(f"copy {name}: -> {bool(want)}"
                    + (f", half{want_half} snapshot exact" if want_half is not None else ""))

    copy_case("HT half0", HTIF | GIF, HTIF | GIF, 96, 1, 0)
    copy_case("TC half1", TCIF | GIF, TCIF | GIF, 190, 1, 1)
    copy_case("HT+TC overrun", HTIF | TCIF | GIF, HTIF | TCIF | GIF, 96, 0)
    copy_case("CNDTR still in copied half", HTIF | GIF, HTIF | GIF, 150, 0)
    copy_case("TEIF", HTIF | TEIF | GIF, HTIF | TEIF | GIF, 96, 0)
    copy_case("opposite flag during copy", HTIF | GIF, HTIF | TCIF | GIF, 96, 0)

    # --- DMA1_CHANNEL4 handler through the gate ---
    handler = syms["DMA1_CHANNEL4"]
    wr(TIMER + 0x24, 1000)  # TIM2 CNT: gate ready=0 is in the past

    def gate16(off):
        return int.from_bytes(uc.mem_read(gate + off, 2), "little")

    def serve(isr_flags, cndtr, counter=None):
        wr(DMA_ISR, isr_flags << 12)
        wr(CH4_CNDTR, cndtr)
        seq_before = rd(seq_addr)
        call(handler)
        assert rd(seq_addr) == (seq_before + 1) & 0xFFFFFFFF
        assert rd(DMA_IFCR) == isr_flags << 12, "IFCR clear mismatch"

    # Idle: valid callback with no acquisition pending.
    serve(HTIF | GIF, 96)
    assert uc.mem_read(gate + GATE_IDLE, 1)[0] == 1
    assert uc.mem_read(lost_addr, 1)[0] == 0
    done.append("handler idle: sequence+1, IFCR cleared, idle callback noted")

    # Reset branch (first block) then process branch (accumulator).
    wr(gate + GATE_READY, 0)
    uc.mem_write(gate + GATE_RESET, (2).to_bytes(2, "little"))
    uc.mem_write(gate + GATE_WAIT, (2).to_bytes(2, "little"))
    c = Counter()
    serve(HTIF | GIF, 96)
    reset_insns, reset_masked = c.stop()
    assert gate16(GATE_WAIT) == 1, f"wait after reset block: {gate16(GATE_WAIT)}"
    c = Counter()
    serve(TCIF | GIF, 190)
    proc_insns, proc_masked = c.stop()
    assert gate16(GATE_WAIT) == 0, f"wait after process block: {gate16(GATE_WAIT)}"
    done.append(f"handler reset branch: {reset_insns} insns, wait 2->1")
    done.append(f"handler process branch: {proc_insns} insns (entry+copy+gate+"
                f"F303Accumulator), wait 1->0, result published")

    # Overrun: HT+TC together drops the block and marks discontinuity;
    # the next good block is delivered and clears the mark.
    uc.mem_write(gate + GATE_WAIT, (2).to_bytes(2, "little"))
    serve(HTIF | TCIF | GIF, 96)
    assert gate16(GATE_WAIT) == 2
    assert uc.mem_read(lost_addr, 1)[0] == 1, "overrun did not mark discontinuity"
    serve(HTIF | GIF, 96)
    assert gate16(GATE_WAIT) == 1
    assert uc.mem_read(lost_addr, 1)[0] == 0, "discontinuity not cleared after delivery"
    done.append("handler HT+TC overrun: block dropped, discontinuity marked, "
                "next good block delivered and mark cleared")

    # Longest foreground masked section on the audio path: the
    # SinCosTable publish inside BoardAudio::reference. Both R0/R1
    # carry the offset so the call is right whether or not the ZST
    # self is in the ABI.
    c = Counter()
    call(find("BoardAudio", "reference"),
         {reg.UC_ARM_REG_R0: 5000, reg.UC_ARM_REG_R1: 5000}, count=20_000_000)
    _ref_insns, ref_masked = c.stop()
    max_masked = max(proc_masked, reset_masked, ref_masked)
    done.append(f"PRIMASK dynamic census: max masked run {max_masked} insns "
                f"(IRQ process {proc_masked}, IRQ reset {reset_masked}, "
                f"reference publish {ref_masked})")

    # Static CPSID census over the whole ELF (count only; the TIM7
    # executor/USB sections are not executed here, named NOT-RUN).
    dis = subprocess.check_output(
        [TOOLS / "arm-none-eabi-objdump", "-d", str(image)], text=True)
    by_addr = sorted((a, n) for n, a in syms.items() if FLASH <= a < FLASH + 0x40000)
    sites = []
    for line in dis.splitlines():
        if "cpsid" in line:
            addr = int(line.split(":", 1)[0].strip(), 16)
            fn = next((n for b, n in reversed(by_addr) if b <= addr), "?")
            sites.append(fn)
    done.append(f"PRIMASK static census: {len(sites)} cpsid sites in "
                f"{len(set(sites))} functions (executor/USB sites not executed)")

    # --- Modeled time under the stated cap (no frozen F303 model) ---
    for cpi in (1, 2, CPI_CAP):
        cycles = (proc_insns + max_masked) * cpi + EXCEPTION_CYCLES
        print(f"audio-p5: modeled CPI={cpi}: ({proc_insns}+{max_masked})*{cpi}"
              f"+{EXCEPTION_CYCLES} = {cycles} cycles = {cycles / SYSCLK * 1e6:.1f} us")
    cycles = (proc_insns + max_masked) * CPI_CAP + EXCEPTION_CYCLES
    used = cycles / SYSCLK * 1e6
    assert used <= 200.0, f"modeled {used:.1f} us exceeds 200 us at CPI cap {CPI_CAP}"
    for line in done:
        print(f"audio-p5: PASS {line}")
    print(f"audio-p5: PASS modeled processing+max-latency {used:.1f} us <= 200 us "
          f"at the stated CPI<={CPI_CAP} cap ({250.0 - used:.1f} us slack to the "
          f"250 us half-buffer deadline)")
    print("audio-p5: NOT-RUN frozen Cortex-M4F cycle model (none exists in this "
          "repo; VERIFICATION.md 3.6 is the F072 gate and is itself unfrozen); "
          "real IRQ latency and DWT timing, PCMSYNC waveform and S11/S21 "
          "association (M8 hardware); TIM7/USB executor masked sections and "
          "the P2 ADC handler (not executed / not landed)")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
