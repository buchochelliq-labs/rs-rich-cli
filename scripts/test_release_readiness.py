"""Exercise docs drift, oracle pins, and release ancestry with real temp trees."""

import os
import json
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import gen_versions
import validate_release
from read_upstream_version import read_version

ROOT = Path(__file__).resolve().parent.parent
ALLOWED_HANDOFF_TRIGGERS = {"versionSignal", "releaseFiles"}


def git_env():
    return {
        key: value
        for key, value in os.environ.items()
        if not key.startswith("GIT_CONFIG_")
    }


def git(cwd, *args):
    proc = subprocess.run(["git", *args], cwd=cwd,
                          capture_output=True, text=True, env=git_env())
    if proc.returncode != 0:
        raise AssertionError(
            f"git {' '.join(args)} failed\nstdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
        )
    return proc.stdout.strip()


def release_policy():
    policy = json.loads((ROOT / ".github/release-readiness.json").read_text())
    required_keys = {
        "versionPattern",
        "releaseFiles",
        "releaseFileSuffixes",
        "releaseFilePrefixes",
        "handoffTriggers",
        "handoffCommentWaitSeconds",
        "handoffRequiredText",
    }
    missing = required_keys - set(policy)
    extra = set(policy) - required_keys
    if missing or extra:
        raise AssertionError(f"invalid release-readiness policy keys: missing={missing}, extra={extra}")
    if not isinstance(policy["versionPattern"], str) or not policy["versionPattern"]:
        raise AssertionError("versionPattern must be a non-empty string")
    if not isinstance(policy["releaseFiles"], list) or not policy["releaseFiles"]:
        raise AssertionError("releaseFiles must be a non-empty list")
    if not isinstance(policy["releaseFileSuffixes"], list) or not policy["releaseFileSuffixes"]:
        raise AssertionError("releaseFileSuffixes must be a non-empty list")
    if not isinstance(policy["releaseFilePrefixes"], list) or not policy["releaseFilePrefixes"]:
        raise AssertionError("releaseFilePrefixes must be a non-empty list")
    if not isinstance(policy["handoffTriggers"], list) or not policy["handoffTriggers"]:
        raise AssertionError("handoffTriggers must be a non-empty list")
    if not set(policy["handoffTriggers"]).issubset(ALLOWED_HANDOFF_TRIGGERS):
        raise AssertionError("handoffTriggers contains unknown values")
    if not isinstance(policy["handoffCommentWaitSeconds"], int) or policy["handoffCommentWaitSeconds"] < 0:
        raise AssertionError("handoffCommentWaitSeconds must be a non-negative integer")
    if not isinstance(policy["handoffRequiredText"], list) or not policy["handoffRequiredText"]:
        raise AssertionError("handoffRequiredText must be a non-empty list")
    for key in ["releaseFiles", "releaseFileSuffixes", "releaseFilePrefixes", "handoffRequiredText"]:
        if any(not isinstance(value, str) or not value for value in policy[key]):
            raise AssertionError(f"{key} must contain only non-empty strings")
    return policy


# The one published actions/checkout major every workflow must use.
CHECKOUT_MAJOR = "actions/checkout@v7"
# ...or that major pinned to a commit, as rab's files and release.yml pin it.
PINNED_CHECKOUT = re.compile(r"actions/checkout@[0-9a-f]{40} # v7(?:\.|$)")

