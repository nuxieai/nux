#!/usr/bin/env python3
"""Direct Rust distribution builds and their configured Bazel input evidence."""

from __future__ import annotations

import argparse
import contextlib
import fcntl
import hashlib
import importlib.util
import inspect
import json
import os
from pathlib import Path
import re
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tempfile
import threading
import tomllib
import uuid
import zipfile

try:
    from .bazel_cache import startup_options
except ImportError:
    from bazel_cache import startup_options

BAZEL_VERSION = "9.3.0"
RUST_VERSION = "1.94.1"
ANDROID_NDK_VERSION = "29.0.14206865"
ANDROID_API_LEVEL = "23"
ANDROID_LOAD_ALIGNMENT = 0x4000
ANDROID_TARGETS = {
    "aarch64-linux-android": 183,
    "x86_64-linux-android": 62,
}
ANDROID_LABEL = "//crates/nux-capi:nux-capi__android__cdylib"
APPLE_LABEL = "//crates/nux-apple-product-extension:nux-apple-product-extension__apple__staticlib"
PROVENANCE_KEYS = (
    "NUX_RUNTIME_SOURCE_REVISION", "NUX_RUNTIME_BUILD_INPUTS_HASH",
    "NUX_RUNTIME_CONTRACT_FINGERPRINT", "NUX_RUNTIME_BUILD_PROFILE",
    "NUX_RUNTIME_RUSTC_VERSION", "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE",
)
PROVENANCE_RECORD = re.compile(rb'\{"schemaVersion":6,"rootPackage":"nux-capi"[^{}\r\n]*\}')
ANDROID_DISTRIBUTION_FALLBACK_EXIT = 10
ANDROID_DISTRIBUTION_FILES = (
    "NuxAndroid.zip",
    "NuxAndroid.json",
    "NuxAndroid-BUILD_INPUTS.json",
    "NuxAndroid-SIZE_REPORT.json",
)
ANDROID_PREBUILT_FILES = (
    "THIRD_PARTY_NOTICES.md",
    "include/nux_capi.generated.h",
    "include/nux_machine.h",
    "jniLibs/arm64-v8a/libnux_capi.so",
    "jniLibs/x86_64/libnux_capi.so",
)
_SHA256_HEX = re.compile(r"^[0-9a-f]{64}\Z")
_GIT_SHA_HEX = re.compile(r"^[0-9a-f]{40}\Z")
_IMMEDIATE_ABORT_HOST_TOOL_REPOS = {
    "macos_aarch64": "rust_macos_aarch64__aarch64-apple-darwin__stable_tools",
    "macos_x86_64": "rust_macos_x86_64__x86_64-apple-darwin__stable_tools",
    "linux_x86_64": "rust_linux_x86_64__x86_64-unknown-linux-gnu__stable_tools",
    "linux_aarch64": "rust_linux_aarch64__aarch64-unknown-linux-gnu__stable_tools",
}
_STOCK_RUSTC_PATTERN = re.compile(r"(?:^|/)external/([^/]+)/rust_toolchain/bin/rustc$")
_IMMEDIATE_ABORT_RUSTC_PATTERN = re.compile(
    r"(?:^|/)external/([^/]*nux_immediate_abort_(macos_aarch64|macos_x86_64|linux_x86_64|linux_aarch64))/rust_toolchain_([^/]+)/bin/rustc$"
)
_EXTERNAL_RUSTC_FILE_PATTERN = re.compile(r"^(?:.*/)?external/([^/]+)/bin/rustc$")
_NESTED_MODAL_STARTUP_PATTERN = re.compile(r"^--host_jvm_args=-Xmx[1-9][0-9]*m\Z")
_NESTED_MODAL_REMOTE_CACHE_PATTERN = re.compile(r"^--remote_cache=grpc://127\.0\.0\.1:([1-9][0-9]{0,4})\Z")
_NESTED_MODAL_COMMAND_LITERALS = frozenset({
    "--remote_executor=",
    "--spawn_strategy=local",
    "--strategy=TestRunner=local",
    "--remote_local_fallback=false",
    "--remote_instance_name=homelab",
    "--remote_upload_local_results=false",
    "--remote_verify_downloads=true",
    "--remote_download_outputs=all",
    "--disk_cache=",
    "--repository_cache=/downloads/repositories",
    "--repo_contents_cache=/downloads/repository-contents",
    "--inject_repository=nuxie_homelab_platform=/job/platform",
    "--extra_execution_platforms=@nuxie_homelab_platform//:linux",
    "--remote_accept_cached=false",
})
_NESTED_MODAL_COMMAND_PATTERNS = (
    re.compile(r"^--jobs=[1-9][0-9]*\Z"),
    re.compile(r"^--local_test_jobs=[1-9][0-9]*\Z"),
    re.compile(r"^--local_resources=(?:cpu|memory)=[1-9][0-9]*\Z"),
    re.compile(r"^--remote_timeout=[1-9][0-9]*s\Z"),
    re.compile(r"^--remote_retries=[0-9]+\Z"),
    re.compile(r"^--remote_max_connections=[1-9][0-9]*\Z"),
    re.compile(r"^--repo_env=NUXIE_BAZEL_BOOTSTRAP_JOBS=[1-9][0-9]*\Z"),
    re.compile(r"^--action_env=NUXIE_HOMELAB_NATIVE_DOMAIN=[0-9a-f]{64}\Z"),
    re.compile(r"^--host_action_env=NUXIE_HOMELAB_NATIVE_DOMAIN=[0-9a-f]{64}\Z"),
)


def _is_allowed_nested_modal_command_flag(flag):
    if not isinstance(flag, str):
        return False
    if flag in _NESTED_MODAL_COMMAND_LITERALS:
        return True
    cache_match = _NESTED_MODAL_REMOTE_CACHE_PATTERN.match(flag)
    if cache_match is not None:
        return 1 <= int(cache_match.group(1)) <= 65535
    return any(pattern.match(flag) is not None for pattern in _NESTED_MODAL_COMMAND_PATTERNS)


def _load_nested_modal_flags():
    """Load strictly allowlisted backend Bazel flags only during nested Modal execution."""
    encoded = os.environ.get("NUXIE_BAZEL_MODAL_FLAGS_FILE")
    if not encoded:
        return [], []
    if os.environ.get("_NUXIE_POOL_NESTED") != "1":
        raise ValueError("NUXIE_BAZEL_MODAL_FLAGS_FILE is only allowed when _NUXIE_POOL_NESTED=1")
    path = Path(encoded)
    if not path.is_file() or path.is_symlink():
        raise ValueError(f"NUXIE_BAZEL_MODAL_FLAGS_FILE must be an ordinary file: {path}")
    try:
        document = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ValueError(f"NUXIE_BAZEL_MODAL_FLAGS_FILE is malformed JSON: {path}") from error
    if not isinstance(document, dict) or not set(document.keys()) <= {"startup", "command"}:
        raise ValueError("NUXIE_BAZEL_MODAL_FLAGS_FILE must be an object with only 'startup' and 'command' keys")
    startup = document.get("startup", [])
    command = document.get("command", [])
    if not isinstance(startup, list) or not isinstance(command, list):
        raise ValueError("NUXIE_BAZEL_MODAL_FLAGS_FILE 'startup' and 'command' must be lists")
    for flag in startup:
        if not isinstance(flag, str) or _NESTED_MODAL_STARTUP_PATTERN.match(flag) is None:
            raise ValueError(f"disallowed nested Modal Bazel startup flag: {flag!r}")
    for flag in command:
        if not _is_allowed_nested_modal_command_flag(flag):
            raise ValueError(f"disallowed nested Modal Bazel command flag: {flag!r}")
    return list(startup), list(command)


def pool_router(startup):
    if (any(os.environ.get(key) == value for key, value in
            (("NUXIE_EXECUTION", "local"), ("NUXIE_HOMELAB", "0"), ("_NUXIE_POOL_NESTED", "1"), ("BUILDKITE", "true")))
            or os.environ.get("BUILDKITE_JOB_ID")
            or os.environ.get("NUXIE_CI_RUNNER_POLICY_VERSION") == "2"):
        return None
    router = Path.home() / ".local/share/nuxie-homelab/rust/route.py"
    if not router.is_file() or not (Path.home() / ".config/nuxie/homelab-cluster.json").is_file():
        return None
    spec = importlib.util.spec_from_file_location("nuxie_installed_pool_route", router)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    compatible = getattr(module, "runtime_run_compatible", None)
    return module if compatible and compatible(startup) else None


def _expected_platform_for_host(host):
    if host.endswith("-apple-darwin"):
        return "macos"
    if "-unknown-linux-" in host:
        return "linux"
    if "-pc-windows-" in host:
        return "windows"
    raise ValueError(f"unsupported attested rustc host triple: {host}")


def _local_platform():
    if sys.platform == "darwin":
        return "macos"
    if sys.platform.startswith("linux"):
        return "linux"
    if sys.platform == "win32":
        return "windows"
    return sys.platform


