//! View trees, elements, inputs, pictures and element content in a checked program.

#[allow(unused_imports)]
use primer_plan::{RouterOp, TextStyle};
#[allow(unused_imports)]
use std::sync::Arc;

#[allow(unused_imports)]
use crate::syntax::{Duration, Mode, Name, Operator, Side, Span, Text, TimeOfDay};
#[allow(unused_imports)]
use crate::words;
#[allow(unused_imports)]
use super::*;

/// A line of a view: an element, a component used there, an `if` or a
/// `for`.
#[derive(Debug, Clone, PartialEq)]
pub enum ViewNode {
    Element(ElementDecl),
    /// A component used in the view: one instance of it, made with the
    /// instance of the component whose view holds it.
    Use(UseDecl),
    /// `if` in a view: `then` shows while `condition` holds, and
    /// `otherwise`, when there is one, while it does not. Each side is one
    /// element or one use, never an `if`. The condition narrows nothing
    /// inside it: what an element under it shows is worked out whether or
    /// not it is shown. `written` is the condition as the author wrote it.
    If { span: Span, keep: bool, condition: Expr, written: String, then: Box<ViewNode>, otherwise: Option<Box<ViewNode>> },
    /// `for plan in plans key=plan.id`: one row for each item of a list,
    /// each row one instance of a component.
    For(ForDecl),
    /// `match` in a view: the first case whose pattern holds of the value
    /// matched shows its element or use. `arm` is a value `match` of the
    /// same value whose every case gives its own position among `cases`,
    /// so the one region the `match` is shows the arm at that position.
    /// Like a view `if`, a case narrows nothing inside it. An `if` with
    /// `else if` lines is one too: each of its sides is a case, its `else`
    /// last, and `arm` gives the position of the first side whose
    /// condition holds, or the count of conditions when none does
    /// (`chosen`).
    Match { span: Span, chosen: Chosen, arm: Expr, cases: Vec<ShownCase> },
    /// `children` or `children <name>` with optional indented fallback nodes:
    /// places the elements passed for that slot beneath a use of this component
    /// (or renders `fallback` when the caller omits the slot).
    Children {
        span: Span,
        slot: Option<Name>,
        fallback: Vec<ViewNode>,
    },
}

impl ViewNode {
    /// The source span of this view node in its component's file.
    pub fn span(&self) -> Span {
        match self {
            ViewNode::Element(element) => element.span,
            ViewNode::Use(used) => used.span,
            ViewNode::If { span, .. } | ViewNode::Match { span, .. } | ViewNode::Children { span, .. } => *span,
            ViewNode::For(rows) => rows.span,
        }
    }
}

/// One named slot block passed beneath a component use (`slot <name>\n  ...`).
#[derive(Debug, Clone, PartialEq)]
pub struct NamedSlotFill {
    pub name: Name,
    pub span: Span,
    pub nodes: Vec<ViewNode>,
}

/// Static content replacement inside an `override "<path>"` block.
#[derive(Debug, Clone, PartialEq)]
pub enum OverrideContent {
    Text { span: Span, text: String },
    Image { span: Span, picture: Picture },
    Symbol { span: Span, symbol: Symbol },
}

/// One instance override authored on a component use: either root look/`press=`
/// overrides written inline on the `use` line (`target == "root"`,
/// `inline_root == true`) or an `override "<path>"` block beneath the `use`.
#[derive(Debug, Clone, PartialEq)]
pub struct UseOverride {
    /// Full span of the `override "..."` block (or the `use` span for inline root overrides).
    pub span: Span,
    /// Target path (`"root"`, `"badge"`, `"icon_wrap.glyph"`, …) and its span.
    pub target: Text,
    /// True when authored inline on the `use` line rather than an `override "root"` block.
    pub inline_root: bool,
    /// Overridden look attributes (longhand-expanded via `apart()`).
    pub attributes: Vec<AttributeDecl>,
    /// Optional `press=<action>` override.
    pub press: Option<Press>,
    /// Optional static `text`, `image`, or `symbol` content override.
    pub content: Option<OverrideContent>,
    /// Recomputed `(size, least, written)` symbol box geometry when an override
    /// replaces a `symbol` or changes its width/height/padding/border dimensions.
    pub symbol_box: Option<((f64, f64), (Option<f64>, Option<f64>), (bool, bool))>,
}

/// What chooses the case a view's [`ViewNode::Match`] shows, as written.
#[derive(Debug, Clone, PartialEq)]
pub enum Chosen {
    /// A `match`: the value matched as the author wrote it; each case's
    /// `written` is its pattern.
    Value(String),
    /// An `if` with `else if` lines: each case's `written` is its
    /// condition, and `otherwise` is whether the last case is the `else`,
    /// whose `written` is empty.
    Conditions { otherwise: bool },
}

/// A case of a view's `match`, or a side of a view's `if` with `else if`
/// lines: where it is written, its pattern or its condition as written,
/// and the one element or use it shows, never an `if`, a `match` or a
/// `for`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownCase {
    pub span: Span,
    pub written: String,
    pub shows: Box<ViewNode>,
}

/// `PlanCard(name="Yearly", choose=select(annual)) id="annual"`: a
/// component used in another's view. Its props are filled as a route's
/// row fills them, read in the component whose view holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct UseDecl {
    pub span: Span,
    /// The component's name, where it is written.
    pub name: Name,
    pub component: ComponentId,
    /// `id="annual"`: the instance's name, in the same name space as every
    /// element's `id` of the view that holds it.
    pub id: Option<Text>,
    /// `shared-element="hero"` or ``shared-element=`card-${item.id}` ``:
    /// static or dynamic shared-element flight key.
    pub shared_element: Option<Shown>,
    /// One per prop of its component, in the props' order. A value reads
    /// the props, state and derives of the component whose view holds it;
    /// an action is that component's own action ([`Fill::Action`]) or its
    /// action prop ([`Fill::Prop`]), with the values handed ahead.
    pub fills: Vec<Fill>,
    /// Where it is placed in what holds it: its sizes, margins and flex,
    /// each a look value of the component whose view holds it.
    pub attributes: Vec<AttributeDecl>,
    /// `color-scheme="light"` or `color-scheme="dark"` fixed on this use,
    /// overriding the surrounding color scheme for the used component.
    pub scheme: Option<Scheme>,
    /// Whether a value it hands reads something only the server works
    /// out, as [`DeriveDecl::server`]: what reads the prop reads that too.
    pub server: bool,
    /// Child elements passed directly beneath this use (only allowed when the
    /// target component declares the unnamed default `slot`); lowered into
    /// [`Self::slot_fill`] or a specialized receiver before emit.
    pub children: Vec<ViewNode>,
    /// Named `slot <name>` blocks passed beneath this use; lowered during
    /// call-site specialization in `emit/slots.rs`.
    pub named_slots: Vec<NamedSlotFill>,
    /// Instance overrides authored on this use (inline root look/`press=`
    /// attributes and `override "<path>"` blocks beneath the use); lowered
    /// during call-site specialization in `emit/slots.rs`.
    pub overrides: Vec<UseOverride>,
    /// Lowered slot fill component and its prop fills, populated by `emit/slots.rs`
    /// when mounted via `RegionKind::Children`.
    pub slot_fill: Option<(ComponentId, Vec<Fill>)>,
    /// Synthetic slot fill component reached through a specialized receiver
    /// clone for the unnamed default slot, populated by `emit/slots.rs`.
    pub slot_target: Option<ComponentId>,
    /// Synthetic slot fill components reached through a specialized receiver
    /// clone for each named `slot <name>`, populated by `emit/slots.rs`.
    pub named_slot_targets: Vec<(String, ComponentId)>,
    /// Whether this synthetic use wraps a `children` placement inside a
    /// `transferable` receiver (`{Receiver}$slot_ctx_k`) to carry live
    /// receiver-evaluated color/scheme without acting as a `stack` flow child.
    pub placement_carrier: bool,
}

