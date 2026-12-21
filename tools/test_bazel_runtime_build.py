import copy
import fcntl
import json
import os
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import threading
import unittest
import zipfile
from types import SimpleNamespace
from pathlib import Path
from unittest.mock import patch

from tools.bazel_runtime_build import (
    ANDROID_DISTRIBUTION_FALLBACK_EXIT,
    ANDROID_DISTRIBUTION_FILES,
    ANDROID_PREBUILT_FILES,
    BazelRuntime,
    PROVENANCE_KEYS,
    _load_nested_modal_flags,
    canonical,
    digest,
    retain_packaging_tool,
    run_android_distribution,
    verify_android_artifact,
    verify_pooled_host_platform,
)


TARGET = "aarch64-linux-android"
LABEL = "//crates/shipping:shipping__android__cdylib"


class CacheFrontendTests(unittest.TestCase):
    def test_packaging_tool_survives_bazel_repository_eviction(self):
        import shutil
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            repository = root / "bazel/external/rust-toolchain"
            repository.mkdir(parents=True)
            source = repository / "llvm-objcopy"
            source.write_text("#!/bin/sh\nprintf '%s\\n' pinned-packaging-tool\n")
            source.chmod(0o755)
            destination = root / "distribution/build/toolchain/llvm-objcopy"
            selected = retain_packaging_tool(source, destination)
            self.assertEqual(digest(selected), digest(source))
            shutil.rmtree(root / "bazel")
            self.assertEqual(subprocess.check_output([selected], text=True).strip(), "pinned-packaging-tool")

    def test_v2_distribution_rejects_a_caller_output_base_before_tool_invocation(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {
                "NUXIE_CI_RUNNER_POLICY_VERSION": "2", "NUXIE_BAZEL_OUTPUT_BASE": directory}, clear=True), \
                patch("tools.bazel_runtime_build.subprocess.run") as run:
            with self.assertRaisesRegex(ValueError, "Output isolation"):
                BazelRuntime(Path(directory))
            run.assert_not_called()

    def test_v2_distribution_keeps_binary_identity_and_invokes_its_guarded_frontend(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {
                "NUXIE_CI_RUNNER_POLICY_VERSION": "2"}, clear=True):
            root = Path(directory)
            selected = object.__new__(BazelRuntime)
            selected.root, selected.executable, selected.startup = root, root / "actual-bazel", ["--batch"]
            with patch("tools.bazel_runtime_build.subprocess.run", return_value=SimpleNamespace(
                    returncode=0, stdout="completed", stderr="")) as run:
                self.assertEqual(selected.run("build", "//fixture:product"), "completed")
            self.assertEqual(run.call_args.args[0], ["/bin/bash", str(root / "tools/bazel/bazel.sh"), "build", "//fixture:product"])
            self.assertEqual(run.call_args.kwargs['env']['NUXIE_BAZEL_BIN'], str(selected.executable))
            self.assertEqual(selected.executable, root / "actual-bazel")

    def test_distribution_frontend_imports_without_path_overrides(self):
        subprocess.run([sys.executable, "-B", "-E", "-c", "import tools.bazel_runtime_build"],
                       cwd=Path(__file__).resolve().parents[1], check=True)

    def test_distribution_frontend_shares_cache_with_separate_worktree_configuration(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            executable = root / "bazel"
            executable.touch()
            info_output = (
                f"release: release 9.3.0\n"
                f"execution_root: {root}\n"
                f"output_base: {root}\n"
                f"install_base: {root}\n"
            )
            with patch.dict(os.environ, {"NUXIE_BAZEL_BIN": str(executable),
                                         "NUXIE_BAZEL_CACHE_DIR": str(root / "shared cache")}, clear=True), \
                    patch.object(BazelRuntime, "run", return_value=info_output) as mock_run:
                selected = BazelRuntime(root)
            mock_run.assert_called_once_with("info", "release", "execution_root", "output_base", "install_base")
            self.assertEqual(selected.startup, ["--nosystem_rc", "--nohome_rc",
                                               "--bazelrc=" + str(root / ".bazel-cache.local.bazelrc")])
            self.assertIn(str(root / "shared cache/actions"),
                          (root / ".bazel-cache.local.bazelrc").read_text())

    def test_init_rejects_incomplete_bazel_info_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            executable = root / "bazel"
            executable.touch()
            with patch.dict(os.environ, {"NUXIE_BAZEL_BIN": str(executable)}, clear=True), \
                    patch.object(BazelRuntime, "run", return_value="release: release 9.3.0\n"):
                with self.assertRaisesRegex(ValueError, "missing required keys"):
                    BazelRuntime(root)


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        self.runtime = object.__new__(BazelRuntime)
        self.runtime.root = self.root
        self.runtime.execroot = self.root
        self.runtime.external_root = self.root / "downloaded"
        self.runtime.installbase = self.root / "installation"
        self.runtime.executable = self.write("bazelisk", "selected launcher")
        self.write("installation/A-server.jar", "selected server")
        for relative in (
            ".bazelrc", ".bazelversion", "MODULE.bazel", "MODULE.bazel.lock",
            "bazel/cargo/Cargo.toml", "bazel/cargo/Cargo.lock", "bazel/cargo/Cargo.Bazel.lock",
            "bazel/immediate-abort-sysroot/build_stdlib.py",
            "tools/bazel_runtime_build.py", "tools/bazel_runtime_query.bzl", "BUILD.bazel",
        ):
            self.write(relative, relative)
        self.write("Cargo.toml", '[workspace.package]\nversion = "1.2.3"\n')
        self.write("Cargo.lock", 'version = 4\n[[package]]\nname = "registry-dep"\nversion = "2.0.0"\n'
                   'source = "registry+https://example.invalid/index"\nchecksum = "' + "a" * 64 + '"\n')
        self.write("NOTICE", "shipping notice")
        self.write("crates/shipping/Cargo.toml", '[package]\nname = "shipping"\nversion.workspace = true\n')
        self.write("crates/shipping/src/lib.rs", "pub fn shipped() {}\n")
        self.write("crates/shipping/README.md", "not a selected action input")
        self.registry = "external/runtime_crates__registry-dep-2.0.0"
        self.registry_fixture = "downloaded/runtime_crates__registry-dep-2.0.0"
        self.write(f"{self.registry_fixture}/Cargo.toml", '[package]\nname = "registry-dep"\nversion = "2.0.0"\n')
        self.write(f"{self.registry_fixture}/src/lib.rs", "pub fn dependency() {}\n")
        self.compiler_repository = self.root / "downloaded/rust_compiler"
        self.compiler = self.write("downloaded/rust_compiler/bin/rustc", "selected compiler")
        self.write(f"downloaded/rust_compiler/lib/rustlib/{TARGET}/lib/libstd.rlib", "selected std")
        self.projections = [
            {"label": LABEL, "root": "crates/shipping/src/lib.rs", "cfgs": ['feature="shipping"'],
             "files": ["crates/shipping/src/lib.rs"]},
            {"label": "@registry//:dep", "root": f"{self.registry}/src/lib.rs", "cfgs": ['feature="fast"'],
             "files": [f"{self.registry}/src/lib.rs"]},
        ]
        self.runtime.toolchain = lambda *args, **kwargs: (
            self.compiler_repository, self.compiler, "rustc 1.94.1 fixture"
        )
        self.runtime.closure = lambda *args, **kwargs: copy.deepcopy(self.projections)

    def tearDown(self):
        self.temporary.cleanup()

    def write(self, relative, contents):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents)
        return path

    def evidence(self):
        return self.runtime.evidence(LABEL, [TARGET], ["NOTICE"])

    def test_local_inputs_and_resolved_external_payloads_are_audited(self):
        evidence = self.evidence()
        records = {record["path"]: record for record in evidence["files"]}
        self.assertEqual(records["crates/shipping/src/lib.rs"]["sha256"],
                         digest(self.root / "crates/shipping/src/lib.rs"))
        self.assertEqual(records["crates/shipping/Cargo.toml"]["sha256"],
                         digest(self.root / "crates/shipping/Cargo.toml"))
        self.assertIn("Cargo.toml", records)
        self.assertIn("Cargo.lock", records)
        packages = {package["name"]: package for package in evidence["packages"]}
        self.assertEqual(packages["shipping"]["version"], "1.2.3")
        self.assertEqual(packages["shipping"]["targets"], {TARGET: ["shipping"]})
        self.assertEqual(packages["registry-dep"]["checksum"], "a" * 64)
        self.assertEqual(packages["registry-dep"]["targets"], {TARGET: ["fast"]})
        self.assertIsNone(packages["registry-dep"]["manifestPath"])

    def test_source_payload_feature_library_and_tool_changes_each_invalidate(self):
        for relative in (
            "crates/shipping/src/lib.rs", f"{self.registry_fixture}/src/lib.rs",
            f"downloaded/rust_compiler/lib/rustlib/{TARGET}/lib/libstd.rlib",
            "downloaded/rust_compiler/bin/rustc", "installation/A-server.jar", "NOTICE",
        ):
            with self.subTest(relative=relative):
                baseline = canonical(self.evidence())
                path = self.root / relative
                original = path.read_bytes()
                path.write_bytes(original + b"changed")
                self.assertNotEqual(canonical(self.evidence()), baseline)
                path.write_bytes(original)
        for relative in ("Cargo.toml", "Cargo.lock", "crates/shipping/Cargo.toml"):
            with self.subTest(relative=relative):
                baseline = canonical(self.evidence())
                path = self.root / relative
                original = path.read_bytes()
                path.write_bytes(original + b"\n# changed manifest identity\n")
                self.assertNotEqual(canonical(self.evidence()), baseline)
                path.write_bytes(original)
        baseline = canonical(self.evidence())
        self.projections[0]["cfgs"].append('feature="extra"')
        self.assertNotEqual(canonical(self.evidence()), baseline)

    def test_unselected_local_file_does_not_change_the_configured_closure(self):
        baseline = canonical(self.evidence())
        self.write("crates/shipping/README.md", "edited unselected input")
        self.assertEqual(canonical(self.evidence()), baseline)

    def test_missing_lock_entry_and_missing_selected_file_fail(self):
        self.write("Cargo.lock", "version = 4\n")
        with self.assertRaisesRegex(ValueError, "absent from Cargo.lock"):
            self.evidence()
        self.projections = self.projections[:1]
        (self.root / "crates/shipping/src/lib.rs").unlink()
        with self.assertRaisesRegex(ValueError, "input is missing"):
            self.evidence()

    def test_selected_immediate_abort_toolchain_resolves_host_compiler_and_hashes_custom_stdlib(self):
        compiler = self.write("downloaded/rules_rust++rust+rust_macos_aarch64__aarch64-apple-darwin__stable_tools/bin/rustc", "selected compiler")
        cargo = self.write("downloaded/rules_rust++rust+rust_macos_aarch64__aarch64-apple-darwin__stable_tools/bin/cargo", "selected cargo")
        self.write("downloaded/rules_rust++rust+rust_macos_aarch64__aarch64-apple-darwin__stable_tools/lib/librustc_driver.dylib", "driver")
        rlib_rel = f"bazel-out/darwin_arm64-opt/bin/external/+immediate_abort_sysroot+nux_immediate_abort_macos_aarch64/lib/rustlib/{TARGET}/lib/libstd.rlib"
        rlib_path = self.write(rlib_rel, "immediate-abort-std")
        def fake_run(command, *args, **kwargs):
            if command == "aquery":
                return (
                    '{"actions":[{"arguments":["wrapper","--",'
                    f'"bazel-out/darwin_arm64-opt/bin/external/+immediate_abort_sysroot+nux_immediate_abort_macos_aarch64/rust_toolchain_{TARGET}/bin/rustc"'
                    ']}]}'
                )
            if command == "cquery" and args and args[0].endswith("//:rustc"):
                return "external/rules_rust++rust+rust_macos_aarch64__aarch64-apple-darwin__stable_tools/bin/rustc\n"
            if command == "build":
                return ""
            if command == "cquery" and args and args[0] == f"@nux_immediate_abort_macos_aarch64//:rust_std-{TARGET}":
                return f"{rlib_rel}\n"
            raise AssertionError(f"unexpected Bazel call: {command} {args}")

        self.runtime.run = fake_run
        self.runtime.toolchain = lambda *args, **kwargs: BazelRuntime.toolchain(self.runtime, *args, **kwargs)
        with patch.object(BazelRuntime, "options", return_value=[]), patch(
            "tools.bazel_runtime_build.subprocess.check_output", return_value="rustc 1.94.1 selected\n"
        ):
            repository, selected, _ = self.runtime.toolchain(LABEL, TARGET)
            first_evidence = self.evidence()
            self.assertEqual(first_evidence["toolBinaries"][f"cargo:{TARGET}"], digest(cargo))

            cargo.write_text("selected cargo changed")
            cargo_changed_evidence = self.evidence()
            self.assertNotEqual(canonical(cargo_changed_evidence), canonical(first_evidence))
            cargo.write_text("selected cargo")

            rlib_path.write_text("immediate-abort-std-changed")
            rlib_changed_evidence = self.evidence()
            self.assertNotEqual(canonical(rlib_changed_evidence), canonical(first_evidence))
        self.assertEqual(repository, compiler.parent.parent)
        self.assertEqual(selected, compiler)

    def test_selected_toolchain_is_available_before_execroot_links_are_created(self):
        compiler = self.write("downloaded/selected_toolchain/bin/rustc", "selected compiler")
        self.runtime.run = lambda *args: '{"actions":[{"arguments":["wrapper","--","external/selected_toolchain/rust_toolchain/bin/rustc"]}]}'
        with patch.object(BazelRuntime, "options", return_value=[]), patch(
            "tools.bazel_runtime_build.subprocess.check_output", return_value="rustc 1.94.1 selected\n"
        ) as invoked:
            repository, selected, _ = BazelRuntime.toolchain(self.runtime, LABEL, TARGET)
        self.assertEqual(repository, compiler.parent.parent)
        self.assertEqual(selected, compiler)
        invoked.assert_called_once_with([compiler, "-vV"], text=True)
        self.assertFalse((self.runtime.execroot / "external").exists())


