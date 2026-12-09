# C feature inventory

Baseline `cb6427c9c20002ebe26efd55808e50daee837bce`. H is the F072 build and H4 is the F303 build. Locators refer to the pinned C source. “Both” means present in the two default builds. Conditional debug commands are listed because they have dispatch entries, with their actual build availability. The linked ELFs provide an independent check of command handler presence and persistent layout. See [BASELINE.md](BASELINE.md).

## Console

The main thread serves USB CDC or USART1. Interactive input uses carriage return, local echo, up to 63 data bytes before the terminating NUL, and up to four arguments. The parser recognizes whitespace-separated tokens and double-quoted arguments. Normal text uses CRLF and the prompt `ch> `. The dispatcher responds `err: busy` during rejected operations. Binary payloads share the interactive transport with the command echo and prompt. See `main.c:35–63,3417–3518,3570–3597,3699–3717` and `common.c:177–197`.

| Flag | Value | Dispatch |
|---|---:|---|
| W | 1 | `CMD_WAIT_MUTEX` runs on the sweep/UI thread via the queued handoff |
| B | 2 | `CMD_BREAK_SWEEP` posts `OP_CONSOLE` before execution |
| U | 4 | `CMD_RUN_IN_UI` can bypass the wait during UI mode when the UI is available |
| L | 8 | `CMD_RUN_IN_LOAD` allows quiet execution in an SD script |
| A | 16 | `CMD_RUN_IN_UI_ANYTIME` permits the U bypass during UI busy states, subject to the measurement I/O guard |
| X | 32 | `CMD_USES_WORKSPACE` claims the shared display/SD scratch arena and gates admission |

Flag values and policy come from `main.c:3153–3164,3473–3518`. A reply of “silent” has no command-specific payload on successful execution. Usage and error paths may still print text.

