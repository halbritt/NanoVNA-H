#!/usr/bin/env python3
"""Verify the H4 linked touch watchdog-to-UI path, modal service, and rearming."""

import argparse
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
from unicorn import arm_const as reg

from boot import FLASH, RTC, TIMER, elapse_sleep, run
from boundary import I2c
from instrument_modal import VERSION
from spi_model import SdCard, SpiDma
from stack import disk_image

RCC = 0x40021000
TIM3 = 0x40000400
GPIOA = 0x48000000
GPIOB = 0x48000400
ADC1 = 0x50000000
ADC2 = 0x50000100
NVIC_ISER0 = 0xE000E100
NVIC_IPR_ADC12 = 0xE000E412
ADC12_IRQ = 18
ADC12_VEC_SLOT = 16 + ADC12_IRQ

H4_CAL = (380, 665, 3600, 3450)
H4_WIDTH, H4_HEIGHT = 480, 320
CAL_OFFSET = 16
TOUCH_THRESHOLD = 2000


def _calibrated(raw, low, high, size):
    span = size - 1 - 2 * CAL_OFFSET
    scaled = int(span * (raw - low) / (high - low))
    return max(0, min(size - 1, scaled + CAL_OFFSET))


def raw_for_pixel(px, py):
    """Invert H4_TOUCH_CALIBRATION so firmware touch_position recovers (px, py)."""
    span_x = H4_WIDTH - 1 - 2 * CAL_OFFSET
    span_y = H4_HEIGHT - 1 - 2 * CAL_OFFSET
    raw_x = H4_CAL[0] + int((px - CAL_OFFSET) * (H4_CAL[2] - H4_CAL[0]) / span_x)
    while _calibrated(raw_x, H4_CAL[0], H4_CAL[2], H4_WIDTH) < px:
        raw_x += 1
    raw_y = H4_CAL[1] + int((py - CAL_OFFSET) * (H4_CAL[3] - H4_CAL[1]) / span_y)
    while _calibrated(raw_y, H4_CAL[1], H4_CAL[3], H4_HEIGHT) < py:
        raw_y += 1
    assert _calibrated(raw_x, H4_CAL[0], H4_CAL[2], H4_WIDTH) == px, (px, raw_x)
    assert _calibrated(raw_y, H4_CAL[1], H4_CAL[3], H4_HEIGHT) == py, (py, raw_y)
    return raw_x, raw_y


def _word(uc, address):
    return int.from_bytes(uc.mem_read(address, 4), "little")


def _write(uc, address, value):
    uc.mem_write(address, struct.pack("<I", value & 0xFFFFFFFF))


def find_symbol(symbols, substring):
    matches = [addr for name, addr in symbols.items() if substring in name]
    assert len(matches) == 1, (substring, matches)
    return matches[0]


