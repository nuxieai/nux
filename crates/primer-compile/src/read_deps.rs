//! Independent server-read dependency analysis & structured advisories (`#10`).
//!
//! Identifies maximal contiguous groups of `>= 2` data-independent `source`
//! reads inside `export operation` bodies and `send ... needs server` /
//! `source ... needs server` step bodies (strictly excluding publish-time
//! `nuxie/media` steps and `Checked::media_only_steps`).
//!
//! Results are surfaced exclusively as non-blocking structured advisories
//! (`Checked::server_read_advisories`, `nux check --advisories`, `nux ask`, and
//! JSON `advisories.independent_server_reads`). They are intentionally NOT part
//! of `warnings::ALL` (respecting the `warnings.rs` admission rule, since Primer
//! has no parallel-read syntax yet) and never reorder execution.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::capabilities::{CoreCapability, DeclaredNeeds};
use crate::check::meter::Meter;
use crate::check::operations::CheckedOpStep;
use crate::checked::{Argument, Expr, ExprKind, Read, Step, StepsDecl};
use crate::render::json_string;
use crate::syntax::Span;

/// Kind of container hosting a detected group of independent server reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ServerReadContainerKind {
    Operation,
    ServerSend,
    ServerSource,
}

impl ServerReadContainerKind {
    /// Canonical lowercase JSON and display tag for this container kind.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Operation => "operation",
            Self::ServerSend => "server_send",
            Self::ServerSource => "server_source",
        }
    }
}

/// One read call participating in a [`ServerReadGroup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerReadCall {
    /// Declared extern name as written at its declaration.
    pub name: String,
    /// Library specifier (`"app/analytics"`, `"app/products"`, etc.) when imported
    /// from a library; `None` for app-local server declarations.
    pub library: Option<String>,
    /// Source span of the call step inside its container.
    pub span: Span,
    /// 0-based indices into the enclosing group's `calls` that this call
    /// transitively depends on (always empty for a `data_independent` group).
    pub depends_on: Vec<usize>,
    /// `true` when the callee is declared as a read-only `source` (`ext.source == true`).
    pub read_only: bool,
    /// Canonical sorted capability names declared on the callee's `needs` clause.
    pub needs: Vec<String>,
}

/// A maximal contiguous group of `>= 2` data-independent `source` calls between
/// mutation or control-flow barriers.
///
/// Separates static data independence from future parallel-execution eligibility
/// (`read_only_verified` and `authorization_compatible`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerReadGroup {
    /// Source file path (without `.pr` inside `Checked`, resolved by CLI formatters).
    pub file: String,
    pub container_kind: ServerReadContainerKind,
    pub container_name: String,
    /// Source span from the first call in the group through the last call.
    pub span: Span,
    pub calls: Vec<ServerReadCall>,
    pub data_independent: bool,
    pub read_only_verified: bool,
    pub authorization_compatible: bool,
    pub eligible_for_future_parallelism: bool,
    pub reason: String,
}

/// Metadata supplied by the checker for one resolved `ExternId`.
#[derive(Clone, Copy)]
pub(crate) struct ExternMeta<'a> {
    pub(crate) name: &'a str,
    pub(crate) library: Option<&'a str>,
    pub(crate) source: bool,
    pub(crate) needs: Option<&'a DeclaredNeeds>,
}

struct PendingRead {
    call: ServerReadCall,
    auth_compatible: bool,
    auth_incompat_reason: Option<&'static str>,
}

struct GroupCollector<'a> {
    file: &'a str,
    container_kind: ServerReadContainerKind,
    container_name: &'a str,
    extern_meta: &'a dyn Fn(usize) -> Option<ExternMeta<'a>>,
    meter: &'a Meter,
    groups: Vec<ServerReadGroup>,
}