| ID | Command and arguments | Flags | Reply / effect | Target | Dispatch / handler |
|---|---|---|---|---|---|
| CMD-scan | `scan` start-Hz stop-Hz [points] [outmask] | W B | Text rows or binary when bit 7 is set. No rows when mask is zero. | Both | `main.c:3169,1584` |
| CMD-scan_bin | `scan_bin` start-Hz stop-Hz [points] [outmask] | W B | Binary with an explicit mask. No payload with omitted mask. Validation errors are text. | Both | `main.c:3171,1666` |
| CMD-data | `data` [array=0] | W | Text real/imaginary pairs, one per active sweep point. Arrays 0/1 are S11/S21 and 2–6 are calibration planes. | Both | `main.c:3173,863` |
| CMD-frequencies | `frequencies` (no arguments) | — | Text, one active frequency in Hz per line. | Both | `main.c:3174,2602` |
| CMD-freq | `freq` Hz | W B U L | Silent on success. Pauses sweep and sets the generator. Usage on argument count error. | Both | `main.c:3175,745` |
| CMD-sweep | `sweep` [start-Hz [stop-Hz] [points]] or mode value | W B U L | Text start/stop/points query. Modes start, stop, center, span, cw, step and var. Silent setters. | Both | `main.c:3176,1823` |
| CMD-power | `power` [level] | L | Text current setting and usage on query. Silent setter for 0–3 drive indices or 255 automatic. | Both | `main.c:3177,766` |
| CMD-offset | `offset` [Hz] | W U L | Text current IF and usage on query. Silent signed frequency-offset setter. | Both | `main.c:3179,735` |
| CMD-bandwidth | `bandwidth` [count] or Hz extra-token | L | Always text count and effective Hz. The two-argument path uses the first token as Hz. | Both | `main.c:3181,1443` |
| CMD-time | `time` [field value] or b BCD-date BCD-time | U A | Text date/time and usage on query. Sets y, m, d, h, min, sec (0–99), ppm calibration, or packed BCD registers. | Both | `main.c:3183,777` |
| CMD-sd_list | `sd_list` [glob=*.*] | W B X | Text filename and size rows, or mount/usage error. | Both | `main.c:3186,3065` |
| CMD-sd_read | `sd_read` filename | W B X | Binary length (u32 LE), then file bytes. Text for missing card/file or usage. The read loop can stop at an error after the size was sent. | Both | `main.c:3187,3083` |
| CMD-sd_delete | `sd_delete` filename | W B X | Text delete result or mount/usage error. | Both | `main.c:3188,3112` |
| CMD-dac | `dac` [value] | L | Optional setter masks to 12 bits and is silent. Text current value and usage otherwise. | Neither (disabled) | `main.c:3191,814` |
| CMD-saveconfig | `saveconfig` (no arguments) | L | Text Config saved or Save failed. | Both | `main.c:3193,835` |
| CMD-clearconfig | `clearconfig` 1234 | L | Text result or key/usage error. On success erases configuration and all properties slots. Manual reset follows. | Both | `main.c:3194,843` |
| CMD-dump | `dump` [selection] | W B | Text 192 signed audio samples, 12 per row. Selection 1 uses one interleaved lane and other explicit values the other. | Both | `main.c:3196,1386` |
| CMD-port | `port` 0 or 1 | L | Optional codec input selector. Silent success or usage text. | Neither (disabled) | `main.c:3199,2726` |
| CMD-stat | `stat` (no arguments) | W | Optional text, mean and RMS per sampled codec channel pair. | Neither (disabled) | `main.c:3202,2750` |
| CMD-gain | `gain` left [right] | W | Optional codec gain setter. Silent in the compiled body. its argument guard is unreachable and the right value is read only at argc=3. | Neither (disabled) | `main.c:3205,1411` |
| CMD-sample | `sample` gamma, ampl or ref | — | Optional sample processor selector. Silent success or usage text. | Neither (disabled) | `main.c:3208,953` |
| CMD-test | `test` (no arguments) | — | Optional stub with no payload. Experimental bodies are compiled out. | Neither (disabled) | `main.c:3211,2667` |
| CMD-touchcal | `touchcal` (no arguments) | W B | Text instructions and four calibration values after interactive two-corner calibration. | Both | `main.c:3213,2583` |
| CMD-touchtest | `touchtest` (no arguments) | W B | Silent interactive touch drawing test. | Both | `main.c:3214,2595` |
| CMD-pause | `pause` (no arguments) | B U A L | Silent. Stops continuous sweep. | Both | `main.c:3215,619` |
| CMD-resume | `resume` (no arguments) | W B U A L | Silent. Restores the UI sweep grid and resumes acquisition. | Both | `main.c:3216,626` |
| CMD-msg | `msg` delay-ms [text] [header] | W B L | Silent message box, or usage text. Zero delay waits for input. | Both | `main.c:3218,3129` |
| CMD-cal | `cal` [load, open, short, thru, isoln, done, on, off or reset] | W | Text flags on query and usage on invalid operation. Silent actions. | Both | `main.c:3220,2262` |
| CMD-save | `save` slot | L | Silent flash save success or text error/usage. Limits follow target slots. | Both | `main.c:3221,2315` |
| CMD-recall | `recall` slot | W B U L | Silent flash recall success or text Err, default load / usage. Limits follow target slots. | Both | `main.c:3222,2327` |
| CMD-trace | `trace` [n [operation [value]]] or all off | L | Text enabled traces or queried trace. Setters are silent and accept off, type [channel=0 or 1], Smith format, scale or refpos. | Both | `main.c:3223,2427` |
| CMD-marker | `marker` [n [on, off or sample-index]] or on/off | L | Text id/index/Hz on query (a numbered query enables and selects). Silent setters. IDs 1–8. | Both | `main.c:3224,2535` |
| CMD-edelay | `edelay` [ps] or channel [ps] | L | Text picoseconds on query. channel is s11 or s21. Silent setter, bare value selects S11. | Both | `main.c:3225,2506` |
| CMD-s21offset | `s21offset` [dB] | L | Text dB on query or silent setter. | Both | `main.c:3226,2526` |
| CMD-capture | `capture` [any argument] | W B X | Binary RGB565 pixels in row order, or palette/PackBits stream with any argument. | Both | `main.c:3227,914` |
| CMD-measure | `measure` mode | W B U L | Silent mode change or usage text. none, lc, lcshunt, lcseries, xtal, filter, cable, resonance. | Both | `main.c:3229,707` |
| CMD-refresh | `refresh` on or off | W B U | Silent control command. Enables asynchronous binary display-region updates or disables them. | Both | `main.c:3232,3025` |
| CMD-touch | `touch` x y | W B U A | Silent. Injects remote touch press. | Both | `main.c:3233,3036` |
| CMD-release | `release` [x y] | W B U A | Silent. Injects remote release, default coordinates -1,-1. | Both | `main.c:3234,3042` |
| CMD-vbat | `vbat` (no arguments) | L | Text battery voltage, millivolts. | Both | `main.c:3236,2819` |
| CMD-tcxo | `tcxo` [Hz] | L | Text current oscillator setting and usage on query. Silent setter. | Both | `main.c:3237,1674` |
| CMD-reset | `reset` [dfu] | W B L | Text before normal reset or entry to the ROM DFU path. | Both | `main.c:3238,637` |
| CMD-smooth | `smooth` [0–8] | W B U L | Text current smoothing factor and usage on query. Silent setter. | Both | `main.c:3240,661` |
| CMD-config | `config` mode 0-or-1 | W B L | Silent setter or usage. Modes auto, avg, connection, mode, grid, dot, bk, flip, separator, tif. | Both | `main.c:3243,672` |
| CMD-usart_cfg | `usart_cfg` [baud] | W B U L | Text Serial: n baud on query. Silent setter, minimum 300. | Both | `main.c:3247,2986` |
| CMD-usart | `usart` quoted-string [timeout-ms=200] | W B U L | Raw USART response bytes on USB, including binary if returned by the peer. Silent in serial-console mode. | Both | `main.c:3248,2998` |
| CMD-vbat_offset | `vbat_offset` [mV] | L | Text numeric calibration offset on query. Silent setter. | Both | `main.c:3252,2827` |
| CMD-transform | `transform` one or more modes | L | Silent setter or usage text. on/off, impulse/step/bandpass, minimum/normal/maximum. | Both | `main.c:3255,2635` |
| CMD-threshold | `threshold` [Hz] | L | Text current value and usage on query. Silent clamp and setter. | Both | `main.c:3257,824` |
| CMD-help | `help` (no arguments) | — | Text command list for the compiled target. | Both | `main.c:3258,3290` |
| CMD-info | `info` (no arguments) | — | Text firmware and board information, including dimensions and build time. | Both | `main.c:3260,2881` |
| CMD-version | `version` (no arguments) | — | Text Git-derived firmware version. | Both | `main.c:3262,2812` |
| CMD-color | `color` [id RGB24] | L | Text palette/usage on query. Silent setter. | Both | `main.c:3264,2892` |
| CMD-i2c | `i2c` page register data | W | Optional codec register write. Silent success or usage text. | Neither (disabled) | `main.c:3267,2916` |
| CMD-si | `si` reg data | W | Optional synthesizer register write. Silent success or usage text. | Neither (disabled) | `main.c:3270,2848` |
| CMD-lcd | `lcd` register [data ...] | W | Optional LCD raw-register transfer. Text return value for nonempty input. | Neither (disabled) | `main.c:3273,2942` |
| CMD-threads | `threads` (no arguments) | — | Optional text thread registry and stack fields. build requires enabled ChibiOS registry. | Neither (disabled) | `main.c:3276,2957` |
| CMD-t | `t` index value | W | Optional synthesizer timing setter. silent. | Neither (disabled) | `main.c:3279,2838` |
| CMD-i | `i` SCLDEL SDADEL SCLH SCLL | W | Optional I2C timing setter. silent. | Neither (disabled) | `main.c:3282,2870` |
| CMD-b | `b` band-index field value | W | Optional band-table setter. silent success or cmd error. Fields mode, freq, div, mul, omul, pow, opow, l, r, lr, adj. | Neither (disabled) | `main.c:3285,2929` |