class TouchHardwareModel:
    """Disposable TIM3 + ADC2 + GPIOA/B + NVIC hardware model for the H4 panel."""

    def __init__(
        self,
        uc,
        *,
        bypass_irq=False,
        suppress_rearm=False,
        keep_awd1_unmasked=False,
    ):
        self.uc = uc
        self.bypass_irq = bypass_irq
        self.suppress_rearm = suppress_rearm
        self.keep_awd1_unmasked = keep_awd1_unmasked
        self.pressed_at = None
        self.press_coords = None
        self.adc2_isr = 1  # ADRD set after adc_init()
        self.adc2_ier = 0
        self.adc2_cr = 1  # ADEN set after adc_init()
        self.adc2_cfgr = 0
        self.adc2_tr1 = 0
        self.adc2_sqr1 = 0
        self.next_trgo_tick = None
        self.trgo_count = 0
        self.measure_reads = []
        self.watchdog_samples = 0
        self.watchdog_disarmed_once = False
        self.irq_latched = False
        # adc_init() enabled IRQ 18 (extStart later wrote ISER0 plain RAM in Unicorn).
        self.nvic_iser0 = (1 << ADC12_IRQ) | _word(uc, NVIC_ISER0)
        self.hooks = [
            uc.hook_add(UC_HOOK_MEM_WRITE, self._gpio_write, begin=GPIOA + 0x18, end=GPIOA + 0x1B),
            uc.hook_add(UC_HOOK_MEM_WRITE, self._gpio_write, begin=GPIOB + 0x18, end=GPIOB + 0x1B),
            uc.hook_add(UC_HOOK_MEM_WRITE, self._adc_write, begin=ADC1, end=ADC2 + 0x44),
            uc.hook_add(UC_HOOK_MEM_READ, self._adc_read, begin=ADC1, end=ADC2 + 0x44),
            uc.hook_add(UC_HOOK_MEM_WRITE, self._nvic_write, begin=0xE000E100, end=0xE000E19F),
        ]

    def _nvic_write(self, uc, access, addr, size, value, _arg):
        if addr == 0xE000E100:
            self.nvic_iser0 |= value
        elif addr == 0xE000E180:
            self.nvic_iser0 &= ~value

    def set_touch(self, px, py):
        self.pressed_at = (px, py)
        self.press_coords = raw_for_pixel(px, py)

    def release_touch(self):
        self.pressed_at = None
        self.press_coords = None

    def _pin_state(self, port, pin):
        moder = (_word(self.uc, port + 0x00) >> (pin * 2)) & 3
        pupdr = (_word(self.uc, port + 0x0C) >> (pin * 2)) & 3
        odr = (_word(self.uc, port + 0x14) >> pin) & 1
        return moder, pupdr, odr

    def touch_pin_states(self):
        return {
            "XP": self._pin_state(GPIOA, 6),
            "YP": self._pin_state(GPIOA, 7),
            "XN": self._pin_state(GPIOB, 0),
            "YN": self._pin_state(GPIOB, 1),
        }

    def in_sense_state(self):
        s = self.touch_pin_states()
        return (
            s["XP"] == (1, 0, 1)
            and s["XN"] == (1, 0, 1)
            and s["YP"][:2] == (0, 2)
            and s["YN"][:2] == (0, 0)
        )

    def in_measure_y_state(self):
        s = self.touch_pin_states()
        return (
            s["XP"] == (1, 0, 1)
            and s["XN"] == (1, 0, 0)
            and s["YP"][:2] == (3, 0)
            and s["YN"][:2] == (0, 0)
        )

    def in_measure_x_state(self):
        s = self.touch_pin_states()
        return (
            s["YN"] == (1, 0, 1)
            and s["YP"] == (1, 0, 0)
            and s["XN"][:2] == (0, 0)
            and s["XP"][:2] == (3, 0)
        )

    def tim3_ready(self):
        return (
            (_word(self.uc, RCC + 0x1C) & (1 << 1)) != 0
            and (_word(self.uc, TIM3 + 0x00) & 5) == 5
            and (_word(self.uc, TIM3 + 0x04) & 0x70) == 0x20
            and _word(self.uc, TIM3 + 0x28) == 71999
            and _word(self.uc, TIM3 + 0x2C) == 9
        )

    def watchdog_armed(self):
        return (
            (self.adc2_cr & 4) != 0
            and self.adc2_ier == 0x80
            and self.adc2_cfgr == 0x00801500
            and self.adc2_tr1 == (TOUCH_THRESHOLD << 16)
            and self.adc2_sqr1 == (4 << 6)
            and (self.nvic_iser0 & (1 << ADC12_IRQ)) != 0
        )

    def _gpio_write(self, uc, access, addr, size, value, _arg):
        base = addr & ~0x3FF
        set_bits = value & 0xFFFF
        clr_bits = (value >> 16) & 0xFFFF
        odr = (_word(uc, base + 0x14) & ~clr_bits) | set_bits
        _write(uc, base + 0x14, odr)

    def _sample_channel(self, ch):
        if ch == 4:
            if self.in_sense_state():
                return 3200 if self.press_coords is not None else 150
            if self.in_measure_y_state():
                assert self.press_coords is not None, "Y measure without active touch"
                self.measure_reads.append(("Y", self.press_coords[1]))
                return self.press_coords[1]
            raise AssertionError(f"ADC2 CH4 sample in unexpected GPIO state {self.touch_pin_states()}")
        if ch == 3:
            assert self.in_measure_x_state(), f"ADC2 CH3 sample in unexpected GPIO state {self.touch_pin_states()}"
            assert self.press_coords is not None, "X measure without active touch"
            self.measure_reads.append(("X", self.press_coords[0]))
            return self.press_coords[0]
        raise AssertionError(f"Unexpected ADC2 channel {ch}")

    def _adc_write(self, uc, access, addr, size, value, _arg):
        if addr < ADC2:
            return
        offset = addr - ADC2
        if offset == 0x00:  # ISR (write-1-to-clear)
            self.adc2_isr &= ~value
        elif offset == 0x04:  # IER
            self.adc2_ier = (value | 0x80) if self.keep_awd1_unmasked else value
        elif offset == 0x08:  # CR
            if value & 0x10:  # ADSTP stops conversion and clears ADSTP | ADSTART
                self.adc2_cr = (value & ~0x14) | 1
                self.watchdog_disarmed_once = True
            elif value & 0x04:  # ADSTART
                if (self.adc2_cfgr & (3 << 10)) != 0:
                    if self.suppress_rearm and self.watchdog_disarmed_once:
                        self.adc2_cr = value & ~0x04
                    else:
                        self.adc2_cr = value
                else:
                    ch = (self.adc2_sqr1 >> 6) & 0x1F
                    sample = self._sample_channel(ch)
                    _write(uc, ADC2 + 0x40, sample)
                    self.adc2_isr |= 0x04  # EOC
                    self.adc2_cr = value & ~0x04
            else:
                self.adc2_cr = value & ~(1 << 31)
        elif offset == 0x0C:  # CFGR
            self.adc2_cfgr = value
        elif offset == 0x20:  # TR1
            self.adc2_tr1 = value
        elif offset == 0x30:  # SQR1
            self.adc2_sqr1 = value

    def _adc_read(self, uc, access, addr, size, value, _arg):
        if addr < ADC2:
            offset = addr - ADC1
            if offset == 0x00:
                _write(uc, addr, _word(uc, addr) | 0x05)
            elif offset == 0x08:
                _write(uc, addr, _word(uc, addr) & ~((1 << 31) | (1 << 4) | (1 << 2)))
            elif offset == 0x40:
                _write(uc, addr, 1600)
            return
        offset = addr - ADC2
        if offset == 0x00:
            _write(uc, addr, self.adc2_isr)
        elif offset == 0x04:
            _write(uc, addr, self.adc2_ier)
        elif offset == 0x08:
            _write(uc, addr, self.adc2_cr)
        elif offset == 0x0C:
            _write(uc, addr, self.adc2_cfgr)
        elif offset == 0x20:
            _write(uc, addr, self.adc2_tr1)
        elif offset == 0x30:
            _write(uc, addr, self.adc2_sqr1)
        elif offset == 0x40:
            self.adc2_isr &= ~0x04

    def step_tim3(self, now_ticks):
        """Advance modeled TIM3 10 ms (1000-tick) periods and run ADC2 AWD1 when armed."""
        if not self.tim3_ready():
            return
        if self.next_trgo_tick is None:
            self.next_trgo_tick = now_ticks + 1000
            return
        while (now_ticks - self.next_trgo_tick) & 0xFFFFFFFF < 0x80000000:
            self.next_trgo_tick = (self.next_trgo_tick + 1000) & 0xFFFFFFFF
            self.trgo_count += 1
            if self.watchdog_armed():
                assert self.in_sense_state(), f"TIM3 TRGO fired while touch GPIO not in sense state: {self.touch_pin_states()}"
                sample = self._sample_channel(4)
                _write(self.uc, ADC2 + 0x40, sample)
                self.adc2_isr |= 0x04  # EOC
                self.watchdog_samples += 1
                low = self.adc2_tr1 & 0xFFF
                high = (self.adc2_tr1 >> 16) & 0xFFF
                if sample < low or sample > high:
                    self.adc2_isr |= 0x80  # AWD1

    def irq_pending(self):
        return (
            not self.bypass_irq
            and (self.nvic_iser0 & (1 << ADC12_IRQ)) != 0
            and (self.adc2_isr & self.adc2_ier & 0x80) != 0
        )

    def can_preempt(self):
        if self.uc.reg_read(reg.UC_ARM_REG_PRIMASK) != 0:
            return False
        basepri = self.uc.reg_read(reg.UC_ARM_REG_BASEPRI) & 0xFF
        prio = _word(self.uc, NVIC_IPR_ADC12 & ~3) >> ((ADC12_IRQ & 3) * 8) & 0xFF
        return basepri == 0 or prio < basepri


