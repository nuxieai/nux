#!/usr/bin/env python3
"""Hermetic, reproducible offline builder for the immediate-abort Rust 1.94.1 sysroot.

Invoked by the `immediate_abort_rust_stdlib` Bazel rule. Runs Cargo in a private
working directory under `/tmp` (isolated from `$HOME/.cargo/config.toml` and
never writing into the shared source repository) and wraps `rustc` to normalize
target `-C metadata` / `-C extra-filename` and remap all dynamic paths so that
rebuilding identical inputs in different Bazel execroots produces byte-identical
`.rlib` outputs.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile

_RUSTC_WRAPPER_BODY = r'''import json
import os
from pathlib import Path
import subprocess
import sys

real_rustc = os.environ["NUX_REAL_RUSTC"]
args = sys.argv[1:]

# Host queries (-vV, --print=...) and host build scripts (no --target) run unmodified.
if "--target" not in args:
    os.execv(real_rustc, [real_rustc, *args])

extra_filename = None
out_dir = None
crate_name = None
new_args = []
i = 0
while i < len(args):
    arg = args[i]
    if arg == "--crate-name" and i + 1 < len(args):
        crate_name = args[i + 1]
        new_args.extend([arg, crate_name])
        i += 2
        continue
    if arg == "--out-dir" and i + 1 < len(args):
        out_dir = Path(args[i + 1])
        new_args.extend([arg, str(out_dir)])
        i += 2
        continue
    if arg == "-C" and i + 1 < len(args) and args[i + 1].startswith("metadata="):
        new_args.extend(["-C", "metadata=nux-std-1.94.1"])
        i += 2
        continue
    if arg.startswith("-Cmetadata="):
        new_args.append("-Cmetadata=nux-std-1.94.1")
        i += 1
        continue
    if arg == "-C" and i + 1 < len(args) and args[i + 1].startswith("extra-filename="):
        extra_filename = args[i + 1].split("=", 1)[1]
        new_args.extend(["-C", "extra-filename=-nuxstd"])
        i += 2
        continue
    if arg.startswith("-Cextra-filename="):
        extra_filename = arg.split("=", 1)[1]
        new_args.append("-Cextra-filename=-nuxstd")
        i += 1
        continue
    new_args.append(arg)
    i += 1

for pair in json.loads(os.environ.get("NUX_REMAP_PREFIXES_JSON", "[]")):
    if pair:
        new_args.append(f"--remap-path-prefix={pair}")
new_args.extend(["-Z", "remap-path-scope=all"])

proc = subprocess.run([real_rustc, *new_args], capture_output=True, close_fds=False)
if proc.returncode == 0 and extra_filename is not None and out_dir is not None and crate_name is not None:
    for prefix in ("lib", ""):
        for ext in (".rlib", ".rmeta", ".d"):
            produced = out_dir / f"{prefix}{crate_name}-nuxstd{ext}"
            if produced.exists():
                expected = out_dir / f"{prefix}{crate_name}{extra_filename}{ext}"
                if ext == ".d":
                    text = produced.read_text(encoding="utf-8", errors="surrogateescape")
                    text = text.replace(f"{prefix}{crate_name}-nuxstd", f"{prefix}{crate_name}{extra_filename}")
                    expected.write_text(text, encoding="utf-8", errors="surrogateescape")
                    produced.unlink()
                else:
                    produced.replace(expected)

stderr = proc.stderr
if extra_filename is not None:
    stderr = stderr.replace(b"-nuxstd", extra_filename.encode("utf-8"))
sys.stdout.buffer.write(proc.stdout)
sys.stderr.buffer.write(stderr)
raise SystemExit(proc.returncode)
'''


def _ancestor_cargo_configs(directory: Path) -> list[Path]:
    """Return any .cargo/config(.toml) files in directory or its ancestors."""
    found: list[Path] = []
    resolved = directory.resolve()
    for ancestor in (resolved, *resolved.parents):
        for name in ("config.toml", "config"):
            candidate = ancestor / ".cargo" / name
            if candidate.exists():
                found.append(candidate)
    return found


def _dir_supports_execution(directory: Path) -> bool:
    """Verify a scratch directory is writable and not mounted noexec."""
    if not directory.is_dir() or not os.access(directory, os.W_OK | os.X_OK):
        return False
    probe_dir = None
    try:
        probe_dir = Path(tempfile.mkdtemp(prefix=".nux-exec-check-", dir=str(directory)))
        probe = probe_dir / "check.sh"
        probe.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        probe.chmod(0o700)
        return subprocess.run([str(probe)], check=False).returncode == 0
    except OSError:
        return False
    finally:
        if probe_dir is not None:
            shutil.rmtree(probe_dir, ignore_errors=True)


def _select_isolated_temp_parent(candidates: list[str | None] | None = None) -> Path:
    """Pick an executable temp parent with no ancestor .cargo/config(.toml)."""
    if candidates is None:
        candidates = [os.environ.get("TMPDIR"), "/tmp", tempfile.gettempdir()]
    seen: set[Path] = set()
    rejected: list[str] = []
    for raw in candidates:
        if not raw:
            continue
        candidate = Path(raw)
        try:
            resolved = candidate.resolve()
        except OSError:
            continue
        if resolved in seen:
            continue
        seen.add(resolved)
        configs = _ancestor_cargo_configs(resolved)
        if configs:
            rejected.append(f"{resolved} (ancestor Cargo config: {configs[0]})")
            continue
        if not _dir_supports_execution(resolved):
            rejected.append(f"{resolved} (not writable/executable)")
            continue
        return resolved
    detail = "; ".join(rejected) if rejected else "no candidates configured"
    raise RuntimeError(
        f"cannot find an executable scratch directory isolated from ancestor Cargo configs: {detail}"
    )


def build_stdlib(
    *,
    execroot: Path,
    src_root: Path,
    cargo_bin: Path,
    rustc_bin: Path,
    target_triple: str,
    out_dir: Path,
    expected_crates: list[str],
    extra_target_rustflags: list[str] | None = None,
    ios_deployment_target: str | None = None,
    macos_deployment_target: str | None = None,
) -> None:
    temp_parent = _select_isolated_temp_parent()
    work_dir = Path(tempfile.mkdtemp(prefix="nux-build-std-", dir=str(temp_parent)))
    try:
        probe_dir = work_dir / "probe"
        shutil.copytree(src_root / "probe", probe_dir)
        os.symlink(src_root / "vendor", work_dir / "vendor")

        wrapper_script = work_dir / "rustc-wrapper.py"
        wrapper_script.write_text(_RUSTC_WRAPPER_BODY, encoding="utf-8")
        wrapper_launcher = work_dir / "rustc-wrapper.sh"
        wrapper_launcher.write_text(
            f"#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(wrapper_script))} \"$@\"\n",
            encoding="utf-8",
        )
        wrapper_launcher.chmod(0o755)

        cargo_home = work_dir / "cargo-home"
        home_dir = work_dir / "home"
        target_dir = work_dir / "target"
        cargo_home.mkdir()
        home_dir.mkdir()
        target_dir.mkdir()

        # Deduplicate shortest-first: rustc applies the LAST matching --remap-path-prefix,
        # so the most specific prefixes (rust-src, vendor, src_root, work_dir) must appear
        # after execroot to produce identical remapped paths across local and sandboxed runs.
        rust_src_dir = src_root / "rust-src"
        vendor_dir = src_root / "vendor"
        work_vendor_dir = work_dir / "vendor"
        remap_candidates = [
            (str(execroot), "/nux-sysroot"),
            (str(execroot.resolve()), "/nux-sysroot"),
            (str(work_dir), "/nux-sysroot-work"),
            (str(work_dir.resolve()), "/nux-sysroot-work"),
            (str(src_root), "/nux-sysroot-src"),
            (str(src_root.resolve()), "/nux-sysroot-src"),
            (str(rust_src_dir), "/nux-sysroot-src/rust-src"),
            (str(rust_src_dir.resolve()), "/nux-sysroot-src/rust-src"),
            (str(vendor_dir), "/nux-sysroot-src/vendor"),
            (str(vendor_dir.resolve()), "/nux-sysroot-src/vendor"),
            (str(work_vendor_dir), "/nux-sysroot-src/vendor"),
            (str(work_vendor_dir.resolve()), "/nux-sysroot-src/vendor"),
            (f"{work_dir}/probe/../vendor", "/nux-sysroot-src/vendor"),
            (f"{work_dir.resolve()}/probe/../vendor", "/nux-sysroot-src/vendor"),
        ]
        seen_keys: set[str] = set()
        remap_pairs: list[str] = []
        for prefix, replacement in sorted(remap_candidates, key=lambda item: len(item[0])):
            if prefix and prefix not in seen_keys:
                seen_keys.add(prefix)
                remap_pairs.append(f"{prefix}={replacement}")

        target_env_key = target_triple.upper().replace("-", "_")
        rustflags = [
            "-Copt-level=z",
            "-Cdebuginfo=0",
            "-Cembed-bitcode=yes",
            "-Zunstable-options",
            "-Cpanic=immediate-abort",
            *(extra_target_rustflags or []),
        ]

        # Minimal hermetic environment: exclude ambient CARGO_*, RUST*, and user HOME.
        env: dict[str, str] = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "TMPDIR": str(work_dir),
            "RUSTC_BOOTSTRAP": "1",
            "CARGO_HOME": str(cargo_home),
            "HOME": str(home_dir),
            "CARGO_TARGET_DIR": str(target_dir),
            "NUX_REAL_RUSTC": str(rustc_bin),
            "NUX_REMAP_PREFIXES_JSON": json.dumps(remap_pairs),
            "RUSTC": str(wrapper_launcher),
            "__CARGO_TESTS_ONLY_SRC_ROOT": str(src_root / "rust-src/library"),
            f"CARGO_TARGET_{target_env_key}_RUSTFLAGS": " ".join(rustflags),
        }
        for passthrough in ("DEVELOPER_DIR", "SDKROOT", "MACOSX_DEPLOYMENT_TARGET", "IPHONEOS_DEPLOYMENT_TARGET"):
            if passthrough in os.environ:
                env[passthrough] = os.environ[passthrough]
        if ios_deployment_target:
            env["IPHONEOS_DEPLOYMENT_TARGET"] = ios_deployment_target
        if macos_deployment_target:
            env["MACOSX_DEPLOYMENT_TARGET"] = macos_deployment_target

        subprocess.run(
            [
                str(cargo_bin),
                "build",
                "--offline",
                "--locked",
                "--release",
                "--target",
                target_triple,
                "-Zbuild-std=std,panic_abort",
                "-Zbuild-std-features=optimize_for_size",
            ],
            cwd=probe_dir,
            env=env,
            check=True,
        )

        deps_dir = target_dir / target_triple / "release/deps"
        out_dir.mkdir(parents=True, exist_ok=True)
        actual_crates: list[str] = []
        for rlib in sorted(deps_dir.glob("lib*.rlib")):
            stem = rlib.name.removeprefix("lib").removesuffix(".rlib")
            crate_name = stem.rsplit("-", 1)[0]
            if crate_name == "nux_std_probe":
                continue
            actual_crates.append(crate_name)
            shutil.copyfile(rlib, out_dir / f"lib{crate_name}.rlib")

        if sorted(actual_crates) != sorted(expected_crates):
            raise SystemExit(
                f"immediate-abort sysroot crate set mismatch for {target_triple}\n"
                f"  expected: {' '.join(sorted(expected_crates))}\n"
                f"  actual:   {' '.join(sorted(actual_crates))}"
            )
    finally:
        shutil.rmtree(work_dir, ignore_errors=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--target-triple", required=True)
    parser.add_argument("--src-root", required=True, type=Path)
    parser.add_argument("--cargo", required=True, type=Path)
    parser.add_argument("--rustc", required=True, type=Path)
    parser.add_argument("--out-dir", required=True, type=Path)
    parser.add_argument("--expected-crate", action="append", required=True)
    parser.add_argument("--extra-target-rustflag", action="append", default=[])
    parser.add_argument("--ios-deployment-target")
    parser.add_argument("--macos-deployment-target")
    args = parser.parse_args(argv)

    execroot = Path.cwd()
    build_stdlib(
        execroot=execroot,
        src_root=(execroot / args.src_root) if not args.src_root.is_absolute() else args.src_root,
        cargo_bin=(execroot / args.cargo) if not args.cargo.is_absolute() else args.cargo,
        rustc_bin=(execroot / args.rustc) if not args.rustc.is_absolute() else args.rustc,
        target_triple=args.target_triple,
        out_dir=(execroot / args.out_dir) if not args.out_dir.is_absolute() else args.out_dir,
        expected_crates=args.expected_crate,
        extra_target_rustflags=args.extra_target_rustflag,
        ios_deployment_target=args.ios_deployment_target,
        macos_deployment_target=args.macos_deployment_target,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
