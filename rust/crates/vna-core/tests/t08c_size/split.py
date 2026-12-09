#!/usr/bin/env python3
"""Flash and static RAM of ui.o in the C baseline images, one row per symbol.

Each row is marked UI (task T08c), T09b (file formats, file flows and directory
reading) or shared (one C function holds code of both). A UI row that the port
does not replace before milestone M2 or M3 is marked "UI later". The sizes are
the input sections of ui.o in the linker maps, so the rows add up to the
object's share of the image. Usage: split.py [H.map H4.map]; prints a Markdown
table.
"""
import collections
import os
import re
import sys

CACHE = os.environ.get("XDG_CACHE_HOME", os.path.expanduser("~/.cache"))
BUILD = CACHE + "/build/nanovna-rust-port/t03-cb6427c"

T09B = set("""s1_file_header s2_file_header s1_file_param s2_file_param sd_write_full
sd_read_full save_snp snp_scaled_integer snp_parse_line snp_stream_file partial_import
load_snp bmp_header_v4 save_bmp load_bmp tif_header save_tiff load_tiff save_cal
cal_crc_warning load_cal save_bin load_cmd file_opt sd_close_file sd_findnext
units""".split())
SHARED = {"ui_save_file", "browser_key_press", "browser_draw_page"}
# What milestones M2 (normal mode, touch calibration and test, version, DFU and
# brightness screens, start-up) and M3 (file browser, save notice) replace.
LATER = set("""ui_normal_lever ui_normal_touch step_round ui_touch_cal_exec ui_touch_draw_test
getTouchPoint touch_bitmap menu_config_cb ui_enter_dfu menu_dfu_cb menu_brightness_acb
lcd_setBrightness ui_init browser_btn browser_draw_button browser_draw_buttons
browser_get_button_pos browser_get_max browser_mode current_page file_count page_count
ui_browser_lever ui_browser_touch ui_mode_browser save_retry_notice""".split())
# The text of the save notice in `ui_process` comes with M3; its code is ported.
LATER_KEYS = {("ui_process", "strings")}
KIND = {"text": "code", "rodata": "rodata", "data": "data", "bss": "bss"}


def sections(map_path):
    """(symbol, kind) -> bytes for the loadable and RAM input sections of ui.o."""
    lines = open(map_path).read().split("\n")
    start = lines.index("Linker script and memory map")
    sizes = collections.OrderedDict()
    for number in range(start, len(lines)):
        line = lines[number]
        match = re.match(r"^\s+(\S+)?\s*0x([0-9a-f]+)\s+0x([0-9a-f]+)\s+\S*/obj/ui\.o$", line)
        if not match or int(match.group(2), 16) == 0:
            continue
        name = match.group(1) or lines[number - 1].strip()
        parts = re.match(r"^\.(text|rodata|data|bss)\.?(.*)$", name)
        if not parts:
            continue
        symbol, kind = parts.group(2), KIND[parts.group(1)]
        if symbol == "str1.1" or symbol.endswith(".str1.1"):
            symbol, kind = symbol[: -len("str1.1")].rstrip("."), "strings"
        # GCC clones: snp_parse_line.constprop.51, ui_mode_menu.part.29, c_list.8083.
        symbol = re.sub(r"\.(constprop|part|isra)\.\d+", "", symbol)
        symbol = re.sub(r"\.\d+$", "", symbol) or "(file scope)"
        sizes[(symbol, kind)] = sizes.get((symbol, kind), 0) + int(match.group(3), 16)
    return sizes


def owner(symbol):
    return "T09b" if symbol in T09B else "shared" if symbol in SHARED else "UI"


def label(key):
    later = key[0] in LATER or key in LATER_KEYS
    return "UI later" if owner(key[0]) == "UI" and later else owner(key[0])


def main():
    maps = sys.argv[1:3] if len(sys.argv) == 3 else [BUILD + "/f072/H.map", BUILD + "/f303/H4.map"]
    h, h4 = sections(maps[0]), sections(maps[1])
    keys = list(h) + [key for key in h4 if key not in h]
    flash = collections.defaultdict(lambda: [0, 0])
    later = [0, 0]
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
                if label(key) == "UI later":
                    later[board] += sizes[board]
                if kind == "data":
                    ram[board] += sizes[board]
        print(f"| `{symbol}` | {kind} | {sizes[0]} | {sizes[1]} | {label(key)} |")
    print()
    print("| Owner | H flash | H4 flash |")
    print("|---|---:|---:|")
    print(f"| UI, replaced through M1 | {flash['UI'][0] - later[0]} | {flash['UI'][1] - later[1]} |")
    print(f"| UI, later milestones | {later[0]} | {later[1]} |")
    for name in ("UI", "shared", "T09b"):
        print(f"| {name} | {flash[name][0]} | {flash[name][1]} |")
    print(f"| ui.o | {sum(v[0] for v in flash.values())} | {sum(v[1] for v in flash.values())} |")
    print()
    print(f"Static RAM of ui.o (.data and .bss): H {ram[0]} B, H4 {ram[1]} B.")


if __name__ == "__main__":
    main()