The table contains 47 linked commands on each target and 13 conditional entries absent from both. `gamma` appears in a disabled source block and has no dispatch entry (`main.c:934–948`).

`scan` mask bits 0–2 select frequency/u32 Hz, S11, and S21. Bits 3–5 disable calibration, electrical delay, and S21 offset. Bit 7 selects binary. A binary payload starts with u16 LE mask and count, followed by the selected fields for each point. S11/S21 each use an LE f32 real/imaginary pair. Enhanced S21 acquires S11 internally without adding it to host output. An explicit frequency-only mask changes the frozen grid without acquiring channels. See `main.c:1576–1669`.

`capture` emits raw u16 pixels without a size header, 320 × 240 on H or 480 × 320 on H4. Compressed capture emits the little-endian 0x4d42 signature, u16 width and height, u8 depth and compression, u16 palette byte count and its RGB565 values, then u16 length and PackBits data for each row. Async refresh emits a region header and pixels/control updates, followed by `ch> ` and CRLF. See `main.c:884–932,3013–3034`, `nanovna.h:403–411` and `lcd.c:669–673,716–720`.

## Front panel and acquisition

| ID | Feature | H / H4 | Source |
|---|---|---|---|
| UI-NAV | Normal plot, modal menu, keypad, back and return to sweep. Top menu Display, Marker, Stimulus, Calibrate, Recall, Measure, SD Card, Config and Pause/Resume Sweep. | Both | `ui.c:180–188,2882–2918,3070–3127,3724–3807,4043–4078` |
| UI-LEVER | Left/right and push, debounce/repeat and normal-mode jog for marker, frequencies and electrical delay. Flip display swaps lever direction. | Both | `ui.c:44–54,248–343,3910–4017` |
| UI-TOUCH | Four-wire resistive panel and ADC watchdog. Tap menus, drag markers, two-corner calibration and interactive touch test. | Both, target calibration defaults differ | `ui.c:345–512,577–647,3105–3127,3808–3841,4018–4042`, `nanovna.h:1169–1186` |
| UI-REMOTE | Inject press/release and send LCD bulk/fill region changes over USB. Display header carries six opcode/CRLF bytes and four i16 LE coordinates/dimensions. Fill sends one pixel and bulk sends the rectangle. | Both | `main.c:3013–3051`, `nanovna.h:400–411`, `lcd.c:662–724` |
| UI-KEYPAD | Numeric and text input, units, signed entry where enabled, backspace and filename entry. | Both | `ui.c:3115–3250,3504–3560,3692–3793` |
| UI-TRACE | Four selectable traces, per-trace S11/S21 assignment, one stored trace, trace-specific reference and scale, autoscale and grid values/dot mode. | Both | `nanovna.h:1018–1028`, `ui.c:2403–2418,2481–2494,2547–2562` |
| UI-S11FMT | Logmag, phase, delay, Smith, SWR, resistance, reactance, impedance magnitude/phase, polar, linear, real/imaginary, Q, conductance, susceptance, admittance magnitude, series C/L and parallel R/X/C/L. | Both | `ui.c:2444–2479`, `plot.c:767–819` |
| UI-S21FMT | Logmag, phase, delay, Smith, polar, linear, real/imaginary, series and shunt R/X/impedance magnitude, Q. | Both | `ui.c:2420–2442`, `plot.c:246–325` |
| UI-MARKERS | Eight markers, select/disable, active and previous marker, delta, min/max, directional search and tracking. Marker-to-start/stop/center/span/e-delay operations. | Both | `nanovna.h:1030–1037`, `ui.c:2594–2629,2741–2749` |
| UI-SMITH | S11 marker display linear/log, RI, RX, RLC, GB, GLC, parallel RX and parallel RLC. S21 marker display linear/log, RI, and shunt or series RX/RLC. | Both | `ui.c:2631–2653`, `main.c:2475–2490` |
| UI-STIMULUS | Start/stop, center/span, CW, frequency/jog step, keyboard point count and presets. Normal UI minimum 21. Console scan permits one-point use. | H presets 51/101. H4 presets 51/101/201/301/401 | `ui.c:2564–2592`, `nanovna.h:143–172,280–297`, `main.c:1584–1604` |
| UI-BW | IF bandwidth presets with nominal labels 4,000/2,000/1,000/333/100/30 Hz, plus sweep averaging and smoothing. The block count setting is 0–511, and a label can round the selected ratio (4,000 / 132 is approximately 30 Hz). | Both | `ui.c:2506–2545`, `main.c:1430–1461`, `nanovna.h:469–508` |
| UI-TIME | Transform on/off, low-pass impulse/step, bandpass, three window widths, velocity factor and time/distance display. | Both. FFT length H 256, H4 512 | `ui.c:2496–2504`, `main.c:2612–2663`, `nanovna.h:334–359`, `main.c:409–583` |
| UI-CAL | Open/short/load/isolation/thru with collection order and check marks. Done directs to Save, and Done in RAM returns without a flash write. Range recall, reset, apply, enhanced response and calibration power selection. | Both | `ui.c:753–825,2324–2334,2380–2401`, `main.c:2072–2258` |
| UI-SLOTS | Save and recall numbered flash slots showing state/range, plus CAL to/from SD. | H 0–4. H4 0–6 | `ui.c:829–846,899–931,2336–2378`, `hardware.h:178,191` |
| UI-MEASURE | Measurement menu and annotation overlay. Off clears the active module. | Both | `ui.c:2656–2739,2888–2890`, `plot.c:1106–1180` |
| MEAS-LC | LC matching for the active reflection value. | Both | `ui.c:2658–2662`, `measure.c:384–436` |
| MEAS-CABLE | S11 cable length and velocity-factor controls. | Both | `ui.c:2666–2673`, `measure.c:668–738` |
| MEAS-RESONANCE | S11 resonance search. | Both | `ui.c:2676–2680`, `measure.c:744–797` |
| MEAS-SHUNT | S21 shunt LC. | Both | `ui.c:2684–2691`, `measure.c:473–504` |
| MEAS-SERIES | S21 series LC. | Both | `ui.c:2684–2691`, `measure.c:505–541` |
| MEAS-XTAL | S21 series crystal, configurable load resistance. | Both | `ui.c:2684–2691`, `measure.c:542–596` |
| MEAS-FILTER | S21 filter markers/bandwidth. | Both | `ui.c:2693–2697`, `measure.c:616–662` |
| UI-CONFIG | Touch cal/test, save config, version, USB/serial toggle and baud, date/time, expert settings. | Both | `ui.c:2758–2778,2835–2880` |
| UI-EXPERT | Harmonic threshold, TCXO, VBAT offset, variable IF, remembered state, flip, band mode, decimal separator, USB UID, dump firmware, load scripts, clear config, DFU. | Both | `ui.c:2780–2820,2844–2862` |
| UI-BRIGHT | Percent brightness control with DAC-backed H4 screen adjustment. | H4 only, `__LCD_BRIGHTNESS__` | `nanovna.h:42–49`, `ui.c:2873–2875`, `hardware.c:59–65` |
| UI-RENORM | Port-Z menu and calibration standard load R. | Neither (disabled `__VNA_Z_RENORMALIZATION__`) | `nanovna.h:92–94`, `ui.c:2397–2399,2558–2560` |
| ACQ-SWEEP | Synthesizer tune, channel-select, settle, DMA sample accumulation, optional calibration/interpolation/delay/offset and publication of acquisition grid/channels. | Both | `main.c:1255–1383,1483–1574,2080–2258`, `si5351.c:542–636`, `dsp.c:134–251` |
| ACQ-RANGE | Default ZEETK tables, nominal input range 600 Hz–2 GHz and provisional harmonic threshold clamp 260,000,000–300,000,110 Hz. | Both | `nanovna.h:26–28,176–200`, `ui.c:3422–3426`, `main.c:823–833` |
| ACQ-DSP | Scheduled codec I2S acquisition with 48 frames per processing block. In the audio IRQ, H computes scalar `int32_t` block sums with signed division by 16 and adds them to `float` accumulators. H4 uses Cortex-M4 `__smlal*` instructions with `int64_t` accumulators. | Both. 192 kHz processing setting, H4 reports 384 kHz in the info string for host compatibility | `nanovna.h:125–173`, `main.c:166–170,1165–1249,3678–3696`, `dsp.c:135–208` |

