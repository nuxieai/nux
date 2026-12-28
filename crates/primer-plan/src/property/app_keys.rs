//! Reserved object type and property keys (`64000..=64099`) used by
//! extended Primer styling, overlays, and host escape hatches (`primer-compile`
//! and `primer-web-dom`).
//!
//! These keys sit outside the engine's published schema range and require zero
//! changes to `PLAN_FORMAT_VERSION` (`36`).

/// Child object marking a registered host module tag (e.g. `<nuxie-canvas>`)
/// or external library widget tag attached under its root `LayoutComponent`.
pub const TYPE_HOST_MODULE: u16 = 64000;
/// String constant naming the registered host module or library widget tag.
pub const PROP_HOST_MODULE_TAG: u16 = 64001;
/// Optional unsigned kind marker on [`TYPE_HOST_MODULE`] distinguishing a
/// trusted `[modules]` custom host module (`0`, default when omitted) from an
/// external library host widget declared via `tag <name> host="..."` (`1`).
pub const PROP_HOST_MODULE_KIND: u16 = 64002;

/// Kind values for [`PROP_HOST_MODULE_KIND`].
pub const HOST_MODULE_KIND_CUSTOM: u32 = 0;
pub const HOST_MODULE_KIND_LIBRARY_WIDGET: u32 = 1;

/// Escape hatch identifier on `LayoutCssStyle` (`hatch="selection-bar"`).
pub const PROP_HATCH_NAME: u16 = 64010;
/// Native HTML popover mode on `LayoutCssStyle` (`"auto"` or `"manual"`).
pub const PROP_POPOVER_MODE: u16 = 64011;
/// Native HTML `popovertarget` element id on `LayoutCssStyle`.
pub const PROP_POPOVER_TARGET: u16 = 64012;
/// Native HTML Invoker Commands `commandfor` element id on `LayoutCssStyle`.
pub const PROP_COMMAND_FOR: u16 = 64013;
/// Native HTML Invoker Commands `command` name on `LayoutCssStyle`.
pub const PROP_COMMAND_NAME: u16 = 64014;

/// CSS `cursor` keyword on `LayoutCssStyle`.
pub const PROP_CURSOR_STYLE: u16 = 64020;
/// CSS `font-variant-numeric` keyword (`"normal"` | `"tabular-nums"`) on `LayoutCssStyle`.
pub const PROP_FONT_VARIANT_NUMERIC: u16 = 64022;
/// Boolean marker on `BoxShadow` indicating an `inset` box-shadow.
pub const PROP_BOX_SHADOW_INSET: u16 = 64023;
/// CSS `flex-wrap` keyword (`"nowrap"` | `"wrap"` | `"wrap-reverse"`) on `LayoutCssStyle`.
pub const PROP_FLEX_WRAP: u16 = 64024;
/// CSS `align-content` keyword on `LayoutCssStyle`.
pub const PROP_ALIGN_CONTENT: u16 = 64025;
/// Boolean marker on `ScrollConstraint` indicating a compiler-generated CSS
/// overflow scroll-content wrapper whose active scroll axes and interactivity
/// follow its parent viewport's computed CSS `overflow-x`/`overflow-y`.
pub const PROP_CSS_OVERFLOW_SCROLLER: u16 = 64026;

/// `:hover` `background-color` (ARGB `Color`) on `LayoutCssStyle`.
pub const PROP_HOVER_BACKGROUND_COLOR: u16 = 64030;
/// `:hover` `opacity` (`f32` in `0.0..=1.0`, `-1.0` when unset) on `LayoutCssStyle`.
pub const PROP_HOVER_OPACITY: u16 = 64031;
/// `:hover` text `color` (ARGB `Color`) on `LayoutCssStyle`.
pub const PROP_HOVER_COLOR: u16 = 64032;
/// `:hover` `border-color` (ARGB `Color`) on `LayoutCssStyle`.
pub const PROP_HOVER_BORDER_COLOR: u16 = 64033;

/// `:focus-visible` ring color (ARGB `Color`) on `LayoutCssStyle`.
pub const PROP_FOCUS_RING_COLOR: u16 = 64035;

/// Child object holding one static or reactive `data-*` attribute or host
/// module custom property under its element's root `LayoutComponent`.
pub const TYPE_DATA_ATTR: u16 = 64040;
/// String constant naming the `data-*` attribute or host module prop.
pub const PROP_DATA_ATTR_NAME: u16 = 64041;
/// Static constant or reactive `BindingTargetRow` holding the attribute/prop value.
pub const PROP_DATA_ATTR_VALUE: u16 = 64042;
/// Optional unsigned type tag on [`TYPE_DATA_ATTR`] (`0` string, `1` number,
/// `2` boolean, `3` arbitrary typed Primer value bound directly to the host
/// widget prop getter without HTML attribute stringification).
/// Numbers are stored as full-precision text via `ValueKind::Text` so `f64` integers
/// never lose precision through `f32` engine constants.
pub const PROP_DATA_ATTR_KIND: u16 = 64043;

