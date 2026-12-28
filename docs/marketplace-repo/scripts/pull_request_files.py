#!/usr/bin/env python3
"""Put a pull request's listings and artifacts into a checkout of its base.

    python3 scripts/pull_request_files.py --base BASE_SHA --head HEAD_SHA

check-listings.yml runs from the base branch, in a checkout of it, and
calls this so that what it checks is the pull request's while everything it
runs stays the base's: `packages/` and `artifacts/` become what they would
be once HEAD is merged into BASE, and no other file is touched. The other
files the pull request changes are only named, for the maintainer to review;
check-scripts.yml tests them, with nothing depending on its answer.

A file the pull request adds or changes there must be plain (no symbolic
link, no submodule) with a plain name: `packages/ID.json`, and below
`artifacts/` letters, digits, `.`, `_`, `+` and `-`, not starting with a
`.`. So it can neither point outside the checkout nor (`.gitattributes`)
change how the others are written out.

Only the standard library and git (2.38 or newer) are needed.
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIRECTORIES = ("packages", "artifacts")
PLAIN = re.compile(r"packages/[A-Za-z0-9][A-Za-z0-9._-]*\.json"
                   r"|artifacts(?:/[A-Za-z0-9][A-Za-z0-9._+-]*)+")
FILE_MODES = ("100644", "100755")


def git(root: Path, *args) -> str:
    result = subprocess.run(["git", "-C", str(root), *args], capture_output=True)
    if result.returncode != 0:
        raise ValueError(f"git {args[0]}: {result.stderr.decode(errors='replace').strip()}")
    return result.stdout.decode(errors="surrogateescape")


def files(root: Path, tree: str) -> dict:
    """`tree`'s files in the two directories: path to (mode, object)."""
    out = {}
    for entry in git(root, "ls-tree", "-r", "-z", "--full-tree", tree, *DIRECTORIES).split("\0"):
        if entry:
            meta, path = entry.split("\t", 1)
            mode, _, oid = meta.split(" ")
            out[path] = (mode, oid)
    return out


def merged(root: Path, base: str, head: str) -> str:
    """The tree of `head` merged into `base`."""
    result = subprocess.run(["git", "-C", str(root), "merge-tree", "--write-tree", base, head],
                            capture_output=True)
    if result.returncode == 1:
        raise ValueError("the pull request has conflicts with its base; merge the base into it")
    if result.returncode != 0:
        raise ValueError(f"git merge-tree: {result.stderr.decode(errors='replace').strip()}")
    return result.stdout.decode().split("\n", 1)[0]


def take(root: Path, base: str, head: str) -> list:
    """Replace the two directories; return the other files the pull request
    changes."""
    tree = merged(root, base, head)
    before, after = files(root, base), files(root, tree)
    for path, (mode, oid) in after.items():
        if before.get(path) == (mode, oid):
            continue
        if not PLAIN.fullmatch(path):
            raise ValueError(f"{path!r}: not a name for a listing or an artifact")
        if mode not in FILE_MODES:
            raise ValueError(f"{path}: not a plain file (mode {mode})")
    for directory in DIRECTORIES:
        shutil.rmtree(root / directory, ignore_errors=True)
        if any(path.startswith(f"{directory}/") for path in after):
            git(root, "checkout", tree, "--", directory)
    changed = git(root, "diff", "--name-only", "-z", "--no-renames", base, tree).split("\0")
    return sorted(p for p in changed if p and p.split("/", 1)[0] not in DIRECTORIES)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--base", required=True, help="the commit the pull request merges into")
    parser.add_argument("--head", required=True, help="the pull request's commit")
    args = parser.parse_args(argv)
    try:
        others = take(args.root, args.base, args.head)
    except ValueError as error:
        print(f"::error::{error}")
        return 1
    for path in others:
        print(f"::notice::{path!r} changes too: it is not used by this check, and needs a "
              "maintainer's review")
    return 0


if __name__ == "__main__":
    sys.exit(main())
