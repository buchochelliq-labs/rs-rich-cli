"""Tests for the release on rab (formerly release-kit): rab.yml, release.yml
and the rehearsal script. No registry access or publishing credentials needed."""

from pathlib import Path
import contextlib
import io
import json
import os
import re
import subprocess
import tempfile
import textwrap
import tomllib
import unittest

import release_rehearsal

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = (ROOT / ".github/workflows/release.yml").read_text()
KIT = release_rehearsal.kit_module()
CONFIG = KIT.load(KIT.files_on_disk(ROOT))


def job(name):
    """A job's text in release.yml, up to the next job."""
    start = WORKFLOW.index(f"\n  {name}:\n")
    following = re.search(r"\n  [a-z-]+:\n", WORKFLOW[start + 1:])
    return WORKFLOW[start:start + 1 + following.start()] if following else WORKFLOW[start:]


def job_names():
    jobs = WORKFLOW[WORKFLOW.index("\njobs:\n"):]
    return re.findall(r"(?m)^  ([a-z-]+):$", jobs)


class Config(unittest.TestCase):
    """rab.yml, the release configuration (RELEASES.toml before rab)."""

    def test_the_kit_finds_no_problem(self):
        self.assertEqual(KIT.check(KIT.files_on_disk(ROOT)), [])

    def test_the_old_release_path_is_retired(self):
        # 0.0.26 was the first release rab published in full (crates and
        # PyPI), so RELEASES.toml, release_cohort.py and pypi-release.yml went.
        for path in ["RELEASES.toml", "scripts/release_cohort.py", ".github/workflows/pypi-release.yml"]:
            self.assertFalse((ROOT / path).exists(), path)

    def test_scripts_read_the_crates_from_rab_yml(self):
        import release as old_release
        import build_versioned_docs
        crates, name = old_release.release_entries((ROOT / "rab.yml").read_text())
        self.assertEqual(list(crates), [p.name for p in CONFIG.packages if p.registry == "crates.io"])
        self.assertEqual(name, crates["rs-rich-cli"])
        versions = build_versioned_docs.versions_at("HEAD")
        self.assertEqual(versions[("rs-rich-cli", "crates.io")], crates["rs-rich-cli"])

    def test_the_release_is_named_by_the_cli(self):
        self.assertEqual(CONFIG.name_from, "rs-rich-cli")
        self.assertEqual(CONFIG.tag, f"release-{CONFIG.packages[-2].version}")

    def test_the_pypi_package_keeps_its_python_tags(self):
        pypi = [p for p in CONFIG.packages if p.registry == "pypi"]
        self.assertEqual([(p.name, p.tag) for p in pypi], [("rs-rich", f"python-v{pypi[0].version}")])

    def test_a_crate_ships_what_its_include_names(self):
        for package in CONFIG.packages:
            if package.registry != "crates.io":
                continue
            folder = str(Path(package.manifest).parent)
            include = tomllib.loads((ROOT / package.manifest).read_text())["package"]["include"]
            expected = [f"{folder}/{g.removesuffix('/**/*') + '/**' if g.endswith('/**/*') else g}"
                        for g in include]
            self.assertEqual([p for p in package.paths if p != "Cargo.lock"], expected, package.name)

    def test_the_wheels_are_built_where_pypi_release_built_them(self):
        pypi = next(p for p in CONFIG.packages if p.registry == "pypi")
        # One maturin artifact (the abi3 wheels); the free-threaded cp314t
        # wheels are command artifacts (#965 item 7), one per runner.
        (artifact,) = [a for a in pypi.artifacts if a["kind"] == "maturin"]
        self.assertEqual(pypi.artifacts[0], artifact)
        self.assertEqual({a["kind"] for a in pypi.artifacts}, {"maturin", "command"})
        with tempfile.TemporaryDirectory() as scratch, contextlib.redirect_stdout(io.StringIO()):
            jobs = KIT.plan(release_rehearsal.full_selection(KIT, KIT.files_on_disk(ROOT)),
                            read=KIT.files_on_disk(ROOT), output=str(Path(scratch) / "out"))
        runners = {j["target"]: j["os"] for j in jobs if j["kind"] == "maturin"}
        self.assertEqual(runners, {
            "x86_64-unknown-linux-gnu": "ubuntu-latest",
            "aarch64-unknown-linux-gnu": "ubuntu-24.04-arm",
            "aarch64-apple-darwin": "macos-latest",
            "x86_64-apple-darwin": "macos-15-intel",
            "x86_64-pc-windows-msvc": "windows-latest",
            "x86_64-unknown-linux-musl": "ubuntu-latest",
            "aarch64-unknown-linux-musl": "ubuntu-latest",
            "aarch64-pc-windows-msvc": "windows-11-arm",
        })
        free_threaded = sorted(j["os"] for j in jobs if j["kind"] == "command" and j["id"].startswith("rs-rich-"))
        self.assertEqual(free_threaded, sorted([
            "ubuntu-latest", "ubuntu-24.04-arm", "macos-latest", "macos-15-intel",
            "windows-latest", "windows-11-arm",
        ]))
        self.assertIn("rs-rich-sdist", [j["id"] for j in jobs])

    def test_every_wheel_is_installed_and_imported(self):
        pypi = next(p for p in CONFIG.packages if p.registry == "pypi")
        test = pypi.artifacts[0]["test"]
        self.assertIsInstance(test, str)    # every target, none skipped
        self.assertIn('python crates/rich-py/tests/smoke.py "$DIST"', test)

    def test_the_wheel_test_installs_what_ci_tests_install(self):
        # A dependency only python.yml installs (Pillow, for the micro page)
        # would fail the release after every wheel is built.
        def deps(text):
            line = next(l for l in text.splitlines() if "pip install" in l and "pytest" in l)
            return {d for d in line.split("pip install", 1)[1].split()[1:] if "mypy" not in d}
        python = (ROOT / ".github/workflows/python.yml").read_text()
        test = next(p for p in CONFIG.packages if p.registry == "pypi").artifacts[0]["test"]
        self.assertLessEqual(deps(python), deps(test))


