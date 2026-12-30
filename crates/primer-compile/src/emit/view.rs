//! A component's view, as the plan's scene rows (plan section 5).
//!
//! **Objects.** An element is an object of its component's scene when the
//! plan writes something about it: it has a binding, a handler or an `id`,
//! or a region needs it (the element an `if` sits in, and each side of an
//! `if`). An `if` at the top of a view is held by the component's root
//! object, `root`. Objects are numbered in the view's order, after the
//! root; an element's position in its view is what it is, and its scene
//! name is [`ElementDecl::scene_name`]: its `id`, or empty text, which
//! names none. The checker keeps every name a component's objects have
//! apart, so within a component a scene name denotes exactly one object.
//!
//! **Uses.** A component used in the view is an instance of its own
//! component, shown in the object that holds it: a region of its own kind
//! outside any `if`, and an arm of the `if` it is a side of, each arm
//! giving the component's props as a route's row gives them
//! ([`Emit::filled`]). A use is an object of its component's scene only
//! when where it is placed is worked out as the view runs: the binding
//! lands in its host's item record ([`super::scene`]).
//!
//! **Rows.** A `for` is a region of its own, held by an object of its own,
//! the list the engine mounts its rows in: its subject the list, its key
//! read from the item (parameter 0), and one arm, the row's component,
//! whose values and handed values read the item and the index (parameters
//! 0 and 1) ([`Emit::for_region`]).
//!
//! **Beneath an arm.** Each object placed inside an element on a side of
//! an `if` or a case of a `match` sits beneath that arm, the nearest one
//! around it: an element's, a use's and a `for`'s list's alike, one row of
//! the plan's `object_arms` each (the object an arm shows is beneath it
//! already). The machine works out nothing beneath an arm that is not
//! showing: a `for` there has no rows, an `if` or `match` there resets
//! with the arm, and a use there, an `if` of its own whose subject is
//! `true` ([`Emit::guarded_use`]), drops its instance.
//!
//! **The rows written.** Then, in the view's order: each binding (an element's content
//! under [`words::CONTENT_KEY`], then each attribute under its own name,
//! then, on a text whose face switches as the view runs, its weight and
//! slant under [`words::FACE_KEY`],
//! then what a screen reader is told of it that only its records hold, a
//! `disabled=` worked out, and a label or `checked=` built from values,
//! [`super::semantics`]), with the component's unconditional `1rem` sizer
//! binding(s) emitted once when the view holds any text with no
//! `font-size`,
//! each handler (`press=` as the engine's tap), and each region (an `if`
//! as a resetting `if` region, its side or sides each one object or one
//! instance, and a use outside any `if` as a use region). What
//! the records hold is not written; every other value with a meaning is
//! bound, so the machine works it out ([`super::look::attribute`]): one
//! value for each property, a chosen style's and a look while disabled
//! each a choice in it. A `color` or `border-color` a choice leaves out is
//! the color the element inherits, or its own, worked out as the view runs
//! when that is ([`super::look::inks`]).
//!
//! **`disabled=`.** A control's press runs what it names only while its
//! `disabled=` is false: its handler runs an action of the component made
//! for it, which reads `disabled=` first and runs the press's own steps,
//! or its action prop, only when that is false ([`Emit::guarded`]).
//!
//! **Bounded.** Each element is placed once, one level deeper
//! ([`Emit::deeper`]); each row's code is written once, through
//! [`super::code::Code`], so every instruction is typed as the machine
//! types it.

use std::cell::RefCell;

use primer_plan::{Arm, ArmFill, Builtin, ComponentId, Does, Emitter, EngineEventId, EnvField, HandlerId, Instr, ObjectId, RegionId, RegionKind, Seat, Value};

use super::code::{Code, Done, Strings};
use super::look::{self, Inherits, Inks, Property, Worked, Writer};
use super::scene::{UseViewed, Viewed};
use super::semantics::{self, Atom, Heard, Test};
use super::{Cx, Emit, Gen, Leaves};
use crate::check::meter::Meter;
use super::scene::ForViewed;
use crate::checked::{AnimatorDecl, AttributeDecl, Calc, Colors, ComponentDecl, ElementDecl, Environed, Expr, ExprKind, FaceDecl, Fill, ForDecl, Inset, Press, Read, Scheme, Shown, TokenDecl, Ty, UseDecl, ViewNode};
use crate::refusals as ids;
use crate::syntax::Span;
use crate::words;

/// The type of a row's index, its parameter 1.
static INDEX: Ty = Ty::Number;

/// An element of the view, its object if it is one, and where the
/// element it is in was placed, if it is in one.
struct Placed<'p> {
    element: &'p ElementDecl,
    object: Option<ObjectId>,
    /// The plan object for this element's own `TextBase` (or a `scroll`'s
    /// leading words box), allocated when a leading seated child sits after it.
    text_object: Option<ObjectId>,
    /// For a `scroll` that holds seated or command-made children, the
    /// unnamed object id addressing its inner content box (`LayoutComponentBase`
    /// under the outer viewport box).
    content_object: Option<ObjectId>,
    parent: Option<usize>,
    /// The arm the element sits beneath, if it is inside one.
    under: Option<Guard>,
    /// Whether it is made by command with its component's instance, on
    /// the route [`Emit::file_cannot_hold`] chooses, or under an element
    /// that is: none of its objects is in the scene file.
    made: bool,
    /// When `parent.is_none()`, whether this element belongs to the
    /// component's flow top-level node when placed inside a `stack`.
    flow_top: bool,
}

/// Whether the node being placed is made by command, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MadeKind {
    /// Held in the scene file.
    None,
    /// Made with its component's instance (`ElementAt::Instance`).
    Instance,
    /// Made when its enclosing created arm shows (`ArmRoute::Created`).
    Arm,
}

/// What a walk over a view has found so far, in the view's order: each
/// element, each use, and each region.
struct Walk<'w, 'p> {
    /// The component whose view it is, as the checker numbers it: what a
    /// `move` row names its elements by.
    checked: crate::checked::ComponentId,
    /// Whether this component's whole view is made by command into its own
    /// artboard (`ObjectId(0)` as holder), decided once by
    /// [`Emit::component_made`].
    component_made: bool,
    /// Which arms of this view take the created route, decided once by
    /// [`Emit::arm_can_create`].
    created: &'w super::scene::CreatedArms,
    /// Whether the node being placed is under an element made by command.
    made: MadeKind,
    /// Whether the arm root element being placed right now takes the
    /// created route.
    arm_created: bool,
    /// Whether the node after the one being placed, among its siblings,
    /// is made at a seat (an instance-made top or an `if`/`match` with a
    /// created arm): the one being placed is then the sibling it is seated
    /// after, an object.
    seats_next: bool,
    /// The seat of the node being placed, when it is made at a seat: after
    /// the last sibling before it in the same holder content, at its place
    /// among its siblings; or why it has none.
    seat: Option<Result<Seat, &'static str>>,
    /// Whether the component is used in a view: the element at the top of
    /// its view is then an object, which a test step naming the use acts
    /// on.
    used: bool,
    placed: &'w mut Vec<Placed<'p>>,
    /// Each part of an `svg` its animation keys, an object the machine
    /// reaches (UNIV-7827), with the arm its `svg` sits beneath.
    parts: &'w mut Vec<Placed<'p>>,
    uses: &'w mut Vec<Used<'p>>,
    regions: &'w mut Vec<Region<'p>>,
    /// The arm the node being placed sits beneath: the side of the `if`
    /// or the case of the `match` nearest around it, if any.
    under: Option<Guard>,
    /// Where the element the node being placed is in was placed, if it
    /// is in one.
    parent: Option<usize>,
    /// Whether the node being placed is at the component's flow top-level slot
    /// (`parent.is_none()`).
    flow_top: bool,
    /// When directly inside a `stack` element: `1` for the stack's flow child,
    /// `2` for a floating child; `0` outside a `stack`.
    stack_mode: u8,
    /// Whether the node being placed is inside a `keep if` region (so guarded
    /// child uses emit `RegionKind::Hidden` to preserve component state).
    in_keep: bool,
    /// When emitting a recording component's command-view plan: its
    /// `nux/recording` host tags (stripped from `component.view`), the current
    /// enclosing element span path, and the allocated plan [`ObjectId`] per
    /// tag (preserving exact sibling seat order beside seated uses/arms).
    recording_host_tags: &'w [&'p crate::checked::HostTagDecl],
    recording_path: Vec<Span>,
    recording_tag_objects: &'w mut Vec<Option<ObjectId>>,
}

/// A side of an `if`, or a case of a `match`, a node is on, inside an
/// element there or as the side or case itself: the arm at `arm` of the
/// region at `region` among the view's regions.
#[derive(Clone, Copy)]
struct Guard {
    region: usize,
    arm: u32,
}

/// A component used in the view: the use, the object it is shown in,
/// its own object when where it is placed is worked out as the view
/// runs, and the arm it sits beneath (a use that is a side sits beneath
/// the arm it is).
struct Used<'p> {
    decl: &'p UseDecl,
    holder: ObjectId,
    object: Option<ObjectId>,
    under: Option<Guard>,
    /// Where the element it is in was placed, if it is in one.
    parent: Option<usize>,
    /// Whether this use site is placed in its parent (`Arm::Placed`, no host).
    placed: bool,
    /// Where a standalone placed use sits in its holder (a side of an `if` or
    /// `match` shares that region's seat instead).
    seat: Option<Seat>,
    /// When directly inside a `stack` element: `1` for the stack's flow child,
    /// `2` for a floating child; `0` outside a `stack`.
    stack_mode: u8,
    /// When `parent.is_none()`, whether this use sits at the component's flow
    /// top-level slot.
    flow_top: bool,
    /// Whether this guarded use sits inside a `keep if` region.
    keep: bool,
}

/// A side of an `if` or case of a `match`: an element's object on the
/// scene-file route, an element's object and root span on the created
/// route, or a use, by its place among the view's uses.
#[derive(Debug, Clone, Copy)]
enum Side {
    Object(ObjectId),
    Created(ObjectId, Span),
    Use(usize),
}

/// An `if` or a `match` of the view: the object that holds it, what
/// chooses, its seat when any arm takes the created route, and each arm.
struct Choice<'p> {
    /// Where the `if` or the `match` is written.
    span: Span,
    /// The element this choice sits inside (`None` at the top of the view).
    parent: Option<usize>,
    /// The enclosing guard arm, when nested inside another `if` or `match`.
    under: Option<Guard>,
    holder: ObjectId,
    chooser: Chooser<'p>,
    keep: bool,
    seat: Option<Seat>,
    /// Each arm in order, each `None` until it is placed: an `if`'s side
    /// and its `else` when it has one, or a `match`'s cases.
    arms: Vec<Option<Side>>,
}

