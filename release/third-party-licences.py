"""Prints the licence texts of every library in the release binaries.

    third-party-licences.py <target> <package>...

Their licences ask for this. Run from the repository root, after
`cargo fetch`. The order is fixed, so the output is the same on each build.
"""

import json
import pathlib
import subprocess
import sys

TARGET, *BINARIES = sys.argv[1:]
NAMES = ("licen", "copying", "notice", "copyright")


def cargo(*arguments):
    command = ["cargo", *arguments]
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


# The same bytes on every system.
sys.stdout.reconfigure(encoding="utf-8", newline="\n")

metadata = json.loads(
    cargo("metadata", "--frozen", "--format-version=1", f"--filter-platform={TARGET}")
)
packages = {(p["name"], p["version"]): p for p in metadata["packages"]}

# What the binaries are linked with: "name vVERSION" on each line.
tree = cargo(
    "tree", "--frozen", "--prefix=none", "--no-dedupe", "--edges=normal",
    "--format={p}", f"--target={TARGET}", *(f"--package={name}" for name in BINARIES),
)
linked = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
linked = sorted((name, version.removeprefix("v")) for name, version in linked)

printed = {}


def section(title, licence, files):
    print("=" * 78)
    print(f"{title}\nLicence: {licence}")
    for name, path in files:
        text = path.read_text(encoding="utf-8", errors="replace").strip()
        first = printed.setdefault(text, title.splitlines()[0])
        if first == title.splitlines()[0]:
            print(f"\n--- {name}\n\n{text}")
        else:
            print(f"\n--- {name}: the same text as under {first}")
    print()


def licence_files(root):
    return sorted(
        (path.relative_to(root).as_posix(), path)
        for path in root.rglob("*")
        if path.is_file()
        and path.name.lower().startswith(NAMES)
        and path.suffix.lower() in ("", ".md", ".txt", ".mit", ".apache")
    )


print("Scarecrow's release binaries contain the libraries below.\n")
randomx = pathlib.Path("crates/sc-pow/vendor/RandomX")
section("RandomX", "BSD-3-Clause", [("LICENSE", randomx / "LICENSE")])
missing = []
for package in (packages[key] for key in linked):
    if package["source"] is None:
        continue
    files = licence_files(pathlib.Path(package["manifest_path"]).parent)
    if not files:
        missing.append(package["name"])
    title = f"{package['name']} {package['version']}"
    if package["authors"]:
        title += "\nAuthors: " + ", ".join(package["authors"])
    section(title, package["license"], files)
if missing:
    print("no licence file in: " + ", ".join(missing), file=sys.stderr)
