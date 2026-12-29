//! The steps of the components `move` rows present, and the elements each
//! step flies (transitions spec, lines 144 to 189), found from the checked
//! program alone: the emitter writes them ([`super::scene`]) and a warning
//! reads them ([`crate::warnings`]).
//!
//! **Steps.** A component a `move` row of the root's stack presents is
//! upper in one step over each component a row of the stack shows, itself
//! included, since any of them can be beneath it: in the order the rows
//! first show them, which is the order the page's rows list them. A step
//! serves both ways: forward the upper component arrives over the one
//! beneath, and back it leaves to show it again.
//!
//! **Pairs.** The elements of a step are the ids both components' views
//! name, each kept only where the spec lets it match: written in the
//! view itself, outside every side of an `if` (line 163) and every row of a
//! `for` (line 144), and not inside a component the view uses (line 189).
//! A use's own `id` pairs as a placement of its component. A text whose
//! words are not written out in the view, so may be empty as the view runs,
//! is not kept: a text flies scaled, and a text with no words has no box
//! to scale. Two ends pair only where they rest in the same `translate`,
//! `rotate` and `scale`, written out, and no animation of either keys one
//! (line 163, [`pose`]). A kept element inside another kept element of its component
//! rides its parent and flies with it (line 147), as the shared rule says
//! ([`FlightOwnership`]), across every step its component is in.
//!
//! **What a pair flies with.** Each copy's size mode and whether the lower
//! copy holds under the upper are the shared rules' answers
//! ([`flight_rules`]), read from the element's own attributes, the style
//! `class=` gives included. Each value is read as the emitter draws it
//! ([`AttributeDecl::held`]): the one value `disabled=` picks where it is
//! written out or not given, and where `disabled=` is worked out as the
//! view runs, the value and its `:disabled` part, either of which may
//! show. A value whose two differ is not plain, as one read as the view
//! runs is not. Nux has no opaque setting for a component, so a
//! use is an opaque placement; a box keeps what it draws inside itself
//! when it has no children or sets `overflow="hidden"`.
//!
//! **Its outline.** A pair's two copies share one outline in flight, its
//! corners running from the copy it leaves to the copy it lands on, when
//! the shared rule says so ([`flight_rules::shared_outline`]). A copy's
//! corners are its `border-radius` written in points; one written as a
//! percent, read from a value or worked out as the view runs is not plain,
//! so its pair keeps each copy's own corners. A use takes the corners of
//! its component's single root element (following single-use wrappers).
//!
//! **A box it cannot scale.** A text or an icon flies scaled, so one that
//! flies with a zero `width`, `height`, `max-width`, `max-height` or
//! `font-size` written on it or given by its style has no box to scale,
//! and the emitter refuses it (`move.zero_box`): where what it shows is 0
//! whatever `disabled=` is. A size that is 0 only while it is disabled is
//! not refused, as a size read from a value is not.
//!
//! **Carried.** A pair whose two ends are uses of one `transferable`
//! component with the same `id`, neither riding an element that flies, is
//! carried: one living instance flies from one use to the other ([`carry`],
//! the one place it is decided). The emitter writes one flight record for
//! it, named twice by a unit that transfers, and names its two uses in the
//! step's scene names ([`primer_plan::MoveStep::carried`]); the warning
//! `move.transfer_breaks` reads the same answer for every pair a marked
//! use is in ([`Moves::marked`]).

use std::collections::{BTreeMap, BTreeSet};

use nuxie_scene_compiler::flight_rules::{self, BoxPaint, CopyKind, OutlineCopy, PairCopy, SizeKind, SizeMode};
use nuxie_scene_compiler::page_composition::FlightOwnership;

use crate::check::meter::Meter;
use crate::checked::{AttributeDecl, AttributeFrom, Checked, ComponentId, Content, ElementDecl, ExprKind, Part, Presentation, Shown, UseDecl, ViewNode};
use crate::words;

/// Compiled per-element/per-use metadata emitted into [`primer_plan::SharedElementRow`]
/// so `nux-scene-driver` can pair dynamic `shared-element=` keys at runtime
/// using the exact same `nuxie_scene_compiler::flight_rules`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SharedMeta {
    pub(crate) size_mode: primer_plan::FlightSizeMode,
    pub(crate) solid: bool,
    pub(crate) plain_corners: Option<[f32; 4]>,
    pub(crate) rest_pose: Option<[[f32; 2]; 3]>,
    pub(crate) transferable: Option<ComponentId>,
}

