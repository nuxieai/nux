//! Style-drop diagnostics.
//!
//! Style resolution historically collapsed unresolvable values to `None`
//! silently — the px-suffixed-token regression and the `{token}` placeholder
//! leak both shipped because nothing observed the drop. This module gives the
//! resolvers a compose-scoped collector so every dropped (or garbage
//! passthrough) style value is recorded as `{node, property, raw_value,
//! reason}` and can be asserted on by test gates.
//!
//! Collection is opt-in per scope (`begin_style_drop_collection` /
//! `take_style_drops`); while inactive, recording is a cheap thread-local
//! flag check. Both consumers (editor engine wasm, publish compiler) are
//! single-threaded, and the thread-local keeps per-thread scopes independent
//! if that ever changes.

use std::cell::RefCell;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Unique (node, property, rawValue, reason) samples kept per scope; further
/// drops only increment totals so a pathological document can't balloon
/// memory.
const MAX_UNIQUE_STYLE_DROPS: usize = 64;
/// Raw values are authored data; clamp what we retain per sample.
const MAX_RAW_VALUE_LEN: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StyleDropReason {
    /// A `var(--…)` reference that resolved to no design token (and had no
    /// usable fallback).
    UnresolvedVariable,
    /// Un-interpolated `{collection.token}` placeholder syntax leaked into
    /// the value.
    PlaceholderSyntax,
    /// A single value with a unit the renderer does not support (vh, vw,
    /// rem, …).
    UnsupportedUnit,
    /// A multi-value string (e.g. `"12px 16px"`, `"1px solid #fff"`) in a
    /// scalar field.
    MultiValue,
    /// Anything else the resolver could not parse.
    UnsupportedValue,
}