def run_touch_scenario(
    path,
    *,
    bypass_irq=False,
    suppress_rearm=False,
    keep_awd1_unmasked=False,
    swapped_judge=False,
):
    uc, symbols = run(path, True, stop_at_instrument=True)
    cpacr = _word(uc, 0xE000ED88)
    assert cpacr & (0xF << 20) == 0xF << 20
    uc.reg_write(reg.UC_ARM_REG_C1_C0_2, cpacr)
    uc.reg_write(reg.UC_ARM_REG_FPEXC, 1 << 30)

    ptop = symbols["__process_stack_end__"]
    pbase = symbols["__process_stack_base__"]
    mtop = symbols["__main_stack_end__"]
    mbase = symbols["__main_stack_base__"]
    reserve = ptop - pbase
    exception_low = ptop
    irq = False
    scheduling = None
    armed = False
    pending_irq = None
    usb_input = bytearray()
    output = bytearray()
    display_cells = 0

    card = SdCard(disk_image())

    def exchange(chip, data, receiving):
        nonlocal display_cells
        if chip == "display" and len(data) >= 512 and not receiving:
            display_cells += 1
        return bytes(len(data)) if chip == "display" else card.exchange(chip, data, receiving)

    spi = SpiDma(uc, exchange)
    bus = I2c(uc, 0, addresses=(0x18, 0x60))
    _write(uc, 0x1FFFF7BA, 1600)
    _write(uc, 0x40013008, 2)
    if symbols.get("usb_generation"):
        _write(uc, symbols["usb_generation"], 1)
    block = [(8000, 4000), (0, 0), (-8000, -4000), (0, 0)] * 24
    uc.mem_write(symbols["audio_dma"], b"".join(struct.pack("<hh", *p) for p in block))

    hw = TouchHardwareModel(
        uc,
        bypass_irq=bypass_irq,
        suppress_rearm=suppress_rearm,
        keep_awd1_unmasked=keep_awd1_unmasked,
    )

    vec34 = _word(uc, FLASH + ADC12_VEC_SLOT * 4)
    assert (vec34 & ~1) == symbols["Vector88"], (hex(vec34), hex(symbols["Vector88"]))
    prio = (_word(uc, NVIC_IPR_ADC12 & ~3) >> ((ADC12_IRQ & 3) * 8)) & 0xFF
    assert prio == 0x20, hex(prio)

    start = symbols["vna_wait_for_interrupt"]
    end = min(addr for addr in symbols.values() if addr > start)
    code = bytes(uc.mem_read(start, end - start))
    wfi = start + code.index(b"\x30\xbf")
    resumed = start + code.index(b"\x62\xb6", wfi - start + 2) + 2

    sym_touch_pos = find_symbol(symbols, "ui5input14touch_position")
    sym_normal_touch = find_symbol(symbols, "ui6normal5touch")
    sym_mode_menu = find_symbol(symbols, "ui4menu9mode_menu")
    sym_push_submenu = find_symbol(symbols, "ui4menu12push_submenu")
    sym_select_lever = find_symbol(symbols, "callbacks17select_lever_mode")
    sym_show_version = find_symbol(symbols, "ui7screens12show_version")
    sym_message_box = find_symbol(symbols, "ui4draw11message_box")
    sym_touch_wait_rel = find_symbol(symbols, "ui5input18touch_wait_release")
    sym_touch_start_wd = find_symbol(symbols, "ui5input20touch_start_watchdog")
    sym_touch_stop_wd = find_symbol(symbols, "ui5input19touch_stop_watchdog")

    events = {
        "vec88": 0,
        "handle_touch": 0,
        "mask": 0,
        "mask_in_isr": 0,
        "wd_start": 0,
        "wd_stop": 0,
        "mode_menu": 0,
        "submenus": [],
        "lever_modes": [],
        "show_version": 0,
        "message_box": 0,
        "positions": [],
    }
    in_modal_version = False
    in_modal_msg = False
    wait_release_sleeps = 0
    show_version_polls = 0
    idle_trgo_done = False
    tap1_sent = False
    msg_tap_sent = False
    stage = 0
    waits = 0
    audio_wakeups = 0
    # Stages:
    # 0: boot -> 3 idle TRGO ticks -> press Tap 1 (140, 80) during WFI
    # 1: wait for menu opened & rearm -> send pause\r
    # 2: wait for paused heartbeat -> press Tap 2 (450, 248) CONFIG submenu
    # 3: wait submenu & rearm -> press Tap 3 (450, 182) VERSION modal
    # 4: inside show_version: 1 idle 40ms poll -> Tap 4 (240, 160) exit -> rearm
    # 5: post-show_version rearm -> Tap 5 (100, 315) LM_FREQ_0 -> rearm
    # 6: send msg 0 CHECKPOINT\r -> Tap 6 (240, 160) inside 50ms sleep -> release on exit -> rearm
    # 7: post-msg rearm -> Tap 7 (400, 315) LM_FREQ_1 -> rearm -> send version\r -> done
    boot_steps = []
    stage_pass = 0
    in_wait_release = False
    exit_hooks = {}

    def _add_oneshot_ret(addr, key):
        if key in exit_hooks:
            return

        def on_ret(machine, pc, size, _):
            machine.hook_del(exit_hooks.pop(key))
            if key == "touch_position":
                x = machine.reg_read(reg.UC_ARM_REG_R0)
                y = machine.reg_read(reg.UC_ARM_REG_R1)
                x = x - 0x10000 if x & 0x8000 else x & 0xFFFF
                y = y - 0x10000 if y & 0x8000 else y & 0xFFFF
                events["positions"].append((x, y))
            elif key == "wait_release":
                nonlocal in_wait_release
                in_wait_release = False
            elif key == "show_version":
                nonlocal in_modal_version
                in_modal_version = False
                hw.release_touch()
            elif key == "message_box":
                nonlocal in_modal_msg
                in_modal_msg = False
                hw.release_touch()

        exit_hooks[key] = uc.hook_add(UC_HOOK_CODE, on_ret, begin=addr, end=addr)

    ports = {
        symbols["vna_cdc_connected"]: "cdc_conn",
        symbols["vna_stream_read"]: "stream_read",
        symbols["vna_stream_write"]: "stream_write",
        symbols["chThdSleep"]: "sleep",
        symbols["vna_stack_guards"]: "heartbeat",
        symbols["chVTDoSetI"]: "arm_timer",
        symbols["vna_audio_timeout"]: "deadline_cb",
        symbols["chSysHalt"]: "halt",
        wfi - 4: "handoff",
        wfi: "wfi",
        resumed: "unmasked",
        symbols["Vector88"]: "vec88",
        symbols["handle_touch_interrupt"]: "handle_touch",
        symbols["vna_touch_mask"]: "touch_mask",
        symbols["vna_start_touch_timer"]: "start_tim3",
        sym_touch_start_wd: "wd_start",
        sym_touch_stop_wd: "wd_stop",
        sym_touch_pos: "touch_pos",
        sym_touch_wait_rel: "wait_release",
        sym_mode_menu: "mode_menu",
        sym_push_submenu: "push_submenu",
        sym_select_lever: "select_lever",
        sym_show_version: "show_version",
        sym_message_box: "message_box",
    }

    def finish(result):
        uc.reg_write(reg.UC_ARM_REG_R0, result)
        uc.reg_write(reg.UC_ARM_REG_PC, uc.reg_read(reg.UC_ARM_REG_LR))

    def boundary(machine, pc, size, _):
        nonlocal scheduling, armed, pending_irq, stage, stage_pass, idle_trgo_done
        nonlocal in_wait_release, wait_release_sleeps, in_modal_version
        nonlocal show_version_polls, in_modal_msg
        name = ports[pc]
        if name == "halt":
            raise AssertionError(f"chSysHalt at {pc:#x}, stage={stage}")
        if name == "start_tim3":
            boot_steps.append("tim3")
        elif name == "wd_start":
            if not boot_steps or boot_steps[-1] == "tim3":
                boot_steps.append("wd_start")
            events["wd_start"] += 1
        elif name == "wd_stop":
            events["wd_stop"] += 1
        elif name == "vec88":
            events["vec88"] += 1
        elif name == "handle_touch":
            events["handle_touch"] += 1
        elif name == "touch_mask":
            events["mask"] += 1
            if irq:
                events["mask_in_isr"] += 1
        elif name == "touch_pos":
            _add_oneshot_ret(machine.reg_read(reg.UC_ARM_REG_LR) & ~1, "touch_position")
        elif name == "wait_release":
            in_wait_release = True
            wait_release_sleeps = 0
            _add_oneshot_ret(machine.reg_read(reg.UC_ARM_REG_LR) & ~1, "wait_release")
        elif name == "mode_menu":
            events["mode_menu"] += 1
        elif name == "push_submenu":
            events["submenus"].append(machine.reg_read(reg.UC_ARM_REG_R1))
        elif name == "select_lever":
            events["lever_modes"].append(machine.reg_read(reg.UC_ARM_REG_R1))
        elif name == "show_version":
            in_modal_version = True
            show_version_polls = 0
            events["show_version"] += 1
            assert not hw.watchdog_armed(), "ADC2 watchdog should be stopped in show_version"
            _add_oneshot_ret(machine.reg_read(reg.UC_ARM_REG_LR) & ~1, "show_version")
        elif name == "message_box":
            in_modal_msg = True
            events["message_box"] += 1
            assert hw.watchdog_armed(), "ADC2 watchdog must be armed entering msg 0"
            _add_oneshot_ret(machine.reg_read(reg.UC_ARM_REG_LR) & ~1, "message_box")
        elif name == "cdc_conn":
            finish(1)
        elif name == "stream_read":
            dest = machine.reg_read(reg.UC_ARM_REG_R1)
            count = min(len(usb_input), machine.reg_read(reg.UC_ARM_REG_R2))
            if count:
                uc.mem_write(dest, bytes(usb_input[:count]))
                del usb_input[:count]
            finish(count)
        elif name == "stream_write":
            src = machine.reg_read(reg.UC_ARM_REG_R1)
            count = machine.reg_read(reg.UC_ARM_REG_R2)
            output.extend(uc.mem_read(src, count))
            finish(count)
        elif name == "arm_timer":
            if (machine.reg_read(reg.UC_ARM_REG_R2) & ~1) == symbols["vna_audio_timeout"]:
                armed = True
        elif name == "deadline_cb":
            armed = False
        elif name == "handoff":
            nonlocal waits, tap1_sent
            deadline = _word(machine, TIMER + 0x34)
            now = _word(machine, TIMER + 0x24)
            rem = (deadline - now) & 0xFFFFFFFF
            if stage == 0 and not idle_trgo_done and hw.trgo_count >= 3:
                assert events["vec88"] == 0, f"Spurious Vector88 while untouched: {events['vec88']}"
                idle_trgo_done = True
            if stage == 0 and idle_trgo_done and not tap1_sent:
                hw.set_touch(140, 80)
                tap1_sent = True
            hw.step_tim3(now)
            if hw.irq_pending():
                pending_irq = "adc2"
            elif waits == 0 or rem <= 25 or rem > 0x7FFFFFFF:
                if rem <= 100:
                    now = deadline
                    _write(machine, TIMER + 0x24, now)
                    hw.step_tim3(now)
                if hw.irq_pending():
                    pending_irq = "adc2"
                else:
                    _write(machine, TIMER + 0x10, _word(machine, TIMER + 0x10) | 2)
                    pending_irq = "deadline"
            else:
                pending_irq = "audio"
        elif name == "wfi":
            waits += 1
            machine.reg_write(reg.UC_ARM_REG_PC, pc + 2 | 1)
        elif name == "unmasked":
            if pending_irq:
                scheduling, pending_irq = pending_irq, None
                machine.emu_stop()
        elif name == "sleep":
            nonlocal msg_tap_sent
            ticks = machine.reg_read(reg.UC_ARM_REG_R0)
            if in_wait_release and ticks == 100:
                wait_release_sleeps += 1
                if wait_release_sleeps >= 2:
                    hw.release_touch()
            if in_modal_version and ticks == 4000:
                show_version_polls += 1
                if show_version_polls == 1:
                    hw.set_touch(240, 160)
            if in_modal_msg and ticks == 5000 and not msg_tap_sent:
                hw.set_touch(240, 160)
                msg_tap_sent = True
            elapse_sleep(machine)
            now = _word(machine, TIMER + 0x24)
            hw.step_tim3(now)
            if stage == 0 and not idle_trgo_done and hw.trgo_count >= 3:
                assert events["vec88"] == 0, f"Spurious Vector88 while untouched: {events['vec88']}"
                idle_trgo_done = True
            if stage == 0 and idle_trgo_done and not tap1_sent:
                hw.set_touch(140, 80)
                tap1_sent = True
            if hw.irq_pending() and hw.can_preempt():
                scheduling = "adc2"
                machine.emu_stop()
        elif name == "heartbeat":
            passes = _word(machine, symbols["BOOT_HEARTBEAT"])
            if stage == 0:
                if passes == 0:
                    assert boot_steps == ["tim3", "wd_start"], f"unexpected boot touch init order: {boot_steps}"
                    assert hw.tim3_ready() and hw.watchdog_armed(), "TIM3/ADC2 watchdog not armed after boot"
                if events["mode_menu"] == 1:
                    assert hw.watchdog_armed(), "ADC2 watchdog not rearmed after Tap 1"
                    assert events["vec88"] == 1 and events["handle_touch"] == 1 and events["mask_in_isr"] == 1, events
                    usb_input.extend(b"pause\r")
                    stage = 1
                    stage_pass = passes
            elif stage == 1 and passes > stage_pass and not usb_input:
                assert hw.watchdog_armed()
                hw.set_touch(450, 248)  # Menu item 7: CONFIG
                stage = 2
                stage_pass = passes
            elif stage == 2 and passes > stage_pass and len(events["submenus"]) == 1:
                assert hw.watchdog_armed(), "ADC2 watchdog not rearmed after Tap 2 (CONFIG)"
                hw.set_touch(450, 182)  # CONFIG item 5: VERSION
                stage = 3
                stage_pass = passes
            elif stage == 3 and passes > stage_pass and events["show_version"] == 1 and not in_modal_version:
                assert hw.watchdog_armed(), "ADC2 watchdog not rearmed after show_version"
                hw.set_touch(100, 315)  # Bottom freq bar: LM_FREQ_0
                stage = 4
                stage_pass = passes
            elif stage == 4 and passes > stage_pass and len(events["lever_modes"]) == 1:
                assert hw.watchdog_armed(), "ADC2 watchdog not rearmed after Tap 5"
                usb_input.extend(b"msg 0 CHECKPOINT\r")
                stage = 5
                stage_pass = passes
            elif stage == 5 and passes > stage_pass and events["message_box"] == 1 and not in_modal_msg:
                assert hw.watchdog_armed(), "ADC2 watchdog not rearmed after modal msg 0"
                hw.set_touch(400, 315)  # Bottom freq bar: LM_FREQ_1
                stage = 6
                stage_pass = passes
            elif stage == 6 and passes > stage_pass and len(events["lever_modes"]) == 2:
                assert hw.watchdog_armed(), "ADC2 watchdog not rearmed after Tap 7"
                usb_input.extend(b"version\r")
                stage = 7
                stage_pass = passes
            elif stage == 7 and passes > stage_pass and not usb_input and VERSION in output:
                scheduling = "done"
                machine.emu_stop()

    for address in ports:
        uc.hook_add(UC_HOOK_CODE, boundary, begin=address, end=address)

    def fire_vector34():
        nonlocal irq, exception_low
        psp = uc.reg_read(reg.UC_ARM_REG_PSP)
        frame = 104 if uc.reg_read(reg.UC_ARM_REG_CONTROL) & 4 else 32
        exception_low = min(exception_low, (psp & ~7) - frame)
        ctx = uc.context_save()
        irq = True
        uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
        uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | ADC12_VEC_SLOT)
        uc.reg_write(reg.UC_ARM_REG_MSP, mtop)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(_word(uc, FLASH + ADC12_VEC_SLOT * 4) | 1, FLASH, count=150000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
        uc.context_restore(ctx)
        irq = False

    def fire_tim2_irq():
        nonlocal irq, exception_low
        psp = uc.reg_read(reg.UC_ARM_REG_PSP)
        frame = 104 if uc.reg_read(reg.UC_ARM_REG_CONTROL) & 4 else 32
        exception_low = min(exception_low, (psp & ~7) - frame)
        ctx = uc.context_save()
        irq = True
        uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
        uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | 28)
        uc.reg_write(reg.UC_ARM_REG_MSP, mtop)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(symbols["chSysTimerHandlerI"] | 1, FLASH, count=150000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
        uc.context_restore(ctx)
        irq = False
    def fire_audio_irq():
        nonlocal irq, exception_low, audio_wakeups
        audio_wakeups += 1
        half = audio_wakeups & 1
        _write(uc, 0x40020048, 192 if half else 96)
        now = (_word(uc, TIMER + 0x24) + 25) & 0xFFFFFFFF
        _write(uc, TIMER + 0x24, now)
        psp = uc.reg_read(reg.UC_ARM_REG_PSP)
        frame = 104 if uc.reg_read(reg.UC_ARM_REG_CONTROL) & 4 else 32
        exception_low = min(exception_low, (psp & ~7) - frame)
        ctx = uc.context_save()
        irq = True
        uc.reg_write(reg.UC_ARM_REG_CONTROL, 0)
        uc.reg_write(reg.UC_ARM_REG_XPSR, (1 << 24) | 14)
        uc.reg_write(reg.UC_ARM_REG_MSP, mtop)
        uc.reg_write(reg.UC_ARM_REG_R0, 2 if half else 4)
        uc.reg_write(reg.UC_ARM_REG_LR, FLASH | 1)
        uc.emu_start(symbols["i2s_lld_serve_rx_interrupt"] | 1, FLASH, count=150000)
        assert uc.reg_read(reg.UC_ARM_REG_PC) == FLASH
        uc.context_restore(ctx)
        irq = False
        hw.step_tim3(now)

    for _ in range(1200):
        scheduling = None
        pc = uc.reg_read(reg.UC_ARM_REG_PC)
        uc.emu_start(pc | 1, FLASH, count=40_000_000)
        if scheduling == "done":
            break
        if scheduling == "adc2":
            before = events["vec88"]
            fire_vector34()
            assert events["vec88"] == before + 1
            assert (hw.adc2_isr & 0x80) == 0, f"ADC2 AWD1 not cleared in ISR: {hw.adc2_isr:#x}"
            # Extra TIM3 TRGO before ui::process consumes the event must not re-fire Vector88.
            hw.step_tim3((_word(uc, TIMER + 0x24) + 1000) & 0xFFFFFFFF)
            assert not hw.irq_pending(), (
                f"Duplicate ADC2 IRQ pending while masked: isr={hw.adc2_isr:#x} ier={hw.adc2_ier:#x}"
            )
        elif scheduling == "audio":
            fire_audio_irq()
        elif scheduling == "deadline":
            fire_tim2_irq()
            assert not armed
            _write(uc, TIMER + 0x10, _word(uc, TIMER + 0x10) & ~2)
        else:
            pc_now = uc.reg_read(reg.UC_ARM_REG_PC)
            raise AssertionError(f"Unexpected stop at {pc_now:#x}, stage={stage}, events={events}")
    else:
        raise AssertionError(f"Touch scenario did not finish (stage={stage}, events={events})")

    # Verify stack guards and worst-case PSP depth including 104-byte FP exception frame.
    lows = []
    for base, top in ((pbase, ptop), (mbase, mtop)):
        memory = bytes(uc.mem_read(base, top - base))
        assert memory[:4] == b"\x55" * 4, "stack guard overwritten"
        lows.append(base + len(memory) - len(memory.lstrip(b"\x55")))
    required_psp = max(ptop - ((lows[0] & ~7) - 104), ptop - exception_low)
    assert required_psp <= 1744, f"PSP {required_psp} B exceeds 1744 B"

    expected_positions = [
        (140, 80),   # Tap 1: normal plot -> open top menu
        (450, 248),  # Tap 2: menu item 7 -> CONFIG submenu
        (450, 182),  # Tap 3: CONFIG item 5 -> VERSION modal
        (100, 315),  # Tap 5: post-show_version rearm -> LM_FREQ_0
        (400, 315),  # Tap 7: post-msg-0 rearm -> LM_FREQ_1
    ]
    if swapped_judge:
        expected_positions[0], expected_positions[1] = expected_positions[1], expected_positions[0]

    assert events["vec88"] == 6, events
    assert events["handle_touch"] == 6 and events["mask_in_isr"] == 6, events
    assert events["mode_menu"] == 1 and events["show_version"] == 1 and events["message_box"] == 1, events
    assert events["submenus"] == [283] and events["lever_modes"] == [2, 3], events
    assert events["wd_stop"] >= 6 and events["wd_start"] >= 6, events
    assert events["positions"] == expected_positions, (events["positions"], expected_positions)
    assert VERSION in output and hw.watchdog_armed() and hw.watchdog_samples >= 8 and display_cells > 0
    return {
        "psp": required_psp,
        "msp": mtop - lows[1],
        "trgo": hw.trgo_count,
        "wd_samples": hw.watchdog_samples,
        "measure_reads": len(hw.measure_reads),
        "vec88": events["vec88"],
        "positions": events["positions"],
        "lever_modes": events["lever_modes"],
        "display_cells": display_cells,
    }


def run_controls(path):
    """Run discriminating controls rejecting bypassed IRQ, missed rearm, unmasked dupes, and swapped judge."""
    cases = [
        ("bypass-adc-irq", dict(bypass_irq=True)),
        ("suppress-rearm", dict(suppress_rearm=True)),
        ("unmasked-awd1-dup", dict(keep_awd1_unmasked=True)),
        ("swapped-coord-judge", dict(swapped_judge=True)),
    ]
    for label, kwargs in cases:
        try:
            run_touch_scenario(path, **kwargs)
        except AssertionError as exc:
            print(f"Control {label} rejected cleanly: {exc}")
        else:
            raise AssertionError(f"Control {label} unexpectedly passed!")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--skip-controls", action="store_true")
    args = parser.parse_args()
    summary = run_touch_scenario(args.elf)
    print(
        f"{args.elf.name} H4 touch OK: {summary['vec88']} TIM3/ADC2 Vector88 IRQs, "
        f"{summary['trgo']} TIM3 TRGO edges, {summary['wd_samples']} AWD1 samples, "
        f"positions={summary['positions']}, lever_modes={summary['lever_modes']}, "
        f"PSP {summary['psp']}/1744 B, MSP {summary['msp']}/640 B"
    )
    if not args.skip_controls:
        run_controls(args.elf)


if __name__ == "__main__":
    main()
