//! CSS stylesheet generator: lowers `PRMP` layout, typography, paint,
//! border, shadow, gradient, transition (including sampled CSS `linear(...)`
//! spring curves), `:active` press states, and `@keyframes` into a compact,
//! deduplicated stylesheet.

use std::collections::BTreeMap;
use core::fmt::Write as _;

use primer_plan::{
    BindingId, ConstantRow, ElementId, ElementObjectRow, ElementRow, EngineValue, RowId, Tables,
};

use crate::emit_view::is_explicit_scroll_element;
use crate::json::{css_color, js_number};
use crate::keys;

/// Deterministic, CSS-safe `font-family` token for a packaged `SceneAsset::Font`.
/// Packaged `@font-face` rules are intentionally omitted from `stylesCss`; hosts
/// verify packaged font bytes against the signed manifest before registering
/// `new FontFace(family, bytes)` at runtime.
///
/// When a 64-char hex SHA-256 `asset_sha256` is supplied, a 16-char lowercase
/// hex content digest suffix is appended (`nux-font-<path_hash>-<digest16>`) so
/// multiple Experiences mounted in the same document that package the same font
/// path with different bytes never collide in `document.fonts`.
pub fn packaged_font_family(path: &str, asset_sha256: Option<&str>) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    if let Some(digest) = asset_sha256 {
        let trimmed = digest.trim();
        if trimmed.len() == 64
            && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
            && let Some(prefix) = trimmed.get(..16)
        {
            let short = prefix.to_ascii_lowercase();
            return format!("nux-font-{hash:016x}-{short}");
        }
    }
    format!("nux-font-{hash:016x}")
}

/// Collects deduplicated static classes and `@keyframes` rules for a plan.
#[derive(Default)]
pub struct CssEmitter {
    class_map: BTreeMap<(String, String, String, String, String, Option<&'static str>, bool), String>,
    rules: Vec<String>,
    keyframes: Vec<String>,
    asset_digests: BTreeMap<String, String>,
}

impl CssEmitter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_asset_digests(asset_digests: BTreeMap<String, String>) -> Self {
        Self {
            asset_digests,
            ..Self::default()
        }
    }

    /// Extracts static CSS declarations for `element` and returns a deduplicated
    /// `.pr-s{n}` class name if the element has any authored styles.
    pub fn class_for_element(&mut self, tables: &Tables, element_id: ElementId) -> Option<String> {
        self.class_for_element_with_options(tables, element_id, &[], false)
    }

    /// Extracts CSS declarations for `element`, including `:hover`, `:active`,
    /// `:focus-visible`, and closed-overlay rules (`popover` / modal `<dialog>`).
    pub fn class_for_element_with_options(
        &mut self,
        tables: &Tables,
        element_id: ElementId,
        bindings: &[BindingId],
        is_modal_dialog: bool,
    ) -> Option<String> {
        let element = tables.elements.get(element_id.index())?;
        let objects = element_objects(tables, element);
        let overlay_hide: Option<&'static str> = {
            let has_popover = objects
                .iter()
                .find(|o| o.kind == keys::TYPE_LAYOUT_CSS_STYLE && o.parent == Some(0))
                .and_then(|o| find_text(tables, object_constants(tables, o), keys::PROP_POPOVER_MODE))
                .is_some();
            if has_popover {
                Some(":not(:popover-open)")
            } else if is_modal_dialog {
                Some(":not([open])")
            } else {
                None
            }
        };
        let (
            base_decls,
            hover_decls,
            active_decls,
            focus_decls,
            snap_child_decls,
            has_packaged_font,
            has_backdrop_filter,
        ) = extract_element_css(tables, objects, bindings, &self.asset_digests);
        if base_decls.is_empty()
            && hover_decls.is_empty()
            && active_decls.is_empty()
            && focus_decls.is_empty()
            && snap_child_decls.is_empty()
            && overlay_hide.is_none()
            && !has_backdrop_filter
        {
            return None;
        }
        let key = (
            base_decls.clone(),
            hover_decls.clone(),
            active_decls.clone(),
            focus_decls.clone(),
            snap_child_decls.clone(),
            overlay_hide,
            has_backdrop_filter,
        );
        if let Some(existing) = self.class_map.get(&key) {
            return Some(existing.clone());
        }
        // Elements referencing packaged fonts receive a content-hashed class name
        // (`.pr-sf-<hash>`) derived from the full rule (including the digest-suffixed
        // `font-family`), so multiple hosted Experiences mounted into the same
        // document with unscoped `<link rel="stylesheet" integrity>` never collide
        // on sequential `.pr-s{n}` selectors.
        let class_name = if has_packaged_font {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for part in [
                base_decls.as_bytes(),
                &[0u8],
                hover_decls.as_bytes(),
                &[0u8],
                active_decls.as_bytes(),
                &[0u8],
                focus_decls.as_bytes(),
                &[0u8],
                snap_child_decls.as_bytes(),
                &[0u8],
                overlay_hide.unwrap_or("").as_bytes(),
                &[u8::from(has_backdrop_filter)],
            ] {
                for byte in part {
                    hash ^= u64::from(*byte);
                    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
            format!("pr-sf-{hash:016x}")
        } else {
            format!("pr-s{}", self.class_map.len())
        };
        let selector = if has_packaged_font {
            // Boost specificity to (0, 2, 0) so packaged font rules strictly beat
            // shared `.pr-btn { font: inherit; }` (0, 1, 0) resets injected by later
            // hosted Experience stylesheets in the same document.
            format!(".{class_name}.{class_name}")
        } else {
            format!(".{class_name}")
        };
        let mut rule = String::new();
        if !base_decls.is_empty() {
            let _ = writeln!(rule, "{selector} {{ {base_decls} }}");
        }
        if let Some(pseudo) = overlay_hide {
            let _ = writeln!(rule, "{selector}{pseudo} {{ display: none; }}");
        }
        if !hover_decls.is_empty() {
            let _ = writeln!(rule, "{selector}:hover {{ {hover_decls} }}");
        }
        if !active_decls.is_empty() {
            let _ = writeln!(rule, "{selector}:active {{ {active_decls} }}");
        }
        if !focus_decls.is_empty() {
            let _ = writeln!(rule, "{selector}:focus-visible {{ {focus_decls} }}");
        }
        if !snap_child_decls.is_empty() {
            let _ = writeln!(
                rule,
                "{selector} > :not(:only-child), {selector} > :only-child > * {{ {snap_child_decls} }}"
            );
        }
        if has_backdrop_filter {
            let _ = writeln!(
                rule,
                "@media (prefers-reduced-transparency: reduce) {{ {selector} {{ backdrop-filter: none !important; -webkit-backdrop-filter: none !important; }} }}"
            );
        }
        self.rules.push(rule);
        self.class_map.insert(key, class_name.clone());
        Some(class_name)
    }

    /// Emits `@keyframes` rules from `Tables::motions` and `Tables::exit_animations`.
    pub fn emit_motion_keyframes(&mut self, tables: &Tables) {
        for (idx, motion) in tables.motions.iter().enumerate() {
            let start = motion.parts.start as usize;
            let end = motion.parts.end().unwrap_or(motion.parts.start) as usize;
            let Some(parts) = tables.motion_parts.get(start..end) else {
                continue;
            };
            if let Some(kf) = build_keyframes(
                tables,
                &format!("pr-kf-m{idx}"),
                parts.iter().map(|p| (p.kind, slice_constants(&tables.motion_constants, p.constants))),
            ) {
                self.keyframes.push(kf);
            }
        }
        for (idx, exit) in tables.exit_animations.iter().enumerate() {
            let start = exit.objects.start as usize;
            let end = exit.objects.end().unwrap_or(exit.objects.start) as usize;
            let Some(objs) = tables.exit_objects.get(start..end) else {
                continue;
            };
            if let Some(kf) = build_keyframes(
                tables,
                &format!("pr-kf-x{idx}"),
                objs.iter().map(|o| (o.kind, slice_constants(&tables.exit_constants, o.constants))),
            ) {
                self.keyframes.push(kf);
            }
        }
        for (idx, follow) in tables.follows.iter().enumerate() {
            if !matches!(follow.source, primer_plan::FollowRef::Presentation) {
                continue;
            }
            let t_start = follow.targets.start as usize;
            let t_end = follow.targets.end().unwrap_or(follow.targets.start) as usize;
            let p_start = follow.parts.start as usize;
            let p_end = follow.parts.end().unwrap_or(follow.parts.start) as usize;
            let (Some(targets), Some(parts)) = (
                tables.follow_targets.get(t_start..t_end),
                tables.follow_parts.get(p_start..p_end),
            ) else {
                continue;
            };
            emit_follow_keyframes(
                tables,
                idx,
                targets,
                parts.iter().map(|p| (p.kind, slice_constants(&tables.follow_constants, p.constants))),
                &mut self.keyframes,
            );
        }
    }

    /// Produces the full stylesheet string (base rules + deduplicated classes + `@keyframes`).
    pub fn finish(&self) -> String {
        let mut out = String::from(BASE_STYLESHEET);
        for rule in &self.rules {
            out.push_str(rule);
        }
        for kf in &self.keyframes {
            out.push_str(kf);
        }
        out
    }
}

const BASE_STYLESHEET: &str = "\
:root{color-scheme:light dark;--pr-bg:light-dark(#ffffff,#0e1111);--pr-fg:light-dark(#16211d,#eef3f1);--pr-muted:light-dark(#5b6863,#9aa8a3);--pr-accent:light-dark(#0a7f5a,#34d399)}\n\
.pr-root{box-sizing:border-box;font-family:system-ui,-apple-system,BlinkMacSystemFont,\"Segoe UI\",Roboto,sans-serif;font-size:1rem;color:var(--pr-fg);padding-top:env(safe-area-inset-top,0px);padding-right:env(safe-area-inset-right,0px);padding-bottom:env(safe-area-inset-bottom,0px);padding-left:env(safe-area-inset-left,0px)}\n\
.pr-root *,.pr-root *::before,.pr-root *::after{box-sizing:border-box}\n\
.pr-col,.pr-box{display:flex;flex-direction:column}\n\
.pr-row{display:flex;flex-direction:row}\n\
.pr-stack{position:relative;display:flex;flex-direction:column}\n\
.pr-scroll{overflow-y:auto;-webkit-overflow-scrolling:touch}\n\
.pr-spacer{flex:1 1 0%}\n\
.pr-btn{display:inline-flex;flex-direction:column;align-items:center;justify-content:center;cursor:pointer;font:inherit;color:inherit;transition:transform 120ms ease,opacity 120ms ease}\n\
.pr-btn:active{transform:scale(0.98)}\n\
.pr-btn:disabled,.pr-input:disabled,.pr-toggle:disabled,.pr-slider:disabled,.pr-select:disabled{opacity:0.45;cursor:not-allowed}\n\
.pr-input::placeholder{color:color-mix(in srgb,currentcolor 33%,transparent)}\n\
.pr-toggle:checked{accent-color:var(--pr-accent)}\n\
.pr-progress {position:relative;overflow:hidden;height:8px;border-radius:9999px;background-color:color-mix(in srgb,currentcolor 16%,transparent)}\n\
.pr-progress-fill {height:100%;border-radius:inherit;background-color:var(--pr-accent)}\n\
.pr-overlay{margin:0;padding:0;border:none;background:transparent;overflow:visible;color:inherit}\n\
.pr-island{position:relative;overflow:hidden}\n\
.pr-route-stack{position:relative;width:100%;min-height:100%}\n\
.pr-route-layer{position:relative;width:100%}\n\
.pr-pres-sheet{border-top-left-radius:16px;border-top-right-radius:16px}\n\
.pr-root [hidden]{display:none !important}\n\
@media (prefers-reduced-motion:reduce){.pr-root *,.pr-root *::before,.pr-root *::after{transition-duration:0ms !important;animation-duration:0ms !important}}\n";

fn element_objects<'a>(tables: &'a Tables, element: &ElementRow) -> &'a [ElementObjectRow] {
    let start = element.objects.start as usize;
    let end = element.objects.end().unwrap_or(element.objects.start) as usize;
    tables.element_objects.get(start..end).unwrap_or(&[])
}