/// `for plan, index in plans key=plan.id` and the use beneath it: one row
/// for each item of `list`, each row an instance of `row`'s component,
/// kept by its key while the list changes.
#[derive(Debug, Clone, PartialEq)]
pub struct ForDecl {
    /// From the `for` to the end of what it holds.
    pub span: Span,
    /// The item's name, where it is written. The key and the row's values
    /// read the item as parameter 0 ([`Read::Parameter`]).
    pub name: Name,
    /// The index's name, when it is written. The row's values read the
    /// index, a `number`, as parameter 1; the key never reads it.
    pub index: Option<Name>,
    /// The list, a value of the component whose view holds the `for`.
    pub list: Expr,
    /// The type of each item of the list.
    pub item: Ty,
    /// What keeps a row its own: a number, a boolean, a `string`, an enum
    /// value, a duration or a moment, never optional, read from the item
    /// and values written out alone.
    pub key: Expr,
    /// The use each row is, its values read in the component whose view
    /// holds the `for`, with the item and the index. For an inline `for`
    /// (`inline == true`), populated by `emit/slots.rs` from `body`.
    pub row: UseDecl,
    /// Inline view nodes directly beneath `for` when the author did not write a
    /// single component use; lowered into a synthetic row component before emit.
    pub body: Vec<ViewNode>,
    /// True while `body` holds an unlowered inline `for` body (including empty).
    pub inline: bool,
}