impl<'a> GroupCollector<'a> {
    fn flush(&mut self, pending: &mut Vec<PendingRead>, pending_locals: &mut BTreeSet<usize>) {
        if self.meter.out() {
            pending.clear();
            pending_locals.clear();
            return;
        }
        if pending.len() >= 2 {
            let first_span = pending.first().map_or(Span::default(), |c| c.call.span);
            let last_span = pending.last().map_or(first_span, |c| c.call.span);
            let span = Span::new(first_span.start, last_span.end);
            let data_independent = true;
            let read_only_verified = pending.iter().all(|c| c.call.read_only);
            let authorization_compatible = pending.iter().all(|c| c.auth_compatible);
            let eligible_for_future_parallelism =
                data_independent && read_only_verified && authorization_compatible;

            let mut names = String::new();
            let mut incompat_reasons: BTreeSet<&'static str> = BTreeSet::new();
            let mut calls = Vec::with_capacity(pending.len());
            for (idx, item) in pending.drain(..).enumerate() {
                if idx > 0 {
                    names.push_str(", ");
                }
                names.push_str(&item.call.name);
                if let Some(why) = item.auth_incompat_reason {
                    incompat_reasons.insert(why);
                }
                calls.push(item.call);
            }
            let count = calls.len();
            let reason = if eligible_for_future_parallelism {
                format!(
                    "{count} contiguous data-independent read-only source calls ({names}) with compatible declared capabilities"
                )
            } else {
                let mut why_list = String::new();
                for (idx, why) in incompat_reasons.into_iter().enumerate() {
                    if idx > 0 {
                        why_list.push_str("; ");
                    }
                    why_list.push_str(why);
                }
                if why_list.is_empty() {
                    format!(
                        "{count} contiguous data-independent source calls ({names}), not verified eligible for future parallelism"
                    )
                } else {
                    format!(
                        "{count} contiguous data-independent read-only source calls ({names}), not eligible for future parallelism ({why_list})"
                    )
                }
            };
            self.groups.push(ServerReadGroup {
                file: self.file.to_owned(),
                container_kind: self.container_kind,
                container_name: self.container_name.to_owned(),
                span,
                calls,
                data_independent,
                read_only_verified,
                authorization_compatible,
                eligible_for_future_parallelism,
                reason,
            });
        } else {
            pending.clear();
        }
        pending_locals.clear();
    }

    fn record_extern_call(
        &mut self,
        span: Span,
        local: usize,
        ext_idx: usize,
        arguments: &[Argument],
        local_deps: &mut BTreeMap<usize, BTreeSet<usize>>,
        pending: &mut Vec<PendingRead>,
        pending_locals: &mut BTreeSet<usize>,
    ) {
        let mut arg_deps = collect_args_deps(arguments, local_deps, self.meter);
        let Some(meta) = (self.extern_meta)(ext_idx) else {
            self.flush(pending, pending_locals);
            arg_deps.insert(local);
            local_deps.insert(local, arg_deps);
            return;
        };
        if !meta.source {
            // Mutating `send` call is a hard ordering barrier.
            self.flush(pending, pending_locals);
            arg_deps.insert(local);
            local_deps.insert(local, arg_deps);
            return;
        }
        let depends_on_pending = arg_deps.iter().any(|dep| pending_locals.contains(dep));
        if depends_on_pending {
            self.flush(pending, pending_locals);
        }
        let (auth_compatible, auth_incompat_reason) = check_authorization(meta.needs);
        let needs = canonical_needs(meta.needs);
        pending.push(PendingRead {
            call: ServerReadCall {
                name: meta.name.to_owned(),
                library: meta.library.map(str::to_owned),
                span,
                depends_on: Vec::new(),
                read_only: true,
                needs,
            },
            auth_compatible,
            auth_incompat_reason,
        });
        pending_locals.insert(local);
        arg_deps.insert(local);
        local_deps.insert(local, arg_deps);
    }