/// What chooses the arm a [`Choice`] shows: an `if`'s condition, its negation,
/// a `match`'s arm position ([`ViewNode::Match`]), or a single case test when
/// a `match` contains a `children` arm.
#[derive(Clone, Copy)]
enum Chooser<'p> {
    If(&'p Expr),
    IfNot(&'p Expr),
    Match(&'p Expr),
    MatchCase(&'p Expr, u32, Span),
}

impl<'p> Chooser<'p> {
    fn subject(self) -> &'p Expr {
        match self {
            Self::If(subject) | Self::IfNot(subject) | Self::Match(subject) | Self::MatchCase(subject, _, _) => subject,
        }
    }
}

/// Condition guarding a [`Region::Children`].
#[derive(Clone, Copy)]
enum ChildrenCond<'p> {
    Always,
    If(&'p Expr),
    IfNot(&'p Expr),
    MatchCase(&'p Expr, u32),
}

/// A `children` region of a component's view, optionally guarded by an `if` or
/// `match` condition.
struct ChildrenRegion<'p> {
    span: Span,
    holder: ObjectId,
    seat: Seat,
    cond: ChildrenCond<'p>,
}

/// A region of the view, in the view's order: an `if` or a `match`, a use
/// outside any `if` or `match`, by its place among the view's uses, a `for`,
/// or a `children` slot placement.
enum Region<'p> {
    If(Choice<'p>),
    Use(usize),
    For(Rows<'p>),
    Children(ChildrenRegion<'p>),
}

/// Whether `node` is `ViewNode::Children` or an `if`/`match` having a direct
/// `ViewNode::Children` arm.
fn has_direct_children(meter: &Meter, node: &ViewNode) -> bool {
    match node {
        ViewNode::Children { .. } => true,
        ViewNode::If { then, otherwise, .. } => {
            matches!(then.as_ref(), ViewNode::Children { .. })
                || otherwise.as_deref().is_some_and(|arm| matches!(arm, ViewNode::Children { .. }))
        }
        ViewNode::Match { cases, .. } => meter.each(cases).any(|c| matches!(c.shows.as_ref(), ViewNode::Children { .. })),
        _ => false,
    }
}

/// A `for` of the view: what it is written as, the region's holder (`list`:
/// the list object on the host route or the parent holder when placed), its
/// own site-binding object when placed with dynamic placement or hiding, the
/// arm it sits beneath, and whether its rows are placed directly in the parent.
struct Rows<'p> {
    decl: &'p ForDecl,
    list: ObjectId,
    object: Option<ObjectId>,
    under: Option<Guard>,
    /// Where the element it is in was placed, if it is in one.
    parent: Option<usize>,
    /// Whether this `for`'s rows are placed directly in the parent (`Arm::Placed`).
    placed: bool,
    /// Where a placed `for` sits in its holder.
    seat: Option<Seat>,
}

/// What one arm of a region shows, its bodies written: an object in the
/// scene file, an object made by command on the created route, or an
/// instance of a component and what each of its props is given.
enum Showing<'p> {
    Object(ObjectId),
    Created(ObjectId),
    Component(ComponentId, Vec<Filled<'p>>),
    PlacedComponent(ComponentId, Vec<Filled<'p>>),
}

/// What one prop of an instance is given: a value, or what the instance
/// above does, with the values handed ahead.
enum Filled<'p> {
    Value(Done<'p>),
    Action(Does, Vec<Done<'p>>),
}

/// The components `nodes` use, each time one is used, in the view's order:
/// what is written before them ([`super::Emit::used_first`]), and what
/// names a button that holds one (`button.unnamed`, in the checker).
pub(crate) fn uses(meter: &Meter, nodes: &[ViewNode], found: &mut Vec<usize>) {
    for node in meter.each(nodes) {
        uses_node(meter, node, found);
    }
}

/// One node of [`uses`]: what an element holds, each side of an `if`, and
/// a use's component, a `for`'s row's too.
fn uses_node(meter: &Meter, node: &ViewNode, found: &mut Vec<usize>) {
    match node {
        ViewNode::Element(element) => {
            if let Some(canvas) = &element.canvas {
                for input in meter.each(&canvas.inputs) {
                    if let crate::checked::CanvasInputValue::Component(target) = input.value {
                        found.push(target.0);
                    }
                }
            }
            uses(meter, &element.children, found);
        }
        ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) => {
            found.push(used.component.0);
            if let Some((slot_comp, _)) = &used.slot_fill {
                found.push(slot_comp.0);
            }
        }
        ViewNode::If { then, otherwise, .. } => {
            uses_node(meter, then, found);
            if let Some(otherwise) = otherwise {
                uses_node(meter, otherwise, found);
            }
        }
        ViewNode::Match { cases, .. } => {
            for case in meter.each(cases) {
                uses_node(meter, &case.shows, found);
            }
        }
        ViewNode::Children { .. } => {}
    }
}

/// `shows` as the builder's arms, each body replayed through `strings`,
/// handed to `write`.
fn armed<'a, R>(strings: &'a RefCell<Strings>, meter: &'a Meter, shows: &'a [Showing<'_>], write: impl FnOnce(&[Arm<'_>]) -> R) -> R {
    type Body<'b> = Box<dyn Fn(&mut Emitter<'_>) + 'b>;
    fn replayed<'a>(done: &'a Done<'_>, strings: &'a RefCell<Strings>, meter: &'a Meter) -> Vec<Body<'a>> {
        vec![Box::new(move |e: &mut Emitter<'_>| done.replay(e, strings, meter))]
    }
    // Each fill's bodies, by arm, each charged again as it is replayed.
    let bodies: Vec<Vec<Vec<Body<'_>>>> = meter
        .each(shows)
        .map(|show| match show {
            Showing::Object(_) | Showing::Created(_) => Vec::new(),
            Showing::Component(_, fills) | Showing::PlacedComponent(_, fills) => meter
                .each(fills)
                .map(|fill| match fill {
                    Filled::Value(done) => replayed(done, strings, meter),
                    Filled::Action(_, dones) => meter.each(dones).flat_map(|done| replayed(done, strings, meter)).collect(),
                })
                .collect(),
        })
        .collect();
    let refs: Vec<Vec<Vec<&dyn Fn(&mut Emitter<'_>)>>> =
        meter.each(&bodies).map(|arm| meter.each(arm).map(|fill| meter.each(fill).map(|body| body.as_ref() as &dyn Fn(&mut Emitter<'_>)).collect()).collect()).collect();
    let fills: Vec<Vec<ArmFill<'_>>> = meter
        .each(shows.iter().zip(&refs))
        .map(|(show, refs)| match show {
            Showing::Object(_) | Showing::Created(_) => Vec::new(),
            Showing::Component(_, filled) | Showing::PlacedComponent(_, filled) => meter
                .each(filled.iter().zip(refs))
                .filter_map(|(fill, refs)| match fill {
                    Filled::Value(_) => refs.first().map(|body| ArmFill::Value(*body)),
                    Filled::Action(does, _) => Some(ArmFill::Action(*does, refs.as_slice())),
                })
                .collect(),
        })
        .collect();
    let arms: Vec<Arm<'_>> = meter
        .each(shows.iter().zip(&fills))
        .map(|(show, fills)| match show {
            Showing::Object(object) => Arm::Object(*object),
            Showing::Created(object) => Arm::Created(*object),
            Showing::Component(component, _) => Arm::Component(*component, fills.as_slice()),
            Showing::PlacedComponent(component, _) => Arm::Placed(*component, fills.as_slice()),
        })
        .collect();
    write(&arms)
}

/// Collects spoken text expressions from a platform `button` and its children.
fn collect_button_words<'e>(meter: &Meter, element: &'e ElementDecl, out: &mut Vec<&'e Expr>) {
    if let Some(content) = &element.content {
        out.push(content.expr());
    }
    let mut stack: Vec<&'e ViewNode> = meter.each(element.children.iter().rev()).collect();
    // unmetered: each descendant once, charged as pushed
    while let Some(node) = stack.pop() {
        if let ViewNode::Element(el) = node {
            if let Some(content) = &el.content {
                out.push(content.expr());
            }
            stack.extend(meter.each(el.children.iter().rev()));
        }
    }
}

/// Collects static, `if`/`else if`, and `match`-guarded `option` children of a
/// `select` for the engine-drawn trigger label binding.
fn collect_static_select_options<'e>(
    meter: &Meter,
    nodes: &'e [ViewNode],
    guards: &mut Vec<look::SelectOptionGuard<'e>>,
    out: &mut Vec<(Vec<look::SelectOptionGuard<'e>>, &'e Expr, &'e Expr)>,
) {
    for node in meter.each(nodes) {
        match node {
            ViewNode::Element(el) => {
                if let Some(opt) = &el.option {
                    out.push((guards.clone(), opt.value.expr(), opt.label.expr()));
                }
            }
            ViewNode::If { condition, then, otherwise, .. } => {
                guards.push(look::SelectOptionGuard::Bool(condition, true));
                collect_static_select_options(meter, core::slice::from_ref(then.as_ref()), guards, out);
                guards.pop();
                if let Some(otherwise) = otherwise {
                    guards.push(look::SelectOptionGuard::Bool(condition, false));
                    collect_static_select_options(meter, core::slice::from_ref(otherwise.as_ref()), guards, out);
                    guards.pop();
                }
            }
            ViewNode::Match { arm, cases, .. } => {
                for (index, case) in meter.each(cases.iter().enumerate()) {
                    guards.push(look::SelectOptionGuard::Arm(arm, index));
                    collect_static_select_options(meter, core::slice::from_ref(case.shows.as_ref()), guards, out);
                    guards.pop();
                }
            }
            ViewNode::For(_) | ViewNode::Use(_) | ViewNode::Children { .. } => {}
        }
    }
}

/// What the machine works out of `element`, which `inherits` its color
/// and is at `at` of its view's `heard`: its content, each attribute's
/// look, and what a screen reader is told of it, by the one decision of
/// who writes each value ([`look::content`], [`look::attribute`],
/// [`semantics::worked`], [`semantics::hiding`]).
fn worked<'e>(meter: &Meter, tokens: &[TokenDecl], element: &'e ElementDecl, inherits: Inherits<'_>, heard: &Heard<'_>, at: usize) -> Vec<(&'e str, Worked<'e>)> {
    let mut worked = Vec::new();
    if let Some(content) = &element.content
        && look::content(meter, content).is_none()
    {
        worked.push((words::CONTENT_KEY, Worked::Content(content.expr())));
    }
    // An `input` shows its value at every moment: the machine writes it,
    // written out or not, and after an edit the field is set back to it
    // when it differs from what was typed. Its placeholder shows while
    // the value is empty.
    let disabled_expr = match &element.disabled {
        Some(Shown::Bound(expr) | Shown::Fixed(expr)) => Some(expr),
        _ => None,
    };
    if let Some(input) = &element.input {
        worked.push((primer_plan::property::words::VALUE, Worked::Content(input.value.expr())));
        if let Some(placeholder) = &input.placeholder {
            worked.push((words::PLACEHOLDER, Worked::Placeholder { placeholder: placeholder.expr(), value: input.value.expr() }));
            worked.push((primer_plan::property::words::CONTROL_PLACEHOLDER, Worked::Content(placeholder.expr())));
        }
        if let Some(label) = element.label() {
            worked.push((primer_plan::property::words::CONTROL_LABEL, Worked::Content(label)));
        }
        if let Some(disabled) = disabled_expr {
            worked.push((primer_plan::property::words::CONTROL_DISABLED, Worked::Content(disabled)));
        }
        // The engine's copy of a field that a phone host places as the
        // platform's own: hidden while the host says it places them.
        // Never emitted for `appearance="custom"`.
        if input.appearance == primer_plan::field::Appearance::Platform {
            worked.push((super::scene::PLATFORM_KEY, Worked::Platform));
        }
    }
    if element.tag.text == words::BUTTON && element.is_platform_island() {
        worked.push((super::scene::PLATFORM_KEY, Worked::Platform));
        let mut button_words = Vec::new();
        collect_button_words(meter, element, &mut button_words);
        worked.push((primer_plan::property::words::CONTROL_LABEL, Worked::ButtonLabel { label: element.label(), words: button_words }));
        if let Some(disabled) = disabled_expr {
            worked.push((primer_plan::property::words::CONTROL_DISABLED, Worked::Content(disabled)));
        }
    }
    if let Some(scroll) = &element.scroll {
        if let Some(index) = &scroll.index {
            worked.push((primer_plan::property::words::SCROLL_INDEX, Worked::Content(index.expr())));
        }
        if let Some(scroll_to) = &scroll.scroll_to {
            worked.push((primer_plan::property::words::SCROLL_TO, Worked::Content(scroll_to.expr())));
        }
    }
    if let Some(focus) = &element.focus {
        worked.push((primer_plan::FOCUS_KEY, Worked::Content(focus.expr())));
    }
    if let Some(toggle) = &element.toggle {
        worked.push((primer_plan::property::words::CONTROL_CHECKED, Worked::Content(toggle.checked.expr())));
        worked.push((primer_plan::property::words::CONTROL_TOGGLE_JUSTIFY, Worked::ToggleJustify(toggle.checked.expr())));
        let has_bg = meter.each(&element.attributes).any(|a| a.name.text == "background-color");
        if !has_bg {
            worked.push((primer_plan::property::words::CONTROL_TOGGLE_TRACK_BG, Worked::ToggleTrackBg(toggle.checked.expr())));
        }
        if let Some(label) = element.label() {
            worked.push((primer_plan::property::words::CONTROL_LABEL, Worked::Content(label)));
        }
        if let Some(disabled) = disabled_expr {
            worked.push((primer_plan::property::words::CONTROL_DISABLED, Worked::Content(disabled)));
        }
        if toggle.appearance == primer_plan::field::Appearance::Platform {
            worked.push((super::scene::PLATFORM_KEY, Worked::Platform));
        }
    }
    if let Some(slider) = &element.slider {
        worked.push((primer_plan::property::words::CONTROL_VALUE, Worked::Content(slider.value.expr())));
        worked.push((primer_plan::property::words::CONTROL_MIN, Worked::Content(slider.min.expr())));
        worked.push((primer_plan::property::words::CONTROL_MAX, Worked::Content(slider.max.expr())));
        if let Some(step) = &slider.step {
            worked.push((primer_plan::property::words::CONTROL_STEP, Worked::Content(step.expr())));
        }
        worked.push((
            primer_plan::property::words::CONTROL_SLIDER_PROGRESS,
            Worked::SliderProgress { value: slider.value.expr(), min: slider.min.expr(), max: slider.max.expr() },
        ));
        if let Some(label) = element.label() {
            worked.push((primer_plan::property::words::CONTROL_LABEL, Worked::Content(label)));
        }
        if let Some(disabled) = disabled_expr {
            worked.push((primer_plan::property::words::CONTROL_DISABLED, Worked::Content(disabled)));
        }
        if slider.appearance == primer_plan::field::Appearance::Platform {
            worked.push((super::scene::PLATFORM_KEY, Worked::Platform));
        }
    }
    if let Some(progress) = &element.progress {
        worked.push((
            primer_plan::property::words::CONTROL_PROGRESS_FILL,
            Worked::ProgressFill { value: progress.value.expr(), max: progress.max.expr() },
        ));
        worked.push((
            primer_plan::property::words::CONTROL_PROGRESS_VALUE,
            Worked::ProgressValue { value: progress.value.expr(), max: progress.max.expr() },
        ));
    }
    if let Some(select) = &element.select {
        worked.push((primer_plan::property::words::CONTROL_VALUE, Worked::Content(select.value.expr())));
        if let Some(placeholder) = &select.placeholder {
            worked.push((primer_plan::property::words::CONTROL_PLACEHOLDER, Worked::Content(placeholder.expr())));
        }
        if let Some(label) = element.label() {
            worked.push((primer_plan::property::words::CONTROL_LABEL, Worked::Content(label)));
        }
        if let Some(disabled) = disabled_expr {
            worked.push((primer_plan::property::words::CONTROL_DISABLED, Worked::Content(disabled)));
        }
        let mut options = Vec::new();
        let mut guards = Vec::new();
        collect_static_select_options(meter, &element.children, &mut guards, &mut options);
        worked.push((
            primer_plan::property::words::CONTROL_SELECT_DISPLAY,
            Worked::SelectDisplay {
                value: select.value.expr(),
                placeholder: select.placeholder.as_ref().map(|p| p.expr()),
                options,
            },
        ));
        if select.appearance == primer_plan::field::Appearance::Platform {
            worked.push((super::scene::PLATFORM_KEY, Worked::Platform));
        }
    }
    if let Some(option) = &element.option {
        worked.push((primer_plan::property::words::CONTROL_OPTION_VALUE, Worked::Content(option.value.expr())));
        worked.push((primer_plan::property::words::CONTROL_OPTION_LABEL, Worked::Content(option.label.expr())));
        if let Some(disabled) = disabled_expr {
            worked.push((primer_plan::property::words::CONTROL_OPTION_DISABLED, Worked::Content(disabled)));
        }
    }
    if let Some(canvas) = &element.canvas {
        for input in meter.each(&canvas.inputs) {
            let crate::checked::CanvasInputValue::Value(shown) = &input.value else {
                continue;
            };
            if look::canvas_input_fixed(meter, tokens, input, inherits).is_some() {
                continue;
            }
            if input.kind == crate::checked::CanvasInputKind::Color {
                worked.push((input.name.text.as_str(), Worked::CanvasColor(shown)));
            } else if let Shown::Bound(expr) | Shown::Fixed(expr) = shown {
                worked.push((input.name.text.as_str(), Worked::Content(expr)));
            }
        }
    }
    if let Some(shader) = &element.shader {
        for (key, opt) in [
            (words::PAUSED, &shader.paused),
            (words::SHADER_TIME_SCALE, &shader.time_scale),
            (words::SHADER_RESOLUTION_SCALE, &shader.resolution_scale),
            (words::SHADER_DEPTH, &shader.depth),
        ] {
            if let Some(Shown::Bound(expr)) = opt {
                worked.push((key, Worked::Content(expr)));
            }
        }
        for input in meter.each(&shader.inputs) {
            match &input.value {
                crate::checked::ShaderInputValue::Value(shown) => {
                    if look::shader_input_fixed(meter, tokens, input, inherits).is_some() {
                        continue;
                    }
                    if input.kind == crate::checked::ShaderInputKind::Color {
                        worked.push((input.binding_key.as_str(), Worked::CanvasColor(shown)));
                    } else if let Shown::Bound(expr) | Shown::Fixed(expr) = shown {
                        worked.push((input.binding_key.as_str(), Worked::Content(expr)));
                    }
                }
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    worked.push((input.binding_key.as_str(), Worked::Content(expr)));
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    for effect in meter.each(&element.shader_effects) {
        for (key, opt) in [
            (super::scene::SHADER_EFFECT_ENABLED_KEY, &effect.enabled),
            (super::scene::SHADER_EFFECT_MAX_SAMPLE_OFFSET_KEY, &effect.max_sample_offset),
            (super::scene::SHADER_EFFECT_PAUSED_KEY, &effect.paused),
            (super::scene::SHADER_EFFECT_TIME_SCALE_KEY, &effect.time_scale),
            (super::scene::SHADER_EFFECT_RESOLUTION_SCALE_KEY, &effect.resolution_scale),
        ] {
            if let Some(Shown::Bound(expr)) = opt {
                worked.push((key, Worked::Content(expr)));
            }
        }
        for input in meter.each(&effect.inputs) {
            match &input.value {
                crate::checked::ShaderInputValue::Value(shown) => {
                    if look::shader_input_fixed(meter, tokens, input, inherits).is_some() {
                        continue;
                    }
                    if input.kind == crate::checked::ShaderInputKind::Color {
                        worked.push((input.binding_key.as_str(), Worked::CanvasColor(shown)));
                    } else if let Shown::Bound(expr) | Shown::Fixed(expr) = shown {
                        worked.push((input.binding_key.as_str(), Worked::Content(expr)));
                    }
                }
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    worked.push((input.binding_key.as_str(), Worked::Content(expr)));
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    if let Some(paint) = &element.shader_paint
        && !super::scene::svg_paint_skips_all_shapes(meter, element, paint)
    {
        for (key, opt) in [
            (super::scene::SHADER_PAINT_OPACITY_KEY, &paint.opacity),
            (super::scene::SHADER_PAINT_PAUSED_KEY, &paint.paused),
            (super::scene::SHADER_PAINT_TIME_SCALE_KEY, &paint.time_scale),
        ] {
            if let Some(Shown::Bound(expr)) = opt {
                worked.push((key, Worked::Content(expr)));
            }
        }
        for input in meter.each(&paint.inputs) {
            match &input.value {
                crate::checked::ShaderInputValue::Value(shown) => {
                    if look::shader_input_fixed(meter, tokens, input, inherits).is_some() {
                        continue;
                    }
                    if input.kind == crate::checked::ShaderInputKind::Color {
                        worked.push((input.binding_key.as_str(), Worked::CanvasColor(shown)));
                    } else if let Shown::Bound(expr) | Shown::Fixed(expr) = shown {
                        worked.push((input.binding_key.as_str(), Worked::Content(expr)));
                    }
                }
                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                    worked.push((input.binding_key.as_str(), Worked::Content(expr)));
                }
                crate::checked::ShaderInputValue::Vec(_)
                | crate::checked::ShaderInputValue::Image(_)
                | crate::checked::ShaderInputValue::Video(_) => {}
            }
        }
    }
    if let Some(model) = &element.model3d
        && !matches!(model.source, crate::checked::Model3dSource::Empty)
    {
        for (key, opt) in [
            (words::MODEL3D_YAW, &model.yaw),
            (words::MODEL3D_PITCH, &model.pitch),
            (words::MODEL3D_DISTANCE, &model.distance),
            (words::MODEL3D_FOV, &model.fov),
            (words::MODEL3D_ORBIT, &model.orbit),
            (words::MODEL3D_AUTO_ROTATE, &model.auto_rotate),
            (words::MODEL3D_EXPOSURE, &model.exposure),
            (words::MODEL3D_CLIP, &model.clip),
            (words::MODEL3D_CLIP_TIME, &model.clip_time),
            (words::PAUSED, &model.paused),
            (words::MODEL3D_SHADOW, &model.shadow),
        ] {
            if let Some(Shown::Bound(expr)) = opt {
                worked.push((key, Worked::Content(expr)));
            }
        }
    }
    if let Some(scene3d) = &element.scene3d {
        if let Some(crate::checked::Scene3dEnvironment::Bound(expr)) = &scene3d.environment {
            worked.push((words::MODEL3D_ENVIRONMENT, Worked::Scene3dEnvironment(expr)));
        }
        for (key, opt) in [ // unmetered: fixed four scene3d settings
            (words::PAUSED, &scene3d.paused),
            (words::SHADER_TIME_SCALE, &scene3d.time_scale),
            (words::MODEL3D_EXPOSURE, &scene3d.exposure),
            (words::SHADER_RESOLUTION_SCALE, &scene3d.resolution_scale),
        ] {
            if let Some(Shown::Bound(expr)) = opt {
                worked.push((key, Worked::Content(expr)));
            }
        }
        for input in meter.each(&scene3d.inputs) {
            let crate::checked::Scene3dInputValue::Value(shown) = &input.value else {
                continue;
            };
            if look::scene3d_input_fixed(meter, tokens, input, inherits).is_some() {
                continue;
            }
            if input.kind == crate::checked::Scene3dInputKind::Color {
                worked.push((input.name.text.as_str(), Worked::CanvasColor(shown)));
            } else if let Shown::Bound(expr) | Shown::Fixed(expr) = shown {
                worked.push((input.name.text.as_str(), Worked::Content(expr)));
            }
        }
    }
    if let Some(app) = element.app.as_deref() {
        for attr in meter.each(&app.data_attrs) {
            if look::app_data_attr_fixed(meter, attr).is_some() {
                continue;
            }
            if let Shown::Bound(expr) | Shown::Fixed(expr) = &attr.value {
                worked.push((attr.binding_key.as_str(), Worked::Content(expr)));
            }
        }
    }
    for attribute in meter.each(&element.attributes) {
        if let Writer::Machine(look) = look::attribute(meter, tokens, element, attribute, inherits) {
            worked.push((attribute.name.text.as_str(), look));
        }
    }
    // A text that switches between faces as the view runs: the machine
    // writes its weight and slant, and the scene draws it in the face they
    // match.
    if let FaceDecl::Running { slant, .. } = &element.face {
        let weight = meter.each(&element.attributes).find(|attribute| attribute.name.text == words::FONT_WEIGHT);
        worked.push((words::FACE_KEY, Worked::Face { weight, slant: slant.as_ref() }));
    }
    if let Some(multi) = &element.picture_choices {
        for choice in meter.each(&multi.choices) {
            worked.push((choice.key.as_str(), Worked::PictureChoice { expr: &multi.expr, path: choice.picture.path.as_str() }));
        }
    }
    if let Some(runtime) = &element.runtime_picture {
        worked.push((words::IMAGE_ASSET_KEY, Worked::Content(&runtime.expr)));
    }
    if let Some(video) = &element.video
        && !matches!(video.source, crate::checked::VideoSource::Empty)
    {
        if let Some(Shown::Bound(expr)) = &video.paused {
            worked.push((words::PAUSED, Worked::Content(expr)));
        }
        if let Some(Shown::Bound(expr)) = &video.muted {
            worked.push((words::MUTED, Worked::Content(expr)));
        }
        if let Some(Shown::Bound(expr)) = &video.looping {
            worked.push((words::LOOP, Worked::Content(expr)));
        }
        if let Some(Shown::Bound(expr)) = &video.volume {
            worked.push((words::VOLUME, Worked::Content(expr)));
        }
        if let Some(Shown::Bound(expr)) = &video.playback_rate {
            worked.push((words::PLAYBACK_RATE, Worked::Content(expr)));
        }
        if let Some(Shown::Bound(expr)) = &video.current_time {
            worked.push((words::CURRENT_TIME, Worked::Content(expr)));
        }
        match &video.source {
            crate::checked::VideoSource::Choices(expr, _) | crate::checked::VideoSource::Runtime(expr) => {
                worked.push((words::VIDEO_ASSET_KEY, Worked::Content(expr)));
            }
            crate::checked::VideoSource::One(_) | crate::checked::VideoSource::Empty => {}
        }
        match &video.poster {
            Some(crate::checked::VideoPoster::Choices(expr, _) | crate::checked::VideoPoster::Runtime(expr)) => {
                worked.push((words::VIDEO_POSTER_ASSET_KEY, Worked::Content(expr)));
            }
            _ => {}
        }
    }
    for (key, expr) in meter.each(semantics::worked(meter, element)) {
        worked.push((key, Worked::Content(expr)));
        // A field's focus a `disabled=` worked out refuses, beside the
        // host's placing it.
        if key == words::DISABLED
            && let Some(input) = &element.input
        {
            worked.push((
                super::scene::FIELD_FOCUS_KEY,
                Worked::FieldFocus { disabled: expr, platform: input.appearance == primer_plan::field::Appearance::Platform },
            ));
        }
    }
    // A text's label the machine writes is what its record is read as:
    // the label, else its words.
    if let Some((label, words)) = semantics::spoken(meter, element) {
        for (key, worked) in meter.each(worked.iter_mut()) {
            if *key == words::LABEL {
                *worked = Worked::Spoken { label, words: words.clone() };
            }
        }
    }
    worked.extend(semantics::hiding(heard, at)); // unmetered: two at most
    worked
}

/// One property of the look an element's binding works out: `property`
/// of the element at `at` in its view's order, a `tag`, whose view's
/// colors are `inks`.
/// How a color look resolves the device's `EnvField::Dark` when no local
/// `color-scheme` fixes it: live from the environment inside a binding, or
/// fixed to light/dark inside an `ArmProp` (which cannot execute `Instr::Env`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SchemeSource {
    Live,
    FixedEnv(bool),
}

#[derive(Clone, Copy)]
struct Looked<'v, 'p> {
    property: &'static Property,
    tag: &'p str,
    inks: &'v Inks<'p>,
    at: usize,
    scheme_source: SchemeSource,
}

impl Looked<'_, '_> {
    fn inherits(&self) -> Option<Inherits<'_>> {
        self.inks.of(self.at)
    }
}

/// Reads an inherited `color` prop (`Option<Text>`), falling back to
/// [`look::INITIAL_COLOR`] when `none` (e.g. a top-level route or standalone
/// preview).
fn read_inherited_color(code: &mut Code<'_>, prop: u16, ty: &Ty) {
    let none = code.label();
    let end = code.label();
    let opt = Ty::Optional(Box::new(Ty::Text));
    code.of(Instr::Prop(prop), &opt);
    code.jump_if_none(none);
    code.jump(end);
    code.place(none);
    code.constant(Value::text(look::INITIAL_COLOR.to_string()), ty);
    code.place(end);
}

/// Reads a component's inherited `color` (and optional `color_dark` channel)
/// under `source`, emitting `EnvField::Dark` only when `source` is
/// [`SchemeSource::Live`] and a separate `color_dark` channel exists.
fn read_inherited_color_pair(code: &mut Code<'_>, color_prop: u16, color_dark_prop: Option<u16>, source: SchemeSource, ty: &Ty) {
    match (color_dark_prop, source) {
        (Some(dark_prop), SchemeSource::Live) => {
            let light = code.label();
            let end = code.label();
            code.i(Instr::Env(EnvField::Dark));
            code.jump_if_false(light);
            read_inherited_color(code, dark_prop, ty);
            code.jump(end);
            code.place(light);
            read_inherited_color(code, color_prop, ty);
            code.place(end);
        }
        (Some(dark_prop), SchemeSource::FixedEnv(true)) => read_inherited_color(code, dark_prop, ty),
        _ => read_inherited_color(code, color_prop, ty),
    }
}

/// Reads an inherited `color-scheme` dark flag prop (`Option<Bool>`), falling
/// back to [`EnvField::Dark`] (live) or a constant bool (inside `ArmProp`).
fn read_inherited_dark(code: &mut Code<'_>, prop: u16, source: SchemeSource) {
    let none = code.label();
    let end = code.label();
    let opt = Ty::Optional(Box::new(Ty::Boolean));
    code.of(Instr::Prop(prop), &opt);
    code.jump_if_none(none);
    code.jump(end);
    code.place(none);
    match source {
        SchemeSource::Live => code.i(Instr::Env(EnvField::Dark)),
        SchemeSource::FixedEnv(dark) => code.i(Instr::Bool(dark)),
    }
    code.place(end);
}

/// A color with a light and a dark value, which follows the inherited scheme
/// prop when `dark_prop` is set, else `source`: its dark value while dark,
/// else its light one, as `ty`.
fn schemed(code: &mut Code<'_>, colors: &Colors, dark_prop: Option<u16>, source: SchemeSource, ty: &Ty) {
    match (dark_prop, source) {
        (Some(prop), fallback) => read_inherited_dark(code, prop, fallback),
        (None, SchemeSource::Live) => code.i(Instr::Env(EnvField::Dark)),
        (None, SchemeSource::FixedEnv(dark)) => {
            code.constant(Value::text(colors.of(if dark { Scheme::Dark } else { Scheme::Light }).to_string()), ty);
            return;
        }
    }
    let light = code.label();
    let end = code.label();
    code.jump_if_false(light);
    code.constant(Value::text(colors.of(Scheme::Dark).to_string()), ty);
    code.jump(end);
    code.place(light);
    code.constant(Value::text(colors.of(Scheme::Light).to_string()), ty);
    code.place(end);
}

/// What lays out the elements of a flex box: a `scroll`, a block, lays
/// out none (`scroll.look`), and an `input` places its own line
/// (`input.look`).
const FLEX_ONLY: &[&str] = &["gap", "row-gap", "column-gap", "flex-direction", "flex-wrap", "justify-content", "align-items", "align-content"];

/// The attribute of `element` named `name`, written on it or given by its
/// style: `None` when neither gives it.
fn written<'e>(meter: &Meter, element: &'e ElementDecl, name: &str) -> Option<&'e AttributeDecl> {
    meter.each(&element.attributes).find(|attribute| attribute.name.text == name && !matches!(attribute.value, Shown::Unset))
}

/// The number `shown` is when it is written out: `None` for anything else,
/// a value worked out as the view runs among them.
fn number(shown: &Shown) -> Option<f64> {
    let Shown::Fixed(expr) = shown else { return None };
    match &expr.kind {
        ExprKind::Number(number) => Some(*number),
        ExprKind::Negative(inner) => match &inner.kind {
            ExprKind::Number(number) => Some(-number),
            _ => None,
        },
        ExprKind::Text(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// The word `shown` is when it is written out: `column`.
fn word(shown: &Shown) -> Option<&str> {
    match shown {
        Shown::Keyword(word) => Some(word.trim()),
        Shown::Fixed(Expr { kind: ExprKind::Text(text), .. }) => Some(text.trim()),
        _ => None,
    }
}

/// The way `element` lays out what it holds when it is a flex box: its
/// own `flex-direction` when it writes one, `None` when that is worked out
/// as the view runs, and its tag's otherwise. `None` for a block too.
pub(super) fn direction<'e>(meter: &Meter, element: &'e ElementDecl) -> Option<Option<&'e str>> {
    let (_, own) = look::layout(&element.tag.text);
    let own = own?;
    Some(match written(meter, element, "flex-direction") {
        Some(attribute) => word(&attribute.value),
        None => Some(own),
    })
}

/// What `attribute` of `element` shows as the emitter decides it
/// ([`AttributeDecl::held`]): its `:disabled` part's value where the
/// element's `disabled=` is written out as `true`, its own value where
/// that is `false` or not given, and `None` where `disabled=` is worked
/// out as the view runs and the part may show instead. Then the value is
/// worked out as the view runs, which the reads that follow a height to a
/// `scroll` take as giving one, as they take any such value.
fn shows<'e>(element: &'e ElementDecl, attribute: &'e AttributeDecl) -> Option<&'e Shown> {
    match attribute.held(element.disabled.as_ref()) {
        (value, None) => Some(value),
        (_, Some(_)) => None,
    }
}

/// The value of `element`'s `name` that it holds ([`shows`]), written on it
/// or given by its style, for the reads that follow a height to a
/// `scroll`: `None` when it holds none of its own (none is given, or it
/// shows the starting value), `Some(None)` when it is worked out as the
/// view runs.
fn holds<'e>(meter: &Meter, element: &'e ElementDecl, name: &str) -> Option<Option<&'e Shown>> {
    let attribute = meter.each(&element.attributes).find(|attribute| attribute.name.text == name)?;
    match shows(element, attribute) {
        Some(Shown::Unset) => None,
        shown => Some(shown),
    }
}

/// [`direction`] as `element` holds its `flex-direction` ([`holds`]).
fn runs<'e>(meter: &Meter, element: &'e ElementDecl) -> Option<Option<&'e str>> {
    let (_, own) = look::layout(&element.tag.text);
    let own = own?;
    Some(match holds(meter, element, "flex-direction") {
        Some(shown) => shown.and_then(word),
        None => Some(own),
    })
}

/// Whether a `spacer` whose look and placement are its `own` attributes
/// and those a use of it is `given` (none for an element), in `parent`
/// (`None` at the top of a view, whose artboard lays out as a column),
/// takes its starting grow, [`look::SPACER_GROW`]: unless one of them
/// gives `flex`, `flex-grow` or a size on the parent's main axis, which
/// wins, in any part of its style. A parent whose direction is
/// worked out as the view runs may run either way, so a `width` or a
/// `height` wins there. A block has no main axis, and the grow means
/// nothing in it, as a written one does.
pub(super) fn starts_growing(meter: &Meter, own: &[AttributeDecl], given: &[AttributeDecl], parent: Option<&ElementDecl>) -> bool {
    starts_growing_with(meter, own, &[], given, parent)
}

/// Like [`starts_growing`], also inspecting intermediate single-use wrapper
/// placement attributes (`inner_uses`).
pub(super) fn starts_growing_with(
    meter: &Meter,
    own: &[AttributeDecl],
    inner_uses: &[&UseDecl],
    given: &[AttributeDecl],
    parent: Option<&ElementDecl>,
) -> bool {
    let main: &[&str] = match parent.map(|parent| direction(meter, parent)) {
        None => &["height"],
        Some(None) => &[],
        Some(Some(None)) => &["width", "height"],
        Some(Some(Some(direction))) if direction.starts_with("row") => &["width"],
        Some(Some(Some(_))) => &["height"],
    };
    let owns = |name: &str| name == "flex" || name == "flex-grow" || main.contains(&name); // unmetered: two words and at most two sizes
    !(meter.each(own).any(|attribute| owns(attribute.name.text.as_str()))
        || meter.each(inner_uses).any(|used| meter.each(&used.attributes).any(|attribute| owns(attribute.name.text.as_str())))
        || meter.each(given).any(|attribute| owns(attribute.name.text.as_str())))
}

/// Whether a height reaches an element from outside it, so that a
/// `scroll` it is, or is in, is no taller than that height; and when none
/// does, why, at the element where the chain of elements it would come
/// through stops ([`height_from_outside`]).
#[derive(Clone, Copy)]
enum Outside<'p> {
    /// A height reaches it.
    Given,
    /// A limit reaches it and no height does: its own `max-height`, or one
    /// it keeps to by shrinking or by a `row`'s stretch. A `scroll` it is
    /// is no taller than the limit, so it scrolls; an element in it keeps
    /// to the limit only by shrinking, as growing has no known height to
    /// share and a percent is a share of no known height.
    AtMost,
    /// Nothing gives it one.
    Nothing,
    /// It grows with `flex` in a column whose height does not come from
    /// outside, so the column has none to share.
    NoShare,
    /// It grows or shrinks in a column with no `min-height`, so its
    /// smallest height is what it holds and it grows to fit that.
    Grows,
    /// Its `name`, a `height`, `max-height` or `flex-basis` written as
    /// `share` percent, is a share of the height of the `of` it is in,
    /// which has none.
    Percent { name: &'p str, share: f64, of: &'p str },
    /// It is in a `row` whose height does not come from outside.
    Row,
}

/// How an element grows and shrinks in a flex box, from `flex`,
/// `flex-grow`, `flex-shrink` and `flex-basis` in the order written
/// ([`flexes`]).
struct Flexes {
    /// Its grow is above zero.
    grows: bool,
    /// Its shrink is not zero: 1 unless written, and `flex=N` shrinks by
    /// 1.
    shrinks: bool,
    /// Its basis is a length, zero points included. `flex=N` grows from a
    /// basis of 0%, which is no length.
    basis: bool,
    /// The share its basis is when that is a `flex-basis` written in
    /// percent above 0%: a length only of a height that reaches the
    /// element it is in.
    share: Option<f64>,
    /// Its basis is the starting `auto`, the size of what it holds: no
    /// `flex-basis` and no `flex=N`, whose basis is 0%.
    automatic: bool,
}

/// [`Flexes`] of `element`, from the values it holds ([`shows`]). A value
/// worked out as the view runs may grow it, shrink it or give it a length,
/// so it does each, and its basis is not automatic. `unset`, which a
/// style's `:disabled` part leaves on an element while the part does not
/// hold, sets the starting value back.
fn flexes(meter: &Meter, element: &ElementDecl) -> Flexes {
    let (mut grow, mut shrink, mut basis, mut share, mut automatic) = (Some(0.0), Some(1.0), Some(false), None, true);
    for attribute in meter.each(&element.attributes) {
        let shown = shows(element, attribute);
        let unset = matches!(shown, Some(Shown::Unset));
        let factor = shown.and_then(number);
        match attribute.name.text.as_str() {
            "flex" if unset => (grow, shrink, basis, share, automatic) = (Some(0.0), Some(1.0), Some(false), None, true),
            "flex" => (grow, shrink, basis, share, automatic) = (factor, factor.map(|_| 1.0), factor.map(|_| false), None, false),
            "flex-grow" => grow = if unset { Some(0.0) } else { factor },
            "flex-shrink" => shrink = if unset { Some(1.0) } else { factor },
            "flex-basis" => {
                basis = shown.and_then(basis_length);
                share = match shown {
                    Some(Shown::Percent(part)) if *part != 0.0 => Some(*part),
                    _ => None,
                };
                automatic = unset;
            }
            _ => {}
        }
    }
    Flexes { grows: grow.is_none_or(|grow| grow > 0.0), shrinks: shrink.is_none_or(|shrink| shrink > 0.0), basis: basis.is_none_or(|length| length), share, automatic }
}

/// Whether a height reaches the element placed at `at` of `placed` from
/// outside it, worked out from the component's root down through each
/// element it is in ([`outside_of`]): [`Outside::Given`], a limit
/// ([`Outside::AtMost`]), or why neither.
fn height_from_outside<'p>(meter: &Meter, at: usize, placed: &[Placed<'p>]) -> Outside<'p> {
    // The element and those it is in, the root last.
    let mut chain = Vec::new();
    let mut up = Some(at);
    while let Some(one) = up {
        meter.charge(1);
        chain.push(one);
        up = placed.get(one).and_then(|one| one.parent);
    }
    let mut outside = None;
    for &one in meter.each(chain.iter().rev()) {
        outside = Some(outside_of(meter, placed, one, outside));
    }
    outside.unwrap_or(Outside::Nothing)
}

/// Whether a height reaches the element placed at `at` of `placed` from
/// outside it, given whether one reaches the element it is in (`parent`,
/// `None` at the component's root). One does when:
/// - it has a `height` in points, or worked out as the view runs; in
///   percent, only when one reaches the element it is in, or at the root,
///   as the artboard's height is known;
/// - it has an `aspect-ratio` other than 0;
/// - it floats in a `stack` with both `top` and `bottom`;
/// - it is in a column (or is the `stack`'s child that lays out as in
///   one), its `flex-basis` is a length and its smallest height is not
///   what it holds: a `min-height` is written, or it is a `scroll`, whose
///   automatic minimum is zero; in percent, only when one reaches the
///   column;
/// - it is in a column that one reaches, its smallest height is not what
///   it holds, and it shrinks, or it grows from a basis that is not
///   automatic (`flex=N` grows from 0%, or a `flex-basis` is written):
///   growing shares out only the room left over its basis, and an
///   automatic basis is what it holds, so with no shrinking it stays as
///   tall as that;
/// - it is in a `row` that one reaches and the row stretches it: neither
///   its `align-self` nor the row's `align-items` places it otherwise;
/// - it is in a flex box whose direction is worked out as the view runs,
///   which may run either way.
///
/// A limit reaches it ([`Outside::AtMost`]) when no height does and it has
/// a `max-height` (a percent one as a `height` in percent is), or it is in
/// a column that a limit reaches, it shrinks and its smallest height is
/// not what it holds, or a `row` that a limit reaches stretches it. A
/// column with only a limit has no known height: growing without
/// shrinking keeps to none, and a percent in it is a share of none.
///
/// A flex property counts only on the axis it acts on: in a `row`,
/// `flex`, `flex-grow`, `flex-shrink` and `flex-basis` size its width,
/// and only the row's stretch gives it a height. A root's `flex` gives it
/// none: the artboard does not share its height with it. In a block,
/// `flex` and `flex-basis` mean nothing. Each value read is the one the
/// element shows as it is drawn, a style's `:disabled` part included
/// ([`holds`], [`flexes`]). A value worked out as the view runs may give a
/// height, so it does.
fn outside_of<'p>(meter: &Meter, placed: &[Placed<'p>], at: usize, parent: Option<Outside<'p>>) -> Outside<'p> {
    let Some(one) = placed.get(at) else { return Outside::Nothing };
    let element = one.element;
    let holder = one.parent.and_then(|parent| placed.get(parent)).map(|holder| holder.element);
    let known = parent.is_none_or(|parent| matches!(parent, Outside::Given));
    let mut percent = None;
    // Its own `max-height`: a limit, not a height.
    let mut limit = false;
    // unmetered: two names
    for name in ["height", "max-height"] {
        let Some(shown) = holds(meter, element, name) else { continue };
        match (shown, holder) {
            (Some(Shown::Percent(share)), Some(of)) if !known => {
                percent = percent.or(Some(Outside::Percent { name, share: *share, of: of.tag.text.as_str() }));
            }
            _ if name == "max-height" => limit = true,
            _ => return Outside::Given,
        }
    }
    if holds(meter, element, "aspect-ratio").is_some_and(|shown| shown.and_then(number) != Some(0.0)) {
        return Outside::Given;
    }
    let limited = |rest: Outside<'p>| if limit { Outside::AtMost } else { rest };
    let (Some(holder), Some(parent)) = (holder, parent) else { return limited(percent.unwrap_or(Outside::Nothing)) };
    let least = element.tag.text == "scroll" || holds(meter, element, "min-height").is_some();
    let flex = flexes(meter, element);
    let rest = if holder.tag.text == "stack" && !flows(meter, holder, element) {
        let pinned = holds(meter, element, "top").is_some() && holds(meter, element, "bottom").is_some();
        if pinned { Outside::Given } else { Outside::Nothing }
    } else {
        match runs(meter, holder) {
            // A block: `flex` and `flex-basis` mean nothing.
            None => Outside::Nothing,
            Some(None) => Outside::Given,
            Some(Some(way)) if way.starts_with("row") => {
                let across = |at: &'p ElementDecl, name: &str| holds(meter, at, name).map(|shown| shown.and_then(word));
                let stretched = match across(element, "align-self") {
                    Some(Some("stretch") | None) => true,
                    None | Some(Some("auto")) => !matches!(across(holder, "align-items"), Some(Some(items)) if items != "stretch"),
                    Some(Some(_)) => false,
                };
                match parent {
                    _ if !stretched => Outside::Nothing,
                    Outside::Nothing => Outside::Row,
                    parent => parent,
                }
            }
            // A column, where `flex-basis` is a height.
            Some(Some(_)) if flex.basis && least && (known || flex.share.is_none()) => Outside::Given,
            Some(Some(_)) => {
                if let Some(share) = flex.share.filter(|_| flex.basis && least) {
                    percent = percent.or(Some(Outside::Percent { name: "flex-basis", share, of: holder.tag.text.as_str() }));
                }
                match parent {
                    _ if !(flex.grows || flex.shrinks) => Outside::Nothing,
                    _ if !least => Outside::Grows,
                    Outside::Nothing if flex.grows => Outside::NoShare,
                    // Growing from what it holds, with no shrinking.
                    Outside::Given if !flex.shrinks && flex.automatic => Outside::Nothing,
                    // Growing in a column with only a limit, which has no
                    // known height to share.
                    Outside::AtMost if !flex.shrinks => Outside::Nothing,
                    parent => parent,
                }
            }
        }
    };
    match rest {
        Outside::Given => Outside::Given,
        Outside::AtMost => Outside::AtMost,
        rest => limited(percent.unwrap_or(rest)),
    }
}

