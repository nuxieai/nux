#!/usr/bin/env python3
"""Shared Luau bytecode version bounds extraction and receipt validation."""

from __future__ import annotations

import hashlib
import os
import pathlib
import re
import subprocess

REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
LUAU_BYTECODE_VERSION_SOURCE = "crates/nux-luau-vm/src/bytecode/mod.rs"
LUAU_VERSION_MIN_RE = re.compile(
    r"\bpub\s+const\s+VERSION_MIN\s*:\s*u8\s*=\s*([^;]+?)\s*;",
)
LUAU_VERSION_MAX_RE = re.compile(
    r"\bpub\s+const\s+VERSION_MAX\s*:\s*u8\s*=\s*([^;]+?)\s*;",
)
_RUST_HEX_RE = re.compile(r"^0x_*[0-9a-fA-F][0-9a-fA-F_]*$")
_RUST_OCT_RE = re.compile(r"^0o_*[0-7][0-7_]*$")
_RUST_BIN_RE = re.compile(r"^0b_*[01][01_]*$")
_RUST_DEC_RE = re.compile(r"^[0-9][0-9_]*$")
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_GIT_SHA_RE = re.compile(r"^[0-9a-f]{40}$")
_GIT_LOCAL_REPO_ENV_VARS = frozenset(
    {
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CEILING_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_CONFIG",
        "GIT_DIR",
        "GIT_GRAFT_FILE",
        "GIT_IMPLICIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_NAMESPACE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_PREFIX",
        "GIT_REPLACE_REF_BASE",
        "GIT_SHALLOW_FILE",
        "GIT_SUPER_PREFIX",
        "GIT_WORK_TREE",
    }
)


def _git_supports_offline_lookup(repo_root: pathlib.Path, git_env: dict[str, str]) -> bool:
    """Return True if Git historical object lookups are guaranteed not to hit the network."""
    try:
        promisor = subprocess.run(
            [
                "git",
                "-C",
                str(repo_root),
                "config",
                "--get-regexp",
                r"^(remote\..*\.promisor|extensions\.partialclone)$",
            ],
            check=False,
            capture_output=True,
            env=git_env,
        )
    except OSError:
        return False
    # Exit 1 means no matching partial-clone/promisor config -> ordinary local repo.
    if promisor.returncode == 1 and not promisor.stdout.strip():
        return True
    if promisor.returncode != 0:
        return False
    # Partial clone detected: probe --no-lazy-fetch directly (added alongside
    # GIT_NO_LAZY_FETCH=1 in Git 2.45.0) rather than parsing version strings.
    try:
        probe = subprocess.run(
            ["git", "--no-lazy-fetch", "--version"],
            check=False,
            capture_output=True,
            env=git_env,
        )
    except OSError:
        return False
    return probe.returncode == 0