/// A tag, its content, its attributes and what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementDecl {
    pub span: Span,
    /// A tag of the language's: `column`, `text`, `button`.
    pub tag: Name,
    /// `id="title"`: the element's name for tests, once in its component.
    pub id: Option<Text>,
    /// `shared-element="hero"` or ``shared-element=`card-${item.id}` ``:
    /// static or dynamic shared-element flight key.
    pub shared_element: Option<Shown>,
    /// `text headline`, or `text=headline`: what it shows, a `string`.
    pub content: Option<Content>,
    /// Every attribute but `id`, `press`, `class`, `disabled` and
    /// `font-family`, which the checker turns into its face
    /// ([`Self::face`]), each once: the attributes of the style `class=`
    /// gives it first, in the
    /// style's order, then its own in the order written. One of its own
    /// replaces the style's of the same name, so its own win. A property
    /// the styles `class=` chooses between do not agree on is one value
    /// that chooses too ([`Shown::Chosen`]).
    pub attributes: Vec<AttributeDecl>,
    /// Where its `class=` is written, when it has one: where a refusal of
    /// what the style gives it points.
    pub class: Option<Span>,
    /// `disabled=busy`, on a control: a boolean. While it is true the
    /// control takes no press, and each attribute with a look while
    /// disabled shows that look ([`AttributeDecl::disabled`]).
    pub disabled: Option<Shown>,
    /// `press=…`: what a tap on it runs.
    pub press: Option<Press>,
    /// `swiperight=accept`: what it runs when a swipe right lifts at or past
    /// 64 points.
    pub swiperight: Option<Press>,
    /// `swipeleft=skip`: what it runs when a swipe left lifts at or past 64
    /// points.
    pub swipeleft: Option<Press>,
    /// `swipeup=dismiss`: what it runs when a swipe up lifts at or past 64
    /// points.
    pub swipeup: Option<Press>,
    /// `swipedown=refresh`: what it runs when a swipe down lifts at or past 64
    /// points.
    pub swipedown: Option<Press>,
    /// `swipe-mode="tug" | "throw"` on a swipeable element (default `SwipeMode::Tug`).
    pub swipe_mode: SwipeMode,
    /// `swipe-threshold=<number>` custom swipe commit distance in points (default `64`).
    pub swipe_threshold: Option<f32>,
    /// `drag-cross-axis=<number>` cross-axis finger tracking multiplier in `0..=1`.
    pub drag_cross_axis: Option<f32>,
    /// `axis="x" | "y" | "both"` on a `scroll` (default `ScrollAxis::Y`).
    pub scroll_axis: ScrollAxis,
    /// Controlled / snapped `scroll` settings (`snap=`, `snap-align=`, `index=`,
    /// `change=`, `scroll-to=`), present on a `scroll` when any of them are authored.
    pub scroll: Option<ScrollControlDecl>,
    /// On an `input`, and only there: what it shows and the actions its
    /// edits and Return run.
    pub input: Option<InputDecl>,
    /// On a `toggle`, and only there: its `checked=` boolean, optional
    /// `change=` action, and resolved `appearance`.
    pub toggle: Option<ToggleDecl>,
    /// On a `slider`, and only there: its `value=`, `min=`, `max=`, optional
    /// `step=`, optional `change=` action, and resolved `appearance`.
    pub slider: Option<SliderDecl>,
    /// On a `select`, and only there: its `value=`, optional `placeholder=`,
    /// optional `change=` action, and resolved `appearance`.
    pub select: Option<SelectDecl>,
    /// On an `option` inside a `select`, and only there: its `value=` and label.
    pub option: Option<OptionDecl>,
    /// On a `progress` bar, and only there: its `value=` and `max=` (default `100`).
    pub progress: Option<ProgressDecl>,
    /// Resolved `appearance=` on a control (`input`, `button`, `toggle`,
    /// `slider`, `select`); `None` on non-control tags.
    pub appearance: Option<primer_plan::field::Appearance>,
    /// `color-scheme="dark"`: the scheme it and everything in it is drawn
    /// in; with none it follows what holds it, and a view's top follows
    /// the environment.
    pub scheme: Option<Scheme>,
    /// `status-bar=...`: system status bar appearance authored on a
    /// component's root element (static literal or dynamic `string` expression).
    pub status_bar: Option<Shown>,
    /// `home-bar=...`: system home/navigation bar appearance authored on a
    /// component's root element (static literal or dynamic `string` expression).
    pub home_bar: Option<Shown>,
    /// `image "assets/hero.jpg"`: the picture an `image` shows, and how it
    /// fills its box. Only an `image` has one, and an `image` has no
    /// [`Self::content`].
    pub picture: Option<Picture>,
    /// `image ""`: an explicit empty placeholder `image` before an asset path
    /// is assigned. Emits its layout box without referencing an image asset.
    pub picture_placeholder: bool,
    /// `image poster.address` where the expression resolves at compile time to
    /// two or more publish-time media pictures selected at run time.
    pub picture_choices: Option<PictureChoices>,
    /// `image mine` or `image made.value.address`: a runtime `string` expression
    /// bound to `Image.assetId` on the command route (`ValueKind::ImageAsset`).
    /// Empty string clears the image so it draws nothing.
    pub runtime_picture: Option<RuntimePicture>,
    /// `video "assets/intro.mp4"`: the video a `video` plays, its optional
    /// poster picture, its playback flags and how it fills its box. Only a
    /// `video` has one, and a `video` has no [`Self::content`].
    pub video: Option<Video>,
    /// `canvas "scripts/aurora.luau"`: the Luau drawing script a `canvas`
    /// runs, the shaders the script asks for, and the inputs written on it.
    /// Only a `canvas` has one, and a `canvas` has no [`Self::content`].
    pub canvas: Option<Canvas>,
    /// `shader "shaders/aurora.wgsl"`: a declarative GPU shader surface (zero
    /// Luau), with typed inputs reflected from its `struct Inputs` and Group 1
    /// textures.
    pub shader: Option<Shader>,
    /// `shader-effect "shaders/peel.wgsl"`: zero or more declarative post-pass
    /// shader effects attached to this element's subtree.
    pub shader_effects: Vec<ShaderEffect>,
    /// `shader-paint "shaders/foil.wgsl"`: optional declarative procedural fill
    /// paint attached to this element.
    pub shader_paint: Option<ShaderPaint>,
    /// `model3d "assets/trophy.glb"`: a native PBR 3D model backed by a `.glb`
    /// asset with declarative orbit camera, lighting, and pose controls.
    pub model3d: Option<Model3d>,
    /// `scene3d "scripts/arena.luau"`: a procedural Luau 3D scene with typed
    /// `Inputs`, outbound `Events`, and statically verified 3D/material assets.
    pub scene3d: Option<Box<Scene3d>>,
    /// `symbol "close"`: the icon a `symbol` draws. Only a `symbol` has
    /// one, and a `symbol` has no [`Self::content`].
    pub symbol: Option<Symbol>,
    /// `svg viewBox="0 0 24 24" width=24`: the drawing an `svg` holds,
    /// its parts beneath it. Only an `svg` has one, and its parts are
    /// never [`Self::children`]: a part is no box of the view.
    pub svg: Option<Svg>,
    /// On a part of a drawing (UNIV-7827), and only there: what it draws.
    /// A part is an element beneath its `svg`, with its SVG tag, its `id`,
    /// its `animation=` and its `animationend=`; it has no look, no box
    /// and no [`Self::children`], its own parts being [`SvgPart::parts`].
    pub part: Option<SvgPart>,
    /// The face its text draws in: with `font-family="Brand"`, the file of
    /// the font's face its `font-style` and `font-weight` match, as CSS
    /// matches a face; with none, the phone's own font, italic for
    /// `font-style=italic`. Chosen where the view is written, or as the
    /// view runs where either is worked out then and may draw in more than
    /// one face. Read only where the element shows text.
    pub face: FaceDecl,
    /// The `font-family` and `font-style` the face is chosen from, as
    /// given on the element or by its style: they are not among its
    /// attributes. The editor's map reads where each is written.
    pub face_from: Vec<AttributeDecl>,
    /// Pre-fold `border-*-width` attributes preserved when `borders_resolved`
    /// folded a side under `border-*-style="none"`, so instance overrides that
    /// switch `border-*-style` back to `"solid"` recover the authored widths.
    pub raw_border_widths: Vec<AttributeDecl>,
    /// On a text run (`run == true`), the names of paragraph-inherited text
    /// look properties copied by `apply_run_looks` (not owned by the run's own
    /// attributes or `class=`). Used so paragraph instance overrides preserve
    /// run-local `class=` styles.
    pub run_inherited: Vec<String>,
    /// On a text run (`run == true`), pre-fill `AttributeDecl`s whose `Shown`
    /// held a `Shown::Unset` branch (e.g. `class=(cond ? Bold : Dim)`) before
    /// `apply_run_looks` filled the unset branch from the paragraph, so
    /// paragraph instance overrides re-fill only the unset branch.
    pub run_own_attributes: Vec<AttributeDecl>,
    /// `animation=…`: the one animation it plays from when it is shown.
    pub animation: Option<Animation>,
    /// `-primer-enter-animation=…`: one-shot animation played automatically on mount.
    pub enter_animation: Option<Animation>,
    /// `-primer-exit-animation=…`: the one-shot animation it plays as it leaves.
    pub exit_animation: Option<Animation>,
    /// `animationend=reveal`: what it runs when that animation ends, as a
    /// `press=` names it. Only an element whose animation plays once has
    /// one.
    pub animationend: Option<Press>,
    /// `animationcue=add_ten`: what it runs each time that animation
    /// reaches its block's cue ([`KeyframesDecl::cue`]), as a `press=`
    /// names it. Only an element whose block has a cue has one.
    pub animationcue: Option<Press>,
    /// `transitionend=done`: what it runs when a `transition=` on this element
    /// finishes settling.
    pub transitionend: Option<Press>,
    /// `scroll-timeline="--plans y"`: on a `scroll`, the timeline name
    /// and axis its scroll drives.
    pub scroll_timeline: Option<ScrollTimeline>,
    /// `-primer-drag-timeline="--swipe x"`: on an element with `swiperight=` or
    /// `swipeleft=`, the timeline name and axis its drag drives.
    pub drag_timeline: Option<DragTimeline>,
    /// `anchor="--info"`: declares a component-/row-scoped anchor name on this element.
    pub anchor: Option<AnchorDecl>,
    /// On an `overlay`, its target anchor, placement, offset, flip, focus-trap, and optional `dismiss=` handler.
    pub overlay: Option<OverlayDecl>,
    /// `focus=<bool>`: declarative desired focus boolean on a focusable control (`input`, `button`, `toggle`, `slider`, `select`).
    pub focus: Option<Content>,
    /// `blur=<action>`: 0-arg action run when focus moves away from a focusable control.
    pub blur: Option<Press>,
    /// The roles its `role=` may take, each read by its word, as a set of
    /// their places in the language's list of roles: the one written, each
    /// a choice may give, and every role for one read or worked out. None
    /// with no `role=`.
    pub roles: u32,
    /// Whether it is a run of the paragraph above it ([`Self::paragraph`]):
    /// a `text` whose words are drawn in that paragraph's one text, in its
    /// own color and face, with no box of its own. Its paragraph's size,
    /// line height, spacing, weight and face are among its attributes
    /// wherever it gives none of its own, as CSS inherits them into a
    /// `span`.
    pub run: bool,
    /// The animations of elements around it whose blocks name it in a
    /// heading: each a copy of that element's animation, keyed by this
    /// element's heading, on that element's clock
    /// ([`Animation::clock`]).
    pub joins: Vec<Animation>,
    /// Exit animations of elements around it whose blocks name it in a
    /// heading, playing on that leaving element's exit clock.
    pub exit_joins: Vec<Animation>,
    /// Keyed graphics animations (own or joined via heading) on a `<shader>`,
    /// `<model3d>`, or `<scene3d>` element, holding both graphics-specific
    /// property tracks and any co-authored CSS box property frames.
    pub graphics_keys: Vec<GraphicsKeyJoin>,
    pub children: Vec<ViewNode>,
    /// The tags a library brings in that name this element by its `id`
    /// (`text-motion target="hello"`), wherever in the view each stands:
    /// each an engine object under the element's own, in the order
    /// written. A tag takes no space and draws nothing of its own.
    pub tags: Vec<TagDecl>,
    /// Extended element metadata attached to this element:
    /// host module registration, escape hatch, native popover/invoker
    /// attributes, `data-*`/module props, and desktop/host-module events.
    pub app: Option<Box<AppElementDecl>>,
}

