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
    CallId, CommandValue, Ending, FaultCode, Key, QueryMask, Reply, Step, View,
    view_with_masked_queries,
};
use primer_compile::{
    Act, CompiledTest, Element, Header, ReplyParts, TestKind, TestSettings, json_string,
};
use primer_folder::{Built, Compiled, Folder, compile};
use primer_plan::{
    ExternId, Mode, MutationId, Number, Plan, ReadId, RowId, TypeId, TypeKind, Value,
};

use crate::Engine;
use crate::runner::{
    ReadScreenState, StandaloneSession, StepDriver, WaitingTy, run_one, waiting_type,
};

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
    pub only_mutations: bool,
}

impl Default for ExploreOptions {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            max_branches: DEFAULT_MAX_BRANCHES,
            max_enum_outcomes: DEFAULT_MAX_ENUM_OUTCOMES,
            only_mutations: false,
        }
    }
}

/// Severity tier for one failure-path finding, ordered `Info < Warning < Error`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExploreSeverity {
    Info,
    #[default]
    Warning,
    Error,
}

impl ExploreSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            ExploreSeverity::Info => "info",
            ExploreSeverity::Warning => "warning",
            ExploreSeverity::Error => "error",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "error" => Some(ExploreSeverity::Error),
            "warning" => Some(ExploreSeverity::Warning),
            "info" => Some(ExploreSeverity::Info),
            _ => None,
        }
    }
}

/// Actionable intent category for one failure-path finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExploreCategory {
    FaultOnOutcome,
    SilentMutationFailure,
    DuplicateCallWhilePending,
    StuckAfterFailure,
    BlockingReadFailure,
    QuietBackgroundRead,
}

impl ExploreCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            ExploreCategory::FaultOnOutcome => "fault_on_outcome",
            ExploreCategory::SilentMutationFailure => "silent_mutation_failure",
            ExploreCategory::DuplicateCallWhilePending => "duplicate_call_while_pending",
            ExploreCategory::StuckAfterFailure => "stuck_after_failure",
            ExploreCategory::BlockingReadFailure => "blocking_read_failure",
            ExploreCategory::QuietBackgroundRead => "quiet_background_read",
        }
    }

    pub fn severity(self) -> ExploreSeverity {
        match self {
            ExploreCategory::FaultOnOutcome
            | ExploreCategory::SilentMutationFailure
            | ExploreCategory::DuplicateCallWhilePending
            | ExploreCategory::StuckAfterFailure => ExploreSeverity::Error,
            ExploreCategory::BlockingReadFailure => ExploreSeverity::Warning,
            ExploreCategory::QuietBackgroundRead => ExploreSeverity::Info,
        }
    }
}

/// Whether the explored host call originated from a direct user action or a background read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExploreTrigger {
    UserAction,
    BackgroundRead,
}

impl ExploreTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            ExploreTrigger::UserAction => "user_action",
            ExploreTrigger::BackgroundRead => "background_read",
        }
    }
}

/// Per-severity finding counts for a story or full exploration report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExploreCounts {
    pub error: usize,
    pub warning: usize,
    pub info: usize,
}

impl ExploreCounts {
    pub fn from_findings(findings: &[ExploreFinding]) -> Self {
        let mut counts = Self::default();
        for finding in findings {
            match finding.severity {
                ExploreSeverity::Error => counts.error = counts.error.saturating_add(1),
                ExploreSeverity::Warning => counts.warning = counts.warning.saturating_add(1),
                ExploreSeverity::Info => counts.info = counts.info.saturating_add(1),
            }
        }
        counts
    }

    pub fn has_at_or_above(self, min_severity: ExploreSeverity) -> bool {
        match min_severity {
            ExploreSeverity::Error => self.error > 0,
            ExploreSeverity::Warning => self.error > 0 || self.warning > 0,
            ExploreSeverity::Info => self.error > 0 || self.warning > 0 || self.info > 0,
        }
    }

