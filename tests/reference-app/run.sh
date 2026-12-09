#!/usr/bin/env bash
# Whole-application C host oracle (T12a), slice 1: the F072 application.
#
#   run.sh build                       static checks, then refapp at O0, O2 and san
#   run.sh run VARIANT SCENARIO OUTDIR one scenario with one build (O0, O2 or san)
#   run.sh check                       build; S1 at O2 twice, O0 and san; compare all
#                                      outputs, compare with expected/; negative
#                                      controls; ARM comparison of each patch
#   run.sh arm                         only the ARM comparison of each patch
#
# Firmware C comes only from the pinned copy that rust/checks/c-baseline prints.
# Build output goes to ~/.cache/build/nanovna-rust-port/reference-app/<worktree>
# (REFAPP_BUILD names another directory; never under /tmp).
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
top=$(git -C "$here" rev-parse --show-toplevel)
die() { echo "run.sh: $*" >&2; exit 1; }
say() { echo "run.sh: $*"; }

base=$("$top/rust/checks/c-baseline")
REV=cb6427c9c20002ebe26efd55808e50daee837bce
[ "$(basename "$base")" = "$REV" ] || die "the pinned copy is not $REV: $base"
VERSION_STR=1.2.50-37-gcb6427c
export SOURCE_DATE_EPOCH=1796754994 LC_ALL=C TZ=UTC
B=$(realpath -m -- "${REFAPP_BUILD:-$HOME/.cache/build/nanovna-rust-port/reference-app/$(basename "$top")}")
for t in /tmp /var/tmp; do case "$B/" in "$(realpath -m $t)"/*) die "the build must not be under $t" ;; esac; done
PY=(python3 -I -B "$here/tools/checks.py")
TIMEOUT=${REFAPP_TIMEOUT:-120}
ARM_BIN=${REFAPP_ARM_BIN:-$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin}
ARM_GCC_VERSION='arm-none-eabi-gcc (GNU Tools for Arm Embedded Processors 8-2018-q4-major) 8.2.1 20181213 (release) [gcc-8-branch revision 267074]'
CHIBIOS_7Z_SHA256=11eb00d15bc69f29e3f17f1053dc4bb5801ab031656f3e614a07e3d2d0dc21cb

# The translation units the device build compiles for F072 (Makefile CSRC),
# except usbcfg.c and hardware.c, which glue/app.c replaces, and ChibiOS, which
# shim/ and glue/ replace. main.c is compiled inside glue/app.c. make takes
# chprintf.c and numfont16x22.c from the top directory (it looks there before
# VPATH), so these are the top-level files, as in the device dependency files.
FW_SRCS=(common.c si5351.c tlv320aic3204.c dsp.c plot.c ui.c lcd.c data_storage.c vna_math.c
         chprintf.c numfont16x22.c fonts/Font5x7.c fonts/Font6x10.c fonts/Font7x11b.c
         fonts/Font11x14.c FatFs/ff.c FatFs/ffunicode.c)
HOST_SRCS=(glue/os.c glue/runner.c models/cdc_pipe.c models/flash.c models/i2c_bus.c
           models/lcd_ili9341.c models/tone_dut.c)
DEFINES=(-DARM_MATH_CM0 "-DVERSION=\"$VERSION_STR\"" -DVNA_AUTO_SELECT_RTC_SOURCE)
FW_FLAGS=(-std=c11 -funsigned-char -fshort-enums -fsingle-precision-constant -ffp-contract=off
          -fno-strict-aliasing -fno-common -fno-stack-protector -fcf-protection=none
          -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=0)
HOST_FLAGS=(-std=c11 -O2 -ffp-contract=off -fno-strict-aliasing -fno-stack-protector
            -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=0 -Wall -Wextra -Werror)
SAN_FLAGS=(-O1 -g -fno-omit-frame-pointer -fsanitize=address,undefined)
variant_flags() {
  case $1 in
    O0) echo -O0 ;;
    O2) echo -O2 ;;
    san) echo "${SAN_FLAGS[*]}" ;;
    *) die "unknown variant $1 (O0, O2 or san)" ;;
  esac
}

# ---- source farm: the pinned copy, file by file, with the reviewed patches ----
# farm/ has real directories and one link per file into the pinned copy, so a
# source's own relative includes (fonts/: "../nanovna.h") stay in the farm.
# A patched file is a copy with the patch applied; spi.h and hardware.h are
# links to shim/override/, which include the originals as ../base/<name>.
make_farm() { # make_farm FARM PATCH...
  local farm=$1 f p rel; shift
  rm -rf "$farm" "$farm.patched"
  mkdir -p "$farm"
  ln -sfn "$base" "$(dirname "$farm")/base"
  [ "$(dirname "$farm")/base" -ef "$base" ] || die "base link"
  (cd "$base" && { find . -maxdepth 1 -type f \( -name '*.c' -o -name '*.h' \) -printf '%P\n'
                   find fonts FatFs vna_modules NANOVNA_STM32_F072 -type f \( -name '*.c' -o -name '*.h' \); } | sort) \
    > "$farm.list"
  while read -r f; do
    mkdir -p "$farm/$(dirname "$f")"
    ln -s "$base/$f" "$farm/$f"
  done < "$farm.list"
  for f in spi.h hardware.h; do ln -sfn "$here/shim/override/$f" "$farm/$f"; done
  : > "$farm.patched"
  for p in "$@"; do
    for rel in $("${PY[@]}" patch-files "$p"); do
      if [ -L "$farm/$rel" ]; then rm "$farm/$rel"; cp "$base/$rel" "$farm/$rel"; chmod u+w "$farm/$rel"; fi
    done
    (cd "$farm" && git apply --whitespace=nowarn -p1 "$p") || die "$(basename "$p") does not apply"
    "${PY[@]}" patch-offsets "$farm" "$p"
  done
  for p in "$@"; do
    for rel in $("${PY[@]}" patch-files "$p"); do echo "$rel"; done
  done | sort -u | while read -r rel; do
    echo "$rel $(sha256sum < "$farm/$rel" | cut -d' ' -f1)"
  done > "$farm.patched"
}

series() { sed -e 's/#.*//' -e '/^[[:space:]]*$/d' "$here/patches/series" | while read -r p; do echo "$here/patches/$p"; done; }

