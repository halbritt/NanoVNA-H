#!/usr/bin/env python3
"""Flash and static RAM of ui.o in the C baseline images, one row per symbol.

Each row is marked UI (task T08c), T09b (file formats, file flows and directory
reading) or shared (one C function holds code of both). A UI row whose content
has another owner in the port is marked "UI elsewhere". The sizes are the input
sections of ui.o in the linker maps, each counted up to the next map entry, so
the rows add up to the object's share of the linked image.

Usage: split.py [H.map H4.map] prints the table of symbols and the totals.
       split.py --probe H.sizes H4.sizes prints the replaced part by area next
       to the Rust probe, from the `size -A` listing of the probe object of
       each board (see ./measure).
"""
import collections
import os
import re
import sys

CACHE = os.environ.get("XDG_CACHE_HOME", os.path.expanduser("~/.cache"))
BUILD = CACHE + "/build/nanovna-rust-port/t03-cb6427c"
FATFS_HOOKS_PATH = os.path.join(
    os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
    "fatfs_probe_hooks.txt",
)


def load_fatfs_hook_section_pattern():
    with open(FATFS_HOOKS_PATH, encoding="utf-8") as handle:
        patterns = [
            line.strip()
            for line in handle
            if line.strip() and not line.lstrip().startswith("#")
        ]
    if not patterns:
        sys.exit(f"no hook patterns in {FATFS_HOOKS_PATH}")
    return re.compile(r"^\.text\.(?:" + "|".join(patterns) + r")$")


FATFS_HOOK_SECTION = load_fatfs_hook_section_pattern()

T09B = set("""s1_file_header s2_file_header s1_file_param s2_file_param sd_write_full
sd_read_full save_snp snp_scaled_integer snp_parse_line snp_stream_file partial_import
load_snp bmp_header_v4 save_bmp load_bmp tif_header save_tiff load_tiff save_cal
cal_crc_warning load_cal save_bin load_cmd file_opt sd_close_file sd_findnext
units""".split())
SHARED = {"ui_save_file", "browser_key_press", "browser_draw_page"}
# The two interrupt handlers and their flag word: in the port the request
# flags are behind `Host::requests` and belong to the sweep service (T06).
# `ui_init` starts the ADC, the lever interrupts and the 10 ms timer, which is
# the start-up of the image; its two UI calls are `input::touch_prepare_sense`
# and `input::touch_start_watchdog`.
ELSEWHERE = {"handle_button_interrupt", "handle_touch_interrupt", "operation_requested",
             "ui_init"}
KIND = {"text": "code", "rodata": "rodata", "data": "data", "bss": "bss"}

# The areas of the comparison with the Rust probe. With link-time optimization
# a Rust function holds the functions that it calls once, so only groups of
# functions can be set against each other.
INPUT, ENGINE, DRAWING, MENU_CB, KEYPAD_CB, PLOT, BROWSER, TABLES, GLUE = (
    "Buttons and touch", "Process, modes, menu and keypad engine", "Drawing",
    "Menu callbacks", "Keypad callbacks", "Lever and touch over the plot, screens",
    "Browser and save", "Tables, texts and initial data",
    "Probe only: `Host` methods and shared code")
C_AREAS = {
    INPUT: """btn_check btn_wait_release get_buttons touch_check touch_position
        touch_prepare_sense touch_start_watchdog touch_stop_watchdog touch_wait_release
        remote_touch_set""",
    ENGINE: """ui_process ui_mode_keypad ui_mode_menu ui_mode_normal menu_invoke menu_move_back
        menu_push_submenu ensure_selection current_menu_get_count ui_menu_lever ui_menu_touch
        ui_keypad_lever ui_keypad_touch keypad_click period_pos""",
    DRAWING: "ui_draw_button ui_message_box menu_draw keypad_draw_button",
    MENU_CB: "apply_VNA_mode select_lever_mode ui_set_slot_label",
    KEYPAD_CB: "keyboard_get_float keyboard_get_freq",
    # The version screen is part of `menu_config_cb` and the brightness
    # screen is `menu_brightness_acb`; the port has both in `screens`.
    PLOT: """ui_normal_lever ui_normal_touch step_round ui_touch_cal_exec ui_touch_draw_test
        getTouchPoint ui_enter_dfu lcd_setBrightness menu_config_cb menu_dfu_cb
        menu_brightness_acb""",
    # Browser and save: vna_browser.c, ui_save_file, the SD menu callbacks and
    # input_filename. The three `shared` functions also hold file-half code
    # (names, FatFs calls) that lives in T09b on the Rust side.
    BROWSER: """browser_draw_button browser_draw_buttons browser_get_button_pos
        browser_get_max browser_draw_page browser_key_press ui_browser_lever
        ui_browser_touch ui_mode_browser ui_save_file menu_sdcard_browse_cb
        menu_sdcard_cb input_filename""",
}


