#!/usr/bin/env python3
"""Ratchet baseline/ABI/oracle packages against product-owned imports.

Nuxie-only architecture guard; no pinned C++ behavior or correspondence row.
See docs/pure-runtime-boundary.md for the ratified contract and the exact migration
debt that this checker prevents from spreading.
"""

from __future__ import annotations

import argparse
import ast
import functools
import pathlib
import re
import sys
import tomllib
from collections.abc import Iterator


FORBIDDEN_DEPENDENCIES = {
    "nux-apple-runtime",
    "nuxie",
    "nux-container",
    "nuxie-apple-adapter",
    "nuxie-authoring",
    "nuxie-browser-adapter",
    "nuxie-flow",
    "nuxie-product",
    "nuxie-product-scripting",
    "nuxie-project-data",
}
FORBIDDEN_DEPENDENCY_PREFIXES = (
    "nux-apple-",
    "nuxie-apple-",
    "nuxie-authoring-",
    "nuxie-browser-",
    "nuxie-flow-",
    "nuxie-product-",
    "nuxie-project-",
)

PRODUCT_LAYER_FORBIDDEN_SOURCE = re.compile(
    r"\b(?:UIKit|SwiftUI|AppKit|CAMetal(?:Layer|Drawable)?|MTLDrawable|wgpu)\b|"
    r"\bnuxie_renderer\s*::"
)

# All workspace packages are protected by default. These named packages are
# current/future owners above the baseline, plus the browser parity executable
# that deliberately drives the protected facade and generated oracle fixture.
# The separate browser-WebGPU guard prevents that tool from owning product
# lifecycle policy. Adding another exemption is an architecture-policy change
# reviewed in the same diff as the new package.
UNPROTECTED_WORKSPACE_PACKAGES = {
    "browser-renderer-smoke",
    "nux-apple-product-extension",
    "nuxie-project-data",
    "nuxie-project-data-scripting",
}
PRODUCT_LAYER_PACKAGES = {
    "nux-apple-product-extension",
    "nuxie-project-data",
    "nuxie-project-data-scripting",
}
EXTERNAL_OWNER_PACKAGES = {"nuxie-browser-adapter"}
# Exemption means a package is an upward-facing owner or consumer. Protected
# packages must therefore never depend on any exempt package, even when its
# name does not follow one of the reserved product prefixes.
FORBIDDEN_DEPENDENCIES.update(UNPROTECTED_WORKSPACE_PACKAGES)

