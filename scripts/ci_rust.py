"""The Rust version CI builds, lints and publishes with: one, written out.

Every workflow installs a named version, not `stable`: a new Rust release
brings new lints, and with `-D warnings` it would fail main and every open
pull request on the day it comes out. Upgrading is a pull request of its own:

    python3 scripts/ci_rust.py --set 1.102.0

Then fix what its clippy finds. With no argument this checks that every
workflow names the same version (CI's `release-tests` job runs it).

Not covered, on purpose: the MSRV and lumis toolchains and the pinned
nightlies, which workflows read from the manifests and api/tools.toml; rab's
installed files; and the workflows in FOLLOWS_STABLE.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent

# Workflows that must build with what users have today, and block no one.
FOLLOWS_STABLE = {"marketplace-live.yml"}
# The kit's (`release.py vendored` refuses an edit).
VENDORED = {"rab-build.yml"}

VERSION = r"\d+\.\d+\.\d+"
# `uses: dtolnay/rust-toolchain@X`, or `toolchain: X` under a commit pin. A
# value that is an expression (`${{ ... }}`) or a nightly is another toolchain.
SITE = re.compile(rf"(dtolnay/rust-toolchain@|^\s+toolchain:\s+)(stable|{VERSION})(?=\s|$)", re.M)


def workflows(root: Path) -> list[Path]:
    return [
        path
        for path in sorted((root / ".github/workflows").glob("*.yml"))
        if path.name not in FOLLOWS_STABLE | VENDORED
    ]


def sites(root: Path) -> list[tuple[str, int, str]]:
    """(workflow, line, version) for every place that names CI's Rust."""
    found = []
    for path in workflows(root):
        text = path.read_text(encoding="utf-8")
        for match in SITE.finditer(text):
            line = text.count("\n", 0, match.start(2)) + 1
            found.append((path.name, line, match.group(2)))
    return found


def problems(root: Path) -> list[str]:
    found = sites(root)
    if not found:
        return ["no workflow names a Rust version: has the pin's spelling changed?"]
    out = [f"{name}:{line}: `stable` moves on its own; name a version" for name, line, v in found if v == "stable"]
    versions = sorted({v for _, _, v in found if v != "stable"})
    if len(versions) > 1:
        out.append(f"the workflows name several versions ({', '.join(versions)}): run scripts/ci_rust.py --set X.Y.Z")
    return out


def set_version(root: Path, version: str) -> int:
    changed = 0
    for path in workflows(root):
        text = path.read_text(encoding="utf-8")
        new = SITE.sub(lambda m: m.group(1) + version, text)
        if new != text:
            path.write_text(new, encoding="utf-8")
            changed += 1
    return changed


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--set", metavar="X.Y.Z", help="write this version into every workflow")
    args = parser.parse_args()
    if args.set:
        if not re.fullmatch(VERSION, args.set):
            parser.error(f"{args.set!r} is not a full version, X.Y.Z")
        print(f"{set_version(ROOT, args.set)} workflow(s) changed")
    if found := problems(ROOT):
        print("\n".join(found), file=sys.stderr)
        return 1
    named = sites(ROOT)
    print(f"CI's Rust is {named[0][2]}, in {len(named)} places")
    return 0


if __name__ == "__main__":
    sys.exit(main())
