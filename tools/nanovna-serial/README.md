# NanoVNA-H serial client

This package controls the headless Rust F072 over its USB CDC ACM framed
binary v1 interface. Select the port assigned by your operating system
and keep it exclusive to the client during a session.

On F072 firmware with the basic LCD panel, the unit starts in HOLD. Push the
rocker right to sweep continuously or left to hold the last reading. Both
controls work with USB disconnected. The panel shows the active calibration
slot or CAL OFF. After a complete sweep it shows the lowest sampled SWR
and its frequency. A USB sweep takes priority, uses the requested grid and
returns the unit to HOLD. Rocker right then runs that grid locally.

### Antenna analyzer on the F072

Connect the antenna to port 1. From HOLD or RUN, **press center, nudge left
twice, then press center** to open Antenna. The main menu still opens on S11
and a single left nudge still selects Exit. All actions take effect on release.

![Modeled F072 LCD with a band preset, overlaid SWR traces, tuning, a six-band scan, a flat load and a coax result](antenna.png)

* **Select a span.** Start with Active to use the current endpoints, or
  nudge left or right for 18 preset spans. Center starts a 101-point sweep.
  After a single-frequency USB scan, the selector starts on 160 m.
  The presets are measurement windows. For other endpoints, send a USB
  sweep first. Exit is just before Active.
* **Check calibration.** S11 CAL means the loaded reflection calibration
  covers the span. A wide calibration can still be sparse on a narrow band.
  To calibrate on the exact grid, open the live menu, choose **Use band and
  exit**, then open S11 from HOLD. The band choice alone writes nothing.
* **Read the trace.** Teal shows SWR from 1 at the bottom to 4 at the top.
  Higher readings clip at the top. The horizontal line marks 2. The white
  line marks the lowest sampled SWR. The display shows its frequency and
  signed impedance in ohms at a 50 Ω reference. A minimum at either edge
  may lie outside the span. A reflection magnitude range below 0.03 shows
  the center sample with NO DIP. Three dashes mean no finite passive SWR.
  The 2:1 width covers adjacent passing samples around the minimum. An
  inequality means at least one endpoint still passes.
* **Tune.** Right after the first full sweep opens live tuning at the marker.
  Left and right move one grid interval and reset the best reading. The bar
  spans SWR 1 to 4 with a white tick at 2. Center resumes the sweep.
* **Compare.** Center during a sweep opens the antenna menu. Hold + marker
  freezes the last complete sweep. Move with the rocker and press to tune.
  Save reference keeps an amber overlay in RAM until cleared, a different
  band is selected or the analyzer closes.
* **Scan 6 bands.** Each row gives SWR, the frequency of the minimum and
  calibration coverage. A flat row gives the center reading. Right starts
  the next group, center returns to the selected span and left opens Bands.
* **Coax test.** Calibrate at port 1 first. Leave the cable connected there
  and measure with its far end open, then shorted. Left aborts. The
  estimate uses the median magnitude of the square root of the product
  of the two input impedances. It excludes poorly separated readings,
  impedances outside 5–1000 Ω and strongly complex products. At least 51
  points must agree within 10% of the median. This works best for low-loss
  coax over a span with measurable phase change.
* **Exit.** From a sweep press center, left, center to return to HOLD with
  the original grid. A USB sweep can take over at any time in the analyzer
  and reacquires both channels. Calibration still has exclusive use of its
  grid while collecting standards.

### Calibrate using the F072 rocker

With the calibration-panel firmware, press the center of the rocker while
the instrument is on. Nudge left or right to move the highlight between
**S11**, **S11 + S21**, **Recall slot**, **Antenna** and **Exit**. Press and release the
center to activate the highlighted choice. **Exit** returns to **HOLD** and
shows the last measured SWR and frequency if a reading was available. From
the initial **S11** highlight, one left nudge selects **Exit**. Holding the
center during power-on starts the USB bootloader.

On builds with the control strip, the bottom row labels the three rocker
positions. A teal line lights above the detected contact while you press.
Release to act once. A red line across multiple contacts means the press
was ambiguous. Let the rocker return to neutral and try again.

![Modeled LCD showing HOLD, a left press in the menu, and Exit selected after release](rocker.png)

1. Check the displayed start and stop frequencies and point count. Calibration
   uses the current grid. A sweep from Python can set it before disconnecting
   USB. Use 21–101 points over a nonzero span.
2. At the measurement reference plane, connect open, short and 50 Ω load to
   port 1 as prompted. Press the center once each standard is connected.
   For S11 + S21, terminate both ports for isolation, then connect a through
   between ports 1 and 2. Select **Previous** to repeat a standard. A failed
   measurement stays on the same prompt with **Retry** highlighted. During
   acquisition a separate center click stops the current measurement.
