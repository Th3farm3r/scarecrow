"""Names the paths of the crypto library in the programs, plain and wide."""
import collections
import pathlib
import re
import sys

BIO = re.compile(rb"[ -~]*(?:aws-lc|AWS-LC~)[ -~]*[\\/]bio\.c")
SHORT = re.compile(rb"[A-Z0-9_-]{6}~[0-9]")
for program in sorted(pathlib.Path(sys.argv[1]).glob("*.exe")):
    data = program.read_bytes()
    for kind, text in (("plain", data), ("wide", data[::2]), ("wide+1", data[1::2])):
        found = [m.group(0).decode() for m in BIO.finditer(text)]
        short = collections.Counter(m.group(0).decode() for m in SHORT.finditer(text))
        print("TRIAL", program.name, kind, dict(short), found)
