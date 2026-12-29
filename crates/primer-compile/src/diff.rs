//! Per-entry semantic capability and effect diffs (`nux diff`, `/diff-primer`,
//! and Draft Review integration).
//!
//! Compares two checked Primer programs ([`Checked`]) at the level of semantic
//! entry points and transitive capabilities/effects rather than raw source text:
//!
//! - **Cosmetically invariant**: ignores whitespace, comments, declaration
//!   reordering (including named arguments and shape fields), and local
//!   parameter / `let` / `case` binder renames.
//! - **Structurally keyed**: walks every route root through component uses with
//!   bound `action` and value props substituted, keying controls by
//!   `(route, use_site_path, #id | tag[ordinal], binding_name)` so anonymous
//!   siblings and reused components (`ActionButton(press=buy)` vs
//!   `ActionButton(press=close)`) never collapse.
//! - **Exhaustive hook extraction**: inspects every checked action-bearing
//!   binding resolved by `check/view.rs`, `check/router.rs`, and
//!   `check/animator.rs` (`press`, all 4 swipe directions, `change`, `submit`,
//!   animation/transition/presentation/route-swipe/animator callbacks, all 5
//!   `video` callbacks, `canvas`/`scene3d` outbound events, desktop/host/widget
//!   `app.events`, `disabled=` control guards, and `svg` part `animationend`).
//! - **Branch-preserving & transitive**: preserves `if`/`else` polarity and
//!   `match` arm patterns alongside the effects they guard, follows transitive
//!   server `StepsDecl` bodies (`Checked::steps`), inlines derived expressions
//!   (`derive`, `fact`, pure `fn` bound by `To::Parameter`), and fingerprints
//!   persisted shape field schemas and route parent relationships.
//!
//! Pure and deterministic (`BTreeMap` / `BTreeSet` only; zero `std::fs`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use primer_plan::{OperationExpr, OperationStep};

use crate::capabilities::{CapabilityPattern, CapabilitySegment};
use crate::checked::{
    self, ActionDecl, Argument, Call, Change, Checked, ComponentId, ElementDecl, EntryField, Expr,
    ExprKind, Field, Fill, Frequency, Part, Pattern, Press, Read, Request, RouterCall, Schedule,
    Shown, Step, StepsOf, SwipeDecl, TestDoes, To, Ty, UseDecl, ViewNode,
};
use crate::render::json_string;
use crate::syntax::{Duration, Mode, Side, Span, Unit};
use crate::words;

/// Classification of one semantic entry point in a Primer program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryKind {
    ViewControl,
    AnimatorHook,
    RouteHook,
    Resource,
    Hearing,
    Task,
    Operation,
}

impl EntryKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ViewControl => "view_control",
            Self::AnimatorHook => "animator_hook",
            Self::RouteHook => "route_hook",
            Self::Resource => "resource",
            Self::Hearing => "hearing",
            Self::Task => "task",
            Self::Operation => "operation",
        }
    }
}

/// One host `send`, awaited mutation `send`, or `source` read reachable from an
/// entry point, paired with its normalized argument fingerprint, branch guard,
/// and shortest witness call path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CallEffect {
    /// Qualified extern or send name (`nux/store.purchase`, `local.probe`, etc.).
    pub target: String,
    /// `"send_into"`, `"send"`, or `"source"`.
    pub kind: &'static str,
    /// Owning root mutation name for `"send_into"` calls.
    pub mutation: Option<String>,
    /// Cosmetically invariant canonical argument fingerprint.
    pub args_fingerprint: String,
    /// Active branch guard path (e.g. `if(!pending(tx))`) when conditional.
    pub guard_path: Option<String>,
    /// Shortest action call chain from the entry point to `target`.
    pub witness_path: Vec<String>,
}

/// Mutation summary reachable from an entry point.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MutationEffect {
    pub name: String,
    /// Execution mode: `"latest"`, `"queue"`, or `"parallel"`.
    pub mode: &'static str,
    pub then_action: Option<String>,
    pub else_action: Option<String>,
    pub refreshes: Vec<String>,
    /// `true` when the mutation has an `else` handler or the root reads
    /// `failed(m)` / `failure(m)`.
    pub handles_transport_failure: bool,
    /// `true` when any `.test.pr` test (excluding recording `take`s) includes a
    /// `fails` step for an extern sent into this mutation.
    pub has_failure_test: bool,
}

/// Semantic summary of one entry point in a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrySummary {
    /// Stable structural identity key used for matching `before` vs `after`.
    pub key: String,
    pub kind: EntryKind,
    /// Human-readable display label (e.g. `Paywall -> ActionButton[0]/#btn / press ("Buy")`).
    pub label: String,
    /// Route name for view/animator/route hooks.
    pub route: Option<String>,
    /// Intermediate component use-site path for view/animator hooks.
    pub use_site_path: Vec<String>,
    /// Element `#id` or `<tag>[ordinal]` or `animator/<layer>/<state>`.
    pub control_key: Option<String>,
    /// Hook/event attribute name (`press`, `swipeup`, `swipe`, `entered`, `presentationend`, etc.).
    pub binding_name: Option<String>,
    /// Optional static display text hint for anonymous controls.
    pub text_hint: Option<String>,
    /// Sorted capability IDs required by this entry point.
    pub needs: BTreeSet<String>,
    /// Sorted direct & transitive host calls (`source` / `send` / `send_into`).
    pub calls: Vec<CallEffect>,
    /// Sorted mutations triggered by this entry point.
    pub mutations: Vec<MutationEffect>,
    /// Sorted state slots written (`state_name` or `Component.state_name`).
    pub state_writes: BTreeSet<String>,
    /// Sorted router operations (`push(detail)`, `back`, `replace(done)`, etc.).
    pub nav_ops: BTreeSet<String>,
    /// Sorted root resource names refreshed via `refresh <res>` or `refreshes`.
    pub refreshes: BTreeSet<String>,
    /// Sorted normalized guard fingerprints (including branch-polarized effects,
    /// `disabled(...)`, `when(...)`, `key(...)`, and view visibility guards).
    pub guards: BTreeSet<String>,
    /// Metadata tags (e.g. `transient=true`, `mode=stage_draft`, `limit=once`, `exit`, `haptic`).
    pub metadata: BTreeMap<String, String>,
}

/// Root schema surface (`persist` states, `routes`, `goal`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaSurface {
    /// Persisted root state names -> recursively normalized type/field fingerprint.
    pub persist_states: BTreeMap<String, String>,
    /// Route names -> normalized `(path, component, presentation, surface, parent, swipe)`.
    pub routes: BTreeMap<String, String>,
    /// Optional goal summary (`event within <ms>ms`).
    pub goal: Option<String>,
}

/// Complete semantic surface extracted from one [`Checked`] program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgramSurface {
    pub required_capabilities: BTreeSet<String>,
    pub entries: BTreeMap<String, EntrySummary>,
    pub schema: SchemaSurface,
}

/// Whether an entry was added, removed, or modified between `before` and `after`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

impl ChangeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Changed => "changed",
        }
    }
}

/// One changed, added, or removed entry point in [`SemanticDiff`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryDiff {
    pub key: String,
    pub kind: EntryKind,
    pub change: ChangeKind,
    pub label: String,
    pub route: Option<String>,
    pub use_site_path: Vec<String>,
    pub control_key: Option<String>,
    pub binding_name: Option<String>,
    pub added_needs: Vec<String>,
    pub removed_needs: Vec<String>,
    pub retained_needs: Vec<String>,
    pub added_calls: Vec<CallEffect>,
    pub removed_calls: Vec<CallEffect>,
    pub added_mutations: Vec<MutationEffect>,
    pub removed_mutations: Vec<MutationEffect>,
    pub added_state_writes: Vec<String>,
    pub removed_state_writes: Vec<String>,
    pub added_nav_ops: Vec<String>,
    pub removed_nav_ops: Vec<String>,
    pub added_refreshes: Vec<String>,
    pub removed_refreshes: Vec<String>,
    pub added_guards: Vec<String>,
    pub removed_guards: Vec<String>,
    pub metadata_changes: Vec<(String, Option<String>, Option<String>)>,
    /// Advisory hints when newly added or newly reachable mutations lack
    /// `.test.pr` transport-failure coverage (`fails`).
    pub coverage_hints: Vec<String>,
}

/// Root schema delta (`persist` states, `routes`, `goal`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaDiff {
    pub added_persist: Vec<(String, String)>,
    pub removed_persist: Vec<(String, String)>,
    pub changed_persist: Vec<(String, String, String)>,
    pub added_routes: Vec<(String, String)>,
    pub removed_routes: Vec<(String, String)>,
    pub changed_routes: Vec<(String, String, String)>,
    pub goal_change: Option<(Option<String>, Option<String>)>,
}

impl SchemaDiff {
    pub fn is_empty(&self) -> bool {
        self.added_persist.is_empty()
            && self.removed_persist.is_empty()
            && self.changed_persist.is_empty()
            && self.added_routes.is_empty()
            && self.removed_routes.is_empty()
            && self.changed_routes.is_empty()
            && self.goal_change.is_none()
    }
}

/// Full semantic capability & effect diff between two compiled Primer programs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SemanticDiff {
    pub added_capabilities: Vec<String>,
    pub removed_capabilities: Vec<String>,
    pub retained_capabilities: Vec<String>,
    pub entries: Vec<EntryDiff>,
    pub schema: SchemaDiff,
}

fn format_mutation_summary(m: &MutationEffect) -> String {
    let mut parts = vec![format!("mode={}", m.mode)];
    if let Some(then_act) = &m.then_action {
        parts.push(format!("then={then_act}"));
    }
    if let Some(else_act) = &m.else_action {
        parts.push(format!("else={else_act}"));
    }
    if !m.refreshes.is_empty() {
        parts.push(format!("refreshes={}", m.refreshes.join(",")));
    }
    parts.push(format!(
        "handles_failure={}",
        m.handles_transport_failure
    ));
    format!("{} ({})", m.name, parts.join(", "))
}

impl SemanticDiff {
    pub fn is_empty(&self) -> bool {
        self.added_capabilities.is_empty()
            && self.removed_capabilities.is_empty()
            && self.entries.is_empty()
            && self.schema.is_empty()
    }

    /// Concise human-readable semantic diff report.
    pub fn text(&self) -> String {
        if self.is_empty() {
            return "No semantic capability or effect changes.\n".to_owned();
        }
        let mut out = String::new();
        if !self.added_capabilities.is_empty() || !self.removed_capabilities.is_empty() {
            let _ = writeln!(out, "Capabilities:");
            for cap in &self.added_capabilities {
                let _ = writeln!(out, "  + {cap}");
            }
            for cap in &self.removed_capabilities {
                let _ = writeln!(out, "  - {cap}");
            }
            out.push('\n');
        }
        if !self.entries.is_empty() {
            let _ = writeln!(out, "Entries ({}):", self.entries.len());
            for entry in &self.entries {
                let sig = match entry.change {
                    ChangeKind::Added => "+",
                    ChangeKind::Removed => "-",
                    ChangeKind::Changed => "~",
                };
                let _ = writeln!(out, "  {sig} [{}] {}", entry.kind.as_str(), entry.label);
                for cap in &entry.added_needs {
                    let _ = writeln!(out, "      + needs {cap}");
                }
                for cap in &entry.removed_needs {
                    let _ = writeln!(out, "      - needs {cap}");
                }
                for call in &entry.added_calls {
                    let witness = if call.witness_path.is_empty() {
                        call.target.clone()
                    } else {
                        call.witness_path.join(" -> ")
                    };
                    let mut_note = call
                        .mutation
                        .as_deref()
                        .map(|m| format!(" into {m}"))
                        .unwrap_or_default();
                    let guard_note = call
                        .guard_path
                        .as_deref()
                        .map(|g| format!(" when {g}"))
                        .unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "      + {} {}{}({}){guard_note} [{witness}]",
                        call.kind, call.target, mut_note, call.args_fingerprint
                    );
                }
                for call in &entry.removed_calls {
                    let guard_note = call
                        .guard_path
                        .as_deref()
                        .map(|g| format!(" when {g}"))
                        .unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "      - {} {}({}){guard_note}",
                        call.kind, call.target, call.args_fingerprint
                    );
                }
                for m in &entry.added_mutations {
                    let _ = writeln!(out, "      + mutation {}", format_mutation_summary(m));
                }
                for m in &entry.removed_mutations {
                    let _ = writeln!(out, "      - mutation {}", format_mutation_summary(m));
                }
                for write in &entry.added_state_writes {
                    let _ = writeln!(out, "      + writes {write}");
                }
                for write in &entry.removed_state_writes {
                    let _ = writeln!(out, "      - writes {write}");
                }
                for nav in &entry.added_nav_ops {
                    let _ = writeln!(out, "      + nav {nav}");
                }
                for nav in &entry.removed_nav_ops {
                    let _ = writeln!(out, "      - nav {nav}");
                }
                for refresh in &entry.added_refreshes {
                    let _ = writeln!(out, "      + refreshes {refresh}");
                }
                for refresh in &entry.removed_refreshes {
                    let _ = writeln!(out, "      - refreshes {refresh}");
                }
                for guard in &entry.added_guards {
                    let _ = writeln!(out, "      + guard {guard}");
                }
                for guard in &entry.removed_guards {
                    let _ = writeln!(out, "      - guard {guard}");
                }
                for (k, before, after) in &entry.metadata_changes {
                    let _ = writeln!(
                        out,
                        "      ~ {k}: {} -> {}",
                        before.as_deref().unwrap_or("none"),
                        after.as_deref().unwrap_or("none")
                    );
                }
                for hint in &entry.coverage_hints {
                    let _ = writeln!(out, "      ! coverage: {hint}");
                }
            }
            out.push('\n');
        }
        if !self.schema.is_empty() {
            let _ = writeln!(out, "Schema:");
            for (name, ty) in &self.schema.added_persist {
                let _ = writeln!(out, "  + persist {name}: {ty}");
            }
            for (name, ty) in &self.schema.removed_persist {
                let _ = writeln!(out, "  - persist {name}: {ty}");
            }
            for (name, old, new) in &self.schema.changed_persist {
                let _ = writeln!(out, "  ~ persist {name}: {old} -> {new}");
            }
            for (name, spec) in &self.schema.added_routes {
                let _ = writeln!(out, "  + route {name}: {spec}");
            }
            for (name, spec) in &self.schema.removed_routes {
                let _ = writeln!(out, "  - route {name}: {spec}");
            }
            for (name, old, new) in &self.schema.changed_routes {
                let _ = writeln!(out, "  ~ route {name}: {old} -> {new}");
            }
            if let Some((before, after)) = &self.schema.goal_change {
                let _ = writeln!(
                    out,
                    "  ~ goal: {} -> {}",
                    before.as_deref().unwrap_or("none"),
                    after.as_deref().unwrap_or("none")
                );
            }
        }
        out
    }

    /// Deterministic compact JSON representation.
    pub fn json(&self) -> String {
        let mut out = String::new();
        out.push('{');
        let _ = write!(out, "\"empty\":{},", self.is_empty());
        out.push_str("\"capabilities\":{\"added\":");
        write_str_array(&mut out, &self.added_capabilities);
        out.push_str(",\"removed\":");
        write_str_array(&mut out, &self.removed_capabilities);
        out.push_str(",\"retained\":");
        write_str_array(&mut out, &self.retained_capabilities);
        out.push_str("},\"entries\":[");
        for (idx, entry) in self.entries.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_entry_diff_json(&mut out, entry);
        }
        out.push_str("],\"schema\":");
        write_schema_diff_json(&mut out, &self.schema);
        out.push('}');
        out
    }
}

fn write_str_array(out: &mut String, items: &[String]) {
    out.push('[');
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&json_string(item));
    }
    out.push(']');
}

fn write_opt_str(out: &mut String, value: Option<&str>) {
    match value {
        Some(text) => out.push_str(&json_string(text)),
        None => out.push_str("null"),
    }
}

fn write_call_effect_json(out: &mut String, call: &CallEffect) {
    out.push_str("{\"target\":");
    out.push_str(&json_string(&call.target));
    out.push_str(",\"kind\":");
    out.push_str(&json_string(call.kind));
    out.push_str(",\"mutation\":");
    write_opt_str(out, call.mutation.as_deref());
    out.push_str(",\"args\":");
    out.push_str(&json_string(&call.args_fingerprint));
    out.push_str(",\"guard_path\":");
    write_opt_str(out, call.guard_path.as_deref());
    out.push_str(",\"witness_path\":");
    write_str_array(out, &call.witness_path);
    out.push('}');
}

fn write_mutation_effect_json(out: &mut String, m: &MutationEffect) {
    out.push_str("{\"name\":");
    out.push_str(&json_string(&m.name));
    out.push_str(",\"mode\":");
    out.push_str(&json_string(m.mode));
    out.push_str(",\"then\":");
    write_opt_str(out, m.then_action.as_deref());
    out.push_str(",\"else\":");
    write_opt_str(out, m.else_action.as_deref());
    out.push_str(",\"refreshes\":");
    write_str_array(out, &m.refreshes);
    let _ = write!(
        out,
        ",\"handles_transport_failure\":{},\"has_failure_test\":{}}}",
        m.handles_transport_failure, m.has_failure_test
    );
}

fn write_entry_diff_json(out: &mut String, entry: &EntryDiff) {
    out.push_str("{\"key\":");
    out.push_str(&json_string(&entry.key));
    out.push_str(",\"kind\":");
    out.push_str(&json_string(entry.kind.as_str()));
    out.push_str(",\"change\":");
    out.push_str(&json_string(entry.change.as_str()));
    out.push_str(",\"label\":");
    out.push_str(&json_string(&entry.label));
    out.push_str(",\"route\":");
    write_opt_str(out, entry.route.as_deref());
    out.push_str(",\"use_site_path\":");
    write_str_array(out, &entry.use_site_path);
    out.push_str(",\"control_key\":");
    write_opt_str(out, entry.control_key.as_deref());
    out.push_str(",\"binding_name\":");
    write_opt_str(out, entry.binding_name.as_deref());
    out.push_str(",\"added_needs\":");
    write_str_array(out, &entry.added_needs);
    out.push_str(",\"removed_needs\":");
    write_str_array(out, &entry.removed_needs);
    out.push_str(",\"retained_needs\":");
    write_str_array(out, &entry.retained_needs);
    out.push_str(",\"added_calls\":[");
    for (idx, call) in entry.added_calls.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_call_effect_json(out, call);
    }
    out.push_str("],\"removed_calls\":[");
    for (idx, call) in entry.removed_calls.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_call_effect_json(out, call);
    }
    out.push_str("],\"added_mutations\":[");
    for (idx, m) in entry.added_mutations.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_mutation_effect_json(out, m);
    }
    out.push_str("],\"removed_mutations\":[");
    for (idx, m) in entry.removed_mutations.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_mutation_effect_json(out, m);
    }
    out.push_str("],\"added_state_writes\":");
    write_str_array(out, &entry.added_state_writes);
    out.push_str(",\"removed_state_writes\":");
    write_str_array(out, &entry.removed_state_writes);
    out.push_str(",\"added_nav_ops\":");
    write_str_array(out, &entry.added_nav_ops);
    out.push_str(",\"removed_nav_ops\":");
    write_str_array(out, &entry.removed_nav_ops);
    out.push_str(",\"added_refreshes\":");
    write_str_array(out, &entry.added_refreshes);
    out.push_str(",\"removed_refreshes\":");
    write_str_array(out, &entry.removed_refreshes);
    out.push_str(",\"added_guards\":");
    write_str_array(out, &entry.added_guards);
    out.push_str(",\"removed_guards\":");
    write_str_array(out, &entry.removed_guards);
    out.push_str(",\"metadata_changes\":[");
    for (idx, (k, before, after)) in entry.metadata_changes.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str("{\"field\":");
        out.push_str(&json_string(k));
        out.push_str(",\"before\":");
        write_opt_str(out, before.as_deref());
        out.push_str(",\"after\":");
        write_opt_str(out, after.as_deref());
        out.push('}');
    }
    out.push_str("],\"coverage_hints\":");
    write_str_array(out, &entry.coverage_hints);
    out.push('}');
}

fn write_schema_diff_json(out: &mut String, schema: &SchemaDiff) {
    fn write_pairs(out: &mut String, pairs: &[(String, String)]) {
        out.push('[');
        for (idx, (k, v)) in pairs.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            out.push_str(&json_string(k));
            out.push_str(",\"spec\":");
            out.push_str(&json_string(v));
            out.push('}');
        }
        out.push(']');
    }
    fn write_triples(out: &mut String, triples: &[(String, String, String)]) {
        out.push('[');
        for (idx, (k, old, new)) in triples.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            out.push_str(&json_string(k));
            out.push_str(",\"before\":");
            out.push_str(&json_string(old));
            out.push_str(",\"after\":");
            out.push_str(&json_string(new));
            out.push('}');
        }
        out.push(']');
    }
    out.push_str("{\"added_persist\":");
    write_pairs(out, &schema.added_persist);
    out.push_str(",\"removed_persist\":");
    write_pairs(out, &schema.removed_persist);
    out.push_str(",\"changed_persist\":");
    write_triples(out, &schema.changed_persist);
    out.push_str(",\"added_routes\":");
    write_pairs(out, &schema.added_routes);
    out.push_str(",\"removed_routes\":");
    write_pairs(out, &schema.removed_routes);
    out.push_str(",\"changed_routes\":");
    write_triples(out, &schema.changed_routes);
    out.push_str(",\"goal_change\":");
    match &schema.goal_change {
        Some((before, after)) => {
            out.push_str("{\"before\":");
            write_opt_str(out, before.as_deref());
            out.push_str(",\"after\":");
            write_opt_str(out, after.as_deref());
            out.push('}');
        }
        None => out.push_str("null"),
    }
    out.push('}');
}

/// Computes the complete semantic diff between `before` and `after`.
pub fn diff_programs(before: &Checked, after: &Checked) -> SemanticDiff {
    let before_surface = summarize(before);
    let after_surface = summarize(after);
    diff_surfaces(&before_surface, &after_surface)
}

/// Computes the semantic diff between two pre-extracted [`ProgramSurface`]s.
pub fn diff_surfaces(before: &ProgramSurface, after: &ProgramSurface) -> SemanticDiff {
    let added_capabilities: Vec<String> = after
        .required_capabilities
        .difference(&before.required_capabilities)
        .cloned()
        .collect();
    let removed_capabilities: Vec<String> = before
        .required_capabilities
        .difference(&after.required_capabilities)
        .cloned()
        .collect();
    let retained_capabilities: Vec<String> = after
        .required_capabilities
        .intersection(&before.required_capabilities)
        .cloned()
        .collect();

    let all_keys: BTreeSet<&String> = before
        .entries
        .keys()
        .chain(after.entries.keys())
        .collect();

    let mut entries = Vec::new();
    for key in all_keys {
        match (before.entries.get(key), after.entries.get(key)) {
            (None, Some(after_entry)) => {
                entries.push(diff_added_entry(after_entry));
            }
            (Some(before_entry), None) => {
                entries.push(diff_removed_entry(before_entry));
            }
            (Some(before_entry), Some(after_entry)) => {
                if let Some(delta) = diff_changed_entry(before_entry, after_entry) {
                    entries.push(delta);
                }
            }
            (None, None) => {}
        }
    }

    let schema = diff_schema(&before.schema, &after.schema);

    SemanticDiff {
        added_capabilities,
        removed_capabilities,
        retained_capabilities,
        entries,
        schema,
    }
}

fn coverage_hints_for(mutations: &[MutationEffect]) -> Vec<String> {
    let mut hints = Vec::new();
    for m in mutations {
        if !m.has_failure_test {
            let suffix = if m.handles_transport_failure {
                "has no `.test.pr` `fails` step verifying its failure handler"
            } else {
                "has no `else` / `failed(...)` handler and no `.test.pr` `fails` test"
            };
            hints.push(format!("mutation `{}` {suffix}", m.name));
        }
    }
    hints
}

fn diff_added_entry(after: &EntrySummary) -> EntryDiff {
    let metadata_changes: Vec<(String, Option<String>, Option<String>)> = after
        .metadata
        .iter()
        .map(|(k, v)| (k.clone(), None, Some(v.clone())))
        .collect();
    EntryDiff {
        key: after.key.clone(),
        kind: after.kind,
        change: ChangeKind::Added,
        label: after.label.clone(),
        route: after.route.clone(),
        use_site_path: after.use_site_path.clone(),
        control_key: after.control_key.clone(),
        binding_name: after.binding_name.clone(),
        added_needs: after.needs.iter().cloned().collect(),
        removed_needs: Vec::new(),
        retained_needs: Vec::new(),
        added_calls: after.calls.clone(),
        removed_calls: Vec::new(),
        added_mutations: after.mutations.clone(),
        removed_mutations: Vec::new(),
        added_state_writes: after.state_writes.iter().cloned().collect(),
        removed_state_writes: Vec::new(),
        added_nav_ops: after.nav_ops.iter().cloned().collect(),
        removed_nav_ops: Vec::new(),
        added_refreshes: after.refreshes.iter().cloned().collect(),
        removed_refreshes: Vec::new(),
        added_guards: after.guards.iter().cloned().collect(),
        removed_guards: Vec::new(),
        metadata_changes,
        coverage_hints: coverage_hints_for(&after.mutations),
    }
}

fn diff_removed_entry(before: &EntrySummary) -> EntryDiff {
    let metadata_changes: Vec<(String, Option<String>, Option<String>)> = before
        .metadata
        .iter()
        .map(|(k, v)| (k.clone(), Some(v.clone()), None))
        .collect();
    EntryDiff {
        key: before.key.clone(),
        kind: before.kind,
        change: ChangeKind::Removed,
        label: before.label.clone(),
        route: before.route.clone(),
        use_site_path: before.use_site_path.clone(),
        control_key: before.control_key.clone(),
        binding_name: before.binding_name.clone(),
        added_needs: Vec::new(),
        removed_needs: before.needs.iter().cloned().collect(),
        retained_needs: Vec::new(),
        added_calls: Vec::new(),
        removed_calls: before.calls.clone(),
        added_mutations: Vec::new(),
        removed_mutations: before.mutations.clone(),
        added_state_writes: Vec::new(),
        removed_state_writes: before.state_writes.iter().cloned().collect(),
        added_nav_ops: Vec::new(),
        removed_nav_ops: before.nav_ops.iter().cloned().collect(),
        added_refreshes: Vec::new(),
        removed_refreshes: before.refreshes.iter().cloned().collect(),
        added_guards: Vec::new(),
        removed_guards: before.guards.iter().cloned().collect(),
        metadata_changes,
        coverage_hints: Vec::new(),
    }
}

fn call_semantic_key(call: &CallEffect) -> (&str, &str, Option<&str>, &str, Option<&str>) {
    (
        call.target.as_str(),
        call.kind,
        call.mutation.as_deref(),
        call.args_fingerprint.as_str(),
        call.guard_path.as_deref(),
    )
}

fn mutation_semantic_key(
    m: &MutationEffect,
) -> (&str, &str, Option<&str>, Option<&str>, &[String], bool) {
    (
        m.name.as_str(),
        m.mode,
        m.then_action.as_deref(),
        m.else_action.as_deref(),
        m.refreshes.as_slice(),
        m.handles_transport_failure,
    )
}

