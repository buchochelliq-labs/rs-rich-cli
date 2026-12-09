"""Tests for scripts/check_docs_policy.py, on small sources written to a
temporary directory: no cargo, no build."""

from collections import Counter
from pathlib import Path
import tempfile
import textwrap
import unittest

import check_docs_policy as policy
import gen_versions


def write(directory, name, text):
    path = Path(directory) / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(textwrap.dedent(text), encoding="utf-8")
    return path


class Scan(unittest.TestCase):
    def scan(self, text):
        with tempfile.TemporaryDirectory(prefix="docs-policy-scan-") as directory:
            return policy.scan(write(directory, "src/thing.rs", text))

    def test_an_item_level_expect_with_a_reason_is_an_exception(self):
        exceptions, hidden, problems = self.scan("""\
            #[derive(Debug)]
            #[expect(
                missing_docs,
                reason = "documented as a group [above]"
            )]
            pub struct Glyphs {
                pub a: char,
            }
            """)
        self.assertEqual(exceptions, [("Glyphs", "missing_docs", "documented as a group [above]")])
        self.assertEqual((hidden, problems), ([], []))

    def test_an_expect_without_a_reason_fails(self):
        _, _, problems = self.scan("#[expect(missing_docs)]\npub fn f() {}\n")
        self.assertEqual(len(problems), 1)
        self.assertIn("without a `reason`", problems[0])

    def test_allow_fails_even_with_a_reason(self):
        _, _, problems = self.scan('#[allow(missing_debug_implementations, reason = "x")]\nmod inner;\n')
        self.assertEqual(len(problems), 1)
        self.assertIn("`allow`", problems[0])

    def test_a_module_level_attribute_fails(self):
        _, _, problems = self.scan('#![expect(missing_docs, reason = "x")]\n')
        self.assertEqual(len(problems), 1)
        self.assertIn("module- or crate-level", problems[0])

    def test_hidden_items_are_named(self):
        _, hidden, problems = self.scan("""\
            //! `#[doc(hidden)]` items in prose are not attributes.
            #[doc(hidden)]
            pub mod __private {}
            /// Documented.
            #[doc(hidden)]
            #[must_use]
            pub const fn helper() -> u8 { 0 }
            #[doc(hidden)]
            pub use crate::inner::float_repr;
            #[cfg_attr(docsrs, doc(hidden))]
            pub use crate::inner::Thing as Alias;
            pub struct Bookmarks {
                #[doc(hidden)]
                pub path: Option<String>,
            }
            pub enum Step {
                #[doc(hidden)]
                Back,
            }
            """)
        self.assertEqual(hidden, ["__private", "helper", "float_repr", "Alias", "path", "Back"])
        self.assertEqual(problems, [])


class Readme(unittest.TestCase):
    def test_rust_blocks_and_their_tags(self):
        with tempfile.TemporaryDirectory(prefix="docs-policy-readme-") as directory:
            readme = write(directory, "README.md", """\
                ```rust,no_run
                fn main() {}
                ```

                ````
                ```sh
                inside an outer fence
                ```
                ````

                ```text
                not rust
                ```
                """)
            infos = policy.readme_blocks(readme)
        self.assertEqual(infos, ["rust,no_run", "", "text"])
        self.assertEqual([policy.is_rust(i) for i in infos], [True, True, False])


class Compare(unittest.TestCase):
    def test_both_ways_and_reasons(self):
        hidden = Counter({("a.rs", "x"): 1, ("a.rs", "y"): 1})
        exceptions = Counter({("b.rs", "Box", "missing_docs"): 1})
        problems = []
        policy.compare(
            exceptions,
            hidden,
            [{"file": "b.rs", "item": "Gone", "lint": "missing_docs"}],
            [{"file": "a.rs", "items": ["x", "z"], "reason": " "}],
            problems,
        )
        text = "\n".join(problems)
        self.assertIn("`Box` is not listed", text)
        self.assertIn("`Gone` in b.rs, which the source does not have", text)
        self.assertIn("a.rs have no `reason`", text)
        self.assertIn("`y` is not listed", text)
        self.assertIn("hidden `z` in a.rs, which the source does not hide", text)
        self.assertEqual(len(problems), 5)

    def test_a_listed_source_passes(self):
        problems = []
        policy.compare(
            Counter(),
            Counter({("a.rs", "x"): 2}),
            [],
            [{"file": "a.rs", "items": ["x", "x"], "reason": "macro support"}],
            problems,
        )
        self.assertEqual(problems, [])


class DocArgs(unittest.TestCase):
    def test_the_metadata_s_features(self):
        cases = [
            ("all-features = true\n", ["--all-features"]),
            ('features = ["a", "b"]\n', ["--features", "a,b"]),
            ("no-default-features = true\n", ["--no-default-features"]),
            ('rustdoc-args = ["--cfg", "docsrs"]\n', []),
        ]
        for i, (table, args) in enumerate(cases):
            with tempfile.TemporaryDirectory(prefix=f"docs-policy-args-{i}-") as directory:
                write(directory, "Cargo.toml", '[package]\nname = "x"\n\n[package.metadata.docs.rs]\n' + table)
                self.assertEqual(policy.doc_args(Path(directory)), args)

    def test_every_stable_crate_has_its_arguments(self):
        stable = policy.load_stable()
        self.assertEqual(len(stable), 15)
        self.assertEqual(policy.doc_args(stable["rs-rich"]), ["--features", "syntax,markdown"])
        self.assertEqual(policy.doc_args(stable["rs-rich-cli"]), ["--no-default-features"])


class PinnedLinks(unittest.TestCase):
    def test_doc_links_move_to_the_record_tag(self):
        with tempfile.TemporaryDirectory(prefix="docs-policy-pin-") as directory:
            write(directory, "api/stable.toml", '[crates]\nrs-rich-x = "crates/x"\n')
            write(directory, "crates/x/Cargo.toml", '[package]\nname = "rs-rich-x"\nversion = "1.2.3"\n')
            blob = "https://github.com/buchochelliq-labs/rs-rich-cli/blob/"
            lib = write(directory, "crates/x/src/lib.rs", f"""\
                //! See [`AGENTS.md`]({blob}main/AGENTS.md).
                /// Old: [t]({blob}rs-rich-x-v1.2.2/crates/x/tests/t.rs).
                const URL: &str = "{blob}main/AGENTS.md";
                """)
            root = Path(directory)
            self.assertEqual(gen_versions.pin_links(root, check=True), ["crates/x/src/lib.rs"])
            self.assertEqual(gen_versions.pin_links(root), ["crates/x/src/lib.rs"])
            text = lib.read_text(encoding="utf-8")
            self.assertIn(f"{blob}rs-rich-x-v1.2.3/AGENTS.md", text)
            self.assertIn(f"{blob}rs-rich-x-v1.2.3/crates/x/tests/t.rs", text)
            self.assertIn(f'"{blob}main/AGENTS.md"', text)
            self.assertEqual(gen_versions.pin_links(root, check=True), [])


class Repository(unittest.TestCase):
    def test_the_repository_keeps_the_policy(self):
        self.assertEqual(policy.main([]), 0)


if __name__ == "__main__":
    unittest.main()