    fn json_object(self) -> String {
        format!(
            "{{\"error\":{},\"warning\":{},\"info\":{}}}",
            self.error, self.warning, self.info
        )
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
    pub severity: ExploreSeverity,
    pub category: ExploreCategory,
    pub trigger: ExploreTrigger,
    pub codes: Vec<String>,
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

impl StoryExploreReport {
    pub fn counts(&self) -> ExploreCounts {
        ExploreCounts::from_findings(&self.findings)
    }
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

fn pluralize(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

fn format_codes_summary(codes: &[String]) -> String {
    codes
        .iter()
        .map(|code| format!("\"{code}\""))
        .collect::<Vec<_>>()
        .join(" / ")
}

impl ExploreReport {
    pub fn counts(&self) -> ExploreCounts {
        ExploreCounts::from_findings(&self.findings)
    }

    pub fn has_findings(&self) -> bool {
        !self.findings.is_empty()
    }

    pub fn has_findings_at_or_above(&self, min_severity: ExploreSeverity) -> bool {
        self.counts().has_at_or_above(min_severity)
    }

    /// Renders a human-readable exploration summary using the default
    /// `warning` minimum severity threshold.
    pub fn text(&self) -> String {
        self.text_with_min_severity(ExploreSeverity::Warning)
    }

    /// Renders a human-readable exploration summary, printing full repro
    /// snippets grouped by severity tier for findings `>= min_severity` and
    /// compact one-liners for lower-severity advisories.
    pub fn text_with_min_severity(&self, min_severity: ExploreSeverity) -> String {
        let counts = self.counts();
        let mut out = String::new();
        let _ = writeln!(
            out,
            "\nexplore: {} branch(es) across {} story/stories ({}, {}, {}; {} non-oldest skipped{})",
            self.total_explored_branches,
            self.stories.len(),
            pluralize(counts.error, "error", "errors"),
            pluralize(counts.warning, "warning", "warnings"),
            pluralize(counts.info, "advisory", "advisories"),
            self.total_skipped_non_oldest,
            if self.any_truncated { ", truncated" } else { "" },
        );
        for tier in [
            ExploreSeverity::Error,
            ExploreSeverity::Warning,
            ExploreSeverity::Info,
        ] {
            if tier < min_severity {
                continue;
            }
            for finding in self.findings.iter().filter(|f| f.severity == tier) {
                let _ = writeln!(
                    out,
                    "\n  [{}:{}] {}:{} ({}): {}",
                    finding.severity.as_str(),
                    finding.category.as_str(),
                    finding.file,
                    finding.line,
                    finding.test,
                    finding.summary
                );
                for line in finding.repro_test.lines() {
                    let _ = writeln!(out, "    {line}");
                }
            }
        }
        let filtered: Vec<&ExploreFinding> = self
            .findings
            .iter()
            .filter(|f| f.severity < min_severity)
            .collect();
        if !filtered.is_empty() {
            let hint_tier = if filtered.iter().any(|f| f.severity == ExploreSeverity::Info) {
                "info"
            } else {
                "warning"
            };
            let _ = writeln!(
                out,
                "\n  below --min-severity {} (re-run with `--min-severity {hint_tier}` for repros):",
                min_severity.as_str()
            );
            for tier in [ExploreSeverity::Warning, ExploreSeverity::Info] {
                for finding in filtered.iter().filter(|f| f.severity == tier) {
                    let _ = writeln!(
                        out,
                        "    [{}:{}] {}:{} ({}): {}",
                        finding.severity.as_str(),
                        finding.category.as_str(),
                        finding.file,
                        finding.line,
                        finding.test,
                        finding.summary
                    );
                }
            }
        }
        out
    }

    /// Renders the `"explore": { ... }` JSON object value (without outer key).
    pub fn json_object(&self) -> String {
        let counts = self.counts();
        let stories_json: Vec<String> = self
            .stories
            .iter()
            .map(|story| {
                let story_counts = story.counts();
                let reason = story
                    .truncation_reason
                    .as_deref()
                    .map_or_else(|| "null".to_owned(), json_string);
                let findings_json: Vec<String> =
                    story.findings.iter().map(finding_json).collect();
                format!(
                    "{{\"test\":{},\"file\":{},\"explored_branches\":{},\"skipped_non_oldest\":{},\"truncated\":{},\"truncation_reason\":{},\"counts\":{},\"findings\":[{}]}}",
                    json_string(&story.test),
                    json_string(&story.file),
                    story.explored_branches,
                    story.skipped_non_oldest,
                    story.truncated,
                    reason,
                    story_counts.json_object(),
                    findings_json.join(","),
                )
            })
            .collect();
        let all_findings_json: Vec<String> = self.findings.iter().map(finding_json).collect();
        format!(
            "{{\"explored_branches\":{},\"skipped_non_oldest\":{},\"truncated\":{},\"counts\":{},\"stories\":[{}],\"findings\":[{}]}}",
            self.total_explored_branches,
            self.total_skipped_non_oldest,
            self.any_truncated,
            counts.json_object(),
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
    let codes_json: Vec<String> = finding.codes.iter().map(|c| json_string(c)).collect();
    format!(
        "{{\"severity\":{},\"category\":{},\"trigger\":{},\"codes\":[{}],\"kind\":{},\"test\":{},\"file\":{},\"line\":{},\"depth\":{},\"summary\":{},\"repro_test\":{},\"repro_verified\":{}{}}}",
        json_string(finding.severity.as_str()),
        json_string(finding.category.as_str()),
        json_string(finding.trigger.as_str()),
        codes_json.join(","),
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

/// Returns the synthetic `.test.pr` path placed beside `root` (e.g.
/// `nested/__explore_repro.test.pr` for `root = "nested/main"`), satisfying
/// Primer's requirement that test files sit in the same directory as the root.
pub fn synthetic_repro_path(root: &str) -> String {
    match root.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => format!("{dir}/__explore_repro.test.pr"),
        _ => "__explore_repro.test.pr".to_owned(),
    }
}

fn surviving_own_slots_changed(dispatched: &View, settled: &View) -> bool {
    fn collect(view: &View) -> BTreeMap<(u64, String), &[Value]> {
        let mut map = BTreeMap::new();
        for inst in &view.instances {
            if let Some(state) = &inst.state
                && !state.slots.is_empty()
            {
                map.insert((inst.instance.0, String::new()), state.slots.as_slice());
            }
            let mut paths: Vec<Vec<Step>> = Vec::with_capacity(inst.nested.len());
            for nested in &inst.nested {
                let mut path = nested
                    .parent
                    .and_then(|p| paths.get(p as usize))
                    .cloned()
                    .unwrap_or_default();
                path.push(nested.step.clone());
                if !nested.state.slots.is_empty() {
                    map.insert(
                        (inst.instance.0, format_path(&path)),
                        nested.state.slots.as_slice(),
                    );
                }
                paths.push(path);
            }
        }
        map
    }

    let before = collect(dispatched);
    let after = collect(settled);
    before
        .iter()
        .any(|(key, before_slots)| after.get(key).is_some_and(|after_slots| after_slots != before_slots))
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
    surviving_own_slots_changed(dispatched.view(), settled.view())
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

fn format_settings_lines(settings: &TestSettings) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some((w, h)) = settings.size {
        lines.push(format!("size {w}x{h}"));
    }
    if let Some(dark) = settings.dark {
        lines.push(format!(
            "prefer prefers-color-scheme {}",
            if dark { "dark" } else { "light" }
        ));
    }
    if let Some(reduce) = settings.reduce_motion {
        lines.push(format!(
            "prefer prefers-reduced-motion {}",
            if reduce { "reduce" } else { "no-preference" }
        ));
    }
    if let Some(size) = settings.text_size {
        let num = Number::new(size)
            .map(Number::text)
            .unwrap_or_else(|| format!("{size}"));
        lines.push(format!("text-size {num}"));
    }
    lines
}

fn format_repro_test(
    title: &str,
    settings: &TestSettings,
    prefix_lines: &[String],
    extra_lines: &[String],
) -> String {
    let safe_title = title.replace('\\', "\\\\").replace('"', "'");
    let mut out = String::new();
    for line in format_settings_lines(settings) {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "test \"{safe_title}\"");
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
        (TypeKind::Duration, Value::Duration(ms)) if *ms >= 0 => {
            if *ms > 0 && ms.checked_rem(1000) == Some(0) {
                Some(format!("{}s", ms.checked_div(1000).unwrap_or(0)))
            } else {
                Some(format!("{ms}ms"))
            }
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

const MAX_DEFAULT_VALUE_NODES: usize = 512;

fn default_value_for_type(
    plan: &Plan,
    ty: TypeId,
    depth: usize,
    budget: &mut usize,
) -> Option<Value> {
    if depth > 8 || *budget == 0 {
        return None;
    }
    *budget = budget.saturating_sub(1);
    let t = plan.tables();
    match t.types.get(ty.index())? {
        TypeKind::Boolean => Some(Value::Bool(false)),
        TypeKind::Number => Some(Value::Number(Number::ZERO)),
        TypeKind::Text => Some(Value::Text(String::new())),
        TypeKind::Duration => Some(Value::Duration(1000)),
        TypeKind::Moment => Some(Value::Moment(0)),
        TypeKind::Optional(_) => Some(Value::None),
        TypeKind::List(_) => Some(Value::List(Vec::new())),
        TypeKind::Enum { values } => {
            let first = values.iter().next()?;
            let name = t.enum_values.get(first.index()).and_then(|v| t.string(v.name))?;
            Some(Value::Text(name.to_owned()))
        }
        TypeKind::Shape { fields, .. } => {
            if (fields.len as usize) > *budget {
                return None;
            }
            let mut vals = Vec::with_capacity(fields.len as usize);
            for fid in fields.iter() {
                let field = t.fields.get(fid.index())?;
                vals.push(default_value_for_type(
                    plan,
                    field.ty,
                    depth.saturating_add(1),
                    budget,
                )?);
            }
            Some(Value::Record(vals))
        }
        TypeKind::Map { key, value } => {
            let keys = t.map_keys(*key)?;
            if keys.len() > *budget {
                return None;
            }
            let mut vals = Vec::with_capacity(keys.len());
            for _ in keys {
                vals.push(default_value_for_type(
                    plan,
                    *value,
                    depth.saturating_add(1),
                    budget,
                )?);
            }
            Some(Value::Record(vals))
        }
    }
}

/// Parses `field = <expr>` assignments from a (possibly multiline) `answers`
/// step span while respecting quoted strings, whitespace around `=`, and nested
/// `(...)`, `[...]`, `{...}` delimiters.
fn parse_answer_field_literals(source_span_text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let trimmed = source_span_text.trim_start();
    let Some((_, after_ext)) = trimmed.split_once(char::is_whitespace) else {
        return map;
    };
    let Some(rest) = after_ext.trim_start().strip_prefix("answers") else {
        return map;
    };
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return map;
    }
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i = i.saturating_add(1);
        }
        let name_start = i;
        while i < bytes.len()
            && bytes
                .get(i)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
        {
            i = i.saturating_add(1);
        }
        if i == name_start {
            break;
        }
        let name = rest.get(name_start..i).unwrap_or("").to_owned();
        while i < bytes.len() && bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i = i.saturating_add(1);
        }
        if i >= bytes.len() || bytes.get(i) != Some(&b'=') {
            break;
        }
        i = i.saturating_add(1); // skip '='
        while i < bytes.len() && bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i = i.saturating_add(1);
        }
        let val_start = i;
        let mut depth: usize = 0;
        let mut in_quote = false;
        let mut escape = false;
        while i < bytes.len() {
            let b = bytes.get(i).copied().unwrap_or(0);
            if in_quote {
                if escape {
                    escape = false;
                } else if b == b'\\' {
                    escape = true;
                } else if b == b'"' {
                    in_quote = false;
                }
            } else {
                match b {
                    b'"' => in_quote = true,
                    b'(' | b'[' | b'{' => depth = depth.saturating_add(1),
                    b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                    _ if depth == 0 && b.is_ascii_whitespace() => break,
                    _ => {}
                }
            }
            i = i.saturating_add(1);
        }
        if let Some(raw_val) = rest.get(val_start..i)
            && !raw_val.is_empty()
        {
            // Collapse multiline constructors into a single line while preserving
            // quoted string contents verbatim.
            let mut single_line = String::with_capacity(raw_val.len());
            let mut q = false;
            let mut esc = false;
            let mut prev_ws = false;
            for ch in raw_val.chars() {
                if q {
                    single_line.push(ch);
                    if esc {
                        esc = false;
                    } else if ch == '\\' {
                        esc = true;
                    } else if ch == '"' {
                        q = false;
                    }
                } else if ch == '"' {
                    q = true;
                    prev_ws = false;
                    single_line.push(ch);
                } else if ch == '\n' || ch == '\r' {
                    if !prev_ws {
                        single_line.push(' ');
                        prev_ws = true;
                    }
                } else if ch.is_ascii_whitespace() {
                    if !prev_ws {
                        single_line.push(' ');
                        prev_ws = true;
                    }
                } else {
                    prev_ws = false;
                    single_line.push(ch);
                }
            }
            map.insert(name, single_line.trim().to_owned());
        }
    }
    map
}

#[derive(Clone)]
struct StoryAnswerSample {
    values: Vec<Value>,
    field_literals: BTreeMap<String, String>,
}

struct EnumOutcome {
    fields: Vec<Value>,
    answer_line_args: String,
    summary: String,
    is_canceled: bool,
}

struct EnumBuildResult {
    outcomes: Vec<EnumOutcome>,
    enum_cap_truncated: bool,
    unrepresentable: bool,
}

fn build_enum_outcomes(
    plan: &Plan,
    ret_ty: TypeId,
    max_outcomes: usize,
    materialize_cap: usize,
    sample: Option<&StoryAnswerSample>,
) -> EnumBuildResult {
    let empty = EnumBuildResult {
        outcomes: Vec::new(),
        enum_cap_truncated: false,
        unrepresentable: false,
    };
    let t = plan.tables();
    let Some(TypeKind::Shape { fields, .. }) = t.types.get(ret_ty.index()) else {
        return empty;
    };

    let mut field_specs: Vec<(String, TypeId)> = Vec::new();
    for fid in fields.iter() {
        let Some(field) = t.fields.get(fid.index()) else {
            return empty;
        };
        let name = t.string(field.name).unwrap_or("?").to_owned();
        field_specs.push((name, field.ty));
    }

    // First detect eligible enum dimensions before consuming any default-value
    // construction budget, so large non-enum shapes never falsely report truncation.
    let mut enum_positions: Vec<(String, usize, Vec<Value>)> = Vec::new();
    for (pos, (name, ty)) in field_specs.iter().enumerate() {
        match t.types.get(ty.index()) {
            Some(TypeKind::Enum { values }) if values.len > 1 => {
                if let Some(variants) = enum_variant_values(plan, values.iter()) {
                    enum_positions.push((name.clone(), pos, variants));
                }
            }
            Some(TypeKind::Optional(inner)) => {
                if let Some(TypeKind::Enum { values }) = t.types.get(inner.index())
                    && values.len > 0
                    && let Some(inner_variants) = enum_variant_values(plan, values.iter())
                {
                    let mut variants = Vec::with_capacity(inner_variants.len().saturating_add(1));
                    variants.push(Value::None);
                    for v in inner_variants {
                        variants.push(Value::Some(Box::new(v)));
                    }
                    enum_positions.push((name.clone(), pos, variants));
                }
            }
            _ => {}
        }
    }

    if enum_positions.is_empty() {
        return empty;
    }

    let mut base_values = Vec::with_capacity(field_specs.len());
    let mut base_literals: Vec<Option<String>> = Vec::with_capacity(field_specs.len());
    let mut default_budget = MAX_DEFAULT_VALUE_NODES;
    for (pos, (name, ty)) in field_specs.iter().enumerate() {
        let sample_val = sample
            .and_then(|s| s.values.get(pos))
            .filter(|v| t.fits(v, *ty))
            .cloned();
        let val = match sample_val {
            Some(v) => v,
            None => match default_value_for_type(plan, *ty, 0, &mut default_budget) {
                Some(v) => v,
                None => {
                    return EnumBuildResult {
                        outcomes: Vec::new(),
                        enum_cap_truncated: false,
                        unrepresentable: true,
                    };
                }
            },
        };
        let literal = primer_literal(plan, *ty, &val).or_else(|| {
            sample
                .and_then(|s| s.field_literals.get(name))
                .cloned()
        });
        base_values.push(val);
        base_literals.push(literal);
    }

    // Sort enum dimensions by field name so both Cartesian order and capped
    // single-field sweeps follow deterministic sorted field order.
    enum_positions.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    // Verify all non-enum sibling fields have representable literals before
    // constructing combinations; if not, report explicit truncation.
    for (pos, lit) in base_literals.iter().enumerate() {
        let is_enum_pos = enum_positions.iter().any(|(_, p, _)| *p == pos);
        if !is_enum_pos && lit.is_none() {
            return EnumBuildResult {
                outcomes: Vec::new(),
                enum_cap_truncated: false,
                unrepresentable: true,
            };
        }
    }

    let mut total_combos: usize = 1;
    let mut overflow = false;
    for (_, _, variants) in &enum_positions {
        match total_combos.checked_mul(variants.len()) {
            Some(next) if next <= max_outcomes => total_combos = next,
            _ => {
                overflow = true;
                break;
            }
        }
    }

    let effective_limit = max_outcomes.min(materialize_cap);
    let mut combos: Vec<Vec<Value>> = Vec::new();
    if !overflow {
        // Generate at most `effective_limit` combinations lazily via mixed-radix
        // indexing so large `--max-enum-outcomes` with small `--max-branches`
        // never allocates unbounded Cartesian vectors.
        let count = total_combos.min(effective_limit);
        combos.reserve(count);
        for index in 0..count {
            let mut combo = base_values.clone();
            let mut rem = index;
            for (_, pos, variants) in enum_positions.iter().rev() {
                let radix = variants.len();
                if radix == 0 {
                    continue;
                }
                let digit = rem.checked_rem(radix).unwrap_or(0);
                rem = rem.checked_div(radix).unwrap_or(0);
                if let (Some(slot), Some(variant)) = (combo.get_mut(*pos), variants.get(digit)) {
                    *slot = variant.clone();
                }
            }
            combos.push(combo);
        }
    } else {
        // Deterministic single-field sweep in sorted field-name order up to
        // `effective_limit`.
        if effective_limit > 0 {
            let mut baseline = base_values.clone();
            for (_, pos, variants) in &enum_positions {
                if let (Some(slot), Some(first)) = (baseline.get_mut(*pos), variants.first()) {
                    *slot = first.clone();
                }
            }
            combos.push(baseline.clone());
            'sweep: for (_, pos, variants) in &enum_positions {
                for variant in variants.iter().skip(1) {
                    if combos.len() >= effective_limit {
                        break 'sweep;
                    }
                    let mut updated = baseline.clone();
                    if let Some(slot) = updated.get_mut(*pos) {
                        *slot = variant.clone();
                    }
                    combos.push(updated);
                }
            }
        }
    }

    let mut outcomes = Vec::with_capacity(combos.len());
    let mut unrepresentable = false;
    for combo in combos {
        let mut all_args = Vec::with_capacity(field_specs.len());
        let mut enum_summary = Vec::new();
        let mut is_canceled = false;
        let mut ok = true;
        for (idx, ((name, ty), val)) in field_specs.iter().zip(&combo).enumerate() {
            let is_enum = enum_positions.iter().any(|(_, p, _)| *p == idx);
            let lit = if is_enum {
                primer_literal(plan, *ty, val)
            } else {
                primer_literal(plan, *ty, val)
                    .or_else(|| base_literals.get(idx).and_then(Option::clone))
            };
            let Some(lit) = lit else {
                ok = false;
                unrepresentable = true;
                break;
            };
            all_args.push(format!("{name}={lit}"));
            if is_enum {
                enum_summary.push(format!("{name}={lit}"));
                let val_is_canceled = match val {
                    Value::Text(s) => s == "canceled" || s == "cancelled",
                    Value::Some(inner) => {
                        matches!(inner.as_ref(), Value::Text(s) if s == "canceled" || s == "cancelled")
                    }
                    _ => false,
                };
                if val_is_canceled {
                    is_canceled = true;
                }
            }
        }
        if ok && t.fits(&Value::Record(combo.clone()), ret_ty) {
            outcomes.push(EnumOutcome {
                fields: combo,
                answer_line_args: all_args.join(" "),
                summary: enum_summary.join(", "),
                is_canceled,
            });
        }
    }

    EnumBuildResult {
        outcomes,
        enum_cap_truncated: overflow,
        unrepresentable,
    }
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

fn verify_fault_repro(
    built: &Built,
    repro_test: &str,
    expected_fault: FaultCode,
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
    for idx in 0..last_idx {
        if driver.run_step(&compiled, idx).is_err() {
            return false;
        }
        if matches!(driver.session.ended(), Some(Ending::Fault(_))) {
            return false;
        }
    }
    let _ = driver.run_step(&compiled, last_idx);
    driver.session.ended() == Some(Ending::Fault(expected_fault))
}

fn verify_failing_repro(
    built: &Built,
    repro_test: &str,
    compile_repro: &dyn Fn(&str) -> Option<CompiledTest>,
) -> bool {
    let Some(compiled) = compile_repro(repro_test) else {
        return false;
    };
    let plan = built.loaded_plan();
    let last_line = compiled.steps.last().map(|s| s.span.start.line);
    let synthetic_files = [(compiled.file.as_str(), repro_test)];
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
    last_line.is_some_and(|line| failure.at.line == line)
}

#[derive(Debug, Clone, PartialEq)]
enum CausalStep {
    StoryStep(usize),
    ReplyFields(String, Vec<Value>),
    ReplyOne(String, Value),
    Fail(String, usize, String, String),
}

fn is_expect_act(act: &Act) -> bool {
    matches!(
        act,
        Act::ExpectRoute(_)
            | Act::ExpectEntry(_)
            | Act::ExpectOwed(_)
            | Act::ExpectHeld(_)
            | Act::ExpectEnded
            | Act::ExpectState { .. }
            | Act::ExpectSaved { .. }
            | Act::ExpectAsked { .. }
            | Act::ExpectRead { .. }
            | Act::ExpectConstant { .. }
            | Act::ExpectConstantRead { .. }
            | Act::ExpectText { .. }
            | Act::ExpectHas(_)
            | Act::ExpectMissing(_)
            | Act::ExpectFocused(_)
            | Act::ExpectSent { .. }
            | Act::ExpectNotSent { .. }
            | Act::ExpectCalled { .. }
            | Act::ExpectNotCalled { .. }
            | Act::ExpectHaptic { .. }
            | Act::ExpectNotHaptic { .. }
            | Act::ExpectStatusBar(_)
            | Act::ExpectHomeBar(_)
    )
}

fn causal_step_of(plan: &Plan, step_idx: usize, act: &Act) -> Option<CausalStep> {
    if is_expect_act(act) {
        return None;
    }
    Some(match act {
        Act::Reply { ext, reply: ReplyParts::Fields(values) } => {
            CausalStep::ReplyFields(extern_name(plan, *ext), values.clone())
        }
        Act::Reply { ext, reply: ReplyParts::One(value) } => {
            CausalStep::ReplyOne(extern_name(plan, *ext), value.clone())
        }
        Act::Fail { ext, code, reason, message } => CausalStep::Fail(
            extern_name(plan, *ext),
            *code,
            reason.clone(),
            message.clone(),
        ),
        _ => CausalStep::StoryStep(step_idx),
    })
}

fn causal_key(steps: &[CausalStep]) -> String {
    let mut out = String::new();
    for (idx, step) in steps.iter().enumerate() {
        if idx > 0 {
            out.push(';');
        }
        match step {
            CausalStep::StoryStep(i) => {
                let _ = write!(out, "S:{i}");
            }
            CausalStep::ReplyFields(ext, vals) => {
                let _ = write!(out, "RF:{ext}:{vals:?}");
            }
            CausalStep::ReplyOne(ext, val) => {
                let _ = write!(out, "RO:{ext}:{val:?}");
            }
            CausalStep::Fail(ext, code, reason, message) => {
                let _ = write!(out, "F:{ext}:{code}:{reason:?}:{message:?}");
            }
        }
    }
    out
}

struct StoryExplorer<'a> {
    built: &'a Built,
    test: &'a CompiledTest,
    options: ExploreOptions,
    compile_repro: &'a dyn Fn(&str) -> Option<CompiledTest>,
    story_answered_externs: BTreeSet<ExternId>,
    story_answer_samples: BTreeMap<ExternId, StoryAnswerSample>,
    explored_branches: usize,
    skipped_non_oldest: usize,
    truncated: bool,
    truncation_reason: Option<String>,
    seen_keys: BTreeSet<(&'static str, String)>,
    findings: Vec<ExploreFinding>,
}

impl<'a> StoryExplorer<'a> {
    fn mark_truncated(&mut self, reason: &str) {
        self.truncated = true;
        if self.truncation_reason.is_none() {
            self.truncation_reason = Some(reason.to_owned());
        }
    }

    fn try_consume_branch(&mut self) -> bool {
        if self.explored_branches >= self.options.max_branches {
            self.mark_truncated("max_branches");
            return false;
        }
        self.explored_branches = self.explored_branches.saturating_add(1);
        true
    }

    fn target_dedup_tag(target: PendingTarget) -> String {
        match target {
            PendingTarget::Mutation(id) => format!("m:{}", id.0),
            PendingTarget::Read(id) => format!("r:{}", id.0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_fault_finding(
        &mut self,
        call: PendingCall,
        depth: usize,
        step_line: u32,
        ext_name: &str,
        outcome_label: &str,
        trigger: ExploreTrigger,
        codes: Vec<String>,
        prefix_lines: &[String],
        causal_steps: &[CausalStep],
        trigger_step: String,
        fault_code: FaultCode,
    ) {
        let dedup = (
            "fault_on_outcome",
            format!(
                "{}:{}:{}:{}",
                Self::target_dedup_tag(call.target),
                ext_name,
                outcome_label,
                causal_key(causal_steps)
            ),
        );
        if !self.seen_keys.insert(dedup) {
            return;
        }
        let repro = format_repro_test(
            &format!("explore: {} — {ext_name} {outcome_label}", self.test.name),
            &self.test.settings,
            prefix_lines,
            &[trigger_step],
        );
        if verify_fault_repro(self.built, &repro, fault_code, self.compile_repro) {
            let category = ExploreCategory::FaultOnOutcome;
            self.findings.push(ExploreFinding {
                test: self.test.name.clone(),
                file: self.test.file.clone(),
                line: step_line,
                depth,
                severity: category.severity(),
                category,
                trigger,
                codes,
                summary: format!(
                    "`{ext_name}` ({outcome_label}) ended in runtime fault `{}`",
                    fault_code.as_str()
                ),
                kind: ExploreFindingKind::FaultOnOutcome {
                    extern_name: ext_name.to_owned(),
                    outcome: outcome_label.to_owned(),
                    fault_code: fault_code.as_str().to_owned(),
                },
                repro_test: repro,
                repro_verified: true,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn probe_retry_stuck_candidate(
        &mut self,
        dispatched: &StandaloneSession<'_>,
        settled: &StandaloneSession<'_>,
        before_ids: &BTreeSet<u64>,
        failing_ext: &str,
        expect_ext: &str,
        call_checked_prefix: &[String],
        el: &Element,
        outcome_step: &str,
        outcome_code: &str,
    ) -> Option<(String, String)> {
        if settled.ended().is_some()
            || settled.stack_routes() != dispatched.stack_routes()
            || !settled.has_element(el)
        {
            return None;
        }
        // If settling the failure/outcome dispatched a recovery/fallback host
        // call that is still in-flight, do not falsely classify the control as
        // stuck while recovery is actively pending.
        let recovery_in_flight = collect_pending_calls(settled)
            .iter()
            .any(|c| !before_ids.contains(&c.id.counter));
        if recovery_in_flight {
            return None;
        }
        if !self.try_consume_branch() {
            return None;
        }
        let before_ui = live_ui_snapshot(settled);
        let mut retry_branch = settled.clone();
        if retry_branch.tap_element(el).is_err() {
            return None;
        }
        let reissued = retry_branch.calls_made.len() > settled.calls_made.len();
        let changed_anything = reissued
            || has_imperative_settlement_effect(settled, &retry_branch)
            || live_ui_snapshot(&retry_branch) != before_ui;
        if changed_anything {
            return None;
        }
        let target_text = format_element_target(el);
        let tap_step = format!("tap {target_text}");
        let expect_step = format!("expect called {expect_ext}");
        let repro = format_repro_test(
            &format!(
                "explore: {} — retry tap '{}' after {failing_ext} {outcome_code}",
                self.test.name, el.id
            ),
            &self.test.settings,
            call_checked_prefix,
            &[outcome_step.to_owned(), tap_step, expect_step],
        );
        verify_failing_repro(self.built, &repro, self.compile_repro)
            .then(|| (outcome_code.to_owned(), repro))
    }

    #[allow(clippy::too_many_arguments)]
    fn record_stuck_finding(
        &mut self,
        call: PendingCall,
        depth: usize,
        step_line: u32,
        failing_ext: &str,
        causal_steps: &[CausalStep],
        el: &Element,
        dedup_group: &str,
        verified: Vec<(String, String)>,
    ) {
        let Some((primary_code, primary_repro)) = verified.first().cloned() else {
            return;
        };
        let target_text = format_element_target(el);
        let dedup = (
            "stuck_after_failure",
            format!(
                "{}:{}:{}:{dedup_group}:{}",
                Self::target_dedup_tag(call.target),
                failing_ext,
                target_text,
                causal_key(causal_steps)
            ),
        );
        if !self.seen_keys.insert(dedup) {
            return;
        }
        let codes: Vec<String> = verified.into_iter().map(|(code, _)| code).collect();
        let codes_str = format_codes_summary(&codes);
        let category = ExploreCategory::StuckAfterFailure;
        self.findings.push(ExploreFinding {
            test: self.test.name.clone(),
            file: self.test.file.clone(),
            line: step_line,
            depth,
            severity: category.severity(),
            category,
            trigger: ExploreTrigger::UserAction,
            codes,
            summary: format!(
                "control `{}` is stuck after `{failing_ext}` settles {codes_str} (retrying does nothing)",
                el.id
            ),
            kind: ExploreFindingKind::StuckAfterFailure {
                extern_name: failing_ext.to_owned(),
                control_id: el.id.clone(),
                code: primary_code,
            },
            repro_test: primary_repro,
            repro_verified: true,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn explore_followup_calls(
        &mut self,
        branch: &StandaloneSession<'_>,
        before_ids: &BTreeSet<u64>,
        depth: usize,
        step_line: u32,
        prefix_lines: &[String],
        call_checked_prefix: &[String],
        causal_steps: &[CausalStep],
        extra_step: &str,
        extra_causal: CausalStep,
        recovery_element: Option<&Element>,
        recovery_expect_extern: Option<&str>,
    ) {
        let new_calls: Vec<PendingCall> = collect_pending_calls(branch)
            .into_iter()
            .filter(|c| !before_ids.contains(&c.id.counter))
            .filter(|c| !(self.options.only_mutations && matches!(c.target, PendingTarget::Read(_))))
            .collect();
        if new_calls.is_empty() {
            return;
        }
        let next_depth = depth.saturating_add(1);
        if next_depth >= self.options.max_depth {
            let has_eligible = new_calls
                .iter()
                .any(|c| branch.oldest_out(c.ext) == Some(c.id));
            if has_eligible {
                self.mark_truncated("max_depth");
            }
            return;
        }
        let mut next_prefix = prefix_lines.to_vec();
        next_prefix.push(extra_step.to_owned());
        let mut next_checked = call_checked_prefix.to_vec();
        next_checked.push(extra_step.to_owned());
        let mut next_causal = causal_steps.to_vec();
        next_causal.push(extra_causal);
        for next_call in new_calls {
            self.explore_pending_call(
                branch,
                next_call,
                next_depth,
                step_line,
                &next_prefix,
                &next_checked,
                &next_causal,
                recovery_element,
                recovery_expect_extern,
                true,
                false,
            );
        }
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
        causal_steps: &[CausalStep],
        trigger_element: Option<&Element>,
        retry_expect_extern: Option<&str>,
        triggered_by_user: bool,
        direct_user_refresh: bool,
    ) {
        if self.options.only_mutations && matches!(call.target, PendingTarget::Read(_)) {
            return;
        }

        let plan = self.built.loaded_plan();
        let ext_name = extern_name(plan, call.ext);

        // Enforce representable call selection: only fork when this call is
        // the oldest pending call for its extern name (`runner::oldest_out`).
        if dispatched.oldest_out(call.ext) != Some(call.id) {
            self.skipped_non_oldest = self.skipped_non_oldest.saturating_add(1);
            return;
        }

        let before_ids: BTreeSet<u64> = collect_pending_calls(dispatched)
            .into_iter()
            .map(|c| c.id.counter)
            .collect();

        let call_trigger = match call.target {
            PendingTarget::Mutation(_) => ExploreTrigger::UserAction,
            PendingTarget::Read(_) => {
                if direct_user_refresh {
                    ExploreTrigger::UserAction
                } else {
                    ExploreTrigger::BackgroundRead
                }
            }
        };

        // Eligibility gate for quiet background reads: reads that are not
        // blocking and not direct user refreshes still surface `info`
        // advisories when user-triggered, answered/failed later in the story,
        // or visibly observed via `pending(read)`.
        let read_advisory_eligible = match call.target {
            PendingTarget::Mutation(_) => true,
            PendingTarget::Read(_) => {
                triggered_by_user
                    || self.story_answered_externs.contains(&call.ext)
                    || live_ui_snapshot(dispatched)
                        != masked_ui_snapshot(dispatched, call.target.pending_mask())
            }
        };

        // 1. Transport failures: probe both `fails "offline"` (code 0) and
        //    `fails "timeout"` (code 1) first so identical findings within
        //    this single dispatched call collapse into one finding carrying
        //    `codes: ["offline", "timeout"]`.
        let mut settled_failures: Vec<(usize, &'static str, String, StandaloneSession<'_>)> =
            Vec::new();
        let mut silent_candidates: Vec<(
            &'static str,
            String,
            ExploreCategory,
            ReadScreenState,
        )> = Vec::new();
        let mut budget_exhausted = false;
        for (code_idx, code_name) in [(0usize, "offline"), (1usize, "timeout")] {
            if !self.try_consume_branch() {
                budget_exhausted = true;
                break;
            }
            let mut branch = dispatched.clone();
            if branch.fail_call(call.ext, code_idx, "", "").is_err() {
                continue;
            }
            let fail_step = format!("{ext_name} fails \"{code_name}\"");
            if let Some(Ending::Fault(fault_code)) = branch.ended() {
                self.record_fault_finding(
                    call,
                    depth,
                    step_line,
                    &ext_name,
                    &format!("fails \"{code_name}\""),
                    call_trigger,
                    vec![code_name.to_owned()],
                    prefix_lines,
                    causal_steps,
                    fail_step,
                    fault_code,
                );
                continue;
            }
            match call.target {
                PendingTarget::Mutation(_) => {
                    if is_silent_transport_failure(dispatched, &branch, call.target) {
                        silent_candidates.push((
                            code_name,
                            fail_step.clone(),
                            ExploreCategory::SilentMutationFailure,
                            ReadScreenState::FallbackVisible,
                        ));
                    }
                }
                PendingTarget::Read(_) => {
                    let screen_state = branch.read_screen_state();
                    let is_blocking =
                        matches!(screen_state, ReadScreenState::Blocking(_)) || direct_user_refresh;
                    if is_blocking {
                        if is_silent_transport_failure(dispatched, &branch, call.target) {
                            silent_candidates.push((
                                code_name,
                                fail_step.clone(),
                                ExploreCategory::BlockingReadFailure,
                                screen_state,
                            ));
                        }
                    } else if read_advisory_eligible
                        && is_silent_transport_failure(dispatched, &branch, call.target)
                    {
                        silent_candidates.push((
                            code_name,
                            fail_step.clone(),
                            ExploreCategory::QuietBackgroundRead,
                            screen_state,
                        ));
                    }
                }
            }
            settled_failures.push((code_idx, code_name, fail_step, branch));
        }

        // Collapse verified silent transport failures by category within this
        // single dispatched call invocation.
        let mut grouped_categories: Vec<ExploreCategory> = Vec::new();
        for &(_, _, cat, _) in &silent_candidates {
            if !grouped_categories.contains(&cat) {
                grouped_categories.push(cat);
            }
        }
        for category in grouped_categories {
            let mut verified: Vec<(&'static str, String, ReadScreenState)> = Vec::new();
            for &(code_name, ref fail_step, cat, screen_state) in &silent_candidates {
                if cat != category {
                    continue;
                }
                let repro = format_repro_test(
                    &format!("explore: {} — {ext_name} fails {code_name}", self.test.name),
                    &self.test.settings,
                    prefix_lines,
                    &[fail_step.clone()],
                );
                if verify_silent_failure_repro(self.built, &repro, call.target, self.compile_repro) {
                    verified.push((code_name, repro, screen_state));
                }
            }
            let Some((primary_code, primary_repro, screen_state)) = verified.first().cloned()
            else {
                continue;
            };
            let dedup = (
                category.as_str(),
                format!(
                    "{}:{}:{}",
                    Self::target_dedup_tag(call.target),
                    ext_name,
                    causal_key(causal_steps)
                ),
            );
            if !self.seen_keys.insert(dedup) {
                continue;
            }
            let codes: Vec<String> = verified.iter().map(|(c, _, _)| (*c).to_owned()).collect();
            let codes_str = format_codes_summary(&codes);
            let target_name = call.target.name(plan);
            let target_kind = call.target.kind_str();
            let summary = match category {
                ExploreCategory::SilentMutationFailure => format!(
                    "`{ext_name}` ({target_kind} `{target_name}`) fails {codes_str} with no `else` effect, visible UI change, or reactive failure UI"
                ),
                ExploreCategory::BlockingReadFailure => match (screen_state, direct_user_refresh) {
                    (ReadScreenState::Blocking(reason), true) => format!(
                        "`{ext_name}` ({target_kind} `{target_name}`) fails {codes_str} on direct user refresh and leaves {reason}"
                    ),
                    (ReadScreenState::Blocking(reason), false) => format!(
                        "`{ext_name}` ({target_kind} `{target_name}`) fails {codes_str} silently and leaves {reason}"
                    ),
                    (_, _) => format!(
                        "`{ext_name}` ({target_kind} `{target_name}`) fails {codes_str} silently on direct user refresh"
                    ),
                },
                ExploreCategory::QuietBackgroundRead => match screen_state {
                    ReadScreenState::TransientStartupWait => format!(
                        "`{ext_name}` ({target_kind} `{target_name}`) fails {codes_str} quietly while startup is waiting on another pending call"
                    ),
                    _ => format!(
                        "`{ext_name}` ({target_kind} `{target_name}`) fails {codes_str} quietly while the active screen retains fallback content and usable controls"
                    ),
                },
                _ => format!(
                    "`{ext_name}` ({target_kind} `{target_name}`) fails {codes_str} silently"
                ),
            };
            self.findings.push(ExploreFinding {
                test: self.test.name.clone(),
                file: self.test.file.clone(),
                line: step_line,
                depth,
                severity: category.severity(),
                category,
                trigger: call_trigger,
                codes,
                summary,
                kind: ExploreFindingKind::SilentTransportFailure {
                    extern_name: ext_name.clone(),
                    code: primary_code.to_owned(),
                    target_kind,
                    target_name,
                },
                repro_test: primary_repro,
                repro_verified: true,
            });
        }

        if budget_exhausted {
            return;
        }

        // Explore follow-up calls dispatched by `else` handlers up to `max_depth`,
        // preserving the initiating control so deferred stuck-control probes run
        // once the fallback/recovery call settles.
        for (code_idx, _, fail_step, branch) in &settled_failures {
            self.explore_followup_calls(
                branch,
                &before_ids,
                depth,
                step_line,
                prefix_lines,
                call_checked_prefix,
                causal_steps,
                fail_step,
                CausalStep::Fail(ext_name.clone(), *code_idx, String::new(), String::new()),
                trigger_element,
                Some(retry_expect_extern.unwrap_or(ext_name.as_str())),
            );
        }

        // 2. Repeat-tap while pending (for non-parallel direct user-triggered mutations).
        if depth == 0
            && let (PendingTarget::Mutation(mut_id), Some(el)) = (call.target, trigger_element)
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
                    let target_text = format_element_target(el);
                    let dedup = (
                        "duplicate_call_while_pending",
                        format!(
                            "{}:{}:{}:{}",
                            Self::target_dedup_tag(call.target),
                            ext_name,
                            target_text,
                            causal_key(causal_steps)
                        ),
                    );
                    if self.seen_keys.insert(dedup) {
                        let tap_step = format!("tap {target_text}");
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
                            &self.test.settings,
                            call_checked_prefix,
                            &extra,
                        );
                        if verify_failing_repro(self.built, &repro, self.compile_repro) {
                            let category = ExploreCategory::DuplicateCallWhilePending;
                            self.findings.push(ExploreFinding {
                                test: self.test.name.clone(),
                                file: self.test.file.clone(),
                                line: step_line,
                                depth,
                                severity: category.severity(),
                                category,
                                trigger: ExploreTrigger::UserAction,
                                codes: Vec::new(),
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

        // 3. Retry-tap after transport failures (offline & timeout) to detect
        //    stuck controls, collapsing identical offline/timeout stuck findings
        //    into one finding carrying `codes: ["offline", "timeout"]`.
        let expect_ext = retry_expect_extern.unwrap_or(ext_name.as_str());
        if let (PendingTarget::Mutation(_), Some(el)) = (call.target, trigger_element) {
            let mut stuck_verified: Vec<(String, String)> = Vec::new();
            for (_, code_name, fail_step, settled) in &settled_failures {
                if let Some(hit) = self.probe_retry_stuck_candidate(
                    dispatched,
                    settled,
                    &before_ids,
                    &ext_name,
                    expect_ext,
                    call_checked_prefix,
                    el,
                    fail_step,
                    code_name,
                ) {
                    stuck_verified.push(hit);
                }
            }
            if !stuck_verified.is_empty() {
                self.record_stuck_finding(
                    call,
                    depth,
                    step_line,
                    &ext_name,
                    causal_steps,
                    el,
                    "transport",
                    stuck_verified,
                );
            }
        }

        // 4. Bounded enum outcomes (and bounded depth recursion + canceled recovery probe).
        let ret_ty = dispatched
            .record()
            .and_then(|rec| waiting_type(plan.tables(), rec, call.id))
            .map(|wt| match wt {
                WaitingTy::Send(ty) | WaitingTy::Read(ty) => ty,
            });
        if let Some(ty) = ret_ty {
            let remaining = self.options.max_branches.saturating_sub(self.explored_branches);
            let sample = self.story_answer_samples.get(&call.ext);
            let built_enums = build_enum_outcomes(
                plan,
                ty,
                self.options.max_enum_outcomes,
                remaining.saturating_add(1),
                sample,
            );
            if built_enums.enum_cap_truncated {
                self.mark_truncated("max_enum_outcomes");
            } else if built_enums.unrepresentable {
                self.mark_truncated("unrepresentable_return_shape");
            }
            for outcome in built_enums.outcomes {
                if !self.try_consume_branch() {
                    return;
                }
                let mut enum_branch = dispatched.clone();
                if enum_branch
                    .reply_raw(call.id, Reply::Value(outcome.fields.clone()))
                    .is_err()
                {
                    continue;
                }
                let answer_step = format!("{ext_name} answers {}", outcome.answer_line_args);
                if let Some(Ending::Fault(fault_code)) = enum_branch.ended() {
                    self.record_fault_finding(
                        call,
                        depth,
                        step_line,
                        &ext_name,
                        &outcome.summary,
                        call_trigger,
                        Vec::new(),
                        prefix_lines,
                        causal_steps,
                        answer_step,
                        fault_code,
                    );
                    continue;
                }

                // Probe retry recovery after canceled enum outcomes (e.g. `status="canceled"`).
                if outcome.is_canceled
                    && let (PendingTarget::Mutation(_), Some(el)) = (call.target, trigger_element)
                    && let Some(hit) = self.probe_retry_stuck_candidate(
                        dispatched,
                        &enum_branch,
                        &before_ids,
                        &ext_name,
                        expect_ext,
                        call_checked_prefix,
                        el,
                        &answer_step,
                        "canceled",
                    )
                {
                    self.record_stuck_finding(
                        call,
                        depth,
                        step_line,
                        &ext_name,
                        causal_steps,
                        el,
                        &format!("canceled:{}", outcome.summary),
                        vec![hit],
                    );
                }

                // Depth recursion into any new pending calls triggered by this outcome.
                self.explore_followup_calls(
                    &enum_branch,
                    &before_ids,
                    depth,
                    step_line,
                    prefix_lines,
                    call_checked_prefix,
                    causal_steps,
                    &answer_step,
                    CausalStep::ReplyFields(ext_name.clone(), outcome.fields),
                    trigger_element,
                    Some(expect_ext),
                );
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
    let source_lines: Vec<&str> = source.lines().collect();

    // Collect every extern explicitly answered or failed in this story, plus
    // representative sample field values and literals for mixed return shapes.
    let mut story_answered_externs = BTreeSet::new();
    let mut story_answer_samples: BTreeMap<ExternId, StoryAnswerSample> = BTreeMap::new();
    for step in &test.steps {
        match &step.act {
            Act::Reply { ext, reply } => {
                story_answered_externs.insert(*ext);
                if let ReplyParts::Fields(values) = reply
                    && !story_answer_samples.contains_key(ext)
                {
                    let start_idx = step.span.start.line.saturating_sub(1) as usize;
                    let end_idx = step.span.end.line.saturating_sub(1) as usize;
                    let span_text = source_lines
                        .get(start_idx..=end_idx.min(source_lines.len().saturating_sub(1)))
                        .map(|slice| {
                            slice
                                .iter()
                                .copied()
                                .filter(|line| !line.trim_start().starts_with("//"))
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default();
                    story_answer_samples.insert(
                        *ext,
                        StoryAnswerSample {
                            values: values.clone(),
                            field_literals: parse_answer_field_literals(&span_text),
                        },
                    );
                }
            }
            Act::Fail { ext, .. } => {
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
        story_answer_samples,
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
    let mut causal_steps: Vec<CausalStep> = Vec::new();

    for (step_idx, written) in test.steps.iter().enumerate() {
        let before_calls_len = driver.session.calls_made.len();
        if driver.run_step(test, step_idx).is_err() {
            // Only passing stories are explored (callers normally run tests first).
            return None;
        }
        if let Some(step) = causal_step_of(plan, step_idx, &written.act) {
            causal_steps.push(step);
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
                | Act::PressKey(_)
                | Act::Focus(_)
                | Act::Blur(_)
                | Act::TapTwice(_)
                | Act::Type { .. }
                | Act::Slide { .. }
                | Act::Select { .. }
                | Act::Swipe
                | Act::SwipeBack
                | Act::SwipeElement { .. }
                | Act::Flick { .. }
                | Act::Scroll { .. }
                | Act::ScrollTo { .. }
                | Act::Drag { .. }
                | Act::PullSheet { .. }
                | Act::Back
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
                &causal_steps,
                trigger_element,
                None,
                triggered_by_user,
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
    let repro_path = synthetic_repro_path(root);
    let base_files: Vec<(&str, &str)> = files
        .iter()
        .copied()
        .filter(|(path, _)| !path.ends_with(".test.pr"))
        .collect();
    explore_folder_with_replayer(built, files, filter, options, |repro_src| {
        let mut with_repro = base_files.clone();
        with_repro.push((repro_path.as_str(), repro_src));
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
                .find(|t| t.file == repro_path),
            Compiled::Refused(_) => None,
        }
    })
}

fn format_element_target(el: &Element) -> String {
    let mut out = primer_compile::words::quoted(&el.id)
        .unwrap_or_else(|| format!("\"{}\"", el.id));
    for scope in &el.scopes {
        let q = primer_compile::words::quoted(scope)
            .unwrap_or_else(|| format!("\"{scope}\""));
        out.push_str(" in ");
        out.push_str(&q);
    }
    if !el.keys.is_empty() {
        out.push_str(" key=");
        for (idx, key) in el.keys.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            out.push_str(&key.format_primer());
        }
    }
    out
}