# The portable ABI reaches baseline facade symbols through nuxie. This is a
# permanent, narrow baseline edge rather than migration debt: the whole nuxie
# package is protected, while the C consumer is restricted to this exact edge
# and approved symbols.
PORTABLE_ABI_FACADE_EDGE = ("nux-capi", "nuxie")
ANDROID_PRODUCT_DATA_EDGE = ("nux-capi", "nuxie-project-data-scripting")
ANDROID_PRODUCT_IMPORT_ALLOWED_SYMBOLS = {
    "crates/nux-capi/src/android_product_import.rs": {
        "ProjectDataScriptProgramAdapter",
    },
    "crates/nux-capi/tests/android_project_data_import.rs": {
        "ProjectDataConverterCatalog",
        "ProjectDataConverterDefinition",
        "ProjectDataConverterEasing",
        "ProjectDataConverterKind",
        "ProjectDataConverterOutputType",
        "ProjectDataConverterSpec",
    },
}
ANDROID_PRODUCT_IMPORT_ALLOWED_DEBT_MARKERS = {
    "crates/nux-capi/src/android_product_import.rs": {"ProjectData"},
    "crates/nux-capi/tests/android_project_data_import.rs": {"ProjectData"},
}
ANDROID_PRODUCT_IMPORT_ALLOWED_VOCABULARY = {
    "crates/nux-capi/src/android_product_import.rs": {
        "nuxie_project_data_scripting",
        "ProjectDataScriptProgramAdapter",
    },
    "crates/nux-capi/tests/android_project_data_import.rs": {
        "nuxie_project_data",
        "ProjectDO",
        *ANDROID_PRODUCT_IMPORT_ALLOWED_SYMBOLS[
            "crates/nux-capi/tests/android_project_data_import.rs"
        ],
    },
}
ANDROID_PRODUCT_IMPORT_ALLOWED_PRODUCT_LINES = {
    "crates/nux-capi/src/android_product_import.rs": {
        "Some(nuxie_project_data_scripting::ProjectDataScriptProgramAdapter::shared()),"
    },
    "crates/nux-capi/tests/android_project_data_import.rs": {
        "use nuxie_project_data::{"
    },
}
ANDROID_PRODUCT_IMPORT_EXPECTED_SNIPPETS = {
    "crates/nux-capi/src/lib.rs": (
        '#[cfg(all(\n'
        '    feature = "android-vulkan",\n'
        '    feature = "scripting",\n'
        '    feature = "android-authored-wgsl"\n'
        '))]\n'
        "mod android_product_import;"
    ),
    "crates/nux-capi/src/android_product_import.rs": (
        "Some(nuxie_project_data_scripting::"
        "ProjectDataScriptProgramAdapter::shared()),"
    ),
    "crates/nux-capi/tests/android_project_data_import.rs": (
        "use nuxie_project_data::{\n"
        "    ProjectDataConverterCatalog, ProjectDataConverterDefinition, "
        "ProjectDataConverterEasing,\n"
        "    ProjectDataConverterKind, ProjectDataConverterOutputType, "
        "ProjectDataConverterSpec,\n"
        "};"
    ),
}
ANDROID_PRODUCT_IMPORT_EXCLUSIVE_TOKENS = {
    "crates/nux-capi/src/lib.rs": "mod android_product_import;",
    "crates/nux-capi/src/android_product_import.rs": "nuxie_project_data_scripting",
    "crates/nux-capi/tests/android_project_data_import.rs": "nuxie_project_data",
}
PORTABLE_ABI_FACADE_ALLOWED_FORWARDED_FEATURES = {
    "renderer",
    "renderer-metal",
    "scripting",
}
PORTABLE_ABI_FACADE_ALLOWED_FEATURE_FORWARDINGS = {
    ("android-vulkan", "renderer-vulkan"),
    ("android-authored-wgsl", "android-authored-wgsl"),
    ("apple-authored-msl", "ore-metal-authored-msl"),
}
PORTABLE_ABI_FACADE_ALLOWED_SYMBOLS = {
    "AudioAsset",
    "Artboard",
    "ArtboardInstance",
    "ArtboardTransaction",
    "BlendMode",
    "ColorInt",
    "Factory",
    "FileAssetLoader",
    "FileAssetLoaderRef",
    "FileImportLimits",
    "File",
    "FileAsset",
    "FileAssetKind",
    "FillRule",
    "GpuCanvasPassState",
    "GpuCanvasError",
    "GpuCanvasPipelineShaders",
    "GpuCanvasPipelineState",
    "GpuCanvasPlan",
    "GpuCanvasShader",
    "GpuCanvasShaderArtifact",
    "GpuCanvasShaderLoad",
    "GpuCanvasShaderProfile",
    "HostCommand",
    "HostCommandImportConfig",
    "HostCommandLimits",
    "HostValue",
    "ImageDecodeError",
    "ImageFilter",
    "ImageSampler",
    "ImageWrap",
    "LinearAnimationInstance",
    "Mat2D",
    "OwnedArtboardInstance",
    "PersistentFactory",
    "PersistentFactoryContext",
    "RawPath",
    "RenderBuffer",
    "RenderBufferFlags",
    "RenderBufferType",
    "RenderImage",
    "RenderGpuCanvasShader",
    "RenderMode",
    "RenderPaint",
    "RenderPaintStyle",
    "RenderPath",
    "Renderer",
    "RenderShader",
    "RuntimeEventPropertyValue",
    "RuntimeFactoryHandle",
    "RuntimeFileHandle",
    "RuntimeFileWeakHandle",
    "RuntimeHitResult",
    "RuntimeOwnedViewModelGraphTransaction",
    "RuntimeOwnedViewModelHandle",
    "RuntimeOwnedViewModelInstance",
    "RuntimeOwnedViewModelTransaction",
    "RuntimeValueMarker",
    "RuntimeValuePolicy",
    "RuntimeValuePolicyError",
    "RuntimeValuePolicyOperation",
    "RuntimeCheckedValueBatchEntry",
    "RuntimeCheckedValueBatchResult",
    "RuntimeCheckedValueInput",
    "RuntimeCheckedValueRefusal",
    "runtime_checked_value_write",
    "runtime_checked_value_write_batch",
    "script_checked_value_input",
    "script_checked_value_write_batch",
    "script_list_property_values",
    "ScriptVm",
    "ScriptHostExtensionInstance",
    "RuntimeValueRuleReport",
    "RuntimeRuleGroup",
    "RuntimeRuleGroupMember",
    "RuntimeValueRule",
    "RuntimeValueRuleKind",
    "RuntimeValueRuleMode",
    "RuntimeViewModelChange",
    "RuntimeViewModelChangeCapture",
    "RuntimeViewModelChangeValue",
    "RuntimeViewModelGraphTransactionError",
    "RuntimeViewModelLinkError",
    "ScriptAsset",
    "ScriptError",
    "ScriptExecutionCapability",
    "ScriptExecutionLimits",
    "ScriptHost",
    "ScriptHostExtension",
    "ScriptProgramAdapter",
    "ScriptedDrawable",
    "ScriptedFile",
    "StateMachineInstance",
    "StateMachineReportedEvent",
    "StrokeCap",
    "StrokeJoin",
    "ViewModelInstance",
    "WgpuFactory",
    "WgpuFrame",
    "CoreHandle",
    "FontAsset",
    "ImageAsset",
    "NoopScriptHostExtension",
    "import_native",
    "import_scripted",
}
PORTABLE_ABI_FACADE_ALLOWED_MODULE_SYMBOLS = {
    "render_api": {
        "Mat2D",
        "NullFactory",
        "RawPath",
        "RawPathRef",
        "RecordingFactory",
    },
    "host_interfaces": {
        "RuntimeDefaultSceneSelection",
        "RuntimeOwnedViewModelHandle",
        "RuntimeOwnedViewModelTransaction",
        "RuntimeViewModelLinkError",
        "select_default_scene",
    },
}
PORTABLE_ABI_FACADE_FILE_MODULE_SYMBOLS = {
    # The shared executor drives the runtime's command queue and server with
    # a persistent factory.
    "crates/nux-capi/src/executor.rs": {
        "command_queue": {"CommandQueue"},
        "command_server": {"CommandServer"},
        "render_api": {"PersistentFactory"},
    },
    # The C player is the page player: its inputs, step, playback, events
    # and errors, and the step timer its tests read.
    "crates/nux-capi/src/lib.rs": {
        "hosted_scene": {"StepTimer"},
        "page_player": {
            "Effects",
            "ErrorKind",
            "FocusInput",
            "Input",
            "OwnedPlayerEvent",
            "OwnedPlayerEventProperty",
            "OwnedPlayerEventPropertyValue",
            "PagePlayer",
            "Playback",
            "Pointer",
            "PointerKind",
            "Step",
            "StepEventBudget",
            "is_poisoned",
            "own_reported_events",
        },
    },
    # A live move call is a page player operation.
    "crates/nux-capi/src/live_moves.rs": {
        "page_player": {"Operation"},
    },
    # Live move tests: the page's screens, flights and steps, the hosted
    # scene's counters, and a page player stepped directly.
    "crates/nux-capi/src/live_move_tests.rs": {
        "hosted_scene": {"bookkeeping_counts", "enabled", "membership_revision"},
        "live_move": {"LiveMoves", "carry", "records", "screens"},
        "page_player": {"Effects", "PagePlayer", "Step", "seconds_since_event"},
    },
    # A host's player driver: the page player's driver round, its writer,
    # the objects and rows it names, and a report's field text.
    "crates/nux-capi/src/player_driver.rs": {
        "page_player": {
            "DriverFault",
            "DriverRound",
            "FieldText",
            "HostDriver",
            "MAX_DRIVER_ROUNDS",
            "OwnedPlayerEvent",
            "OwnedPlayerEventProperty",
            "OwnedPlayerEventPropertyValue",
            "RuntimeGeometryHitPathSegment",
            "RuntimeListRowKey",
            "SceneObject",
            "SceneWriteError",
            "SceneWriter",
        },
    },
    # Where a host places a platform view over a box: the page player's
    # island read, its clip layers and its refusal.
    "crates/nux-capi/src/island_frames.rs": {
        "page_player": {"ClipLayer", "IslandReadError", "island_frame"},
    },
    # What a host needs to draw an engine text field as the platform's own:
    # the page player's text field read, its text copy and their refusal.
    "crates/nux-capi/src/text_fields.rs": {
        "page_player": {"TextFieldReadError", "scene_text", "text_field_look"},
    },
    # A host pairs the platform view over a box with the box's semantic
    # node: the page player's lookup of the object a scene object names.
    "crates/nux-capi/src/semantic_snapshot.rs": {
        "page_player": {"scene_object_handle"},
    },
    # View model capture walks the hosted scene's index and counts the walk.
    "crates/nux-capi/src/player_view_models.rs": {
        "hosted_scene": {"HostedIndex", "Walk", "record_walk"},
    },
    # The image size callback reports the render API's size state.
    "crates/nux-capi/src/render_callbacks.rs": {
        "render_api": {"RenderImageSizeState"},
    },
    # Video enumeration walks the hosted scene's index, counts the walk and
    # reads a live move's membership.
    "crates/nux-capi/src/video.rs": {
        "hosted_scene": {"HostedIndex", "Walk", "enabled", "membership_revision", "record_walk"},
        "live_move": {"LiveMoves"},
    },
    # The collapsed-row device probe measures the hosted scene's walks.
    "crates/nux-capi/tests/live_moves_collapsed_device_probe.rs": {
        "hosted_scene": {"WalkCounts", "measure_walks", "measured_step_phases"},
    },
    "crates/nux-capi/src/renderer_layout.rs": {
        "render_api": {"Aabb", "Fit", "Vec2D", "compute_alignment"},
    },
    "crates/nux-capi/src/android_vulkan/deferred.rs": {
        # The Factory trait's own signature types, which the deferred
        # replay factory implements and forwards: render API mechanics.
        "render_api": {
            "BlendMode",
            "DeferredCanvasHostHandle",
            "ImageMeshInstancesHandle",
            "LayerMaskMode",
            "RenderCanvasFrameMode",
            "StrokeParams",
            "ImageSampler",
            "OreContextHandle",
            "PersistentFactoryContext",
            "RenderCanvas",
            "RenderCanvasError",
            "RenderCanvasFrame",
            "RenderCanvasHandle",
        },
    },
    "crates/nux-capi/src/apple_metal.rs": {
        "ore_metal_gpu_canvas": {
            "OreMetalGpuCanvas",
            "OreMetalGpuCanvasImage",
        },
        # As the Android factory: the Factory trait's own signature types.
        "render_api": {
            "BlendMode",
            "DeferredCanvasHostHandle",
            "ImageMeshInstancesHandle",
            "ImageSampler",
            "LayerMaskMode",
            "OreContextHandle",
            "OreFrameDescriptor",
            "PersistentFactoryContext",
            "RenderCanvas",
            "RenderCanvasError",
            "RenderCanvasFrame",
            "RenderCanvasFrameMode",
            "RenderCanvasHandle",
            "StrokeParams",
        },
    },
    "crates/nux-capi/src/asset_hooks.rs": {
        # The deferred host's image-mesh factory hook returns this handle.
        "render_api": {
            "DeferredCanvasHostHandle",
            "ImageMeshInstancesHandle",
            "OreContextHandle",
            "PersistentFactoryContext",
            "RenderCanvas",
            "RenderCanvasError",
        },
    },
}
PORTABLE_ABI_FACADE_FILE_SYMBOLS = {
    # A checked-value write from a form script names its own Screen's view
    # model as the checked root.
    "crates/nux-capi/src/value_rule_script.rs": {
        "RuntimeCheckedValueRoot",
        "script_checked_value_root",
    },
    "crates/nux-capi/src/form_script_tests.rs": {
        "RuntimeCheckedValueRoot",
        "ScriptViewModel",
        "runtime_checked_value_root",
    },
    # Live move tests: a moved instance's artboard and a fresh view model.
    "crates/nux-capi/src/live_move_tests.rs": {
        "RuntimeArtboardInstanceHandle",
        "ViewModelInstanceRuntime",
    },
    # Player driver tests: a row's artboard.
    "crates/nux-capi/src/player_driver.rs": {
        "RuntimeArtboardInstanceHandle",
    },
    "crates/nux-capi/src/asset_hooks.rs": {
        "RenderCanvas",
        "RenderCanvasError",
    },
    # Scroll region tests: a row's artboard, to read its viewport and offset.
    "crates/nux-capi/src/scroll_region_tests.rs": {
        "RuntimeArtboardInstanceHandle",
    },
}
PORTABLE_ABI_FACADE_PRODUCT_METHOD = re.compile(
    r"\b(?:prepare_flow_[A-Za-z0-9_]*|import_with_(?:trusted_scripts|"
    r"trusted_scripts_and_limits|script_capability)|"
    r"FlowSession[A-Za-z0-9_]*|"
    r"Scene(?:Tx)?[A-Za-z0-9_]*|ProjectData[A-Za-z0-9_]*)\b"
)
# The page player's writer, which a registered player driver uses to change
# the mounted page's objects and rows. These are runtime mechanics, not the
# old product scene lifecycle; every other `Scene...` name stays refused.
PAGE_PLAYER_WRITER_NAMES = {"SceneObject", "SceneWriteError", "SceneWriter"}
PORTABLE_ABI_FACADE_FILE_SCENE_NAMES = {
    "crates/nux-capi/src/lib.rs": {"SceneWriter"},
    "crates/nux-capi/src/player_driver.rs": PAGE_PLAYER_WRITER_NAMES,
}
# Exact baseline paths used by the semantic/text and video C adapters. These
# are not permission to import the runtime or video module wholesale.
PORTABLE_ABI_FACADE_FILE_PATHS = {
    # The shared executor's retained factory.
    "crates/nux-capi/src/executor.rs": {
        "runtime::factory::RuntimeFactoryHandle",
    },
    # Live move tests: a host font, focus and semantic state, text input,
    # layout, node positions and registry reads of moved objects.
    "crates/nux-capi/src/live_move_tests.rs": {
        "runtime::assets::font_asset::FontAsset",
        "runtime::core::CoreArena",
        "runtime::focus_data::FocusData",
        "runtime::generated::core_registry::CoreRegistry",
        "runtime::generated::world_transform_component_base::WorldTransformComponentBase",
        "runtime::layout_component::LayoutComponent",
        "runtime::node::Node",
        "runtime::semantic::semantic_data::SemanticData",
        "runtime::semantic::semantic_node::SemanticNode",
        "runtime::semantic::semantic_node::SemanticNodeRef",
        "runtime::text::font_hb::HbFont",
        "runtime::text::text_input::TextInput",
        "runtime::viewmodel::viewmodel_instance::ViewModelInstance",
    },
    # Player driver tests: a row's list, layout and nested artboard host,
    # read through the registry.
    "crates/nux-capi/src/player_driver.rs": {
        "runtime::artboard_component_list::ArtboardComponentList",
        "runtime::generated::core_registry::CoreRegistry",
        "runtime::layout_component::LayoutComponent",
        "runtime::nested_artboard_layout::NestedArtboardLayout",
    },
    # A reopened decoder's playback settings and actions, driven through the
    # C API as the iOS host does.
    "crates/nux-capi/tests/video_reclaim_position.rs": {
        "video::playback::DecoderAction",
        "video::playback::Playback",
        "video::playback::PlaybackSettings",
        "video::playback::SuspensionReason",
    },
    "crates/nux-capi/src/data_binding.rs": {
        "runtime::core::CoreHandle", "runtime::text::text_value_run::TextValueRun",
    },
    # The font hooks implement the runtime text engine's Font and fallback
    # traits for host-provided fonts and glyph pictures.
    "crates/nux-capi/src/fonts.rs": {
        "runtime::math::raw_path::RawPath",
        "runtime::text::font_hb::FileProbe", "runtime::text::font_hb::HbFont",
        "runtime::text::font_hb::HostGlyphPicture", "runtime::text::font_hb::HostPictureScope",
        "runtime::text::text_engine::ColorGlyphPaintType", "runtime::text::text_engine::Coord",
        "runtime::text::text_engine::Font", "runtime::text::text_engine::FontRef",
        "runtime::text::text_engine::TextRun", "runtime::text::text_engine::set_fallback_proc",
    },
    # Keyboard input reaches the runtime's focus keys.
    "crates/nux-capi/src/lib.rs": {
        "runtime::input::focusable::Key", "runtime::input::focusable::KeyModifiers",
    },
    # Published-file tests: a string write through the registry and the
    # list and observer types they inspect.
    "crates/nux-capi/src/field_read_tests.rs": {
        "runtime::generated::core_registry::CoreRegistry",
    },
    "crates/nux-capi/src/list_acquire_tests.rs": {
        "runtime::viewmodel::viewmodel_instance::ViewModelInstance",
        "runtime::viewmodel::viewmodel_instance_list::ViewModelInstanceList",
        "runtime::viewmodel::viewmodel_instance_list_item::ViewModelInstanceListItem",
        "runtime::viewmodel::viewmodel_instance_value::ViewModelInstanceValueDelegate",
        "runtime::viewmodel::viewmodel_instance_value::ViewModelInstanceValueDelegateHandle",
    },
    "crates/nux-capi/tests/data_binding.rs": {
        "runtime::viewmodel::viewmodel_instance_value::ViewModelInstanceValueDelegate",
        "runtime::viewmodel::viewmodel_instance_value::ViewModelInstanceValueDelegateHandle",
    },
    "crates/nux-capi/src/semantic_types.rs": {
        "runtime::semantic::semantic_role::SemanticRole",
        "runtime::semantic::semantic_state::SemanticState",
        "runtime::semantic::semantic_trait::SemanticTrait",
        # Its tests check the check-state values and the generated base.
        "runtime::semantic::semantic_state::SemanticCheckState",
        "runtime::generated::semantic::semantic_data_base::SemanticDataBase",
    },
    "crates/nux-capi/src/semantic_snapshot.rs": {
        "runtime::data_bind::data_context::DataContext",
        "runtime::generated::custom_property_string_base::CustomPropertyStringBase",
        "runtime::generated::text::text_input_base::TextInputBase",
        "runtime::text::text_input::TextInput",
        "runtime::artboard::Artboard",
        "runtime::core::CoreHandle", "runtime::core::CoreType",
        "runtime::custom_property_string::CustomPropertyString",
        "runtime::semantic::semantic_data::SemanticData",
        "runtime::semantic::semantic_manager::RuntimeSemanticManagerHandle",
        "runtime::semantic::semantic_manager::SemanticManager",
        "runtime::semantic::semantic_node::SemanticNode",
        "runtime::semantic::semantic_node::SemanticNodeRef",
        "runtime::semantic::semantic_snapshot::SemanticsDiffNode",
        "runtime::semantic::semantic_state::SemanticState",
        "runtime::semantic::semantic_provider::SemanticGeometryError",
        "runtime::semantic::semantic_provider::validate_semantic_geometry",
        # The capture's scroll regions, collected by the runtime.
        "runtime::semantic::semantic_scroll_regions::ScrollRegion",
        "runtime::semantic::semantic_scroll_regions::ScrollRegions",
        "runtime::semantic::semantic_scroll_regions::ScrollRegionsError",
        # A host's reveal of a node and move of a region's content.
        "runtime::semantic::semantic_reveal::semantic_reveal",
        "runtime::math::vec2d::Vec2D",
        "runtime::text::text_value_run::TextValueRun",
        "runtime::generated::core_registry::CoreRegistry",
        "runtime::generated::component_base::ComponentBase",
        "runtime::generated::layout_component_base::LayoutComponentBase",
        "runtime::math::path_types::PathDirection",
    },
    # Scroll region tests: each row's list, viewport box and scroll offset,
    # the oracle for the regions read through the C edge, and a viewport
    # clip rebuilt past the geometry budget.
    "crates/nux-capi/src/scroll_region_tests.rs": {
        "runtime::artboard_component_list::ArtboardComponentList",
        "runtime::constraints::scrolling::scroll_constraint::ScrollConstraint",
        "runtime::layout_component::LayoutComponent",
        "runtime::math::path_types::PathDirection",
    },
    # Text field tests: a font the host gives through a view model's font,
    # as a host on the Rust API gives it; the C API sets no font in a view
    # model.
    "crates/nux-capi/src/text_fields_tests.rs": {
        "runtime::text::font_hb::HbFont",
        "runtime::viewmodel::viewmodel_instance::ViewModelInstance",
        "runtime::viewmodel::viewmodel_instance_asset_font::ViewModelInstanceAssetFont",
    },
    # The island read fails as a semantic capture does on a clip past the
    # geometry budget or with a bad path.
    "crates/nux-capi/src/island_frames.rs": {
        "runtime::semantic::semantic_provider::SemanticGeometryError",
    },
    # Semantic reveal tests: a live node, to find a boundary node and to
    # disable a button through its semantic data.
    "crates/nux-capi/src/semantic_reveal_tests.rs": {
        "runtime::semantic::semantic_data::SemanticData",
        "runtime::semantic::semantic_node::SemanticNodeRef",
    },
    "crates/nux-capi/src/text_geometry.rs": {
        "runtime::core::CoreHandle",
        "runtime::math::vec2d::Vec2D",
        "runtime::semantic::semantic_provider::root_transform_point",
        "runtime::text::text_input::TextInput",
        "runtime::layout_component::LayoutComponent", "runtime::text::text::Text",
        "runtime::text::text_value_run::TextValueRun",
        "runtime::generated::component_base::ComponentBaseCallbacks",
    },
    "crates/nux-capi/src/video.rs": {
        "runtime::generated::core_registry::CoreCapabilities",
        "runtime::semantic::semantic_snapshot::Bounds",
        "video::Video", "video::VideoAsset",
        "video::playback::Command", "video::playback::DecoderAction",
        "video::playback::PlaybackError", "video::playback::PlaybackEvent",
        "video::playback::PlaybackState", "video::playback::SuspensionReason",
        "video::readiness::FirstFrameGate", "video::readiness::Readiness",
        "video::visibility::is_visible_in", "video::captions::CaptionTrack",
        "video::captions::Cue",
        # Loop-range writes go through the video's property writes.
        "video::properties::Write",
    },
    "crates/nux-capi/src/video_resources.rs": {
        "video::Video", "video::resources::Allocation", "video::resources::DecoderBudget",
        "video::resources::DecoderRequest", "video::resources::allocate",
        "video::playback::Command", "video::playback::DecoderAction",
        "video::playback::SuspensionReason",
    },
    "crates/nux-capi/src/video_sync.rs": {
        # A media clock report compares the video's position before and after.
        "video::Video", "video::properties::POSITION",
        "video::playback::Command", "video::playback::PlaybackError",
        "video::sync::MediaClock", "video::sync::SyncError",
        "video::sync::SynchronizationGroup", "video::sync::report_media_clock",
    },
}


