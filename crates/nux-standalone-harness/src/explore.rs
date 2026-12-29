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

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;

use nux_machine::{
    CallId, CommandValue, Ending, FaultCode, Key, Moment, QueryMask, Record, Reply, Step,
    TaskState, View, next_due, view_with_masked_queries,
};
use primer_compile::syntax::Span;
use primer_compile::{
    Act, CompiledTest, Element, Header, ReplyParts, TestKind, TestSettings, Typed, json_string,
};
use primer_folder::{Built, Compiled, Folder, compile};
use primer_plan::{
    ActionId, Code, DeriveId, Does, ExternId, Fill, Instr, Mode, MutationId, Number, Plan, ReadId,
    RowId, Schedule, Tables, TypeId, TypeKind, Value,
};

use crate::Engine;
use crate::runner::{
    LiveControlCandidate, NextTimes, ReadScreenState, RetriggerAction, StandaloneSession,
    StepDriver, WaitingTy, one_declaration, run_one, waiting_type,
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
    LateReplyDuplicateNavigation,
    LateReplyRouteHijack,
    LateReplyStaleWrite,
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
            ExploreCategory::LateReplyDuplicateNavigation => "late_reply_duplicate_navigation",
            ExploreCategory::LateReplyRouteHijack => "late_reply_route_hijack",
            ExploreCategory::LateReplyStaleWrite => "late_reply_stale_write",
            ExploreCategory::BlockingReadFailure => "blocking_read_failure",
            ExploreCategory::QuietBackgroundRead => "quiet_background_read",
        }
    }

    pub fn severity(self) -> ExploreSeverity {
        match self {
            ExploreCategory::FaultOnOutcome
            | ExploreCategory::SilentMutationFailure
            | ExploreCategory::DuplicateCallWhilePending
            | ExploreCategory::StuckAfterFailure
            | ExploreCategory::LateReplyDuplicateNavigation
            | ExploreCategory::LateReplyRouteHijack => ExploreSeverity::Error,
            ExploreCategory::LateReplyStaleWrite | ExploreCategory::BlockingReadFailure => {
                ExploreSeverity::Warning
            }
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
    LateReplyDuplicateNavigation {
        extern_name: String,
        target_kind: &'static str,
        target_name: String,
        interleaving: String,
        settlement: String,
    },
    LateReplyRouteHijack {
        extern_name: String,
        target_kind: &'static str,
        target_name: String,
        interleaving: String,
        settlement: String,
        destination_route: Option<String>,
    },
    LateReplyStaleWrite {
        extern_name: String,
        target_kind: &'static str,
        target_name: String,
        interleaving: String,
        settlement: String,
    },
}

impl ExploreFindingKind {
    pub fn tag(&self) -> &'static str {
        match self {
            ExploreFindingKind::SilentTransportFailure { .. } => "silent_transport_failure",
            ExploreFindingKind::DuplicateCallWhilePending { .. } => "duplicate_call_while_pending",
            ExploreFindingKind::StuckAfterFailure { .. } => "stuck_after_failure",
            ExploreFindingKind::FaultOnOutcome { .. } => "fault_on_outcome",
            ExploreFindingKind::LateReplyDuplicateNavigation { .. } => {
                "late_reply_duplicate_navigation"
            }
            ExploreFindingKind::LateReplyRouteHijack { .. } => "late_reply_route_hijack",
            ExploreFindingKind::LateReplyStaleWrite { .. } => "late_reply_stale_write",
        }
    }

    pub fn target_key(&self) -> String {
        match self {
            ExploreFindingKind::SilentTransportFailure { target_name, .. }
            | ExploreFindingKind::LateReplyDuplicateNavigation { target_name, .. }
            | ExploreFindingKind::LateReplyRouteHijack { target_name, .. }
            | ExploreFindingKind::LateReplyStaleWrite { target_name, .. } => target_name.clone(),
            ExploreFindingKind::DuplicateCallWhilePending {
                extern_name,
                control_id,
            }
            | ExploreFindingKind::StuckAfterFailure {
                extern_name,
                control_id,
                ..
            } => format!("{extern_name}:{control_id}"),
            ExploreFindingKind::FaultOnOutcome { extern_name, .. } => extern_name.clone(),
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
    pub entry_point: String,
    pub causal_path: String,
    pub severity: ExploreSeverity,
    pub category: ExploreCategory,
    pub trigger: ExploreTrigger,
    pub codes: Vec<String>,
    pub kind: ExploreFindingKind,
    pub summary: String,
    pub repro_test: String,
    pub repro_verified: bool,
}

/// An armed timed task observed during exploration that never fired within the
/// search budget (explicit coverage gap, never a behavioral defect).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExploreCoverageGap {
    pub test: String,
    pub file: String,
    pub line: u32,
    pub task: String,
    pub kind: String,
    pub due_ms: Option<i64>,
    pub reason: String,
}

/// Individual verified repro retained inside a causal finding group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExploreGroupedRepro {
    pub test: String,
    pub file: String,
    pub line: u32,
    pub repro_test: String,
    pub repro_verified: bool,
}

/// Causal group deduplicating repeated findings by
/// `(entry_point, target, failure_kind, causal_path)` while retaining every
/// individual verified minimal repro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExploreFindingGroup {
    pub entry_point: String,
    pub target: String,
    pub failure_kind: String,
    pub causal_path: String,
    pub severity: ExploreSeverity,
    pub category: ExploreCategory,
    pub count: usize,
    pub summary: String,
    pub finding_indices: Vec<usize>,
    pub repros: Vec<ExploreGroupedRepro>,
}

/// Exploration statistics and findings for a single passing `.test.pr` story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryExploreReport {
    pub test: String,
    pub file: String,
    pub explored_branches: usize,
    pub skipped_non_oldest: usize,
    pub logical_calls: usize,
    pub attempt_count: usize,
    pub truncated: bool,
    pub truncation_reason: Option<String>,
    pub findings: Vec<ExploreFinding>,
    pub coverage_gaps: Vec<ExploreCoverageGap>,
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
    pub total_logical_calls: usize,
    pub total_attempt_count: usize,
    pub any_truncated: bool,
    pub findings: Vec<ExploreFinding>,
    pub groups: Vec<ExploreFindingGroup>,
    pub coverage_gaps: Vec<ExploreCoverageGap>,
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

fn build_finding_groups(findings: &[ExploreFinding]) -> Vec<ExploreFindingGroup> {
    let mut index_by_key: BTreeMap<(String, String, String, String), usize> = BTreeMap::new();
    let mut groups: Vec<ExploreFindingGroup> = Vec::new();
    for (idx, finding) in findings.iter().enumerate() {
        let target = finding.kind.target_key();
        let failure_kind = finding.category.as_str().to_owned();
        let key = (
            finding.entry_point.clone(),
            target.clone(),
            failure_kind.clone(),
            finding.causal_path.clone(),
        );
        let repro = ExploreGroupedRepro {
            test: finding.test.clone(),
            file: finding.file.clone(),
            line: finding.line,
            repro_test: finding.repro_test.clone(),
            repro_verified: finding.repro_verified,
        };
        if let Some(&group_idx) = index_by_key.get(&key)
            && let Some(group) = groups.get_mut(group_idx)
        {
            group.severity = group.severity.max(finding.severity);
            group.count = group.count.saturating_add(1);
            group.finding_indices.push(idx);
            group.repros.push(repro);
        } else {
            let group_idx = groups.len();
            index_by_key.insert(key, group_idx);
            groups.push(ExploreFindingGroup {
                entry_point: finding.entry_point.clone(),
                target,
                failure_kind,
                causal_path: finding.causal_path.clone(),
                severity: finding.severity,
                category: finding.category,
                count: 1,
                summary: finding.summary.clone(),
                finding_indices: vec![idx],
                repros: vec![repro],
            });
        }
    }
    groups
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
        let fallback_groups;
        let groups: &[ExploreFindingGroup] = if self.groups.is_empty() && !self.findings.is_empty() {
            fallback_groups = build_finding_groups(&self.findings);
            &fallback_groups
        } else {
            &self.groups
        };
        for tier in [
            ExploreSeverity::Error,
            ExploreSeverity::Warning,
            ExploreSeverity::Info,
        ] {
            if tier < min_severity {
                continue;
            }
            for group in groups.iter().filter(|g| g.severity == tier) {
                let Some(primary) = group.repros.first() else {
                    continue;
                };
                if group.count > 1 {
                    let _ = writeln!(
                        out,
                        "\n  [{}:{}] {}:{} ({}; {} occurrences): {}",
                        group.severity.as_str(),
                        group.category.as_str(),
                        primary.file,
                        primary.line,
                        primary.test,
                        group.count,
                        group.summary
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "\n  [{}:{}] {}:{} ({}): {}",
                        group.severity.as_str(),
                        group.category.as_str(),
                        primary.file,
                        primary.line,
                        primary.test,
                        group.summary
                    );
                }
                for line in primary.repro_test.lines() {
                    let _ = writeln!(out, "    {line}");
                }
                if group.repros.len() > 1 {
                    let others: Vec<String> = group
                        .repros
                        .iter()
                        .skip(1)
                        .map(|r| format!("{}:{} ({})", r.file, r.line, r.test))
                        .collect();
                    let _ = writeln!(out, "    also reproduced in: {}", others.join(", "));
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
        if !self.coverage_gaps.is_empty() {
            let _ = writeln!(
                out,
                "\n  coverage gaps ({}):",
                pluralize(self.coverage_gaps.len(), "unfired armed task", "unfired armed tasks")
            );
            for gap in &self.coverage_gaps {
                let due = gap
                    .due_ms
                    .map_or_else(String::new, |ms| format!(" (due +{ms}ms)"));
                let _ = writeln!(
                    out,
                    "    {}:{} ({}): task `{}`{} — {}",
                    gap.file, gap.line, gap.test, gap.task, due, gap.reason
                );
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
                let gaps_json: Vec<String> = story
                    .coverage_gaps
                    .iter()
                    .map(coverage_gap_json)
                    .collect();
                format!(
                    "{{\"test\":{},\"file\":{},\"explored_branches\":{},\"skipped_non_oldest\":{},\"logical_calls\":{},\"attempt_count\":{},\"truncated\":{},\"truncation_reason\":{},\"counts\":{},\"coverage_gaps\":[{}],\"findings\":[{}]}}",
                    json_string(&story.test),
                    json_string(&story.file),
                    story.explored_branches,
                    story.skipped_non_oldest,
                    story.logical_calls,
                    story.attempt_count,
                    story.truncated,
                    reason,
                    story_counts.json_object(),
                    gaps_json.join(","),
                    findings_json.join(","),
                )
            })
            .collect();
        let all_findings_json: Vec<String> = self.findings.iter().map(finding_json).collect();
        let fallback_groups;
        let groups: &[ExploreFindingGroup] = if self.groups.is_empty() && !self.findings.is_empty() {
            fallback_groups = build_finding_groups(&self.findings);
            &fallback_groups
        } else {
            &self.groups
        };
        let groups_json: Vec<String> = groups.iter().map(group_json).collect();
        let all_gaps_json: Vec<String> = self
            .coverage_gaps
            .iter()
            .map(coverage_gap_json)
            .collect();
        format!(
            "{{\"explored_branches\":{},\"skipped_non_oldest\":{},\"logical_calls\":{},\"attempt_count\":{},\"truncated\":{},\"counts\":{},\"coverage_gaps\":[{}],\"groups\":[{}],\"stories\":[{}],\"findings\":[{}]}}",
            self.total_explored_branches,
            self.total_skipped_non_oldest,
            self.total_logical_calls,
            self.total_attempt_count,
            self.any_truncated,
            counts.json_object(),
            all_gaps_json.join(","),
            groups_json.join(","),
            stories_json.join(","),
            all_findings_json.join(","),
        )
    }
}

fn coverage_gap_json(gap: &ExploreCoverageGap) -> String {
    let due = gap
        .due_ms
        .map_or_else(|| "null".to_owned(), |ms| ms.to_string());
    format!(
        "{{\"test\":{},\"file\":{},\"line\":{},\"task\":{},\"kind\":{},\"due_ms\":{},\"reason\":{}}}",
        json_string(&gap.test),
        json_string(&gap.file),
        gap.line,
        json_string(&gap.task),
        json_string(&gap.kind),
        due,
        json_string(&gap.reason),
    )
}

fn group_json(group: &ExploreFindingGroup) -> String {
    let indices: Vec<String> = group
        .finding_indices
        .iter()
        .map(ToString::to_string)
        .collect();
    let repros: Vec<String> = group
        .repros
        .iter()
        .map(|r| {
            format!(
                "{{\"test\":{},\"file\":{},\"line\":{},\"repro_test\":{},\"repro_verified\":{}}}",
                json_string(&r.test),
                json_string(&r.file),
                r.line,
                json_string(&r.repro_test),
                r.repro_verified,
            )
        })
        .collect();
    format!(
        "{{\"entry_point\":{},\"target\":{},\"failure_kind\":{},\"causal_path\":{},\"severity\":{},\"category\":{},\"count\":{},\"summary\":{},\"finding_indices\":[{}],\"repros\":[{}]}}",
        json_string(&group.entry_point),
        json_string(&group.target),
        json_string(&group.failure_kind),
        json_string(&group.causal_path),
        json_string(group.severity.as_str()),
        json_string(group.category.as_str()),
        group.count,
        json_string(&group.summary),
        indices.join(","),
        repros.join(","),
    )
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
        ExploreFindingKind::LateReplyDuplicateNavigation {
            extern_name,
            target_kind,
            target_name,
            interleaving,
            settlement,
        } => format!(
            ",\"extern\":{},\"target_kind\":{},\"target\":{},\"interleaving\":{},\"settlement\":{}",
            json_string(extern_name),
            json_string(target_kind),
            json_string(target_name),
            json_string(interleaving),
            json_string(settlement),
        ),
        ExploreFindingKind::LateReplyRouteHijack {
            extern_name,
            target_kind,
            target_name,
            interleaving,
            settlement,
            destination_route,
        } => {
            let dest = destination_route
                .as_deref()
                .map_or_else(|| "null".to_owned(), json_string);
            format!(
                ",\"extern\":{},\"target_kind\":{},\"target\":{},\"interleaving\":{},\"settlement\":{},\"destination_route\":{}",
                json_string(extern_name),
                json_string(target_kind),
                json_string(target_name),
                json_string(interleaving),
                json_string(settlement),
                dest,
            )
        }
        ExploreFindingKind::LateReplyStaleWrite {
            extern_name,
            target_kind,
            target_name,
            interleaving,
            settlement,
        } => format!(
            ",\"extern\":{},\"target_kind\":{},\"target\":{},\"interleaving\":{},\"settlement\":{}",
            json_string(extern_name),
            json_string(target_kind),
            json_string(target_name),
            json_string(interleaving),
            json_string(settlement),
        ),
    };
    let codes_json: Vec<String> = finding.codes.iter().map(|c| json_string(c)).collect();
    format!(
        "{{\"severity\":{},\"category\":{},\"trigger\":{},\"entry_point\":{},\"causal_path\":{},\"codes\":[{}],\"kind\":{},\"test\":{},\"file\":{},\"line\":{},\"depth\":{},\"summary\":{},\"repro_test\":{},\"repro_verified\":{}{}}}",
        json_string(finding.severity.as_str()),
        json_string(finding.category.as_str()),
        json_string(finding.trigger.as_str()),
        json_string(&finding.entry_point),
        json_string(&finding.causal_path),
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
    let mut base_indent: Option<usize> = None;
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
            let leading = raw.len().saturating_sub(raw.trim_start_matches(' ').len());
            let base = *base_indent.get_or_insert(leading);
            let strip = leading.min(base);
            let kept = raw.get(strip..).unwrap_or(trimmed).trim_end();
            out.push(kept.to_owned());
        }
        if checkpoint_after_lines.contains(&line_no) {
            out.push(checkpoint_step.to_owned());
        }
    }
    out
}

fn extract_test_person_suffix(source: &str, test: &CompiledTest) -> String {
    let Some(idx) = test.span.start.line.checked_sub(1).map(|n| n as usize) else {
        return String::new();
    };
    let Some(line) = source.lines().nth(idx) else {
        return String::new();
    };
    let trimmed = line.trim();
    let Some(after_kw) = trimmed.strip_prefix("test") else {
        return String::new();
    };
    let after_kw = after_kw.trim_start();
    let Some(after_open) = after_kw.strip_prefix('"') else {
        return String::new();
    };
    let mut escaped = false;
    let mut close_pos = None;
    for (byte_idx, ch) in after_open.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            close_pos = Some(byte_idx);
            break;
        }
    }
    let Some(pos) = close_pos else {
        return String::new();
    };
    let rest = after_open
        .get(pos.saturating_add(1)..)
        .unwrap_or("")
        .trim();
    if rest.starts_with("as ") {
        format!(" {rest}")
    } else {
        String::new()
    }
}

