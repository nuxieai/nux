//! Single public walk of a parsed `.pr` file's syntax tree for element
//! identity, carrying through edits, and tree matching
//! (`plans/nux-element-identity-plan.md`, sections 2 and 5.1).
//!
//! Every item the editor names — component declarations, view elements,
//! component uses, `for` rows, `preview` uses, `style` declarations and their
//! members, `theme` colors, and `keyframes` blocks and their frames — is
//! returned once in pre-order with:
//! - its [`WalkKind`], name/tag, and optional literal authored `id=`,
//! - its full [`Span`] and its tag word's [`Span`] (the carry-rule anchor),
//! - its enclosing item's index in the returned slice (`parent`),
//! - deterministic, position- and indentation-independent 64-bit FNV-1a hashes
//!   of its own head (`head_hash`) and of its entire subtree (`subtree_hash`).
//!
//! Walking the parsed syntax tree directly means broken or half-typed files
//! that fail typechecking still produce a walk for every readable item.

use std::collections::{HashMap, HashSet};

use crate::library;
use crate::syntax::{
    Argument, Attribute, Case, Component, Declaration, Element, Expr, ExprKind, File, Frame, FrameAt, Haptic, HapticBody, Heading, HeadingAttribute, HeadingValue, Keyframes, Member, Name, Node, NodeCase, Operator,
    Pattern, Pos, Span, Style, StylePart, TemplatePart, Theme, ThemeToken, Unit,
};
use crate::words;

/// What kind of named syntax item a [`WalkItem`] represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WalkKind {
    /// A top-level `component Name` declaration.
    Component,
    /// A built-in Nux view tag (`column`, `row`, `box`, `text`, `button`, …).
    Element,
    /// A component use inside a view (outside a `for` body).
    Use,
    /// A `for` row: either a single component use directly inside a `for` body,
    /// or the synthetic row node (`name == "for"`) for an inline `for` body.
    Row,
    /// A component use inside a top-level `preview` block.
    PreviewUse,
    /// A top-level `style Name` declaration.
    Style,
    /// One attribute member inside a `style` declaration or one of its parts
    /// (`:disabled`, `:checked`, `:active`, `::placeholder`).
    StyleMember,
    /// One named color token inside a top-level `theme` declaration.
    ThemeColor,
    /// A top-level `keyframes name` declaration.
    Keyframes,
    /// One frame inside a `keyframes` declaration (top-level or under a heading).
    Frame,
    /// A top-level `haptic <name>` declaration (preset alias or multi-pulse pattern).
    Haptic,
    /// A named `slot <name>` block passed beneath a component `Use`, `Row`, or `PreviewUse`.
    Slot,
    /// An `override "<path>"` block passed beneath a component `Use`, `Row`, or `PreviewUse`.
    Override,
}

/// One named item visited by [`walk_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkItem<'a> {
    pub kind: WalkKind,
    /// The component name (`Component`), tag name (`Element`), used component
    /// name (`Use`, `Row`, `PreviewUse`), style name (`Style`), style attribute
    /// name (`StyleMember`), theme color name (`ThemeColor`), keyframes name
    /// (`Keyframes`), or heading element id / `"frame"` (`Frame`).
    pub name: &'a str,
    /// Authored literal `id="..."` attribute value when written, else `None`.
    pub id: Option<&'a str>,
    /// The item's full extent (its head line and every line beneath it).
    pub span: Span,
    /// The item's tag word extent — the `component`, `style`, or `keyframes`
    /// keyword for those declarations, the attribute or token name for
    /// `StyleMember` / `ThemeColor`, the frame head (`from`, `50%`, `300ms`)
    /// for `Frame`, and the tag or component name for elements, uses, rows,
    /// and preview uses.
    pub tag: Span,
    /// Index of the enclosing [`WalkItem`] in the vector returned by
    /// [`walk_file`], or `None` for top-level items (`Component`, `PreviewUse`,
    /// `Style`, `ThemeColor`, `Keyframes`).
    pub parent: Option<usize>,
    /// Deterministic 64-bit hash of the item's own head (kind, name/tag,
    /// arguments, content, attributes, parts), independent of source spans,
    /// indentation, and comments.
    pub head_hash: u64,
    /// Deterministic 64-bit hash of the item's entire subtree (head plus all
    /// descendant nodes, including control-flow wrappers, `svg` parts, and
    /// `text` runs), independent of source spans, indentation, and comments.
    pub subtree_hash: u64,
}

/// Syntax context for [`walk_file`] / [`walk_file_in`]: tags in scope in this
/// file (local `tag` declarations, imported shipped library tags, and imported
/// `tag` declarations from other files) and components in scope that declare a
/// prop named `id`.
struct WalkCtx<'a> {
    tags: HashSet<&'a str>,
    id_prop_components: HashSet<&'a str>,
}