def _parse_android_provenance(provenance_env=None):
    """Validate Android provenance environment variables and extract the attested host OS."""
    env = provenance_env or {}
    present = [key for key in PROVENANCE_KEYS if key in env]
    if not present:
        return None
    root_package = env.get("NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE")
    if root_package and root_package != "nux-capi":
        raise ValueError(f"unsupported Android distribution root package: {root_package!r}")
    missing = [key for key in PROVENANCE_KEYS if not env.get(key)]
    if missing:
        raise ValueError(
            f"partial Android provenance environment cannot be verified; missing: {', '.join(missing)}"
        )
    rustc_version = env["NUX_RUNTIME_RUSTC_VERSION"]
    match = re.search(r"\bhost:\s*(\S+)", rustc_version)
    if match is None:
        raise ValueError(
            f"NUX_RUNTIME_RUSTC_VERSION must include an attested host triple ('host: <triple>'): {rustc_version!r}"
        )
    host = match.group(1)
    return {
        "host": host,
        "platform": _expected_platform_for_host(host),
        "env": env,
    }


def _ndk_path_is_pool_compatible(flags=None, env=None):
    """Pool routers derive the NDK version from the ANDROID_NDK_HOME path basename."""
    for flag in flags or ():
        if flag.startswith("--repo_env=ANDROID_NDK_HOME="):
            ndk_value = flag.split("=", 2)[2]
            return Path(ndk_value).name == ANDROID_NDK_VERSION
    if env is not None:
        ndk_value = env.get("ANDROID_NDK_HOME") or env.get("ANDROID_NDK_ROOT")
        if ndk_value:
            return Path(ndk_value).resolve().name == ANDROID_NDK_VERSION
    return True


def verify_pooled_host_platform(selected, homelab_root, provenance_env=None):
    """Fail-closed check that a pooled build executed on the OS attested in NUX_RUNTIME_RUSTC_VERSION."""
    env = provenance_env or {}
    if not any(key in env for key in PROVENANCE_KEYS):
        return
    rustc_version = env.get("NUX_RUNTIME_RUSTC_VERSION", "")
    match = re.search(r"\bhost:\s*(\S+)", rustc_version)
    if match is None:
        raise ValueError(
            f"NUX_RUNTIME_RUSTC_VERSION must include an attested host triple ('host: <triple>'): {rustc_version!r}"
        )
    host = match.group(1)
    expected_platform = _expected_platform_for_host(host)
    resolved = Path(selected).resolve()
    homelab_resolved = Path(homelab_root).resolve() if homelab_root is not None else None
    if homelab_resolved is not None and resolved.is_relative_to(homelab_resolved):
        relative = resolved.relative_to(homelab_resolved)
        if len(relative.parts) < 2:
            raise ValueError(f"pooled artifact path missing homelab run directory: {selected}")
        report_path = homelab_resolved / relative.parts[0] / "evidence/report.json"
        if not report_path.is_file() or report_path.is_symlink():
            raise ValueError(
                f"pooled build missing evidence report required to verify attested rustc host {host!r}: {report_path}"
            )
        try:
            report = json.loads(report_path.read_text(encoding="utf-8"))
        except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
            raise ValueError(f"pooled build evidence report is malformed: {report_path}") from error
        invocation = report.get("invocation") if isinstance(report, dict) else None
        actual_platform = invocation.get("platform") if isinstance(invocation, dict) else None
        if not isinstance(actual_platform, str) or not actual_platform:
            raise ValueError(f"pooled build evidence report missing invocation.platform: {report_path}")
    else:
        actual_platform = _local_platform()
    if actual_platform != expected_platform:
        raise ValueError(
            f"pooled build executed on {actual_platform!r} but NUX_RUNTIME_RUSTC_VERSION attests "
            f"host {host!r} (expected platform {expected_platform!r})"
        )


