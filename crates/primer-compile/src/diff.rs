//! Per-entry semantic capability and effect diffs (`nux diff`, `/diff-primer`,
//! and Draft Review integration).
//!
//! Compares two checked Primer programs ([`Checked`]) at the level of semantic
//! entry points and transitive capabilities/effects rather than raw source text:
//!
//! - **Cosmetically invariant**: ignores whitespace, comments, declaration
//!   reordering, and local parameter / `let` / `case` binder renames.
//! - **Structurally keyed**: walks every route root through component uses with
//!   bound `action` and value props substituted, keying controls by
//!   `(route, use_site_path, #id | tag[ordinal], binding_name)` so anonymous
//!   siblings and reused components (`ActionButton(press=buy)` vs
//!   `ActionButton(press=close)`) never collapse.
//! - **Exhaustive hook extraction**: inspects every checked action-bearing
//!   binding resolved by `check/view.rs`, `check/router.rs`, and
//!   `check/animator.rs` (`press`, all 4 swipe directions, `change`, `submit`,
//!   animation/transition/presentation/animator callbacks, all 5 `video`
//!   callbacks, `canvas`/`scene3d` outbound events, desktop/host/widget
//!   `app.events`, and `svg` part `animationend`).
//! - **First-class root surfaces**: tracks reactive root `resource`s, `on`
//!   hearings, `task`s, `export operation`s, and root schema (`persist` states,
//!   `routes`, `goal`).
//!
//! Pure and deterministic (`BTreeMap` / `BTreeSet` only; zero `std::fs`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use primer_plan::{OperationExpr, OperationStep};

use crate::capabilities::{CapabilityPattern, CapabilitySegment};
use crate::checked::{
    self, ActionDecl, Argument, Call, Change, Checked, ComponentId, ElementDecl, EntryField, Expr,
    ExprKind, Field, Fill, Frequency, Part, Pattern, Press, Read, Request, RouterCall, Schedule,
    Step, TestDoes, To, Ty, UseDecl, ViewNode,
};
use crate::render::json_string;
use crate::syntax::{Duration, Side, Unit};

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
/// entry point, paired with its normalized argument fingerprint and shortest
/// witness call path.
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
    /// Shortest action call chain from the entry point to `target`.
    pub witness_path: Vec<String>,
}

/// Mutation summary reachable from an entry point.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MutationEffect {
    pub name: String,
    pub then_action: Option<String>,
    pub else_action: Option<String>,
    pub refreshes: Vec<String>,
    /// `true` when the mutation has an `else` handler or the root reads
    /// `failed(m)` / `failure(m)`.
    pub handles_transport_failure: bool,
    /// `true` when any `.test.pr` story includes a `fails` step for an extern
    /// sent into this mutation.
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
    /// Hook/event attribute name (`press`, `swipeup`, `entered`, `presentationend`, etc.).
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
    /// Sorted normalized guard fingerprints (`when`, `if`, `match` subjects, key, schedule).
    pub guards: BTreeSet<String>,
    /// Metadata tags (e.g. `transient=true`, `mode=stage_draft`, `limit=once`, `exit`, `haptic`).
    pub metadata: BTreeMap<String, String>,
}

/// Root schema surface (`persist` states, `routes`, `goal`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaSurface {
    /// Persisted root state names -> normalized type fingerprint.
    pub persist_states: BTreeMap<String, String>,
    /// Route names -> normalized `(path, component, presentation, surface)`.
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
                    let _ = writeln!(
                        out,
                        "      + {} {}{}({}) [{}]",
                        call.kind, call.target, mut_note, call.args_fingerprint, witness
                    );
                }
                for call in &entry.removed_calls {
                    let _ = writeln!(
                        out,
                        "      - {} {}({})",
                        call.kind, call.target, call.args_fingerprint
                    );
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
    out.push_str(",\"witness_path\":");
    write_str_array(out, &call.witness_path);
    out.push('}');
}

