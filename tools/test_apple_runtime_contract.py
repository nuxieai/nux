from __future__ import annotations

import hashlib
import json
import os
import tempfile
import unittest
from pathlib import Path

from tools.apple_runtime_contract import ContractError
from tools.apple_runtime_contract import luau_bytecode_version_bounds
from tools.apple_runtime_contract import qualify_release_metadata
from tools.apple_runtime_contract import validate_build_inputs
from tools.apple_runtime_contract import validate_distribution_metadata
from tools.apple_runtime_contract import validate_header_symbol_partitions
from tools.apple_runtime_contract import validate_layout_oracle
from tools.apple_runtime_contract import validate_simulator_only_metadata
from tools.apple_runtime_contract import validate_size_report
from tools.apple_runtime_contract import validate_slice_provenance
from tools.apple_runtime_contract import validate_symbol_partitions


APPLE_TARGETS = sorted(
    {
        "aarch64-apple-darwin",
        "aarch64-apple-ios",
        "aarch64-apple-ios-sim",
        "x86_64-apple-darwin",
        "x86_64-apple-ios",
    }
)
IOS_TARGETS = sorted(
    {"aarch64-apple-ios", "aarch64-apple-ios-sim", "x86_64-apple-ios"}
)


def valid_build_inputs() -> tuple[dict[str, object], bytes, str]:
    document = {
        "configuration": {
            "buildEnvironment": {},
            "buildProfile": "release-apple",
            "buildSystem": "bazel", "bazel": "bazel 9.3.0",
            "bazelTarget": "//crates/nux-apple-product-extension:nux-apple-product-extension__apple__staticlib",
            "bazelPlatforms": {target: f"//bazel/platforms:{target}" for target in APPLE_TARGETS},
            "minimumIOSVersion": "15.0",
            "minimumMacOSVersion": "12.0",
            "rustToolchain": "1.94.1",
            "rustc": "rustc 1.94.1 (abc) host: aarch64-apple-darwin",
            "rustLibraries": {"aarch64-apple-ios": "1" * 64},
            "toolBinaries": {"bazel-launcher": "e" * 64, "rustc": "f" * 64},
            "sdk": {
                "iphoneOS": "26.2 (23C53)",
                "iphoneSimulator": "26.2 (23C53)",
                "macOS": "26.2 (25C56)",
            },
            "xcode": {"build": "17C52", "version": "26.2"},
        },
        "features": ["apple-runtime"],
        "files": [
            {"kind": "bazel-input", "path": "Cargo.lock", "sha256": "a" * 64},
            {
                "kind": "bazel-input",
                "path": "crates/nux-luau-vm/src/bytecode/mod.rs",
                "sha256": "b" * 64,
            },
        ],
        "packages": [
            {
                "checksum": None,
                "lockEntryHash": None,
                "manifestPath": "crates/nux-apple-product-extension/Cargo.toml",
                "name": "nux-apple-product-extension",
                "resolvedSourceHash": None,
                "source": None,
                "targets": {target: ["apple-runtime"] for target in APPLE_TARGETS},
                "version": "0.11.0",
            },
            {
                "checksum": None,
                "lockEntryHash": None,
                "manifestPath": "crates/nux-capi/Cargo.toml",
                "name": "nux-capi",
                "resolvedSourceHash": None,
                "source": None,
                "targets": {
                    target: ["apple-metal", "scripting"] for target in APPLE_TARGETS
                },
                "version": "0.11.0",
            },
            {
                "checksum": None,
                "lockEntryHash": None,
                "manifestPath": "crates/nux-project-data/Cargo.toml",
                "name": "nux-project-data",
                "resolvedSourceHash": None,
                "source": None,
                "targets": {target: [] for target in APPLE_TARGETS},
                "version": "0.11.0",
            },
        ],
        "luauBytecodeVersionMin": luau_bytecode_version_bounds()[0],
        "luauBytecodeVersionMax": luau_bytecode_version_bounds()[1],
        "rootPackage": "nux-apple-product-extension",
        "schemaVersion": 3,
        "targets": APPLE_TARGETS,
    }
    encoded = (json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n").encode()
    return document, encoded, hashlib.sha256(encoded).hexdigest()


def valid_distribution_metadata() -> dict[str, object]:
    revision = "a" * 40
    luau_min, luau_max = luau_bytecode_version_bounds()
    return {
        "schemaVersion": 7,
        "runtimeVersion": "0.11.0",
        "buildSourceRevision": revision,
        "releaseRevision": revision,
        "runtimeIdentity": f"0.11.0@{revision}",
        "contractFingerprint": "b" * 64,
        "buildInputsHash": "c" * 64,
        "luauBytecodeVersionMin": luau_min,
        "luauBytecodeVersionMax": luau_max,
        "artifacts": [
            {
                "kind": "full-apple",
                "archiveName": "Nux.xcframework.zip",
                "bundleName": "Nux.xcframework",
                "swiftPackageChecksum": "d" * 64,
                "targets": APPLE_TARGETS,
            },
            {
                "kind": "ios-only",
                "archiveName": "Nux-iOS.xcframework.zip",
                "bundleName": "Nux.xcframework",
                "swiftPackageChecksum": "e" * 64,
                "targets": IOS_TARGETS,
            },
        ],
    }


def valid_simulator_only_metadata() -> dict[str, object]:
    metadata = valid_distribution_metadata()
    metadata["artifacts"] = [
        {
            "kind": "simulator-only",
            "archiveName": "Nux-simulator.xcframework.zip",
            "bundleName": "Nux.xcframework",
            "swiftPackageChecksum": "f" * 64,
            "targets": ["aarch64-apple-ios-sim"],
        }
    ]
    return metadata


def delta_metrics(after: dict[str, object], before: dict[str, object]) -> dict[str, object]:
    return {
        "compressedBytes": after["compressedBytes"] - before["compressedBytes"],
        "expandedBytes": after["expandedBytes"] - before["expandedBytes"],
        "representativeLinkedBytes": {
            key: after["representativeLinkedBytes"][key]
            - before["representativeLinkedBytes"][key]
            for key in after["representativeLinkedBytes"]
        },
        "sliceBytes": {
            key: after["sliceBytes"][key] - before["sliceBytes"][key]
            for key in after["sliceBytes"]
        },
    }


def valid_size_report() -> dict[str, object]:
    baseline_document = json.loads(
        (
            Path(__file__).resolve().parents[1]
            / "crates/nux-capi/size-baseline-apple-runtime-v0.4.0.json"
        ).read_text()
    )
    baseline_artifacts = baseline_document["artifacts"]
    artifacts = json.loads(json.dumps(baseline_artifacts))
    for metrics in artifacts.values():
        metrics["compressedBytes"] -= 10
        metrics["expandedBytes"] -= 10
        for mapped_metric in ("representativeLinkedBytes", "sliceBytes"):
            for label in metrics[mapped_metric]:
                metrics[mapped_metric][label] -= 10
    return {
        "schemaVersion": 2,
        "baseline": {
            key: baseline_document[key]
            for key in (
                "releaseTag",
                "sourceRevision",
                "sizeReportSha256",
                "artifacts",
            )
        },
        "artifacts": artifacts,
        "deltasFromBaseline": {
            kind: delta_metrics(artifacts[kind], baseline_artifacts[kind])
            for kind in artifacts
        },
    }


class BuildInputManifestTests(unittest.TestCase):
    def test_exact_slim_closure_passes(self) -> None:
        document, encoded, digest = valid_build_inputs()
        validate_build_inputs(document, encoded, digest)
        self.assertEqual(
            {package["name"] for package in document["packages"]},
            {
                "nux-apple-product-extension",
                "nux-capi",
                "nux-project-data",
            },
        )

    def test_root_features_and_retired_packages_fail_closed(self) -> None:
        for mutation, message in (
            (("rootPackage", "nux-apple-runtime"), "root package"),
            (("features", ["legacy-migration"]), "feature set"),
        ):
            document, _, _ = valid_build_inputs()
            document[mutation[0]] = mutation[1]
            encoded = (json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n").encode()
            with self.assertRaisesRegex(ContractError, message):
                validate_build_inputs(document, encoded, hashlib.sha256(encoded).hexdigest())

        for retired in (
            "nux-apple-runtime",
            "nux-container",
            "nuxie-apple-adapter",
            "nuxie-product",
            "nuxie-product-scripting",
        ):
            with self.subTest(retired=retired):
                document, _, _ = valid_build_inputs()
                package = dict(document["packages"][0])
                package["name"] = retired
                package["manifestPath"] = f"crates/{retired}/Cargo.toml"
                document["packages"].append(package)
                encoded = (json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n").encode()
                with self.assertRaisesRegex(ContractError, "retired package"):
                    validate_build_inputs(document, encoded, hashlib.sha256(encoded).hexdigest())

    def test_noncanonical_or_incomplete_inputs_fail(self) -> None:
        document, encoded, digest = valid_build_inputs()
        with self.assertRaisesRegex(ContractError, "buildInputsHash"):
            validate_build_inputs(document, encoded, "f" * 64)
        pretty = json.dumps(document, indent=2).encode()
        with self.assertRaisesRegex(ContractError, "canonical JSON"):
            validate_build_inputs(document, pretty, hashlib.sha256(pretty).hexdigest())


class DistributionContractTests(unittest.TestCase):
    def test_three_symbol_partitions_are_exact_and_disjoint(self) -> None:
        validate_symbol_partitions(
            {
                "portable": "nux_file_free\nnux_player_step\n",
                "appleExtension": "nux_renderer_free\n",
                "productExtension": "nux_product_file_import_configured\n",
            },
            "_nux_file_free\n_nux_player_step\n_nux_renderer_free\n"
            "_nux_product_file_import_configured\n_rust_eh_personality\n",
        )
        with self.assertRaisesRegex(ContractError, "overlap"):
            validate_symbol_partitions(
                {"portable": "nux_file_free\n", "appleExtension": "nux_file_free\n"},
                "_nux_file_free\n",
            )

    def test_headers_equal_all_platform_manifests(self) -> None:
        header = (
            "NuxStatus nux_file_free(NuxFile *file);\n"
            "NuxStatus nux_file_import_configured(const uint8_t *bytes);\n"
            "NuxStatus nux_renderer_free(NuxRenderer *renderer);\n"
            "NuxStatus nux_renderer_new_android_vulkan(void);\n"
            "NuxStatus nux_file_import_configured_with_trusted_wgsl(const uint8_t *bytes);\n"
            "NuxStatus nux_product_file_import_configured(const uint8_t *bytes);\n"
        )
        manifests = {
            "portable": "nux_file_free\n",
            "appleExtension": "nux_file_import_configured\nnux_renderer_free\n",
            "androidExtension": (
                "nux_file_import_configured\nnux_renderer_new_android_vulkan\n"
            ),
            "androidAuthoredWgslExtension": (
                "nux_file_import_configured_with_trusted_wgsl\n"
            ),
            "productExtension": "nux_product_file_import_configured\n",
        }
        validate_header_symbol_partitions(header, manifests)
        with self.assertRaisesRegex(ContractError, "missing=.*nux_player_step"):
            validate_header_symbol_partitions(
                header, {**manifests, "extra": "nux_player_step\n"}
            )

        with self.assertRaisesRegex(ContractError, "overlap"):
            validate_header_symbol_partitions(
                header, {**manifests, "portable": "nux_file_free\nnux_renderer_free\n"}
            )

    def test_slice_provenance_uses_only_shipping_features(self) -> None:
        metadata = valid_distribution_metadata()
        luau_min, luau_max = luau_bytecode_version_bounds()
        target = "aarch64-apple-ios"
        build_inputs = {
            "configuration": {"buildProfile": "release-apple", "rustc": "rustc 1.94.1 (abc) host: aarch64-apple-darwin"},
            "luauBytecodeVersionMin": luau_min,
            "luauBytecodeVersionMax": luau_max,
            "packages": [
                {
                    "name": "nux-apple-product-extension",
                    "targets": {target: ["apple-runtime"]},
                }
            ],
        }
        provenance = {
            "schemaVersion": 6,
            "rootPackage": "nux-apple-product-extension",
            "runtimeVersion": "0.11.0",
            "buildSourceRevision": "a" * 40,
            "target": target,
            "profile": "release-apple",
            "features": "apple-runtime",
            "rustc": "rustc 1.94.1 (abc) host: aarch64-apple-darwin",
            "buildInputsHash": "c" * 64,
            "contractFingerprint": "b" * 64,
        }
        encoded = json.dumps(provenance, separators=(",", ":"))
        validate_slice_provenance(encoded, metadata, build_inputs, target)
        with self.assertRaisesRegex(ContractError, "exactly one"):
            validate_slice_provenance(f"{encoded}\n{encoded}", metadata, build_inputs, target)
        legacy = encoded.replace(
            '"rootPackage":"nux-apple-product-extension"',
            '"rootPackage":"nux-capi"',
        )
        with self.assertRaisesRegex(ContractError, "schema-6 provenance record"):
            validate_slice_provenance(
                f"{encoded}\n{legacy}", metadata, build_inputs, target
            )

    def test_distribution_metadata_and_release_qualification(self) -> None:
        metadata = valid_distribution_metadata()
        validate_distribution_metadata(metadata)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "artifact-set.json"
            path.write_text(json.dumps(metadata))
            qualify_release_metadata(path, "f" * 40)
            self.assertEqual(json.loads(path.read_text())["releaseRevision"], "f" * 40)

    def test_luau_bytecode_version_bounds_derived_from_vm_and_strictly_validated(
        self,
    ) -> None:
        live_min, live_max = luau_bytecode_version_bounds()
        self.assertGreaterEqual(live_min, 1)
        self.assertLessEqual(live_min, live_max)
        self.assertLessEqual(live_max, 255)

        metadata = valid_distribution_metadata()
        self.assertEqual(metadata["schemaVersion"], 7)
        validate_distribution_metadata(
            metadata, expected_luau_bytecode_bounds=(live_min, live_max)
        )
        legacy_schema = valid_distribution_metadata()
        legacy_schema["schemaVersion"] = 6
        with self.assertRaisesRegex(ContractError, "schemaVersion must be exactly 7"):
            validate_distribution_metadata(legacy_schema)
        different_max = live_max + 1 if live_max < 255 else live_max - 1
        with self.assertRaisesRegex(ContractError, "do not match"):
            validate_distribution_metadata(
                metadata,
                expected_luau_bytecode_bounds=(
                    min(live_min, different_max),
                    max(live_min, different_max),
                ),
            )

        for key in ("luauBytecodeVersionMin", "luauBytecodeVersionMax"):
            with self.subTest(missing=key):
                missing = valid_distribution_metadata()
                del missing[key]
                with self.assertRaisesRegex(ContractError, "incomplete or unknown schema"):
                    validate_distribution_metadata(missing)

        for field, bad_value in (
            ("luauBytecodeVersionMin", 0),
            ("luauBytecodeVersionMin", -1),
            ("luauBytecodeVersionMin", 256),
            ("luauBytecodeVersionMin", True),
            ("luauBytecodeVersionMin", "3"),
            ("luauBytecodeVersionMax", 0),
            ("luauBytecodeVersionMax", False),
            ("luauBytecodeVersionMax", 256),
            ("luauBytecodeVersionMax", 11.0),
        ):
            with self.subTest(field=field, bad_value=bad_value):
                mutated = valid_distribution_metadata()
                mutated[field] = bad_value
                with self.assertRaisesRegex(ContractError, field):
                    validate_distribution_metadata(mutated)

        inverted = valid_distribution_metadata()
        inverted["luauBytecodeVersionMin"] = 12
        inverted["luauBytecodeVersionMax"] = 11
        with self.assertRaisesRegex(ContractError, "must be <="):
            validate_distribution_metadata(inverted)

        # Missing or malformed crates/nux-luau-vm/src/bytecode/mod.rs fails closed.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaisesRegex(ContractError, "missing or not a regular file"):
                luau_bytecode_version_bounds(root)
            mod_rs = root / "crates/nux-luau-vm/src/bytecode/mod.rs"
            mod_rs.parent.mkdir(parents=True)
            mod_rs.write_text("pub const VERSION_MIN: u8 = 12;\npub const VERSION_MAX: u8 = 11;\n")
            with self.assertRaisesRegex(ContractError, "invalid Luau bytecode version bounds"):
                luau_bytecode_version_bounds(root)
            mod_rs.write_text("pub const VERSION_MIN: u8 = 3;\n")
            with self.assertRaisesRegex(ContractError, "exactly one VERSION_MIN and one VERSION_MAX"):
                luau_bytecode_version_bounds(root)
            # Trailing line comments, nested block comments, commented-out duplicates,
            # char literals, and string/raw-string literals are ignored cleanly.
            mod_rs.write_text(
                "\n".join(
                    [
                        "// pub const VERSION_MIN: u8 = 99;",
                        "/* nested /* comment */ pub const VERSION_MAX: u8 = 99; */",
                        'const QUOTE: char = \'"\';',
                        'const DOC: &str = "pub const VERSION_MIN: u8 = 98;";',
                        'const RAW: &str = r#"/* still raw */ pub const VERSION_MAX: u8 = 98;"#;',
                        "pub const VERSION_MIN: u8 /* inline */ = 4; // floor",
                        "pub const VERSION_MAX: u8 = /* nested /* ok */ */ 12; /* ceiling */",
                    ]
                )
                + "\n"
            )
            self.assertEqual(luau_bytecode_version_bounds(root), (4, 12))
            # Rust integer literal spellings (hex, binary, octal, underscores, u8 suffix) are supported.
            mod_rs.write_text(
                "pub const VERSION_MIN: u8 = 0b0011_u8;\npub const VERSION_MAX: u8 = 0x0b_u8;\n"
            )
            self.assertEqual(luau_bytecode_version_bounds(root), (3, 11))
            mod_rs.write_text(
                "pub const VERSION_MIN: u8 = 0o03;\npub const VERSION_MAX: u8 = 1_1u8;\n"
            )
            self.assertEqual(luau_bytecode_version_bounds(root), (3, 11))
            mod_rs.write_text(
                "pub const VERSION_MIN: u8 = 1 + 2;\npub const VERSION_MAX: u8 = 11;\n"
            )
            with self.assertRaisesRegex(ContractError, "simple Rust u8 integer literal"):
                luau_bytecode_version_bounds(root)
            mod_rs.write_bytes(
                b"pub const VERSION_MIN: u8 = 3;\r\npub const VERSION_MAX: u8 = 11;\n"
            )
            with self.assertRaisesRegex(ContractError, "canonical LF line endings"):
                luau_bytecode_version_bounds(root)
            mod_rs.write_text("/* unterminated\npub const VERSION_MIN: u8 = 3;\npub const VERSION_MAX: u8 = 11;\n")
            with self.assertRaisesRegex(ContractError, "unterminated block comment"):
                luau_bytecode_version_bounds(root)

        from tools import apple_runtime_contract as contract
        from unittest.mock import patch
        import subprocess

        # Standalone distribution / simulator-only / slice-provenance verification
        # must not falsely reject a historical (3, 11) receipt against a (3, 12) checkout,
        # while --match-checkout and digest-matched BUILD_INPUTS.json fail closed.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            mod_rs = root / "crates/nux-luau-vm/src/bytecode/mod.rs"
            mod_rs.parent.mkdir(parents=True)
            v3_11_bytes = b"pub const VERSION_MIN: u8 = 3;\npub const VERSION_MAX: u8 = 11;\n"
            v3_12_bytes = b"pub const VERSION_MIN: u8 = 3;\npub const VERSION_MAX: u8 = 12;\n"
            git_env = {
                key: value
                for key, value in os.environ.items()
                if not key.startswith("GIT_")
            }
            git_env["GIT_CONFIG_GLOBAL"] = os.devnull
            git_env["GIT_CONFIG_SYSTEM"] = os.devnull
            git_env["GIT_CONFIG_NOSYSTEM"] = "1"
            git_env["GIT_TERMINAL_PROMPT"] = "0"

            def run_git(*args: str) -> None:
                subprocess.run(
                    ["git", "-C", str(root), *args],
                    check=True,
                    env=git_env,
                    stdout=subprocess.DEVNULL,
                )

            def git_output(*args: str) -> str:
                return subprocess.check_output(
                    ["git", "-C", str(root), *args],
                    text=True,
                    env=git_env,
                ).strip()

            run_git("init", "--object-format=sha1", "-q")
            run_git("config", "user.email", "test@example.com")
            run_git("config", "user.name", "Test")
            run_git("config", "core.autocrlf", "false")
            run_git("config", "core.safecrlf", "false")
            run_git("config", "core.hooksPath", os.devnull)
            run_git("config", "commit.gpgsign", "false")
            readme = root / "README.md"
            readme.write_text("empty\n")
            run_git("add", "README.md")
            run_git("commit", "--no-verify", "--no-gpg-sign", "-q", "-m", "no-vm")
            no_vm_rev = git_output("rev-parse", "HEAD")
            mod_rs.write_bytes(v3_11_bytes)
            run_git("add", str(mod_rs.relative_to(root)))
            run_git("commit", "--no-verify", "--no-gpg-sign", "-q", "-m", "v3..11")
            hist_rev = git_output("rev-parse", "HEAD")
            # Move ambient checkout forward to (3, 12).
            mod_rs.write_bytes(v3_12_bytes)

            def write_bundle(
                build_rev: str,
                file_sha: str,
                receipt_bounds: tuple[int, int],
                inputs_bounds: tuple[int, int] | None = None,
            ) -> tuple[Path, Path, Path]:
                inputs_doc, _, _ = valid_build_inputs()
                inputs_doc["files"] = [
                    {
                        "kind": "bazel-input",
                        "path": "crates/nux-luau-vm/src/bytecode/mod.rs",
                        "sha256": file_sha,
                    }
                ]
                ib_min, ib_max = receipt_bounds if inputs_bounds is None else inputs_bounds
                inputs_doc["luauBytecodeVersionMin"] = ib_min
                inputs_doc["luauBytecodeVersionMax"] = ib_max
                inputs_bytes = (json.dumps(inputs_doc, sort_keys=True, separators=(",", ":")) + "\n").encode()
                inputs_hash = hashlib.sha256(inputs_bytes).hexdigest()
                meta = valid_distribution_metadata()
                meta["buildSourceRevision"] = build_rev
                meta["releaseRevision"] = build_rev
                meta["runtimeIdentity"] = f"{meta['runtimeVersion']}@{build_rev}"
                meta["buildInputsHash"] = inputs_hash
                meta["luauBytecodeVersionMin"], meta["luauBytecodeVersionMax"] = receipt_bounds
                target = "aarch64-apple-ios"
                prov = json.dumps(
                    {
                        "schemaVersion": 6,
                        "rootPackage": "nux-apple-product-extension",
                        "runtimeVersion": meta["runtimeVersion"],
                        "buildSourceRevision": build_rev,
                        "target": target,
                        "profile": "release-apple",
                        "features": "apple-runtime",
                        "rustc": inputs_doc["configuration"]["rustc"],
                        "buildInputsHash": inputs_hash,
                        "contractFingerprint": meta["contractFingerprint"],
                    },
                    separators=(",", ":"),
                )
                meta_path = root / "artifact-set.json"
                inputs_path = root / "BUILD_INPUTS.json"
                strings_path = root / "strings.txt"
                meta_path.write_text(json.dumps(meta))
                inputs_path.write_bytes(inputs_bytes)
                strings_path.write_text(prov + "\n")
                return meta_path, inputs_path, strings_path

            hist_sha = hashlib.sha256(v3_11_bytes).hexdigest()
            cur_sha = hashlib.sha256(v3_12_bytes).hexdigest()

            with patch.object(contract, "REPO_ROOT", root):
                # 1. Historical (3, 11) artifact verified against (3, 12) checkout passes standalone
                # across nested export dirs and local git replace refs.
                meta_path, inputs_path, strings_path = write_bundle(hist_rev, hist_sha, (3, 11))
                self.assertEqual(contract.main(["distribution", str(meta_path)]), 0)
                self.assertEqual(
                    contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"]),
                    0,
                )
                nested_export = root / "nested-export"
                nested_export.mkdir()
                with patch.object(contract, "REPO_ROOT", nested_export):
                    self.assertEqual(
                        contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"]),
                        0,
                    )
                run_git("replace", hist_rev, no_vm_rev)
                try:
                    self.assertEqual(
                        contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"]),
                        0,
                    )
                finally:
                    run_git("replace", "-d", hist_rev)
                # --match-checkout still rejects mismatch against current checkout.
                with self.assertRaisesRegex(ContractError, "do not match"):
                    contract.main(["distribution", str(meta_path), "--match-checkout"])

                # 2. Tampered historical receipt claiming (3, 12) when buildSourceRevision had (3, 11) fails closed!
                meta_path, inputs_path, strings_path = write_bundle(hist_rev, hist_sha, (3, 12))
                with self.assertRaisesRegex(ContractError, "do not match"):
                    contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"])

                # 2b. Clean buildSourceRevision with forged file hash and forged (3, 12) bounds also fails closed!
                meta_path, inputs_path, strings_path = write_bundle(hist_rev, "0" * 64, (3, 12))
                with self.assertRaisesRegex(ContractError, "does not match clean buildSourceRevision"):
                    contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"])

                # 2c. Locally known commit lacking the VM source file fails closed!
                meta_path, inputs_path, strings_path = write_bundle(no_vm_rev, "0" * 64, (3, 11))
                with self.assertRaisesRegex(ContractError, "does not contain"):
                    contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"])

                # 2d. Offline partial clone (tree has entry, blob unavailable) falls back to BUILD_INPUTS.json.
                meta_path, inputs_path, strings_path = write_bundle(hist_rev, hist_sha, (3, 11), (3, 11))
                real_run = subprocess.run

                def partial_clone_run(cmd, *args, **kwargs):
                    if isinstance(cmd, list) and "show" in cmd:
                        return subprocess.CompletedProcess(cmd, 128, stdout=b"", stderr=b"missing blob")
                    return real_run(cmd, *args, **kwargs)

                from tools import luau_bytecode_contract

                with patch.object(luau_bytecode_contract.subprocess, "run", side_effect=partial_clone_run):
                    self.assertEqual(
                        contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"]),
                        0,
                    )
                    # Even in an offline partial clone, checkout bytes contradicting the ls-tree blob ID fail closed!
                    forged_meta, forged_inputs, forged_strings = write_bundle(hist_rev, cur_sha, (3, 12), (3, 12))
                    with self.assertRaisesRegex(ContractError, "contradicts clean buildSourceRevision"):
                        contract.main(["slice-provenance", str(forged_strings), str(forged_meta), str(forged_inputs), "aarch64-apple-ios"])

                # 2e. Partial clone without --no-lazy-fetch skips git lookup cleanly (even with non-ASCII remote names),
                # while a Git supporting --no-lazy-fetch performs offline lookup with GIT_NO_LAZY_FETCH=1,
                # and inherited GIT_DIR cannot redirect lookups away from repo_root.
                meta_path, inputs_path, strings_path = write_bundle(hist_rev, hist_sha, (3, 11), (3, 11))

                def older_git_partial_clone_run(cmd, *args, **kwargs):
                    if isinstance(cmd, list) and "config" in cmd:
                        return subprocess.CompletedProcess(
                            cmd, 0, stdout=b"remote.d\xc3\xa9p\xc3\xb4t.promisor true\n", stderr=b""
                        )
                    if isinstance(cmd, list) and cmd == ["git", "--no-lazy-fetch", "--version"]:
                        return subprocess.CompletedProcess(
                            cmd, 129, stdout=b"", stderr=b"unknown option: --no-lazy-fetch\n"
                        )
                    if isinstance(cmd, list) and ("show" in cmd or "cat-file" in cmd or "ls-tree" in cmd):
                        raise AssertionError(f"must not invoke git object lookup without --no-lazy-fetch: {cmd}")
                    return real_run(cmd, *args, **kwargs)

                with patch.object(luau_bytecode_contract.subprocess, "run", side_effect=older_git_partial_clone_run):
                    self.assertEqual(
                        contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"]),
                        0,
                    )

                git_lookup_seen = False

                def supported_partial_clone_run(cmd, *args, **kwargs):
                    nonlocal git_lookup_seen
                    if isinstance(cmd, list) and "config" in cmd:
                        return subprocess.CompletedProcess(
                            cmd, 0, stdout=b"remote.origin.promisor true\n", stderr=b""
                        )
                    if isinstance(cmd, list) and cmd == ["git", "--no-lazy-fetch", "--version"]:
                        return subprocess.CompletedProcess(
                            cmd, 0, stdout=b"git version 2.45.0\n", stderr=b""
                        )
                    if isinstance(cmd, list) and "show" in cmd:
                        git_lookup_seen = True
                        self.assertEqual(kwargs.get("env", {}).get("GIT_NO_LAZY_FETCH"), "1")
                    return real_run(cmd, *args, **kwargs)

                with patch.object(luau_bytecode_contract.subprocess, "run", side_effect=supported_partial_clone_run):
                    self.assertEqual(
                        contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"]),
                        0,
                    )
                self.assertTrue(git_lookup_seen)

                # Inherited GIT_DIR / GIT_CONFIG overrides must not bypass root's historical verification.
                forged_meta, forged_inputs, forged_strings = write_bundle(hist_rev, "0" * 64, (3, 12), (3, 12))
                with patch.dict(
                    os.environ,
                    {
                        "GIT_DIR": str(Path(__file__).resolve().parents[1] / ".git"),
                        "GIT_CONFIG": str(root / "nonexistent-gitconfig"),
                    },
                ):
                    with self.assertRaisesRegex(ContractError, "does not match clean buildSourceRevision"):
                        contract.main(["slice-provenance", str(forged_strings), str(forged_meta), str(forged_inputs), "aarch64-apple-ios"])

                # 2f. Schema-3 BUILD_INPUTS.json omitting crates/nux-luau-vm/src/bytecode/mod.rs fails closed.
                missing_vm_doc, _, _ = valid_build_inputs()
                missing_vm_doc["files"] = [
                    {"kind": "bazel-input", "path": "Cargo.lock", "sha256": "a" * 64}
                ]
                missing_vm_bytes = (
                    json.dumps(missing_vm_doc, sort_keys=True, separators=(",", ":")) + "\n"
                ).encode()
                with self.assertRaisesRegex(ContractError, "missing required Luau source"):
                    validate_build_inputs(
                        missing_vm_doc,
                        missing_vm_bytes,
                        hashlib.sha256(missing_vm_bytes).hexdigest(),
                    )

                # 3. Current-checkout BUILD_INPUTS.json mismatching receipt fails closed!
                meta_path, inputs_path, strings_path = write_bundle("e" * 40, cur_sha, (3, 11))
                with self.assertRaisesRegex(ContractError, "do not match"):
                    contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"])

                # 3b. Checkout fallback rejects CRLF bytes even when SHA-256 matches BUILD_INPUTS.json.
                crlf_bytes = b"pub const VERSION_MIN: u8 = 3;\r\npub const VERSION_MAX: u8 = 12;\r\n"
                crlf_sha = hashlib.sha256(crlf_bytes).hexdigest()
                meta_path, inputs_path, strings_path = write_bundle("e" * 40, crlf_sha, (3, 12), (3, 12))
                mod_rs.write_bytes(crlf_bytes)
                try:
                    with self.assertRaisesRegex(ContractError, "canonical LF line endings"):
                        contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"])
                finally:
                    mod_rs.write_bytes(v3_12_bytes)

                # 4. Unreachable foreign revision digest succeeds when receipt matches attested BUILD_INPUTS.json...
                meta_path, inputs_path, strings_path = write_bundle("f" * 40, "0" * 64, (3, 11), (3, 11))
                self.assertEqual(
                    contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"]),
                    0,
                )
                # ...and FAILS CLOSED when receipt diverges from attested BUILD_INPUTS.json even without Git history!
                meta_path, inputs_path, strings_path = write_bundle("f" * 40, "0" * 64, (3, 12), (3, 11))
                with self.assertRaisesRegex(ContractError, "do not match"):
                    contract.main(["slice-provenance", str(strings_path), str(meta_path), str(inputs_path), "aarch64-apple-ios"])

    def test_simulator_only_metadata_is_never_a_release_distribution(self) -> None:
        simulator = valid_simulator_only_metadata()
        validate_simulator_only_metadata(simulator)
        with self.assertRaisesRegex(ContractError, "exactly two artifacts"):
            validate_distribution_metadata(simulator)
        with self.assertRaisesRegex(ContractError, "exactly one simulator-only"):
            validate_simulator_only_metadata(valid_distribution_metadata())
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "artifact-set.json"
            path.write_text(json.dumps(simulator))
            with self.assertRaises(ContractError):
                qualify_release_metadata(path, "f" * 40)
        for field, value, message in (
            ("targets", ["aarch64-apple-ios", "aarch64-apple-ios-sim"], "exact target set"),
            ("targets", ["x86_64-apple-ios"], "exact target set"),
            ("archiveName", "Nux.xcframework.zip", "noncanonical archive name"),
            ("swiftPackageChecksum", "not-a-checksum", "malformed SwiftPM checksum"),
        ):
            with self.subTest(field=field, value=value):
                mutated = valid_simulator_only_metadata()
                mutated["artifacts"][0][field] = value
                with self.assertRaisesRegex(ContractError, message):
                    validate_simulator_only_metadata(mutated)
        extra = valid_simulator_only_metadata()
        extra["artifacts"].append(valid_distribution_metadata()["artifacts"][0])
        with self.assertRaisesRegex(ContractError, "exactly one simulator-only"):
            validate_simulator_only_metadata(extra)

    def test_slice_provenance_accepts_the_simulator_only_build(self) -> None:
        target = "aarch64-apple-ios-sim"
        luau_min, luau_max = luau_bytecode_version_bounds()
        build_inputs = {
            "configuration": {"buildProfile": "release-apple", "rustc": "rustc 1.94.1 (abc) host: aarch64-apple-darwin"},
            "luauBytecodeVersionMin": luau_min,
            "luauBytecodeVersionMax": luau_max,
            "packages": [
                {
                    "name": "nux-apple-product-extension",
                    "targets": {target: ["apple-runtime"]},
                }
            ],
        }
        provenance = json.dumps(
            {
                "schemaVersion": 6,
                "rootPackage": "nux-apple-product-extension",
                "runtimeVersion": "0.11.0",
                "buildSourceRevision": "a" * 40,
                "target": target,
                "profile": "release-apple",
                "features": "apple-runtime",
                "rustc": "rustc 1.94.1 (abc) host: aarch64-apple-darwin",
                "buildInputsHash": "c" * 64,
                "contractFingerprint": "b" * 64,
            },
            separators=(",", ":"),
        )
        validate_slice_provenance(provenance, valid_simulator_only_metadata(), build_inputs, target)
        malformed = valid_simulator_only_metadata()
        malformed["artifacts"][0]["targets"] = APPLE_TARGETS
        with self.assertRaisesRegex(ContractError, "exact target set"):
            validate_slice_provenance(provenance, malformed, build_inputs, target)

    def test_layout_oracle_is_sorted_and_lp64(self) -> None:
        validate_layout_oracle(
            {
                "schemaVersion": 1,
                "dataModel": "apple-lp64",
                "types": [
                    {
                        "name": "NuxStringView",
                        "size": 16,
                        "alignment": 8,
                        "fields": [
                            {"name": "data", "offset": 0},
                            {"name": "len", "offset": 8},
                        ],
                    }
                ],
            }
        )

    def test_size_report_proves_exact_before_after_deltas(self) -> None:
        report = valid_size_report()
        candidate = {"schemaVersion": 1, "mode": "candidate", "maximums": None}
        validate_size_report(report, candidate, release=False)
        with self.assertRaisesRegex(ContractError, "before/after delta"):
            report["deltasFromBaseline"]["full-apple"]["compressedBytes"] += 1
            validate_size_report(report, candidate, release=False)

    def test_size_report_rejects_any_mutation_of_the_immutable_v04_baseline(
        self,
    ) -> None:
        candidate = {"schemaVersion": 1, "mode": "candidate", "maximums": None}
        mutations = (
            ("sourceRevision", "f" * 40),
            ("sizeReportSha256", "9" * 64),
        )
        for key, value in mutations:
            with self.subTest(key=key):
                report = valid_size_report()
                report["baseline"][key] = value
                with self.assertRaisesRegex(ContractError, "immutable v0.4.0"):
                    validate_size_report(report, candidate, release=False)

        report = valid_size_report()
        report["baseline"]["artifacts"]["full-apple"]["expandedBytes"] += 1
        report["deltasFromBaseline"]["full-apple"]["expandedBytes"] -= 1
        with self.assertRaisesRegex(ContractError, "immutable v0.4.0"):
            validate_size_report(report, candidate, release=False)


if __name__ == "__main__":
    unittest.main()
