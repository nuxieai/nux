"""Emit per-crate rules_rust targets from resolved Cargo graphs."""

import json
from pathlib import Path
from dataclasses import replace


CONDITIONS = {
    'cfg(target_arch = "wasm32")': "wasm",
    'cfg(not(target_arch = "wasm32"))': "native",
    'cfg(all(target_arch = "wasm32", target_os = "unknown"))': "wasm",
    'cfg(not(all(target_arch = "wasm32", target_os = "unknown")))': "native",
    'cfg(target_vendor = "apple")': "apple",
    'cfg(any(target_os = "ios", target_os = "macos"))': "apple",
    'cfg(any(target_os = "macos", target_os = "ios"))': "apple",
    'cfg(any(target_os = "ios", target_os = "macos", target_os = "tvos", target_os = "visionos"))': "apple",
    'cfg(target_os = "android")': "android",
    'cfg(target_os = "macos")': "macos",
    'cfg(target_os = "linux")': "linux",
    'cfg(target_os = "ios")': "ios",
    "cfg(windows)": "windows",
    "cfg(unix)": "unix",
}

# These packages are procedural macros themselves, rather than libraries that
# depend on a derive macro. Cargo-deps helpers expose them separately.
PROC_MACROS = {"serde_derive", "thiserror-impl", "bytemuck_derive", "enum_dispatch", "zerocopy-derive"}

# Source-repository root inputs that a package's tests read at run time but
# never compile. Tests that spawn the pinned C++ probe hash its build inputs to
# reject stale binaries, so editing the probe reruns these tests without
# recompiling; a new package spawning the probe must be listed here.
TEST_DATA = {name: ["//:cpp_probe_sources"] for name in ("nux", "nux-binary", "nux-runtime")}
# The runtime's tree-by-command oracle (UNIV-7604) replays the C API crate's
# compiler-made fixtures.
TEST_DATA["nux-runtime"] += [
    "//crates/nux-capi:tests/fixtures/duo-twobindrel.nux",
    "//crates/nux-capi:tests/fixtures/emit-values-scene.nux",
]
# Packages whose unit tests share process-global native state and run on one
# thread in every Bazel run.
SERIAL_UNIT_TEST_PACKAGES = {"nux-renderer"}
# Packages whose unit tests include oracle sweeps: tests over a corpus of
# scenes, marked #[ignore = "oracle: ..."]. The unit test target leaves them
# out, as it leaves out every ignored test; a second target over the same
# crate runs only them (--ignored), each target under its own time limit.
# That target compiles with ORACLE_TEST_CFG set, so a test that is ignored
# for another reason (an upstream hidden sweep, run only on request) writes
# #[cfg_attr(not(nuxie_oracle_tests), ignore = "...")] and runs in neither.
ORACLE_TEST_PACKAGES = {"nux-runtime"}
ORACLE_TEST_CFG = "nuxie_oracle_tests"


def quoted(value):
    return json.dumps(value, sort_keys=True)


def native_select(expressions, conditions_repo=""):
    """Emit one target selection without unifying incompatible platform cuts."""
    if len(set(expressions.values())) == 1:
        return next(iter(expressions.values()))
    entries = [quoted(conditions_repo + "//bazel:" + platform) + ": " + expression
               for platform, expression in sorted(expressions.items())]
    entries.append('"//conditions:default": []')
    return "select({" + ", ".join(entries) + "})"


def feature_expression(graph, package, conditions_repo=""):
    if hasattr(graph, "platforms"):
        return native_select({platform: quoted(sorted(selected.features[package]))
                              for platform, selected in graph.platforms.items()}, conditions_repo)
    return quoted(sorted(graph.features[package]))


