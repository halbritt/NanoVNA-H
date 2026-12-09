# C firmware resource baseline

Source revision `cb6427c9c20002ebe26efd55808e50daee837bce`, Git version string `1.2.50-37-gcb6427c`. Builds used GNU Arm Embedded 8-2018-q4-major, GCC 8.2.1 20181213 (revision 267074), and bundled `ChibiOS.7z` (SHA-256 `11eb00d15bc69f29e3f17f1053dc4bb5801ab031656f3e614a07e3d2d0dc21cb`). Both builds used the Makefile defaults with link GC, no LTO, and `-Os` on designated objects. H4 uses the hard-float ABI. See `README.md:21–39` and `Makefile:12–91,246–263,295–305`.

## C changes after the baseline

The campaign keeps build inputs, tests, image hashes, section sizes and compiled-order citations at `cb6427c`. The lead will set a new baseline after the current candidates land and the C changes stabilize. Port the affected behavior and move the oracles, images and size tables together at that pin.

| C commit | Change to carry forward | Affected tasks |
|---|---|---|
| `03571dd` | An idle UI poll can queue a workspace command. Beginning physical input cancels a queued workspace command, and a pending break command skips the next sweep or idle wait. Protected workspace and remote-modal claims still cancel pending work. | T02 dispatch oracle, T06 loop order, T07 console admission, T08c UI input ownership |
| `f091a82` | Bound the DMA wait used during SD import recovery. Keep incomplete sweep samples out of shell output, export, plots and marker operations. Retry recovery when a DMA callback returns. | T02 recovery oracle, T06 sweep and publication state, T07 shell availability, T08b plot, T08c UI, T09b files |
| `95247c4` | A successful file import can publish a valid frozen trace while codec recovery remains pending. Physical acquisition and calibration wait for a complete DMA accumulation. | T02 recovery oracle, T05b calibration, T06 sweep and recovery, T07 shell replies, T08c calibration UI, T09b files |
| `6790ef3` | Map shell `span` and `cw` to their named stimulus modes and test the resulting grid. | T02 command oracle, T06 stimulus state, T07 shell dispatch |
| `8933d67` | Validate the entire save/recall slot token, enforce the board's slot count and return defined usage text on rejection. | T02 slot oracle, T05b slot access, T07 shell arguments |
| `d710a40` | Correct the F072 FFT nibble permutation and exercise it with nontrivial input. | T02 numerical oracle, T04 FFT, T08b time-domain plot |
| `7d784e0` | Exercise save and recall at the slot boundaries for both board layouts. | T02 slot oracle, T05b slot coverage, T07 shell coverage |
| `7f646b9` | On an SD read failure, legacy mode fills the advertised remainder with zeros and follows it with a status line. Optional `checked` mode sends length-prefixed blocks and a binary success or failure terminator. Check close and short writes. | T02 wire oracle, T07 framing, T09a file reads and close |
| `c373b72` | Use a shared STM32 I2C driver with a 20 ms transaction bound. Propagate RF programming failure, withhold incomplete acquisitions and recover the RF devices. | T01 retained bus boundary, T02 fault oracle, T05b calibration, T06 RF recovery, T07 failure replies, T09b export, T10 RF drivers |
| `d2bb172` | Compile F072 shell handlers with `-Os` while preserving the sweep and DSP optimization settings. | T03 flash attribution, T07 console size |
| `caf53b4` | Require complete, finite RI decimal tokens, including present S12/S22 fields, before installing Touchstone samples. | T02 malformed-file oracle, T09b Touchstone parsing |
| `0a0134a` | Preserve a paused display capture during RF recovery and replay generator power. Keep RF controller timing around reset. Ignore spurious master-mode bus faults within the existing transaction deadline. | T01 I2C recovery, T02 RF fault oracle, T06 paused generator, T07 `freq` and `power`, T10 RF timing |
| `5e425ac` | Paused RF recovery can export an existing frequency-domain capture with all requested channels. Exports requiring acquisition stay gated. `power` and `port` request a sweep break in builds that expose them. | T02 dispatch and export oracles, T06 RF recovery, T07 command flags, T09b export |

## Images and linked sections