/// Extended element metadata attached to this element:
/// host module registration, escape hatch, native popover/invoker
/// attributes, `data-*`/module props, and desktop/host-module events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorDecl {
    /// Span of the `anchor="..."` attribute value.
    pub span: Span,
    /// Validated dashed anchor name (`"--..."`).
    pub name: String,
}

/// Anchored `overlay` metadata resolved against its in-scope anchor element.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayDecl {
    /// Span of the `anchor="..."` attribute value on the `overlay`.
    pub anchor_span_attr: Span,
    /// Validated dashed anchor name (`"--..."`).
    pub anchor_name: String,
    /// Span of the resolved anchor `ElementDecl` in the same component or `for` row.
    pub anchor_element_span: Span,
    pub placement: primer_plan::OverlayPlacement,
    pub offset: f32,
    pub flip: bool,
    pub trap_focus: bool,
    pub dismiss: Option<Press>,
}

/// One desktop or host-module event handler on an element.
#[derive(Debug, Clone, PartialEq)]
pub struct AppEventDecl {
    /// Source span of the event attribute (`key=on_key`, `dblclick=open`, `on_select=pick`, etc.).
    pub span: Span,
    /// Authored attribute name (`"hover"`, `"contextmenu"`, `"dblclick"`,
    /// `"key"`, `"keyup"`, host module event name, or declared widget event name).
    pub attr_name: String,
    /// Plan `HandlerRow` event name (`"hover"`, `"contextmenu"`, `"dblclick"`,
    /// `"keydown"`, `"keyup"`, host module event name, or declared widget event name).
    pub event: String,
    /// Action or action prop invoked when the event fires.
    pub press: Press,
    /// Number of trailing runtime payload parameters (`0`, `1`, or `N` tuple
    /// elements unpacked from an array event payload).
    pub payload_count: usize,
}

/// One static or reactive `data-*` attribute or host-module custom prop.
#[derive(Debug, Clone, PartialEq)]
pub struct AppDataAttr {
    pub span: Span,
    /// Attribute or prop name as written (e.g. `"data-selection-id"` or `"mode"`).
    pub name: Name,
    /// Unique binding key within the owning element (`"$app:<name>"`).
    pub binding_key: String,
    /// Value conversion kind (`Text` for string/number/enum, `Bool` for boolean).
    pub kind: primer_plan::property::ValueKind,
    /// Declared value kind tag (`app_keys::DATA_ATTR_KIND_*`).
    pub kind_tag: u32,
    /// Fixed literal or reactive expression value.
    pub value: Shown,
}

/// Extended interaction, popover/invoker, and host-module metadata on an [`ElementDecl`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppElementDecl {
    /// Registered `[modules]` tag name or imported library widget tag name when
    /// this element is a host module / library widget leaf.
    pub host_module_tag: Option<String>,
    /// `true` when `host_module_tag` originates from an external library
    /// `tag <name> host="..."` widget declaration rather than `[modules]`.
    pub host_module_is_widget: bool,
    /// `hatch="<name>"` escape hatch identifier.
    pub hatch: Option<String>,
    /// `popover="auto" | "manual"`.
    pub popover: Option<String>,
    /// Source span of the `popover=` attribute when present.
    pub popover_span: Option<Span>,
    /// `popovertarget="<id>"`.
    pub popover_target: Option<String>,
    /// Source span of the `popovertarget=` attribute when present.
    pub popover_target_span: Option<Span>,
    /// `commandfor="<id>"`.
    pub command_for: Option<String>,
    /// Source span of the `commandfor=` attribute when present.
    pub command_for_span: Option<Span>,
    /// `command="show-popover" | "toggle-popover" | ...`.
    pub command: Option<String>,
    /// Source span of the `command=` attribute when present.
    pub command_span: Option<Span>,
    /// `data-*` attributes and host-module custom props.
    pub data_attrs: Vec<AppDataAttr>,
    /// Desktop events (`hover`, `contextmenu`, `dblclick`, `key`, `keyup`) and
    /// host-module events (`selection`, `change`, `ready`, `fault`, `message`).
    pub events: Vec<AppEventDecl>,
}

impl AppElementDecl {
    pub fn is_empty(&self) -> bool {
        self.host_module_tag.is_none()
            && self.hatch.is_none()
            && self.popover.is_none()
            && self.popover_target.is_none()
            && self.command_for.is_none()
            && self.command.is_none()
            && self.data_attrs.is_empty()
            && self.events.is_empty()
    }

    pub fn has_handlers(&self) -> bool {
        !self.events.is_empty()
    }
}

/// A tag a library brings in, as its library declares it
/// (`syntax::Tag`): the engine object it makes, each setting written on
/// it that names a property of that object, and the tags beneath it,
/// each an object under its own.
#[derive(Debug, Clone, PartialEq)]
pub struct TagDecl {
    pub span: Span,
    pub tag: Name,
    /// `id="rise"`: its name for tests and `keyframes` headings, once in its component.
    pub id: Option<Text>,
    /// The kind of engine object it makes, as its library's `engine=`
    /// names it: `TextModifierGroup`.
    pub engine: String,
    /// Index into the checker's tag declaration table.
    pub(crate) declared: usize,
    /// Each property of that object a setting written on it gives, by the
    /// property's name, in the order written.
    pub settings: Vec<(String, TagValue)>,
    /// `keyframes` headings that key this tag's `keyable` settings, each
    /// on the playing element's clock.
    pub joins: Vec<TagJoin>,
    pub children: Vec<TagDecl>,
}

/// One `keyframes` heading that keys a [`TagDecl`]'s `keyable` engine settings.
#[derive(Debug, Clone, PartialEq)]
pub struct TagJoin {
    /// The player's animation carrying its `clock`, `keyframes` block, timing,
    /// `heading` index, and optional `animator` `state`.
    pub animation: Animation,
    /// Frames of this heading, sorted by `at` (percent or ms per the block).
    pub frames: Vec<TagFrame>,
}

/// One `keyframes` animation (own or joined heading) keying `<shader>`,
/// `<model3d>`, or `<scene3d>` properties, plus any co-authored CSS box frames.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsKeyJoin {
    /// `true` when played directly by this element's own `animation=`,
    /// `-primer-enter-animation=`, or `-primer-exit-animation=`; `false` when
    /// joined via a heading from an enclosing element or `animator`.
    pub own: bool,
    pub animation: Animation,
    /// Graphics-specific frames, sorted by `at`.
    pub frames: Vec<GraphicsFrame>,
    /// Co-authored CSS box frames from the same block/heading, sorted by `at`.
    pub box_frames: Vec<FrameDecl>,
}

/// One frame of a [`GraphicsKeyJoin`].
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsFrame {
    pub span: Span,
    /// Frame time: percent (`0..=100`) or milliseconds, matching the block.
    pub at: f64,
    /// Easing curve to the next frame; `None` falls back to the animation's curve.
    pub curve: Option<Curve>,
    pub keys: Vec<GraphicsKey>,
}

