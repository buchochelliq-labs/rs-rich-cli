"""The Rich API rs_rich promises (#965 items 4 and 5): every public name of
each covered Rich module exists at the same rs_rich path, with Rich's
parameter names, kinds and defaults, checked against the real Rich at the
version UPSTREAM.toml pins. What differs is listed, each with its reason, in
crates/rich-py/rich-surface-allowlist.txt; a Rich module rs_rich does not
cover is listed in docs/python/compatibility.md, never silently absent.

Install Rich in its own virtualenv, never beside rich-cli (AGENTS.md).
"""

from __future__ import annotations

import ast
import importlib
import inspect
import pkgutil
import re
from pathlib import Path

import pytest

rich = pytest.importorskip("rich")

HERE = Path(__file__).resolve().parent
ALLOWLIST = HERE.parent / "rich-surface-allowlist.txt"
STUBS = HERE.parent / "python" / "rs_rich" / "_native.pyi"
COMPATIBILITY = HERE.parents[2] / "docs" / "python" / "compatibility.md"

# Rich's modules rs_rich does not provide (compatibility.md, "Not covered").
NOT_COVERED = {
    "control", "default_styles", "diagnose", "file_proxy", "jupyter", "palette", "repr", "scope", "themes",
}


def allowlist():
    entries = {}
    for line in ALLOWLIST.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        name, _, reason = line.partition("  # ")
        assert reason.strip(), f"allowlist entry without a reason: {line}"
        entries[name.strip()] = reason.strip()
    return entries


ALLOWED = allowlist()
USED = set()


def allowed(key):
    if key in ALLOWED:
        USED.add(key)
        return True
    return False


def rich_modules():
    return sorted(m.name for m in pkgutil.iter_modules(rich.__path__) if not m.name.startswith("_"))


def public_names(module):
    """Rich's public names: `__all__`, or the classes and functions defined in it."""
    names = getattr(module, "__all__", None)
    if names is not None:
        return list(names)
    return [
        name
        for name, value in vars(module).items()
        if not name.startswith("_")
        and (inspect.isclass(value) or inspect.isfunction(value))
        and getattr(value, "__module__", None) == module.__name__
    ]


def covered():
    return [m for m in rich_modules() if m not in NOT_COVERED]


def test_the_pinned_rich_is_the_reference():
    upstream = (HERE.parents[2] / "UPSTREAM.toml").read_text(encoding="utf-8")
    pinned = re.search(r'\[rich\][^\[]*?version\s*=\s*"([^"]+)"', upstream, re.DOTALL).group(1)
    assert rich.__version__ if hasattr(rich, "__version__") else True
    from importlib.metadata import version

    assert version("rich") == pinned


def test_every_rich_module_is_covered_or_listed_as_missing():
    page = COMPATIBILITY.read_text(encoding="utf-8")
    section = page.split("## Not covered", 1)[1].split("\n## ", 1)[0]
    listed = set(re.findall(r"`rich\.(\w+)`", section))
    assert listed == NOT_COVERED
    for name in covered():
        importlib.import_module(f"rs_rich.{name}")
    for name in NOT_COVERED:
        with pytest.raises(ImportError):
            importlib.import_module(f"rs_rich.{name}")


# --- signatures -------------------------------------------------------------------


def stub_signatures():
    """{name: ast arguments} for the stubs' functions and classes (their
    `__new__` or `__init__`), and `Class.method` for methods."""
    found = {}
    tree = ast.parse(STUBS.read_text(encoding="utf-8"))
    for node in tree.body:
        if isinstance(node, ast.FunctionDef):
            found[node.name] = node.args
        elif isinstance(node, ast.ClassDef):
            for item in node.body:
                if isinstance(item, ast.FunctionDef):
                    found[f"{node.name}.{item.name}"] = item.args
            # The constructor: `__init__` where both are given (PyO3's
            # `__new__` then only takes `*args, **kwargs`, for subclasses).
            for constructor in ("__init__", "__new__"):
                if f"{node.name}.{constructor}" in found:
                    found[node.name] = found[f"{node.name}.{constructor}"]
                    break
    return found


STUB = stub_signatures()


def from_stub(args, drop_first):
    """[(name, kind)] from a stub's ast arguments."""
    params = []
    positional = [(a.arg, inspect.Parameter.POSITIONAL_ONLY) for a in args.posonlyargs]
    positional += [(a.arg, inspect.Parameter.POSITIONAL_OR_KEYWORD) for a in args.args]
    params += positional[1:] if drop_first else positional
    if args.vararg:
        params.append((args.vararg.arg, inspect.Parameter.VAR_POSITIONAL))
    params += [(a.arg, inspect.Parameter.KEYWORD_ONLY) for a in args.kwonlyargs]
    if args.kwarg:
        params.append((args.kwarg.arg, inspect.Parameter.VAR_KEYWORD))
    return params