| Target | Artifact | Bytes | SHA-256 |
|---|---|---:|---|
| H / F072 | `H.bin` | 96,404 | `87858bc2ef8eb3e6d0f6618e4d4baaa6a2cf094024c75bd107204ce4a09c52ca` |
| H / F072 | `H.hex` | 271,227 | `636fccf4bfd35bb94a869c2386b471a9e78f806b5c563e6e8d38e4f3dcc88c97` |
| H / F072 | `H.elf` | 1,104,824 | `044cc0f28da3b961865f145210fb31c6d190fc7342dc3f7afe7ac058717a66f1` |
| H4 / F303 | `H4.bin` | 93,924 | `27f04d97de38d83ed37bd26868fda08506741401e0ba5407b1a5f63777c3d1af` |
| H4 / F303 | `H4.hex` | 264,252 | `37040d965773bc0fce0d55f3af622a89949f3b52f48ce335925031d24ad70083` |
| H4 / F303 | `H4.elf` | 1,129,364 | `2dd849dab300dd10a89c8b60bb4a69db3dd60ab0f6bcd20de332daec4e901d00` |

| Bytes | H | H4 |
|---|---:|---:|
| `vectors` | 192 | 416 |
| `.text` | 77,064 | 74,280 |
| `.rodata` | 18,968 | 19,056 |
| `.ARM.exidx` | 8 | 8 |
| `.data` (flash initializer and RAM copy) | 172 | 164 |
| `.bss` | 15,136 | 38,392 |
| Berkeley `size` text / data / bss | 96,040 / 364 / 16,208 | 93,344 / 580 / 40,792 |
| Program flash ceiling | 98,304 | 145,408 |
| Program flash headroom | 1,900 | 51,484 |

Sources are `objdump -h`, GNU `size` and both map files. Berkeley `size` groups vectors with data and includes the stack and unused heap reservation in its bss total. The BIN includes the initialized `.data` load image. The ceilings extend from `0x08000000` to the first persistent byte at `0x08018000` (H) and `0x08023800` (H4), from `hardware.h:171–205` and the linker scripts' `MEMORY` blocks at lines 20–37. H4's `flash7` and empty `.calsave` appear at `0x0801c800` in the link map. The application computes storage addresses from `hardware.h` (`data_storage.c:33–36,60–76,148–154`).

## Flash by linked input

Counts are bytes after section GC, including per-input constant data and loadable initializers. The LCD and SD disk driver share `lcd.o`. Included UI and measurement sources inherit their containing translation unit (`ui.o` or `plot.o`). Button icons are counted with fonts and excluded from `ui.o`. The linker includes `-lm`, with zero retained `libm.a` input.

| Map owner | H | H4 |
|---|---:|---:|
| Startup, vectors and board init | 800 | 976 |
| ChibiOS kernel, CPU port and OSAL | 1,429 | 1,617 |
| HAL and MCU peripheral support except USB | 2,332 | 2,280 |
| USB (CDC, generic and low-level USB, application descriptors) | 3,926 | 3,680 |
| ChibiOS streams and formatter | 1,880 | 1,842 |
| FatFs (`ff.o`, `ffunicode.o`) | 5,918 | 11,260 |
| Font objects and UI button icons | 2,929 | 2,299 |
| `libgcc.a` | 5,828 | 2,368 |
| `libm.a` | 0 | 0 |
| `libg_nano.a` (newlib) | 104 | 88 |
| `main.o` | 18,110 | 17,038 |
| `common.o` | 857 | 795 |
| `si5351.o` | 2,102 | 1,970 |
| `tlv320aic3204.o` | 188 | 196 |
| `dsp.o` | 576 | 488 |
| `plot.o` | 18,453 | 17,093 |
| `ui.o` (excluding button icons) | 22,437 | 22,402 |
| `lcd.o` | 3,509 | 2,889 |
| `data_storage.o` | 654 | 644 |
| `hardware.o` | 2,158 | 2,202 |
| `vna_math.o` | 1,984 | 1,576 |
| Linker fill and alignment | 230 | 221 |
| **Total** | **96,404** | **93,924** |