/// Returns the static non-empty key string if `shared_element` is a literal
/// string expression, or `None` if empty or dynamic.
pub(crate) fn static_shared_key(shown: &Shown) -> Option<&str> {
    match shown {
        Shown::Fixed(expr) => match &expr.kind {
            ExprKind::Text(s) if !s.is_empty() => Some(s.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `shown` is a dynamic (non-literal) expression that requires a
/// runtime `BindingRow`.
pub(crate) fn is_dynamic_shared_key(shown: &Shown) -> bool {
    !matches!(shown, Shown::Fixed(expr) if matches!(expr.kind, ExprKind::Text(_)))
}

/// Computes `SharedMeta` for a layout element declaring `shared-element=`.
pub(crate) fn element_shared_meta(meter: &Meter, program: &Checked, element: &ElementDecl) -> SharedMeta {
    let named = element_named(meter, program, element, "", None);
    let size_mode = match SizeMode::of(named.size) {
        SizeMode::Scale => primer_plan::FlightSizeMode::Scale,
        SizeMode::LayOut => primer_plan::FlightSizeMode::Layout,
    };
    let solid = flight_rules::solid(&named.copy);
    let plain_corners = flight_rules::outline(&named.outline());
    let rest_pose = pose(meter, program, Thing::Element(element)).map(|[(tx, ty), (rx, ry), (sx, sy)]| {
        [[tx as f32, ty as f32], [rx as f32, ry as f32], [sx as f32, sy as f32]]
    });
    SharedMeta {
        size_mode,
        solid,
        plain_corners,
        rest_pose,
        transferable: None,
    }
}

/// Computes `SharedMeta` for a component `use` declaring `shared-element=`.
pub(crate) fn use_shared_meta(
    meter: &Meter,
    program: &Checked,
    owner: ComponentId,
    used: &UseDecl,
    placed: bool,
) -> SharedMeta {
    let named = use_named(meter, program, owner, used, "", None, &|_, _| placed);
    let size_mode = match SizeMode::of(named.size) {
        SizeMode::Scale => primer_plan::FlightSizeMode::Scale,
        SizeMode::LayOut => primer_plan::FlightSizeMode::Layout,
    };
    let solid = flight_rules::solid(&named.copy);
    let plain_corners = flight_rules::outline(&named.outline());
    let rest_pose = use_pose(meter, program, owner, used, &|_, _| placed).map(|[(tx, ty), (rx, ry), (sx, sy)]| {
        [[tx as f32, ty as f32], [rx as f32, ry as f32], [sx as f32, sy as f32]]
    });
    let transferable = program
        .components
        .get(used.component.0)
        .filter(|decl| decl.transferable.is_some())
        .map(|_| used.component);
    SharedMeta {
        size_mode,
        solid,
        plain_corners,
        rest_pose,
        transferable,
    }
}

/// Whether `component` (or any component it transitively uses) declares any
/// `shared-element=` (static or dynamic) or `animation-timeline="-primer-presentation"`.
pub(crate) fn has_custom_motion(program: &Checked, component: ComponentId, meter: &Meter) -> bool {
    let mut visited = BTreeSet::new();
    let mut stack = vec![component];
    while let Some(comp) = stack.pop() { // unmetered: each component visited at most once, charged below
        if !visited.insert(comp) {
            continue;
        }
        meter.charge(1);
        let Some(decl) = program.components.get(comp.0) else { continue };
        if view_has_custom_motion(meter, &decl.view, &mut stack) {
            return true;
        }
    }
    false
}

/// Whether `component` (or any component it transitively uses) declares any
/// `animation-timeline="-primer-presentation-cover"` animation.
pub(crate) fn has_presentation_cover_motion(program: &Checked, component: ComponentId, meter: &Meter) -> bool {
    let mut visited = BTreeSet::new();
    let mut stack = vec![component];
    while let Some(comp) = stack.pop() { // unmetered: each component visited at most once, charged below
        if !visited.insert(comp) {
            continue;
        }
        meter.charge(1);
        let Some(decl) = program.components.get(comp.0) else { continue };
        if view_has_presentation_cover_motion(meter, &decl.view, &mut stack) {
            return true;
        }
    }
    false
}

fn view_has_presentation_cover_motion(meter: &Meter, nodes: &[ViewNode], stack: &mut Vec<ComponentId>) -> bool {
    for node in meter.each(nodes) {
        match node {
            ViewNode::Element(el) => {
                if el
                    .animation
                    .as_ref()
                    .and_then(|a| a.follow.as_ref())
                    .is_some_and(|f| f.axis == crate::checked::FollowAxis::PresentationCover)
                {
                    return true;
                }
                if let Some(svg) = &el.svg
                    && parts_have_follow_axis(meter, &svg.parts, crate::checked::FollowAxis::PresentationCover)
                {
                    return true;
                }
                if view_has_presentation_cover_motion(meter, &el.children, stack) {
                    return true;
                }
            }
            ViewNode::Use(used) => {
                stack.push(used.component);
                if view_has_presentation_cover_motion(meter, &used.children, stack) {
                    return true;
                }
                for slot_fill in meter.each(&used.named_slots) {
                    if view_has_presentation_cover_motion(meter, &slot_fill.nodes, stack) {
                        return true;
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                if view_has_presentation_cover_motion(meter, core::slice::from_ref(then.as_ref()), stack) {
                    return true;
                }
                if let Some(other) = otherwise
                    && view_has_presentation_cover_motion(meter, core::slice::from_ref(other.as_ref()), stack)
                {
                    return true;
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    if view_has_presentation_cover_motion(meter, core::slice::from_ref(&case.shows), stack) {
                        return true;
                    }
                }
            }
            ViewNode::For(rows) => {
                if rows.inline {
                    if view_has_presentation_cover_motion(meter, &rows.body, stack) {
                        return true;
                    }
                } else {
                    stack.push(rows.row.component);
                    if view_has_presentation_cover_motion(meter, &rows.row.children, stack) {
                        return true;
                    }
                    for slot_fill in meter.each(&rows.row.named_slots) {
                        if view_has_presentation_cover_motion(meter, &slot_fill.nodes, stack) {
                            return true;
                        }
                    }
                }
            }
            ViewNode::Children { fallback, .. } => {
                if view_has_presentation_cover_motion(meter, fallback, stack) {
                    return true;
                }
            }
        }
    }
    false
}

fn parts_have_follow_axis(meter: &Meter, parts: &[ElementDecl], axis: crate::checked::FollowAxis) -> bool {
    for part in meter.each(parts) {
        if part
            .animation
            .as_ref()
            .and_then(|a| a.follow.as_ref())
            .is_some_and(|f| f.axis == axis)
        {
            return true;
        }
        if let Some(drawn) = &part.part
            && parts_have_follow_axis(meter, &drawn.parts, axis)
        {
            return true;
        }
    }
    false
}

fn view_has_custom_motion(meter: &Meter, nodes: &[ViewNode], stack: &mut Vec<ComponentId>) -> bool {
    for node in meter.each(nodes) {
        match node {
            ViewNode::Element(el) => {
                if el.shared_element.is_some() {
                    return true;
                }
                if el
                    .animation
                    .as_ref()
                    .and_then(|a| a.follow.as_ref())
                    .is_some_and(|f| f.axis == crate::checked::FollowAxis::Presentation)
                {
                    return true;
                }
                if let Some(svg) = &el.svg
                    && parts_have_follow_axis(meter, &svg.parts, crate::checked::FollowAxis::Presentation)
                {
                    return true;
                }
                if view_has_custom_motion(meter, &el.children, stack) {
                    return true;
                }
            }
            ViewNode::Use(used) => {
                if used.shared_element.is_some() {
                    return true;
                }
                stack.push(used.component);
                if view_has_custom_motion(meter, &used.children, stack) {
                    return true;
                }
                for slot_fill in meter.each(&used.named_slots) {
                    if view_has_custom_motion(meter, &slot_fill.nodes, stack) {
                        return true;
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                if view_has_custom_motion(meter, core::slice::from_ref(then.as_ref()), stack) {
                    return true;
                }
                if let Some(other) = otherwise
                    && view_has_custom_motion(meter, core::slice::from_ref(other.as_ref()), stack)
                {
                    return true;
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    if view_has_custom_motion(meter, core::slice::from_ref(&case.shows), stack) {
                        return true;
                    }
                }
            }
            ViewNode::For(rows) => {
                if rows.inline {
                    if view_has_custom_motion(meter, &rows.body, stack) {
                        return true;
                    }
                } else {
                    if rows.row.shared_element.is_some() {
                        return true;
                    }
                    stack.push(rows.row.component);
                    if view_has_custom_motion(meter, &rows.row.children, stack) {
                        return true;
                    }
                    for slot_fill in meter.each(&rows.row.named_slots) {
                        if view_has_custom_motion(meter, &slot_fill.nodes, stack) {
                            return true;
                        }
                    }
                }
            }
            ViewNode::Children { fallback, .. } => {
                if view_has_custom_motion(meter, fallback, stack) {
                    return true;
                }
            }
        }
    }
    false
}

/// Every component a `custom` row presents, once each, in the order the rows
/// first name them, with its steps.
pub(crate) struct Moves<'p> {
    pub(crate) upper: Vec<Upper<'p>>,
    /// Each component's elements that fly in any step, as upper or beneath,
    /// in the order of its view: an element's flight key is its place here,
    /// counted from 1.
    pub(crate) keyed: BTreeMap<ComponentId, Vec<&'p str>>,
    /// Each text or icon that flies with a zero size written, in the order
    /// of the components and their views.
    pub(crate) zero: Vec<ZeroBox<'p>>,
    /// Each end of a matched pair that is a use of a `transferable`
    /// component, riders included, with what [`carry`] says of its pair.
    pub(crate) marked: Vec<Marked<'p>>,
}

/// One end of a matched pair that is a use of a `transferable` component.
pub(crate) struct Marked<'p> {
    /// The marked component it uses.
    pub(crate) component: ComponentId,
    /// The `id` the two ends share.
    pub(crate) id: &'p str,
    /// The component whose view holds the other end, and what the other
    /// end is there.
    pub(crate) other_page: ComponentId,
    pub(crate) other: Thing<'p>,
    /// Whether the pair is carried, and why not.
    pub(crate) carry: Carry<'p>,
}

/// What an element with an `id` is: an element written in the view, or a
/// use of a component.
#[derive(Clone, Copy)]
pub(crate) enum Thing<'p> {
    Element(&'p ElementDecl),
    Use(&'p UseDecl),
}

/// Whether one living instance flies a pair, as [`carry`] decides it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Carry<'p> {
    /// Both ends are uses of one `transferable` component with the same
    /// `id`, neither riding an element that flies: one living instance is
    /// carried from one to the other.
    Carried,
    /// Two copies fly: neither end is a use of a `transferable` component.
    Unmarked,
    /// Two copies fly: one end is a use of a `transferable` component and
    /// the other is something else, an element or a use of another
    /// component.
    OtherThing,
    /// Two copies fly: both ends are uses of one `transferable` component,
    /// and one rides the element with this `id`, which flies as two copies.
    Rides(&'p str),
}

/// A text or an icon that flies scaled with a size of 0 written.
pub(crate) struct ZeroBox<'p> {
    pub(crate) component: ComponentId,
    pub(crate) id: &'p str,
    pub(crate) size: Zero<'p>,
}

/// A component a `move` row presents, and its steps, one over each
/// component that can be beneath it, in the page's order.
pub(crate) struct Upper<'p> {
    pub(crate) component: ComponentId,
    pub(crate) steps: Vec<Over<'p>>,
}

/// One step: the component beneath, and the elements the two fly, in the
/// order of the upper component's view.
pub(crate) struct Over<'p> {
    pub(crate) beneath: ComponentId,
    pub(crate) pairs: Vec<Pair<'p>>,
}

/// One element both components name, flying from one to the other.
pub(crate) struct Pair<'p> {
    pub(crate) id: &'p str,
    /// How the copy beneath and the upper copy take their sizes in flight.
    pub(crate) lower: SizeMode,
    pub(crate) upper: SizeMode,
    /// Whether the copy beneath holds at full strength under the upper
    /// one; otherwise the two crossfade.
    pub(crate) holds: bool,
    /// The corners of the one outline the two copies share forward, the
    /// copy beneath's and then the upper copy's, when they share one; back
    /// it runs the other way.
    pub(crate) outline: Option<[[f32; 4]; 2]>,
    /// Static `filter: blur(...)` radii (in points) for `[beneath, upper]`
    /// when both ends are static and differ; `None` when equal, zero, or bound.
    pub(crate) filter_blur: Option<[f32; 2]>,
    /// Static `backdrop-filter: blur(...)` radii (in points) for `[beneath, upper]`
    /// when both ends are static and differ; `None` when equal, zero, or bound.
    pub(crate) backdrop_blur: Option<[f32; 2]>,
    /// When the pair is carried ([`carry`]): the use beneath and the upper
    /// use, one living instance flying from one to the other.
    pub(crate) carried: Option<[&'p UseDecl; 2]>,
}

impl Moves<'_> {
    /// Whether any row of the stack says `move`.
    pub(crate) fn any(&self) -> bool {
        !self.upper.is_empty()
    }

    /// The flight key of the element `id` of `component`, when it flies.
    pub(crate) fn key(&self, component: ComponentId, id: &str) -> Option<u32> {
        let keyed = self.keyed.get(&component)?;
        let at = keyed.iter().position(|one| *one == id)?; // unmetered: charged as the keys were found
        u32::try_from(at).ok()?.checked_add(1)
    }
}

/// One element of a view that has an `id`, as a pair reads it.
struct Named<'p> {
    id: &'p str,
    /// The element or use it is.
    thing: Thing<'p>,
    /// The nearest element around it, in its own view, that has an `id`.
    parent: Option<&'p str>,
    /// Whether it can fly at all.
    flies: bool,
    size: SizeKind,
    copy: PairCopy<'p>,
    /// Its four corners in points, when its radius is plain.
    radii: Option<[f32; 4]>,
    /// Its static `filter` blur radius in points, when plain and unkeyed.
    filter_blur: Option<f32>,
    /// Its static `backdrop-filter` blur radius in points, when plain and unkeyed.
    backdrop_blur: Option<f32>,
    /// A size of 0 written on a text or an icon, and where its 0 is.
    zero: Option<Zero<'p>>,
}

impl<'p> Named<'p> {
    /// The `transferable` component it uses, when it is a use of one.
    fn marked(&self, program: &'p Checked) -> Option<ComponentId> {
        let Thing::Use(used) = self.thing else { return None };
        program.components.get(used.component.0).filter(|decl| decl.transferable.is_some()).map(|_| used.component)
    }

    /// The copy as the outline rule reads it.
    fn outline(&self) -> OutlineCopy {
        OutlineCopy { size_mode: SizeMode::of(self.size), plain: self.radii.is_some(), radii: self.radii.unwrap_or([0.0; 4]) }
    }
}

/// The steps of every component a `move` row of the root's stack presents,
/// assuming every component use is placed (product compile).
pub(crate) fn of<'p>(program: &'p Checked, meter: &Meter) -> Moves<'p> {
    of_with(program, meter, |_, _| true)
}