fn object_constants<'a>(tables: &'a Tables, obj: &ElementObjectRow) -> &'a [ConstantRow] {
    let start = obj.constants.start as usize;
    let end = obj.constants.end().unwrap_or(obj.constants.start) as usize;
    tables.constants.get(start..end).unwrap_or(&[])
}

fn slice_constants<Id: RowId>(pool: &[ConstantRow], range: primer_plan::Rows<Id>) -> &[ConstantRow] {
    let start = range.start as usize;
    let end = range.end().unwrap_or(range.start) as usize;
    pool.get(start..end).unwrap_or(&[])
}

fn has_binding_named(tables: &Tables, bindings: &[BindingId], wanted: &str) -> bool {
    bindings.iter().any(|b_id| {
        tables
            .bindings
            .get(b_id.index())
            .and_then(|b| tables.string(b.key))
            == Some(wanted)
    })
}

pub(crate) fn f32_to_clean_f64(v: f32) -> f64 {
    if v == 0.0 {
        return 0.0;
    }
    v.to_string().parse::<f64>().unwrap_or(f64::from(v))
}

fn extract_element_css(
    tables: &Tables,
    objects: &[ElementObjectRow],
    bindings: &[BindingId],
    asset_digests: &BTreeMap<String, String>,
) -> (String, String, String, String, String, bool, bool) {
    let mut base: Vec<String> = Vec::new();
    let mut hover: Vec<String> = Vec::new();
    let mut active: Vec<String> = Vec::new();
    let mut focus_visible: Vec<String> = Vec::new();
    let mut snap_child: Vec<String> = Vec::new();
    let mut transitions: Vec<String> = Vec::new();
    let mut resting_opacity: f32 = 1.0;
    let mut has_packaged_font = false;
    let is_scroll_container = is_explicit_scroll_element(tables, objects);

    let reactive_bg = has_binding_named(tables, bindings, "background-color");
    let reactive_opacity = has_binding_named(tables, bindings, "opacity");
    let reactive_color = has_binding_named(tables, bindings, "color");
    let reactive_border_color = has_binding_named(tables, bindings, "border-color");
    let reactive_box_shadow = has_binding_named(tables, bindings, "box-shadow");
    let reactive_filter = has_binding_named(tables, bindings, "filter");
    let reactive_backdrop_filter = has_binding_named(tables, bindings, "backdrop-filter");
    let reactive_hover_bg = has_binding_named(tables, bindings, "hover-background-color");
    let reactive_hover_opacity = has_binding_named(tables, bindings, "hover-opacity");
    let reactive_hover_color = has_binding_named(tables, bindings, "hover-color");
    let reactive_hover_border = has_binding_named(tables, bindings, "hover-border-color");
    let reactive_active_bg = has_binding_named(tables, bindings, "active-background-color");
    let reactive_active_opacity = has_binding_named(tables, bindings, "active-opacity");
    let reactive_active_scale = has_binding_named(tables, bindings, "active-press-scale");
    let reactive_focus_ring = has_binding_named(tables, bindings, "focus-ring-color");

    for (pos, obj) in objects.iter().enumerate() {
        let consts = object_constants(tables, obj);
        match obj.kind {
            keys::TYPE_LAYOUT_COMPONENT => {
                for c in consts {
                    if c.property == keys::PROP_OPACITY {
                        if let EngineValue::Number(v) = c.value {
                            resting_opacity = v;
                            if (v - 1.0).abs() > f32::EPSILON {
                                base.push(format!("opacity: {};", js_number(f64::from(v))));
                            }
                        }
                    } else if c.property == keys::PROP_LAYOUT_CLIP {
                        if let EngineValue::Bool(true) = c.value {
                            base.push("overflow: hidden;".to_owned());
                        }
                    }
                }
            }
            keys::TYPE_LAYOUT_CSS_STYLE if obj.parent == Some(0) => {
                extract_layout_css(
                    tables,
                    consts,
                    &mut base,
                    &mut hover,
                    &mut active,
                    &mut focus_visible,
                    resting_opacity,
                    is_scroll_container,
                    ReactivePseudoFlags {
                        reactive_bg,
                        reactive_opacity,
                        reactive_color,
                        reactive_border_color,
                        reactive_hover_bg,
                        reactive_hover_opacity,
                        reactive_hover_color,
                        reactive_hover_border,
                        reactive_active_bg,
                        reactive_active_opacity,
                        reactive_active_scale,
                        reactive_focus_ring,
                    },
                );
            }
            keys::TYPE_LAYOUT_COMPONENT_STYLE => {
                extract_corner_radii(consts, &mut base);
            }
            keys::TYPE_SCROLL_CONSTRAINT => {
                let snap_mode = find_uint(consts, keys::PROP_SCROLL_SNAP_MODE).unwrap_or(0);
                if snap_mode != keys::SCROLL_SNAP_NONE {
                    let dir = find_uint(consts, keys::PROP_DRAG_DIRECTION).unwrap_or(1);
                    let axis = if dir == 0 { "x" } else { "y" };
                    base.push(format!("scroll-snap-type: {axis} mandatory;"));
                    let align = match find_uint(consts, keys::PROP_SCROLL_SNAP_ALIGN).unwrap_or(0) {
                        keys::SCROLL_SNAP_ALIGN_CENTER => "center",
                        _ => "start",
                    };
                    snap_child.push(format!("scroll-snap-align: {align};"));
                    if snap_mode == keys::SCROLL_SNAP_PAGE {
                        snap_child.push("scroll-snap-stop: always;".to_owned());
                    }
                }
            }
            keys::TYPE_SOLID_COLOR => {
                if let Some(color) = find_color(consts, keys::PROP_SOLID_COLOR_VALUE) {
                    let parent_kind = obj.parent.and_then(|p| objects.get(p as usize)).map(|o| o.kind);
                    match parent_kind {
                        Some(keys::TYPE_FILL) => {
                            // Check if this Fill is under a BoxShadow or directly under LayoutComponent.
                            let fill_parent = obj
                                .parent
                                .and_then(|p| objects.get(p as usize))
                                .and_then(|f| f.parent);
                            if fill_parent == Some(0) && !has_child_of_kind(objects, obj.parent.unwrap_or(0), keys::TYPE_FEATHER) {
                                base.push(format!("background-color: {};", css_color(color)));
                            }
                        }
                        Some(keys::TYPE_STROKE) => {
                            base.push(format!("border-color: {};", css_color(color)));
                        }
                        Some(keys::TYPE_TEXT_STYLE_PAINT) => {
                            base.push(format!("color: {};", css_color(color)));
                        }
                        _ => {}
                    }
                }
            }
            keys::TYPE_BOX_BORDER => {
                if let Some(style) = find_uint(consts, keys::PROP_BOX_BORDER_STYLE) {
                    let word = match style {
                        1 => "dashed",
                        2 => "dotted",
                        _ => "solid",
                    };
                    // Emit the zero-width reset before any per-side widths from
                    // `extract_layout_css` so static `border-*-width` declarations win
                    // while unspecified sides stay 0 instead of browser `medium`.
                    base.insert(0, "border-width: 0;".to_owned());
                    base.push(format!("border-style: {word};"));
                }
            }
            keys::TYPE_BOX_FILTER => {
                if !reactive_filter {
                    let drop_color = find_color(consts, keys::PROP_FILTER_DROP_SHADOW_COLOR).unwrap_or(0);
                    let drop_shadow = ((drop_color >> 24) > 0).then(|| primer_plan::property::filter::DropShadow {
                        offset_x: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_DROP_SHADOW_OFFSET_X).unwrap_or(0.0)),
                        offset_y: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_DROP_SHADOW_OFFSET_Y).unwrap_or(0.0)),
                        blur: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_DROP_SHADOW_BLUR).unwrap_or(0.0)),
                        color: css_color(drop_color),
                    });
                    let ef = primer_plan::property::filter::ElementFilter {
                        blur: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_BLUR).unwrap_or(0.0)),
                        brightness: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_BRIGHTNESS).unwrap_or(1.0)),
                        contrast: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_CONTRAST).unwrap_or(1.0)),
                        saturate: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_SATURATE).unwrap_or(1.0)),
                        grayscale: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_GRAYSCALE).unwrap_or(0.0)),
                        hue_rotate: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_HUE_ROTATE).unwrap_or(0.0)),
                        sepia: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_SEPIA).unwrap_or(0.0)),
                        invert: f32_to_clean_f64(find_number(consts, keys::PROP_FILTER_INVERT).unwrap_or(0.0)),
                        drop_shadow,
                    };
                    if !ef.is_identity() {
                        base.push(format!("filter: {};", primer_plan::property::filter::text_filter(&ef)));
                    }
                }
                if !reactive_backdrop_filter {
                    let bf = primer_plan::property::filter::BackdropFilter {
                        blur: f32_to_clean_f64(find_number(consts, keys::PROP_BACKDROP_BLUR).unwrap_or(0.0)),
                        brightness: f32_to_clean_f64(find_number(consts, keys::PROP_BACKDROP_BRIGHTNESS).unwrap_or(1.0)),
                        contrast: f32_to_clean_f64(find_number(consts, keys::PROP_BACKDROP_CONTRAST).unwrap_or(1.0)),
                        saturate: f32_to_clean_f64(find_number(consts, keys::PROP_BACKDROP_SATURATE).unwrap_or(1.0)),
                    };
                    if !bf.is_identity() {
                        let css = primer_plan::property::filter::text_backdrop_filter(&bf);
                        base.push(format!("backdrop-filter: {css}; -webkit-backdrop-filter: {css};"));
                    }
                }
            }
            keys::TYPE_FEATHER => {
                if !reactive_box_shadow {
                    let ox = find_number(consts, keys::PROP_FEATHER_OFFSET_X).unwrap_or(0.0);
                    let oy = find_number(consts, keys::PROP_FEATHER_OFFSET_Y).unwrap_or(0.0);
                    let blur = find_number(consts, keys::PROP_FEATHER_STRENGTH).unwrap_or(0.0);
                    let spread = find_child_number(tables, objects, pos as u32, keys::TYPE_BOX_SHADOW, keys::PROP_BOX_SHADOW_SPREAD)
                        .unwrap_or(0.0);
                    let inset = find_child_bool(tables, objects, pos as u32, keys::TYPE_BOX_SHADOW, keys::PROP_BOX_SHADOW_INSET)
                        == Some(true);
                    let color = obj
                        .parent
                        .and_then(|p| find_child_color(tables, objects, p, keys::TYPE_SOLID_COLOR, keys::PROP_SOLID_COLOR_VALUE))
                        .unwrap_or(0x4000_0000);
                    let inset_prefix = if inset { "inset " } else { "" };
                    base.push(format!(
                        "box-shadow: {inset_prefix}{}px {}px {}px {}px {};",
                        js_number(f64::from(ox)),
                        js_number(f64::from(oy)),
                        js_number(f64::from(blur)),
                        js_number(f64::from(spread)),
                        css_color(color),
                    ));
                }
            }
            keys::TYPE_LINEAR_GRADIENT => {
                let angle = find_child_number(tables, objects, pos as u32, keys::TYPE_BOX_GRADIENT, keys::PROP_BOX_GRADIENT_ANGLE)
                    .unwrap_or(180.0);
                let stops = collect_gradient_stops(tables, objects, pos as u32);
                if !stops.is_empty() {
                    base.push(format!(
                        "background-image: linear-gradient({}deg, {});",
                        js_number(f64::from(angle)),
                        stops.join(", ")
                    ));
                }
            }
            keys::TYPE_RADIAL_GRADIENT => {
                let stops = collect_gradient_stops(tables, objects, pos as u32);
                if !stops.is_empty() {
                    base.push(format!("background-image: radial-gradient({});", stops.join(", ")));
                }
            }
            keys::TYPE_TEXT => {
                if let Some(align) = find_uint(consts, keys::PROP_TEXT_ALIGN) {
                    let word = match align {
                        1 => "right",
                        2 => "center",
                        _ => "left",
                    };
                    base.push(format!("text-align: {word};"));
                }
                if find_uint(consts, keys::PROP_TEXT_OVERFLOW) == Some(3) {
                    base.push("text-overflow: ellipsis; overflow: hidden;".to_owned());
                }
                if find_uint(consts, keys::PROP_TEXT_WRAP) == Some(1) {
                    base.push("white-space: nowrap;".to_owned());
                }
            }
            keys::TYPE_TEXT_STYLE_PAINT => {
                if let Some(asset_path) = find_asset(tables, consts, keys::PROP_TEXT_STYLE_FONT_ASSET_ID)
                    && tables.assets.iter().any(|a| {
                        matches!(a, primer_plan::SceneAsset::Font { path } if path == asset_path)
                    })
                {
                    let family = packaged_font_family(
                        asset_path,
                        asset_digests.get(asset_path).map(String::as_str),
                    );
                    has_packaged_font = true;
                    base.push(format!(
                        "font-family: \"{family}\", system-ui, -apple-system, BlinkMacSystemFont, \"Segoe UI\", Roboto, sans-serif;"
                    ));
                }
                if let Some(size) = find_number(consts, keys::PROP_TEXT_STYLE_FONT_SIZE) {
                    if size > 0.0 {
                        base.push(format!("font-size: {}px;", js_number(f64::from(size))));
                    }
                }
                if let Some(lh) = find_number(consts, keys::PROP_TEXT_STYLE_LINE_HEIGHT) {
                    if lh > 0.0 {
                        base.push(format!("line-height: {}px;", js_number(f64::from(lh))));
                    }
                }
                if let Some(ls) = find_number(consts, keys::PROP_TEXT_STYLE_LETTER_SPACING) {
                    if ls.abs() > f32::EPSILON {
                        base.push(format!("letter-spacing: {}px;", js_number(f64::from(ls))));
                    }
                }
            }
            keys::TYPE_TEXT_STYLE_AXIS => {
                if find_uint(consts, keys::PROP_TEXT_AXIS_TAG) == Some(keys::AXIS_WGHT) {
                    if let Some(w) = find_number(consts, keys::PROP_TEXT_AXIS_VALUE) {
                        base.push(format!("font-weight: {};", js_number(f64::from(w.round()))));
                    }
                }
            }
            keys::TYPE_TEXT_STYLE_DECORATION => {
                if let Some(line) = find_uint(consts, keys::PROP_TEXT_DECORATION_LINE) {
                    let word = match line {
                        1 => "underline",
                        2 => "line-through",
                        _ => "none",
                    };
                    base.push(format!("text-decoration: {word};"));
                }
            }
            keys::TYPE_TEXT_STYLE_CSS_TEXT => {
                if let Some(tt) = find_uint(consts, keys::PROP_TEXT_CSS_TRANSFORM) {
                    let word = match tt {
                        1 => "uppercase",
                        2 => "lowercase",
                        3 => "capitalize",
                        _ => "none",
                    };
                    if word != "none" {
                        base.push(format!("text-transform: {word};"));
                    }
                }
                if find_uint(consts, keys::PROP_TEXT_CSS_WHITE_SPACE) == Some(4) {
                    base.push("white-space: nowrap;".to_owned());
                }
            }
            keys::TYPE_PROPERTY_TRANSITION => {
                if let Some(tr) = extract_transition(tables, objects, consts)
                    && !transitions.contains(&tr)
                {
                    transitions.push(tr);
                }
            }
            _ => {}
        }
    }

    if !transitions.is_empty() {
        base.push(format!("transition: {};", transitions.join(", ")));
    }

    let has_backdrop_filter = reactive_backdrop_filter || base.iter().any(|d| d.contains("backdrop-filter:"));

    (
        join_dedup_decls(&base),
        join_dedup_decls(&hover),
        join_dedup_decls(&active),
        join_dedup_decls(&focus_visible),
        join_dedup_decls(&snap_child),
        has_packaged_font,
        has_backdrop_filter,
    )
}