def ours_params(value, owner, method=None):
    """Our [(name, kind, default)], from the runtime or, where PyO3 shows
    `(*args, **kwargs)`, from the stubs (which stubtest holds to the
    runtime). `owner` is our class (or function)."""
    try:
        signature = inspect.signature(value)
    except (TypeError, ValueError):
        signature = None
    params = list(signature.parameters.values()) if signature is not None else []
    if method and params and params[0].name in ("self", "cls"):
        params = params[1:]
    kinds = {p.kind for p in params}
    if signature is not None and kinds != {inspect.Parameter.VAR_POSITIONAL, inspect.Parameter.VAR_KEYWORD}:
        return [(p.name, p.kind, p.default) for p in params]
    classes = inspect.getmro(owner) if inspect.isclass(owner) else (owner,)
    for cls in classes:
        name = getattr(cls, "__name__", "")
        key = f"{name}.{method}" if method else name
        if key in STUB:
            drop = bool(method) or inspect.isclass(owner)
            return [(n, kind, inspect.Parameter.empty) for n, kind in from_stub(STUB[key], drop)]
    return [] if signature is not None else None


def rich_params(value, method=None):
    try:
        signature = inspect.signature(value)
    except (TypeError, ValueError):
        return None
    params = list(signature.parameters.values())
    if method and params and params[0].name in ("self", "cls"):
        params = params[1:]
    # Rich's own private parameters (`_environ`, `_cell_len`) are not API.
    return [(p.name, p.kind, p.default) for p in params if not p.name.startswith("_")]


SIMPLE = (bool, int, float, str, type(None))


def mismatch(theirs, ours):
    """Why our parameters are not Rich's, or None. Ours may add keyword-only
    parameters after Rich's; a default of `None` stands for Rich's default
    (the bindings' convention), and a default PyO3 cannot show is skipped."""
    ours = [p for p in ours if not p[0].startswith("_")]
    if not theirs and {kind for _, kind, _ in ours} == {inspect.Parameter.VAR_POSITIONAL, inspect.Parameter.VAR_KEYWORD}:
        # Rich's takes nothing; ours takes anything, so subclasses can.
        return None
    extra = ours[len(theirs):]
    if any(kind not in (inspect.Parameter.KEYWORD_ONLY, inspect.Parameter.VAR_KEYWORD) for _, kind, _ in extra):
        return f"extra positional parameters {[n for n, _, _ in extra]}"
    for (name, kind, default), (our_name, our_kind, our_default) in zip(theirs, ours):
        if (name, kind) != (our_name, our_kind):
            return f"{name} ({kind.name}) is {our_name} ({our_kind.name})"
        if (
            default is not inspect.Parameter.empty
            and isinstance(default, SIMPLE)
            and our_default not in (inspect.Parameter.empty, None, Ellipsis)
            and our_default != default
        ):
            return f"{name} defaults to {our_default!r}, not {default!r}"
        if default is inspect.Parameter.empty and our_default is not inspect.Parameter.empty:
            return f"{name} is optional"
    if len(ours) < len(theirs):
        return f"missing {[n for n, _, _ in theirs[len(ours):]]}"
    return None


def surface():
    """(key, problem) for every difference from Rich's surface."""
    problems = []
    for module_name in covered():
        theirs = importlib.import_module(f"rich.{module_name}")
        ours = importlib.import_module(f"rs_rich.{module_name}")
        for name in public_names(theirs):
            key = f"rs_rich.{module_name}.{name}"
            if not hasattr(ours, name):
                problems.append((key, "missing"))
                continue
            their_value, our_value = getattr(theirs, name), getattr(ours, name)
            if not callable(their_value):
                continue
            checks = [(key, their_value, our_value, None)]
            if inspect.isclass(their_value):
                for method, member in vars(their_value).items():
                    if method.startswith("_") or not inspect.isfunction(member):
                        continue
                    method_key = f"{key}.{method}"
                    if not hasattr(our_value, method):
                        problems.append((method_key, "missing"))
                        continue
                    checks.append((method_key, getattr(their_value, method), getattr(our_value, method), method))
            for check_key, theirs_value, ours_value, method in checks:
                their_params = rich_params(theirs_value, method)
                if their_params is None:
                    continue
                our_params = ours_params(ours_value, our_value, method)
                if our_params is None:
                    problems.append((check_key, "no signature"))
                    continue
                why = mismatch(their_params, our_params)
                if why:
                    problems.append((check_key, why))
    return problems


PROBLEMS = surface()


def test_every_name_and_signature_matches_rich_or_is_listed():
    unlisted = [f"{key}: {why}" for key, why in PROBLEMS if not allowed(key)]
    assert unlisted == [], "\n".join(unlisted)


def test_every_allowlist_entry_is_still_needed():
    needed = {key for key, _ in PROBLEMS}
    stale = sorted(key for key in ALLOWED if key not in needed)
    assert stale == [], stale