/// The steps of every component a `move` row of the root's stack presents,
/// querying `use_placed(owner, used)` to decide whether a component use is
/// placed directly into its parent (`Shape::Css`, reading its single root
/// element's plain corner radii) or stays an unplaced `NestedArtboard` host
/// (`Shape::Placement`, keeping `[0.0; 4]` host outline radii).
pub(crate) fn of_with<'p>(
    program: &'p Checked,
    meter: &Meter,
    use_placed: impl Fn(ComponentId, &UseDecl) -> bool,
) -> Moves<'p> {
    let Some(router) = program.components.get(program.root.0).and_then(|root| root.router.as_ref()) else {
        return Moves { upper: Vec::new(), keyed: BTreeMap::new(), zero: Vec::new(), marked: Vec::new() };
    };
    let mut shown: Vec<ComponentId> = Vec::new();
    let mut moved: Vec<ComponentId> = Vec::new();
    for route in meter.each(&router.routes) {
        meter.charge(shown.len().saturating_add(moved.len()));
        if !shown.contains(&route.component) { // unmetered: charged above
            shown.push(route.component);
        }
        if route.presentation == Presentation::Custom && !moved.contains(&route.component) { // unmetered: charged above
            moved.push(route.component);
        }
    }
    if moved.is_empty() {
        return Moves { upper: Vec::new(), keyed: BTreeMap::new(), zero: Vec::new(), marked: Vec::new() };
    }
    // Each component's named elements, once each.
    let mut named: BTreeMap<ComponentId, Vec<Named<'p>>> = BTreeMap::new();
    for component in meter.each(&shown) {
        let Some(decl) = program.components.get(component.0) else { continue };
        let mut found = Vec::new();
        walk(meter, program, *component, &decl.view, None, &use_placed, &mut found);
        named.insert(*component, found);
    }
    let found = |component: &ComponentId, id: &str| named.get(component).and_then(|all| all.iter().find(|one| one.id == id)); // unmetered: charged where it is called
    // Every match the spec allows, before any rides its parent.
    let mut matched: Vec<(ComponentId, ComponentId, &'p str)> = Vec::new();
    for upper in meter.each(&moved) {
        for beneath in meter.each(&shown) {
            let Some(own) = named.get(upper) else { continue };
            for one in meter.each(own) {
                meter.charge(named.get(beneath).map_or(0, Vec::len));
                if one.flies
                    && found(beneath, one.id).is_some_and(|other| {
                        other.flies
                            && (one.marked(program).is_some() && one.marked(program) == other.marked(program)
                                || rests_alike(meter, program, *upper, one.thing, *beneath, other.thing, &use_placed))
                    })
                {
                    matched.push((*upper, *beneath, one.id));
                }
            }
        }
    }
    meter.charge(matched.len().saturating_mul(2));
    let ownership = FlightOwnership::new(matched.iter().flat_map(|(upper, beneath, id)| [(*upper, *id), (*beneath, *id)])); // unmetered: charged above
    let parent = |component: &ComponentId, id: &&'p str| {
        meter.charge(named.get(component).map_or(0, Vec::len));
        found(component, id).and_then(|one| one.parent)
    };
    let mut steps: BTreeMap<(ComponentId, ComponentId), Vec<Pair<'p>>> = BTreeMap::new();
    let mut flying: BTreeMap<ComponentId, BTreeSet<&'p str>> = BTreeMap::new();
    let mut marked = Vec::new();
    for (upper, beneath, id) in meter.each(&matched) {
        let (Some(top), Some(low)) = (found(upper, id), found(beneath, id)) else { continue };
        // What carries the pair, riders included, for every end that is a
        // use of a marked component.
        let rides = ownership.riding_parent(upper, id, |element| parent(upper, element)).or_else(|| ownership.riding_parent(beneath, id, |element| parent(beneath, element)));
        let carried = carry(program, top, low, rides);
        for (end, other, other_page) in [(top, low, beneath), (low, top, upper)] { // unmetered: both ends
            if let Some(component) = end.marked(program) {
                marked.push(Marked { component, id, other_page: *other_page, other: other.thing, carry: carried });
            }
        }
        if !ownership.flies((upper, id), (beneath, id), parent) {
            continue;
        }
        let both = match (carried, low.thing, top.thing) {
            (Carry::Carried, Thing::Use(lower), Thing::Use(higher)) => Some([lower, higher]),
            _ => None,
        };
        let outline = if both.is_some() { None } else { flight_rules::shared_outline(&low.outline(), &top.outline()) };
        let blur_pair = |low_b: Option<f32>, top_b: Option<f32>| -> Option<[f32; 2]> {
            let (low_b, top_b) = (low_b?, top_b?);
            ((low_b - top_b).abs() > 1e-4 && (low_b > 0.0 || top_b > 0.0)).then_some([low_b, top_b])
        };
        let filter_blur = if both.is_some() { None } else { blur_pair(low.filter_blur, top.filter_blur) };
        let backdrop_blur = if both.is_some() { None } else { blur_pair(low.backdrop_blur, top.backdrop_blur) };
        let pair = Pair {
            id,
            lower: SizeMode::of(low.size),
            upper: SizeMode::of(top.size),
            holds: flight_rules::holds(&low.copy, &top.copy),
            outline,
            filter_blur,
            backdrop_blur,
            carried: both,
        };
        steps.entry((*upper, *beneath)).or_default().push(pair);
        flying.entry(*upper).or_default().insert(id);
        flying.entry(*beneath).or_default().insert(id);
    }
    let mut upper = Vec::new();
    for component in meter.each(&moved) {
        let mut over = Vec::new();
        for beneath in meter.each(&shown) {
            over.push(Over { beneath: *beneath, pairs: steps.remove(&(*component, *beneath)).unwrap_or_default() });
        }
        upper.push(Upper { component: *component, steps: over });
    }
    // Each component's flying elements, in the order of its view.
    let mut keyed = BTreeMap::new();
    for (component, ids) in meter.each(flying) {
        let Some(all) = named.get(&component) else { continue };
        let ordered: Vec<&'p str> = meter.each(all).map(|one| one.id).filter(|id| ids.contains(id)).collect();
        keyed.insert(component, ordered);
    }
    // Each text or icon that flies with a size of 0.
    let mut zero = Vec::new();
    for component in meter.each(&shown) {
        let (Some(all), Some(ids)) = (named.get(component), keyed.get(component)) else { continue };
        for one in meter.each(all) {
            meter.charge(ids.len());
            if let Some(found) = one.zero
                && ids.contains(&one.id) // unmetered: charged above
            {
                zero.push(ZeroBox { component: *component, id: one.id, size: found });
            }
        }
    }
    Moves { upper, keyed, zero, marked }
}

