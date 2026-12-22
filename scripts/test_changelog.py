"""Tests for scripts/changelog.py: the changelog's fragments."""

import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import changelog  # noqa: E402

CHANGELOG = """# Changelog

Intro.

## [Unreleased]

### Already here

- An entry.

## 0.1.1 — published

- Old.
"""


class Fragments(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        (self.root / "CHANGELOG.md").write_text(CHANGELOG, encoding="utf-8")
        (self.root / "changelog.d").mkdir()
        (self.root / "changelog.d" / "README.md").write_text("# How\n", encoding="utf-8")

    def write(self, name, text):
        (self.root / "changelog.d" / name).write_text(text, encoding="utf-8")

    def run_command(self, command):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = changelog.main([command, "--root", str(self.root)])
        return code, out.getvalue(), err.getvalue()

    def test_no_fragments_is_fine(self):
        self.assertEqual(self.run_command("check")[0], 0)
        self.assertEqual(self.run_command("collect")[0], 0)
        self.assertEqual((self.root / "CHANGELOG.md").read_text(encoding="utf-8"), CHANGELOG)

    def test_a_well_formed_fragment_passes(self):
        self.write("2026-12-22-a-fix.md", "### A fix\n\n- It is fixed.\n")
        code, out, _ = self.run_command("check")
        self.assertEqual(code, 0)
        self.assertIn("1 changelog fragment(s) ok", out)

    def test_each_fault_is_named(self):
        for name, text, words in [
            ("Bad Name.md", "### A\n\n- b\n", "its name"),
            ("no-heading.md", "- b\n", "first line"),
            ("big-heading.md", "### A\n\n## B\n\n- b\n", "`#` or `##` heading"),
            ("no-entry.md", "### A\n", "no entry"),
            ("conflict.md", "### A\n\n<<<<<<< HEAD\n- b\n=======\n- c\n>>>>>>> x\n", "conflict markers"),
            ("no-newline.md", "### A\n\n- b", "newline"),
        ]:
            with self.subTest(name=name):
                self.write(name, text)
                code, _, err = self.run_command("check")
                self.assertEqual(code, 1)
                self.assertIn(words, err)
                (self.root / "changelog.d" / name).unlink()

    def test_a_changelog_without_unreleased_fails(self):
        (self.root / "CHANGELOG.md").write_text("# Changelog\n", encoding="utf-8")
        code, _, err = self.run_command("check")
        self.assertEqual(code, 1)
        self.assertIn("[Unreleased]", err)

    def test_collect_appends_in_name_order_and_deletes(self):
        self.write("b-second.md", "### Second\n\n- Two.\n")
        self.write("a-first.md", "### First\n\n- One.\n\n")
        code, _, _ = self.run_command("collect")
        self.assertEqual(code, 0)
        self.assertEqual(
            (self.root / "CHANGELOG.md").read_text(encoding="utf-8"),
            """# Changelog

Intro.

## [Unreleased]

### Already here

- An entry.

### First

- One.

### Second

- Two.

## 0.1.1 — published

- Old.
""",
        )
        left = sorted(p.name for p in (self.root / "changelog.d").iterdir())
        self.assertEqual(left, ["README.md"])

    def test_collect_refuses_a_bad_fragment_and_changes_nothing(self):
        self.write("good.md", "### Good\n\n- One.\n")
        self.write("bad.md", "- no heading\n")
        self.assertEqual(self.run_command("collect")[0], 1)
        self.assertEqual((self.root / "CHANGELOG.md").read_text(encoding="utf-8"), CHANGELOG)
        self.assertTrue((self.root / "changelog.d" / "good.md").exists())

    def test_unreleased_as_the_last_section(self):
        (self.root / "CHANGELOG.md").write_text("# Changelog\n\n## [Unreleased]\n", encoding="utf-8")
        self.write("a.md", "### A\n\n- One.\n")
        self.assertEqual(self.run_command("collect")[0], 0)
        self.assertEqual(
            (self.root / "CHANGELOG.md").read_text(encoding="utf-8"),
            "# Changelog\n\n## [Unreleased]\n\n### A\n\n- One.\n",
        )


class TheRepository(unittest.TestCase):
    def test_its_own_fragments_are_well_formed(self):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = changelog.main(["check"])
        self.assertEqual(code, 0, err.getvalue())


if __name__ == "__main__":
    unittest.main()