fn diff_changed_entry(before: &EntrySummary, after: &EntrySummary) -> Option<EntryDiff> {
    let added_needs: Vec<String> = after.needs.difference(&before.needs).cloned().collect();
    let removed_needs: Vec<String> = before.needs.difference(&after.needs).cloned().collect();
    let retained_needs: Vec<String> = after.needs.intersection(&before.needs).cloned().collect();

    let before_calls: BTreeMap<_, &CallEffect> = before
        .calls
        .iter()
        .map(|c| (call_semantic_key(c), c))
        .collect();
    let after_calls: BTreeMap<_, &CallEffect> = after
        .calls
        .iter()
        .map(|c| (call_semantic_key(c), c))
        .collect();
    let added_calls: Vec<CallEffect> = after_calls
        .iter()
        .filter(|(k, _)| !before_calls.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();
    let removed_calls: Vec<CallEffect> = before_calls
        .iter()
        .filter(|(k, _)| !after_calls.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();

    let before_muts: BTreeMap<_, &MutationEffect> = before
        .mutations
        .iter()
        .map(|m| (mutation_semantic_key(m), m))
        .collect();
    let after_muts: BTreeMap<_, &MutationEffect> = after
        .mutations
        .iter()
        .map(|m| (mutation_semantic_key(m), m))
        .collect();
    let added_mutations: Vec<MutationEffect> = after_muts
        .iter()
        .filter(|(k, _)| !before_muts.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();
    let removed_mutations: Vec<MutationEffect> = before_muts
        .iter()
        .filter(|(k, _)| !after_muts.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();

    let added_state_writes: Vec<String> = after
        .state_writes
        .difference(&before.state_writes)
        .cloned()
        .collect();
    let removed_state_writes: Vec<String> = before
        .state_writes
        .difference(&after.state_writes)
        .cloned()
        .collect();

    let added_nav_ops: Vec<String> = after.nav_ops.difference(&before.nav_ops).cloned().collect();
    let removed_nav_ops: Vec<String> = before.nav_ops.difference(&after.nav_ops).cloned().collect();

    let added_refreshes: Vec<String> = after
        .refreshes
        .difference(&before.refreshes)
        .cloned()
        .collect();
    let removed_refreshes: Vec<String> = before
        .refreshes
        .difference(&after.refreshes)
        .cloned()
        .collect();

    let added_guards: Vec<String> = after.guards.difference(&before.guards).cloned().collect();
    let removed_guards: Vec<String> = before.guards.difference(&after.guards).cloned().collect();

    let meta_keys: BTreeSet<&String> = before
        .metadata
        .keys()
        .chain(after.metadata.keys())
        .collect();
    let mut metadata_changes = Vec::new();
    for k in meta_keys {
        let bv = before.metadata.get(k);
        let av = after.metadata.get(k);
        if bv != av {
            metadata_changes.push((k.clone(), bv.cloned(), av.cloned()));
        }
    }

    if added_needs.is_empty()
        && removed_needs.is_empty()
        && added_calls.is_empty()
        && removed_calls.is_empty()
        && added_mutations.is_empty()
        && removed_mutations.is_empty()
        && added_state_writes.is_empty()
        && removed_state_writes.is_empty()
        && added_nav_ops.is_empty()
        && removed_nav_ops.is_empty()
        && added_refreshes.is_empty()
        && removed_refreshes.is_empty()
        && added_guards.is_empty()
        && removed_guards.is_empty()
        && metadata_changes.is_empty()
    {
        return None;
    }

    let coverage_hints = coverage_hints_for(&added_mutations);

    Some(EntryDiff {
        key: after.key.clone(),
        kind: after.kind,
        change: ChangeKind::Changed,
        label: after.label.clone(),
        route: after.route.clone(),
        use_site_path: after.use_site_path.clone(),
        control_key: after.control_key.clone(),
        binding_name: after.binding_name.clone(),
        added_needs,
        removed_needs,
        retained_needs,
        added_calls,
        removed_calls,
        added_mutations,
        removed_mutations,
        added_state_writes,
        removed_state_writes,
        added_nav_ops,
        removed_nav_ops,
        added_refreshes,
        removed_refreshes,
        added_guards,
        removed_guards,
        metadata_changes,
        coverage_hints,
    })
}

fn diff_schema(before: &SchemaSurface, after: &SchemaSurface) -> SchemaDiff {
    let mut diff = SchemaDiff::default();
    for (k, v) in &after.persist_states {
        match before.persist_states.get(k) {
            None => diff.added_persist.push((k.clone(), v.clone())),
            Some(old) if old != v => diff.changed_persist.push((k.clone(), old.clone(), v.clone())),
            _ => {}
        }
    }
    for (k, v) in &before.persist_states {
        if !after.persist_states.contains_key(k) {
            diff.removed_persist.push((k.clone(), v.clone()));
        }
    }
    for (k, v) in &after.routes {
        match before.routes.get(k) {
            None => diff.added_routes.push((k.clone(), v.clone())),
            Some(old) if old != v => diff.changed_routes.push((k.clone(), old.clone(), v.clone())),
            _ => {}
        }
    }
    for (k, v) in &before.routes {
        if !after.routes.contains_key(k) {
            diff.removed_routes.push((k.clone(), v.clone()));
        }
    }
    if before.goal != after.goal {
        diff.goal_change = Some((before.goal.clone(), after.goal.clone()));
    }
    diff
}

// ---------------------------------------------------------------------------
// Surface Extraction from `Checked`
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum ResolvedAction {
    Action {
        component: ComponentId,
        action: usize,
        leading_args: Vec<String>,
        leading_needs: BTreeSet<String>,
        prop_env: PropEnv,
    },
    Request(Request),
}

#[derive(Clone, Default)]
struct PropEnv {
    actions: BTreeMap<usize, ResolvedAction>,
    values: BTreeMap<usize, String>,
    value_needs: BTreeMap<usize, BTreeSet<String>>,
    filled_slots: BTreeSet<Option<String>>,
}

#[derive(Clone)]
struct ActiveOverride<'a> {
    target: String,
    caller_comp: ComponentId,
    caller_prop_env: PropEnv,
    ov: &'a checked::UseOverride,
}

struct DiffSlotEnv<'s, 'a> {
    caller_comp: ComponentId,
    caller_prop_env: &'s PropEnv,
    caller_slot_env: Option<&'s DiffSlotEnv<'s, 'a>>,
    caller_visited: BTreeSet<ComponentId>,
    slot_depth: usize,
    fills: BTreeMap<Option<String>, &'a [ViewNode]>,
    overrides: Vec<ActiveOverride<'a>>,
    root_span: Option<Span>,
}

const MAX_INLINE_FP_LEN: usize = 256;

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn bound_fp(text: String) -> String {
    if text.len() <= MAX_INLINE_FP_LEN {
        text
    } else {
        format!("#h:{:016x}", fnv1a_64(text.as_bytes()))
    }
}

#[derive(Default)]
struct NormVisited {
    derives: BTreeSet<(ComponentId, usize)>,
    facts: BTreeSet<checked::FactId>,
    functions: BTreeSet<checked::FunctionId>,
    matched: BTreeSet<usize>,
    /// Active lexical stack of collection lambda item binder ids (innermost last),
    /// used to assign alpha-equivalent de Bruijn indices to `Read::Matched(id)`.
    /// Entries temporarily masked to `None` preserve de Bruijn distances while
    /// preventing caller argument thunks from capturing callee lambda binders.
    matched_binders: Vec<Option<usize>>,
    /// Lexical nesting depth of enclosing `ExprKind::Match` arms, tracked
    /// independently of how many payload binders each arm introduces.
    match_arm_depth: usize,
    /// Payload slot provenance for tagged-enum expression match binders
    /// (`binder_id -> (enclosing_arm_depth, "Enum[variant#field_idx|...]")`)
    /// so `diff_programs` is invariant to binder renames and unused sibling
    /// wildcards while catching changes to which payload field is consumed.
    matched_binder_slots: BTreeMap<usize, (usize, String)>,
    /// Per-function bitmask indicating which parameters are read more than once
    /// in the function body (so `hash_expr` memoizes multi-use parameters while
    /// streaming single-use parameters inline for exact beta-equivalence).
    fn_multi_params: BTreeMap<checked::FunctionId, Vec<bool>>,
    derive_cache: BTreeMap<(ComponentId, usize), String>,
    fact_cache: BTreeMap<checked::FactId, String>,
    derive_hashes: BTreeMap<(ComponentId, usize), u64>,
    fact_hashes: BTreeMap<checked::FactId, u64>,
}

/// Lexical parameter environment during expression normalization and hashing.
///
/// Action/event/send boundaries pass pre-normalized string arguments (`Top`),
/// which have no free collection-lambda binders. Pure `fn` calls bind arguments
/// as memoized AST thunks (`FnCall`) evaluated at the use site under the
/// caller's lexical environment while preserving the active `matched_binders`
/// depth — capture-avoiding beta-reduction invariant under both outer captures
/// and argument-local lambdas.
enum ParamScope<'e, 'b> {
    Top(&'b [String]),
    FnCall {
        owner: checked::FunctionId,
        args: Vec<Option<&'e Expr>>,
        multi_use: Vec<bool>,
        caller_comp: ComponentId,
        caller_prop_env: &'b PropEnv,
        caller_params: &'b ParamScope<'e, 'b>,
        caller_locals: &'b BTreeMap<usize, String>,
        caller_binders_len: usize,
        norm_cache: RefCell<BTreeMap<(usize, usize, usize), String>>,
        hash_cache: RefCell<BTreeMap<(usize, usize, usize), u64>>,
    },
}

struct Extractor<'a> {
    checked: &'a Checked,
    /// Root mutations for which `failed(m)` or `failure(m)` is read anywhere in the root.
    root_reads_mutation_failure: BTreeSet<usize>,
    /// Externs covered by at least one real `.test.pr` `fails` step (excluding recording `take`s).
    tested_fail_externs: BTreeSet<checked::ExternId>,
    /// Mutations indexed by which externs are sent into them across root actions.
    mutation_externs: BTreeMap<usize, BTreeSet<checked::ExternId>>,
    /// For each root read index, sorted names of mutations that refresh it.
    read_refreshed_by: BTreeMap<usize, BTreeSet<String>>,
    entries: BTreeMap<String, EntrySummary>,
}

/// Extracts the complete, cosmetically invariant [`ProgramSurface`] from `checked`.
pub fn summarize(checked: &Checked) -> ProgramSurface {
    let mut extractor = Extractor::new(checked);
    extractor.extract_all();
    let schema = extract_schema(checked);
    let required_capabilities: BTreeSet<String> =
        checked.required_capabilities.iter().cloned().collect();
    ProgramSurface {
        required_capabilities,
        entries: extractor.entries,
        schema,
    }
}

/// Extracts the expected [`ProgramSurface`] after renaming the single resolved
/// declaration `symbol` from `old_name` to `new_name` by mutating only that
/// symbol's identity in a cloned [`Checked`] AST before fingerprinting.
///
/// Because renaming happens on the typed AST prior to hashing/summarization:
/// - Hashed `#h:...` fingerprints (expressions longer than 256 bytes) match
///   exactly without post-hoc string rewriting.
/// - Same-spelling identifiers belonging to other symbols (such as route URLs
///   like `"/home"` when renaming route `home`, or unrelated shape fields) are
///   never touched.
/// - Local `send` / `extern` renames propagate consistently through call
///   targets, guards, and witness paths.
pub fn summarize_with_symbol_rename(
    checked: &Checked,
    symbol: crate::refs::SymbolId,
    old_name: &str,
    new_name: &str,
) -> ProgramSurface {
    let mut renamed = checked.clone();
    apply_symbol_rename_to_checked(&mut renamed, symbol, old_name, new_name);
    summarize(&renamed)
}

fn apply_symbol_rename_to_checked(
    checked: &mut Checked,
    symbol: crate::refs::SymbolId,
    old_name: &str,
    new_name: &str,
) {
    use crate::refs::SymbolId;
    match symbol {
        SymbolId::Component(cid) => {
            if let Some(comp) = checked.components.get_mut(cid.0) {
                comp.name.text = new_name.to_owned();
            }
            for comp in &mut checked.components {
                rename_use_sites_in_view(&mut comp.view, cid, old_name, new_name);
            }
        }
        SymbolId::Action { component, index } => {
            if let Some(action) = checked
                .components
                .get_mut(component.0)
                .and_then(|c| c.actions.get_mut(index))
            {
                action.name.text = new_name.to_owned();
            }
        }
        SymbolId::State { component, index } => {
            if let Some(comp) = checked.components.get_mut(component.0) {
                if let Some(state) = comp.states.get_mut(index) {
                    state.name.text = new_name.to_owned();
                }
                if let Some(router) = comp.router.as_mut()
                    && router.state == index
                {
                    router.name.text = new_name.to_owned();
                }
            }
        }
        SymbolId::Derive { component, index } => {
            if let Some(derive) = checked
                .components
                .get_mut(component.0)
                .and_then(|c| c.derives.get_mut(index))
            {
                derive.name.text = new_name.to_owned();
            }
        }
        SymbolId::Resource { component, index } => {
            if let Some(read) = checked
                .components
                .get_mut(component.0)
                .and_then(|c| c.reads.get_mut(index))
            {
                read.name.text = new_name.to_owned();
            }
        }
        SymbolId::HostResource(rid) => {
            if let Some(res) = checked.resources.get_mut(rid.0) {
                res.name.text = new_name.to_owned();
            }
        }
        SymbolId::Mutation { component, index } => {
            if let Some(m) = checked
                .components
                .get_mut(component.0)
                .and_then(|c| c.mutations.get_mut(index))
            {
                m.name.text = new_name.to_owned();
            }
        }
        SymbolId::Prop { component, index } => {
            if let Some(prop) = checked
                .components
                .get_mut(component.0)
                .and_then(|c| c.props.get_mut(index))
            {
                prop.name.text = new_name.to_owned();
            }
        }
        SymbolId::Shape(sid) => {
            if let Some(shape) = checked.shapes.get_mut(sid.0) {
                shape.name.text = new_name.to_owned();
            }
        }
        SymbolId::ShapeField { shape, index } => {
            if let Some(field) = checked
                .shapes
                .get_mut(shape.0)
                .and_then(|s| s.fields.get_mut(index))
            {
                field.name.text = new_name.to_owned();
            }
            rename_copied_spread_field_in_checked(checked, shape, index, new_name);
        }
        SymbolId::TaggedEnum(tid) => {
            if let Some(decl) = checked.tagged_enums.get_mut(tid.0) {
                decl.name.text = new_name.to_owned();
            }
        }
        SymbolId::EnumVariant { of, index } => {
            if let Some(variant) = checked
                .tagged_enums
                .get_mut(of.0)
                .and_then(|e| e.variants.get_mut(index))
            {
                variant.name.text = new_name.to_owned();
            }
        }
        SymbolId::Function(fid) => {
            if let Some(func) = checked.functions.get_mut(fid.0) {
                func.name.text = new_name.to_owned();
            }
        }
        SymbolId::Fact(fid) => {
            if let Some(fact) = checked.facts.get_mut(fid.0) {
                fact.name.text = new_name.to_owned();
            }
        }
        SymbolId::Extern(eid) => {
            if let Some(ext) = checked.externs.get_mut(eid.0) {
                ext.name.text = new_name.to_owned();
            }
        }
        SymbolId::Send(sid) => {
            if let Some(send) = checked.sends.get_mut(sid.0) {
                send.name.text = new_name.to_owned();
            }
        }
        SymbolId::Route { component, index } => {
            if let Some(route) = checked
                .components
                .get_mut(component.0)
                .and_then(|c| c.router.as_mut())
                .and_then(|r| r.routes.get_mut(index))
            {
                route.name.text = new_name.to_owned();
            }
            rename_route_name_comparisons_in_checked(checked, old_name, new_name);
        }
        SymbolId::Event(_) => {
            if let Some(root) = checked.components.get_mut(checked.root.0) {
                for hearing in &mut root.hearings {
                    if !hearing.host.starts_with('$') {
                        if hearing.host == old_name {
                            hearing.host = new_name.to_owned();
                        }
                        if hearing.event.text == old_name {
                            hearing.event.text = new_name.to_owned();
                        }
                    }
                }
            }
            // Note: `goal "<event>" within <dur>` is an independent quoted string
            // literal not resolved against `event` declarations, so leave
            // `checked.goal` untouched.
        }
        SymbolId::Task { component, index } => {
            if let Some(task) = checked
                .components
                .get_mut(component.0)
                .and_then(|c| c.tasks.get_mut(index))
            {
                task.name.text = new_name.to_owned();
            }
        }
        SymbolId::Operation(idx) => {
            if let Some(desc) = checked.compiled_operations.descriptors.get_mut(idx) {
                desc.name = new_name.to_owned();
            }
        }
        SymbolId::TypeAlias(_) | SymbolId::Style(_) | SymbolId::ThemeToken(_) => {}
    }
}

fn rename_use_sites_in_view(
    nodes: &mut [ViewNode],
    target: ComponentId,
    old_name: &str,
    new_name: &str,
) {
    for node in nodes {
        match node {
            ViewNode::Element(el) => {
                rename_use_sites_in_view(&mut el.children, target, old_name, new_name);
            }
            ViewNode::Use(used) => {
                if used.component == target && used.name.text == old_name {
                    used.name.text = new_name.to_owned();
                }
                rename_use_sites_in_view(&mut used.children, target, old_name, new_name);
            }
            ViewNode::If {
                then, otherwise, ..
            } => {
                rename_use_sites_in_view(
                    core::slice::from_mut(then.as_mut()),
                    target,
                    old_name,
                    new_name,
                );
                if let Some(other) = otherwise {
                    rename_use_sites_in_view(
                        core::slice::from_mut(other.as_mut()),
                        target,
                        old_name,
                        new_name,
                    );
                }
            }
            ViewNode::For(rows) => {
                if rows.row.component == target && rows.row.name.text == old_name {
                    rows.row.name.text = new_name.to_owned();
                }
                rename_use_sites_in_view(&mut rows.row.children, target, old_name, new_name);
                rename_use_sites_in_view(&mut rows.body, target, old_name, new_name);
            }
            ViewNode::Match { cases, .. } => {
                for case in cases {
                    rename_use_sites_in_view(
                        core::slice::from_mut(case.shows.as_mut()),
                        target,
                        old_name,
                        new_name,
                    );
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
}

fn is_direct_entry_name_ast(expr: &Expr) -> bool {
    let mut cur = expr;
    let mut depth = 0usize;
    while depth < 64 {
        match &cur.kind {
            ExprKind::As(inner) | ExprKind::Unwrap(inner) => {
                cur = inner;
                depth = depth.saturating_add(1);
            }
            ExprKind::Match { cases, .. }
                if matches!(
                    cases.as_slice(),
                    [
                        checked::Case {
                            pattern: Pattern::None | Pattern::NotGiven,
                            value: Expr { kind: ExprKind::None, .. },
                            ..
                        },
                        checked::Case { pattern: Pattern::Else, .. },
                    ]
                ) =>
            {
                let Some(some_case) = cases.get(1) else {
                    return false;
                };
                cur = &some_case.value;
                depth = depth.saturating_add(1);
            }
            ExprKind::Field {
                field: Field::Entry(EntryField::Name),
                ..
            } => return true,
            _ => return false,
        }
    }
    false
}

fn rewrite_route_text_literal(expr: &mut Expr, old_name: &str, new_name: &str) {
    match &mut expr.kind {
        ExprKind::Text(text) if text == old_name => {
            *text = new_name.to_owned();
        }
        ExprKind::As(inner) => rewrite_route_text_literal(inner, old_name, new_name),
        _ => {}
    }
}

fn rename_route_name_comparisons_in_expr(expr: &mut Expr, old_name: &str, new_name: &str) {
    match &mut expr.kind {
        ExprKind::Binary {
            operator: crate::syntax::Operator::Equal | crate::syntax::Operator::NotEqual,
            left,
            right,
        } => {
            if is_direct_entry_name_ast(left) {
                rewrite_route_text_literal(right, old_name, new_name);
            } else if is_direct_entry_name_ast(right) {
                rewrite_route_text_literal(left, old_name, new_name);
            }
            rename_route_name_comparisons_in_expr(left, old_name, new_name);
            rename_route_name_comparisons_in_expr(right, old_name, new_name);
        }
        ExprKind::Binary { left, right, .. } => {
            rename_route_name_comparisons_in_expr(left, old_name, new_name);
            rename_route_name_comparisons_in_expr(right, old_name, new_name);
        }
        ExprKind::Template(parts) => {
            for part in parts {
                if let Part::Value(v) = part {
                    rename_route_name_comparisons_in_expr(v, old_name, new_name);
                }
            }
        }
        ExprKind::List(items) => {
            for item in items {
                rename_route_name_comparisons_in_expr(item, old_name, new_name);
            }
        }
        ExprKind::Field { of, .. }
        | ExprKind::Unwrap(of)
        | ExprKind::Not(of)
        | ExprKind::Negative(of)
        | ExprKind::IsVariant { value: of, .. }
        | ExprKind::Given { value: of, .. }
        | ExprKind::As(of) => rename_route_name_comparisons_in_expr(of, old_name, new_name),
        ExprKind::Index { of, index } => {
            rename_route_name_comparisons_in_expr(of, old_name, new_name);
            rename_route_name_comparisons_in_expr(index, old_name, new_name);
        }
        ExprKind::If {
            condition,
            then,
            otherwise,
        } => {
            rename_route_name_comparisons_in_expr(condition, old_name, new_name);
            rename_route_name_comparisons_in_expr(then, old_name, new_name);
            rename_route_name_comparisons_in_expr(otherwise, old_name, new_name);
        }
        ExprKind::Match { value, cases } => {
            rename_route_name_comparisons_in_expr(value, old_name, new_name);
            for case in cases {
                rename_route_name_comparisons_in_expr(&mut case.value, old_name, new_name);
            }
        }
        ExprKind::Call(call) => match call {
            Call::Function { arguments, .. } => {
                for arg in arguments {
                    rename_route_name_comparisons_in_expr(&mut arg.value, old_name, new_name);
                }
            }
            Call::Shape { spread, fields, .. } => {
                if let Some(base) = spread {
                    rename_route_name_comparisons_in_expr(base, old_name, new_name);
                }
                for field in fields {
                    if let crate::checked::ShapeField::Explicit(expr) = field {
                        rename_route_name_comparisons_in_expr(expr, old_name, new_name);
                    }
                }
            }
            Call::Since(of)
            | Call::Valid { of, .. }
            | Call::Problem { of, .. }
            | Call::BuiltinLength(of)
            | Call::BuiltinAbs(of)
            | Call::BuiltinParseInt(of)
            | Call::BuiltinParseNumber(of)
            | Call::BuiltinRound { value: of, .. }
            | Call::BuiltinSum { list: of, .. }
            | Call::BuiltinSortBy { list: of, .. } => {
                rename_route_name_comparisons_in_expr(of, old_name, new_name);
            }
            Call::BuiltinParseDigits { text, width } => {
                rename_route_name_comparisons_in_expr(text, old_name, new_name);
                rename_route_name_comparisons_in_expr(width, old_name, new_name);
            }
            Call::BuiltinMap { list, body, .. }
            | Call::BuiltinFilter { list, body, .. }
            | Call::BuiltinFind { list, body, .. }
            | Call::BuiltinAny { list, body, .. }
            | Call::BuiltinAll { list, body, .. }
            | Call::BuiltinCount { list, body, .. } => {
                rename_route_name_comparisons_in_expr(list, old_name, new_name);
                rename_route_name_comparisons_in_expr(body, old_name, new_name);
            }
            Call::TaggedVariant { arguments, .. } => {
                for arg in arguments {
                    rename_route_name_comparisons_in_expr(arg, old_name, new_name);
                }
            }
            Call::BuiltinContains { list, value }
            | Call::BuiltinRemove { list, value }
            | Call::BuiltinAppend { list, value }
            | Call::BuiltinToggle { list, value } => {
                rename_route_name_comparisons_in_expr(list, old_name, new_name);
                rename_route_name_comparisons_in_expr(value, old_name, new_name);
            }
            Call::Router(RouterCall::Path { values, .. }) => {
                for v in values {
                    rename_route_name_comparisons_in_expr(v, old_name, new_name);
                }
            }
            Call::Router(RouterCall::Change { router, place, .. }) => {
                rename_route_name_comparisons_in_expr(router, old_name, new_name);
                if let Some(p) = place {
                    rename_route_name_comparisons_in_expr(p, old_name, new_name);
                }
            }
            Call::Router(RouterCall::Top { router } | RouterCall::Depth { router }) => {
                rename_route_name_comparisons_in_expr(router, old_name, new_name);
            }
            Call::Router(RouterCall::Query { entry, .. }) => {
                rename_route_name_comparisons_in_expr(entry, old_name, new_name);
            }
            Call::Router(RouterCall::New)
            | Call::Pending(_)
            | Call::Failed(_)
            | Call::Failure(_)
            | Call::ReadPending(_)
            | Call::ReadFailed(_)
            | Call::ReadFailure(_)
            | Call::Current(_)
            | Call::Env(_)
            | Call::HasSlot(_) => {}
        },
        ExprKind::Number(_)
        | ExprKind::Boolean(_)
        | ExprKind::Text(_)
        | ExprKind::None
        | ExprKind::Duration(_)
        | ExprKind::Read(_)
        | ExprKind::Refused => {}
    }
}

fn rename_route_name_comparisons_in_steps(steps: &mut [Step], old_name: &str, new_name: &str) {
    for step in steps {
        match step {
            Step::Assign { value, .. } | Step::Let { value, .. } => {
                rename_route_name_comparisons_in_expr(value, old_name, new_name);
            }
            Step::If {
                condition,
                then,
                otherwise,
                ..
            } => {
                rename_route_name_comparisons_in_expr(condition, old_name, new_name);
                rename_route_name_comparisons_in_steps(then, old_name, new_name);
                if let Some(other) = otherwise {
                    rename_route_name_comparisons_in_steps(other, old_name, new_name);
                }
            }
            Step::Match { subject, cases, .. } => {
                rename_route_name_comparisons_in_expr(subject, old_name, new_name);
                for case in cases {
                    rename_route_name_comparisons_in_steps(&mut case.steps, old_name, new_name);
                }
            }
            Step::SendInto { arguments, .. } | Step::Send { arguments, .. } => {
                for arg in arguments {
                    rename_route_name_comparisons_in_expr(&mut arg.value, old_name, new_name);
                }
            }
            Step::Action { arguments, .. } | Step::Prop { arguments, .. } => {
                for arg in arguments {
                    rename_route_name_comparisons_in_expr(arg, old_name, new_name);
                }
            }
            Step::Haptic {
                preset, intensity, ..
            } => {
                rename_route_name_comparisons_in_expr(preset, old_name, new_name);
                if let Some(i) = intensity {
                    rename_route_name_comparisons_in_expr(i, old_name, new_name);
                }
            }
            Step::Request { .. }
            | Step::Clear { .. }
            | Step::Refresh { .. }
            | Step::Fire { .. } => {}
        }
    }
}

fn rename_route_name_comparisons_in_shown(shown: &mut Shown, old_name: &str, new_name: &str) {
    match shown {
        Shown::Bound(expr) | Shown::Fixed(expr) => {
            rename_route_name_comparisons_in_expr(expr, old_name, new_name);
        }
        Shown::Apart(parts) => {
            for p in parts {
                rename_route_name_comparisons_in_shown(p, old_name, new_name);
            }
        }
        Shown::Chosen {
            condition,
            then,
            otherwise,
        } => {
            rename_route_name_comparisons_in_expr(condition, old_name, new_name);
            rename_route_name_comparisons_in_shown(then, old_name, new_name);
            rename_route_name_comparisons_in_shown(otherwise, old_name, new_name);
        }
        _ => {}
    }
}

fn rename_route_name_comparisons_in_press(press: &mut Press, old_name: &str, new_name: &str) {
    let args = match press {
        Press::Action { arguments, .. } | Press::Prop { arguments, .. } => arguments,
    };
    for arg in args {
        rename_route_name_comparisons_in_expr(arg, old_name, new_name);
    }
}

fn rename_route_name_comparisons_in_fills(fills: &mut [Fill], old_name: &str, new_name: &str) {
    for fill in fills {
        match fill {
            Fill::Value(expr) => rename_route_name_comparisons_in_expr(expr, old_name, new_name),
            Fill::Action { leading, .. } | Fill::Prop { leading, .. } => {
                for expr in leading {
                    rename_route_name_comparisons_in_expr(expr, old_name, new_name);
                }
            }
            Fill::Request { .. } => {}
        }
    }
}

fn rename_route_name_comparisons_in_view(
    nodes: &mut [ViewNode],
    old_name: &str,
    new_name: &str,
) {
    for node in nodes {
        match node {
            ViewNode::Element(el) => {
                if let Some(disabled) = el.disabled.as_mut() {
                    rename_route_name_comparisons_in_shown(disabled, old_name, new_name);
                }
                for press in [
                    el.press.as_mut(),
                    el.swiperight.as_mut(),
                    el.swipeleft.as_mut(),
                    el.swipeup.as_mut(),
                    el.swipedown.as_mut(),
                    el.animationend.as_mut(),
                    el.animationcue.as_mut(),
                    el.transitionend.as_mut(),
                    el.blur.as_mut(),
                ]
                .into_iter()
                .flatten()
                {
                    rename_route_name_comparisons_in_press(press, old_name, new_name);
                }
                if let Some(overlay) = el.overlay.as_mut()
                    && let Some(dismiss) = overlay.dismiss.as_mut()
                {
                    rename_route_name_comparisons_in_press(dismiss, old_name, new_name);
                }
                if let Some(input) = el.input.as_mut() {
                    if let Some(p) = input.change.as_mut() {
                        rename_route_name_comparisons_in_press(p, old_name, new_name);
                    }
                    if let Some(p) = input.submit.as_mut() {
                        rename_route_name_comparisons_in_press(p, old_name, new_name);
                    }
                }
                if let Some(toggle) = el.toggle.as_mut()
                    && let Some(p) = toggle.change.as_mut()
                {
                    rename_route_name_comparisons_in_press(p, old_name, new_name);
                }
                if let Some(slider) = el.slider.as_mut()
                    && let Some(p) = slider.change.as_mut()
                {
                    rename_route_name_comparisons_in_press(p, old_name, new_name);
                }
                if let Some(select) = el.select.as_mut()
                    && let Some(p) = select.change.as_mut()
                {
                    rename_route_name_comparisons_in_press(p, old_name, new_name);
                }
                if let Some(scroll) = el.scroll.as_mut()
                    && let Some(p) = scroll.change.as_mut()
                {
                    rename_route_name_comparisons_in_press(p, old_name, new_name);
                }
                if let Some(app) = el.app.as_mut() {
                    for ev in &mut app.events {
                        rename_route_name_comparisons_in_press(&mut ev.press, old_name, new_name);
                    }
                }
                rename_route_name_comparisons_in_view(&mut el.children, old_name, new_name);
            }
            ViewNode::Use(used) => {
                rename_route_name_comparisons_in_fills(&mut used.fills, old_name, new_name);
                rename_route_name_comparisons_in_view(&mut used.children, old_name, new_name);
                for sf in &mut used.named_slots {
                    rename_route_name_comparisons_in_view(&mut sf.nodes, old_name, new_name);
                }
                for ov in &mut used.overrides {
                    if let Some(p) = ov.press.as_mut() {
                        rename_route_name_comparisons_in_press(p, old_name, new_name);
                    }
                }
            }
            ViewNode::If {
                condition,
                then,
                otherwise,
                ..
            } => {
                rename_route_name_comparisons_in_expr(condition, old_name, new_name);
                rename_route_name_comparisons_in_view(
                    core::slice::from_mut(then.as_mut()),
                    old_name,
                    new_name,
                );
                if let Some(other) = otherwise {
                    rename_route_name_comparisons_in_view(
                        core::slice::from_mut(other.as_mut()),
                        old_name,
                        new_name,
                    );
                }
            }
            ViewNode::For(rows) => {
                rename_route_name_comparisons_in_expr(&mut rows.list, old_name, new_name);
                rename_route_name_comparisons_in_expr(&mut rows.key, old_name, new_name);
                rename_route_name_comparisons_in_fills(&mut rows.row.fills, old_name, new_name);
                rename_route_name_comparisons_in_view(&mut rows.row.children, old_name, new_name);
                rename_route_name_comparisons_in_view(&mut rows.body, old_name, new_name);
            }
            ViewNode::Match { arm, cases, .. } => {
                rename_route_name_comparisons_in_expr(arm, old_name, new_name);
                for case in cases {
                    rename_route_name_comparisons_in_view(
                        core::slice::from_mut(case.shows.as_mut()),
                        old_name,
                        new_name,
                    );
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
}

fn rename_route_name_comparisons_in_checked(
    checked: &mut Checked,
    old_name: &str,
    new_name: &str,
) {
    for fact in &mut checked.facts {
        rename_route_name_comparisons_in_expr(&mut fact.value, old_name, new_name);
    }
    for func in &mut checked.functions {
        rename_route_name_comparisons_in_expr(&mut func.body, old_name, new_name);
    }
    for steps_decl in &mut checked.steps {
        rename_route_name_comparisons_in_steps(&mut steps_decl.steps, old_name, new_name);
        if let Some(answer) = steps_decl.answer.as_mut() {
            rename_route_name_comparisons_in_expr(answer, old_name, new_name);
        }
    }
    for m in &mut checked.matched {
        if let Some(expr) = m.as_mut() {
            rename_route_name_comparisons_in_expr(expr, old_name, new_name);
        }
    }
    for comp in &mut checked.components {
        for state in &mut comp.states {
            rename_route_name_comparisons_in_expr(&mut state.value, old_name, new_name);
        }
        for derive in &mut comp.derives {
            rename_route_name_comparisons_in_expr(&mut derive.value, old_name, new_name);
        }
        for read in &mut comp.reads {
            for arg in &mut read.arguments {
                rename_route_name_comparisons_in_expr(&mut arg.value, old_name, new_name);
            }
            if let Some(when) = read.when.as_mut() {
                rename_route_name_comparisons_in_expr(when, old_name, new_name);
            }
        }
        for action in &mut comp.actions {
            rename_route_name_comparisons_in_steps(&mut action.steps, old_name, new_name);
        }
        for task in &mut comp.tasks {
            rename_route_name_comparisons_in_expr(&mut task.when, old_name, new_name);
            if let Some(key) = task.key.as_mut() {
                rename_route_name_comparisons_in_expr(key, old_name, new_name);
            }
        }
        if let Some(router) = comp.router.as_mut() {
            for route in &mut router.routes {
                rename_route_name_comparisons_in_fills(&mut route.fills, old_name, new_name);
            }
        }
        rename_route_name_comparisons_in_view(&mut comp.view, old_name, new_name);
        if let Some(animator) = comp.animator.as_mut() {
            for layer in &mut animator.layers {
                for state in &mut layer.states {
                    if let Some(entered) = state.entered.as_mut() {
                        rename_route_name_comparisons_in_press(entered, old_name, new_name);
                    }
                }
            }
        }
    }
}

/// Updates `ShapeField::Copied { src_shape, src_index, field_name }` inside
/// `Call::Shape` expressions when renaming a shape field (for same-shape
/// `..base` spreads) so `summarize_with_symbol_rename` matches `after`.
fn rename_copied_spread_field_in_checked(
    checked: &mut Checked,
    target_shape: checked::ShapeId,
    target_index: usize,
    new_name: &str,
) {
    fn visit_expr(
        expr: &mut Expr,
        target_shape: checked::ShapeId,
        target_index: usize,
        new_name: &str,
    ) {
        match &mut expr.kind {
            ExprKind::Call(Call::Shape { spread, fields, .. }) => {
                if let Some(base) = spread {
                    visit_expr(base, target_shape, target_index, new_name);
                }
                for field in fields {
                    match field {
                        checked::ShapeField::Explicit(e) => {
                            visit_expr(e, target_shape, target_index, new_name);
                        }
                        checked::ShapeField::Copied {
                            src_shape,
                            src_index,
                            field_name,
                        } => {
                            if *src_shape == target_shape && *src_index == target_index {
                                *field_name = new_name.to_owned();
                            }
                        }
                    }
                }
            }
            ExprKind::Call(call) => match call {
                Call::Function { arguments, .. } => {
                    for arg in arguments {
                        visit_expr(&mut arg.value, target_shape, target_index, new_name);
                    }
                }
                Call::Since(of)
                | Call::Valid { of, .. }
                | Call::Problem { of, .. }
                | Call::BuiltinLength(of)
                | Call::BuiltinAbs(of)
                | Call::BuiltinParseInt(of)
                | Call::BuiltinParseNumber(of)
                | Call::BuiltinRound { value: of, .. }
                | Call::BuiltinSum { list: of, .. }
                | Call::BuiltinSortBy { list: of, .. } => {
                    visit_expr(of, target_shape, target_index, new_name);
                }
                Call::BuiltinParseDigits { text, width } => {
                    visit_expr(text, target_shape, target_index, new_name);
                    visit_expr(width, target_shape, target_index, new_name);
                }
                Call::BuiltinMap { list, body, .. }
                | Call::BuiltinFilter { list, body, .. }
                | Call::BuiltinFind { list, body, .. }
                | Call::BuiltinAny { list, body, .. }
                | Call::BuiltinAll { list, body, .. }
                | Call::BuiltinCount { list, body, .. } => {
                    visit_expr(list, target_shape, target_index, new_name);
                    visit_expr(body, target_shape, target_index, new_name);
                }
                Call::TaggedVariant { arguments, .. } => {
                    for arg in arguments {
                        visit_expr(arg, target_shape, target_index, new_name);
                    }
                }
                Call::BuiltinContains { list, value }
                | Call::BuiltinRemove { list, value }
                | Call::BuiltinAppend { list, value }
                | Call::BuiltinToggle { list, value } => {
                    visit_expr(list, target_shape, target_index, new_name);
                    visit_expr(value, target_shape, target_index, new_name);
                }
                Call::Router(RouterCall::Path { values, .. }) => {
                    for v in values {
                        visit_expr(v, target_shape, target_index, new_name);
                    }
                }
                Call::Router(RouterCall::Change { router, place, .. }) => {
                    visit_expr(router, target_shape, target_index, new_name);
                    if let Some(p) = place {
                        visit_expr(p, target_shape, target_index, new_name);
                    }
                }
                Call::Router(RouterCall::Top { router } | RouterCall::Depth { router }) => {
                    visit_expr(router, target_shape, target_index, new_name);
                }
                Call::Router(RouterCall::Query { entry, .. }) => {
                    visit_expr(entry, target_shape, target_index, new_name);
                }
                _ => {}
            },
            ExprKind::Template(parts) => {
                for part in parts {
                    if let Part::Value(v) = part {
                        visit_expr(v, target_shape, target_index, new_name);
                    }
                }
            }
            ExprKind::List(items) => {
                for item in items {
                    visit_expr(item, target_shape, target_index, new_name);
                }
            }
            ExprKind::Field { of, .. }
            | ExprKind::Unwrap(of)
            | ExprKind::Not(of)
            | ExprKind::Negative(of)
            | ExprKind::IsVariant { value: of, .. }
            | ExprKind::Given { value: of, .. }
            | ExprKind::As(of) => visit_expr(of, target_shape, target_index, new_name),
            ExprKind::Index { of, index } => {
                visit_expr(of, target_shape, target_index, new_name);
                visit_expr(index, target_shape, target_index, new_name);
            }
            ExprKind::Binary { left, right, .. } => {
                visit_expr(left, target_shape, target_index, new_name);
                visit_expr(right, target_shape, target_index, new_name);
            }
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                visit_expr(condition, target_shape, target_index, new_name);
                visit_expr(then, target_shape, target_index, new_name);
                visit_expr(otherwise, target_shape, target_index, new_name);
            }
            ExprKind::Match { value, cases } => {
                visit_expr(value, target_shape, target_index, new_name);
                for case in cases {
                    visit_expr(&mut case.value, target_shape, target_index, new_name);
                }
            }
            _ => {}
        }
    }

    fn visit_steps(
        steps: &mut [Step],
        target_shape: checked::ShapeId,
        target_index: usize,
        new_name: &str,
    ) {
        for step in steps {
            match step {
                Step::Assign { value, .. } | Step::Let { value, .. } => {
                    visit_expr(value, target_shape, target_index, new_name);
                }
                Step::If {
                    condition,
                    then,
                    otherwise,
                    ..
                } => {
                    visit_expr(condition, target_shape, target_index, new_name);
                    visit_steps(then, target_shape, target_index, new_name);
                    if let Some(other) = otherwise {
                        visit_steps(other, target_shape, target_index, new_name);
                    }
                }
                Step::Match { subject, cases, .. } => {
                    visit_expr(subject, target_shape, target_index, new_name);
                    for case in cases {
                        visit_steps(&mut case.steps, target_shape, target_index, new_name);
                    }
                }
                Step::SendInto { arguments, .. } | Step::Send { arguments, .. } => {
                    for arg in arguments {
                        visit_expr(&mut arg.value, target_shape, target_index, new_name);
                    }
                }
                Step::Action { arguments, .. } | Step::Prop { arguments, .. } => {
                    for arg in arguments {
                        visit_expr(arg, target_shape, target_index, new_name);
                    }
                }
                Step::Haptic {
                    preset, intensity, ..
                } => {
                    visit_expr(preset, target_shape, target_index, new_name);
                    if let Some(i) = intensity {
                        visit_expr(i, target_shape, target_index, new_name);
                    }
                }
                Step::Request { .. }
                | Step::Clear { .. }
                | Step::Refresh { .. }
                | Step::Fire { .. } => {}
            }
        }
    }

    fn visit_fills(
        fills: &mut [Fill],
        target_shape: checked::ShapeId,
        target_index: usize,
        new_name: &str,
    ) {
        for fill in fills {
            match fill {
                Fill::Value(e) => visit_expr(e, target_shape, target_index, new_name),
                Fill::Action { leading, .. } | Fill::Prop { leading, .. } => {
                    for e in leading {
                        visit_expr(e, target_shape, target_index, new_name);
                    }
                }
                Fill::Request { .. } => {}
            }
        }
    }

    fn visit_press(
        press: &mut Press,
        target_shape: checked::ShapeId,
        target_index: usize,
        new_name: &str,
    ) {
        let args = match press {
            Press::Action { arguments, .. } | Press::Prop { arguments, .. } => arguments,
        };
        for arg in args {
            visit_expr(arg, target_shape, target_index, new_name);
        }
    }

    fn visit_view(
        nodes: &mut [ViewNode],
        target_shape: checked::ShapeId,
        target_index: usize,
        new_name: &str,
    ) {
        for node in nodes {
            match node {
                ViewNode::Element(el) => {
                    for press in [
                        el.press.as_mut(),
                        el.swiperight.as_mut(),
                        el.swipeleft.as_mut(),
                        el.swipeup.as_mut(),
                        el.swipedown.as_mut(),
                        el.animationend.as_mut(),
                        el.animationcue.as_mut(),
                        el.transitionend.as_mut(),
                        el.blur.as_mut(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        visit_press(press, target_shape, target_index, new_name);
                    }
                    visit_view(&mut el.children, target_shape, target_index, new_name);
                }
                ViewNode::Use(used) => {
                    visit_fills(&mut used.fills, target_shape, target_index, new_name);
                    visit_view(&mut used.children, target_shape, target_index, new_name);
                    for sf in &mut used.named_slots {
                        visit_view(&mut sf.nodes, target_shape, target_index, new_name);
                    }
                    for ov in &mut used.overrides {
                        if let Some(p) = ov.press.as_mut() {
                            visit_press(p, target_shape, target_index, new_name);
                        }
                    }
                }
                ViewNode::If {
                    condition,
                    then,
                    otherwise,
                    ..
                } => {
                    visit_expr(condition, target_shape, target_index, new_name);
                    visit_view(
                        core::slice::from_mut(then.as_mut()),
                        target_shape,
                        target_index,
                        new_name,
                    );
                    if let Some(other) = otherwise {
                        visit_view(
                            core::slice::from_mut(other.as_mut()),
                            target_shape,
                            target_index,
                            new_name,
                        );
                    }
                }
                ViewNode::For(rows) => {
                    visit_expr(&mut rows.list, target_shape, target_index, new_name);
                    visit_expr(&mut rows.key, target_shape, target_index, new_name);
                    visit_fills(&mut rows.row.fills, target_shape, target_index, new_name);
                    visit_view(&mut rows.row.children, target_shape, target_index, new_name);
                    visit_view(&mut rows.body, target_shape, target_index, new_name);
                }
                ViewNode::Match { arm, cases, .. } => {
                    visit_expr(arm, target_shape, target_index, new_name);
                    for case in cases {
                        visit_view(
                            core::slice::from_mut(case.shows.as_mut()),
                            target_shape,
                            target_index,
                            new_name,
                        );
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }

    for fact in &mut checked.facts {
        visit_expr(&mut fact.value, target_shape, target_index, new_name);
    }
    for func in &mut checked.functions {
        visit_expr(&mut func.body, target_shape, target_index, new_name);
    }
    for steps_decl in &mut checked.steps {
        visit_steps(&mut steps_decl.steps, target_shape, target_index, new_name);
        if let Some(answer) = steps_decl.answer.as_mut() {
            visit_expr(answer, target_shape, target_index, new_name);
        }
    }
    for comp in &mut checked.components {
        for state in &mut comp.states {
            visit_expr(&mut state.value, target_shape, target_index, new_name);
        }
        for derive in &mut comp.derives {
            visit_expr(&mut derive.value, target_shape, target_index, new_name);
        }
        for read in &mut comp.reads {
            for arg in &mut read.arguments {
                visit_expr(&mut arg.value, target_shape, target_index, new_name);
            }
            if let Some(when) = read.when.as_mut() {
                visit_expr(when, target_shape, target_index, new_name);
            }
        }
        for action in &mut comp.actions {
            visit_steps(&mut action.steps, target_shape, target_index, new_name);
        }
        for task in &mut comp.tasks {
            visit_expr(&mut task.when, target_shape, target_index, new_name);
            if let Some(key) = task.key.as_mut() {
                visit_expr(key, target_shape, target_index, new_name);
            }
        }
        if let Some(router) = comp.router.as_mut() {
            for route in &mut router.routes {
                visit_fills(&mut route.fills, target_shape, target_index, new_name);
            }
        }
        visit_view(&mut comp.view, target_shape, target_index, new_name);
    }
}

impl<'a> Extractor<'a> {
    fn new(checked: &'a Checked) -> Self {
        let mut root_reads_mutation_failure = BTreeSet::new();
        let mut tested_fail_externs = BTreeSet::new();
        let mut mutation_externs: BTreeMap<usize, BTreeSet<checked::ExternId>> = BTreeMap::new();
        let mut read_refreshed_by: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();

        if let Some(root) = checked.components.get(checked.root.0) {
            for m in &root.mutations {
                for &rid in &m.refreshes {
                    read_refreshed_by
                        .entry(rid)
                        .or_default()
                        .insert(m.name.text.clone());
                }
            }
            for test in &root.tests {
                // Exclude production recording `take` declarations from test coverage.
                if test.take {
                    continue;
                }
                for step in &test.steps {
                    if let TestDoes::Fails { ext, .. } = &step.does {
                        tested_fail_externs.insert(*ext);
                    }
                }
            }
            for d in &root.derives {
                collect_mutation_failure_reads(&d.value, &mut root_reads_mutation_failure);
            }
            for r in &root.reads {
                for arg in &r.arguments {
                    collect_mutation_failure_reads(&arg.value, &mut root_reads_mutation_failure);
                }
                if let Some(when) = &r.when {
                    collect_mutation_failure_reads(when, &mut root_reads_mutation_failure);
                }
            }
            for t in &root.tasks {
                collect_mutation_failure_reads(&t.when, &mut root_reads_mutation_failure);
                if let Some(key) = &t.key {
                    collect_mutation_failure_reads(key, &mut root_reads_mutation_failure);
                }
            }
            if let Some(router) = &root.router {
                for route in &router.routes {
                    for fill in &route.fills {
                        if let Fill::Value(expr) = fill {
                            collect_mutation_failure_reads(expr, &mut root_reads_mutation_failure);
                        }
                    }
                }
            }
            for action in &root.actions {
                scan_steps_for_mutations(
                    &action.steps,
                    &mut root_reads_mutation_failure,
                    &mut mutation_externs,
                );
            }
            collect_view_failure_reads(&root.view, &mut root_reads_mutation_failure);
        }

        Self {
            checked,
            root_reads_mutation_failure,
            tested_fail_externs,
            mutation_externs,
            read_refreshed_by,
            entries: BTreeMap::new(),
        }
    }

    fn extract_all(&mut self) {
        let Some(root) = self.checked.components.get(self.checked.root.0) else {
            return;
        };

        // 1. View controls, animator hooks, and route presentation / swipe hooks.
        if let Some(router) = &root.router {
            for route in &router.routes {
                let route_name = route.name.text.clone();
                if let Some(action_idx) = route.presentationend {
                    let target = ResolvedAction::Action {
                        component: self.checked.root,
                        action: action_idx,
                        leading_args: Vec::new(),
                        leading_needs: BTreeSet::new(),
                        prop_env: PropEnv::default(),
                    };
                    let key = format!("route:{route_name}::presentationend");
                    let label = format!("{route_name} / presentationend");
                    let summary = self.summarize_action_entry(
                        key,
                        EntryKind::RouteHook,
                        label,
                        Some(route_name.clone()),
                        Vec::new(),
                        None,
                        Some("presentationend".to_owned()),
                        None,
                        &target,
                        &[],
                        &BTreeSet::new(),
                        &BTreeSet::new(),
                        BTreeMap::new(),
                    );
                    self.entries.insert(summary.key.clone(), summary);
                }
                let child_env =
                    self.build_prop_env(self.checked.root, &PropEnv::default(), &route.fills);

                // Resolve `swipe="<control_id>"` route gesture hooks to their target control's press binding.
                if let SwipeDecl::Control { id, mode } = &route.swipe {
                    self.extract_route_swipe_hook(&route_name, route.component, &child_env, id, *mode);
                }

                let mut visited = BTreeSet::new();
                self.walk_component(
                    &route_name,
                    &[],
                    route.component,
                    &child_env,
                    None,
                    &BTreeSet::new(),
                    &mut visited,
                );
            }
        } else if !root.view.is_empty() {
            let mut visited = BTreeSet::new();
            self.walk_component(
                "<root>",
                &[],
                self.checked.root,
                &PropEnv::default(),
                None,
                &BTreeSet::new(),
                &mut visited,
            );
        }

        // 2. Reactive root resources.
        for (read_idx, read) in root.reads.iter().enumerate() {
            self.extract_root_resource(read_idx, read);
        }

        // 3. Root `on` hearings.
        for hearing in &root.hearings {
            self.extract_hearing(hearing);
        }

        // 4. Root `task` triggers.
        for task in &root.tasks {
            self.extract_task(task);
        }

        // 5. Exported operations.
        self.extract_operations();
    }

    fn extract_route_swipe_hook(
        &mut self,
        route_name: &str,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        control_id: &str,
        mode: primer_plan::SwipeMode,
    ) {
        let Some((found_comp, found_env, press, extra_guards, mut extra_needs)) = self
            .find_control_press_by_id(comp_id, prop_env, control_id, &BTreeSet::new())
        else {
            return;
        };
        let Some((target, call_args, arg_needs)) = self.resolve_press(found_comp, &found_env, &press)
        else {
            return;
        };
        extra_needs.extend(arg_needs);
        let mut meta = BTreeMap::new();
        meta.insert("swipe_control".to_owned(), control_id.to_owned());
        meta.insert("swipe_mode".to_owned(), format!("{mode:?}"));
        let key = format!("route:{route_name}::swipe");
        let label = format!("{route_name} / swipe (#{control_id})");
        let summary = self.summarize_action_entry(
            key,
            EntryKind::RouteHook,
            label,
            Some(route_name.to_owned()),
            Vec::new(),
            Some(format!("#{control_id}")),
            Some("swipe".to_owned()),
            None,
            &target,
            &call_args,
            &extra_guards,
            &extra_needs,
            meta,
        );
        self.entries.insert(summary.key.clone(), summary);
    }

    /// Resolves a route's `swipe="<id>"` strictly within the page component's
    /// own control namespace (its own elements, `if`/`match` branches, and
    /// slot content passed to child `Use` sites), matching
    /// `check/router.rs::controls_of` and `emit/mod.rs::swipe_rows` by
    /// excluding nested component bodies and `for` rows.
    fn find_control_press_by_id(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        target_id: &str,
        guards: &BTreeSet<String>,
    ) -> Option<(ComponentId, PropEnv, Press, BTreeSet<String>, BTreeSet<String>)> {
        let comp = self.checked.components.get(comp_id.0)?;
        self.find_control_press_in_nodes(comp_id, prop_env, &comp.view, target_id, guards)
    }

    fn find_control_press_in_nodes(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        nodes: &[ViewNode],
        target_id: &str,
        guards: &BTreeSet<String>,
    ) -> Option<(ComponentId, PropEnv, Press, BTreeSet<String>, BTreeSet<String>)> {
        for node in nodes {
            match node {
                ViewNode::Element(el) => {
                    if el.id.as_ref().is_some_and(|id| id.text == target_id)
                        && let Some(press) = &el.press
                    {
                        let mut g = guards.clone();
                        let mut needs = BTreeSet::new();
                        if let Some(disabled) = &el.disabled {
                            let fp = self.norm_shown(comp_id, prop_env, disabled);
                            g.insert(format!("disabled({fp})"));
                            self.collect_shown_resource_needs(comp_id, prop_env, disabled, &mut needs);
                        }
                        return Some((comp_id, prop_env.clone(), press.clone(), g, needs));
                    }
                    if let Some(found) = self.find_control_press_in_nodes(
                        comp_id,
                        prop_env,
                        &el.children,
                        target_id,
                        guards,
                    ) {
                        return Some(found);
                    }
                }
                ViewNode::Use(used) => {
                    if used.id.as_ref().is_some_and(|id| id.text == target_id)
                        && let Some(press) = used
                            .overrides
                            .iter()
                            .rev()
                            .find(|ov| ov.target.text == words::ROOT)
                            .and_then(|ov| ov.press.as_ref())
                    {
                        return Some((comp_id, prop_env.clone(), press.clone(), guards.clone(), BTreeSet::new()));
                    }
                    // Only search slot children authored inside the page itself;
                    // do NOT descend into the child component's implementation.
                    if let Some(found) = self.find_control_press_in_nodes(
                        comp_id,
                        prop_env,
                        &used.children,
                        target_id,
                        guards,
                    ) {
                        return Some(found);
                    }
                    for sf in &used.named_slots {
                        if let Some(found) = self.find_control_press_in_nodes(
                            comp_id,
                            prop_env,
                            &sf.nodes,
                            target_id,
                            guards,
                        ) {
                            return Some(found);
                        }
                    }
                }
                ViewNode::If {
                    condition,
                    then,
                    otherwise,
                    ..
                } => {
                    let cond_fp = self.norm_expr(comp_id, prop_env, condition);
                    let mut then_g = guards.clone();
                    then_g.insert(format!("view_if({cond_fp})"));
                    if let Some(found) = self.find_control_press_in_nodes(
                        comp_id,
                        prop_env,
                        core::slice::from_ref(then.as_ref()),
                        target_id,
                        &then_g,
                    ) {
                        return Some(found);
                    }
                    if let Some(other) = otherwise {
                        let mut else_g = guards.clone();
                        else_g.insert(format!("view_else({cond_fp})"));
                        if let Some(found) = self.find_control_press_in_nodes(
                            comp_id,
                            prop_env,
                            core::slice::from_ref(other.as_ref()),
                            target_id,
                            &else_g,
                        ) {
                            return Some(found);
                        }
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let arm_fp = self.norm_expr(comp_id, prop_env, arm);
                    for (idx, case) in cases.iter().enumerate() {
                        let mut case_g = guards.clone();
                        case_g.insert(format!("view_match({arm_fp}#{idx})"));
                        if let Some(found) = self.find_control_press_in_nodes(
                            comp_id,
                            prop_env,
                            core::slice::from_ref(case.shows.as_ref()),
                            target_id,
                            &case_g,
                        ) {
                            return Some(found);
                        }
                    }
                }
                ViewNode::For(_) | ViewNode::Children { .. } => {}
            }
        }
        None
    }

    fn build_prop_env(
        &self,
        caller_comp: ComponentId,
        caller_env: &PropEnv,
        fills: &[Fill],
    ) -> PropEnv {
        let mut env = PropEnv::default();
        for (prop_idx, fill) in fills.iter().enumerate() {
            match fill {
                Fill::Value(expr) => {
                    let fp = self.norm_expr(caller_comp, caller_env, expr);
                    env.values.insert(prop_idx, fp);
                    let mut needs = BTreeSet::new();
                    self.collect_expr_resource_needs(caller_comp, caller_env, expr, &mut needs);
                    if !needs.is_empty() {
                        env.value_needs.insert(prop_idx, needs);
                    }
                }
                Fill::Action {
                    action, leading, ..
                } => {
                    let leading_args: Vec<String> = leading
                        .iter()
                        .map(|e| self.norm_expr(caller_comp, caller_env, e))
                        .collect();
                    let mut leading_needs = BTreeSet::new();
                    for e in leading {
                        self.collect_expr_resource_needs(
                            caller_comp,
                            caller_env,
                            e,
                            &mut leading_needs,
                        );
                    }
                    env.actions.insert(
                        prop_idx,
                        ResolvedAction::Action {
                            component: caller_comp,
                            action: *action,
                            leading_args,
                            leading_needs,
                            prop_env: caller_env.clone(),
                        },
                    );
                }
                Fill::Prop { prop, leading, .. } => {
                    if let Some(parent_action) = caller_env.actions.get(prop) {
                        let extra: Vec<String> = leading
                            .iter()
                            .map(|e| self.norm_expr(caller_comp, caller_env, e))
                            .collect();
                        let mut extra_needs = BTreeSet::new();
                        for e in leading {
                            self.collect_expr_resource_needs(
                                caller_comp,
                                caller_env,
                                e,
                                &mut extra_needs,
                            );
                        }
                        let resolved = match parent_action {
                            ResolvedAction::Action {
                                component,
                                action,
                                leading_args,
                                leading_needs,
                                prop_env,
                            } => {
                                let mut combined = leading_args.clone();
                                combined.extend(extra);
                                let mut combined_needs = leading_needs.clone();
                                combined_needs.extend(extra_needs);
                                ResolvedAction::Action {
                                    component: *component,
                                    action: *action,
                                    leading_args: combined,
                                    leading_needs: combined_needs,
                                    prop_env: prop_env.clone(),
                                }
                            }
                            ResolvedAction::Request(req) => ResolvedAction::Request(req.clone()),
                        };
                        env.actions.insert(prop_idx, resolved);
                    }
                }
                Fill::Request { request, .. } => {
                    env.actions
                        .insert(prop_idx, ResolvedAction::Request(request.clone()));
                }
            }
        }
        env
    }

    fn walk_component(
        &mut self,
        route_name: &str,
        use_site_path: &[String],
        comp_id: ComponentId,
        prop_env: &PropEnv,
        slot_env: Option<&DiffSlotEnv<'_, 'a>>,
        view_guards: &BTreeSet<String>,
        visited: &mut BTreeSet<ComponentId>,
    ) {
        if !visited.insert(comp_id) {
            return;
        }
        let Some(comp) = self.checked.components.get(comp_id.0) else {
            visited.remove(&comp_id);
            return;
        };

        let mut tag_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut use_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut for_count: usize = 0;

        self.walk_nodes(
            route_name,
            use_site_path,
            comp_id,
            prop_env,
            slot_env,
            &comp.view,
            view_guards,
            &mut tag_counts,
            &mut use_counts,
            &mut for_count,
            visited,
        );

        // Animator `entered` callbacks on this component instance.
        if let Some(animator) = &comp.animator {
            for layer in &animator.layers {
                for state in &layer.states {
                    if let Some(press) = &state.entered {
                        let control_key =
                            format!("animator/{}/{}", layer.name.text, state.name.text);
                        self.record_press(
                            route_name,
                            use_site_path,
                            comp_id,
                            prop_env,
                            EntryKind::AnimatorHook,
                            &control_key,
                            "entered",
                            None,
                            press,
                            view_guards,
                            &BTreeSet::new(),
                        );
                    }
                }
            }
        }

        visited.remove(&comp_id);
    }

    fn eval_has_slot_bool(expr: &Expr, filled_slots: &BTreeSet<Option<String>>, depth: usize) -> Option<bool> {
        let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
        checked::eval_slot_bool(expr, &lookup, None, depth)
    }

    fn reachable_has_slot_arms(
        arm: &Expr,
        num_cases: usize,
        filled_slots: &BTreeSet<Option<String>>,
        depth: usize,
    ) -> checked::SlotArms {
        let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
        checked::reachable_slot_arms(arm, num_cases, &lookup, None, depth)
    }

    fn node_survives_slots(
        node: &ViewNode,
        prop_env: &PropEnv,
        slot_env: Option<&DiffSlotEnv<'_, '_>>,
        depth: usize,
    ) -> bool {
        if depth > 16 {
            return true;
        }
        match node {
            ViewNode::Children { slot, fallback, .. } => {
                let key = slot.as_ref().map(|n| n.text.clone());
                slot_env.is_some_and(|env| env.fills.contains_key(&key))
                    || Self::slot_fill_is_active(fallback, prop_env, slot_env, depth.saturating_add(1))
            }
            ViewNode::If { condition, then, otherwise, .. } => {
                match Self::eval_has_slot_bool(condition, &prop_env.filled_slots, depth.saturating_add(1)) {
                    Some(true) => Self::node_survives_slots(then, prop_env, slot_env, depth.saturating_add(1)),
                    Some(false) => otherwise
                        .as_deref()
                        .is_some_and(|o| Self::node_survives_slots(o, prop_env, slot_env, depth.saturating_add(1))),
                    None => {
                        Self::node_survives_slots(then, prop_env, slot_env, depth.saturating_add(1))
                            || otherwise
                                .as_deref()
                                .is_some_and(|o| Self::node_survives_slots(o, prop_env, slot_env, depth.saturating_add(1)))
                    }
                }
            }
            ViewNode::Match { arm, cases, .. } => {
                let reachable = Self::reachable_has_slot_arms(arm, cases.len(), &prop_env.filled_slots, depth.saturating_add(1));
                cases
                    .iter()
                    .enumerate()
                    .any(|(i, c)| reachable.contains(i) && Self::node_survives_slots(&c.shows, prop_env, slot_env, depth.saturating_add(1)))
            }
            _ => true,
        }
    }

    fn slot_fill_is_active(
        nodes: &[ViewNode],
        prop_env: &PropEnv,
        slot_env: Option<&DiffSlotEnv<'_, '_>>,
        depth: usize,
    ) -> bool {
        nodes
            .iter()
            .any(|node| Self::node_survives_slots(node, prop_env, slot_env, depth))
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_nodes(
        &mut self,
        route_name: &str,
        use_site_path: &[String],
        comp_id: ComponentId,
        prop_env: &PropEnv,
        slot_env: Option<&DiffSlotEnv<'_, 'a>>,
        nodes: &'a [ViewNode],
        view_guards: &BTreeSet<String>,
        tag_counts: &mut BTreeMap<String, usize>,
        use_counts: &mut BTreeMap<String, usize>,
        for_count: &mut usize,
        visited: &mut BTreeSet<ComponentId>,
    ) {
        for node in nodes {
            match node {
                ViewNode::Element(el) => {
                    self.walk_element(
                        route_name,
                        use_site_path,
                        comp_id,
                        prop_env,
                        slot_env,
                        el,
                        view_guards,
                        tag_counts,
                        use_counts,
                        for_count,
                        visited,
                    );
                }
                ViewNode::Use(used) => {
                    self.walk_use(
                        route_name,
                        use_site_path,
                        comp_id,
                        prop_env,
                        slot_env,
                        used,
                        view_guards,
                        tag_counts,
                        use_counts,
                        for_count,
                        visited,
                    );
                }
                ViewNode::If {
                    condition,
                    then,
                    otherwise,
                    ..
                } => {
                    if let Some(const_val) = Self::eval_has_slot_bool(condition, &prop_env.filled_slots, 0) {
                        if const_val {
                            self.walk_nodes(
                                route_name,
                                use_site_path,
                                comp_id,
                                prop_env,
                                slot_env,
                                core::slice::from_ref(then.as_ref()),
                                view_guards,
                                tag_counts,
                                use_counts,
                                for_count,
                                visited,
                            );
                        } else if let Some(other) = otherwise {
                            self.walk_nodes(
                                route_name,
                                use_site_path,
                                comp_id,
                                prop_env,
                                slot_env,
                                core::slice::from_ref(other.as_ref()),
                                view_guards,
                                tag_counts,
                                use_counts,
                                for_count,
                                visited,
                            );
                        }
                        continue;
                    }
                    let cond_fp = self.norm_expr(comp_id, prop_env, condition);
                    let mut then_guards = view_guards.clone();
                    then_guards.insert(format!("view_if({cond_fp})"));
                    self.walk_nodes(
                        route_name,
                        use_site_path,
                        comp_id,
                        prop_env,
                        slot_env,
                        core::slice::from_ref(then.as_ref()),
                        &then_guards,
                        tag_counts,
                        use_counts,
                        for_count,
                        visited,
                    );
                    if let Some(other) = otherwise {
                        let mut else_guards = view_guards.clone();
                        else_guards.insert(format!("view_else({cond_fp})"));
                        self.walk_nodes(
                            route_name,
                            use_site_path,
                            comp_id,
                            prop_env,
                            slot_env,
                            core::slice::from_ref(other.as_ref()),
                            &else_guards,
                            tag_counts,
                            use_counts,
                            for_count,
                            visited,
                        );
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let reachable = Self::reachable_has_slot_arms(arm, cases.len(), &prop_env.filled_slots, 0);
                    if reachable.is_empty() {
                        continue;
                    }
                    if let Some(only) = reachable.unconditional_single()
                        && let Some(case) = cases.get(only)
                    {
                        self.walk_nodes(
                            route_name,
                            use_site_path,
                            comp_id,
                            prop_env,
                            slot_env,
                            core::slice::from_ref(case.shows.as_ref()),
                            view_guards,
                            tag_counts,
                            use_counts,
                            for_count,
                            visited,
                        );
                        continue;
                    }
                    let arm_fp = self.norm_expr(comp_id, prop_env, arm);
                    for (case_idx, case) in cases.iter().enumerate() {
                        if !reachable.contains(case_idx) {
                            continue;
                        }
                        let mut case_guards = view_guards.clone();
                        case_guards.insert(format!("view_match({arm_fp}#{case_idx})"));
                        self.walk_nodes(
                            route_name,
                            use_site_path,
                            comp_id,
                            prop_env,
                            slot_env,
                            core::slice::from_ref(case.shows.as_ref()),
                            &case_guards,
                            tag_counts,
                            use_counts,
                            for_count,
                            visited,
                        );
                    }
                }
                ViewNode::For(for_decl) => {
                    let ord = *for_count;
                    *for_count = for_count.saturating_add(1);
                    let mut next_path = use_site_path.to_vec();
                    next_path.push(format!("for[{ord}]"));
                    let list_fp = self.norm_expr(comp_id, prop_env, &for_decl.list);
                    let mut row_guards = view_guards.clone();
                    row_guards.insert(format!("for({list_fp})"));
                    if for_decl.inline {
                        let mut inner_tags = BTreeMap::new();
                        let mut inner_uses = BTreeMap::new();
                        let mut inner_for = 0usize;
                        self.walk_nodes(
                            route_name,
                            &next_path,
                            comp_id,
                            prop_env,
                            slot_env,
                            &for_decl.body,
                            &row_guards,
                            &mut inner_tags,
                            &mut inner_uses,
                            &mut inner_for,
                            visited,
                        );
                    } else {
                        let mut inner_tags = BTreeMap::new();
                        let mut inner_uses = BTreeMap::new();
                        let mut inner_for = 0usize;
                        self.walk_use(
                            route_name,
                            &next_path,
                            comp_id,
                            prop_env,
                            slot_env,
                            &for_decl.row,
                            &row_guards,
                            &mut inner_tags,
                            &mut inner_uses,
                            &mut inner_for,
                            visited,
                        );
                    }
                }
                ViewNode::Children { slot, fallback, .. } => {
                    let slot_key = slot.as_ref().map(|n| n.text.clone());
                    if let Some(env) = slot_env
                        && env.slot_depth < 32
                        && let Some(&fill_nodes) = env.fills.get(&slot_key)
                    {
                        let slot_seg = match &slot_key {
                            Some(name) => format!("slot:{name}"),
                            None => "slot".to_owned(),
                        };
                        let mut slot_path = use_site_path.to_vec();
                        slot_path.push(slot_seg);
                        let mut fill_tags = BTreeMap::new();
                        let mut fill_uses = BTreeMap::new();
                        let mut fill_for = 0usize;
                        let mut fill_visited = env.caller_visited.clone();
                        self.walk_nodes(
                            route_name,
                            &slot_path,
                            env.caller_comp,
                            env.caller_prop_env,
                            env.caller_slot_env,
                            fill_nodes,
                            view_guards,
                            &mut fill_tags,
                            &mut fill_uses,
                            &mut fill_for,
                            &mut fill_visited,
                        );
                    } else if !fallback.is_empty() {
                        self.walk_nodes(
                            route_name,
                            use_site_path,
                            comp_id,
                            prop_env,
                            slot_env,
                            fallback,
                            view_guards,
                            tag_counts,
                            use_counts,
                            for_count,
                            visited,
                        );
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_use(
        &mut self,
        route_name: &str,
        use_site_path: &[String],
        comp_id: ComponentId,
        prop_env: &PropEnv,
        slot_env: Option<&DiffSlotEnv<'_, 'a>>,
        used: &'a UseDecl,
        view_guards: &BTreeSet<String>,
        tag_counts: &mut BTreeMap<String, usize>,
        use_counts: &mut BTreeMap<String, usize>,
        for_count: &mut usize,
        visited: &mut BTreeSet<ComponentId>,
    ) {
        let segment = match &used.id {
            Some(id) => format!("#{}", id.text),
            None => {
                let count = use_counts.entry(used.name.text.clone()).or_insert(0);
                let ord = *count;
                *count = count.saturating_add(1);
                format!("{}[{ord}]", used.name.text)
            }
        };
        let mut child_path = use_site_path.to_vec();
        child_path.push(segment);
        let mut child_env = self.build_prop_env(comp_id, prop_env, &used.fills);
        let mut fills: BTreeMap<Option<String>, &'a [ViewNode]> = BTreeMap::new();
        if Self::slot_fill_is_active(&used.children, prop_env, slot_env, 0) {
            fills.insert(None, used.children.as_slice());
        }
        for slot_fill in &used.named_slots {
            if Self::slot_fill_is_active(&slot_fill.nodes, prop_env, slot_env, 0) {
                fills.insert(Some(slot_fill.name.text.clone()), slot_fill.nodes.as_slice());
            }
        }
        child_env.filled_slots = fills.keys().cloned().collect();
        // Order matches `emit/slots.rs`: inner `used.overrides` apply first,
        // then forwarded outer overrides apply after and win on collision.
        let mut child_overrides: Vec<ActiveOverride<'a>> = Vec::new();
        for ov in &used.overrides {
            child_overrides.push(ActiveOverride {
                target: ov.target.text.clone(),
                caller_comp: comp_id,
                caller_prop_env: prop_env.clone(),
                ov,
            });
        }
        if let Some(env) = slot_env {
            let is_root = env.root_span == Some(used.span);
            for ao in &env.overrides {
                if is_root && ao.target == words::ROOT {
                    child_overrides.push(ao.clone());
                } else if let Some(id) = &used.id {
                    if ao.target == id.text {
                        let mut fwd = ao.clone();
                        fwd.target = words::ROOT.to_owned();
                        child_overrides.push(fwd);
                    } else if let Some(rest) = ao
                        .target
                        .strip_prefix(id.text.as_str())
                        .and_then(|s| s.strip_prefix('.'))
                    {
                        let mut fwd = ao.clone();
                        fwd.target = rest.to_owned();
                        child_overrides.push(fwd);
                    }
                }
            }
        }
        let target_root_span = self
            .checked
            .components
            .get(used.component.0)
            .filter(|c| c.view.len() == 1)
            .map(|c| c.view[0].span());
        let child_slot_env = DiffSlotEnv {
            caller_comp: comp_id,
            caller_prop_env: prop_env,
            caller_slot_env: slot_env,
            caller_visited: visited.clone(),
            slot_depth: slot_env.map_or(0, |e| e.slot_depth.saturating_add(1)),
            fills,
            overrides: child_overrides,
            root_span: target_root_span,
        };
        self.walk_component(
            route_name,
            &child_path,
            used.component,
            &child_env,
            Some(&child_slot_env),
            view_guards,
            visited,
        );
        let _ = (tag_counts, for_count);
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_element(
        &mut self,
        route_name: &str,
        use_site_path: &[String],
        comp_id: ComponentId,
        prop_env: &PropEnv,
        slot_env: Option<&DiffSlotEnv<'_, 'a>>,
        el: &'a ElementDecl,
        view_guards: &BTreeSet<String>,
        tag_counts: &mut BTreeMap<String, usize>,
        use_counts: &mut BTreeMap<String, usize>,
        for_count: &mut usize,
        visited: &mut BTreeSet<ComponentId>,
    ) {
        let control_key = match &el.id {
            Some(id) => format!("#{}", id.text),
            None => {
                let count = tag_counts.entry(el.tag.text.clone()).or_insert(0);
                let ord = *count;
                *count = count.saturating_add(1);
                format!("{}[{ord}]", el.tag.text)
            }
        };
        let text_hint = static_text_hint_with_overrides(el, slot_env);
        let mut effective_override_press: Option<(ComponentId, &PropEnv, &Press)> = None;
        if let Some(env) = slot_env {
            let is_root = env.root_span == Some(el.span);
            for ao in &env.overrides {
                let matched = (is_root && ao.target == words::ROOT)
                    || el.id.as_ref().is_some_and(|id| ao.target == id.text);
                if matched && let Some(p) = &ao.ov.press {
                    effective_override_press = Some((ao.caller_comp, &ao.caller_prop_env, p));
                }
            }
        }

        // Include `disabled=` expression in control guards and collect any
        // resource-read needs it introduces.
        let mut control_guards = view_guards.clone();
        let mut control_needs = BTreeSet::new();
        if let Some(disabled) = &el.disabled {
            let fp = self.norm_shown(comp_id, prop_env, disabled);
            control_guards.insert(format!("disabled({fp})"));
            self.collect_shown_resource_needs(comp_id, prop_env, disabled, &mut control_needs);
        }

        let mut bindings: Vec<(String, &Press)> = Vec::new();
        if let Some(p) = &el.press {
            bindings.push(("press".to_owned(), p));
        }
        if let Some(p) = &el.swiperight {
            bindings.push(("swiperight".to_owned(), p));
        }
        if let Some(p) = &el.swipeleft {
            bindings.push(("swipeleft".to_owned(), p));
        }
        if let Some(p) = &el.swipeup {
            bindings.push(("swipeup".to_owned(), p));
        }
        if let Some(p) = &el.swipedown {
            bindings.push(("swipedown".to_owned(), p));
        }
        if let Some(p) = &el.animationend {
            bindings.push(("animationend".to_owned(), p));
        }
        if let Some(p) = &el.animationcue {
            bindings.push(("animationcue".to_owned(), p));
        }
        if let Some(p) = &el.transitionend {
            bindings.push(("transitionend".to_owned(), p));
        }
        if let Some(p) = &el.blur {
            bindings.push(("blur".to_owned(), p));
        }
        if let Some(ov) = &el.overlay
            && let Some(p) = &ov.dismiss
        {
            bindings.push(("dismiss".to_owned(), p));
        }
        if let Some(scroll) = &el.scroll
            && let Some(p) = &scroll.change
        {
            bindings.push(("change".to_owned(), p));
        }
        if let Some(input) = &el.input {
            if let Some(p) = &input.change {
                bindings.push(("change".to_owned(), p));
            }
            if let Some(p) = &input.submit {
                bindings.push(("submit".to_owned(), p));
            }
        }
        if let Some(toggle) = &el.toggle
            && let Some(p) = &toggle.change
        {
            bindings.push(("change".to_owned(), p));
        }
        if let Some(slider) = &el.slider
            && let Some(p) = &slider.change
        {
            bindings.push(("change".to_owned(), p));
        }
        if let Some(select) = &el.select
            && let Some(p) = &select.change
        {
            bindings.push(("change".to_owned(), p));
        }
        if let Some(video) = &el.video {
            if let Some(p) = &video.ended {
                bindings.push(("ended".to_owned(), p));
            }
            if let Some(p) = &video.pause {
                bindings.push(("pause".to_owned(), p));
            }
            if let Some(p) = &video.playing {
                bindings.push(("playing".to_owned(), p));
            }
            if let Some(p) = &video.timeupdate {
                bindings.push(("timeupdate".to_owned(), p));
            }
            if let Some(p) = &video.durationchange {
                bindings.push(("durationchange".to_owned(), p));
            }
        }
        if let Some(canvas) = &el.canvas {
            for ev in &canvas.events {
                if let Some(p) = &ev.action {
                    bindings.push((ev.name.clone(), p));
                }
            }
        }
        if let Some(scene3d) = &el.scene3d {
            for ev in &scene3d.events {
                if let Some(p) = &ev.action {
                    bindings.push((ev.name.clone(), p));
                }
            }
        }
        if let Some(app) = &el.app {
            for ev in &app.events {
                bindings.push((ev.attr_name.clone(), &ev.press));
            }
        }

        for (binding_name, press) in bindings {
            self.record_press(
                route_name,
                use_site_path,
                comp_id,
                prop_env,
                EntryKind::ViewControl,
                &control_key,
                &binding_name,
                text_hint.as_deref(),
                press,
                &control_guards,
                &control_needs,
            );
        }
        if let Some((ov_comp, ov_prop_env, press)) = effective_override_press {
            self.record_press(
                route_name,
                use_site_path,
                ov_comp,
                ov_prop_env,
                EntryKind::ViewControl,
                &control_key,
                "press",
                text_hint.as_deref(),
                press,
                &control_guards,
                &control_needs,
            );
        }

        if let Some(svg) = &el.svg {
            let mut svg_tags = BTreeMap::new();
            for part in &svg.parts {
                self.walk_svg_part(
                    route_name,
                    use_site_path,
                    comp_id,
                    prop_env,
                    &control_key,
                    part,
                    view_guards,
                    &mut svg_tags,
                );
            }
        }

        self.walk_nodes(
            route_name,
            use_site_path,
            comp_id,
            prop_env,
            slot_env,
            &el.children,
            view_guards,
            tag_counts,
            use_counts,
            for_count,
            visited,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_svg_part(
        &mut self,
        route_name: &str,
        use_site_path: &[String],
        comp_id: ComponentId,
        prop_env: &PropEnv,
        parent_key: &str,
        part: &ElementDecl,
        view_guards: &BTreeSet<String>,
        svg_tags: &mut BTreeMap<String, usize>,
    ) {
        let part_seg = match &part.id {
            Some(id) => format!("#{}", id.text),
            None => {
                let count = svg_tags.entry(part.tag.text.clone()).or_insert(0);
                let ord = *count;
                *count = count.saturating_add(1);
                format!("{}[{ord}]", part.tag.text)
            }
        };
        let key = format!("{parent_key}/{part_seg}");
        if let Some(p) = &part.animationend {
            self.record_press(
                route_name,
                use_site_path,
                comp_id,
                prop_env,
                EntryKind::ViewControl,
                &key,
                "animationend",
                None,
                p,
                view_guards,
                &BTreeSet::new(),
            );
        }
        if let Some(svg_part) = &part.part {
            let mut child_tags = BTreeMap::new();
            for nested in &svg_part.parts {
                self.walk_svg_part(
                    route_name,
                    use_site_path,
                    comp_id,
                    prop_env,
                    &key,
                    nested,
                    view_guards,
                    &mut child_tags,
                );
            }
        }
    }

    fn resolve_press(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        press: &Press,
    ) -> Option<(ResolvedAction, Vec<String>, BTreeSet<String>)> {
        match press {
            Press::Action {
                action, arguments, ..
            } => {
                let args: Vec<String> = arguments
                    .iter()
                    .map(|e| self.norm_expr(comp_id, prop_env, e))
                    .collect();
                let mut arg_needs = BTreeSet::new();
                for e in arguments {
                    self.collect_expr_resource_needs(comp_id, prop_env, e, &mut arg_needs);
                }
                Some((
                    ResolvedAction::Action {
                        component: comp_id,
                        action: *action,
                        leading_args: Vec::new(),
                        leading_needs: BTreeSet::new(),
                        prop_env: prop_env.clone(),
                    },
                    args,
                    arg_needs,
                ))
            }
            Press::Prop {
                prop, arguments, ..
            } => {
                let resolved = prop_env.actions.get(prop).cloned()?;
                let args: Vec<String> = arguments
                    .iter()
                    .map(|e| self.norm_expr(comp_id, prop_env, e))
                    .collect();
                let mut arg_needs = BTreeSet::new();
                for e in arguments {
                    self.collect_expr_resource_needs(comp_id, prop_env, e, &mut arg_needs);
                }
                Some((resolved, args, arg_needs))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_press(
        &mut self,
        route_name: &str,
        use_site_path: &[String],
        comp_id: ComponentId,
        prop_env: &PropEnv,
        kind: EntryKind,
        control_key: &str,
        binding_name: &str,
        text_hint: Option<&str>,
        press: &Press,
        view_guards: &BTreeSet<String>,
        extra_needs: &BTreeSet<String>,
    ) {
        let Some((target, call_args, arg_needs)) = self.resolve_press(comp_id, prop_env, press)
        else {
            return;
        };
        let mut combined_needs = extra_needs.clone();
        combined_needs.extend(arg_needs);

        let path_joined = use_site_path.join("/");
        let key = if path_joined.is_empty() {
            format!("view:{route_name}::{control_key}::{binding_name}")
        } else {
            format!("view:{route_name}::{path_joined}/{control_key}::{binding_name}")
        };
        let mut label = if path_joined.is_empty() {
            format!("{route_name} -> {control_key} / {binding_name}")
        } else {
            format!("{route_name} -> {path_joined}/{control_key} / {binding_name}")
        };
        if let Some(hint) = text_hint {
            let _ = write!(label, " ({hint})");
        }

        let summary = self.summarize_action_entry(
            key,
            kind,
            label,
            Some(route_name.to_owned()),
            use_site_path.to_vec(),
            Some(control_key.to_owned()),
            Some(binding_name.to_owned()),
            text_hint.map(str::to_owned),
            &target,
            &call_args,
            view_guards,
            &combined_needs,
            BTreeMap::new(),
        );
        self.entries.insert(summary.key.clone(), summary);
    }

    #[allow(clippy::too_many_arguments)]
    fn summarize_action_entry(
        &self,
        key: String,
        kind: EntryKind,
        label: String,
        route: Option<String>,
        use_site_path: Vec<String>,
        control_key: Option<String>,
        binding_name: Option<String>,
        text_hint: Option<String>,
        target: &ResolvedAction,
        call_args: &[String],
        initial_guards: &BTreeSet<String>,
        initial_needs: &BTreeSet<String>,
        extra_meta: BTreeMap<String, String>,
    ) -> EntrySummary {
        let mut acc = ActionAcc::default();
        acc.guards.extend(initial_guards.iter().cloned());
        acc.needs.extend(initial_needs.iter().cloned());
        let mut visited_actions = BTreeSet::new();
        let mut visited_steps = BTreeSet::new();
        let mut branch_path = Vec::new();
        self.walk_resolved_action(
            target,
            call_args,
            &mut Vec::new(),
            &mut branch_path,
            &mut visited_actions,
            &mut visited_steps,
            &mut acc,
        );
        acc.into_entry(
            key,
            kind,
            label,
            route,
            use_site_path,
            control_key,
            binding_name,
            text_hint,
            extra_meta,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_resolved_action(
        &self,
        target: &ResolvedAction,
        call_args: &[String],
        witness: &mut Vec<String>,
        branch_path: &mut Vec<String>,
        visited_actions: &mut BTreeSet<(ComponentId, usize)>,
        visited_steps: &mut BTreeSet<usize>,
        acc: &mut ActionAcc,
    ) {
        match target {
            ResolvedAction::Request(Request::Exit) => {
                acc.metadata.insert("exit".to_owned(), "true".to_owned());
                record_branch_effect(branch_path, "exit", acc);
            }
            ResolvedAction::Action {
                component,
                action,
                leading_args,
                leading_needs,
                prop_env,
            } => {
                acc.needs.extend(leading_needs.iter().cloned());
                let mut combined_args = leading_args.clone();
                combined_args.extend(call_args.iter().cloned());
                self.walk_action(
                    *component,
                    *action,
                    prop_env,
                    &combined_args,
                    witness,
                    branch_path,
                    visited_actions,
                    visited_steps,
                    acc,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_action(
        &self,
        comp_id: ComponentId,
        action_idx: usize,
        prop_env: &PropEnv,
        bound_params: &[String],
        witness: &mut Vec<String>,
        branch_path: &mut Vec<String>,
        visited_actions: &mut BTreeSet<(ComponentId, usize)>,
        visited_steps: &mut BTreeSet<usize>,
        acc: &mut ActionAcc,
    ) {
        let Some(comp) = self.checked.components.get(comp_id.0) else {
            return;
        };
        let Some(action) = comp.actions.get(action_idx) else {
            return;
        };
        if !visited_actions.insert((comp_id, action_idx)) {
            return;
        }
        let action_label = if comp.root {
            action.name.text.clone()
        } else {
            format!("{}.{}", comp.name.text, action.name.text)
        };
        witness.push(action_label);

        for cap in &action.needs {
            acc.needs.insert(cap.clone());
        }

        let mut local_bindings: BTreeMap<usize, String> = BTreeMap::new();
        self.walk_steps(
            comp_id,
            action,
            prop_env,
            bound_params,
            &mut local_bindings,
            &action.steps,
            witness,
            branch_path,
            visited_actions,
            visited_steps,
            acc,
        );

        witness.pop();
        visited_actions.remove(&(comp_id, action_idx));
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_steps(
        &self,
        comp_id: ComponentId,
        action: &ActionDecl,
        prop_env: &PropEnv,
        bound_params: &[String],
        locals: &mut BTreeMap<usize, String>,
        steps: &[Step],
        witness: &mut Vec<String>,
        branch_path: &mut Vec<String>,
        visited_actions: &mut BTreeSet<(ComponentId, usize)>,
        visited_steps: &mut BTreeSet<usize>,
        acc: &mut ActionAcc,
    ) {
        let Some(comp) = self.checked.components.get(comp_id.0) else {
            return;
        };
        for step in steps {
            match step {
                Step::Assign { state, value, .. } => {
                    if let Some(st) = comp.states.get(*state) {
                        let name = if comp.root {
                            st.name.text.clone()
                        } else {
                            format!("{}.{}", comp.name.text, st.name.text)
                        };
                        acc.state_writes.insert(name.clone());
                        record_branch_effect(branch_path, &format!("write({name})"), acc);
                    }
                    self.collect_nav_ops(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        value,
                        branch_path,
                        acc,
                    );
                    self.collect_expr_resource_needs(comp_id, prop_env, value, &mut acc.needs);
                }
                Step::If {
                    condition,
                    then,
                    otherwise,
                    ..
                } => {
                    if let Some(const_val) = Self::eval_has_slot_bool(condition, &prop_env.filled_slots, 0) {
                        if const_val {
                            let mut then_locals = locals.clone();
                            self.walk_steps(
                                comp_id,
                                action,
                                prop_env,
                                bound_params,
                                &mut then_locals,
                                then,
                                witness,
                                branch_path,
                                visited_actions,
                                visited_steps,
                                acc,
                            );
                        } else if let Some(else_steps) = otherwise {
                            let mut else_locals = locals.clone();
                            self.walk_steps(
                                comp_id,
                                action,
                                prop_env,
                                bound_params,
                                &mut else_locals,
                                else_steps,
                                witness,
                                branch_path,
                                visited_actions,
                                visited_steps,
                                acc,
                            );
                        }
                        continue;
                    }
                    let fp = self.norm_action_expr(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        condition,
                    );
                    self.collect_expr_resource_needs(comp_id, prop_env, condition, &mut acc.needs);
                    branch_path.push(format!("if({fp})"));
                    acc.guards.insert(branch_path.join(" & "));
                    let mut then_locals = locals.clone();
                    self.walk_steps(
                        comp_id,
                        action,
                        prop_env,
                        bound_params,
                        &mut then_locals,
                        then,
                        witness,
                        branch_path,
                        visited_actions,
                        visited_steps,
                        acc,
                    );
                    branch_path.pop();
                    if let Some(else_steps) = otherwise {
                        branch_path.push(format!("else({fp})"));
                        acc.guards.insert(branch_path.join(" & "));
                        let mut else_locals = locals.clone();
                        self.walk_steps(
                            comp_id,
                            action,
                            prop_env,
                            bound_params,
                            &mut else_locals,
                            else_steps,
                            witness,
                            branch_path,
                            visited_actions,
                            visited_steps,
                            acc,
                        );
                        branch_path.pop();
                    }
                }
                Step::Match { subject, cases, .. } => {
                    let fp = self.norm_action_expr(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        subject,
                    );
                    self.collect_expr_resource_needs(comp_id, prop_env, subject, &mut acc.needs);
                    for case in cases {
                        let pat = self.norm_pattern(&subject.ty, &case.pattern);
                        branch_path.push(format!("match({fp}=={pat})"));
                        acc.guards.insert(branch_path.join(" & "));
                        let mut case_locals = locals.clone();
                        for (b_idx, &(local, _)) in case.bindings.iter().enumerate() {
                            let binding_fp = match &case.pattern {
                                Pattern::TaggedVariant { of, alts } => {
                                    let slots = self.norm_tagged_binding_slots(*of, alts, b_idx);
                                    format!("case_field({fp}::{slots})")
                                }
                                _ => format!("case_field({fp}::{pat}#{b_idx})"),
                            };
                            case_locals.insert(local, binding_fp);
                        }
                        self.walk_steps(
                            comp_id,
                            action,
                            prop_env,
                            bound_params,
                            &mut case_locals,
                            &case.steps,
                            witness,
                            branch_path,
                            visited_actions,
                            visited_steps,
                            acc,
                        );
                        branch_path.pop();
                    }
                }
                Step::Request { request, .. } => {
                    if matches!(request, Request::Exit) {
                        acc.metadata.insert("exit".to_owned(), "true".to_owned());
                        record_branch_effect(branch_path, "exit", acc);
                    }
                }
                Step::SendInto {
                    mutation,
                    ext,
                    arguments,
                    ..
                } => {
                    let ext_name = self.qualified_extern_name(*ext);
                    let params = self.extern_params(*ext);
                    let args_fp = self.norm_arguments(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        params,
                        arguments,
                    );
                    for arg in arguments {
                        self.collect_expr_resource_needs(
                            comp_id,
                            prop_env,
                            &arg.value,
                            &mut acc.needs,
                        );
                    }
                    self.collect_extern_capabilities(*ext, arguments, acc);
                    let mut path = witness.clone();
                    path.push(ext_name.clone());
                    let mutation_name = self
                        .checked
                        .components
                        .get(self.checked.root.0)
                        .and_then(|r| r.mutations.get(*mutation))
                        .map(|m| m.name.text.clone());
                    let guard_path = current_guard_path(branch_path);
                    acc.record_call(CallEffect {
                        target: ext_name.clone(),
                        kind: "send_into",
                        mutation: mutation_name.clone(),
                        args_fingerprint: args_fp.clone(),
                        guard_path,
                        witness_path: path,
                    });
                    record_branch_effect(
                        branch_path,
                        &format!("send_into({ext_name}({args_fp}))"),
                        acc,
                    );

                    // Follow transitive server step body when this extern has one.
                    let step_bound = self.bind_named_args(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        params.len(),
                        arguments,
                    );
                    self.walk_matching_server_steps(
                        StepsOf::Extern(*ext),
                        &step_bound,
                        witness,
                        branch_path,
                        visited_steps,
                        acc,
                    );

                    if let Some(root) = self.checked.components.get(self.checked.root.0)
                        && let Some(m) = root.mutations.get(*mutation)
                    {
                        let mut refreshes: Vec<String> = m
                            .refreshes
                            .iter()
                            .filter_map(|&r| root.reads.get(r).map(|rd| rd.name.text.clone()))
                            .collect();
                        refreshes.sort();
                        for r in &refreshes {
                            acc.refreshes.insert(r.clone());
                        }
                        let then_name = m
                            .then
                            .and_then(|a| root.actions.get(a).map(|act| act.name.text.clone()));
                        let else_name = m
                            .else_action
                            .and_then(|a| root.actions.get(a).map(|act| act.name.text.clone()));
                        let handles_transport_failure = m.else_action.is_some()
                            || self.root_reads_mutation_failure.contains(mutation);
                        let has_failure_test = self
                            .mutation_externs
                            .get(mutation)
                            .is_some_and(|exts| {
                                exts.iter().any(|e| self.tested_fail_externs.contains(e))
                            })
                            || self.tested_fail_externs.contains(ext);
                        acc.mutations.insert(MutationEffect {
                            name: m.name.text.clone(),
                            mode: mutation_mode_str(m.mode),
                            then_action: then_name,
                            else_action: else_name,
                            refreshes,
                            handles_transport_failure,
                            has_failure_test,
                        });
                        if let Some(then_idx) = m.then {
                            branch_path.push(format!("mutation({})::then", m.name.text));
                            self.walk_action(
                                self.checked.root,
                                then_idx,
                                &PropEnv::default(),
                                &[],
                                witness,
                                branch_path,
                                visited_actions,
                                visited_steps,
                                acc,
                            );
                            branch_path.pop();
                        }
                        if let Some(else_idx) = m.else_action {
                            branch_path.push(format!("mutation({})::else", m.name.text));
                            self.walk_action(
                                self.checked.root,
                                else_idx,
                                &PropEnv::default(),
                                &[],
                                witness,
                                branch_path,
                                visited_actions,
                                visited_steps,
                                acc,
                            );
                            branch_path.pop();
                        }
                    }
                }
                Step::Clear { mutation, .. } => {
                    if let Some(root) = self.checked.components.get(self.checked.root.0)
                        && let Some(m) = root.mutations.get(*mutation)
                    {
                        let op = format!("clear({})", m.name.text);
                        acc.state_writes.insert(op.clone());
                        record_branch_effect(branch_path, &op, acc);
                    }
                }
                Step::Send {
                    send, arguments, ..
                } => {
                    let send_name = self.qualified_send_name(*send);
                    let params = self.send_params(*send);
                    let args_fp = self.norm_arguments(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        params,
                        arguments,
                    );
                    for arg in arguments {
                        self.collect_expr_resource_needs(
                            comp_id,
                            prop_env,
                            &arg.value,
                            &mut acc.needs,
                        );
                    }
                    self.collect_send_capabilities(*send, arguments, acc);
                    let mut path = witness.clone();
                    path.push(send_name.clone());
                    acc.record_call(CallEffect {
                        target: send_name.clone(),
                        kind: "send",
                        mutation: None,
                        args_fingerprint: args_fp.clone(),
                        guard_path: current_guard_path(branch_path),
                        witness_path: path,
                    });
                    record_branch_effect(branch_path, &format!("send({send_name}({args_fp}))"), acc);

                    let step_bound = self.bind_named_args(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        params.len(),
                        arguments,
                    );
                    self.walk_matching_server_steps(
                        StepsOf::Send(*send),
                        &step_bound,
                        witness,
                        branch_path,
                        visited_steps,
                        acc,
                    );
                }
                Step::Let { local, value, .. } => {
                    let fp = self.norm_action_expr(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        value,
                    );
                    locals.insert(*local, fp);
                    self.collect_expr_resource_needs(comp_id, prop_env, value, &mut acc.needs);
                }
                Step::Action {
                    action: next_act,
                    arguments,
                    ..
                } => {
                    let child_params: Vec<String> = arguments
                        .iter()
                        .map(|e| {
                            self.collect_expr_resource_needs(comp_id, prop_env, e, &mut acc.needs);
                            self.norm_action_expr(comp_id, prop_env, bound_params, locals, e)
                        })
                        .collect();
                    self.walk_action(
                        comp_id,
                        *next_act,
                        prop_env,
                        &child_params,
                        witness,
                        branch_path,
                        visited_actions,
                        visited_steps,
                        acc,
                    );
                }
                Step::Prop {
                    prop, arguments, ..
                } => {
                    if let Some(resolved) = prop_env.actions.get(prop) {
                        let child_params: Vec<String> = arguments
                            .iter()
                            .map(|e| {
                                self.collect_expr_resource_needs(
                                    comp_id,
                                    prop_env,
                                    e,
                                    &mut acc.needs,
                                );
                                self.norm_action_expr(comp_id, prop_env, bound_params, locals, e)
                            })
                            .collect();
                        self.walk_resolved_action(
                            resolved,
                            &child_params,
                            witness,
                            branch_path,
                            visited_actions,
                            visited_steps,
                            acc,
                        );
                    }
                }
                Step::Refresh { read, .. } => {
                    if let Some(root) = self.checked.components.get(self.checked.root.0)
                        && let Some(rd) = root.reads.get(*read)
                    {
                        acc.refreshes.insert(rd.name.text.clone());
                        record_branch_effect(
                            branch_path,
                            &format!("refresh({})", rd.name.text),
                            acc,
                        );
                    }
                }
                Step::Fire { trigger, .. } => {
                    let op = format!("fire({trigger})");
                    acc.state_writes.insert(op.clone());
                    record_branch_effect(branch_path, &op, acc);
                }
                Step::Haptic { .. } => {
                    acc.metadata.insert("haptic".to_owned(), "true".to_owned());
                    record_branch_effect(branch_path, "haptic", acc);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_matching_server_steps(
        &self,
        of: StepsOf,
        bound_params: &[String],
        witness: &mut Vec<String>,
        branch_path: &mut Vec<String>,
        visited_steps: &mut BTreeSet<usize>,
        acc: &mut ActionAcc,
    ) -> Option<String> {
        let (step_idx, decl) = self
            .checked
            .steps
            .iter()
            .enumerate()
            .find(|(_, s)| s.of == of)?;
        if !visited_steps.insert(step_idx) {
            return None;
        }
        let body_name = match of {
            StepsOf::Extern(e) => self.qualified_extern_name(e),
            StepsOf::Send(s) => self.qualified_send_name(s),
        };
        witness.push(format!("steps:{body_name}"));
        let mut step_locals: Vec<String> = Vec::with_capacity(decl.locals.len());
        for idx in 0..decl.locals.len() {
            let val = bound_params
                .get(idx)
                .cloned()
                .unwrap_or_else(|| format!("$s{idx}"));
            step_locals.push(val);
        }
        self.walk_server_step_list(
            decl,
            &mut step_locals,
            &decl.steps,
            witness,
            branch_path,
            visited_steps,
            acc,
        );
        let params = match of {
            StepsOf::Extern(e) => self.extern_params(e),
            StepsOf::Send(s) => self.send_params(s),
        };
        let mut named_args: Vec<(String, String)> = bound_params
            .iter()
            .enumerate()
            .map(|(idx, val)| {
                let name = params
                    .get(idx)
                    .map_or_else(|| format!("${idx}"), |f| f.name.text.clone());
                (name, val.clone())
            })
            .collect();
        named_args.sort_by(|a, b| a.0.cmp(&b.0));
        let canonical_args = named_args
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        let answer_fp = decl.answer.as_ref().map(|answer| {
            self.collect_expr_resource_needs(
                self.checked.root,
                &PropEnv::default(),
                answer,
                &mut acc.needs,
            );
            let ans_fp = self.norm_action_expr(
                self.checked.root,
                &PropEnv::default(),
                &step_locals,
                &BTreeMap::new(),
                answer,
            );
            let effect = format!("steps_answer({body_name}({canonical_args})={ans_fp})");
            if branch_path.is_empty() {
                acc.guards.insert(effect);
            } else {
                record_branch_effect(branch_path, &effect, acc);
            }
            ans_fp
        });
        witness.pop();
        visited_steps.remove(&step_idx);
        answer_fp
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_server_step_list(
        &self,
        decl: &checked::StepsDecl,
        step_locals: &mut Vec<String>,
        steps: &[Step],
        witness: &mut Vec<String>,
        branch_path: &mut Vec<String>,
        visited_steps: &mut BTreeSet<usize>,
        acc: &mut ActionAcc,
    ) {
        let empty_env = PropEnv::default();
        let empty_locals = BTreeMap::new();
        for step in steps {
            match step {
                Step::Let { local, value, .. } => {
                    let fp = self.norm_action_expr(
                        self.checked.root,
                        &empty_env,
                        step_locals,
                        &empty_locals,
                        value,
                    );
                    if let Some(slot) = step_locals.get_mut(*local) {
                        *slot = fp;
                    }
                    self.collect_expr_resource_needs(
                        self.checked.root,
                        &empty_env,
                        value,
                        &mut acc.needs,
                    );
                }
                Step::If {
                    condition,
                    then,
                    otherwise,
                    ..
                } => {
                    let fp = self.norm_action_expr(
                        self.checked.root,
                        &empty_env,
                        step_locals,
                        &empty_locals,
                        condition,
                    );
                    self.collect_expr_resource_needs(
                        self.checked.root,
                        &empty_env,
                        condition,
                        &mut acc.needs,
                    );
                    branch_path.push(format!("if({fp})"));
                    acc.guards.insert(branch_path.join(" & "));
                    let mut then_locals = step_locals.clone();
                    self.walk_server_step_list(
                        decl,
                        &mut then_locals,
                        then,
                        witness,
                        branch_path,
                        visited_steps,
                        acc,
                    );
                    branch_path.pop();
                    if let Some(els) = otherwise {
                        branch_path.push(format!("else({fp})"));
                        acc.guards.insert(branch_path.join(" & "));
                        let mut else_locals = step_locals.clone();
                        self.walk_server_step_list(
                            decl,
                            &mut else_locals,
                            els,
                            witness,
                            branch_path,
                            visited_steps,
                            acc,
                        );
                        branch_path.pop();
                    }
                }
                Step::Match { subject, cases, .. } => {
                    let fp = self.norm_action_expr(
                        self.checked.root,
                        &empty_env,
                        step_locals,
                        &empty_locals,
                        subject,
                    );
                    self.collect_expr_resource_needs(
                        self.checked.root,
                        &empty_env,
                        subject,
                        &mut acc.needs,
                    );
                    for case in cases {
                        let pat = self.norm_pattern(&subject.ty, &case.pattern);
                        branch_path.push(format!("match({fp}=={pat})"));
                        acc.guards.insert(branch_path.join(" & "));
                        let mut case_locals = step_locals.clone();
                        for (b_idx, &(local, _)) in case.bindings.iter().enumerate() {
                            if let Some(slot) = case_locals.get_mut(local) {
                                *slot = match &case.pattern {
                                    Pattern::TaggedVariant { of, alts } => {
                                        let slots = self.norm_tagged_binding_slots(*of, alts, b_idx);
                                        format!("case_field({fp}::{slots})")
                                    }
                                    _ => format!("case_field({fp}::{pat}#{b_idx})"),
                                };
                            }
                        }
                        self.walk_server_step_list(
                            decl,
                            &mut case_locals,
                            &case.steps,
                            witness,
                            branch_path,
                            visited_steps,
                            acc,
                        );
                        branch_path.pop();
                    }
                }
                Step::SendInto {
                    mutation,
                    ext,
                    arguments,
                    ..
                } => {
                    let ext_name = self.qualified_extern_name(*ext);
                    let params = self.extern_params(*ext);
                    let args_fp = self.norm_arguments(
                        self.checked.root,
                        &empty_env,
                        step_locals,
                        &empty_locals,
                        params,
                        arguments,
                    );
                    for arg in arguments {
                        self.collect_expr_resource_needs(
                            self.checked.root,
                            &empty_env,
                            &arg.value,
                            &mut acc.needs,
                        );
                    }
                    self.collect_extern_capabilities(*ext, arguments, acc);
                    let mut path = witness.clone();
                    path.push(ext_name.clone());
                    acc.record_call(CallEffect {
                        target: ext_name.clone(),
                        kind: "send_into",
                        mutation: None,
                        args_fingerprint: args_fp.clone(),
                        guard_path: current_guard_path(branch_path),
                        witness_path: path,
                    });
                    record_branch_effect(
                        branch_path,
                        &format!("send_into({ext_name}({args_fp}))"),
                        acc,
                    );
                    let nested_bound = self.bind_named_args(
                        self.checked.root,
                        &empty_env,
                        step_locals,
                        &empty_locals,
                        params.len(),
                        arguments,
                    );
                    let nested_answer = self.walk_matching_server_steps(
                        StepsOf::Extern(*ext),
                        &nested_bound,
                        witness,
                        branch_path,
                        visited_steps,
                        acc,
                    );
                    if let Some(awaited) = decl.awaited.get(*mutation)
                        && let Some(slot) = step_locals.get_mut(awaited.local)
                    {
                        *slot = nested_answer
                            .unwrap_or_else(|| format!("awaited({ext_name}({args_fp}))"));
                    }
                }
                Step::Send {
                    send, arguments, ..
                } => {
                    let send_name = self.qualified_send_name(*send);
                    let params = self.send_params(*send);
                    let args_fp = self.norm_arguments(
                        self.checked.root,
                        &empty_env,
                        step_locals,
                        &empty_locals,
                        params,
                        arguments,
                    );
                    for arg in arguments {
                        self.collect_expr_resource_needs(
                            self.checked.root,
                            &empty_env,
                            &arg.value,
                            &mut acc.needs,
                        );
                    }
                    self.collect_send_capabilities(*send, arguments, acc);
                    let mut path = witness.clone();
                    path.push(send_name.clone());
                    acc.record_call(CallEffect {
                        target: send_name.clone(),
                        kind: "send",
                        mutation: None,
                        args_fingerprint: args_fp.clone(),
                        guard_path: current_guard_path(branch_path),
                        witness_path: path,
                    });
                    record_branch_effect(
                        branch_path,
                        &format!("send({send_name}({args_fp}))"),
                        acc,
                    );
                    let nested_bound = self.bind_named_args(
                        self.checked.root,
                        &empty_env,
                        step_locals,
                        &empty_locals,
                        params.len(),
                        arguments,
                    );
                    self.walk_matching_server_steps(
                        StepsOf::Send(*send),
                        &nested_bound,
                        witness,
                        branch_path,
                        visited_steps,
                        acc,
                    );
                }
                _ => {}
            }
        }
    }

    fn extract_root_resource(&mut self, read_idx: usize, read: &checked::ReadDecl) {
        let mut acc = ActionAcc::default();
        let source_name = self.qualified_extern_name(read.source);
        let params = self.extern_params(read.source);
        let empty_env = PropEnv::default();
        let empty_locals = BTreeMap::new();
        let args_fp = self.norm_arguments(
            self.checked.root,
            &empty_env,
            &[],
            &empty_locals,
            params,
            &read.arguments,
        );
        for arg in &read.arguments {
            self.collect_expr_resource_needs(
                self.checked.root,
                &empty_env,
                &arg.value,
                &mut acc.needs,
            );
        }
        self.collect_extern_capabilities(read.source, &read.arguments, &mut acc);
        let mut witness = vec![format!("resource:{}", read.name.text)];
        let mut call_path = witness.clone();
        call_path.push(source_name.clone());
        acc.record_call(CallEffect {
            target: source_name,
            kind: "source",
            mutation: None,
            args_fingerprint: args_fp,
            guard_path: None,
            witness_path: call_path,
        });
        if let Some(when) = &read.when {
            let fp = self.norm_expr(self.checked.root, &empty_env, when);
            acc.guards.insert(format!("when({fp})"));
            self.collect_expr_resource_needs(self.checked.root, &empty_env, when, &mut acc.needs);
        }
        let bound = self.bind_named_args(
            self.checked.root,
            &empty_env,
            &[],
            &empty_locals,
            params.len(),
            &read.arguments,
        );
        let mut visited_steps = BTreeSet::new();
        let mut branch_path = Vec::new();
        self.walk_matching_server_steps(
            StepsOf::Extern(read.source),
            &bound,
            &mut witness,
            &mut branch_path,
            &mut visited_steps,
            &mut acc,
        );
        if let Some(refreshed_by) = self.read_refreshed_by.get(&read_idx) {
            for m in refreshed_by {
                acc.refreshes.insert(format!("by:{m}"));
            }
        }
        let mut metadata = BTreeMap::new();
        metadata.insert("transient".to_owned(), read.transient.to_string());
        if let Some(retry) = read.retry {
            metadata.insert(
                "retry".to_owned(),
                format!("backoff({},base={}ms,max={}ms)", retry.max_attempts, retry.base_ms, retry.max_ms),
            );
        }
        if read.server {
            metadata.insert("server".to_owned(), "true".to_owned());
        }
        let name = read.name.text.clone();
        let entry = acc.into_entry(
            format!("resource:{name}"),
            EntryKind::Resource,
            format!("resource {name}"),
            None,
            Vec::new(),
            None,
            None,
            None,
            metadata,
        );
        self.entries.insert(entry.key.clone(), entry);
    }

    fn extract_hearing(&mut self, hearing: &checked::HearingDecl) {
        let mut acc = ActionAcc::default();
        for cap in &hearing.needs {
            acc.needs.insert(cap.clone());
        }
        let mut visited_actions = BTreeSet::new();
        let mut visited_steps = BTreeSet::new();
        let mut branch_path = Vec::new();
        self.walk_action(
            self.checked.root,
            hearing.action,
            &PropEnv::default(),
            &[],
            &mut Vec::new(),
            &mut branch_path,
            &mut visited_actions,
            &mut visited_steps,
            &mut acc,
        );
        if let Some(other) = hearing.otherwise {
            branch_path.push("within_else".to_owned());
            self.walk_action(
                self.checked.root,
                other,
                &PropEnv::default(),
                &[],
                &mut Vec::new(),
                &mut branch_path,
                &mut visited_actions,
                &mut visited_steps,
                &mut acc,
            );
            branch_path.pop();
        }
        let mut metadata = BTreeMap::new();
        metadata.insert(
            "side".to_owned(),
            match hearing.side {
                Side::Client => "client",
                Side::Server => "server",
                Side::Web => "web",
            }
            .to_owned(),
        );
        metadata.insert(
            "limit".to_owned(),
            match hearing.limit {
                Frequency::Always => "always".to_owned(),
                Frequency::Once => "once".to_owned(),
                Frequency::Every(dur) => format!("every({})", format_duration(dur)),
            },
        );
        if let Some(within) = hearing.within {
            metadata.insert("within".to_owned(), format_duration(within));
        }
        let key = format!("on:{}", hearing.host);
        let label = format!("on {}", hearing.event.text);
        let entry = acc.into_entry(
            key,
            EntryKind::Hearing,
            label,
            None,
            Vec::new(),
            None,
            None,
            None,
            metadata,
        );
        self.entries.insert(entry.key.clone(), entry);
    }

    fn extract_task(&mut self, task: &checked::TaskDecl) {
        let mut acc = ActionAcc::default();
        for cap in &task.needs {
            acc.needs.insert(cap.clone());
        }
        let empty_env = PropEnv::default();
        let when_fp = self.norm_expr(self.checked.root, &empty_env, &task.when);
        acc.guards.insert(format!("when({when_fp})"));
        self.collect_expr_resource_needs(self.checked.root, &empty_env, &task.when, &mut acc.needs);
        if let Some(key_expr) = &task.key {
            let key_fp = self.norm_expr(self.checked.root, &empty_env, key_expr);
            acc.guards.insert(format!("key({key_fp})"));
            self.collect_expr_resource_needs(
                self.checked.root,
                &empty_env,
                key_expr,
                &mut acc.needs,
            );
        }
        let mut visited_actions = BTreeSet::new();
        let mut visited_steps = BTreeSet::new();
        let mut branch_path = Vec::new();
        self.walk_action(
            self.checked.root,
            task.action,
            &empty_env,
            &[],
            &mut Vec::new(),
            &mut branch_path,
            &mut visited_actions,
            &mut visited_steps,
            &mut acc,
        );
        if let Some(other) = task.otherwise {
            branch_path.push("within_else".to_owned());
            self.walk_action(
                self.checked.root,
                other,
                &empty_env,
                &[],
                &mut Vec::new(),
                &mut branch_path,
                &mut visited_actions,
                &mut visited_steps,
                &mut acc,
            );
            branch_path.pop();
        }
        let mut metadata = BTreeMap::new();
        metadata.insert(
            "schedule".to_owned(),
            match task.schedule {
                Schedule::After(d) => format!("after({})", format_duration(d)),
                Schedule::AfterNext(t) => format!("after(next {:02}:{:02})", t.hour, t.minute),
                Schedule::Every(d) => format!("every({})", format_duration(d)),
                Schedule::Change => "change".to_owned(),
            },
        );
        if let Some(within) = task.within {
            metadata.insert("within".to_owned(), format_duration(within));
        }
        if task.once {
            metadata.insert("once".to_owned(), "true".to_owned());
        }
        let name = task.name.text.clone();
        let entry = acc.into_entry(
            format!("task:{name}"),
            EntryKind::Task,
            format!("task {name}"),
            None,
            Vec::new(),
            None,
            None,
            None,
            metadata,
        );
        self.entries.insert(entry.key.clone(), entry);
    }

    fn extract_operations(&mut self) {
        for desc in &self.checked.compiled_operations.descriptors {
            let mut acc = ActionAcc::default();
            for cap in &desc.required_capabilities {
                acc.needs.insert(cap.clone());
            }
            if let Some(prog) = self
                .checked
                .compiled_operations
                .programs
                .iter()
                .find(|p| p.entrypoint == desc.entrypoint)
            {
                let mut bind_map: BTreeMap<String, String> = BTreeMap::new();
                let mut next_id: usize = 0;
                let mut branch_path = Vec::new();
                walk_operation_steps(
                    &desc.name,
                    &prog.steps,
                    &mut bind_map,
                    &mut next_id,
                    &mut branch_path,
                    &mut acc,
                );
            }
            let mut metadata = BTreeMap::new();
            metadata.insert("mode".to_owned(), desc.mode.as_str().to_owned());
            metadata.insert("input_schema".to_owned(), desc.input_schema_json.clone());
            metadata.insert("output_schema".to_owned(), desc.output_schema_json.clone());
            let entry = acc.into_entry(
                format!("operation:{}", desc.name),
                EntryKind::Operation,
                format!("operation {}", desc.name),
                None,
                Vec::new(),
                None,
                None,
                None,
                metadata,
            );
            self.entries.insert(entry.key.clone(), entry);
        }
    }

    fn qualified_extern_name(&self, ext: checked::ExternId) -> String {
        let Some(decl) = self.checked.externs.get(ext.0) else {
            return "?".to_owned();
        };
        let file = self
            .checked
            .files
            .get(decl.file.0)
            .map_or("local", |f| f.path.as_str());
        if self
            .checked
            .files
            .get(decl.file.0)
            .is_some_and(checked::SourceFile::is_library)
        {
            format!("{file}.{}", decl.name.text)
        } else {
            decl.name.text.clone()
        }
    }

    fn qualified_send_name(&self, send: checked::SendId) -> String {
        let Some(decl) = self.checked.sends.get(send.0) else {
            return "?".to_owned();
        };
        let file = self
            .checked
            .files
            .get(decl.file.0)
            .map_or("local", |f| f.path.as_str());
        if self
            .checked
            .files
            .get(decl.file.0)
            .is_some_and(checked::SourceFile::is_library)
        {
            format!("{file}.{}", decl.name.text)
        } else {
            decl.name.text.clone()
        }
    }

    fn extern_params(&self, ext: checked::ExternId) -> &[checked::FieldDecl] {
        self.checked
            .externs
            .get(ext.0)
            .map_or(&[], |d| d.parameters.as_slice())
    }

    fn send_params(&self, send: checked::SendId) -> &[checked::FieldDecl] {
        self.checked
            .sends
            .get(send.0)
            .map_or(&[], |d| d.parameters.as_slice())
    }

    fn collect_extern_capabilities(
        &self,
        ext: checked::ExternId,
        arguments: &[Argument],
        acc: &mut ActionAcc,
    ) {
        let Some(decl) = self.checked.externs.get(ext.0) else {
            return;
        };
        let Some(file) = self.checked.files.get(decl.file.0) else {
            return;
        };
        if file.is_library()
            && decl.place == Side::Client
            && let Some(builtin) =
                primer_plan::RequiredCapability::from_extern(&file.path, &decl.name.text)
        {
            acc.needs.insert(builtin.id().to_owned());
        }
        if let Some(needs) = &decl.needs {
            for cap in needs.canonical_names() {
                acc.needs.insert(cap);
            }
            for pat in &needs.domain {
                if let Some(id) = resolve_capability_pattern(pat, &decl.parameters, arguments) {
                    acc.needs.insert(id);
                }
            }
        }
    }

    fn collect_send_capabilities(
        &self,
        send: checked::SendId,
        arguments: &[Argument],
        acc: &mut ActionAcc,
    ) {
        let Some(decl) = self.checked.sends.get(send.0) else {
            return;
        };
        let Some(file) = self.checked.files.get(decl.file.0) else {
            return;
        };
        if file.is_library()
            && decl.place == Side::Client
            && let Some(builtin) =
                primer_plan::RequiredCapability::from_extern(&file.path, &decl.name.text)
        {
            acc.needs.insert(builtin.id().to_owned());
        }
        if let Some(needs) = &decl.needs {
            for cap in needs.canonical_names() {
                acc.needs.insert(cap);
            }
            for pat in &needs.domain {
                if let Some(id) = resolve_capability_pattern(pat, &decl.parameters, arguments) {
                    acc.needs.insert(id);
                }
            }
        }
    }

    fn collect_expr_resource_needs(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        expr: &Expr,
        out: &mut BTreeSet<String>,
    ) {
        let mut visited = NormVisited::default();
        self.collect_expr_resource_needs_inner(comp_id, prop_env, expr, &mut visited, out);
    }

    fn collect_expr_resource_needs_inner(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        expr: &Expr,
        visited: &mut NormVisited,
        out: &mut BTreeSet<String>,
    ) {
        match &expr.kind {
            ExprKind::Read(Read::Resource(res_id)) => {
                if let Some(res) = self.checked.resources.get(res_id.0)
                    && let Some(needs) = &res.needs
                {
                    for cap in needs.canonical_names() {
                        out.insert(cap);
                    }
                }
            }
            ExprKind::Read(Read::Prop(idx)) => {
                if let Some(prop_needs) = prop_env.value_needs.get(idx) {
                    out.extend(prop_needs.iter().cloned());
                }
            }
            ExprKind::Read(Read::Derive(idx)) => {
                if visited.derives.insert((comp_id, *idx))
                    && let Some(derive) = self
                        .checked
                        .components
                        .get(comp_id.0)
                        .and_then(|c| c.derives.get(*idx))
                {
                    self.collect_expr_resource_needs_inner(
                        comp_id,
                        prop_env,
                        &derive.value,
                        visited,
                        out,
                    );
                }
            }
            ExprKind::Read(Read::Fact(fid)) => {
                if visited.facts.insert(*fid)
                    && let Some(fact) = self.checked.facts.get(fid.0)
                {
                    self.collect_expr_resource_needs_inner(
                        self.checked.root,
                        &PropEnv::default(),
                        &fact.value,
                        visited,
                        out,
                    );
                }
            }
            ExprKind::Read(Read::Matched(id)) => {
                if visited.matched.insert(*id)
                    && let Some(subj) = self.checked.matched_subject(*id)
                {
                    self.collect_expr_resource_needs_inner(comp_id, prop_env, subj, visited, out);
                }
            }
            ExprKind::Call(Call::Function { function, .. }) => {
                if visited.functions.insert(*function)
                    && let Some(decl) = self.checked.functions.get(function.0)
                {
                    self.collect_expr_resource_needs_inner(
                        comp_id,
                        &PropEnv::default(),
                        &decl.body,
                        visited,
                        out,
                    );
                }
            }
            ExprKind::Not(_) => {
                if Self::eval_has_slot_bool(expr, &prop_env.filled_slots, 0).is_some() {
                    return;
                }
            }
            ExprKind::Binary { operator, left, right } => {
                if Self::eval_has_slot_bool(expr, &prop_env.filled_slots, 0).is_some() {
                    return;
                }
                if *operator == crate::syntax::Operator::And {
                    if Self::eval_has_slot_bool(left, &prop_env.filled_slots, 0) == Some(true) {
                        self.collect_expr_resource_needs_inner(comp_id, prop_env, right, visited, out);
                        return;
                    }
                    if Self::eval_has_slot_bool(right, &prop_env.filled_slots, 0) == Some(true) {
                        self.collect_expr_resource_needs_inner(comp_id, prop_env, left, visited, out);
                        return;
                    }
                } else if *operator == crate::syntax::Operator::Or {
                    if Self::eval_has_slot_bool(left, &prop_env.filled_slots, 0) == Some(false) {
                        self.collect_expr_resource_needs_inner(comp_id, prop_env, right, visited, out);
                        return;
                    }
                    if Self::eval_has_slot_bool(right, &prop_env.filled_slots, 0) == Some(false) {
                        self.collect_expr_resource_needs_inner(comp_id, prop_env, left, visited, out);
                        return;
                    }
                }
            }
            ExprKind::If { condition, then, otherwise } => {
                if let Some(b) = Self::eval_has_slot_bool(condition, &prop_env.filled_slots, 0) {
                    self.collect_expr_resource_needs_inner(
                        comp_id,
                        prop_env,
                        if b { then } else { otherwise },
                        visited,
                        out,
                    );
                    return;
                }
            }
            ExprKind::Match { value, cases } => {
                let lookup = |slot: &Option<String>| Some(prop_env.filled_slots.contains(slot));
                if let Some((val, true)) = checked::eval_slot_const(value, &lookup, None, 0)
                    && let Some(idx) = checked::match_slot_case(cases, &val, None)
                    && let Some(case) = cases.get(idx)
                {
                    self.collect_expr_resource_needs_inner(comp_id, prop_env, &case.value, visited, out);
                    return;
                }
            }
            _ => {}
        }
        expr.each_part(&mut |child| {
            self.collect_expr_resource_needs_inner(comp_id, prop_env, child, visited, out);
        });
    }

    fn collect_shown_resource_needs(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        shown: &Shown,
        out: &mut BTreeSet<String>,
    ) {
        match shown {
            Shown::Bound(expr) | Shown::Fixed(expr) => {
                self.collect_expr_resource_needs(comp_id, prop_env, expr, out);
            }
            Shown::Chosen {
                condition,
                then,
                otherwise,
            } => {
                if let Some(b) = Self::eval_has_slot_bool(condition, &prop_env.filled_slots, 0) {
                    self.collect_shown_resource_needs(
                        comp_id,
                        prop_env,
                        if b { then } else { otherwise },
                        out,
                    );
                    return;
                }
                self.collect_expr_resource_needs(comp_id, prop_env, condition, out);
                self.collect_shown_resource_needs(comp_id, prop_env, then, out);
                self.collect_shown_resource_needs(comp_id, prop_env, otherwise, out);
            }
            Shown::Apart(parts) => {
                for p in parts {
                    self.collect_shown_resource_needs(comp_id, prop_env, p, out);
                }
            }
            _ => {}
        }
    }

    fn expr_contains_nav(expr: &Expr) -> bool {
        if matches!(
            &expr.kind,
            ExprKind::Call(Call::Router(RouterCall::Change { .. }))
        ) {
            return true;
        }
        let mut found = false;
        expr.each_part(&mut |child| {
            if !found && Self::expr_contains_nav(child) {
                found = true;
            }
        });
        found
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_nav_ops(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &[String],
        locals: &BTreeMap<usize, String>,
        expr: &Expr,
        branch_path: &[String],
        acc: &mut ActionAcc,
    ) {
        if !Self::expr_contains_nav(expr) {
            return;
        }
        match &expr.kind {
            ExprKind::Call(Call::Router(RouterCall::Change { change, place, .. })) => {
                let op_word = match change {
                    Change::Push => "push",
                    Change::Replace => "replace",
                    Change::Go => "go",
                    Change::Back => "back",
                    Change::Empty => "empty",
                    Change::Open => "open",
                };
                let target = place.as_deref().map(|p| {
                    self.norm_action_expr(comp_id, prop_env, bound_params, locals, p)
                });
                let label = match target {
                    Some(t) => format!("{op_word}({t})"),
                    None => op_word.to_owned(),
                };
                acc.nav_ops.insert(label.clone());
                record_branch_effect(branch_path, &format!("nav({label})"), acc);
                expr.each_part(&mut |child| {
                    self.collect_nav_ops(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        child,
                        branch_path,
                        acc,
                    );
                });
            }
            ExprKind::Not(_) => {
                if Self::eval_has_slot_bool(expr, &prop_env.filled_slots, 0).is_some() {
                    return;
                }
                expr.each_part(&mut |child| {
                    self.collect_nav_ops(comp_id, prop_env, bound_params, locals, child, branch_path, acc);
                });
            }
            ExprKind::Binary { operator, left, right } => {
                if Self::eval_has_slot_bool(expr, &prop_env.filled_slots, 0).is_some() {
                    return;
                }
                if *operator == crate::syntax::Operator::And {
                    if Self::eval_has_slot_bool(left, &prop_env.filled_slots, 0) == Some(true) {
                        self.collect_nav_ops(comp_id, prop_env, bound_params, locals, right, branch_path, acc);
                        return;
                    }
                    if Self::eval_has_slot_bool(right, &prop_env.filled_slots, 0) == Some(true) {
                        self.collect_nav_ops(comp_id, prop_env, bound_params, locals, left, branch_path, acc);
                        return;
                    }
                } else if *operator == crate::syntax::Operator::Or {
                    if Self::eval_has_slot_bool(left, &prop_env.filled_slots, 0) == Some(false) {
                        self.collect_nav_ops(comp_id, prop_env, bound_params, locals, right, branch_path, acc);
                        return;
                    }
                    if Self::eval_has_slot_bool(right, &prop_env.filled_slots, 0) == Some(false) {
                        self.collect_nav_ops(comp_id, prop_env, bound_params, locals, left, branch_path, acc);
                        return;
                    }
                }
                expr.each_part(&mut |child| {
                    self.collect_nav_ops(comp_id, prop_env, bound_params, locals, child, branch_path, acc);
                });
            }
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                if let Some(b) = Self::eval_has_slot_bool(condition, &prop_env.filled_slots, 0) {
                    self.collect_nav_ops(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        if b { then } else { otherwise },
                        branch_path,
                        acc,
                    );
                    return;
                }
                self.collect_nav_ops(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    condition,
                    branch_path,
                    acc,
                );
                let cond_fp =
                    self.norm_action_expr(comp_id, prop_env, bound_params, locals, condition);
                let mut then_path = branch_path.to_vec();
                then_path.push(format!("if({cond_fp})"));
                self.collect_nav_ops(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    then,
                    &then_path,
                    acc,
                );
                let mut else_path = branch_path.to_vec();
                else_path.push(format!("else({cond_fp})"));
                self.collect_nav_ops(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    otherwise,
                    &else_path,
                    acc,
                );
            }
            ExprKind::Match { value, cases } => {
                let lookup = |slot: &Option<String>| Some(prop_env.filled_slots.contains(slot));
                if let Some((val, true)) = checked::eval_slot_const(value, &lookup, None, 0)
                    && let Some(idx) = checked::match_slot_case(cases, &val, None)
                    && let Some(case) = cases.get(idx)
                {
                    self.collect_nav_ops(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        &case.value,
                        branch_path,
                        acc,
                    );
                    return;
                }
                self.collect_nav_ops(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    value,
                    branch_path,
                    acc,
                );
                let subj_fp =
                    self.norm_action_expr(comp_id, prop_env, bound_params, locals, value);
                for case in cases {
                    let pat = self.norm_pattern(&value.ty, &case.pattern);
                    let mut case_path = branch_path.to_vec();
                    case_path.push(format!("match({subj_fp}=={pat})"));
                    self.collect_nav_ops(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        &case.value,
                        &case_path,
                        acc,
                    );
                }
            }
            _ => {
                expr.each_part(&mut |child| {
                    self.collect_nav_ops(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        child,
                        branch_path,
                        acc,
                    );
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bind_named_args(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &[String],
        locals: &BTreeMap<usize, String>,
        param_count: usize,
        arguments: &[Argument],
    ) -> Vec<String> {
        let mut bound = vec![String::from("none"); param_count];
        for arg in arguments {
            let To::Parameter(pos) = arg.to;
            let val = self.norm_action_expr(comp_id, prop_env, bound_params, locals, &arg.value);
            if let Some(slot) = bound.get_mut(pos) {
                *slot = val;
            }
        }
        bound
    }

    #[allow(clippy::too_many_arguments)]
    fn norm_arguments(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &[String],
        locals: &BTreeMap<usize, String>,
        params: &[checked::FieldDecl],
        arguments: &[Argument],
    ) -> String {
        let mut pairs: Vec<(String, String)> = Vec::with_capacity(arguments.len());
        for arg in arguments {
            let To::Parameter(pos) = arg.to;
            let name = params
                .get(pos)
                .map_or_else(|| format!("${pos}"), |f| f.name.text.clone());
            let val = self.norm_action_expr(comp_id, prop_env, bound_params, locals, &arg.value);
            pairs.push((name, val));
        }
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        pairs
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn norm_shown(&self, comp_id: ComponentId, prop_env: &PropEnv, shown: &Shown) -> String {
        match shown {
            Shown::Bound(expr) | Shown::Fixed(expr) => self.norm_expr(comp_id, prop_env, expr),
            Shown::Chosen {
                condition,
                then,
                otherwise,
            } => format!(
                "({}?{}:{})",
                self.norm_expr(comp_id, prop_env, condition),
                self.norm_shown(comp_id, prop_env, then),
                self.norm_shown(comp_id, prop_env, otherwise),
            ),
            Shown::Keyword(w) => w.clone(),
            Shown::Percent(p) => format!("{p}%"),
            other => format!("{other:?}"),
        }
    }

    fn norm_expr(&self, comp_id: ComponentId, prop_env: &PropEnv, expr: &Expr) -> String {
        self.norm_action_expr(comp_id, prop_env, &[], &BTreeMap::new(), expr)
    }

    fn norm_action_expr(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &[String],
        locals: &BTreeMap<usize, String>,
        expr: &Expr,
    ) -> String {
        let mut visited = NormVisited::default();
        let params = ParamScope::Top(bound_params);
        bound_fp(self.norm_expr_inner(comp_id, prop_env, &params, locals, expr, 0, &mut visited))
    }

    #[allow(clippy::too_many_arguments)]
    fn norm_expr_inner<'e>(
        &'e self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &ParamScope<'e, '_>,
        locals: &BTreeMap<usize, String>,
        expr: &'e Expr,
        depth: usize,
        visited: &mut NormVisited,
    ) -> String {
        // Beyond the readable inline limit, preserve a distinguishing structural
        // hash instead of collapsing distinct deep expressions to a constant.
        if depth > 64 {
            let mut h = 0xcbf2_9ce4_8422_2325_u64;
            self.hash_expr(comp_id, prop_env, bound_params, locals, expr, visited, &mut h);
            return format!("#h:{h:016x}");
        }
        let comp = self.checked.components.get(comp_id.0);
        let root = self.checked.components.get(self.checked.root.0);
        bound_fp(match &expr.kind {
            ExprKind::Number(n) => {
                if *n == 0.0 {
                    "0".to_owned()
                } else {
                    format!("{n}")
                }
            }
            ExprKind::Boolean(b) => if *b { "true" } else { "false" }.to_owned(),
            ExprKind::Text(s) => json_string(s),
            ExprKind::None => "none".to_owned(),
            ExprKind::Duration(d) => format_duration(*d),
            ExprKind::Template(parts) => {
                let mut out = String::from("`");
                for part in parts {
                    match part {
                        Part::Text(t) => out.push_str(t),
                        Part::Value(v) => {
                            out.push_str("${");
                            out.push_str(&self.norm_expr_inner(
                                comp_id,
                                prop_env,
                                bound_params,
                                locals,
                                v,
                                depth.saturating_add(1),
                                visited,
                            ));
                            out.push('}');
                        }
                    }
                }
                out.push('`');
                out
            }
            ExprKind::List(items) => {
                let inner: Vec<String> = items
                    .iter()
                    .map(|i| {
                        self.norm_expr_inner(
                            comp_id,
                            prop_env,
                            bound_params,
                            locals,
                            i,
                            depth.saturating_add(1),
                            visited,
                        )
                    })
                    .collect();
                format!("[{}]", inner.join(","))
            }
            ExprKind::Read(read) => match read {
                Read::Prop(idx) => {
                    if let Some(substituted) = prop_env.values.get(idx) {
                        substituted.clone()
                    } else {
                        let name = comp
                            .and_then(|c| c.props.get(*idx))
                            .map_or("?", |p| p.name.text.as_str());
                        format!("prop:{name}")
                    }
                }
                Read::State(idx) => {
                    let name = comp
                        .and_then(|c| c.states.get(*idx))
                        .map_or("?", |s| s.name.text.as_str());
                    format!("state:{name}")
                }
                Read::Derive(idx) => {
                    if let Some(cached) = visited.derive_cache.get(&(comp_id, *idx)) {
                        cached.clone()
                    } else if visited.derives.len().saturating_add(visited.facts.len()) < 48
                        && visited.derives.insert((comp_id, *idx))
                    {
                        // Always normalize closed derive bodies from depth 0 so the
                        // cached fingerprint never depends on caller traversal order,
                        // while capping nested declaration depth against stack overflow.
                        let res = comp.and_then(|c| c.derives.get(*idx)).map_or_else(
                            || "derive:?".to_owned(),
                            |d| {
                                bound_fp(self.norm_expr_inner(
                                    comp_id,
                                    prop_env,
                                    &ParamScope::Top(&[]),
                                    &BTreeMap::new(),
                                    &d.value,
                                    0,
                                    visited,
                                ))
                            },
                        );
                        visited.derives.remove(&(comp_id, *idx));
                        visited.derive_cache.insert((comp_id, *idx), res.clone());
                        res
                    } else {
                        let name = comp
                            .and_then(|c| c.derives.get(*idx))
                            .map_or("?", |d| d.name.text.as_str());
                        format!("derive:{name}")
                    }
                }
                Read::Parameter(idx) => match bound_params {
                    ParamScope::Top(params) => params
                        .get(*idx)
                        .cloned()
                        .unwrap_or_else(|| format!("$p{idx}")),
                    ParamScope::FnCall {
                        owner,
                        args,
                        caller_comp,
                        caller_prop_env,
                        caller_params,
                        caller_locals,
                        caller_binders_len,
                        norm_cache,
                        ..
                    } => match args.get(*idx).copied() {
                        Some(Some(arg_expr)) => {
                            let cur_len = visited.matched_binders.len();
                            let key = (*idx, cur_len, visited.match_arm_depth);
                            if let Some(cached) = norm_cache.borrow().get(&key).cloned() {
                                cached
                            } else {
                                let mask_start = (*caller_binders_len).min(cur_len);
                                let mask_len = cur_len.saturating_sub(mask_start);
                                let saved: Vec<Option<usize>> = visited
                                    .matched_binders
                                    .iter_mut()
                                    .skip(mask_start)
                                    .take(mask_len)
                                    .map(Option::take)
                                    .collect();
                                let removed = visited.functions.remove(owner);
                                // Keep beta-reduction transparent to the inline
                                // normalization depth threshold (`depth > 64`).
                                // Termination is guaranteed because `FnCall`
                                // frames follow the acyclic call graph.
                                let val = self.norm_expr_inner(
                                    *caller_comp,
                                    caller_prop_env,
                                    caller_params,
                                    caller_locals,
                                    arg_expr,
                                    depth,
                                    visited,
                                );
                                if removed {
                                    visited.functions.insert(*owner);
                                }
                                for (slot, orig) in visited
                                    .matched_binders
                                    .iter_mut()
                                    .skip(mask_start)
                                    .take(mask_len)
                                    .zip(saved)
                                {
                                    *slot = orig;
                                }
                                norm_cache.borrow_mut().insert(key, val.clone());
                                val
                            }
                        }
                        Some(None) => "none".to_owned(),
                        None => format!("$p{idx}"),
                    },
                },
                Read::Let(idx) => locals
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| format!("$l{idx}")),
                Read::Fact(fid) => {
                    if let Some(cached) = visited.fact_cache.get(fid) {
                        cached.clone()
                    } else if visited.derives.len().saturating_add(visited.facts.len()) < 48
                        && visited.facts.insert(*fid)
                    {
                        // Always normalize closed fact bodies from depth 0 so the
                        // cached fingerprint never depends on caller traversal order,
                        // while capping nested declaration depth against stack overflow.
                        let res = self.checked.facts.get(fid.0).map_or_else(
                            || "fact:?".to_owned(),
                            |f| {
                                bound_fp(self.norm_expr_inner(
                                    self.checked.root,
                                    &PropEnv::default(),
                                    &ParamScope::Top(&[]),
                                    &BTreeMap::new(),
                                    &f.value,
                                    0,
                                    visited,
                                ))
                            },
                        );
                        visited.facts.remove(fid);
                        visited.fact_cache.insert(*fid, res.clone());
                        res
                    } else {
                        let name = self
                            .checked
                            .facts
                            .get(fid.0)
                            .map_or("?", |f| f.name.text.as_str());
                        format!("fact:{name}")
                    }
                }
                Read::Resource(rid) => {
                    let name = self
                        .checked
                        .resources
                        .get(rid.0)
                        .map_or("?", |r| r.name.text.as_str());
                    format!("res:{name}")
                }
                Read::Value { of, value } => {
                    let member = self
                        .checked
                        .members(*of)
                        .get(*value)
                        .map_or("?", String::as_str);
                    json_string(member)
                }
                Read::AppOpen => "app.open".to_owned(),
                Read::Mutation(idx) => {
                    let name = root
                        .and_then(|r| r.mutations.get(*idx))
                        .map_or("?", |m| m.name.text.as_str());
                    format!("mut:{name}")
                }
                Read::Asked(idx) => {
                    let name = root
                        .and_then(|r| r.reads.get(*idx))
                        .map_or("?", |rd| rd.name.text.as_str());
                    format!("read:{name}")
                }
                Read::Matched(id) => {
                    if let Some(subj) = self.checked.matched_subject(*id) {
                        let subj_norm = self.norm_expr_inner(
                            comp_id,
                            prop_env,
                            bound_params,
                            locals,
                            subj,
                            depth.saturating_add(1),
                            visited,
                        );
                        if let Some(Some(checked::MatchedExtract { enum_id, from, .. })) =
                            self.checked.matched_extract.get(*id)
                        {
                            let ename = self
                                .checked
                                .tagged_enums
                                .get(enum_id.0)
                                .map_or("?", |e| e.name.text.as_str());
                            let mut slots: Vec<String> = from
                                .iter()
                                .map(|(vid, fidx)| {
                                    let vname = self
                                        .checked
                                        .tagged_enums
                                        .get(enum_id.0)
                                        .and_then(|e| e.variants.get(*vid))
                                        .map_or("?", |v| v.name.text.as_str());
                                    format!("{vname}#{fidx}")
                                })
                                .collect();
                            slots.sort_unstable();
                            format!("matched({subj_norm}::{ename}[{}])", slots.join("|"))
                        } else {
                            format!("matched({subj_norm})")
                        }
                    } else if let Some(pos) =
                        visited.matched_binders.iter().rposition(|&b| b == Some(*id))
                    {
                        if let Some((arm_depth, slots)) = visited.matched_binder_slots.get(id) {
                            let rel_arm = visited
                                .match_arm_depth
                                .saturating_sub(1)
                                .saturating_sub(*arm_depth);
                            format!("$case@{rel_arm}::{slots}")
                        } else {
                            let db = visited
                                .matched_binders
                                .len()
                                .saturating_sub(1)
                                .saturating_sub(pos);
                            format!("$matched@{db}")
                        }
                    } else {
                        "$matched".to_owned()
                    }
                }
            },
            ExprKind::Field { of, field } => {
                let base = self.norm_expr_inner(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    of,
                    depth.saturating_add(1),
                    visited,
                );
                let field_name = match field {
                    Field::Shape { shape, index } => self
                        .checked
                        .shapes
                        .get(shape.0)
                        .and_then(|s| s.fields.get(*index))
                        .map_or("?", |f| f.name.text.as_str()),
                    Field::Entry(EntryField::Id) => "id",
                    Field::Entry(EntryField::Name) => "name",
                    Field::Entry(EntryField::Params) => "params",
                    Field::Entry(EntryField::Presented) => "presented",
                    Field::Entry(EntryField::Param { name, .. }) => name.as_str(),
                };
                format!("{base}.{field_name}")
            }
            ExprKind::Index { of, index } => {
                let base = self.norm_expr_inner(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    of,
                    depth.saturating_add(1),
                    visited,
                );
                let idx = self.norm_expr_inner(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    index,
                    depth.saturating_add(1),
                    visited,
                );
                format!("{base}[{idx}]")
            }
            ExprKind::Unwrap(inner) => self.norm_expr_inner(
                comp_id,
                prop_env,
                bound_params,
                locals,
                inner,
                depth.saturating_add(1),
                visited,
            ),
            ExprKind::As(inner) => self.norm_expr_inner(
                comp_id,
                prop_env,
                bound_params,
                locals,
                inner,
                depth.saturating_add(1),
                visited,
            ),
            ExprKind::Not(inner) => {
                if let Some(b) = Self::eval_has_slot_bool(expr, &prop_env.filled_slots, 0) {
                    return if b { "true" } else { "false" }.to_owned();
                }
                format!(
                    "!({})",
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        inner,
                        depth.saturating_add(1),
                        visited,
                    )
                )
            }
            ExprKind::Negative(inner) => format!(
                "-({})",
                self.norm_expr_inner(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    inner,
                    depth.saturating_add(1),
                    visited,
                )
            ),
            ExprKind::IsVariant { value, of, variant } => {
                let ename = self
                    .checked
                    .tagged_enums
                    .get(of.0)
                    .map_or("?", |e| e.name.text.as_str());
                let vname = self
                    .checked
                    .tagged_enums
                    .get(of.0)
                    .and_then(|e| e.variants.get(*variant))
                    .map_or("?", |v| v.name.text.as_str());
                format!(
                    "({} is {ename}.{vname})",
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        value,
                        depth.saturating_add(1),
                        visited,
                    )
                )
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                if let Some(b) = Self::eval_has_slot_bool(expr, &prop_env.filled_slots, 0) {
                    return if b { "true" } else { "false" }.to_owned();
                }
                if *operator == crate::syntax::Operator::And {
                    if Self::eval_has_slot_bool(left, &prop_env.filled_slots, 0) == Some(true) {
                        return self.norm_expr_inner(comp_id, prop_env, bound_params, locals, right, depth.saturating_add(1), visited);
                    }
                    if Self::eval_has_slot_bool(right, &prop_env.filled_slots, 0) == Some(true) {
                        return self.norm_expr_inner(comp_id, prop_env, bound_params, locals, left, depth.saturating_add(1), visited);
                    }
                } else if *operator == crate::syntax::Operator::Or {
                    if Self::eval_has_slot_bool(left, &prop_env.filled_slots, 0) == Some(false) {
                        return self.norm_expr_inner(comp_id, prop_env, bound_params, locals, right, depth.saturating_add(1), visited);
                    }
                    if Self::eval_has_slot_bool(right, &prop_env.filled_slots, 0) == Some(false) {
                        return self.norm_expr_inner(comp_id, prop_env, bound_params, locals, left, depth.saturating_add(1), visited);
                    }
                }
                format!(
                    "({} {:?} {})",
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        left,
                        depth.saturating_add(1),
                        visited,
                    ),
                    operator,
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        right,
                        depth.saturating_add(1),
                        visited,
                    )
                )
            }
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                if let Some(b) = Self::eval_has_slot_bool(condition, &prop_env.filled_slots, 0) {
                    return self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        if b { then } else { otherwise },
                        depth.saturating_add(1),
                        visited,
                    );
                }
                format!(
                    "({} ? {} : {})",
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        condition,
                        depth.saturating_add(1),
                        visited,
                    ),
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        then,
                        depth.saturating_add(1),
                        visited,
                    ),
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        otherwise,
                        depth.saturating_add(1),
                        visited,
                    )
                )
            }
            ExprKind::Match { value, cases } => {
                let lookup = |slot: &Option<String>| Some(prop_env.filled_slots.contains(slot));
                if let Some((val, true)) = checked::eval_slot_const(value, &lookup, None, 0)
                    && let Some(idx) = checked::match_slot_case(cases, &val, None)
                    && let Some(case) = cases.get(idx)
                {
                    return self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        &case.value,
                        depth.saturating_add(1),
                        visited,
                    );
                }
                let subj = self.norm_expr_inner(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    value,
                    depth.saturating_add(1),
                    visited,
                );
                let arms: Vec<String> = cases
                    .iter()
                    .map(|c| {
                        let pat = self.norm_pattern(&value.ty, &c.pattern);
                        let saved = visited.matched_binders.len();
                        let this_arm_depth = visited.match_arm_depth;
                        visited.match_arm_depth = visited.match_arm_depth.saturating_add(1);
                        let mut saved_slots: Vec<(usize, Option<(usize, String)>)> = Vec::new();
                        if let Some(id) = c.declares {
                            visited.matched_binders.push(Some(id));
                        }
                        for (b_idx, &(id, _)) in c.bindings.iter().enumerate() {
                            if let Pattern::TaggedVariant { of, alts } = &c.pattern {
                                let slots = self.norm_tagged_binding_slots(*of, alts, b_idx);
                                let prev = visited.matched_binder_slots.insert(id, (this_arm_depth, slots));
                                saved_slots.push((id, prev));
                            }
                            visited.matched_binders.push(Some(id));
                        }
                        let val = self.norm_expr_inner(
                            comp_id,
                            prop_env,
                            bound_params,
                            locals,
                            &c.value,
                            depth.saturating_add(1),
                            visited,
                        );
                        visited.match_arm_depth = this_arm_depth;
                        visited.matched_binders.truncate(saved);
                        for (id, prev) in saved_slots.into_iter().rev() {
                            match prev {
                                Some(old) => {
                                    visited.matched_binder_slots.insert(id, old);
                                }
                                None => {
                                    visited.matched_binder_slots.remove(&id);
                                }
                            }
                        }
                        format!("{pat}=>{val}")
                    })
                    .collect();
                format!("match({subj}){{{}}}", arms.join(","))
            }
            ExprKind::Given { value, equal } => format!(
                "({} {} none)",
                self.norm_expr_inner(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    value,
                    depth.saturating_add(1),
                    visited,
                ),
                if *equal { "==" } else { "!=" }
            ),
            ExprKind::Call(call) => self.norm_call(
                comp_id,
                prop_env,
                bound_params,
                locals,
                call,
                depth.saturating_add(1),
                visited,
            ),
            ExprKind::Refused => "<refused>".to_owned(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn norm_call<'e>(
        &'e self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &ParamScope<'e, '_>,
        locals: &BTreeMap<usize, String>,
        call: &'e Call,
        depth: usize,
        visited: &mut NormVisited,
    ) -> String {
        let root = self.checked.components.get(self.checked.root.0);
        match call {
            Call::Function {
                function,
                arguments,
            } => {
                let Some(decl) = self.checked.functions.get(function.0) else {
                    return "fn:?".to_owned();
                };
                // Bind arguments strictly by their resolved `To::Parameter(pos)`
                // index so named-argument reordering stays invariant.
                if visited.functions.insert(*function) {
                    let mut arg_exprs: Vec<Option<&'e Expr>> = vec![None; decl.parameters.len()];
                    for a in arguments {
                        let To::Parameter(pos) = a.to;
                        if let Some(slot) = arg_exprs.get_mut(pos) {
                            *slot = Some(&a.value);
                        }
                    }
                    let multi_use = self.fn_multi_use_params(*function, decl, visited);
                    let fn_scope = ParamScope::FnCall {
                        owner: *function,
                        args: arg_exprs,
                        multi_use,
                        caller_comp: comp_id,
                        caller_prop_env: prop_env,
                        caller_params: bound_params,
                        caller_locals: locals,
                        caller_binders_len: visited.matched_binders.len(),
                        norm_cache: RefCell::new(BTreeMap::new()),
                        hash_cache: RefCell::new(BTreeMap::new()),
                    };
                    let res = self.norm_expr_inner(
                        comp_id,
                        &PropEnv::default(),
                        &fn_scope,
                        &BTreeMap::new(),
                        &decl.body,
                        depth,
                        visited,
                    );
                    visited.functions.remove(function);
                    res
                } else {
                    let mut arg_vals = vec![String::from("none"); decl.parameters.len()];
                    for a in arguments {
                        let To::Parameter(pos) = a.to;
                        let val = self.norm_expr_inner(
                            comp_id,
                            prop_env,
                            bound_params,
                            locals,
                            &a.value,
                            depth.saturating_add(1),
                            visited,
                        );
                        if let Some(slot) = arg_vals.get_mut(pos) {
                            *slot = val;
                        }
                    }
                    format!("fn:{}({})", decl.name.text, arg_vals.join(","))
                }
            }
            Call::Shape { shape, spread, fields } => {
                let s = self.checked.shapes.get(shape.0);
                let name = s.map_or("?", |sh| sh.name.text.as_str());
                let base_norm = spread.as_deref().map(|base| {
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        base,
                        depth.saturating_add(1),
                        visited,
                    )
                });
                // Canonicalize shape fields sorted by field name so declaration
                // reordering does not create spurious diffs, and expand copied
                // spread fields to `<base>.<field>` so explicit field copies
                // and `..base` normalize identically.
                let mut pairs: Vec<(String, String)> = fields
                    .iter()
                    .enumerate()
                    .map(|(idx, f)| {
                        let fname = s
                            .and_then(|sh| sh.fields.get(idx))
                            .map_or_else(|| format!("${idx}"), |fd| fd.name.text.clone());
                        let fval = match f {
                            crate::checked::ShapeField::Explicit(expr) => self.norm_expr_inner(
                                comp_id,
                                prop_env,
                                bound_params,
                                locals,
                                expr,
                                depth,
                                visited,
                            ),
                            crate::checked::ShapeField::Copied { field_name, .. } => {
                                let base = base_norm.as_deref().unwrap_or("?");
                                format!("{base}.{field_name}")
                            }
                        };
                        (fname, fval)
                    })
                    .collect();
                pairs.sort_by(|a, b| a.0.cmp(&b.0));
                let parts: Vec<String> = pairs
                    .into_iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect();
                format!("{name}({})", parts.join(","))
            }
            Call::TaggedVariant { of, variant, arguments } => {
                let ename = self
                    .checked
                    .tagged_enums
                    .get(of.0)
                    .map_or("?", |e| e.name.text.as_str());
                let vname = self
                    .checked
                    .tagged_enums
                    .get(of.0)
                    .and_then(|e| e.variants.get(*variant))
                    .map_or("?", |v| v.name.text.as_str());
                if arguments.is_empty() {
                    format!("{ename}.{vname}")
                } else {
                    let parts: Vec<String> = arguments
                        .iter()
                        .map(|arg| {
                            self.norm_expr_inner(
                                comp_id,
                                prop_env,
                                bound_params,
                                locals,
                                arg,
                                depth.saturating_add(1),
                                visited,
                            )
                        })
                        .collect();
                    format!("{ename}.{vname}({})", parts.join(","))
                }
            }
            Call::Pending(m) => format!(
                "pending({})",
                root.and_then(|r| r.mutations.get(*m))
                    .map_or("?", |x| x.name.text.as_str())
            ),
            Call::Failed(m) => format!(
                "failed({})",
                root.and_then(|r| r.mutations.get(*m))
                    .map_or("?", |x| x.name.text.as_str())
            ),
            Call::Failure(m) => format!(
                "failure({})",
                root.and_then(|r| r.mutations.get(*m))
                    .map_or("?", |x| x.name.text.as_str())
            ),
            Call::ReadPending(r) => format!(
                "pending({})",
                root.and_then(|rt| rt.reads.get(*r))
                    .map_or("?", |x| x.name.text.as_str())
            ),
            Call::ReadFailed(r) => format!(
                "failed({})",
                root.and_then(|rt| rt.reads.get(*r))
                    .map_or("?", |x| x.name.text.as_str())
            ),
            Call::ReadFailure(r) => format!(
                "failure({})",
                root.and_then(|rt| rt.reads.get(*r))
                    .map_or("?", |x| x.name.text.as_str())
            ),
            Call::Current(r) => format!(
                "current({})",
                root.and_then(|rt| rt.reads.get(*r))
                    .map_or("?", |x| x.name.text.as_str())
            ),
            Call::Since(of) => format!(
                "since({})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, of, depth, visited)
            ),
            Call::Valid { of, .. } => format!(
                "valid({})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, of, depth, visited)
            ),
            Call::Problem { of, .. } => format!(
                "problem({})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, of, depth, visited)
            ),
            Call::Router(rc) => match rc {
                RouterCall::New => "router.new".to_owned(),
                RouterCall::Path { route, values } => {
                    let rname = root
                        .and_then(|r| r.router.as_ref())
                        .and_then(|rt| rt.routes.get(*route))
                        .map_or("?", |rt| rt.name.text.as_str());
                    if values.is_empty() {
                        format!("path({rname})")
                    } else {
                        let args: Vec<String> = values
                            .iter()
                            .map(|v| {
                                self.norm_expr_inner(
                                    comp_id,
                                    prop_env,
                                    bound_params,
                                    locals,
                                    v,
                                    depth,
                                    visited,
                                )
                            })
                            .collect();
                        format!("path({rname},{})", args.join(","))
                    }
                }
                RouterCall::Change {
                    change,
                    router,
                    place,
                } => {
                    let r = self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        router,
                        depth,
                        visited,
                    );
                    let p = place
                        .as_deref()
                        .map(|e| {
                            self.norm_expr_inner(
                                comp_id,
                                prop_env,
                                bound_params,
                                locals,
                                e,
                                depth,
                                visited,
                            )
                        })
                        .unwrap_or_default();
                    format!("{change:?}({r},{p})")
                }
                RouterCall::Top { router } => format!(
                    "top({})",
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        router,
                        depth,
                        visited
                    )
                ),
                RouterCall::Depth { router } => format!(
                    "depth({})",
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        router,
                        depth,
                        visited
                    )
                ),
                RouterCall::Query { entry, name } => format!(
                    "query({},{name})",
                    self.norm_expr_inner(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        entry,
                        depth,
                        visited
                    )
                ),
            },
            Call::Env(field) => format!("env({field:?})"),
            Call::HasSlot(slot) => {
                if prop_env.filled_slots.contains(slot) {
                    "true".to_owned()
                } else {
                    "false".to_owned()
                }
            }
            Call::BuiltinLength(e) => format!(
                "length({})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, e, depth, visited)
            ),
            Call::BuiltinAbs(e) => format!(
                "abs({})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, e, depth, visited)
            ),
            Call::BuiltinParseDigits { text, width } => format!(
                "parse_digits({},{})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, text, depth, visited),
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, width, depth, visited),
            ),
            Call::BuiltinParseInt(e) => format!(
                "parse_int({})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, e, depth, visited)
            ),
            Call::BuiltinParseNumber(e) => format!(
                "parse_number({})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, e, depth, visited)
            ),
            Call::BuiltinMap { list, item_id, body } => {
                let l = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited);
                visited.matched_binders.push(Some(*item_id));
                let b = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, body, depth, visited);
                visited.matched_binders.pop();
                format!("map({l},{b})")
            }
            Call::BuiltinFilter { list, item_id, body } => {
                let l = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited);
                visited.matched_binders.push(Some(*item_id));
                let b = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, body, depth, visited);
                visited.matched_binders.pop();
                format!("filter({l},{b})")
            }
            Call::BuiltinFind { list, item_id, body } => {
                let l = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited);
                visited.matched_binders.push(Some(*item_id));
                let b = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, body, depth, visited);
                visited.matched_binders.pop();
                format!("find({l},{b})")
            }
            Call::BuiltinAny { list, item_id, body } => {
                let l = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited);
                visited.matched_binders.push(Some(*item_id));
                let b = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, body, depth, visited);
                visited.matched_binders.pop();
                format!("any({l},{b})")
            }
            Call::BuiltinAll { list, item_id, body } => {
                let l = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited);
                visited.matched_binders.push(Some(*item_id));
                let b = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, body, depth, visited);
                visited.matched_binders.pop();
                format!("all({l},{b})")
            }
            Call::BuiltinCount { list, item_id, body } => {
                let l = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited);
                visited.matched_binders.push(Some(*item_id));
                let b = self.norm_expr_inner(comp_id, prop_env, bound_params, locals, body, depth, visited);
                visited.matched_binders.pop();
                format!("count({l},{b})")
            }
            Call::BuiltinContains { list, value } => format!(
                "contains({},{})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited),
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, value, depth, visited)
            ),
            Call::BuiltinRemove { list, value } => format!(
                "remove({},{})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited),
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, value, depth, visited)
            ),
            Call::BuiltinAppend { list, value } => format!(
                "append({},{})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited),
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, value, depth, visited)
            ),
            Call::BuiltinToggle { list, value } => format!(
                "toggle({},{})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited),
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, value, depth, visited)
            ),
            Call::BuiltinRound { value, digits } => format!(
                "round({},{digits:?})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, value, depth, visited)
            ),
            Call::BuiltinSum { list, field } => format!(
                "sum({},{field:?})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited)
            ),
            Call::BuiltinSortBy { list, field, desc } => format!(
                "sort_by({},{field},{desc})",
                self.norm_expr_inner(comp_id, prop_env, bound_params, locals, list, depth, visited)
            ),
        }
    }

    fn fn_multi_use_params(
        &self,
        function: checked::FunctionId,
        decl: &checked::FunctionDecl,
        visited: &mut NormVisited,
    ) -> Vec<bool> {
        if let Some(cached) = visited.fn_multi_params.get(&function) {
            return cached.clone();
        }
        let mut counts = vec![0u8; decl.parameters.len()];
        let mut seen_matched = BTreeSet::new();
        self.count_param_reads(&decl.body, &mut counts, &mut seen_matched);
        let flags: Vec<bool> = counts.into_iter().map(|c| c > 1).collect();
        visited.fn_multi_params.insert(function, flags.clone());
        flags
    }

    fn count_param_reads(
        &self,
        expr: &Expr,
        counts: &mut [u8],
        seen_matched: &mut BTreeSet<usize>,
    ) {
        match &expr.kind {
            ExprKind::Number(_)
            | ExprKind::Boolean(_)
            | ExprKind::Text(_)
            | ExprKind::None
            | ExprKind::Duration(_)
            | ExprKind::Refused => {}
            ExprKind::Template(parts) => {
                for part in parts {
                    if let Part::Value(v) = part {
                        self.count_param_reads(v, counts, seen_matched);
                    }
                }
            }
            ExprKind::List(items) => {
                for item in items {
                    self.count_param_reads(item, counts, seen_matched);
                }
            }
            ExprKind::Read(read) => match read {
                Read::Parameter(idx) => {
                    if let Some(slot) = counts.get_mut(*idx) {
                        *slot = slot.saturating_add(1).min(2);
                    }
                }
                Read::Matched(id) => {
                    if let Some(subj) = self.checked.matched_subject(*id)
                        && seen_matched.insert(*id)
                    {
                        self.count_param_reads(subj, counts, seen_matched);
                        seen_matched.remove(id);
                    }
                }
                _ => {}
            },
            ExprKind::Field { of, .. }
            | ExprKind::Unwrap(of)
            | ExprKind::As(of)
            | ExprKind::Not(of)
            | ExprKind::Negative(of)
            | ExprKind::IsVariant { value: of, .. }
            | ExprKind::Given { value: of, .. } => self.count_param_reads(of, counts, seen_matched),
            ExprKind::Index { of, index } => {
                self.count_param_reads(of, counts, seen_matched);
                self.count_param_reads(index, counts, seen_matched);
            }
            ExprKind::Binary { left, right, .. } => {
                self.count_param_reads(left, counts, seen_matched);
                self.count_param_reads(right, counts, seen_matched);
            }
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                self.count_param_reads(condition, counts, seen_matched);
                self.count_param_reads(then, counts, seen_matched);
                self.count_param_reads(otherwise, counts, seen_matched);
            }
            ExprKind::Match { value, cases } => {
                self.count_param_reads(value, counts, seen_matched);
                for case in cases {
                    self.count_param_reads(&case.value, counts, seen_matched);
                }
            }
            ExprKind::Call(call) => match call {
                Call::Function { arguments, .. } => {
                    for arg in arguments {
                        self.count_param_reads(&arg.value, counts, seen_matched);
                    }
                }
                Call::Shape { spread, fields, .. } => {
                    for f in fields {
                        match f {
                            crate::checked::ShapeField::Explicit(e) => {
                                self.count_param_reads(e, counts, seen_matched);
                            }
                            crate::checked::ShapeField::Copied { .. } => {
                                if let Some(base) = spread.as_deref() {
                                    self.count_param_reads(base, counts, seen_matched);
                                }
                            }
                        }
                    }
                }
                Call::TaggedVariant { arguments, .. } => {
                    for arg in arguments {
                        self.count_param_reads(arg, counts, seen_matched);
                    }
                }
                Call::Since(e)
                | Call::Valid { of: e, .. }
                | Call::Problem { of: e, .. }
                | Call::BuiltinLength(e)
                | Call::BuiltinAbs(e)
                | Call::BuiltinParseInt(e)
                | Call::BuiltinParseNumber(e)
                | Call::BuiltinRound { value: e, .. }
                | Call::BuiltinSum { list: e, .. }
                | Call::BuiltinSortBy { list: e, .. } => {
                    self.count_param_reads(e, counts, seen_matched);
                }
                Call::BuiltinParseDigits { text: a, width: b }
                | Call::BuiltinMap { list: a, body: b, .. }
                | Call::BuiltinFilter { list: a, body: b, .. }
                | Call::BuiltinFind { list: a, body: b, .. }
                | Call::BuiltinAny { list: a, body: b, .. }
                | Call::BuiltinAll { list: a, body: b, .. }
                | Call::BuiltinCount { list: a, body: b, .. }
                | Call::BuiltinContains { list: a, value: b }
                | Call::BuiltinRemove { list: a, value: b }
                | Call::BuiltinAppend { list: a, value: b }
                | Call::BuiltinToggle { list: a, value: b } => {
                    self.count_param_reads(a, counts, seen_matched);
                    self.count_param_reads(b, counts, seen_matched);
                }
                Call::Router(rc) => match rc {
                    RouterCall::New => {}
                    RouterCall::Path { values, .. } => {
                        for v in values {
                            self.count_param_reads(v, counts, seen_matched);
                        }
                    }
                    RouterCall::Change { router, place, .. } => {
                        self.count_param_reads(router, counts, seen_matched);
                        if let Some(p) = place {
                            self.count_param_reads(p, counts, seen_matched);
                        }
                    }
                    RouterCall::Top { router: e }
                    | RouterCall::Depth { router: e }
                    | RouterCall::Query { entry: e, .. } => {
                        self.count_param_reads(e, counts, seen_matched);
                    }
                },
                Call::Pending(_)
                | Call::Failed(_)
                | Call::Failure(_)
                | Call::ReadPending(_)
                | Call::ReadFailed(_)
                | Call::ReadFailure(_)
                | Call::Current(_)
                | Call::Env(_)
                | Call::HasSlot(_) => {}
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn hash_expr<'e>(
        &'e self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &ParamScope<'e, '_>,
        locals: &BTreeMap<usize, String>,
        expr: &'e Expr,
        visited: &mut NormVisited,
        hash: &mut u64,
    ) {
        fn mix(h: &mut u64, bytes: &[u8]) {
            for &b in bytes {
                *h ^= u64::from(b);
                *h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        fn mix_str(h: &mut u64, tag: &[u8], text: &str) {
            mix(h, tag);
            mix(h, &(text.len() as u64).to_le_bytes());
            mix(h, text.as_bytes());
        }
        let comp = self.checked.components.get(comp_id.0);
        let root = self.checked.components.get(self.checked.root.0);
        match &expr.kind {
            ExprKind::Number(n) => {
                mix(hash, b"NUM:");
                let canonical = if *n == 0.0 { 0.0_f64 } else { *n };
                mix(hash, &canonical.to_bits().to_le_bytes());
            }
            ExprKind::Boolean(b) => mix(hash, if *b { b"BOOL:1" } else { b"BOOL:0" }),
            ExprKind::Text(s) => mix_str(hash, b"TXT:", s),
            ExprKind::None => mix(hash, b"NONE"),
            ExprKind::Duration(d) => mix_str(hash, b"DUR:", &format_duration(*d)),
            ExprKind::Template(parts) => {
                mix(hash, b"TPL:");
                mix(hash, &(parts.len() as u64).to_le_bytes());
                for part in parts {
                    match part {
                        Part::Text(t) => mix_str(hash, b"T:", t),
                        Part::Value(v) => {
                            mix(hash, b"V:");
                            self.hash_expr(comp_id, prop_env, bound_params, locals, v, visited, hash);
                        }
                    }
                }
            }
            ExprKind::List(items) => {
                mix(hash, b"LST:");
                mix(hash, &(items.len() as u64).to_le_bytes());
                for item in items {
                    self.hash_expr(comp_id, prop_env, bound_params, locals, item, visited, hash);
                }
            }
            ExprKind::Read(read) => match read {
                Read::Prop(idx) => {
                    if let Some(v) = prop_env.values.get(idx) {
                        mix_str(hash, b"PROP_SUB:", v);
                    } else {
                        let name = comp
                            .and_then(|c| c.props.get(*idx))
                            .map_or("?", |p| p.name.text.as_str());
                        mix_str(hash, b"PROP:", name);
                    }
                }
                Read::State(idx) => {
                    let name = comp
                        .and_then(|c| c.states.get(*idx))
                        .map_or("?", |s| s.name.text.as_str());
                    mix_str(hash, b"STATE:", name);
                }
                Read::Derive(idx) => {
                    if let Some(&cached) = visited.derive_hashes.get(&(comp_id, *idx)) {
                        mix(hash, b"DRV:");
                        mix(hash, &cached.to_le_bytes());
                    } else if visited.derives.len().saturating_add(visited.facts.len()) < 48
                        && visited.derives.insert((comp_id, *idx))
                    {
                        let mut dh = 0xcbf2_9ce4_8422_2325_u64;
                        if let Some(d) = comp.and_then(|c| c.derives.get(*idx)) {
                            self.hash_expr(
                                comp_id,
                                prop_env,
                                &ParamScope::Top(&[]),
                                &BTreeMap::new(),
                                &d.value,
                                visited,
                                &mut dh,
                            );
                        }
                        visited.derives.remove(&(comp_id, *idx));
                        visited.derive_hashes.insert((comp_id, *idx), dh);
                        mix(hash, b"DRV:");
                        mix(hash, &dh.to_le_bytes());
                    } else {
                        let name = comp
                            .and_then(|c| c.derives.get(*idx))
                            .map_or("?", |d| d.name.text.as_str());
                        mix_str(hash, b"DRV_CYC:", name);
                    }
                }
                Read::Parameter(idx) => match bound_params {
                    ParamScope::Top(params) => {
                        if let Some(v) = params.get(*idx) {
                            mix_str(hash, b"PARAM_SUB:", v);
                        } else {
                            mix(hash, b"PARAM:");
                            mix(hash, &idx.to_le_bytes());
                        }
                    }
                    ParamScope::FnCall {
                        owner,
                        args,
                        multi_use,
                        caller_comp,
                        caller_prop_env,
                        caller_params,
                        caller_locals,
                        caller_binders_len,
                        hash_cache,
                        ..
                    } => match args.get(*idx).copied() {
                        Some(Some(arg_expr)) => {
                            let cur_len = visited.matched_binders.len();
                            let is_multi = multi_use.get(*idx).copied().unwrap_or(false);
                            if is_multi {
                                let key = (*idx, cur_len, visited.match_arm_depth);
                                if let Some(&cached) = hash_cache.borrow().get(&key) {
                                    mix(hash, b"PARAM_MEMO:");
                                    mix(hash, &cached.to_le_bytes());
                                } else {
                                    let mask_start = (*caller_binders_len).min(cur_len);
                                    let mask_len = cur_len.saturating_sub(mask_start);
                                    let saved: Vec<Option<usize>> = visited
                                        .matched_binders
                                        .iter_mut()
                                        .skip(mask_start)
                                        .take(mask_len)
                                        .map(Option::take)
                                        .collect();
                                    let removed = visited.functions.remove(owner);
                                    let mut ah = 0xcbf2_9ce4_8422_2325_u64;
                                    self.hash_expr(
                                        *caller_comp,
                                        caller_prop_env,
                                        caller_params,
                                        caller_locals,
                                        arg_expr,
                                        visited,
                                        &mut ah,
                                    );
                                    if removed {
                                        visited.functions.insert(*owner);
                                    }
                                    for (slot, orig) in visited
                                        .matched_binders
                                        .iter_mut()
                                        .skip(mask_start)
                                        .take(mask_len)
                                        .zip(saved)
                                    {
                                        *slot = orig;
                                    }
                                    hash_cache.borrow_mut().insert(key, ah);
                                    mix(hash, b"PARAM_MEMO:");
                                    mix(hash, &ah.to_le_bytes());
                                }
                            } else {
                                let mask_start = (*caller_binders_len).min(cur_len);
                                let mask_len = cur_len.saturating_sub(mask_start);
                                let saved: Vec<Option<usize>> = visited
                                    .matched_binders
                                    .iter_mut()
                                    .skip(mask_start)
                                    .take(mask_len)
                                    .map(Option::take)
                                    .collect();
                                let removed = visited.functions.remove(owner);
                                self.hash_expr(
                                    *caller_comp,
                                    caller_prop_env,
                                    caller_params,
                                    caller_locals,
                                    arg_expr,
                                    visited,
                                    hash,
                                );
                                if removed {
                                    visited.functions.insert(*owner);
                                }
                                for (slot, orig) in visited
                                    .matched_binders
                                    .iter_mut()
                                    .skip(mask_start)
                                    .take(mask_len)
                                    .zip(saved)
                                {
                                    *slot = orig;
                                }
                            }
                        }
                        Some(None) => mix(hash, b"NONE"),
                        None => {
                            mix(hash, b"PARAM:");
                            mix(hash, &idx.to_le_bytes());
                        }
                    },
                },
                Read::Let(idx) => {
                    if let Some(v) = locals.get(idx) {
                        mix_str(hash, b"LET_SUB:", v);
                    } else {
                        mix(hash, b"LET:");
                        mix(hash, &idx.to_le_bytes());
                    }
                }
                Read::Fact(fid) => {
                    if let Some(&cached) = visited.fact_hashes.get(fid) {
                        mix(hash, b"FACT:");
                        mix(hash, &cached.to_le_bytes());
                    } else if visited.derives.len().saturating_add(visited.facts.len()) < 48
                        && visited.facts.insert(*fid)
                    {
                        let mut fh = 0xcbf2_9ce4_8422_2325_u64;
                        if let Some(f) = self.checked.facts.get(fid.0) {
                            self.hash_expr(
                                self.checked.root,
                                &PropEnv::default(),
                                &ParamScope::Top(&[]),
                                &BTreeMap::new(),
                                &f.value,
                                visited,
                                &mut fh,
                            );
                        }
                        visited.facts.remove(fid);
                        visited.fact_hashes.insert(*fid, fh);
                        mix(hash, b"FACT:");
                        mix(hash, &fh.to_le_bytes());
                    } else {
                        let name = self
                            .checked
                            .facts
                            .get(fid.0)
                            .map_or("?", |f| f.name.text.as_str());
                        mix_str(hash, b"FACT_CYC:", name);
                    }
                }
                Read::Resource(rid) => {
                    let name = self
                        .checked
                        .resources
                        .get(rid.0)
                        .map_or("?", |r| r.name.text.as_str());
                    mix_str(hash, b"RES:", name);
                }
                Read::Value { of, value } => {
                    let member = self
                        .checked
                        .members(*of)
                        .get(*value)
                        .map_or("?", String::as_str);
                    mix_str(hash, b"ENUM:", member);
                }
                Read::AppOpen => mix(hash, b"APP_OPEN"),
                Read::Mutation(idx) => {
                    let name = root
                        .and_then(|r| r.mutations.get(*idx))
                        .map_or("?", |m| m.name.text.as_str());
                    mix_str(hash, b"MUT:", name);
                }
                Read::Asked(idx) => {
                    let name = root
                        .and_then(|r| r.reads.get(*idx))
                        .map_or("?", |rd| rd.name.text.as_str());
                    mix_str(hash, b"READ:", name);
                }
                Read::Matched(id) => {
                    if let Some(subj) = self.checked.matched_subject(*id) {
                        mix(hash, b"MATCHED:");
                        self.hash_expr(comp_id, prop_env, bound_params, locals, subj, visited, hash);
                        if let Some(Some(checked::MatchedExtract { enum_id, from, .. })) =
                            self.checked.matched_extract.get(*id)
                        {
                            let ename = self
                                .checked
                                .tagged_enums
                                .get(enum_id.0)
                                .map_or("?", |e| e.name.text.as_str());
                            mix_str(hash, b"::", ename);
                            let mut slots: Vec<String> = from
                                .iter()
                                .map(|(vid, fidx)| {
                                    let vname = self
                                        .checked
                                        .tagged_enums
                                        .get(enum_id.0)
                                        .and_then(|e| e.variants.get(*vid))
                                        .map_or("?", |v| v.name.text.as_str());
                                    format!("{vname}#{fidx}")
                                })
                                .collect();
                            slots.sort_unstable();
                            for slot in slots {
                                mix_str(hash, b"#", &slot);
                            }
                        }
                    } else if let Some(pos) =
                        visited.matched_binders.iter().rposition(|&b| b == Some(*id))
                    {
                        if let Some((arm_depth, slots)) = visited.matched_binder_slots.get(id) {
                            let rel_arm = visited
                                .match_arm_depth
                                .saturating_sub(1)
                                .saturating_sub(*arm_depth);
                            mix(hash, b"CASE_SLOT:");
                            mix(hash, &rel_arm.to_le_bytes());
                            mix_str(hash, b"::", slots);
                        } else {
                            let db = visited
                                .matched_binders
                                .len()
                                .saturating_sub(1)
                                .saturating_sub(pos);
                            mix(hash, b"MATCHED_DB:");
                            mix(hash, &db.to_le_bytes());
                        }
                    } else {
                        mix(hash, b"MATCHED:");
                    }
                }
            },
            ExprKind::Field { of, field } => {
                mix(hash, b"FLD:");
                self.hash_expr(comp_id, prop_env, bound_params, locals, of, visited, hash);
                let field_name = match field {
                    Field::Shape { shape, index } => self
                        .checked
                        .shapes
                        .get(shape.0)
                        .and_then(|s| s.fields.get(*index))
                        .map_or("?", |f| f.name.text.as_str()),
                    Field::Entry(EntryField::Id) => "id",
                    Field::Entry(EntryField::Name) => "name",
                    Field::Entry(EntryField::Params) => "params",
                    Field::Entry(EntryField::Presented) => "presented",
                    Field::Entry(EntryField::Param { name, .. }) => name.as_str(),
                };
                mix_str(hash, b".", field_name);
            }
            ExprKind::Index { of, index } => {
                mix(hash, b"IDX:");
                self.hash_expr(comp_id, prop_env, bound_params, locals, of, visited, hash);
                mix(hash, b"[");
                self.hash_expr(comp_id, prop_env, bound_params, locals, index, visited, hash);
            }
            ExprKind::Unwrap(inner) => {
                self.hash_expr(comp_id, prop_env, bound_params, locals, inner, visited, hash);
            }
            ExprKind::As(inner) => {
                self.hash_expr(comp_id, prop_env, bound_params, locals, inner, visited, hash);
            }
            ExprKind::Not(inner) => {
                if let Some(b) = Self::eval_has_slot_bool(expr, &prop_env.filled_slots, 0) {
                    mix(hash, if b { b"BOOL:1" } else { b"BOOL:0" });
                    return;
                }
                mix(hash, b"NOT:");
                self.hash_expr(comp_id, prop_env, bound_params, locals, inner, visited, hash);
            }
            ExprKind::Negative(inner) => {
                mix(hash, b"NEG:");
                self.hash_expr(comp_id, prop_env, bound_params, locals, inner, visited, hash);
            }
            ExprKind::IsVariant { value, of, variant } => {
                let ename = self
                    .checked
                    .tagged_enums
                    .get(of.0)
                    .map_or("?", |e| e.name.text.as_str());
                let vname = self
                    .checked
                    .tagged_enums
                    .get(of.0)
                    .and_then(|e| e.variants.get(*variant))
                    .map_or("?", |v| v.name.text.as_str());
                mix_str(hash, b"ISV:", ename);
                mix_str(hash, b".", vname);
                self.hash_expr(comp_id, prop_env, bound_params, locals, value, visited, hash);
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                if let Some(b) = Self::eval_has_slot_bool(expr, &prop_env.filled_slots, 0) {
                    mix(hash, if b { b"BOOL:1" } else { b"BOOL:0" });
                    return;
                }
                if *operator == crate::syntax::Operator::And {
                    if Self::eval_has_slot_bool(left, &prop_env.filled_slots, 0) == Some(true) {
                        self.hash_expr(comp_id, prop_env, bound_params, locals, right, visited, hash);
                        return;
                    }
                    if Self::eval_has_slot_bool(right, &prop_env.filled_slots, 0) == Some(true) {
                        self.hash_expr(comp_id, prop_env, bound_params, locals, left, visited, hash);
                        return;
                    }
                } else if *operator == crate::syntax::Operator::Or {
                    if Self::eval_has_slot_bool(left, &prop_env.filled_slots, 0) == Some(false) {
                        self.hash_expr(comp_id, prop_env, bound_params, locals, right, visited, hash);
                        return;
                    }
                    if Self::eval_has_slot_bool(right, &prop_env.filled_slots, 0) == Some(false) {
                        self.hash_expr(comp_id, prop_env, bound_params, locals, left, visited, hash);
                        return;
                    }
                }
                mix_str(hash, b"BIN:", &format!("{operator:?}"));
                self.hash_expr(comp_id, prop_env, bound_params, locals, left, visited, hash);
                mix(hash, b"|");
                self.hash_expr(comp_id, prop_env, bound_params, locals, right, visited, hash);
            }
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                if let Some(b) = Self::eval_has_slot_bool(condition, &prop_env.filled_slots, 0) {
                    self.hash_expr(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        if b { then } else { otherwise },
                        visited,
                        hash,
                    );
                    return;
                }
                mix(hash, b"IF:");
                self.hash_expr(comp_id, prop_env, bound_params, locals, condition, visited, hash);
                mix(hash, b"?");
                self.hash_expr(comp_id, prop_env, bound_params, locals, then, visited, hash);
                mix(hash, b":");
                self.hash_expr(comp_id, prop_env, bound_params, locals, otherwise, visited, hash);
            }
            ExprKind::Match { value, cases } => {
                let lookup = |slot: &Option<String>| Some(prop_env.filled_slots.contains(slot));
                if let Some((val, true)) = checked::eval_slot_const(value, &lookup, None, 0)
                    && let Some(idx) = checked::match_slot_case(cases, &val, None)
                    && let Some(case) = cases.get(idx)
                {
                    self.hash_expr(comp_id, prop_env, bound_params, locals, &case.value, visited, hash);
                    return;
                }
                mix(hash, b"MATCH:");
                self.hash_expr(comp_id, prop_env, bound_params, locals, value, visited, hash);
                for case in cases {
                    mix_str(hash, b"ARM:", &self.norm_pattern(&value.ty, &case.pattern));
                    let saved = visited.matched_binders.len();
                    let this_arm_depth = visited.match_arm_depth;
                    visited.match_arm_depth = visited.match_arm_depth.saturating_add(1);
                    let mut saved_slots: Vec<(usize, Option<(usize, String)>)> = Vec::new();
                    if let Some(id) = case.declares {
                        visited.matched_binders.push(Some(id));
                    }
                    for (b_idx, &(id, _)) in case.bindings.iter().enumerate() {
                        if let Pattern::TaggedVariant { of, alts } = &case.pattern {
                            let slots = self.norm_tagged_binding_slots(*of, alts, b_idx);
                            let prev = visited.matched_binder_slots.insert(id, (this_arm_depth, slots));
                            saved_slots.push((id, prev));
                        }
                        visited.matched_binders.push(Some(id));
                    }
                    self.hash_expr(comp_id, prop_env, bound_params, locals, &case.value, visited, hash);
                    visited.match_arm_depth = this_arm_depth;
                    visited.matched_binders.truncate(saved);
                    for (id, prev) in saved_slots.into_iter().rev() {
                        match prev {
                            Some(old) => {
                                visited.matched_binder_slots.insert(id, old);
                            }
                            None => {
                                visited.matched_binder_slots.remove(&id);
                            }
                        }
                    }
                }
            }
            ExprKind::Given { value, equal } => {
                mix(hash, if *equal { b"GIVEN_EQ:" } else { b"GIVEN_NE:" });
                self.hash_expr(comp_id, prop_env, bound_params, locals, value, visited, hash);
            }
            ExprKind::Call(call) => match call {
                Call::Function {
                    function,
                    arguments,
                } => {
                    if let Some(decl) = self.checked.functions.get(function.0) {
                        if visited.functions.insert(*function) {
                            let mut arg_exprs: Vec<Option<&'e Expr>> =
                                vec![None; decl.parameters.len()];
                            for a in arguments {
                                let To::Parameter(pos) = a.to;
                                if let Some(slot) = arg_exprs.get_mut(pos) {
                                    *slot = Some(&a.value);
                                }
                            }
                            let multi_use = self.fn_multi_use_params(*function, decl, visited);
                            let fn_scope = ParamScope::FnCall {
                                owner: *function,
                                args: arg_exprs,
                                multi_use,
                                caller_comp: comp_id,
                                caller_prop_env: prop_env,
                                caller_params: bound_params,
                                caller_locals: locals,
                                caller_binders_len: visited.matched_binders.len(),
                                norm_cache: RefCell::new(BTreeMap::new()),
                                hash_cache: RefCell::new(BTreeMap::new()),
                            };
                            self.hash_expr(
                                comp_id,
                                &PropEnv::default(),
                                &fn_scope,
                                &BTreeMap::new(),
                                &decl.body,
                                visited,
                                hash,
                            );
                            visited.functions.remove(function);
                        } else {
                            mix_str(hash, b"FN_CYC:", &decl.name.text);
                            let mut arg_exprs: Vec<Option<&'e Expr>> =
                                vec![None; decl.parameters.len()];
                            for a in arguments {
                                let To::Parameter(pos) = a.to;
                                if let Some(slot) = arg_exprs.get_mut(pos) {
                                    *slot = Some(&a.value);
                                }
                            }
                            for arg in arg_exprs {
                                mix(hash, b",");
                                match arg {
                                    Some(e) => self.hash_expr(
                                        comp_id,
                                        prop_env,
                                        bound_params,
                                        locals,
                                        e,
                                        visited,
                                        hash,
                                    ),
                                    None => mix(hash, b"NONE"),
                                }
                            }
                        }
                    } else {
                        mix(hash, b"FN:?");
                    }
                }
                Call::Shape { shape, spread, fields } => {
                    let s = self.checked.shapes.get(shape.0);
                    mix_str(hash, b"SHAPE:", s.map_or("?", |sh| sh.name.text.as_str()));
                    let mut pairs: Vec<(String, u64)> = fields
                        .iter()
                        .enumerate()
                        .map(|(idx, f)| {
                            let fname = s
                                .and_then(|sh| sh.fields.get(idx))
                                .map_or_else(|| format!("${idx}"), |fd| fd.name.text.clone());
                            let mut fh = 0xcbf2_9ce4_8422_2325_u64;
                            match f {
                                crate::checked::ShapeField::Explicit(expr) => {
                                    self.hash_expr(comp_id, prop_env, bound_params, locals, expr, visited, &mut fh);
                                }
                                crate::checked::ShapeField::Copied { field_name, .. } => {
                                    mix(&mut fh, b"FLD:");
                                    if let Some(base) = spread.as_deref() {
                                        self.hash_expr(comp_id, prop_env, bound_params, locals, base, visited, &mut fh);
                                    }
                                    mix_str(&mut fh, b".", field_name);
                                }
                            }
                            (fname, fh)
                        })
                        .collect();
                    pairs.sort_by(|a, b| a.0.cmp(&b.0));
                    for (fname, fh) in pairs {
                        mix_str(hash, b"SF:", &fname);
                        mix(hash, &fh.to_le_bytes());
                    }
                }
                Call::TaggedVariant { of, variant, arguments } => {
                    let ename = self
                        .checked
                        .tagged_enums
                        .get(of.0)
                        .map_or("?", |e| e.name.text.as_str());
                    let vname = self
                        .checked
                        .tagged_enums
                        .get(of.0)
                        .and_then(|e| e.variants.get(*variant))
                        .map_or("?", |v| v.name.text.as_str());
                    mix_str(hash, b"TAGV:", ename);
                    mix_str(hash, b".", vname);
                    for arg in arguments {
                        mix(hash, b",");
                        self.hash_expr(comp_id, prop_env, bound_params, locals, arg, visited, hash);
                    }
                }
                Call::Pending(m) => mix_str(
                    hash,
                    b"PEND:",
                    root.and_then(|r| r.mutations.get(*m)).map_or("?", |x| x.name.text.as_str()),
                ),
                Call::Failed(m) => mix_str(
                    hash,
                    b"FAIL:",
                    root.and_then(|r| r.mutations.get(*m)).map_or("?", |x| x.name.text.as_str()),
                ),
                Call::Failure(m) => mix_str(
                    hash,
                    b"FLR:",
                    root.and_then(|r| r.mutations.get(*m)).map_or("?", |x| x.name.text.as_str()),
                ),
                Call::ReadPending(r) => mix_str(
                    hash,
                    b"RPEND:",
                    root.and_then(|rt| rt.reads.get(*r)).map_or("?", |x| x.name.text.as_str()),
                ),
                Call::ReadFailed(r) => mix_str(
                    hash,
                    b"RFAIL:",
                    root.and_then(|rt| rt.reads.get(*r)).map_or("?", |x| x.name.text.as_str()),
                ),
                Call::ReadFailure(r) => mix_str(
                    hash,
                    b"RFLR:",
                    root.and_then(|rt| rt.reads.get(*r)).map_or("?", |x| x.name.text.as_str()),
                ),
                Call::Current(r) => mix_str(
                    hash,
                    b"CURR:",
                    root.and_then(|rt| rt.reads.get(*r)).map_or("?", |x| x.name.text.as_str()),
                ),
                Call::Since(of) => {
                    mix(hash, b"SINCE:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, of, visited, hash);
                }
                Call::Valid { of, .. } => {
                    mix(hash, b"VALID:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, of, visited, hash);
                }
                Call::Problem { of, .. } => {
                    mix(hash, b"PROB:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, of, visited, hash);
                }
                Call::Router(rc) => match rc {
                    RouterCall::New => mix(hash, b"RTR_NEW"),
                    RouterCall::Path { route, values } => {
                        let rname = root
                            .and_then(|r| r.router.as_ref())
                            .and_then(|rt| rt.routes.get(*route))
                            .map_or("?", |rt| rt.name.text.as_str());
                        mix_str(hash, b"RTR_PATH:", rname);
                        for v in values {
                            self.hash_expr(comp_id, prop_env, bound_params, locals, v, visited, hash);
                        }
                    }
                    RouterCall::Change {
                        change,
                        router,
                        place,
                    } => {
                        mix_str(hash, b"RTR_CHG:", &format!("{change:?}"));
                        self.hash_expr(comp_id, prop_env, bound_params, locals, router, visited, hash);
                        mix(hash, b",");
                        if let Some(p) = place.as_deref() {
                            self.hash_expr(comp_id, prop_env, bound_params, locals, p, visited, hash);
                        }
                    }
                    RouterCall::Top { router } => {
                        mix(hash, b"RTR_TOP:");
                        self.hash_expr(comp_id, prop_env, bound_params, locals, router, visited, hash);
                    }
                    RouterCall::Depth { router } => {
                        mix(hash, b"RTR_DEPTH:");
                        self.hash_expr(comp_id, prop_env, bound_params, locals, router, visited, hash);
                    }
                    RouterCall::Query { entry, name } => {
                        mix_str(hash, b"RTR_Q:", name);
                        self.hash_expr(comp_id, prop_env, bound_params, locals, entry, visited, hash);
                    }
                },
                Call::Env(field) => mix_str(hash, b"ENV:", &format!("{field:?}")),
                Call::HasSlot(slot) => mix(
                    hash,
                    if prop_env.filled_slots.contains(slot) {
                        b"BOOL:1"
                    } else {
                        b"BOOL:0"
                    },
                ),
                Call::BuiltinLength(e) => {
                    mix(hash, b"LEN:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, e, visited, hash);
                }
                Call::BuiltinAbs(e) => {
                    mix(hash, b"ABS:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, e, visited, hash);
                }
                Call::BuiltinParseDigits { text, width } => {
                    mix(hash, b"PDIG:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, text, visited, hash);
                    mix(hash, b",");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, width, visited, hash);
                }
                Call::BuiltinParseInt(e) => {
                    mix(hash, b"PINT:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, e, visited, hash);
                }
                Call::BuiltinParseNumber(e) => {
                    mix(hash, b"PNUM:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, e, visited, hash);
                }
                Call::BuiltinMap { list, item_id, body } => {
                    mix(hash, b"MAP:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    visited.matched_binders.push(Some(*item_id));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, body, visited, hash);
                    visited.matched_binders.pop();
                }
                Call::BuiltinFilter { list, item_id, body } => {
                    mix(hash, b"FILT:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    visited.matched_binders.push(Some(*item_id));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, body, visited, hash);
                    visited.matched_binders.pop();
                }
                Call::BuiltinFind { list, item_id, body } => {
                    mix(hash, b"FIND:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    visited.matched_binders.push(Some(*item_id));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, body, visited, hash);
                    visited.matched_binders.pop();
                }
                Call::BuiltinAny { list, item_id, body } => {
                    mix(hash, b"ANY:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    visited.matched_binders.push(Some(*item_id));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, body, visited, hash);
                    visited.matched_binders.pop();
                }
                Call::BuiltinAll { list, item_id, body } => {
                    mix(hash, b"ALL:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    visited.matched_binders.push(Some(*item_id));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, body, visited, hash);
                    visited.matched_binders.pop();
                }
                Call::BuiltinCount { list, item_id, body } => {
                    mix(hash, b"CNT:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    visited.matched_binders.push(Some(*item_id));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, body, visited, hash);
                    visited.matched_binders.pop();
                }
                Call::BuiltinContains { list, value } => {
                    mix(hash, b"CONTAINS:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, value, visited, hash);
                }
                Call::BuiltinRemove { list, value } => {
                    mix(hash, b"REMOVE:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, value, visited, hash);
                }
                Call::BuiltinAppend { list, value } => {
                    mix(hash, b"APPEND:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, value, visited, hash);
                }
                Call::BuiltinToggle { list, value } => {
                    mix(hash, b"TOGGLE:");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                    mix(hash, b",");
                    self.hash_expr(comp_id, prop_env, bound_params, locals, value, visited, hash);
                }
                Call::BuiltinRound { value, digits } => {
                    mix_str(hash, b"RND:", &format!("{digits:?}"));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, value, visited, hash);
                }
                Call::BuiltinSum { list, field } => {
                    mix_str(hash, b"SUM:", &format!("{field:?}"));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                }
                Call::BuiltinSortBy { list, field, desc } => {
                    mix_str(hash, b"SORT:", &format!("{field}:{desc}"));
                    self.hash_expr(comp_id, prop_env, bound_params, locals, list, visited, hash);
                }
            },
            ExprKind::Refused => mix(hash, b"REFUSED"),
        }
    }

    fn norm_pattern(&self, subject_ty: &Ty, pattern: &Pattern) -> String {
        match pattern {
            Pattern::None | Pattern::NotGiven => "none".to_owned(),
            Pattern::Else => {
                if matches!(subject_ty, Ty::Optional(_)) {
                    "some".to_owned()
                } else {
                    "_".to_owned()
                }
            }
            Pattern::Enum { of, values } => {
                let members = self.checked.members(*of);
                let mut names: Vec<&str> = values
                    .iter()
                    .filter_map(|&idx| members.get(idx).map(String::as_str))
                    .collect();
                names.sort_unstable();
                names.join("|")
            }
            Pattern::TaggedVariant { of, alts } => {
                let ename = self
                    .checked
                    .tagged_enums
                    .get(of.0)
                    .map_or("?", |e| e.name.text.as_str());
                let mut names: Vec<&str> = alts
                    .iter()
                    .filter_map(|alt| {
                        self.checked
                            .tagged_enums
                            .get(of.0)
                            .and_then(|e| e.variants.get(alt.variant))
                            .map(|v| v.name.text.as_str())
                    })
                    .collect();
                names.sort_unstable();
                format!("{ename}::{}", names.join("|"))
            }
            Pattern::Text(values) => {
                let mut parts: Vec<String> = values.iter().map(|s| format!("{s:?}")).collect();
                parts.sort_unstable();
                parts.join("|")
            }
            Pattern::Number(values) => {
                let mut nums: Vec<f64> = values
                    .iter()
                    .map(|&v| if v == 0.0 { 0.0 } else { v })
                    .collect();
                nums.sort_by(f64::total_cmp);
                nums.into_iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join("|")
            }
        }
    }

    fn norm_tagged_binding_slots(
        &self,
        of: checked::TaggedEnumId,
        alts: &[checked::TaggedVariantAlt],
        b_idx: usize,
    ) -> String {
        let ename = self
            .checked
            .tagged_enums
            .get(of.0)
            .map_or("?", |e| e.name.text.as_str());
        let mut slots: Vec<String> = alts
            .iter()
            .filter_map(|alt| {
                let fidx = alt.field_indices.get(b_idx)?;
                let vname = self
                    .checked
                    .tagged_enums
                    .get(of.0)
                    .and_then(|e| e.variants.get(alt.variant))
                    .map_or("?", |v| v.name.text.as_str());
                Some(format!("{vname}#{fidx}"))
            })
            .collect();
        slots.sort_unstable();
        format!("{ename}[{}]", slots.join("|"))
    }
}

fn current_guard_path(branch_path: &[String]) -> Option<String> {
    if branch_path.is_empty() {
        None
    } else {
        Some(branch_path.join(" & "))
    }
}

fn record_branch_effect(branch_path: &[String], effect: &str, acc: &mut ActionAcc) {
    if !branch_path.is_empty() {
        acc.guards
            .insert(format!("{} => {effect}", branch_path.join(" & ")));
    }
}

fn mutation_mode_str(mode: Option<Mode>) -> &'static str {
    match mode {
        None => "drop",
        Some(Mode::Latest) => "latest",
        Some(Mode::Queue) => "queue",
        Some(Mode::Parallel) => "parallel",
    }
}

#[derive(Default)]
struct ActionAcc {
    needs: BTreeSet<String>,
    calls_by_key: BTreeMap<(String, &'static str, Option<String>, String, Option<String>), CallEffect>,
    mutations: BTreeSet<MutationEffect>,
    state_writes: BTreeSet<String>,
    nav_ops: BTreeSet<String>,
    refreshes: BTreeSet<String>,
    guards: BTreeSet<String>,
    metadata: BTreeMap<String, String>,
}

impl ActionAcc {
    fn record_call(&mut self, call: CallEffect) {
        let key = (
            call.target.clone(),
            call.kind,
            call.mutation.clone(),
            call.args_fingerprint.clone(),
            call.guard_path.clone(),
        );
        match self.calls_by_key.get(&key) {
            Some(existing) if existing.witness_path.len() <= call.witness_path.len() => {}
            _ => {
                self.calls_by_key.insert(key, call);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn into_entry(
        mut self,
        key: String,
        kind: EntryKind,
        label: String,
        route: Option<String>,
        use_site_path: Vec<String>,
        control_key: Option<String>,
        binding_name: Option<String>,
        text_hint: Option<String>,
        extra_meta: BTreeMap<String, String>,
    ) -> EntrySummary {
        self.metadata.extend(extra_meta);
        EntrySummary {
            key,
            kind,
            label,
            route,
            use_site_path,
            control_key,
            binding_name,
            text_hint,
            needs: self.needs,
            calls: self.calls_by_key.into_values().collect(),
            mutations: self.mutations.into_iter().collect(),
            state_writes: self.state_writes,
            nav_ops: self.nav_ops,
            refreshes: self.refreshes,
            guards: self.guards,
            metadata: self.metadata,
        }
    }
}

fn resolve_capability_pattern(
    pat: &CapabilityPattern,
    parameters: &[checked::FieldDecl],
    arguments: &[Argument],
) -> Option<String> {
    if let Some(static_id) = pat.static_id() {
        return Some(static_id.to_owned());
    }
    let mut resolved = String::new();
    for seg in &pat.segments {
        match seg {
            CapabilitySegment::Literal(lit) => resolved.push_str(lit),
            CapabilitySegment::Param(param_name) => {
                let param_pos = parameters
                    .iter()
                    .position(|f| f.name.text == *param_name)?;
                let arg = arguments
                    .iter()
                    .find(|a| matches!(a.to, To::Parameter(p) if p == param_pos))?;
                match &arg.value.kind {
                    ExprKind::Text(s) => resolved.push_str(s),
                    _ => return None,
                }
            }
        }
    }
    Some(resolved)
}

fn static_text_hint_with_overrides(el: &ElementDecl, slot_env: Option<&DiffSlotEnv<'_, '_>>) -> Option<String> {
    if let Some(env) = slot_env {
        let is_root = env.root_span == Some(el.span);
        let overridden_text = env.overrides.iter().rev().find_map(|ao| {
            let matched = (is_root && ao.target == words::ROOT)
                || el.id.as_ref().is_some_and(|id| ao.target == id.text);
            if matched
                && let Some(checked::OverrideContent::Text { text, .. }) = &ao.ov.content
            {
                Some(text.as_str())
            } else {
                None
            }
        });
        if let Some(s) = overridden_text {
            let trimmed = s.trim();
            return (!trimmed.is_empty()).then(|| json_string(trimmed));
        }
    }
    if let Some(content) = &el.content
        && let ExprKind::Text(s) = &content.expr().kind
    {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(json_string(trimmed));
        }
    }
    for child in &el.children {
        if let ViewNode::Element(child_el) = child
            && let Some(hint) = static_text_hint_with_overrides(child_el, slot_env)
        {
            return Some(hint);
        }
    }
    None
}

fn format_duration(d: Duration) -> String {
    let unit = match d.unit {
        Unit::Milliseconds => "ms",
        Unit::Seconds => "s",
        Unit::Minutes => "m",
        Unit::Hours => "h",
        Unit::Days => "d",
    };
    format!("{}{unit}", d.count)
}

fn extract_schema(checked: &Checked) -> SchemaSurface {
    let mut schema = SchemaSurface::default();
    if let Some(root) = checked.components.get(checked.root.0) {
        for state in &root.states {
            if state.persist {
                let mut visited_shapes = BTreeSet::new();
                schema.persist_states.insert(
                    state.name.text.clone(),
                    norm_ty(checked, &state.ty, &mut visited_shapes),
                );
            }
        }
        if let Some(router) = &root.router {
            for route in &router.routes {
                let comp_name = checked
                    .components
                    .get(route.component.0)
                    .map_or("?", |c| c.name.text.as_str());
                let parent_spec = match route.parent {
                    Some(p) => {
                        let pname = router
                            .routes
                            .get(p)
                            .map_or("?", |r| r.name.text.as_str());
                        let fill_names: Vec<&str> = route
                            .parent_fills
                            .iter()
                            .filter_map(|&idx| route.params.get(usize::from(idx)).map(String::as_str))
                            .collect();
                        if fill_names.is_empty() {
                            format!(", parent={pname}")
                        } else {
                            format!(", parent={pname}({})", fill_names.join(","))
                        }
                    }
                    None => String::new(),
                };
                let swipe_spec = match &route.swipe {
                    SwipeDecl::Unsaid => String::new(),
                    SwipeDecl::None => ", swipe=none".to_owned(),
                    SwipeDecl::Control { id, mode } => format!(", swipe=#{id}({mode:?})"),
                };
                schema.routes.insert(
                    route.name.text.clone(),
                    format!(
                        "{} -> {} ({:?}, {:?}{parent_spec}{swipe_spec})",
                        route.path, comp_name, route.presentation, route.surface
                    ),
                );
            }
        }
    }
    if let Some(goal) = &checked.goal {
        schema.goal = Some(format!("{} within {}ms", goal.event, goal.within_ms));
    }
    schema
}

fn norm_ty(
    checked: &Checked,
    ty: &Ty,
    visited_shapes: &mut BTreeSet<checked::ShapeId>,
) -> String {
    match ty {
        Ty::Number => "number".to_owned(),
        Ty::Boolean => "boolean".to_owned(),
        Ty::Text => "string".to_owned(),
        Ty::Duration => "duration".to_owned(),
        Ty::Moment => "moment".to_owned(),
        Ty::Enum(e) => {
            let mut members: Vec<String> = checked
                .members(*e)
                .iter()
                .map(|m| json_string(m))
                .collect();
            members.sort();
            format!("enum<{}>", members.join(","))
        }
        Ty::Shape(s) => {
            let Some(sh) = checked.shapes.get(s.0) else {
                return "shape?".to_owned();
            };
            if !visited_shapes.insert(*s) {
                return sh.name.text.clone();
            }
            let mut fields: Vec<(String, String)> = sh
                .fields
                .iter()
                .map(|f| (f.name.text.clone(), norm_ty(checked, &f.ty, visited_shapes)))
                .collect();
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            visited_shapes.remove(s);
            let body: Vec<String> = fields.into_iter().map(|(k, v)| format!("{k}:{v}")).collect();
            format!("{}{{{}}}", sh.name.text, body.join(","))
        }
        Ty::TaggedEnum(e) => {
            let Some(en) = checked.tagged_enums.get(e.0) else {
                return "enum?".to_owned();
            };
            let mut variants: Vec<String> = en
                .variants
                .iter()
                .map(|v| {
                    if v.fields.is_empty() {
                        v.name.text.clone()
                    } else {
                        let fs: Vec<String> = v
                            .fields
                            .iter()
                            .map(|f| format!("{}:{}", f.name.text, norm_ty(checked, &f.ty, visited_shapes)))
                            .collect();
                        format!("{}({})", v.name.text, fs.join(","))
                    }
                })
                .collect();
            variants.sort();
            format!("enum {}{{{}}}", en.name.text, variants.join("|"))
        }
        Ty::List(inner) => format!("list<{}>", norm_ty(checked, inner, visited_shapes)),
        Ty::Optional(inner) => format!("option<{}>", norm_ty(checked, inner, visited_shapes)),
        Ty::Map { key, value } => {
            let checked::Key::Enum(k) = key;
            format!(
                "map<{},{}>",
                norm_ty(checked, &Ty::Enum(*k), visited_shapes),
                norm_ty(checked, value, visited_shapes)
            )
        }
        Ty::Action(params) => {
            let inner: Vec<String> = params
                .iter()
                .map(|p| norm_ty(checked, p, visited_shapes))
                .collect();
            format!("action({})", inner.join(","))
        }
        Ty::Router => "router".to_owned(),
        Ty::Place => "place".to_owned(),
        Ty::Entry => "entry".to_owned(),
        Ty::Params => "params".to_owned(),
        Ty::Stated => "stated".to_owned(),
        Ty::Refused => "refused".to_owned(),
    }
}

fn collect_mutation_failure_reads(expr: &Expr, out: &mut BTreeSet<usize>) {
    match &expr.kind {
        ExprKind::Call(Call::Failed(m) | Call::Failure(m)) => {
            out.insert(*m);
        }
        _ => {}
    }
    expr.each_part(&mut |child| collect_mutation_failure_reads(child, out));
}

fn collect_view_failure_reads(nodes: &[ViewNode], out: &mut BTreeSet<usize>) {
    for node in nodes {
        match node {
            ViewNode::Element(el) => {
                if let Some(c) = &el.content {
                    collect_mutation_failure_reads(c.expr(), out);
                }
                collect_view_failure_reads(&el.children, out);
            }
            ViewNode::Use(u) => {
                for fill in &u.fills {
                    if let Fill::Value(e) = fill {
                        collect_mutation_failure_reads(e, out);
                    }
                }
                collect_view_failure_reads(&u.children, out);
            }
            ViewNode::If {
                condition,
                then,
                otherwise,
                ..
            } => {
                collect_mutation_failure_reads(condition, out);
                collect_view_failure_reads(core::slice::from_ref(then.as_ref()), out);
                if let Some(other) = otherwise {
                    collect_view_failure_reads(core::slice::from_ref(other.as_ref()), out);
                }
            }
            ViewNode::Match { arm, cases, .. } => {
                collect_mutation_failure_reads(arm, out);
                for c in cases {
                    collect_view_failure_reads(core::slice::from_ref(c.shows.as_ref()), out);
                }
            }
            ViewNode::For(f) => {
                collect_mutation_failure_reads(&f.list, out);
                collect_view_failure_reads(&f.body, out);
                for fill in &f.row.fills {
                    if let Fill::Value(e) = fill {
                        collect_mutation_failure_reads(e, out);
                    }
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
}

fn scan_steps_for_mutations(
    steps: &[Step],
    reads_failure: &mut BTreeSet<usize>,
    mutation_externs: &mut BTreeMap<usize, BTreeSet<checked::ExternId>>,
) {
    for step in steps {
        match step {
            Step::Assign { value, .. } | Step::Let { value, .. } => {
                collect_mutation_failure_reads(value, reads_failure);
            }
            Step::If {
                condition,
                then,
                otherwise,
                ..
            } => {
                collect_mutation_failure_reads(condition, reads_failure);
                scan_steps_for_mutations(then, reads_failure, mutation_externs);
                if let Some(other) = otherwise {
                    scan_steps_for_mutations(other, reads_failure, mutation_externs);
                }
            }
            Step::Match { subject, cases, .. } => {
                collect_mutation_failure_reads(subject, reads_failure);
                for case in cases {
                    scan_steps_for_mutations(&case.steps, reads_failure, mutation_externs);
                }
            }
            Step::SendInto {
                mutation,
                ext,
                arguments,
                ..
            } => {
                mutation_externs.entry(*mutation).or_default().insert(*ext);
                for arg in arguments {
                    collect_mutation_failure_reads(&arg.value, reads_failure);
                }
            }
            Step::Send { arguments, .. } => {
                for arg in arguments {
                    collect_mutation_failure_reads(&arg.value, reads_failure);
                }
            }
            Step::Action { arguments, .. } | Step::Prop { arguments, .. } => {
                for arg in arguments {
                    collect_mutation_failure_reads(arg, reads_failure);
                }
            }
            Step::Haptic {
                preset, intensity, ..
            } => {
                collect_mutation_failure_reads(preset, reads_failure);
                if let Some(i) = intensity {
                    collect_mutation_failure_reads(i, reads_failure);
                }
            }
            Step::Request { .. } | Step::Clear { .. } | Step::Refresh { .. } | Step::Fire { .. } => {}
        }
    }
}

fn walk_operation_steps(
    op_name: &str,
    steps: &[OperationStep],
    bind_map: &mut BTreeMap<String, String>,
    next_id: &mut usize,
    branch_path: &mut Vec<String>,
    acc: &mut ActionAcc,
) {
    for step in steps {
        match step {
            OperationStep::Call {
                bind,
                library,
                name,
                call_kind,
                args,
            } => {
                let target = if library.is_empty() {
                    name.clone()
                } else {
                    format!("{library}.{name}")
                };
                let args_fp = args
                    .iter()
                    .map(|a| norm_op_expr(a, bind_map))
                    .collect::<Vec<_>>()
                    .join(", ");
                let kind = match call_kind {
                    primer_plan::OperationCallKind::Read => "source",
                    primer_plan::OperationCallKind::Send => "send",
                };
                acc.record_call(CallEffect {
                    target: target.clone(),
                    kind,
                    mutation: None,
                    args_fingerprint: args_fp.clone(),
                    guard_path: current_guard_path(branch_path),
                    witness_path: vec![format!("operation:{op_name}"), target.clone()],
                });
                record_branch_effect(branch_path, &format!("{kind}({target}({args_fp}))"), acc);
                let slot = format!("$op{}", *next_id);
                *next_id = next_id.saturating_add(1);
                bind_map.insert(bind.clone(), slot);
            }
            OperationStep::Let { bind, value } => {
                let val_fp = norm_op_expr(value, bind_map);
                bind_map.insert(bind.clone(), val_fp);
            }
            OperationStep::If {
                cond,
                then_steps,
                else_steps,
            } => {
                let fp = norm_op_expr(cond, bind_map);
                branch_path.push(format!("if({fp})"));
                acc.guards.insert(branch_path.join(" & "));
                let mut then_binds = bind_map.clone();
                walk_operation_steps(
                    op_name,
                    then_steps,
                    &mut then_binds,
                    next_id,
                    branch_path,
                    acc,
                );
                branch_path.pop();
                if let Some(els) = else_steps {
                    branch_path.push(format!("else({fp})"));
                    acc.guards.insert(branch_path.join(" & "));
                    let mut else_binds = bind_map.clone();
                    walk_operation_steps(
                        op_name,
                        els,
                        &mut else_binds,
                        next_id,
                        branch_path,
                        acc,
                    );
                    branch_path.pop();
                }
            }
            OperationStep::Return { value } => {
                let ret_fp = norm_op_expr(value, bind_map);
                let key = if branch_path.is_empty() {
                    "return".to_owned()
                } else {
                    format!("return[{}]", branch_path.join(" & "))
                };
                acc.metadata.insert(key, ret_fp);
            }
        }
    }
}

fn norm_op_expr(expr: &OperationExpr, bind_map: &BTreeMap<String, String>) -> String {
    match expr {
        OperationExpr::Null => "null".to_owned(),
        OperationExpr::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        OperationExpr::Number(n) => {
            if *n == 0.0 {
                "0".to_owned()
            } else {
                format!("{n}")
            }
        }
        OperationExpr::String(s) => json_string(s),
        OperationExpr::Input { path } => match path {
            Some(p) => format!("input.{p}"),
            None => "input".to_owned(),
        },
        OperationExpr::Var { name, path } => {
            let base = bind_map
                .get(name)
                .cloned()
                .unwrap_or_else(|| format!("var:{name}"));
            match path {
                Some(p) => format!("{base}.{p}"),
                None => base,
            }
        }
        OperationExpr::Item { path } => match path {
            Some(p) => format!("$item.{p}"),
            None => "$item".to_owned(),
        },
        OperationExpr::Coalesce(parts) => format!(
            "coalesce({})",
            parts
                .iter()
                .map(|p| norm_op_expr(p, bind_map))
                .collect::<Vec<_>>()
                .join(",")
        ),
        OperationExpr::If {
            cond,
            then_expr,
            else_expr,
        } => format!(
            "({}?{}:{})",
            norm_op_expr(cond, bind_map),
            norm_op_expr(then_expr, bind_map),
            norm_op_expr(else_expr, bind_map)
        ),
        OperationExpr::Binary { op, left, right } => format!(
            "({} {:?} {})",
            norm_op_expr(left, bind_map),
            op,
            norm_op_expr(right, bind_map)
        ),
        OperationExpr::Logic { op, args } => format!(
            "{op:?}({})",
            args.iter()
                .map(|a| norm_op_expr(a, bind_map))
                .collect::<Vec<_>>()
                .join(",")
        ),
        OperationExpr::Not(inner) => format!("!({})", norm_op_expr(inner, bind_map)),
        OperationExpr::Round { arg, digits } => {
            format!("round({},{digits:?})", norm_op_expr(arg, bind_map))
        }
        OperationExpr::Len(arg) => format!("len({})", norm_op_expr(arg, bind_map)),
        OperationExpr::Sum { items, field } => {
            format!("sum({},{field:?})", norm_op_expr(items, bind_map))
        }
        OperationExpr::CountWhere {
            items,
            field,
            equals,
        } => format!(
            "count_where({},{field},{})",
            norm_op_expr(items, bind_map),
            norm_op_expr(equals, bind_map)
        ),
        OperationExpr::Filter { items, where_expr } => format!(
            "filter({},{})",
            norm_op_expr(items, bind_map),
            norm_op_expr(where_expr, bind_map)
        ),
        OperationExpr::Project { items, fields } => {
            let mut sorted: Vec<(String, String)> = fields
                .iter()
                .map(|(k, v)| (k.clone(), norm_op_expr(v, bind_map)))
                .collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            let f = sorted
                .into_iter()
                .map(|(k, v)| format!("{k}:{v}"))
                .collect::<Vec<_>>()
                .join(",");
            format!("project({},{{{f}}})", norm_op_expr(items, bind_map))
        }
        OperationExpr::SortBy { items, field, dir } => {
            format!("sort_by({},{field},{dir:?})", norm_op_expr(items, bind_map))
        }
        OperationExpr::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|i| norm_op_expr(i, bind_map))
                .collect::<Vec<_>>()
                .join(",")
        ),
        OperationExpr::Object(fields) => {
            let mut sorted: Vec<(String, String)> = fields
                .iter()
                .map(|(k, v)| (k.clone(), norm_op_expr(v, bind_map)))
                .collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            format!(
                "{{{}}}",
                sorted
                    .into_iter()
                    .map(|(k, v)| format!("{k}:{v}"))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
    }
}
