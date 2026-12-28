//! Bounded deterministic failure-path explorer (`nux test --explore`).
//!
//! Replays every passing client-side `.test.pr` story up to every pending host
//! ask/send, forking strictly on the **oldest pending call per extern name**
//! (matching `runner::StandaloneSession::oldest_out` so every generated
//! `.test.pr` reproducer is representable in valid Primer test syntax).
//!
//! For each explored pending call within deterministic budgets
//! (`max_depth`, `max_branches`, `max_enum_outcomes`):
//! 1. **Transport failures (`fails "offline"`, `fails "timeout"`):**
//!    Evaluates the tightened 3-part silent-failure rule:
//!    - Imperative settlement effect relative to `dispatched` (route, authored
//!      root `state` or component `own` slots, `ended`, told `send`, `haptic`,
//!      or follow-up host `call`),
//!    - Visible UI delta comparing `settled` against synthetic `dispatched_idle`
//!      (evaluating `dispatched` with ONLY `pending(m)` masked to `false`, so
//!      dispatch-time UI changes like clearing an earlier error notice AND
//!      spinner dismissal never masquerade as failure handling),
//!    - Reactive `failed(m)` / `failure(m)` UI dependence (evaluating `settled`
//!      with `failed(m)` masked to `false` and `failure(m)` masked to `none`,
//!      cleanly passing repeated offline retries with reactive error banners).
//! 2. **Repeat-tap while pending:** detects unguarded duplicate host sends when
//!    re-tapping the triggering control while `pending(m)` is true.
//! 3. **Retry-tap after offline failure:** detects stuck controls that neither
//!    re-issue the call nor change state/route/UI after settling an offline error.
//! 4. **Bounded enum outcomes:** explores return-shape enum variants (full
//!    Cartesian product when `<= max_enum_outcomes`, deterministic single-field
//!    sweep above cap with explicit `truncated: true`) to catch runtime faults
//!    and recursively explore follow-up calls up to `max_depth`.
//!
//! Every emitted `.test.pr` snippet is compiled and replayed through
//! `nux-standalone-harness` before being included in the report.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use nux_machine::{
    CallId, CommandValue, Ending, Key, QueryMask, Reply, Step, View, view_with_masked_queries,
};
use primer_compile::{Act, CompiledTest, Element, Header, TestKind, json_string};
use primer_folder::{Built, Compiled, Folder, compile};
use primer_plan::{
    ExternId, Mode, MutationId, Number, Plan, ReadId, RowId, TypeId, TypeKind, Value,
};

use crate::Engine;
use crate::runner::{StandaloneSession, StepDriver, WaitingTy, run_one, waiting_type};

/// Default exploration budgets matching Spec §1.4.
pub const DEFAULT_MAX_DEPTH: usize = 2;
pub const DEFAULT_MAX_BRANCHES: usize = 64;
pub const DEFAULT_MAX_ENUM_OUTCOMES: usize = 16;

/// Bounded branching options for [`explore_folder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExploreOptions {
    pub max_depth: usize,
    pub max_branches: usize,
    pub max_enum_outcomes: usize,
}

impl Default for ExploreOptions {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            max_branches: DEFAULT_MAX_BRANCHES,
            max_enum_outcomes: DEFAULT_MAX_ENUM_OUTCOMES,
        }
    }
}

/// Classification of one discovered failure-path gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExploreFindingKind {
    SilentTransportFailure {
        extern_name: String,
        code: String,
        target_kind: &'static str,
        target_name: String,
    },
    DuplicateCallWhilePending {
        extern_name: String,
        control_id: String,
    },
    StuckAfterFailure {
        extern_name: String,
        control_id: String,
        code: String,
    },
    FaultOnOutcome {
        extern_name: String,
        outcome: String,
        fault_code: String,
    },
}

impl ExploreFindingKind {
    pub fn tag(&self) -> &'static str {
        match self {
            ExploreFindingKind::SilentTransportFailure { .. } => "silent_transport_failure",
            ExploreFindingKind::DuplicateCallWhilePending { .. } => "duplicate_call_while_pending",
            ExploreFindingKind::StuckAfterFailure { .. } => "stuck_after_failure",
            ExploreFindingKind::FaultOnOutcome { .. } => "fault_on_outcome",
        }
    }
}

/// One self-verified finding emitted by failure-path exploration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExploreFinding {
    pub test: String,
    pub file: String,
    pub line: u32,
    pub depth: usize,
    pub kind: ExploreFindingKind,
    pub summary: String,
    pub repro_test: String,
    pub repro_verified: bool,
}

/// Exploration statistics and findings for a single passing `.test.pr` story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryExploreReport {
    pub test: String,
    pub file: String,
    pub explored_branches: usize,
    pub skipped_non_oldest: usize,
    pub truncated: bool,
    pub truncation_reason: Option<String>,
    pub findings: Vec<ExploreFinding>,
}

/// Aggregate exploration report across all selected passing stories.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExploreReport {
    pub stories: Vec<StoryExploreReport>,
    pub total_explored_branches: usize,
    pub total_skipped_non_oldest: usize,
    pub any_truncated: bool,
    pub findings: Vec<ExploreFinding>,
}

impl ExploreReport {
    pub fn has_findings(&self) -> bool {
        !self.findings.is_empty()
    }