/// Whether the pair of `upper`, the element the upper component names, and
/// `beneath`, the one the component beneath names with the same `id`, is
/// carried as one living instance on its step: the one place it is
/// decided, which the flight records ([`super::scene`]) and the warning
/// `move.transfer_breaks` read. It is when both are uses of one
/// `transferable` component and neither rides an element that flies as two
/// copies (`rides`, the element either end rides, as [`FlightOwnership`]
/// finds it). Uses never hold an element of their own here, so a carried
/// use's view travels inside it.
fn carry<'p>(program: &'p Checked, upper: &Named<'p>, beneath: &Named<'p>, rides: Option<&'p str>) -> Carry<'p> {
    match (upper.marked(program), beneath.marked(program)) {
        (None, None) => Carry::Unmarked,
        (Some(top), Some(low)) if top == low => match rides {
            Some(parent) => Carry::Rides(parent),
            None => Carry::Carried,
        },
        _ => Carry::OtherThing,
    }
}

/// Whether two ends of a match have known static resting poses so they may pair
/// (`FlightTable` interpolates differing scale, rotation, and translation cleanly).
fn rests_alike(
    meter: &Meter,
    program: &Checked,
    one_owner: ComponentId,
    one: Thing<'_>,
    other_owner: ComponentId,
    other: Thing<'_>,
    use_placed: &impl Fn(ComponentId, &UseDecl) -> bool,
) -> bool {
    pose_of(meter, program, one_owner, one, use_placed).is_some()
        && pose_of(meter, program, other_owner, other, use_placed).is_some()
}

fn pose_of(
    meter: &Meter,
    program: &Checked,
    owner: ComponentId,
    thing: Thing<'_>,
    use_placed: &impl Fn(ComponentId, &UseDecl) -> bool,
) -> Option<[(f64, f64); 3]> {
    match thing {
        Thing::Element(element) => pose(meter, program, Thing::Element(element)),
        Thing::Use(used) => use_pose(meter, program, owner, used, use_placed),
    }
}

/// The resting pose of a component use: an unplaced `NestedArtboard` host
/// (`Shape::Placement`) rests unmoved; a placed use (`Shape::Css`) walks
/// single-use wrappers (with cycle protection) and reads the single root
/// element's static resting pose (`None` if multi-root, conditional, cyclic,
/// animated, or dynamic).
fn use_pose<'p>(
    meter: &Meter,
    program: &'p Checked,
    mut owner: ComponentId,
    mut used: &'p UseDecl,
    use_placed: &impl Fn(ComponentId, &UseDecl) -> bool,
) -> Option<[(f64, f64); 3]> {
    let mut visited: Vec<ComponentId> = Vec::new();
    loop {
        if !meter.charge(visited.len().saturating_add(1)) {
            return None;
        }
        if !use_placed(owner, used) {
            return Some([(0.0, 0.0), (0.0, 0.0), (1.0, 1.0)]);
        }
        let current = used.component;
        if visited.contains(&current) {
            return None;
        }
        visited.push(current);
        let decl = program.components.get(current.0)?;
        let [only] = decl.view.as_slice() else {
            return None;
        };
        match only {
            ViewNode::Element(element) => return pose(meter, program, Thing::Element(element)),
            ViewNode::Use(inner) => {
                owner = current;
                used = inner;
            }
            ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => return None,
        }
    }
}