3. The instrument highlights the first empty slot when available. Browse in
   either direction and click to review a destination. An occupied slot
   opens with **Back** highlighted. Choose **Replace** to overwrite it, or
   **Save** for an empty slot. Click to write.
   Select **Cancel** to leave. If you have captures, choose **Continue**
   or **Discard**.
   The saved calibration takes effect immediately. To use it again after
   reboot, select **Recall slot**, choose the slot and press the center.

While the panel owns the calibration grid, USB sweep and calibration-status
requests return BUSY. After saving, `cal-status` reports the applied slot
and its calibration grid.

From the repository root, with Python 3.10 or later in a virtual environment:

```sh
python -m pip install ./tools/nanovna-serial
nanovna-serial --port /dev/ttyACM0 version
nanovna-serial --port /dev/ttyACM0 sweep 1000000 5000000 101 > sweep.csv
nanovna-serial --port /dev/ttyACM0 sweep --format s1p 1000000 5000000 101 > reflection.s1p
nanovna-serial --port /dev/ttyACM0 cal-status
nanovna-serial --port /dev/ttyACM0 rocker-status
```

Use the corresponding port on your system, for example `COM3` on Windows.
CSV includes both measured channels. One-port Touchstone exports S11 at the
reported frequencies in Hz, with real and imaginary components and a 50 Ω
reference. Export requires a strictly increasing frequency grid and finite S11.

`cal-status` prints JSON. `slot` identifies the loaded flash slot, or is
`null` when no slot was loaded. `calibration_enabled`, the raw `status_bits`,
and the calibration grid describe the current settings. `last_scan` describes
the most recent completed host sweep, including the SWEEP request ID,
calibration, interpolation, electrical delays, and transmission offset. It is
`null` before the first sweep or after a failed acquisition. Keep the port
exclusive when associating a status reply with a trace. Older firmware
returns device error 1 for this query and supports both export formats.

`rocker-status` works even in the calibration menu. Compare two readings
around a single press and release. The `transitions` and `clicks` arrays
list left, center and right in that order. A clean click adds two transitions
and one click. Contact bounce can add more transitions. The firmware looks
for 10 ms of stable contact and 20 ms of neutral before accepting a click.
`rejected` counts mixed gestures and clicks that arrive while a previous
click is still pending. Counters wrap at 65,536 and reset on boot.
`contact_mask` shows the current contacts (left 2, center 4, right 8,
released 0). `running` and `calibration_menu` report the panel state.
Older firmware returns device error 1 for this query.

The `--timeout` option sets the per-request deadline in seconds.

```python
from nanovna_serial import NanoVNA

with NanoVNA.open("/dev/ttyACM0", timeout=10) as device:
    info = device.hello()
    print(info.firmware_version, info.max_points)
    for point in device.sweep(1_000_000, 5_000_000, min(info.max_points, 51)):
        print(point.frequency_hz, point.s11, point.s21)
    print(device.calibration_status())
```

`NanoVNA(stream)` accepts an already open serial-like object for offline
tests. It takes ownership of the object, which provides `read(size)` returning
up to that many bytes, `write(data)` returning the accepted byte count, and
`close()`. Provide nonblocking or individually bounded I/O; an empty read
means no bytes are currently available.

A sweep returns a tuple of points only after the matching completion frame
and all requested indices arrive. Each point includes the device-reported
integer frequency and complex S11 and S21. The stream may fragment or combine
frames arbitrarily. The client checks COBS framing, CRC, protocol version,
request ID, payload sizes and index coverage.

Invalid frames and incomplete operations raise an exception. A subsequent
explicit request gets a new ID and ignores older valid replies. Recovery from
malformed traffic proceeds at the next delimiter. If the peer omitted that
delimiter, the next frame's delimiter may be needed to establish alignment.
The client never automatically resends an interrupted operation. After a
transport disconnect, close the client and explicitly reopen the port.

Run the offline tests from this directory with:

```sh
PYTHONPATH=src python -B -m unittest discover -s tests -v
```

To check both sides together under Unicorn 2.1.4, use a linked F072
headless instrument and the `rust/checks` directory from its firmware
checkout. From this package directory:

```sh
PYTHONPATH=src "$BOOT_PYTHON" -B tests/linked_f072.py \
  --elf "$HEADLESS_ELF" --checks "$DEVICE_CHECKS" --artifacts "$SCRATCH_DIR"
```

The linked check uses modeled USB queues and distinct I²S stimuli to
verify a 101-point sweep, partial I/O, CRC and truncation rejection,
device acquisition failure, and recovery with fresh request IDs.