    fn walk_operation_steps(
        &mut self,
        steps: &[CheckedOpStep],
        local_deps: &mut BTreeMap<usize, BTreeSet<usize>>,
    ) {
        let mut pending: Vec<PendingRead> = Vec::new();
        let mut pending_locals: BTreeSet<usize> = BTreeSet::new();

        for step in self.meter.each(steps) {
            match step {
                CheckedOpStep::Call {
                    span,
                    local,
                    ext,
                    arguments,
                } => {
                    self.record_extern_call(
                        *span,
                        *local,
                        *ext,
                        arguments,
                        local_deps,
                        &mut pending,
                        &mut pending_locals,
                    );
                }
                CheckedOpStep::Let { local, value } => {
                    let deps = collect_expr_deps(value, local_deps, self.meter);
                    local_deps.insert(*local, deps);
                }
                CheckedOpStep::If {
                    condition: _,
                    then,
                    otherwise,
                } => {
                    self.flush(&mut pending, &mut pending_locals);
                    if !self.meter.charge(local_deps.len()) {
                        return;
                    }
                    let mut then_deps = local_deps.clone();
                    self.walk_operation_steps(then, &mut then_deps);
                    if let Some(other) = otherwise {
                        if !self.meter.charge(local_deps.len()) {
                            return;
                        }
                        let mut else_deps = local_deps.clone();
                        self.walk_operation_steps(other, &mut else_deps);
                    }
                }
                CheckedOpStep::MatchOption {
                    subject,
                    none_steps,
                    some_local,
                    some_steps,
                } => {
                    self.flush(&mut pending, &mut pending_locals);
                    let subj_deps = collect_expr_deps(subject, local_deps, self.meter);
                    if !self.meter.charge(local_deps.len()) {
                        return;
                    }
                    let mut none_deps = local_deps.clone();
                    self.walk_operation_steps(none_steps, &mut none_deps);
                    if !self.meter.charge(local_deps.len()) {
                        return;
                    }
                    let mut some_deps = local_deps.clone();
                    if let Some(loc) = some_local {
                        some_deps.insert(*loc, subj_deps);
                    }
                    self.walk_operation_steps(some_steps, &mut some_deps);
                }
                CheckedOpStep::MatchEnum { subject: _, cases } => {
                    self.flush(&mut pending, &mut pending_locals);
                    for (_, case_steps) in self.meter.each(cases) {
                        if !self.meter.charge(local_deps.len()) {
                            return;
                        }
                        let mut branch_deps = local_deps.clone();
                        self.walk_operation_steps(case_steps, &mut branch_deps);
                    }
                }
                CheckedOpStep::MatchTaggedEnum { subject, cases, .. } => {
                    self.flush(&mut pending, &mut pending_locals);
                    let subj_deps = collect_expr_deps(subject, local_deps, self.meter);
                    for (_, binding_locals, case_steps) in self.meter.each(cases) {
                        if !self.meter.charge(local_deps.len()) {
                            return;
                        }
                        let mut branch_deps = local_deps.clone();
                        for &loc in self.meter.each(binding_locals) {
                            branch_deps.insert(loc, subj_deps.clone());
                        }
                        self.walk_operation_steps(case_steps, &mut branch_deps);
                    }
                }
                CheckedOpStep::MatchOpen { subject: _, cases } => {
                    self.flush(&mut pending, &mut pending_locals);
                    for (_, case_steps) in self.meter.each(cases) {
                        if !self.meter.charge(local_deps.len()) {
                            return;
                        }
                        let mut branch_deps = local_deps.clone();
                        self.walk_operation_steps(case_steps, &mut branch_deps);
                    }
                }
                CheckedOpStep::Return { .. } => {
                    self.flush(&mut pending, &mut pending_locals);
                }
            }
        }
        self.flush(&mut pending, &mut pending_locals);
    }

    fn walk_server_steps(
        &mut self,
        decl: &StepsDecl,
        steps: &[Step],
        local_deps: &mut BTreeMap<usize, BTreeSet<usize>>,
    ) {
        let mut pending: Vec<PendingRead> = Vec::new();
        let mut pending_locals: BTreeSet<usize> = BTreeSet::new();

        for step in self.meter.each(steps) {
            match step {
                Step::SendInto {
                    span,
                    mutation,
                    ext,
                    arguments,
                } => {
                    let Some(waits) = decl.awaited.get(*mutation) else {
                        self.flush(&mut pending, &mut pending_locals);
                        continue;
                    };
                    if waits.media_asset.is_some() {
                        // Publish-time resolved media step: not a runtime server read
                        // and not a mutating barrier; propagate pure argument deps.
                        let deps = collect_args_deps(arguments, local_deps, self.meter);
                        local_deps.insert(waits.local, deps);
                        continue;
                    }
                    self.record_extern_call(
                        *span,
                        waits.local,
                        ext.0,
                        arguments,
                        local_deps,
                        &mut pending,
                        &mut pending_locals,
                    );
                }
                Step::Let { local, value, .. } => {
                    let deps = collect_expr_deps(value, local_deps, self.meter);
                    local_deps.insert(*local, deps);
                }
                Step::If {
                    then, otherwise, ..
                } => {
                    self.flush(&mut pending, &mut pending_locals);
                    if !self.meter.charge(local_deps.len()) {
                        return;
                    }
                    let mut then_deps = local_deps.clone();
                    self.walk_server_steps(decl, then, &mut then_deps);
                    if let Some(other) = otherwise {
                        if !self.meter.charge(local_deps.len()) {
                            return;
                        }
                        let mut else_deps = local_deps.clone();
                        self.walk_server_steps(decl, other, &mut else_deps);
                    }
                }
                Step::Match { subject, cases, .. } => {
                    self.flush(&mut pending, &mut pending_locals);
                    let subj_deps = collect_expr_deps(subject, local_deps, self.meter);
                    for case in self.meter.each(cases) {
                        if !self.meter.charge(local_deps.len()) {
                            return;
                        }
                        let mut case_deps = local_deps.clone();
                        for &(loc, _) in self.meter.each(&case.bindings) {
                            case_deps.insert(loc, subj_deps.clone());
                        }
                        self.walk_server_steps(decl, &case.steps, &mut case_deps);
                    }
                }
                Step::Send { .. }
                | Step::Assign { .. }
                | Step::Request { .. }
                | Step::Clear { .. }
                | Step::Action { .. }
                | Step::Prop { .. }
                | Step::Refresh { .. }
                | Step::Fire { .. }
                | Step::Haptic { .. } => {
                    // Mutating send or other effectful step: hard barrier.
                    self.flush(&mut pending, &mut pending_locals);
                }
            }
        }
        self.flush(&mut pending, &mut pending_locals);
    }
}