impl<'a> WalkCtx<'a> {
    fn of(file: &'a File, files: &[(&'a str, &'a File)]) -> Self {
        let mut local_decls = HashSet::new();
        let mut tags = HashSet::new();
        let mut id_prop_components = HashSet::new();
        for declaration in &file.declarations {
            match declaration {
                Declaration::Tag(tag) => {
                    let name = tag.name.text.as_str();
                    local_decls.insert(name);
                    tags.insert(name);
                }
                Declaration::Component(component) => {
                    let name = component.name.text.as_str();
                    local_decls.insert(name);
                    if component_has_id_prop(component) {
                        id_prop_components.insert(name);
                    }
                }
                _ => {}
            }
        }

        let mut by_path: HashMap<&'a str, &'a File> = HashMap::new();
        for &(path, other) in files {
            let normalized = path.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(path);
            by_path.insert(normalized, other);
        }

        let mut needed_from: HashMap<&'a str, Vec<(&'a str, &'a str)>> = HashMap::new();
        for used in &file.uses {
            let from = used.from.text.as_str();
            for item in &used.names {
                let target_name = item.name.text.as_str();
                let local_name = item.local().text.as_str();
                if local_decls.contains(local_name) {
                    continue;
                }
                if is_shipped_library_tag(from, target_name) {
                    tags.insert(local_name);
                } else if by_path.contains_key(from) {
                    needed_from.entry(from).or_default().push((target_name, local_name));
                }
            }
        }

        for (from, pairs) in needed_from {
            if let Some(target_file) = by_path.get(from) {
                for declaration in &target_file.declarations {
                    match declaration {
                        Declaration::Tag(tag) => {
                            for &(target_name, local_name) in &pairs {
                                if target_name == tag.name.text.as_str() {
                                    tags.insert(local_name);
                                }
                            }
                        }
                        Declaration::Component(component) if component_has_id_prop(component) => {
                            for &(target_name, local_name) in &pairs {
                                if target_name == component.name.text.as_str() {
                                    id_prop_components.insert(local_name);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        Self { tags, id_prop_components }
    }

    fn is_tag(&self, tag: &str) -> bool {
        is_builtin_nux_tag(tag) || self.tags.contains(tag)
    }

    fn literal_id<'b>(&self, element: &'b Element, kind: WalkKind) -> Option<&'b str> {
        let is_use = matches!(kind, WalkKind::Use | WalkKind::Row | WalkKind::PreviewUse);
        if is_use && self.id_prop_components.contains(element.tag.text.as_str()) {
            return None;
        }
        if is_use
            && let Some(arguments) = &element.arguments
            && let Some(found) = arguments
                .iter()
                .find(|arg| arg.name.as_ref().is_some_and(|name| name.text == words::ID))
                .and_then(|arg| match &arg.value.kind {
                    ExprKind::Text(text) => Some(text.as_str()),
                    _ => None,
                })
        {
            return Some(found);
        }
        literal_attr_id(&element.attributes)
    }
}

fn component_has_id_prop(component: &Component) -> bool {
    component.members.iter().any(|member| {
        matches!(
            member,
            Member::Props { fields, .. } if fields.iter().any(|field| field.name.text == words::ID)
        )
    })
}

/// Walk `file` in pre-order and return every item the editor names: component
/// declarations, view elements, component uses, `for` rows, and preview uses.
///
/// This single-file helper resolves only declarations and shipped library
/// imports visible in `file`. When walking a file inside a multi-file folder,
/// prefer [`walk_file_in`] so imported components declaring an `id` prop and
/// imported `tag` declarations are resolved across files.
pub fn walk_file(file: &File) -> Vec<WalkItem<'_>> {
    walk_file_in(file, &[])
}

/// Walk `file` in pre-order using `files` (`(path, parsed_file)`) to resolve
/// imported component declarations (such as components declaring an `id` prop)
/// and imported `tag` declarations across the folder.
///
/// Paths in `files` match `use ... from "..."` module paths after stripping an
/// optional `.pr` suffix.
pub fn walk_file_in<'a>(file: &'a File, files: &[(&str, &File)]) -> Vec<WalkItem<'a>> {
    let ctx = WalkCtx::of(file, files);
    let mut items = Vec::new();
    for declaration in &file.declarations {
        match declaration {
            Declaration::Component(component) => walk_component(component, &ctx, &mut items),
            Declaration::Style(style) => walk_style(style, &mut items),
            Declaration::Theme(theme) => walk_theme(theme, &mut items),
            Declaration::Keyframes(keyframes) => walk_keyframes(keyframes, &mut items),
            Declaration::Haptic(haptic) => walk_haptic(haptic, &mut items),
            _ => {}
        }
    }
    for preview in &file.previews {
        for node in &preview.nodes {
            if let Node::Element(element) = node
                && !ctx.is_tag(&element.tag.text)
            {
                let idx = push_element(element, WalkKind::PreviewUse, None, &ctx, &mut items);
                if !element.children.is_empty() {
                    walk_nodes(&element.children, Some(idx), &ctx, &mut items);
                }
            }
        }
    }
    items
}

fn is_builtin_nux_tag(tag: &str) -> bool {
    tag == words::CHILDREN
        || words::all().iter().any(|word| word.place == words::Place::Tag && word.text == tag)
}

fn is_shipped_library_tag(from: &str, name: &str) -> bool {
    matches!(
        (from, name),
        (
            library::GRAPHICS,
            library::CANVAS | library::SHADER | library::SHADER_EFFECT | library::SHADER_PAINT | library::MODEL3D | library::SCENE3D,
        )
            | (
                library::RECORDING,
                library::RECORDING_DEVICE
                    | library::RECORDING_CAMERA
                    | library::RECORDING_AUDIO
                    | library::RECORDING_EXPORT
            )
            | (library::TEXT, library::TEXT_MOTION | library::TEXT_RANGE)
    )
}

fn literal_attr_id(attributes: &[Attribute]) -> Option<&str> {
    attributes.iter().find(|attr| attr.name.text == words::ID).and_then(|attr| match &attr.value.kind {
        ExprKind::Text(text) => Some(text.as_str()),
        _ => None,
    })
}

fn keyword_span(start: Pos, word: &str) -> Span {
    let len = u32::try_from(word.chars().count()).unwrap_or(u32::MAX);
    Span::new(start, Pos::new(start.line, start.column.saturating_add(len)))
}

fn walk_component<'a>(component: &'a Component, ctx: &WalkCtx<'_>, items: &mut Vec<WalkItem<'a>>) {
    let head_hash = hash_component_head(component);
    let subtree_hash = hash_component_subtree(head_hash, component, ctx);
    let idx = items.len();
    items.push(WalkItem {
        kind: WalkKind::Component,
        name: component.name.text.as_str(),
        id: None,
        span: component.span,
        tag: keyword_span(component.span.start, words::COMPONENT),
        parent: None,
        head_hash,
        subtree_hash,
    });
    for member in &component.members {
        if let Member::View { nodes, .. } = member {
            walk_nodes(nodes, Some(idx), ctx, items);
        }
    }
}

fn walk_style<'a>(style: &'a Style, items: &mut Vec<WalkItem<'a>>) {
    let head_hash = hash_style_head(style);
    let subtree_hash = hash_style_subtree(head_hash, style);
    let idx = items.len();
    items.push(WalkItem {
        kind: WalkKind::Style,
        name: style.name.text.as_str(),
        id: None,
        span: style.span,
        tag: keyword_span(style.span.start, words::STYLE),
        parent: None,
        head_hash,
        subtree_hash,
    });
    for attr in &style.attributes {
        let member_head = hash_style_member_head(None, attr);
        let member_sub = hash_leaf_subtree(0x22, member_head);
        items.push(WalkItem {
            kind: WalkKind::StyleMember,
            name: attr.name.text.as_str(),
            id: None,
            span: attr.span,
            tag: attr.name.span,
            parent: Some(idx),
            head_hash: member_head,
            subtree_hash: member_sub,
        });
    }
    for part in &style.parts {
        for attr in &part.attributes {
            let member_head = hash_style_member_head(Some(part), attr);
            let member_sub = hash_leaf_subtree(0x22, member_head);
            items.push(WalkItem {
                kind: WalkKind::StyleMember,
                name: attr.name.text.as_str(),
                id: None,
                span: attr.span,
                tag: attr.name.span,
                parent: Some(idx),
                head_hash: member_head,
                subtree_hash: member_sub,
            });
        }
    }
}

fn walk_theme<'a>(theme: &'a Theme, items: &mut Vec<WalkItem<'a>>) {
    for token in &theme.tokens {
        let head_hash = hash_theme_color_head(token);
        let subtree_hash = hash_leaf_subtree(0x23, head_hash);
        items.push(WalkItem {
            kind: WalkKind::ThemeColor,
            name: token.name.text.as_str(),
            id: None,
            span: token.span,
            tag: token.name.span,
            parent: None,
            head_hash,
            subtree_hash,
        });
    }
}

fn walk_keyframes<'a>(keyframes: &'a Keyframes, items: &mut Vec<WalkItem<'a>>) {
    let head_hash = hash_keyframes_head(keyframes);
    let subtree_hash = hash_keyframes_subtree(head_hash, keyframes);
    let idx = items.len();
    items.push(WalkItem {
        kind: WalkKind::Keyframes,
        name: keyframes.name.text.as_str(),
        id: None,
        span: keyframes.span,
        tag: keyframes.word,
        parent: None,
        head_hash,
        subtree_hash,
    });
    for frame in &keyframes.frames {
        push_frame(None, frame, idx, items);
    }
    for heading in &keyframes.headings {
        for frame in &heading.frames {
            push_frame(Some(heading), frame, idx, items);
        }
    }
    for track in &keyframes.haptics {
        for pulse in &track.pulses {
            push_haptic_pulse(pulse, idx, items);
        }
    }
}

fn walk_haptic<'a>(haptic: &'a Haptic, items: &mut Vec<WalkItem<'a>>) {
    let head_hash = hash_haptic_head(haptic);
    let subtree_hash = hash_haptic_subtree(head_hash, haptic);
    let idx = items.len();
    items.push(WalkItem {
        kind: WalkKind::Haptic,
        name: haptic.name.text.as_str(),
        id: None,
        span: haptic.span,
        tag: haptic.word,
        parent: None,
        head_hash,
        subtree_hash,
    });
    if let HapticBody::Pattern { pulses } = &haptic.body {
        for pulse in pulses {
            push_haptic_pulse(pulse, idx, items);
        }
    }
}

