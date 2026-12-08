"""Check that every crate declares the MSRV policy's value (docs/stability.md).

The policy value is the workspace's `rust-version` (`[workspace.package]` in
the root Cargo.toml). Every workspace member inherits it
(`rust-version.workspace = true`) unless it is on ALLOWED below, the written
allowlist of 0.x crates that need more; an allowlisted crate declares its own
value, no lower than the workspace's. rs-rich-py has a workspace of its own,
so it cannot inherit: it must declare the workspace's value. The docs that
state a number must state the current ones.

Run by CI's `release-tests` job (#966); no network and no build.
"""

from __future__ import annotations

import argparse
import glob
from pathlib import Path
import re
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent

# The allowlist: crates allowed a higher `rust-version` than the workspace's,
# with the reason. Only 0.x crates belong here (docs/stability.md#msrv).
ALLOWED = {
    "rs-rich-lumis": "lumis itself needs a newer Rust than the stable set",
}

# Manifests outside the workspace that must declare the workspace's value.
OWN_WORKSPACE = ["crates/rich-py/Cargo.toml"]

# Docs that state a number. Each entry is the field that states it: a regex
# whose group is the version, and whose number it is (`None` for the
# workspace's, else an allowlisted crate's name). The field must be present
# and every match must give the current number; a bare search of the page
# would let a stale workspace minimum pass on a page that also names lumis's.
V = r"(\d+\.\d+(?:\.\d+)?)"
DOCS = {
    "docs/stability.md": [
        (rf"builds on \*\*Rust {V}\*\*", None),
        (rf"^\|[^|\n]*\blumis\b[^|\n]*\| {V} \|", "rs-rich-lumis"),
    ],
    "docs/getting-started.md": [(rf"^\| \*\*Rust\*\* \| {V} or later", None)],
    "docs/guide/ext/code-highlighters.md": [
        (rf"^\| Minimum Rust \| the workspace's \({V}\)", None),
        (rf"^\| Minimum Rust \|[^|\n]*\| {V} \|", "rs-rich-lumis"),
    ],
    "crates/rich-lumis/README.md": [(rf"Requires Rust {V}", "rs-rich-lumis")],
    "crates/rich-cli/README.md": [(rf"\*\*`lumis`\*\*[^\n]*needs Rust {V}", "rs-rich-lumis")],
}


def parse_version(text: str) -> tuple[int, ...]:
    return tuple(int(part) for part in text.split("."))


def load(path: Path) -> dict:
    with path.open("rb") as handle:
        return tomllib.load(handle)


def members(root: Path, workspace: dict) -> list[Path]:
    found = []
    excluded = {(root / item).resolve() for item in workspace.get("exclude", [])}
    for pattern in workspace.get("members", []):
        for match in sorted(glob.glob(str(root / pattern))):
            path = Path(match).resolve()
            if path not in excluded and (path / "Cargo.toml").is_file():
                found.append(path / "Cargo.toml")
    return found


def check(root: Path = ROOT) -> tuple[str, list[str]]:
    """Return the policy value and the list of problems found."""
    manifest = load(root / "Cargo.toml")
    workspace = manifest.get("workspace", {})
    value = workspace.get("package", {}).get("rust-version")
    if not isinstance(value, str):
        return "", ["Cargo.toml: [workspace.package] has no rust-version"]
    floor = parse_version(value)
    problems = []
    declared = {}

    for path in members(root, workspace):
        package = load(path).get("package", {})
        name = package.get("name", str(path))
        where = path.relative_to(root.resolve()).as_posix()
        rust = package.get("rust-version")
        if name in ALLOWED:
            if not isinstance(rust, str):
                problems.append(f"{where}: {name} is allowlisted but declares no rust-version of its own")
            elif parse_version(rust) < floor:
                problems.append(f"{where}: {name} declares {rust}, below the workspace's {value}")
            else:
                declared[name] = rust
        elif rust != {"workspace": True}:
            problems.append(
                f"{where}: {name} must inherit the workspace's rust-version "
                f"(`rust-version.workspace = true`), not {rust!r}; "
                "a crate that needs more goes on the allowlist in scripts/check_msrv.py "
                "and docs/stability.md"
            )
    for name in ALLOWED:
        if name not in declared and not any(name in p for p in problems):
            problems.append(f"scripts/check_msrv.py: {name} is allowlisted but is not a workspace member")

    for relative in OWN_WORKSPACE:
        rust = load(root / relative).get("package", {}).get("rust-version")
        if rust != value:
            problems.append(f"{relative}: rust-version is {rust!r}, not the workspace's {value!r}")

    for relative, wanted in DOCS.items():
        path = root / relative
        if not path.is_file():
            problems.append(f"{relative}: missing")
            continue
        text = path.read_text(encoding="utf-8")
        for pattern, name in wanted:
            number = value if name is None else declared.get(name)
            if not number:
                continue
            whose = "the workspace's" if name is None else f"{name}'s"
            found = re.findall(pattern, text, re.MULTILINE)
            if not found:
                problems.append(f"{relative}: no longer states {whose} minimum Rust where expected (/{pattern}/)")
            for stated in sorted(set(found) - {number}):
                problems.append(f"{relative}: states {whose} minimum Rust as {stated}, not {number}")
    return value, problems


# rs-rich-cli's features that need more than the stable set's MSRV: `lumis`
# pulls in rs-rich-lumis (its own, newer value), checked on that toolchain.
CLI_NEWER_FEATURES = ("lumis",)


def cli_features(root: Path = ROOT) -> list[str]:
    """Every rs-rich-cli feature the declared MSRV compiles: all of them but
    `default` and `CLI_NEWER_FEATURES`, read from its Cargo.toml so a new
    feature is checked without editing CI (#963 item 17)."""
    features = load(root / "crates" / "rich-cli" / "Cargo.toml").get("features", {})
    return [name for name in features if name != "default" and name not in CLI_NEWER_FEATURES]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--print", action="store_true", help="print the policy value and exit")
    parser.add_argument("--cli-features", action="store_true",
                        help="print rs-rich-cli's features the MSRV compiles, space-separated, and exit")
    args = parser.parse_args(argv)
    if args.cli_features:
        print(" ".join(cli_features()))
        return 0
    value, problems = check()
    if args.print and value:
        print(value)
    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if problems:
        return 1
    if not args.print:
        print(f"MSRV {value}: every crate agrees")
    return 0


if __name__ == "__main__":
    sys.exit(main())
