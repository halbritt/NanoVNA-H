# Hardware Qualification and Bench Handoff (`T16`)

**Status:** Executable offline preflight ready; **physical H4 bench flashing remains BLOCKED** (`hw-h4-absent`, `hw-rust-write-auth`, `INDEX.md:15,46`).
**Production firmware split (settled by owner, `INDEX.md:14,21-23,44-48`):**
- **`NanoVNA-H4` (`STM32F303xC`):** Production Rust target (`nanovna-h4`, `--features instrument`).
- **`NanoVNA-H` (`STM32F072xB`):** Production firmware remains standalone C (`cb6427c9c20002ebe26efd55808e50daee837bce`, `1.2.50-37-gcb6427c`). Full-panel Rust overflows F072's `98,304 B` flash window (`127,016+ B`, `INDEX.md:35,46`), and exploratory offline F072 studies (`m9h352`, `ept0cw`, `8r6w99`) and `E8`/`A24` layout experiments have no shipping or hardware-write authorization. The USB-controlled **headless F072 instrument** runs Rust firmware and pairs with the `nanovna-serial` host client. Archon unit 400 has the 49,084 B antenna analyzer build at `242ec594`. See §8.4 for sweep, calibration and recovery results.

**Integration base (`origin/master`):** `cb87dfd929068d304ae42dad351fc8780a1fff6f` (leaving `rust/` tree `18701b081cf1a9fa095ff025b5064a3d4a0ccedb` unchanged from `347543a7` / `1c3d1635`, adding `tests/host-sim/` F303 host-simulator updates and `INDEX.md` refreshes).
**Pinned H4 firmware source revision:** `347543a711b7613e6eb7b1f5906113f22685f2bb` (tree `c685dab8`, merge parent `a0486d8c`, receipt `8f292cea`; historical `1c3d1635eef3c5bd3c09976ae2a2cdef8ed4a613` `INDEX.md` pin, `INDEX.md:12,23,483`).
**Pinned C comparison baseline (`rust/checks/c-baseline.pin`):** `cb6427c9c20002ebe26efd55808e50daee837bce` (tree `a22dc043f817659232be8f45e5cfb0eef63835b8`, bundled `ChibiOS.7z` listing SHA-256 `40f382dabcd4b966300c004c6a7ce53b9ddfb858292e7f6031a65ad4862f923a`); H4 I²Cv2 oracle reference [tests/reference-c-h4-4837afc](../../tests/reference-c-h4-4837afc/c-4837afc.pin) uses later C `4837afc9748ef1850fb997988d2f70001d916ee9` ([MATRIX.md](MATRIX.md#reproduce-the-linked-checks)).

> **Hard rule:** Never use H/F072 backup binaries (`H.bin`, `original-full.bin`, `storage-area.bin`), H addresses (`0x08018000..0x08020000`), H flash sizes (`128 KiB`), or bench serial `400` calibration files as NanoVNA-H4 inputs. Historical F072 serial `400` records are preserved separately in Section 7 for C bench archival only.

---

## 1. Landed H4 artifacts, build configuration, and layout limits

### 1.1 Landed H4 release ELF and flashable binary (`347543a7` / `1c3d1635`, unchanged `rust/` on `cb87dfd9`, receipt `8f292cea`)
Do **not** flash the plain default `nanovna-h4` build (`cargo build -p nanovna-h4` without `--features instrument`, `23,632 B` flash / `6,000 B` static SRAM, ELF `f4e91108...`): that links only the retained boot skeleton (`rust/boards/retained.rs:105-120`). Production firmware requires `--features instrument` (`rust/boards/nanovna-h4/Cargo.toml:16`):

| Artifact | Purpose | Bytes | SHA-256 |
|---|---|---:|---|
| Release ELF (`nanovna-h4`, `--features instrument`) | Host/emulation, `bound.py`, and `h4_i2c.py` (`INDEX.md:12,23,483`) | `381,024` | `2954aca0b191044f70f4c8b3b698dfabc7ae6c94a40f0126fba56d4e89888934` |
| `.text` raw section (`arm-none-eabi-objcopy -O binary --only-section=.text`) | Code identity across timestamps (`rust/checks/size/stack/h4.toml:7-8`) | `110,160` | `a96bcc3a7e44789285007463c2435e7c23691a77586838dd2fc59932638d2d4e` |
| **Flashable raw `.bin`** (`arm-none-eabi-objcopy -O binary`) | **Image to flash at `0x08000000` via `dfu-util -a 0`** | **`127,448`** | **`934b1bab4ad4e75d323044f3c29f207b7019f65d37de251fafd5f990fafaae98`** |
| DWARF companion (`CARGO_PROFILE_RELEASE_DEBUG=2`, same commit) | Static `bound.py --dwarf` only; do **not** flash (`127,452 B` `.bin` `adbbb8af...`, `.text` `075fa1d0...`, `INDEX.md:12,29,483`) | `—` | Approved `4251c2500882c2b8da2e1ced270189a1f87f6a1501e22247e671f2db0a32a239` (local rebuild embeds worktree path; record Cargo-output digest in `nanovna-h4-dwarf.sha256` before copying & hash-check consumed path) |
| C baseline H4 rollback image (`cb6427c`, `BASELINE.md:32`) | C rollback reference (`93,924 B` app, preserves `0x08023800..`) | `93,924` | `27f04d97de38d83ed37bd26868fda08506741401e0ba5407b1a5f63777c3d1af` |

### 1.2 Reproducible build configuration and offline rebuild
- **Rust toolchain (`rust/rust-toolchain.toml`):** `1.99.1`, `profile = "minimal"`, target `thumbv7em-none-eabihf`.
- **Linker & runtime (`rust/.cargo/config.toml:5-7`, `rust/backend/retained-lld`, `rust/boards/build.rs:229-250`):** `rust-lld` invoked through `rust/backend/retained-lld` stripping `libcompiler_builtins-*.rlib` and linking GNU Arm Embedded `8-2018-q4-major` (`GCC 8.2.1`, hard-float `-mcpu=cortex-m4 -mfpu=fpv4-sp-d16 -mfloat-abi=hard`) `libgcc.a` + `libc_nano.a` alongside retained ChibiOS/C objects from `c-baseline`.
- **Workspace release profile (`rust/Cargo.toml:21-25`):** `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`.
- **Version metadata (`rust/crates/vna-app/src/version_spec.rs:4-36`):** Leaving `VERSION` unset builds `"1.2.50-h1"`. Any non-empty `VERSION` override is validated as printable ASCII `0x20..=0x7e`. Setting `SOURCE_DATE_EPOCH=1796863056` with `VERSION` unset fixes the embedded `Build Time` string (`Dec 10 2026 - 00:37:36` in `.rodata`) and reproduces `2954aca0...` / `934b1bab...` bit-for-bit on SSD3. Omitting `SOURCE_DATE_EPOCH` embeds the current build UTC timestamp (`Build Time` in `.rodata`), changing `.rodata` bytes (`4` bytes against a later same-date rebuild and `13` bytes against `epoch=0`, `Jan  1 1970 - 00:00:00`) and the whole ELF/`.bin` digest while keeping raw `.text` (`a96bcc3a...`) and `.bin` length (`127,448 B`) identical.

Run from a clean isolated checkout under `cb87dfd9` (or historical `347543a7` / `1c3d1635` with identical `rust/` tree `18701b08...`) using a dedicated SSD3 target root so `rust/run size` (which builds plain `nanovna-h4` `f4e91108...` into `$CARGO_TARGET_DIR/thumbv7em-none-eabihf/release/nanovna-h4`) never overwrites the preserved release ELF or DWARF companion:
```bash
set -euo pipefail
export PREFLIGHT_ROOT="$HOME/.cache/build/nanovna-rust-port/h4-bench-preflight"
export ARM_GCC_BIN="$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin"
export CARGO_BUILD_JOBS=3
unset VERSION || true
export SOURCE_DATE_EPOCH=1796863056
mkdir -p "$PREFLIGHT_ROOT/release-build" "$PREFLIGHT_ROOT/dwarf-build" "$PREFLIGHT_ROOT/images"

(
  cd rust
  systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- \
    cargo build --locked --release --target thumbv7em-none-eabihf -p nanovna-h4 --features instrument \
      --target-dir "$PREFLIGHT_ROOT/release-build"
  CARGO_PROFILE_RELEASE_DEBUG=2 \
  systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- \
    cargo build --locked --release --target thumbv7em-none-eabihf -p nanovna-h4 --features instrument \
      --target-dir "$PREFLIGHT_ROOT/dwarf-build"
)

release_build_elf="$PREFLIGHT_ROOT/release-build/thumbv7em-none-eabihf/release/nanovna-h4"
dwarf_build_elf="$PREFLIGHT_ROOT/dwarf-build/thumbv7em-none-eabihf/release/nanovna-h4"
# Capture complete-ELF digest straight from clean pinned Cargo output BEFORE copying
# (or substitute trusted approved 4251c2500882c2b8da2e1ced270189a1f87f6a1501e22247e671f2db0a32a239).
expected_dwarf_sha=$(sha256sum "$dwarf_build_elf" | awk '{print $1}')

release_elf="$PREFLIGHT_ROOT/images/nanovna-h4-release.elf"
release_bin="$PREFLIGHT_ROOT/images/nanovna-h4.bin"
release_text="$PREFLIGHT_ROOT/images/nanovna-h4.text.bin"
dwarf_elf="$PREFLIGHT_ROOT/images/nanovna-h4-dwarf.elf"
dwarf_bin="$PREFLIGHT_ROOT/images/nanovna-h4-dwarf.bin"
dwarf_text="$PREFLIGHT_ROOT/images/nanovna-h4-dwarf.text.bin"
cp -f "$release_build_elf" "$release_elf"
cp -f "$dwarf_build_elf" "$dwarf_elf"
[[ "$expected_dwarf_sha" =~ ^[0-9a-f]{64}$ ]]
printf '%s  %s\n' "$expected_dwarf_sha" "$dwarf_elf" | sha256sum --strict -c -
"$ARM_GCC_BIN/arm-none-eabi-objcopy" -O binary "$release_elf" "$release_bin"
"$ARM_GCC_BIN/arm-none-eabi-objcopy" -O binary --only-section=.text "$release_elf" "$release_text"
"$ARM_GCC_BIN/arm-none-eabi-objcopy" -O binary "$dwarf_elf" "$dwarf_bin"
"$ARM_GCC_BIN/arm-none-eabi-objcopy" -O binary --only-section=.text "$dwarf_elf" "$dwarf_text"

printf '%s  %s\n' \
  '2954aca0b191044f70f4c8b3b698dfabc7ae6c94a40f0126fba56d4e89888934' "$release_elf" \
  '934b1bab4ad4e75d323044f3c29f207b7019f65d37de251fafd5f990fafaae98' "$release_bin" \
  'a96bcc3a7e44789285007463c2435e7c23691a77586838dd2fc59932638d2d4e' "$release_text" \
  "$expected_dwarf_sha" "$dwarf_elf" \
  'adbbb8af6cd7d8af09c4ce9db3773c359a3964e91b16cc0a9864031ff7781848' "$dwarf_bin" \
  '075fa1d020a49a4ba41dc4621b76b8b380735b4da1ce7c2fee4905797e7cc868' "$dwarf_text" | sha256sum --strict -c -
"$ARM_GCC_BIN/arm-none-eabi-readelf" -S "$dwarf_elf" | grep -c '\.debug_info' >/dev/null
{
  echo "commit=$(git rev-parse HEAD)"
  echo "rust_tree=$(git rev-parse 'HEAD:rust')"
  echo "source_date_epoch=$SOURCE_DATE_EPOCH"
  echo "profile_flags=CARGO_PROFILE_RELEASE_DEBUG=2"
  echo "expected_dwarf_sha=$expected_dwarf_sha"
  sha256sum "$dwarf_elf" "$dwarf_bin" "$dwarf_text"
} > "$PREFLIGHT_ROOT/images/nanovna-h4-dwarf.provenance"
printf '%s\n' "$expected_dwarf_sha" > "$PREFLIGHT_ROOT/images/nanovna-h4-dwarf.sha256"
./rust/checks/size-report "$release_elf" "$ARM_GCC_BIN"
```
(Without `-O binary`, `arm-none-eabi-objcopy --only-section=.text` emits a `239,764 B` ELF container instead of raw `110,160 B` `.text`; for DWARF companions, `h4.toml:9-15` documents the earlier identical-structure `16010a31...` build, `INDEX.md:12,29,483` approves the landed `347543a7` `4251c250...` companion whose `.bin` `adbbb8af...` and `.text` `075fa1d0...` match clean-checkout `CARGO_PROFILE_RELEASE_DEBUG=2` output while embedded DWARF paths determine the full-ELF digest, so `nanovna-h4-dwarf.sha256` stores ONLY the trusted full-ELF digest captured straight from Cargo output before copy so `--dwarf "$dwarf_elf"` checks verify the exact consumed file path regardless of `$PREFLIGHT_ROOT` relocation.)

### 1.3 H4 layout limits (`NANOVNA_STM32_F303/STM32F303xC.ld`, `hardware.h:179-213`, `build.rs:109-193`)
- **Application flash (`flash0`):** `0x08000000..0x080237FF` (`145,408 B` = `142 KiB`, `2,048 B` pages). `build.rs:126-129` replaces C's `0x0801C800` linker alias with `0x08023800`; `invariants.ld:2-3` fails the link if `LOADADDR(.data) + SIZEOF(.data) > 0x08023800`. Landed `nanovna-h4.bin` occupies `127,448 B` (`17,960 B` free).
- **Saved data (`flash7`, `114 KiB`):** `0x08023800..0x0803FFFF` (`vna_hal::board::H4`, `board.rs:109-114`; `vna_core::storage::H4`, `storage/mod.rs:73-83`):
  - **Slots `0..6` (`SAVEAREA_MAX = 7`, `16,384 B` stride):** `0x08023800`, `0x08027800`, `0x0802B800`, `0x0802F800`, `0x08033800` (`P-SLOTS`), `0x08037800`, `0x0803B800` (`P-SLOTS-EXT`). Each stores `16,252 B` `properties_t` (`magic = 0x434f4e54`, `checksum` at `+16248`, `INVENTORY.md:153-159,184-216`).
  - **Config page (`2,048 B`):** `0x0803F800..0x0803FFFF` (`116 B` `config_t`, `magic = 0x434f4e56`, `checksum` at `+112`).
- **SRAM (`40 KiB` main `ram0` + `8 KiB` CCM `ram4`):** `build.rs:121` caps `ram0` at `0x9ffc` (`40,956 B`), leaving `0x20009FFC..0x20009FFF` (`BOOT_FROM_SYTEM_MEMORY_MAGIC_ADDRESS`, `NANOVNA_STM32_F303/board.h:42`) outside linked RAM (`invariants.ld:4`). Static data and alignment occupy `37,176 B`; the `PSP` reserves another `2,304 B` (`0x900`) and the `MSP` `640 B` (`0x280`), bringing total `ram0` use to `40,120 B` and leaving `836 B` below the DFU word (`size-report`). `audio_dma` (`384 B`), `spi_buffer` (`4,096 B`), and SPI DMA sinks remain in DMA-capable `ram0` (`invariants.ld:5-11`), not `ram4` CCM (`0x10000000..0x10001FFF`).

### 1.4 Offline preflight checks runnable today (software/emulation only)
Run all offline gates from repo root using `$PREFLIGHT_ROOT/gates` as `CARGO_TARGET_DIR` (keeping `$release_elf` and `$dwarf_elf` untouched under `$PREFLIGHT_ROOT/images`) under `systemd-run` 6 GiB before any future physical H4 test, with `BOOT_PYTHON` pointing to Python + Unicorn `2.1.4`:
```bash
set -euo pipefail
export PREFLIGHT_ROOT="${PREFLIGHT_ROOT:-$HOME/.cache/build/nanovna-rust-port/h4-bench-preflight}"
export CARGO_TARGET_DIR="$PREFLIGHT_ROOT/gates"
export ARM_GCC_BIN="$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin"
export BOOT_PYTHON="$HOME/.cache/nanovna-rust-feasibility/link-probe/venv/bin/python"
export CARGO_BUILD_JOBS=3
release_elf="$PREFLIGHT_ROOT/images/nanovna-h4-release.elf"
dwarf_elf="$PREFLIGHT_ROOT/images/nanovna-h4-dwarf.elf"
run6g() { systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- "$@"; }

expected_dwarf_sha=$(tr -d '[:space:]' < "$PREFLIGHT_ROOT/images/nanovna-h4-dwarf.sha256")
[[ "$expected_dwarf_sha" =~ ^[0-9a-f]{64}$ ]]
mkdir -p "$CARGO_TARGET_DIR"
printf '%s  %s\n' \
  '2954aca0b191044f70f4c8b3b698dfabc7ae6c94a40f0126fba56d4e89888934' "$release_elf" \
  "$expected_dwarf_sha" "$dwarf_elf" | sha256sum --strict -c -

run6g ./rust/checks/c-source-guard --rev HEAD
run6g ./rust/checks/matrix --self-test
run6g ./rust/checks/matrix
run6g ./rust/run test
run6g ./rust/run size
run6g ./rust/run boot
run6g ./rust/run transport
run6g ./rust/run boundary
run6g ./rust/run negative
run6g ./rust/run instrument

# Re-verify the exact consumed release_elf and dwarf_elf paths immediately before bound.py & h4_i2c.py
printf '%s  %s\n' \
  '2954aca0b191044f70f4c8b3b698dfabc7ae6c94a40f0126fba56d4e89888934' "$release_elf" \
  "$expected_dwarf_sha" "$dwarf_elf" | sha256sum --strict -c -
run6g "$BOOT_PYTHON" -B rust/checks/size/stack/bound.py "$release_elf" \
  --assume rust/checks/size/stack/h4.toml --dwarf "$dwarf_elf"

oracle_dir="tests/reference-c-h4-4837afc"
i2c_cand="$PREFLIGHT_ROOT/gates/h4-i2c-candidate.json"
run6g "$BOOT_PYTHON" -B rust/checks/h4_i2c.py "$release_elf" --candidate "$i2c_cand"
run6g python3 -B "$oracle_dir/py/verify.py" \
  --fixture "$oracle_dir/fixtures/h4-4837afc-i2c-v2.json" --candidate "$i2c_cand"
```
**Verified offline baseline results (modeled/host evidence, not physical H4 hardware):**
- `c-source-guard --rev HEAD`: `321` files, `0` faults, `0` pending; `47` faulty / `14` clean negative controls.
- `matrix --self-test`: `86` faulty samples rejected across `37` error codes; `matrix`: `ok (133 features, 16 components, 1192 cells, 562 references)`.
- `rust/run test`: `287` host tests passed, `0` failed, `3` pre-existing `#[ignore]`d (`t08b_frames::dump_frames`, `t08b_frames::dump_values`, `t09b_files::read_only_device_backups_match_the_c_loader`, `MATRIX.md:25`).
- `rust/run size|boot|transport|boundary|negative`: plain `nanovna-h4` (`f4e91108...`, `23,632 B` flash / `6,000 B` static SRAM); boot/transport/boundary probes pass (`h4` ROM DFU quiescence, audio+SPI DMA error isolation, flash store `[(4, 4660)]`); `negative` confirms `nanovna-h4` rejects `145,408 B` overflow.
- `rust/run instrument`: **23 linked Unicorn scenarios** passed (linking `$CARGO_TARGET_DIR/instrument-check/thumbv7em-none-eabihf/release/nanovna-h4`, also `2954aca0...` when built with `SOURCE_DATE_EPOCH=1796863056`: `version`, `capture`, `queue-full`, `sd-list`, `script-busy`, `save-wait`, `script-display`, `script-display-uart` on H+H4; H4-only `dma-recovery`, `scan`, `rf-recovery`, `rf-power-auto`, `rf-power-stale`, `h4_exfat.py`, `h4_touch.py`; observed peak PSP `1,736/1,744 B` on `script-display-uart`, `h4_exfat.py` `1,696/1,744 B`).
- `bound.py`: passes on complete hash-verified release `2954aca0` + complete hash-verified DWARF companion (`4251c250...` or provenance-pinned clean rebuild sharing `.bin` `adbbb8af...` / `.text` `075fa1d0...`): `PSP 2,172/2,304 B` (`1,960 + 212 B` IRQ allowance, `132 B` spare), `MSP 464/640 B` (`176 B` spare), `181/181` register calls resolved. Using `sha256sum --strict -c -` and 64-hex validation, older companion ELFs (`27ad26a4...`), stripped ELFs, wrong valid-hex digests, and single-character malformed digests (failing closed rather than warning and exiting 0) all reject before `bound.py` across same-directory, copied-`$PREFLIGHT_ROOT`, and pre-manifest swap controls (stripped ELFs additionally fail `bound.py` directly with exit `2`: `no vtable in its DWARF`).
- `h4_i2c.py` + strict `4837afc` judge (`tests/reference-c-h4-4837afc/py/verify.py`): preserved release `2954aca0` exports `vna_i2c_transfer` at `0x080191c8` and passes all **20 strict H4 I²C traces** plus PE-reset retry checks. (Plain `f4e91108...` built by `rust/run size` lacks `vna_i2c_transfer`; do not pass the overwritten plain ELF to `h4_i2c.py` or `bound.py`.)

---

## 2. H4 prerequisites, identification, backup, recovery, and DFU

### 2.1 Authorization prerequisites (`hw-rust-write-auth`, `hw-h4-absent`)
Before flashing any `NanoVNA-H4`, obtain explicit written owner approval naming:
1. **Target unit & PCB revision:** physical `NanoVNA-H4` (`STM32F303xC`) board label/unit identifier, actual PCB revision, and inspected hardware unbrick entry (`BOOT0` pads / SWD header) — must **not** be F072 serial `400`.
2. **Exact candidate:** landed revision (`1c3d1635` / `347543a7`), `nanovna-h4.bin` (`127,448 B <= 145,408 B`), SHA-256 `934b1bab4ad4e75d323044f3c29f207b7019f65d37de251fafd5f990fafaae98`.
3. **Storage & backup preservation:** **two independent** full `262,144 B` internal flash DFU reads matching byte-for-byte (`cmp`) with a verified self-contained `sha256sum --strict -c` manifest outside `~/.cache` (capturing all flash slots `0..6` and `config`; per-slot `.cal` SD exports are performed when the `RTC->BKP0R..4R` snapshot precondition below permits `recall`, or deferred otherwise).

### 2.2 Bind one H4 unit across CDC runtime and ROM DFU (while stock C runs)
Both C and Rust H4 firmware share `0483:5740`, USB product `"NanoVNA-H4"`, and default ChibiOS USB serial `"400"` (`usbcfg.c:185-189`), while STM32 ROM DFU exposes generic `0483:df11` and `alt=0`. Runtime VID/PID, serial `"400"`, `0483:df11`, or `alt=0` alone **cannot** identify which physical board or MCU is attached! Bind the whole procedure to one physical device before touching flash:
1. **Capture OS port topology, create `$backup_dir`, & record non-mutating CDC `info` identity (`usbcfg.c:27-57,150-189`, `COMPAT.md:28-29`):**
   - Initialize the backup archive path first:
     ```bash
     serial="h4-<serial>"
     backup_dir="$HOME/nanovna-backups/$serial"
     mkdir -p "$backup_dir"
     ```
   - Attach only the target `NanoVNA-H4` (or keep a single dedicated port), record the physical USB port path (`dfu_port` / sysfs path via `readlink -f /sys/class/tty/ttyACM*/device/..` and `lsusb -t`), confirm `lsusb -d 0483:5740` shows `"NanoVNA-H4"` / `"nanovna.com"`, and record whether `USB DEVICE UID` is ON (12-char UID) or OFF (`"400"`).
   - Open CDC (`\r` line ending) and verify `info` reports `Board: NanoVNA-H 4`, `p:401, IF:12k, ADC:384k, Lcd:480x320` (`STM32F303xC`, `480x320` ST7796S panel, `UI-BRIGHT` in `CONFIG`, slots `0..6`).
2. **Precondition: capture `RTC->BKP0R..4R` via SWD BEFORE any recall, redraw, boot, or flash write:**
   - **Critical ordering (`cb6427c main.c:777-809,1093-1128`):** DFU internal flash reads do **not** save or restore `RTC->BKP0R..BKP4R` (`0x40002850..0x40002860`) or `RTC->TR`/`RTC->DR`. Not only does `recall k` trigger `draw_all()` to overwrite all five words at `0x40002850..0x40002860`, **stock C boot tail (`update_frequencies -> draw_all`) without `recall` and linked Rust startup with zero console commands also overwrite all five words!** Therefore:
     1. Before any `recall`, menu draw/redraw command, new boot, or flash download, record only non-mutating initial console replies (`version`, `info`, `sweep`, `cal`, `bandwidth`, `power`, `tcxo`, `threshold`, `time` [`RTC->TR`/`RTC->DR`]).
     2. **With SWD (`PA13`/`PA14`):** capture the 20-byte bank at `0x40002850..0x40002860` into `"$backup_dir/rtc-bkp.bin"` **now—before ANY `recall k`, `CONFIG` change, `SD CARD` save, reboot, or DFU flash write**.
     3. **Without SWD (`no-SWD stop point`):** if `"$backup_dir/rtc-bkp.bin"` cannot be captured and the unit's original backup-domain state (`REMEMBER STATE` startup `BKP0R..4R` + calendar `TR`/`DR`) must be preserved, **STOP before issuing any slot `recall k`, `SD CARD -> SAVE CALIBRATION` requiring `recall`, `CONFIG` toggle, `P-RTC` test, new boot, or flash download (`pending-pre-write`)** and mark all bank/write steps **`PENDING`**! Only proceed without `"$backup_dir/rtc-bkp.bin"` when explicitly authorized to run **flash-only recovery (`no-swd-flash-only`)** where DFU restores internal flash (`0x08000000..0x0803FFFF`) without restoring `RTC->BKP0R..4R` or `TR`/`DR` (and omit `recall`-based `.cal` exports until authorized; DFU backup + `DUMP FIRMWARE` already preserve all `116,736 B` of internal flash slots `0..6` verbatim).
   - Once `"$backup_dir/rtc-bkp.bin"` is captured (or explicit flash-only authorization applies), record `data 0`, `data 1`, `vbat`, `sd_list`, `edelay s11`, `edelay s21`, `s21offset`, export populated slots `0..6` via `recall k` -> `SD CARD -> SAVE CALIBRATION` (`16,252 B` `.cal`, `INVENTORY.md:135,184`), and optionally capture `DUMP FIRMWARE` (`262,144 B`, `INVENTORY.md:140`).
3. **Enter DFU (`reset dfu`) and record matching DFU path & `256 KiB` geometry:**
   - Confirm `dfu-util -l` lists **exactly one** candidate on the recorded `path="<usb-bus-port>"` (`-p "$dfu_port"`) with `alt=0`, `name="@Internal Flash  /0x08000000/128*02Kg"` (`256 KiB` STM32F303xC `2 KiB` pages; stop if F072 `128 KiB` geometry appears). Pass `-p "$dfu_port"` (with `-d 0483:df11 -a 0`) on **every** DFU transfer.

### 2.3 Full `262,144 B` double-read backup, comparator check, write/slice check, and final restore
- **DFU behavior & unbrick prereq (`NANOVNA_STM32_F303/board.c:65-68`, `rust/backend/board_glue.c:366-399`):** H4 `board.c` does **not** check a RAM magic word or lever push at reset; software DFU requires `reset dfu` / `CONFIG -> EXPERT -> >DFU` (`vna_dfu` jumping to `0x1FFFD800`). Before flashing, open or inspect the unit's actual PCB revision and verify access to its hardware recovery entry:
  - **Inspected PCB `BOOT0` pads:** strap `BOOT0` high to `VDD` during power-on/reset -> STM32F303 ROM DFU (`0483:df11`), restore via `dfu-util`, remove strap, power-cycle.
  - **Inspected PCB SWD (`PA13` SWDIO / `PA14` SWCLK, `NANOVNA_STM32_F303/board.h:64-65,130-131`):** connect ST-Link V2/V3 to `SWDIO`, `SWCLK`, `GND`, and `VTref` `3V3` sense only (power unit from battery/USB; never back-power `3V3`) and restore `262,144 B` via `openocd` / `st-flash`.
- **Two-read verified backup, self-contained manifest, & stock C comparator verification (`~/nanovna-backups/h4-<serial>/`):**
  ```bash
  set -euo pipefail
  serial="h4-<serial>"
  dfu_port="<usb-bus-port>"   # from dfu-util -l path="..." on the bound H4 port
  backup_dir="$HOME/nanovna-backups/$serial"
  backup_name="F303-$serial-prerust-full-$(date +%F).bin"
  read2_name="${backup_name%.bin}.read2.bin"
  mkdir -p "$backup_dir"

  dfu-util -l   # STOP unless path="$dfu_port" has alt=0 "@Internal Flash .../128*02Kg"
  dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08000000:262144 -U "$backup_dir/$backup_name"
  dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08000000:262144 -U "$backup_dir/$read2_name"
  cmp "$backup_dir/$backup_name" "$backup_dir/$read2_name"
  rm -f "$backup_dir/$read2_name"
  (
    cd "$backup_dir"
    test "$(wc -c < "$backup_name")" -eq 262144
    sha256sum -- "$backup_name" > "$backup_name.sha256"
    chmod a-w "$backup_name" "$backup_name.sha256"
    sha256sum -- "$backup_name" | cmp - "$backup_name.sha256"
    sha256sum --strict -c "$backup_name.sha256"
  )
  # Check whether unit app prefix (93,924 B) matches pinned C cb6427c H4.bin (27f04d97...);
  # if not, label all baseline captures with the actual prefix SHA-256 and `version`/`info` string!
  head -c 93924 "$backup_dir/$backup_name" | sha256sum | tee "$backup_dir/baseline-prefix.sha256"
  ```
  (Before crediting pre-flash RF, IRQ, or storage captures to `cb6427c`, verify `baseline-prefix.sha256` equals `27f04d97de38d83ed37bd26868fda08506741401e0ba5407b1a5f63777c3d1af`; otherwise explicitly identify the measured C comparator by its `version` string and prefix digest. Confirm `"$backup_dir/rtc-bkp.bin"` from §2.2 Step 2 exists if SWD backup-domain preservation is required.)
- **Flash `127,448 B` app window (`0x08000000..`) & verify BOTH app AND `0x08023800..0x08040000` storage slice using fresh per-attempt upload paths (`O_EXCL`):**
  `dfu-util v0.11` opens every `-U` destination with `O_CREAT | O_EXCL` (`src/main.c:716-722`), failing with exit `73` if an upload path already exists. Always allocate a fresh `mktemp -d` attempt directory (`$attempt_dir` / `$restore_dir`) for every write/resume so rapid same-second retries never collide and `$backup_dir/$backup_name` stays untouched. Never pass `:leave` on `-s 0x08023800` uploads (`src/dfuse.c:327-340` sets DfuSe `SET_ADDRESS` to the upload address before leaving!):
  ```bash
  set -euo pipefail
  PREFLIGHT_ROOT="${PREFLIGHT_ROOT:-$HOME/.cache/build/nanovna-rust-port/h4-bench-preflight}"
  release_bin="$PREFLIGHT_ROOT/images/nanovna-h4.bin"
  # Bind exact basename (no path components), 262,144 B size, and SHA-256 before creating temp dirs or touching flash
  [[ -n "${backup_dir:-}" && -n "${backup_name:-}" && "$backup_name" != */* && "$backup_name" != .* ]]
  (
    cd "$backup_dir"
    test -f "$backup_name" && test -f "$backup_name.sha256"
    test "$(wc -c < "$backup_name")" -eq 262144
    sha256sum -- "$backup_name" | cmp - "$backup_name.sha256"
    sha256sum --strict -c "$backup_name.sha256"
  )
  attempt_dir=$(mktemp -d "$backup_dir/install.XXXXXXXX")
  printf '%s  %s\n' \
    '934b1bab4ad4e75d323044f3c29f207b7019f65d37de251fafd5f990fafaae98' "$release_bin" \
    | sha256sum --strict -c -
  dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08000000 -D "$release_bin"
  dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08000000:127448 -U "$attempt_dir/postflash-app.bin"
  dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08023800:116736 -U "$attempt_dir/postflash-storage.bin"
  printf '%s  %s\n' \
    '934b1bab4ad4e75d323044f3c29f207b7019f65d37de251fafd5f990fafaae98' "$attempt_dir/postflash-app.bin" \
    | sha256sum --strict -c -
  dd if="$backup_dir/$backup_name" bs=1 skip=$((0x23800)) count=116736 status=none \
    | cmp - "$attempt_dir/postflash-storage.bin"
  # Exit DFU ONLY after both app + storage checks pass: physical reset/power-cycle with BOOT0
  # in normal position (backup power retained), OR DfuSe command-mode leave at 0x08000000 (no -D):
  # dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08000000:leave
  ```
- **Recovery decision boundary (`O_EXCL`-safe, repeatable):**
  - **Pre-write abort (before any `-D` download starts):** flash is untouched—do **not** overwrite flash; restore only state already touched (e.g., SWD `rtc-bkp.bin` if captured and disturbed).
  - **Mismatched double-read or unverified/corrupt backup manifest:** abort immediately; an unverified or mismatched backup cannot recover the unit.
  - **Any possibly partial flash write (interrupted `-D` download, failed `postflash` app/storage verification, or aborted/failed/intentionally pending post-write run):** always run the full `262,144 B` restore below from immutable `"$backup_dir/$backup_name"` using a fresh `$restore_dir` upload path and verify full `cmp` match.
  - **Recovery scope limits:** An app-only C image (`cb6427c` `H4.bin`, `93,924 B`) cannot recover overwritten slots `0..6` or `config`; with no SWD `"$backup_dir/rtc-bkp.bin"` snapshot, a clean `262,144 B` DFU restore recovers internal flash (`0x08000000..0x0803FFFF`) only, **not** `RTC->BKP0R..4R` or `RTC->TR`/`DR`.
- **Final full `262,144 B` stock restore & verification (run at exit after §3.1–§3.5 finish, OR immediately after any aborted, failed, or intentionally pending post-write check; if resuming Rust tests later, re-flash and re-verify `934b1bab` + storage slice in a fresh `$attempt_dir` first):**
  Do **not** pass `:leave` on `-s 0x08000000:262144 -U` (`dfu-util v0.11` `src/dfuse.c:427-429` leaves DFU and boots *before* upload returns), do **not** pass `-D /dev/null` with `-s 0x08000000:leave` (`src/dfuse.c:447-454` checks `start + size - 1 = 0x07ffffff` and exits `64`, `Last page at 0x07ffffff is not writeable`—use command-mode `-s 0x08000000:leave` with **no `-D`**, `src/main.c:397-402` & `src/dfuse.c:747-749`), do **not** use `dfu-util -e` (`MODE_DETACH` is runtime-to-DFU detach and returns `0` even on failure, `src/main.c:758-765`), and always use a fresh `$restore_dir` for `-U`:
  ```bash
  set -euo pipefail
  # Bind exact basename (no path components), 262,144 B size, and SHA-256 before creating temp dirs or touching flash
  [[ -n "${backup_dir:-}" && -n "${backup_name:-}" && "$backup_name" != */* && "$backup_name" != .* ]]
  (
    cd "$backup_dir"
    test -f "$backup_name" && test -f "$backup_name.sha256"
    test "$(wc -c < "$backup_name")" -eq 262144
    sha256sum -- "$backup_name" | cmp - "$backup_name.sha256"
    sha256sum --strict -c "$backup_name.sha256"
  )
  restore_dir=$(mktemp -d "$backup_dir/restore.XXXXXXXX")
  dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08000000 -D "$backup_dir/$backup_name"
  dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08000000:262144 -U "$restore_dir/restored-full.bin"
  cmp "$backup_dir/$backup_name" "$restore_dir/restored-full.bin"
  # Hold in DFU/halted on any cmp or RTC bank failure (do NOT boot); retry into a fresh $restore_dir!
  # If rtc-bkp.bin was captured via SWD, write 0x40002850..0x40002860 back and read back to verify
  # all 5 words match rtc-bkp.bin BEFORE exiting DFU/halt.
  # Only AFTER cmp (and bank readback if applicable) pass: perform a normal board reset / power-cycle
  # with BOOT0 in its normal position and backup power retained (or DfuSe command-mode leave at
  # vector base 0x08000000, no -D):
  # dfu-util -d 0483:df11 -p "$dfu_port" -a 0 -s 0x08000000:leave
  ```
  After booting into restored stock firmware: verify original startup state (`Board: NanoVNA-H 4`, `version`, `sweep`, `bandwidth`, `UI-BRIGHT`, `lever`, `USB DEVICE UID`, active slot `cal`/`data`, `REMEMBER STATE`) without triggering a slot `recall`! Validate all remaining slots `0..6` offline directly from verified `"$restore_dir/restored-full.bin"` (magic `0x434f4e54`, `16,252 B`, rotated-u32 checksums, `INVENTORY.md:153-159,184-216`)—or if exercising on-device `recall 0..6`, finish by re-restoring `rtc-bkp.bin` via SWD and re-verifying original startup state **last**. Whenever §3.5.2 (or any check) disturbed the calendar/clock, separately resynchronize `time b 0xYYMMDD 0xHHMMSS` (`RTC->TR`/`DR`, excluded from the 20-byte `BKP0R..4R` bank) before handback.
- **Forbidden operations:** Never write Option Bytes (`alt=1`, `0x1FFFF800`), never write STM32F303 System Memory (`0x1FFFD800`), never flash `> 145,408 B` (`0x08023800`) except a verified `262,144 B` backup restore, and never flash any `F072` image onto H4.

---

## 3. H4 physical qualification protocol (runs on physical `NanoVNA-H4` only)

All checks below require a physical `NanoVNA-H4` (`STM32F303xC`) bound as in §2.2 and owner flashing authorization (`hw-rust-write-auth`). Record pre-flash stock C comparator (`H4.bin` `27f04d97...` or labeled unit comparator) captures alongside post-flash Rust (`934b1bab...` `.bin`) captures under identical cables, standards, reference plane, and microSD media.

### 3.1 First power-up, console, display, touch, DFU, and battery (`BRD-*`, `RET-*`)
1. **USB & CDC enumeration (`usbcfg.c:27-57,150-189`, `COMPAT.md:28-29`):** Boot on the bound port without strap; confirm `0483:5740` (`"NanoVNA-H4"` / `"nanovna.com"`, default serial `"400"`), `\r\nNanoVNA Shell\r\nch> `, `version` prints `1.2.50-h1`, `info` prints `Board: NanoVNA-H 4` and `p:401, IF:12k, ADC:384k, Lcd:480x320`. Toggle `USB DEVICE UID` (`CONFIG -> EXPERT -> > MORE -> USB DEVICE UID`, `SAVE CONFIG`, `reset`) and verify switch between `"400"` and 12-char MCU UID; restore original setting.
2. **USB CDC queue saturation & USART1 (`DECISION.md §§1,4`, `COMPAT.md:20,61`):** Capture `capture` (`480x320x2 = 307,200 B` raw; `capture 1` compressed PackBits) and `refresh on`/`off` + explicit `touch <x> <y>` / `release` (bare `touch` with `< 2` args is a no-op, `handlers.rs:620-624`). For USB backpressure, a short 150 ms user-space read pause on a single `data 0` does **not** guarantee USB RX buffer saturation: drive large sustained output (`capture` or continuous `data 0`/`dump 0` bursts) while holding CDC RX stopped past host/OS USB RX buffering so the `64 B` TX endpoint stays blocked past `CONSOLE_WRITE_TIMEOUT` (`100 ms`), verify stall discard without freezing LCD sweep, confirm next-reply probe drops cleanly while blocked, then drain/resume or suspend USB and verify prompt recovery on `info`. If 3.3 V UART adapter wired (`PA9`/`PA10`, `NANOVNA_STM32_F303/board.h:60-61`), verify `CONFIG -> CONNECTION -> SERIAL` at `38400` / `115200` baud, then restore `USB`.
3. **Display, backlight DAC, lever, and ADC2 touch (`nanovna.h:29-45,1187`, `defaults.rs:10`, `adc_v3.c:103-160,208-220`):** Verify `480x320` ST7796S layout without tearing; adjust `CONFIG -> BRIGHTNESS` (`PA5` DAC2) across levels and exit via stored push; test lever (`PA1-PA3`, `2 ms` debounce / `100 ms` repeat) and `config flip 1` / `0`; tap 4 corners + center (`H4_TOUCH_CALIBRATION = [380,665,3600,3450]`), `TOUCH TEST`, `CONFIG -> VERSION`, and `msg 0 "TAP"`: verify `ADC2` AWD1 IRQ (`Vector88`) wakes, masks, and rearms cleanly after modal exit (`h4_touch.py` modeled 5 interior targets at two discrete levels; physical analog levels, edge `< 16 px` corners, bounce, drag, and flipped touch require physical board).
4. **DFU round trip (`vna_dfu`, `board_glue.c:366-399`):** Run `reset dfu` and verify `dfu-util -l` shows `0483:df11` (`alt=0`, `128*02Kg`) on the bound `$dfu_port`, then power-cycle back to `0483:5740`. Also test `CONFIG -> EXPERT -> >DFU -> RESET AND ENTER DFU`.
5. **ADC1 VBAT (`adc_v3.c:103,162-206`):** Run `vbat` and `vbat_offset`, wait `> 5 s` (`VBAT_MEASURE_INTERVAL`), confirm voltage tracks stock C reading (`-1` if raw `< 100`, otherwise `(3300 * 2 * vbat >> 12) * VREFINT_CAL / vrefint + _vbat_offset`) and touch watchdog keeps firing afterward.

### 3.2 Forward S11/S21 RF sweep & accuracy (`ACQ-*`, `UI-CAL`, `MEAS-*`) — analog acceptance **`PENDING`**
H4 implements **forward S11/S21** calibration with **five correction terms** (`Ed, Es, Er, Et, Ex`, `vna-core/src/cal/mod.rs:12-13,85-95`); it does **not** measure reverse `S12`/`S22`, so this is forward 1-port SOL + Isolation + Thru, not full 2-port SOLT. Offline `instrument_stack.py` and `instrument_rf.py` inject synthetic `AUDIO_BLOCK` samples on uncalibrated `10-12 MHz`; analog RF qualification requires an SMA OSLT kit + characterized check standards and pre-agreed per-band limits (`hw-h4-absent`, `INDEX.md:15,543-544,551`):
1. **Unconnected sweep & ADC sanity:** Confirm live sweep refreshes up to `401` points (`sweep 50000 900000000 401`, `scan ... 7`), `data 0` emits `401` finite pairs, and `dump 0` / `dump 1` return `192` signed 16-bit ADC samples spanning non-degenerate dynamic range (valid periodic I/Q captures can hit zero crossings, so do not require every sample to be nonzero). Verify scan LED (`PC13`, active low, `NANOVNA_STM32_F303/board.h:85,353`) turns on during active sweep/scan and releases cleanly afterward.
2. **Forward SOL + Isolation + Thru calibration (`ui.c:753-825`, `main.c:2072-2258`):** Across target bands (e.g., `50 kHz..900 MHz`, `401` pts, spanning harmonic threshold `300,000,110 Hz`, `threshold`), calibrate **both** verified stock C (`H4.bin` `27f04d97...` or labeled comparator) and Rust (`934b1bab...` `.bin` from release ELF `2954aca0...`) on the same physical unit, reference plane, cables, and torque using Open, Short, Load, Isolation, Thru; confirm `cal` reports `load isoln Es Er Et cal'ed`.
3. **Measurable acceptance criteria vs C & check standards (`VERIFICATION.md §§3.3,3.7`, `COMPAT.md:14,22,115-116`):**
   - **Scope distinction:** T02 (`10.001 × 2^-24 × |gamma|`, `VERIFICATION.md §3.3`) bounds arithmetic divergence for identical digital inputs only and supplies **no** analog dB or phase tolerance.
   - **Repeated connections & independent check standards (physical requirement, currently `PENDING`):** Measure repeated connections of independent check standards / characterized DUT (e.g., precision mismatched load, offset short, fixed attenuator, and characterized thru cable) across the calibrated bands; compare **calibrated Thru S21 phase vs expected electrical delay** (`-2π·f·τ`) and `|S21|` attenuation alongside `|S11|` return loss/phase against agreed per-band C/Rust magnitude (dB) and phase (deg) acceptance limits or an agreed repeatability/uncertainty procedure before sign-off.
   - Compare `cal off` / `cal on`, enhanced-response S21 (`COMPAT.md:14`), `scan` / `scan_bin` (`4 + points * 20` B at mask `7`), `edelay`, `s21offset`, `512`-pt `UI-TIME` FFT (`transform on impulse`), and all 7 `MEAS-*` modes identically between C and Rust.

### 3.3 Loaded acquisition, 48-cell IRQ matrix, and stack observation (`VERIFICATION.md §3.6`, `DECISION.md §§1,4`)
- **H4 timing & exact menu divider parameters (`NANOVNA_STM32_F303/board.c:84`, `sweep/mod.rs:47-54`, `menu_data.rs:254-260,404-411`, `callbacks.rs:32,865-866`):**
  - I2S2 DMA1 Ch4 (`48` stereo frames @ `192 kHz`, `72 MHz` `HSE x 9`) fires every **`250 us`** nominal arrival interval (`H4_DMA_BUFFER_TICKS = 25` @ `100 kHz`; `info` prints `ADC:384k` for `NanoVNA-App` compatibility, `nanovna.h:129,146,170`). `VERIFICATION.md:427,484-495` defines E2 (`<= 150 us`) for **F072**; `<= 150 us` on H4 is a **proposed target pending lead/owner agreement**.
  - `menu_bandwidth` supplies **6 exact raw dividers** (`0`, `1`, `3`, `11`, `39`, `131`, displayed as `4000, 2000, 1000, 333, 100, 30 Hz`) and `menu_offset` supplies **8 IF offsets** (`4, 8, 12, 16, 20, 24, 28, 32 kHz` = `(0..=7 + 1) * 4000 Hz`) -> **48 `(divider, offset)` cells per image**, run identically on both the identified C comparator and Rust (`934b1bab...`).
  - **Console divider vs Hz rule (`handlers.rs:163-174`):** Because `4000 / 30 - 1 = 132`, issuing `bandwidth 30 Hz` sets divider **`132`** (`bandwidth 132 (30Hz)`), whereas the UI menu sets raw divider **`131`** (`bandwidth 131 (30Hz)`). Use the UI menu or exact raw single-argument dividers **`bandwidth 0|1|3|11|39|131`** on both images so all 48 cells match the menu matrix! (`bandwidth 1000` without `Hz` sets raw divider `488` = `8 Hz`; `bandwidth 1000 Hz` sets `3`.) Use `offset 4000`..`offset 32000`.
- **Foreground sweep pause vs circular I²S DMA (`cb6427c NANOVNA_STM32_F303/i2s.c:33-50`, `callbacks.rs:425-430`, `stimulus.rs:283-289`):** Run the 48-cell load with **continuous foreground sweep enabled** (`sweep_mode::ENABLE`) while simultaneously driving `480x320` LCD trace updates, CDC polling (`data`/`info`/`refresh on`), and `touch x y`/`release` or lever input. `SDCARD_CB` (`callbacks.rs:425-430`, via `toggle_sweep` in `stimulus.rs:283-289`) toggles off only the foreground `sweep_mode::ENABLE` flag; circular `DMA1_Channel4` I²S RX DMA (`STM32_DMA_CR_CIRC | HTIE | TCIE`, `i2s.c:33-50`) stays continuously armed in hardware and keeps raising half/full interrupts in the background. Record foreground sweep active vs paused intervals separately alongside SD I/O transfers.
- **Required per-cell metrics & diagnostic-build attribution:** Production C (`H4.bin` / labeled comparator) and Rust (`2954aca0` / `934b1bab`) expose **no** internal `AUDIO_LOST` counter. External `PB12`/`PB13`/`PB15` frame-clock observation alone **cannot** count serviced halves or measure ISR entry-to-exit duration (without internal hooks or `DWT->CYCCNT`, treat ISR duration and missed-half count as **unmeasured** rather than claiming a timing pass). To qualify a passing cell (`>= 100,000` half-buffer IRQs/cell):
  - Measure and report **ISR entry-to-exit maximum duration**, **missed half-buffers (must be `0`)**, **per-cell and overall Rust/C worst-case duration ratios**, and **per-cell `PSP`/`MSP` high-water** across all tested cells (plus `10-minute` idle `LOAD SCREENSHOT` BMP/TIFF wait with/without CDC traffic per `compat-viewer-wait`, `DECISION.md §1`).
  - Use a **separately built, hashed, and paired diagnostic C + Rust image pair** (with SWD `DWT->CYCCNT` / GPIO toggle / missed-half counter + stack painting) and explicitly document both ELFs' digests, added instrumentation cycles/bytes, and release-vs-diagnostic differences alongside unmodified `2954aca0` external measurements.

### 3.4 Stack & RAM integrity checks (`h4.toml`, `invariants.ld`, `NANOVNA_STM32_F303/board.h:42`)
- **Offline proof already closed:** Static `bound.py` proves `PSP <= 2,172/2,304 B` (`132 B` spare) and `MSP <= 464/640 B` (`176 B` spare, `181/181` resolved) on `2954aca0` + complete hash-verified DWARF companion; Unicorn peak reached `1,736/1,744 B` on `script-display-uart`.
- **On-board observation under deepest concurrent load (`401`-pt continuous sweep + `capture 1` / `refresh on` + `msg 0` modal + nested interrupts + SD saves):** Production `Reset_Handler` (`0x080001a4`, stack fill loop starting at `0x08000204`) already fills `.mstack` (`640 B`) and `.pstack` (`2,304 B`) with `0x55555555` at startup, so a clean reset per cell yields unused stack watermarks via SWD halt/dump (`PA13`/`PA14`) without modifying active stack frames or needing a separate stack-paint ELF. Check `vna_stack_guards()` (`rust/boards/nanovna-h/instrument.rs:187`, shared by `nanovna-h4`) never faults, record **`PSP`/`MSP` high-water per tested cell**, verify uncorrupted `0x55` tail and `0x20009FFC` DFU slot (`BOOT_FROM_SYTEM_MEMORY_MAGIC_ADDRESS`), and confirm `audio_dma` / `spi_buffer` stay in `ram0` (`0x2000xxxx`), not CCM (`0x1000xxxx`).

### 3.5 Flash & microSD storage checks (`P-*`, `SD-*`) — run BEFORE final stock-C restore (§2.3)
All Rust flash and microSD checks below must execute **while verified `934b1bab...` remains active** (do **not** run the final `262,144 B` stock-C restore in §2.3 until Rust flash/SD testing is finished or stopped; if interrupted by a restore, re-flash and re-verify `934b1bab...` + storage slice before crediting any later Rust test):
1. **Flash persistence (`P-CONFIG`, `P-PROPS`, `P-SLOTS`, `P-SLOTS-EXT`, `P-CHECKSUM`, `P-RTC`):** Save calibration to internal flash slots `0..6` using `save 0`..`save 6` (`save` without a slot prints `usage: save 0..6` and targets internal flash, not SD, `handlers.rs:437-495`), including H4-only `save 5` (`0x08037800`) and `save 6` (`0x0803B800`); verify invalid `save 7` / `recall 7` print `usage: save 0..6` / `usage: recall 0..6` (`COMPAT.md:106`). For `P-RTC` (`REMEMBER STATE`): if SWD captured `RTC->BKP0R..BKP4R` (`0x40002850`) in §2.2 Step 2 before any redraw, toggle `REMEMBER STATE` + `saveconfig` + power cycle and verify startup restores `sweep_points`, `frequency0/1`, `var_freq`, `bandwidth`, `brightness`, `lever_mode`, `_vna_mode`, and slot selection (`main.c:1093-1128`); **otherwise leave `REMEMBER STATE` / `RTC->BKP0R..4R` mutation `PENDING`** (stock `time` reads/sets `RTC->TR`/`RTC->DR` only, `main.c:777-809`). Read back flash over DFU (`0x08023800..0x0803FFFF`, `114 KiB`) and confirm `0x434f4e54`/`0x434f4e56` magic, rotated-u32 checksums (`INVENTORY.md:157`), and `0xFF` tail past `16,252 B`/`116 B` load cleanly; test corrupting a scratch slot fails recall (`Err, default load`) cleanly; test `clearconfig 0` -> `Key unmatched.` and `clearconfig 1234` (preserving `934b1bab` in `flash0` for §3.5.2!). (Offline modeled H4 flash persistence `2beae0e6` and local held checks `f1a75499` / `03eafb09` remain off `master` under `agent-3684`'s publication hold, `INDEX.md:13,30-31,45,395`.)
2. **microSD FAT32 & exFAT/LFN (`SD-EXFAT`, `SD-NAMES`, `SD-FAT`, `SD-SPI`, `SD-ARENA`, `SD-RECOVERY`):**
   - Execute while verified Rust `934b1bab...` is still running (or re-flash & verify `934b1bab...` before starting). Test cold-boot with card inserted and hot-insert after boot (FAT32 + `mkfs.exfat` cards).
   - Set `time` via RTC (`time b ...`), confirm LSE `32,768 Hz` tick accuracy over `>= 60 s` (and oscillator fallback if quartz absent, `rtc_v2.c:115-148`), save 401-pt Touchstone (`SD CARD -> SAVE S1P` / `SAVE S2P`) using both `AUTO NAME` ON (`VNA_YYMMDD_HHMMSS.s1p`) and manual 22-char keypad LFN (`FF_MAX_LFN = 22`), cold power-cycle, remount, read via `sd_list` and `sd_read <name>` / `sd_read <name> checked`, verify host `fsck.exfat -n` clean. Because Touchstone files carry headers (`!File created by NanoVNA\r\n# Hz S RI R 50\r\n`), frequency columns, and four `0 0 0 0` S12/S22 placeholders (`files/touchstone.rs:9-11`), compare **decoded numeric RI values** against a frozen sweep grid (`scan` / paused capture) within export formatting precision rather than raw text equality with `data 0`/`data 1`.
   - Save `480x320` BMP & PackBits TIFF (`SCREENSHOT`), `16,252 B` `.CAL`, `262,144 B` `DUMP FIRMWARE`, run `.cmd` script (`LOAD COMMAND SCRIPT`), eject card mid-save -> verify `"  Fail write  "`, volume detach, clean LCD recovery, and working save on card reinsert.
   - At test completion—**and equally after any aborted, failed, or intentionally pending check**—execute the **final full `262,144 B` stock-C restore & verification (using a fresh `$restore_dir`, keeping DFU/halt until `cmp` + `rtc-bkp.bin` restore pass before exiting via normal `BOOT0` reset/power-cycle or command-mode `0x08000000:leave` with no `-D`, and separately resynchronizing `time` if disturbed)** in §2.3!

---

## 4. Values and measurements requiring a physical H4 board and bench equipment

Every item below **cannot** be established by host tests or Unicorn emulation (`vna-sim` / `instrument-images` / `h4_i2c.py`) alone (`INDEX.md:540-545`):

| Measurement / item | Why offline emulation does not close it | Physical board & tool needed |
|---|---|---|
| **Forward calibrated S11/S21 accuracy, harmonic `< 1584 Hz` floor & directivity** | `instrument_stack.py` (`scan`) and `instrument_rf.py` inject synthetic I2S blocks on `10-12 MHz` uncalibrated; physical bridge, mixer, Si5351 harmonic spur/PLL settle (`4 ms` delay), analog noise, and per-band dB/deg acceptance limits are unmodeled (`COMPAT.md:129-130`). | Physical `NanoVNA-H4` + precision SMA OSLT kit, characterized thru/check standards, agreed per-band C/Rust tolerances; ~$35–60 `tinySA` / frequency counter (`tcxo`, `threshold`, harmonic output). |
| **48-cell I2S2 IRQ entry-to-exit duration, missed halves & `PCMSYNC` sync** | Unicorn counts blocks/waits without physical STM32F303 bus contention, flash wait states, or codec `PCMSYNC` frame sync edges; external `PB12`/`PB13`/`PB15` clocks alone cannot count serviced halves or internal ISR duration (`VERIFICATION.md:427,484-495`, `i2s.c:61-62`). | Same C vs Rust 48-cell matrix (`0,1,3,11,39,131` × `4..32 kHz`) + hashed diagnostic C/Rust ELF pair (`DWT->CYCCNT` / GPIO / counter + overhead recorded) or external analyzer marking internal ISR metrics unmeasured. |
| **SPI1, I2C1 (`TIMINGR = 0x00aa2841`), and SDHC waveforms & multi-block faults** | `h4_exfat.py` models single-block SDHC SPI faults in software without card timing, `80`-clock cold pre-init, or pull-up/rise-time electrical margins; `h4_i2c.py` omits `TCR` fault-precedence and `STOPF` (`INDEX.md:55`, `COMPAT.md:133-134`). | Same 24 MHz USB logic analyzer (protocol/clock edges) or ~$60–100 digital scope (I2C/SPI analog rise times); physical FAT32 & exFAT microSD cards. |
| **Analog `ADC2` touch thresholds, edge `< 16 px` corners, bounce/drag & flipped touch** | `h4_touch.py` seeds `ISER0` bit 18, starts post-init `ADC2->ISR=1, CR=1`, and uses two discrete values (`3200`/`150`) at 5 unflipped interior targets (`BRD-TOUCH`/`RET-ADC` in [MATRIX.md](MATRIX.md#observations-by-row)). | Physical H4 4.0" resistive panel + stylus (`TOUCH TEST`, `TOUCH CAL`, flipped orientation). |
| **Pre-`vna_dfu` fault recovery & live physical `.pstack`/`.mstack` high-water** | Software `vna_dfu` stops at modeled ROM entry (`BRD-DFU`/`RET-BOARD`/`RET-HARDWARE` in [MATRIX.md](MATRIX.md#observations-by-row)); actual stack high-water under real ISR nesting requires hardware readback. | Inspected H4 PCB + ~$3–25 ST-Link V2/V3 on `PA13`/`PA14`/`GND`/`VTref` (`3V3` sense only) or PCB `BOOT0` strap (`NANOVNA_STM32_F303/board.h:64-65,130-131`). |
| **Physical LSE/LSI RTC drift, flash erase/persistence & paused supply current** | Modeled RTC ticks once by command (`h4_exfat.py`); real `flash.c` busy-wait duration (`DECISION.md §4`), brownout survival across slots `0..6`, and `IDLE_WAIT` (`CORTEX_ENABLE_WFI_IDLE == FALSE`) vs `WFI` battery draw require hardware. | Physical H4 + battery/USB + ~$10–20 inline USB/battery current meter + real 60 s wall-clock RTC soak. |
| **USART1 `PA9`/`PA10` serial & USB queue-saturated backpressure** | Modeled UART only (`script-display-uart`); requires real line driver, unflow-controlled RX bursts, and host USB stack saturation past `CONSOLE_WRITE_TIMEOUT` (`COMPAT.md:20,61`). | Physical H4 + ~$3–8 3.3 V USB-UART (`CP2102`/`FT232RL`) on `PA9`/`PA10`/`GND` + host CDC stall script. |

---

## 5. NanoVNA-H4 (`STM32F303xC`): blocked hardware checks

All **133** H4-applicable rows in [MATRIX.md](MATRIX.md) (`149` total minus `16` `NOT APPLICABLE`: the `13` disabled debug commands `CMD-dac/port/stat/gain/sample/test/i2c/si/lcd/threads/t/i/b`, `UI-RENORM`, H-only `BRD-LCD-H`, and `BRD-DISABLED`) remain physically unqualified (`hw-h4-absent`, `hw-rust-write-auth`, `INDEX.md:15,538,542-544,551-552,557,562`). In [MATRIX.md](MATRIX.md)'s `H4 hardware` column, those **133** applicable rows divide into **32** `PENDING`, **47** `IMPLEMENTED, NOT VERIFIED`, and **54** `UNIMPLEMENTED`:

- **32 `PENDING` hardware & retained-C rows:**
  - **16 `BRD-*` rows:** `BRD-MCU`, `BRD-CLOCK`, `BRD-GPIO`, `BRD-SPI`, `BRD-I2C`, `BRD-I2S`, `BRD-TOUCH`, `BRD-LCD-H4`, `BRD-CONSOLE`, `BRD-USB-ID`, `BRD-USB-CDC`, `BRD-DFU`, `BRD-RTC`, `BRD-VBAT`, `BRD-SWITCHES`, `BRD-M4DSP`.
  - **16 `RET-*` rows:** `RET-CHIBIOS-KERNEL`, `RET-CHIBIOS-HAL`, `RET-BOARD`, `RET-HARDWARE`, `RET-I2C`, `RET-I2S`, `RET-ADC`, `RET-DAC`, `RET-RTC`, `RET-EXTI`, `RET-FLASH`, `RET-GPIO`, `RET-DMA`, `RET-USBCFG`, `RET-FATFS`, `RET-LIBGCC`.
- **47 `IMPLEMENTED, NOT VERIFIED` rows:** the `47` enabled `CMD-*` console commands (awaiting physical board execution on H4).
- **54 `UNIMPLEMENTED` (`H4 hardware` column) rows:** `3` `ACQ-*`, `19` applicable `UI-*` (`UI-BRIGHT`, `480x320`, `512`-pt FFT), `7` `MEAS-*`, `18` `SD-*` (including H4-only `SD-EXFAT`), and `7` `P-*` persistent format rows (including H4-only `P-SLOTS-EXT` at `0x08037800` / `0x0803B800`).

---

## 6. Known deliberate Rust behavior differences on H4 (`COMPAT.md`, `DECISION.md`)

1. **Bounded USB console writes (`100 ms` `CONSOLE_WRITE_TIMEOUT`):** Stops reading CDC past 100 ms drops the current stalled reply and subsequent stalled replies until queue space frees or USB suspends/reconfigures, rather than hanging the console/sweep indefinitely (`COMPAT.md:20`, `DECISION.md §§1,4`).
2. **Synchronous FatFs / flash wait admission window:** Commands arriving during an active blocking SD/FatFs call wait for the next console poll after the call returns instead of preempting; unflow-controlled USART1 drops bytes past its 64 B RX queue during that window (`COMPAT.md:61`, `DECISION.md §4`).
3. **`1 ms` `IDLE_WAIT`, `100 ms` picture viewer wait (`compat-viewer-wait`), and paused supply current:** Paused idle polls every `1 ms` on ChibiOS timer (`CORTEX_ENABLE_WFI_IDLE == FALSE`) instead of looping `WFI`, and `LOAD SCREENSHOT` polls at `100 ms` (`DECISION.md §§1,4`, `COMPAT.md:37`).
4. **Swapped `sweep span`/`sweep cw` fixed; defined `save`/`recall` bounds:** `sweep span` / `sweep cw` select their named modes cleanly, and out-of-range slots return `usage: save 0..6` / `usage: recall 0..6` (`COMPAT.md:106`, `t07_console.rs`).
5. **Touchstone RI validation (`caf53b4`), strict slot checks (`7d784e0`), checked `sd_read`, and bounded I2C (`c373b72`..`5e425ac`):** Adopts strict finite Touchstone token/column checks, per-recall flash validation without stale checksum caching, checked `sd_read` trailing `0000`/`ffff`, and `20 ms` I2C fault recovery retaining prior calibration on NACK (`COMPAT.md:22-26,93,100-101`).
6. **Unfused F303 `binary32` arithmetic & `%*` omission:** Uses one unfused float evaluation order across targets (1–few ULP vs fused `vfma.f32` in C `H4.elf`, judged within T02 bounds `VERIFICATION.md §3.3`), and rejects unused `*` format width/precision (`COMPAT.md:30,115-121`).

---

## 7. Historical `NanoVNA-H` (`F072`, serial `400`) archival record — **NOT for H4**

Per the settled decision (`INDEX.md:14,21-23,46`), **`NanoVNA-H` (`STM32F072xB`) stays on standalone C (`cb6427c`)** in production; no Rust production flash is authorized on serial `400` without separate owner `hw-rust-write-auth` (for the separate landed experimental headless F072 instrument track, see [§8](#8-experimental-headless-nanovna-h-f072--nanovna_serial-v1-offline-handoff--not-for-h4)). Existing bench unit captures are retained strictly as historical C / host-oracle / rollback evidence:

- **F072 serial `400` full flash backup (`131,072 B`, `0x08000000..0x08020000`, `2026-12-08 10:24:11`, `provenance.json:10-21`):** `~/.cache/build/NanoVNA-H/arch-bench-3602/original-full.bin` (SHA-256 `eed19df303df5991b0f36063f1d176d47ff7c26c48b30fbf9393bc703418850a`; copy durably to `~/nanovna-backups/sn400/F072-sn400-original-full-2026-12-08.bin`).
- **Committed F072 storage & SD evidence (`tests/reference-c/evidence/F072/`, `provenance.json:2-100`):** `storage-area.bin` (`32,768 B` `0x08018000..0x08020000`, SHA-256 `16d85628e8c0bc283b34843a737b8e22e3a59acdfb631fc8c3646182276da0a2`; slots `0..1` valid, `2..4` erased, `config` SHA-256 `d007a1421eb443b8d42bf5d4e7ff9afa6ff9f2ca22f5db097a607c6e4901a667`), plus 5 SD fixture files (`BADCAL.CAL` `21 B` `afca0e30...`, `BADSNP.S1P` `229 B` `aecb4610...`, `HELLO.TXT` `27 B` `24f1580b...`, `SYN23.CMD` `170 B` `7e4d5256...`, `TEST1.S1P` `536 B` `a36ea56b...`).
- **Pinned C baseline F072 rollback (`cb6427c`, `BASELINE.md:29-30`):** `H.bin` (`96,404 B`, SHA-256 `87858bc2ef8eb3e6d0f6618e4d4baaa6a2cf094024c75bd107204ce4a09c52ca`), `H.hex` (`271,227 B`, `636fccf4bfd35bb94a869c2386b471a9e78f806b5c563e6e8d38e4f3dcc88c97`).
- **Closed / exploratory F072 Rust artifacts:** `f072-flash-fit` closed FAIL (`967e886`/`3d9e9d10` overflows `98,304 B`); `E8`/`A24` 4-slot layout and exploratory reports (`m9h352`, `ept0cw`, `8r6w99`) remain offline research only with no hardware-write authorization (`INDEX.md:14,35-36,46`).

---

## 8. Experimental Headless `NanoVNA-H` (`F072`) & `nanovna_serial` v1 Offline Handoff — **NOT for H4**

**Status:** Offline emulation ready on `48e16fab650fa0f7f98ba8e1bd1ff6160f2b442e` (`7f0b1c4c755fd6ef0d08aeaadbf0549c8488579b` `INDEX.md` tip; unchanged `rust/` and `tools/nanovna-serial/`); **at that revision physical F072 bench flashing was blocked** (`hw-rust-write-auth`, `INDEX.md:11,15,46,48`). The owner subsequently authorized the Archon unit and USB flash-only recovery for the image below (physical results in §8.4). For another unit or image, obtain authorization naming the physical `NanoVNA-H` (`STM32F072xB`) unit, exact revision (`48e16fab` / `7f0b1c4c`), and `.bin` digest `71a94e8c7f975752b97c81806403c1b1d1e7e673a5563d4a410e350e23daf311`.

> **F072 vs H4 hard boundary & backup-domain scope:** `nanovna-h --features headless` targets `STM32F072xB` (`131,072 B` = `128 KiB` total internal flash, `64` × `2 KiB` pages, `0x08000000..0x0801FFFF`: `98,304 B` app + `32,768 B` five-slot storage at `0x08018000..0x0801FFFF`). It has **no LCD UI**, **no ASCII shell**, **no SD card**, and **no FatFs** (`build.rs:212-213`). Both stock F072 C (`nanovna.h:52-55` `__USE_BACKUP__`, `hardware.h:138-150`, `main.c:1101-1123`) and `headless` (`headless.rs:282-288`) **do** read `RTC->BKP0R..BKP4R` (which carry the remembered active calibration slot, point count, sweep bounds, and mode flags), and F072 `rtc_v2.c:97-119` resets the backup domain (`RCC_BDCR_BDRST`) when the selected LSE/LSI clock source changes. A `131,072 B` DFU backup/restore covers **internal flash only (`0x08000000..0x0801FFFF`)** and does **not** save or restore `RTC->BKP0R..4R` or RTC calendar (`TR`/`DR`). Never use any H4 (`256 KiB` / `128*02Kg` / `0x08023800`) artifact or check here, and never flash this `F072` image onto H4.

### 8.1 Reviewed artifacts & protocol identity (`48e16fab` / `7f0b1c4c`, `a2fc86b3` v1)
- **Firmware crate/profile ([rust/boards/nanovna-h/Cargo.toml:17](../../rust/boards/nanovna-h/Cargo.toml), [rust/boards/nanovna-h/headless.rs](../../rust/boards/nanovna-h/headless.rs)):** `cargo build --locked --release --target thumbv6m-none-eabi -p nanovna-h --features headless`. No `SOURCE_DATE_EPOCH` timestamp is embedded (`VERSION` `"1.2.50-h1"` is fixed unless `VERSION` is overridden; unset and `SOURCE_DATE_EPOCH=0` build identical outputs):

| Artifact | Purpose / Limits | Bytes | SHA-256 |
|---|---|---:|---|
| Headless ELF (`nanovna-h`, `--features headless`) | Unicorn `2.1.4`, `bound.py --dwarf`, `linked_f072.py` | `176,472` | `752d0094290b5960d3bc3164896f07c1bede78fd42421be1622c3466e8c5aa54` |
| `.text` raw section (`arm-none-eabi-objcopy -O binary --only-section=.text`) | Code identity | `24,816` | `7e981409bba3f35ba8e421ff0a5bc3365dcab522b2bf52c96c6e6920d373e884` |
| **Flashable raw `.bin`** (`arm-none-eabi-objcopy -O binary`) | **Flash at `0x08000000` via `dfu-util -a 0` (`71,144 B` free below `0x08018000`)** | **`27,160`** | **`71a94e8c7f975752b97c81806403c1b1d1e7e673a5563d4a410e350e23daf311`** |
| Original `cb6427c` F072 C rollback (`BASELINE.md:29`) | App-only C restore (`96,404 B`, preserves `0x08018000..`); prefer verified full `131,072 B` unit backup below | `96,404` | `87858bc2ef8eb3e6d0f6618e4d4baaa6a2cf094024c75bd107204ce4a09c52ca` |

- **SRAM layout (`build.rs:132,199-201`, `size-report`):** `ram0` is capped at `0x3ff0` (`16,368 B`, leaving `BOOT_FROM_SYTEM_MEMORY_MAGIC_ADDRESS` at `0x20003FF0..0x20003FFF`). Static data and alignment occupy `12,472 B`; `PSP` reserves `1,792 B` (`0x700`) and `MSP` `640 B` (`0x280`), totaling `14,904 B` (`__ram0_free__ = 0x20003a38`) and leaving `1,464 B` below the DFU word.
- **Python package & framed wire v1 (`tools/nanovna-serial/pyproject.toml`, `protocol.py`, `client.py`, `__main__.py`, `a6a0194d` v1):** Installable package `nanovna-serial` (`0.1.0`, module `nanovna_serial`, CLI entry `nanovna-serial`, Python `>= 3.10`, `pyserial >= 3.5`). Every packet is COBS-encoded `(version=1, type, request_id:u16 LE, payload, crc16/CCITT-FALSE:u16 LE)` terminated by `0x00` (`192 B` max decoded). Operations: `HELLO (0x01)` -> `HELLO_REPLY (0x81: max_points u16, UTF-8 version)`; `SWEEP (0x02: start u32, stop u32, count u16; 600 Hz <= start <= stop <= 2,000,000,000 Hz, 1 <= count <= 101)` -> `DATA (0x82: first u16 + 1..8 records of <Iffff actual_hz, s11_re, s11_im, s21_re, s21_im)` + `DONE (0x83: total u16)`; `ERROR (0xff: 1 unsupported, 2 invalid args, 3 busy, 4 acquisition)`. Calibration capture, slot writes, and DFU entry (`reset dfu`) stay outside v1.

### 8.2 Offline preflight reproduction (`INDEX.md:38-41,54`)
Run in an isolated clean checkout under `48e16fab` / `7f0b1c4c` using SSD3 scratch storage and the `6 GiB` / `CARGO_BUILD_JOBS=3` limit. Note the environment split verified on this host: `BOOT_PYTHON` (`link-probe/venv`) provides `unicorn` (`2.1.4`) without `pyserial`, whereas system `python3` provides `pyserial` (`>= 3.5`) for unit tests and CLI wheel checks:
```bash
set -euo pipefail
export F072_PREFLIGHT_ROOT="$HOME/.cache/build/nanovna-rust-port/f072-headless-preflight"
export CARGO_TARGET_DIR="$F072_PREFLIGHT_ROOT/target"
export ARM_GCC_BIN="$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin"
export BOOT_PYTHON="$HOME/.cache/nanovna-rust-feasibility/link-probe/venv/bin/python"
export CARGO_BUILD_JOBS=3
unset VERSION || true
rm -rf "$F072_PREFLIGHT_ROOT/linked-f072-out"
mkdir -p "$F072_PREFLIGHT_ROOT"

systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- ./rust/run check-headless

headless_elf="$CARGO_TARGET_DIR/thumbv6m-none-eabi/release/nanovna-h"
"$ARM_GCC_BIN/arm-none-eabi-objcopy" -O binary "$headless_elf" "$F072_PREFLIGHT_ROOT/headless-f072.bin"
"$ARM_GCC_BIN/arm-none-eabi-objcopy" -O binary --only-section=.text "$headless_elf" "$F072_PREFLIGHT_ROOT/headless-f072.text.bin"
printf '%s  %s\n' \
  '752d0094290b5960d3bc3164896f07c1bede78fd42421be1622c3466e8c5aa54' "$headless_elf" \
  '71a94e8c7f975752b97c81806403c1b1d1e7e673a5563d4a410e350e23daf311' "$F072_PREFLIGHT_ROOT/headless-f072.bin" \
  '7e981409bba3f35ba8e421ff0a5bc3365dcab522b2bf52c96c6e6920d373e884' "$F072_PREFLIGHT_ROOT/headless-f072.text.bin" \
  | sha256sum --strict -c -

(
  cd tools/nanovna-serial
  PYTHONPATH=src python3 -B -m unittest discover -s tests -v
  PYTHONPATH=src "$BOOT_PYTHON" -B tests/linked_f072.py \
    --elf "$headless_elf" --checks ../../rust/checks \
    --artifacts "$F072_PREFLIGHT_ROOT/linked-f072-out"
)
```
**Verified offline evidence (modeled Cortex-M0 emulation + host tests, NOT physical USB/RF/ROM):**
- `check-headless`: `27,160 B` flash / `12,472 B` static SRAM; static `bound.py` (`h-headless.toml`) `PSP 1,140/1,792 B` (`1,072 + 68`), `MSP 380/640 B`, `28/28` indirect calls resolved (`7` jump tables); `headless_interop.py` verifies `rom_recovery` (`0x20003FF0=0xdeadbeef` and `GPIOA` `PA2` hold/release -> `0x1FFFC800`), `1/9/101`-pt sweeps, swapped S11/S21, `600 Hz..2 GHz` bounds, malformed/oversize/bad-version/CRC/truncated frames, `BUSY (3)`, RF NACK/stalled DMA (`4`), short write, USB generation-fence reconnect, `DamagedReply` (`ProtocolError`/`ResponseTimeout`), stack paint `PSP 1,072` / `MSP 280` (`exception depth 360`), and read-only `tests/reference-c/evidence/F072/storage-area.bin` (`16d85628...`) calibrated endpoints (`50 kHz`, `900 MHz`).
- `tools/nanovna-serial`: `16/16` offline unit tests (`python3`) and `linked_f072.py` (`FragmentedLink` 3-byte writes, `101` pts `10–12 MHz` `S11 ≈ 0.500019`, `S21 ≈ 0.249997j`, CRC/truncated/acquisition faults, `8` distinct request IDs). Separately, review `a2fc86b3` v1 exercised the installed `nanovna-serial` CLI over a Linux PTY + `pyserial` `3.5` bridge to `LinkedF072`.

### 8.3 Board binding, `131,072 B` unit-bound backup, authorized flash, and slice verification
Adapt §2.2/§2.3 to `STM32F072xB` (`128 KiB`), separating internal-flash recovery from F072 backup-domain state:
1. **Bind physical F072 runtime state, active calibration slot & SWD RTC policy (before reset, redraw, `recall`, or DFU write):**
   - Attach only the target `NanoVNA-H`, record OS USB port topology, open CDC (`0483:5740`), and capture **non-mutating** runtime identity & calibration state **first** (note `cmd_recall` mutates `current_props` and `draw_all()` overwrites `RTC->BKP0R..4R`):
     * Capture `version` (`runtime_version`, e.g. `1.2.50` per §7 `arch-bench-3602` or `1.2.50-h1` per later C `4837afc`), full unmodified multiline `info` banner into `"$runtime_info_file"` (must contain `Board: NanoVNA-H`, `Version: <runtime_version> [p:101, IF:12k, ADC:192k, Lcd:320x240]`, `STM32F072xB`, and no `NanoVNA-H 4` / `STM32F303` / `p:401`), `sweep`, `cal`, `bandwidth`, and `time` (`20YY/MM/DD HH:MM:SS`).
   - **Pre-reset SWD `RTC->BKP0R..4R` + calendar capture gate (`rtc_policy`):** Internal DFU transfers do **not** read or write `RTC->BKP0R..4R` (`20 B` at `0x40002850..0x40002860`) or calendar `RTC->TR`/`RTC->DR` (`0x40002800`, `0x40002804`), and `auto_backup_domain_init()` resets the backup domain (`RCC_BDCR_BDRST`, `rtc_v2.c:97-119`) if clock source changes. Initialize `$f072_unit_dir="$HOME/nanovna-backups/$f072_serial"`, then before any `recall`, reset, or DFU transfer:
     * Under **`rtc_policy="swd-rtc-bkp"`** (full backup-domain preservation): connect ST-Link (`PA13` SWDIO / `PA14` SWCLK / `GND` / `VTref`), capture **`20 B`** from `0x40002850..0x40002860` (`BKP0R..4R`) into `"$f072_unit_dir/rtc-bkp.bin"`, and capture **`8 B`** (`RTC->TR` `0x40002800` read **first** to latch synchronized `RTC->DR` `0x40002804` second, `rtc_v2.c:21-33`, `board_glue.c:305-309`) into `"$f072_unit_dir/rtc-cal.bin"` (alongside stock `time`).
     * Under **`rtc_policy="f072-flash-only"`** (no SWD available): either STOP (`pending-pre-write`) or require explicit owner authorization for internal-flash-only recovery (`rtc_bkp_bytes=0`, `rtc_cal_bytes=0`, re-applying remembered settings and `time b 0xYYMMDD 0xHHMMSS` after stock restore).
   - **Non-mutating stock C vs predicted headless active-slot derivation (`main.c:1225-1250,2418-2429`, `data_storage.c:112-148`, `settings.rs:56-57,108-159`, `storage/format.rs:7-134`, `storage/raw.rs:84-125`):** Stock C `cal` prints calibration flags (`load open ... cal'ed`) without a slot index and C exposes no non-mutating `lastsaveid` reader. Both C (`load_settings`) and `headless` (`boot()`, `headless.rs:285-288`) resolve startup slot from flash + `BKP0R`: recall `config` at `0x0801F800` (`116 B`, `magic 0x434F4E56`, rotated-u32 checksum); iff `config` recalls cleanly, `vna_mode::BACKUP` (`1 << 6`, `consts.rs:66`, `nanovna.h:978`) is set, and `BKP0R != 0`, extract `slot = (BKP0R >> 18) & 0xF` (`settings.rs:56-57`). **Variant eligibility differs:** C `caldata_recall` (`data_storage.c:112-148`) validates `id < 5`, `magic 0x434F4E54`, rotated-u32 checksum, and `21 <= sweep_points <= 101` (then clears `CALSTAT_APPLY` if `!cal_can_apply`, without rejecting `_cal_sweep_points`), whereas Rust (`storage/raw.rs:106-125`) **additionally requires `2 <= cal_points <= 101`**. Step 2 derives **both** `stock_active_slot` / `stock_valid_slots` (C rules) and predicted `headless_active_slot` / `headless_valid_slots` (Rust rules) **after** both flash reads agree and **before** sealing `.unit`, falling back to `0-fallback` or `none` per variant, or **`unknown`** when `f072-flash-only` leaves `BKP0R` uncaptured while `BACKUP` is enabled on non-zero/multiple valid slots (note post-boot C `recall` without redraw backup, or `unknown`, requires follow-up empirical `cal`/`sweep` comparison). After headless reboot, confirm headless selection via the predicted rule and empirical `headless` vs stock `sweep` comparison.
   - Enter DFU (`reset dfu`) and verify `dfu-util -l` on `path="$dfu_port"` lists **one** `alt=0` `@Internal Flash` entry at base **`0x08000000`** with numeric layout **`64` pages × `2048 B`** (`131,072 B`) and DfuSe access **`g`** (read+erase+write; rejects `32*04Kg`, `128*02Kg`, and `64*02Ka`, since `-D` rejects read-only `a` with exit `64`). Archived logs (`arch-bench-3602/backup-dfu.log`) confirm `alt=0`, `"Internal Flash  "`, and `2,048`-byte transfers without preserving raw `64*02Kg` vs `64*2Kg` formatting; offline file fixtures verify numeric layout (`064`/`02K`), access letter, port/serial uniqueness, and pre-download recheck logic, while real hardware ROM strings, Option Byte write protection, and flash endurance stay physically `UNQUALIFIED`.
2. **Validate policy & full banner BEFORE upload, capture two reads, derive `active_slot`, stage all files, and publish atomically:**
```bash
set -euo pipefail
f072_serial="f072-<serial>"
dfu_port="<usb-bus-port>"            # from dfu-util -l path="..." on bound F072
runtime_version="<version-reply>"    # exact pre-flash C `version` output (e.g. 1.2.50 or 1.2.50-h1)
runtime_info_file="<info-txt-path>"  # file holding full pre-flash C `info` banner
rtc_policy="<swd-rtc-bkp|f072-flash-only>"
case "$rtc_policy" in swd-rtc-bkp|f072-flash-only) ;; *) echo "invalid rtc_policy: $rtc_policy" >&2; exit 1 ;; esac

python3 - "$runtime_version" "$runtime_info_file" <<'PY'
import pathlib, sys
ver, p = sys.argv[1], pathlib.Path(sys.argv[2])
if not p.is_file():
    sys.exit(f"Missing runtime_info_file: {p}")
raw = p.read_bytes()
if not raw or b"\x00" in raw:
    sys.exit(f"Empty or binary runtime_info_file: {p}")
txt = raw.decode("utf-8")
for bad in ("NanoVNA-H 4", "STM32F303", "p:401"):
    if bad in txt:
        sys.exit(f"Wrong target in runtime_info_file ({bad!r}): {p}")
want_ver = f"Version: {ver} [p:101, IF:12k, ADC:192k, Lcd:320x240]"
for req in ("Board: NanoVNA-H", want_ver, "STM32F072xB"):
    if req not in txt:
        sys.exit(f"Missing required stock banner text {req!r} in {p}")
PY

f072_unit_dir="$HOME/nanovna-backups/$f072_serial"
# Keep prior sealed archives or partial directories untouched; override f072_bak_dir on recovery retries if needed.
f072_bak_dir="${f072_bak_dir:-$f072_unit_dir/archive-$(date +%F)}"
f072_bak_name="F072-$f072_serial-prerust-full-$(date +%F).bin"
mkdir -p "$f072_unit_dir"
if [[ -e "$f072_bak_dir" ]]; then
  echo "Refusing to overwrite existing $f072_bak_dir; retry with a fresh f072_bak_dir under $f072_unit_dir" >&2
  exit 1
fi
if [[ "$rtc_policy" == "swd-rtc-bkp" ]]; then
  test "$(wc -c < "$f072_unit_dir/rtc-bkp.bin")" -eq 20
  test "$(wc -c < "$f072_unit_dir/rtc-cal.bin")" -eq 8
fi

dfu_serial=$(python3 - "$dfu_port" <<'PY'
import re, subprocess, sys
port = sys.argv[1]
out = subprocess.check_output(["dfu-util", "-l"], text=True)
hits = [l for l in out.splitlines() if "[0483:df11]" in l and "alt=0," in l and re.search(rf'path="{re.escape(port)}"', l)]
if len(hits) != 1:
    sys.exit(f"Expected 1 alt=0 Internal Flash on path={port!r}, got {len(hits)}: {hits}")
l = hits[0]
mg = re.search(r'name="@Internal Flash\s*/(0x[0-9a-fA-F]+)/(\d+)\*(\d+)([BKM])?([a-g])"', l)
page = int(mg.group(3)) * {"": 1, "B": 1, "K": 1024, "M": 1048576}[mg.group(4) or ""] if mg else -1
if not mg or int(mg.group(1), 16) != 0x08000000 or int(mg.group(2)) != 64 or page != 2048 or mg.group(5) != "g":
    sys.exit(f"Unexpected F072 DfuSe layout/access (want 0x08000000 64*2048B g): {l!r}")
ms = re.search(r'serial="([^"]+)"', l)
if not ms or not ms.group(1):
    sys.exit(f"Missing DFU USB serial on {l!r}")
print(ms.group(1))
PY
)

capture_dir=$(mktemp -d "$f072_unit_dir/capture.XXXXXXXX")
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08000000:131072 -U "$capture_dir/read1.bin"
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08000000:131072 -U "$capture_dir/read2.bin"
cmp "$capture_dir/read1.bin" "$capture_dir/read2.bin"
test "$(wc -c < "$capture_dir/read1.bin")" -eq 131072

stage_dir="$capture_dir/stage"
mkdir -p "$stage_dir"
cp "$runtime_info_file" "$stage_dir/$f072_bak_name.info"
mv -n "$capture_dir/read1.bin" "$stage_dir/$f072_bak_name"
if [[ "$rtc_policy" == "swd-rtc-bkp" ]]; then
  cp "$f072_unit_dir/rtc-bkp.bin" "$stage_dir/rtc-bkp.bin"
  cp "$f072_unit_dir/rtc-cal.bin" "$stage_dir/rtc-cal.bin"
fi
(
  set -euo pipefail
  cd "$stage_dir"
  sha256sum -- "$f072_bak_name" > "$f072_bak_name.sha256"
  hashes_raw=$(python3 - "$f072_bak_name" "$f072_bak_name.info" <<'PY'
import hashlib, pathlib, sys
bak = pathlib.Path(sys.argv[1]).read_bytes()
inf = pathlib.Path(sys.argv[2]).read_bytes()
print(hashlib.sha256(bak).hexdigest(), hashlib.sha256(bak[0x18000:0x20000]).hexdigest(), hashlib.sha256(inf).hexdigest())
PY
)
  read -r bak_sha stg_sha info_sha <<< "$hashes_raw"
  slot_info=$(python3 - "$f072_bak_name" "$rtc_policy" <<'PY'
import pathlib, struct, sys
raw = pathlib.Path(sys.argv[1]).read_bytes()
policy = sys.argv[2]
def c_ok(blob, magic):
    words = [struct.unpack_from("<I", blob, i)[0] for i in range(0, len(blob) - 4, 4)]
    s = 0
    for w in words:
        s = (((s << 1) | (s >> 31)) & 0xFFFFFFFF) + w
        s &= 0xFFFFFFFF
    return struct.unpack_from("<I", blob, 0)[0] == magic and s == struct.unpack_from("<I", blob, len(blob) - 4)[0]
cfg = raw[0x1F800:0x1F800 + 116]
cfg_ok = c_ok(cfg, 0x434F4E56)
backup_on = 1 if (cfg_ok and (struct.unpack_from("<H", cfg, 20)[0] & (1 << 6))) else 0
stock_valid, rust_valid = [], []
for k in range(5):
    sl = raw[0x18000 + k * 0x1800 : 0x18000 + k * 0x1800 + 4252]
    if c_ok(sl, 0x434F4E54):
        sw_pts, cal_pts = struct.unpack_from("<H", sl, 26)[0], struct.unpack_from("<H", sl, 34)[0]
        if 21 <= sw_pts <= 101:
            stock_valid.append(k)
            if 2 <= cal_pts <= 101:
                rust_valid.append(k)
def pick(valid):
    if policy == "swd-rtc-bkp":
        bkp0 = struct.unpack_from("<I", pathlib.Path("rtc-bkp.bin").read_bytes(), 0)[0]
        cand = (bkp0 >> 18) & 0xF
        if backup_on and bkp0 != 0 and cand in valid:
            return str(cand)
        return "0-fallback" if 0 in valid else "none"
    if not backup_on:
        return "0-fallback" if 0 in valid else "none"
    if not valid:
        return "none"
    return "0-fallback" if valid == [0] else "unknown"
print(pick(stock_valid), pick(rust_valid), ",".join(map(str, stock_valid)) or "none", ",".join(map(str, rust_valid)) or "none", backup_on)
PY
)
  read -r stock_slot headless_slot stock_valid_slots headless_valid_slots vna_mode_bkp <<< "$slot_info"
  if [[ "$rtc_policy" == "swd-rtc-bkp" ]]; then
    bkp_file="rtc-bkp.bin"; bkp_bytes=20; bkp_sha=$(python3 -c 'import hashlib, pathlib; print(hashlib.sha256(pathlib.Path("rtc-bkp.bin").read_bytes()).hexdigest())')
    cal_file="rtc-cal.bin"; cal_bytes=8;  cal_sha=$(python3 -c 'import hashlib, pathlib; print(hashlib.sha256(pathlib.Path("rtc-cal.bin").read_bytes()).hexdigest())')
    chmod a-w rtc-bkp.bin rtc-cal.bin
  else
    bkp_file="none"; bkp_bytes=0; bkp_sha="none"
    cal_file="none"; cal_bytes=0; cal_sha="none"
  fi
  {
    printf 'unit=%s\n' "$f072_serial"
    printf 'dfu_port=%s\n' "$dfu_port"
    printf 'dfu_serial=%s\n' "$dfu_serial"
    printf 'geometry_bytes=131072\n'
    printf 'page_count=64\n'
    printf 'page_bytes=2048\n'
    printf 'dfu_access=g\n'
    printf 'backup_name=%s\n' "$f072_bak_name"
    printf 'backup_sha256=%s\n' "$bak_sha"
    printf 'storage_sha256=%s\n' "$stg_sha"
    printf 'runtime_version=%s\n' "$runtime_version"
    printf 'runtime_info_file=%s\n' "$f072_bak_name.info"
    printf 'runtime_info_sha256=%s\n' "$info_sha"
    printf 'stock_active_slot=%s\n' "$stock_slot"
    printf 'headless_active_slot=%s\n' "$headless_slot"
    printf 'stock_valid_slots=%s\n' "$stock_valid_slots"
    printf 'headless_valid_slots=%s\n' "$headless_valid_slots"
    printf 'vna_mode_backup=%s\n' "$vna_mode_bkp"
    printf 'rtc_policy=%s\n' "$rtc_policy"
    printf 'rtc_bkp_file=%s\n' "$bkp_file"
    printf 'rtc_bkp_bytes=%s\n' "$bkp_bytes"
    printf 'rtc_bkp_sha256=%s\n' "$bkp_sha"
    printf 'rtc_cal_file=%s\n' "$cal_file"
    printf 'rtc_cal_bytes=%s\n' "$cal_bytes"
    printf 'rtc_cal_sha256=%s\n' "$cal_sha"
  } > "$f072_bak_name.unit"
  chmod a-w "$f072_bak_name" "$f072_bak_name.sha256" "$f072_bak_name.info" "$f072_bak_name.unit"
  sha256sum -- "$f072_bak_name" | cmp - "$f072_bak_name.sha256"
  sha256sum --strict -c "$f072_bak_name.sha256"
  printf '%s  %s[0x18000..0x20000]\n' "$stg_sha" "$f072_bak_name" > baseline-storage.sha256
  chmod a-w baseline-storage.sha256
)
# Atomic directory publish: any failure before mv -T leaves $f072_bak_dir absent for collision-free same-day retry.
mv -T "$stage_dir" "$f072_bak_dir"
rm -rf "$capture_dir"
```
3. **Authorized write (`27,160 B` app window) — verifies `.unit`, SWD captures (when `swd-rtc-bkp`), DFU layout before & immediately after live pre-write `cmp`, then reads back app & storage:**
```bash
set -euo pipefail
F072_PREFLIGHT_ROOT="${F072_PREFLIGHT_ROOT:-$HOME/.cache/build/nanovna-rust-port/f072-headless-preflight}"
headless_bin="$F072_PREFLIGHT_ROOT/headless-f072.bin"
[[ -n "${f072_serial:-}" && -n "${dfu_port:-}" && -n "${rtc_policy:-}" && -n "${f072_bak_dir:-}" && -n "${f072_bak_name:-}" && "$f072_bak_name" != */* && "$f072_bak_name" != .* ]]
(
  set -euo pipefail
  cd "$f072_bak_dir"
  test -f "$f072_bak_name"
  test -f "$f072_bak_name.sha256"
  test -f "$f072_bak_name.info"
  test -f "$f072_bak_name.unit"
  test "$(wc -c < "$f072_bak_name")" -eq 131072
  sha256sum -- "$f072_bak_name" | cmp - "$f072_bak_name.sha256"
  sha256sum --strict -c "$f072_bak_name.sha256"
)
dfu_serial=$(python3 - "$f072_bak_dir" "$f072_serial" "$dfu_port" "$f072_bak_name" "$rtc_policy" <<'PY'
import hashlib, pathlib, sys
bak_dir, want_u, port, want_name, want_rtc = pathlib.Path(sys.argv[1]), *sys.argv[2:6]
kv = dict(line.split("=", 1) for line in (bak_dir / f"{want_name}.unit").read_text().splitlines() if "=" in line)
actual_sha = hashlib.sha256((bak_dir / want_name).read_bytes()).hexdigest()
info_raw = (bak_dir / f"{want_name}.info").read_bytes()
info_txt = info_raw.decode("utf-8") if info_raw and b"\x00" not in info_raw else ""
want_ver = kv.get("runtime_version", "")
if not info_txt or any(b in info_txt for b in ("NanoVNA-H 4", "STM32F303", "p:401")) \
   or any(r not in info_txt for r in ("Board: NanoVNA-H", f"Version: {want_ver} [p:101, IF:12k, ADC:192k, Lcd:320x240]", "STM32F072xB")):
    sys.exit("Invalid or wrong-target .info banner in archive")
info_sha = hashlib.sha256(info_raw).hexdigest()
for k, v in [("unit", want_u), ("dfu_port", port), ("geometry_bytes", "131072"), ("page_count", "64"), ("page_bytes", "2048"),
             ("dfu_access", "g"), ("backup_name", want_name), ("backup_sha256", actual_sha),
             ("runtime_info_file", f"{want_name}.info"), ("runtime_info_sha256", info_sha), ("rtc_policy", want_rtc)]:
    if kv.get(k) != v:
        sys.exit(f"Unit manifest mismatch on {k}: {kv.get(k)!r} != {v!r}")
if not kv.get("dfu_serial") or want_rtc not in ("swd-rtc-bkp", "f072-flash-only"):
    sys.exit(f"Invalid manifest serial/rtc_policy: {kv}")
if want_rtc == "swd-rtc-bkp":
    for key, fname, nbytes in [("rtc_bkp", "rtc-bkp.bin", 20), ("rtc_cal", "rtc-cal.bin", 8)]:
        raw = (bak_dir / fname).read_bytes()
        if kv.get(f"{key}_file") != fname or len(raw) != nbytes or kv.get(f"{key}_bytes") != str(nbytes) \
           or kv.get(f"{key}_sha256") != hashlib.sha256(raw).hexdigest():
            sys.exit(f"SWD {fname} manifest/size/digest check failed")
elif kv.get("rtc_bkp_sha256") != "none" or kv.get("rtc_cal_sha256") != "none":
    sys.exit("Unexpected SWD entries under f072-flash-only manifest")
print(kv["dfu_serial"])
PY
)
check_f072_dfu() {
  python3 - "$dfu_port" "$dfu_serial" <<'PY'
import re, subprocess, sys
port, serial = sys.argv[1:3]
out = subprocess.check_output(["dfu-util", "-l"], text=True)
hits = [l for l in out.splitlines() if "[0483:df11]" in l and "alt=0," in l and re.search(rf'path="{re.escape(port)}"', l)]
if len(hits) != 1:
    sys.exit(f"Expected 1 alt=0 Internal Flash on path={port!r}, got {len(hits)}: {hits}")
l = hits[0]
ms = re.search(r'serial="([^"]+)"', l)
mg = re.search(r'name="@Internal Flash\s*/(0x[0-9a-fA-F]+)/(\d+)\*(\d+)([BKM])?([a-g])"', l)
page = int(mg.group(3)) * {"": 1, "B": 1, "K": 1024, "M": 1048576}[mg.group(4) or ""] if mg else -1
if not ms or ms.group(1) != serial or not mg or int(mg.group(1), 16) != 0x08000000 or int(mg.group(2)) != 64 or page != 2048 or mg.group(5) != "g":
    sys.exit(f"Live DFU identity/layout/access mismatch (want serial={serial!r} 0x08000000 64*2048B g): {l!r}")
PY
}
printf '%s  %s\n' \
  '71a94e8c7f975752b97c81806403c1b1d1e7e673a5563d4a410e350e23daf311' "$headless_bin" \
  | sha256sum --strict -c -
check_f072_dfu
attempt_dir=$(mktemp -d "$f072_bak_dir/install.XXXXXXXX")
# On first install (or after §8.5 full restore), require live flash matches the unit-bound backup before erasing!
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08000000:131072 -U "$attempt_dir/preinstall-live.bin"
cmp "$f072_bak_dir/$f072_bak_name" "$attempt_dir/preinstall-live.bin"
# Recheck bound DFU target enumeration/layout immediately before download!
check_f072_dfu
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08000000 -D "$headless_bin"
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08000000:27160 -U "$attempt_dir/postflash-app.bin"
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08018000:32768 -U "$attempt_dir/postflash-storage.bin"
printf '%s  %s\n' \
  '71a94e8c7f975752b97c81806403c1b1d1e7e673a5563d4a410e350e23daf311' "$attempt_dir/postflash-app.bin" \
  | sha256sum --strict -c -
dd if="$f072_bak_dir/$f072_bak_name" bs=1 skip=$((0x18000)) count=32768 status=none \
  | cmp - "$attempt_dir/postflash-storage.bin"
# Do NOT pass :leave on -U or -D /dev/null. Note physical F072 (`arch-bench-3602/post-leave-probe.log`)
# can remain in DFU state(7)=dfuMANIFEST after `-s 0x08000000:leave` (LIBUSB_ERROR_PIPE); exit DFU ONLY after
# both checks pass via physical power OFF/ON (BOOT0 normal / center lever released) until 0483:5740 enumerates.
```

### 8.4 Bench checks required on physical F072 (`nanovna-serial` v1 & unmodeled hardware)
**Archon bench result, 2026-12-10.** Serial 400 on USB path `3-5.4` ran stock C `1.2.50-h1` before the owner-authorized headless flash. Two reads of its 131,072-byte internal flash matched (SHA-256 `5e02e0b526190802bd8621ebc262c11f4a44cbc645b573acccea146d96e73741`). Recovery used the USB-only policy. The stock console state and time were recorded. The full flash image, console capture, comparison sweeps, repeated first points and DFU logs are under `~/nanovna-backups/f072-400/headless.Q2273jTj/` on Archon.

The programmed application read back byte-for-byte with the §8.1 binary. All 32,768 saved-data bytes matched their pre-flash digest. Slots 0 and 1 passed checksum and layout checks. With RTC settings restore disabled in the saved configuration, both firmware versions select slot 0 at boot. The headless image was left running. The version query succeeded and the client acquired 1-, 9- and 101-point sweeps. The 101 frequencies matched the pre-flash stock scan exactly (1–5 MHz). The largest complex differences were 0.0000454 for S11 and 0.0000431 for S21. These figures quantify agreement on the connected setup. Absolute accuracy requires identified RF standards.

The first one-point sweep after installation gave S21 ≈ 0.00079 + 0.02436j at 1 MHz. Repeated one-point readings clustered near zero, consistent with the stock and 101-point captures. Reproduce this from a fresh boot before attributing a cause. Physical cable-disconnect recovery, the headless-to-ROM return and full-range measurements remain open.

**Archon follow-up, 2026-12-11 (serial 400, path `3-5.4`).** The earlier image
returned finite readings at 600 Hz and 2 GHz and a complete 101-point sweep
over the stored 50 kHz–900 MHz calibration grid. The client exported 101
S11 points from 1–5 MHz. scikit-rf 2.3.0 read the file as a one-port, 50 Ω
network and recovered all frequencies and complex values. A 50 ms timeout
interrupted a wide sweep. Reopening returned seven BUSY replies while it
finished, then a valid HELLO and nine points. A separate pipelined HELLO
received BUSY and the original sweep completed with all 101 points.

The first reading of this session on the earlier image again returned
S11 = −0.0122470325 + 0.0045957360j, identical to the first post-install
reading. Applying the archived slot-0 correction to a raw S11 of zero predicts
that value within 3e-9. Warm one-point readings following tunes to 600 Hz,
900 MHz and 2 GHz differed from their immediate repeats by less than 6.3e-5
on either channel. This narrows the fault to the first acquisition in these
captures. It does not establish whether the reference or measurement input
was silent. No cold power cycle was witnessed for this earlier session.

The owner entered ROM DFU with the center lever. Full-flash reads bracketed
the application update to `29b112e3` (27,512 B, SHA-256
`b9cd1ddd00e9a85e6408d058144dfee5bf0e6882237f1100a6481bdbd98aee01`).
The new application read back byte-for-byte and the 32,768 saved-data bytes
retained SHA-256 `16d85628e8c0bc283b34843a737b8e22e3a59acdfb631fc8c3646182276da0a2`.
This build selects the reflection input before the codec's startup settling
interval. Captures and before/after flash images are in
`~/nanovna-backups/f072-400/workflows.e4GmngiO/` on Archon.

After the DFU power cycle, the flashed unit reported slot 0, calibration
enabled (status `0x01f1`), and the stored 101-point 50 kHz–900 MHz grid.
A 101-point 1–5 MHz sweep reported calibration and interpolation active,
with no electrical delay or transmission offset. A sweep on the stored
grid reported calibration active and interpolation off. The client and
independent scikit-rf reader recovered all 101 device-reported frequencies
and S11 values exactly from the wire capture for request 32673. The maximum
differences from the archived stock sweep were 6.97e-5 for S11 and 4.71e-5
for S21. The archived stock capture does not record its fixture. The candidate passed the 600 Hz,
2 GHz and calibrated-range checks, timeout/reopen and pipelined BUSY checks.
The first post-install acquisition was lost when the capture script consumed
an iterator twice during median calculation. Subsequent boot captures persist
raw readings before analysis.

**First reading after cold boot, B1 passed.** The operator switched unit 400
off for at least 10 seconds on each of three independent boots. On each
enumeration the first measurement was one point at 1 MHz, followed by ten
repeats and a 101-point 1–5 MHz scan. The largest complex differences across
the three boots were 2.89e-5 (S11) and 1.63e-5 (S21) against the repeat
medians, and 2.74e-5 (S11) and 2.17e-5 (S21) against the wide scan's first
point. All twelve comparisons passed the 2e-4 limit. Raw samples and summaries
are in `boot-{1,2,3}-raw.json` and `boot-{1,2,3}.json` in the run directory.

**Powered USB cable disconnect, B3 passed.** During a 101-point sweep the
operator pulled the cable while leaving the power switch on. The Python
client raised a transport error and returned no partial sweep. Archon
observed the serial device disappear. After reconnection, HELLO succeeded
and a nine-point 1–5 MHz sweep returned the expected frequencies, without
a power cycle. The CLI then confirmed slot 0 and rejected each invalid
sweep with exit 1 and empty stdout. See `cable-result-2.txt` and
`after-cable-status.json` in the run directory.

**Measured load and remaining RF checks.** The owner identified the current
fixture as a nominal 50 Ω load on port 1, with port 2 open. Two additional
101-point S11 captures recorded a minimum return loss of 48.02 dB over
1–5 MHz and 46.89 dB over 50 kHz–900 MHz (maximum VSWR 1.0080 and 1.0091
respectively). The latter minimum was at 594.017 MHz. Find these traces in
`port1-load-1-5MHz.s1p` and `port1-load-50kHz-900MHz.s1p`; the full-grid
status is in `port1-load-cal.json`. These are measurements of the connected
load under slot 0. The load's complex reference data and uncertainty were
unavailable, and an open port 2 provides no transmission reference. Absolute
S11/S21 accuracy requires characterized reflection and transmission standards
at a recorded reference plane. A contemporaneous stock/headless A/B on that
fixture also remains open. The unit was left running headless firmware.

Use the following checks for subsequent bench qualification.
1. **Wire `v1` version & calibrated dual-channel sweeps (with `nanovna-serial` wheel in clean Python `>= 3.10` venv, exclusive CDC port):**
   - `nanovna-serial --port "$cdc_port" version` -> prints `1.2.50-h1` (`HELLO` `max_points = 101`).
   - `nanovna-serial --port "$cdc_port" sweep 1000000 5000000 101 > "$attempt_dir/sweep.csv"` -> header `frequency_hz,s11_real,s11_imag,s21_real,s21_imag`, `101` finite rows, distinct `s11` and `s21`.
   - Using `NanoVNA.open(cdc_port, timeout=10)`, verify `1`, `9`, and `101` points over calibrated `50 kHz..900 MHz` on the predicted `headless_active_slot` (`0..4` when `BKP0R`/`config` select a Rust-valid slot `2 <= cal_points <= 101` at `0x08018000 + slot * 0x1800`, `0-fallback`, `none`, or `unknown` verified empirically against stock `sweep`, noting stock C `stock_active_slot` accepts `cal_points=1` per `data_storage.c:112-148` whereas Rust requires `2..101` per `storage/raw.rs:106-125`), and full `600 Hz..2 GHz` bounds, plus local/`DeviceError(2)` rejection on invalid args (`count=0|102`, `start > stop`).
2. **Physical USB, disconnect handling & pipelined `BUSY (3)` (`UNQUALIFIED` offline):** Real `0483:5740` CDC enumeration, no host `ModemManager` port contention, mid-sweep USB cable disconnect (`TransportError`/`ResponseTimeout` cleanly aborting without partial sweep return, close + reopen + new `HELLO`/`SWEEP`), and `WRITE_TIMEOUT` (`100 ms`) stall recovery. Test `BUSY (3)` by writing two pipelined `v1` COBS frames back-to-back with distinct `request_id`s (`SWEEP` `0x02` with `request_id=req_sweep`, then `HELLO` `0x01` or `SWEEP` `0x02` with `request_id=req_other`) onto **one raw owned `SerialStream` (`serial.Serial`)** (not `NanoVNA`, which acquires `self._lock`, `client.py:86-95,151-178`): assert the stream emits `Frame(kind=0xFF [ERROR], request_id=req_other, payload=b"\x03")` (`Error::Busy = 3`, i.e., `DeviceError(3)` tied to `req_other`) while `req_sweep` finishes with `DATA (0x82)` + `DONE (0x83, request_id=req_sweep)` (`headless.rs:112-132`; cf. `headless_interop.py:104-109`).
3. **Physical RF accuracy (`UNQUALIFIED` offline):** Compare headless `v1` `s11`/`s21` against stock C `cb6427c` (`H.bin`) / the unit's captured baseline across verified SMA OSLT / check standards on the same active calibration slot (`0x08018000 + slot * 0x1800`, or matched fallback), verifying harmonic transitions (`threshold`) and real ADC/Si5351 signal behavior.
4. **Physical ROM DFU recovery without wire `reset dfu` (`UNQUALIFIED` offline):** Because wire `v1` omits `reset dfu` and `--features headless` omits the ASCII shell, prove on hardware both recovery paths (`NANOVNA_STM32_F072/board.c:65-82,95-108`, where `needDFU()` spins `while (GPIOA->IDR & (1<<GPIOA_PUSH)) {}` before `__set_MSP(0x20002250)` and jumping to `0x1FFFC800`):
   - **Normal flash-reachable path (`PA2` center lever):** Hold `PA2` center lever high through power-on/reset sampling, **release** `PA2` so `needDFU()` exits the loop and jumps to `0x1FFFC800`, and **then** wait for `0483:df11` ROM enumeration (`dfu-util -l` passing the `0x08000000`, `64 × 2048 B`, access `g` `@Internal Flash` check; archived physical logs do not preserve literal `64*02Kg` vs `64*2Kg` formatting).
   - **Bricked / pre-`__early_init` hardware path (`BOOT0`):** For images that fail before `__early_init`, bridge inspected PCB **`BOOT0`** to **`VDD`** through power-on/reset so STM32 hardware boots directly into `0x1FFFC800` (`0483:df11`), then clear the strap after restore.

**Basic panel build, flashed to unit 400.** The 32,236 B application has
SHA-256 `31c0fe2304451c4731a86c16317238d275837f7fd8f639ae5c15b3814664dd78`.
On 2026-12-11 the operator held the rocker through power-on. Archon detected
ROM DFU on path `3-5.4`. The full 131,072 B pre-flash read matched the
previous verified image. After programming, all 32,236 application bytes
matched the release binary and all 32,768 saved-data bytes matched the
pre-flash backup. The full post-flash read has SHA-256
`5695d21e31a1807d9593fa59b353a5015be54c4d9372f01dfdc433f72b137140`.
Both reads are in `~/nanovna-backups/f072-400/panel.dXpfMK6c/attempt.zodVW5rP/`
on Archon.

The linked release check exercised rocker interrupts, LCD status-band
writes, acquisition with USB
disconnected and a host sweep after reconnect. Stack bounds were 1,460 of
1,792 B for the process stack and 380 of 640 B for the interrupt stack.

After the panel firmware started, Archon opened unit 400 over USB. A 101-point
sweep on the stored 50 kHz–900 MHz grid returned finite S11 and S21 at all
expected frequencies. Slot 0 applied calibration without interpolation
(request 44731). From the USB trace, the lowest sampled SWR was 1.000302 at
315,032,500 Hz. The panel should round this to 1.00. The first 1 MHz sample
observed in this session agreed with repeats and the wide sweep within
1.70e-5 on both channels. Capture timing relative to power-on is unknown.
The trace and status are in `runtime.2Ucwppcn/` under the panel run directory.
The physical display and rocker still need an operator observation.

For the physical panel check, power-cycle with the lever released. Look
for HOLD and the active calibration slot. With USB disconnected, rocker right should show RUN and update the best
sampled SWR and its frequency after a complete sweep. Rocker left should
show HOLD and keep the last reading. Reconnect USB and request a calibrated
sweep. Check the returned frequencies and channels, the LCD reading against
the minimum computed from S11, and the return to HOLD. The earlier
cold-boot and RF results in this section were collected on the 27,512 B build.

**Rocker calibration build, flashed to unit 400.** The 37,500 B application at
`5dd4a16c` has SHA-256
`53adc24e09c81424884a9342ad7799d87bbb30b4b307848647975a793fe4e9fd`.
The image and readback installer are in
`~/nanovna-backups/f072-400/calibration.cDfhz93w/` on Archon.
On 2026-12-11 the operator entered ROM DFU on Archon path `3-5.4`.
Before programming, the full flash matched the preceding panel build's
readback. After programming, the application matched the release binary
byte-for-byte, and all 32,768 bytes across the five slots and configuration
matched the backup. Both full flash reads are in `attempt.XzqIofAq/` under
the calibration run directory. The post-flash read has SHA-256
`972445348916398dea0d0378a2e396b2e7f9a5a8388f2b529a815114bac30e63`.

The linked test drives the three rocker inputs on modeled hardware, collects
S11 and S11 + S21 standards with USB disconnected, saves to empty slots,
checks neighboring flash bytes, reboots, recalls and verifies corrected
traces. The process stack bound is 1,572 of 1,792 B. On hardware, verify
the screen-relative left and right labels, collect the indicated standards,
save to an empty slot and recall it. Use an independently characterized
standard to assess accuracy. [Operating instructions](../../tools/nanovna-serial/README.md#calibrate-using-the-f072-rocker)

**Momentary rocker revision on unit 400, 2026-12-11.** Archon flashed the
38,444 B application from `45bd0ea6` on USB path `3-5.4`. The full pre-flash
read matched the preceding calibration build's recorded readback. After the
write, all application bytes matched the release image (SHA-256
`25d5912bba77a1801aa30de1f12e0d7e664d678c847421d4550da2e22d1f344d`).
All 32,768 bytes holding configuration and five calibration slots matched the
pre-flash read. The full 131,072 B post-flash read has SHA-256
`9e90f012b34df5a7c2486bd987e1b7b8a01817a7a6bd3060deab99e28c00e38a`.
Both reads are in `~/nanovna-backups/f072-400/click-ui.rZtUDhJx/attempt.lOQEs65T/`
on Archon. The linked release passed the held, bouncing and mixed-contact
input checks, failed-standard retry, capture cancellation, and occupied-slot
confirmation. After power-on, Archon recorded 101 finite S11 and S21 points
from 50 kHz to 900 MHz with slot 0 applied on its exact grid. The CSV and
both calibration status replies are in the parent `click-ui.rZtUDhJx/`
directory. The operator subsequently reported that Exit was unreliable.

**Calibration Exit repair.** The linked test reproduces a missed center
click on `45bd0ea6` when both edges arrive between input polls. At
`8be3a9c6` the F072 records the press and release timestamps in the interrupt
handler. The same input trace returns the LCD to HOLD, redraws the previous
SWR and frequency, restores USB access, and preserves the saved slots.

On 2026-12-11 Archon flashed unit 400 on USB path `3-5.4`. The full
pre-flash read matched the preceding momentary rocker readback. All
38,656 application bytes matched the repair image (SHA-256
`ddb9c049a3804ba20f96e53779a4a39977cc19b5d656c20db7e8b1eead77f2a2`).
All 32,768 bytes of configuration and calibration data were unchanged.
The full post-flash read has SHA-256
`feb5408e9c86ce83753819f600ca7102f5a30e8f893119373868a5254b7cecce`.
Both reads are in `~/nanovna-backups/f072-400/exit.f5cq3lv4/attempt.p7VMQDZI/`
on Archon. After a normal boot, USB returned 101 finite S11 and S21
pairs on slot 0 from 50 kHz to 900 MHz without interpolation. The CSV
and status replies are in the parent directory. The operator reported
missed Run, menu and Exit presses on this build. During the failure the
USB calibration status request returned BUSY, consistent with an active
calibration menu.

**Rocker contact bounce.** The linked `8be3a9c6` image lost all three
actions when five transitions arrived before a foreground poll, followed
by a 65 ms hold and a bouncing release. The fifth transition overflowed
the four-entry queue. This reproduces the symptoms. The installed firmware
cannot report the physical contact history.

At `186c88f0` both EXTI and foreground polling sample PA1–3. The same
trace passed Run, menu entry and Exit, including ten repeated menu/Exit
cycles. The linked regression also checks a click with both interrupts
missing. The 39,020 B image was superseded before installation.

**Rocker feedback and navigation.** The combined build `00e3eb71` keeps
the same controls. While a contact is down the LCD marks its position.
A settled release commits one action. An ambiguous press marks multiple
positions in red and leaves the selection alone. Moving from S11 to Exit
redraws the two affected rows. The modeled SPI trace for that move fell
from 183,416 to 31,940 bytes including press feedback. These figures measure bus
traffic. Physical response time remains unmeasured. [LCD example](../../tools/nanovna-serial/rocker.png)

The linked firmware passed ten repetitions of right, left, center, left,
center with simulated switch bounce. Each cycle entered Run, held the
reading, opened calibration, highlighted Exit and returned to HOLD.
The static stack bounds were 1,548 of 1,792 B for the process stack and
380 of 640 B for the interrupt stack.

Archon flashed unit 400 on 2026-12-11 via USB path `3-5.4`. The full
pre-flash read matched the previous Exit repair readback. All 40,224
application bytes matched the release image (SHA-256
`1ffb0e26e2e2e9de11a6a97b69eb449c9e441977216d81d440f1c3d5e6f8f210`).
Every byte beyond the last programmed page was unchanged, including
all 32,768 bytes of configuration and calibration data. The full post-flash
read has SHA-256
`439061fc15abebbb1b6325edc12ef71e1d0d690550d35b2004cb91b2055a9b0e`.
Both reads are in
`~/nanovna-backups/f072-400/feedback.s99paJBk/attempt.zu6iE1iX/` on Archon.

Compare `rocker-status` before and after one physical cycle. Expect click
count changes of 2 left, 2 center and 1 right, with the menu closed and
HOLD displayed.

**Antenna analyzer, 2026-12-12.** Archon's F072 moved to USB port
`3-5.2`. Check topology and the product before each operation. The H4
also reports serial `400` at runtime. DFU on the F072 port reported
`FFFFFFFEFFFF` and 64 pages of 2,048 bytes. Two independent full reads
matched the previous rocker build's post-flash image above.

On owner approval, the F072 received the 49,084 B application from
`242ec594` (SHA-256
`49355bcb4c24d21a29aa3af5839ee512a367f4df3ae844e97cbb6cd749b02225`).
The complete 131,072 B readback matched the application, 68 erased bytes
of page padding and every original byte from offset 49,152 onward.
The 32,768 B region containing five slots and configuration retained SHA-256
`16d85628e8c0bc283b34843a737b8e22e3a59acdfb631fc8c3646182276da0a2`.
The full post-flash SHA-256 is
`94d70cc2f52640e29abccd271886e455034b8c935e6add6a716fd52b6f40acc6`.
The images and logs are in
`~/nanovna-backups/f072-400/antenna.3gelV9pH/` on Archon and proximal.
Both copies passed the SHA-256 manifest check.

After a normal power cycle, the binary client reported `1.2.50-h1` and
slot 0 with calibration enabled. USB sweep 23854 returned finite S11 and
S21 at all 101 expected frequencies from 50 kHz through 900 MHz, with
calibration applied and interpolation off. Rocker status showed HOLD
afterward. The connected RF fixture was not independently confirmed.

The [antenna pages](../../tools/nanovna-serial/README.md#antenna-analyzer-on-the-f072)
were tested using the linked Cortex-M0 model with simulated RF and rocker
input. Physical antenna and coax accuracy remain unqualified.

### 8.5 F072 full `131,072 B` internal-flash restore plan & SWD RTC recovery boundary
Apply the §2.3 boundaries to F072 (`131,072 B` **internal flash only**, `0x08000000..0x0801FFFF`), keeping **emergency internal-flash recovery** unblocked by missing/corrupt RTC sidecars and reporting flash vs RTC outcomes separately: **pre-write abort** leaves flash untouched; **corrupt/mismatched flash archive, `.info`, `.unit`, wrong `unit`/`dfu_serial`/`dfu_port`/`rtc_policy`, wrong `0x08000000 / 64*2048 B / g` layout, or wrong basename/size** aborts before erase/write; under `swd-rtc-bkp`, missing or corrupt `rtc-bkp.bin` / `rtc-cal.bin` emits **`RTC_RECOVERY=pending-or-failed`** and **still executes** the verified `131,072 B` internal-flash restore (`H.bin` `87858bc2...` restores app only, not `0x08018000..` storage):
```bash
set -euo pipefail
[[ -n "${f072_bak_dir:-}" && -n "${f072_bak_name:-}" && "$f072_bak_name" != */* && "$f072_bak_name" != .* ]]
[[ -n "${f072_serial:-}" && -n "${dfu_port:-}" && -n "${dfu_serial:-}" && -n "${rtc_policy:-}" ]]
python3 - "$dfu_port" "$dfu_serial" <<'PY'
import re, subprocess, sys
port, serial = sys.argv[1:3]
out = subprocess.check_output(["dfu-util", "-l"], text=True)
hits = [l for l in out.splitlines() if "[0483:df11]" in l and "alt=0," in l and re.search(rf'path="{re.escape(port)}"', l)]
if len(hits) != 1:
    sys.exit(f"expected 1 alt=0 Internal Flash target on path={port!r}, got {len(hits)}: {hits}")
l = hits[0]
ms = re.search(r'serial="([^"]+)"', l)
mg = re.search(r'name="@Internal Flash\s*/(0x[0-9a-fA-F]+)/(\d+)\*(\d+)([BKM])?([a-g])"', l)
page = int(mg.group(3)) * {"": 1, "B": 1, "K": 1024, "M": 1048576}[mg.group(4) or ""] if mg else -1
if not ms or ms.group(1) != serial or not mg or int(mg.group(1), 16) != 0x08000000 or int(mg.group(2)) != 64 or page != 2048 or mg.group(5) != "g":
    sys.exit(f"refusing restore: want serial={serial!r} 0x08000000 64*2048B g, got {l!r}")
PY
(
  set -euo pipefail
  cd "$f072_bak_dir"
  test -f "$f072_bak_name"
  test -f "$f072_bak_name.sha256"
  test -f "$f072_bak_name.info"
  test -f "$f072_bak_name.unit"
  test "$(wc -c < "$f072_bak_name")" -eq 131072
  sha256sum -- "$f072_bak_name" | cmp - "$f072_bak_name.sha256"
  sha256sum --strict -c "$f072_bak_name.sha256"
  python3 - "$f072_serial" "$dfu_port" "$dfu_serial" "$f072_bak_name" "$rtc_policy" <<'PY'
import hashlib, pathlib, sys
want_u, port, serial, name, want_rtc = sys.argv[1:6]
bak_raw = pathlib.Path(name).read_bytes()
if len(bak_raw) != 131072:
    sys.exit(f"Invalid flash backup byte count: {len(bak_raw)} != 131072")
bak_sha = hashlib.sha256(bak_raw).hexdigest()
sha_line = pathlib.Path(name + ".sha256").read_text()
if sha_line != f"{bak_sha}  {name}\n":
    sys.exit(f"Unexpected .sha256 sidecar contents for {name}")
kv = dict(line.split("=", 1) for line in pathlib.Path(name + ".unit").read_text().splitlines() if "=" in line)
info_raw = pathlib.Path(name + ".info").read_bytes()
info_txt = info_raw.decode("utf-8") if info_raw and b"\x00" not in info_raw else ""
want_ver = kv.get("runtime_version", "")
if not info_txt or any(b in info_txt for b in ("NanoVNA-H 4", "STM32F303", "p:401")) \
   or any(r not in info_txt for r in ("Board: NanoVNA-H", f"Version: {want_ver} [p:101, IF:12k, ADC:192k, Lcd:320x240]", "STM32F072xB")):
    sys.exit("Invalid or wrong-target .info banner in archive")
info_sha = hashlib.sha256(info_raw).hexdigest()
for k, v in [("unit", want_u), ("dfu_port", port), ("dfu_serial", serial), ("geometry_bytes", "131072"),
             ("page_count", "64"), ("page_bytes", "2048"), ("dfu_access", "g"),
             ("backup_name", name), ("backup_sha256", bak_sha),
             ("runtime_info_file", name + ".info"), ("runtime_info_sha256", info_sha), ("rtc_policy", want_rtc)]:
    if kv.get(k) != v:
        sys.exit(f".unit mismatch on {k}: {kv.get(k)!r} != {v!r}")
if want_rtc not in ("swd-rtc-bkp", "f072-flash-only"):
    sys.exit(f"invalid rtc_policy: {want_rtc!r}")
if want_rtc == "f072-flash-only" and (kv.get("rtc_bkp_sha256") != "none" or kv.get("rtc_cal_sha256") != "none"):
    sys.exit("Unexpected SWD entries under f072-flash-only manifest")
PY
)
rtc_evidence_state=$(python3 - "$f072_bak_dir" "$f072_bak_name" "$rtc_policy" <<'PY'
import hashlib, pathlib, sys
bak_dir, name, want_rtc = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
if want_rtc == "f072-flash-only":
    print("flash-only")
    sys.exit(0)
kv = dict(line.split("=", 1) for line in (bak_dir / f"{name}.unit").read_text().splitlines() if "=" in line)
ok = True
for key, fname, nbytes in [("rtc_bkp", "rtc-bkp.bin", 20), ("rtc_cal", "rtc-cal.bin", 8)]:
    p = bak_dir / fname
    try:
        if not p.is_file():
            ok = False; break
        raw = p.read_bytes()
    except OSError as exc:
        print(f"WARNING: unable to read SWD sidecar {fname}: {exc}", file=sys.stderr)
        ok = False; break
    if kv.get(f"{key}_file") != fname or len(raw) != nbytes or kv.get(f"{key}_bytes") != str(nbytes) \
       or kv.get(f"{key}_sha256") != hashlib.sha256(raw).hexdigest():
        ok = False; break
if not ok:
    print("WARNING: SWD RTC evidence unavailable/corrupt; proceeding with emergency internal-flash-only restore", file=sys.stderr)
    print("pending-or-failed")
else:
    print("ok")
PY
)
restore_dir=$(mktemp -d "$f072_bak_dir/restore.XXXXXXXX")
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08000000 -D "$f072_bak_dir/$f072_bak_name"
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08000000:131072 -U "$restore_dir/restored-full.bin"
cmp "$f072_bak_dir/$f072_bak_name" "$restore_dir/restored-full.bin"
echo "INTERNAL_FLASH_RECOVERY=restored"
if [[ "$rtc_policy" == "swd-rtc-bkp" ]]; then
  if [[ "$rtc_evidence_state" == "ok" ]]; then
    echo "RTC_RECOVERY=ready-for-swd-write-and-readback"
  else
    echo "RTC_RECOVERY=pending-or-failed"
  fi
else
  echo "RTC_RECOVERY=flash-only"
fi
# Hold in DFU on cmp mismatch and retry into a fresh $restore_dir (and retry aborted installs only AFTER full restore passes).
# Full SWD path (`rtc_policy == "swd-rtc-bkp"` and `RTC_RECOVERY=ready-for-swd-write-and-readback`; physically UNQUALIFIED offline):
# while halted before boot, enable backup write access (PWR->CR |= PWR_CR_DBP @ 0x40007000; RTC->WPR = 0xCA, 0x53),
# write `rtc-bkp.bin` (20 B -> 0x40002850..0x40002860), set RTC_ISR_INIT (`RTC->ISR @ 0x4000280C`), wait with a bounded loop
# up to `4 * 65536` polls for `RTC->ISR & RTC_ISR_INITF` (`NANOVNA_STM32_F072/rtc_v2.c:54-68`; if INITF times out, abort calendar write
# and keep `RTC_RECOVERY=pending-or-failed`), write `RTC->TR` (`0x40002800`) and `RTC->DR` (`0x40002804`) from `rtc-cal.bin`
# (or elapsed-adjusted wall time anchored to `rtc-cal.bin`), clear INIT, re-lock `RTC->WPR`, and independently read back
# `0x40002850..0x40002860` (`cmp == rtc-bkp.bin`) and `TR`+`DR`. If `RTC_RECOVERY=pending-or-failed`, omit SWD writes and report
# emergency `INTERNAL_FLASH_RECOVERY=restored` separately.
# Only AFTER flash `cmp` (and SWD write/readback when applicable) pass: power cycle OFF/ON (BOOT0 normal / PA2 lever released),
# confirm stock C `version` == `runtime_version`, full `info` == `$f072_bak_name.info`, active LCD, `cal`/`sweep` & storage
# match, AND verify post-stock-boot retained state (`auto_backup_domain_init()` can issue `RCC_BDCR_BDRST` on clock-source
# change and `load_settings()` reads `BKP0R..4R`, `main.c:1225-1250`, `rtc_v2.c:97-119`; re-apply remembered settings and
# `time b 0xYYMMDD 0xHHMMSS` when `f072-flash-only` or `RTC_RECOVERY=pending-or-failed`).
```

### 8.6 Offline re-verification at `ae6f6e50`, 2026-12-10 — **OFFLINE, no hardware**

Lane L10 re-ran the §8.2 offline gate at swarm base `ae6f6e50` (branch
`wt/l10-f072`). No unit was flashed, and no host connected to Archon or to
any hardware. `BOOT_PYTHON` was the Unicorn venv from §8.2
(`$HOME/.cache/nanovna-rust-feasibility/link-probe/venv/bin/python`).

```bash
export BOOT_PYTHON="$HOME/.cache/nanovna-rust-feasibility/link-probe/venv/bin/python"
export CARGO_BUILD_JOBS=3; unset VERSION
systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- ./rust/run check-headless
(cd tools/nanovna-serial && PYTHONPATH=src python3 -B -m unittest discover -s tests -v)
(cd tools/nanovna-serial && PYTHONPATH=src "$BOOT_PYTHON" -B tests/linked_f072.py \
  --elf "$CARGO_TARGET_DIR/thumbv6m-none-eabi/release/nanovna-h" \
  --checks ../../rust/checks --artifacts <scratch-dir>)
```

Observed results (all exit 0; modeled Cortex-M0 emulation plus host tests,
**not** physical USB, RF, or ROM evidence):

- Sizes match the plan exactly (`EMBASSY-PORT-PLAN.md:177`, §8.1):
  flash `27,160 B`, static SRAM with alignment `12,472 B`, `PSP 1,792 B`,
  `MSP 640 B`, `1,464 B` free below the DFU word. The rebuilt `.bin`
  SHA-256 is again `71a94e8c7f975752b97c81806403c1b1d1e7e673a5563d4a410e350e23daf311`
  and the ELF SHA-256 is again `752d0094290b5960d3bc3164896f07c1bede78fd42421be1622c3466e8c5aa54`,
  so `ae6f6e50` reproduces the §8.1 image byte-for-byte.
- Stack bound (`bound.py`, `h-headless.toml`): `PSP 1,140/1,792 B`
  (deepest `1,072`, interruptible `1,072 + 68`), `MSP 380/640 B`,
  `28/28` register calls resolved, `7` jump tables. Stack paint
  `PSP 1,072` / `MSP 280`, observed exception depth `360`.
- Sweeps: `1` point / `1` DATA frame, `9` points / `2` frames, and
  `101` points / `13` frames, each `S11 ≈ 0.500019`, `S21 ≈ 0.249997j`
  (`rust/checks/headless_interop.py:240` `run`).
- Fault recovery: malformed, truncated, CRC, `BUSY (3)`, RF NACK, stalled
  DMA, short write, and USB generation-fence reconnect checks passed
  (`rust/checks/headless_interop.py:87` `wire_checks`,
  `rust/boards/nanovna-h/headless.rs:119`). Reset handed off to the F072
  ROM vector under modeled DFU magic and `PA2` lever press/release.
- Saved-data preservation: saved calibration verified at `2` and `101`
  points (max errors `S11 5.96e-05`, `S21 3.97e-06`); RTC slot-1
  selection, bad-checksum fallback to slot 0, disabled RTC restore, and
  absent RTC backup each preserved all `32,768` storage bytes
  (`rust/checks/headless_interop.py:154`, `:207`).
- Python client: `16/16` unit tests passed (`tools/nanovna-serial/tests/test_serial.py`,
  system `python3`). `linked_f072.py` passed against the release ELF:
  firmware `1.2.50-h1`, `101` points `10–12 MHz`, `8` distinct request
  IDs, and CRC, truncated-COBS, and acquisition-failure controls each
  raised the expected client error.

Nothing in this subsection marks any §8.4 bench row passed. The remaining
physical row uses §8.7. Subsequent measurements are recorded in §8.4.

### 8.7 Repeatable F072 bench runbook

This turns the remaining bench row (`SWARM-PROMPT.md:69`,
`EMBASSY-PORT-PLAN.md:41`) into a copy-paste operator checklist. It was
prepared offline by lane L10. See §8.4 for the physical results and outstanding checks.

#### 8.7.1 Record the unit, write scope and equipment for the checks being run

The owner authorized flashing the F072 on Archon and selected USB-only
recovery. Bind the physical target and image at each write. Record which
checks the available equipment supports:

| # | Item that must be named | Known value / what is missing |
|---|---|---|
| 1 | Physical unit | `NanoVNA-H` (`STM32F072xB`) serial `400` on Archon is the only unit with prior evidence; any other unit needs its serial plus a fresh 8.3 binding and backup |
| 2 | Host and USB path | Archon; serial 400 was on USB path `3-5.4` (8.4) — re-bind on the day, do not assume the path |
| 3 | Headless image digest | `71a94e8c7f975752b97c81806403c1b1d1e7e673a5563d4a410e350e23daf311` (27,160 B; reproduced at `ae6f6e50`, 8.6). See §8.4 for the subsequent 27,512 B image. Verify the candidate digest against its build before programming |
| 4 | Every flash write in the run | Which writes are allowed: (a) none (unit already runs the authorized headless image; non-flash steps only), (b) headless install per 8.3, (c) stock restore per 8.5 for the A/B agreement capture; and which image the unit is left running |
| 5 | Stock image for A/B | The sealed unit backup (`131,072 B`, SHA-256 `5e02e0b5...`, under `~/nanovna-backups/f072-400/headless.Q2273jTj/` on Archon, 8.4) or explicitly the `cb6427c` app-only rollback (`87858bc2...`, 8.1). Record the stock `version` reply (`1.2.50-h1` on serial 400) |
| 6 | RTC policy | `f072-flash-only` (USB-only, as used on Archon) or `swd-rtc-bkp` with an ST-Link physically present (8.3 step 1); the SWD write path is physically unqualified (8.5) |
| 7 | RF load and standards identification | The exact DUT/load on CH0/CH1 for agreement captures, plus identified SMA OSLT/check standards (kit, serials, cable set) if any absolute-accuracy statement is wanted. Agreement (`<= 2e-4`) needs only an unchanged setup; absolute accuracy is separate (`EMBASSY-PORT-PLAN.md:41`) |
| 8 | Calibration state | Active slot prediction from 8.3 (serial 400: slots 0 and 1 valid, slot 0 selected with RTC restore disabled, 8.4) and its calibrated range (`50 kHz..900 MHz` per 8.4 item 1) |
| 9 | Physical actions by a present operator | Power OFF/ON, `PA2` center-lever hold/release, `BOOT0`-to-`VDD` strap (only if the bricked path is in scope), mid-sweep cable pull — none can be done over SSH alone |
| 10 | Host exclusivity | CDC port free of `ModemManager` and other clients for the whole run (8.4 item 2) |

The read-only v1 extension `CAL_STATUS` (0x03, empty payload) returns
0x84 with little-endian fields `<HHIIHHH`: loaded slot (0xffff for none),
calibration status bits, calibration start and stop in Hz, calibration point
count, last scan request ID, and last scan mask. A zero mask means no valid
last acquisition. Mask bits 2–6 select S11 delay, S21 delay, transmission
offset, calibration, and interpolation respectively. Interpolation affects
measurements only when calibration applies. Unknown operations on older images
return device error 1. HELLO and SWEEP keep their existing wire formats.

#### 8.7.2 Setup (once per run; record every value in the run record)

```bash
set -euo pipefail
run_dir="$HOME/nanovna-backups/f072-400/bench-$(date +%F-%H%M%S)"; mkdir -p "$run_dir"
cdc_port="/dev/ttyACM0"            # replace with the bound 0483:5740 port on the day
python3 -m venv "$run_dir/venv"
"$run_dir/venv/bin/python" -m pip install ./tools/nanovna-serial
"$run_dir/venv/bin/nanovna-serial" --port "$cdc_port" version | tee "$run_dir/version.txt"
```
Expected: `version.txt` contains exactly `1.2.50-h1`. Also record
`git rev-parse HEAD`, the on-unit `.bin` digest (8.3 readback), client
version (`pip show nanovna-serial`; `0.2.0` adds S1P and cal-status), unit serial, USB path,
DUT/load description, and predicted active slot. Stop if `lsusb` does
not show exactly one `0483:5740`.

#### 8.7.3 B1 fresh-boot first-point (run FIRST, before any other sweep)

What is known (8.4): the first one-point sweep after installation read
`S21` about `0.00079 + 0.02436j` at 1 MHz; repeated one-point readings
then clustered near zero, consistent with stock and the 101-point
capture. That is a single post-install observation. No fresh-boot
reproduction has been attempted and no cause is attributed. The bench
row does **not** count as passed until this step reproduces the anomaly
(row fails; diagnosis starts) or clears it under the bound below.

For each of 3 cold boots: power OFF, wait at least 10 s, power ON with
`BOOT0` normal, wait for `0483:5740`, then make the 1-point sweep the
first request (no `version` first; `NanoVNA.sweep` issues its own
`HELLO` at `client.py:161`, which is part of the recorded first
traffic). If the run includes a reflash, also capture the very first
sweep after that flash and label it `post-install`, separately from the
3 cold boots. The operator writes the boot index (1, 2, 3) into
`$run_dir/boot-index` before each run of:

```bash
"$run_dir/venv/bin/python" - "$cdc_port" "$run_dir" <<'PY'
import json, statistics, sys
from nanovna_serial import NanoVNA
port, out = sys.argv[1], sys.argv[2]
boot = int(open(f"{out}/boot-index").read())
with NanoVNA.open(port, timeout=10) as dev:
    first = dev.sweep(1_000_000, 1_000_000, 1)[0]
    reps = [dev.sweep(1_000_000, 1_000_000, 1)[0] for _ in range(10)]
    wide_first = dev.sweep(1_000_000, 5_000_000, 101)[0]
med = lambda vals: complex(statistics.median(v.real for v in vals),
                           statistics.median(v.imag for v in vals))
rec = {"boot": boot, "first_s21": [first.s21.real, first.s21.imag],
       "first_s11": [first.s11.real, first.s11.imag],
       "d_s21_vs_median": abs(first.s21 - med([r.s21 for r in reps])),
       "d_s11_vs_median": abs(first.s11 - med([r.s11 for r in reps])),
       "d_s21_vs_101pt_first": abs(first.s21 - wide_first.s21),
       "d_s11_vs_101pt_first": abs(first.s11 - wide_first.s11)}
print(json.dumps(rec, indent=1))
open(f"{out}/first-point-boot{boot}.json", "w").write(json.dumps(rec, indent=1))
PY
```
Pass (cleared): on all 3 cold boots every `d_*` value `<= 2e-4` (the
8.7.6 agreement bound; the anomaly was about `0.024`, roughly 100x the
bound, so this cannot pass by noise). Any boot above the bound
reproduces the anomaly: mark the bench row **not passed**, keep the
JSON records, and stop for diagnosis before claiming any later step
closes the row.

#### 8.7.4 B2 sweep range and invalid arguments

```bash
ns="$run_dir/venv/bin/nanovna-serial --port $cdc_port --timeout 10"
$ns sweep 1000000 5000000 1   > "$run_dir/sweep-1pt.csv"
$ns sweep 1000000 5000000 9   > "$run_dir/sweep-9pt.csv"
$ns sweep 1000000 5000000 101 > "$run_dir/sweep-101pt.csv"
$ns sweep 50000 900000000 101 > "$run_dir/sweep-cal-range.csv"   # calibrated range, 8.4 item 1
$ns sweep 600 600 1           > "$run_dir/sweep-600hz.csv"      # v1 lower bound, 8.1
$ns sweep 2000000000 2000000000 1 > "$run_dir/sweep-2ghz.csv"   # v1 upper bound, 8.1
check_invalid() {
  local code
  if $ns sweep "$@" > "$run_dir/invalid-$3.csv" 2> "$run_dir/invalid-$3.err"; then
    return 1
  else
    code=$?
  fi
  test "$code" = 1 && test ! -s "$run_dir/invalid-$3.csv" && grep -q '^nanovna-serial:' "$run_dir/invalid-$3.err"
}
check_invalid 1000000 5000000 0
check_invalid 1000000 5000000 102
check_invalid 5000000 1000000 9
"$run_dir/venv/bin/python" - "$run_dir" <<'PY'
import csv, math, sys
out = sys.argv[1]
for name, n in [("sweep-1pt",1),("sweep-9pt",9),("sweep-101pt",101),
                ("sweep-cal-range",101),("sweep-600hz",1),("sweep-2ghz",1)]:
    rows = list(csv.reader(open(f"{out}/{name}.csv")))
    assert rows[0] == ["frequency_hz","s11_real","s11_imag","s21_real","s21_imag"], rows[0]
    body = rows[1:]
    assert len(body) == n, (name, len(body))
    vals = [[float(x) for x in r] for r in body]
    assert all(math.isfinite(v) for r in vals for v in r), name
    freqs = [int(r[0]) for r in body]
    assert freqs == sorted(freqs) and len(set(freqs)) == (1 if n == 1 else n), name
    expected = {"sweep-1pt": (1000000,1000000), "sweep-9pt": (1000000,5000000),
                "sweep-101pt": (1000000,5000000), "sweep-cal-range": (50000,900000000),
                "sweep-600hz": (600,600), "sweep-2ghz": (2000000000,2000000000)}
    assert (freqs[0], freqs[-1]) == expected[name], name
    print(name, "ok", freqs[0], freqs[-1])
PY
```
Pass: validator prints `ok` for all six files (header exact per
`__main__.py:29`, row counts exact, all values finite, frequencies
distinct and increasing); the three invalid calls each exit `1` with a
`nanovna-serial:` message on stderr and no partial CSV on stdout
(local validation at `client.py:156-159` or `DeviceError(2)`).

#### 8.7.5 B3 USB disconnect/reopen and interrupted requests

1. **Cable pull mid-sweep.** Start `$ns sweep 50000 900000000 101` and
   pull the USB cable while it runs. Expected: the CLI exits `1` with a
   transport or timeout error and prints **no** partial CSV (a sweep is
   returned only complete, `client.py:169-175`; the client never
   auto-resends, `tools/nanovna-serial/README.md:44-45`). Reconnect,
   wait for `0483:5740`, then `$ns version` prints `1.2.50-h1` and
   `$ns sweep 1000000 5000000 9` returns 9 rows. Pass requires the
   reopen sequence to work with no power cycle; record if a power
   cycle was needed instead (that is a fail for this step, not a pass).
2. **Interrupted request (timeout, then reuse).** With the Python API,
   open with `timeout=0.2`, call `hello()` (expect success), then
   `sweep(50_000, 900_000_000, 101)` and record the exception type.
   Expected: `ResponseTimeout` and no partial result
   (`client.py:41-42`, `242-250`). Close, reopen with `timeout=10`,
   explicitly retry `hello()` on `DeviceError(3)` with 50 ms between attempts
   for up to 10 s, then require a successful 9-point sweep. A host deadline
   can expire while the instrument finishes its original acquisition.
   Record the BUSY count. If the 0.2 s sweep completes
   instead, the interruption was not exercised: repeat with a smaller
   timeout and record the value that actually interrupted.
3. **Pipelined BUSY (raw stream, per 8.4 item 2).** On one raw
   `serial.Serial` (not `NanoVNA`, which serializes on its lock,
   `client.py:86-95`), write `encode(Message.SWEEP, 41001, SWEEP_ARGS.pack(1_000_000, 5_000_000, 101))`
   immediately followed by `encode(Message.HELLO, 41002, b"")` (from
   `nanovna_serial.protocol`), then read and `decode` frames split on
   `b"\0"` for up to 10 s. Pass: a `Frame(kind=0xFF, request_id=41002,
   payload=b"\x03")` arrives (`Error::Busy`, `headless.rs:119`) and
   request 41001 still finishes with `DATA (0x82)` frames plus
   `DONE (0x83)` covering 101 points.

#### 8.7.6 B4 storage preservation and B5 agreement vs stock C (`<= 2e-4`)

Storage preservation is checked around every flash write, not once:
before the first write and after the last write, read the saved-data
area in DFU mode and compare digests. Reuse the sealed 8.3 variables
(`dfu_port`, `dfu_serial`) and the `check_f072_dfu` guard from 8.3
step 3 before each transfer:

```bash
dfu-util -d 0483:df11 -p "$dfu_port" -S "$dfu_serial" -a 0 -s 0x08018000:32768 -U "$run_dir/storage-after.bin"
dd if="$f072_bak_dir/$f072_bak_name" bs=1 skip=$((0x18000)) count=32768 status=none | cmp - "$run_dir/storage-after.bin"
```
Pass: `cmp` silent (all 32,768 saved-data bytes identical), matching
the offline preservation result in 8.6. Any difference fails the row;
do not proceed to restore experiments on the same run.

Agreement A/B on the unchanged setup from 8.7.1 item 7, same unit,
same active slot, no cable or load change between captures:

1. With stock C running (after a 8.5 restore if the run authorized
   one), capture over the stock shell: `scan 1000000 5000000 101 7`
   into `$run_dir/stock-scan.txt` (mask `7` = frequency + S11 + S21
   per `main.c:1745-1747` in this checkout; confirm the mask against
   the unit's actual stock build before trusting column order), plus
   `version`, `info`, `cal`, and `sweep` replies into the run record.
2. Install the authorized headless image per 8.3 step 3 (digest check
   and readbacks included), then
   `$ns sweep 1000000 5000000 101 > "$run_dir/headless-101pt.csv"`.
3. Compare (frequencies must be exactly equal; complex bound per
   `EMBASSY-PORT-PLAN.md:41`):

```bash
"$run_dir/venv/bin/python" - "$run_dir" <<'PY'
import csv, sys
out = sys.argv[1]
stock = []
for line in open(f"{out}/stock-scan.txt"):
    p = line.split()
    if len(p) == 5:
        stock.append((int(p[0]), complex(float(p[1]), float(p[2])),
                      complex(float(p[3]), float(p[4]))))
rows = list(csv.reader(open(f"{out}/headless-101pt.csv")))[1:]
head = [(int(r[0]), complex(float(r[1]), float(r[2])),
         complex(float(r[3]), float(r[4]))) for r in rows]
assert len(stock) == len(head) == 101, (len(stock), len(head))
assert [s[0] for s in stock] == [h[0] for h in head], "frequency grids differ"
d11 = max(abs(s[1] - h[1]) for s, h in zip(stock, head))
d21 = max(abs(s[2] - h[2]) for s, h in zip(stock, head))
print(f"max |dS11| = {d11:.3e}   max |dS21| = {d21:.3e}   bound = 2e-4")
assert d11 <= 2e-4 and d21 <= 2e-4, "agreement bound exceeded"
print("AGREEMENT PASS")
PY
```
Pass: `AGREEMENT PASS` printed. For scale, Archon observed S11
`0.0000454` and S21 `0.0000431` (8.4). Note the stock `%f` text format
(`main.c:1830-1831`) rounds to about 5e-7, far below the bound. This
is an agreement bound only; it says nothing about absolute RF accuracy,
which still needs identified standards (8.4 item 3).

#### 8.7.7 B6 ROM DFU recovery (last; needs the present operator)

Wire v1 has no `reset dfu` (8.4 item 4), so prove both physical paths
and record `dfu-util -l` output for each:

1. **PA2 lever path.** Hold the center lever through power-on, release
   it so `needDFU()` jumps to `0x1FFFC800`
   (`NANOVNA_STM32_F072/board.c:65-82,95-108`). Pass: `0483:df11`
   enumerates and `dfu-util -l` shows one `alt=0` `@Internal Flash`
   at `0x08000000`, `64` pages of `2048 B`, access `g` (the 8.3 check).
2. **BOOT0 path** (only if authorized in 8.7.1 item 9). Strap `BOOT0`
   to `VDD`, power on, expect the same `0483:df11` enumeration, then
   remove the strap.
3. Exit DFU only by physical power OFF/ON (never `:leave`, per the
   8.3 step 3 note on `dfuMANIFEST` state), BOOT0 normal, lever
   released. Pass: `0483:5740` re-enumerates, `$ns version` prints
   `1.2.50-h1`, a 9-point sweep succeeds, and the 8.7.6 storage `cmp`
   still passes.

#### 8.7.8 Close-out

The bench row passes only if B1 cleared on all 3 cold boots, B2, B3
(all three parts), B4, B5, and B6.1 (plus B6.2 if in scope) each met
their stated bounds in one recorded run. File the run record (8.7.2),
all CSV/JSON outputs, `dfu-util -l` logs, both image digests, client
version, active slot, and DUT/load identification under `$run_dir`,
then summarize into 8.4 with date, unit, and digest — following the
2026-12-10 Archon entry format. Until such a run exists, the correct
status remains: offline gate green (8.6), physical row open and
blocked only on the 8.7.1 items.

---

## 9. H4 Embassy M8 bench runbook — **first run 2026-12-12, continued 2026-12-13, partial (see §9.5)**

**Status of this whole section: NOT RUN.** It prepares the eight M8
bench items (`EMBASSY-PORT-PLAN.md:287-302`, items at lines 290-297;
the same list is the hardware-gated tail of `FEASIBILITY.md:1073-1080`)
so a future authorized operator can execute them without redesigning
any procedure. No NanoVNA-H4 unit is available and no flash
authorization exists (`hw-h4-absent`, `hw-rust-write-auth`, line 3
above), so no item below has been run, probed, or passed. Sections
1-6 qualify the **retained** H4 image (`934b1bab...`); this section
qualifies the **Embassy** H4 image (`nanovna-h4-embassy`,
`--features instrument`), which is a different ELF with a different
digest. Never substitute the retained digest, length (`127,448 B`),
or pass claims into an M8 record. Host-side parsers for items 1, 2
and 6 exist today in `rust/checks/m8_bench.py` (offline self-test
only; its live mode exits 2 naming both blockers and can never
report a bench pass).

### 9.1 Authorization prerequisites (all must be named in writing first)

| # | Item that must be named | Known value / what is missing |
|---|---|---|
| 1 | Physical unit | **Missing.** A named `NanoVNA-H4` (`STM32F303xC`) with board label, serial, and inspected PCB revision plus its unbrick entry (`BOOT0` pads or SWD header), per §2.1 item 1. Must not be F072 serial `400`. Blocker: `hw-h4-absent` |
| 2 | Flash authorization | **Missing.** Written owner approval naming the unit in row 1, the exact commit, and the Embassy `.bin` digest minted in §9.2, plus which image the unit is left running. Blocker: `hw-rust-write-auth` |
| 3 | Host and USB path binding | The bench host (Linux; plus the Windows host for item 2) and the physical USB port path, bound per §2.2 on the day: `lsusb -t`, `dfu-util -l` `path="<usb-bus-port>"`, one device only. Runtime `0483:5740`, serial `"400"`, `0483:df11` and `alt=0` cannot identify a unit alone (§2.2). Re-bind on the day; never assume a prior path |
| 4 | Exact Embassy candidate | Commit + `git rev-parse HEAD:rust` tree + the `.bin` SHA-256 and byte length minted by §9.2. The `.bin` must fit the `145,408 B` application window (§1.3). At the M7 flip the linked Embassy image measured `137,968 B` against the `139,584 B` ceiling (`rust/boards/nanovna-h4-embassy/README.md:194,218,221`); re-measure on the day, do not reuse that number as the authorization value |
| 5 | Stock backup and recovery plan | Two matching full `262,144 B` DFU reads with `cmp` and a self-contained `sha256sum --strict -c` manifest outside `~/.cache`, the `RTC->BKP0R..4R` SWD-vs-flash-only decision, and the full restore procedure — all exactly as §2.2 steps 1-3 and §2.3, substituting only the candidate `.bin` path, digest, and length from row 4. No backup exists today because no unit exists |
| 6 | Instruments per item | Item 1: `dfu-util` host only. Item 2: Linux host + Windows host (Device Manager / `pnputil`), CDC port free of `ModemManager` and other clients. Item 3: oscilloscope or logic analyzer on `PB12` WS / `PB13` CK / `PB15` SD (AF5, `rust/boards/nanovna-h4-embassy/src/audio.rs:177,182-184`), sample rate at least 10x the I2S bit clock, with a known asymmetric RF stimulus so S11 and S21 slots are distinguishable. Item 4: scope or logic analyzer with analog rise-time view on `PB8` SCL / `PB9` SDA (§4 table). Item 5: ST-Link on SWD (`PA13`/`PA14`/`GND`/`VTref` sense only, §2.3) for DWT `CYCCNT` readback, plus the load sources (CDC traffic, microSD card, live display). Item 6: same ST-Link for RAM dumps. Item 7: microSD card is not required; internal-flash `save` plus CDC host with a controllable reader. Item 8: identified SMA OSLT kit and check standards with serials, cable set, and torque practice recorded (§3.2); a microSD card holding BMP and TIFF screenshots for the viewer idle |
| 7 | Diagnostic images (item 5) | The production Embassy ELF exposes no missed-half counter or ISR timing output (same limit as §3.3). Item 5 therefore needs a separately built, hashed diagnostic pair or an SWD DWT sampling method whose added cycles/bytes are recorded beside the production digest. **No such diagnostic Embassy image exists today**; building and naming it is part of the authorization, not an operator improvisation |
| 8 | Operator-presence actions | Power OFF/ON, `BOOT0` strap fitting/removal, lever and touch input, cable pulls, SD card insert/eject, scope probe placement. None can be done over SSH alone. Name the present operator for the run |
| 9 | RF acceptance limits (item 8) | Per-band C-vs-Embassy magnitude (dB) and phase (deg) limits or an agreed repeatability procedure, fixed **before** the run. None are agreed today (§3.2 item 3); T02 (`VERIFICATION.md §3.3`) bounds digital arithmetic only and supplies no analog tolerance |
| 10 | Audio latency bound (item 5) | The offline model target is processing + max latency `<= 200 us` against the `250 us` half-buffer period (`FEASIBILITY.md:1049-1058`; period at §3.3). The F072 E2 figure `<= 150 us` is only a proposed H4 target pending lead/owner agreement (§3.3). **Named 2026-12-13: the owner approved `<= 200 us` (max audio ISR entry-to-exit plus max PRIMASK-masked duration, zero missed half-buffers over >= 100,000 blocks) judged on a dedicated diagnostic image (row 7 still to build).** |

### 9.2 Mint the exact Embassy candidate (offline; runnable today)

Run from a clean checkout of the authorized commit. This mints the
digest that §9.1 rows 2 and 4 must name. Capture the digest from the
Cargo output file before copying it, as §1.2 does for the retained
DWARF companion, because an embedded build-time string can change
the whole-ELF digest between builds (§1.2) while `.text` stays
identical; record `.text` too so code identity survives a rebuild.

```bash
set -euo pipefail
export M8_ROOT="$HOME/.cache/build/nanovna-rust-port/h4-m8-bench"
export CARGO_TARGET_DIR="$M8_ROOT/target"
export ARM_GCC_BIN="$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin"
run_dir="$HOME/nanovna-backups/h4-<serial>/m8-$(date +%F-%H%M%S)"
mkdir -p "$M8_ROOT/images" "$run_dir"

./rust/run build-h4-embassy
embassy_elf="$CARGO_TARGET_DIR/thumbv7em-none-eabihf/release/nanovna-h4-embassy"
./rust/checks/size-report "$embassy_elf" "$ARM_GCC_BIN" \
  --package nanovna-h4-embassy --target thumbv7em-none-eabihf \
  --features instrument --linker-kind retained-lld | tee "$run_dir/size-report.txt"

embassy_bin="$M8_ROOT/images/nanovna-h4-embassy.bin"
embassy_text="$M8_ROOT/images/nanovna-h4-embassy.text.bin"
"$ARM_GCC_BIN/arm-none-eabi-objcopy" -O binary "$embassy_elf" "$embassy_bin"
"$ARM_GCC_BIN/arm-none-eabi-objcopy" -O binary --only-section=.text \
  "$embassy_elf" "$embassy_text"
test "$(wc -c < "$embassy_bin")" -le 145408   # application window, §1.3
{
  echo "commit=$(git rev-parse HEAD)"
  echo "rust_tree=$(git rev-parse 'HEAD:rust')"
  sha256sum "$embassy_elf" "$embassy_bin" "$embassy_text"
  wc -c "$embassy_bin"
} | tee "$run_dir/candidate.provenance"
./rust/run check-embassy   # offline gate on this exact ELF; must exit 0
```

Stop conditions: `size-report` flash over `139,584 B` (the M7
ceiling) or `.bin` over `145,408 B`; `check-embassy` non-zero; or
any digest in `candidate.provenance` differing from the digest the
authorization names. Flashing itself then follows §2.3 verbatim
(fresh `mktemp -d` attempt dir, `-p "$dfu_port"` on every transfer,
no `:leave` on uploads, app + `0x08023800..` storage slice readback)
with the retained length `127448` replaced by the minted `.bin`
length and `934b1bab...` replaced by the minted digest. The final
stock restore (§2.3) runs at the end of the bench day or immediately
after any aborted or failed item, as §3.5 requires.

### 9.3 Per-item procedures (plan order; every item NOT RUN today)

Run the items in order. Items 1-2 need only the authorized Embassy
image running; items 5-7 state their extra load and image needs in
place. After any item fails, record the failure, keep its artifact,
and stop for diagnosis before crediting a later item.

#### Item 1 — DFU round-trip `0483:df11` <-> `0483:5740` (plan line 290)

With the Embassy image running on the bound port (§9.1 row 3):

```bash
lsusb -d 0483:5740 | tee "$run_dir/item1-lsusb-runtime.txt"
lsusb -d 0483:5740 -v > "$run_dir/item1-lsusb-runtime-v.txt" 2>/dev/null
python3 -B rust/checks/m8_bench.py parse-lsusb \
  "$run_dir/item1-lsusb-runtime.txt" > "$run_dir/item1-runtime.json"
# on the unit console: reset dfu   (also repeat via CONFIG -> EXPERT -> >DFU)
dfu-util -l | tee "$run_dir/item1-dfu-list.txt"
python3 -B rust/checks/m8_bench.py parse-dfu-list \
  "$run_dir/item1-dfu-list.txt" > "$run_dir/item1-dfu.json"
# operator: power-cycle with BOOT0 normal (never :leave on an upload, §2.3)
lsusb -d 0483:5740 | tee "$run_dir/item1-lsusb-back.txt"
```

Expected: runtime listing shows exactly one `0483:5740`; after
`reset dfu`, `dfu-util -l` shows exactly one `0483:df11` on the
bound `path="$dfu_port"` with `alt=0` and geometry `128` pages of
`2048 B` at `0x08000000`, access `g` (the F303 `256 KiB` layout of
§2.2 step 3 — stop if F072 `64`-page geometry appears); after the
power-cycle, `0483:5740` returns and `info` again reports
`Board: NanoVNA-H 4` (§3.1 item 1). The menu path
(`CONFIG -> EXPERT -> >DFU -> RESET AND ENTER DFU`, §3.1 item 4)
must reach the same DFU listing. Artifacts: the five files above
plus the console transcript of `version` and `info` before and
after. Blocked today on: `hw-h4-absent`, `hw-rust-write-auth`.

#### Item 2 — USB CDC enumeration, Linux + Windows, stalled reader (plan line 291)

Linux half, on the bound host:

```bash
lsusb -d 0483:5740 -v > "$run_dir/item2-linux-descriptors.txt" 2>/dev/null
readlink -f /sys/class/tty/ttyACM*/device/.. | tee "$run_dir/item2-linux-portpath.txt"
```

Confirm the descriptor dump carries VID/PID `0483:5740`, product
`"NanoVNA-H4"`, and the serial the unit is configured for (`"400"`
or the 12-char UID per `USB DEVICE UID`, §3.1 item 1), and that the
shell banner and `info` reply match §3.1 item 1. Descriptor bytes
were proven offline against `usbcfg.c` by the P1 probe; enumeration
on a real host stack is exactly what that proof does not cover
(`FEASIBILITY.md:1000-1010`). Windows half: attach the same unit,
record Device Manager / `pnputil /enum-devices /connected` output
showing the CDC COM port with no driver error, open the COM port in
a terminal, and capture the same `version` / `info` replies. No
repo command exists for the Windows half; the capture is the
operator's transcript plus a Device Manager screenshot.

Stalled-reader case (both hosts where practical, Linux at minimum):
drive sustained output (`capture`, or repeated `data 0`) while the
host does not read, past the `100 ms` console write bound, per
§3.1 item 2 and the deliberate difference at §6 item 1
(`COMPAT.md:20`). Expected: the stalled reply is discarded without
freezing the LCD sweep, later stalled replies drop without waiting,
and draining the port (or a USB suspend/reconfigure) restores
normal replies on the next `info`. A `150 ms` read pause on a
single short reply does not exercise this (§3.1 item 2); record
the actual stall duration used. Artifacts: descriptor dumps from
both hosts, both console transcripts, the stall script or a
verbatim description of how the reader was held, and timestamps
showing discard and recovery. Blocked today on: both blockers,
plus a Windows host at the bench.

#### Item 3 — I2S2 capture resolving `PCMSYNC` and channel/phase (plan line 292)

Probe `PB12` (WS), `PB13` (CK), `PB15` (SD) and ground at the codec
or test points the PCB revision exposes; record the probe points
used. The Embassy driver writes `SPI2->I2SCFGR = 0x0DB0` with the
`PCMSYNC` bit set, byte-identical to C
(`rust/boards/nanovna-h4-embassy/src/audio.rs:76-80,173`;
`NANOVNA_STM32_F303/i2s.c:57-63`), but C's comment says "Short
sync" while the set bit selects long sync, and the HAL's
`PcmShortSync` would write the bit clear (`FEASIBILITY.md:785-790`).
Only the wire settles which sync the TLV320AIC3204 actually frames
against and which slot carries S11 vs S21, because channel/phase
association depends on that bit and on DMA start alignment
(`FEASIBILITY.md:790-792`).

Capture procedure: (1) with the unit sweeping a stimulus that makes
the two receiver channels clearly unequal (for example CH1
terminated, CH0 open), record at least several full WS periods at
the running IF offset; (2) measure WS pulse width in CK cycles
(short sync: one CK; long sync: half a frame) and the SD bit
alignment against the WS edge; (3) correlate the slot order with
the unequal stimulus and with `dump 0` / `dump 1` output (§3.2
item 1) to name which slot is S11 and which is S21 and whether the
phase relation matches the stock C capture taken under the same
setup. Take the stock C capture first while stock still runs
(§2.2), then the Embassy capture after flashing, same probes and
stimulus. Expected: Embassy and C waveforms agree in WS width, bit
alignment, and slot association; any difference is an item failure,
not a tuning note, because the register value is already identical.
Artifacts: analyzer/scope capture files (native format plus a
decoded CSV or screenshot) for C and Embassy, the stimulus
description, the `dump` transcripts, and a one-line verdict naming
the sync type observed. Blocked today on: both blockers, plus the
analyzer and probe access on a real PCB (owner-stated 2026-12-13:
no oscilloscope or logic analyzer is available at the bench).

#### Item 4 — I2C1 timing capture `0x01545064` -> `0x00AA2841` (plan line 293)

Probe `PB8` SCL / `PB9` SDA. The Embassy driver loads the init
timing `0x01545064` and then the working timing `0x00AA2841`
(900 kHz class), asserted in source
(`rust/boards/nanovna-h4-embassy/src/i2c.rs:93-99`); the init value
overflows the 4-bit `SCLDEL`/`SDADEL` fields, so its electrical
effect cannot be derived from the register value alone
(`tests/reference-c-h4-4837afc/README.md:51,66`). Offline,
`h4_i2c.py --embassy` already proves the transfer semantics
(`rust/run check-embassy`); this item proves the wire.

Capture procedure: (1) trigger on the first I2C1 activity after
reset (Si5351 `0x60` / codec `0x18` init traffic) and record SCL
period, SCL low/high times, SDA setup/hold against SCL, and rise
times; (2) record the same measurements on steady-state traffic
after the working timing loads (any sweep retune generates Si5351
writes); (3) repeat both on stock C under the same probe setup.
Expected: Embassy and C agree on SCL rate and edge placement
within the analyzer's resolution in both phases, ACKs complete
with no clock-stretch timeouts, and the init-phase waveform —
whatever the overflowed fields produce electrically — matches C,
because both write the same register values. A rate or rise-time
mismatch fails the item. Artifacts: capture files for init phase
and steady state on both firmwares, a measurements table (SCL
period, tLOW, tHIGH, rise times), and the decoded device addresses
seen. Blocked today on: both blockers, plus the analyzer
(owner-stated 2026-12-13: no oscilloscope or logic analyzer is
available at the bench).

#### Item 5 — DWT audio latency, max `PRIMASK`, >=100k blocks zero-missed (plan line 294)

This item cannot run on the production ELF alone, and no repo
command measures it today: §9.1 row 7 requires the named diagnostic
image (or SWD DWT method) first, with its own digest recorded in
`candidate.provenance` beside the production digest, because
external pin observation cannot count serviced halves or ISR
duration (§3.3, §4 table). Offline, `audio_p5.py` bounds the
modeled path only and names real DWT timing NOT-RUN
(`FEASIBILITY.md:1049-1058`).

Procedure once the diagnostic image exists: (1) take its counter
and max-register addresses from its own ELF symbols
(`arm-none-eabi-nm` on the diagnostic ELF; record them in the run
record — do not reuse addresses from any other build); (2) run the
load combination: continuous foreground sweep at `401` points,
live `480x320` display updates, CDC polling (`data` / `info` /
`refresh on`), and microSD saves in rotation, as §3.3 specifies,
for at least `100,000` audio half-buffers (at the `250 us` nominal
period that is at least 25 s of uninterrupted acquisition per
configuration; run minutes, not seconds, and record the count
actually reached); (3) without resetting, read the diagnostic
counters over SWD (ST-Link per §9.1 row 6; `openocd` `mdw` at the
recorded addresses, or the method the diagnostic image documents);
(4) repeat the worst cells of the §3.3 48-cell divider/offset
matrix (`bandwidth 0|1|3|11|39|131` by `offset 4000..32000`) if
the authorization names the full matrix for this item.

Expected: missed half-buffers `0` over the whole run; maximum
audio ISR entry-to-exit time and maximum `PRIMASK`-masked duration
together inside the bound named at §9.1 row 10 (`<= 200 us` modeled
target against the `250 us` period, `FEASIBILITY.md:1056-1058`),
reported in `us` at the recorded core clock with the diagnostic
overhead stated. Any missed half, or a counter that cannot be read
without a reset, fails the item; an uninstrumented production-only
run must be recorded as **unmeasured**, never as a pass (§3.3).
Artifacts: diagnostic ELF digest and symbol addresses, the raw
counter readbacks, the load script/transcript proving USB + SD +
display load overlapped the counting window, and the computed
maxima table. Blocked today on: both blockers. The §9.1 row 7
diagnostic image now exists (board `diagnostic` cargo feature;
board README "Diagnostic image (M8 items 5-6)") and its
documented readback method is console self-report via `latdbg`
(owner-approved 2026-12-13, because no ST-Link exists at the
bench), judged against the §9.1 row 10 bound as named there;
SWD readback remains an acceptable alternative where a probe
exists. The item is still NOT RUN: flashing the diagnostic
image needs its own named authorization and provenance beside
the production digest.

#### Item 6 — Stack paint high-water after soak + CCM readback (plan line 295)

The Embassy image has one MSP stack at the bottom of SRAM, not the
retained PSP/MSP pair: `__pre_init` paints `[__stack_base__, SP)`
with `0x55555555` and zeroes CCM before any stack use
(`rust/boards/nanovna-h4-embassy/src/lib.rs:103-130`), the stack
size comes from `__stack_size__` in the linker script
(`link_f303.x:63-65`, `0xe18` = `3,608 B` as committed; read the
placed symbols from the day's ELF, do not trust this number), and
CCM `0x10000000..0x10001FFF` holds `GRAPH` alone (`8,062 B`,
`src/lib.rs:55-64`; `link_f303.x:151-170`). Offline, `bound.py`
inside `rust/run check-embassy` already bounds this stack
(`3,352 B` bound in the `3,608 B` placed stack at the M7 flip,
board README M7 record); this item observes the real paint.

```bash
"$ARM_GCC_BIN/arm-none-eabi-nm" "$embassy_elf" | \
  grep -E '__stack_base__|__stack_end__|__ccmram_(start|end|graph_end)__' \
  | tee "$run_dir/item6-symbols.txt"
# after the soak below, halt over SWD WITHOUT reset and dump both regions
# (openocd dump_image stack.bin <__stack_base__> <size>; same for
# 0x10000000 length 8192), then:
python3 -B rust/checks/m8_bench.py stack-paint \
  "$run_dir/item6-stack.bin" 0x20000000 > "$run_dir/item6-stack.json"
sha256sum "$run_dir/item6-stack.bin" "$run_dir/item6-ccm.bin" \
  | tee "$run_dir/item6-dumps.sha256"
```

Soak first: reproduce the item 5 load (continuous `401`-point
sweep, display refresh, CDC traffic including a `capture`, SD
saves, a modal dialog open/close) for at least the item 5 counting
window, then halt and dump. A reset before the dump repaints the
stack and voids the item. Expected: `paint_exhausted` is `false`
and `used_bytes` does not exceed the `bound.py` bound recorded by
that day's `check-embassy` run for this ELF; report the exact
unused tail. CCM readback: while halted, write a test pattern into
the spare CCM tail between `__ccmram_graph_end__` and
`0x10002000` only (never into `GRAPH` itself while the app state
matters), read it back byte-identical, restore zeros, resume, and
confirm the display still updates (the running proof that `GRAPH`
in CCM is CPU-readable/writable; no DMA master reaches CCM,
`link_f303.x:29`). Two CCM dumps around a screen change should
differ only where plot content changed. Artifacts: symbol listing,
both raw dumps with digests, the `stack-paint` JSON, the SWD
session log, and the soak transcript. Blocked today on: both
blockers. No ST-Link exists at the bench (owner-stated
2026-12-13); the diagnostic image named under item 5 now
exists, and its documented readback method for this item is
console self-report (owner-approved 2026-12-13): the `latdbg`
synopsis for the paint and CCM-tail figures, and `latdbg dump`
hex streams rebuilt into the same binary dump files for
`m8_bench.py stack-paint` (board README "Diagnostic image (M8
items 5-6)"). The SWD procedure above remains valid where a
probe exists. The item is still NOT RUN.

#### Item 7 — Save-while-sweeping flash-erase stall vs the 100 ms USB contract (plan line 296)

Single-bank flash erase stalls instruction fetch for every context
while a `save` erases its pages, and how that multi-page stall
interacts with the `100 ms` USB stall contract is the open
hardware question (`FEASIBILITY.md:473-479,496-499`). Use one
scratch slot named in the authorization (§9.1 row 2); the storage
layout and slot addresses are at §1.3.

Procedure: (1) start a continuous `401`-point sweep with the
display live; (2) over CDC, start a large reply (`capture`), hold
the host reader as in item 2 so the `100 ms` bound is engaged,
then issue `save <scratch>` and `saveconfig` in that state,
timestamping every host-side send and receive; (3) release the
reader, then require: the next `info` replies normally, `data 0`
returns `401` finite pairs (§3.2 item 1), the saved slot recalls
cleanly, and a DFU readback of `0x08023800..0x08040000` (fresh
attempt dir, §2.3) differs from the pre-run storage slice only in
the scratch slot and config pages (magic and checksums per §3.5
item 1); (4) repeat with the reader flowing normally. Expected:
no hang in either variant; during the stall the reply-discard
behavior of §6 item 1 still holds (discard, do not wedge), the
sweep and audio path recover after the erase (the dma-recovery
behavior §3.3 models), and the measured erase stall duration is
recorded against the `100 ms` bound either way — a stall longer
than `100 ms` is a measured finding to record, and it fails the
item only if it also wedges the console, loses the save, or
corrupts post-save sweep data. Artifacts: timestamped transcripts
of both variants, the pre/post storage slices with digests and
their byte-diff summary, and the post-save `data 0` capture.
Blocked today on: both blockers. No repo command drives this
today; the transcript discipline above is the procedure.

#### Item 8 — OSLT accuracy vs stock C + 10-minute viewer idle (plan line 297)

Follow §3.2 items 1-3 exactly, substituting the Embassy image for
the retained Rust image: same unit, reference plane, cables and
torque; calibrate stock C first (identified by the §2.2/§2.3
prefix check) and Embassy after, across the same bands including
the harmonic threshold; measure the independent check standards
with repeated connections. Expected: `cal` reports
`load isoln Es Er Et cal'ed` on both (§3.2 item 2), and calibrated
`|S11|`, `|S21|`, and S21 phase-vs-delay agree inside the per-band
limits named before the run (§9.1 row 9). **Today no limits are
agreed, so this item cannot pass even with hardware in hand until
row 9 is filled**; T02 digital bounds must not be presented as RF
tolerances (§3.2 item 3). Viewer idle: from the SD browser open a
BMP screenshot and leave the viewer untouched for 10 minutes,
then a TIFF for 10 minutes, each once with and once without CDC
traffic during the wait (`COMPAT.md:38`); expected: the viewer is
still responsive at the end of every wait (lever/touch exits
cleanly, console replies during the with-traffic waits), because
the pinned C hang at about 2 minutes in this loop is the failure
being excluded. Artifacts: both firmwares' calibration state
transcripts, the per-band capture sets (`scan`/`data` plus saved
`.cal` identifiers), the check-standard results table against the
named limits, standard/kit serials, and a viewer timing log
(open time, traffic sent, exit time per wait). Blocked today on:
both blockers, plus the §9.1 row 9 limits and identified OSLT
standards at the bench.

### 9.4 M9 readiness note — prepared, explicitly gated

M9 (`EMBASSY-PORT-PLAN.md:304-312`) starts only after **all eight**
items above pass in one recorded run **and** the full offline gate
list passes (plan line 302: `tests/reference-c/run.sh check`,
`tests/reference-c-h4-4837afc/run.sh check`, `tests/host/run.sh`,
`tests/sim-models/check.sh`, `tests/target-emu/run`,
`tests/host-sim/run check`, `rust/run check-embassy`), with the
results recorded in `MATRIX.md` hardware cells and `INDEX.md`
(plan lines 299-302). Nothing in this note authorizes starting
any step early; the retained backend stays the shipping fallback
until then (plan lines 27, 182-184). When the gate clears, M9
takes these steps in this order:

1. **Record, then tag.** Land the M8 results (this section's
   results summary, `MATRIX.md` hardware cells, `INDEX.md`), then
   tag the final commit on which the retained backend is still
   intact and both gates are green (`rust/run check` and
   `rust/run check-embassy`). Record the tag name and commit in
   `INDEX.md`. The tag is the retained fallback's last known-good
   point; make it before any deletion commit.
2. **Remove H4 retained dependencies only.** Delete the H4 use of
   the retained board code and linker; update `rust/boards/build.rs`,
   `rust/.cargo/config.toml`, and `rust/run` for the surviving
   paths (plan line 310). Keep every shared build script, source
   file, and linker path the F072 headless build still needs
   (plan line 307) — when in doubt, the clean-target proof in
   step 4 decides, not judgement at deletion time.
3. **Preserve both `c-baseline` modes.** No-argument mode keeps
   supplying pinned `FatFs/ff.c` + `ffunicode.c` to the production
   H4 build; the `chibios` argument keeps unpacking the RTOS for
   the headless F072 build and reference oracles (plan line 308).
   Deleting either mode is out of M9 scope.
4. **Clean-target F072 headless rebuild proof.** From empty
   `NANOVNA_C_BASELINE_CACHE` and a fresh `CARGO_TARGET_DIR` on
   SSD3, run `./rust/run check-headless` and confirm the headless
   ELF still builds and gates exactly as §8.2 records. This runs
   after the H4 retirement edits, so it proves the shared pieces
   survived.
5. **Clean Embassy H4 rebuild + provenance.** With the same empty
   caches, build the Embassy H4 instrument and verify the release
   link map contains FatFs with zero ChibiOS or retained board
   objects (plan line 312; `rust/checks/embassy-provenance.py`
   inside `check-embassy` is the existing judge).
6. **Full offline suite after retirement.** `rust/run check` (or
   its post-retirement successor sequence), `rust/checks/c-source-guard`,
   and `rust/checks/matrix` all pass on the retirement commit
   (plan line 312), and the port docs (`ARCHITECTURE.md`,
   `DECISION.md`, `MATRIX.md`, `INDEX.md`, the board README)
   are updated in the same change set so no doc still describes
   the retained H4 path as buildable.

### 9.5 Close-out condition for this section

Until a run under §9.1 exists, the correct status of every item
above is **NOT RUN — blocked on `hw-h4-absent` and
`hw-rust-write-auth`** (items 5 and 8 additionally on §9.1 rows 7,
9 and 10). Offline evidence (`rust/run check-embassy`,
`m8_bench.py --self-test`, the §1.4 preflight) must never be
recorded as an M8 bench result, and no `MATRIX.md` hardware cell
moves on the basis of this section. When a run completes, replace
this status with the run record: date, unit serial, both image
digests (stock backup and Embassy candidate), per-item artifacts
under `$run_dir`, and per-item pass/fail against the bounds named
in §9.1 — following the §8.4 entry format.

**First authorized run, 2026-12-12 (partial; items 3, 4, 5, 6, 8
and the Windows half of item 2 remain NOT RUN).** Unit: the
NanoVNA-H4 (`STM32F303xC`, stock `1.2.50 [p:401, IF:12k,
ADC:384k, Lcd:480x320]`, build 2026-05-16) bound on Archon USB
path `3-5.4`, ROM DFU serial `2065375B2035`, runtime serial
`"400"`. The F072 unit 400 was also attached on path `3-5.2`;
every transfer was bound with `-p 3-5.4`. Stock backup:
`~/nanovna-backups/h4-400/stock.GPKaxkhJ/` on Archon (two
matching 262,144 B reads, `sha256sum --strict` manifest OK,
slot0 calibration valid 50 kHz–900 MHz, other slots and config
blank). Run artifacts:
`~/nanovna-backups/h4-400/m8-2026-12-12-030658/` on Archon.
Owner authorized each flash by named digest and left the unit
running the Embassy image. No SWD was attached, so recovery
scope is the flash-only boundary of §2.3 (no `rtc-bkp.bin`).

- **Candidate v1** (`a9602d5c`, 137,968 B, `.bin` SHA-256
  `2e8f109a…`): flashed with app and storage readback verified.
  It enumerated with byte-exact descriptors but never answered
  the console and the screen stayed blank: `Analog::new` hung
  in the unbounded ADC calibration poll before panel init
  (Embassy RCC left the F3 ADC in synchronous AHB clock mode
  with no async kernel clock prescaler; C calibrates on the
  PLL/2 async kernel clock). DFU re-entry used the jog-hold
  hardware path, because the hung image has no console.
- **Candidate v2** (`68fd798f`, 138,208 B, `.bin` SHA-256
  `30e535c0…`, the image now running): bounded ADC/flash polls
  plus calibration on the async kernel clock. Flashed with app
  and storage readback verified against the stock backup.
  First boot: `version` → `1.2.50-h1`, `info` → `Board:
  NanoVNA-H 4`, stock sweep settings and slot0 calibration
  retained, `vbat` 4059 mV. **Item 1 (console path): PASS** —
  Embassy `reset dfu` reached `0483:df11` on the bound path
  with F303 geometry, DfuSe leave returned to runtime, and
  the console answered again; hardware jog-hold entry also
  worked twice. The menu tap path was attempted but the
  modal DFU screen wedged the stock console before entry;
  its tap entry is not credited. **Item 2 (Linux half):
  PASS** — live descriptors byte-exact from sysfs, and a 3 s
  held reader during `capture` discarded the stalled reply
  and recovered on `info`/`version` with no freeze. Windows
  half NOT RUN. Acquisition on silicon: `scan` returned real
  S11/S21, `dump 0` returned live ADC samples, foreground
  sweep produces a changing 101-point trace about 5 s after
  `resume` (before the first trace, `data 0` reports `Trace
  unavailable`), and `capture` returned a non-empty
  framebuffer. The owner confirms the live sweep screen is
  visible on the unit under v2 (2026-12-12), so the panel,
  backlight DAC, and draw path all work on silicon; a code
  review note for the next image: the Embassy board never
  configures PA15 `LCD_RESET` as an output (`gpio.rs` only
  writes BSRR through `Pin::set_high`), unlike the retained
  static pin table (`board.h:149` output). The panel still
  initializes because the pin's reset state leaves RSTB
  inactive and the init sequence begins with `SWRESET`;
  driving the pin properly is a robustness fix, not a bench
  blocker. **Item 7 (partial):** `save 6` while sweeping
  returned cleanly and sweeps continued; the erase-stall
  timing itself was not instrumented. `sd_list` reported
  `err: no card` (no card inserted). Items 3, 4, 5, 6, 8
  remain NOT RUN on their §9.1 instruments and bounds; M8 is
  therefore **not passed**, and M9 stays gated.

**Continuation run, 2026-12-13 (warm-boot defect closed; items
3, 4, 5, 6, 8 and the Windows half of item 2 remain NOT RUN).**
Same unit, path, backup, and run directory as the 2026-12-12
record. The v2 image's open defect — acquisition broken after
warm resets (SDA held low, every I2C transfer timing out)
while true power cycles worked — was chased through
diagnostic candidates v3–v7 (pin-mode audit, bus clear, codec
power-down prefix, `rfdbg` register dumps, unconditional
9-clock clear plus RCC reset pulse), none of which cured it;
restored stock 1.2.50 then swept cleanly cold and across
three warm console resets (max ~0.0036), clearing the
hardware. Root cause: Embassy `BoardClock::start` wrote TIM2
PSC/ARR but never generated the update event (`EGR = UG`,
ChibiOS `hal_st_lld.c:285`), so the shadowed prescaler kept
its reset value and TIM2 CNT ran at the undivided 72 MHz
until the first overflow ~59.7 s after each reset. Every
TIM2 deadline fired 720x early in that window (the 20 ms I2C
phase deadline was really 28 us), aborting the first bulk
Si5351 write mid-byte and leaving the slave holding SDA;
retries inside the window re-wedged it, which is why bus
recovery appeared ineffective and why long-idle boots looked
healthy.

- **Candidate v8** (`435a2a6b`, 139,568 B, `.bin` SHA-256
  `3a4c3c0b…`, owner-authorized by digest; jog-hold flash,
  `flash8.sh` in the run directory; app readback matched the
  authorized digest and storage was byte-identical before
  and after): one added write, `TIM2_EGR = UG`. Proof on the
  unit (load on port 1, `scan 1000000 5000000 11 7`):
  DFU-leave boot max 0.00362; three warm `reset` cycles each
  scanned ~1 s after the reset command, max
  0.00365/0.00365/0.00364; true cold power-switch cycle max
  0.00366 with the live sweep screen confirmed by the owner;
  all cycles 11/11 points. `rfdbg` on the warm-booted image:
  `f=0 e=-`, SDA idle-high, synth and codec registers live.
  New operator results on v8, owner at the unit: **touch
  PASS**, **lever (jog) PASS**, **SD PASS** — `sd_list`
  mounted and listed the card, `sd_read TEST1.S1P` returned
  the complete staged file, and an owner UI save (`111.s1p`,
  3,763 B) read back as a valid 101-row S1P over
  50 kHz–900 MHz. The `rfdbg` diagnostic is removed now that
  the diagnosis is complete (see COMPAT.md history); the
  removal re-pins the flash size, and the resulting image
  needs a fresh named authorization before it replaces v8
  on the unit. Items 3, 4, 5, 6, 8 and the Windows half of
  item 2 remain NOT RUN on their §9.1 instruments and
  bounds; M8 is therefore still **not passed**, and M9 stays
  gated. The unit is left running v8 per the owner's choice.

**Same-day follow-up, 2026-12-13 (v9 cleaned image; item 7
PASS in full).** With the diagnosis complete, the temporary
`rfdbg` command was removed (`109cf186`; its COMPAT.md row
deleted, the warm-reset row's rationale corrected to the
TIM2 root cause; linked flash re-measured 138,648 B,
headroom 936 B under the 139,584 B ceiling).

- **Candidate v9** (`f85ba9a6`, 138,648 B, `.bin` SHA-256
  `eb28a02b…`, owner-authorized by digest; console-DFU
  flash, `flash9.sh`; app readback matched the authorized
  digest, storage byte-identical before and after):
  acquisition re-proved on the final image — `rfdbg` now
  answers as an unknown command, DFU-leave scan max
  0.00365, two warm `reset` cycles scanned ~1 s after the
  reset command max 0.00364/0.00364, all 11/11 points
  (one host-side short parse repeated clean at 11/11).
- **Item 7 in full (scratch slot 6, owner-named):** with a
  401-point foreground sweep live, holding the host reader
  3 s through `capture`, then `save 6` + `saveconfig`
  still unread, discarded the stalled reply without
  wedging (6,281 B drained on release); `info` then
  answered normally, `data 0` returned 401 finite pairs,
  and slot 6 recalled cleanly with 401 pairs after. With
  the reader flowing, host-observed reply latencies were
  1,202 ms for `save 6` (full 16 KiB slot erase+write,
  scheduling included) and 201 ms for `saveconfig` — past
  the 100 ms bound, recorded here as the item's measured
  finding; per the item text it does not fail the item,
  because nothing wedged, the save persisted, and
  post-save sweep data stayed valid (stock erase latency
  was not measured). DFU readback of
  `0x08023800..0x08040000` against the pre-run slice:
  16,340 B differ, all inside slot 6 (`98304..114555`)
  and the config pages (`114688..114803`), zero in slots
  0–5 (`item7.py`, `item7.log`, `item7.9A6buUwS/` in the
  run directory). **Item 7: PASS.**

Items 3, 4, 5, 6, 8 and the Windows half of item 2 remain
NOT RUN. The owner has approved an item-5 diagnostic image
judged at the now-named §9.1 row 10 bound (`<= 200 us`) and
item-8 limits derived from stock repeatability runs; both
still need execution (and items 3, 4, 6 their bench
instruments). M8 is therefore still **not passed**, and M9
stays gated. The unit is left running v9.

**Same-day follow-up, 2026-12-13 (items 5 and 6 PASS on the
diagnostic image; unit restored to v9).** Diagnostic image:
master `a361087e`, 140,568 B, `.bin` SHA-256 `4f5189d8…`,
owner-authorized by digest for console self-report (no
ST-Link or analyzer exists at the bench, owner-stated;
items 3 and 4 remain NOT RUN on that blocker). Flashed
app-only with readback (`flashdiag.sh`), storage
byte-identical before and after; after the runs the staged
v9 file (`eb28a02b…`) was reflashed with readback and a
clean scan, so the unit ends on production. Artifacts:
`item56.8sh7A0FK/`, `item56.log`, `item56-salvage.log`,
`item56-mini3.log` in the run directory.

- **Item 5 (DWT audio latency; bound §9.1 row 10
  `<= 200 us`, zero missed over >= 100,000 halves): PASS
  with a named measurement caveat.** Long soak (401-point
  foreground sweep, live display, CDC `data 0`/`info`/
  `capture` polling, SD reads in rotation): 895,506
  counted halves, `lost=0`, `isr_max_us=57`. Closing
  window under the full named load (the same, plus two
  owner touchscreen S1P saves, `YYY.s1p` and `GFD.s1p`,
  and menu interaction inside the counting window):
  368,597 halves, `lost=0`, `isr_max_us=57`. The audio
  DMA runs continuously at ~4.0–4.3k halves/s (the
  250 us period), measured 4,080/s even with the sweep
  paused, so the counter is a true serviced-half count;
  total across windows > 1.26M halves, zero lost.
  `gap_max_us` (785–812) is not in-service deferral: it
  spans audio stop/start boundaries (`BoardAudio::start`
  re-runs per sweep session and re-zeroes CYCCNT), proved
  by `lost=0` — an 812 us in-service deferral would
  overrun the ping-pong buffer and set the loss latch.
  `mask_max_us` covers only the board-owned
  `wait_for_interrupt` setup site (sub-us, reads 0);
  Embassy executor and critical-section masking are not
  directly instrumented (the board README states this)
  and are bounded indirectly: with a 57 us ISR and zero
  lost halves under the full load, no masking-plus-deferral
  event exceeded the remaining ~193 us of any half period
  in > 1.26M opportunities. Judged PASS on the item's hard
  requirements, with the direct-PRIMASK gap recorded, not
  papered over.
- **Item 6 (stack paint + CCM; self-report method
  owner-approved 2026-12-13 in place of SWD): PASS.**
  Post-soak paint by firmware self-scan and by offline
  `m8_bench.py stack-paint` on the streamed raw dump
  agree exactly: soak state 2,376 B used / 1,232 B
  unused; after the modal save dialogs 2,472 B used /
  1,136 B unused; `paint_exhausted=false` both times.
  Static bound for the diagnostic ELF (`bound.py`,
  full-DWARF pair): 3,368 B of the placed 3,608 B, the 4
  unresolved register calls all inside the
  diagnostic-only `latdbg` paths; measured paint is
  inside that bound and inside the production bound
  (3,344 B). CCM: spare-tail pattern test `ccm_tail=ok`
  (writes only `[__ccmram_graph_end__, 0x10002000)`,
  zeros restored); two streamed 8 KiB CCM dumps around
  a span change differ in 895 B, all inside the GRAPH
  plot area, and the display kept updating throughout.
  Limits vs the written SWD method: dumps are
  firmware-streamed (the dump path's own frames are
  inside the measured paint, a stated overhead) and no
  external halt froze the CPU; accepted under the
  owner-approved method substitution.

Items 3, 4 (no analyzer), 8 (kit session with
repeatability-derived limits still to run), and the
Windows half of item 2 remain NOT RUN. M8 is therefore
still **not passed**, and M9 stays gated. The unit is
left running v9.