fn extract_step_text(source_lines: &[&str], span: Span) -> String {
    let start_idx = span.start.line.saturating_sub(1) as usize;
    let end_idx = span.end.line.saturating_sub(1) as usize;
    let Some(last_valid) = source_lines.len().checked_sub(1) else {
        return String::new();
    };
    if start_idx > last_valid {
        return String::new();
    }
    let raw = source_lines
        .get(start_idx..=end_idx.min(last_valid))
        .map(|slice| {
            slice
                .iter()
                .copied()
                .filter(|line| !line.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let mut single_line = String::with_capacity(raw.len());
    let mut in_quote = false;
    let mut escaped = false;
    let mut prev_ws = false;
    for ch in raw.chars() {
        if in_quote {
            single_line.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
            }
        } else if ch == '"' {
            in_quote = true;
            prev_ws = false;
            single_line.push(ch);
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
    single_line.trim().to_owned()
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
    person_suffix: &str,
    prefix_lines: &[String],
    extra_lines: &[String],
) -> String {
    let safe_title = title.replace('\\', "\\\\").replace('"', "'");
    let mut out = String::new();
    for line in format_settings_lines(settings) {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "test \"{safe_title}\"{person_suffix}");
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
        TypeKind::TaggedEnum { .. } => {
            let first = t.variants_of(ty)?.first()?;
            let tag = t.string(first.name)?;
            let fields = t.variant_fields_range(first.fields)?;
            if fields.len() > *budget {
                return None;
            }
            let mut vals = Vec::with_capacity(fields.len().saturating_add(1));
            vals.push(Value::Text(tag.to_owned()));
            for field in fields {
                vals.push(default_value_for_type(
                    plan,
                    field.ty,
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
            | Act::ExpectStateIs { .. }
            | Act::ExpectSaved { .. }
            | Act::ExpectSavedIs { .. }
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

#[derive(Debug, Clone)]
struct ObservedStoryReply {
    reply: Reply,
    step_text: String,
    is_negative_outcome: bool,
}

#[derive(Debug, Clone)]
struct ArmedTaskObserved {
    task_name: String,
    first_line: u32,
    due_ms: Option<i64>,
    blocked_by_budget: bool,
}

struct StoryPrescan {
    story_answered_externs: BTreeSet<ExternId>,
    story_answer_samples: BTreeMap<ExternId, StoryAnswerSample>,
    call_replies: BTreeMap<u64, ObservedStoryReply>,
    extern_replies: BTreeMap<ExternId, Vec<ObservedStoryReply>>,
    observed_armed_tasks: BTreeMap<usize, ArmedTaskObserved>,
    fired_tasks: BTreeSet<usize>,
}

fn is_negative_reply_text(step_text: &str) -> bool {
    let lower = step_text.to_ascii_lowercase();
    lower.contains("=\"canceled\"")
        || lower.contains("=\"cancelled\"")
        || lower.contains("=\"failed\"")
        || lower.contains("=\"denied\"")
        || lower.contains("=\"unavailable\"")
}

fn observe_session_tasks(
    plan: &Plan,
    session: &StandaloneSession<'_>,
    line: u32,
    prev_fired: &[Option<Moment>],
    observed: &mut BTreeMap<usize, ArmedTaskObserved>,
    fired: &mut BTreeSet<usize>,
) {
    let Some(record) = session.record() else {
        return;
    };
    let t = plan.tables();
    let now = session.clock();
    for (idx, (row, task)) in t.tasks.iter().zip(record.tasks()).enumerate() {
        let prev = prev_fired.get(idx).copied().flatten();
        if task.fired.is_some() && (task.fired != prev || matches!(task.state, TaskState::Spent)) {
            fired.insert(idx);
        }
        if matches!(
            row.schedule,
            Schedule::After(_) | Schedule::AfterMoment(_) | Schedule::Every(_)
        ) && let TaskState::Armed { at, due } = task.state
        {
            let due_at = next_due(row, at, due, task.fired);
            let due_ms = due_at.map(|m| m.0.saturating_sub(now.0).max(0));
            if due_at.is_none_or(|m| m > now) {
                let task_name = t.string(row.name).unwrap_or("?").to_owned();
                observed.entry(idx).or_insert(ArmedTaskObserved {
                    task_name,
                    first_line: line,
                    due_ms,
                    blocked_by_budget: false,
                });
            }
        }
    }
}

fn snapshot_task_fired(session: &StandaloneSession<'_>) -> Vec<Option<Moment>> {
    session
        .record()
        .map(|r| r.tasks().iter().map(|t| t.fired).collect())
        .unwrap_or_default()
}

fn newly_armed_timed_task(
    plan: &Plan,
    before: &StandaloneSession<'_>,
    after: &StandaloneSession<'_>,
) -> bool {
    let (Some(b), Some(a)) = (before.record(), after.record()) else {
        return false;
    };
    let t = plan.tables();
    t.tasks
        .iter()
        .zip(b.tasks().iter().zip(a.tasks().iter()))
        .any(|(row, (bt, at))| {
            matches!(
                row.schedule,
                Schedule::After(_) | Schedule::AfterMoment(_) | Schedule::Every(_)
            ) && !matches!(bt.state, TaskState::Armed { .. })
                && matches!(at.state, TaskState::Armed { .. })
        })
}

fn prescan_story(
    built: &Built,
    test: &CompiledTest,
    source_lines: &[&str],
) -> Option<StoryPrescan> {
    let plan = built.loaded_plan();
    let mut driver = StepDriver::start(plan, &built.names, test).ok()?;

    let mut story_answered_externs = BTreeSet::new();
    let mut story_answer_samples: BTreeMap<ExternId, StoryAnswerSample> = BTreeMap::new();
    let mut call_replies: BTreeMap<u64, ObservedStoryReply> = BTreeMap::new();
    let mut extern_replies: BTreeMap<ExternId, Vec<ObservedStoryReply>> = BTreeMap::new();
    let mut observed_armed_tasks: BTreeMap<usize, ArmedTaskObserved> = BTreeMap::new();
    let mut fired_tasks: BTreeSet<usize> = BTreeSet::new();

    let empty_fired: Vec<Option<Moment>> = Vec::new();
    observe_session_tasks(
        plan,
        &driver.session,
        test.span.start.line,
        &empty_fired,
        &mut observed_armed_tasks,
        &mut fired_tasks,
    );

    for (step_idx, written) in test.steps.iter().enumerate() {
        let prev_fired = snapshot_task_fired(&driver.session);

        let pending_reply_info = if let Act::Reply { ext, reply } = &written.act {
            story_answered_externs.insert(*ext);
            let step_text = extract_step_text(source_lines, written.span);
            if let ReplyParts::Fields(values) = reply
                && !story_answer_samples.contains_key(ext)
            {
                let start_idx = written.span.start.line.saturating_sub(1) as usize;
                let end_idx = written.span.end.line.saturating_sub(1) as usize;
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
            let target_call = driver.session.oldest_out(*ext);
            let resolved = driver.session.resolve_reply(*ext, reply);
            Some((*ext, target_call, resolved, step_text))
        } else {
            if let Act::Fail { ext, .. } = &written.act {
                story_answered_externs.insert(*ext);
            }
            None
        };

        if driver.run_step(test, step_idx).is_err() {
            return None;
        }

        if let Some((ext, target_call, Some(resolved_reply), step_text)) = pending_reply_info
            && !step_text.is_empty()
        {
            let obs = ObservedStoryReply {
                reply: resolved_reply,
                is_negative_outcome: is_negative_reply_text(&step_text),
                step_text,
            };
            if let Some(call_id) = target_call {
                call_replies.entry(call_id.counter).or_insert_with(|| obs.clone());
            }
            let list = extern_replies.entry(ext).or_default();
            if !list.iter().any(|existing| existing.step_text == obs.step_text) {
                list.push(obs);
            }
        }

        observe_session_tasks(
            plan,
            &driver.session,
            written.span.start.line,
            &prev_fired,
            &mut observed_armed_tasks,
            &mut fired_tasks,
        );
    }

    Some(StoryPrescan {
        story_answered_externs,
        story_answer_samples,
        call_replies,
        extern_replies,
        observed_armed_tasks,
        fired_tasks,
    })
}

fn call_is_live_in_record(session: &StandaloneSession<'_>, call: PendingCall) -> bool {
    let Some(record) = session.record() else {
        return false;
    };
    match call.target {
        PendingTarget::Mutation(mid) => record
            .mutations()
            .get(mid.index())
            .is_some_and(|m| m.out.iter().any(|out| out.id == call.id)),
        PendingTarget::Read(rid) => record
            .reads()
            .get(rid.index())
            .is_some_and(|r| r.out == Some(call.id)),
    }
}

fn split_identifier_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in raw.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(cur.to_ascii_lowercase());
                cur.clear();
            }
        } else if ch.is_ascii_uppercase() && !cur.is_empty() {
            tokens.push(cur.to_ascii_lowercase());
            cur.clear();
            cur.push(ch);
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur.to_ascii_lowercase());
    }
    tokens
}

fn is_dismiss_control(id: &str, label: Option<&str>) -> bool {
    const DISMISS_TOKENS: &[&str] = &[
        "close", "dismiss", "back", "previous", "prev", "return", "cancel", "leave", "exit",
        "skip", "decline", "deny",
    ];
    let id_match = split_identifier_tokens(id)
        .iter()
        .any(|tok| DISMISS_TOKENS.contains(&tok.as_str()));
    if id_match {
        return true;
    }
    label.is_some_and(|lbl| {
        split_identifier_tokens(lbl)
            .iter()
            .any(|tok| DISMISS_TOKENS.contains(&tok.as_str()))
    })
}

fn is_tooltip_control(id: &str, label: Option<&str>) -> bool {
    const TOOLTIP_TOKENS: &[&str] = &["tip", "tooltip", "toast", "banner", "hint", "badge"];
    split_identifier_tokens(id)
        .iter()
        .any(|tok| TOOLTIP_TOKENS.contains(&tok.as_str()))
        || label.is_some_and(|lbl| {
            split_identifier_tokens(lbl)
                .iter()
                .any(|tok| TOOLTIP_TOKENS.contains(&tok.as_str()))
        })
}

fn value_contains_text(values: &[Value], needle: &str) -> bool {
    fn visit(val: &Value, needle: &str, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        match val {
            Value::Text(s) => s == needle,
            Value::Some(inner) => visit(inner, needle, depth.saturating_add(1)),
            Value::List(items) | Value::Record(items) => items
                .iter()
                .any(|item| visit(item, needle, depth.saturating_add(1))),
            _ => false,
        }
    }
    !needle.is_empty() && values.iter().any(|v| visit(v, needle, 0))
}

fn synthesize_alt_text(prior: &str, maxlength: Option<u32>) -> String {
    let max_chars = maxlength.map(|m| m as usize);
    let candidate = format!("{prior}2");
    if max_chars.is_none_or(|cap| candidate.chars().count() <= cap) {
        return candidate;
    }
    let mut chars: Vec<char> = prior.chars().collect();
    if let Some(last) = chars.last_mut() {
        *last = if *last == 'z' || *last == 'Z' { 'a' } else { 'z' };
        let replaced: String = chars.into_iter().collect();
        if replaced != prior {
            return replaced;
        }
    }
    if prior == "x" {
        "y".to_owned()
    } else {
        "x".to_owned()
    }
}

fn format_clock_delta(delta_ms: i64) -> Option<(i64, String)> {
    if delta_ms <= 0 {
        return None;
    }
    let units: &[(i64, &str)] = &[
        (86_400_000, "d"),
        (3_600_000, "h"),
        (60_000, "m"),
        (1_000, "s"),
        (1, "ms"),
    ];
    for &(unit_ms, suffix) in units {
        if delta_ms.checked_rem(unit_ms) == Some(0)
            && let Some(count) = delta_ms.checked_div(unit_ms)
            && let Ok(count_u32) = u32::try_from(count)
            && count_u32 > 0
        {
            return Some((delta_ms, format!("{count_u32}{suffix}")));
        }
    }
    let secs = delta_ms.saturating_add(999).checked_div(1_000)?;
    let secs_u32 = u32::try_from(secs).ok()?;
    let rounded_ms = i64::from(secs_u32).checked_mul(1_000)?;
    Some((rounded_ms, format!("{secs_u32}s")))
}

fn collect_code_root_slots(t: &Tables, root_code: Code, out: &mut BTreeSet<usize>) {
    let mut worklist: Vec<Code> = vec![root_code];
    let mut seen_derives: BTreeSet<usize> = BTreeSet::new();
    let mut seen_reads: BTreeSet<usize> = BTreeSet::new();
    while let Some(code) = worklist.pop() {
        let Some(body) = t.body(code) else {
            continue;
        };
        for instr in body {
            match instr {
                Instr::Slot(s) => {
                    out.insert(s.index());
                }
                Instr::Derive(d) => {
                    if seen_derives.insert(d.index())
                        && let Some(row) = t.derives.get(d.index())
                    {
                        worklist.push(row.body);
                    }
                }
                Instr::ReadValue(r)
                | Instr::ReadPending(r)
                | Instr::ReadFailed(r)
                | Instr::ReadFailure { read: r, .. }
                | Instr::ReadCurrent(r) => {
                    if seen_reads.insert(r.index())
                        && let Some(row) = t.reads.get(r.index())
                    {
                        if let Some(when) = row.when {
                            worklist.push(when);
                        }
                        worklist.push(row.arguments);
                    }
                }
                _ => {}
            }
        }
    }
}

fn collect_derive_root_slots(t: &Tables, derive_id: DeriveId, out: &mut BTreeSet<usize>) {
    if let Some(row) = t.derives.get(derive_id.index()) {
        collect_code_root_slots(t, row.body, out);
    }
}

fn collect_read_root_slots(t: &Tables, read_id: ReadId, out: &mut BTreeSet<usize>) {
    if let Some(row) = t.reads.get(read_id.index()) {
        if let Some(when) = row.when {
            collect_code_root_slots(t, when, out);
        }
        collect_code_root_slots(t, row.arguments, out);
    }
}

fn derive_depends_on_pending(t: &Tables, derive_idx: usize, target: PendingTarget) -> bool {
    let mut worklist: Vec<usize> = vec![derive_idx];
    let mut seen: BTreeSet<usize> = BTreeSet::new();
    while let Some(idx) = worklist.pop() {
        if !seen.insert(idx) {
            continue;
        }
        let Some(row) = t.derives.get(idx) else {
            continue;
        };
        let Some(body) = t.body(row.body) else {
            continue;
        };
        for instr in body {
            match (instr, target) {
                (Instr::MutationPending(m), PendingTarget::Mutation(mid)) if *m == mid => {
                    return true;
                }
                (Instr::ReadPending(r), PendingTarget::Read(rid)) if *r == rid => {
                    return true;
                }
                (Instr::Derive(d), _) => worklist.push(d.index()),
                _ => {}
            }
        }
    }
    false
}

#[derive(Clone, Default)]
struct DepSet {
    slots: BTreeSet<usize>,
    params: BTreeSet<u16>,
    locals_read: BTreeSet<u16>,
}

impl DepSet {
    fn union_with(&mut self, other: &DepSet) {
        self.slots.extend(&other.slots);
        self.params.extend(&other.params);
        self.locals_read.extend(&other.locals_read);
    }
}

#[derive(Clone)]
struct AbsState {
    stack: Vec<DepSet>,
    locals: Vec<DepSet>,
    /// Value-producing conditional guards `(join_pc, base_stack_len, cond_dep)`.
    /// Applied only at `join_pc` when `stack.len() > base_stack_len` (i.e., an
    /// expression such as `cond ? a : b`, `a and b`, `a or b`, or `opt ?? b`),
    /// keeping statement-level dispatch guards (`if cond { send ... }`) separate
    /// from argument value dependencies.
    expr_guards: Vec<(usize, usize, DepSet)>,
}

impl AbsState {
    fn add_expr_guard(&mut self, join_pc: usize, base_stack_len: usize, dep: DepSet) {
        if let Some((_, _, existing)) = self
            .expr_guards
            .iter_mut()
            .find(|(j, b, _)| *j == join_pc && *b == base_stack_len)
        {
            existing.union_with(&dep);
        } else {
            self.expr_guards.push((join_pc, base_stack_len, dep));
        }
    }

    fn apply_joined_expr_guards(&mut self, pc: usize) {
        let mut keep = Vec::with_capacity(self.expr_guards.len());
        for (join_pc, base_len, dep) in core::mem::take(&mut self.expr_guards) {
            if join_pc == pc {
                if let Some(produced) = self.stack.get_mut(base_len..) {
                    for slot in produced {
                        slot.union_with(&dep);
                    }
                }
            } else if join_pc > pc {
                keep.push((join_pc, base_len, dep));
            }
        }
        self.expr_guards = keep;
    }
}

fn merge_abs_state(states: &mut [Option<AbsState>], target: usize, incoming: AbsState) {
    let Some(slot) = states.get_mut(target) else {
        return;
    };
    match slot {
        None => *slot = Some(incoming),
        Some(existing) => {
            for (dst, src) in existing.stack.iter_mut().zip(&incoming.stack) {
                dst.union_with(src);
            }
            for (dst, src) in existing.locals.iter_mut().zip(&incoming.locals) {
                dst.union_with(src);
            }
            for (join_pc, base_len, dep) in incoming.expr_guards {
                existing.add_expr_guard(join_pc, base_len, dep);
            }
        }
    }
}

fn collect_component_props_for_action_prop(
    t: &Tables,
    component: primer_plan::ComponentId,
    action_prop_pos: u16,
    out_value_props: &mut BTreeSet<u16>,
) {
    let Some(comp) = t.components.get(component.index()) else {
        return;
    };
    let mut comp_actions_calling: BTreeSet<u16> = BTreeSet::new();
    let ca_start = comp.actions.start;
    let ca_end = comp.actions.end().unwrap_or(ca_start);
    for (pos, raw_id) in (ca_start..ca_end).enumerate() {
        let Ok(ca_pos) = u16::try_from(pos) else {
            break;
        };
        let Some(ca_idx) = usize::try_from(raw_id).ok() else {
            continue;
        };
        let Some(ca_row) = t.component_actions.get(ca_idx) else {
            continue;
        };
        let Some(body) = t.body(ca_row.body) else {
            continue;
        };
        if body
            .iter()
            .any(|instr| matches!(instr, Instr::CallProp(p) if *p == action_prop_pos))
        {
            comp_actions_calling.insert(ca_pos);
            for instr in body {
                if let Instr::Prop(vp) = instr {
                    out_value_props.insert(*vp);
                }
            }
        }
    }
    for handler in &t.handlers {
        if handler.component != component {
            continue;
        }
        let matches = match handler.does {
            Does::Prop(p) => p == action_prop_pos,
            Does::Action(ca) => comp_actions_calling.contains(&ca),
        };
        if !matches {
            continue;
        }
        for arg_id in handler.arguments.iter() {
            if let Some(arg_row) = t.arguments.get(arg_id.index())
                && let Some(body) = t.body(arg_row.body)
            {
                for instr in body {
                    if let Instr::Prop(vp) = instr {
                        out_value_props.insert(*vp);
                    }
                }
            }
        }
    }
}

/// Resolves the exact root `ActionId`(s) that executed during `pre_dispatch ->
/// dispatched` for `act` and contain `Instr::SendInto` targeting `(target, ext)`.
fn origin_actions_for_step(
    plan: &Plan,
    pre_dispatch: &StandaloneSession<'_>,
    dispatched: &StandaloneSession<'_>,
    act: &Act,
    target: PendingTarget,
    ext: ExternId,
) -> BTreeSet<ActionId> {
    let t = plan.tables();
    let mut actions: BTreeSet<ActionId> = BTreeSet::new();

    // 1. Entry action when this step started the record (`entry: None -> Some`).
    if pre_dispatch.record().and_then(Record::entry).is_none()
        && let Some(entry_id) = dispatched.record().and_then(Record::entry)
        && let Some(entry_row) = t.entries.get(entry_id.index())
    {
        actions.insert(entry_row.action);
        if let Some(else_act) = entry_row.else_ {
            actions.insert(else_act);
        }
    }

    // 2. Tasks whose `fired` timestamp changed during this step.
    if let Some(r_after) = dispatched.record() {
        let before_tasks = pre_dispatch.record().map(Record::tasks);
        for (idx, after_task) in r_after.tasks().iter().enumerate() {
            let prev_fired = before_tasks.and_then(|ts| ts.get(idx)).and_then(|tk| tk.fired);
            if after_task.fired.is_some()
                && after_task.fired != prev_fired
                && let Some(task_row) = t.tasks.get(idx)
            {
                actions.insert(task_row.action);
                if let Some(else_act) = task_row.else_ {
                    actions.insert(else_act);
                }
            }
        }
    }

    // 3. Direct scene/gesture/key interactions on `pre_dispatch`.
    for aid in pre_dispatch.step_root_actions(act) {
        actions.insert(aid);
    }

    // 4. Mutation `then`/`else`, `Navigate`, `Back`/`Swipe` close actions.
    match act {
        Act::Reply { ext, .. } => {
            if let Some(r_pre) = pre_dispatch.record() {
                for (mid_idx, mrec) in r_pre.mutations().iter().enumerate() {
                    if mrec.out.iter().any(|o| one_declaration(plan, o.ext, *ext))
                        && let Some(mrow) = t.mutations.get(mid_idx)
                        && let Some(then_act) = mrow.then
                    {
                        actions.insert(then_act);
                    }
                }
            }
        }
        Act::Fail { ext, .. } => {
            if let Some(r_pre) = pre_dispatch.record() {
                for (mid_idx, mrec) in r_pre.mutations().iter().enumerate() {
                    if mrec.out.iter().any(|o| one_declaration(plan, o.ext, *ext))
                        && let Some(mrow) = t.mutations.get(mid_idx)
                        && let Some(else_act) = mrow.else_action
                    {
                        actions.insert(else_act);
                    }
                }
            }
        }
        Act::Navigate { .. } => {
            if let Some(entry_id) = t.router.and_then(|r| r.navigate)
                && let Some(entry_row) = t.entries.get(entry_id.index())
            {
                actions.insert(entry_row.action);
            }
        }
        Act::Back | Act::Swipe | Act::SwipeBack => {
            if let Some(r_pre) = pre_dispatch.record() {
                for on in r_pre.stack() {
                    if let nux_machine::Shown::Route(route_id) = on.shown
                        && let Some(route_row) = t.routes.get(route_id.index())
                        && let Some(close_act) = route_row.close
                    {
                        actions.insert(close_act);
                    }
                }
            }
        }
        _ => {}
    }

    // 5. Owed entry/task actions settled during this step (e.g. `app opens`).
    if let (Some(r_pre), Some(r_after)) = (pre_dispatch.record(), dispatched.record()) {
        let pre_owed = r_pre.owed();
        let after_owed = r_after.owed();
        if let Some(ref owed_entry) = pre_owed.entry
            && after_owed.entry.is_none()
            && let Some((act_id, else_id)) = owed_entry.rows(t, r_pre.entry())
        {
            actions.insert(act_id);
            if let Some(e) = else_id {
                actions.insert(e);
            }
        }
        for owed_task in &pre_owed.tasks {
            if !after_owed.tasks.iter().any(|t2| t2.task == owed_task.task)
                && let Some((act_id, else_id)) = owed_task.rows(t)
            {
                actions.insert(act_id);
                if let Some(e) = else_id {
                    actions.insert(e);
                }
            }
        }
    }

    // 6. Newly settled `presentationend=` actions on stack routes.
    if let Some(r_after) = dispatched.record() {
        for on in r_after.stack() {
            if let nux_machine::Shown::Entry(sr_id) = on.shown
                && pre_dispatch
                    .record()
                    .is_none_or(|r_pre| !r_pre.is_presentation_settled(on.instance))
                && r_after.is_presentation_settled(on.instance)
                && let Some(sr) = t.stack_routes.get(sr_id.index())
                && let Some(end_act) = sr.presentationend
            {
                actions.insert(end_act);
            }
        }
    }

    if let PendingTarget::Mutation(mid) = target {
        actions.retain(|aid| {
            t.actions
                .get(aid.index())
                .and_then(|row| t.body(row.body))
                .is_some_and(|body| {
                    body.iter().any(|instr| {
                        matches!(
                            instr,
                            Instr::SendInto { ext: e, mutation: m }
                                if *m == mid && one_declaration(plan, *e, ext)
                        )
                    })
                })
        });
    }
    actions
}

/// Statically collects the exact root `SlotId` indices whose values flow into
/// the argument record of `Instr::SendInto { ext, mutation }` for `(mid, ext)`
/// restricted strictly to `origin_actions` (the actual dispatch site(s)),
/// excluding statement-level dispatch guards (`if cond { send ... }`).
fn mutation_arg_root_slots(
    plan: &Plan,
    origin_actions: &BTreeSet<ActionId>,
    mid: MutationId,
    ext: ExternId,
) -> BTreeSet<usize> {
    let t = plan.tables();
    let mut result_slots: BTreeSet<usize> = BTreeSet::new();
    let mut actions_with_params: Vec<ActionId> = Vec::new();

    for &action_id in origin_actions {
        let Some(action_row) = t.actions.get(action_id.index()) else {
            continue;
        };
        let Some(body) = t.body(action_row.body) else {
            continue;
        };
        let targets_mutation = body.iter().any(|instr| {
            matches!(
                instr,
                Instr::SendInto { ext: e, mutation: m }
                    if *m == mid && one_declaration(plan, *e, ext)
            )
        });
        if !targets_mutation {
            continue;
        }

        let mut states: Vec<Option<AbsState>> = vec![None; body.len()];
        if let Some(first) = states.first_mut() {
            *first = Some(AbsState {
                stack: Vec::new(),
                locals: vec![DepSet::default(); usize::from(action_row.body.locals)],
                expr_guards: Vec::new(),
            });
        }
        let mut slot_param_aliases: BTreeMap<usize, BTreeSet<u16>> = BTreeMap::new();
        let mut slot_local_aliases: BTreeMap<usize, BTreeSet<u16>> = BTreeMap::new();
        let mut send_params: BTreeSet<u16> = BTreeSet::new();
        let mut send_locals: BTreeSet<u16> = BTreeSet::new();

        for pc in 0..body.len() {
            let Some(mut st) = states.get_mut(pc).and_then(Option::take) else {
                continue;
            };
            st.apply_joined_expr_guards(pc);
            let Some(&instr) = body.get(pc) else {
                continue;
            };
            let next_pc = pc.saturating_add(1);

            match instr {
                Instr::Slot(s) => {
                    let mut dep = DepSet::default();
                    dep.slots.insert(s.index());
                    st.stack.push(dep);
                    merge_abs_state(&mut states, next_pc, st);
                }
                Instr::Derive(d) => {
                    let mut dep = DepSet::default();
                    collect_derive_root_slots(t, d, &mut dep.slots);
                    st.stack.push(dep);
                    merge_abs_state(&mut states, next_pc, st);
                }
                Instr::ReadValue(r)
                | Instr::ReadPending(r)
                | Instr::ReadFailed(r)
                | Instr::ReadFailure { read: r, .. }
                | Instr::ReadCurrent(r) => {
                    let mut dep = DepSet::default();
                    collect_read_root_slots(t, r, &mut dep.slots);
                    st.stack.push(dep);
                    merge_abs_state(&mut states, next_pc, st);
                }
                Instr::Param(p) => {
                    let mut dep = DepSet::default();
                    dep.params.insert(p);
                    st.stack.push(dep);
                    merge_abs_state(&mut states, next_pc, st);
                }
                Instr::Local(l) => {
                    let mut dep = st
                        .locals
                        .get(usize::from(l))
                        .cloned()
                        .unwrap_or_default();
                    dep.locals_read.insert(l);
                    st.stack.push(dep);
                    merge_abs_state(&mut states, next_pc, st);
                }
                Instr::SetLocal(l) => {
                    let val = st.stack.pop().unwrap_or_default();
                    if let Some(slot) = st.locals.get_mut(usize::from(l)) {
                        *slot = val;
                    }
                    merge_abs_state(&mut states, next_pc, st);
                }
                Instr::StoreSlot(s) => {
                    let val = st.stack.pop().unwrap_or_default();
                    if !val.params.is_empty() {
                        slot_param_aliases
                            .entry(s.index())
                            .or_default()
                            .extend(&val.params);
                    }
                    if !val.locals_read.is_empty() {
                        slot_local_aliases
                            .entry(s.index())
                            .or_default()
                            .extend(&val.locals_read);
                    }
                    merge_abs_state(&mut states, next_pc, st);
                }
                Instr::SendInto { ext: e, mutation: m } => {
                    let arg_dep = st.stack.pop().unwrap_or_default();
                    if m == mid && one_declaration(plan, e, ext) {
                        result_slots.extend(&arg_dep.slots);
                        send_params.extend(&arg_dep.params);
                        send_locals.extend(&arg_dep.locals_read);
                    }
                    merge_abs_state(&mut states, next_pc, st);
                }
                Instr::Jump(target) => {
                    merge_abs_state(&mut states, target as usize, st);
                }
                Instr::JumpIfFalse(target) => {
                    let cond = st.stack.pop().unwrap_or_default();
                    let base_len = st.stack.len();
                    let target_pc = target as usize;
                    let else_join = target_pc
                        .checked_sub(1)
                        .and_then(|prev| body.get(prev))
                        .and_then(|prev_instr| match prev_instr {
                            Instr::Jump(join) => Some(*join as usize),
                            _ => None,
                        });
                    let mut jump_st = st.clone();
                    if let Some(join_pc) = else_join {
                        st.add_expr_guard(join_pc, base_len, cond.clone());
                        jump_st.add_expr_guard(join_pc, base_len, cond);
                    }
                    merge_abs_state(&mut states, next_pc, st);
                    merge_abs_state(&mut states, target_pc, jump_st);
                }
                Instr::JumpIfNone(target) => {
                    let opt = st.stack.pop().unwrap_or_default();
                    let base_len = st.stack.len();
                    let target_pc = target as usize;
                    let else_join = target_pc
                        .checked_sub(1)
                        .and_then(|prev| body.get(prev))
                        .and_then(|prev_instr| match prev_instr {
                            Instr::Jump(join) => Some(*join as usize),
                            _ => None,
                        });
                    let mut jump_st = st.clone();
                    if let Some(join_pc) = else_join {
                        st.add_expr_guard(join_pc, base_len, opt.clone());
                        jump_st.add_expr_guard(join_pc, base_len, opt.clone());
                    }
                    st.stack.push(opt);
                    merge_abs_state(&mut states, next_pc, st);
                    merge_abs_state(&mut states, target_pc, jump_st);
                }
                Instr::Map { item, len } | Instr::Filter { item, len } => {
                    let mut combined = st.stack.pop().unwrap_or_default();
                    let region_end = next_pc.saturating_add(len as usize).min(body.len());
                    if let Some(region_slice) = body.get(next_pc..region_end) {
                        for r_instr in region_slice {
                            match r_instr {
                                Instr::Slot(s) => {
                                    combined.slots.insert(s.index());
                                }
                                Instr::Derive(d) => {
                                    collect_derive_root_slots(t, *d, &mut combined.slots);
                                }
                                Instr::ReadValue(r)
                                | Instr::ReadPending(r)
                                | Instr::ReadFailed(r)
                                | Instr::ReadFailure { read: r, .. }
                                | Instr::ReadCurrent(r) => {
                                    collect_read_root_slots(t, *r, &mut combined.slots);
                                }
                                Instr::Param(p) => {
                                    combined.params.insert(*p);
                                }
                                Instr::Local(l) if *l != item => {
                                    if let Some(ld) = st.locals.get(usize::from(*l)) {
                                        combined.union_with(ld);
                                    }
                                    combined.locals_read.insert(*l);
                                }
                                _ => {}
                            }
                        }
                    }
                    st.stack.push(combined);
                    merge_abs_state(&mut states, region_end, st);
                }
                Instr::Return => {
                    let _ = st.stack.pop();
                }
                other => {
                    let Some((pops, pushes)) = other.stack_effect() else {
                        continue;
                    };
                    let mut combined = DepSet::default();
                    for _ in 0..pops {
                        if let Some(popped) = st.stack.pop() {
                            combined.union_with(&popped);
                        }
                    }
                    for _ in 0..pushes {
                        st.stack.push(combined.clone());
                    }
                    merge_abs_state(&mut states, next_pc, st);
                }
            }
        }

        for (slot_idx, params) in &slot_param_aliases {
            if params.iter().any(|p| send_params.contains(p)) {
                result_slots.insert(*slot_idx);
            }
        }
        for (slot_idx, locals) in &slot_local_aliases {
            if locals.iter().any(|l| send_locals.contains(l)) {
                result_slots.insert(*slot_idx);
            }
        }
        if !send_params.is_empty() {
            actions_with_params.push(action_id);
        }
    }

    // If a sending action takes parameters supplied by a component handler or
    // component action via route value props, include the root slots those
    // route value props read.
    if !actions_with_params.is_empty() {
        let mut inspect_route_fills = |component: primer_plan::ComponentId, fills: &[Fill]| {
            let mut value_props: BTreeSet<u16> = BTreeSet::new();
            for (pos, fill) in fills.iter().enumerate() {
                if let Fill::Action { action, .. } = fill
                    && actions_with_params.contains(action)
                    && let Ok(prop_pos) = u16::try_from(pos)
                {
                    collect_component_props_for_action_prop(
                        t,
                        component,
                        prop_pos,
                        &mut value_props,
                    );
                }
            }
            for vp in value_props {
                if let Some(Fill::Value(code)) = fills.get(usize::from(vp)) {
                    collect_code_root_slots(t, *code, &mut result_slots);
                }
            }
        };
        for route in &t.routes {
            let fills: Vec<Fill> = route
                .props
                .iter()
                .filter_map(|id| t.route_props.get(id.index()).map(|r| r.fill))
                .collect();
            inspect_route_fills(route.component, &fills);
        }
        for route in &t.stack_routes {
            let fills: Vec<Fill> = route
                .props
                .iter()
                .filter_map(|id| t.stack_props.get(id.index()).map(|r| r.fill))
                .collect();
            inspect_route_fills(route.component, &fills);
        }
    }

    if let Some(router_slot) = t.router.map(|r| r.slot.index()) {
        result_slots.remove(&router_slot);
    }
    result_slots
}

fn root_slots_differ(
    a: &StandaloneSession<'_>,
    b: &StandaloneSession<'_>,
    slot_indices: &BTreeSet<usize>,
) -> bool {
    let (Some(ra), Some(rb)) = (a.record(), b.record()) else {
        return false;
    };
    let sa = ra.state().slots();
    let sb = rb.state().slots();
    slot_indices
        .iter()
        .any(|idx| sa.get(*idx) != sb.get(*idx))
}

fn idle_record_for_derives(
    plan: &Plan,
    session: &StandaloneSession<'_>,
    target: PendingTarget,
    busy_lock_indices: &[usize],
) -> Option<Record> {
    let record = session.record()?;
    if record.entry().is_none() || record.ended().is_some() {
        return None;
    }
    let mut saved = record.save();
    if saved.now.is_some_and(|n| n < session.clock()) {
        saved.now = Some(session.clock());
    }
    match target {
        PendingTarget::Mutation(mid) => {
            if let Some(mrec) = saved.mutations.get_mut(mid.index()) {
                mrec.out.clear();
                mrec.waiting.clear();
            }
        }
        PendingTarget::Read(rid) => {
            if let Some(rrec) = saved.reads.get_mut(rid.index()) {
                rrec.out = None;
            }
        }
    }
    for &idx in busy_lock_indices {
        if let Some(slot) = saved.slots.get_mut(idx) {
            *slot = Value::Bool(false);
        }
    }
    if let Ok(loaded) = Record::load(plan, saved.clone()) {
        return Some(loaded);
    }
    let t = plan.tables();
    if let Some(now) = saved.now {
        for (idx, (row, stamp)) in t.derives.iter().zip(saved.stamps.iter_mut()).enumerate() {
            if row.fact && stamp.is_none() && derive_depends_on_pending(t, idx, target) {
                *stamp = Some(now);
            }
        }
    }
    Record::load(plan, saved).ok()
}

struct StaleWriteAnalysis {
    mutated: bool,
    elevated_error: bool,
    expect_candidates: Vec<String>,
}

fn analyze_stale_write(
    pre_dispatch: &StandaloneSession<'_>,
    dispatched: &StandaloneSession<'_>,
    after_interleave: &StandaloneSession<'_>,
    after_reply: &StandaloneSession<'_>,
    target: PendingTarget,
) -> StaleWriteAnalysis {
    let plan = after_reply.plan;
    let t = plan.tables();
    let router_slot = t.router.map(|r| r.slot.index());

    let routes1 = after_interleave.stack_routes();
    let routes2 = after_reply.stack_routes();
    let ended1 = after_interleave.ended();
    let ended2 = after_reply.ended();
    let route_or_ended_changed = routes2 != routes1 || ended2 != ended1;
    let sends_added = after_reply.sends_made.len() > after_interleave.sends_made.len();

    let mut non_busy_root_mutated = false;
    let mut busy_lock_released = false;
    let mut busy_lock_indices: Vec<usize> = Vec::new();
    let mut persisted_slot_mutated = false;
    let mut expect_candidates: Vec<String> = Vec::new();

    if route_or_ended_changed
        && (routes1.last() != routes2.last() || (ended2.is_some() && ended1.is_none()))
    {
        expect_candidates.push(match routes1.last() {
            Some(r) => format!("expect route {r}"),
            None => "expect route none".to_owned(),
        });
    }

    if let (Some(r1), Some(r2)) = (after_interleave.record(), after_reply.record()) {
        let slots_pre = pre_dispatch.record().map(|r| r.state().slots());
        let slots0 = dispatched.record().map(|r| r.state().slots());
        for (idx, (v1, v2)) in r1.state().slots().iter().zip(r2.state().slots()).enumerate() {
            if Some(idx) == router_slot || v1 == v2 {
                continue;
            }
            let v_pre = slots_pre.and_then(|s| s.get(idx));
            let v0 = slots0.and_then(|s| s.get(idx));
            let is_pure_busy_release = matches!(
                (v_pre, v0, v1, v2),
                (
                    Some(Value::Bool(false)),
                    Some(Value::Bool(true)),
                    Value::Bool(true),
                    Value::Bool(false)
                )
            );
            if is_pure_busy_release {
                busy_lock_released = true;
                busy_lock_indices.push(idx);
                continue;
            }
            non_busy_root_mutated = true;
            if let Some(slot_row) = t.slots.get(idx) {
                if slot_row.persist {
                    persisted_slot_mutated = true;
                }
                if let Some(slot_name) = t.string(slot_row.name)
                    && let Some(lit) = primer_literal(plan, slot_row.ty, v1)
                {
                    let stmt = format!("expect state {slot_name} == {lit}");
                    if !expect_candidates.contains(&stmt) {
                        expect_candidates.push(stmt);
                    }
                }
            }
        }
    }

    let own_mutated = surviving_own_slots_changed(after_interleave.view(), after_reply.view());
    let overlay_reopened = after_reply.live_overlay_count() > after_interleave.live_overlay_count();
    let ui_changed = !busy_lock_released
        && live_ui_snapshot(after_reply) != masked_ui_snapshot(after_interleave, target.pending_mask());
    let armed_new_task = newly_armed_timed_task(plan, after_interleave, after_reply);

    let mutated = route_or_ended_changed
        || sends_added
        || non_busy_root_mutated
        || own_mutated
        || overlay_reopened
        || ui_changed;
    let elevated_error =
        route_or_ended_changed || persisted_slot_mutated || armed_new_task;

    if mutated {
        for stmt in after_interleave.ui_regression_assertions(after_reply, target.pending_mask()) {
            if !expect_candidates.contains(&stmt) {
                expect_candidates.push(stmt);
            }
        }
        if let Some(added_sends) = after_reply.sends_made.get(after_interleave.sends_made.len()..) {
            for sent in added_sends {
                let name = extern_name(plan, sent.send);
                let stmt = format!("expect not sent {name}");
                if !expect_candidates.contains(&stmt) {
                    expect_candidates.push(stmt);
                }
            }
        }
        // Derived-state assertions (e.g., `derive show_notice = failed(lookup)`
        // driving an unnamed stale banner): compare against synthetic `r1_idle`
        // with `pending(target)` and busy locks cleared, and prioritize the
        // leaf derive directly driving the active visible page's route props
        // over intermediate upstream settlement flags.
        if let (Some(r1), Some(r2)) = (after_interleave.record(), after_reply.record()) {
            let r1_idle = idle_record_for_derives(plan, after_interleave, target, &busy_lock_indices);
            let before_derives = r1_idle
                .as_ref()
                .map_or_else(|| r1.state().derives(), |rec| rec.state().derives());
            let use_pending_filter = r1_idle.is_none();

            // Collect derives referenced directly vs transitively by the active
            // visible page's `Fill::Value` route props on `after_reply`.
            let mut direct_ui_derives: BTreeSet<usize> = BTreeSet::new();
            let stack = r2.stack();
            if let Some(last_idx) = stack.len().checked_sub(1) {
                let bottom_idx = nux_machine::page::bottom(t, &stack, last_idx).unwrap_or(last_idx);
                if let Some(visible_page) = stack.get(bottom_idx..) {
                    let mut collect_direct = |code: Code| {
                        if let Some(body) = t.body(code) {
                            for instr in body {
                                if let Instr::Derive(d) = instr {
                                    direct_ui_derives.insert(d.index());
                                }
                            }
                        }
                    };
                    for on in visible_page {
                        match on.shown {
                            nux_machine::Shown::Route(rid) => {
                                if let Some(route) = t.routes.get(rid.index()) {
                                    for rp_id in route.props.iter() {
                                        if let Some(rp) = t.route_props.get(rp_id.index())
                                            && let Fill::Value(code) = rp.fill
                                        {
                                            collect_direct(code);
                                        }
                                    }
                                }
                            }
                            nux_machine::Shown::Entry(srid) => {
                                if let Some(route) = t.stack_routes.get(srid.index()) {
                                    for sp_id in route.props.iter() {
                                        if let Some(sp) = t.stack_props.get(sp_id.index())
                                            && let Fill::Value(code) = sp.fill
                                        {
                                            collect_direct(code);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let mut transitive_ui_derives: BTreeSet<usize> = direct_ui_derives.clone();
            let mut derive_worklist: Vec<usize> = direct_ui_derives.iter().copied().collect();
            while let Some(d_idx) = derive_worklist.pop() {
                if let Some(row) = t.derives.get(d_idx)
                    && let Some(body) = t.body(row.body)
                {
                    for instr in body {
                        if let Instr::Derive(up) = instr
                            && transitive_ui_derives.insert(up.index())
                        {
                            derive_worklist.push(up.index());
                        }
                    }
                }
            }

            let mut changed_derives: Vec<usize> = Vec::new();
            for (idx, (v1, v2)) in before_derives.iter().zip(r2.state().derives()).enumerate() {
                if v1 == v2 {
                    continue;
                }
                if use_pending_filter
                    && (busy_lock_released || derive_depends_on_pending(t, idx, target))
                {
                    continue;
                }
                if transitive_ui_derives.contains(&idx) {
                    changed_derives.push(idx);
                }
            }

            // Identify changed derives that only feed another changed derive
            // (intermediate flags like `has_failed` feeding `show_notice`).
            let mut upstream_of_changed: BTreeSet<usize> = BTreeSet::new();
            for &d_idx in &changed_derives {
                if let Some(row) = t.derives.get(d_idx)
                    && let Some(body) = t.body(row.body)
                {
                    for instr in body {
                        if let Instr::Derive(up) = instr {
                            upstream_of_changed.insert(up.index());
                        }
                    }
                }
            }

            changed_derives.sort_by_key(|&idx| {
                let tier = u8::from(!direct_ui_derives.contains(&idx));
                let is_upstream = u8::from(upstream_of_changed.contains(&idx));
                (tier, is_upstream, core::cmp::Reverse(idx))
            });

            for idx in changed_derives {
                if let (Some(v1), Some(derive_row)) =
                    (before_derives.get(idx), t.derives.get(idx))
                    && let Some(derive_name) = t.string(derive_row.name)
                    && let Some(lit) = primer_literal(plan, derive_row.ty, v1)
                {
                    let stmt = format!("expect state {derive_name} == {lit}");
                    if !expect_candidates.contains(&stmt) {
                        expect_candidates.push(stmt);
                    }
                }
            }
            // Fallback for unnamed UI reading a mutation's landed answer directly.
            if ui_changed
                && let PendingTarget::Mutation(mid) = target
                && let (Some(m1), Some(m2), Some(mut_row)) = (
                    r1.mutations().get(mid.index()),
                    r2.mutations().get(mid.index()),
                    t.mutations.get(mid.index()),
                )
                && m1.value != m2.value
                && let Some(mut_name) = t.string(mut_row.name)
            {
                let stmt_opt = match m1.value.as_ref() {
                    None => Some(format!("expect state {mut_name} == none")),
                    Some(v1) => primer_literal(plan, mut_row.ty, v1)
                        .map(|lit| format!("expect state {mut_name} == {lit}")),
                };
                if let Some(stmt) = stmt_opt
                    && !expect_candidates.contains(&stmt)
                {
                    expect_candidates.push(stmt);
                }
            }
        }
    }

    StaleWriteAnalysis {
        mutated,
        elevated_error,
        expect_candidates,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DismissKind {
    RouteChanged,
    OverlayDismissed,
    StepBackedOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InterleavingKind {
    Dismiss(DismissKind),
    ArgChange,
    ClockAdvance,
}

#[derive(Debug, Clone, PartialEq)]
struct DismissPostState {
    routes: Vec<String>,
    ended: Option<Ending>,
    overlays: usize,
    root_slots: Vec<Value>,
}

fn dismiss_post_state_of(session: &StandaloneSession<'_>) -> DismissPostState {
    DismissPostState {
        routes: session.stack_routes(),
        ended: session.ended(),
        overlays: session.live_overlay_count(),
        root_slots: session
            .record()
            .map(|r| r.state().slots().to_vec())
            .unwrap_or_default(),
    }
}

fn classify_interleaving_outcome(
    pre_dispatch: &StandaloneSession<'_>,
    dispatched: &StandaloneSession<'_>,
    after_interleave: &StandaloneSession<'_>,
    after_reply: &StandaloneSession<'_>,
    target: PendingTarget,
    interleaving: InterleavingKind,
    is_offline_failure: bool,
) -> Option<(ExploreCategory, ExploreSeverity, Vec<String>)> {
    if matches!(after_reply.ended(), Some(Ending::Fault(_))) {
        return None;
    }
    let routes0 = dispatched.stack_routes();
    let routes1 = after_interleave.stack_routes();
    let routes2 = after_reply.stack_routes();
    let ended1 = after_interleave.ended();
    let ended2 = after_reply.ended();
    let overlays0 = dispatched.live_overlay_count();
    let overlays1 = after_interleave.live_overlay_count();
    let overlays2 = after_reply.live_overlay_count();

    let route_expect = || -> Vec<String> {
        if routes1.last() != routes2.last() || (ended2.is_some() && ended1.is_none()) {
            vec![match routes1.last() {
                Some(r) => format!("expect route {r}"),
                None => "expect route none".to_owned(),
            }]
        } else {
            Vec::new()
        }
    };

    match interleaving {
        InterleavingKind::Dismiss(dismiss_kind) => {
            let route_changed_on_dismiss = routes1 != routes0;
            if route_changed_on_dismiss
                && (routes2.len() < routes1.len()
                    || (ended2.is_some() && ended1.is_none() && !routes1.is_empty()))
            {
                return Some((
                    ExploreCategory::LateReplyDuplicateNavigation,
                    ExploreSeverity::Error,
                    route_expect(),
                ));
            }
            if routes2 != routes1 || (ended2.is_some() && ended1.is_none()) {
                return Some((
                    ExploreCategory::LateReplyRouteHijack,
                    ExploreSeverity::Error,
                    route_expect(),
                ));
            }
            if overlays2 > overlays1 {
                let analysis = analyze_stale_write(
                    pre_dispatch,
                    dispatched,
                    after_interleave,
                    after_reply,
                    target,
                );
                return Some((
                    ExploreCategory::LateReplyStaleWrite,
                    ExploreSeverity::Warning,
                    analysis.expect_candidates,
                ));
            }
            if dismiss_kind == DismissKind::OverlayDismissed {
                let analysis = analyze_stale_write(
                    pre_dispatch,
                    dispatched,
                    after_interleave,
                    after_reply,
                    target,
                );
                if analysis.mutated {
                    let sev = if analysis.elevated_error {
                        ExploreSeverity::Error
                    } else {
                        ExploreSeverity::Warning
                    };
                    return Some((
                        ExploreCategory::LateReplyStaleWrite,
                        sev,
                        analysis.expect_candidates,
                    ));
                }
            }
            if dismiss_kind == DismissKind::RouteChanged
                && is_offline_failure
                && live_ui_snapshot(after_reply)
                    != masked_ui_snapshot(after_interleave, target.pending_mask())
            {
                let analysis = analyze_stale_write(
                    pre_dispatch,
                    dispatched,
                    after_interleave,
                    after_reply,
                    target,
                );
                return Some((
                    ExploreCategory::LateReplyStaleWrite,
                    ExploreSeverity::Warning,
                    analysis.expect_candidates,
                ));
            }
            None
        }
        InterleavingKind::ArgChange => {
            let analysis = analyze_stale_write(
                pre_dispatch,
                dispatched,
                after_interleave,
                after_reply,
                target,
            );
            if !analysis.mutated {
                return None;
            }
            let sev = if analysis.elevated_error {
                ExploreSeverity::Error
            } else {
                ExploreSeverity::Warning
            };
            Some((
                ExploreCategory::LateReplyStaleWrite,
                sev,
                analysis.expect_candidates,
            ))
        }
        InterleavingKind::ClockAdvance => {
            let route_changed = routes1 != routes0;
            let overlay_dismissed = overlays1 < overlays0;
            if route_changed
                && (routes2.len() < routes1.len()
                    || (ended2.is_some() && ended1.is_none() && !routes1.is_empty()))
            {
                return Some((
                    ExploreCategory::LateReplyDuplicateNavigation,
                    ExploreSeverity::Error,
                    route_expect(),
                ));
            }
            if (route_changed || overlay_dismissed)
                && (routes2 != routes1 || (ended2.is_some() && ended1.is_none()))
            {
                return Some((
                    ExploreCategory::LateReplyRouteHijack,
                    ExploreSeverity::Error,
                    route_expect(),
                ));
            }
            if overlay_dismissed && overlays2 > overlays1 {
                let analysis = analyze_stale_write(
                    pre_dispatch,
                    dispatched,
                    after_interleave,
                    after_reply,
                    target,
                );
                return Some((
                    ExploreCategory::LateReplyStaleWrite,
                    ExploreSeverity::Warning,
                    analysis.expect_candidates,
                ));
            }
            if overlay_dismissed {
                let analysis = analyze_stale_write(
                    pre_dispatch,
                    dispatched,
                    after_interleave,
                    after_reply,
                    target,
                );
                if analysis.mutated {
                    let sev = if analysis.elevated_error {
                        ExploreSeverity::Error
                    } else {
                        ExploreSeverity::Warning
                    };
                    return Some((
                        ExploreCategory::LateReplyStaleWrite,
                        sev,
                        analysis.expect_candidates,
                    ));
                }
            }
            if route_changed
                && is_offline_failure
                && live_ui_snapshot(after_reply)
                    != masked_ui_snapshot(after_interleave, target.pending_mask())
            {
                let analysis = analyze_stale_write(
                    pre_dispatch,
                    dispatched,
                    after_interleave,
                    after_reply,
                    target,
                );
                return Some((
                    ExploreCategory::LateReplyStaleWrite,
                    ExploreSeverity::Warning,
                    analysis.expect_candidates,
                ));
            }
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn verify_interleaving_repro(
    built: &Built,
    repro_test: &str,
    has_expect_step: bool,
    post_interleave_checkpoints: usize,
    expected_category: ExploreCategory,
    target: PendingTarget,
    interleaving: InterleavingKind,
    is_offline_failure: bool,
    allow_clock_arg_stale: bool,
    compile_repro: &dyn Fn(&str) -> Option<CompiledTest>,
) -> bool {
    let Some(compiled) = compile_repro(repro_test) else {
        return false;
    };
    let min_steps = if has_expect_step { 3usize } else { 2usize }
        .saturating_add(post_interleave_checkpoints);
    if compiled.steps.len() < min_steps {
        return false;
    }
    let settle_idx = if has_expect_step {
        compiled.steps.len().saturating_sub(2)
    } else {
        compiled.steps.len().saturating_sub(1)
    };
    let Some(interleave_idx) =
        settle_idx.checked_sub(1usize.saturating_add(post_interleave_checkpoints))
    else {
        return false;
    };
    let plan = built.loaded_plan();
    let Ok(mut driver) = StepDriver::start(plan, &built.names, &compiled) else {
        return false;
    };
    let mut pre_dispatch = driver.session.clone();
    for idx in 0..interleave_idx {
        if compiled
            .steps
            .get(idx)
            .is_some_and(|step| !is_expect_act(&step.act))
        {
            pre_dispatch = driver.session.clone();
        }
        if driver.run_step(&compiled, idx).is_err() {
            return false;
        }
        if matches!(driver.session.ended(), Some(Ending::Fault(_))) {
            return false;
        }
    }
    let s0 = driver.session.clone();
    if driver.run_step(&compiled, interleave_idx).is_err() {
        return false;
    }
    if matches!(driver.session.ended(), Some(Ending::Fault(_))) {
        return false;
    }
    let s1 = driver.session.clone();
    match interleaving {
        InterleavingKind::Dismiss(DismissKind::RouteChanged) => {
            if s1.stack_routes() == s0.stack_routes() {
                return false;
            }
        }
        InterleavingKind::Dismiss(DismissKind::OverlayDismissed) => {
            if s1.live_overlay_count() >= s0.live_overlay_count() {
                return false;
            }
        }
        InterleavingKind::Dismiss(DismissKind::StepBackedOut) => {
            if s0.live_overlay_count() != 0
                || s1.live_overlay_count() != 0
                || (!has_imperative_settlement_effect(&s0, &s1)
                    && live_ui_snapshot(&s1) == live_ui_snapshot(&s0))
            {
                return false;
            }
        }
        InterleavingKind::ArgChange => {
            if !has_imperative_settlement_effect(&s0, &s1)
                && live_ui_snapshot(&s1) == live_ui_snapshot(&s0)
            {
                return false;
            }
        }
        InterleavingKind::ClockAdvance => {
            if s1.clock() <= s0.clock() {
                return false;
            }
        }
    }
    for cp_idx in interleave_idx.saturating_add(1)..settle_idx {
        if driver.run_step(&compiled, cp_idx).is_err() {
            return false;
        }
        if matches!(driver.session.ended(), Some(Ending::Fault(_))) {
            return false;
        }
    }
    // For `expect not sent <name>`, confirm no unconsumed sends exist BEFORE
    // late settlement so the assertion strictly isolates the late reply.
    if has_expect_step
        && let Some(last_idx) = compiled.steps.len().checked_sub(1)
        && compiled
            .steps
            .get(last_idx)
            .is_some_and(|step| matches!(step.act, Act::ExpectNotSent { .. }))
        && !driver.check_step_without_mutating(&compiled, last_idx)
    {
        return false;
    }
    if driver.run_step(&compiled, settle_idx).is_err() {
        return false;
    }
    if matches!(driver.session.ended(), Some(Ending::Fault(_))) {
        return false;
    }
    let s2 = driver.session.clone();

    let verified_cat = if allow_clock_arg_stale
        && matches!(interleaving, InterleavingKind::ClockAdvance)
        && expected_category == ExploreCategory::LateReplyStaleWrite
    {
        analyze_stale_write(&pre_dispatch, &s0, &s1, &s2, target)
            .mutated
            .then_some(ExploreCategory::LateReplyStaleWrite)
    } else {
        classify_interleaving_outcome(
            &pre_dispatch,
            &s0,
            &s1,
            &s2,
            target,
            interleaving,
            is_offline_failure,
        )
        .map(|(cat, _, _)| cat)
    };
    if verified_cat != Some(expected_category) {
        return false;
    }
    if has_expect_step {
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
        return last_line.is_some_and(|line| failure.at.line == line);
    }
    true
}

fn format_causal_path(branch_prefix: &[String], leaf: &str) -> String {
    if branch_prefix.is_empty() {
        leaf.to_owned()
    } else {
        format!("{} -> {leaf}", branch_prefix.join(" -> "))
    }
}

struct StoryExplorer<'a> {
    built: &'a Built,
    test: &'a CompiledTest,
    source: &'a str,
    source_lines: &'a [&'a str],
    person_suffix: String,
    prefix_end_line: u32,
    unasserted_start_sends: BTreeSet<String>,
    unasserted_send_lines: BTreeMap<String, Vec<u32>>,
    promoted_origin_actions: BTreeMap<u64, BTreeSet<ActionId>>,
    options: ExploreOptions,
    compile_repro: &'a dyn Fn(&str) -> Option<CompiledTest>,
    story_answered_externs: BTreeSet<ExternId>,
    story_answer_samples: BTreeMap<ExternId, StoryAnswerSample>,
    call_replies: BTreeMap<u64, ObservedStoryReply>,
    extern_replies: BTreeMap<ExternId, Vec<ObservedStoryReply>>,
    observed_armed_tasks: BTreeMap<usize, ArmedTaskObserved>,
    fired_tasks: BTreeSet<usize>,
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

    fn mark_currently_armed_blocked(&mut self, session: &StandaloneSession<'_>, line: u32) {
        let Some(record) = session.record() else {
            return;
        };
        let plan = self.built.loaded_plan();
        let t = plan.tables();
        let now = session.clock();
        for (idx, (row, task)) in t.tasks.iter().zip(record.tasks()).enumerate() {
            if matches!(
                row.schedule,
                Schedule::After(_) | Schedule::AfterMoment(_) | Schedule::Every(_)
            ) && let TaskState::Armed { at, due } = task.state
            {
                let due_at = next_due(row, at, due, task.fired);
                let due_ms = due_at.map(|m| m.0.saturating_sub(now.0).max(0));
                if due_at.is_none_or(|m| m > now) {
                    let task_name = t.string(row.name).unwrap_or("?").to_owned();
                    let entry = self
                        .observed_armed_tasks
                        .entry(idx)
                        .or_insert(ArmedTaskObserved {
                            task_name,
                            first_line: line,
                            due_ms,
                            blocked_by_budget: true,
                        });
                    entry.blocked_by_budget = true;
                }
            }
        }
    }

    fn observe_tasks(
        &mut self,
        session: &StandaloneSession<'_>,
        line: u32,
        prev_fired: &[Option<Moment>],
    ) {
        observe_session_tasks(
            self.built.loaded_plan(),
            session,
            line,
            prev_fired,
            &mut self.observed_armed_tasks,
            &mut self.fired_tasks,
        );
    }

    fn preferred_reply_for(
        &self,
        dispatched: &StandaloneSession<'_>,
        call: PendingCall,
        ext_name: &str,
    ) -> Option<ObservedStoryReply> {
        if let Some(obs) = self.call_replies.get(&call.id.counter) {
            return Some(obs.clone());
        }
        if let Some(list) = self.extern_replies.get(&call.ext) {
            if let Some(pos) = list.iter().find(|obs| !obs.is_negative_outcome) {
                return Some(pos.clone());
            }
            if let Some(first) = list.first() {
                return Some(first.clone());
            }
        }
        // Synthesize a representable default/enum success reply when the story
        // itself never wrote an `answers` step for this extern.
        let plan = self.built.loaded_plan();
        let ret_ty = dispatched
            .record()
            .and_then(|rec| waiting_type(plan.tables(), rec, call.id))
            .map(|wt| match wt {
                WaitingTy::Send(ty) | WaitingTy::Read(ty) => ty,
            })?;
        let built_enums = build_enum_outcomes(plan, ret_ty, 4, 4, self.story_answer_samples.get(&call.ext));
        if let Some(outcome) = built_enums
            .outcomes
            .iter()
            .find(|o| !o.is_canceled)
            .or_else(|| built_enums.outcomes.first())
        {
            let step_text = format!("{ext_name} answers {}", outcome.answer_line_args);
            return Some(ObservedStoryReply {
                reply: Reply::Value(outcome.fields.clone()),
                is_negative_outcome: is_negative_reply_text(&step_text),
                step_text,
            });
        }
        let t = plan.tables();
        if let Some(TypeKind::Shape { fields, .. }) = t.types.get(ret_ty.index()) {
            let mut budget = MAX_DEFAULT_VALUE_NODES;
            let mut vals = Vec::with_capacity(fields.len as usize);
            let mut args = Vec::with_capacity(fields.len as usize);
            for fid in fields.iter() {
                let field = t.fields.get(fid.index())?;
                let name = t.string(field.name)?;
                let val = default_value_for_type(plan, field.ty, 0, &mut budget)?;
                let lit = primer_literal(plan, field.ty, &val)?;
                vals.push(val);
                args.push(format!("{name}={lit}"));
            }
            if t.fits(&Value::Record(vals.clone()), ret_ty) {
                let step_text = format!("{ext_name} answers {}", args.join(" "));
                return Some(ObservedStoryReply {
                    reply: Reply::Value(vals),
                    is_negative_outcome: false,
                    step_text,
                });
            }
        }
        None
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
        entry_point: &str,
        ext_name: &str,
        outcome_label: &str,
        trigger: ExploreTrigger,
        codes: Vec<String>,
        prefix_lines: &[String],
        branch_path: &[String],
        causal_steps: &[CausalStep],
        extra_steps: &[String],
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
            &self.person_suffix,
            prefix_lines,
            extra_steps,
        );
        if verify_fault_repro(self.built, &repro, fault_code, self.compile_repro) {
            let category = ExploreCategory::FaultOnOutcome;
            let causal_path =
                format_causal_path(branch_path, &format!("{ext_name} {outcome_label}"));
            self.findings.push(ExploreFinding {
                test: self.test.name.clone(),
                file: self.test.file.clone(),
                line: step_line,
                depth,
                entry_point: entry_point.to_owned(),
                causal_path,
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
    fn record_interleaving_finding(
        &mut self,
        call: PendingCall,
        depth: usize,
        step_line: u32,
        entry_point: &str,
        ext_name: &str,
        call_trigger: ExploreTrigger,
        prefix_lines: &[String],
        branch_path: &[String],
        causal_steps: &[CausalStep],
        interleaving_step: &str,
        alt_interleaving_step: Option<&str>,
        interleave_sent_names: &BTreeSet<String>,
        settlement_step: &str,
        interleaving_kind: InterleavingKind,
        is_offline_failure: bool,
        allow_clock_arg_stale: bool,
        category: ExploreCategory,
        severity: ExploreSeverity,
        expect_candidates: &[String],
        destination_route: Option<String>,
    ) {
        let dedup = (
            category.as_str(),
            format!(
                "{}:{}:{}:{}:{}",
                Self::target_dedup_tag(call.target),
                ext_name,
                interleaving_step,
                settlement_step,
                causal_key(causal_steps)
            ),
        );
        if !self.seen_keys.insert(dedup) {
            return;
        }

        let mut step_choices: Vec<&str> = vec![interleaving_step];
        if let Some(alt) = alt_interleaving_step
            && alt != interleaving_step
        {
            step_choices.push(alt);
        }

        let mut verified_repro: Option<(String, String)> = None;
        'search: for chosen_step in step_choices {
            let title = format!(
                "explore: {} — late {ext_name} after {chosen_step}",
                self.test.name
            );
            for expect_line in expect_candidates {
                let (candidate, post_interleave_checkpoints) =
                    if let Some(send_name) = expect_line.strip_prefix("expect not sent ") {
                        let cp_step = format!("expect sent {send_name}");
                        let mut checked_prefix = Vec::new();
                        if self.unasserted_start_sends.contains(send_name) {
                            checked_prefix.push(cp_step.clone());
                        }
                        let cp_lines = self
                            .unasserted_send_lines
                            .get(send_name)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        checked_prefix.extend(extract_prefix_lines_with_checkpoints(
                            self.source,
                            self.test,
                            self.prefix_end_line,
                            cp_lines,
                            &cp_step,
                        ));
                        let mut extra = vec![chosen_step.to_owned()];
                        let post_cp = if interleave_sent_names.contains(send_name) {
                            extra.push(cp_step);
                            1usize
                        } else {
                            0usize
                        };
                        extra.push(settlement_step.to_owned());
                        extra.push(expect_line.clone());
                        (
                            format_repro_test(
                                &title,
                                &self.test.settings,
                                &self.person_suffix,
                                &checked_prefix,
                                &extra,
                            ),
                            post_cp,
                        )
                    } else {
                        (
                            format_repro_test(
                                &title,
                                &self.test.settings,
                                &self.person_suffix,
                                prefix_lines,
                                &[
                                    chosen_step.to_owned(),
                                    settlement_step.to_owned(),
                                    expect_line.clone(),
                                ],
                            ),
                            0usize,
                        )
                    };
                if verify_interleaving_repro(
                    self.built,
                    &candidate,
                    true,
                    post_interleave_checkpoints,
                    category,
                    call.target,
                    interleaving_kind,
                    is_offline_failure,
                    allow_clock_arg_stale,
                    self.compile_repro,
                ) {
                    verified_repro = Some((chosen_step.to_owned(), candidate));
                    break 'search;
                }
            }
        }
        let Some((used_interleaving_step, repro_test)) = verified_repro else {
            return;
        };

        let plan = self.built.loaded_plan();
        let target_name = call.target.name(plan);
        let target_kind = call.target.kind_str();
        let causal_path = format_causal_path(
            branch_path,
            &format!("{used_interleaving_step} -> {settlement_step}"),
        );
        let codes = if is_offline_failure {
            vec!["offline".to_owned()]
        } else {
            Vec::new()
        };
        let (summary, kind) = match category {
            ExploreCategory::LateReplyDuplicateNavigation => (
                format!(
                    "late `{settlement_step}` ({target_kind} `{target_name}`) pops or closes navigation again after `{used_interleaving_step}`"
                ),
                ExploreFindingKind::LateReplyDuplicateNavigation {
                    extern_name: ext_name.to_owned(),
                    target_kind,
                    target_name,
                    interleaving: used_interleaving_step,
                    settlement: settlement_step.to_owned(),
                },
            ),
            ExploreCategory::LateReplyRouteHijack => {
                let dest_note = destination_route
                    .as_deref()
                    .map_or_else(|| "another route".to_owned(), |r| format!("`{r}`"));
                (
                    format!(
                        "late `{settlement_step}` ({target_kind} `{target_name}`) hijacks navigation onto {dest_note} after `{used_interleaving_step}`"
                    ),
                    ExploreFindingKind::LateReplyRouteHijack {
                        extern_name: ext_name.to_owned(),
                        target_kind,
                        target_name,
                        interleaving: used_interleaving_step,
                        settlement: settlement_step.to_owned(),
                        destination_route,
                    },
                )
            }
            _ => (
                format!(
                    "late `{settlement_step}` ({target_kind} `{target_name}`) mutates state for a superseded item after `{used_interleaving_step}`"
                ),
                ExploreFindingKind::LateReplyStaleWrite {
                    extern_name: ext_name.to_owned(),
                    target_kind,
                    target_name,
                    interleaving: used_interleaving_step,
                    settlement: settlement_step.to_owned(),
                },
            ),
        };
        self.findings.push(ExploreFinding {
            test: self.test.name.clone(),
            file: self.test.file.clone(),
            line: step_line,
            depth,
            entry_point: entry_point.to_owned(),
            causal_path,
            severity,
            category,
            trigger: call_trigger,
            codes,
            kind,
            summary,
            repro_test,
            repro_verified: true,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn settle_interleaving_branch(
        &mut self,
        pre_dispatch: &StandaloneSession<'_>,
        dispatched: &StandaloneSession<'_>,
        after_interleave: &StandaloneSession<'_>,
        call: PendingCall,
        depth: usize,
        step_line: u32,
        entry_point: &str,
        ext_name: &str,
        call_trigger: ExploreTrigger,
        prefix_lines: &[String],
        branch_path: &[String],
        causal_steps: &[CausalStep],
        interleaving_step: &str,
        alt_interleaving_step: Option<&str>,
        interleaving_kind: InterleavingKind,
        allow_clock_arg_stale: bool,
    ) {
        if after_interleave.ended().is_some()
            || !call_is_live_in_record(after_interleave, call)
            || after_interleave.oldest_out(call.ext) != Some(call.id)
        {
            return;
        }

        let classify_settlement =
            |after_settled: &StandaloneSession<'_>, is_offline: bool| {
                classify_interleaving_outcome(
                    pre_dispatch,
                    dispatched,
                    after_interleave,
                    after_settled,
                    call.target,
                    interleaving_kind,
                    is_offline,
                )
                .or_else(|| {
                    (allow_clock_arg_stale
                        && matches!(interleaving_kind, InterleavingKind::ClockAdvance))
                    .then(|| {
                        let analysis = analyze_stale_write(
                            pre_dispatch,
                            dispatched,
                            after_interleave,
                            after_settled,
                            call.target,
                        );
                        analysis.mutated.then(|| {
                            let sev = if analysis.elevated_error {
                                ExploreSeverity::Error
                            } else {
                                ExploreSeverity::Warning
                            };
                            (
                                ExploreCategory::LateReplyStaleWrite,
                                sev,
                                analysis.expect_candidates,
                            )
                        })
                    })
                    .flatten()
                })
            };

        let interleave_sent_names: BTreeSet<String> = after_interleave
            .sends_made
            .get(dispatched.sends_made.len()..)
            .map(|slice| {
                slice
                    .iter()
                    .map(|sent| extern_name(self.built.loaded_plan(), sent.send))
                    .collect()
            })
            .unwrap_or_default();

        // (a) Late success using the story's observed reply payload.
        if let Some(obs) = self.preferred_reply_for(dispatched, call, ext_name)
            && self.try_consume_branch()
        {
            let prev_fired = snapshot_task_fired(after_interleave);
            let mut after_reply = after_interleave.clone();
            if after_reply.reply_raw(call.id, obs.reply).is_ok() {
                self.observe_tasks(&after_reply, step_line, &prev_fired);
                if let Some(Ending::Fault(fault_code)) = after_reply.ended() {
                    self.record_fault_finding(
                        call,
                        depth,
                        step_line,
                        entry_point,
                        ext_name,
                        &format!("after {interleaving_step} ({})", obs.step_text),
                        call_trigger,
                        Vec::new(),
                        prefix_lines,
                        branch_path,
                        causal_steps,
                        &[interleaving_step.to_owned(), obs.step_text.clone()],
                        fault_code,
                    );
                } else if let Some((category, severity, expect_candidates)) =
                    classify_settlement(&after_reply, false)
                {
                    let destination_route = after_reply.stack_routes().last().cloned();
                    self.record_interleaving_finding(
                        call,
                        depth,
                        step_line,
                        entry_point,
                        ext_name,
                        call_trigger,
                        prefix_lines,
                        branch_path,
                        causal_steps,
                        interleaving_step,
                        alt_interleaving_step,
                        &interleave_sent_names,
                        &obs.step_text,
                        interleaving_kind,
                        false,
                        allow_clock_arg_stale,
                        category,
                        severity,
                        &expect_candidates,
                        destination_route,
                    );
                }
            }
        }

        // (b) Late `offline` failure.
        if self.try_consume_branch() {
            let prev_fired = snapshot_task_fired(after_interleave);
            let mut after_fail = after_interleave.clone();
            if after_fail.fail_call(call.ext, 0, "", "").is_ok() {
                self.observe_tasks(&after_fail, step_line, &prev_fired);
                let fail_step = format!("{ext_name} fails \"offline\"");
                if let Some(Ending::Fault(fault_code)) = after_fail.ended() {
                    self.record_fault_finding(
                        call,
                        depth,
                        step_line,
                        entry_point,
                        ext_name,
                        &format!("after {interleaving_step} (fails \"offline\")"),
                        call_trigger,
                        vec!["offline".to_owned()],
                        prefix_lines,
                        branch_path,
                        causal_steps,
                        &[interleaving_step.to_owned(), fail_step],
                        fault_code,
                    );
                } else if let Some((category, severity, expect_candidates)) =
                    classify_settlement(&after_fail, true)
                {
                    let destination_route = after_fail.stack_routes().last().cloned();
                    self.record_interleaving_finding(
                        call,
                        depth,
                        step_line,
                        entry_point,
                        ext_name,
                        call_trigger,
                        prefix_lines,
                        branch_path,
                        causal_steps,
                        interleaving_step,
                        alt_interleaving_step,
                        &interleave_sent_names,
                        &fail_step,
                        interleaving_kind,
                        true,
                        allow_clock_arg_stale,
                        category,
                        severity,
                        &expect_candidates,
                        destination_route,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn probe_dismissal_interleavings(
        &mut self,
        pre_dispatch: &StandaloneSession<'_>,
        dispatched: &StandaloneSession<'_>,
        call: PendingCall,
        depth: usize,
        step_line: u32,
        entry_point: &str,
        ext_name: &str,
        call_trigger: ExploreTrigger,
        prefix_lines: &[String],
        branch_path: &[String],
        causal_steps: &[CausalStep],
    ) {
        enum DismissCandidate {
            Escape,
            Swipe,
            SwipeBack,
            Back,
            TapControl(LiveControlCandidate),
        }

        let mut candidates: Vec<DismissCandidate> = Vec::new();
        if dispatched.has_live_overlay() {
            candidates.push(DismissCandidate::Escape);
        }
        if dispatched.can_swipe() {
            candidates.push(DismissCandidate::Swipe);
        }
        if dispatched.can_back() {
            candidates.push(DismissCandidate::Back);
        }
        if dispatched.can_swipe_back() {
            candidates.push(DismissCandidate::SwipeBack);
        }
        for ctrl in dispatched.live_dismiss_candidates() {
            if ctrl.is_swipe_control
                || ctrl.is_overlay_child
                || is_dismiss_control(&ctrl.id, ctrl.label.as_deref())
            {
                candidates.push(DismissCandidate::TapControl(ctrl));
            }
        }

        let routes0 = dispatched.stack_routes();
        let overlays0 = dispatched.live_overlay_count();
        let mut seen_states: Vec<DismissPostState> = Vec::new();

        for cand in candidates {
            if self.explored_branches >= self.options.max_branches {
                self.mark_truncated("max_branches");
                return;
            }
            let prev_fired = snapshot_task_fired(dispatched);
            let mut after_move = dispatched.clone();
            let (move_step, alt_move_step, tap_meta) = match cand {
                DismissCandidate::Escape => {
                    if after_move.press_key("Escape").is_err() {
                        continue;
                    }
                    ("press key \"Escape\"".to_owned(), None, None)
                }
                DismissCandidate::Swipe => {
                    if after_move.swipe().is_err() {
                        continue;
                    }
                    ("swipe".to_owned(), None, None)
                }
                DismissCandidate::SwipeBack => {
                    if after_move.swipe_back().is_err() {
                        continue;
                    }
                    ("swipe back".to_owned(), None, None)
                }
                DismissCandidate::Back => {
                    if after_move.back().is_err() {
                        continue;
                    }
                    ("back".to_owned(), None, None)
                }
                DismissCandidate::TapControl(ctrl) => {
                    if after_move
                        .tap_live_control(
                            ctrl.instance,
                            ctrl.path,
                            ctrl.component,
                            ctrl.object,
                            &ctrl.id,
                        )
                        .is_err()
                    {
                        continue;
                    }
                    let alt = ctrl.scoped_selector.map(|s| format!("tap {s}"));
                    (
                        format!("tap {}", ctrl.selector),
                        alt,
                        Some((ctrl.id, ctrl.label)),
                    )
                }
            };
            self.observe_tasks(&after_move, step_line, &prev_fired);
            if after_move.ended().is_some()
                || !call_is_live_in_record(&after_move, call)
                || after_move.oldest_out(call.ext) != Some(call.id)
            {
                continue;
            }
            let routes1 = after_move.stack_routes();
            let overlays1 = after_move.live_overlay_count();
            let dismiss_kind = if routes1 != routes0 {
                DismissKind::RouteChanged
            } else if overlays1 < overlays0 {
                DismissKind::OverlayDismissed
            } else if overlays0 == 0
                && overlays1 == 0
                && let Some((ref id, ref label)) = tap_meta
                && is_dismiss_control(id, label.as_deref())
                && !is_tooltip_control(id, label.as_deref())
                && (has_imperative_settlement_effect(dispatched, &after_move)
                    || live_ui_snapshot(&after_move) != live_ui_snapshot(dispatched))
            {
                DismissKind::StepBackedOut
            } else {
                continue;
            };

            let post_state = dismiss_post_state_of(&after_move);
            if seen_states.contains(&post_state) {
                continue;
            }
            seen_states.push(post_state);

            self.settle_interleaving_branch(
                pre_dispatch,
                dispatched,
                &after_move,
                call,
                depth,
                step_line,
                entry_point,
                ext_name,
                call_trigger,
                prefix_lines,
                branch_path,
                causal_steps,
                &move_step,
                alt_move_step.as_deref(),
                InterleavingKind::Dismiss(dismiss_kind),
                false,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn probe_arg_change_interleavings(
        &mut self,
        pre_dispatch: &StandaloneSession<'_>,
        dispatched: &StandaloneSession<'_>,
        call: PendingCall,
        depth: usize,
        step_idx: usize,
        step_line: u32,
        entry_point: &str,
        ext_name: &str,
        call_trigger: ExploreTrigger,
        prefix_lines: &[String],
        branch_path: &[String],
        causal_steps: &[CausalStep],
        trigger_element: Option<&Element>,
        trigger_action: Option<&RetriggerAction>,
        origin_actions: &BTreeSet<ActionId>,
        prior_typed_inputs: &BTreeMap<String, (Element, String)>,
        orig_args: &[Value],
    ) {
        enum ArgEdit {
            Type {
                element: Element,
                typed: Typed,
                new_text: String,
                step_text: String,
            },
            Select {
                element: Element,
                value: String,
                step_text: String,
            },
            Tap {
                element: Element,
                step_text: String,
            },
        }

        let mut edits: Vec<ArgEdit> = Vec::new();
        let mut seen_step_texts: BTreeSet<String> = BTreeSet::new();
        let mut covered_type_targets: BTreeSet<String> = BTreeSet::new();

        // 1. Subsequent story `type`, `select`, and `tap` steps.
        if let Some(rest) = self.test.steps.get(step_idx.saturating_add(1)..) {
            for later in rest {
                match &later.act {
                    Act::Type {
                        element,
                        typed: Typed::Text(text),
                    } => {
                        if !dispatched.has_element(element) || dispatched.is_element_disabled(element)
                        {
                            continue;
                        }
                        let target_key = format_element_target(element);
                        let step_text = extract_step_text(self.source_lines, later.span);
                        if !step_text.is_empty() && seen_step_texts.insert(step_text.clone()) {
                            covered_type_targets.insert(target_key);
                            edits.push(ArgEdit::Type {
                                element: element.clone(),
                                typed: Typed::Text(text.clone()),
                                new_text: text.clone(),
                                step_text,
                            });
                        }
                    }
                    Act::Select { element, value } => {
                        if !dispatched.has_element(element) || dispatched.is_element_disabled(element)
                        {
                            continue;
                        }
                        let step_text = extract_step_text(self.source_lines, later.span);
                        if !step_text.is_empty() && seen_step_texts.insert(step_text.clone()) {
                            edits.push(ArgEdit::Select {
                                element: element.clone(),
                                value: value.clone(),
                                step_text,
                            });
                        }
                    }
                    Act::Tap(element) => {
                        if trigger_element.is_some_and(|t| t == element)
                            || !dispatched.has_element(element)
                            || dispatched.is_element_disabled(element)
                        {
                            continue;
                        }
                        let step_text = extract_step_text(self.source_lines, later.span);
                        if !step_text.is_empty() && seen_step_texts.insert(step_text.clone()) {
                            edits.push(ArgEdit::Tap {
                                element: element.clone(),
                                step_text,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }

        // 2. Synthetic input edit when a prior `type` in the same story fed a
        //    string argument of this pending call and no later `type` exists
        //    on that input.
        for (target_key, (element, prior_text)) in prior_typed_inputs {
            if covered_type_targets.contains(target_key)
                || prior_text.is_empty()
                || !value_contains_text(orig_args, prior_text)
                || !dispatched.has_element(element)
                || dispatched.is_element_disabled(element)
            {
                continue;
            }
            let alt_text = synthesize_alt_text(prior_text, dispatched.element_maxlength(element));
            let Some(quoted_alt) = primer_compile::words::quoted(&alt_text) else {
                continue;
            };
            let step_text = format!("type {target_key} {quoted_alt}");
            if seen_step_texts.insert(step_text.clone()) {
                edits.push(ArgEdit::Type {
                    element: element.clone(),
                    typed: Typed::Text(alt_text.clone()),
                    new_text: alt_text,
                    step_text,
                });
            }
        }

        let plan = self.built.loaded_plan();
        let routes0 = dispatched.stack_routes();
        let overlays0 = dispatched.live_overlay_count();
        let before_calls_len = dispatched.calls_made.len();
        let before_waiting_len = match call.target {
            PendingTarget::Mutation(mid) => dispatched
                .record()
                .and_then(|r| r.mutations().get(mid.index()))
                .map_or(0, |m| m.waiting.len()),
            PendingTarget::Read(_) => 0,
        };
        let control_args = match (call.target, trigger_action) {
            (PendingTarget::Mutation(mid), Some(act)) => {
                dispatched.probe_retrigger_args(pre_dispatch, dispatched, mid, call.ext, act)
            }
            _ => None,
        };
        let arg_root_slots = match call.target {
            PendingTarget::Mutation(mid) => {
                mutation_arg_root_slots(plan, origin_actions, mid, call.ext)
            }
            PendingTarget::Read(_) => BTreeSet::new(),
        };
        let mut seen_states: Vec<DismissPostState> = Vec::new();

        for edit in edits {
            if self.explored_branches >= self.options.max_branches {
                self.mark_truncated("max_branches");
                return;
            }
            let prev_fired = snapshot_task_fired(dispatched);
            let mut after_change = dispatched.clone();
            let (step_text, edit_retrigger) = match &edit {
                ArgEdit::Type {
                    element,
                    typed,
                    new_text,
                    step_text,
                } => {
                    if after_change.type_element(element, typed).is_err() {
                        continue;
                    }
                    (
                        step_text.clone(),
                        Some(RetriggerAction::TypeText {
                            element: element.clone(),
                            text: new_text.clone(),
                        }),
                    )
                }
                ArgEdit::Select {
                    element,
                    value,
                    step_text,
                } => {
                    if after_change.select_element(element, value).is_err() {
                        continue;
                    }
                    (
                        step_text.clone(),
                        Some(RetriggerAction::Select {
                            element: element.clone(),
                            value: value.clone(),
                        }),
                    )
                }
                ArgEdit::Tap { element, step_text } => {
                    if after_change.tap_element(element).is_err() {
                        continue;
                    }
                    (step_text.clone(), None)
                }
            };
            self.observe_tasks(&after_change, step_line, &prev_fired);
            if after_change.ended().is_some()
                || after_change.stack_routes() != routes0
                || after_change.live_overlay_count() != overlays0
                || !call_is_live_in_record(&after_change, call)
                || after_change.oldest_out(call.ext) != Some(call.id)
            {
                continue;
            }

            let state_changed = has_imperative_settlement_effect(dispatched, &after_change)
                || live_ui_snapshot(&after_change) != live_ui_snapshot(dispatched);
            if !state_changed {
                continue;
            }

            let dispatched_diff_args = after_change
                .calls_made
                .get(before_calls_len..)
                .is_some_and(|slice| {
                    slice
                        .iter()
                        .any(|(_, ext, args)| *ext == call.ext && args.as_slice() != orig_args)
                });
            let queued_diff_args = match call.target {
                PendingTarget::Mutation(mid) => after_change
                    .record()
                    .and_then(|r| r.mutations().get(mid.index()))
                    .and_then(|m| m.waiting.get(before_waiting_len..))
                    .is_some_and(|slice| {
                        slice
                            .iter()
                            .any(|w| w.ext == call.ext && w.arguments.as_slice() != orig_args)
                    }),
                PendingTarget::Read(_) => false,
            };

            let altered_args = if dispatched_diff_args || queued_diff_args {
                true
            } else if let PendingTarget::Mutation(mid) = call.target {
                match (trigger_action, control_args.as_ref()) {
                    (
                        Some(act @ (RetriggerAction::Tap(_) | RetriggerAction::TypeEnter(_))),
                        Some(ctrl),
                    ) => match after_change.probe_retrigger_args(
                        pre_dispatch,
                        dispatched,
                        mid,
                        call.ext,
                        act,
                    ) {
                        Some(probed) => probed != *ctrl,
                        None => root_slots_differ(dispatched, &after_change, &arg_root_slots),
                    },
                    (
                        Some(
                            orig_act @ (RetriggerAction::TypeText {
                                element: orig_el,
                                ..
                            }
                            | RetriggerAction::Select {
                                element: orig_el,
                                ..
                            }),
                        ),
                        Some(ctrl),
                    ) => {
                        let same_element_retrigger = edit_retrigger.as_ref().filter(|act| match act
                        {
                            RetriggerAction::TypeText { element, .. }
                            | RetriggerAction::Select { element, .. } => element == orig_el,
                            _ => false,
                        });
                        let probed = match same_element_retrigger {
                            Some(edit_act) => dispatched.probe_retrigger_args(
                                pre_dispatch,
                                dispatched,
                                mid,
                                call.ext,
                                edit_act,
                            ),
                            None => after_change.probe_retrigger_args(
                                pre_dispatch,
                                dispatched,
                                mid,
                                call.ext,
                                orig_act,
                            ),
                        };
                        match probed {
                            Some(after) => after != *ctrl,
                            None => root_slots_differ(dispatched, &after_change, &arg_root_slots),
                        }
                    }
                    _ => root_slots_differ(dispatched, &after_change, &arg_root_slots),
                }
            } else {
                false
            };
            if !altered_args {
                continue;
            }

            let post_state = dismiss_post_state_of(&after_change);
            if seen_states.contains(&post_state) {
                continue;
            }
            seen_states.push(post_state);

            self.settle_interleaving_branch(
                pre_dispatch,
                dispatched,
                &after_change,
                call,
                depth,
                step_line,
                entry_point,
                ext_name,
                call_trigger,
                prefix_lines,
                branch_path,
                causal_steps,
                &step_text,
                None,
                InterleavingKind::ArgChange,
                false,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn probe_clock_advance_interleavings(
        &mut self,
        pre_dispatch: &StandaloneSession<'_>,
        dispatched: &StandaloneSession<'_>,
        dispatched_times: &NextTimes,
        call: PendingCall,
        depth: usize,
        step_line: u32,
        entry_point: &str,
        ext_name: &str,
        call_trigger: ExploreTrigger,
        prefix_lines: &[String],
        branch_path: &[String],
        causal_steps: &[CausalStep],
        trigger_action: Option<&RetriggerAction>,
        origin_actions: &BTreeSet<ActionId>,
        orig_args: &[Value],
    ) {
        let Some(wake) = dispatched.record().and_then(Record::wake) else {
            return;
        };
        let now = dispatched.clock();
        if wake <= now {
            return;
        }
        let Some((delta_ms, duration_lit)) = format_clock_delta(wake.0.saturating_sub(now.0))
        else {
            return;
        };

        if !self.try_consume_branch() {
            self.mark_currently_armed_blocked(dispatched, step_line);
            return;
        }

        let before_calls_len = dispatched.calls_made.len();
        let before_waiting_len = match call.target {
            PendingTarget::Mutation(mid) => dispatched
                .record()
                .and_then(|r| r.mutations().get(mid.index()))
                .map_or(0, |m| m.waiting.len()),
            PendingTarget::Read(_) => 0,
        };
        let prev_fired = snapshot_task_fired(dispatched);
        let mut after_clock = dispatched.clone();
        let mut branch_times = dispatched_times.clone();
        if after_clock.clock_by(&mut branch_times, delta_ms).is_err() {
            return;
        }
        self.observe_tasks(&after_clock, step_line, &prev_fired);

        let clock_step = format!("clock + {duration_lit}");
        if let Some(Ending::Fault(fault_code)) = after_clock.ended() {
            self.record_fault_finding(
                call,
                depth,
                step_line,
                entry_point,
                ext_name,
                &format!("during {clock_step}"),
                call_trigger,
                Vec::new(),
                prefix_lines,
                branch_path,
                causal_steps,
                &[clock_step],
                fault_code,
            );
            return;
        }
        if after_clock.ended().is_some()
            || !call_is_live_in_record(&after_clock, call)
            || after_clock.oldest_out(call.ext) != Some(call.id)
        {
            return;
        }

        let dispatched_diff_args = after_clock
            .calls_made
            .get(before_calls_len..)
            .is_some_and(|slice| {
                slice
                    .iter()
                    .any(|(_, ext, args)| *ext == call.ext && args.as_slice() != orig_args)
            });
        let queued_diff_args = match call.target {
            PendingTarget::Mutation(mid) => after_clock
                .record()
                .and_then(|r| r.mutations().get(mid.index()))
                .and_then(|m| m.waiting.get(before_waiting_len..))
                .is_some_and(|slice| {
                    slice
                        .iter()
                        .any(|w| w.ext == call.ext && w.arguments.as_slice() != orig_args)
                }),
            PendingTarget::Read(_) => false,
        };
        let plan = self.built.loaded_plan();
        let args_altered = if dispatched_diff_args || queued_diff_args {
            true
        } else if let PendingTarget::Mutation(mid) = call.target {
            let arg_root_slots = mutation_arg_root_slots(plan, origin_actions, mid, call.ext);
            if let Some(act @ (RetriggerAction::Tap(_) | RetriggerAction::TypeEnter(_))) =
                trigger_action
            {
                let control =
                    dispatched.probe_retrigger_args(pre_dispatch, dispatched, mid, call.ext, act);
                let after =
                    after_clock.probe_retrigger_args(pre_dispatch, dispatched, mid, call.ext, act);
                match (control, after) {
                    (Some(ctrl), Some(probed)) => probed != ctrl,
                    _ => root_slots_differ(dispatched, &after_clock, &arg_root_slots),
                }
            } else {
                root_slots_differ(dispatched, &after_clock, &arg_root_slots)
            }
        } else {
            false
        };
        self.settle_interleaving_branch(
            pre_dispatch,
            dispatched,
            &after_clock,
            call,
            depth,
            step_line,
            entry_point,
            ext_name,
            call_trigger,
            prefix_lines,
            branch_path,
            causal_steps,
            &clock_step,
            None,
            InterleavingKind::ClockAdvance,
            args_altered,
        );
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
        outcome_steps: &[String],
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
        let mut extra = outcome_steps.to_vec();
        extra.push(tap_step);
        extra.push(expect_step);
        let repro = format_repro_test(
            &format!(
                "explore: {} — retry tap '{}' after {failing_ext} {outcome_code}",
                self.test.name, el.id
            ),
            &self.test.settings,
            &self.person_suffix,
            call_checked_prefix,
            &extra,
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
        entry_point: &str,
        failing_ext: &str,
        branch_path: &[String],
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
        let causal_path = format_causal_path(
            branch_path,
            &format!("{failing_ext} settles {codes_str} -> tap {target_text}"),
        );
        self.findings.push(ExploreFinding {
            test: self.test.name.clone(),
            file: self.test.file.clone(),
            line: step_line,
            depth,
            entry_point: entry_point.to_owned(),
            causal_path,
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
        pre_branch: &StandaloneSession<'_>,
        branch: &StandaloneSession<'_>,
        branch_times: &NextTimes,
        before_ids: &BTreeSet<u64>,
        depth: usize,
        step_idx: usize,
        step_line: u32,
        prefix_lines: &[String],
        call_checked_prefix: &[String],
        branch_path: &[String],
        causal_steps: &[CausalStep],
        extra_steps: &[String],
        extra_causal: CausalStep,
        recovery_element: Option<&Element>,
        recovery_expect_extern: Option<&str>,
        prior_typed_inputs: &BTreeMap<String, (Element, String)>,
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
        next_prefix.extend(extra_steps.iter().cloned());
        let mut next_checked = call_checked_prefix.to_vec();
        next_checked.extend(extra_steps.iter().cloned());
        let mut next_branch_path = branch_path.to_vec();
        next_branch_path.extend(extra_steps.iter().cloned());
        let mut next_causal = causal_steps.to_vec();
        next_causal.push(extra_causal);
        for next_call in new_calls {
            self.explore_pending_call(
                pre_branch,
                branch,
                branch_times,
                next_call,
                next_depth,
                step_idx,
                step_line,
                &next_prefix,
                &next_checked,
                &next_branch_path,
                &next_causal,
                recovery_element,
                None,
                recovery_expect_extern,
                true,
                false,
                prior_typed_inputs,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn explore_pending_call(
        &mut self,
        pre_dispatch: &StandaloneSession<'_>,
        dispatched: &StandaloneSession<'_>,
        dispatched_times: &NextTimes,
        call: PendingCall,
        depth: usize,
        step_idx: usize,
        step_line: u32,
        prefix_lines: &[String],
        call_checked_prefix: &[String],
        branch_path: &[String],
        causal_steps: &[CausalStep],
        trigger_element: Option<&Element>,
        trigger_action: Option<&RetriggerAction>,
        retry_expect_extern: Option<&str>,
        triggered_by_user: bool,
        direct_user_refresh: bool,
        prior_typed_inputs: &BTreeMap<String, (Element, String)>,
    ) {
        if self.options.only_mutations && matches!(call.target, PendingTarget::Read(_)) {
            return;
        }

        let plan = self.built.loaded_plan();
        let ext_name = extern_name(plan, call.ext);
        let entry_point = dispatched.entry_point_name();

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
        let mut settled_failures: Vec<(
            usize,
            &'static str,
            Vec<String>,
            StandaloneSession<'_>,
            StandaloneSession<'_>,
            NextTimes,
        )> = Vec::new();
        let mut silent_candidates: Vec<(
            &'static str,
            Vec<String>,
            ExploreCategory,
            ReadScreenState,
        )> = Vec::new();
        let retry_policy = match call.target {
            PendingTarget::Read(rid) => plan.tables().reads.get(rid.index()).and_then(|row| row.retry),
            PendingTarget::Mutation(_) => None,
        };
        let initial_read_state = match call.target {
            PendingTarget::Read(rid) => dispatched
                .record()
                .and_then(|r| r.reads().get(rid.index()))
                .map(|rec| (rec.retry_attempts, rec.out_for.clone())),
            PendingTarget::Mutation(_) => None,
        };
        let mut budget_exhausted = false;
        for (code_idx, code_name) in [(0usize, "offline"), (1usize, "timeout")] {
            if !self.try_consume_branch() {
                budget_exhausted = true;
                break;
            }
            let prev_fired = snapshot_task_fired(dispatched);
            let mut branch = dispatched.clone();
            if branch.fail_call(call.ext, code_idx, "", "").is_err() {
                continue;
            }
            self.observe_tasks(&branch, step_line, &prev_fired);
            let fail_step = format!("{ext_name} fails \"{code_name}\"");
            let mut fail_steps = vec![fail_step.clone()];
            let mut last_dispatched = dispatched.clone();
            let mut branch_times = dispatched_times.clone();

            // For retry-configured resources, walk virtual-clock backoff
            // deadlines and fail each retry attempt of THIS logical generation
            // (bounded by the original policy's remaining attempts) through
            // exhaustion so silent-failure detection and follow-up exploration
            // judge true post-exhaustion UI rather than the intermediate
            // backoff-pending state.
            let mut retry_superseded = false;
            let mut retry_unrepresentable = false;
            if let (
                PendingTarget::Read(rid),
                Some(policy),
                Some((initial_attempts, orig_args)),
            ) = (call.target, retry_policy, initial_read_state.as_ref())
            {
                let max_retries = usize::from(policy.max_attempts.saturating_sub(*initial_attempts));
                let mut expected_attempt = initial_attempts.saturating_add(1);
                for _ in 0..max_retries {
                    if branch.ended().is_some() {
                        break;
                    }
                    let Some(rec_before_clock) =
                        branch.record().and_then(|r| r.reads().get(rid.index()))
                    else {
                        retry_superseded = true;
                        break;
                    };
                    let Some(due) = rec_before_clock.retry_at else {
                        break;
                    };
                    if rec_before_clock.retry_attempts != expected_attempt
                        || &rec_before_clock.retry_for != orig_args
                    {
                        retry_superseded = true;
                        break;
                    }
                    let now = branch.clock();
                    let delta_ms = due.0.saturating_sub(now.0);
                    let Some((step_ms, duration_lit)) = format_clock_delta(delta_ms) else {
                        self.mark_truncated("retry_clock_limit");
                        retry_unrepresentable = true;
                        break;
                    };
                    let prev_retry_fired = snapshot_task_fired(&branch);
                    if branch.clock_by(&mut branch_times, step_ms).is_err() {
                        self.mark_truncated("retry_clock_limit");
                        retry_unrepresentable = true;
                        break;
                    }
                    self.observe_tasks(&branch, step_line, &prev_retry_fired);
                    fail_steps.push(format!("clock + {duration_lit}"));
                    if branch.ended().is_some() {
                        break;
                    }
                    let Some(rec_after_clock) =
                        branch.record().and_then(|r| r.reads().get(rid.index()))
                    else {
                        retry_superseded = true;
                        break;
                    };
                    let Some(retry_call_id) = rec_after_clock.out else {
                        // A clock-driven task or condition canceled the read before retry dispatch.
                        retry_superseded = true;
                        break;
                    };
                    if rec_after_clock.retry_at.is_some()
                        || rec_after_clock.retry_attempts != expected_attempt
                        || &rec_after_clock.retry_for != orig_args
                        || &rec_after_clock.out_for != orig_args
                    {
                        // A periodic task (e.g. `refresh`) or argument change superseded this
                        // retry generation with a fresh request; stop walking.
                        retry_superseded = true;
                        break;
                    }
                    if branch.oldest_out(call.ext) != Some(retry_call_id) {
                        // Another resource sharing the same source has an older pending call,
                        // so `fail_call(call.ext, ...)` cannot represent settling this retry.
                        self.skipped_non_oldest = self.skipped_non_oldest.saturating_add(1);
                        retry_unrepresentable = true;
                        break;
                    }
                    last_dispatched = branch.clone();
                    let prev_fail_fired = snapshot_task_fired(&branch);
                    if branch.fail_call(call.ext, code_idx, "", "").is_err() {
                        retry_unrepresentable = true;
                        break;
                    }
                    self.observe_tasks(&branch, step_line, &prev_fail_fired);
                    fail_steps.push(fail_step.clone());
                    expected_attempt = expected_attempt.saturating_add(1);
                }
            }

            if let Some(Ending::Fault(fault_code)) = branch.ended() {
                self.record_fault_finding(
                    call,
                    depth,
                    step_line,
                    &entry_point,
                    &ext_name,
                    &format!("fails \"{code_name}\""),
                    call_trigger,
                    vec![code_name.to_owned()],
                    prefix_lines,
                    branch_path,
                    causal_steps,
                    &fail_steps,
                    fault_code,
                );
                continue;
            }
            if retry_unrepresentable || retry_superseded {
                continue;
            }
            match call.target {
                PendingTarget::Mutation(_) => {
                    if is_silent_transport_failure(&last_dispatched, &branch, call.target) {
                        silent_candidates.push((
                            code_name,
                            fail_steps.clone(),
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
                        if is_silent_transport_failure(&last_dispatched, &branch, call.target) {
                            silent_candidates.push((
                                code_name,
                                fail_steps.clone(),
                                ExploreCategory::BlockingReadFailure,
                                screen_state,
                            ));
                        }
                    } else if read_advisory_eligible
                        && is_silent_transport_failure(&last_dispatched, &branch, call.target)
                    {
                        silent_candidates.push((
                            code_name,
                            fail_steps.clone(),
                            ExploreCategory::QuietBackgroundRead,
                            screen_state,
                        ));
                    }
                }
            }
            settled_failures.push((
                code_idx,
                code_name,
                fail_steps,
                last_dispatched,
                branch,
                branch_times,
            ));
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
            for &(code_name, ref fail_steps, cat, screen_state) in &silent_candidates {
                if cat != category {
                    continue;
                }
                let repro = format_repro_test(
                    &format!("explore: {} — {ext_name} fails {code_name}", self.test.name),
                    &self.test.settings,
                    &self.person_suffix,
                    prefix_lines,
                    fail_steps,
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
            let causal_path =
                format_causal_path(branch_path, &format!("{ext_name} fails {codes_str}"));
            self.findings.push(ExploreFinding {
                test: self.test.name.clone(),
                file: self.test.file.clone(),
                line: step_line,
                depth,
                entry_point: entry_point.clone(),
                causal_path,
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
            self.mark_currently_armed_blocked(dispatched, step_line);
            return;
        }

        // Explore follow-up calls dispatched by `else` handlers or post-exhaustion
        // `when failed(...)` reads up to `max_depth`, preserving the complete
        // retry clock/failure history and advanced timing state. Identify
        // follow-up calls relative to `last_dispatched` (the final retry
        // dispatch) so unrelated timer calls started during backoff are not
        // misattributed as recovery calls.
        for (code_idx, _, fail_steps, last_dispatched, branch, branch_times) in &settled_failures {
            let branch_before_ids: BTreeSet<u64> = collect_pending_calls(last_dispatched)
                .into_iter()
                .map(|c| c.id.counter)
                .collect();
            self.explore_followup_calls(
                last_dispatched,
                branch,
                branch_times,
                &branch_before_ids,
                depth,
                step_idx,
                step_line,
                prefix_lines,
                call_checked_prefix,
                branch_path,
                causal_steps,
                fail_steps,
                CausalStep::Fail(ext_name.clone(), *code_idx, String::new(), String::new()),
                trigger_element,
                Some(retry_expect_extern.unwrap_or(ext_name.as_str())),
                prior_typed_inputs,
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
                            &self.person_suffix,
                            call_checked_prefix,
                            &extra,
                        );
                        if verify_failing_repro(self.built, &repro, self.compile_repro) {
                            let category = ExploreCategory::DuplicateCallWhilePending;
                            let causal_path = format_causal_path(
                                branch_path,
                                &format!("tap {target_text} while {ext_name} pending"),
                            );
                            self.findings.push(ExploreFinding {
                                test: self.test.name.clone(),
                                file: self.test.file.clone(),
                                line: step_line,
                                depth,
                                entry_point: entry_point.clone(),
                                causal_path,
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
            for (_, code_name, fail_steps, _, settled, _) in &settled_failures {
                if let Some(hit) = self.probe_retry_stuck_candidate(
                    dispatched,
                    settled,
                    &before_ids,
                    &ext_name,
                    expect_ext,
                    call_checked_prefix,
                    el,
                    fail_steps,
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
                    &entry_point,
                    &ext_name,
                    branch_path,
                    causal_steps,
                    el,
                    "transport",
                    stuck_verified,
                );
            }
        }

        // 4. Interleaving probes while pending (dismissal/back/Escape, arg-change,
        //    and virtual clock advance across armed task deadlines) + late settlement.
        if depth == 0 {
            let orig_args: Vec<Value> = dispatched
                .call_args
                .get(&call.id.counter)
                .cloned()
                .unwrap_or_default();
            let origin_actions = self
                .promoted_origin_actions
                .get(&call.id.counter)
                .cloned()
                .unwrap_or_else(|| {
                    self.test
                        .steps
                        .get(step_idx)
                        .map(|written| {
                            origin_actions_for_step(
                                plan,
                                pre_dispatch,
                                dispatched,
                                &written.act,
                                call.target,
                                call.ext,
                            )
                        })
                        .unwrap_or_default()
                });

            self.probe_dismissal_interleavings(
                pre_dispatch,
                dispatched,
                call,
                depth,
                step_line,
                &entry_point,
                &ext_name,
                call_trigger,
                prefix_lines,
                branch_path,
                causal_steps,
            );

            self.probe_arg_change_interleavings(
                pre_dispatch,
                dispatched,
                call,
                depth,
                step_idx,
                step_line,
                &entry_point,
                &ext_name,
                call_trigger,
                prefix_lines,
                branch_path,
                causal_steps,
                trigger_element,
                trigger_action,
                &origin_actions,
                prior_typed_inputs,
                &orig_args,
            );

            self.probe_clock_advance_interleavings(
                pre_dispatch,
                dispatched,
                dispatched_times,
                call,
                depth,
                step_line,
                &entry_point,
                &ext_name,
                call_trigger,
                prefix_lines,
                branch_path,
                causal_steps,
                trigger_action,
                &origin_actions,
                &orig_args,
            );
        }

        // 5. Bounded enum outcomes (and bounded depth recursion + canceled recovery probe).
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
                let prev_fired = snapshot_task_fired(dispatched);
                let mut enum_branch = dispatched.clone();
                if enum_branch
                    .reply_raw(call.id, Reply::Value(outcome.fields.clone()))
                    .is_err()
                {
                    continue;
                }
                self.observe_tasks(&enum_branch, step_line, &prev_fired);
                let answer_step = format!("{ext_name} answers {}", outcome.answer_line_args);
                if let Some(Ending::Fault(fault_code)) = enum_branch.ended() {
                    self.record_fault_finding(
                        call,
                        depth,
                        step_line,
                        &entry_point,
                        &ext_name,
                        &outcome.summary,
                        call_trigger,
                        Vec::new(),
                        prefix_lines,
                        branch_path,
                        causal_steps,
                        &[answer_step],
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
                        std::slice::from_ref(&answer_step),
                        "canceled",
                    )
                {
                    self.record_stuck_finding(
                        call,
                        depth,
                        step_line,
                        &entry_point,
                        &ext_name,
                        branch_path,
                        causal_steps,
                        el,
                        &format!("canceled:{}", outcome.summary),
                        vec![hit],
                    );
                }

                // Depth recursion into any new pending calls triggered by this outcome.
                self.explore_followup_calls(
                    dispatched,
                    &enum_branch,
                    dispatched_times,
                    &before_ids,
                    depth,
                    step_idx,
                    step_line,
                    prefix_lines,
                    call_checked_prefix,
                    branch_path,
                    causal_steps,
                    std::slice::from_ref(&answer_step),
                    CausalStep::ReplyFields(ext_name.clone(), outcome.fields),
                    trigger_element,
                    Some(expect_ext),
                    prior_typed_inputs,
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

    let prescan = prescan_story(built, test, &source_lines)?;
    let person_suffix = extract_test_person_suffix(source, test);

    let mut driver = StepDriver::start(plan, &built.names, test).ok()?;
    let unasserted_start_sends: BTreeSet<String> = driver
        .session
        .sends_made
        .iter()
        .map(|sent| extern_name(plan, sent.send))
        .collect();
    let mut explorer = StoryExplorer {
        built,
        test,
        source,
        source_lines: &source_lines,
        person_suffix,
        prefix_end_line: test.span.start.line,
        unasserted_start_sends,
        unasserted_send_lines: BTreeMap::new(),
        promoted_origin_actions: BTreeMap::new(),
        options,
        compile_repro,
        story_answered_externs: prescan.story_answered_externs,
        story_answer_samples: prescan.story_answer_samples,
        call_replies: prescan.call_replies,
        extern_replies: prescan.extern_replies,
        observed_armed_tasks: prescan.observed_armed_tasks,
        fired_tasks: prescan.fired_tasks,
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
    let mut queued_origin_actions: BTreeMap<usize, VecDeque<BTreeSet<ActionId>>> = BTreeMap::new();
    let mut causal_steps: Vec<CausalStep> = Vec::new();
    let mut prior_typed_inputs: BTreeMap<String, (Element, String)> = BTreeMap::new();

    for (step_idx, written) in test.steps.iter().enumerate() {
        let pre_dispatch = driver.session.clone();
        let before_calls_len = driver.session.calls_made.len();
        let before_sends_len = driver.session.sends_made.len();
        if driver.run_step(test, step_idx).is_err() {
            // Only passing stories are explored (callers normally run tests first).
            return None;
        }
        if let Act::Type {
            element,
            typed: Typed::Text(text),
        } = &written.act
        {
            prior_typed_inputs.insert(
                format_element_target(element),
                (element.clone(), text.clone()),
            );
        }
        if let Some(step) = causal_step_of(plan, step_idx, &written.act) {
            causal_steps.push(step);
        }
        match &written.act {
            Act::ExpectCalled { ext, .. } | Act::ExpectNotCalled { ext, .. } => {
                unasserted_call_lines.remove(&extern_name(plan, *ext));
            }
            Act::ExpectSent { send, .. } | Act::ExpectNotSent { send, .. } => {
                let name = extern_name(plan, *send);
                explorer.unasserted_start_sends.remove(&name);
                explorer.unasserted_send_lines.remove(&name);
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
        if let Some(added) = driver.session.sends_made.get(before_sends_len..) {
            let mut seen_this_step = BTreeSet::new();
            for sent in added {
                let name = extern_name(plan, sent.send);
                if seen_this_step.insert(name.clone()) {
                    explorer
                        .unasserted_send_lines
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

        // Track FIFO originating actions across `queue` mutation enqueue and
        // promotion steps so promoted calls retain the action that enqueued them.
        if let Some(r_after) = driver.session.record() {
            let pre_muts = pre_dispatch.record().map(Record::mutations);
            let t = plan.tables();
            for (mid_idx, after_m) in r_after.mutations().iter().enumerate() {
                let pre_m = pre_muts.and_then(|ms| ms.get(mid_idx));
                let pre_waiting = pre_m.map_or(&[][..], |m| m.waiting.as_slice());
                let pre_out_settled = pre_m.is_some_and(|m| {
                    m.out
                        .iter()
                        .any(|o| !after_m.out.iter().any(|a| a.id == o.id))
                });
                let settled_clears = pre_out_settled
                    && t.mutations.get(mid_idx).is_some_and(|row| {
                        let handler = match &written.act {
                            Act::Reply { .. } => row.then,
                            Act::Fail { .. } => row.else_action,
                            _ => None,
                        };
                        handler
                            .and_then(|aid| t.actions.get(aid.index()))
                            .and_then(|act_row| t.body(act_row.body))
                            .is_some_and(|body| {
                                body.iter().any(|instr| {
                                    matches!(
                                        instr,
                                        Instr::ClearMutation(m) if m.index() == mid_idx
                                    )
                                })
                            })
                    });

                let mut promoted: usize = 0;
                if settled_clears {
                    queued_origin_actions.remove(&mid_idx);
                } else if pre_out_settled
                    && let Some(front) = pre_waiting.first()
                    && after_m
                        .waiting
                        .get(..pre_waiting.len().saturating_sub(1))
                        == pre_waiting.get(1..)
                    && let Some(promoted_call) = new_calls.iter().find(|c| {
                        matches!(c.target, PendingTarget::Mutation(m) if m.index() == mid_idx)
                            && one_declaration(plan, c.ext, front.ext)
                            && driver
                                .session
                                .call_args
                                .get(&c.id.counter)
                                .map(Vec::as_slice)
                                == Some(front.arguments.as_slice())
                    })
                {
                    promoted = 1;
                    if let Some(orig) = queued_origin_actions
                        .get_mut(&mid_idx)
                        .and_then(VecDeque::pop_front)
                    {
                        explorer
                            .promoted_origin_actions
                            .insert(promoted_call.id.counter, orig);
                    }
                }

                if after_m.out.is_empty() && after_m.waiting.is_empty() {
                    queued_origin_actions.remove(&mid_idx);
                } else {
                    let survived = if settled_clears {
                        0
                    } else {
                        pre_waiting.len().saturating_sub(promoted)
                    };
                    if let Some(newly_queued) = after_m.waiting.get(survived..)
                        && let Ok(mid_raw) = u32::try_from(mid_idx)
                    {
                        for w in newly_queued {
                            let orig = origin_actions_for_step(
                                plan,
                                &pre_dispatch,
                                &driver.session,
                                &written.act,
                                PendingTarget::Mutation(MutationId(mid_raw)),
                                w.ext,
                            );
                            queued_origin_actions
                                .entry(mid_idx)
                                .or_default()
                                .push_back(orig);
                        }
                    }
                }
            }
        }

        if new_calls.is_empty() {
            continue;
        }
        explorer.prefix_end_line = written.span.end.line;

        let trigger_element = match &written.act {
            Act::Tap(el) | Act::Press(el) => Some(el),
            _ => None,
        };
        let trigger_action = match &written.act {
            Act::Tap(el) | Act::Press(el) => Some(RetriggerAction::Tap(el.clone())),
            Act::Type {
                element,
                typed: Typed::Enter,
            } => Some(RetriggerAction::TypeEnter(element.clone())),
            Act::Type {
                element,
                typed: Typed::Text(text),
            } => Some(RetriggerAction::TypeText {
                element: element.clone(),
                text: text.clone(),
            }),
            Act::Select { element, value } => Some(RetriggerAction::Select {
                element: element.clone(),
                value: value.clone(),
            }),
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
        let dispatched_times = driver.times.clone();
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
                &pre_dispatch,
                &dispatched,
                &dispatched_times,
                call,
                0,
                step_idx,
                written.span.start.line,
                &prefix_lines,
                &call_checked_prefix,
                &[],
                &causal_steps,
                trigger_element,
                trigger_action.as_ref(),
                None,
                triggered_by_user,
                triggered_by_user,
                &prior_typed_inputs,
            );
        }
    }

    let mut coverage_gaps = Vec::new();
    for (task_idx, armed) in &explorer.observed_armed_tasks {
        if explorer.fired_tasks.contains(task_idx) {
            continue;
        }
        let reason = if armed.blocked_by_budget {
            "armed task never fired within max_branches budget".to_owned()
        } else if let Some(ref trunc) = explorer.truncation_reason {
            format!("armed task never fired (exploration truncated: {trunc})")
        } else {
            "armed task remained armed without firing during story or bounded exploration"
                .to_owned()
        };
        coverage_gaps.push(ExploreCoverageGap {
            test: test.name.clone(),
            file: test.file.clone(),
            line: armed.first_line,
            task: armed.task_name.clone(),
            kind: "unfired_armed_task".to_owned(),
            due_ms: armed.due_ms,
            reason,
        });
    }

    let attempt_count = driver.session.dispatched_calls.len();
    let logical_calls = driver
        .session
        .dispatched_calls
        .iter()
        .filter(|(_, is_retry)| !*is_retry)
        .count();

    Some(StoryExploreReport {
        test: test.name.clone(),
        file: test.file.clone(),
        explored_branches: explorer.explored_branches,
        skipped_non_oldest: explorer.skipped_non_oldest,
        logical_calls,
        attempt_count,
        truncated: explorer.truncated,
        truncation_reason: explorer.truncation_reason,
        findings: explorer.findings,
        coverage_gaps,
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
            report.total_logical_calls = report
                .total_logical_calls
                .saturating_add(story.logical_calls);
            report.total_attempt_count = report
                .total_attempt_count
                .saturating_add(story.attempt_count);
            report.any_truncated |= story.truncated;
            report.findings.extend(story.findings.iter().cloned());
            report
                .coverage_gaps
                .extend(story.coverage_gaps.iter().cloned());
            report.stories.push(story);
        }
    }
    report.groups = build_finding_groups(&report.findings);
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
