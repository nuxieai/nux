//! Motion, as the checker reads it: each `keyframes` block of the
//! Experience, and the `animation=` an element plays one with.
//!
//! **A block.** Its frames are all percents of its length or all times
//! from its start (`keyframes.mixed`). Each frame keys properties of the
//! look that land only in records every element keeps
//! ([`words::KEYED`], `keyframes.property`), each at most once at one time
//! of the block (`keyframes.key_twice`), with a value worked out when the
//! file compiles: written out as the look writes it in a style, or worked
//! out from values written out, such as a call of a `fn`, which reads
//! nothing that changes ([`Checker::unfixed`]) and which the emitter asks
//! the machine for; any other value is refused (`keyframes.value`). A
//! frame's `animation-timing-function` is one of CSS's curves the engine
//! eases along (`easing.value`), written in quotes (`value.unquoted`).
//!
//! **`animation=`.** Quoted text written out (`animation.bound`): CSS's
//! shorthand for one animation (`animation.many`), its block's name
//! (`animation.unknown`), then a duration, a curve, a delay, `infinite`
//! and `alternate`, as CSS reads them. A count other than once or
//! `infinite` (`animation.count`), a reverse direction
//! (`animation.direction`), a fill mode (`animation.fill`) and a delay
//! below 0 (`animation.delay`) are refused, each with what to write. A
//! block in percents takes its length from the first time written there
//! (`animation.duration`).
//!
//! An animation starts when its component is shown, so one that plays
//! once goes on an element the component always shows
//! (`animation.in_if`). A missing first or last frame is filled from the
//! element's own value where the scene is written, which refuses one
//! worked out as the view runs (`keyframes.missing_frame`).
//!
//! **`animationend=`.** Names the action an element runs when its
//! animation ends, as `press=` names one. It goes beside the element's own
//! `animation=` (`animationend.no_animation`), whose animation plays
//! once: one with `infinite` never ends (`animationend.infinite`).
//!
//! **`transition=`.** Quoted text written out (`transition.bound`), on a
//! tag, in a style or on a use: CSS's shorthand, each transition a
//! property that eases ([`words::EASED`]) or `all`, a duration, a curve
//! and a delay, a comma between two (`transition.value`). A property that
//! changes at once, or CSS's `transform`, is refused with what eases
//! (`transition.property`); a duration of 0 or less with no delay, or none
//! (`transition.duration`), and a delay below 0 (`transition.delay`) are
//! refused. Its curve is one of CSS's or `-primer-spring(…)`: one number, its
//! bounce, over the duration written, or three, its stiffness, damping and
//! mass, with no duration or delay (`transition.spring`). An element eases one way
//! whatever its state: a `transition` that differs between the styles its
//! `class=` chooses or in a style's parts is refused (`transition.chosen`).
//! CSS's `transitionend` is refused as `animationend`'s other spellings
//! are.
//!
//! **A cue.** A frame may write `cue="landed"` ([`words::CUE`]), a named
//! time of the block that keys nothing: a line with only a cue is no
//! frame and does not make the block longer. A block holds one
//! (`keyframes.cue_twice`), at a time it plays: at or before its last
//! frame and inside its work area (`keyframes.cue_past_end`).
//! `animationcue=` ([`words::ANIMATIONCUE`]) names the action an element
//! runs each time its animation reaches its block's cue, once or on every
//! play of one with `infinite`; it goes beside an `animation=` whose block
//! writes a cue (`animationcue.no_cue`).

use std::collections::HashMap;
use std::sync::Arc;

use nuxie_scene_compiler::easing::{Easing, parse_easing};

use super::{Checker, Site};
use super::look::Within;
use super::svg as drawn;
use crate::checked::{
    self as out, Animation, Cue, Curve, CurveWritten, DragTimeline, Ease, Eased, FileId, Follow, FollowAxis, FollowRangeUnit, FrameDecl, HapticDecl, HapticDeclBody, HapticPulseDecl, HapticTrackDecl, HeadingDecl, KeyDecl, KeyValue, Keyed, KeyframesDecl, Mark, Press, ScrollTimeline, Shown, ViewNode,
};
use crate::hashed::HashSet;
use crate::refusals::{self as ids, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span};
use crate::words;

/// Which animation attribute is being checked by [`Checker::animation_inner`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum AnimationAttr {
    Normal,
    Enter,
    Exit,
}

/// A `keyframes` block, declared in any file and known in every file of
/// the Experience.
pub(super) struct KeyframesInfo<'a> {
    pub(super) file: usize,
    pub(super) syntax: &'a syn::Keyframes,
    /// Whether this block is visible outside its declaring file/package.
    pub(super) exported: bool,
    /// Whether this block is visible to other files within its owning package.
    pub(super) package_visible: bool,
    /// The block checked ([`Checker::keyframes_blocks`]): none when
    /// anything in it was refused, so an `animation=` that names it is not
    /// refused again.
    pub(super) checked: Option<KeyframesDecl>,
}

/// A top-level `haptic <name>` declaration, declared in any file and known in
/// every file of the Experience.
pub(super) struct HapticInfo<'a> {
    pub(super) file: usize,
    pub(super) syntax: &'a syn::Haptic,
    /// Whether this declaration is visible outside its declaring file/package.
    pub(super) exported: bool,
    /// Whether this declaration is visible to other files within its owning package.
    pub(super) package_visible: bool,
    /// The declaration checked ([`Checker::declare_haptic`]): none when
    /// anything in it was refused, so callers naming it are not refused again.
    pub(super) checked: Option<HapticDecl>,
}

/// What an element with `animation=` is, for what its frames may key
/// ([`Checker::animation_fits`]): a part of a drawing, an `svg`, or any
/// other box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeyedOn {
    Part,
    Svg,
    Box,
}

/// Where `-primer-drag-timeline=` was written, so its refusal offers a fix that
/// compiles at that place ([`Checker::drag_timeline`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DragPlace {
    Swipeable(FollowAxis),
    Plain,
    Scroll,
    Input,
    SvgPart,
}

/// One word of `animation=`, and where it is written.
struct Part<'t> {
    text: &'t str,
    at: Span,
}

impl<'a> Checker<'a> {
    /// `keyframes name`: a block by its name, known in every file. A name
    /// another block has is refused at the later (`keyframes.twice`).
    pub(super) fn declare_keyframes(&mut self, file: usize, keyframes: &'a syn::Keyframes, exported: bool, package_visible: bool) {
        let name = keyframes.name.text.as_str();
        self.meter.charge(name.len());
        if let Some(&first) = self.keyframes_names.get(name) {
            let message = format!("`{name}` names another `{}` block: a block has a name no other block of the Experience has", words::KEYFRAMES);
            let also = self
                .keyframes
                .get(first)
                .map(|info| vec![Seen { file: info.file, at: info.syntax.name.span, note: format!("the first `{name}` is here") }])
                .unwrap_or_default();
            self.raise(Raised { also, ..Raised::new(file, keyframes.name.span, ids::KEYFRAMES_TWICE, message, ids::KEYFRAMES_TWICE.remedy()) });
            return;
        }
        self.keyframes_names.insert(name, self.keyframes.len());
        self.keyframes.push(KeyframesInfo { file, syntax: keyframes, exported, package_visible, checked: None });
    }

    /// `haptic name = "success" [intensity=0.8]` or `haptic name\n  <pulses...>`:
    /// program-global haptic preset alias or reusable multi-pulse pattern.
    pub(super) fn declare_haptic(&mut self, file: usize, haptic: &'a syn::Haptic, exported: bool, package_visible: bool) {
        let name = haptic.name.text.as_str();
        self.meter.charge(name.len());
        if words::HAPTIC_PRESETS.contains(&name) {
            let message = format!(
                "`{name}` is a built-in haptic preset and cannot be redeclared: choose another name for this `{}` declaration",
                words::HAPTIC
            );
            self.refuse(file, haptic.name.span, ids::NAME_RESERVED, message, ids::NAME_RESERVED.remedy());
            return;
        }
        if let Some(&first) = self.haptic_names.get(name) {
            let message = format!(
                "`{name}` names another `{}` declaration: a `{}` declaration has a name no other `{}` declaration of the Experience has",
                words::HAPTIC,
                words::HAPTIC,
                words::HAPTIC
            );
            let also = self
                .haptics
                .get(first)
                .map(|info| vec![Seen { file: info.file, at: info.syntax.name.span, note: format!("the first `{name}` is here") }])
                .unwrap_or_default();
            self.raise(Raised { also, ..Raised::new(file, haptic.name.span, ids::HAPTIC_TWICE, message, ids::HAPTIC_TWICE.remedy()) });
            return;
        }
        let before = self.refusals.len();
        let checked = match &haptic.body {
            syn::HapticBody::Preset { preset, intensity } => {
                self.meter.charge(preset.text.len());
                if !words::HAPTIC_PRESETS.contains(&preset.text.as_str()) {
                    let presets = words::HAPTIC_PRESETS.iter().map(|p| format!("`\"{p}\"`")).collect::<Vec<_>>().join(", "); // unmetered: fixed list of 11 built-in preset names
                    let message = if self.visible_haptic_id(file, preset.text.as_str()).is_some() {
                        format!(
                            "`\"{}\"` is not a built-in haptic preset: a `{}` preset alias must reference one of the 11 built-in presets ({presets})",
                            preset.text,
                            words::HAPTIC
                        )
                    } else {
                        format!("`\"{}\"` is not a built-in haptic preset: choose one of {presets}", preset.text)
                    };
                    self.refuse(file, preset.span, ids::HAPTIC_PRESET, message, ids::HAPTIC_PRESET.remedy());
                }
                let mut intensity_val: Option<f64> = None;
                let mut intensity_span: Option<Span> = None;
                if let Some(expr) = intensity {
                    match haptic_pulse_number_literal(expr) {
                        Some(n) if n.is_finite() && (0.0..=1.0).contains(&n) => {
                            intensity_val = Some(n);
                            intensity_span = Some(expr.span);
                        }
                        Some(n) => {
                            let message = format!("`intensity={n}` is outside `0` to `1`: haptic intensity must be between `0` and `1`");
                            self.refuse(file, expr.span, ids::HAPTIC_INTENSITY, message, ids::HAPTIC_INTENSITY.remedy());
                        }
                        None => {
                            let message = format!("`{}=` must be a finite number literal from `0` to `1`", words::INTENSITY);
                            self.refuse(file, expr.span, ids::HAPTIC_INTENSITY, message, ids::HAPTIC_INTENSITY.remedy());
                        }
                    }
                }
                if !haptic.broken && self.refusals.len() == before {
                    Some(HapticDecl {
                        file: FileId(file),
                        span: haptic.span,
                        word: haptic.word,
                        name: haptic.name.clone(),
                        body: HapticDeclBody::Preset {
                            preset: preset.text.clone(),
                            preset_span: preset.span,
                            intensity: intensity_val,
                            intensity_span,
                        },
                    })
                } else {
                    None
                }
            }
            syn::HapticBody::Pattern { pulses } => {
                if pulses.is_empty() {
                    if !haptic.broken {
                        let message = format!(
                            "`{}` has no pulses beneath it: write at least one pulse line such as `0ms duration=20ms`",
                            words::HAPTIC
                        );
                        self.refuse(file, haptic.word, ids::HAPTIC_EMPTY, message, ids::HAPTIC_EMPTY.remedy());
                    }
                    None
                } else {
                    let timed = matches!(pulses.first().map(|pulse| pulse.at), Some(syn::FrameAt::Time(_)));
                    let checked_pulses = self.check_haptic_pulses(file, pulses, timed, "this haptic pattern");
                    if !haptic.broken && self.refusals.len() == before && !checked_pulses.is_empty() {
                        Some(HapticDecl {
                            file: FileId(file),
                            span: haptic.span,
                            word: haptic.word,
                            name: haptic.name.clone(),
                            body: HapticDeclBody::Pattern { timed, pulses: checked_pulses },
                        })
                    } else {
                        None
                    }
                }
            }
        };
        self.haptic_names.insert(name, self.haptics.len());
        self.haptics.push(HapticInfo { file, syntax: haptic, exported, package_visible, checked });
    }

    /// Resolve a quoted preset name written in an action `haptic "<name>"` or
    /// test `expect [not] haptic "<name>"`: returns the built-in preset name
    /// and any declared default intensity from a top-level preset alias.
    pub(super) fn resolve_haptic_preset(&mut self, file: usize, span: Span, lit: &str) -> Option<(String, Option<f64>)> {
        self.meter.charge(lit.len());
        if words::HAPTIC_PRESETS.contains(&lit) {
            return Some((lit.to_string(), None));
        }
        if let Some(idx) = self.visible_haptic_id(file, lit) {
            let (decl_file, name_span, resolved) = {
                let info = self.haptics.get(idx)?;
                let resolved = match info.checked.as_ref() {
                    Some(HapticDecl {
                        body: HapticDeclBody::Preset { preset, intensity, .. },
                        ..
                    }) => Some(Ok((preset.clone(), *intensity))),
                    Some(HapticDecl { body: HapticDeclBody::Pattern { .. }, .. }) => Some(Err(())),
                    None => None,
                };
                (info.file, info.syntax.name.span, resolved)
            };
            return match resolved {
                Some(Ok(found)) => Some(found),
                Some(Err(())) => {
                    let message = format!(
                        "`\"{lit}\"` is a multi-pulse `{}` pattern, not a preset: use `{} \"{lit}\"` inside a `{}` block, or pass a built-in preset or `{}` preset alias here",
                        words::HAPTIC,
                        words::HAPTIC,
                        words::KEYFRAMES,
                        words::HAPTIC
                    );
                    let also = vec![Seen {
                        file: decl_file,
                        at: name_span,
                        note: format!("`{lit}` is declared as a multi-pulse pattern here"),
                    }];
                    self.raise(Raised { also, ..Raised::new(file, span, ids::HAPTIC_PRESET, message, ids::HAPTIC_PRESET.remedy()) });
                    None
                }
                None => None,
            };
        }
        if self.tops_lost || self.broken_tops.contains(lit) {
            return None;
        }
        let presets = words::HAPTIC_PRESETS.iter().map(|p| format!("`\"{p}\"`")).collect::<Vec<_>>().join(", "); // unmetered: fixed list of 11 built-in preset names
        let message = format!("`\"{lit}\"` is not a built-in haptic preset or declared `{}` alias: choose one of {presets}", words::HAPTIC);
        self.refuse(file, span, ids::HAPTIC_PRESET, message, ids::HAPTIC_PRESET.remedy());
        None
    }

    /// Each block, checked once every function's body is: a frame's value
    /// may call one.
    pub(super) fn keyframes_blocks(&mut self) {
        if self.keyframes.is_empty() {
            return;
        }
        let (host_tag_components, deferred_flat_blocks) = self.collect_host_tag_headings();
        for index in self.meter.each(0..self.keyframes.len()) {
            let Some(info) = self.keyframes.get(index) else { continue };
            let (file, syntax) = (info.file, info.syntax);
            let checked = self.keyframes_block(index, file, syntax, &host_tag_components, &deferred_flat_blocks);
            if let Some(info) = self.keyframes.get_mut(index) {
                info.checked = checked;
            }
        }
    }

    /// For each component whose view contains at least one host-read library
    /// tag, keyable engine tag, or graphics tag (`shader`, `model3d`,
    /// `scene3d`) with a literal `id="..."`, collects the set of declared
    /// `keyframes` block names referenced by that component's elements or
    /// `animator` together with those target `id`s. Also collects any flat
    /// `keyframes` block names referenced directly by a `<shader>`, `<model3d>`,
    /// or `<scene3d>` element so their frame keys are deferred until graphics
    /// contracts are checked.
    #[allow(clippy::type_complexity)]
    fn collect_host_tag_headings(&self) -> (Vec<(HashSet<&'a str>, HashSet<&'a str>)>, HashSet<&'a str>) {
        let mut scoped: Vec<(HashSet<&'a str>, HashSet<&'a str>)> = Vec::new();
        let mut deferred_flat: HashSet<&'a str> = HashSet::new();
        let has_deferred_tag = (0..self.tags.len()).any(|idx| { // unmetered: tags declared by shipped libraries
            self.tags.get(idx).is_some_and(super::tags::TagInfo::has_keyable)
                || self.is_shader_tag(idx)
                || self.is_model3d_tag(idx)
                || self.is_scene3d_tag(idx)
        });
        if !has_deferred_tag {
            return (scoped, deferred_flat);
        }
        let record_blocks = |comp_file: usize, written: &'a str, blocks: &mut HashSet<&'a str>, has_blocks: &mut bool| {
            for part in parts(written, Span::default(), false) { // unmetered: charged as the attribute text was read
                if self.visible_keyframes_id(comp_file, part.text).is_some() {
                    blocks.insert(part.text);
                    *has_blocks = true;
                }
            }
        };
        for component in self.meter.each(0..self.components.len()) {
            let Some(info) = self.components.get(component) else { continue };
            let Some(nodes) = info.view_syntax else { continue };
            let mut ids: HashSet<&'a str> = HashSet::new();
            let mut has_ids = false;
            let mut blocks: HashSet<&'a str> = HashSet::new();
            let mut has_blocks = false;
            let mut stack: Vec<&'a syn::Node> = nodes.iter().collect(); // unmetered: charged as popped below
            while let Some(node) = stack.pop() {
                self.meter.charge(1);
                if self.meter.out() {
                    break;
                }
                match node {
                    syn::Node::Element(el) => {
                        if el.tag.text == words::SVG {
                            continue;
                        }
                        if let Some(declared) = self.library_tag_of(component, el) {
                            let is_graphics = self.is_shader_tag(declared)
                                || self.is_model3d_tag(declared)
                                || self.is_scene3d_tag(declared);
                            let is_keyable = self.tags.get(declared).is_some_and(super::tags::TagInfo::has_keyable);
                            if is_keyable || is_graphics {
                                for attr in self.meter.each(&el.attributes) {
                                    if attr.name.text == words::ID
                                        && let syn::ExprKind::Text(id) = &attr.value.kind
                                    {
                                        ids.insert(id.as_str());
                                        has_ids = true;
                                    } else if is_graphics
                                        && matches!(attr.name.text.as_str(), words::ANIMATION | words::ENTER_ANIMATION | words::EXIT_ANIMATION)
                                        && let syn::ExprKind::Text(written) = &attr.value.kind
                                    {
                                        self.meter.charge(written.len());
                                        record_blocks(info.file, written.as_str(), &mut blocks, &mut has_blocks);
                                        for part in parts(written.as_str(), Span::default(), false) { // unmetered: charged above
                                            if self.visible_keyframes_id(info.file, part.text).is_some() {
                                                deferred_flat.insert(part.text);
                                            }
                                        }
                                    }
                                }
                                stack.extend(el.children.iter()); // unmetered: charged as popped above
                                continue;
                            }
                        }
                        for attr in self.meter.each(&el.attributes) {
                            if matches!(attr.name.text.as_str(), words::ANIMATION | words::ENTER_ANIMATION | words::EXIT_ANIMATION)
                                && let syn::ExprKind::Text(written) = &attr.value.kind
                            {
                                self.meter.charge(written.len());
                                record_blocks(info.file, written.as_str(), &mut blocks, &mut has_blocks);
                            }
                        }
                        stack.extend(el.children.iter()); // unmetered: charged as popped above
                    }
                    syn::Node::If { then, otherwise, .. } | syn::Node::IfCase { then, otherwise, .. } => {
                        stack.extend(then.iter()); // unmetered: charged as popped above
                        if let Some(otherwise) = otherwise {
                            stack.extend(otherwise.nodes.iter()); // unmetered: charged as popped above
                        }
                    }
                    syn::Node::For { body, .. } => stack.extend(body.iter()), // unmetered: charged as popped above
                    syn::Node::Match { cases, .. } => {
                        for case in self.meter.each(cases) {
                            stack.extend(case.nodes.iter()); // unmetered: charged as popped above
                        }
                    }
                }
            }
            if !has_ids {
                continue;
            }
            if let Some(animator) = info.animator_syntax {
                for layer in self.meter.each(&animator.layers) {
                    for line in self.meter.each(&layer.lines) {
                        for attr in self.meter.each(&line.attributes) {
                            if attr.name.text == words::ANIMATION
                                && let syn::ExprKind::Text(written) = &attr.value.kind
                            {
                                self.meter.charge(written.len());
                                record_blocks(info.file, written.as_str(), &mut blocks, &mut has_blocks);
                            }
                        }
                        for entry in self.meter.each(&line.entries) {
                            for attr in self.meter.each(&entry.attributes) {
                                if attr.name.text == words::ANIMATION
                                    && let syn::ExprKind::Text(written) = &attr.value.kind
                                {
                                    self.meter.charge(written.len());
                                    record_blocks(info.file, written.as_str(), &mut blocks, &mut has_blocks);
                                }
                            }
                        }
                    }
                }
            }
            if has_blocks {
                scoped.push((blocks, ids));
            }
        }
        (scoped, deferred_flat)
    }

    /// One block: its frames, their keys and its work area. `None` when
    /// anything in it is refused, by the reader or here.
    fn keyframes_block(
        &mut self,
        block_index: usize,
        file: usize,
        syntax: &'a syn::Keyframes,
        host_tag_components: &[(HashSet<&'a str>, HashSet<&'a str>)],
        deferred_flat_blocks: &HashSet<&'a str>,
    ) -> Option<KeyframesDecl> {
        let before = self.refusals.len();
        // Its first frame read, under a heading, bare `haptic`, or flat, says
        // whether it is in times: a heading whose frames were all refused gives none.
        let mut first: Option<&syn::Frame> = None;
        for frame in self.meter.each(syntax.frames.iter().chain(syntax.headings.iter().flat_map(|heading| heading.frames.iter())).chain(syntax.haptics.iter().flat_map(|track| track.pulses.iter()))) {
            if first.is_none_or(|earliest| frame.span.start < earliest.span.start) {
                first = Some(frame);
            }
        }
        let timed = match first {
            Some(frame) => matches!(frame.at, syn::FrameAt::Time(_)),
            None => syntax
                .haptics
                .first()
                .and_then(|track| track.reference.as_ref())
                .and_then(|target| self.visible_haptic_id(file, target.text.as_str()))
                .and_then(|idx| self.haptics.get(idx))
                .and_then(|info| info.checked.as_ref())
                .is_some_and(|decl| matches!(decl.body, HapticDeclBody::Pattern { timed: true, .. })),
        };
        // A block the reader refused a line of is not judged as a whole.
        if !syntax.broken {
            self.headings_mixed(file, syntax);
        }
        // Its cue, the frame's head it is written on, and where its name
        // is: one in the block, under a heading or not.
        let mut cue: Option<(Cue, Span, Span)> = None;
        let block_name = syntax.name.text.as_str();
        let defer_flat = !syntax.frames.is_empty() && (self.read_refused || deferred_flat_blocks.contains(block_name));
        let frames = self.frames_of(file, syntax, &syntax.frames, timed, None, defer_flat, &mut cue);
        let mut headings: Vec<HeadingDecl> = Vec::new();
        let mut deferred_here: Vec<usize> = Vec::new();
        for heading in self.meter.each(&syntax.headings) {
            let id = heading.name.text.as_str();
            if let Some(first) = self.meter.each(&syntax.headings).find(|other| other.name.text == id) {
                if first.span != heading.span {
                    let (name, block) = (id, syntax.name.text.as_str());
                    let message = format!("`\"{name}\"` heads another part of `{block}` already: a block names each element once");
                    let also = vec![Seen { file, at: first.name.span, note: format!("the first `\"{name}\"` is here") }];
                    self.raise(Raised { also, ..Raised::new(file, heading.name.span, ids::KEYFRAMES_HEADING_TWICE, message, ids::KEYFRAMES_HEADING_TWICE.remedy()) });
                    continue;
                }
            }
            // When this block and heading `id` match a host-read tag in the
            // same component (or when the reader refused a line elsewhere so a
            // `use` or view holding a host-read tag may be missing), defer
            // heading keys until target resolution.
            let block_name = syntax.name.text.as_str();
            let defer_keys = self.read_refused
                || self.meter.each(host_tag_components).any(|(blocks, ids)| blocks.contains(block_name) && ids.contains(id));
            let frames = self.frames_of(file, syntax, &heading.frames, timed, Some(id), defer_keys, &mut cue);
            if defer_keys {
                deferred_here.push(headings.len());
            }
            headings.push(HeadingDecl { span: heading.span, id: heading.name.clone(), frames, from: None, to: None });
        }
        let (haptic, haptic_broken) = self.check_haptic_tracks(file, syntax, timed);
        let length = timed.then(|| {
            let last = |frames: &[FrameDecl]| frames.iter().map(|frame| frame.at).fold(0.0, f64::max); // unmetered: each frame charged as it was read
            let visual = headings.iter().map(|heading| last(&heading.frames)).fold(last(&frames), f64::max); // unmetered: each heading charged as it was read
            let haptic_end = haptic
                .as_ref()
                .map(|track| track.pulses.iter().map(|p| (p.at + f64::from(p.duration_ms)).max(0.0)).fold(0.0, f64::max)) // unmetered: each pulse charged as it was read
                .unwrap_or(0.0);
            visual.max(haptic_end)
        });
        let (fps, quantize, quantize_alone) = self.frame_rate(file, syntax);
        // Each heading's range, once the block's length is known.
        for decl in self.meter.each(headings.iter_mut()) {
            let Some(written) = self.meter.each(&syntax.headings).find(|heading| heading.span == decl.span) else { continue };
            let (from, to) = self.heading_range(file, written, timed, length);
            decl.from = from;
            decl.to = to;
            self.visibility_in_range(file, decl, timed);
        }
        let (work_start, work_end) = self.work_area(file, syntax, length);
        if let Some((cue, head, _)) = &cue {
            self.cue_plays(file, syntax, cue, *head, length, work_start, work_end);
        }
        if syntax.broken || haptic_broken || self.refusals.len() > before {
            return None;
        }
        if defer_flat {
            self.deferred_flat_blocks.push(block_index);
        }
        for heading_index in self.meter.each(deferred_here) {
            self.deferred_headings.push((block_index, heading_index));
        }
        let cued = cue.as_ref().map(|(cue, head, _)| (cue.at, *head));
        let off_frame = fps.map_or_else(Vec::new, |fps| self.off_frame(syntax, fps, timed, length, (work_start, work_end), cued));
        let cue = cue.map(|(cue, _, _)| cue);
        Some(KeyframesDecl { file: out::FileId(file), span: syntax.span, name: syntax.name.clone(), timed, frames, headings, haptic, work_start, work_end, fps, quantize, off_frame, quantize_alone, cue })
    }

