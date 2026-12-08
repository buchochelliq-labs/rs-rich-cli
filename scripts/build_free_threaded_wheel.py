#!/usr/bin/env python3
"""Build, or smoke-test, the rs-rich wheel for free-threaded CPython (3.14t).

The abi3 wheel does not install on a free-threaded interpreter, so each
platform also gets a version-specific `cp314t` wheel (#965 item 7). rab's
`maturin` artifacts build abi3 only, so rab.yml builds these as `command`
artifacts that run this script, and python.yml runs the same script on pull
requests.

    python3 scripts/build_free_threaded_wheel.py build [--out DIR]   # default: $OUT, else dist
    python3 scripts/build_free_threaded_wheel.py smoke [DIST]        # default: $DIST, else dist

`build` on Linux builds inside the manylinux_2_28 image of the runner's
architecture (Docker), as maturin-action does for the abi3 wheel, so the wheel
is a manylinux one. Elsewhere it installs CPython 3.14t with uv and builds
with maturin on the runner. `smoke` installs the wheel into a fresh 3.14t
virtualenv and runs crates/rich-py/tests/smoke.py with it.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = "crates/rich-py/Cargo.toml"
VERSION = "3.14t"
MATURIN = "maturin>=1.9,<2"
IMAGES = {
    "x86_64": "quay.io/pypa/manylinux_2_28_x86_64",
    "aarch64": "quay.io/pypa/manylinux_2_28_aarch64",
}


def run(command, **kwargs):
    print("+ " + " ".join(str(part) for part in command), flush=True)
    subprocess.run([str(part) for part in command], check=True, **kwargs)


def uv() -> str:
    found = shutil.which("uv")
    if found:
        return found
    run([sys.executable, "-m", "pip", "install", "--quiet", "uv"])
    return shutil.which("uv") or str(Path(sys.executable).with_name("uv" + (".exe" if os.name == "nt" else "")))


def free_threaded_python() -> str:
    """A CPython 3.14t interpreter, installed by uv if need be."""
    tool = uv()
    run([tool, "python", "install", VERSION])
    found = subprocess.run([tool, "python", "find", VERSION], check=True, capture_output=True, text=True)
    return found.stdout.strip()


def build_in_docker(out: Path) -> None:
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(machine, machine)
    image = IMAGES[arch]
    python = "/opt/python/cp314-cp314t/bin/python"
    script = " && ".join([
        "curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable",
        ". $HOME/.cargo/env",
        f"{python} -m pip install --quiet '{MATURIN}'",
        f"{python} -m maturin build --release --locked -i {python} --compatibility manylinux_2_28"
        f" --manifest-path {MANIFEST} --out /io/{out.relative_to(ROOT).as_posix()}",
    ])
    run(["docker", "run", "--rm", "-v", f"{ROOT}:/io", "-w", "/io", image, "bash", "-c", script])


def ensure_rust() -> None:
    """A Rust toolchain on the runner: rab's `command` jobs set up Python
    only, and not every runner image has Rust."""
    if shutil.which("cargo"):
        return
    home = Path.home() / ".cargo" / "bin"
    if os.name == "nt":
        arch = "aarch64" if platform.machine().lower() in ("arm64", "aarch64") else "x86_64"
        installer = Path(tempfile.gettempdir()) / "rustup-init.exe"
        run(["curl", "-sSfL", "-o", installer, f"https://static.rust-lang.org/rustup/dist/{arch}-pc-windows-msvc/rustup-init.exe"])
        run([installer, "-y", "--profile", "minimal", "--default-toolchain", "stable"])
    else:
        run(["sh", "-c", "curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable"])
    os.environ["PATH"] = f"{home}{os.pathsep}{os.environ['PATH']}"


def build_on_host(out: Path) -> None:
    ensure_rust()
    python = free_threaded_python()
    run([sys.executable, "-m", "pip", "install", "--quiet", MATURIN])
    run([sys.executable, "-m", "maturin", "build", "--release", "--locked", "-i", python,
         "--manifest-path", MANIFEST, "--out", out], cwd=ROOT)


def smoke(dist: Path) -> None:
    python = free_threaded_python()
    with tempfile.TemporaryDirectory(prefix="rs-rich-ft-smoke-") as scratch:
        venv = Path(scratch) / "venv"
        run([uv(), "venv", "--python", python, venv])
        bin_dir = venv / ("Scripts" if os.name == "nt" else "bin")
        interpreter = bin_dir / ("python.exe" if os.name == "nt" else "python")
        run([uv(), "pip", "install", "--python", interpreter, "pip"])
        run([interpreter, ROOT / "crates/rich-py/tests/smoke.py", dist])


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("build", help="build the cp314t wheel into --out")
    build.add_argument("--out", default=os.environ.get("OUT", "dist"))
    build.add_argument("--host", action="store_true", help="on Linux too, build on the runner (not a manylinux wheel)")
    check = commands.add_parser("smoke", help="install the cp314t wheel from DIST and render with it")
    check.add_argument("dist", nargs="?", default=os.environ.get("DIST", "dist"))
    args = parser.parse_args()
    if args.command == "build":
        out = (ROOT / args.out).resolve() if not Path(args.out).is_absolute() else Path(args.out)
        out.mkdir(parents=True, exist_ok=True)
        if sys.platform.startswith("linux") and not args.host:
            build_in_docker(out)
        else:
            build_on_host(out)
        wheels = sorted(out.glob("rs_rich-*-cp314t-*.whl"))
        if not wheels:
            print(f"no cp314t wheel in {out}", file=sys.stderr)
            return 1
        print("built " + ", ".join(w.name for w in wheels))
        return 0
    smoke(Path(args.dist).resolve())
    return 0


if __name__ == "__main__":
    sys.exit(main())