    /// Renders a concise human-readable exploration summary with repro snippets.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "\nexplore: {} branch(es) across {} story/stories ({} finding(s), {} non-oldest skipped{})",
            self.total_explored_branches,
            self.stories.len(),
            self.findings.len(),
            self.total_skipped_non_oldest,
            if self.any_truncated { ", truncated" } else { "" },
        );
        for finding in &self.findings {
            let _ = writeln!(
                out,
                "\n  [{}] {}:{} ({}): {}",
                finding.kind.tag(),
                finding.file,
                finding.line,
                finding.test,
                finding.summary
            );
            for line in finding.repro_test.lines() {
                let _ = writeln!(out, "    {line}");
            }
        }
        out
    }

    /// Renders the `"explore": { ... }` JSON object value (without outer key).
    pub fn json_object(&self) -> String {
        let stories_json: Vec<String> = self
            .stories
            .iter()
            .map(|story| {
                let reason = story
                    .truncation_reason
                    .as_deref()
                    .map_or_else(|| "null".to_owned(), json_string);
                let findings_json: Vec<String> =
                    story.findings.iter().map(finding_json).collect();
                format!(
                    "{{\"test\":{},\"file\":{},\"explored_branches\":{},\"skipped_non_oldest\":{},\"truncated\":{},\"truncation_reason\":{},\"findings\":[{}]}}",
                    json_string(&story.test),
                    json_string(&story.file),
                    story.explored_branches,
                    story.skipped_non_oldest,
                    story.truncated,
                    reason,
                    findings_json.join(","),
                )
            })
            .collect();
        let all_findings_json: Vec<String> = self.findings.iter().map(finding_json).collect();
        format!(
            "{{\"explored_branches\":{},\"skipped_non_oldest\":{},\"truncated\":{},\"stories\":[{}],\"findings\":[{}]}}",
            self.total_explored_branches,
            self.total_skipped_non_oldest,
            self.any_truncated,
            stories_json.join(","),
            all_findings_json.join(","),
        )
    }
}