def facade_import_paths(body: str) -> list[str] | None:
    """Expand plain Rust use trees; aliases, globs and dynamic tokens fail closed."""
    tokens = re.findall(r"::|[A-Za-z_][A-Za-z0-9_]*|[{},]|\S", body)
    index = 0

    def tree(prefix: list[str]) -> list[str]:
        nonlocal index
        path = prefix[:]
        while index < len(tokens):
            token = tokens[index]
            index += 1
            if token == "{":
                result = []
                while index < len(tokens) and tokens[index] != "}":
                    result.extend(tree(path))
                    if tokens[index] == ",":
                        index += 1
                    elif tokens[index] != "}":
                        raise ValueError()
                if index >= len(tokens) or tokens[index] != "}":
                    raise ValueError()
                index += 1
                if not result:
                    raise ValueError()
                return result
            if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", token) or token in {"as", "self", "super", "crate"}:
                raise ValueError()
            path.append(token)
            if index < len(tokens) and tokens[index] == "::":
                index += 1
                continue
            return ["::".join(path)]
        raise ValueError()

    try:
        paths = tree([])
        return paths if index == len(tokens) else None
    except (ValueError, IndexError):
        return None
PORTABLE_ABI_FORBIDDEN_VOCABULARY = re.compile(
    r"(?-i:\b[A-Za-z0-9_]*(?:Apple|CAMetal(?:Layer|Drawable)?|FlowSession|"
    r"NuxExperience|Experience(?:Context|Package|Session)|Project(?:DO|Data)|"
    r"PackageSession|NuxPackage|NuxArtifact)(?:[A-Z_][A-Za-z0-9_]*)?\b)|"
    r"(?-i:\b(?:NuxProduct[A-Za-z0-9_]*|[A-Za-z0-9_]*Product(?:Session|"
    r"Context|Package|ABI|Api|Host|Runtime|Operation|Result|Value)"
    r"[A-Za-z0-9_]*)\b)|"
    r"(?i:(?<![A-Za-z0-9])(?:[a-z0-9]+_)*(?:nux_)?(?:apple|flow_session|"
    r"experience|project_(?:do|data)|package_session|nux_package|nux_artifact)"
    r"(?:_[a-z0-9]+)*(?![A-Za-z0-9]))|"
    r"(?i:(?<![A-Za-z0-9])(?:[a-z0-9]+_)*(?:nux_)?product_(?:session|"
    r"context|package|abi|api|host|runtime|operation|result|value)"
    r"(?:_[a-z0-9]+)*(?![A-Za-z0-9]))|"
    r"(?i:\bnuxie[-_]product(?:[-_][A-Za-z0-9_-]+)?\b|"
    r"\bnux[-_]container\b)",
)
PORTABLE_ABI_CONTRACT_SUFFIXES = {
    ".c",
    ".cc",
    ".cpp",
    ".h",
    ".inc",
    ".m",
    ".md",
    ".mm",
    ".modulemap",
    ".rs",
    ".swift",
    ".toml",
}
# Apple vocabulary is allowed only in the exact files that declare, implement,
# or exercise the Apple platform extension. Product vocabulary remains
# forbidden even in these files, and Apple terms in portable ABI files still
# fail closed.
APPLE_PLATFORM_EXTENSION_VOCABULARY_FILES = {
    "crates/nux-capi/examples/video_apple.rs",
    "crates/nux-capi/Cargo.toml",
    "crates/nux-capi/build.rs",
    "crates/nux-capi/cbindgen.toml",
    "crates/nux-capi/include/module.modulemap",
    "crates/nux-capi/include/nux_capi.generated.h",
    "crates/nux-capi/include/nux_capi.h",
    "crates/nux-capi/include/nux_capi_apple.h",
    "crates/nux-capi/smoke/capi_metal_smoke.c",
    "crates/nux-capi/smoke/capi_metal_smoke.swift",
    "crates/nux-capi/smoke/distribution_consumer.c",
    "crates/nux-capi/src/apple_metal.rs",
    "crates/nux-capi/src/lib.rs",
    "crates/nux-capi/tests/apple_metal.rs",
    "crates/nux-capi/tests/support/apple_metal_authored_gpu_canvas.rs",
    # Its apple-metal module drives the C API as the iOS video host does.
    "crates/nux-capi/tests/video_reclaim_position.rs",
}
APPLE_PLATFORM_EXTENSION_VOCABULARY = re.compile(
    r"(?i:(?:[A-Za-z0-9_-]*apple[A-Za-z0-9_-]*)|CAMetal(?:Layer|Drawable)?)"
)
# This precedence check prevents a platform-qualified product term (for
# example AppleProductSession or apple_experience_context) from hiding inside
# an otherwise approved Apple token.
PORTABLE_ABI_PRODUCT_VOCABULARY = re.compile(
    r"(?-i:(?:FlowSession|NuxExperience|Experience(?:Context|Package|Session)|"
    r"Project(?:DO|Data)|PackageSession|NuxPackage|NuxArtifact|"
    r"NuxProduct[A-Za-z0-9_]*|Product(?:Session|Context|Package|ABI|Api|Host|"
    r"Runtime|Operation|Result|Value)))|"
    r"(?i:(?:flow_session|experience|project_(?:do|data)|package_session|"
    r"nux_package|nux_artifact|product_(?:session|context|package|abi|api|host|"
    r"runtime|operation|result|value)))"
)
DIRECT_NUXIE_PATH = re.compile(
    r"\bnuxie\s*::\s*(?P<symbol>[A-Za-z_][A-Za-z0-9_]*)"
    r"(?:\s*::\s*(?P<nested_symbol>[A-Za-z_][A-Za-z0-9_]*))?"
)
DYNAMIC_NUXIE_PATH = re.compile(
    r"\bnuxie\s*::\s*(?:(?P<module>[A-Za-z_][A-Za-z0-9_]*)\s*::\s*)?\$"
)
# A macro can otherwise synthesize `nuxie::...` from separate identifiers and
# bypass every literal-path check. `$crate::` is Rust's fixed current-crate
# path, but every caller-supplied qualified root fails closed in nux-capi.
METAVARIABLE_QUALIFIED_PATH = re.compile(
    r"\$(?!crate\b)(?P<metavar>[A-Za-z_][A-Za-z0-9_]*)\s*::"
)
MACRO_RULES_DEFINITION = re.compile(
    r"\bmacro_rules!\s*(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*(?P<opening>[{([])"
)
MACRO_TOKEN_TREE_FRAGMENT = re.compile(
    r"\$[A-Za-z_][A-Za-z0-9_]*\s*:\s*tt\b"
)
MACRO_EXPORT_TOKEN = re.compile(r"\bmacro_export\b")
RUST_USE_STATEMENT = re.compile(r"\buse\b(?P<body>[^;]*);", re.DOTALL)
NUXIE_EXTERN_CRATE = re.compile(r"\bextern\s+crate\s+nuxie\b")
FILE_ASSOCIATED_ITEM = re.compile(
    r"(?:<\s*)?\bFile\b(?:\s*>)?\s*::\s*(?P<item>[A-Za-z_][A-Za-z0-9_]*)"
)
PORTABLE_ABI_FACADE_TYPE_ALIAS = re.compile(
    r"\btype\s+[A-Za-z_][A-Za-z0-9_]*(?:\s*<[^;=]*>)?\s*=\s*"
    r"(?:::)?(?:nuxie\s*::\s*)?(?:"
    + "|".join(sorted(PORTABLE_ABI_FACADE_ALLOWED_SYMBOLS))
    + r")\b"
)
PORTABLE_ABI_FACADE_ALLOWED_FILE_ASSOCIATED_ITEMS = {
    "import",
    "import_trusted_with_host_commands",
}
PORTABLE_ABI_FACADE_FILE_ASSOCIATED_ITEMS = {
    "crates/nux-capi/src/lib.rs": {
        "import_trusted_native_shader_artifact_with_host_commands",
    },
}
PORTABLE_ABI_FACADE_TEST_ONLY_FILE_ASSOCIATED_ITEMS = {
    "import_with_unsigned_scripts",
}

# Exact third-party path providers intentionally excluded from the root Cargo
# workspace. New entries require an architecture-policy review; a blanket
# vendor/ prefix would let first-party helpers hide from the protected scan.
AUDITED_UNSCANNED_THIRD_PARTY_PATHS = {
    "vendor/jpeg-decoder-0.3.2-rive-v9f",
    "vendor/symphonia-bundle-flac-0.5.5",
    "vendor/symphonia-bundle-mp3-0.5.5",
    "vendor/symphonia-format-riff-0.5.5",
    "vendor/symphonia-utils-xiph-0.5.5",
    "vendor/taffy-0.15.0-nuxie-css",
    "vendor/vk-mem-0.5.0",
}

# These are file-level ratchet exceptions, not compliant dependencies. A new
# file containing either marker family fails. Deleting entries is allowed and
# should happen as the migration in docs/pure-runtime-boundary.md proceeds.
INTERNAL_DEBT_FILES = {
    "editor-gpu-tooling": set(),
    "apple-image-admission": set(),
    "apple-presentation": set(),
    # A single compatibility shim keeps pinned nuxie-dev authoring builds
    # source-compatible. It is compiled only with nuxie-binary's non-default
    # test-support feature and must not spread into protected consumers.
    "binary-authoring": {"crates/nuxie-binary/src/legacy_test_support.rs"},
    "browser-presentation": set(),
    "project-data": set(),
    "product-host-commands": set(),
}
INTERNAL_DEBT_MARKERS = {
    "editor-gpu-tooling": re.compile(
        r"\bGpuCanvas(?:Program|RenderPlan)\b|"
        r"\bpub\s+fn\s+(?:eval|register_source_module)\b|"
        r"\bpub\s+fn\s+load\s*\([^)]*\bsource\s*:\s*&str"
    ),
    "apple-image-admission": re.compile(
        r"\bAPPLE_SAFE_IMAGE_|\bvalidate_image_bytes\b"
    ),
    "apple-presentation": re.compile(
        r"\bApple(?:PresentationCompletion|Surface)\b|"
        r"\bSurfaceDisposition\b|\bCAMetal(?:Drawable|Layer)\b|\bnextDrawable\b"
    ),
    "binary-authoring": re.compile(
        r"\bAuthoring(?:Property|Record|Value)\b|\bfrom_authoring_records\b"
    ),
    "browser-presentation": re.compile(
        r"\bBrowser(?:Factory|Frame|ResizeError)\b|\bbrowser_surface_lifecycle\b"
    ),
    "project-data": re.compile(r"\bProjectData|\bproject_data_converter\b"),
    "product-host-commands": re.compile(
        r"\b(?:begin|rollback)_host_cycle\b|\b(?:checkpoint|rollback)_host_effects\b|"
        r"\bdrain_flow_host_commands\b|\bhost_cycle_active\b"
    ),
}

# These exact files own approved product-neutral platform or host mechanics
# rather than grandfathered architecture debt. The marker still rejects those
# mechanics in every other protected source file.
APPROVED_NEUTRAL_MECHANICS_FILES = {
    "apple-presentation": {
        "crates/nux-capi/examples/video_apple.rs",
        "crates/nux-capi/tests/apple_metal.rs",
        "crates/nux-capi/tests/support/apple_metal_authored_gpu_canvas.rs",
        "crates/nux-capi/src/apple_metal.rs",
        "crates/nuxie-renderer/src/native_apple_surface.rs",
        "crates/nuxie-renderer/src/apple_surface.rs",
        "crates/nuxie-renderer/src/lib.rs",
        "tools/renderer-replay/src/bin/native-metal-product-root.rs",
    },
}

# The exact renderer translation preserves upstream-shaped inline module zones.
# Their `#[path]` values are static, relative, and confined to the renderer
# crate, but resolving them requires Rust's nested-module context rather than
# the generic package-edge scanner.
ALLOWED_INLINE_PATH_ATTRIBUTE_FILES = {
    "crates/nuxie-renderer/src/mechanical_port.rs",
}

