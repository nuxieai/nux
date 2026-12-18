use crate::portable_math::PortableMath;
use std::borrow::Cow;

use serde_json::{Map, Value};

pub type JsonMap = Map<String, Value>;

pub const PRESSABLE_STYLE_BACKGROUND_COLOR_PATH: &str = "style.shape.fills[0].color";
pub const PRESSABLE_STYLE_BORDER_COLOR_PATH: &str = "style.shape.strokes[0].color";
pub const PRESSABLE_STYLE_TEXT_COLOR_PATH: &str = "style.text.runs[0].style.color";
pub const PRESSABLE_STYLE_OPACITY_PATH: &str = "style.transform.opacity";

pub mod page_composition;
pub mod portable_math;

pub mod animation_lowering;
pub mod asset_plan;
mod converter_context;
pub mod design_tokens;
pub mod document_artboard_rule;
mod document_inputs;
pub mod document_lowering;
pub mod easing;
mod env_length;
pub mod field_units;
pub mod flight_rules;
pub mod image_box;
pub mod interaction_animation_lowering;
pub mod ordinary_scene_view;
pub mod ordinary_view_rule;
pub mod rig;
pub mod rig_mesh;
mod rive_scene;
pub mod vector_geometry;
pub mod semantics;
pub mod spring_easing;
pub mod step_defaults;
mod style_drops;
pub mod text_input;
pub mod text_rule;
pub mod video;
pub use document_inputs::DocumentInput;
pub use env_length::*;
pub use field_units::*;
pub use rive_scene::*;
pub use style_drops::*;

use style_drops::{record_style_drop, record_style_drop_with_reason};

pub fn flatten_style_value(value: &Value, output: &mut JsonMap) {
    match value {
        Value::Array(items) => {
            for item in items {
                flatten_style_value(item, output);
            }
        }
        Value::Object(object) => {
            for (key, value) in object {
                if !value.is_null() && value != &Value::Bool(false) {
                    output.insert(key.clone(), value.clone());
                }
            }
        }
        _ => {}
    }
}

pub fn merge_authored_style_props(props: &JsonMap, output: &mut JsonMap) {
    if let Some(value) = props.get("style") {
        flatten_style_value(value, output);
    }
}

pub fn authored_style_for_node(system_id: &str, props: &JsonMap, inline_text: bool) -> JsonMap {
    let mut style = JsonMap::new();
    apply_authored_system_style(system_id, props, &mut style, inline_text);
    merge_authored_style_props(props, &mut style);
    style
}

pub fn authored_style_with_base(
    system_id: &str,
    props: &JsonMap,
    base_style: &JsonMap,
    inline_text: bool,
) -> JsonMap {
    let mut style = base_style.clone();
    apply_authored_system_style(system_id, props, &mut style, inline_text);
    merge_authored_style_props(props, &mut style);
    style
}

pub fn apply_authored_system_style(
    system_id: &str,
    props: &JsonMap,
    style: &mut JsonMap,
    inline_text: bool,
) {
    match system_id {
        "Text" => apply_text_system_style(props, style, inline_text),
        "Image" | "Video" => apply_image_system_style(props, style),
        _ => {}
    }
}

fn insert_style_value(style: &mut JsonMap, key: &str, value: impl Into<Value>) {
    style.insert(key.to_string(), value.into());
}

fn apply_image_system_style(props: &JsonMap, style: &mut JsonMap) {
    let object_fit = match prop_string(props, "resizeMode") {
        Some("contain") => "contain",
        _ => "cover",
    };
    insert_style_value(style, "objectFit", object_fit);
}

pub fn prop_string<'a>(props: &'a JsonMap, key: &str) -> Option<&'a str> {
    props
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn apply_text_system_style(props: &JsonMap, style: &mut JsonMap, inline_text: bool) {
    if !inline_text {
        insert_style_value(style, "fontSize", 16);
        insert_style_value(style, "color", "var(--color-on-surface)");
        insert_style_value(style, "whiteSpace", "pre-wrap");
    }

    match prop_string(props, "size") {
        Some("xs") => {
            insert_style_value(style, "fontSize", 12);
            insert_style_value(style, "lineHeight", 16);
        }
        Some("sm") => {
            insert_style_value(style, "fontSize", 14);
            insert_style_value(style, "lineHeight", 20);
        }
        Some("base") => {
            insert_style_value(style, "fontSize", 16);
            insert_style_value(style, "lineHeight", 24);
        }
        Some("lg") => {
            insert_style_value(style, "fontSize", 18);
            insert_style_value(style, "lineHeight", 28);
        }
        Some("xl") => {
            insert_style_value(style, "fontSize", 20);
            insert_style_value(style, "lineHeight", 28);
        }
        Some("2xl") => {
            insert_style_value(style, "fontSize", 24);
            insert_style_value(style, "lineHeight", 32);
        }
        Some("3xl") => {
            insert_style_value(style, "fontSize", 30);
            insert_style_value(style, "lineHeight", 36);
        }
        Some("4xl") => {
            insert_style_value(style, "fontSize", 36);
            insert_style_value(style, "lineHeight", 40);
        }
        _ => {}
    }

    match prop_string(props, "weight") {
        Some("normal") => insert_style_value(style, "fontWeight", 400),
        Some("medium") => insert_style_value(style, "fontWeight", 500),
        Some("semibold") => insert_style_value(style, "fontWeight", 600),
        Some("bold") => insert_style_value(style, "fontWeight", 700),
        _ => {}
    }

    match prop_string(props, "color") {
        Some("foreground") => insert_style_value(style, "color", "var(--color-on-surface)"),
        Some("muted") => insert_style_value(style, "color", "var(--color-on-surface-variant)"),
        Some("primary") => insert_style_value(style, "color", "var(--color-primary)"),
        Some("secondary") => insert_style_value(style, "color", "var(--color-on-secondary)"),
        Some("accent") => insert_style_value(style, "color", "var(--color-on-tertiary)"),
        Some("destructive") => insert_style_value(style, "color", "var(--color-error)"),
        _ => {}
    }

    match prop_string(props, "align") {
        Some("leading") => insert_style_value(style, "textAlign", "left"),
        Some("center") => insert_style_value(style, "textAlign", "center"),
        Some("trailing") => insert_style_value(style, "textAlign", "right"),
        _ => {}
    }
}

/// Whether a record value edge may write `value` for `longhand` in place
/// (UNIV-6292). The list is closed: only the shapes the record edge sweep
/// proves equal to a cold mount, and every other value is a structural
/// edit, main's path. Proven:
///
/// - a size, limit, flex basis, gap or padding: a literal pixel length of
///   zero or more (a number, or a number with `px`);
/// - a margin or inset: a literal pixel length of any sign;
/// - `flexGrow` and `flexShrink`: a number of zero or more; `aspectRatio`:
///   a number above zero.
///
/// Not proven, so structural: a percentage, `auto`, a keyword, a token
/// reference, `calc()`, `env()`, a negative size (a cold mount drops it and
/// falls back to the box's other sizing), and any other longhand. The
/// lowering lists only such values as record inputs, and an editor writes
/// only such values into a record in place.
pub fn record_value_in_place(longhand: &str, value: &Value) -> bool {
    let pixels = || match value {
        Value::Number(number) => number.as_f64().filter(|number| number.is_finite()),
        Value::String(text) => {
            let text = text.trim();
            text.strip_suffix("px")
                .unwrap_or(text)
                .trim_end()
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
        }
        _ => None,
    };
    let number = || value.as_f64().filter(|number| number.is_finite());
    match longhand {
        "width" | "height" | "minWidth" | "minHeight" | "maxWidth" | "maxHeight"
        | "flexBasis" | "rowGap" | "columnGap" | "gap" | "paddingTop" | "paddingRight"
        | "paddingBottom" | "paddingLeft" => pixels().is_some_and(|pixels| pixels >= 0.0),
        "marginTop" | "marginRight" | "marginBottom" | "marginLeft" | "top" | "right"
        | "bottom" | "left" => pixels().is_some(),
        "flexGrow" | "flexShrink" => number().is_some_and(|number| number >= 0.0),
        "aspectRatio" => number().is_some_and(|number| number > 0.0),
        _ => false,
    }
}

pub fn css_variable_reference(value: &str) -> Option<(&str, Option<&str>)> {
    let trimmed = value.trim();
    let inner = trimmed.strip_prefix("var(")?.strip_suffix(')')?.trim();
    if !inner.starts_with("--") {
        return None;
    }
    let mut depth = 0_u32;
    let mut split_at = None;
    for (index, char_) in inner.char_indices() {
        match char_ {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                split_at = Some(index);
                break;
            }
            _ => {}
        }
    }
    let (variable, fallback) = match split_at {
        Some(index) => (&inner[..index], Some(&inner[index + 1..])),
        None => (inner, None),
    };
    let variable = variable.trim();
    if variable.is_empty() {
        return None;
    }
    let fallback = fallback.map(str::trim).filter(|value| !value.is_empty());
    Some((variable, fallback))
}

pub fn resolve_style_value<'a>(value: &'a Value, design_tokens: &'a JsonMap) -> Cow<'a, Value> {
    trace_style_value_dependencies(value, design_tokens, 0);
    resolve_style_value_with_depth(value, design_tokens, 0)
}

fn trace_style_value_dependencies(value: &Value, design_tokens: &JsonMap, depth: u8) {
    if depth > 8 || !document_inputs::css_variable_trace_active() {
        return;
    }
    let Some(raw) = value.as_str() else {
        return;
    };
    let Some((variable, fallback)) = css_variable_reference(raw) else {
        return;
    };
    document_inputs::record_css_variable_input(variable);
    if let Some(token_value) = design_tokens.get(variable) {
        trace_style_value_dependencies(token_value, design_tokens, depth + 1);
        return;
    }
    if let Some(alias) = legacy_design_token_alias(variable) {
        document_inputs::record_css_variable_input(&alias);
        if let Some(token_value) = design_tokens.get(&alias) {
            trace_style_value_dependencies(token_value, design_tokens, depth + 1);
            return;
        }
    }
    if let Some(fallback) = fallback {
        trace_style_value_dependencies(
            &Value::String(fallback.to_string()),
            design_tokens,
            depth + 1,
        );
    }
}

fn resolve_style_value_with_depth<'a>(
    value: &'a Value,
    design_tokens: &'a JsonMap,
    depth: u8,
) -> Cow<'a, Value> {
    if depth > 8 {
        return Cow::Borrowed(value);
    }
    let Some(raw) = value.as_str() else {
        return Cow::Borrowed(value);
    };
    let Some((variable, fallback)) = css_variable_reference(raw) else {
        return Cow::Borrowed(value);
    };
    if let Some(token_value) = design_tokens.get(variable) {
        return resolve_style_value_with_depth(token_value, design_tokens, depth + 1);
    }
    if let Some(alias) = legacy_design_token_alias(variable) {
        if let Some(token_value) = design_tokens.get(&alias) {
            return resolve_style_value_with_depth(token_value, design_tokens, depth + 1);
        }
    }
    if let Some(fallback) = fallback {
        let fallback_value = Value::String(fallback.to_string());
        return Cow::Owned(
            resolve_style_value_with_depth(&fallback_value, design_tokens, depth + 1).into_owned(),
        );
    }
    Cow::Borrowed(value)
}

fn legacy_design_token_alias(variable: &str) -> Option<String> {
    variable
        .strip_prefix("--color-")
        .map(|suffix| format!("--{suffix}"))
}

pub fn finite_number(value: Option<&Value>, design_tokens: &JsonMap) -> Option<f32> {
    let original = value?;
    let resolved = resolve_style_value(original, design_tokens);
    let number = match resolved.as_ref() {
        Value::Number(number) => number
            .as_f64()
            .filter(|value| value.is_finite())
            .map(|value| value as f32),
        // Design-token values are CSS strings and commonly carry a px unit
        // ("32px" font sizes, "-0.6px" tracking). Accept the px suffix here
        // the same way authored_length_value does, so numeric style fields
        // resolved from tokens don't silently fall back to defaults.
        Value::String(value) => {
            let trimmed = value.trim();
            trimmed.parse::<f32>().ok().or_else(|| {
                trimmed
                    .strip_suffix("px")
                    .and_then(|value| value.trim().parse::<f32>().ok())
            })
        }
        _ => None,
    }
    .filter(|value| value.is_finite());
    if number.is_none() {
        record_style_drop(original, resolved.as_ref());
    }
    number
}

pub fn number_field(style: &JsonMap, design_tokens: &JsonMap, key: &str) -> Option<f32> {
    with_style_drop_property(key, || finite_number(style.get(key), design_tokens))
}

/// CSS initial font size used when a percent-authored `fontSize` has no
/// explicit ancestor value. The React/static renderer has the same 16px
/// initial value through its Text base style.
pub const DEFAULT_FONT_SIZE_PX: f32 = 16.0;

/// Normal resolution keeps the inherited basis alongside the resolved number
/// so extracting a subtree can preserve a relative font-size recipe.
pub(crate) struct ResolvedFontSize {
    pub pixels: f32,
    pub inherited_basis: Option<f32>,
}

pub(crate) fn resolved_font_size_value(
    value: Option<&Value>,
    design_tokens: &JsonMap,
    inherited_font_size: f32,
) -> Option<ResolvedFontSize> {
    let original = value?;
    let resolved = resolve_style_value(original, design_tokens);
    let inherited_font_size = if inherited_font_size.is_finite() && inherited_font_size > 0.0 {
        inherited_font_size
    } else {
        DEFAULT_FONT_SIZE_PX
    };
    let mut uses_inherited_basis = false;
    let result = match resolved.as_ref() {
        Value::Number(number) => number.as_f64().map(|value| value as f32),
        Value::String(raw) => {
            let raw = raw.trim();
            if let Some(percent) = raw.strip_suffix('%') {
                uses_inherited_basis = true;
                percent
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .map(|percent| inherited_font_size * percent / 100.0)
            } else {
                raw.parse::<f32>().ok().or_else(|| {
                    raw.strip_suffix("px")
                        .and_then(|value| value.trim().parse::<f32>().ok())
                })
            }
        }
        _ => None,
    }
    .filter(|value| value.is_finite() && *value > 0.0);
    if result.is_none() {
        record_style_drop(original, resolved.as_ref());
    }
    result.map(|pixels| ResolvedFontSize {
        pixels,
        inherited_basis: uses_inherited_basis.then_some(inherited_font_size),
    })
}

/// Resolve authored font size against the cascade-effective parent size.
pub fn font_size_px_value(
    value: Option<&Value>,
    design_tokens: &JsonMap,
    inherited_font_size: f32,
) -> Option<f32> {
    resolved_font_size_value(value, design_tokens, inherited_font_size).map(|size| size.pixels)
}

pub fn font_size_px_field(
    style: &JsonMap,
    design_tokens: &JsonMap,
    inherited_font_size: f32,
) -> Option<f32> {
    with_style_drop_property("fontSize", || {
        font_size_px_value(style.get("fontSize"), design_tokens, inherited_font_size)
    })
}

/// Multiplier-vs-px boundary for authored line heights, shared with the TS
/// DESIGN.md parser (`lineHeightToPx` in
/// apps/nuxie-dashboard/src/shared/core/ai/design-md-parser.ts). The DS
/// generation contract documents lineHeight as a unitless multiplier of the
/// font size ("1.05"); React-Native-style inline dialect authors absolute px
/// numbers ("22"). No real px line height is below this limit and no real
/// multiplier is at or above it.
pub const LINE_HEIGHT_MULTIPLIER_LIMIT: f32 = 5.0;

const LINE_HEIGHT_DEFAULT_FONT_SIZE: f32 = 16.0;

/// Resolve an authored lineHeight into px. `"Npx"` strings are absolute px;
/// `"N%"` strings and unitless values below [`LINE_HEIGHT_MULTIPLIER_LIMIT`]
/// are CSS-style multipliers of the resolved font size; unitless values at or
/// above the limit are absolute px.
pub fn line_height_px_value(
    value: Option<&Value>,
    design_tokens: &JsonMap,
    font_size: Option<f32>,
) -> Option<f32> {
    let value = value?;
    let resolved = resolve_style_value(value, design_tokens);
    let line_height = line_height_px_from_resolved(resolved.as_ref(), font_size);
    if line_height.is_none() {
        with_style_drop_property("lineHeight", || {
            record_style_drop(value, resolved.as_ref());
        });
    }
    line_height
}

fn line_height_px_from_resolved(resolved: &Value, font_size: Option<f32>) -> Option<f32> {
    enum LineHeight {
        Px(f32),
        Multiplier(f32),
    }
    let line_height = match resolved {
        Value::Number(number) => {
            let number = number.as_f64()? as f32;
            if (0.0..LINE_HEIGHT_MULTIPLIER_LIMIT).contains(&number) {
                LineHeight::Multiplier(number)
            } else {
                LineHeight::Px(number)
            }
        }
        Value::String(raw) => {
            let raw = raw.trim();
            if let Some(px) = raw.strip_suffix("px") {
                LineHeight::Px(px.trim().parse::<f32>().ok()?)
            } else if let Some(percent) = raw.strip_suffix('%') {
                LineHeight::Multiplier(percent.trim().parse::<f32>().ok()? / 100.0)
            } else {
                let number = raw.parse::<f32>().ok()?;
                if (0.0..LINE_HEIGHT_MULTIPLIER_LIMIT).contains(&number) {
                    LineHeight::Multiplier(number)
                } else {
                    LineHeight::Px(number)
                }
            }
        }
        _ => return None,
    };
    match line_height {
        LineHeight::Px(px) => Some(px),
        LineHeight::Multiplier(multiplier) => {
            Some(multiplier * font_size.unwrap_or(LINE_HEIGHT_DEFAULT_FONT_SIZE))
        }
    }
    .filter(|value| value.is_finite())
}

/// Resolve the `lineHeight` key of an authored style into px, using the same
/// style's resolved `fontSize` as the multiplier basis.
pub fn line_height_px_field(style: &JsonMap, design_tokens: &JsonMap) -> Option<f32> {
    // The fontSize read here is a speculative probe (the text-style builder
    // records fontSize drops through its own field read); only the lineHeight
    // value itself should record a drop from this helper.
    let font_size = with_style_drop_recording_suppressed(|| {
        finite_number(style.get("fontSize"), design_tokens)
    });
    line_height_px_value(style.get("lineHeight"), design_tokens, font_size)
}

pub fn u32_field(style: &JsonMap, design_tokens: &JsonMap, key: &str) -> Option<u32> {
    number_field(style, design_tokens, key).map(|value| value.max(0.0).round() as u32)
}

pub fn string_value(value: Option<&Value>, design_tokens: &JsonMap) -> Option<String> {
    let original = value?;
    let resolved = resolve_style_value(original, design_tokens);
    let result = resolved
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    // String fields pass unresolved var() references and leaked {token}
    // placeholders through verbatim; downstream matches then silently ignore
    // the garbage, so record it like a dropped value.
    if let Some(text) = &result {
        if text.contains("var(") || text.contains('{') {
            record_style_drop(original, resolved.as_ref());
        }
    }
    result
}

