"""Tests for scripts/ci_rust.py, on throwaway workflows and on this repository's."""

from pathlib import Path
import tempfile
import unittest

import ci_rust

PINNED = "      - uses: dtolnay/rust-toolchain@1.101.0\n        with:\n          components: clippy\n"
BY_COMMIT = "      - uses: dtolnay/rust-toolchain@0123abc # master\n        with:\n          toolchain: 1.101.0\n"
OTHERS = (
    "      - uses: dtolnay/rust-toolchain@master\n        with:\n          toolchain: ${{ steps.msrv.outputs.version }}\n"
    "      - uses: dtolnay/rust-toolchain@master\n        with:\n          toolchain: nightly-2026-05-20\n"
)


class CiRust(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / ".github/workflows").mkdir(parents=True)

    def write(self, name: str, text: str) -> Path:
        path = self.root / ".github/workflows" / name
        path.write_text(text)
        return path

    def test_this_repository_names_one_version(self):
        self.assertEqual(ci_rust.problems(ci_rust.ROOT), [])
        self.assertIn("release.yml", {name for name, _, _ in ci_rust.sites(ci_rust.ROOT)})

    def test_dependabot_leaves_the_version_to_this_script(self):
        # The action has branches for Rusts not released yet: Dependabot
        # proposed 1.120.0 while 1.101.0 was the newest.
        text = (ci_rust.ROOT / ".github/dependabot.yml").read_text(encoding="utf-8")
        actions = text[text.index('package-ecosystem: "github-actions"'):]
        self.assertRegex(actions, r'- dependency-name: "dtolnay/rust-toolchain"\n(?!\s+update-types)')

    def test_one_version_in_both_spellings_passes_and_other_toolchains_are_left_out(self):
        self.write("ci.yml", PINNED + BY_COMMIT + OTHERS)
        self.assertEqual([v for _, _, v in ci_rust.sites(self.root)], ["1.101.0", "1.101.0"])
        self.assertEqual(ci_rust.problems(self.root), [])

    def test_stable_and_a_second_version_fail(self):
        self.write("ci.yml", PINNED)
        self.write("docs.yml", PINNED.replace("1.101.0", "stable"))
        self.assertEqual(len(ci_rust.problems(self.root)), 1)
        self.assertIn("docs.yml:1", ci_rust.problems(self.root)[0])
        self.write("docs.yml", BY_COMMIT.replace("1.101.0", "1.100.1"))
        self.assertIn("1.100.1, 1.101.0", ci_rust.problems(self.root)[0])

    def test_no_pin_at_all_fails(self):
        self.write("ci.yml", OTHERS)
        self.assertEqual(len(ci_rust.problems(self.root)), 1)

    def test_set_moves_every_pin_and_nothing_else(self):
        path = self.write("ci.yml", PINNED + BY_COMMIT + OTHERS)
        kept = self.write("marketplace-live.yml", PINNED.replace("1.101.0", "stable"))
        before = kept.read_text()
        self.assertEqual(ci_rust.set_version(self.root, "1.102.0"), 1)
        self.assertEqual(path.read_text(), (PINNED + BY_COMMIT).replace("1.101.0", "1.102.0") + OTHERS)
        self.assertEqual(kept.read_text(), before)


if __name__ == "__main__":
    unittest.main()