/// The slide, turn and scale `thing` rests in, each as two numbers
/// (a turn and 0), as the scene writes them: written out on the element or
/// by its style, else none. `None` where its animation keys one, or a value
/// is chosen or worked out as the view runs ([`plain`]).
fn pose(meter: &Meter, program: &Checked, thing: Thing<'_>) -> Option<[(f64, f64); 3]> {
    let Thing::Element(element) = thing else { return Some([(0.0, 0.0), (0.0, 0.0), (1.0, 1.0)]) };
    let mut pose = [(0.0, 0.0), (0.0, 0.0), (1.0, 1.0)];
    for (name, rest) in meter.each([words::TRANSLATE, words::ROTATE, words::SCALE].into_iter().zip(pose.iter_mut())) {
        if super::look::has(meter, element, &program.keyframes, name).keyed {
            return None;
        }
        let Some(given) = meter.each(&element.attributes).filter(|attribute| attribute.name.text == name).last() else { continue };
        *rest = plain(element, given, |value| match value {
            Shown::Fixed(expr) => match &expr.kind {
                ExprKind::Number(n) => {
                    if name == words::SCALE {
                        Some((*n, *n))
                    } else {
                        Some((*n, 0.0))
                    }
                }
                ExprKind::Text(text) => {
                    let mut parts = text.split_whitespace().map(|part| part.parse::<f64>().ok());
                    let first = parts.next()??;
                    match parts.next() {
                        Some(second) => Some((first, second?)),
                        None if name == words::SCALE => Some((first, first)),
                        None => Some((first, 0.0)),
                    }
                }
                _ => None,
            },
            _ => None,
        })?;
    }
    Some(pose)
}

/// Each element of `view` with an `id` that a pair may read, in the view's
/// order, `parent` the nearest one around them: the elements and uses
/// written in the view itself. A side of an `if` and a row of a `for` are
/// left out with everything in them, and a use's own view is its
/// component's.
fn walk<'p>(
    meter: &Meter,
    program: &'p Checked,
    owner: ComponentId,
    view: &'p [ViewNode],
    parent: Option<&'p str>,
    use_placed: &impl Fn(ComponentId, &UseDecl) -> bool,
    found: &mut Vec<Named<'p>>,
) {
    for node in meter.each(view) {
        match node {
            ViewNode::Element(element) => {
                if element.run {
                    continue;
                }
                let id = element.shared_element.as_ref().and_then(static_shared_key);
                if let Some(id) = id {
                    found.push(element_named(meter, program, element, id, parent));
                }
                walk(meter, program, owner, &element.children, id.or(parent), use_placed, found);
            }
            ViewNode::Use(used) => {
                if let Some(id) = used.shared_element.as_ref().and_then(static_shared_key) {
                    found.push(use_named(meter, program, owner, used, id, parent, use_placed));
                }
            }
            ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => {}
        }
    }
}

/// The plain corner radii for a component use: an unplaced `NestedArtboard`
/// host (`Shape::Placement`) keeps `[0.0; 4]` so host outline tracks preserve
/// their `0 -> target` behavior; a placed use (`Shape::Css`) walks any
/// single-use wrapper chain (with cycle protection) and reads the single root
/// element's plain radii (`None` if empty, multi-root, branch/list/slot,
/// cyclic, or non-plain radius).
fn use_radii<'p>(
    meter: &Meter,
    program: &'p Checked,
    mut owner: ComponentId,
    mut used: &'p UseDecl,
    use_placed: &impl Fn(ComponentId, &UseDecl) -> bool,
) -> Option<[f32; 4]> {
    let mut visited: Vec<ComponentId> = Vec::new();
    loop {
        if !meter.charge(visited.len().saturating_add(1)) {
            return None;
        }
        if !use_placed(owner, used) {
            return Some([0.0; 4]);
        }
        let current = used.component;
        if visited.contains(&current) {
            return None;
        }
        visited.push(current);
        let decl = program.components.get(current.0)?;
        let [only] = decl.view.as_slice() else {
            return None;
        };
        match only {
            ViewNode::Element(element) => return radii(meter, element),
            ViewNode::Use(inner) => {
                owner = current;
                used = inner;
            }
            ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => return None,
        }
    }
}

/// The static `(filter_blur, backdrop_blur)` radii for a component use:
/// an unplaced `NestedArtboard` host keeps `(Some(0.0), Some(0.0))`; a
/// placed use walks single-use wrappers to the single root element.
fn use_blurs<'p>(
    meter: &Meter,
    program: &'p Checked,
    mut owner: ComponentId,
    mut used: &'p UseDecl,
    use_placed: &impl Fn(ComponentId, &UseDecl) -> bool,
) -> (Option<f32>, Option<f32>) {
    let mut visited: Vec<ComponentId> = Vec::new();
    loop {
        if !meter.charge(visited.len().saturating_add(1)) {
            return (None, None);
        }
        if !use_placed(owner, used) {
            return (Some(0.0), Some(0.0));
        }
        let current = used.component;
        if visited.contains(&current) {
            return (None, None);
        }
        visited.push(current);
        let Some(decl) = program.components.get(current.0) else {
            return (None, None);
        };
        let [only] = decl.view.as_slice() else {
            return (None, None);
        };
        match only {
            ViewNode::Element(element) => return blurs(meter, program, element),
            ViewNode::Use(inner) => {
                owner = current;
                used = inner;
            }
            ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => return (None, None),
        }
    }
}

/// A use, as a pair reads it: an opaque placement of its component, laid
/// out as it flies, carrying the plain corner radii of its single root
/// element when placed (or `[0.0; 4]` when unplaced as a `NestedArtboard`).
fn use_named<'p>(
    meter: &Meter,
    program: &'p Checked,
    owner: ComponentId,
    used: &'p UseDecl,
    id: &'p str,
    parent: Option<&'p str>,
    use_placed: &impl Fn(ComponentId, &UseDecl) -> bool,
) -> Named<'p> {
    let copy = PairCopy { opacity: None, opacity_bound: false, kind: CopyKind::Placement { opaque: true } };
    let radii = use_radii(meter, program, owner, used, use_placed);
    let (filter_blur, backdrop_blur) = use_blurs(meter, program, owner, used, use_placed);
    Named { id, thing: Thing::Use(used), parent, flies: true, size: SizeKind::Other, copy, radii, filter_blur, backdrop_blur, zero: None }
}

/// An element, as a pair reads it.
fn element_named<'p>(meter: &Meter, program: &'p Checked, element: &'p ElementDecl, id: &'p str, parent: Option<&'p str>) -> Named<'p> {
    let tag = element.tag.text.as_str();
    let (flies, size, kind) = match tag {
        words::TEXT => (written_words(meter, element), SizeKind::Text, CopyKind::Other),
        words::SYMBOL => (true, SizeKind::Icon, CopyKind::Other),
        words::SVG => (true, if element.svg.as_ref().is_some_and(|svg| svg.responsive) { SizeKind::Other } else { SizeKind::Icon }, CopyKind::Other),
        words::IMAGE | words::VIDEO | crate::library::CANVAS | crate::library::SCENE3D | words::INPUT | words::TOGGLE | words::SLIDER | words::SELECT | words::OPTION | words::PROGRESS => (true, SizeKind::Other, CopyKind::Other),
        // A box with words of its own is no box to the rule.
        _ if element.content.is_some() => (true, SizeKind::Other, CopyKind::Other),
        _ => (true, SizeKind::Other, CopyKind::Box(paint(meter, program, element))),
    };
    // A Nux look has no `opacity`: every element is at full strength.
    let radii = radii(meter, element);
    let (filter_blur, backdrop_blur) = blurs(meter, program, element);
    let zero = if size == SizeKind::Other { None } else { zero_size(meter, element) };
    Named { id, thing: Thing::Element(element), parent, flies, size, copy: PairCopy { opacity: None, opacity_bound: false, kind }, radii, filter_blur, backdrop_blur, zero }
}

/// The sizes a box that scales cannot have at 0: its own four, and the
/// text size that gives a text its box.
const SIZES: [&str; 5] = ["width", "height", "max-width", "max-height", words::FONT_SIZE];