## SD and shared workspace

| ID | Feature | H / H4 | Source |
|---|---|---|---|
| SD-S1P-SAVE | Touchstone `# Hz S RI R 50` with S11 complex pairs per row and dot decimals. Save checks channel availability and frequency-domain provenance before opening the destination. | Both | `ui.c:1476–1537,2203–2226`, `main.c:1547–1574` |
| SD-S2P-SAVE | Same header, S11/S21 pairs followed by four zeros for the unmeasured terms. Requires both channels on the same grid. | Both | `ui.c:1486–1537,2203–2226`, `main.c:1547–1574` |
| SD-S1P-LOAD | Headerless Hz or case-insensitive Hz/kHz/MHz/GHz with compatible S/RI/50-ohm declaration. Two passes validate integer Hz, range, point count and reconstructed linear grid. Installs S11 and freezes the loaded sweep. | Both, max 101/401 points | `ui.c:1539–1765` |
| SD-S2P-LOAD | Same grid and units rules, installs S11 and S21 and skips subsequent columns. | Both, max 101/401 points | `ui.c:1589–1648,1709–1765` |
| SD-BMP-SAVE | Full framebuffer, native LCD dimensions, 16-bit RGB565 BMP with V4 header and bottom-up rows. | Both, dimensions differ | `ui.c:1767–1795` |
| SD-BMP-LOAD | Reads the target dimensions/bit depth and displays the rows in the screenshot viewer. | Both, dimensions differ | `ui.c:1797–1810`, `vna_modules/vna_browser.c:140–197` |
| SD-TIFF | Same screenshot menu path with TIFF selected. RGB 24-bit PackBits, native dimensions, save and viewer load. | Both, dimensions differ | `ui.c:1817–1958,2239–2287,2317–2319` |
| SD-CAL-SAVE | Raw properties image with refreshed magic and checksum. | Both, layout size differs | `ui.c:1961–1967`, `nanovna.h:1059–1088` |
| SD-CAL-LOAD | Requires matching target size, magic and valid counts. Recomputes checksum, checks media consistency across both passes, sanitizes loaded properties and warns when a legacy checksum is stale. | Both | `ui.c:1969–2070`, `vna_modules/vna_browser.c:103–137,169–197` |
| SD-BROWSER | Extension filter, pages, item selection, lever/touch navigation and successive screenshots. | Both | `vna_modules/vna_browser.c:49–99,140–198,208–358`, `ui.c:2143–2153,2299–2305` |
| SD-NAMES | RTC filename or manual keypad, extension added by format, recreate same-name destination. | Both. FAT naming policy differs | `ui.c:2157–2202,2241–2264`, `lcd.c:1435–1438` |
| SD-SCRIPTS | Browser `.cmd` files are the script workflow in both default builds. The `config.ini` loader is reachable only from the alternate menu compiled with the browser disabled. There is no boot caller. The loader handles CR/LF/CRLF, uses a reserved workspace slice and executes `CMD_RUN_IN_LOAD` commands quietly. | Both | `nanovna.h:99–108`, `main.c:3509–3568`, `ui.c:881–886,2085–2115,2152,2810–2816` |
| SD-FW-DUMP | Device menu saves raw internal flash as a BIN. | Both, total flash differs | `ui.c:2073–2079,2150,2807–2809`, `hardware.h:171–205` |
| SD-RECOVERY | Short read/write checks, transient save status, close and detach before workspace reuse on failure, coherent recovery after a partial import. | Both | `ui.c:1493–1507,1709–1765,1996–2067,2168–2236`, `vna_modules/vna_browser.c:103–201`, `nanovna.h:1362–1373` |
| SD-FAT | Writable FAT, one logical volume, CP866, 512-byte sectors, wildcard search and RTC timestamps. Root paths. No mkfs or FatFs reentrancy/file locking. | Both | `FatFs/ff.h:27–33`, `FatFs/ffconf_072.h:11–33,87,156–169,196–197,240,266–279`, `FatFs/ffconf_303.h:11–33,87,156–169,196–197,240,266–279` |
| SD-EXFAT | Writable exFAT with static LFN workspace and `FF_MAX_LFN=22` UTF-16 code units. | H4 only. H uses 8.3 and lacks exFAT. | `FatFs/ffconf_072.h:11,116–129,234`, `FatFs/ffconf_303.h:11,116–129,234` |
| SD-SPI | SD SPI init, card detection by protocol, single/multi-sector I/O and disk ioctl on the LCD SPI bus, separate chip select. | Both | `lcd.c:1150–1193,1441–1688`, `NANOVNA_STM32_F072/board.h:69–77`, `NANOVNA_STM32_F303/board.h:71–79` |
| SD-ARENA | Align and share the display/FFT/SD arena with FatFs volume/file at its high end. Guard overlapping console, UI, disk and redraw operations. | Both | `nanovna.h:1220–1225,1294–1295,1356–1360`, `main.c:251–331,3473–3505`, `ui.c:2170–2236` |

