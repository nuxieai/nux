//! Nux source into a plan. It reads `.pr` text into a tree ([`read`],
//! [`syntax`]), checks a program made of such files ([`check`]): it
//! resolves `use` and the libraries the compiler ships ([`library`]),
//! resolves names, checks types and the language's rules, views among
//! them, and gives a [`checked::Checked`] program or refusals
//! ([`refusals`]), which it writes out as text or JSON
//! ([`refusals::Refused::text`], [`refusals::Refused::json`]). Then it writes the checked program's plan ([`emit`], or
//! [`compile`] for both; [`compile_with_names`] also names each object of
//! each view, for tests; [`compile_with_scene`] also writes the engine's
//! records of each view, and where each scene write lands in them
//! ([`Scene`]). The root's `test` blocks are checked with the
//! rest, and [`compile_with_tests`] writes them beside the plan, each
//! step with nothing left to resolve ([`CompiledTest`]). A program that
//! compiles may have warnings ([`warnings`]), which fail nothing;
//! [`emit_with_warnings`] gives them beside everything else it writes.
//! [`emit_for_host`] gives all of it and the records from one run, for a
//! host that stores or runs the program. [`symbols_named`] lists the
//! drawings a program's `symbol`s name, so a host hands in only those.
//!
//! See `plans/nux-source-to-plan-plan.md` for the slice this crate builds
//! and `specs/experience-language-redesign.md` for the language. Every
//! keyword and mark the compiler matches on is in one table, `words`, and
//! every refusal's id is in another, [`refusals`].
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

pub mod capabilities;
mod check;
pub mod checked;
pub mod diff;
mod drawing;
mod emit;
mod expr;
mod hashed;
pub mod foreign;
pub mod library;
pub mod limits;
mod lines;
pub mod lowering;
mod luau;
pub mod map;
pub mod media;
pub mod partial;
mod read;
pub mod read_deps;
pub mod refs;
pub mod refusals;
mod render;
pub mod svg;
pub use svg as svg_convert;
pub mod syntax;
mod symbols;
pub mod take_clock;
mod tokens;
pub mod walk;
pub mod warnings;
pub mod wgsl;
mod wgsl_alpha;
pub mod words;

pub use check::{
    BUILT_IN as BUILT_IN_SOURCE, CheckOptions, Work, check, check_in, check_in_with_media,
    check_in_with_packages, check_with_options, check_with_work, check_with_work_in,
    check_with_work_in_media, check_with_work_in_packages, check_with_work_options, checks_run,
};
pub use check::media::format_media_summary;
pub use luau::{LuauScriptInspection, inspect as inspect_luau};
pub use drawing::Drawing;
pub use media::{
    MEDIA_RUNTIME_INPUT_ID, MEDIA_STANDIN_PREFIX, MediaKind, MediaReference, MediaSetting, MediaStep, MediaSummaryRow, MediaValue, MediaWhen, ResolvedMedia,
    ResolvedPoster, UnusedMediaResource, audio_recipe, model3d_recipe, picture_recipe, picture_revision, video_recipe,
};
pub use checked::RedundantSome;
pub use read_deps::{
    ServerReadCall, ServerReadContainerKind, ServerReadGroup, format_server_read_advisories_text,
    server_read_groups_json, write_server_read_group_json,
};
pub use warnings::{SvgMetrics, UnusedComponent};

/// One file of the Experience's folder that is not a source file, as
/// whoever runs the compiler hands it in beside the source files: its
/// path from the folder, with `/` between its parts (`assets/hero.jpg`),
/// what kind of file it is, and how many bytes it holds. The compiler
/// never reads a file's bytes: what a view needs of a picture or video
/// to lay it out, its size in pixels, is in its row, so layout never
/// waits for the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset<'a> {
    pub path: &'a str,
    pub kind: AssetKind,
    pub bytes: u64,
}