R15b verified that the linker map lists seven merged strings that emit no additional bytes on each target. The corrected attribution counts each byte once and retains linker fill separately. For the T13a size projection, R15b measured 17,963 B of H constant data in the C implementation being replaced.

## Static RAM map

Addresses are VMAs from the ELF and map. Thread working areas contain the thread control block and architecture context as well as the stack. Symbol rows within `.data` or `.bss` are subsets of those totals.

| Region or symbol | H address / bytes | H4 address / bytes |
|---|---|---|
| Main exception stack `.mstack` | `0x20000000` / 256 | `0x20000000` / 256 |
| Main process stack `.pstack` | `0x20000100` / 640 | `0x20000100` / 640 |
| `.data` | `0x20000380` / 172 | `0x20000380` / 164 |
| `config` | `0x20000388` / 116 | `0x20000388` / 116 |
| Alignment before `.bss` | `0x2000042c` / 4 | `0x20000424` / 4 |
| `.bss` | `0x20000430` / 15,136 | `0x20000428` / 38,392 |
| `ch_idle_thread_wa` | `0x20000430` / 176 | `0x20000428` / 312 |
| `current_props` (including calibration) | `0x20000820` / 4,252 | `0x2000094c` / 16,252 |
| `measured` (S11/S21 complex arrays) | `0x200018cc` / 1,616 | `0x200048d8` / 6,416 |
| `rx_buffer` (audio DMA) | `0x20001f24` / 384 | `0x200061f0` / 384 |
| `waThread1` (sweep/UI, 1,024-byte stack argument) | `0x20002118` / 1,184 | `0x200063e0` / 1,320 |
| `sincos_tbl` | `0x200025e0` / 192 | `0x20006940` / 192 |
| `trace_index` (plot cells) | `0x20002720` / 2,020 | `0x20006a84` / 8,020 |
| `spi_buffer` (shared display/SD/FFT workspace) | `0x20002f48` / 4,096 | `0x20008a18` / 4,096 |
| USB serial driver `SDU1` | `0x2000068c` / 320 | `0x200007b8` / 320 |
| H4 FatFs `DirBuf` / `LfnBuf` | absent | `0x20000704` / 128 and `0x2000078a` / 46 |
| Main SRAM occupied up to `__ram0_free__` | 16,208 of 16,384 | 39,456 of 40,960 |
| Unallocated main SRAM (`.heap` reservation) | `0x20003f50` / 176 | `0x20009a20` / 1,504 |
| Unallocated CCM SRAM | absent | `0x10000000` / 8,192 |

The optional shell working area has a 442-byte stack argument in source. The baseline disables `VNA_SHELL_THREAD` and both maps lack `waThread2`. The console runs from main. The build disables the ChibiOS core and heap allocators. These figures measure reservation and linker headroom. Stack high-water usage and physical USB, RF and SD behavior were outside this run. See `Makefile:86–94`, `main.c:334,3570–3597,3694–3731`, `chconf.h:281–293`, and the maps.

## Reproduce

Run from the repository with a fresh cache directory. The explicit `VERSION` retains the pinned Git version in the exported source. The firmware includes compiler date and time (`main.c:170`). Pinning `SOURCE_DATE_EPOCH` to the baseline commit time (1796754994) yielded byte-identical BIN and HEX files across two independent source and output directories for both targets. The ELF includes debug paths and its hash describes this build location.

```bash
set -euo pipefail
root="$HOME/.cache/build/nanovna-rust-port/t03-cb6427c"
baseline=cb6427c9c20002ebe26efd55808e50daee837bce
version=$(git describe --tags "$baseline")
export SOURCE_DATE_EPOCH=$(git show -s --format=%ct "$baseline")
export PATH="$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin:$PATH"
mkdir -p "$root/src" "$root/f072" "$root/f303" "$root/host-tmp"
git archive "$baseline" | tar -xf - -C "$root/src"
cd "$root/src"
uvx py7zr@1.1.4 x ChibiOS.7z "$root"
sha256sum ChibiOS.7z
arm-none-eabi-gcc --version
make -j4 TARGET=F072 VERSION="$version" CHIBIOS="$root/ChibiOS" BUILDDIR="$root/f072" >"$root/f072/build.log" 2>&1
make -j4 TARGET=F303 VERSION="$version" CHIBIOS="$root/ChibiOS" BUILDDIR="$root/f303" >"$root/f303/build.log" 2>&1
TMPDIR="$root/host-tmp" bash tests/host/run.sh | tee "$root/host-test.log"
for image in "$root"/{f072/H,f303/H4}; do
  wc -c "$image".{bin,hex,elf}
  sha256sum "$image".{bin,hex,elf}
  arm-none-eabi-size "$image.elf"
  arm-none-eabi-objdump -h "$image.elf"
  arm-none-eabi-nm -S --size-sort "$image.elf"
  arm-none-eabi-nm -n "$image.elf"
done
```