fn write_mutation_effect_json(out: &mut String, m: &MutationEffect) {
    out.push_str("{\"name\":");
    out.push_str(&json_string(&m.name));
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

fn call_semantic_key(call: &CallEffect) -> (&str, &str, Option<&str>, &str) {
    (
        call.target.as_str(),
        call.kind,
        call.mutation.as_deref(),
        call.args_fingerprint.as_str(),
    )
}

fn mutation_semantic_key(m: &MutationEffect) -> (&str, Option<&str>, Option<&str>, &[String], bool) {
    (
        m.name.as_str(),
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
        prop_env: PropEnv,
    },
    Request(Request),
}

#[derive(Clone, Default)]
struct PropEnv {
    actions: BTreeMap<usize, ResolvedAction>,
    values: BTreeMap<usize, String>,
}

struct Extractor<'a> {
    checked: &'a Checked,
    /// Root mutations for which `failed(m)` or `failure(m)` is read anywhere in the root.
    root_reads_mutation_failure: BTreeSet<usize>,
    /// Externs covered by at least one `.test.pr` `fails` step.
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

impl<'a> Extractor<'a> {
    fn new(checked: &'a Checked) -> Self {
        let mut root_reads_mutation_failure = BTreeSet::new();
        let mut tested_fail_externs = BTreeSet::new();
        let mut mutation_externs: BTreeMap<usize, BTreeSet<checked::ExternId>> = BTreeMap::new();
        let mut read_refreshed_by: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();

        if let Some(root) = checked.components.get(checked.root.0) {
            for (mid, m) in root.mutations.iter().enumerate() {
                for &rid in &m.refreshes {
                    read_refreshed_by
                        .entry(rid)
                        .or_default()
                        .insert(m.name.text.clone());
                }
                let _ = mid;
            }
            for test in &root.tests {
                for step in &test.steps {
                    if let TestDoes::Fails { ext, .. } = &step.does {
                        tested_fail_externs.insert(*ext);
                    }
                }
            }
            // Scan all derives, actions, tasks, resources, router fills, and views
            // for `failed(m)` / `failure(m)` reads and `Step::SendInto` externs.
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

        // 1. View controls, animator hooks, and route presentation hooks.
        if let Some(router) = &root.router {
            for route in &router.routes {
                let route_name = route.name.text.clone();
                if let Some(action_idx) = route.presentationend {
                    let target = ResolvedAction::Action {
                        component: self.checked.root,
                        action: action_idx,
                        leading_args: Vec::new(),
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
                    );
                    self.entries.insert(summary.key.clone(), summary);
                }
                let child_env =
                    self.build_prop_env(self.checked.root, &PropEnv::default(), &route.fills);
                let mut visited = BTreeSet::new();
                self.walk_component(
                    &route_name,
                    &[],
                    route.component,
                    &child_env,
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
                    let fp = self.norm_expr(caller_comp, caller_env, expr, 0);
                    env.values.insert(prop_idx, fp);
                }
                Fill::Action { action, leading, .. } => {
                    let leading_args: Vec<String> = leading
                        .iter()
                        .map(|e| self.norm_expr(caller_comp, caller_env, e, 0))
                        .collect();
                    env.actions.insert(
                        prop_idx,
                        ResolvedAction::Action {
                            component: caller_comp,
                            action: *action,
                            leading_args,
                            prop_env: caller_env.clone(),
                        },
                    );
                }
                Fill::Prop { prop, leading, .. } => {
                    if let Some(parent_action) = caller_env.actions.get(prop) {
                        let extra: Vec<String> = leading
                            .iter()
                            .map(|e| self.norm_expr(caller_comp, caller_env, e, 0))
                            .collect();
                        let resolved = match parent_action {
                            ResolvedAction::Action {
                                component,
                                action,
                                leading_args,
                                prop_env,
                            } => {
                                let mut combined = leading_args.clone();
                                combined.extend(extra);
                                ResolvedAction::Action {
                                    component: *component,
                                    action: *action,
                                    leading_args: combined,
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
                        );
                    }
                }
            }
        }

        visited.remove(&comp_id);
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_nodes(
        &mut self,
        route_name: &str,
        use_site_path: &[String],
        comp_id: ComponentId,
        prop_env: &PropEnv,
        nodes: &[ViewNode],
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
                    let cond_fp = self.norm_expr(comp_id, prop_env, condition, 0);
                    let mut then_guards = view_guards.clone();
                    then_guards.insert(format!("view_if({cond_fp})"));
                    self.walk_nodes(
                        route_name,
                        use_site_path,
                        comp_id,
                        prop_env,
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
                    let arm_fp = self.norm_expr(comp_id, prop_env, arm, 0);
                    for (case_idx, case) in cases.iter().enumerate() {
                        let mut case_guards = view_guards.clone();
                        case_guards.insert(format!("view_match({arm_fp}#{case_idx})"));
                        self.walk_nodes(
                            route_name,
                            use_site_path,
                            comp_id,
                            prop_env,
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
                    let list_fp = self.norm_expr(comp_id, prop_env, &for_decl.list, 0);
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
                            &for_decl.row,
                            &row_guards,
                            &mut inner_tags,
                            &mut inner_uses,
                            &mut inner_for,
                            visited,
                        );
                    }
                }
                ViewNode::Children { .. } => {}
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
        used: &UseDecl,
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
        let child_env = self.build_prop_env(comp_id, prop_env, &used.fills);
        self.walk_component(
            route_name,
            &child_path,
            used.component,
            &child_env,
            view_guards,
            visited,
        );
        // Slot children live in the caller's component scope.
        if !used.children.is_empty() {
            self.walk_nodes(
                route_name,
                use_site_path,
                comp_id,
                prop_env,
                &used.children,
                view_guards,
                tag_counts,
                use_counts,
                for_count,
                visited,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_element(
        &mut self,
        route_name: &str,
        use_site_path: &[String],
        comp_id: ComponentId,
        prop_env: &PropEnv,
        el: &ElementDecl,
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
        let text_hint = static_text_hint(el);

        // Exhaustively visit every checked action-bearing binding on `ElementDecl`.
        // Destructure the action-bearing fields so adding a new handler field
        // updates this exhaustive list.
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
                view_guards,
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
    ) {
        let (target, call_args) = match press {
            Press::Action {
                action, arguments, ..
            } => {
                let args: Vec<String> = arguments
                    .iter()
                    .map(|e| self.norm_expr(comp_id, prop_env, e, 0))
                    .collect();
                (
                    ResolvedAction::Action {
                        component: comp_id,
                        action: *action,
                        leading_args: Vec::new(),
                        prop_env: prop_env.clone(),
                    },
                    args,
                )
            }
            Press::Prop {
                prop, arguments, ..
            } => {
                let Some(resolved) = prop_env.actions.get(prop).cloned() else {
                    return;
                };
                let args: Vec<String> = arguments
                    .iter()
                    .map(|e| self.norm_expr(comp_id, prop_env, e, 0))
                    .collect();
                (resolved, args)
            }
        };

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
    ) -> EntrySummary {
        let mut acc = ActionAcc::default();
        acc.guards.extend(initial_guards.iter().cloned());
        let mut visited = BTreeSet::new();
        self.walk_resolved_action(target, call_args, &mut Vec::new(), &mut visited, &mut acc);
        acc.into_entry(
            key,
            kind,
            label,
            route,
            use_site_path,
            control_key,
            binding_name,
            text_hint,
            BTreeMap::new(),
        )
    }

    fn walk_resolved_action(
        &self,
        target: &ResolvedAction,
        call_args: &[String],
        witness: &mut Vec<String>,
        visited: &mut BTreeSet<(ComponentId, usize)>,
        acc: &mut ActionAcc,
    ) {
        match target {
            ResolvedAction::Request(Request::Exit) => {
                acc.metadata.insert("exit".to_owned(), "true".to_owned());
            }
            ResolvedAction::Action {
                component,
                action,
                leading_args,
                prop_env,
            } => {
                let mut combined_args = leading_args.clone();
                combined_args.extend(call_args.iter().cloned());
                self.walk_action(
                    *component,
                    *action,
                    prop_env,
                    &combined_args,
                    witness,
                    visited,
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
        visited: &mut BTreeSet<(ComponentId, usize)>,
        acc: &mut ActionAcc,
    ) {
        let Some(comp) = self.checked.components.get(comp_id.0) else {
            return;
        };
        let Some(action) = comp.actions.get(action_idx) else {
            return;
        };
        if !visited.insert((comp_id, action_idx)) {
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
            visited,
            acc,
        );

        witness.pop();
        visited.remove(&(comp_id, action_idx));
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
        visited: &mut BTreeSet<(ComponentId, usize)>,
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
                        acc.state_writes.insert(name);
                    }
                    self.collect_nav_ops(comp_id, prop_env, bound_params, locals, value, acc);
                    self.collect_expr_resource_needs(value, acc);
                }
                Step::If {
                    condition,
                    then,
                    otherwise,
                    ..
                } => {
                    let fp = self.norm_action_expr(comp_id, prop_env, bound_params, locals, condition, 0);
                    acc.guards.insert(format!("if({fp})"));
                    self.collect_expr_resource_needs(condition, acc);
                    self.walk_steps(
                        comp_id,
                        action,
                        prop_env,
                        bound_params,
                        locals,
                        then,
                        witness,
                        visited,
                        acc,
                    );
                    if let Some(else_steps) = otherwise {
                        self.walk_steps(
                            comp_id,
                            action,
                            prop_env,
                            bound_params,
                            locals,
                            else_steps,
                            witness,
                            visited,
                            acc,
                        );
                    }
                }
                Step::Match { subject, cases, .. } => {
                    let fp = self.norm_action_expr(comp_id, prop_env, bound_params, locals, subject, 0);
                    acc.guards.insert(format!("match({fp})"));
                    self.collect_expr_resource_needs(subject, acc);
                    for case in cases {
                        self.walk_steps(
                            comp_id,
                            action,
                            prop_env,
                            bound_params,
                            locals,
                            &case.steps,
                            witness,
                            visited,
                            acc,
                        );
                    }
                }
                Step::Request { request, .. } => {
                    if matches!(request, Request::Exit) {
                        acc.metadata.insert("exit".to_owned(), "true".to_owned());
                    }
                }
                Step::SendInto {
                    mutation,
                    ext,
                    arguments,
                    ..
                } => {
                    let ext_name = self.qualified_extern_name(*ext);
                    let args_fp = self.norm_arguments(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        self.extern_params(*ext),
                        arguments,
                    );
                    self.collect_extern_capabilities(*ext, arguments, acc);
                    let mut path = witness.clone();
                    path.push(ext_name.clone());
                    let mutation_name = self
                        .checked
                        .components
                        .get(self.checked.root.0)
                        .and_then(|r| r.mutations.get(*mutation))
                        .map(|m| m.name.text.clone());
                    acc.record_call(CallEffect {
                        target: ext_name,
                        kind: "send_into",
                        mutation: mutation_name,
                        args_fingerprint: args_fp,
                        witness_path: path,
                    });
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
                            .is_some_and(|exts| exts.iter().any(|e| self.tested_fail_externs.contains(e)))
                            || self.tested_fail_externs.contains(ext);
                        acc.mutations.insert(MutationEffect {
                            name: m.name.text.clone(),
                            then_action: then_name,
                            else_action: else_name,
                            refreshes,
                            handles_transport_failure,
                            has_failure_test,
                        });
                        if let Some(then_idx) = m.then {
                            self.walk_action(
                                self.checked.root,
                                then_idx,
                                &PropEnv::default(),
                                &[],
                                witness,
                                visited,
                                acc,
                            );
                        }
                        if let Some(else_idx) = m.else_action {
                            self.walk_action(
                                self.checked.root,
                                else_idx,
                                &PropEnv::default(),
                                &[],
                                witness,
                                visited,
                                acc,
                            );
                        }
                    }
                }
                Step::Clear { mutation, .. } => {
                    if let Some(root) = self.checked.components.get(self.checked.root.0)
                        && let Some(m) = root.mutations.get(*mutation)
                    {
                        acc.state_writes.insert(format!("clear({})", m.name.text));
                    }
                }
                Step::Send {
                    send, arguments, ..
                } => {
                    let send_name = self.qualified_send_name(*send);
                    let args_fp = self.norm_arguments(
                        comp_id,
                        prop_env,
                        bound_params,
                        locals,
                        self.send_params(*send),
                        arguments,
                    );
                    self.collect_send_capabilities(*send, arguments, acc);
                    let mut path = witness.clone();
                    path.push(send_name.clone());
                    acc.record_call(CallEffect {
                        target: send_name,
                        kind: "send",
                        mutation: None,
                        args_fingerprint: args_fp,
                        witness_path: path,
                    });
                }
                Step::Let { local, value, .. } => {
                    let fp = self.norm_action_expr(comp_id, prop_env, bound_params, locals, value, 0);
                    locals.insert(*local, fp);
                    self.collect_expr_resource_needs(value, acc);
                }
                Step::Action {
                    action: next_act,
                    arguments,
                    ..
                } => {
                    let child_params: Vec<String> = arguments
                        .iter()
                        .map(|e| self.norm_action_expr(comp_id, prop_env, bound_params, locals, e, 0))
                        .collect();
                    self.walk_action(
                        comp_id,
                        *next_act,
                        prop_env,
                        &child_params,
                        witness,
                        visited,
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
                                self.norm_action_expr(comp_id, prop_env, bound_params, locals, e, 0)
                            })
                            .collect();
                        self.walk_resolved_action(resolved, &child_params, witness, visited, acc);
                    }
                }
                Step::Refresh { read, .. } => {
                    if let Some(root) = self.checked.components.get(self.checked.root.0)
                        && let Some(rd) = root.reads.get(*read)
                    {
                        acc.refreshes.insert(rd.name.text.clone());
                    }
                }
                Step::Fire { trigger, .. } => {
                    acc.state_writes.insert(format!("fire({trigger})"));
                }
                Step::Haptic { .. } => {
                    acc.metadata.insert("haptic".to_owned(), "true".to_owned());
                }
            }
        }
    }

    fn extract_root_resource(&mut self, read_idx: usize, read: &checked::ReadDecl) {
        let mut acc = ActionAcc::default();
        let source_name = self.qualified_extern_name(read.source);
        let args_fp = self.norm_arguments(
            self.checked.root,
            &PropEnv::default(),
            &[],
            &BTreeMap::new(),
            self.extern_params(read.source),
            &read.arguments,
        );
        self.collect_extern_capabilities(read.source, &read.arguments, &mut acc);
        acc.record_call(CallEffect {
            target: source_name.clone(),
            kind: "source",
            mutation: None,
            args_fingerprint: args_fp,
            witness_path: vec![format!("resource:{}", read.name.text), source_name],
        });
        if let Some(when) = &read.when {
            let fp = self.norm_expr(self.checked.root, &PropEnv::default(), when, 0);
            acc.guards.insert(format!("when({fp})"));
        }
        if let Some(refreshed_by) = self.read_refreshed_by.get(&read_idx) {
            for m in refreshed_by {
                acc.refreshes.insert(format!("by:{m}"));
            }
        }
        let mut metadata = BTreeMap::new();
        metadata.insert("transient".to_owned(), read.transient.to_string());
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
        let mut visited = BTreeSet::new();
        self.walk_action(
            self.checked.root,
            hearing.action,
            &PropEnv::default(),
            &[],
            &mut Vec::new(),
            &mut visited,
            &mut acc,
        );
        if let Some(other) = hearing.otherwise {
            self.walk_action(
                self.checked.root,
                other,
                &PropEnv::default(),
                &[],
                &mut Vec::new(),
                &mut visited,
                &mut acc,
            );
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
        let when_fp = self.norm_expr(self.checked.root, &PropEnv::default(), &task.when, 0);
        acc.guards.insert(format!("when({when_fp})"));
        if let Some(key_expr) = &task.key {
            let key_fp = self.norm_expr(self.checked.root, &PropEnv::default(), key_expr, 0);
            acc.guards.insert(format!("key({key_fp})"));
        }
        let mut visited = BTreeSet::new();
        self.walk_action(
            self.checked.root,
            task.action,
            &PropEnv::default(),
            &[],
            &mut Vec::new(),
            &mut visited,
            &mut acc,
        );
        if let Some(other) = task.otherwise {
            self.walk_action(
                self.checked.root,
                other,
                &PropEnv::default(),
                &[],
                &mut Vec::new(),
                &mut visited,
                &mut acc,
            );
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
                walk_operation_steps(
                    &desc.name,
                    &prog.steps,
                    &mut bind_map,
                    &mut next_id,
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

    fn collect_expr_resource_needs(&self, expr: &Expr, acc: &mut ActionAcc) {
        if let ExprKind::Read(Read::Resource(res_id)) = &expr.kind
            && let Some(res) = self.checked.resources.get(res_id.0)
        {
            if let Some(needs) = &res.needs {
                for cap in needs.canonical_names() {
                    acc.needs.insert(cap);
                }
            }
        }
        expr.each_part(&mut |child| self.collect_expr_resource_needs(child, acc));
    }

    fn collect_nav_ops(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &[String],
        locals: &BTreeMap<usize, String>,
        expr: &Expr,
        acc: &mut ActionAcc,
    ) {
        if let ExprKind::Call(Call::Router(RouterCall::Change { change, place, .. })) = &expr.kind {
            let op_word = match change {
                Change::Push => "push",
                Change::Replace => "replace",
                Change::Go => "go",
                Change::Back => "back",
                Change::Empty => "empty",
                Change::Open => "open",
            };
            let target = place
                .as_deref()
                .map(|p| self.norm_action_expr(comp_id, prop_env, bound_params, locals, p, 0));
            let label = match target {
                Some(t) => format!("{op_word}({t})"),
                None => op_word.to_owned(),
            };
            acc.nav_ops.insert(label);
        }
        expr.each_part(&mut |child| {
            self.collect_nav_ops(comp_id, prop_env, bound_params, locals, child, acc);
        });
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
            let val = self.norm_action_expr(comp_id, prop_env, bound_params, locals, &arg.value, 0);
            pairs.push((name, val));
        }
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        pairs
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn norm_expr(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        expr: &Expr,
        depth: usize,
    ) -> String {
        self.norm_action_expr(comp_id, prop_env, &[], &BTreeMap::new(), expr, depth)
    }

    #[allow(clippy::too_many_arguments)]
    fn norm_action_expr(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &[String],
        locals: &BTreeMap<usize, String>,
        expr: &Expr,
        depth: usize,
    ) -> String {
        if depth > 12 {
            return "…".to_owned();
        }
        let comp = self.checked.components.get(comp_id.0);
        let root = self.checked.components.get(self.checked.root.0);
        match &expr.kind {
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
                            out.push_str(&self.norm_action_expr(
                                comp_id,
                                prop_env,
                                bound_params,
                                locals,
                                v,
                                depth.saturating_add(1),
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
                        self.norm_action_expr(
                            comp_id,
                            prop_env,
                            bound_params,
                            locals,
                            i,
                            depth.saturating_add(1),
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
                    let name = comp
                        .and_then(|c| c.derives.get(*idx))
                        .map_or("?", |d| d.name.text.as_str());
                    format!("derive:{name}")
                }
                Read::Parameter(idx) => bound_params
                    .get(*idx)
                    .cloned()
                    .unwrap_or_else(|| format!("$p{idx}")),
                Read::Let(idx) => locals
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| format!("$l{idx}")),
                Read::Fact(fid) => {
                    let name = self
                        .checked
                        .facts
                        .get(fid.0)
                        .map_or("?", |f| f.name.text.as_str());
                    format!("fact:{name}")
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
                        format!(
                            "matched({})",
                            self.norm_action_expr(
                                comp_id,
                                prop_env,
                                bound_params,
                                locals,
                                subj,
                                depth.saturating_add(1)
                            )
                        )
                    } else {
                        "$matched".to_owned()
                    }
                }
            },
            ExprKind::Field { of, field } => {
                let base = self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    of,
                    depth.saturating_add(1),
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
                let base = self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    of,
                    depth.saturating_add(1),
                );
                let idx = self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    index,
                    depth.saturating_add(1),
                );
                format!("{base}[{idx}]")
            }
            ExprKind::Unwrap(inner) => self.norm_action_expr(
                comp_id,
                prop_env,
                bound_params,
                locals,
                inner,
                depth.saturating_add(1),
            ),
            ExprKind::As(inner) => self.norm_action_expr(
                comp_id,
                prop_env,
                bound_params,
                locals,
                inner,
                depth.saturating_add(1),
            ),
            ExprKind::Not(inner) => format!(
                "!({})",
                self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    inner,
                    depth.saturating_add(1)
                )
            ),
            ExprKind::Negative(inner) => format!(
                "-({})",
                self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    inner,
                    depth.saturating_add(1)
                )
            ),
            ExprKind::Binary {
                operator,
                left,
                right,
            } => format!(
                "({} {:?} {})",
                self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    left,
                    depth.saturating_add(1)
                ),
                operator,
                self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    right,
                    depth.saturating_add(1)
                )
            ),
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => format!(
                "({} ? {} : {})",
                self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    condition,
                    depth.saturating_add(1)
                ),
                self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    then,
                    depth.saturating_add(1)
                ),
                self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    otherwise,
                    depth.saturating_add(1)
                )
            ),
            ExprKind::Match { value, cases } => {
                let subj = self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    value,
                    depth.saturating_add(1),
                );
                let arms: Vec<String> = cases
                    .iter()
                    .map(|c| {
                        let pat = self.norm_pattern(&c.pattern);
                        let val = self.norm_action_expr(
                            comp_id,
                            prop_env,
                            bound_params,
                            locals,
                            &c.value,
                            depth.saturating_add(1),
                        );
                        format!("{pat}=>{val}")
                    })
                    .collect();
                format!("match({subj}){{{}}}", arms.join(","))
            }
            ExprKind::Given { value, equal } => format!(
                "({} {} none)",
                self.norm_action_expr(
                    comp_id,
                    prop_env,
                    bound_params,
                    locals,
                    value,
                    depth.saturating_add(1)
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
            ),
            ExprKind::Refused => "<refused>".to_owned(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn norm_call(
        &self,
        comp_id: ComponentId,
        prop_env: &PropEnv,
        bound_params: &[String],
        locals: &BTreeMap<usize, String>,
        call: &Call,
        depth: usize,
    ) -> String {
        let root = self.checked.components.get(self.checked.root.0);
        match call {
            Call::Function {
                function,
                arguments,
            } => {
                if let Some(decl) = self.checked.functions.get(function.0) {
                    let arg_vals: Vec<String> = arguments
                        .iter()
                        .map(|a| {
                            self.norm_action_expr(
                                comp_id,
                                prop_env,
                                bound_params,
                                locals,
                                &a.value,
                                depth.saturating_add(1),
                            )
                        })
                        .collect();
                    // Inline normalized pure function body with evaluated positional args so
                    // helper edits (e.g. changing a returned SKU) surface as semantic deltas
                    // while pure local parameter renames inside the helper stay invariant.
                    self.norm_action_expr(
                        comp_id,
                        &PropEnv::default(),
                        &arg_vals,
                        &BTreeMap::new(),
                        &decl.body,
                        depth.saturating_add(1),
                    )
                } else {
                    "fn:?".to_owned()
                }
            }
            Call::Shape { shape, fields } => {
                let s = self.checked.shapes.get(shape.0);
                let name = s.map_or("?", |sh| sh.name.text.as_str());
                let parts: Vec<String> = fields
                    .iter()
                    .enumerate()
                    .map(|(idx, f)| {
                        let fname = s
                            .and_then(|sh| sh.fields.get(idx))
                            .map_or("?", |fd| fd.name.text.as_str());
                        format!(
                            "{fname}={}",
                            self.norm_action_expr(
                                comp_id,
                                prop_env,
                                bound_params,
                                locals,
                                f,
                                depth.saturating_add(1)
                            )
                        )
                    })
                    .collect();
                format!("{name}({})", parts.join(","))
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
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, of, depth)
            ),
            Call::Valid { of, .. } => format!(
                "valid({})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, of, depth)
            ),
            Call::Problem { of, .. } => format!(
                "problem({})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, of, depth)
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
                                self.norm_action_expr(
                                    comp_id,
                                    prop_env,
                                    bound_params,
                                    locals,
                                    v,
                                    depth,
                                )
                            })
                            .collect();
                        format!("path({rname},{})", args.join(","))
                    }
                }
                RouterCall::Change { change, place, .. } => {
                    let p = place
                        .as_deref()
                        .map(|e| self.norm_action_expr(comp_id, prop_env, bound_params, locals, e, depth))
                        .unwrap_or_default();
                    format!("{change:?}({p})")
                }
                RouterCall::Top { .. } => "top(nav)".to_owned(),
                RouterCall::Depth { .. } => "depth(nav)".to_owned(),
                RouterCall::Query { name, .. } => format!("query({name})"),
            },
            Call::Env(field) => format!("env({field:?})"),
            Call::BuiltinLength(e) => format!(
                "length({})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, e, depth)
            ),
            Call::BuiltinAbs(e) => format!(
                "abs({})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, e, depth)
            ),
            Call::BuiltinParseDigits { text, width } => format!(
                "parse_digits({},{})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, text, depth),
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, width, depth),
            ),
            Call::BuiltinParseInt(e) => format!(
                "parse_int({})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, e, depth)
            ),
            Call::BuiltinParseNumber(e) => format!(
                "parse_number({})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, e, depth)
            ),
            Call::BuiltinMap { list, body, .. } => format!(
                "map({},{})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, list, depth),
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, body, depth)
            ),
            Call::BuiltinFilter { list, body, .. } => format!(
                "filter({},{})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, list, depth),
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, body, depth)
            ),
            Call::BuiltinRound { value, digits } => format!(
                "round({},{digits:?})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, value, depth)
            ),
            Call::BuiltinSum { list, field } => format!(
                "sum({},{field:?})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, list, depth)
            ),
            Call::BuiltinSortBy { list, field, desc } => format!(
                "sort_by({},{field},{desc})",
                self.norm_action_expr(comp_id, prop_env, bound_params, locals, list, depth)
            ),
        }
    }

    fn norm_pattern(&self, pattern: &Pattern) -> String {
        match pattern {
            Pattern::None | Pattern::NotGiven => "none".to_owned(),
            Pattern::Else => "some".to_owned(),
            Pattern::Enum { of, values } => {
                let members = self.checked.members(*of);
                let mut names: Vec<&str> = values
                    .iter()
                    .filter_map(|&idx| members.get(idx).map(String::as_str))
                    .collect();
                names.sort_unstable();
                names.join("|")
            }
        }
    }
}