/// Whether a `flex-basis` is a length: points, or a share of the container
/// above 0%. `None` when it is worked out as the view runs. A share is a
/// length only of a container's height that comes from outside it, which
/// [`outside_of`] asks of the element the basis is written on
/// ([`Flexes::share`]).
fn basis_length(shown: &Shown) -> Option<bool> {
    match shown {
        Shown::Percent(share) => Some(*share != 0.0),
        Shown::Length(_) => Some(true),
        Shown::Unset => Some(false),
        Shown::Fixed(_) => number(shown).map(|_| true),
        _ => None,
    }
}

/// Whether `element` is the child of `stack` that lays out as in a
/// column: the first element or use written straight under it with no
/// pin. Every other child floats over it.
fn flows(meter: &Meter, stack: &ElementDecl, element: &ElementDecl) -> bool {
    let pinned = |attributes: &[AttributeDecl]| meter.each(attributes).any(|attribute| words::PINS.contains(&attribute.name.text.as_str())); // unmetered: four words
    let first = meter.each(&stack.children).find(|node| match node {
        ViewNode::Element(child) => !pinned(&child.attributes),
        ViewNode::Use(used) => !used.placement_carrier && !pinned(&used.attributes),
        ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => false,
    });
    matches!(first, Some(ViewNode::Element(child)) if std::ptr::eq(child, element))
}

/// Where a refusal of `attribute` of `element` is written: at the
/// attribute when it is the element's own, at the element's tag when its
/// style gives it.
fn written_at(element: &ElementDecl, attribute: &AttributeDecl) -> Span {
    let own = element.span.start <= attribute.span.start && attribute.span.end <= element.span.end;
    if own { attribute.span } else { element.tag.span }
}