/// One keyed graphics property or input inside a [`GraphicsFrame`].
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsKey {
    pub span: Span,
    /// Authored attribute name written in the frame (e.g. `"yaw"`, `"progress"`).
    pub attribute: String,
    pub target: GraphicsKeyTarget,
    pub value: GraphicsKeyValue,
}

/// Engine target of a [`GraphicsKey`].
#[derive(Debug, Clone, PartialEq)]
pub enum GraphicsKeyTarget {
    /// Direct numeric property on `Model3dBase` (engine symbol such as `"Model3dBase::yawPropertyKey"`).
    Model3d(&'static str),
    /// Direct numeric property on `ShaderDrawableBase` (such as `"ShaderDrawableBase::timeScalePropertyKey"`).
    ShaderDrawable(&'static str),
    /// Reflected `struct Inputs` uniform on `ShaderDrawableBase`.
    ShaderInput {
        name: String,
        kind: ShaderInputKind,
        default: Option<[f32; 4]>,
    },
    /// Direct numeric property on `Scene3dBase` (such as `"Scene3dBase::exposurePropertyKey"`).
    Scene3d(&'static str),
    /// Declared `Input<number>` or `Input<Color>` on `Scene3dBase`.
    Scene3dInput {
        name: String,
        kind: Scene3dInputKind,
    },
}

/// Checked compile-time value of a [`GraphicsKey`].
#[derive(Debug, Clone, PartialEq)]
pub enum GraphicsKeyValue {
    Number(f64),
    Color(Keyed),
    Vec(Vec<f32>),
}

/// One frame of a [`TagJoin`].
#[derive(Debug, Clone, PartialEq)]
pub struct TagFrame {
    pub span: Span,
    /// Frame time: percent (`0..=100`) or milliseconds, matching the block.
    pub at: f64,
    /// Easing curve to the next frame; `None` falls back to the animation's curve.
    pub curve: Option<Curve>,
    pub keys: Vec<TagKey>,
}

/// One keyed setting inside a [`TagFrame`].
#[derive(Debug, Clone, PartialEq)]
pub struct TagKey {
    pub span: Span,
    /// The Nux attribute name written in the frame (e.g. `"offset"`, `"opacity"`).
    pub attribute: String,
    /// The engine property name declared by `property="…"` (e.g. `"offset"`, `"modifyFrom"`).
    pub property: String,
    /// The numeric value at this frame.
    pub value: f64,
}

/// A value a tag's setting gives a property of its engine object,
/// written out where the view is written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TagValue {
    Number(f64),
    /// One of a few words, as the engine numbers it.
    Choice(u32),
}

/// A host-read tag a library brings in (`tag ... host="..."`), standing in a
/// component's view. It makes no engine object on a phone; the named host
/// reads its attributes and placement from the checked program.
#[derive(Debug, Clone, PartialEq)]
pub struct HostTagDecl {
    pub span: Span,
    /// The library path that declares this tag, such as `"nux/recording"`.
    pub library: String,
    /// The host that reads this tag, from `host="..."`.
    pub host: String,
    /// Whether the tag takes a layout box (`layout="box"`).
    pub boxed: bool,
    pub tag: Name,
    /// `id="phone"`: its name in its component's view, once in its component.
    pub id: Option<Text>,
    /// Each attribute explicitly written on the tag, in the order written.
    pub attributes: Vec<HostTagAttribute>,
    /// For a `layout="box"` tag, each placement attribute (`width`, `height`,
    /// `top`, `right`, `bottom`, `left`, margins, flex) written on it.
    pub placement: Vec<AttributeDecl>,
    /// Where the tag stands in its component's view tree.
    pub place: HostTagPlace,
    /// Animations whose headings name this tag and key its keyable attributes.
    pub joins: Vec<HostTagJoin>,
}

/// One `keyframes` heading that keys a [`HostTagDecl`].
#[derive(Debug, Clone, PartialEq)]
pub struct HostTagJoin {
    pub animation: Animation,
    pub from: Option<Mark>,
    pub to: Option<Mark>,
    pub frames: Vec<HostTagFrame>,
}

/// One frame of a [`HostTagJoin`], with its time, curve, and keyed attributes.
#[derive(Debug, Clone, PartialEq)]
pub struct HostTagFrame {
    pub span: Span,
    /// Time in milliseconds in a timed block, else percent.
    pub at: f64,
    /// Authored curve for this frame (`None` uses `animation.curve`, or a
    /// spring when `-primer-spring(...)` is written on the frame).
    pub curve: Option<Ease>,
    pub keys: Vec<HostTagKey>,
}

/// One keyed attribute inside a [`HostTagFrame`].
#[derive(Debug, Clone, PartialEq)]
pub struct HostTagKey {
    pub span: Span,
    pub attribute: String,
    pub value: HostTagValue,
    /// True for eased attributes (`number`, `time`), false for held attributes
    /// (`boolean`, `element-id`, and any other discrete type).
    pub eases: bool,
}

/// One attribute written on a [`HostTagDecl`].
#[derive(Debug, Clone, PartialEq)]
pub struct HostTagAttribute {
    pub span: Span,
    pub name: String,
    pub value: HostTagValue,
}

/// A checked value of an attribute on a [`HostTagDecl`].
#[derive(Debug, Clone, PartialEq)]
pub enum HostTagValue {
    Number(f64),
    Text(String),
    Boolean(bool),
    Choice(String),
    /// A time in milliseconds (`3.2s` -> `3200.0`, `600ms` -> `600.0`).
    TimeMs(f64),
    /// A file path checked against the folder's assets.
    File(String),
    /// A `take` name checked against the Experience's non-test files.
    Take(String),
    /// An element `id` checked against the Experience's presented components,
    /// or `None` when written as bare `none`.
    ElementId(Option<String>),
    /// An `id` checked against elements or tags of the same view.
    ViewId(String),
}

/// One enclosing element above a [`HostTagDecl`] in its view tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostTagParent {
    /// Exact source span of the enclosing element in its component's file.
    pub span: Span,
    pub tag: String,
    pub id: Option<String>,
}

/// Where a [`HostTagDecl`] stands in its component's view tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostTagPlace {
    /// Enclosing view elements from the root down to the direct parent.
    pub parents: Vec<HostTagParent>,
    /// Its 0-based position among its direct parent's children as written.
    pub child_index: usize,
}

impl ElementDecl {
    /// Each animation that keys it: its own, its enter animation, each it
    /// joins, then its exit animation and any exit headings it joins.
    pub fn keying(&self) -> impl Iterator<Item = &Animation> {
        self.animation
            .iter()
            .chain(self.enter_animation.iter())
            .chain(&self.joins)
            .chain(self.exit_animation.iter())
            .chain(&self.exit_joins)
    }

    /// Whether this element is drawn as a platform native island (`appearance == Platform`).
    pub fn is_platform_island(&self) -> bool {
        self.appearance == Some(primer_plan::field::Appearance::Platform)
    }

    /// Whether this element is a control (`input`, `toggle`, `slider`, or `select`)
    /// that must not sit inside a pressed element.
    pub fn is_nested_control(&self) -> bool {
        self.input.is_some()
            || self.toggle.is_some()
            || self.slider.is_some()
            || self.select.is_some()
            || matches!(self.tag.text.as_str(), "input" | "toggle" | "slider" | "select")
    }
}

