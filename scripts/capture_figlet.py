#!/usr/bin/env python3
"""Capture rs-rich-art's FIGlet golden file from real pyfiglet.

`crates/rich-art/tests/golden/figlet.tsv` holds what pyfiglet 1.0.4 prints
for each case below with the font rs-rich-art bundles
(`crates/rich-art/fonts/standard.flf`), and `tests/figlet_parity.rs`
asserts rs-rich-art's banners match it byte for byte. Each row is
`name<TAB>width<TAB>justify<TAB>text<TAB>output`, the text and the output
backslash-escaped (`\\n`, `\\r`, `\\t`, `\\\\`).

    python -m venv .venv-figlet
    .venv-figlet/bin/python -m pip install "pyfiglet==1.0.4"
    .venv-figlet/bin/python scripts/capture_figlet.py           # rewrite the file
    .venv-figlet/bin/python scripts/capture_figlet.py --check   # compare only

Not run in CI: the golden file is committed, and the parity test reads it.
A new case goes in `CASES`, then the file is captured again.
"""

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FONT = ROOT / "crates/rich-art/fonts/standard.flf"
GOLDEN = ROOT / "crates/rich-art/tests/golden/figlet.tsv"
PYFIGLET = "1.0.4"

# (name, width, justify, text)
CASES = [
    ("hi", 80, "left", "Hi"),
    ("rich", 80, "left", "rich"),
    ("hello_world", 80, "left", "Hello, World!"),
    ("kern_av", 80, "left", "AV"),
    ("brackets", 80, "left", "[]"),
    ("digits", 80, "left", "0123456789"),
    ("punct", 80, "left", "<>/\\|_"),
    ("narrow_wrap", 30, "left", "Hello World"),
    ("center", 40, "center", "Hi"),
    ("right", 40, "right", "Hi"),
    ("mixedcase", 80, "left", "AaBbYyZz"),
    ("space_text", 80, "left", "a b"),
    ("single", 80, "left", "W"),
    ("empty", 80, "left", ""),
    ("underscores", 80, "left", "__"),
    ("slashes", 80, "left", "//\\\\"),
    ("newline", 80, "left", "a\nb"),
    ("wrap_exact", 20, "left", "abc"),
]


def escape(value):
    return (
        value.replace("\\", "\\\\")
        .replace("\n", "\\n")
        .replace("\r", "\\r")
        .replace("\t", "\\t")
    )


def capture():
    import pyfiglet
    from importlib.metadata import version

    if version("pyfiglet") != PYFIGLET:
        sys.exit(f"pyfiglet {version('pyfiglet')} is installed; the golden file is pyfiglet {PYFIGLET}'s")
    source = FONT.read_text(encoding="utf-8")
    # The vendored font, not the copy pyfiglet ships: load it by its text.
    pyfiglet.FigletFont.preloadFont = classmethod(lambda cls, font: source)
    rows = []
    for name, width, justify, text in CASES:
        figlet = pyfiglet.Figlet(font="standard", width=width, justify=justify)
        output = figlet.renderText(text)
        rows.append("\t".join([name, str(width), justify, escape(text), escape(output)]))
    return "\n".join(rows) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="compare with the committed file, change nothing")
    args = parser.parse_args(argv)
    captured = capture()
    if args.check:
        committed = GOLDEN.read_text(encoding="utf-8").replace("\r\n", "\n")
        if committed != captured:
            sys.exit(f"{GOLDEN.relative_to(ROOT)} differs from pyfiglet {PYFIGLET}'s output")
        print(f"{GOLDEN.relative_to(ROOT)} matches pyfiglet {PYFIGLET}")
        return
    GOLDEN.write_text(captured, encoding="utf-8", newline="\n")
    print(f"wrote {GOLDEN.relative_to(ROOT)} ({len(CASES)} cases)")


if __name__ == "__main__":
    main()