EXPLICIT_PRODUCT_PATH = re.compile(
    r"\b(?:nuxie::(?:flow_session|scene)|"
    r"nuxie_(?:authoring|flow|product(?:_scripting)?|project_data)|nux_container)::"
)
LOCAL_PRODUCT_MODULE = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:mod|use)\s+"
    r"(?:(?:crate|self|super)::)*(?:authoring|flow_session)(?:::|\s*;)"
)
RUST_STRING_LITERAL = (
    r'(?P<literal>"(?:\\.|[^"\\])*"|'
    r'r(?P<hashes>#{0,255})"(?P<raw>.*?)"(?P=hashes))'
)
RUST_PATH_SOURCE_EDGE = re.compile(
    rf"\bpath\s*=\s*{RUST_STRING_LITERAL}", re.DOTALL
)
RUST_INCLUDE_SOURCE_EDGE = re.compile(
    rf"\binclude\s*!\s*\(\s*{RUST_STRING_LITERAL}\s*\)", re.DOTALL
)
RUST_INCLUDE_INVOCATION = re.compile(r"\binclude\s*!\s*[\(\[\{]")
RUST_DATA_INCLUDE_SOURCE_EDGE = re.compile(
    rf"\b(?P<macro>include_(?:bytes|str))\s*!\s*\(\s*"
    rf"{RUST_STRING_LITERAL}\s*\)",
    re.DOTALL,
)
RUST_DATA_INCLUDE_MANIFEST_EDGE = re.compile(
    rf"\b(?P<macro>include_(?:bytes|str))\s*!\s*\(\s*concat\s*!\s*\(\s*"
    rf'env\s*!\s*\(\s*"CARGO_MANIFEST_DIR"\s*\)\s*,\s*'
    rf"{RUST_STRING_LITERAL}\s*\)\s*\)",
    re.DOTALL,
)
RUST_DATA_INCLUDE_OUT_DIR_EDGE = re.compile(
    rf'\b(?P<macro>include_(?:bytes|str))\s*!\s*\(\s*concat\s*!\s*\(\s*'
    rf'env\s*!\s*\(\s*"OUT_DIR"\s*\)\s*,\s*'
    rf"{RUST_STRING_LITERAL}\s*\)\s*\)",
    re.DOTALL,
)
RUST_DATA_INCLUDE_INVOCATION = re.compile(
    r"\binclude_(?:bytes|str)\s*!\s*[\(\[\{]"
)
RUST_PATH_ASSIGNMENT = re.compile(r"\bpath\s*=")
CFG_ATTRIBUTE_START = re.compile(r"#\s*\[\s*cfg\s*\(")
RUST_MODULE_AFTER_CFG = re.compile(
    r"\s*(?:#\s*\[[^\]]*\]\s*)*"
    r"(?:pub(?:\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{"
)
ALLOWED_DYNAMIC_INCLUDES = {
    "crates/nuxie-renderer/tests/native_metal_resource_shaders.rs": re.compile(
        r'include!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\)\s*,'
        r'\s*"/mechanical_shader_generated/runtime_shader_exports\.rs"\s*\)\s*\)'
    ),
    "crates/nuxie-runtime/src/objects.rs": re.compile(
        r'include!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\)\s*,'
        r'\s*"/runtime_objects\.rs"\s*\)\s*\)'
    ),
    "crates/nuxie-renderer/src/mechanical_port/source/renderer/src/metal/background_shader_compiler_mm.rs": re.compile(
        r'include!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\)\s*,'
        r'\s*"/mechanical_shader_generated/runtime_shader_exports\.rs"\s*\)\s*\)'
    ),
    "crates/nuxie-renderer/src/mechanical_port/vulkan/renderer_src_vulkan_vulkan_shaders_cpp__impl.rs": re.compile(
        r'include!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\)\s*,'
        r'\s*"/vulkan_spirv_embedded\.rs"\s*\)\s*\)'
    ),
}
GENERATED_SHADER_SOURCE_INCLUDE = re.compile(
    r'include_str!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\)\s*,'
    r'\s*"/mechanical_shader_generated/[A-Za-z0-9_]+(?:\.[A-Za-z0-9_]+)+"\s*\)\s*\)'
)
ALLOWED_DYNAMIC_DATA_INCLUDES = {
    "crates/nuxie-renderer/src/mechanical_port/source/renderer/src/metal/background_shader_compiler_mm.rs": re.compile(
        r'include_str!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\)'
    ),
    "crates/nuxie-renderer/src/mechanical_port/source/renderer/src/metal/render_context_metal_impl_mm.rs": re.compile(
        r'include_bytes!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\)'
    ),
    # The native Metal backend's shader compile plan and background compiler
    # read the same generated shader sources and exports as the mechanical
    # Metal port, by exact generated file name under OUT_DIR. The draw
    # shader's namespace inventory test reads the generated combinations
    # its metallib is compiled from.
    **{
        path: GENERATED_SHADER_SOURCE_INCLUDE
        for path in (
            "crates/nuxie-renderer/src/native_metal/background_shader_compiler.rs",
            "crates/nuxie-renderer/src/native_metal/draw_shader.rs",
            "crates/nuxie-renderer/src/native_metal/shader_compile_plan.rs",
        )
    },
}

BINARY_AUTHORING_COMPATIBILITY_FILE = (
    "crates/nuxie-binary/src/legacy_test_support.rs"
)
BINARY_AUTHORING_COMPATIBILITY_MODULE = re.compile(
    r'#\s*\[\s*cfg\s*\(\s*feature\s*=\s*"test-support"\s*\)\s*\]\s*'
    r"mod\s+legacy_test_support\s*;"
)


def normalized_package_name(name: str) -> str:
    return name.strip().replace("_", "-")


def is_forbidden_dependency(name: str) -> bool:
    normalized = normalized_package_name(name)
    return normalized in FORBIDDEN_DEPENDENCIES or normalized.startswith(
        FORBIDDEN_DEPENDENCY_PREFIXES
    )


def dependency_tables(
    value: object, path: tuple[str, ...] = ()
) -> Iterator[tuple[tuple[str, ...], dict[str, object]]]:
    if not isinstance(value, dict):
        return
    dependency_table_names = (
        "dependencies",
        "dev-dependencies",
        "build-dependencies",
    )
    for table_name in dependency_table_names:
        table = value.get(table_name)
        if isinstance(table, dict):
            yield (*path, table_name), table
    # Cargo dependency edges may additionally occur directly below
    # [target.<selector>]. Arbitrary package/tool metadata can also contain a
    # table named `dependencies`; it is data, not a Cargo edge.
    if path:
        return
    targets = value.get("target")
    if not isinstance(targets, dict):
        return
    for selector, target in targets.items():
        if not isinstance(target, dict):
            continue
        for table_name in dependency_table_names:
            table = target.get(table_name)
            if isinstance(table, dict):
                yield ("target", str(selector), table_name), table


# Packages whose non-default `test-support` feature carries test-only
# fixtures. It must stay out of their default feature set.
TEST_SUPPORT_FEATURE_PACKAGES = {"nuxie-binary", "nuxie-runtime"}
# Runtime test support may reach no shipping build at all: only a
# dev-dependency may enable it, never a normal, build or target dependency,
# nor a feature forwarding.
DEV_ONLY_TEST_SUPPORT_PACKAGES = {"nuxie-runtime"}


def test_support_shipping_errors(
    package: str,
    manifest: dict[str, object],
    workspace_dependencies: dict[str, object],
) -> list[str]:
    errors = []
    # Every shipping dependency's local name, renamed or not, mapped to the
    # package Cargo resolves it to, so feature forwarding through a rename is
    # read as the package it enables.
    shipping_packages: dict[str, str] = {}
    for path, table in dependency_tables(manifest):
        if path[-1] == "dev-dependencies":
            continue
        for name, specification in table.items():
            if isinstance(specification, dict) and specification.get("workspace") is True:
                # An inherited edge carries the [workspace.dependencies]
                # declaration's features and package rename.
                specification, inheritance_error = inherited_dependency_specification(
                    name, specification, workspace_dependencies
                )
                if inheritance_error is not None:
                    continue
            dependency = normalized_package_name(dependency_package(name, specification))
            shipping_packages[normalized_package_name(name)] = dependency
            if (
                dependency in DEV_ONLY_TEST_SUPPORT_PACKAGES
                and isinstance(specification, dict)
                and "test-support" in (specification.get("features") or [])
            ):
                errors.append(
                    f"{package}/Cargo.toml: {dependency} test-support may be "
                    f"enabled only by a dev-dependency, not [{'.'.join(path)}]"
                )
    features = manifest.get("features", {})
    if isinstance(features, dict):
        for feature_name, activations in features.items():
            for activation in activations if isinstance(activations, list) else []:
                if not isinstance(activation, str):
                    continue
                match = re.fullmatch(r"([A-Za-z0-9_-]+)\??/test-support", activation)
                if not match:
                    continue
                name = normalized_package_name(match.group(1))
                if shipping_packages.get(name, name) in DEV_ONLY_TEST_SUPPORT_PACKAGES:
                    errors.append(
                        f"{package}/Cargo.toml: feature {feature_name!r} forwards "
                        f"{match.group(1)} test-support into a shipping feature"
                    )
    return errors


def dependency_package(dependency_name: str, specification: object) -> str:
    if isinstance(specification, dict):
        package = specification.get("package")
        if isinstance(package, str):
            return package
    return dependency_name


def workspace_packages(
    repo_root: pathlib.Path,
) -> tuple[
    list[tuple[str, str, dict[str, object]]],
    dict[str, object],
    set[str],
    list[str],
]:
    errors: list[str] = []
    workspace_path = repo_root / "Cargo.toml"
    try:
        workspace_manifest = tomllib.loads(workspace_path.read_text())
    except (OSError, tomllib.TOMLDecodeError) as error:
        return [], {}, set(), [
            f"Cargo.toml: cannot parse workspace manifest: {error}"
        ]

    workspace = workspace_manifest.get("workspace")
    members = workspace.get("members") if isinstance(workspace, dict) else None
    if not isinstance(members, list) or not all(
        isinstance(member, str) for member in members
    ):
        return [], {}, set(), [
            "Cargo.toml: [workspace].members must be a string array"
        ]

    workspace_dependencies = workspace.get("dependencies", {})
    if not isinstance(workspace_dependencies, dict):
        return [], {}, set(), [
            "Cargo.toml: [workspace.dependencies] must be a table"
        ]
    excluded = workspace.get("exclude", [])
    if not isinstance(excluded, list) or not all(
        isinstance(pattern, str) for pattern in excluded
    ):
        return [], {}, set(), [
            "Cargo.toml: [workspace].exclude must be a string array"
        ]

    excluded_paths: set[str] = set()
    for excluded_path in excluded:
        resolved_excluded = (repo_root / excluded_path).resolve()
        try:
            excluded_paths.add(resolved_excluded.relative_to(repo_root).as_posix())
        except ValueError:
            errors.append(
                f"Cargo.toml: workspace exclude escapes repository: {excluded_path}"
            )

    def is_excluded(relative: str) -> bool:
        # Cargo treats exclude entries as literal paths, even though workspace
        # member entries support globs.
        return relative in excluded_paths

    member_paths: set[str] = set()
    if isinstance(workspace_manifest.get("package"), dict):
        member_paths.add(".")

    # Cargo configuration can override dependency providers with higher
    # precedence than the workspace manifest. Keep committed provider changes
    # in the root Cargo.toml, where this checker can resolve and audit them as
    # part of the protected graph.
    for cargo_config_relative in (".cargo/config.toml", ".cargo/config"):
        cargo_config_path = repo_root / cargo_config_relative
        if not cargo_config_path.is_file():
            continue
        try:
            cargo_config = tomllib.loads(cargo_config_path.read_text())
        except (OSError, tomllib.TOMLDecodeError) as error:
            errors.append(
                f"{cargo_config_relative}: cannot parse Cargo configuration: {error}"
            )
            continue
        for override_name in ("patch", "paths", "source"):
            if cargo_config.get(override_name):
                errors.append(
                    f"{cargo_config_relative}: dependency provider override "
                    f"[{override_name}] is not allowed; declare an audited "
                    "[patch] in Cargo.toml instead"
                )

    patches = workspace_manifest.get("patch", {})
    if not isinstance(patches, dict):
        errors.append("Cargo.toml: [patch] must be a table")
        patches = {}
    for source_name, source_patches in patches.items():
        if not isinstance(source_patches, dict):
            errors.append(f"Cargo.toml: [patch.{source_name}] must be a table")
            continue
        for patch_name, specification in source_patches.items():
            if not isinstance(specification, dict):
                continue
            patch_path = specification.get("path")
            if not isinstance(patch_path, str):
                continue
            resolved_patch = (repo_root / patch_path).resolve()
            try:
                relative = resolved_patch.relative_to(repo_root).as_posix()
            except ValueError:
                errors.append(
                    f"Cargo.toml: path patch {patch_name!r} escapes repository: "
                    f"{patch_path}"
                )
                continue
            patch_manifest_path = resolved_patch / "Cargo.toml"
            try:
                patch_manifest = tomllib.loads(patch_manifest_path.read_text())
            except (OSError, tomllib.TOMLDecodeError) as error:
                errors.append(
                    f"Cargo.toml: cannot parse path patch {patch_name!r} provider "
                    f"{relative}/Cargo.toml: {error}"
                )
                continue
            patch_package = patch_manifest.get("package")
            patch_package_name = (
                patch_package.get("name") if isinstance(patch_package, dict) else None
            )
            if not isinstance(patch_package_name, str) or not patch_package_name.strip():
                errors.append(
                    f"Cargo.toml: path patch {patch_name!r} provider "
                    f"{relative}/Cargo.toml requires [package].name"
                )
                continue
            if is_forbidden_dependency(patch_package_name):
                errors.append(
                    f"Cargo.toml: path patch {patch_name!r} resolves to product "
                    f"package {patch_package_name!r}"
                )
            if is_excluded(relative):
                if relative not in AUDITED_UNSCANNED_THIRD_PARTY_PATHS:
                    errors.append(
                        f"Cargo.toml: path patch {patch_name!r} resolves to excluded "
                        f"provider {relative!r} outside the protected workspace scan"
                    )
                continue
            member_paths.add(relative)

    replacements = workspace_manifest.get("replace", {})
    if not isinstance(replacements, dict):
        errors.append("Cargo.toml: [replace] must be a table")
    else:
        for replacement_name in replacements:
            errors.append(
                f"Cargo.toml: deprecated [replace] override {replacement_name!r} "
                "is not allowed; use an audited [patch] or workspace dependency"
            )

    for member in members:
        matches = (
            sorted(repo_root.glob(member))
            if any(character in member for character in "*?[")
            else [repo_root / member]
        )
        if not matches:
            errors.append(
                f"Cargo.toml: workspace member pattern {member!r} matched nothing"
            )
            continue
        for match in matches:
            try:
                relative = match.relative_to(repo_root).as_posix()
            except ValueError:
                errors.append(f"Cargo.toml: workspace member escapes repository: {member}")
                continue
            if not is_excluded(relative):
                member_paths.add(relative)

    packages: list[tuple[str, str, dict[str, object]]] = []
    parsed_paths: set[str] = set()
    pending_paths = sorted(member_paths)
    while pending_paths:
        relative = pending_paths.pop(0)
        if relative in parsed_paths:
            continue
        parsed_paths.add(relative)
        manifest_path = repo_root / relative / "Cargo.toml"
        try:
            manifest = tomllib.loads(manifest_path.read_text())
        except (OSError, tomllib.TOMLDecodeError) as error:
            errors.append(f"{relative}/Cargo.toml: cannot parse manifest: {error}")
            continue
        package = manifest.get("package")
        name = package.get("name") if isinstance(package, dict) else None
        if not isinstance(name, str) or not name.strip():
            errors.append(f"{relative}/Cargo.toml: [package].name is required")
            continue
        packages.append((relative, normalized_package_name(name), manifest))

        for _, dependencies in dependency_tables(manifest):
            for dependency_name, specification in dependencies.items():
                effective_specification = specification
                inherited = (
                    isinstance(specification, dict)
                    and specification.get("workspace") is True
                )
                if inherited:
                    effective_specification, inheritance_error = (
                        inherited_dependency_specification(
                            dependency_name, specification, workspace_dependencies
                        )
                    )
                    if inheritance_error is not None:
                        continue
                if not isinstance(effective_specification, dict):
                    continue
                dependency_path = effective_specification.get("path")
                if not isinstance(dependency_path, str):
                    continue
                # Cargo resolves paths declared in [workspace.dependencies]
                # from the workspace root, not from the inheriting member.
                dependency_base = repo_root if inherited else manifest_path.parent
                resolved_path = (dependency_base / dependency_path).resolve()
                try:
                    implicit_relative = resolved_path.relative_to(repo_root).as_posix()
                except ValueError:
                    continue
                if not (resolved_path / "Cargo.toml").is_file():
                    continue
                if is_excluded(implicit_relative):
                    continue
                if implicit_relative not in parsed_paths:
                    pending_paths.append(implicit_relative)
                    pending_paths.sort()

    return packages, workspace_dependencies, excluded_paths, errors