/// What a controlled or snapped `scroll` declares: its `snap=` mode,
/// `snap-align=` alignment, optional controlled `index=` expression, optional
/// `change=` action, and optional programmatic `scroll-to=` offset expression.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollControlDecl {
    pub snap: ScrollSnap,
    pub snap_align: ScrollSnapAlign,
    pub index: Option<Content>,
    pub change: Option<Press>,
    pub scroll_to: Option<Content>,
}

/// What an `input` shows and runs: the `string` its `value=` gives, the
/// actions `change=` and `submit=` name, the words `placeholder=` gives
/// (empty when not written), the most UTF-16 code units it takes, the
/// keyboard it asks for, and its resolved `appearance`.
#[derive(Debug, Clone, PartialEq)]
pub struct InputDecl {
    pub value: Content,
    /// `change=rename`: run on every edit with the text now in it, its
    /// last value, after the values written here.
    pub change: Option<Press>,
    /// `submit=save`: run when the person presses Return.
    pub submit: Option<Press>,
    pub placeholder: Option<Content>,
    /// `maxlength=20`, or [`crate::words::MAXLENGTH_MOST`] when none is
    /// written.
    pub maxlength: u32,
    /// `type="email"`: the keyboard it asks for, [`primer_plan::field::InputKind::Text`]
    /// when none is written.
    pub kind: primer_plan::field::InputKind,
    /// `autofocus=true`: focuses the field automatically when presented.
    pub autofocus: bool,
    /// `autocomplete="one-time-code"`: autofill / suggestion hint for the keyboard.
    pub autocomplete: primer_plan::field::InputAutocomplete,
    /// `return-key="done"`: keyboard action key label / glyph.
    pub return_key: primer_plan::field::InputReturnKey,
    /// `appearance="platform"` (default) or `appearance="custom"`.
    pub appearance: primer_plan::field::Appearance,
}

/// What a `toggle` shows and runs: its `checked=` boolean, optional
/// `change=` action (1-arg boolean), and resolved `appearance`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToggleDecl {
    pub checked: Content,
    pub change: Option<Press>,
    pub appearance: primer_plan::field::Appearance,
}

/// What a `slider` shows and runs: its `value=` (`number`), `min=` (default 0),
/// `max=` (default 100), optional `step=`, optional `change=` (1-arg number),
/// and resolved `appearance`.
#[derive(Debug, Clone, PartialEq)]
pub struct SliderDecl {
    pub value: Content,
    pub min: Content,
    pub max: Content,
    pub step: Option<Content>,
    pub change: Option<Press>,
    pub appearance: primer_plan::field::Appearance,
}

/// What a `select` shows and runs: its `value=` (`string`), optional
/// `placeholder=` (`string`), optional `change=` (1-arg string), and
/// resolved `appearance`. Its options live in [`ElementDecl::children`].
#[derive(Debug, Clone, PartialEq)]
pub struct SelectDecl {
    pub value: Content,
    pub placeholder: Option<Content>,
    pub change: Option<Press>,
    pub appearance: primer_plan::field::Appearance,
}

/// One `option` inside a `select`: its `value=` (`string`) and its displayed label (`string`).
#[derive(Debug, Clone, PartialEq)]
pub struct OptionDecl {
    pub value: Content,
    pub label: Content,
}

/// What a `progress` bar shows: its `value=` (`number`) and `max=` (`number`, default `100`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressDecl {
    pub value: Content,
    pub max: Content,
}

/// The picture an `image` shows: a file of the Experience's folder, by
/// its path from the folder, its size in pixels from the row handed in
/// ([`crate::Asset`]), and its `fit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub fit: ImageFit,
}

/// One candidate picture of a multi-choice publish-time media `image`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureChoice {
    /// Binding key controlling this candidate's visibility (`"picture:0"`, ...).
    pub key: String,
    pub picture: Picture,
}

/// An `image <expr>` whose expression evaluates at run time to one of a finite
/// set of publish-time media pictures.
#[derive(Debug, Clone, PartialEq)]
pub struct PictureChoices {
    pub expr: Expr,
    pub choices: Vec<PictureChoice>,
}

/// An `image <expr>` whose expression evaluates at run time to a `string`
/// asset address (such as a `send server` `picture(...)` result URL, or `""`
/// to draw nothing).
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimePicture {
    pub expr: Expr,
    pub fit: ImageFit,
}

/// Fixed audio session policy for a `video`'s `audio=` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoAudioPolicy {
    /// Mixes with other client audio and obeys the iOS hardware silent switch (`AudioPolicy::Ambient = 0`).
    #[default]
    Ambient,
    /// Ducks other audio (`AudioPolicy::Duck = 2`).
    Duck,
    /// Interrupts other audio (`AudioPolicy::Exclusive = 3`).
    Exclusive,
}

/// One resolved static video asset (folder file or publish-time `nuxie/media` video).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoAsset {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// The media source a `video` plays: an explicit empty placeholder (`video ""`),
/// a single static asset, a publish-time finite-domain choice over static
/// assets, or a runtime `string` expression.
#[derive(Debug, Clone, PartialEq)]
pub enum VideoSource {
    Empty,
    One(VideoAsset),
    Choices(Expr, Vec<VideoAsset>),
    Runtime(Expr),
}

/// The optional poster picture a `video` shows until playback or a seek begins.
#[derive(Debug, Clone, PartialEq)]
pub enum VideoPoster {
    One(Picture),
    Choices(Expr, Vec<Picture>),
    Runtime(Expr),
}

/// The video a `video` plays, its optional poster, its playback settings and
/// reactive bindings, its event handlers, and how it fills its box (`fit`).
#[derive(Debug, Clone, PartialEq)]
pub struct Video {
    pub source: VideoSource,
    pub poster: Option<VideoPoster>,
    pub autoplay: bool,
    pub paused: Option<Shown>,
    pub muted: Option<Shown>,
    pub looping: Option<Shown>,
    pub volume: Option<Shown>,
    pub audio: VideoAudioPolicy,
    pub playback_rate: Option<Shown>,
    pub current_time: Option<Shown>,
    pub ended: Option<Press>,
    pub pause: Option<Press>,
    pub playing: Option<Press>,
    pub timeupdate: Option<Press>,
    pub durationchange: Option<Press>,
    pub fit: ImageFit,
}

impl Video {
    /// Whether this `video` declares any playback event handler.
    pub fn has_handlers(&self) -> bool {
        self.ended.is_some()
            || self.pause.is_some()
            || self.playing.is_some()
            || self.timeupdate.is_some()
            || self.durationchange.is_some()
    }
}

/// The kind of an input declared in a `canvas`'s Luau script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasInputKind {
    Number,
    Boolean,
    String,
    Color,
    Trigger,
    Image,
    Video,
    Component,
}

/// The checked value of one input attribute on a `canvas`.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasInputValue {
    /// A value input (`number`, `boolean`, `string`, `Color`, or `Trigger`).
    Value(Shown),
    /// A picture asset input (`Input<Image>`).
    Image(Picture),
    /// A video asset input (`Input<Video>`).
    Video(VideoAsset),
    /// A component input (`Input<Component>`).
    Component(ComponentId),
}

