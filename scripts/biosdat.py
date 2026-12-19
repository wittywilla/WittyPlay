#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
"""Writes crates/wittyplay/data/biosknown.txt: the BIOS files WittyPlay recognises by their
checksum, wherever someone keeps them and whatever they're called.

It reads libretro's System.dat (libretro-database, dat/System.dat), which lists firmware by size
and checksum and nothing else: no firmware is fetched or kept.

    python3 scripts/biosdat.py path/to/System.dat > crates/wittyplay/data/biosknown.txt

Only the files WittyPlay's consoles look for are kept, under the names their cores want, plus
every version of the ps2 console's BIOS, which its core takes under any name its rule accepts.
"""

import re
import sys

# Console, the name in System.dat, where it goes in the system folder, and its region.
WANTED = [
    ("nes", "disksys.rom", "disksys.rom", ""),
    ("snes", "BS-X.bin", "BS-X.bin", "japan"),
    ("gba", "gba_bios.bin", "gba_bios.bin", ""),
    ("ps1", "scph5500.bin", "scph5500.bin", "japan"),
    ("ps1", "scph5501.bin", "scph5501.bin", "usa"),
    ("ps1", "scph5502.bin", "scph5502.bin", "europe"),
    ("pce", "syscard3.pce", "syscard3.pce", ""),
    ("a7800", "7800 BIOS (U).rom", "7800 BIOS (U).rom", "usa"),
    ("lynx", "lynxboot.img", "lynxboot.img", ""),
    ("nds", "bios7.bin", "bios7.bin", ""),
    ("nds", "bios9.bin", "bios9.bin", ""),
    ("dc", "dc/dc_boot.bin", "dc/dc_boot.bin", ""),
]

ROM_LINE = re.compile(r'rom \( name ("[^"]+"|\S+) size (\d+) crc [0-9A-Fa-f]+ md5 ([0-9a-f]{32})')
PS2_NAME = re.compile(r"^pcsx2/bios/ps2-(\d{4})([a-z])([a-z]?)-(\d{8})\.bin$")
PS2_WHERE = {"j": "japan", "a": "usa", "e": "europe", "h": "asia", "c": "china", "t": "taiwan", "r": "russia"}

HEADER = """\
# BIOS files recognised by checksum: md5, size, console, where it goes in the system folder
# (%20 is a space), and its region or -. Made by scripts/biosdat.py from libretro's System.dat
# (github.com/libretro/libretro-database). Nothing here is firmware, only how to know it."""


def lines(dat):
    """The table's lines for a System.dat's text, sorted, one per checksum."""
    out, seen = [], set()
    for text in dat.splitlines():
        m = ROM_LINE.search(text)
        if not m:
            continue
        name, size, md5 = m.group(1).strip('"'), m.group(2), m.group(3)
        line = ""
        p = PS2_NAME.match(name)
        if p:
            region = PS2_WHERE.get(p.group(2), "other")
            # The core's rule wants "bios" in the name; the region is in it too, for the cores
            # that choose by name.
            base = name.rsplit("/", 1)[-1].removeprefix("ps2-")
            line = f"{md5} {size} ps2 pcsx2/bios/ps2-bios-{region}-{base} {region}"
        for console, want, dest, region in WANTED:
            if want == name:
                line = f"{md5} {size} {console} {dest.replace(' ', '%20')} {region or '-'}"
        if line and md5 not in seen:
            seen.add(md5)
            out.append(line)
    return sorted(out)


def main(argv):
    if len(argv) != 2:
        print("usage: biosdat.py path/to/System.dat", file=sys.stderr)
        return 2
    with open(argv[1], encoding="utf-8", errors="replace") as f:
        dat = f.read()
    print(HEADER)
    for line in lines(dat):
        print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