/// A size of 0 a text or an icon shows.
#[derive(Clone, Copy)]
pub(crate) struct Zero<'p> {
    pub(crate) element: &'p ElementDecl,
    pub(crate) attribute: &'p AttributeDecl,
    /// The 0 it shows, as written: `0` or `0%`.
    pub(crate) shown: &'p Shown,
    /// Where that 0 is written: the value itself when the element's own,
    /// and the `class=` that gives it when its style's.
    pub(crate) at: crate::syntax::Span,
}

/// What `attribute` of `element` may show, each with where it is written,
/// as the emitter resolves it ([`AttributeDecl::held`]): the one value
/// `disabled=` picks where it is written out or not given, and else its
/// own value and its `:disabled` part, which is always its style's.
fn shown<'p>(element: &'p ElementDecl, attribute: &'p AttributeDecl) -> Vec<(&'p Shown, AttributeFrom)> {
    match attribute.held(element.disabled.as_ref()) {
        (value, None) if std::ptr::eq(value, &attribute.value) => vec![(value, attribute.from)],
        (part, None) => vec![(part, AttributeFrom::Style)],
        (value, Some((_, part))) => vec![(value, attribute.from), (part, AttributeFrom::Style)],
    }
}

/// The one value every alternative `attribute` of `element` may show
/// gives through `read` ([`shown`]): `None` when one gives none, or two
/// give different ones, so the value is not plain.
fn plain<'p, T: PartialEq>(element: &'p ElementDecl, attribute: &'p AttributeDecl, read: impl Fn(&'p Shown) -> Option<T>) -> Option<T> {
    let mut found: Option<T> = None;
    for (value, _) in shown(element, attribute) { // unmetered: two at most
        let one = read(value)?;
        match &found {
            Some(other) if *other != one => return None,
            _ => found = Some(one),
        }
    }
    found
}

/// The first of an element's [`SIZES`] it shows as 0, in points or as a
/// percent of its container (`0%`), whatever `disabled=` is ([`shown`]),
/// with where its 0 is written.
fn zero_size<'p>(meter: &Meter, element: &'p ElementDecl) -> Option<Zero<'p>> {
    let zero = |value: &Shown| match value {
        Shown::Fixed(expr) => matches!(expr.kind, ExprKind::Number(points) if points == 0.0),
        Shown::Percent(share) => *share == 0.0,
        _ => false,
    };
    let find_zero = |target: &'p ElementDecl, only_text: bool| {
        meter.each(&target.attributes).find_map(|attribute| {
            if !SIZES.contains(&attribute.name.text.as_str()) { // unmetered: five words
                return None;
            }
            // A text's look means nothing on an element that shows no text, as
            // the look's own writer has it ([`super::look::attribute`]): an
            // icon's box is not its `font-size`.
            let is_text = super::look::property(&attribute.name.text).is_some_and(|property| property.text);
            if only_text && !is_text {
                return None;
            }
            if is_text && !(target.shows_text() || target.paragraph()) {
                return None;
            }
            let alternatives = shown(target, attribute);
            alternatives.iter().all(|(value, _)| zero(value)).then_some((attribute, alternatives)) // unmetered: two at most
        })
    };
    // A paragraph's `font-size` moves onto each of its runs during checking
    // (`take_paragraph_looks`), so check the first run's text size too.
    let (attribute, alternatives) = find_zero(element, false).or_else(|| {
        if !element.paragraph() {
            return None;
        }
        let first_run = meter.each(&element.children).find_map(|child| match child {
            ViewNode::Element(run) => Some(run),
            _ => None,
        })?;
        find_zero(first_run, true)
    })?;
    // The element's own 0 where it shows one, else its style's.
    let (shown, from) = alternatives.iter().find(|(_, from)| *from == AttributeFrom::Element).or(alternatives.first()).copied()?; // unmetered: two at most
    let at = match (from, shown) {
        (AttributeFrom::Style, _) => element.class.unwrap_or(element.tag.span),
        (AttributeFrom::Element, Shown::Fixed(expr)) => expr.span,
        // A percent keeps no place of its own: its value is what follows
        // the `=` after its name, on the element.
        (AttributeFrom::Element, _) => {
            let name = attribute.name.span.end;
            crate::syntax::Span::new(crate::syntax::Pos::new(name.line, name.column.saturating_add(1)), attribute.span.end)
        }
    };
    Some(Zero { element, attribute, shown, at })
}

/// An element's four corners in points: each corner's radius shown as a
/// number ([`plain`]), or 0 when unwritten. `None` when any corner is
/// written another way, or shows two values as the view runs.
fn radii(meter: &Meter, element: &ElementDecl) -> Option<[f32; 4]> {
    let plain_points = |attribute: &AttributeDecl| {
        plain(element, attribute, |value| match value {
            Shown::Fixed(expr) => match expr.kind {
                ExprKind::Number(points) => Some(points as f32),
                _ => None,
            },
            _ => None,
        })
    };
    if let Some(uniform) = attribute(meter, &element.attributes, words::BORDER_RADIUS) {
        let points = plain_points(uniform)?;
        return Some([points; 4]);
    }
    let mut out = [0.0f32; 4];
    for (slot, name) in out.iter_mut().zip(words::BORDER_RADIUS_CORNERS) { // unmetered: four corners
        let Some(attribute) = attribute(meter, &element.attributes, name) else { continue };
        *slot = plain_points(attribute)?;
    }
    Some(out)
}

/// An element's static `(filter_blur, backdrop_blur)` radii in points:
/// `Some(0.0)` when unwritten or `"none"`, `None` when animated or bound.
fn blurs(meter: &Meter, program: &Checked, element: &ElementDecl) -> (Option<f32>, Option<f32>) {
    let read_blur = |name: &str, backdrop: bool| -> Option<f32> {
        if super::look::has(meter, element, &program.keyframes, name).keyed {
            return None;
        }
        let Some(given) = meter.each(&element.attributes).filter(|attribute| attribute.name.text == name).last() else {
            return Some(0.0);
        };
        plain(element, given, |value| match value {
            Shown::Unset => Some(0.0),
            Shown::Keyword(word) if word == "none" => Some(0.0),
            Shown::Filter(colors) if !backdrop => {
                let light = primer_plan::property::filter::read_filter(&colors.light, |_, _| Ok::<(), ()>(())).ok()?.blur as f32;
                if let Some(dark) = colors.dark.as_deref() {
                    let dark_blur = primer_plan::property::filter::read_filter(dark, |_, _| Ok::<(), ()>(())).ok()?.blur as f32;
                    if (light - dark_blur).abs() > 1e-4 {
                        return None;
                    }
                }
                Some(light)
            }
            Shown::BackdropFilter(colors) if backdrop => {
                let light = primer_plan::property::filter::read_backdrop_filter::<()>(&colors.light).ok()?.blur as f32;
                if let Some(dark) = colors.dark.as_deref() {
                    let dark_blur = primer_plan::property::filter::read_backdrop_filter::<()>(dark).ok()?.blur as f32;
                    if (light - dark_blur).abs() > 1e-4 {
                        return None;
                    }
                }
                Some(light)
            }
            _ => None,
        })
    };
    (read_blur(words::FILTER, false), read_blur(words::BACKDROP_FILTER, true))
}

/// Whether a text's words are written out in the view, so it shows words
/// whatever the view's values are.
fn written_words(meter: &Meter, element: &ElementDecl) -> bool {
    let fixed_non_blank = |content: &Content| {
        let Content::Fixed(expr) = content else { return false };
        match &expr.kind {
            ExprKind::Text(text) => !text.trim().is_empty(),
            // unmetered: a template's parts, charged as it was checked
            ExprKind::Template(parts) => parts.iter().any(|part| matches!(part, Part::Text(text) if !text.trim().is_empty())),
            _ => false,
        }
    };
    if let Some(content) = &element.content {
        return fixed_non_blank(content);
    }
    element.paragraph()
        && meter.each(&element.children).any(|child| matches!(child, ViewNode::Element(run) if run.content.as_ref().is_some_and(fixed_non_blank)))
}

