"""Fails if a Windows program holds a short folder name, such as AWS-LC~2.0.

Windows numbers these names in the order the folders were made, so a program
that holds one may differ from build to build. See Q129. The crypto library's
folder must be there under its long name: without it, this check would no
longer see what it is for.
"""
import pathlib
import re
import sys

SHORT = re.compile(rb"\\[A-Z0-9_-]{1,6}~[0-9][ -~]*")
EXPECTED = re.compile(rb"(?<![ -~])cargo\\registry\\src\\[a-z0-9.-]+\\aws-lc-sys-[0-9.]+\\aws-lc\\crypto")

programs = [pathlib.Path(sys.argv[1], f"{name}.exe") for name in ("scarecrowd", "scarecrow-cli", "scarecrow-release")]
wrong = False
for program in programs:
    data = program.read_bytes()
    # The texts are there with one byte a letter and with two.
    readings = (data, data[::2], data[1::2])
    found = sorted({match.group(0).decode() for text in readings for match in SHORT.finditer(text)})
    if found:
        wrong = True
        print(f"{program.name} holds short folder names:", *found, sep="\n  ", file=sys.stderr)
    if not any(EXPECTED.search(text) for text in readings):
        wrong = True
        print(f"{program.name} does not name the crypto library's folder as expected", file=sys.stderr)
if wrong:
    sys.exit(1)
print("no short folder names in the programs")
