//! Declared unit semantics per style field — the P1 contract table of the
//! unit-conversion overhaul (specs/unit-conversion-overhaul-spec.md).
//!
//! The table is data: every numeric style field the renderer consumes is
//! listed with the parser family that resolves it and the units that family
//! admits. `resolve_field_px` is the single entry point that routes a raw
//! authored value through the right delegate; the conformance matrix
//! (`unit-conversion-matrix.json`) drives every row of the table through it
//! so contract drift fails tests instead of shipping as silently-dropped
//! styling. The strict boundary is locked policy: em/rem are NEVER resolved
//! here — they are authored-side (TS lowering) responsibilities and any that
//! reach the engine record a style drop and fall back to the field default.

use serde_json::{Map, Value};

use crate::style_drops::{record_style_drop, with_style_drop_property};
use crate::{authored_length_value, line_height_px_field, number_field};

type JsonMap = Map<String, Value>;

/// Which parser family resolves a field, i.e. which unit grammar it admits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldUnitKind {
    /// `fontSize`: number/px, or percent of the inherited CSS font size.
    FontSize,
    /// Plain number or `"Npx"` (after token resolution). fontSize,
    /// letterSpacing, border widths, and unit-bearing scalars.
    NumberPx,
    /// Border radii: number/px or percent of the view's own box. This parser
    /// retains percentages; document lowering supplies the final box basis.
    Radius,
    /// Dimensionless number (opacity, zIndex, flexGrow, rotation, scale).
    /// Same parser as NumberPx; declared separately because a `px` suffix
    /// here is authored noise, not a unit.
    Scalar,
    /// Full length grammar: px, `%` (parent-relative), `vh`/`vw`
    /// (percent-of-parent approximation), `auto`.
    Length,
    /// Length grammar, but the renderer can only apply px: `%` records a
    /// style drop instead of being silently discarded (survey hole #4).
    TranslatePx,
    /// lineHeight: unitless below `LINE_HEIGHT_MULTIPLIER_LIMIT` is a
    /// multiplier of the resolved font size, `"N%"` is a percentage of it,
    /// unitless at/above the limit and `"Npx"` are absolute px.
    LineHeight,
}

#[derive(Clone, Copy, Debug)]
pub struct FieldUnitSpec {
    pub field: &'static str,
    pub kind: FieldUnitKind,
}

/// The declared contract: every field the scene compiler and editor engine
/// treat as numeric, with its unit grammar. Keep in sync with the spec's
/// field table; the conformance matrix asserts behavior for each kind.
pub const FIELD_UNIT_SPECS: &[FieldUnitSpec] = &[
    FieldUnitSpec {
        field: "fontSize",
        kind: FieldUnitKind::FontSize,
    },
    FieldUnitSpec {
        field: "letterSpacing",
        kind: FieldUnitKind::NumberPx,
    },
    FieldUnitSpec {
        field: "lineHeight",
        kind: FieldUnitKind::LineHeight,
    },
    FieldUnitSpec {
        field: "gap",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "rowGap",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "columnGap",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "padding",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "paddingTop",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "paddingRight",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "paddingBottom",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "paddingLeft",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "margin",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "marginTop",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "marginRight",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "marginBottom",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "marginLeft",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "width",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "height",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "minWidth",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "minHeight",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "maxWidth",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "maxHeight",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "top",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "right",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "bottom",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "left",
        kind: FieldUnitKind::Length,
    },
    FieldUnitSpec {
        field: "x",
        kind: FieldUnitKind::TranslatePx,
    },
    FieldUnitSpec {
        field: "y",
        kind: FieldUnitKind::TranslatePx,
    },
    FieldUnitSpec {
        field: "borderRadius",
        kind: FieldUnitKind::Radius,
    },
    FieldUnitSpec {
        field: "borderTopLeftRadius",
        kind: FieldUnitKind::Radius,
    },
    FieldUnitSpec {
        field: "borderTopRightRadius",
        kind: FieldUnitKind::Radius,
    },
    FieldUnitSpec {
        field: "borderBottomLeftRadius",
        kind: FieldUnitKind::Radius,
    },
    FieldUnitSpec {
        field: "borderBottomRightRadius",
        kind: FieldUnitKind::Radius,
    },
    FieldUnitSpec {
        field: "borderWidth",
        kind: FieldUnitKind::NumberPx,
    },
    FieldUnitSpec {
        field: "opacity",
        kind: FieldUnitKind::Scalar,
    },
    FieldUnitSpec {
        field: "zIndex",
        kind: FieldUnitKind::Scalar,
    },
    FieldUnitSpec {
        field: "rotation",
        kind: FieldUnitKind::Scalar,
    },
    FieldUnitSpec {
        field: "scaleX",
        kind: FieldUnitKind::Scalar,
    },
    FieldUnitSpec {
        field: "scaleY",
        kind: FieldUnitKind::Scalar,
    },
    FieldUnitSpec {
        field: "flexGrow",
        kind: FieldUnitKind::Scalar,
    },
];

