"""Calibration code of the production images under Unicorn (T02 milestone (a)).

cal_done() and cal_interpolate() are called directly (armexec.ArmImage.call).
apply_CH0_error_term and apply_CH1_error_term have no symbol: GCC inlined
them into sweep() (main.c:1305-1345), so CalSweep runs sweep() itself.  Its
hardware drivers are answered by code hooks at their entry points, and no
byte of the image is changed:

  si5351_set_frequency   returns 0 (no settling delay)
  tlv320aic3204_select   returns
  calculate_gamma        stores the next queued sample at its argument and
                         returns: the sample plays the measured S11 or S21
  WFI in DSP_WAIT        clears wait_count and is skipped
  lcd_fill, applyEDelay  must not be reached (config._bandwidth = 0, and
                         the sweep mask has no e-delay or offset bits)

The peripheral regions sweep() touches (the system-time counter and GPIOC
for the LED) are mapped as RAM that reads zero.  Every call keeps the
armexec checks: the write allow-list, poisoned outputs that must be stored,
counted entries, canaries and the sentinel return.
"""

import struct

import unicorn
from unicorn import arm_const as A

from armexec import ArmImage, SCRATCH_BASE

THUMB_WFI = b"\x30\xbf"
PERIPHERALS = ((0x40000000, 0x10000), (0x48000000, 0x2000))
NAN_FILL = 0x7FC00001          # the cal-table cells a row does not provide


class CalImage:
    """One image, with current_props and config addressed through the
    baseline layout ({"properties_t._cal_status": (offset, size), ...})."""

    def __init__(self, elf_path, bin_path, target, layout):
        self.im = ArmImage(elf_path, target)
        self.target = target
        with open(bin_path, "rb") as fh:
            image = fh.read()
        if self.im.read(0x08000000, len(image)) != image:
            raise RuntimeError(f"{target}: the ELF load image differs from {bin_path}")
        self.layout = layout
        self.props = self.im.addr("current_props")
        self.cfg = self.im.addr("config")
        self.points = layout["properties_t._cal_data"][1] // 40
        if self.im.sym_size("current_props") != layout["properties_t"][1]:
            raise RuntimeError(f"{target}: current_props size differs from the layout")

    def _field(self, name):
        struct_name = "config_t" if name.startswith("config.") else "properties_t"
        field = name.split(".", 1)[1] if "." in name else name
        off, size = self.layout[f"{struct_name}.{field}"]
        return (self.cfg if struct_name == "config_t" else self.props) + off, size

    def put(self, name, value):
        addr, size = self._field(name)
        self.im.write(addr, value.to_bytes(size, "little"))

    def get(self, name):
        addr, size = self._field(name)
        return int.from_bytes(self.im.read(addr, size), "little")

    def cell(self, term, point):
        return self.props + self.layout["properties_t._cal_data"][0] + (term * self.points + point) * 8

    def write_cell(self, term, point, pair):
        self.im.write(self.cell(term, point), struct.pack("<2I", *pair))

    def read_cell(self, term, point):
        return struct.unpack("<2I", self.im.read(self.cell(term, point), 8))

    def fill_table(self, bits):
        self.im.write(self.cell(0, 0), struct.pack("<I", bits) * (10 * self.points))

    def cal_done(self, status, slots, cal_grid, sweep_grid, er_calls, copies):
        """cal_done() on a calibration grid of cal_grid[2] points whose point 0
        holds slots (five bit pairs).  er_calls and copies: the expected
        entries of eterm_calc_er and memcpy (the branch taken).  Returns
        (five bit pairs of point 0, status)."""
        im = self.im
        self.fill_table(NAN_FILL)
        for e, pair in enumerate(slots):
            self.write_cell(e, 0, pair)
        self.put("_cal_status", status)
        for name, v in zip(("_cal_frequency0", "_cal_frequency1", "_cal_sweep_points"), cal_grid):
            self.put(name, v)
        for name, v in zip(("_frequency0", "_frequency1", "_sweep_points"), sweep_grid):
            self.put(name, v)
        w = [(self.props, im.sym_size("current_props")), (im.addr("redraw_request"), 2),
             (im.addr("lastsaveid"), 2)]
        im.call("cal_done", writable=w, entries={"eterm_calc_er": er_calls, "memcpy": copies})
        return [self.read_cell(e, 0) for e in range(5)], self.get("_cal_status")

    def set_band_mode(self, mode):
        im = self.im
        w = [(im.addr(s), im.sym_size(s)) for s in ("active_band", "current_band", "current_freq", "clk_cache")]
        im.call("si5351_set_band_mode", iargs=(mode,), writable=w)

    def interpolate(self, cal_grid, band_mode, threshold, f, cells):
        """cal_interpolate(-1, f, out) after si5351_set_band_mode(band_mode),
        with every table cell NaN_FILL except cells {(term, point): pair}.
        Returns five bit pairs."""
        im = self.im
        self.set_band_mode(band_mode)
        self.put("config._harmonic_freq_threshold", threshold)
        for name, v in zip(("_cal_frequency0", "_cal_frequency1", "_cal_sweep_points"), cal_grid):
            self.put(name, v)
        self.fill_table(NAN_FILL)
        for (e, i), pair in cells.items():
            self.write_cell(e, i, pair)
        im.scratch_reset()
        out = im.alloc(im.poison(40), align=8)
        im.call("cal_interpolate", iargs=(0xFFFFFFFF, f, out), writable=[(out, 40)], must_write=[(out, 40)])
        return [struct.unpack("<2I", im.read(out + 8 * e, 8)) for e in range(5)]

    def band_table(self, mode):
        """The frequency column of band_modes[mode] as linked in the image."""
        im = self.im
        base = im.addr("band_modes")
        ptr, count = struct.unpack("<IB", im.read(base + 8 * mode, 5))
        return [struct.unpack("<I", im.read(ptr + 12 * i, 4))[0] for i in range(count)]

    def initial_threshold(self):
        """config._harmonic_freq_threshold as initialised in the image."""
        off, size = self.layout["config_t._harmonic_freq_threshold"]
        return int.from_bytes(self.im.elf.symbol_bytes("config")[off:off + size], "little")


