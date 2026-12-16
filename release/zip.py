"""Writes a folder to a zip file that is the same on each build.

    zip.py <folder> <zip file> <time, in seconds since 1970>

The files are in the order of their names, with one time and one set of
permissions.
"""

import pathlib
import sys
import time
import zipfile

folder, target, seconds = sys.argv[1:]
folder = pathlib.Path(folder)
# A zip file holds times in steps of two seconds.
moment = time.gmtime(int(seconds) // 2 * 2)[:6]
files = sorted(
    (path.relative_to(folder).as_posix(), path) for path in folder.rglob("*") if path.is_file()
)
with zipfile.ZipFile(target, "w") as archive:
    for name, path in files:
        entry = zipfile.ZipInfo(name, date_time=moment)
        entry.compress_type = zipfile.ZIP_DEFLATED
        entry.create_system = 3
        entry.external_attr = 0o100644 << 16
        archive.writestr(entry, path.read_bytes(), compresslevel=9)
