"""Extract a 7z archive (ChibiOS.7z) after checking that every member stays
inside the destination.  Usage: extract7z.py ARCHIVE DEST"""
import os
import sys

import py7zr


def main():
    archive, dest = sys.argv[1], os.path.abspath(sys.argv[2])
    with py7zr.SevenZipFile(archive, mode="r") as z:
        for name in z.getnames():
            target = os.path.abspath(os.path.join(dest, name))
            if os.path.isabs(name) or not (target == dest or target.startswith(dest + os.sep)):
                sys.exit(f"extract7z: unsafe member {name!r}")
        z.extractall(path=dest)


if __name__ == "__main__":
    main()
