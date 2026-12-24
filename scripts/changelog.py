#!/usr/bin/env python3
"""The changelog's fragments: one file per change, under `changelog.d/`.

Every pull request used to add its entry at the same place in
`CHANGELOG.md`, the top of `## [Unreleased]`, so two open pull requests
conflicted there almost every time. A change now adds a file of its own,
`changelog.d/<name>.md`, holding exactly what it would have put under
`## [Unreleased]`: a `### ` heading and its entries. Two pull requests
never write the same file.

    python3 scripts/changelog.py check     # CI: every fragment is well formed
    python3 scripts/changelog.py collect   # release: move them into CHANGELOG.md

`collect` puts the fragments, in the order of their names, at the end of
`## [Unreleased]` and deletes them; the release then renames that section
as before (see the `release` skill).
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FRAGMENTS = "changelog.d"
CHANGELOG = "CHANGELOG.md"
UNRELEASED = "## [Unreleased]"

# A name sorts where it belongs and says what it is: lower-case words,
# digits, dots and hyphens (`2026-12-22-noctiluca-diff-tints.md`).
NAME = re.compile(r"^[a-z0-9][a-z0-9.-]*\.md$")
CONFLICT = re.compile(r"^(<{7}|={7}|>{7})( |$)", re.M)


def fragments(root: Path) -> list[Path]:
    """The fragment files, in the order `collect` writes them."""
    directory = root / FRAGMENTS
    if not directory.is_dir():
        return []
    return sorted(p for p in directory.iterdir() if p.is_file() and p.name != "README.md")


def problems(path: Path) -> list[str]:
    """What is wrong with one fragment; empty when nothing is."""
    found = []
    if not NAME.match(path.name):
        found.append("its name is not lower-case words, digits, dots and hyphens ending in .md")
    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        return found + ["it is not UTF-8 text"]
    lines = text.splitlines()
    if not lines or not lines[0].startswith("### "):
        found.append("its first line is not a `### ` heading")
    if any(line.startswith(("# ", "## ")) for line in lines):
        found.append("it has a `#` or `##` heading: a fragment is one or more `### ` sections")
    if not any(line.strip() and not line.startswith("#") for line in lines):
        found.append("it has no entry under its heading")
    if CONFLICT.search(text):
        found.append("it has merge conflict markers")
    if text and not text.endswith("\n"):
        found.append("it does not end with a newline")
    return found


def check(root: Path) -> int:
    failed = 0
    for path in fragments(root):
        for problem in problems(path):
            print(f"{FRAGMENTS}/{path.name}: {problem}", file=sys.stderr)
            failed += 1
    changelog = root / CHANGELOG
    if not changelog.is_file() or UNRELEASED not in changelog.read_text(encoding="utf-8").splitlines():
        print(f"{CHANGELOG}: no `{UNRELEASED}` section for `collect` to fill", file=sys.stderr)
        failed += 1
    if failed:
        return 1
    print(f"{len(fragments(root))} changelog fragment(s) ok")
    return 0


def collected(changelog: str, texts: list[str]) -> str:
    """`changelog` with `texts` at the end of its Unreleased section."""
    lines = changelog.splitlines()
    start = lines.index(UNRELEASED)
    end = next(
        (i for i in range(start + 1, len(lines)) if lines[i].startswith("## ")),
        len(lines),
    )
    body = lines[start + 1 : end]
    while body and not body[-1].strip():
        body.pop()
    for text in texts:
        body += ["", *text.strip("\n").splitlines()]
    tail = lines[end:]
    out = lines[: start + 1] + body + ([""] + tail if tail else [])
    return "\n".join(out) + "\n"


def collect(root: Path) -> int:
    if check(root) != 0:
        return 1
    paths = fragments(root)
    if not paths:
        print("no fragments to collect")
        return 0
    changelog = root / CHANGELOG
    texts = [p.read_text(encoding="utf-8") for p in paths]
    changelog.write_text(collected(changelog.read_text(encoding="utf-8"), texts), encoding="utf-8")
    for path in paths:
        path.unlink()
    print(f"moved {len(paths)} fragment(s) into {CHANGELOG}'s Unreleased section")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("command", choices=["check", "collect"])
    parser.add_argument("--root", type=Path, default=ROOT, help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    return check(args.root) if args.command == "check" else collect(args.root)


if __name__ == "__main__":
    sys.exit(main())
