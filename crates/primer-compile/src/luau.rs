//! Pure-Rust Luau script reader for `canvas` and `scene3d` (`nux/graphics`).
//!
//! - For `canvas`, reads a Luau drawing script's module-level factory return
//!   type (`Node<Inputs>`), its declared `Inputs`, and every
//!   `context:shader("...")` call with exact source spans in the `.luau` file.
//! - For `scene3d`, reads a Luau 3D scene factory (`Scene3D<Inputs>` or
//!   `Scene3D<Inputs, Events>` via parameter or return annotation), its
//!   declared `Inputs` and outbound `Events`, static `:model` / `:material` /
//!   `:image` / `:audio` asset calls, `:emit(...)` calls, and lexical
//!   `mat:set("uniform", ...)` calls on `:material("...")` locals.
//!
//! Comments, quoted strings (including standard Luau escapes), long strings,
//! and backtick interpolated strings are lexed properly so none can spoof a
//! contract, an input, or a call. All passes are strictly metered and stop
//! immediately on `meter.out()`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::check::meter::Meter;
use crate::checked::{CanvasInputKind, Scene3dEventKind, Scene3dInputKind};
use crate::syntax::{Pos, Span};
use crate::words;

/// One declared `Input<T>` field read from a Luau `Node<Inputs>` script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeclaredInput {
    pub(crate) name: String,
    pub(crate) kind: CanvasInputKind,
    pub(crate) span: Span,
}

/// One `context:shader("...")` call with a plain literal path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShaderCall {
    pub(crate) path: String,
    pub(crate) span: Span,
}

/// A problem found inside a `.luau` script file, with its span in that file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScriptProblem {
    /// The script does not return a drawing node (`return function(...): Node<Inputs>`).
    NotNode { span: Span, detail: String },
    /// `Node<Alias>` names a type alias that is missing or is not a table type.
    BadInputsAlias { span: Span, detail: String },
    /// A declared `Input<...>` uses a type not supported here.
    UnsupportedInput { span: Span, name: String, found: String },
    /// A declared event in `Events` uses a type not supported here.
    UnsupportedEvent { span: Span, name: String, found: String },
    /// Two inputs in `Inputs` share the same name.
    DuplicateInput { span: Span, name: String, first: Span },
    /// A script input shares a name with one of `canvas`'s own attributes.
    ReservedInput { span: Span, name: String },
    /// A `:shader(...)` call computes its shader path instead of writing plain quotes.
    ComputedShader { span: Span },
    /// An `Audio.start(...)` call computes its processor path instead of writing plain quotes.
    ComputedAudioProcessor { span: Span },
    /// A `context:emit(...)` call does not pass a plain literal event name.
    ComputedEmit { span: Span },
}

/// Everything read from one `.luau` script file, shared by `Rc` across every
/// `canvas` that references the script.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScriptAnalysis {
    pub(crate) inputs: Vec<DeclaredInput>,
    input_index: HashMap<String, usize>,
    pub(crate) events: Vec<Scene3dDeclaredEvent>,
    event_index: HashMap<String, usize>,
    pub(crate) shaders: Vec<ShaderCall>,
    pub(crate) audio_processors: Vec<AssetCall>,
    pub(crate) emits: Vec<EmitCall>,
    pub(crate) has_haptics: bool,
    pub(crate) unique_shaders: Arc<[String]>,
    pub(crate) unique_audio_processors: Arc<[String]>,
    pub(crate) problems: Vec<ScriptProblem>,
    pub(crate) inputs_known: bool,
}

impl ScriptAnalysis {
    /// Looks up a declared input by name in O(1).
    pub(crate) fn input_by_name(&self, name: &str) -> Option<&DeclaredInput> {
        let &idx = self.input_index.get(name)?;
        self.inputs.get(idx)
    }

    /// Looks up a declared outbound event by name in O(1).
    pub(crate) fn event_by_name(&self, name: &str) -> Option<&Scene3dDeclaredEvent> {
        let &idx = self.event_index.get(name)?;
        self.events.get(idx)
    }
}

/// One declared `Input<T>` field read from a Luau `Scene3D<Inputs, Events>` script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scene3dDeclaredInput {
    pub(crate) name: String,
    pub(crate) kind: Scene3dInputKind,
    pub(crate) span: Span,
}

/// One declared `Event` / `Event<T>` field read from a Luau `Scene3D<Inputs, Events>` script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scene3dDeclaredEvent {
    pub(crate) name: String,
    pub(crate) kind: Scene3dEventKind,
    pub(crate) span: Span,
}

/// One static `:model("...")`, `:material("...")`, `:image("...")`, or `:audio("...")` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssetCall {
    pub(crate) path: String,
    pub(crate) span: Span,
}

/// One static `:emit("event_name", ...)` call with a plain literal event name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmitCall {
    pub(crate) event: String,
    pub(crate) span: Span,
}

/// One statically tracked `mat:set("uniform_name", ...)` call on a local bound
/// from `:material("...")`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialSetCall {
    pub(crate) material_path: String,
    pub(crate) uniform_name: String,
    pub(crate) span: Span,
}

/// A problem found inside a `<scene3d>` `.luau` script file, with its span in that file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Scene3dProblem {
    /// The script factory does not declare `Scene3D<Inputs>` / `Scene3D<Inputs, Events>`.
    NotScene3d { span: Span, detail: String },
    /// A `Scene3D<...>` type argument names a missing or non-table type alias.
    BadTypeAlias { span: Span, detail: String },
    /// A declared `Input<...>` uses a type not supported on `scene3d`.
    UnsupportedInput { span: Span, name: String, found: String },
    /// A declared event in `Events` uses a type not supported on `scene3d`.
    UnsupportedEvent { span: Span, name: String, found: String },
    /// Two fields in `Inputs` and/or `Events` share the same name.
    DuplicateName { span: Span, name: String, first: Span },
    /// An input or event shares a name with one of `scene3d`'s own attributes.
    ReservedName { span: Span, name: String },
    /// A `:model` / `:material` / `:image` / `:audio` call does not pass a plain literal path.
    ComputedAsset { span: Span, kind: &'static str },
    /// An `Audio.start(...)` call does not pass a plain literal processor path.
    ComputedAudioProcessor { span: Span },
    /// An `:emit(...)` call does not pass a plain literal event name.
    ComputedEmit { span: Span },
}

/// Everything read from one `<scene3d>` `.luau` script file, shared by `Rc`
/// across every `scene3d` element that references the script.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Scene3dAnalysis {
    pub(crate) inputs: Vec<Scene3dDeclaredInput>,
    input_index: HashMap<String, usize>,
    pub(crate) events: Vec<Scene3dDeclaredEvent>,
    event_index: HashMap<String, usize>,
    pub(crate) models: Vec<AssetCall>,
    pub(crate) materials: Vec<AssetCall>,
    pub(crate) images: Vec<AssetCall>,
    pub(crate) audio: Vec<AssetCall>,
    pub(crate) audio_processors: Vec<AssetCall>,
    pub(crate) emits: Vec<EmitCall>,
    pub(crate) has_haptics: bool,
    pub(crate) material_sets: Vec<MaterialSetCall>,
    pub(crate) unique_models: Arc<[String]>,
    pub(crate) unique_materials: Arc<[String]>,
    pub(crate) unique_images: Arc<[String]>,
    pub(crate) unique_audio: Arc<[String]>,
    pub(crate) audio_input_refs: Vec<String>,
    pub(crate) unique_audio_input_refs: Arc<[String]>,
    pub(crate) unique_audio_processors: Arc<[String]>,
    pub(crate) problems: Vec<Scene3dProblem>,
    pub(crate) contract_known: bool,
}

impl Scene3dAnalysis {
    /// Looks up a declared input by name in O(1).
    pub(crate) fn input_by_name(&self, name: &str) -> Option<&Scene3dDeclaredInput> {
        let &idx = self.input_index.get(name)?;
        self.inputs.get(idx)
    }