`tests/host/run.sh` exited 0 with GCC 15.2.0, nonrecovering UBSan and the runner's F072 register stubs. All 11 suites passed, with zero failures or skips. The F303 image was cross-built. The host runner uses the F072 stub include path for every suite (`tests/host/run.sh:4–30`).

To reproduce the linked-input breakdown, save the following as `map-flash.py` and run `python3 map-flash.py "$root/f072/H.map" "$root/f303/H4.map"`. It counts mapped input contributions across the five loadable outputs, including RAM initialization. Merged inputs contribute only bytes before the next input or fill. Explicit fill and remaining gaps count as alignment.

```python
from collections import Counter
from pathlib import Path
import re
import sys

outputs = {"vectors", ".text", ".rodata", ".ARM.exidx", ".data"}
layout = {"board", "crt0_v6m", "crt0_v7m", "crt1", "vectors"}
hal = {"nvic", "stm32_dma"}
usb = {"hal_serial_usb", "hal_usb", "hal_usb_lld", "usbcfg"}
fatfs = {"ff", "ffunicode"}
streams = {"chprintf", "memstreams", "nullstreams"}
apps = {"main", "common", "si5351", "tlv320aic3204", "dsp", "plot", "ui",
        "lcd", "data_storage", "hardware", "vna_math"}

def group(section, owner):
    if owner is None:
        return "Linker fill/alignment"
    archive = re.search(r"/(lib[^/]+)\.a\(", owner)
    if archive:
        return archive[1]
    obj = Path(owner).stem
    if obj in layout:
        return "Startup, vectors, board"
    if obj in usb:
        return "USB"
    if obj.startswith("hal") or obj in hal:
        return "HAL"
    if obj in fatfs:
        return "FatFs"
    if obj in streams:
        return "ChibiOS streams"
    if obj.startswith("ch") or obj == "osal":
        return "Kernel, port, OSAL"
    if obj.startswith(("Font", "numfont")) or section == ".rodata.button_icons":
        return "Fonts and button icons"
    assert obj in apps, (section, owner)
    return obj

for filename in sys.argv[1:]:
    counts = Counter()
    total = 0
    output = ""
    pending = ""
    inputs = []
    for line in Path(filename).read_text().splitlines():
        if line.startswith("Linker script and memory map"):
            output = "start"
        elif not output:
            continue
        elif line and not line[0].isspace():
            cols = line.split()
            output = cols[0]
            if output in outputs:
                total += int(cols[2], 16)
        elif output in outputs:
            if match := re.fullmatch(r" (\.\S+)\s*", line):
                pending = match[1]
            elif match := re.fullmatch(
                r"\s*(?:(\.[^ ]+|\*fill\*)\s+)?(0x[0-9a-f]+)\s+"
                r"(0x[0-9a-f]+)(?:\s+(\S+))?\s*", line
            ):
                section, address, size, owner = match.groups()
                if owner or section == "*fill*":
                    inputs.append((output, int(address, 16), int(size, 16),
                                   group(section or pending, owner)))
                pending = ""
    for index, (section, address, size, owner) in enumerate(inputs):
        if index + 1 < len(inputs):
            next_section, next_address, _, _ = inputs[index + 1]
            if next_section == section:
                # A merged input can be listed with bytes already attributed
                # to another input or fill at the same output location.
                size = min(size, max(0, next_address - address))
        counts[owner] += size
    counts["Linker fill/alignment"] += total - counts.total()
    print(filename, *sorted(counts.items()), ("Total", total), sep="\n")
```
