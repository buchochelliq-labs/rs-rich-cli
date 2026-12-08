"""Tests for scripts/check_msrv.py, on throwaway workspaces and on this one."""

from pathlib import Path
import tempfile
import unittest

import check_msrv

ROOT = Path(__file__).resolve().parent.parent

# Each doc as it states its numbers in the repository.
DOCS = {
    "docs/stability.md": "The stable set builds on **Rust 1.90** and later.\n\n"
    "| crate | MSRV | why |\n|---|---|---|\n| `rs-rich-lumis` (0.x) | 1.91 | lumis needs 1.91 |\n",
    "docs/getting-started.md": "| **Rust** | 1.90 or later (the MSRV) |\n",
    "docs/guide/ext/code-highlighters.md": "| Minimum Rust | the workspace's (1.90) | 1.91 |\n",
    "crates/rich-lumis/README.md": "Requires Rust 1.91 (lumis's own).",
    "crates/rich-cli/README.md": "- **`lumis`** — the tree-sitter highlighter; it needs Rust 1.91.\n",
}


def workspace(
    root: Path, members: dict[str, str], py: str = '"1.90"', docs: dict | None = None, value: str = "1.90"
):
    names = ", ".join(f'"crates/{name}"' for name in members)
    (root / "Cargo.toml").write_text(
        f'[workspace]\nmembers = [{names}]\nexclude = ["crates/rich-py"]\n\n'
        f'[workspace.package]\nrust-version = "{value}"\n'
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
        docs = {**DOCS, "docs/getting-started.md": "| **Rust** | 1.89 or later; 1.90 elsewhere |\n"}
        _, problems = self.run_check(members=GOOD, docs=docs)
        self.assertEqual(problems, ["docs/getting-started.md: states the workspace's minimum Rust as 1.89, not 1.90"])

    def test_doc_that_drops_the_field_fails(self):
        docs = {**DOCS, "crates/rich-lumis/README.md": "Needs a newer Rust than 1.90; 1.91 works."}
        _, problems = self.run_check(members=GOOD, docs=docs)
        self.assertEqual(len(problems), 1)
        self.assertIn("crates/rich-lumis/README.md: no longer states rs-rich-lumis's minimum Rust", problems[0])

    def test_stale_workspace_minimum_beside_the_allowlisted_one_fails(self):
        # The workspace is raised to lumis's 1.91, but the docs still give 1.90
        # for the workspace. A search for "1.91" anywhere on the page passed,
        # because the page also names lumis's 1.91 (PR #985 review).
        _, problems = self.run_check(members=GOOD, py='"1.91"', value="1.91")
        self.assertEqual(
            problems,
            [
                "docs/stability.md: states the workspace's minimum Rust as 1.90, not 1.91",
                "docs/getting-started.md: states the workspace's minimum Rust as 1.90, not 1.91",
                "docs/guide/ext/code-highlighters.md: states the workspace's minimum Rust as 1.90, not 1.91",
            ],
        )

    def test_missing_doc_fails(self):
        docs = dict(DOCS)
        del docs["docs/stability.md"]
        _, problems = self.run_check(members=GOOD, docs=docs)
        self.assertEqual(problems, ["docs/stability.md: missing"])

    def test_this_repository_agrees(self):
        value, problems = check_msrv.check(ROOT)
        self.assertEqual(problems, [])
        self.assertRegex(value, r"^\d+\.\d+$")


class CliFeatureTests(unittest.TestCase):
    def test_every_cli_feature_but_lumis_is_checked_on_the_msrv(self):
        root = Path(__file__).resolve().parent.parent
        features = check_msrv.cli_features(root)
        self.assertNotIn("lumis", features)
        self.assertNotIn("default", features)
        for name in ("fetch", "art", "avif", "mmdc", "serve", "arrow", "onig"):
            self.assertIn(name, features)


if __name__ == "__main__":
    unittest.main()