#[derive(Default)]
struct ActionAcc {
    needs: BTreeSet<String>,
    calls_by_key: BTreeMap<(String, &'static str, Option<String>, String), CallEffect>,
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

fn static_text_hint(el: &ElementDecl) -> Option<String> {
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
            && let Some(hint) = static_text_hint(child_el)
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
                schema
                    .persist_states
                    .insert(state.name.text.clone(), norm_ty(checked, &state.ty));
            }
        }
        if let Some(router) = &root.router {
            for route in &router.routes {
                let comp_name = checked
                    .components
                    .get(route.component.0)
                    .map_or("?", |c| c.name.text.as_str());
                schema.routes.insert(
                    route.name.text.clone(),
                    format!(
                        "{} -> {} ({:?}, {:?})",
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

fn norm_ty(checked: &Checked, ty: &Ty) -> String {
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
        Ty::Shape(s) => checked
            .shapes
            .get(s.0)
            .map_or_else(|| "shape?".to_owned(), |sh| sh.name.text.clone()),
        Ty::List(inner) => format!("list<{}>", norm_ty(checked, inner)),
        Ty::Optional(inner) => format!("option<{}>", norm_ty(checked, inner)),
        Ty::Map { key, value } => {
            let checked::Key::Enum(k) = key;
            format!(
                "map<{},{}>",
                norm_ty(checked, &Ty::Enum(*k)),
                norm_ty(checked, value)
            )
        }
        Ty::Action(params) => {
            let inner: Vec<String> = params.iter().map(|p| norm_ty(checked, p)).collect();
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
                    args_fingerprint: args_fp,
                    witness_path: vec![format!("operation:{op_name}"), target],
                });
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
                acc.guards
                    .insert(format!("if({})", norm_op_expr(cond, bind_map)));
                walk_operation_steps(op_name, then_steps, bind_map, next_id, acc);
                if let Some(els) = else_steps {
                    walk_operation_steps(op_name, els, bind_map, next_id, acc);
                }
            }
            OperationStep::Return { value } => {
                acc.metadata
                    .insert("return".to_owned(), norm_op_expr(value, bind_map));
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
