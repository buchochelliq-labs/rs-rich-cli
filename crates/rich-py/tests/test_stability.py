"""Provisional names (#965 items 1 to 3): `rs_rich._stability.PROVISIONAL`,
each module's `__stability__`, the Stability page and the API reference agree;
the package's own metadata says what its policy does (items 6, 14, 21)."""

from __future__ import annotations

import importlib
import pkgutil
import re
import sys
import tomllib
from pathlib import Path

import pytest

import rs_rich
from rs_rich._stability import PROVISIONAL, is_provisional

ROOT = Path(__file__).resolve().parents[3]
DOCS = ROOT / "docs" / "python"
PYPROJECT = Path(__file__).resolve().parent.parent / "pyproject.toml"


def public_modules():
    names = ["rs_rich"]
    for module in pkgutil.walk_packages(rs_rich.__path__, "rs_rich."):
        if not any(part.startswith("_") for part in module.name.split(".")[1:]):
            names.append(module.name)
    return names


def test_provisional_modules_say_so():
    for name in public_modules():
        module = importlib.import_module(name)
        marked = getattr(module, "__stability__", "stable")
        whole = name in PROVISIONAL and PROVISIONAL[name] is None
        assert marked == ("provisional" if whole else "stable"), name
        if whole:
            assert "(provisional)" in module.__doc__.splitlines()[0], name


def test_provisional_names_exist():
    for module, names in PROVISIONAL.items():
        loaded = importlib.import_module(module)
        for name in names or ():
            if name == "LumisPlugin" and not hasattr(loaded, name):
                continue  # only in wheels built with `lumis`
            assert hasattr(loaded, name), (module, name)
            assert is_provisional(module, name)
    assert not is_provisional("rs_rich.tui", "App")
    assert is_provisional("rs_rich.data", "Rows")
    assert not is_provisional("rs_rich.console", "Console")


def test_the_stability_page_lists_the_same_table():
    page = (DOCS / "stability.md").read_text(encoding="utf-8")
    rows = {}
    for module, what in re.findall(r"^\| `(rs_rich[\w.]*)` \| (.*?) \|", page, flags=re.MULTILINE):
        rows[module] = None if what.startswith("the whole module") else set(re.findall(r"`(\w+)`", what))
    expected = {module: None if names is None else set(names) for module, names in PROVISIONAL.items()}
    assert rows == expected


def test_the_api_reference_marks_provisional_pages():
    for module, names in PROVISIONAL.items():
        page = (DOCS / "api" / (module.replace(".", "/") + ".md")).read_text(encoding="utf-8")
        assert "Provisional" in page, module
        for name in names or ():
            assert f"`{name}`" in page, (module, name)


# --- the package's metadata -------------------------------------------------------


def metadata():
    return tomllib.loads(PYPROJECT.read_text(encoding="utf-8"))["project"]


def test_requires_python_is_the_supported_floor():
    assert metadata()["requires-python"] == ">=3.11"
    assert sys.version_info >= (3, 11)


def test_one_classifier_per_supported_version():
    classifiers = metadata()["classifiers"]
    versions = sorted(
        int(c.rsplit(".", 1)[1]) for c in classifiers if re.fullmatch(r"Programming Language :: Python :: 3\.\d+", c)
    )
    assert versions == list(range(11, versions[-1] + 1))
    for required in (
        "Programming Language :: Python :: 3 :: Only",
        "Programming Language :: Python :: Implementation :: CPython",
        "Typing :: Typed",
    ):
        assert required in classifiers


def test_the_licence_files_exist():
    project = metadata()
    assert project["license"] == "MIT"
    for name in project["license-files"]:
        assert (PYPROJECT.parent / name).is_file(), name


@pytest.mark.parametrize("name", ["data", "diagram", "mermaid"])
def test_a_provisional_module_raises_no_warning(name, recwarn):
    importlib.reload(importlib.import_module(f"rs_rich.{name}"))
    assert not [w for w in recwarn if "provisional" in str(w.message).lower()]