    /// Check the optional bare `haptic` sensory track (or `haptic "<name>"`
    /// pattern reference) inside a `keyframes` block. Returns `(track, broken)`,
    /// where `broken` is `true` when a referenced top-level `haptic` declaration
    /// was already refused or unread, so this `keyframes` block skips cascading
    /// downstream refusals.
    fn check_haptic_tracks(&mut self, file: usize, syntax: &'a syn::Keyframes, timed: bool) -> (Option<HapticTrackDecl>, bool) {
        let Some(first) = syntax.haptics.first() else {
            return (None, false);
        };
        for extra in self.meter.each(syntax.haptics.iter().skip(1)) {
            let message = format!("`{}` already has a `{}` track: a block holds at most one", syntax.name.text, words::HAPTIC);
            let also = vec![Seen { file, at: first.word, note: format!("the first `{}` heading is here", words::HAPTIC) }];
            self.raise(Raised { also, ..Raised::new(file, extra.word, ids::HAPTIC_HEADING_TWICE, message, ids::HAPTIC_HEADING_TWICE.remedy()) });
        }
        for attr in self.meter.each(&first.attributes) {
            let message = format!("`{}` takes no attributes on its heading line", words::HAPTIC);
            self.refuse(file, attr.name.span, ids::HAPTIC_HEADING_ATTR, message, ids::HAPTIC_HEADING_ATTR.remedy());
        }
        if let Some(target) = &first.reference {
            self.meter.charge(target.text.len());
            let Some(idx) = self.visible_haptic_id(file, target.text.as_str()) else {
                if self.tops_lost || self.broken_tops.contains(target.text.as_str()) {
                    return (None, true);
                }
                let message = format!("no top-level `{}` pattern named `\"{}\"` is declared in this Experience", words::HAPTIC, target.text);
                self.refuse(file, target.span, ids::HAPTIC_PATTERN, message, ids::HAPTIC_PATTERN.remedy());
                return (None, false);
            };
            enum PatternLookup {
                Pattern { decl_file: FileId, pattern_timed: bool, pulse_count: usize, name_span: Span },
                Preset { decl_file: usize, name_span: Span },
                Broken,
            }
            let lookup = match self.haptics.get(idx) {
                Some(info) => match info.checked.as_ref() {
                    Some(HapticDecl {
                        file: decl_file,
                        body: HapticDeclBody::Pattern { timed: pattern_timed, pulses },
                        ..
                    }) => PatternLookup::Pattern {
                        decl_file: *decl_file,
                        pattern_timed: *pattern_timed,
                        pulse_count: pulses.len(),
                        name_span: info.syntax.name.span,
                    },
                    Some(HapticDecl { body: HapticDeclBody::Preset { .. }, .. }) => PatternLookup::Preset {
                        decl_file: info.file,
                        name_span: info.syntax.name.span,
                    },
                    None => PatternLookup::Broken,
                },
                None => PatternLookup::Broken,
            };
            return match lookup {
                PatternLookup::Pattern { decl_file, pattern_timed, pulse_count, name_span } => {
                    if pattern_timed != timed {
                        let (block_kind, pattern_kind) = if timed { ("times", "percents") } else { ("percents", "times") };
                        let message = format!(
                            "this block's frames are {block_kind}, and haptic pattern `\"{}\"` uses {pattern_kind}: a block's frames and haptic pulses must use the same units",
                            target.text
                        );
                        let also = vec![Seen {
                            file: decl_file.0,
                            at: name_span,
                            note: format!("`{}` is declared here", target.text),
                        }];
                        self.raise(Raised { also, ..Raised::new(file, target.span, ids::KEYFRAMES_MIXED, message, ids::KEYFRAMES_MIXED.remedy()) });
                        return (None, false);
                    }
                    if !self.meter.charge(pulse_count) {
                        return (None, true);
                    }
                    let pulses = match self.haptics.get(idx).and_then(|info| info.checked.as_ref()) {
                        Some(HapticDecl { body: HapticDeclBody::Pattern { pulses, .. }, .. }) => Arc::clone(pulses),
                        _ => return (None, true),
                    };
                    (
                        Some(HapticTrackDecl {
                            span: first.span,
                            word: first.word,
                            reference: Some(target.clone()),
                            pulses_file: decl_file,
                            pulses,
                        }),
                        false,
                    )
                }
                PatternLookup::Preset { decl_file, name_span } => {
                    let message = format!(
                        "`\"{}\"` is a `{}` preset alias, not a multi-pulse pattern: use `{} \"{}\"` in an action, or reference a multi-pulse `{}` pattern inside `{}`",
                        target.text,
                        words::HAPTIC,
                        words::HAPTIC,
                        target.text,
                        words::HAPTIC,
                        words::KEYFRAMES
                    );
                    let also = vec![Seen {
                        file: decl_file,
                        at: name_span,
                        note: format!("`{}` is declared as a preset alias here", target.text),
                    }];
                    self.raise(Raised { also, ..Raised::new(file, target.span, ids::HAPTIC_PATTERN, message, ids::HAPTIC_PATTERN.remedy()) });
                    (None, false)
                }
                PatternLookup::Broken => (None, true),
            };
        }
        if first.pulses.is_empty() {
            if !syntax.broken {
                let message = format!("`{}` has no pulses beneath it: write at least one pulse line such as `0ms duration=20ms`", words::HAPTIC);
                self.refuse(file, first.word, ids::HAPTIC_EMPTY, message, ids::HAPTIC_EMPTY.remedy());
            }
            return (None, false);
        }
        let pulses = self.check_haptic_pulses(file, &first.pulses, timed, "this block");
        (
            Some(HapticTrackDecl {
                span: first.span,
                word: first.word,
                reference: None,
                pulses_file: FileId(file),
                pulses,
            }),
            false,
        )
    }

    /// Validate a sequence of haptic pulse lines (used by both top-level
    /// `haptic <name>` multi-pulse patterns and inline `keyframes` `haptic` tracks).
    fn check_haptic_pulses(&mut self, file: usize, pulses_syn: &'a [syn::Frame], timed: bool, subject: &str) -> Arc<[HapticPulseDecl]> {
        let mut pulses: Vec<HapticPulseDecl> = Vec::new();
        for pulse in self.meter.each(pulses_syn) {
            let at = match (pulse.at, timed) {
                (syn::FrameAt::Time(t), true) => t,
                (syn::FrameAt::Percent(p), false) => p,
                (_, _) => {
                    let (first_kind, this_kind) = if timed { ("a time", "a percent") } else { ("a percent", "a time") };
                    let message = format!("{subject}'s first frame is {first_kind}, and this one is {this_kind}: all pulses must be percents or all times");
                    self.refuse(file, pulse.head, ids::KEYFRAMES_MIXED, message, ids::KEYFRAMES_MIXED.remedy());
                    continue;
                }
            };
            let mut duration: Option<(u32, Span)> = None;
            let mut intensity: Option<(f32, Span)> = None;
            let mut bad_attr = false;
            for attr in self.meter.each(&pulse.attributes) {
                let name = attr.name.text.as_str();
                if name == words::MOVE_DURATION {
                    if duration.is_some() {
                        let message = format!("`{}=` is written twice on this pulse", words::MOVE_DURATION);
                        self.refuse(file, attr.name.span, ids::HAPTIC_DURATION, message, ids::HAPTIC_DURATION.remedy());
                        bad_attr = true;
                        continue;
                    }
                    match haptic_pulse_duration_ms(&attr.value) {
                        Some(ms) => duration = Some((ms, attr.value.span)),
                        None => {
                            let message = format!("`{}=` must be a positive time literal from `1ms` to `10000ms`", words::MOVE_DURATION);
                            self.refuse(file, attr.value.span, ids::HAPTIC_DURATION, message, ids::HAPTIC_DURATION.remedy());
                            bad_attr = true;
                        }
                    }
                } else if name == words::INTENSITY {
                    if intensity.is_some() {
                        let message = format!("`{}=` is written twice on this pulse", words::INTENSITY);
                        self.refuse(file, attr.name.span, ids::HAPTIC_INTENSITY, message, ids::HAPTIC_INTENSITY.remedy());
                        bad_attr = true;
                        continue;
                    }
                    match haptic_pulse_number_literal(&attr.value) {
                        Some(n) if n.is_finite() && (0.0..=1.0).contains(&n) => intensity = Some((n as f32, attr.value.span)),
                        _ => {
                            let message = format!("`{}=` must be a finite number from `0` to `1`", words::INTENSITY);
                            self.refuse(file, attr.value.span, ids::HAPTIC_INTENSITY, message, ids::HAPTIC_INTENSITY.remedy());
                            bad_attr = true;
                        }
                    }
                } else {
                    let message = format!("`{name}` is not a valid attribute on a `{}` pulse: only `{}=` and `{}=` are allowed", words::HAPTIC, words::MOVE_DURATION, words::INTENSITY);
                    self.refuse(file, attr.name.span, ids::HAPTIC_ATTR, message, ids::HAPTIC_ATTR.remedy());
                    bad_attr = true;
                }
            }
            let Some((duration_ms, duration_span)) = duration else {
                if !bad_attr {
                    let message = format!("this `{}` pulse is missing `{}=`: write a duration between `1ms` and `10000ms`", words::HAPTIC, words::MOVE_DURATION);
                    self.refuse(file, pulse.head, ids::HAPTIC_DURATION, message, ids::HAPTIC_DURATION.remedy());
                }
                continue;
            };
            if let Some(prev) = pulses.last() {
                if at <= prev.at {
                    let message = format!(
                        "`{}` is not after the previous pulse at `{}`: pulses under `{}` must be in strictly increasing order",
                        spelled_at(at, timed),
                        spelled_at(prev.at, timed),
                        words::HAPTIC
                    );
                    self.refuse(file, pulse.head, ids::HAPTIC_ORDER, message, ids::HAPTIC_ORDER.remedy());
                    continue;
                }
                if timed && at < prev.at + f64::from(prev.duration_ms) {
                    let prev_end = prev.at + f64::from(prev.duration_ms);
                    let message = format!(
                        "`{}` overlaps the previous pulse (which ends at `{}`)",
                        spelled_at(at, true),
                        spelled_at(prev_end, true)
                    );
                    self.refuse(file, pulse.head, ids::HAPTIC_OVERLAP, message, ids::HAPTIC_OVERLAP.remedy());
                    continue;
                }
            }
            let (intensity_val, intensity_span) = match intensity {
                Some((v, sp)) => (v, Some(sp)),
                None => (0.5, None),
            };
            pulses.push(HapticPulseDecl {
                span: pulse.span,
                head: pulse.head,
                at,
                duration_ms,
                duration_span,
                intensity: intensity_val,
                intensity_span,
            });
        }
        Arc::from(pulses)
    }

    /// Each line of a block unlike its first: a frame under no heading in
    /// a block whose first line is a heading, or a heading in a block
    /// whose first line is a frame (`keyframes.headings_mixed`).
    fn headings_mixed(&mut self, file: usize, syntax: &'a syn::Keyframes) {
        let (Some(frame), Some(heading)) = (syntax.frames.first(), syntax.headings.first()) else { return };
        if heading.span.start < frame.span.start {
            for frame in self.meter.each(&syntax.frames) {
                let message = "this block's first line is a heading, and this frame is under none: a block's lines are all headings or all frames";
                self.refuse(file, frame.head, ids::KEYFRAMES_HEADINGS_MIXED, message.to_string(), ids::KEYFRAMES_HEADINGS_MIXED.remedy());
            }
        } else {
            for heading in self.meter.each(&syntax.headings) {
                let message = "this block's first line is a frame, and this is a heading: a block's lines are all headings or all frames";
                self.refuse(file, heading.name.span, ids::KEYFRAMES_HEADINGS_MIXED, message.to_string(), ids::KEYFRAMES_HEADINGS_MIXED.remedy());
            }
        }
    }