fn canonical_needs(needs: Option<&DeclaredNeeds>) -> Vec<String> {
    let Some(needs) = needs else {
        return Vec::new();
    };
    let mut set = BTreeSet::new();
    for (_, cap) in &needs.core {
        set.insert(cap.as_str().to_owned());
    }
    for pat in &needs.domain {
        set.insert(pat.pattern.clone());
    }
    set.into_iter().collect()
}

fn check_authorization(needs: Option<&DeclaredNeeds>) -> (bool, Option<&'static str>) {
    let Some(needs) = needs else {
        return (false, Some("unclassified effects (missing `needs` clause)"));
    };
    if needs.requires_draft() {
        return (false, Some("requires `draft` scope"));
    }
    if needs.is_host_ui()
        || needs.has_core(CoreCapability::Ui)
        || needs.has_core(CoreCapability::Client)
    {
        return (false, Some("requires UI/client side effects"));
    }
    if needs.first_param_pattern().is_some() {
        return (false, Some("uses parameterized capability template"));
    }
    (true, None)
}

fn collect_args_deps(
    arguments: &[Argument],
    local_deps: &BTreeMap<usize, BTreeSet<usize>>,
    meter: &Meter,
) -> BTreeSet<usize> {
    let mut deps = BTreeSet::new();
    for arg in meter.each(arguments) {
        collect_expr_deps_into(&arg.value, local_deps, meter, &mut deps);
    }
    deps
}

fn collect_expr_deps(
    expr: &Expr,
    local_deps: &BTreeMap<usize, BTreeSet<usize>>,
    meter: &Meter,
) -> BTreeSet<usize> {
    let mut deps = BTreeSet::new();
    collect_expr_deps_into(expr, local_deps, meter, &mut deps);
    deps
}

fn collect_expr_deps_into(
    root: &Expr,
    local_deps: &BTreeMap<usize, BTreeSet<usize>>,
    meter: &Meter,
    out: &mut BTreeSet<usize>,
) {
    let mut stack: Vec<&Expr> = vec![root];
    while let Some(node) = stack.pop() {
        if !meter.charge(1) {
            return;
        }
        if let ExprKind::Read(Read::Parameter(loc) | Read::Let(loc)) = &node.kind
            && let Some(trans) = local_deps.get(loc)
        {
            for &dep in meter.each(trans.iter()) {
                out.insert(dep);
            }
            if meter.out() {
                return;
            }
        }
        node.each_part(&mut |child| stack.push(child));
    }
}

/// Analyzes one checked `export operation` body BEFORE lowering drops spans.
pub(crate) fn analyze_operation_steps<'a>(
    file: &'a str,
    op_name: &'a str,
    steps: &[CheckedOpStep],
    extern_meta: &'a dyn Fn(usize) -> Option<ExternMeta<'a>>,
    meter: &'a Meter,
) -> Vec<ServerReadGroup> {
    let mut collector = GroupCollector {
        file,
        container_kind: ServerReadContainerKind::Operation,
        container_name: op_name,
        extern_meta,
        meter,
        groups: Vec::new(),
    };
    let mut local_deps = BTreeMap::new();
    collector.walk_operation_steps(steps, &mut local_deps);
    if meter.out() {
        return Vec::new();
    }
    collector.groups
}

