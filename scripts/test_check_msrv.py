"""Tests for scripts/check_msrv.py, on throwaway workspaces and on this one."""

from pathlib import Path
import tempfile
import unittest

import check_msrv

ROOT = Path(__file__).resolve().parent.parent

DOCS = {
    "docs/stability.md": "Rust 1.90; rs-rich-lumis needs 1.91.",
    "docs/getting-started.md": "1.90 or later",
    "docs/guide/ext/code-highlighters.md": "| Minimum Rust | 1.90 | 1.91 |",
    "crates/rich-lumis/README.md": "Requires Rust 1.91.",
    "crates/rich-cli/README.md": "it needs Rust 1.91.",
}


def workspace(root: Path, members: dict[str, str], py: str = '"1.90"', docs: dict | None = None):
    names = ", ".join(f'"crates/{name}"' for name in members)
    (root / "Cargo.toml").write_text(
        f'[workspace]\nmembers = [{names}]\nexclude = ["crates/rich-py"]\n\n'
        '[workspace.package]\nrust-version = "1.90"\n'
    )
    for name, rust in members.items():
        (root / "crates" / name).mkdir(parents=True)
        (root / "crates" / name / "Cargo.toml").write_text(f'[package]\nname = "{name}"\n{rust}\n')
    (root / "crates/rich-py").mkdir(parents=True)
    (root / "crates/rich-py/Cargo.toml").write_text(f'[package]\nname = "rs-rich-py"\nrust-version = {py}\n')
    for relative, text in (DOCS if docs is None else docs).items():
        (root / relative).parent.mkdir(parents=True, exist_ok=True)
        (root / relative).write_text(text)


INHERIT = "rust-version.workspace = true"
GOOD = {"rs-rich": INHERIT, "rs-rich-lumis": 'rust-version = "1.91"'}


class CheckMsrvTest(unittest.TestCase):
    def run_check(self, **kwargs):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            workspace(root, **kwargs)
            return check_msrv.check(root)

    def test_agreeing_workspace_passes(self):
        self.assertEqual(self.run_check(members=GOOD), ("1.90", []))

    def test_member_with_its_own_value_fails(self):
        _, problems = self.run_check(members={**GOOD, "rs-rich-ext": 'rust-version = "1.85"'})
        self.assertEqual(len(problems), 1)
        self.assertIn("rs-rich-ext must inherit", problems[0])

    def test_member_with_no_value_fails(self):
        _, problems = self.run_check(members={**GOOD, "rs-rich-ext": ""})
        self.assertIn("rs-rich-ext must inherit", problems[0])

    def test_allowlisted_crate_below_the_workspace_fails(self):
        _, problems = self.run_check(members={**GOOD, "rs-rich-lumis": 'rust-version = "1.88"'})
        self.assertIn("below the workspace's 1.90", problems[0])

    def test_rich_py_must_match(self):
        _, problems = self.run_check(members=GOOD, py='"1.91"')
        self.assertEqual(problems, ["crates/rich-py/Cargo.toml: rust-version is '1.91', not the workspace's '1.90'"])

    def test_docs_must_state_the_numbers(self):
        docs = {**DOCS, "docs/getting-started.md": "1.89 or later, or 1.900"}
        _, problems = self.run_check(members=GOOD, docs=docs)
        self.assertEqual(problems, ["docs/getting-started.md: does not state the workspace's minimum Rust, 1.90"])

    def test_missing_doc_fails(self):
        docs = dict(DOCS)
        del docs["docs/stability.md"]
        _, problems = self.run_check(members=GOOD, docs=docs)
        self.assertEqual(problems, ["docs/stability.md: missing"])

    def test_this_repository_agrees(self):
        value, problems = check_msrv.check(ROOT)
        self.assertEqual(problems, [])
        self.assertRegex(value, r"^\d+\.\d+$")


if __name__ == "__main__":
    unittest.main()