def c_area(symbol, kind):
    """The area of a replaced UI symbol of ui.o."""
    if kind in ("rodata", "data") or symbol == "(file scope)":
        return TABLES
    for area, names in C_AREAS.items():
        if symbol in names.split():
            return area
    if symbol.startswith("input_"):
        return KEYPAD_CB
    if re.search(r"_a?cb$", symbol):
        return MENU_CB
    sys.exit(f"no area for the C symbol {symbol}")


def rust_area(section):
    """The area of a text or read-only section of the probe; None for the
    setters of the base modules, whose C counterparts are not in ui.o."""
    if re.search(r"8vna_core(3app|3cal|7storage|4math|3dsp|7runtime)", section) \
            and "8vna_core2ui" not in section:
        return None
    if section.startswith(".rodata"):
        return TABLES
    exported = {"t08c_ui_process": ENGINE, "t08c_remote_touch": INPUT,
                "t08c_touch_position": INPUT, "t08c_apply_vna_mode": MENU_CB,
                "t08c_message_box": DRAWING, "t08c_touch_calibration": PLOT,
                "t08c_touch_test": PLOT, "t08c_enter_dfu": PLOT, "t08c_set_brightness": PLOT}
    if section[len(".text."):] in exported:
        return exported[section[len(".text."):]]
    path = re.search(r"8vna_core2ui(.*)", section)
    if not path:
        return GLUE  # `core` helpers and the code that the compiler outlines
    names, rest = [], path.group(1)
    while re.match(r"\d+", rest):
        length = re.match(r"\d+", rest)
        start = length.end()
        names.append(rest[start:start + int(length.group(0))])
        rest = rest[start + int(length.group(0)):]
    module, function = names[0], names[1] if len(names) > 1 else ""
    if module == "keypad":
        return DRAWING if function == "draw_button" else KEYPAD_CB if function == "callback" else ENGINE
    if (module, function) == ("menu", "draw"):
        return DRAWING  # it holds `draw::menu`
    areas = {"input": INPUT, "menu": ENGINE, "mode_normal": ENGINE, "process": ENGINE,
             "draw": DRAWING, "callbacks": MENU_CB, "Host": GLUE, "normal": PLOT,
             "screens": PLOT, "browser": BROWSER, "touch_calibration": PLOT,
             "touch_test": PLOT, "message": DRAWING, "remote_touch": INPUT}
    if module not in areas:
        sys.exit(f"no area for the probe section {section}")
    return areas[module]


def probe(paths):
    """The areas of the replaced C part next to the probe of each board."""
    maps = [BUILD + "/f072/H.map", BUILD + "/f303/H4.map"]
    c = collections.defaultdict(lambda: [0, 0])
    c_shared = [0, 0]
    rust = collections.defaultdict(lambda: [0, 0])
    base, ram, excluded = [0, 0], [0, 0], [0, 0]
    for board in range(2):
        for key, size in sections(maps[board]).items():
            owner_label = label(key)
            if owner_label in ("UI", "shared") and key[1] != "bss":
                c[c_area(*key)][board] += size
                if owner_label == "shared":
                    c_shared[board] += size
        for line in open(paths[board]):
            fields = line.split()
            if len(fields) < 2 or not fields[1].isdigit():
                continue
            if re.match(r"^\.(text|rodata|data|bss)", fields[0]):
                if FATFS_HOOK_SECTION.match(fields[0]):
                    excluded[board] += int(fields[1])
                    continue
                if "vna_fatfs" in fields[0]:
                    sys.exit(f"unexpected vna_fatfs section in probe: {fields[0]}")
            if re.match(r"^\.(data|bss)", fields[0]):
                ram[board] += int(fields[1])
            if not re.match(r"^\.(text|rodata)", fields[0]):
                continue
            area = rust_area(fields[0])
            if area is None:
                base[board] += int(fields[1])
            else:
                rust[area][board] += int(fields[1])
    print("| Area | C, H | Rust, H | C, H4 | Rust, H4 |")
    print("|---|---:|---:|---:|---:|")
    for area in (INPUT, ENGINE, DRAWING, MENU_CB, KEYPAD_CB, PLOT, BROWSER, TABLES, GLUE):
        print(f"| {area} | {c[area][0]} | {rust[area][0]} | {c[area][1]} | {rust[area][1]} |")
    totals = [sum(v[i] for v in c.values()) for i in range(2)], [sum(v[i] for v in rust.values()) for i in range(2)]
    print(f"| Total | {totals[0][0]} | {totals[1][0]} | {totals[0][1]} | {totals[1][1]} |")
    print()
    for board, name in enumerate(("H", "H4")):
        ui_only = totals[0][board] - c_shared[board]
        print(f"{name}: Rust {totals[1][board]} B, C UI+shared {totals[0][board]} B "
              f"(difference {totals[1][board] - totals[0][board]:+d} B; "
              f"C UI only {ui_only} B, shared {c_shared[board]} B, "
              f"difference vs UI only {totals[1][board] - ui_only:+d} B); "
              f"static RAM of the probe object {ram[board]} B; "
              f"setters of the base modules, not counted: {base[board]} B; "
              f"excluded vna-fatfs hooks: {excluded[board]} B")