def portable_abi_facade_edge_error(
    package_name: str,
    table_path: tuple[str, ...],
    dependency_name: str,
    resolved_name: str,
    specification: object,
    resolved_path: str | None,
) -> str | None:
    if (package_name, normalized_package_name(resolved_name)) != PORTABLE_ABI_FACADE_EDGE:
        return "not-approved"
    if not isinstance(specification, dict):
        return "portable ABI facade edge is only approved in [dependencies]"
    if normalized_package_name(dependency_name) != "nuxie":
        return "portable ABI facade edge must use dependency key 'nuxie'"
    if resolved_path != "crates/nuxie":
        return "portable ABI facade edge must resolve to local crates/nuxie"
    if specification.get("default-features") is not False:
        return "portable ABI facade edge must disable default features"
    if table_path == ("dev-dependencies",):
        if specification.get("features") != ["test-support"]:
            return "portable ABI facade dev edge may enable only test-support"
        return None
    if table_path != ("dependencies",):
        return "portable ABI facade edge is only approved in [dependencies]"
    features = specification.get("features", [])
    if features not in (None, []) and features != ():
        return "portable ABI facade edge cannot enable dependency features"
    return None


def android_product_data_edge_error(
    package_name: str,
    table_path: tuple[str, ...],
    dependency_name: str,
    resolved_name: str,
    specification: object,
    resolved_path: str | None,
) -> str | None:
    if (
        package_name == "nux-capi"
        and normalized_package_name(resolved_name) == "nuxie-project-data"
    ):
        if table_path != ("dev-dependencies",) or not isinstance(specification, dict):
            return "direct project-data access is approved only for C API fixture tests"
        if normalized_package_name(dependency_name) != "nuxie-project-data":
            return "C API fixture edge must use dependency key 'nuxie-project-data'"
        if resolved_path != "crates/nuxie-project-data":
            return "C API fixture edge must resolve to local crates/nuxie-project-data"
        features = specification.get("features", [])
        if features not in (None, []) and features != ():
            return "C API fixture edge cannot enable dependency features"
        return None
    if (package_name, normalized_package_name(resolved_name)) != ANDROID_PRODUCT_DATA_EDGE:
        return "not-approved"
    if table_path != ("dependencies",) or not isinstance(specification, dict):
        return "Android product-data edge is only approved in [dependencies]"
    if normalized_package_name(dependency_name) != "nuxie-project-data-scripting":
        return (
            "Android product-data edge must use dependency key "
            "'nuxie-project-data-scripting'"
        )
    if resolved_path != "crates/nuxie-project-data-scripting":
        return (
            "Android product-data edge must resolve to local "
            "crates/nuxie-project-data-scripting"
        )
    if specification.get("optional") is not True:
        return "Android product-data edge must remain optional"
    features = specification.get("features", [])
    if features not in (None, []) and features != ():
        return "Android product-data edge cannot enable dependency features"
    return None


def nuxie_self_test_dependency_error(
    package_name: str,
    package_path: str,
    table_path: tuple[str, ...],
    dependency_name: str,
    resolved_name: str,
    specification: object,
    resolved_path: str | None,
) -> str | None:
    if package_name != "nuxie" or normalized_package_name(resolved_name) != "nuxie":
        return "not-approved"
    if resolved_path != package_path:
        return "not-approved"
    if table_path != ("dev-dependencies",) or not isinstance(specification, dict):
        return "nuxie self edge is only approved in [dev-dependencies]"
    if normalized_package_name(dependency_name) != "nuxie":
        return "nuxie self edge must use dependency key 'nuxie'"
    if specification.get("default-features") is not False:
        return "nuxie self edge must disable default features"
    if specification.get("features") not in (
        ["test-support"],
        ["scripting", "test-support"],
    ):
        return "nuxie self edge may enable only scripting and test-support"
    return None


def portable_abi_test_support_dependency_error(
    package_name: str,
    table_path: tuple[str, ...],
    dependency_name: str,
    resolved_name: str,
    specification: object,
    resolved_path: str | None,
) -> str | None:
    if (
        package_name != PORTABLE_ABI_FACADE_EDGE[0]
        or normalized_package_name(resolved_name) != PORTABLE_ABI_FACADE_EDGE[1]
        or table_path != ("dev-dependencies",)
    ):
        return "not-approved"
    if not isinstance(specification, dict):
        return "portable ABI test-support edge must use a dependency table"
    if normalized_package_name(dependency_name) != PORTABLE_ABI_FACADE_EDGE[1]:
        return "portable ABI test-support edge must use dependency key 'nuxie'"
    if resolved_path != "crates/nuxie":
        return "portable ABI test-support edge must resolve to local crates/nuxie"
    if specification.get("default-features") is not False:
        return "portable ABI test-support edge must disable default features"
    if specification.get("features") != ["test-support"]:
        return "portable ABI test-support edge may enable only the test-support feature"
    return None


def _blank_non_newlines(characters: list[str], start: int, end: int) -> None:
    for index in range(start, end):
        if characters[index] not in "\r\n":
            characters[index] = " "


def _strip_rust(source: str, *, blank_literals: bool) -> str:
    """Blank comments and optionally literals while preserving positions."""

    characters = list(source)
    length = len(source)
    index = 0
    while index < length:
        if source.startswith("//", index):
            end = source.find("\n", index + 2)
            end = length if end < 0 else end
            _blank_non_newlines(characters, index, end)
            index = end
            continue
        if source.startswith("/*", index):
            depth = 1
            end = index + 2
            while end < length and depth:
                if source.startswith("/*", end):
                    depth += 1
                    end += 2
                elif source.startswith("*/", end):
                    depth -= 1
                    end += 2
                else:
                    end += 1
            _blank_non_newlines(characters, index, end)
            index = end
            continue

        char_start = index
        if source.startswith("b'", index):
            char_start += 1
        if source[char_start] == "'":
            end = char_start + 1
            if end < length and source[end] == "\\":
                end += 2
            else:
                end += 1
            if end < length and source[end] == "'":
                end += 1
                if blank_literals:
                    _blank_non_newlines(characters, index, end)
                index = end
                continue

        raw_start = index
        if source.startswith(("br", "cr"), index):
            raw_start += 1
        if source.startswith("r", raw_start):
            quote = raw_start + 1
            while quote < length and source[quote] == "#":
                quote += 1
            if quote < length and source[quote] == '"':
                hashes = source[raw_start + 1 : quote]
                delimiter = '"' + hashes
                end = source.find(delimiter, quote + 1)
                end = length if end < 0 else end + len(delimiter)
                if blank_literals:
                    _blank_non_newlines(characters, index, end)
                index = end
                continue

        quote = index
        if source[index] in "bc" and index + 1 < length and source[index + 1] == '"':
            quote += 1
        if source[quote] == '"':
            end = quote + 1
            while end < length:
                if source[end] == "\\":
                    end += 2
                    continue
                end += 1
                if source[end - 1] == '"':
                    break
            if blank_literals:
                _blank_non_newlines(characters, index, min(end, length))
            index = end
            continue
        index += 1
    return "".join(characters)


def strip_rust_non_code(source: str) -> str:
    """Blank comments and string literals while preserving line positions."""

    return _strip_rust(source, blank_literals=True)


def strip_rust_comments(source: str) -> str:
    """Blank comments while preserving literals and line positions."""

    return _strip_rust(source, blank_literals=False)


def rust_code_pattern_is_present(pattern: re.Pattern[str], source: str) -> bool:
    """Match code while retaining literals needed to interpret attributes."""

    comments_removed = strip_rust_comments(source)
    code_mask = strip_rust_non_code(source)
    return any(
        not code_mask[match.start()].isspace()
        for match in pattern.finditer(comments_removed)
    )


def feature_reaches(
    features: dict[str, object], start: str, target: str, visited: set[str] | None = None
) -> bool:
    """Follow Cargo's local feature aliases without chasing dependency features."""

    if start == target:
        return True
    if visited is None:
        visited = set()
    if start in visited:
        return False
    visited.add(start)
    activations = features.get(start)
    if not isinstance(activations, list):
        return False
    return any(
        isinstance(activation, str)
        and "/" not in activation
        and not activation.startswith("dep:")
        and feature_reaches(features, activation, target, visited)
        for activation in activations
    )


def matching_delimiter(
    source: str, opening_index: int, opening: str, closing: str
) -> int | None:
    depth = 0
    for index in range(opening_index, len(source)):
        character = source[index]
        if character == opening:
            depth += 1
        elif character == closing:
            depth -= 1
            if depth == 0:
                return index
    return None


def macro_qualified_repetition_offset(body: str) -> int | None:
    """Locate a repetition that can synthesize a qualified Rust path."""

    for marker in re.finditer(r"\$\s*\(", body):
        opening = body.find("(", marker.start(), marker.end())
        closing = matching_delimiter(body, opening, "(", ")")
        if closing is None:
            return marker.start()
        suffix = body[closing + 1 :]
        repetition = re.match(
            r"\s*(?:(?P<separator>[^\s*+?]+)\s*)?(?P<operator>[*+?])",
            suffix,
        )
        if repetition is None:
            continue
        repeated = body[opening + 1 : closing]
        repeated_separator = repeated.find("::")
        if repeated_separator >= 0:
            return opening + 1 + repeated_separator
        separator = repetition.group("separator")
        if separator is not None and "::" in separator:
            return closing + 1 + repetition.start("separator")
        tail = suffix[repetition.end() :]
        qualified_tail = re.match(r"\s*::", tail)
        if qualified_tail is not None:
            return closing + 1 + repetition.end() + qualified_tail.start()
    return None


