#!/usr/bin/env python3
"""Compare the rs-rich Python API with the last `python-v…` release (#965 item 9).

The Python counterpart of `cargo-semver-checks`: the snapshot is the stubs
(`crates/rich-py/python/rs_rich/_native.pyi`) and the `__all__` of every
public module, read from source (no wheel needed). The release runs it on
the Linux x86-64 wheel's job (rab.yml):

    python3 scripts/python_api_diff.py                 # against the last python-v tag
    python3 scripts/python_api_diff.py --base REF      # against any git ref

It prints what was added and removed. A removed or changed **stable** name
(see `rs_rich._stability`) fails unless the version in pyproject.toml is a
major bump over the base's (for 0.x, a minor bump: SemVer's rule for 0.y.z).
A removed **provisional** name is reported but allowed in a minor release.
"""

from __future__ import annotations

import argparse
import ast
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
PACKAGE = PurePosixPath("crates/rich-py/python/rs_rich")
PYPROJECT = "crates/rich-py/pyproject.toml"


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def read_tree(ref: str | None) -> dict[str, str]:
    """{path: text} of the package's Python files and pyproject at `ref`
    (the working tree when `ref` is None)."""
    files = {}
    if ref is None:
        for path in sorted((ROOT / PACKAGE).rglob("*.py*")):
            if path.suffix in (".py", ".pyi"):
                files[path.relative_to(ROOT).as_posix()] = path.read_text(encoding="utf-8")
        files[PYPROJECT] = (ROOT / PYPROJECT).read_text(encoding="utf-8")
        return files
    for path in git("ls-tree", "-r", "--name-only", ref, str(PACKAGE)).splitlines():
        if path.endswith((".py", ".pyi")):
            files[path] = git("show", f"{ref}:{path}")
    files[PYPROJECT] = git("show", f"{ref}:{PYPROJECT}")
    return files


def parameters(args: ast.arguments) -> tuple[str, ...]:
    """A function's parameters as `name`, `name=` (has a default), `*name`
    and `**name`, keyword-only ones after a `*` marker."""
    out = []
    positional = list(args.posonlyargs) + list(args.args)
    defaults = [None] * (len(positional) - len(args.defaults)) + list(args.defaults)
    for arg, default in zip(positional, defaults):
        if arg.arg in ("self", "cls"):
            continue
        out.append(arg.arg + ("=" if default is not None else ""))
    if args.vararg:
        out.append("*" + args.vararg.arg)
    elif args.kwonlyargs:
        out.append("*")
    for arg, default in zip(args.kwonlyargs, args.kw_defaults):
        out.append(arg.arg + ("=" if default is not None else ""))
    if args.kwarg:
        out.append("**" + args.kwarg.arg)
    return tuple(out)


def stub_api(text: str) -> dict[str, tuple[str, ...] | None]:
    """{name: parameters or None} for the stubs: functions, classes (their
    constructor), and `Class.member` for each public member."""
    api: dict[str, tuple[str, ...] | None] = {}
    for node in ast.parse(text).body:
        if isinstance(node, ast.FunctionDef) and not node.name.startswith("_"):
            api[node.name] = parameters(node.args)
        elif isinstance(node, ast.ClassDef) and not node.name.startswith("_"):
            api[node.name] = None
            for item in node.body:
                if isinstance(item, ast.FunctionDef):
                    if item.name in ("__new__", "__init__"):
                        api[node.name] = parameters(item.args)
                    elif not item.name.startswith("_"):
                        api[f"{node.name}.{item.name}"] = parameters(item.args)
                elif isinstance(item, ast.AnnAssign) and isinstance(item.target, ast.Name):
                    if not item.target.id.startswith("_"):
                        api[f"{node.name}.{item.target.id}"] = None
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            if not node.target.id.startswith("_"):
                api[node.target.id] = None
    return api


def module_name(path: str) -> str:
    parts = list(PurePosixPath(path).relative_to(PACKAGE.parent).with_suffix("").parts)
    if parts[-1] == "__init__":
        parts = parts[:-1]
    return ".".join(parts)


def exported(text: str) -> list[str]:
    """A module's `__all__`, as written (list literals and `+=`/`.append`)."""
    names: list[str] = []
    for node in ast.walk(ast.parse(text)):
        if isinstance(node, (ast.Assign, ast.AugAssign)):
            targets = node.targets if isinstance(node, ast.Assign) else [node.target]
            if any(isinstance(t, ast.Name) and t.id == "__all__" for t in targets):
                try:
                    names += list(ast.literal_eval(node.value))
                except ValueError:
                    pass
        elif (isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute)
              and isinstance(node.func.value, ast.Name) and node.func.value.id == "__all__"
              and node.func.attr in ("append", "extend") and node.args):
            try:
                value = ast.literal_eval(node.args[0])
            except ValueError:
                continue
            names += [value] if isinstance(value, str) else list(value)
    return names


def provisional(files: dict[str, str]) -> dict[str, tuple[str, ...] | None]:
    text = files.get(str(PACKAGE / "_stability.py"))
    if text is None:
        return {}
    for node in ast.parse(text).body:
        if isinstance(node, ast.AnnAssign) and getattr(node.target, "id", "") == "PROVISIONAL":
            return ast.literal_eval(node.value)
    return {}