class CalSweep(CalImage):
    """sweep(false, mask | SWEEP_APPLY_CALIBRATION) with the hooks above."""

    SWEEP_APPLY_CALIBRATION = 1 << 5

    def __init__(self, elf_path, bin_path, target, layout):
        super().__init__(elf_path, bin_path, target, layout)
        im, uc = self.im, self.im.uc
        for lo, size in PERIPHERALS:
            uc.mem_map(lo, size, unicorn.UC_PROT_READ | unicorn.UC_PROT_WRITE)
        self.queue, self.calls, self.unexpected = [], 0, []
        self.wait_count = im.addr("wait_count")

        def ret(uc):
            uc.reg_write(A.UC_ARM_REG_PC, uc.reg_read(A.UC_ARM_REG_LR))

        def set_frequency(uc, _addr, _size, _user):
            uc.reg_write(A.UC_ARM_REG_R0, 0)
            ret(uc)

        def select(uc, _addr, _size, _user):
            ret(uc)

        def gamma(uc, _addr, _size, _user):
            if not self.queue:
                self.unexpected.append("calculate_gamma without a queued sample")
                uc.emu_stop()
                return
            im.write(uc.reg_read(A.UC_ARM_REG_R0), struct.pack("<2I", *self.queue.pop(0)))
            self.calls += 1
            ret(uc)

        def never(uc, _addr, _size, sym):
            self.unexpected.append(f"{sym} entered")
            uc.emu_stop()

        def wfi(uc, addr, _size, _user):
            im.write(self.wait_count, b"\0\0")
            uc.reg_write(A.UC_ARM_REG_PC, (addr + 2) | 1)
        for sym, fn in (("si5351_set_frequency", set_frequency), ("tlv320aic3204_select", select),
                        ("calculate_gamma", gamma), ("lcd_fill", never), ("applyEDelay", never)):
            a = im.elf.symbol(sym, kind=2)[0] & ~1
            uc.hook_add(unicorn.UC_HOOK_CODE, fn, user_data=sym, begin=a, end=a)
        s_addr, s_size = im.elf.symbol("sweep", kind=2)[:2]
        s_addr &= ~1
        code = im.read(s_addr, s_size)
        self.wfis = [s_addr + i for i in range(0, s_size, 2) if code[i:i + 2] == THUMB_WFI]
        if len(self.wfis) != 2:
            raise RuntimeError(f"{target}: sweep() has {len(self.wfis)} WFI instructions, expected 2 (DSP_WAIT)")
        for a in self.wfis:
            uc.hook_add(unicorn.UC_HOOK_CODE, wfi, begin=a, end=a)

    def run(self, mask, status, terms, samples):
        """One sweep over len(terms) points: terms[i] = five bit pairs (the
        calibration point i, read by cal_interpolate(i, ...)), samples = the
        calculate_gamma results in call order (CH0 then CH1 per point).
        Returns (measured[0][:n], measured[1][:n]) of the selected channels
        (None for the other)."""
        im, n = self.im, len(terms)
        if not 1 <= n <= self.points:
            raise ValueError(n)
        self.put("_sweep_points", n)
        self.put("_cal_sweep_points", n)
        self.put("_cal_status", status)
        self.put("config._bandwidth", 0)
        self.fill_table(NAN_FILL)
        for i, pt in enumerate(terms):
            for e, pair in enumerate(pt):
                self.write_cell(e, i, pair)
        meas = im.addr("measured")
        stride = 8 * self.points
        channels = [ch for ch in (0, 1) if mask & (1 << ch)]
        must = []
        for ch in channels:
            im.write(meas + ch * stride, im.poison(8 * n))
            must.append((meas + ch * stride, 8 * n))
        self.queue, self.calls, self.unexpected = list(samples), 0, []
        w = [(meas, 2 * stride), (0x48000000, 0x2000)]
        w += [(im.addr(s), im.sym_size(s)) for s in ("p_sweep", "capture_flags", "wait_count", "ready_time",
                                                      "dsp_wait_reset", "background_color")]
        done = im.call("sweep", iargs=(0, mask | self.SWEEP_APPLY_CALIBRATION), result="u32", writable=w,
                       must_write=must, entries={"cal_interpolate": n})
        if self.unexpected or self.queue or self.calls != len(channels) * n or done != 1:
            raise RuntimeError(f"{self.target} sweep harness: {self.unexpected}, {len(self.queue)} samples left, "
                               f"{self.calls} calculate_gamma calls, sweep returned {done}")
        out = []
        for ch in (0, 1):
            out.append([struct.unpack("<2I", im.read(meas + ch * stride + 8 * i, 8)) for i in range(n)]
                       if ch in channels else None)
        return out[0], out[1]


__all__ = ["CalImage", "CalSweep", "NAN_FILL", "SCRATCH_BASE"]