## Persistent formats

All offsets and sizes below are decimal bytes from DWARF in the two pinned ELFs using `arm-none-eabi-readelf --debug-dump=info`. The build commands are in [BASELINE.md](BASELINE.md). Compare the `DW_AT_data_member_location` plus nested array bounds and type byte sizes with the C declarations. Target records use little-endian native C integer/float representation. Unnamed padding is part of the raw image and checksum where it lies before the checksum word.

| ID | Feature | H / H4 | Source |
|---|---|---|---|
| P-CONFIG | `config_t`, magic `0x434f4e56`, checksum at offset 112. One 2,048 B page at the top of flash. | 116 B on both, page at `0x0801f800` / `0x0803f800` | `nanovna.h:1039–1057,1377`, `hardware.h:171–205`, `data_storage.c:60–82` |
| P-PROPS | `properties_t`, magic `0x434f4e54`. Includes traces/markers, acquisition and calibration grids, complex terms and checksum. | 4,252 B / 16,252 B | `nanovna.h:1059–1088,1378`, `data_storage.c:84–147` |
| P-SLOTS | First five slot bases, numbered 0–4. End of each slot includes its reserved unused tail. | H `0x08018000, 0x08019800, 0x0801b000, 0x0801c800, 0x0801e000` with 6,144 B stride. H4 `0x08023800, 0x08027800, 0x0802b800, 0x0802f800, 0x08033800` with 16,384 B stride. | `hardware.h:171–205`, `data_storage.c:34–36,84–124` |
| P-SLOTS-EXT | Slots 5 and 6. | H4 only, `0x08037800` and `0x0803b800` | `hardware.h:171–196`, `data_storage.c:34–36` |
| P-CHECKSUM | Start at zero, rotate accumulated u32 left by one, then add each aligned u32 word modulo 2³². Length rounds up to whole words. For these records, checksum excludes its last four bytes and covers all earlier bytes. Flash readback additionally checks byte equality. | Both | `data_storage.c:38–58,60–77,94–122` |
| P-RTC | Five backup u32 words. Word 0 packs points:9, bandwidth:9, slot:4, lever:3, brightness:7 in low-to-high order. Words 1–4 are start, stop, jog step and VNA mode. Restore requires enabled remembered state and a valid configuration. | Both | `main.c:1074–1134`, `hardware.h:131–151` |
| P-CAL | CAL file uses exactly the target `properties_t` bytes, including nested members and padding. | Both, target sizes differ | `ui.c:1961–1967,1996–2067` |