def snapshot(files: dict[str, str]) -> dict[str, tuple[str, ...] | None]:
    """Every public name: `module.name` for each module's `__all__`, and
    `_native:Name` for the stubs (signatures included)."""
    api: dict[str, tuple[str, ...] | None] = {}
    for path, text in files.items():
        if path.endswith("_native.pyi"):
            for name, params in stub_api(text).items():
                api[f"_native:{name}"] = params
        elif path.endswith(".py"):
            module = module_name(path)
            if any(part.startswith("_") for part in module.split(".")[1:]):
                continue
            for name in exported(text):
                api[f"{module}.{name}"] = None
    return api


def version(files: dict[str, str]) -> tuple[int, ...]:
    found = re.search(r'^version\s*=\s*"(\d+)\.(\d+)\.(\d+)', files[PYPROJECT], re.MULTILINE)
    return tuple(int(part) for part in found.groups())


def breaking_allowed(old: tuple[int, ...], new: tuple[int, ...]) -> bool:
    """A major bump (for 0.x, a minor one) may remove stable names."""
    if new[0] != old[0]:
        return new[0] > old[0]
    return old[0] == 0 and new[1] > old[1]


def is_stable(key: str, table: dict[str, tuple[str, ...] | None], exports: dict[str, set[str]]) -> bool:
    """Whether a snapshot key is a stable name. `rs_rich._native` is private:
    a stub's name (and its members' signatures) counts where a stable
    module exports it under the same name, and not otherwise."""
    if key.startswith("_native:"):
        name = key.split(":", 1)[1].split(".")[0]
        return any(is_stable(f"{module}.{name}", table, exports) for module in exports.get(name, ()))
    module, _, name = key.rpartition(".")
    if module in table:
        names = table[module]
        return not (names is None or name in names)
    return True


def split(params: tuple[str, ...]) -> tuple[list[tuple[str, bool]], dict[str, bool], bool, bool]:
    """(positional [(name, optional)], keyword-only {name: optional},
    has *args, has **kwargs) of a `parameters()` tuple."""
    positional: list[tuple[str, bool]] = []
    keyword: dict[str, bool] = {}
    star = double = keyword_only = False
    for param in params:
        if param.startswith("**"):
            double = True
        elif param.startswith("*"):
            star = param != "*"
            keyword_only = True
        elif keyword_only:
            keyword[param.rstrip("=")] = param.endswith("=")
        else:
            positional.append((param.rstrip("="), param.endswith("=")))
    return positional, keyword, star, double


def compatible(old: tuple[str, ...], new: tuple[str, ...]) -> bool:
    """Whether every call valid against `old` is still valid against `new`
    and binds the same way: the old positional parameters stay first, in
    order; nothing optional becomes required; a new parameter is optional;
    a keyword-only one may become positional (after the old ones), not the
    reverse; `*args` and `**kwargs` stay, and nothing new goes before an
    old `*args`."""
    old_pos, old_kw, old_star, old_double = split(old)
    new_pos, new_kw, new_star, new_double = split(new)
    if (old_star and not new_star) or (old_double and not new_double):
        return False
    if [name for name, _ in new_pos[: len(old_pos)]] != [name for name, _ in old_pos]:
        return False
    if any(old_opt and not new_opt for (_, old_opt), (_, new_opt) in zip(old_pos, new_pos)):
        return False
    extra = dict(new_pos[len(old_pos):])
    if old_star and extra:
        return False
    if any(not optional and name not in old_kw for name, optional in extra.items()):
        return False
    for name, old_opt in old_kw.items():
        new_opt = new_kw.get(name, extra.get(name))
        if new_opt is None or (old_opt and not new_opt):
            return False
    return all(optional or name in old_kw for name, optional in new_kw.items())


def compare(old_files, new_files):
    """(added, removed, changed, breaks) between two trees."""
    old, new = snapshot(old_files), snapshot(new_files)
    table = provisional(new_files) or provisional(old_files)
    exports: dict[str, set[str]] = {}
    for key in list(old) + list(new):
        if not key.startswith("_native:"):
            module, _, name = key.rpartition(".")
            exports.setdefault(name, set()).add(module)
    added = sorted(set(new) - set(old))
    removed = sorted(set(old) - set(new))
    changed = sorted(
        key for key in set(old) & set(new)
        if old[key] is not None and new[key] is not None and not compatible(old[key], new[key])
    )
    breaks = [key for key in removed + changed if is_stable(key, table, exports)]
    return added, removed, changed, breaks


def last_release() -> str | None:
    tags = [t for t in git("tag", "--list", "python-v*", "--sort=-v:refname").splitlines() if t]
    return tags[0] if tags else None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", help="the ref to compare with (default: the last python-v tag)")
    args = parser.parse_args()
    base = args.base or last_release()
    if base is None:
        print("no python-v release to compare with")
        return 0
    old_files, new_files = read_tree(base), read_tree(None)
    added, removed, changed, breaks = compare(old_files, new_files)
    old_version, new_version = version(old_files), version(new_files)
    print(f"rs-rich Python API: {base} ({'.'.join(map(str, old_version))}) -> working tree "
          f"({'.'.join(map(str, new_version))})")
    for title, keys in (("added", added), ("removed", removed), ("parameters removed or changed", changed)):
        if keys:
            print(f"{title} ({len(keys)}):")
            for key in keys:
                print(f"  {key}")
    if breaks and not breaking_allowed(old_version, new_version):
        print(f"error: {len(breaks)} stable name(s) removed or changed in a release that is not a major "
              "bump; deprecate them first (docs/python/stability.md)", file=sys.stderr)
        return 1
    print("ok" if not breaks else f"ok: {len(breaks)} breaking change(s) in a major bump")
    return 0


if __name__ == "__main__":
    sys.exit(main())