# ---- compile ----
compile_variant() { # compile_variant VARIANT FARM OUT [extra flags...]
  local v=$1 farm=$2 out=$3 vf f o; shift 3
  vf=$(variant_flags "$v")
  rm -rf "$out"; mkdir -p "$out/obj"
  local inc=(-I"$farm" -I"$here/shim" -I"$farm/NANOVNA_STM32_F072")
  local pids=() n=0
  for f in "${FW_SRCS[@]}" app.c; do
    o=$out/obj/fw_$(echo "$f" | tr / _).o
    if [ "$f" = app.c ]; then src=$here/glue/app.c; else src=$farm/$f; fi
    # shellcheck disable=SC2086
    gcc "${FW_FLAGS[@]}" $vf "${DEFINES[@]}" "${inc[@]}" "$@" -MD -MF "$o.d" -c "$src" -o "$o" \
      2> "$o.log" &
    pids+=($!); n=$((n + 1))
    if [ $n -ge 3 ]; then wait "${pids[0]}" || { cat "${o%.o}"*.log >&2; die "compile failed ($v)"; }; pids=("${pids[@]:1}"); n=$((n - 1)); fi
  done
  for p in "${pids[@]}"; do wait "$p" || { grep -l 'error' "$out"/obj/*.log | xargs cat >&2; die "compile failed ($v)"; }; done
  local hf=("${HOST_FLAGS[@]}")
  [ "$v" = san ] && hf+=("${SAN_FLAGS[@]}")
  for f in "${HOST_SRCS[@]}"; do
    o=$out/obj/host_$(basename "$f" .c).o
    gcc "${hf[@]}" -I"$here/glue" -MD -MF "$o.d" -c "$here/$f" -o "$o" 2> "$o.log" || { cat "$o.log" >&2; die "compile failed: $f"; }
  done
  local lf=(-pthread)
  [ "$v" = san ] && lf+=(-fsanitize=address,undefined)
  gcc "${lf[@]}" -o "$out/refapp" "$out"/obj/*.o -lm 2> "$out/link.log" || { cat "$out/link.log" >&2; die "link failed ($v)"; }
  local fwdeps=() d
  for d in "$out"/obj/fw_*.o.d; do [ "$d" = "$out/obj/fw_app.c.o.d" ] || fwdeps+=("$d"); done
  "${PY[@]}" deps firmware "$base" "$farm" "$here" "$farm.patched" -- "${fwdeps[@]}"
  "${PY[@]}" deps app "$base" "$farm" "$here" "$farm.patched" -- "$out/obj/fw_app.c.o.d"
  "${PY[@]}" deps host "$base" "$farm" "$here" "$farm.patched" -- "$out"/obj/host_*.o.d
}

# The types that cross bridge.h, under both flag sets: they must be the same.
abi_probe() {
  local out=$B/abi
  rm -rf "$out"; mkdir -p "$out"
  gcc "${FW_FLAGS[@]}" -O2 -I"$here/glue" "$here/glue/abi_probe.c" -o "$out/fw" 2> "$out/fw.log" || { cat "$out/fw.log" >&2; die "abi probe"; }
  gcc "${HOST_FLAGS[@]}" -I"$here/glue" "$here/glue/abi_probe.c" -o "$out/host" 2> "$out/host.log" || { cat "$out/host.log" >&2; die "abi probe"; }
  "$out/fw" > "$out/fw.txt"; "$out/host" > "$out/host.txt"
  grep -v '^sanity' "$out/fw.txt" > "$out/fw.types"; grep -v '^sanity' "$out/host.txt" > "$out/host.types"
  cmp -s "$out/fw.types" "$out/host.types" || { diff "$out/fw.types" "$out/host.types" >&2; die "ABI probe: the types of bridge.h differ between the flag sets"; }
  # the probe must see the flags that differ, or it proves nothing
  grep '^sanity' "$out/fw.txt" > "$out/fw.sanity"; grep '^sanity' "$out/host.txt" > "$out/host.sanity"
  ! cmp -s "$out/fw.sanity" "$out/host.sanity" || die "ABI probe: the flag sets do not differ in enum size and char sign"
  say "ABI probe: $(wc -l < "$out/fw.types") bridge types equal under both flag sets; enum size and char sign differ as expected"
}

static_checks() {
  "${PY[@]}" macros "$here" "$base"
  "${PY[@]}" bridge "$here/glue/bridge.h"
  abi_probe
  # CHPRINTF_USE_FLOAT is TRUE where chprintf.c is compiled (chconf.h:527)
  gcc "${FW_FLAGS[@]}" "${DEFINES[@]}" -I"$B/farm" -I"$here/shim" -I"$B/farm/NANOVNA_STM32_F072" -dM -E "$B/farm/chprintf.c" \
    > "$B/chprintf.macros"
  grep -qx '#define CHPRINTF_USE_FLOAT TRUE' "$B/chprintf.macros" || die "CHPRINTF_USE_FLOAT is not TRUE in chprintf.c"
}

cmd_build() {
  mkdir -p "$B"
  mapfile -t patches < <(series)
  make_farm "$B/farm" "${patches[@]}"
  say "farm: $(wc -l < "$B/farm.list") baseline files; patched: $(cut -d' ' -f1 "$B/farm.patched" | tr '\n' ' ')"
  static_checks
  local v
  for v in O0 O2 san; do compile_variant "$v" "$B/farm" "$B/$v"; say "built $v: $B/$v/refapp"; done
  negative_deps
}

# A changed source must fail the build: a copy of an unpatched file in the
# farm, and an edit of a patched copy.
negative_deps() {
  local n=$B/neg
  rm -rf "$n"; mkdir -p "$n"
  mapfile -t patches < <(series)
  make_farm "$n/farm" "${patches[@]}"
  rm "$n/farm/lcd.c"; cp "$base/lcd.c" "$n/farm/lcd.c"; chmod u+w "$n/farm/lcd.c"; echo "/* changed */" >> "$n/farm/lcd.c"
  gcc "${FW_FLAGS[@]}" "${DEFINES[@]}" -I"$n/farm" -I"$here/shim" -I"$n/farm/NANOVNA_STM32_F072" -MD -MF "$n/lcd.o.d" -c "$n/farm/lcd.c" -o "$n/lcd.o" 2>/dev/null
  if "${PY[@]}" deps firmware "$base" "$n/farm" "$here" "$n/farm.patched" -- "$n/lcd.o.d" 2>/dev/null; then
    die "negative control: a changed copy of lcd.c was not refused"
  fi
  echo "/* changed */" >> "$n/farm/plot.c"
  gcc "${FW_FLAGS[@]}" "${DEFINES[@]}" -I"$n/farm" -I"$here/shim" -I"$n/farm/NANOVNA_STM32_F072" -MD -MF "$n/plot.o.d" -c "$n/farm/plot.c" -o "$n/plot.o" 2>/dev/null
  if "${PY[@]}" deps firmware "$base" "$n/farm" "$here" "$n/farm.patched" -- "$n/plot.o.d" 2>/dev/null; then
    die "negative control: an edited patched copy of plot.c was not refused"
  fi
  say "negative controls of the source rule: a changed lcd.c and an edited patched plot.c are refused"
}

# ---- run ----
run_one() { # run_one EXE SCENARIO OUTDIR VARIANT
  local exe=$1 scn=$2 out=$3 v=$4 rc=0 scope=()
  rm -rf "$out" "$out.stderr"; mkdir -p "$out"
  if [ -z "${REFAPP_NO_SCOPE:-}" ] && systemd-run --user --scope -q true 2> /dev/null; then
    scope=(systemd-run --user --scope -q -p MemoryMax=4G --)
  fi
  timeout -k 5 "$TIMEOUT" "${scope[@]}" env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC \
    ASAN_OPTIONS=detect_leaks=0:abort_on_error=0 \
    UBSAN_OPTIONS=print_summary=1:report_error_type=1:print_stacktrace=0:halt_on_error=0 \
    setarch "$(uname -m)" -R "$exe" "$scn" "$out" 2> "$out.stderr" || rc=$?
  [ $rc -eq 124 ] && echo "refapp: wall-clock timeout of ${TIMEOUT}s" >> "$out.stderr"
  (cd "$out" && find . -maxdepth 1 -type f ! -name SHA256SUMS ! -name manifest.json -printf '%P\n' | sort \
     | xargs -r -d '\n' sha256sum) > "$out.sums"
  mv "$out.sums" "$out/SHA256SUMS"
  write_manifest "$out" "$scn" "$v" "$rc"
  return $rc
}

write_manifest() { # write_manifest OUT SCENARIO VARIANT EXIT
  local out=$1 scn=$2 v=$3 rc=$4 patches=() p
  mapfile -t patches < <(series)
  local plist="[" sep=""
  for p in "${patches[@]}"; do plist+="$sep{\"file\": \"patches/$(basename "$p")\", \"sha256\": \"$(sha256sum < "$p" | cut -d' ' -f1)\"}"; sep=", "; done
  plist+="]"
  local srcs="[" f
  sep=""
  for f in main.c "${FW_SRCS[@]}"; do srcs+="$sep\"$f\""; sep=", "; done
  srcs+="]"
  local scnrel
  scnrel=$(realpath --relative-to="$here" "$scn")
  case "$scnrel" in ../*|/*) scnrel=$(basename "$scn") ;; esac
  "${PY[@]}" manifest "$out/manifest.json" \
    "format=nanovna-reference-app-manifest 1" \
    "board=F072" \
    "baseline=@json:{\"commit\": \"$REV\", \"version\": \"$VERSION_STR\", \"source_date_epoch\": $SOURCE_DATE_EPOCH, \"copy\": \"rust/checks/c-baseline\"}" \
    "scenario=@json:{\"file\": \"$scnrel\", \"sha256\": \"$(sha256sum < "$scn" | cut -d' ' -f1)\"}" \
    "variant=$v" \
    "variant_flags=$(variant_flags "$v")" \
    "compiler=$(gcc --version | head -1)" \
    "firmware_flags=${FW_FLAGS[*]}" \
    "host_flags=${HOST_FLAGS[*]}" \
    "defines=${DEFINES[*]}" \
    "float=no -ffast-math (the device uses it); -fsingle-precision-constant; -ffp-contract=off; x86-64 SSE2, FLT_EVAL_METHOD 0" \
    "firmware_sources=@json:$srcs" \
    "replaced=@json:{\"hardware.c\": \"glue/app.c, function by function\", \"usbcfg.c\": \"glue/app.c (SDU1, USBD1, configurations)\", \"ChibiOS\": \"shim/ and glue/ (kernel, HAL, CMSIS)\"}" \
    "patches=@json:$plist" \
    "tick=10 us (CH_CFG_ST_FREQUENCY 100000)" \
    "device_at_tick_0=@json:{\"usb\": \"active from tick 0\", \"flash\": \"128 KiB at 0x08000000, erased to 0xFF: defaults load, CALSTAT_APPLY clear, data is raw\", \"rtc\": \"TR 0x00120000, DR 0x00265208 (2026-12-08 12:00:00), LSE\", \"battery_mv\": 4100, \"touch\": \"none\", \"buttons\": \"none\", \"backup_registers\": 0, \"sd_card\": \"absent (MISO 0xFF)\", \"dut\": \"tone model, scenario line dut\"}" \
    "exit_status=@json:$rc" \
    "outputs=SHA256SUMS (every file except SHA256SUMS and manifest.json)" \
    "bench_cross_check=BLOCKED: no NanoVNA bench is attached to this host; nothing here is compared with a device"
}

cmd_run() {
  [ $# -eq 3 ] || die "usage: run.sh run VARIANT SCENARIO OUTDIR"
  local v=$1 scn out
  scn=$(realpath "$2"); out=$(realpath -m "$3")
  [ -x "$B/$v/refapp" ] || die "no $v build: run.sh build"
  local rc=0
  run_one "$B/$v/refapp" "$scn" "$out" "$v" || rc=$?
  say "run $v $(basename "$scn") -> $out (exit $rc)"
  return $rc
}

cmd_arm() { arm_compare; }

# ---- ARM comparison of each patch entry ----
# Each patch must leave the device code unchanged: the file it changes is
# compiled with the device's own command (make -n, F072), with and without the
# patch, and the objects are compared without debug sections, and as
# disassembly with relocations.
arm_compare() {
  [ -x "$ARM_BIN/arm-none-eabi-gcc" ] || die "ARM comparison BLOCKED: no toolchain at $ARM_BIN"
  [ "$("$ARM_BIN/arm-none-eabi-gcc" --version | head -1)" = "$ARM_GCC_VERSION" ] || die "ARM comparison: not the pinned toolchain"
  local w=$B/arm chib
  mkdir -p "$w"
  echo "$CHIBIOS_7Z_SHA256  $base/ChibiOS.7z" | sha256sum -c --quiet - || die "ChibiOS.7z of the pinned copy has another hash"
  chib=$w/chibios-$CHIBIOS_7Z_SHA256
  if [ ! -f "$chib/.done" ]; then
    rm -rf "$chib"; mkdir -p "$chib"
    (cd "$chib" && uvx -q --from py7zr==1.1.4 py7zr x "$base/ChibiOS.7z" .) > "$w/unpack.log" 2>&1 || { cat "$w/unpack.log" >&2; die "cannot unpack ChibiOS.7z"; }
    [ -d "$chib/ChibiOS/os" ] || die "ChibiOS.7z has no ChibiOS/os"
    chmod -R a-w "$chib/ChibiOS"; touch "$chib/.done"
  fi
  local p rel tree
  mapfile -t patches < <(series)
  for p in "${patches[@]}"; do
    local name; name=$(basename "$p" .patch)
    for tree in orig patched; do
      rm -rf "${w:?}/$name/$tree"; mkdir -p "$w/$name/$tree"
      cp -r "$base/." "$w/$name/$tree/"; chmod -R u+w "$w/$name/$tree"
      rmdir "$w/$name/$tree/ChibiOS"; ln -s "$chib/ChibiOS" "$w/$name/$tree/ChibiOS"
      mkdir -p "$w/$name/$tree/build/obj" "$w/$name/$tree/build/lst" "$w/$name/$tree/build/dep" "$w/$name/$tree/.dep"
    done
    (cd "$w/$name/patched" && git apply -p1 "$p")
    for rel in $("${PY[@]}" patch-files "$p"); do
      local stem; stem=$(basename "$rel" .c)
      local cmd
      cmd=$(cd "$w/$name/orig" && PATH="$ARM_BIN:$PATH" make -n TARGET=F072 USE_VERBOSE_COMPILE=yes VERSION="$VERSION_STR" "build/obj/$stem.o" 2>/dev/null \
              | grep -E "^arm-none-eabi-gcc -c .* $rel -o build/obj/$stem\.o$" | sort -u)
      [ "$(printf '%s\n' "$cmd" | grep -c .)" = 1 ] || die "ARM comparison: no single device command for $rel"
      for tree in orig patched; do
        (cd "$w/$name/$tree" && PATH="$ARM_BIN:$PATH" bash -c "$cmd") > "$w/$name/$tree.log" 2>&1 || { cat "$w/$name/$tree.log" >&2; die "ARM compile of $rel failed"; }
        PATH="$ARM_BIN:$PATH" arm-none-eabi-objcopy --strip-debug "$w/$name/$tree/build/obj/$stem.o" "$w/$name/$tree.stripped.o"
        PATH="$ARM_BIN:$PATH" arm-none-eabi-objdump -dr "$w/$name/$tree/build/obj/$stem.o" | tail -n +3 > "$w/$name/$tree.dis"
      done
      # The header declares the class: "ARM-object: unchanged" must compare
      # equal; "ARM-object: changes" must differ (so the header cannot go
      # stale) and must carry its argument by meaning.
      case "$(sed -n 's/^ARM-object: //p' "$p")" in
        unchanged)
          cmp -s "$w/$name/orig.dis" "$w/$name/patched.dis" || { diff "$w/$name/orig.dis" "$w/$name/patched.dis" | head -20 >&2; die "ARM comparison: $name changes the disassembly of $rel"; }
          cmp -s "$w/$name/orig.stripped.o" "$w/$name/patched.stripped.o" || die "ARM comparison: $name changes a non-debug section of $rel"
          say "ARM comparison: $name leaves $rel unchanged on the device (disassembly with relocations equal; objects without debug sections byte-identical)" ;;
        changes)
          grep -q '^ARM argument (by meaning):' "$p" || die "ARM comparison: $name declares a changed object but gives no argument"
          ! cmp -s "$w/$name/orig.stripped.o" "$w/$name/patched.stripped.o" || die "ARM comparison: $name declares a changed object, but $rel compiles the same: correct its header"
          say "ARM comparison: $name changes $rel on the device, as its header declares; the argument by meaning is in the header" ;;
        *) die "ARM comparison: $name has no 'ARM-object: unchanged' or 'ARM-object: changes' line" ;;
      esac
    done
  done
}

# ---- check ----
compare_sums() { # compare_sums A B LABEL
  if cmp -s "$1" "$2"; then say "same outputs: $3"; return 0; fi
  diff "$1" "$2" >&2 || true
  return 1
}

cmd_check() {
  cmd_build
  local r=$B/runs fail=0 scn=$here/scenarios/S1.scn
  rm -rf "$r"; mkdir -p "$r"
  for run in O2:a O2:b O0:a san:a; do
    local v=${run%%:*} k=${run##*:} rc=0
    run_one "$B/$v/refapp" "$scn" "$r/S1-$v-$k" "$v" || rc=$?
    say "S1 $v ($k): exit $rc; $(grep -c ' -> pass' "$r/S1-$v-$k/events.log" || true) checks passed, $(grep -c ' -> FAIL' "$r/S1-$v-$k/events.log" || true) failed"
    [ $rc -eq 0 ] || { tail -5 "$r/S1-$v-$k.stderr" >&2; fail=1; }
  done
  compare_sums "$r/S1-O2-a/SHA256SUMS" "$r/S1-O2-b/SHA256SUMS" "O2 run twice" || { say "FAIL: O2 runs differ"; fail=1; }
  cmp -s "$r/S1-O2-a/manifest.json" "$r/S1-O2-b/manifest.json" && say "same manifest: O2 run twice" || { say "FAIL: the manifests of two O2 runs differ"; fail=1; }
  compare_sums "$r/S1-O2-a/SHA256SUMS" "$r/S1-O0-a/SHA256SUMS" "O0 and O2" || { say "FAIL: O0 and O2 differ"; fail=1; }
  compare_sums "$r/S1-O2-a/SHA256SUMS" "$r/S1-san-a/SHA256SUMS" "san and O2" || { say "FAIL: the sanitizer run differs from O2"; fail=1; }
  "${PY[@]}" ubsan "$here/patches/ubsan-triaged.txt" "$r/S1-san-a.stderr" || fail=1
  if [ -f "$here/expected/S1.SHA256SUMS" ]; then
    compare_sums "$here/expected/S1.SHA256SUMS" "$r/S1-O2-a/SHA256SUMS" "expected/S1.SHA256SUMS" || { say "FAIL: S1 differs from expected/S1.SHA256SUMS"; fail=1; }
  else
    say "FAIL: expected/S1.SHA256SUMS is missing"; fail=1
  fi
  scenario_controls "$r" || fail=1
  controls "$r" || fail=1
  arm_compare || fail=1
  say "bench cross-check: BLOCKED (no NanoVNA bench on this host; nothing is compared with a device)"
  [ $fail -eq 0 ] && say "check: pass" || die "check: FAIL"
}

# The scenario reader and the checks must refuse what they do not accept:
# each case is S1's header plus a body, with the exit status it must give
# (2: scenario refused before the run, 1: a check failed).
scenario_controls() {
  local r=$1 fail=0 name want body rc
  local head=$'nanovna-scenario 1\nscenario neg\nboard F072\ndut tone refl=0.5 trans=0.8\n'
  local cases=(
    "no-header|2|"$'scenario neg\nboard F072\ndut tone refl=0.5 trans=0.8\nend\n'
    "no-end|2|${head}"$'run for 10ms\n'
    "after-end|2|${head}"$'end\nrun for 10ms\n'
    "unknown|2|${head}"$'wait 10ms\nend\n'
    "repeated-board|2|${head}"$'board F072\nend\n'
    "part-tick|2|${head}"$'run for 15us\nend\n'
    "data-no-points|2|${head}"$'expect-magnitude data s=0.5 tol=1e-4\nend\n'
    "expect-no-send|1|${head}"$'run until console-wait\nexpect-capture\nend\n'
    "wrong-magnitude|1|${head}"$'run until console-wait\nsend "scan 1000000 10000000 11 7\\r"\nrun until console-wait\nexpect-magnitude scan s11=0.6 tol=1e-4\nend\n'
    "unselected-channel|1|${head}"$'run until console-wait\nsend "scan 1000000 10000000 11 3\\r"\nrun until console-wait\nexpect-magnitude scan s21=0.8 tol=1e-4\nend\n'
    "wrong-points|1|${head}"$'run until console-wait\nsend "data 0\\r"\nrun until console-wait\nexpect-magnitude data s=0.5 points=12 tol=1e-4\nend\n'
    "capture-not-sent|1|${head}"$'run until console-wait\nsend "version\\r"\nrun until console-wait\nexpect-capture\nend\n'
  )
  mkdir -p "$r/neg"
  for c in "${cases[@]}"; do
    name=${c%%|*}; c=${c#*|}; want=${c%%|*}; body=${c#*|}
    printf '%s' "$body" > "$r/neg/$name.scn"
    rc=0
    REFAPP_NO_SCOPE=1 run_one "$B/O2/refapp" "$r/neg/$name.scn" "$r/neg/$name" O2 > /dev/null 2>&1 || rc=$?
    if [ "$rc" = "$want" ]; then :; else say "FAIL: scenario control $name exited $rc, expected $want"; fail=1; fi
  done
  [ $fail -eq 0 ] && say "scenario controls: ${#cases[@]} malformed or failing scenarios refused with the expected status"
  return $fail
}

# A seeded change in the firmware must change the outputs it names.
controls() {
  local r=$1 c fail=0
  mapfile -t patches < <(series)
  for c in "$here"/controls/*.patch; do
    [ -e "$c" ] || continue
    local name must got changed=""
    name=$(basename "$c" .patch)
    must=$(sed -n 's/^# must-change: //p' "$c")
    [ -n "$must" ] || die "control $name names no output (# must-change:)"
    make_farm "$B/ctl-$name/farm" "${patches[@]}" "$c"
    compile_variant O2 "$B/ctl-$name/farm" "$B/ctl-$name/O2"
    run_one "$B/ctl-$name/O2/refapp" "$here/scenarios/S1.scn" "$r/S1-ctl-$name" "O2" || true
    for got in $(comm -23 <(awk '{print $2, $1}' "$r/S1-O2-a/SHA256SUMS" | sort) \
                          <(awk '{print $2, $1}' "$r/S1-ctl-$name/SHA256SUMS" | sort) | cut -d' ' -f1); do
      changed+="$got "
    done
    local m missing=""
    for m in $must; do case " $changed " in *" $m "*) ;; *) missing+="$m " ;; esac; done
    if [ -n "$missing" ]; then say "FAIL: control $name did not change: $missing(changed: ${changed:-nothing})"; fail=1
    else say "control $name flagged: changed ${changed}(required: $must)"; fi
  done
  return $fail
}

case "${1:-}" in
  build) shift; cmd_build "$@" ;;
  run) shift; cmd_run "$@" ;;
  check) shift; cmd_check "$@" ;;
  arm) shift; cmd_arm "$@" ;;
  *) die "usage: run.sh build | run VARIANT SCENARIO OUTDIR | check | arm" ;;
esac