/// The attribute `name` of an element, its style's included.
fn attribute<'p>(meter: &Meter, attributes: &'p [AttributeDecl], name: &str) -> Option<&'p AttributeDecl> {
    meter.each(attributes).find(|attribute| attribute.name.text == name)
}

/// What a box keeps inside itself and paints, as the pair rule reads it.
fn paint<'p>(meter: &Meter, program: &'p Checked, element: &'p ElementDecl) -> BoxPaint<'p> {
    let overflow = attribute(meter, &element.attributes, words::OVERFLOW).and_then(|attribute| {
        plain(element, attribute, |value| match value {
            Shown::Keyword(word) => Some(word.as_str()),
            _ => None,
        })
    });
    // A color in both schemes (written directly or through a theme token): the
    // less opaque of the two, so the box is opaque only when it is in both. A
    // color shown two ways as the view runs is not plain ([`plain`]), and so
    // not counted opaque.
    let background_color = attribute(meter, &element.attributes, "background-color").and_then(|attribute| {
        plain(element, attribute, |value| {
            let colors = match value {
                Shown::Color(colors) => Some(colors),
                Shown::Token(id) => program.tokens.get(id.0).map(|token| &token.colors),
                _ => None,
            }?;
            let light = primer_plan::property::look::color(&colors.light);
            let dark = colors.dark.as_deref().map(primer_plan::property::look::color).unwrap_or(light);
            light.zip(dark).map(|(light, dark)| if dark >> 24 < light >> 24 { dark } else { light }) // unmetered: two colors
        })
    });
    // A gradient over the color, where it may show ([`shown`]): the box is
    // never opaque by its color alone. One only a `:disabled` part gives,
    // on a box whose `disabled=` is written `false`, is never drawn.
    // unmetered: two values at most
    let background_gradient = attribute(meter, &element.attributes, words::BACKGROUND_IMAGE).is_some_and(|attribute| shown(element, attribute).iter().any(|(value, _)| !matches!(value, Shown::Unset)));
    BoxPaint { overflow, has_children: !element.children.is_empty(), background_color, background_gradient, ..BoxPaint::default() }
}