fn finding_json(finding: &ExploreFinding) -> String {
    let extra = match &finding.kind {
        ExploreFindingKind::SilentTransportFailure {
            extern_name,
            code,
            target_kind,
            target_name,
        } => format!(
            ",\"extern\":{},\"code\":{},\"target_kind\":{},\"target\":{}",
            json_string(extern_name),
            json_string(code),
            json_string(target_kind),
            json_string(target_name),
        ),
        ExploreFindingKind::DuplicateCallWhilePending {
            extern_name,
            control_id,
        } => format!(
            ",\"extern\":{},\"control\":{}",
            json_string(extern_name),
            json_string(control_id),
        ),
        ExploreFindingKind::StuckAfterFailure {
            extern_name,
            control_id,
            code,
        } => format!(
            ",\"extern\":{},\"control\":{},\"code\":{}",
            json_string(extern_name),
            json_string(control_id),
            json_string(code),
        ),
        ExploreFindingKind::FaultOnOutcome {
            extern_name,
            outcome,
            fault_code,
        } => format!(
            ",\"extern\":{},\"outcome\":{},\"fault_code\":{}",
            json_string(extern_name),
            json_string(outcome),
            json_string(fault_code),
        ),
    };
    format!(
        "{{\"kind\":{},\"test\":{},\"file\":{},\"line\":{},\"depth\":{},\"summary\":{},\"repro_test\":{},\"repro_verified\":{}{}}}",
        json_string(finding.kind.tag()),
        json_string(&finding.test),
        json_string(&finding.file),
        finding.line,
        finding.depth,
        json_string(&finding.summary),
        json_string(&finding.repro_test),
        finding.repro_verified,
        extra,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PendingTarget {
    Mutation(MutationId),
    Read(ReadId),
}

impl PendingTarget {
    fn kind_str(self) -> &'static str {
        match self {
            PendingTarget::Mutation(_) => "mutation",
            PendingTarget::Read(_) => "resource",
        }
    }

    fn name(self, plan: &Plan) -> String {
        let t = plan.tables();
        match self {
            PendingTarget::Mutation(id) => t
                .mutations
                .get(id.index())
                .and_then(|row| t.string(row.name))
                .unwrap_or("?")
                .to_owned(),
            PendingTarget::Read(id) => t
                .reads
                .get(id.index())
                .and_then(|row| t.string(row.name))
                .unwrap_or("?")
                .to_owned(),
        }
    }

    fn pending_mask(self) -> QueryMask {
        match self {
            PendingTarget::Mutation(id) => QueryMask {
                clear_pending_mutation: Some(id),
                ..QueryMask::NONE
            },
            PendingTarget::Read(id) => QueryMask {
                clear_pending_read: Some(id),
                ..QueryMask::NONE
            },
        }
    }

    fn failed_mask(self) -> QueryMask {
        match self {
            PendingTarget::Mutation(id) => QueryMask {
                clear_failed_mutation: Some(id),
                ..QueryMask::NONE
            },
            PendingTarget::Read(id) => QueryMask {
                clear_failed_read: Some(id),
                ..QueryMask::NONE
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PendingCall {
    id: CallId,
    ext: ExternId,
    target: PendingTarget,
}

#[derive(Debug, Clone, PartialEq)]
struct LiveNodeSnap {
    showing: Vec<(u32, u32)>,
    rows: Vec<(u32, Vec<Value>)>,
    properties: Vec<(u32, String, Value)>,
}

#[derive(Debug, Clone, PartialEq)]
struct MadeTree {
    properties: Vec<(u16, CommandValue)>,
    children: Vec<MadeTree>,
}

#[derive(Debug, Clone, PartialEq)]
struct UiSnapshot {
    ended: Option<Ending>,
    routes: Vec<String>,
    top_nodes: BTreeMap<String, LiveNodeSnap>,
    top_made: BTreeMap<String, Vec<MadeTree>>,
}

fn format_path(steps: &[Step]) -> String {
    let mut buf = String::new();
    for (idx, step) in steps.iter().enumerate() {
        if idx > 0 {
            buf.push('/');
        }
        match &step.key {
            Key::Arm(arm) => {
                let _ = write!(buf, "r{}:a{arm}", step.region.0);
            }
            Key::Row(row) => {
                let _ = write!(buf, "r{}:row{row:?}", step.region.0);
            }
        }
    }
    buf
}

fn build_made_trees(items: &[&crate::Made]) -> Vec<MadeTree> {
    fn build_node(
        id: u64,
        by_id: &BTreeMap<u64, &crate::Made>,
        children_of: &BTreeMap<Option<u64>, Vec<u64>>,
        depth: usize,
    ) -> Option<MadeTree> {
        if depth > 64 {
            return None;
        }
        let made = by_id.get(&id)?;
        let mut properties = made.properties.clone();
        properties.sort_by_key(|(k, _)| *k);
        let mut children = Vec::new();
        if let Some(kids) = children_of.get(&Some(id)) {
            for &kid_id in kids {
                if let Some(child) = build_node(kid_id, by_id, children_of, depth.saturating_add(1))
                {
                    children.push(child);
                }
            }
        }
        Some(MadeTree {
            properties,
            children,
        })
    }

    let mut by_id: BTreeMap<u64, &crate::Made> = BTreeMap::new();
    let mut children_of: BTreeMap<Option<u64>, Vec<u64>> = BTreeMap::new();
    for &item in items {
        by_id.insert(item.id, item);
        children_of.entry(item.parent).or_default().push(item.id);
    }

    let mut roots = Vec::new();
    if let Some(root_ids) = children_of.get(&None) {
        for &id in root_ids {
            if let Some(tree) = build_node(id, &by_id, &children_of, 0) {
                roots.push(tree);
            }
        }
    }
    roots
}

fn ui_snapshot_of(plan: &Plan, session_routes: Vec<String>, ended: Option<Ending>, top_instance: Option<nux_machine::Instance>, engine: &Engine) -> UiSnapshot {
    let tables = plan.tables();
    let mut top_nodes = BTreeMap::new();
    let mut top_made = BTreeMap::new();
    if let Some(inst) = top_instance
        && let Some(scene) = engine.scene(inst)
    {
        for (path, node) in &scene.nodes {
            if !engine.live(inst, path) {
                continue;
            }
            let mut showing: Vec<(u32, u32)> =
                node.showing.iter().map(|(r, arm)| (r.0, *arm)).collect();
            showing.sort_unstable();
            let mut rows: Vec<(u32, Vec<Value>)> =
                node.rows.iter().map(|(r, vals)| (r.0, vals.clone())).collect();
            rows.sort_by_key(|(r, _)| *r);
            let mut properties: Vec<(u32, String, Value)> = node
                .properties
                .iter()
                .map(|(obj, key, val)| {
                    (
                        obj.0,
                        tables.string(*key).unwrap_or("?").to_owned(),
                        val.clone(),
                    )
                })
                .collect();
            properties.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            top_nodes.insert(
                format_path(path),
                LiveNodeSnap {
                    showing,
                    rows,
                    properties,
                },
            );
        }

        let mut grouped: BTreeMap<String, Vec<&crate::Made>> = BTreeMap::new();
        for made in &scene.made {
            if !engine.live(inst, &made.at) {
                continue;
            }
            grouped.entry(format_path(&made.at)).or_default().push(made);
        }
        for (path_key, items) in grouped {
            top_made.insert(path_key, build_made_trees(&items));
        }
    }
    UiSnapshot {
        ended,
        routes: session_routes,
        top_nodes,
        top_made,
    }
}

fn live_ui_snapshot(session: &StandaloneSession<'_>) -> UiSnapshot {
    let top_instance = session
        .record()
        .and_then(|r| r.stack().last().map(|on| on.instance));
    ui_snapshot_of(
        session.plan,
        session.stack_routes(),
        session.ended(),
        top_instance,
        &session.engine,
    )
}

fn masked_ui_snapshot(session: &StandaloneSession<'_>, mask: QueryMask) -> UiSnapshot {
    let Some(record) = session.record() else {
        return live_ui_snapshot(session);
    };
    let Ok((_masked_view, effects)) = view_with_masked_queries(
        session.plan,
        record,
        session.view(),
        session.environment.clone(),
        mask,
    ) else {
        return live_ui_snapshot(session);
    };
    let mut masked_engine = session.engine.clone();
    let _ = masked_engine.apply(&effects);
    let top_instance = record.stack().last().map(|on| on.instance);
    ui_snapshot_of(
        session.plan,
        session.stack_routes(),
        session.ended(),
        top_instance,
        &masked_engine,
    )
}

fn view_own_slots(view: &View) -> Vec<(u64, Vec<Value>, Vec<Vec<Value>>)> {
    view.instances
        .iter()
        .map(|inst| {
            let own = inst
                .state
                .as_ref()
                .map(|s| s.slots.clone())
                .unwrap_or_default();
            let nested = inst
                .nested
                .iter()
                .map(|n| n.state.slots.clone())
                .collect();
            (inst.instance.0, own, nested)
        })
        .collect()
}

fn has_imperative_settlement_effect(
    dispatched: &StandaloneSession<'_>,
    settled: &StandaloneSession<'_>,
) -> bool {
    if dispatched.ended() != settled.ended() {
        return true;
    }
    if dispatched.stack_routes() != settled.stack_routes() {
        return true;
    }
    if settled.sends_made.len() > dispatched.sends_made.len()
        || settled.haptics_made.len() > dispatched.haptics_made.len()
        || settled.calls_made.len() > dispatched.calls_made.len()
    {
        return true;
    }
    let slots_changed = match (dispatched.record(), settled.record()) {
        (Some(d), Some(s)) => d.state().slots() != s.state().slots(),
        (None, None) => false,
        _ => true,
    };
    if slots_changed {
        return true;
    }
    view_own_slots(dispatched.view()) != view_own_slots(settled.view())
}

/// Evaluates the tightened 3-part silent-failure rule for `target`:
/// returns `true` when the failure was silently dropped (no imperative
/// settlement effect, `settled` UI == `dispatched_idle` UI, and masking
/// `failed`/`failure` on `settled` does not change rendered UI).
fn is_silent_transport_failure(
    dispatched: &StandaloneSession<'_>,
    settled: &StandaloneSession<'_>,
    target: PendingTarget,
) -> bool {
    if has_imperative_settlement_effect(dispatched, settled) {
        return false;
    }
    let dispatched_idle_ui = masked_ui_snapshot(dispatched, target.pending_mask());
    let settled_ui = live_ui_snapshot(settled);
    if settled_ui != dispatched_idle_ui {
        return false;
    }
    let settled_unfailed_ui = masked_ui_snapshot(settled, target.failed_mask());
    settled_ui == settled_unfailed_ui
}

fn collect_pending_calls(session: &StandaloneSession<'_>) -> Vec<PendingCall> {
    let Some(record) = session.record() else {
        return Vec::new();
    };
    let mut calls = Vec::new();
    for (idx, held) in record.mutations().iter().enumerate() {
        if let Ok(mid) = u32::try_from(idx) {
            for out in &held.out {
                calls.push(PendingCall {
                    id: out.id,
                    ext: out.ext,
                    target: PendingTarget::Mutation(MutationId(mid)),
                });
            }
        }
    }
    for &(call_id, ext) in &session.asks {
        if let Some(pos) = record.reads().iter().position(|r| r.out == Some(call_id))
            && let Ok(rid) = u32::try_from(pos)
        {
            calls.push(PendingCall {
                id: call_id,
                ext,
                target: PendingTarget::Read(ReadId(rid)),
            });
        }
    }
    calls.sort_by_key(|c| c.id.counter);
    calls
}

fn extern_name(plan: &Plan, ext: ExternId) -> String {
    plan.tables()
        .externs
        .get(ext.index())
        .and_then(|row| plan.tables().string(row.name))
        .unwrap_or("?")
        .to_owned()
}

fn extract_prefix_lines_with_checkpoints(
    source: &str,
    test: &CompiledTest,
    end_line: u32,
    checkpoint_after_lines: &[u32],
    checkpoint_step: &str,
) -> Vec<String> {
    let start_line = test.span.start.line.saturating_add(1);
    if start_line > end_line {
        return Vec::new();
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut out = Vec::new();
    for line_no in start_line..=end_line {
        let Some(idx) = line_no.checked_sub(1).map(|n| n as usize) else {
            continue;
        };
        let Some(&raw) = lines.get(idx) else {
            break;
        };
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !trimmed.starts_with("//") {
            out.push(trimmed.to_owned());
        }
        if checkpoint_after_lines.contains(&line_no) {
            out.push(checkpoint_step.to_owned());
        }
    }
    out
}

fn format_repro_test(title: &str, prefix_lines: &[String], extra_lines: &[String]) -> String {
    let safe_title = title.replace('\\', "\\\\").replace('"', "'");
    let mut out = format!("test \"{safe_title}\"\n");
    for line in prefix_lines {
        let _ = writeln!(out, "  {line}");
    }
    for line in extra_lines {
        let _ = writeln!(out, "  {line}");
    }
    out
}

fn primer_literal(plan: &Plan, ty: TypeId, value: &Value) -> Option<String> {
    let t = plan.tables();
    match (t.types.get(ty.index())?, value) {
        (TypeKind::Boolean, Value::Bool(b)) => Some(if *b { "true" } else { "false" }.to_owned()),
        (TypeKind::Number, Value::Number(n)) => Some(n.text()),
        (TypeKind::Text | TypeKind::Enum { .. }, Value::Text(s)) => {
            primer_compile::words::quoted(s)
        }
        (TypeKind::Optional(_), Value::None) => Some("none".to_owned()),
        (TypeKind::Optional(inner), Value::Some(v)) => {
            Some(format!("some({})", primer_literal(plan, *inner, v)?))
        }
        (TypeKind::List(_), Value::List(items)) if items.is_empty() => Some("[]".to_owned()),
        (TypeKind::List(elem), Value::List(items)) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(primer_literal(plan, *elem, item)?);
            }
            Some(format!("[{}]", parts.join(", ")))
        }
        _ => None,
    }
}

fn enum_variant_values(
    plan: &Plan,
    values: impl Iterator<Item = primer_plan::EnumValueId>,
) -> Option<Vec<Value>> {
    let t = plan.tables();
    let mut out = Vec::new();
    for id in values {
        let row = t.enum_values.get(id.index())?;
        let name = t.string(row.name)?;
        out.push(Value::Text(name.to_owned()));
    }
    Some(out)
}

fn default_value_for_type(plan: &Plan, ty: TypeId, depth: usize) -> Option<Value> {
    if depth > 8 {
        return None;
    }
    let t = plan.tables();
    match t.types.get(ty.index())? {
        TypeKind::Boolean => Some(Value::Bool(false)),
        TypeKind::Number => Some(Value::Number(Number::ZERO)),
        TypeKind::Text => Some(Value::Text(String::new())),
        TypeKind::Duration => Some(Value::Duration(0)),
        TypeKind::Moment => Some(Value::Moment(0)),
        TypeKind::Optional(_) => Some(Value::None),
        TypeKind::List(_) => Some(Value::List(Vec::new())),
        TypeKind::Enum { values } => {
            let first = values.iter().next()?;
            let name = t.enum_values.get(first.index()).and_then(|v| t.string(v.name))?;
            Some(Value::Text(name.to_owned()))
        }
        TypeKind::Shape { fields, .. } => {
            let mut vals = Vec::with_capacity(fields.len as usize);
            for fid in fields.iter() {
                let field = t.fields.get(fid.index())?;
                vals.push(default_value_for_type(plan, field.ty, depth.saturating_add(1))?);
            }
            Some(Value::Record(vals))
        }
        TypeKind::Map { .. } => Some(Value::Record(Vec::new())),
    }
}

struct EnumOutcome {
    fields: Vec<Value>,
    answer_line_args: String,
    summary: String,
}

fn build_enum_outcomes(
    plan: &Plan,
    ret_ty: TypeId,
    max_outcomes: usize,
) -> (Vec<EnumOutcome>, bool) {
    let t = plan.tables();
    let Some(TypeKind::Shape { fields, .. }) = t.types.get(ret_ty.index()) else {
        return (Vec::new(), false);
    };

    let mut field_specs: Vec<(String, TypeId)> = Vec::new();
    for fid in fields.iter() {
        let Some(field) = t.fields.get(fid.index()) else {
            return (Vec::new(), false);
        };
        let name = t.string(field.name).unwrap_or("?").to_owned();
        field_specs.push((name, field.ty));
    }

    let mut base_values = Vec::with_capacity(field_specs.len());
    let mut enum_positions: Vec<(usize, Vec<Value>)> = Vec::new();
    for (pos, (_, ty)) in field_specs.iter().enumerate() {
        let Some(default_val) = default_value_for_type(plan, *ty, 0) else {
            return (Vec::new(), false);
        };
        base_values.push(default_val);
        match t.types.get(ty.index()) {
            Some(TypeKind::Enum { values }) if values.len > 1 => {
                if let Some(variants) = enum_variant_values(plan, values.iter()) {
                    enum_positions.push((pos, variants));
                }
            }
            Some(TypeKind::Optional(inner)) => {
                if let Some(TypeKind::Enum { values }) = t.types.get(inner.index())
                    && values.len > 0
                    && let Some(inner_variants) = enum_variant_values(plan, values.iter())
                {
                    let mut variants = Vec::with_capacity(inner_variants.len().saturating_add(1));
                    variants.push(Value::None);
                    for val in inner_variants {
                        variants.push(Value::Some(Box::new(val)));
                    }
                    enum_positions.push((pos, variants));
                }
            }
            _ => {}
        }
    }

    if enum_positions.is_empty() {
        return (Vec::new(), false);
    }

    let mut total_combos: usize = 1;
    let mut overflow = false;
    for (_, variants) in &enum_positions {
        match total_combos.checked_mul(variants.len()) {
            Some(next) if next <= max_outcomes => total_combos = next,
            _ => {
                overflow = true;
                break;
            }
        }
    }

    let mut combos: Vec<Vec<Value>> = Vec::new();
    if !overflow {
        combos.push(base_values);
        for (pos, variants) in &enum_positions {
            let mut next_combos = Vec::with_capacity(combos.len().saturating_mul(variants.len()));
            for combo in &combos {
                for variant in variants {
                    let mut updated = combo.clone();
                    if let Some(slot) = updated.get_mut(*pos) {
                        *slot = variant.clone();
                    }
                    next_combos.push(updated);
                }
            }
            combos = next_combos;
        }
    } else {
        // Deterministic single-field sweep up to `max_outcomes`.
        if max_outcomes > 0 {
            combos.push(base_values.clone());
        }
        'sweep: for (pos, variants) in &enum_positions {
            for variant in variants.iter().skip(1) {
                if combos.len() >= max_outcomes {
                    break 'sweep;
                }
                let mut updated = base_values.clone();
                if let Some(slot) = updated.get_mut(*pos) {
                    *slot = variant.clone();
                }
                combos.push(updated);
            }
        }
    }

    let mut outcomes = Vec::with_capacity(combos.len());
    for combo in combos {
        let mut all_args = Vec::with_capacity(field_specs.len());
        let mut enum_summary = Vec::new();
        let mut ok = true;
        for (idx, ((name, ty), val)) in field_specs.iter().zip(&combo).enumerate() {
            let Some(lit) = primer_literal(plan, *ty, val) else {
                ok = false;
                break;
            };
            all_args.push(format!("{name}={lit}"));
            if enum_positions.iter().any(|(p, _)| *p == idx) {
                enum_summary.push(format!("{name}={lit}"));
            }
        }
        if ok && t.fits(&Value::Record(combo.clone()), ret_ty) {
            outcomes.push(EnumOutcome {
                fields: combo,
                answer_line_args: all_args.join(" "),
                summary: enum_summary.join(", "),
            });
        }
    }

    (outcomes, overflow)
}

fn verify_silent_failure_repro(
    built: &Built,
    repro_test: &str,
    target: PendingTarget,
    compile_repro: &dyn Fn(&str) -> Option<CompiledTest>,
) -> bool {
    let Some(compiled) = compile_repro(repro_test) else {
        return false;
    };
    let plan = built.loaded_plan();
    let Ok(mut driver) = StepDriver::start(plan, &built.names, &compiled) else {
        return false;
    };
    let Some(last_idx) = compiled.steps.len().checked_sub(1) else {
        return false;
    };
    for idx in 0..compiled.steps.len() {
        if idx == last_idx {
            let dispatched = driver.session.clone();
            if driver.run_step(&compiled, idx).is_err() {
                return false;
            }
            return is_silent_transport_failure(&dispatched, &driver.session, target);
        }
        if driver.run_step(&compiled, idx).is_err() {
            return false;
        }
    }
    false
}

fn verify_failing_repro(
    built: &Built,
    repro_test: &str,
    expected_fail_on_last_step: bool,
    compile_repro: &dyn Fn(&str) -> Option<CompiledTest>,
) -> bool {
    let Some(compiled) = compile_repro(repro_test) else {
        return false;
    };
    let plan = built.loaded_plan();
    let last_line = compiled.steps.last().map(|s| s.span.start.line);
    let synthetic_files = [("__explore_repro.test.pr", repro_test)];
    let tested = run_one(
        "explore",
        &synthetic_files,
        plan,
        &built.names,
        &compiled,
        false,
    );
    let Some(failure) = tested.failure else {
        return false;
    };
    if expected_fail_on_last_step {
        last_line.is_some_and(|line| failure.at.line == line)
    } else {
        true
    }
}

struct StoryExplorer<'a> {
    built: &'a Built,
    test: &'a CompiledTest,
    options: ExploreOptions,
    compile_repro: &'a dyn Fn(&str) -> Option<CompiledTest>,
    story_answered_externs: BTreeSet<ExternId>,
    explored_branches: usize,
    skipped_non_oldest: usize,
    truncated: bool,
    truncation_reason: Option<String>,
    seen_keys: BTreeSet<(usize, u32, &'static str, String)>,
    findings: Vec<ExploreFinding>,
}

impl<'a> StoryExplorer<'a> {
    fn try_consume_branch(&mut self) -> bool {
        if self.explored_branches >= self.options.max_branches {
            self.truncated = true;
            if self.truncation_reason.is_none() {
                self.truncation_reason = Some("max_branches".to_owned());
            }
            return false;
        }
        self.explored_branches = self.explored_branches.saturating_add(1);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn explore_pending_call(
        &mut self,
        dispatched: &StandaloneSession<'_>,
        call: PendingCall,
        depth: usize,
        step_line: u32,
        prefix_lines: &[String],
        call_checked_prefix: &[String],
        trigger_element: Option<&Element>,
        triggered_by_user: bool,
    ) {
        let plan = self.built.loaded_plan();
        let ext_name = extern_name(plan, call.ext);

        // Enforce representable call selection: only fork when this call is
        // the oldest pending call for its extern name (`runner::oldest_out`).
        if dispatched.oldest_out(call.ext) != Some(call.id) {
            self.skipped_non_oldest = self.skipped_non_oldest.saturating_add(1);
            return;
        }

        // Determine whether a Read should be checked for silent transport failure:
        // Mutations are ALWAYS checked; Reads are checked when either user-triggered,
        // answered/failed later in the story, or visibly observed while pending.
        let check_silent_failure = match call.target {
            PendingTarget::Mutation(_) => true,
            PendingTarget::Read(_) => {
                triggered_by_user
                    || self.story_answered_externs.contains(&call.ext)
                    || live_ui_snapshot(dispatched)
                        != masked_ui_snapshot(dispatched, call.target.pending_mask())
            }
        };

        // 1. Transport failures: `fails "offline"` (code 0) and `fails "timeout"` (code 1).
        let mut offline_settled: Option<StandaloneSession<'_>> = None;
        for (code_idx, code_name) in [(0usize, "offline"), (1usize, "timeout")] {
            if !self.try_consume_branch() {
                return;
            }
            let mut branch = dispatched.clone();
            if branch.fail_call(call.ext, code_idx, "", "").is_err() {
                continue;
            }
            if code_idx == 0 {
                offline_settled = Some(branch.clone());
            }
            if check_silent_failure
                && is_silent_transport_failure(dispatched, &branch, call.target)
            {
                let dedup = (
                    depth,
                    step_line,
                    "silent_transport_failure",
                    format!("{ext_name}:{code_name}"),
                );
                if self.seen_keys.insert(dedup) {
                    let fail_step = format!("{ext_name} fails \"{code_name}\"");
                    let repro = format_repro_test(
                        &format!("explore: {} — {ext_name} fails {code_name}", self.test.name),
                        prefix_lines,
                        &[fail_step],
                    );
                    if verify_silent_failure_repro(
                        self.built,
                        &repro,
                        call.target,
                        self.compile_repro,
                    ) {
                        let target_name = call.target.name(plan);
                        let target_kind = call.target.kind_str();
                        self.findings.push(ExploreFinding {
                            test: self.test.name.clone(),
                            file: self.test.file.clone(),
                            line: step_line,
                            depth,
                            summary: format!(
                                "`{ext_name}` ({target_kind} `{target_name}`) fails \"{code_name}\" with no `else` effect, visible UI change, or reactive failure UI"
                            ),
                            kind: ExploreFindingKind::SilentTransportFailure {
                                extern_name: ext_name.clone(),
                                code: code_name.to_owned(),
                                target_kind,
                                target_name,
                            },
                            repro_test: repro,
                            repro_verified: true,
                        });
                    }
                }
            }
        }

        // 2. Repeat-tap while pending (for non-parallel mutations triggered by a control tap).
        if let (PendingTarget::Mutation(mut_id), Some(el)) = (call.target, trigger_element)
            && plan
                .tables()
                .mutations
                .get(mut_id.index())
                .is_some_and(|row| row.mode != Mode::Parallel)
            && dispatched.has_element(el)
            && self.try_consume_branch()
        {
            let before_calls = dispatched.calls_made.len();
            let before_waiting = dispatched
                .record()
                .and_then(|r| r.mutations().get(mut_id.index()))
                .map_or(0, |m| m.waiting.len());
            let mut repeat_branch = dispatched.clone();
            if repeat_branch.tap_element(el).is_ok() {
                let issued_same_ext = repeat_branch
                    .calls_made
                    .get(before_calls..)
                    .is_some_and(|slice| slice.iter().any(|(_, e, _)| *e == call.ext));
                let queued_more = repeat_branch
                    .record()
                    .and_then(|r| r.mutations().get(mut_id.index()))
                    .map_or(0, |m| m.waiting.len())
                    > before_waiting;
                if issued_same_ext || queued_more {
                    let dedup = (
                        depth,
                        step_line,
                        "duplicate_call_while_pending",
                        format!("{ext_name}:{}", el.id),
                    );
                    if self.seen_keys.insert(dedup) {
                        let tap_step = format!(
                            "tap {}",
                            primer_compile::words::quoted(&el.id).unwrap_or_else(|| format!("\"{}\"", el.id))
                        );
                        let expect_step = format!("expect not called {ext_name}");
                        let extra: Vec<String> = if issued_same_ext {
                            vec![tap_step, expect_step]
                        } else {
                            // `queue` mutation: settle the first in-flight call so the
                            // queued duplicate call drains and trips `expect not called`.
                            vec![
                                tap_step,
                                format!("{ext_name} fails \"offline\""),
                                expect_step,
                            ]
                        };
                        let repro = format_repro_test(
                            &format!(
                                "explore: {} — repeat tap '{}' while {ext_name} pending",
                                self.test.name, el.id
                            ),
                            call_checked_prefix,
                            &extra,
                        );
                        if verify_failing_repro(self.built, &repro, true, self.compile_repro) {
                            self.findings.push(ExploreFinding {
                                test: self.test.name.clone(),
                                file: self.test.file.clone(),
                                line: step_line,
                                depth,
                                summary: format!(
                                    "tapping `{}` again while `{ext_name}` is pending triggers a duplicate call",
                                    el.id
                                ),
                                kind: ExploreFindingKind::DuplicateCallWhilePending {
                                    extern_name: ext_name.clone(),
                                    control_id: el.id.clone(),
                                },
                                repro_test: repro,
                                repro_verified: true,
                            });
                        }
                    }
                }
            }
        }

        // 3. Retry-tap after offline failure (check for stuck controls).
        if let (PendingTarget::Mutation(_), Some(el), Some(settled)) =
            (call.target, trigger_element, offline_settled.as_ref())
            && settled.ended().is_none()
            && settled.stack_routes() == dispatched.stack_routes()
            && settled.has_element(el)
            && self.try_consume_branch()
        {
            let before_ui = live_ui_snapshot(settled);
            let mut retry_branch = settled.clone();
            if retry_branch.tap_element(el).is_ok() {
                let reissued = retry_branch.calls_made.len() > settled.calls_made.len();
                let changed_anything = reissued
                    || has_imperative_settlement_effect(settled, &retry_branch)
                    || live_ui_snapshot(&retry_branch) != before_ui;
                if !changed_anything {
                    let dedup = (
                        depth,
                        step_line,
                        "stuck_after_failure",
                        format!("{ext_name}:{}", el.id),
                    );
                    if self.seen_keys.insert(dedup) {
                        let fail_step = format!("{ext_name} fails \"offline\"");
                        let tap_step = format!(
                            "tap {}",
                            primer_compile::words::quoted(&el.id).unwrap_or_else(|| format!("\"{}\"", el.id))
                        );
                        let expect_step = format!("expect called {ext_name}");
                        let repro = format_repro_test(
                            &format!(
                                "explore: {} — retry tap '{}' after {ext_name} fails offline",
                                self.test.name, el.id
                            ),
                            call_checked_prefix,
                            &[fail_step, tap_step, expect_step],
                        );
                        if verify_failing_repro(self.built, &repro, true, self.compile_repro) {
                            self.findings.push(ExploreFinding {
                                test: self.test.name.clone(),
                                file: self.test.file.clone(),
                                line: step_line,
                                depth,
                                summary: format!(
                                    "control `{}` is stuck after `{ext_name}` fails \"offline\" (retrying does nothing)",
                                    el.id
                                ),
                                kind: ExploreFindingKind::StuckAfterFailure {
                                    extern_name: ext_name.clone(),
                                    control_id: el.id.clone(),
                                    code: "offline".to_owned(),
                                },
                                repro_test: repro,
                                repro_verified: true,
                            });
                        }
                    }
                }
            }
        }

        // 4. Bounded enum outcomes (and bounded depth recursion on follow-up calls).
        let ret_ty = dispatched
            .record()
            .and_then(|rec| waiting_type(plan.tables(), rec, call.id))
            .map(|wt| match wt {
                WaitingTy::Send(ty) | WaitingTy::Read(ty) => ty,
            });
        if let Some(ty) = ret_ty {
            let (outcomes, enum_truncated) =
                build_enum_outcomes(plan, ty, self.options.max_enum_outcomes);
            if enum_truncated {
                self.truncated = true;
                if self.truncation_reason.is_none() {
                    self.truncation_reason = Some("max_enum_outcomes".to_owned());
                }
            }
            for outcome in outcomes {
                if !self.try_consume_branch() {
                    return;
                }
                let before_ids: BTreeSet<u64> = collect_pending_calls(dispatched)
                    .into_iter()
                    .map(|c| c.id.counter)
                    .collect();
                let mut enum_branch = dispatched.clone();
                if enum_branch
                    .reply_raw(call.id, Reply::Value(outcome.fields))
                    .is_err()
                {
                    continue;
                }
                let answer_step = format!("{ext_name} answers {}", outcome.answer_line_args);
                if let Some(Ending::Fault(fault_code)) = enum_branch.ended() {
                    let dedup = (
                        depth,
                        step_line,
                        "fault_on_outcome",
                        format!("{ext_name}:{}", outcome.summary),
                    );
                    if self.seen_keys.insert(dedup) {
                        let repro = format_repro_test(
                            &format!(
                                "explore: {} — {ext_name} answers {}",
                                self.test.name, outcome.summary
                            ),
                            prefix_lines,
                            &[answer_step.clone()],
                        );
                        if verify_failing_repro(self.built, &repro, false, self.compile_repro) {
                            self.findings.push(ExploreFinding {
                                test: self.test.name.clone(),
                                file: self.test.file.clone(),
                                line: step_line,
                                depth,
                                summary: format!(
                                    "`{ext_name}` answering ({}) ended in runtime fault `{}`",
                                    outcome.summary,
                                    fault_code.as_str()
                                ),
                                kind: ExploreFindingKind::FaultOnOutcome {
                                    extern_name: ext_name.clone(),
                                    outcome: outcome.summary.clone(),
                                    fault_code: fault_code.as_str().to_owned(),
                                },
                                repro_test: repro,
                                repro_verified: true,
                            });
                        }
                    }
                    continue;
                }

                // Depth recursion into any new pending calls triggered by this outcome.
                let next_depth = depth.saturating_add(1);
                if next_depth < self.options.max_depth {
                    let new_calls: Vec<PendingCall> = collect_pending_calls(&enum_branch)
                        .into_iter()
                        .filter(|c| !before_ids.contains(&c.id.counter))
                        .collect();
                    if !new_calls.is_empty() {
                        let mut next_prefix = prefix_lines.to_vec();
                        next_prefix.push(answer_step);
                        for next_call in new_calls {
                            self.explore_pending_call(
                                &enum_branch,
                                next_call,
                                next_depth,
                                step_line,
                                &next_prefix,
                                &next_prefix,
                                None,
                                true,
                            );
                        }
                    }
                }
            }
        }
    }
}

fn explore_story(
    built: &Built,
    files: &[(&str, &str)],
    test: &CompiledTest,
    options: ExploreOptions,
    compile_repro: &dyn Fn(&str) -> Option<CompiledTest>,
) -> Option<StoryExploreReport> {
    if test.kind != TestKind::Component || !test.unnamed {
        return None;
    }
    let plan = built.loaded_plan();
    let source = files
        .iter()
        .find(|(path, _)| *path == test.file)
        .map_or("", |(_, text)| *text);

    // Collect every extern explicitly answered or failed in this story.
    let mut story_answered_externs = BTreeSet::new();
    for step in &test.steps {
        match &step.act {
            Act::Reply { ext, .. } | Act::Fail { ext, .. } => {
                story_answered_externs.insert(*ext);
            }
            _ => {}
        }
    }

    let mut driver = StepDriver::start(plan, &built.names, test).ok()?;
    let mut explorer = StoryExplorer {
        built,
        test,
        options,
        compile_repro,
        story_answered_externs,
        explored_branches: 0,
        skipped_non_oldest: 0,
        truncated: false,
        truncation_reason: None,
        seen_keys: BTreeSet::new(),
        findings: Vec::new(),
    };

    let mut known_call_ids: BTreeSet<u64> = collect_pending_calls(&driver.session)
        .into_iter()
        .map(|c| c.id.counter)
        .collect();
    // Tracks per-extern source lines where a call was issued without a
    // subsequent `expect [not] called <ext>` assertion, so generated repros
    // can advance the call cursor cleanly before probing repeat/retry taps.
    let mut unasserted_call_lines: BTreeMap<String, Vec<u32>> = BTreeMap::new();

    for (step_idx, written) in test.steps.iter().enumerate() {
        let before_calls_len = driver.session.calls_made.len();
        if driver.run_step(test, step_idx).is_err() {
            // Only passing stories are explored (callers normally run tests first).
            return None;
        }
        match &written.act {
            Act::ExpectCalled { ext, .. } | Act::ExpectNotCalled { ext, .. } => {
                unasserted_call_lines.remove(&extern_name(plan, *ext));
            }
            _ => {}
        }
        if let Some(added) = driver.session.calls_made.get(before_calls_len..) {
            let mut seen_this_step = BTreeSet::new();
            for (_, ext, _) in added {
                let name = extern_name(plan, *ext);
                if seen_this_step.insert(name.clone()) {
                    unasserted_call_lines
                        .entry(name)
                        .or_default()
                        .push(written.span.end.line);
                }
            }
        }
        let after_calls = collect_pending_calls(&driver.session);
        let new_calls: Vec<PendingCall> = after_calls
            .into_iter()
            .filter(|c| known_call_ids.insert(c.id.counter))
            .collect();
        if new_calls.is_empty() {
            continue;
        }

        let trigger_element = match &written.act {
            Act::Tap(el) | Act::Press(el) => Some(el),
            _ => None,
        };
        let triggered_by_user = matches!(
            &written.act,
            Act::Tap(_)
                | Act::Press(_)
                | Act::TapTwice(_)
                | Act::Type { .. }
                | Act::Slide { .. }
                | Act::Select { .. }
                | Act::SwipeElement { .. }
                | Act::ScrollTo { .. }
        );
        let prefix_lines =
            extract_prefix_lines_with_checkpoints(source, test, written.span.end.line, &[], "");
        let dispatched = driver.session.clone();
        for call in new_calls {
            let ext_str = extern_name(plan, call.ext);
            let checkpoints = unasserted_call_lines
                .get(&ext_str)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let checkpoint_step = format!("expect called {ext_str}");
            let call_checked_prefix = extract_prefix_lines_with_checkpoints(
                source,
                test,
                written.span.end.line,
                checkpoints,
                &checkpoint_step,
            );
            explorer.explore_pending_call(
                &dispatched,
                call,
                0,
                written.span.start.line,
                &prefix_lines,
                &call_checked_prefix,
                trigger_element,
                triggered_by_user,
            );
        }
    }

    Some(StoryExploreReport {
        test: test.name.clone(),
        file: test.file.clone(),
        explored_branches: explorer.explored_branches,
        skipped_non_oldest: explorer.skipped_non_oldest,
        truncated: explorer.truncated,
        truncation_reason: explorer.truncation_reason,
        findings: explorer.findings,
    })
}

/// Runs bounded deterministic failure-path exploration across all passing
/// client-side `.test.pr` stories in `built`, using `compile_repro` to compile
/// and replay every generated `.test.pr` snippet.
pub fn explore_folder_with_replayer<F>(
    built: &Built,
    files: &[(&str, &str)],
    filter: Option<&str>,
    options: ExploreOptions,
    compile_repro: F,
) -> ExploreReport
where
    F: Fn(&str) -> Option<CompiledTest>,
{
    let mut report = ExploreReport::default();
    let needle = filter.map(str::to_ascii_lowercase);
    for test in &built.tests {
        if let Some(ref pat) = needle
            && !test.name.to_ascii_lowercase().contains(pat)
        {
            continue;
        }
        if let Some(story) = explore_story(built, files, test, options, &compile_repro) {
            report.total_explored_branches = report
                .total_explored_branches
                .saturating_add(story.explored_branches);
            report.total_skipped_non_oldest = report
                .total_skipped_non_oldest
                .saturating_add(story.skipped_non_oldest);
            report.any_truncated |= story.truncated;
            report.findings.extend(story.findings.iter().cloned());
            report.stories.push(story);
        }
    }
    report
}

/// Convenience wrapper for exploring a plain in-memory Primer folder without
/// custom assets or external packages.
pub fn explore_folder(
    built: &Built,
    files: &[(&str, &str)],
    root: &str,
    filter: Option<&str>,
    options: ExploreOptions,
) -> ExploreReport {
    let base_files: Vec<(&str, &str)> = files
        .iter()
        .copied()
        .filter(|(path, _)| !path.ends_with(".test.pr"))
        .collect();
    explore_folder_with_replayer(built, files, filter, options, |repro_src| {
        let mut with_repro = base_files.clone();
        with_repro.push(("__explore_repro.test.pr", repro_src));
        let compiled = compile(&Folder {
            root,
            header: Header {
                app: "app",
                experience: "explore",
                version: 1,
            },
            files: &with_repro,
            assets: &[],
            drawings: &[],
        });
        match compiled {
            Compiled::Built(b) => b
                .tests
                .into_iter()
                .find(|t| t.file == "__explore_repro.test.pr"),
            Compiled::Refused(_) => None,
        }
    })
}
