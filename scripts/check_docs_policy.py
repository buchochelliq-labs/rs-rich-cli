#!/usr/bin/env python3
"""The stable set's documentation policy (#967), checked from the sources.

The stable set is `api/stable.toml`. For each crate there:

- its `src/lib.rs` denies `missing_docs` and `missing_debug_implementations`
  (D1, D3);
- an exception to either lint is an item-level
  `#[expect(<lint>, reason = "...")]`: no `allow`, no module- or crate-level
  attribute, and no exception without a `reason` (D2);
- every exception and every `#[doc(hidden)]` item is listed in
  `api/docs-exceptions.toml`, a hidden item with the reason it is hidden, so
  a new one shows in the pull request's diff and is reviewed (D2);
- a README with Rust blocks is compiled as doctests
  (`#[cfg(doctest)] #[doc = include_str!("../README.md")]`), and no README
  block is `ignore` (D7);
- a crate with features has `[package.metadata.docs.rs]` and
  `#![cfg_attr(docsrs, feature(doc_cfg))]` (D5).

    python3 scripts/check_docs_policy.py              # check; exit 1 on a breach
    python3 scripts/check_docs_policy.py --list       # every exception and hidden item
    python3 scripts/check_docs_policy.py --doc-args rs-rich
        # the `cargo doc` feature arguments of the crate's docs.rs metadata,
        # for CI's `docs` job (one list of features, the manifest's)

CONTRIBUTING.md, "API conventions", "Documentation", states the policy.
"""

import argparse
from collections import Counter
from pathlib import Path
import re
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent
STABLE = ROOT / "api" / "stable.toml"
EXCEPTIONS = ROOT / "api" / "docs-exceptions.toml"

LINTS = ("missing_docs", "missing_debug_implementations")
ITEM = re.compile(
    r"^(?:pub(?:\([^)]*\))?\s+)?(?:(?:unsafe|async|const|default|extern\s+\"[^\"]*\")\s+)*"
    r"(fn|struct|enum|union|mod|type|trait|const|static)\s+(\w+)"
)
USE = re.compile(r"^(?:pub(?:\([^)]*\))?\s+)?use\s+(.+?);?\s*$")
MACRO = re.compile(r"^macro_rules!\s*(\w+)")
FIELD = re.compile(r"^(?:pub(?:\([^)]*\))?\s+)?(?:r#)?(\w+)\s*:(?!:)")
VARIANT = re.compile(r"^(\w+)\s*(?:[({,]|$)")


def load_stable(root=ROOT):
    """{crate name: crate directory} of the stable set."""
    data = tomllib.loads((root / "api" / "stable.toml").read_text(encoding="utf-8"))
    return {name: root / path for name, path in data["crates"].items()}


def attribute_at(lines, i):
    """The attribute starting on line `i` (it may span lines), and the index
    of the line after it."""
    text = ""
    depth = 0
    j = i
    while j < len(lines):
        line = re.sub(r'"(?:\\.|[^"\\])*"', '""', lines[j])
        text += lines[j].strip() + " "
        depth += line.count("[") - line.count("]")
        j += 1
        if depth <= 0:
            break
    return text.strip(), j


def item_after(lines, j):
    """The name of the item the attributes before line `j` belong to."""
    while j < len(lines):
        stripped = lines[j].strip()
        if not stripped or stripped.startswith("//"):
            j += 1
            continue
        if stripped.startswith("#["):
            _, j = attribute_at(lines, j)
            continue
        break
    else:
        return "?"
    line = lines[j].strip()
    if match := ITEM.match(line):
        return match.group(2)
    if match := MACRO.match(line):
        return match.group(1) + "!"
    if match := USE.match(line):
        path = match.group(1)
        if " as " in path:
            return path.rsplit(" as ", 1)[1].strip()
        return path.rsplit("::", 1)[-1].strip()
    if line.startswith("impl"):
        return re.sub(r"\s+", " ", line.rstrip("{").strip())
    if match := FIELD.match(line):
        return match.group(1)
    if match := VARIANT.match(line):
        return match.group(1)
    return line


