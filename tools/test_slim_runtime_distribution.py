import json
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

from tools.bazel_runtime_build import BazelRuntime


REPO_ROOT = Path(__file__).resolve().parents[1]
REMOVED_CRATES = (
    "nux-apple-runtime",
    "nuxie-apple-adapter",
    "nuxie-product",
    "nuxie-product-scripting",
    "nux-container",
)
REMOVED_MIGRATION_FILES = (
    "crates/nux-capi/exports-v4-legacy-migration.txt",
    "crates/nux-capi/include/module.migration.modulemap",
    "crates/nux-capi/smoke/distribution_legacy_consumer.c",
    "tools/build-apple-xcframework.sh",
    "tools/check-nux-capi-migration.sh",
    "tools/publish-apple-runtime-release.sh",
    "tools/test-apple-runtime-build-identity.sh",
    "tools/verify-apple-xcframework.sh",
    "tests/ExperienceRuntimeHostApp",
)


class SlimRuntimeSourceTests(unittest.TestCase):
    def test_legacy_product_crates_and_distribution_files_are_deleted(self) -> None:
        for crate in REMOVED_CRATES:
            self.assertFalse((REPO_ROOT / "crates" / crate).exists(), crate)
        for relative in REMOVED_MIGRATION_FILES:
            self.assertFalse((REPO_ROOT / relative).exists(), relative)

    def test_authored_data_extension_is_the_only_distribution_root(self) -> None:
        capi_manifest = (REPO_ROOT / "crates/nux-capi/Cargo.toml").read_text()
        extension_manifest = (
            REPO_ROOT / "crates/nux-apple-product-extension/Cargo.toml"
        ).read_text()
        self.assertEqual(
            tomllib.loads(capi_manifest)["package"]["version"],
            tomllib.loads(extension_manifest)["package"]["version"],
        )
        self.assertNotIn("legacy-migration", capi_manifest)
        for crate in REMOVED_CRATES:
            self.assertNotIn(crate, capi_manifest)
            self.assertNotIn(crate, extension_manifest)

        plan = subprocess.run(
            [str(REPO_ROOT / "tools/build-nux-capi-xcframeworks.sh"), "--plan"],
            cwd=REPO_ROOT,
            text=True,
            capture_output=True,
            check=True,
        ).stdout
        self.assertIn("root-package: nux-apple-product-extension", plan)
        self.assertIn("feature-set: apple-runtime", plan)
        self.assertNotIn("legacy", plan.lower())

    def test_builder_gives_bindgen_each_target_clang_target_and_sdk_sysroot(
        self,
    ) -> None:
        for target, sdk, clang_target in (
            ("aarch64-apple-ios", "iphoneos", "arm64-apple-ios16.0"),
            ("aarch64-apple-ios-sim", "iphonesimulator", "arm64-apple-ios16.0-simulator"),
            ("x86_64-apple-ios", "iphonesimulator", "x86_64-apple-ios16.0-simulator"),
            ("aarch64-apple-darwin", "macosx", "arm64-apple-macos13.0"),
            ("x86_64-apple-darwin", "macosx", "x86_64-apple-macos13.0"),
        ):
            with self.subTest(target=target), patch.dict("os.environ", {}, clear=True):
                def selected_tool(arguments, **kwargs):
                    if arguments == ["xcodebuild", "-version"]:
                        return "Xcode 26.2\nBuild version 17C52\n"
                    self.assertEqual(arguments, ["xcrun", "--sdk", sdk, "--show-sdk-path"])
                    return f"/selected/{sdk}.sdk\n"
                with patch("tools.bazel_runtime_build.subprocess.check_output", side_effect=selected_tool):
                    options = BazelRuntime.options(target, ios="16.0", macos="13.0")
                self.assertIn(f"--action_env=BINDGEN_EXTRA_CLANG_ARGS=--target={clang_target} "
                              f"--sysroot=/selected/{sdk}.sdk", options)
                self.assertIn("--ios_minimum_os=16.0", options)
                self.assertIn("--macos_minimum_os=13.0", options)

    def test_distribution_exposes_one_module_and_platform_symbol_partitions(self) -> None:
        extension_root = REPO_ROOT / "crates/nux-apple-product-extension"
        module_map = (extension_root / "include/module.modulemap").read_text()
        self.assertEqual(module_map.count("module "), 1)
        self.assertIn("module NuxRuntimeC", module_map)
        self.assertIn('header "nux_product_extension.h"', module_map)
        self.assertNotIn("NuxieRuntimeFFI", module_map)
        self.assertNotIn("NuxieRuntimeInternal", module_map)
        header = (extension_root / "include/nux_product_extension.h").read_text()
        self.assertIn('#include "nux_capi_apple.h"', header)
        self.assertIn("nux_product_file_import_configured", header)
        self.assertIn("nux_product_file_register_shader", header)
        for smoke in ("capi_lifetime.swift", "capi_metal_smoke.swift"):
            source = (REPO_ROOT / "crates/nux-capi/smoke" / smoke).read_text()
            self.assertIn("import NuxRuntimeC", source)
            self.assertNotIn("NuxieRuntimeInternal", source)

        manifests = sorted(path.name for path in extension_root.glob("exports-*.txt"))
        self.assertEqual(
            manifests,
            ["exports-v1-product-extension.txt"],
        )
        self.assertEqual(
            (extension_root / manifests[0]).read_text(),
            "nux_product_file_import_configured\n"
            "nux_product_file_register_shader\n",
        )

        verifier = (REPO_ROOT / "tools/verify-nux-capi-xcframeworks.sh").read_text()
        self.assertIn(
            '"androidExtension=${repo_root}/crates/nux-capi/'
            'exports-v4-android-vulkan-extension.txt"',
            verifier,
        )
        self.assertIn(
            '"androidAuthoredWgslExtension=${repo_root}/crates/nux-capi/'
            'exports-v4-android-authored-wgsl-extension.txt"',
            verifier,
        )

    def test_release_size_evidence_pins_the_exact_v040_baseline(self) -> None:
        baseline = json.loads(
            (
                REPO_ROOT
                / "crates/nux-capi/size-baseline-apple-runtime-v0.4.0.json"
            ).read_text()
        )
        self.assertEqual(baseline["releaseTag"], "apple-runtime-v0.4.0")
        self.assertEqual(
            baseline["sourceRevision"],
            "e2c8ecff2cd80f47b07909888a5fb3699593348d",
        )
        self.assertEqual(
            baseline["artifacts"]["full-apple"]["compressedBytes"], 82_078_954
        )
        self.assertEqual(
            baseline["artifacts"]["ios-only"]["compressedBytes"], 49_176_625
        )