### config_t (116 / 116 bytes)

| Member | H offset / size | H4 offset / size | Source |
|---|---:|---:|---|
| `magic` | 0 / 4 | 0 / 4 | `nanovna.h:1040` |
| `_harmonic_freq_threshold` | 4 / 4 | 4 / 4 | `nanovna.h:1041` |
| `_IF_freq` | 8 / 4 | 8 / 4 | `nanovna.h:1042` |
| `_touch_cal` | 12 / 8 | 12 / 8 | `nanovna.h:1043` |
| `_vna_mode` | 20 / 2 | 20 / 2 | `nanovna.h:1044` |
| `_dac_value` | 22 / 2 | 22 / 2 | `nanovna.h:1045` |
| `_vbat_offset` | 24 / 2 | 24 / 2 | `nanovna.h:1046` |
| `_bandwidth` | 26 / 2 | 26 / 2 | `nanovna.h:1047` |
| `_lever_mode` | 28 / 1 | 28 / 1 | `nanovna.h:1048` |
| `_brightness` | 29 / 1 | 29 / 1 | `nanovna.h:1049` |
| `_lcd_palette` | 30 / 64 | 30 / 64 | `nanovna.h:1050` |
| `_serial_speed` | 96 / 4 | 96 / 4 | `nanovna.h:1051` |
| `_xtal_freq` | 100 / 4 | 100 / 4 | `nanovna.h:1052` |
| `_measure_r` | 104 / 4 | 104 / 4 | `nanovna.h:1053` |
| `_band_mode` | 108 / 1 | 108 / 1 | `nanovna.h:1054` |
| `_reserved` | 109 / 3 | 109 / 3 | `nanovna.h:1055` |
| `checksum` | 112 / 4 | 112 / 4 | `nanovna.h:1056` |

### properties_t (4252 / 16252 bytes)

| Member | H offset / size | H4 offset / size | Source |
|---|---:|---:|---|
| `magic` | 0 / 4 | 0 / 4 | `nanovna.h:1060` |
| `_frequency0` | 4 / 4 | 4 / 4 | `nanovna.h:1061` |
| `_frequency1` | 8 / 4 | 8 / 4 | `nanovna.h:1062` |
| `_cal_frequency0` | 12 / 4 | 12 / 4 | `nanovna.h:1063` |
| `_cal_frequency1` | 16 / 4 | 16 / 4 | `nanovna.h:1064` |
| `_var_freq` | 20 / 4 | 20 / 4 | `nanovna.h:1065` |
| `_mode` | 24 / 2 | 24 / 2 | `nanovna.h:1066` |
| `_sweep_points` | 26 / 2 | 26 / 2 | `nanovna.h:1067` |
| `_current_trace` | 28 / 1 | 28 / 1 | `nanovna.h:1068` |
| `_active_marker` | 29 / 1 | 29 / 1 | `nanovna.h:1069` |
| `_previous_marker` | 30 / 1 | 30 / 1 | `nanovna.h:1070` |
| `_power` | 31 / 1 | 31 / 1 | `nanovna.h:1071` |
| `_cal_power` | 32 / 1 | 32 / 1 | `nanovna.h:1072` |
| `_measure` | 33 / 1 | 33 / 1 | `nanovna.h:1073` |
| `_cal_sweep_points` | 34 / 2 | 34 / 2 | `nanovna.h:1074` |
| `_cal_status` | 36 / 2 | 36 / 2 | `nanovna.h:1075` |
| `_trace` | 40 / 48 | 40 / 48 | `nanovna.h:1076` |
| `_markers` | 88 / 64 | 88 / 64 | `nanovna.h:1077` |
| `_reserved` | 152 / 1 | 152 / 1 | `nanovna.h:1078` |
| `_velocity_factor` | 153 / 1 | 153 / 1 | `nanovna.h:1079` |
| `_electrical_delay` | 156 / 8 | 156 / 8 | `nanovna.h:1080` |
| `_var_delay` | 164 / 4 | 164 / 4 | `nanovna.h:1081` |
| `_s21_offset` | 168 / 4 | 168 / 4 | `nanovna.h:1082` |
| `_portz` | 172 / 4 | 172 / 4 | `nanovna.h:1083` |
| `_cal_load_r` | 176 / 4 | 176 / 4 | `nanovna.h:1084` |
| `_reserved1` | 180 / 28 | 180 / 28 | `nanovna.h:1085` |
| `_cal_data` | 208 / 4040 | 208 / 16040 | `nanovna.h:1086` |
| `checksum` | 4248 / 4 | 16248 / 4 | `nanovna.h:1087` |

