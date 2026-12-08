#!/usr/bin/env python3
"""Write crates/rich-py/THIRD_PARTY.md: the notices the `rs-rich` wheel carries.

The wheel's `_native` module links every crate in the binding's dependency
graph (crates/rich-py/Cargo.lock, with the features the published wheel is
built with), and some of our own crates bundle third-party files (the
vendored xterm.js, the FIGlet font, the PNG renderer's fonts, the Textual
palettes). PEP 639's `license-files` (crates/rich-py/pyproject.toml) puts
this file in every wheel and the sdist beside the package's own LICENSE
(#965 item 21).

    python3 scripts/gen_python_notices.py           # rewrite the file
    python3 scripts/gen_python_notices.py --check   # fail if it is stale

The file lists each third-party crate with its version and licence
expression, then each distinct licence text the crates ship, once, with
the crates that ship it. The graph covers every target (a superset of any
one wheel's). Run it again after a change to crates/rich-py/Cargo.lock or
to the binding's features.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "crates/rich-py/Cargo.toml"
OUTPUT = ROOT / "crates/rich-py/THIRD_PARTY.md"

# Files of our own crates that carry someone else's notice, bundled into the
# wheel through those crates (each must exist; a move fails the script).
BUNDLED = [
    ("xterm.js and its fit addon, served by `rs_rich.tui.serve` (rs-rich-web)",
     ["crates/rich-web/assets/xterm/LICENSE-xterm", "crates/rich-web/assets/xterm/LICENSE-addon-fit"]),
    ("The FIGlet standard font (rs-rich-art), whose notice is in the font itself",
     ["crates/rich-art/fonts/README.md"]),
    ("DejaVu Sans Mono and Twemoji Mozilla, the PNG renderer's fonts (rs-rich-record, through the CLI's `png`)",
     ["crates/rich-record/fonts/LICENSE-DejaVu", "crates/rich-record/fonts/LICENSE-Twemoji"]),
    ("Textual's palettes (rs-rich-intuituive)", ["crates/rich-intuituive/THIRD_PARTY.md"]),
]

LICENSE_NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")
APACHE_END = "END OF TERMS AND CONDITIONS"


def is_apache(text: str) -> bool:
    head = " ".join(text[:400].split())
    return "Apache License" in head and "Version 2.0" in head and APACHE_END in text


# The Apache License 2.0's copies differ only in layout and in the optional
# appendix after the terms (copyright notices are in NOTICE files, kept as
# they are), so its terms are written once, under this key.
APACHE = "Apache License 2.0"


def metadata() -> dict:
    out = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--manifest-path", str(MANIFEST)],
        check=True, capture_output=True, text=True, cwd=ROOT,
    ).stdout
    return json.loads(out)


def linked_packages(data: dict) -> list[dict]:
    """The packages linked into the wheel: the root's normal and build
    dependencies, transitively (dev-dependencies are not shipped)."""
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    root = data["resolve"]["root"]
    seen, stack = set(), [root]
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        for dep in nodes[current]["deps"]:
            if any(kind["kind"] in (None, "build") for kind in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    return sorted((packages[i] for i in seen if i != root), key=lambda p: (p["name"], p["version"]))


def licence_files(package: dict) -> list[Path]:
    directory = Path(package["manifest_path"]).parent
    found = []
    for entry in sorted(directory.iterdir()):
        if entry.is_file() and entry.name.upper().startswith(LICENSE_NAMES):
            found.append(entry)
    if package.get("license_file"):
        named = directory / package["license_file"]
        if named.is_file() and named not in found:
            found.append(named)
    return found


def render() -> str:
    data = metadata()
    third_party = [p for p in linked_packages(data) if p["source"] is not None]
    texts: dict[str, list[str]] = {}
    apache_terms: list[str] = []
    missing = []
    for package in third_party:
        label = f"{package['name']} {package['version']}"
        files = licence_files(package)
        if not files:
            missing.append(label)
        for file in files:
            text = file.read_text(encoding="utf-8", errors="replace").strip()
            if is_apache(text):
                apache_terms.append(text[: text.index(APACHE_END) + len(APACHE_END)])
                text = APACHE
            texts.setdefault(text, []).append(label)

    lines = [
        "# Third-party notices for the rs-rich wheel",
        "",
        "<!-- Written by scripts/gen_python_notices.py; do not edit by hand. -->",
        "",
        "`rs_rich._native` is built from the rs-rich crates (MIT, see LICENSE) and",
        "links the crates below. Their licences, and the notices of the files our",
        "crates bundle, follow.",
        "",
        "## Crates",
        "",
        "| Crate | Version | Licence |",
        "|---|---|---|",
    ]
    for package in third_party:
        lines.append(f"| {package['name']} | {package['version']} | {package.get('license') or 'see its files'} |")
    lines += ["", "## Files bundled by the rs-rich crates", ""]
    for title, paths in BUNDLED:
        lines += [f"### {title}", ""]
        for relative in paths:
            text = (ROOT / relative).read_text(encoding="utf-8").strip()
            lines += [f"`{relative}`:", "", "````text", text, "````", ""]
    lines += ["## Licence texts", ""]
    if missing:
        lines += [
            "These crates ship no licence file of their own; their licence is the",
            "expression in the table above: " + ", ".join(missing) + ".",
            "",
        ]
    if apache_terms:
        # One copy of the terms: the shortest a crate ships (layout aside).
        terms = min(apache_terms, key=lambda text: (len(" ".join(text.split())), text))
        users = texts.pop(APACHE, [])
        lines += ["### Apache License 2.0", "", "Shipped (as LICENSE-APACHE or similar) by " + ", ".join(users) + ".",
                  "", "````text", terms, "````", ""]
    for number, (text, users) in enumerate(sorted(texts.items(), key=lambda item: item[1][0]), start=1):
        lines += [f"### Text {number}", "", "Shipped by " + ", ".join(users) + ".", "", "````text", text, "````", ""]
    return "\n".join(lines).rstrip() + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="fail if the committed file is stale")
    args = parser.parse_args()
    text = render()
    if args.check:
        current = OUTPUT.read_text(encoding="utf-8") if OUTPUT.exists() else ""
        if current != text:
            print(f"{OUTPUT.relative_to(ROOT)} is stale: run python3 scripts/gen_python_notices.py",
                  file=sys.stderr)
            return 1
        print(f"{OUTPUT.relative_to(ROOT)} is current")
        return 0
    OUTPUT.write_text(text, encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
