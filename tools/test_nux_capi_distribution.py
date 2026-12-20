import importlib.util
import fnmatch
import re
import sys
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools.bazel.pipeline import pipeline


REPO_ROOT = Path(__file__).resolve().parents[1]


class DistributionToolTests(unittest.TestCase):
    def setUp(self) -> None:
        self.builder = (
            REPO_ROOT / "tools/build-nux-capi-xcframeworks.sh"
        ).read_text()
        self.publisher = (
            REPO_ROOT / "tools/publish-nux-capi-release.sh"
        ).read_text()
        self.verifier = (
            REPO_ROOT / "tools/verify-nux-capi-xcframeworks.sh"
        ).read_text()
        self.apple_checker = (
            REPO_ROOT / "tools/check-nux-capi-apple.sh"
        ).read_text()
        self.pipeline = pipeline({})
        self.makefile = (REPO_ROOT / "Makefile").read_text()
        layout_checker_path = REPO_ROOT / "tools/check-nux-capi-layout.py"
        layout_spec = importlib.util.spec_from_file_location(
            "check_nux_capi_layout", layout_checker_path
        )
        assert layout_spec is not None and layout_spec.loader is not None
        self.layout_checker = importlib.util.module_from_spec(layout_spec)
        layout_spec.loader.exec_module(self.layout_checker)
        self.size_budgets = json.loads(
            (REPO_ROOT / "crates/nux-capi/size-budgets-v3.json").read_text()
        )
        self.portable_exports = (
            REPO_ROOT / "crates/nux-capi/exports-v4-portable.txt"
        ).read_text().splitlines()
        self.apple_exports = (
            REPO_ROOT / "crates/nux-capi/exports-v4-apple-metal-extension.txt"
        ).read_text().splitlines()
        self.abi_layout = json.loads(
            (REPO_ROOT / "crates/nux-capi/abi-layout-v4.json").read_text()
        )
        self.size_baseline = json.loads(
            (
                REPO_ROOT
                / "crates/nux-capi/size-baseline-apple-runtime-v0.4.0.json"
            ).read_text()
        )

    def pipeline_lane(self, label):
        matches = [step for step in self.pipeline['steps'] if step['label'] == label]
        self.assertEqual(len(matches), 1)
        return matches[0]

    def execute_pipeline_lane(self, step):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            (root / 'tools/bazel').mkdir(parents=True)
            (root / 'tools/bazel/ci-cache.sh').write_text('')
            (root / 'rive-runtime').mkdir()
            recorder = root / 'record.py'
            recorder.write_text(
                'import json, os, sys\n'
                'with open(os.environ["CALLS"], "a") as log: '
                'log.write(json.dumps({"argv": sys.argv[1:], "rive": os.environ.get("RIVE_RUNTIME_DIR")}) + "\\n")\n'
            )
            calls = root / 'calls.jsonl'
            functions = 'record() { "$REAL_PYTHON" "$RECORDER" "$@"; }\n'
            for tool in ('make', 'rustup', 'git', 'tools/bazel/install.sh'):
                functions += 'function ' + tool + ' { record ' + tool + ' "$@"; }\n'
            subprocess.run(['/bin/bash', '-c', functions + step['command']], cwd=root,
                           env={**os.environ, 'REAL_PYTHON': sys.executable, 'RECORDER': str(recorder),
                                'CALLS': str(calls), **self.pipeline['env']}, check=True, timeout=10)
            records = [json.loads(line) for line in calls.read_text().splitlines()]
            for record in records:
                record['argv'] = [argument.replace(str(root), '@checkout') for argument in record['argv']]
                if record['rive'] is not None:
                    record['rive'] = record['rive'].replace(str(root), '@checkout')
            return records

    def changed_input_matches(self, path, patterns):
        def expand(pattern):
            match = re.search(r'\{([^{}]+)\}', pattern)
            if match is None:
                yield pattern
            else:
                for choice in match.group(1).split(','):
                    yield from expand(pattern[:match.start()] + choice + pattern[match.end():])
        return any(fnmatch.fnmatchcase(path, expanded) for pattern in patterns for expanded in expand(pattern))

    def test_distribution_plan_selects_five_slices_for_both_artifacts(self) -> None:
        plan = subprocess.check_output(
            [str(REPO_ROOT / "tools/build-nux-capi-xcframeworks.sh"), "--plan"],
            text=True,
        )
        fields = dict(line.split(": ", 1) for line in plan.splitlines())
        self.assertEqual(fields["thin-builds"].split(), [
            "aarch64-apple-ios", "aarch64-apple-ios-sim", "x86_64-apple-ios",
            "aarch64-apple-darwin", "x86_64-apple-darwin",
        ])
        self.assertEqual(fields["root-package"], "nux-apple-product-extension")
        self.assertEqual(fields["feature-set"], "apple-runtime")
        self.assertEqual(fields["artifact full-apple"], "all five thin builds")
        self.assertEqual(fields["artifact ios-only"], "first three thin builds")

    def test_simulator_only_plan_selects_one_slice_and_no_release_artifact(self) -> None:
        builder = str(REPO_ROOT / "tools/build-nux-capi-xcframeworks.sh")
        for arguments in (["--plan", "--simulator-only"], ["--simulator-only", "--plan"]):
            with self.subTest(arguments=arguments):
                plan = subprocess.check_output([builder, *arguments], text=True)
                fields = dict(line.split(": ", 1) for line in plan.splitlines())
                self.assertEqual(fields["thin-builds"].split(), ["aarch64-apple-ios-sim"])
                self.assertEqual(fields["root-package"], "nux-apple-product-extension")
                self.assertEqual(fields["feature-set"], "apple-runtime")
                self.assertNotIn("artifact full-apple", fields)
                self.assertNotIn("artifact ios-only", fields)
                self.assertIn("not a release artifact", fields["artifact simulator-only"])
        for arguments in (["--plan", "output"], ["--targets"], ["one", "two"]):
            with self.subTest(arguments=arguments):
                refused = subprocess.run(
                    [builder, *arguments], text=True, capture_output=True, check=False
                )
                self.assertEqual(refused.returncode, 2)
                self.assertIn("usage:", refused.stderr)

    def test_simulator_only_build_is_recorded_apart_from_the_release_artifacts(self) -> None:
        self.assertIn('"kind": "simulator-only"', self.builder)
        self.assertIn('Nux-simulator.xcframework.zip', self.builder)
        self.assertIn('apple_runtime_contract.py" simulator-only', self.builder)
        self.assertIn('apple_runtime_contract.py" luau-bytecode-bounds', self.builder)
        self.assertEqual(self.builder.count('"schemaVersion": 7,'), 2)
        self.assertEqual(self.builder.count('"luauBytecodeVersionMin": int(luau_min)'), 2)
        self.assertEqual(self.builder.count('"luauBytecodeVersionMax": int(luau_max)'), 2)
        # Both kinds clear each other's products from the output directory.
        cleanup = self.builder[self.builder.index('rm -rf \\'):]
        cleanup = cleanup[:cleanup.index('\nif ')]
        for product in ('"${output_root}/full"', '"${output_root}/ios"', '"${output_root}/simulator"',
                        '"${full_archive}"', '"${ios_archive}"', '"${simulator_archive}"', '"${metadata_path}"'):
            self.assertIn(product, cleanup)
        # The simulator-only branch ends before the release packaging begins.
        branch = self.builder.index('if [[ "${simulator_only}" -eq 1 ]]; then\n    # The slice')
        release = self.builder.index('xcodebuild -create-xcframework \\\n    -library "${device_library}"')
        self.assertLess(self.builder.index('    exit 0\nfi', branch), release)

    def test_build_strips_bitcode_and_uses_the_three_symbol_manifests(self) -> None:
        self.assertIn('--remove-section=__LLVM,__bitcode', self.builder)
        self.assertIn('--remove-section=__LLVM,__cmdline', self.builder)
        for manifest in (
            'exports-v4-portable.txt',
            'exports-v4-apple-metal-extension.txt',
            'exports-v1-product-extension.txt',
            'exports-v1-machine.txt',
        ):
            self.assertIn(manifest, self.builder)
        self.assertNotIn('exports-v4-legacy-migration.txt', self.builder)

    def test_contract_fingerprint_covers_android_header_partitions(self) -> None:
        for manifest in (
            'exports-v4-android-vulkan-extension.txt',
            'exports-v4-android-authored-wgsl-extension.txt',
        ):
            self.assertIn(manifest, self.builder)
        self.assertIn(
            'androidAuthoredWgslExtension=${repo_root}/crates/nux-capi/'
            'exports-v4-android-authored-wgsl-extension.txt',
            self.verifier,
        )

    def test_build_packages_one_composed_nux_runtime_c_module(self) -> None:
        for header in (
            'nux_capi.h',
            'nux_capi.generated.h',
            'nux_capi_apple.h',
            'nux_product_extension.h',
            'nux_machine.h',
        ):
            self.assertIn(f'include/{header}', self.builder)
        self.assertIn(
            'nux-apple-product-extension/include/module.modulemap', self.builder
        )
        self.assertNotIn('nux-capi/include/module.modulemap', self.builder)

    def test_publisher_is_guarded_and_uploads_both_assets_atomically(self) -> None:
        self.assertIn('status --porcelain', self.publisher)
        self.assertIn('rev-parse refs/remotes/origin/main', self.publisher)
        self.assertIn('ls-remote --exit-code origin', self.publisher)
        self.assertIn('test "${remote_tag_revision}" = "${source_revision}"', self.publisher)
        self.assertIn('gh release view', self.publisher)
        self.assertIn('gh release create', self.publisher)
        self.assertIn('--draft', self.publisher)
        self.assertIn('gh release edit "${release_tag}"', self.publisher)
        self.assertIn('--draft=false', self.publisher)
        self.assertLess(
            self.publisher.index('gh release download "${release_tag}"'),
            self.publisher.index('gh release edit "${release_tag}"'),
        )
        self.assertIn('Nux.xcframework.zip', self.publisher)
        self.assertIn('Nux-iOS.xcframework.zip', self.publisher)
        self.assertIn('SIZE_REPORT.json', self.publisher)
        self.assertIn('Slim-runtime size comparison', self.publisher)
        self.assertIn('deltasFromBaseline', self.publisher)
        self.assertIn('--release', self.publisher)
        self.assertIn('expected_tag="nux-apple-v${runtime_version}"', self.publisher)

    def test_packaged_consumers_cover_composed_behavior(self) -> None:
        self.assertIn("composed_script_asset.riv.base64", self.verifier)
        self.assertGreaterEqual(self.verifier.count("capi_metal_smoke.c"), 2)
        self.assertGreaterEqual(self.verifier.count("capi_metal_smoke.swift"), 2)
        self.assertIn('"${composed_fixture}" --composed', self.verifier)
        self.assertNotIn("distribution_legacy_consumer.c", self.verifier)
        self.assertIn(
            'single_library "${full_framework}/macos-arm64_x86_64"', self.verifier
        )
        self.assertIn('= "arm64 x86_64"', self.verifier)
        self.assertIn("root_entries", self.verifier)
        self.assertIn('test "${entry_count}" = 2', self.verifier)
        self.assertIn("header-symbols", self.verifier)
        self.assertIn("slice-provenance", self.verifier)
        self.assertIn("size-baseline-apple-runtime-v0.4.0.json", self.verifier)
        self.assertIn('"schemaVersion": 2', self.verifier)
        self.assertIn('"deltasFromBaseline"', self.verifier)
        self.assertIn("check-nux-capi-surface.py", self.verifier)
        self.assertNotIn("-lnux_capi", self.verifier)

    def test_verifier_requires_the_product_extension_partition_and_header(self) -> None:
        product_partition = (
            'productExtension=${repo_root}/crates/nux-apple-product-extension/'
            'exports-v1-product-extension.txt'
        )
        self.assertEqual(self.verifier.count(product_partition), 2)
        self.assertIn(
            "module.modulemap nux_capi.generated.h nux_capi.h "
            "nux_capi_apple.h nux_machine.h nux_product_extension.h",
            self.verifier,
        )
        self.assertIn('header_contract="${verification_root}/public-contract.h"', self.verifier)
        self.assertIn(
            'nux_machine.h" > "${header_contract}"', self.verifier
        )
        self.assertIn('"${header_contract}" \\', self.verifier)
        self.assertLess(
            self.verifier.index('header_contract='),
            self.verifier.index('header-symbols'),
        )

    def test_packaged_c_and_swift_consumers_link_the_product_entrypoint(self) -> None:
        self.assertGreaterEqual(
            self.verifier.count("product_extension_consumer.c"), 2
        )
        self.assertGreaterEqual(
            self.verifier.count("product_extension_consumer.swift"), 2
        )
        self.assertIn(
            '"${consumer_root}/c-product-extension-consumer"', self.verifier
        )
        self.assertIn(
            '"${consumer_root}/c-product-extension-consumer-ios"',
            self.verifier,
        )
        self.assertIn(
            '"${consumer_root}/swift-product-extension-consumer"', self.verifier
        )
        self.assertIn(
            '"${consumer_root}/swift-product-extension-consumer-ios"',
            self.verifier,
        )
        self.assertIn("max(pathlib.Path(c_behavior).stat().st_size", self.verifier)
        self.assertIn("max(pathlib.Path(swift_behavior).stat().st_size", self.verifier)

    def test_product_extension_owns_the_only_shipping_provenance_record(self) -> None:
        extension_build = (
            REPO_ROOT / "crates/nux-apple-product-extension/build.rs"
        ).read_text()
        extension_source = (
            REPO_ROOT / "crates/nux-apple-product-extension/src/lib.rs"
        ).read_text()
        capi_build = (REPO_ROOT / "crates/nux-capi/build.rs").read_text()
        self.assertIn(
            'NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE="nux-apple-product-extension"',
            self.builder,
        )
        self.assertIn('"rootPackage":"nux-apple-product-extension"', extension_build)
        self.assertIn(
            "NUX_APPLE_PRODUCT_EXTENSION_BUILD_PROVENANCE", extension_build
        )
        self.assertIn(
            'env!("NUX_APPLE_PRODUCT_EXTENSION_BUILD_PROVENANCE")',
            extension_source,
        )
        self.assertIn("NUX_RUNTIME_DISTRIBUTION_ROOT_PACKAGE", capi_build)
        self.assertIn("dependency-of:{distribution_root}", capi_build)

    def test_packaged_consumers_cover_portable_scheduling_and_presentation_ack(self) -> None:
        symbols = {
            "nux_player_acknowledge_presented",
            "nux_player_step_result_scheduling",
        }
        self.assertTrue(symbols.issubset(self.portable_exports))
        self.assertTrue(symbols.isdisjoint(self.apple_exports))
        self.assertIn(
            "NuxPlayerSchedulingInfo",
            {record["name"] for record in self.abi_layout["types"]},
        )
        for consumer in (
            REPO_ROOT / "crates/nux-capi/smoke/distribution_consumer.c",
            REPO_ROOT / "crates/nux-capi/smoke/distribution_consumer.swift",
        ):
            source = consumer.read_text()
            for symbol in symbols:
                self.assertIn(symbol, source)

    def test_release_size_budgets_are_frozen_for_both_artifacts(self) -> None:
        self.assertEqual(self.size_budgets["mode"], "release")
        self.assertEqual(
            set(self.size_budgets["maximums"]), {"full-apple", "ios-only"}
        )
        self.assertEqual(self.size_baseline["releaseTag"], "apple-runtime-v0.4.0")
        self.assertEqual(
            self.size_baseline["sourceRevision"],
            "e2c8ecff2cd80f47b07909888a5fb3699593348d",
        )
        mebibyte = 1024 * 1024
        half_mebibyte = 512 * 1024
        quarter_mebibyte = mebibyte // 4
        expected = {
            "full-apple": {
                "compressedBytes": 21 * mebibyte + 3 * quarter_mebibyte,
                "expandedBytes": 51 * mebibyte,
                "representativeLinkedBytes": {
                    "c-macos-arm64": 6 * mebibyte + half_mebibyte,
                    "swift-macos-arm64": 6 * mebibyte + half_mebibyte,
                },
                "sliceBytes": {
                    "aarch64-apple-darwin": 9 * mebibyte + half_mebibyte,
                    "aarch64-apple-ios": 9 * mebibyte + half_mebibyte,
                    "aarch64-apple-ios-sim": 9 * mebibyte + half_mebibyte,
                    "x86_64-apple-darwin": 10 * mebibyte,
                    "x86_64-apple-ios": 10 * mebibyte,
                },
            },
            "ios-only": {
                "compressedBytes": 13 * mebibyte + quarter_mebibyte,
                "expandedBytes": 31 * mebibyte,
                "representativeLinkedBytes": {
                    "c-ios-arm64": 6 * mebibyte + half_mebibyte,
                    "swift-ios-arm64": 6 * mebibyte + half_mebibyte,
                },
                "sliceBytes": {
                    "aarch64-apple-ios": 9 * mebibyte + half_mebibyte,
                    "aarch64-apple-ios-sim": 9 * mebibyte + half_mebibyte,
                    "x86_64-apple-ios": 10 * mebibyte,
                },
            },
        }
        self.assertEqual(self.size_budgets["maximums"], expected)

    def test_release_documentation_describes_the_authored_data_root(self) -> None:
        release_document = (
            REPO_ROOT / "docs/nux-capi-apple-release.md"
        ).read_text()
        self.assertIn("rooted at `nux-apple-product-extension`", release_document)
        self.assertIn("three disjoint symbol partitions", release_document)
        self.assertIn("qualified v0.6.0", release_document)
        self.assertNotIn("rooted directly in `nux-capi`", release_document)

    def test_pr_ci_runs_distribution_contract_tests_when_tooling_changes(self) -> None:
        c_abi_lane = self.pipeline_lane(':linux: C ABI smoke')
        calls = self.execute_pipeline_lane(c_abi_lane)
        self.assertEqual([call['argv'] for call in calls], [
            ['tools/bazel/install.sh'], ['make', 'nux-capi-pr-gate'],
        ])
        self.assertEqual(calls[-1]['rive'], '')
        for required_input in (
            "tools/build-nux-capi-xcframeworks.sh",
            "tools/publish-nux-capi-release.sh",
            "tools/verify-nux-capi-xcframeworks.sh",
            "tools/report-all.sh",
            "tools/check-nux-capi-exports.sh",
            "tools/luau_bytecode_contract.py",
            "tools/test_nux_capi_distribution.py",
            "tools/test_apple_runtime_contract.py",
            "tools/test_apple_runtime_input_digest.py",
            "tools/test_slim_runtime_distribution.py",
            "crates/nux-luau-vm/src/bytecode/mod.rs",
        ):
            with self.subTest(required_input=required_input):
                self.assertTrue(self.changed_input_matches(required_input, c_abi_lane['if_changed']))
        self.assertTrue(self.changed_input_matches('.buildkite/lanes.json', c_abi_lane['if_changed']))
        self.assertTrue(self.changed_input_matches('tools/bazel/pipeline.py', c_abi_lane['if_changed']))

    def test_layout_checker_uses_a_cross_platform_clang_driver(self) -> None:
        with mock.patch.object(self.layout_checker.sys, "platform", "darwin"):
            self.assertEqual(
                self.layout_checker.clang_command(), ["xcrun", "clang"]
            )
        with mock.patch.object(self.layout_checker.sys, "platform", "linux"):
            self.assertEqual(
                self.layout_checker.clang_command(), ["clang", "-D__APPLE__"]
            )

    def test_apple_checker_builds_the_product_extension_root(self) -> None:
        self.assertIn("-p nux-apple-product-extension", self.apple_checker)
        self.assertIn("--features apple-runtime", self.apple_checker)
        self.assertIn("libnux_apple_product_extension.a", self.apple_checker)
        self.assertIn("nux-project-data", self.apple_checker)
        self.assertNotIn(
            "nuxie-product-scripting|nuxie-project-data", self.apple_checker
        )
        self.assertGreaterEqual(
            self.apple_checker.count("product_extension_consumer.swift"), 1
        )
        self.assertGreaterEqual(
            self.apple_checker.count("product_extension_consumer.c"), 1
        )

    def test_apple_checker_rejects_luau_compiler_toolchain_leaks(self) -> None:
        for package in ("nux-luau-ast", "nux-luau-bytecode", "nux-luau-compiler"):
            self.assertIn(package, self.apple_checker)
        self.assertIn(
            "Luau source compiler toolchain leaked into bytecode-only Apple runtime",
            self.apple_checker,
        )

    def test_apple_checker_uses_the_ci_runtime_fixture_checkout(self) -> None:
        self.assertIn(
            'runtime_dir="${NUX_RUNTIME_DIR:-${RIVE_RUNTIME_DIR:-',
            self.apple_checker,
        )
        self.assertIn(
            'fixture="$runtime_dir/tests/unit_tests/assets/in_band_asset.riv"',
            self.apple_checker,
        )
        self.assertIn('if [[ ! -f "$fixture" ]]', self.apple_checker)
        self.assertNotIn(
            'fixture="${NUX_RUNTIME_DIR:-/Users/', self.apple_checker
        )
        apple_lane = self.pipeline_lane(':mac: Apple distribution compile')
        calls = self.execute_pipeline_lane(apple_lane)
        make_calls = [call for call in calls if call['argv'][0] == 'make']
        self.assertEqual([call['argv'] for call in make_calls], [
            ['make', 'fixtures'], ['make', 'feature-compile-gate-apple'],
        ])
        self.assertTrue(all(call['rive'] == '@checkout/rive-runtime' for call in make_calls))
        self.assertEqual([call['argv'] for call in calls if call['argv'][0] == 'git'], [
            ['git', 'clone', '--filter=blob:none', 'https://github.com/rive-app/rive-runtime.git', '@checkout/rive-runtime'],
            ['git', '-C', '@checkout/rive-runtime', 'checkout', self.pipeline['env']['RIVE_RUNTIME_REF']],
        ])

        with tempfile.TemporaryDirectory() as temporary_dir:
            temporary_path = Path(temporary_dir)
            runtime_dir = temporary_path / "missing-runtime"
            runtime_dir.mkdir()
            stub_dir = temporary_path / "bin"
            stub_dir.mkdir()
            rustup_marker = temporary_path / "rustup-was-run"
            rustup_stub = stub_dir / "rustup"
            rustup_stub.write_text(
                '#!/bin/sh\nprintf reached > "$RUSTUP_MARKER"\nexit 97\n'
            )
            rustup_stub.chmod(0o755)
            environment = os.environ.copy()
            environment.pop("NUX_RUNTIME_DIR", None)
            environment.pop("CARGO_BIN", None)
            environment.pop("RUSTC_BIN", None)
            environment.update(
                {
                    "PATH": f"{stub_dir}:/usr/bin:/bin",
                    "RIVE_RUNTIME_DIR": str(runtime_dir),
                    "RUSTUP_MARKER": str(rustup_marker),
                }
            )
            result = subprocess.run(
                [str(REPO_ROOT / "tools/check-nux-capi-apple.sh")],
                cwd=REPO_ROOT,
                env=environment,
                text=True,
                capture_output=True,
            )
            rustup_was_run = rustup_marker.exists()

        self.assertEqual(result.returncode, 2)
        self.assertIn(
            f"missing Apple smoke fixture: {runtime_dir}/tests/unit_tests/assets/in_band_asset.riv",
            result.stderr,
        )
        self.assertFalse(rustup_was_run)

    def test_distribution_gates_report_every_independent_verdict(self) -> None:
        contract_gate = self.makefile.split(
            "nux-capi-distribution-contract-gate:", 1
        )[1].split("\n\n", 1)[0]
        self.assertIn('tools/report-all.sh "nux-capi-distribution-contract"', contract_gate)
        for target in (
            "nux-capi-layout-contract",
            "nux-capi-surface-contract",
            "nux-capi-distribution-contract-test",
        ):
            self.assertIn(target, contract_gate)

        pr_gate = self.makefile.split("nux-capi-pr-gate:", 1)[1].split(
            "\n\n", 1
        )[0]
        self.assertIn('tools/report-all.sh "nux-capi-pr"', pr_gate)
        self.assertIn("capi-smoke", pr_gate)
        self.assertIn("nux-capi-distribution-contract-gate", pr_gate)

        result = subprocess.run(
            [
                str(REPO_ROOT / "tools/report-all.sh"),
                "distribution-probe",
                "first verdict",
                "printf first; exit 7",
                "second verdict",
                "printf second; exit 9",
            ],
            cwd=REPO_ROOT,
            text=True,
            capture_output=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("first", result.stdout)
        self.assertIn("second", result.stdout)
        self.assertIn("2 of 2 checks failed", result.stderr)

    def test_apple_dependency_guards_accept_clean_trees_and_reject_forbidden_crates(self) -> None:
        script = str(REPO_ROOT / "tools/check-nux-capi-apple.sh")
        clean_tree = "\n".join(
            [
                "nux-apple-product-extension v0.15.0",
                "├── nux-capi v0.15.0",
                "│   ├── nux-luau-vm v0.15.0",
                "│   ├── nux-project-data v0.15.0",
                "│   └── nux-script-signature v0.15.0",
                "└── my-libhydrogen v0.15.0",
                "",
            ]
        )

        def run_guard(tree: str) -> subprocess.CompletedProcess[str]:
            return subprocess.run(
                [script, "--check-tree", "aarch64-apple-ios"],
                input=tree,
                cwd=REPO_ROOT,
                text=True,
                encoding="utf-8",
                capture_output=True,
            )

        ok = run_guard(clean_tree)
        self.assertEqual(ok.returncode, 0, f"clean tree rejected: {ok.stderr}")
        self.assertEqual(ok.stderr, "")

        missing = run_guard("nux-apple-product-extension v0.15.0\n└── nux-capi v0.15.0\n")
        self.assertEqual(missing.returncode, 4)
        self.assertIn("missing nux-capi or nux-project-data", missing.stderr)

        forbidden_cases = [
            ("nux-apple-runtime v0.15.0", "retired product/runtime package leaked"),
            ("nux-container v0.15.0", "retired product/runtime package leaked"),
            ("nuxie-apple-adapter v0.15.0", "retired product/runtime package leaked"),
            ("nuxie-product v0.15.0", "retired product/runtime package leaked"),
            ("nuxie-product-scripting v0.15.0", "retired product/runtime package leaked"),
            ("nux-audio v0.15.0", "retired audio decoder or charset crate leaked"),
            ("symphonia-core v0.5.5", "retired audio decoder or charset crate leaked"),
            ("symphonia-metadata v0.5.4", "retired audio decoder or charset crate leaked"),
            ("encoding_rs v0.8.35", "retired audio decoder or charset crate leaked"),
            ("moxcms v0.8.1", "optional software ICC color-management crate leaked"),
            ("pxfm v0.1.0", "optional software ICC color-management crate leaked"),
            ("nux-luau-ast v0.15.0", "Luau source compiler toolchain leaked"),
            ("nux-luau-bytecode v0.15.0", "Luau source compiler toolchain leaked"),
            ("nux-luau-compiler v0.15.0", "Luau source compiler toolchain leaked"),
            ("nux-luau-common v0.15.0", "nux-luau-common leaked"),
            ("libhydrogen v0.4.6", "C libhydrogen leaked"),
            ("libhydrogen-sys v0.9.4", "C libhydrogen leaked"),
        ]
        for crate_line, expected_error in forbidden_cases:
            for prefix in ("├── ", "└── ", ""):
                res = run_guard(f"{clean_tree}{prefix}{crate_line}\n")
                self.assertEqual(
                    res.returncode,
                    4,
                    f"expected exit 4 for {prefix}{crate_line!r}, got {res.returncode} ({res.stderr!r})",
                )
                self.assertIn(expected_error, res.stderr)
                self.assertNotIn("warning:", res.stderr.lower())

    def test_apple_modulemap_exposes_nux_machine_c_with_framework_autolinks(self) -> None:
        modulemap = (
            REPO_ROOT / "crates/nux-apple-product-extension/include/module.modulemap"
        ).read_text(encoding="utf-8")
        self.assertIn("module NuxMachineC {", modulemap)
        machine_block = modulemap.split("module NuxMachineC {", 1)[1].split("}", 1)[0]
        self.assertIn('header "nux_machine.h"', machine_block)
        for framework in (
            "Foundation",
            "QuartzCore",
            "Metal",
            "CoreGraphics",
            "ImageIO",
            "CoreVideo",
            "Security",
        ):
            self.assertIn(f'link framework "{framework}"', machine_block)
        self.assertIn("nux_machine.h", self.apple_checker)


if __name__ == "__main__":
    unittest.main()