class Workflow(unittest.TestCase):
    """release.yml: the kit's jobs, and this repository's own."""

    def test_the_kit_is_installed_unmodified(self):
        self.assertEqual(KIT.vendored(ROOT), [])

    def test_only_a_release_tag_push_or_a_dispatch_starts_it(self):
        on = WORKFLOW[WORKFLOW.index("\non:"):WORKFLOW.index("\npermissions:")]
        self.assertIn('  push:\n    tags: ["release-*"]\n  workflow_dispatch:', on)
        self.assertEqual(on.count("tags:"), 1)
        self.assertIn("      verify_only:", on)

    def test_ci_runs_once_on_the_gated_commit_with_its_own_input_name(self):
        self.assertEqual(WORKFLOW.count("uses: ./.github/workflows/ci.yml"), 1)
        self.assertIn("checkout_ref: ${{ needs.gate.outputs.sha }}", job("ci"))
        self.assertIn("needs: gate", job("ci"))
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("      checkout_ref:", ci[:ci.index("\njobs:")])

    def test_the_gate_and_the_build_are_the_kits(self):
        self.assertIn("uses: ./.github/rab/gate", job("gate"))
        self.assertIn("fetch-depth: 0", job("gate"))
        self.assertIn("uses: ./.github/workflows/rab-build.yml", job("build"))

    def test_only_jobs_that_upload_are_named_publish(self):
        # The kit reads a started `publish…` job as a possible upload and then
        # never moves the run's tags (docs: recovery, `dead()`).
        names = job_names()
        self.assertEqual([n for n in names if n.startswith("publish")],
                         ["publish-crates", "publish-pypi", "publish-playground"])
        for name in names:
            text = job(name)
            uploads = any(word in text for word in ("rab/publish-", "gh release upload", "id-token: write"))
            self.assertEqual(uploads, name.startswith("publish"), name)
        self.assertIn("name: publish-playground", job("publish-playground"))

    def test_nothing_publishes_before_ci_the_build_and_the_semver_check(self):
        for name in ("publish-crates", "publish-pypi"):
            self.assertIn("needs: [gate, ci, build, semver]", job(name))
            self.assertIn("needs.ci.result == 'success'", job(name))
        self.assertIn("needs.semver.result == 'success'", job("publish-crates"))
        self.assertIn("needs: [gate, publish-crates]", job("publish-playground"))
        self.assertIn("needs.publish-crates.result == 'success'", job("publish-playground"))

    def test_the_record_job_comes_last_and_needs_every_gating_and_publishing_job(self):
        # rab's `record` refuses a selected package whose publish job it does
        # not need; it runs whatever happened before it.
        names = job_names()
        self.assertEqual(names[-1], "record")
        record = job("record")
        self.assertIn(f"needs: [{', '.join(names[:-1])}]", record)
        self.assertIn("if: always()", record)
        self.assertIn("ref: refs/tags/${{ inputs.tag || github.ref_name }}", record)
        check = record.index("Check the tag still names the gated commit")
        self.assertLess(check, record.index("release.py record"))
        self.assertIn("name: release-record", record)
        self.assertNotIn("permissions:", record)

    def test_the_semver_job_checks_the_selected_crates(self):
        semver = job("semver")
        self.assertIn("needs.gate.outputs.crates-io == 'true'", semver)
        self.assertIn('python3 scripts/release.py plan "release-$RELEASE" --semver-checks', semver)
        self.assertIn('if p["registry"] == "crates.io"', semver)
        self.assertNotIn("id-token", semver)

    def test_the_semver_selection_is_what_scripts_release_py_reads(self):
        import release
        selection = json.loads(release_rehearsal.full_selection(KIT, KIT.files_on_disk(ROOT)))
        crates = {p["name"]: p["version"] for p in selection if p["registry"] == "crates.io"}
        self.assertEqual(list(crates), [p.name for p in CONFIG.packages if p.registry == "crates.io"])
        self.assertTrue(release.RELEASE.fullmatch(f"release-{CONFIG.name}"))

    def test_trusted_publishing_in_protected_environments(self):
        self.assertIn("environment: crates-io", job("publish-crates"))
        self.assertIn("environment: pypi", job("publish-pypi"))
        self.assertEqual(WORKFLOW.count("id-token: write"), 2)
        # A crate's first version alone uses the environment's token.
        self.assertEqual(WORKFLOW.count("secrets."), 1)
        self.assertIn("steps.preflight.outputs.new_crate == 'true' && secrets.CARGO_REGISTRY_TOKEN || ''",
                      job("publish-crates"))
        crates = job("publish-crates")
        self.assertLess(crates.index("release.py preflight"), crates.index("crates-io-auth-action"))

    def test_actions_are_pinned_to_commits(self):
        for line in WORKFLOW.splitlines():
            if "uses:" in line and "uses: ./" not in line:
                self.assertRegex(line, r"uses: [\w.-]+/[\w./-]+@[0-9a-f]{40} # \S+")

    def test_releases_never_cancel_each_other(self):
        self.assertIn("group: release\n  cancel-in-progress: false", WORKFLOW)


