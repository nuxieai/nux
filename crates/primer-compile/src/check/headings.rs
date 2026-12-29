//! The headings of a `keyframes` block, at each element that plays it.
//!
//! **Where each `id` is.** Every component's view, once checked, gives
//! each `id` written in it a place ([`IdPlace`]): an element, at its steps
//! from the top of the view, a part of a drawing, a use of a component,
//! the use each row of a `for` is, or a tag a library brings in. This is the one map of a view's ids
//! ([`Checker::places`]); a test's `tap` reads it too.
//!
//! **A heading, at the element that plays its block.** Each heading other
//! than the player's own names an element (or part of an `svg` drawing) of
//! the same component's view that is the player or beneath it, and that
//! element or part is then keyed on the player's clock
//! ([`out::ElementDecl::joins`]). Else it is refused at the player's
//! `animation=`, with a note at the heading: a use, the rows of a `for`, or
//! an element one of them draws (`keyframes.heading_use`); an `id` no
//! element has (`id.unknown`); an element or part that is not beneath the
//! player (`keyframes.heading_outside`). Drawings are walked once every
//! heading and `animator` state has joined their parts
//! ([`Checker::finalize_svgs`]). An element under an `if` or a `match`
//! beneath the player is keyed like any other: it joins the clock where
//! it is when it shows. A property of an element is keyed by one block: a
//! heading that keys one its own animation or an earlier heading keys too
//! is refused (`keyframes.heading_overlap`).

use super::Checker;
use super::motion::KeyedOn;
use super::near::Pick;
use super::tags::HostTagMeta;
use super::view::Named;
use crate::checked::{Animation, ElementDecl, TagDecl, ViewNode};
use crate::hashed::{HashMap, HashSet};
use crate::refusals::{self as ids, Raised, Remedy, Seen, Written};
use crate::syntax::Span;
use crate::words;

/// One step from a list of a view's lines to a line beneath it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// The line at this position of the list.
    Line(usize),
    /// What an `if` shows while its condition holds.
    Then,
    /// What it shows otherwise.
    Otherwise,
    /// The case of a `match` at this position.
    Case(usize),
    /// The part of an `svg` at this position, or of a part.
    Part(usize),
    /// The line at this position of an inline `for` body.
    ForBody(usize),
    /// The line at this position of a slotted `use`'s `children` fill.
    SlotChild(usize),
    /// The line at `line` inside named slot `slot_idx` of a slotted `use`.
    NamedSlotChild(usize, usize),
    /// The line at this position of a `children`'s default fallback nodes.
    FallbackChild(usize),
}

impl Step {
    fn is_boundary(&self) -> bool {
        matches!(self, Self::ForBody(_) | Self::SlotChild(_) | Self::NamedSlotChild(_, _))
    }
}

/// Where an `id` of a view is ([`Checker::places`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum IdPlace {
    /// An element, at its steps from the top of the view.
    Element { at: Vec<Step> },
    /// An element inside an inline `for` body: stays unreachable from tests and
    /// outer component animations, while headings played inside the same `for`
    /// body join it cleanly.
    RowElement { owner: usize, at: Vec<Step> },
    /// A part of a drawing, at its steps from the top of the view: the
    /// `svg`'s, then a [`Step::Part`] for each part down to it. When inside
    /// an inline `for` body, `owner` records the loop's row component so
    /// outer players cannot reach across the row boundary.
    Part { owner: Option<usize>, at: Vec<Step> },
    /// A run of a paragraph.
    Run,
    /// A use of the component at this position.
    Use(usize),
    /// The use each row of a `for` is, of the component at this position.
    Row(usize),
    /// An engine tag a library brings in, attached to the element at
    /// `element_at` along `tag_path`: keyed by a `keyframes` heading when its
    /// library marks fields `keyable` and its target element stands beneath
    /// the player.
    Tag { tag: String, element_at: Vec<Step>, tag_path: Vec<usize>, declared: usize },
    /// A host-read tag a library brings in (`host="..."`): keyed by a
    /// `keyframes` heading when it stands beneath the player.
    HostTag { index: usize, declared: usize, tag: String, at: Vec<Step> },
    /// An element refused, which the view checked does not hold.
    Refused,
}

/// An element that plays a block of headings: where it is, its tag, and
/// its animation.
struct Player {
    at: Vec<Step>,
    tag: String,
    animation: Animation,
}

/// What a heading names, once resolved: an element, drawing part, or host tag
/// that joins the player's clock, or a refusal.
enum Resolved {
    Joins(Vec<Step>),
    /// A part of an `svg` drawing beneath the player (whether played on the
    /// `svg`, on an ancestor part, on an outer element, or by a component
    /// `animator`).
    PartJoins(Vec<Step>),
    /// A host-read tag beneath the player, by its index in
    /// `ComponentInfo::host_tags` and its tag declaration index.
    HostTag { index: usize, declared: usize },
    /// An engine tag (such as `text-motion` or `text-range`) attached to an
    /// element beneath the player.
    EngineTag { element_at: Vec<Step>, tag_path: Vec<usize>, declared: usize },
    Run,
    Use(usize),
    Row(usize),
    Drawn(usize),
    Unknown,
    Outside { holder: Vec<Step>, host_tag: bool },
    Refused,
}