pub fn string_field(style: &JsonMap, design_tokens: &JsonMap, key: &str) -> Option<String> {
    with_style_drop_property(key, || string_value(style.get(key), design_tokens))
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredLayoutLength {
    pub value: Option<f32>,
    pub unit: Option<String>,
}

impl AuthoredLayoutLength {
    pub fn px_value(&self) -> Option<f32> {
        let value = self.value?;
        (self.unit.as_deref().unwrap_or("px") == "px" && value.is_finite()).then_some(value)
    }

    pub fn is_percent(&self) -> bool {
        self.unit.as_deref() == Some("percent")
    }

    pub fn is_auto(&self) -> bool {
        self.unit.as_deref() == Some("auto")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredLayoutBoxEdges {
    pub top: Option<AuthoredLayoutLength>,
    pub right: Option<AuthoredLayoutLength>,
    pub bottom: Option<AuthoredLayoutLength>,
    pub left: Option<AuthoredLayoutLength>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredLayoutTransform {
    pub x: Option<AuthoredLayoutLength>,
    pub y: Option<AuthoredLayoutLength>,
    pub rotation: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub opacity: Option<f32>,
    pub z_index: Option<f64>,
    /// CSS `transform-origin` as fractions of the box (0.5, 0.5 is the
    /// center). `None` means the CSS default, the center (UNIV-3469).
    pub origin: Option<(f32, f32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredLayout {
    pub width: Option<AuthoredLayoutLength>,
    pub height: Option<AuthoredLayoutLength>,
    pub clip: Option<bool>,
    pub overflow: Option<String>,
    pub overflow_x: Option<String>,
    pub overflow_y: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AuthoredLayoutStyle {
    pub display: Option<String>,
    /// CSS `box-sizing`; omitted is CSS's content-box.
    pub box_sizing: Option<String>,
    pub position_type: Option<String>,
    pub flex_direction: Option<String>,
    pub direction: Option<String>,
    pub align_content: Option<String>,
    pub align_items: Option<String>,
    pub align_self: Option<String>,
    pub justify_content: Option<String>,
    pub justify_items: Option<String>,
    pub justify_self: Option<String>,
    pub flex_wrap: Option<String>,
    pub flex: Option<f32>,
    pub flex_grow: Option<f32>,
    pub flex_shrink: Option<f32>,
    pub flex_basis: Option<AuthoredLayoutLength>,
    pub aspect_ratio: Option<f32>,
    pub min_width: Option<AuthoredLayoutLength>,
    pub min_height: Option<AuthoredLayoutLength>,
    pub max_width: Option<AuthoredLayoutLength>,
    pub max_height: Option<AuthoredLayoutLength>,
    pub gap_horizontal: Option<AuthoredLayoutLength>,
    pub gap_vertical: Option<AuthoredLayoutLength>,
    pub border: Option<AuthoredLayoutBoxEdges>,
    pub padding: Option<AuthoredLayoutBoxEdges>,
    pub margin: Option<AuthoredLayoutBoxEdges>,
    pub position: Option<AuthoredLayoutBoxEdges>,
    pub corner_radius: Option<AuthoredCornerRadii>,
    /// CSS `z-index`, an integer; omitted is `auto`.
    pub z_index: Option<f32>,
}

/// Per-corner CSS radius values retained until the view's own border-box is
/// known. Percent radii are relative to that box, so collapsing them to a
/// number in the token parser either drops them or guesses the wrong basis.
#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredCornerRadii {
    pub top_left: Option<AuthoredLayoutLength>,
    pub top_right: Option<AuthoredLayoutLength>,
    pub bottom_right: Option<AuthoredLayoutLength>,
    pub bottom_left: Option<AuthoredLayoutLength>,
}

impl AuthoredCornerRadii {
    /// Resolve the circular-radii representation supported by the Rive
    /// Rectangle. CSS percentage corner radii have independent horizontal and
    /// vertical bases; Rive exposes one radius per corner, so the inscribed
    /// circular value uses the smaller axis. Square/circle authored cases are
    /// therefore exact, while non-square ellipses remain bounded and stable.
    pub fn resolve_for_box(&self, width: f32, height: f32) -> SceneViewCornerRadii {
        let basis = width.min(height).max(0.0);
        let resolve = |value: Option<&AuthoredLayoutLength>| {
            let value = value?;
            match (value.unit.as_deref(), value.value) {
                (Some("percent"), Some(percent)) if percent.is_finite() => {
                    Some((basis * percent / 100.0).max(0.0))
                }
                (Some("px") | None, Some(px)) if px.is_finite() => Some(px.max(0.0)),
                _ => None,
            }
        };
        SceneViewCornerRadii {
            top_left: resolve(self.top_left.as_ref()),
            top_right: resolve(self.top_right.as_ref()),
            bottom_right: resolve(self.bottom_right.as_ref()),
            bottom_left: resolve(self.bottom_left.as_ref()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredLayoutProjection {
    pub transform: Option<AuthoredLayoutTransform>,
    pub layout: Option<AuthoredLayout>,
    pub layout_style: Option<AuthoredLayoutStyle>,
}

pub fn authored_length_value(
    value: Option<&Value>,
    design_tokens: &JsonMap,
) -> Option<AuthoredLayoutLength> {
    let original = value?;
    let resolved = resolve_style_value(original, design_tokens);
    let length = authored_length_from_resolved(resolved.as_ref());
    if length.is_none() {
        record_style_drop(original, resolved.as_ref());
    }
    length
}

fn authored_length_from_resolved(value: &Value) -> Option<AuthoredLayoutLength> {
    if let Some(number) = value.as_f64().filter(|value| value.is_finite()) {
        return Some(AuthoredLayoutLength {
            value: Some(number as f32),
            unit: Some("px".to_string()),
        });
    }
    let raw = value.as_str()?.trim();
    if raw == "auto" {
        return Some(AuthoredLayoutLength {
            value: None,
            unit: Some("auto".to_string()),
        });
    }
    // CSS sizing keywords (docs/CSS_LAYOUT.md 1.3): carried by name for the
    // runtime's CSS layout; `none` is a maximum's initial value and
    // `content` a flex basis.
    if matches!(
        raw,
        "min-content" | "max-content" | "fit-content" | "none" | "content"
    ) {
        return Some(AuthoredLayoutLength {
            value: None,
            unit: Some(raw.to_string()),
        });
    }
    if let Some(number) = raw
        .strip_suffix("px")
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
    {
        return Some(AuthoredLayoutLength {
            value: Some(number),
            unit: Some("px".to_string()),
        });
    }
    if let Some(number) = raw
        .strip_suffix('%')
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
    {
        return Some(AuthoredLayoutLength {
            value: Some(number),
            unit: Some("percent".to_string()),
        });
    }
    // Viewport units map to percent-of-parent. Agent-authored screen roots
    // use minHeight:100vh to fill the screen, and a screen root's parent is
    // the artboard, so percent is exact there. For nested nodes this is an
    // approximation (percent of the parent box, not of the viewport) that
    // keeps preview and publish moving together.
    if let Some(number) = raw
        .strip_suffix("vh")
        .or_else(|| raw.strip_suffix("vw"))
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
    {
        return Some(AuthoredLayoutLength {
            value: Some(number),
            unit: Some("percent".to_string()),
        });
    }
    raw.parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| AuthoredLayoutLength {
            value: Some(value),
            unit: Some("px".to_string()),
        })
}

pub fn authored_length_field(
    style: &JsonMap,
    design_tokens: &JsonMap,
    key: &str,
) -> Option<AuthoredLayoutLength> {
    with_style_drop_property(key, || authored_length_value(style.get(key), design_tokens))
}

fn authored_edge_length(
    style: &JsonMap,
    design_tokens: &JsonMap,
    keys: &[&str],
) -> Option<AuthoredLayoutLength> {
    let (key, value) = keys
        .iter()
        .find_map(|key| style.get(*key).map(|value| (*key, value)))?;
    with_style_drop_property(key, || authored_length_value(Some(value), design_tokens))
}

/// Parse a CSS 2/3/4-value box shorthand ("12px 16px", "8px 12px 16px",
/// "8px 12px 16px 20px") into per-edge lengths with CSS semantics. The value
/// is token-resolved first, so `padding: var(--card-padding)` with a token
/// value of "24px 16px" lands here. Single values are handled by the plain
/// per-edge fallback path.
fn authored_shorthand_box_edges(
    value: &serde_json::Value,
    design_tokens: &JsonMap,
) -> Option<AuthoredLayoutBoxEdges> {
    let resolved = resolve_style_value(value, design_tokens);
    let raw = resolved.as_str()?.trim();
    let parts = raw.split_whitespace().collect::<Vec<_>>();
    if !(2..=4).contains(&parts.len()) {
        return None;
    }
    let lengths = parts
        .iter()
        .map(|part| authored_length_value(Some(&Value::String((*part).to_string())), design_tokens))
        .collect::<Option<Vec<_>>>()?;
    let (top, right, bottom, left) = match lengths.as_slice() {
        [vertical, horizontal] => (vertical, horizontal, vertical, horizontal),
        [top, horizontal, bottom] => (top, horizontal, bottom, horizontal),
        [top, right, bottom, left] => (top, right, bottom, left),
        _ => return None,
    };
    Some(AuthoredLayoutBoxEdges {
        top: Some(top.clone()),
        right: Some(right.clone()),
        bottom: Some(bottom.clone()),
        left: Some(left.clone()),
    })
}

pub fn authored_box_edges(
    style: &JsonMap,
    design_tokens: &JsonMap,
    prefix: &str,
) -> Option<AuthoredLayoutBoxEdges> {
    let horizontal = format!("{prefix}Horizontal");
    let vertical = format!("{prefix}Vertical");
    // Probing: a plain single value ("16px") is expected to fail shorthand
    // parsing and fall through to the per-edge path below, so don't record
    // its per-part parse attempts as drops.
    let shorthand = style.get(prefix).and_then(|value| {
        with_style_drop_recording_suppressed(|| authored_shorthand_box_edges(value, design_tokens))
    });
    let top_key = format!("{prefix}Top");
    let right_key = format!("{prefix}Right");
    let bottom_key = format!("{prefix}Bottom");
    let left_key = format!("{prefix}Left");
    // When the shorthand parsed, the raw prefix key must not be re-probed as
    // a single length — that probe always fails on a multi-value string and
    // would record a false drop for a fully supported value. When the
    // shorthand did NOT parse (single value, or a shorthand with an
    // unparseable part), the prefix key stays in the probe chain so a broken
    // shorthand records a real drop for the padding/margin property.
    let edge_length = |edge_key: &str, axis_key: &str| {
        if shorthand.is_some() {
            authored_edge_length(style, design_tokens, &[edge_key, axis_key])
        } else {
            authored_edge_length(style, design_tokens, &[edge_key, axis_key, prefix])
        }
    };
    let top = edge_length(&top_key, &vertical)
        .or_else(|| shorthand.as_ref().and_then(|edges| edges.top.clone()));
    let right = edge_length(&right_key, &horizontal)
        .or_else(|| shorthand.as_ref().and_then(|edges| edges.right.clone()));
    let bottom = edge_length(&bottom_key, &vertical)
        .or_else(|| shorthand.as_ref().and_then(|edges| edges.bottom.clone()));
    let left = edge_length(&left_key, &horizontal)
        .or_else(|| shorthand.as_ref().and_then(|edges| edges.left.clone()));
    (top.is_some() || right.is_some() || bottom.is_some() || left.is_some()).then_some(
        AuthoredLayoutBoxEdges {
            top,
            right,
            bottom,
            left,
        },
    )
}

pub fn authored_position_edges(
    style: &JsonMap,
    design_tokens: &JsonMap,
) -> Option<AuthoredLayoutBoxEdges> {
    let top = authored_length_field(style, design_tokens, "top");
    let right = authored_length_field(style, design_tokens, "right");
    let bottom = authored_length_field(style, design_tokens, "bottom");
    let left = authored_length_field(style, design_tokens, "left");
    (top.is_some() || right.is_some() || bottom.is_some() || left.is_some()).then_some(
        AuthoredLayoutBoxEdges {
            top,
            right,
            bottom,
            left,
        },
    )
}

// --- Resolved shorthand expansion (design-token var() contract) --------------
// Lone-var() CSS shorthands ride the wire raw
// (specs/design-token-var-contract-spec.md): the TS parser cannot know a
// token's arity, so `border: var(--x)`, `border-radius: var(--x)` with a
// multi-value token, `gap: var(--x)`, and multi-value `borderWidth` tokens
// are expanded HERE, after resolve_style_value, with the same grammar the TS
// parser applies to literal multi-token values at parse time. Longhand keys
// always win over shorthand-derived values (the parser's family-clearing
// already encoded the authored cascade).

/// Split a resolved shorthand value on top-level whitespace ("1px solid
/// rgb(0, 0, 0)" is three tokens — spaces inside function groups don't split).
fn split_resolved_shorthand_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut depth = 0_u32;
    let mut current = String::new();
    for char_ in raw.chars() {
        match char_ {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if char_.is_whitespace() && depth == 0 {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(char_);
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// A width token of a resolved shorthand: bare number or `Npx`.
fn resolved_width_token(token: &str) -> Option<f32> {
    token
        .parse::<f32>()
        .ok()
        .or_else(|| {
            token
                .strip_suffix("px")
                .and_then(|value| value.trim().parse::<f32>().ok())
        })
        .filter(|value| value.is_finite())
}

/// Expand 2–4 numeric tokens with CSS box-edge semantics -> [top, right,
/// bottom, left].
fn resolved_numeric_box_edges(raw: &str) -> Option<[f32; 4]> {
    let parts = split_resolved_shorthand_tokens(raw.trim());
    if !(2..=4).contains(&parts.len()) {
        return None;
    }
    let numbers = parts
        .iter()
        .map(|part| resolved_width_token(part))
        .collect::<Option<Vec<_>>>()?;
    Some(match numbers.as_slice() {
        [vertical, horizontal] => [*vertical, *horizontal, *vertical, *horizontal],
        [top, horizontal, bottom] => [*top, *horizontal, *bottom, *horizontal],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => return None,
    })
}

/// Expand 2–4 px/percent tokens with CSS border-radius corner semantics ->
/// [top-left, top-right, bottom-right, bottom-left]. Elliptical `/` radii
/// have no per-corner scalar representation and stay unparsed (the caller's
/// fallback path records the typed drop).
fn resolved_corner_radii(raw: &str, design_tokens: &JsonMap) -> Option<[AuthoredLayoutLength; 4]> {
    let raw = raw.trim();
    if raw.contains('/') {
        return None;
    }
    let parts = split_resolved_shorthand_tokens(raw);
    if !(2..=4).contains(&parts.len()) {
        return None;
    }
    let lengths = parts
        .iter()
        .map(|part| {
            authored_length_value(Some(&Value::String(part.clone())), design_tokens).filter(
                |length| {
                    matches!(length.unit.as_deref(), Some("px" | "percent"))
                        && length
                            .value
                            .is_some_and(|value| value.is_finite() && value >= 0.0)
                },
            )
        })
        .collect::<Option<Vec<_>>>()?;
    Some(match lengths.as_slice() {
        [a, b] => [a.clone(), b.clone(), a.clone(), b.clone()],
        [a, b, c] => [a.clone(), b.clone(), c.clone(), b.clone()],
        [a, b, c, d] => [a.clone(), b.clone(), c.clone(), d.clone()],
        _ => return None,
    })
}

const BORDER_SHORTHAND_SIDE_KEYS: [&str; 4] =
    ["borderTop", "borderRight", "borderBottom", "borderLeft"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum ResolvedBorderStyleKind {
    /// `none` / `hidden` — the border is intentionally absent; contribute
    /// nothing and record nothing.
    Suppressed,
    Solid,
    Dashed,
    Dotted,
    /// A style keyword the renderer can't draw (double, groove, …): render
    /// solid as best effort and record a typed drop (locked decision #1).
    Unsupported,
}

/// The border style channel both renderers stroke with. Solid, dashed and
/// dotted render faithfully; everything else degrades to solid with a typed
/// drop before this enum is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthoredBorderStyle {
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AtomicBorderStyle {
    Unspecified,
    Suppressed,
    Draw(AuthoredBorderStyle),
    Unsupported,
}

/// Target dash pattern (on-length, off-length) for a border style at a
/// stroke width, matching Chromium's border painting targets (measured
/// empirically): wide (>= 3px) dashed borders use 2w dashes with w gaps,
/// thin dashed borders use 3w dashes with 2w gaps. Dotted borders use a
/// near-zero ON run with 2w center spacing; a round stroke cap turns each run
/// into one w-diameter dot. The run must be non-zero because a zero-valued
/// Rive property is omitted from the binary record and would fall back to the
/// schema default. Solid has no pattern. The gap is the flexible term:
/// [`fitted_border_dash_runs`] keeps the dash length fixed and stretches
/// the gaps per side so a full dash lands on every corner, exactly like
/// Chromium fits each border side independently.
pub fn border_style_dash_pattern(
    style: AuthoredBorderStyle,
    stroke_width: f32,
) -> Option<(f32, f32)> {
    let width = if stroke_width.is_finite() && stroke_width > 0.0 {
        stroke_width
    } else {
        1.0
    };
    match style {
        AuthoredBorderStyle::Solid => None,
        AuthoredBorderStyle::Dashed if width >= 3.0 => Some((2.0 * width, width)),
        AuthoredBorderStyle::Dashed => Some((3.0 * width, 2.0 * width)),
        AuthoredBorderStyle::Dotted => Some((
            DOTTED_BORDER_DASH_EPSILON,
            2.0 * width - DOTTED_BORDER_DASH_EPSILON,
        )),
    }
}

/// A representable, non-zero run keeps `Dash.length` present without visibly
/// extending the round caps into a capsule. The former 0.25px run added half
/// a backing pixel at DPR 2 and made dots measurably wider than CSS circles.
/// This power-of-two fraction survives f32 encoding while adding only
/// 1/256 backing pixel at DPR 4.
pub const DOTTED_BORDER_DASH_EPSILON: f32 = 1.0 / 1024.0;

/// Per-corner radii of the stroke's rectangle path (the border-box rect,
/// radii already inset by half the stroke width — the values fed to the
/// path, not the authored CSS radii), in path order: top-left, top-right,
/// bottom-right, bottom-left.
pub type BorderCornerRadii = [f32; 4];

/// Fit a border dash pattern per side the way Chromium paints dashed and
/// dotted borders: the dash length `d` stays fixed and each side gets
/// `n = round((L - d) / (d + g0)) + 1` dashes with its gap stretched to
/// `(L - n·d) / (n - 1)`, so a full dash starts and ends exactly on each
/// corner (`L` is the side length, `(d, g0)` the target pattern from
/// [`border_style_dash_pattern`]).
///
/// `width`/`height` are the dimensions of the rectangle path the stroke
/// rides and `corner_overhang` is how far the CSS border-box corner
/// extends past the path corner along each side: 0 when the stroke rides
/// the border-box rectangle itself, half the stroke width when it rides a
/// centerline-inset rectangle. The per-side fit always happens in
/// border-box lengths (path side + 2·overhang), so both path conventions
/// produce Chromium's dash positions. Returns the alternating run sequence
/// (first run ON) along the closed path, which starts at the top-left
/// corner and winds clockwise — top, right, bottom, left, per the Rive
/// `Rectangle` vertex order. The top-left corner dash is split across the
/// wrap point (the sequence leads with the top side's first dash and ends
/// with the left side's last dash), so consumers emit the runs with a zero
/// dash offset. Runs sum exactly to the path perimeter; corner arcs are
/// absorbed into their corner dash. Sides too short to fit two dashes
/// render solid and merge into the adjacent corner dashes. Returns `None`
/// when no side fits a dash pattern (the border renders solid) or any
/// input is degenerate.
pub fn fitted_border_dash_runs(
    target_dash: f32,
    target_gap: f32,
    width: f32,
    height: f32,
    corner_radii: BorderCornerRadii,
    corner_overhang: f32,
) -> Option<Vec<f32>> {
    if !(target_dash.is_finite() && target_dash > 0.0)
        || !(target_gap.is_finite() && target_gap > 0.0)
        || !(width.is_finite() && width > 0.0)
        || !(height.is_finite() && height > 0.0)
        || !corner_overhang.is_finite()
        || corner_overhang < 0.0
    {
        return None;
    }
    let d = target_dash;
    let g0 = target_gap;
    let overhang = corner_overhang;
    if d <= overhang {
        let radii = corner_radii.map(|radius| {
            if radius.is_finite() && radius > 0.0 {
                radius
            } else {
                0.0
            }
        });
        let arcs = radii.map(|radius| radius * std::f32::consts::FRAC_PI_2);
        let sides = [
            (width - radii[0] - radii[1]).max(0.0) + (arcs[0] + arcs[1]) / 2.0,
            (height - radii[1] - radii[2]).max(0.0) + (arcs[1] + arcs[2]) / 2.0,
            (width - radii[2] - radii[3]).max(0.0) + (arcs[2] + arcs[3]) / 2.0,
            (height - radii[3] - radii[0]).max(0.0) + (arcs[3] + arcs[0]) / 2.0,
        ];
        let target_step = d + g0;
        let intervals = sides.map(|side| ((side / target_step).round() as usize).max(1));
        let gaps = std::array::from_fn::<_, 4, _>(|index| {
            (sides[index] / intervals[index] as f32 - d).max(0.0)
        });
        if gaps.iter().any(|gap| !gap.is_finite() || *gap <= 0.0) {
            return None;
        }

        // The first dot is centered on the path's top-left corner by the
        // caller's -d/2 offset. Every side owns only the intervals after its
        // leading corner; the final left-side interval closes back onto that
        // same first dot, so the emitted array ends with an OFF run.
        let interval_count = intervals.iter().sum::<usize>();
        let mut runs = Vec::with_capacity(interval_count * 2);
        runs.push(d);
        let mut emitted_intervals = 0usize;
        for side in 0..4 {
            for _ in 0..intervals[side] {
                runs.push(gaps[side]);
                emitted_intervals += 1;
                if emitted_intervals < interval_count {
                    runs.push(d);
                }
            }
        }
        return Some(runs);
    }
    // The portion of a corner dash that lies on the path past the corner
    // point: Chromium's corner dash covers border-box [0, d] along the
    // side, which starts `overhang` before the path corner.
    let corner_reach = d - overhang;
    if corner_reach <= 0.0 {
        return None;
    }

    // Path geometry in order from the top-left corner: sides top, right,
    // bottom, left; corner c sits at the start of side c.
    let sides = [width, height, width, height];
    let radii = corner_radii.map(|radius| {
        if radius.is_finite() && radius > 0.0 {
            radius
        } else {
            0.0
        }
    });
    let arcs = [
        radii[0] * std::f32::consts::FRAC_PI_2,
        radii[1] * std::f32::consts::FRAC_PI_2,
        radii[2] * std::f32::consts::FRAC_PI_2,
        radii[3] * std::f32::consts::FRAC_PI_2,
    ];
    let straight = [
        (sides[0] - radii[0] - radii[1]).max(0.0),
        (sides[1] - radii[1] - radii[2]).max(0.0),
        (sides[2] - radii[2] - radii[3]).max(0.0),
        (sides[3] - radii[3] - radii[0]).max(0.0),
    ];

    // Per-side dash count and fitted gap, or None when the side renders
    // solid (too short for two dashes). The fit runs in border-box lengths.
    let mut side_fits: [Option<(i64, f32)>; 4] = [None; 4];
    let mut any_fitted = false;
    for (side, slot) in side_fits.iter_mut().enumerate() {
        let fit_length = straight[side] + 2.0 * overhang;
        let n = (((fit_length - d) / (d + g0)).round() as i64 + 1).max(1);
        if n < 2 {
            continue;
        }
        let gap = (fit_length - n as f32 * d) / (n - 1) as f32;
        if gap <= 0.0 {
            continue;
        }
        *slot = Some((n, gap));
        any_fitted = true;
    }
    if !any_fitted {
        return None;
    }

    // Walk the path emitting primitive (on, length) items, then coalesce:
    // adjacent sides' corner dashes and any corner arc merge into a single
    // ON run. Path start sits at the top-left corner: lead with the second
    // half of its arc; the first half closes the sequence after the left
    // side so the pattern wraps into a contiguous corner dash.
    let mut items: Vec<(bool, f32)> = Vec::new();
    items.push((true, arcs[0] / 2.0));
    for side in 0..4 {
        match side_fits[side] {
            Some((n, gap)) => {
                items.push((true, corner_reach));
                items.push((false, gap));
                for _ in 0..(n - 2) {
                    items.push((true, d));
                    items.push((false, gap));
                }
                items.push((true, corner_reach));
            }
            None => items.push((true, straight[side])),
        }
        let next_corner = (side + 1) % 4;
        let arc = if next_corner == 0 {
            arcs[0] / 2.0
        } else {
            arcs[next_corner]
        };
        items.push((true, arc));
    }

    let mut runs: Vec<f32> = Vec::new();
    let mut on_run = true;
    for (on, length) in items {
        if length <= 0.0 {
            continue;
        }
        match runs.last_mut() {
            Some(last) if on == on_run => *last += length,
            _ => {
                if !runs.is_empty() {
                    on_run = !on_run;
                }
                debug_assert_eq!(on, on_run);
                runs.push(length);
            }
        }
    }
    if runs.len() < 2 {
        return None;
    }
    Some(runs)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ResolvedBorderShorthand {
    width: Option<f32>,
    style: Option<ResolvedBorderStyleKind>,
    color: Option<u32>,
}

impl ResolvedBorderShorthand {
    fn contributes(&self) -> bool {
        self.style != Some(ResolvedBorderStyleKind::Suppressed)
    }

    // A `none` in a shorthand sets only the style part, as in CSS: its
    // width and color still cascade, and the side's resolved style (which
    // a later `border-top-style: solid` can change) decides suppression.
    fn width_value(&self) -> Option<f32> {
        self.width
    }

    fn color_value(&self) -> Option<u32> {
        self.color
    }

    fn style_value(&self) -> Option<AuthoredBorderStyle> {
        if !self.contributes() {
            return None;
        }
        match self.style {
            Some(ResolvedBorderStyleKind::Dashed) => Some(AuthoredBorderStyle::Dashed),
            Some(ResolvedBorderStyleKind::Dotted) => Some(AuthoredBorderStyle::Dotted),
            Some(ResolvedBorderStyleKind::Solid) => Some(AuthoredBorderStyle::Solid),
            // Unsupported degrades to solid; solid is the channel default,
            // so it contributes nothing.
            _ => None,
        }
    }
}

/// Parse a RESOLVED `border` / `border-<side>` shorthand literal
/// ("<width> <style> <color>" in any order/subset). Post-resolution every
/// token is lexically decidable — numbers/px are the width, style keywords
/// are the style, parseable colors are the color. Omitted parts stay absent
/// (matching the TS parse-time expansion of literal shorthands — no CSS
/// implicit `medium` width, no implicit style-none suppression). Returns
/// None when any token can't be placed.
fn parse_resolved_border_shorthand(raw: &str) -> Option<ResolvedBorderShorthand> {
    let tokens = split_resolved_shorthand_tokens(raw.trim());
    if tokens.is_empty() {
        return None;
    }
    let mut out = ResolvedBorderShorthand::default();
    for token in &tokens {
        let lower = token.to_ascii_lowercase();
        let style = match lower.as_str() {
            "none" | "hidden" => Some(ResolvedBorderStyleKind::Suppressed),
            "solid" => Some(ResolvedBorderStyleKind::Solid),
            "dashed" => Some(ResolvedBorderStyleKind::Dashed),
            "dotted" => Some(ResolvedBorderStyleKind::Dotted),
            "double" | "groove" | "ridge" | "inset" | "outset" => {
                Some(ResolvedBorderStyleKind::Unsupported)
            }
            _ => None,
        };
        if let Some(style) = style {
            if out.style.is_some() {
                return None;
            }
            out.style = Some(style);
        } else if let Some(width) = resolved_width_token(token) {
            if out.width.is_some() {
                return None;
            }
            out.width = Some(width);
        } else if let Some(color) = parse_single_color_token(token) {
            if out.color.is_some() {
                return None;
            }
            out.color = Some(color);
        } else {
            return None;
        }
    }
    Some(out)
}

/// Read one raw border-shorthand wire carrier (`border`, `border<Side>`),
/// resolving tokens first. Records a typed drop when the resolved value
/// can't be parsed, and when it parses to a border style the renderer can't
/// draw (rendered solid as best effort — locked decision #1).
fn resolved_border_shorthand_field(
    style: &JsonMap,
    design_tokens: &JsonMap,
    key: &str,
) -> Option<ResolvedBorderShorthand> {
    let original = style.get(key)?;
    with_style_drop_property(key, || {
        let resolved = resolve_style_value(original, design_tokens);
        let parsed = resolved.as_str().and_then(parse_resolved_border_shorthand);
        match parsed {
            Some(parsed) => {
                if parsed.style == Some(ResolvedBorderStyleKind::Unsupported) {
                    record_style_drop_with_reason(
                        original,
                        resolved.as_ref(),
                        StyleDropReason::UnsupportedValue,
                    );
                }
                Some(parsed)
            }
            None => {
                record_style_drop(original, resolved.as_ref());
                None
            }
        }
    })
}

pub fn authored_corner_radii(
    style: &JsonMap,
    design_tokens: &JsonMap,
) -> Option<AuthoredCornerRadii> {
    // Probing: a single-value borderRadius is expected to fail multi-value
    // parsing and fall through to the scalar length below; don't record the
    // probe.
    let shorthand = style.get("borderRadius").and_then(|value| {
        with_style_drop_recording_suppressed(|| {
            let resolved = resolve_style_value(value, design_tokens);
            resolved
                .as_str()
                .and_then(|raw| resolved_corner_radii(raw, design_tokens))
        })
    });
    let radius_field = |key: &str| {
        let original = style.get(key)?;
        with_style_drop_property(key, || {
            let length = authored_length_value(Some(original), design_tokens)?;
            if matches!(length.unit.as_deref(), Some("px" | "percent"))
                && length
                    .value
                    .is_some_and(|value| value.is_finite() && value >= 0.0)
            {
                Some(length)
            } else {
                let resolved = resolve_style_value(original, design_tokens);
                record_style_drop(original, resolved.as_ref());
                None
            }
        })
    };
    let all = if shorthand.is_some() {
        // The multi-value string must not be re-probed as a single length —
        // that always fails and would record a false drop.
        None
    } else {
        radius_field("borderRadius")
    };
    let corner = |key: &str, index: usize| {
        radius_field(key)
            .or_else(|| all.clone())
            .or_else(|| shorthand.as_ref().map(|corners| corners[index].clone()))
    };
    let top_left = corner("borderTopLeftRadius", 0);
    let top_right = corner("borderTopRightRadius", 1);
    let bottom_right = corner("borderBottomRightRadius", 2);
    let bottom_left = corner("borderBottomLeftRadius", 3);
    (top_left.is_some() || top_right.is_some() || bottom_right.is_some() || bottom_left.is_some())
        .then_some(AuthoredCornerRadii {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        })
}

pub fn authored_border_width_edges(
    style: &JsonMap,
    design_tokens: &JsonMap,
) -> Option<SceneViewBoxEdges> {
    let css_used_width = |width: f32| {
        if width.is_finite() && width > 0.0 {
            // Blink resolves solid CSS borders to whole CSS pixels: every
            // positive sub-pixel width occupies one pixel, and larger
            // fractional widths are truncated. Use that value for both flow
            // layout and the Rive stroke so border-box sizing stays aligned.
            width.floor().max(1.0)
        } else {
            width
        }
    };
    // Probing: single-value borderWidth falls through to number_field.
    let width_shorthand = style.get("borderWidth").and_then(|value| {
        with_style_drop_recording_suppressed(|| {
            let resolved = resolve_style_value(value, design_tokens);
            resolved.as_str().and_then(resolved_numeric_box_edges)
        })
    });
    let base = resolved_border_shorthand_field(style, design_tokens, "border");
    let sides = BORDER_SHORTHAND_SIDE_KEYS
        .map(|key| resolved_border_shorthand_field(style, design_tokens, key));
    let all = if width_shorthand.is_some() {
        None
    } else {
        number_field(style, design_tokens, "borderWidth")
    };
    // CSS gives a side whose style is `none` or `hidden` a used width of
    // zero, in layout as in paint (`resolve_authored_border` already drops
    // its paint). The paint pass records the style's drops.
    let styles =
        with_style_drop_recording_suppressed(|| authored_border_style_edges(style, design_tokens));
    let edge = |key: &str, index: usize| {
        number_field(style, design_tokens, key)
            .or_else(|| {
                sides[index]
                    .as_ref()
                    .and_then(ResolvedBorderShorthand::width_value)
            })
            .or(all)
            .or_else(|| width_shorthand.map(|edges| edges[index]))
            .or_else(|| base.as_ref().and_then(ResolvedBorderShorthand::width_value))
            .map(css_used_width)
            .map(|width| match styles[index] {
                AtomicBorderStyle::Suppressed => 0.0,
                _ => width,
            })
    };
    let top = edge("borderTopWidth", 0);
    let right = edge("borderRightWidth", 1);
    let bottom = edge("borderBottomWidth", 2);
    let left = edge("borderLeftWidth", 3);
    (top.is_some() || right.is_some() || bottom.is_some() || left.is_some()).then_some(
        SceneViewBoxEdges {
            top,
            right,
            bottom,
            left,
        },
    )
}

/// The single border color both renderers stroke with: longhand keys first
/// (borderColor, per-side colors, strokeColor), then the raw shorthand
/// carriers (`border`, `border<Side>`). Shorthand parse failures were
/// already recorded by the width pass (both consumers read widths in the
/// same style read), so this pass probes them silently.
pub fn authored_border_color(style: &JsonMap, design_tokens: &JsonMap) -> Option<u32> {
    let longhand = first_color_field(
        style,
        design_tokens,
        &[
            "borderColor",
            "borderTopColor",
            "borderRightColor",
            "borderBottomColor",
            "borderLeftColor",
            "strokeColor",
        ],
    );
    if longhand.is_some() {
        return longhand;
    }
    authored_border_shorthand_color(style, design_tokens)
}

/// Resolve the four CSS border colors after shorthand expansion. ProjectDO's
/// HTML parser normally materializes the side longhands, while this fallback
/// also keeps direct durable AST authors truthful.
pub fn authored_border_color_edges(
    style: &JsonMap,
    design_tokens: &JsonMap,
    fallback_color: u32,
) -> SceneViewBoxColors {
    let base_color = first_color_field(style, design_tokens, &["borderColor", "strokeColor"])
        .or_else(|| {
            with_style_drop_recording_suppressed(|| {
                resolved_border_shorthand_field(style, design_tokens, "border")
                    .and_then(|shorthand| shorthand.color_value())
            })
        })
        .unwrap_or(fallback_color);
    let side_color = |longhand: &str, shorthand: &str| {
        color_field(style, design_tokens, longhand)
            .or_else(|| {
                with_style_drop_recording_suppressed(|| {
                    resolved_border_shorthand_field(style, design_tokens, shorthand)
                        .and_then(|shorthand| shorthand.color_value())
                })
            })
            .or(Some(base_color))
    };
    SceneViewBoxColors {
        top: side_color("borderTopColor", "borderTop"),
        right: side_color("borderRightColor", "borderRight"),
        bottom: side_color("borderBottomColor", "borderBottom"),
        left: side_color("borderLeftColor", "borderLeft"),
    }
}

/// The color contributed by the raw `border` / `border<Side>` shorthand
/// carriers alone (no longhand keys). Probes silently: the width pass
/// already recorded any parse failures for these keys.
pub fn authored_border_shorthand_color(style: &JsonMap, design_tokens: &JsonMap) -> Option<u32> {
    with_style_drop_recording_suppressed(|| {
        resolved_border_shorthand_field(style, design_tokens, "border")
            .and_then(|shorthand| shorthand.color_value())
            .or_else(|| {
                BORDER_SHORTHAND_SIDE_KEYS.iter().find_map(|key| {
                    resolved_border_shorthand_field(style, design_tokens, key)
                        .and_then(|shorthand| shorthand.color_value())
                })
            })
    })
}

const BORDER_STYLE_LONGHAND_KEYS: [&str; 5] = [
    "borderStyle",
    "borderTopStyle",
    "borderRightStyle",
    "borderBottomStyle",
    "borderLeftStyle",
];

/// The border style both renderers stroke with: longhand keys first
/// (`borderStyle`, per-side styles — the parse-time expansion of
/// `border: 1px dashed #ccc`), then the raw shorthand carriers (`border`,
/// `border<Side>`). Solid/dashed/dotted render natively; undrawable
/// keywords (double, groove, …) record a typed drop and degrade to solid
/// (locked decision #1); `none`/`hidden` longhands contribute no style
/// (shorthand-carrier suppression stays with the width/color readers).
pub fn authored_border_style(
    style: &JsonMap,
    design_tokens: &JsonMap,
) -> Option<AuthoredBorderStyle> {
    for key in BORDER_STYLE_LONGHAND_KEYS {
        let Some(original) = style.get(key) else {
            continue;
        };
        let resolved_style = with_style_drop_property(key, || {
            let resolved = resolve_style_value(original, design_tokens);
            let keyword = resolved.as_str()?.trim().to_ascii_lowercase();
            match keyword.as_str() {
                "solid" => Some(AuthoredBorderStyle::Solid),
                "dashed" => Some(AuthoredBorderStyle::Dashed),
                "dotted" => Some(AuthoredBorderStyle::Dotted),
                "none" | "hidden" => None,
                _ => {
                    record_style_drop(original, resolved.as_ref());
                    None
                }
            }
        });
        if let Some(resolved_style) = resolved_style {
            return Some(resolved_style);
        }
    }
    // Shorthand carriers probe silently: the width pass already recorded
    // their parse failures and undrawable styles.
    with_style_drop_recording_suppressed(|| {
        resolved_border_shorthand_field(style, design_tokens, "border")
            .and_then(|shorthand| shorthand.style_value())
            .or_else(|| {
                BORDER_SHORTHAND_SIDE_KEYS.iter().find_map(|key| {
                    resolved_border_shorthand_field(style, design_tokens, key)
                        .and_then(|shorthand| shorthand.style_value())
                })
            })
    })
}

fn atomic_border_style_longhand(
    style: &JsonMap,
    design_tokens: &JsonMap,
    key: &str,
) -> Option<AtomicBorderStyle> {
    let original = style.get(key)?;
    Some(with_style_drop_property(key, || {
        let resolved = resolve_style_value(original, design_tokens);
        let Some(keyword) = resolved.as_str() else {
            record_style_drop(original, resolved.as_ref());
            return AtomicBorderStyle::Unsupported;
        };
        match keyword.trim().to_ascii_lowercase().as_str() {
            "solid" => AtomicBorderStyle::Draw(AuthoredBorderStyle::Solid),
            "dashed" => AtomicBorderStyle::Draw(AuthoredBorderStyle::Dashed),
            "dotted" => AtomicBorderStyle::Draw(AuthoredBorderStyle::Dotted),
            "none" | "hidden" => AtomicBorderStyle::Suppressed,
            _ => {
                record_style_drop(original, resolved.as_ref());
                AtomicBorderStyle::Unsupported
            }
        }
    }))
}

fn atomic_border_style_shorthand(
    style: &JsonMap,
    design_tokens: &JsonMap,
    key: &str,
) -> Option<AtomicBorderStyle> {
    style.get(key)?;
    Some(with_style_drop_recording_suppressed(|| {
        let Some(kind) = resolved_border_shorthand_field(style, design_tokens, key)
            .and_then(|shorthand| shorthand.style)
        else {
            return AtomicBorderStyle::Unspecified;
        };
        match kind {
            ResolvedBorderStyleKind::Suppressed => AtomicBorderStyle::Suppressed,
            ResolvedBorderStyleKind::Solid => AtomicBorderStyle::Draw(AuthoredBorderStyle::Solid),
            ResolvedBorderStyleKind::Dashed => AtomicBorderStyle::Draw(AuthoredBorderStyle::Dashed),
            ResolvedBorderStyleKind::Dotted => AtomicBorderStyle::Draw(AuthoredBorderStyle::Dotted),
            ResolvedBorderStyleKind::Unsupported => AtomicBorderStyle::Unsupported,
        }
    }))
}

fn authored_border_style_edges(style: &JsonMap, design_tokens: &JsonMap) -> [AtomicBorderStyle; 4] {
    let uniform_longhand = atomic_border_style_longhand(style, design_tokens, "borderStyle");
    let side_longhands = [
        atomic_border_style_longhand(style, design_tokens, "borderTopStyle"),
        atomic_border_style_longhand(style, design_tokens, "borderRightStyle"),
        atomic_border_style_longhand(style, design_tokens, "borderBottomStyle"),
        atomic_border_style_longhand(style, design_tokens, "borderLeftStyle"),
    ];
    let base_shorthand = atomic_border_style_shorthand(style, design_tokens, "border");
    let side_shorthands = BORDER_SHORTHAND_SIDE_KEYS
        .map(|key| atomic_border_style_shorthand(style, design_tokens, key));
    std::array::from_fn(|index| {
        side_longhands[index]
            .or(side_shorthands[index])
            .or(uniform_longhand)
            .or(base_shorthand)
            .unwrap_or(AtomicBorderStyle::Unspecified)
    })
}

const fn drawable_border_style(style: AtomicBorderStyle) -> Option<AuthoredBorderStyle> {
    match style {
        AtomicBorderStyle::Suppressed => None,
        AtomicBorderStyle::Draw(style) => Some(style),
        AtomicBorderStyle::Unspecified | AtomicBorderStyle::Unsupported => {
            Some(AuthoredBorderStyle::Solid)
        }
    }
}

/// Resolve all authored border channels as one semantic value. Uniform
/// borders retain the native Rive stroke (including dash semantics), while
/// side-specific widths, colors, and patterns become explicit edge paths.
/// Explicit `none`/`hidden` suppresses only its authored side.
pub fn resolve_authored_border(
    style: &JsonMap,
    design_tokens: &JsonMap,
    fallback_color: u32,
) -> ordinary_view_rule::ResolvedBorder {
    use ordinary_view_rule::{
        ResolvedBorder, ResolvedBorderEdge, ResolvedBorderEdges, ResolvedBorderPattern,
    };

    // Read every authored channel before deciding absence so typed-drop
    // diagnostics do not depend on whether another channel happened to win.
    let widths = authored_border_width_edges(style, design_tokens);
    let border_styles = authored_border_style_edges(style, design_tokens);
    let colors = authored_border_color_edges(style, design_tokens, fallback_color);
    let widths = widths.unwrap_or_default();
    let width_values = [widths.top, widths.right, widths.bottom, widths.left];
    let color_values = [colors.top, colors.right, colors.bottom, colors.left];
    let resolved_styles = border_styles.map(drawable_border_style);
    let edge = |width: Option<f32>, color: Option<u32>, style: Option<AuthoredBorderStyle>| {
        let style = style?;
        width
            .filter(|width| width.is_finite() && *width > 0.0)
            .map(|width| ResolvedBorderEdge {
                width,
                color: color.unwrap_or(fallback_color),
                pattern: border_style_dash_pattern(style, width)
                    .map(|(target_on, target_off)| ResolvedBorderPattern::Dash {
                        target_on,
                        target_off,
                        round_cap: style == AuthoredBorderStyle::Dotted,
                    })
                    .unwrap_or(ResolvedBorderPattern::Solid),
            })
    };
    let resolved_edges = std::array::from_fn(|index| {
        edge(
            width_values[index],
            color_values[index],
            resolved_styles[index],
        )
    });
    if let [Some(top), Some(right), Some(bottom), Some(left)] = resolved_edges {
        let style = resolved_styles[0].expect("a present edge has a drawable style");
        if [right, bottom, left]
            .into_iter()
            .all(|edge| edge.width == top.width && edge.color == top.color)
            && resolved_styles
                .into_iter()
                .all(|candidate| candidate == Some(style))
        {
            return ResolvedBorder::Stroke {
                width: top.width,
                color: top.color,
                pattern: top.pattern,
            };
        }
    }
    let [top, right, bottom, left] = resolved_edges;
    let edges = ResolvedBorderEdges {
        top,
        right,
        bottom,
        left,
    };
    if edges.top.is_none()
        && edges.right.is_none()
        && edges.bottom.is_none()
        && edges.left.is_none()
    {
        ResolvedBorder::Absent
    } else {
        ResolvedBorder::Edges(edges)
    }
}

pub fn authored_layout_transform(
    style: &JsonMap,
    design_tokens: &JsonMap,
) -> Option<AuthoredLayoutTransform> {
    let css_transform = string_field(style, design_tokens, "transform");
    let single_axis_translation = |function: &str| {
        let value = css_transform
            .as_deref()?
            .trim()
            .strip_prefix(function)?
            .strip_prefix('(')?
            .strip_suffix(')')?
            .trim();
        if value.contains(')') || value.contains('(') || value.contains(',') {
            return None;
        }
        authored_length_value(Some(&Value::String(value.to_string())), design_tokens)
    };
    // The HTML parser canonicalizes a two-axis translation to
    // `translate(<x>, <y>)` (UNIV-3515).
    let two_axis_translation = |axis: usize| {
        let arguments = css_transform
            .as_deref()?
            .trim()
            .strip_prefix("translate(")?
            .strip_suffix(')')?;
        if arguments.contains('(') || arguments.contains(')') {
            return None;
        }
        let parts = arguments.split(',').map(str::trim).collect::<Vec<_>>();
        if parts.len() != 2 {
            return None;
        }
        authored_length_value(Some(&Value::String(parts[axis].to_string())), design_tokens)
    };
    let transform = AuthoredLayoutTransform {
        x: authored_length_field(style, design_tokens, "x")
            .or_else(|| single_axis_translation("translateX"))
            .or_else(|| two_axis_translation(0)),
        y: authored_length_field(style, design_tokens, "y")
            .or_else(|| single_axis_translation("translateY"))
            .or_else(|| two_axis_translation(1)),
        rotation: number_field(style, design_tokens, "rotation"),
        scale_x: number_field(style, design_tokens, "scaleX"),
        scale_y: number_field(style, design_tokens, "scaleY"),
        opacity: number_field(style, design_tokens, "opacity"),
        z_index: number_field(style, design_tokens, "zIndex").map(f64::from),
        origin: string_field(style, design_tokens, "transformOrigin")
            .as_deref()
            .and_then(parse_transform_origin),
    };
    (transform.x.is_some()
        || transform.y.is_some()
        || transform.rotation.is_some()
        || transform.scale_x.is_some()
        || transform.scale_y.is_some()
        || transform.opacity.is_some()
        || transform.z_index.is_some()
        || transform.origin.is_some())
    .then_some(transform)
}

/// Parses the keyword and percentage forms of CSS `transform-origin` into
/// fractions of the box. Lengths and a third (z) value are not expressible:
/// the runtime pivot is a fraction of the solved box.
pub fn parse_transform_origin(value: &str) -> Option<(f32, f32)> {
    enum Axis {
        X,
        Y,
        Either,
    }
    let part = |token: &str| -> Option<(Axis, f32)> {
        match token.to_ascii_lowercase().as_str() {
            "left" => Some((Axis::X, 0.0)),
            "right" => Some((Axis::X, 1.0)),
            "top" => Some((Axis::Y, 0.0)),
            "bottom" => Some((Axis::Y, 1.0)),
            "center" => Some((Axis::Either, 0.5)),
            other => {
                let percent = other.strip_suffix('%')?.parse::<f32>().ok()?;
                percent.is_finite().then_some((Axis::Either, percent / 100.0))
            }
        }
    };
    let tokens = value.split_whitespace().collect::<Vec<_>>();
    match tokens.as_slice() {
        [only] => match part(only)? {
            (Axis::Y, y) => Some((0.5, y)),
            (_, x) => Some((x, 0.5)),
        },
        [first, second] => match (part(first)?, part(second)?) {
            // Keywords may name the vertical axis first ("top left").
            ((Axis::Y, y), (Axis::X | Axis::Either, x)) => Some((x, y)),
            ((Axis::X | Axis::Either, x), (Axis::Y | Axis::Either, y)) => Some((x, y)),
            _ => None,
        },
        _ => None,
    }
}

pub fn authored_layout(style: &JsonMap, design_tokens: &JsonMap) -> Option<AuthoredLayout> {
    let overflow = string_field(style, design_tokens, "overflow");
    let overflow_x = string_field(style, design_tokens, "overflowX");
    let overflow_y = string_field(style, design_tokens, "overflowY");
    let clip = overflow
        .as_deref()
        .or(overflow_x.as_deref())
        .or(overflow_y.as_deref())
        .map(|value| value == "hidden");
    let layout = AuthoredLayout {
        width: authored_length_field(style, design_tokens, "width"),
        height: authored_length_field(style, design_tokens, "height"),
        clip,
        overflow,
        overflow_x,
        overflow_y,
    };
    (layout.width.is_some()
        || layout.height.is_some()
        || layout.clip.is_some()
        || layout.overflow.is_some()
        || layout.overflow_x.is_some()
        || layout.overflow_y.is_some())
    .then_some(layout)
}

/// Parse a resolved 2-value `gap` shorthand ("<row> <column>") into row and
/// column lengths. Single values fall through to the plain `gap` reader.
fn authored_shorthand_gap(
    value: &Value,
    design_tokens: &JsonMap,
) -> Option<(AuthoredLayoutLength, AuthoredLayoutLength)> {
    let resolved = resolve_style_value(value, design_tokens);
    let raw = resolved.as_str()?.trim();
    let parts = split_resolved_shorthand_tokens(raw);
    if parts.len() != 2 {
        return None;
    }
    let row = authored_length_value(Some(&Value::String(parts[0].clone())), design_tokens)?;
    let column = authored_length_value(Some(&Value::String(parts[1].clone())), design_tokens)?;
    Some((row, column))
}

pub fn authored_layout_style(
    style: &JsonMap,
    design_tokens: &JsonMap,
) -> Option<AuthoredLayoutStyle> {
    // Probing: single-value gap falls through to the plain reader below.
    let gap_pair = style.get("gap").and_then(|value| {
        with_style_drop_recording_suppressed(|| authored_shorthand_gap(value, design_tokens))
    });
    let gap = if gap_pair.is_some() {
        None
    } else {
        authored_length_field(style, design_tokens, "gap")
    };
    let border = authored_border_width_edges(style, design_tokens).map(|edges| {
        let length = |value: Option<f32>| {
            value.map(|value| AuthoredLayoutLength {
                value: Some(value),
                unit: Some("px".to_string()),
            })
        };
        AuthoredLayoutBoxEdges {
            top: length(edges.top),
            right: length(edges.right),
            bottom: length(edges.bottom),
            left: length(edges.left),
        }
    });
    let layout_style = AuthoredLayoutStyle {
        display: string_field(style, design_tokens, "display"),
        box_sizing: string_field(style, design_tokens, "boxSizing"),
        position_type: string_field(style, design_tokens, "position"),
        flex_direction: string_field(style, design_tokens, "flexDirection"),
        direction: string_field(style, design_tokens, "direction"),
        align_content: string_field(style, design_tokens, "alignContent"),
        align_items: string_field(style, design_tokens, "alignItems"),
        align_self: string_field(style, design_tokens, "alignSelf"),
        justify_content: string_field(style, design_tokens, "justifyContent"),
        justify_items: string_field(style, design_tokens, "justifyItems"),
        justify_self: string_field(style, design_tokens, "justifySelf"),
        flex_wrap: string_field(style, design_tokens, "flexWrap"),
        flex: number_field(style, design_tokens, "flex"),
        flex_grow: number_field(style, design_tokens, "flexGrow"),
        flex_shrink: number_field(style, design_tokens, "flexShrink"),
        flex_basis: authored_length_field(style, design_tokens, "flexBasis"),
        aspect_ratio: number_field(style, design_tokens, "aspectRatio"),
        min_width: authored_length_field(style, design_tokens, "minWidth"),
        min_height: authored_length_field(style, design_tokens, "minHeight"),
        max_width: authored_length_field(style, design_tokens, "maxWidth"),
        max_height: authored_length_field(style, design_tokens, "maxHeight"),
        gap_horizontal: authored_length_field(style, design_tokens, "columnGap")
            .or_else(|| gap_pair.as_ref().map(|(_, column)| column.clone()))
            .or_else(|| gap.clone()),
        gap_vertical: authored_length_field(style, design_tokens, "rowGap")
            .or_else(|| gap_pair.as_ref().map(|(row, _)| row.clone()))
            .or(gap),
        border,
        padding: authored_box_edges(style, design_tokens, "padding"),
        margin: authored_box_edges(style, design_tokens, "margin"),
        position: authored_position_edges(style, design_tokens),
        corner_radius: authored_corner_radii(style, design_tokens),
        z_index: number_field(style, design_tokens, "zIndex"),
    };
    (layout_style.display.is_some()
        || layout_style.z_index.is_some()
        || layout_style.box_sizing.is_some()
        || layout_style.justify_items.is_some()
        || layout_style.justify_self.is_some()
        || layout_style.position_type.is_some()
        || layout_style.flex_direction.is_some()
        || layout_style.direction.is_some()
        || layout_style.align_content.is_some()
        || layout_style.align_items.is_some()
        || layout_style.align_self.is_some()
        || layout_style.justify_content.is_some()
        || layout_style.flex_wrap.is_some()
        || layout_style.flex.is_some()
        || layout_style.flex_grow.is_some()
        || layout_style.flex_shrink.is_some()
        || layout_style.flex_basis.is_some()
        || layout_style.aspect_ratio.is_some()
        || layout_style.min_width.is_some()
        || layout_style.min_height.is_some()
        || layout_style.max_width.is_some()
        || layout_style.max_height.is_some()
        || layout_style.gap_horizontal.is_some()
        || layout_style.gap_vertical.is_some()
        || layout_style.border.is_some()
        || layout_style.padding.is_some()
        || layout_style.margin.is_some()
        || layout_style.position.is_some()
        || layout_style.corner_radius.is_some())
    .then_some(layout_style)
}

pub fn authored_layout_projection(
    style: &JsonMap,
    design_tokens: &JsonMap,
) -> AuthoredLayoutProjection {
    let transform = authored_layout_transform(style, design_tokens);
    let mut layout_style = authored_layout_style(style, design_tokens);
    let authors_flow_container = [
        "display",
        "flexDirection",
        "flexWrap",
        "alignContent",
        "alignItems",
        "justifyContent",
        "gap",
        "rowGap",
        "columnGap",
    ]
    .into_iter()
    .any(|key| style.contains_key(key));
    if layout_style
        .as_ref()
        .and_then(|style| style.position_type.as_ref())
        .is_none()
        && !authors_flow_container
        && ["x", "y"].into_iter().any(|key| style.contains_key(key))
    {
        layout_style
            .get_or_insert_with(AuthoredLayoutStyle::default)
            .position_type = Some("absolute".to_string());
    }
    AuthoredLayoutProjection {
        transform,
        layout: authored_layout(style, design_tokens),
        layout_style,
    }
}

pub fn length_px_value(value: Option<&Value>, design_tokens: &JsonMap) -> Option<f32> {
    authored_length_value(value, design_tokens).and_then(|value| value.px_value())
}

pub fn length_px_field(style: &JsonMap, design_tokens: &JsonMap, key: &str) -> Option<f32> {
    with_style_drop_property(key, || length_px_value(style.get(key), design_tokens))
}

pub fn is_percent_length_value(value: Option<&Value>, design_tokens: &JsonMap) -> bool {
    authored_length_value(value, design_tokens)
        .map(|value| value.is_percent())
        .unwrap_or(false)
}

pub fn is_percent_length_field(style: &JsonMap, design_tokens: &JsonMap, key: &str) -> bool {
    with_style_drop_property(key, || {
        is_percent_length_value(style.get(key), design_tokens)
    })
}

fn clamp_byte(value: f64) -> u32 {
    value.round().clamp(0.0, 255.0) as u32
}

fn argb(red: f64, green: f64, blue: f64, alpha: f64) -> u32 {
    let alpha = alpha.clamp(0.0, 1.0);
    (clamp_byte(alpha * 255.0) << 24)
        | (clamp_byte(red) << 16)
        | (clamp_byte(green) << 8)
        | clamp_byte(blue)
}

pub fn parse_hex_color(value: &str) -> Option<u32> {
    let hex = value.trim().strip_prefix('#')?;
    match hex.len() {
        3 | 4 => {
            let mut chars = hex.chars();
            let r = chars.next()?.to_digit(16)?;
            let g = chars.next()?.to_digit(16)?;
            let b = chars.next()?.to_digit(16)?;
            let a = chars
                .next()
                .and_then(|value| value.to_digit(16))
                .unwrap_or(15);
            Some(argb(
                (r * 17) as f64,
                (g * 17) as f64,
                (b * 17) as f64,
                (a * 17) as f64 / 255.0,
            ))
        }
        6 | 8 => {
            let r = u32::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u32::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u32::from_str_radix(&hex[4..6], 16).ok()?;
            let a = if hex.len() == 8 {
                u32::from_str_radix(&hex[6..8], 16).ok()? as f64 / 255.0
            } else {
                1.0
            };
            Some(argb(r as f64, g as f64, b as f64, a))
        }
        _ => None,
    }
}

fn parse_rgb_color(value: &str) -> Option<u32> {
    let lower = value.trim().to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts = inner
        .replace('/', ",")
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    if parts.len() < 3 {
        return None;
    }
    let red = parts.first()?.parse::<f64>().ok()?;
    let green = parts.get(1)?.parse::<f64>().ok()?;
    let blue = parts.get(2)?.parse::<f64>().ok()?;
    let alpha = parts
        .get(3)
        .map(|value| {
            value
                .strip_suffix('%')
                .and_then(|percent| percent.parse::<f64>().ok().map(|value| value / 100.0))
                .or_else(|| value.parse::<f64>().ok())
        })
        .unwrap_or(Some(1.0))?;
    Some(argb(red, green, blue, alpha))
}

pub fn color_value(value: Option<&Value>, design_tokens: &JsonMap) -> Option<u32> {
    let original = value?;
    let resolved = resolve_style_value(original, design_tokens);
    match color_from_resolved_with_salvage(resolved.as_ref()) {
        Some((color, salvaged)) => {
            // A salvaged color still renders (stored-doc compatibility), but
            // the compound-value-in-a-color-field mismatch must be observable
            // (locked decision #2).
            if salvaged {
                record_style_drop(original, resolved.as_ref());
            }
            Some(color)
        }
        None => {
            record_style_drop(original, resolved.as_ref());
            None
        }
    }
}

/// The color names Experience CSS takes, with the text each stands for:
/// `transparent`, `black` and `white` as themselves, the rest as hex. The
/// compiler writes a name in a declaration out as this text; a token
/// reaches the renderer as written, so the renderer reads the names too.
pub const CSS_NAMED_COLORS: &[(&str, &str)] = &[
    ("transparent", "transparent"),
    ("black", "black"),
    ("white", "white"),
    ("red", "#ff0000"),
    ("green", "#008000"),
    ("blue", "#0000ff"),
    ("yellow", "#ffff00"),
    ("orange", "#ffa500"),
    ("purple", "#800080"),
    ("pink", "#ffc0cb"),
    ("gray", "#808080"),
    ("grey", "#808080"),
    ("silver", "#c0c0c0"),
    ("maroon", "#800000"),
    ("navy", "#000080"),
    ("teal", "#008080"),
    ("olive", "#808000"),
    ("lime", "#00ff00"),
    ("aqua", "#00ffff"),
    ("fuchsia", "#ff00ff"),
];

/// Parse a single resolved color token (named / #hex / rgb[a]) — no
/// compound salvage.
fn parse_single_color_token(raw: &str) -> Option<u32> {
    let raw = raw.trim();
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "transparent" => Some(0x0000_0000),
        "black" => Some(0xff00_0000),
        "white" => Some(0xffff_ffff),
        _ if raw.starts_with('#') => parse_hex_color(raw),
        _ if lower.starts_with("rgb") => parse_rgb_color(raw),
        name => CSS_NAMED_COLORS
            .iter()
            .find(|(known, _)| *known == name)
            .and_then(|(_, hex)| parse_hex_color(hex)),
    }
}

fn color_from_resolved_with_salvage(value: &Value) -> Option<(u32, bool)> {
    if let Some(number) = value.as_u64() {
        return u32::try_from(number).ok().map(|color| (color, false));
    }
    let raw = value.as_str()?.trim();
    if let Some(color) = parse_single_color_token(raw) {
        return Some((color, false));
    }
    // Design-system component tokens commonly hold border shorthand
    // ("1px solid #8c929a") and legacy documents reference them from color
    // fields (borderColor: var(--component-card-border)). Salvage the color
    // part instead of dropping the whole value — flagged so the caller
    // records the mismatch.
    if raw.contains(char::is_whitespace) {
        return split_resolved_shorthand_tokens(raw)
            .iter()
            .find_map(|part| parse_single_color_token(part))
            .map(|color| (color, true));
    }
    None
}

/// The color a style value resolves to, recording no style drop and no
/// dependency: a probe for a value [`color_value`] has already resolved and
/// reported once.
pub fn quiet_color_value(value: Option<&Value>, design_tokens: &JsonMap) -> Option<u32> {
    let resolved = resolve_style_value_with_depth(value?, design_tokens, 0);
    color_from_resolved_with_salvage(resolved.as_ref()).map(|(color, _)| color)
}

/// A Screen's body background says the Screen paints nothing behind its
/// content: `none`, or a color with zero alpha such as `transparent`
/// (UNIV-5679). Records no style drop and no dependency, as
/// [`quiet_color_value`] does.
pub fn screen_body_paints_nothing(value: Option<&Value>, design_tokens: &JsonMap) -> bool {
    let Some(value) = value else {
        return false;
    };
    resolve_style_value_with_depth(value, design_tokens, 0)
        .as_str()
        .is_some_and(|raw| raw.trim().eq_ignore_ascii_case("none"))
        || quiet_color_value(Some(value), design_tokens).is_some_and(|color| color >> 24 == 0)
}

pub fn color_field(style: &JsonMap, design_tokens: &JsonMap, key: &str) -> Option<u32> {
    with_style_drop_property(key, || color_value(style.get(key), design_tokens))
}

/// Whether a style asks for a background paint: a color a person can see,
/// or a token, whatever it resolves to today. A gradient isn't a color.
pub fn style_writes_background(style: &JsonMap, design_tokens: &JsonMap) -> bool {
    let keys: &[&str] = if is_css_gradient_value(style.get("background")) {
        &["backgroundColor"]
    } else {
        &["backgroundColor", "background"]
    };
    keys.iter()
        .filter_map(|key| style.get(*key)?.as_str())
        .any(|value| value.contains("var("))
        || keys
            .iter()
            .find_map(|key| quiet_color_value(style.get(*key), design_tokens))
            .is_some_and(|color| color >> 24 != 0)
}

pub fn first_color_field(style: &JsonMap, design_tokens: &JsonMap, keys: &[&str]) -> Option<u32> {
    keys.iter()
        .find_map(|key| color_field(style, design_tokens, key))
}

/// A parsed CSS `linear-gradient(...)` or `radial-gradient(...)` value with
/// token-resolved stop colors.
#[derive(Clone, Debug, PartialEq)]
pub struct CssGradient {
    /// Linear only. CSS gradient angle in degrees: 0 = to top, 90 = to
    /// right, 180 = to bottom, 270 = to left.
    pub angle_deg: f32,
    /// A `radial-gradient(...)`'s ending shape and center; `None` for a
    /// linear gradient.
    pub radial: Option<CssRadialGradient>,
    pub stops: Vec<CssGradientStop>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssGradientStop {
    pub color: u32,
    /// Normalized position along the gradient line (0..1).
    pub position: f32,
}

/// A `radial-gradient(...)`'s ending shape, its size and where its center
/// is, as written. The runtime resolves them against the box's padding box
/// at each layout (nux-runtime docs/CSS_LAYOUT.md 4.2, `BoxGradient`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CssRadialGradient {
    /// `circle`; otherwise an ellipse, CSS's initial shape.
    pub circle: bool,
    pub size: CssRadialSize,
    pub center_x: CssLengthPercent,
    pub center_y: CssLengthPercent,
}

impl Default for CssRadialGradient {
    /// `radial-gradient(...)` with no shape, size or position: an ellipse to
    /// the farthest corner, at the center.
    fn default() -> Self {
        Self {
            circle: false,
            size: CssRadialSize::FarthestCorner,
            center_x: CssLengthPercent::Percent(50.0),
            center_y: CssLengthPercent::Percent(50.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CssRadialSize {
    FarthestCorner,
    FarthestSide,
    ClosestCorner,
    ClosestSide,
    /// Written radii. A circle's two are the same px length.
    Explicit {
        x: CssLengthPercent,
        y: CssLengthPercent,
    },
}

/// A px length or a percentage, never both.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CssLengthPercent {
    Px(f32),
    Percent(f32),
}

impl CssLengthPercent {
    /// This length in px along an axis `basis` px long.
    pub fn resolve(self, basis: f32) -> f32 {
        match self {
            Self::Px(px) => px,
            Self::Percent(percent) => percent / 100.0 * basis,
        }
    }
}

const GRADIENT_FUNCTIONS: [&str; 2] = ["linear-gradient(", "radial-gradient("];

/// Whether `value` is written as a gradient this compiler reads,
/// `linear-gradient(...)` or `radial-gradient(...)`, whether or not its
/// arguments then parse.
pub fn is_css_gradient_value(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .map(|raw| {
            let raw = raw.trim();
            GRADIENT_FUNCTIONS
                .iter()
                .any(|function| raw.starts_with(function))
        })
        .unwrap_or(false)
}

/// Parse a CSS `linear-gradient(...)` or `radial-gradient(...)` string. Stop
/// colors resolve through the design tokens (recording style drops for
/// unresolved variables); a gradient that cannot be parsed records an
/// unsupported-value drop and returns `None`.
pub fn css_gradient_value(value: Option<&Value>, design_tokens: &JsonMap) -> Option<CssGradient> {
    let original = value?;
    let raw = original.as_str()?.trim();
    if !is_css_gradient_value(value) {
        return None;
    }
    let gradient = parse_css_gradient(raw, &mut |color| {
        color_value(Some(&Value::String(color.to_string())), design_tokens)
    })
    .ok();
    if gradient.is_none() {
        record_style_drop_with_reason(original, original, StyleDropReason::UnsupportedValue);
    }
    gradient
}

/// Why a written gradient is not one this compiler draws, in words for its
/// author, with what to write instead; `None` for a gradient it draws. For
/// text whose tokens are already resolved: a `var(...)` left in a stop reads
/// as a color it cannot parse. Records no style drop.
pub fn css_gradient_problem(raw: &str) -> Option<String> {
    let tokens = JsonMap::new();
    parse_css_gradient(raw.trim(), &mut |color| {
        quiet_color_value(Some(&Value::String(color.to_string())), &tokens)
    })
    .err()
}

const LAYERED_BACKGROUND: &str = "one gradient is the whole value here: layered backgrounds, and a color or position after the gradient, are not drawn yet; to put a gradient over a color, give the color to a parent element or make it the gradient's last stop";

fn parse_css_gradient(
    raw: &str,
    color: &mut dyn FnMut(&str) -> Option<u32>,
) -> Result<CssGradient, String> {
    // One space between words, however the value was laid out.
    let raw = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let (radial, rest) = if let Some(rest) = raw.strip_prefix("linear-gradient(") {
        (false, rest)
    } else if let Some(rest) = raw.strip_prefix("radial-gradient(") {
        (true, rest)
    } else {
        return Err(
            "a gradient is written linear-gradient(...) or radial-gradient(...)".to_string(),
        );
    };
    let Some(body) = rest.strip_suffix(')') else {
        return Err(LAYERED_BACKGROUND.to_string());
    };
    // A `)` that closes the function before the value ends: more follows.
    let mut depth = 0_i32;
    if body.chars().any(|character| {
        depth += match character {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        depth < 0
    }) {
        return Err(LAYERED_BACKGROUND.to_string());
    }
    let arguments = split_top_level(body, ',');
    let mut angle_deg = 180.0_f32;
    let mut shape = None;
    let mut stop_arguments = arguments.as_slice();
    if let Some(first) = arguments.first().map(|argument| argument.trim()) {
        if radial {
            if css_radial_gradient_has_shape(first) {
                shape = Some(css_radial_gradient_shape(first)?);
                stop_arguments = &arguments[1..];
            }
        } else if let Some(direction) = css_gradient_direction_angle(first) {
            angle_deg = direction;
            stop_arguments = &arguments[1..];
        } else if first.starts_with("to ") {
            return Err(format!(
                "`{first}` is not a direction a gradient takes here: write `to top`, `to right`, `to bottom` or `to left`, or an angle such as 45deg"
            ));
        }
    }
    let radial = radial.then(|| shape.unwrap_or_default());
    let stops = css_gradient_stops(stop_arguments, color)?;
    let last = stops.last().map_or(1.0, |stop| stop.position);
    if last > 1.0
        && radial.is_some_and(|radial| !matches!(radial.size, CssRadialSize::FarthestCorner))
    {
        return Err("a color stop past 100% is drawn only for a radial gradient of the default size, farthest-corner, which covers the whole box; with another size keep the stops within 0% to 100% and make the size itself larger, such as `circle 120px`".to_string());
    }
    Ok(CssGradient {
        angle_deg,
        radial,
        stops: carry_color_into_transparent_stops(clip_gradient_stops(stops)),
    })
}

/// Whether a `radial-gradient(...)`'s first argument is its shape, size and
/// position and not its first color stop.
fn css_radial_gradient_has_shape(argument: &str) -> bool {
    let first = argument.split_whitespace().next().unwrap_or_default();
    matches!(
        first,
        "circle"
            | "ellipse"
            | "closest-side"
            | "closest-corner"
            | "farthest-side"
            | "farthest-corner"
            | "at"
    ) || first.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
}

const RADIAL_SHAPE_FORM: &str = "write it as a shape, a size and a position, each optional, such as `circle closest-side at 30% 40%` or `ellipse 80px 40px at right bottom`";

/// A length in a gradient's shape or position: px, a percentage or 0.
fn css_gradient_length(token: &str) -> Result<CssLengthPercent, String> {
    let number = |text: &str| text.parse::<f32>().ok().filter(|value| value.is_finite());
    if let Some(percent) = token.strip_suffix('%').and_then(number) {
        return Ok(CssLengthPercent::Percent(percent));
    }
    if let Some(px) = token.strip_suffix("px").and_then(number) {
        return Ok(CssLengthPercent::Px(px));
    }
    if number(token) == Some(0.0) {
        return Ok(CssLengthPercent::Px(0.0));
    }
    Err(format!(
        "`{token}` is not a length a gradient takes here: sizes and positions are px or %, such as 40px or 30%"
    ))
}

fn css_radial_gradient_shape(argument: &str) -> Result<CssRadialGradient, String> {
    let tokens: Vec<&str> = argument.split_whitespace().collect();
    let (shape_tokens, position_tokens) = match tokens.iter().position(|token| *token == "at") {
        Some(at) => (&tokens[..at], Some(&tokens[at + 1..])),
        None => (tokens.as_slice(), None),
    };
    let mut circle = None;
    let mut keyword = None;
    let mut lengths = Vec::new();
    for token in shape_tokens {
        let size = match *token {
            "circle" | "ellipse" => {
                if circle.replace(*token == "circle").is_some() {
                    return Err(format!(
                        "a radial gradient has one shape, circle or ellipse; {RADIAL_SHAPE_FORM}"
                    ));
                }
                continue;
            }
            "closest-side" => CssRadialSize::ClosestSide,
            "closest-corner" => CssRadialSize::ClosestCorner,
            "farthest-side" => CssRadialSize::FarthestSide,
            "farthest-corner" => CssRadialSize::FarthestCorner,
            other => match css_gradient_length(other) {
                Ok(length) => {
                    lengths.push(length);
                    continue;
                }
                Err(_) if !other.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')) => {
                    return Err(format!(
                        "`{other}` is not a shape or size a radial gradient takes; {RADIAL_SHAPE_FORM}"
                    ));
                }
                Err(problem) => return Err(problem),
            },
        };
        if keyword.replace(size).is_some() {
            return Err(format!(
                "a radial gradient has one size; {RADIAL_SHAPE_FORM}"
            ));
        }
    }
    let negative = |length: &CssLengthPercent| {
        matches!(length, CssLengthPercent::Px(value) | CssLengthPercent::Percent(value) if *value < 0.0)
    };
    if lengths.iter().any(negative) {
        return Err("a radial gradient's size is not negative".to_string());
    }
    let (circle, size) = match (circle, keyword, lengths.as_slice()) {
        (circle, keyword, []) => (
            circle.unwrap_or(false),
            keyword.unwrap_or(CssRadialSize::FarthestCorner),
        ),
        (_, Some(_), _) => {
            return Err(format!(
                "a radial gradient's size is a keyword or lengths, not both; {RADIAL_SHAPE_FORM}"
            ));
        }
        (None | Some(true), None, [radius @ CssLengthPercent::Px(_)]) => (
            true,
            CssRadialSize::Explicit {
                x: *radius,
                y: *radius,
            },
        ),
        (None | Some(true), None, [CssLengthPercent::Percent(_)]) => {
            return Err("a circle's size is one px length, such as `circle 80px`, since a percentage would differ across and down; for a percentage write an ellipse with two sizes, such as `ellipse 50% 40%`".to_string());
        }
        (None | Some(false), None, [x, y]) => (false, CssRadialSize::Explicit { x: *x, y: *y }),
        (Some(false), None, [_]) => {
            return Err("an ellipse's size is two lengths, across then down, such as `ellipse 80px 40px`; one length is a circle, such as `circle 80px`".to_string());
        }
        _ => {
            return Err("a circle's size is one px length, such as `circle 80px`, and an ellipse's is two, across then down, such as `ellipse 80px 40px`".to_string());
        }
    };
    let (center_x, center_y) = match position_tokens {
        Some(tokens) => css_gradient_position(tokens)?,
        None => (
            CssLengthPercent::Percent(50.0),
            CssLengthPercent::Percent(50.0),
        ),
    };
    Ok(CssRadialGradient {
        circle,
        size,
        center_x,
        center_y,
    })
}

/// The position after `at`: one or two of `left`, `center`, `right`, `top`,
/// `bottom`, px and %, as CSS reads them.
fn css_gradient_position(
    tokens: &[&str],
) -> Result<(CssLengthPercent, CssLengthPercent), String> {
    const FORM: &str = "a gradient's position is one or two values measured from the top left, across then down, such as `at 80% 90%`, `at 40px 20px` or `at right bottom`";
    let center = CssLengthPercent::Percent(50.0);
    let horizontal = |token: &str| match token {
        "left" => Some(CssLengthPercent::Percent(0.0)),
        "center" => Some(center),
        "right" => Some(CssLengthPercent::Percent(100.0)),
        _ => None,
    };
    let vertical = |token: &str| match token {
        "top" => Some(CssLengthPercent::Percent(0.0)),
        "center" => Some(center),
        "bottom" => Some(CssLengthPercent::Percent(100.0)),
        _ => None,
    };
    let is_keyword = |token: &str| horizontal(token).is_some() || vertical(token).is_some();
    let length = |token: &str| {
        if token.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')) {
            css_gradient_length(token)
        } else {
            Err(format!("`{token}` is not a position; {FORM}"))
        }
    };
    match *tokens {
        [] => Err(format!("`at` needs a position after it; {FORM}")),
        [one] => {
            if let Some(y) = vertical(one).filter(|_| one != "center") {
                Ok((center, y))
            } else if let Some(x) = horizontal(one) {
                Ok((x, center))
            } else {
                Ok((length(one)?, center))
            }
        }
        [first, second] => {
            // Two keywords go in either order; a length keeps its place.
            if matches!(first, "top" | "bottom") || matches!(second, "left" | "right") {
                return match (vertical(first), horizontal(second)) {
                    (Some(y), Some(x)) => Ok((x, y)),
                    _ => Err(format!(
                        "`at {first} {second}` puts down before across, which only two keywords may do; {FORM}"
                    )),
                };
            }
            let x = match horizontal(first) {
                Some(x) => x,
                None => length(first)?,
            };
            let y = match vertical(second) {
                Some(y) => y,
                None => length(second)?,
            };
            Ok((x, y))
        }
        _ if tokens.iter().any(|&token| is_keyword(token)) => Err(format!(
            "a position measured from the right or the bottom, such as `at right 10px bottom 20px`, is not read yet; {FORM}"
        )),
        _ => Err(format!("a position has at most two values; {FORM}")),
    }
}

/// A gradient's color stops, each a color and up to two percentages, with
/// the positions CSS gives the stops that have none. Positions are not
/// limited to 0..1 here.
fn css_gradient_stops(
    arguments: &[String],
    color: &mut dyn FnMut(&str) -> Option<u32>,
) -> Result<Vec<CssGradientStop>, String> {
    const TWO: &str = "a gradient needs at least two color stops, each a color and an optional percentage, such as `#ffffff 0%, #000000 100%`";
    if arguments.len() < 2 {
        return Err(TWO.to_string());
    }
    let mut stops = Vec::new();
    for argument in arguments {
        let tokens = split_top_level(argument.trim(), ' ');
        let mut positions = Vec::new();
        let mut color_tokens = Vec::new();
        for token in &tokens {
            if let Some(percent) = token
                .strip_suffix('%')
                .and_then(|number| number.trim().parse::<f32>().ok())
                .filter(|percent| percent.is_finite())
            {
                if color_tokens.is_empty() {
                    return Err(format!(
                        "`{argument}` is not a color stop: a stop is its color and then its position, such as `#ffffff 40%`, and a percentage alone between two stops (a color hint) is not read"
                    ));
                }
                positions.push(percent / 100.0);
            } else if token
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .parse::<f32>()
                .is_ok()
            {
                return Err(format!(
                    "`{token}` is not a position a color stop takes here: a stop's position is a percentage of the gradient, such as `#ffffff 40%`"
                ));
            } else {
                if !positions.is_empty() {
                    return Err(format!(
                        "`{argument}` is not a color stop: a stop is its color and then its position, such as `#ffffff 40%`"
                    ));
                }
                color_tokens.push(token.as_str());
            }
        }
        if positions.len() > 2 {
            return Err(format!(
                "`{argument}` is not a color stop: a stop has at most two positions"
            ));
        }
        let written = color_tokens.join(" ");
        let Some(color) = color(&canonicalize_css_var_functions(&written)) else {
            return Err(format!(
                "`{written}` is not a color a gradient reads: use hex, rgb(), rgba(), black, white, transparent or a Style written var(--name). color-mix() and relative colors such as rgb(from ...) are not read, so to use a Style at another strength declare a Style that holds that rgba() color, such as `--glow: rgba(46, 204, 113, 0.5)`, and write var(--glow)"
            ));
        };
        if positions.is_empty() {
            stops.push((color, None));
        } else {
            for position in positions {
                stops.push((color, Some(position)));
            }
        }
    }
    if stops.len() < 2 {
        return Err(TWO.to_string());
    }

    // CSS stop-position fill-in: missing first/last anchor to 0/1, missing
    // interior positions distribute evenly between the nearest anchors, and
    // positions never decrease along the list.
    let last_index = stops.len() - 1;
    if stops[0].1.is_none() {
        stops[0].1 = Some(0.0);
    }
    if stops[last_index].1.is_none() {
        stops[last_index].1 = Some(1.0);
    }
    let mut resolved = vec![0.0_f32; stops.len()];
    let mut previous_anchor_index = 0;
    resolved[0] = stops[0].1.unwrap_or(0.0);
    for index in 1..stops.len() {
        let Some(position) = stops[index].1 else {
            continue;
        };
        let position = position.max(resolved[previous_anchor_index]);
        resolved[index] = position;
        let gap = index - previous_anchor_index;
        if gap > 1 {
            let start = resolved[previous_anchor_index];
            let step = (position - start) / gap as f32;
            for (offset, slot) in resolved
                .iter_mut()
                .enumerate()
                .take(index)
                .skip(previous_anchor_index + 1)
            {
                *slot = start + step * (offset - previous_anchor_index) as f32;
            }
        }
        previous_anchor_index = index;
    }
    Ok(stops
        .iter()
        .zip(resolved)
        .map(|((color, _), position)| CssGradientStop {
            color: *color,
            position,
        })
        .collect())
}

/// The color `amount` of the way from `from` to `to`, mixed with alpha
/// multiplied in, as CSS mixes the colors between two stops.
fn mix_gradient_colors(from: u32, to: u32, amount: f32) -> u32 {
    let channel = |color: u32, shift: u32| ((color >> shift) & 0xff) as f32 / 255.0;
    let alpha = channel(from, 24) + (channel(to, 24) - channel(from, 24)) * amount;
    let mut mixed = (((alpha * 255.0).round() as u32).min(255)) << 24;
    if alpha <= 0.0 {
        return mixed;
    }
    for shift in [16, 8, 0] {
        let from_part = channel(from, shift) * channel(from, 24);
        let to_part = channel(to, shift) * channel(to, 24);
        let value = (from_part + (to_part - from_part) * amount) / alpha;
        mixed |= (((value * 255.0).round() as u32).min(255)) << shift;
    }
    mixed
}

/// The part of a stop list between 0 and 1, where the runtime's stops live,
/// with the colors CSS draws at 0 and at 1 standing in for stops before and
/// after. What a gradient draws between its ends is unchanged.
fn clip_gradient_stops(stops: Vec<CssGradientStop>) -> Vec<CssGradientStop> {
    let mut clipped: Vec<CssGradientStop> = Vec::with_capacity(stops.len());
    for (index, stop) in stops.iter().enumerate() {
        if stop.position < 0.0 {
            match stops.get(index + 1) {
                Some(next) if next.position > 0.0 => clipped.push(CssGradientStop {
                    color: mix_gradient_colors(
                        stop.color,
                        next.color,
                        -stop.position / (next.position - stop.position),
                    ),
                    position: 0.0,
                }),
                Some(_) => {}
                // Every stop is before the start: the last color fills.
                None => clipped.push(CssGradientStop {
                    color: stop.color,
                    position: 0.0,
                }),
            }
        } else if stop.position > 1.0 {
            match index.checked_sub(1).map(|previous| stops[previous]) {
                Some(previous) if previous.position < 1.0 => clipped.push(CssGradientStop {
                    color: mix_gradient_colors(
                        previous.color,
                        stop.color,
                        (1.0 - previous.position) / (stop.position - previous.position),
                    ),
                    position: 1.0,
                }),
                Some(_) => {}
                // Every stop is past the end: the first color fills.
                None => clipped.push(CssGradientStop {
                    color: stop.color,
                    position: 1.0,
                }),
            }
            break;
        } else {
            clipped.push(*stop);
        }
    }
    if let [only] = clipped.as_slice() {
        let only = *only;
        if only.position > 0.0 {
            clipped.insert(
                0,
                CssGradientStop {
                    position: 0.0,
                    ..only
                },
            );
        } else {
            clipped.push(CssGradientStop {
                position: 1.0,
                ..only
            });
        }
    }
    clipped
}

/// CSS mixes stop colors with alpha multiplied in, so a fade to
/// `transparent` keeps the other stop's color all the way down. The runtime
/// mixes the four channels apart, where `transparent`'s black would show as a
/// gray band. A stop with no alpha draws nothing itself, so it takes the
/// color of the stop it fades from; between two different colors it becomes
/// two stops at one position, one for each side.
fn carry_color_into_transparent_stops(stops: Vec<CssGradientStop>) -> Vec<CssGradientStop> {
    let rgb = |color: u32| color & 0x00ff_ffff;
    let mut carried = Vec::with_capacity(stops.len());
    for (index, stop) in stops.iter().enumerate() {
        if stop.color >> 24 != 0 {
            carried.push(*stop);
            continue;
        }
        let neighbor = |found: Option<&CssGradientStop>| {
            found
                .filter(|neighbor| neighbor.color >> 24 != 0)
                .map(|neighbor| rgb(neighbor.color))
        };
        let before = neighbor(index.checked_sub(1).and_then(|index| stops.get(index)));
        let after = neighbor(stops.get(index + 1));
        match (before, after) {
            (Some(before), Some(after)) if before != after => {
                carried.push(CssGradientStop {
                    color: before,
                    ..*stop
                });
                carried.push(CssGradientStop {
                    color: after,
                    ..*stop
                });
            }
            (Some(color), _) | (None, Some(color)) => carried.push(CssGradientStop {
                color,
                ..*stop
            }),
            (None, None) => carried.push(*stop),
        }
    }
    carried
}

/// Where a `radial-gradient(...)` goes over a box `width` by `height`, as
/// CSS places it: the center, then the ending shape's radius across and its
/// radius down, in px from the box's top-left corner. The same rule the
/// runtime runs at each layout (nux-runtime `css_layout::paint`), for a
/// box whose size is known here.
pub fn css_radial_gradient_geometry(
    radial: &CssRadialGradient,
    width: f32,
    height: f32,
) -> (f32, f32, f32, f32) {
    let center_x = radial.center_x.resolve(width);
    let center_y = radial.center_y.resolve(height);
    let (left, right) = (center_x.abs(), (width - center_x).abs());
    let (top, bottom) = (center_y.abs(), (height - center_y).abs());
    let near = (left.min(right), top.min(bottom));
    let far = (left.max(right), top.max(bottom));
    // The ellipse through a corner with the proportions of its sides.
    let through = |corner: (f32, f32)| {
        if radial.circle {
            let radius = corner.0.portable_hypot(corner.1);
            (radius, radius)
        } else if corner.0 <= 0.0 || corner.1 <= 0.0 {
            corner
        } else {
            let ratio = corner.0 / corner.1;
            let down = corner.1 * std::f32::consts::SQRT_2;
            (ratio * down, down)
        }
    };
    let (radius_x, radius_y) = match radial.size {
        CssRadialSize::FarthestCorner => through(far),
        CssRadialSize::ClosestCorner => through(near),
        CssRadialSize::FarthestSide if radial.circle => (far.0.max(far.1), far.0.max(far.1)),
        CssRadialSize::FarthestSide => far,
        CssRadialSize::ClosestSide if radial.circle => (near.0.min(near.1), near.0.min(near.1)),
        CssRadialSize::ClosestSide => near,
        CssRadialSize::Explicit { x, y } => {
            let x = x.resolve(width).max(0.0);
            (x, if radial.circle { x } else { y.resolve(height).max(0.0) })
        }
    };
    (center_x, center_y, radius_x, radius_y)
}

fn canonicalize_css_var_functions(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    let mut previous = None;
    let mut quote = None;
    let mut escaped = false;
    let mut in_comment = false;
    while let Some(ch) = chars.next() {
        if in_comment {
            out.push(ch);
            if ch == '*' && chars.peek() == Some(&'/') {
                out.push(chars.next().expect("peeked comment terminator"));
                in_comment = false;
                previous = Some('/');
            } else {
                previous = Some(ch);
            }
            continue;
        }
        if let Some(active_quote) = quote {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == active_quote {
                quote = None;
            }
            previous = Some(ch);
            continue;
        }
        if ch == '/' && chars.peek() == Some(&'*') {
            out.push(ch);
            out.push(chars.next().expect("peeked comment opener"));
            in_comment = true;
            previous = Some('*');
            continue;
        }
        if matches!(ch, '\'' | '"') {
            out.push(ch);
            quote = Some(ch);
            previous = Some(ch);
            continue;
        }
        if previous.is_none_or(|previous| !is_css_identifier_character(previous))
            && ch.eq_ignore_ascii_case(&'v')
        {
            let mut probe = chars.clone();
            let is_var = probe
                .next()
                .is_some_and(|next| next.eq_ignore_ascii_case(&'a'))
                && probe
                    .next()
                    .is_some_and(|next| next.eq_ignore_ascii_case(&'r'))
                && probe.next() == Some('(');
            if is_var {
                out.push_str("var(");
                let _ = chars.next();
                let _ = chars.next();
                let _ = chars.next();
                previous = Some('(');
                continue;
            }
        }
        out.push(ch);
        previous = Some(ch);
    }
    out
}

fn is_css_identifier_character(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '\\') || !ch.is_ascii()
}

fn css_gradient_direction_angle(argument: &str) -> Option<f32> {
    if let Some(rest) = argument.strip_prefix("to ") {
        return match rest.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["top"] => Some(0.0),
            ["right"] => Some(90.0),
            ["bottom"] => Some(180.0),
            ["left"] => Some(270.0),
            // Corner keywords are box-dependent ("magic corners"); callers
            // treat the whole gradient as unsupported rather than guessing.
            _ => None,
        };
    }
    argument
        .strip_suffix("deg")
        .and_then(|number| number.trim().parse::<f32>().ok())
        .and_then(canonical_css_gradient_angle)
}

fn canonical_css_gradient_angle(angle: f32) -> Option<f32> {
    if !angle.is_finite() {
        return None;
    }
    let remainder = angle % 360.0;
    let wrapped = if remainder < 0.0 {
        remainder + 360.0
    } else {
        remainder
    };
    // A negative remainder smaller than one f32 ULP at 360 rounds up to 360
    // when wrapped. Preserve the signed remainder rather than erasing its
    // direction; every other equivalent turn uses the canonical positive arc.
    let normalized = if remainder < 0.0 && wrapped == 360.0 {
        remainder
    } else {
        wrapped
    };
    Some(if normalized == 0.0 { 0.0 } else { normalized })
}

/// Endpoints of the CSS gradient line for a box of `width` x `height`, in
/// top-left-origin local coordinates: `(start_x, start_y, end_x, end_y)`.
pub fn css_linear_gradient_endpoints(
    angle_deg: f32,
    width: f32,
    height: f32,
) -> (f32, f32, f32, f32) {
    let radians = angle_deg.to_radians();
    // CSS angles run clockwise from "to top"; screen y grows downward. Snap
    // the near-zero float residue of axis-aligned angles so vertical and
    // horizontal gradients land exactly on the box edges.
    let snap = |value: f32| if value.abs() < 1e-6 { 0.0 } else { value };
    let direction_x = snap(radians.portable_sin());
    let direction_y = snap(-radians.portable_cos());
    let half_length =
        (width * direction_x).abs().max(0.0) / 2.0 + (height * direction_y).abs().max(0.0) / 2.0;
    let center_x = width / 2.0;
    let center_y = height / 2.0;
    (
        center_x - direction_x * half_length,
        center_y - direction_y * half_length,
        center_x + direction_x * half_length,
        center_y + direction_y * half_length,
    )
}

fn split_top_level(value: &str, separator: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0_i32;
    let mut current = String::new();
    for character in value.chars() {
        match character {
            '(' => {
                depth += 1;
                current.push(character);
            }
            ')' => {
                depth -= 1;
                current.push(character);
            }
            _ if character == separator && depth == 0 => {
                if !current.trim().is_empty() {
                    parts.push(current.trim().to_string());
                }
                current = String::new();
            }
            _ => current.push(character),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_string());
    }
    parts
}

pub fn pressable_base_style(
    background_color: Option<u32>,
    text_color: Option<u32>,
    border_color: Option<u32>,
    opacity: Option<f32>,
) -> JsonMap {
    let mut style = JsonMap::new();
    insert_optional_color(
        &mut style,
        PRESSABLE_STYLE_BACKGROUND_COLOR_PATH,
        background_color,
    );
    insert_optional_color(&mut style, PRESSABLE_STYLE_TEXT_COLOR_PATH, text_color);
    insert_optional_color(&mut style, PRESSABLE_STYLE_BORDER_COLOR_PATH, border_color);
    insert_optional_number(&mut style, PRESSABLE_STYLE_OPACITY_PATH, opacity);
    style
}

fn insert_optional_color(style: &mut JsonMap, key: &str, value: Option<u32>) {
    if let Some(value) = value {
        style.insert(key.to_string(), Value::from(value));
    }
}

fn insert_optional_number(style: &mut JsonMap, key: &str, value: Option<f32>) {
    if let Some(value) = value.filter(|value| value.is_finite()) {
        style.insert(key.to_string(), Value::from(value));
    }
}

pub fn pressable_state_style(value: &Value, design_tokens: &JsonMap) -> JsonMap {
    let mut authored = JsonMap::new();
    flatten_style_value(value, &mut authored);

    let mut state_style = JsonMap::new();
    insert_optional_color(
        &mut state_style,
        PRESSABLE_STYLE_BACKGROUND_COLOR_PATH,
        color_field(&authored, design_tokens, "backgroundColor"),
    );
    insert_optional_color(
        &mut state_style,
        PRESSABLE_STYLE_BORDER_COLOR_PATH,
        color_field(&authored, design_tokens, "borderColor"),
    );
    insert_optional_color(
        &mut state_style,
        PRESSABLE_STYLE_TEXT_COLOR_PATH,
        color_field(&authored, design_tokens, "color"),
    );
    insert_optional_number(
        &mut state_style,
        PRESSABLE_STYLE_OPACITY_PATH,
        number_field(&authored, design_tokens, "opacity"),
    );
    state_style
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn fractional_border_widths_use_blinks_css_pixel_value() {
        let style = json!({
            "borderTopWidth": 0.5,
            "borderRightWidth": 1.5,
            "borderBottomWidth": 2.5,
            "borderLeftWidth": 0,
        })
        .as_object()
        .cloned()
        .expect("style object");

        let edges =
            authored_border_width_edges(&style, &JsonMap::new()).expect("border width edges");
        assert_eq!(edges.top, Some(1.0));
        assert_eq!(edges.right, Some(1.0));
        assert_eq!(edges.bottom, Some(2.0));
        assert_eq!(edges.left, Some(0.0));
    }

    #[test]
    fn button_component_instances_receive_no_baked_system_style() {
        let props = json!({
            "label": "Continue",
            "variant": "primary",
        })
        .as_object()
        .cloned()
        .expect("button props are an object");

        assert!(authored_style_for_node("Button", &props, false).is_empty());
    }

    fn gradient_tokens() -> JsonMap {
        json!({
            "--color-canvas-gradient-top": "#090e38",
            "--color-canvas": "#050410",
        })
        .as_object()
        .cloned()
        .unwrap()
    }

    /// A token reaches the renderer as written, so the color names the
    /// compiler takes are colors here too, as `color: teal` is.
    #[test]
    fn a_token_holding_a_color_name_is_that_color() {
        let tokens = json!({ "--accent": "teal", "--warn": "Orange" })
            .as_object()
            .cloned()
            .unwrap();
        assert_eq!(
            color_value(Some(&json!("var(--accent)")), &tokens),
            Some(0xff00_8080)
        );
        assert_eq!(
            color_value(Some(&json!("var(--warn)")), &tokens),
            Some(0xffff_a500)
        );
        assert_eq!(
            color_value(Some(&json!("fuchsia")), &tokens),
            Some(0xffff_00ff)
        );
        assert_eq!(color_value(Some(&json!("notacolor")), &tokens), None);
    }

    #[test]
    fn css_linear_gradient_parses_angle_and_var_stops() {
        let value = json!(
            "linear-gradient(180deg, var(--color-canvas-gradient-top) 0%, var(--color-canvas) 100%)"
        );
        let gradient =
            css_gradient_value(Some(&value), &gradient_tokens()).expect("gradient parses");
        assert_eq!(gradient.angle_deg, 180.0);
        assert_eq!(
            gradient.stops,
            vec![
                CssGradientStop {
                    color: 0xff09_0e38,
                    position: 0.0
                },
                CssGradientStop {
                    color: 0xff05_0410,
                    position: 1.0
                },
            ]
        );
    }

    #[test]
    fn css_linear_gradient_accepts_case_insensitive_nested_var_functions() {
        assert_eq!(
            canonicalize_css_var_functions(
                "VAR(--x, vAr(--y, FoOvAr('VAR(--payload)'))) /* VAR(--comment) */"
            ),
            "var(--x, var(--y, FoOvAr('VAR(--payload)'))) /* VAR(--comment) */"
        );
        let tokens = json!({
            "--Color-Start": "#112233",
            "--Color-End": "#ffffff",
        })
        .as_object()
        .cloned()
        .unwrap();
        let value = json!(
            "linear-gradient(180deg, VAR(--missing-start, vAr(--Color-Start, FoOvAr('VAR(--payload)') /* VAR(--comment) */)) 0%, VaR(--Color-End) 100%)"
        );
        let gradient = css_gradient_value(Some(&value), &tokens)
            .expect("mixed-case nested var() gradient parses natively");
        assert_eq!(gradient.stops[0].color, 0xff11_2233);
        assert_eq!(gradient.stops[1].color, 0xffff_ffff);
    }

    #[test]
    fn css_linear_gradient_defaults_direction_and_positions() {
        let value = json!("linear-gradient(#ff0000, rgb(0, 255, 0), #0000ff)");
        let gradient =
            css_gradient_value(Some(&value), &JsonMap::new()).expect("gradient parses");
        assert_eq!(gradient.angle_deg, 180.0);
        let positions = gradient
            .stops
            .iter()
            .map(|stop| stop.position)
            .collect::<Vec<_>>();
        assert_eq!(positions, vec![0.0, 0.5, 1.0]);
        assert_eq!(gradient.stops[1].color, 0xff00_ff00);
    }

    #[test]
    fn css_linear_gradient_supports_to_side_keywords() {
        let value = json!("linear-gradient(to right, #000000 25%, #ffffff)");
        let gradient =
            css_gradient_value(Some(&value), &JsonMap::new()).expect("gradient parses");
        assert_eq!(gradient.angle_deg, 90.0);
        assert_eq!(gradient.stops[0].position, 0.25);
        assert_eq!(gradient.stops[1].position, 1.0);
    }

    #[test]
    fn css_linear_gradient_normalizes_degree_angles_in_native_f32_domain() {
        for (authored, canonical) in [
            ("45.123456789123456789", "45.12345504760742"),
            ("0.0000001", "0.00000010000000116860974"),
            ("-450.25", "269.75"),
            ("123456789012345678901234567890", "152"),
            (
                "1.0000000596046447753906250000000000000001",
                "1.0000001192092896",
            ),
        ] {
            let value = json!(format!("linear-gradient({authored}deg, #000000, #ffffff)"));
            let gradient = css_gradient_value(Some(&value), &JsonMap::new())
                .unwrap_or_else(|| panic!("gradient angle '{authored}' parses"));
            let expected = canonical
                .parse::<f32>()
                .unwrap_or_else(|_| panic!("canonical angle '{canonical}' parses as f32"));
            assert_eq!(
                gradient.angle_deg.to_bits(),
                expected.to_bits(),
                "authored angle '{authored}' must match canonical '{canonical}'"
            );
        }
    }

    #[test]
    fn css_linear_gradient_unresolved_var_stop_records_drop_and_fails() {
        let value = json!("linear-gradient(180deg, var(--missing-token), #ffffff)");
        begin_style_drop_collection();
        let gradient = with_style_drop_property("background", || {
            css_gradient_value(Some(&value), &JsonMap::new())
        });
        let report = take_style_drops();
        assert_eq!(gradient, None);
        assert!(
            report
                .drops
                .iter()
                .any(|drop| drop.reason == StyleDropReason::UnresolvedVariable),
            "expected unresolved-variable drop: {:?}",
            report.drops
        );
    }

    #[test]
    fn css_linear_gradient_rejects_corner_keywords_with_drop() {
        let value = json!("linear-gradient(to top right, #000000, #ffffff)");
        begin_style_drop_collection();
        let gradient = with_style_drop_property("background", || {
            css_gradient_value(Some(&value), &JsonMap::new())
        });
        let report = take_style_drops();
        // "to top right" is not a direction we lower, so the first argument
        // parses as a stop with an unparseable color and the gradient drops.
        assert_eq!(gradient, None);
        assert!(!report.drops.is_empty());
    }

    #[test]
    fn css_linear_gradient_rejects_position_before_color_like_the_static_peer() {
        let value = json!("linear-gradient(0% #000000, 100% #ffffff)");
        assert_eq!(
            css_gradient_value(Some(&value), &JsonMap::new()),
            None
        );
    }

    #[test]
    fn css_linear_gradient_endpoints_map_css_angles() {
        assert_eq!(
            css_linear_gradient_endpoints(180.0, 400.0, 800.0),
            (200.0, 0.0, 200.0, 800.0)
        );
        assert_eq!(
            css_linear_gradient_endpoints(0.0, 400.0, 800.0),
            (200.0, 800.0, 200.0, 0.0)
        );
        assert_eq!(
            css_linear_gradient_endpoints(90.0, 400.0, 800.0),
            (0.0, 400.0, 400.0, 400.0)
        );
    }

    fn radial(value: &str) -> CssGradient {
        css_gradient_value(Some(&json!(value)), &JsonMap::new())
            .unwrap_or_else(|| panic!("{value} parses: {:?}", css_gradient_problem(value)))
    }

    #[test]
    fn css_radial_gradient_defaults_to_a_farthest_corner_ellipse_at_the_center() {
        let gradient = radial("radial-gradient(#ff0000, #0000ff)");
        assert_eq!(gradient.radial, Some(CssRadialGradient::default()));
        assert_eq!(
            gradient.stops,
            vec![
                CssGradientStop {
                    color: 0xffff_0000,
                    position: 0.0
                },
                CssGradientStop {
                    color: 0xff00_00ff,
                    position: 1.0
                },
            ]
        );
        assert_eq!(radial("linear-gradient(#ff0000, #0000ff)").radial, None);
    }

    #[test]
    fn css_radial_gradient_reads_shape_size_and_position() {
        use CssLengthPercent::{Percent, Px};
        use CssRadialSize::*;
        let center = Percent(50.0);
        for (written, circle, size, x, y) in [
            ("circle", true, FarthestCorner, center, center),
            ("ellipse", false, FarthestCorner, center, center),
            ("closest-side", false, ClosestSide, center, center),
            ("circle closest-corner", true, ClosestCorner, center, center),
            ("farthest-side circle", true, FarthestSide, center, center),
            ("ellipse farthest-corner", false, FarthestCorner, center, center),
            ("80px", true, Explicit { x: Px(80.0), y: Px(80.0) }, center, center),
            ("circle 80px", true, Explicit { x: Px(80.0), y: Px(80.0) }, center, center),
            ("80px 40px", false, Explicit { x: Px(80.0), y: Px(40.0) }, center, center),
            ("ellipse 50% 25%", false, Explicit { x: Percent(50.0), y: Percent(25.0) }, center, center),
            ("at 30% 40%", false, FarthestCorner, Percent(30.0), Percent(40.0)),
            ("at 12px 0", false, FarthestCorner, Px(12.0), Px(0.0)),
            ("at left", false, FarthestCorner, Percent(0.0), center),
            ("at bottom", false, FarthestCorner, center, Percent(100.0)),
            ("at 20px", false, FarthestCorner, Px(20.0), center),
            ("at right bottom", false, FarthestCorner, Percent(100.0), Percent(100.0)),
            ("at top left", false, FarthestCorner, Percent(0.0), Percent(0.0)),
            ("at center top", false, FarthestCorner, center, Percent(0.0)),
            ("at left 25%", false, FarthestCorner, Percent(0.0), Percent(25.0)),
            ("circle closest-side at 30% 40%", true, ClosestSide, Percent(30.0), Percent(40.0)),
            ("circle 24px at -10px 110%", true, Explicit { x: Px(24.0), y: Px(24.0) }, Px(-10.0), Percent(110.0)),
        ] {
            let gradient = radial(&format!("radial-gradient({written}, #000000, #ffffff)"));
            assert_eq!(
                gradient.radial,
                Some(CssRadialGradient {
                    circle,
                    size,
                    center_x: x,
                    center_y: y
                }),
                "{written}"
            );
            assert_eq!(gradient.stops.len(), 2, "{written}");
        }
        // Laid out over several lines, as a stylesheet often has it.
        assert_eq!(
            radial("radial-gradient(\n  circle  at 30% 40%,\n  #000000,\n  #ffffff 50%\n)"),
            radial("radial-gradient(circle at 30% 40%, #000000, #ffffff 50%)")
        );
    }

    /// What is not drawn says what to write instead.
    #[test]
    fn css_gradient_refusals_say_what_to_write() {
        for (written, teaches) in [
            ("radial-gradient(circle 50%, #000000, #ffffff)", "`ellipse 50% 40%`"),
            ("radial-gradient(ellipse 80px, #000000, #ffffff)", "`ellipse 80px 40px`"),
            ("radial-gradient(circle 80px 40px, #000000, #ffffff)", "`circle 80px`"),
            ("radial-gradient(circle closest-side 80px, #000000, #ffffff)", "a keyword or lengths, not both"),
            ("radial-gradient(circle 2em, #000000, #ffffff)", "px or %"),
            ("radial-gradient(circle -4px, #000000, #ffffff)", "not negative"),
            ("radial-gradient(circle at right 10px bottom 20px, #000000, #ffffff)", "`at 80% 90%`"),
            ("radial-gradient(circle at top 20px, #000000, #ffffff)", "down before across"),
            ("radial-gradient(circle at, #000000, #ffffff)", "`at` needs a position"),
            ("radial-gradient(circle at middle, #000000, #ffffff)", "`middle` is not a position"),
            ("radial-gradient(circle closest-side, #000000, #ffffff 120%)", "`circle 120px`"),
            ("radial-gradient(#000000, #ffffff 40px)", "`#ffffff 40%`"),
            ("radial-gradient(#000000, 30%, #ffffff)", "color hint"),
            ("radial-gradient(#000000)", "at least two color stops"),
            ("radial-gradient(circle, #000000)", "at least two color stops"),
            ("radial-gradient(#000000, notacolor)", "hex, rgb(), rgba(), black, white, transparent or a Style"),
            ("linear-gradient(to top right, #000000, #ffffff)", "an angle such as 45deg"),
            ("linear-gradient(#000000, #ffffff), #ff0000", "layered backgrounds"),
            ("radial-gradient(#000000, #ffffff) #ff0000", "layered backgrounds"),
            (
                "radial-gradient(#000000, #ffffff), linear-gradient(#000000, #ffffff)",
                "layered backgrounds",
            ),
        ] {
            let problem = css_gradient_problem(written)
                .unwrap_or_else(|| panic!("{written} should be refused"));
            assert!(problem.contains(teaches), "{written}: {problem}");
            assert_eq!(
                css_gradient_value(Some(&json!(written)), &JsonMap::new()),
                None,
                "{written}"
            );
        }
        for written in [
            "radial-gradient(circle farthest-corner, #000000, #ffffff 120%)",
            "radial-gradient(#000000 -20%, #ffffff 120%)",
            "linear-gradient(#000000 -20%, #ffffff 120%)",
            "radial-gradient(rgba(0, 0, 0, 0.5) 10% 20%, transparent)",
        ] {
            assert_eq!(css_gradient_problem(written), None, "{written}");
        }
    }

    /// Stops before 0% and past 100% leave the colors CSS draws at the two
    /// ends: red at -100% to blue at 100% is their even mix at 0%.
    #[test]
    fn css_gradient_stops_outside_the_line_are_cut_at_its_ends() {
        let stops = |written: &str| {
            radial(written)
                .stops
                .iter()
                .map(|stop| (stop.color, stop.position))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            stops("linear-gradient(#ff0000 -100%, #0000ff 100%)"),
            vec![(0xff80_0080, 0.0), (0xff00_00ff, 1.0)]
        );
        assert_eq!(
            stops("linear-gradient(#ff0000 0%, #0000ff 200%)"),
            vec![(0xffff_0000, 0.0), (0xff80_0080, 1.0)]
        );
        assert_eq!(
            stops("linear-gradient(#000000 -100%, #ffffff 300%)"),
            vec![(0xff40_4040, 0.0), (0xff80_8080, 1.0)]
        );
        assert_eq!(
            stops("linear-gradient(#ff0000 50%, #00ff00 150%, #0000ff 250%)"),
            vec![(0xffff_0000, 0.5), (0xff80_8000, 1.0)]
        );
        // Every stop on one side: the nearest color fills.
        assert_eq!(
            stops("linear-gradient(#ff0000 120%, #0000ff 150%)"),
            vec![(0xffff_0000, 0.0), (0xffff_0000, 1.0)]
        );
        assert_eq!(
            stops("linear-gradient(#ff0000 -50%, #0000ff -20%)"),
            vec![(0xff00_00ff, 0.0), (0xff00_00ff, 1.0)]
        );
    }

    /// A fade to `transparent` keeps the color it fades from, as CSS's
    /// alpha-multiplied mixing does: white to transparent never grays.
    #[test]
    fn css_gradient_transparent_stops_take_their_neighbors_color() {
        let stops = |written: &str| {
            radial(written)
                .stops
                .iter()
                .map(|stop| (stop.color, stop.position))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            stops("radial-gradient(#ffffff, transparent)"),
            vec![(0xffff_ffff, 0.0), (0x00ff_ffff, 1.0)]
        );
        assert_eq!(
            stops("radial-gradient(transparent, rgba(255, 0, 0, 0.5))"),
            vec![(0x00ff_0000, 0.0), (0x80ff_0000, 1.0)]
        );
        // Between two colors, one stop for each side.
        assert_eq!(
            stops("linear-gradient(#ff0000, transparent, #0000ff)"),
            vec![
                (0xffff_0000, 0.0),
                (0x00ff_0000, 0.5),
                (0x0000_00ff, 0.5),
                (0xff00_00ff, 1.0)
            ]
        );
        assert_eq!(
            stops("linear-gradient(transparent, transparent)"),
            vec![(0x0000_0000, 0.0), (0x0000_0000, 1.0)]
        );
    }

    /// CSS Images 3's ending shapes, worked by hand for a box 200 by 100
    /// with the center at (50, 20): 50 and 150 to the sides, 20 and 80 to
    /// the top and bottom.
    #[test]
    fn css_radial_gradient_geometry_follows_css_ending_shapes() {
        use CssLengthPercent::{Percent, Px};
        let at = |circle, size| CssRadialGradient {
            circle,
            size,
            center_x: Percent(25.0),
            center_y: Px(20.0),
        };
        let close = |actual: (f32, f32, f32, f32), radii: (f32, f32)| {
            assert_eq!((actual.0, actual.1), (50.0, 20.0));
            assert!(
                (actual.2 - radii.0).abs() < 1e-3 && (actual.3 - radii.1).abs() < 1e-3,
                "{actual:?} against {radii:?}"
            );
        };
        let geometry = |circle, size| css_radial_gradient_geometry(&at(circle, size), 200.0, 100.0);
        close(geometry(true, CssRadialSize::ClosestSide), (20.0, 20.0));
        close(geometry(false, CssRadialSize::ClosestSide), (50.0, 20.0));
        close(geometry(true, CssRadialSize::FarthestSide), (150.0, 150.0));
        close(geometry(false, CssRadialSize::FarthestSide), (150.0, 80.0));
        // A circle through a corner: the corner's distance. 50, 20 is
        // 53.852; 150, 80 is 170.
        close(geometry(true, CssRadialSize::ClosestCorner), (53.852, 53.852));
        close(geometry(true, CssRadialSize::FarthestCorner), (170.0, 170.0));
        // An ellipse through a corner keeps its sides' proportions: the
        // side ellipse grown by the square root of two.
        close(geometry(false, CssRadialSize::ClosestCorner), (70.711, 28.284));
        close(geometry(false, CssRadialSize::FarthestCorner), (212.132, 113.137));
        close(
            geometry(
                false,
                CssRadialSize::Explicit {
                    x: Percent(10.0),
                    y: Percent(30.0),
                },
            ),
            (20.0, 30.0),
        );
        close(
            geometry(
                true,
                CssRadialSize::Explicit {
                    x: Px(24.0),
                    y: Px(24.0),
                },
            ),
            (24.0, 24.0),
        );
    }

    #[test]
    fn is_css_gradient_value_detects_gradient_strings() {
        assert!(is_css_gradient_value(Some(&json!(
            "linear-gradient(180deg, #000, #fff)"
        ))));
        assert!(is_css_gradient_value(Some(&json!(
            "radial-gradient(#000, #fff)"
        ))));
        assert!(!is_css_gradient_value(Some(&json!("#ffffff"))));
        assert!(!is_css_gradient_value(None));
    }

    // Shorthand-valued design-token conformance
    // (specs/design-token-var-contract-spec.md): every shorthandRow's wire
    // style runs through the shared readers exactly as the engine and the
    // publish compiler read it (env substitution first, then border width /
    // border color / layout style), asserting resolved values AND the exact
    // set of typed drop reasons.
    #[test]
    fn shorthand_token_matrix_conformance() {
        let matrix: serde_json::Value =
            serde_json::from_str(include_str!("../unit-conversion-matrix.json"))
                .expect("unit-conversion-matrix.json parses");
        let rows = matrix["shorthandRows"].as_array().expect("shorthandRows");
        assert!(!rows.is_empty());
        for (index, row) in rows.iter().enumerate() {
            let Some(wire) = row.get("wire").and_then(|value| value.as_object()) else {
                // parseError rows are TS-only.
                assert!(
                    row.get("parseError").is_some(),
                    "row {index}: needs wire or parseError"
                );
                continue;
            };
            let tokens = row
                .get("tokens")
                .and_then(|value| value.as_object())
                .cloned()
                .unwrap_or_default();
            let expect = row["expect"].as_object().expect("row expect");
            let expected_drops = row["drops"]
                .as_array()
                .expect("row drops")
                .iter()
                .map(|value| value.as_str().expect("drop reason").to_string())
                .collect::<std::collections::BTreeSet<_>>();

            let mut style = wire.clone();
            substitute_env_lengths_in_style(&mut style, EnvSubstitutionInsets::default());

            begin_style_drop_collection();
            let width_edges = authored_border_width_edges(&style, &tokens);
            let border_color = authored_border_color(&style, &tokens);
            let border_style = authored_border_style(&style, &tokens);
            let layout_style = authored_layout_style(&style, &tokens);
            let report = take_style_drops();

            let recorded = report
                .drops
                .iter()
                .map(|drop| drop.reason.as_str().to_string())
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(
                recorded, expected_drops,
                "row {index}: drop reasons diverged (report: {report:?})"
            );

            let expect_edges = |key: &str| -> Option<[Option<f32>; 4]> {
                expect.get(key).map(|value| {
                    let values = value.as_array().expect("edge array");
                    [0, 1, 2, 3].map(|i| values[i].as_f64().map(|v| v as f32))
                })
            };

            if let Some(expected) = expect_edges("borderWidthEdges") {
                let edges = width_edges
                    .as_ref()
                    .unwrap_or_else(|| panic!("row {index}: expected border width edges"));
                assert_eq!(
                    [edges.top, edges.right, edges.bottom, edges.left],
                    expected,
                    "row {index}: border width edges"
                );
            } else {
                assert_eq!(width_edges, None, "row {index}: unexpected border widths");
            }

            match expect.get("borderColor") {
                Some(expected) => {
                    let expected =
                        u32::from_str_radix(expected.as_str().expect("argb hex"), 16).unwrap();
                    assert_eq!(border_color, Some(expected), "row {index}: border color");
                }
                None => assert_eq!(border_color, None, "row {index}: unexpected border color"),
            }

            match expect.get("borderStyle") {
                Some(expected) => {
                    let expected = match expected.as_str().expect("border style keyword") {
                        "solid" => AuthoredBorderStyle::Solid,
                        "dashed" => AuthoredBorderStyle::Dashed,
                        "dotted" => AuthoredBorderStyle::Dotted,
                        other => panic!("row {index}: unknown borderStyle expectation {other}"),
                    };
                    assert_eq!(border_style, Some(expected), "row {index}: border style");
                }
                None => assert_eq!(border_style, None, "row {index}: unexpected border style"),
            }

            if let Some(expected) = expect_edges("cornerRadii") {
                let radii = layout_style
                    .as_ref()
                    .and_then(|layout_style| layout_style.corner_radius.as_ref())
                    .unwrap_or_else(|| panic!("row {index}: expected corner radii"));
                assert_eq!(
                    [
                        radii
                            .top_left
                            .as_ref()
                            .and_then(AuthoredLayoutLength::px_value),
                        radii
                            .top_right
                            .as_ref()
                            .and_then(AuthoredLayoutLength::px_value),
                        radii
                            .bottom_right
                            .as_ref()
                            .and_then(AuthoredLayoutLength::px_value),
                        radii
                            .bottom_left
                            .as_ref()
                            .and_then(AuthoredLayoutLength::px_value)
                    ],
                    expected,
                    "row {index}: corner radii"
                );
            }

            if let Some(expected) = expect.get("gapRow").and_then(|value| value.as_f64()) {
                let gap = layout_style
                    .as_ref()
                    .and_then(|layout_style| layout_style.gap_vertical.as_ref())
                    .and_then(AuthoredLayoutLength::px_value);
                assert_eq!(gap, Some(expected as f32), "row {index}: gap row");
            }
            if let Some(expected) = expect.get("gapColumn").and_then(|value| value.as_f64()) {
                let gap = layout_style
                    .as_ref()
                    .and_then(|layout_style| layout_style.gap_horizontal.as_ref())
                    .and_then(AuthoredLayoutLength::px_value);
                assert_eq!(gap, Some(expected as f32), "row {index}: gap column");
            }

            if let Some(expected) = expect_edges("paddingEdges") {
                let padding = layout_style
                    .as_ref()
                    .and_then(|layout_style| layout_style.padding.as_ref())
                    .unwrap_or_else(|| panic!("row {index}: expected padding edges"));
                let actual = [
                    padding
                        .top
                        .as_ref()
                        .and_then(AuthoredLayoutLength::px_value),
                    padding
                        .right
                        .as_ref()
                        .and_then(AuthoredLayoutLength::px_value),
                    padding
                        .bottom
                        .as_ref()
                        .and_then(AuthoredLayoutLength::px_value),
                    padding
                        .left
                        .as_ref()
                        .and_then(AuthoredLayoutLength::px_value),
                ];
                assert_eq!(actual, expected, "row {index}: padding edges");
            }
        }
    }

    // Field-table drift guard (review finding, 2026-07-10): the JSON
    // artifact's fieldKinds is the cross-language source for the field ->
    // kind table; FIELD_UNIT_SPECS must match it exactly in both directions
    // (the TS capability sets are derived from the same map in
    // unit-constants-drift.test.ts).
    #[test]
    fn field_unit_specs_match_shared_artifact() {
        let artifact: serde_json::Value =
            serde_json::from_str(include_str!("../unit-constants.json"))
                .expect("unit-constants.json parses");
        let field_kinds = artifact["fieldKinds"]
            .as_object()
            .expect("fieldKinds object");
        assert_eq!(
            field_kinds.len(),
            FIELD_UNIT_SPECS.len(),
            "fieldKinds and FIELD_UNIT_SPECS list different field counts"
        );
        for spec in FIELD_UNIT_SPECS {
            let expected = match spec.kind {
                FieldUnitKind::FontSize => "fontSize",
                FieldUnitKind::NumberPx => "numberPx",
                FieldUnitKind::Radius => "radius",
                FieldUnitKind::Scalar => "scalar",
                FieldUnitKind::Length => "length",
                FieldUnitKind::TranslatePx => "translatePx",
                FieldUnitKind::LineHeight => "lineHeight",
            };
            assert_eq!(
                field_kinds.get(spec.field).and_then(|value| value.as_str()),
                Some(expected),
                "field {} drifted between FIELD_UNIT_SPECS and unit-constants.json",
                spec.field
            );
        }
    }

    // Unit-conversion overhaul P1: every row of the conformance matrix runs
    // through the declared field resolver; a contract change that isn't
    // reflected in the matrix (or vice versa) fails here. The TS lowering
    // consumes the same fixture.
    #[test]
    fn unit_conversion_matrix_conformance() {
        let matrix: serde_json::Value =
            serde_json::from_str(include_str!("../unit-conversion-matrix.json"))
                .expect("unit-conversion-matrix.json parses");
        let rows = matrix["rows"].as_array().expect("matrix rows");
        assert!(!rows.is_empty());
        for (index, row) in rows.iter().enumerate() {
            let field = row["field"].as_str().expect("row field");
            let spec = field_unit_spec(field).unwrap_or_else(|| {
                panic!("row {index}: field {field} missing from FIELD_UNIT_SPECS")
            });
            let mut style = serde_json::Map::new();
            style.insert(field.to_string(), row["value"].clone());
            if let Some(font_size) = row.pointer("/ctx/fontSize") {
                style.insert("fontSize".to_string(), font_size.clone());
            }
            let tokens = row
                .get("tokens")
                .and_then(|value| value.as_object())
                .cloned()
                .unwrap_or_default();
            begin_style_drop_collection();
            let resolved = resolve_field_px(spec, &style, &tokens);
            let drops = take_style_drops();
            let expect = row["expect"].as_object().expect("row expect");
            let label = format!("row {index}: {field} = {}", row["value"]);
            if let Some(px) = expect.get("px") {
                assert_eq!(
                    resolved,
                    ResolvedFieldValue::Px(px.as_f64().unwrap() as f32),
                    "{label}"
                );
            } else if let Some(percent) = expect.get("percent") {
                assert_eq!(
                    resolved,
                    ResolvedFieldValue::Percent(percent.as_f64().unwrap() as f32),
                    "{label}"
                );
            } else if expect.contains_key("auto") {
                assert_eq!(resolved, ResolvedFieldValue::Auto, "{label}");
            } else if let Some(reason) = expect.get("drop") {
                assert_eq!(resolved, ResolvedFieldValue::Dropped, "{label}");
                let reason = reason.as_str().unwrap();
                assert!(
                    drops
                        .drops
                        .iter()
                        .any(|drop| drop.reason.as_str() == reason),
                    "{label}: expected drop reason {reason}, got {:?}",
                    drops.drops
                );
                continue;
            } else {
                panic!("{label}: row has no recognized expectation");
            }
            assert!(
                drops.is_empty(),
                "{label}: unexpected style drops {:?}",
                drops.drops
            );
        }
    }

    // Unit-conversion overhaul P0: the cross-language constants artifact is
    // the single source of truth; this test fails if the Rust constant
    // drifts from it (the TS side has the mirror test).
    #[test]
    fn unit_constants_match_shared_artifact() {
        let artifact: serde_json::Value =
            serde_json::from_str(include_str!("../unit-constants.json"))
                .expect("unit-constants.json parses");
        assert_eq!(
            artifact["lineHeightMultiplierLimit"].as_f64(),
            Some(f64::from(LINE_HEIGHT_MULTIPLIER_LIMIT)),
            "LINE_HEIGHT_MULTIPLIER_LIMIT drifted from unit-constants.json"
        );
        // Rust has no rem resolution yet (rem records a style drop); the
        // artifact's rem basis is pinned against the line-height default
        // font size, which shares the CSS 16px root basis. P1's resolver
        // introduces a dedicated REM_BASIS_PX and re-points this assertion.
        assert_eq!(
            artifact["remBasisPx"].as_f64(),
            Some(f64::from(LINE_HEIGHT_DEFAULT_FONT_SIZE)),
            "remBasisPx drifted from unit-constants.json"
        );
    }

    #[test]
    fn authored_style_applies_system_props_before_inline_style() {
        let props = json!({
            "size": "xl",
            "weight": "bold",
            "color": "primary",
            "align": "center",
            "style": [
                null,
                false,
                { "x": 12, "fontSize": 22 },
                { "fontSize": 24 }
            ],
        })
        .as_object()
        .unwrap()
        .clone();

        let style = authored_style_for_node("Text", &props, false);
        assert_eq!(number_field(&style, &JsonMap::new(), "x"), Some(12.0));
        assert_eq!(
            number_field(&style, &JsonMap::new(), "fontSize"),
            Some(24.0)
        );
        assert_eq!(
            number_field(&style, &JsonMap::new(), "lineHeight"),
            Some(28.0)
        );
        assert_eq!(
            number_field(&style, &JsonMap::new(), "fontWeight"),
            Some(700.0)
        );
        let tokens = json!({ "--color-primary": "#2563eb" })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(color_field(&style, &tokens, "color"), Some(0xff2563eb));
        assert_eq!(
            string_field(&style, &JsonMap::new(), "textAlign").as_deref(),
            Some("center")
        );
    }

    #[test]
    fn image_system_style_matches_the_react_resize_mode_contract() {
        for (props, expected) in [
            (json!({}), "cover"),
            (json!({ "resizeMode": "contain" }), "contain"),
            (json!({ "resizeMode": "unsupported" }), "cover"),
            (
                json!({
                    "resizeMode": "contain",
                    "style": { "objectFit": "fill" }
                }),
                "fill",
            ),
        ] {
            let props = props.as_object().expect("Image props");
            let style = authored_style_for_node("Image", props, false);
            assert_eq!(
                string_field(&style, &JsonMap::new(), "objectFit").as_deref(),
                Some(expected),
            );
        }
    }

    #[test]
    fn authored_text_default_color_prefers_design_md_surface_token() {
        let props = JsonMap::new();
        let style = authored_style_for_node("Text", &props, false);
        let tokens = json!({ "--color-on-surface": "#f8fafc" })
            .as_object()
            .unwrap()
            .clone();

        assert_eq!(color_field(&style, &tokens, "color"), Some(0xfff8fafc));
    }

    #[test]
    fn resolves_nested_css_var_fallbacks() {
        let tokens = json!({ "--primary": "#336699" })
            .as_object()
            .unwrap()
            .clone();
        let value = Value::String("var(--missing, var(--primary))".to_string());

        assert_eq!(color_value(Some(&value), &tokens), Some(0xff336699));
    }

    #[test]
    fn finite_number_accepts_px_suffixed_token_values() {
        let tokens = json!({
            "--text-style-heading-lg-size": "32px",
            "--text-style-heading-lg-tracking": "-0.6px",
            "--text-style-heading-lg-weight": "700",
        })
        .as_object()
        .unwrap()
        .clone();

        let size = Value::String("var(--text-style-heading-lg-size)".to_string());
        assert_eq!(finite_number(Some(&size), &tokens), Some(32.0));
        let tracking = Value::String("var(--text-style-heading-lg-tracking)".to_string());
        assert_eq!(finite_number(Some(&tracking), &tokens), Some(-0.6));
        let weight = Value::String("var(--text-style-heading-lg-weight)".to_string());
        assert_eq!(finite_number(Some(&weight), &tokens), Some(700.0));
        assert_eq!(
            finite_number(Some(&Value::String("18px".to_string())), &JsonMap::new()),
            Some(18.0)
        );
        assert_eq!(
            finite_number(Some(&Value::String("auto".to_string())), &JsonMap::new()),
            None
        );
    }

    #[test]
    fn finite_number_rounds_numeric_strings_directly_to_f32() {
        let exact_halfway = "1.000000059604644785390625";
        let expected = 0x3f80_0001;

        assert_eq!(
            finite_number(
                Some(&Value::String(exact_halfway.to_string())),
                &JsonMap::new(),
            )
            .expect("numeric string parses")
            .to_bits(),
            expected,
        );
        assert_eq!(
            finite_number(
                Some(&Value::String(format!("{exact_halfway}px"))),
                &JsonMap::new(),
            )
            .expect("px string parses")
            .to_bits(),
            expected,
        );
    }

    // Gap #4: agent-authored frames use viewport units (minHeight:100vh on
    // screen roots); they map to percent-of-parent so preview and publish
    // agree, instead of being dropped and letting roots hug content.
    #[test]
    fn authored_length_value_maps_viewport_units_to_percent() {
        let tokens = json!({ "--hero-height": "50vh" })
            .as_object()
            .unwrap()
            .clone();

        let vh = Value::String("100vh".to_string());
        assert_eq!(
            authored_length_value(Some(&vh), &JsonMap::new()),
            Some(AuthoredLayoutLength {
                value: Some(100.0),
                unit: Some("percent".to_string()),
            })
        );
        let vw = Value::String("75vw".to_string());
        assert_eq!(
            authored_length_value(Some(&vw), &JsonMap::new()),
            Some(AuthoredLayoutLength {
                value: Some(75.0),
                unit: Some("percent".to_string()),
            })
        );
        let token = Value::String("var(--hero-height)".to_string());
        assert_eq!(
            authored_length_value(Some(&token), &tokens),
            Some(AuthoredLayoutLength {
                value: Some(50.0),
                unit: Some("percent".to_string()),
            })
        );
    }

    #[test]
    fn authored_length_value_refuses_fit_content_functions() {
        for value in ["fit-content(120px)", "fit-content(50%)"] {
            assert_eq!(
                authored_length_value(Some(&json!(value)), &JsonMap::new()),
                None,
                "{value}"
            );
        }
    }

    #[test]
    fn authored_layout_style_resolves_min_height() {
        let style = json!({ "minHeight": "100vh" }).as_object().unwrap().clone();

        let layout_style = authored_layout_style(&style, &JsonMap::new()).unwrap();
        let min_height = layout_style.min_height.unwrap();
        assert!(min_height.is_percent());
        assert_eq!(min_height.value, Some(100.0));

        let px_style = json!({ "minHeight": 480 }).as_object().unwrap().clone();
        let layout_style = authored_layout_style(&px_style, &JsonMap::new()).unwrap();
        assert_eq!(layout_style.min_height.unwrap().px_value(), Some(480.0));
    }

    // Gap #5: the DS generation contract documents lineHeight as a unitless
    // multiplier of fontSize ("1.05"); the RN-style inline dialect authors
    // absolute px. Both forms must resolve, split at
    // LINE_HEIGHT_MULTIPLIER_LIMIT, matching the TS DESIGN.md parser.
    #[test]
    fn line_height_resolves_multipliers_and_px() {
        let style = json!({ "fontSize": 20, "lineHeight": 1.4 })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(line_height_px_field(&style, &JsonMap::new()), Some(28.0));

        let string_multiplier = json!({ "fontSize": "17px", "lineHeight": "1.5" })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            line_height_px_field(&string_multiplier, &JsonMap::new()),
            Some(25.5)
        );

        let percent = json!({ "fontSize": 20, "lineHeight": "150%" })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(line_height_px_field(&percent, &JsonMap::new()), Some(30.0));

        let px_number = json!({ "fontSize": 20, "lineHeight": 28 })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            line_height_px_field(&px_number, &JsonMap::new()),
            Some(28.0)
        );

        let px_string = json!({ "fontSize": 20, "lineHeight": "38.4px" })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            line_height_px_field(&px_string, &JsonMap::new()),
            Some(38.4)
        );

        // Unitless token values are the DS-generated form.
        let tokens = json!({ "--text-style-body-line-height": "1.2" })
            .as_object()
            .unwrap()
            .clone();
        let token_style = json!({
            "fontSize": 30,
            "lineHeight": "var(--text-style-body-line-height)"
        })
        .as_object()
        .unwrap()
        .clone();
        assert_eq!(line_height_px_field(&token_style, &tokens), Some(36.0));

        // Multiplier without an explicit fontSize uses the shared default.
        let no_font_size = json!({ "lineHeight": 1.0 }).as_object().unwrap().clone();
        assert_eq!(
            line_height_px_field(&no_font_size, &JsonMap::new()),
            Some(LINE_HEIGHT_DEFAULT_FONT_SIZE)
        );

        // Unparseable forms stay unresolved (they surface through the
        // style-drop diagnostics channel).
        let unparseable = json!({ "fontSize": 20, "lineHeight": "calc(100% + 4px)" })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(line_height_px_field(&unparseable, &JsonMap::new()), None);
    }

    #[test]
    fn authored_box_edges_parses_multi_value_shorthand() {
        let tokens = json!({
            "--card-padding": "24px 16px",
            "--badge-padding": "2px 8px 4px",
        })
        .as_object()
        .unwrap()
        .clone();

        let style = json!({ "padding": "var(--card-padding)" })
            .as_object()
            .unwrap()
            .clone();
        let edges =
            authored_box_edges(&style, &tokens, "padding").expect("token shorthand should parse");
        assert_eq!(edges.top.as_ref().and_then(|l| l.px_value()), Some(24.0));
        assert_eq!(edges.right.as_ref().and_then(|l| l.px_value()), Some(16.0));
        assert_eq!(edges.bottom.as_ref().and_then(|l| l.px_value()), Some(24.0));
        assert_eq!(edges.left.as_ref().and_then(|l| l.px_value()), Some(16.0));

        let style = json!({ "padding": "8px 12px 16px 20px" })
            .as_object()
            .unwrap()
            .clone();
        let edges = authored_box_edges(&style, &JsonMap::new(), "padding")
            .expect("literal 4-value shorthand should parse");
        assert_eq!(edges.top.as_ref().and_then(|l| l.px_value()), Some(8.0));
        assert_eq!(edges.right.as_ref().and_then(|l| l.px_value()), Some(12.0));
        assert_eq!(edges.bottom.as_ref().and_then(|l| l.px_value()), Some(16.0));
        assert_eq!(edges.left.as_ref().and_then(|l| l.px_value()), Some(20.0));

        // Longhand still wins over the shorthand base.
        let style = json!({ "padding": "var(--badge-padding)", "paddingLeft": 30 })
            .as_object()
            .unwrap()
            .clone();
        let edges =
            authored_box_edges(&style, &tokens, "padding").expect("3-value shorthand should parse");
        assert_eq!(edges.top.as_ref().and_then(|l| l.px_value()), Some(2.0));
        assert_eq!(edges.right.as_ref().and_then(|l| l.px_value()), Some(8.0));
        assert_eq!(edges.bottom.as_ref().and_then(|l| l.px_value()), Some(4.0));
        assert_eq!(edges.left.as_ref().and_then(|l| l.px_value()), Some(30.0));
    }

    #[test]
    fn color_value_salvages_color_from_border_shorthand() {
        let tokens = json!({ "--card-border": "1px solid #8c929a" })
            .as_object()
            .unwrap()
            .clone();
        let value = Value::String("var(--card-border)".to_string());
        assert_eq!(color_value(Some(&value), &tokens), Some(0xff8c929a));
        assert_eq!(
            color_value(
                Some(&Value::String("2px dashed".to_string())),
                &JsonMap::new()
            ),
            None
        );
    }

    #[test]
    fn authored_border_style_reads_longhands_then_shorthand_carriers() {
        // Longhand wins over the shorthand carrier.
        let style = json!({ "borderStyle": "dotted", "border": "1px dashed #ccc" })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            authored_border_style(&style, &JsonMap::new()),
            Some(AuthoredBorderStyle::Dotted)
        );

        // Per-side longhand (parse-time `border-left:` expansion).
        let style = json!({ "borderLeftStyle": "dashed" })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            authored_border_style(&style, &JsonMap::new()),
            Some(AuthoredBorderStyle::Dashed)
        );

        // Token-resolved shorthand carrier.
        let tokens = json!({ "--dashed-border": "1px dashed #223344" })
            .as_object()
            .unwrap()
            .clone();
        let style = json!({ "border": "var(--dashed-border)" })
            .as_object()
            .unwrap()
            .clone();
        begin_style_drop_collection();
        assert_eq!(
            authored_border_style(&style, &tokens),
            Some(AuthoredBorderStyle::Dashed)
        );
        let report = take_style_drops();
        assert!(
            report.drops.is_empty(),
            "dashed renders natively, no typed drop: {report:?}"
        );

        // Suppressed and absent styles contribute nothing.
        let style = json!({ "border": "none" }).as_object().unwrap().clone();
        assert_eq!(authored_border_style(&style, &JsonMap::new()), None);
        let style = json!({ "borderColor": "#fff" })
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(authored_border_style(&style, &JsonMap::new()), None);
    }

    #[test]
    fn undrawable_border_style_longhand_records_typed_drop() {
        let style = json!({ "borderStyle": "double", "borderWidth": 2, "borderColor": "#223344" })
            .as_object()
            .unwrap()
            .clone();
        begin_style_drop_collection();
        assert_eq!(authored_border_style(&style, &JsonMap::new()), None);
        let report = take_style_drops();
        let drop = drop_for(&report, "borderStyle");
        assert_eq!(drop.reason, StyleDropReason::UnsupportedValue);
    }

    #[test]
    fn border_style_dash_pattern_scales_with_stroke_width() {
        assert_eq!(
            border_style_dash_pattern(AuthoredBorderStyle::Solid, 2.0),
            None
        );
        // Thin dashed borders (< 3px) target Chromium's 3w dash / 2w gap.
        assert_eq!(
            border_style_dash_pattern(AuthoredBorderStyle::Dashed, 2.0),
            Some((6.0, 4.0))
        );
        // Wide dashed borders (>= 3px) target 2w dash / w gap.
        assert_eq!(
            border_style_dash_pattern(AuthoredBorderStyle::Dashed, 4.0),
            Some((8.0, 4.0))
        );
        assert_eq!(
            border_style_dash_pattern(AuthoredBorderStyle::Dotted, 2.0),
            Some((DOTTED_BORDER_DASH_EPSILON, 4.0 - DOTTED_BORDER_DASH_EPSILON))
        );
        // Degenerate widths fall back to a 1px-derived pattern.
        assert_eq!(
            border_style_dash_pattern(AuthoredBorderStyle::Dashed, 0.0),
            Some((3.0, 2.0))
        );
    }

    /// ON intervals along one side of the path, reconstructed from a
    /// closed-path run sequence produced by [`fitted_border_dash_runs`].
    /// `side_start` is the path position of the side's start corner;
    /// intervals are reported in side coordinates (corner at 0), which for
    /// the border-box stroke path equal CSS border-box coordinates.
    fn side_on_intervals(runs: &[f32], side_start: f32, side_length: f32) -> Vec<(f32, f32)> {
        let perimeter: f32 = runs.iter().sum();
        let mut intervals: Vec<(f32, f32)> = Vec::new();
        // The wrap-split corner dash straddles path position 0: walk the
        // sequence twice, once shifted a full revolution back, so the run
        // that ends the sequence lands just before the first side.
        for revolution in [-1.0f32, 0.0] {
            let mut cursor = revolution * perimeter;
            for (index, run) in runs.iter().enumerate() {
                let start = cursor;
                let end = cursor + run;
                cursor = end;
                if index % 2 != 0 {
                    continue;
                }
                let s = start - side_start;
                let e = end - side_start;
                if e <= 0.0 || s >= side_length {
                    continue;
                }
                // Merge abutting runs (the wrap splits the top-left corner
                // dash into a trailing and a leading run).
                if let Some(last) = intervals.last_mut() {
                    if (s - last.1).abs() < 1e-3 {
                        last.1 = e;
                        continue;
                    }
                }
                intervals.push((s, e));
            }
        }
        intervals
    }

    /// The fitted runs reproduce Chromium's measured border dash geometry
    /// (headless Chromium 2x probes, 2026-07-13): dash length fixed per
    /// width tier, gaps stretched per side, full dash on every corner.
    #[test]
    fn fitted_border_dash_runs_match_measured_chromium_geometry() {
        // 96x64 w=4 dashed (d=8, g0=4): top side has 8 dashes of 8px,
        // fitted gap (96 - 64) / 7 ≈ 4.571; left side 6 dashes, gap 3.2.
        let runs =
            fitted_border_dash_runs(8.0, 4.0, 96.0, 64.0, [0.0; 4], 0.0).expect("dashed runs");
        let perimeter: f32 = runs.iter().sum();
        assert!(
            (perimeter - 2.0 * (96.0 + 64.0)).abs() < 1e-3,
            "runs must sum to the path perimeter, got {perimeter}"
        );
        // Top side: first dash covers [0, 8] (merged with the left side's
        // last dash across the wrap); interiors at multiples of ~12.571.
        let top = side_on_intervals(&runs, 0.0, 96.0);
        let first = top.first().expect("top intervals");
        assert!(
            first.0 <= 1e-3 && (first.1 - 8.0).abs() < 1e-2,
            "corner dash {first:?}"
        );
        let second = top.get(1).expect("second dash");
        assert!(
            (second.0 - 12.571).abs() < 0.02 && (second.1 - 20.571).abs() < 0.02,
            "second dash {second:?}"
        );
        assert_eq!(top.len(), 8, "top dashes {top:?}");
        let left = side_on_intervals(&runs, 96.0 + 64.0 + 96.0, 64.0);
        assert_eq!(left.len(), 6, "left dashes {left:?}");

        // w=2 dashed (thin tier, d=6, g0=4): a 343px side fits 35 dashes
        // with gap (343 - 210) / 34 ≈ 3.912 — the e2e matrix card
        // measurement.
        let runs =
            fitted_border_dash_runs(6.0, 4.0, 343.0, 48.0, [0.0; 4], 0.0).expect("thin runs");
        let top = side_on_intervals(&runs, 0.0, 343.0);
        assert_eq!(top.len(), 35, "thin top dashes");

        // Dotted w=4 on 96x64 (d=g0=4): 13 dots on the 96 side, 9 dots on
        // the 64 side (round-half-away at the 12.5 / 8.5 fit points).
        let runs =
            fitted_border_dash_runs(4.0, 4.0, 96.0, 64.0, [0.0; 4], 0.0).expect("dotted runs");
        let top = side_on_intervals(&runs, 0.0, 96.0);
        assert_eq!(top.len(), 13, "dotted top dots {top:?}");
        let left = side_on_intervals(&runs, 96.0 + 64.0 + 96.0, 64.0);
        assert_eq!(left.len(), 9, "dotted left dots {left:?}");

        // Dotted w=6 on 96x64 (d=g0=6): 9 dots on the 96 side, gap 5.25.
        let runs = fitted_border_dash_runs(6.0, 6.0, 96.0, 64.0, [0.0; 4], 0.0).expect("w6 dotted");
        let top = side_on_intervals(&runs, 0.0, 96.0);
        assert_eq!(top.len(), 9, "w6 dotted top dots {top:?}");
    }

    #[test]
    fn fitted_subpixel_dots_are_centered_on_each_centerline_corner() {
        let d = DOTTED_BORDER_DASH_EPSILON;
        let runs = fitted_border_dash_runs(d, 8.0 - d, 92.0, 60.0, [0.0; 4], 2.0)
            .expect("centered dotted runs");
        assert_eq!(runs.len(), 80);
        assert_eq!(runs[0], d);
        assert_eq!(runs.len() % 2, 0);
        assert!(runs.iter().step_by(2).all(|run| *run == d));
        assert!((runs.iter().sum::<f32>() - 304.0).abs() < 1e-3);
        assert!((runs[1] - (92.0 / 12.0 - d)).abs() < 1e-5);
        assert!((runs[25] - (60.0 / 8.0 - d)).abs() < 1e-5);
    }

    /// A centerline-inset stroke path (dims - w, overhang w/2) produces
    /// the same border-box dash positions as the border-box path itself:
    /// the fit runs in border-box lengths either way.
    #[test]
    fn fitted_border_dash_runs_centerline_path_matches_border_box_path() {
        let w = 4.0f32;
        let box_runs =
            fitted_border_dash_runs(8.0, 4.0, 96.0, 64.0, [0.0; 4], 0.0).expect("box runs");
        let center_runs = fitted_border_dash_runs(8.0, 4.0, 96.0 - w, 64.0 - w, [0.0; 4], w / 2.0)
            .expect("centerline runs");
        assert_eq!(box_runs.len(), center_runs.len());
        let box_top = side_on_intervals(&box_runs, 0.0, 96.0);
        // Centerline side coordinates sit w/2 inside the border box.
        let center_top: Vec<(f32, f32)> = side_on_intervals(&center_runs, 0.0, 96.0 - w)
            .into_iter()
            .map(|(start, end)| (start + w / 2.0, end + w / 2.0))
            .collect();
        assert_eq!(box_top.len(), center_top.len());
        // Interior dashes coincide exactly in border-box space.
        let interior = box_top.len() - 2;
        for (a, b) in box_top.iter().zip(center_top.iter()).skip(1).take(interior) {
            assert!(
                (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3,
                "interior dash mismatch {a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn fitted_border_dash_runs_degenerate_inputs() {
        // A box too small to fit two dashes on any side renders solid.
        assert_eq!(
            fitted_border_dash_runs(8.0, 4.0, 10.0, 10.0, [0.0; 4], 0.0),
            None
        );
        assert_eq!(
            fitted_border_dash_runs(8.0, 4.0, 0.0, 64.0, [0.0; 4], 0.0),
            None
        );
        assert_eq!(
            fitted_border_dash_runs(0.0, 4.0, 96.0, 64.0, [0.0; 4], 0.0),
            None
        );
        // Tall skinny box: the short sides go solid and merge into the
        // corner dashes; the long sides still dash; the sequence sums to
        // the perimeter.
        let runs =
            fitted_border_dash_runs(8.0, 4.0, 14.0, 200.0, [0.0; 4], 0.0).expect("skinny runs");
        let perimeter: f32 = runs.iter().sum();
        assert!((perimeter - 2.0 * (14.0 + 200.0)).abs() < 1e-3);
        assert!(runs.len() >= 3);
        // Alternation invariant: no zero/negative runs.
        assert!(runs.iter().all(|run| *run > 0.0), "runs {runs:?}");

        // Rounded corners absorb their arcs into the corner dash: runs sum
        // to the rounded path perimeter.
        let runs =
            fitted_border_dash_runs(8.0, 4.0, 96.0, 64.0, [10.0; 4], 0.0).expect("rounded runs");
        let perimeter: f32 = runs.iter().sum();
        let expected = 2.0 * (96.0 + 64.0) - 8.0 * 10.0 + 4.0 * 10.0 * std::f32::consts::FRAC_PI_2;
        assert!(
            (perimeter - expected).abs() < 1e-2,
            "rounded perimeter {perimeter} vs {expected}"
        );
    }

    #[test]
    fn resolves_legacy_color_token_aliases() {
        let tokens = json!({ "--primary": "#ff00aa" })
            .as_object()
            .unwrap()
            .clone();
        let value = Value::String("var(--color-primary)".to_string());

        assert_eq!(color_value(Some(&value), &tokens), Some(0xffff00aa));
    }

    #[test]
    fn parses_css_alpha_hex_as_rgba_to_argb() {
        assert_eq!(parse_hex_color("#33669980"), Some(0x80336699));
        assert_eq!(parse_hex_color("#3698"), Some(0x88336699));
    }

    #[test]
    fn preserves_numeric_argb_exactly() {
        assert_eq!(color_value(Some(&json!(0)), &JsonMap::new()), Some(0));
        assert_eq!(
            color_value(Some(&json!(0x80336699_u32)), &JsonMap::new()),
            Some(0x80336699)
        );
    }

    fn drop_for<'a>(report: &'a StyleDropReport, property: &str) -> &'a StyleDrop {
        report
            .drops
            .iter()
            .find(|drop| drop.property.as_deref() == Some(property))
            .unwrap_or_else(|| panic!("expected a style drop for {property}: {report:?}"))
    }

    #[test]
    fn unresolved_var_records_style_drop() {
        let style = json!({ "fontSize": "var(--missing-token)" })
            .as_object()
            .unwrap()
            .clone();

        begin_style_drop_collection();
        assert_eq!(number_field(&style, &JsonMap::new(), "fontSize"), None);
        let report = take_style_drops();

        assert_eq!(report.total, 1);
        let drop = drop_for(&report, "fontSize");
        assert_eq!(drop.reason, StyleDropReason::UnresolvedVariable);
        assert_eq!(drop.raw_value, "var(--missing-token)");
    }

    // Viewport units are supported length forms (mapped to percent); units
    // the renderer still lacks (rem, em, …) keep recording drops.
    #[test]
    fn unsupported_length_unit_records_drop_but_viewport_units_resolve() {
        let style = json!({ "minHeight": "100vh", "width": "2.5rem" })
            .as_object()
            .unwrap()
            .clone();

        begin_style_drop_collection();
        let min_height = authored_length_field(&style, &JsonMap::new(), "minHeight")
            .expect("viewport-unit min height should resolve");
        assert!(min_height.is_percent());
        assert_eq!(min_height.value, Some(100.0));
        assert_eq!(
            authored_length_field(&style, &JsonMap::new(), "width"),
            None
        );
        let report = take_style_drops();

        assert_eq!(report.total, 1);
        let drop = drop_for(&report, "width");
        assert_eq!(drop.reason, StyleDropReason::UnsupportedUnit);
        assert_eq!(drop.raw_value, "2.5rem");
    }

    #[test]
    fn placeholder_token_value_records_placeholder_drop() {
        let tokens = json!({ "--component-plan-card-padding": "{spacing.lg} {spacing.md}" })
            .as_object()
            .unwrap()
            .clone();
        let style = json!({ "padding": "var(--component-plan-card-padding)" })
            .as_object()
            .unwrap()
            .clone();

        begin_style_drop_collection();
        assert_eq!(authored_box_edges(&style, &tokens, "padding"), None);
        let report = take_style_drops();

        assert!(report.total >= 1);
        let drop = drop_for(&report, "padding");
        assert_eq!(drop.reason, StyleDropReason::PlaceholderSyntax);
        assert_eq!(drop.raw_value, "var(--component-plan-card-padding)");
        assert_eq!(
            drop.resolved_value.as_deref(),
            Some("{spacing.lg} {spacing.md}")
        );
    }

    #[test]
    fn supported_box_shorthand_records_no_drops() {
        let tokens = json!({ "--card-padding": "24px 16px" })
            .as_object()
            .unwrap()
            .clone();
        let style = json!({ "padding": "var(--card-padding)" })
            .as_object()
            .unwrap()
            .clone();

        begin_style_drop_collection();
        let edges = authored_box_edges(&style, &tokens, "padding").unwrap();
        let report = take_style_drops();

        assert_eq!(edges.top.unwrap().px_value(), Some(24.0));
        assert_eq!(edges.right.unwrap().px_value(), Some(16.0));
        assert!(
            report.is_empty(),
            "supported shorthand should not drop: {report:?}"
        );
    }

    #[test]
    fn broken_box_shorthand_records_drop_for_property() {
        let style = json!({ "padding": "12px oops" })
            .as_object()
            .unwrap()
            .clone();

        begin_style_drop_collection();
        assert_eq!(authored_box_edges(&style, &JsonMap::new(), "padding"), None);
        let report = take_style_drops();

        let drop = drop_for(&report, "padding");
        assert_eq!(drop.reason, StyleDropReason::MultiValue);
        assert_eq!(drop.raw_value, "12px oops");
    }

    // Locked decision #2 (specs/design-token-var-contract-spec.md): the
    // salvage still renders the color for stored documents, but the
    // compound-value-in-a-color-field mismatch is now observable.
    #[test]
    fn border_shorthand_color_salvage_renders_and_records_drop() {
        let tokens = json!({ "--component-card-border": "1px solid #8c929a" })
            .as_object()
            .unwrap()
            .clone();
        let style = json!({ "borderColor": "var(--component-card-border)" })
            .as_object()
            .unwrap()
            .clone();

        begin_style_drop_collection();
        assert_eq!(
            color_field(&style, &tokens, "borderColor"),
            Some(0xff8c929a)
        );
        let report = take_style_drops();

        let drop = drop_for(&report, "borderColor");
        assert_eq!(drop.reason, StyleDropReason::MultiValue);
        assert_eq!(drop.resolved_value.as_deref(), Some("1px solid #8c929a"));
    }

    #[test]
    fn color_shorthand_without_color_part_records_drop() {
        let style = json!({ "borderColor": "1px solid" })
            .as_object()
            .unwrap()
            .clone();

        begin_style_drop_collection();
        assert_eq!(color_field(&style, &JsonMap::new(), "borderColor"), None);
        let report = take_style_drops();

        let drop = drop_for(&report, "borderColor");
        assert_eq!(drop.reason, StyleDropReason::MultiValue);
        assert_eq!(drop.raw_value, "1px solid");
    }

    #[test]
    fn unresolved_var_in_string_field_records_passthrough_drop() {
        let style = json!({ "display": "var(--missing-display)" })
            .as_object()
            .unwrap()
            .clone();

        begin_style_drop_collection();
        // The garbage string still passes through — downstream matching just
        // ignores it — but the drop must be observable.
        assert_eq!(
            string_field(&style, &JsonMap::new(), "display").as_deref(),
            Some("var(--missing-display)")
        );
        let report = take_style_drops();

        assert_eq!(
            drop_for(&report, "display").reason,
            StyleDropReason::UnresolvedVariable
        );
    }

    #[test]
    fn supported_style_dialect_records_no_drops() {
        let tokens = json!({
            "--color-primary": "#2563eb",
            "--spacing-md": "16px",
        })
        .as_object()
        .unwrap()
        .clone();
        let style = json!({
            "width": "50%",
            "height": "auto",
            "minHeight": 96,
            "padding": "var(--spacing-md)",
            "fontSize": "18px",
            "backgroundColor": "var(--color-primary)",
            "display": "flex",
        })
        .as_object()
        .unwrap()
        .clone();

        begin_style_drop_collection();
        authored_layout_projection(&style, &tokens);
        number_field(&style, &tokens, "fontSize");
        color_field(&style, &tokens, "backgroundColor");
        string_field(&style, &tokens, "display");
        let report = take_style_drops();

        assert!(report.is_empty(), "unexpected drops: {report:?}");
    }

    #[test]
    fn authored_layout_projection_resolves_shared_layout_semantics() {
        let style = json!({
            "x": 8,
            "left": "var(--x)",
            "top": "24px",
            "width": "50%",
            "height": 96,
            "minWidth": 40,
            "maxWidth": "80%",
            "maxHeight": 120,
            "overflowY": "hidden",
            "gap": 6,
            "paddingHorizontal": 12,
            "paddingTop": "4px",
            "margin": 2,
            "borderRadius": 3,
            "borderTopLeftRadius": 9,
            "zIndex": 4,
        })
        .as_object()
        .unwrap()
        .clone();
        let tokens = json!({ "--x": "32px" }).as_object().unwrap().clone();

        let projection = authored_layout_projection(&style, &tokens);
        let transform = projection.transform.unwrap();
        assert_eq!(transform.x.unwrap().px_value(), Some(8.0));
        assert_eq!(transform.z_index, Some(4.0));

        let layout = projection.layout.unwrap();
        let width = layout.width.unwrap();
        assert!(width.is_percent());
        assert_eq!(width.value, Some(50.0));
        assert_eq!(layout.height.unwrap().px_value(), Some(96.0));
        assert_eq!(layout.clip, Some(true));

        let layout_style = projection.layout_style.unwrap();
        assert_eq!(layout_style.position_type, None);
        assert_eq!(layout_style.min_width.unwrap().px_value(), Some(40.0));
        assert!(layout_style.max_width.unwrap().is_percent());
        assert_eq!(layout_style.max_height.unwrap().px_value(), Some(120.0));
        assert_eq!(layout_style.gap_horizontal.unwrap().px_value(), Some(6.0));
        assert_eq!(layout_style.gap_vertical.unwrap().px_value(), Some(6.0));
        let padding = layout_style.padding.unwrap();
        assert_eq!(padding.top.unwrap().px_value(), Some(4.0));
        assert_eq!(padding.right.unwrap().px_value(), Some(12.0));
        assert_eq!(padding.bottom, None);
        assert_eq!(padding.left.unwrap().px_value(), Some(12.0));
        let margin = layout_style.margin.unwrap();
        assert_eq!(margin.top.unwrap().px_value(), Some(2.0));
        assert_eq!(margin.right.unwrap().px_value(), Some(2.0));
        assert_eq!(margin.bottom.unwrap().px_value(), Some(2.0));
        assert_eq!(margin.left.unwrap().px_value(), Some(2.0));
        let position = layout_style.position.unwrap();
        assert_eq!(position.left.unwrap().px_value(), Some(32.0));
        assert_eq!(position.top.unwrap().px_value(), Some(24.0));
        let corner_radius = layout_style.corner_radius.unwrap();
        assert_eq!(corner_radius.top_left.unwrap().px_value(), Some(9.0));
        assert_eq!(corner_radius.top_right.unwrap().px_value(), Some(3.0));
        assert_eq!(corner_radius.bottom_right.unwrap().px_value(), Some(3.0));
        assert_eq!(corner_radius.bottom_left.unwrap().px_value(), Some(3.0));
    }

    #[test]
    fn transform_origin_parses_keywords_and_percentages() {
        for (value, expected) in [
            ("center", Some((0.5, 0.5))),
            ("top", Some((0.5, 0.0))),
            ("right", Some((1.0, 0.5))),
            ("25%", Some((0.25, 0.5))),
            ("left top", Some((0.0, 0.0))),
            ("top left", Some((0.0, 0.0))),
            ("bottom right", Some((1.0, 1.0))),
            ("50% 0%", Some((0.5, 0.0))),
            ("150% -50%", Some((1.5, -0.5))),
            ("center bottom", Some((0.5, 1.0))),
            ("left right", None),
            ("top bottom", None),
            ("10px 0%", None),
            ("50% 50% 0", None),
            ("", None),
        ] {
            assert_eq!(parse_transform_origin(value), expected, "{value}");
        }
    }

    #[test]
    fn single_axis_css_translation_remains_a_flow_visual_transform() {
        let style = json!({ "transform": "translateY(-1px)" })
            .as_object()
            .unwrap()
            .clone();

        let projection = authored_layout_projection(&style, &JsonMap::new());

        assert_eq!(
            projection
                .transform
                .as_ref()
                .and_then(|transform| transform.y.as_ref())
                .and_then(AuthoredLayoutLength::px_value),
            Some(-1.0),
        );
        assert_eq!(
            projection
                .layout_style
                .as_ref()
                .and_then(|style| style.position_type.as_deref()),
            None,
        );
    }

    #[test]
    fn two_axis_css_translation_remains_a_flow_visual_transform_univ_3515() {
        let style = json!({ "transform": "translate(3px, -4.5px)" })
            .as_object()
            .unwrap()
            .clone();

        let projection = authored_layout_projection(&style, &JsonMap::new());
        let transform = projection.transform.as_ref().expect("translation lowers");

        assert_eq!(transform.x.as_ref().and_then(AuthoredLayoutLength::px_value), Some(3.0));
        assert_eq!(transform.y.as_ref().and_then(AuthoredLayoutLength::px_value), Some(-4.5));
        assert_eq!(
            projection
                .layout_style
                .as_ref()
                .and_then(|style| style.position_type.as_deref()),
            None,
            "a CSS translate is a paint offset, never absolute placement",
        );
        for rejected in ["translate(3px)", "translate(1px, 2px, 3px)", "translate(calc(1px), 2px)"] {
            let style = json!({ "transform": rejected }).as_object().unwrap().clone();
            assert!(
                authored_layout_projection(&style, &JsonMap::new())
                    .transform
                    .and_then(|transform| transform.x)
                    .is_none(),
                "{rejected} is not the canonical two-axis form",
            );
        }
    }

    #[test]
    fn canvas_coordinates_without_flow_semantics_are_absolute() {
        let style = json!({
            "x": 24,
            "y": 32,
            "width": 342,
            "height": 180,
        })
        .as_object()
        .unwrap()
        .clone();

        let projection = authored_layout_projection(&style, &JsonMap::new());

        assert_eq!(
            projection
                .layout_style
                .as_ref()
                .and_then(|style| style.position_type.as_deref()),
            Some("absolute"),
        );
    }
}

pub mod env_schema;
pub mod screen_schema;