/// Analyzes one checked `send ... needs server` / `source ... needs server`
/// body AFTER publish-time media classification has populated `media_asset`.
pub(crate) fn analyze_server_steps<'a>(
    file: &'a str,
    container_kind: ServerReadContainerKind,
    container_name: &'a str,
    decl: &StepsDecl,
    extern_meta: &'a dyn Fn(usize) -> Option<ExternMeta<'a>>,
    meter: &'a Meter,
) -> Vec<ServerReadGroup> {
    let mut collector = GroupCollector {
        file,
        container_kind,
        container_name,
        extern_meta,
        meter,
        groups: Vec::new(),
    };
    let mut local_deps = BTreeMap::new();
    collector.walk_server_steps(decl, &decl.steps, &mut local_deps);
    if meter.out() {
        return Vec::new();
    }
    collector.groups
}

/// Sorts advisory groups deterministically by file, span, container kind, and name.
pub(crate) fn sort_groups(groups: &mut [ServerReadGroup]) {
    groups.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then_with(|| a.span.start.cmp(&b.span.start))
            .then_with(|| a.span.end.cmp(&b.span.end))
            .then_with(|| a.container_kind.cmp(&b.container_kind))
            .then_with(|| a.container_name.cmp(&b.container_name))
    });
}

fn write_span_json(out: &mut String, span: Span) {
    let _ = write!(
        out,
        "{{\"start\":{{\"line\":{},\"column\":{}}},\"end\":{{\"line\":{},\"column\":{}}}}}",
        span.start.line, span.start.column, span.end.line, span.end.column
    );
}

/// Appends one [`ServerReadGroup`] as a deterministic JSON object.
pub fn write_server_read_group_json(out: &mut String, group: &ServerReadGroup) {
    let _ = write!(
        out,
        "{{\"file\":{},\"container_kind\":{},\"container_name\":{},\"span\":",
        json_string(&group.file),
        json_string(group.container_kind.as_str()),
        json_string(&group.container_name),
    );
    write_span_json(out, group.span);
    out.push_str(",\"calls\":[");
    for (idx, call) in group.calls.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let lib_json = match &call.library {
            Some(lib) => json_string(lib),
            None => "null".to_owned(),
        };
        let _ = write!(
            out,
            "{{\"name\":{},\"library\":{},\"span\":",
            json_string(&call.name),
            lib_json,
        );
        write_span_json(out, call.span);
        out.push_str(",\"depends_on\":[");
        for (d_idx, dep) in call.depends_on.iter().enumerate() {
            if d_idx > 0 {
                out.push(',');
            }
            let _ = write!(out, "{dep}");
        }
        let _ = write!(out, "],\"read_only\":{},\"needs\":[", call.read_only);
        for (n_idx, cap) in call.needs.iter().enumerate() {
            if n_idx > 0 {
                out.push(',');
            }
            out.push_str(&json_string(cap));
        }
        out.push_str("]}");
    }
    let _ = write!(
        out,
        "],\"data_independent\":{},\"read_only_verified\":{},\"authorization_compatible\":{},\"eligible_for_future_parallelism\":{},\"reason\":{}}}",
        group.data_independent,
        group.read_only_verified,
        group.authorization_compatible,
        group.eligible_for_future_parallelism,
        json_string(&group.reason),
    );
}

/// Renders a slice of [`ServerReadGroup`] as a JSON array string (`[...]`).
pub fn server_read_groups_json(groups: &[ServerReadGroup]) -> String {
    let mut out = String::from("[");
    for (idx, group) in groups.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_server_read_group_json(&mut out, group);
    }
    out.push(']');
    out
}