pub fn field_unit_spec(field: &str) -> Option<&'static FieldUnitSpec> {
    FIELD_UNIT_SPECS.iter().find(|spec| spec.field == field)
}

/// The resolved value of a numeric style field under the declared contract.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResolvedFieldValue {
    Px(f32),
    Percent(f32),
    Auto,
    /// The value violated the field's grammar; a style drop was recorded and
    /// the consumer applies its field default.
    Dropped,
}

/// Resolve one field of an authored style map to scene units under the
/// declared contract. `style` must contain the field (and `fontSize` when
/// resolving `lineHeight`, since the multiplier basis is the node's own
/// resolved font size).
pub fn resolve_field_px(
    spec: &FieldUnitSpec,
    style: &JsonMap,
    design_tokens: &JsonMap,
) -> ResolvedFieldValue {
    match spec.kind {
        FieldUnitKind::FontSize => {
            match crate::font_size_px_field(style, design_tokens, crate::DEFAULT_FONT_SIZE_PX) {
                Some(value) => ResolvedFieldValue::Px(value),
                None => ResolvedFieldValue::Dropped,
            }
        }
        FieldUnitKind::NumberPx | FieldUnitKind::Scalar => {
            match number_field(style, design_tokens, spec.field) {
                Some(value) => ResolvedFieldValue::Px(value),
                None => ResolvedFieldValue::Dropped,
            }
        }
        FieldUnitKind::Radius => {
            match with_style_drop_property(spec.field, || {
                authored_length_value(style.get(spec.field), design_tokens)
            }) {
                Some(length) => match (length.unit.as_deref(), length.value) {
                    (Some("percent"), Some(value)) if value >= 0.0 => {
                        ResolvedFieldValue::Percent(value)
                    }
                    (Some("px") | None, Some(value)) if value >= 0.0 => {
                        ResolvedFieldValue::Px(value)
                    }
                    _ => ResolvedFieldValue::Dropped,
                },
                None => ResolvedFieldValue::Dropped,
            }
        }
        FieldUnitKind::LineHeight => match line_height_px_field(style, design_tokens) {
            Some(value) => ResolvedFieldValue::Px(value),
            None => ResolvedFieldValue::Dropped,
        },
        FieldUnitKind::Length => {
            match with_style_drop_property(spec.field, || {
                authored_length_value(style.get(spec.field), design_tokens)
            }) {
                Some(length) => match (length.unit.as_deref(), length.value) {
                    (Some("percent"), Some(value)) => ResolvedFieldValue::Percent(value),
                    (Some("auto"), _) => ResolvedFieldValue::Auto,
                    (_, Some(value)) => ResolvedFieldValue::Px(value),
                    _ => ResolvedFieldValue::Dropped,
                },
                None => ResolvedFieldValue::Dropped,
            }
        }
        FieldUnitKind::TranslatePx => {
            match with_style_drop_property(spec.field, || {
                authored_length_value(style.get(spec.field), design_tokens)
            }) {
                Some(length) => match (length.unit.as_deref(), length.value) {
                    (Some("percent"), _) | (Some("auto"), _) => {
                        // The renderer can only translate by px. This used
                        // to be discarded silently (`px_value()` returning
                        // None); the contract records it (survey hole #4).
                        if let Some(original) = style.get(spec.field) {
                            with_style_drop_property(spec.field, || {
                                record_style_drop(original, original);
                            });
                        }
                        ResolvedFieldValue::Dropped
                    }
                    (_, Some(value)) => ResolvedFieldValue::Px(value),
                    _ => ResolvedFieldValue::Dropped,
                },
                None => ResolvedFieldValue::Dropped,
            }
        }
    }
}