def strip_rust_comments_and_strings(
    source: str,
    *,
    error_cls: type[Exception] = ValueError,
) -> str:
    """Replace Rust comments and string/char literals with spaces, preserving newlines."""
    out: list[str] = []
    n = len(source)
    i = 0
    while i < n:
        ch = source[i]
        # Line comment: //...
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            out.append(" ")
            i += 2
            while i < n and source[i] != "\n":
                i += 1
            continue
        # Nested block comment: /* ... */
        if ch == "/" and i + 1 < n and source[i + 1] == "*":
            out.append(" ")
            i += 2
            depth = 1
            while i < n and depth > 0:
                if source[i] == "/" and i + 1 < n and source[i + 1] == "*":
                    depth += 1
                    i += 2
                elif source[i] == "*" and i + 1 < n and source[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    if source[i] == "\n":
                        out.append("\n")
                    i += 1
            if depth != 0:
                raise error_cls(
                    f"unterminated block comment in {LUAU_BYTECODE_VERSION_SOURCE}"
                )
            continue
        # Raw string literal: r#*"..."#* (or br/cr prefixed)
        raw_start = None
        if ch == "r" and (
            i == 0 or not (source[i - 1].isalnum() or source[i - 1] == "_")
        ):
            raw_start = i + 1
        elif (
            ch in ("b", "c")
            and i + 1 < n
            and source[i + 1] == "r"
            and (i == 0 or not (source[i - 1].isalnum() or source[i - 1] == "_"))
        ):
            raw_start = i + 2
        if raw_start is not None:
            j = raw_start
            while j < n and source[j] == "#":
                j += 1
            if j < n and source[j] == '"':
                hashes = j - raw_start
                closing = '"' + ("#" * hashes)
                end = source.find(closing, j + 1)
                if end == -1:
                    raise error_cls(
                        f"unterminated raw string literal in {LUAU_BYTECODE_VERSION_SOURCE}"
                    )
                out.append(" ")
                out.append("\n" * source[i : end + len(closing)].count("\n"))
                i = end + len(closing)
                continue
        # Normal / byte / C string literal
        if ch == '"':
            out.append(" ")
            i += 1
            closed = False
            while i < n:
                if source[i] == "\\" and i + 1 < n:
                    if source[i + 1] == "\n":
                        out.append("\n")
                    i += 2
                elif source[i] == '"':
                    i += 1
                    closed = True
                    break
                else:
                    if source[i] == "\n":
                        out.append("\n")
                    i += 1
            if not closed:
                raise error_cls(
                    f"unterminated string literal in {LUAU_BYTECODE_VERSION_SOURCE}"
                )
            continue
        # Character / byte literal (avoid consuming Rust lifetimes like 'a or 'static)
        if ch == "'":
            if (
                i + 2 < n
                and source[i + 1] != "\\"
                and source[i + 1] != "'"
                and source[i + 1] != "\n"
                and source[i + 2] == "'"
            ):
                out.append(" ")
                i += 3
                continue
            if i + 1 < n and source[i + 1] == "\\":
                j = i + 2
                if j < n:
                    j += 1
                while j < n and source[j] != "'" and source[j] != "\n" and j - i <= 12:
                    j += 1
                if j < n and source[j] == "'":
                    out.append(" ")
                    i = j + 1
                    continue
        out.append(ch)
        i += 1
    return "".join(out)


def _parse_rust_u8_literal(
    raw: str,
    *,
    name: str,
    error_cls: type[Exception] = ValueError,
) -> int:
    token = raw.strip()
    body = token[:-2] if token.endswith("u8") else token
    if _RUST_HEX_RE.match(body) is not None:
        return int(body[2:].replace("_", ""), 16)
    if _RUST_OCT_RE.match(body) is not None:
        return int(body[2:].replace("_", ""), 8)
    if _RUST_BIN_RE.match(body) is not None:
        return int(body[2:].replace("_", ""), 2)
    if _RUST_DEC_RE.match(body) is not None:
        return int(body.replace("_", ""), 10)
    raise error_cls(
        f"{LUAU_BYTECODE_VERSION_SOURCE} {name} must be a simple Rust u8 integer literal, got {token!r}"
    )


def luau_bytecode_version_bounds_from_source(
    source: str,
    *,
    error_cls: type[Exception] = ValueError,
) -> tuple[int, int]:
    """Parse (VERSION_MIN, VERSION_MAX) from Rust source text."""
    stripped = strip_rust_comments_and_strings(source, error_cls=error_cls)
    min_matches = LUAU_VERSION_MIN_RE.findall(stripped)
    max_matches = LUAU_VERSION_MAX_RE.findall(stripped)
    if len(min_matches) != 1 or len(max_matches) != 1:
        raise error_cls(
            f"{LUAU_BYTECODE_VERSION_SOURCE} must declare exactly one VERSION_MIN and one VERSION_MAX"
        )
    version_min = _parse_rust_u8_literal(
        min_matches[0], name="VERSION_MIN", error_cls=error_cls
    )
    version_max = _parse_rust_u8_literal(
        max_matches[0], name="VERSION_MAX", error_cls=error_cls
    )
    if version_min < 1 or version_max > 255 or version_min > version_max:
        raise error_cls(
            f"{LUAU_BYTECODE_VERSION_SOURCE} has invalid Luau bytecode version bounds: "
            f"min={version_min}, max={version_max}"
        )
    return (version_min, version_max)


def luau_bytecode_version_bounds(
    repo_root: pathlib.Path = REPO_ROOT,
    *,
    error_cls: type[Exception] = ValueError,
) -> tuple[int, int]:
    """Read (VERSION_MIN, VERSION_MAX) directly from nux-luau-vm."""
    source_path = repo_root / LUAU_BYTECODE_VERSION_SOURCE
    if not source_path.is_file() or source_path.is_symlink():
        raise error_cls(
            f"Luau bytecode version source is missing or not a regular file: {LUAU_BYTECODE_VERSION_SOURCE}"
        )
    try:
        raw = source_path.read_bytes()
    except OSError as error:
        raise error_cls(
            f"cannot read {LUAU_BYTECODE_VERSION_SOURCE}: {error}"
        ) from error
    if b"\r" in raw:
        raise error_cls(
            f"{LUAU_BYTECODE_VERSION_SOURCE} must use canonical LF line endings"
        )
    try:
        source = raw.decode("utf-8")
    except UnicodeError as error:
        raise error_cls(
            f"cannot decode {LUAU_BYTECODE_VERSION_SOURCE}: {error}"
        ) from error
    return luau_bytecode_version_bounds_from_source(source, error_cls=error_cls)


def expected_luau_bytecode_bounds_for_build_inputs(
    metadata: object,
    build_inputs: object,
    repo_root: pathlib.Path = REPO_ROOT,
    *,
    error_cls: type[Exception] = ValueError,
) -> tuple[int, int] | None:
    """Resolve authenticated VM bytecode bounds matching build_inputs/buildSourceRevision.

    For clean revisions present in Git, verifies build_inputs' SHA-256 (when recorded)
    against `git show <buildSourceRevision>:<source>` and returns that revision's bounds.
    When the revision is dirty or unavailable locally, falls back to the local checkout
    file if its SHA-256 matches build_inputs, or returns None so callers rely on the
    bounds already attested inside BUILD_INPUTS.json.
    """
    if not isinstance(build_inputs, dict):
        return None
    files = build_inputs.get("files")
    expected_sha: str | None = None
    if isinstance(files, list):
        for entry in files:
            if (
                isinstance(entry, dict)
                and entry.get("path") == LUAU_BYTECODE_VERSION_SOURCE
                and isinstance(entry.get("sha256"), str)
                and _SHA256_RE.match(entry["sha256"]) is not None
            ):
                expected_sha = entry["sha256"]
                break

    revision = (
        metadata.get("buildSourceRevision") if isinstance(metadata, dict) else None
    )
    historical_blob_oid: str | None = None
    if isinstance(revision, str) and _GIT_SHA_RE.match(revision) is not None:
        git_env = {
            key: value
            for key, value in os.environ.items()
            if key not in _GIT_LOCAL_REPO_ENV_VARS
        }
        git_env.update(
            {
                "GIT_NO_LAZY_FETCH": "1",
                "GIT_NO_REPLACE_OBJECTS": "1",
                "GIT_TERMINAL_PROMPT": "0",
            }
        )
        has_commit = None
        if _git_supports_offline_lookup(repo_root, git_env):
            try:
                has_commit = subprocess.run(
                    ["git", "-C", str(repo_root), "cat-file", "-e", f"{revision}^{{commit}}"],
                    check=False,
                    capture_output=True,
                    env=git_env,
                )
            except OSError:
                has_commit = None
        if has_commit is not None and has_commit.returncode == 0:
            try:
                tree_entry = subprocess.run(
                    [
                        "git",
                        "-C",
                        str(repo_root),
                        "ls-tree",
                        "--full-tree",
                        revision,
                        "--",
                        LUAU_BYTECODE_VERSION_SOURCE,
                    ],
                    check=False,
                    capture_output=True,
                    env=git_env,
                )
            except OSError:
                tree_entry = None
            if tree_entry is not None and tree_entry.returncode == 0:
                entry_line = tree_entry.stdout.strip()
                if not entry_line:
                    raise error_cls(
                        f"clean buildSourceRevision {revision} does not contain {LUAU_BYTECODE_VERSION_SOURCE}"
                    )
                entry_parts = entry_line.split()
                if len(entry_parts) >= 3 and entry_parts[1] == b"blob":
                    historical_blob_oid = entry_parts[2].decode("ascii", errors="ignore")
                try:
                    completed = subprocess.run(
                        [
                            "git",
                            "-C",
                            str(repo_root),
                            "show",
                            f"{revision}:{LUAU_BYTECODE_VERSION_SOURCE}",
                        ],
                        check=False,
                        capture_output=True,
                        env=git_env,
                    )
                except OSError:
                    completed = None
                if completed is not None and completed.returncode == 0:
                    actual_bytes = completed.stdout
                    if b"\r" in actual_bytes:
                        raise error_cls(
                            f"{revision}:{LUAU_BYTECODE_VERSION_SOURCE} must use canonical LF line endings"
                        )
                    actual_sha = hashlib.sha256(actual_bytes).hexdigest()
                    if expected_sha is not None and expected_sha != actual_sha:
                        raise error_cls(
                            f"build-input manifest hash for {LUAU_BYTECODE_VERSION_SOURCE} "
                            f"({expected_sha}) does not match clean buildSourceRevision {revision} ({actual_sha})"
                        )
                    try:
                        source = actual_bytes.decode("utf-8")
                    except UnicodeError as error:
                        raise error_cls(
                            f"cannot decode {revision}:{LUAU_BYTECODE_VERSION_SOURCE}: {error}"
                        ) from error
                    return luau_bytecode_version_bounds_from_source(
                        source, error_cls=error_cls
                    )

    if expected_sha is None:
        return None

    source_path = repo_root / LUAU_BYTECODE_VERSION_SOURCE
    if source_path.is_file() and not source_path.is_symlink():
        try:
            raw = source_path.read_bytes()
        except OSError:
            raw = None
        if raw is not None and hashlib.sha256(raw).hexdigest() == expected_sha:
            if historical_blob_oid is not None:
                blob_header = f"blob {len(raw)}\0".encode("ascii")
                checkout_blob_oid = (
                    hashlib.sha256(blob_header + raw).hexdigest()
                    if len(historical_blob_oid) == 64
                    else hashlib.sha1(blob_header + raw).hexdigest()
                )
                if checkout_blob_oid != historical_blob_oid:
                    raise error_cls(
                        f"build-input manifest for {LUAU_BYTECODE_VERSION_SOURCE} matches checkout blob "
                        f"{checkout_blob_oid}, which contradicts clean buildSourceRevision {revision} "
                        f"blob {historical_blob_oid}"
                    )
            if b"\r" in raw:
                raise error_cls(
                    f"{LUAU_BYTECODE_VERSION_SOURCE} must use canonical LF line endings"
                )
            try:
                source = raw.decode("utf-8")
            except UnicodeError as error:
                raise error_cls(
                    f"cannot decode {LUAU_BYTECODE_VERSION_SOURCE}: {error}"
                ) from error
            return luau_bytecode_version_bounds_from_source(
                source, error_cls=error_cls
            )

    return None


def luau_bytecode_version_bounds_matching_build_inputs(
    build_inputs: object,
    repo_root: pathlib.Path = REPO_ROOT,
    *,
    error_cls: type[Exception] = ValueError,
) -> tuple[int, int]:
    """Read (VERSION_MIN, VERSION_MAX) from repo_root only if its SHA-256 matches build_inputs."""
    if not isinstance(build_inputs, dict):
        raise error_cls("build inputs must be an object")
    files = build_inputs.get("files")
    expected_sha: str | None = None
    if isinstance(files, list):
        for entry in files:
            if (
                isinstance(entry, dict)
                and entry.get("path") == LUAU_BYTECODE_VERSION_SOURCE
                and isinstance(entry.get("sha256"), str)
                and _SHA256_RE.match(entry["sha256"]) is not None
            ):
                expected_sha = entry["sha256"]
                break
    if expected_sha is None:
        raise error_cls(
            f"build-input manifest is missing required Luau source {LUAU_BYTECODE_VERSION_SOURCE}"
        )
    source_path = repo_root / LUAU_BYTECODE_VERSION_SOURCE
    if not source_path.is_file() or source_path.is_symlink():
        raise error_cls(
            f"Luau bytecode version source is missing or not a regular file: {LUAU_BYTECODE_VERSION_SOURCE}"
        )
    try:
        raw = source_path.read_bytes()
    except OSError as error:
        raise error_cls(
            f"cannot read {LUAU_BYTECODE_VERSION_SOURCE}: {error}"
        ) from error
    if b"\r" in raw:
        raise error_cls(
            f"{LUAU_BYTECODE_VERSION_SOURCE} must use canonical LF line endings"
        )
    actual_sha = hashlib.sha256(raw).hexdigest()
    if actual_sha != expected_sha:
        raise error_cls(
            f"build-input manifest hash for {LUAU_BYTECODE_VERSION_SOURCE} "
            f"({expected_sha}) does not match checkout ({actual_sha})"
        )
    try:
        source = raw.decode("utf-8")
    except UnicodeError as error:
        raise error_cls(
            f"cannot decode {LUAU_BYTECODE_VERSION_SOURCE}: {error}"
        ) from error
    return luau_bytecode_version_bounds_from_source(source, error_cls=error_cls)


def validate_luau_bytecode_version_bounds(
    document: dict[str, object],
    *,
    expected_bounds: tuple[int, int] | None = None,
    error_cls: type[Exception] = ValueError,
) -> tuple[int, int]:
    """Validate luauBytecodeVersionMin/Max integer bounds on a receipt document."""
    version_min = document.get("luauBytecodeVersionMin")
    version_max = document.get("luauBytecodeVersionMax")
    if (
        isinstance(version_min, bool)
        or not isinstance(version_min, int)
        or version_min < 1
        or version_min > 255
    ):
        raise error_cls(
            "luauBytecodeVersionMin must be a positive byte integer (1..=255)"
        )
    if (
        isinstance(version_max, bool)
        or not isinstance(version_max, int)
        or version_max < 1
        or version_max > 255
    ):
        raise error_cls(
            "luauBytecodeVersionMax must be a positive byte integer (1..=255)"
        )
    if version_min > version_max:
        raise error_cls(
            f"luauBytecodeVersionMin ({version_min}) must be <= luauBytecodeVersionMax ({version_max})"
        )
    bounds = (version_min, version_max)
    if expected_bounds is not None and bounds != expected_bounds:
        raise error_cls(
            f"Luau bytecode version bounds {bounds} do not match "
            f"{LUAU_BYTECODE_VERSION_SOURCE} {expected_bounds}"
        )
    return bounds