class StartRelease(unittest.TestCase):
    """start-release.yml: `release.py tag` from the Actions tab."""

    TEXT = (ROOT / ".github/workflows/start-release.yml").read_text()
    PLAN, RELEASE = TEXT[TEXT.index("\n  plan:\n"):].split("\n  release:\n")

    def test_only_the_button_on_main_starts_it_and_it_plans_by_default(self):
        on = self.TEXT[self.TEXT.index("\non:"):self.TEXT.index("\npermissions:")]
        self.assertEqual(re.findall(r"(?m)^  ([a-z_]+):$", on), ["workflow_dispatch"])
        self.assertIn("type: boolean\n        default: true", on)
        self.assertIn("if: github.ref == 'refs/heads/main'", self.PLAN)

    def test_the_plan_has_no_credential_and_tags_nothing(self):
        self.assertNotIn("secrets.", self.PLAN)
        self.assertNotIn("write", self.PLAN)
        self.assertIn("args=(tag --dry-run)", self.PLAN)

    def test_a_release_needs_the_plan_and_an_approval(self):
        self.assertIn("needs: plan", self.RELEASE)
        self.assertIn("!inputs.dry_run && needs.plan.outputs.due == 'true'", self.RELEASE)
        self.assertIn("environment: release\n", self.RELEASE)
        self.assertEqual(re.findall(r"permission-(\S+): (\S+)", self.RELEASE), [("contents", "write")])

    def test_a_plan_that_changed_since_its_approval_tags_nothing(self):
        # The steps themselves, against a stand-in for the kit's release.py.
        self.assertIn("APPROVED: ${{ needs.plan.outputs.plan }}", self.RELEASE)
        check, tag = self.RELEASE.split("      - name: Check the plan is still the approved one\n")[1].split(
            "      - name: Tag the release and wait for it\n")
        self.assertIn("release.py", tag)
        plan, check = (textwrap.dedent(text.split("        run: |\n")[-1]) for text in (self.PLAN, check))
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            script = folder / ".github/rab/scripts/release.py"
            script.parent.mkdir(parents=True)

            def run(step, sha, **env):
                script.write_text(f"print('Release 1.2.3 from {sha}')\nprint('Dry run: nothing was tagged.')\n")
                return subprocess.run(["bash", "-eo", "pipefail", "-c", step], cwd=folder, capture_output=True, text=True,
                                      env={**os.environ, "RUNNER_TEMP": str(folder), "RELEASE": "1.2.3",
                                           "GITHUB_OUTPUT": str(folder / "output"),
                                           "GITHUB_STEP_SUMMARY": str(folder / "summary"), **env})

            self.assertEqual(run(plan, "a" * 40).returncode, 0)
            output = dict(line.split("=", 1) for line in (folder / "output").read_text().splitlines())
            self.assertEqual(output["due"], "true")
            self.assertEqual(run(check, "a" * 40, APPROVED=output["plan"]).returncode, 0)
            moved = run(check, "b" * 40, APPROVED=output["plan"])
            self.assertEqual(moved.returncode, 1)
            self.assertIn("nothing was tagged", moved.stdout)

    def test_the_kit_still_ends_a_plan_with_the_line_it_looks_for(self):
        kit = (ROOT / ".github/rab/scripts/release.py").read_text()
        self.assertIn('print("Dry run: nothing was tagged.")', kit)
        self.assertIn("grep -qx 'Dry run: nothing was tagged.'", self.PLAN)

    def test_it_does_not_wait_in_the_release_runs_own_queue(self):
        # release.yml holds the group `release`; waiting for it from inside
        # that group would keep it from ever starting.
        self.assertIn("group: start-release\n", self.TEXT)
        self.assertIn("group: release\n", WORKFLOW)

    def test_actions_are_pinned_to_commits(self):
        for line in self.TEXT.splitlines():
            if "uses:" in line:
                self.assertRegex(line, r"uses: [\w.-]+/[\w./-]+@[0-9a-f]{40} # \S+")


