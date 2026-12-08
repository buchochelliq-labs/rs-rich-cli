"""Regenerate manifest-version tables, or fail CI if they are stale.

Also pins the stable crates' rustdoc links into the repository: a doc
comment in a crate of `api/stable.toml` that links a file on GitHub links it
at the crate's record tag, `<crate>-v<version>` (#967 D8, docs/BRANCHING.md),
so docs.rs shows the file as it was in that release. A version bump moves
the links with the tables.
"""

import argparse
from pathlib import Path
import re
import tomllib

ROOT = Path(__file__).resolve().parent.parent
START = "<!-- BEGIN MANIFEST VERSIONS -->"
END = "<!-- END MANIFEST VERSIONS -->"


def table(root):
    workspace = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    lines = [START, "| Package | Manifest version |", "|---|---|"]
    for member in workspace["workspace"]["members"]:
        package = tomllib.loads(
            (root / member / "Cargo.toml").read_text(encoding="utf-8")
        )["package"]
        name, version = package["name"], package["version"]
        lines.append(f"| [`{name}`](https://crates.io/crates/{name}) | `{version}` |")
    return "\n".join([*lines, END])


GITHUB_BLOB = re.compile(r"(https://github\.com/buchochelliq-labs/rs-rich-cli/(?:blob|tree)/)([^/\s)>]+)/")


def pin_links(root, check=False):
    """The stable crates' doc-comment links into the repository, at each
    crate's record tag. Returns the files that were (or would be) changed."""
    stable = tomllib.loads((root / "api" / "stable.toml").read_text(encoding="utf-8"))["crates"]
    stale = []
    for name, directory in stable.items():
        version = tomllib.loads(
            (root / directory / "Cargo.toml").read_text(encoding="utf-8")
        )["package"]["version"]
        tag = f"{name}-v{version}"
        for path in sorted((root / directory / "src").rglob("*.rs")):
            old = path.read_text(encoding="utf-8")
            lines = old.split("\n")
            for i, line in enumerate(lines):
                if line.lstrip().startswith(("//!", "///")):
                    lines[i] = GITHUB_BLOB.sub(lambda m: f"{m.group(1)}{tag}/", line)
            new = "\n".join(lines)
            if new != old:
                stale.append(path.relative_to(root).as_posix())
                if not check:
                    path.write_text(new, encoding="utf-8")
    return stale


def update(root, check=False):
    rendered = table(root)
    stale = pin_links(root, check)
    for path in [root / "README.md", root / "docs/index.md"]:
        old = path.read_text(encoding="utf-8")
        if old.count(START) != 1 or old.count(END) != 1:
            raise ValueError(f"{path}: expected one manifest-version table")
        new, count = re.subn(re.escape(START) + r".*?" + re.escape(END),
                            lambda _: rendered, old, flags=re.S)
        if count != 1:
            raise ValueError(f"{path}: invalid manifest-version markers")
        if old != new:
            stale.append(str(path.relative_to(root)))
            if not check:
                path.write_text(new, encoding="utf-8")
    if check and stale:
        print("Stale manifest versions: " + ", ".join(stale))
        print("Run python3 scripts/gen_versions.py")
        return 1
    print("Manifest-version tables match Cargo.toml files")
    return 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    raise SystemExit(update(ROOT, parser.parse_args().check))