def verify_android_artifact(path, target, provenance_env=None):
    """Fail-closed verification for returned Android shared libraries and embedded provenance."""
    if target not in ANDROID_TARGETS:
        raise ValueError(f"unsupported Android target: {target}")
    path = Path(path)
    if not path.is_file() or path.is_symlink():
        raise ValueError(f"returned Android artifact must be an ordinary file: {path}")
    data = path.read_bytes()
    if len(data) < 64 or data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1 or data[6] != 1:
        raise ValueError(f"returned Android artifact is not a little-endian ELF64 object: {path}")
    elf_type, machine = struct.unpack_from("<HH", data, 16)
    if elf_type != 3 or machine != ANDROID_TARGETS[target]:
        raise ValueError(
            f"returned Android artifact has wrong ELF type/arch for {target}: type={elf_type}, machine={machine}"
        )
    phoff = struct.unpack_from("<Q", data, 32)[0]
    phentsize, phnum = struct.unpack_from("<HH", data, 54)
    if phentsize < 56 or phnum == 0 or phoff < 64 or phoff + phentsize * phnum > len(data):
        raise ValueError(f"returned Android artifact has malformed ELF program headers: {path}")
    load_count = 0
    total_filesz = 0
    for index in range(phnum):
        entry = phoff + index * phentsize
        if struct.unpack_from("<I", data, entry)[0] != 1:
            continue
        load_count += 1
        offset, vaddr, _paddr, filesz, memsz, align = struct.unpack_from("<QQQQQQ", data, entry + 8)
        if align < ANDROID_LOAD_ALIGNMENT or (align & (align - 1)) != 0:
            raise ValueError(f"returned Android artifact LOAD alignment {align:#x} below 16 KiB")
        if offset % ANDROID_LOAD_ALIGNMENT != vaddr % ANDROID_LOAD_ALIGNMENT:
            raise ValueError("returned Android artifact LOAD offset/vaddr not 16 KiB congruent")
        if filesz > memsz:
            raise ValueError(
                f"returned Android artifact LOAD p_filesz ({filesz}) exceeds p_memsz ({memsz})"
            )
        if offset + filesz > len(data):
            raise ValueError(
                f"returned Android artifact LOAD segment extends past EOF ({offset + filesz} > {len(data)})"
            )
        total_filesz += filesz
    if load_count == 0:
        raise ValueError(f"returned Android artifact has no ELF LOAD segments: {path}")
    if total_filesz == 0:
        raise ValueError(f"returned Android artifact has empty ELF LOAD segments: {path}")
    attested = _parse_android_provenance(provenance_env)
    if attested is not None:
        env = attested["env"]
        matches = PROVENANCE_RECORD.findall(data)
        if len(matches) != 1:
            raise ValueError(
                f"returned Android artifact must embed one schema-6 provenance record; found {len(matches)}"
            )
        try:
            actual = json.loads(matches[0].decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as error:
            raise ValueError("returned Android artifact contains malformed provenance") from error
        expected = {
            "schemaVersion": 6,
            "rootPackage": "nux-capi",
            "buildSourceRevision": env["NUX_RUNTIME_SOURCE_REVISION"],
            "target": target,
            "profile": env["NUX_RUNTIME_BUILD_PROFILE"],
            "rustc": env["NUX_RUNTIME_RUSTC_VERSION"].replace('"', ""),
            "buildInputsHash": env["NUX_RUNTIME_BUILD_INPUTS_HASH"],
            "contractFingerprint": env["NUX_RUNTIME_CONTRACT_FINGERPRINT"],
        }
        mismatches = [key for key, value in expected.items() if actual.get(key) != value]
        if mismatches:
            raise ValueError(f"returned Android artifact provenance mismatch: {', '.join(sorted(mismatches))}")


def canonical(document):
    return (json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n").encode()


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def retain_packaging_tool(source, destination):
    """A distribution owns tools it uses after its pool builds return."""
    source, destination = Path(source), Path(destination)
    if not source.is_file() or not os.access(source, os.X_OK):
        raise ValueError(f"selected packaging tool is not executable: {source}")
    expected = digest(source)
    destination.parent.mkdir(parents=True, exist_ok=True)
    pending = None
    try:
        with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as stream:
            pending = Path(stream.name)
            with source.open("rb") as tool:
                shutil.copyfileobj(tool, stream)
            stream.flush()
            os.fsync(stream.fileno())
        pending.chmod(0o755)
        if digest(pending) != expected:
            raise ValueError("selected packaging tool changed while being retained")
        pending.replace(destination)
        return destination
    finally:
        if pending is not None:
            pending.unlink(missing_ok=True)


def tree_digest(root):
    root = Path(root)
    records = [{"path": path.relative_to(root).as_posix(), "sha256": digest(path)}
               for path in sorted(root.rglob("*")) if path.is_file()
               and path.name not in (".cargo-ok",) and "__pycache__" not in path.parts]
    if not records:
        raise ValueError(f"empty toolchain/source directory: {root}")
    return hashlib.sha256(canonical(records)).hexdigest()


def _parse_bazel_info(output, expected_keys):
    values = {}
    for line in output.splitlines():
        key, separator, value = line.partition(": ")
        if separator and key in expected_keys:
            values[key] = value.strip()
    missing = [key for key in expected_keys if key not in values]
    if missing:
        raise ValueError(f"Bazel info output missing required keys: {', '.join(missing)}")
    return values


class BazelRuntime:
    def __init__(self, repo_root):
        self.root = Path(repo_root).resolve()
        self.pool_invocation = str(uuid.uuid4())
        self._host_tools_repositories = {}
        self._toolchain_cache = {}
        if os.environ.get("NUXIE_CI_RUNNER_POLICY_VERSION") == "2" and os.environ.get("NUXIE_BAZEL_OUTPUT_BASE"):
            raise ValueError("Output isolation is constrained by installed runner policy")
        configured = os.environ.get("NUXIE_BAZEL_BIN")
        candidates = [configured] if configured else [
            str(self.root / "target/bazel-tools/node_modules/.bin/bazelisk"),
            str(self.root / "node_modules/.bin/bazelisk"),
            str(self.root.parent.parent / "node_modules/.bin/bazelisk"),
            shutil.which("bazelisk"), shutil.which("bazel"),
        ]
        self.executable = next((Path(item).resolve() for item in candidates
                                if item and Path(item).is_file()), None)
        if self.executable is None:
            raise ValueError("Bazelisk is required; it reads the pinned .bazelversion")
        nested_startup, nested_command = _load_nested_modal_flags()
        self.startup = ["--nosystem_rc", "--nohome_rc", *startup_options(self.root)]
        output_root = os.environ.get("NUXIE_BAZEL_OUTPUT_USER_ROOT")
        if output_root:
            if not Path(output_root).is_absolute():
                raise ValueError("NUXIE_BAZEL_OUTPUT_USER_ROOT must be absolute")
            self.startup.append(f"--output_user_root={output_root}")
        output_base = os.environ.get("NUXIE_BAZEL_OUTPUT_BASE")
        if output_base:
            if not Path(output_base).is_absolute():
                raise ValueError("NUXIE_BAZEL_OUTPUT_BASE must be absolute")
            self.startup.append(f"--output_base={output_base}")
        if os.environ.get("NUXIE_BAZEL_BATCH", os.environ.get("CI", "0")) == "1":
            self.startup.append("--batch")
        self.startup.extend(nested_startup)
        self.nested_command_flags = list(nested_command)
        info_keys = ("release", "execution_root", "output_base", "install_base")
        info = _parse_bazel_info(self.run("info", *info_keys), info_keys)
        if info["release"] != f"release {BAZEL_VERSION}":
            raise ValueError(f"runtime distributions require Bazel {BAZEL_VERSION}")
        self.execroot = Path(info["execution_root"])
        self.external_root = Path(info["output_base"]) / "external"
        self.installbase = Path(info["install_base"])

    def pool_build_enabled(self, target, *, flags=None, provenance_env=None):
        if target not in ANDROID_TARGETS:
            return False
        env = os.environ if provenance_env is None else provenance_env
        attested = _parse_android_provenance(env)
        if not _ndk_path_is_pool_compatible(flags=flags, env=env):
            return False
        startup = getattr(self, "startup", None)
        if startup is None:
            return False
        router = pool_router(startup)
        if router is None:
            return False
        required_version = 2 if attested is not None else 1
        return getattr(router, "runtime_android_build_supported", 0) >= required_version

    def run(self, command, *arguments, routed=False):
        nested_flags = (
            list(getattr(self, "nested_command_flags", ()))
            if command in ("aquery", "cquery", "build")
            else []
        )
        command_arguments = (*nested_flags, *arguments)
        if os.environ.get("NUXIE_CI_RUNNER_POLICY_VERSION") == "2":
            invocation = ["/bin/bash", str(self.root / "tools/bazel/bazel.sh"), command, *command_arguments]
            environment = dict(os.environ, NUXIE_BAZEL_BIN=str(self.executable))
        elif routed:
            router = Path.home() / ".local/share/nuxie-homelab/rust/route.py"
            invocation = [sys.executable, "-I", str(router), str(self.executable), *self.startup, command, *command_arguments]
            environment = dict(os.environ)
        else:
            invocation = [str(self.executable), *self.startup, command, *command_arguments]
            environment = dict(os.environ)
        if not hasattr(self, "pool_invocation"):
            self.pool_invocation = str(uuid.uuid4())
        environment["NUXIE_HOMELAB_RUNTIME_INVOCATION"] = self.pool_invocation
        result = subprocess.run(invocation, env=environment, cwd=self.root,
                                capture_output=True, text=True, check=False)
        if result.returncode:
            raise ValueError(f"Bazel {command} failed:\n{result.stderr}")
        if command == "build":
            sys.stderr.write(result.stderr)
        return result.stdout

    @staticmethod
    def provenance_options():
        flags = []
        for key in PROVENANCE_KEYS:
            if key not in os.environ:
                continue
            value = os.environ[key]
            if (any(character in value for character in ("\0", "\n", "\r"))
                    or value.endswith("\\") or "${pwd}" in value):
                raise ValueError(f"{key} must be one env-file line without a trailing backslash or reserved ${{pwd}} marker")
            flags.append(f"--define={key}={value}")
        return flags

    @staticmethod
    def options(target, *, ios="15.0", macos="12.0"):
        flags = ["--config=release",
                 "--//bazel/immediate-abort-sysroot:enabled=true",
                 "--@rules_rust//rust/settings:lto=fat",
                 "--@rules_rust//rust/settings:codegen_units=1",
                 "--@rules_rust//rust/settings:extra_exec_rustc_flag=-Cstrip=none",
                 "--@rules_rust//rust/settings:extra_rustc_flag=-Copt-level=z",
                 "--@rules_rust//rust/settings:extra_rustc_flag=-Zunstable-options",
                 "--@rules_rust//rust/settings:extra_rustc_flag=-Cpanic=immediate-abort",
                 "--@rules_rust//rust/settings:extra_rustc_flag=-Cdebuginfo=0"]
        jobs = os.environ.get("NUXIE_BAZEL_JOBS")
        if jobs and os.environ.get("NUXIE_CI_RUNNER_POLICY_VERSION") != "2":
            if not jobs.isdecimal() or int(jobs) < 1:
                raise ValueError("NUXIE_BAZEL_JOBS must be a positive integer")
            flags.append(f"--jobs={jobs}")
        if "apple" in target:
            flags.extend([
                "--@rules_rust//rust/settings:extra_rustc_flag=-Cstrip=none",
            ])
        elif target.endswith("linux-android"):
            flags.extend([
                "--@rules_rust//rust/settings:extra_rustc_flag=-Cforce-unwind-tables=no",
            ])
        return flags + BazelRuntime.platform_options(target, ios=ios, macos=macos)

    @staticmethod
    def platform_options(target, *, ios="15.0", macos="12.0"):
        flags = [f"--platforms=//bazel/platforms:{target}"]
        if target.endswith("linux-android"):
            if target not in ANDROID_TARGETS:
                raise ValueError(f"unsupported Android target: {target}")
            flags.extend(["--extra_toolchains=@androidndk//:all",
                          "--@rules_rust//rust/settings:extra_rustc_flag=-Clink-arg=-Wl,-z,max-page-size=16384",
                          "--@rules_rust//rust/settings:extra_rustc_flag=-Clink-arg=-Wl,--pack-dyn-relocs=android"])
            ndk = os.environ.get("ANDROID_NDK_HOME") or os.environ.get("ANDROID_NDK_ROOT")
            if not ndk and os.environ.get("ANDROID_HOME"):
                ndk = str(Path(os.environ["ANDROID_HOME"]) / "ndk" / ANDROID_NDK_VERSION)
            if not ndk:
                raise ValueError(f"Android requires NDK {ANDROID_NDK_VERSION} via ANDROID_NDK_HOME")
            ndk = Path(ndk).resolve()
            properties = ndk / "source.properties"
            if not properties.is_file():
                raise ValueError(
                    f"Android requires NDK {ANDROID_NDK_VERSION} with source.properties: {properties}"
                )
            revision = re.search(r"^Pkg\.Revision\s*=\s*(\S+)\s*$", properties.read_text(), re.MULTILINE)
            if revision is None or revision.group(1) != ANDROID_NDK_VERSION:
                raise ValueError(f"Android NDK must be {ANDROID_NDK_VERSION}")
            flags.append(f"--repo_env=ANDROID_NDK_HOME={ndk}")
            prebuilts = list((ndk / "toolchains/llvm/prebuilt").glob("*"))
            if len(prebuilts) != 1:
                raise ValueError("Android NDK must expose exactly one host prebuilt")
            sysroot = prebuilts[0] / "sysroot"
            bindgen = f"--target={target}{ANDROID_API_LEVEL} --sysroot={sysroot} -I{sysroot}/usr/include/{target}"
        else:
            flags.extend([f"--ios_minimum_os={ios}", f"--macos_minimum_os={macos}"])
            xcode = subprocess.check_output(["xcodebuild", "-version"], text=True)
            xcode_version = re.search(r"^Xcode (\S+)$", xcode, re.MULTILINE)
            if xcode_version is None:
                raise ValueError("cannot determine the selected Xcode version")
            flags.append(f"--xcode_version={xcode_version.group(1)}")
            developer = os.environ.get("DEVELOPER_DIR")
            if developer:
                flags.append(f"--repo_env=DEVELOPER_DIR={Path(developer).resolve()}")
            sdk = "macosx" if target.endswith("darwin") else "iphoneos" if target == "aarch64-apple-ios" else "iphonesimulator"
            sdk_root = subprocess.check_output(["xcrun", "--sdk", sdk, "--show-sdk-path"], text=True).strip()
            arch = "arm64" if target.startswith("aarch64") else "x86_64"
            triple = f"{arch}-apple-macos{macos}" if sdk == "macosx" else f"{arch}-apple-ios{ios}" + ("-simulator" if sdk == "iphonesimulator" else "")
            bindgen = f"--target={triple} --sysroot={sdk_root}"
        flags.append(f"--action_env=BINDGEN_EXTRA_CLANG_ARGS={bindgen}")
        return flags

    def toolchain(self, label, target, **versions):
        cache = getattr(self, "_toolchain_cache", None)
        if cache is None:
            cache = {}
            self._toolchain_cache = cache
        cache_key = (label, target, tuple(sorted(versions.items())))
        cached = cache.get(cache_key)
        if cached is not None:
            return cached
        graph = json.loads(self.run("aquery", f'mnemonic("Rustc", {label})',
                                   *self.options(target, **versions), "--output=jsonproto"))
        actions = graph.get("actions", [])
        if len(actions) != 1:
            raise ValueError(f"shipping target must have one Rustc action: {label}")
        action = actions[0]
        arguments = action["arguments"]
        rustc_argument = arguments[arguments.index("--") + 1]
        stdlib_targets = getattr(self, "_immediate_abort_stdlib_targets", None)
        if stdlib_targets is None:
            stdlib_targets = {}
            self._immediate_abort_stdlib_targets = stdlib_targets
        stock_match = _STOCK_RUSTC_PATTERN.search(rustc_argument)
        immediate_match = _IMMEDIATE_ABORT_RUSTC_PATTERN.search(rustc_argument)
        if stock_match is not None:
            repository = self.external_root / stock_match.group(1)
            stdlib_targets.pop(target, None)
        elif immediate_match is not None:
            host_key = immediate_match.group(2)
            toolchain_target = immediate_match.group(3)
            if toolchain_target != target:
                raise ValueError(
                    f"selected immediate-abort toolchain target {toolchain_target!r} does not match {target!r}"
                )
            host_tools_repo = _IMMEDIATE_ABORT_HOST_TOOL_REPOS[host_key]
            host_cache = getattr(self, "_host_tools_repositories", None)
            if host_cache is None:
                host_cache = {}
                self._host_tools_repositories = host_cache
            repository = host_cache.get(host_tools_repo)
            if repository is None:
                rustc_files = [
                    line.strip()
                    for line in self.run("cquery", f"@{host_tools_repo}//:rustc", "--output=files").splitlines()
                    if line.strip()
                ]
                if len(rustc_files) != 1:
                    raise ValueError(f"cannot resolve host rustc repository for {host_tools_repo}: {rustc_files}")
                host_match = _EXTERNAL_RUSTC_FILE_PATTERN.match(rustc_files[0])
                if host_match is None:
                    raise ValueError(f"unexpected host rustc path for {host_tools_repo}: {rustc_files[0]}")
                repository = self.external_root / host_match.group(1)
                host_cache[host_tools_repo] = repository
            stdlib_targets[target] = f"@nux_immediate_abort_{host_key}//:rust_std-{target}"
        else:
            raise ValueError(f"cannot resolve selected Rust toolchain: {rustc_argument}")
        rustc = repository / "bin/rustc"
        version = subprocess.check_output([rustc, "-vV"], text=True).strip().replace("\n", " ")
        if not version.startswith(f"rustc {RUST_VERSION} "):
            raise ValueError(f"selected Rust compiler must be {RUST_VERSION}: {version}")
        result = (repository, rustc, version)
        cache[cache_key] = result
        return result

    def rust_stdlib_digest(self, repository, target, **versions):
        stdlib_target = getattr(self, "_immediate_abort_stdlib_targets", {}).get(target)
        if stdlib_target is None:
            return tree_digest(repository / "lib/rustlib" / target / "lib")
        flags = self.options(target, **versions)
        self.run("build", stdlib_target, *flags)
        files = [
            line.strip()
            for line in self.run("cquery", stdlib_target, *flags, "--output=files").splitlines()
            if line.strip()
        ]
        resolved = [
            (Path(item) if Path(item).is_absolute() else self.execroot / item)
            for item in files
        ]
        if not resolved or not all(path.is_file() and path.suffix == ".rlib" for path in resolved):
            raise ValueError(f"immediate-abort stdlib target produced unexpected files for {target}: {files}")
        records = sorted(
            ({"path": path.name, "sha256": digest(path)} for path in resolved),
            key=lambda item: item["path"],
        )
        return hashlib.sha256(canonical(records)).hexdigest()

    def closure(self, label, target, **versions):
        encoded = self.run("cquery", f"deps({label})", *self.options(target, **versions),
                           "--@rules_rust//rust/settings:collect_cfgs",
                           "--output=starlark", "--starlark:file=tools/bazel_runtime_query.bzl")
        crates = [json.loads(line) for line in encoded.splitlines() if line.strip()]
        if not any(crate["label"].endswith(label) for crate in crates):
            raise ValueError(f"configured closure omits shipping root: {label}")
        return crates

    def evidence(self, label, targets, packaging_inputs, **versions):
        files = set(packaging_inputs)
        files.update(path.relative_to(self.root).as_posix() for path in self.root.rglob("BUILD.bazel")
                     if not any(part in ("target", ".git") or part.startswith("bazel-") for part in path.relative_to(self.root).parts))
        files.update(path.relative_to(self.root).as_posix() for path in self.root.rglob("*.bzl")
                     if not any(part in ("target", ".git") or part.startswith("bazel-") for part in path.relative_to(self.root).parts))
        files.update(["Cargo.toml", "Cargo.lock", ".bazelrc", ".bazelversion", "MODULE.bazel", "MODULE.bazel.lock",
                      "bazel/cargo/Cargo.toml", "bazel/cargo/Cargo.lock", "bazel/cargo/Cargo.Bazel.lock",
                      "bazel/immediate-abort-sysroot/build_stdlib.py",
                      "tools/bazel_runtime_build.py", "tools/bazel_runtime_query.bzl"])
        packages = {}
        libraries = {}
        file_digests = {}
        tree_digests = {}

        def cached_digest(path):
            key = Path(path)
            value = file_digests.get(key)
            if value is None:
                value = digest(key)
                file_digests[key] = value
            return value

        def cached_tree_digest(path):
            key = Path(path)
            value = tree_digests.get(key)
            if value is None:
                value = tree_digest(key)
                tree_digests[key] = value
            return value

        compiler = None
        rustc_version = None
        tools = {"bazel-launcher": cached_digest(self.executable),
                 "bazel-server": cached_digest(self.installbase / "A-server.jar")}
        workspace = tomllib.loads((self.root / "Cargo.toml").read_text())
        locked = {(item["name"], item["version"]): item for item in
                  tomllib.loads((self.root / "Cargo.lock").read_text()).get("package", [])}
        for target in targets:
            repository, compiler, rustc_version = self.toolchain(label, target, **versions)
            libraries[target] = self.rust_stdlib_digest(repository, target, **versions)
            tools[f"rustc:{target}"] = cached_digest(compiler)
            if getattr(self, "_immediate_abort_stdlib_targets", {}).get(target) is not None:
                tools[f"cargo:{target}"] = cached_digest(repository / "bin/cargo")
            tools[f"rustc-libraries:{target}"] = cached_tree_digest(repository / "lib")
            for crate in self.closure(label, target, **versions):
                if crate["root"].startswith("external/") and "runtime_crates__" not in crate["root"].split("/")[1]:
                    continue
                for relative in crate["files"]:
                    if not relative.startswith("external/"):
                        files.add(relative)
                source_path = (self.external_root / crate["root"].removeprefix("external/")
                               if crate["root"].startswith("external/")
                               else self.root / crate["root"])
                directory = source_path.parent
                while not (directory / "Cargo.toml").is_file():
                    if directory == directory.parent:
                        raise ValueError(f"crate has no Cargo manifest: {crate['label']}")
                    directory = directory.parent
                manifest = tomllib.loads((directory / "Cargo.toml").read_text())
                package = manifest["package"]
                name = package["name"]
                version = package.get("version", workspace.get("workspace", {}).get("package", {}).get("version"))
                if isinstance(version, dict):
                    version = workspace["workspace"]["package"]["version"]
                external = crate["root"].startswith("external/")
                if not external:
                    files.add(directory.relative_to(self.root).as_posix() + "/Cargo.toml")
                entry = locked.get((name, version)) if external else None
                source = entry.get("source") if entry else None
                if external and source is None:
                    raise ValueError(f"external crate is absent from Cargo.lock: {name} {version}")
                key = (name, version, source or "")
                if key not in packages:
                    packages[key] = {
                        "checksum": entry.get("checksum") if entry else None,
                        "lockEntryHash": hashlib.sha256(canonical(entry)).hexdigest() if entry else None,
                        "manifestPath": None if external else directory.relative_to(self.root).as_posix() + "/Cargo.toml",
                        "name": name, "resolvedSourceHash": tree_digest(directory) if external else None,
                        "source": source, "targets": {}, "version": version,
                    }
                record = packages[key]
                features = [cfg.removeprefix('feature="').removesuffix('"') for cfg in crate["cfgs"] if cfg.startswith('feature="')]
                record["targets"][target] = sorted(set(record["targets"].get(target, [])) | set(features))
        records = []
        for relative in sorted(files):
            path = self.root / relative
            if not path.is_file():
                raise ValueError(f"Bazel distribution input is missing: {relative}")
            records.append({"kind": "bazel-input", "path": relative, "sha256": digest(path)})
        return {"files": records, "packages": [packages[key] for key in sorted(packages)],
                "rustLibraries": libraries, "toolBinaries": tools,
                "rustc": rustc_version, "compiler": str(compiler),
                "bazel": f"bazel {BAZEL_VERSION}", "label": label,
                "platforms": {target: f"//bazel/platforms:{target}" for target in sorted(targets)}}

    def build(self, label, target, output, **versions):
        flags = self.options(target, **versions)
        flags.extend(self.provenance_options())
        attested = _parse_android_provenance(os.environ) if target.endswith("linux-android") else None
        routed = self.pool_build_enabled(target, flags=flags, provenance_env=os.environ)
        if attested is not None and not routed and _local_platform() != attested["platform"]:
            raise ValueError(
                f"Android provenance attests host {attested['host']!r} "
                f"(platform {attested['platform']!r}), which does not match local host "
                f"{_local_platform()!r}, and pool routing cannot guarantee OS-matched placement"
            )
        if routed:
            self.run("build", label, *flags, routed=True)
            files = self.run("cquery", label, *flags, "--output=files", routed=True).strip().splitlines()
        else:
            self.run("build", label, *flags)
            files = self.run("cquery", label, *flags, "--output=files").strip().splitlines()
        extension = ".so" if target.endswith("linux-android") else ".a"
        matches = [
            (Path(item) if Path(item).is_absolute() else self.execroot / item)
            for item in files if item.endswith(extension)
        ]
        if len(matches) != 1:
            raise ValueError(f"shipping target must produce exactly one {extension}: {files}")
        selected = matches[0]
        if routed:
            resolved = selected.resolve()
            allowed_roots = [self.execroot.resolve()]
            root = getattr(self, "root", None)
            homelab_root = (Path(root) / ".nuxie/homelab").resolve() if root is not None else None
            if homelab_root is not None:
                allowed_roots.append(homelab_root)
            if not any(resolved.is_relative_to(allowed) for allowed in allowed_roots):
                raise ValueError(f"pooled artifact path escapes owned workspace outputs: {selected}")
            verify_pooled_host_platform(resolved, homelab_root, os.environ)
        if target.endswith("linux-android") and (
            routed or any(key in os.environ for key in PROVENANCE_KEYS)
        ):
            verify_android_artifact(selected, target, os.environ)
        destination = Path(output)
        destination.parent.mkdir(parents=True, exist_ok=True)
        pending = None
        try:
            with tempfile.NamedTemporaryFile(dir=destination.parent, prefix="." + destination.name + "-", delete=False) as stream:
                pending = Path(stream.name)
                with selected.open("rb") as source:
                    shutil.copyfileobj(source, stream)
                stream.flush()
                os.fsync(stream.fileno())
            os.chmod(pending, 0o644)
            pending.replace(destination)
        finally:
            if pending is not None:
                pending.unlink(missing_ok=True)


def _lstat_if_exists(path):
    try:
        return os.lstat(path)
    except FileNotFoundError:
        return None


def _dir_identity(path):
    try:
        st = os.stat(path)
    except OSError:
        return None
    if not stat.S_ISDIR(st.st_mode):
        return None
    return (st.st_dev, st.st_ino)


def _dir_identities(path):
    resolved = Path(path).resolve()
    identities = set()
    for candidate in (resolved, *resolved.parents):
        identity = _dir_identity(candidate)
        if identity is not None:
            identities.add(identity)
    return identities


def _parts_is_prefix(prefix_parts, full_parts):
    return len(prefix_parts) <= len(full_parts) and full_parts[: len(prefix_parts)] == prefix_parts


def overlaps_homelab_receipts(candidate_root, *, repo_root, receipt_dir=None):
    """Return True if candidate_root overlaps repo_root/.nuxie or homelab receipts (including case aliases)."""
    repo_root = Path(repo_root)
    candidate_resolved = Path(candidate_root).resolve()
    nuxie_dir = repo_root / ".nuxie"
    homelab_dir = nuxie_dir / "homelab"
    protected_dirs = [nuxie_dir, homelab_dir]
    if receipt_dir is not None:
        protected_dirs.append(Path(receipt_dir))

    # Lexical check covers paths that do not exist yet (case-folded on macOS for APFS/HFS+ aliases).
    case_insensitive_host = sys.platform == "darwin"
    for protected in protected_dirs:
        protected_resolved = protected.resolve()
        if (
            protected_resolved.is_relative_to(candidate_resolved)
            or candidate_resolved.is_relative_to(protected_resolved)
        ):
            return True
        if case_insensitive_host:
            cand_parts = tuple(part.lower() for part in candidate_resolved.parts)
            prot_parts = tuple(part.lower() for part in protected_resolved.parts)
            if _parts_is_prefix(prot_parts, cand_parts) or _parts_is_prefix(cand_parts, prot_parts):
                return True

    # Filesystem identity check (st_dev, st_ino) catches case-insensitive mounts, APFS aliases, and symlinks/mounts.
    candidate_id = _dir_identity(candidate_resolved)
    candidate_ancestors = _dir_identities(candidate_resolved)
    protected_ancestors = _dir_identities(repo_root)
    protected_ids = set()
    for protected in protected_dirs:
        protected_ancestors.update(_dir_identities(protected))
        protected_id = _dir_identity(protected)
        if protected_id is not None:
            protected_ids.add(protected_id)

    if candidate_id is not None and candidate_id in protected_ancestors:
        return True
    if any(protected_id in candidate_ancestors for protected_id in protected_ids):
        return True
    return False


def _stage_file_copy(source, directory, prefix, *, expected_sha256=None, mode=0o644):
    source, directory = Path(source), Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    pending = None
    try:
        with tempfile.NamedTemporaryFile(dir=directory, prefix=prefix, delete=False) as stream:
            pending = Path(stream.name)
            with source.open("rb") as reader:
                shutil.copyfileobj(reader, stream)
            stream.flush()
            os.fsync(stream.fileno())
        os.chmod(pending, mode)
        if expected_sha256 is not None and digest(pending) != expected_sha256:
            raise ValueError(f"artifact changed while being staged: {source.name}")
        staged = pending
        pending = None
        return staged
    finally:
        if pending is not None:
            pending.unlink(missing_ok=True)


def _materialize_prebuilt_from_zip(archive_path, prebuilt_root):
    """Extract the exact 5 verified Android prebuilt files as ordinary 0o644 files."""
    archive_path, prebuilt_root = Path(archive_path), Path(prebuilt_root)
    with zipfile.ZipFile(archive_path, "r") as archive:
        names = [info.filename for info in archive.infolist()]
        if sorted(names) != sorted(ANDROID_PREBUILT_FILES):
            raise ValueError(
                f"verified Android archive entries differ from expected 5 prebuilt files: {names}"
            )
        for info in archive.infolist():
            if info.is_dir():
                raise ValueError(f"unexpected directory entry in Android archive: {info.filename}")
            destination = prebuilt_root / info.filename
            destination.parent.mkdir(parents=True, exist_ok=True)
            data = archive.read(info)
            with destination.open("wb") as stream:
                stream.write(data)
                stream.flush()
                os.fsync(stream.fileno())
            os.chmod(destination, 0o644)


@contextlib.contextmanager
def _defer_termination_signals():
    """Defer SIGTERM/SIGINT across live-asset backup, promotion, rollback, and cleanup."""
    if threading.current_thread() is not threading.main_thread():
        yield
        return
    pending = []
    previous = {}

    def _record(signum, _frame):
        pending.append(signum)

    for sig in (signal.SIGTERM, signal.SIGINT):
        previous[sig] = signal.getsignal(sig)
        signal.signal(sig, _record)
    try:
        yield
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)
        deferred = list(pending)
        pending.clear()
        for sig in deferred:
            os.kill(os.getpid(), sig)


@contextlib.contextmanager
def _exclusive_publish_lock(output_root):
    """Serialize concurrent Android distribution publications targeting output_root."""
    output_root = Path(output_root)
    output_root.mkdir(parents=True, exist_ok=True)
    lock_path = output_root / ".nux-capi-android.publish.lock"
    lock_st = _lstat_if_exists(lock_path)
    if lock_st is not None and not stat.S_ISREG(lock_st.st_mode):
        raise ValueError(f"publish lock path must be an ordinary file: {lock_path}")
    flags = os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(lock_path, flags, 0o644)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        yield
    finally:
        try:
            fcntl.flock(fd, fcntl.LOCK_UN)
        finally:
            os.close(fd)


def _publish_android_distribution_transaction(
    *,
    output_root,
    products_dir,
    expected_hashes,
    report_path=None,
    report_sha256=None,
    after_publish_cleanup=None,
):
    """Stage all 4 assets + build/{prebuilt,BUILD_INPUTS.json[,cross-host-report.json]} and promote atomically."""
    if (report_path is None) != (report_sha256 is None):
        raise ValueError("report_path and report_sha256 must either both be provided or both be None")
    output_root = Path(output_root)
    with _exclusive_publish_lock(output_root):
        for name in ANDROID_DISTRIBUTION_FILES:
            dest = output_root / name
            dest_st = _lstat_if_exists(dest)
            if dest_st is not None and not stat.S_ISREG(dest_st.st_mode):
                raise ValueError(f"refusing to overwrite non-regular destination path: {dest}")
        build_dest = output_root / "build"
        build_st = _lstat_if_exists(build_dest)
        if build_st is not None and not stat.S_ISDIR(build_st.st_mode):
            raise ValueError(f"refusing to overwrite non-directory build path: {build_dest}")

        staged_files = {}
        backup_files = {}
        retained_backups = set()
        staged_build = None
        build_backup = None
        retained_build_backup = False
        promoted_files = []
        build_promoted = False

        def _cleanup():
            nonlocal staged_build, build_backup
            for name in list(staged_files):
                staged_files.pop(name).unlink(missing_ok=True)
            for name in list(backup_files):
                backup = backup_files.pop(name)
                if backup not in retained_backups:
                    backup.unlink(missing_ok=True)
            if staged_build is not None:
                if staged_build.exists():
                    shutil.rmtree(staged_build, ignore_errors=True)
                staged_build = None
            if build_backup is not None and not retained_build_backup:
                if build_backup.exists():
                    shutil.rmtree(build_backup, ignore_errors=True)
                build_backup = None

        try:
            for name in ANDROID_DISTRIBUTION_FILES:
                staged_files[name] = _stage_file_copy(
                    products_dir / name,
                    output_root,
                    "." + name + "-",
                    expected_sha256=expected_hashes[name],
                )
            staged_build = Path(tempfile.mkdtemp(dir=output_root, prefix=".build-staged-"))
            os.chmod(staged_build, 0o755)
            _materialize_prebuilt_from_zip(
                staged_files["NuxAndroid.zip"],
                staged_build / "prebuilt",
            )
            if report_path is not None:
                staged_report = _stage_file_copy(
                    report_path,
                    staged_build,
                    ".cross-host-report.json-",
                    expected_sha256=report_sha256,
                )
                os.replace(staged_report, staged_build / "cross-host-report.json")
            staged_inputs = _stage_file_copy(
                staged_files["NuxAndroid-BUILD_INPUTS.json"],
                staged_build,
                ".BUILD_INPUTS.json-",
                expected_sha256=expected_hashes["NuxAndroid-BUILD_INPUTS.json"],
            )
            os.replace(staged_inputs, staged_build / "BUILD_INPUTS.json")

            # Defer SIGTERM/SIGINT across live-asset backup, promotion, rollback, and cleanup
            # so any deferred termination signal is replayed only after cleanup finishes.
            with _defer_termination_signals():
                try:
                    # Copy (never move) pre-existing live release files so live paths stay intact until replaced.
                    for name in ANDROID_DISTRIBUTION_FILES:
                        dest = output_root / name
                        dest_st = _lstat_if_exists(dest)
                        if dest_st is not None:
                            if not stat.S_ISREG(dest_st.st_mode):
                                raise ValueError(f"refusing to overwrite non-regular destination path: {dest}")
                            backup_files[name] = _stage_file_copy(
                                dest,
                                output_root,
                                f".{name}.backup-",
                                mode=stat.S_IMODE(dest_st.st_mode),
                            )

                    for name in ANDROID_DISTRIBUTION_FILES:
                        staged = staged_files[name]
                        os.replace(staged, output_root / name)
                        staged_files.pop(name, None)
                        promoted_files.append(name)
                    build_st = _lstat_if_exists(build_dest)
                    if build_st is not None:
                        if not stat.S_ISDIR(build_st.st_mode):
                            raise ValueError(f"refusing to overwrite non-directory build path: {build_dest}")
                        build_backup = output_root / f".build.backup-{uuid.uuid4().hex}"
                        os.rename(build_dest, build_backup)
                    os.rename(staged_build, build_dest)
                    staged_build = None
                    build_promoted = True
                except BaseException as publish_error:
                    rollback_failures = []
                    if build_promoted and _lstat_if_exists(build_dest) is not None:
                        try:
                            shutil.rmtree(build_dest)
                        except OSError as rollback_error:
                            rollback_failures.append(f"remove {build_dest}: {rollback_error}")
                    if build_backup is not None and build_backup.exists():
                        try:
                            os.rename(build_backup, build_dest)
                            build_backup = None
                        except OSError as rollback_error:
                            retained_build_backup = True
                            rollback_failures.append(
                                f"restore {build_dest} (retained backup: {build_backup}): {rollback_error}"
                            )
                    for name in reversed(promoted_files):
                        dest = output_root / name
                        backup = backup_files.pop(name, None)
                        if backup is not None and backup.exists():
                            try:
                                os.replace(backup, dest)
                            except OSError as rollback_error:
                                retained_backups.add(backup)
                                rollback_failures.append(
                                    f"restore {dest} (retained backup: {backup}): {rollback_error}"
                                )
                        else:
                            try:
                                dest.unlink(missing_ok=True)
                            except OSError as rollback_error:
                                rollback_failures.append(f"remove {dest}: {rollback_error}")
                    if rollback_failures:
                        detail = "; ".join(rollback_failures)
                        if isinstance(publish_error, OSError):
                            raise OSError(
                                f"{publish_error}; incomplete rollback: {detail}"
                            ) from publish_error
                        raise ValueError(
                            f"{publish_error}; incomplete rollback: {detail}"
                        ) from publish_error
                    raise
                finally:
                    try:
                        _cleanup()
                    finally:
                        if after_publish_cleanup is not None:
                            after_publish_cleanup()
        finally:
            _cleanup()


def run_android_distribution(*, repo_root, output_root, source_revision, source_date_epoch, ndk_root):
    """Overflow a complete Android distribution cut to a capable pool backend and verify locally."""
    if not _GIT_SHA_HEX.match(source_revision):
        raise ValueError(f"source revision must be a 40-hex Git SHA: {source_revision!r}")
    if not isinstance(source_date_epoch, int) or isinstance(source_date_epoch, bool) or source_date_epoch < 0:
        raise ValueError(f"source date epoch must be a non-negative integer: {source_date_epoch!r}")
    repo_root = Path(repo_root).resolve()
    output_root = Path(output_root).resolve()
    ndk_root = Path(ndk_root).resolve()
    if output_root in (Path("/"), repo_root):
        raise ValueError(f"refusing unsafe Android distribution output path: {output_root}")
    if overlaps_homelab_receipts(output_root, repo_root=repo_root):
        raise ValueError(
            f"Android distribution output path {output_root} must be separate from trusted homelab receipts under {repo_root / '.nuxie/homelab'}"
        )
    if os.environ.get("NUX_SIZE_PROFILE") == "1":
        return ANDROID_DISTRIBUTION_FALLBACK_EXIT

    router = pool_router(["--nosystem_rc", "--nohome_rc"])
    if router is None or getattr(router, "runtime_android_distribution_supported", 0) < 1:
        return ANDROID_DISTRIBUTION_FALLBACK_EXIT
    signature = inspect.signature(router.android_distribution)
    accepts_local_command = (
        "local_command" in signature.parameters
        or any(param.kind == inspect.Parameter.VAR_KEYWORD for param in signature.parameters.values())
    )
    local_staging_root = None
    try:
        if accepts_local_command:
            output_root.mkdir(parents=True, exist_ok=True)
            local_staging_root = Path(tempfile.mkdtemp(prefix=".local-dist-stage-", dir=output_root))
            local_command = [
                "/usr/bin/env",
                f"ANDROID_NDK_HOME={ndk_root}",
                f"ANDROID_NDK_ROOT={ndk_root}",
                "/bin/bash",
                str(repo_root / "tools/build-nux-capi-android.sh"),
                "--expect-source-revision",
                source_revision,
                "--expect-source-date-epoch",
                str(source_date_epoch),
                str(local_staging_root),
            ]
            outcome = router.android_distribution(
                repo_root, source_revision, source_date_epoch, local_command=local_command
            )
        else:
            outcome = router.android_distribution(repo_root, source_revision, source_date_epoch)
        if outcome is None:
            return ANDROID_DISTRIBUTION_FALLBACK_EXIT

        exit_code, delivered_dir = outcome
        if delivered_dir is None:
            if exit_code != 0:
                raise ValueError(f"local-first Android distribution failed with exit code {exit_code}")
            if local_staging_root is None:
                raise ValueError("local-first Android distribution returned no delivered directory without staging")
            local_hashes = {}
            for name in ANDROID_DISTRIBUTION_FILES:
                staged_artifact = local_staging_root / name
                st = _lstat_if_exists(staged_artifact)
                if st is None or not stat.S_ISREG(st.st_mode):
                    raise ValueError(
                        f"local-first Android distribution artifact must be an ordinary file: {staged_artifact}"
                    )
                local_hashes[name] = digest(staged_artifact)
            def _cleanup_local_staging():
                nonlocal local_staging_root
                target = local_staging_root
                local_staging_root = None
                if target is not None and target.exists():
                    shutil.rmtree(target)

            _publish_android_distribution_transaction(
                output_root=output_root,
                products_dir=local_staging_root,
                expected_hashes=local_hashes,
                report_path=None,
                report_sha256=None,
                after_publish_cleanup=_cleanup_local_staging,
            )
            print(
                f"Android archive: {output_root / 'NuxAndroid.zip'}\n"
                f"Metadata: {output_root / 'NuxAndroid.json'}\n"
                f"Build inputs: {output_root / 'NuxAndroid-BUILD_INPUTS.json'}\n"
                f"Sizes: {output_root / 'NuxAndroid-SIZE_REPORT.json'}"
            )
            return 0
        if local_staging_root is not None and local_staging_root.exists():
            shutil.rmtree(local_staging_root, ignore_errors=True)
            local_staging_root = None
        if exit_code != 0:
            raise ValueError(f"pooled Android distribution failed with exit code {exit_code}")

        delivered_path = Path(delivered_dir)
        if not delivered_path.is_dir() or delivered_path.is_symlink():
            raise ValueError(f"pooled Android distribution output must be an ordinary directory: {delivered_path}")
        homelab_root = (repo_root / ".nuxie/homelab").resolve()
        delivered_resolved = delivered_path.resolve()
        if not delivered_resolved.is_relative_to(homelab_root) or delivered_resolved == homelab_root:
            raise ValueError(f"pooled Android distribution output escapes homelab directory: {delivered_path}")
        if overlaps_homelab_receipts(output_root, repo_root=repo_root, receipt_dir=delivered_resolved):
            raise ValueError(
                f"Android distribution output path {output_root} must be separate from trusted homelab receipts under {repo_root / '.nuxie/homelab'}"
            )

        evidence_dir = delivered_resolved / "evidence"
        if not evidence_dir.is_dir() or evidence_dir.is_symlink():
            raise ValueError(f"pooled Android distribution evidence directory missing: {evidence_dir}")
        report_path = evidence_dir / "report.json"
        if not report_path.is_file() or report_path.is_symlink():
            raise ValueError(f"pooled Android distribution missing evidence report: {report_path}")
        report_bytes = report_path.read_bytes()
        report_sha256 = hashlib.sha256(report_bytes).hexdigest()
        try:
            report = json.loads(report_bytes.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as error:
            raise ValueError(f"pooled Android distribution evidence report is malformed: {report_path}") from error
        if not isinstance(report, dict):
            raise ValueError(f"pooled Android distribution evidence report must be a JSON object: {report_path}")
        if report.get("schema") != "nuxie-android-distribution-result.v1":
            raise ValueError(f"unexpected Android distribution report schema: {report.get('schema')!r}")
        if report.get("exitCode") != 0:
            raise ValueError(f"pooled Android distribution report recorded non-zero exitCode: {report.get('exitCode')!r}")

        invocation = report.get("invocation")
        if not isinstance(invocation, dict):
            raise ValueError("pooled Android distribution report missing invocation metadata")
        if invocation.get("platform") != "linux":
            raise ValueError(f"pooled Android distribution must execute on 'linux', found {invocation.get('platform')!r}")
        if invocation.get("sourceRevision") != source_revision:
            raise ValueError(
                f"pooled Android distribution sourceRevision mismatch: {invocation.get('sourceRevision')!r}"
            )
        if invocation.get("sourceDateEpoch") != source_date_epoch:
            raise ValueError(
                f"pooled Android distribution sourceDateEpoch mismatch: {invocation.get('sourceDateEpoch')!r}"
            )
        if invocation.get("ndkVersion") != ANDROID_NDK_VERSION:
            raise ValueError(f"pooled Android distribution ndkVersion mismatch: {invocation.get('ndkVersion')!r}")

        outputs = report.get("outputs")
        if not isinstance(outputs, dict):
            raise ValueError("pooled Android distribution report missing outputs map")
        expected_keys = {f"products/{name}" for name in ANDROID_DISTRIBUTION_FILES}
        if set(outputs) != expected_keys:
            raise ValueError(
                "pooled Android distribution report outputs differ from expected 4 files: "
                f"missing={sorted(expected_keys - set(outputs))}, "
                f"extra={sorted(set(outputs) - expected_keys)}"
            )
        product_outputs = outputs

        products_dir = delivered_resolved / "products"
        if not products_dir.is_dir() or products_dir.is_symlink():
            raise ValueError(f"pooled Android distribution products directory missing: {products_dir}")
        actual_entries = sorted(entry.name for entry in products_dir.iterdir())
        if actual_entries != sorted(ANDROID_DISTRIBUTION_FILES):
            raise ValueError(
                f"pooled Android distribution products directory contains unexpected entries: {actual_entries}"
            )
        expected_hashes = {}
        for name in ANDROID_DISTRIBUTION_FILES:
            rel = f"products/{name}"
            expected_hash = product_outputs[rel]
            if not isinstance(expected_hash, str) or _SHA256_HEX.match(expected_hash) is None:
                raise ValueError(f"pooled Android distribution report has invalid SHA-256 for {rel}")
            artifact_path = products_dir / name
            if not artifact_path.is_file() or artifact_path.is_symlink():
                raise ValueError(f"pooled Android distribution artifact must be an ordinary file: {artifact_path}")
            actual_hash = digest(artifact_path)
            if actual_hash != expected_hash:
                raise ValueError(
                    f"pooled Android distribution SHA-256 mismatch for {rel}: expected {expected_hash}, got {actual_hash}"
                )
            expected_hashes[name] = expected_hash

        contract_script = Path(__file__).resolve().parent / "android_runtime_contract.py"
        verify_tmp = Path(tempfile.mkdtemp(prefix="nuxie-android-verify-"))
        try:
            verify_products = verify_tmp / "products"
            verify_products.mkdir()
            for name in ANDROID_DISTRIBUTION_FILES:
                staged = _stage_file_copy(
                    products_dir / name,
                    verify_products,
                    "." + name + "-",
                    expected_sha256=expected_hashes[name],
                )
                os.replace(staged, verify_products / name)

            verify_result = subprocess.run(
                [
                    sys.executable,
                    str(contract_script),
                    "verify",
                    "--repo-root",
                    str(repo_root),
                    "--artifact-root",
                    str(verify_products),
                    "--ndk-root",
                    str(ndk_root),
                    "--cross-host-report",
                    str(report_path),
                ],
                check=False,
                capture_output=True,
                text=True,
            )
            if verify_result.returncode != 0:
                detail = (verify_result.stderr or verify_result.stdout).strip()
                raise ValueError(f"caller-side Android contract verification failed:\n{detail}")

            notes_path = verify_tmp / "release-notes.md"
            notes_result = subprocess.run(
                [
                    sys.executable,
                    str(contract_script),
                    "release-notes",
                    "--artifact-root",
                    str(verify_products),
                    str(notes_path),
                ],
                check=False,
                capture_output=True,
                text=True,
            )
            if notes_result.returncode != 0:
                detail = (notes_result.stderr or notes_result.stdout).strip()
                raise ValueError(f"caller-side Android release-notes rendering failed:\n{detail}")

            def _cleanup_verify_tmp():
                nonlocal verify_tmp
                target = verify_tmp
                verify_tmp = None
                if target is not None and target.exists():
                    shutil.rmtree(target)

            _publish_android_distribution_transaction(
                output_root=output_root,
                products_dir=verify_products,
                expected_hashes=expected_hashes,
                report_path=report_path,
                report_sha256=report_sha256,
                after_publish_cleanup=_cleanup_verify_tmp,
            )
        finally:
            if verify_tmp is not None and verify_tmp.exists():
                shutil.rmtree(verify_tmp)

        print(
            f"Android archive: {output_root / 'NuxAndroid.zip'}\n"
            f"Metadata: {output_root / 'NuxAndroid.json'}\n"
            f"Build inputs: {output_root / 'NuxAndroid-BUILD_INPUTS.json'}\n"
            f"Sizes: {output_root / 'NuxAndroid-SIZE_REPORT.json'}"
        )
        return 0
    finally:
        if local_staging_root is not None and local_staging_root.exists():
            shutil.rmtree(local_staging_root)


def _parse_apple_slices(encoded_slices):
    if not encoded_slices:
        raise ValueError("apple-build requires at least one --slice target=output")
    slices = []
    seen = set()
    for item in encoded_slices:
        target, separator, output = item.partition("=")
        if not separator or not target or not output:
            raise ValueError(f"invalid --slice argument (expected target=output): {item!r}")
        if target in seen:
            raise ValueError(f"duplicate --slice target: {target}")
        seen.add(target)
        slices.append((target, Path(output)))
    return slices


def run_apple_build(
    *,
    repo_root,
    label,
    objcopy_output,
    manifest_output,
    build_profile,
    rust_toolchain,
    xcode_version,
    xcode_build,
    iphoneos_sdk,
    iphonesimulator_sdk,
    macos_sdk,
    minimum_ios_version,
    minimum_macos_version,
    tools,
    contract_fingerprint,
    source_revision,
    slices,
    runtime=None,
):
    try:
        from . import apple_runtime_input_digest
    except ImportError:
        import apple_runtime_input_digest

    parsed_slices = _parse_apple_slices(slices)
    runtime = runtime or BazelRuntime(repo_root)
    versions = {"ios": minimum_ios_version, "macos": minimum_macos_version}
    _, compiler, version = runtime.toolchain(label, "aarch64-apple-ios", **versions)
    host_match = re.search(r" host: (\S+)", version)
    if host_match is None:
        raise ValueError(f"cannot determine rustc host triple: {version}")
    host = host_match.group(1)
    objcopy = compiler.parent.parent / "lib/rustlib" / host / "bin/llvm-objcopy"
    if objcopy_output is not None:
        objcopy = retain_packaging_tool(objcopy, Path(objcopy_output).absolute())
    elif not objcopy.is_file() or not os.access(objcopy, os.X_OK):
        raise ValueError(f"missing pinned llvm-objcopy for Rust {rust_toolchain}: {objcopy}")

    packaging_tools = apple_runtime_input_digest._tool_identities(
        [f"llvm-objcopy={objcopy}", *tools]
    )
    configuration = {
        "buildEnvironment": {},
        "buildProfile": build_profile,
        "rustToolchain": rust_toolchain,
        "minimumIOSVersion": minimum_ios_version,
        "minimumMacOSVersion": minimum_macos_version,
        "packagingTools": packaging_tools,
        "sdk": {
            "iphoneOS": iphoneos_sdk,
            "iphoneSimulator": iphonesimulator_sdk,
            "macOS": macos_sdk,
        },
        "xcode": {"version": xcode_version, "build": xcode_build},
    }
    manifest = apple_runtime_input_digest.build_manifest(
        repo_root, configuration, bazel=runtime
    )
    encoded = canonical(manifest)
    manifest_path = Path(manifest_output)
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    manifest_path.write_bytes(encoded)
    build_inputs_hash = hashlib.sha256(encoded).hexdigest()

    provenance_env = {
        "NUX_RUNTIME_BUILD_INPUTS_HASH": build_inputs_hash,
        "NUX_RUNTIME_BUILD_PROFILE": build_profile,
        "NUX_RUNTIME_CONTRACT_FINGERPRINT": contract_fingerprint,
        "NUX_RUNTIME_RUSTC_VERSION": version,
        "NUX_RUNTIME_SOURCE_REVISION": source_revision,
        "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE": os.environ.get(
            "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE", "nux-apple-product-extension"
        ),
    }
    previous_env = {key: os.environ.get(key) for key in provenance_env}
    os.environ.update(provenance_env)
    try:
        for target, slice_output in parsed_slices:
            runtime.build(label, target, slice_output, **versions)
    finally:
        for key, previous in previous_env.items():
            if previous is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = previous

    return {
        "rustc": str(compiler),
        "version": version,
        "objcopy": str(objcopy),
        "buildInputsHash": build_inputs_hash,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "command",
        choices=("build", "toolchain", "android-distribution", "apple-build"),
    )
    parser.add_argument("--repo-root", default=Path(__file__).resolve().parents[1], type=Path)
    parser.add_argument("--label")
    parser.add_argument("--target")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--output-root", type=Path)
    parser.add_argument("--source-revision")
    parser.add_argument("--source-date-epoch", type=int)
    parser.add_argument("--ndk-root", type=Path)
    parser.add_argument("--minimum-ios-version", default="15.0")
    parser.add_argument("--minimum-macos-version", default="12.0")
    parser.add_argument("--objcopy-output", type=Path)
    parser.add_argument("--manifest-output", type=Path)
    parser.add_argument("--build-profile", default="release-apple")
    parser.add_argument("--rust-toolchain", default=RUST_VERSION)
    parser.add_argument("--xcode-version")
    parser.add_argument("--xcode-build")
    parser.add_argument("--iphoneos-sdk")
    parser.add_argument("--iphonesimulator-sdk")
    parser.add_argument("--macos-sdk")
    parser.add_argument("--contract-fingerprint")
    parser.add_argument("--tool", action="append", default=[])
    parser.add_argument("--slice", action="append", default=[])
    args = parser.parse_args()
    if args.command == "android-distribution":
        for flag_name, value in (
            ("--output-root", args.output_root),
            ("--source-revision", args.source_revision),
            ("--source-date-epoch", args.source_date_epoch),
            ("--ndk-root", args.ndk_root),
        ):
            if value is None:
                parser.error(f"android-distribution requires {flag_name}")
        status = run_android_distribution(
            repo_root=args.repo_root,
            output_root=args.output_root,
            source_revision=args.source_revision,
            source_date_epoch=args.source_date_epoch,
            ndk_root=args.ndk_root,
        )
        if status != 0:
            raise SystemExit(status)
        return
    if args.command == "apple-build":
        for flag_name, value in (
            ("--label", args.label),
            ("--objcopy-output", args.objcopy_output),
            ("--manifest-output", args.manifest_output),
            ("--xcode-version", args.xcode_version),
            ("--xcode-build", args.xcode_build),
            ("--iphoneos-sdk", args.iphoneos_sdk),
            ("--iphonesimulator-sdk", args.iphonesimulator_sdk),
            ("--macos-sdk", args.macos_sdk),
            ("--contract-fingerprint", args.contract_fingerprint),
            ("--source-revision", args.source_revision),
        ):
            if not value:
                parser.error(f"apple-build requires {flag_name}")
        summary = run_apple_build(
            repo_root=args.repo_root,
            label=args.label,
            objcopy_output=args.objcopy_output,
            manifest_output=args.manifest_output,
            build_profile=args.build_profile,
            rust_toolchain=args.rust_toolchain,
            xcode_version=args.xcode_version,
            xcode_build=args.xcode_build,
            iphoneos_sdk=args.iphoneos_sdk,
            iphonesimulator_sdk=args.iphonesimulator_sdk,
            macos_sdk=args.macos_sdk,
            minimum_ios_version=args.minimum_ios_version,
            minimum_macos_version=args.minimum_macos_version,
            tools=args.tool,
            contract_fingerprint=args.contract_fingerprint,
            source_revision=args.source_revision,
            slices=args.slice,
        )
        print(json.dumps(summary))
        return
    if not args.label or not args.target:
        parser.error(f"{args.command} requires --label and --target")
    runtime = BazelRuntime(args.repo_root)
    versions = {"ios": args.minimum_ios_version, "macos": args.minimum_macos_version}
    if args.command == "build":
        if args.output is None:
            parser.error("build requires --output")
        runtime.build(args.label, args.target, args.output, **versions)
    else:
        _, compiler, version = runtime.toolchain(args.label, args.target, **versions)
        host = re.search(r" host: (\S+)", version).group(1)
        objcopy = compiler.parent.parent / "lib/rustlib" / host / "bin/llvm-objcopy"
        if args.output is not None:
            objcopy = retain_packaging_tool(objcopy, args.output.absolute())
        print(json.dumps({"rustc": str(compiler), "version": version, "objcopy": str(objcopy)}))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"bazel-runtime-build: {error}") from error