def dependency_expression(dependencies, variant, label_for, registry_prefix, package, registry_repo, conditions_repo="", host=False):
    if hasattr(dependencies, "platforms"):
        raw_branches = {
            platform: dependency_expression(
                [replace(dep, condition=None) for dep in selected],
                variant, label_for, registry_prefix, package, registry_repo, conditions_repo, host,
            )
            for platform, selected in dependencies.platforms.items()
        }
        if len(set(raw_branches.values())) == 1:
            return next(iter(raw_branches.values()))

        # Hoist unconditional non-optional dependencies present on every native
        # platform outside the platform select so non-native targets (such as
        # Wasm) still receive unconditional crate dependencies while platform-
        # gated or feature-optional edges remain inside the select.
        def emitted_key(dep):
            if dep.local == package:
                return None
            if dep.package in PROC_MACROS and dep.local is None:
                return None
            return ("local", dep.local) if dep.local else ("ext", dep.alias)

        platform_lists = list(dependencies.platforms.values())
        unconditional_keys = (
            set.intersection(*({k for dep in selected
                                if dep.condition is None
                                and not dep.spec.get("optional", False)
                                and (k := emitted_key(dep)) is not None}
                               for selected in platform_lists))
            if platform_lists else set()
        )
        common_deps = []
        seen_common = set()
        for dep in (platform_lists[0] if platform_lists else ()):
            key = emitted_key(dep)
            if (dep.condition is None and not dep.spec.get("optional", False)
                    and key in unconditional_keys and key not in seen_common):
                common_deps.append(dep)
                seen_common.add(key)
        common_expr = dependency_expression(common_deps, variant, label_for, registry_prefix,
                                            package, registry_repo, conditions_repo, host)
        # Each platform graph already evaluated the original Cargo predicate.
        # Bazel select branches must be concrete lists, so do not nest the
        # original edge select inside the encompassing platform select.
        # Subtract every hoisted label from every branch (even if a platform
        # also carries a platform-gated duplicate of the same dependency).
        platform_expr = native_select({
            platform: dependency_expression(
                [replace(dep, condition=None) for dep in selected
                 if emitted_key(dep) not in unconditional_keys],
                variant, label_for, registry_prefix, package, registry_repo, conditions_repo, host,
            )
            for platform, selected in dependencies.platforms.items()
        }, conditions_repo)
        if common_expr == "[]":
            return platform_expr
        if platform_expr == "[]":
            return common_expr
        return f"{common_expr} + {platform_expr}"
    groups = {}
    for dep in dependencies:
        if dep.local == package:
            continue
        if dep.package in PROC_MACROS and dep.local is None:
            continue
        groups.setdefault(dep.condition, []).append(dep)
    unconditional = groups.get(None, ())
    unconditional_local = {label_for(dep.local, "host" if host else variant) for dep in unconditional if dep.local}
    unconditional_external = {dep.alias for dep in unconditional if dep.local is None}
    pieces = []
    for condition, selected in groups.items():
        if condition and condition not in CONDITIONS:
            raise ValueError(f"unmapped Bazel target condition {condition}")
        local = sorted({label_for(dep.local, "host" if host else variant) for dep in selected if dep.local}
                       - (unconditional_local if condition else set()))
        external = sorted({dep.alias for dep in selected if dep.local is None}
                          - (unconditional_external if condition else set()))
        parts = []
        if local:
            parts.append(quoted(local))
        if external:
            parts.append(f"crate_deps({quoted(external)}, package_name = {quoted(registry_prefix + '/' + package)})")
        if not parts:
            continue
        expression = " + ".join(parts)
        if condition:
            label = conditions_repo + "//bazel:" + CONDITIONS[condition]
            expression = f"select({{{quoted(label)}: {expression}, \"//conditions:default\": []}})"
        pieces.append(expression)
    return " + ".join(pieces) or "[]"