/// One input attribute written on a `canvas`, matched to a declared `Input<...>`
/// in its Luau script.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasInput {
    pub span: Span,
    pub name: Name,
    pub kind: CanvasInputKind,
    pub value: CanvasInputValue,
}

/// `canvas "scripts/aurora.luau" speed=0.6 tint=accent`: a procedural drawing
/// backed by a Luau Node script, the literal WGSL shaders the script asks for
/// via `context:shader("...")`, and the input attributes written on the tag.
#[derive(Debug, Clone, PartialEq)]
pub struct Canvas {
    pub script: String,
    pub shaders: Arc<[String]>,
    pub audio_processors: Arc<[String]>,
    pub inputs: Vec<CanvasInput>,
    pub events: Vec<Scene3dEvent>,
    pub has_haptics: bool,
}

impl Canvas {
    /// Whether any declared outbound event on this `canvas` is wired to an action.
    pub fn has_handlers(&self) -> bool {
        self.events.iter().any(|ev| ev.action.is_some())
    }
}

/// Geometry source for a declarative `shader` or `shader-effect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShaderGeometry {
    #[default]
    Quad,
    Grid { columns: u32, rows: u32 },
    Custom { vertices: u32, instances: u32 },
}

/// The reflected uniform or texture kind of a declarative shader input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderInputKind {
    Float,
    Vec2,
    Vec3,
    Vec4,
    Color,
    Bool,
    Int,
    Uint,
    Image,
    Video,
}

/// Checked value of one declarative shader input attribute.
#[derive(Debug, Clone, PartialEq)]
pub enum ShaderInputValue {
    /// A scalar uniform (`Float`, `Color`, `Bool`, or `Int`).
    Value(Shown),
    /// A vector uniform (`Vec2`, `Vec3`, or `Vec4`) as fixed floats.
    Vec(Vec<f32>),
    /// A single static picture asset texture (`Image`).
    Image(Picture),
    /// A reactive finite-domain picture asset texture (`Image`), e.g. an
    /// enum-keyed publish-time `nuxie/media` picture.
    ImageChoices(Expr, Vec<Picture>),
    /// A single static video asset texture (`Video`).
    Video(VideoAsset),
    /// A reactive finite-domain video asset texture (`Video`), e.g. an
    /// enum-keyed publish-time `nuxie/media` video.
    VideoChoices(Expr, Vec<VideoAsset>),
}

/// One input attribute written on `shader`, `shader-effect`, or `shader-paint`,
/// matched to a reflected field in `struct Inputs` or a Group 1 `texture_2d`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderInput {
    pub span: Span,
    pub name: Name,
    /// Namespaced reactive binding key (`$shader:input:<name>`,
    /// `$shader-effect:input:<name>`, or `$shader-paint:input:<name>`) so
    /// uniform bindings never collide across sibling attachments or owner CSS
    /// properties on the same element.
    pub binding_key: String,
    pub kind: ShaderInputKind,
    pub value: ShaderInputValue,
}

/// `shader "shaders/aurora.wgsl" speed=0.6 tint=#ff6600`: declarative GPU shader surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Shader {
    pub path: String,
    pub geometry: ShaderGeometry,
    pub paused: Option<Shown>,
    pub time_scale: Option<Shown>,
    pub feedback: bool,
    pub depth: Option<Shown>,
    pub resolution_scale: Option<Shown>,
    pub inputs: Vec<ShaderInput>,
}

/// `shader-effect "shaders/peel.wgsl" pad=48 progress=tear`: declarative subtree shader effect.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderEffect {
    pub span: Span,
    pub id: Option<Text>,
    pub path: String,
    pub enabled: Option<Shown>,
    pub max_sample_offset: Option<Shown>,
    pub geometry: ShaderGeometry,
    pub paused: Option<Shown>,
    pub time_scale: Option<Shown>,
    pub resolution_scale: Option<Shown>,
    pub inputs: Vec<ShaderInput>,
}

/// `shader-paint "shaders/foil.wgsl" opacity=0.9`: declarative procedural fill paint.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderPaint {
    pub span: Span,
    pub id: Option<Text>,
    pub path: String,
    pub uses_stroke_uv: bool,
    pub opacity: Option<Shown>,
    pub paused: Option<Shown>,
    pub time_scale: Option<Shown>,
    pub inputs: Vec<ShaderInput>,
}

/// The model a `model3d` shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Model3dSource {
    /// `model3d ""`: an explicit empty placeholder before a `.glb` is
    /// assigned. Emits its layout box without a model record or an asset.
    Empty,
    /// The path of its `.glb` file.
    One(String),
}

/// `model3d "assets/trophy.glb" yaw=30 orbit=true`: native PBR 3D model drawable.
#[derive(Debug, Clone, PartialEq)]
pub struct Model3d {
    pub source: Model3dSource,
    pub yaw: Option<Shown>,
    pub pitch: Option<Shown>,
    pub distance: Option<Shown>,
    pub fov: Option<Shown>,
    pub orbit: Option<Shown>,
    pub auto_rotate: Option<Shown>,
    pub environment: u32,
    pub exposure: Option<Shown>,
    pub tone_mapping: u32,
    pub clip: Option<Shown>,
    pub clip_time: Option<Shown>,
    pub paused: Option<Shown>,
    pub shadow: Option<Shown>,
}

/// The kind of an `Input<T>` declared in a `scene3d`'s Luau script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene3dInputKind {
    Number,
    Boolean,
    String,
    Color,
    Trigger,
    Image,
    Video,
    Model3d,
    Material3d,
    Audio,
}

/// The checked value of one input attribute on a `scene3d`.
#[derive(Debug, Clone, PartialEq)]
pub enum Scene3dInputValue {
    /// A value input (`number`, `boolean`, `string`, `Color`, or `Trigger`).
    Value(Shown),
    /// A picture asset input (`Input<Image>`).
    Image(Picture),
    /// A video asset input (`Input<Video>`).
    Video(VideoAsset),
    /// A glTF 3D model asset input (`Input<Model3d>`).
    Model3d(String),
    /// A `Material3D` WGSL shader asset input (`Input<Material3d>`).
    Material3d(String),
}

/// One input attribute written on a `scene3d`, matched to a declared `Input<T>`
/// in its Luau script.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene3dInput {
    pub span: Span,
    pub name: Name,
    pub kind: Scene3dInputKind,
    pub value: Scene3dInputValue,
}

/// The payload kind of an outbound `Event` / `Event<T>` declared in a `scene3d`
/// script (`Scene3dEventSlotBase::payloadKindPropertyKey`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene3dEventKind {
    None,
    Number,
    Boolean,
    String,
}

impl Scene3dEventKind {
    /// Runtime `Scene3dEventSlot.payloadKind` integer: `0 = None, 1 = Number, 2 = Bool, 3 = String`.
    pub fn payload_kind(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Number => 1,
            Self::Boolean => 2,
            Self::String => 3,
        }
    }
}

/// One declared outbound event slot on a `scene3d` script, with its optional
/// wired Primer action handler.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene3dEvent {
    pub name: String,
    pub kind: Scene3dEventKind,
    pub action: Option<Press>,
}

/// Studio environment lighting preset on `scene3d`: fixed compile-time preset
/// (`0..=5`) or reactive `string` expression resolved at runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum Scene3dEnvironment {
    Fixed(u32),
    Bound(Expr),
}