    /// Looks up a declared event by name in O(1).
    pub(crate) fn event_by_name(&self, name: &str) -> Option<&Scene3dDeclaredEvent> {
        let &idx = self.event_index.get(name)?;
        self.events.get(idx)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokKind {
    Ident(String),
    String(String),
    Interpolated,
    Number,
    Punct(char),
    Op,
    Varargs,
    Arrow,
    Other,
}

#[derive(Debug, Clone)]
struct Tok {
    kind: TokKind,
    start: usize,
    end: usize,
}

/// One line's byte start and optional per-character byte offsets when the line
/// holds non-ASCII bytes or `\r`. Pure-ASCII lines without `\r` resolve
/// columns in O(1) arithmetic; lines with non-ASCII or `\r` resolve in
/// O(log line_len) via binary search.
struct LineEntry {
    start: usize,
    non_ascii_chars: Vec<usize>,
}

/// Precomputed line index giving O(log L) (+ O(1) ASCII / O(log line_len)
/// Unicode) position lookups with no repeated linear scans.
struct LineIndex {
    lines: Vec<LineEntry>,
}

impl LineIndex {
    fn of(source: &str, meter: &Meter) -> Self {
        let bytes = source.as_bytes();
        let mut lines = Vec::new();
        let mut line_start = 0usize;
        let mut i = 0usize;
        let mut needs_chars = false;
        while i < bytes.len() {
            meter.charge(1);
            if meter.out() {
                return Self { lines };
            }
            let b = match bytes.get(i).copied() {
                Some(b) => b,
                None => break,
            };
            if b == b'\n' {
                let non_ascii_chars = if needs_chars {
                    collect_line_chars(source, line_start, i, meter)
                } else {
                    Vec::new()
                };
                if meter.out() {
                    return Self { lines };
                }
                lines.push(LineEntry { start: line_start, non_ascii_chars });
                line_start = i.saturating_add(1);
                needs_chars = false;
            } else if b >= 0x80 || b == b'\r' {
                needs_chars = true;
            }
            i = i.saturating_add(1);
        }
        let non_ascii_chars = if needs_chars {
            collect_line_chars(source, line_start, bytes.len(), meter)
        } else {
            Vec::new()
        };
        if !meter.out() {
            lines.push(LineEntry { start: line_start, non_ascii_chars });
        }
        Self { lines }
    }

    fn pos(&self, source: &str, byte_offset: usize) -> Pos {
        let clamped = byte_offset.min(source.len());
        let line_idx = self.lines.partition_point(|line| line.start <= clamped).saturating_sub(1);
        let Some(entry) = self.lines.get(line_idx) else {
            return Pos::new(1, 1);
        };
        let column = if entry.non_ascii_chars.is_empty() {
            clamped.saturating_sub(entry.start).saturating_add(1)
        } else {
            entry.non_ascii_chars.partition_point(|&off| off < clamped).saturating_add(1)
        };
        Pos::new(
            u32::try_from(line_idx.saturating_add(1)).unwrap_or(u32::MAX),
            u32::try_from(column).unwrap_or(u32::MAX),
        )
    }

    fn span(&self, source: &str, start: usize, end: usize) -> Span {
        Span::new(self.pos(source, start), self.pos(source, end))
    }
}

fn collect_line_chars(source: &str, line_start: usize, line_end: usize, meter: &Meter) -> Vec<usize> {
    let slice = source.get(line_start..line_end).unwrap_or("");
    let mut offsets = Vec::new();
    for (rel, ch) in slice.char_indices() {
        meter.charge(1);
        if meter.out() {
            return offsets;
        }
        if ch != '\r' {
            offsets.push(line_start.saturating_add(rel));
        }
    }
    offsets
}

/// Reads a Luau script's module-level `Node<Inputs>` declaration, declared
/// inputs, and `:shader(...)` calls. Returns an empty analysis immediately if
/// `meter.out()` trips so callers never act on partial results.
pub(crate) fn read(source: &str, meter: &Meter) -> ScriptAnalysis {
    meter.charge(1);
    if meter.out() {
        return ScriptAnalysis::default();
    }
    let lines = LineIndex::of(source, meter);
    if meter.out() {
        return ScriptAnalysis::default();
    }
    let tokens = lex(source, meter);
    if meter.out() {
        return ScriptAnalysis::default();
    }
    let mut out = ScriptAnalysis::default();
    let factory_info = parse_node_and_inputs(source, &lines, &tokens, meter, &mut out);
    if meter.out() {
        return ScriptAnalysis::default();
    }
    scan_shaders(source, &lines, &tokens, meter, &mut out);
    if meter.out() {
        return ScriptAnalysis::default();
    }
    let (audio_calls, computed_audio) = scan_audio_processor_starts(source, &lines, &tokens, meter);
    if meter.out() {
        return ScriptAnalysis::default();
    }
    out.audio_processors = audio_calls;
    for span in computed_audio {
        out.problems.push(ScriptProblem::ComputedAudioProcessor { span });
    }
    scan_canvas_emits(source, &lines, &tokens, factory_info, meter, &mut out);
    if meter.out() {
        return ScriptAnalysis::default();
    }
    out.inputs_known = !out.problems.iter().any(|problem| {
        meter.charge(1);
        matches!(problem, ScriptProblem::NotNode { .. } | ScriptProblem::BadInputsAlias { .. })
    });
    if meter.out() {
        return ScriptAnalysis::default();
    }
    let mut seen_shaders = HashSet::new();
    let mut unique_shaders = Vec::new();
    for call in &out.shaders {
        meter.charge(1);
        if meter.out() {
            return ScriptAnalysis::default();
        }
        if seen_shaders.insert(call.path.clone()) {
            unique_shaders.push(call.path.clone());
        }
    }
    out.unique_shaders = Arc::from(unique_shaders);
    out.unique_audio_processors = dedup_asset_calls(&out.audio_processors, meter);
    if meter.out() {
        return ScriptAnalysis::default();
    }
    out
}

/// Reads a `<scene3d>` Luau script's module-level `Scene3D<Inputs, Events>`
/// factory contract, static asset calls, `:emit(...)` calls, and lexical
/// `mat:set("uniform", ...)` calls. Returns an empty analysis immediately if
/// `meter.out()` trips so callers never act on partial results.
pub(crate) fn read_scene3d(source: &str, meter: &Meter) -> Scene3dAnalysis {
    meter.charge(1);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    let lines = LineIndex::of(source, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    let tokens = lex(source, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    let mut out = Scene3dAnalysis::default();
    let factory_scene_param = parse_scene3d_and_contract(source, &lines, &tokens, meter, &mut out);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    scan_scene3d_calls(source, &lines, &tokens, factory_scene_param, meter, &mut out);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    let (audio_calls, computed_audio) = scan_audio_processor_starts(source, &lines, &tokens, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    out.audio_processors = audio_calls;
    for span in computed_audio {
        out.problems.push(Scene3dProblem::ComputedAudioProcessor { span });
    }
    out.contract_known = !out.problems.iter().any(|problem| {
        meter.charge(1);
        matches!(problem, Scene3dProblem::NotScene3d { .. } | Scene3dProblem::BadTypeAlias { .. })
    });
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    out.unique_models = dedup_asset_calls(&out.models, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    out.unique_materials = dedup_asset_calls(&out.materials, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    out.unique_images = dedup_asset_calls(&out.images, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    out.unique_audio = dedup_asset_calls(&out.audio, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    out.unique_audio_input_refs = dedup_strings(&out.audio_input_refs, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    out.unique_audio_processors = dedup_asset_calls(&out.audio_processors, meter);
    if meter.out() {
        return Scene3dAnalysis::default();
    }
    out
}

/// Scans an audio processor `.luau` file for static `require("...")` module
/// dependencies, returning `(static_requires, computed_require_spans)`.
pub(crate) fn read_audio_processor_requires(
    source: &str,
    meter: &Meter,
) -> (Vec<AssetCall>, Vec<Span>) {
    meter.charge(1);
    if meter.out() {
        return (Vec::new(), Vec::new());
    }
    let lines = LineIndex::of(source, meter);
    if meter.out() {
        return (Vec::new(), Vec::new());
    }
    let tokens = lex(source, meter);
    if meter.out() {
        return (Vec::new(), Vec::new());
    }
    let mut requires = Vec::new();
    let mut computed = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        meter.charge(1);
        if meter.out() {
            return (Vec::new(), Vec::new());
        }
        if is_ident(tokens.get(i), "require")
            && !is_member_name(&tokens, i)
            && !is_ident(i.checked_sub(1).and_then(|p| tokens.get(p)), "function")
        {
            let call_idx = i.saturating_add(1);
            match tokens.get(call_idx) {
                Some(tok) if is_punct(Some(tok), '(') => {
                    if let Some(close) = matching_close(&tokens, call_idx, '(', ')', meter) {
                        let args = tokens.get(call_idx.saturating_add(1)..close).unwrap_or(&[]);
                        match args {
                            [Tok { kind: TokKind::String(path), start, end }] if !path.is_empty() => {
                                requires.push(AssetCall {
                                    path: path.clone(),
                                    span: lines.span(source, *start, *end),
                                });
                            }
                            _ => {
                                let span = match (args.first(), args.last()) {
                                    (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                                    _ => {
                                        let close_end = tokens.get(close).map_or(tok.end, |t| t.end);
                                        lines.span(source, tok.start, close_end)
                                    }
                                };
                                computed.push(span);
                            }
                        }
                        // Advance past `(` (not `close`) so nested `require(...)`
                        // expressions inside arguments are still scanned.
                        i = call_idx.saturating_add(1);
                        continue;
                    }
                    if meter.out() {
                        return (Vec::new(), Vec::new());
                    }
                }
                Some(Tok { kind: TokKind::String(path), start, end }) => {
                    if path.is_empty() {
                        computed.push(lines.span(source, *start, *end));
                    } else {
                        requires.push(AssetCall {
                            path: path.clone(),
                            span: lines.span(source, *start, *end),
                        });
                    }
                    i = call_idx.saturating_add(1);
                    continue;
                }
                Some(Tok { kind: TokKind::Interpolated, start, end }) => {
                    computed.push(lines.span(source, *start, *end));
                    i = call_idx.saturating_add(1);
                    continue;
                }
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    (requires, computed)
}

fn scan_audio_processor_starts(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    meter: &Meter,
) -> (Vec<AssetCall>, Vec<Span>) {
    let mut calls = Vec::new();
    let mut computed = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        meter.charge(1);
        if meter.out() {
            return (Vec::new(), Vec::new());
        }
        if is_ident(tokens.get(i), "Audio")
            && !is_member_name(tokens, i)
            && !is_ident(i.checked_sub(1).and_then(|p| tokens.get(p)), "function")
            && is_punct(tokens.get(i.saturating_add(1)), '.')
            && is_ident(tokens.get(i.saturating_add(2)), "start")
        {
            let call_idx = i.saturating_add(3);
            match tokens.get(call_idx) {
                Some(tok) if is_punct(Some(tok), '(') => {
                    if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                        let first = first_call_arg(tokens, call_idx.saturating_add(1), close, meter);
                        if meter.out() {
                            return (Vec::new(), Vec::new());
                        }
                        match first {
                            [Tok { kind: TokKind::String(path), start, end }] if !path.is_empty() => {
                                calls.push(AssetCall {
                                    path: path.clone(),
                                    span: lines.span(source, *start, *end),
                                });
                            }
                            _ => {
                                let span = match (first.first(), first.last()) {
                                    (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                                    _ => {
                                        let close_end = tokens.get(close).map_or(tok.end, |t| t.end);
                                        lines.span(source, tok.start, close_end)
                                    }
                                };
                                computed.push(span);
                            }
                        }
                        // Advance past `(` (not `close`) so nested `Audio.start(...)`
                        // calls inside the options argument are still scanned.
                        i = call_idx.saturating_add(1);
                        continue;
                    }
                    if meter.out() {
                        return (Vec::new(), Vec::new());
                    }
                }
                Some(Tok { kind: TokKind::String(path), start, end }) => {
                    if path.is_empty() {
                        computed.push(lines.span(source, *start, *end));
                    } else {
                        calls.push(AssetCall {
                            path: path.clone(),
                            span: lines.span(source, *start, *end),
                        });
                    }
                    i = call_idx.saturating_add(1);
                    continue;
                }
                Some(Tok { kind: TokKind::Interpolated, start, end }) => {
                    computed.push(lines.span(source, *start, *end));
                    i = call_idx.saturating_add(1);
                    continue;
                }
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    (calls, computed)
}

fn dedup_strings(items: &[String], meter: &Meter) -> Arc<[String]> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for item in items {
        meter.charge(1);
        if meter.out() {
            return Arc::from([]);
        }
        if seen.insert(item.as_str()) {
            unique.push(item.clone());
        }
    }
    Arc::from(unique)
}

fn dedup_asset_calls(calls: &[AssetCall], meter: &Meter) -> Arc<[String]> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for call in calls {
        meter.charge(1);
        if meter.out() {
            return Arc::from([]);
        }
        if seen.insert(call.path.clone()) {
            unique.push(call.path.clone());
        }
    }
    Arc::from(unique)
}

/// Checks if a long bracket `[===[` starts at byte offset `i` in `bytes`.
/// Returns `(level, body_start_byte_offset)` on match.
fn long_bracket_open(bytes: &[u8], i: usize, meter: &Meter) -> Option<(usize, usize)> {
    if bytes.get(i) != Some(&b'[') {
        return None;
    }
    let mut j = i.saturating_add(1);
    while bytes.get(j) == Some(&b'=') {
        meter.charge(1);
        if meter.out() {
            return None;
        }
        j = j.saturating_add(1);
    }
    if bytes.get(j) == Some(&b'[') {
        let level = j.saturating_sub(i.saturating_add(1));
        Some((level, j.saturating_add(1)))
    } else {
        None
    }
}

/// Finds the end of a long bracket string/comment whose body starts at
/// `body_start` with `level` equals signs. Returns `(body_end, after_close)`.
fn skip_long_bracket(bytes: &[u8], body_start: usize, level: usize, meter: &Meter) -> (usize, usize) {
    let mut i = body_start;
    while i < bytes.len() {
        meter.charge(1);
        if meter.out() {
            return (i, bytes.len());
        }
        if bytes.get(i) == Some(&b']') {
            let mut j = i.saturating_add(1);
            let mut eqs = 0usize;
            while eqs < level && bytes.get(j) == Some(&b'=') {
                meter.charge(1);
                if meter.out() {
                    return (i, bytes.len());
                }
                eqs = eqs.saturating_add(1);
                j = j.saturating_add(1);
            }
            if eqs == level && bytes.get(j) == Some(&b']') {
                return (i, j.saturating_add(1));
            }
        }
        i = i.saturating_add(1);
    }
    (bytes.len(), bytes.len())
}

fn is_luau_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Advances past one backslash escape inside a Luau quoted or backtick string.
/// `i` points at the `\` byte; returns the byte offset immediately after the
/// escape (including `\r\n` and `\z` followed by whitespace).
fn skip_escape(bytes: &[u8], i: usize, meter: &Meter) -> usize {
    let next_idx = i.saturating_add(1);
    let Some(&next) = bytes.get(next_idx) else {
        return bytes.len();
    };
    if next == b'\r' && bytes.get(next_idx.saturating_add(1)) == Some(&b'\n') {
        return next_idx.saturating_add(2);
    }
    if next == b'z' {
        let mut j = next_idx.saturating_add(1);
        while bytes.get(j).is_some_and(|&c| is_luau_space(c)) {
            meter.charge(1);
            if meter.out() {
                return bytes.len();
            }
            j = j.saturating_add(1);
        }
        return j;
    }
    next_idx.saturating_add(1)
}

/// Scans a single- or double-quoted Luau string starting at `start` (which
/// holds the opening quote byte). Returns `(body_start, body_end, after, closed)`.
fn skip_quoted_string(bytes: &[u8], start: usize, meter: &Meter) -> (usize, usize, usize, bool) {
    let quote = bytes.get(start).copied().unwrap_or(b'"');
    let body_start = start.saturating_add(1);
    let mut i = body_start;
    let mut closed = false;
    while i < bytes.len() {
        meter.charge(1);
        if meter.out() {
            return (body_start, i, bytes.len(), false);
        }
        let cur = match bytes.get(i).copied() {
            Some(c) => c,
            None => break,
        };
        if cur == b'\\' {
            i = skip_escape(bytes, i, meter);
            continue;
        }
        if cur == quote {
            closed = true;
            break;
        }
        if cur == b'\n' || cur == b'\r' {
            break;
        }
        i = i.saturating_add(1);
    }
    let body_end = i;
    let after = if closed { i.saturating_add(1) } else { i };
    (body_start, body_end, after, closed)
}

/// Skips a `--` line comment or `--[=[...]=]` long comment starting at `start`
/// (which holds the first `-`). Returns the byte offset after the comment.
fn skip_comment(bytes: &[u8], start: usize, meter: &Meter) -> usize {
    let after_dashes = start.saturating_add(2);
    if let Some((level, body_start)) = long_bracket_open(bytes, after_dashes, meter) {
        let (_, after) = skip_long_bracket(bytes, body_start, level, meter);
        after
    } else {
        let mut i = after_dashes;
        while i < bytes.len() && bytes.get(i) != Some(&b'\n') {
            meter.charge(1);
            if meter.out() {
                return bytes.len();
            }
            i = i.saturating_add(1);
        }
        i
    }
}

/// Skips a Luau backtick interpolated string `` `...{expr}...` `` starting at
/// `start` (which holds the opening `` ` ``). Properly handles nested quoted
/// strings, long bracket strings, comments, and nested backtick strings inside
/// `{...}` interpolations without recursion.
fn skip_backtick_string(bytes: &[u8], start: usize, meter: &Meter) -> usize {
    let mut i = start.saturating_add(1);
    let mut depths: Vec<usize> = vec![0];
    while i < bytes.len() {
        meter.charge(1);
        if meter.out() {
            return bytes.len();
        }
        let Some(&top) = depths.last() else {
            break;
        };
        let cur = match bytes.get(i).copied() {
            Some(c) => c,
            None => break,
        };
        if top == 0 {
            // Inside literal text of the current backtick string.
            if cur == b'\\' {
                i = skip_escape(bytes, i, meter);
                continue;
            }
            if cur == b'{' {
                if let Some(last) = depths.last_mut() {
                    *last = 1;
                }
                i = i.saturating_add(1);
                continue;
            }
            if cur == b'`' {
                depths.pop();
                i = i.saturating_add(1);
                if depths.is_empty() {
                    break;
                }
                continue;
            }
            if cur == b'\n' || cur == b'\r' {
                // Unescaped newline ends an unclosed backtick literal.
                depths.pop();
                if depths.is_empty() {
                    break;
                }
                i = i.saturating_add(1);
                continue;
            }
            i = i.saturating_add(1);
        } else {
            // Inside a `{...}` Luau expression: respect comments and nested strings.
            if cur == b'-' && bytes.get(i.saturating_add(1)) == Some(&b'-') {
                i = skip_comment(bytes, i, meter);
                continue;
            }
            if cur == b'"' || cur == b'\'' {
                let (_, _, after, _) = skip_quoted_string(bytes, i, meter);
                i = after;
                continue;
            }
            if let Some((level, body_start)) = long_bracket_open(bytes, i, meter) {
                let (_, after) = skip_long_bracket(bytes, body_start, level, meter);
                i = after;
                continue;
            }
            if cur == b'`' {
                depths.push(0);
                i = i.saturating_add(1);
                continue;
            }
            if cur == b'{' {
                if let Some(last) = depths.last_mut() {
                    *last = last.saturating_add(1);
                }
                i = i.saturating_add(1);
                continue;
            }
            if cur == b'}' {
                if let Some(last) = depths.last_mut() {
                    *last = last.saturating_sub(1);
                }
                i = i.saturating_add(1);
                continue;
            }
            i = i.saturating_add(1);
        }
    }
    i
}

fn hex_digit(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some(u32::from(b.saturating_sub(b'0'))),
        b'a'..=b'f' => Some(u32::from(b.saturating_sub(b'a')).saturating_add(10)),
        b'A'..=b'F' => Some(u32::from(b.saturating_sub(b'A')).saturating_add(10)),
        _ => None,
    }
}

/// Unescapes a Luau single/double-quoted string literal body using standard
/// Luau escapes (`\\`, `\"`, `\'`, `\a`, `\b`, `\f`, `\n`, `\r`, `\t`, `\v`,
/// `\<newline>`, `\z`, `\xNN`, `\ddd`, `\u{...}`). Returns `None` on an
/// invalid escape, non-UTF-8 byte sequence, or budget exhaustion.
fn unescape_quoted(raw: &str, meter: &Meter) -> Option<String> {
    if !raw.contains('\\') {
        return Some(raw.to_owned());
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        meter.charge(1);
        if meter.out() {
            return None;
        }
        let b = bytes.get(i).copied()?;
        if b != b'\\' {
            out.push(b);
            i = i.saturating_add(1);
            continue;
        }
        i = i.saturating_add(1);
        let next = bytes.get(i).copied()?;
        i = i.saturating_add(1);
        match next {
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            b'\'' => out.push(b'\''),
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(0x0b),
            b'\n' => out.push(b'\n'),
            b'\r' => {
                if bytes.get(i) == Some(&b'\n') {
                    i = i.saturating_add(1);
                }
                out.push(b'\n');
            }
            b'z' => {
                while bytes.get(i).is_some_and(|&c| is_luau_space(c)) {
                    meter.charge(1);
                    if meter.out() {
                        return None;
                    }
                    i = i.saturating_add(1);
                }
            }
            b'x' => {
                let hi = hex_digit(bytes.get(i).copied()?)?;
                let lo = hex_digit(bytes.get(i.saturating_add(1)).copied()?)?;
                i = i.saturating_add(2);
                let byte = u8::try_from(hi.saturating_mul(16).saturating_add(lo)).ok()?;
                out.push(byte);
            }
            b'u' => {
                if bytes.get(i) != Some(&b'{') {
                    return None;
                }
                i = i.saturating_add(1);
                let mut code: u32 = 0;
                let mut digits = 0usize;
                let mut closed = false;
                while let Some(&c) = bytes.get(i) {
                    meter.charge(1);
                    if meter.out() {
                        return None;
                    }
                    if c == b'}' {
                        i = i.saturating_add(1);
                        closed = true;
                        break;
                    }
                    let d = hex_digit(c)?;
                    code = code.checked_mul(16)?.checked_add(d)?;
                    if code > 0x10_FFFF {
                        return None;
                    }
                    digits = digits.saturating_add(1);
                    i = i.saturating_add(1);
                }
                if !closed || digits == 0 {
                    return None;
                }
                let ch = char::from_u32(code)?;
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
            b'0'..=b'9' => {
                let mut val = u32::from(next.saturating_sub(b'0'));
                for _ in 0..2 {
                    let Some(&c) = bytes.get(i) else { break };
                    if !c.is_ascii_digit() {
                        break;
                    }
                    val = val.saturating_mul(10).saturating_add(u32::from(c.saturating_sub(b'0')));
                    i = i.saturating_add(1);
                }
                let byte = u8::try_from(val).ok()?;
                out.push(byte);
            }
            _ => return None,
        }
    }
    String::from_utf8(out).ok()
}

fn lex(source: &str, meter: &Meter) -> Vec<Tok> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        meter.charge(1);
        if meter.out() {
            return tokens;
        }
        let b = match bytes.get(i).copied() {
            Some(b) => b,
            None => break,
        };
        if b.is_ascii_whitespace() {
            i = i.saturating_add(1);
            continue;
        }
        // Comments: `--` or `--[=[...]=]`
        if b == b'-' && bytes.get(i.saturating_add(1)) == Some(&b'-') {
            i = skip_comment(bytes, i, meter);
            continue;
        }
        // Arrow `->`
        if b == b'-' && bytes.get(i.saturating_add(1)) == Some(&b'>') {
            tokens.push(Tok { kind: TokKind::Arrow, start: i, end: i.saturating_add(2) });
            i = i.saturating_add(2);
            continue;
        }
        // Quoted string `"..."` or `'...'`
        if b == b'"' || b == b'\'' {
            let start = i;
            let (body_start, body_end, after, closed) = skip_quoted_string(bytes, start, meter);
            if meter.out() {
                return tokens;
            }
            i = after;
            let raw = source.get(body_start..body_end).unwrap_or("");
            let kind = if closed {
                match unescape_quoted(raw, meter) {
                    Some(text) => TokKind::String(text),
                    None => TokKind::Other,
                }
            } else {
                TokKind::Other
            };
            if meter.out() {
                return tokens;
            }
            tokens.push(Tok { kind, start, end: i });
            continue;
        }
        // Luau interpolated string `` `...` ``
        if b == b'`' {
            let start = i;
            i = skip_backtick_string(bytes, start, meter);
            if meter.out() {
                return tokens;
            }
            tokens.push(Tok { kind: TokKind::Interpolated, start, end: i });
            continue;
        }
        // Long bracket string `[=[...]=]`
        if let Some((level, body_start)) = long_bracket_open(bytes, i, meter) {
            if meter.out() {
                return tokens;
            }
            let start = i;
            let (body_end, after) = skip_long_bracket(bytes, body_start, level, meter);
            if meter.out() {
                return tokens;
            }
            let body = source.get(body_start..body_end).unwrap_or("");
            // Luau strips an immediate leading newline inside long brackets.
            let body = body.strip_prefix("\r\n").or_else(|| body.strip_prefix('\n')).unwrap_or(body);
            tokens.push(Tok { kind: TokKind::String(body.to_owned()), start, end: after });
            i = after;
            continue;
        }
        // Identifier `[A-Za-z_][A-Za-z0-9_]*`
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i = i.saturating_add(1);
            while bytes.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                meter.charge(1);
                if meter.out() {
                    return tokens;
                }
                i = i.saturating_add(1);
            }
            let text = source.get(start..i).unwrap_or("").to_owned();
            tokens.push(Tok { kind: TokKind::Ident(text), start, end: i });
            continue;
        }
        // Multi-char concat `..` (`Op`) or varargs `...` (`Varargs`)
        if b == b'.' && bytes.get(i.saturating_add(1)) == Some(&b'.') {
            let start = i;
            i = i.saturating_add(2);
            let kind = if bytes.get(i) == Some(&b'.') {
                i = i.saturating_add(1);
                TokKind::Varargs
            } else {
                TokKind::Op
            };
            tokens.push(Tok { kind, start, end: i });
            continue;
        }
        // Single-character punctuation we care about
        if matches!(
            b,
            b':' | b'<' | b'>' | b'(' | b')' | b'[' | b']' | b'{' | b'}' | b',' | b';' | b'=' | b'.'
        ) {
            tokens.push(Tok { kind: TokKind::Punct(char::from(b)), start: i, end: i.saturating_add(1) });
            i = i.saturating_add(1);
            continue;
        }
        // Expression operators that may precede a Luau `if` expression
        if matches!(b, b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'#' | b'~') {
            tokens.push(Tok { kind: TokKind::Op, start: i, end: i.saturating_add(1) });
            i = i.saturating_add(1);
            continue;
        }
        // Numbers or any other byte(s)
        let start = i;
        if b.is_ascii_digit() {
            while let Some(&c) = bytes.get(i) {
                if c == b'.' && bytes.get(i.saturating_add(1)) == Some(&b'.') {
                    break;
                }
                if !(c.is_ascii_alphanumeric() || c == b'_' || c == b'.') {
                    break;
                }
                meter.charge(1);
                if meter.out() {
                    return tokens;
                }
                i = i.saturating_add(1);
            }
            tokens.push(Tok { kind: TokKind::Number, start, end: i });
        } else {
            // Advance one UTF-8 character safely
            let step = source.get(i..).and_then(|s| s.chars().next()).map_or(1, char::len_utf8);
            i = i.saturating_add(step);
            tokens.push(Tok { kind: TokKind::Other, start, end: i });
        }
    }
    tokens
}

fn is_ident(tok: Option<&Tok>, wanted: &str) -> bool {
    matches!(tok.map(|t| &t.kind), Some(TokKind::Ident(name)) if name == wanted)
}

fn is_punct(tok: Option<&Tok>, wanted: char) -> bool {
    matches!(tok.map(|t| &t.kind), Some(TokKind::Punct(c)) if *c == wanted)
}

fn is_member_name(tokens: &[Tok], idx: usize) -> bool {
    idx > 0
        && tokens
            .get(idx.saturating_sub(1))
            .is_some_and(|prev| matches!(prev.kind, TokKind::Punct('.' | ':')))
}

/// Finds the index of the matching closing delimiter (`)`, `}`, `>`) starting
/// at `open_idx` (which holds `(`, `{`, or `<`).
fn matching_close(tokens: &[Tok], open_idx: usize, open: char, close: char, meter: &Meter) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_idx;
    while let Some(tok) = tokens.get(i) {
        meter.charge(1);
        if meter.out() {
            return None;
        }
        match tok.kind {
            TokKind::Punct(c) if c == open => depth = depth.saturating_add(1),
            TokKind::Punct(c) if c == close => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Function,
    Do,
    IfStmt,
    Repeat,
}

/// Whether an `if` token at `idx` starts a Luau `if ... then ... else ...`
/// expression (which has no closing `end`) rather than an `if` statement.
///
/// `prev_was_type_close_gt` is true when `tokens[idx - 1]` is the `>` closing
/// a generic type argument/parameter list (`Box<number>`, `Map<K, V>`, etc.)
/// rather than a binary `>` comparison operator.
fn is_if_expression(
    tokens: &[Tok],
    idx: usize,
    pending_if_expr_elses: usize,
    prev_was_type_close_gt: bool,
) -> bool {
    let Some(prev) = idx.checked_sub(1).and_then(|p| tokens.get(p)) else {
        return false;
    };
    match &prev.kind {
        TokKind::Punct('>') => !prev_was_type_close_gt,
        TokKind::Punct('=' | '(' | '[' | '{' | ',' | '<') | TokKind::Op => true,
        TokKind::Ident(word) => match word.as_str() {
            "return" | "while" | "until" | "if" | "elseif" | "and" | "or" | "not" => true,
            "then" | "else" => pending_if_expr_elses > 0,
            _ => false,
        },
        _ => false,
    }
}

/// Whether `:` at `idx` starts a method call or method declaration
/// (`obj:method(...)`, `obj:method "..."`, `obj:method { ... }`, `obj:method `...``)
/// rather than a Luau type annotation (`x: Type`, `function f(): Type`).
fn is_method_colon(tokens: &[Tok], idx: usize) -> bool {
    if !matches!(tokens.get(idx.saturating_add(1)).map(|t| &t.kind), Some(TokKind::Ident(_))) {
        return false;
    }
    matches!(
        tokens.get(idx.saturating_add(2)).map(|t| &t.kind),
        Some(TokKind::Punct('(' | '{') | TokKind::String(_) | TokKind::Interpolated)
    )
}

fn is_luau_statement_keyword(word: &str) -> bool {
    matches!(
        word,
        "local"
            | "function"
            | "return"
            | "if"
            | "then"
            | "elseif"
            | "else"
            | "end"
            | "for"
            | "while"
            | "do"
            | "repeat"
            | "until"
            | "break"
            | "continue"
            | "export"
            | "type"
            | "and"
            | "or"
            | "not"
            | "in"
    )
}

/// Finds the first module-level (depth 0) `return function(...)` factory in
/// `tokens`, returning `(return_idx, open_paren_idx, close_paren_idx)`.
fn find_module_factory(source: &str, tokens: &[Tok], meter: &Meter) -> Option<(usize, usize, usize)> {
    // Track Luau block nesting so only a module-level (depth 0)
    // `return function(...)` factory is selected.
    let mut block_stack: Vec<BlockKind> = Vec::new();
    let mut pending_if_expr_elses = 0usize;
    // Track Luau type-annotation context so a `>` closing a generic type
    // (`local x: Box<number>`, `function f(): Box<number>`, `x :: Box<number>`,
    // `type A = Box<number>`) is distinguished from a `>` comparison operator
    // before a following `if`.
    let mut in_type = false;
    let mut in_type_alias_head = false;
    let mut type_angles = 0usize;
    let mut type_brackets = 0usize;
    let mut typeof_parens = 0usize;
    let mut type_atom_done = false;
    let mut prev_was_type_close_gt = false;
    let mut i = 0usize;
    while i < tokens.len() {
        meter.charge(1);
        if meter.out() {
            return None;
        }
        let tok = match tokens.get(i) {
            Some(tok) => tok,
            None => break,
        };
        let was_type_close_gt = prev_was_type_close_gt;
        prev_was_type_close_gt = false;

        // If we are inside a type annotation at depth 0, exit it before
        // processing a token that cannot continue a type expression.
        if in_type && type_angles == 0 && type_brackets == 0 && typeof_parens == 0 {
            let continues_type = match &tok.kind {
                TokKind::Ident(word) => {
                    if is_luau_statement_keyword(word.as_str()) {
                        false
                    } else {
                        !type_atom_done
                    }
                }
                TokKind::Punct('.' | '<' | '(' | '{' | '[') | TokKind::Arrow => true,
                TokKind::Punct(':') => tokens.get(i.saturating_add(1)).is_some_and(|next| matches!(next.kind, TokKind::Punct(':'))),
                TokKind::Punct('=') => in_type_alias_head,
                TokKind::String(_) | TokKind::Number | TokKind::Varargs => !type_atom_done,
                TokKind::Other => matches!(source.get(tok.start..tok.end), Some("|" | "&" | "?")),
                _ => false,
            };
            if !continues_type {
                in_type = false;
                in_type_alias_head = false;
                type_atom_done = false;
            }
        }

        if in_type {
            if typeof_parens > 0 {
                match &tok.kind {
                    TokKind::Punct('(') => {
                        typeof_parens = typeof_parens.saturating_add(1);
                    }
                    TokKind::Punct(')') => {
                        typeof_parens = typeof_parens.saturating_sub(1);
                        if typeof_parens == 0 {
                            type_atom_done = true;
                        }
                    }
                    _ => {}
                }
                i = i.saturating_add(1);
                continue;
            }
            if matches!(&tok.kind, TokKind::Ident(word) if word == "typeof")
                && is_punct(tokens.get(i.saturating_add(1)), '(')
            {
                typeof_parens = 1;
                type_atom_done = false;
                i = i.saturating_add(2);
                continue;
            }
            match &tok.kind {
                TokKind::Punct('<') => {
                    type_angles = type_angles.saturating_add(1);
                    type_atom_done = false;
                }
                TokKind::Punct('>') => {
                    if type_angles > 0 {
                        type_angles = type_angles.saturating_sub(1);
                        type_atom_done = true;
                        prev_was_type_close_gt = true;
                    } else {
                        in_type = false;
                        in_type_alias_head = false;
                        type_atom_done = false;
                    }
                }
                TokKind::Punct('(' | '{' | '[') => {
                    type_brackets = type_brackets.saturating_add(1);
                    type_atom_done = false;
                }
                TokKind::Punct(')' | '}' | ']') => {
                    if type_brackets > 0 {
                        type_brackets = type_brackets.saturating_sub(1);
                        type_atom_done = true;
                    } else {
                        in_type = false;
                        in_type_alias_head = false;
                        type_atom_done = false;
                    }
                }
                TokKind::Punct('=') if type_angles == 0 && type_brackets == 0 && in_type_alias_head => {
                    in_type_alias_head = false;
                    type_atom_done = false;
                }
                TokKind::Punct('.' | ',' | ':') | TokKind::Arrow => {
                    type_atom_done = false;
                }
                TokKind::Other if matches!(source.get(tok.start..tok.end), Some("|" | "&")) => {
                    type_atom_done = false;
                }
                TokKind::Other if matches!(source.get(tok.start..tok.end), Some("?")) => {
                    type_atom_done = true;
                }
                TokKind::Ident(_) | TokKind::String(_) | TokKind::Number | TokKind::Varargs => {
                    type_atom_done = true;
                }
                _ => {}
            }
            i = i.saturating_add(1);
            continue;
        }

        // Start of a `::` type cast (`expr :: Type`).
        if matches!(tok.kind, TokKind::Punct(':'))
            && tokens.get(i.saturating_add(1)).is_some_and(|next| matches!(next.kind, TokKind::Punct(':')))
        {
            in_type = true;
            in_type_alias_head = false;
            type_angles = 0;
            type_brackets = 0;
            type_atom_done = false;
            i = i.saturating_add(2);
            continue;
        }
        // Start of a `:` type annotation (`local x: Type`, `function f(a: Type): Type`),
        // excluding method calls/declarations (`obj:method(...)`).
        if matches!(tok.kind, TokKind::Punct(':')) && !is_method_colon(tokens, i) {
            in_type = true;
            in_type_alias_head = false;
            type_angles = 0;
            type_brackets = 0;
            type_atom_done = false;
            i = i.saturating_add(1);
            continue;
        }
        // Start of a `type Name<...> = ...` alias declaration.
        if !is_member_name(tokens, i)
            && is_ident(Some(tok), "type")
            && matches!(tokens.get(i.saturating_add(1)).map(|t| &t.kind), Some(TokKind::Ident(_)))
            && matches!(tokens.get(i.saturating_add(2)).map(|t| &t.kind), Some(TokKind::Punct('=' | '<')))
        {
            in_type = true;
            in_type_alias_head = true;
            type_angles = 0;
            type_brackets = 0;
            type_atom_done = false;
            i = i.saturating_add(1);
            continue;
        }

        if block_stack.is_empty()
            && !is_member_name(tokens, i)
            && is_ident(tokens.get(i), "return")
            && is_ident(tokens.get(i.saturating_add(1)), "function")
        {
            let paren_idx = i.saturating_add(2);
            if is_punct(tokens.get(paren_idx), '(') {
                let Some(close_paren) = matching_close(tokens, paren_idx, '(', ')', meter) else {
                    return None;
                };
                return Some((i, paren_idx, close_paren));
            }
        }
        if !is_member_name(tokens, i)
            && let Some(Tok { kind: TokKind::Ident(word), .. }) = tokens.get(i)
        {
            match word.as_str() {
                "function" => block_stack.push(BlockKind::Function),
                "do" => block_stack.push(BlockKind::Do),
                "repeat" => block_stack.push(BlockKind::Repeat),
                "if" => {
                    if is_if_expression(tokens, i, pending_if_expr_elses, was_type_close_gt) {
                        pending_if_expr_elses = pending_if_expr_elses.saturating_add(1);
                    } else {
                        block_stack.push(BlockKind::IfStmt);
                    }
                }
                "else" => {
                    if pending_if_expr_elses > 0 {
                        pending_if_expr_elses = pending_if_expr_elses.saturating_sub(1);
                    }
                }
                "until" => {
                    while let Some(top) = block_stack.pop() {
                        meter.charge(1);
                        if meter.out() {
                            return None;
                        }
                        if top == BlockKind::Repeat {
                            break;
                        }
                    }
                }
                "end" => {
                    while let Some(top) = block_stack.pop() {
                        meter.charge(1);
                        if meter.out() {
                            return None;
                        }
                        if matches!(top, BlockKind::Function | BlockKind::Do | BlockKind::IfStmt) {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    None
}

fn parse_node_and_inputs(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    meter: &Meter,
    out: &mut ScriptAnalysis,
) -> Option<(usize, Option<String>)> {
    let found_factory = find_module_factory(source, tokens, meter);

    if meter.out() {
        return None;
    }

    let Some((ret_idx, open_paren, close_paren)) = found_factory else {
        let span = tokens
            .first()
            .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |t| lines.span(source, t.start, t.end));
        out.problems.push(ScriptProblem::NotNode {
            span,
            detail: "this script has no `return function(...): Node<Inputs>` drawing factory".to_owned(),
        });
        return None;
    };
    let factory_info = Some((open_paren, first_param_name(tokens, open_paren, close_paren)));
    let after_paren = close_paren.saturating_add(1);

    if !is_punct(tokens.get(after_paren), ':') {
        let span = tokens
            .get(ret_idx)
            .zip(tokens.get(ret_idx.saturating_add(1)))
            .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |(a, b)| lines.span(source, a.start, b.end));
        out.problems.push(ScriptProblem::NotNode {
            span,
            detail: "this script's factory has no `: Node<Inputs>` return type".to_owned(),
        });
        return factory_info;
    }

    let proto_idx = after_paren.saturating_add(1);
    let Some(proto_tok) = tokens.get(proto_idx) else {
        let span = tokens
            .get(after_paren)
            .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |t| lines.span(source, t.start, t.end));
        out.problems.push(ScriptProblem::NotNode {
            span,
            detail: "this script's factory has no `: Node<Inputs>` return type".to_owned(),
        });
        return factory_info;
    };

    let TokKind::Ident(proto_name) = &proto_tok.kind else {
        out.problems.push(ScriptProblem::NotNode {
            span: lines.span(source, proto_tok.start, proto_tok.end),
            detail: "a `canvas` script must return `Node<Inputs>`".to_owned(),
        });
        return factory_info;
    };

    if proto_name != "Node" {
        out.problems.push(ScriptProblem::NotNode {
            span: lines.span(source, proto_tok.start, proto_tok.end),
            detail: format!("this script returns `{proto_name}`, and a `canvas` takes a drawing node script (`Node<Inputs>`)"),
        });
        return factory_info;
    }

    let lt_idx = proto_idx.saturating_add(1);
    if !is_punct(tokens.get(lt_idx), '<') {
        out.problems.push(ScriptProblem::NotNode {
            span: lines.span(source, proto_tok.start, proto_tok.end),
            detail: "a `canvas` script's `Node` return type must name its inputs table, as `Node<Inputs>`".to_owned(),
        });
        return factory_info;
    }
    let Some(gt_idx) = matching_close(tokens, lt_idx, '<', '>', meter) else {
        if meter.out() {
            return None;
        }
        out.problems.push(ScriptProblem::NotNode {
            span: lines.span(source, proto_tok.start, proto_tok.end),
            detail: "this `Node<...>` return type is missing its closing `>`".to_owned(),
        });
        return factory_info;
    };

    let arg_start = lt_idx.saturating_add(1);
    let args = split_top_level_commas(tokens, arg_start, gt_idx, meter);
    if meter.out() {
        return None;
    }
    if args.is_empty() || args.len() > 2 {
        let span = tokens
            .get(lt_idx)
            .zip(tokens.get(gt_idx))
            .map_or_else(|| lines.span(source, proto_tok.start, proto_tok.end), |(a, b)| lines.span(source, a.start, b.end));
        out.problems.push(ScriptProblem::BadInputsAlias {
            span,
            detail: "`Node<...>` takes one or two table type arguments: `Node<Inputs>` or `Node<Inputs, Events>`".to_owned(),
        });
        return factory_info;
    }
    let mut seen: HashMap<String, Span> = HashMap::new();
    if let Some(&(lo, hi)) = args.first()
        && let Some((body_lo, body_hi)) = resolve_canvas_table_arg(source, lines, tokens, lo, hi, "Inputs", meter, out)
    {
        let body = tokens.get(body_lo..body_hi).unwrap_or(&[]);
        parse_inputs_table(source, lines, body, meter, &mut seen, out);
    }
    if meter.out() {
        return None;
    }
    if let Some(&(lo, hi)) = args.get(1)
        && let Some((body_lo, body_hi)) = resolve_canvas_table_arg(source, lines, tokens, lo, hi, "Events", meter, out)
    {
        let body = tokens.get(body_lo..body_hi).unwrap_or(&[]);
        parse_canvas_events_table(source, lines, body, meter, &mut seen, out);
    }
    factory_info
}

fn first_param_name(tokens: &[Tok], open_paren: usize, close_paren: usize) -> Option<String> {
    let first = open_paren.saturating_add(1);
    if first >= close_paren {
        return None;
    }
    match tokens.get(first).map(|t| &t.kind) {
        Some(TokKind::Ident(name)) => Some(name.clone()),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_canvas_table_arg(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    lo: usize,
    hi: usize,
    role: &str,
    meter: &Meter,
    out: &mut ScriptAnalysis,
) -> Option<(usize, usize)> {
    let arg_slice = tokens.get(lo..hi).unwrap_or(&[]);
    match arg_slice {
        [single] if matches!(single.kind, TokKind::Ident(_)) => {
            let TokKind::Ident(alias_name) = &single.kind else { return None };
            match find_type_alias_table(tokens, alias_name, meter) {
                AliasTable::BudgetOut => None,
                AliasTable::Found(open_brace, close_brace) => Some((open_brace.saturating_add(1), close_brace)),
                AliasTable::NotTable(span_tok) => {
                    out.problems.push(ScriptProblem::BadInputsAlias {
                        span: lines.span(source, span_tok.start, span_tok.end),
                        detail: format!("`type {alias_name}` must be a table of fields, as `type {alias_name} = {{ ... }}`"),
                    });
                    None
                }
                AliasTable::Missing => {
                    out.problems.push(ScriptProblem::BadInputsAlias {
                        span: lines.span(source, single.start, single.end),
                        detail: format!("`Node<...>` names `type {alias_name}` for {role}, which this script does not declare"),
                    });
                    None
                }
            }
        }
        [first, .., last] if is_punct(Some(first), '{') && is_punct(Some(last), '}') => {
            let close = matching_close(tokens, lo, '{', '}', meter);
            if meter.out() {
                return None;
            }
            if close == Some(hi.saturating_sub(1)) {
                Some((lo.saturating_add(1), hi.saturating_sub(1)))
            } else {
                out.problems.push(ScriptProblem::BadInputsAlias {
                    span: lines.span(source, first.start, last.end),
                    detail: format!("the {role} argument inside `Node<...>` must be a type alias name or a single `{{ ... }}` table"),
                });
                None
            }
        }
        _ => {
            let span = arg_slice
                .first()
                .zip(arg_slice.last())
                .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |(a, b)| lines.span(source, a.start, b.end));
            out.problems.push(ScriptProblem::BadInputsAlias {
                span,
                detail: format!("the {role} argument inside `Node<...>` must name a type table"),
            });
            None
        }
    }
}

enum AliasTable<'a> {
    Found(usize, usize),
    NotTable(&'a Tok),
    Missing,
    BudgetOut,
}

fn find_type_alias_table<'a>(tokens: &'a [Tok], alias_name: &str, meter: &Meter) -> AliasTable<'a> {
    let mut brace_depth = 0usize;
    let mut i = 0usize;
    while let Some(tok) = tokens.get(i) {
        meter.charge(1);
        if meter.out() {
            return AliasTable::BudgetOut;
        }
        match tok.kind {
            TokKind::Punct('{') => brace_depth = brace_depth.saturating_add(1),
            TokKind::Punct('}') => brace_depth = brace_depth.saturating_sub(1),
            TokKind::Ident(ref kw) if brace_depth == 0 && kw == "type" && !is_member_name(tokens, i) => {
                let name_idx = i.saturating_add(1);
                let eq_idx = i.saturating_add(2);
                let rhs_idx = i.saturating_add(3);
                if is_ident(tokens.get(name_idx), alias_name) && is_punct(tokens.get(eq_idx), '=') {
                    if is_punct(tokens.get(rhs_idx), '{') {
                        let close = matching_close(tokens, rhs_idx, '{', '}', meter);
                        if meter.out() {
                            return AliasTable::BudgetOut;
                        }
                        if let Some(close) = close {
                            return AliasTable::Found(rhs_idx, close);
                        }
                    }
                    if let Some(rhs) = tokens.get(rhs_idx).or_else(|| tokens.get(name_idx)) {
                        return AliasTable::NotTable(rhs);
                    }
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    AliasTable::Missing
}

fn parse_inputs_table(
    source: &str,
    lines: &LineIndex,
    body: &[Tok],
    meter: &Meter,
    seen: &mut HashMap<String, Span>,
    out: &mut ScriptAnalysis,
) {
    let mut i = 0usize;
    while i < body.len() {
        meter.charge(1);
        if meter.out() {
            return;
        }
        // Skip separators
        if is_punct(body.get(i), ',') || is_punct(body.get(i), ';') {
            i = i.saturating_add(1);
            continue;
        }
        // Check for `<name> : <type>` at top level of the table
        let Some(name_tok) = body.get(i) else { break };
        if let TokKind::Ident(field_name) = &name_tok.kind
            && is_punct(body.get(i.saturating_add(1)), ':')
        {
            let type_start = i.saturating_add(2);
            // Find the end of this field's type (top-level `,` or `;` or end of body).
            let type_end = find_field_end(body, type_start, meter);
            if meter.out() {
                return;
            }
            if is_ident(body.get(type_start), "Input")
                && is_punct(body.get(type_start.saturating_add(1)), '<')
            {
                let gt = matching_close(body, type_start.saturating_add(1), '<', '>', meter);
                if meter.out() {
                    return;
                }
                if let Some(gt) = gt
                    && gt < type_end
                {
                    let inner_start = type_start.saturating_add(2);
                    let inner = body.get(inner_start..gt).unwrap_or(&[]);
                    let inner_span = match (inner.first(), inner.last()) {
                        (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                        _ => body
                            .get(type_start)
                            .zip(body.get(gt))
                            .map_or_else(|| lines.span(source, name_tok.start, name_tok.end), |(a, b)| lines.span(source, a.start, b.end)),
                    };
                    let field_span = lines.span(source, name_tok.start, name_tok.end);
                    let kind = match inner {
                        [Tok { kind: TokKind::Ident(ty), .. }] => match ty.as_str() {
                            "number" => Some(CanvasInputKind::Number),
                            "boolean" => Some(CanvasInputKind::Boolean),
                            "string" => Some(CanvasInputKind::String),
                            "Color" => Some(CanvasInputKind::Color),
                            "Trigger" => Some(CanvasInputKind::Trigger),
                            "Image" => Some(CanvasInputKind::Image),
                            "Video" => Some(CanvasInputKind::Video),
                            "Component" => Some(CanvasInputKind::Component),
                            _ => None,
                        },
                        _ => None,
                    };
                    match kind {
                        Some(kind) => {
                            if is_reserved_canvas_input(field_name) {
                                out.problems.push(ScriptProblem::ReservedInput {
                                    span: field_span,
                                    name: field_name.clone(),
                                });
                            } else if let Some(&first) = seen.get(field_name.as_str()) {
                                out.problems.push(ScriptProblem::DuplicateInput {
                                    span: field_span,
                                    name: field_name.clone(),
                                    first,
                                });
                            } else {
                                let idx = out.inputs.len();
                                seen.insert(field_name.clone(), field_span);
                                out.input_index.insert(field_name.clone(), idx);
                                out.inputs.push(DeclaredInput {
                                    name: field_name.clone(),
                                    kind,
                                    span: field_span,
                                });
                            }
                        }
                        None => {
                            let found = match (inner.first(), inner.last()) {
                                (Some(a), Some(b)) => source.get(a.start..b.end).unwrap_or("unknown").trim().to_owned(),
                                _ => "unknown".to_owned(),
                            };
                            out.problems.push(ScriptProblem::UnsupportedInput {
                                span: inner_span,
                                name: field_name.clone(),
                                found,
                            });
                        }
                    }
                }
            }
            i = type_end.saturating_add(1);
            continue;
        }
        // Any other field form (e.g. `[string]: any`): skip to next top-level separator
        i = find_field_end(body, i, meter).saturating_add(1);
        if meter.out() {
            return;
        }
    }
}

fn parse_canvas_events_table(
    source: &str,
    lines: &LineIndex,
    body: &[Tok],
    meter: &Meter,
    seen: &mut HashMap<String, Span>,
    out: &mut ScriptAnalysis,
) {
    let mut i = 0usize;
    while i < body.len() {
        meter.charge(1);
        if meter.out() {
            return;
        }
        if is_punct(body.get(i), ',') || is_punct(body.get(i), ';') {
            i = i.saturating_add(1);
            continue;
        }
        let Some(name_tok) = body.get(i) else { break };
        if let TokKind::Ident(field_name) = &name_tok.kind
            && is_punct(body.get(i.saturating_add(1)), ':')
        {
            let type_start = i.saturating_add(2);
            let type_end = find_field_end(body, type_start, meter);
            if meter.out() {
                return;
            }
            let type_slice = body.get(type_start..type_end).unwrap_or(&[]);
            let field_span = lines.span(source, name_tok.start, name_tok.end);
            let type_span = match (type_slice.first(), type_slice.last()) {
                (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                _ => field_span,
            };
            let parsed_kind = if is_ident(type_slice.first(), "Event") {
                if type_slice.len() == 1 {
                    Some(Scene3dEventKind::None)
                } else if is_punct(type_slice.get(1), '<') {
                    let gt = matching_close(body, type_start.saturating_add(1), '<', '>', meter);
                    if meter.out() {
                        return;
                    }
                    match gt {
                        Some(gt) if gt.saturating_add(1) == type_end => {
                            let inner = body.get(type_start.saturating_add(2)..gt).unwrap_or(&[]);
                            match inner {
                                [Tok { kind: TokKind::Ident(ty), .. }] => match ty.as_str() {
                                    "number" => Some(Scene3dEventKind::Number),
                                    "boolean" => Some(Scene3dEventKind::Boolean),
                                    "string" => Some(Scene3dEventKind::String),
                                    _ => None,
                                },
                                _ => None,
                            }
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            } else {
                None
            };
            match parsed_kind {
                Some(kind) => {
                    if is_reserved_canvas_event(field_name) {
                        out.problems.push(ScriptProblem::ReservedInput {
                            span: field_span,
                            name: field_name.clone(),
                        });
                    } else if let Some(&first) = seen.get(field_name.as_str()) {
                        out.problems.push(ScriptProblem::DuplicateInput {
                            span: field_span,
                            name: field_name.clone(),
                            first,
                        });
                    } else {
                        let idx = out.events.len();
                        seen.insert(field_name.clone(), field_span);
                        out.event_index.insert(field_name.clone(), idx);
                        out.events.push(Scene3dDeclaredEvent {
                            name: field_name.clone(),
                            kind,
                            span: field_span,
                        });
                    }
                }
                None => {
                    let found = type_slice
                        .first()
                        .zip(type_slice.last())
                        .and_then(|(a, b)| source.get(a.start..b.end))
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    out.problems.push(ScriptProblem::UnsupportedEvent {
                        span: type_span,
                        name: field_name.clone(),
                        found,
                    });
                }
            }
            i = type_end.saturating_add(1);
            continue;
        }
        i = find_field_end(body, i, meter).saturating_add(1);
        if meter.out() {
            return;
        }
    }
}

/// Whether `name` collides with one of `canvas`'s own attributes (layout,
/// style, events, or reserved file/script attribute words).
pub(crate) fn is_reserved_canvas_input(name: &str) -> bool {
    matches!(
        name,
        words::ID
            | words::CLASS
            | words::PRESS
            | words::SWIPERIGHT
            | words::SWIPELEFT
            | words::SWIPE_MODE
            | words::SWIPE_THRESHOLD
            | words::DRAG_CROSS_AXIS
            | words::DRAG_TIMELINE
            | words::SCROLL_TIMELINE
            | words::ANIMATION
            | words::EXIT_ANIMATION
            | words::ANIMATIONEND
            | words::ANIMATIONCUE
            | words::ANIMATION_TIMELINE
            | words::ANIMATION_RANGE
            | words::LABEL
            | words::ROLE
            | words::DISABLED
            | words::CHECKED
            | words::COLOR_SCHEME
            | words::CONTENT_KEY
            | "script"
            | "src"
    ) || words::takes(name).is_some()
        || words::INPUT_EVENTS.contains(&name)
        || words::OTHER_EVENTS.contains(&name)
}

/// Whether `name` collides with one of `canvas`'s own attributes or built-in
/// Primer events that cannot be dispatched as custom script events.
pub(crate) fn is_reserved_canvas_event(name: &str) -> bool {
    is_reserved_canvas_input(name)
        || name.starts_with(words::app::DATA_PREFIX)
        || matches!(
            name,
            words::TAP_EVENT
                | words::SWIPEUP
                | words::SWIPEDOWN
                | words::ENTER_ANIMATION
                | words::TRANSITIONEND
                | words::app::EVENT_HOVER
                | words::app::EVENT_CONTEXTMENU
                | words::app::EVENT_DBLCLICK
                | words::app::EVENT_KEY
                | words::app::EVENT_KEYUP
                | words::app::PLAN_EVENT_KEYDOWN
                | words::app::POPOVER
                | words::app::POPOVER_TARGET
                | words::app::COMMAND_FOR
                | words::app::COMMAND
                | words::app::HATCH
        )
}

/// Whether `name` collides with one of `scene3d`'s own attributes (layout,
/// style, events, `scene3d`-specific built-ins, or controller lifecycle callbacks).
pub(crate) fn is_reserved_scene3d_attr(name: &str) -> bool {
    is_reserved_canvas_input(name)
        || matches!(
            name,
            words::TAP_EVENT
                | words::SWIPEUP
                | words::SWIPEDOWN
                | words::ENTER_ANIMATION
                | words::TRANSITIONEND
                | words::PAUSED
                | words::SHADER_TIME_SCALE
                | words::MODEL3D_ENVIRONMENT
                | words::MODEL3D_EXPOSURE
                | words::MODEL3D_TONE_MAPPING
                | words::MODEL3D_SHADOW
                | words::SHADER_RESOLUTION_SCALE
                | words::SCENE3D_REDUCE_MOTION
                | "init"
                | "update"
                | "advance"
                | "resize"
                | "pointerDown"
                | "pointerMove"
                | "pointerUp"
                | "pointerCancel"
                | "pointerWheel"
                | "wheel"
                | "scene"
        )
}

/// Splits a token range `[start..end)` by top-level `,` (tracking nested
/// `()`, `{}`, `[]`, `<>`). Returns non-empty `(lo, hi)` ranges in `tokens`.
fn split_top_level_commas(tokens: &[Tok], start: usize, end: usize, meter: &Meter) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut seg_start = start;
    let mut i = start;
    while i < end {
        meter.charge(1);
        if meter.out() {
            return parts;
        }
        if let Some(tok) = tokens.get(i) {
            match tok.kind {
                TokKind::Punct('(' | '[' | '{' | '<') => depth = depth.saturating_add(1),
                TokKind::Punct(')' | ']' | '}' | '>') => depth = depth.saturating_sub(1),
                TokKind::Punct(',') if depth == 0 => {
                    parts.push((seg_start, i));
                    seg_start = i.saturating_add(1);
                }
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    if seg_start < end || !parts.is_empty() {
        parts.push((seg_start, end));
    }
    parts
}

/// Finds a `Scene3D` type annotation on the factory's FIRST parameter
/// `(scene: Scene3D<Inputs, Events>)`, returning
/// `(first_param_name, scene3d_type_idx, first_other_type_idx, misplaced_scene3d_idx)`.
fn find_scene3d_param_type(
    tokens: &[Tok],
    open_paren: usize,
    close_paren: usize,
    meter: &Meter,
) -> (Option<String>, Option<usize>, Option<usize>, Option<usize>) {
    let mut depth = 0usize;
    let mut param_index = 0usize;
    let mut first_other: Option<usize> = None;
    let mut misplaced_scene3d: Option<usize> = None;
    let mut first_param_name: Option<String> = None;
    let mut current_param_name: Option<String> = None;
    let mut i = open_paren.saturating_add(1);
    while i < close_paren {
        meter.charge(1);
        if meter.out() {
            return (None, None, None, None);
        }
        if let Some(tok) = tokens.get(i) {
            match &tok.kind {
                TokKind::Punct('(' | '[' | '{' | '<') => depth = depth.saturating_add(1),
                TokKind::Punct(')' | ']' | '}' | '>') => depth = depth.saturating_sub(1),
                TokKind::Punct(',') if depth == 0 => {
                    param_index = param_index.saturating_add(1);
                    current_param_name = None;
                }
                TokKind::Ident(name) if depth == 0 && current_param_name.is_none() => {
                    if param_index == 0 && first_param_name.is_none() {
                        first_param_name = Some(name.clone());
                    }
                    current_param_name = Some(name.clone());
                }
                TokKind::Punct(':') if depth == 0 => {
                    let ty_idx = i.saturating_add(1);
                    if is_ident(tokens.get(ty_idx), "Scene3D") {
                        if param_index == 0 {
                            return (
                                current_param_name.or(first_param_name),
                                Some(ty_idx),
                                first_other,
                                None,
                            );
                        }
                        if misplaced_scene3d.is_none() {
                            misplaced_scene3d = Some(ty_idx);
                        }
                    } else if param_index == 0
                        && first_other.is_none()
                        && matches!(tokens.get(ty_idx).map(|t| &t.kind), Some(TokKind::Ident(_)))
                    {
                        first_other = Some(ty_idx);
                    }
                }
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    (first_param_name, None, first_other, misplaced_scene3d)
}

fn parse_scene3d_and_contract(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    meter: &Meter,
    out: &mut Scene3dAnalysis,
) -> Option<(usize, String)> {
    let Some((ret_idx, open_paren, close_paren)) = find_module_factory(source, tokens, meter) else {
        if meter.out() {
            return None;
        }
        let span = tokens
            .first()
            .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |t| lines.span(source, t.start, t.end));
        out.problems.push(Scene3dProblem::NotScene3d {
            span,
            detail: "this script has no `return function(scene: Scene3D<Inputs, Events>)` factory".to_owned(),
        });
        return None;
    };

    let after_paren = close_paren.saturating_add(1);
    let ret_proto_idx = if is_punct(tokens.get(after_paren), ':') {
        Some(after_paren.saturating_add(1))
    } else {
        None
    };

    let (scene_param_name, param_scene3d_idx, param_other_idx, misplaced_scene3d_idx) =
        find_scene3d_param_type(tokens, open_paren, close_paren, meter);
    if meter.out() {
        return None;
    }
    let factory_scene_param = scene_param_name.map(|name| (open_paren, name));

    let proto_idx = if let Some(idx) = misplaced_scene3d_idx {
        let span = tokens
            .get(idx)
            .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |t| lines.span(source, t.start, t.end));
        out.problems.push(Scene3dProblem::NotScene3d {
            span,
            detail: "a `scene3d` factory receives `Scene3D<Inputs, Events>` as its first parameter".to_owned(),
        });
        return factory_scene_param;
    } else if let Some(idx) = ret_proto_idx.filter(|&idx| is_ident(tokens.get(idx), "Scene3D")) {
        idx
    } else if let Some(idx) = param_scene3d_idx {
        idx
    } else if let Some(idx) = ret_proto_idx {
        match tokens.get(idx) {
            Some(Tok { kind: TokKind::Ident(proto_name), start, end }) => {
                out.problems.push(Scene3dProblem::NotScene3d {
                    span: lines.span(source, *start, *end),
                    detail: format!(
                        "this script returns `{proto_name}`, and a `scene3d` takes a `Scene3D<Inputs>` or `Scene3D<Inputs, Events>` factory"
                    ),
                });
            }
            Some(tok) => {
                out.problems.push(Scene3dProblem::NotScene3d {
                    span: lines.span(source, tok.start, tok.end),
                    detail: "a `scene3d` script must declare `Scene3D<Inputs>` or `Scene3D<Inputs, Events>`".to_owned(),
                });
            }
            None => {
                let span = tokens
                    .get(after_paren)
                    .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |t| lines.span(source, t.start, t.end));
                out.problems.push(Scene3dProblem::NotScene3d {
                    span,
                    detail: "this script's factory has no `Scene3D<Inputs, Events>` annotation".to_owned(),
                });
            }
        }
        return factory_scene_param;
    } else if let Some(idx) = param_other_idx {
        if let Some(Tok { kind: TokKind::Ident(proto_name), start, end }) = tokens.get(idx) {
            out.problems.push(Scene3dProblem::NotScene3d {
                span: lines.span(source, *start, *end),
                detail: format!(
                    "this script's factory parameter has type `{proto_name}`, and a `scene3d` takes `Scene3D<Inputs>` or `Scene3D<Inputs, Events>`"
                ),
            });
        }
        return factory_scene_param;
    } else {
        let span = tokens
            .get(ret_idx)
            .zip(tokens.get(ret_idx.saturating_add(1)))
            .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |(a, b)| lines.span(source, a.start, b.end));
        out.problems.push(Scene3dProblem::NotScene3d {
            span,
            detail: "this script's factory has no `Scene3D<Inputs>` or `Scene3D<Inputs, Events>` annotation".to_owned(),
        });
        return factory_scene_param;
    };

    let Some(proto_tok) = tokens.get(proto_idx) else {
        return factory_scene_param;
    };
    let lt_idx = proto_idx.saturating_add(1);
    if !is_punct(tokens.get(lt_idx), '<') {
        out.problems.push(Scene3dProblem::NotScene3d {
            span: lines.span(source, proto_tok.start, proto_tok.end),
            detail: "a `scene3d` script's `Scene3D` type must name its inputs table, as `Scene3D<Inputs>` or `Scene3D<Inputs, Events>`".to_owned(),
        });
        return factory_scene_param;
    }
    let Some(gt_idx) = matching_close(tokens, lt_idx, '<', '>', meter) else {
        if meter.out() {
            return None;
        }
        out.problems.push(Scene3dProblem::NotScene3d {
            span: lines.span(source, proto_tok.start, proto_tok.end),
            detail: "this `Scene3D<...>` type is missing its closing `>`".to_owned(),
        });
        return factory_scene_param;
    };

    let arg_start = lt_idx.saturating_add(1);
    let args = split_top_level_commas(tokens, arg_start, gt_idx, meter);
    if meter.out() {
        return None;
    }
    if args.is_empty() || args.len() > 2 {
        let span = tokens
            .get(lt_idx)
            .zip(tokens.get(gt_idx))
            .map_or_else(|| lines.span(source, proto_tok.start, proto_tok.end), |(a, b)| lines.span(source, a.start, b.end));
        out.problems.push(Scene3dProblem::BadTypeAlias {
            span,
            detail: "`Scene3D<...>` takes one or two table type arguments: `Scene3D<Inputs>` or `Scene3D<Inputs, Events>`".to_owned(),
        });
        return factory_scene_param;
    }

    let mut seen: HashMap<String, Span> = HashMap::new();
    if let Some(&(lo, hi)) = args.first()
        && let Some((body_lo, body_hi)) = resolve_scene3d_table_arg(source, lines, tokens, lo, hi, "Inputs", meter, out)
    {
        let body = tokens.get(body_lo..body_hi).unwrap_or(&[]);
        parse_scene3d_inputs_table(source, lines, body, meter, &mut seen, out);
    }
    if meter.out() {
        return None;
    }
    if let Some(&(lo, hi)) = args.get(1)
        && let Some((body_lo, body_hi)) = resolve_scene3d_table_arg(source, lines, tokens, lo, hi, "Events", meter, out)
    {
        let body = tokens.get(body_lo..body_hi).unwrap_or(&[]);
        parse_scene3d_events_table(source, lines, body, meter, &mut seen, out);
    }
    factory_scene_param
}

fn resolve_scene3d_table_arg(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    lo: usize,
    hi: usize,
    role: &str,
    meter: &Meter,
    out: &mut Scene3dAnalysis,
) -> Option<(usize, usize)> {
    let slice = tokens.get(lo..hi).unwrap_or(&[]);
    match slice {
        [single] if matches!(single.kind, TokKind::Ident(_)) => {
            let TokKind::Ident(alias_name) = &single.kind else { return None };
            match find_type_alias_table(tokens, alias_name, meter) {
                AliasTable::BudgetOut => None,
                AliasTable::Found(open_brace, close_brace) => Some((open_brace.saturating_add(1), close_brace)),
                AliasTable::NotTable(span_tok) => {
                    out.problems.push(Scene3dProblem::BadTypeAlias {
                        span: lines.span(source, span_tok.start, span_tok.end),
                        detail: format!("`type {alias_name}` must be a table of fields for `Scene3D` `{role}`"),
                    });
                    None
                }
                AliasTable::Missing => {
                    out.problems.push(Scene3dProblem::BadTypeAlias {
                        span: lines.span(source, single.start, single.end),
                        detail: format!("`Scene3D` names `type {alias_name}`, which this script does not declare"),
                    });
                    None
                }
            }
        }
        [first, .., last] if is_punct(Some(first), '{') && is_punct(Some(last), '}') => {
            let close = matching_close(tokens, lo, '{', '}', meter);
            if meter.out() {
                return None;
            }
            if close == Some(hi.saturating_sub(1)) {
                Some((lo.saturating_add(1), hi.saturating_sub(1)))
            } else {
                out.problems.push(Scene3dProblem::BadTypeAlias {
                    span: lines.span(source, first.start, last.end),
                    detail: format!("the `{role}` argument inside `Scene3D<...>` must be a type alias name or a single `{{ ... }}` table"),
                });
                None
            }
        }
        _ => {
            let span = slice
                .first()
                .zip(slice.last())
                .map_or_else(|| Span::new(Pos::new(1, 1), Pos::new(1, 1)), |(a, b)| lines.span(source, a.start, b.end));
            out.problems.push(Scene3dProblem::BadTypeAlias {
                span,
                detail: format!("the `{role}` argument inside `Scene3D<...>` must be a type alias name or a `{{ ... }}` table"),
            });
            None
        }
    }
}

fn parse_scene3d_inputs_table(
    source: &str,
    lines: &LineIndex,
    body: &[Tok],
    meter: &Meter,
    seen: &mut HashMap<String, Span>,
    out: &mut Scene3dAnalysis,
) {
    let mut i = 0usize;
    while i < body.len() {
        meter.charge(1);
        if meter.out() {
            return;
        }
        if is_punct(body.get(i), ',') || is_punct(body.get(i), ';') {
            i = i.saturating_add(1);
            continue;
        }
        let Some(name_tok) = body.get(i) else { break };
        if let TokKind::Ident(field_name) = &name_tok.kind
            && is_punct(body.get(i.saturating_add(1)), ':')
        {
            let type_start = i.saturating_add(2);
            let type_end = find_field_end(body, type_start, meter);
            if meter.out() {
                return;
            }
            if is_ident(body.get(type_start), "Input")
                && is_punct(body.get(type_start.saturating_add(1)), '<')
            {
                let gt = matching_close(body, type_start.saturating_add(1), '<', '>', meter);
                if meter.out() {
                    return;
                }
                if let Some(gt) = gt
                    && gt < type_end
                {
                    let inner_start = type_start.saturating_add(2);
                    let inner = body.get(inner_start..gt).unwrap_or(&[]);
                    let inner_span = match (inner.first(), inner.last()) {
                        (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                        _ => body
                            .get(type_start)
                            .zip(body.get(gt))
                            .map_or_else(|| lines.span(source, name_tok.start, name_tok.end), |(a, b)| lines.span(source, a.start, b.end)),
                    };
                    let field_span = lines.span(source, name_tok.start, name_tok.end);
                    let kind = match inner {
                        [Tok { kind: TokKind::Ident(ty), .. }] => match ty.as_str() {
                            "number" => Some(Scene3dInputKind::Number),
                            "boolean" => Some(Scene3dInputKind::Boolean),
                            "string" => Some(Scene3dInputKind::String),
                            "Color" => Some(Scene3dInputKind::Color),
                            "Trigger" => Some(Scene3dInputKind::Trigger),
                            "Image" => Some(Scene3dInputKind::Image),
                            "Video" => Some(Scene3dInputKind::Video),
                            "Model3d" => Some(Scene3dInputKind::Model3d),
                            "Material3d" => Some(Scene3dInputKind::Material3d),
                            "Audio" => Some(Scene3dInputKind::Audio),
                            _ => None,
                        },
                        _ => None,
                    };
                    match kind {
                        Some(kind) => {
                            if is_reserved_scene3d_attr(field_name) {
                                out.problems.push(Scene3dProblem::ReservedName {
                                    span: field_span,
                                    name: field_name.clone(),
                                });
                            } else if let Some(&first) = seen.get(field_name.as_str()) {
                                out.problems.push(Scene3dProblem::DuplicateName {
                                    span: field_span,
                                    name: field_name.clone(),
                                    first,
                                });
                            } else {
                                let idx = out.inputs.len();
                                seen.insert(field_name.clone(), field_span);
                                out.input_index.insert(field_name.clone(), idx);
                                out.inputs.push(Scene3dDeclaredInput {
                                    name: field_name.clone(),
                                    kind,
                                    span: field_span,
                                });
                            }
                        }
                        None => {
                            let found = match (inner.first(), inner.last()) {
                                (Some(a), Some(b)) => source.get(a.start..b.end).unwrap_or("unknown").trim().to_owned(),
                                _ => "unknown".to_owned(),
                            };
                            out.problems.push(Scene3dProblem::UnsupportedInput {
                                span: inner_span,
                                name: field_name.clone(),
                                found,
                            });
                        }
                    }
                }
            }
            i = type_end.saturating_add(1);
            continue;
        }
        i = find_field_end(body, i, meter).saturating_add(1);
        if meter.out() {
            return;
        }
    }
}

fn parse_scene3d_events_table(
    source: &str,
    lines: &LineIndex,
    body: &[Tok],
    meter: &Meter,
    seen: &mut HashMap<String, Span>,
    out: &mut Scene3dAnalysis,
) {
    let mut i = 0usize;
    while i < body.len() {
        meter.charge(1);
        if meter.out() {
            return;
        }
        if is_punct(body.get(i), ',') || is_punct(body.get(i), ';') {
            i = i.saturating_add(1);
            continue;
        }
        let Some(name_tok) = body.get(i) else { break };
        if let TokKind::Ident(field_name) = &name_tok.kind
            && is_punct(body.get(i.saturating_add(1)), ':')
        {
            let type_start = i.saturating_add(2);
            let type_end = find_field_end(body, type_start, meter);
            if meter.out() {
                return;
            }
            let type_slice = body.get(type_start..type_end).unwrap_or(&[]);
            let field_span = lines.span(source, name_tok.start, name_tok.end);
            let type_span = match (type_slice.first(), type_slice.last()) {
                (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                _ => field_span,
            };
            let parsed_kind = if is_ident(type_slice.first(), "Event") {
                if type_slice.len() == 1 {
                    Some(Scene3dEventKind::None)
                } else if is_punct(type_slice.get(1), '<') {
                    let gt = matching_close(body, type_start.saturating_add(1), '<', '>', meter);
                    if meter.out() {
                        return;
                    }
                    match gt {
                        Some(gt) if gt.saturating_add(1) == type_end => {
                            let inner = body.get(type_start.saturating_add(2)..gt).unwrap_or(&[]);
                            match inner {
                                [Tok { kind: TokKind::Ident(ty), .. }] => match ty.as_str() {
                                    "number" => Some(Scene3dEventKind::Number),
                                    "boolean" => Some(Scene3dEventKind::Boolean),
                                    "string" => Some(Scene3dEventKind::String),
                                    _ => None,
                                },
                                _ => None,
                            }
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            } else {
                None
            };
            match parsed_kind {
                Some(kind) => {
                    if is_reserved_scene3d_attr(field_name) {
                        out.problems.push(Scene3dProblem::ReservedName {
                            span: field_span,
                            name: field_name.clone(),
                        });
                    } else if let Some(&first) = seen.get(field_name.as_str()) {
                        out.problems.push(Scene3dProblem::DuplicateName {
                            span: field_span,
                            name: field_name.clone(),
                            first,
                        });
                    } else {
                        let idx = out.events.len();
                        seen.insert(field_name.clone(), field_span);
                        out.event_index.insert(field_name.clone(), idx);
                        out.events.push(Scene3dDeclaredEvent {
                            name: field_name.clone(),
                            kind,
                            span: field_span,
                        });
                    }
                }
                None => {
                    let found = match (type_slice.first(), type_slice.last()) {
                        (Some(a), Some(b)) => source.get(a.start..b.end).unwrap_or("unknown").trim().to_owned(),
                        _ => "unknown".to_owned(),
                    };
                    out.problems.push(Scene3dProblem::UnsupportedEvent {
                        span: type_span,
                        name: field_name.clone(),
                        found,
                    });
                }
            }
            i = type_end.saturating_add(1);
            continue;
        }
        i = find_field_end(body, i, meter).saturating_add(1);
        if meter.out() {
            return;
        }
    }
}

const MAX_SCENE3D_HELPER_PASSES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scene3dScopeKind {
    Root,
    Function,
    Block,
    IfBranch,
    Repeat,
}

#[derive(Clone, PartialEq, Eq)]
enum ReturnMaterial {
    Single(String),
    Ambiguous,
}

#[derive(Default)]
struct Scene3dHelperState {
    /// `(fn_open_paren, param_index)` pairs where a local helper parameter
    /// receives a known `Scene3D` receiver from at least one call site.
    scene_fn_params: HashSet<(usize, usize)>,
    /// `fn_open_paren -> wgsl_path` when every `return` inside that helper
    /// returns the same known `Material3D` path.
    fn_return_materials: HashMap<usize, String>,
    /// Forward-declared locals (`local f` or `local f = nil`) later assigned a
    /// single unambiguous function (`f = function(...)`) in the same scope,
    /// keyed by `(scope_id, var_name)` so mutually recursive helpers resolve.
    forward_fn_vars: HashMap<(usize, String), usize>,
}

struct Scene3dLexicalScope {
    id: usize,
    kind: Scene3dScopeKind,
    /// For `Scene3dScopeKind::Function`, the `open_paren` token index of this function.
    fn_open_paren: Option<usize>,
    /// Expression delimiter depth (`()`, `[]`, `{}`) relative to this scope so
    /// a callback nested inside a returned table literal still sees `paren_depth == 0`.
    paren_depth: usize,
    /// `true` = known Scene3D receiver alias; `false` = shadowed by a non-scene binding.
    scene_vars: HashMap<String, bool>,
    /// `Some(path)` = known `Material3D` local; `None` = shadowed or reassigned to unknown value.
    material_vars: HashMap<String, Option<String>>,
    /// `Some(fn_open_paren)` = known local function binding; `None` = shadowed by a non-function binding.
    fn_vars: HashMap<String, Option<usize>>,
}

impl Scene3dLexicalScope {
    fn new(id: usize, kind: Scene3dScopeKind, fn_open_paren: Option<usize>) -> Self {
        Self {
            id,
            kind,
            fn_open_paren,
            paren_depth: 0,
            scene_vars: HashMap::new(),
            material_vars: HashMap::new(),
            fn_vars: HashMap::new(),
        }
    }
}

fn is_self_scene_at_end(tokens: &[Tok], end_idx: usize) -> bool {
    let Some(dot_idx) = end_idx.checked_sub(1) else {
        return false;
    };
    let Some(self_idx) = end_idx.checked_sub(2) else {
        return false;
    };
    is_ident(tokens.get(end_idx), "scene")
        && is_punct(tokens.get(dot_idx), '.')
        && is_ident(tokens.get(self_idx), "self")
        && !is_member_name(tokens, self_idx)
}

fn is_self_scene_at_start(tokens: &[Tok], start_idx: usize) -> bool {
    is_ident(tokens.get(start_idx), "self")
        && !is_member_name(tokens, start_idx)
        && is_punct(tokens.get(start_idx.saturating_add(1)), '.')
        && is_ident(tokens.get(start_idx.saturating_add(2)), "scene")
}

fn lookup_scene_var(scopes: &[Scene3dLexicalScope], name: &str) -> bool {
    for scope in scopes.iter().rev() {
        if let Some(&is_scene) = scope.scene_vars.get(name) {
            return is_scene;
        }
    }
    false
}

fn lookup_material_var<'a>(scopes: &'a [Scene3dLexicalScope], name: &str) -> Option<&'a str> {
    for scope in scopes.iter().rev() {
        if let Some(binding) = scope.material_vars.get(name) {
            return binding.as_deref();
        }
    }
    None
}

fn lookup_fn_var(scopes: &[Scene3dLexicalScope], name: &str) -> Option<usize> {
    for scope in scopes.iter().rev() {
        if let Some(&binding) = scope.fn_vars.get(name) {
            return binding;
        }
    }
    None
}

fn is_non_alias_continuation(tokens: &[Tok], idx: usize) -> bool {
    match tokens.get(idx).map(|t| &t.kind) {
        Some(TokKind::Punct('.' | '(' | '[' | '=' | '<' | '>')) | Some(TokKind::Op) => true,
        Some(TokKind::Punct(':')) => !is_punct(tokens.get(idx.saturating_add(1)), ':'),
        Some(TokKind::Ident(w)) if matches!(w.as_str(), "and" | "or") => true,
        _ => false,
    }
}

fn is_known_scene_receiver(tokens: &[Tok], colon_idx: usize, scopes: &[Scene3dLexicalScope]) -> bool {
    let Some(recv_idx) = colon_idx.checked_sub(1) else {
        return false;
    };
    if is_self_scene_at_end(tokens, recv_idx) {
        return true;
    }
    if is_member_name(tokens, recv_idx) {
        return false;
    }
    let Some(Tok { kind: TokKind::Ident(recv), .. }) = tokens.get(recv_idx) else {
        return false;
    };
    lookup_scene_var(scopes, recv.as_str())
}

/// Checks if a call argument token slice `[lo..hi)` directly passes a known
/// `Scene3D` receiver (e.g. `scene`, `(scene)`, `self.scene`, or `scene :: any`).
fn is_scene_arg_expr(
    tokens: &[Tok],
    mut lo: usize,
    mut hi: usize,
    scopes: &[Scene3dLexicalScope],
    meter: &Meter,
) -> bool {
    if lo >= hi {
        return false;
    }
    while lo < hi && is_punct(tokens.get(lo), '(') {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        if matching_close(tokens, lo, '(', ')', meter) == Some(hi.saturating_sub(1)) {
            lo = lo.saturating_add(1);
            hi = hi.saturating_sub(1);
        } else {
            break;
        }
    }
    let after_expr = if hi >= lo.saturating_add(3) && is_self_scene_at_start(tokens, lo) {
        lo.saturating_add(3)
    } else if let Some(Tok { kind: TokKind::Ident(name), .. }) = tokens.get(lo)
        && lookup_scene_var(scopes, name.as_str())
    {
        lo.saturating_add(1)
    } else {
        return false;
    };
    after_expr == hi
        || (hi >= after_expr.saturating_add(2)
            && is_punct(tokens.get(after_expr), ':')
            && is_punct(tokens.get(after_expr.saturating_add(1)), ':'))
}

/// Checks if tokens starting at `rhs_idx` are a direct alias of a known Scene3D receiver
/// (e.g., `local s = scene`, `local s = (scene)`, or `local s = self.scene`), not a
/// member/call/comparison expression like `scene.camera` or `scene ~= nil`.
fn extract_scene_alias_rhs(
    tokens: &[Tok],
    mut rhs_idx: usize,
    scopes: &[Scene3dLexicalScope],
    meter: &Meter,
) -> bool {
    let mut end_limit: Option<usize> = None;
    while is_punct(tokens.get(rhs_idx), '(') {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let Some(close) = matching_close(tokens, rhs_idx, '(', ')', meter) else {
            return false;
        };
        if let Some(prev_limit) = end_limit
            && close != prev_limit.saturating_sub(1)
        {
            return false;
        }
        rhs_idx = rhs_idx.saturating_add(1);
        end_limit = Some(close);
    }
    let after = if is_self_scene_at_start(tokens, rhs_idx) {
        rhs_idx.saturating_add(3)
    } else if let Some(Tok { kind: TokKind::Ident(ident), .. }) = tokens.get(rhs_idx)
        && lookup_scene_var(scopes, ident.as_str())
    {
        rhs_idx.saturating_add(1)
    } else {
        return false;
    };
    if let Some(limit) = end_limit {
        let inside_ok = after == limit
            || (limit >= after.saturating_add(2)
                && is_punct(tokens.get(after), ':')
                && is_punct(tokens.get(after.saturating_add(1)), ':'));
        if !inside_ok {
            return false;
        }
        return !is_non_alias_continuation(tokens, limit.saturating_add(1));
    }
    !is_non_alias_continuation(tokens, after)
}

/// Checks if tokens starting at `rhs_idx` bind a function literal
/// (`function(...) ... end`) or alias another tracked local function.
fn extract_fn_binding_rhs(
    tokens: &[Tok],
    rhs_idx: usize,
    scopes: &[Scene3dLexicalScope],
    meter: &Meter,
) -> Option<usize> {
    if is_ident(tokens.get(rhs_idx), "function") && !is_member_name(tokens, rhs_idx) {
        let (open_p, _close_p, is_method) = find_function_params(tokens, rhs_idx, meter)?;
        return (!is_method).then_some(open_p);
    }
    if let Some(Tok { kind: TokKind::Ident(ident), .. }) = tokens.get(rhs_idx)
        && !is_non_alias_continuation(tokens, rhs_idx.saturating_add(1))
    {
        return lookup_fn_var(scopes, ident.as_str());
    }
    None
}

/// Checks if tokens starting at `rhs_idx` are `<scene_recv>:material("<path>")`
/// (or `<scene_recv>:material "<path>"`), `<known_mat>:clone()`, a direct alias
/// of a known `Material3D` local, or a call to a tracked local helper that
/// unambiguously returns a known `Material3D`, returning the `.wgsl` path.
fn extract_material_binding_rhs(
    tokens: &[Tok],
    rhs_idx: usize,
    scopes: &[Scene3dLexicalScope],
    fn_return_materials: &HashMap<usize, String>,
    meter: &Meter,
) -> Option<String> {
    let (cur, is_scene_recv, first_ident) = if is_self_scene_at_start(tokens, rhs_idx) {
        (rhs_idx.saturating_add(3), true, None)
    } else {
        let Tok { kind: TokKind::Ident(ident), .. } = tokens.get(rhs_idx)? else {
            return None;
        };
        (rhs_idx.saturating_add(1), lookup_scene_var(scopes, ident.as_str()), Some(ident.as_str()))
    };
    if is_punct(tokens.get(cur), ':') {
        let method_idx = cur.saturating_add(1);
        let call_idx = cur.saturating_add(2);
        if is_ident(tokens.get(method_idx), "material") && is_scene_recv {
            return match tokens.get(call_idx) {
                Some(tok) if is_punct(Some(tok), '(') => {
                    let close = matching_close(tokens, call_idx, '(', ')', meter)?;
                    let args = tokens.get(call_idx.saturating_add(1)..close).unwrap_or(&[]);
                    match args {
                        [Tok { kind: TokKind::String(path), .. }] if !path.is_empty() => Some(path.clone()),
                        _ => None,
                    }
                }
                Some(Tok { kind: TokKind::String(path), .. }) if !path.is_empty() => Some(path.clone()),
                _ => None,
            };
        } else if is_ident(tokens.get(method_idx), "clone")
            && let Some(ident) = first_ident
        {
            if is_punct(tokens.get(call_idx), '(')
                && is_punct(tokens.get(call_idx.saturating_add(1)), ')')
            {
                return lookup_material_var(scopes, ident).map(str::to_owned);
            }
            return None;
        } else {
            return None;
        }
    }
    if let Some(ident) = first_ident {
        if is_punct(tokens.get(cur), '(')
            && let Some(callee_open) = lookup_fn_var(scopes, ident)
            && let Some(path) = fn_return_materials.get(&callee_open)
            && let Some(close) = matching_close(tokens, cur, '(', ')', meter)
        {
            let after = close.saturating_add(1);
            let is_clone_tail = is_punct(tokens.get(after), ':')
                && is_ident(tokens.get(after.saturating_add(1)), "clone")
                && is_punct(tokens.get(after.saturating_add(2)), '(')
                && is_punct(tokens.get(after.saturating_add(3)), ')')
                && !is_non_alias_continuation(tokens, after.saturating_add(4));
            if is_clone_tail || !is_non_alias_continuation(tokens, after) {
                return Some(path.clone());
            }
        }
        if !is_non_alias_continuation(tokens, cur) {
            return lookup_material_var(scopes, ident).map(str::to_owned);
        }
    }
    None
}

/// Returns true when an `if` keyword at `idx` starts a block `if ... then ... end`
/// statement rather than a Luau inline `if ... then ... else ...` expression.
fn is_statement_if(tokens: &[Tok], idx: usize, paren_depth: usize) -> bool {
    if paren_depth > 0 {
        return false;
    }
    let Some(prev_idx) = idx.checked_sub(1) else {
        return true;
    };
    let Some(prev) = tokens.get(prev_idx) else {
        return true;
    };
    match &prev.kind {
        TokKind::Punct(
            '=' | ',' | '+' | '-' | '*' | '/' | '%' | '^' | '<' | '>' | '#' | ':' | '.' | '~',
        )
        | TokKind::Op => false,
        TokKind::Ident(w)
            if matches!(w.as_str(), "return" | "and" | "or" | "not") =>
        {
            false
        }
        _ => true,
    }
}

/// Finds the parameter list `( ... )` belonging to a `function` keyword at `fn_idx`,
/// returning `(open_paren, close_paren, is_colon_method)` if present.
fn find_function_params(
    tokens: &[Tok],
    fn_idx: usize,
    meter: &Meter,
) -> Option<(usize, usize, bool)> {
    let mut j = fn_idx.saturating_add(1);
    let mut is_method = false;
    while j < tokens.len() {
        meter.charge(1);
        if meter.out() {
            return None;
        }
        match tokens.get(j).map(|t| &t.kind) {
            Some(TokKind::Ident(_)) | Some(TokKind::Punct('.')) => {
                j = j.saturating_add(1);
            }
            Some(TokKind::Punct(':')) => {
                is_method = true;
                j = j.saturating_add(1);
            }
            Some(TokKind::Punct('<')) => {
                let close = matching_close(tokens, j, '<', '>', meter)?;
                j = close.saturating_add(1);
            }
            Some(TokKind::Punct('(')) => {
                let close = matching_close(tokens, j, '(', ')', meter)?;
                return Some((j, close, is_method));
            }
            _ => return None,
        }
    }
    None
}

fn bind_function_params(
    tokens: &[Tok],
    open_paren: usize,
    close_paren: usize,
    is_method: bool,
    factory_scene_param: Option<&(usize, String)>,
    scene_fn_params: &HashSet<(usize, usize)>,
    scope: &mut Scene3dLexicalScope,
    meter: &Meter,
) {
    if is_method {
        scope.scene_vars.insert("self".to_owned(), false);
        scope.material_vars.insert("self".to_owned(), None);
        scope.fn_vars.insert("self".to_owned(), None);
    }
    let parts = split_top_level_commas(tokens, open_paren.saturating_add(1), close_paren, meter);
    if meter.out() {
        return;
    }
    for (param_idx, (lo, hi)) in parts.into_iter().enumerate() {
        meter.charge(1);
        if meter.out() {
            return;
        }
        let Some(Tok { kind: TokKind::Ident(param_name), .. }) = tokens.get(lo) else {
            continue;
        };
        let is_factory_scene = factory_scene_param
            .is_some_and(|(f_open, f_name)| *f_open == open_paren && f_name == param_name);
        let is_annotated_scene = hi > lo.saturating_add(2)
            && is_punct(tokens.get(lo.saturating_add(1)), ':')
            && is_ident(tokens.get(lo.saturating_add(2)), "Scene3D");
        let is_propagated_scene = scene_fn_params.contains(&(open_paren, param_idx));
        scope.scene_vars.insert(
            param_name.clone(),
            is_factory_scene || is_annotated_scene || is_propagated_scene,
        );
        scope.material_vars.insert(param_name.clone(), None);
        scope.fn_vars.insert(param_name.clone(), None);
    }
}

/// Returns the token slice of the first argument before the first top-level
/// `,` inside `[args_start..args_end)`.
fn first_call_arg<'a>(tokens: &'a [Tok], args_start: usize, args_end: usize, meter: &Meter) -> &'a [Tok] {
    let mut depth = 0usize;
    let mut i = args_start;
    while i < args_end {
        meter.charge(1);
        if meter.out() {
            return &[];
        }
        if let Some(tok) = tokens.get(i) {
            match tok.kind {
                TokKind::Punct('(' | '[' | '{') => depth = depth.saturating_add(1),
                TokKind::Punct(')' | ']' | '}') => depth = depth.saturating_sub(1),
                TokKind::Punct(',') if depth == 0 => {
                    return tokens.get(args_start..i).unwrap_or(&[]);
                }
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    tokens.get(args_start..args_end).unwrap_or(&[])
}

fn scan_scene3d_calls(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    factory_scene_param: Option<(usize, String)>,
    meter: &Meter,
    out: &mut Scene3dAnalysis,
) {
    let problems_before = out.problems.len();
    let mut state = Scene3dHelperState::default();
    let mut changed = run_scene3d_scan_pass(
        source,
        lines,
        tokens,
        factory_scene_param.as_ref(),
        &mut state,
        meter,
        Some(&mut *out),
    );
    if meter.out() {
        return;
    }
    if changed {
        let mut passes = 0usize;
        while changed && passes < MAX_SCENE3D_HELPER_PASSES {
            meter.charge(1);
            if meter.out() {
                return;
            }
            changed = run_scene3d_scan_pass(
                source,
                lines,
                tokens,
                factory_scene_param.as_ref(),
                &mut state,
                meter,
                None,
            );
            if meter.out() {
                return;
            }
            passes = passes.saturating_add(1);
        }
        out.models.clear();
        out.materials.clear();
        out.images.clear();
        out.audio.clear();
        out.emits.clear();
        out.has_haptics = false;
        out.material_sets.clear();
        out.problems.truncate(problems_before);
        let _ = run_scene3d_scan_pass(
            source,
            lines,
            tokens,
            factory_scene_param.as_ref(),
            &mut state,
            meter,
            Some(&mut *out),
        );
    }
}

fn record_forward_fn_assign(
    uninit_locals: &HashSet<(usize, String)>,
    pass_forward_fn: &mut HashMap<(usize, String), Option<usize>>,
    scope_id: usize,
    var_name: &str,
    fn_target: Option<usize>,
) {
    let key = (scope_id, var_name.to_owned());
    if !uninit_locals.contains(&key) {
        return;
    }
    match (pass_forward_fn.get(&key).copied(), fn_target) {
        (None, Some(open_p)) => {
            pass_forward_fn.insert(key, Some(open_p));
        }
        (Some(Some(prev)), Some(open_p)) if prev == open_p => {}
        _ => {
            pass_forward_fn.insert(key, None);
        }
    }
}

fn run_scene3d_scan_pass(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    factory_scene_param: Option<&(usize, String)>,
    state: &mut Scene3dHelperState,
    meter: &Meter,
    mut out: Option<&mut Scene3dAnalysis>,
) -> bool {
    let mut next_scope_id = 1usize;
    let mut scopes: Vec<Scene3dLexicalScope> =
        vec![Scene3dLexicalScope::new(0, Scene3dScopeKind::Root, None)];
    let mut pending_for_vars: Vec<String> = Vec::new();
    let mut uninit_locals: HashSet<(usize, String)> = HashSet::new();
    let mut pass_forward_fn: HashMap<(usize, String), Option<usize>> = HashMap::new();
    let mut pass_returns: HashMap<usize, ReturnMaterial> = HashMap::new();
    let mut changed = false;
    let mut i = 0usize;
    while i < tokens.len() {
        meter.charge(1);
        if meter.out() {
            return false;
        }

        // Maintain nesting depth relative to the innermost lexical scope for inline
        // expressions (table literals, call args, if-expressions).
        match tokens.get(i).map(|t| &t.kind) {
            Some(TokKind::Punct('(' | '[' | '{')) => {
                if let Some(top) = scopes.last_mut() {
                    top.paren_depth = top.paren_depth.saturating_add(1);
                }
                i = i.saturating_add(1);
                continue;
            }
            Some(TokKind::Punct(')' | ']' | '}')) => {
                if let Some(top) = scopes.last_mut() {
                    top.paren_depth = top.paren_depth.saturating_sub(1);
                }
                i = i.saturating_add(1);
                continue;
            }
            _ => {}
        }

        let current_paren_depth = scopes.last().map_or(0, |s| s.paren_depth);

        // Maintain lexical block / function scopes.
        if !is_member_name(tokens, i)
            && let Some(Tok { kind: TokKind::Ident(kw), .. }) = tokens.get(i)
        {
            match kw.as_str() {
                "function" => {
                    if let Some((open_p, close_p, is_method)) = find_function_params(tokens, i, meter) {
                        if meter.out() {
                            return false;
                        }
                        let is_plain_named = !is_method
                            && matches!(
                                tokens.get(i.saturating_add(2)).map(|t| &t.kind),
                                Some(TokKind::Punct('(' | '<'))
                            );
                        if is_plain_named
                            && let Some(Tok { kind: TokKind::Ident(fn_name), .. }) =
                                tokens.get(i.saturating_add(1))
                        {
                            let is_local_fn = i
                                .checked_sub(1)
                                .is_some_and(|p| is_ident(tokens.get(p), "local") && !is_member_name(tokens, p));
                            if is_local_fn {
                                if let Some(top) = scopes.last_mut() {
                                    top.fn_vars.insert(fn_name.clone(), Some(open_p));
                                    top.scene_vars.insert(fn_name.clone(), false);
                                    top.material_vars.insert(fn_name.clone(), None);
                                }
                            } else if let Some(owner_idx) = scopes.iter().rposition(|s| {
                                s.fn_vars.contains_key(fn_name.as_str())
                                    || s.scene_vars.contains_key(fn_name.as_str())
                                    || s.material_vars.contains_key(fn_name.as_str())
                            }) {
                                let is_inner_branch = owner_idx.saturating_add(1) < scopes.len();
                                if let Some(owner) = scopes.get_mut(owner_idx) {
                                    if is_inner_branch {
                                        if owner.fn_vars.get(fn_name.as_str()).copied().flatten() != Some(open_p) {
                                            owner.fn_vars.insert(fn_name.clone(), None);
                                        }
                                        if owner.scene_vars.get(fn_name.as_str()).copied() != Some(false) {
                                            owner.scene_vars.insert(fn_name.clone(), false);
                                        }
                                        if owner.material_vars.get(fn_name.as_str()).and_then(Option::as_deref).is_some() {
                                            owner.material_vars.insert(fn_name.clone(), None);
                                        }
                                    } else {
                                        record_forward_fn_assign(
                                            &uninit_locals,
                                            &mut pass_forward_fn,
                                            owner.id,
                                            fn_name.as_str(),
                                            Some(open_p),
                                        );
                                        owner.fn_vars.insert(fn_name.clone(), Some(open_p));
                                        owner.scene_vars.insert(fn_name.clone(), false);
                                        owner.material_vars.insert(fn_name.clone(), None);
                                    }
                                }
                            } else if let Some(root) = scopes.first_mut() {
                                root.fn_vars.insert(fn_name.clone(), Some(open_p));
                                root.scene_vars.insert(fn_name.clone(), false);
                                root.material_vars.insert(fn_name.clone(), None);
                            }
                        }

                        let scope_id = next_scope_id;
                        next_scope_id = next_scope_id.saturating_add(1);
                        let mut fn_scope =
                            Scene3dLexicalScope::new(scope_id, Scene3dScopeKind::Function, Some(open_p));
                        bind_function_params(
                            tokens,
                            open_p,
                            close_p,
                            is_method,
                            factory_scene_param,
                            &state.scene_fn_params,
                            &mut fn_scope,
                            meter,
                        );
                        if meter.out() {
                            return false;
                        }
                        scopes.push(fn_scope);
                        i = close_p.saturating_add(1);
                        continue;
                    }
                    if meter.out() {
                        return false;
                    }
                }
                "if" if is_statement_if(tokens, i, current_paren_depth) => {
                    let scope_id = next_scope_id;
                    next_scope_id = next_scope_id.saturating_add(1);
                    scopes.push(Scene3dLexicalScope::new(scope_id, Scene3dScopeKind::IfBranch, None));
                    i = i.saturating_add(1);
                    continue;
                }
                "elseif" | "else" if current_paren_depth == 0 => {
                    if let Some(top) = scopes.last_mut()
                        && top.kind == Scene3dScopeKind::IfBranch
                    {
                        top.scene_vars.clear();
                        top.material_vars.clear();
                        top.fn_vars.clear();
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                "for" => {
                    pending_for_vars.clear();
                    let mut j = i.saturating_add(1);
                    while j < tokens.len() {
                        meter.charge(1);
                        if meter.out() {
                            return false;
                        }
                        match tokens.get(j).map(|t| &t.kind) {
                            Some(TokKind::Ident(v)) if v == "in" || v == "do" => break,
                            Some(TokKind::Punct('=')) => break,
                            Some(TokKind::Ident(v)) => {
                                pending_for_vars.push(v.clone());
                                j = j.saturating_add(1);
                                // Skip optional `: Type` annotation on loop variable.
                                if is_punct(tokens.get(j), ':') && !is_method_colon(tokens, j) {
                                    j = j.saturating_add(1);
                                    let mut td = 0usize;
                                    while j < tokens.len() {
                                        meter.charge(1);
                                        if meter.out() {
                                            return false;
                                        }
                                        match tokens.get(j).map(|t| &t.kind) {
                                            Some(TokKind::Punct('(' | '[' | '{' | '<')) => {
                                                td = td.saturating_add(1);
                                            }
                                            Some(TokKind::Punct(')' | ']' | '}' | '>')) => {
                                                td = td.saturating_sub(1);
                                            }
                                            Some(TokKind::Punct(',' | '=')) if td == 0 => break,
                                            Some(TokKind::Ident(w)) if td == 0 && (w == "in" || w == "do") => break,
                                            _ => {}
                                        }
                                        j = j.saturating_add(1);
                                    }
                                }
                            }
                            _ => j = j.saturating_add(1),
                        }
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                "do" => {
                    let scope_id = next_scope_id;
                    next_scope_id = next_scope_id.saturating_add(1);
                    let mut block = Scene3dLexicalScope::new(scope_id, Scene3dScopeKind::Block, None);
                    for v in pending_for_vars.drain(..) {
                        block.scene_vars.insert(v.clone(), false);
                        block.material_vars.insert(v.clone(), None);
                        block.fn_vars.insert(v, None);
                    }
                    scopes.push(block);
                    i = i.saturating_add(1);
                    continue;
                }
                "repeat" => {
                    let scope_id = next_scope_id;
                    next_scope_id = next_scope_id.saturating_add(1);
                    scopes.push(Scene3dLexicalScope::new(scope_id, Scene3dScopeKind::Repeat, None));
                    i = i.saturating_add(1);
                    continue;
                }
                "until" => {
                    if let Some(pos) = scopes.iter().rposition(|s| s.kind == Scene3dScopeKind::Repeat)
                        && pos > 0
                    {
                        scopes.truncate(pos);
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                "end" => {
                    if scopes.len() > 1
                        && scopes.last().is_some_and(|s| s.kind != Scene3dScopeKind::Repeat)
                    {
                        scopes.pop();
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                "return" => {
                    if let Some(fn_open) = scopes.iter().rev().find_map(|s| s.fn_open_paren) {
                        let rhs = i.saturating_add(1);
                        let mat = extract_material_binding_rhs(
                            tokens,
                            rhs,
                            &scopes,
                            &state.fn_return_materials,
                            meter,
                        );
                        if meter.out() {
                            return false;
                        }
                        match mat {
                            Some(path) => match pass_returns.get(&fn_open) {
                                None => {
                                    pass_returns.insert(fn_open, ReturnMaterial::Single(path));
                                }
                                Some(ReturnMaterial::Single(prev)) if *prev == path => {}
                                _ => {
                                    pass_returns.insert(fn_open, ReturnMaterial::Ambiguous);
                                }
                            },
                            None => {
                                pass_returns.insert(fn_open, ReturnMaterial::Ambiguous);
                            }
                        }
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                _ => {}
            }
        }

        // Track `local <ident> [: <type>] [= <rhs>]` inside the current lexical scope.
        if !is_member_name(tokens, i)
            && is_ident(tokens.get(i), "local")
            && let Some(Tok { kind: TokKind::Ident(var_name), .. }) = tokens.get(i.saturating_add(1))
            && var_name != "function"
        {
            let mut j = i.saturating_add(2);
            if is_punct(tokens.get(j), ':') && !is_method_colon(tokens, j) {
                j = j.saturating_add(1);
                let mut depth = 0usize;
                while j < tokens.len() {
                    meter.charge(1);
                    if meter.out() {
                        return false;
                    }
                    match tokens.get(j).map(|t| &t.kind) {
                        Some(TokKind::Punct('(' | '[' | '{' | '<')) => depth = depth.saturating_add(1),
                        Some(TokKind::Punct(')' | ']' | '}' | '>')) => depth = depth.saturating_sub(1),
                        Some(TokKind::Punct('=' | ',' | ';')) if depth == 0 => break,
                        Some(TokKind::Ident(w)) if depth == 0 && is_luau_statement_keyword(w.as_str()) => break,
                        _ => {}
                    }
                    j = j.saturating_add(1);
                }
            }
            let top_id = scopes.last().map_or(0, |s| s.id);
            let has_eq = is_punct(tokens.get(j), '=');
            let is_nil_init = has_eq
                && is_ident(tokens.get(j.saturating_add(1)), "nil")
                && !is_non_alias_continuation(tokens, j.saturating_add(2));
            let (is_scene_alias, mat_path, fn_target) = if has_eq && !is_nil_init {
                let rhs = j.saturating_add(1);
                let alias = extract_scene_alias_rhs(tokens, rhs, &scopes, meter);
                if meter.out() {
                    return false;
                }
                let mat = extract_material_binding_rhs(
                    tokens,
                    rhs,
                    &scopes,
                    &state.fn_return_materials,
                    meter,
                );
                if meter.out() {
                    return false;
                }
                let fn_bind = extract_fn_binding_rhs(tokens, rhs, &scopes, meter);
                if meter.out() {
                    return false;
                }
                (alias, mat, fn_bind)
            } else {
                let key = (top_id, var_name.clone());
                let seeded = state.forward_fn_vars.get(&key).copied();
                uninit_locals.insert(key);
                (false, None, seeded)
            };
            if let Some(top) = scopes.last_mut() {
                top.scene_vars.insert(var_name.clone(), is_scene_alias);
                top.material_vars.insert(var_name.clone(), mat_path);
                top.fn_vars.insert(var_name.clone(), fn_target);
            }
        }

        // Track simple reassignment `<ident> = ...` (outside table keys `{ k = v }`).
        if !is_member_name(tokens, i)
            && let Some(Tok { kind: TokKind::Ident(var_name), .. }) = tokens.get(i)
            && is_punct(tokens.get(i.saturating_add(1)), '=')
            && !is_punct(tokens.get(i.saturating_add(2)), '=')
            && i.checked_sub(1).and_then(|p| tokens.get(p)).is_none_or(|prev| {
                !matches!(prev.kind, TokKind::Punct('{' | ',')) && !is_ident(Some(prev), "local")
            })
        {
            let rhs = i.saturating_add(2);
            let is_scene_alias = extract_scene_alias_rhs(tokens, rhs, &scopes, meter);
            if meter.out() {
                return false;
            }
            let mat_path = extract_material_binding_rhs(
                tokens,
                rhs,
                &scopes,
                &state.fn_return_materials,
                meter,
            );
            if meter.out() {
                return false;
            }
            let fn_target = extract_fn_binding_rhs(tokens, rhs, &scopes, meter);
            if meter.out() {
                return false;
            }
            if let Some(owner_idx) = scopes.iter().rposition(|s| {
                s.scene_vars.contains_key(var_name.as_str())
                    || s.material_vars.contains_key(var_name.as_str())
                    || s.fn_vars.contains_key(var_name.as_str())
            }) {
                let is_inner_branch = owner_idx.saturating_add(1) < scopes.len();
                if let Some(owner) = scopes.get_mut(owner_idx) {
                    if is_inner_branch {
                        // A conditional/loop reassignment to an outer variable may or may not
                        // run; drop any static assumption that differs from its outer value.
                        if owner.scene_vars.get(var_name.as_str()).copied() != Some(is_scene_alias) {
                            owner.scene_vars.insert(var_name.clone(), false);
                        }
                        if owner.material_vars.get(var_name.as_str()).and_then(Option::as_deref)
                            != mat_path.as_deref()
                        {
                            owner.material_vars.insert(var_name.clone(), None);
                        }
                        if owner.fn_vars.get(var_name.as_str()).copied().flatten() != fn_target {
                            owner.fn_vars.insert(var_name.clone(), None);
                        }
                    } else {
                        record_forward_fn_assign(
                            &uninit_locals,
                            &mut pass_forward_fn,
                            owner.id,
                            var_name.as_str(),
                            fn_target,
                        );
                        owner.scene_vars.insert(var_name.clone(), is_scene_alias);
                        owner.material_vars.insert(var_name.clone(), mat_path);
                        owner.fn_vars.insert(var_name.clone(), fn_target);
                    }
                }
            }
        }

        // Propagate known `Scene3D` receivers passed as arguments to tracked local helpers.
        if !is_member_name(tokens, i)
            && let Some(Tok { kind: TokKind::Ident(callee_name), .. }) = tokens.get(i)
            && is_punct(tokens.get(i.saturating_add(1)), '(')
            && !i
                .checked_sub(1)
                .is_some_and(|p| is_ident(tokens.get(p), "function") && !is_member_name(tokens, p))
            && let Some(callee_open) = lookup_fn_var(&scopes, callee_name.as_str())
        {
            let call_open = i.saturating_add(1);
            if let Some(call_close) = matching_close(tokens, call_open, '(', ')', meter) {
                let args =
                    split_top_level_commas(tokens, call_open.saturating_add(1), call_close, meter);
                if meter.out() {
                    return false;
                }
                for (arg_idx, (arg_lo, arg_hi)) in args.into_iter().enumerate() {
                    meter.charge(1);
                    if meter.out() {
                        return false;
                    }
                    if is_scene_arg_expr(tokens, arg_lo, arg_hi, &scopes, meter)
                        && state.scene_fn_params.insert((callee_open, arg_idx))
                    {
                        changed = true;
                    }
                    if meter.out() {
                        return false;
                    }
                }
            } else if meter.out() {
                return false;
            }
        }

        if (is_punct(tokens.get(i), ':') || is_punct(tokens.get(i), '.'))
            && is_ident(tokens.get(i.saturating_add(1)), "haptic")
            && is_known_scene_receiver(tokens, i, &scopes)
        {
            let call_idx = i.saturating_add(2);
            let is_call = match tokens.get(call_idx).map(|t| &t.kind) {
                Some(TokKind::Punct('(')) => !is_method_declaration(tokens, i, meter),
                Some(TokKind::Punct('{') | TokKind::String(_) | TokKind::Interpolated) => true,
                _ => false,
            };
            if meter.out() {
                return false;
            }
            if is_call && let Some(out) = out.as_mut() {
                out.has_haptics = true;
            }
        }

        if is_punct(tokens.get(i), ':')
            && let Some(Tok { kind: TokKind::Ident(method), .. }) = tokens.get(i.saturating_add(1))
        {
            let call_idx = i.saturating_add(2);
            match method.as_str() {
                "model" | "material" | "image" | "audio" if is_known_scene_receiver(tokens, i, &scopes) => {
                    let kind_str: &'static str = match method.as_str() {
                        "model" => "model",
                        "material" => "material",
                        "image" => "image",
                        _ => "audio",
                    };
                    match tokens.get(call_idx) {
                        Some(tok) if is_punct(Some(tok), '(') => {
                            if is_method_declaration(tokens, i, meter) {
                                if meter.out() {
                                    return false;
                                }
                                if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                                    i = close.saturating_add(1);
                                    continue;
                                }
                                if meter.out() {
                                    return false;
                                }
                            }
                            if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                                if let Some(out) = out.as_mut() {
                                    let args = tokens.get(call_idx.saturating_add(1)..close).unwrap_or(&[]);
                                    match args {
                                        [Tok { kind: TokKind::String(path), start, end }] if !path.is_empty() => {
                                            let call = AssetCall {
                                                path: path.clone(),
                                                span: lines.span(source, *start, *end),
                                            };
                                            match kind_str {
                                                "model" => out.models.push(call),
                                                "material" => out.materials.push(call),
                                                "image" => out.images.push(call),
                                                _ => out.audio.push(call),
                                            }
                                        }
                                        [
                                            Tok { kind: TokKind::Ident(recv), .. },
                                            Tok { kind: TokKind::Punct('.'), .. },
                                            Tok { kind: TokKind::Ident(field), .. },
                                        ] if kind_str == "audio"
                                            && recv == "self"
                                            && out
                                                .input_index
                                                .get(field.as_str())
                                                .and_then(|&idx| out.inputs.get(idx))
                                                .is_some_and(|decl| decl.kind == Scene3dInputKind::Audio) =>
                                        {
                                            // Verified static/media audio binding supplied through
                                            // `export type Inputs = { <field>: Input<Audio> }`.
                                            out.audio_input_refs.push(field.clone());
                                        }
                                        _ => {
                                            let span = match (args.first(), args.last()) {
                                                (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                                                _ => {
                                                    let close_end = tokens.get(close).map_or(tok.end, |t| t.end);
                                                    lines.span(source, tok.start, close_end)
                                                }
                                            };
                                            out.problems.push(Scene3dProblem::ComputedAsset { span, kind: kind_str });
                                        }
                                    }
                                }
                                // Continue into the argument list at `(` so nested calls inside
                                // computed asset expressions are still scanned with balanced depth.
                                i = call_idx;
                                continue;
                            }
                            if meter.out() {
                                return false;
                            }
                        }
                        Some(Tok { kind: TokKind::String(path), start, end }) => {
                            if let Some(out) = out.as_mut() {
                                if !path.is_empty() {
                                    let call = AssetCall {
                                        path: path.clone(),
                                        span: lines.span(source, *start, *end),
                                    };
                                    match kind_str {
                                        "model" => out.models.push(call),
                                        "material" => out.materials.push(call),
                                        "image" => out.images.push(call),
                                        _ => out.audio.push(call),
                                    }
                                } else {
                                    out.problems.push(Scene3dProblem::ComputedAsset {
                                        span: lines.span(source, *start, *end),
                                        kind: kind_str,
                                    });
                                }
                            }
                            i = call_idx.saturating_add(1);
                            continue;
                        }
                        Some(Tok { kind: TokKind::Interpolated, start, end }) => {
                            if let Some(out) = out.as_mut() {
                                out.problems.push(Scene3dProblem::ComputedAsset {
                                    span: lines.span(source, *start, *end),
                                    kind: kind_str,
                                });
                            }
                            i = call_idx.saturating_add(1);
                            continue;
                        }
                        _ => {}
                    }
                }
                "emit" if is_known_scene_receiver(tokens, i, &scopes) => match tokens.get(call_idx) {
                    Some(tok) if is_punct(Some(tok), '(') => {
                        if is_method_declaration(tokens, i, meter) {
                            if meter.out() {
                                return false;
                            }
                            if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                                i = close.saturating_add(1);
                                continue;
                            }
                            if meter.out() {
                                return false;
                            }
                        }
                        if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                            if let Some(out) = out.as_mut() {
                                let first = first_call_arg(tokens, call_idx.saturating_add(1), close, meter);
                                if meter.out() {
                                    return false;
                                }
                                match first {
                                    [Tok { kind: TokKind::String(event), start, end }] if !event.is_empty() => {
                                        out.emits.push(EmitCall {
                                            event: event.clone(),
                                            span: lines.span(source, *start, *end),
                                        });
                                    }
                                    _ => {
                                        let span = match (first.first(), first.last()) {
                                            (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                                            _ => {
                                                let close_end = tokens.get(close).map_or(tok.end, |t| t.end);
                                                lines.span(source, tok.start, close_end)
                                            }
                                        };
                                        out.problems.push(Scene3dProblem::ComputedEmit { span });
                                    }
                                }
                            }
                            // Continue into the call's argument list at `(` so nested asset,
                            // emit, and helper calls inside the payload expression are scanned.
                            i = call_idx;
                            continue;
                        }
                        if meter.out() {
                            return false;
                        }
                    }
                    Some(Tok { kind: TokKind::String(event), start, end }) => {
                        if let Some(out) = out.as_mut() {
                            if !event.is_empty() {
                                out.emits.push(EmitCall {
                                    event: event.clone(),
                                    span: lines.span(source, *start, *end),
                                });
                            } else {
                                out.problems.push(Scene3dProblem::ComputedEmit {
                                    span: lines.span(source, *start, *end),
                                });
                            }
                        }
                        i = call_idx.saturating_add(1);
                        continue;
                    }
                    Some(Tok { kind: TokKind::Interpolated, start, end }) => {
                        if let Some(out) = out.as_mut() {
                            out.problems.push(Scene3dProblem::ComputedEmit {
                                span: lines.span(source, *start, *end),
                            });
                        }
                        i = call_idx.saturating_add(1);
                        continue;
                    }
                    _ => {}
                },
                "set" => {
                    if let Some(recv_idx) = i.checked_sub(1)
                        && !is_member_name(tokens, recv_idx)
                        && let Some(Tok { kind: TokKind::Ident(recv), .. }) = tokens.get(recv_idx)
                        && let Some(material_path) = lookup_material_var(&scopes, recv.as_str())
                        && is_punct(tokens.get(call_idx), '(')
                        && !is_method_declaration(tokens, i, meter)
                    {
                        if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                            if let Some(out) = out.as_mut() {
                                let first = first_call_arg(tokens, call_idx.saturating_add(1), close, meter);
                                if meter.out() {
                                    return false;
                                }
                                if let [Tok { kind: TokKind::String(uniform_name), start, end }] = first
                                    && !uniform_name.is_empty()
                                {
                                    out.material_sets.push(MaterialSetCall {
                                        material_path: material_path.to_owned(),
                                        uniform_name: uniform_name.clone(),
                                        span: lines.span(source, *start, *end),
                                    });
                                }
                            }
                            // Continue into `(` so nested asset/helper calls in the value expression are scanned.
                            i = call_idx;
                            continue;
                        }
                        if meter.out() {
                            return false;
                        }
                    }
                }
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }

    let mut next_return_materials: HashMap<usize, String> = HashMap::new();
    for (fn_open, ret) in pass_returns {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        if let ReturnMaterial::Single(path) = ret {
            next_return_materials.insert(fn_open, path);
        }
    }
    if next_return_materials != state.fn_return_materials {
        state.fn_return_materials = next_return_materials;
        changed = true;
    }

    let mut next_forward_fn: HashMap<(usize, String), usize> = HashMap::new();
    for (key, target) in pass_forward_fn {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        if let Some(open_p) = target {
            next_forward_fn.insert(key, open_p);
        }
    }
    if next_forward_fn != state.forward_fn_vars {
        state.forward_fn_vars = next_forward_fn;
        changed = true;
    }

    changed
}

fn find_field_end(body: &[Tok], start: usize, meter: &Meter) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while let Some(tok) = body.get(i) {
        meter.charge(1);
        if meter.out() {
            return body.len();
        }
        match tok.kind {
            TokKind::Punct('(' | '[' | '{' | '<') => depth = depth.saturating_add(1),
            TokKind::Punct(')' | ']' | '}' | '>') => depth = depth.saturating_sub(1),
            TokKind::Punct(',' | ';') if depth == 0 => return i,
            _ => {}
        }
        i = i.saturating_add(1);
    }
    body.len()
}

/// Whether `:` at `colon_idx` is part of a Luau method declaration
/// (`function Foo:shader(...)` or `function a.b.c:shader(...)`).
fn is_method_declaration(tokens: &[Tok], colon_idx: usize, meter: &Meter) -> bool {
    let Some(mut cur) = colon_idx.checked_sub(1) else {
        return false;
    };
    // Must have an identifier immediately before `:`.
    if !matches!(tokens.get(cur).map(|t| &t.kind), Some(TokKind::Ident(_))) {
        return false;
    }
    loop {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let Some(prev) = cur.checked_sub(1) else {
            return false;
        };
        if is_punct(tokens.get(prev), '.') {
            let Some(before_dot) = prev.checked_sub(1) else {
                return false;
            };
            if !matches!(tokens.get(before_dot).map(|t| &t.kind), Some(TokKind::Ident(_))) {
                return false;
            }
            cur = before_dot;
            continue;
        }
        return is_ident(tokens.get(prev), "function") && !is_member_name(tokens, prev);
    }
}

fn scan_shaders(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    meter: &Meter,
    out: &mut ScriptAnalysis,
) {
    let mut i = 0usize;
    while i < tokens.len() {
        meter.charge(1);
        if meter.out() {
            return;
        }
        if is_punct(tokens.get(i), ':') && is_ident(tokens.get(i.saturating_add(1)), "shader") {
            let call_idx = i.saturating_add(2);
            match tokens.get(call_idx) {
                Some(tok) if is_punct(Some(tok), '(') => {
                    if is_method_declaration(tokens, i, meter) {
                        if meter.out() {
                            return;
                        }
                        if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                            i = close.saturating_add(1);
                            continue;
                        }
                        if meter.out() {
                            return;
                        }
                    }
                    if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                        let args = tokens.get(call_idx.saturating_add(1)..close).unwrap_or(&[]);
                        match args {
                            [Tok { kind: TokKind::String(path), start, end }] if !path.is_empty() => {
                                out.shaders.push(ShaderCall {
                                    path: path.clone(),
                                    span: lines.span(source, *start, *end),
                                });
                            }
                            _ => {
                                let span = match (args.first(), args.last()) {
                                    (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                                    _ => {
                                        let close_end = tokens.get(close).map_or(tok.end, |t| t.end);
                                        lines.span(source, tok.start, close_end)
                                    }
                                };
                                out.problems.push(ScriptProblem::ComputedShader { span });
                            }
                        }
                        i = close.saturating_add(1);
                        continue;
                    }
                    if meter.out() {
                        return;
                    }
                }
                Some(Tok { kind: TokKind::String(path), start, end }) if !path.is_empty() => {
                    out.shaders.push(ShaderCall {
                        path: path.clone(),
                        span: lines.span(source, *start, *end),
                    });
                    i = call_idx.saturating_add(1);
                    continue;
                }
                Some(Tok { kind: TokKind::Interpolated, start, end }) => {
                    out.problems.push(ScriptProblem::ComputedShader {
                        span: lines.span(source, *start, *end),
                    });
                    i = call_idx.saturating_add(1);
                    continue;
                }
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CanvasCtxBinding {
    Context,
    NodeSelf,
    Uninit,
    Other,
}

struct CanvasLexicalScope {
    id: usize,
    kind: Scene3dScopeKind,
    is_factory: bool,
    in_return_table: bool,
    paren_depth: usize,
    ctx_vars: HashMap<String, CanvasCtxBinding>,
    /// Lexical function bindings (`name -> Some(open_paren_token_idx)` for a
    /// plain named function definition in this scope, `None` when shadowed by a
    /// non-function local/parameter).
    fn_vars: HashMap<String, Option<usize>>,
}

impl CanvasLexicalScope {
    fn new(id: usize, kind: Scene3dScopeKind) -> Self {
        Self {
            id,
            kind,
            is_factory: false,
            in_return_table: false,
            paren_depth: 0,
            ctx_vars: HashMap::new(),
            fn_vars: HashMap::new(),
        }
    }
}

fn lookup_canvas_fn_var(
    scopes: &[CanvasLexicalScope],
    name: &str,
    meter: &Meter,
) -> Option<usize> {
    for scope in scopes.iter().rev() {
        meter.charge(1);
        if meter.out() {
            return None;
        }
        if let Some(&binding) = scope.fn_vars.get(name) {
            return binding;
        }
    }
    None
}

fn lookup_canvas_binding(
    scopes: &[CanvasLexicalScope],
    name: &str,
    meter: &Meter,
) -> Option<CanvasCtxBinding> {
    for scope in scopes.iter().rev() {
        meter.charge(1);
        if meter.out() {
            return None;
        }
        if let Some(&binding) = scope.ctx_vars.get(name) {
            return Some(binding);
        }
    }
    None
}

fn lookup_canvas_ctx_var(scopes: &[CanvasLexicalScope], name: &str, meter: &Meter) -> bool {
    lookup_canvas_binding(scopes, name, meter) == Some(CanvasCtxBinding::Context)
}

fn lookup_canvas_node_self_var(scopes: &[CanvasLexicalScope], name: &str, meter: &Meter) -> bool {
    lookup_canvas_binding(scopes, name, meter) == Some(CanvasCtxBinding::NodeSelf)
}

fn is_self_ctx_field_at_end(
    tokens: &[Tok],
    end_idx: usize,
    scopes: &[CanvasLexicalScope],
    promoted_self_ctx_fields: &HashSet<String>,
    meter: &Meter,
) -> bool {
    let Some(dot_idx) = end_idx.checked_sub(1) else {
        return false;
    };
    let Some(base_idx) = end_idx.checked_sub(2) else {
        return false;
    };
    let Some(Tok { kind: TokKind::Ident(field), .. }) = tokens.get(end_idx) else {
        return false;
    };
    let Some(Tok { kind: TokKind::Ident(base), .. }) = tokens.get(base_idx) else {
        return false;
    };
    is_punct(tokens.get(dot_idx), '.')
        && !is_member_name(tokens, base_idx)
        && promoted_self_ctx_fields.contains(field.as_str())
        && lookup_canvas_node_self_var(scopes, base.as_str(), meter)
}

fn is_self_ctx_field_at_start(
    tokens: &[Tok],
    start_idx: usize,
    scopes: &[CanvasLexicalScope],
    promoted_self_ctx_fields: &HashSet<String>,
    meter: &Meter,
) -> bool {
    let Some(Tok { kind: TokKind::Ident(base), .. }) = tokens.get(start_idx) else {
        return false;
    };
    let Some(Tok { kind: TokKind::Ident(field), .. }) = tokens.get(start_idx.saturating_add(2))
    else {
        return false;
    };
    !is_member_name(tokens, start_idx)
        && is_punct(tokens.get(start_idx.saturating_add(1)), '.')
        && promoted_self_ctx_fields.contains(field.as_str())
        && lookup_canvas_node_self_var(scopes, base.as_str(), meter)
}

fn is_known_canvas_ctx_receiver(
    tokens: &[Tok],
    colon_idx: usize,
    scopes: &[CanvasLexicalScope],
    promoted_self_ctx_fields: &HashSet<String>,
    meter: &Meter,
) -> bool {
    let Some(recv_idx) = colon_idx.checked_sub(1) else {
        return false;
    };
    if is_self_ctx_field_at_end(tokens, recv_idx, scopes, promoted_self_ctx_fields, meter) {
        return true;
    }
    if meter.out() {
        return false;
    }
    if is_member_name(tokens, recv_idx) {
        return false;
    }
    let Some(Tok { kind: TokKind::Ident(recv), .. }) = tokens.get(recv_idx) else {
        return false;
    };
    lookup_canvas_ctx_var(scopes, recv.as_str(), meter)
}

fn extract_canvas_ctx_alias_rhs(
    tokens: &[Tok],
    mut rhs_idx: usize,
    scopes: &[CanvasLexicalScope],
    promoted_self_ctx_fields: &HashSet<String>,
    meter: &Meter,
) -> bool {
    let mut end_limit: Option<usize> = None;
    while is_punct(tokens.get(rhs_idx), '(') {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let Some(close) = matching_close(tokens, rhs_idx, '(', ')', meter) else {
            return false;
        };
        if let Some(prev_limit) = end_limit
            && close != prev_limit.saturating_sub(1)
        {
            return false;
        }
        rhs_idx = rhs_idx.saturating_add(1);
        end_limit = Some(close);
    }
    let after = if is_self_ctx_field_at_start(
        tokens,
        rhs_idx,
        scopes,
        promoted_self_ctx_fields,
        meter,
    ) {
        rhs_idx.saturating_add(3)
    } else if let Some(Tok { kind: TokKind::Ident(ident), .. }) = tokens.get(rhs_idx)
        && lookup_canvas_ctx_var(scopes, ident.as_str(), meter)
    {
        rhs_idx.saturating_add(1)
    } else {
        return false;
    };
    if meter.out() {
        return false;
    }
    if let Some(limit) = end_limit {
        let inside_ok = after == limit
            || (limit >= after.saturating_add(2)
                && is_punct(tokens.get(after), ':')
                && is_punct(tokens.get(after.saturating_add(1)), ':'));
        if !inside_ok {
            return false;
        }
        return !is_non_alias_continuation(tokens, limit.saturating_add(1));
    }
    !is_non_alias_continuation(tokens, after)
}

/// Skip an optional `: ReturnType` annotation immediately following a function's `)`.
fn skip_fn_return_type(tokens: &[Tok], mut idx: usize, meter: &Meter) -> usize {
    if !is_punct(tokens.get(idx), ':') || is_method_colon(tokens, idx) {
        return idx;
    }
    idx = idx.saturating_add(1);
    let mut depth = 0usize;
    let mut atom_done = false;
    while let Some(tok) = tokens.get(idx) {
        meter.charge(1);
        if meter.out() {
            return idx;
        }
        if depth == 0 {
            match &tok.kind {
                TokKind::Ident(word) if is_luau_statement_keyword(word.as_str()) => break,
                TokKind::Ident(_) if atom_done => break,
                TokKind::Punct(';' | ',' | ')' | '}' | ']') => break,
                _ => {}
            }
        }
        match &tok.kind {
            TokKind::Punct('<' | '(' | '{' | '[') => {
                depth = depth.saturating_add(1);
                atom_done = false;
            }
            TokKind::Punct('>' | ')' | '}' | ']') => {
                if depth > 0 {
                    depth = depth.saturating_sub(1);
                    atom_done = depth == 0;
                } else {
                    break;
                }
            }
            TokKind::Punct('.' | ':') | TokKind::Arrow => {
                atom_done = false;
            }
            TokKind::Other => {
                atom_done = false;
            }
            TokKind::Ident(_) | TokKind::String(_) | TokKind::Number | TokKind::Varargs => {
                if depth == 0 {
                    atom_done = true;
                }
            }
            _ if depth == 0 => break,
            _ => {}
        }
        idx = idx.saturating_add(1);
    }
    idx
}

/// Returns the field name for a lifecycle callback `<field> = function(self, ...)`
/// directly inside the factory function's `return { ... }` table (avoiding false
/// positives on unrelated helper tables like `local Pool = { init = function(...) end }`
/// or nested sub-tables).
fn node_return_table_field_fn_name<'a>(
    tokens: &'a [Tok],
    fn_idx: usize,
    is_method: bool,
    scopes: &[CanvasLexicalScope],
) -> Option<&'a str> {
    if is_method {
        return None;
    }
    if !scopes
        .last()
        .is_some_and(|s| s.is_factory && s.in_return_table && s.paren_depth == 1)
    {
        return None;
    }
    let eq_idx = fn_idx.checked_sub(1)?;
    let key_idx = eq_idx.checked_sub(1)?;
    if !is_punct(tokens.get(eq_idx), '=') || is_member_name(tokens, key_idx) {
        return None;
    }
    let prev_ok = key_idx
        .checked_sub(1)
        .and_then(|p| tokens.get(p))
        .is_some_and(|prev| matches!(prev.kind, TokKind::Punct('{' | ',' | ';')));
    if !prev_ok {
        return None;
    }
    match tokens.get(key_idx) {
        Some(Tok { kind: TokKind::Ident(name), .. }) => Some(name.as_str()),
        _ => None,
    }
}

/// Returns `(name, is_local_decl)` for a plain named function definition
/// (`local function f(...)`, `function f(...)`, `local f = function(...)`, or
/// statement `f = function(...)`), excluding method definitions (`Pool:f`),
/// dotted definitions (`Pool.f`), and table-literal fields (`{ f = function(...) }`).
fn named_plain_fn_def<'a>(
    tokens: &'a [Tok],
    fn_idx: usize,
    is_method: bool,
) -> Option<(&'a str, bool)> {
    if is_method {
        return None;
    }
    if let Some(Tok { kind: TokKind::Ident(name), .. }) = tokens.get(fn_idx.saturating_add(1))
        && is_punct(tokens.get(fn_idx.saturating_add(2)), '(')
    {
        let is_local = fn_idx
            .checked_sub(1)
            .and_then(|p| tokens.get(p))
            .is_some_and(|prev| is_ident(Some(prev), "local"));
        return Some((name.as_str(), is_local));
    }
    let eq_idx = fn_idx.checked_sub(1)?;
    let name_idx = eq_idx.checked_sub(1)?;
    if !is_punct(tokens.get(eq_idx), '=') || is_member_name(tokens, name_idx) {
        return None;
    }
    let prev_before_name = name_idx.checked_sub(1).and_then(|p| tokens.get(p));
    let is_table_field = prev_before_name
        .is_some_and(|prev| matches!(prev.kind, TokKind::Punct('{' | ',' | ';')));
    if is_table_field {
        return None;
    }
    let is_local = prev_before_name.is_some_and(|prev| is_ident(Some(prev), "local"));
    match tokens.get(name_idx) {
        Some(Tok { kind: TokKind::Ident(name), .. }) => Some((name.as_str(), is_local)),
        _ => None,
    }
}

fn scan_canvas_emits(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    factory_info: Option<(usize, Option<String>)>,
    meter: &Meter,
    out: &mut ScriptAnalysis,
) {
    let problems_before = out.problems.len();
    let mut promoted_ctx_locals: HashSet<(usize, String)> = HashSet::new();
    let mut promoted_self_ctx_fields: HashSet<String> = HashSet::new();
    // Keyed by exact function `open_p` token index (never bare identifier name)
    // so unrelated helper-factory functions sharing a name like `init` cannot
    // collide with callbacks bound in the returned Canvas node table.
    let mut promoted_node_callback_fns: HashMap<usize, bool> = HashMap::new();
    let mut promoted = run_canvas_emit_scan_pass(
        source,
        lines,
        tokens,
        factory_info.as_ref(),
        &mut promoted_ctx_locals,
        &mut promoted_self_ctx_fields,
        &mut promoted_node_callback_fns,
        meter,
        Some(&mut *out),
    );
    if meter.out() {
        return;
    }
    for _ in 0..3 {
        if !promoted {
            break;
        }
        // Re-scan so callbacks declared before `init` (including named helper
        // callbacks bound in the returned node table like `advance = advance`)
        // see outer locals and `self.<field>` bindings assigned from `Context`.
        out.emits.clear();
        out.has_haptics = false;
        out.problems.truncate(problems_before);
        promoted = run_canvas_emit_scan_pass(
            source,
            lines,
            tokens,
            factory_info.as_ref(),
            &mut promoted_ctx_locals,
            &mut promoted_self_ctx_fields,
            &mut promoted_node_callback_fns,
            meter,
            Some(&mut *out),
        );
        if meter.out() {
            return;
        }
    }
}

fn run_canvas_emit_scan_pass(
    source: &str,
    lines: &LineIndex,
    tokens: &[Tok],
    factory_info: Option<&(usize, Option<String>)>,
    promoted_ctx_locals: &mut HashSet<(usize, String)>,
    promoted_self_ctx_fields: &mut HashSet<String>,
    promoted_node_callback_fns: &mut HashMap<usize, bool>,
    meter: &Meter,
    mut out: Option<&mut ScriptAnalysis>,
) -> bool {
    let mut scopes: Vec<CanvasLexicalScope> = vec![CanvasLexicalScope::new(0, Scene3dScopeKind::Root)];
    let mut next_scope_id = 1usize;
    let mut pending_for_vars: Vec<String> = Vec::new();
    let mut promoted_any = false;
    let mut just_ended_fn_header = false;
    let mut i = 0usize;

    while i < tokens.len() {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let Some(tok) = tokens.get(i) else { break };
        let after_fn_header = just_ended_fn_header;
        just_ended_fn_header = false;

        match &tok.kind {
            TokKind::Punct('(' | '[' | '{') => {
                if let Some(top) = scopes.last_mut() {
                    if matches!(tok.kind, TokKind::Punct('{'))
                        && top.is_factory
                        && top.paren_depth == 0
                        && i.checked_sub(1)
                            .and_then(|p| tokens.get(p))
                            .is_some_and(|prev| is_ident(Some(prev), "return") && !is_member_name(tokens, i.saturating_sub(1)))
                    {
                        top.in_return_table = true;
                    }
                    top.paren_depth = top.paren_depth.saturating_add(1);
                }
                i = i.saturating_add(1);
                continue;
            }
            TokKind::Punct(')' | ']' | '}') => {
                if let Some(top) = scopes.last_mut() {
                    top.paren_depth = top.paren_depth.saturating_sub(1);
                    if top.paren_depth == 0 {
                        top.in_return_table = false;
                    }
                }
                i = i.saturating_add(1);
                continue;
            }
            _ => {}
        }

        let current_paren_depth = scopes.last().map_or(0, |s| s.paren_depth);

        if !is_member_name(tokens, i)
            && let TokKind::Ident(word) = &tok.kind
        {
            match word.as_str() {
                "function" => {
                    if let Some((open_p, close_p, is_method)) = find_function_params(tokens, i, meter) {
                        let scope_id = next_scope_id;
                        next_scope_id = next_scope_id.saturating_add(1);
                        let mut fn_scope = CanvasLexicalScope::new(scope_id, Scene3dScopeKind::Function);
                        let is_factory_fn = factory_info.is_some_and(|(f_open, _)| *f_open == open_p);
                        fn_scope.is_factory = is_factory_fn;
                        if is_method {
                            fn_scope.ctx_vars.insert("self".to_owned(), CanvasCtxBinding::Other);
                            fn_scope.fn_vars.insert("self".to_owned(), None);
                        }
                        let node_field_fn =
                            node_return_table_field_fn_name(tokens, i, is_method, &scopes);
                        if node_field_fn.is_none()
                            && let Some((fn_name, is_local_decl)) =
                                named_plain_fn_def(tokens, i, is_method)
                        {
                            if is_local_decl {
                                if let Some(top) = scopes.last_mut() {
                                    top.fn_vars.insert(fn_name.to_owned(), Some(open_p));
                                }
                            } else {
                                let mut bound_existing = false;
                                for s in scopes.iter_mut().rev() {
                                    meter.charge(1);
                                    if meter.out() {
                                        return false;
                                    }
                                    if s.fn_vars.contains_key(fn_name)
                                        || s.ctx_vars.contains_key(fn_name)
                                    {
                                        s.fn_vars.insert(fn_name.to_owned(), Some(open_p));
                                        bound_existing = true;
                                        break;
                                    }
                                }
                                if !bound_existing && let Some(root) = scopes.first_mut() {
                                    root.fn_vars.insert(fn_name.to_owned(), Some(open_p));
                                }
                            }
                        }
                        let named_cb_init = if node_field_fn.is_none() {
                            promoted_node_callback_fns.get(&open_p).copied()
                        } else {
                            None
                        };
                        let is_init = node_field_fn == Some("init") || named_cb_init == Some(true);
                        let is_node_callback = node_field_fn.is_some() || named_cb_init.is_some();
                        let parts = split_top_level_commas(tokens, open_p.saturating_add(1), close_p, meter);
                        if meter.out() {
                            return false;
                        }
                        for (param_idx, (lo, hi)) in parts.into_iter().enumerate() {
                            meter.charge(1);
                            if meter.out() {
                                return false;
                            }
                            let Some(Tok { kind: TokKind::Ident(param_name), .. }) = tokens.get(lo) else {
                                continue;
                            };
                            let is_factory_ctx = factory_info.is_some_and(|(f_open, f_name)| {
                                *f_open == open_p && f_name.as_deref() == Some(param_name.as_str())
                            });
                            let is_annotated_ctx = hi > lo.saturating_add(2)
                                && is_punct(tokens.get(lo.saturating_add(1)), ':')
                                && is_ident(tokens.get(lo.saturating_add(2)), "Context");
                            let is_init_ctx = is_init && param_idx == 1;
                            let binding = if is_factory_ctx || is_annotated_ctx || is_init_ctx {
                                CanvasCtxBinding::Context
                            } else if is_node_callback && param_idx == 0 {
                                CanvasCtxBinding::NodeSelf
                            } else {
                                CanvasCtxBinding::Other
                            };
                            fn_scope.ctx_vars.insert(param_name.clone(), binding);
                            fn_scope.fn_vars.insert(param_name.clone(), None);
                        }
                        scopes.push(fn_scope);
                        i = skip_fn_return_type(tokens, close_p.saturating_add(1), meter);
                        if meter.out() {
                            return false;
                        }
                        just_ended_fn_header = true;
                        continue;
                    }
                    if meter.out() {
                        return false;
                    }
                }
                "if" if after_fn_header || is_statement_if(tokens, i, current_paren_depth) => {
                    let scope_id = next_scope_id;
                    next_scope_id = next_scope_id.saturating_add(1);
                    scopes.push(CanvasLexicalScope::new(scope_id, Scene3dScopeKind::IfBranch));
                    i = i.saturating_add(1);
                    continue;
                }
                "elseif" | "else" if current_paren_depth == 0 => {
                    if let Some(top) = scopes.last_mut()
                        && top.kind == Scene3dScopeKind::IfBranch
                    {
                        top.ctx_vars.clear();
                        top.fn_vars.clear();
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                "for" => {
                    pending_for_vars.clear();
                    let mut j = i.saturating_add(1);
                    while j < tokens.len() {
                        meter.charge(1);
                        if meter.out() {
                            return false;
                        }
                        match tokens.get(j).map(|t| &t.kind) {
                            Some(TokKind::Ident(v)) if v == "in" || v == "do" => break,
                            Some(TokKind::Punct('=')) => break,
                            Some(TokKind::Ident(v)) => {
                                pending_for_vars.push(v.clone());
                                j = j.saturating_add(1);
                            }
                            _ => j = j.saturating_add(1),
                        }
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                "do" => {
                    let scope_id = next_scope_id;
                    next_scope_id = next_scope_id.saturating_add(1);
                    let mut block = CanvasLexicalScope::new(scope_id, Scene3dScopeKind::Block);
                    for v in pending_for_vars.drain(..) {
                        block.ctx_vars.insert(v.clone(), CanvasCtxBinding::Other);
                        block.fn_vars.insert(v, None);
                    }
                    scopes.push(block);
                    i = i.saturating_add(1);
                    continue;
                }
                "repeat" => {
                    let scope_id = next_scope_id;
                    next_scope_id = next_scope_id.saturating_add(1);
                    scopes.push(CanvasLexicalScope::new(scope_id, Scene3dScopeKind::Repeat));
                    i = i.saturating_add(1);
                    continue;
                }
                "until" => {
                    if let Some(pos) = scopes.iter().rposition(|s| s.kind == Scene3dScopeKind::Repeat)
                        && pos > 0
                    {
                        scopes.truncate(pos);
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                "end" => {
                    if scopes.len() > 1
                        && scopes.last().is_some_and(|s| s.kind != Scene3dScopeKind::Repeat)
                    {
                        scopes.pop();
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                _ => {}
            }
        }

        // Track `local <ident> [: <type>], ... [= <rhs>, ...]`
        if !is_member_name(tokens, i)
            && is_ident(tokens.get(i), "local")
            && let Some(Tok { kind: TokKind::Ident(first_name), .. }) = tokens.get(i.saturating_add(1))
            && first_name != "function"
        {
            let mut lhs: Vec<(String, bool)> = Vec::new();
            let mut j = i.saturating_add(1);
            loop {
                meter.charge(1);
                if meter.out() {
                    return false;
                }
                let Some(Tok { kind: TokKind::Ident(var_name), .. }) = tokens.get(j) else {
                    break;
                };
                let mut is_annotated_ctx = false;
                j = j.saturating_add(1);
                if is_punct(tokens.get(j), ':') && !is_method_colon(tokens, j) {
                    if is_ident(tokens.get(j.saturating_add(1)), "Context") {
                        is_annotated_ctx = true;
                    }
                    j = j.saturating_add(1);
                    let mut depth = 0usize;
                    while j < tokens.len() {
                        meter.charge(1);
                        if meter.out() {
                            return false;
                        }
                        match tokens.get(j).map(|t| &t.kind) {
                            Some(TokKind::Punct('(' | '[' | '{' | '<')) => depth = depth.saturating_add(1),
                            Some(TokKind::Punct(')' | ']' | '}' | '>')) => depth = depth.saturating_sub(1),
                            Some(TokKind::Punct('=' | ',' | ';')) if depth == 0 => break,
                            Some(TokKind::Ident(w)) if depth == 0 && is_luau_statement_keyword(w.as_str()) => break,
                            _ => {}
                        }
                        j = j.saturating_add(1);
                    }
                }
                lhs.push((var_name.clone(), is_annotated_ctx));
                if is_punct(tokens.get(j), ',') {
                    j = j.saturating_add(1);
                    continue;
                }
                break;
            }
            let mut rhs_starts: Vec<usize> = Vec::new();
            if is_punct(tokens.get(j), '=') && !lhs.is_empty() {
                let mut k = j.saturating_add(1);
                if k < tokens.len() {
                    rhs_starts.push(k);
                }
                let mut depth = 0usize;
                while k < tokens.len() && rhs_starts.len() < lhs.len() {
                    meter.charge(1);
                    if meter.out() {
                        return false;
                    }
                    match tokens.get(k).map(|t| &t.kind) {
                        Some(TokKind::Punct('(' | '[' | '{')) => depth = depth.saturating_add(1),
                        Some(TokKind::Punct(')' | ']' | '}')) => depth = depth.saturating_sub(1),
                        Some(TokKind::Punct(',')) if depth == 0 => {
                            let next = k.saturating_add(1);
                            if next < tokens.len() {
                                rhs_starts.push(next);
                            }
                        }
                        Some(TokKind::Punct(';')) if depth == 0 => break,
                        Some(TokKind::Ident(w))
                            if depth == 0
                                && !is_member_name(tokens, k)
                                && matches!(
                                    w.as_str(),
                                    "local"
                                        | "return"
                                        | "for"
                                        | "while"
                                        | "repeat"
                                        | "until"
                                        | "end"
                                        | "elseif"
                                        | "else"
                                        | "do"
                                        | "break"
                                        | "continue"
                                ) =>
                        {
                            break;
                        }
                        _ => {}
                    }
                    k = k.saturating_add(1);
                }
            }
            let top_id = scopes.last().map_or(0, |s| s.id);
            let mut resolved: Vec<(String, CanvasCtxBinding)> = Vec::with_capacity(lhs.len());
            for (idx, (var_name, is_annotated_ctx)) in lhs.into_iter().enumerate() {
                let binding = if is_annotated_ctx {
                    CanvasCtxBinding::Context
                } else if let Some(&rhs) = rhs_starts.get(idx) {
                    let is_nil_init = is_ident(tokens.get(rhs), "nil")
                        && !is_non_alias_continuation(tokens, rhs.saturating_add(1));
                    if is_nil_init {
                        if promoted_ctx_locals.contains(&(top_id, var_name.clone())) {
                            CanvasCtxBinding::Context
                        } else {
                            CanvasCtxBinding::Uninit
                        }
                    } else {
                        let alias = extract_canvas_ctx_alias_rhs(
                            tokens,
                            rhs,
                            &scopes,
                            promoted_self_ctx_fields,
                            meter,
                        );
                        if meter.out() {
                            return false;
                        }
                        if alias {
                            CanvasCtxBinding::Context
                        } else {
                            CanvasCtxBinding::Other
                        }
                    }
                } else if promoted_ctx_locals.contains(&(top_id, var_name.clone())) {
                    CanvasCtxBinding::Context
                } else {
                    CanvasCtxBinding::Uninit
                };
                resolved.push((var_name, binding));
            }
            if let Some(top) = scopes.last_mut() {
                for (var_name, binding) in resolved {
                    top.fn_vars.insert(var_name.clone(), None);
                    top.ctx_vars.insert(var_name, binding);
                }
            }
        }

        // Track `<node_self>.<field> = <known_ctx>` assignments strictly on the
        // Canvas node receiver (never arbitrary helper classes like `Pool:update`).
        if !is_member_name(tokens, i)
            && let Some(Tok { kind: TokKind::Ident(base_name), .. }) = tokens.get(i)
            && is_punct(tokens.get(i.saturating_add(1)), '.')
            && let Some(Tok { kind: TokKind::Ident(field_name), .. }) =
                tokens.get(i.saturating_add(2))
            && is_punct(tokens.get(i.saturating_add(3)), '=')
            && !is_punct(tokens.get(i.saturating_add(4)), '=')
            && lookup_canvas_node_self_var(&scopes, base_name.as_str(), meter)
        {
            let rhs = i.saturating_add(4);
            let is_ctx_alias = extract_canvas_ctx_alias_rhs(
                tokens,
                rhs,
                &scopes,
                promoted_self_ctx_fields,
                meter,
            );
            if meter.out() {
                return false;
            }
            if is_ctx_alias && promoted_self_ctx_fields.insert(field_name.clone()) {
                promoted_any = true;
            }
        }

        // Track `<field> = <known_ctx>` initialized directly inside the factory's `return { ... }` table.
        if scopes
            .last()
            .is_some_and(|s| s.is_factory && s.in_return_table && s.paren_depth == 1)
            && !is_member_name(tokens, i)
            && let Some(Tok { kind: TokKind::Ident(field_name), .. }) = tokens.get(i)
            && is_punct(tokens.get(i.saturating_add(1)), '=')
            && !is_punct(tokens.get(i.saturating_add(2)), '=')
            && i.checked_sub(1)
                .and_then(|p| tokens.get(p))
                .is_some_and(|prev| matches!(prev.kind, TokKind::Punct('{' | ',' | ';')))
        {
            let rhs = i.saturating_add(2);
            let is_ctx_alias = extract_canvas_ctx_alias_rhs(
                tokens,
                rhs,
                &scopes,
                promoted_self_ctx_fields,
                meter,
            );
            if meter.out() {
                return false;
            }
            if is_ctx_alias {
                if promoted_self_ctx_fields.insert(field_name.clone()) {
                    promoted_any = true;
                }
            } else if let Some(Tok { kind: TokKind::Ident(rhs_ident), .. }) = tokens.get(rhs)
                && !matches!(rhs_ident.as_str(), "nil" | "true" | "false" | "function")
                && tokens
                    .get(rhs.saturating_add(1))
                    .is_some_and(|next| matches!(next.kind, TokKind::Punct(',' | '}' | ';')))
                && let Some(fn_open_p) = lookup_canvas_fn_var(&scopes, rhs_ident.as_str(), meter)
            {
                let is_init_field = field_name == "init";
                match promoted_node_callback_fns.get_mut(&fn_open_p) {
                    Some(prev_init) => {
                        if is_init_field && !*prev_init {
                            *prev_init = true;
                            promoted_any = true;
                        }
                    }
                    None => {
                        promoted_node_callback_fns.insert(fn_open_p, is_init_field);
                        promoted_any = true;
                    }
                }
            }
        }

        // Track simple reassignment `<ident> = <rhs>` (outside table keys `{ k = v }`).
        if !is_member_name(tokens, i)
            && let Some(Tok { kind: TokKind::Ident(var_name), .. }) = tokens.get(i)
            && is_punct(tokens.get(i.saturating_add(1)), '=')
            && !is_punct(tokens.get(i.saturating_add(2)), '=')
            && i.checked_sub(1).and_then(|p| tokens.get(p)).is_none_or(|prev| {
                !matches!(prev.kind, TokKind::Punct('{' | ',')) && !is_ident(Some(prev), "local")
            })
        {
            let rhs = i.saturating_add(2);
            let is_ctx_alias = extract_canvas_ctx_alias_rhs(
                tokens,
                rhs,
                &scopes,
                promoted_self_ctx_fields,
                meter,
            );
            if meter.out() {
                return false;
            }
            let scopes_len = scopes.len();
            let mut owner_idx = None;
            for (idx, s) in scopes.iter().enumerate().rev() {
                meter.charge(1);
                if meter.out() {
                    return false;
                }
                if s.ctx_vars.contains_key(var_name.as_str()) {
                    owner_idx = Some(idx);
                    break;
                }
            }
            if let Some(owner_idx) = owner_idx
                && let Some(owner) = scopes.get_mut(owner_idx)
            {
                let current = owner.ctx_vars.get(var_name.as_str()).copied();
                if is_ctx_alias {
                    if current == Some(CanvasCtxBinding::Uninit)
                        && promoted_ctx_locals.insert((owner.id, var_name.clone()))
                    {
                        promoted_any = true;
                    }
                    owner.ctx_vars.insert(var_name.clone(), CanvasCtxBinding::Context);
                } else if owner_idx.saturating_add(1) == scopes_len {
                    owner.ctx_vars.insert(var_name.clone(), CanvasCtxBinding::Other);
                }
            }
        }

        if (is_punct(tokens.get(i), ':') || is_punct(tokens.get(i), '.'))
            && is_ident(tokens.get(i.saturating_add(1)), "haptic")
            && is_known_canvas_ctx_receiver(
                tokens,
                i,
                &scopes,
                promoted_self_ctx_fields,
                meter,
            )
        {
            let call_idx = i.saturating_add(2);
            let is_call = match tokens.get(call_idx).map(|t| &t.kind) {
                Some(TokKind::Punct('(')) => !is_method_declaration(tokens, i, meter),
                Some(TokKind::Punct('{') | TokKind::String(_) | TokKind::Interpolated) => true,
                _ => false,
            };
            if meter.out() {
                return false;
            }
            if is_call && let Some(out) = out.as_mut() {
                out.has_haptics = true;
            }
        }

        if is_punct(tokens.get(i), ':')
            && is_ident(tokens.get(i.saturating_add(1)), "emit")
            && is_known_canvas_ctx_receiver(
                tokens,
                i,
                &scopes,
                promoted_self_ctx_fields,
                meter,
            )
        {
            let call_idx = i.saturating_add(2);
            match tokens.get(call_idx) {
                Some(tok) if is_punct(Some(tok), '(') => {
                    if is_method_declaration(tokens, i, meter) {
                        if meter.out() {
                            return false;
                        }
                        if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                            i = close.saturating_add(1);
                            continue;
                        }
                        if meter.out() {
                            return false;
                        }
                    }
                    if let Some(close) = matching_close(tokens, call_idx, '(', ')', meter) {
                        if let Some(out) = out.as_mut() {
                            let first = first_call_arg(tokens, call_idx.saturating_add(1), close, meter);
                            if meter.out() {
                                return false;
                            }
                            match first {
                                [Tok { kind: TokKind::String(event), start, end }] if !event.is_empty() => {
                                    out.emits.push(EmitCall {
                                        event: event.clone(),
                                        span: lines.span(source, *start, *end),
                                    });
                                }
                                _ => {
                                    let span = match (first.first(), first.last()) {
                                        (Some(a), Some(b)) => lines.span(source, a.start, b.end),
                                        _ => {
                                            let close_end = tokens.get(close).map_or(tok.end, |t| t.end);
                                            lines.span(source, tok.start, close_end)
                                        }
                                    };
                                    out.problems.push(ScriptProblem::ComputedEmit { span });
                                }
                            }
                        }
                        i = call_idx;
                        continue;
                    }
                    if meter.out() {
                        return false;
                    }
                }
                Some(Tok { kind: TokKind::String(event), start, end }) => {
                    if let Some(out) = out.as_mut() {
                        if !event.is_empty() {
                            out.emits.push(EmitCall {
                                event: event.clone(),
                                span: lines.span(source, *start, *end),
                            });
                        } else {
                            out.problems.push(ScriptProblem::ComputedEmit {
                                span: lines.span(source, *start, *end),
                            });
                        }
                    }
                    i = call_idx.saturating_add(1);
                    continue;
                }
                Some(Tok { kind: TokKind::Interpolated, start, end }) => {
                    if let Some(out) = out.as_mut() {
                        out.problems.push(ScriptProblem::ComputedEmit {
                            span: lines.span(source, *start, *end),
                        });
                    }
                    i = call_idx.saturating_add(1);
                    continue;
                }
                _ => {}
            }
        }

        i = i.saturating_add(1);
    }

    promoted_any
}

/// Public summary of a `.luau` script file for `primer ask <file.luau>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuauScriptInspection {
    /// `"scene3d"`, `"canvas"`, or `"unknown"`.
    pub protocol: &'static str,
    /// `(name, kind, line)` for every declared `Input<...>`.
    pub inputs: Vec<(String, &'static str, u32)>,
    /// `(name, kind, line)` for every declared `Event` / `Event<...>` (`scene3d` only).
    pub events: Vec<(String, &'static str, u32)>,
    /// Static `:shader(...)` paths (`canvas`) or `:material(...)` paths (`scene3d`).
    pub shaders: Vec<String>,
    /// Static `:model(...)` paths (`scene3d`).
    pub models: Vec<String>,
    /// Static `:image(...)` paths (`scene3d`).
    pub images: Vec<String>,
    /// Static `:audio(...)` paths (`scene3d`).
    pub audio: Vec<String>,
    /// `(line, message)` problems detected by the static script reader.
    pub problems: Vec<(u32, String)>,
}

fn scene3d_input_kind_label(kind: Scene3dInputKind) -> &'static str {
    match kind {
        Scene3dInputKind::Number => "number",
        Scene3dInputKind::Boolean => "boolean",
        Scene3dInputKind::String => "string",
        Scene3dInputKind::Color => "Color",
        Scene3dInputKind::Trigger => "Trigger",
        Scene3dInputKind::Image => "Image",
        Scene3dInputKind::Video => "Video",
        Scene3dInputKind::Model3d => "Model3d",
        Scene3dInputKind::Material3d => "Material3d",
        Scene3dInputKind::Audio => "Audio",
    }
}

fn scene3d_event_kind_label(kind: Scene3dEventKind) -> &'static str {
    match kind {
        Scene3dEventKind::None => "Event",
        Scene3dEventKind::Number => "Event<number>",
        Scene3dEventKind::Boolean => "Event<boolean>",
        Scene3dEventKind::String => "Event<string>",
    }
}

fn canvas_input_kind_label(kind: CanvasInputKind) -> &'static str {
    match kind {
        CanvasInputKind::Number => "number",
        CanvasInputKind::Boolean => "boolean",
        CanvasInputKind::String => "string",
        CanvasInputKind::Color => "Color",
        CanvasInputKind::Trigger => "Trigger",
        CanvasInputKind::Image => "Image",
        CanvasInputKind::Video => "Video",
        CanvasInputKind::Component => "Component",
    }
}

fn scene3d_inspection_problems(s3: &Scene3dAnalysis) -> Vec<(u32, String)> {
    let mut problems: Vec<(u32, String)> = s3
        .problems
        .iter()
        .map(|p| match p {
            Scene3dProblem::NotScene3d { span, detail }
            | Scene3dProblem::BadTypeAlias { span, detail } => (span.start.line, detail.clone()),
            Scene3dProblem::UnsupportedInput { span, name, found } => {
                (span.start.line, format!("input `{name}` uses unsupported `Input<{found}>`"))
            }
            Scene3dProblem::UnsupportedEvent { span, name, found } => {
                (span.start.line, format!("event `{name}` uses unsupported `{found}`"))
            }
            Scene3dProblem::DuplicateName { span, name, .. } => {
                (span.start.line, format!("duplicate field `{name}`"))
            }
            Scene3dProblem::ReservedName { span, name } => {
                (span.start.line, format!("field `{name}` collides with a built-in `scene3d` attribute"))
            }
            Scene3dProblem::ComputedAsset { span, kind } => {
                (span.start.line, format!("`:{kind}(...)` must receive a plain quoted path"))
            }
            Scene3dProblem::ComputedAudioProcessor { span } => {
                (span.start.line, "`Audio.start(...)` must receive a plain quoted processor path".to_owned())
            }
            Scene3dProblem::ComputedEmit { span } => {
                (span.start.line, "`:emit(...)` must receive a plain quoted event name".to_owned())
            }
        })
        .collect();

    if s3.contract_known {
        for emit_call in &s3.emits {
            if s3.event_by_name(&emit_call.event).is_none() {
                let message = if s3.events.is_empty() {
                    format!(
                        "`scene:emit(\"{}\", ...)` names an undeclared event, and this script declares no `Events`",
                        emit_call.event
                    )
                } else {
                    format!(
                        "`scene:emit(\"{}\", ...)` names no event declared in this script's `Events`",
                        emit_call.event
                    )
                };
                problems.push((emit_call.span.start.line, message));
            }
        }
    }

    problems.sort_by_key(|(line, _)| *line);
    problems
}

/// Inspect a `.luau` script file statically, detecting whether it implements
/// `Scene3D<Inputs, Events>` (`scene3d`) or `Node<Inputs>` (`canvas`).
pub fn inspect(source: &str) -> LuauScriptInspection {
    let meter = Meter::new(2_000_000);
    let s3 = read_scene3d(source, &meter);
    let is_scene3d = s3.contract_known
        || s3.problems.iter().any(|p| matches!(p, Scene3dProblem::BadTypeAlias { .. }));
    if is_scene3d {
        let problems = scene3d_inspection_problems(&s3);
        return LuauScriptInspection {
            protocol: "scene3d",
            inputs: s3
                .inputs
                .iter()
                .map(|i| (i.name.clone(), scene3d_input_kind_label(i.kind), i.span.start.line))
                .collect(),
            events: s3
                .events
                .iter()
                .map(|e| (e.name.clone(), scene3d_event_kind_label(e.kind), e.span.start.line))
                .collect(),
            shaders: s3.unique_materials.iter().cloned().collect(),
            models: s3.unique_models.iter().cloned().collect(),
            images: s3.unique_images.iter().cloned().collect(),
            audio: s3.unique_audio.iter().cloned().collect(),
            problems,
        };
    }

    let meter2 = Meter::new(2_000_000);
    let cv = read(source, &meter2);
    let mut problems: Vec<(u32, String)> = cv
        .problems
        .iter()
        .map(|p| match p {
            ScriptProblem::NotNode { span, detail }
            | ScriptProblem::BadInputsAlias { span, detail } => (span.start.line, detail.clone()),
            ScriptProblem::UnsupportedInput { span, name, found } => {
                (span.start.line, format!("input `{name}` uses unsupported `Input<{found}>`"))
            }
            ScriptProblem::UnsupportedEvent { span, name, found } => {
                (span.start.line, format!("event `{name}` uses unsupported `{found}`"))
            }
            ScriptProblem::DuplicateInput { span, name, .. } => {
                (span.start.line, format!("duplicate input `{name}`"))
            }
            ScriptProblem::ReservedInput { span, name } => {
                (span.start.line, format!("input `{name}` collides with a built-in `canvas` attribute"))
            }
            ScriptProblem::ComputedShader { span } => {
                (span.start.line, "`:shader(...)` must receive a plain quoted path".to_owned())
            }
            ScriptProblem::ComputedAudioProcessor { span } => {
                (span.start.line, "`Audio.start(...)` must receive a plain quoted processor path".to_owned())
            }
            ScriptProblem::ComputedEmit { span } => {
                (span.start.line, "`:emit(...)` must receive a plain quoted event name".to_owned())
            }
        })
        .collect();
    if cv.inputs_known {
        for emit_call in &cv.emits {
            if cv.event_by_name(&emit_call.event).is_none() {
                let message = if cv.events.is_empty() {
                    format!(
                        "`context:emit(\"{}\", ...)` names an undeclared event, and this script declares no `Events`",
                        emit_call.event
                    )
                } else {
                    format!(
                        "`context:emit(\"{}\", ...)` names no event declared in this script's `Events`",
                        emit_call.event
                    )
                };
                problems.push((emit_call.span.start.line, message));
            }
        }
    }
    problems.sort_by_key(|(line, _)| *line);
    LuauScriptInspection {
        protocol: if cv.inputs_known { "canvas" } else { "unknown" },
        inputs: cv
            .inputs
            .iter()
            .map(|i| (i.name.clone(), canvas_input_kind_label(i.kind), i.span.start.line))
            .collect(),
        events: cv
            .events
            .iter()
            .map(|e| (e.name.clone(), scene3d_event_kind_label(e.kind), e.span.start.line))
            .collect(),
        shaders: cv.unique_shaders.iter().cloned().collect(),
        models: Vec::new(),
        images: Vec::new(),
        audio: Vec::new(),
        problems,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze(src: &str) -> ScriptAnalysis {
        let meter = Meter::new(1_000_000);
        read(src, &meter)
    }

    #[test]
    fn reads_all_five_value_inputs_and_multiple_shaders() {
        let src = r#"
-- type Inputs = { ignored: Input<number> }
type Inputs = {
    speed: Input<number>,
    active: Input<boolean>,
    caption: Input<string>,
    tint: Input<Color>,
    ping: Input<Trigger>,
    elapsed: number,
}

return function(context): Node<Inputs>
    local s1 = context:shader("shaders/glow.wgsl")
    local s2 = context:shader('shaders/ripple.wgsl')
    -- context:shader("shaders/commented.wgsl")
    local fake = "context:shader(\"shaders/in-string.wgsl\")"
    return {
        speed = 1,
        active = false,
        caption = "",
        tint = 0xffffffff,
        elapsed = 0,
        draw = function(self, renderer) end,
    }
end
"#;
        let out = analyze(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        let inputs: Vec<(&str, CanvasInputKind)> = out.inputs.iter().map(|i| (i.name.as_str(), i.kind)).collect();
        assert_eq!(
            inputs,
            vec![
                ("speed", CanvasInputKind::Number),
                ("active", CanvasInputKind::Boolean),
                ("caption", CanvasInputKind::String),
                ("tint", CanvasInputKind::Color),
                ("ping", CanvasInputKind::Trigger),
            ]
        );
        let shaders: Vec<&str> = out.shaders.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(shaders, vec!["shaders/glow.wgsl", "shaders/ripple.wgsl"]);
        assert_eq!(out.unique_shaders.as_ref(), ["shaders/glow.wgsl", "shaders/ripple.wgsl"]);
    }

    #[test]
    fn typeof_comparison_in_type_alias_does_not_trap_type_mode() {
        let src = r#"
type Flag = typeof(1 < 2)
type Boxed = Box<typeof((a < b) and (c > d))>
type Inputs = {
    speed: Input<number>,
}
return function(): Node<Inputs>
    return { speed = 1, draw = function(self, renderer) end }
end
"#;
        let out = analyze(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        let inputs: Vec<(&str, CanvasInputKind)> = out.inputs.iter().map(|i| (i.name.as_str(), i.kind)).collect();
        assert_eq!(inputs, vec![("speed", CanvasInputKind::Number)]);
    }

    #[test]
    fn reads_image_video_and_component_inputs_and_refuses_artboard() {
        let src = r#"
type Inputs = {
    art: Input<Image>,
    clip: Input<Video>,
    nested: Input<Artboard>,
    part: Input<Component>,
}
return function(): Node<Inputs>
    return { draw = function(self, renderer) end }
end
"#;
        let out = analyze(src);
        let inputs: Vec<(&str, CanvasInputKind)> = out.inputs.iter().map(|i| (i.name.as_str(), i.kind)).collect();
        assert_eq!(
            inputs,
            vec![
                ("art", CanvasInputKind::Image),
                ("clip", CanvasInputKind::Video),
                ("part", CanvasInputKind::Component),
            ]
        );
        let refused: Vec<(&str, &str)> = out
            .problems
            .iter()
            .filter_map(|p| match p {
                ScriptProblem::UnsupportedInput { name, found, .. } => Some((name.as_str(), found.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(refused, vec![("nested", "Artboard")], "{:?}", out.problems);
    }

    #[test]
    fn refuses_non_node_protocol() {
        let src = r#"
type Settings = { scale: Input<number> }
return function(): Converter<Settings, DataValueNumber, DataValueNumber>
    return { scale = 1 }
end
"#;
        let out = analyze(src);
        assert!(matches!(out.problems.as_slice(), [ScriptProblem::NotNode { .. }]), "{:?}", out.problems);
    }

    #[test]
    fn refuses_computed_shader_paths() {
        let src = r#"
type Inputs = {}
return function(context): Node<Inputs>
    local name = "shaders/glow.wgsl"
    local a = context:shader(name)
    local b = context:shader("shaders/" .. "glow.wgsl")
    local c = context:shader(`shaders/{name}.wgsl`)
    return { draw = function(self, renderer) end }
end
"#;
        let out = analyze(src);
        assert_eq!(out.problems.len(), 3, "{:?}", out.problems);
        assert!(out.problems.iter().all(|p| matches!(p, ScriptProblem::ComputedShader { .. })));
    }

    #[test]
    fn refuses_reserved_canvas_attribute_names_in_inputs() {
        let src = r#"
type Inputs = {
    width: Input<number>,
    speed: Input<number>,
}
return function(): Node<Inputs>
    return { width = 1, speed = 1, draw = function(self, renderer) end }
end
"#;
        let out = analyze(src);
        assert!(
            matches!(out.problems.as_slice(), [ScriptProblem::ReservedInput { name, .. }] if name == "width"),
            "{:?}",
            out.problems
        );
        assert_eq!(out.inputs.len(), 1);
        assert_eq!(out.inputs.first().map(|i| i.name.as_str()), Some("speed"));
    }

    #[test]
    fn reads_inline_node_inputs_table() {
        let src = r#"
return function(): Node<{ radius: Input<number>; tint: Input<Color> }>
    return { radius = 8, tint = 0xff000000, draw = function(self, r) end }
end
"#;
        let out = analyze(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        assert_eq!(out.inputs.len(), 2);
    }

    #[test]
    fn reads_node_inputs_and_outbound_events() {
        let src = r#"
type Inputs = {
    progress: Input<number>,
    caption: Input<string>,
}
type Events = {
    scrub: Event<number>,
    commit: Event<string>,
    active: Event<boolean>,
    canceled: Event,
}
return function(): Node<Inputs, Events>
    return { progress = 0, caption = "", draw = function(self, r) end }
end
"#;
        let out = analyze(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        assert_eq!(out.inputs.len(), 2);
        let events: Vec<(&str, Scene3dEventKind)> =
            out.events.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            events,
            vec![
                ("scrub", Scene3dEventKind::Number),
                ("commit", Scene3dEventKind::String),
                ("active", Scene3dEventKind::Boolean),
                ("canceled", Scene3dEventKind::None),
            ]
        );

        let dup = r#"
type Inputs = { scrub: Input<number> }
type Events = { scrub: Event<number> }
return function(): Node<Inputs, Events>
    return { scrub = 0, draw = function(self, r) end }
end
"#;
        let dup_out = analyze(dup);
        assert!(
            matches!(dup_out.problems.as_slice(), [ScriptProblem::DuplicateInput { name, .. }] if name == "scrub"),
            "{:?}",
            dup_out.problems
        );
    }

    #[test]
    fn selects_module_level_factory_not_nested_helper() {
        let layout_after_nested_node = r#"
local function makeHelper()
    return function(): Node<{ fake: Input<number> }>
        return { fake = 1, draw = function(self, r) end }
    end
end

local x = if true then 1 else 2

return function(): Layout<{}>
    return {}
end
"#;
        let out = analyze(layout_after_nested_node);
        assert!(
            matches!(out.problems.as_slice(), [ScriptProblem::NotNode { detail, .. }] if detail.contains("Layout")),
            "{:?}",
            out.problems
        );

        let real_inputs_after_nested_node = r#"
type RealInputs = { speed: Input<number> }
local function makeHelper()
    if true then
        local y = if false then 1 else 2
        return function(): Node<{ fake: Input<number> }>
            return { fake = y, draw = function(self, r) end }
        end
    end
end

for i = 1, 3 do
    local _ = i
end

return function(): Node<RealInputs>
    return { speed = 1, draw = function(self, r) end }
end
"#;
        let out = analyze(real_inputs_after_nested_node);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        let names: Vec<&str> = out.inputs.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["speed"]);
    }

    #[test]
    fn decodes_standard_luau_escapes_in_shader_paths() {
        let src = "type Inputs = {}\nreturn function(context): Node<Inputs>\n    local a = context:shader(\"shaders/\\x67low.wgsl\")\n    local b = context:shader(\"shaders/\\116int.wgsl\")\n    local c = context:shader(\"shaders/\\u{77}ave.wgsl\")\n    local d = context:shader(\"shaders/\\z   \n        blur.wgsl\")\n    return { draw = function(self, r) end }\nend\n";
        let out = analyze(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        let shaders: Vec<&str> = out.shaders.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(
            shaders,
            vec![
                "shaders/glow.wgsl",
                "shaders/tint.wgsl",
                "shaders/wave.wgsl",
                "shaders/blur.wgsl",
            ]
        );
    }

    #[test]
    fn backtick_interpolations_respect_quoted_braces_and_comments() {
        let src = r#"
type Inputs = { speed: Input<number> }
local s1 = `{string.format("{")}`
local s2 = `{
    -- } comment with brace
    string.format("}")
}`
local s3 = `{`nested {"{"}`}`

return function(context): Node<Inputs>
    local sh = context:shader("shaders/glow.wgsl")
    return { speed = 1, draw = function(self, r) end }
end
"#;
        let out = analyze(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        assert_eq!(out.inputs.len(), 1);
        assert_eq!(out.unique_shaders.as_ref(), ["shaders/glow.wgsl"]);
    }

    #[test]
    fn if_expression_vs_if_statement_block_tracking() {
        // `if` expression directly after `while`, `if`, `elseif`, `until`, `[`, or binary ops
        // does not push a block requiring `end`.
        let expr_cases = r#"
while if false then true else false do
    break
end
if if true then false else false then
    return function(): Layout<{}> return {} end
elseif if false then true else false then
    return function(): Layout<{}> return {} end
end
repeat
    local t = { 1, 2 }
    local picked = t[if true then 1 else 2] + if false then 1 else 0
until if true then true else false

return function(): Node<{}>
    return { draw = function(self, r) end }
end
"#;
        let out = analyze(expr_cases);
        assert!(out.problems.is_empty(), "expected clean Node<{{}}> after if-expressions: {:?}", out.problems);

        // Statement-level `if` after a numeric literal, `]`, `)`, `}`, or `...`
        // MUST push an IfStmt block so an inner `return function(): Node<{}>`
        // does not spoof the module-level factory.
        let stmt_after_number = r#"
local x = 1
if false then
    return function(): Node<{}>
        return { draw = function(self, r) end }
    end
end
return function(): Layout<{}>
    return {}
end
"#;
        let out = analyze(stmt_after_number);
        assert!(
            matches!(out.problems.as_slice(), [ScriptProblem::NotNode { .. }]),
            "statement `if` after number must not misclassify as if-expression: {:?}",
            out.problems
        );

        let stmt_after_index_and_call = r#"
local t = { 1 }
local a = t[1]
if false then
    return function(): Node<{}>
        return { draw = function(self, r) end }
    end
end
local function f(...)
    local _ = ...
    if false then
        return function(): Node<{}>
            return { draw = function(self, r) end }
        end
    end
end
return function(): Layout<{}>
    return {}
end
"#;
        let out = analyze(stmt_after_index_and_call);
        assert!(
            matches!(out.problems.as_slice(), [ScriptProblem::NotNode { .. }]),
            "statement `if` after `]` or `...` must not misclassify as if-expression: {:?}",
            out.problems
        );

        // Statement-level `if` immediately after a generic type closing `>`
        // (local annotation, function return type, type alias, type cast,
        // nested generics, and union/intersection generics) must push an IfStmt.
        let stmt_after_generic_type = r#"
type Box<T> = { value: T }
type Pair<A, B> = { a: A, b: B }
local x: Box<number>
if false then
    return function(): Layout<{}>
        return {}
    end
end
local function helper(): Pair<string, Box<number>>
    if false then
        return { a = "", b = { value = 0 } }
    end
    return { a = "", b = { value = 1 } }
end
type Alias = Box<number>
if false then
    return function(): Layout<{}>
        return {}
    end
end
local cast = ({ value = 1 } :: number | Box<number>)
local cast2 = ({ value = 1 }) :: Box<number>
if false then
    return function(): Layout<{}>
        return {}
    end
end
-- Genuine `>` comparison operators before `if` expressions still parse as if-expressions.
local cmp = 1 > if false then 2 else 3
local cmp_after_cast = ({ value = 1 }) :: Box<number> > if false then 2 else 3
return function(): Node<{}>
    return { draw = function(self, r) end }
end
"#;
        let out = analyze(stmt_after_generic_type);
        assert!(
            out.problems.is_empty(),
            "statement `if` after generic type `>` must not misclassify as if-expression: {:?}",
            out.problems
        );
    }

    #[test]
    fn method_declarations_named_shader_are_not_shader_calls() {
        let src = r#"
type Inputs = {}
local Helper = {}
function Helper:shader(path)
    return path
end
function Helper.Sub:shader(path)
    return path
end

return function(context): Node<Inputs>
    local s = context:shader("shaders/glow.wgsl")
    return { draw = function(self, r) end }
end
"#;
        let out = analyze(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        let shaders: Vec<&str> = out.shaders.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(shaders, vec!["shaders/glow.wgsl"]);
    }

    #[test]
    fn stops_promptly_when_meter_is_exhausted() {
        let long_comment = format!("-- {}\nreturn function(): Node<{{}}> return {{}} end\n", "a".repeat(20_000));
        let meter = Meter::new(500);
        let out = read(&long_comment, &meter);
        assert!(meter.out(), "tight meter must trip on a long comment");
        assert!(out.problems.is_empty(), "must not emit spurious partial problems after meter.out()");
        assert!(out.inputs.is_empty());
        assert!(out.shaders.is_empty());
    }

    fn analyze_scene3d(src: &str) -> Scene3dAnalysis {
        let meter = Meter::new(1_000_000);
        read_scene3d(src, &meter)
    }

    #[test]
    fn scene3d_reads_parameter_annotated_inputs_events_assets_emits_and_material_sets() {
        let src = r#"
type Inputs = {
    speed: Input<number>,
    active: Input<boolean>,
    variant: Input<string>,
    tint: Input<Color>,
    reset: Input<Trigger>,
    albedo: Input<Image>,
    feed: Input<Video>,
    hero: Input<Model3d>,
    accentMat: Input<Material3d>,
    crack: Input<Audio>,
    elapsed: number,
}

type Events = {
    scored: Event<number>,
    ready: Event<boolean>,
    selected: Event<string>,
    completed: Event,
}

return function(scene: Scene3D<Inputs, Events>)
    local m = scene:model("models/arena.glb")
    local mat = scene:material("shaders/dissolve.wgsl")
    local copy = mat:clone()
    local tex = scene:image("assets/noise.png")
    local sfx = scene:audio("audio/hit.wav")
    mat:set("dissolve", 0.35)
    copy:set("edge_color", Color.rgb(56, 189, 248))
    scene:emit("scored", 10)
    scene:emit("completed")
    return {
        advance = function(self, dt)
            local bound_sfx = scene:audio(self.crack)
            bound_sfx:play({ volume = 0.8 })
            return false
        end,
    }
end
"#;
        let out = analyze_scene3d(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        assert!(out.contract_known);
        let inputs: Vec<(&str, Scene3dInputKind)> = out.inputs.iter().map(|i| (i.name.as_str(), i.kind)).collect();
        assert_eq!(
            inputs,
            vec![
                ("speed", Scene3dInputKind::Number),
                ("active", Scene3dInputKind::Boolean),
                ("variant", Scene3dInputKind::String),
                ("tint", Scene3dInputKind::Color),
                ("reset", Scene3dInputKind::Trigger),
                ("albedo", Scene3dInputKind::Image),
                ("feed", Scene3dInputKind::Video),
                ("hero", Scene3dInputKind::Model3d),
                ("accentMat", Scene3dInputKind::Material3d),
                ("crack", Scene3dInputKind::Audio),
            ]
        );
        assert_eq!(out.unique_audio_input_refs.as_ref(), ["crack"]);
        let events: Vec<(&str, Scene3dEventKind)> = out.events.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            events,
            vec![
                ("scored", Scene3dEventKind::Number),
                ("ready", Scene3dEventKind::Boolean),
                ("selected", Scene3dEventKind::String),
                ("completed", Scene3dEventKind::None),
            ]
        );
        assert_eq!(out.unique_models.as_ref(), ["models/arena.glb"]);
        assert_eq!(out.unique_materials.as_ref(), ["shaders/dissolve.wgsl"]);
        assert_eq!(out.unique_images.as_ref(), ["assets/noise.png"]);
        assert_eq!(out.unique_audio.as_ref(), ["audio/hit.wav"]);
        let emits: Vec<&str> = out.emits.iter().map(|e| e.event.as_str()).collect();
        assert_eq!(emits, vec!["scored", "completed"]);
        let sets: Vec<(&str, &str)> = out
            .material_sets
            .iter()
            .map(|s| (s.material_path.as_str(), s.uniform_name.as_str()))
            .collect();
        assert_eq!(
            sets,
            vec![
                ("shaders/dissolve.wgsl", "dissolve"),
                ("shaders/dissolve.wgsl", "edge_color"),
            ]
        );
    }

    #[test]
    fn scene3d_accepts_return_annotation_single_arg_and_empty_tables() {
        let return_form = r#"
type Inputs = { speed: Input<number> }
return function(scene): Scene3D<Inputs>
    return {}
end
"#;
        let out = analyze_scene3d(return_form);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        assert!(out.contract_known);
        assert_eq!(out.inputs.len(), 1);
        assert!(out.events.is_empty());

        let empty_inline = r#"
return function(scene: Scene3D<{}>)
    return {}
end
"#;
        let out_empty = analyze_scene3d(empty_inline);
        assert!(out_empty.problems.is_empty(), "{:?}", out_empty.problems);
        assert!(out_empty.contract_known);
        assert!(out_empty.inputs.is_empty());
        assert!(out_empty.events.is_empty());

        let inline_both = r#"
return function(scene: Scene3D<{}, { ping: Event }>)
    scene:emit("ping")
    return {}
end
"#;
        let out_inline = analyze_scene3d(inline_both);
        assert!(out_inline.problems.is_empty(), "{:?}", out_inline.problems);
        assert!(out_inline.contract_known);
        assert_eq!(out_inline.events.len(), 1);
        assert_eq!(out_inline.events.first().map(|e| (e.name.as_str(), e.kind)), Some(("ping", Scene3dEventKind::None)));
    }

    #[test]
    fn scene3d_reports_bad_factory_reserved_duplicates_computed_assets_and_emits() {
        let wrong_kind = r#"
type Inputs = {}
return function(): Node<Inputs>
    return {}
end
"#;
        let out_wrong = analyze_scene3d(wrong_kind);
        assert!(!out_wrong.contract_known);
        assert!(out_wrong.problems.iter().any(|p| matches!(p, Scene3dProblem::NotScene3d { .. })));

        let collisions_and_computed = r#"
type Inputs = {
    exposure: Input<number>,
    score: Input<number>,
    bad: Input<Artboard>,
}
type Events = {
    score: Event<number>,
    shadow: Event,
    weird: Event<Color>,
}
return function(scene: Scene3D<Inputs, Events>)
    local name = "models/a.glb"
    local m = scene:model(name)
    local mat = scene:material(`shaders/{name}.wgsl`)
    local img = scene:image("a" .. ".png")
    local aud = scene:audio()
    scene:emit(name)
    return {}
end
"#;
        let out = analyze_scene3d(collisions_and_computed);
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ReservedName { name, .. } if name == "exposure")));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ReservedName { name, .. } if name == "shadow")));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::DuplicateName { name, .. } if name == "score")));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::UnsupportedInput { name, .. } if name == "bad")));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::UnsupportedEvent { name, .. } if name == "weird")));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ComputedAsset { kind: "model", .. })));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ComputedAsset { kind: "material", .. })));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ComputedAsset { kind: "image", .. })));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ComputedAsset { kind: "audio", .. })));

        // `scene:audio(self.<non_audio_input>)` must still be rejected as a computed asset path.
        let non_audio_input = r#"
type Inputs = {
    label: Input<string>,
}
return function(scene: Scene3D<Inputs>)
    return {
        init = function(self)
            local bad = scene:audio(self.label)
            return true
        end,
    }
end
"#;
        let bad_out = analyze_scene3d(non_audio_input);
        assert!(
            bad_out
                .problems
                .iter()
                .any(|p| matches!(p, Scene3dProblem::ComputedAsset { kind: "audio", .. })),
            "expected ComputedAsset refusal for scene:audio(self.label) where label is Input<string>: {:?}",
            bad_out.problems
        );
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ComputedEmit { .. })));
    }

    #[test]
    fn scene3d_shadowed_material_local_stops_tracking() {
        let src = r#"
return function(scene: Scene3D<{}>)
    local mat = scene:material("shaders/dissolve.wgsl")
    mat:set("dissolve", 0.2)
    local mat = some_other_table
    mat:set("not_a_material_uniform", 1.0)
    return {}
end
"#;
        let out = analyze_scene3d(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        assert_eq!(out.material_sets.len(), 1);
        assert_eq!(out.material_sets.first().map(|s| s.uniform_name.as_str()), Some("dissolve"));
    }

    #[test]
    fn scene3d_lexical_scopes_and_scene_receivers_and_reserved_callbacks() {
        let src = r#"
type Inputs = {
    advance: Input<number>,
    pointerDown: Input<boolean>,
    speed: Input<number>,
}
type Events = {
    update: Event,
    scored: Event<number>,
}
return function(sc: Scene3D<Inputs, Events>)
    local m = sc:material("shaders/a.wgsl")
    if true then
        local m = sc:material("shaders/b.wgsl")
        m:set("b_uniform", 1.0)
    else
        local m = other_obj
        m:set("ignored_uniform", 2.0)
    end
    m:set("a_uniform", 3.0)

    local function helper(m)
        m:set("param_shadowed", 4.0)
    end
    m:set("still_a_uniform", 5.0)

    -- Unrelated receivers must NOT trigger scene asset/emit errors:
    local particles = {}
    particles:emit(count)
    local builder = {}
    builder:image(dynamic_path)
    builder:model(dynamic_model)

    -- Known alias of `sc` MUST still be checked:
    local s = sc
    s:emit("scored", 10)
    return {}
end
"#;
        let out = analyze_scene3d(src);
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ReservedName { name, .. } if name == "advance")));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ReservedName { name, .. } if name == "pointerDown")));
        assert!(out.problems.iter().any(|p| matches!(p, Scene3dProblem::ReservedName { name, .. } if name == "update")));
        assert!(
            !out.problems.iter().any(|p| matches!(p, Scene3dProblem::ComputedEmit { .. } | Scene3dProblem::ComputedAsset { .. })),
            "unrelated receivers must not trigger ComputedEmit/ComputedAsset: {:?}",
            out.problems
        );
        let sets: Vec<(&str, &str)> = out
            .material_sets
            .iter()
            .map(|s| (s.material_path.as_str(), s.uniform_name.as_str()))
            .collect();
        assert_eq!(
            sets,
            vec![
                ("shaders/b.wgsl", "b_uniform"),
                ("shaders/a.wgsl", "a_uniform"),
                ("shaders/a.wgsl", "still_a_uniform"),
            ]
        );
        let emits: Vec<&str> = out.emits.iter().map(|e| e.event.as_str()).collect();
        assert_eq!(emits, vec!["scored"]);
    }

    #[test]
    fn scene3d_round2_scope_in_callback_first_param_self_scene_and_reserved_tap() {
        // 1. Block `if ... then ... end` inside a callback nested in the returned handler
        //    table preserves the factory's `scene` receiver for subsequent callbacks, and
        //    `self.scene:model/material/image` + `local s = self.scene` are discovered.
        let src = r#"
type Inputs = {}
type Events = {
    tap: Event,
    hit: Event<number>,
}
return function(scene: Scene3D<Inputs, Events>)
    return {
        advance = function(self, dt: number): boolean
            if scene.reducedMotion then
                return false
            end
            return true
        end,
        init = function(self)
            scene:model("models/after_if.glb")
            self.scene:model("models/bonus.glb")
            local m = self.scene:material("shaders/bonus.wgsl")
            m:set("glow", 1.0)
            local s = self.scene
            s:image("assets/tex.png")
            self.scene:emit("hit", 7)
        end,
    }
end
"#;
        let out = analyze_scene3d(src);
        assert!(
            out.problems.iter().any(|p| matches!(p, Scene3dProblem::ReservedName { name, .. } if name == "tap")),
            "tap must be reserved as an internal press event name: {:?}",
            out.problems
        );
        let models: Vec<&str> = out.models.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(models, vec!["models/after_if.glb", "models/bonus.glb"]);
        let mats: Vec<&str> = out.materials.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(mats, vec!["shaders/bonus.wgsl"]);
        let imgs: Vec<&str> = out.images.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(imgs, vec!["assets/tex.png"]);
        let sets: Vec<(&str, &str)> = out
            .material_sets
            .iter()
            .map(|s| (s.material_path.as_str(), s.uniform_name.as_str()))
            .collect();
        assert_eq!(sets, vec![("shaders/bonus.wgsl", "glow")]);
        let emits: Vec<&str> = out.emits.iter().map(|e| e.event.as_str()).collect();
        assert_eq!(emits, vec!["hit"]);

        // 2. Misplaced `Scene3D` annotation on second factory parameter must be rejected.
        let bad_param = r#"
type Inputs = {}
type Events = { ping: Event }
return function(ctx: any, scene: Scene3D<Inputs, Events>)
    return {}
end
"#;
        let bad_out = analyze_scene3d(bad_param);
        assert!(
            bad_out.problems.iter().any(|p| matches!(p, Scene3dProblem::NotScene3d { .. })),
            "Scene3D on second parameter must be rejected: {:?}",
            bad_out.problems
        );
    }

    #[test]
    fn scene3d_scans_nested_asset_and_emit_calls_inside_emit_payloads() {
        let src = r#"
type Inputs = {}
type Events = {
    ready: Event<boolean>,
    nested: Event,
}
return function(scene: Scene3D<Inputs, Events>)
    local base = scene:material("shaders/base.wgsl")
    scene:emit("ready", scene:model("models/nested.glb") ~= nil)
    scene:emit("ready", scene:material("shaders/in_emit.wgsl") ~= nil)
    scene:emit("ready", scene:image("assets/in_emit.png") ~= nil)
    scene:emit("ready", scene:audio("audio/in_emit.wav") ~= nil)
    scene:emit("ready", scene:emit("nested"))
    scene:emit("ready", if true then scene:model("models/branch.glb") ~= nil else false)
    base:set("dissolve", scene:model("models/in_set.glb") ~= nil)
    scene:model("models/after.glb")
    return {}
end
"#;
        let out = analyze_scene3d(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        let models: Vec<&str> = out.models.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(
            models,
            vec![
                "models/nested.glb",
                "models/branch.glb",
                "models/in_set.glb",
                "models/after.glb",
            ]
        );
        let mats: Vec<&str> = out.materials.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(mats, vec!["shaders/base.wgsl", "shaders/in_emit.wgsl"]);
        let imgs: Vec<&str> = out.images.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(imgs, vec!["assets/in_emit.png"]);
        let audio: Vec<&str> = out.audio.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(audio, vec!["audio/in_emit.wav"]);
        let emits: Vec<&str> = out.emits.iter().map(|e| e.event.as_str()).collect();
        assert_eq!(emits, vec!["ready", "ready", "ready", "ready", "ready", "nested", "ready"]);
        let sets: Vec<(&str, &str)> = out
            .material_sets
            .iter()
            .map(|s| (s.material_path.as_str(), s.uniform_name.as_str()))
            .collect();
        assert_eq!(sets, vec![("shaders/base.wgsl", "dissolve")]);

        // Computed asset call nested in emit payload must also be diagnosed.
        let computed_src = r#"
type Events = { ready: Event<boolean> }
return function(scene: Scene3D<{}, Events>)
    local dyn = "models/x.glb"
    scene:emit("ready", scene:model(dyn) ~= nil)
    return {}
end
"#;
        let computed_out = analyze_scene3d(computed_src);
        assert!(
            computed_out
                .problems
                .iter()
                .any(|p| matches!(p, Scene3dProblem::ComputedAsset { kind: "model", .. })),
            "computed asset nested inside emit payload must be flagged: {:?}",
            computed_out.problems
        );
    }

    #[test]
    fn scene3d_discovers_assets_through_local_helpers_and_terminates_on_recursion() {
        let src = r#"
type Inputs = {}
type Events = {
    ready: Event<boolean>,
    helper_ev: Event,
}

local function load_mat(s)
    return s:material("shaders/helper.wgsl")
end

local load_img = function(prefix, s)
    return s:image("assets/helper.png")
end

local function inner_model(ctx)
    ctx:emit("helper_ev")
    return ctx:model("models/transitive.glb")
end

local function outer_model(tag, s)
    return inner_model(s)
end

local mutual_a
local function mutual_b(s, n)
    if n > 0 then
        return mutual_a(s, n - 1)
    end
    return nil
end
mutual_a = function(s, n)
    if n > 0 then
        return mutual_b(s, n - 1)
    end
    return s:model("models/mutual.glb")
end

local function rotate(a, b, s)
    if false then
        return rotate(b, s, a)
    end
    return s:image("assets/rot.png")
end

local function in_emit_helper(s)
    return s:model("models/in_emit_helper.glb")
end

local function unrelated_emitter(other)
    other:emit(dynamic_count)
end

return function(scene: Scene3D<Inputs, Events>)
    local mat = load_mat(scene)
    mat:set("dissolve", 0.5)
    local _img = load_img("p", scene)
    local _m = outer_model("t", scene)
    local _mut = mutual_b(scene, 2)
    local _rot = rotate(1, 2, scene)
    scene:emit("ready", in_emit_helper(scene) ~= nil)
    local particles = {}
    unrelated_emitter(particles)
    return {}
end
"#;
        let out = analyze_scene3d(src);
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        assert_eq!(
            out.unique_materials.as_ref(),
            ["shaders/helper.wgsl"]
        );
        assert_eq!(
            out.unique_models.as_ref(),
            [
                "models/transitive.glb",
                "models/mutual.glb",
                "models/in_emit_helper.glb",
            ]
        );
        assert_eq!(
            out.unique_images.as_ref(),
            ["assets/helper.png", "assets/rot.png"]
        );
        let emits: Vec<&str> = out.emits.iter().map(|e| e.event.as_str()).collect();
        assert_eq!(emits, vec!["helper_ev", "ready"]);
        let sets: Vec<(&str, &str)> = out
            .material_sets
            .iter()
            .map(|s| (s.material_path.as_str(), s.uniform_name.as_str()))
            .collect();
        assert_eq!(sets, vec![("shaders/helper.wgsl", "dissolve")]);
    }

    #[test]
    fn inspect_reports_scene3d_undeclared_emits_and_unsupported_audio() {
        let bad_emit_and_audio = r#"
type Inputs = { speed: Input<number> }
type Events = { ready: Event }
return function(scene: Scene3D<Inputs, Events>)
    local sfx = scene:audio("audio/hit.wav")
    local dyn_path = "audio/dyn.wav"
    local bad_sfx = scene:audio(dyn_path)
    scene:emit("nope", 1)
    scene:emit("ready")
    return {}
end
"#;
        let info = inspect(bad_emit_and_audio);
        assert_eq!(info.protocol, "scene3d");
        assert_eq!(info.audio, vec!["audio/hit.wav".to_owned()]);
        assert!(
            info.problems.iter().any(|(_, msg)| msg.contains(":audio(...)")),
            "expected computed :audio(...) refusal in standalone inspect, got {:?}",
            info.problems
        );
        assert!(
            info.problems.iter().any(|(_, msg)| msg.contains("nope")),
            "expected undeclared emit `nope` in standalone inspect, got {:?}",
            info.problems
        );
        assert_eq!(info.problems.len(), 2, "{:?}", info.problems);

        let no_events_emit = r#"
return function(scene: Scene3D<{}>)
    scene:emit("missing")
    return {}
end
"#;
        let info2 = inspect(no_events_emit);
        assert_eq!(info2.protocol, "scene3d");
        assert!(
            info2.problems.iter().any(|(_, msg)| msg.contains("missing") && msg.contains("no `Events`")),
            "expected undeclared emit with no Events diagnostic, got {:?}",
            info2.problems
        );

        let clean = r#"
type Events = { ready: Event }
return function(scene: Scene3D<{}, Events>)
    scene:emit("ready")
    return {}
end
"#;
        let info3 = inspect(clean);
        assert_eq!(info3.protocol, "scene3d");
        assert!(info3.problems.is_empty(), "{:?}", info3.problems);
    }

    #[test]
    fn canvas_events_reserve_builtin_names_and_validate_context_emits() {
        let reserved = r#"
type Inputs = {}
type Events = {
    tap: Event,
    swipeup: Event,
    transitionend: Event,
    scrub: Event<number>,
}
return function(context): Node<Inputs, Events>
    return { draw = function(self, renderer) end }
end
"#;
        let out = analyze(reserved);
        let reserved_names: Vec<&str> = out
            .problems
            .iter()
            .filter_map(|p| match p {
                ScriptProblem::ReservedInput { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(reserved_names, vec!["tap", "swipeup", "transitionend"]);
        let events: Vec<&str> = out.events.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(events, vec!["scrub"]);

        let emits_and_unrelated = r#"
type Inputs = {}
type Events = {
    scrub: Event<number>,
}
return function(): Node<Inputs, Events>
    local ctx = nil
    local particles = {}
    return {
        pointerDown = function(self, ev)
            if ctx ~= nil then
                ctx:emit("scrub", 0.5)
                ctx:emit("typo", 1)
            end
            particles:emit(ev.x)
        end,
        init = function(self, context)
            ctx = context
            local dyn = "scrub"
            context:emit(dyn)
            return true
        end,
        draw = function(self, renderer) end,
    }
end
"#;
        let info = inspect(emits_and_unrelated);
        assert_eq!(info.protocol, "canvas");
        assert_eq!(info.events.len(), 1);
        assert_eq!(info.events[0].0, "scrub");
        assert_eq!(info.events[0].1, "Event<number>");
        assert!(
            info.problems.iter().any(|(_, m)| m.contains(":emit(...)")),
            "expected computed context:emit refusal: {:?}",
            info.problems
        );
        assert!(
            info.problems.iter().any(|(_, m)| m.contains("typo")),
            "expected undeclared context:emit refusal: {:?}",
            info.problems
        );
        // Unrelated `particles:emit(ev.x)` must NOT produce a problem!
        assert_eq!(info.problems.len(), 2, "{:?}", info.problems);

        // App-profile reserved events, helper `Pool:init`, multi-local binding/shadowing, and unsupported event types:
        let edge_cases = r#"
type Inputs = {}
type Events = {
    key: Event<string>,
    hover: Event<boolean>,
    command: Event,
    cursor: Event<string>,
    bad: Event<nil>,
    scrub: Event<number>,
}
local Pool = {
    init = function(self, particles)
        particles:emit(20)
    end,
}
function Pool:init(particles)
    particles:emit(20)
end
return function(context): Node<Inputs, Events>
    if context == nil then
        return { draw = function(self, renderer) end }
    end
    context:emit("after_leading_if")
    local x, alias = 0, context
    alias:emit("missing_via_multi_local")
    local y, context = 0, {}
    context:emit(y)
    return { draw = function(self, renderer) end }
end
"#;
        let edge_info = inspect(edge_cases);
        assert!(
            edge_info.problems.iter().any(|(_, m)| m.contains("`key`")),
            "expected app-profile `key` event collision refusal: {:?}",
            edge_info.problems
        );
        assert!(
            edge_info.problems.iter().any(|(_, m)| m.contains("`hover`")),
            "expected app-profile `hover` event collision refusal: {:?}",
            edge_info.problems
        );
        assert!(
            edge_info.problems.iter().any(|(_, m)| m.contains("`command`")),
            "expected app-profile `command` event collision refusal: {:?}",
            edge_info.problems
        );
        assert!(
            edge_info.problems.iter().any(|(_, m)| m.contains("`cursor`")),
            "expected app-profile `cursor` event collision refusal: {:?}",
            edge_info.problems
        );
        assert!(
            edge_info.problems.iter().any(|(_, m)| m.contains("event `bad` uses unsupported `Event<nil>`")),
            "expected UnsupportedEvent diagnostic: {:?}",
            edge_info.problems
        );
        assert!(
            edge_info.problems.iter().any(|(_, m)| m.contains("after_leading_if")),
            "factory context must remain in scope after leading if statement: {:?}",
            edge_info.problems
        );
        assert!(
            edge_info.problems.iter().any(|(_, m)| m.contains("missing_via_multi_local")),
            "expected undeclared emit via multi-local alias: {:?}",
            edge_info.problems
        );
        assert!(
            !edge_info.problems.iter().any(|(_, m)| m.contains(":emit(...)")),
            "helper Pool table/method init and shadowed multi-local `context` must not produce ComputedEmit: {:?}",
            edge_info.problems
        );
    }

    #[test]
    fn luau_analysis_tracks_haptic_calls_on_tracked_context_and_scene_receivers() {
        // Canvas: `:haptic(`, `.haptic(`, `:haptic "..."`, `:haptic { ... }`, promoted local alias.
        let canvas_colon = analyze(
            r#"
type Inputs = {}
return function(): Node<Inputs>
    local ctx = nil
    return {
        pointerDown = function(self, _ev)
            if ctx ~= nil then
                ctx:haptic("selection")
            end
        end,
        init = function(self, context)
            ctx = context
            return true
        end,
        draw = function(self, _renderer) end,
    }
end
"#,
        );
        assert!(canvas_colon.has_haptics, "promoted ctx:haptic must set has_haptics");

        let canvas_dot = analyze(
            r#"
type Inputs = {}
return function(context): Node<Inputs>
    context.haptic(context, { duration = 20 })
    return { draw = function(self, _renderer) end }
end
"#,
        );
        assert!(canvas_dot.has_haptics, "context.haptic(...) must set has_haptics");

        // Stored Canvas context on `self.<field>` across callbacks (both orderings + `.` call + local alias + factory field).
        let canvas_self_ctx = analyze(
            r#"
type Inputs = {}
return function(): Node<Inputs>
    return {
        init = function(self, context)
            self.ctx = context
            return true
        end,
        advance = function(self, _dt)
            if self.ctx ~= nil then
                self.ctx:haptic("medium")
            end
            return true
        end,
        draw = function(self, _renderer) end,
    }
end
"#,
        );
        assert!(
            canvas_self_ctx.has_haptics,
            "self.ctx = context in init + self.ctx:haptic(...) in advance must set has_haptics"
        );

        let canvas_self_ctx_before_init = analyze(
            r#"
type Inputs = {}
return function(): Node<Inputs>
    return {
        advance = function(self, _dt)
            if self.ctx ~= nil then
                self.ctx.haptic(self.ctx, "light")
            end
            return true
        end,
        init = function(self, context)
            self.ctx = context
            return true
        end,
        draw = function(self, _renderer) end,
    }
end
"#,
        );
        assert!(
            canvas_self_ctx_before_init.has_haptics,
            "advance declared before init calling self.ctx.haptic(...) must set has_haptics"
        );

        let canvas_factory_table_field = analyze(
            r#"
type Inputs = {}
return function(context): Node<Inputs>
    return {
        ctx = context,
        advance = function(self, _dt)
            local c = self.ctx
            c:haptic("heavy")
            return true
        end,
        draw = function(self, _renderer) end,
    }
end
"#,
        );
        assert!(
            canvas_factory_table_field.has_haptics,
            "factory return table ctx = context + local alias from self.ctx must set has_haptics"
        );

        let canvas_named_callbacks = analyze(
            r#"
type Inputs = {}
local Pool = {
    on_advance = function(self, n)
        self.ctx:emit(n)
    end,
}
function Pool:update(n)
    self.ctx:emit(n)
end
local function make_helper()
    local function init(self, bus)
        bus:emit(self.topic)
    end
    return { init = init }
end
local function on_advance(self, _dt)
    if self.ctx ~= nil then
        self.ctx:haptic("medium")
    end
    return true
end
local function init(self, context)
    self.ctx = context
    return true
end
return function(): Node<Inputs>
    return {
        init = init,
        advance = on_advance,
        draw = function(self, _renderer) end,
    }
end
"#,
        );
        assert!(
            canvas_named_callbacks.has_haptics,
            "named callbacks bound in returned node table must bind self as NodeSelf and detect self.ctx:haptic"
        );
        assert!(
            canvas_named_callbacks.problems.is_empty(),
            "named callback promotion must resolve lexically and not leak onto Pool or helper-factory init(self, bus): {:?}",
            canvas_named_callbacks.problems
        );

        let canvas_unrelated = analyze(
            r#"
type Inputs = {}
local other = { haptic = function(self, _x) end, ctx = { haptic = function(self, _x) end } }
function other:haptic(_x) end
local Pool = {}
function Pool:update(n)
    self.ctx:emit(n)
    self.ctx:haptic("light")
end
return function(context): Node<Inputs>
    local _ref = context.haptic
    other:haptic("light")
    other.haptic("light")
    context:stopHaptics()
    return {
        helper = {
            update = function(self, n)
                self.ctx:emit(n)
                self.ctx:haptic("light")
            end,
        },
        init = function(self, c)
            self.ctx = c
            self.fake = {}
            return true
        end,
        advance = function(self, _dt)
            self.fake:haptic("light")
            other.ctx:haptic("light")
            local function shadowed(self)
                self.ctx:emit(_dt)
                self.ctx:haptic("light")
            end
            return true
        end,
        draw = function(self, _renderer) end,
    }
end
"#,
        );
        assert!(
            !canvas_unrelated.has_haptics,
            "unrelated receiver, helper class Pool:update, nested table, shadowed self, non-context self field, other.ctx, method declaration, plain field read, or stopHaptics alone must not set has_haptics"
        );
        assert!(
            canvas_unrelated.problems.is_empty(),
            "unrelated Pool:update / nested helper / shadowed self.ctx:emit(n) must not trigger false ComputedEmit diagnostics: {:?}",
            canvas_unrelated.problems
        );

        // Scene3D: `scene:haptic(`, `scene.haptic(`, `self.scene:haptic(`, helper propagation, negative control.
        let s3d_colon = analyze_scene3d(
            r#"
type Inputs = {}
return function(scene: Scene3D<Inputs>)
    return {
        init = function(self)
            scene:haptic("heavy", 0.8)
        end,
    }
end
"#,
        );
        assert!(s3d_colon.has_haptics, "scene:haptic(...) must set has_haptics");

        let s3d_self_dot = analyze_scene3d(
            r#"
type Inputs = {}
return function(scene: Scene3D<Inputs>)
    return {
        update = function(self)
            self.scene.haptic({ duration = 30 })
        end,
    }
end
"#,
        );
        assert!(s3d_self_dot.has_haptics, "self.scene.haptic(...) must set has_haptics");

        let s3d_unrelated = analyze_scene3d(
            r#"
type Inputs = {}
local fake = {}
function fake:haptic(_p) end
return function(scene: Scene3D<Inputs>)
    local _f = scene.haptic
    return {
        init = function(self)
            fake:haptic("light")
            scene:stopHaptics()
        end,
    }
end
"#,
        );
        assert!(
            !s3d_unrelated.has_haptics,
            "unrelated fake:haptic or scene:stopHaptics alone must not set has_haptics"
        );
    }

    #[test]
    fn scans_audio_processor_starts_and_requires_in_canvas_and_scene3d() {
        let canvas_src = r#"
type Inputs = {}
return function(): Node<Inputs>
    return {
        init = function(self)
            -- Audio.start("ignored/comment.luau")
            local _ = "Audio.start('ignored/string.luau')"
            self.synth = Audio.start("audio/bowl.luau", { freq = 432 })
            self.pad = Audio.start "audio/pad.luau"
            return true
        end,
        draw = function(self, _r) end,
    }
end
"#;
        let meter = Meter::new(500_000);
        let canvas = read(canvas_src, &meter);
        assert!(canvas.problems.is_empty(), "unexpected canvas problems: {:?}", canvas.problems);
        assert_eq!(
            canvas.unique_audio_processors.as_ref(),
            &["audio/bowl.luau".to_owned(), "audio/pad.luau".to_owned()]
        );

        let scene3d_src = r#"
type Inputs = {}
return function(scene: Scene3D<Inputs>)
    return {
        init = function(self)
            self.bowl = Audio.start("audio/bowl.luau", { freq = 528 })
        end,
    }
end
"#;
        let s3d = analyze_scene3d(scene3d_src);
        assert!(s3d.problems.is_empty(), "unexpected scene3d problems: {:?}", s3d.problems);
        assert_eq!(s3d.unique_audio_processors.as_ref(), &["audio/bowl.luau".to_owned()]);

        let computed_canvas = read(
            r#"
type Inputs = {}
return function(): Node<Inputs>
    return {
        init = function(self)
            local name = "audio/bowl.luau"
            self.synth = Audio.start(name, { freq = 440 })
            return true
        end,
        draw = function(self, _r) end,
    }
end
"#,
            &Meter::new(500_000),
        );
        assert!(
            computed_canvas
                .problems
                .iter()
                .any(|p| matches!(p, ScriptProblem::ComputedAudioProcessor { .. })),
            "computed Audio.start(name) must be refused on canvas: {:?}",
            computed_canvas.problems
        );

        let computed_s3d = analyze_scene3d(
            r#"
type Inputs = {}
return function(scene: Scene3D<Inputs>)
    return {
        init = function(self)
            local p = "audio/bowl.luau"
            self.synth = Audio.start(p)
        end,
    }
end
"#,
        );
        assert!(
            computed_s3d
                .problems
                .iter()
                .any(|p| matches!(p, Scene3dProblem::ComputedAudioProcessor { .. })),
            "computed Audio.start(p) must be refused on scene3d: {:?}",
            computed_s3d.problems
        );

        let proc_src = r#"
local dsp = require("audio/dsp.luau")
local env = require "audio/env.luau"
local dyn = require(module_name)
return {
    process = function(self, out, frames)
        local _ = dsp
        local _ = env
        local _ = dyn
    end,
}
"#;
        let (reqs, computed_reqs) = read_audio_processor_requires(proc_src, &Meter::new(500_000));
        let req_paths: Vec<&str> = reqs.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(req_paths, vec!["audio/dsp.luau", "audio/env.luau"]);
        assert_eq!(computed_reqs.len(), 1, "expected 1 computed require span");

        // Bare empty-string calls `Audio.start ""` and `require ""` are rejected
        // consistently with `Audio.start("")` / `require("")`.
        let bare_empty = read(
            r#"
type Inputs = {}
return function(): Node<Inputs>
    return {
        init = function(self)
            self.bad = Audio.start ""
            return true
        end,
        draw = function(self, _r) end,
    }
end
"#,
            &Meter::new(500_000),
        );
        assert!(
            bare_empty
                .problems
                .iter()
                .any(|p| matches!(p, ScriptProblem::ComputedAudioProcessor { .. })),
            "bare Audio.start \"\" must be rejected: {:?}",
            bare_empty.problems
        );

        let (empty_req_paths, empty_req_computed) =
            read_audio_processor_requires("local x = require \"\"\nreturn {}", &Meter::new(500_000));
        assert!(empty_req_paths.is_empty());
        assert_eq!(empty_req_computed.len(), 1, "bare require \"\" must be rejected");

        // Nested Audio.start / require inside call arguments must both be scanned.
        let nested_canvas = read(
            r#"
type Inputs = {}
return function(): Node<Inputs>
    return {
        init = function(self)
            self.outer = Audio.start("audio/outer.luau", { inner = Audio.start("audio/inner.luau") })
            return true
        end,
        draw = function(self, _r) end,
    }
end
"#,
            &Meter::new(500_000),
        );
        assert!(nested_canvas.problems.is_empty(), "{:?}", nested_canvas.problems);
        assert_eq!(
            nested_canvas.unique_audio_processors.as_ref(),
            &["audio/outer.luau".to_owned(), "audio/inner.luau".to_owned()]
        );

        let (nested_reqs, nested_computed) = read_audio_processor_requires(
            r#"local a = require("audio/a.luau", require("audio/b.luau")) return {}"#,
            &Meter::new(500_000),
        );
        // Outer `require` has extra args (flagged as computed), AND advancing past `(`
        // rather than `close` ensures inner `require("audio/b.luau")` is still discovered.
        assert_eq!(nested_computed.len(), 1);
        let nested_paths: Vec<&str> = nested_reqs.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(nested_paths, vec!["audio/b.luau"]);
    }
}