    /// `frames`, of the block `syntax` in times when `timed`, under the
    /// heading of `id` or under none, checked: each frame's keys, earliest
    /// first. A frame's `cue=` is read into `cue`, the block's one; a
    /// second is refused (`keyframes.cue_twice`), and a line of a cue
    /// alone is no frame.
    #[allow(clippy::too_many_arguments)]
    fn frames_of(&mut self, file: usize, syntax: &'a syn::Keyframes, written: &'a [syn::Frame], timed: bool, id: Option<&str>, defer_keys: bool, cue: &mut Option<(Cue, Span, Span)>) -> Vec<FrameDecl> {
        let mut frames: Vec<FrameDecl> = Vec::new();
        // Each property keyed so far, at its time, and where.
        let mut keyed: Vec<(f64, &'a str, Span)> = Vec::new();
        for frame in self.meter.each(written) {
            let at = match (frame.at, timed) {
                (syn::FrameAt::Time(time), true) => time,
                (syn::FrameAt::Percent(percent), false) => percent,
                (_, _) => {
                    let (first, this) = if timed { ("a time", "a percent") } else { ("a percent", "a time") };
                    let message = format!("this block's first frame is {first}, and this one is {this}: a block's frames are all percents or all times");
                    self.refuse(file, frame.head, ids::KEYFRAMES_MIXED, message, ids::KEYFRAMES_MIXED.remedy());
                    continue;
                }
            };
            let mut curve = None;
            let mut keys = Vec::new();
            // Whether the line writes anything but a cue: a line of a cue
            // alone is no frame, and does not make the block longer.
            let mut framed = false;
            for attribute in self.meter.each(&frame.attributes) {
                let name = attribute.name.text.as_str();
                if name == words::CUE {
                    if let Some((_, _, first)) = cue.as_ref() {
                        let first = *first;
                        let message = format!("`{}` has a second `{}=` here: a block holds one", syntax.name.text, words::CUE);
                        let also = vec![Seen { file, at: first, note: format!("its first `{}=` is here", words::CUE) }];
                        self.raise(Raised { also, ..Raised::new(file, attribute.name.span, ids::KEYFRAMES_CUE_TWICE, message, ids::KEYFRAMES_CUE_TWICE.remedy()) });
                        continue;
                    }
                    let syn::ExprKind::Text(named) = &attribute.value.kind else {
                        let message = format!("a `{}=` names its time with quoted text: `{}=\"landed\"`", words::CUE, words::CUE);
                        self.refuse(file, attribute.value.span, ids::VALUE_UNQUOTED, message, ids::VALUE_UNQUOTED.remedy());
                        continue;
                    };
                    self.meter.charge(named.len());
                    *cue = Some((Cue { span: attribute.span, name: named.clone(), at }, frame.head, attribute.name.span));
                    continue;
                }
                framed = true;
                if name == words::TIMING_FUNCTION {
                    if !defer_keys {
                        curve = self.curve_value(file, &attribute.value);
                    }
                    continue;
                }
                if defer_keys {
                    if let Some((_, _, first)) = self.meter.each(&keyed).find(|(time, property, _)| *time == at && *property == name) {
                        let first = *first;
                        let message = match id {
                            Some(id) => format!(
                                "`{name}` is keyed twice at `{}` under `\"{id}\"`: a property of an element has one value at each time of a block",
                                spelled_at(at, timed)
                            ),
                            None => format!("`{name}` is keyed twice at `{}`: a property has one value at each time of a block", spelled_at(at, timed)),
                        };
                        let also = vec![Seen { file, at: first, note: format!("`{name}` is keyed here first") }];
                        self.raise(Raised { also, ..Raised::new(file, attribute.name.span, ids::KEYFRAMES_KEY_TWICE, message, ids::KEYFRAMES_KEY_TWICE.remedy()) });
                        continue;
                    }
                    keyed.push((at, name, attribute.name.span));
                    continue;
                }
                if !words::KEYED.contains(&name) { // unmetered: a fixed list of words
                    self.unkeyed(file, &attribute.name);
                    continue;
                }
                if let Some((_, _, first)) = self.meter.each(&keyed).find(|(time, property, _)| *time == at && *property == name) {
                    let first = *first;
                    let message = match id {
                        Some(id) => format!(
                            "`{name}` is keyed twice at `{}` under `\"{id}\"`: a property of an element has one value at each time of a block",
                            spelled_at(at, timed)
                        ),
                        None => format!("`{name}` is keyed twice at `{}`: a property has one value at each time of a block", spelled_at(at, timed)),
                    };
                    let also = vec![Seen { file, at: first, note: format!("`{name}` is keyed here first") }];
                    self.raise(Raised { also, ..Raised::new(file, attribute.name.span, ids::KEYFRAMES_KEY_TWICE, message, ids::KEYFRAMES_KEY_TWICE.remedy()) });
                    continue;
                }
                keyed.push((at, name, attribute.name.span));
                // `border-radius` places its one to four values onto its
                // four corner longhands, with a later shorthand or corner
                // key in the same frame winning per corner.
                if name == words::BORDER_RADIUS {
                    if let Some(value) = self.key_value(file, name, &attribute.value) {
                        for (corner, longhand) in (0u8..).zip(words::BORDER_RADIUS_CORNERS) { // unmetered: four corners
                            let part = match &value {
                                Keyed::Written(shown) => match self.side_of(shown, corner) {
                                    Some(part) => Keyed::Written(part),
                                    None => continue,
                                },
                                Keyed::Worked(expr) => Keyed::Worked(expr.clone()),
                            };
                            self.meter.charge(longhand.len());
                            keys.retain(|placed: &KeyDecl| placed.property != longhand); // unmetered: one frame's keys
                            keys.push(KeyDecl { span: attribute.span, property: longhand.to_string(), value: KeyValue::Look(part) });
                        }
                    }
                    continue;
                }
                // A part's paint is read by SVG's grammar, the rest, its
                // moves too, by the look's ([`super::stored_move`]).
                let value = if name == words::PATH_DATA {
                    self.path_key_value(file, &attribute.value)
                } else if words::PART_PAINT_KEYED.contains(&name) { // unmetered: a fixed list of words
                    self.part_key_value(file, name, &attribute.value)
                } else {
                    self.key_value(file, name, &attribute.value).map(KeyValue::Look)
                };
                if let Some(value) = value {
                    if words::BORDER_RADIUS_CORNERS.contains(&name) { // unmetered: four corners
                        keys.retain(|placed: &KeyDecl| placed.property != name); // unmetered: one frame's keys
                    }
                    keys.push(KeyDecl { span: attribute.span, property: name.to_string(), value });
                }
            }
            if framed {
                frames.push(FrameDecl { span: frame.span, at, curve, keys });
            }
        }
        // When a group of frames keys both a border shorthand (`border-width`
        // or `border-color`) and any of its side longhands, expand the
        // shorthand into its four sides (keeping later keys in the same frame
        // winning per side) so each engine record gets one unified track.
        for (shorthand, sides) in [("border-width", words::BORDER_WIDTH_SIDES), ("border-color", words::BORDER_COLOR_SIDES)] { // unmetered: two groups
            let has_shorthand = frames.iter().any(|frame| frame.keys.iter().any(|key| key.property == shorthand)); // unmetered: charged as each key was read
            let has_side = frames.iter().any(|frame| frame.keys.iter().any(|key| sides.contains(&key.property.as_str()))); // unmetered: charged as each key was read
            if !has_shorthand || !has_side {
                continue;
            }
            for frame in self.meter.each(frames.iter_mut()) {
                let mut expanded: Vec<KeyDecl> = Vec::new();
                for key in self.meter.each(std::mem::take(&mut frame.keys)) {
                    if key.property == shorthand {
                        for longhand in sides { // unmetered: four sides
                            self.meter.charge(longhand.len());
                            expanded.retain(|placed| placed.property != longhand); // unmetered: one frame's keys
                            expanded.push(KeyDecl { span: key.span, property: longhand.to_string(), value: key.value.clone() });
                        }
                    } else {
                        if sides.contains(&key.property.as_str()) { // unmetered: four sides
                            expanded.retain(|placed| placed.property != key.property); // unmetered: one frame's keys
                        }
                        expanded.push(key);
                    }
                }
                frame.keys = expanded;
            }
        }
        self.meter.charge(frames.len());
        frames.sort_by(|a, b| a.at.total_cmp(&b.at)); // unmetered: charged above
        frames
    }

    /// Resolves a heading of `block` whose keys were deferred for a host-read
    /// tag (`self.deferred_headings`) as an element heading before any
    /// non-recording element or SVG part reads its frames. Returns `false`
    /// when resolving that heading raised refusals.
    pub(super) fn undefer_heading(&mut self, block: usize, heading: usize) -> bool {
        let pair = (block, heading);
        if let Some(at) = self.deferred_headings.iter().position(|entry| *entry == pair) { // unmetered: the headings put off, few, each charged as it was read
            self.deferred_headings.remove(at);
            if !self.resolve_deferred_element_heading(block, heading) {
                self.deferred_failed.insert(pair);
                return false;
            }
            return true;
        }
        !self.deferred_failed.contains(&pair)
    }

    /// Whether `(block, heading)` is still waiting on deferred key checking.
    pub(super) fn is_heading_deferred(&self, block: usize, heading: usize) -> bool {
        self.deferred_headings.contains(&(block, heading)) // unmetered: debug-assert invariant check over few deferred headings
    }

    /// Resolves a heading whose keys were deferred during `keyframes_blocks`
    /// as an ordinary element heading (when it resolved to a view element or
    /// was never resolved to a host-read tag): checks each attribute as a look
    /// or SVG property, populates `heading.frames`, and runs
    /// `visibility_in_range`. Returns `true` when no new refusals were raised.
    pub(super) fn resolve_deferred_element_heading(&mut self, keyframes_idx: usize, heading_idx: usize) -> bool {
        let Some((file, syntax, timed, heading_span)) = self.keyframes.get(keyframes_idx).and_then(|info| {
            let block = info.checked.as_ref()?;
            let heading = block.headings.get(heading_idx)?;
            Some((info.file, info.syntax, block.timed, heading.span))
        }) else {
            return true;
        };
        let Some(written) = self.meter.each(&syntax.headings).find(|h| h.span == heading_span) else { return true };
        let before = self.refusals.len();
        let mut cue = None;
        let frames = self.frames_of(file, syntax, &written.frames, timed, Some(written.name.text.as_str()), false, &mut cue);
        let heading_copy = if let Some(heading) = self
            .keyframes
            .get_mut(keyframes_idx)
            .and_then(|info| info.checked.as_mut())
            .and_then(|block| block.headings.get_mut(heading_idx))
        {
            heading.frames = frames;
            Some(heading.clone())
        } else {
            None
        };
        if let Some(heading) = &heading_copy {
            self.visibility_in_range(file, heading, timed);
        }
        self.refusals.len() == before
    }

    /// Resolves a flat `keyframes` block whose frame keys were deferred for a
    /// `<shader>`, `<model3d>`, or `<scene3d>` element before any plain box
    /// element or SVG part inspects its frames.
    pub(super) fn undefer_flat_block(&mut self, block: usize) -> bool {
        if let Some(at) = self.deferred_flat_blocks.iter().position(|&entry| entry == block) { // unmetered: few deferred flat blocks, charged when deferred
            self.deferred_flat_blocks.remove(at);
            if !self.resolve_deferred_flat_block(block) {
                self.deferred_flat_failed.insert(block);
                return false;
            }
            return true;
        }
        !self.deferred_flat_failed.contains(&block)
    }

    /// Resolves a flat `keyframes` block whose keys were deferred during
    /// `keyframes_blocks` as an ordinary element block.
    pub(super) fn resolve_deferred_flat_block(&mut self, keyframes_idx: usize) -> bool {
        let Some((file, syntax, timed)) = self.keyframes.get(keyframes_idx).and_then(|info| {
            let block = info.checked.as_ref()?;
            Some((info.file, info.syntax, block.timed))
        }) else {
            return true;
        };
        let before = self.refusals.len();
        let mut cue = None;
        let frames = self.frames_of(file, syntax, &syntax.frames, timed, None, false, &mut cue);
        if let Some(block) = self.keyframes.get_mut(keyframes_idx).and_then(|info| info.checked.as_mut()) {
            block.frames = frames;
        }
        self.refusals.len() == before
    }

    /// Checks a `keyframes` animation (own flat/headed animation or joined
    /// heading) against a `<shader>`, `<model3d>`, or `<scene3d>` contract.
    /// Separates graphics-specific keys (`frames`) from co-authored CSS box
    /// keys (`box_frames`), validates value types and ranges, and checks
    /// overlap against earlier joins on the same element.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn check_graphics_animation(
        &mut self,
        comp_file: usize,
        element_span: Span,
        element_id: Option<&str>,
        contract: &super::GraphicsContract,
        animation: &Animation,
        own: bool,
        existing: &[out::GraphicsKeyJoin],
    ) -> Option<out::GraphicsKeyJoin> {
        let (block_file, syntax, block_name, timed, heading_span, heading_decl) = self
            .keyframes
            .get(animation.keyframes)
            .and_then(|info| {
                let block = info.checked.as_ref()?;
                let (h_span, h_decl) = match animation.heading {
                    Some(h_idx) => {
                        let h = block.headings.get(h_idx)?;
                        (Some(h.span), Some(h.clone()))
                    }
                    None => (None, None),
                };
                Some((info.file, info.syntax, block.name.text.clone(), block.timed, h_span, h_decl))
            })?;
        if let Some(h_idx) = animation.heading {
            self.resolved_graphics_headings.insert((animation.keyframes, h_idx));
        } else {
            self.resolved_graphics_flat.insert(animation.keyframes);
        }
        let written_frames: &'a [syn::Frame] = match heading_span {
            Some(h_span) => {
                let written_heading = self.meter.each(&syntax.headings).find(|h| h.span == h_span)?;
                &written_heading.frames
            }
            None => &syntax.frames,
        };
        let before = self.refusals.len();
        let mut graphics_frames: Vec<out::GraphicsFrame> = Vec::new();
        let mut box_frames: Vec<FrameDecl> = Vec::new();
        let mut keyed_names: HashSet<String> = HashSet::new();
        // Track canonicalized graphics attributes per frame time so aliases
        // (`clip-time` vs `animation-time`) on the same frame are refused.
        let mut seen_graphics_at: Vec<(f64, String, Span)> = Vec::new();
        for written_frame in self.meter.each(written_frames) {
            let at = match (written_frame.at, timed) {
                (syn::FrameAt::Time(t), true) => t,
                (syn::FrameAt::Percent(p), false) => p,
                _ => continue,
            };
            let mut curve = None;
            let mut g_keys: Vec<out::GraphicsKey> = Vec::new();
            let mut b_keys: Vec<KeyDecl> = Vec::new();
            for attribute in self.meter.each(&written_frame.attributes) {
                let name = attribute.name.text.as_str();
                if name == words::CUE {
                    continue;
                }
                if name == words::TIMING_FUNCTION {
                    curve = self.curve_value(block_file, &attribute.value);
                    continue;
                }
                match self.check_graphics_key(block_file, comp_file, element_span, element_id, &block_name, contract, attribute) {
                    GraphicsKeyMatch::Matched(Some(key)) => {
                        if let Some((_, _, first)) = self
                            .meter
                            .each(&seen_graphics_at)
                            .find(|(time, canonical, _)| *time == at && *canonical == key.attribute)
                        {
                            let first = *first;
                            let message = match element_id {
                                Some(id) if animation.heading.is_some() => format!(
                                    "`{name}` is keyed twice at `{}` under `\"{id}\"`: a property of an element has one value at each time of a block",
                                    spelled_at(at, timed)
                                ),
                                _ => format!(
                                    "`{name}` is keyed twice at `{}`: a property has one value at each time of a block",
                                    spelled_at(at, timed)
                                ),
                            };
                            let also = vec![Seen {
                                file: block_file,
                                at: first,
                                note: format!("`{}` is keyed here first", key.attribute),
                            }];
                            self.raise(Raised {
                                also,
                                ..Raised::new(block_file, attribute.name.span, ids::KEYFRAMES_KEY_TWICE, message, ids::KEYFRAMES_KEY_TWICE.remedy())
                            });
                            continue;
                        }
                        seen_graphics_at.push((at, key.attribute.clone(), attribute.name.span));
                        keyed_names.insert(key.attribute.clone());
                        g_keys.push(*key);
                    }
                    GraphicsKeyMatch::Matched(None) => {}
                    GraphicsKeyMatch::NotGraphics => {
                        if words::KEYED.contains(&name) && !words::PART_PAINT_KEYED.contains(&name) && name != words::PATH_DATA {
                            keyed_names.insert(name.to_string());
                            if let Some(sides) = words::longhands(name) {
                                for side in sides { // unmetered: fixed four sides/corners
                                    keyed_names.insert((*side).to_string());
                                }
                            }
                            if name == words::BORDER_RADIUS {
                                if let Some(value) = self.key_value(block_file, name, &attribute.value) {
                                    for (corner, longhand) in (0u8..).zip(words::BORDER_RADIUS_CORNERS) { // unmetered: four corners
                                        let part = match &value {
                                            Keyed::Written(shown) => match self.side_of(shown, corner) {
                                                Some(part) => Keyed::Written(part),
                                                None => continue,
                                            },
                                            Keyed::Worked(expr) => Keyed::Worked(expr.clone()),
                                        };
                                        self.meter.charge(longhand.len());
                                        b_keys.retain(|placed: &KeyDecl| placed.property != longhand); // unmetered: one frame's keys
                                        b_keys.push(KeyDecl { span: attribute.span, property: longhand.to_string(), value: KeyValue::Look(part) });
                                    }
                                }
                            } else if let Some(value) = self.key_value(block_file, name, &attribute.value).map(KeyValue::Look) {
                                if words::BORDER_RADIUS_CORNERS.contains(&name) { // unmetered: four corners
                                    b_keys.retain(|placed: &KeyDecl| placed.property != name); // unmetered: one frame's keys
                                }
                                b_keys.push(KeyDecl { span: attribute.span, property: name.to_string(), value });
                            }
                        } else {
                            self.refuse_graphics_keyable_attribute(block_file, comp_file, element_span, element_id, &block_name, contract, &attribute.name);
                        }
                    }
                }
            }
            if !g_keys.is_empty() {
                graphics_frames.push(out::GraphicsFrame { span: written_frame.span, at, curve, keys: g_keys });
            }
            if !b_keys.is_empty() {
                box_frames.push(FrameDecl { span: written_frame.span, at, curve, keys: b_keys });
            }
        }
        // Expand mixed border shorthand + side longhand in co-authored box frames.
        for (shorthand, sides) in [("border-width", words::BORDER_WIDTH_SIDES), ("border-color", words::BORDER_COLOR_SIDES)] { // unmetered: two groups
            let has_shorthand = box_frames.iter().any(|frame| frame.keys.iter().any(|key| key.property == shorthand)); // unmetered: charged above
            let has_side = box_frames.iter().any(|frame| frame.keys.iter().any(|key| sides.contains(&key.property.as_str()))); // unmetered: charged above
            if !has_shorthand || !has_side {
                continue;
            }
            for frame in self.meter.each(box_frames.iter_mut()) {
                let mut expanded: Vec<KeyDecl> = Vec::new();
                for key in self.meter.each(std::mem::take(&mut frame.keys)) {
                    if key.property == shorthand {
                        for longhand in sides { // unmetered: four sides
                            self.meter.charge(longhand.len());
                            expanded.retain(|placed| placed.property != longhand); // unmetered: one frame's keys
                            expanded.push(KeyDecl { span: key.span, property: longhand.to_string(), value: key.value.clone() });
                        }
                    } else {
                        if sides.contains(&key.property.as_str()) { // unmetered: four sides
                            expanded.retain(|placed| placed.property != key.property); // unmetered: one frame's keys
                        }
                        expanded.push(key);
                    }
                }
                frame.keys = expanded;
            }
        }
        self.meter.charge(graphics_frames.len().saturating_add(box_frames.len()));
        graphics_frames.sort_by(|a, b| a.at.total_cmp(&b.at)); // unmetered: charged above
        box_frames.sort_by(|a, b| a.at.total_cmp(&b.at)); // unmetered: charged above
        if let Some(mut heading) = heading_decl {
            heading.frames = box_frames.clone();
            self.visibility_in_range(block_file, &heading, timed);
        }
        if self.refusals.len() > before {
            return None;
        }
        // Check overlap against earlier joins on this graphics element.
        let animated = |anim: &Animation| anim.state.is_some();
        for earlier in self.meter.each(existing) {
            if earlier.animation.exit != animation.exit {
                continue;
            }
            if animated(&earlier.animation) && animated(animation) {
                continue;
            }
            let mut earlier_prop: Option<&str> = None;
            for frame in self.meter.each(&earlier.frames) {
                for key in self.meter.each(&frame.keys) {
                    if keyed_names.contains(key.attribute.as_str()) {
                        earlier_prop = Some(key.attribute.as_str());
                        break;
                    }
                }
                if earlier_prop.is_some() {
                    break;
                }
            }
            if earlier_prop.is_none() {
                for frame in self.meter.each(&earlier.box_frames) {
                    for key in self.meter.each(&frame.keys) {
                        let prop = key.property.as_str();
                        let overlaps = keyed_names.contains(prop)
                            || words::longhands(prop).is_some_and(|sides| {
                                sides.iter().any(|&side| keyed_names.contains(side)) // unmetered: fixed four sides/corners
                            });
                        if overlaps {
                            earlier_prop = Some(prop);
                            break;
                        }
                    }
                    if earlier_prop.is_some() {
                        break;
                    }
                }
            }
            if let Some(prop) = earlier_prop {
                let first_block = self
                    .keyframes
                    .get(earlier.animation.keyframes)
                    .and_then(|k| k.checked.as_ref())
                    .map_or(String::new(), |b| b.name.text.clone());
                let target_desc = match element_id {
                    Some(id) => format!("`\"{id}\"`"),
                    None => format!("this `{}`", graphics_contract_tag(contract)),
                };
                let message = if first_block == block_name {
                    format!("`{prop}` of {target_desc} is keyed twice because `{block_name}` is already played on this element")
                } else {
                    format!("`{prop}` of {target_desc} is keyed twice: by `{first_block}` and by `{block_name}`")
                };
                self.meter.charge(message.len());
                self.refuse(comp_file, animation.span, ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy());
                return None;
            }
        }
        Some(out::GraphicsKeyJoin {
            own,
            animation: animation.clone(),
            frames: graphics_frames,
            box_frames,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn check_graphics_key(
        &mut self,
        block_file: usize,
        comp_file: usize,
        element_span: Span,
        element_id: Option<&str>,
        block_name: &str,
        contract: &super::GraphicsContract,
        attribute: &'a syn::Attribute,
    ) -> GraphicsKeyMatch {
        let name = attribute.name.text.as_str();
        match contract {
            super::GraphicsContract::Model3d => {
                let (canonical, symbol) = match name {
                    words::MODEL3D_YAW => (words::MODEL3D_YAW, "Model3dBase::yawPropertyKey"),
                    words::MODEL3D_PITCH => (words::MODEL3D_PITCH, "Model3dBase::pitchPropertyKey"),
                    words::MODEL3D_DISTANCE => (words::MODEL3D_DISTANCE, "Model3dBase::distancePropertyKey"),
                    words::MODEL3D_FOV => (words::MODEL3D_FOV, "Model3dBase::fovPropertyKey"),
                    words::MODEL3D_EXPOSURE => (words::MODEL3D_EXPOSURE, "Model3dBase::exposurePropertyKey"),
                    words::MODEL3D_AUTO_ROTATE => (words::MODEL3D_AUTO_ROTATE, "Model3dBase::autoRotateSpeedPropertyKey"),
                    words::MODEL3D_CLIP_TIME | "animation-time" => {
                        (words::MODEL3D_CLIP_TIME, "Model3dBase::animationTimePropertyKey")
                    }
                    _ => return GraphicsKeyMatch::NotGraphics,
                };
                let Some(number) = self.graphics_key_number(block_file, name, &attribute.value) else {
                    return GraphicsKeyMatch::Matched(None);
                };
                GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                    span: attribute.span,
                    attribute: canonical.to_string(),
                    target: out::GraphicsKeyTarget::Model3d(symbol),
                    value: out::GraphicsKeyValue::Number(number),
                })))
            }
            super::GraphicsContract::Shader { path, analysis } => {
                if name == words::SHADER_TIME_SCALE {
                    let Some(number) = self.graphics_key_number(block_file, name, &attribute.value) else {
                        return GraphicsKeyMatch::Matched(None);
                    };
                    return GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                        span: attribute.span,
                        attribute: name.to_string(),
                        target: out::GraphicsKeyTarget::ShaderDrawable("ShaderDrawableBase::timeScalePropertyKey"),
                        value: out::GraphicsKeyValue::Number(number),
                    })));
                }
                if name == words::SHADER_RESOLUTION_SCALE {
                    let Some(number) = self.graphics_key_number(block_file, name, &attribute.value) else {
                        return GraphicsKeyMatch::Matched(None);
                    };
                    return GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                        span: attribute.span,
                        attribute: name.to_string(),
                        target: out::GraphicsKeyTarget::ShaderDrawable("ShaderDrawableBase::resolutionScalePropertyKey"),
                        value: out::GraphicsKeyValue::Number(number),
                    })));
                }
                if let Some(field) = analysis.input_by_name(name) {
                    return match field.kind {
                        crate::wgsl::WgslInputKind::F32
                        | crate::wgsl::WgslInputKind::I32
                        | crate::wgsl::WgslInputKind::U32 => {
                            let Some(number) = self.graphics_key_number(block_file, name, &attribute.value) else {
                                return GraphicsKeyMatch::Matched(None);
                            };
                            if field.kind == crate::wgsl::WgslInputKind::U32 && (number < 0.0 || number > f64::from(u32::MAX)) {
                                let message = format!("`{name}` is a `u32` uniform (`0..{}`), and `{number}` is outside that range", u32::MAX);
                                self.refuse(block_file, attribute.value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                                return GraphicsKeyMatch::Matched(None);
                            }
                            if field.kind == crate::wgsl::WgslInputKind::I32 && (number < f64::from(i32::MIN) || number > f64::from(i32::MAX)) {
                                let message = format!("`{name}` is an `i32` uniform (`{}..{}`), and `{number}` is outside that range", i32::MIN, i32::MAX);
                                self.refuse(block_file, attribute.value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                                return GraphicsKeyMatch::Matched(None);
                            }
                            if let Some((lo, hi)) = field.range {
                                let outside = match field.kind {
                                    crate::wgsl::WgslInputKind::F32 => {
                                        let n32 = number as f32;
                                        !n32.is_finite() || n32 < lo || n32 > hi
                                    }
                                    _ => number < f64::from(lo) || number > f64::from(hi),
                                };
                                if outside {
                                    let message = format!("`{name}` takes a number in `{lo}..{hi}`, and `{number}` is outside that range");
                                    self.refuse(block_file, attribute.value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                                    return GraphicsKeyMatch::Matched(None);
                                }
                            }
                            let kind = match field.kind {
                                crate::wgsl::WgslInputKind::F32 => out::ShaderInputKind::Float,
                                crate::wgsl::WgslInputKind::U32 => out::ShaderInputKind::Uint,
                                _ => out::ShaderInputKind::Int,
                            };
                            GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                                span: attribute.span,
                                attribute: name.to_string(),
                                target: out::GraphicsKeyTarget::ShaderInput {
                                    name: field.name.clone(),
                                    kind,
                                    default: field.default,
                                },
                                value: out::GraphicsKeyValue::Number(number),
                            })))
                        }
                        crate::wgsl::WgslInputKind::Color => {
                            let Some(color) = self.key_value(block_file, words::COLOR_PROPERTY, &attribute.value) else {
                                return GraphicsKeyMatch::Matched(None);
                            };
                            GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                                span: attribute.span,
                                attribute: name.to_string(),
                                target: out::GraphicsKeyTarget::ShaderInput {
                                    name: field.name.clone(),
                                    kind: out::ShaderInputKind::Color,
                                    default: field.default,
                                },
                                value: out::GraphicsKeyValue::Color(color),
                            })))
                        }
                        crate::wgsl::WgslInputKind::Vec2
                        | crate::wgsl::WgslInputKind::Vec3
                        | crate::wgsl::WgslInputKind::Vec4 => {
                            let count = field.kind.component_count();
                            let Some(vals) = self.graphics_key_vec(block_file, name, count, &attribute.value) else {
                                return GraphicsKeyMatch::Matched(None);
                            };
                            let kind = match field.kind {
                                crate::wgsl::WgslInputKind::Vec2 => out::ShaderInputKind::Vec2,
                                crate::wgsl::WgslInputKind::Vec3 => out::ShaderInputKind::Vec3,
                                _ => out::ShaderInputKind::Vec4,
                            };
                            GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                                span: attribute.span,
                                attribute: name.to_string(),
                                target: out::GraphicsKeyTarget::ShaderInput {
                                    name: field.name.clone(),
                                    kind,
                                    default: field.default,
                                },
                                value: out::GraphicsKeyValue::Vec(vals),
                            })))
                        }
                        crate::wgsl::WgslInputKind::Bool => {
                            let also = vec![Seen {
                                file: comp_file,
                                at: element_span,
                                note: format!("shader `{path}` is used here"),
                            }];
                            let message = format!("`{name}` on `{path}` is a `bool` uniform, which cannot be keyed in `{block_name}`: only numeric, vector, and color uniforms can be animated in `keyframes`");
                            self.meter.charge(message.len());
                            self.raise(Raised { also, ..Raised::new(block_file, attribute.name.span, ids::KEYFRAMES_PROPERTY, message, ids::KEYFRAMES_PROPERTY.remedy()) });
                            GraphicsKeyMatch::Matched(None)
                        }
                    };
                }
                if self.meter.each(&analysis.textures).any(|t| t.name == name) {
                    let also = vec![Seen {
                        file: comp_file,
                        at: element_span,
                        note: format!("shader `{path}` is used here"),
                    }];
                    let message = format!("`{name}` on `{path}` is a texture input, which cannot be keyed in `{block_name}`: only numeric, vector, and color uniforms can be animated in `keyframes`");
                    self.meter.charge(message.len());
                    self.raise(Raised { also, ..Raised::new(block_file, attribute.name.span, ids::KEYFRAMES_PROPERTY, message, ids::KEYFRAMES_PROPERTY.remedy()) });
                    return GraphicsKeyMatch::Matched(None);
                }
                let _ = element_id;
                GraphicsKeyMatch::NotGraphics
            }
            super::GraphicsContract::Scene3d { script, analysis } => {
                if name == words::SHADER_TIME_SCALE {
                    let Some(number) = self.graphics_key_number(block_file, name, &attribute.value) else {
                        return GraphicsKeyMatch::Matched(None);
                    };
                    return GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                        span: attribute.span,
                        attribute: name.to_string(),
                        target: out::GraphicsKeyTarget::Scene3d("Scene3dBase::timeScalePropertyKey"),
                        value: out::GraphicsKeyValue::Number(number),
                    })));
                }
                if name == words::MODEL3D_EXPOSURE {
                    let Some(number) = self.graphics_key_number(block_file, name, &attribute.value) else {
                        return GraphicsKeyMatch::Matched(None);
                    };
                    return GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                        span: attribute.span,
                        attribute: name.to_string(),
                        target: out::GraphicsKeyTarget::Scene3d("Scene3dBase::exposurePropertyKey"),
                        value: out::GraphicsKeyValue::Number(number),
                    })));
                }
                if name == words::SHADER_RESOLUTION_SCALE {
                    let Some(number) = self.graphics_key_number(block_file, name, &attribute.value) else {
                        return GraphicsKeyMatch::Matched(None);
                    };
                    return GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                        span: attribute.span,
                        attribute: name.to_string(),
                        target: out::GraphicsKeyTarget::Scene3d("Scene3dBase::resolutionScalePropertyKey"),
                        value: out::GraphicsKeyValue::Number(number),
                    })));
                }
                if let Some(decl) = self.meter.each(&analysis.inputs).find(|input| input.name == name) {
                    return match decl.kind {
                        out::Scene3dInputKind::Number => {
                            let Some(number) = self.graphics_key_number(block_file, name, &attribute.value) else {
                                return GraphicsKeyMatch::Matched(None);
                            };
                            GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                                span: attribute.span,
                                attribute: name.to_string(),
                                target: out::GraphicsKeyTarget::Scene3dInput {
                                    name: decl.name.clone(),
                                    kind: out::Scene3dInputKind::Number,
                                },
                                value: out::GraphicsKeyValue::Number(number),
                            })))
                        }
                        out::Scene3dInputKind::Color => {
                            let Some(color) = self.key_value(block_file, words::COLOR_PROPERTY, &attribute.value) else {
                                return GraphicsKeyMatch::Matched(None);
                            };
                            GraphicsKeyMatch::Matched(Some(Box::new(out::GraphicsKey {
                                span: attribute.span,
                                attribute: name.to_string(),
                                target: out::GraphicsKeyTarget::Scene3dInput {
                                    name: decl.name.clone(),
                                    kind: out::Scene3dInputKind::Color,
                                },
                                value: out::GraphicsKeyValue::Color(color),
                            })))
                        }
                        _ => {
                            let also = vec![Seen {
                                file: comp_file,
                                at: element_span,
                                note: format!("`scene3d` `{script}` is used here"),
                            }];
                            let message = format!("`{name}` on `{script}` cannot be keyed in `{block_name}`: only numeric (`Input<number>`) and color (`Input<Color>`) `scene3d` inputs can be animated in `keyframes`");
                            self.meter.charge(message.len());
                            self.raise(Raised { also, ..Raised::new(block_file, attribute.name.span, ids::KEYFRAMES_PROPERTY, message, ids::KEYFRAMES_PROPERTY.remedy()) });
                            GraphicsKeyMatch::Matched(None)
                        }
                    };
                }
                GraphicsKeyMatch::NotGraphics
            }
        }
    }

    fn graphics_key_number(&mut self, file: usize, name: &str, value: &syn::Expr) -> Option<f64> {
        let number = match &value.kind {
            syn::ExprKind::Number(n) => Some(*n),
            syn::ExprKind::Negative(inner) => match inner.kind {
                syn::ExprKind::Number(n) => Some(-n),
                _ => None,
            },
            _ => None,
        };
        match number {
            Some(n) if n.is_finite() => Some(n),
            _ => {
                let message = format!("`{name}` in a keyframe takes a finite number written out, such as `{name}=0.5`");
                self.meter.charge(message.len());
                self.refuse(file, value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                None
            }
        }
    }

    fn graphics_key_vec(&mut self, file: usize, name: &str, count: usize, value: &syn::Expr) -> Option<Vec<f32>> {
        if let syn::ExprKind::Text(text) = &value.kind {
            let mut out = Vec::new();
            for part in self.meter.each(text.split(|c: char| c == ',' || c.is_ascii_whitespace())) {
                if part.is_empty() {
                    continue;
                }
                let Ok(v) = part.parse::<f32>() else {
                    let message = format!("`{name}` takes {count} numbers (as `\"0.5, 1.0\"`), and `{part}` is not a number");
                    self.meter.charge(message.len());
                    self.refuse(file, value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                    return None;
                };
                if !v.is_finite() {
                    let message = format!("`{name}` takes finite numbers");
                    self.refuse(file, value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                    return None;
                }
                out.push(v);
            }
            if out.len() == count {
                return Some(out);
            }
            let message = format!("`{name}` takes {count} numbers, found {}", out.len());
            self.meter.charge(message.len());
            self.refuse(file, value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
            return None;
        }
        let message = format!("`{name}` takes {count} comma-separated numbers in quotes, e.g. `{name}=\"0.5, 1.0\"`");
        self.meter.charge(message.len());
        self.refuse(file, value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn refuse_graphics_keyable_attribute(
        &mut self,
        block_file: usize,
        comp_file: usize,
        element_span: Span,
        element_id: Option<&str>,
        block_name: &str,
        contract: &super::GraphicsContract,
        attr_name: &syn::Name,
    ) {
        let name = attr_name.text.as_str();
        let tag = graphics_contract_tag(contract);
        let note = match element_id {
            Some(id) => format!("`\"{id}\"` is a `{tag}` here"),
            None => format!("this `{tag}` plays `{block_name}` here"),
        };
        let also = vec![Seen { file: comp_file, at: element_span, note }];
        let message = match contract {
            super::GraphicsContract::Model3d => format!(
                "`{name}` is not a keyable property on `{tag}`: a `{tag}` frame keys `yaw`, `pitch`, `distance`, `fov`, `exposure`, `auto-rotate`, `clip-time`, `animation-time`, or a box look property"
            ),
            super::GraphicsContract::Shader { path, .. } => format!(
                "`{name}` is not a keyable property or uniform of `{path}`: a `{tag}` frame keys a numeric/vector/color uniform of `struct Inputs`, `time-scale`, `resolution-scale`, or a box look property"
            ),
            super::GraphicsContract::Scene3d { script, .. } => format!(
                "`{name}` is not a keyable property or input of `{script}`: a `{tag}` frame keys an `Input<number>` or `Input<Color>` of `Inputs`, `time-scale`, `exposure`, `resolution-scale`, or a box look property"
            ),
        };
        self.meter.charge(message.len());
        self.raise(Raised {
            also,
            ..Raised::new(block_file, attr_name.span, ids::KEYFRAMES_PROPERTY, message, ids::KEYFRAMES_PROPERTY.remedy())
        });
    }

    /// `fps=` and `quantize=` on a block's line: the frame rate, a whole
    /// number of frames a second of 1 or more, held at [`out::MAX_FPS`],
    /// and `true` or `false` (`keyframes.fps`). With `quantize=true` and
    /// no `fps=`, the text that takes it off, which the block is warned
    /// about ([`KeyframesDecl::quantize_alone`]).
    #[allow(clippy::type_complexity)]
    fn frame_rate(&mut self, file: usize, syntax: &'a syn::Keyframes) -> (Option<u32>, bool, Option<(Span, Span)>) {
        let (mut fps, mut quantize): (Option<u32>, Option<(bool, (Span, Span))>) = (None, None);
        let mut seen: Vec<&str> = Vec::new();
        let mut before = syntax.name.span.end;
        for attribute in self.meter.each(&syntax.attributes) {
            let name = attribute.name.text.as_str();
            let after = before;
            before = attribute.span.end;
            if name != words::FPS && name != words::QUANTIZE {
                continue;
            }
            if seen.contains(&name) { // unmetered: two names at most
                let message = format!("`{name}` is written twice on this line");
                self.refuse(file, attribute.name.span, ids::KEYFRAMES_FPS, message, ids::KEYFRAMES_FPS.remedy());
                continue;
            }
            seen.push(name);
            if name == words::QUANTIZE {
                match attribute.value.kind {
                    syn::ExprKind::Boolean(on) => quantize = Some((on, (attribute.span, Span::new(after, attribute.span.end)))),
                    _ => {
                        let message = format!("`{}=` is `true` or `false`", words::QUANTIZE);
                        self.refuse(file, attribute.value.span, ids::KEYFRAMES_FPS, message, ids::KEYFRAMES_FPS.remedy());
                    }
                }
                continue;
            }
            let message = match attribute.value.kind {
                syn::ExprKind::Number(rate) if rate >= 1.0 && rate.fract() == 0.0 => {
                    // Held at the most a block is written at.
                    fps = Some(if rate >= f64::from(out::MAX_FPS) { out::MAX_FPS } else { rate as u32 });
                    continue;
                }
                syn::ExprKind::Number(rate) if rate < 1.0 && rate.fract() == 0.0 => format!("`{}=0` draws no frames: a block's frame rate is 1 or more", words::FPS),
                syn::ExprKind::Number(rate) => format!("`{}={}` is not a whole number of frames a second", words::FPS, spelled(rate)),
                _ => format!("`{}=` takes a whole number of frames a second of 1 or more, such as `{}=12`", words::FPS, words::FPS),
            };
            self.refuse(file, attribute.value.span, ids::KEYFRAMES_FPS, message, ids::KEYFRAMES_FPS.remedy());
        }
        let on = quantize.is_some_and(|(on, _)| on);
        let alone = quantize.filter(|(on, _)| *on && fps.is_none()).map(|(_, cut)| cut);
        (fps, on, alone)
    }

    /// Each time written on a block of `fps` frames a second that falls
    /// between two of its frames, a frame's time in a block in times and
    /// a work area's time in any block, with the time of the nearest
    /// frame it plays at ([`KeyframesDecl::nearest`]). `cue` is the
    /// block's cue, its time and the head of the line that writes it: a
    /// move is offered only where the cue stays inside the work area.
    fn off_frame(&self, syntax: &'a syn::Keyframes, fps: u32, timed: bool, length: Option<f64>, work: (Option<Mark>, Option<Mark>), cue: Option<(f64, Span)>) -> Vec<out::OffFrame> {
        let mut off = Vec::new();
        let (start, end) = work;
        for attribute in self.meter.each(&syntax.attributes) {
            let is_start = attribute.name.text == words::WORK_START;
            if !is_start && attribute.name.text != words::WORK_END {
                continue;
            }
            if let syn::ExprKind::Duration { count, unit } = attribute.value.kind {
                let ms = if unit == syn::Unit::Seconds { f64::from(count) * 1000.0 } else { f64::from(count) };
                let (frame, on) = KeyframesDecl::nearest(fps, ms);
                if on {
                    continue;
                }
                let lands = KeyframesDecl::time_of(fps, frame).round();
                // Its time moved to `lands`, the other mark as written: within
                // the block, the start before the end, and the cue inside.
                let (first, last) = if is_start { (Some(Mark::Time(lands)), end) } else { (start, Some(Mark::Time(lands))) };
                let within = length.is_none_or(|length| lands <= length);
                let cued = cue.is_none_or(|(at, _)| cue_within(at, length, first, last));
                let writable = within && cued && first.zip(last).is_none_or(|(first, last)| work_in_order(first, last, length)); // unmetered: two options, no loop
                off.push(out::OffFrame { at: attribute.value.span, written: ms, lands, writable });
            }
        }
        if !timed {
            return off;
        }
        // Each frame's group, the frames under no heading or those under
        // one heading, where a property is keyed once at each time; its
        // time; and the frame of `fps` it lands on.
        let groups = std::iter::once(&syntax.frames).chain(syntax.headings.iter().map(|heading| &heading.frames)); // unmetered: charged as it is read below
        let mut landed: Vec<(usize, Span, f64, f64)> = Vec::new();
        for (group, frames) in self.meter.each(groups.enumerate()) {
            for frame in self.meter.each(frames) {
                if let syn::FrameAt::Time(ms) = frame.at {
                    landed.push((group, frame.head, ms, KeyframesDecl::nearest(fps, ms).0));
                }
            }
        }
        for &(group, head, ms, frame) in self.meter.each(&landed) {
            if KeyframesDecl::nearest(fps, ms).1 {
                continue;
            }
            let lands = KeyframesDecl::time_of(fps, frame).round();
            // Writable when no other frame of its group lands on its frame,
            // where the moved time could key a property twice, and when the
            // block's length stays: a frame before its end that lands no
            // later than it. The length is where a percent of the work area
            // falls and where each element's keys must end, so a frame
            // moved past it, or the one at it moved, could leave either
            // refused.
            let shared = self.meter.each(&landed).any(|&(with, other, _, landed)| with == group && other != head && landed == frame);
            let keeps_length = length.is_some_and(|length| ms < length && lands <= length);
            // The line that writes the cue moves it too, which must stay
            // inside the work area.
            let cued = cue.is_none_or(|(_, cued)| cued != head || cue_within(lands, length, start, end));
            off.push(out::OffFrame { at: head, written: ms, lands, writable: !shared && keeps_length && cued });
        }
        off
    }

    /// A block's cue, written on the line headed `head`: at a time the
    /// block plays, at or before its last frame and inside its work area
    /// (`keyframes.cue_past_end`). A work area's mark written in the other
    /// unit than the cue, in a block in percents, is judged for each
    /// element that plays the block with `animationcue=`
    /// ([`Self::cue_played`]).
    #[allow(clippy::too_many_arguments)]
    fn cue_plays(&mut self, file: usize, syntax: &'a syn::Keyframes, cue: &Cue, head: Span, length: Option<f64>, start: Option<Mark>, end: Option<Mark>) {
        let at = spelled_at(cue.at, length.is_some());
        let refused = |message: String| (message, head);
        let past = match length {
            Some(length) if cue.at > length => Some(refused(format!("`{}=` at `{at}` is past `{}`'s last frame, at `{}ms`", words::CUE, syntax.name.text, spelled(length)))),
            _ => None,
        };
        let outside = (!cue_within(cue.at, length, start, end)).then(|| {
            refused(format!("`{}=` at `{at}` is outside the part of `{}` that plays, from `{}=` to `{}=`", words::CUE, syntax.name.text, words::WORK_START, words::WORK_END))
        });
        if let Some((message, at)) = past.or(outside) {
            self.meter.charge(message.len());
            self.refuse(file, at, ids::KEYFRAMES_CUE_PAST_END, message, ids::KEYFRAMES_CUE_PAST_END.remedy());
        }
    }

    /// A frame's key of a property no frame keys, refused with what to
    /// write: each side or corner of a four-part property, and else the
    /// properties a frame keys (`keyframes.property`).
    fn unkeyed(&mut self, file: usize, name: &syn::Name) {
        let property = name.text.as_str();
        let message = match words::longhands(property).filter(|parts| words::KEYED.contains(&parts[0])) {
            Some(parts) => format!("`{property}` is four values in one: a frame keys each side, as `{}=8`", parts[0]),
            None if property == words::BACKGROUND_IMAGE => format!(
                "`{property}` is not a property a frame keys: lay two elements, each with its own gradient, one over the other in a `{}`, and key the upper one's `opacity`",
                words::STACK
            ),
            None => format!("`{property}` is not a property a frame keys"),
        };
        self.refuse(file, name.span, ids::KEYFRAMES_PROPERTY, message, ids::KEYFRAMES_PROPERTY.remedy());
    }

    /// `from=` and `to=` on a heading of a block whose frames are times
    /// when `timed`, `length` long: the stretch of the block its element is
    /// drawn in, each written as the block's frames are, a time within its
    /// length or a percent from `0%` to `100%`, `from` before `to`.
    /// Anything else on the heading's line is refused (`keyframes.range`).
    fn heading_range(&mut self, file: usize, heading: &'a syn::Heading, timed: bool, length: Option<f64>) -> (Option<Mark>, Option<Mark>) {
        let id = heading.name.text.as_str();
        let (mut from, mut to): (Option<(f64, Span)>, Option<(f64, Span)>) = (None, None);
        for attribute in self.meter.each(&heading.attributes) {
            let name = attribute.name.text.as_str();
            let slot = match name {
                words::FROM => &mut from,
                words::TO => &mut to,
                _ => {
                    let message = format!("`{name}` is not written on a heading, which takes `{}=` and `{}=`", words::FROM, words::TO);
                    self.refuse(file, attribute.name.span, ids::KEYFRAMES_RANGE, message, ids::KEYFRAMES_RANGE.remedy());
                    continue;
                }
            };
            if slot.is_some() {
                let message = format!("`{name}` is written twice on this heading");
                self.refuse(file, attribute.name.span, ids::KEYFRAMES_RANGE, message, ids::KEYFRAMES_RANGE.remedy());
                continue;
            }
            let mark = match &attribute.value {
                syn::HeadingValue::Percent(percent) if *percent >= 0.0 => Some(Mark::Percent(*percent)),
                syn::HeadingValue::Time { ms, .. } if *ms >= 0.0 => Some(Mark::Time(*ms)),
                syn::HeadingValue::Other(expr) => match &expr.kind {
                    syn::ExprKind::Percent(percent) if *percent >= 0.0 => Some(Mark::Percent(*percent)),
                    syn::ExprKind::Duration { count, unit: syn::Unit::Milliseconds } => Some(Mark::Time(f64::from(*count))),
                    syn::ExprKind::Duration { count, unit: syn::Unit::Seconds } => Some(Mark::Time(f64::from(*count) * 1000.0)),
                    syn::ExprKind::Time { value, unit: syn::Unit::Milliseconds } => Some(Mark::Time(*value)),
                    syn::ExprKind::Time { value, unit: syn::Unit::Seconds } => Some(Mark::Time(*value * 1000.0)),
                    _ => None,
                },
                _ => None,
            };
            let message = match (mark, timed) {
                (Some(Mark::Time(time)), true) => match length {
                    Some(length) if time > length => Some(format!("`{name}` is past this block's last frame, at `{}ms`", spelled(length))),
                    _ => {
                        *slot = Some((time, attribute.value_span));
                        None
                    }
                },
                (Some(Mark::Percent(percent)), false) if percent > 100.0 => Some(format!("`{name}` is past this block's end, at `100%`")),
                (Some(Mark::Percent(percent)), false) => {
                    *slot = Some((percent, attribute.value_span));
                    None
                }
                (Some(Mark::Percent(_)), true) => Some(format!("this block's frames are times, and `{name}` is a percent: a heading's range is written as its block's frames are")),
                (Some(Mark::Time(_)), false) => Some(format!("this block's frames are percents, and `{name}` is a time: a heading's range is written as its block's frames are")),
                (None, _) => {
                    let example = if timed { "a time such as `400ms`" } else { "a percent such as `40%`" };
                    Some(format!("`{name}` takes {example}, written as this block's frames are, within the block"))
                }
            };
            if let Some(message) = message {
                self.refuse(file, attribute.value_span, ids::KEYFRAMES_RANGE, message, ids::KEYFRAMES_RANGE.remedy());
            }
        }
        if let Some((last, at)) = to
            && from.map_or(0.0, |(first, _)| first) >= last
        {
            let (q, from_word, to_word) = (words::QUOTE, words::FROM, words::TO);
            let message = match from {
                Some(_) => format!("`{to_word}` is at or before `{from_word}`: `{q}{id}{q}` is drawn from `{from_word}` until `{to_word}`"),
                None => format!("`{to_word}` is at this block's start: `{q}{id}{q}` is drawn from the start until `{to_word}`"),
            };
            self.refuse(file, at, ids::KEYFRAMES_RANGE, message, ids::KEYFRAMES_RANGE.remedy());
            return (None, None);
        }
        // With no `to=`, the range runs to the block's end, which a `from=`
        // there leaves empty.
        let end = if timed { length } else { Some(100.0) };
        if to.is_none()
            && let (Some((first, at)), Some(end)) = (from, end)
            && first >= end
        {
            let (q, from_word) = (words::QUOTE, words::FROM);
            let message = format!("`{from_word}` is at this block's end: `{q}{id}{q}` is drawn from `{from_word}` until the end");
            self.refuse(file, at, ids::KEYFRAMES_RANGE, message, ids::KEYFRAMES_RANGE.remedy());
            return (None, None);
        }
        let marked = |at: f64| if timed { Mark::Time(at) } else { Mark::Percent(at) };
        (from.map(|(at, _)| marked(at)), to.map(|(at, _)| marked(at)))
    }

    /// Each key of `visibility` under `heading` outside its range, where
    /// its element is not drawn whatever `visibility` says: refused
    /// (`keyframes.range`). A key at `to=` is outside it.
    fn visibility_in_range(&mut self, file: usize, heading: &HeadingDecl, timed: bool) {
        let at = |mark: Option<Mark>| match mark {
            Some(Mark::Time(at) | Mark::Percent(at)) => Some(at),
            None => None,
        };
        let (from, to) = (at(heading.from), at(heading.to));
        let range = match (from, to) {
            (Some(from), Some(to)) => format!("from `{}` to `{}`", spelled_at(from, timed), spelled_at(to, timed)),
            (Some(from), None) => format!("from `{}`", spelled_at(from, timed)),
            (None, Some(to)) => format!("until `{}`", spelled_at(to, timed)),
            (None, None) => return,
        };
        let (q, id, word) = (words::QUOTE, heading.id.text.as_str(), words::VISIBILITY);
        for frame in self.meter.each(&heading.frames) {
            let outside = from.is_some_and(|from| frame.at < from) || to.is_some_and(|to| frame.at >= to);
            if !outside {
                continue;
            }
            for key in self.meter.each(&frame.keys).filter(|key| key.property == word) {
                let message = format!(
                    "`{word}` is keyed at `{}` under `{q}{id}{q}`, which is drawn only {range}: outside that it keeps its place and is not drawn, whatever `{word}` says",
                    spelled_at(frame.at, timed)
                );
                self.refuse(file, key.span, ids::KEYFRAMES_RANGE, message, ids::KEYFRAMES_RANGE.remedy());
            }
        }
    }

    /// `work-start=` and `work-end=` on a block's line: each a time such
    /// as `200ms` or a percent such as `25%`, within the block, the start
    /// before the end. Anything else on the line is refused
    /// (`keyframes.work`).
    fn work_area(&mut self, file: usize, syntax: &'a syn::Keyframes, length: Option<f64>) -> (Option<Mark>, Option<Mark>) {
        let (mut start, mut end): (Option<(Mark, Span)>, Option<(Mark, Span)>) = (None, None);
        for attribute in self.meter.each(&syntax.attributes) {
            let name = attribute.name.text.as_str();
            let slot = match name {
                words::WORK_START => &mut start,
                words::WORK_END => &mut end,
                // Read by [`Self::frame_rate`].
                words::FPS | words::QUANTIZE => continue,
                // A range is an element's, written on its heading.
                words::FROM | words::TO => {
                    let message = format!(
                        "`{name}=` is not written on a `{}` line: it goes on a heading, the quoted `{}` of the element drawn only for a stretch of the block, as `\"badge\" {}=400ms {}=900ms`",
                        words::KEYFRAMES,
                        words::ID,
                        words::FROM,
                        words::TO
                    );
                    self.refuse(file, attribute.name.span, ids::KEYFRAMES_RANGE, message, ids::KEYFRAMES_RANGE.remedy());
                    continue;
                }
                _ => {
                    let message = format!(
                        "`{name}` is not written on a `{}` line, which takes `{}=`, `{}=`, `{}=` and `{}=`",
                        words::KEYFRAMES,
                        words::WORK_START,
                        words::WORK_END,
                        words::FPS,
                        words::QUANTIZE
                    );
                    self.refuse(file, attribute.name.span, ids::KEYFRAMES_WORK, message, ids::KEYFRAMES_WORK.remedy());
                    continue;
                }
            };
            if slot.is_some() {
                let message = format!("`{name}` is written twice on this line");
                self.refuse(file, attribute.name.span, ids::KEYFRAMES_WORK, message, ids::KEYFRAMES_WORK.remedy());
                continue;
            }
            let mark = match &attribute.value.kind {
                syn::ExprKind::Percent(percent) if (0.0..=100.0).contains(percent) => Some(Mark::Percent(*percent)),
                syn::ExprKind::Duration { count, unit: syn::Unit::Milliseconds } => Some(Mark::Time(f64::from(*count))),
                syn::ExprKind::Duration { count, unit: syn::Unit::Seconds } => Some(Mark::Time(f64::from(*count) * 1000.0)),
                syn::ExprKind::Time { value, unit: syn::Unit::Milliseconds } => Some(Mark::Time(*value)),
                syn::ExprKind::Time { value, unit: syn::Unit::Seconds } => Some(Mark::Time(*value * 1000.0)),
                _ => None,
            };
            let past = matches!((mark, length), (Some(Mark::Time(time)), Some(length)) if time > length);
            match mark {
                Some(mark) if !past => *slot = Some((mark, attribute.value.span)),
                _ => {
                    let message = match length {
                        Some(length) if past => format!("`{name}` is past this block's last frame, at `{}ms`", spelled(length)),
                        _ => format!("`{name}` takes a time such as `200ms` or a percent from `0%` to `100%` of the block"),
                    };
                    self.refuse(file, attribute.value.span, ids::KEYFRAMES_WORK, message, ids::KEYFRAMES_WORK.remedy());
                }
            }
        }
        if let (Some((first, _)), Some((last, at))) = (start, end)
            && !work_in_order(first, last, length)
        {
            let message = format!("`{}` is at or before `{}`: the part of the block that plays starts before it ends", words::WORK_END, words::WORK_START);
            self.refuse(file, at, ids::KEYFRAMES_WORK, message, ids::KEYFRAMES_WORK.remedy());
        }
        (start.map(|(mark, _)| mark), end.map(|(mark, _)| mark))
    }

    /// The value a frame keys `property` with, one value when the file
    /// compiles: written out as a style writes it, or worked out from
    /// values written out, such as a call of a `fn`, which the emitter asks
    /// the machine for ([`nux_machine::value_at_start`]). A worked value
    /// holds the type the property takes, as a value bound on a tag does,
    /// and reads nothing that changes ([`Checker::unfixed`]). A value that
    /// follows the person's text size or the screen, or a color that
    /// differs between light and dark, is one value only as the view runs
    /// (`keyframes.value`).
    fn key_value(&mut self, file: usize, property: &str, value: &'a syn::Expr) -> Option<Keyed> {
        let takes = words::takes(property)?;
        let written = match &value.kind {
            syn::ExprKind::Name(word) => self.word_value(file, takes, word).is_some(),
            syn::ExprKind::Call { .. } => syn::is_light_dark(value),
            syn::ExprKind::Number(_) | syn::ExprKind::Percent(_) | syn::ExprKind::Color(_) | syn::ExprKind::Text(_) => true,
            syn::ExprKind::None if matches!(takes, words::Takes::Shadow | words::Takes::Filter | words::Takes::BackdropFilter) => true,
            // A number written out with its sign is written out; any other
            // negation, as of a call, is worked out.
            syn::ExprKind::Negative(inner) => matches!(inner.kind, syn::ExprKind::Number(_) | syn::ExprKind::Percent(_)),
            _ => syn::is_length_form(value),
        };
        if syn::is_length_form(value) {
            self.not_constant(file, property, value.span, "follows the person's text size or the screen as the view runs");
            return None;
        }
        // A bare token or `light-dark()` that is one color in light and
        // another in dark is refused as it varies, the refusal it would get
        // written in quotes, rather than sent to quotes first.
        let bare = match &value.kind {
            syn::ExprKind::Name(word) => self.word_value(file, takes, word),
            syn::ExprKind::Call { .. } if syn::is_light_dark(value) => {
                let before = self.refusals.len();
                let shown = self.color_form(file, property, takes, value);
                self.refusals.truncate(before);
                shown
            }
            _ => None,
        };
        if let Some(why) = bare.as_ref().and_then(|shown| self.varies(shown)) {
            self.not_constant(file, property, value.span, why);
            return None;
        }
        // Every element beneath takes it, so each key is written out where
        // the view is, as on a tag (`visibility.worked`).
        if !written && property == words::VISIBILITY {
            let message = format!("this frame's `{property}` is worked out, and every element beneath takes it: a frame keys `{property}` written out, `\"visible\"` or `\"hidden\"`");
            self.meter.charge(message.len());
            self.refuse(file, value.span, ids::VISIBILITY_WORKED, message, ids::VISIBILITY_WORKED.remedy());
            return None;
        }
        if !written && matches!(takes, words::Takes::Keyword(_)) {
            let mut cx = self.cx(Site::File(file));
            let expr = self.expr(&mut cx, value, None);
            if expr.ty == out::Ty::Refused {
                return None;
            }
            if expr.ty != out::Ty::Text {
                let shown = self.show(&expr.ty);
                let got = format!("{} `{shown}`", super::article(&shown));
                self.wrong_value(file, property, takes, value.span, &got);
                return None;
            }
            if let Some(text) = self.constant_text(&expr) {
                return self.look_text(file, property, takes, &text, super::look::TextAt::WorkedOut { whole: value.span }).map(Keyed::Written);
            }
            self.wrong_value(file, property, takes, value.span, "a value worked out as the view runs");
            return None;
        }
        if !written {
            let mut cx = self.cx(Site::File(file));
            let expr = self.expr(&mut cx, value, None);
            if expr.ty == out::Ty::Refused {
                return None;
            }
            let want = if matches!(takes, words::Takes::Color | words::Takes::BorderColors | words::Takes::Shadow | words::Takes::Filter | words::Takes::BackdropFilter) { out::Ty::Text } else { out::Ty::Number };
            if expr.ty != want {
                let shown = self.show(&expr.ty);
                let got = format!("{} `{shown}`", super::article(&shown));
                self.wrong_value(file, property, takes, value.span, &got);
                return None;
            }
            if let Some(at) = self.unfixed(&expr, false) {
                let why = match self.written_at(file, at) {
                    Some(read) => format!("reads `{read}`, which changes while the Experience runs"),
                    None => "reads a value that changes while the Experience runs".to_string(),
                };
                self.meter.charge(why.len());
                self.not_constant(file, property, value.span, &why);
                return None;
            }
            return Some(Keyed::Worked(expr));
        }
        self.in_frame = true;
        let shown = self.look_value(file, Within::Style, property, takes, value);
        self.in_frame = false;
        let shown = shown?;
        if let Some(why) = self.varies(&shown) {
            self.not_constant(file, property, value.span, why);
            return None;
        }
        Some(Keyed::Written(shown))
    }

    /// Why `shown`, a frame's value read, is not one value when the file
    /// compiles: a length that follows the person's text size, or a color
    /// that is one color in light and another in dark. `None` when it is.
    pub(super) fn varies(&self, shown: &Shown) -> Option<&'static str> {
        let two = match shown {
            Shown::Color(colors) | Shown::Shadow(colors) | Shown::InsetShadow(colors) | Shown::Filter(colors) | Shown::BackdropFilter(colors) => {
                colors.dark.as_ref().is_some_and(|dark| *dark != colors.light)
            }
            Shown::Token(token) => self.tokens.get(token.0).is_some_and(|token| token.syntax.dark.as_ref().is_some_and(|dark| dark.text != token.syntax.light.text)),
            Shown::Length(_) => return Some("follows the person's text size as the view runs"),
            Shown::Apart(parts) => return self.meter.each(parts).find_map(|part| self.varies(part)),
            Shown::Chosen { then, otherwise, .. } => return self.varies(then).or_else(|| self.varies(otherwise)),
            _ => false,
        };
        two.then_some("is one color in light and another in dark")
    }

    /// The paint a frame keys a part's `property` with (UNIV-7827), read as
    /// a part's attribute is ([`super::svg`]): `fill` and `stroke` a
    /// color, `currentColor` or `none`; `stroke-width` a length of the
    /// `viewBox`'s units, 0 or more. Written as the part writes it, a
    /// number and `#` and hex bare and the rest in quotes
    /// ([`Checker::written_out_in`]), since each paint is walked with the
    /// drawing when the file is checked: one worked out by a function is
    /// refused (`svg.paint_worked`), and one read as the Experience runs
    /// as a part's attribute read so is. Refused where it is written
    /// otherwise. A part's moves are read as a box's are, by the look.
    fn part_key_value(&mut self, file: usize, property: &str, value: &'a syn::Expr) -> Option<KeyValue> {
        let written = drawn::shown(value);
        let literal = match &value.kind {
            syn::ExprKind::Call { name, .. } => matches!(name.text.as_str(), "rgb" | "rgba" | "hsl" | "hsla"),
            syn::ExprKind::Negative(inner) => matches!(inner.kind, syn::ExprKind::Number(_) | syn::ExprKind::Percent(_)),
            syn::ExprKind::Number(_)
            | syn::ExprKind::Percent(_)
            | syn::ExprKind::Text(_)
            | syn::ExprKind::Color(_)
            | syn::ExprKind::None
            | syn::ExprKind::Name(_)
            | syn::ExprKind::Rem(_)
            | syn::ExprKind::Boolean(_)
            | syn::ExprKind::Duration { .. }
            | syn::ExprKind::Time { .. }
            | syn::ExprKind::TimeOfDay { .. } => true,
            _ => false,
        };
        if !literal {
            let mut cx = self.cx(Site::File(file));
            let expr = self.expr(&mut cx, value, None);
            if expr.ty == out::Ty::Refused {
                return None;
            }
            if self.unfixed(&expr, false).is_some() {
                // Read as the Experience runs: refused as a part's value
                // read so is.
                let _ = self.written_out_in(Site::File(file), file, property, value, false);
                return None;
            }
            let message = format!("`{property}` in a part's frame is written out; `{written}` is worked out by a function");
            let example = match property {
                "stroke-width" => "stroke-width=2",
                "stroke-dasharray" => "stroke-dasharray=24",
                "stroke-dashoffset" => "stroke-dashoffset=24",
                "trim-start" => "trim-start=0",
                "trim-end" => "trim-end=1",
                "trim-offset" => "trim-offset=0.25",
                "stroke" => "stroke=#16a34a",
                _ => "fill=#16a34a",
            };
            let fix = format!("Write the value itself, as `{example}` with the color or number the function gives.");
            self.meter.charge(message.len().saturating_add(fix.len()));
            self.refuse(file, value.span, ids::SVG_PAINT_WORKED, message, Remedy::written(Written::SvgPaintWorked, fix));
            return None;
        }
        let text = self.written_out_in(Site::File(file), file, property, value, false)?;
        let lengths = drawn::dash_lengths(&text).count();
        if property == "stroke-dasharray" && lengths > 2 {
            let message = format!("`stroke-dasharray` in a part's frame is `{}`, {lengths} lengths, and a keyed `stroke-dasharray` is one dash and one gap", text.trim());
            self.meter.charge(message.len());
            self.refuse(file, value.span, ids::KEYFRAMES_DASH_NOT_KEYABLE, message, ids::KEYFRAMES_DASH_NOT_KEYABLE.remedy());
            return None;
        }
        let read = drawn::part_value(property, &text);
        match read {
            Ok(read) => Some(KeyValue::Part(read)),
            Err(message) => {
                let message = message.unwrap_or_else(|| drawn::value_message(property, &written, None));
                self.refuse(file, value.span, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                None
            }
        }
    }

    /// A frame's `d` (UNIV-7802): path data written out, as a part writes
    /// it, in quotes and read to its end (`svg.path_data`).
    fn path_key_value(&mut self, file: usize, value: &'a syn::Expr) -> Option<KeyValue> {
        let syn::ExprKind::Text(text) = &value.kind else {
            let written = self.written_out_in(Site::File(file), file, words::PATH_DATA, value, false)?;
            let message = format!("this `d` starts with `{written}`, and path data starts with `M` or `m`");
            self.refuse(file, value.span, ids::SVG_PATH_DATA, message, ids::SVG_PATH_DATA.remedy());
            return None;
        };
        let text = self.path_data(file, value.span, text.clone())?;
        Some(KeyValue::Path(text))
    }

    /// Whether `animation`, written on a `tag` of `kind`, keys only what
    /// that element takes (UNIV-7827): a part of a drawing is keyed by
    /// `opacity` and SVG's names, a box by the look's, and an `svg`, a box,
    /// passes `fill`, `stroke` and `stroke-width` to its parts as well.
    /// Each property of the wrong kind is refused at the `animation=`
    /// (`svg.part_property`), naming the one the element takes.
    pub(super) fn animation_fits(&mut self, file: usize, animation: &Animation, tag: &str, kind: KeyedOn) -> bool {
        self.animation_fits_on(file, animation, tag, kind, None)
    }

    /// [`Self::animation_fits`], of a part a heading names by `id` when
    /// `named` is that `id`: the message names it, since the `animation=`
    /// it is refused at is its player's.
    pub(super) fn animation_fits_on(&mut self, file: usize, animation: &Animation, tag: &str, kind: KeyedOn, named: Option<&str>) -> bool {
        if let Some(h) = animation.heading {
            debug_assert!(
                !self.is_heading_deferred(animation.keyframes, h),
                "animation_fits_on read deferred heading ({}, {}) before undefer_heading",
                animation.keyframes,
                h
            );
        }
        let on = named.map_or_else(|| format!("this `{tag}`"), |id| format!("`{}{id}{}`", words::QUOTE, words::QUOTE));
        let Some(block) = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()) else {
            return true;
        };
        let name = block.name.text.clone();
        let mut properties: Vec<String> = Vec::new();
        for frame in self.meter.each(animation.keyed(block)) {
            for key in self.meter.each(&frame.keys) {
                self.meter.charge(properties.len());
                if !properties.contains(&key.property) { // unmetered: charged above
                    properties.push(key.property.clone());
                }
            }
        }
        // A heading's range keys `visibility` outside it.
        let ranged = animation.heading_of(block).is_some_and(crate::checked::HeadingDecl::ranged);
        if ranged && !properties.iter().any(|property| property == words::VISIBILITY) { // unmetered: charged as each was pushed
            properties.push(words::VISIBILITY.to_owned());
        }
        let mut fits = true;
        for property in self.meter.each(&properties) {
            let property = property.as_str();
            let part = words::PART_KEYED.contains(&property); // unmetered: a fixed list of words
            let paint = words::PART_PAINT_KEYED.contains(&property); // unmetered: a fixed list of words
            // A `d` keys a `path`'s path data, which no other element has
            // (`keyframes.d_on_shape`).
            if property == words::PATH_DATA && !(matches!(kind, KeyedOn::Part) && tag == "path") {
                let what = match kind {
                    KeyedOn::Part => format!("this `{tag}`, a part drawn by numbers of its own"),
                    KeyedOn::Svg => format!("this `{tag}`, which draws its parts"),
                    KeyedOn::Box => format!("this `{tag}`, a box of the view"),
                };
                let message = format!("`{name}` keys `d` on {what}: `d` is a `path`'s path data, and only a `path` is keyed by it");
                self.refuse(file, animation.span, ids::KEYFRAMES_D_ON_SHAPE, message, ids::KEYFRAMES_D_ON_SHAPE.remedy());
                fits = false;
                continue;
            }
            let (message, fix) = match kind {
                KeyedOn::Part if part || property == "opacity" => continue,
                KeyedOn::Part => {
                    let near = match property {
                        "background-color" | "background" => Some("fill"),
                        "border-color" | "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => Some("stroke"),
                        "border-width" | "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => Some("stroke-width"),
                        _ => None,
                    };
                    let message = match near {
                        Some(near) => format!("`{name}` keys `{property}` on {on}, a part of a drawing, which takes `{near}`"),
                        None if ranged && property == words::VISIBILITY => format!(
                            "`{name}` draws {on}, a part of a drawing, only for a stretch of the block, by `{}=` and `{}=` on its heading, which key `{property}`, and a part has no box: a part is keyed by `opacity`, `fill`, `stroke`, `stroke-width`, `rotate`, `scale` and `translate`",
                            words::FROM,
                            words::TO
                        ),
                        None => format!(
                            "`{name}` keys `{property}` on {on}, a part of a drawing, which has no box: a part is keyed by `opacity`, `fill`, `stroke`, `stroke-width`, `stroke-dasharray`, `stroke-dashoffset`, `rotate`, `scale` and `translate`, and a `path` by `d`"
                        ),
                    };
                    (message, ids::SVG_PART_PROPERTY.remedy())
                }
                KeyedOn::Box if paint && property.starts_with("stroke-dash") => {
                    (format!("`{name}` keys `{property}` on this `{tag}`, and `{property}` dashes the stroke of a part of a drawing, which a box does not have"), ids::SVG_PART_PROPERTY.remedy())
                }
                KeyedOn::Box if paint && property.starts_with("trim-") => {
                    (format!("`{name}` keys `{property}` on this `{tag}`, and `{property}` trims the stroke of a part of a drawing, which a box does not have"), ids::SVG_PART_PROPERTY.remedy())
                }
                KeyedOn::Box if paint => {
                    let near = match property {
                        "fill" => "background-color",
                        "stroke" => "border-color",
                        _ => "border-width",
                    };
                    (format!("`{name}` keys `{property}` on this `{tag}`, and `{property}` paints a part of a drawing; a box takes `{near}`"), ids::SVG_PART_PROPERTY.remedy())
                }
                KeyedOn::Svg | KeyedOn::Box => continue,
            };
            self.refuse(file, animation.span, ids::SVG_PART_PROPERTY, message, fix);
            fits = false;
        }
        fits
    }

    /// A frame's value of `property` that is not one value when the file
    /// compiles, and why (`keyframes.value`).
    fn not_constant(&mut self, file: usize, property: &str, at: Span, why: &str) {
        let message = format!("this value of `{property}` {why}: a frame's values are worked out when the file compiles");
        self.refuse(file, at, ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
    }

    /// A curve, as `animation-timing-function=` writes it in a frame:
    /// quoted text. A curve written bare, a word or `cubic-bezier(…)` with
    /// its numbers, is refused with the edit that quotes it
    /// (`value.unquoted`); a bare word or call that is no curve is refused
    /// as its quoted form is (`easing.value`).
    pub(super) fn curve_value(&mut self, file: usize, value: &syn::Expr) -> Option<Curve> {
        let written = match &value.kind {
            syn::ExprKind::Text(text) => return self.curve(file, text, value.span),
            syn::ExprKind::Name(word) => Some(word.clone()),
            syn::ExprKind::Call { name, arguments } => Some(curve_call_text(name, arguments)),
            _ => None,
        };
        let Some(written) = written else {
            let message = format!("`{}` takes a curve in quotes, such as `\"ease-in-out\"` or `\"cubic-bezier(0.2, 0, 0, 1)\"`", words::TIMING_FUNCTION);
            self.refuse(file, value.span, ids::EASING_VALUE, message, ids::EASING_VALUE.remedy());
            return None;
        };
        self.meter.charge(written.len());
        if read_curve(&written).is_some() {
            self.curve_unquoted(file, value);
            return None;
        }
        self.curve(file, &written, value.span)
    }

    /// A curve on a host-read tag's keyframe: everything [`Self::curve_value`]
    /// accepts, plus `-primer-spring(bounce)` and `-primer-spring(stiffness, damping, mass)`.
    pub(super) fn host_tag_curve_value(&mut self, file: usize, value: &syn::Expr) -> Option<Ease> {
        match &value.kind {
            syn::ExprKind::Text(text) if text.to_ascii_lowercase().starts_with(words::SPRING) => {
                self.meter.charge(text.len());
                match parse_spring(text) {
                    Ok(SpringSpec::Bounce(bounce)) => Some(Ease::Bounce(bounce)),
                    Ok(SpringSpec::Physics { stiffness, damping, mass }) => Some(Ease::Physics { stiffness, damping, mass }),
                    Err(message) => {
                        self.meter.charge(message.len());
                        self.refuse(file, value.span, ids::EASING_VALUE, message, ids::EASING_VALUE.remedy());
                        None
                    }
                }
            }
            syn::ExprKind::Negative(inner) => {
                if let syn::ExprKind::Call { name, arguments } = &inner.kind {
                    let written = format!("-{}", curve_call_text(name, arguments));
                    self.meter.charge(written.len());
                    if written.to_ascii_lowercase().starts_with(words::SPRING) {
                        match parse_spring(&written) {
                            Ok(_) => {
                                self.curve_unquoted(file, value);
                                return None;
                            }
                            Err(message) => {
                                self.meter.charge(message.len());
                                self.refuse(file, value.span, ids::EASING_VALUE, message, ids::EASING_VALUE.remedy());
                                return None;
                            }
                        }
                    }
                }
                self.curve_value(file, value).map(Ease::Curve)
            }
            _ => self.curve_value(file, value).map(Ease::Curve),
        }
    }

    /// The curve `written` names, as CSS names it or `-primer-spring(bounce)`
    /// (`UNIV-7930`); any other (including 3-arg physics spring on fixed-length
    /// keyframe spans) is refused (`easing.value`).
    pub(super) fn curve(&mut self, file: usize, written: &str, at: Span) -> Option<Curve> {
        self.meter.charge(written.len());
        if written.to_ascii_lowercase().starts_with(words::SPRING) {
            return match parse_spring(written) {
                Ok(SpringSpec::Bounce(bounce)) => Some(Curve::SpringBounce(bounce)),
                Ok(SpringSpec::Physics { .. }) => {
                    let message = format!(
                        "`{written}` has no fixed duration and cannot be used on a keyframe span: use `{}(bounce)` instead",
                        words::SPRING
                    );
                    self.meter.charge(message.len());
                    self.refuse(file, at, ids::EASING_VALUE, message, ids::EASING_VALUE.remedy());
                    None
                }
                Err(message) => {
                    self.meter.charge(message.len());
                    self.refuse(file, at, ids::EASING_VALUE, message, ids::EASING_VALUE.remedy());
                    None
                }
            };
        }
        match read_curve(written) {
            Some(curve) => Some(curve),
            None => {
                let cubic = written.to_ascii_lowercase().starts_with(words::CUBIC_BEZIER);
                let message = if cubic {
                    format!("`{written}` is not a curve: `{}` takes four numbers, its two x values from 0 to 1", words::CUBIC_BEZIER)
                } else {
                    format!("`{written}` is not a curve a key eases along")
                };
                self.refuse(file, at, ids::EASING_VALUE, message, ids::EASING_VALUE.remedy());
                None
            }
        }
    }

    /// `animationend=`, written at `at`, which runs `ends`: kept when the
    /// element plays an animation that plays once. One with no
    /// `animation=` is refused (`animationend.no_animation`), one beside an
    /// animation with `infinite` is refused (`animationend.infinite`), and
    /// one beside `animation-timeline=` is refused
    /// (`animation-timeline.with_infinite`). Beside an `animation=` refused
    /// already it is dropped with no refusal of its own.
    pub(super) fn animation_ended(&mut self, file: usize, at: Span, ends: Press, written: bool, followed: bool, animation: Option<&Animation>) -> Option<Press> {
        if followed {
            if written {
                let message = format!("an animation driven by `{}=` follows scroll or drag position and never ends, so `{}=` never runs", words::ANIMATION_TIMELINE, words::ANIMATIONEND);
                self.refuse(file, at, ids::ANIMATION_TIMELINE_WITH_INFINITE, message, ids::ANIMATION_TIMELINE_WITH_INFINITE.remedy());
            }
            return None;
        }
        match animation {
            None if written => None,
            None => {
                let message = format!("this element plays no animation: `{}=` runs its action when the element's own `{}=` ends", words::ANIMATIONEND, words::ANIMATION);
                self.refuse(file, at, ids::ANIMATIONEND_NO_ANIMATION, message, ids::ANIMATIONEND_NO_ANIMATION.remedy());
                None
            }
            Some(animation) if animation.infinite => {
                let name = self.keyframes.get(animation.keyframes).map_or("", |info| info.syntax.name.text.as_str());
                let message = format!("`{name}` plays forever with `{}`, so it never ends and `{}=` never runs", words::INFINITE, words::ANIMATIONEND);
                self.refuse(file, at, ids::ANIMATIONEND_INFINITE, message, ids::ANIMATIONEND_INFINITE.remedy());
                None
            }
            Some(_) => Some(ends),
        }
    }

    /// `animationcue=`, written at `at`, which runs `cued`: kept when the
    /// element plays an animation on its own clock whose block writes a cue,
    /// once or `infinite`, as each play reaches it. One with no `animation=`,
    /// or whose block writes none, is refused (`animationcue.no_cue`). One
    /// beside `animation-timeline=` is refused (`animationcue.with_timeline`).
    /// Beside an `animation=` refused already it is dropped with no refusal
    /// of its own. One on an element an `if` or a `match` shows is refused
    /// (`animationcue.in_if`): that element's play is `infinite` and runs
    /// from the component's start whether the arm is shown or not, so the
    /// action would run while the element is hidden.
    pub(super) fn animation_cued(&mut self, file: usize, at: Span, cued: Press, written: bool, followed: bool, animation: Option<&Animation>) -> Option<Press> {
        if followed {
            if written {
                let message = format!(
                    "an animation driven by `{}=` follows scroll or drag position instead of time, and `{}=` needs an animation that plays on its own clock",
                    words::ANIMATION_TIMELINE,
                    words::ANIMATIONCUE
                );
                self.meter.charge(message.len());
                self.refuse(file, at, ids::ANIMATIONCUE_WITH_TIMELINE, message, ids::ANIMATIONCUE_WITH_TIMELINE.remedy());
            }
            return None;
        }
        let message = match animation {
            None if written => return None,
            None => format!("this element plays no animation: `{}=` runs its action when the element's own `{}=` reaches its block's `{}=`", words::ANIMATIONCUE, words::ANIMATION, words::CUE),
            Some(_) if self.in_side > 0 => {
                let message = format!(
                    "an `{}` or a `{}` shows this element, and its animation plays from when its component is shown, whether the element is or not, so `{}=` would run its action while the element is hidden",
                    words::IF,
                    words::MATCH,
                    words::ANIMATIONCUE
                );
                self.meter.charge(message.len());
                self.refuse(file, at, ids::ANIMATIONCUE_IN_IF, message, ids::ANIMATIONCUE_IN_IF.remedy());
                return None;
            }
            Some(animation) => {
                let Some(info) = self.keyframes.get(animation.keyframes) else { return None };
                // Read from the block as written, its frames under a
                // heading too: blocks may be checked after the views that
                // play them.
                let written = info.syntax.frames.iter().chain(info.syntax.headings.iter().flat_map(|heading| heading.frames.iter())); // unmetered: charged by `meter.each` on the next line
                let cues = self.meter.each(written).any(|frame| frame.attributes.iter().any(|attribute| attribute.name.text == words::CUE)); // unmetered: each frame's attributes, few
                if cues {
                    return self.cue_played(file, animation).then_some(cued);
                }
                format!("`{}` writes no `{}=`, the time `{}=` runs its action at", info.syntax.name.text, words::CUE, words::ANIMATIONCUE)
            }
        };
        self.meter.charge(message.len());
        self.refuse(file, at, ids::ANIMATIONCUE_NO_CUE, message, ids::ANIMATIONCUE_NO_CUE.remedy());
        None
    }

    /// Whether `animation` reaches its block's cue in the part of each play
    /// that plays. A block whose cue and work area are written in one unit
    /// is judged where it is written ([`Self::cue_plays`]); one in percents
    /// whose `work-start=` or `work-end=` is a time is judged here, for
    /// this play's duration, and refused where the animation is written
    /// when the cue falls outside (`keyframes.cue_past_end`). On an
    /// `infinite` play, also refuses a cue sitting right on a nonzero
    /// `work-start=` (where a loop wrap can fire it twice) and a cue within
    /// a frame of the start on `infinite alternate` (where turning forward
    /// again skips callbacks).
    fn cue_played(&mut self, file: usize, animation: &Animation) -> bool {
        let Some(block) = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()) else { return true };
        let Some(cue) = &block.cue else { return true };
        let frames = animation.frames(block);
        let at = animation.key(block, cue.at);
        if let Some((start, end)) = frames.work {
            if at < start || at > end {
                // Said in milliseconds of the play: a block with `fps=` is
                // written in frames at that rate.
                let message = format!(
                    "`{name}`'s `{}=` at `{}` falls at `{}ms` of this {}ms play, outside the part that plays, from `{}ms` to `{}ms` (`{}=` to `{}=`)",
                    words::CUE,
                    spelled_at(cue.at, block.timed),
                    spelled(frames.ms(at).round()),
                    spelled(animation.duration),
                    spelled(frames.ms(start).round()),
                    spelled(frames.ms(end).round()),
                    words::WORK_START,
                    words::WORK_END,
                    name = block.name.text,
                );
                self.meter.charge(message.len());
                self.refuse(file, animation.span, ids::KEYFRAMES_CUE_PAST_END, message, ids::KEYFRAMES_CUE_PAST_END.remedy());
                return false;
            }
            if animation.infinite && !animation.alternate && start > 0.0 && at <= start {
                let message = format!(
                    "`{name}`'s `{}=` at `{}` sits at `{}=`, where an `{}` animation can fire it twice as it wraps: move the cue a frame later",
                    words::CUE,
                    spelled_at(cue.at, block.timed),
                    words::WORK_START,
                    words::INFINITE,
                    name = block.name.text,
                );
                self.meter.charge(message.len());
                self.refuse(file, animation.span, ids::KEYFRAMES_CUE_PAST_END, message, ids::KEYFRAMES_CUE_PAST_END.remedy());
                return false;
            }
        }
        let start = frames.work.map_or(0.0, |(start, _)| start);
        if animation.infinite && animation.alternate && at < start + 1.0 {
            let message = format!(
                "`{name}`'s `{}=` at `{}` is within a frame of the start on an `{} {}` animation, where turning forward again skips callbacks: move the cue later",
                words::CUE,
                spelled_at(cue.at, block.timed),
                words::INFINITE,
                words::ALTERNATE,
                name = block.name.text,
            );
            self.meter.charge(message.len());
            self.refuse(file, animation.span, ids::KEYFRAMES_CUE_PAST_END, message, ids::KEYFRAMES_CUE_PAST_END.remedy());
            return false;
        }
        true
    }

    /// `scroll-timeline="--plans y"` on `tag`: a quoted dashed name and an
    /// optional axis (`block` or `y`, default `block`). Horizontal axes (`x`,
    /// `inline`) are refused because `scroll` only scrolls up and down today.
    /// On any tag other than `scroll`, refused (`scroll-timeline.not_scroll`).
    pub(super) fn scroll_timeline(&mut self, file: usize, tag: &str, attribute: &'a syn::Attribute, scroll_axis: crate::checked::ScrollAxis) -> Option<ScrollTimeline> {
        if tag != "scroll" {
            let message = format!("`{}=` goes on a `scroll`, and this is {} `{tag}`", words::SCROLL_TIMELINE, super::article(tag));
            self.refuse(file, attribute.name.span, ids::SCROLL_TIMELINE_NOT_SCROLL, message, ids::SCROLL_TIMELINE_NOT_SCROLL.remedy());
            return None;
        }
        let value = &attribute.value;
        let syn::ExprKind::Text(written) = &value.kind else {
            let message = format!("`{}=` is given a value worked out as the view runs: it is quoted text written out", words::SCROLL_TIMELINE);
            self.refuse(file, value.span, ids::SCROLL_TIMELINE_VALUE, message, ids::SCROLL_TIMELINE_VALUE.remedy());
            return None;
        };
        self.meter.charge(written.len());
        let tokens: Vec<&str> = written.split_whitespace().collect(); // unmetered: charged above
        let (name, axis) = match tokens.as_slice() {
            [name] => (*name, None),
            [name, axis] => (*name, Some(*axis)),
            [] => {
                let message = format!("`{}=` names no timeline: write a name starting with `--`, such as `\"--plans y\"`", words::SCROLL_TIMELINE);
                self.refuse(file, value.span, ids::SCROLL_TIMELINE_VALUE, message, ids::SCROLL_TIMELINE_VALUE.remedy());
                return None;
            }
            _ => {
                let message = format!("`{}=` takes a timeline name and an optional axis, such as `\"--plans y\"`", words::SCROLL_TIMELINE);
                self.refuse(file, value.span, ids::SCROLL_TIMELINE_VALUE, message, ids::SCROLL_TIMELINE_VALUE.remedy());
                return None;
            }
        };
        if !is_dashed_name(name) {
            let message = format!("`{name}` is not a scroll timeline name: a timeline name starts with `--`, such as `--plans`");
            self.refuse(file, value.span, ids::SCROLL_TIMELINE_VALUE, message, ids::SCROLL_TIMELINE_VALUE.remedy());
            return None;
        }
        let axis = match axis {
            None => match scroll_axis {
                crate::checked::ScrollAxis::X => FollowAxis::X,
                crate::checked::ScrollAxis::Y | crate::checked::ScrollAxis::Both => FollowAxis::Y,
            },
            Some(vertical @ ("block" | "y")) => match scroll_axis {
                crate::checked::ScrollAxis::Y | crate::checked::ScrollAxis::Both => FollowAxis::Y,
                crate::checked::ScrollAxis::X => {
                    let message = format!("`{vertical}` can never move here: this `scroll` has `axis=\"x\"`, so write `x` or `axis=\"both\"`");
                    let fix = Remedy::written(Written::ScrollTimelineAxis, format!("Write `{}=\"{name} x\"`.", words::SCROLL_TIMELINE));
                    let write = Some(ids::Edit { at: value.span, text: format!("\"{name} x\"") });
                    self.raise(Raised { write, ..Raised::new(file, value.span, ids::SCROLL_TIMELINE_AXIS, message, fix) });
                    return None;
                }
            },
            Some(horizontal @ ("inline" | "x")) => match scroll_axis {
                crate::checked::ScrollAxis::X | crate::checked::ScrollAxis::Both => FollowAxis::X,
                crate::checked::ScrollAxis::Y => {
                    let message = format!("`{horizontal}` can never move here: this `scroll` only scrolls up and down, so write `y` or add `axis=\"x\"`");
                    let fix = Remedy::written(Written::ScrollTimelineAxis, format!("Write `{}=\"{name} y\"`.", words::SCROLL_TIMELINE));
                    let write = Some(ids::Edit { at: value.span, text: format!("\"{name} y\"") });
                    self.raise(Raised { write, ..Raised::new(file, value.span, ids::SCROLL_TIMELINE_AXIS, message, fix) });
                    return None;
                }
            },
            Some(other) => {
                let message = format!("`{other}` is not a scroll axis: write `block`, `y`, `inline`, or `x`");
                self.refuse(file, value.span, ids::SCROLL_TIMELINE_VALUE, message, ids::SCROLL_TIMELINE_VALUE.remedy());
                return None;
            }
        };
        Some(ScrollTimeline { span: value.span, name: name.to_string(), axis })
    }

    /// `-primer-drag-timeline="--swipe x"` or `"--swipe y"` on an element with
    /// swipe handlers matching that axis.
    pub(super) fn drag_timeline(&mut self, file: usize, tag: &str, attribute: &'a syn::Attribute, place: DragPlace) -> Option<DragTimeline> {
        let swipe_axis = match place {
            DragPlace::Swipeable(axis) => axis,
            DragPlace::Scroll => {
                let message = format!("`{}=` goes on an element with swipe handlers, not on a `scroll`: use `{}=` on a `scroll`", words::DRAG_TIMELINE, words::SCROLL_TIMELINE);
                self.refuse(file, attribute.name.span, ids::DRAG_TIMELINE_NOT_DRAGGABLE, message, ids::DRAG_TIMELINE_NOT_DRAGGABLE.remedy());
                return None;
            }
            DragPlace::Input => {
                let message = format!("`{}=` goes on a swipeable element, and an `{}` takes no swipe handlers", words::DRAG_TIMELINE, words::INPUT);
                self.refuse(file, attribute.name.span, ids::DRAG_TIMELINE_NOT_DRAGGABLE, message, Remedy::here(Written::DragTimelineOnInput, ids::DRAG_TIMELINE_ON_INPUT));
                return None;
            }
            DragPlace::SvgPart => {
                let message = format!("`{}=` goes on a swipeable element, and an `svg` `{tag}` part takes no swipe handlers", words::DRAG_TIMELINE);
                self.refuse(file, attribute.name.span, ids::DRAG_TIMELINE_NOT_DRAGGABLE, message, Remedy::written_ways(Written::DragTimelineOnSvgPart, ids::DRAG_TIMELINE_ON_SVG_PART.to_owned(), 2));
                return None;
            }
            DragPlace::Plain => {
                let message = format!("`{}=` goes on an element with `{}=`, `{}=`, `{}=`, or `{}=`, and this `{tag}` has none", words::DRAG_TIMELINE, words::SWIPERIGHT, words::SWIPELEFT, words::SWIPEUP, words::SWIPEDOWN);
                self.refuse(file, attribute.name.span, ids::DRAG_TIMELINE_NOT_DRAGGABLE, message, ids::DRAG_TIMELINE_NOT_DRAGGABLE.remedy());
                return None;
            }
        };
        let value = &attribute.value;
        let syn::ExprKind::Text(written) = &value.kind else {
            let message = format!("`{}=` is given a value worked out as the view runs: it is quoted text written out", words::DRAG_TIMELINE);
            self.refuse(file, value.span, ids::DRAG_TIMELINE_VALUE, message, ids::DRAG_TIMELINE_VALUE.remedy());
            return None;
        };
        self.meter.charge(written.len());
        let tokens: Vec<&str> = written.split_whitespace().collect(); // unmetered: charged above
        let [name, axis] = tokens.as_slice() else {
            let message = format!("`{}=` takes a timeline name starting with `--` followed by `x` or `y`, such as `\"--swipe x\"`", words::DRAG_TIMELINE);
            self.refuse(file, value.span, ids::DRAG_TIMELINE_VALUE, message, ids::DRAG_TIMELINE_VALUE.remedy());
            return None;
        };
        if !is_dashed_name(name) {
            let message = format!("`{name}` is not a drag timeline name: a timeline name starts with `--`, such as `--swipe`");
            self.refuse(file, value.span, ids::DRAG_TIMELINE_VALUE, message, ids::DRAG_TIMELINE_VALUE.remedy());
            return None;
        }
        let axis = match (*axis, swipe_axis) {
            ("x", FollowAxis::X) => FollowAxis::X,
            ("y", FollowAxis::Y) => FollowAxis::Y,
            ("y", FollowAxis::X) => {
                let message = format!("`y` does not match `{}=` or `{}=`: those drag horizontally, so write `x`", words::SWIPERIGHT, words::SWIPELEFT);
                self.refuse(file, value.span, ids::DRAG_TIMELINE_VALUE, message, ids::DRAG_TIMELINE_VALUE.remedy());
                return None;
            }
            ("x", FollowAxis::Y) => {
                let message = format!("`x` does not match `{}=` or `{}=`: those drag vertically, so write `y`", words::SWIPEUP, words::SWIPEDOWN);
                self.refuse(file, value.span, ids::DRAG_TIMELINE_VALUE, message, ids::DRAG_TIMELINE_VALUE.remedy());
                return None;
            }
            (other, _) => {
                let message = format!("`{other}` is not a drag axis: write `x` or `y`");
                self.refuse(file, value.span, ids::DRAG_TIMELINE_VALUE, message, ids::DRAG_TIMELINE_VALUE.remedy());
                return None;
            }
        };
        Some(DragTimeline { span: value.span, name: (*name).to_string(), axis })
    }

    /// `animation-timeline="--plans"` or `animation-timeline="-primer-presentation"`
    /// beside `animation=`: a quoted dashed name resolved against the
    /// component's `scroll` and swipeable elements, or the built-in route
    /// presentation progress timeline.
    pub(super) fn animation_timeline(&mut self, file: usize, attribute: &'a syn::Attribute, has_animation: bool) -> Option<(Span, String)> {
        if !has_animation {
            let message = format!("this element plays no animation: `{}=` drives the element's own `{}=` from a scroll, drag, or presentation timeline", words::ANIMATION_TIMELINE, words::ANIMATION);
            self.refuse(file, attribute.name.span, ids::ANIMATION_TIMELINE_NO_ANIMATION, message, ids::ANIMATION_TIMELINE_NO_ANIMATION.remedy());
            return None;
        }
        let value = &attribute.value;
        let syn::ExprKind::Text(written) = &value.kind else {
            let message = format!("`{}=` is given a value worked out as the view runs: it is quoted text written out", words::ANIMATION_TIMELINE);
            self.refuse(file, value.span, ids::ANIMATION_TIMELINE_VALUE, message, ids::ANIMATION_TIMELINE_VALUE.remedy());
            return None;
        };
        self.meter.charge(written.len());
        let tokens: Vec<&str> = written.split_whitespace().collect(); // unmetered: charged above
        let [name] = tokens.as_slice() else {
            let message = format!(
                "`{}=` takes one timeline name starting with `--` (such as `\"--plans\"`), `\"{}\"`, or `\"{}\"`",
                words::ANIMATION_TIMELINE,
                words::PRESENTATION_TIMELINE,
                words::PRESENTATION_COVER_TIMELINE,
            );
            self.refuse(file, value.span, ids::ANIMATION_TIMELINE_VALUE, message, ids::ANIMATION_TIMELINE_VALUE.remedy());
            return None;
        };
        if *name != words::PRESENTATION_TIMELINE && *name != words::PRESENTATION_COVER_TIMELINE && !is_dashed_name(name) {
            let message = format!(
                "`{name}` is not a timeline name: a timeline name starts with `--` (such as `--plans`), or is `{}` or `{}`",
                words::PRESENTATION_TIMELINE,
                words::PRESENTATION_COVER_TIMELINE,
            );
            self.refuse(file, value.span, ids::ANIMATION_TIMELINE_VALUE, message, ids::ANIMATION_TIMELINE_VALUE.remedy());
            return None;
        }
        Some((value.span, (*name).to_string()))
    }

    /// `animation-range="0 120"` or `"0% 50%"` or `"normal"` beside
    /// `animation-timeline=`: point endpoints (`FollowRangeUnit::Points`) or
    /// percent endpoints (`FollowRangeUnit::Fraction`). Values past `f32`'s
    /// bounds are held; an empty range (start equals end) is refused.
    pub(super) fn animation_range(&mut self, file: usize, attribute: &'a syn::Attribute, has_timeline: bool) -> Option<(FollowRangeUnit, f32, f32)> {
        if !has_timeline {
            let message = format!("`{}=` sets where a scroll or drag timeline runs its animation, and this element has no `{}=`", words::ANIMATION_RANGE, words::ANIMATION_TIMELINE);
            self.refuse(file, attribute.name.span, ids::ANIMATION_RANGE_VALUE, message, ids::ANIMATION_RANGE_VALUE.remedy());
            return None;
        }
        let value = &attribute.value;
        let syn::ExprKind::Text(written) = &value.kind else {
            let message = format!("`{}=` is given a value worked out as the view runs: it is quoted text written out", words::ANIMATION_RANGE);
            self.refuse(file, value.span, ids::ANIMATION_RANGE_VALUE, message, ids::ANIMATION_RANGE_VALUE.remedy());
            return None;
        };
        self.meter.charge(written.len());
        let tokens: Vec<&str> = written.split_whitespace().collect(); // unmetered: charged above
        let parsed = match tokens.as_slice() {
            [only] if only.eq_ignore_ascii_case(words::NORMAL_DIRECTION) => Some((FollowRangeUnit::Fraction, 0.0_f32, 1.0_f32)),
            [first, second] => match (range_endpoint(first), range_endpoint(second)) {
                (Some(RangeEndpoint::Normal), Some(RangeEndpoint::Normal)) => Some((FollowRangeUnit::Fraction, 0.0, 1.0)),
                (Some(RangeEndpoint::Points(start)), Some(RangeEndpoint::Points(end))) => Some((FollowRangeUnit::Points, start, end)),
                (Some(RangeEndpoint::Percent(start)), Some(RangeEndpoint::Percent(end))) => Some((FollowRangeUnit::Fraction, start, end)),
                (Some(RangeEndpoint::Normal), Some(RangeEndpoint::Percent(end))) => Some((FollowRangeUnit::Fraction, 0.0, end)),
                (Some(RangeEndpoint::Percent(start)), Some(RangeEndpoint::Normal)) => Some((FollowRangeUnit::Fraction, start, 1.0)),
                (Some(RangeEndpoint::Points(_)), Some(RangeEndpoint::Percent(_) | RangeEndpoint::Normal))
                | (Some(RangeEndpoint::Percent(_) | RangeEndpoint::Normal), Some(RangeEndpoint::Points(_))) => {
                    let message = format!("`{}=` mixes points and percents: write both ends in points or both as percents", words::ANIMATION_RANGE);
                    self.refuse(file, value.span, ids::ANIMATION_RANGE_VALUE, message, ids::ANIMATION_RANGE_VALUE.remedy());
                    return None;
                }
                _ => None,
            },
            _ => None,
        };
        let Some((unit, start, end)) = parsed else {
            let message = format!("`{written}` is not a range: write `\"normal\"`, two lengths in points such as `\"0 120\"`, or two percents such as `\"0% 50%\"`");
            self.refuse(file, value.span, ids::ANIMATION_RANGE_VALUE, message, ids::ANIMATION_RANGE_VALUE.remedy());
            return None;
        };
        if start == end {
            let message = format!("`{}=` starts and ends at the same place: the start and end must be different", words::ANIMATION_RANGE);
            self.refuse(file, value.span, ids::ANIMATION_RANGE_VALUE, message, ids::ANIMATION_RANGE_VALUE.remedy());
            return None;
        }
        if !(end - start).is_finite() {
            let message = format!("`{}=` spans more than a number can hold: write smaller start and end values", words::ANIMATION_RANGE);
            self.refuse(file, value.span, ids::ANIMATION_RANGE_VALUE, message, ids::ANIMATION_RANGE_VALUE.remedy());
            return None;
        }
        Some((unit, start, end))
    }

    /// Resolves every `scroll-timeline`, `-primer-drag-timeline` and
    /// `animation-timeline` inside one component's view: refuses duplicate
    /// timeline names in the same component (`scroll-timeline.value` /
    /// `drag-timeline.value`) and any `animation-timeline` naming no timeline
    /// in this component (`animation-timeline.unknown`).
    pub(super) fn scroll_timelines(&mut self, component: usize, view: &mut [ViewNode]) {
        let file = self.site_file(Site::Component(component));
        self.scroll_timelines_in(file, view);
    }

    /// Resolves component-/row-scoped `anchor="--name"` declarations and
    /// `overlay anchor="--name"` references mirroring `scroll_timelines`.
    pub(super) fn anchors_and_overlays(&mut self, component: usize, view: &mut [ViewNode]) {
        let file = self.site_file(Site::Component(component));
        self.anchors_in(file, view);
    }

    fn anchors_in(&mut self, file: usize, view: &mut [ViewNode]) {
        let mut declared: HashMap<String, (Span, Span)> = HashMap::new();
        self.collect_anchors(file, view, &mut declared);
        self.resolve_overlays(file, view, &declared);
    }

    fn collect_anchors(&mut self, file: usize, nodes: &[ViewNode], declared: &mut HashMap<String, (Span, Span)>) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(element) => {
                    if let Some(anchor) = &element.anchor {
                        if let Some(&(_, first)) = declared.get(&anchor.name) {
                            let message = format!(
                                "`{}` is already declared on another element in this component: each anchor in a component or `for` row must have its own name",
                                anchor.name
                            );
                            let also = vec![Seen { file, at: first, note: format!("the first `{}` is here", anchor.name) }];
                            self.raise(Raised {
                                also,
                                ..Raised::new(file, anchor.span, ids::OVERLAY_ANCHOR_DUPLICATE, message, ids::OVERLAY_ANCHOR_DUPLICATE.remedy())
                            });
                        } else {
                            declared.insert(anchor.name.clone(), (element.span, anchor.span));
                        }
                    }
                    self.collect_anchors(file, &element.children, declared);
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.collect_anchors(file, core::slice::from_ref(then.as_ref()), declared);
                    if let Some(otherwise) = otherwise {
                        self.collect_anchors(file, core::slice::from_ref(otherwise.as_ref()), declared);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.collect_anchors(file, core::slice::from_ref(&case.shows), declared);
                    }
                }
                ViewNode::Use(_) | ViewNode::For(_) => {}
                ViewNode::Children { fallback, .. } => {
                    if !fallback.is_empty() {
                        self.collect_anchors(file, fallback, declared);
                    }
                }
            }
        }
    }

    fn resolve_overlays(&mut self, file: usize, nodes: &mut [ViewNode], declared: &HashMap<String, (Span, Span)>) {
        for node in self.meter.each(nodes.iter_mut()) {
            match node {
                ViewNode::Element(element) => {
                    if let Some(ov) = &mut element.overlay {
                        if let Some(&(anchor_el_span, _)) = declared.get(&ov.anchor_name) {
                            ov.anchor_element_span = anchor_el_span;
                        } else {
                            let message = format!(
                                "no element in this component or `for` row declares `{}=\"{}\"`",
                                words::ANCHOR,
                                ov.anchor_name
                            );
                            let span = ov.anchor_span_attr;
                            self.refuse(file, span, ids::OVERLAY_UNKNOWN_ANCHOR, message, ids::OVERLAY_UNKNOWN_ANCHOR.remedy());
                            element.overlay = None;
                        }
                    }
                    self.resolve_overlays(file, &mut element.children, declared);
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.resolve_overlays(file, core::slice::from_mut(then.as_mut()), declared);
                    if let Some(otherwise) = otherwise {
                        self.resolve_overlays(file, core::slice::from_mut(otherwise.as_mut()), declared);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases.iter_mut()) {
                        self.resolve_overlays(file, core::slice::from_mut(&mut case.shows), declared);
                    }
                }
                ViewNode::Use(used) => {
                    if !used.children.is_empty() {
                        self.anchors_in(file, &mut used.children);
                    }
                    for slot_fill in self.meter.each(used.named_slots.iter_mut()) {
                        if !slot_fill.nodes.is_empty() {
                            self.anchors_in(file, &mut slot_fill.nodes);
                        }
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.anchors_in(file, &mut row.body);
                    } else {
                        if !row.row.children.is_empty() {
                            self.anchors_in(file, &mut row.row.children);
                        }
                        for slot_fill in self.meter.each(row.row.named_slots.iter_mut()) {
                            if !slot_fill.nodes.is_empty() {
                                self.anchors_in(file, &mut slot_fill.nodes);
                            }
                        }
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    if !fallback.is_empty() {
                        self.resolve_overlays(file, fallback, declared);
                    }
                }
            }
        }
    }

    /// Resolves `scroll-timeline=` / `-primer-drag-timeline=` within one component
    /// board scope. Inline `for` bodies and slotted `use` children lower into
    /// their own synthetic components, so each gets its own isolated timeline
    /// scope rather than binding to a scroll/drag source on an outer board.
    fn scroll_timelines_in(&mut self, file: usize, view: &mut [ViewNode]) {
        let mut board_declared: HashMap<String, Span> = HashMap::new();
        let mut declared: HashMap<String, (Span, Span, FollowAxis, f32)> = HashMap::new();
        self.collect_scroll_timelines(file, view, &mut board_declared, &mut declared);
        self.resolve_scroll_timelines(file, view, &mut board_declared, &declared, false);
    }

    fn collect_scroll_timelines(
        &mut self,
        file: usize,
        nodes: &[ViewNode],
        board_declared: &mut HashMap<String, Span>,
        declared: &mut HashMap<String, (Span, Span, FollowAxis, f32)>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(element) => {
                    if let Some(timeline) = &element.scroll_timeline {
                        if let Some(&first) = board_declared.get(&timeline.name) {
                            let message = format!("`{}` is already declared on another element in this component: each timeline in a component has its own name", timeline.name);
                            let also = vec![Seen { file, at: first, note: format!("the first `{}` is here", timeline.name) }];
                            self.raise(Raised { also, ..Raised::new(file, timeline.span, ids::SCROLL_TIMELINE_VALUE, message, ids::SCROLL_TIMELINE_VALUE.remedy()) });
                        } else {
                            board_declared.insert(timeline.name.clone(), timeline.span);
                            declared.insert(timeline.name.clone(), (element.span, timeline.span, timeline.axis, 1.0));
                        }
                    }
                    if let Some(timeline) = &element.drag_timeline {
                        if let Some(&first) = board_declared.get(&timeline.name) {
                            let message = format!("`{}` is already declared on another element in this component: each timeline in a component has its own name", timeline.name);
                            let also = vec![Seen { file, at: first, note: format!("the first `{}` is here", timeline.name) }];
                            self.raise(Raised { also, ..Raised::new(file, timeline.span, ids::DRAG_TIMELINE_VALUE, message, ids::DRAG_TIMELINE_VALUE.remedy()) });
                        } else {
                            let default_end = if (element.swipeleft.is_some() && element.swiperight.is_none())
                                || (element.swipeup.is_some() && element.swipedown.is_none())
                            {
                                -1.0
                            } else {
                                1.0
                            };
                            board_declared.insert(timeline.name.clone(), timeline.span);
                            declared.insert(timeline.name.clone(), (element.span, timeline.span, timeline.axis, default_end));
                        }
                    }
                    self.collect_scroll_timelines(file, &element.children, board_declared, declared);
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.collect_scroll_timelines(file, core::slice::from_ref(then.as_ref()), board_declared, declared);
                    if let Some(otherwise) = otherwise {
                        self.collect_scroll_timelines(file, core::slice::from_ref(otherwise.as_ref()), board_declared, declared);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.collect_scroll_timelines(file, core::slice::from_ref(&case.shows), board_declared, declared);
                    }
                }
                ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => {}
            }
        }
    }

    fn resolve_scroll_timelines(
        &mut self,
        file: usize,
        nodes: &mut [ViewNode],
        board_declared: &mut HashMap<String, Span>,
        declared: &HashMap<String, (Span, Span, FollowAxis, f32)>,
        in_single_node_arm: bool,
    ) {
        for node in self.meter.each(nodes.iter_mut()) {
            match node {
                ViewNode::Element(element) => {
                    self.resolve_element_follow(file, element, declared);
                    if let Some(svg) = &mut element.svg {
                        self.resolve_parts_follow(file, &mut svg.parts, declared);
                    }
                    self.resolve_scroll_timelines(file, &mut element.children, board_declared, declared, false);
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.resolve_scroll_timelines(file, core::slice::from_mut(then.as_mut()), board_declared, declared, true);
                    if let Some(otherwise) = otherwise {
                        self.resolve_scroll_timelines(file, core::slice::from_mut(otherwise.as_mut()), board_declared, declared, true);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases.iter_mut()) {
                        self.resolve_scroll_timelines(file, core::slice::from_mut(&mut case.shows), board_declared, declared, true);
                    }
                }
                ViewNode::Use(used) => {
                    if !used.children.is_empty() {
                        self.scroll_timelines_in(file, &mut used.children);
                    }
                    for slot_fill in self.meter.each(used.named_slots.iter_mut()) {
                        if !slot_fill.nodes.is_empty() {
                            self.scroll_timelines_in(file, &mut slot_fill.nodes);
                        }
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.scroll_timelines_in(file, &mut row.body);
                    } else {
                        if !row.row.children.is_empty() {
                            self.scroll_timelines_in(file, &mut row.row.children);
                        }
                        for slot_fill in self.meter.each(row.row.named_slots.iter_mut()) {
                            if !slot_fill.nodes.is_empty() {
                                self.scroll_timelines_in(file, &mut slot_fill.nodes);
                            }
                        }
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    if !fallback.is_empty() {
                        let packs_into_synth = in_single_node_arm
                            && !(fallback.len() == 1
                                && matches!(
                                    fallback.first(),
                                    Some(ViewNode::Element(_) | ViewNode::Use(_) | ViewNode::Children { .. })
                                ));
                        if packs_into_synth {
                            self.scroll_timelines_in(file, fallback);
                        } else {
                            self.meter.charge(declared.len().saturating_add(1));
                            let mut fb_declared = declared.clone();
                            self.collect_scroll_timelines(file, fallback, board_declared, &mut fb_declared);
                            self.resolve_scroll_timelines(file, fallback, board_declared, &fb_declared, in_single_node_arm);
                        }
                    }
                }
            }
        }
    }

    fn resolve_parts_follow(&mut self, file: usize, parts: &mut [out::ElementDecl], declared: &HashMap<String, (Span, Span, FollowAxis, f32)>) {
        for part in self.meter.each(parts.iter_mut()) {
            self.resolve_element_follow(file, part, declared);
            if let Some(drawn) = &mut part.part {
                self.resolve_parts_follow(file, &mut drawn.parts, declared);
            }
        }
    }

    fn resolve_element_follow(&mut self, file: usize, element: &mut out::ElementDecl, declared: &HashMap<String, (Span, Span, FollowAxis, f32)>) {
        let mut dropped_own_clock: Option<usize> = None;
        if let Some(animation) = &mut element.animation
            && let Some(follow) = &mut animation.follow
        {
            if follow.name == words::PRESENTATION_TIMELINE || follow.name == words::PRESENTATION_COVER_TIMELINE {
                if follow.unit == FollowRangeUnit::Points {
                    let message = format!(
                        "`{}` progress runs from `0%` to `100%`, so `{}=` must use percents (such as `\"0% 50%\"`) or `\"normal\"`",
                        follow.name,
                        words::ANIMATION_RANGE
                    );
                    self.refuse(file, follow.span, ids::ANIMATION_RANGE_VALUE, message, ids::ANIMATION_RANGE_VALUE.remedy());
                    dropped_own_clock = Some(animation.clock);
                    element.animation = None;
                } else {
                    follow.axis = if follow.name == words::PRESENTATION_COVER_TIMELINE {
                        FollowAxis::PresentationCover
                    } else {
                        FollowAxis::Presentation
                    };
                    if follow.default_range {
                        follow.range_end = 1.0;
                    }
                }
            } else {
                match declared.get(&follow.name) {
                    Some(&(source, _, axis, default_end)) => {
                        follow.source = source;
                        follow.axis = axis;
                        if follow.default_range {
                            follow.range_end = default_end;
                        }
                    }
                    None => {
                        let message = format!("no `scroll` or swipeable element in this component declares `{}` or `{}` named `{}`", words::SCROLL_TIMELINE, words::DRAG_TIMELINE, follow.name);
                        self.refuse(file, follow.span, ids::ANIMATION_TIMELINE_UNKNOWN, message, ids::ANIMATION_TIMELINE_UNKNOWN.remedy());
                        dropped_own_clock = Some(animation.clock);
                        element.animation = None;
                    }
                }
            }
        }
        if let Some(dropped_clock) = dropped_own_clock {
            element.graphics_keys.retain(|join| !(join.own && join.animation.clock == dropped_clock));
        }
        if let Some(own_anim) = element.animation.as_ref()
            && let Some(resolved_follow) = own_anim.follow.as_ref()
        {
            let own_clock = own_anim.clock;
            for join in self.meter.each(element.graphics_keys.iter_mut()) {
                if join.own && join.animation.clock == own_clock {
                    join.animation.follow = Some(resolved_follow.clone());
                }
            }
        }
        // Propagate resolved follow onto any part joins created during `svg_decl`.
        for joined in self.meter.each(element.joins.iter_mut()) {
            if let Some(follow) = &mut joined.follow {
                if follow.name == words::PRESENTATION_TIMELINE || follow.name == words::PRESENTATION_COVER_TIMELINE {
                    follow.axis = if follow.name == words::PRESENTATION_COVER_TIMELINE {
                        FollowAxis::PresentationCover
                    } else {
                        FollowAxis::Presentation
                    };
                    if follow.default_range {
                        follow.range_end = 1.0;
                    }
                } else if let Some(&(source, _, axis, default_end)) = declared.get(&follow.name) {
                    follow.source = source;
                    follow.axis = axis;
                    if follow.default_range {
                        follow.range_end = default_end;
                    }
                }
            }
        }
    }

    /// `animation=` on the element `tag`, whose `id` is `id`, read as CSS's
    /// shorthand for one animation. In a block of headings, the element's
    /// own frames are those of the heading that names `id`.
    /// When `follow` is given (beside `animation-timeline=`), the animation
    /// follows a scroll position rather than time: duration is ignored,
    /// `infinite`, `alternate` and nonzero delays are refused, and an
    /// element under an `if` or `match` is allowed.
    pub(super) fn animation(&mut self, file: usize, attribute: &'a syn::Attribute, tag: &str, id: Option<&str>, followed: bool, follow: Option<Follow>) -> Option<Animation> {
        self.animation_inner(file, attribute, tag, id, followed, follow, AnimationAttr::Normal, false)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn animation_for(&mut self, file: usize, attribute: &'a syn::Attribute, tag: &str, id: Option<&str>, followed: bool, follow: Option<Follow>, is_graphics: bool) -> Option<Animation> {
        self.animation_inner(file, attribute, tag, id, followed, follow, AnimationAttr::Normal, is_graphics)
    }

    /// `-primer-exit-animation=` on the element `tag`: the one-shot form of CSS's
    /// `animation` shorthand played as the element leaves the view.
    pub(super) fn exit_animation(&mut self, file: usize, attribute: &'a syn::Attribute, tag: &str, id: Option<&str>, is_graphics: bool) -> Option<Animation> {
        self.animation_inner(file, attribute, tag, id, false, None, AnimationAttr::Exit, is_graphics)
    }

    /// `-primer-enter-animation=` on the element `tag`: one-shot animation played
    /// automatically on mount (allowed inside `if`/`match`/`for`).
    pub(super) fn enter_animation(&mut self, file: usize, attribute: &'a syn::Attribute, tag: &str, id: Option<&str>, is_graphics: bool) -> Option<Animation> {
        self.animation_inner(file, attribute, tag, id, false, None, AnimationAttr::Enter, is_graphics)
    }

    #[allow(clippy::too_many_arguments)]
    fn animation_inner(
        &mut self,
        file: usize,
        attribute: &'a syn::Attribute,
        tag: &str,
        id: Option<&str>,
        followed: bool,
        follow: Option<Follow>,
        attr_kind: AnimationAttr,
        is_graphics: bool,
    ) -> Option<Animation> {
        let attr = match attr_kind {
            AnimationAttr::Normal => words::ANIMATION,
            AnimationAttr::Enter => words::ENTER_ANIMATION,
            AnimationAttr::Exit => words::EXIT_ANIMATION,
        };
        let exit = attr_kind == AnimationAttr::Exit;
        let value = &attribute.value;
        let syn::ExprKind::Text(written) = &value.kind else {
            let kind = if exit { ids::EXIT_ANIMATION_BOUND } else { ids::ANIMATION_BOUND };
            let message = format!("`{attr}=` is given a value worked out as the view runs: it is quoted text written out");
            self.refuse(file, value.span, kind, message, kind.remedy());
            return None;
        };
        self.meter.charge(written.len());
        let placed = self.written_at(file, value.span).is_some_and(|source| syn::quoted_as_written(source, written));
        let parts = parts(written, value.span, placed);
        if let Some(comma) = parts.iter().find(|part| part.text == ",") { // unmetered: charged above
            let message = format!("`{attr}=` gives this element a second animation after the comma: an element plays one");
            self.refuse(file, comma.at, ids::ANIMATION_MANY, message, ids::ANIMATION_MANY.remedy());
            return None;
        }
        let mut name: Option<&Part<'_>> = None;
        let (mut times, mut curve, mut infinite, mut alternate) = (Vec::new(), None, false, false);
        let (mut direction_written, mut fill_written) = (false, false);
        let mut curve_written = None;
        let mut refused = false;
        for part in &parts { // unmetered: charged above
            let word = part.text;
            let again = |seen: bool| seen.then(|| format!("`{word}` is written twice"));
            let wrong = match word {
                words::INFINITE if attr_kind == AnimationAttr::Exit => {
                    Some((ids::EXIT_ANIMATION_LOOPS, format!("`{}` does not apply on `{}=`: an exit animation plays once as the element leaves", words::INFINITE, words::EXIT_ANIMATION)))
                }
                words::INFINITE if attr_kind == AnimationAttr::Enter => {
                    Some((ids::ANIMATION_VALUE, format!("`{}` does not apply on `{}=`: an enter animation plays once as the element appears", words::INFINITE, words::ENTER_ANIMATION)))
                }
                words::INFINITE if followed => {
                    Some((ids::ANIMATION_TIMELINE_WITH_INFINITE, format!("`{}` does not apply beside `{}=`: an animation driven by a scroll or drag timeline does not loop", words::INFINITE, words::ANIMATION_TIMELINE)))
                }
                words::INFINITE => {
                    let twice = again(infinite);
                    infinite = true;
                    twice.map(|message| (ids::ANIMATION_VALUE, message))
                }
                words::ALTERNATE if attr_kind == AnimationAttr::Exit => {
                    Some((ids::EXIT_ANIMATION_LOOPS, format!("`{}` does not apply on `{}=`: an exit animation plays once as the element leaves", words::ALTERNATE, words::EXIT_ANIMATION)))
                }
                words::ALTERNATE if attr_kind == AnimationAttr::Enter => {
                    Some((ids::ANIMATION_VALUE, format!("`{}` does not apply on `{}=`: an enter animation plays once as the element appears", words::ALTERNATE, words::ENTER_ANIMATION)))
                }
                words::ALTERNATE if followed => {
                    Some((ids::ANIMATION_TIMELINE_WITH_INFINITE, format!("`{}` does not apply beside `{}=`: an animation driven by a scroll or drag timeline does not alternate", words::ALTERNATE, words::ANIMATION_TIMELINE)))
                }
                words::ALTERNATE | words::NORMAL_DIRECTION => {
                    let twice = again(alternate);
                    alternate |= word == words::ALTERNATE;
                    direction_written = true;
                    twice.map(|message| (ids::ANIMATION_VALUE, message))
                }
                "reverse" | "alternate-reverse" => Some((ids::ANIMATION_DIRECTION, format!("`{word}` plays the animation backward"))),
                "forwards" | "backwards" | "both" => Some((ids::ANIMATION_FILL, format!("`{word}` holds a key's value outside the animation's plays"))),
                "none" => {
                    fill_written = true;
                    None
                }
                "running" => None,
                "paused" => Some((ids::ANIMATION_VALUE, format!("`{word}` holds the animation still: an element plays its animation from when it is shown"))),
                _ if time(word).is_some() => {
                    times.push((time(word).unwrap_or_default(), part.at));
                    None
                }
                _ if count(word).is_some() => match count(word) {
                    Some(1.0) => None,
                    _ => Some((ids::ANIMATION_COUNT, format!("`{word}` is a count of plays: an animation plays once, or forever with `{}`", words::INFINITE))),
                },
                // A block's name the author declared wins over Nux's own
                // curve words while no name is read; CSS's own do not.
                _ if name.is_none() && NUX_CURVES.contains(&word.to_ascii_lowercase().as_str()) && self.visible_keyframes_id(file, word).is_some() => {
                    name = Some(part);
                    None
                }
                _ if curve_word(word) => {
                    if curve.is_some() {
                        Some((ids::ANIMATION_VALUE, "a second curve is written".to_string()))
                    } else {
                        match self.curve(file, word, part.at) {
                            // Where the name is, only when each character of the
                            // quoted value stands for itself.
                            Some(read) => (curve, curve_written) = (Some(read), Some(CurveWritten { name: word.to_string(), at: placed.then_some(part.at) })),
                            None => refused = true,
                        }
                        None
                    }
                }
                _ if name.is_none() => {
                    name = Some(part);
                    None
                }
                _ => Some((ids::ANIMATION_VALUE, format!("`{word}` is not a part of `{attr}=`"))),
            };
            if let Some((kind, message)) = wrong {
                self.refuse(file, part.at, kind, message, kind.remedy());
                refused = true;
            }
        }
        if let Some((_, at)) = times.get(2) {
            self.refuse(file, *at, ids::ANIMATION_VALUE, "a third time is written: the first is the duration and the second the delay".to_string(), ids::ANIMATION_VALUE.remedy());
            refused = true;
        }
        let duration = times.first().copied();
        if let Some((duration, at)) = duration.filter(|(duration, _)| *duration < 0.0) {
            let message = format!("a duration of `{}ms` is below 0: an animation lasts some time", spelled(duration));
            self.refuse(file, at, ids::ANIMATION_DURATION, message, ids::ANIMATION_DURATION.remedy());
            refused = true;
        }
        let delay = times.get(1).copied();
        if let Some((_, at)) = delay.filter(|(delay, _)| *delay < 0.0) {
            self.refuse(file, at, ids::ANIMATION_DELAY, "a delay below 0 starts the animation partway through its first play".to_string(), ids::ANIMATION_DELAY.remedy());
            refused = true;
        } else if followed
            && let Some((delay, at)) = delay.filter(|(delay, _)| *delay > 0.0)
        {
            let message = format!("a delay of `{}ms` does not apply beside `{}=`: set where the animation starts with `{}=`", spelled(delay), words::ANIMATION_TIMELINE, words::ANIMATION_RANGE);
            self.refuse(file, at, ids::ANIMATION_TIMELINE_DELAY, message, ids::ANIMATION_TIMELINE_DELAY.remedy());
            refused = true;
        }
        let Some(name) = name else {
            if !refused {
                let message = format!("`{attr}=` names no block: it starts with the name of a `{}` block", words::KEYFRAMES);
                self.refuse(file, value.span, ids::ANIMATION_VALUE, message, ids::ANIMATION_VALUE.remedy());
            }
            return None;
        };
        let Some(index) = self.visible_keyframes_id(file, name.text) else {
            // A line the reader refused may have declared it.
            if !self.tops_lost && !self.broken_tops.contains(name.text) {
                let message = format!("no `{}` block is named `{}`", words::KEYFRAMES, name.text);
                self.refuse(file, name.at, ids::ANIMATION_UNKNOWN, message, ids::ANIMATION_UNKNOWN.remedy());
            }
            return None;
        };
        let block = self.keyframes.get(index).and_then(|info| info.checked.as_ref())?;
        let length = block.length();
        let (block_name, timed) = (block.name.text.clone(), block.timed);
        if refused {
            return None;
        }
        let (duration, stretched) = if followed {
            match length {
                // A followed animation ignores any written duration; timed
                // blocks keep their own length and percent blocks span a
                // fixed 1000-frame timeline.
                Some(length) => (length, false),
                None => (1000.0, false),
            }
        } else {
            match (duration, length) {
                (Some((duration, _)), _) => (duration, true),
                (None, Some(length)) => (length, false),
                (None, None) => {
                    let message = format!("`{block_name}` is written in percents, and `{attr}=` gives it no duration");
                    self.refuse(file, value.span, ids::ANIMATION_DURATION, message, ids::ANIMATION_DURATION.remedy());
                    return None;
                }
            }
        };
        let default = Curve::Cubic { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1.0 };
        let heading = id.and_then(|id| self.keyframes.get(index).and_then(|info| info.checked.as_ref()).and_then(|block| block.heading(id)));
        // Every non-graphics caller of `animation` / `enter_animation` /
        // `exit_animation` is a plain box element or SVG part: undefer its own
        // heading or flat block here so no consumer (`animation_fits`,
        // `keyed_properties`, `svg_decl`, `svg_node`, or `part_joins`) can ever
        // observe empty deferred frames. Graphics elements (`shader`, `model3d`,
        // `scene3d`) validate their frames against their graphics contract instead.
        if !is_graphics {
            if let Some(own) = heading {
                if !self.undefer_heading(index, own) {
                    return None;
                }
            } else if !self.undefer_flat_block(index) {
                return None;
            }
        }
        let clock = self.clocks;
        self.clocks = self.clocks.saturating_add(1);
        let animation = Animation {
            span: value.span,
            keyframes: index,
            duration,
            stretched,
            curve: curve.unwrap_or(default),
            curve_written,
            delay: delay.map_or(0.0, |(delay, _)| delay),
            delay_written: delay.is_some(),
            infinite,
            alternate,
            direction_written,
            fill_written,
            clock,
            heading,
            state: None,
            follow,
            exit,
        };
        // Each check below judges the frames the scene writes, a frame a
        // millisecond or one of the block's `fps=` ([`Animation::frames`]),
        // and no other reading of the times written.
        let frames = self.keyframes.get(index).and_then(|info| info.checked.as_ref()).map(|block| animation.frames(block))?;
        if frames.duration < 1.0 {
            // A block a line the reader refused may have held a later frame
            // of: what its length would be is not known, and nothing is said.
            if self.keyframes.get(index).is_some_and(|info| self.incomplete(info.file, info.syntax.span)) {
                return None;
            }
            let (message, remedy) = if timed && !stretched {
                let message = format!("`{block_name}`'s last frame is at its start, so it lasts no time");
                let remedy = if followed {
                    let fix = format!("Add a later frame to `{block_name}`, such as `300ms`, or write its frames in percents (`0%` and `100%`).");
                    self.meter.charge(fix.len());
                    Remedy::written_ways(Written::FollowedZeroDuration, fix, 2)
                } else {
                    ids::ANIMATION_DURATION.remedy()
                };
                (message, remedy)
            } else {
                ("this animation lasts no time".to_string(), ids::ANIMATION_DURATION.remedy())
            };
            self.refuse(file, value.span, ids::ANIMATION_DURATION, message, remedy);
            return None;
        }
        // The work area, in the frames of one play, once the use gives the
        // block its duration: a time in a block in percents is one of the
        // play, and a time in a block in times is stretched with it. It
        // plays for a frame, a millisecond, at least.
        if let Some((start, end)) = frames.work.filter(|&(start, end)| start > frames.duration || end > frames.duration || end <= start) {
            let (start, end, last) = (frames.ms(start).round(), frames.ms(end).round(), frames.ms(frames.duration).round());
            let message = if start > end {
                format!("`{block_name}` plays from `{}ms` to `{}ms` of this animation: the part of the block that plays starts before it ends", spelled(start), spelled(end))
            } else if end <= start {
                let least = if frames.fps < 1000.0 { "a frame" } else { "a millisecond" };
                format!("`{block_name}` plays from `{}ms` to `{}ms` of this animation, less than {least}", spelled(start), spelled(end))
            } else {
                format!("`{block_name}` plays from `{}ms` to `{}ms`, past this animation's `{}ms`", spelled(start), spelled(end), spelled(last))
            };
            self.refuse(file, value.span, ids::KEYFRAMES_WORK, message, ids::KEYFRAMES_WORK.remedy());
            return None;
        }
        if attr_kind == AnimationAttr::Normal && self.in_side > 0 && !infinite && !followed {
            let message = format!("this animation plays once, and an `{}` or a `{}` shows this `{tag}` later than its component", words::IF, words::MATCH);
            self.refuse(file, value.span, ids::ANIMATION_IN_IF, message, ids::ANIMATION_IN_IF.remedy());
            return None;
        }
        Some(animation)
    }

    /// `transition=` on a tag, a use or in a style, read as CSS's
    /// shorthand: the properties a change eases, each with its duration,
    /// its curve and its delay, a comma between two, or `none`. Quoted
    /// text written out (`transition.bound`).
    pub(super) fn transition(&mut self, file: usize, value: &'a syn::Expr) -> Option<Shown> {
        let syn::ExprKind::Text(written) = &value.kind else {
            let message = format!("`{}=` is given a value worked out as the view runs: it is quoted text written out", words::TRANSITION);
            self.refuse(file, value.span, ids::TRANSITION_BOUND, message, ids::TRANSITION_BOUND.remedy());
            return None;
        };
        self.meter.charge(written.len());
        let placed = self.written_at(file, value.span).is_some_and(|source| syn::quoted_as_written(source, written));
        let parts = parts(written, value.span, placed);
        if let [only] = &parts[..]
            && only.text == words::NONE
        {
            return Some(Shown::Transition(Vec::new()));
        }
        // Only the last transition naming a property is kept: the last that
        // covers a key is the one it eases by ([`Eased::of`]), and an
        // earlier one of the same name never is. So a list holds at most
        // one transition for each name a transition takes, `all`, the
        // properties that ease and `padding` and `margin`, however long the
        // text, and every copy and scan of it costs no more than that.
        let mut eased: Vec<Eased> = Vec::new();
        let mut refused = false;
        for item in parts.split(|part| part.text == ",") { // unmetered: charged above
            match self.transition_item(file, item, value.span) {
                Some(one) => {
                    self.meter.charge(eased.len());
                    eased.retain(|kept| kept.property != one.property); // unmetered: charged above
                    eased.push(one);
                }
                None => refused = true,
            }
        }
        (!refused).then_some(Shown::Transition(eased))
    }

    /// One transition of `transition=`'s list, its words `item`, in the
    /// text at `whole`: a property (`all` when none is named, as CSS has
    /// it), a duration, a curve and a delay in any order, the first time
    /// the duration and the second the delay. With no curve it eases along
    /// `ease`, as CSS's does.
    fn transition_item(&mut self, file: usize, item: &[Part<'_>], whole: Span) -> Option<Eased> {
        if item.is_empty() {
            let message = "a comma here starts no transition: each between two commas is a property, its duration, a curve and a delay".to_string();
            self.refuse(file, whole, ids::TRANSITION_VALUE, message, ids::TRANSITION_VALUE.remedy());
            return None;
        }
        let mut property: Option<&Part<'_>> = None;
        let mut times: Vec<(f64, Span)> = Vec::new();
        let mut ease: Option<Ease> = None;
        let mut refused = false;
        for part in item { // unmetered: words of text charged by the caller
            let word = part.text;
            let lower = word.to_ascii_lowercase();
            let mut eases = |read: Ease| match ease {
                Some(_) => Some((ids::TRANSITION_VALUE, "a second curve is written".to_string())),
                None => {
                    ease = Some(read);
                    None
                }
            };
            let wrong = if let Some(time) = time(word) {
                times.push((time, part.at));
                None
            } else if lower == words::NORMAL_DIRECTION {
                None
            } else if lower == ALLOW_DISCRETE {
                Some((ids::TRANSITION_VALUE, format!("`{word}` switches a property that cannot ease: a transition eases only a property with values between two")))
            } else if lower.starts_with(words::SPRING) {
                match self.spring(file, word, part.at) {
                    Some(spring) => eases(spring),
                    None => {
                        refused = true;
                        None
                    }
                }
            } else if lower.starts_with("steps(") || lower == "step-start" || lower == "step-end" || lower.starts_with("linear(") {
                Some((ids::TRANSITION_VALUE, format!("`{word}` jumps between values: a transition eases along a curve, such as `{}` or `{}(0.3)`", words::DEFAULT_CURVE, words::SPRING)))
            } else if let Some(curve) = read_curve(word) {
                eases(Ease::Curve(curve))
            } else if curve_word(word) {
                Some((ids::TRANSITION_VALUE, format!("`{word}` is not a curve a transition eases along: write one of CSS's, such as `{}`, or `{}(0.3)`", words::DEFAULT_CURVE, words::SPRING)))
            } else if property.is_none() {
                property = Some(part);
                None
            } else {
                Some((ids::TRANSITION_VALUE, format!("`{word}` is a second property in one transition: a comma starts the next")))
            };
            if let Some((kind, message)) = wrong {
                self.meter.charge(message.len());
                self.refuse(file, part.at, kind, message, kind.remedy());
                refused = true;
            }
        }
        if let Some(part) = property {
            refused |= !self.transition_property(file, part);
        }
        if let Some((_, at)) = times.get(2) {
            self.refuse(file, *at, ids::TRANSITION_VALUE, "a third time is written: the first is the duration and the second the delay".to_string(), ids::TRANSITION_VALUE.remedy());
            refused = true;
        }
        let duration = times.first().copied();
        let delay = times.get(1).copied();
        if let Some((duration, at)) = duration.filter(|(duration, _)| *duration < 0.0) {
            let message = format!("a duration of `{}ms` is below 0: a transition lasts some time", spelled(duration));
            self.refuse(file, at, ids::TRANSITION_DURATION, message, ids::TRANSITION_DURATION.remedy());
            return None;
        }
        if let Some((_, at)) = delay.filter(|(delay, _)| *delay < 0.0) {
            self.refuse(file, at, ids::TRANSITION_DELAY, "a delay below 0 starts the transition partway through".to_string(), ids::TRANSITION_DELAY.remedy());
            refused = true;
        }
        let physics = matches!(ease, Some(Ease::Physics { .. }));
        match (physics, duration) {
            (true, Some((_, at))) => {
                let message = "this spring runs until it comes to rest, so its time comes from its stiffness, damping and mass: it takes no duration or delay".to_string();
                self.refuse(file, at, ids::TRANSITION_SPRING, message, ids::TRANSITION_SPRING.remedy());
                refused = true;
            }
            (false, None) if !refused => {
                let message = "this transition names no duration, and a transition of no duration does nothing".to_string();
                self.refuse(file, spanned(item, whole), ids::TRANSITION_DURATION, message, ids::TRANSITION_DURATION.remedy());
                refused = true;
            }
            (false, Some((duration, at))) if duration == 0.0 && delay.is_none_or(|(delay, _)| delay <= 0.0) => {
                let message = "a transition of no duration and no delay does nothing".to_string();
                self.refuse(file, at, ids::TRANSITION_DURATION, message, ids::TRANSITION_DURATION.remedy());
                refused = true;
            }
            _ => {}
        }
        if refused {
            return None;
        }
        Some(Eased {
            property: property.map_or(words::ALL_PROPERTIES, |part| part.text).to_string(),
            duration: duration.map_or(0.0, |(duration, _)| duration),
            delay: delay.map_or(0.0, |(delay, _)| delay),
            ease: ease.unwrap_or(Ease::Curve(DEFAULT_CURVE)),
        })
    }

    /// Whether `part`, the property one transition names, is one a
    /// transition eases: `all`, one of [`words::EASED`], or `padding` or
    /// `margin` for its four sides. CSS's `transform` is refused with Nux's
    /// three moves, and a property that changes from one value to the next
    /// at once, which a transition would do nothing to, as meaningless
    /// (`transition.property`).
    fn transition_property(&mut self, file: usize, part: &Part<'_>) -> bool {
        let name = part.text;
        if name == words::ALL_PROPERTIES || words::eased(name).is_some() || words::longhands(name).is_some_and(|sides| words::eased(sides[0]).is_some()) {
            return true;
        }
        let message = if name == "transform" {
            format!(
                "`transform` is not a property of the look: an element moves with `{}`, `{}` and `{}`, and a transition names each it eases",
                words::TRANSLATE,
                words::SCALE,
                words::ROTATE
            )
        } else if name == words::BOX_SHADOW {
            format!("`{name}` changes at once under `{}=`, and is eased with a `{}` block", words::TRANSITION, words::KEYFRAMES)
        } else if words::takes(name).is_some() || NOT_EASED.contains(&name) { // unmetered: a fixed list of words
            format!("`{name}` changes from one value to the next at once, so a transition of it does nothing: a transition eases a property with values between two, such as `opacity`, a size or a color")
        } else {
            format!("`{name}` is not a style property, and a transition names the property it eases")
        };
        self.meter.charge(message.len());
        self.refuse(file, part.at, ids::TRANSITION_PROPERTY, message, ids::TRANSITION_PROPERTY.remedy());
        false
    }

    /// `-primer-spring(…)` as a transition's curve, `word` at `at`: one number,
    /// its bounce, held from -1 to 1, which fills the transition's
    /// duration; or three, its stiffness, damping and mass, each above 0,
    /// which runs until it rests (D 2026-12-01 22:59). Anything else is
    /// refused (`transition.spring`).
    fn spring(&mut self, file: usize, word: &str, at: Span) -> Option<Ease> {
        match parse_spring(word) {
            Ok(SpringSpec::Bounce(bounce)) => Some(Ease::Bounce(bounce)),
            Ok(SpringSpec::Physics { stiffness, damping, mass }) => Some(Ease::Physics { stiffness, damping, mass }),
            Err(message) => {
                self.meter.charge(message.len());
                self.refuse(file, at, ids::TRANSITION_SPRING, message, ids::TRANSITION_SPRING.remedy());
                None
            }
        }
    }

    /// An element's `transition` once its style's choices and parts are
    /// placed ([`Self::placed`]): one list whatever its state. One that
    /// differs between the styles `class=` chooses, or between the element
    /// and its style's `:checked` or `:disabled` part, is refused at `at`,
    /// its `class=` (`transition.chosen`), and leaves the element: which
    /// list eases a change made while its state changes too has no one
    /// answer, and the engine keeps one list on each record.
    pub(super) fn one_transition(&mut self, file: usize, at: Span, attributes: &mut Vec<out::AttributeDecl>) {
        let Some(nth) = self.meter.each(attributes.iter()).position(|attribute| attribute.name.text == words::TRANSITION) else { return };
        let Some(attribute) = attributes.get(nth) else { return };
        let one = matches!(attribute.value, Shown::Transition(_)) && attribute.disabled.as_ref().is_none_or(|disabled| *disabled == attribute.value);
        if one {
            if let Some(attribute) = attributes.get_mut(nth) {
                attribute.disabled = None;
            }
            return;
        }
        let message = format!("this element's `{}` differs with its state, between the styles `{}=` chooses or in a style's `:checked` or `:disabled` part", words::TRANSITION, words::CLASS);
        self.meter.charge(message.len());
        self.refuse(file, at, ids::TRANSITION_CHOSEN, message, ids::TRANSITION_CHOSEN.remedy());
        attributes.remove(nth);
    }
}

/// The curve a transition eases along when it names none: CSS's `ease`.
const DEFAULT_CURVE: Curve = Curve::Cubic { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1.0 };
/// CSS's word in `transition` for switching a property that cannot ease.
const ALLOW_DISCRETE: &str = "allow-discrete";
/// Properties of CSS's a transition names that switch at once and are no
/// style property of Nux's.
const NOT_EASED: &[&str] = &["display", "visibility", "content"];

/// A number of digits with at most one `.`, with a `-` before it or none.
fn signed_number(text: &str) -> Option<f64> {
    match text.strip_prefix('-') {
        Some(digits) => plain_number(digits).map(|number| -number),
        None => plain_number(text),
    }
}

/// Whether `word` is a CSS dashed identifier (`--name`): starts with `--`,
/// has at least one character after `--`, and contains only letters,
/// digits, `-` and `_`.
fn is_dashed_name(word: &str) -> bool {
    let Some(rest) = word.strip_prefix(words::DASHES) else { return false };
    // unmetered: one word, charged by the caller
    !rest.is_empty() && rest.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// One endpoint of `animation-range=`: `normal`, a length in points, or a
/// fraction from a percent.
enum RangeEndpoint {
    Normal,
    Points(f32),
    Percent(f32),
}

/// Parses a signed decimal number, holding values past `f32`'s bounds
/// instead of refusing overflow.
fn held_signed(text: &str, scale: f64) -> Option<f32> {
    let (neg, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => match text.strip_prefix('+') {
            Some(rest) => (false, rest),
            None => (false, text),
        },
    };
    // unmetered: one word, charged by the caller
    let valid = !digits.is_empty() && digits != "." && digits.chars().all(|c| c.is_ascii_digit() || c == '.') && digits.matches('.').count() <= 1;
    if !valid {
        return None;
    }
    let raw = digits.parse::<f64>().ok()?;
    let signed = if neg { -raw } else { raw };
    let scaled = signed * scale;
    Some(scaled.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32)
}

/// Parses one word of `animation-range=`: `normal`, `<num>%`, `<num>px`, or
/// bare `<num>` (points).
fn range_endpoint(word: &str) -> Option<RangeEndpoint> {
    if word.eq_ignore_ascii_case(words::NORMAL_DIRECTION) {
        return Some(RangeEndpoint::Normal);
    }
    if let Some(number) = word.strip_suffix(primer_plan::property::words::PERCENT) {
        return held_signed(number, 0.01).map(RangeEndpoint::Percent);
    }
    if let Some(number) = word.strip_suffix("px").or_else(|| word.strip_suffix("PX")) {
        return held_signed(number, 1.0).map(RangeEndpoint::Points);
    }
    held_signed(word, 1.0).map(RangeEndpoint::Points)
}

/// From the first of `item`'s words to its last, or `whole`.
fn spanned(item: &[Part<'_>], whole: Span) -> Span {
    match (item.first(), item.last()) {
        (Some(first), Some(last)) => Span::new(first.at.start, last.at.end),
        _ => whole,
    }
}

/// The words of `animation=`'s text, `written`, each with where it is
/// written when `placed`, the source at `whole`, the text's place, being
/// the text in quotes letter for letter ([`syn::quoted_as_written`]), else
/// at `whole`: split at spaces outside brackets, and a comma outside
/// brackets a word of its own.
fn parts(written: &str, whole: Span, placed: bool) -> Vec<Part<'_>> {
    // unmetered: each walk below is over `written`, charged by its length before
    let at = |from: usize, to: usize| {
        if !placed {
            return whole;
        }
        let column = |chars: usize| whole.start.column.saturating_add(1).saturating_add(u32::try_from(chars).unwrap_or(u32::MAX));
        Span::new(syn::Pos::new(whole.start.line, column(from)), syn::Pos::new(whole.start.line, column(to)))
    };
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<(usize, usize)> = None;
    let chars: Vec<(usize, char)> = written.char_indices().collect();
    for (nth, (byte, c)) in chars.iter().enumerate() { // unmetered: `written`, charged by the caller
        let ends = (c.is_whitespace() || *c == ',') && depth == 0;
        if ends {
            if let Some((from_byte, from)) = start.take() {
                parts.push(Part { text: written.get(from_byte..*byte).unwrap_or_default(), at: at(from, nth) });
            }
            if *c == ',' {
                parts.push(Part { text: ",", at: at(nth, nth.saturating_add(1)) });
            }
            continue;
        }
        match c {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if start.is_none() {
            start = Some((*byte, nth));
        }
    }
    if let Some((from_byte, from)) = start {
        parts.push(Part { text: written.get(from_byte..).unwrap_or_default(), at: at(from, chars.len()) });
    }
    parts
}

/// A time as `animation=` writes one, in milliseconds: a number, its sign
/// when it has one, and `ms` or `s`.
pub(super) fn time(word: &str) -> Option<f64> {
    let (number, scale) = match word.strip_suffix(words::MILLISECONDS) {
        Some(number) => (number, 1.0),
        None => (word.strip_suffix(words::SECONDS)?, 1000.0),
    };
    let (sign, digits) = match number.strip_prefix('-') {
        Some(digits) => (-1.0, digits),
        None => (1.0, number),
    };
    // Held to what an `f64` holds: seconds past it in milliseconds are the
    // largest time there is, not an infinite one.
    plain_number(digits).map(|number| (sign * number * scale).clamp(-f64::MAX, f64::MAX))
}

/// A count of plays: a number with no unit.
fn count(word: &str) -> Option<f64> {
    plain_number(word)
}

/// A number of digits with at most one `.`, finite.
fn plain_number(digits: &str) -> Option<f64> {
    // unmetered: one word of `animation=`'s text or a frame's head, charged by its length
    let plain = !digits.is_empty() && digits != "." && digits.chars().all(|c| c.is_ascii_digit() || c == '.') && digits.matches('.').count() <= 1;
    plain.then(|| digits.parse::<f64>().ok()).flatten().filter(|number| number.is_finite())
}

/// Parsed `-primer-spring(…)` parameters shared between `transition=`, `keyframes`, and `presentation-timing=`.
pub(super) enum SpringSpec {
    Bounce(f32),
    Physics { stiffness: f32, damping: f32, mass: f32 },
}

/// Parses `-primer-spring(bounce)` or `-primer-spring(stiffness, damping, mass)`.
pub(super) fn parse_spring(word: &str) -> Result<SpringSpec, String> {
    let lower = word.to_ascii_lowercase();
    let numbers: Option<Vec<f64>> = lower
        .strip_prefix(words::SPRING)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|inner| inner.split(',').map(|one| signed_number(one.trim())).collect()); // unmetered: one word, charged by the caller
    let held = |number: f64| number.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
    let above = |number: f64| number.clamp(f64::from(f32::MIN_POSITIVE), f64::from(f32::MAX)) as f32;
    match numbers.as_deref() {
        Some([bounce]) => Ok(SpringSpec::Bounce(held(bounce.clamp(-1.0, 1.0)))),
        Some([stiffness, damping, mass]) if *stiffness > 0.0 && *damping > 0.0 && *mass > 0.0 => {
            Ok(SpringSpec::Physics { stiffness: above(*stiffness), damping: above(*damping), mass: above(*mass) })
        }
        Some([_, _, _]) => Err(format!("`{word}` has a stiffness, damping or mass of 0 or less: each is above 0, and a spring with no damping never comes to rest")),
        _ => Err(format!("`{word}` is not a spring: `{}` takes one number, its bounce, or three, its stiffness, damping and mass", words::SPRING)),
    }
}

/// Formats an unquoted curve call such as `cubic-bezier(0.2, 0, 0, 1)` for
/// `value.unquoted` / `easing.value` checking.
fn curve_call_text(name: &syn::Name, arguments: &[syn::Argument]) -> String {
    let numbers: Option<Vec<String>> = arguments
        .iter() // unmetered: a call's few arguments, which the reader bounds
        .map(|argument| match (&argument.name, argument.spread, &argument.value.kind) {
            (None, None, syn::ExprKind::Number(number)) => Some(spelled(*number)),
            (None, None, syn::ExprKind::Negative(inner)) => match inner.kind {
                syn::ExprKind::Number(number) => Some(format!("-{}", spelled(number))),
                _ => None,
            },
            _ => None,
        })
        .collect();
    format!("{}({})", name.text, numbers.map(|numbers| numbers.join(", ")).unwrap_or_default()) // unmetered: the call's few arguments, as above
}

/// The curve `written` names, as CSS names it, when it names one the
/// engine eases along.
pub(super) fn read_curve(written: &str) -> Option<Curve> {
    // unmetered: the caller charges the text by its length
    let lower = written.to_ascii_lowercase();
    let cubic = lower.starts_with(words::CUBIC_BEZIER);
    let named = words::CURVES.contains(&lower.as_str()) || (cubic && lower.ends_with(')')); // unmetered: a fixed list of words
    match if named { parse_easing(&lower) } else { None } {
        Some(Easing::Linear) => Some(Curve::Linear),
        Some(Easing::Hold) => Some(Curve::Hold),
        Some(Easing::Cubic { x1, y1, x2, y2 }) => Some(Curve::cubic(x1, y1, x2, y2)),
        _ => None,
    }
}

/// Precomputed analytical oscillator rest time in milliseconds for a
/// 3-argument physics spring `-primer-spring(stiffness, damping, mass)` from
/// `(x0 = -1, v0 = 0)` to rest (`|x| < 1e-3`, `|v| < 1e-3`), capped at 10s.
pub(super) fn spring_physics_rest_ms(stiffness: f32, damping: f32, mass: f32) -> u32 {
    let k = f64::from(stiffness);
    let c = f64::from(damping);
    let m = f64::from(mass);
    if !k.is_finite() || !c.is_finite() || !m.is_finite() || k <= 0.0 || c <= 0.0 || m <= 0.0 {
        return primer_plan::DEFAULT_PRESENTATION_DURATION_MS;
    }
    let omega0 = (k / m).sqrt();
    let zeta = c / (2.0 * (k * m).sqrt());
    let eval = |t: f64| -> (f64, f64) {
        let x0 = -1.0_f64;
        if (zeta - 1.0).abs() <= 1e-4 {
            let e = (-omega0 * t).exp();
            let a = x0;
            let b = omega0 * x0;
            let x = e * (a + b * t);
            let v = e * (b - omega0 * (a + b * t));
            (x, v)
        } else if zeta < 1.0 {
            let wd = omega0 * (1.0 - zeta * zeta).sqrt();
            let e = (-zeta * omega0 * t).exp();
            let a = x0;
            let b = (zeta * omega0 * x0) / wd;
            let (s, c_) = (wd * t).sin_cos();
            let x = e * (a * c_ + b * s);
            let v = e * ((b * wd - zeta * omega0 * a) * c_ - (a * wd + zeta * omega0 * b) * s);
            (x, v)
        } else {
            let gamma = omega0 * (zeta * zeta - 1.0).sqrt();
            let r1 = zeta * omega0 - gamma;
            let e1 = (-r1 * t).exp();
            let factor = (r1 * x0) / (2.0 * gamma);
            let em = (-2.0 * gamma * t).exp_m1();
            let x = e1 * (x0 - factor * em);
            let e2 = (-2.0 * gamma * t).exp();
            let v = e1 * (-r1 * (x0 - factor * em) + (r1 * x0) * e2);
            (x, v)
        }
    };
    const REST_TOL: f64 = 1e-3;
    const CRITICAL_REST: f64 = 9.233_413_476_451_586;
    const MAX_S: f64 = 10.0;
    let rest_s = if !(omega0 > 0.0 && zeta > 0.0) || !omega0.is_finite() || !zeta.is_finite() {
        MAX_S
    } else {
        let below = 1.0 - zeta * zeta;
        if zeta < 1.0 && below > 0.0 {
            let reach = 1.0 / below.sqrt();
            CRITICAL_REST.min((reach / REST_TOL).ln()) / (zeta * omega0)
        } else if zeta > 1.0 && -below > 0.0 {
            let s = (-below).sqrt();
            let a = omega0 / (zeta + s);
            let gap = 2.0 * omega0 * s;
            let reach = (a + gap) / gap;
            let mut t = CRITICAL_REST.min((reach / REST_TOL).ln()) / a;
            for _ in 0..64 { // unmetered: fixed Newton iterations matching nux-engine::oscillator_rest
                let slope = a * (a + gap) / gap * (-a * t).exp() * (-gap * t).exp_m1();
                if !(slope < 0.0) {
                    break;
                }
                let (x, _) = eval(t);
                // `eval(t)` evolves from `x0 = -1.0` toward `0.0`, so positive
                // remaining displacement is `-x` (matching `nux-engine::oscillator_rest`).
                let step = (-x - REST_TOL) / slope;
                t -= step;
                if step.abs() <= t * 1e-15 {
                    break;
                }
            }
            t
        } else {
            CRITICAL_REST / omega0
        }
    };
    let ms = (rest_s.min(MAX_S) * 1000.0).ceil();
    (ms as u32).clamp(1, 10_000)
}

/// Whether `word` is written as a curve is, one the engine eases along or
/// one CSS has that it does not: a word of a curve, whole, or a call. Any
/// other word, `springboard` among them, is a block's name.
fn curve_word(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    // unmetered: one word of `animation=`'s text, charged by its length, against fixed lists
    words::CURVES.contains(&lower.as_str())
        || lower == "step-start"
        || NUX_CURVES.contains(&lower.as_str())
        || lower.starts_with(words::SPRING)
        || lower.contains('(')
}

/// The curve words that are Nux's own, not CSS's: a block the author
/// names with one is still played by that name.
const NUX_CURVES: [&str; 5] = ["elastic-out", "elastic-in", "elastic-in-out", "spring", "bouncy"];

/// A number as Nux writes it: no `.0` on a whole number.
fn spelled(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 { format!("{}", number as i64) } else { format!("{number}") }
}

/// A frame's time as its head writes it: a time in `ms` or a percent.
pub(super) fn spelled_at(at: f64, timed: bool) -> String {
    if timed { format!("{}ms", spelled(at)) } else { format!("{}%", spelled(at)) }
}

/// Whether a cue at `at`, a time in a block in times of length `length`
/// and else a percent, falls inside the work area from `start` to `end`
/// (`keyframes.cue_past_end`). Each mark is placed in the cue's own unit
/// where it can be: a percent is turned into a time by multiplying before
/// dividing, so a cue on a percent's edge, `290ms` at `29%` of `1000ms`,
/// is on it exactly and not a rounding away. A time in a block in
/// percents is judged where the block is played.
fn cue_within(at: f64, length: Option<f64>, start: Option<Mark>, end: Option<Mark>) -> bool {
    let place = |mark: Mark| match (mark, length) {
        (Mark::Time(time), Some(_)) => Some(time),
        (Mark::Time(_), None) => None,
        (Mark::Percent(percent), Some(length)) => Some(percent * length / 100.0),
        (Mark::Percent(percent), None) => Some(percent),
    };
    let before = start.and_then(place).is_some_and(|start| at < start);
    let after = end.and_then(place).is_some_and(|end| at > end);
    !(before || after)
}

/// Whether a work area's start comes before its end, when both are
/// written alike or the block's length is its own; marks that cannot be
/// compared are in order (`keyframes.work`).
fn work_in_order(first: Mark, last: Mark, length: Option<f64>) -> bool {
    let place = |mark: Mark| match (mark, length) {
        (Mark::Time(time), Some(length)) if length > 0.0 => Some(time / length * 100.0),
        (Mark::Time(_), _) => None,
        (Mark::Percent(percent), _) => Some(percent),
    };
    let compared = match (first, last) {
        (Mark::Time(first), Mark::Time(last)) => Some((first, last)),
        (first, last) => place(first).zip(place(last)), // unmetered: two options, no loop
    };
    compared.is_none_or(|(first, last)| first < last)
}

/// Extract a compile-time positive duration literal in milliseconds (`1..=10_000`)
/// for a `keyframes` `haptic` pulse `duration=` attribute.
fn haptic_pulse_duration_ms(value: &syn::Expr) -> Option<u32> {
    let ms = match &value.kind {
        syn::ExprKind::Duration { count, unit: syn::Unit::Milliseconds } => f64::from(*count),
        syn::ExprKind::Duration { count, unit: syn::Unit::Seconds } => f64::from(*count) * 1000.0,
        syn::ExprKind::Time { value, unit: syn::Unit::Milliseconds } => *value,
        syn::ExprKind::Time { value, unit: syn::Unit::Seconds } => *value * 1000.0,
        _ => return None,
    };
    if !ms.is_finite() || !(1.0..=10_000.0).contains(&ms) {
        return None;
    }
    Some(ms.round() as u32)
}

/// Extract a compile-time numeric literal (including unary minus) for a `keyframes`
/// `haptic` pulse `intensity=` attribute.
fn haptic_pulse_number_literal(value: &syn::Expr) -> Option<f64> {
    match &value.kind {
        syn::ExprKind::Number(n) => Some(*n),
        syn::ExprKind::Negative(inner) => match inner.kind {
            syn::ExprKind::Number(n) => Some(-n),
            _ => None,
        },
        _ => None,
    }
}

enum GraphicsKeyMatch {
    Matched(Option<Box<out::GraphicsKey>>),
    NotGraphics,
}

fn graphics_contract_tag(contract: &super::GraphicsContract) -> &'static str {
    match contract {
        super::GraphicsContract::Model3d => crate::library::MODEL3D,
        super::GraphicsContract::Shader { .. } => crate::library::SHADER,
        super::GraphicsContract::Scene3d { .. } => crate::library::SCENE3D,
    }
}