def render_package(package, graphs, label_for, registry_prefix="bazel/cargo", registry_repo="@runtime_crates", conditions_repo="", fixture_labels=None, unit_tests=True, integration_tests=True, source_owner=None, examples=False, test_tags=(), product_tags=()):
    """Return one BUILD file for the package and named feature graph variants.

    graphs maps suffixes to FeatureGraph instances; an empty suffix is Cargo's
    default product. label_for(package_name, suffix) supplies repository-aware
    local labels. source_owner can identify an external source-owning package
    (for example @nux//crates/nux-runtime), letting a connected graph
    compile those sources against its own registry dependencies. test_tags
    and product_tags declare the platforms needed by test and product rules.
    """
    fixtures = fixture_labels or []
    lines = [
        "# Generated by tools/bazel/generate.py from Cargo manifests.",
        f'load("{registry_repo}//:defs.bzl", "all_crate_deps", "crate_deps")',
        'load("@rules_rust//cargo:defs.bzl", "cargo_build_script")',
        'load("@rules_rust//rust:defs.bzl", "rust_binary", "rust_library", "rust_lint_config", "rust_shared_library", "rust_static_library", "rust_test")',
        'package(default_visibility = ["//visibility:public"])',
    ]
    source_repo = source_owner.split("//", 1)[0] if source_owner else ""
    provenance = package.name in ("nux-capi", "nux-apple-product-extension")
    helpers = ', "provenance_env_file"' if provenance else ''
    lines.insert(-1, 'load(' + quoted(source_repo + '//bazel:source-path.bzl') + ', "source_path"' + helpers + ')')
    lines.append('_source_dir = source_path(' + (quoted(source_owner + ':Cargo.toml') if source_owner else '') + ')')
    if source_owner:
        lines.extend([
            '_sources = ' + quoted([source_owner + ':rust_sources']),
            '_compile_data = ' + quoted([source_owner + ':source_inputs', *fixtures]),
            '_build_sources = ' + quoted([source_owner + ':build_sources']),
            '_build_data = ' + quoted([source_owner + ':source_inputs']),
            '_test_sources = ' + quoted([source_owner + ':test_sources']),
            '_example_sources = ' + quoted([source_owner + ':example_sources']),
        ])
    else:
        lines.extend([
            '_package_inputs = glob(["**"], exclude = ["**/BUILD.bazel", "target/**", "__pycache__/**", "dist/**", "lean/**"], allow_empty = True)',
            'exports_files(_package_inputs)',
            '_sources = glob(["src/**/*.rs"], allow_empty = True)',
            '_compile_data = _package_inputs + ' + quoted(fixtures),
            '_build_sources = glob(["build.rs", "src/**/*.rs"], allow_empty = True)',
            '_build_data = _package_inputs',
            '_test_sources = glob(["tests/**/*.rs"], allow_empty = True)',
            '_example_sources = glob(["examples/**/*.rs"], allow_empty = True)',
            'filegroup(name = "rust_sources", srcs = _sources)',
            'filegroup(name = "build_sources", srcs = _build_sources)',
            'filegroup(name = "source_inputs", srcs = _compile_data + [source for source in _build_data if source not in _compile_data])',
            'filegroup(name = "test_sources", srcs = _test_sources)',
            'filegroup(name = "example_sources", srcs = _example_sources)',
        ])
    lines.append('')
    lints = package.manifest.get("lints", {})
    lint_attributes = []
    for kind in ("rust", "clippy", "rustdoc"):
        levels = {}
        for name, spec in lints.get(kind, {}).items():
            levels[name] = spec if isinstance(spec, str) else spec["level"]
        if levels:
            lint_attributes.append("    " + ("rustc" if kind == "rust" else kind) + " = " + quoted(levels) + ",")
    if lint_attributes:
        lines.extend(['rust_lint_config(', '    name = "cargo_lints",', *lint_attributes, ')', ''])
    def source(path):
        return source_owner + ':' + path if source_owner else path

    lib = package.manifest.get("lib", {})
    crate_root = lib.get("path", "src/lib.rs")
    has_lib = (package.directory / crate_root).is_file()
    build_path = package.manifest["package"].get("build", "build.rs")
    has_build = build_path is not False and (package.directory / build_path).is_file()
    registry_package = registry_prefix + "/" + package.name
    env = {"CARGO_PKG_NAME": package.name}
    compiler_env = 'dict(' + quoted(env) + ', CARGO_MANIFEST_DIR = "$${pwd}/" + _source_dir, BAZEL_CARGO_MANIFEST_DIR = _source_dir)'
    product_attributes = ['    tags = ' + quoted(sorted(product_tags)) + ','] if product_tags else []
    for variant, graph in graphs.items():
        suffix = "__" + variant if variant else ""
        target = package.name + suffix
        features = sorted(graph.features[package.name])
        compiler_features = feature_expression(graph, package.name, conditions_repo)
        normal = graph.dependencies(package.name)
        deps = dependency_expression(normal, variant, label_for, registry_prefix, package.name, registry_repo, conditions_repo)
        if has_build:
            build_deps = graph.dependencies(package.name, ("build-dependencies",))
            build_expr = dependency_expression(build_deps, variant, label_for, registry_prefix, package.name, registry_repo, conditions_repo, host=True)
            lines.extend([
                'cargo_build_script(',
                f'    name = {quoted(target + "__build_script")},',
                f'    pkg_name = {quoted(package.name)},',
                f'    crate_name = {quoted(package.name.replace("-", "_") + "_build_script")},',
                f'    crate_root = {quoted(source(build_path))},',
                '    srcs = _build_sources,',
                '    compile_data = _build_data,',
                '    data = _build_data,',
                f'    edition = {quoted(package.edition)},',
                f'    version = {quoted(package.version)},',
                f'    crate_features = {compiler_features},',
                f'    deps = {build_expr},',
                f'    proc_macro_deps = all_crate_deps(build_proc_macro = True, package_name = {quoted(registry_package)}),',
                *(['    rundir = _source_dir,', '    build_script_env = {"CARGO_MANIFEST_DIR": _source_dir},'] if source_owner else []),
                *(['    build_script_env_files = [provenance_env_file()],'] if provenance else []),
                '    use_default_shell_env = True,' if package.name in ("nux-capi", "nux-apple-product-extension", "nux-renderer", "nux-renderer-ffi", "nux-video-host") else '    use_default_shell_env = False,',
                ')', '',
            ])
            deps += " + " + quoted([":" + target + "__build_script"])
        if has_lib:
            lines.extend([
                'rust_library(', f'    name = {quoted(target)},', *product_attributes,
                f'    crate_name = {quoted(lib.get("name", package.name.replace("-", "_")))},',
                f'    crate_root = {quoted(source(crate_root))},',
                '    srcs = _sources,', '    compile_data = _compile_data,',
                f'    edition = {quoted(package.edition)},', f'    version = {quoted(package.version)},',
                f'    crate_features = {compiler_features},', f'    deps = {deps},',
                f'    proc_macro_deps = all_crate_deps(proc_macro = True, package_name = {quoted(registry_package)}),',
                '    rustc_env = ' + compiler_env + ',', ')', '',
            ])
            for output in lib.get("crate-type", []):
                if output not in ("staticlib", "cdylib"):
                    continue
                rule = "rust_static_library" if output == "staticlib" else "rust_shared_library"
                lines.extend([
                    rule + '(', f'    name = {quoted(target + "__" + output)},', *product_attributes,
                    f'    crate_name = {quoted(lib.get("name", package.name.replace("-", "_")))},',
                    f'    crate_root = {quoted(source(crate_root))},', '    srcs = _sources,', '    compile_data = _compile_data,',
                    f'    edition = {quoted(package.edition)},', f'    version = {quoted(package.version)},',
                    f'    crate_features = {compiler_features},', f'    deps = {deps},',
                    f'    proc_macro_deps = all_crate_deps(proc_macro = True, package_name = {quoted(registry_package)}),',
                    '    rustc_env = ' + compiler_env + ',', ')', '',
                ])
        binaries = {binary["name"]: binary for binary in package.manifest.get("bin", [])}
        if package.manifest["package"].get("autobins", True):
            if (package.directory / "src/main.rs").is_file():
                binaries.setdefault(package.name, {"name": package.name, "path": "src/main.rs"})
            for path in package.directory.glob("src/bin/*.rs"):
                binaries.setdefault(path.stem, {"name": path.stem, "path": path.relative_to(package.directory).as_posix()})
        binary_products = {}
        for binary_name, binary in sorted(binaries.items()):
            if not set(binary.get("required-features", [])).issubset(features):
                continue
            binary_target = binary_name + suffix
            if has_lib and binary_name == package.name:
                binary_target += "__bin"
            binary_products[binary_name] = ":" + binary_target
            binary_deps = deps
            if has_lib:
                binary_deps += " + " + quoted([":" + target])
            lines.extend([
                'rust_binary(', f'    name = {quoted(binary_target)},', *product_attributes,
                f'    crate_name = {quoted(binary_name.replace("-", "_"))},',
                f'    crate_root = {quoted(source(binary.get("path", "src/main.rs")))},',
                '    srcs = _sources,', '    compile_data = _compile_data,',
                f'    edition = {quoted(package.edition)},', f'    version = {quoted(package.version)},',
                f'    crate_features = {compiler_features},', f'    deps = {binary_deps},',
                f'    proc_macro_deps = all_crate_deps(proc_macro = True, package_name = {quoted(registry_package)}),',
                '    rustc_env = ' + compiler_env + ',', ')', '',
            ])
        if examples:
            example_specs = {example["name"]: example for example in package.manifest.get("example", [])}
            if package.manifest["package"].get("autoexamples", True):
                for path in package.directory.glob("examples/*.rs"):
                    example_specs.setdefault(path.stem, {"name": path.stem, "path": path.relative_to(package.directory).as_posix()})
            for example_name, example in sorted(example_specs.items()):
                if not set(example.get("required-features", [])).issubset(features):
                    continue
                example_path = example.get("path", "examples/" + example_name + ".rs")
                example_deps = dependency_expression(graph.dependencies(package.name, ("dependencies", "dev-dependencies")), variant, label_for, registry_prefix, package.name, registry_repo, conditions_repo)
                if has_build:
                    example_deps += " + " + quoted([":" + target + "__build_script"])
                if has_lib:
                    example_deps += " + " + quoted([":" + target])
                rule = "rust_shared_library" if "cdylib" in example.get("crate-type", []) else "rust_binary"
                example_tags = set(product_tags) | set(test_tags)
                if package.name == "nux-runtime" and example_name == "text_input_clock_probe":
                    example_tags.add("manual")
                lines.extend([
                    rule + '(', f'    name = {quoted(example_name + suffix)},',
                    *(['    tags = ' + quoted(sorted(example_tags)) + ','] if example_tags else []),
                    f'    crate_name = {quoted(example_name.replace("-", "_"))},',
                    f'    crate_root = {quoted(source(example_path))},',
                    '    srcs = _example_sources,', '    compile_data = _compile_data,',
                    f'    edition = {quoted(package.edition)},', f'    version = {quoted(package.version)},',
                    f'    crate_features = {compiler_features},', f'    deps = {example_deps},',
                    f'    proc_macro_deps = all_crate_deps(proc_macro = True, proc_macro_dev = True, package_name = {quoted(registry_package)}),',
                    '    rustc_env = ' + compiler_env + ',', ')', '',
                ])
        if variant != "test":
            continue
        test_deps = dependency_expression(graph.dependencies(package.name, ("dev-dependencies",)), variant, label_for, registry_prefix, package.name, registry_repo, conditions_repo)
        test_data = [source_repo + label for label in TEST_DATA.get(package.name, [])]
        # Cargo runs a package's tests with its build script's OUT_DIR set, as
        # it compiles them; Bazel sets it only at compile time. Its tests get
        # the script's output directory in their runfiles, named by OUT_DIR.
        if has_build:
            test_data.append(":" + target + "__build_script")
        integration_runtime_env = {"OUT_DIR": "$(rootpath :" + target + "__build_script)"} if has_build else {}
        test_env = ('    env = ' + quoted(integration_runtime_env) + ',',) if integration_runtime_env else ()
        # The renderer's unit tests read process-global Metal state (the
        # system device's retain counts, the background compiler's owner
        # streams) that its other Metal tests also write, so they run on one
        # thread, as make renderer-native-metal-v3 runs them.
        unit_runtime_env = dict(integration_runtime_env)
        if package.name in SERIAL_UNIT_TEST_PACKAGES:
            unit_runtime_env["RUST_TEST_THREADS"] = "1"
        unit_env = ('    env = ' + quoted(unit_runtime_env) + ',',) if unit_runtime_env else ()
        tags = ('    tags = ' + quoted(sorted(test_tags)) + ',',) if test_tags else ()
        unit_data = '_compile_data + ' + quoted(test_data) if test_data else '_compile_data'
        if unit_tests and has_lib:
            lines.extend([
                'rust_test(', f'    name = {quoted(package.name + "__unit_test")},', f'    crate = {quoted(":" + target)},',
                *tags, f'    crate_features = {compiler_features},',
                f'    deps = {test_deps},', f'    data = {unit_data},', *unit_env,
                f'    proc_macro_deps = all_crate_deps(proc_macro_dev = True, package_name = {quoted(registry_package)}),', ')', '',
            ])
            if package.name in ORACLE_TEST_PACKAGES:
                lines.extend([
                    'rust_test(', f'    name = {quoted(package.name + "__oracle_test")},', f'    crate = {quoted(":" + target)},',
                    *tags, f'    crate_features = {compiler_features},',
                    f'    deps = {test_deps},', f'    data = {unit_data},', *unit_env,
                    f'    rustc_flags = {quoted(["--cfg=" + ORACLE_TEST_CFG])},', '    args = ["--ignored"],',
                    f'    proc_macro_deps = all_crate_deps(proc_macro_dev = True, package_name = {quoted(registry_package)}),', ')', '',
                ])
        elif unit_tests and package.name in binaries:
            lines.extend([
                'rust_test(', f'    name = {quoted(package.name + "__unit_test")},', f'    crate = {quoted(":" + target)},',
                *tags, f'    crate_features = {compiler_features},',
                f'    deps = {test_deps},', f'    data = {unit_data},', *unit_env,
                f'    proc_macro_deps = all_crate_deps(proc_macro_dev = True, package_name = {quoted(registry_package)}),', ')', '',
            ])
        if integration_tests:
            integration_deps = dependency_expression(graph.dependencies(package.name, ("dependencies", "dev-dependencies")), variant, label_for, registry_prefix, package.name, registry_repo, conditions_repo)
            if has_build:
                integration_deps += " + " + quoted([":" + target + "__build_script"])
            if has_lib:
                integration_deps = quoted([":" + target]) + " + " + integration_deps
            binary_env = {"CARGO_BIN_EXE_" + name: "$(rootpath " + label + ")"
                          for name, label in binary_products.items()}
            integration_env = "dict(" + compiler_env + ".items() + " + quoted(list(binary_env.items())) + ")"
            explicit = {test["name"]: test for test in package.manifest.get("test", [])}
            files = {file.stem: file for file in package.directory.glob("tests/*.rs")}
            for test_name, test in explicit.items():
                files[test_name] = package.directory / test.get("path", f"tests/{test_name}.rs")
            for test_name, file in sorted(files.items()):
                required = explicit.get(test_name, {}).get("required-features", [])
                if not set(required).issubset(features):
                    continue
                compile_inputs = "_compile_data"
                lines.extend([
                    'rust_test(', f'    name = {quoted(package.name + "__test_" + test_name)},', *tags,
                    f'    crate_name = {quoted(test_name.replace("-", "_"))},',
                    f'    crate_root = {quoted(source(file.relative_to(package.directory).as_posix()))},',
                    '    srcs = _test_sources,', f'    compile_data = {compile_inputs},',
                    '    data = _compile_data + ' + quoted([*binary_products.values(), *test_data]) + ',', *test_env,
                    f'    edition = {quoted(package.edition)},', f'    version = {quoted(package.version)},',
                    f'    crate_features = {compiler_features},',
                    f'    deps = {integration_deps},',
                    f'    proc_macro_deps = all_crate_deps(proc_macro = True, proc_macro_dev = True, package_name = {quoted(registry_package)}),',
                    '    rustc_env = ' + integration_env + ',', ')', '',
                ])
    if lint_attributes:
        # Build scripts have Cargo's separate compilation context. The authored
        # crate and its executable/test roots share its own lint policy.
        rendered = []
        current_rule = None
        for line in lines:
            if line in ('rust_library(', 'rust_binary(', 'rust_shared_library(', 'rust_static_library(', 'rust_test('):
                current_rule = line
            elif line.endswith('('):
                current_rule = None
            if line == ')' and current_rule:
                rendered.append('    lint_config = ":cargo_lints",')
                current_rule = None
            rendered.append(line)
        lines = rendered
    return "\n".join(lines).rstrip("\n") + "\n"