class ReadinessTests(unittest.TestCase):
    def test_release_tag_must_be_annotated_checked_out_and_on_main(self):
        with tempfile.TemporaryDirectory() as tmp:
            def validate(tag):
                return subprocess.run(
                    [sys.executable, str(ROOT / "scripts/release.py"), "validate-tag", tag],
                    cwd=tmp, capture_output=True, text=True, env=git_env(),
                )

            git(tmp, "init", "-q")
            git(tmp, "config", "user.name", "Test")
            git(tmp, "config", "user.email", "test@example.invalid")
            git(tmp, "commit", "--allow-empty", "-qm", "release")
            main = git(tmp, "rev-parse", "HEAD")
            git(tmp, "update-ref", "refs/remotes/origin/main", main)
            for tag in ("v0.0.3", "rs-rich-cli-v0.0.3", "rs-rich-art-v0.0.3-rc.1", "release-0.0.3"):
                git(tmp, "tag", "-a", tag, "-m", "release")
                result = validate(tag)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.strip(), main)
            git(tmp, "tag", "rs-rich-v0.0.3")
            result = validate("rs-rich-v0.0.3")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("must be annotated", result.stderr)
            git(tmp, "commit", "--allow-empty", "-qm", "unmerged work")
            self.assertNotEqual(validate("v0.0.3").returncode, 0)
            git(tmp, "tag", "-a", "v0.0.4", "-m", "not on main")
            self.assertNotEqual(validate("v0.0.4").returncode, 0)
            self.assertNotEqual(validate("main").returncode, 0)
            git(tmp, "tag", "-a", "release-v0.0.4", "-m", "not the grammar", main)
            self.assertNotEqual(validate("release-v0.0.4").returncode, 0)

    def test_independent_versions_and_drift(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text('[workspace]\nmembers = ["core", "cli"]\n')
            for name, version in [("core", "0.0.2"), ("cli", "0.0.3-rc.1")]:
                (root / name).mkdir()
                (root / name / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "{version}"\n')
            # The stable set (api/stable.toml), whose crates' rustdoc links
            # into the repository are pinned to each crate's record tag.
            (root / "api").mkdir()
            (root / "api/stable.toml").write_text('[crates]\ncore = "core"\n')
            (root / "core/src").mkdir()
            link = "https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/x.md"
            (root / "core/src/lib.rs").write_text(f"//! See <{link}>.\n")
            (root / "docs").mkdir()
            for doc in ["README.md", "docs/index.md"]:
                (root / doc).write_text(gen_versions.START + "\nstale\n" + gen_versions.END)
            self.assertEqual(gen_versions.update(root, check=True), 1)
            self.assertIn("/blob/main/", (root / "core/src/lib.rs").read_text())
            self.assertIn("stale", (root / "README.md").read_text())
            self.assertEqual(gen_versions.update(root), 0)
            self.assertEqual(gen_versions.update(root, check=True), 0)
            self.assertIn("`0.0.2`", (root / "README.md").read_text())
            self.assertIn("`0.0.3-rc.1`", (root / "README.md").read_text())
            self.assertIn("/blob/core-v0.0.2/docs/x.md", (root / "core/src/lib.rs").read_text())
            (root / "docs/index.md").write_text("missing markers")
            with self.assertRaises(ValueError):
                gen_versions.update(root, check=True)

    def test_oracle_pin_parses_toml_not_line_format(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "UPSTREAM.toml"
            path.write_text("[rich-cli]\nversion='1.8.1'\n [rich] # oracle\n version = '15.0.0' # exact\n")
            self.assertEqual(read_version(path), "15.0.0")
            for value in ['""', '"15.*"', '15', '"15.0.0 extra"']:
                with self.subTest(value=value):
                    path.write_text(f"[rich]\nversion={value}\n")
                    with self.assertRaises(ValueError):
                        read_version(path)
            path.write_text('[rich-cli]\nversion="1.8.1"\n')
            with self.assertRaises(KeyError):
                read_version(path)

    def test_release_aliases_require_main_ancestry(self):
        bash = shutil.which("bash")
        if bash is None:
            self.skipTest("bash is required to exercise scripts/check_pr_base.sh")
        with tempfile.TemporaryDirectory() as tmp:
            def check(mode, base):
                return subprocess.run(
                    [bash, str(ROOT / "scripts/check_pr_base.sh"), mode, base],
                    cwd=tmp,
                    capture_output=True,
                    env=git_env(),
                ).returncode

            git(tmp, "init", "-q")
            git(tmp, "config", "user.name", "Test")
            git(tmp, "config", "user.email", "test@example.invalid")
            git(tmp, "commit", "--allow-empty", "-qm", "baseline")
            baseline = git(tmp, "rev-parse", "HEAD")
            git(tmp, "commit", "--allow-empty", "-qm", "main advances")
            main = git(tmp, "rev-parse", "HEAD")
            git(tmp, "update-ref", "refs/remotes/origin/main", main)
            git(tmp, "checkout", "--detach", baseline)
            for base in ["rc/0.0.3", "release/0.0.3", "releases/v0.0.3-rc"]:
                with self.subTest(base=base):
                    self.assertEqual(check("base", base), 0)
                    self.assertNotEqual(check("current", base), 0)
            self.assertEqual(check("current", "main"), 0)
            for base in ["fix/stacked", "releases/", "rc/", "release/", "releases-other"]:
                self.assertNotEqual(check("base", base), 0)
            git(tmp, "commit", "--allow-empty", "-qm", "release work")
            git(tmp, "merge", "--no-ff", "--no-edit", main)
            for base in ["rc/0.0.3", "release/0.0.3", "releases/v0.0.3-rc"]:
                self.assertEqual(check("current", base), 0)

    def test_release_validation_wrapper_serializes_shared_target_cargo(self):
        steps = validate_release.commands("rs-rich-cli-v0.0.6")
        self.assertIn(["cargo", "test", "--all"], steps)
        self.assertIn(["cargo", "build", "-p", "rs-rich-cli", "--locked"], steps)
        # The plugin loaders are feature-gated, so they get a step of their own.
        loaders = [step for step in steps if "--test" in step and "dylib_plugins" in step]
        self.assertEqual(len(loaders), 1)
        self.assertIn("rs-rich-cli/wasm-plugins", loaders[0][loaders[0].index("--features") + 1])
        self.assertIn(
            [sys.executable, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_release.py", "-v"],
            steps,
        )
        self.assertIn(
            [
                sys.executable,
                "-m",
                "unittest",
                "discover",
                "-s",
                "scripts",
                "-p",
                "test_release_readiness.py",
                "-v",
            ],
            steps,
        )
        self.assertIn([sys.executable, "scripts/check_packages.py"], steps)
        self.assertIn(
            [sys.executable, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_release_packages.py", "-v"],
            steps,
        )
        self.assertEqual(
            steps[-1],
            [sys.executable, "scripts/release.py", "plan", "rs-rich-cli-v0.0.6", "--semver-checks"],
        )
        self.assertLess(
            steps.index(["cargo", "test", "--all"]),
            steps.index(["cargo", "build", "-p", "rs-rich-cli", "--locked"]),
        )
        # The CLI reference is checked against a `serve` build, as CI does.
        serve_build = ["cargo", "build", "-p", "rs-rich-cli", "--features", "serve", "--locked"]
        reference = [step for step in steps if "scripts/gen_cli_reference.py" in step]
        self.assertEqual(len(reference), 1)
        self.assertEqual(steps[steps.index(reference[0]) - 1], serve_build)
        self.assertTrue(validate_release.cli_binary().endswith(".exe") if os.name == "nt" else True)

    def test_release_handoff_gate_catches_release_file_only_prs(self):
        workflow = (ROOT / ".github/workflows/pr-hygiene.yml").read_text()
        policy = release_policy()
        self.assertIn(CHECKOUT_MAJOR, workflow)
        self.assertIn("policy.handoffTriggers.some", workflow)
        self.assertIn("Unknown release handoff trigger in policy", workflow)
        self.assertIn("handoffCommentWaitSeconds", workflow)
        self.assertIn("Waiting up to", workflow)
        self.assertIn("new RegExp(policy.versionPattern)", workflow)
        self.assertIn("policy.releaseFiles.includes(filename)", workflow)
        self.assertIn("policy.releaseFileSuffixes.some", workflow)
        self.assertEqual(["versionSignal", "releaseFiles"], policy["handoffTriggers"])
        self.assertIn(".claude/skills/release/SKILL.md", policy["releaseFiles"])
        self.assertIn("/Cargo.toml", policy["releaseFileSuffixes"])
        # A change's changelog entry is a file under changelog.d/ since
        # #1048: it asks for a handoff as an edit to CHANGELOG.md did.
        self.assertIn("policy.releaseFilePrefixes.some", workflow)
        self.assertIn("changelog.d/", policy["releaseFilePrefixes"])

    def test_workflows_use_published_checkout_major(self):
        workflow_dir = ROOT / ".github/workflows"
        checkout_refs = [
            (path, line)
            for path in workflow_dir.glob("*.yml")
            for line in path.read_text().splitlines()
            if "uses: actions/checkout@" in line
        ]
        self.assertGreaterEqual(len(checkout_refs), 1)
        self.assertEqual(
            [],
            [
                f"{path.relative_to(ROOT)}: {line.strip()}"
                for path, line in checkout_refs
                if CHECKOUT_MAJOR not in line and not PINNED_CHECKOUT.search(line)
            ],
        )

    def test_release_publishes_with_trusted_publishing_only(self):
        workflow = (ROOT / ".github/workflows/release.yml").read_text()
        # The upload tokens come from OIDC exchanges, requested only by the
        # publish jobs (rab's publish-crates and publish-pypi). The one
        # exception is a brand-new crate's first version: the environment's
        # token reaches the kit's action only when the preflight found one.
        self.assertEqual(1, workflow.count("secrets.CARGO_REGISTRY_TOKEN"))
        self.assertIn("new-crate-token: ${{ steps.preflight.outputs.new_crate == 'true' && "
                      "secrets.CARGO_REGISTRY_TOKEN || '' }}", workflow)
        self.assertNotIn("CARGO_REGISTRY_TOKEN: $", workflow)
        self.assertEqual(2, workflow.count("id-token: write"))
        crates = workflow[workflow.index("\n  publish-crates:"):workflow.index("\n  publish-pypi:")]
        self.assertIn("id-token: write", crates)
        self.assertIn("token: ${{ steps.auth.outputs.token }}", crates)
        # The exchange happens after the preflight, and only for an existing crate.
        self.assertLess(crates.index("release.py preflight"), crates.index("crates-io-auth-action"))
        self.assertIn("if: steps.preflight.outputs.existing_crate == 'true'",
                      crates[crates.index("id: auth"):crates.index("crates-io-auth-action")])

    def test_release_handoff_gate_enforces_final_snapshot_fields(self):
        workflow = (ROOT / ".github/workflows/pr-hygiene.yml").read_text()
        policy = release_policy()
        self.assertIn("while (hasNextPage)", workflow)
        self.assertIn("reviewThreads(first:100, after:$cursor)", workflow)
        self.assertIn("headRefOid", workflow)
        self.assertIn("mergeStateStatus", workflow)
        self.assertIn("Release readiness snapshot", workflow)
        self.assertIn("Remaining visible blocker:", workflow)
        self.assertIn(".filter((thread) => !thread.isResolved)", workflow)
        self.assertIn("unresolved review thread(s)", workflow)
        self.assertIn("body.includes(pr.head.sha)", workflow)
        # The latest note that names the head counts, not just the newest comment:
        # handoff.yml updates its comment in place.
        self.assertIn("handoffs.findLast(", workflow)
        self.assertIn("policy.handoffRequiredText", workflow)
        self.assertGreaterEqual(len(policy["handoffRequiredText"]), 1)

    def test_handoff_workflow_posts_what_the_gate_reads(self):
        workflow = (ROOT / ".github/workflows/handoff.yml").read_text()
        config = json.loads((ROOT / "verlato.json").read_text())
        self.assertEqual("Release handoff:", config["handoff"]["title"])
        self.assertIn('policy["handoffRequiredText"]', workflow)
        # Nothing of the pull request is there while Verlato is restored or built.
        self.assertLess(workflow.index("cargo install"), workflow.index("actions/checkout@"))
        # No trigger gives a pull request's code main's token or cache.
        triggers = workflow[workflow.index("\non:"):workflow.index("\nconcurrency:")]
        for trigger in ["pull_request_target:", "workflow_run:", "workflow_dispatch:"]:
            self.assertNotIn(trigger, triggers)

    def test_release_readiness_policy_schema_is_explicit(self):
        policy = release_policy()
        self.assertRegex("rs-rich-cli-v0.0.6", policy["versionPattern"])
        self.assertEqual(["versionSignal", "releaseFiles"], policy["handoffTriggers"])
        self.assertGreater(policy["handoffCommentWaitSeconds"], 0)
        for required in [
            "Head SHA:",
            "Mergeable:",
            "Merge state:",
            "Review decision:",
            "Selected publish tag",
            "Publish target:",
            "Unresolved review threads:",
            "Validation summary:",
            "Remaining visible blocker:",
        ]:
            self.assertIn(required, policy["handoffRequiredText"])


if __name__ == "__main__":
    unittest.main()