def split_cfg_arguments(arguments: str) -> list[str]:
    parts = []
    start = 0
    depth = 0
    for index, character in enumerate(arguments):
        if character == "(":
            depth += 1
        elif character == ")":
            depth = max(0, depth - 1)
        elif character == "," and depth == 0:
            parts.append(arguments[start:index].strip())
            start = index + 1
    parts.append(arguments[start:].strip())
    return [part for part in parts if part]


def cfg_predicate_implies_test(predicate: str) -> bool:
    predicate = predicate.strip()
    if predicate == "test":
        return True
    call = re.fullmatch(r"(?P<operator>all|any|not)\s*\((?P<body>.*)\)", predicate, re.DOTALL)
    if call is None:
        return False
    arguments = split_cfg_arguments(call.group("body"))
    implications = [cfg_predicate_implies_test(argument) for argument in arguments]
    if call.group("operator") == "all":
        return any(implications)
    if call.group("operator") == "any":
        return bool(implications) and all(implications)
    # Conservatively reject `not`, including double negation, rather than
    # attempting to prove a more complex predicate test-only.
    return False


def cfg_test_module_ranges(source: str) -> list[tuple[int, int]]:
    """Return ranges for modules whose cfg predicate necessarily requires test."""

    ranges = []
    for cfg_match in CFG_ATTRIBUTE_START.finditer(source):
        opening_parenthesis = source.find("(", cfg_match.start(), cfg_match.end())
        closing_parenthesis = matching_delimiter(
            source, opening_parenthesis, "(", ")"
        )
        if closing_parenthesis is None:
            continue
        predicate = source[opening_parenthesis + 1 : closing_parenthesis]
        if not cfg_predicate_implies_test(predicate):
            continue
        closing_bracket = source.find("]", closing_parenthesis + 1)
        if closing_bracket < 0:
            continue
        module_match = RUST_MODULE_AFTER_CFG.match(source, closing_bracket + 1)
        if module_match is None:
            continue
        opening_brace = source.find("{", module_match.start(), module_match.end())
        if opening_brace < 0:
            continue
        closing_brace = matching_delimiter(source, opening_brace, "{", "}")
        if closing_brace is not None:
            ranges.append((cfg_match.start(), closing_brace + 1))
    return ranges


def debt_match_is_within_approved_scope(
    family: str,
    relative: str,
    match: re.Match[str],
    test_module_ranges: list[tuple[int, int]],
) -> bool:
    if family != "binary-authoring" or relative != "crates/nuxie/src/lib.rs":
        return True
    return any(
        start <= match.start() < end for start, end in test_module_ranges
    )


def portable_abi_facade_feature_errors(
    package: str, package_name: str, manifest: dict[str, object]
) -> list[str]:
    if package_name != PORTABLE_ABI_FACADE_EDGE[0]:
        return []
    features = manifest.get("features", {})
    if not isinstance(features, dict):
        return [f"{package}/Cargo.toml: [features] must be a table"]
    errors = []
    product_data_activations = {
        feature_name
        for feature_name, activations in features.items()
        if isinstance(activations, list)
        and "dep:nuxie-project-data-scripting" in activations
    }
    dependencies = manifest.get("dependencies", {})
    declares_product_data = isinstance(dependencies, dict) and any(
        normalized_package_name(name) == "nuxie-project-data-scripting"
        for name in dependencies
    )
    if (declares_product_data or product_data_activations) and product_data_activations != {
        "android-authored-wgsl"
    }:
        errors.append(
            f"{package}/Cargo.toml: optional nuxie-project-data-scripting must be "
            "activated only by feature 'android-authored-wgsl'"
        )
    for feature_name, activations in features.items():
        if not isinstance(activations, list):
            errors.append(
                f"{package}/Cargo.toml: feature {feature_name!r} must be an array"
            )
            continue
        for activation in activations:
            if not isinstance(activation, str):
                continue
            match = re.fullmatch(r"nuxie\??/([A-Za-z0-9_-]+)", activation)
            if (
                match
                and match.group(1)
                not in PORTABLE_ABI_FACADE_ALLOWED_FORWARDED_FEATURES
                and (
                    feature_name,
                    match.group(1),
                )
                not in PORTABLE_ABI_FACADE_ALLOWED_FEATURE_FORWARDINGS
            ):
                errors.append(
                    f"{package}/Cargo.toml: feature {feature_name!r} forwards "
                    f"forbidden portable ABI facade feature {match.group(1)!r}"
                )
    return errors


def manifest_declares_android_product_data(manifest: dict[str, object]) -> bool:
    dependencies = manifest.get("dependencies", {})
    return isinstance(dependencies, dict) and any(
        normalized_package_name(name) == "nuxie-project-data-scripting"
        for name in dependencies
    )


def android_product_import_boundary_errors(relative: str, source: str) -> list[str]:
    expected = ANDROID_PRODUCT_IMPORT_EXPECTED_SNIPPETS.get(relative)
    if expected is None:
        return []
    exclusive = ANDROID_PRODUCT_IMPORT_EXCLUSIVE_TOKENS[relative]
    if source.count(expected) != 1 or source.count(exclusive) != 1:
        return [
            f"{relative}: Android product import must retain its exact "
            "android-vulkan + scripting + authored-WGSL adapter boundary"
        ]
    return []