impl StyleDropReason {
    pub fn as_str(self) -> &'static str {
        match self {
            StyleDropReason::UnresolvedVariable => "unresolved-variable",
            StyleDropReason::PlaceholderSyntax => "placeholder-syntax",
            StyleDropReason::UnsupportedUnit => "unsupported-unit",
            StyleDropReason::MultiValue => "multi-value",
            StyleDropReason::UnsupportedValue => "unsupported-value",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleDrop {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
    pub raw_value: String,
    /// The post-token-resolution value when it differs from `raw_value`
    /// (e.g. the token text a `var(--…)` reference resolved to).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_value: Option<String>,
    pub reason: StyleDropReason,
    pub count: u32,
}

impl StyleDrop {
    pub fn message(&self) -> String {
        let property = self.property.as_deref().unwrap_or("<style value>");
        let mut message = format!(
            "style value dropped: {property}: {:?} ({})",
            self.raw_value,
            self.reason.as_str()
        );
        if let Some(resolved) = &self.resolved_value {
            message.push_str(&format!(" [resolved to {resolved:?}]"));
        }
        if let Some(node) = &self.node {
            message.push_str(&format!(" on {node}"));
        }
        if self.count > 1 {
            message.push_str(&format!(" (x{})", self.count));
        }
        message
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleDropReport {
    /// Total drops observed, including occurrences beyond the retained
    /// unique samples.
    pub total: u32,
    pub drops: Vec<StyleDrop>,
}

impl StyleDropReport {
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    pub fn merge(&mut self, other: StyleDropReport) {
        self.total += other.total;
        for drop in other.drops {
            merge_drop(&mut self.drops, drop);
        }
    }
}

fn merge_drop(drops: &mut Vec<StyleDrop>, drop: StyleDrop) {
    if let Some(existing) = drops.iter_mut().find(|existing| {
        existing.node == drop.node
            && existing.property == drop.property
            && existing.raw_value == drop.raw_value
            && existing.reason == drop.reason
    }) {
        existing.count += drop.count;
    } else if drops.len() < MAX_UNIQUE_STYLE_DROPS {
        drops.push(drop);
    }
}

#[derive(Default)]
struct CollectorState {
    active: bool,
    report: StyleDropReport,
    node: Option<String>,
    property: Option<String>,
}

thread_local! {
    static COLLECTOR: RefCell<CollectorState> = RefCell::new(CollectorState::default());
}

/// Start (or reset) style-drop collection for the current scope. Pair with
/// [`take_style_drops`].
pub fn begin_style_drop_collection() {
    COLLECTOR.with(|collector| {
        let mut state = collector.borrow_mut();
        state.active = true;
        state.report = StyleDropReport::default();
    });
}

/// Stop collecting and return everything recorded since
/// [`begin_style_drop_collection`].
pub fn take_style_drops() -> StyleDropReport {
    COLLECTOR.with(|collector| {
        let mut state = collector.borrow_mut();
        state.active = false;
        std::mem::take(&mut state.report)
    })
}

pub fn style_drop_collection_active() -> bool {
    COLLECTOR.with(|collector| collector.borrow().active)
}

/// Label drops recorded inside `f` with the node (view id/path) being
/// resolved. Intended for the compose loop that walks authored nodes.
pub fn with_style_drop_node<T>(node: &str, f: impl FnOnce() -> T) -> T {
    let previous = COLLECTOR.with(|collector| {
        let mut state = collector.borrow_mut();
        if !state.active {
            None
        } else {
            std::mem::replace(&mut state.node, Some(node.to_string()))
        }
    });
    let result = f();
    COLLECTOR.with(|collector| {
        let mut state = collector.borrow_mut();
        if state.active {
            state.node = previous;
        }
    });
    result
}

/// Label drops recorded inside `f` with the style property being resolved.
/// The `*_field` resolvers apply this automatically.
pub fn with_style_drop_property<T>(property: &str, f: impl FnOnce() -> T) -> T {
    let previous = COLLECTOR.with(|collector| {
        let mut state = collector.borrow_mut();
        if !state.active {
            None
        } else {
            std::mem::replace(&mut state.property, Some(property.to_string()))
        }
    });
    let result = f();
    COLLECTOR.with(|collector| {
        let mut state = collector.borrow_mut();
        if state.active {
            state.property = previous;
        }
    });
    result
}

/// Suppress drop recording inside `f`. For call sites that *probe* a value
/// speculatively (e.g. testing whether a box-shadow token is a length before
/// treating it as a color part), where a parse failure is expected control
/// flow rather than a dropped style value.
pub fn with_style_drop_recording_suppressed<T>(f: impl FnOnce() -> T) -> T {
    let was_active = COLLECTOR.with(|collector| {
        let mut state = collector.borrow_mut();
        std::mem::replace(&mut state.active, false)
    });
    let result = f();
    COLLECTOR.with(|collector| {
        collector.borrow_mut().active = was_active;
    });
    result
}

fn clamp_raw(value: &str) -> String {
    if value.len() <= MAX_RAW_VALUE_LEN {
        return value.to_string();
    }
    let mut end = MAX_RAW_VALUE_LEN;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

fn value_display(value: &Value) -> String {
    match value {
        Value::String(text) => clamp_raw(text),
        other => clamp_raw(&other.to_string()),
    }
}

/// Classify why a resolved style value failed to parse. Order matters:
/// unresolved `var()` and placeholder syntax are more specific than the
/// whitespace-based multi-value check.
fn classify_drop(resolved: &Value) -> StyleDropReason {
    let Some(raw) = resolved.as_str() else {
        return StyleDropReason::UnsupportedValue;
    };
    let trimmed = raw.trim();
    if trimmed.contains("var(") {
        return StyleDropReason::UnresolvedVariable;
    }
    if trimmed.contains('{') || trimmed.contains('}') {
        return StyleDropReason::PlaceholderSyntax;
    }
    if trimmed.split_whitespace().nth(1).is_some() {
        return StyleDropReason::MultiValue;
    }
    if has_recognizable_unit(trimmed) {
        return StyleDropReason::UnsupportedUnit;
    }
    StyleDropReason::UnsupportedValue
}

/// True when the value is `<number><alpha-or-%>` — a well-formed CSS length
/// whose unit the resolver rejected (the supported forms already parsed
/// before classification runs).
fn has_recognizable_unit(value: &str) -> bool {
    let Some(index) = value.find(|char_: char| char_.is_ascii_alphabetic() || char_ == '%') else {
        return false;
    };
    if index == 0 {
        return false;
    }
    let (number, unit) = value.split_at(index);
    !unit.is_empty()
        && unit
            .chars()
            .all(|char_| char_.is_ascii_alphanumeric() || char_ == '%')
        && number.trim().parse::<f64>().is_ok()
}

/// Consumer-side recording for parsers that live outside the shared readers
/// (the engine's boxShadow string parser). Same classification and dedup as
/// the internal sink; scope the property with [`with_style_drop_property`].
pub fn record_consumer_style_drop(original: &Value, resolved: &Value) {
    record_style_drop(original, resolved);
}

/// Record that a style value present in the authored document could not be
/// resolved. `original` is the authored value, `resolved` the value after
/// design-token resolution (may be the same object).
pub(crate) fn record_style_drop(original: &Value, resolved: &Value) {
    record_style_drop_with_reason(original, resolved, classify_drop(resolved));
}

/// Record a drop whose parser knows a more specific semantic reason than the
/// generic value-shape classifier can infer.
pub(crate) fn record_style_drop_with_reason(
    original: &Value,
    resolved: &Value,
    reason: StyleDropReason,
) {
    if original.is_null() {
        return;
    }
    COLLECTOR.with(|collector| {
        let mut state = collector.borrow_mut();
        if !state.active {
            return;
        }
        state.report.total += 1;
        let raw_value = value_display(original);
        let resolved_value = if resolved == original {
            None
        } else {
            Some(value_display(resolved))
        };
        let drop = StyleDrop {
            node: state.node.clone(),
            property: state.property.clone(),
            raw_value,
            resolved_value,
            reason,
            count: 1,
        };
        merge_drop(&mut state.report.drops, drop);
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn classifies_reasons() {
        assert_eq!(
            classify_drop(&json!("var(--missing)")),
            StyleDropReason::UnresolvedVariable
        );
        assert_eq!(
            classify_drop(&json!("{spacing.lg} {spacing.md}")),
            StyleDropReason::PlaceholderSyntax
        );
        assert_eq!(
            classify_drop(&json!("12px 16px")),
            StyleDropReason::MultiValue
        );
        assert_eq!(
            classify_drop(&json!("100vh")),
            StyleDropReason::UnsupportedUnit
        );
        assert_eq!(
            classify_drop(&json!("2.5rem")),
            StyleDropReason::UnsupportedUnit
        );
        assert_eq!(
            classify_drop(&json!("auto")),
            StyleDropReason::UnsupportedValue
        );
        assert_eq!(
            classify_drop(&json!(true)),
            StyleDropReason::UnsupportedValue
        );
    }

    #[test]
    fn recording_is_inert_without_active_collection() {
        record_style_drop(&json!("100vh"), &json!("100vh"));
        begin_style_drop_collection();
        let report = take_style_drops();
        assert!(report.is_empty());
    }

    #[test]
    fn dedupes_and_counts_repeat_drops() {
        begin_style_drop_collection();
        for _ in 0..3 {
            record_style_drop(&json!("100vh"), &json!("100vh"));
        }
        let report = take_style_drops();
        assert_eq!(report.total, 3);
        assert_eq!(report.drops.len(), 1);
        assert_eq!(report.drops[0].count, 3);
        assert_eq!(report.drops[0].reason, StyleDropReason::UnsupportedUnit);
    }

    #[test]
    fn caps_unique_samples_but_keeps_total() {
        begin_style_drop_collection();
        for index in 0..(MAX_UNIQUE_STYLE_DROPS + 8) {
            let value = json!(format!("{index}vh"));
            record_style_drop(&value, &value);
        }
        let report = take_style_drops();
        assert_eq!(report.total, (MAX_UNIQUE_STYLE_DROPS + 8) as u32);
        assert_eq!(report.drops.len(), MAX_UNIQUE_STYLE_DROPS);
    }

    #[test]
    fn suppression_scope_skips_recording() {
        begin_style_drop_collection();
        with_style_drop_recording_suppressed(|| {
            record_style_drop(&json!("100vh"), &json!("100vh"));
        });
        record_style_drop(&json!("100vh"), &json!("100vh"));
        let report = take_style_drops();
        assert_eq!(report.total, 1);
    }

    #[test]
    fn node_and_property_scopes_label_drops() {
        begin_style_drop_collection();
        with_style_drop_node("view:hero", || {
            with_style_drop_property("minHeight", || {
                record_style_drop(&json!("100vh"), &json!("100vh"));
            });
        });
        let report = take_style_drops();
        assert_eq!(report.drops[0].node.as_deref(), Some("view:hero"));
        assert_eq!(report.drops[0].property.as_deref(), Some("minHeight"));
    }

    #[test]
    fn records_resolved_value_when_token_resolution_changed_it() {
        begin_style_drop_collection();
        record_style_drop(
            &json!("var(--component-plan-card-padding)"),
            &json!("{spacing.lg} {spacing.md}"),
        );
        let report = take_style_drops();
        assert_eq!(report.drops[0].reason, StyleDropReason::PlaceholderSyntax);
        assert_eq!(
            report.drops[0].resolved_value.as_deref(),
            Some("{spacing.lg} {spacing.md}")
        );
    }
}