fn push_haptic_pulse<'a>(pulse: &'a Frame, parent: usize, items: &mut Vec<WalkItem<'a>>) {
    let head_hash = hash_haptic_pulse_head(pulse);
    let subtree_hash = hash_leaf_subtree(0x25, head_hash);
    items.push(WalkItem {
        kind: WalkKind::Frame,
        name: "#haptic",
        id: None,
        span: pulse.span,
        tag: pulse.head,
        parent: Some(parent),
        head_hash,
        subtree_hash,
    });
}

fn push_frame<'a>(heading: Option<&'a Heading>, frame: &'a Frame, parent: usize, items: &mut Vec<WalkItem<'a>>) {
    let head_hash = hash_frame_head(heading, frame);
    let subtree_hash = hash_leaf_subtree(0x24, head_hash);
    items.push(WalkItem {
        kind: WalkKind::Frame,
        name: heading.map_or("frame", |h| h.name.text.as_str()),
        id: None,
        span: frame.span,
        tag: frame.head,
        parent: Some(parent),
        head_hash,
        subtree_hash,
    });
}

fn walk_nodes<'a>(nodes: &'a [Node], parent: Option<usize>, ctx: &WalkCtx<'_>, items: &mut Vec<WalkItem<'a>>) {
    let parent_is_use = parent
        .and_then(|p| items.get(p))
        .is_some_and(|item| matches!(item.kind, WalkKind::Use | WalkKind::Row | WalkKind::PreviewUse));
    for node in nodes {
        match node {
            Node::Element(element) => {
                let tag = element.tag.text.as_str();
                if parent_is_use && tag == words::SLOT {
                    let slot_name = match element.content.as_ref().map(|expr| &expr.kind) {
                        Some(ExprKind::Name(name)) => name.as_str(),
                        _ => words::SLOT,
                    };
                    let head_hash = hash_element_head(WalkKind::Slot, element);
                    let subtree_hash = hash_element_subtree(head_hash, element, ctx);
                    let idx = items.len();
                    items.push(WalkItem {
                        kind: WalkKind::Slot,
                        name: slot_name,
                        id: None,
                        span: element.span,
                        tag: element.tag.span,
                        parent,
                        head_hash,
                        subtree_hash,
                    });
                    if !element.children.is_empty() {
                        walk_nodes(&element.children, Some(idx), ctx, items);
                    }
                } else if parent_is_use && tag == words::OVERRIDE {
                    let target_name = match element.content.as_ref().map(|expr| &expr.kind) {
                        Some(ExprKind::Text(path)) => path.as_str(),
                        _ => words::OVERRIDE,
                    };
                    let head_hash = hash_element_head(WalkKind::Override, element);
                    let subtree_hash = hash_element_subtree(head_hash, element, ctx);
                    items.push(WalkItem {
                        kind: WalkKind::Override,
                        name: target_name,
                        id: None,
                        span: element.span,
                        tag: element.tag.span,
                        parent,
                        head_hash,
                        subtree_hash,
                    });
                } else if ctx.is_tag(tag) {
                    let idx = push_element(element, WalkKind::Element, parent, ctx, items);
                    // An `svg`'s parts and a `text` paragraph's runs are not
                    // view elements of their own, though they still contribute
                    // to this item's `subtree_hash`.
                    if tag != words::SVG && tag != words::TEXT {
                        walk_nodes(&element.children, Some(idx), ctx, items);
                    }
                } else {
                    let idx = push_element(element, WalkKind::Use, parent, ctx, items);
                    if !element.children.is_empty() {
                        walk_nodes(&element.children, Some(idx), ctx, items);
                    }
                }
            }
            Node::If { then, otherwise, .. } | Node::IfCase { then, otherwise, .. } => {
                walk_nodes(then, parent, ctx, items);
                if let Some(otherwise) = otherwise {
                    walk_nodes(&otherwise.nodes, parent, ctx, items);
                }
            }
            Node::For { span, item, index, list, attributes, body, .. } => {
                // Match `check/view.rs::for_node`: a single direct component use
                // is a non-inline row (`WalkKind::Row` naming that component);
                // any other body (Stage 7b inline `for` body, such as `text x`
                // or multiple sibling uses/elements) lowers into one synthetic
                // row component, so emit one `WalkKind::Row` for the `for` and
                // walk its body beneath it.
                if let [Node::Element(element)] = body.as_slice()
                    && !ctx.is_tag(&element.tag.text)
                {
                    let idx = push_element(element, WalkKind::Row, parent, ctx, items);
                    if !element.children.is_empty() {
                        walk_nodes(&element.children, Some(idx), ctx, items);
                    }
                } else {
                    let head_hash = hash_for_row_head(item, index.as_ref(), list, attributes);
                    let subtree_hash = hash_for_row_subtree(head_hash, body, ctx);
                    let idx = items.len();
                    items.push(WalkItem {
                        kind: WalkKind::Row,
                        name: words::FOR,
                        id: None,
                        span: *span,
                        tag: keyword_span(span.start, words::FOR),
                        parent,
                        head_hash,
                        subtree_hash,
                    });
                    walk_nodes(body, Some(idx), ctx, items);
                }
            }
            Node::Match { cases, .. } => {
                for case in cases {
                    walk_nodes(&case.nodes, parent, ctx, items);
                }
            }
        }
    }
}

fn push_element<'a>(element: &'a Element, kind: WalkKind, parent: Option<usize>, ctx: &WalkCtx<'_>, items: &mut Vec<WalkItem<'a>>) -> usize {
    let head_hash = hash_element_head(kind, element);
    let subtree_hash = hash_element_subtree(head_hash, element, ctx);
    let idx = items.len();
    items.push(WalkItem {
        kind,
        name: element.tag.text.as_str(),
        id: ctx.literal_id(element, kind),
        span: element.span,
        tag: element.tag.span,
        parent,
        head_hash,
        subtree_hash,
    });
    idx
}

// ---------------------------------------------------------------------------
// Deterministic, position-independent FNV-1a 64-bit AST hashing
// ---------------------------------------------------------------------------

struct Fnv64(u64);

impl Fnv64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    const fn new() -> Self {
        Self(Self::OFFSET)
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn tag(&mut self, tag: u8) {
        self.write_bytes(&[tag]);
    }

    fn u64(&mut self, value: u64) {
        self.write_bytes(&value.to_le_bytes());
    }

    fn usize(&mut self, value: usize) {
        self.u64(u64::try_from(value).unwrap_or(u64::MAX));
    }

    fn bool(&mut self, value: bool) {
        self.tag(u8::from(value));
    }

    fn f64(&mut self, value: f64) {
        let bits = if value.is_nan() {
            0x7ff8_0000_0000_0000_u64
        } else if value == 0.0 {
            0.0_f64.to_bits()
        } else {
            value.to_bits()
        };
        self.u64(bits);
    }

    fn str(&mut self, text: &str) {
        self.usize(text.len());
        self.write_bytes(text.as_bytes());
    }

    fn finish(self) -> u64 {
        self.0
    }
}