class AndroidConfigurationTests(unittest.TestCase):
    def test_job_limits_must_be_positive_integers(self):
        for value in ("0", "-2", "two"):
            with self.subTest(value=value), patch.dict("os.environ", {"NUXIE_BAZEL_JOBS": value}, clear=True):
                with self.assertRaisesRegex(ValueError, "positive integer"):
                    BazelRuntime.options(TARGET)

    def test_ndk_fallback_and_api_sysroot_are_passed_to_selected_build_actions(self):
        with tempfile.TemporaryDirectory() as directory:
            sdk = Path(directory) / "sdk"
            ndk = (sdk / "ndk/29.0.14206865").resolve()
            prebuilt = ndk / "toolchains/llvm/prebuilt/test-host"
            (prebuilt / "sysroot").mkdir(parents=True)
            (ndk / "source.properties").write_text("Pkg.Desc = Android NDK\nPkg.Revision = 29.0.14206865\n")
            with patch.dict("os.environ", {"ANDROID_HOME": str(sdk)}, clear=True):
                options = BazelRuntime.options(TARGET)
                platform_only = BazelRuntime.platform_options(TARGET)
            self.assertIn(f"--repo_env=ANDROID_NDK_HOME={ndk}", options)
            self.assertIn("--//bazel/immediate-abort-sysroot:enabled=true", options)
            self.assertIn("--@rules_rust//rust/settings:extra_rustc_flag=-Copt-level=z", options)
            self.assertIn("--@rules_rust//rust/settings:extra_rustc_flag=-Zunstable-options", options)
            self.assertIn("--@rules_rust//rust/settings:extra_rustc_flag=-Cpanic=immediate-abort", options)
            self.assertIn("--@rules_rust//rust/settings:extra_rustc_flag=-Cdebuginfo=0", options)
            self.assertIn(f"--action_env=BINDGEN_EXTRA_CLANG_ARGS=--target={TARGET}23 "
                          f"--sysroot={prebuilt}/sysroot -I{prebuilt}/sysroot/usr/include/{TARGET}", options)
            self.assertIn("--@rules_rust//rust/settings:extra_rustc_flag=-Cforce-unwind-tables=no", options)
            self.assertNotIn("--@rules_rust//rust/settings:extra_rustc_flag=-Cforce-unwind-tables=no", platform_only)
            self.assertIn("--@rules_rust//rust/settings:extra_rustc_flag=-Clink-arg=-Wl,-z,max-page-size=16384", options)
            self.assertIn("--@rules_rust//rust/settings:extra_rustc_flag=-Clink-arg=-Wl,--pack-dyn-relocs=android", options)

    def test_ndk_validates_source_properties_without_requiring_version_directory_name(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            unpacked = root / "android-ndk-r29"
            prebuilt = unpacked / "toolchains/llvm/prebuilt/test-host"
            (prebuilt / "sysroot").mkdir(parents=True)
            (unpacked / "source.properties").write_text("Pkg.Desc = Android NDK\nPkg.Revision = 29.0.14206865\n")
            with patch.dict("os.environ", {"ANDROID_NDK_HOME": str(unpacked)}, clear=True):
                options = BazelRuntime.options(TARGET)
            self.assertIn(f"--repo_env=ANDROID_NDK_HOME={unpacked}", options)

            missing_props = root / "ndk/29.0.14206865"
            (missing_props / "toolchains/llvm/prebuilt/test-host/sysroot").mkdir(parents=True)
            with patch.dict("os.environ", {"ANDROID_NDK_HOME": str(missing_props)}, clear=True):
                with self.assertRaisesRegex(ValueError, "source\\.properties"):
                    BazelRuntime.options(TARGET)

            (missing_props / "source.properties").write_text("Pkg.Revision = 28.0.13004108\n")
            with patch.dict("os.environ", {"ANDROID_NDK_HOME": str(missing_props)}, clear=True):
                with self.assertRaisesRegex(ValueError, "Android NDK must be 29\\.0\\.14206865"):
                    BazelRuntime.options(TARGET)


class ProvenanceConfigurationTests(unittest.TestCase):
    def test_only_explicit_provenance_keys_are_defined_and_values_are_preserved(self):
        with patch.dict("os.environ", {
            "NUX_RUNTIME_SOURCE_REVISION": "revision",
            "NUX_RUNTIME_RUSTC_VERSION": "rustc 1.94.1 (commit) host=macOS",
            "NUX_RUNTIME_BUILD_PROFILE": "",
            "UNRELATED": "not a build input",
        }, clear=True):
            self.assertEqual(BazelRuntime.provenance_options(), [
                "--define=NUX_RUNTIME_SOURCE_REVISION=revision",
                "--define=NUX_RUNTIME_BUILD_PROFILE=",
                "--define=NUX_RUNTIME_RUSTC_VERSION=rustc 1.94.1 (commit) host=macOS",
            ])
        with patch.dict("os.environ", {}, clear=True):
            self.assertEqual(BazelRuntime.provenance_options(), [])

    def test_env_file_record_injection_and_continuation_are_rejected(self):
        for value in ("first\nSECOND=injected", "first\rSECOND=injected", "first\0second", "continued\\", "prefix${pwd}suffix"):
            with self.subTest(value=value), patch("tools.bazel_runtime_build.os.environ", {
                "NUX_RUNTIME_RUSTC_VERSION": value,
            }):
                with self.assertRaisesRegex(ValueError, "NUX_RUNTIME_RUSTC_VERSION.*one env-file line"):
                    BazelRuntime.provenance_options()

    def test_build_and_output_query_share_scoped_flags_and_copy_the_selected_artifact(self):
        with tempfile.TemporaryDirectory() as directory:
            runtime = object.__new__(BazelRuntime)
            runtime.execroot = Path(directory)
            local_host = (
                "aarch64-apple-darwin"
                if sys.platform == "darwin"
                else "x86_64-pc-windows-msvc"
                if sys.platform == "win32"
                else "x86_64-unknown-linux-gnu"
            )
            rustc_version = f"rustc 1.94.1 (e408947bf) host: {local_host} release: 1.94.1"
            provenance = {
                "schemaVersion": 6,
                "rootPackage": "nux-capi",
                "buildSourceRevision": "revision",
                "target": TARGET,
                "profile": "release",
                "rustc": rustc_version,
                "buildInputsHash": "b" * 64,
                "contractFingerprint": "c" * 64,
            }
            source = runtime.execroot / "bazel-out/shipping/libshipping.so"
            source.parent.mkdir(parents=True)
            source.write_bytes(PoolRoutingAndVerificationTests.minimal_elf(provenance=provenance))
            calls = []

            def run(command, *arguments):
                calls.append((command, arguments))
                return "" if command == "build" else "bazel-out/shipping/libshipping.so\n"

            runtime.run = run
            destination = runtime.execroot / "published/libshipping.so"
            env = {
                "NUX_RUNTIME_SOURCE_REVISION": "revision",
                "NUX_RUNTIME_BUILD_INPUTS_HASH": "b" * 64,
                "NUX_RUNTIME_CONTRACT_FINGERPRINT": "c" * 64,
                "NUX_RUNTIME_BUILD_PROFILE": "release",
                "NUX_RUNTIME_RUSTC_VERSION": rustc_version,
                "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE": "nux-capi",
            }
            expected_defines = tuple(f"--define={key}={env[key]}" for key in PROVENANCE_KEYS)
            with patch.dict("os.environ", env, clear=True), patch.object(
                BazelRuntime, "options", return_value=["--platforms=selected"]
            ):
                runtime.build(LABEL, TARGET, destination)
            self.assertEqual(destination.read_bytes(), source.read_bytes())
            self.assertEqual(stat.S_IMODE(destination.stat().st_mode), 0o644)
            self.assertEqual(calls, [
                ("build", (LABEL, "--platforms=selected", *expected_defines)),
                ("cquery", (LABEL, "--platforms=selected", *expected_defines, "--output=files")),
            ])


class AppleConfigurationTests(unittest.TestCase):
    def test_android_shipping_builds_keep_host_macros_loadable_without_changing_product_stripping(self):
        for target in ('aarch64-linux-android', 'x86_64-linux-android'):
            with self.subTest(target=target), patch.dict('os.environ', {}, clear=True), \
                    patch.object(BazelRuntime, 'platform_options', return_value=['--platforms=android']):
                flags = BazelRuntime.options(target)
            self.assertIn('--@rules_rust//rust/settings:extra_exec_rustc_flag=-Cstrip=none', flags)
            self.assertNotIn('--@rules_rust//rust/settings:extra_rustc_flag=-Cstrip=none', flags)

    def test_device_simulator_and_macos_actions_use_matching_sdk_and_xcode(self):
        for target, sdk, triple in (
            ("aarch64-apple-ios", "iphoneos", "arm64-apple-ios15.0"),
            ("aarch64-apple-ios-sim", "iphonesimulator", "arm64-apple-ios15.0-simulator"),
            ("x86_64-apple-darwin", "macosx", "x86_64-apple-macos12.0"),
        ):
            with self.subTest(target=target), patch.dict("os.environ", {}, clear=True):
                def output(arguments, **kwargs):
                    if arguments == ["xcodebuild", "-version"]:
                        return "Xcode 26.2\nBuild version 17C52\n"
                    self.assertEqual(arguments, ["xcrun", "--sdk", sdk, "--show-sdk-path"])
                    return f"/selected/{sdk}.sdk\n"
                with patch("tools.bazel_runtime_build.subprocess.check_output", side_effect=output):
                    options = BazelRuntime.options(target)
                self.assertIn("--xcode_version=26.2", options)
                self.assertIn("--@rules_rust//rust/settings:extra_rustc_flag=-Cstrip=none", options)
                self.assertIn("--@rules_rust//rust/settings:extra_exec_rustc_flag=-Cstrip=none", options)
                self.assertIn(f"--action_env=BINDGEN_EXTRA_CLANG_ARGS=--target={triple} "
                              f"--sysroot=/selected/{sdk}.sdk", options)


class PoolRoutingAndVerificationTests(unittest.TestCase):
    @staticmethod
    def minimal_elf(machine=183, alignment=0x4000, provenance=None, offset=0, vaddr=0, filesz=None, memsz=None):
        import struct as _struct

        header = bytearray(64)
        header[0:4] = b"\x7fELF"
        header[4] = 2  # ELFCLASS64
        header[5] = 1  # ELFDATA2LSB
        header[6] = 1  # EV_CURRENT
        _struct.pack_into("<HH", header, 16, 3, machine)  # ET_DYN
        _struct.pack_into("<Q", header, 32, 64)  # e_phoff
        _struct.pack_into("<HH", header, 54, 56, 1)  # e_phentsize, e_phnum
        payload = b""
        if provenance is not None:
            payload = b"\x00" + json.dumps(provenance, separators=(",", ":")).encode("utf-8") + b"\x00"
        total_len = 64 + 56 + len(payload)
        resolved_filesz = total_len - offset if filesz is None else filesz
        resolved_memsz = resolved_filesz if memsz is None else memsz
        phdr = bytearray(56)
        _struct.pack_into("<I", phdr, 0, 1)  # PT_LOAD
        _struct.pack_into("<Q", phdr, 8, offset)  # p_offset
        _struct.pack_into("<Q", phdr, 16, vaddr)  # p_vaddr
        _struct.pack_into("<Q", phdr, 32, resolved_filesz)  # p_filesz
        _struct.pack_into("<Q", phdr, 40, resolved_memsz)  # p_memsz
        _struct.pack_into("<Q", phdr, 48, alignment)  # p_align
        return bytes(header) + bytes(phdr) + payload

    @staticmethod
    def write_homelab_report(run_dir, platform):
        report = Path(run_dir) / "evidence/report.json"
        report.parent.mkdir(parents=True, exist_ok=True)
        report.write_text(json.dumps({
            "schema": "nuxie-native-result.v1",
            "invocation": {"command": "build", "platform": platform},
        }))
        return report

    def test_android_distribution_routes_through_installed_pool_router_and_verifies_provenance(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            home = root / "home"
            router_dir = home / ".local/share/nuxie-homelab/rust"
            config_dir = home / ".config/nuxie"
            router_dir.mkdir(parents=True)
            config_dir.mkdir(parents=True)
            (config_dir / "homelab-cluster.json").write_text("{}")
            (router_dir / "route.py").write_text(
                "runtime_build_supported = 2\n"
                "runtime_android_build_supported = 2\n"
                "def runtime_run_compatible(startup): return True\n"
            )
            rustc_version = "rustc 1.94.1 (e408947bf 2026-03-25) host: aarch64-apple-darwin release: 1.94.1"
            provenance = {
                "schemaVersion": 6,
                "rootPackage": "nux-capi",
                "runtimeVersion": "1.2.0",
                "buildSourceRevision": "a" * 40,
                "target": TARGET,
                "profile": "release",
                "features": "android-vulkan,android-authored-wgsl,scripting",
                "rustc": rustc_version,
                "buildInputsHash": "b" * 64,
                "contractFingerprint": "c" * 64,
            }
            run_dir = root / ".nuxie/homelab/run-1"
            delivered = run_dir / "products/libnux_capi.so"
            delivered.parent.mkdir(parents=True)
            delivered.write_bytes(self.minimal_elf(machine=183, alignment=0x4000, provenance=provenance))
            self.write_homelab_report(run_dir, "macos")

            runtime = object.__new__(BazelRuntime)
            runtime.root = root
            runtime.execroot = root / "execroot"
            runtime.execroot.mkdir()
            runtime.executable = root / "bazelisk"
            runtime.executable.touch()
            runtime.startup = ["--nosystem_rc", "--nohome_rc"]
            runtime.pool_invocation = "11111111-1111-4111-8111-111111111111"

            invoked = []

            def fake_run(argv, **kwargs):
                invoked.append(argv)
                if "cquery" in argv:
                    return SimpleNamespace(returncode=0, stdout=str(delivered) + "\n", stderr="")
                return SimpleNamespace(returncode=0, stdout="", stderr="")

            env = {
                "NUX_RUNTIME_SOURCE_REVISION": "a" * 40,
                "NUX_RUNTIME_BUILD_INPUTS_HASH": "b" * 64,
                "NUX_RUNTIME_CONTRACT_FINGERPRINT": "c" * 64,
                "NUX_RUNTIME_BUILD_PROFILE": "release",
                "NUX_RUNTIME_RUSTC_VERSION": rustc_version,
                "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE": "nux-capi",
            }
            destination = root / "out/libnux_capi.so"
            with patch.object(Path, "home", return_value=home), \
                    patch.dict(os.environ, env, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=//bazel/platforms:" + TARGET]), \
                    patch("tools.bazel_runtime_build.subprocess.run", side_effect=fake_run):
                runtime.build(LABEL, TARGET, destination)
            self.assertEqual(destination.read_bytes(), delivered.read_bytes())
            self.assertEqual(stat.S_IMODE(destination.stat().st_mode), 0o644)
            self.assertEqual(len(invoked), 2)
            for argv in invoked:
                self.assertEqual(argv[:3], [sys.executable, "-I", str(router_dir / "route.py")])
                self.assertEqual(argv[3], str(runtime.executable))

    def test_pool_build_enabled_only_routes_supported_android_targets_and_never_apple_targets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            home = root / "home"
            router_dir = home / ".local/share/nuxie-homelab/rust"
            config_dir = home / ".config/nuxie"
            router_dir.mkdir(parents=True)
            config_dir.mkdir(parents=True)
            (config_dir / "homelab-cluster.json").write_text("{}")
            runtime = object.__new__(BazelRuntime)
            runtime.startup = ["--nosystem_rc", "--nohome_rc"]

            attested_env = {
                "NUX_RUNTIME_SOURCE_REVISION": "a" * 40,
                "NUX_RUNTIME_BUILD_INPUTS_HASH": "b" * 64,
                "NUX_RUNTIME_CONTRACT_FINGERPRINT": "c" * 64,
                "NUX_RUNTIME_BUILD_PROFILE": "release",
                "NUX_RUNTIME_RUSTC_VERSION": "rustc 1.94.1 (e408947bf) host: aarch64-apple-darwin release: 1.94.1",
                "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE": "nux-capi",
            }
            for version, router_code, expected_unattested, expected_attested in (
                ("v0", "runtime_build_supported = 1\ndef runtime_run_compatible(startup): return True\n", False, False),
                ("v1", "runtime_build_supported = 2\nruntime_android_build_supported = 1\ndef runtime_run_compatible(startup): return True\n", True, False),
                ("v2", "runtime_build_supported = 2\nruntime_android_build_supported = 2\ndef runtime_run_compatible(startup): return True\n", True, True),
            ):
                with self.subTest(version=version):
                    case_home = root / f"home-{version}"
                    case_router = case_home / ".local/share/nuxie-homelab/rust"
                    case_config = case_home / ".config/nuxie"
                    case_router.mkdir(parents=True)
                    case_config.mkdir(parents=True)
                    (case_config / "homelab-cluster.json").write_text("{}")
                    (case_router / "route.py").write_text(router_code)
                    with patch.object(Path, "home", return_value=case_home), patch.dict(os.environ, {}, clear=True):
                        self.assertEqual(runtime.pool_build_enabled("aarch64-linux-android"), expected_unattested)
                        self.assertEqual(runtime.pool_build_enabled("x86_64-linux-android"), expected_unattested)
                        self.assertEqual(
                            runtime.pool_build_enabled("aarch64-linux-android", provenance_env=attested_env),
                            expected_attested,
                        )
                        for apple_target in ("aarch64-apple-ios", "aarch64-apple-ios-sim", "x86_64-apple-darwin"):
                            self.assertFalse(runtime.pool_build_enabled(apple_target))

    def test_pooled_host_platform_must_match_attested_rustc_host(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            homelab = root / ".nuxie/homelab"
            run_dir = homelab / "run-host"
            delivered = run_dir / "products/libnux_capi.so"
            delivered.parent.mkdir(parents=True)
            delivered.write_bytes(self.minimal_elf())

            darwin_rustc = "rustc 1.94.1 (e408947bf) host: aarch64-apple-darwin release: 1.94.1"
            linux_rustc = "rustc 1.94.1 (e408947bf) host: x86_64-unknown-linux-gnu release: 1.94.1"

            # Missing evidence report fails closed.
            with self.assertRaisesRegex(ValueError, "missing evidence report"):
                verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": darwin_rustc})

            # Unattested builds skip host-platform verification; attested builds without `host:` fail closed.
            verify_pooled_host_platform(delivered, homelab, {})
            with self.assertRaisesRegex(ValueError, "must include an attested host triple"):
                verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": "rustc 1.94.1"})
            with self.assertRaisesRegex(ValueError, "must include an attested host triple"):
                verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_SOURCE_REVISION": "a" * 40})

            # Matching macOS and Linux platforms succeed.
            self.write_homelab_report(run_dir, "macos")
            verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": darwin_rustc})
            # Linux-attested build executed on macOS fails closed.
            with self.assertRaisesRegex(ValueError, "executed on 'macos'.*expected platform 'linux'"):
                verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": linux_rustc})

            self.write_homelab_report(run_dir, "linux")
            verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": linux_rustc})
            # Darwin-attested build executed on Linux fails closed.
            with self.assertRaisesRegex(ValueError, "executed on 'linux'.*expected platform 'macos'"):
                verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": darwin_rustc})

            # Malformed report and missing invocation.platform fail closed.
            report = run_dir / "evidence/report.json"
            report.write_text("{not json")
            with self.assertRaisesRegex(ValueError, "evidence report is malformed"):
                verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": linux_rustc})
            report.write_text(json.dumps({"invocation": {}}))
            with self.assertRaisesRegex(ValueError, "missing invocation\\.platform"):
                verify_pooled_host_platform(delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": linux_rustc})

            # Unknown host triple fails closed.
            self.write_homelab_report(run_dir, "linux")
            with self.assertRaisesRegex(ValueError, "unsupported attested rustc host triple"):
                verify_pooled_host_platform(
                    delivered, homelab, {"NUX_RUNTIME_RUSTC_VERSION": "rustc 1.94.1 host: sparc-unknown-solaris"}
                )

    def test_pooled_android_artifact_rejects_escape_wrong_arch_alignment_bounds_and_provenance(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            home = root / "home"
            router_dir = home / ".local/share/nuxie-homelab/rust"
            config_dir = home / ".config/nuxie"
            router_dir.mkdir(parents=True)
            config_dir.mkdir(parents=True)
            (config_dir / "homelab-cluster.json").write_text("{}")
            (router_dir / "route.py").write_text(
                "runtime_build_supported = 2\n"
                "runtime_android_build_supported = 2\n"
                "def runtime_run_compatible(startup): return True\n"
            )
            runtime = object.__new__(BazelRuntime)
            runtime.root = root
            runtime.execroot = root / "execroot"
            runtime.execroot.mkdir()
            runtime.executable = root / "bazelisk"
            runtime.executable.touch()
            runtime.startup = ["--nosystem_rc", "--nohome_rc"]
            runtime.pool_invocation = "22222222-2222-4222-8222-222222222222"

            escaped = root / "outside/libnux_capi.so"
            escaped.parent.mkdir(parents=True)
            escaped.write_bytes(self.minimal_elf())
            with patch.object(Path, "home", return_value=home), patch.dict(os.environ, {}, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=//bazel/platforms:" + TARGET]), \
                    patch("tools.bazel_runtime_build.subprocess.run", side_effect=[
                        SimpleNamespace(returncode=0, stdout="", stderr=""),
                        SimpleNamespace(returncode=0, stdout=str(escaped) + "\n", stderr=""),
                    ]):
                with self.assertRaisesRegex(ValueError, "escapes owned workspace"):
                    runtime.build(LABEL, TARGET, root / "out/libnux_capi.so")

            run_dir = root / ".nuxie/homelab/run-2"
            delivered = run_dir / "products/libnux_capi.so"
            delivered.parent.mkdir(parents=True)
            self.write_homelab_report(run_dir, "macos")
            rustc_version = "rustc 1.94.1 (e408947bf) host: aarch64-apple-darwin release: 1.94.1"
            env = {
                "NUX_RUNTIME_SOURCE_REVISION": "a" * 40,
                "NUX_RUNTIME_BUILD_INPUTS_HASH": "b" * 64,
                "NUX_RUNTIME_CONTRACT_FINGERPRINT": "c" * 64,
                "NUX_RUNTIME_BUILD_PROFILE": "release",
                "NUX_RUNTIME_RUSTC_VERSION": rustc_version,
                "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE": "nux-capi",
            }
            bad_cases = [
                (self.minimal_elf(machine=62), "wrong ELF type/arch"),
                (self.minimal_elf(alignment=0x1000), "below 16 KiB"),
                (self.minimal_elf(offset=0, vaddr=0x1000), "not 16 KiB congruent"),
                (self.minimal_elf(filesz=1024, memsz=1024), "extends past EOF"),
                (self.minimal_elf(filesz=0, memsz=0), "empty ELF LOAD segments"),
                (self.minimal_elf(filesz=64, memsz=32), "p_filesz .* exceeds p_memsz"),
                (self.minimal_elf(provenance={
                    "schemaVersion": 6, "rootPackage": "nux-capi",
                    "buildSourceRevision": "0" * 40, "target": TARGET,
                    "profile": "release", "rustc": rustc_version,
                    "buildInputsHash": "b" * 64, "contractFingerprint": "c" * 64,
                }), "provenance mismatch"),
            ]
            for payload, pattern in bad_cases:
                with self.subTest(pattern=pattern):
                    delivered.write_bytes(payload)
                    with patch.object(Path, "home", return_value=home), patch.dict(os.environ, env, clear=True), \
                            patch.object(BazelRuntime, "options", return_value=["--platforms=//bazel/platforms:" + TARGET]), \
                            patch("tools.bazel_runtime_build.subprocess.run", side_effect=[
                                SimpleNamespace(returncode=0, stdout="", stderr=""),
                                SimpleNamespace(returncode=0, stdout=str(delivered) + "\n", stderr=""),
                            ]):
                        with self.assertRaisesRegex(ValueError, pattern):
                            runtime.build(LABEL, TARGET, root / "out/libnux_capi.so")

            # Cross-host mismatch caught end-to-end inside runtime.build().
            valid_payload = self.minimal_elf(provenance={
                "schemaVersion": 6, "rootPackage": "nux-capi",
                "buildSourceRevision": "a" * 40, "target": TARGET,
                "profile": "release", "rustc": rustc_version,
                "buildInputsHash": "b" * 64, "contractFingerprint": "c" * 64,
            })
            delivered.write_bytes(valid_payload)
            self.write_homelab_report(run_dir, "linux")
            with patch.object(Path, "home", return_value=home), patch.dict(os.environ, env, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=//bazel/platforms:" + TARGET]), \
                    patch("tools.bazel_runtime_build.subprocess.run", side_effect=[
                        SimpleNamespace(returncode=0, stdout="", stderr=""),
                        SimpleNamespace(returncode=0, stdout=str(delivered) + "\n", stderr=""),
                    ]):
                with self.assertRaisesRegex(ValueError, "executed on 'linux'.*expected platform 'macos'"):
                    runtime.build(LABEL, TARGET, root / "out/libnux_capi.so")

    def test_v1_router_and_non_versioned_ndk_handle_provenance_and_fallback_safely(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            home = root / "home"
            router_dir = home / ".local/share/nuxie-homelab/rust"
            config_dir = home / ".config/nuxie"
            router_dir.mkdir(parents=True)
            config_dir.mkdir(parents=True)
            (config_dir / "homelab-cluster.json").write_text("{}")

            runtime = object.__new__(BazelRuntime)
            runtime.root = root
            runtime.execroot = root / "execroot"
            runtime.execroot.mkdir()
            runtime.executable = root / "bazelisk"
            runtime.executable.touch()
            runtime.startup = ["--nosystem_rc", "--nohome_rc"]
            runtime.pool_invocation = "33333333-3333-4333-8333-333333333333"

            darwin_rustc = "rustc 1.94.1 (e408947bf) host: aarch64-apple-darwin release: 1.94.1"
            linux_rustc = "rustc 1.94.1 (e408947bf) host: x86_64-unknown-linux-gnu release: 1.94.1"
            darwin_env = {
                "NUX_RUNTIME_SOURCE_REVISION": "a" * 40,
                "NUX_RUNTIME_BUILD_INPUTS_HASH": "b" * 64,
                "NUX_RUNTIME_CONTRACT_FINGERPRINT": "c" * 64,
                "NUX_RUNTIME_BUILD_PROFILE": "release",
                "NUX_RUNTIME_RUSTC_VERSION": darwin_rustc,
                "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE": "nux-capi",
            }
            linux_env = dict(darwin_env, NUX_RUNTIME_RUSTC_VERSION=linux_rustc)
            darwin_provenance = {
                "schemaVersion": 6,
                "rootPackage": "nux-capi",
                "buildSourceRevision": "a" * 40,
                "target": TARGET,
                "profile": "release",
                "rustc": darwin_rustc,
                "buildInputsHash": "b" * 64,
                "contractFingerprint": "c" * 64,
            }
            local_so = runtime.execroot / "bazel-out/shipping/libnux_capi.so"
            local_so.parent.mkdir(parents=True)
            local_so.write_bytes(self.minimal_elf(provenance=darwin_provenance))

            # 1. v1 router + Darwin-attested provenance on Darwin -> builds locally (never routes to v1).
            (router_dir / "route.py").write_text(
                "runtime_build_supported = 2\n"
                "runtime_android_build_supported = 1\n"
                "def runtime_run_compatible(startup): return True\n"
            )
            invoked = []

            def local_run(argv, **kwargs):
                invoked.append(argv)
                if "cquery" in argv:
                    return SimpleNamespace(returncode=0, stdout="bazel-out/shipping/libnux_capi.so\n", stderr="")
                return SimpleNamespace(returncode=0, stdout="", stderr="")

            with patch.object(Path, "home", return_value=home), \
                    patch("tools.bazel_runtime_build._local_platform", return_value="macos"), \
                    patch.dict(os.environ, darwin_env, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=//bazel/platforms:" + TARGET]), \
                    patch("tools.bazel_runtime_build.subprocess.run", side_effect=local_run):
                runtime.build(LABEL, TARGET, root / "out/v1-local.so")
            self.assertEqual(len(invoked), 2)
            for argv in invoked:
                self.assertEqual(argv[0], str(runtime.executable))

            # 2. v1 router + Linux-attested provenance on Darwin -> fails closed before invoking Bazel.
            with patch.object(Path, "home", return_value=home), \
                    patch("tools.bazel_runtime_build._local_platform", return_value="macos"), \
                    patch.dict(os.environ, linux_env, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=//bazel/platforms:" + TARGET]), \
                    patch("tools.bazel_runtime_build.subprocess.run") as mock_run:
                with self.assertRaisesRegex(ValueError, "does not match local host 'macos'"):
                    runtime.build(LABEL, TARGET, root / "out/v1-mismatch.so")
                mock_run.assert_not_called()

            # 3. Unattested dev build + v1 router -> still allowed to pool.
            run_dir = root / ".nuxie/homelab/run-dev"
            pooled_dev = run_dir / "products/libnux_capi.so"
            pooled_dev.parent.mkdir(parents=True)
            pooled_dev.write_bytes(self.minimal_elf())
            dev_invoked = []

            def pooled_dev_run(argv, **kwargs):
                dev_invoked.append(argv)
                if "cquery" in argv:
                    return SimpleNamespace(returncode=0, stdout=str(pooled_dev) + "\n", stderr="")
                return SimpleNamespace(returncode=0, stdout="", stderr="")

            with patch.object(Path, "home", return_value=home), \
                    patch.dict(os.environ, {}, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=//bazel/platforms:" + TARGET]), \
                    patch("tools.bazel_runtime_build.subprocess.run", side_effect=pooled_dev_run):
                runtime.build(LABEL, TARGET, root / "out/v1-dev.so")
            self.assertEqual(len(dev_invoked), 2)
            self.assertEqual(dev_invoked[0][:3], [sys.executable, "-I", str(router_dir / "route.py")])

            # 4. v2 router + Darwin-attested provenance dispatches to pool even from a Linux caller
            #    and verifies report.json matches macos; unpacked non-versioned NDK (android-ndk-r29)
            #    still falls back cleanly to local bazelisk.
            v2_home = root / "home-v2"
            v2_router_dir = v2_home / ".local/share/nuxie-homelab/rust"
            v2_config_dir = v2_home / ".config/nuxie"
            v2_router_dir.mkdir(parents=True)
            v2_config_dir.mkdir(parents=True)
            (v2_config_dir / "homelab-cluster.json").write_text("{}")
            (v2_router_dir / "route.py").write_text(
                "runtime_build_supported = 2\n"
                "runtime_android_build_supported = 2\n"
                "def runtime_run_compatible(startup): return True\n"
            )
            v2_run_dir = root / ".nuxie/homelab/run-v2"
            v2_delivered = v2_run_dir / "products/libnux_capi.so"
            v2_delivered.parent.mkdir(parents=True)
            v2_delivered.write_bytes(self.minimal_elf(provenance=darwin_provenance))
            self.write_homelab_report(v2_run_dir, "macos")
            v2_invoked = []

            def v2_pool_run(argv, **kwargs):
                v2_invoked.append(argv)
                if "cquery" in argv:
                    return SimpleNamespace(returncode=0, stdout=str(v2_delivered) + "\n", stderr="")
                return SimpleNamespace(returncode=0, stdout="", stderr="")

            with patch.object(Path, "home", return_value=v2_home), \
                    patch("tools.bazel_runtime_build._local_platform", return_value="linux"), \
                    patch.dict(os.environ, darwin_env, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=//bazel/platforms:" + TARGET]), \
                    patch("tools.bazel_runtime_build.subprocess.run", side_effect=v2_pool_run):
                runtime.build(LABEL, TARGET, root / "out/v2-pooled.so")
            self.assertEqual(len(v2_invoked), 2)
            self.assertEqual(v2_invoked[0][:3], [sys.executable, "-I", str(v2_router_dir / "route.py")])

            unpacked_ndk = root / "android-ndk-r29"
            (unpacked_ndk / "toolchains/llvm/prebuilt/test-host/sysroot").mkdir(parents=True)
            (unpacked_ndk / "source.properties").write_text("Pkg.Revision = 29.0.14206865\n")
            ndk_invoked = []

            def ndk_local_run(argv, **kwargs):
                ndk_invoked.append(argv)
                if "cquery" in argv:
                    return SimpleNamespace(returncode=0, stdout="bazel-out/shipping/libnux_capi.so\n", stderr="")
                return SimpleNamespace(returncode=0, stdout="", stderr="")

            ndk_env = dict(darwin_env, ANDROID_NDK_HOME=str(unpacked_ndk))
            with patch.object(Path, "home", return_value=v2_home), \
                    patch("tools.bazel_runtime_build._local_platform", return_value="macos"), \
                    patch.dict(os.environ, ndk_env, clear=True), \
                    patch("tools.bazel_runtime_build.subprocess.run", side_effect=ndk_local_run):
                runtime.build(LABEL, TARGET, root / "out/ndk-local.so")
            self.assertEqual(len(ndk_invoked), 2)
            for argv in ndk_invoked:
                self.assertEqual(argv[0], str(runtime.executable))

            # Non-versioned NDK with mismatched attested host OS fails closed before invoking Bazel.
            ndk_mismatch_env = dict(linux_env, ANDROID_NDK_HOME=str(unpacked_ndk))
            with patch.object(Path, "home", return_value=v2_home), \
                    patch("tools.bazel_runtime_build._local_platform", return_value="macos"), \
                    patch.dict(os.environ, ndk_mismatch_env, clear=True), \
                    patch("tools.bazel_runtime_build.subprocess.run") as mock_run:
                with self.assertRaisesRegex(ValueError, "does not match local host 'macos'"):
                    runtime.build(LABEL, TARGET, root / "out/ndk-mismatch.so")
                mock_run.assert_not_called()

    def test_partial_android_provenance_fails_closed(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            elf = root / "libnux_capi.so"
            elf.write_bytes(self.minimal_elf())
            full_env = {
                "NUX_RUNTIME_SOURCE_REVISION": "a" * 40,
                "NUX_RUNTIME_BUILD_INPUTS_HASH": "b" * 64,
                "NUX_RUNTIME_CONTRACT_FINGERPRINT": "c" * 64,
                "NUX_RUNTIME_BUILD_PROFILE": "release",
                "NUX_RUNTIME_RUSTC_VERSION": "rustc 1.94.1 (e408947bf) host: aarch64-apple-darwin release: 1.94.1",
                "NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE": "nux-capi",
            }
            for missing_key in PROVENANCE_KEYS:
                with self.subTest(missing_key=missing_key):
                    partial = {k: v for k, v in full_env.items() if k != missing_key}
                    with self.assertRaisesRegex(ValueError, f"partial Android provenance.*{missing_key}"):
                        verify_android_artifact(elf, TARGET, partial)
                    blank = dict(full_env, **{missing_key: ""})
                    with self.assertRaisesRegex(ValueError, f"partial Android provenance.*{missing_key}"):
                        verify_android_artifact(elf, TARGET, blank)

            with self.assertRaisesRegex(ValueError, "partial Android provenance"):
                verify_android_artifact(elf, TARGET, {"NUX_RUNTIME_BUILD_INPUTS_HASH": ""})

            with self.assertRaisesRegex(ValueError, "unsupported Android distribution root package"):
                verify_android_artifact(
                    elf, TARGET, dict(full_env, NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE="other-pkg")
                )

            # Short rustc version omitting `host: <triple>` is rejected both directly and pre-dispatch.
            short_rustc_env = dict(full_env, NUX_RUNTIME_RUSTC_VERSION="rustc 1.94.1")
            with self.assertRaisesRegex(ValueError, "must include an attested host triple"):
                verify_android_artifact(elf, TARGET, short_rustc_env)

            # Non-routed build with partial or host-less provenance fails closed before invoking Bazel.
            runtime = object.__new__(BazelRuntime)
            runtime.execroot = root
            source = root / "bazel-out/shipping/libnux_capi.so"
            source.parent.mkdir(parents=True)
            source.write_bytes(self.minimal_elf())
            with patch.dict(os.environ, {"NUX_RUNTIME_SOURCE_REVISION": "a" * 40}, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=selected"]), \
                    patch("tools.bazel_runtime_build.subprocess.run") as mock_run:
                with self.assertRaisesRegex(ValueError, "partial Android provenance"):
                    runtime.build(LABEL, TARGET, root / "out/libnux_capi.so")
                mock_run.assert_not_called()
            with patch.dict(os.environ, short_rustc_env, clear=True), \
                    patch.object(BazelRuntime, "options", return_value=["--platforms=selected"]), \
                    patch("tools.bazel_runtime_build.subprocess.run") as mock_run:
                with self.assertRaisesRegex(ValueError, "must include an attested host triple"):
                    runtime.build(LABEL, TARGET, root / "out/libnux_capi.so")
                mock_run.assert_not_called()


class NestedModalFlagsTests(unittest.TestCase):
    def test_nested_modal_flags_allowlist_applies_only_to_build_and_queries(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            executable = root / "nuxie-bazel"
            executable.touch()
            flags_file = root / "modal-flags.json"
            allowed_startup = ["--host_jvm_args=-Xmx8192m"]
            allowed_command = [
                "--jobs=8",
                "--local_test_jobs=4",
                "--local_resources=cpu=8",
                "--local_resources=memory=16384",
                "--remote_executor=",
                "--spawn_strategy=local",
                "--strategy=TestRunner=local",
                "--remote_local_fallback=false",
                "--remote_cache=grpc://127.0.0.1:8098",
                "--remote_instance_name=homelab",
                "--remote_upload_local_results=false",
                "--remote_verify_downloads=true",
                "--remote_download_outputs=all",
                "--remote_timeout=60s",
                "--remote_retries=2",
                "--remote_max_connections=16",
                "--disk_cache=",
                "--repository_cache=/downloads/repositories",
                "--repo_contents_cache=/downloads/repository-contents",
                "--repo_env=NUXIE_BAZEL_BOOTSTRAP_JOBS=4",
                "--inject_repository=nuxie_homelab_platform=/job/platform",
                "--extra_execution_platforms=@nuxie_homelab_platform//:linux",
                "--action_env=NUXIE_HOMELAB_NATIVE_DOMAIN=" + "a" * 64,
                "--host_action_env=NUXIE_HOMELAB_NATIVE_DOMAIN=" + "b" * 64,
                "--remote_accept_cached=false",
            ]
            flags_file.write_text(json.dumps({"startup": allowed_startup, "command": allowed_command}))

            env = {
                "_NUXIE_POOL_NESTED": "1",
                "NUXIE_BAZEL_MODAL_FLAGS_FILE": str(flags_file),
                "NUXIE_BAZEL_BIN": str(executable),
            }
            with patch.dict(os.environ, env, clear=True):
                startup, command = _load_nested_modal_flags()
                self.assertEqual(startup, allowed_startup)
                self.assertEqual(command, allowed_command)
                info_output = (
                    f"release: release 9.3.0\n"
                    f"execution_root: {root}\n"
                    f"output_base: {root}\n"
                    f"install_base: {root}\n"
                )
                with patch.object(
                    BazelRuntime, "run", return_value=info_output
                ):
                    runtime = BazelRuntime(root)
                self.assertEqual(runtime.executable, executable)
                self.assertIn("--host_jvm_args=-Xmx8192m", runtime.startup)
                self.assertEqual(runtime.nested_command_flags, allowed_command)

                invoked = []

                def fake_run(argv, **kwargs):
                    invoked.append(argv)
                    return SimpleNamespace(returncode=0, stdout="ok", stderr="")

                with patch("tools.bazel_runtime_build.subprocess.run", side_effect=fake_run):
                    runtime.run("info", "release")
                    runtime.run("aquery", "mnemonic")
                    runtime.run("cquery", "deps(//a:b)")
                    runtime.run("build", "//a:b")

                info_argv, aquery_argv, cquery_argv, build_argv = invoked
                self.assertEqual(info_argv[-2:], ["info", "release"])
                for argv, subcmd in ((aquery_argv, "aquery"), (cquery_argv, "cquery"), (build_argv, "build")):
                    idx = argv.index(subcmd)
                    self.assertEqual(argv[idx + 1 : idx + 1 + len(allowed_command)], allowed_command)

    def test_nested_modal_flags_rejects_non_nested_symlinks_and_disallowed_flags(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            flags_file = root / "modal-flags.json"
            flags_file.write_text(json.dumps({"startup": [], "command": ["--jobs=4"]}))

            # Rejected outside _NUXIE_POOL_NESTED=1.
            with patch.dict(os.environ, {"NUXIE_BAZEL_MODAL_FLAGS_FILE": str(flags_file)}, clear=True):
                with self.assertRaisesRegex(ValueError, "_NUXIE_POOL_NESTED=1"):
                    _load_nested_modal_flags()

            # Symlink rejected.
            link = root / "link.json"
            link.symlink_to(flags_file)
            with patch.dict(
                os.environ,
                {"_NUXIE_POOL_NESTED": "1", "NUXIE_BAZEL_MODAL_FLAGS_FILE": str(link)},
                clear=True,
            ):
                with self.assertRaisesRegex(ValueError, "ordinary file"):
                    _load_nested_modal_flags()

            # Disallowed startup flags.
            for bad_startup in ("--host_jvm_args=-Xmx0m", "--host_jvm_args=-Dfoo=bar", "--output_base=/tmp/x"):
                with self.subTest(bad_startup=bad_startup):
                    flags_file.write_text(json.dumps({"startup": [bad_startup], "command": []}))
                    with patch.dict(
                        os.environ,
                        {"_NUXIE_POOL_NESTED": "1", "NUXIE_BAZEL_MODAL_FLAGS_FILE": str(flags_file)},
                        clear=True,
                    ):
                        with self.assertRaisesRegex(ValueError, "disallowed nested Modal Bazel startup flag"):
                            _load_nested_modal_flags()

            # Disallowed command flags.
            for bad_command in (
                "--define=NUX_RUNTIME_SOURCE_REVISION=deadbeef",
                "--config=opt",
                "--platforms=//bazel/platforms:aarch64-linux-android",
                "--@rules_rust//rust/settings:extra_rustc_flag=-Copt-level=0",
                "--remote_executor=grpc://127.0.0.1:8098",
                "--remote_cache=grpc://10.0.0.1:8098",
                "--remote_cache=grpc://127.0.0.1:70000",
                "--repository_cache=/tmp/other",
                "--action_env=PATH=/tmp/evil",
                "--jobs=0",
            ):
                with self.subTest(bad_command=bad_command):
                    flags_file.write_text(json.dumps({"startup": [], "command": [bad_command]}))
                    with patch.dict(
                        os.environ,
                        {"_NUXIE_POOL_NESTED": "1", "NUXIE_BAZEL_MODAL_FLAGS_FILE": str(flags_file)},
                        clear=True,
                    ):
                        with self.assertRaisesRegex(ValueError, "disallowed nested Modal Bazel command flag"):
                            _load_nested_modal_flags()


class AndroidDistributionOverflowTests(unittest.TestCase):
    @staticmethod
    def _make_delivered_run(root, source_revision, source_date_epoch, *, platform="linux"):
        run_id = "11111111-2222-4333-8444-555555555555"
        run_dir = root / ".nuxie/homelab" / run_id
        products = run_dir / "products"
        products.mkdir(parents=True, exist_ok=True)
        outputs = {}
        archive_path = products / "NuxAndroid.zip"
        with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            for rel in ANDROID_PREBUILT_FILES:
                archive.writestr(rel, f"prebuilt-bytes-{rel}".encode("utf-8"))
        outputs["products/NuxAndroid.zip"] = digest(archive_path)
        for name in ANDROID_DISTRIBUTION_FILES:
            if name == "NuxAndroid.zip":
                continue
            payload = f"payload-for-{name}".encode("utf-8")
            path = products / name
            path.write_bytes(payload)
            outputs[f"products/{name}"] = digest(path)
        report = {
            "schema": "nuxie-android-distribution-result.v1",
            "runId": run_id,
            "exitCode": 0,
            "invocation": {
                "platform": platform,
                "sourceRevision": source_revision,
                "sourceDateEpoch": source_date_epoch,
                "ndkVersion": "29.0.14206865",
            },
            "hostAdmission": {"owner": "modal"},
            "outputs": outputs,
        }
        report_path = run_dir / "evidence/report.json"
        report_path.parent.mkdir(parents=True, exist_ok=True)
        report_path.write_text(json.dumps(report))
        return run_dir, report_path

    def test_android_distribution_returns_10_when_router_unavailable_or_declines(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            out = root / "out"
            ndk = root / "ndk"
            ndk.mkdir()
            rev = "a" * 40

            with patch("tools.bazel_runtime_build.pool_router", return_value=None), \
                    patch("tools.bazel_runtime_build.BazelRuntime") as mock_bazel:
                status = run_android_distribution(
                    repo_root=root, output_root=out, source_revision=rev,
                    source_date_epoch=1700000000, ndk_root=ndk,
                )
            self.assertEqual(status, ANDROID_DISTRIBUTION_FALLBACK_EXIT)
            mock_bazel.assert_not_called()

            declining_router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=lambda *args: None,
            )
            with patch("tools.bazel_runtime_build.pool_router", return_value=declining_router), \
                    patch("tools.bazel_runtime_build.BazelRuntime") as mock_bazel:
                status = run_android_distribution(
                    repo_root=root, output_root=out, source_revision=rev,
                    source_date_epoch=1700000000, ndk_root=ndk,
                )
            self.assertEqual(status, ANDROID_DISTRIBUTION_FALLBACK_EXIT)
            mock_bazel.assert_not_called()

    def test_android_distribution_verifies_and_atomically_publishes_verified_artifacts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            out = root / "out"
            stale_build = out / "build/stale"
            stale_build.mkdir(parents=True)
            (stale_build / "old.txt").write_text("stale")
            ndk = root / "ndk"
            ndk.mkdir()
            rev = "a" * 40
            epoch = 1700000000
            run_dir, report_path = self._make_delivered_run(root, rev, epoch)

            router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=lambda *args: (0, run_dir),
            )
            subproc_calls = []

            def fake_subproc(argv, **kwargs):
                subproc_calls.append(argv)
                return SimpleNamespace(returncode=0, stdout="ok\n", stderr="")

            with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                    patch("tools.bazel_runtime_build.subprocess.run", side_effect=fake_subproc):
                status = run_android_distribution(
                    repo_root=root, output_root=out, source_revision=rev,
                    source_date_epoch=epoch, ndk_root=ndk,
                )
            self.assertEqual(status, 0)
            self.assertFalse((out / "build/stale").exists())
            self.assertEqual(len(subproc_calls), 2)
            self.assertIn("verify", subproc_calls[0])
            self.assertIn("--cross-host-report", subproc_calls[0])
            self.assertIn(str(report_path), subproc_calls[0])
            verify_artifact_root = Path(
                subproc_calls[0][subproc_calls[0].index("--artifact-root") + 1]
            ).resolve()
            self.assertFalse(verify_artifact_root.is_relative_to((root / ".nuxie/homelab").resolve()))
            self.assertIn("release-notes", subproc_calls[1])
            for name in ANDROID_DISTRIBUTION_FILES:
                published = out / name
                self.assertEqual(published.read_bytes(), (run_dir / "products" / name).read_bytes())
                self.assertEqual(stat.S_IMODE(published.stat().st_mode), 0o644)
            # Materialized prebuilt tree, retained cross-host report, and BUILD_INPUTS.json.
            for rel in ANDROID_PREBUILT_FILES:
                prebuilt_file = out / "build/prebuilt" / rel
                self.assertTrue(prebuilt_file.is_file() and not prebuilt_file.is_symlink())
                self.assertEqual(prebuilt_file.read_bytes(), f"prebuilt-bytes-{rel}".encode("utf-8"))
                self.assertEqual(stat.S_IMODE(prebuilt_file.stat().st_mode), 0o644)
            retained_report = out / "build/cross-host-report.json"
            self.assertEqual(retained_report.read_bytes(), report_path.read_bytes())
            self.assertEqual(stat.S_IMODE(retained_report.stat().st_mode), 0o644)
            retained_inputs = out / "build/BUILD_INPUTS.json"
            self.assertEqual(
                retained_inputs.read_bytes(),
                (run_dir / "products/NuxAndroid-BUILD_INPUTS.json").read_bytes(),
            )
            self.assertEqual(stat.S_IMODE(retained_inputs.stat().st_mode), 0o644)
            # No leftover temp/backup files in output_root (only the 4 assets, build/, and publish lock).
            self.assertEqual(
                sorted(p.name for p in out.iterdir()),
                sorted([*ANDROID_DISTRIBUTION_FILES, "build", ".nux-capi-android.publish.lock"]),
            )

    def test_android_distribution_transactional_publication_locks_preserves_live_files_and_rolls_back(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            ndk = root / "ndk"
            ndk.mkdir()
            rev = "a" * 40
            epoch = 1700000000
            run_dir, _ = self._make_delivered_run(root, rev, epoch)
            router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=lambda *args: (0, run_dir),
            )
            ok_subproc = SimpleNamespace(returncode=0, stdout="ok\n", stderr="")

            # Case 1: A later destination path is a directory -> rejected before modifying earlier files.
            out_dir_clash = root / "out-dir-clash"
            out_dir_clash.mkdir()
            (out_dir_clash / "NuxAndroid.zip").write_bytes(b"original-zip")
            (out_dir_clash / "NuxAndroid-SIZE_REPORT.json").mkdir()
            with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                    patch("tools.bazel_runtime_build.subprocess.run", return_value=ok_subproc):
                with self.assertRaisesRegex(ValueError, "non-regular destination path"):
                    run_android_distribution(
                        repo_root=root, output_root=out_dir_clash, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )
            self.assertEqual((out_dir_clash / "NuxAndroid.zip").read_bytes(), b"original-zip")

            # Case 2: os.replace fails mid-promotion -> live unpromoted files were never deleted/moved,
            # and rollback atomically restores all 4 files and prior build/ tree with zero leftover temps.
            out_rollback = root / "out-rollback"
            (out_rollback / "build").mkdir(parents=True)
            (out_rollback / "build/prior.txt").write_bytes(b"prior-build")
            for name in ANDROID_DISTRIBUTION_FILES:
                (out_rollback / name).write_bytes(f"original-{name}".encode("utf-8"))

            real_replace = os.replace
            real_flock = fcntl.flock
            flock_ops = []
            live_intact_at_failure = []
            failed_once = False

            def tracked_flock(fd, op):
                flock_ops.append(op)
                return real_flock(fd, op)

            def flaky_replace(src, dst):
                nonlocal failed_once
                if Path(dst) == out_rollback / "NuxAndroid-BUILD_INPUTS.json" and not failed_once:
                    failed_once = True
                    # Unpromoted live files must still exist intact at their live paths!
                    live_intact_at_failure.append(
                        (out_rollback / "NuxAndroid-BUILD_INPUTS.json").read_bytes()
                    )
                    live_intact_at_failure.append(
                        (out_rollback / "NuxAndroid-SIZE_REPORT.json").read_bytes()
                    )
                    raise OSError("simulated mid-commit replace failure")
                return real_replace(src, dst)

            with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                    patch("tools.bazel_runtime_build.subprocess.run", return_value=ok_subproc), \
                    patch("tools.bazel_runtime_build.fcntl.flock", side_effect=tracked_flock), \
                    patch("tools.bazel_runtime_build.os.replace", side_effect=flaky_replace):
                with self.assertRaisesRegex(OSError, "simulated mid-commit replace failure"):
                    run_android_distribution(
                        repo_root=root, output_root=out_rollback, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )
            self.assertEqual(flock_ops, [fcntl.LOCK_EX, fcntl.LOCK_UN])
            self.assertEqual(
                live_intact_at_failure,
                [b"original-NuxAndroid-BUILD_INPUTS.json", b"original-NuxAndroid-SIZE_REPORT.json"],
            )
            for name in ANDROID_DISTRIBUTION_FILES:
                self.assertEqual((out_rollback / name).read_bytes(), f"original-{name}".encode("utf-8"))
            self.assertEqual((out_rollback / "build/prior.txt").read_bytes(), b"prior-build")
            self.assertEqual(
                sorted(p.name for p in out_rollback.iterdir()),
                sorted([*ANDROID_DISTRIBUTION_FILES, "build", ".nux-capi-android.publish.lock"]),
            )

            # Case 3: Holding the exclusive lock serializes a concurrent publication cleanly.
            out_locked = root / "out-locked"
            out_locked.mkdir()
            lock_path = out_locked / ".nux-capi-android.publish.lock"
            lock_fd = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o644)
            fcntl.flock(lock_fd, fcntl.LOCK_EX)
            finished = threading.Event()
            worker_error = []

            def run_worker():
                try:
                    with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                            patch("tools.bazel_runtime_build.subprocess.run", return_value=ok_subproc):
                        run_android_distribution(
                            repo_root=root, output_root=out_locked, source_revision=rev,
                            source_date_epoch=epoch, ndk_root=ndk,
                        )
                except BaseException as error:
                    worker_error.append(error)
                finally:
                    finished.set()

            thread = threading.Thread(target=run_worker)
            thread.start()
            self.assertFalse(finished.wait(timeout=0.15))
            fcntl.flock(lock_fd, fcntl.LOCK_UN)
            os.close(lock_fd)
            thread.join(timeout=5.0)
            self.assertTrue(finished.is_set())
            self.assertEqual(worker_error, [])
            for name in ANDROID_DISTRIBUTION_FILES:
                self.assertTrue((out_locked / name).is_file())

    def test_android_distribution_fails_closed_on_remote_error_or_tampered_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            out = root / "out"
            ndk = root / "ndk"
            ndk.mkdir()
            rev = "a" * 40
            epoch = 1700000000

            # Non-zero remote exit code fails closed (never falls back with 10).
            failing_router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=lambda *args: (2, root / ".nuxie/homelab/run-fail"),
            )
            with patch("tools.bazel_runtime_build.pool_router", return_value=failing_router):
                with self.assertRaisesRegex(ValueError, "failed with exit code 2"):
                    run_android_distribution(
                        repo_root=root, output_root=out, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )

            # Tampered artifact SHA-256 fails closed before caller-side verify or publish.
            run_dir, _ = self._make_delivered_run(root, rev, epoch)
            (run_dir / "products/NuxAndroid.zip").write_bytes(b"tampered")
            tampered_router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=lambda *args: (0, run_dir),
            )
            with patch("tools.bazel_runtime_build.pool_router", return_value=tampered_router):
                with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                    run_android_distribution(
                        repo_root=root, output_root=out, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )
            self.assertFalse((out / "NuxAndroid.zip").exists())

    def test_android_distribution_passes_local_command_and_handles_local_first_outcome(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            out = root / "out"
            (out / "build").mkdir(parents=True)
            (out / "build/cross-host-report.json").write_text('{"stale": true}')
            (out / "NuxAndroid.zip").write_bytes(b"prior-live-zip")
            ndk = root / "ndk"
            ndk.mkdir()
            rev = "a" * 40
            epoch = 1700000000
            seen = []
            live_untouched_during_local_run = []

            def populate_local_stage(stage_dir):
                archive_path = stage_dir / "NuxAndroid.zip"
                with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
                    for rel in ANDROID_PREBUILT_FILES:
                        archive.writestr(rel, f"local-prebuilt-{rel}".encode("utf-8"))
                for name in ANDROID_DISTRIBUTION_FILES:
                    if name == "NuxAndroid.zip":
                        continue
                    (stage_dir / name).write_bytes(f"local-payload-{name}".encode("utf-8"))

            def local_first_ok(repo_root, source_revision, source_date_epoch, *, local_command=None):
                seen.append((repo_root, source_revision, source_date_epoch, local_command))
                live_untouched_during_local_run.append((out / "NuxAndroid.zip").read_bytes())
                populate_local_stage(Path(local_command[-1]))
                return (0, None)

            ok_router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=local_first_ok,
            )
            with patch("tools.bazel_runtime_build.pool_router", return_value=ok_router), \
                    patch("tools.bazel_runtime_build.subprocess.run") as mock_subproc:
                status = run_android_distribution(
                    repo_root=root, output_root=out, source_revision=rev,
                    source_date_epoch=epoch, ndk_root=ndk,
                )
            self.assertEqual(status, 0)
            mock_subproc.assert_not_called()
            self.assertEqual(live_untouched_during_local_run, [b"prior-live-zip"])
            self.assertEqual(len(seen), 1)
            seen_repo, seen_rev, seen_epoch, seen_cmd = seen[0]
            self.assertEqual((seen_repo, seen_rev, seen_epoch), (root, rev, epoch))
            stage_arg = Path(seen_cmd[-1])
            self.assertEqual(stage_arg.parent, out)
            self.assertTrue(stage_arg.name.startswith(".local-dist-stage-"))
            self.assertFalse(stage_arg.exists())
            self.assertEqual(
                seen_cmd[:-1],
                [
                    "/usr/bin/env",
                    f"ANDROID_NDK_HOME={ndk}",
                    f"ANDROID_NDK_ROOT={ndk}",
                    "/bin/bash",
                    str(root / "tools/build-nux-capi-android.sh"),
                    "--expect-source-revision",
                    rev,
                    "--expect-source-date-epoch",
                    str(epoch),
                ],
            )
            # Promoted atomically via _publish_android_distribution_transaction without stale cross-host report.
            self.assertFalse((out / "build/cross-host-report.json").exists())
            for rel in ANDROID_PREBUILT_FILES:
                self.assertEqual((out / "build/prebuilt" / rel).read_bytes(), f"local-prebuilt-{rel}".encode("utf-8"))
            self.assertEqual(
                (out / "build/BUILD_INPUTS.json").read_bytes(),
                b"local-payload-NuxAndroid-BUILD_INPUTS.json",
            )
            self.assertEqual(
                sorted(p.name for p in out.iterdir()),
                sorted([*ANDROID_DISTRIBUTION_FILES, "build", ".nux-capi-android.publish.lock"]),
            )

            # Local-first promotion is serialized by _exclusive_publish_lock(output_root).
            lock_path = out / ".nux-capi-android.publish.lock"
            lock_fd = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o644)
            fcntl.flock(lock_fd, fcntl.LOCK_EX)
            finished = threading.Event()
            worker_error = []

            def run_local_worker():
                try:
                    with patch("tools.bazel_runtime_build.pool_router", return_value=ok_router):
                        run_android_distribution(
                            repo_root=root, output_root=out, source_revision=rev,
                            source_date_epoch=epoch, ndk_root=ndk,
                        )
                except BaseException as error:
                    worker_error.append(error)
                finally:
                    finished.set()

            thread = threading.Thread(target=run_local_worker)
            thread.start()
            self.assertFalse(finished.wait(timeout=0.15))
            fcntl.flock(lock_fd, fcntl.LOCK_UN)
            os.close(lock_fd)
            thread.join(timeout=5.0)
            self.assertTrue(finished.is_set())
            self.assertEqual(worker_error, [])

            # Non-zero exit from local-first execution fails closed and cleans staging dir.
            fail_router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=lambda r, s, e, local_command=None: (3, None),
            )
            with patch("tools.bazel_runtime_build.pool_router", return_value=fail_router):
                with self.assertRaisesRegex(ValueError, "local-first Android distribution failed with exit code 3"):
                    run_android_distribution(
                        repo_root=root, output_root=out, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )
            self.assertEqual(
                sorted(p.name for p in out.iterdir()),
                sorted([*ANDROID_DISTRIBUTION_FILES, "build", ".nux-capi-android.publish.lock"]),
            )

            # Older 3-argument router signature (no local_command param) still works cleanly.
            legacy_seen = []

            def legacy_router_fn(repo_root, source_revision, source_date_epoch):
                legacy_seen.append((repo_root, source_revision, source_date_epoch))
                return None

            legacy_router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=legacy_router_fn,
            )
            with patch("tools.bazel_runtime_build.pool_router", return_value=legacy_router):
                status = run_android_distribution(
                    repo_root=root, output_root=out, source_revision=rev,
                    source_date_epoch=epoch, ndk_root=ndk,
                )
            self.assertEqual(status, ANDROID_DISTRIBUTION_FALLBACK_EXIT)
            self.assertEqual(legacy_seen, [(root, rev, epoch)])

    def test_android_distribution_rollback_retains_unrestored_backups_and_preserves_permissions(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            ndk = root / "ndk"
            ndk.mkdir()
            rev = "a" * 40
            epoch = 1700000000
            run_dir, _ = self._make_delivered_run(root, rev, epoch)
            router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=lambda *args: (0, run_dir),
            )
            ok_subproc = SimpleNamespace(returncode=0, stdout="ok\n", stderr="")

            # Case 1: Mid-commit build rename fails AND restoring one asset backup fails ->
            # remaining 3 assets + build/ still restore (preserving 0o600 permissions!), and
            # the failed asset's backup file is RETAINED on disk (also 0o600) instead of deleted.
            out = root / "out-partial-rollback"
            (out / "build").mkdir(parents=True)
            (out / "build/prior.txt").write_bytes(b"prior-build")
            for name in ANDROID_DISTRIBUTION_FILES:
                path = out / name
                path.write_bytes(f"original-{name}".encode("utf-8"))
                if name in ("NuxAndroid.zip", "NuxAndroid-BUILD_INPUTS.json"):
                    os.chmod(path, 0o600)

            real_rename = os.rename
            real_replace = os.replace
            failed_build_once = False

            def failing_build_rename(src, dst):
                nonlocal failed_build_once
                if Path(dst) == out / "build" and ".build-staged-" in Path(src).name and not failed_build_once:
                    failed_build_once = True
                    raise OSError("simulated build swap failure")
                return real_rename(src, dst)

            def failing_one_restore(src, dst):
                if (
                    Path(dst) == out / "NuxAndroid-BUILD_INPUTS.json"
                    and ".backup-" in Path(src).name
                ):
                    raise OSError("simulated rollback restore failure")
                return real_replace(src, dst)

            with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                    patch("tools.bazel_runtime_build.subprocess.run", return_value=ok_subproc), \
                    patch("tools.bazel_runtime_build.os.rename", side_effect=failing_build_rename), \
                    patch("tools.bazel_runtime_build.os.replace", side_effect=failing_one_restore):
                with self.assertRaises(OSError) as exc_ctx:
                    run_android_distribution(
                        repo_root=root, output_root=out, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )

            # build/ and the other 3 assets were restored; 0o600 mode on NuxAndroid.zip preserved.
            self.assertEqual((out / "build/prior.txt").read_bytes(), b"prior-build")
            self.assertEqual((out / "NuxAndroid.zip").read_bytes(), b"original-NuxAndroid.zip")
            self.assertEqual(stat.S_IMODE((out / "NuxAndroid.zip").stat().st_mode), 0o600)
            self.assertEqual((out / "NuxAndroid.json").read_bytes(), b"original-NuxAndroid.json")
            self.assertEqual(
                (out / "NuxAndroid-SIZE_REPORT.json").read_bytes(),
                b"original-NuxAndroid-SIZE_REPORT.json",
            )
            # Failed rollback backup is retained on disk with original content and 0o600 mode,
            # and reported in the raised exception message!
            retained = list(out.glob(".NuxAndroid-BUILD_INPUTS.json.backup-*"))
            self.assertEqual(len(retained), 1)
            self.assertEqual(retained[0].read_bytes(), b"original-NuxAndroid-BUILD_INPUTS.json")
            self.assertEqual(stat.S_IMODE(retained[0].stat().st_mode), 0o600)
            self.assertIn("simulated build swap failure", str(exc_ctx.exception))
            self.assertIn("incomplete rollback", str(exc_ctx.exception))
            self.assertIn(str(retained[0]), str(exc_ctx.exception))

            # Case 2: Rollback of build/ itself fails -> all 4 assets still restore and .build.backup-* is retained.
            out_build = root / "out-build-rollback-retained"
            (out_build / "build").mkdir(parents=True)
            (out_build / "build/prior.txt").write_bytes(b"prior-build-2")
            for name in ANDROID_DISTRIBUTION_FILES:
                (out_build / name).write_bytes(f"original2-{name}".encode("utf-8"))

            def failing_build_swap_and_restore(src, dst):
                src_name = Path(src).name
                if Path(dst) == out_build / "build" and (".build-staged-" in src_name or ".build.backup-" in src_name):
                    raise OSError("simulated build swap/restore failure")
                return real_rename(src, dst)

            with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                    patch("tools.bazel_runtime_build.subprocess.run", return_value=ok_subproc), \
                    patch("tools.bazel_runtime_build.os.rename", side_effect=failing_build_swap_and_restore):
                with self.assertRaises(OSError) as build_exc_ctx:
                    run_android_distribution(
                        repo_root=root, output_root=out_build, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )
            for name in ANDROID_DISTRIBUTION_FILES:
                self.assertEqual((out_build / name).read_bytes(), f"original2-{name}".encode("utf-8"))
            retained_builds = list(out_build.glob(".build.backup-*"))
            self.assertEqual(len(retained_builds), 1)
            self.assertEqual((retained_builds[0] / "prior.txt").read_bytes(), b"prior-build-2")
            self.assertIn("simulated build swap/restore failure", str(build_exc_ctx.exception))
            self.assertIn("incomplete rollback", str(build_exc_ctx.exception))
            self.assertIn(str(retained_builds[0]), str(build_exc_ctx.exception))

    def test_android_distribution_rejects_special_files_and_replays_deferred_sigterm_after_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            ndk = root / "ndk"
            ndk.mkdir()
            rev = "a" * 40
            epoch = 1700000000
            run_dir, _ = self._make_delivered_run(root, rev, epoch)
            router = SimpleNamespace(
                runtime_android_distribution_supported=1,
                android_distribution=lambda *args: (0, run_dir),
            )
            ok_subproc = SimpleNamespace(returncode=0, stdout="ok\n", stderr="")

            # Special files (FIFOs) at asset, build/, or lock paths are rejected before opening.
            for rel, pattern in (
                ("NuxAndroid.zip", "non-regular destination path"),
                ("build", "non-directory build path"),
                (".nux-capi-android.publish.lock", "publish lock path must be an ordinary file"),
            ):
                with self.subTest(fifo=rel):
                    out_fifo = root / f"out-fifo-{rel.replace('.', '_')}"
                    out_fifo.mkdir()
                    os.mkfifo(out_fifo / rel)
                    with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                            patch("tools.bazel_runtime_build.subprocess.run", return_value=ok_subproc):
                        with self.assertRaisesRegex(ValueError, pattern):
                            run_android_distribution(
                                repo_root=root, output_root=out_fifo, source_revision=rev,
                                source_date_epoch=epoch, ndk_root=ndk,
                            )

            # Upfront receipt isolation rejects output_root overlapping .nuxie / .nuxie/homelab before router dispatch,
            # including uppercase APFS aliases on macOS even when .nuxie does not exist yet.
            fresh_repo = root / "fresh-repo"
            fresh_repo.mkdir()
            for repo_candidate, bad_out in (
                (root, root / ".nuxie"),
                (root, root / ".nuxie/homelab"),
                (root, root / ".nuxie/homelab/nested-out"),
                (root, run_dir / "products"),
                (root, root.parent),
            ):
                with self.subTest(bad_out=str(bad_out)):
                    with patch("tools.bazel_runtime_build.pool_router") as mock_router:
                        with self.assertRaisesRegex(ValueError, "must be separate from trusted homelab receipts"):
                            run_android_distribution(
                                repo_root=repo_candidate, output_root=bad_out, source_revision=rev,
                                source_date_epoch=epoch, ndk_root=ndk,
                            )
                        mock_router.assert_not_called()

            with patch("tools.bazel_runtime_build.sys.platform", "darwin"), \
                    patch("tools.bazel_runtime_build.pool_router") as mock_router:
                with self.assertRaisesRegex(ValueError, "must be separate from trusted homelab receipts"):
                    run_android_distribution(
                        repo_root=fresh_repo,
                        output_root=fresh_repo / ".NUXIE/homelab/out",
                        source_revision=rev,
                        source_date_epoch=epoch,
                        ndk_root=ndk,
                    )
                mock_router.assert_not_called()

            # Publish lock wait remains interruptible by SIGTERM/SIGINT (signals are NOT deferred while waiting on flock).
            out_lock_sig = root / "out-lock-interruptible"
            out_lock_sig.mkdir()
            lock_sig_received = []
            real_flock = fcntl.flock

            def sigterm_during_flock(fd, op):
                if op == fcntl.LOCK_EX:
                    os.kill(os.getpid(), signal.SIGTERM)
                    if not lock_sig_received:
                        raise AssertionError("SIGTERM was unexpectedly deferred while waiting on publish lock")
                    raise KeyboardInterrupt("interrupted during lock wait")
                return real_flock(fd, op)

            previous_sigterm = signal.getsignal(signal.SIGTERM)
            signal.signal(signal.SIGTERM, lambda signum, _frame: lock_sig_received.append(signum))
            try:
                with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                        patch("tools.bazel_runtime_build.subprocess.run", return_value=ok_subproc), \
                        patch("tools.bazel_runtime_build.fcntl.flock", side_effect=sigterm_during_flock):
                    with self.assertRaisesRegex(KeyboardInterrupt, "interrupted during lock wait"):
                        run_android_distribution(
                            repo_root=root, output_root=out_lock_sig, source_revision=rev,
                            source_date_epoch=epoch, ndk_root=ndk,
                        )
            finally:
                signal.signal(signal.SIGTERM, previous_sigterm)
            self.assertEqual(lock_sig_received, [signal.SIGTERM])

            # Deferred SIGTERM arriving mid-promotion is replayed ONLY AFTER both inner backup cleanup
            # and outer staging cleanup (verify_tmp on pooled path, .local-dist-stage-* on local-first path).
            out_sig = root / "out-sigterm"
            (out_sig / "build").mkdir(parents=True)
            (out_sig / "build/old.txt").write_bytes(b"old")
            for name in ANDROID_DISTRIBUTION_FILES:
                (out_sig / name).write_bytes(f"old-{name}".encode("utf-8"))

            sigterm_snapshots = []
            verify_dirs_created = []
            verify_exists_at_sigterm = []
            previous_sigterm = signal.getsignal(signal.SIGTERM)
            real_mkdtemp = tempfile.mkdtemp

            def tracked_mkdtemp(*args, **kwargs):
                created = real_mkdtemp(*args, **kwargs)
                if kwargs.get("prefix") == "nuxie-android-verify-":
                    verify_dirs_created.append(Path(created))
                return created

            def capture_sigterm(signum, _frame):
                sigterm_snapshots.append(sorted(p.name for p in out_sig.iterdir()))
                verify_exists_at_sigterm.append(any(p.exists() for p in verify_dirs_created))

            real_replace = os.replace
            sent_signal = False

            def trigger_sigterm_mid_promotion(src, dst):
                nonlocal sent_signal
                result = real_replace(src, dst)
                if Path(dst) == out_sig / "NuxAndroid.json" and not sent_signal:
                    sent_signal = True
                    os.kill(os.getpid(), signal.SIGTERM)
                return result

            signal.signal(signal.SIGTERM, capture_sigterm)
            try:
                with patch("tools.bazel_runtime_build.pool_router", return_value=router), \
                        patch("tools.bazel_runtime_build.subprocess.run", return_value=ok_subproc), \
                        patch("tools.bazel_runtime_build.tempfile.mkdtemp", side_effect=tracked_mkdtemp), \
                        patch("tools.bazel_runtime_build.os.replace", side_effect=trigger_sigterm_mid_promotion):
                    status = run_android_distribution(
                        repo_root=root, output_root=out_sig, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )
            finally:
                signal.signal(signal.SIGTERM, previous_sigterm)

            self.assertEqual(status, 0)
            self.assertEqual(len(verify_dirs_created), 1)
            self.assertEqual(len(sigterm_snapshots), 1)
            self.assertEqual(verify_exists_at_sigterm, [False])
            self.assertEqual(
                sigterm_snapshots[0],
                sorted([*ANDROID_DISTRIBUTION_FILES, "build", ".nux-capi-android.publish.lock"]),
            )

            # Same guarantee on local-first path: .local-dist-stage-* is deleted BEFORE SIGTERM replay!
            out_local_sig = root / "out-local-sigterm"
            out_local_sig.mkdir()
            local_sig_snapshots = []
            local_sent = False

            def local_stage_router(repo_root_arg, rev_arg, epoch_arg, *, local_command=None):
                stage_dir = Path(local_command[-1])
                archive_path = stage_dir / "NuxAndroid.zip"
                with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
                    for rel in ANDROID_PREBUILT_FILES:
                        archive.writestr(rel, f"local-{rel}".encode("utf-8"))
                for name in ANDROID_DISTRIBUTION_FILES:
                    if name != "NuxAndroid.zip":
                        (stage_dir / name).write_bytes(f"local-{name}".encode("utf-8"))
                return (0, None)

            def capture_local_sigterm(signum, _frame):
                local_sig_snapshots.append(sorted(p.name for p in out_local_sig.iterdir()))

            def trigger_local_sigterm(src, dst):
                nonlocal local_sent
                result = real_replace(src, dst)
                if Path(dst) == out_local_sig / "NuxAndroid.json" and not local_sent:
                    local_sent = True
                    os.kill(os.getpid(), signal.SIGTERM)
                return result

            signal.signal(signal.SIGTERM, capture_local_sigterm)
            try:
                local_router = SimpleNamespace(
                    runtime_android_distribution_supported=1,
                    android_distribution=local_stage_router,
                )
                with patch("tools.bazel_runtime_build.pool_router", return_value=local_router), \
                        patch("tools.bazel_runtime_build.os.replace", side_effect=trigger_local_sigterm):
                    status = run_android_distribution(
                        repo_root=root, output_root=out_local_sig, source_revision=rev,
                        source_date_epoch=epoch, ndk_root=ndk,
                    )
            finally:
                signal.signal(signal.SIGTERM, previous_sigterm)

            self.assertEqual(status, 0)
            self.assertEqual(len(local_sig_snapshots), 1)
            self.assertEqual(
                local_sig_snapshots[0],
                sorted([*ANDROID_DISTRIBUTION_FILES, "build", ".nux-capi-android.publish.lock"]),
            )

    def test_build_nux_capi_android_expect_source_revision_and_epoch_flags(self):
        script_src = Path(__file__).resolve().parent / "build-nux-capi-android.sh"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            repo = root / "repo"
            (repo / "tools").mkdir(parents=True)
            script = repo / "tools/build-nux-capi-android.sh"
            shutil.copy2(script_src, script)
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.email", "test@example.com"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.name", "Test"], cwd=repo, check=True)
            subprocess.run(["git", "add", "tools/build-nux-capi-android.sh"], cwd=repo, check=True)
            subprocess.run(["git", "commit", "-q", "-m", "init"], cwd=repo, check=True)
            head = subprocess.check_output(["git", "rev-parse", "--verify", "HEAD"], cwd=repo, text=True).strip()
            epoch = subprocess.check_output(["git", "show", "-s", "--format=%ct", "HEAD"], cwd=repo, text=True).strip()
            out = root / "out"

            # Mismatched expected source revision fails closed with exit 4.
            wrong_rev = "0" * 40 if head != "0" * 40 else "1" * 40
            res_rev = subprocess.run(
                ["/bin/bash", str(script), "--expect-source-revision", wrong_rev, "--expect-source-date-epoch", epoch, str(out)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(res_rev.returncode, 4)
            self.assertIn("HEAD source revision changed", res_rev.stderr)

            # Mismatched expected source date epoch fails closed with exit 4.
            wrong_epoch = str(int(epoch) + 1)
            res_epoch = subprocess.run(
                ["/bin/bash", str(script), "--expect-source-revision", head, "--expect-source-date-epoch", wrong_epoch, str(out)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(res_epoch.returncode, 4)
            self.assertIn("HEAD source date epoch changed", res_epoch.stderr)

            # Malformed expected revision fails with exit 3.
            res_bad = subprocess.run(
                ["/bin/bash", str(script), "--expect-source-revision", "not-a-sha", str(out)],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(res_bad.returncode, 3)

            # Mutually exclusive with --nested-source-*.
            nested_env = dict(os.environ, _NUXIE_POOL_NESTED="1")
            res_mix = subprocess.run(
                [
                    "/bin/bash", str(script),
                    "--nested-source-revision", head,
                    "--nested-source-date-epoch", epoch,
                    "--expect-source-revision", head,
                    str(out),
                ],
                env=nested_env, capture_output=True, text=True, check=False,
            )
            self.assertEqual(res_mix.returncode, 2)

    def test_android_prebuilt_extraction_matches_contract_zip_writer(self):
        from tools import android_runtime_contract
        from tools.bazel_runtime_build import _materialize_prebuilt_from_zip

        self.assertEqual(
            ANDROID_PREBUILT_FILES,
            android_runtime_contract.EXPECTED_FILES,
        )
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source_tree = root / "src"
            for rel in android_runtime_contract.EXPECTED_FILES:
                target = source_tree / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(f"payload:{rel}\n".encode("utf-8"))
            archive = root / "NuxAndroid.zip"
            android_runtime_contract.create_deterministic_zip(source_tree, archive)
            extracted = root / "extracted"
            _materialize_prebuilt_from_zip(archive, extracted)
            for rel in android_runtime_contract.EXPECTED_FILES:
                self.assertEqual(
                    (extracted / rel).read_bytes(),
                    f"payload:{rel}\n".encode("utf-8"),
                )

    def test_apple_build_reuses_single_runtime_session_and_sets_provenance(self):
        from tools.bazel_runtime_build import APPLE_LABEL, run_apple_build

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            compiler = root / "toolchain/bin/rustc"
            compiler.parent.mkdir(parents=True)
            compiler.write_text("#!/bin/sh\n")
            compiler.chmod(0o755)
            objcopy = root / "toolchain/lib/rustlib/aarch64-apple-darwin/bin/llvm-objcopy"
            objcopy.parent.mkdir(parents=True)
            objcopy.write_text("#!/bin/sh\n")
            objcopy.chmod(0o755)
            strip_tool = root / "tools/strip"
            strip_tool.parent.mkdir(parents=True)
            strip_tool.write_bytes(b"strip-bin")

            class FakeAppleRuntime:
                def __init__(self):
                    self.toolchain_calls = []
                    self.evidence_calls = []
                    self.build_calls = []

                def toolchain(self, label, target, **versions):
                    self.toolchain_calls.append((label, target, versions))
                    return (
                        compiler.parent.parent,
                        compiler,
                        "rustc 1.94.1 (hash) host: aarch64-apple-darwin",
                    )

                def evidence(self, label, targets, packaging_inputs, **versions):
                    self.evidence_calls.append((label, tuple(targets), versions))
                    return {
                        "bazel": "bazel 9.3.0",
                        "rustc": "rustc 1.94.1 (hash) host: aarch64-apple-darwin",
                        "platforms": {t: f"//bazel/platforms:{t}" for t in targets},
                        "rustLibraries": {t: "a" * 64 for t in targets},
                        "toolBinaries": {"bazel-server": "b" * 64},
                        "files": [{"kind": "bazel-input", "path": "Cargo.toml", "sha256": "c" * 64}],
                        "packages": [],
                    }

                def build(self, label, target, output, **versions):
                    self.build_calls.append((
                        label,
                        target,
                        Path(output),
                        os.environ.get("NUX_RUNTIME_BUILD_INPUTS_HASH"),
                        os.environ.get("NUX_RUNTIME_CONTRACT_FINGERPRINT"),
                        os.environ.get("NUX_RUNTIME_SOURCE_REVISION"),
                        os.environ.get("NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE"),
                    ))
                    Path(output).parent.mkdir(parents=True, exist_ok=True)
                    Path(output).write_bytes(f"lib:{target}".encode())

            fake = FakeAppleRuntime()
            manifest_out = root / "out/BUILD_INPUTS.json"
            objcopy_out = root / "out/toolchain/llvm-objcopy"
            slice_a = root / "out/stripped/aarch64-apple-ios-sim/libnux.a"
            with patch("tools.apple_runtime_input_digest.luau_bytecode_version_bounds", return_value=(3, 11)):
                summary = run_apple_build(
                    repo_root=root,
                    label=APPLE_LABEL,
                    objcopy_output=objcopy_out,
                    manifest_output=manifest_out,
                    build_profile="release-apple",
                    rust_toolchain="1.94.1",
                    xcode_version="16.2",
                    xcode_build="16C5032a",
                    iphoneos_sdk="18.2 (22C146)",
                    iphonesimulator_sdk="18.2 (22C146)",
                    macos_sdk="15.2 (24C94)",
                    minimum_ios_version="15.0",
                    minimum_macos_version="12.0",
                    tools=[f"strip={strip_tool}"],
                    contract_fingerprint="d" * 64,
                    source_revision="e" * 40,
                    slices=[f"aarch64-apple-ios-sim={slice_a}"],
                    runtime=fake,
                )

            self.assertEqual(summary["objcopy"], str(objcopy_out.absolute()))
            self.assertEqual(len(summary["buildInputsHash"]), 64)
            self.assertTrue(manifest_out.is_file())
            self.assertEqual(len(fake.toolchain_calls), 1)
            self.assertEqual(len(fake.evidence_calls), 1)
            self.assertEqual(len(fake.build_calls), 1)
            self.assertEqual(fake.build_calls[0][1], "aarch64-apple-ios-sim")
            self.assertEqual(fake.build_calls[0][3], summary["buildInputsHash"])
            self.assertEqual(fake.build_calls[0][4], "d" * 64)
            self.assertEqual(fake.build_calls[0][5], "e" * 40)
            self.assertEqual(fake.build_calls[0][6], "nux-apple-product-extension")
            self.assertNotIn("NUX_RUNTIME_BUILD_INPUTS_HASH", os.environ)

    def test_toolchain_caches_host_tools_and_target_queries(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            compiler = root / "downloaded/host_tools/bin/rustc"
            compiler.parent.mkdir(parents=True)
            compiler.write_text("#!/bin/sh\n")
            runtime = object.__new__(BazelRuntime)
            runtime.root = root
            runtime.execroot = root
            runtime.external_root = root / "downloaded"
            calls = []

            def fake_run(command, *args, **kwargs):
                calls.append((command, args))
                if command == "aquery":
                    target = next(a.split(":")[-1] for a in args if a.startswith("--platforms="))
                    return (
                        '{"actions":[{"arguments":["wrapper","--",'
                        f'"external/nux_immediate_abort_macos_aarch64/rust_toolchain_{target}/bin/rustc"'
                        ']}]}'
                    )
                if command == "cquery":
                    return "external/host_tools/bin/rustc\n"
                raise AssertionError(f"unexpected call: {command} {args}")

            runtime.run = fake_run
            with patch.object(
                BazelRuntime,
                "options",
                side_effect=lambda target, **_: [f"--platforms=//bazel/platforms:{target}"],
            ), patch(
                "tools.bazel_runtime_build.subprocess.check_output",
                return_value="rustc 1.94.1 selected host: aarch64-apple-darwin\n",
            ):
                runtime.toolchain("//a:b", "aarch64-apple-ios")
                runtime.toolchain("//a:b", "aarch64-apple-ios")
                runtime.toolchain("//a:b", "aarch64-apple-ios-sim")

            aquery_calls = [c for c in calls if c[0] == "aquery"]
            cquery_calls = [c for c in calls if c[0] == "cquery"]
            self.assertEqual(len(aquery_calls), 2)
            self.assertEqual(len(cquery_calls), 1)


if __name__ == "__main__":
    unittest.main()