### trace_t (12 / 12 bytes)

| Member | H offset / size | H4 offset / size | Source |
|---|---:|---:|---|
| `enabled` | 0 / 1 | 0 / 1 | `nanovna.h:1022` |
| `type` | 1 / 1 | 1 / 1 | `nanovna.h:1023` |
| `channel` | 2 / 1 | 2 / 1 | `nanovna.h:1024` |
| `smith_format` | 3 / 1 | 3 / 1 | `nanovna.h:1025` |
| `scale` | 4 / 4 | 4 / 4 | `nanovna.h:1026` |
| `refpos` | 8 / 4 | 8 / 4 | `nanovna.h:1027` |

### marker_t (8 / 8 bytes)

| Member | H offset / size | H4 offset / size | Source |
|---|---:|---:|---|
| `enabled` | 0 / 1 | 0 / 1 | `nanovna.h:1033` |
| `reserved` | 1 / 1 | 1 / 1 | `nanovna.h:1034` |
| `index` | 2 / 2 | 2 / 2 | `nanovna.h:1035` |
| `frequency` | 4 / 4 | 4 / 4 | `nanovna.h:1036` |

The layout has two bytes of padding at config offsets 94–95, and at properties offsets 38–39 and 154–155. The trace and marker layouts have no padding.

## USB, clocks and board hardware