fn kind_tag(kind: WalkKind) -> u8 {
    match kind {
        WalkKind::Component => 1,
        WalkKind::Element => 2,
        WalkKind::Use => 3,
        WalkKind::Row => 4,
        WalkKind::PreviewUse => 5,
        WalkKind::Style => 6,
        WalkKind::StyleMember => 7,
        WalkKind::ThemeColor => 8,
        WalkKind::Keyframes => 9,
        WalkKind::Frame => 10,
        WalkKind::Haptic => 11,
        WalkKind::Slot => 12,
        WalkKind::Override => 13,
    }
}

fn hash_leaf_subtree(domain: u8, head_hash: u64) -> u64 {
    let mut h = Fnv64::new();
    h.tag(domain);
    h.u64(head_hash);
    h.finish()
}

fn hash_style_head(style: &Style) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::Style));
    h.str(&style.name.text);
    match &style.from {
        Some(from) => {
            h.bool(true);
            h.str(&from.text);
        }
        None => h.bool(false),
    }
    h.finish()
}

fn hash_style_subtree(head_hash: u64, style: &Style) -> u64 {
    let mut h = Fnv64::new();
    h.tag(0x12);
    h.u64(head_hash);
    hash_attributes(&mut h, &style.attributes);
    h.usize(style.parts.len());
    for part in &style.parts {
        hash_style_part(&mut h, part);
    }
    h.finish()
}

fn hash_style_member_head(part: Option<&StylePart>, attr: &Attribute) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::StyleMember));
    match part {
        Some(part) => {
            h.bool(true);
            h.bool(part.doubled);
            h.str(&part.name.text);
        }
        None => h.bool(false),
    }
    h.str(&attr.name.text);
    hash_expr(&mut h, &attr.value);
    h.finish()
}

fn hash_theme_color_head(token: &ThemeToken) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::ThemeColor));
    h.str(&token.name.text);
    h.str(&token.light.text);
    match &token.dark {
        Some(dark) => {
            h.bool(true);
            h.str(&dark.text);
        }
        None => h.bool(false),
    }
    h.finish()
}

fn hash_keyframes_head(keyframes: &Keyframes) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::Keyframes));
    h.str(&keyframes.name.text);
    hash_attributes(&mut h, &keyframes.attributes);
    h.finish()
}

fn hash_keyframes_subtree(head_hash: u64, keyframes: &Keyframes) -> u64 {
    let mut h = Fnv64::new();
    h.tag(0x13);
    h.u64(head_hash);
    h.usize(keyframes.frames.len());
    for frame in &keyframes.frames {
        hash_frame_body(&mut h, frame);
    }
    h.usize(keyframes.headings.len());
    for heading in &keyframes.headings {
        h.str(&heading.name.text);
        hash_heading_attributes(&mut h, &heading.attributes);
        h.usize(heading.frames.len());
        for frame in &heading.frames {
            hash_frame_body(&mut h, frame);
        }
    }
    h.usize(keyframes.haptics.len());
    for track in &keyframes.haptics {
        h.tag(0x25);
        match &track.reference {
            Some(reference) => {
                h.bool(true);
                h.str(&reference.text);
            }
            None => h.bool(false),
        }
        hash_attributes(&mut h, &track.attributes);
        h.usize(track.pulses.len());
        for pulse in &track.pulses {
            hash_frame_body(&mut h, pulse);
        }
    }
    h.finish()
}

fn hash_haptic_head(haptic: &Haptic) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::Haptic));
    h.str(&haptic.name.text);
    match &haptic.body {
        HapticBody::Preset { preset, intensity } => {
            h.tag(1);
            h.str(&preset.text);
            match intensity {
                Some(expr) => {
                    h.bool(true);
                    hash_expr(&mut h, expr);
                }
                None => h.bool(false),
            }
        }
        HapticBody::Pattern { .. } => {
            h.tag(2);
        }
    }
    h.finish()
}

fn hash_haptic_subtree(head_hash: u64, haptic: &Haptic) -> u64 {
    let mut h = Fnv64::new();
    h.tag(0x16);
    h.u64(head_hash);
    if let HapticBody::Pattern { pulses } = &haptic.body {
        h.usize(pulses.len());
        for pulse in pulses {
            hash_frame_body(&mut h, pulse);
        }
    }
    h.finish()
}

fn hash_heading_attributes(h: &mut Fnv64, attributes: &[HeadingAttribute]) {
    h.usize(attributes.len());
    for attr in attributes {
        h.str(&attr.name.text);
        match &attr.value {
            HeadingValue::Time { ms, unit } => {
                h.tag(1);
                h.f64(*ms);
                hash_unit(h, *unit);
            }
            HeadingValue::Percent(pct) => {
                h.tag(2);
                h.f64(*pct);
            }
            HeadingValue::Other(expr) => {
                h.tag(3);
                hash_expr(h, expr);
            }
        }
    }
}

fn hash_frame_body(h: &mut Fnv64, frame: &Frame) {
    match frame.at {
        FrameAt::Percent(pct) => {
            h.tag(1);
            h.f64(pct);
        }
        FrameAt::Time(ms) => {
            h.tag(2);
            h.f64(ms);
        }
    }
    hash_attributes(h, &frame.attributes);
}

fn hash_frame_head(heading: Option<&Heading>, frame: &Frame) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::Frame));
    match heading {
        Some(heading) => {
            h.bool(true);
            h.str(&heading.name.text);
        }
        None => h.bool(false),
    }
    hash_frame_body(&mut h, frame);
    h.finish()
}

fn hash_haptic_pulse_head(pulse: &Frame) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::Frame));
    // Tag 2 distinguishes bare `haptic` track pulses from both plain frames (0)
    // and visual headings (1), including a visual heading named `"haptic"`.
    h.tag(2);
    hash_frame_body(&mut h, pulse);
    h.finish()
}

fn hash_component_head(component: &Component) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::Component));
    h.str(&component.name.text);
    h.bool(component.transferable.is_some());
    h.finish()
}

fn hash_component_subtree(head_hash: u64, component: &Component, ctx: &WalkCtx<'_>) -> u64 {
    let mut h = Fnv64::new();
    h.tag(0x10);
    h.u64(head_hash);
    for member in &component.members {
        if let Member::View { nodes, .. } = member {
            h.tag(0x11);
            hash_node_slice(&mut h, nodes, ctx);
        }
    }
    h.finish()
}

fn hash_for_row_head(item: &Name, index: Option<&Name>, list: &Expr, attributes: &[Attribute]) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(WalkKind::Row));
    h.str(words::FOR);
    h.str(&item.text);
    match index {
        Some(index) => {
            h.bool(true);
            h.str(&index.text);
        }
        None => h.bool(false),
    }
    hash_expr(&mut h, list);
    hash_attributes(&mut h, attributes);
    h.finish()
}

fn hash_for_row_subtree(head_hash: u64, body: &[Node], ctx: &WalkCtx<'_>) -> u64 {
    let mut h = Fnv64::new();
    h.tag(0x21);
    h.u64(head_hash);
    hash_node_slice(&mut h, body, ctx);
    h.finish()
}

fn hash_element_head(kind: WalkKind, element: &Element) -> u64 {
    let mut h = Fnv64::new();
    h.tag(kind_tag(kind));
    h.str(&element.tag.text);
    match &element.arguments {
        Some(args) => {
            h.bool(true);
            hash_arguments(&mut h, args);
        }
        None => h.bool(false),
    }
    match &element.content {
        Some(expr) => {
            h.bool(true);
            hash_expr(&mut h, expr);
        }
        None => h.bool(false),
    }
    hash_attributes(&mut h, &element.attributes);
    h.usize(element.parts.len());
    for part in &element.parts {
        hash_style_part(&mut h, part);
    }
    h.finish()
}

