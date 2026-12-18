#!/usr/bin/env python3
"""Deterministic standalone packaging and verification for prebuilt `nux` CLI binaries.

Prepares reproducible `.tar.gz` release archives, `SHA256SUMS.txt`, and
`release-manifest.json` metadata for prebuilt `nux` binaries without creating
Git tags or publishing public releases.
"""

from __future__ import annotations

import argparse
import contextlib
import fcntl
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import uuid
import zipfile
import zlib

ROOT = Path(__file__).resolve().parents[1]
BAZEL_LAUNCHER = ROOT / "tools/bazel/bazel.sh"
CLI_CARGO_TOML = ROOT / "crates/nux-cli/Cargo.toml"
CLI_BAZEL_TARGET = "//crates/nux-cli:nux"
MANIFEST_SCHEMA = "nux.cli-release.v1"
SUPPORTED_TARGETS = (
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
)
SHA40_RE = re.compile(r"^[0-9a-f]{40}$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
VERSION_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$")

# Executable format constants for target architecture verification.
MACHO_MAGIC_64_LE = 0xFEEDFACF
MACHO_MAGIC_64_BE = 0xCFFAEDFE
MACHO_FAT_MAGIC_32 = 0xCAFEBABE
MACHO_FAT_CIGAM_32 = 0xBEBAFECA
MACHO_FAT_MAGIC_64 = 0xCAFEBABF
MACHO_FAT_CIGAM_64 = 0xBFBAFECA
CPU_TYPE_X86_64 = 0x01000007
CPU_TYPE_ARM64 = 0x0100000C
MACHO_FILETYPE_EXECUTE = 2
ELF_MAGIC = b"\x7fELF"
ELF_CLASS_64 = 2
ELF_DATA_LSB = 1
ELF_TYPE_EXEC = 2
ELF_TYPE_DYN = 3
ELF_MACHINE_X86_64 = 62
ELF_MACHINE_AARCH64 = 183


def read_cli_version(cargo_toml: Path = CLI_CARGO_TOML) -> str:
    data = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    version = str(data["package"]["version"]).strip()
    if not VERSION_RE.fullmatch(version):
        raise ValueError(f"Invalid CLI version in {cargo_toml}: {version!r}")
    return version


def detect_host_target() -> str:
    system = platform.system().lower()
    machine = platform.machine().lower()
    arch_map = {
        "arm64": "aarch64",
        "aarch64": "aarch64",
        "x86_64": "x86_64",
        "amd64": "x86_64",
    }
    arch = arch_map.get(machine)
    if system == "darwin" and arch in ("aarch64", "x86_64"):
        return f"{arch}-apple-darwin"
    if system == "linux" and arch in ("aarch64", "x86_64"):
        return f"{arch}-unknown-linux-gnu"
    raise ValueError(f"Unsupported host platform for nux CLI packaging: {system}/{machine}")


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def resolve_git_sha(repo_root: Path = ROOT) -> str:
    out = subprocess.check_output(
        ["git", "rev-parse", "HEAD"],
        cwd=repo_root,
        text=True,
    ).strip()
    if not SHA40_RE.fullmatch(out):
        raise ValueError(f"Unexpected git HEAD revision: {out!r}")
    return out


def ensure_clean_git_tree(repo_root: Path = ROOT) -> None:
    status = subprocess.check_output(
        ["git", "status", "--porcelain"],
        cwd=repo_root,
        text=True,
    ).strip()
    if status:
        raise ValueError(
            "Git working tree must be clean before packaging a Bazel-built release"
        )


def validate_target(target: str) -> str:
    if target not in SUPPORTED_TARGETS:
        allowed = ", ".join(SUPPORTED_TARGETS)
        raise ValueError(f"Unsupported target {target!r}; expected one of: {allowed}")
    return target


def validate_version(version: str, expected_cargo_version: str | None = None) -> str:
    if not VERSION_RE.fullmatch(version):
        raise ValueError(f"Invalid semantic version {version!r}")
    if expected_cargo_version is not None and version != expected_cargo_version:
        raise ValueError(
            f"Requested version {version!r} does not match Cargo.toml version {expected_cargo_version!r}"
        )
    return version


def _validate_macho64_executable(slice_bytes: bytes, target: str, expected_cpu: int) -> None:
    if len(slice_bytes) < 32:
        raise ValueError(f"Mach-O 64-bit header too small for {target}")
    magic_le = struct.unpack_from("<I", slice_bytes, 0)[0]
    magic_be = struct.unpack_from(">I", slice_bytes, 0)[0]
    if magic_le == MACHO_MAGIC_64_LE:
        endian = "<"
    elif magic_be == MACHO_MAGIC_64_LE or magic_le == MACHO_MAGIC_64_BE:
        endian = ">"
    else:
        raise ValueError(f"Binary for {target} is not a valid 64-bit Mach-O executable")
    cpu_type = struct.unpack_from(f"{endian}I", slice_bytes, 4)[0]
    filetype = struct.unpack_from(f"{endian}I", slice_bytes, 12)[0]
    if cpu_type != expected_cpu:
        raise ValueError(
            f"Mach-O 64-bit CPU mismatch for {target}: expected 0x{expected_cpu:08x}, got 0x{cpu_type:08x}"
        )
    if filetype != MACHO_FILETYPE_EXECUTE:
        raise ValueError(
            f"Mach-O binary for {target} is not an executable (filetype={filetype}, expected {MACHO_FILETYPE_EXECUTE})"
        )


def validate_binary_for_target(binary_bytes: bytes, target: str) -> None:
    """Verifies that executable header bytes match the declared OS, CPU architecture, and executable type."""
    validate_target(target)
    if len(binary_bytes) < 32:
        raise ValueError(f"CLI binary too small to be a valid executable for {target}")

    if target in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
        expected_cpu = CPU_TYPE_ARM64 if target == "aarch64-apple-darwin" else CPU_TYPE_X86_64
        magic_le = struct.unpack_from("<I", binary_bytes, 0)[0]
        magic_be = struct.unpack_from(">I", binary_bytes, 0)[0]
        if magic_le == MACHO_MAGIC_64_LE or magic_be == MACHO_MAGIC_64_LE or magic_le == MACHO_MAGIC_64_BE:
            _validate_macho64_executable(binary_bytes, target, expected_cpu)
            return
        if magic_be in (MACHO_FAT_MAGIC_32, MACHO_FAT_MAGIC_64) or magic_le in (
            MACHO_FAT_CIGAM_32,
            MACHO_FAT_CIGAM_64,
        ):
            is_fat64 = magic_be == MACHO_FAT_MAGIC_64 or magic_le == MACHO_FAT_CIGAM_64
            entry_size = 32 if is_fat64 else 20
            nfat_arch = struct.unpack_from(">I", binary_bytes, 4)[0]
            if nfat_arch == 0 or nfat_arch > 16 or len(binary_bytes) < 8 + nfat_arch * entry_size:
                raise ValueError(f"Malformed Mach-O universal binary header for {target}")
            matched = False
            for i in range(nfat_arch):
                entry_off = 8 + i * entry_size
                cpu = struct.unpack_from(">I", binary_bytes, entry_off)[0]
                if cpu != expected_cpu:
                    continue
                if is_fat64:
                    slice_off, slice_size = struct.unpack_from(">QQ", binary_bytes, entry_off + 8)
                else:
                    slice_off, slice_size = struct.unpack_from(">II", binary_bytes, entry_off + 8)
                if slice_off + slice_size > len(binary_bytes) or slice_size < 32:
                    raise ValueError(f"Malformed Mach-O universal slice bounds for {target}")
                _validate_macho64_executable(
                    binary_bytes[slice_off : slice_off + slice_size],
                    target,
                    expected_cpu,
                )
                matched = True
            if not matched:
                raise ValueError(
                    f"Mach-O universal binary does not contain slice 0x{expected_cpu:08x} for {target}"
                )
            return
        raise ValueError(f"Binary for {target} is not a valid 64-bit Mach-O executable")

    # Linux targets require a 64-bit little-endian ELF executable (ET_EXEC or PIE ET_DYN with entry point).
    if len(binary_bytes) < 64 or not binary_bytes.startswith(ELF_MAGIC):
        raise ValueError(f"Binary for {target} is not a valid 64-bit ELF executable")
    if binary_bytes[4] != ELF_CLASS_64 or binary_bytes[5] != ELF_DATA_LSB:
        raise ValueError(f"Binary for {target} must be a 64-bit little-endian ELF executable")
    e_type, e_machine = struct.unpack_from("<HH", binary_bytes, 16)
    e_entry = struct.unpack_from("<Q", binary_bytes, 24)[0]
    expected_machine = (
        ELF_MACHINE_X86_64 if target == "x86_64-unknown-linux-gnu" else ELF_MACHINE_AARCH64
    )
    if e_machine != expected_machine:
        raise ValueError(
            f"ELF machine mismatch for {target}: expected {expected_machine}, got {e_machine}"
        )
    if e_type != ELF_TYPE_EXEC and not (e_type == ELF_TYPE_DYN and e_entry != 0):
        raise ValueError(
            f"ELF binary for {target} is not an executable (e_type={e_type}, e_entry=0x{e_entry:x})"
        )


def archive_filename(version: str, target: str) -> str:
    return f"nux-v{version}-{target}.tar.gz"


def normalize_binary_path(binary_path: Path) -> Path:
    """Normalizes a caller-supplied path to an absolute path without following symlinks."""
    normalized = Path(os.path.abspath(str(binary_path)))
    if not normalized.is_file() or normalized.is_symlink():
        raise ValueError(f"CLI binary must be a regular non-symlink file: {binary_path}")
    return normalized


def build_deterministic_tar_gz(
    binary_path: Path,
    out_archive: Path,
    version: str,
    target: str,
) -> tuple[str, int]:
    """Packs `binary_path` into a reproducible gzipped tar archive.

    Normalizes uid/gid/uname/gname/mtime and gzip header mtime to 0 so repeated
    runs produce byte-identical `.tar.gz` outputs.
    """
    normalized_binary = normalize_binary_path(binary_path)
    binary_bytes = normalized_binary.read_bytes()
    if not binary_bytes:
        raise ValueError(f"CLI binary is empty: {binary_path}")
    validate_binary_for_target(binary_bytes, target)

    root_dir = f"nux-v{version}-{target}"
    tar_buf = io.BytesIO()
    with tarfile.open(fileobj=tar_buf, mode="w", format=tarfile.PAX_FORMAT) as archive:
        dir_info = tarfile.TarInfo(name=root_dir)
        dir_info.type = tarfile.DIRTYPE
        dir_info.mode = 0o755
        dir_info.mtime = 0
        dir_info.uid = 0
        dir_info.gid = 0
        dir_info.uname = ""
        dir_info.gname = ""
        archive.addfile(dir_info)

        bin_info = tarfile.TarInfo(name=f"{root_dir}/nux")
        bin_info.type = tarfile.REGTYPE
        bin_info.size = len(binary_bytes)
        bin_info.mode = 0o755
        bin_info.mtime = 0
        bin_info.uid = 0
        bin_info.gid = 0
        bin_info.uname = ""
        bin_info.gname = ""
        archive.addfile(bin_info, io.BytesIO(binary_bytes))

    out_archive.parent.mkdir(parents=True, exist_ok=True)
    with out_archive.open("wb") as raw_out:
        with gzip.GzipFile(
            filename="",
            mode="wb",
            fileobj=raw_out,
            compresslevel=9,
            mtime=0,
        ) as gz:
            gz.write(tar_buf.getvalue())

    return sha256_file(out_archive), out_archive.stat().st_size


def smoke_test_binary(binary_path: Path, expected_version: str) -> None:
    """Runs an offline zero-cloud CLI smoke loop and verifies the binary's `compiler.version`."""
    resolved_binary = normalize_binary_path(binary_path)
    with tempfile.TemporaryDirectory(prefix="nux-cli-smoke-") as tmp:
        work = Path(tmp)
        exp_dir = work / "hello"
        key_path = work / "smoke.pem"
        archive_path = work / "hello.nux"

        def run_cli(*args: str) -> str:
            proc = subprocess.run(
                [str(resolved_binary), *args],
                cwd=work,
                capture_output=True,
                text=True,
                check=False,
            )
            if proc.returncode != 0:
                raise RuntimeError(
                    f"nux {' '.join(args)} failed (exit {proc.returncode}): {proc.stdout}\n{proc.stderr}"
                )
            return proc.stdout

        help_out = run_cli("--help")
        if "nux build" not in help_out or "nux verify" not in help_out:
            raise RuntimeError("nux --help output missing expected subcommands")

        run_cli("init", str(exp_dir), "--bundle-id", "com.acme.smoke")
        run_cli("check", str(exp_dir), "--standalone")
        keygen_json = json.loads(
            run_cli("keygen", str(key_path), "--key-id", "smoke-2026", "--json")
        )
        pub = keygen_json["publicKey"]
        run_cli(
            "build",
            str(exp_dir),
            str(archive_path),
            "--standalone",
            "--archive",
            "--version",
            "1",
            "--sign-key",
            str(key_path),
            "--key-id",
            "smoke-2026",
        )
        run_cli("verify", str(archive_path), "--public-key", f"smoke-2026={pub}")

        with zipfile.ZipFile(archive_path, "r") as zf:
            manifest = json.loads(zf.read("manifest.json").decode("utf-8"))
        actual_version = manifest.get("compiler", {}).get("version")
        if actual_version != expected_version:
            raise ValueError(
                f"Prebuilt CLI reports compiler.version={actual_version!r}, expected {expected_version!r}"
            )


def build_cli_with_bazel(
    target: str,
    repo_root: Path = ROOT,
    bazel_launcher: Path = BAZEL_LAUNCHER,
) -> Path:
    """Builds `//crates/nux-cli:nux` via the shared Bazel launcher and resolves its output via `cquery`."""
    host_target = detect_host_target()
    if target != host_target:
        raise ValueError(
            f"Cannot build non-host target {target!r} on host {host_target!r} via default Bazel build; "
            "pass --binary <path> with a prebuilt executable for that target"
        )
    options = ["--compilation_mode=opt"]
    subprocess.run(
        ["bash", str(bazel_launcher), "build", *options, CLI_BAZEL_TARGET],
        cwd=repo_root,
        check=True,
    )
    queried = subprocess.check_output(
        ["bash", str(bazel_launcher), "cquery", *options, CLI_BAZEL_TARGET, "--output=files"],
        cwd=repo_root,
        text=True,
    ).strip()
    lines = [line.strip() for line in queried.splitlines() if line.strip()]
    if len(lines) != 1:
        raise ValueError(f"Expected a single Bazel cquery output file for {CLI_BAZEL_TARGET}, got {lines!r}")
    candidate = Path(lines[0])
    binary = candidate if candidate.is_absolute() else (repo_root / candidate)
    if not binary.is_file():
        raise FileNotFoundError(f"Bazel cquery resolved missing nux binary at {binary}")
    return binary


def format_checksums(artifacts: list[dict[str, object]]) -> str:
    sorted_items = sorted(artifacts, key=lambda item: str(item["filename"]))
    return "".join(f"{item['sha256']}  {item['filename']}\n" for item in sorted_items)


def load_existing_artifacts_for_merge(
    output_dir: Path,
    *,
    version: str,
    git_sha: str,
    target: str,
) -> list[dict[str, object]]:
    manifest_path = output_dir / "release-manifest.json"
    existing_tarballs = sorted(p.name for p in output_dir.glob("*.tar.gz"))
    if not manifest_path.exists():
        if existing_tarballs:
            raise ValueError(
                f"Output directory {output_dir} contains untracked tarballs without release-manifest.json: {existing_tarballs}"
            )
        return []

    existing = verify_release_dir(output_dir, expected_cargo_version=None)
    if existing.get("version") != version or existing.get("gitSha") != git_sha:
        raise ValueError(
            f"Output directory {output_dir} already holds release {existing.get('tag')} "
            f"({existing.get('gitSha')}); refuse mixing with v{version} ({git_sha})"
        )
    artifacts = list(existing["artifacts"])
    if any(item.get("target") == target for item in artifacts):
        raise ValueError(
            f"Output directory {output_dir} already contains target {target!r}; use a fresh directory to repackage"
        )
    return artifacts


def write_text_file(path: Path, text: str) -> None:
    """Writes UTF-8 text directly to `path`, respecting existing destination permissions."""
    with path.open("w", encoding="utf-8") as handle:
        handle.write(text)


@contextlib.contextmanager
def release_dir_lock(output_dir: Path):
    """Serializes concurrent target merges targeting the same release output directory."""
    output_dir.mkdir(parents=True, exist_ok=True)
    lock_key = hashlib.sha256(os.path.realpath(output_dir).encode("utf-8")).hexdigest()
    lock_path = Path(tempfile.gettempdir()) / f"nux-cli-release-{lock_key}.lock"
    fd = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        yield
    finally:
        try:
            fcntl.flock(fd, fcntl.LOCK_UN)
        finally:
            os.close(fd)


def package_release(
    output_dir: Path,
    *,
    binary_path: Path,
    target: str,
    version: str,
    git_sha: str,
    run_smoke: bool,
    expected_cargo_version: str | None = None,
) -> Path:
    validate_target(target)
    validate_version(version, expected_cargo_version=expected_cargo_version)
    if not SHA40_RE.fullmatch(git_sha):
        raise ValueError(f"Expected full 40-char lowercase git SHA, got {git_sha!r}")

    normalized_binary = normalize_binary_path(binary_path)
    validate_binary_for_target(normalized_binary.read_bytes(), target)
    if run_smoke:
        smoke_test_binary(normalized_binary, expected_version=version)

    with release_dir_lock(output_dir):
        prior_artifacts = load_existing_artifacts_for_merge(
            output_dir,
            version=version,
            git_sha=git_sha,
            target=target,
        )

        manifest_path = output_dir / "release-manifest.json"
        checksums_path = output_dir / "SHA256SUMS.txt"
        prior_manifest_bytes = manifest_path.read_bytes() if manifest_path.exists() else None
        prior_checksums_bytes = checksums_path.read_bytes() if checksums_path.exists() else None

        name = archive_filename(version, target)
        archive_path = output_dir / name
        token = uuid.uuid4().hex
        staged_archive = output_dir / f".{name}.{token}.tmp"

        try:
            archive_sha256, size_bytes = build_deterministic_tar_gz(
                binary_path=normalized_binary,
                out_archive=staged_archive,
                version=version,
                target=target,
            )
            binary_sha256 = sha256_file(normalized_binary)
            verify_tar_members(staged_archive, f"nux-v{version}-{target}", binary_sha256, target)

            artifact_entry: dict[str, object] = {
                "target": target,
                "filename": name,
                "sha256": archive_sha256,
                "sizeBytes": size_bytes,
                "binaryPath": f"nux-v{version}-{target}/nux",
                "binarySha256": binary_sha256,
            }
            merged_artifacts = sorted(
                [*prior_artifacts, artifact_entry],
                key=lambda item: str(item["target"]),
            )
            manifest = {
                "schema": MANIFEST_SCHEMA,
                "version": version,
                "tag": f"nux-cli-v{version}",
                "gitSha": git_sha,
                "artifacts": merged_artifacts,
            }
            manifest_text = json.dumps(manifest, indent=2, sort_keys=False) + "\n"
            checksums_text = format_checksums(merged_artifacts)

            # Write checksums and manifest cleanly, rolling back all state on any error.
            staged_archive.replace(archive_path)
            write_text_file(checksums_path, checksums_text)
            write_text_file(manifest_path, manifest_text)
            verify_release_dir(output_dir, expected_cargo_version=expected_cargo_version)
            return manifest_path
        except Exception:
            if staged_archive.exists():
                staged_archive.unlink(missing_ok=True)
            if archive_path.exists():
                archive_path.unlink(missing_ok=True)
            if prior_manifest_bytes is not None:
                try:
                    manifest_path.write_bytes(prior_manifest_bytes)
                except OSError:
                    pass
            elif manifest_path.exists():
                manifest_path.unlink(missing_ok=True)
            if prior_checksums_bytes is not None:
                try:
                    checksums_path.write_bytes(prior_checksums_bytes)
                except OSError:
                    pass
            elif checksums_path.exists():
                checksums_path.unlink(missing_ok=True)
            raise


def verify_tar_members(
    archive_path: Path,
    expected_root: str,
    expected_binary_sha256: str,
    target: str,
) -> None:
    expected_bin = f"{expected_root}/nux"
    seen_names: list[str] = []
    binary_found = False

    try:
        with gzip.open(archive_path, "rb") as gz:
            tar_bytes = gz.read()
    except (EOFError, gzip.BadGzipFile, zlib.error, OSError) as exc:
        raise ValueError(f"Invalid or truncated gzip stream in {archive_path.name}: {exc}") from exc

    try:
        tar_ctx = tarfile.open(fileobj=io.BytesIO(tar_bytes), mode="r:")
    except tarfile.TarError as exc:
        raise ValueError(f"Invalid tar archive in {archive_path.name}: {exc}") from exc

    with tar_ctx as archive:
        for member in archive.getmembers():
            name = member.name
            if (
                not name
                or name.startswith("/")
                or "\\" in name
                or ".." in name.split("/")
                or member.issym()
                or member.islnk()
            ):
                raise ValueError(f"Unsafe tar member in {archive_path.name}: {name!r}")
            seen_names.append(name)
            if name == expected_root:
                if not member.isdir():
                    raise ValueError(f"Expected directory entry for {expected_root!r}")
            elif name == expected_bin:
                if not member.isfile():
                    raise ValueError(f"Expected regular file entry for {expected_bin!r}")
                if not (member.mode & stat.S_IXUSR):
                    raise ValueError(f"CLI binary entry {expected_bin!r} is not executable")
                extracted = archive.extractfile(member)
                if extracted is None:
                    raise ValueError(f"Could not read {expected_bin!r} from {archive_path.name}")
                binary_bytes = extracted.read()
                validate_binary_for_target(binary_bytes, target)
                actual_sha = hashlib.sha256(binary_bytes).hexdigest()
                if actual_sha != expected_binary_sha256:
                    raise ValueError(
                        f"Binary SHA-256 mismatch for {expected_bin}: expected {expected_binary_sha256}, got {actual_sha}"
                    )
                binary_found = True
            else:
                raise ValueError(f"Unexpected tar member in {archive_path.name}: {name!r}")

    if not binary_found:
        raise ValueError(f"Archive {archive_path.name} missing expected binary {expected_bin!r}")
    if len(seen_names) != len(set(seen_names)):
        raise ValueError(f"Duplicate tar members in {archive_path.name}")


def verify_release_dir(output_dir: Path, expected_cargo_version: str | None = None) -> dict[str, object]:
    manifest_path = output_dir / "release-manifest.json"
    checksums_path = output_dir / "SHA256SUMS.txt"
    if not manifest_path.is_file():
        raise ValueError(f"Missing release-manifest.json in {output_dir}")
    if not checksums_path.is_file():
        raise ValueError(f"Missing SHA256SUMS.txt in {output_dir}")

    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("schema") != MANIFEST_SCHEMA:
        raise ValueError(f"Unsupported manifest schema: {manifest.get('schema')!r}")

    version = validate_version(str(manifest.get("version", "")), expected_cargo_version)
    if manifest.get("tag") != f"nux-cli-v{version}":
        raise ValueError(f"Manifest tag {manifest.get('tag')!r} does not match version {version!r}")
    if not SHA40_RE.fullmatch(str(manifest.get("gitSha", ""))):
        raise ValueError(f"Invalid manifest gitSha: {manifest.get('gitSha')!r}")

    artifacts = manifest.get("artifacts")
    if not isinstance(artifacts, list) or not artifacts:
        raise ValueError("Manifest artifacts must be a non-empty list")

    checksum_map: dict[str, str] = {}
    for raw_line in checksums_path.read_text(encoding="utf-8").splitlines():
        if not raw_line.strip():
            continue
        parts = raw_line.split("  ", 1)
        if len(parts) != 2 or not SHA256_RE.fullmatch(parts[0]):
            raise ValueError(f"Malformed SHA256SUMS.txt line: {raw_line!r}")
        if parts[1] in checksum_map:
            raise ValueError(f"Duplicate filename in SHA256SUMS.txt: {parts[1]!r}")
        checksum_map[parts[1]] = parts[0]

    seen_targets: set[str] = set()
    manifest_filenames: set[str] = set()
    for item in artifacts:
        target = validate_target(str(item.get("target", "")))
        if target in seen_targets:
            raise ValueError(f"Duplicate target in manifest: {target}")
        seen_targets.add(target)

        expected_name = archive_filename(version, target)
        filename = str(item.get("filename", ""))
        if filename != expected_name:
            raise ValueError(f"Unexpected artifact filename {filename!r}; expected {expected_name!r}")
        manifest_filenames.add(filename)

        declared_sha = str(item.get("sha256", ""))
        declared_bin_sha = str(item.get("binarySha256", ""))
        if not SHA256_RE.fullmatch(declared_sha) or not SHA256_RE.fullmatch(declared_bin_sha):
            raise ValueError(f"Invalid SHA-256 digest in manifest for {filename}")

        archive_path = output_dir / filename
        if not archive_path.is_file() or archive_path.is_symlink():
            raise ValueError(f"Missing release archive: {archive_path}")
        actual_sha = sha256_file(archive_path)
        if actual_sha != declared_sha:
            raise ValueError(
                f"Archive SHA-256 mismatch for {filename}: expected {declared_sha}, got {actual_sha}"
            )
        if checksum_map.get(filename) != actual_sha:
            raise ValueError(f"SHA256SUMS.txt mismatch for {filename}")
        if archive_path.stat().st_size != item.get("sizeBytes"):
            raise ValueError(f"Archive byte size mismatch for {filename}")

        expected_root = f"nux-v{version}-{target}"
        if item.get("binaryPath") != f"{expected_root}/nux":
            raise ValueError(f"Unexpected binaryPath {item.get('binaryPath')!r} for {filename}")
        verify_tar_members(archive_path, expected_root, declared_bin_sha, target)

    if set(checksum_map.keys()) != manifest_filenames:
        raise ValueError("SHA256SUMS.txt does not match the artifact set in release-manifest.json")

    present_tarballs = {entry.name for entry in output_dir.glob("*.tar.gz")}
    untracked = sorted(present_tarballs - manifest_filenames)
    if untracked:
        raise ValueError(
            f"Unaccounted release tarball(s) in {output_dir}: {untracked}"
        )

    return manifest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    pkg = sub.add_parser("package", help="Package a reproducible `nux` CLI release tarball.")
    pkg.add_argument("--output", required=True, type=Path, help="Output directory for release artifacts.")
    pkg.add_argument("--binary", type=Path, help="Path to compiled `nux` binary (builds host target via Bazel when omitted).")
    pkg.add_argument("--target", help="Target triple (defaults to host target).")
    pkg.add_argument("--version", help="CLI version (defaults to crates/nux-cli/Cargo.toml).")
    pkg.add_argument("--git-sha", help="40-char git commit SHA (defaults to git rev-parse HEAD; must match HEAD for Bazel builds).")
    pkg.add_argument("--skip-smoke", action="store_true", help="Skip host CLI smoke test (for cross-compiled binaries).")

    ver = sub.add_parser("verify", help="Verify release-manifest.json, SHA256SUMS.txt, and archive contents.")
    ver.add_argument("--dir", required=True, type=Path, help="Packaged release output directory.")
    ver.add_argument("--ignore-cargo-version", action="store_true", help="Skip comparing against local Cargo.toml.")

    args = parser.parse_args(argv)
    if args.command == "package":
        cargo_version = read_cli_version()
        version = args.version or cargo_version
        host_target = detect_host_target()
        target = args.target or host_target
        if args.binary is None:
            ensure_clean_git_tree()
            head_sha = resolve_git_sha()
            if args.git_sha is not None and args.git_sha != head_sha:
                raise ValueError(
                    f"--git-sha {args.git_sha} does not match current checkout HEAD {head_sha} for a Bazel build"
                )
            git_sha = head_sha
            binary = build_cli_with_bazel(target=target)
        else:
            git_sha = args.git_sha if args.git_sha is not None else resolve_git_sha()
            binary = normalize_binary_path(args.binary)
        run_smoke = not args.skip_smoke and target == host_target
        manifest_path = package_release(
            args.output,
            binary_path=binary,
            target=target,
            version=version,
            git_sha=git_sha,
            run_smoke=run_smoke,
            expected_cargo_version=cargo_version,
        )
        print(f"Packaged and verified standalone nux CLI release at {manifest_path}")
        return 0

    expected_ver = None if args.ignore_cargo_version else read_cli_version()
    manifest = verify_release_dir(args.dir, expected_cargo_version=expected_ver)
    print(f"Verified nux CLI release {manifest['tag']} ({len(manifest['artifacts'])} target(s))")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError, RuntimeError, subprocess.CalledProcessError) as exc:
        print(f"nux-cli-release: {exc}", file=sys.stderr)
        sys.exit(1)