/// Type tag values for [`PROP_DATA_ATTR_KIND`].
pub const DATA_ATTR_KIND_STRING: u32 = 0;
pub const DATA_ATTR_KIND_NUMBER: u32 = 1;
pub const DATA_ATTR_KIND_BOOL: u32 = 2;
pub const DATA_ATTR_KIND_VALUE: u32 = 3;

/// Runtime SVG `viewBox` + `preserveAspectRatio` metadata attached on the
/// `<svg>` drawing's root `NodeBase` (type key `2`) so `nux-engine` can fit
/// responsive `<svg>`s to their solved content box every layout pass and
/// `primer-web-dom` can emit exact `viewBox` / `preserveAspectRatio` attributes
/// (UNIV-7324).
pub const PROP_SVG_VIEWBOX_X: u16 = 64050;
pub const PROP_SVG_VIEWBOX_Y: u16 = 64051;
pub const PROP_SVG_VIEWBOX_W: u16 = 64052;
pub const PROP_SVG_VIEWBOX_H: u16 = 64053;
/// `0` = Meet (default), `1` = Slice, `2` = Fill (`preserveAspectRatio="none"`).
pub const PROP_SVG_FIT_MODE: u16 = 64054;
/// Normalized alignment in `[0.0, 1.0]` (`0.0` = Min, `0.5` = Mid, `1.0` = Max).
pub const PROP_SVG_ALIGN_X: u16 = 64055;
pub const PROP_SVG_ALIGN_Y: u16 = 64056;
/// `true` on responsive `<svg>` root `NodeBase`s so `nux-engine` refits them to
/// their parent box's solved content rect on layout changes (static fixed-point
/// `<svg>`s omit this flag and retain their compiled transforms).
pub const PROP_SVG_FIT_RUNTIME: u16 = 64057;

pub const SVG_FIT_MODE_MEET: u32 = 0;
pub const SVG_FIT_MODE_SLICE: u32 = 1;
pub const SVG_FIT_MODE_FILL: u32 = 2;

/// Snapped & controlled `<scroll>` properties attached on `ScrollConstraintBase`
/// (type key `521`).
/// `0` = none (default), `1` = page (`±1` page flick cap), `2` = item.
pub const PROP_SCROLL_SNAP_MODE: u16 = 64060;
/// `0` = start (default), `1` = center.
pub const PROP_SCROLL_SNAP_ALIGN: u16 = 64061;
/// Controlled 0-based snap target index (`Number`) written from Primer `index=`.
pub const PROP_SCROLL_TARGET_INDEX: u16 = 64062;
/// Programmatic scroll offset in points (`Number`) written from Primer `scroll-to=`.
pub const PROP_SCROLL_TO: u16 = 64063;

pub const SCROLL_SNAP_NONE: u32 = 0;
pub const SCROLL_SNAP_PAGE: u32 = 1;
pub const SCROLL_SNAP_ITEM: u32 = 2;

pub const SCROLL_SNAP_ALIGN_START: u32 = 0;
pub const SCROLL_SNAP_ALIGN_CENTER: u32 = 1;

/// Declarative focus & anchored overlay properties (`64070..=64077`) attached
/// on `LayoutComponent` (`409`).
/// Desired focus boolean written from Primer `focus=<bool>` on focusable controls.
pub const PROP_CONTROL_FOCUS: u16 = 64070;
/// Live anchor `LayoutComponent` object reference written by `nux-scene-driver`
/// on an anchored `overlay` box.
pub const PROP_OVERLAY_ANCHOR: u16 = 64071;
/// Preferred `OverlayPlacement` discriminant (`0..=11`) on an `overlay` box.
pub const PROP_OVERLAY_PLACEMENT: u16 = 64072;
/// Gap in points between anchor edge and overlay edge (`Number`, default `8.0`).
pub const PROP_OVERLAY_OFFSET: u16 = 64073;
/// Whether an `overlay` auto-flips and clamps within safe viewport bounds (`Bool`).
pub const PROP_OVERLAY_FLIP: u16 = 64074;
/// Whether an `overlay` traps keyboard focus while mounted (`Bool`).
pub const PROP_OVERLAY_TRAP_FOCUS: u16 = 64075;
/// Whether an `overlay` declared a `dismiss=` action handler (`Bool`).
pub const PROP_OVERLAY_HAS_DISMISS: u16 = 64076;
/// Marks a built-in focusable control (`input`, `button`, `toggle`, `slider`, `select`) (`Bool`).
pub const PROP_CONTROL_FOCUSABLE: u16 = 64077;