class WorkflowInputs(unittest.TestCase):
    """What the workflows download, and what they are given."""

    @staticmethod
    def runs(name):
        """The lines of a workflow's `run:` scripts."""
        out, indent = [], None
        for line in (ROOT / ".github/workflows" / name).read_text().splitlines():
            depth = len(line) - len(line.lstrip())
            if indent is not None and line.strip() and depth <= indent:
                indent = None
            if indent is not None:
                out.append(line)
            elif found := re.match(r"(\s*(?:- )?)run: (.*)", line):
                out.append(found.group(2))
                indent = len(found.group(1))
        return out

    def test_the_release_installs_python_packages_by_hash(self):
        for name in ["release.yml", "start-release.yml"]:
            text = (ROOT / ".github/workflows" / name).read_text()
            pin = r"\n  PYYAML: >-\n    pyyaml==[\d.]+\n(    --hash=sha256:[0-9a-f]{64}\n)+"
            self.assertTrue(re.search(pin, text), name)
            installs = [line for line in self.runs(name) if "pip install" in line]
            self.assertTrue(installs, name)
            for line in installs:
                self.assertIn("--require-hashes", line, name)
                self.assertTrue(line.endswith('-r /dev/stdin <<< "$PYYAML"'), line)

    def test_binaryen_is_checked_before_it_is_unpacked(self):
        for name in ["release.yml", "docs.yml"]:
            script = "\n".join(self.runs(name))
            self.assertEqual(script.count("releases/download/version_"), 1, name)
            check = re.search(r'echo "[0-9a-f]{64}  \$archive" \| sha256sum --check --strict', script)
            self.assertTrue(check, name)
            self.assertLess(script.index("releases/download/version_"), check.start(), name)
            self.assertLess(check.start(), script.index('tar -xzf "$archive"'), name)

    def test_scripts_read_events_and_inputs_from_the_environment(self):
        for path in sorted((ROOT / ".github/workflows").glob("*.yml")):
            for line in self.runs(path.name):
                self.assertNotRegex(line, r"\$\{\{[^}]*\b(inputs|github\.(event|head_ref|ref_name|ref))\b",
                                    path.name)


class Rehearsal(unittest.TestCase):
    def test_the_full_selection_has_the_gates_shape(self):
        selection = json.loads(release_rehearsal.full_selection(KIT, KIT.files_on_disk(ROOT)))
        self.assertEqual(len(selection), len(CONFIG.packages))
        self.assertEqual(set(selection[0]), {"name", "registry", "version", "manifest", "tag", "slug"})
        self.assertEqual(selection[-1]["tag"], f"python-v{CONFIG.packages[-1].version}")

    def test_ci_rehearses_the_release(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        tests = ci[ci.index("  release-tests:"):ci.index("\n  packages:")]
        self.assertIn("pip install --quiet pyyaml", tests)
        self.assertIn("python3 scripts/release_rehearsal.py", tests)


if __name__ == "__main__":
    unittest.main()