def portable_abi_facade_source_errors(relative: str, source: str) -> list[str]:
    errors = []
    scoped_paths = PORTABLE_ABI_FACADE_FILE_PATHS.get(relative, set())
    scoped_import_ranges = []
    test_module_ranges = cfg_test_module_ranges(source)
    allowed_root_symbols = PORTABLE_ABI_FACADE_ALLOWED_SYMBOLS | (
        PORTABLE_ABI_FACADE_FILE_SYMBOLS.get(relative, set())
    )
    file_module_symbols = PORTABLE_ABI_FACADE_FILE_MODULE_SYMBOLS.get(relative, {})
    file_associated_items = PORTABLE_ABI_FACADE_FILE_ASSOCIATED_ITEMS.get(
        relative, set()
    )

    def inside_test_module(match: re.Match[str]) -> bool:
        return any(start <= match.start() < end for start, end in test_module_ranges)

    def allowed_module_symbols(module: str) -> set[str] | None:
        symbols = PORTABLE_ABI_FACADE_ALLOWED_MODULE_SYMBOLS.get(module, set()) | (
            file_module_symbols.get(module, set())
        )
        return symbols or None

    # The caller passes comment/string-stripped Rust. Rejecting the token itself
    # also closes attributes synthesized by macro expansion, not just literal
    # `#[macro_export]` and `cfg_attr(..., macro_export)` spellings.
    for match in MACRO_EXPORT_TOKEN.finditer(source):
        line = source.count("\n", 0, match.start()) + 1
        errors.append(
            f"{relative}:{line}: exported portable ABI macros are not approved; "
            "keep macro invocations inside the scanned facade source"
        )

    delimiters = {"{": "}", "(": ")", "[": "]"}
    for match in MACRO_RULES_DEFINITION.finditer(source):
        opening = match.group("opening")
        opening_index = match.end("opening") - 1
        closing_index = matching_delimiter(
            source, opening_index, opening, delimiters[opening]
        )
        if closing_index is None:
            line = source.count("\n", 0, match.start()) + 1
            errors.append(f"{relative}:{line}: cannot parse macro_rules! definition")
            continue
        body = source[opening_index + 1 : closing_index]
        qualified_repetition = macro_qualified_repetition_offset(body)
        if qualified_repetition is not None:
            line = source.count(
                "\n", 0, opening_index + 1 + qualified_repetition
            ) + 1
            errors.append(
                f"{relative}:{line}: macro-generated qualified paths are not approved "
                f"in portable ABI macro {match.group('name')!r}"
            )
        token_tree = MACRO_TOKEN_TREE_FRAGMENT.search(body)
        if token_tree is not None:
            line = source.count("\n", 0, opening_index + 1 + token_tree.start()) + 1
            errors.append(
                f"{relative}:{line}: token-tree fragment is not approved in portable ABI "
                f"macro {match.group('name')!r}"
            )

    for match in NUXIE_EXTERN_CRATE.finditer(source):
        line = source.count("\n", 0, match.start()) + 1
        errors.append(
            f"{relative}:{line}: portable ABI facade extern-crate imports are not approved"
        )
    for match in RUST_USE_STATEMENT.finditer(source):
        body = match.group("body").strip()
        if re.search(r"\bnuxie\b", body) is None:
            continue
        if re.match(r"nuxie\s*::\s*(?:runtime|video)\s*::", body):
            paths = facade_import_paths(body)
            line = source.count("\n", 0, match.start()) + 1
            if paths is None or any(path.removeprefix("nuxie::") not in scoped_paths for path in paths):
                errors.append(f"{relative}:{line}: portable ABI facade use tree contains an unapproved baseline path")
            scoped_import_ranges.append((match.start(), match.end()))
            continue
        imported_symbols: list[str] | None = None
        direct = re.fullmatch(r"nuxie\s*::\s*([A-Za-z_][A-Za-z0-9_]*)", body)
        grouped = re.fullmatch(r"nuxie\s*::\s*\{([^{}]*)\}", body, re.DOTALL)
        nested_grouped = re.fullmatch(
            r"nuxie\s*::\s*([A-Za-z_][A-Za-z0-9_]*)\s*::\s*\{([^{}]*)\}",
            body,
            re.DOTALL,
        )
        nested_direct = re.fullmatch(
            r"nuxie\s*::\s*([A-Za-z_][A-Za-z0-9_]*)\s*::\s*"
            r"([A-Za-z_][A-Za-z0-9_]*)",
            body,
        )
        allowed_symbols = allowed_root_symbols
        if direct is not None:
            imported_symbols = [direct.group(1)]
        elif grouped is not None:
            items = [item.strip() for item in grouped.group(1).split(",")]
            if all(re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", item) for item in items if item):
                imported_symbols = [item for item in items if item]
        elif nested_grouped is not None:
            module = nested_grouped.group(1)
            items = [item.strip() for item in nested_grouped.group(2).split(",")]
            module_symbols = allowed_module_symbols(module)
            if module_symbols is not None and all(
                re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", item)
                for item in items
                if item
            ):
                imported_symbols = [item for item in items if item]
                allowed_symbols = module_symbols
        elif nested_direct is not None:
            module = nested_direct.group(1)
            module_symbols = allowed_module_symbols(module)
            if module_symbols is not None:
                imported_symbols = [nested_direct.group(2)]
                allowed_symbols = module_symbols
        line = source.count("\n", 0, match.start()) + 1
        if imported_symbols is None:
            errors.append(
                f"{relative}:{line}: portable ABI facade use tree is not an approved flat import"
            )
            continue
        for symbol in imported_symbols:
            if symbol not in allowed_symbols:
                errors.append(
                    f"{relative}:{line}: portable ABI facade symbol {symbol!r} is not approved"
                )
    for match in PORTABLE_ABI_FACADE_TYPE_ALIAS.finditer(source):
        line = source.count("\n", 0, match.start()) + 1
        errors.append(
            f"{relative}:{line}: type aliases of portable ABI facade symbols are not approved"
        )
    for match in DYNAMIC_NUXIE_PATH.finditer(source):
        line = source.count("\n", 0, match.start()) + 1
        module = match.group("module")
        scope = f" under {module!r}" if module is not None else ""
        errors.append(
            f"{relative}:{line}: dynamic portable ABI facade path{scope} is not approved"
        )
    for match in METAVARIABLE_QUALIFIED_PATH.finditer(source):
        line = source.count("\n", 0, match.start()) + 1
        errors.append(
            f"{relative}:{line}: macro metavariable-qualified path "
            f"${match.group('metavar')}:: is not approved in the portable ABI facade"
        )
    for match in DIRECT_NUXIE_PATH.finditer(source):
        if any(start <= match.start() < end for start, end in scoped_import_ranges):
            continue
        symbol = match.group("symbol")
        if symbol in {"runtime", "video"}:
            qualified = re.match(r"nuxie\s*::\s*([A-Za-z_][A-Za-z0-9_]*(?:\s*::\s*[A-Za-z_][A-Za-z0-9_]*)*)", source[match.start():])
            path = re.sub(r"\s", "", qualified.group(1)) if qualified else ""
            if any(path == allowed or path.startswith(allowed + "::") for allowed in scoped_paths):
                continue
        nested_symbol = match.group("nested_symbol")
        module_symbols = allowed_module_symbols(symbol)
        if module_symbols is not None:
            if nested_symbol is None:
                continue
            approved = nested_symbol in module_symbols
            reported_symbol = f"{symbol}::{nested_symbol}"
        else:
            approved = symbol in allowed_root_symbols
            reported_symbol = symbol
        if not approved:
            line = source.count("\n", 0, match.start()) + 1
            errors.append(
                f"{relative}:{line}: portable ABI facade symbol {reported_symbol!r} "
                "is not approved"
            )
    for match in re.finditer(r"\bimpl\b(?P<header>[^{};]*)\{", source, re.DOTALL):
        header = match.group("header")
        symbol_pattern = "|".join(sorted(allowed_root_symbols))
        target = re.search(
            rf"\bfor\s+(?:\(\s*)*(?:::)?(?:nuxie\s*::\s*)?"
            rf"(?:{symbol_pattern})\b",
            header,
        )
        inherent = None
        if re.search(r"\bfor\b", header) is None:
            inherent = re.match(
                rf"\s*(?:<[^>]*>\s*)?(?:::)?(?:nuxie\s*::\s*)?"
                rf"(?:{symbol_pattern})\b",
                header,
            )
        if target is not None or inherent is not None:
            line = source.count("\n", 0, match.start()) + 1
            errors.append(
                f"{relative}:{line}: impls targeting portable ABI facade symbols are not approved"
            )
    for match in FILE_ASSOCIATED_ITEM.finditer(source):
        item = match.group("item")
        if (
            item in PORTABLE_ABI_FACADE_TEST_ONLY_FILE_ASSOCIATED_ITEMS
            and inside_test_module(match)
        ):
            continue
        if (
            item not in PORTABLE_ABI_FACADE_ALLOWED_FILE_ASSOCIATED_ITEMS
            and item not in file_associated_items
        ):
            line = source.count("\n", 0, match.start()) + 1
            errors.append(
                f"{relative}:{line}: File associated item {item!r} is not in the "
                "approved baseline facade surface"
            )
    for match in PORTABLE_ABI_FACADE_PRODUCT_METHOD.finditer(source):
        if match.group(0) in ANDROID_PRODUCT_IMPORT_ALLOWED_SYMBOLS.get(relative, set()):
            continue
        if match.group(0) in PORTABLE_ABI_FACADE_FILE_SCENE_NAMES.get(relative, set()):
            continue
        if (
            match.group(0) in PORTABLE_ABI_FACADE_TEST_ONLY_FILE_ASSOCIATED_ITEMS
            and inside_test_module(match)
        ):
            continue
        line = source.count("\n", 0, match.start()) + 1
        errors.append(
            f"{relative}:{line}: portable ABI facade product method/type {match.group(0)!r} "
            "is not approved"
        )
    return errors


def portable_abi_vocabulary_errors(
    repo_root: pathlib.Path, package_root: pathlib.Path
) -> list[str]:
    """Reject product/platform terms anywhere in the portable ABI contract.

    Unlike the general Rust source scan, this intentionally includes comments,
    headers, smoke sources, module maps, and manifests. Naming the portable ABI
    as an Apple or product surface is itself an ownership regression even when
    the token does not compile into a dependency edge.
    """

    errors = []
    for path in sorted(package_root.rglob("*")):
        if not path.is_file() or path.suffix not in PORTABLE_ABI_CONTRACT_SUFFIXES:
            continue
        package_relative_parts = path.relative_to(package_root).parts
        if package_relative_parts and package_relative_parts[0] == "target":
            continue
        relative = path.relative_to(repo_root).as_posix()
        try:
            source = path.read_text()
        except OSError as error:
            errors.append(f"{relative}: cannot read portable ABI contract: {error}")
            continue
        for match in PORTABLE_ABI_FORBIDDEN_VOCABULARY.finditer(source):
            # Video upload implementation/tests share the portable source file,
            # but compile the platform branch only under the existing feature.
            # Do not allow arbitrary Apple identifiers in these files.
            if relative in {"crates/nux-capi/src/video.rs", "crates/nux-capi/tests/video.rs"} and match.group(0) == "apple":
                before = source[max(0, match.start() - 11):match.start()]
                after = source[match.end():match.end() + 7]
                if before == 'feature = "' and after == '-metal"':
                    continue
            if match.group(0) in ANDROID_PRODUCT_IMPORT_ALLOWED_VOCABULARY.get(
                relative, set()
            ):
                continue
            if (
                relative in APPLE_PLATFORM_EXTENSION_VOCABULARY_FILES
                and APPLE_PLATFORM_EXTENSION_VOCABULARY.fullmatch(match.group(0))
                and PORTABLE_ABI_PRODUCT_VOCABULARY.search(match.group(0)) is None
            ):
                continue
            line = source.count("\n", 0, match.start()) + 1
            errors.append(
                f"{relative}:{line}: portable ABI contains product/Apple vocabulary "
                f"{match.group(0)!r}"
            )
    return errors


def missing_debt_exception_errors(
    repo_root: pathlib.Path,
    observed_debt: dict[str, set[str]],
    debt_files: dict[str, set[str]],
) -> list[str]:
    if not (repo_root / ".git").exists():
        return []
    return [
        f"{relative}: missing {family} boundary debt exception file; remove the allowlist entry"
        for family, exceptions in debt_files.items()
        for relative in sorted(exceptions)
        if not (repo_root / relative).is_file()
        and relative not in observed_debt.get(family, set())
    ]


def package_rust_sources(
    package_root: pathlib.Path,
    manifest: dict[str, object],
    separate_package_roots: set[pathlib.Path] | None = None,
) -> Iterator[pathlib.Path]:
    package_root = package_root.resolve()
    separate_package_roots = separate_package_roots or {package_root}
    sources: set[pathlib.Path] = set()
    source_tree_roots = {
        (package_root / conventional).resolve()
        for conventional in ("src", "examples", "tests", "benches")
    }
    package = manifest.get("package")
    build = package.get("build") if isinstance(package, dict) else None
    if isinstance(build, str):
        build_path = (package_root / build).resolve()
        sources.add(build_path)
        source_tree_roots.add(build_path.parent)
    elif build is not False:
        build_script = package_root / "build.rs"
        if build_script.is_file():
            sources.add(build_script.resolve())

    target_tables: list[object] = [manifest.get("lib")]
    for table_name in ("bin", "example", "test", "bench"):
        table = manifest.get(table_name)
        target_tables.extend(table if isinstance(table, list) else [table])
    for target in target_tables:
        target_path = target.get("path") if isinstance(target, dict) else None
        if isinstance(target_path, str):
            resolved_target = (package_root / target_path).resolve()
            sources.add(resolved_target)
            source_tree_roots.add(resolved_target.parent)

    # A custom target can place its module tree anywhere below the package
    # root. Scan every Rust file there, not only Cargo's conventional folders.
    for path in package_root.rglob("*.rs"):
        relative_parts = path.relative_to(package_root).parts
        if relative_parts and relative_parts[0] in {"target", ".git"}:
            continue
        # A non-virtual workspace root may contain member or explicitly
        # excluded package roots. Outside this package's actual source trees,
        # their sources are separately owned rather than claimed by the root.
        separate_owner = next(
            (
                owner
                for owner in separate_package_roots
                if package_root in owner.parents and owner in path.parents
            ),
            None,
        )
        if separate_owner is not None and not any(
            tree == separate_owner
            or tree in separate_owner.parents
            or separate_owner in tree.parents
            for tree in source_tree_roots
        ):
            continue
        sources.add(path.resolve())
    yield from sorted(sources)


@functools.cache
def manifest_declares_package(manifest_path: pathlib.Path) -> bool:
    if not manifest_path.is_file():
        return False
    try:
        manifest = tomllib.loads(manifest_path.read_text())
    except (OSError, tomllib.TOMLDecodeError):
        return False
    return isinstance(manifest.get("package"), dict)


def rust_string_literal_value(match: re.Match[str]) -> str | None:
    raw = match.group("raw")
    if raw is not None:
        return raw
    try:
        value = ast.literal_eval(match.group("literal"))
    except (SyntaxError, ValueError):
        return None
    return value if isinstance(value, str) else None


def rust_attribute_ranges(code_mask: str) -> Iterator[tuple[int, int]]:
    for match in re.finditer(r"#\s*\[", code_mask):
        open_bracket = code_mask.find("[", match.start(), match.end())
        depth = 1
        cursor = open_bracket + 1
        while cursor < len(code_mask) and depth:
            if code_mask[cursor] == "[":
                depth += 1
            elif code_mask[cursor] == "]":
                depth -= 1
            cursor += 1
        if depth == 0:
            yield match.start(), cursor


def source_edge_boundary_error(
    relative: str,
    source_path: pathlib.Path,
    package_root: pathlib.Path,
    source: str,
    match: re.Match[str],
    edge_kind: str,
) -> str | None:
    source_edge = rust_string_literal_value(match)
    line = source.count("\n", 0, match.start()) + 1
    if source_edge is None:
        return (
            f"{relative}:{line}: protected source {edge_kind} path "
            "could not be verified"
        )
    resolved = (source_path.parent / source_edge).resolve()
    try:
        resolved.relative_to(package_root)
    except ValueError:
        crosses_boundary = True
    else:
        crosses_boundary = any(
            manifest_declares_package(parent / "Cargo.toml")
            for parent in resolved.parents
            if parent != package_root and package_root in parent.parents
        )
    if crosses_boundary:
        return (
            f"{relative}:{line}: protected source {edge_kind} crosses "
            f"a package boundary to {resolved}"
        )
    return None


def cross_package_source_edge_errors(
    relative: str,
    source_path: pathlib.Path,
    package_root: pathlib.Path,
    repo_root: pathlib.Path,
    source: str,
) -> list[str]:
    errors = []
    package_root = package_root.resolve()
    code_mask = strip_rust_non_code(source)
    attribute_ranges = list(rust_attribute_ranges(code_mask))
    verified_path_starts = set()
    for match in RUST_PATH_SOURCE_EDGE.finditer(source):
        if code_mask[match.start()].isspace():
            continue
        if not any(start <= match.start() < end for start, end in attribute_ranges):
            continue
        verified_path_starts.add(match.start())
        preceding_code = code_mask[: match.start()]
        if preceding_code.count("{") != preceding_code.count("}"):
            if relative in ALLOWED_INLINE_PATH_ATTRIBUTE_FILES:
                source_edge = rust_string_literal_value(match)
                if (
                    source_edge is not None
                    and not pathlib.PurePosixPath(source_edge).is_absolute()
                    and ".." not in pathlib.PurePosixPath(source_edge).parts
                ):
                    continue
            line = source.count("\n", 0, match.start()) + 1
            errors.append(
                f"{relative}:{line}: protected source path attribute inside an "
                "inline/block context could not be verified"
            )
            continue
        error = source_edge_boundary_error(
            relative, source_path, package_root, source, match, "path attribute"
        )
        if error is not None:
            errors.append(error)
    for start, end in attribute_ranges:
        for assignment in RUST_PATH_ASSIGNMENT.finditer(code_mask, start, end):
            if assignment.start() not in verified_path_starts:
                line = source.count("\n", 0, assignment.start()) + 1
                errors.append(
                    f"{relative}:{line}: protected source path attribute form "
                    "could not be verified"
                )

    verified_include_starts = set()
    for match in RUST_INCLUDE_SOURCE_EDGE.finditer(source):
        if code_mask[match.start()].isspace():
            continue
        verified_include_starts.add(match.start())
        error = source_edge_boundary_error(
            relative, source_path, package_root, source, match, "include!"
        )
        if error is not None:
            errors.append(error)
    allowed_dynamic = ALLOWED_DYNAMIC_INCLUDES.get(relative)
    for invocation in RUST_INCLUDE_INVOCATION.finditer(code_mask):
        if invocation.start() in verified_include_starts:
            continue
        if allowed_dynamic is not None and allowed_dynamic.match(
            source, invocation.start()
        ):
            continue
        line = source.count("\n", 0, invocation.start()) + 1
        errors.append(
            f"{relative}:{line}: protected source include! form could not be verified"
        )

    verified_data_include_starts = set()
    data_include_edges = [
        (match, (source_path.parent / rust_string_literal_value(match)).resolve())
        for match in RUST_DATA_INCLUDE_SOURCE_EDGE.finditer(source)
        if not code_mask[match.start()].isspace()
        and rust_string_literal_value(match) is not None
    ]
    data_include_edges.extend(
        (
            match,
            pathlib.Path(f"{package_root}{rust_string_literal_value(match)}").resolve(),
        )
        for match in RUST_DATA_INCLUDE_MANIFEST_EDGE.finditer(source)
        if not code_mask[match.start()].isspace()
        and rust_string_literal_value(match) is not None
    )
    for match, resolved in data_include_edges:
        verified_data_include_starts.add(match.start())
        if code_mask[match.start()].isspace():
            continue
        line = source.count("\n", 0, match.start()) + 1
        edge_kind = f"{match.group('macro')}!"
        try:
            resolved.relative_to(repo_root)
        except ValueError:
            errors.append(
                f"{relative}:{line}: protected source {edge_kind} escapes "
                f"the repository to {resolved}"
            )
            continue
        owning_package = next(
            (
                parent
                for parent in (resolved, *resolved.parents)
                if parent == repo_root or repo_root in parent.parents
                if manifest_declares_package(parent / "Cargo.toml")
            ),
            None,
        )
        if owning_package is not None and owning_package != package_root:
            errors.append(
                f"{relative}:{line}: protected source {edge_kind} crosses "
                f"a package boundary to {resolved}"
            )
    for match in RUST_DATA_INCLUDE_OUT_DIR_EDGE.finditer(source):
        if code_mask[match.start()].isspace():
            continue
        suffix = rust_string_literal_value(match)
        if (
            match.group("macro") == "include_bytes"
            and suffix is not None
            and suffix.startswith("/")
            and "\\" not in suffix
            and ".." not in pathlib.PurePosixPath(suffix).parts
        ):
            verified_data_include_starts.add(match.start())
    for invocation in RUST_DATA_INCLUDE_INVOCATION.finditer(code_mask):
        if invocation.start() in verified_data_include_starts:
            continue
        allowed_dynamic_data = ALLOWED_DYNAMIC_DATA_INCLUDES.get(relative)
        if allowed_dynamic_data is not None and allowed_dynamic_data.match(
            source, invocation.start()
        ):
            continue
        line = source.count("\n", 0, invocation.start()) + 1
        errors.append(
            f"{relative}:{line}: protected source data include form could not be verified"
        )
    return errors


def inherited_dependency_specification(
    dependency_name: str,
    specification: dict[str, object],
    workspace_dependencies: dict[str, object],
) -> tuple[object | None, str | None]:
    inherited = workspace_dependencies.get(dependency_name)
    if inherited is None:
        return None, (
            f"inherited dependency {dependency_name!r} is absent from "
            "[workspace.dependencies]"
        )
    if not isinstance(inherited, dict):
        inherited = {"version": inherited}
    effective = dict(inherited)
    # Cargo permits member declarations to add features and optionality, but
    # `default-features = false` cannot turn off defaults unless the workspace
    # declaration also disables them. Model the resolved edge, not the text of
    # the inheriting table.
    if "optional" in specification:
        effective["optional"] = specification["optional"]
    workspace_defaults = inherited.get("default-features", True) is not False
    local_enables_defaults = specification.get("default-features") is True
    effective["default-features"] = workspace_defaults or local_enables_defaults
    inherited_features = inherited.get("features", [])
    local_features = specification.get("features", [])
    if not isinstance(inherited_features, list) or not isinstance(local_features, list):
        effective["features"] = local_features
    else:
        effective["features"] = list(
            dict.fromkeys([*inherited_features, *local_features])
        )
    return effective, None


def product_layer_source_errors(
    repo_root: pathlib.Path, package_root: pathlib.Path
) -> list[str]:
    errors: list[str] = []
    for path in sorted(package_root.rglob("*.rs")):
        try:
            source = strip_rust_non_code(path.read_text())
        except OSError as error:
            errors.append(f"{path.relative_to(repo_root)}: cannot read source: {error}")
            continue
        for match in PRODUCT_LAYER_FORBIDDEN_SOURCE.finditer(source):
            line = source.count("\n", 0, match.start()) + 1
            errors.append(
                f"{path.relative_to(repo_root)}:{line}: product source crosses into "
                f"platform/renderer ownership via {match.group(0)!r}"
            )
    return errors


def check_repository(
    repo_root: pathlib.Path,
) -> tuple[list[str], dict[str, set[str]], int, int]:
    packages, workspace_dependencies, excluded_paths, errors = workspace_packages(
        repo_root
    )
    separate_package_roots = {
        (repo_root / package).resolve() for package, _, _ in packages
    }
    for excluded in excluded_paths:
        resolved_excluded = (repo_root / excluded).resolve()
        if manifest_declares_package(resolved_excluded / "Cargo.toml"):
            separate_package_roots.add(resolved_excluded)
    observed_debt = {family: set() for family in INTERNAL_DEBT_FILES}
    reported_debt_spread: set[tuple[str, str]] = set()
    dependency_table_count = 0
    protected_count = 0
    package_paths = {package for package, _, _ in packages}

    for package, package_name, _ in packages:
        if package_name in EXTERNAL_OWNER_PACKAGES:
            errors.append(
                f"{package}/Cargo.toml: package {package_name!r} belongs to its "
                "external product/platform owner, not nuxie-runtime"
            )

    for package, package_name, manifest in packages:
        package_root = repo_root / package
        if package_name in PRODUCT_LAYER_PACKAGES:
            errors.extend(product_layer_source_errors(repo_root, package_root))
        errors.extend(
            test_support_shipping_errors(package, manifest, workspace_dependencies)
        )
        if package_name in UNPROTECTED_WORKSPACE_PACKAGES:
            continue
        protected_count += 1
        if package_name in TEST_SUPPORT_FEATURE_PACKAGES:
            features = manifest.get("features", {})
            if isinstance(features, dict) and feature_reaches(
                features, "default", "test-support"
            ):
                errors.append(
                    f"{package}/Cargo.toml: test-support must remain outside "
                    "the default shipping feature set"
                )
        errors.extend(
            portable_abi_facade_feature_errors(package, package_name, manifest)
        )
        if package_name == PORTABLE_ABI_FACADE_EDGE[0]:
            errors.extend(portable_abi_vocabulary_errors(repo_root, package_root))
            if manifest_declares_android_product_data(manifest):
                for relative in ANDROID_PRODUCT_IMPORT_EXPECTED_SNIPPETS:
                    try:
                        boundary_source = (repo_root / relative).read_text()
                    except OSError as error:
                        errors.append(f"{relative}: cannot read Android product boundary: {error}")
                        continue
                    errors.extend(
                        android_product_import_boundary_errors(relative, boundary_source)
                    )

        for table_path, dependencies in dependency_tables(manifest):
            dependency_table_count += 1
            for dependency_name, specification in dependencies.items():
                effective_specification = specification
                if isinstance(specification, dict) and specification.get("workspace") is True:
                    effective_specification, inheritance_error = (
                        inherited_dependency_specification(
                            dependency_name, specification, workspace_dependencies
                        )
                    )
                    if inheritance_error is not None:
                        errors.append(
                            f"{package}/Cargo.toml: {inheritance_error}"
                        )
                        continue
                resolved_name = dependency_package(
                    dependency_name, effective_specification
                )
                inherited = (
                    isinstance(specification, dict)
                    and specification.get("workspace") is True
                )
                dependency_path = (
                    effective_specification.get("path")
                    if isinstance(effective_specification, dict)
                    else None
                )
                resolved_path = None
                if isinstance(dependency_path, str):
                    dependency_base = repo_root if inherited else package_root
                    try:
                        resolved_path = (
                            (dependency_base / dependency_path)
                            .resolve()
                            .relative_to(repo_root)
                            .as_posix()
                        )
                    except ValueError:
                        pass
                if (
                    resolved_path is not None
                    and (repo_root / resolved_path / "Cargo.toml").is_file()
                    and resolved_path not in package_paths
                    and resolved_path not in AUDITED_UNSCANNED_THIRD_PARTY_PATHS
                ):
                    errors.append(
                        f"{package}/Cargo.toml: in-repo path dependency "
                        f"{dependency_name!r} resolves to {resolved_path!r}, which is "
                        "outside the protected workspace scan"
                    )
                if is_forbidden_dependency(dependency_name) or is_forbidden_dependency(
                    resolved_name
                ):
                    table = ".".join(table_path)
                    test_support_error = portable_abi_test_support_dependency_error(
                        package_name,
                        table_path,
                        dependency_name,
                        resolved_name,
                        effective_specification,
                        resolved_path,
                    )
                    if test_support_error is None:
                        continue
                    if test_support_error != "not-approved":
                        errors.append(
                            f"{package}/Cargo.toml: {test_support_error}: "
                            f"{dependency_name!r} through [{table}]"
                        )
                        continue
                    edge_error = portable_abi_facade_edge_error(
                        package_name,
                        table_path,
                        dependency_name,
                        resolved_name,
                        effective_specification,
                        resolved_path,
                    )
                    if edge_error is None:
                        continue
                    if edge_error != "not-approved":
                        errors.append(
                            f"{package}/Cargo.toml: {edge_error}: "
                            f"{dependency_name!r} through [{table}]"
                        )
                        continue
                    android_edge_error = android_product_data_edge_error(
                        package_name,
                        table_path,
                        dependency_name,
                        resolved_name,
                        effective_specification,
                        resolved_path,
                    )
                    if android_edge_error is None:
                        continue
                    if android_edge_error != "not-approved":
                        errors.append(
                            f"{package}/Cargo.toml: {android_edge_error}: "
                            f"{dependency_name!r} through [{table}]"
                        )
                        continue
                    self_edge_error = nuxie_self_test_dependency_error(
                        package_name,
                        package,
                        table_path,
                        dependency_name,
                        resolved_name,
                        effective_specification,
                        resolved_path,
                    )
                    if self_edge_error is None:
                        continue
                    if self_edge_error != "not-approved":
                        errors.append(
                            f"{package}/Cargo.toml: {self_edge_error}: "
                            f"{dependency_name!r} through [{table}]"
                        )
                        continue
                    errors.append(
                        f"{package}/Cargo.toml: protected package imports product "
                        f"dependency {dependency_name!r} (package {resolved_name!r}) "
                        f"through [{table}]"
                    )

        for source_path in package_rust_sources(
            package_root, manifest, separate_package_roots
        ):
            try:
                relative = source_path.relative_to(repo_root).as_posix()
            except ValueError:
                errors.append(
                    f"{package}/Cargo.toml: Rust target source escapes repository: "
                    f"{source_path}"
                )
                continue
            try:
                raw_source = source_path.read_text()
            except OSError as error:
                errors.append(f"{relative}: cannot read source: {error}")
                continue
            errors.extend(
                cross_package_source_edge_errors(
                    relative, source_path, package_root, repo_root, raw_source
                )
            )
            source = strip_rust_non_code(raw_source)
            if package_name == PORTABLE_ABI_FACADE_EDGE[0]:
                errors.extend(portable_abi_facade_source_errors(relative, source))
            test_module_ranges = cfg_test_module_ranges(source)
            lines = source.splitlines()
            for line_number, line in enumerate(lines, 1):
                if (
                    EXPLICIT_PRODUCT_PATH.search(line) or LOCAL_PRODUCT_MODULE.search(line)
                ) and line.strip() not in ANDROID_PRODUCT_IMPORT_ALLOWED_PRODUCT_LINES.get(
                    relative, set()
                ):
                    errors.append(
                        f"{relative}:{line_number}: protected source imports a "
                        f"product/authoring module: {line.strip()}"
                    )
            for family, marker in INTERNAL_DEBT_MARKERS.items():
                matches = list(marker.finditer(source))
                if not matches:
                    continue
                if family == "project-data" and all(
                    match.group(0)
                    in ANDROID_PRODUCT_IMPORT_ALLOWED_DEBT_MARKERS.get(relative, set())
                    for match in matches
                ):
                    continue
                if relative in APPROVED_NEUTRAL_MECHANICS_FILES.get(family, set()):
                    continue
                observed_debt[family].add(relative)
                spread = (family, relative)
                out_of_scope = next(
                    (
                        match
                        for match in matches
                        if not debt_match_is_within_approved_scope(
                            family, relative, match, test_module_ranges
                        )
                    ),
                    None,
                )
                if out_of_scope is not None and spread not in reported_debt_spread:
                    reported_debt_spread.add(spread)
                    line_number = source.count("\n", 0, out_of_scope.start()) + 1
                    errors.append(
                        f"{relative}:{line_number}: {family} test-only boundary debt "
                        "escaped its test-only cfg module"
                    )
                    continue
                if (
                    relative not in INTERNAL_DEBT_FILES[family]
                    and spread not in reported_debt_spread
                ):
                    reported_debt_spread.add(spread)
                    line_number = source.count("\n", 0, matches[0].start()) + 1
                    errors.append(
                        f"{relative}:{line_number}: {family} boundary debt spread "
                        "outside its grandfathered files"
                    )

    errors.extend(
        missing_debt_exception_errors(repo_root, observed_debt, INTERNAL_DEBT_FILES)
    )
    if BINARY_AUTHORING_COMPATIBILITY_FILE in observed_debt["binary-authoring"]:
        binary_lib = repo_root / "crates/nuxie-binary/src/lib.rs"
        try:
            binary_source = binary_lib.read_text()
        except OSError as error:
            errors.append(f"crates/nuxie-binary/src/lib.rs: cannot read source: {error}")
        else:
            if not rust_code_pattern_is_present(
                BINARY_AUTHORING_COMPATIBILITY_MODULE, binary_source
            ):
                errors.append(
                    "crates/nuxie-binary/src/lib.rs: legacy authoring compatibility "
                    "must remain gated by the non-default test-support feature"
                )
    for family, exceptions in INTERNAL_DEBT_FILES.items():
        for relative in sorted(exceptions):
            if (repo_root / relative).is_file() and relative not in observed_debt[family]:
                errors.append(
                    f"{relative}: stale {family} boundary debt exception; remove the "
                    "allowlist entry with the debt or restore the marker classification"
                )

    return (
        errors,
        observed_debt,
        protected_count,
        dependency_table_count,
    )


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--repo-root",
        type=pathlib.Path,
        default=pathlib.Path(__file__).resolve().parents[2],
    )
    args = parser.parse_args()
    repo_root = args.repo_root.resolve()

    (
        errors,
        observed_debt,
        protected_count,
        dependency_table_count,
    ) = check_repository(repo_root)
    if errors:
        for error in errors:
            print(f"pure-runtime boundary check failed: {error}", file=sys.stderr)
        return 1

    debt_summary = ", ".join(
        f"{family}={len(paths)} grandfathered file(s)"
        for family, paths in sorted(observed_debt.items())
    )
    print(
        "pure-runtime boundary check passed; "
        f"protected workspace packages={protected_count}; "
        f"declared dependency tables={dependency_table_count}; "
        f"internal migration debt: {debt_summary}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