fn hash_element_subtree(head_hash: u64, element: &Element, ctx: &WalkCtx<'_>) -> u64 {
    let mut h = Fnv64::new();
    h.tag(0x20);
    h.u64(head_hash);
    hash_node_slice(&mut h, &element.children, ctx);
    h.finish()
}

fn hash_node_slice(h: &mut Fnv64, nodes: &[Node], ctx: &WalkCtx<'_>) {
    h.usize(nodes.len());
    for node in nodes {
        hash_node(h, node, ctx);
    }
}

fn hash_node(h: &mut Fnv64, node: &Node, ctx: &WalkCtx<'_>) {
    match node {
        Node::Element(element) => {
            h.tag(0x30);
            let kind = if ctx.is_tag(&element.tag.text) { WalkKind::Element } else { WalkKind::Use };
            let head = hash_element_head(kind, element);
            let sub = hash_element_subtree(head, element, ctx);
            h.u64(sub);
        }
        Node::If { condition, then, otherwise, .. } => {
            h.tag(0x31);
            hash_expr(h, condition);
            hash_node_slice(h, then, ctx);
            match otherwise {
                Some(otherwise) => {
                    h.bool(true);
                    hash_node_slice(h, &otherwise.nodes, ctx);
                }
                None => h.bool(false),
            }
        }
        Node::IfCase { keep, head, then, otherwise, .. } => {
            h.tag(0x34);
            h.bool(*keep);
            hash_pattern(h, &head.pattern);
            hash_expr(h, &head.value);
            hash_node_slice(h, then, ctx);
            match otherwise {
                Some(otherwise) => {
                    h.bool(true);
                    hash_node_slice(h, &otherwise.nodes, ctx);
                }
                None => h.bool(false),
            }
        }
        Node::For { item, index, list, attributes, body, .. } => {
            h.tag(0x32);
            h.str(&item.text);
            match index {
                Some(index) => {
                    h.bool(true);
                    h.str(&index.text);
                }
                None => h.bool(false),
            }
            hash_expr(h, list);
            hash_attributes(h, attributes);
            hash_node_slice(h, body, ctx);
        }
        Node::Match { value, cases, .. } => {
            h.tag(0x33);
            hash_expr(h, value);
            h.usize(cases.len());
            for case in cases {
                hash_node_case(h, case, ctx);
            }
        }
    }
}

fn hash_node_case(h: &mut Fnv64, case: &NodeCase, ctx: &WalkCtx<'_>) {
    hash_pattern(h, &case.pattern);
    hash_node_slice(h, &case.nodes, ctx);
}

fn hash_style_part(h: &mut Fnv64, part: &StylePart) {
    h.bool(part.doubled);
    h.str(&part.name.text);
    hash_attributes(h, &part.attributes);
}

fn hash_attributes(h: &mut Fnv64, attributes: &[Attribute]) {
    h.usize(attributes.len());
    for attr in attributes {
        h.str(&attr.name.text);
        hash_expr(h, &attr.value);
    }
}

fn hash_arguments(h: &mut Fnv64, arguments: &[Argument]) {
    h.usize(arguments.len());
    for arg in arguments {
        match &arg.name {
            Some(name) => {
                h.bool(true);
                h.str(&name.text);
            }
            None => h.bool(false),
        }
        h.bool(arg.spread.is_some());
        hash_expr(h, &arg.value);
    }
}

fn hash_unit(h: &mut Fnv64, unit: Unit) {
    h.tag(match unit {
        Unit::Milliseconds => 1,
        Unit::Seconds => 2,
        Unit::Minutes => 3,
        Unit::Hours => 4,
        Unit::Days => 5,
    });
}

fn hash_operator(h: &mut Fnv64, op: Operator) {
    h.tag(match op {
        Operator::Otherwise => 1,
        Operator::Or => 2,
        Operator::And => 3,
        Operator::Equal => 4,
        Operator::NotEqual => 5,
        Operator::Less => 6,
        Operator::AtMost => 7,
        Operator::Greater => 8,
        Operator::AtLeast => 9,
        Operator::Add => 10,
        Operator::Subtract => 11,
        Operator::Multiply => 12,
        Operator::Divide => 13,
        Operator::Remainder => 14,
    });
}

fn hash_pattern(h: &mut Fnv64, pattern: &Pattern) {
    match pattern {
        Pattern::Name(name) => {
            h.tag(1);
            h.str(name);
        }
        Pattern::Text(text) => {
            h.tag(2);
            h.str(text);
        }
        Pattern::Number(n) => {
            h.tag(3);
            h.f64(*n);
        }
        Pattern::None => h.tag(4),
        Pattern::Else => h.tag(5),
        Pattern::Some(name) => {
            h.tag(6);
            h.str(&name.text);
        }
        Pattern::Variant { qualifier, name, binders } => {
            h.tag(8);
            match qualifier {
                Some(q) => {
                    h.bool(true);
                    h.str(&q.text);
                }
                None => h.bool(false),
            }
            h.str(&name.text);
            match binders {
                Some(bs) => {
                    h.bool(true);
                    h.usize(bs.len());
                    for b in bs {
                        h.str(&b.text);
                    }
                }
                None => h.bool(false),
            }
        }
        Pattern::Or(items) => {
            h.tag(7);
            h.u64(items.len() as u64);
            for (_, item) in items {
                hash_pattern(h, item);
            }
        }
    }
}

fn hash_case(h: &mut Fnv64, case: &Case) {
    hash_pattern(h, &case.pattern);
    hash_expr(h, &case.value);
}