impl<'a> Checker<'a> {
    /// The place of each `id` written in a view, `named` as the view was
    /// read and `view` as it was checked.
    pub(super) fn places(&self, view: &[ViewNode], host_tags: &[crate::checked::HostTagDecl], host_tag_meta: &[HostTagMeta], named: Named<'a>) -> HashMap<&'a str, IdPlace> {
        let mut found: HashMap<String, IdPlace> = HashMap::new();
        self.places_in(view, &mut Vec::new(), &mut found);
        for (index, tag) in self.meter.each(host_tags.iter().enumerate()) {
            if let Some(id) = &tag.id {
                let (declared, at) = host_tag_meta.get(index).map_or((0, Vec::new()), |meta| (meta.declared, meta.at.clone()));
                found.entry(id.text.clone()).or_insert_with(|| IdPlace::HostTag { index, declared, tag: tag.tag.text.clone(), at });
            }
        }
        let mut places = HashMap::new();
        for (id, ()) in self.meter.each(named.into_sorted_by(|one, two| one.0.cmp(two.0))) {
            places.insert(id, found.remove(id).unwrap_or(IdPlace::Refused));
        }
        places
    }

    fn places_in(&self, nodes: &[ViewNode], at: &mut Vec<Step>, found: &mut HashMap<String, IdPlace>) {
        for (line, node) in self.meter.each(nodes.iter().enumerate()) {
            at.push(Step::Line(line));
            self.place_of(node, at, found);
            at.pop();
        }
    }

    fn place_of(&self, node: &ViewNode, at: &mut Vec<Step>, found: &mut HashMap<String, IdPlace>) {
        match node {
            ViewNode::Element(element) => {
                if let Some(id) = &element.id {
                    let place = if element.run { IdPlace::Run } else { IdPlace::Element { at: at.clone() } };
                    found.entry(id.text.clone()).or_insert(place);
                }
                if let Some(svg) = &element.svg {
                    self.parts_in(&svg.parts, None, at, found);
                }
                self.tags_in(&element.tags, at, &mut Vec::new(), found);
                self.places_in(&element.children, at, found);
            }
            ViewNode::Use(used) => {
                if let Some(id) = &used.id {
                    found.entry(id.text.clone()).or_insert(IdPlace::Use(used.component.0));
                }
                for (line, child) in self.meter.each(used.children.iter().enumerate()) {
                    at.push(Step::SlotChild(line));
                    self.place_of(child, at, found);
                    at.pop();
                }
                for (slot_idx, slot_fill) in self.meter.each(used.named_slots.iter().enumerate()) {
                    for (line, child) in self.meter.each(slot_fill.nodes.iter().enumerate()) {
                        at.push(Step::NamedSlotChild(slot_idx, line));
                        self.place_of(child, at, found);
                        at.pop();
                    }
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    for (line, child) in self.meter.each(row.body.iter().enumerate()) {
                        at.push(Step::ForBody(line));
                        self.row_id_of(child, row.row.component.0, at, found);
                        at.pop();
                    }
                } else {
                    if let Some(id) = &row.row.id {
                        found.entry(id.text.clone()).or_insert(IdPlace::Row(row.row.component.0));
                    }
                    for (line, child) in self.meter.each(row.row.children.iter().enumerate()) {
                        at.push(Step::SlotChild(line));
                        self.row_id_of(child, row.row.component.0, at, found);
                        at.pop();
                    }
                    for (slot_idx, slot_fill) in self.meter.each(row.row.named_slots.iter().enumerate()) {
                        for (line, child) in self.meter.each(slot_fill.nodes.iter().enumerate()) {
                            at.push(Step::NamedSlotChild(slot_idx, line));
                            self.row_id_of(child, row.row.component.0, at, found);
                            at.pop();
                        }
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                at.push(Step::Then);
                self.place_of(then, at, found);
                at.pop();
                if let Some(otherwise) = otherwise {
                    at.push(Step::Otherwise);
                    self.place_of(otherwise, at, found);
                    at.pop();
                }
            }
            ViewNode::Match { cases, .. } => {
                for (case, shown) in self.meter.each(cases.iter().enumerate()) {
                    at.push(Step::Case(case));
                    self.place_of(&shown.shows, at, found);
                    at.pop();
                }
            }
            ViewNode::Children { fallback, .. } => {
                for (line, child) in self.meter.each(fallback.iter().enumerate()) {
                    at.push(Step::FallbackChild(line));
                    self.place_of(child, at, found);
                    at.pop();
                }
            }
        }
    }

    fn row_id_of(&self, node: &ViewNode, owner: usize, at: &mut Vec<Step>, found: &mut HashMap<String, IdPlace>) {
        match node {
            ViewNode::Element(element) => {
                if let Some(id) = &element.id {
                    let place = if element.run {
                        IdPlace::Run
                    } else {
                        IdPlace::RowElement { owner, at: at.clone() }
                    };
                    found.entry(id.text.clone()).or_insert(place);
                }
                if let Some(svg) = &element.svg {
                    self.parts_in(&svg.parts, Some(owner), at, found);
                }
                self.tags_in(&element.tags, at, &mut Vec::new(), found);
                for (line, child) in self.meter.each(element.children.iter().enumerate()) {
                    at.push(Step::Line(line));
                    self.row_id_of(child, owner, at, found);
                    at.pop();
                }
            }
            ViewNode::Use(used) => {
                if let Some(id) = &used.id {
                    found.entry(id.text.clone()).or_insert(IdPlace::Row(owner));
                }
                for (line, child) in self.meter.each(used.children.iter().enumerate()) {
                    at.push(Step::SlotChild(line));
                    self.row_id_of(child, owner, at, found);
                    at.pop();
                }
                for (slot_idx, slot_fill) in self.meter.each(used.named_slots.iter().enumerate()) {
                    for (line, child) in self.meter.each(slot_fill.nodes.iter().enumerate()) {
                        at.push(Step::NamedSlotChild(slot_idx, line));
                        self.row_id_of(child, owner, at, found);
                        at.pop();
                    }
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    for (line, child) in self.meter.each(row.body.iter().enumerate()) {
                        at.push(Step::ForBody(line));
                        self.row_id_of(child, owner, at, found);
                        at.pop();
                    }
                } else {
                    if let Some(id) = &row.row.id {
                        found.entry(id.text.clone()).or_insert(IdPlace::Row(owner));
                    }
                    for (line, child) in self.meter.each(row.row.children.iter().enumerate()) {
                        at.push(Step::SlotChild(line));
                        self.row_id_of(child, owner, at, found);
                        at.pop();
                    }
                    for (slot_idx, slot_fill) in self.meter.each(row.row.named_slots.iter().enumerate()) {
                        for (line, child) in self.meter.each(slot_fill.nodes.iter().enumerate()) {
                            at.push(Step::NamedSlotChild(slot_idx, line));
                            self.row_id_of(child, owner, at, found);
                            at.pop();
                        }
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                at.push(Step::Then);
                self.row_id_of(then, owner, at, found);
                at.pop();
                if let Some(otherwise) = otherwise {
                    at.push(Step::Otherwise);
                    self.row_id_of(otherwise, owner, at, found);
                    at.pop();
                }
            }
            ViewNode::Match { cases, .. } => {
                for (case, shown) in self.meter.each(cases.iter().enumerate()) {
                    at.push(Step::Case(case));
                    self.row_id_of(&shown.shows, owner, at, found);
                    at.pop();
                }
            }
            ViewNode::Children { fallback, .. } => {
                for (line, child) in self.meter.each(fallback.iter().enumerate()) {
                    at.push(Step::FallbackChild(line));
                    self.row_id_of(child, owner, at, found);
                    at.pop();
                }
            }
        }
    }

    fn tags_in(&self, tags: &[TagDecl], element_at: &[Step], tag_path: &mut Vec<usize>, found: &mut HashMap<String, IdPlace>) {
        for (index, tag) in self.meter.each(tags.iter().enumerate()) {
            tag_path.push(index);
            if let Some(id) = &tag.id {
                found.entry(id.text.clone()).or_insert_with(|| IdPlace::Tag {
                    tag: tag.tag.text.clone(),
                    element_at: element_at.to_vec(),
                    tag_path: tag_path.clone(),
                    declared: tag.declared,
                });
            }
            self.tags_in(&tag.children, element_at, tag_path, found);
            tag_path.pop();
        }
    }

    fn parts_in(&self, parts: &[ElementDecl], owner: Option<usize>, at: &mut Vec<Step>, found: &mut HashMap<String, IdPlace>) {
        for (index, part) in self.meter.each(parts.iter().enumerate()) {
            at.push(Step::Part(index));
            if let Some(id) = &part.id {
                found.entry(id.text.clone()).or_insert_with(|| IdPlace::Part { owner, at: at.clone() });
            }
            if let Some(drawn) = &part.part {
                self.parts_in(&drawn.parts, owner, at, found);
            }
            at.pop();
        }
    }

    /// Each heading of each block a component's element plays, resolved:
    /// joined to the element or host tag it names, or refused at the player.
    pub(super) fn headings(&mut self) {
        let has_headings = self.keyframes.iter().any(|info| info.checked.as_ref().is_some_and(|block| !block.headings.is_empty())); // unmetered: each block once, charged as it was checked
        if !has_headings {
            let remaining_flat = std::mem::take(&mut self.deferred_flat_blocks);
            let resolved_gfx_flat = std::mem::take(&mut self.resolved_graphics_flat);
            if !self.read_refused {
                for kf_idx in self.meter.each(remaining_flat) {
                    if !resolved_gfx_flat.contains(&kf_idx) {
                        self.resolve_deferred_flat_block(kf_idx);
                    }
                }
            }
            return;
        }
        let mut resolved_host: HashSet<(usize, usize)> = HashSet::new();
        for component in self.meter.each(0..self.components.len()) {
            let Some(info) = self.components.get(component) else { continue };
            let mut players = Vec::new();
            self.players_in(&info.view, &mut Vec::new(), &mut players);
            // Each state of its `animator`, which plays its block at the
            // top of the view: every element of the view is beneath it.
            // Text the reader refused in its file may have held an element
            // they name, so they are resolved only when it has none: the
            // reader's refusal is the one said.
            let refused = self.files.get(info.file).is_none_or(|file| !file.refused.is_empty());
            let mut animator_blocks: HashMap<usize, Span> = HashMap::new();
            if let Some(animator) = info.animator.as_ref().filter(|_| !refused) {
                for layer in self.meter.each(&animator.layers) {
                    for state in self.meter.each(&layer.states) {
                        for anim in state.animations() {
                            animator_blocks.entry(anim.keyframes).or_insert(anim.span);
                            players.push(Player { at: Vec::new(), tag: words::STATE.to_owned(), animation: anim.clone() });
                        }
                    }
                }
            }
            if !animator_blocks.is_empty() {
                let file = info.file;
                let mut elem_conflicts: Vec<(Span, usize, Span)> = Vec::new();
                for player in self.meter.each(&players) {
                    if player.tag == words::STATE {
                        continue;
                    }
                    if let Some(&anim_span) = animator_blocks.get(&player.animation.keyframes) {
                        elem_conflicts.push((player.animation.span, player.animation.keyframes, anim_span));
                    }
                }
                for (elem_span, kf_idx, anim_span) in elem_conflicts {
                    let block_name = self.keyframes.get(kf_idx).and_then(|k| k.checked.as_ref()).map_or("", |b| b.name.text.as_str()).to_owned();
                    let message = format!(
                        "`{block_name}` is played by both this element and this component's `{}`: a `keyframes` block has one driver",
                        words::ANIMATOR
                    );
                    let also = vec![Seen { file, at: anim_span, note: format!("the `{}` plays `{block_name}` here", words::ANIMATOR) }];
                    self.raise(Raised { also, ..Raised::new(file, elem_span, ids::ANIMATION_TWO_DRIVERS, message, ids::ANIMATION_TWO_DRIVERS.remedy()) });
                }
            }
            let mut joins: Vec<(Vec<Step>, Animation, String, bool)> = Vec::new();
            for player in self.meter.each(players) {
                self.heading_joins(component, &player, &mut resolved_host, &mut joins);
            }
            let file = self.components.get(component).map_or(0, |info| info.file);
            for (at, animation, tag, is_part) in self.meter.each(joins) {
                let fits = if is_part {
                    let part_id = self
                        .components
                        .get(component)
                        .and_then(|info| element_at(&info.view, &at))
                        .and_then(|el| el.id.as_ref())
                        .map(|id| id.text.clone());
                    self.animation_fits_on(file, &animation, &tag, KeyedOn::Part, part_id.as_deref())
                } else {
                    let keyed_as = if tag == words::SVG { KeyedOn::Svg } else { KeyedOn::Box };
                    self.animation_fits(file, &animation, &tag, keyed_as)
                };
                if !fits {
                    continue;
                }
                if self.overlaps(component, file, &at, &animation) {
                    continue;
                }
                if let Some(element) = self.components.get_mut(component).and_then(|info| element_at_mut(&mut info.view, &at)) {
                    if animation.exit {
                        element.exit_joins.push(animation);
                    } else {
                        element.joins.push(animation);
                    }
                }
            }
        }
        // Any deferred heading that never resolved to a host tag or element
        // (for instance in an unplayed block) is checked as an ordinary element
        // heading so invalid properties and values are still refused. When the
        // reader refused a line, leave unresolved headings quiet: that line may
        // have held the `use` or component playing this block on a host tag.
        let remaining = std::mem::take(&mut self.deferred_headings);
        let resolved_gfx_headings = std::mem::take(&mut self.resolved_graphics_headings);
        if !self.read_refused {
            for (kf_idx, h_idx) in self.meter.each(remaining) {
                if !resolved_host.contains(&(kf_idx, h_idx)) && !resolved_gfx_headings.contains(&(kf_idx, h_idx)) {
                    self.resolve_deferred_element_heading(kf_idx, h_idx);
                }
            }
        }
        let remaining_flat = std::mem::take(&mut self.deferred_flat_blocks);
        let resolved_gfx_flat = std::mem::take(&mut self.resolved_graphics_flat);
        if !self.read_refused {
            for kf_idx in self.meter.each(remaining_flat) {
                if !resolved_gfx_flat.contains(&kf_idx) {
                    self.resolve_deferred_flat_block(kf_idx);
                }
            }
        }
    }

    /// Refuses any animation (own, joined heading, or animator state) that keys
    /// `border-width` or a side's `border-*-width` on an element where an
    /// affected side's border style is or may be `"none"`, since CSS holds a
    /// `"none"` side's width at 0 and the engine would otherwise write an inset
    /// onto a side that draws nothing.
    pub(super) fn border_keys(&mut self) {
        let keys_border = |frames: &[crate::checked::FrameDecl]| {
            frames.iter().any(|frame| {
                frame
                    .keys
                    .iter()
                    .any(|key| key.property == "border-width" || words::BORDER_WIDTH_SIDES.contains(&key.property.as_str()))
            })
        };
        let any = self.keyframes.iter().any(|info| {
            info.checked
                .as_ref()
                .is_some_and(|block| keys_border(&block.frames) || block.headings.iter().any(|heading| keys_border(&heading.frames)))
        }); // unmetered: each block, frame and key once, charged as it was checked
        if !any {
            return;
        }
        for component in self.meter.each(0..self.components.len()) {
            let Some(info) = self.components.get(component) else { continue };
            let file = info.file;
            let mut found = Vec::new();
            self.border_keys_in(&info.view, &mut found);
            for (at, message) in self.meter.each(found) {
                self.meter.charge(message.len());
                self.refuse(file, at, ids::KEYFRAMES_PROPERTY, message, ids::KEYFRAMES_PROPERTY.remedy());
            }
        }
    }

    fn border_keys_in(&self, nodes: &[ViewNode], found: &mut Vec<(Span, String)>) {
        for node in self.meter.each(nodes) {
            self.border_keys_of(node, found);
        }
    }

    fn border_keys_of(&self, node: &ViewNode, found: &mut Vec<(Span, String)>) {
        match node {
            ViewNode::Element(element) => {
                for animation in self.meter.each(element.keying()) {
                    let block = self.block_name(animation);
                    for property in self.meter.each(self.keyed_by(animation)) {
                        let sides: &[usize] = if property == "border-width" {
                            &[0, 1, 2, 3]
                        } else if let Some(side) = words::BORDER_WIDTH_SIDES.iter().position(|&s| s == property.as_str()) { // unmetered: four sides
                            match side {
                                0 => &[0],
                                1 => &[1],
                                2 => &[2],
                                _ => &[3],
                            }
                        } else {
                            continue;
                        };
                        for &side in sides { // unmetered: at most four sides
                            let Some(&style_side) = words::BORDER_STYLE_SIDES.get(side) else { continue };
                            let Some(attr) = self
                                .meter
                                .each(&element.attributes)
                                .find(|attribute| attribute.name.text == style_side || attribute.name.text == "border-style")
                            else {
                                continue;
                            };
                            let (val, dis) = attr.held(element.disabled.as_ref());
                            let may_none = self.style_may_be_none(val) || dis.is_some_and(|(_, d)| self.style_may_be_none(d));
                            if !may_none {
                                continue;
                            }
                            let is_none = |shown: &crate::checked::Shown| {
                                matches!(shown, crate::checked::Shown::Keyword(w) if w == words::NONE)
                                    || matches!(shown, crate::checked::Shown::Fixed(crate::checked::Expr { kind: crate::checked::ExprKind::Text(w), .. }) if w == words::NONE)
                            };
                            let verb = if dis.is_none() && is_none(val) { "is" } else { "may be" };
                            let style_name = attr.name.text.as_str();
                            let message = format!(
                                "`{block}` keys `{property}` on this `{}`, whose `{style_name}` {verb} `\"none\"`, which turns that side's border off: set `{style_name}` to `\"solid\"`, `\"dashed\"` or `\"dotted\"`, or stop keying `{property}`",
                                element.tag.text
                            );
                            found.push((animation.span, message));
                            break;
                        }
                    }
                }
                self.border_keys_in(&element.children, found);
            }
            ViewNode::If { then, otherwise, .. } => {
                self.border_keys_of(then, found);
                if let Some(otherwise) = otherwise {
                    self.border_keys_of(otherwise, found);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in self.meter.each(cases) {
                    self.border_keys_of(&case.shows, found);
                }
            }
            ViewNode::Use(used) => {
                self.border_keys_in(&used.children, found);
            }
            ViewNode::For(row) => {
                if row.inline {
                    self.border_keys_in(&row.body, found);
                } else {
                    self.border_keys_in(&row.row.children, found);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }

    /// Each element whose `visibility` is keyed on one clock beneath an
    /// element whose `visibility` is keyed on another, with no
    /// `visibility` of its own between: every element beneath it takes
    /// both, so the pair is refused at its animation
    /// (`keyframes.heading_overlap`). It runs once headings are joined,
    /// for every view, so a plan is refused whether or not its scene is
    /// written. Inheritance stops at a use and the rows of a `for`.
    pub(super) fn veil_clocks(&mut self) {
        // Only where some block keys `visibility`, by a frame or a range.
        let keys = |frames: &[crate::checked::FrameDecl]| frames.iter().any(|frame| frame.keys.iter().any(|key| key.property == words::VISIBILITY)); // unmetered: as below
        let veils = self.keyframes.iter().any(|info| {
            info.checked.as_ref().is_some_and(|block| keys(&block.frames) || block.headings.iter().any(|heading| heading.ranged() || keys(&heading.frames)))
        }); // unmetered: each block, frame and key once, charged as it was checked
        if !veils {
            return;
        }
        for component in self.meter.each(0..self.components.len()) {
            let Some(info) = self.components.get(component) else { continue };
            let file = info.file;
            let mut found = Vec::new();
            self.veils_in(&info.view, &[], &mut found);
            for (at, message) in self.meter.each(found) {
                self.meter.charge(message.len());
                self.refuse(file, at, ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy());
            }
        }
    }

    /// [`Self::veil_clocks`] for each of `nodes`, under `above`: each clock
    /// and block keying the `visibility` they take, with its `animator` state
    /// if any.
    fn veils_in(&self, nodes: &[ViewNode], above: &[(usize, String, Option<(usize, usize)>)], found: &mut Vec<(Span, String)>) {
        for node in self.meter.each(nodes) {
            self.veils_of(node, above, found);
        }
    }

    fn veils_of(&self, node: &ViewNode, above: &[(usize, String, Option<(usize, usize)>)], found: &mut Vec<(Span, String)>) {
        match node {
            ViewNode::Element(element) => {
                let keyers: Vec<&Animation> = self
                    .meter
                    .each(element.keying())
                    .filter(|animation| !animation.exit && self.keyed_by(animation).iter().any(|key| key == words::VISIBILITY)) // unmetered: a block's properties, charged as they were checked
                    .collect();
                // A style's part that does not hold here gives none
                // ([`crate::checked::AttributeDecl::held`]).
                let given = self.meter.each(&element.attributes).any(|attribute| {
                    attribute.name.text == words::VISIBILITY && !matches!(attribute.held(element.disabled.as_ref()).0, crate::checked::Shown::Unset)
                });
                let inherited: &[(usize, String, Option<(usize, usize)>)] = if given { &[] } else { above };
                for own in self.meter.each(&keyers) {
                    if let Some((_, first, _)) = self.meter.each(inherited).find(|(clock, _, state)| own.clock != *clock && !(own.state.is_some() && state.is_some())) {
                        let second = self.block_name(own);
                        let message = format!(
                            "`{}` of this `{}` is keyed twice: by `{first}` on an element around it and by `{second}` here, which play on two clocks",
                            words::VISIBILITY,
                            element.tag.text
                        );
                        found.push((own.span, message));
                    }
                }
                let below: Vec<(usize, String, Option<(usize, usize)>)> = if keyers.is_empty() {
                    self.meter.each(inherited).cloned().collect()
                } else {
                    let mut next: Vec<(usize, String, Option<(usize, usize)>)> =
                        self.meter.each(&keyers).map(|own| (own.clock, self.block_name(own), own.state)).collect();
                    for (clock, name, state) in self.meter.each(inherited) {
                        if state.is_some() && !next.iter().any(|(c, _, _)| c == clock) { // unmetered: charged as each was pushed
                            next.push((*clock, name.clone(), *state));
                        }
                    }
                    next
                };
                self.veils_in(&element.children, &below, found);
            }
            ViewNode::If { then, otherwise, .. } => {
                self.veils_of(then, above, found);
                if let Some(otherwise) = otherwise {
                    self.veils_of(otherwise, above, found);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in self.meter.each(cases) {
                    self.veils_of(&case.shows, above, found);
                }
            }
            ViewNode::Use(used) => {
                self.veils_in(&used.children, &[], found);
            }
            ViewNode::For(row) => {
                if row.inline {
                    self.veils_in(&row.body, &[], found);
                } else {
                    self.veils_in(&row.row.children, &[], found);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }

    /// Each element of `nodes` and beneath that plays a block of headings.
    fn players_in(&self, nodes: &[ViewNode], at: &mut Vec<Step>, players: &mut Vec<Player>) {
        for (line, node) in self.meter.each(nodes.iter().enumerate()) {
            at.push(Step::Line(line));
            self.players_of(node, at, players);
            at.pop();
        }
    }

    fn players_of(&self, node: &ViewNode, at: &mut Vec<Step>, players: &mut Vec<Player>) {
        match node {
            ViewNode::Element(element) => {
                self.player(element, at, players);
                if let Some(svg) = &element.svg {
                    self.part_players(&svg.parts, at, players);
                }
                self.players_in(&element.children, at, players);
            }
            ViewNode::If { then, otherwise, .. } => {
                at.push(Step::Then);
                self.players_of(then, at, players);
                at.pop();
                if let Some(otherwise) = otherwise {
                    at.push(Step::Otherwise);
                    self.players_of(otherwise, at, players);
                    at.pop();
                }
            }
            ViewNode::Match { cases, .. } => {
                for (case, shown) in self.meter.each(cases.iter().enumerate()) {
                    at.push(Step::Case(case));
                    self.players_of(&shown.shows, at, players);
                    at.pop();
                }
            }
            ViewNode::Use(used) => {
                for (line, child) in self.meter.each(used.children.iter().enumerate()) {
                    at.push(Step::SlotChild(line));
                    self.players_of(child, at, players);
                    at.pop();
                }
                for (slot_idx, slot_fill) in self.meter.each(used.named_slots.iter().enumerate()) {
                    for (line, child) in self.meter.each(slot_fill.nodes.iter().enumerate()) {
                        at.push(Step::NamedSlotChild(slot_idx, line));
                        self.players_of(child, at, players);
                        at.pop();
                    }
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    for (line, child) in self.meter.each(row.body.iter().enumerate()) {
                        at.push(Step::ForBody(line));
                        self.players_of(child, at, players);
                        at.pop();
                    }
                } else {
                    for (line, child) in self.meter.each(row.row.children.iter().enumerate()) {
                        at.push(Step::SlotChild(line));
                        self.players_of(child, at, players);
                        at.pop();
                    }
                    for (slot_idx, slot_fill) in self.meter.each(row.row.named_slots.iter().enumerate()) {
                        for (line, child) in self.meter.each(slot_fill.nodes.iter().enumerate()) {
                            at.push(Step::NamedSlotChild(slot_idx, line));
                            self.players_of(child, at, players);
                            at.pop();
                        }
                    }
                }
            }
            ViewNode::Children { fallback, .. } => {
                for (line, child) in self.meter.each(fallback.iter().enumerate()) {
                    at.push(Step::FallbackChild(line));
                    self.players_of(child, at, players);
                    at.pop();
                }
            }
        }
    }

    /// Each part of a drawing that plays a block of headings: nothing is
    /// beneath a part but its own parts.
    fn part_players(&self, parts: &[ElementDecl], at: &mut Vec<Step>, players: &mut Vec<Player>) {
        for (index, part) in self.meter.each(parts.iter().enumerate()) {
            at.push(Step::Part(index));
            self.player(part, at, players);
            if let Some(drawn) = &part.part {
                self.part_players(&drawn.parts, at, players);
            }
            at.pop();
        }
    }

    fn player(&self, element: &ElementDecl, at: &[Step], players: &mut Vec<Player>) {
        for animation in element.animation.iter().chain(element.enter_animation.iter()).chain(element.exit_animation.iter()) {
            let headed = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()).is_some_and(|block| !block.headings.is_empty());
            if headed {
                self.meter.charge(at.len());
                players.push(Player { at: at.to_vec(), tag: element.tag.text.clone(), animation: animation.clone() });
            }
        }
    }

    /// Each heading of `player`'s block but its own: an element or host tag it
    /// joins, or a refusal at the player.
    fn heading_joins(
        &mut self,
        component: usize,
        player: &Player,
        resolved_host: &mut HashSet<(usize, usize)>,
        joins: &mut Vec<(Vec<Step>, Animation, String, bool)>,
    ) {
        let Some(block) = self.keyframes.get(player.animation.keyframes).and_then(|info| info.checked.as_ref()) else { return };
        let block_file = self.keyframes.get(player.animation.keyframes).map_or(0, |info| info.file);
        let block_name = block.name.text.clone();
        let headings: Vec<(usize, String, Span)> = block.headings.iter().enumerate().map(|(at, heading)| (at, heading.id.text.clone(), heading.id.span)).collect(); // unmetered: each heading once, charged as it was checked
        for (index, id, span) in self.meter.each(headings) {
            let pair = (player.animation.keyframes, index);
            if player.animation.heading == Some(index) {
                continue;
            }
            let resolved = self.resolved(component, &player.at, &id);
            let Some(info) = self.components.get(component) else { return };
            let (file, name) = (info.file, info.syntax.name.text.clone());
            let named = |id: &str| format!("`{}{id}{}` is named here", words::QUOTE, words::QUOTE);
            let also = vec![Seen { file: block_file, at: span, note: named(&id) }];
            let quoted = format!("{}{id}{}", words::QUOTE, words::QUOTE);
            let (kind, message, fix) = match resolved {
                Resolved::Joins(at) => {
                    if let Some((el_span, el_id, existing)) = self
                        .components
                        .get(component)
                        .and_then(|info| element_at(&info.view, &at))
                        .map(|el| (el.span, el.id.as_ref().map(|i| i.text.clone()), el.graphics_keys.clone()))
                        && let Some(contract) = self.graphics_contracts.get(&el_span).cloned()
                    {
                        resolved_host.insert(pair);
                        let joined_anim = Animation { heading: Some(index), ..player.animation.clone() };
                        if let Some(join) = self.check_graphics_animation(
                            file,
                            el_span,
                            el_id.as_deref(),
                            &contract,
                            &joined_anim,
                            false,
                            &existing,
                        ) && let Some(element) = self.components.get_mut(component).and_then(|info| element_at_mut(&mut info.view, &at))
                        {
                            element.graphics_keys.push(join);
                        }
                        continue;
                    }
                    if !self.undefer_heading(player.animation.keyframes, index) {
                        continue;
                    }
                    let Some(element) = self.components.get(component).and_then(|info| element_at(&info.view, &at)) else { continue };
                    let tag = element.tag.text.clone();
                    joins.push((at, Animation { heading: Some(index), ..player.animation.clone() }, tag, false));
                    continue;
                }
                Resolved::PartJoins(at) => {
                    if !self.undefer_heading(player.animation.keyframes, index) {
                        continue;
                    }
                    let Some(element) = self.components.get(component).and_then(|info| element_at(&info.view, &at)) else { continue };
                    let tag = element.tag.text.clone();
                    joins.push((at, Animation { heading: Some(index), ..player.animation.clone() }, tag, true));
                    continue;
                }
                // A recording reads the one block its root plays, the
                // element at the top of its view: a block an inner element
                // or an `animator` state plays keys no recording tag.
                Resolved::HostTag { index: host_index, declared } if player.at.len() == 1 => {
                    resolved_host.insert(pair);
                    self.check_host_tag_heading(component, host_index, declared, &player.animation, index);
                    continue;
                }
                Resolved::EngineTag { element_at, tag_path, declared } => {
                    resolved_host.insert(pair);
                    self.check_engine_tag_heading(component, &element_at, &tag_path, declared, &player.animation, index);
                    continue;
                }
                Resolved::HostTag { index: host_index, .. } => {
                    resolved_host.insert(pair);
                    let tag = self.components.get(component).and_then(|info| info.host_tags.get(host_index)).map_or(String::new(), |tag| tag.tag.text.clone());
                    let message = format!(
                        "`{quoted}` is a `{tag}` of recording `{name}`, keyed in `{block_name}`, which this `{}` plays: a recording reads only the block its root plays",
                        player.tag
                    );
                    let fix = format!("Key `{quoted}` in the block the root of `{name}` plays, and keep `{block_name}` for the elements beneath this `{}`.", player.tag);
                    (ids::RECORDING_ANIMATION, message, Remedy::written(Written::RecordingAnimationInner, fix))
                }
                Resolved::Refused => continue,
                Resolved::Run => {
                    let ways = [
                        format!("animate the paragraph itself by its `{}`", words::ID),
                        format!("make `{quoted}` a `{}` of its own beside the paragraph", words::TEXT),
                    ];
                    (
                        ids::RUN_PROPERTY,
                        format!("`{quoted}` is a run of a paragraph: a run has no box of its own to animate"),
                        Remedy::one_of(Written::HeadingRun, "", &ways, "."),
                    )
                }
                Resolved::Use(used) | Resolved::Row(used) | Resolved::Drawn(used) => {
                    let used_name = self.components.get(used).map_or(String::new(), |info| info.syntax.name.text.clone());
                    let what = match resolved {
                        Resolved::Use(_) => format!("is a use of `{used_name}`, whose look is its own"),
                        Resolved::Row(_) => format!("names every row of a `{}`, each a use of `{used_name}`", words::FOR),
                        _ => format!("is an element of `{used_name}`, used here"),
                    };
                    let message = format!("`{quoted}` {what}: `{block_name}` keys only elements this component draws");
                    let fix = format!("Play `{block_name}` inside `{used_name}`, with `{}=` on an element of its own view.", words::ANIMATION);
                    (ids::KEYFRAMES_HEADING_USE, message, Remedy::written(Written::HeadingUse, fix))
                }
                Resolved::Unknown => {
                    let said = format!("no element of `{name}`'s view has `{}={quoted}`, which `{block_name}` names", words::ID);
                    let view = self.components.get(component).and_then(|info| info.view_syntax);
                    let pick = self.pick(&id, |visit| {
                        if let Some(nodes) = view {
                            self.ids_in(nodes, visit);
                        }
                    });
                    let message = match pick {
                        Pick::Nothing => said,
                        Pick::One(near, _) => format!("{said}; `{near}` is spelled near it"),
                        Pick::Many(one, two, 2) => format!("{said}; `{one}` and `{two}` are each spelled near it"),
                        Pick::Many(one, two, count) => format!("{said}; `{one}`, `{two}` and {} more are each spelled near it", count.saturating_sub(2)),
                    };
                    let ways = [format!("name an `{}` an element of `{name}`'s view has", words::ID), format!("give the element meant `{}={quoted}`", words::ID)];
                    (ids::ID_UNKNOWN, message, Remedy::one_of(Written::HeadingUnknown, "", &ways, "."))
                }
                Resolved::Outside { holder, host_tag } => {
                    if host_tag {
                        resolved_host.insert(pair);
                    }
                    let message = format!(
                        "`{quoted}` is not this `{}` or beneath it: `{}=` plays `{block_name}` on an element that holds every element it names",
                        player.tag,
                        words::ANIMATION
                    );
                    let held = self.components.get(component).and_then(|info| element_at(&info.view, &holder));
                    let fix = match held {
                        Some(element) => {
                            let named = match &element.id {
                                Some(its) => format!("`{}` `{}{}{}`", element.tag.text, words::QUOTE, its.text, words::QUOTE),
                                None => format!("`{}`", element.tag.text),
                            };
                            Remedy::written(Written::HeadingOutside, format!("Move `{}=` to the {named} that holds this `{}` and `{quoted}`.", words::ANIMATION, player.tag))
                        }
                        None => ids::KEYFRAMES_HEADING_OUTSIDE.remedy(),
                    };
                    (ids::KEYFRAMES_HEADING_OUTSIDE, message, fix)
                }
            };
            self.meter.charge(message.len());
            self.raise(Raised { also, ..Raised::new(file, player.animation.span, kind, message, fix) });
        }
    }

    /// Whether `joined`, a heading's animation of the element at `at`,
    /// keys a property the element's own animation or a heading joined
    /// before it keys too: refused at `joined`'s player, with a note at
    /// each heading and at the element's own animation.
    fn overlaps(&mut self, component: usize, file: usize, at: &[Step], joined: &Animation) -> bool {
        let Some(element) = self.components.get(component).and_then(|info| element_at(&info.view, at)) else { return false };
        let id = element.id.as_ref().map_or(String::new(), |id| id.text.clone());
        let (own, joins) = if joined.exit {
            (element.exit_animation.clone(), element.exit_joins.clone())
        } else {
            (element.animation.clone(), element.joins.clone())
        };
        self.overlap_refused(file, &id, own.as_ref(), &joins, joined)
    }

    /// Whether `joined`, a heading's animation of the element or part of
    /// `id`, keys a property `own`, its own animation, or one of `joins`,
    /// the headings joined before it, keys too: refused as
    /// [`Self::overlaps`] says.
    pub(super) fn overlap_refused(&mut self, file: usize, id: &str, own: Option<&Animation>, joins: &[Animation], joined: &Animation) -> bool {
        let quoted = format!("{}{id}{}", words::QUOTE, words::QUOTE);
        let keys = self.keyed_by(joined);
        let Some((block, heading)) = self.heading_of(joined) else { return false };
        let named = |(file, at): (usize, Span)| Seen { file, at, note: format!("`{quoted}` is named here") };
        let mut found = None;
        let overlaps_key = |a: &str, b: &str| -> bool {
            a == b
                || words::longhands(a).is_some_and(|sides| sides.contains(&b))
                || words::longhands(b).is_some_and(|sides| sides.contains(&a))
        };
        if let Some(own) = own {
            let theirs = self.keyed_by(own);
            if let Some(property) = keys.iter().find(|property| theirs.iter().any(|other| overlaps_key(property, other))) { // unmetered: two blocks' properties, charged as they were checked
                let own_block = self.block_name(own);
                let message = format!("`{property}` of `{quoted}` is keyed twice: by its own animation `{own_block}` and by the heading in `{block}`");
                let fix = format!("Key `{property}` in one of the two blocks, `{own_block}` or `{block}`.");
                let also = vec![named(heading), Seen { file, at: own.span, note: "its own animation is here".to_owned() }];
                found = Some((message, fix, also));
            }
        }
        if found.is_none() {
            // The states of an `animator` key one element in turn, as its
            // layers mix them: two of them keying one property is what
            // they are for.
            let animated = |one: &Animation| one.state.is_some();
            for earlier in self.meter.each(joins).filter(|earlier| !(animated(earlier) && animated(joined))) {
                let theirs = self.keyed_by(earlier);
                let Some(property) = keys.iter().find(|property| theirs.iter().any(|other| overlaps_key(property, other))) else { continue }; // unmetered: as above
                let Some((first, before)) = self.heading_of(earlier) else { continue };
                let (message, fix) = if first == block {
                    (
                        format!("`{property}` of `{quoted}` is keyed twice because `{block}` is already played on this component"),
                        format!("Play `{block}` once on this component, or key `{property}` in a separate keyframes block."),
                    )
                } else {
                    (
                        format!("`{property}` of `{quoted}` is keyed twice: by the heading in `{first}` and by the heading in `{block}`"),
                        format!("Key `{property}` in one of the two blocks, `{first}` or `{block}`."),
                    )
                };
                let also = vec![named(before), named(heading)];
                found = Some((message, fix, also));
                break;
            }
        }
        let Some((message, fix, also)) = found else { return false };
        self.meter.charge(message.len());
        self.raise(Raised { also, ..Raised::new(file, joined.span, ids::KEYFRAMES_HEADING_OVERLAP, message, Remedy::written(Written::HeadingOverlap, fix)) });
        true
    }

    /// The properties `animation` keys, in the order its frames write
    /// them, and `visibility` last where its heading has a range, which
    /// keys it outside the range.
    pub(super) fn keyed_by(&self, animation: &Animation) -> Vec<String> {
        if let Some(h) = animation.heading {
            debug_assert!(
                !self.is_heading_deferred(animation.keyframes, h),
                "keyed_by read deferred heading ({}, {}) before undefer_heading",
                animation.keyframes,
                h
            );
        }
        let Some(block) = self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()) else { return Vec::new() };
        let mut keys: Vec<String> = Vec::new();
        for frame in self.meter.each(animation.keyed(block)) {
            for key in self.meter.each(&frame.keys) {
                if !keys.contains(&key.property) { // unmetered: a block's properties, each named once
                    keys.push(key.property.clone());
                }
            }
        }
        let ranged = animation.heading_of(block).is_some_and(crate::checked::HeadingDecl::ranged);
        if ranged && !keys.iter().any(|key| key == words::VISIBILITY) { // unmetered: as above
            keys.push(words::VISIBILITY.to_owned());
        }
        keys
    }

    /// The name of the block `animation` plays.
    pub(super) fn block_name(&self, animation: &Animation) -> String {
        self.keyframes.get(animation.keyframes).and_then(|info| info.checked.as_ref()).map_or(String::new(), |block| block.name.text.clone())
    }

    /// The block a heading's animation plays, by name, and the file and
    /// place of the heading's `id`.
    fn heading_of(&self, animation: &Animation) -> Option<(String, (usize, Span))> {
        let info = self.keyframes.get(animation.keyframes)?;
        let block = info.checked.as_ref()?;
        let heading = block.headings.get(animation.heading?)?;
        Some((block.name.text.clone(), (info.file, heading.id.span)))
    }

    /// What `id`, a heading of a block played at `player`, names in
    /// `component`'s view.
    fn resolved(&self, component: usize, player: &[Step], id: &str) -> Resolved {
        let Some(info) = self.components.get(component) else { return Resolved::Refused };
        match info.ids.get(id) {
            Some(IdPlace::Element { at }) if at.starts_with(player) && !at[player.len()..].iter().any(Step::is_boundary) => {
                Resolved::Joins(at.clone())
            }
            Some(IdPlace::Element { at }) => Resolved::Outside { holder: holder_of(&info.view, at, player), host_tag: false },
            Some(IdPlace::RowElement { owner, at }) => {
                if at.starts_with(player) && !at[player.len()..].iter().any(Step::is_boundary) {
                    Resolved::Joins(at.clone())
                } else {
                    let player_depth = player.iter().filter(|step| step.is_boundary()).count(); // unmetered: bounded by view depth
                    let target_depth = at.iter().filter(|step| step.is_boundary()).count(); // unmetered: bounded by view depth
                    let shared = at.iter().zip(player).take_while(|(one, two)| one == two).count(); // unmetered: bounded by view depth
                    let shared_depth = at[..shared].iter().filter(|step| step.is_boundary()).count(); // unmetered: bounded by view depth
                    if player_depth == target_depth && shared_depth == player_depth {
                        Resolved::Outside { holder: holder_of(&info.view, at, player), host_tag: false }
                    } else {
                        Resolved::Row(*owner)
                    }
                }
            }
            Some(IdPlace::HostTag { index, declared, at, .. }) if at.starts_with(player) => Resolved::HostTag { index: *index, declared: *declared },
            Some(IdPlace::HostTag { at, .. }) => Resolved::Outside { holder: holder_of(&info.view, at, player), host_tag: true },
            // A part of an `svg` drawing beneath the player joins that player's
            // clock whether played on the `svg`, an ancestor part, an outer
            // element, or the component's `animator`, respecting inline `for`
            // and slotted-use boundaries identically to elements.
            Some(IdPlace::Part { owner, at }) => {
                if at.strip_prefix(player).is_some_and(|rest| !rest.iter().any(Step::is_boundary)) {
                    Resolved::PartJoins(at.clone())
                } else if let Some(owner) = owner {
                    let player_depth = player.iter().filter(|step| step.is_boundary()).count(); // unmetered: bounded by view depth
                    let target_depth = at.iter().filter(|step| step.is_boundary()).count(); // unmetered: bounded by view depth
                    let shared = at.iter().zip(player).take_while(|(one, two)| one == two).count(); // unmetered: bounded by view depth
                    let shared_depth = at.iter().take(shared).filter(|step| step.is_boundary()).count(); // unmetered: bounded by view depth
                    if player_depth == target_depth && shared_depth == player_depth {
                        Resolved::Outside { holder: holder_of(&info.view, at, player), host_tag: false }
                    } else {
                        Resolved::Row(*owner)
                    }
                } else {
                    Resolved::Outside { holder: holder_of(&info.view, at, player), host_tag: false }
                }
            }
            Some(IdPlace::Run) => Resolved::Run,
            Some(IdPlace::Use(used)) => Resolved::Use(*used),
            Some(IdPlace::Row(used)) => Resolved::Row(*used),
            Some(IdPlace::Refused) => Resolved::Refused,
            Some(IdPlace::Tag { element_at, tag_path, declared, .. })
                if self.tags.get(*declared).is_some_and(super::tags::TagInfo::has_keyable) =>
            {
                if element_at.starts_with(player) && !element_at[player.len()..].iter().any(Step::is_boundary) {
                    Resolved::EngineTag {
                        element_at: element_at.clone(),
                        tag_path: tag_path.clone(),
                        declared: *declared,
                    }
                } else {
                    Resolved::Outside { holder: holder_of(&info.view, element_at, player), host_tag: false }
                }
            }
            Some(IdPlace::Tag { .. }) => Resolved::Unknown,
            None => self.drawn_by(component, id).map_or(Resolved::Unknown, Resolved::Drawn),
        }
    }

    /// The component, used in `component`'s view or beneath a use there,
    /// whose own view has an element of `id`.
    fn drawn_by(&self, component: usize, id: &str) -> Option<usize> {
        let mut seen = vec![component];
        let mut next = vec![component];
        while let Some(holder) = next.pop() {
            let Some(info) = self.components.get(holder) else { continue };
            let mut used = Vec::new();
            crate::emit::view_uses(self.meter, &info.view, &mut used);
            for used in self.meter.each(used) {
                if seen.contains(&used) { // unmetered: each component once
                    continue;
                }
                seen.push(used);
                if self.components.get(used).is_some_and(|info| info.ids.contains_key(id)) {
                    return Some(used);
                }
                next.push(used);
            }
        }
        None
    }
}

/// The nearest element of `view` that holds the elements at `at` and at
/// `player`: the steps they share, back to the last that ends at an
/// element.
fn holder_of(view: &[ViewNode], at: &[Step], player: &[Step]) -> Vec<Step> {
    let shared = at.iter().zip(player).take_while(|(one, two)| one == two).count(); // unmetered: two paths of a view, bounded by its depth
    let mut holder: Vec<Step> = at.iter().take(shared).copied().collect(); // unmetered: as above
    while !holder.is_empty() && element_at(view, &holder).is_none() {
        holder.pop();
    }
    holder
}

/// The element of `view` at the steps `at`, when one is there: a part of
/// a drawing among them, past the steps to its `svg`.
pub(super) fn element_at<'v>(view: &'v [ViewNode], at: &[Step]) -> Option<&'v ElementDecl> {
    let drawing = at.iter().position(|step| matches!(step, Step::Part(_))).unwrap_or(at.len()); // unmetered: a path of a view, bounded by its depth
    let (to_svg, in_drawing) = at.split_at(drawing);
    let (Step::Line(first), rest) = to_svg.split_first()? else { return None };
    let mut node = view.get(*first)?;
    for step in rest {
        // unmetered: a path of a view, bounded by its depth
        node = match (node, step) {
            (ViewNode::Element(held), Step::Line(line)) => held.children.get(*line)?,
            (ViewNode::If { then, .. }, Step::Then) => then,
            (ViewNode::If { otherwise: Some(otherwise), .. }, Step::Otherwise) => otherwise,
            (ViewNode::Match { cases, .. }, Step::Case(case)) => &cases.get(*case)?.shows,
            (ViewNode::Use(used), Step::SlotChild(line)) => used.children.get(*line)?,
            (ViewNode::Use(used), Step::NamedSlotChild(slot_idx, line)) => used.named_slots.get(*slot_idx)?.nodes.get(*line)?,
            (ViewNode::For(row), Step::ForBody(line)) if row.inline => row.body.get(*line)?,
            (ViewNode::For(row), Step::SlotChild(line)) if !row.inline => row.row.children.get(*line)?,
            (ViewNode::For(row), Step::NamedSlotChild(slot_idx, line)) if !row.inline => {
                row.row.named_slots.get(*slot_idx)?.nodes.get(*line)?
            }
            (ViewNode::Children { fallback, .. }, Step::FallbackChild(line)) => fallback.get(*line)?,
            _ => return None,
        };
    }
    let ViewNode::Element(held) = node else { return None };
    let mut found: &ElementDecl = held;
    for step in in_drawing {
        // unmetered: as above
        let Step::Part(index) = step else { return None };
        let parts = match (&found.svg, &found.part) {
            (Some(svg), _) => &svg.parts,
            (None, Some(drawn)) => &drawn.parts,
            (None, None) => return None,
        };
        found = parts.get(*index)?;
    }
    Some(found)
}

/// [`element_at`], to change.
pub(super) fn element_at_mut<'v>(view: &'v mut [ViewNode], at: &[Step]) -> Option<&'v mut ElementDecl> {
    let drawing = at.iter().position(|step| matches!(step, Step::Part(_))).unwrap_or(at.len()); // unmetered: a path of a view, bounded by its depth
    let (to_svg, in_drawing) = at.split_at(drawing);
    let (Step::Line(first), rest) = to_svg.split_first()? else { return None };
    let mut node = view.get_mut(*first)?;
    for step in rest {
        // unmetered: a path of a view, bounded by its depth
        node = match (node, step) {
            (ViewNode::Element(held), Step::Line(line)) => held.children.get_mut(*line)?,
            (ViewNode::If { then, .. }, Step::Then) => then,
            (ViewNode::If { otherwise: Some(otherwise), .. }, Step::Otherwise) => otherwise,
            (ViewNode::Match { cases, .. }, Step::Case(case)) => &mut cases.get_mut(*case)?.shows,
            (ViewNode::Use(used), Step::SlotChild(line)) => used.children.get_mut(*line)?,
            (ViewNode::Use(used), Step::NamedSlotChild(slot_idx, line)) => used.named_slots.get_mut(*slot_idx)?.nodes.get_mut(*line)?,
            (ViewNode::For(row), Step::ForBody(line)) => {
                if !row.inline {
                    return None;
                }
                row.body.get_mut(*line)?
            }
            (ViewNode::For(row), Step::SlotChild(line)) => {
                if row.inline {
                    return None;
                }
                row.row.children.get_mut(*line)?
            }
            (ViewNode::For(row), Step::NamedSlotChild(slot_idx, line)) => {
                if row.inline {
                    return None;
                }
                row.row.named_slots.get_mut(*slot_idx)?.nodes.get_mut(*line)?
            }
            (ViewNode::Children { fallback, .. }, Step::FallbackChild(line)) => fallback.get_mut(*line)?,
            _ => return None,
        };
    }
    let ViewNode::Element(held) = node else { return None };
    let mut found: &mut ElementDecl = held;
    for step in in_drawing {
        // unmetered: as above
        let Step::Part(index) = step else { return None };
        let parts = match (&mut found.svg, &mut found.part) {
            (Some(svg), _) => &mut svg.parts,
            (None, Some(drawn)) => &mut drawn.parts,
            (None, None) => return None,
        };
        found = parts.get_mut(*index)?;
    }
    Some(found)
}