/// The ids of `component`'s elements that can fly, in the order of its
/// view: what a pair with it may name.
pub(crate) fn flyable<'p>(program: &'p Checked, component: ComponentId, meter: &Meter) -> Vec<&'p str> {
    let Some(decl) = program.components.get(component.0) else { return Vec::new() };
    let mut found = Vec::new();
    walk(meter, program, component, &decl.view, None, &|_, _| true, &mut found);
    meter.each(found).filter(|one| one.flies).map(|one| one.id).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use crate::check::meter::Meter;

    fn outline_for(badge_radius: &str, target_radius: &str, wrapped: bool, placed: bool) -> Option<[[f32; 4]; 2]> {
        let use_line = if wrapped { "      Outer shared-element=\"hero\" width=80 height=60" } else { "      Badge shared-element=\"hero\" width=80 height=60" };
        let wrapper = if wrapped { "component Outer\n  view\n    Badge\n\n" } else { "" };
        let src = format!(
            "event client opened()\n\n\
             routes nav\n  first \"/first\"\n  second \"/second\"\n\n\
             component Start\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"first\"))\n  action go\n    nav = push(nav, path(\"second\"))\n  view\n    for e in stack(nav) key=e.id\n      if e.name == \"first\"\n        First(next=go)  presentation=\"cover\"\n      if e.name == \"second\"\n        Second  presentation=\"custom\"\n\n\
             component Badge\n  view\n    box {badge_radius} background-color=\"#ff6600\"\n      text \"Pro\"\n\n\
             {wrapper}\
             component First\n  props\n    next: action\n  view\n    column width=\"100%\" height=\"100%\"\n{use_line}\n      button id=\"go\" press=next\n        text \"Open\"\n\n\
             component Second\n  view\n    column width=\"100%\" height=\"100%\"\n      box shared-element=\"hero\" width=240 height=140 {target_radius} background-color=\"#00cc66\"\n"
        );
        let checked = crate::check_in(&[("main.pr", &src)], &[], &[], "main")
            .unwrap_or_else(|e| panic!("program failed to check: {e:#?}"));
        let meter = Meter::new(u64::MAX);
        let moves = super::of_with(&checked, &meter, |_, _| placed);
        let first_id = checked.components.iter().position(|c| c.name.text == "First").map(crate::checked::ComponentId).expect("First");
        let second_id = checked.components.iter().position(|c| c.name.text == "Second").map(crate::checked::ComponentId).expect("Second");
        let upper = moves.upper.iter().find(|u| u.component == second_id).expect("Second upper");
        let over = upper.steps.iter().find(|s| s.beneath == first_id).expect("Second over First");
        let pair = over.pairs.iter().find(|p| p.id == "hero").expect("hero pair");
        pair.outline
    }

    #[test]
    fn placed_component_use_reads_root_radii_and_follows_single_use_wrappers() {
        assert_eq!(outline_for("border-radius=16", "border-radius=8", false, true), Some([[16.0; 4], [8.0; 4]]));
        assert_eq!(outline_for("border-radius=16", "border-radius=8", true, true), Some([[16.0; 4], [8.0; 4]]));
        assert_eq!(outline_for("border-radius=16", "border-radius=16", false, true), None);
        assert_eq!(outline_for("border-radius=\"50%\"", "border-radius=8", false, true), None);
    }

    #[test]
    fn unplaced_nested_artboard_use_keeps_zero_host_radii() {
        // UNIV-8303 P2 #1: unplaced NestedArtboard hosts (`Shape::Placement`)
        // ignore flight corner overrides on the child, so they must preserve
        // `[0.0; 4]` host outline radii rather than reading the child root's
        // plain or percentage border-radius.
        assert_eq!(outline_for("border-radius=16", "border-radius=8", false, false), Some([[0.0; 4], [8.0; 4]]));
        assert_eq!(outline_for("border-radius=16", "border-radius=8", true, false), Some([[0.0; 4], [8.0; 4]]));
        assert_eq!(outline_for("border-radius=\"50%\"", "border-radius=8", false, false), Some([[0.0; 4], [8.0; 4]]));
        assert_eq!(outline_for("border-radius=16", "border-radius=0", false, false), None);
    }

    fn holds_for_theme_bg(theme_def: &str, bg_attr: &str, with_child: bool, clip: bool) -> bool {
        let clip_attr = if clip { " overflow=\"hidden\"" } else { "" };
        let child = if with_child { "\n        text \"Sheet\"" } else { "" };
        let src = format!(
            "theme\n  {theme_def}\n\n\
             event client opened()\n\n\
             routes nav\n  first \"/first\"\n  second \"/second\"\n\n\
             component Start\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"first\"))\n  action go\n    nav = push(nav, path(\"second\"))\n  view\n    for e in stack(nav) key=e.id\n      if e.name == \"first\"\n        First(next=go)  presentation=\"cover\"\n      if e.name == \"second\"\n        Second  presentation=\"custom\"\n\n\
             component First\n  props\n    next: action\n  view\n    column width=\"100%\" height=\"100%\"\n      box shared-element=\"sheet\" width=300 height=200 background-color={bg_attr}{clip_attr}{child}\n      button id=\"go\" press=next\n        text \"Open\"\n\n\
             component Second\n  view\n    column width=\"100%\" height=\"100%\"\n      box shared-element=\"sheet\" width=300 height=360 background-color={bg_attr}{clip_attr}{child}\n"
        );
        let checked = crate::check_in(&[("main.pr", &src)], &[], &[], "main")
            .unwrap_or_else(|e| panic!("program failed to check: {e:#?}"));
        let meter = Meter::new(u64::MAX);
        let moves = super::of_with(&checked, &meter, |_, _| true);
        let first_id = checked.components.iter().position(|c| c.name.text == "First").map(crate::checked::ComponentId).expect("First");
        let second_id = checked.components.iter().position(|c| c.name.text == "Second").map(crate::checked::ComponentId).expect("Second");
        let upper = moves.upper.iter().find(|u| u.component == second_id).expect("Second upper");
        let over = upper.steps.iter().find(|s| s.beneath == first_id).expect("Second over First");
        let pair = over.pairs.iter().find(|p| p.id == "sheet").expect("sheet pair");
        pair.holds
    }

    #[test]
    fn univ_8734_theme_token_background_color_holds_when_opaque_in_both_schemes() {
        assert!(holds_for_theme_bg("paper = #FBF6EC", "\"paper\"", false, false));
        assert!(holds_for_theme_bg("paper = #FBF6EC", "\"paper\"", true, true));
        assert!(!holds_for_theme_bg("paper = #FBF6EC", "\"paper\"", true, false));
        assert!(!holds_for_theme_bg("glass = #FBF6EC80", "\"glass\"", false, false));
        assert!(holds_for_theme_bg("paper = \"light-dark(#FBF6EC, #1E1A16)\"", "\"paper\"", false, false));
        assert!(!holds_for_theme_bg("paper = \"light-dark(#FBF6EC, #1E1A1680)\"", "\"paper\"", false, false));
    }

    #[test]
    fn shared_element_blur_tracks_populate_when_static_blurs_differ() {
        let src = "\
event client opened()

routes nav
  first \"/first\"
  second \"/second\"

component Start
  on opened
    begin
  action begin
    nav = push(nav, path(\"first\"))
  action go
    nav = push(nav, path(\"second\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"first\"
        First(next=go)  presentation=\"cover\"
      if e.name == \"second\"
        Second  presentation=\"move\"

component First
  props
    next: action
  view
    column width=\"100%\" height=\"100%\"
      box id=\"glass\" width=200 height=120 filter=\"blur(2px)\" backdrop-filter=\"blur(8px) saturate(1.4)\"
      box id=\"same\" width=100 height=100 filter=\"blur(4px)\"
      button id=\"go\" press=next
        text \"Open\"

component Second
  view
    column width=\"100%\" height=\"100%\"
      box id=\"glass\" width=300 height=200 filter=\"none\" backdrop-filter=\"blur(20px)\"
      box id=\"same\" width=120 height=120 filter=\"blur(4px)\"
";
        let checked = crate::check_in(&[("main.pr", src)], &[], &[], "main")
            .unwrap_or_else(|e| panic!("program failed to check: {e:#?}"));
        let meter = Meter::new(u64::MAX);
        let moves = super::of_with(&checked, &meter, |_, _| true);
        let first_id = checked.components.iter().position(|c| c.name.text == "First").map(crate::checked::ComponentId).expect("First");
        let second_id = checked.components.iter().position(|c| c.name.text == "Second").map(crate::checked::ComponentId).expect("Second");
        let upper = moves.upper.iter().find(|u| u.component == second_id).expect("Second upper");
        let over = upper.steps.iter().find(|s| s.beneath == first_id).expect("Second over First");
        let glass = over.pairs.iter().find(|p| p.id == "glass").expect("glass pair");
        assert_eq!(glass.filter_blur, Some([2.0, 0.0]));
        assert_eq!(glass.backdrop_blur, Some([8.0, 20.0]));
        let same = over.pairs.iter().find(|p| p.id == "same").expect("same pair");
        assert_eq!(same.filter_blur, None);
        assert_eq!(same.backdrop_blur, None);
    }

    #[test]
    fn univ_8921_placed_use_reads_root_rest_pose_and_transferable_dynamic_scale_pairs() {
        let src = "\
event client opened()

routes nav
  feed \"/\"
  favs \"/favs\"

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"feed\"))
  action go
    nav = push(nav, path(\"favs\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"feed\"
        Feed(next=go)  presentation=\"cover\"
      if e.name == \"favs\"
        Favs  presentation=\"custom\"

component Crumb transferable
  props
    zoom: number
  view
    stack width=300 height=280 scale=(zoom == 1 ? 1 : zoom > 0.7 ? 0.9 : 0.56)
      box width=80 height=80 background-color=#e28743

component StaticBadge
  view
    box width=80 height=80 scale=0.8 rotate=15 background-color=#336699

component Feed
  props
    next: action
  view
    column width=\"100%\" height=\"100%\"
      Crumb(zoom=0.8) shared-element=\"crumb\"
      StaticBadge shared-element=\"badge\"
      button id=\"go\" press=next
        text \"Next\"

component Favs
  view
    column width=\"100%\" height=\"100%\"
      Crumb(zoom=0.5) shared-element=\"crumb\"
      StaticBadge shared-element=\"badge\"
";
        let checked = crate::check_in(&[("main.pr", src)], &[], &[], "main")
            .unwrap_or_else(|e| panic!("program failed to check: {e:#?}"));
        let meter = Meter::new(u64::MAX);
        let feed_id = checked.components.iter().position(|c| c.name.text == "Feed").map(crate::checked::ComponentId).expect("Feed");
        let favs_id = checked.components.iter().position(|c| c.name.text == "Favs").map(crate::checked::ComponentId).expect("Favs");
        let feed_decl = &checked.components[feed_id.0];
        let crate::checked::ViewNode::Element(col) = &feed_decl.view[0] else { panic!("column") };
        let crate::checked::ViewNode::Use(crumb_use) = &col.children[0] else { panic!("Crumb use") };
        let crate::checked::ViewNode::Use(badge_use) = &col.children[1] else { panic!("StaticBadge use") };

        // Placed component use reads its root element's actual pose:
        // - Dynamic `scale=(...)` on `Crumb` root => `rest_pose: None`
        // - Static `scale=0.8 rotate=15` on `StaticBadge` root => exact `[0.8, 0.8]` and `[15.0, 0.0]`
        let crumb_meta = super::use_shared_meta(&meter, &checked, feed_id, crumb_use, true);
        assert_eq!(crumb_meta.rest_pose, None);
        assert!(crumb_meta.transferable.is_some());

        let badge_meta = super::use_shared_meta(&meter, &checked, feed_id, badge_use, true);
        let pose = badge_meta.rest_pose.expect("StaticBadge rest_pose");
        assert_eq!(pose[0], [0.0, 0.0]);
        assert!((pose[1][0] - 15.0_f32.to_radians()).abs() < 1e-5);
        assert_eq!(pose[1][1], 0.0);
        assert_eq!(pose[2], [0.8, 0.8]);

        // Both `crumb` (transferable with dynamic root `scale=`) and `badge` pair in `moves::of_with`.
        let moves = super::of_with(&checked, &meter, |_, _| true);
        let upper = moves.upper.iter().find(|u| u.component == favs_id).expect("Favs upper");
        let over = upper.steps.iter().find(|s| s.beneath == feed_id).expect("Favs over Feed");
        let crumb_pair = over.pairs.iter().find(|p| p.id == "crumb").expect("crumb pair");
        assert!(crumb_pair.carried.is_some(), "Crumb with dynamic root scale must still transfer");
        assert!(over.pairs.iter().any(|p| p.id == "badge"), "StaticBadge pair must exist");
    }
}