class ShippedSurfaceGuardTests(unittest.TestCase):
    def run_guard(self, header: str, exports: str = "nux_file_import\n"):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "include").mkdir()
            (root / "include/nux_capi.generated.h").write_text(header)
            (root / "include/nux_capi.h").write_text('#include "nux_capi.generated.h"\n')
            (root / "include/nux_capi_apple.h").write_text('#include "nux_capi.h"\n')
            (root / "include/module.modulemap").write_text(
                'module NuxRuntimeC { header "nux_capi_apple.h" export * }\n'
            )
            (root / "exports-v4-portable.txt").write_text(exports)
            (root / "exports-v4-apple-metal-extension.txt").write_text("")
            (root / "exports-v4-android-vulkan-extension.txt").write_text("")
            (root / "exports-v4-android-authored-wgsl-extension.txt").write_text("")
            return subprocess.run(
                [
                    "python3",
                    str(REPO_ROOT / "tools/check-nux-capi-surface.py"),
                    "--contract-root",
                    str(root),
                ],
                cwd=REPO_ROOT,
                text=True,
                capture_output=True,
            )

    def test_guard_accepts_generic_runtime_and_blend_mode_screen(self) -> None:
        result = self.run_guard(
            "typedef enum { NUX_BLEND_MODE_SCREEN = 14 } NuxBlendMode;\n"
            "void nux_file_import(void);\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_guard_rejects_each_retired_semantic_family(self) -> None:
        identifiers = (
            "NuxExperienceContext",
            "NuxScreenSession",
            "NuxProductSession",
            "nux_product_session_create",
            "NuxRuntimePackage",
            "NuxAuthenticationPolicy",
            "NuxJourneyDescriptor",
            "NuxSDKSession",
            "NuxieHostCommand",
            "NuxPackageAuthentication",
            "NuxFlowSession",
            "NuxieScriptHost",
            "nux_response_set",
        )
        for identifier in identifiers:
            with self.subTest(identifier=identifier):
                result = self.run_guard(
                    f"typedef struct {identifier} {identifier};\n"
                    "void nux_file_import(void);\n"
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(identifier, result.stderr)


if __name__ == "__main__":
    unittest.main()