/// Renders structured independent server-read advisories for human CLI output.
pub fn format_server_read_advisories_text(groups: &[ServerReadGroup]) -> String {
    if groups.is_empty() {
        return "advisories: no independent server-read groups found.\n".to_owned();
    }
    let mut out = String::new();
    let noun = if groups.len() == 1 { "group" } else { "groups" };
    let _ = writeln!(
        out,
        "advisories: {} independent server-read {noun} (non-blocking, informational):",
        groups.len()
    );
    for group in groups {
        let status = if group.eligible_for_future_parallelism {
            "eligible"
        } else {
            "not-eligible"
        };
        let _ = writeln!(
            out,
            "  {}:{} [{} {}] ({status}): {}",
            group.file,
            group.span.start.line,
            group.container_kind.as_str(),
            group.container_name,
            group.reason
        );
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use crate::{
        CatalogSpec, CheckOptions, ExternalPackages, ServerReadContainerKind, check,
        check_with_options,
    };

    const ANALYTICS_LIB: &str = "\
shape Overview
  mrr: number
  count: number

shape Churn
  voluntary: number

source overview(window_days: number): Overview  needs analytics.read
source subscriptionChurn(window_days: number): Churn  needs analytics.read
source draftPreview(window_days: number): Churn  needs analytics.read, draft
source dynamicRead(alias: string): Churn  needs <alias>.read
send recordAudit(window_days: number): Overview  needs analytics.write
";

    fn check_sandboxed(main_pr: &str) -> crate::checked::Checked {
        let external = ExternalPackages {
            prefixes: &["app"],
            modules: &[("app/analytics", ANALYTICS_LIB)],
            ..ExternalPackages::default()
        };
        check_with_options(
            &[("main.pr", main_pr)],
            CheckOptions {
                external,
                catalog: CatalogSpec::SANDBOXED,
                declared_capabilities: Some(&["analytics.read", "analytics.write", "billing.read"]),
                ..CheckOptions::default()
            },
            "main",
        )
        .unwrap_or_else(|r| panic!("expected clean check, got:\n{}", r.text(&[("main.pr", main_pr)])))
    }

    #[test]
    fn operation_detects_two_and_four_independent_reads() {
        let src = "\
use Overview, Churn, overview, subscriptionChurn from \"app/analytics\"

shape Summary
  mrr: number
  voluntary: number

export operation summarize_revenue_health(window_days: number): Summary  needs analytics.read
  let ov = overview(window_days=window_days)
  let ch = subscriptionChurn(window_days=window_days)
  Summary(mrr=ov.mrr, voluntary=ch.voluntary)

export operation four_reads(window_days: number): Summary  needs analytics.read
  let a = overview(window_days=window_days)
  let b = subscriptionChurn(window_days=window_days)
  let c = overview(window_days=window_days)
  let d = subscriptionChurn(window_days=window_days)
  Summary(mrr=a.mrr + c.mrr, voluntary=b.voluntary + d.voluntary)

component App
  derive ok = true
";
        let checked = check_sandboxed(src);
        assert_eq!(checked.server_read_advisories.len(), 2, "{:#?}", checked.server_read_advisories);

        let first = &checked.server_read_advisories[0];
        assert_eq!(first.file, "main");
        assert_eq!(first.container_kind, ServerReadContainerKind::Operation);
        assert_eq!(first.container_name, "summarize_revenue_health");
        assert_eq!(first.calls.len(), 2);
        assert_eq!(first.calls[0].name, "overview");
        assert_eq!(first.calls[0].library.as_deref(), Some("app/analytics"));
        assert!(first.calls[0].read_only);
        assert_eq!(first.calls[0].needs, vec!["analytics.read"]);
        assert!(first.calls[0].depends_on.is_empty());
        assert_eq!(first.calls[1].name, "subscriptionChurn");
        assert!(first.data_independent);
        assert!(first.read_only_verified);
        assert!(first.authorization_compatible);
        assert!(first.eligible_for_future_parallelism);

        let second = &checked.server_read_advisories[1];
        assert_eq!(second.container_name, "four_reads");
        assert_eq!(second.calls.len(), 4);
        assert!(second.eligible_for_future_parallelism);
    }

    #[test]
    fn negative_controls_data_deps_barriers_and_draft_eligibility() {
        let src = "\
use Overview, Churn, overview, subscriptionChurn, draftPreview, dynamicRead, recordAudit from \"app/analytics\"

shape Summary
  mrr: number
  voluntary: number

// Negative control 1: direct + transitive data dependency through pure let.
export operation dependent_reads(window_days: number): Summary  needs analytics.read
  let ov = overview(window_days=window_days)
  let next_window = ov.count + 1
  let ch = subscriptionChurn(window_days=next_window)
  Summary(mrr=ov.mrr, voluntary=ch.voluntary)

// Negative control 2: mutating send acts as a hard barrier between reads.
export operation barrier_send(window_days: number): Summary  needs analytics.read, analytics.write
  let ov = overview(window_days=window_days)
  let _audit = recordAudit(window_days=window_days)
  let ch = subscriptionChurn(window_days=window_days)
  Summary(mrr=ov.mrr, voluntary=ch.voluntary)

// Negative control 3: `if` branch acts as a hard barrier between outer reads.
export operation barrier_if(window_days: number, flag: boolean): Summary  needs analytics.read
  let ov = overview(window_days=window_days)
  if flag
    let ch_a = subscriptionChurn(window_days=window_days)
    Summary(mrr=ov.mrr, voluntary=ch_a.voluntary)
  else
    let ch_b = subscriptionChurn(window_days=window_days)
    Summary(mrr=ov.mrr, voluntary=ch_b.voluntary)

// Authorization incompatibility: `draft` read is data-independent but NOT eligible for future parallelism.
export operation with_draft_read(window_days: number): Summary  needs analytics.read, draft
  let ov = overview(window_days=window_days)
  let dp = draftPreview(window_days=window_days)
  Summary(mrr=ov.mrr, voluntary=dp.voluntary)

// Parameterized capability template read is data-independent but NOT verified eligible for future parallelism.
export operation with_param_read(window_days: number): Summary  needs analytics.read, billing.read
  let ov = overview(window_days=window_days)
  let dr = dynamicRead(alias=\"billing\")
  Summary(mrr=ov.mrr, voluntary=dr.voluntary)

component App
  derive ok = true
";
        let checked = check_sandboxed(src);
        let names: Vec<&str> = checked
            .server_read_advisories
            .iter()
            .map(|g| g.container_name.as_str())
            .collect();
        assert_eq!(names, vec!["with_draft_read", "with_param_read"]);

        let draft_group = &checked.server_read_advisories[0];
        assert!(draft_group.data_independent);
        assert!(draft_group.read_only_verified);
        assert!(!draft_group.authorization_compatible);
        assert!(!draft_group.eligible_for_future_parallelism);
        assert!(draft_group.reason.contains("draft"), "{}", draft_group.reason);

        let param_group = &checked.server_read_advisories[1];
        assert!(param_group.data_independent);
        assert!(param_group.read_only_verified);
        assert!(!param_group.authorization_compatible);
        assert!(!param_group.eligible_for_future_parallelism);
        assert!(param_group.reason.contains("parameterized"), "{}", param_group.reason);

        // Unclassified effects (missing `needs`) also mark authorization_compatible = false.
        let (ok, why) = super::check_authorization(None);
        assert!(!ok);
        assert!(why.unwrap().contains("unclassified"), "{why:?}");
    }

    #[test]
    fn server_send_steps_and_publish_time_media_exclusion() {
        let src = "\
use picture from \"nuxie/media\"

shape Profile
  name: string

shape Billing
  tier: string

shape Combined
  name: string
  tier: string

source fetch_profile(id: string): Profile  needs server
source fetch_billing(id: string): Billing  needs server
send audit(id: string)  needs server

// Positive: two independent server sources inside `send ... needs server`.
send load_both(id: string): Combined  needs server
  let p = fetch_profile(id=id)
  let b = fetch_billing(id=id)
  Combined(name=p.name, tier=b.tier)

// Negative: mutating fire-and-forget send barrier between server sources.
send load_with_barrier(id: string): Combined  needs server
  let p = fetch_profile(id=id)
  audit(id=id)
  let b = fetch_billing(id=id)
  Combined(name=p.name, tier=b.tier)

// Negative: publish-time media-only source body must be excluded.
source hero_art(): string  needs server
  let a = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"sunrise over mountain\")
  let b = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"ocean at dusk\")
  a.address

routes nav
  home \"/\"

component App
  resource art = hero_art()
  view
    for e in stack(nav) key=e.id
      Home(art=art)

component Home
  props
    art: option<string>
  derive shown = art ?? \"\"
  view
    text shown
";
        let checked = check(&[("main.pr", src)], "main")
            .unwrap_or_else(|r| panic!("expected clean check, got:\n{}", r.text(&[("main.pr", src)])));
        assert_eq!(checked.server_read_advisories.len(), 1, "{:#?}", checked.server_read_advisories);
        let group = &checked.server_read_advisories[0];
        assert_eq!(group.container_kind, ServerReadContainerKind::ServerSend);
        assert_eq!(group.container_name, "load_both");
        assert_eq!(group.calls.len(), 2);
        assert_eq!(group.calls[0].name, "fetch_profile");
        assert_eq!(group.calls[0].library, None);
        assert_eq!(group.calls[1].name, "fetch_billing");
        assert!(group.eligible_for_future_parallelism);
    }

    #[test]
    fn server_steps_negative_controls_and_publish_time_media_inside_send() {
        let src = "\
use picture from \"nuxie/media\"

shape Profile
  name: string
  org_id: string

shape Billing
  tier: string

shape Combined
  name: string
  tier: string

source fetch_profile(id: string): Profile  needs server
source fetch_billing(id: string): Billing  needs server

// Negative 1: transitive dependency through pure `let` in `send ... needs server`.
send dependent_in_send(id: string): Combined  needs server
  let p = fetch_profile(id=id)
  let key = p.org_id
  let b = fetch_billing(id=key)
  Combined(name=p.name, tier=b.tier)

// Negative 2: `if` barrier in `send ... needs server`.
send if_barrier_in_send(id: string, flag: boolean): Combined  needs server
  let p = fetch_profile(id=id)
  if flag
    let b = fetch_billing(id=id)
    let _k = b.tier
  let c = fetch_billing(id=id)
  Combined(name=p.name, tier=c.tier)

// Negative 3: `match` barrier in `send ... needs server`.
send match_barrier_in_send(id: string, opt: option<string>): Combined  needs server
  let p = fetch_profile(id=id)
  match opt
    case some(v)
      let _b = fetch_billing(id=v)
    case none
      let _k = id
  let c = fetch_billing(id=id)
  Combined(name=p.name, tier=c.tier)

// Negative 4: two publish-time resolved `picture(...)` calls inside `send ... needs server`
// have `awaited.media_asset.is_some()` and MUST NOT be flagged as runtime server reads.
send publish_media_in_send(): Combined  needs server
  let pic_a = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"first banner\")
  let pic_b = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"second banner\")
  Combined(name=pic_a.address, tier=pic_b.address)

component App
  derive ok = true
";
        let checked = check(&[("main.pr", src)], "main")
            .unwrap_or_else(|r| panic!("expected clean check, got:\n{}", r.text(&[("main.pr", src)])));
        assert!(
            checked.server_read_advisories.is_empty(),
            "all four negative controls must emit 0 advisories, got: {:#?}",
            checked.server_read_advisories
        );
    }

    #[test]
    fn operation_wave_splitting_match_barrier_branch_local_and_not_a_warning() {
        let src = "\
use Overview, Churn, overview, subscriptionChurn from \"app/analytics\"

shape Summary
  mrr: number
  voluntary: number

// Call 0 feeds both Call 1 and Call 2: {Call 1, Call 2} form a valid 2-read wave,
// without pairing Call 0 with either Call 1 or Call 2.
export operation fanout_after_seed(window_days: number): Summary  needs analytics.read
  let seed = overview(window_days=window_days)
  let a = overview(window_days=seed.count)
  let b = subscriptionChurn(window_days=seed.count)
  Summary(mrr=a.mrr, voluntary=b.voluntary)

// Match barrier splits outer reads, while two independent reads INSIDE one arm are detected.
export operation match_and_branch_local(window_days: number, pick: option<number>): Summary  needs analytics.read
  let outer_before = overview(window_days=window_days)
  match pick
    case some(w)
      let inner_a = overview(window_days=w)
      let inner_b = subscriptionChurn(window_days=w)
      Summary(mrr=outer_before.mrr + inner_a.mrr, voluntary=inner_b.voluntary)
    case none
      let single = subscriptionChurn(window_days=window_days)
      Summary(mrr=outer_before.mrr, voluntary=single.voluntary)

component App
  derive ok = true
";
        let checked = check_sandboxed(src);
        assert_eq!(checked.server_read_advisories.len(), 2, "{:#?}", checked.server_read_advisories);

        let wave = &checked.server_read_advisories[0];
        assert_eq!(wave.container_name, "fanout_after_seed");
        assert_eq!(wave.calls.len(), 2);
        assert_eq!(wave.calls[0].name, "overview");
        assert_eq!(wave.calls[1].name, "subscriptionChurn");
        assert!(wave.calls[0].depends_on.is_empty());
        assert!(wave.calls[1].depends_on.is_empty());

        let inner = &checked.server_read_advisories[1];
        assert_eq!(inner.container_name, "match_and_branch_local");
        assert_eq!(inner.calls.len(), 2);
        assert_eq!(inner.calls[0].name, "overview");
        assert_eq!(inner.calls[1].name, "subscriptionChurn");

        // Critical #10 contract: server-read advisories are NEVER in `warnings::ALL`
        // and emit zero compiler warnings.
        assert!(
            !crate::warnings::ALL
                .iter()
                .any(|k| k.id.contains("server_read") || k.id.contains("read_dep")),
            "server-read advisory must never be admitted into warnings::ALL"
        );
        let (emitted, warnings) = crate::emit_with_warnings(
            &checked,
            &[("main.pr", src)],
            &crate::Header { app: "app", experience: "x", version: 1 },
        );
        assert!(emitted.is_ok(), "emit failed: {emitted:?}");
        assert!(warnings.is_empty(), "expected 0 warnings for multi-read operations, got: {warnings:?}");
    }
}
