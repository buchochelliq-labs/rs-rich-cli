"""Run the full release-prep validation list in a platform-safe order.

The command list is intentionally serial. On Windows, concurrent Cargo commands
that build the same binary can race on target/debug/*.exe and fail with
"Access is denied" even when the tree is healthy.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parent.parent


def cli_binary() -> str:
    # Cargo's own rule: CARGO_TARGET_DIR when set, else the workspace's target/.
    target = Path(os.environ.get("CARGO_TARGET_DIR") or "target")
    return str(target / "debug" / ("rich.exe" if os.name == "nt" else "rich"))


def commands(tag: str) -> list[list[str]]:
    python = sys.executable
    return [
        ["cargo", "fmt", "--all", "--check"],
        ["cargo", "clippy", "--all-targets", "--", "-D", "warnings"],
        ["cargo", "clippy", "--all-targets", "--all-features", "--", "-D", "warnings"],
        ["cargo", "clippy", "-p", "rs-rich-cli", "--no-default-features", "--all-targets", "--", "-D", "warnings"],
        ["cargo", "test", "--all"],
        ["cargo", "test", "-p", "rs-rich-cli", "--no-default-features"],
        # The runtime plugin loaders are off by default, so `test --all` skips
        # their tests: build the example native plugin and load it, run the
        # WASM sandbox limits, and the CLI's trust gating with both on.
        ["cargo", "test", "-p", "rs-rich-ext", "-p", "rs-rich-cli", "--features",
         "rs-rich-ext/dylib-plugins,rs-rich-ext/wasm-plugins,rs-rich-cli/dylib-plugins,rs-rich-cli/wasm-plugins",
         "--test", "dylib_plugins", "--test", "wasm_plugins", "--test", "plugins"],
        [python, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_release.py", "-v"],
        [python, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_release_readiness.py", "-v"],
        [python, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_release_packages.py", "-v"],
        [python, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_release_kit.py", "-v"],
        [python, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_api_checks.py", "-v"],
        [python, "scripts/gen_versions.py", "--check"],
        [python, ".github/rab/scripts/release.py", "check"],
        # As CI's CLI reference check: the reference is generated from a
        # `serve` build, so `rich serve` has its section; the default build is
        # put back after it.
        ["cargo", "build", "-p", "rs-rich-cli", "--features", "serve", "--locked"],
        [python, "scripts/gen_cli_reference.py", "--binary", cli_binary(), "--check"],
        ["cargo", "build", "-p", "rs-rich-cli", "--locked"],
        ["cargo", "check", "--workspace", "--locked"],
        [python, "scripts/check_packages.py"],
        # As release.yml runs it: the bump must fit each crate's change.
        [python, "scripts/release.py", "plan", tag, "--semver-checks"],
    ]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--tag",
        required=True,
        help="release tag to audit with scripts/release.py plan",
    )
    parser.add_argument(
        "--list",
        action="store_true",
        help="print the serialized command list without running it",
    )
    args = parser.parse_args()

    for step in commands(args.tag):
        print("+ " + subprocess.list2cmdline(step), flush=True)
        if not args.list:
            subprocess.run(step, cwd=ROOT, check=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