| ID | Feature | H / H4 | Source |
|---|---|---|---|
| BRD-MCU | MCU and memory | STM32F072xB Cortex-M0, Thumb-1 and software float, 128 KiB flash and 16 KiB SRAM / STM32F303xC Cortex-M4F, hard float, 256 KiB flash, 40 KiB main SRAM and 8 KiB CCM | `Makefile:81–84,140–146,208–213,253–257`, `NANOVNA_STM32_F072/STM32F072xB.ld:20–37`, `NANOVNA_STM32_F303/STM32F303xC.ld:20–37`, `hardware.h:171–196` |
| BRD-CLOCK | CPU and peripheral clocks | HSI / 2 × 12 = 48 MHz, AHB/APB /1, USB from HSI48 / 8 MHz HSE × 9 = 72 MHz, AHB/APB2 /1, APB1 /2, USB PLL /1.5 = 48 MHz. Both clock I2C1 from SYSCLK. | `NANOVNA_STM32_F072/mcuconf.h:39–63`, `NANOVNA_STM32_F303/mcuconf.h:39–67`, `NANOVNA_STM32_F303/board.h:31–35` |
| BRD-GPIO | Control, debug and power-related pin declarations | Both PA1/2/3 lever/push, PA8 MCO, PA13/14 SWD, PC13 LED and PC14/15 LSE. H4 additionally declares PA4 VBUS and the H4 PA5 DAC2 drives brightness. H declares PA0 as unused. | `NANOVNA_STM32_F072/board.h:50–87`, `NANOVNA_STM32_F303/board.h:51–88`, `ui.c:44–53,1424–1428` |
| BRD-SPI | Shared SPI1 for LCD and SD | Both PB3 SCK, PB4 MISO, PB5 MOSI, PB6 LCD CS, PB7 LCD CD, PA15 LCD reset, PB11 SD CS, PB2/PB10 auxiliary SD pins. DMA1 RX channel 2/TX channel 3. | `NANOVNA_STM32_F072/board.h:64–81`, `NANOVNA_STM32_F303/board.h:66–83`, `lcd.c:35–56,166–195,1168–1169` |
| BRD-I2C | I2C1 for Si5351 and TLV320AIC3204 | Both PB8/PB9, nominal 900 kHz configuration. GPIO alternate function H AF1 / H4 AF4. | `nanovna.h:205`, `hardware.h:50–82`, `NANOVNA_STM32_F072/board.h:74–75,337–338`, `NANOVNA_STM32_F303/board.h:76–77,338–339`, `main.c:3646,3651,3687` |
| BRD-I2S | I2S2 slave receive from codec | Both PB12 word clock, PB13 bit clock, PB15 codec data into I2S2, circular DMA1 channel 4 with half/full callbacks. H uses the grouped DMA IRQ, H4 channel-specific. | `NANOVNA_STM32_F072/board.h:78–80`, `NANOVNA_STM32_F072/i2s.c:23–65`, `NANOVNA_STM32_F303/board.h:80–83`, `NANOVNA_STM32_F303/i2s.c:23–65`, `hardware.h:273–283`, `main.c:1193–1219,3673–3681` |
| BRD-TOUCH | Resistive ADC pins and threshold | Both PA6 XP / PA7 YP and PB0 XN / PB1 YN. H ADC channels 6/7, H4 ADC2 channels 3/4. Default tuples H (530,795,3460,3350) / H4 (380,665,3600,3450). | `NANOVNA_STM32_F072/board.h:55–68`, `NANOVNA_STM32_F303/board.h:57–69`, `NANOVNA_STM32_F303/adc_v3.c:103–105,153–160`, `hardware.h:30–36`, `nanovna.h:1169–1186,1476` |
| BRD-LCD-H | H display controller selection, orientation and DMA | H only. 320 × 240 and automatic read-ID selection of ILI9341 default or ST7789 variant. | `nanovna.h:29–46`, `lcd.c:434–509,554–568` |
| BRD-LCD-H4 | H4 display controller and rotation | H4 only. 480 × 320, ST7796S, DAC-backed brightness. | `nanovna.h:29–49`, `lcd.c:511–568`, `ui.c:1424–1457` |
| BRD-CONSOLE | Console pins and startup | Both PA9 USART1 TX, PA10 RX, PA11 USB DM, PA12 DP. CDC uses USB active state with disconnect/reconnect on init. Serial console uses configured USART baud. | `NANOVNA_STM32_F072/board.h:58–61`, `NANOVNA_STM32_F303/board.h:60–63`, `main.c:3301–3414` |
| BRD-USB-ID | USB device and strings | Both 0483:5740, bcdUSB 0x0110, bcdDevice 0x0200, CDC device class 0x02 and 64-byte EP0. Manufacturer nanovna.com, English 0x0409, product NanoVNA-H / NanoVNA-H4. Serial is the three ChibiOS version digits or a 12-character mixed MCU UID in stable static storage when enabled. | `usbcfg.c:27–57,150–259` |
| BRD-USB-CDC | USB configuration and endpoints | Both one self-powered 67-byte configuration (500 mA field), CDC ACM interface 0 and data interface 1. Descriptors advertise 64-byte bulk 0x01/0x81 and 8-byte interrupt 0x82 at interval 255. EP2 driver reserves 16 bytes. Includes CDC requests and configuration/suspend/SOF callbacks. | `usbcfg.c:59–141,273–356` |
| BRD-DFU | Menu and shell entry to STM32 system DFU | Both `reset dfu` and Config → Expert → DFU. H writes reset magic and branches early after reset, and also checks held push at early boot. H4 sets MSP from ROM vector and branches directly. `make flash` addresses the ROM DFU ID 0483:df11. | `main.c:637–650`, `ui.c:731–743,2752–2755`, `NANOVNA_STM32_F072/board.c:65–110`, `NANOVNA_STM32_F303/board.c:65–73`, `Makefile:308–312` |
| BRD-RTC | RTC, calibration and output | Both LSE (32,768 Hz) when ready, LSI fallback, BCD date/time, ppm calibration and 512 Hz output toggle. Feeds backup words, timestamps and filenames. | `Makefile:258–260`, `NANOVNA_STM32_F072/rtc_v2.c:107–178`, `NANOVNA_STM32_F303/rtc_v2.c:107–178`, `ui.c:2821–2841`, `lcd.c:1435–1438` |
| BRD-VBAT | Measure, cache, correct and display battery voltage | Both internal VBAT/VREFINT, cached on five-second interval, raw below 100 returns -1, configured offset otherwise. H shares the ADC with touch and restores watchdog. H4 reads battery on ADC1 and touch on ADC2. | `hardware.h:38–45`, `NANOVNA_STM32_F072/adc_v1.c:88–123`, `NANOVNA_STM32_F303/adc_v3.c:103–104,162–208`, `plot.c:1736–1791` |
| BRD-SWITCHES | Common enabled application options | Both display DMA, DFU, RTC/backup, SD, USB UID, serial console, grid values, remote desktop, capture compression, flip, text shadow, math tables/custom math, smoothing, decimal separator, SD script/TIFF/firmware/browser, all measurement modules and variable IF. | `nanovna.h:40–120,125–173,207–212`, `main.c:66–110` |
| BRD-M4DSP | M4 `__smlal*` DSP instructions with `int64_t` accumulators | H4 only. H adds scalar `int32_t` block sums to `float` accumulators in the audio IRQ. | `Makefile:253–257`, `nanovna.h:86–89`, `dsp.c:135–208`, `main.c:1193–1219` |
| BRD-DISABLED | Optional DAC console, Z renormalization, fast line/render switches, cached FFT window, sweep frequency table and dedicated shell thread | Neither default build enables them. | `nanovna.h:48–49,72–94`, `Makefile:262`, `main.c:36–37` |
