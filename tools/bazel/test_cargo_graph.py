import pathlib
import tempfile
import unittest
import json
import subprocess
import tomllib
import os
import shutil
from unittest.mock import patch

from cargo_graph import collect_packages, resolve_features, resolve_native_features, cfg_matches, write_registry_workspace
from emit import ORACLE_TEST_PACKAGES, dependency_expression, feature_expression, render_package


class CargoGraphTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = pathlib.Path(self.temp.name)

    def package(self, name, body):
        directory = self.root / name
        directory.mkdir()
        manifest = directory / "Cargo.toml"
        manifest.write_text(f'[package]\nname = "{name}"\nversion = "0.1.0"\n' + body)
        return manifest

    def test_optional_and_weak_dependency_features(self):
        manifests = [
            self.package("root", '[features]\nweak = ["dep?/extra"]\nstrong = ["dep:dep", "dep?/extra"]\n[dependencies]\ndep = { path = "../dep", optional = true, default-features = false }\n'),
            self.package("dep", '[features]\ndefault = ["forbidden"]\nforbidden = []\nextra = []\n'),
        ]
        packages = collect_packages(manifests)
        weak = resolve_features(packages, {"root": ["weak"]})
        self.assertEqual(weak.features["dep"], set())
        strong = resolve_features(packages, {"root": ["strong"]})
        self.assertEqual(strong.features["dep"], {"extra"})

    def test_dependency_dev_features_are_only_enabled_for_test_roots(self):
        manifests = [
            self.package("root", '[dependencies]\ndep = { path = "../dep" }\n[dev-dependencies]\nprobe = { path = "../probe", features = ["root-tests"], default-features = false }\n'),
            self.package("dep", '[dev-dependencies]\nprobe = { path = "../probe", features = ["dependency-tests"], default-features = false }\n'),
            self.package("probe", '[features]\nroot-tests = []\ndependency-tests = []\n'),
        ]
        packages = collect_packages(manifests)
        graph = resolve_features(packages, {"root": []}, include_dev=True)
        self.assertEqual(graph.features["probe"], {"root-tests"})
        self.assertEqual(graph.dependencies("dep", ("dev-dependencies",)), [])
        graph = resolve_features(packages, {"root": [], "dep": []}, include_dev=True)
        self.assertEqual(graph.features["probe"], {"root-tests", "dependency-tests"})

    def test_optional_build_dependencies_follow_selected_features(self):
        manifest = self.package("root", '[features]\ngenerate = ["dep:bindgen"]\n[build-dependencies]\ncc = "1"\nbindgen = { version = "1", optional = true }\n')
        (manifest.parent / "build.rs").write_text("fn main() {}")
        packages = collect_packages([manifest])
        for features, expected in (([], ["cc"]), (["generate"], ["bindgen", "cc"])):
            graph = resolve_features(packages, {"root": features})
            rendered = render_package(packages["root"], {"": graph}, lambda name, _: "//root:" + name)
            expression = next(line.strip()[len("deps = "):-1] for line in rendered.splitlines() if line.strip().startswith("deps = "))
            actual = eval(expression, {"__builtins__": {}, "crate_deps": lambda aliases, **_: aliases})
            self.assertEqual(actual, expected)

    def test_unit_tests_receive_the_wrapped_crates_features(self):
        # rules_rust recompiles the wrapped crate using rust_test's own feature
        # attributes; it does not inherit rust_library/rust_binary features.
        for kind, source_name in (("library", "lib.rs"), ("binary", "main.rs")):
            manifest = self.package(kind, '[features]\ndefault = ["enabled"]\nenabled = []\n')
            (manifest.parent / "src").mkdir()
            (manifest.parent / "src" / source_name).write_text("fn main() {}")
            packages = collect_packages([manifest])
            for selected in ([], ["default"]):
                graph = resolve_features(packages, {kind: selected}, include_dev=True)
                rendered = render_package(packages[kind], {"test": graph}, lambda name, _: "//root:" + name)
                unit_rule = next(block for block in rendered.split("rust_test(")[1:]
                                 if f'name = "{kind}__unit_test"' in block.split(")", 1)[0])
                features = next(line.strip()[len("crate_features = "):-1]
                                for line in unit_rule.splitlines() if line.strip().startswith("crate_features = "))
                self.assertEqual(json.loads(features), sorted(graph.features[kind]))

    def test_provenance_inputs_are_scoped_to_distribution_build_scripts(self):
        provenance_input = object()
        for name in ("nux-capi", "nux-apple-product-extension", "ordinary"):
            manifest = self.package(name, "")
            (manifest.parent / "build.rs").write_text("fn main() {}")
            package = collect_packages([manifest])[name]
            graph = resolve_features({name: package}, {name: []})
            for owner in (None, "@source//crates/" + name):
                rendered = render_package(package, {"": graph}, lambda name, _: "//root:" + name,
                                          source_owner=owner)
                scripts = []
                def ignore(*args, **kwargs):
                    pass
                scope = {"load": ignore, "package": ignore, "exports_files": ignore,
                         "filegroup": ignore, "glob": lambda *args, **kwargs: [],
                         "source_path": lambda *args: "crates/" + name,
                         "provenance_env_file": lambda: provenance_input,
                         "all_crate_deps": lambda **kwargs: [],
                         "cargo_build_script": lambda **kwargs: scripts.append(kwargs)}
                exec(rendered, scope)
                self.assertEqual(len(scripts), 1)
                expected = [] if name == "ordinary" else [provenance_input]
                self.assertEqual(scripts[0].get("build_script_env_files", []), expected)
                self.assertTrue(rendered.endswith("\n"))
                self.assertFalse(rendered.endswith("\n\n"))

    def test_cpp_probe_sources_are_run_time_data_for_fingerprinting_tests_only(self):
        # Probe differentials hash the probe's build inputs when they run; the
        # inputs must reach the test runfiles without becoming compile inputs.
        for name in ("nux-runtime", "ordinary"):
            manifest = self.package(name, "")
            (manifest.parent / "src").mkdir()
            (manifest.parent / "src/lib.rs").write_text("")
            (manifest.parent / "tests").mkdir()
            (manifest.parent / "tests/probe.rs").write_text("")
            package = collect_packages([manifest])[name]
            graph = resolve_features({name: package}, {name: []}, include_dev=True)
            for owner, label in ((None, "//:cpp_probe_sources"), ("@source//crates/" + name, "@source//:cpp_probe_sources")):
                rendered = render_package(package, {"test": graph}, lambda name, _: "//root:" + name,
                                          fixture_labels=["//:fixtures"], source_owner=owner)
                libraries, tests = [], []
                def ignore(*args, **kwargs):
                    pass
                class StarlarkDict(dict):
                    def items(self):
                        return list(super().items())
                scope = {"load": ignore, "package": ignore, "exports_files": ignore, "dict": StarlarkDict,
                         "filegroup": ignore, "glob": lambda *args, **kwargs: [],
                         "source_path": lambda *args: "crates/" + name,
                         "all_crate_deps": lambda **kwargs: [], "crate_deps": lambda *args, **kwargs: [],
                         "rust_library": lambda **kwargs: libraries.append(kwargs),
                         "rust_test": lambda **kwargs: tests.append(kwargs)}
                exec(rendered, scope)
                # The unit tests, the oracle tests for a package that has them,
                # and the integration test.
                self.assertEqual(len(tests), 3 if name in ORACLE_TEST_PACKAGES else 2)
                for test in tests:
                    self.assertEqual(label in test["data"], name == "nux-runtime")
                for target in libraries + tests:
                    self.assertNotIn(label, target.get("compile_data", []))

    def test_tests_run_with_their_build_scripts_out_dir_as_cargo_runs_them(self):
        # Cargo runs a package's tests with its build script's OUT_DIR set;
        # Bazel sets it only while compiling, so the generator hands each
        # test the script's output directory and names it OUT_DIR.
        for name, has_build in (("scripted", True), ("plain", False)):
            manifest = self.package(name, "")
            (manifest.parent / "src").mkdir()
            (manifest.parent / "src/lib.rs").write_text("")
            (manifest.parent / "tests").mkdir()
            (manifest.parent / "tests/artifact.rs").write_text("")
            if has_build:
                (manifest.parent / "build.rs").write_text("fn main() {}")
            package = collect_packages([manifest])[name]
            graph = resolve_features({name: package}, {name: []}, include_dev=True)
            rendered = render_package(package, {"test": graph}, lambda name, _: "//root:" + name,
                                      fixture_labels=["//:fixtures"])
            tests = []
            def ignore(*args, **kwargs):
                pass
            class StarlarkDict(dict):
                def items(self):
                    return list(super().items())
            scope = {"load": ignore, "package": ignore, "exports_files": ignore, "dict": StarlarkDict,
                     "filegroup": ignore, "glob": lambda *args, **kwargs: [],
                     "source_path": lambda *args: "crates/" + name,
                     "provenance_env_file": lambda: None,
                     "all_crate_deps": lambda **kwargs: [], "crate_deps": lambda *args, **kwargs: [],
                     "rust_library": ignore, "cargo_build_script": ignore,
                     "rust_test": lambda **kwargs: tests.append(kwargs)}
            exec(rendered, scope)
            self.assertEqual(len(tests), 2)
            script = ":" + name + "__test__build_script"
            for test in tests:
                if has_build:
                    self.assertIn(script, test["data"])
                    self.assertEqual(test["env"], {"OUT_DIR": "$(rootpath " + script + ")"})
                else:
                    self.assertNotIn("env", test)

    def test_renderer_unit_tests_run_on_one_thread(self):
        # The renderer's unit tests read process-global Metal state its other
        # tests write; every Bazel run gives them one test thread.
        for name in ("nux-renderer", "ordinary"):
            manifest = self.package(name, "")
            (manifest.parent / "src").mkdir()
            (manifest.parent / "src/lib.rs").write_text("")
            package = collect_packages([manifest])[name]
            graph = resolve_features({name: package}, {name: []}, include_dev=True)
            rendered = render_package(package, {"test": graph}, lambda name, _: "//root:" + name,
                                      fixture_labels=["//:fixtures"])
            tests = []
            def ignore(*args, **kwargs):
                pass
            scope = {"load": ignore, "package": ignore, "exports_files": ignore,
                     "filegroup": ignore, "glob": lambda *args, **kwargs: [],
                     "source_path": lambda *args: "crates/" + name,
                     "all_crate_deps": lambda **kwargs: [], "crate_deps": lambda *args, **kwargs: [],
                     "rust_library": ignore, "rust_test": lambda **kwargs: tests.append(kwargs)}
            exec(rendered, scope)
            self.assertEqual(len(tests), 1)
            self.assertEqual(tests[0].get("env", {}).get("RUST_TEST_THREADS"),
                             "1" if name == "nux-renderer" else None)

    def test_renderer_compiles_no_other_package_source(self):
        # Shared scene builders arrive through dependencies' test-support
        # features, so no package names another package's test sources.
        manifest = self.package("nux-renderer", "")
        (manifest.parent / "src").mkdir()
        (manifest.parent / "src/lib.rs").write_text("")
        package = collect_packages([manifest])["nux-renderer"]
        graph = resolve_features({"nux-renderer": package}, {"nux-renderer": []})
        for owner in (None, "@source//crates/nux-renderer"):
            rendered = render_package(package, {"": graph}, lambda name, _: "//root:" + name,
                                      fixture_labels=["//:fixtures"], source_owner=owner)
            self.assertNotIn("tests/support", rendered)
            self.assertNotIn("runtime_label", rendered)

    def test_target_features_do_not_cross_host_and_wasm(self):
        manifests = [
            self.package("root", '[target.\'cfg(target_arch = "wasm32")\'.dependencies]\ndep = { path = "../dep", features = ["browser"], default-features = false }\n[target.\'cfg(not(target_arch = "wasm32"))\'.dependencies]\ndep = { path = "../dep", features = ["native"], default-features = false }\n'),
            self.package("dep", '[features]\nbrowser = []\nnative = []\n'),
        ]
        packages = collect_packages(manifests)
        self.assertEqual(resolve_features(packages, {"root": []}, platform="wasm").features["dep"], {"browser"})
        self.assertEqual(resolve_features(packages, {"root": []}, platform="native").features["dep"], {"native"})

    def test_native_windows_predicates_match_the_msvc_host_triple(self):
        with patch("cargo_graph.sys.platform", "win32"), patch("cargo_graph.host_platform.machine", return_value="AMD64"):
            self.assertTrue(cfg_matches('cfg(all(target_arch = "x86_64", target_vendor = "pc", target_os = "windows", target_env = "msvc"))', "native"))
            self.assertFalse(cfg_matches("cfg(unix)", "native"))

    def test_strong_dependency_feature_enables_implicit_local_feature(self):
        manifests = [
            self.package("root", '[features]\nextra = ["dep/extra"]\n[dependencies]\ndep = { path = "../dep", optional = true, default-features = false }\n'),
            self.package("dep", '[features]\nextra = []\n'),
        ]
        packages = collect_packages(manifests)
        graph = resolve_features(packages, {"root": ["extra"]})
        self.assertEqual(graph.features["root"], {"extra", "dep"})
        self.assertEqual(graph.features["dep"], {"extra"})

    def test_inherited_dependencies_and_registry_path_rewrite(self):
        (self.root / "Cargo.toml").write_text('[workspace]\n[workspace.package]\nedition = "2024"\n[workspace.dependencies]\nserde = { version = "1", features = ["derive"] }\n')
        manifests = [self.package("root", 'edition.workspace = true\n[dependencies]\nserde = { workspace = true, features = ["alloc"] }\ndep = { path = "../dep", default-features = false }\n'), self.package("dep", "")]
        packages = collect_packages(manifests)
        self.assertEqual(packages["root"].edition, "2024")
        self.assertEqual(packages["root"].dependencies[0].spec["features"], ["alloc", "derive"])
        source_lock = self.root / "Cargo.lock"
        source_lock.write_text("version = 4\n")
        destination = self.root / "registry"
        write_registry_workspace(packages, destination, source_lock)
        import tomllib
        emitted = tomllib.loads((destination / "root/Cargo.toml").read_text())
        self.assertEqual(emitted["dependencies"]["dep"]["path"], "../dep")
        self.assertEqual(emitted["dependencies"]["serde"]["features"], ["alloc", "derive"])

    def test_native_platform_features_and_optional_edges_stay_isolated(self):
        manifests = [
            self.package("root", '[target.\'cfg(target_os = "linux")\'.dependencies]\ndep = { path = "../dep", features = ["linux"], default-features = false }\n[target.\'cfg(target_os = "macos")\'.dependencies]\ndep = { path = "../dep", features = ["mac"], default-features = false }\n'),
            self.package("dep", '[features]\nlinux = []\nmac = ["dep:probe"]\n[dependencies]\nprobe = { path = "../probe", optional = true }\n'),
            self.package("probe", ""),
        ]
        packages = collect_packages(manifests)
        graph = resolve_native_features(packages, {"root": []})
        self.assertEqual(graph.platforms["linux"].features["dep"], {"linux"})
        self.assertEqual(graph.platforms["macos"].features["dep"], {"mac"})
        self.assertEqual(graph.platforms["linux"].dependencies("dep"), [])
        self.assertEqual([dep.local for dep in graph.platforms["macos"].dependencies("dep")], ["probe"])
        self.assertIn('"//bazel:linux": ["linux"]', feature_expression(graph, "dep"))
        self.assertIn('"//bazel:macos": ["mac"]', feature_expression(graph, "dep"))

    def test_portable_generation_is_identical_on_linux_and_macos(self):
        manifests = [self.package("root", '[target.\'cfg(target_os = "macos")\'.dependencies]\ndep = { path = "../dep", features = ["mac"], default-features = false }\n'), self.package("dep", '[features]\nmac = []\n')]
        packages = collect_packages(manifests)
        label_for = lambda name, variant: "//" + name + ":" + name
        outputs = []
        for host in ("linux", "darwin"):
            with patch("sys.platform", host):
                graph = resolve_native_features(packages, {"root": []})
                outputs.append(render_package(packages["root"], {"": graph}, label_for))
        self.assertEqual(outputs[0], outputs[1])

    def test_native_dependency_select_branches_are_concrete_lists(self):
        manifests = [self.package("root", '[target.\'cfg(target_os = "macos")\'.dependencies]\ndep = { path = "../dep" }\n'), self.package("dep", "")]
        packages = collect_packages(manifests)
        graph = resolve_native_features(packages, {"root": []})
        expression = dependency_expression(graph.dependencies("root"), "", lambda name, _: "//" + name + ":" + name,
                                           "bazel/cargo", "root", "@runtime_crates")

        def strict_select(branches):
            # Bazel rejects a select value nested inside another select. A
            # wrapper instead of a list makes this independent oracle catch it.
            for value in branches.values():
                self.assertIs(type(value), list)
            return ("selection", branches)

        _, branches = eval(expression, {"__builtins__": {}, "select": strict_select})
        self.assertEqual(branches["//bazel:macos"], ["//dep:dep"])
        self.assertEqual(branches["//bazel:linux"], [])

    def test_native_dependency_hoists_unconditional_deps_for_default_fallback(self):
        manifests = [
            self.package(
                "root",
                '[dependencies]\nshared = { path = "../shared" }\n'
                '[target.\'cfg(unix)\'.dependencies]\nunix_only = { path = "../unix_only" }\n'
                '[target.\'cfg(windows)\'.dependencies]\nwin_only = { path = "../win_only" }\n',
            ),
            self.package("shared", ""),
            self.package("unix_only", ""),
            self.package("win_only", ""),
        ]
        packages = collect_packages(manifests)
        graph = resolve_native_features(packages, {"root": []})
        expression = dependency_expression(
            graph.dependencies("root"), "", lambda name, _: "//" + name + ":" + name,
            "bazel/cargo", "root", "@runtime_crates",
        )
        # Evaluate the fallback ("//conditions:default", e.g. wasm) branch.
        wasm_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//conditions:default"]})
        macos_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//bazel:macos"]})
        win_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//bazel:windows"]})
        self.assertEqual(wasm_deps, ["//shared:shared"])
        self.assertEqual(macos_deps, ["//shared:shared", "//unix_only:unix_only"])
        self.assertEqual(win_deps, ["//shared:shared", "//win_only:win_only"])

    def test_native_dependency_deduplicates_overlapping_unconditional_and_platform_edges(self):
        manifests = [
            self.package(
                "root",
                '[dependencies]\nshared = { path = "../shared" }\n'
                '[target.\'cfg(target_os = "macos")\'.dependencies]\nshared = { path = "../shared", features = ["apple"] }\n',
            ),
            self.package("shared", '[features]\napple = []\n'),
        ]
        packages = collect_packages(manifests)
        graph = resolve_native_features(packages, {"root": []})
        expression = dependency_expression(
            graph.dependencies("root"), "", lambda name, _: "//" + name + ":" + name,
            "bazel/cargo", "root", "@runtime_crates",
        )
        macos_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//bazel:macos"]})
        wasm_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//conditions:default"]})
        self.assertEqual(macos_deps, ["//shared:shared"])
        self.assertEqual(wasm_deps, ["//shared:shared"])

    def test_native_dependency_does_not_hoist_native_enabled_optional_deps_into_wasm_fallback(self):
        manifests = [
            self.package(
                "root",
                '[target.\'cfg(not(target_arch = "wasm32"))\'.dependencies]\n'
                'mid = { path = "../mid", features = ["native_opt"] }\n'
                '[target.\'cfg(target_arch = "wasm32")\'.dependencies]\n'
                'mid = { path = "../mid" }\n',
            ),
            self.package(
                "mid",
                '[features]\nnative_opt = ["dep:opt_dep"]\n'
                '[dependencies]\n'
                'shared = { path = "../shared" }\n'
                'opt_dep = { path = "../opt_dep", optional = true }\n'
                '[target.\'cfg(unix)\'.dependencies]\n'
                'unix_only = { path = "../unix_only" }\n',
            ),
            self.package("shared", ""),
            self.package("opt_dep", ""),
            self.package("unix_only", ""),
        ]
        packages = collect_packages(manifests)
        graph = resolve_native_features(packages, {"root": []})
        expression = dependency_expression(
            graph.dependencies("mid"), "", lambda name, _: "//" + name + ":" + name,
            "bazel/cargo", "mid", "@runtime_crates",
        )
        wasm_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//conditions:default"]})
        macos_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//bazel:macos"]})
        win_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//bazel:windows"]})
        self.assertEqual(wasm_deps, ["//shared:shared"])
        self.assertEqual(macos_deps, ["//shared:shared", "//opt_dep:opt_dep", "//unix_only:unix_only"])
        self.assertEqual(win_deps, ["//shared:shared", "//opt_dep:opt_dep"])

    def test_single_platform_dependency_expression_deduplicates_conditional_feature_edges(self):
        manifests = [
            self.package(
                "root",
                '[dependencies]\n'
                'shared = { path = "../shared", default-features = false }\n'
                '[target.\'cfg(not(target_arch = "wasm32"))\'.dependencies]\n'
                'shared = { path = "../shared", default-features = false, features = ["native_decode"] }\n'
                'native_only = { path = "../native_only" }\n',
            ),
            self.package("shared", '[features]\nnative_decode = []\n'),
            self.package("native_only", ""),
        ]
        packages = collect_packages(manifests)
        graph = resolve_features(
            packages,
            {"root": []},
            platform={"target_arch": "x86_64", "target_os": "linux", "target_vendor": "unknown", "target_env": "gnu", "target_abi": ""},
        )
        expression = dependency_expression(
            graph.dependencies("root"), "vulkan", lambda name, suffix: f"//{name}:{name}__{suffix}",
            "bazel/cargo", "root", "@runtime_crates",
        )
        native_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//bazel:native"]})
        wasm_deps = eval(expression, {"__builtins__": {}, "select": lambda branches: branches["//conditions:default"]})
        self.assertEqual(native_deps, ["//shared:shared__vulkan", "//native_only:native_only__vulkan"])
        self.assertEqual(wasm_deps, ["//shared:shared__vulkan"])

    def test_single_platform_dependency_expression_omits_empty_conditional_select(self):
        manifests = [
            self.package(
                "root",
                '[dependencies]\n'
                'shared = { path = "../shared", default-features = false }\n'
                '[target.\'cfg(not(target_arch = "wasm32"))\'.dependencies]\n'
                'shared = { path = "../shared", default-features = false, features = ["native_decode"] }\n',
            ),
            self.package("shared", '[features]\nnative_decode = []\n'),
        ]
        packages = collect_packages(manifests)
        graph = resolve_features(
            packages,
            {"root": []},
            platform={"target_arch": "x86_64", "target_os": "linux", "target_vendor": "unknown", "target_env": "gnu", "target_abi": ""},
        )
        expression = dependency_expression(
            graph.dependencies("root"), "vulkan", lambda name, suffix: f"//{name}:{name}__{suffix}",
            "bazel/cargo", "root", "@runtime_crates",
        )
        self.assertEqual(expression, '["//shared:shared__vulkan"]')

    def test_registry_vendor_defaults_and_unused_features_do_not_pollute_product(self):
        manifests = [
            self.package("root", '[features]\nruntime = []\nunused = ["vendor/linked"]\n[dependencies]\nvendor = { path = "../vendor", default-features = false, features = ["loaded"] }\n'),
            self.package("vendor", '[features]\ndefault = ["linked"]\nloaded = []\nlinked = ["dep:probe"]\ntest-mode = ["testhelper/test-only"]\n[dependencies]\nprobe = { path = "../probe", optional = true }\n[dev-dependencies]\ntesthelper = { path = "../testhelper" }\n'),
            self.package("probe", ""),
            self.package("testhelper", '[features]\ntest-only = []\n'),
        ]
        packages = collect_packages(manifests)
        source_lock = self.root / "Cargo.lock"
        source_lock.write_text("version = 4\n")
        destination = self.root / "registry"
        write_registry_workspace(packages, destination, source_lock,
                                 workspace_members={"root"}, enabled_features={"root": {"runtime"}})
        metadata = json.loads(subprocess.check_output([
            "cargo", "metadata", "--manifest-path", str(destination / "Cargo.toml"),
            "--offline", "--format-version", "1",
        ], text=True, stderr=subprocess.DEVNULL))
        names = {package["id"]: package["name"] for package in metadata["packages"]}
        self.assertEqual({names[name] for name in metadata["workspace_members"]}, set(packages))
        resolved = {names[node["id"]]: set(node["features"]) for node in metadata["resolve"]["nodes"]}
        self.assertEqual(resolved["vendor"], {"default", "loaded"})
        vendor_node = next(node for node in metadata["resolve"]["nodes"] if names[node["id"]] == "vendor")
        self.assertEqual(vendor_node["deps"], [])
        self.assertNotIn("unused", resolved["root"])
        vendor = tomllib.loads((destination / "vendor/Cargo.toml").read_text())
        self.assertEqual(vendor["features"]["default"], [])
        self.assertEqual(vendor["features"]["__bazel_dependency_default"], ["linked"])
        self.assertEqual(vendor["features"]["test-mode"], [])
        self.assertNotIn("dev-dependencies", vendor)

        # An incoming edge requesting defaults must still get the dependency's
        # original default closure, even though its metadata root is inert.
        packages["root"].dependencies[0].spec["default-features"] = True
        write_registry_workspace(packages, destination, source_lock,
                                 workspace_members={"root"}, enabled_features={"root": {"runtime"}})
        metadata = json.loads(subprocess.check_output([
            "cargo", "metadata", "--manifest-path", str(destination / "Cargo.toml"),
            "--offline", "--format-version", "1",
        ], text=True, stderr=subprocess.DEVNULL))
        vendor_node = next(node for node in metadata["resolve"]["nodes"] if names[node["id"]] == "vendor")
        self.assertIn("linked", vendor_node["features"])
        self.assertEqual([names[dep["pkg"]] for dep in vendor_node["deps"]], ["probe"])

    def test_compile_time_includes_and_runtime_fixture_paths_survive_removed_sandbox(self):
        manifest = self.package("reader", "")
        package_dir = manifest.parent
        (package_dir / "src").mkdir()
        (package_dir / "fixture.txt").write_text("fixture authority")
        source = package_dir / "src/lib.rs"
        source.write_text('''
const INCLUDED: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/fixture.txt"));
#[test]
fn runtime_fixture_matches_compiled_authority() {
    let root = option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR"));
    assert_eq!(std::fs::read_to_string(std::path::Path::new(root).join("fixture.txt")).unwrap(), INCLUDED);
}
''')
        package = collect_packages([manifest])["reader"]
        graph = resolve_features({"reader": package}, {"reader": []})
        for owner in (None, "//reader"):
            rendered = render_package(package, {"test": graph}, lambda name, _: "//reader:" + name,
                                      source_owner=owner)
            self.assertIn('BAZEL_CARGO_MANIFEST_DIR = _source_dir', rendered)
        executable = self.root / "reader-test"
        subprocess.run(["rustc", "--test", str(source), "-o", str(executable)], check=True,
                       env={**os.environ, "CARGO_MANIFEST_DIR": str(package_dir), "BAZEL_CARGO_MANIFEST_DIR": "reader"})
        runfiles = self.root / "runfiles"
        (runfiles / "reader").mkdir(parents=True)
        shutil.copyfile(package_dir / "fixture.txt", runfiles / "reader/fixture.txt")
        shutil.rmtree(package_dir)
        subprocess.run([str(executable)], cwd=runfiles, check=True, stdout=subprocess.DEVNULL)

    def test_registry_workspace_removes_obsolete_generated_stubs(self):
        packages = collect_packages([self.package("root", ""), self.package("obsolete", "")])
        source_lock = self.root / "Cargo.lock"
        source_lock.write_text("version = 4\n")
        destination = self.root / "registry"
        write_registry_workspace(packages, destination, source_lock)
        authored = destination / "unrelated"
        authored.mkdir()
        (authored / "Cargo.toml").write_text('[package]\nname = "unrelated"\nversion = "0.1.0"\n')
        write_registry_workspace({"root": packages["root"]}, destination, source_lock)
        self.assertFalse((destination / "obsolete").exists())
        self.assertTrue((authored / "Cargo.toml").exists())
        self.assertEqual(tomllib.loads((destination / "Cargo.toml").read_text())["workspace"]["members"], ["root"])


if __name__ == "__main__":
    unittest.main()