def sections(map_path):
    """(symbol, kind) -> bytes for the loadable and RAM input sections of ui.o.

    The map gives each input section the size it has in its object. Where the
    linker found all strings of a section in an earlier one, the section takes
    no room and the next map entry has its address. A section counts up to
    the address of the next entry, so each byte of the image is counted once
    (the rule of docs/rust-port/BASELINE.md)."""
    lines = open(map_path).read().split("\n")
    start = lines.index("Linker script and memory map")
    entries = []
    for number in range(start, len(lines)):
        match = re.match(r"^\s+(\S+)?\s*0x([0-9a-f]+)\s+0x([0-9a-f]+)\s+(\S+)$", lines[number])
        if match and int(match.group(2), 16) != 0:
            entries.append((int(match.group(2), 16), int(match.group(3), 16),
                            match.group(1) or lines[number - 1].strip(), match.group(4)))
    sizes = collections.OrderedDict()
    for index, (address, size, name, source) in enumerate(entries):
        if not source.endswith("/obj/ui.o"):
            continue
        parts = re.match(r"^\.(text|rodata|data|bss)\.?(.*)$", name)
        if not parts:
            continue
        if index + 1 < len(entries) and address <= entries[index + 1][0] < address + size:
            size = entries[index + 1][0] - address
        symbol, kind = parts.group(2), KIND[parts.group(1)]
        if symbol == "str1.1" or symbol.endswith(".str1.1"):
            symbol, kind = symbol[: -len("str1.1")].rstrip("."), "strings"
        # GCC clones: snp_parse_line.constprop.51, ui_mode_menu.part.29, c_list.8083.
        symbol = re.sub(r"\.(constprop|part|isra)\.\d+", "", symbol)
        symbol = re.sub(r"\.\d+$", "", symbol) or "(file scope)"
        sizes[(symbol, kind)] = sizes.get((symbol, kind), 0) + size
    return sizes


def owner(symbol):
    return "T09b" if symbol in T09B else "shared" if symbol in SHARED else "UI"


def label(key):
    if owner(key[0]) != "UI":
        return owner(key[0])
    return "UI elsewhere" if key[0] in ELSEWHERE else "UI"


def main():
    if sys.argv[1:2] == ["--probe"]:
        return probe(sys.argv[2:4])
    maps = sys.argv[1:3] if len(sys.argv) == 3 else [BUILD + "/f072/H.map", BUILD + "/f303/H4.map"]
    h, h4 = sections(maps[0]), sections(maps[1])
    keys = list(h) + [key for key in h4 if key not in h]
    flash = collections.defaultdict(lambda: [0, 0])
    elsewhere = [0, 0]
    ram = [0, 0]
    print("| Symbol | Kind | H | H4 | Owner |")
    print("|---|---|---:|---:|---|")
    for key in sorted(keys, key=lambda key: (owner(key[0]), key[0].lower(), key[1])):
        symbol, kind = key
        sizes = [h.get(key, 0), h4.get(key, 0)]
        for board in range(2):
            if kind == "bss":
                ram[board] += sizes[board]
            else:
                flash[owner(symbol)][board] += sizes[board]
                if label(key) == "UI elsewhere":
                    elsewhere[board] += sizes[board]
                if kind == "data":
                    ram[board] += sizes[board]
        print(f"| `{symbol}` | {kind} | {sizes[0]} | {sizes[1]} | {label(key)} |")
    print()
    print("| Owner | H flash | H4 flash |")
    print("|---|---:|---:|")
    replaced = [flash["UI"][board] - elsewhere[board] for board in range(2)]
    print(f"| UI, replaced through M3 | {replaced[0]} | {replaced[1]} |")
    print(f"| UI, another owner in the port | {elsewhere[0]} | {elsewhere[1]} |")
    for name in ("UI", "shared", "T09b"):
        print(f"| {name} | {flash[name][0]} | {flash[name][1]} |")
    print(f"| ui.o | {sum(v[0] for v in flash.values())} | {sum(v[1] for v in flash.values())} |")
    print()
    print(f"Static RAM of ui.o (.data and .bss): H {ram[0]} B, H4 {ram[1]} B.")


if __name__ == "__main__":
    main()