fn hash_expr(h: &mut Fnv64, expr: &Expr) {
    match &expr.kind {
        ExprKind::Number(n) => {
            h.tag(1);
            h.f64(*n);
        }
        ExprKind::Percent(n) => {
            h.tag(2);
            h.f64(*n);
        }
        ExprKind::Rem(n) => {
            h.tag(3);
            h.f64(*n);
        }
        ExprKind::Duration { count, unit } => {
            h.tag(4);
            h.u64(u64::from(*count));
            hash_unit(h, *unit);
        }
        ExprKind::Time { value, unit } => {
            h.tag(5);
            h.f64(*value);
            hash_unit(h, *unit);
        }
        ExprKind::TimeOfDay { hour, minute } => {
            h.tag(6);
            h.tag(*hour);
            h.tag(*minute);
        }
        ExprKind::Text(text) => {
            h.tag(7);
            h.str(text);
        }
        ExprKind::Template(parts) => {
            h.tag(8);
            h.usize(parts.len());
            for part in parts {
                match part {
                    TemplatePart::Text(text) => {
                        h.tag(1);
                        h.str(text);
                    }
                    TemplatePart::Value(value) => {
                        h.tag(2);
                        hash_expr(h, value);
                    }
                }
            }
        }
        ExprKind::Color(color) => {
            h.tag(9);
            h.str(color);
        }
        ExprKind::Boolean(value) => {
            h.tag(10);
            h.bool(*value);
        }
        ExprKind::None => h.tag(11),
        ExprKind::Name(name) => {
            h.tag(12);
            h.str(name);
        }
        ExprKind::List(items) => {
            h.tag(13);
            h.usize(items.len());
            for item in items {
                hash_expr(h, item);
            }
        }
        ExprKind::Field { of, name, optional } => {
            h.tag(14);
            hash_expr(h, of);
            h.str(&name.text);
            h.bool(*optional);
        }
        ExprKind::Index { of, index, at } => {
            h.tag(15);
            hash_expr(h, of);
            hash_expr(h, index);
            h.bool(*at);
        }
        ExprKind::Call { name, arguments } => {
            h.tag(16);
            h.str(&name.text);
            hash_arguments(h, arguments);
        }
        ExprKind::QualifiedCall { target, name, arguments } => {
            h.tag(23);
            hash_expr(h, target);
            h.str(&name.text);
            hash_arguments(h, arguments);
        }
        ExprKind::Is { value, qualifier, variant } => {
            h.tag(24);
            hash_expr(h, value);
            match qualifier {
                Some(q) => {
                    h.bool(true);
                    h.str(&q.text);
                }
                None => h.bool(false),
            }
            h.str(&variant.text);
        }
        ExprKind::Lambda { receives, value } => {
            h.tag(17);
            h.str(&receives.text);
            hash_expr(h, value);
        }
        ExprKind::Not(inner) => {
            h.tag(18);
            hash_expr(h, inner);
        }
        ExprKind::Negative(inner) => {
            h.tag(19);
            hash_expr(h, inner);
        }
        ExprKind::Binary { operator, left, right } => {
            h.tag(20);
            hash_operator(h, *operator);
            hash_expr(h, left);
            hash_expr(h, right);
        }
        ExprKind::If { condition, then, otherwise } => {
            h.tag(21);
            hash_expr(h, condition);
            hash_expr(h, then);
            hash_expr(h, otherwise);
        }
        ExprKind::Match { value, cases, .. } => {
            h.tag(22);
            hash_expr(h, value);
            h.usize(cases.len());
            for case in cases {
                hash_case(h, case);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::read;

    #[test]
    fn walks_components_elements_uses_rows_and_previews_with_parents_and_tags() {
        let src = "\
component Paywall
  view
    column id=\"root\" padding=16
      text \"Welcome\" id=\"title\"
      for plan in plans key=plan.id
        PlanCard(name=plan.name) id=\"card\"
      if show_footer
        Footer()
      svg width=24 height=24
        path d=\"M0 0h24v24H0z\"
      text id=\"terms\"
        text \"Read \"
        text \"Terms\"

preview \"Default\"
  Paywall()
";
        let parsed = read(src);
        assert!(parsed.refusals.is_empty(), "refusals: {:?}", parsed.refusals);
        let items = walk_file(&parsed.file);

        let summary: Vec<(WalkKind, &str, Option<&str>, Option<usize>)> =
            items.iter().map(|i| (i.kind, i.name, i.id, i.parent)).collect();
        assert_eq!(
            summary,
            vec![
                (WalkKind::Component, "Paywall", None, None),
                (WalkKind::Element, "column", Some("root"), Some(0)),
                (WalkKind::Element, "text", Some("title"), Some(1)),
                (WalkKind::Row, "PlanCard", Some("card"), Some(1)),
                (WalkKind::Use, "Footer", None, Some(1)),
                (WalkKind::Element, "svg", None, Some(1)),
                (WalkKind::Element, "text", Some("terms"), Some(1)),
                (WalkKind::PreviewUse, "Paywall", None, None),
            ]
        );
        // Component's tag anchor is the `component` keyword so renaming keeps it.
        assert_eq!(items[0].tag, Span::new(Pos::new(1, 1), Pos::new(1, 10)));
        // Element's tag anchor is its tag word.
        assert_eq!(items[1].tag, Span::new(Pos::new(3, 5), Pos::new(3, 11)));
        // Row's tag anchor is the used component name.
        assert_eq!(items[3].tag, Span::new(Pos::new(6, 9), Pos::new(6, 17)));
        // PreviewUse's tag anchor is the used component name.
        assert_eq!(items[7].tag, Span::new(Pos::new(16, 3), Pos::new(16, 10)));
    }

    #[test]
    fn hashes_are_position_and_indent_independent_and_distinguish_head_vs_subtree() {
        let before = "\
component A
  view
    column gap=8
      button id=\"cta\"
        text \"Continue\"
";
        // Wrapped in an extra `box`, shifted down by comments & blank lines:
        let wrapped = "\
// Header comment

component A
  view
    box padding=12
      column gap=8
        button id=\"cta\"
          text \"Continue\"
";
        // Same button head, different child text:
        let child_changed = "\
component A
  view
    column gap=8
      button id=\"cta\"
        text \"Start trial\"
";
        let pa = read(before);
        let pb = read(wrapped);
        let pc = read(child_changed);
        let a = walk_file(&pa.file);
        let b = walk_file(&pb.file);
        let c = walk_file(&pc.file);

        let col_a = a.iter().find(|i| i.name == "column").unwrap();
        let col_b = b.iter().find(|i| i.name == "column").unwrap();
        assert_eq!(col_a.head_hash, col_b.head_hash, "moving/indenting keeps head_hash");
        assert_eq!(col_a.subtree_hash, col_b.subtree_hash, "moving/indenting keeps subtree_hash");

        let btn_a = a.iter().find(|i| i.id == Some("cta")).unwrap();
        let btn_c = c.iter().find(|i| i.id == Some("cta")).unwrap();
        assert_eq!(btn_a.head_hash, btn_c.head_hash, "changing child leaves parent head_hash intact");
        assert_ne!(btn_a.subtree_hash, btn_c.subtree_hash, "changing child changes parent subtree_hash");
    }

    #[test]
    fn text_paragraph_runs_and_svg_parts_contribute_to_subtree_hash() {
        let p1 = "component A\n  view\n    text id=\"p\"\n      text \"One\"\n";
        let p2 = "component A\n  view\n    text id=\"p\"\n      text \"Two\"\n";
        let pp1 = read(p1);
        let pp2 = read(p2);
        let i1 = walk_file(&pp1.file);
        let i2 = walk_file(&pp2.file);
        assert_eq!(i1.len(), 2, "paragraph runs are not separate walk items");
        assert_eq!(i1[1].head_hash, i2[1].head_hash);
        assert_ne!(i1[1].subtree_hash, i2[1].subtree_hash);

        let s1 = "component A\n  view\n    svg width=24 height=24\n      path d=\"M0 0h10\"\n";
        let s2 = "component A\n  view\n    svg width=24 height=24\n      path d=\"M0 0h20\"\n";
        let ps1 = read(s1);
        let ps2 = read(s2);
        let si1 = walk_file(&ps1.file);
        let si2 = walk_file(&ps2.file);
        assert_eq!(si1.len(), 2, "svg parts are not separate walk items");
        assert_eq!(si1[1].head_hash, si2[1].head_hash);
        assert_ne!(si1[1].subtree_hash, si2[1].subtree_hash);
    }

    #[test]
    fn walks_slot_children_under_uses_and_rows() {
        let src = "\
component A
  view
    Card()
      text \"Inside slot\"
    for item in items key=item.id
      RowCard(item=item)
        text \"Inside row slot\"
";
        let parsed = read(src);
        let items = walk_file(&parsed.file);
        let summary: Vec<(WalkKind, &str, Option<usize>)> =
            items.iter().map(|i| (i.kind, i.name, i.parent)).collect();
        assert_eq!(
            summary,
            vec![
                (WalkKind::Component, "A", None),
                (WalkKind::Use, "Card", Some(0)),
                (WalkKind::Element, "text", Some(1)),
                (WalkKind::Row, "RowCard", Some(0)),
                (WalkKind::Element, "text", Some(3)),
            ]
        );
    }

    #[test]
    fn reads_named_id_argument_on_uses_rows_and_previews_unless_component_declares_id_prop() {
        let src = "\
component Badge
  view
    text \"Hi\"

component WithIdProp
  props
    id: string
  view
    text id

component Page
  view
    column
      Badge(id=\"badge_use\")
      WithIdProp(id=\"prop_val\")
      for item in items key=item.id
        Badge(id=\"badge_row\")

preview \"Default\"
  Badge(id=\"badge_preview\")
";
        let parsed = read(src);
        assert!(parsed.refusals.is_empty(), "refusals: {:?}", parsed.refusals);
        let items = walk_file(&parsed.file);
        let uses: Vec<(WalkKind, &str, Option<&str>)> = items
            .iter()
            .filter(|i| matches!(i.kind, WalkKind::Use | WalkKind::Row | WalkKind::PreviewUse))
            .map(|i| (i.kind, i.name, i.id))
            .collect();
        assert_eq!(
            uses,
            vec![
                (WalkKind::Use, "Badge", Some("badge_use")),
                (WalkKind::Use, "WithIdProp", None),
                (WalkKind::Row, "Badge", Some("badge_row")),
                (WalkKind::PreviewUse, "Badge", Some("badge_preview")),
            ]
        );
    }

    #[test]
    fn classifies_children_and_library_tags_as_elements_not_uses() {
        let src = "\
use canvas from \"nux/graphics\"
use recording-device, recording-camera from \"nux/recording\"
use text-motion, text-range from \"nux/text\"

component Card
  slot
  view
    column
      children
      canvas \"art.luau\" id=\"art\" width=120 height=120
      text \"Hello\" id=\"hello\"
      text-motion target=\"hello\"
        text-range unit=\"word\"
      recording-device take=\"walk\"
      recording-camera
";
        let parsed = read(src);
        assert!(parsed.refusals.is_empty(), "refusals: {:?}", parsed.refusals);
        let items = walk_file(&parsed.file);
        let summary: Vec<(WalkKind, &str, Option<&str>)> =
            items.iter().map(|i| (i.kind, i.name, i.id)).collect();
        assert_eq!(
            summary,
            vec![
                (WalkKind::Component, "Card", None),
                (WalkKind::Element, "column", None),
                (WalkKind::Element, "children", None),
                (WalkKind::Element, "canvas", Some("art")),
                (WalkKind::Element, "text", Some("hello")),
                (WalkKind::Element, "text-motion", None),
                (WalkKind::Element, "text-range", None),
                (WalkKind::Element, "recording-device", None),
                (WalkKind::Element, "recording-camera", None),
            ]
        );
    }

    #[test]
    fn emits_one_row_per_stage7b_inline_for_body_with_tag_or_multiple_uses() {
        let src = "\
component Page
  view
    column id=\"list\"
      for x in xs key=x
        text x
      for y in ys key=y
        Badge(label=y)
        Label(label=y)
";
        let parsed = read(src);
        assert!(parsed.refusals.is_empty(), "refusals: {:?}", parsed.refusals);
        let items = walk_file(&parsed.file);
        let summary: Vec<(WalkKind, &str, Option<usize>)> =
            items.iter().map(|i| (i.kind, i.name, i.parent)).collect();
        assert_eq!(
            summary,
            vec![
                (WalkKind::Component, "Page", None),
                (WalkKind::Element, "column", Some(0)),
                (WalkKind::Row, "for", Some(1)),
                (WalkKind::Element, "text", Some(2)),
                (WalkKind::Row, "for", Some(1)),
                (WalkKind::Use, "Badge", Some(4)),
                (WalkKind::Use, "Label", Some(4)),
            ]
        );
        // Inline `for` row's tag anchor is the `for` keyword.
        assert_eq!(items[2].tag, Span::new(Pos::new(4, 7), Pos::new(4, 10)));
        assert_eq!(items[4].tag, Span::new(Pos::new(6, 7), Pos::new(6, 10)));
    }

    #[test]
    fn walk_file_in_treats_imported_id_prop_as_prop_fill_not_instance_id() {
        let badge_src = "\
component Badge
  props
    id: string
  view
    text id

component PlainBadge
  view
    text \"Hi\"
";
        let main_src = "\
use Badge, PlainBadge from \"badge\"

component Page
  view
    column
      Badge(id=\"prop_val\")
      PlainBadge(id=\"plain_id\")
      for item in items key=item.id
        Badge(id=\"row_prop_val\")

preview \"Default\"
  Badge(id=\"preview_prop_val\")
  PlainBadge(id=\"preview_plain_id\")
";
        let badge = read(badge_src);
        let main = read(main_src);
        assert!(badge.refusals.is_empty(), "badge refusals: {:?}", badge.refusals);
        assert!(main.refusals.is_empty(), "main refusals: {:?}", main.refusals);

        let items = walk_file_in(&main.file, &[("badge.pr", &badge.file)]);
        let uses: Vec<(WalkKind, &str, Option<&str>)> = items
            .iter()
            .filter(|i| matches!(i.kind, WalkKind::Use | WalkKind::Row | WalkKind::PreviewUse))
            .map(|i| (i.kind, i.name, i.id))
            .collect();
        assert_eq!(
            uses,
            vec![
                (WalkKind::Use, "Badge", None),
                (WalkKind::Use, "PlainBadge", Some("plain_id")),
                (WalkKind::Row, "Badge", None),
                (WalkKind::PreviewUse, "Badge", None),
                (WalkKind::PreviewUse, "PlainBadge", Some("preview_plain_id")),
            ]
        );
    }

    #[test]
    fn classifies_unimported_or_locally_shadowed_library_tag_name_as_component_use() {
        let unimported = "\
component canvas
  view
    text \"Custom\"

component Page
  view
    column
      canvas()
";
        let parsed = read(unimported);
        assert!(parsed.refusals.is_empty(), "refusals: {:?}", parsed.refusals);
        let items = walk_file(&parsed.file);
        let summary: Vec<(WalkKind, &str)> = items.iter().map(|i| (i.kind, i.name)).collect();
        assert_eq!(
            summary,
            vec![
                (WalkKind::Component, "canvas"),
                (WalkKind::Element, "text"),
                (WalkKind::Component, "Page"),
                (WalkKind::Element, "column"),
                (WalkKind::Use, "canvas"),
            ]
        );

        let shadowed = "\
use canvas from \"nux/graphics\"

component canvas
  view
    text \"Local\"

component Page
  view
    canvas()
";
        let parsed_shadowed = read(shadowed);
        let shadowed_items = walk_file(&parsed_shadowed.file);
        let page_child = shadowed_items.last().expect("canvas use inside Page");
        assert_eq!((page_child.kind, page_child.name), (WalkKind::Use, "canvas"));
    }

    #[test]
    fn walks_styles_members_theme_colors_keyframes_and_frames_with_parents_and_tags() {
        let src = "\
theme
  ink = #16211d
  night = \"light-dark(#f6f8f7, #0d1214)\"

style Buy
  height=\"3.29rem\" background-color=\"night\"
  :disabled
    background-color=\"ink\"

keyframes rise
  from opacity=0
  to opacity=1

keyframes hero
  \"badge\" from=0ms to=400ms
    0ms opacity=0
    400ms opacity=1
";
        let parsed = read(src);
        assert!(parsed.refusals.is_empty(), "refusals: {:?}", parsed.refusals);
        let items = walk_file(&parsed.file);

        let summary: Vec<(WalkKind, &str, Option<&str>, Option<usize>)> =
            items.iter().map(|i| (i.kind, i.name, i.id, i.parent)).collect();
        assert_eq!(
            summary,
            vec![
                (WalkKind::ThemeColor, "ink", None, None),
                (WalkKind::ThemeColor, "night", None, None),
                (WalkKind::Style, "Buy", None, None),
                (WalkKind::StyleMember, "height", None, Some(2)),
                (WalkKind::StyleMember, "background-color", None, Some(2)),
                (WalkKind::StyleMember, "background-color", None, Some(2)),
                (WalkKind::Keyframes, "rise", None, None),
                (WalkKind::Frame, "frame", None, Some(6)),
                (WalkKind::Frame, "frame", None, Some(6)),
                (WalkKind::Keyframes, "hero", None, None),
                (WalkKind::Frame, "badge", None, Some(9)),
                (WalkKind::Frame, "badge", None, Some(9)),
            ]
        );
        // ThemeColor's tag anchor is its token name.
        assert_eq!(items[0].tag, Span::new(Pos::new(2, 3), Pos::new(2, 6)));
        // Style's tag anchor is the `style` keyword so renaming keeps it.
        assert_eq!(items[2].tag, Span::new(Pos::new(5, 1), Pos::new(5, 6)));
        // StyleMember's tag anchor is its attribute name.
        assert_eq!(items[3].tag, Span::new(Pos::new(6, 3), Pos::new(6, 9)));
        // Base `background-color` and `:disabled` `background-color` have distinct hashes.
        assert_ne!(items[4].head_hash, items[5].head_hash);
        // Keyframes' tag anchor is the `keyframes` keyword.
        assert_eq!(items[6].tag, Span::new(Pos::new(10, 1), Pos::new(10, 10)));
        // Frame's tag anchor is its head (`from`, `to`, `0ms`, `400ms`).
        assert_eq!(items[7].tag, Span::new(Pos::new(11, 3), Pos::new(11, 7)));
        assert_eq!(items[8].tag, Span::new(Pos::new(12, 3), Pos::new(12, 5)));
        assert_eq!(items[10].tag, Span::new(Pos::new(16, 5), Pos::new(16, 8)));
        assert_eq!(items[11].tag, Span::new(Pos::new(17, 5), Pos::new(17, 10)));
    }

    #[test]
    fn style_theme_and_keyframes_hashes_stay_stable_across_inserted_lines_and_check_failures() {
        let base = "\
theme
  ink = \"light-dark(#16211d, #eef3f1)\"

style Card
  padding=16
  :checked
    border-width=2

keyframes pulse
  0% opacity=0.4
  100% opacity=1

component Broken
  view
    text does_not_exist
";
        let shifted = "\
// Inserted comment line 1
// Inserted comment line 2

theme
  ink = \"light-dark(#16211d, #eef3f1)\"

style Card
  padding=16
  :checked
    border-width=2

keyframes pulse
  0% opacity=0.4
  100% opacity=1

component Broken
  view
    text still_undefined + 1
";
        let edited_child = "\
theme
  ink = \"light-dark(#16211d, #eef3f1)\"

style Card
  padding=24
  :checked
    border-width=2

keyframes pulse
  0% opacity=0.2
  100% opacity=1

component Broken
  view
    text does_not_exist
";
        // Confirm the file fails typechecking, yet walk_file_in still walks every part.
        assert!(crate::check(&[("broken.pr", base)], "broken.pr").is_err());

        let pb = read(base);
        let ps = read(shifted);
        let pe = read(edited_child);
        let a = walk_file_in(&pb.file, &[]);
        let b = walk_file_in(&ps.file, &[]);
        let c = walk_file_in(&pe.file, &[]);

        // All 7 non-component items (ThemeColor, Style, 2 StyleMembers, Keyframes, 2 Frames)
        // keep exact parent links, head_hash, and subtree_hash across inserted lines above.
        for idx in 0..7 {
            assert_eq!(a[idx].kind, b[idx].kind, "kind at {idx}");
            assert_eq!(a[idx].name, b[idx].name, "name at {idx}");
            assert_eq!(a[idx].parent, b[idx].parent, "parent at {idx}");
            assert_eq!(a[idx].head_hash, b[idx].head_hash, "head_hash stable at {idx}");
            assert_eq!(a[idx].subtree_hash, b[idx].subtree_hash, "subtree_hash stable at {idx}");
            assert_ne!(a[idx].span, b[idx].span, "span moved down at {idx}");
        }

        // Changing a style member changes Style's subtree_hash but keeps Style's head_hash.
        assert_eq!(a[1].kind, WalkKind::Style);
        assert_eq!(a[1].head_hash, c[1].head_hash);
        assert_ne!(a[1].subtree_hash, c[1].subtree_hash);
        assert_ne!(a[2].head_hash, c[2].head_hash);
        assert_eq!(a[3].head_hash, c[3].head_hash);

        // Changing a frame changes Keyframes' subtree_hash but keeps Keyframes' head_hash.
        assert_eq!(a[4].kind, WalkKind::Keyframes);
        assert_eq!(a[4].head_hash, c[4].head_hash);
        assert_ne!(a[4].subtree_hash, c[4].subtree_hash);
        assert_ne!(a[5].head_hash, c[5].head_hash);
        assert_eq!(a[6].head_hash, c[6].head_hash);
    }

    #[test]
    fn walk_emits_named_slot_blocks_under_use_and_preserves_hashes() {
        let src = "\
component PlanRow
  slot
  slot leading
  view
    row
      children leading
        symbol \"star\"
      children

component Home
  view
    PlanRow
      slot leading
        symbol \"crown\"
      text \"Body\"
";
        let parsed = read(src);
        assert!(parsed.refusals.is_empty(), "unexpected refusals: {:?}", parsed.refusals);
        let items = walk_file_in(&parsed.file, &[]);
        let use_idx = items
            .iter()
            .position(|i| i.kind == WalkKind::Use && i.name == "PlanRow")
            .expect("PlanRow use item");
        let slot_idx = items
            .iter()
            .position(|i| i.kind == WalkKind::Slot && i.name == "leading")
            .expect("leading WalkKind::Slot item");
        assert_eq!(items[slot_idx].parent, Some(use_idx));
        let crown = items
            .iter()
            .find(|i| i.kind == WalkKind::Element && i.name == "symbol" && i.parent == Some(slot_idx))
            .expect("symbol inside slot leading");
        assert_eq!(crown.parent, Some(slot_idx));
        let body = items
            .iter()
            .find(|i| i.kind == WalkKind::Element && i.name == "text" && i.parent == Some(use_idx))
            .expect("default slot text child directly under PlanRow use");
        assert_eq!(body.parent, Some(use_idx));
    }

    #[test]
    fn walks_override_blocks_beneath_use() {
        let src = "\
component Home
  view
    PlanCard(title=\"Annual\")
      override \"badge\"
        background-color=#16A34A
      override \"icon_wrap.glyph\"
        symbol \"check\"
        color=#FFFFFF
";
        let parsed = read(src);
        assert!(parsed.refusals.is_empty(), "unexpected refusals: {:?}", parsed.refusals);
        let items = walk_file_in(&parsed.file, &[]);
        let use_idx = items
            .iter()
            .position(|i| i.kind == WalkKind::Use && i.name == "PlanCard")
            .expect("PlanCard use item");
        let ov_badge = items
            .iter()
            .find(|i| i.kind == WalkKind::Override && i.name == "badge")
            .expect("badge override item");
        assert_eq!(ov_badge.parent, Some(use_idx));
        let ov_glyph = items
            .iter()
            .find(|i| i.kind == WalkKind::Override && i.name == "icon_wrap.glyph")
            .expect("icon_wrap.glyph override item");
        assert_eq!(ov_glyph.parent, Some(use_idx));
    }
}