def scan(path):
    """(exceptions, hidden, problems) of one source file. An exception is
    (item, lint, reason); a hidden item its name."""
    lines = path.read_text(encoding="utf-8").split("\n")
    exceptions, hidden, problems = [], [], []
    rel = path.relative_to(ROOT).as_posix() if path.is_relative_to(ROOT) else str(path)
    i = 0
    while i < len(lines):
        stripped = lines[i].strip()
        if not stripped.startswith("#"):
            i += 1
            continue
        text, after = attribute_at(lines, i)
        inner = stripped.startswith("#![")
        named = [lint for lint in LINTS if re.search(rf"\b{lint}\b", text)]
        level = re.match(r"#!?\[\s*(allow|expect|warn|deny|forbid)\s*\(", text)
        if named and level:
            kind = level.group(1)
            if inner:
                if not (kind == "deny" and path.name == "lib.rs"):
                    problems.append(f"{rel}:{i + 1}: `{text}`: a module- or crate-level {kind} (only item-level `expect` is allowed)")
            elif kind == "allow":
                problems.append(f"{rel}:{i + 1}: `{text}`: `allow` (use `#[expect({named[0]}, reason = \"...\")]`)")
            elif kind == "expect":
                reason = re.search(r'reason\s*=\s*"([^"]*)"', text)
                item = item_after(lines, after)
                if not reason or not reason.group(1).strip():
                    problems.append(f"{rel}:{i + 1}: `expect` on `{item}` without a `reason`")
                for lint in named:
                    exceptions.append((item, lint, reason.group(1).strip() if reason else ""))
        if re.search(r"\bdoc\s*\(\s*hidden\s*\)", text) and not inner:
            hidden.append(item_after(lines, after))
        i = after
    return exceptions, hidden, problems


def readme_blocks(readme):
    """The info strings of a README's fenced code blocks."""
    infos = []
    fence = None
    for line in readme.read_text(encoding="utf-8").split("\n"):
        match = re.match(r"^\s*(```+|~~~+)\s*(.*)$", line)
        if not match:
            continue
        if fence is None:
            fence = match.group(1)
            infos.append(match.group(2).strip())
        elif match.group(1).startswith(fence) and not match.group(2).strip():
            fence = None
    return infos


def is_rust(info):
    """Whether rustdoc compiles a block with this info string: no info, or
    `rust` and rustdoc's attributes only."""
    words = [w for w in re.split(r"[,\s]+", info) if w]
    known = {"rust", "ignore", "no_run", "should_panic", "compile_fail", "edition2015",
             "edition2018", "edition2021", "edition2024", "standalone_crate"}
    return all(w in known or w.startswith("edition") for w in words)


def check_crate(name, directory, problems):
    """Check one crate; append to `problems`. Returns (exceptions, hidden)
    as {(file, item): ...} records."""
    lib = directory / "src" / "lib.rs"
    text = lib.read_text(encoding="utf-8")
    for lint in LINTS:
        if not re.search(rf"^#!\[deny\({lint}\)\]", text, re.M):
            problems.append(f"{name}: src/lib.rs has no `#![deny({lint})]`")
    manifest = tomllib.loads((directory / "Cargo.toml").read_text(encoding="utf-8"))
    features = [f for f in manifest.get("features", {}) if f != "default"]
    docs_rs = manifest.get("package", {}).get("metadata", {}).get("docs", {}).get("rs")
    if features and docs_rs is None:
        problems.append(f"{name}: has features but no [package.metadata.docs.rs]")
    if features and "feature(doc_cfg)" not in text:
        problems.append(f"{name}: has features but no `#![cfg_attr(docsrs, feature(doc_cfg))]`")
    readme = directory / "README.md"
    if readme.exists():
        infos = readme_blocks(readme)
        for info in infos:
            if "ignore" in re.split(r"[,\s]+", info):
                problems.append(f"{name}: README.md has an `ignore` block (`{info}`): tag it `text`, or make it compile")
        if any(is_rust(info) for info in infos):
            sources = "\n".join(p.read_text(encoding="utf-8") for p in (directory / "src").rglob("*.rs"))
            if not re.search(r'#\[cfg\((?:all\()?doctest[^\]]*\]\s*(?:///[^\n]*\n\s*)*#\[doc = include_str!\("\.\./README\.md"\)\]', sources) and \
                    not re.search(r'#\[doc = include_str!\("\.\./README\.md"\)\]', sources):
                problems.append(f"{name}: README.md has Rust blocks that are not compiled (`#[cfg(doctest)] #[doc = include_str!(\"../README.md\")]`)")
    exceptions, hidden = Counter(), Counter()
    for path in sorted((directory / "src").rglob("*.rs")):
        found, hid, bad = scan(path)
        problems.extend(bad)
        rel = path.relative_to(ROOT).as_posix()
        for item, lint, reason in found:
            exceptions[(rel, item, lint)] += 1
        for item in hid:
            hidden[(rel, item)] += 1
    return exceptions, hidden


