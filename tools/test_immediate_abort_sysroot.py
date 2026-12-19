"""Tests for the hermetic immediate-abort Rust 1.94.1 sysroot builder."""

from __future__ import annotations

import hashlib
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[1]
BUILDER_PATH = REPO_ROOT / "bazel/immediate-abort-sysroot/build_stdlib.py"

EXPECTED_CRATES = [
    "alloc",
    "cfg_if",
    "compiler_builtins",
    "core",
    "hashbrown",
    "libc",
    "panic_abort",
    "panic_unwind",
    "proc_macro",
    "rustc_demangle",
    "rustc_literal_escaper",
    "rustc_std_workspace_alloc",
    "rustc_std_workspace_core",
    "std",
    "std_detect",
    "unwind",
]


def _load_builder():
    spec = importlib.util.spec_from_file_location("nux_build_stdlib", BUILDER_PATH)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _find_cached_bazel_inputs() -> tuple[Path, Path] | None:
    bazel = shutil.which("bazelisk") or shutil.which("bazel")
    if not bazel:
        return None
    proc = subprocess.run(
        [bazel, "info", "output_base"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        return None
    external = Path(proc.stdout.strip()) / "external"
    src_root = external / "+immediate_abort_sysroot+nux_rust_std_src"
    if not (src_root / "probe/Cargo.lock").is_file():
        return None
    tool_candidates = sorted(external.glob("rules_rust++rust+rust_*__stable_tools"))
    for candidate in tool_candidates:
        if (candidate / "bin/cargo").is_file() and (candidate / "bin/rustc").is_file():
            return src_root, candidate
    return None


class ImmediateAbortSysrootTests(unittest.TestCase):
    def test_build_stdlib_is_reproducible_across_execroots_and_isolated_from_ambient_cargo_config(self):
        inputs = _find_cached_bazel_inputs()
        if inputs is None:
            self.skipTest("cached Bazel immediate-abort sysroot inputs not materialized in output_base")
        src_root, tools_root = inputs
        builder = _load_builder()

        def build_in_execroot(execroot: Path) -> tuple[dict[str, str], list[str]]:
            # Place a hostile ancestor .cargo/config.toml above execroot and inside a fake HOME.
            poisoned_cargo = execroot / ".cargo"
            poisoned_cargo.mkdir(parents=True)
            (poisoned_cargo / "config.toml").write_text(
                '[build]\nrustc-wrapper = "/nonexistent/poisoned-wrapper"\n'
                '[target.aarch64-linux-android]\nrustflags = ["--invalid-poisoned-flag"]\n',
                encoding="utf-8",
            )
            fake_src = execroot / "ext/nux_rust_std_src"
            fake_src.mkdir(parents=True)
            shutil.copytree(src_root / "probe", fake_src / "probe")
            os.symlink(src_root / "rust-src", fake_src / "rust-src")
            os.symlink(src_root / "vendor", fake_src / "vendor")

            probe_before = sorted(p.relative_to(fake_src / "probe").as_posix() for p in (fake_src / "probe").rglob("*"))
            out_dir = execroot / "out/lib/rustlib/aarch64-linux-android/lib"

            old_env = os.environ.copy()
            try:
                os.environ["HOME"] = str(execroot)
                os.environ["RUSTFLAGS"] = "--invalid-ambient-rustflag"
                os.environ["CARGO_BUILD_RUSTC_WRAPPER"] = "/nonexistent/ambient-wrapper"
                builder.build_stdlib(
                    execroot=execroot,
                    src_root=fake_src,
                    cargo_bin=tools_root / "bin/cargo",
                    rustc_bin=tools_root / "bin/rustc",
                    target_triple="aarch64-linux-android",
                    out_dir=out_dir,
                    expected_crates=EXPECTED_CRATES,
                    extra_target_rustflags=["-Ctarget-feature=+outline-atomics"],
                )
            finally:
                os.environ.clear()
                os.environ.update(old_env)

            probe_after = sorted(p.relative_to(fake_src / "probe").as_posix() for p in (fake_src / "probe").rglob("*"))
            self.assertEqual(probe_after, probe_before, "builder must not mutate the source probe directory")

            digests = {
                path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                for path in sorted(out_dir.glob("lib*.rlib"))
            }
            return digests, probe_after

        with tempfile.TemporaryDirectory(prefix="nux-exec-a-") as dir_a, \
             tempfile.TemporaryDirectory(prefix="nux-exec-b-longer-path-") as dir_b:
            digests_a, _ = build_in_execroot(Path(dir_a))
            digests_b, _ = build_in_execroot(Path(dir_b))

        self.assertEqual(len(digests_a), len(EXPECTED_CRATES))
        self.assertEqual(digests_a, digests_b, "sysroot rlibs must be byte-identical across different execroots")


if __name__ == "__main__":
    unittest.main()