/// Splits a declaration entry on unquoted `;` boundaries.
fn split_css_decls(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;
    for (idx, b) in input.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = in_quote {
            if b == b'\\' {
                escaped = true;
            } else if b == q {
                in_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            in_quote = Some(b);
        } else if b == b';' {
            if let Some(chunk) = input.get(start..idx) {
                let trimmed = chunk.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed);
                }
            }
            start = idx.saturating_add(1);
        }
    }
    if let Some(tail) = input.get(start..) {
        let trimmed = tail.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed);
        }
    }
    parts
}

/// Joins CSS declarations while dropping earlier declarations for the same
/// property name that are superseded by a later declaration (respecting
/// `!important` precedence and preserving exact cascade order).
fn join_dedup_decls(decls: &[String]) -> String {
    let mut items: Vec<(&str, Option<&str>, bool)> = Vec::new();
    for entry in decls {
        for decl in split_css_decls(entry) {
            let (prop, is_important) = match decl.split_once(':') {
                Some((p, val)) => (
                    Some(p.trim()),
                    val.trim_end().ends_with("!important"),
                ),
                None => (None, false),
            };
            items.push((decl, prop, is_important));
        }
    }
    let mut keep = vec![true; items.len()];
    let mut seen_normal: BTreeMap<&str, bool> = BTreeMap::new();
    let mut seen_important: BTreeMap<&str, bool> = BTreeMap::new();
    for (idx, &(_, prop, is_important)) in items.iter().enumerate().rev() {
        let Some(prop_name) = prop else {
            continue;
        };
        if seen_important.contains_key(prop_name) {
            if let Some(slot) = keep.get_mut(idx) {
                *slot = false;
            }
        } else if is_important {
            seen_important.insert(prop_name, true);
        } else if seen_normal.contains_key(prop_name) {
            if let Some(slot) = keep.get_mut(idx) {
                *slot = false;
            }
        } else {
            seen_normal.insert(prop_name, true);
        }
    }
    let mut out = String::new();
    for (idx, &(decl, _, _)) in items.iter().enumerate() {
        if !keep.get(idx).copied().unwrap_or(false) {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(decl);
        out.push(';');
    }
    out
}

#[derive(Clone, Copy)]
struct ReactivePseudoFlags {
    reactive_bg: bool,
    reactive_opacity: bool,
    reactive_color: bool,
    reactive_border_color: bool,
    reactive_hover_bg: bool,
    reactive_hover_opacity: bool,
    reactive_hover_color: bool,
    reactive_hover_border: bool,
    reactive_active_bg: bool,
    reactive_active_opacity: bool,
    reactive_active_scale: bool,
    reactive_focus_ring: bool,
}

#[allow(clippy::too_many_arguments)]
fn extract_layout_css(
    tables: &Tables,
    consts: &[ConstantRow],
    base: &mut Vec<String>,
    hover: &mut Vec<String>,
    active: &mut Vec<String>,
    focus_visible: &mut Vec<String>,
    resting_opacity: f32,
    is_scroll_container: bool,
    flags: ReactivePseudoFlags,
) {
    let mut map: BTreeMap<u16, &EngineValue> = BTreeMap::new();
    for c in consts {
        map.insert(c.property, &c.value);
    }

    let get_u = |k: u16| match map.get(&k) {
        Some(EngineValue::Unsigned(v)) => Some(*v),
        _ => None,
    };
    let get_f = |k: u16| match map.get(&k) {
        Some(EngineValue::Number(v)) => Some(*v),
        _ => None,
    };
    let get_c = |k: u16| match map.get(&k) {
        Some(EngineValue::Color(v)) => Some(*v),
        _ => None,
    };
    let get_t = |k: u16| match map.get(&k) {
        Some(EngineValue::Text(id)) => tables.string(*id),
        _ => None,
    };

    if let Some(d) = get_u(keys::PROP_CSS_DISPLAY) {
        let word = match d {
            0 => "block",
            1 => "flex",
            3 => "none",
            4 => "flow-root",
            _ => "",
        };
        if !word.is_empty() {
            base.push(format!("display: {word};"));
        }
    }
    if let Some(dir) = get_u(keys::PROP_CSS_FLEX_DIRECTION) {
        let word = match dir {
            0 => "row",
            1 => "row-reverse",
            2 => "column",
            3 => "column-reverse",
            _ => "",
        };
        if !word.is_empty() {
            base.push(format!("flex-direction: {word};"));
        }
    }
    if let Some(jc) = get_u(keys::PROP_CSS_JUSTIFY_CONTENT) {
        let word = match jc {
            3 => "flex-start",
            4 => "flex-end",
            5 => "center",
            7 => "space-between",
            8 => "space-evenly",
            9 => "space-around",
            _ => "",
        };
        if !word.is_empty() {
            base.push(format!("justify-content: {word};"));
        }
    }
    if let Some(ai) = get_u(keys::PROP_CSS_ALIGN_ITEMS) {
        let word = match ai {
            4 => "flex-start",
            5 => "flex-end",
            8 => "center",
            9 => "baseline",
            10 => "stretch",
            _ => "",
        };
        if !word.is_empty() {
            base.push(format!("align-items: {word};"));
        }
    }
    if let Some(als) = get_u(keys::PROP_CSS_ALIGN_SELF) {
        let word = match als {
            4 => "flex-start",
            5 => "flex-end",
            8 => "center",
            9 => "baseline",
            10 => "stretch",
            _ => "",
        };
        if !word.is_empty() {
            base.push(format!("align-self: {word};"));
        }
    }
    if let Some(pos) = get_u(keys::PROP_CSS_POSITION) {
        match pos {
            1 => base.push("position: relative;".to_owned()),
            2 => base.push("position: absolute;".to_owned()),
            _ => {}
        }
    }
    if get_u(keys::PROP_CSS_Z_INDEX_KIND) == Some(1) {
        if let Some(z) = get_f(keys::PROP_CSS_Z_INDEX) {
            base.push(format!("z-index: {};", js_number(f64::from(z.round()))));
        }
    }
    if let Some(fg) = get_f(keys::PROP_CSS_FLEX_GROW) {
        if fg > 0.0 {
            base.push(format!("flex-grow: {};", js_number(f64::from(fg))));
        }
    }
    if let Some(fs) = get_f(keys::PROP_CSS_FLEX_SHRINK) {
        if (fs - 1.0).abs() > f32::EPSILON {
            base.push(format!("flex-shrink: {};", js_number(f64::from(fs))));
        }
    }
    if get_u(keys::PROP_CSS_FLEX_BASIS_KIND) == Some(7) {
        let pct = get_f(keys::PROP_CSS_FLEX_BASIS_PERCENT).unwrap_or(0.0);
        base.push(format!("flex-basis: {}%;", js_number(f64::from(pct))));
    } else if let Some(b) = get_f(keys::PROP_CSS_FLEX_BASIS) {
        if b > 0.0 {
            base.push(format!("flex-basis: {}px;", js_number(f64::from(b))));
        }
    }
    if let Some(ar) = get_f(keys::PROP_CSS_ASPECT_RATIO) {
        if ar > 0.0 {
            base.push(format!("aspect-ratio: {};", js_number(f64::from(ar))));
        }
    }

    // Width / Height / Min / Max
    push_sized_dim("width", get_u(keys::PROP_CSS_WIDTH_KIND), get_f(keys::PROP_CSS_WIDTH), get_f(keys::PROP_CSS_WIDTH_PERCENT), base);
    push_sized_dim("height", get_u(keys::PROP_CSS_HEIGHT_KIND), get_f(keys::PROP_CSS_HEIGHT), get_f(keys::PROP_CSS_HEIGHT_PERCENT), base);
    push_limit_dim("min-width", get_u(keys::PROP_CSS_MIN_WIDTH_KIND), get_f(keys::PROP_CSS_MIN_WIDTH), get_f(keys::PROP_CSS_MIN_WIDTH_PERCENT), base);
    push_limit_dim("min-height", get_u(keys::PROP_CSS_MIN_HEIGHT_KIND), get_f(keys::PROP_CSS_MIN_HEIGHT), get_f(keys::PROP_CSS_MIN_HEIGHT_PERCENT), base);
    push_limit_dim("max-width", get_u(keys::PROP_CSS_MAX_WIDTH_KIND), get_f(keys::PROP_CSS_MAX_WIDTH), get_f(keys::PROP_CSS_MAX_WIDTH_PERCENT), base);
    push_limit_dim("max-height", get_u(keys::PROP_CSS_MAX_HEIGHT_KIND), get_f(keys::PROP_CSS_MAX_HEIGHT), get_f(keys::PROP_CSS_MAX_HEIGHT_PERCENT), base);

    // Insets
    push_inset("top", get_u(keys::PROP_CSS_INSET_TOP_KIND), get_f(keys::PROP_CSS_INSET_TOP), get_f(keys::PROP_CSS_INSET_TOP_PERCENT), base);
    push_inset("right", get_u(keys::PROP_CSS_INSET_RIGHT_KIND), get_f(keys::PROP_CSS_INSET_RIGHT), get_f(keys::PROP_CSS_INSET_RIGHT_PERCENT), base);
    push_inset("bottom", get_u(keys::PROP_CSS_INSET_BOTTOM_KIND), get_f(keys::PROP_CSS_INSET_BOTTOM), get_f(keys::PROP_CSS_INSET_BOTTOM_PERCENT), base);
    push_inset("left", get_u(keys::PROP_CSS_INSET_LEFT_KIND), get_f(keys::PROP_CSS_INSET_LEFT), get_f(keys::PROP_CSS_INSET_LEFT_PERCENT), base);

    // Padding, Margin, Gap, Border widths
    push_length("padding-top", get_f(keys::PROP_CSS_PADDING_TOP), get_f(keys::PROP_CSS_PADDING_TOP_PERCENT), base);
    push_length("padding-right", get_f(keys::PROP_CSS_PADDING_RIGHT), get_f(keys::PROP_CSS_PADDING_RIGHT_PERCENT), base);
    push_length("padding-bottom", get_f(keys::PROP_CSS_PADDING_BOTTOM), get_f(keys::PROP_CSS_PADDING_BOTTOM_PERCENT), base);
    push_length("padding-left", get_f(keys::PROP_CSS_PADDING_LEFT), get_f(keys::PROP_CSS_PADDING_LEFT_PERCENT), base);

    push_length("margin-top", get_f(keys::PROP_CSS_MARGIN_TOP), get_f(keys::PROP_CSS_MARGIN_TOP_PERCENT), base);
    push_length("margin-right", get_f(keys::PROP_CSS_MARGIN_RIGHT), get_f(keys::PROP_CSS_MARGIN_RIGHT_PERCENT), base);
    push_length("margin-bottom", get_f(keys::PROP_CSS_MARGIN_BOTTOM), get_f(keys::PROP_CSS_MARGIN_BOTTOM_PERCENT), base);
    push_length("margin-left", get_f(keys::PROP_CSS_MARGIN_LEFT), get_f(keys::PROP_CSS_MARGIN_LEFT_PERCENT), base);

    push_length("row-gap", get_f(keys::PROP_CSS_ROW_GAP), get_f(keys::PROP_CSS_ROW_GAP_PERCENT), base);
    push_length("column-gap", get_f(keys::PROP_CSS_COLUMN_GAP), get_f(keys::PROP_CSS_COLUMN_GAP_PERCENT), base);

    for (prop, key) in [
        ("border-top-width", keys::PROP_CSS_BORDER_TOP),
        ("border-right-width", keys::PROP_CSS_BORDER_RIGHT),
        ("border-bottom-width", keys::PROP_CSS_BORDER_BOTTOM),
        ("border-left-width", keys::PROP_CSS_BORDER_LEFT),
    ] {
        if let Some(v) = get_f(key) {
            if v > 0.0 {
                base.push(format!("{prop}: {}px;", js_number(f64::from(v))));
            }
        }
    }

    for (prop, key) in [("overflow-x", keys::PROP_CSS_OVERFLOW_X), ("overflow-y", keys::PROP_CSS_OVERFLOW_Y)] {
        if let Some(ov) = get_u(key) {
            let word = match ov {
                1 => "clip",
                2 => "hidden",
                3 => if is_scroll_container { "auto" } else { "scroll" },
                4 => "auto",
                _ => "",
            };
            if !word.is_empty() {
                base.push(format!("{prop}: {word};"));
            }
        }
    }
    if get_u(keys::PROP_CSS_VISIBILITY) == Some(1) {
        base.push("visibility: hidden;".to_owned());
    }

    // Extended layout & visual properties (`64020..=64035`).
    if let Some(fw) = get_t(keys::PROP_FLEX_WRAP) {
        if !fw.is_empty() && fw != "nowrap" {
            base.push(format!("flex-wrap: {fw};"));
        }
    }
    if let Some(ac) = get_t(keys::PROP_ALIGN_CONTENT) {
        if !ac.is_empty() && ac != "normal" {
            base.push(format!("align-content: {ac};"));
        }
    }
    if let Some(fvn) = get_t(keys::PROP_FONT_VARIANT_NUMERIC) {
        if !fvn.is_empty() {
            base.push(format!("font-variant-numeric: {fvn};"));
        }
    }
    if let Some(cur) = get_t(keys::PROP_CURSOR_STYLE) {
        if !cur.is_empty() && cur != "auto" {
            base.push(format!("cursor: {cur};"));
        }
    }

    // App-profile `:hover` (static constants or reactive CSS custom properties).
    // Reset reactive custom properties to `initial` on the element's own class
    // so an ancestor's custom property value can never leak into a descendant.
    let hover_bg_imp = if flags.reactive_bg { " !important" } else { "" };
    let mut has_hover_bg = false;
    if flags.reactive_hover_bg {
        base.push("--pr-hover-bg: initial;".to_owned());
        hover.push(format!("background-color: var(--pr-hover-bg){hover_bg_imp};"));
        has_hover_bg = true;
    } else if let Some(bg) = get_c(keys::PROP_HOVER_BACKGROUND_COLOR) {
        hover.push(format!("background-color: {}{hover_bg_imp};", css_color(bg)));
        has_hover_bg = true;
    }

    let hover_op_imp = if flags.reactive_opacity { " !important" } else { "" };
    let mut has_hover_op = false;
    let resting_op_fallback = if flags.reactive_opacity {
        format!("var(--pr-base-opacity, {})", css_f32(resting_opacity))
    } else {
        css_f32(resting_opacity)
    };
    if flags.reactive_hover_opacity {
        base.push("--pr-hover-opacity: initial;".to_owned());
        hover.push(format!(
            "opacity: var(--pr-hover-opacity, {resting_op_fallback}){hover_op_imp};"
        ));
        has_hover_op = true;
    } else if let Some(op) = get_f(keys::PROP_HOVER_OPACITY) {
        if op >= 0.0 {
            hover.push(format!("opacity: {}{hover_op_imp};", css_f32(op)));
            has_hover_op = true;
        }
    }

    let hover_color_imp = if flags.reactive_color { " !important" } else { "" };
    if flags.reactive_hover_color {
        base.push("--pr-hover-color: initial;".to_owned());
        hover.push(format!("color: var(--pr-hover-color, inherit){hover_color_imp};"));
    } else if let Some(col) = get_c(keys::PROP_HOVER_COLOR) {
        hover.push(format!("color: {}{hover_color_imp};", css_color(col)));
    }

    let hover_border_imp = if flags.reactive_border_color { " !important" } else { "" };
    if flags.reactive_hover_border {
        base.push("--pr-hover-border: initial;".to_owned());
        hover.push(format!("border-color: var(--pr-hover-border){hover_border_imp};"));
    } else if let Some(bc) = get_c(keys::PROP_HOVER_BORDER_COLOR) {
        hover.push(format!("border-color: {}{hover_border_imp};", css_color(bc)));
    }

    // App-profile `:focus-visible` ring (fall back to native `auto` ring on unset conditional branches).
    if flags.reactive_focus_ring {
        base.push("--pr-focus-outline: initial;".to_owned());
        focus_visible.push("outline: var(--pr-focus-outline, auto); outline-offset: 2px;".to_owned());
    } else if let Some(ring) = get_c(keys::PROP_FOCUS_RING_COLOR) {
        focus_visible.push(format!(
            "outline: 2px solid {}; outline-offset: 2px;",
            css_color(ring)
        ));
    }

    // Press feedback -> :active (support reactive custom properties without promoting placeholder sentinels).
    if flags.reactive_active_scale {
        base.push("--pr-active-scale: initial;".to_owned());
        active.push("scale: var(--pr-active-scale, 1);".to_owned());
    } else if let Some(scale) = get_f(keys::PROP_CSS_PRESS_SCALE) {
        if (scale - 1.0).abs() > f32::EPSILON && scale > 0.0 {
            active.push(format!("scale: {};", js_number(f64::from(scale))));
        }
    }
    if flags.reactive_active_opacity {
        base.push("--pr-active-opacity: initial;".to_owned());
        let imp = if flags.reactive_opacity { " !important" } else { "" };
        active.push(format!(
            "opacity: var(--pr-active-opacity, {resting_op_fallback}){imp};"
        ));
    } else if let Some(op) = get_f(keys::PROP_CSS_PRESS_OPACITY) {
        if op >= 0.0 && (op - 1.0).abs() > f32::EPSILON {
            let imp = if has_hover_op && flags.reactive_opacity { " !important" } else { "" };
            active.push(format!("opacity: {}{imp};", js_number(f64::from(op))));
        }
    }
    if flags.reactive_active_bg {
        base.push("--pr-active-bg: initial;".to_owned());
        let imp = if flags.reactive_bg { " !important" } else { "" };
        active.push(format!("background-color: var(--pr-active-bg){imp};"));
    } else if let Some(bg) = get_c(keys::PROP_CSS_PRESS_BG_COLOR) {
        let imp = if has_hover_bg && flags.reactive_bg { " !important" } else { "" };
        active.push(format!("background-color: {}{imp};", css_color(bg)));
    }
}

fn css_f32(n: f32) -> String {
    if !n.is_finite() || n == 0.0 {
        "0".to_owned()
    } else {
        format!("{n}")
    }
}

fn push_sized_dim(prop: &str, kind: Option<u32>, px: Option<f32>, pct: Option<f32>, out: &mut Vec<String>) {
    match kind {
        Some(1) => {
            if let Some(v) = px {
                out.push(format!("{prop}: {}px;", js_number(f64::from(v))));
            }
        }
        Some(7) => {
            if let Some(v) = pct {
                out.push(format!("{prop}: {}%;", js_number(f64::from(v))));
            }
        }
        Some(3) => out.push(format!("{prop}: max-content;")),
        _ => {}
    }
}

fn push_limit_dim(prop: &str, kind: Option<u32>, px: Option<f32>, pct: Option<f32>, out: &mut Vec<String>) {
    match kind {
        Some(1) => {
            if let Some(v) = px {
                out.push(format!("{prop}: {}px;", js_number(f64::from(v))));
            }
        }
        Some(2) => {
            if let Some(v) = pct {
                out.push(format!("{prop}: {}%;", js_number(f64::from(v))));
            }
        }
        _ => {}
    }
}

fn push_inset(prop: &str, kind: Option<u32>, px: Option<f32>, pct: Option<f32>, out: &mut Vec<String>) {
    if kind != Some(1) {
        return;
    }
    if let Some(v) = pct {
        if v.abs() > f32::EPSILON {
            out.push(format!("{prop}: {}%;", js_number(f64::from(v))));
            return;
        }
    }
    if let Some(v) = px {
        out.push(format!("{prop}: {}px;", js_number(f64::from(v))));
    }
}

fn push_length(prop: &str, px: Option<f32>, pct: Option<f32>, out: &mut Vec<String>) {
    if let Some(v) = pct {
        if v.abs() > f32::EPSILON {
            out.push(format!("{prop}: {}%;", js_number(f64::from(v))));
            return;
        }
    }
    if let Some(v) = px {
        if v.abs() > f32::EPSILON {
            out.push(format!("{prop}: {}px;", js_number(f64::from(v))));
        }
    }
}

fn extract_corner_radii(consts: &[ConstantRow], base: &mut Vec<String>) {
    let tl = find_number(consts, keys::PROP_RADIUS_TL).unwrap_or(0.0);
    let tr = find_number(consts, keys::PROP_RADIUS_TR).unwrap_or(0.0);
    let br = find_number(consts, keys::PROP_RADIUS_BR).unwrap_or(0.0);
    let bl = find_number(consts, keys::PROP_RADIUS_BL).unwrap_or(0.0);
    if tl == 0.0 && tr == 0.0 && br == 0.0 && bl == 0.0 {
        return;
    }
    if (tl - tr).abs() < f32::EPSILON && (tl - br).abs() < f32::EPSILON && (tl - bl).abs() < f32::EPSILON {
        base.push(format!("border-radius: {}px;", js_number(f64::from(tl))));
    } else {
        base.push(format!(
            "border-radius: {}px {}px {}px {}px;",
            js_number(f64::from(tl)),
            js_number(f64::from(tr)),
            js_number(f64::from(br)),
            js_number(f64::from(bl)),
        ));
    }
}

fn extract_transition(
    tables: &Tables,
    objects: &[ElementObjectRow],
    consts: &[ConstantRow],
) -> Option<String> {
    let prop_key = find_uint(consts, keys::PROP_TRANSITION_PROPERTY_KEY)? as u16;
    let css_prop = keys::css_property_for_key(prop_key)?;
    let duration_s = find_number(consts, keys::PROP_TRANSITION_DURATION).unwrap_or(0.25);
    let delay_s = find_number(consts, keys::PROP_TRANSITION_DELAY).unwrap_or(0.0);
    let (timing, solved_dur_ms) = find_object_ref(consts, keys::PROP_TRANSITION_INTERPOLATOR_ID)
        .and_then(|pos| objects.get(pos as usize))
        .map(|interp| emit_interpolator_css(tables, interp))
        .unwrap_or_else(|| ("ease".to_owned(), None));

    let dur_ms = solved_dur_ms
        .unwrap_or_else(|| (f64::from(duration_s) * 1000.0).round())
        .max(0.0);
    if delay_s > 0.0 {
        let delay_ms = (f64::from(delay_s) * 1000.0).round().max(0.0);
        Some(format!("{css_prop} {}ms {timing} {}ms", js_number(dur_ms), js_number(delay_ms)))
    } else {
        Some(format!("{css_prop} {}ms {timing}", js_number(dur_ms)))
    }
}

fn emit_interpolator_css(tables: &Tables, interp: &ElementObjectRow) -> (String, Option<f64>) {
    let consts = object_constants(tables, interp);
    if interp.kind == keys::TYPE_CUBIC_EASE_INTERPOLATOR {
        let x1 = find_number(consts, keys::PROP_CUBIC_X1).unwrap_or(0.25);
        let y1 = find_number(consts, keys::PROP_CUBIC_Y1).unwrap_or(0.1);
        let x2 = find_number(consts, keys::PROP_CUBIC_X2).unwrap_or(0.25);
        let y2 = find_number(consts, keys::PROP_CUBIC_Y2).unwrap_or(1.0);
        return (
            format!(
                "cubic-bezier({}, {}, {}, {})",
                js_number(f64::from(x1)),
                js_number(f64::from(y1)),
                js_number(f64::from(x2)),
                js_number(f64::from(y2)),
            ),
            None,
        );
    }
    if interp.kind == keys::TYPE_SPRING_INTERPOLATOR {
        let bounce = f64::from(find_number(consts, keys::PROP_SPRING_BOUNCE).unwrap_or(0.25));
        let stiffness = f64::from(find_number(consts, keys::PROP_SPRING_STIFFNESS).unwrap_or(170.0));
        let damping = f64::from(find_number(consts, keys::PROP_SPRING_DAMPING).unwrap_or(26.0));
        let mass = f64::from(find_number(consts, keys::PROP_SPRING_MASS).unwrap_or(1.0)).max(0.01);
        let (curve, dur_ms) = sample_spring_linear_css(bounce, stiffness, damping, mass);
        return (curve, Some(dur_ms));
    }
    ("ease".to_owned(), None)
}

/// Evaluates displacement `x(t)` (from `-1` at `t=0` toward `0`) and velocity
/// `v(t) = x'(t)` for a damped harmonic oscillator across all 3 regimes:
/// underdamped (`zeta < 1`), critically damped (`zeta == 1`), and overdamped
/// (`zeta > 1`, formulated with `exp_m1` for numerical stability near `zeta = 1`).
fn eval_spring_state(omega0: f64, zeta: f64, t: f64) -> (f64, f64) {
    const CRIT_EPS: f64 = 1e-4;
    if (zeta - 1.0).abs() <= CRIT_EPS {
        // Critically damped: x(t) = -e^(-w0*t) * (1 + w0*t), v(t) = e^(-w0*t) * w0^2 * t
        let decay = (-omega0 * t).exp();
        let x = -decay * (1.0 + omega0 * t);
        let v = decay * omega0 * omega0 * t;
        (x, v)
    } else if zeta < 1.0 {
        // Underdamped
        let wd = omega0 * (1.0 - zeta * zeta).sqrt();
        let decay = (-zeta * omega0 * t).exp();
        let cos_wt = (wd * t).cos();
        let sin_wt = (wd * t).sin();
        let x = -decay * (cos_wt + (zeta * omega0 / wd) * sin_wt);
        let v = decay * ((omega0 * omega0) / wd) * sin_wt;
        (x, v)
    } else {
        // Overdamped: r1 = z*w0 - g, r2 = z*w0 + g, r2 - r1 = 2*g
        // x(t) = -e^(-r1*t) * (1 - (r1 / (2*g)) * exp_m1(-2*g*t))
        // v(t) = -(w0^2 / (2*g)) * e^(-r1*t) * exp_m1(-2*g*t)
        let gamma = omega0 * (zeta * zeta - 1.0).sqrt();
        let two_gamma = 2.0 * gamma;
        let r1 = zeta * omega0 - gamma;
        let e1 = (-r1 * t).exp();
        let em1 = (-two_gamma * t).exp_m1();
        let x = -e1 * (1.0 - (r1 / two_gamma) * em1);
        let v = -((omega0 * omega0) / two_gamma) * e1 * em1;
        (x, v)
    }
}

/// Solves a 3-regime damped harmonic oscillator at 240 Hz until settled
/// (`|x| < 1e-3 && |v| < 1e-3`), thins the curve to ~60 Hz CSS
/// `linear(v pct%, ...)` stops, and returns `(linear_css, duration_ms)`.
pub fn sample_spring_linear_css(bounce: f64, stiffness: f64, damping: f64, mass: f64) -> (String, f64) {
    let safe_stiffness = stiffness.max(1.0);
    let safe_mass = mass.max(0.01);
    let omega0 = (safe_stiffness / safe_mass).sqrt().max(1.0);
    let zeta = if damping > 0.0 {
        (damping / (2.0 * (safe_stiffness * safe_mass).sqrt())).clamp(0.05, 5.0)
    } else {
        (1.0 - bounce).clamp(0.05, 2.0)
    };

    // Solve settling duration at 240 Hz (capped at 10 s).
    let dt_240 = 1.0 / 240.0;
    let max_steps: usize = 2400;
    let mut settled_s = (max_steps as f64) * dt_240;
    for step in 1..=max_steps {
        let t = (step as f64) * dt_240;
        let (x, v) = eval_spring_state(omega0, zeta, t);
        if x.abs() < 1e-3 && v.abs() < 1e-3 {
            settled_s = t;
            break;
        }
    }

    let duration_ms = (settled_s * 1000.0).round().max(1.0);

    // Sample at ~60 Hz over [0, settled_s] and thin nearly-collinear interior stops.
    let sample_count = ((settled_s * 60.0).ceil() as usize).clamp(8, 120);
    let mut raw: Vec<(f64, f64)> = Vec::with_capacity(sample_count.saturating_add(1));
    for i in 0..=sample_count {
        let frac = (i as f64) / (sample_count as f64);
        let pct = frac * 100.0;
        let val = if i == 0 {
            0.0
        } else if i == sample_count {
            1.0
        } else {
            let (x, _) = eval_spring_state(omega0, zeta, frac * settled_s);
            1.0 + x
        };
        raw.push((pct, val));
    }

    let mut kept: Vec<(f64, f64)> = Vec::with_capacity(raw.len());
    if let Some(&first) = raw.first() {
        kept.push(first);
    }
    let last_idx = raw.len().saturating_sub(1);
    for idx in 1..last_idx {
        let Some(&(pct, val)) = raw.get(idx) else {
            continue;
        };
        let Some(&(prev_pct, prev_val)) = kept.last() else {
            kept.push((pct, val));
            continue;
        };
        let Some(&(next_pct, next_val)) = raw.get(idx.saturating_add(1)) else {
            kept.push((pct, val));
            continue;
        };
        let span = next_pct - prev_pct;
        let interp = if span.abs() > f64::EPSILON {
            prev_val + (next_val - prev_val) * ((pct - prev_pct) / span)
        } else {
            prev_val
        };
        if (val - interp).abs() >= 1e-3 {
            kept.push((pct, val));
        }
    }
    if last_idx > 0 {
        if let Some(&last) = raw.last() {
            kept.push(last);
        }
    }

    let mut stops: Vec<String> = Vec::with_capacity(kept.len());
    let kept_last = kept.len().saturating_sub(1);
    for (idx, &(pct, val)) in kept.iter().enumerate() {
        if idx == 0 {
            stops.push("0".to_owned());
        } else if idx == kept_last {
            stops.push("1".to_owned());
        } else {
            let rounded_val = (val * 1000.0).round() / 1000.0;
            let rounded_pct = (pct * 10.0).round() / 10.0;
            stops.push(format!("{} {}%", js_number(rounded_val), js_number(rounded_pct)));
        }
    }

    (format!("linear({})", stops.join(", ")), duration_ms)
}

#[derive(Clone, Copy)]
enum KeyframeVal {
    Double(f32),
    Color(u32),
}

#[derive(Clone, Copy)]
enum KfInterpSpec {
    CubicEase { x1: f64, y1: f64, x2: f64, y2: f64 },
    CubicValue { x1: f64, y1: f64, x2: f64, y2: f64 },
    Spring { bounce: f64, stiffness: f64, damping: f64, mass: f64 },
}

const SPRING_REST_TOLERANCE: f64 = 1e-3;
const SPRING_CRITICAL_REST: f64 = 9.233_413_476_451_586;

fn spring_oscillator_rest(w: f64, z: f64) -> f64 {
    if !(w > 0.0 && z > 0.0) || !w.is_finite() || !z.is_finite() {
        return f64::INFINITY;
    }
    let below = 1.0 - z * z;
    if z < 1.0 && below > 0.0 {
        let reach = 1.0 / below.sqrt();
        SPRING_CRITICAL_REST.min((reach / SPRING_REST_TOLERANCE).ln()) / (z * w)
    } else if z > 1.0 && -below > 0.0 {
        let s = (-below).sqrt();
        let a = w / (z + s);
        let gap = 2.0 * w * s;
        let reach = (a + gap) / gap;
        let mut t = SPRING_CRITICAL_REST.min((reach / SPRING_REST_TOLERANCE).ln()) / a;
        for _ in 0..64 {
            let slope = a * (a + gap) / gap * (-a * t).exp() * (-gap * t).exp_m1();
            if !(slope < 0.0) {
                break;
            }
            let remaining = -eval_spring_state(w, z, t).0;
            let step = (remaining - SPRING_REST_TOLERANCE) / slope;
            t -= step;
            if step.abs() <= t * 1e-15 {
                break;
            }
        }
        t
    } else {
        SPRING_CRITICAL_REST / w
    }
}

/// Evaluates Nuxie's `SpringInterpolator` (matching `nux-engine::motion::spring_evaluate`)
/// in either duration-and-bounce (`stiffness <= 0`) or physics (`stiffness > 0`) form.
fn eval_spring_progress(
    bounce: f64,
    stiffness: f64,
    damping: f64,
    mass: f64,
    factor: f64,
    duration_sec: f64,
) -> f64 {
    if factor <= 0.0 {
        return 0.0;
    }
    if stiffness > 0.0 {
        let m = mass.max(1e-6);
        let c = damping.max(0.0);
        let w = (stiffness / m).sqrt();
        let z = c / (2.0 * (stiffness * m).sqrt());
        let t = factor * duration_sec.max(0.0);
        if t >= spring_oscillator_rest(w, z) {
            return 1.0;
        }
        1.0 + eval_spring_state(w, z, t).0
    } else {
        if factor >= 1.0 {
            return 1.0;
        }
        let b = bounce.clamp(-0.999, 0.999);
        let z = if b >= 0.0 {
            (1.0 - b).clamp(1e-3, 1e3)
        } else {
            (1.0 / (1.0 + b)).clamp(1e-3, 1e3)
        };
        let rest = spring_oscillator_rest(1.0, z);
        let end_val = 1.0 + eval_spring_state(1.0, z, rest).0;
        let val = 1.0 + eval_spring_state(1.0, z, factor * rest).0;
        if end_val.abs() > 1e-12 {
            val / end_val
        } else {
            factor
        }
    }
}

#[derive(Clone, Copy)]
struct RawKf {
    frame: f64,
    val: KeyframeVal,
    interp_type: u32,
    interp_id: Option<u32>,
}

fn solve_cubic_bezier_u(x1: f64, x2: f64, x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    let ax = 3.0 * x1 - 3.0 * x2 + 1.0;
    let bx = 3.0 * x2 - 6.0 * x1;
    let cx = 3.0 * x1;
    let sample_x = |u: f64| ((ax * u + bx) * u + cx) * u;
    let slope_x = |u: f64| (3.0 * ax * u + 2.0 * bx) * u + cx;

    let mut u = x;
    for _ in 0..8 {
        let err = sample_x(u) - x;
        if err.abs() < 1e-7 {
            return u.clamp(0.0, 1.0);
        }
        let d = slope_x(u);
        if d.abs() < 1e-7 {
            break;
        }
        u = (u - err / d).clamp(0.0, 1.0);
    }
    let mut lo = 0.0f64;
    let mut hi = 1.0f64;
    let mut mid = x;
    for _ in 0..24 {
        mid = 0.5 * (lo + hi);
        let err = sample_x(mid) - x;
        if err.abs() < 1e-7 {
            break;
        }
        if err < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    mid
}

fn eval_cubic_1d(p0: f64, p1: f64, p2: f64, p3: f64, u: f64) -> f64 {
    let inv = 1.0 - u;
    inv * inv * inv * p0
        + 3.0 * inv * inv * u * p1
        + 3.0 * inv * u * u * p2
        + u * u * u * p3
}

fn lerp_kf_val(a: KeyframeVal, b: KeyframeVal, t: f64) -> KeyframeVal {
    match (a, b) {
        (KeyframeVal::Double(v0), KeyframeVal::Double(v1)) => {
            KeyframeVal::Double((f64::from(v0) + (f64::from(v1) - f64::from(v0)) * t) as f32)
        }
        (KeyframeVal::Color(c0), KeyframeVal::Color(c1)) => {
            let chan = |shift: u32| -> u32 {
                let b0 = f64::from((c0 >> shift) & 0xff);
                let b1 = f64::from((c1 >> shift) & 0xff);
                (b0 + (b1 - b0) * t).round().clamp(0.0, 255.0) as u32
            };
            KeyframeVal::Color((chan(24) << 24) | (chan(16) << 16) | (chan(8) << 8) | chan(0))
        }
        _ => a,
    }
}

fn eval_kf_segment(
    k0: RawKf,
    k1: RawKf,
    interps: &BTreeMap<u32, KfInterpSpec>,
    t: f64,
    duration_sec: f64,
) -> KeyframeVal {
    match k0.interp_type {
        // Hold
        0 => k0.val,
        // Cubic / Spring interpolator
        2 => {
            let Some(spec) = k0.interp_id.and_then(|id| interps.get(&id).copied()) else {
                return lerp_kf_val(k0.val, k1.val, t);
            };
            match spec {
                KfInterpSpec::CubicEase { x1, y1, x2, y2 } => {
                    let u = solve_cubic_bezier_u(x1, x2, t);
                    let eased = eval_cubic_1d(0.0, y1, y2, 1.0, u);
                    lerp_kf_val(k0.val, k1.val, eased)
                }
                KfInterpSpec::CubicValue { x1, y1, x2, y2 } => match (k0.val, k1.val) {
                    (KeyframeVal::Double(a), KeyframeVal::Double(b)) => {
                        let u = solve_cubic_bezier_u(x1, x2, t);
                        let v = eval_cubic_1d(f64::from(a), y1, y2, f64::from(b), u);
                        KeyframeVal::Double(v as f32)
                    }
                    _ => {
                        let u = solve_cubic_bezier_u(x1, x2, t);
                        let eased = eval_cubic_1d(0.0, y1, y2, 1.0, u);
                        lerp_kf_val(k0.val, k1.val, eased)
                    }
                },
                KfInterpSpec::Spring { bounce, stiffness, damping, mass } => {
                    let eased = eval_spring_progress(bounce, stiffness, damping, mass, t, duration_sec);
                    lerp_kf_val(k0.val, k1.val, eased)
                }
            }
        }
        // Linear (default)
        _ => lerp_kf_val(k0.val, k1.val, t),
    }
}

fn sample_kf_track(
    keys: &[RawKf],
    interps: &BTreeMap<u32, KfInterpSpec>,
    fps: f64,
    at: f64,
) -> Option<KeyframeVal> {
    let &first = keys.first()?;
    if at <= first.frame + 1e-4 || keys.len() == 1 {
        return Some(first.val);
    }
    for pair in keys.windows(2) {
        let (&k0, &k1) = (pair.first()?, pair.get(1)?);
        if at <= k1.frame + 1e-4 {
            if (at - k1.frame).abs() <= 1e-4 {
                return Some(k1.val);
            }
            let span = k1.frame - k0.frame;
            let t = if span > 1e-6 { ((at - k0.frame) / span).clamp(0.0, 1.0) } else { 0.0 };
            let duration_sec = span.max(0.0) / fps.max(1.0);
            return Some(eval_kf_segment(k0, k1, interps, t, duration_sec));
        }
    }
    keys.last().map(|k| k.val)
}

fn trim_kf_track_to_work_area(
    keys: &[RawKf],
    interps: &BTreeMap<u32, KfInterpSpec>,
    fps: f64,
    ws: f64,
    we: f64,
) -> Vec<(f64, KeyframeVal)> {
    if keys.is_empty() {
        return Vec::new();
    }
    if we <= ws {
        return sample_kf_track(keys, interps, fps, ws)
            .map(|v| vec![(ws, v)])
            .unwrap_or_default();
    }
    let mut out: Vec<(f64, KeyframeVal)> = Vec::new();
    if let Some(v_start) = sample_kf_track(keys, interps, fps, ws) {
        out.push((ws, v_start));
    }
    for &k in keys {
        if k.frame > ws + 1e-4 && k.frame < we - 1e-4 {
            out.push((k.frame, k.val));
        }
    }
    if let Some(v_end) = sample_kf_track(keys, interps, fps, we) {
        out.push((we, v_end));
    }
    out
}

struct RawPropTrack {
    slot: Option<u32>,
    prop: &'static str,
    prop_key: u16,
    keys: Vec<RawKf>,
}

struct AnimTimingBlock {
    fps: f64,
    duration_frames: f64,
    speed: f32,
    enable_work_area: bool,
    work_start: u32,
    work_end: Option<u32>,
    is_aux: bool,
    tracks: Vec<RawPropTrack>,
}

fn parse_keyframe_parts<'a>(
    tables: &Tables,
    parts: impl Iterator<Item = (u16, &'a [ConstantRow])>,
) -> (BTreeMap<u32, KfInterpSpec>, Vec<AnimTimingBlock>) {
    let collected: Vec<(u16, &'a [ConstantRow])> = parts.collect();

    // Index interpolator objects by their 0-based position in `collected`.
    let mut interps: BTreeMap<u32, KfInterpSpec> = BTreeMap::new();
    for (pos, &(kind, consts)) in collected.iter().enumerate() {
        let Some(pos_u32) = u32::try_from(pos).ok() else {
            continue;
        };
        match kind {
            keys::TYPE_CUBIC_EASE_INTERPOLATOR | keys::TYPE_CUBIC_INTERPOLATOR => {
                let x1 = f64::from(find_number(consts, keys::PROP_CUBIC_X1).unwrap_or(0.42));
                let y1 = f64::from(find_number(consts, keys::PROP_CUBIC_Y1).unwrap_or(0.0));
                let x2 = f64::from(find_number(consts, keys::PROP_CUBIC_X2).unwrap_or(0.58));
                let y2 = f64::from(find_number(consts, keys::PROP_CUBIC_Y2).unwrap_or(1.0));
                interps.insert(pos_u32, KfInterpSpec::CubicEase { x1, y1, x2, y2 });
            }
            keys::TYPE_CUBIC_VALUE_INTERPOLATOR => {
                let x1 = f64::from(find_number(consts, keys::PROP_CUBIC_X1).unwrap_or(0.42));
                let y1 = f64::from(find_number(consts, keys::PROP_CUBIC_Y1).unwrap_or(0.0));
                let x2 = f64::from(find_number(consts, keys::PROP_CUBIC_X2).unwrap_or(0.58));
                let y2 = f64::from(find_number(consts, keys::PROP_CUBIC_Y2).unwrap_or(1.0));
                interps.insert(pos_u32, KfInterpSpec::CubicValue { x1, y1, x2, y2 });
            }
            keys::TYPE_SPRING_INTERPOLATOR => {
                let bounce = f64::from(find_number(consts, keys::PROP_SPRING_BOUNCE).unwrap_or(0.0));
                let stiffness = f64::from(find_number(consts, keys::PROP_SPRING_STIFFNESS).unwrap_or(0.0));
                let damping = f64::from(find_number(consts, keys::PROP_SPRING_DAMPING).unwrap_or(0.0));
                let mass = f64::from(find_number(consts, keys::PROP_SPRING_MASS).unwrap_or(1.0));
                interps.insert(pos_u32, KfInterpSpec::Spring { bounce, stiffness, damping, mass });
            }
            _ => {}
        }
    }

    let mut anim_blocks: Vec<AnimTimingBlock> = Vec::new();
    let mut current_slot: Option<u32> = None;

    for &(kind, consts) in &collected {
        match kind {
            keys::TYPE_LINEAR_ANIMATION => {
                current_slot = None;
                let anim_name = find_text(tables, consts, keys::PROP_ANIMATION_NAME).unwrap_or("");
                let is_aux = anim_name == "motion.still"
                    || anim_name.ends_with(".wait")
                    || anim_name.ends_with(".rest");
                let fps = f64::from(find_uint(consts, keys::PROP_ANIMATION_FPS).unwrap_or(60).max(1));
                let duration_frames = find_uint(consts, keys::PROP_ANIMATION_DURATION)
                    .filter(|&dur| dur > 0)
                    .map_or(60.0f64, f64::from);
                let speed = find_number(consts, keys::PROP_ANIMATION_SPEED).unwrap_or(1.0);
                let enable_work_area =
                    find_bool(consts, keys::PROP_ANIMATION_ENABLE_WORK_AREA).unwrap_or(false);
                let work_start = find_uint(consts, keys::PROP_ANIMATION_WORK_START).unwrap_or(0);
                let work_end = find_uint(consts, keys::PROP_ANIMATION_WORK_END);
                anim_blocks.push(AnimTimingBlock {
                    fps,
                    duration_frames,
                    speed,
                    enable_work_area,
                    work_start,
                    work_end,
                    is_aux,
                    tracks: Vec::new(),
                });
            }
            keys::TYPE_KEYED_OBJECT => {
                current_slot = find_uint(consts, keys::PROP_KEYED_OBJECT_ID);
            }
            keys::TYPE_KEYED_PROPERTY => {
                if anim_blocks.is_empty() {
                    anim_blocks.push(AnimTimingBlock {
                        fps: 60.0,
                        duration_frames: 60.0,
                        speed: 1.0,
                        enable_work_area: false,
                        work_start: 0,
                        work_end: None,
                        is_aux: false,
                        tracks: Vec::new(),
                    });
                }
                if let Some(block) = anim_blocks.last_mut() {
                    let prop_key = find_uint(consts, keys::PROP_KEYED_PROPERTY_KEY).map(|k| k as u16);
                    let prop = prop_key.and_then(keys::css_property_for_key);
                    if let (Some(prop), Some(prop_key)) = (prop, prop_key) {
                        block.tracks.push(RawPropTrack {
                            slot: current_slot,
                            prop,
                            prop_key,
                            keys: Vec::new(),
                        });
                    } else {
                        // Sentinel track prevents subsequent non-CSS keyframes (e.g. KeyFrameHaptic)
                        // from appending to the previous visual track.
                        block.tracks.push(RawPropTrack {
                            slot: None,
                            prop: "",
                            prop_key: 0,
                            keys: Vec::new(),
                        });
                    }
                }
            }
            keys::TYPE_KEYFRAME_DOUBLE => {
                if let Some(block) = anim_blocks.last_mut()
                    && let Some(track) = block.tracks.last_mut()
                    && !track.prop.is_empty()
                    && let (Some(frame), Some(val)) = (
                        find_uint(consts, keys::PROP_KEYFRAME_FRAME),
                        find_number(consts, keys::PROP_KEYFRAME_DOUBLE_VALUE),
                    )
                {
                    let interp_type = find_uint(consts, keys::PROP_KEYFRAME_INTERP_TYPE).unwrap_or(1);
                    let interp_id = find_object_ref(consts, keys::PROP_KEYFRAME_INTERP_ID)
                        .or_else(|| find_uint(consts, keys::PROP_KEYFRAME_INTERP_ID));
                    track.keys.push(RawKf {
                        frame: f64::from(frame),
                        val: KeyframeVal::Double(val),
                        interp_type,
                        interp_id,
                    });
                }
            }
            keys::TYPE_KEYFRAME_COLOR => {
                if let Some(block) = anim_blocks.last_mut()
                    && let Some(track) = block.tracks.last_mut()
                    && !track.prop.is_empty()
                    && let (Some(frame), Some(col)) = (
                        find_uint(consts, keys::PROP_KEYFRAME_FRAME),
                        find_color(consts, keys::PROP_KEYFRAME_COLOR_VALUE),
                    )
                {
                    let interp_type = find_uint(consts, keys::PROP_KEYFRAME_INTERP_TYPE).unwrap_or(1);
                    let interp_id = find_object_ref(consts, keys::PROP_KEYFRAME_INTERP_ID)
                        .or_else(|| find_uint(consts, keys::PROP_KEYFRAME_INTERP_ID));
                    track.keys.push(RawKf {
                        frame: f64::from(frame),
                        val: KeyframeVal::Color(col),
                        interp_type,
                        interp_id,
                    });
                }
            }
            _ => {}
        }
    }

    (interps, anim_blocks)
}

fn build_keyframes<'a>(
    tables: &Tables,
    name: &str,
    parts: impl Iterator<Item = (u16, &'a [ConstantRow])>,
) -> Option<String> {
    let (interps, anim_blocks) = parse_keyframe_parts(tables, parts);
    render_keyframes_from_blocks(name, &interps, anim_blocks)
}

fn emit_follow_keyframes<'a>(
    tables: &Tables,
    follow_idx: usize,
    targets: &[primer_plan::FollowTargetRow],
    parts: impl Iterator<Item = (u16, &'a [ConstantRow])>,
    out: &mut Vec<String>,
) {
    let (interps, anim_blocks) = parse_keyframe_parts(tables, parts);
    let mut by_element: BTreeMap<primer_plan::ElementId, Vec<AnimTimingBlock>> = BTreeMap::new();
    for block in anim_blocks {
        if block.is_aux {
            continue;
        }
        let mut tracks_for_block: BTreeMap<primer_plan::ElementId, Vec<RawPropTrack>> = BTreeMap::new();
        for track in block.tracks {
            if track.prop.is_empty() || track.keys.is_empty() {
                continue;
            }
            if let Some(slot) = track.slot
                && let Some(target) = targets.get(slot as usize)
                && let primer_plan::FollowRef::Made { element, .. } = target.target
            {
                tracks_for_block.entry(element).or_default().push(track);
            }
        }
        for (el_id, tracks) in tracks_for_block {
            by_element.entry(el_id).or_default().push(AnimTimingBlock {
                fps: block.fps,
                duration_frames: block.duration_frames,
                speed: block.speed,
                enable_work_area: block.enable_work_area,
                work_start: block.work_start,
                work_end: block.work_end,
                is_aux: false,
                tracks,
            });
        }
    }
    let multi_element = by_element.len() > 1;
    for (el_id, blocks) in by_element {
        let name = if multi_element {
            format!("pr-kf-f{follow_idx}-e{}", el_id.index())
        } else {
            format!("pr-kf-f{follow_idx}")
        };
        if let Some(kf) = render_keyframes_from_blocks(&name, &interps, blocks) {
            out.push(kf);
        }
    }
}

fn render_keyframes_from_blocks(
    name: &str,
    interps: &BTreeMap<u32, KfInterpSpec>,
    anim_blocks: Vec<AnimTimingBlock>,
) -> Option<String> {

    let mut frames: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    let mut filter_frames: BTreeMap<u32, primer_plan::property::filter::ElementFilter<String>> = BTreeMap::new();
    let mut backdrop_frames: BTreeMap<u32, primer_plan::property::filter::BackdropFilter> = BTreeMap::new();
    let mut gap_frames: BTreeMap<(u32, &'static str), (Option<f32>, Option<f32>)> = BTreeMap::new();

    let empty_drop_shadow = || primer_plan::property::filter::DropShadow {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        color: String::new(),
    };

    for block in anim_blocks {
        if block.is_aux {
            continue;
        }
        let ws = if block.enable_work_area {
            f64::from(block.work_start)
        } else {
            0.0
        };
        let we = if block.enable_work_area {
            block.work_end.map_or(block.duration_frames, f64::from).max(ws)
        } else {
            block.duration_frames
        };
        let span = (we - ws).max(0.0);
        let reverse = block.speed.is_finite() && block.speed < 0.0;

        for mut track in block.tracks {
            if track.prop.is_empty() || track.keys.is_empty() {
                continue;
            }
            track.keys.sort_by(|a, b| a.frame.total_cmp(&b.frame));
            let resolved_keys: Vec<(f64, KeyframeVal)> = if block.enable_work_area {
                trim_kf_track_to_work_area(&track.keys, interps, block.fps, ws, we)
            } else {
                track.keys.into_iter().map(|k| (k.frame, k.val)).collect()
            };
            for (frame, val) in resolved_keys {
                let raw_pct = if span > 1e-6 {
                    (((frame - ws) / span) * 100.0).clamp(0.0, 100.0).round() as u32
                } else {
                    0
                };
                let pct = if reverse { 100u32.saturating_sub(raw_pct) } else { raw_pct };
                match val {
                    KeyframeVal::Double(val) => {
                        let v = f32_to_clean_f64(val);
                        match track.prop_key {
                            keys::PROP_FILTER_BLUR => filter_frames.entry(pct).or_default().blur = v,
                            keys::PROP_FILTER_BRIGHTNESS => filter_frames.entry(pct).or_default().brightness = v,
                            keys::PROP_FILTER_CONTRAST => filter_frames.entry(pct).or_default().contrast = v,
                            keys::PROP_FILTER_SATURATE => filter_frames.entry(pct).or_default().saturate = v,
                            keys::PROP_FILTER_GRAYSCALE => filter_frames.entry(pct).or_default().grayscale = v,
                            keys::PROP_FILTER_HUE_ROTATE => filter_frames.entry(pct).or_default().hue_rotate = v,
                            keys::PROP_FILTER_SEPIA => filter_frames.entry(pct).or_default().sepia = v,
                            keys::PROP_FILTER_INVERT => filter_frames.entry(pct).or_default().invert = v,
                            keys::PROP_FILTER_DROP_SHADOW_OFFSET_X => {
                                filter_frames.entry(pct).or_default().drop_shadow.get_or_insert_with(empty_drop_shadow).offset_x = v;
                            }
                            keys::PROP_FILTER_DROP_SHADOW_OFFSET_Y => {
                                filter_frames.entry(pct).or_default().drop_shadow.get_or_insert_with(empty_drop_shadow).offset_y = v;
                            }
                            keys::PROP_FILTER_DROP_SHADOW_BLUR => {
                                filter_frames.entry(pct).or_default().drop_shadow.get_or_insert_with(empty_drop_shadow).blur = v;
                            }
                            keys::PROP_BACKDROP_BLUR => backdrop_frames.entry(pct).or_default().blur = v,
                            keys::PROP_BACKDROP_BRIGHTNESS => backdrop_frames.entry(pct).or_default().brightness = v,
                            keys::PROP_BACKDROP_CONTRAST => backdrop_frames.entry(pct).or_default().contrast = v,
                            keys::PROP_BACKDROP_SATURATE => backdrop_frames.entry(pct).or_default().saturate = v,
                            keys::PROP_CSS_ROW_GAP => {
                                gap_frames.entry((pct, "row-gap")).or_default().0 = Some(val);
                            }
                            keys::PROP_CSS_ROW_GAP_PERCENT => {
                                gap_frames.entry((pct, "row-gap")).or_default().1 = Some(val);
                            }
                            keys::PROP_CSS_COLUMN_GAP => {
                                gap_frames.entry((pct, "column-gap")).or_default().0 = Some(val);
                            }
                            keys::PROP_CSS_COLUMN_GAP_PERCENT => {
                                gap_frames.entry((pct, "column-gap")).or_default().1 = Some(val);
                            }
                            _ => {
                                let decl = if track.prop == "opacity" || track.prop == "z-index" {
                                    format!("{}: {};", track.prop, js_number(f64::from(val)))
                                } else if track.prop == "transform" {
                                    format!("transform: translateY({}px);", js_number(f64::from(val)))
                                } else {
                                    format!("{}: {}px;", track.prop, js_number(f64::from(val)))
                                };
                                frames.entry(pct).or_default().push(decl);
                            }
                        }
                    }
                    KeyframeVal::Color(col) => {
                        if track.prop_key == keys::PROP_FILTER_DROP_SHADOW_COLOR {
                            let entry = filter_frames.entry(pct).or_default();
                            if (col >> 24) > 0 {
                                entry.drop_shadow.get_or_insert_with(empty_drop_shadow).color = css_color(col);
                            } else if let Some(ds) = entry.drop_shadow.as_mut() {
                                ds.color.clear();
                            }
                        } else {
                            frames.entry(pct).or_default().push(format!("{}: {};", track.prop, css_color(col)));
                        }
                    }
                }
            }
        }
    }

    for (pct, mut ef) in filter_frames {
        if ef.drop_shadow.as_ref().is_some_and(|ds| ds.color.is_empty()) {
            ef.drop_shadow = None;
        }
        frames
            .entry(pct)
            .or_default()
            .push(format!("filter: {};", primer_plan::property::filter::text_filter(&ef)));
    }
    for (pct, bf) in backdrop_frames {
        let css = primer_plan::property::filter::text_backdrop_filter(&bf);
        frames
            .entry(pct)
            .or_default()
            .push(format!("backdrop-filter: {css}; -webkit-backdrop-filter: {css};"));
    }
    let row_gap_uses_pct = gap_frames
        .iter()
        .any(|((_, prop), (_, p))| *prop == "row-gap" && p.is_some_and(|v| v != 0.0));
    let col_gap_uses_pct = gap_frames
        .iter()
        .any(|((_, prop), (_, p))| *prop == "column-gap" && p.is_some_and(|v| v != 0.0));
    for ((pct, prop), (px, percent)) in gap_frames {
        let uses_pct = if prop == "row-gap" {
            row_gap_uses_pct
        } else {
            col_gap_uses_pct
        };
        let decl = match (px, percent) {
            (_, Some(p)) if p != 0.0 => format!("{prop}: {}%;", js_number(f64::from(p))),
            (Some(x), _) if x != 0.0 => format!("{prop}: {}px;", js_number(f64::from(x))),
            (_, Some(p)) if uses_pct => format!("{prop}: {}%;", js_number(f64::from(p))),
            (Some(x), _) => format!("{prop}: {}px;", js_number(f64::from(x))),
            (None, Some(p)) => format!("{prop}: {}%;", js_number(f64::from(p))),
            (None, None) => continue,
        };
        frames.entry(pct).or_default().push(decl);
    }

    if frames.is_empty() {
        return None;
    }

    let mut out = format!("@keyframes {name} {{\n");
    for (pct, decls) in frames {
        let _ = writeln!(out, "  {pct}% {{ {} }}", decls.join(" "));
    }
    out.push_str("}\n");
    Some(out)
}

fn collect_gradient_stops(tables: &Tables, objects: &[ElementObjectRow], parent_pos: u32) -> Vec<String> {
    let mut stops: Vec<(f32, u32)> = Vec::new();
    for obj in objects {
        if obj.parent == Some(parent_pos) && obj.kind == keys::TYPE_GRADIENT_STOP {
            let consts = object_constants(tables, obj);
            let pos = find_number(consts, keys::PROP_GRADIENT_STOP_POSITION).unwrap_or(0.0);
            let col = find_color(consts, keys::PROP_GRADIENT_STOP_COLOR).unwrap_or(0xff00_0000);
            stops.push((pos, col));
        }
    }
    stops
        .into_iter()
        .map(|(p, c)| format!("{} {}%", css_color(c), js_number(f64::from(p * 100.0))))
        .collect()
}

fn has_child_of_kind(objects: &[ElementObjectRow], parent: u32, kind: u16) -> bool {
    objects.iter().any(|o| o.parent == Some(parent) && o.kind == kind)
}

fn find_child_number(
    tables: &Tables,
    objects: &[ElementObjectRow],
    parent: u32,
    child_kind: u16,
    prop: u16,
) -> Option<f32> {
    objects
        .iter()
        .find(|o| o.parent == Some(parent) && o.kind == child_kind)
        .and_then(|o| find_number(object_constants(tables, o), prop))
}

fn find_child_bool(
    tables: &Tables,
    objects: &[ElementObjectRow],
    parent: u32,
    child_kind: u16,
    prop: u16,
) -> Option<bool> {
    objects
        .iter()
        .find(|o| o.parent == Some(parent) && o.kind == child_kind)
        .and_then(|o| find_bool(object_constants(tables, o), prop))
}

fn find_child_color(
    tables: &Tables,
    objects: &[ElementObjectRow],
    parent: u32,
    child_kind: u16,
    prop: u16,
) -> Option<u32> {
    objects
        .iter()
        .find(|o| o.parent == Some(parent) && o.kind == child_kind)
        .and_then(|o| find_color(object_constants(tables, o), prop))
}

pub fn find_number(consts: &[ConstantRow], prop: u16) -> Option<f32> {
    consts.iter().rev().find(|c| c.property == prop).and_then(|c| match c.value {
        EngineValue::Number(v) => Some(v),
        _ => None,
    })
}

pub fn find_uint(consts: &[ConstantRow], prop: u16) -> Option<u32> {
    consts.iter().rev().find(|c| c.property == prop).and_then(|c| match c.value {
        EngineValue::Unsigned(v) => Some(v),
        _ => None,
    })
}

pub fn find_bool(consts: &[ConstantRow], prop: u16) -> Option<bool> {
    consts.iter().rev().find(|c| c.property == prop).and_then(|c| match c.value {
        EngineValue::Bool(v) => Some(v),
        _ => None,
    })
}

pub fn find_color(consts: &[ConstantRow], prop: u16) -> Option<u32> {
    consts.iter().rev().find(|c| c.property == prop).and_then(|c| match c.value {
        EngineValue::Color(v) => Some(v),
        _ => None,
    })
}

pub fn find_text<'a>(tables: &'a Tables, consts: &[ConstantRow], prop: u16) -> Option<&'a str> {
    consts.iter().rev().find(|c| c.property == prop).and_then(|c| match c.value {
        EngineValue::Text(id) => tables.string(id),
        _ => None,
    })
}

pub fn find_asset<'a>(tables: &'a Tables, consts: &[ConstantRow], prop: u16) -> Option<&'a str> {
    consts.iter().rev().find(|c| c.property == prop).and_then(|c| match c.value {
        EngineValue::Asset(id) => tables.string(id),
        _ => None,
    })
}

pub fn find_object_ref(consts: &[ConstantRow], prop: u16) -> Option<u32> {
    consts.iter().rev().find(|c| c.property == prop).and_then(|c| match c.value {
        EngineValue::Object(pos) => Some(pos),
        _ => None,
    })
}