/// What kind of file an [`Asset`] is, by its name and, for a picture or
/// video, by its header bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    /// A PNG, JPEG or WebP file whose header gives its size in pixels.
    Picture { width: u32, height: u32 },
    /// A TTF or OTF file.
    Font,
    /// An MP4, MOV or WebM file whose header gives its size in pixels.
    Video { width: u32, height: u32 },
    /// A WGSL shader file (`.wgsl`).
    Shader,
    /// A binary glTF 3D model file (`.glb`).
    Model3d,
    /// An audio file (`.wav`, `.mp3`, `.ogg`, `.m4a`, `.aac`, `.flac`).
    Audio,
    /// Any other file: one named as none of those, or named as a picture or
    /// video with a header that gives no size.
    Other,
}
/// Whether a name is near a word written, as the checker judges a name it
/// suggests for a word nothing declares: same letters in another case,
/// same words joined another way, or one edit away. The word's length is
/// the caller's to weigh: the checker asks only of a word of three
/// characters or more.
pub use check::near as near_name;
pub use check::{reserved_for_answered_sends, reserved_for_any, reserved_for_types};
pub use emit::test::{
    Act, Answered, CalledValue, Compare, CompiledTest, Conversion, Element, ElementOn, HostRead, HostRow, IfSide, NextTime, ReadIs, ReadPart, ReplyParts, RootRow, RowKeyLiteral, SentValue, ShapeName, StateRead, Stated, TestKind, TestSettings, TestStep, TextPart, Typed, Within, WithinKey, Words,
};
pub use emit::recording::{
    CompiledRecording, RecordingArtboard, RecordingAttribute, RecordingBoxAttribute, RecordingBoxValue, RecordingCurve, RecordingHeldProgress, RecordingKey, RecordingNumberKey, RecordingParent,
    RecordingRange, RecordingTag, RecordingTagNode, RecordingTagPlace, RecordingTrack, RecordingValue, lower_take,
};
pub use primer_plan::recording::NuxRecording;
pub use primer_plan::take::TakeProgram;
pub use emit::scene::Scene;
#[doc(hidden)]
pub use emit::engine_keys;
#[doc(hidden)]
pub use emit::scene_addresses;
pub use emit::{
    ForHost, Header, PreviewBuilt, checked_uses_haptics, compile, compile_with_names, compile_with_scene, compile_with_scene_in, compile_with_server,
    compile_with_tests, compile_with_tests_in, compile_with_tests_in_packages, compile_with_tests_options, emit, emit_editor_map_and_lowering, emit_for_host, emit_preview, emit_tests_with_work, emit_with_names, emit_with_scene, emit_with_server, emit_with_tests, emit_with_warnings, emit_with_work,
};
pub use capabilities::{
    CapabilityPattern, CapabilitySegment, CoreCapability, DeclaredNeeds, MAX_CAPABILITY_ID_BYTES,
    MAX_CAPABILITY_SEGMENT_BYTES, is_valid_capability_id, is_valid_capability_segment,
    parse_needs_clause,
};
pub use library::{
    CatalogSpec, ExternalModule, ExternalPackages, HostFeatures, PACKAGE_ASSET_PREFIX,
    PORTABLE_NUX_APP_ITEMS, ShippedAdmission, is_reserved_package_name, is_valid_host_contract,
    is_valid_package_name, library, package_asset_path, with_libraries,
};
pub use read::read;
pub use symbols::symbols_named;
pub use take_clock::{StepTiming, SwipeDirection};
pub use walk::{WalkItem, WalkKind, walk_file, walk_file_in};
pub use render::{json_string, printed};

/// `text` as the author writes quoted text, which reads back as exactly
/// `text`: how a tool prints a text value in the author's own form. `None`
/// for text that holds the character numbered 0, which no text holds.
pub fn quoted_text(text: &str) -> Option<String> {
    words::quoted(text)
}

/// Whether `text` reads as one name, whole: letters, digits and `_`,
/// starting with a letter or `_`, its parts joined by single `-`s
/// (`background-color`). How a tool checks a name it writes in the
/// author's place.
pub fn is_name(text: &str) -> bool {
    primer_map::is_name(text)
}

/// Whether `text` reads as an attribute's name, whole: a name
/// ([`is_name`]), or `-` run into a name (`-primer-drag-timeline`), as the
/// reader reads `name=value` and `-name=value` on an element's line. How a
/// tool checks an attribute's name it writes in the author's place.
pub fn is_attribute_name(text: &str) -> bool {
    primer_map::is_attribute_name(text)
}

/// Each line of code of `source` as the reader joins it, in file order:
/// from its first character past its indentation to just past its last
/// that is not a space, over the lines beneath it that a bracket left
/// open carries it on over. Comments and blank lines are no lines of
/// code. How a tool finds where a line it writes on ends.
pub fn lines_of_code(source: &str) -> Vec<syntax::Span> {
    lines::lines(source, &mut Vec::new()).codes
}

/// The bytes of `source` that `at` covers, its columns counted in
/// characters as every [`syntax::Pos`] is; `None` when it is not in the
/// text. The `\r` of a `\r\n` is the line's break, not a character of the
/// line.
pub fn byte_range(source: &str, at: syntax::Span) -> Option<(usize, usize)> {
    read::offsets(source, &refusals::Edit { at, text: String::new() })
}
#[doc(hidden)]
pub use read::unaccounted;