def load_allowlist(root=ROOT):
    data = tomllib.loads((root / "api" / "docs-exceptions.toml").read_text(encoding="utf-8"))
    return data.get("expect", []), data.get("hidden", [])


def compare(exceptions, hidden, listed_expect, listed_hidden, problems):
    """The source against api/docs-exceptions.toml, both ways."""
    want = Counter()
    for entry in listed_expect:
        want[(entry["file"], entry["item"], entry["lint"])] += 1
    for key in sorted((exceptions - want).keys()):
        problems.append(f"{key[0]}: `#[expect({key[2]})]` on `{key[1]}` is not listed in api/docs-exceptions.toml")
    for key in sorted((want - exceptions).keys()):
        problems.append(f"api/docs-exceptions.toml lists `expect({key[2]})` on `{key[1]}` in {key[0]}, which the source does not have")
    want = Counter()
    for entry in listed_hidden:
        if not str(entry.get("reason", "")).strip():
            problems.append(f"api/docs-exceptions.toml: the hidden items of {entry['file']} have no `reason`")
        for item in entry["items"]:
            want[(entry["file"], item)] += 1
    for key in sorted((hidden - want).keys()):
        problems.append(f"{key[0]}: `#[doc(hidden)]` `{key[1]}` is not listed in api/docs-exceptions.toml (with why it is hidden)")
    for key in sorted((want - hidden).keys()):
        problems.append(f"api/docs-exceptions.toml lists hidden `{key[1]}` in {key[0]}, which the source does not hide")


def doc_args(directory):
    """`cargo doc` arguments for the features of a crate's docs.rs metadata."""
    manifest = tomllib.loads((directory / "Cargo.toml").read_text(encoding="utf-8"))
    meta = manifest.get("package", {}).get("metadata", {}).get("docs", {}).get("rs", {})
    args = []
    if meta.get("all-features"):
        args.append("--all-features")
    if meta.get("no-default-features"):
        args.append("--no-default-features")
    if meta.get("features"):
        args += ["--features", ",".join(meta["features"])]
    return args


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--list", action="store_true", help="print every exception and hidden item")
    parser.add_argument("--doc-args", metavar="CRATE", help="print the crate's docs.rs feature arguments")
    args = parser.parse_args(argv)
    stable = load_stable()
    if args.doc_args:
        if args.doc_args not in stable:
            sys.exit(f"{args.doc_args} is not in api/stable.toml")
        print(" ".join(doc_args(stable[args.doc_args])))
        return 0
    problems = []
    exceptions, hidden = Counter(), Counter()
    for name, directory in stable.items():
        if not (directory / "Cargo.toml").exists():
            problems.append(f"api/stable.toml: {name}'s {directory} has no Cargo.toml")
            continue
        package = tomllib.loads((directory / "Cargo.toml").read_text(encoding="utf-8"))["package"]["name"]
        if package != name:
            problems.append(f"api/stable.toml: {directory} is {package}, not {name}")
        e, h = check_crate(name, directory, problems)
        exceptions += e
        hidden += h
    if args.list:
        for (file, item, lint), n in sorted(exceptions.items()):
            print(f"expect({lint})  {file}  {item}" + (f"  x{n}" if n > 1 else ""))
        for (file, item), n in sorted(hidden.items()):
            print(f"doc(hidden)  {file}  {item}" + (f"  x{n}" if n > 1 else ""))
        return 0
    listed_expect, listed_hidden = load_allowlist()
    compare(exceptions, hidden, listed_expect, listed_hidden, problems)
    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if problems:
        print(f"\n{len(problems)} breach(es) of the documentation policy (CONTRIBUTING.md, \"Documentation\").", file=sys.stderr)
        return 1
    print(f"{len(stable)} stable crates: lints on, {sum(exceptions.values())} exception(s) and {sum(hidden.values())} hidden item(s), each listed with a reason.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
