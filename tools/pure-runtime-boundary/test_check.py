#!/usr/bin/env python3
"""Focused controls for the pure-runtime boundary guard; no C++ counterpart."""

from __future__ import annotations

import importlib.util
import pathlib
import subprocess
import sys
import tempfile
import textwrap
import unittest


TOOL = pathlib.Path(__file__).with_name("check.py")
REPO_ROOT = TOOL.parents[2]
TOOL_SPEC = importlib.util.spec_from_file_location("pure_runtime_boundary_tool", TOOL)
assert TOOL_SPEC is not None and TOOL_SPEC.loader is not None
BOUNDARY_TOOL = importlib.util.module_from_spec(TOOL_SPEC)
TOOL_SPEC.loader.exec_module(BOUNDARY_TOOL)


class PureRuntimeBoundaryCliTest(unittest.TestCase):
    def test_video_feature_does_not_allow_platform_types_in_portable_source(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        source = package / "src/video.rs"
        source.write_text('#[cfg(feature = "apple-metal")] fn upload() {}\n')
        self.assertEqual(self.run_check().returncode, 0)
        source.write_text('fn upload(layer: CAMetalLayer) {}\n')
        result = self.run_check()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("product/Apple vocabulary", result.stderr)

    def test_video_example_is_not_an_exemption_for_product_policy(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        source = package / "examples/video_apple.rs"
        source.parent.mkdir()
        source.write_text('fn main() { let layer: CAMetalLayer; }\n')
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)
        source.write_text('fn main() { let session: AppleProductSession; }\n')
        self.assertNotEqual(self.run_check().returncode, 0)

    def test_shader_test_include_is_exact_and_owner_scoped(self) -> None:
        package = self.create_package("crates/nux-renderer", "nux-renderer", "")
        source = package / "tests/native_metal_resource_shaders.rs"
        source.parent.mkdir()
        accepted = 'include!(concat!(env!("OUT_DIR"), "/mechanical_shader_generated/runtime_shader_exports.rs"));\n'
        source.write_text(accepted)
        self.assertEqual(self.run_check().returncode, 0)
        source.write_text(accepted.replace("runtime_shader_exports", "other"))
        self.assertNotEqual(self.run_check().returncode, 0)
        source.unlink()
        (package / "src/lib.rs").write_text(accepted)
        self.assertNotEqual(self.run_check().returncode, 0)

    def test_semantic_facade_paths_are_scoped_and_fail_closed(self) -> None:
        check = BOUNDARY_TOOL.portable_abi_facade_source_errors
        owner = "crates/nux-capi/src/semantic_snapshot.rs"
        accepted = "use nux::runtime::semantic::{semantic_node::{SemanticNode, SemanticNodeRef}, semantic_state::SemanticState};"
        self.assertEqual(check(owner, accepted), [])
        for source in (
            accepted.replace("SemanticNodeRef", "UnknownNode"),
            "use nux::runtime::semantic::semantic_node::*;",
            "use nux::runtime::semantic::semantic_node::SemanticNode as Other;",
            "let x = nux::runtime::product::Session::new();",
        ):
            with self.subTest(source=source):
                self.assertTrue(check(owner, source))
        self.assertTrue(check("crates/nux-capi/src/other.rs", accepted))

    def test_field_property_facade_paths_are_scoped_and_fail_closed(self) -> None:
        check = BOUNDARY_TOOL.portable_abi_facade_source_errors
        owner = "crates/nux-capi/src/semantic_snapshot.rs"
        accepted = """use nux::runtime::{
            artboard::Artboard, core::CoreType,
            custom_property_string::CustomPropertyString,
        };"""
        self.assertEqual(check(owner, accepted), [])
        for source in (
            accepted.replace("Artboard", "UnknownArtboard"),
            accepted.replace("CustomPropertyString", "UnknownProperty"),
            accepted.replace("artboard::Artboard", "artboard::*"),
            accepted.replace("custom_property_string::CustomPropertyString",
                             "custom_property_string::*"),
        ):
            with self.subTest(source=source):
                self.assertTrue(check(owner, source))
        for source in (
            accepted,
            "use nux::runtime::artboard::Artboard;",
            "use nux::runtime::custom_property_string::CustomPropertyString;",
        ):
            with self.subTest(other_owner_source=source):
                self.assertTrue(check("crates/nux-capi/src/other.rs", source))

    def test_text_input_adapter_paths_are_exact_and_owner_scoped(self) -> None:
        check = BOUNDARY_TOOL.portable_abi_facade_source_errors
        cases = {
            "semantic_snapshot.rs": (
                "data_bind::data_context::DataContext",
                "generated::custom_property_string_base::CustomPropertyStringBase",
                "generated::text::text_input_base::TextInputBase",
                "text::text_input::TextInput",
            ),
            "text_geometry.rs": (
                "core::CoreHandle",
                "math::vec2d::Vec2D",
                "semantic::semantic_provider::root_transform_point",
                "text::text_input::TextInput",
            ),
        }
        for filename, paths in cases.items():
            owner = f"crates/nux-capi/src/{filename}"
            for path in paths:
                with self.subTest(owner=owner, path=path):
                    source = f"use nux::runtime::{path};"
                    self.assertEqual(check(owner, source), [])
                    self.assertTrue(check("crates/nux-capi/src/other.rs", source))
                    module = path.rsplit("::", 1)[0]
                    self.assertTrue(check(owner, f"use nux::runtime::{module}::*;"))
                    self.assertTrue(check(owner, f"use nux::runtime::{module}::Unapproved;"))
            self.assertTrue(check(owner, "use nux::runtime::*;"))
        self.assertEqual(check("crates/nux-capi/src/text_geometry.rs",
                               "fn geometry(owner: &nux::runtime::core::CoreHandle) {}"), [])

    def test_video_facade_paths_are_scoped_and_fail_closed(self) -> None:
        check = BOUNDARY_TOOL.portable_abi_facade_source_errors
        owner = "crates/nux-capi/src/video_sync.rs"
        self.assertEqual(check(owner, "use nux::video::{playback::Command, sync::{MediaClock, SyncError, SynchronizationGroup}};"), [])
        self.assertEqual(check(owner, "let x = nux::video::playback::PlaybackError::QueueFull;"), [])
        self.assertTrue(check(owner, "use nux::video::playback::*;"))
        self.assertTrue(check(owner, "let x = nux::video::playback::Unknown::new();"))
        self.assertTrue(check("crates/nux-capi/src/other.rs", "use nux::video::sync::MediaClock;"))

    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = pathlib.Path(self.temp.name)
        self.members = ["crates/nux-runtime"]
        self.package = self.create_package(
            "crates/nux-runtime", "nux-runtime", ""
        )
        (self.package / "src/lib.rs").write_text("// parity baseline\n")

    def write_workspace(self, workspace_dependencies: str = "") -> None:
        members = ",\n".join(f'    "{member}"' for member in self.members)
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                f"""\
                [workspace]
                members = [
                {members}
                ]
                resolver = "3"

                {workspace_dependencies}
                """
            )
        )

    def create_package(
        self, relative: str, name: str, manifest_body: str
    ) -> pathlib.Path:
        package = self.root / relative
        (package / "src").mkdir(parents=True)
        (package / "src/lib.rs").write_text("// parity baseline\n")
        (package / "Cargo.toml").write_text(
            textwrap.dedent(
                f"""\
                [package]
                name = "{name}"
                version = "0.0.0"

                {manifest_body}
                """
            )
        )
        if relative not in self.members:
            self.members.append(relative)
        self.write_workspace()
        return package

    def create_portable_abi_facade(self) -> None:
        renderer = self.create_package(
            "crates/nux-renderer",
            "nux-renderer",
            "",
        )
        (renderer / "src/lib.rs").write_text("// portable renderer facade\n")
        facade = self.create_package(
            "crates/nux",
            "nux",
            """
            [features]
            renderer = ["dep:nux-renderer"]

            [dependencies]
            nux-renderer = { path = "../nux-renderer", optional = true }
            """,
        )
        (facade / "src/lib.rs").write_text(
            "#[cfg(test)]\nmod tests { pub struct SyntheticFixture; }\n"
        )

    def write_manifest(self, body: str) -> None:
        (self.package / "Cargo.toml").write_text(
            textwrap.dedent(
                f"""\
                [package]
                name = "nux-runtime"
                version = "0.0.0"

                {body}
                """
            )
        )

    def run_check(self) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(TOOL), "--repo-root", str(self.root)],
            text=True,
            capture_output=True,
            check=False,
        )

    def test_allows_baseline_dependency(self) -> None:
        self.write_manifest(
            """
            [dependencies]
            nuxie-schema = { path = "../nuxie-schema" }
            """
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("pure-runtime boundary check passed", result.stdout)

    def test_rejects_portable_abi_facade_dependency_from_runtime(self) -> None:
        self.write_manifest(
            """
            [dependencies]
            nux = { path = "../nux" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("imports product dependency 'nux'", result.stderr)

    def test_rejects_renamed_product_dependency(self) -> None:
        self.write_manifest(
            """
            [dependencies]
            authoring_adapter = { package = "nuxie-authoring", path = "../authoring" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("package 'nuxie-authoring'", result.stderr)

    def test_rejects_target_specific_product_dependency(self) -> None:
        self.write_manifest(
            """
            [target.'cfg(target_os = "macos")'.dependencies]
            nux-container = { path = "../nux-container" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("target.cfg(target_os = \"macos\").dependencies", result.stderr)

    def test_new_workspace_package_is_protected_by_default(self) -> None:
        self.create_package(
            "crates/new-baseline",
            "new-baseline",
            """
            [dependencies]
            nuxie-product = { path = "../product" }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/new-baseline/Cargo.toml", result.stderr)
        self.assertIn("nuxie-product", result.stderr)

    def test_implicit_path_workspace_member_is_protected(self) -> None:
        helper = self.root / "crates/helper"
        (helper / "src").mkdir(parents=True)
        (helper / "src/lib.rs").write_text("// implicit workspace member\n")
        (helper / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "helper"
                version = "0.0.0"

                [dependencies]
                nuxie-product = { path = "../product" }
                """
            )
        )
        self.write_manifest(
            """
            [dependencies]
            helper = { path = "../helper" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/helper/Cargo.toml", result.stderr)
        self.assertIn("nuxie-product", result.stderr)

    def test_workspace_inherited_path_is_resolved_from_workspace_root(self) -> None:
        helper = self.root / "crates/helper"
        (helper / "src").mkdir(parents=True)
        (helper / "src/lib.rs").write_text("// implicit workspace member\n")
        (helper / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "helper"
                version = "0.0.0"

                [dependencies]
                nuxie-product = "1"
                """
            )
        )
        self.write_manifest(
            """
            [dependencies]
            helper.workspace = true
            """
        )
        self.write_workspace(
            """
            [workspace.dependencies]
            helper = { path = "crates/helper" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/helper/Cargo.toml", result.stderr)
        self.assertIn("nuxie-product", result.stderr)

    def test_non_virtual_workspace_root_package_is_protected(self) -> None:
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text("// root package\n")
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]

                [dependencies]
                nuxie-product = "1"
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("./Cargo.toml", result.stderr)
        self.assertIn("nuxie-product", result.stderr)

    def test_retired_product_package_is_no_longer_an_unprotected_owner(self) -> None:
        product = self.root / "crates/nuxie-authoring"
        (product / "src").mkdir(parents=True)
        (product / "src/lib.rs").write_text("pub struct ProjectDataSecret;\n")
        (product / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "nuxie-authoring"
                version = "0.0.0"
                """
            )
        )
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text("// protected root package\n")
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime", "crates/nuxie-authoring"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("project-data boundary debt spread", result.stderr)

    def test_virtual_manifest_does_not_hide_protected_root_source(self) -> None:
        hidden = self.root / "src/hidden"
        hidden.mkdir(parents=True)
        (hidden / "Cargo.toml").write_text("[workspace]\nmembers = []\n")
        (hidden / "mod.rs").write_text("pub struct ProjectDataSecret;\n")
        (self.root / "src/lib.rs").write_text("mod hidden;\n")
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/hidden/mod.rs", result.stderr)
        self.assertIn("project-data boundary debt", result.stderr)

    def test_unlisted_nested_package_does_not_hide_compiled_root_module(self) -> None:
        hidden = self.root / "src/hidden"
        hidden.mkdir(parents=True)
        (hidden / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "misleading-owner"
                version = "0.0.0"
                """
            )
        )
        (hidden / "mod.rs").write_text("pub struct ProjectDataSecret;\n")
        (self.root / "src/lib.rs").write_text("mod hidden;\n")
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/hidden/mod.rs", result.stderr)
        self.assertIn("project-data boundary debt", result.stderr)

    def test_excluded_standalone_package_is_not_claimed_by_root(self) -> None:
        standalone = self.root / "vendor/standalone"
        (standalone / "src").mkdir(parents=True)
        (standalone / "src/lib.rs").write_text("pub struct ProjectDataSecret;\n")
        (standalone / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "standalone-product"
                version = "0.0.0"

                [workspace]
                """
            )
        )
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text("// protected root package\n")
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]
                exclude = ["vendor/standalone"]
                """
            )
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_excluded_package_inside_source_tree_cannot_hide_module(self) -> None:
        hidden = self.root / "src/hidden"
        hidden.mkdir(parents=True)
        (hidden / "Cargo.toml").write_text(
            "[package]\nname = \"hidden\"\nversion = \"0.0.0\"\n"
        )
        (hidden / "mod.rs").write_text("pub struct ProjectDataSecret;\n")
        (self.root / "src/lib.rs").write_text("mod hidden;\n")
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]
                exclude = ["src/hidden"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/hidden/mod.rs", result.stderr)
        self.assertIn("project-data boundary debt", result.stderr)

    def test_root_package_cannot_path_import_nested_product_source(self) -> None:
        product = self.root / "crates/nuxie-authoring"
        (product / "src").mkdir(parents=True)
        (product / "src/secret.rs").write_text("pub struct ProjectDataSecret;\n")
        (product / "src/lib.rs").write_text("mod secret;\n")
        (product / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "nuxie-authoring"
                version = "0.0.0"
                """
            )
        )
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text(
            '#[path = "../crates/nuxie-authoring/src/secret.rs"]\nmod secret;\n'
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime", "crates/nuxie-authoring"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("path attribute crosses a package boundary", result.stderr)

    def test_root_package_cannot_cfg_attr_product_source(self) -> None:
        product = self.root / "crates/nuxie-authoring"
        product.mkdir(parents=True)
        (product / "secret.rs").write_text("pub struct ProjectDataSecret;\n")
        (product / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "nuxie-authoring"
                version = "0.0.0"
                """
            )
        )
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text(
            '#[cfg_attr(target_os = "ios", '
            'path = "../crates/nuxie-authoring/secret.rs")]\n'
            "mod secret;\n"
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime", "crates/nuxie-authoring"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("path attribute crosses a package boundary", result.stderr)

    def test_inline_module_path_attribute_fails_closed(self) -> None:
        product = self.root / "src/inline/nuxie-authoring"
        product.mkdir(parents=True)
        (product / "secret.rs").write_text("pub struct ProjectDataSecret;\n")
        (product / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "nuxie-authoring"
                version = "0.0.0"

                [lib]
                path = "secret.rs"
                """
            )
        )
        (self.root / "src/lib.rs").write_text(
            "mod inline {\n"
            '    #[path = "nuxie-authoring/secret.rs"]\n'
            "    mod secret;\n"
            "}\n"
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = [
                    "crates/nux-runtime",
                    "src/inline/nuxie-authoring",
                ]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("inline/block context could not be verified", result.stderr)

    def test_root_package_cannot_include_nested_product_source(self) -> None:
        product = self.root / "crates/nuxie-authoring"
        product.mkdir(parents=True)
        (product / "secret.rs").write_text("pub struct ProjectDataSecret;\n")
        (product / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "nuxie-authoring"
                version = "0.0.0"
                """
            )
        )
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text(
            'include!("../crates/nuxie-authoring/secret.rs");\n'
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime", "crates/nuxie-authoring"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include! crosses a package boundary", result.stderr)

    def test_package_cannot_include_bytes_from_another_package(self) -> None:
        product = self.create_package(
            "crates/nuxie-product", "nuxie-product", ""
        )
        fixture = product / "tests/fixtures/product.bin"
        fixture.parent.mkdir(parents=True)
        fixture.write_bytes(b"product-owned fixture")
        (self.package / "src/lib.rs").write_text(
            'const FIXTURE: &[u8] = include_bytes!('
            '"../../nuxie-product/tests/fixtures/product.bin");\n'
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include_bytes! crosses a package boundary", result.stderr)

    def test_package_cannot_hide_cross_package_bytes_in_concat(self) -> None:
        product = self.create_package(
            "crates/nuxie-product", "nuxie-product", ""
        )
        fixture = product / "tests/fixtures/product.bin"
        fixture.parent.mkdir(parents=True)
        fixture.write_bytes(b"product-owned fixture")
        (self.package / "src/lib.rs").write_text(
            'const FIXTURE: &[u8] = include_bytes!(concat!('
            'env!("CARGO_MANIFEST_DIR"), '
            '"/../nuxie-product/tests/fixtures/product.bin"));\n'
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include_bytes! crosses a package boundary", result.stderr)

    def test_package_rejects_unverified_data_include_forms(self) -> None:
        (self.package / "src/lib.rs").write_text(
            'const FIXTURE: &[u8] = include_bytes!(concat!("../../../", "secret"));\n'
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("data include form could not be verified", result.stderr)

    def test_package_can_include_generated_bytes_from_own_out_dir(self) -> None:
        (self.package / "src/lib.rs").write_text(
            'const BYTECODE: &[u8] = include_bytes!(concat!(\n'
            '    env!("OUT_DIR"),\n'
            '    "/module.luau-bytecode"\n'
            '));\n'
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_package_cannot_escape_own_out_dir_data_include(self) -> None:
        (self.package / "src/lib.rs").write_text(
            'const SECRET: &[u8] = include_bytes!('
            'concat!(env!("OUT_DIR"), "/../secret"));\n'
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("data include form could not be verified", result.stderr)

    def test_package_cannot_include_generated_text_from_out_dir(self) -> None:
        (self.package / "src/lib.rs").write_text(
            'const SOURCE: &str = include_str!('
            'concat!(env!("OUT_DIR"), "/generated.rs"));\n'
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("data include form could not be verified", result.stderr)

    def test_package_cannot_include_str_from_another_package(self) -> None:
        product = self.create_package(
            "crates/nuxie-product", "nuxie-product", ""
        )
        fixture = product / "tests/fixtures/product.txt"
        fixture.parent.mkdir(parents=True)
        fixture.write_text("product-owned fixture\n")
        (self.package / "src/lib.rs").write_text(
            'const FIXTURE: &str = include_str!('
            'r#"../../nuxie-product/tests/fixtures/product.txt"#);\n'
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include_str! crosses a package boundary", result.stderr)

    def test_package_can_include_bytes_from_neutral_repository_fixtures(self) -> None:
        fixture = self.root / "fixtures/neutral.bin"
        fixture.parent.mkdir(parents=True)
        fixture.write_bytes(b"neutral fixture")
        (self.package / "src/lib.rs").write_text(
            'const FIXTURE: &[u8] = include_bytes!('
            '"../../../fixtures/neutral.bin");\n'
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_root_package_cannot_raw_include_nested_product_source(self) -> None:
        product = self.root / "crates/nuxie-authoring"
        product.mkdir(parents=True)
        (product / "secret.rs").write_text("pub struct ProjectDataSecret;\n")
        (product / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "nuxie-authoring"
                version = "0.0.0"
                """
            )
        )
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text(
            'include!(r#"../crates/nuxie-authoring/secret.rs"#);\n'
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime", "crates/nuxie-authoring"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include! crosses a package boundary", result.stderr)

    def test_root_package_cannot_high_hash_raw_include_product_source(self) -> None:
        product = self.root / "crates/nuxie-authoring"
        product.mkdir(parents=True)
        (product / "secret.rs").write_text("pub struct ProjectDataSecret;\n")
        (product / "Cargo.toml").write_text(
            "[package]\nname = \"nuxie-authoring\"\nversion = \"0.0.0\"\n"
        )
        (self.root / "src").mkdir()
        hashes = "#" * 17
        (self.root / "src/lib.rs").write_text(
            f'include!(r{hashes}"../crates/nuxie-authoring/secret.rs"{hashes});\n'
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime", "crates/nuxie-authoring"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include! crosses a package boundary", result.stderr)

    def test_root_package_rejects_composed_include_path(self) -> None:
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text(
            'include!(concat!("../crates/", "nuxie-authoring/secret.rs"));\n'
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include! form could not be verified", result.stderr)

    def test_root_package_rejects_commented_include_form(self) -> None:
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text(
            'include!/* boundary obscurer */("inside.rs");\n'
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include! form could not be verified", result.stderr)

    def test_root_package_rejects_alternate_delimiter_include(self) -> None:
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text('include! { "inside.rs" }\n')
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include! form could not be verified", result.stderr)

    def test_audited_runtime_codegen_include_is_allowed(self) -> None:
        (self.package / "src/objects.rs").write_text(
            'include!(concat!(env!("OUT_DIR"), "/runtime_objects.rs"));\n'
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_workspace_dependencies_are_not_root_package_edges(self) -> None:
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text("// root package\n")
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "root-runtime"
                version = "0.0.0"

                [workspace]
                members = ["crates/nux-runtime"]

                [workspace.dependencies]
                nuxie-product = "1"
                """
            )
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_workspace_exclude_filters_member_glob_matches(self) -> None:
        excluded = self.root / "crates/excluded"
        (excluded / "src").mkdir(parents=True)
        (excluded / "src/lib.rs").write_text("// separate workspace\n")
        (excluded / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "excluded"
                version = "0.0.0"

                [workspace]

                [dependencies]
                nuxie-product = "1"
                """
            )
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [workspace]
                members = ["crates/*"]
                exclude = ["crates/excluded"]
                """
            )
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_workspace_exclude_does_not_expand_wildcards(self) -> None:
        included = self.root / "crates/included"
        (included / "src").mkdir(parents=True)
        (included / "src/lib.rs").write_text("// Cargo still includes this member\n")
        (included / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "included"
                version = "0.0.0"

                [dependencies]
                nuxie-product = "1"
                """
            )
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [workspace]
                members = ["crates/*"]
                exclude = ["crates/*"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/included/Cargo.toml", result.stderr)

    def test_rejects_dependency_on_browser_adapter(self) -> None:
        self.write_manifest(
            """
            [dependencies]
            nuxie-browser-adapter = { path = "../browser-adapter" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("nuxie-browser-adapter", result.stderr)

    def test_rejects_browser_adapter_workspace_ownership(self) -> None:
        self.create_package(
            "crates/nuxie-browser-adapter", "nuxie-browser-adapter", ""
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("belongs to its external product/platform owner", result.stderr)

    def test_rejects_platform_or_renderer_source_in_product_layer(self) -> None:
        product_root = self.create_package(
            "crates/nux-project-data", "nux-project-data", ""
        )
        source = product_root / "src/lib.rs"
        for forbidden in (
            "use UIKit;",
            "use CAMetalLayer;",
            "fn device(value: wgpu::Device) {}",
            "use nux_renderer::WgpuFactory;",
        ):
            with self.subTest(forbidden=forbidden):
                source.write_text(forbidden + "\n")
                result = self.run_check()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("platform/renderer ownership", result.stderr)

    def test_product_layer_platform_words_in_comments_and_strings_are_ignored(self) -> None:
        product_root = self.create_package(
            "crates/nux-project-data", "nux-project-data", ""
        )
        (product_root / "src/lib.rs").write_text(
            "// UIKit and wgpu belong outside this crate\n"
            'const NOTE: &str = "CAMetalLayer and nux_renderer::WgpuFactory";\n'
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_the_authored_data_extension_above_capi_and_project_data(self) -> None:
        self.create_package("crates/nux-capi", "nux-capi", "")
        self.create_package("crates/nux-project-data", "nux-project-data", "")
        extension = self.create_package(
            "crates/nux-apple-product-extension",
            "nux-apple-product-extension",
            """
            [dependencies]
            nux-capi = { path = "../nux-capi" }
            nux-project-data = { path = "../nux-project-data" }
            """,
        )
        (extension / "src/lib.rs").write_text(
            "pub fn install() { nux_project_data::install_runtime_adapter(); }\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_exact_android_product_data_import_boundary(self) -> None:
        self.create_package("crates/nux-project-data", "nux-project-data", "")
        self.create_package(
            "crates/nux-project-data-scripting",
            "nux-project-data-scripting",
            "",
        )
        capi = self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            android-authored-wgsl = ["dep:nux-project-data-scripting"]

            [dependencies]
            nux-project-data-scripting = { path = "../nux-project-data-scripting", optional = true }

            [dev-dependencies]
            nux-project-data = { path = "../nux-project-data" }
            """,
        )
        (capi / "src/lib.rs").write_text(
            '#[cfg(all(\n'
            '    feature = "android-vulkan",\n'
            '    feature = "scripting",\n'
            '    feature = "android-authored-wgsl"\n'
            '))]\n'
            "mod android_product_import;\n"
        )
        (capi / "src/android_product_import.rs").write_text(
            "fn adapter() {\n"
            "    Some(nux_project_data_scripting::ProjectDataScriptProgramAdapter::shared()),\n"
            "}\n"
        )
        (capi / "tests").mkdir()
        (capi / "tests/android_project_data_import.rs").write_text(
            "use nux_project_data::{\n"
            "    ProjectDataConverterCatalog, ProjectDataConverterDefinition, "
            "ProjectDataConverterEasing,\n"
            "    ProjectDataConverterKind, ProjectDataConverterOutputType, "
            "ProjectDataConverterSpec,\n"
            "};\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_android_product_import_without_scripting_gate(self) -> None:
        self.create_package(
            "crates/nux-project-data-scripting",
            "nux-project-data-scripting",
            "",
        )
        capi = self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            android-authored-wgsl = ["dep:nux-project-data-scripting"]

            [dependencies]
            nux-project-data-scripting = { path = "../nux-project-data-scripting", optional = true }
            """,
        )
        (capi / "src/lib.rs").write_text(
            '#[cfg(feature = "android-vulkan")]\nmod android_product_import;\n'
        )
        (capi / "src/android_product_import.rs").write_text(
            "fn adapter() {\n"
            "    Some(nux_project_data_scripting::ProjectDataScriptProgramAdapter::shared()),\n"
            "}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "must retain its exact android-vulkan + scripting + authored-WGSL adapter boundary",
            result.stderr,
        )

    def test_rejects_extra_android_product_data_symbol(self) -> None:
        self.create_package(
            "crates/nux-project-data-scripting",
            "nux-project-data-scripting",
            "",
        )
        capi = self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            android-authored-wgsl = ["dep:nux-project-data-scripting"]

            [dependencies]
            nux-project-data-scripting = { path = "../nux-project-data-scripting", optional = true }
            """,
        )
        (capi / "src/lib.rs").write_text(
            '#[cfg(all(\n'
            '    feature = "android-vulkan",\n'
            '    feature = "scripting",\n'
            '    feature = "android-authored-wgsl"\n'
            '))]\n'
            "mod android_product_import;\n"
        )
        (capi / "src/android_product_import.rs").write_text(
            "fn adapter() {\n"
            "    Some(nux_project_data_scripting::ProjectDataScriptProgramAdapter::shared()),\n"
            "    nux_project_data_scripting::unexpected_product_call();\n"
            "}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "must retain its exact android-vulkan + scripting + authored-WGSL adapter boundary",
            result.stderr,
        )

    def test_rejects_extra_ungated_android_product_prepare_call(self) -> None:
        self.create_package(
            "crates/nux-project-data-scripting",
            "nux-project-data-scripting",
            "",
        )
        capi = self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            android-authored-wgsl = ["dep:nux-project-data-scripting"]

            [dependencies]
            nux-project-data-scripting = { path = "../nux-project-data-scripting", optional = true }
            """,
        )
        (capi / "src/lib.rs").write_text(
            '#[cfg(all(\n'
            '    feature = "android-vulkan",\n'
            '    feature = "scripting",\n'
            '    feature = "android-authored-wgsl"\n'
            '))]\n'
            "mod android_product_import;\n"
        )
        (capi / "src/android_product_import.rs").write_text(
            "fn adapter() {\n"
            "    Some(nux_project_data_scripting::ProjectDataScriptProgramAdapter::shared()),\n"
            "    Some(nux_project_data_scripting::ProjectDataScriptProgramAdapter::shared()),\n"
            "}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "must retain its exact android-vulkan + scripting + authored-WGSL adapter boundary",
            result.stderr,
        )

    def test_rejects_extra_android_product_data_import_member(self) -> None:
        self.create_package("crates/nux-project-data", "nux-project-data", "")
        self.create_package(
            "crates/nux-project-data-scripting",
            "nux-project-data-scripting",
            "",
        )
        capi = self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            android-authored-wgsl = ["dep:nux-project-data-scripting"]

            [dependencies]
            nux-project-data-scripting = { path = "../nux-project-data-scripting", optional = true }

            [dev-dependencies]
            nux-project-data = { path = "../nux-project-data" }
            """,
        )
        (capi / "src/lib.rs").write_text(
            '#[cfg(all(\n'
            '    feature = "android-vulkan",\n'
            '    feature = "scripting",\n'
            '    feature = "android-authored-wgsl"\n'
            '))]\n'
            "mod android_product_import;\n"
        )
        (capi / "src/android_product_import.rs").write_text(
            "fn adapter() {\n"
            "    Some(nux_project_data_scripting::ProjectDataScriptProgramAdapter::shared()),\n"
            "}\n"
        )
        (capi / "tests").mkdir()
        (capi / "tests/android_project_data_import.rs").write_text(
            "use nux_project_data::{\n"
            "    ProjectDataConverterCatalog, ProjectDataConverterDefinition, "
            "ProjectDataConverterEasing,\n"
            "    ProjectDataConverterKind, ProjectDataConverterOutputType, "
            "ProjectDataConverterSpec, RuntimeAdapter,\n"
            "};\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "must retain its exact android-vulkan + scripting + authored-WGSL adapter boundary",
            result.stderr,
        )

    def test_rejects_android_product_data_activated_outside_vulkan_feature(self) -> None:
        self.create_package(
            "crates/nux-project-data-scripting",
            "nux-project-data-scripting",
            "",
        )
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            scripting = ["dep:nux-project-data-scripting"]

            [dependencies]
            nux-project-data-scripting = { path = "../nux-project-data-scripting", optional = true }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "optional nux-project-data-scripting must be activated only by feature "
            "'android-authored-wgsl'",
            result.stderr,
        )

    def test_rejects_nonoptional_android_product_data_edge(self) -> None:
        self.create_package(
            "crates/nux-project-data-scripting",
            "nux-project-data-scripting",
            "",
        )
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            android-authored-wgsl = ["dep:nux-project-data-scripting"]

            [dependencies]
            nux-project-data-scripting = { path = "../nux-project-data-scripting" }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Android product-data edge must remain optional", result.stderr)

    def test_authored_data_extension_cannot_own_renderer_or_platform_code(self) -> None:
        extension = self.create_package(
            "crates/nux-apple-product-extension",
            "nux-apple-product-extension",
            "",
        )
        (extension / "src/lib.rs").write_text("use nux_renderer::WgpuFactory;\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("platform/renderer ownership", result.stderr)

    def test_rejects_product_dependency_from_portable_abi(self) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [target.'cfg(any(target_os = "ios", target_os = "macos"))'.dependencies]
            nuxie-product = { path = "../product", optional = true }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/nux-capi/Cargo.toml", result.stderr)
        self.assertIn("nuxie-product", result.stderr)

    def test_rejects_apple_dependency_from_portable_abi(self) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            platform = { package = "nuxie-apple-adapter", path = "../apple" }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/nux-capi/Cargo.toml", result.stderr)
        self.assertIn("nuxie-apple-adapter", result.stderr)

    def test_rejects_product_vocabulary_in_portable_abi_header(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        include = package / "include"
        include.mkdir()
        (include / "nux_capi.h").write_text(
            "typedef struct NuxExperienceSession NuxExperienceSession;\n"
            "typedef struct NuxProductSession NuxProductSession;\n"
            "typedef struct NuxExperience NuxExperience;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI contains product/Apple vocabulary", result.stderr)
        self.assertIn("NuxExperienceSession", result.stderr)
        self.assertIn("NuxProductSession", result.stderr)
        self.assertIn("NuxExperience", result.stderr)

    def test_rejects_snake_case_product_vocabulary_in_portable_abi(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        include = package / "include"
        include.mkdir()
        (include / "nux_capi.h").write_text(
            "void nux_experience_session_create(void);\n"
            "void nux_experience_create(void);\n"
            "void nux_product_session_create(void);\n"
            "void nux_flow_session_advance(void);\n"
            "void nux_package_open(void);\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("nux_experience_session_create", result.stderr)
        self.assertIn("nux_experience_create", result.stderr)
        self.assertIn("nux_product_session_create", result.stderr)
        self.assertIn("nux_flow_session_advance", result.stderr)
        self.assertIn("nux_package_open", result.stderr)

    def test_rejects_prefixed_product_vocabulary_in_portable_abi(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/lib.rs").write_text(
            "fn create_product_session() {}\n"
            "struct PortableProductSession;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("create_product_session", result.stderr)
        self.assertIn("PortableProductSession", result.stderr)

    def test_rejects_product_vocabulary_in_included_header_fragment(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        include = package / "include"
        include.mkdir()
        (include / "nux_capi.h").write_text('#include "portable_api.inc"\n')
        (include / "portable_api.inc").write_text(
            "typedef struct NuxProductSession NuxProductSession;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable_api.inc", result.stderr)
        self.assertIn("NuxProductSession", result.stderr)

    def test_rejects_nux_artifact_vocabulary_in_portable_abi(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/lib.rs").write_text(
            "struct NuxArtifact;\n"
            "fn nux_artifact_open() {}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("NuxArtifact", result.stderr)
        self.assertIn("nux_artifact_open", result.stderr)

    def test_allows_mathematical_product_vocabulary_in_portable_abi(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/lib.rs").write_text(
            "// Return the product of the values.\n"
            "fn dot_product() -> usize { [1, 2].iter().product() }\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_scans_nested_directory_named_target_in_portable_abi(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        include = package / "include/target"
        include.mkdir(parents=True)
        (include / "nux_capi.h").write_text(
            "typedef struct NuxExperienceSession NuxExperienceSession;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("include/target/nux_capi.h", result.stderr)
        self.assertIn("NuxExperienceSession", result.stderr)

    def test_rejects_apple_vocabulary_in_portable_abi_comment(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_host.rs").write_text(
            "// The Apple renderer consumes this callback.\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI contains product/Apple vocabulary", result.stderr)
        self.assertIn("'Apple'", result.stderr)

    def test_allows_apple_vocabulary_only_in_exact_platform_extension_files(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        include = package / "include"
        include.mkdir()
        (include / "nux_capi_apple.h").write_text(
            "typedef struct CAMetalDrawable CAMetalDrawable;\n"
        )
        (package / "src/apple_metal.rs").write_text(
            "struct AppleSurface; // CAMetalDrawable is caller-borrowed.\n"
        )
        (package / "cbindgen.toml").write_text(
            '"apple-metal" = "NUX_CAPI_APPLE_METAL"\n'
        )
        (package / "build.rs").write_text(
            'const FEATURE: &str = "CARGO_FEATURE_APPLE_METAL";\n'
        )
        smoke = package / "smoke"
        smoke.mkdir()
        (smoke / "distribution_consumer.c").write_text(
            '#include "nux_capi_apple.h"\n'
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_migration_module_from_portable_abi_owner(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        include = package / "include"
        include.mkdir()
        (include / "module.migration.modulemap").write_text(
            'module NuxRuntimeFFI { header "NuxExperienceSession.h" }\n'
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("module.migration.modulemap", result.stderr)
        self.assertIn("product/Apple vocabulary", result.stderr)

    def test_rejects_product_vocabulary_in_apple_platform_extension_file(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        include = package / "include"
        include.mkdir()
        (include / "nux_capi_apple.h").write_text(
            "typedef struct NuxExperienceSession NuxExperienceSession;\n"
            "typedef struct AppleProductSession AppleProductSession;\n"
            "typedef struct AppleExperienceContext AppleExperienceContext;\n"
            "void apple_product_session_create(void);\n"
            "void apple_experience_context_create(void);\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("NuxExperienceSession", result.stderr)
        self.assertIn("AppleProductSession", result.stderr)
        self.assertIn("AppleExperienceContext", result.stderr)
        self.assertIn("apple_product_session_create", result.stderr)
        self.assertIn("apple_experience_context_create", result.stderr)

    def test_allows_product_neutral_host_command_vocabulary(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/lib.rs").write_text("fn host_commands() {}\n")
        (package / "src/asset_hooks.rs").write_text(
            "fn host_commands() {}\n"
        )
        tests = package / "tests"
        tests.mkdir()
        (tests / "apple_metal.rs").write_text("fn host_commands() {}\n")
        facade = self.create_package("crates/nux", "nux", "")
        (facade / "src/lib.rs").write_text("struct HostCommand;\n")
        scripting = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        (scripting / "src/lib.rs").write_text("mod host_commands;\n")
        (scripting / "src/host_commands.rs").write_text("struct HostCommand;\n")
        scripting_tests = scripting / "tests"
        scripting_tests.mkdir()
        (scripting_tests / "generic_host_commands.rs").write_text(
            "fn host_commands() {}\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_product_host_command_lifecycle_in_new_owner(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        tests = package / "tests"
        tests.mkdir()
        (tests / "new_command_bridge.rs").write_text(
            "fn drain_flow_host_commands() {}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("product-host-commands boundary debt spread", result.stderr)

    def test_allows_exact_portable_abi_facade_edge_without_debt_report(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("portable-c-abi-mixed-facade", result.stdout)
        self.assertNotIn("mixed-facade", result.stdout)

    def test_allows_exact_portable_abi_test_support_edge(self) -> None:
        self.create_portable_abi_facade()
        facade_manifest = self.root / "crates/nux/Cargo.toml"
        facade_manifest.write_text(
            facade_manifest.read_text().replace(
                '[features]\nrenderer = ["dep:nux-renderer"]',
                '[features]\nrenderer = ["dep:nux-renderer"]\ntest-support = []',
            )
        )
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { path = "../nux", default-features = false }

            [dev-dependencies]
            nux = { path = "../nux", default-features = false, features = ["test-support"] }
            """,
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_expansion_of_portable_abi_test_support_edge(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { path = "../nux", default-features = false }

            [dev-dependencies]
            nux = { path = "../nux", default-features = false, features = ["test-support", "renderer"] }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI test-support edge", result.stderr)

    def test_rejects_direct_product_dependency_from_nuxie(self) -> None:
        self.create_portable_abi_facade()
        self.create_package("crates/nuxie-product", "nuxie-product", "")
        (self.root / "crates/nux/Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "nux"
                version = "0.0.0"

                [features]
                renderer = ["dep:nux-renderer"]

                [dependencies]
                nux-renderer = { path = "../nux-renderer", optional = true }
                nuxie-product = { path = "../nuxie-product" }
                """
            )
        )
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/nux/Cargo.toml", result.stderr)
        self.assertIn("nuxie-product", result.stderr)

    def test_rejects_transitive_product_dependency_from_nuxie(self) -> None:
        self.create_package(
            "crates/nux",
            "nux",
            """
            [dependencies]
            helper = { path = "../helper" }
            """,
        )
        self.create_package(
            "crates/helper",
            "helper",
            """
            [dependencies]
            nuxie-product = { path = "../nuxie-product" }
            """,
        )
        self.create_package("crates/nuxie-product", "nuxie-product", "")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/helper/Cargo.toml", result.stderr)
        self.assertIn("nuxie-product", result.stderr)

    def test_rejects_product_source_from_nuxie(self) -> None:
        package = self.create_package("crates/nux", "nux", "")
        (package / "src/lib.rs").write_text(
            "use nuxie_product::flow_session::FlowSession;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/nux/src/lib.rs", result.stderr)
        self.assertIn("product/authoring module", result.stderr)

    def test_rejects_target_workspace_aliased_product_dependency_from_nuxie(
        self,
    ) -> None:
        self.create_package(
            "crates/nux",
            "nux",
            """
            [target.'cfg(target_os = "ios")'.dependencies]
            bridge.workspace = true
            """,
        )
        self.write_workspace(
            """
            [workspace.dependencies]
            bridge = { package = "nuxie-product", path = "crates/nuxie-product" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/nux/Cargo.toml", result.stderr)
        self.assertIn("package 'nuxie-product'", result.stderr)
        self.assertIn("target.cfg(target_os = \"ios\").dependencies", result.stderr)

    def test_allows_exact_nuxie_self_test_support_dependency(self) -> None:
        facade = self.create_package(
            "crates/nux",
            "nux",
            """
            [features]
            test-support = []

            [dev-dependencies]
            nux = { path = ".", default-features = false, features = ["test-support"] }
            """,
        )
        (facade / "src/lib.rs").write_text(
            "#[cfg(test)]\nmod tests { pub struct SyntheticFixture; }\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_production_authoring_marker_in_nuxie_lib(self) -> None:
        facade = self.create_package("crates/nux", "nux", "")
        (facade / "src/lib.rs").write_text("pub struct AuthoringRecord;\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("binary-authoring test-only boundary debt", result.stderr)
        self.assertIn("escaped its test-only cfg module", result.stderr)

    def test_rejects_authoring_marker_in_compound_cfg_test_module(self) -> None:
        facade = self.create_package("crates/nux", "nux", "")
        (facade / "src/lib.rs").write_text(
            '#[cfg(all(feature = "scripting", test))]\n'
            "#[allow(dead_code)]\n"
            "mod tests { pub struct AuthoringRecord; }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("binary-authoring boundary debt spread", result.stderr)

    def test_rejects_authoring_marker_in_cfg_that_can_build_without_test(self) -> None:
        facade = self.create_package("crates/nux", "nux", "")
        (facade / "src/lib.rs").write_text(
            '#[cfg(any(test, feature = "scripting"))]\n'
            "mod tests { pub struct AuthoringRecord; }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("escaped its test-only cfg module", result.stderr)

    def test_rejects_expansion_of_nuxie_self_test_support_dependency(self) -> None:
        self.create_package(
            "crates/nux",
            "nux",
            """
            [features]
            renderer = []
            test-support = []

            [dev-dependencies]
            nux = { path = ".", default-features = false, features = ["test-support", "renderer"] }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("nux self edge", result.stderr)
        self.assertIn("only scripting and test-support", result.stderr)

    def test_rejects_product_dependency_through_excluded_in_repo_helper(
        self,
    ) -> None:
        self.create_package(
            "crates/nux",
            "nux",
            """
            [dependencies]
            helper = { path = "../helper" }
            """,
        )
        helper = self.root / "crates/helper"
        (helper / "src").mkdir(parents=True)
        (helper / "src/lib.rs").write_text("// excluded helper\n")
        (helper / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "helper"
                version = "0.0.0"

                [dependencies]
                nuxie-product = { path = "../nuxie-product" }
                """
            )
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [workspace]
                members = ["crates/nux-runtime", "crates/nux"]
                exclude = ["crates/helper"]
                resolver = "3"
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("crates/nux/Cargo.toml", result.stderr)
        self.assertIn("in-repo path dependency", result.stderr)
        self.assertIn("outside the protected workspace scan", result.stderr)

    def test_rejects_unapproved_vendor_helper_outside_workspace_scan(self) -> None:
        self.create_package(
            "crates/nux",
            "nux",
            """
            [dependencies]
            helper = { path = "../../vendor/helper" }
            """,
        )
        self.create_package("crates/nuxie-product", "nuxie-product", "")
        helper = self.root / "vendor/helper"
        (helper / "src").mkdir(parents=True)
        (helper / "src/lib.rs").write_text("// hidden first-party helper\n")
        (helper / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "helper"
                version = "0.0.0"

                [dependencies]
                nuxie-product = { path = "../../crates/nuxie-product" }
                """
            )
        )
        members = ",\n".join(f'    "{member}"' for member in self.members)
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                f"""
                [workspace]
                members = [
                {members}
                ]
                exclude = ["vendor/helper"]
                resolver = "3"
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("vendor/helper", result.stderr)
        self.assertIn("outside the protected workspace scan", result.stderr)

    def test_rejects_excluded_local_provider_hidden_behind_cargo_patch(self) -> None:
        self.create_package(
            "crates/nux",
            "nux",
            """
            [dependencies]
            helper = "1"
            """,
        )
        self.create_package("crates/nuxie-product", "nuxie-product", "")
        helper = self.root / "vendor/helper"
        (helper / "src").mkdir(parents=True)
        (helper / "src/lib.rs").write_text("// patched first-party helper\n")
        (helper / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "helper"
                version = "1.0.0"

                [dependencies]
                nuxie-product = { path = "../../crates/nuxie-product" }
                """
            )
        )
        members = ",\n".join(f'    "{member}"' for member in self.members)
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                f"""
                [workspace]
                members = [
                {members}
                ]
                exclude = ["vendor/helper"]
                resolver = "3"

                [patch.crates-io]
                helper = {{ path = "vendor/helper" }}
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("path patch 'helper'", result.stderr)
        self.assertIn("outside the protected workspace scan", result.stderr)

    def test_rejects_dependency_provider_overrides_in_cargo_config(self) -> None:
        config_directory = self.root / ".cargo"
        config_directory.mkdir()
        override_cases = {
            "patch": textwrap.dedent(
                """
                [patch.crates-io]
                helper = { path = "../vendor/helper" }
                """
            ),
            "paths": 'paths = ["../vendor/helper"]\n',
            "source": textwrap.dedent(
                """
                [source.crates-io]
                replace-with = "vendored-sources"

                [source.vendored-sources]
                directory = "../vendor"
                """
            ),
        }

        for config_name in ("config.toml", "config"):
            config_path = config_directory / config_name
            for override_name, config_body in override_cases.items():
                with self.subTest(config=config_name, override=override_name):
                    config_path.write_text(config_body)

                    result = self.run_check()

                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(
                        f".cargo/{config_name}: dependency provider override "
                        f"[{override_name}] is not allowed",
                        result.stderr,
                    )
            config_path.unlink()

    def test_scans_nonexcluded_local_cargo_patch_provider(self) -> None:
        self.create_package(
            "crates/nux",
            "nux",
            """
            [dependencies]
            helper = "1"
            """,
        )
        self.create_package("crates/nuxie-product", "nuxie-product", "")
        helper = self.root / "helpers/helper"
        (helper / "src").mkdir(parents=True)
        (helper / "src/lib.rs").write_text("// patched helper\n")
        (helper / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "helper"
                version = "1.0.0"

                [dependencies]
                nuxie-product = { path = "../../crates/nuxie-product" }
                """
            )
        )
        self.write_workspace(
            """
            [patch.crates-io]
            helper = { path = "helpers/helper" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("helpers/helper/Cargo.toml", result.stderr)
        self.assertIn("nuxie-product", result.stderr)

    def test_rejects_deprecated_cargo_replace_override(self) -> None:
        self.create_package(
            "crates/nux",
            "nux",
            """
            [dependencies]
            helper = "=1.0.0"
            """,
        )
        helper = self.root / "vendor/helper"
        (helper / "src").mkdir(parents=True)
        (helper / "src/lib.rs").write_text("// replacement helper\n")
        (helper / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "helper"
                version = "1.0.0"
                """
            )
        )
        members = ",\n".join(f'    "{member}"' for member in self.members)
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                f"""
                [workspace]
                members = [
                {members}
                ]
                exclude = ["vendor/helper"]
                resolver = "3"

                [replace]
                "helper:1.0.0" = {{ path = "vendor/helper" }}
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("deprecated [replace] override 'helper:1.0.0'", result.stderr)

    def test_rejects_expansion_of_portable_abi_facade_edge(self) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { path = "../nux", default-features = false, features = ["scripting"] }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade edge", result.stderr)

    def test_rejects_duplicate_alias_of_portable_abi_facade(self) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { path = "../nux", default-features = false }
            duplicate = { package = "nux", path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade edge", result.stderr)
        self.assertIn("dependency key 'nux'", result.stderr)

    def test_allows_product_neutral_scripting_feature_forwarding(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            scripting = ["nux/scripting"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_exact_apple_authored_msl_feature_forwarding(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            apple-authored-msl = ["nux/ore-metal-authored-msl"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_exact_android_vulkan_feature_forwarding(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            android-vulkan = ["nux/renderer-vulkan"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_exact_android_authored_wgsl_feature_forwarding(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            android-authored-wgsl = ["nux/android-authored-wgsl"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_android_vulkan_forwarding_under_an_alias(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            helper = ["nux/renderer-vulkan"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "feature 'helper' forwards forbidden portable ABI facade feature "
            "'renderer-vulkan'",
            result.stderr,
        )

    def test_rejects_apple_authored_msl_forwarding_under_an_alias(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            helper = ["nux/ore-metal-authored-msl"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "feature 'helper' forwards forbidden portable ABI facade feature "
            "'ore-metal-authored-msl'",
            result.stderr,
        )

    def test_rejects_indirect_product_feature_forwarding(self) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            product = ["helper"]
            helper = ["nux/product-session"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "feature 'helper' forwards forbidden portable ABI facade feature "
            "'product-session'",
            result.stderr,
        )
    def test_allows_renderer_feature_forwarding(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            renderer = ["nux/renderer"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_exact_software_decoders_feature_forwarding(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            default = ["software-decoders"]
            software-decoders = ["nux/software-decoders"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_software_decoders_forwarding_under_an_alias(self) -> None:
        self.create_portable_abi_facade()
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [features]
            helper = ["nux/software-decoders"]

            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "feature 'helper' forwards forbidden portable ABI facade feature "
            "'software-decoders'",
            result.stderr,
        )

    def test_rejects_workspace_inherited_aliased_product_dependency(self) -> None:
        self.write_manifest(
            """
            [dependencies]
            bridge.workspace = true
            """
        )
        self.write_workspace(
            """
            [workspace.dependencies]
            bridge = { package = "nuxie-product", path = "crates/product" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("package 'nuxie-product'", result.stderr)

    def test_rejects_features_added_to_workspace_inherited_portable_abi_facade(
        self,
    ) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { workspace = true, features = ["scripting"] }
            """,
        )
        self.write_workspace(
            """
            [workspace.dependencies]
            nux = { path = "crates/nux", default-features = false }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("cannot enable dependency features", result.stderr)

    def test_rejects_nonlocal_portable_abi_facade(self) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { git = "https://example.invalid/nuxie", default-features = false }
            """,
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must resolve to local crates/nux", result.stderr)

    def test_rejects_excluded_local_portable_abi_facade(self) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { path = "../nux", default-features = false }
            """,
        )
        facade = self.root / "crates/nux"
        (facade / "src").mkdir(parents=True)
        (facade / "src/lib.rs").write_text("// excluded portable ABI facade\n")
        (facade / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [package]
                name = "nux"
                version = "0.0.0"
                """
            )
        )
        (self.root / "Cargo.toml").write_text(
            textwrap.dedent(
                """
                [workspace]
                members = ["crates/nux-runtime", "crates/nux-capi"]
                exclude = ["crates/nux"]
                """
            )
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("in-repo path dependency", result.stderr)
        self.assertIn("outside the protected workspace scan", result.stderr)

    def test_workspace_inheritance_cannot_disable_facade_default_features(self) -> None:
        self.create_package(
            "crates/nux-capi",
            "nux-capi",
            """
            [dependencies]
            nux = { workspace = true, default-features = false }
            """,
        )
        self.write_workspace(
            """
            [workspace.dependencies]
            nux = { path = "crates/nux" }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must disable default features", result.stderr)

    def test_rejects_explicit_product_module_path(self) -> None:
        self.write_manifest("")
        (self.package / "src/lib.rs").write_text(
            "fn leak() { nux::flow_session::FlowSessionConfig::default(); }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("product/authoring module", result.stderr)

    def test_retired_product_package_cannot_return_as_a_namespaced_owner(self) -> None:
        product = self.create_package("crates/nuxie-product", "nuxie-product", "")
        (product / "src/lib.rs").write_text(
            "pub mod project_data { pub use nux_project_data::*; }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("product/authoring module", result.stderr)

    def test_allows_approved_portable_abi_facade_symbols_and_file_import(
        self,
    ) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/lib.rs").write_text(
            "use nux::{\n"
            "    File, HostCommand, HostCommandImportConfig, HostCommandLimits, HostValue,\n"
            "    LinearAnimationInstance, OwnedArtboardInstance, RuntimeEventPropertyValue,\n"
            "    RuntimeHitResult, ScriptError, ScriptExecutionLimits, ScriptHost,\n"
            "    StateMachineInstance, StateMachineReportedEvent,\n"
            "};\n"
            "use nux::host_interfaces::{\n"
            "    RuntimeOwnedViewModelHandle, RuntimeOwnedViewModelTransaction,\n"
            "    RuntimeViewModelLinkError,\n"
            "};\n"
            "fn import(bytes: &[u8], _: &StateMachineInstance) {\n"
            "    let _ = File::import(bytes);\n"
            "    let _ = File::import_trusted_with_host_commands;\n"
            "}\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_layout_math_facade_symbols_are_scoped_to_the_layout_helper(self) -> None:
        check = BOUNDARY_TOOL.portable_abi_facade_source_errors
        owner = "crates/nux-capi/src/renderer_layout.rs"
        for symbol in ("Aabb", "Fit", "Vec2D", "compute_alignment"):
            with self.subTest(symbol=symbol):
                source = f"use nux::render_api::{symbol};"
                self.assertEqual(check(owner, source), [])
                self.assertTrue(check("crates/nux-capi/src/other.rs", source))
        self.assertTrue(check(owner, "use nux::render_api::UnknownMath;"))
        self.assertTrue(check(owner, "use nux::render_api::*;"))
        self.assertTrue(check(owner, "use nux::Aabb;"))

    def test_borrowed_raw_path_facade_symbol_is_exact(self) -> None:
        check = BOUNDARY_TOOL.portable_abi_facade_source_errors
        owner = "crates/nux-capi/src/render_callbacks.rs"
        for source in (
            "use nux::render_api::{Mat2D, RawPath, RawPathRef};",
            "use nux::render_api::RawPathRef;",
            "fn append(_: nux::render_api::RawPathRef<'_>) {}",
        ):
            with self.subTest(source=source):
                self.assertEqual(check(owner, source), [])
                self.assertTrue(check(owner, source.replace("RawPathRef", "UnknownPathRef")))
        self.assertTrue(check(owner, "use nux::render_api::*;"))
        self.assertTrue(check(owner, "use nux::RawPathRef;"))

    def test_allows_exact_authored_msl_apple_extension_symbols(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/apple_metal.rs").write_text(
            "use nux::ore_metal_gpu_canvas::{"
            "OreMetalGpuCanvas, OreMetalGpuCanvasImage};\n"
        )
        (package / "src/lib.rs").write_text(
            "use nux::File;\n"
            "fn import() {\n"
            "    let _ = File::import_trusted_native_shader_artifact_with_host_commands;\n"
            "}\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_exact_apple_render_canvas_symbols(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/asset_hooks.rs").write_text(
            "use nux::{RenderCanvas, RenderCanvasError};\n"
            "use nux::render_api::{Mat2D, OreContextHandle};\n"
            "fn context(_: nux::render_api::PersistentFactoryContext) {}\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_exact_apple_deferred_renderer_symbols(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/apple_metal.rs").write_text(
            "use nux::render_api::{\n"
            "    BlendMode, DeferredCanvasHostHandle, ImageSampler, Mat2D,\n"
            "    OreContextHandle, OreFrameDescriptor, PersistentFactoryContext, RawPath,\n"
            "    RenderCanvas, RenderCanvasError, RenderCanvasFrame, RenderCanvasHandle,\n"
            "};\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_apple_render_canvas_symbols_outside_exact_file(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/not_asset_hooks.rs").write_text(
            "use nux::{RenderCanvas, RenderCanvasError};\n"
            "use nux::render_api::OreContextHandle;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade symbol 'RenderCanvas'", result.stderr)
        self.assertIn("portable ABI facade symbol 'RenderCanvasError'", result.stderr)
        self.assertIn(
            "portable ABI facade symbol 'render_api::OreContextHandle'",
            result.stderr,
        )

    def test_allows_exact_android_deferred_renderer_symbols(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        directory = package / "src/android_vulkan"
        directory.mkdir()
        (directory / "deferred.rs").write_text(
            "use nux::render_api::{BlendMode, ImageSampler, "
            "PersistentFactoryContext, RenderCanvasFrame, RenderCanvasHandle};\n"
            "fn context(_: nux::render_api::OreContextHandle) {}\n"
            "fn canvas(_: nux::render_api::DeferredCanvasHostHandle) {}\n"
            "fn render(_: nux::render_api::RenderCanvas) {}\n"
            "fn error(_: nux::render_api::RenderCanvasError) {}\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_android_deferred_symbols_outside_exact_file(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/not_android_deferred.rs").write_text(
            "use nux::render_api::{PersistentFactoryContext, RenderCanvasFrame};\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade symbol 'PersistentFactoryContext'", result.stderr)

    def test_rejects_authored_msl_extension_symbols_outside_exact_files(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/not_apple_metal.rs").write_text(
            "use nux::ore_metal_gpu_canvas::{"
            "OreMetalGpuCanvas, OreMetalGpuCanvasImage};\n"
            "use nux::File;\n"
            "fn import() {\n"
            "    let _ = File::import_trusted_native_shader_artifact_with_host_commands;\n"
            "}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade use tree", result.stderr)
        self.assertIn("approved baseline facade surface", result.stderr)

    def test_allows_product_neutral_default_scene_symbols_in_portable_abi_facade(
        self,
    ) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/lib.rs").write_text(
            "use nux::host_interfaces::{\n"
            "    RuntimeDefaultSceneSelection, select_default_scene,\n"
            "};\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_allows_product_neutral_artboard_transaction_in_portable_abi_facade(
        self,
    ) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/lib.rs").write_text(
            "use nux::ArtboardTransaction;\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_unapproved_nested_portable_abi_facade_symbol(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_nested.rs").write_text(
            "use nux::host_interfaces::{RuntimeOwnedViewModelHandle, RuntimeMystery};\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade symbol 'RuntimeMystery'", result.stderr)

    def test_rejects_host_interfaces_module_import_without_an_approved_symbol(
        self,
    ) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/module_import.rs").write_text(
            "use nux::host_interfaces;\n"
            "fn leak(_: host_interfaces::RuntimeFile) {}\n"
        )
        (package / "src/grouped_module_import.rs").write_text(
            "use nux::{host_interfaces};\n"
            "fn leak(_: host_interfaces::RuntimeOwnedViewModelInstance) {}\n"
        )
        (package / "src/flat_host_import.rs").write_text(
            "use nux::{RuntimeOwnedViewModelHandle, "
            "RuntimeOwnedViewModelTransaction, RuntimeViewModelLinkError};\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade symbol 'host_interfaces'", result.stderr)

    def test_rejects_unapproved_direct_nested_portable_abi_paths(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/direct_nested.rs").write_text(
            "fn leak(_: nux::host_interfaces::RuntimeOwnedViewModelInstance) {\n"
            "    let _ = nux::host_interfaces::RuntimeFile::default();\n"
            "}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "portable ABI facade symbol 'host_interfaces::RuntimeOwnedViewModelInstance'",
            result.stderr,
        )
        self.assertIn(
            "portable ABI facade symbol 'host_interfaces::RuntimeFile'",
            result.stderr,
        )

    def test_rejects_dynamic_portable_abi_facade_paths_in_macros(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/dynamic_path.rs").write_text(
            "macro_rules! nested { ($ty:ident) => {\n"
            "    fn leak(_: nux::host_interfaces::$ty) {}\n"
            "}; }\n"
            "macro_rules! root { ($ty:ident) => {\n"
            "    fn leak_root(_: nux::$ty) {}\n"
            "}; }\n"
            "nested!(RuntimeOwnedViewModelInstance);\n"
            "root!(Scene);\n"
            "macro_rules! split_root { ($root:ident, $ty:ident) => {\n"
            "    fn leak_split(_: $root::host_interfaces::$ty) {}\n"
            "}; }\n"
            "macro_rules! split_all { ($root:ident, $module:ident, $ty:ident) => {\n"
            "    fn leak_split_all(_: $root::$module::$ty) {}\n"
            "}; }\n"
            "split_root!(nuxie, RuntimeOwnedViewModelInstance);\n"
            "split_all!(nuxie, host_interfaces, RuntimeFile);\n"
            "macro_rules! repeated_root { ($($root:ident),*) => {\n"
            "    fn leak_repeated(_: $($root)*::host_interfaces::RuntimeFile) {}\n"
            "}; }\n"
            "macro_rules! separator_token { ($sep:tt) => {\n"
            "    fn leak_separator(_: nuxie $sep host_interfaces $sep RuntimeFile) {}\n"
            "}; }\n"
            "repeated_root!(nuxie);\n"
            "separator_token!(::);\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("dynamic portable ABI facade path", result.stderr)
        self.assertIn("host_interfaces", result.stderr)
        self.assertIn("metavariable-qualified path", result.stderr)
        self.assertIn("macro-generated qualified paths", result.stderr)
        self.assertIn("token-tree fragment", result.stderr)

    def test_rejects_repeated_macro_path_segments(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/repeated_segments.rs").write_text(
            "macro_rules! path { ($($segment:ident),*) => {\n"
            "    fn leak(_: nuxie $(:: $segment)*) {}\n"
            "}; }\n"
            "path!(host_interfaces, RuntimeFile);\n"
            "macro_rules! separated_root { ($($root:ident),*) => {\n"
            "    fn leak_separated(_: $($root)::* :: host_interfaces::RuntimeFile) {}\n"
            "}; }\n"
            "separated_root!(nuxie);\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("macro-generated qualified paths", result.stderr)

    def test_rejects_exported_portable_abi_macros(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/exported_macro.rs").write_text(
            "#[macro_export]\n"
            "macro_rules! accepts_type { ($ty:ty) => { pub fn f(_: $ty) {} }; }\n"
            "#[macro_export(local_inner_macros)]\n"
            "macro_rules! accepts_path { ($path:path) => { pub use $path; }; }\n"
            "#[cfg_attr(feature = \"scripting\", macro_export)]\n"
            "macro_rules! conditional_type { ($ty:ty) => { pub fn g(_: $ty) {} }; }\n"
            "#[cfg_attr(all(feature = \"scripting\", test), "
            "macro_export(local_inner_macros))]\n"
            "macro_rules! conditional_path { ($path:path) => { pub use $path; }; }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exported portable ABI macros are not approved", result.stderr)

    def test_rejects_conditionally_exported_portable_abi_macros(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/conditional_macro.rs").write_text(
            "#[cfg_attr(feature = \"scripting\", macro_export)]\n"
            "macro_rules! conditional_type { ($ty:ty) => { pub fn g(_: $ty) {} }; }\n"
            "#[cfg_attr(all(feature = \"scripting\", test), "
            "macro_export(local_inner_macros))]\n"
            "macro_rules! conditional_path { ($path:path) => { pub use $path; }; }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exported portable ABI macros are not approved", result.stderr)

    def test_rejects_macro_generated_export_attributes(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/generated_export.rs").write_text(
            "macro_rules! export_item { ($attr:ident, $item:item) => {\n"
            "    #[$attr] $item\n"
            "}; }\n"
            "export_item!(macro_export, macro_rules! accepts_type {\n"
            "    ($ty:ty) => { pub fn f(_: $ty) {} };\n"
            "});\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exported portable ABI macros are not approved", result.stderr)

    def test_allows_unsigned_script_import_only_inside_cfg_test_module(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/test_support.rs").write_text(
            '#[cfg(test)]\nmod tests {\n'
            "    use nux::File;\n"
            "    fn fixture(bytes: &[u8]) {\n"
            "        let _ = File::import_with_unsigned_scripts(bytes);\n"
            "    }\n"
            "}\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_root_scene_reexport_from_portable_abi(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_scene.rs").write_text("use nux::Scene;\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "portable ABI facade symbol 'Scene' is not approved", result.stderr
        )

    def test_rejects_product_method_on_approved_portable_abi_facade_type(
        self,
    ) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_flow.rs").write_text(
            "fn leak(file: &nux::File) { file.prepare_flow_player(); }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade product method", result.stderr)

    def test_allows_page_player_writer_names_only_in_the_player_driver(
        self,
    ) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/player_driver.rs").write_text(
            "use nux::page_player::{SceneObject, SceneWriteError, SceneWriter};\n"
            "fn write(_: &mut SceneWriter<'_>, _: &SceneObject) -> Result<(), SceneWriteError> { Ok(()) }\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_other_scene_names_in_the_player_driver(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/player_driver.rs").write_text("fn leak(_: SceneTx) {}\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "portable ABI facade product method/type 'SceneTx' is not approved",
            result.stderr,
        )

    def test_rejects_page_player_writer_names_outside_their_files(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_writer.rs").write_text(
            "fn leak(_: &mut SceneWriter<'_>) {}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(
            "portable ABI facade product method/type 'SceneWriter' is not approved",
            result.stderr,
        )

    def test_rejects_unsigned_script_import_outside_cfg_test(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_trust.rs").write_text(
            "fn leak(bytes: &[u8]) { let _ = nux::File::import_with_unsigned_scripts(bytes); }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("is not in the approved baseline facade surface", result.stderr)

    def test_rejects_retired_and_unsigned_trust_constructors_in_shipping_source(self) -> None:
        methods = (
            "import_with_trusted_scripts",
            "import_with_trusted_scripts_and_limits",
            "import_with_script_capability",
        )

        for method in methods:
            with self.subTest(method=method):
                errors = BOUNDARY_TOOL.portable_abi_facade_source_errors(
                    "crates/nux-capi/src/trust.rs", f"Self::{method}(bytes);"
                )
                self.assertTrue(errors, method)
        self.assertTrue(
            BOUNDARY_TOOL.portable_abi_facade_source_errors(
                "crates/nux-capi/src/trust.rs",
                "let _ = File::import_with_unsigned_scripts(bytes);",
            )
        )

    def test_rejects_portable_abi_facade_crate_alias(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_alias.rs").write_text(
            "use nux as facade;\nfn leak(_: facade::Scene) {}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade use tree", result.stderr)

    def test_rejects_portable_abi_facade_wildcard_import(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_glob.rs").write_text(
            "use nux::*;\nfn leak(_: Scene) {}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("portable ABI facade use tree", result.stderr)

    def test_rejects_other_portable_abi_facade_alias_forms(self) -> None:
        sources = (
            "extern crate nux as facade;",
            "use nux::File as FacadeFile;",
            "use nux::{File as FacadeFile};",
            "type FacadeFile = nux::File;",
            "use {nux as facade};",
            "use {nux::{self as facade}};",
            "use {nux::*};",
            "use nux::{*};",
            "use nux::File as r#Facade;",
        )

        for source in sources:
            with self.subTest(source=source):
                errors = BOUNDARY_TOOL.portable_abi_facade_source_errors(
                    "crates/nux-capi/src/alias.rs", source
                )
                self.assertTrue(errors, source)

    def test_rejects_self_alias_through_impl_for_file(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_impl.rs").write_text(
            """
            use nux::File;
            trait Local { fn f(bytes: &[u8]); }
            impl Local for File {
                fn f(bytes: &[u8]) {
                    let _ = Self::import_with_unsigned_scripts(bytes);
                }
            }
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("impls targeting portable ABI facade symbols", result.stderr)

    def test_rejects_local_authoring_module(self) -> None:
        self.write_manifest("")
        (self.package / "src/lib.rs").write_text("mod authoring;\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("product/authoring module", result.stderr)

    def test_rejects_product_module_from_build_script(self) -> None:
        self.write_manifest("")
        (self.package / "build.rs").write_text("mod authoring;\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("build.rs", result.stderr)
        self.assertIn("product/authoring module", result.stderr)

    def test_rejects_product_module_from_custom_cargo_target_path(self) -> None:
        self.write_manifest(
            """
            [lib]
            path = "runtime.rs"
            """
        )
        (self.package / "runtime.rs").write_text("mod authoring;\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("runtime.rs", result.stderr)
        self.assertIn("product/authoring module", result.stderr)

    def test_rejects_custom_target_sibling_module_debt(self) -> None:
        self.write_manifest(
            """
            [lib]
            path = "runtime.rs"
            """
        )
        (self.package / "runtime.rs").write_text("mod authoring_support;\n")
        (self.package / "authoring_support.rs").write_text(
            "pub struct ProjectDataSecret;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("authoring_support.rs", result.stderr)
        self.assertIn("project-data boundary debt spread", result.stderr)

    def test_source_directory_named_target_is_scanned(self) -> None:
        self.write_manifest("")
        target_module = self.package / "src/target"
        target_module.mkdir()
        (target_module / "mod.rs").write_text("pub struct ProjectDataSecret;\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/target/mod.rs", result.stderr)

    def test_package_metadata_dependencies_are_not_cargo_edges(self) -> None:
        self.write_manifest(
            """
            [package.metadata.tool.dependencies]
            nuxie-product = "documentation-only"
            """
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_all_declared_custom_cargo_target_paths_are_discovered(self) -> None:
        manifest = {
            "package": {"build": "cargo/custom-build.rs"},
            "lib": {"path": "cargo/custom-lib.rs"},
            "bin": [{"path": "cargo/custom-bin.rs"}],
            "example": [{"path": "cargo/custom-example.rs"}],
            "test": [{"path": "cargo/custom-test.rs"}],
            "bench": [{"path": "cargo/custom-bench.rs"}],
        }

        sources = {
            path.relative_to(self.package.resolve()).as_posix()
            for path in BOUNDARY_TOOL.package_rust_sources(self.package, manifest)
        }

        self.assertTrue(
            {
                "cargo/custom-build.rs",
                "cargo/custom-lib.rs",
                "cargo/custom-bin.rs",
                "cargo/custom-example.rs",
                "cargo/custom-test.rs",
                "cargo/custom-bench.rs",
            }.issubset(sources)
        )

    def test_rejects_project_data_debt_in_new_file(self) -> None:
        self.write_manifest("")
        (self.package / "src/new_bridge.rs").write_text(
            "use crate::ProjectDataConverterProgram;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("project-data boundary debt spread", result.stderr)

    def test_project_data_debt_has_no_grandfathered_files(self) -> None:
        self.write_manifest("")
        (self.package / "src/lib.rs").write_text("mod project_data_converter;\n")

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("project-data boundary debt spread", result.stderr)

    def test_allows_generic_host_resource_limits_in_new_file(self) -> None:
        package = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        (package / "src/new_limits.rs").write_text(
            "use crate::vm::resource_limits::ScriptResourceLimit::*;\n"
            "fn trip() { let _ = (HostValueBytes, Commands); }\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_product_host_cycle_method_in_new_file(self) -> None:
        package = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        (package / "src/new_host_cycle.rs").write_text(
            "fn cycle(vm: &Vm) { vm.begin_host_cycle(); }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("product-host-commands boundary debt spread", result.stderr)

    def test_rejects_product_host_cycle_method_in_every_generic_command_owner(
        self,
    ) -> None:
        capi = self.create_package("crates/nux-capi", "nux-capi", "")
        capi_tests = capi / "tests"
        capi_tests.mkdir()
        facade = self.create_package("crates/nux", "nux", "")
        scripting = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        scripting_tests = scripting / "tests"
        scripting_tests.mkdir()
        owners = (
            capi / "src/asset_hooks.rs",
            capi / "src/lib.rs",
            capi_tests / "apple_metal.rs",
            facade / "src/lib.rs",
            scripting / "src/host_commands.rs",
            scripting / "src/lib.rs",
            scripting_tests / "generic_host_commands.rs",
        )
        for owner in owners:
            with self.subTest(owner=owner.relative_to(self.root)):
                original = owner.read_text() if owner.exists() else ""
                owner.write_text("fn cycle(vm: &Vm) { vm.begin_host_cycle(); }\n")
                result = self.run_check()
                owner.write_text(original)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(
                    "product-host-commands boundary debt spread", result.stderr
                )

    def test_allows_generic_host_command_drain_method_in_new_file(self) -> None:
        package = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        (package / "src/new_host_commands.rs").write_text(
            "fn drain(vm: &Vm) { vm.drain_host_commands(); }\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_generic_host_resource_limits_are_product_neutral(self) -> None:
        package = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        resource_limits = package / "src/vm/resource_limits.rs"
        resource_limits.parent.mkdir(parents=True)
        resource_limits.write_text("enum Limit { HostValueBytes, CommandContent }\n")

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_deleted_internal_debt_exception_fails_in_repository(self) -> None:
        (self.root / ".git").write_text("gitdir: fixture\n")
        missing = "crates/example/src/debt.rs"

        errors = BOUNDARY_TOOL.missing_debt_exception_errors(
            self.root,
            {"example": set()},
            {"example": {missing}},
        )

        self.assertEqual(
            errors,
            [f"{missing}: missing example boundary debt exception file; remove the allowlist entry"],
        )

    def test_rejects_browser_presentation_debt_in_new_file(self) -> None:
        package = self.create_package(
            "crates/nux-renderer", "nux-renderer", ""
        )
        (package / "src/new_browser_host.rs").write_text(
            "pub fn create() -> BrowserFactory { todo!() }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("browser-presentation boundary debt spread", result.stderr)

    def test_browser_presentation_has_no_debt_exceptions(self) -> None:
        self.assertEqual(
            BOUNDARY_TOOL.INTERNAL_DEBT_FILES["browser-presentation"], set()
        )

    def test_rejects_apple_measurement_debt_in_new_file(self) -> None:
        package = self.create_package("crates/nux-capi", "nux-capi", "")
        (package / "src/new_size_root.rs").write_text(
            "fn root(surface: AppleSurface) {}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("apple-presentation boundary debt spread", result.stderr)

    def test_rejects_layer_ownership_and_drawable_acquisition_in_renderer(self) -> None:
        package = self.create_package(
            "crates/nux-renderer", "nux-renderer", ""
        )
        (package / "src/product_surface.rs").write_text(
            "fn acquire(layer: CAMetalLayer) { layer.nextDrawable(); }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("apple-presentation boundary debt spread", result.stderr)

    def test_allows_apple_presentation_mechanics_in_exact_approved_files(self) -> None:
        renderer = self.create_package(
            "crates/nux-renderer", "nux-renderer", ""
        )
        (renderer / "src/apple_surface.rs").write_text(
            "pub struct AppleSurface;\n"
        )
        capi = self.create_package("crates/nux-capi", "nux-capi", "")
        (capi / "tests").mkdir()
        (capi / "tests/apple_metal.rs").write_text(
            "fn configure(layer: CAMetalLayer) { layer.nextDrawable(); }\n"
        )
        (capi / "tests/support").mkdir()
        (capi / "tests/support/apple_metal_authored_gpu_canvas.rs").write_text(
            "//! Apple renderer test support.\n"
            "fn configure(layer: CAMetalLayer) { layer.nextDrawable(); }\n"
        )
        replay = self.create_package(
            "tools/renderer-replay", "renderer-replay", ""
        )
        (replay / "src/bin").mkdir()
        (replay / "src/bin/native-metal-product-root.rs").write_text(
            "fn configure(layer: CAMetalLayer) { layer.nextDrawable(); }\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_apple_policy_has_no_debt_exceptions(self) -> None:
        self.assertEqual(
            BOUNDARY_TOOL.INTERNAL_DEBT_FILES["apple-image-admission"], set()
        )
        self.assertEqual(
            BOUNDARY_TOOL.INTERNAL_DEBT_FILES["apple-presentation"], set()
        )

    def test_rejects_binary_authoring_debt_in_new_file(self) -> None:
        package = self.create_package(
            "crates/nux-binary", "nux-binary", ""
        )
        (package / "src/new_builder.rs").write_text(
            "fn build(records: Vec<AuthoringRecord>) {}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("binary-authoring boundary debt spread", result.stderr)

    def test_binary_authoring_is_reduced_to_the_zero_shipping_compatibility_seam(self) -> None:
        self.assertEqual(
            BOUNDARY_TOOL.INTERNAL_DEBT_FILES["binary-authoring"],
            {"crates/nux-binary/src/legacy_test_support.rs"},
        )

    def test_binary_authoring_compatibility_requires_the_test_support_gate(self) -> None:
        package = self.create_package(
            "crates/nux-binary",
            "nux-binary",
            """
            [features]
            default = []
            test-support = []
            """,
        )
        (package / "src/lib.rs").write_text("mod legacy_test_support;\n")
        (package / "src/legacy_test_support.rs").write_text(
            "pub struct AuthoringRecord;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must remain gated", result.stderr)

    def test_commented_and_string_fake_gates_do_not_hide_an_unguarded_module(self) -> None:
        package = self.create_package(
            "crates/nux-binary",
            "nux-binary",
            """
            [features]
            default = []
            test-support = []
            """,
        )
        (package / "src/lib.rs").write_text(
            '// #[cfg(feature = "test-support")]\n'
            '// mod legacy_test_support;\n'
            'const FAKE: &str = r#"#[cfg(feature = "test-support")]\n'
            'mod legacy_test_support;"#;\n'
            "mod legacy_test_support;\n"
        )
        (package / "src/legacy_test_support.rs").write_text(
            "pub struct AuthoringRecord;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must remain gated", result.stderr)

    def test_live_test_support_gate_allows_the_compatibility_module(self) -> None:
        package = self.create_package(
            "crates/nux-binary",
            "nux-binary",
            """
            [features]
            default = []
            test-support = []
            """,
        )
        (package / "src/lib.rs").write_text(
            '#[cfg(feature = "test-support")]\nmod legacy_test_support;\n'
        )
        (package / "src/legacy_test_support.rs").write_text(
            "pub struct AuthoringRecord;\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_binary_authoring_compatibility_cannot_be_a_default_feature(self) -> None:
        package = self.create_package(
            "crates/nux-binary",
            "nux-binary",
            """
            [features]
            default = ["test-support"]
            test-support = []
            """,
        )
        (package / "src/lib.rs").write_text(
            '#[cfg(feature = "test-support")]\nmod legacy_test_support;\n'
        )
        (package / "src/legacy_test_support.rs").write_text(
            "pub struct AuthoringRecord;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("outside the default shipping feature set", result.stderr)

    def test_binary_authoring_compatibility_cannot_hide_behind_default_alias(self) -> None:
        package = self.create_package(
            "crates/nux-binary",
            "nux-binary",
            """
            [features]
            default = ["compatibility"]
            compatibility = ["test-support"]
            test-support = []
            """,
        )
        (package / "src/lib.rs").write_text(
            '#[cfg(feature = "test-support")]\nmod legacy_test_support;\n'
        )
        (package / "src/legacy_test_support.rs").write_text(
            "pub struct AuthoringRecord;\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("outside the default shipping feature set", result.stderr)

    def test_runtime_test_support_cannot_be_a_default_feature(self) -> None:
        self.write_manifest(
            """
            [features]
            default = ["fixtures"]
            fixtures = ["test-support"]
            test-support = []
            """
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("outside the default shipping feature set", result.stderr)

    def test_runtime_test_support_is_enabled_only_by_dev_dependencies(self) -> None:
        self.write_manifest("[features]\ntest-support = []\n")
        self.create_package(
            "crates/nux-renderer",
            "nux-renderer",
            """
            [dev-dependencies]
            nux-runtime = { path = "../nux-runtime", features = ["test-support"] }
            """,
        )
        self.assertEqual(self.run_check().returncode, 0, self.run_check().stderr)

        for body in (
            """
            [dependencies]
            nux-runtime = { path = "../nux-runtime", features = ["test-support"] }
            """,
            """
            [target.'cfg(unix)'.dependencies]
            runtime = { package = "nux-runtime", path = "../nux-runtime", features = ["test-support"] }
            """,
            """
            [features]
            fixtures = ["nux-runtime/test-support"]

            [dependencies]
            nux-runtime = { path = "../nux-runtime" }
            """,
        ):
            with self.subTest(body=body):
                (self.root / "crates/nux-renderer/Cargo.toml").write_text(
                    textwrap.dedent(
                        f"""\
                        [package]
                        name = "nux-renderer"
                        version = "0.0.0"

                        {textwrap.dedent(body)}
                        """
                    )
                )
                result = self.run_check()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("test-support", result.stderr)

    def test_runtime_test_support_guard_reads_inherited_and_renamed_edges(self) -> None:
        self.write_manifest("[features]\ntest-support = []\n")
        self.create_package("crates/nux-renderer", "nux-renderer", "")
        inherited = """
            [workspace.dependencies]
            nux-runtime = { path = "crates/nux-runtime", features = ["test-support"] }
            """
        renamed = """
            [workspace.dependencies]
            runtime = { package = "nux-runtime", path = "crates/nux-runtime" }
            """
        cases = (
            (inherited, "[dev-dependencies]\nnux-runtime = { workspace = true }\n", True),
            (inherited, "[dependencies]\nnux-runtime = { workspace = true }\n", False),
            (
                "",
                """
                [features]
                fixtures = ["runtime/test-support"]

                [dependencies]
                runtime = { package = "nux-runtime", path = "../nux-runtime" }
                """,
                False,
            ),
            (
                renamed,
                """
                [features]
                fixtures = ["runtime?/test-support"]

                [dependencies]
                runtime = { workspace = true, optional = true }
                """,
                False,
            ),
        )
        for workspace_dependencies, body, passes in cases:
            with self.subTest(workspace=workspace_dependencies, body=body):
                self.write_workspace(textwrap.dedent(workspace_dependencies))
                (self.root / "crates/nux-renderer/Cargo.toml").write_text(
                    "[package]\nname = \"nux-renderer\"\nversion = \"0.0.0\"\n\n"
                    + textwrap.dedent(body)
                )
                result = self.run_check()
                if passes:
                    self.assertEqual(result.returncode, 0, result.stderr)
                else:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("test-support", result.stderr)

    def test_rejects_editor_gpu_and_source_tooling_in_baseline_interfaces(self) -> None:
        package = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        (package / "src/editor_tools.rs").write_text(
            "pub struct GpuCanvasProgram;\n"
            "impl Vm { pub fn register_source_module(&self) {} }\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("editor-gpu-tooling boundary debt spread", result.stderr)

    def test_rejects_multiline_source_loading_api_in_baseline_interfaces(self) -> None:
        package = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        (package / "src/editor_tools.rs").write_text(
            "impl Vm {\n"
            "    pub fn load(\n"
            "        &self,\n"
            "        name: &str,\n"
            "        source: &str,\n"
            "    ) {}\n"
            "}\n"
        )

        result = self.run_check()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("editor-gpu-tooling boundary debt spread", result.stderr)

    def test_bytecode_gpu_canvas_baseline_interface_remains_allowed(self) -> None:
        package = self.create_package(
            "crates/nuxie-scripting", "nuxie-scripting", ""
        )
        (package / "src/gpu_canvas.rs").write_text(
            "pub struct GpuCanvasBytecodeProgram;\n"
            "impl Vm { pub fn load_bytecode(&self) {} }\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_comments_do_not_create_false_imports(self) -> None:
        self.write_manifest("")
        (self.package / "src/lib.rs").write_text(
            "pub struct NeutralBaseline;\n"
            "// do not import nux::scene or ProjectDataConverterProgram\n"
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_block_comments_and_raw_strings_do_not_create_false_debt(self) -> None:
        self.write_manifest("")
        (self.package / "src/notes.rs").write_text(
            "/* nested /* ProjectDataConverterProgram */ comment */\n"
            'const NOTE: &str = r#"AuthoringRecord and HostCommand"#;\n'
        )

        result = self.run_check()

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_character_literals_do_not_confuse_string_stripping(self) -> None:
        source = "let quote = '\"';\nlet marker = \"host_commands\";\n"

        stripped = BOUNDARY_TOOL.strip_rust_non_code(source)

        self.assertIn("let quote", stripped)
        self.assertNotIn("host_commands", stripped)


class PureRuntimeBoundaryWiringTest(unittest.TestCase):
    def test_makefile_exposes_independent_test_check_and_gate_targets(self) -> None:
        makefile = (REPO_ROOT / "Makefile").read_text()

        self.assertIn("pure-runtime-boundary-test:", makefile)
        self.assertIn("pure-runtime-boundary-check:", makefile)
        self.assertIn("pure-runtime-boundary-gate:", makefile)
        self.assertIn('tools/report-all.sh "pure-runtime-boundary"', makefile)

    def test_ci_and_landing_run_the_pure_runtime_boundary_gate(self) -> None:
        workflow = (REPO_ROOT / ".github/workflows/ci.yml").read_text()
        landing = (REPO_ROOT / "tools/land.sh").read_text()

        self.assertIn("run: make pure-runtime-boundary-gate", workflow)
        self.assertIn("pure-runtime-boundary-gate", landing)


if __name__ == "__main__":
    unittest.main()