/// `scene3d "scripts/arena.luau"`: procedural Luau 3D scene backed by a
/// `Scene3D<Inputs, Events>` controller script, static asset dependencies,
/// built-in scene settings, typed inputs, and outbound event slots.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene3d {
    pub script: String,
    pub models: Arc<[String]>,
    pub materials: Arc<[String]>,
    pub images: Vec<Picture>,
    pub audio: Arc<[String]>,
    pub audio_processors: Arc<[String]>,
    pub paused: Option<Shown>,
    pub time_scale: Option<Shown>,
    pub environment: Option<Scene3dEnvironment>,
    pub exposure: Option<Shown>,
    pub tone_mapping: u32,
    pub shadow: u32,
    pub resolution_scale: Option<Shown>,
    pub reduce_motion: u32,
    pub inputs: Vec<Scene3dInput>,
    pub events: Vec<Scene3dEvent>,
    pub has_haptics: bool,
}

impl Scene3d {
    /// Whether this `scene3d` wires any outbound event to a Primer action.
    pub fn has_handlers(&self) -> bool {
        self.events.iter().any(|ev| ev.action.is_some())
    }
}

/// `fit="cover"`: how an `image`'s picture fills its box, as CSS's
/// `object-fit` does. With none written it is [`Self::Fill`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageFit {
    /// Fills the box, keeping its shape, cropped where it overflows.
    Cover,
    /// Shown whole inside the box, keeping its shape.
    Contain,
    /// Stretched to the box.
    #[default]
    Fill,
}

impl ElementDecl {
    /// The name of a part's node: its `id`, or its tag.
    pub fn part_name(&self) -> &str {
        self.id.as_ref().map_or(self.tag.text.as_str(), |id| id.text.as_str())
    }
}

/// Where a use leads: the element at the top of the view of the component
/// it uses, through each use that is a view's top in turn ([`leads`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Leads<'v> {
    /// The element, the component whose view holds it, and where each use
    /// on the way is written, the first use first.
    Element(&'v ElementDecl, usize, Vec<Span>),
    /// A view on the way starts with an `if` or a `for`, or holds nothing, or names a
    /// component with no view.
    NoElement,
    /// The way comes back to a component it passed through: a component
    /// used inside itself, refused `view.uses_itself` where the use is.
    Cycle,
    /// The work budget ran out on the way, refused `limit.work`.
    Spent,
}

/// The one walk that follows a use into the view of the component it uses
/// ([`Leads`]): the element at the top of that view, or through the use at
/// the top of it to the next component's, and so on. Each step is charged
/// to `meter`, and a component already passed ends the walk, so it ends
/// whatever the program holds, a cycle the checker refuses included.
/// `view_of` gives a component's view by its position.
pub(crate) fn leads<'v>(meter: &crate::check::meter::Meter, view_of: impl Fn(usize) -> Option<&'v [ViewNode]>, used: &'v UseDecl) -> Leads<'v> {
    let mut uses = vec![used.span];
    let mut passed: Vec<usize> = Vec::new();
    let mut component = used.component.0;
    loop {
        if !meter.charge(passed.len().saturating_add(1)) {
            return Leads::Spent;
        }
        if passed.contains(&component) {
            return Leads::Cycle;
        }
        passed.push(component);
        match view_of(component).and_then(<[ViewNode]>::first) {
            Some(ViewNode::Element(element)) => return Leads::Element(element, component, uses),
            Some(ViewNode::Use(inner)) => {
                uses.push(inner.span);
                component = inner.component.0;
            }
            Some(ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. }) | None => return Leads::NoElement,
        }
    }
}

impl ElementDecl {
    /// The one rule for the scene name of an element's object: its `id`,
    /// or empty text, which names none. The checker holds every `id` of a
    /// component apart from every other and from the names an object takes
    /// on its own, so within a component a name denotes one object.
    pub fn scene_name(&self) -> &str {
        self.id.as_ref().map_or(crate::words::UNNAMED, |id| id.text.as_str())
    }

    /// Whether it is a paragraph of runs: a `text` with no words of its
    /// own and its runs beneath it ([`Self::run`]), drawn as one text that
    /// wraps as one. Its box and its `text-align` are its own; each run's
    /// words, color and face are the run's.
    pub fn paragraph(&self) -> bool {
        // unmetered: the first child alone; a paragraph holds only runs
        self.content.is_none() && matches!(self.children.first(), Some(ViewNode::Element(run)) if run.run)
    }

    /// Whether it draws text of its own, which a text's look styles: its
    /// content, or an `input`'s value.
    pub fn shows_text(&self) -> bool {
        self.content.is_some() || self.input.is_some() || self.select.is_some() || self.option.is_some()
    }

    /// Whether it draws in its own color, as a text does: it shows text,
    /// or it is a `symbol` or an `svg` with a paint left to the current
    /// color.
    pub fn draws_in_color(&self) -> bool {
        self.shows_text() || self.symbol.as_ref().is_some_and(Symbol::follows_color) || self.svg.as_ref().is_some_and(Svg::follows_color)
    }
}

/// An element's content, given straight after its tag or as `text=`: a
/// `string`, the words a `text` shows. The checker refuses any other
/// value where it is written.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// Fixed when the plan is made: words written out, or a template of
    /// values written out.
    Fixed(Expr),
    /// Read as the view runs, or built from what is.
    Bound(Expr),
}

impl Content {
    /// The `string` it gives.
    pub fn expr(&self) -> &Expr {
        match self {
            Content::Fixed(expr) | Content::Bound(expr) => expr,
        }
    }
}

/// Whether a `string` shows words, where words go: an element's content,
/// or its `label`. The one answer, read by what names a `button`, by the
/// lines a test reads, and so by what an element's content draws
/// ([`Expr::words`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Words {
    /// Words written out that are empty or only spaces.
    Blank,
    /// Words, or a value that may be words as the view runs.
    May,
}

/// What `press=` runs, with the values written for it. It runs later,
/// when the element is tapped, so it reads what any action of the
/// component reads and nothing the view knows beside it.
#[derive(Debug, Clone, PartialEq)]
pub enum Press {
    /// One of the component's own actions, by position, and every value
    /// it takes.
    Action { span: Span, action: usize, arguments: Vec<Expr> },
    /// One of the component's action props, by position, and every value
    /// it takes.
    Prop { span: Span, prop: usize, arguments: Vec<Expr> },
}

/// What a stack's row or a use gives one prop, read in the component it
/// is written in: the root for a row, the component whose view holds a
/// use.
#[derive(Debug, Clone, PartialEq)]
pub enum Fill {
    /// A value prop: a value of the component it is written in.
    Value(Expr),
    /// An action prop: an action of the component it is written in, by
    /// position, with these values first and the prop's own after them.
    Action { span: Span, action: usize, leading: Vec<Expr> },
    /// An action prop of a use, filled with an action prop of the
    /// component whose view holds it, by position, with these values first
    /// and the prop's own after them. A row never gives one: the root has
    /// no props.
    Prop { span: Span, prop: usize, leading: Vec<Expr> },
    /// An action prop of a row, filled with a request written in place:
    /// the body of an action of its own ([`Request`]).
    Request { span: Span, request: Request },
}
