"""Two searches for ci/check-anonymity.sh and ci/scan-history.sh (Q166).

  python3 -I ci/anonymity.py pictures           the tracked pictures
  python3 -I ci/anonymity.py pictures --history every picture in the history
  python3 -I ci/anonymity.py ipv6 < text        the machines' IPv6 addresses in it

A picture may carry where it was taken, the camera's serial number, its
author or the program and time it was made with. Any picture with such
metadata is refused, whatever it holds. Prints what it finds; exits 1 then.
"""

import ipaddress
import struct
import subprocess
import sys

PICTURES = (".png", ".jpg", ".jpeg", ".ico", ".gif", ".webp", ".svg", ".tif", ".tiff")

# Chunks that hold text, EXIF or a time. The rest are the picture itself.
PNG_METADATA = {b"tEXt", b"zTXt", b"iTXt", b"eXIf", b"tIME"}


def png(data: bytes) -> list[str]:
    found, place = [], 8
    while place + 8 <= len(data):
        (length,) = struct.unpack(">I", data[place : place + 4])
        kind = data[place + 4 : place + 8]
        if kind in PNG_METADATA:
            found.append(f"PNG chunk {kind.decode()}")
        place += 12 + length
    return found


def jpeg(data: bytes) -> list[str]:
    found, place = [], 2
    while place + 4 <= len(data) and data[place] == 0xFF:
        marker = data[place + 1]
        if marker in (0xD9, 0xDA):  # the end, or the picture itself
            break
        (length,) = struct.unpack(">H", data[place + 2 : place + 4])
        if marker == 0xE1:
            found.append("JPEG EXIF or XMP (APP1)")
        elif marker == 0xED:
            found.append("JPEG IPTC (APP13)")
        elif marker == 0xFE:
            found.append("JPEG comment")
        place += 2 + length
    return found


def ico(data: bytes) -> list[str]:
    found = []
    (count,) = struct.unpack("<H", data[4:6])
    for entry in range(count):
        size, offset = struct.unpack("<II", data[6 + 16 * entry + 8 : 6 + 16 * entry + 16])
        image = data[offset : offset + size]
        if image.startswith(b"\x89PNG\r\n\x1a\n"):
            found += [f"{what} in icon {entry}" for what in png(image)]
    return found


def gif(data: bytes) -> list[str]:
    found = []
    if b"\x21\xfe" in data:
        found.append("GIF comment")
    if b"XMP DataXMP" in data:
        found.append("GIF XMP")
    return found


def webp(data: bytes) -> list[str]:
    found, place = [], 12
    while place + 8 <= len(data):
        kind = data[place : place + 4]
        (length,) = struct.unpack("<I", data[place + 4 : place + 8])
        if kind in (b"EXIF", b"XMP "):
            found.append(f"WebP {kind.decode().strip()}")
        place += 8 + length + (length & 1)
    return found


def svg(data: bytes) -> list[str]:
    text = data.decode("utf-8", "replace").lower()
    return [f"SVG {what}" for what in ("<metadata", "rdf:", "dc:creator", "inkscape:") if what in text]


def metadata(name: str, data: bytes) -> list[str]:
    name = name.lower()
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return png(data)
    if data.startswith(b"\xff\xd8"):
        return jpeg(data)
    if name.endswith(".ico") and data[:4] == b"\x00\x00\x01\x00":
        return ico(data)
    if data.startswith((b"GIF87a", b"GIF89a")):
        return gif(data)
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return webp(data)
    if name.endswith(".svg"):
        return svg(data)
    if name.endswith((".tif", ".tiff")):
        return ["TIFF, which is EXIF itself"]
    return []


def git(*args: str) -> bytes:
    return subprocess.run(["git", *args], check=True, capture_output=True).stdout


def pictures(history: bool) -> int:
    if history:
        listing = git("rev-list", "--all", "--objects").decode().splitlines()
        objects = {}
        for line in listing:
            sha, _, name = line.partition(" ")
            if name.lower().endswith(PICTURES):
                objects.setdefault(sha, name)
    else:
        listing = git("ls-files", "-s", "-z").decode().split("\0")
        objects = {}
        for line in filter(None, listing):
            info, _, name = line.partition("\t")
            if name.lower().endswith(PICTURES):
                objects[info.split()[1]] = name
    bad = 0
    for sha, name in sorted(objects.items(), key=lambda item: item[1]):
        for what in metadata(name, git("cat-file", "blob", sha)):
            print(f"{name} ({sha[:12]}): {what}")
            bad += 1
    if bad == 0:
        print(f"no metadata in {len(objects)} pictures")
    return 1 if bad else 0


# A machine's own: global, unique local, or link local (which may hold the
# network card's serial). The documentation ranges are left out, and so is
# one made-up address that an old test of the node used.
# Written as numbers, so that the history scan does not find them here.
OWN = [ipaddress.ip_network((first << 112, bits)) for first, bits in ((0x2000, 3), (0xFC00, 7), (0xFE80, 10))]
NOT_A_MACHINE = [ipaddress.ip_network(n) for n in ("2001:db8::/32", "3fff::/20", "2001:ff::1/128")]


def ipv6() -> int:
    found = set()
    for line in sys.stdin:
        candidate = line.strip().rstrip(":")
        try:
            address = ipaddress.IPv6Address(candidate)
        except ValueError:
            continue
        if any(address in n for n in OWN) and not any(address in n for n in NOT_A_MACHINE):
            found.add(candidate)
    for address in sorted(found):
        print(address)
    return 1 if found else 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["pictures"]:
        sys.exit(pictures("--history" in sys.argv))
    if sys.argv[1:2] == ["ipv6"]:
        sys.exit(ipv6())
    sys.exit(__doc__)
