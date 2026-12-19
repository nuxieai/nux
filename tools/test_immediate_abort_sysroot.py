"""Tests for the hermetic immediate-abort Rust 1.94.1 sysroot builder."""

from __future__ import annotations

import hashlib
import importlib.util
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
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


def _native_host_repo_and_triple() -> tuple[str, str] | None:
    machine = platform.machine().lower()
    if sys.platform == "darwin":
        if machine in ("arm64", "aarch64"):
            return "rust_macos_aarch64__aarch64-apple-darwin__stable_tools", "aarch64-apple-darwin"
        if machine in ("x86_64", "amd64"):
            return "rust_macos_x86_64__x86_64-apple-darwin__stable_tools", "x86_64-apple-darwin"
    elif sys.platform.startswith("linux"):
        if machine in ("x86_64", "amd64"):
            return "rust_linux_x86_64__x86_64-unknown-linux-gnu__stable_tools", "x86_64-unknown-linux-gnu"
        if machine in ("arm64", "aarch64"):
            return "rust_linux_aarch64__aarch64-unknown-linux-gnu__stable_tools", "aarch64-unknown-linux-gnu"
    return None


def _find_cached_bazel_inputs() -> tuple[Path, Path] | None:
    native = _native_host_repo_and_triple()
    if native is None:
        return None
    repo_suffix, host_triple = native
    bazel_candidates = [
        os.environ.get("NUXIE_BAZEL_BIN"),
        str(REPO_ROOT / "target/bazel-tools/node_modules/.bin/bazelisk"),
        str(REPO_ROOT / "node_modules/.bin/bazelisk"),
        shutil.which("bazelisk"),
        shutil.which("bazel"),
    ]
    bazel = next((c for c in bazel_candidates if c and Path(c).is_file()), None)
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
    for candidate in sorted(external.glob(f"*{repo_suffix}")):
        if (
            (candidate / "bin/cargo").is_file()
            and (candidate / "bin/rustc").is_file()
            and (candidate / "lib/rustlib" / host_triple / "lib").is_dir()
        ):
            return src_root, candidate
    return None


class ImmediateAbortSysrootTests(unittest.TestCase):
    def test_select_isolated_temp_parent_skips_ancestor_cargo_config_and_honors_clean_tmpdir(self):
        spec = importlib.util.spec_from_file_location("nux_build_stdlib_test", BUILDER_PATH)
        module = importlib.util.module_from_spec(spec)
        assert spec.loader is not None
        spec.loader.exec_module(module)

        with tempfile.TemporaryDirectory(prefix="nux-tmp-select-") as parent:
            root = Path(parent)
            poisoned_parent = root / "poisoned"
            poisoned_child = poisoned_parent / "sub"
            poisoned_child.mkdir(parents=True)
            (poisoned_parent / ".cargo").mkdir()
            (poisoned_parent / ".cargo/config.toml").write_text("[build]\n", encoding="utf-8")

            clean_dir = root / "clean"
            clean_dir.mkdir()

            selected = module._select_isolated_temp_parent([str(poisoned_child), str(clean_dir)])
            self.assertEqual(selected, clean_dir.resolve())

            with self.assertRaisesRegex(RuntimeError, "ancestor Cargo config"):
                module._select_isolated_temp_parent([str(poisoned_child)])

    def test_build_stdlib_cli_reproducible_across_sandbox_and_local_layouts_and_isolated(self):
        inputs = _find_cached_bazel_inputs()
        if inputs is None:
            self.skipTest("cached Bazel immediate-abort sysroot inputs not materialized in output_base")
        src_root, tools_root = inputs

        def build_via_cli(execroot: Path, *, symlink_src_outside_execroot: bool) -> dict[str, str]:
            # Place a hostile ancestor .cargo/config.toml above execroot and inside a fake HOME.
            poisoned_cargo = execroot / ".cargo"
            poisoned_cargo.mkdir(parents=True)
            (poisoned_cargo / "config.toml").write_text(
                '[build]\nrustc-wrapper = "/nonexistent/poisoned-wrapper"\n'
                '[target.aarch64-linux-android]\nrustflags = ["--invalid-poisoned-flag"]\n',
                encoding="utf-8",
            )

            rel_src = Path("external/+immediate_abort_sysroot+nux_rust_std_src")
            src_mount = execroot / rel_src
            src_mount.parent.mkdir(parents=True, exist_ok=True)
            if symlink_src_outside_execroot:
                # Simulates --spawn_strategy=local where external/ symlinks outside execroot.
                backing = execroot.parent / f"{execroot.name}-repo-contents"
                backing.mkdir(parents=True)
                shutil.copytree(src_root / "probe", backing / "probe")
                os.symlink(src_root / "rust-src", backing / "rust-src")
                os.symlink(src_root / "vendor", backing / "vendor")
                os.symlink(backing, src_mount)
                probe_dir = backing / "probe"
            else:
                # Simulates sandboxed execution where external/ is nested inside execroot.
                src_mount.mkdir(parents=True)
                shutil.copytree(src_root / "probe", src_mount / "probe")
                os.symlink(src_root / "rust-src", src_mount / "rust-src")
                os.symlink(src_root / "vendor", src_mount / "vendor")
                probe_dir = src_mount / "probe"

            probe_before = sorted(p.relative_to(probe_dir).as_posix() for p in probe_dir.rglob("*"))
            rel_out = Path("bazel-out/test/bin/lib/rustlib/aarch64-linux-android/lib")
            cmd = [
                sys.executable,
                str(BUILDER_PATH),
                "--target-triple",
                "aarch64-linux-android",
                "--src-root",
                str(rel_src),
                "--cargo",
                str(tools_root / "bin/cargo"),
                "--rustc",
                str(tools_root / "bin/rustc"),
                "--out-dir",
                str(rel_out),
                "--extra-target-rustflag=-Ctarget-feature=+outline-atomics",
                *[arg for crate in EXPECTED_CRATES for arg in ("--expected-crate", crate)],
            ]
            env = os.environ.copy()
            env["HOME"] = str(execroot)
            env["RUSTFLAGS"] = "--invalid-ambient-rustflag"
            env["CARGO_BUILD_RUSTC_WRAPPER"] = "/nonexistent/ambient-wrapper"
            subprocess.run(cmd, cwd=execroot, env=env, check=True)

            probe_after = sorted(p.relative_to(probe_dir).as_posix() for p in probe_dir.rglob("*"))
            self.assertEqual(probe_after, probe_before, "builder must not mutate the source probe directory")

            out_dir = execroot / rel_out
            return {
                path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                for path in sorted(out_dir.glob("lib*.rlib"))
            }

        with tempfile.TemporaryDirectory(prefix="nux-repro-parent-") as parent:
            sandbox_execroot = Path(parent) / "sandbox-execroot"
            local_execroot = Path(parent) / "local-execroot-longer-path"
            sandbox_execroot.mkdir()
            local_execroot.mkdir()
            sandbox_digests = build_via_cli(sandbox_execroot, symlink_src_outside_execroot=False)
            local_digests = build_via_cli(local_execroot, symlink_src_outside_execroot=True)

        self.assertEqual(len(sandbox_digests), len(EXPECTED_CRATES))
        self.assertEqual(
            sandbox_digests,
            local_digests,
            "sysroot rlibs must be byte-identical across sandboxed and local execution layouts",
        )


if __name__ == "__main__":
    unittest.main()