impl<'p> Emit<'p> {
    /// The scene rows of `component`'s view, its plan row `id`. A
    /// component with no view has no rows and no artboard, unless it is
    /// `used` in a view: then its artboard is empty.
    pub(super) fn view(&mut self, component: &'p ComponentDecl, id: ComponentId, used: bool, cx: &Cx<'p>) {
        if component.view.is_empty() && !used {
            return;
        }
        let mut placed = Vec::new();
        let mut uses = Vec::new();
        let mut regions = Vec::new();
        let root = ObjectId(0);
        let program = self.program;
        let checked = crate::checked::ComponentId(self.m().each(&program.components).position(|one| std::ptr::eq(one, component)).unwrap_or(usize::MAX));
        let component_made = self.component_made(checked, component);
        let created = self.created_arms(checked, component);
        let inherited = self.inherited_props.get(checked.0).copied().unwrap_or_default();
        let inks = look::inks(
            self.m(),
            &program.tokens,
            &program.keyframes,
            &component.view,
            inherited.color.is_some(),
            inherited.dark.is_some(),
            &|_| component_made,
            &|node| created.has(node),
        );
        let heard = semantics::heard(self.m(), program, &component.view);
        // In the view's file, for a refusal of a node ([`Self::node`]).
        self.at = (cx.file, component.span);
        let recording_host_tags: Vec<&'p crate::checked::HostTagDecl> = if self.for_recording && component.is_recording() {
            self.m()
                .each(&component.host_tags)
                .filter(|tag| tag.library == crate::library::RECORDING)
                .collect()
        } else {
            Vec::new()
        };
        let mut recording_tag_objects = vec![None; recording_host_tags.len()];
        let mut parts = Vec::new();
        let mut walk = Walk {
            checked,
            component_made,
            created: &created,
            made: MadeKind::None,
            arm_created: false,
            seats_next: false,
            seat: None,
            placed: &mut placed,
            parts: &mut parts,
            uses: &mut uses,
            regions: &mut regions,
            used,
            under: None,
            parent: None,
            flow_top: false,
            stack_mode: 0,
            in_keep: false,
            recording_host_tags: &recording_host_tags,
            recording_path: Vec::new(),
            recording_tag_objects: &mut recording_tag_objects,
        };
        if self.place(id, &component.view, root, None, &inks, &heard, &mut walk).is_err() {
            return;
        }
        if !recording_host_tags.is_empty() && self.m().each(&recording_tag_objects).any(Option::is_none) {
            let _ = self.fault("a recording tag whose place no view element holds");
            return;
        }
        self.emit_system_bars(component, id, root, cx);
        // Unconditional `1rem` sizer binding(s) for texts that omit
        // `font-size`. Made texts always bind on `ObjectId(0)` (root-anchored
        // made binding with `binding_targets`); file-held texts bind on
        // `ObjectId(0)` when the view has no made unsized texts, or on a
        // dedicated unconditional object when both routes hold unsized texts.
        let file_sizer = match (inks.has_unsized_file(), inks.has_unsized_made()) {
            (false, false) => None,
            (false, true) => {
                self.sizer_binding(id, root, component.span, cx);
                None
            }
            (true, false) => {
                self.sizer_binding(id, root, component.span, cx);
                Some(root)
            }
            (true, true) => {
                self.sizer_binding(id, root, component.span, cx);
                self.meter.charge(1);
                let file = self.b.object(id, "");
                self.sizer_binding(id, file, component.span, cx);
                Some(file)
            }
        };
        // Unconditional inherited `color` binding(s) for elements that follow
        // the component's inherited `color` prop, mirroring `file_sizer`.
        let file_ink = match (inherited.color, inks.has_inherited_color_file(), inks.has_inherited_color_made()) {
            (Some(prop), false, true) => {
                self.inherited_color_binding(id, root, component.span, cx, prop, inherited.color_dark);
                None
            }
            (Some(prop), true, false) => {
                self.inherited_color_binding(id, root, component.span, cx, prop, inherited.color_dark);
                Some(root)
            }
            (Some(prop), true, true) => {
                self.inherited_color_binding(id, root, component.span, cx, prop, inherited.color_dark);
                self.meter.charge(1);
                let file = self.b.object(id, "");
                self.inherited_color_binding(id, file, component.span, cx, prop, inherited.color_dark);
                Some(file)
            }
            _ => None,
        };
        for (at, one) in self.m().each(placed.iter().enumerate()) {
            let Some(inherits) = inks.of(at) else {
                let _ = self.fault("an element of the view with no color worked out");
                return;
            };
            self.look_refusals(one.element, inherits, cx);
            let above = one.parent.and_then(|parent| placed.get(parent)).map(|above| above.element);
            // A used component's top element is placed by the use.
            let placed_by_use = used && super::scene::alone(&component.view).is_some_and(|root| std::ptr::eq(root, one.element));
            self.motion_refusals(one.element, above, placed_by_use, inherits, cx);
            self.part_refusals(one.element, inherits, cx);
            self.scroll_refusals(at, &placed, cx);
            self.input_refusals(one.element, cx);
            let Some(object) = one.object else { continue };
            let mut bound_hidden = false;
            for (key, worked) in self.m().each(worked(self.m(), &program.tokens, one.element, inherits, &heard, at)) {
                match worked {
                    Worked::Content(expr) => self.binding(id, object, key, expr, cx),
                    Worked::Look { value, disabled } => self.look_binding(id, object, one.element, key, value, disabled, &inks, at, cx),
                    Worked::Spoken { label, words } => self.spoken_binding(id, object, key, label, &words, cx),
                    Worked::Placeholder { placeholder, value } => self.placeholder_binding(id, object, key, placeholder, value, cx),
                    Worked::Hidden { at, text } => {
                        let site_prop = (!text && one.parent.is_none()).then_some(inherited.hidden).flatten();
                        if site_prop.is_some() {
                            bound_hidden = true;
                        }
                        self.hidden_binding(id, object, key, &heard, at, text, site_prop, cx);
                    }
                    Worked::Platform => self.platform_binding(id, object, key, one.element.span, cx),
                    Worked::FieldFocus { disabled, platform } => self.field_focus_binding(id, object, key, disabled, platform, cx),
                    Worked::ToggleTrackBg(checked) => self.toggle_choice_binding(id, object, key, checked, "#34C759", "#E5E5EA", cx),
                    Worked::ToggleJustify(checked) => self.toggle_choice_binding(id, object, key, checked, "flex-end", "flex-start", cx),
                    Worked::SliderProgress { value, min, max } => self.slider_progress_binding(id, object, key, value, min, max, cx),
                    Worked::ProgressFill { value, max } => self.progress_fill_binding(id, object, key, value, max, cx),
                    Worked::ProgressValue { value, max } => self.progress_value_binding(id, object, key, value, max, cx),
                    Worked::SelectDisplay { value, placeholder, options } => self.select_display_binding(id, object, key, value, placeholder, &options, cx),
                    Worked::ButtonLabel { label, words } => self.button_label_binding(id, object, key, one.element.span, label, &words, cx),
                    Worked::Face { weight, slant } => self.face_binding(id, object, one.element, key, (weight, slant), &inks, at, cx),
                    Worked::CanvasColor(value) => self.canvas_color_binding(id, object, one.element, key, value, &inks, at, cx),
                    Worked::PictureChoice { expr, path } => self.picture_choice_binding(id, object, key, expr, path, cx),
                    Worked::Scene3dEnvironment(expr) => self.scene3d_environment_binding(id, object, key, expr, cx),
                }
            }
            if one.parent.is_none()
                && !bound_hidden
                && let Some(hidden_prop) = inherited.hidden
                && (semantics::read(one.element).record.is_none() || heard.row(at).is_none_or(|row| row.hidden.fixed() != Some(true)))
            {
                self.inherited_hidden_binding(id, object, one.element.span, hidden_prop, cx);
            }
            if one.parent.is_none()
                && let Some(stack_prop) = inherited.stack
            {
                self.inherited_stack_binding(id, object, one.element.span, one.element.tag.text.as_str(), stack_prop, one.flow_top, cx);
            }
            if let Some(shared) = &one.element.shared_element
                && super::moves::is_dynamic_shared_key(shared)
            {
                self.shared_element_binding(id, object, shared, cx);
            }
            if let Some(suppress_prop) = inherited.suppress_flight
                && let Some(key_str) = one.element.shared_element.as_ref().and_then(super::moves::static_shared_key)
                && let Some(flight_key) = self.component_flight_key(checked, key_str)
            {
                self.inherited_flight_key_binding(id, object, one.element.span, suppress_prop, flight_key, cx);
            }
        }
        for one in self.m().each(&uses) {
            self.placement_refusals(one.decl, cx);
            let Some(object) = one.object else { continue };
            for attribute in self.m().each(&one.decl.attributes) {
                if let Writer::Machine(Worked::Look { value, .. }) = look::placement(self.m(), &program.tokens, attribute) {
                    self.placement_binding(id, object, attribute, value, cx);
                }
            }
            if let Some(shared) = &one.decl.shared_element
                && super::moves::is_dynamic_shared_key(shared)
            {
                self.shared_element_binding(id, object, shared, cx);
            }
            let hidden_via_prop = one.placed && self.inherited_props.get(one.decl.component.0).is_some_and(|p| p.hidden.is_some());
            let empty_placed = one.placed && program.components.get(one.decl.component.0).is_some_and(|c| c.view.is_empty());
            if !empty_placed
                && !hidden_via_prop
                && let Some(hidden) = heard.hiding_of(self.m(), one.decl).filter(|hidden| hidden.fixed().is_none())
            {
                self.hidden_bound(id, object, semantics::HIDDEN_KEY, &heard, hidden, None, cx);
            }
            if one.placed
                && let Some(suppress_prop) = inherited.suppress_flight
                && let Some(key_str) = one.decl.shared_element.as_ref().and_then(super::moves::static_shared_key)
                && let Some(flight_key) = self.component_flight_key(checked, key_str)
            {
                self.inherited_flight_key_binding(id, object, one.decl.span, suppress_prop, flight_key, cx);
            }
        }
        let mut handlers = Vec::new();
        // What a part runs when its animation ends, heard as an element's
        // is.
        for one in self.m().each(&parts) {
            if let (Some(object), Some(ends)) = (one.object, one.element.animationend.as_ref()) {
                let event = super::scene::motion::ended_event(object);
                self.meter.charge(event.len());
                self.ended(id, object, component, ends, &event, cx);
            }
            if let (Some(object), Some(cued)) = (one.object, one.element.animationcue.as_ref()) {
                let event = super::scene::motion::cued_event(object);
                self.meter.charge(event.len());
                self.ended(id, object, component, cued, &event, cx);
            }
        }
        for one in self.m().each(&placed) {
            let Some(object) = one.object else { continue };
            // A press, a swipe gesture, what an `input`'s edits and Return run,
            // or a `video`'s playback events.
            let input = one.element.input.as_ref();
            let toggle = one.element.toggle.as_ref();
            let slider = one.element.slider.as_ref();
            let select = one.element.select.as_ref();
            let scroll = one.element.scroll.as_ref();
            let video = one.element.video.as_ref();
            let control_change = input
                .and_then(|input| input.change.as_ref())
                .or_else(|| toggle.and_then(|toggle| toggle.change.as_ref()))
                .or_else(|| slider.and_then(|slider| slider.change.as_ref()))
                .or_else(|| select.and_then(|select| select.change.as_ref()))
                .or_else(|| scroll.and_then(|scroll| scroll.change.as_ref()));
            let heard = [
                (words::TAP_EVENT, one.element.press.as_ref()),
                (primer_plan::BLUR_EVENT, one.element.blur.as_ref()),
                (primer_plan::DISMISS_EVENT, one.element.overlay.as_ref().and_then(|ov| ov.dismiss.as_ref())),
                (words::SWIPERIGHT, one.element.swiperight.as_ref()),
                (words::SWIPELEFT, one.element.swipeleft.as_ref()),
                (words::SWIPEUP, one.element.swipeup.as_ref()),
                (words::SWIPEDOWN, one.element.swipedown.as_ref()),
                (primer_plan::property::words::CHANGE, control_change),
                (primer_plan::property::words::SUBMIT, input.and_then(|input| input.submit.as_ref())),
                (words::VIDEO_ENDED, video.and_then(|video| video.ended.as_ref())),
                (words::VIDEO_PAUSE, video.and_then(|video| video.pause.as_ref())),
                (words::VIDEO_PLAYING, video.and_then(|video| video.playing.as_ref())),
                (words::VIDEO_TIMEUPDATE, video.and_then(|video| video.timeupdate.as_ref())),
                (words::VIDEO_DURATIONCHANGE, video.and_then(|video| video.durationchange.as_ref())),
            ];
            for (event, press) in heard { // unmetered: ten
                if let Some(press) = press
                    && let Some(handler) = self.handler(id, object, component, one.element, press, event, cx)
                {
                    if event == words::TAP_EVENT {
                        self.view_taps.insert((id, object), handler);
                    }
                    handlers.push((object, handler, event));
                }
            }
            if let Some(canvas) = one.element.canvas.as_ref() {
                for ev in self.m().each(&canvas.events) {
                    let Some(press) = ev.action.as_ref() else { continue };
                    let has_payload = ev.kind != crate::checked::Scene3dEventKind::None;
                    if let Some(handler) = self.handler_with_payload(
                        id,
                        object,
                        component,
                        one.element,
                        press,
                        ev.name.as_str(),
                        has_payload,
                        cx,
                    ) {
                        handlers.push((object, handler, ev.name.as_str()));
                    }
                }
            }
            if let Some(scene3d) = one.element.scene3d.as_ref() {
                for ev in self.m().each(&scene3d.events) {
                    let Some(press) = ev.action.as_ref() else { continue };
                    let has_payload = ev.kind != crate::checked::Scene3dEventKind::None;
                    if let Some(handler) = self.handler_with_payload(
                        id,
                        object,
                        component,
                        one.element,
                        press,
                        ev.name.as_str(),
                        has_payload,
                        cx,
                    ) {
                        handlers.push((object, handler, ev.name.as_str()));
                    }
                }
            }
            if let Some(app) = one.element.app.as_deref() {
                for ev in self.m().each(&app.events) {
                    if let Some(handler) = self.handler_with_payloads(
                        id,
                        object,
                        component,
                        one.element,
                        &ev.press,
                        ev.event.as_str(),
                        ev.payload_count,
                        cx,
                    ) {
                        handlers.push((object, handler, ev.event.as_str()));
                    }
                }
            }
            // What it runs when its animation ends: an engine event, which
            // its layer fires by the name it is heard by
            // ([`super::scene::motion::ended_event`]).
            if let Some(ends) = one.element.animationend.as_ref() {
                let event = super::scene::motion::ended_event(object);
                self.meter.charge(event.len());
                self.ended(id, object, component, ends, &event, cx);
            }
            // What it runs at its block's cue: an engine event, which its
            // timeline's callback key fires by the name it is heard by
            // ([`super::scene::motion::cued_event`]).
            if let Some(cued) = one.element.animationcue.as_ref() {
                let event = super::scene::motion::cued_event(object);
                self.meter.charge(event.len());
                self.ended(id, object, component, cued, &event, cx);
            }
            if let Some(ends) = one.element.transitionend.as_ref() {
                let event = super::scene::motion::transition_ended_event(object);
                self.meter.charge(event.len());
                self.ended(id, object, component, ends, &event, cx);
            }
        }
        // Component-/row-scoped `anchor="--name"` declarations and anchored
        // `overlay` descriptors (PRMP v41).
        for one in self.m().each(&placed) {
            let Some(object) = one.object else { continue };
            if let Some(anchor) = one.element.anchor.as_ref() {
                self.meter.charge(anchor.name.len().saturating_add(1));
                self.b.anchor(id, object, &anchor.name);
            }
        }
        for one in self.m().each(&placed) {
            let Some(object) = one.object else { continue };
            if let Some(ov) = one.element.overlay.as_ref()
                && let Some(&anchor_object) = self.view_objects.get(&(id, ov.anchor_element_span))
            {
                let dismiss_h = self
                    .m()
                    .each(&handlers)
                    .find(|&&(h_obj, _, h_ev)| h_obj == object && h_ev == primer_plan::DISMISS_EVENT)
                    .map(|&(_, h_id, _)| h_id);
                self.meter.charge(ov.anchor_name.len().saturating_add(1));
                self.b.overlay(
                    id,
                    object,
                    anchor_object,
                    &ov.anchor_name,
                    ov.placement,
                    ov.offset,
                    ov.flip,
                    ov.trap_focus,
                    dismiss_h,
                );
            }
        }
        if let Some(animator) = component.animator.as_ref() {
            self.animator(id, component, animator, cx);
        }
        // Where each use is shown: its region, and its arm there.
        let mut shown: Vec<Option<(RegionId, u32)>> = vec![None; uses.len()]; // unmetered: one for each use, charged as each was placed
        let mut ifs = Vec::new();
        let mut fors = Vec::new();
        // Each region's row, by its place among the view's regions.
        let mut rows_of: Vec<Option<RegionId>> = Vec::with_capacity(regions.len()); // unmetered: one for each region, charged as each was placed
        for region in self.m().each(&regions) {
            rows_of.push(None);
            match region {
                Region::If(choice) => {
                    if let Some((region, sides)) = self.choice(id, choice, &uses, &inks, &heard, cx) {
                        if let Some(slot) = rows_of.last_mut() {
                            *slot = Some(region);
                        }
                        for (arm, side) in self.m().each(sides.iter().enumerate()) {
                            if let (Side::Use(at), Ok(arm)) = (side, u32::try_from(arm))
                                && let Some(slot) = shown.get_mut(*at)
                            {
                                *slot = Some((region, arm));
                            }
                        }
                        let file_sides: Vec<(u32, Option<ObjectId>)> = self
                            .m()
                            .each(sides.iter().enumerate())
                            .filter_map(|(arm, side)| {
                                let arm = u32::try_from(arm).ok()?;
                                match side {
                                    Side::Object(object) => Some((arm, Some(*object))),
                                    Side::Use(at) if uses.get(*at).is_some_and(|one| one.placed) => None,
                                    Side::Use(_) => Some((arm, None)),
                                    Side::Created(_, _) => None,
                                }
                            })
                            .collect();
                        if !file_sides.is_empty() {
                            ifs.push((region, file_sides));
                        }
                    }
                }
                Region::Use(at) => {
                    let Some(one) = uses.get(*at) else { continue };
                    // A use inside an element on a side of an `if` belongs
                    // to that side: shown, and its instance kept, only
                    // while the side shows, and hidden and reset as a use
                    // that is a side itself is.
                    let region = if one.under.is_none() { self.use_region(id, one, &inks, &heard, cx) } else { self.guarded_use(id, one, &inks, &heard, cx) };
                    if let (Some(region), Some(slot)) = (region, shown.get_mut(*at)) {
                        *slot = Some((region, 0));
                        if one.placed {
                            let Some(seat) = one.seat else {
                                let _ = self.fault("a placed use with no seat worked out");
                                return;
                            };
                            self.b.seat(region, seat);
                        } else if one.under.is_some() {
                            ifs.push((region, vec![(0, None)]));
                        }
                    }
                }
                Region::For(rows) => {
                    self.placement_refusals(&rows.decl.row, cx);
                    let (Some(region), Some(Some(component))) = (self.for_region(id, rows, &inks, &heard, cx), self.components.get(rows.decl.row.component.0).copied()) else {
                        // Refused or faulted as its rows were written.
                        return;
                    };
                    if rows.placed {
                        let Some(seat) = rows.seat else {
                            let _ = self.fault("a placed `for` with no seat worked out");
                            return;
                        };
                        self.b.seat(region, seat);
                        if let Some(object) = rows.object {
                            for attribute in self.m().each(&rows.decl.row.attributes) {
                                if let Writer::Machine(Worked::Look { value, .. }) = look::placement(self.m(), &program.tokens, attribute) {
                                    self.placement_binding(id, object, attribute, value, cx);
                                }
                            }
                            let hidden_via_prop = self.inherited_props.get(rows.decl.row.component.0).is_some_and(|p| p.hidden.is_some());
                            let empty_placed = program.components.get(rows.decl.row.component.0).is_some_and(|c| c.view.is_empty());
                            if !empty_placed
                                && !hidden_via_prop
                                && let Some(hidden) = heard.hiding_of(self.m(), &rows.decl.row).filter(|hidden| hidden.fixed().is_none())
                            {
                                self.hidden_bound(id, object, semantics::HIDDEN_KEY, &heard, hidden, None, cx);
                            }
                        }
                    } else if let Some(hidden) = heard.hiding_of(self.m(), &rows.decl.row).filter(|hidden| hidden.fixed().is_none()) {
                        self.hidden_bound(id, rows.list, semantics::HIDDEN_KEY, &heard, hidden, None, cx);
                    }
                    self.view_regions.insert((id, rows.decl.span), region);
                    self.view_fors.insert((id, rows.decl.span), (region, component));
                    if let Some(slot_comp_checked) = rows.decl.row.slot_target.or_else(|| rows.decl.row.slot_fill.as_ref().map(|(c, _)| *c))
                        && let Some(Some(slot_comp)) = self.components.get(slot_comp_checked.0).copied()
                    {
                        self.view_slot_fills.insert((id, rows.decl.span, None), slot_comp);
                        self.view_slot_fills_by_span.entry((id, rows.decl.span)).or_default().push(slot_comp);
                    }
                    for (slot_name, slot_comp_checked) in self.m().each(&rows.decl.row.named_slot_targets) {
                        if let Some(Some(slot_comp)) = self.components.get(slot_comp_checked.0).copied() {
                            self.view_slot_fills.insert((id, rows.decl.span, Some(slot_name.clone())), slot_comp);
                            self.view_slot_fills_by_span.entry((id, rows.decl.span)).or_default().push(slot_comp);
                        }
                    }
                    fors.push(ForViewed { list: rows.list, object: rows.object, region, component, placed: rows.placed });
                }
                Region::Children(children) => {
                    if let Some(region) = self.children_region(id, children, cx) {
                        if let Some(slot) = rows_of.last_mut() {
                            *slot = Some(region);
                        }
                        self.view_regions.insert((id, children.span), region);
                        self.view_children.entry(id).or_default().push((region, true, children.span));
                    }
                }
            }
        }
        // Each object beneath a file-route arm, and the arm: an element's, a
        // use's own and a `for`'s list. An object made with its instance or
        // under a created arm has no `object_arms` row (`load_view::object_arms`
        // refuses `ArmRoute::Created`).
        let guard_created = |guard: Guard| match regions.get(guard.region) {
            Some(Region::If(choice)) => match choice.arms.get(guard.arm as usize).copied().flatten() {
                Some(Side::Created(_, _)) => true,
                Some(Side::Use(at)) => uses.get(at).is_some_and(|one| one.placed),
                _ => false,
            },
            _ => false,
        };
        let elements = self.m().each(placed.iter().chain(parts.iter())).filter(|one| !one.made).map(|one| (one.object, one.under));
        let scroll_contents = self.m().each(&placed).filter(|one| !one.made).map(|one| (one.content_object, one.under));
        let used_objects = self.m().each(&uses).filter(|one| !one.under.is_some_and(guard_created)).map(|one| (one.object, one.under));
        let lists = self.m().each(&regions).filter_map(|region| match region {
            Region::For(rows) if !rows.under.is_some_and(guard_created) => {
                let object = if rows.placed { rows.object } else { Some(rows.list) };
                Some((object, rows.under))
            }
            _ => None,
        });
        // unmetered: each of the four walks it chains goes through the meter
        for (object, under) in elements.chain(scroll_contents).chain(used_objects).chain(lists) {
            let (Some(object), Some(guard)) = (object, under) else { continue };
            let arm = rows_of.get(guard.region).copied().flatten().and_then(|region| self.b.arm_of(region, guard.arm));
            match arm {
                Some(arm) => self.b.under(id, object, arm),
                None => {
                    let _ = self.fault("an object beneath an arm of a region with no row");
                    return;
                }
            }
        }
        let mut viewed_uses = Vec::new();
        for (one, shown) in self.m().each(uses.iter().zip(shown)) {
            let (Some((region, arm)), Some(Some(component))) = (shown, self.components.get(one.decl.component.0).copied()) else {
                // Refused or faulted as its rows were written.
                return;
            };
            self.view_uses.insert((id, one.decl.span), (region, arm, component));
            if let Some(slot_comp_checked) = one.decl.slot_target.or_else(|| one.decl.slot_fill.as_ref().map(|(c, _)| *c))
                && let Some(Some(slot_comp)) = self.components.get(slot_comp_checked.0).copied()
            {
                self.view_slot_fills.insert((id, one.decl.span, None), slot_comp);
                self.view_slot_fills_by_span.entry((id, one.decl.span)).or_default().push(slot_comp);
            }
            for (slot_name, slot_comp_checked) in self.m().each(&one.decl.named_slot_targets) {
                if let Some(Some(slot_comp)) = self.components.get(slot_comp_checked.0).copied() {
                    self.view_slot_fills.insert((id, one.decl.span, Some(slot_name.clone())), slot_comp);
                    self.view_slot_fills_by_span.entry((id, one.decl.span)).or_default().push(slot_comp);
                }
            }
            viewed_uses.push(UseViewed { object: one.object, region, arm, component, placed: one.placed, holder: one.holder });
        }
        // Where each element, use and `for` sits, for the editor's map
        // ([`crate::map`]): the element it is in, and the arm around it.
        // Paragraph runs draw inside their paragraph's box and have no map
        // entries of their own, so parent indices remap past skipped runs.
        let mut next_map: u32 = 0;
        let map_index: Vec<Option<u32>> = self
            .m()
            .each(&placed)
            .map(|one| {
                if one.element.run {
                    None
                } else {
                    let at = next_map;
                    next_map = next_map.saturating_add(1);
                    Some(at)
                }
            })
            .collect();
        let arm_of = |under: Option<Guard>| {
            let guard = under?;
            Some(crate::map::Arm { region: rows_of.get(guard.region).copied().flatten()?, arm: guard.arm })
        };
        let sits = |parent: Option<usize>, under: Option<Guard>, object: Option<ObjectId>| crate::map::Sits {
            parent: parent.and_then(|at| map_index.get(at).copied().flatten()),
            arm: arm_of(under),
            object,
        };
        let lists = self.m().each(&regions).filter_map(|region| match region {
            Region::For(rows) => {
                let object = if rows.placed { rows.object } else { Some(rows.list) };
                Some(sits(rows.parent, rows.under, object))
            }
            Region::If(_) | Region::Use(_) | Region::Children(_) => None,
        });
        let choice_regions = self.m().each(regions.iter().zip(&rows_of)).filter_map(|(region, row)| match (region, *row) {
            (Region::If(choice), Some(region_id)) => {
                let arms = match choice.chooser {
                    Chooser::If(_) if choice.arms.len() == 1 => crate::map::RegionArms::IfThenOnly,
                    Chooser::If(_) => crate::map::RegionArms::All,
                    Chooser::IfNot(_) => crate::map::RegionArms::IfElseOnly,
                    Chooser::Match(_) => crate::map::RegionArms::All,
                    Chooser::MatchCase(_, _, case_span) => crate::map::RegionArms::MatchCase(case_span),
                };
                Some(crate::map::RegionPlace {
                    region: region_id,
                    span: choice.span,
                    parent: choice.parent.and_then(|at| map_index.get(at).copied().flatten()),
                    arm: arm_of(choice.under),
                    arms,
                })
            }
            _ => None,
        });
        let places = crate::map::Places {
            elements: self.m().each(&placed).filter(|one| !one.element.run).map(|one| sits(one.parent, one.under, one.object)).collect(),
            uses: self.m().each(&uses).map(|one| sits(one.parent, one.under, one.object)).collect(),
            fors: lists.collect(),
            regions: choice_regions.collect(),
        };
        // What the engine's records are drawn from ([`super::scene`]).
        let objects = self.m().each(&placed).map(|one| one.object).collect();
        let text_objects = self.m().each(&placed).map(|one| one.text_object).collect();
        let content_objects = self.m().each(&placed).map(|one| one.content_object).collect();
        let parts = self.m().each(&parts).filter_map(|one| Some((one.element.span, one.object?))).collect();
        self.viewed.push(Viewed { component: id, decl: component, objects, text_objects, content_objects, recording_tag_objects, parts, uses: viewed_uses, fors, handlers, regions: ifs, inks, file_sizer, file_ink, heard, places });
    }

    /// Each node of `nodes` placed in order, and each `if` and use among
    /// them held by `holder`. `initial_after` is the holder's own `TextBase`
    /// object when the holder shows text before a leading seated child.
    /// `inks` is the view's colors, and `heard` what a screen reader gets of it.
    #[allow(clippy::too_many_arguments)]
    fn place(&mut self, id: ComponentId, nodes: &'p [ViewNode], holder: ObjectId, initial_after: Option<ObjectId>, inks: &Inks<'p>, heard: &Heard<'p>, walk: &mut Walk<'_, 'p>) -> Gen {
        // The top of what an instance makes, among these nodes: an element
        // the scene file cannot hold (or any root of a made component) that
        // no made element holds.
        let made_top = |_emit: &Self, node: Option<&ViewNode>, made: MadeKind, component_made: bool| {
            made == MadeKind::None && component_made && matches!(node, Some(ViewNode::Element(_)))
        };
        // The last element before the node being placed in the same holder
        // content (or the holder's own `TextBase` before any child), and
        // whether nothing in the scene file sits between that object and this
        // node: where an instance-made top or a created-arm region is seated.
        let top_level = walk.parent.is_none();
        let parent_is_stack = walk
            .parent
            .and_then(|parent| walk.placed.get(parent))
            .is_some_and(|parent| parent.element.tag.text == "stack");
        let top_flow = top_level.then(|| super::scene::flow_node_index(self.m(), nodes, true)).flatten();
        let stack_flow = parent_is_stack.then(|| super::scene::flow_node_index(self.m(), nodes, false)).flatten();
        if !walk.recording_host_tags.is_empty() {
            enum ChildItem<'n> {
                View(&'n ViewNode),
                HostTag(usize),
            }
            let meter = self.m();
            let matching: Vec<(usize, crate::syntax::Pos)> = meter
                .each(walk.recording_host_tags.iter().enumerate())
                .filter(|(idx, tag)| {
                    walk.recording_tag_objects.get(*idx).is_some_and(Option::is_none)
                        && tag.place.parents.len() == walk.recording_path.len()
                        && meter.each(tag.place.parents.iter().zip(&walk.recording_path)).all(|(parent, span)| parent.span == *span)
                })
                .map(|(idx, tag)| (idx, tag.span.start))
                .collect();
            self.meter.charge(nodes.len().saturating_add(matching.len()));
            let mut items: Vec<ChildItem<'p>> = Vec::with_capacity(nodes.len().saturating_add(matching.len()));
            let (mut node_cursor, mut tag_cursor) = (0usize, 0usize);
            while node_cursor < nodes.len() || tag_cursor < matching.len() {
                if !self.meter.charge(1) {
                    return Err(super::Stop);
                }
                if let Some(&(tag_index, tag_start)) = matching.get(tag_cursor)
                    && nodes.get(node_cursor).is_none_or(|node| tag_start < node.span().start)
                {
                    items.push(ChildItem::HostTag(tag_index));
                    tag_cursor = tag_cursor.saturating_add(1);
                } else if let Some(node) = nodes.get(node_cursor) {
                    items.push(ChildItem::View(node));
                    node_cursor = node_cursor.saturating_add(1);
                } else {
                    break;
                }
            }
            let pinned = |attributes: &[AttributeDecl]| {
                meter.each(attributes).any(|attribute| words::PINS.contains(&attribute.name.text.as_str())) // unmetered: four words
            };
            let merged_stack_flow = parent_is_stack.then(|| {
                meter.each(&items).position(|item| match item {
                    ChildItem::View(ViewNode::Element(element)) => !pinned(element.attributes.as_slice()),
                    ChildItem::View(ViewNode::Use(used)) => !used.placement_carrier && !pinned(used.attributes.as_slice()),
                    ChildItem::View(_) => false,
                    ChildItem::HostTag(tag_index) => walk
                        .recording_host_tags
                        .get(*tag_index)
                        .is_some_and(|tag| tag.boxed && !pinned(tag.placement.as_slice())),
                })
            }).flatten();
            let mut after = initial_after;
            let mut seatable = true;
            let mut next_order: usize = 0;
            for (pos, item) in self.m().each(items.iter().enumerate()) {
                match *item {
                    ChildItem::HostTag(tag_index) => {
                        let Some(tag) = walk.recording_host_tags.get(tag_index) else {
                            return Err(self.fault("a recording host tag missing from its view"));
                        };
                        let node_name = match &tag.id {
                            Some(name) => name.text.clone(),
                            None => format!("{}#{tag_index}", tag.tag.text),
                        };
                        self.meter.charge(node_name.len().saturating_add(1));
                        let tag_obj = self.b.object(id, &node_name);
                        if let Some(slot) = walk.recording_tag_objects.get_mut(tag_index) {
                            *slot = Some(tag_obj);
                        }
                        after = Some(tag_obj);
                        seatable = true;
                        next_order = next_order.saturating_add(1);
                    }
                    ChildItem::View(node) => {
                        let order = next_order;
                        let slots_needed = match node {
                            ViewNode::If { .. } if has_direct_children(self.m(), node) => 2,
                            ViewNode::Match { cases, .. } if has_direct_children(self.m(), node) => cases.len().max(1),
                            _ => 1,
                        };
                        next_order = next_order.saturating_add(slots_needed);
                        let top = made_top(self, Some(node), walk.made, walk.component_made);
                        let use_placed = matches!(node, ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) if self.use_placed(walk.checked, used));
                        let node_children = has_direct_children(self.m(), node);
                        let region_seated = walk.created.any_in(node) || use_placed || node_children;
                        let next = match items.get(pos.saturating_add(1)) {
                            Some(ChildItem::View(next)) => Some(*next),
                            Some(ChildItem::HostTag(_)) | None => None,
                        };
                        walk.seats_next = !top
                            && (made_top(self, next, walk.made, walk.component_made)
                                || next.is_some_and(|next| {
                                    walk.created.any_in(next)
                                        || matches!(next, ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) if self.use_placed(walk.checked, used))
                                        || has_direct_children(self.m(), next)
                                }));
                        walk.seat = (top || region_seated).then(|| match u32::try_from(order) {
                            Ok(order) if seatable => Ok(Seat { after, order }),
                            Ok(_) => Err("an element made with its instance right after an `if`, a `match`, a `for` or a use"),
                            Err(_) => Err("an element made with its instance past the places a seat holds"),
                        });
                        walk.flow_top = top_level && top_flow == Some(order);
                        walk.stack_mode = if parent_is_stack {
                            if merged_stack_flow == Some(pos) { 1 } else { 2 }
                        } else {
                            0
                        };
                        let side = self.node(id, node, false, holder, inks, heard, walk);
                        walk.seats_next = false;
                        walk.seat = None;
                        walk.flow_top = false;
                        walk.stack_mode = 0;
                        match (node, side?) {
                            (ViewNode::Element(_), _) if top => {}
                            (ViewNode::Element(_), Some(Side::Object(object))) => {
                                after = Some(object);
                                seatable = true;
                            }
                            (ViewNode::Element(_), _) => {
                                after = None;
                                seatable = true;
                            }
                            (ViewNode::Children { .. }, _) => {}
                            (ViewNode::If { .. } | ViewNode::Match { .. }, _) if walk.created.all_in(node) || node_children => {}
                            (ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }), _) if self.use_placed(walk.checked, used) => {}
                            _ => {
                                after = None;
                                seatable = false;
                            }
                        }
                    }
                }
            }
            return Ok(());
        }
        let mut after = initial_after;
        let mut seatable = true;
        let mut next_order: usize = 0;
        for (pos, node) in self.m().each(nodes.iter().enumerate()) {
            let order = next_order;
            let slots_needed = match node {
                ViewNode::If { .. } if has_direct_children(self.m(), node) => 2,
                ViewNode::Match { cases, .. } if has_direct_children(self.m(), node) => cases.len().max(1),
                _ => 1,
            };
            next_order = next_order.saturating_add(slots_needed);
            let top = made_top(self, Some(node), walk.made, walk.component_made);
            let use_placed = matches!(node, ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) if self.use_placed(walk.checked, used));
            let node_children = has_direct_children(self.m(), node);
            let region_seated = walk.created.any_in(node) || use_placed || node_children;
            let next = nodes.get(pos.saturating_add(1));
            walk.seats_next = !top
                && (made_top(self, next, walk.made, walk.component_made)
                    || next.is_some_and(|next| {
                        walk.created.any_in(next)
                            || matches!(next, ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) if self.use_placed(walk.checked, used))
                            || has_direct_children(self.m(), next)
                    }));
            walk.seat = (top || region_seated).then(|| match u32::try_from(order) {
                Ok(order) if seatable => Ok(Seat { after, order }),
                Ok(_) => Err("an element made with its instance right after an `if`, a `match`, a `for` or a use"),
                Err(_) => Err("an element made with its instance past the places a seat holds"),
            });
            walk.flow_top = top_level && top_flow == Some(order);
            walk.stack_mode = if parent_is_stack {
                if stack_flow == Some(order) { 1 } else { 2 }
            } else {
                0
            };
            let side = self.node(id, node, false, holder, inks, heard, walk);
            walk.seats_next = false;
            walk.seat = None;
            walk.flow_top = false;
            walk.stack_mode = 0;
            match (node, side?) {
                (ViewNode::Element(_), _) if top => {}
                (ViewNode::Element(_), Some(Side::Object(object))) => {
                    after = Some(object);
                    seatable = true;
                }
                (ViewNode::Element(_), _) => {
                    after = None;
                    seatable = true;
                }
                (ViewNode::Children { .. }, _) => {}
                (ViewNode::If { .. } | ViewNode::Match { .. }, _) if walk.created.all_in(node) || node_children => {}
                (ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }), _) if self.use_placed(walk.checked, used) => {}
                _ => {
                    after = None;
                    seatable = false;
                }
            }
        }
        Ok(())
    }

    /// One node of a view, `side` when it is a side of an `if`: an
    /// element and what it holds, a use, a `for`, or an `if` held by
    /// `holder` and its sides. What a side of an `if` is.
    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        id: ComponentId,
        node: &'p ViewNode,
        side: bool,
        holder: ObjectId,
        inks: &Inks<'p>,
        heard: &Heard<'p>,
        walk: &mut Walk<'_, 'p>,
    ) -> Result<Option<Side>, super::Stop> {
        match node {
            ViewNode::Element(element) => {
                let arm_created = core::mem::take(&mut walk.arm_created);
                Ok(self.element(id, element, side, arm_created, holder, inks, heard, walk)?.map(|object| {
                    if arm_created { Side::Created(object, element.span) } else { Side::Object(object) }
                }))
            }
            ViewNode::Use(used) => self.used(id, used, side, holder, heard, walk).map(Some),
            ViewNode::For(rows) => {
                // Refused by the checker (`for.outside_element`).
                if side {
                    return Err(self.fault("a `for` as a side of an `if`"));
                }
                self.deeper()?;
                let placed = self.use_placed(walk.checked, &rows.row);
                let (list, object, seat) = if placed {
                    let seat = match walk.seat.take() {
                        Some(Ok(seat)) => Some(seat),
                        Some(Err(why)) => return Err(self.fault(why)),
                        None => return Err(self.fault("a placed `for` with no seat worked out")),
                    };
                    let list = super::scene::placed_roots_holder(holder);
                    let program = self.program;
                    let empty_placed = program.components.get(rows.row.component.0).is_some_and(|c| c.view.is_empty());
                    let has_worked_placement =
                        self.m().each(&rows.row.attributes).any(|attribute| matches!(look::placement(self.m(), &program.tokens, attribute), Writer::Machine(_)));
                    let hidden_via_prop = self.inherited_props.get(rows.row.component.0).is_some_and(|p| p.hidden.is_some());
                    let worked = has_worked_placement || (!empty_placed && !hidden_via_prop && heard.hiding_of(self.m(), &rows.row).is_some_and(|hidden| hidden.fixed().is_none()));
                    let object = worked.then(|| {
                        let name = rows.row.id.as_ref().map_or("", |id| id.text.as_str());
                        self.meter.charge(name.len().saturating_add(1));
                        self.b.object(id, name)
                    });
                    (list, object, seat)
                } else {
                    // The list its rows are mounted in, an object of its own
                    // that names nothing; the builder copies the name once.
                    self.meter.charge(1);
                    (self.b.object(id, ""), None, None)
                };
                walk.regions.push(Region::For(Rows { decl: rows, list, object, under: walk.under, parent: walk.parent, placed, seat }));
                self.shallower();
                Ok(None)
            }
            ViewNode::Children { span, .. } => {
                if side {
                    return Err(self.fault("`children` reached as a side without splitting"));
                }
                let seat = match walk.seat.take() {
                    Some(Ok(seat)) => seat,
                    Some(Err(why)) => return Err(self.fault(why)),
                    None => return Err(self.fault("`children` with no seat worked out")),
                };
                walk.regions.push(Region::Children(ChildrenRegion {
                    span: *span,
                    holder,
                    seat,
                    cond: ChildrenCond::Always,
                }));
                Ok(None)
            }
            ViewNode::If { span, keep, condition, then, otherwise, .. } => {
                let keep = *keep;
                if side {
                    return Err(self.fault("an `if` as a side of an `if`"));
                }
                let prev_keep = walk.in_keep;
                walk.in_keep = keep;
                if matches!(then.as_ref(), ViewNode::Children { .. })
                    || otherwise.as_deref().is_some_and(|arm| matches!(arm, ViewNode::Children { .. }))
                {
                    let seat = match walk.seat.take() {
                        Some(Ok(seat)) => seat,
                        Some(Err(why)) => {
                            walk.in_keep = prev_keep;
                            return Err(self.fault(why));
                        }
                        None => {
                            walk.in_keep = prev_keep;
                            return Err(self.fault("`if` holding `children` with no seat worked out"));
                        }
                    };
                    if let ViewNode::Children { span: cspan, .. } = then.as_ref() {
                        walk.regions.push(Region::Children(ChildrenRegion {
                            span: *cspan,
                            holder,
                            seat,
                            cond: ChildrenCond::If(condition),
                        }));
                    } else {
                        if (walk.made != MadeKind::None || walk.component_made) && !walk.created.has(then) {
                            walk.in_keep = prev_keep;
                            return Err(self.fault("a scene-file arm inside content made by command"));
                        }
                        let at = walk.regions.len();
                        walk.regions.push(Region::If(Choice {
                            span: *span,
                            parent: walk.parent,
                            under: walk.under,
                            holder,
                            chooser: Chooser::If(condition),
                            keep,
                            seat: Some(seat),
                            arms: Vec::new(),
                        }));
                        let around = walk.under.replace(Guard { region: at, arm: 0 });
                        walk.arm_created = walk.created.has(then);
                        let shown = self.node(id, then, true, holder, inks, heard, walk);
                        walk.arm_created = false;
                        walk.under = around;
                        let arms = vec![match shown {
                            Ok(s) => s,
                            Err(e) => {
                                walk.in_keep = prev_keep;
                                return Err(e);
                            }
                        }];
                        if let Some(Region::If(choice)) = walk.regions.get_mut(at) {
                            choice.arms = arms;
                        }
                    }
                    if let Some(otherwise) = otherwise {
                        let seat2 = Seat {
                            after: seat.after,
                            order: seat.order.saturating_add(1),
                        };
                        if let ViewNode::Children { span: cspan, .. } = otherwise.as_ref() {
                            walk.regions.push(Region::Children(ChildrenRegion {
                                span: *cspan,
                                holder,
                                seat: seat2,
                                cond: ChildrenCond::IfNot(condition),
                            }));
                        } else {
                            if (walk.made != MadeKind::None || walk.component_made) && !walk.created.has(otherwise) {
                                walk.in_keep = prev_keep;
                                return Err(self.fault("a scene-file arm inside content made by command"));
                            }
                            let at = walk.regions.len();
                            walk.regions.push(Region::If(Choice {
                                span: *span,
                                parent: walk.parent,
                                under: walk.under,
                                holder,
                                chooser: Chooser::IfNot(condition),
                                keep,
                                seat: Some(seat2),
                                arms: Vec::new(),
                            }));
                            let around = walk.under.replace(Guard { region: at, arm: 0 });
                            walk.arm_created = walk.created.has(otherwise);
                            let shown = self.node(id, otherwise, true, holder, inks, heard, walk);
                            walk.arm_created = false;
                            walk.under = around;
                            let arms = vec![match shown {
                                Ok(s) => s,
                                Err(e) => {
                                    walk.in_keep = prev_keep;
                                    return Err(e);
                                }
                            }];
                            if let Some(Region::If(choice)) = walk.regions.get_mut(at) {
                                choice.arms = arms;
                            }
                        }
                    }
                    walk.in_keep = prev_keep;
                    return Ok(None);
                }
                if (walk.made != MadeKind::None || walk.component_made)
                    && (!walk.created.has(then) || otherwise.as_deref().is_some_and(|arm| !walk.created.has(arm)))
                {
                    walk.in_keep = prev_keep;
                    return Err(self.fault("a scene-file arm inside content made by command"));
                }
                let seat = match walk.seat.take() {
                    Some(Ok(seat)) => Some(seat),
                    Some(Err(why)) => {
                        walk.in_keep = prev_keep;
                        return Err(self.fault(why));
                    }
                    None => None,
                };
                // Written before its sides, so regions are in the
                // view's order.
                let at = walk.regions.len();
                walk.regions.push(Region::If(Choice { span: *span, parent: walk.parent, under: walk.under, holder, chooser: Chooser::If(condition), keep, seat, arms: Vec::new() }));
                // Each side placed on that side: what it holds is beneath
                // it.
                let around = walk.under.replace(Guard { region: at, arm: 0 });
                walk.arm_created = walk.created.has(then);
                let then = self.node(id, then, true, holder, inks, heard, walk);
                walk.arm_created = false;
                walk.under = around;
                let mut arms = vec![match then {
                    Ok(s) => s,
                    Err(e) => {
                        walk.in_keep = prev_keep;
                        return Err(e);
                    }
                }];
                if let Some(otherwise) = otherwise {
                    walk.under = Some(Guard { region: at, arm: 1 });
                    walk.arm_created = walk.created.has(otherwise);
                    let otherwise = self.node(id, otherwise, true, holder, inks, heard, walk);
                    walk.arm_created = false;
                    walk.under = around;
                    if let Some(side_arm) = match otherwise {
                        Ok(s) => s,
                        Err(e) => {
                            walk.in_keep = prev_keep;
                            return Err(e);
                        }
                    } {
                        arms.push(Some(side_arm));
                    }
                }
                walk.in_keep = prev_keep;
                if let Some(Region::If(choice)) = walk.regions.get_mut(at) {
                    choice.arms = arms;
                }
                Ok(None)
            }
            ViewNode::Match { span, arm, cases, .. } => {
                if side {
                    return Err(self.fault("a `match` as a side of an `if` or a case of a `match`"));
                }
                let prev_keep = walk.in_keep;
                walk.in_keep = false;
                let res = (|| -> Result<Option<Side>, super::Stop> {
                if self.m().each(cases).any(|case| matches!(case.shows.as_ref(), ViewNode::Children { .. })) {
                    let seat = match walk.seat.take() {
                        Some(Ok(seat)) => seat,
                        Some(Err(why)) => return Err(self.fault(why)),
                        None => return Err(self.fault("`match` holding `children` with no seat worked out")),
                    };
                    for (position, case) in self.m().each(cases.iter().enumerate()) {
                        let position = u32::try_from(position).map_err(|_| self.fault("a `match` past the arms a region holds"))?;
                        let case_seat = Seat {
                            after: seat.after,
                            order: seat.order.saturating_add(position),
                        };
                        if let ViewNode::Children { span: cspan, .. } = case.shows.as_ref() {
                            walk.regions.push(Region::Children(ChildrenRegion {
                                span: *cspan,
                                holder,
                                seat: case_seat,
                                cond: ChildrenCond::MatchCase(arm, position),
                            }));
                        } else {
                            if (walk.made != MadeKind::None || walk.component_made) && !walk.created.has(&case.shows) {
                                return Err(self.fault("a scene-file arm inside content made by command"));
                            }
                            let at = walk.regions.len();
                            walk.regions.push(Region::If(Choice {
                                span: *span,
                                parent: walk.parent,
                                under: walk.under,
                                holder,
                                chooser: Chooser::MatchCase(arm, position, case.span),
                                keep: false,
                                seat: Some(case_seat),
                                arms: Vec::new(),
                            }));
                            let around = walk.under.replace(Guard { region: at, arm: 0 });
                            walk.arm_created = walk.created.has(&case.shows);
                            let shown = self.node(id, &case.shows, true, holder, inks, heard, walk);
                            walk.arm_created = false;
                            walk.under = around;
                            let arms = vec![shown?];
                            if let Some(Region::If(choice)) = walk.regions.get_mut(at) {
                                choice.arms = arms;
                            }
                        }
                    }
                    return Ok(None);
                }
                if (walk.made != MadeKind::None || walk.component_made)
                    && self.m().each(cases).any(|case| !walk.created.has(&case.shows))
                {
                    return Err(self.fault("a scene-file arm inside content made by command"));
                }
                let seat = match walk.seat.take() {
                    Some(Ok(seat)) => Some(seat),
                    Some(Err(why)) => return Err(self.fault(why)),
                    None => None,
                };
                // Written before its cases, so regions are in the view's
                // order.
                let at = walk.regions.len();
                walk.regions.push(Region::If(Choice { span: *span, parent: walk.parent, under: walk.under, holder, chooser: Chooser::Match(arm), keep: false, seat, arms: Vec::new() }));
                // Each case placed in its arm: what it shows is beneath it.
                let around = walk.under;
                let mut arms = Vec::new();
                for (position, case) in self.m().each(cases.iter().enumerate()) {
                    let position = u32::try_from(position).map_err(|_| self.fault("a `match` past the arms a region holds"))?;
                    walk.under = Some(Guard { region: at, arm: position });
                    walk.arm_created = walk.created.has(&case.shows);
                    let shown = self.node(id, &case.shows, true, holder, inks, heard, walk);
                    walk.arm_created = false;
                    walk.under = around;
                    arms.push(shown?);
                }
                if let Some(Region::If(choice)) = walk.regions.get_mut(at) {
                    choice.arms = arms;
                }
                Ok(None)
                })();
                walk.in_keep = prev_keep;
                res
            }
        }
    }

    /// A component used in the view, shown in `holder`: a region of its
    /// own outside any `if`, an arm of the `if` it is a side of. An object
    /// when where it is placed, or whether a screen reader is told of it
    /// (`heard`, [`semantics::Heard::hiding_of`]), is worked out as the
    /// view runs, named by its `id` as an element is. One level deeper, as
    /// an element is.
    fn used(&mut self, id: ComponentId, used: &'p UseDecl, side: bool, holder: ObjectId, heard: &Heard<'p>, walk: &mut Walk<'_, 'p>) -> Result<Side, super::Stop> {
        self.deeper()?;
        let placed = self.use_placed(walk.checked, used);
        let seat = if !side && placed {
            match walk.seat.take() {
                Some(Ok(seat)) => Some(seat),
                Some(Err(why)) => return Err(self.fault(why)),
                None => return Err(self.fault("a placed use with no seat worked out")),
            }
        } else {
            None
        };
        let holder = if placed { super::scene::placed_roots_holder(holder) } else { holder };
        let program = self.program;
        let hidden_via_prop = placed && self.inherited_props.get(used.component.0).is_some_and(|p| p.hidden.is_some());
        let empty_placed = placed && program.components.get(used.component.0).is_some_and(|c| c.view.is_empty());
        let has_worked_placement = self
            .m()
            .each(&used.attributes)
            .any(|attribute| matches!(look::placement(self.m(), &program.tokens, attribute), Writer::Machine(_)));
        let has_dynamic_shared = used
            .shared_element
            .as_ref()
            .is_some_and(super::moves::is_dynamic_shared_key);
        let has_suppressed_flight = placed
            && self.inherited_props.get(walk.checked.0).is_some_and(|p| p.suppress_flight.is_some())
            && used
                .shared_element
                .as_ref()
                .and_then(super::moves::static_shared_key)
                .is_some_and(|key| self.component_flight_key(walk.checked, key).is_some());
        let worked = has_worked_placement
            || has_dynamic_shared
            || has_suppressed_flight
            || (!empty_placed && !hidden_via_prop && heard.hiding_of(self.m(), used).is_some_and(|hidden| hidden.fixed().is_none()));
        let object = worked.then(|| {
            let name = used.id.as_ref().map_or("", |id| id.text.as_str());
            // The builder copies the name once.
            self.meter.charge(name.len().saturating_add(1));
            self.b.object(id, name)
        });
        let at = walk.uses.len();
        // A side of an `if` is that `if`'s arm; any other use is a region
        // of its own, beneath the arm around it.
        walk.uses.push(Used {
            decl: used,
            holder,
            object,
            under: walk.under,
            parent: walk.parent,
            placed,
            seat,
            stack_mode: walk.stack_mode,
            flow_top: walk.flow_top && !used.placement_carrier && !self.m().each(&used.attributes).any(|attr| words::PINS.contains(&attr.name.text.as_str())),
            keep: walk.in_keep,
        });
        if !side {
            walk.regions.push(Region::Use(at));
        }
        self.shallower();
        Ok(Side::Use(at))
    }

    /// An element, an object when the plan writes something about it or
    /// it is a side of an `if`, and what it holds.
    #[allow(clippy::too_many_arguments)]
    fn element(
        &mut self,
        id: ComponentId,
        element: &'p ElementDecl,
        side: bool,
        arm_created: bool,
        holder: ObjectId,
        inks: &Inks<'p>,
        heard: &Heard<'p>,
        walk: &mut Walk<'_, 'p>,
    ) -> Result<Option<ObjectId>, super::Stop> {
        self.deeper()?;
        let holds_if = self.m().each(&element.children).any(|child| matches!(child, ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::Children { .. }));
        let program = self.program;
        let at = walk.placed.len();
        let Some(inherits) = inks.of(at) else {
            return Err(self.fault("an element of the view with no color worked out"));
        };
        // Whether it is the top of what an instance makes, decided where
        // the route is ([`Emit::made_route`]), or the root of a created arm
        // ([`Emit::arm_can_create`]), and what it is seated in and after.
        let seats_next = core::mem::take(&mut walk.seats_next);
        let seat = walk.seat.take();
        let made_top = !arm_created && walk.made == MadeKind::None && walk.component_made;
        let made_kind = if arm_created {
            MadeKind::Arm
        } else if made_top {
            MadeKind::Instance
        } else {
            walk.made
        };
        let made = made_kind != MadeKind::None;
        if made_top {
            let seat = match seat {
                Some(Ok(seat)) => seat,
                Some(Err(why)) => return Err(self.fault(why)),
                None => return Err(self.fault("an element made with its instance with no seat worked out")),
            };
            if side {
                return Err(self.fault("an element made with its instance as a side of an `if` or a case of a `match`"));
            }
            let holder = match walk.parent.and_then(|parent| walk.placed.get(parent)) {
                None => ObjectId(0),
                Some(holder) => {
                    if holder.made {
                        return Err(self.fault("the top of what an instance makes under an element it makes"));
                    }
                    if seat.after.is_none() && holder.element.content.is_some() {
                        return Err(self.fault("an element made with its instance first in an element that shows text"));
                    }
                    let holder_object = if holder.content_object.is_some() {
                        holder.content_object
                    } else {
                        holder.object
                    };
                    let Some(holder) = holder_object else {
                        return Err(self.fault("an element made with its instance in an element that is no object"));
                    };
                    holder
                }
            };
            self.view_made.insert((id, element.span), super::scene::ViewMade::Instance { holder, seat });
        }
        if made && super::scene::made_has_unplaced_use(element, walk.checked, &self.placed_uses) {
            return Err(self.fault("an unplaced component use or `for` inside an instance-made element"));
        }
        let holds_placed_use = self
            .m()
            .each(&element.children)
            .any(|child| matches!(child, ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) if self.use_placed(walk.checked, used)));
        let binds = !worked(self.m(), &program.tokens, element, inherits, heard, at).is_empty();
        let top = walk.used && walk.placed.is_empty();
        let comp_inherited = self.inherited_props.get(walk.checked.0).copied().unwrap_or_default();
        let root_inherited_hidden = walk.parent.is_none()
            && comp_inherited.hidden.is_some()
            && (semantics::read(element).record.is_none() || heard.row(at).is_none_or(|row| row.hidden.fixed() != Some(true)));
        let root_inherited_stack = walk.parent.is_none() && comp_inherited.stack.is_some();
        let object = if side
            || holds_if
            || holds_placed_use
            || seats_next
            || binds
            || top
            || root_inherited_hidden
            || root_inherited_stack
            || element.press.is_some()
            || element.swiperight.is_some()
            || element.swipeleft.is_some()
            || element.swipeup.is_some()
            || element.swipedown.is_some()
            || element.animationend.is_some()
            || element.animationcue.is_some()
            || element.transitionend.is_some()
            || element.enter_animation.is_some()
            || element.input.is_some()
            || element.toggle.is_some()
            || element.slider.is_some()
            || element.select.is_some()
            || element.option.is_some()
            || element.scroll.as_ref().is_some_and(|s| s.change.is_some() || s.index.is_some() || s.scroll_to.is_some())
            || element.anchor.is_some()
            || element.overlay.is_some()
            || element.focus.is_some()
            || element.blur.is_some()
            || element.is_platform_island()
            || element.video.as_ref().is_some_and(crate::checked::Video::has_handlers)
            || element.canvas.as_ref().is_some_and(crate::checked::Canvas::has_handlers)
            || element.scene3d.as_deref().is_some_and(crate::checked::Scene3d::has_handlers)
            || element.app.as_deref().is_some_and(crate::checked::AppElementDecl::has_handlers)
            || element.id.is_some()
            || element.shared_element.as_ref().is_some_and(super::moves::is_dynamic_shared_key)
            || (comp_inherited.suppress_flight.is_some() && element.shared_element.is_some())
        {
            let name = element.scene_name();
            // The builder copies the name once.
            self.meter.charge(name.len().saturating_add(1));
            let object = self.b.object(id, name);
            self.view_objects.insert((id, element.span), object);
            if let Some(input) = &element.input {
                self.b.island_input(
                    id,
                    object,
                    input.appearance.number(),
                    input.kind.number(),
                    input.maxlength,
                    input.autofocus,
                    input.autocomplete.number(),
                    input.return_key.number(),
                );
            } else if element.tag.text == words::BUTTON && element.is_platform_island() {
                self.b.island_control(
                    id,
                    object,
                    primer_plan::IslandRow::CONTROL_BUTTON,
                    primer_plan::IslandRow::APPEARANCE_PLATFORM,
                    0,
                    0,
                );
            } else if let Some(toggle) = &element.toggle {
                self.b.island_control(
                    id,
                    object,
                    primer_plan::IslandRow::CONTROL_TOGGLE,
                    toggle.appearance.number(),
                    0,
                    0,
                );
            } else if let Some(slider) = &element.slider {
                self.b.island_control(
                    id,
                    object,
                    primer_plan::IslandRow::CONTROL_SLIDER,
                    slider.appearance.number(),
                    0,
                    0,
                );
            } else if let Some(select) = &element.select {
                self.b.island_control(
                    id,
                    object,
                    primer_plan::IslandRow::CONTROL_SELECT,
                    select.appearance.number(),
                    0,
                    0,
                );
            }
            Some(object)
        } else {
            None
        };
        let leading_seated = element.content.is_some()
            && element.children.first().is_some_and(|first| {
                let top = made_kind == MadeKind::None && walk.component_made && matches!(first, ViewNode::Element(_));
                let use_placed = matches!(first, ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) if self.use_placed(walk.checked, used));
                top || walk.created.any_in(first) || use_placed || has_direct_children(self.m(), first)
            });
        let text_object = leading_seated.then(|| {
            self.meter.charge(1);
            self.b.object(id, "")
        });
        let overflow_scrolls = super::look::overflow_scroll_direction(self.m(), element).is_some();
        let holds_seated_child = ((element.tag.text == "scroll" || overflow_scrolls)
            && (holds_placed_use
                || self.m().each(&element.children).any(|child| walk.created.any_in(child) || has_direct_children(self.m(), child))))
            || (element.select.is_some() && !element.children.is_empty())
            || (element.tag.text == words::BUTTON && element.is_platform_island() && !element.children.is_empty());
        let content_object = holds_seated_child.then(|| {
            self.meter.charge(1);
            self.b.object(id, "")
        });
        let flow_top = walk.flow_top && !self.m().each(&element.attributes).any(|attr| words::PINS.contains(&attr.name.text.as_str()));
        walk.placed.push(Placed { element, object, text_object, content_object, parent: walk.parent, under: walk.under, made, flow_top });
        // Each part of its drawing its animation keys: an object the
        // machine reaches, which `animationend=` is heard on.
        if let Some(svg) = &element.svg {
            let mut waiting: Vec<&'p ElementDecl> = self.m().each(svg.parts.iter().rev()).collect();
            // unmetered: each part once, charged as it was pushed
            while let Some(part) = waiting.pop() {
                let Some(drawn) = &part.part else { continue };
                waiting.extend(self.m().each(drawn.parts.iter().rev()));
                if part.animation.is_none() {
                    continue;
                }
                let name = part.part_name();
                self.meter.charge(name.len().saturating_add(1));
                let object = self.b.object(id, name);
                self.view_objects.insert((id, part.span), object);
                walk.parts.push(Placed { element: part, object: Some(object), text_object: None, content_object: None, parent: Some(at), under: walk.under, made, flow_top: false });
            }
        }
        let parent = walk.parent.replace(at);
        let around = core::mem::replace(&mut walk.made, made_kind);
        let prev_flow_top = core::mem::replace(&mut walk.flow_top, false);
        let prev_stack_mode = core::mem::replace(&mut walk.stack_mode, 0);
        let child_holder = content_object.or(object).unwrap_or(holder);
        let pushed_recording_path = !walk.recording_host_tags.is_empty();
        if pushed_recording_path {
            walk.recording_path.push(element.span);
        }
        let result = self.place(id, &element.children, child_holder, text_object, inks, heard, walk);
        if pushed_recording_path {
            walk.recording_path.pop();
        }
        walk.stack_mode = prev_stack_mode;
        walk.flow_top = prev_flow_top;
        walk.made = around;
        walk.parent = parent;
        self.shallower();
        result.map(|()| object)
    }

    /// `font-size` of `object`, the component's unconditional `1rem` sizer
    /// for texts that omit `font-size`.
    fn sizer_binding(&mut self, id: ComponentId, object: ObjectId, span: Span, cx: &Cx<'p>) {
        self.at = (cx.file, span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.environed(&mut code, Environed::Length(&Calc::Rem(1.0)), None, SchemeSource::Live, &Ty::Number);
        let done = self.finished(code, body, Leaves::Value(&Ty::Number));
        self.names(&[look::TEXT_SIZE]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, look::TEXT_SIZE, |e| done.replay(e, strings, meter));
    }

    /// `color` of `object`, the component's unconditional inherited `color`
    /// binding for elements that follow its inherited `color` prop.
    fn inherited_color_binding(&mut self, id: ComponentId, object: ObjectId, span: Span, cx: &Cx<'p>, prop: u16, dark_prop: Option<u16>) {
        self.at = (cx.file, span);
        let mut code = Code::new(self.program, self.meter);
        read_inherited_color_pair(&mut code, prop, dark_prop, SchemeSource::Live, &Ty::Text);
        let done = self.finished(code, Ok(()), Leaves::Value(&Ty::Text));
        self.names(&["color"]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, "color", |e| done.replay(e, strings, meter));
    }

    /// One binding: `key` of `object`, set from `expr`.
    fn binding(&mut self, id: ComponentId, object: ObjectId, key: &str, expr: &'p Expr, cx: &Cx<'p>) {
        self.at = (cx.file, expr.span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.expr(&mut code, cx, expr);
        let done = self.finished(code, body, Leaves::Value(&expr.ty));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// Emits `ComponentRow.system_bars` metadata from a component's root element
    /// and any reactive `status-bar=` / `home-bar=` host-state bindings on `root`.
    fn emit_system_bars(&mut self, component: &'p ComponentDecl, id: ComponentId, root: ObjectId, cx: &Cx<'p>) {
        let Some(el) = super::scene::alone(&component.view) else {
            return;
        };
        let mut bars = primer_plan::ComponentSystemBars::default();
        match &el.status_bar {
            Some(Shown::Fixed(Expr { kind: ExprKind::Text(word), .. })) => {
                if let Some(parsed) = primer_plan::StatusBarAppearance::parse(word) {
                    bars.status_bar = parsed;
                }
            }
            Some(Shown::Fixed(expr) | Shown::Bound(expr)) => {
                self.binding(id, root, words::STATUS_BAR, expr, cx);
            }
            _ => {}
        }
        match &el.home_bar {
            Some(Shown::Fixed(Expr { kind: ExprKind::Text(word), .. })) => {
                if let Some(parsed) = primer_plan::HomeBarAppearance::parse(word) {
                    bars.home_bar = parsed;
                }
            }
            Some(Shown::Fixed(expr) | Shown::Bound(expr)) => {
                self.binding(id, root, words::HOME_BAR, expr, cx);
            }
            _ => {}
        }
        bars.root_color_scheme = match el.scheme {
            Some(Scheme::Light) => primer_plan::RootColorScheme::Light,
            Some(Scheme::Dark) => primer_plan::RootColorScheme::Dark,
            None => primer_plan::RootColorScheme::None,
        };
        let has_gradient = self.m().each(&el.attributes).any(|attr| {
            if attr.name.text != words::BACKGROUND_IMAGE {
                return false;
            }
            match attr.held(el.disabled.as_ref()) {
                (value, None) => !matches!(value, Shown::Unset),
                (value, Some((_, part))) => !matches!(value, Shown::Unset) || !matches!(part, Shown::Unset),
            }
        });
        let root_opacity: Option<f64> = match self.m().each(&el.attributes).find(|attr| attr.name.text == "opacity") {
            None => Some(1.0),
            Some(attr) => match attr.held(el.disabled.as_ref()) {
                (Shown::Fixed(Expr { kind: ExprKind::Number(n), .. }), None) => Some(n.clamp(0.0, 1.0)),
                (Shown::Unset, None) => Some(1.0),
                _ => None,
            },
        };
        if !has_gradient
            && let Some(opacity) = root_opacity
            && let Some(bg) = self.m().each(&el.attributes).find(|attr| attr.name.text == "background-color")
            && let (bg_value, None) = bg.held(el.disabled.as_ref())
        {
            let colors = match bg_value {
                Shown::Color(colors) => Some(colors),
                Shown::Token(token_id) => self.program.tokens.get(token_id.0).map(|token| &token.colors),
                _ => None,
            };
            if let Some(colors) = colors {
                let scale_alpha = |argb: u32| -> u32 {
                    let a = ((argb >> 24) & 0xff) as f64;
                    let scaled = (a * opacity).round().clamp(0.0, 255.0) as u32;
                    (scaled << 24) | (argb & 0x00ff_ffff)
                };
                let light = primer_plan::property::look::color(&colors.light).map(scale_alpha).unwrap_or(0);
                let dark = colors
                    .dark
                    .as_deref()
                    .and_then(primer_plan::property::look::color)
                    .map(scale_alpha)
                    .unwrap_or(light);
                bars.root_backdrop_light = light;
                bars.root_backdrop_dark = dark;
            }
        }
        if bars != primer_plan::ComponentSystemBars::default() {
            self.b.system_bars(id, bars);
        }
    }

    /// `key` of `object`, a text's label the machine writes, set to what
    /// its record is read as: `label` while it is not empty, else `words`
    /// joined ([`semantics::spoken`]).
    fn spoken_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, label: &'p Expr, words: &[&'p Expr], cx: &Cx<'p>) {
        self.at = (cx.file, label.span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.spoken(&mut code, cx, label, words);
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// `key` of `object`, what an `input` shows while its value is empty:
    /// `placeholder` while `value` is empty, else nothing.
    fn placeholder_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, placeholder: &'p Expr, value: &'p Expr, cx: &Cx<'p>) {
        self.at = (cx.file, placeholder.span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.placeholder(&mut code, cx, placeholder, value);
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// The body of [`Self::placeholder_binding`].
    fn placeholder(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, placeholder: &'p Expr, value: &'p Expr) -> Gen {
        let shown = code.label();
        let end = code.label();
        self.expr_as(code, cx, value, &Ty::Text)?;
        code.text("");
        code.i(Instr::NotEqual);
        code.jump_if_false(shown);
        code.text("");
        code.jump(end);
        code.place(shown);
        self.expr_as(code, cx, placeholder, &Ty::Text)?;
        code.place(end);
        Ok(())
    }

    /// `key` of `object`, the `input` at `at`, whether the host places the
    /// platform's own controls: the one read of
    /// [`EnvField::PlatformControls`], which the compiler writes and no
    /// author can.
    fn platform_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, at: Span, cx: &Cx<'p>) {
        self.at = (cx.file, at);
        let mut code = Code::new(self.program, self.meter);
        code.i(Instr::Env(EnvField::PlatformControls));
        let done = self.finished(code, Ok(()), Leaves::Value(&Ty::Boolean));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// `key` of `object`, one candidate picture of a multi-choice publish-time
    /// media `image`: `true` (hidden) while `expr` does not equal `path`,
    /// `false` (shown) when it does.
    fn picture_choice_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, expr: &'p Expr, path: &str, cx: &Cx<'p>) {
        self.at = (cx.file, expr.span);
        let mut code = Code::new(self.program, self.meter);
        let written = self.expr_as(&mut code, cx, expr, &Ty::Text).map(|()| {
            self.meter.charge(path.len());
            code.constant(Value::text(path.to_owned()), &Ty::Text);
            code.i(Instr::Equal);
            code.i(Instr::Not);
        });
        let done = self.finished(code, written, Leaves::Value(&Ty::Boolean));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// `key` of `object`, a `scene3d`'s reactive `environment=` preset mapped
    /// from its preset name (`"studio"`, `"warm"`, `"cool"`, `"dark"`,
    /// `"sunset"`, `"neon"`) to its schema enum integer (`0..=5`).
    fn scene3d_environment_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, expr: &'p Expr, cx: &Cx<'p>) {
        self.at = (cx.file, expr.span);
        let mut code = Code::new(self.program, self.meter);
        let body = (|| -> Gen {
            let local = self.within(code.local())?;
            self.expr_as(&mut code, cx, expr, &Ty::Text)?;
            code.i(Instr::SetLocal(local));
            let end = code.label();
            for (word, preset) in [ // unmetered: fixed five environment preset words
                ("warm", 1.0),
                ("cool", 2.0),
                ("dark", 3.0),
                ("sunset", 4.0),
                ("neon", 5.0),
            ] {
                let next = code.label();
                code.i(Instr::Local(local));
                code.text(word);
                code.i(Instr::Equal);
                code.jump_if_false(next);
                code.i(Instr::Number(preset));
                code.jump(end);
                code.place(next);
            }
            code.i(Instr::Number(0.0));
            code.place(end);
            Ok(())
        })();
        let done = self.finished(code, body, Leaves::Value(&Ty::Number));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// `key` of `object`, an `input`'s focus refused: true while the host
    /// places the platform's controls, else while `disabled` holds.
    fn field_focus_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, disabled: &'p Expr, platform: bool, cx: &Cx<'p>) {
        self.at = (cx.file, disabled.span);
        let mut code = Code::new(self.program, self.meter);
        let body = if platform {
            let other = code.label();
            let end = code.label();
            code.i(Instr::Env(EnvField::PlatformControls));
            code.jump_if_false(other);
            code.i(Instr::Bool(true));
            code.jump(end);
            code.place(other);
            let res = self.expr_as(&mut code, cx, disabled, &Ty::Boolean);
            code.place(end);
            res
        } else {
            self.expr_as(&mut code, cx, disabled, &Ty::Boolean)
        };
        let done = self.finished(code, body, Leaves::Value(&Ty::Boolean));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    fn toggle_choice_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, checked: &'p Expr, when_true: &'p str, when_false: &'p str, cx: &Cx<'p>) {
        self.at = (cx.file, checked.span);
        let mut code = Code::new(self.program, self.meter);
        let other = code.label();
        let end = code.label();
        let body = self.expr_as(&mut code, cx, checked, &Ty::Boolean).map(|()| {
            code.jump_if_false(other);
            code.text(when_true);
            code.jump(end);
            code.place(other);
            code.text(when_false);
            code.place(end);
        });
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    fn slider_progress_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, value: &'p Expr, min: &'p Expr, max: &'p Expr, cx: &Cx<'p>) {
        self.at = (cx.file, value.span);
        let mut code = Code::new(self.program, self.meter);
        let body = (|| -> Gen {
            let v_loc = self.within(code.local())?;
            let min_loc = self.within(code.local())?;
            let span_loc = self.within(code.local())?;
            let t_loc = self.within(code.local())?;
            self.expr_as(&mut code, cx, value, &Ty::Number)?;
            code.i(Instr::SetLocal(v_loc));
            self.expr_as(&mut code, cx, min, &Ty::Number)?;
            code.i(Instr::SetLocal(min_loc));
            self.expr_as(&mut code, cx, max, &Ty::Number)?;
            code.i(Instr::Local(min_loc));
            code.i(Instr::Subtract);
            code.i(Instr::SetLocal(span_loc));
            let low = code.label();
            let high = code.label();
            let end = code.label();
            code.i(Instr::Local(span_loc));
            code.i(Instr::Number(0.0));
            code.i(Instr::Greater);
            code.jump_if_false(low);
            code.i(Instr::Local(v_loc));
            code.i(Instr::Local(min_loc));
            code.i(Instr::Subtract);
            code.i(Instr::Local(span_loc));
            code.i(Instr::Divide);
            code.i(Instr::SetLocal(t_loc));
            code.i(Instr::Local(t_loc));
            code.i(Instr::Number(0.0));
            code.i(Instr::Less);
            code.jump_if_false(high);
            code.place(low);
            code.i(Instr::Number(0.0));
            code.jump(end);
            code.place(high);
            let in_range = code.label();
            code.i(Instr::Local(t_loc));
            code.i(Instr::Number(1.0));
            code.i(Instr::Greater);
            code.jump_if_false(in_range);
            code.i(Instr::Number(100.0));
            code.jump(end);
            code.place(in_range);
            code.i(Instr::Local(t_loc));
            code.i(Instr::Number(100.0));
            code.i(Instr::Multiply);
            code.place(end);
            Ok(())
        })();
        let done = self.finished(code, body, Leaves::Value(&Ty::Number));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    fn emit_progress_percent(&mut self, code: &mut Code<'p>, value: &'p Expr, max: &'p Expr, cx: &Cx<'p>) -> Gen {
        let v_loc = self.within(code.local())?;
        let max_loc = self.within(code.local())?;
        self.expr_as(code, cx, value, &Ty::Number)?;
        code.i(Instr::SetLocal(v_loc));
        self.expr_as(code, cx, max, &Ty::Number)?;
        code.i(Instr::SetLocal(max_loc));
        let low = code.label();
        let high = code.label();
        let end = code.label();
        // Clamp before dividing so huge finite ratios (e.g. 1e308 / 1e-308)
        // return 100.0 cleanly instead of overflowing to `TripKind::Number`.
        code.i(Instr::Local(max_loc));
        code.i(Instr::Number(0.0));
        code.i(Instr::Greater);
        code.jump_if_false(low);
        code.i(Instr::Local(v_loc));
        code.i(Instr::Number(0.0));
        code.i(Instr::Greater);
        code.jump_if_false(low);
        code.i(Instr::Local(v_loc));
        code.i(Instr::Local(max_loc));
        code.i(Instr::Less);
        code.jump_if_false(high);
        code.i(Instr::Local(v_loc));
        code.i(Instr::Local(max_loc));
        code.i(Instr::Divide);
        code.i(Instr::Number(100.0));
        code.i(Instr::Multiply);
        code.jump(end);
        code.place(low);
        code.i(Instr::Number(0.0));
        code.jump(end);
        code.place(high);
        code.i(Instr::Number(100.0));
        code.place(end);
        Ok(())
    }

    fn progress_fill_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, value: &'p Expr, max: &'p Expr, cx: &Cx<'p>) {
        self.at = (cx.file, value.span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.emit_progress_percent(&mut code, value, max, cx);
        let done = self.finished(code, body, Leaves::Value(&Ty::Number));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    fn progress_value_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, value: &'p Expr, max: &'p Expr, cx: &Cx<'p>) {
        self.at = (cx.file, value.span);
        let mut code = Code::new(self.program, self.meter);
        let body = (|| -> Gen {
            self.emit_progress_percent(&mut code, value, max, cx)?;
            code.i(Instr::Call(Builtin::NumberText.number()));
            code.text("%");
            code.i(Instr::Concat);
            Ok(())
        })();
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    #[allow(clippy::too_many_arguments)]
    fn select_display_binding(
        &mut self,
        id: ComponentId,
        object: ObjectId,
        key: &str,
        value: &'p Expr,
        placeholder: Option<&'p Expr>,
        options: &[(Vec<look::SelectOptionGuard<'p>>, &'p Expr, &'p Expr)],
        cx: &Cx<'p>,
    ) {
        self.at = (cx.file, value.span);
        let mut code = Code::new(self.program, self.meter);
        let body = (|| -> Gen {
            let val_loc = self.within(code.local())?;
            self.expr_as(&mut code, cx, value, &Ty::Text)?;
            code.i(Instr::SetLocal(val_loc));
            let end = code.label();
            for (guards, opt_val, opt_label) in self.m().each(options) {
                let next = code.label();
                for guard in self.m().each(guards) {
                    match *guard {
                        look::SelectOptionGuard::Bool(cond, want) => {
                            self.expr_as(&mut code, cx, cond, &Ty::Boolean)?;
                            if !want {
                                code.i(Instr::Not);
                            }
                            code.jump_if_false(next);
                        }
                        look::SelectOptionGuard::Arm(arm_expr, index) => {
                            self.expr_as(&mut code, cx, arm_expr, &Ty::Number)?;
                            code.i(Instr::Number(index as f64));
                            code.i(Instr::Equal);
                            code.jump_if_false(next);
                        }
                    }
                }
                code.i(Instr::Local(val_loc));
                self.expr_as(&mut code, cx, opt_val, &Ty::Text)?;
                code.i(Instr::Equal);
                code.jump_if_false(next);
                self.expr_as(&mut code, cx, opt_label, &Ty::Text)?;
                code.jump(end);
                code.place(next);
            }
            match placeholder {
                Some(placeholder) => self.expr_as(&mut code, cx, placeholder, &Ty::Text)?,
                None => code.text(""),
            }
            code.place(end);
            Ok(())
        })();
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    fn button_label_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, span: Span, label: Option<&'p Expr>, words: &[&'p Expr], cx: &Cx<'p>) {
        self.at = (cx.file, label.map_or(span, |e| e.span));
        let mut code = Code::new(self.program, self.meter);
        let body = match label {
            Some(label) => self.spoken(&mut code, cx, label, words),
            None if words.is_empty() => {
                code.text("");
                Ok(())
            }
            None => (|| -> Gen {
                for (index, expr) in self.m().each(words.iter().enumerate()) {
                    self.expr_as(&mut code, cx, expr, &Ty::Text)?;
                    if index > 0 {
                        code.i(Instr::Concat);
                    }
                }
                Ok(())
            })(),
        };
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// `key` of `object`, the hidden state of a record of the element at
    /// `at` of `heard`, its text's or its box's: true while any way it is
    /// hidden holds ([`semantics::Hidden`]). The body reads every element
    /// each way tests, so the machine writes it again in the batch that
    /// changes any of them.
    #[allow(clippy::too_many_arguments)]
    fn hidden_binding(&mut self, id: ComponentId, object: ObjectId, key: &str, heard: &Heard<'p>, at: usize, text: bool, site_prop: Option<u16>, cx: &Cx<'p>) {
        let Some(row) = heard.row(at) else {
            let _ = self.fault("a hidden state of an element no row holds");
            return;
        };
        let hidden = if text { row.text_hidden.as_ref() } else { Some(&row.hidden) };
        let Some(hidden) = hidden else {
            let _ = self.fault("a hidden state of a text an element does not show");
            return;
        };
        self.hidden_bound(id, object, key, heard, hidden, site_prop, cx);
    }

    /// The binding of `key` of `object` that works out whether a record
    /// `hidden` is hidden, as the view runs: an element's record (optionally
    /// OR'd with a synthetic inherited `hidden` prop `site_prop`), or the
    /// record under a use's host.
    fn hidden_bound(&mut self, id: ComponentId, object: ObjectId, key: &str, heard: &Heard<'p>, hidden: &semantics::Hidden, site_prop: Option<u16>, cx: &Cx<'p>) {
        let mut code = Code::new(self.program, self.meter);
        let body = if let Some(prop) = site_prop {
            let end = code.label();
            code.of(Instr::Prop(prop), &Ty::Boolean);
            let check_own = code.label();
            code.jump_if_false(check_own);
            code.i(Instr::Bool(true));
            code.jump(end);
            code.place(check_own);
            let res = self.hidden_read(&mut code, cx, heard, hidden);
            code.place(end);
            res
        } else {
            self.hidden_read(&mut code, cx, heard, hidden)
        };
        let done = self.finished(code, body, Leaves::Value(&Ty::Boolean));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// Binding on a root element whose screen-reader hiding comes solely from
    /// the component's synthetic `inherited.hidden` prop.
    fn inherited_hidden_binding(&mut self, id: ComponentId, object: ObjectId, span: Span, prop: u16, cx: &Cx<'p>) {
        self.at = (cx.file, span);
        let mut code = Code::new(self.program, self.meter);
        code.of(Instr::Prop(prop), &Ty::Boolean);
        let done = self.finished(code, Ok(()), Leaves::Value(&Ty::Boolean));
        self.names(&[semantics::HIDDEN_KEY]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, semantics::HIDDEN_KEY, |e| done.replay(e, strings, meter));
    }

    /// Binding on a root element whose `position` (normal/relative vs
    /// absolute) follows the component's synthetic `inherited.stack` prop
    /// (`0` normal, `1` stack flow, `2` stack float).
    #[allow(clippy::too_many_arguments)]
    fn inherited_stack_binding(&mut self, id: ComponentId, object: ObjectId, span: Span, tag: &str, prop: u16, flow_top: bool, cx: &Cx<'p>) {
        self.at = (cx.file, span);
        let mut code = Code::new(self.program, self.meter);
        let no = code.label();
        let end = code.label();
        let rest_pos = if tag == "stack" || tag == words::INPUT { look::POSITION_RELATIVE } else { 0 };
        code.of(Instr::Prop(prop), &Ty::Number);
        if flow_top {
            code.i(Instr::Number(2.0));
            code.i(Instr::Equal);
        } else {
            code.i(Instr::Number(0.0));
            code.i(Instr::NotEqual);
        }
        code.jump_if_false(no);
        code.i(Instr::Number(f64::from(look::POSITION_ABSOLUTE)));
        code.jump(end);
        code.place(no);
        code.i(Instr::Number(f64::from(rest_pos)));
        code.place(end);
        let done = self.finished(code, Ok(()), Leaves::Value(&Ty::Number));
        self.names(&[super::INHERITED_STACK_KEY]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, super::INHERITED_STACK_KEY, |e| done.replay(e, strings, meter));
    }

    /// Binding on an element or placed use whose screen-level `move` flight
    /// key (`key`) is suppressed to `0` when the component is placed inside
    /// another component (`prop == true`).
    /// Emits a `BindingRow` evaluating a dynamic `shared-element=` expression
    /// into a `string` value on `(id, object, words::SHARED_ELEMENT)`.
    fn shared_element_binding(&mut self, id: ComponentId, object: ObjectId, shared: &'p crate::checked::Shown, cx: &Cx<'p>) {
        let Some(expr) = (match shared {
            crate::checked::Shown::Bound(expr) | crate::checked::Shown::Fixed(expr) => Some(expr),
            _ => None,
        }) else {
            return;
        };
        self.at = (cx.file, expr.span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.expr(&mut code, cx, expr);
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[words::SHARED_ELEMENT]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, words::SHARED_ELEMENT, |e| done.replay(e, strings, meter));
    }

    fn inherited_flight_key_binding(&mut self, id: ComponentId, object: ObjectId, span: Span, prop: u16, key: u32, cx: &Cx<'p>) {
        self.at = (cx.file, span);
        let mut code = Code::new(self.program, self.meter);
        let keep = code.label();
        let end = code.label();
        code.of(Instr::Prop(prop), &Ty::Boolean);
        code.jump_if_false(keep);
        code.i(Instr::Number(0.0));
        code.jump(end);
        code.place(keep);
        code.i(Instr::Number(f64::from(key)));
        code.place(end);
        let done = self.finished(code, Ok(()), Leaves::Value(&Ty::Number));
        self.names(&[super::INHERITED_FLIGHT_KEY]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, super::INHERITED_FLIGHT_KEY, |e| done.replay(e, strings, meter));
    }

    /// Whether a record `hidden` is hidden, as a boolean: true while every
    /// test of one of its ways holds.
    fn hidden_read(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, heard: &Heard<'p>, hidden: &semantics::Hidden) -> Gen {
        let end = code.label();
        for way in self.m().each(hidden.ways()) {
            let next = code.label();
            for atom in self.m().each(way) {
                self.atom(code, cx, heard, *atom)?;
                code.jump_if_false(next);
            }
            code.i(Instr::Bool(true));
            code.jump(end);
            code.place(next);
        }
        code.i(Instr::Bool(false));
        code.place(end);
        Ok(())
    }

    /// Whether `atom` holds, as a boolean: the role of its element is one
    /// of its roles, or the label that names its record has words.
    fn atom(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, heard: &Heard<'p>, atom: Atom) -> Gen {
        let Some(row) = heard.row(atom.at) else {
            return Err(self.fault("a test of an element no row holds"));
        };
        match atom.test {
            Test::Role(roles) => {
                let Some(role) = row.role() else {
                    return Err(self.fault("a test of a role no element gives"));
                };
                self.at = (cx.file, role.span);
                let local = self.within(code.local())?;
                self.expr(code, cx, role)?;
                code.i(Instr::SetLocal(local));
                let read = code.label();
                // Each role by its word, `roles` holding each by its place
                // in the language's list.
                for word in self.m().each(words::ROLE_WORDS.words.iter().enumerate()).filter(|(at, _)| roles & (1 << at) != 0).map(|(_, word)| *word) {
                    let next = code.label();
                    code.i(Instr::Local(local));
                    code.word(word, &role.ty);
                    code.i(Instr::Equal);
                    code.jump_if_false(next);
                    code.i(Instr::Bool(true));
                    code.jump(read);
                    code.place(next);
                }
                code.i(Instr::Bool(false));
                code.place(read);
            }
            Test::Labeled => {
                let Some(label) = row.label() else {
                    return Err(self.fault("a test of a label no element gives"));
                };
                self.at = (cx.file, label.span);
                self.expr_as(code, cx, label, &Ty::Text)?;
                code.text("");
                code.i(Instr::NotEqual);
            }
        }
        if !atom.holds {
            code.i(Instr::Not);
        }
        Ok(())
    }

    /// `label` while it is not empty, else `words` joined, as text.
    fn spoken(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, label: &'p Expr, words: &[&'p Expr]) -> Gen {
        let other = code.label();
        let end = code.label();
        self.expr_as(code, cx, label, &Ty::Text)?;
        code.text("");
        code.i(Instr::NotEqual);
        code.jump_if_false(other);
        self.expr_as(code, cx, label, &Ty::Text)?;
        code.jump(end);
        code.place(other);
        if words.is_empty() {
            code.text("");
        } else {
            for (index, expr) in self.m().each(words.iter().enumerate()) {
                self.expr_as(code, cx, expr, &Ty::Text)?;
                if index > 0 {
                    code.i(Instr::Concat);
                }
            }
        }
        code.place(end);
        Ok(())
    }

    /// One property of the look the machine works out: `key` of `object`,
    /// `value`, or `part` while `disabled` holds. A number while every value
    /// it may be is one, else text in the form the look is written in, so
    /// one conversion reads both ([`primer_plan::property::ValueKind::written`]).
    #[allow(clippy::too_many_arguments)]
    fn look_binding(
        &mut self,
        id: ComponentId,
        object: ObjectId,
        element: &'p ElementDecl,
        key: &str,
        value: &'p Shown,
        disabled: Option<(&'p Expr, &'p Shown)>,
        inks: &Inks<'p>,
        at: usize,
        cx: &Cx<'p>,
    ) {
        let Some(property) = look::property(key) else { return };
        let span = self.m().each(&element.attributes).find(|attribute| attribute.name.text == key).map_or(element.tag.span, |attribute| written_at(element, attribute));
        self.at = (cx.file, span);
        let numeric = look::numeric(self.m(), property, value) && disabled.is_none_or(|(_, part)| look::numeric(self.m(), property, part));
        let ty = if numeric { Ty::Number } else { Ty::Text };
        let looked = Looked { property, tag: element.tag.text.as_str(), inks, at, scheme_source: SchemeSource::Live };
        let mut code = Code::new(self.program, self.meter);
        let body = match disabled {
            Some((condition, part)) => self.chosen_look(&mut code, cx, looked, condition, part, value, &ty),
            None => self.look(&mut code, cx, looked, value, &ty),
        };
        let done = self.finished(code, body, Leaves::Value(&ty));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// A `canvas` `Input<Color>` worked out as the view runs (e.g. a light/dark
    /// theme token, choice, or dynamic string color).
    #[allow(clippy::too_many_arguments)]
    fn canvas_color_binding(
        &mut self,
        id: ComponentId,
        object: ObjectId,
        element: &'p ElementDecl,
        key: &str,
        value: &'p Shown,
        inks: &Inks<'p>,
        at: usize,
        cx: &Cx<'p>,
    ) {
        let Some(property) = look::property("color") else { return };
        let span = element
            .canvas
            .as_ref()
            .and_then(|canvas| self.m().each(&canvas.inputs).find(|input| input.name.text == key))
            .map_or(element.tag.span, |input| input.span);
        self.at = (cx.file, span);
        let looked = Looked { property, tag: element.tag.text.as_str(), inks, at, scheme_source: SchemeSource::Live };
        let mut code = Code::new(self.program, self.meter);
        let body = self.look(&mut code, cx, looked, value, &Ty::Text);
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// `key` of `object`, the face of `element`, a text that switches
    /// between faces as the view runs: its weight, as `font-weight`'s look
    /// is worked out ([`Self::look`]), then a space, then its slant, each
    /// under the element's `disabled=` ([`AttributeDecl::held`]), so
    /// `700 italic` ([`words::FACE_KEY`]). The scene reads it as a weight
    /// and slant written out choose a face
    /// ([`primer_plan::Tables::face_asset`]).
    #[allow(clippy::too_many_arguments)]
    fn face_binding(
        &mut self,
        id: ComponentId,
        object: ObjectId,
        element: &'p ElementDecl,
        key: &str,
        (weight, slant): (Option<&'p AttributeDecl>, Option<&'p AttributeDecl>),
        inks: &Inks<'p>,
        at: usize,
        cx: &Cx<'p>,
    ) {
        self.at = (cx.file, element.tag.span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.face(&mut code, cx, element, (weight, slant), inks, at);
        let done = self.finished(code, body, Leaves::Value(&Ty::Text));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// The body of [`Self::face_binding`].
    fn face(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, element: &'p ElementDecl, (weight, slant): (Option<&'p AttributeDecl>, Option<&'p AttributeDecl>), inks: &Inks<'p>, at: usize) -> Gen {
        let Some(property) = look::property(words::FONT_WEIGHT) else {
            return Err(self.fault("a face with no weight to work out"));
        };
        let looked = Looked { property, tag: element.tag.text.as_str(), inks, at, scheme_source: SchemeSource::Live };
        let disabled = element.disabled.as_ref();
        let (value, part) = weight.map_or((&look::UNSET, None), |weight| weight.held(disabled));
        match part {
            Some((condition, part)) => self.chosen_look(code, cx, looked, condition, part, value, &Ty::Text)?,
            None => self.look(code, cx, looked, value, &Ty::Text)?,
        }
        code.text(" ");
        code.i(Instr::Concat);
        let (value, part) = slant.map_or((&look::UNSET, None), |slant| slant.held(disabled));
        match part {
            Some((condition, part)) => {
                let other = code.label();
                let end = code.label();
                self.expr(code, cx, condition)?;
                code.jump_if_false(other);
                self.slant(code, cx, part)?;
                code.jump(end);
                code.place(other);
                self.slant(code, cx, value)?;
                code.place(end);
            }
            None => self.slant(code, cx, value)?,
        }
        code.i(Instr::Concat);
        Ok(())
    }

    /// A `font-style`'s value as text: its word, `normal` where none is
    /// given, what is read or built as the view runs as the machine works
    /// it out, and a style chosen as the view runs as a choice between its
    /// two.
    fn slant(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, shown: &'p Shown) -> Gen {
        self.deeper()?;
        let result = self.slant_at(code, cx, shown);
        self.shallower();
        result
    }

    fn slant_at(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, shown: &'p Shown) -> Gen {
        match shown {
            Shown::Unset => code.text(words::UPRIGHT),
            Shown::Keyword(word) => code.text(word.as_str()),
            Shown::Bound(expr) | Shown::Fixed(expr) => self.worked_look(code, cx, expr, &Ty::Text)?,
            Shown::Chosen { condition, then, otherwise } => {
                let other = code.label();
                let end = code.label();
                self.expr(code, cx, condition)?;
                code.jump_if_false(other);
                self.slant(code, cx, then)?;
                code.jump(end);
                code.place(other);
                self.slant(code, cx, otherwise)?;
                code.place(end);
            }
            _ => return Err(self.fault("a `font-style` that is no slant")),
        }
        Ok(())
    }

    /// `then` while `condition` holds, else `otherwise`, each as `ty`.
    #[allow(clippy::too_many_arguments)]
    fn chosen_look(
        &mut self,
        code: &mut Code<'p>,
        cx: &Cx<'p>,
        looked: Looked<'_, 'p>,
        condition: &'p Expr,
        then: &'p Shown,
        otherwise: &'p Shown,
        ty: &Ty,
    ) -> Gen {
        let other = code.label();
        let end = code.label();
        self.expr(code, cx, condition)?;
        code.jump_if_false(other);
        self.look(code, cx, looked, then, ty)?;
        code.jump(end);
        code.place(other);
        self.look(code, cx, looked, otherwise, ty)?;
        code.place(end);
        Ok(())
    }

    /// `shown` as `ty`: what is written out as the language's own value
    /// ([`look::written_out`]), what is read or built as the view runs as
    /// the machine works it out, and a style chosen as the view runs as a
    /// choice between its two. A number where text goes is the text the
    /// language writes it as. A color left out that the machine works out
    /// is the look of the `color` it inherits, or its own.
    fn look(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, looked: Looked<'_, 'p>, shown: &'p Shown, ty: &Ty) -> Gen {
        self.deeper()?;
        let result = self.look_at(code, cx, looked, shown, ty);
        self.shallower();
        result
    }

    fn look_at(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, looked: Looked<'_, 'p>, shown: &'p Shown, ty: &Ty) -> Gen {
        if let Shown::Chosen { condition, then, otherwise } = shown {
            return self.chosen_look(code, cx, looked, condition, then, otherwise, ty);
        }
        let Some(inherits) = looked.inherits() else {
            return Err(self.fault("an element of the view with no color worked out"));
        };
        let program = self.program;
        match look::written_out(self.m(), &program.tokens, looked.property, looked.tag, shown, inherits) {
            Some(Value::Number(number)) if *ty == Ty::Text => code.constant(Value::text(number.text()), ty),
            Some(value) => code.constant(value, ty),
            None => match shown {
                Shown::Bound(expr) | Shown::Fixed(expr) => self.worked_look(code, cx, expr, ty)?,
                Shown::Unset => {
                    let ink = match looked.property.initial {
                        // A text with no size: the tree a written `1rem`
                        // gives, worked out as that one is.
                        look::Initial::Rem(rems) => return self.environed(code, Environed::Length(&Calc::Rem(rems)), None, looked.scheme_source, ty),
                        look::Initial::CurrentColor => inherits.own,
                        _ => inherits.above,
                    };
                    let look::Ink::Worked(source) = ink else {
                        return Err(self.fault("a color left out with no color to draw in"));
                    };
                    if matches!(looked.property.initial, look::Initial::Hint) {
                        return self.faded_ink(code, cx, looked.inks, source, looked.scheme_source, ty);
                    }
                    self.inked(code, cx, looked.inks, source, looked.scheme_source, ty)?;
                }
                shown => match shown.environed(&program.tokens) {
                    Some(environed) => {
                        let dark_prop = inherits
                            .inherited_scheme
                            .then(|| cx.component.and_then(|c| self.inherited_props.get(c)).and_then(|p| p.dark))
                            .flatten();
                        self.environed(code, environed, dark_prop, looked.scheme_source, ty)?;
                    }
                    None => return Err(self.fault("a look with no value")),
                },
            },
        }
        Ok(())
    }

    /// A placeholder's color on a side of a `class=` choice that leaves it
    /// to the element above, whose `color` the machine works out from the
    /// scheme (`light-dark()` or a token): that color at a third in each
    /// scheme. The checker refuses one worked out from anything else
    /// (`placeholder.chosen`).
    fn faded_ink(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, inks: &Inks<'p>, source: look::ColorSource, scheme_source: SchemeSource, ty: &Ty) -> Gen {
        let look::ColorSource::Element(source) = source else {
            return Err(self.refuse_here(
                ids::PLACEHOLDER_CHOSEN,
                format!(
                    "this `{}=` chooses a style with no `{}{}`, and the text color it inherits from above the component is worked out as the view runs",
                    words::CLASS,
                    words::PART_MARK,
                    words::PLACEHOLDER
                ),
                ids::PLACEHOLDER_CHOSEN.remedy(),
            ));
        };
        let program = self.program;
        let colors = inks.colored(source).filter(|(_, attribute)| attribute.disabled.is_none()).and_then(|(_, attribute)| attribute.value.environed(&program.tokens));
        let Some(Environed::Color(colors)) = colors else {
            return Err(self.fault("a placeholder's color above it that the machine works out"));
        };
        self.m().charge(colors.light.len().saturating_add(colors.dark.as_ref().map_or(0, String::len)));
        let (Some(light), dark) = (super::scene::faded_written(&colors.light), colors.dark.as_deref().map(super::scene::faded_written)) else {
            return Err(self.fault("a color above that is no color"));
        };
        let faded = match dark {
            Some(Some(dark)) => Colors::new(light, dark),
            Some(None) => return Err(self.fault("a color above that is no color")),
            None => Colors::one(light),
        };
        let dark_prop = inks
            .of(source)
            .is_some_and(|inherits| inherits.inherited_scheme)
            .then(|| cx.component.and_then(|c| self.inherited_props.get(c)).and_then(|p| p.dark))
            .flatten();
        schemed(code, &faded, dark_prop, scheme_source, ty);
        Ok(())
    }

    /// A value of the look the environment decides, worked out from it as
    /// the view runs, as `ty`: the one body for each kind of value that
    /// reads the environment.
    fn environed(&mut self, code: &mut Code<'p>, environed: Environed<'_>, dark_prop: Option<u16>, scheme_source: SchemeSource, ty: &Ty) -> Gen {
        match environed {
            Environed::Color(colors) => schemed(code, colors, dark_prop, scheme_source, ty),
            Environed::Length(calc) => {
                self.calc(code, calc)?;
                if *ty == Ty::Text {
                    code.i(Instr::Call(Builtin::NumberText.number()));
                }
            }
        }
        Ok(())
    }

    /// The number of points `calc` is, worked out as the view runs: each
    /// inset, the text size and a text style's size or weight read from
    /// the environment, and the arithmetic every value body does.
    fn calc(&mut self, code: &mut Code<'p>, calc: &Calc) -> Gen {
        self.deeper()?;
        let result = self.calc_at(code, calc);
        self.shallower();
        result
    }

    fn calc_at(&mut self, code: &mut Code<'p>, calc: &Calc) -> Gen {
        match calc {
            Calc::Points(points) => code.i(Instr::Number(*points)),
            Calc::Inset(inset) => code.i(Instr::Env(match inset {
                Inset::Top => EnvField::InsetTop,
                Inset::Right => EnvField::InsetRight,
                Inset::Bottom => EnvField::InsetBottom,
                Inset::Left => EnvField::InsetLeft,
            })),
            Calc::Width => code.i(Instr::Env(EnvField::Width)),
            Calc::Height => code.i(Instr::Env(EnvField::Height)),
            Calc::KeyboardInsetHeight => code.i(Instr::Env(EnvField::KeyboardInsetHeight)),
            Calc::BottomInset => code.i(Instr::Env(EnvField::BottomInset)),
            // A number of the person's text size: the size times it.
            Calc::Rem(rems) => {
                code.i(Instr::Env(EnvField::TextSize));
                code.i(Instr::Number(*rems));
                code.i(Instr::Multiply);
            }
            // A text style's size or weight, as the client says it.
            Calc::StyleSize(style) => code.i(Instr::Env(EnvField::StyleSize(*style))),
            Calc::StyleWeight(style) => code.i(Instr::Env(EnvField::StyleWeight(*style))),
            Calc::Add(left, right) | Calc::Subtract(left, right) => {
                self.calc(code, left)?;
                self.calc(code, right)?;
                code.i(if matches!(calc, Calc::Add(..)) { Instr::Add } else { Instr::Subtract });
            }
            Calc::Multiply(length, by) | Calc::Divide(length, by) => {
                self.calc(code, length)?;
                code.i(Instr::Number(*by));
                code.i(if matches!(calc, Calc::Multiply(..)) { Instr::Multiply } else { Instr::Divide });
            }
        }
        Ok(())
    }

    /// `expr`, a look read as the view runs or built from other values, as
    /// `ty`: a number where text goes is the text the language writes it
    /// as.
    fn worked_look(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, expr: &'p Expr, ty: &Ty) -> Gen {
        self.expr(code, cx, expr)?;
        if *ty == Ty::Text && expr.ty == Ty::Number {
            code.i(Instr::Call(Builtin::NumberText.number()));
        }
        Ok(())
    }

    /// The `color` of `source` (an element in its view's order or the
    /// component's inherited `color` prop), which the machine works out, as
    /// `ty`: its value, or its look while disabled when its `disabled=` holds.
    fn inked(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, inks: &Inks<'p>, source: look::ColorSource, scheme_source: SchemeSource, ty: &Ty) -> Gen {
        let source = match source {
            look::ColorSource::Element(at) => at,
            look::ColorSource::Inherited => {
                let inherited = cx.component.and_then(|c| self.inherited_props.get(c)).copied().unwrap_or_default();
                let Some(prop) = inherited.color else {
                    return Err(self.fault("an inherited color with no synthetic color prop"));
                };
                read_inherited_color_pair(code, prop, inherited.color_dark, scheme_source, ty);
                return Ok(());
            }
        };
        let (Some((element, attribute)), Some(inherits), Some(property)) = (inks.colored(source), inks.of(source), look::property("color")) else {
            return Err(self.fault("a color worked out by an element with no `color`"));
        };
        let program = self.program;
        let looked = Looked { property, tag: element.tag.text.as_str(), inks, at: source, scheme_source };
        // Drawn by what follows it, whether or not it has a binding of its
        // own.
        let inherits = Inherits { followed: true, ..inherits };
        match look::attribute(self.m(), &program.tokens, element, attribute, inherits) {
            Writer::Machine(Worked::Look { value, disabled: Some((condition, part)) }) => self.chosen_look(code, cx, looked, condition, part, value, ty),
            Writer::Machine(Worked::Look { value, disabled: None }) => self.look(code, cx, looked, value, ty),
            _ => Err(self.fault("a color worked out that the machine does not write")),
        }
    }

    /// The refusals of `element`'s look: a text's look on an element that
    /// shows no text (`style.text_only`), and two properties that set one
    /// value of its look when either is worked out as the view runs
    /// (`style.two_writers`): `flex` and `flex-grow` both set how much
    /// spare room it takes. A `padding` or `margin` is never one of them:
    /// the checker places it as its four sides, the later written winning.
    fn look_refusals(&mut self, element: &'p ElementDecl, inherits: Inherits<'_>, cx: &Cx<'p>) {
        let (meter, program) = (self.m(), self.program);
        let tokens = &program.tokens;
        let looks: Vec<(&'p AttributeDecl, &'static Property, bool)> = meter
            .each(&element.attributes)
            .filter_map(|attribute| {
                let property = look::property(&attribute.name.text)?;
                Some((attribute, property, matches!(look::attribute(meter, tokens, element, attribute, inherits), Writer::Machine(_))))
            })
            .collect();
        for (attribute, property, machine) in self.m().each(&looks) {
            if property.text && !(element.shows_text() || element.paragraph()) {
                self.at = (cx.file, written_at(element, attribute));
                let message = format!("`{}` is a text's look, and this `{}` shows no text", property.name, element.tag.text);
                let _ = self.refuse_here(ids::STYLE_TEXT_ONLY, message, ids::STYLE_TEXT_ONLY.remedy());
            } else if property.name == words::TEXT_DECORATION && element.input.is_some() {
                self.at = (cx.file, written_at(element, attribute));
                let message = format!("`{}` draws nothing on an `input`: a text field draws its text natively with no underline or line-through", property.name);
                let _ = self.refuse_here(ids::INPUT_DECORATION, message, ids::INPUT_DECORATION.remedy());
            }
            // Every element beneath takes it, so the scene writes it into
            // each where the view is written ([`super::scene`]).
            if *machine && property.name == words::VISIBILITY {
                self.at = (cx.file, written_at(element, attribute));
                let message = format!(
                    "this `{}`'s `{}` is worked out as the view runs, and every element beneath it takes its `{}`, which is written out where the view is",
                    element.tag.text,
                    words::VISIBILITY,
                    words::VISIBILITY
                );
                let _ = self.refuse_here(ids::VISIBILITY_WORKED, message, ids::VISIBILITY_WORKED.remedy());
            }
        }
        for (later, (attribute, property, machine)) in self.m().each(looks.iter().enumerate()) {
            let earlier = looks.get(..later).unwrap_or_default();
            let found = self.m().each(earlier).find(|(_, other, written)| (*machine || *written) && property.overlaps(other));
            if let Some((other, _, _)) = found {
                self.at = (cx.file, written_at(element, attribute));
                let message = format!(
                    "`{}` and `{}` both set one value of this `{}`'s look, and one of them is worked out as the view runs",
                    other.name.text, attribute.name.text, element.tag.text
                );
                let _ = self.refuse_here(ids::STYLE_TWO_WRITERS, message, ids::STYLE_TWO_WRITERS.remedy());
            }
        }
    }

    /// The refusals of a `scroll`, the element placed at `at` of
    /// `placed`, each once: one with no height of its own
    /// (`scroll.unbounded`, at its tag), and a property of its look that
    /// lays out a flex box (`scroll.look`, at the first such attribute, or
    /// at the `class=` that gives it).
    ///
    /// It is refused unless a height reaches it from outside
    /// ([`height_from_outside`]), with a message that names why none does:
    /// `flex` in a column with no height to share, a column in between that
    /// grows to fit what it holds, a percent `height` or `max-height` of a
    /// height the element it is in does not have, or a `row` with no
    /// height; otherwise that nothing gives it one.
    /// A component's root `scroll` is refused with no height of its own
    /// even where a use gives its host one: a use fits its root to the host
    /// only when the use is sized, and a route and a `for` row never fit
    /// it. `height=100%` on the root holds in each.
    fn scroll_refusals(&mut self, at: usize, placed: &[Placed<'p>], cx: &Cx<'p>) {
        let Some(one) = placed.get(at) else { return };
        let element = one.element;
        if element.tag.text != "scroll" {
            return;
        }
        if element.scroll_axis != crate::checked::ScrollAxis::X {
            let message = match height_from_outside(self.m(), at, placed) {
                Outside::Given | Outside::AtMost => None,
                Outside::Nothing => Some("nothing gives this `scroll` a height, so it is as tall as what it holds and never scrolls".to_owned()),
                Outside::NoShare => Some("the `column` around this `scroll` has no height to share, so `flex` gives the `scroll` none and it never scrolls".to_owned()),
                Outside::Grows => Some("the `column` around this `scroll` grows to fit what it holds, so the `scroll` does too and never scrolls".to_owned()),
                Outside::Percent { name, share, of } => {
                    Some(format!("`{name}=\"{share}%\"` is a share of a height the `{of}` around this `scroll` does not have, so the `scroll` never scrolls"))
                }
                Outside::Row => Some("the `row` around this `scroll` has no height, so the `scroll` is as tall as what it holds and never scrolls".to_owned()),
            };
            if let Some(message) = message {
                self.at = (cx.file, element.tag.span);
                let _ = self.refuse_here(ids::SCROLL_UNBOUNDED, message, ids::SCROLL_UNBOUNDED.remedy());
            }
        }
        self.flex_only_refusal(element, ids::SCROLL_LOOK, |name| format!("`{name}` spaces nothing on a `scroll`"), cx);
        self.overflow_own_refusal(element, "a `scroll` clips and scrolls its content itself", cx);
    }

    /// The refusal of an `input` that places its own line or transforms its
    /// text: a property of its look that lays out a flex box or
    /// `text-transform` (`input.look`, at the attribute or the `class=` that
    /// gives it). Its line sits centered in its content box
    /// ([`super::scene`]'s `input_field`) and shows what the person typed.
    fn input_refusals(&mut self, element: &'p ElementDecl, cx: &Cx<'p>) {
        if element.input.is_none() {
            return;
        }
        self.flex_only_refusal(element, ids::INPUT_LOOK, |name| format!("`{name}` places nothing on an `input`: its text sits centered in its content box"), cx);
        self.overflow_own_refusal(element, "an `input` clips its line and scrolls it sideways itself", cx);
        if let Some(attribute) = self.m().each(&element.attributes).find(|attribute| attribute.name.text == words::TEXT_OVERFLOW) {
            self.at = (cx.file, written_at(element, attribute));
            let message = format!("`{}` draws nothing on an `{}`: a text field scrolls its own line sideways with no ellipsis", words::TEXT_OVERFLOW, words::INPUT);
            let _ = self.refuse_here(ids::INPUT_TEXT_OVERFLOW, message, ids::INPUT_TEXT_OVERFLOW.remedy());
        }
        if let Some(attribute) = self.m().each(&element.attributes).find(|attribute| attribute.name.text == words::WHITE_SPACE) {
            self.at = (cx.file, written_at(element, attribute));
            let message = format!("`{}` does nothing on an `{}`: a text field is always one line that scrolls sideways", words::WHITE_SPACE, words::INPUT);
            let _ = self.refuse_here(ids::INPUT_WHITE_SPACE, message, ids::INPUT_WHITE_SPACE.remedy());
        }
        if let Some(attribute) = self.m().each(&element.attributes).find(|attribute| attribute.name.text == words::TEXT_TRANSFORM) {
            let own = element.span.start <= attribute.span.start && attribute.span.end <= element.span.end;
            let at = if own { attribute.span } else { element.class.unwrap_or(element.tag.span) };
            self.at = (cx.file, at);
            let message = format!("`{}` does not apply to an `{}`: a field shows what the person typed", words::TEXT_TRANSFORM, words::INPUT);
            let _ = self.refuse_here(ids::INPUT_LOOK, message, ids::INPUT_LOOK.remedy());
        }
    }

    /// Refuses `overflow` on a `scroll` or an `input` (`overflow.own`), at the
    /// attribute when written on the element or at `class=` when a style gives it.
    fn overflow_own_refusal(&mut self, element: &'p ElementDecl, why: &str, cx: &Cx<'p>) {
        let found = self.m().each(&element.attributes).find(|attribute| {
            if !matches!(attribute.name.text.as_str(), words::OVERFLOW | "overflow-x" | "overflow-y") {
                return false;
            }
            let (value, dis) = attribute.held(element.disabled.as_ref());
            !matches!(value, Shown::Unset) || dis.is_some_and(|(_, d)| !matches!(d, Shown::Unset))
        });
        if let Some(attribute) = found {
            let own = element.span.start <= attribute.span.start && attribute.span.end <= element.span.end;
            let at = if own { attribute.span } else { element.class.unwrap_or(element.tag.span) };
            self.at = (cx.file, at);
            let message = format!("`{}` cannot be set on `{}`: {why}", attribute.name.text, element.tag.text);
            let _ = self.refuse_here(ids::OVERFLOW_OWN, message, ids::OVERFLOW_OWN.remedy());
        }
    }

    /// `kind` once for `element`, which lays out what it holds itself, at
    /// the first property of its look that lays out a flex box
    /// ([`FLEX_ONLY`]): the attribute when it is written on the element,
    /// or the `class=` whose style gives it. `says` writes the message
    /// from the property's name.
    fn flex_only_refusal(&mut self, element: &'p ElementDecl, kind: ids::Kind, says: impl Fn(&str) -> String, cx: &Cx<'p>) {
        // unmetered: a fixed list of words
        let flexed = self.m().each(&element.attributes).find(|attribute| FLEX_ONLY.contains(&attribute.name.text.as_str()));
        if let Some(attribute) = flexed {
            let own = element.span.start <= attribute.span.start && attribute.span.end <= element.span.end;
            let at = if own { attribute.span } else { element.class.unwrap_or(element.tag.span) };
            self.at = (cx.file, at);
            let message = says(&attribute.name.text);
            let _ = self.refuse_here(kind, message, kind.remedy());
        }
    }

    /// Two properties that set one value of where `used` is placed when
    /// either is worked out as the view runs (`style.two_writers`), as on
    /// an element ([`Self::look_refusals`]): `flex` and `flex-grow` both
    /// set its grow.
    fn placement_refusals(&mut self, used: &'p UseDecl, cx: &Cx<'p>) {
        let (meter, program) = (self.m(), self.program);
        let places: Vec<(&'p AttributeDecl, &'static Property, bool)> = meter
            .each(&used.attributes)
            .filter_map(|attribute| Some((attribute, look::property(&attribute.name.text)?, matches!(look::placement(meter, &program.tokens, attribute), Writer::Machine(_)))))
            .collect();
        for (later, (attribute, property, machine)) in self.m().each(places.iter().enumerate()) {
            let earlier = places.get(..later).unwrap_or_default();
            let found = self.m().each(earlier).find(|(_, other, written)| (*machine || *written) && property.overlaps(other));
            if let Some((other, _, _)) = found {
                self.at = (cx.file, attribute.name.span);
                let message = format!(
                    "`{}` and `{}` both set one value of where this use of `{}` is placed, and one of them is worked out as the view runs",
                    other.name.text, attribute.name.text, used.name.text
                );
                let _ = self.refuse_here(ids::STYLE_TWO_WRITERS, message, ids::STYLE_TWO_WRITERS.remedy());
            }
        }
    }

    /// `press=`: a handler of the engine's tap on `object`, with one
    /// argument for each value what it runs takes. On a control with
    /// `disabled=`, what it runs is the action made to run the press only
    /// while that is false ([`Self::guarded`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn handler(&mut self, id: ComponentId, object: ObjectId, component: &'p ComponentDecl, element: &'p ElementDecl, press: &'p Press, event: &'static str, cx: &Cx<'p>) -> Option<HandlerId> {
        let has_payload = event == primer_plan::property::words::CHANGE
            || event == words::VIDEO_TIMEUPDATE
            || event == words::VIDEO_DURATIONCHANGE;
        self.handler_with_payload(id, object, component, element, press, event, has_payload, cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handler_with_payload(&mut self, id: ComponentId, object: ObjectId, component: &'p ComponentDecl, element: &'p ElementDecl, press: &'p Press, event: &str, has_payload: bool, cx: &Cx<'p>) -> Option<HandlerId> {
        self.handler_with_payloads(id, object, component, element, press, event, usize::from(has_payload), cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handler_with_payloads(&mut self, id: ComponentId, object: ObjectId, component: &'p ComponentDecl, element: &'p ElementDecl, press: &'p Press, event: &str, payload_count: usize, cx: &Cx<'p>) -> Option<HandlerId> {
        let (span, does, arguments, takes) = self.runs(component, press)?;
        self.at = (cx.file, span);
        let position = self.position(does.1)?;
        let does = match element.disabled.as_ref() {
            Some(Shown::Bound(condition) | Shown::Fixed(condition)) => Does::Action(self.guarded(id, object, component, press, condition, &takes, event, cx)?),
            _ if does.0 => Does::Action(position),
            _ => Does::Prop(position),
        };
        let mut dones = self.argued(arguments, &takes, cx);
        // Events carrying runtime payloads (`change`, `timeupdate`,
        // `durationchange`, `scene3d` `Event<T>`, or library host-widget events)
        // hand their action `payload_count` trailing payload values, read as
        // handler parameters `0..payload_count`.
        let mut values = Vec::new();
        if payload_count > 0 {
            if arguments.len().saturating_add(payload_count) != takes.len() {
                let _ = self.fault("an event handler whose action takes no value after the ones written");
                return None;
            }
            for param_index in self.m().each(0..payload_count) {
                let Some(ty) = takes.get(arguments.len().saturating_add(param_index)) else {
                    let _ = self.fault("an event handler whose action takes no value after the ones written");
                    return None;
                };
                let param_slot = u16::try_from(param_index).ok()?;
                let mut code = Code::new(self.program, self.meter);
                code.of(Instr::Param(param_slot), ty);
                dones.push(self.finished(code, Ok(()), Leaves::Value(ty)));
                let value = Self::value_name(param_index);
                values.push((value, self.ty(ty).ok()?));
            }
        }
        let mut names = vec![event];
        names.extend(self.m().each(&values).map(|(name, _)| name.as_str()));
        self.names(&names);
        self.shape_row_made();
        let values: Vec<(&str, primer_plan::TypeId)> = self.m().each(&values).map(|(name, ty)| (name.as_str(), *ty)).collect();
        let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
        let written: Vec<_> = meter.each(&dones).map(|done| move |e: &mut Emitter<'_>| done.replay(e, strings, meter)).collect();
        let refs: Vec<&dyn Fn(&mut Emitter<'_>)> = meter.each(&written).map(|write| write as &dyn Fn(&mut Emitter<'_>)).collect();
        Some(b.on(id, object, event, &values, does, &refs))
    }

    /// The plan's rows of `component`'s `animator`, on an object of its own
    /// that names nothing: an input for each move with `when=`, which the
    /// machine writes into the engine as the condition changes and the
    /// move's transition reads ([`super::scene::motion::move_input`]), and
    /// a row of `engine_events` for each state that runs an action as it
    /// starts, which the state fires ([`super::scene::motion::state_event`]).
    fn animator(&mut self, id: ComponentId, component: &'p ComponentDecl, animator: &'p AnimatorDecl, cx: &Cx<'p>) {
        self.meter.charge(1);
        let object = ObjectId(0);
        let Ok(bool_ty) = self.ty(&Ty::Boolean) else { return };
        let Ok(num_ty) = self.ty(&Ty::Number) else { return };
        for (place, (_, _, one)) in self.m().each(animator.moves().into_iter().enumerate()) {
            let Some(when) = one.when.as_ref() else { continue };
            let input = super::scene::motion::move_input(place);
            self.meter.charge(input.len());
            self.at = (cx.file, when.span);
            let mut code = Code::new(self.program, self.meter);
            let body = self.expr(&mut code, cx, when);
            let done = self.finished(code, body, Leaves::Value(&when.ty));
            self.names(&[&input]);
            let (strings, meter) = (&self.strings, self.meter);
            self.b.input(id, object, &input, bool_ty, |e| done.replay(e, strings, meter));
        }
        for (layer, one) in self.m().each(animator.layers.iter().enumerate()) {
            if let Some(crate::checked::LayerMix::Expr(expr)) = &one.mix {
                let input = super::scene::motion::layer_mix_input(layer);
                self.meter.charge(input.len());
                self.at = (cx.file, expr.span);
                let mut code = Code::new(self.program, self.meter);
                let body = self.expr(&mut code, cx, expr);
                let done = self.finished(code, body, Leaves::Value(&expr.ty));
                self.names(&[&input]);
                let (strings, meter) = (&self.strings, self.meter);
                self.b.input(id, object, &input, num_ty, |e| done.replay(e, strings, meter));
            }
            for (place, state) in self.m().each(one.states.iter().enumerate()) {
                match &state.kind {
                    crate::checked::AnimatorStateKind::Animation { .. } | crate::checked::AnimatorStateKind::Empty { .. } => {}
                    crate::checked::AnimatorStateKind::Blend1D { by, .. } => {
                        let input = super::scene::motion::blend_input(layer, place);
                        self.meter.charge(input.len());
                        self.at = (cx.file, by.span);
                        let mut code = Code::new(self.program, self.meter);
                        let body = self.expr(&mut code, cx, by);
                        let done = self.finished(code, body, Leaves::Value(&by.ty));
                        self.names(&[&input]);
                        let (strings, meter) = (&self.strings, self.meter);
                        self.b.input(id, object, &input, num_ty, |e| done.replay(e, strings, meter));
                    }
                    crate::checked::AnimatorStateKind::BlendDirect { entries } => {
                        for (entry_idx, entry) in self.m().each(entries.iter().enumerate()) {
                            if let crate::checked::MixWeight::Expr(expr) = &entry.weight {
                                let input = super::scene::motion::mix_input(layer, place, entry_idx);
                                self.meter.charge(input.len());
                                self.at = (cx.file, expr.span);
                                let mut code = Code::new(self.program, self.meter);
                                let body = (|| -> Gen {
                                    self.expr(&mut code, cx, expr)?;
                                    code.i(Instr::Number(100.0));
                                    code.i(Instr::Multiply);
                                    Ok(())
                                })();
                                let done = self.finished(code, body, Leaves::Value(&expr.ty));
                                self.names(&[&input]);
                                let (strings, meter) = (&self.strings, self.meter);
                                self.b.input(id, object, &input, num_ty, |e| done.replay(e, strings, meter));
                            }
                        }
                    }
                }
                let Some(entered) = state.entered.as_ref() else { continue };
                let event = super::scene::motion::state_event(layer, place);
                self.meter.charge(event.len());
                self.ended(id, object, component, entered, &event, cx);
            }
        }
    }

    /// `animationend=` and `animationcue=`: a row of `engine_events` for
    /// `event`, the event the layer of `object`'s animation fires when it
    /// ends, or its timeline at its block's cue, with one argument
    /// for each value what it runs takes. The end carries no value of its
    /// own, and `disabled=` holds back a press, never an end.
    fn ended(&mut self, id: ComponentId, object: ObjectId, component: &'p ComponentDecl, ends: &'p Press, event: &str, cx: &Cx<'p>) -> Option<EngineEventId> {
        let (span, does, arguments, takes) = self.runs(component, ends)?;
        self.at = (cx.file, span);
        let position = self.position(does.1)?;
        let does = if does.0 { Does::Action(position) } else { Does::Prop(position) };
        let dones = self.argued(arguments, &takes, cx);
        self.names(&[event]);
        self.shape_row_made();
        let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
        let written: Vec<_> = meter.each(&dones).map(|done| move |e: &mut Emitter<'_>| done.replay(e, strings, meter)).collect();
        let refs: Vec<&dyn Fn(&mut Emitter<'_>)> = meter.each(&written).map(|write| write as &dyn Fn(&mut Emitter<'_>)).collect();
        Some(b.engine_event(id, object, event, &[], does, &refs))
    }

    /// What `press` runs in `component`: where it is written, whether it is
    /// one of the component's own actions (else an action prop) and its
    /// position there, the values written for it, and the type of each
    /// value it takes. None for a prop that is no action, refused where
    /// the prop is declared.
    #[allow(clippy::type_complexity)]
    fn runs(&mut self, component: &'p ComponentDecl, press: &'p Press) -> Option<(Span, (bool, usize), &'p [Expr], Vec<&'p Ty>)> {
        Some(match press {
            Press::Action { span, action, arguments } => {
                let receives = component.actions.get(*action).map(|action| action.receives.as_slice()).unwrap_or(&[]);
                (*span, (true, *action), arguments.as_slice(), self.m().each(receives).map(|field| &field.ty).collect())
            }
            Press::Prop { span, prop, arguments } => {
                let takes = match component.props.get(*prop).map(|prop| &prop.ty) {
                    Some(Ty::Action(takes)) => takes.as_slice(),
                    // Refused where the prop is declared.
                    _ => return None,
                };
                (*span, (false, *prop), arguments.as_slice(), self.m().each(takes).collect())
            }
        })
    }

    /// The code of each value written for what an event runs, `arguments`,
    /// as the type it takes there, in order.
    fn argued(&mut self, arguments: &'p [Expr], takes: &[&'p Ty], cx: &Cx<'p>) -> Vec<Done<'p>> {
        let mut dones: Vec<Done<'p>> = Vec::new();
        for (argument, ty) in self.m().each(arguments.iter().zip(takes)) {
            let mut code = Code::new(self.program, self.meter);
            let body = self.expr_as(&mut code, cx, argument, ty);
            dones.push(self.finished(code, body, Leaves::Value(ty)));
        }
        dones
    }

    /// The action of `component` a press runs on the control `object`
    /// with `disabled=` `condition`: while `condition` is false it runs the
    /// press's own action's steps, or its action prop, with the values the
    /// handler hands it; while it is true it does nothing. Its position
    /// among the component's actions.
    #[allow(clippy::too_many_arguments)]
    fn guarded(
        &mut self,
        id: ComponentId,
        object: ObjectId,
        component: &'p ComponentDecl,
        press: &'p Press,
        condition: &'p Expr,
        takes: &[&'p Ty],
        event: &str,
        cx: &Cx<'p>,
    ) -> Option<u16> {
        let mut inner = cx.clone();
        inner.params = self.m().each(takes).copied().collect();
        let mut code = Code::new(self.program, self.meter);
        let body = self.guard(&mut code, &inner, component, press, condition, takes);
        let done = self.finished(code, body, Leaves::Nothing);
        let (name, params) = match press {
            Press::Action { action, .. } => {
                let action = component.actions.get(*action)?;
                // unmetered: `field_types` walks it through the meter
                let params = self.field_types(action.receives.iter().map(|field| (field.name.text.as_str(), &field.ty))).ok()?;
                (action.name.text.as_str(), params.into_iter().map(|(name, ty)| (name.to_owned(), ty)).collect::<Vec<_>>()) // unmetered: as above
            }
            Press::Prop { prop, .. } => {
                let prop = component.props.get(*prop)?;
                let (names, types) = self.positional(takes).ok()?;
                (prop.name.text.as_str(), self.m().each(names.into_iter().zip(types)).collect())
            }
        };
        // A name no author writes: it holds spaces. A press's names no
        // event; an `input`'s edit and Return each run their own.
        let name = if event == words::TAP_EVENT {
            format!("{name} unless object {} is disabled", object.0)
        } else {
            format!("{name} on {event} unless object {} is disabled", object.0)
        };
        self.meter.charge(name.len());
        let params: Vec<(&str, primer_plan::TypeId)> = self.m().each(&params).map(|(name, ty)| (name.as_str(), *ty)).collect();
        let mut names: Vec<&str> = vec![name.as_str()];
        names.extend(self.m().each(&params).map(|(name, _)| *name));
        self.names(&names);
        self.shape_row_made();
        let (strings, meter) = (&self.strings, self.meter);
        Some(self.b.component_action(id, &name, &params, |e| done.replay(e, strings, meter)))
    }

    /// The body of [`Self::guarded`].
    fn guard(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, component: &'p ComponentDecl, press: &'p Press, condition: &'p Expr, takes: &[&'p Ty]) -> Gen {
        let end = code.label();
        self.expr(code, cx, condition)?;
        code.i(Instr::Not);
        code.jump_if_false(end);
        match press {
            Press::Action { action, .. } => {
                let Some(action) = component.actions.get(*action) else {
                    return Err(self.fault("a press of an action the component does not declare"));
                };
                self.steps(code, cx, &action.steps)?;
            }
            Press::Prop { prop, .. } => {
                for (index, ty) in self.m().each(takes.iter().enumerate()) {
                    let index = u16::try_from(index).map_err(|_| self.fault("a value received past the plan's count"))?;
                    code.of(Instr::Param(index), ty);
                }
                let position = u16::try_from(*prop).map_err(|_| self.fault("a prop past the plan's count"))?;
                let to = component.props.get(*prop).map_or(crate::words::REST, |field| field.name.text.as_str());
                code.call_prop(position, to, takes);
            }
        }
        code.place(end);
        Ok(())
    }

    /// An `if` or a `match`: a resetting region of its holder, each side
    /// or case an arm shown as one object or one instance of a component.
    /// An `if`'s subject is its condition; a `match`'s, its arm position,
    /// and the region a `match` region, which shows no arm for a position
    /// past its last. The region, and each arm.
    fn choice(&mut self, id: ComponentId, choice: &Choice<'p>, uses: &[Used<'p>], inks: &Inks<'p>, heard: &Heard<'p>, cx: &Cx<'p>) -> Option<(RegionId, Vec<Side>)> {
        let subject = choice.chooser.subject();
        self.at = (cx.file, subject.span);
        let Some(sides) = choice.arms.iter().copied().collect::<Option<Vec<Side>>>().filter(|sides| !sides.is_empty()) else { // unmetered: one for each arm, each placed already
            let _ = self.fault("an arm of a view's `if` or `match` that is not an object or a use");
            return None;
        };
        let mut shows = Vec::new();
        for side in self.m().each(&sides) {
            shows.push(match side {
                Side::Object(object) => Showing::Object(*object),
                Side::Created(object, _) => Showing::Created(*object),
                Side::Use(at) => {
                    let one = uses.get(*at)?;
                    self.filled(one, inks, heard, cx)?
                }
            });
        }
        self.at = (cx.file, subject.span);
        let mut code = Code::new(self.program, self.meter);
        let (kind, ty, body) = match choice.chooser {
            Chooser::If(expr) => {
                let body = self.expr(&mut code, cx, expr);
                let kind = if choice.keep { RegionKind::Hidden } else { RegionKind::If };
                (kind, Ty::Boolean, body)
            }
            Chooser::IfNot(expr) => {
                let body = self.expr(&mut code, cx, expr).map(|()| {
                    code.i(Instr::Not);
                });
                let kind = if choice.keep { RegionKind::Hidden } else { RegionKind::If };
                (kind, Ty::Boolean, body)
            }
            Chooser::Match(expr) => {
                let body = self.expr(&mut code, cx, expr);
                (RegionKind::Match, Ty::Number, body)
            }
            Chooser::MatchCase(expr, idx, _) => {
                let body = self.expr(&mut code, cx, expr).map(|()| {
                    code.i(Instr::Number(f64::from(idx)));
                    code.i(Instr::Equal);
                });
                (RegionKind::If, Ty::Boolean, body)
            }
        };
        let done = self.finished(code, body, Leaves::Value(&ty));
        let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
        let region = armed(strings, meter, &shows, |arms| b.region(id, kind, choice.holder, |e| done.replay(e, strings, meter), arms));
        if let Some(seat) = choice.seat {
            self.b.seat(region, seat);
        }
        for (arm, side) in self.m().each(sides.iter().enumerate()) {
            match side {
                Side::Created(_, root_span) => {
                    let Some(arm_id) = u32::try_from(arm).ok().and_then(|arm| self.b.arm_of(region, arm)) else {
                        let _ = self.fault("a created arm of a region with no row");
                        return None;
                    };
                    self.view_made.insert((id, *root_span), super::scene::ViewMade::Arm(arm_id));
                }
                Side::Use(at) => {
                    if let (Some(one), Some(arm_id)) = (uses.get(*at), u32::try_from(arm).ok().and_then(|arm| self.b.arm_of(region, arm))) {
                        self.emit_slot_fill(arm_id, one, inks, cx)?;
                    }
                }
                Side::Object(_) => {}
            }
        }
        self.view_regions.insert((id, choice.span), region);
        Some((region, sides))
    }

    /// A `children` region: unconditionally or conditionally seated inside its
    /// holder to render the slot fill passed by the use site.
    fn children_region(&mut self, id: ComponentId, children: &ChildrenRegion<'p>, cx: &Cx<'p>) -> Option<RegionId> {
        match children.cond {
            ChildrenCond::Always => Some(self.b.children(id, children.holder, children.seat)),
            ChildrenCond::If(expr) => {
                self.at = (cx.file, expr.span);
                let mut code = Code::new(self.program, self.meter);
                let body = self.expr(&mut code, cx, expr);
                let done = self.finished(code, body, Leaves::Value(&Ty::Boolean));
                let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
                Some(b.children_when(id, children.holder, children.seat, |e| done.replay(e, strings, meter)))
            }
            ChildrenCond::IfNot(expr) => {
                self.at = (cx.file, expr.span);
                let mut code = Code::new(self.program, self.meter);
                let body = self.expr(&mut code, cx, expr).map(|()| {
                    code.i(Instr::Not);
                });
                let done = self.finished(code, body, Leaves::Value(&Ty::Boolean));
                let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
                Some(b.children_when(id, children.holder, children.seat, |e| done.replay(e, strings, meter)))
            }
            ChildrenCond::MatchCase(expr, idx) => {
                self.at = (cx.file, expr.span);
                let mut code = Code::new(self.program, self.meter);
                let body = self.expr(&mut code, cx, expr).map(|()| {
                    code.i(Instr::Number(f64::from(idx)));
                    code.i(Instr::Equal);
                });
                let done = self.finished(code, body, Leaves::Value(&Ty::Boolean));
                let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
                Some(b.children_when(id, children.holder, children.seat, |e| done.replay(e, strings, meter)))
            }
        }
    }

    /// A use inside an element on a side of an `if` or a case of a
    /// `match`: an `if` of its own, held by its holder, whose one arm is its
    /// instance and whose subject is `true`. Its holder sits beneath the
    /// side, so the machine shows no arm while the side does not show, and
    /// drops the instance, as it drops an `if`'s side.
    fn guarded_use(&mut self, id: ComponentId, used: &Used<'p>, inks: &Inks<'p>, heard: &Heard<'p>, cx: &Cx<'p>) -> Option<RegionId> {
        let shows = [self.filled(used, inks, heard, cx)?];
        self.at = (cx.file, used.decl.span);
        let mut code = Code::new(self.program, self.meter);
        code.i(Instr::Bool(true));
        let body = Ok(());
        let done = self.finished(code, body, Leaves::Value(&Ty::Boolean));
        let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
        let kind = if used.keep { RegionKind::Hidden } else { RegionKind::If };
        let region = armed(strings, meter, &shows, |arms| Some(b.region(id, kind, used.holder, |e| done.replay(e, strings, meter), arms)))?;
        if let Some(arm_id) = self.b.arm_of(region, 0) {
            self.emit_slot_fill(arm_id, used, inks, cx)?;
        }
        Some(region)
    }

    /// A use outside any `if`: a use region of its holder, its one arm an
    /// instance of the component, which lives as long as the instance
    /// whose view holds it.
    fn use_region(&mut self, id: ComponentId, used: &Used<'p>, inks: &Inks<'p>, heard: &Heard<'p>, cx: &Cx<'p>) -> Option<RegionId> {
        let shows = [self.filled(used, inks, heard, cx)?];
        let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
        let region = armed(strings, meter, &shows, |arms| arms.first().map(|arm| b.use_of(id, used.holder, *arm)))?;
        if let Some(arm_id) = self.b.arm_of(region, 0) {
            self.emit_slot_fill(arm_id, used, inks, cx)?;
        }
        Some(region)
    }

    /// A `for`: a region of its own, held by the list its rows are mounted
    /// in (or the parent holder when placed), whose subject is the list, whose
    /// key reads the item as parameter 0, and whose one arm is the row's
    /// component, its values and handed values reading the item and the index
    /// as parameters 0 and 1. A list fixed when the plan is made that holds
    /// more than [`MAX_ROWS`] items is refused (`limit.rows`).
    fn for_region(&mut self, id: ComponentId, rows: &Rows<'p>, inks: &Inks<'p>, heard: &Heard<'p>, cx: &Cx<'p>) -> Option<RegionId> {
        let decl = rows.decl;
        let max_rows = primer_plan::PlanLimits::for_budget(self.program.budget).max_rows as usize;
        if let Some(count) = self.fixed_rows(cx, &decl.list)
            && count > max_rows
        {
            self.at = (cx.file, decl.list.span);
            let message = format!("a `{}` shows at most {max_rows} rows, and this list holds {count} items", words::FOR);
            let _ = self.refuse_here(ids::LIMIT_ROWS, message, ids::LIMIT_ROWS.remedy());
            return None;
        }
        // Each row's values read the item and the index.
        let mut row_cx = cx.clone();
        row_cx.frame = None;
        row_cx.params = vec![&decl.item, &INDEX];
        let row = Used { decl: &decl.row, holder: rows.list, object: rows.object, under: None, parent: rows.parent, placed: rows.placed, seat: rows.seat, stack_mode: 0, flow_top: false, keep: false };
        let shows = [self.filled(&row, inks, heard, &row_cx)?];
        self.at = (cx.file, decl.span);
        let item = self.ty(&decl.item).ok()?;
        // The key reads the item alone.
        let mut key_cx = row_cx.clone();
        key_cx.params = vec![&decl.item];
        self.at = (cx.file, decl.key.span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.expr(&mut code, &key_cx, &decl.key);
        let key = self.finished(code, body, Leaves::Value(&decl.key.ty));
        self.at = (cx.file, decl.list.span);
        let mut code = Code::new(self.program, self.meter);
        let body = self.expr(&mut code, cx, &decl.list);
        let list = self.finished(code, body, Leaves::Value(&decl.list.ty));
        let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
        let region = armed(strings, meter, &shows, |arms| {
            arms.first().map(|arm| b.for_each(id, rows.list, item, |e| list.replay(e, strings, meter), |e| key.replay(e, strings, meter), *arm))
        })?;
        if let Some(arm_id) = self.b.arm_of(region, 0) {
            self.emit_slot_fill(arm_id, &row, inks, &row_cx)?;
        }
        Some(region)
    }

    /// Attaches `used.decl.slot_fill` (if any) to `arm_id` via [`Builder::arm_slot`].
    fn emit_slot_fill(&mut self, arm_id: primer_plan::ArmId, used: &Used<'p>, inks: &Inks<'p>, cx: &Cx<'p>) -> Option<()> {
        let Some((slot_comp_checked, slot_fills)) = &used.decl.slot_fill else {
            return Some(());
        };
        let slot_made = self
            .program
            .components
            .get(slot_comp_checked.0)
            .is_some_and(|comp| self.component_made(*slot_comp_checked, comp));
        if !slot_made {
            self.at = (cx.file, used.decl.name.span);
            let message = format!(
                "content passed to `{}` uses a feature that cannot yet be built by command inside `{}`",
                used.decl.name.text,
                words::CHILDREN,
            );
            let _ = self.refuse_here(ids::VIEW_USE_CONTENT, message, ids::VIEW_USE_CONTENT.remedy());
            return Some(());
        }
        let (slot_comp, mut fills) = self.filled_props(used.decl.name.span, *slot_comp_checked, slot_fills, cx)?;
        let slot_inherited = self.inherited_props.get(slot_comp_checked.0).copied().unwrap_or_default();
        // When the receiver wraps its `children` placements in per-placement
        // carriers (`slot_uses` non-empty, e.g. a `transferable` receiver),
        // each carrier passes its own live receiver-evaluated color/scheme at
        // run time; the caller supplies only its own inherited fallback.
        let uses_carriers = self
            .program
            .components
            .get(used.decl.component.0)
            .is_some_and(|c| !c.slot_uses.is_empty());
        let recv = if uses_carriers {
            super::SlotReceiverContext::default()
        } else {
            super::receiver_slot_context(self.program, self.meter, used.decl.component.0)
        };
        if slot_inherited.color.is_some() {
            fills.push(Filled::Value(self.slot_inherited_color_fill(used, recv, inks, cx, false)));
        }
        if slot_inherited.color_dark.is_some() {
            fills.push(Filled::Value(self.slot_inherited_color_fill(used, recv, inks, cx, true)));
        }
        if slot_inherited.dark.is_some() {
            fills.push(Filled::Value(self.slot_inherited_dark_fill(used, recv, inks, cx)));
        }
        let shows = [Showing::Component(slot_comp, fills)];
        let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
        armed(strings, meter, &shows, |arms| {
            if let Some(Arm::Component(comp, arm_fills)) = arms.first() {
                b.arm_slot(arm_id, *comp, arm_fills);
            }
        });
        Some(())
    }

    /// Inherited `color` handed to a synthetic slot-fill component: prefers
    /// the receiver's `color=` around its `children` placement (resolving
    /// literals, theme tokens under receiver/caller scheme, or a receiver prop
    /// forwarded at `used`), falling back to the caller's inherited color when
    /// the receiver sets no `color=` around `children`.
    fn slot_inherited_color_fill(
        &mut self,
        used: &Used<'p>,
        recv: super::SlotReceiverContext<'p>,
        inks: &Inks<'p>,
        cx: &Cx<'p>,
        env_dark: bool,
    ) -> Done<'p> {
        let Some(attr) = recv.color else {
            return self.inherited_color_fill(used, inks, cx, env_dark);
        };
        self.at = (cx.file, used.decl.span);
        let opt_text = Ty::Optional(Box::new(Ty::Text));
        let mut code = Code::new(self.program, self.meter);
        let caller_scheme = used
            .decl
            .scheme
            .or_else(|| used.parent.and_then(|parent| inks.of(parent)).and_then(|inherits| inherits.scheme));
        let fixed_scheme = recv.scheme.or(caller_scheme);
        let parent_dark_prop = if fixed_scheme.is_some() {
            None
        } else {
            cx.component.and_then(|c| self.inherited_props.get(c)).and_then(|p| p.dark)
        };
        let body = if let Some(Environed::Color(colors)) = attr.value.environed(&self.program.tokens) {
            if let Some(scheme) = fixed_scheme {
                let text = colors.of(scheme).to_string();
                self.meter.charge(text.len());
                code.constant(Value::text(text), &Ty::Text);
            } else {
                schemed(&mut code, colors, parent_dark_prop, SchemeSource::FixedEnv(env_dark), &Ty::Text);
            }
            code.i(Instr::Some);
            Ok(())
        } else if let Shown::Fixed(expr) = &attr.value
            && let Some(value) = semantics::written(self.meter, expr)
        {
            if let Value::Text(text) = &value {
                self.meter.charge(text.len());
            }
            code.constant(value, &Ty::Text);
            code.i(Instr::Some);
            Ok(())
        } else if recv.color_owner == Some(used.decl.component.0)
            && let Shown::Bound(expr) = &attr.value
            && let ExprKind::Read(Read::Prop(prop_idx)) = &expr.kind
            && let Some(Fill::Value(caller_expr)) = used.decl.fills.get(*prop_idx)
        {
            // Direct receiver prop on a non-specialized receiver (e.g. a
            // `transferable` slotted component): `color_owner` guarantees
            // `prop_idx` indexes `used.decl.fills` in the right component.
            self.expr_as(&mut code, cx, caller_expr, &Ty::Text).map(|()| {
                code.i(Instr::Some);
            })
        } else {
            code.of(Instr::None, &opt_text);
            Ok(())
        };
        self.finished(code, body, Leaves::Value(&opt_text))
    }

    /// Inherited `color-scheme` dark flag handed to a synthetic slot-fill
    /// component: prefers the receiver's `color-scheme=` around `children`,
    /// falling back to the caller's inherited scheme when unset.
    fn slot_inherited_dark_fill(
        &mut self,
        used: &Used<'p>,
        recv: super::SlotReceiverContext<'p>,
        inks: &Inks<'p>,
        cx: &Cx<'p>,
    ) -> Done<'p> {
        let Some(scheme) = recv.scheme else {
            return self.inherited_dark_fill(used, inks, cx);
        };
        self.at = (cx.file, used.decl.span);
        let opt_bool = Ty::Optional(Box::new(Ty::Boolean));
        let mut code = Code::new(self.program, self.meter);
        code.i(Instr::Bool(scheme == Scheme::Dark));
        code.i(Instr::Some);
        self.finished(code, Ok(()), Leaves::Value(&opt_bool))
    }

    /// How many items the list `list` of a `for` holds when that is fixed
    /// when the plan is made: a list written out, or a derive that is one,
    /// followed through the derives it reads. `None` when it is not fixed.
    fn fixed_rows(&self, cx: &Cx<'p>, list: &'p Expr) -> Option<usize> {
        let program = self.program;
        let derives = cx.component.and_then(|component| program.components.get(component)).map_or(&[][..], |component| component.derives.as_slice());
        let mut list = list;
        // A derive reads only those before it, so each is followed once.
        for _ in self.m().each(0..=derives.len()) {
            match &list.kind {
                ExprKind::List(items) => return Some(items.len()),
                ExprKind::Read(read) => match read {
                    Read::Derive(at) => list = &derives.get(*at)?.value,
                    // What was matched holds an option of the list: its
                    // rows are known only as the view runs.
                    Read::Matched(_)
                    | Read::Prop(_)
                    | Read::State(_)
                    | Read::Parameter(_)
                    | Read::Fact(_)
                    | Read::Resource(_)
                    | Read::Value { .. }
                    | Read::AppOpen
                    | Read::Mutation(_)
                    | Read::Asked(_)
                    | Read::Let(_) => return None,
                },
                _ => return None,
            }
        }
        None
    }

    /// An instance of the component `used` shows, and what it gives each
    /// of the component's props, in their order, as a route's row gives
    /// them ([`super::Emit::fills`]): a value written in the view's
    /// component ([`super::Emit::prop_value`]), or what that component does, its
    /// own action or one of its action props, with the values handed ahead
    /// of the prop's own, each worked out in that component when the
    /// instance calls the prop, as a `press=`'s values are when it is
    /// pressed ([`Self::handler`]).
    fn filled(&mut self, used: &Used<'p>, inks: &Inks<'p>, heard: &Heard<'p>, cx: &Cx<'p>) -> Option<Showing<'p>> {
        let decl = used.decl;
        let (child, mut fills) = self.filled_props(decl.name.span, decl.component, &decl.fills, cx)?;
        let child_inherited = self.inherited_props.get(decl.component.0).copied().unwrap_or_default();
        if child_inherited.color.is_some() {
            fills.push(Filled::Value(self.inherited_color_fill(used, inks, cx, false)));
        }
        if child_inherited.color_dark.is_some() {
            fills.push(Filled::Value(self.inherited_color_fill(used, inks, cx, true)));
        }
        if child_inherited.dark.is_some() {
            fills.push(Filled::Value(self.inherited_dark_fill(used, inks, cx)));
        }
        if child_inherited.hidden.is_some() {
            fills.push(Filled::Value(self.inherited_hidden_fill(used, heard, cx)));
        }
        if child_inherited.stack.is_some() {
            fills.push(Filled::Value(self.inherited_stack_fill(used, cx)));
        }
        if child_inherited.suppress_flight.is_some() {
            fills.push(Filled::Value(self.inherited_suppress_flight_fill(used, cx)));
        }
        if used.placed {
            Some(Showing::PlacedComponent(child, fills))
        } else {
            Some(Showing::Component(child, fills))
        }
    }

    fn filled_props(
        &mut self,
        name_span: Span,
        target: crate::checked::ComponentId,
        raw_fills: &'p [Fill],
        cx: &Cx<'p>,
    ) -> Option<(ComponentId, Vec<Filled<'p>>)> {
        let program = self.program;
        self.at = (cx.file, name_span);
        let Some(Some(child)) = self.components.get(target.0).copied() else {
            let _ = self.fault("a component used in a view before its row is written");
            return None;
        };
        let props = program.components.get(target.0).map_or(&[][..], |component| component.props.as_slice());
        let holder = cx.component.and_then(|component| program.components.get(component));
        let mut fills = Vec::new();
        for (fill, prop) in self.m().each(raw_fills.iter().zip(props)) {
            match fill {
                Fill::Value(value) => {
                    self.at = (cx.file, value.span);
                    if matches!(&prop.ty, Ty::Optional(inner) if matches!(**inner, Ty::Action(_))) {
                        // Refused where the prop is declared.
                        return None;
                    }
                    fills.push(Filled::Value(self.prop_value(cx, value, &prop.ty, "its use")));
                }
                Fill::Action { span, action, leading } => {
                    self.at = (cx.file, *span);
                    let receives = holder.and_then(|holder| holder.actions.get(*action)).map_or(&[][..], |action| action.receives.as_slice());
                    let takes: Vec<&'p Ty> = self.m().each(receives).map(|field| &field.ty).collect();
                    let does = Does::Action(self.position(*action)?);
                    fills.push(Filled::Action(does, self.handed(cx, leading, &takes)));
                }
                Fill::Prop { span, prop, leading } => {
                    self.at = (cx.file, *span);
                    let takes: Vec<&'p Ty> = match holder.and_then(|holder| holder.props.get(*prop)).map(|prop| &prop.ty) {
                        Some(Ty::Action(takes)) => self.m().each(takes).collect(),
                        // Refused where the prop is declared.
                        _ => return None,
                    };
                    let does = Does::Prop(self.position(*prop)?);
                    fills.push(Filled::Action(does, self.handed(cx, leading, &takes)));
                }
                Fill::Request { span, .. } => {
                    // Refused by the checker: a request is the root's to make.
                    self.at = (cx.file, *span);
                    let _ = self.fault("a request given to a use's action prop");
                    return None;
                }
            }
        }
        Some((child, fills))
    }

    /// Value handed to a used component's synthetic inherited `color` prop
    /// (`Option<Text>`) for either the light-env (`env_dark == false`) or
    /// dark-env (`env_dark == true`) channel, keeping `ArmProp` bodies free of
    /// `EnvField::Dark` reads.
    fn inherited_color_fill(&mut self, used: &Used<'p>, inks: &Inks<'p>, cx: &Cx<'p>, env_dark: bool) -> Done<'p> {
        self.at = (cx.file, used.decl.span);
        let opt_text = Ty::Optional(Box::new(Ty::Text));
        let mut code = Code::new(self.program, self.meter);
        let parent_inherited = cx.component.and_then(|c| self.inherited_props.get(c)).copied().unwrap_or_default();
        let parent_color_prop = if env_dark {
            parent_inherited.color_dark.or(parent_inherited.color)
        } else {
            parent_inherited.color
        };
        let ink = match used.parent {
            Some(parent) => inks.of(parent).map_or(look::Ink::Initial, |inherits| inherits.own),
            None => match parent_color_prop {
                Some(_) => look::Ink::Worked(look::ColorSource::Inherited),
                None => look::Ink::Initial,
            },
        };
        let body = match ink {
            look::Ink::Initial => {
                code.of(Instr::None, &opt_text);
                Ok(())
            }
            look::Ink::Written(value) => {
                self.meter.charge(match value {
                    Value::Text(text) => text.len(),
                    _ => 1,
                });
                code.constant(value.clone(), &Ty::Text);
                code.i(Instr::Some);
                Ok(())
            }
            look::Ink::Worked(look::ColorSource::Inherited) => match parent_color_prop {
                Some(prop) => {
                    code.of(Instr::Prop(prop), &opt_text);
                    Ok(())
                }
                None => {
                    code.of(Instr::None, &opt_text);
                    Ok(())
                }
            },
            look::Ink::Worked(source @ look::ColorSource::Element(_)) => {
                self.inked(&mut code, cx, inks, source, SchemeSource::FixedEnv(env_dark), &Ty::Text).and_then(|()| {
                    if code.reads_clock() {
                        Err(self.refuse_here(
                            ids::SINCE_SHOWN,
                            "a `color` passed to a component use cannot read how long a fact has held".to_string(),
                            ids::SINCE_SHOWN.remedy(),
                        ))
                    } else {
                        code.i(Instr::Some);
                        Ok(())
                    }
                })
            }
        };
        self.finished(code, body, Leaves::Value(&opt_text))
    }

    /// Value handed to a used component's synthetic inherited `color-scheme`
    /// dark flag prop (`Option<Bool>`): the scheme fixed on the use or an
    /// ancestor element, forwarded from this component's own inherited scheme
    /// prop when none is fixed locally, or `none` to follow the environment.
    fn inherited_dark_fill(&mut self, used: &Used<'p>, inks: &Inks<'p>, cx: &Cx<'p>) -> Done<'p> {
        self.at = (cx.file, used.decl.span);
        let opt_bool = Ty::Optional(Box::new(Ty::Boolean));
        let mut code = Code::new(self.program, self.meter);
        let scheme = used.decl.scheme.or_else(|| used.parent.and_then(|parent| inks.of(parent)).and_then(|inherits| inherits.scheme));
        match scheme {
            Some(Scheme::Dark) => {
                code.i(Instr::Bool(true));
                code.i(Instr::Some);
            }
            Some(Scheme::Light) => {
                code.i(Instr::Bool(false));
                code.i(Instr::Some);
            }
            None => {
                if let Some(prop) = cx.component.and_then(|c| self.inherited_props.get(c)).and_then(|p| p.dark) {
                    code.of(Instr::Prop(prop), &opt_bool);
                } else {
                    code.of(Instr::None, &opt_bool);
                }
            }
        }
        self.finished(code, Ok(()), Leaves::Value(&opt_bool))
    }

    /// Value handed to a placed component's synthetic `inherited.hidden` prop
    /// (`Bool`): the caller's own hiding of `used`, OR'd with the caller's own
    /// `inherited.hidden` prop when `used` sits at the top level of the caller.
    fn inherited_hidden_fill(&mut self, used: &Used<'p>, heard: &Heard<'p>, cx: &Cx<'p>) -> Done<'p> {
        self.at = (cx.file, used.decl.span);
        let mut code = Code::new(self.program, self.meter);
        if !used.placed {
            code.i(Instr::Bool(false));
            return self.finished(code, Ok(()), Leaves::Value(&Ty::Boolean));
        }
        let parent_prop = used
            .parent
            .is_none()
            .then(|| cx.component.and_then(|c| self.inherited_props.get(c)).and_then(|p| p.hidden))
            .flatten();
        let local = heard.hiding_of(self.m(), used.decl);
        let body = match (local.and_then(semantics::Hidden::fixed), parent_prop) {
            (Some(true), _) => {
                code.i(Instr::Bool(true));
                Ok(())
            }
            (Some(false) | None, None) => match local {
                Some(hidden) if hidden.fixed().is_none() => self.hidden_read(&mut code, cx, heard, hidden),
                _ => {
                    code.i(Instr::Bool(false));
                    Ok(())
                }
            },
            (Some(false), Some(prop)) => {
                code.of(Instr::Prop(prop), &Ty::Boolean);
                Ok(())
            }
            (None, Some(prop)) => match local {
                Some(hidden) => {
                    let end = code.label();
                    let check_local = code.label();
                    code.of(Instr::Prop(prop), &Ty::Boolean);
                    code.jump_if_false(check_local);
                    code.i(Instr::Bool(true));
                    code.jump(end);
                    code.place(check_local);
                    let res = self.hidden_read(&mut code, cx, heard, hidden);
                    code.place(end);
                    res
                }
                None => {
                    code.of(Instr::Prop(prop), &Ty::Boolean);
                    Ok(())
                }
            },
        };
        let body = body.and_then(|()| {
            if code.reads_clock() {
                Err(self.refuse_here(
                    ids::SINCE_SHOWN,
                    "screen-reader hiding passed to a component use cannot read how long a fact has held".to_string(),
                    ids::SINCE_SHOWN.remedy(),
                ))
            } else {
                Ok(())
            }
        });
        self.finished(code, body, Leaves::Value(&Ty::Boolean))
    }

    /// Value handed to a placed component's synthetic `inherited.stack` prop
    /// (`Number`: `0` normal, `1` stack flow, `2` stack float).
    fn inherited_stack_fill(&mut self, used: &Used<'p>, cx: &Cx<'p>) -> Done<'p> {
        self.at = (cx.file, used.decl.span);
        let mut code = Code::new(self.program, self.meter);
        if !used.placed {
            code.i(Instr::Number(0.0));
        } else if used.stack_mode != 0 {
            code.i(Instr::Number(f64::from(used.stack_mode)));
        } else if used.parent.is_none()
            && let Some(parent_prop) = cx.component.and_then(|c| self.inherited_props.get(c)).and_then(|p| p.stack)
        {
            if used.flow_top {
                code.of(Instr::Prop(parent_prop), &Ty::Number);
            } else {
                let no = code.label();
                let end = code.label();
                code.of(Instr::Prop(parent_prop), &Ty::Number);
                code.i(Instr::Number(0.0));
                code.i(Instr::NotEqual);
                code.jump_if_false(no);
                code.i(Instr::Number(2.0));
                code.jump(end);
                code.place(no);
                code.i(Instr::Number(0.0));
                code.place(end);
            }
        } else {
            code.i(Instr::Number(0.0));
        }
        self.finished(code, Ok(()), Leaves::Value(&Ty::Number))
    }

    /// Value handed to a placed component's synthetic `inherited.suppress_flight`
    /// prop: always `true` at any placed `use` / `for` site so its own
    /// screen-level `move` flight keys stay isolated from the caller's artboard.
    fn inherited_suppress_flight_fill(&mut self, used: &Used<'p>, cx: &Cx<'p>) -> Done<'p> {
        self.at = (cx.file, used.decl.span);
        let mut code = Code::new(self.program, self.meter);
        code.i(Instr::Bool(true));
        self.finished(code, Ok(()), Leaves::Value(&Ty::Boolean))
    }

    /// The values handed ahead of an action prop's own, each a value of
    /// the component whose view holds the use, as the action it runs
    /// `takes` them.
    fn handed(&mut self, cx: &Cx<'p>, leading: &'p [Expr], takes: &[&'p Ty]) -> Vec<Done<'p>> {
        let mut dones = Vec::new();
        for (value, ty) in self.m().each(leading.iter().zip(takes)) {
            self.at = (cx.file, value.span);
            let mut code = Code::new(self.program, self.meter);
            let body = self.expr_as(&mut code, cx, value, ty);
            dones.push(self.finished(code, body, Leaves::Value(ty)));
        }
        dones
    }

    /// An action's or a prop's position among its component's, as the plan
    /// names it; refused past what the plan holds.
    pub(super) fn position(&mut self, at: usize) -> Option<u16> {
        let Ok(position) = u16::try_from(at) else {
            let message = format!("a component declares at most {} actions and {0} props, and this one declares more", u32::from(u16::MAX) + 1);
            let _ = self.too_large(crate::refusals::LIMIT_PLAN, &message);
            return None;
        };
        Some(position)
    }

    /// Where a use is placed, `attribute`, worked out as the view runs:
    /// `key` of the use's `object`, `value` as a number while it is one,
    /// else as text in the form the look is written in, so one conversion
    /// reads both ([`primer_plan::property::ValueKind::written`]).
    fn placement_binding(&mut self, id: ComponentId, object: ObjectId, attribute: &'p AttributeDecl, value: &'p Shown, cx: &Cx<'p>) {
        let key = attribute.name.text.as_str();
        let Some(property) = look::property(key) else { return };
        self.at = (cx.file, attribute.span);
        let ty = if look::numeric(self.m(), property, value) { Ty::Number } else { Ty::Text };
        let mut code = Code::new(self.program, self.meter);
        let body = self.placed(&mut code, cx, property, value, &ty);
        let done = self.finished(code, body, Leaves::Value(&ty));
        self.names(&[key]);
        let (strings, meter) = (&self.strings, self.meter);
        self.b.bind(id, object, key, |e| done.replay(e, strings, meter));
    }

    /// `shown`, where a use is placed, as `ty`: what is read or built as
    /// the view runs as the machine works it out, what is written out as
    /// the language's own value ([`look::written_out`]), a length that
    /// reads the insets as an element's look has it, and a choice between
    /// values written out as a choice between its two.
    fn placed(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, property: &'static Property, shown: &'p Shown, ty: &Ty) -> Gen {
        self.deeper()?;
        let result = self.placed_at(code, cx, property, shown, ty);
        self.shallower();
        result
    }

    fn placed_at(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, property: &'static Property, shown: &'p Shown, ty: &Ty) -> Gen {
        let program = self.program;
        match shown {
            Shown::Chosen { condition, then, otherwise } => {
                let other = code.label();
                let end = code.label();
                self.expr(code, cx, condition)?;
                code.jump_if_false(other);
                self.placed(code, cx, property, then, ty)?;
                code.jump(end);
                code.place(other);
                self.placed(code, cx, property, otherwise, ty)?;
                code.place(end);
            }
            Shown::Bound(expr) | Shown::Fixed(expr) => self.worked_look(code, cx, expr, ty)?,
            shown => match look::written_out(self.m(), &program.tokens, property, "", shown, look::PLACED) {
                Some(Value::Number(number)) if *ty == Ty::Text => code.constant(Value::text(number.text()), ty),
                Some(value) => code.constant(value, ty),
                // A length that reads the insets: the one body an
                // element's look has for it.
                None => match shown.environed(&program.tokens) {
                    Some(environed) => self.environed(code, environed, None, SchemeSource::Live, ty)?,
                    None => return Err(self.fault("a placement worked out with no value")),
                },
            },
        }
        Ok(())
    }
}
