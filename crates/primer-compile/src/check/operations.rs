//! Checker and bounded-IR lowerer for `export operation` declarations (phase 6c).
//!
//! Responsibilities:
//! 1. Validate declaration rules (`export` required, root file only, unique
//!    valid identifier, JSON-serializable parameters, `shape` return type,
//!    bounded operation count, doc comment description extraction).
//! 2. Type-check operation steps (`let`, awaited library extern calls, `if`/
//!    `else`, `match`/`case`, and terminal return expressions), refusing
//!    `effect=host_ui` externs statically and deriving `OperationMode`
//!    (`read` vs `stage_draft`).
//! 3. Lower each checked operation into `primer_plan::OperationProgram` +
//!    `OperationDescriptor` (with canonical JSON Schemas and static step /
//!    host-call ceiling enforcement).

use std::collections::{BTreeMap, BTreeSet};

use primer_plan::operations::write_json_string;
use primer_plan::{
    MAX_OPERATION_ARRAY_LITERAL_ITEMS, MAX_OPERATION_DEPTH, MAX_OPERATION_DESCRIPTION_BYTES,
    MAX_OPERATION_HOST_CALLS, MAX_OPERATION_INSTRUCTIONS, MAX_OPERATION_IR_BYTES,
    MAX_OPERATION_NAME_BYTES, MAX_OPERATION_SCHEMA_BYTES, MAX_OPERATION_SCHEMA_ENUM_VALUES,
    MAX_OPERATION_SCHEMA_NODES, MAX_OPERATION_STEPS, MAX_OPERATIONS_PER_BUNDLE, OperationBinOp,
    OperationCallKind, OperationDescriptor, OperationExpr, OperationLogicOp, OperationMode,
    OperationProgram, OperationSortDir, OperationStep, is_forbidden_operation_key,
    is_valid_operation_name, is_valid_operation_path,
};

use crate::checked::{self as out, Call, Expr, ExprKind, Field, FieldDecl, Read, ShapeField, ShapeId, Ty};
use crate::hashed::{HashMap, HashSet};
use crate::refusals::{self as ids, Raised, Remedy, Seen};
use crate::syntax::{self as syn, Operator, Span};
use crate::words;

use super::expr::{Callee, Found, Space};
use super::flow::called;
use super::names::Declares;
use super::scope::{Cx, Site};
use super::types::{Fit, bare, fits, is_poison, optional, poison};
use super::{Checker, Item, Signature};

/// Case key for an open-value (`string` / `number`) `match` step in an operation.
pub(crate) enum OpenCaseKey {
    Text(Vec<String>),
    Number(Vec<f64>),
    Else,
}

/// Internal checked representation of one operation step before lowering.
pub(crate) enum CheckedOpStep {
    Call {
        span: Span,
        local: usize,
        ext: usize,
        arguments: Vec<out::Argument>,
    },
    Let {
        local: usize,
        value: Expr,
    },
    If {
        condition: Expr,
        then: Vec<CheckedOpStep>,
        otherwise: Option<Vec<CheckedOpStep>>,
    },
    MatchOption {
        subject: Expr,
        none_steps: Vec<CheckedOpStep>,
        some_local: Option<usize>,
        some_steps: Vec<CheckedOpStep>,
    },
    MatchEnum {
        subject: Expr,
        cases: Vec<(Vec<String>, Vec<CheckedOpStep>)>,
    },
    MatchTaggedEnum {
        subject: Expr,
        /// `(alts, binding_locals, steps)`; empty `alts` is a trailing `else` (from `if case`).
        cases: Vec<(Vec<out::TaggedVariantAlt>, Vec<usize>, Vec<CheckedOpStep>)>,
    },
    MatchOpen {
        subject: Expr,
        cases: Vec<(OpenCaseKey, Vec<CheckedOpStep>)>,
    },
    Return {
        value: Expr,
    },
}

/// One `operation` declaration tracked by [`Checker`].
pub(super) struct OperationInfo<'a> {
    pub(super) file: usize,
    pub(super) exported: bool,
    pub(super) syntax: &'a syn::Operation,
    pub(super) signature: Signature<'a>,
    pub(super) returns: Ty,
    pub(super) needs: Option<crate::DeclaredNeeds>,
    pub(super) inferred_draft: bool,
    pub(super) mode: OperationMode,
    pub(super) extern_calls: Vec<(Span, usize, Vec<out::Argument>)>,
    pub(super) descriptor: Option<OperationDescriptor>,
    pub(super) program: Option<OperationProgram>,
}

struct OpCheckStats {
    mode: OperationMode,
    inferred_draft: bool,
    extern_calls: Vec<(Span, usize, Vec<out::Argument>)>,
    local_names: Vec<String>,
}

struct LowerState<'c, 'a> {
    checker: &'c mut Checker<'a>,
    file: usize,
    param_names: Vec<String>,
    local_vars: Vec<String>,
    reserved_vars: HashSet<String>,
    next_synth: usize,
    steps_emitted: usize,
    host_calls_emitted: usize,
    expr_nodes_emitted: usize,
    expr_bytes_emitted: usize,
    failed: bool,
}

impl<'c, 'a> LowerState<'c, 'a> {
    fn alloc_var(&mut self, base: &str) -> String {
        let clean = sanitize_var_base(base);
        if self.reserved_vars.insert(clean.clone()) {
            return clean;
        }
        let mut suffix = 2usize;
        loop {
            if !self.checker.meter.charge(1) {
                return clean;
            }
            let candidate = format!("{clean}_{suffix}");
            if self.reserved_vars.insert(candidate.clone()) {
                return candidate;
            }
            suffix = suffix.saturating_add(1);
        }
    }

    fn alloc_synth(&mut self, prefix: &str) -> String {
        loop {
            if !self.checker.meter.charge(1) {
                return format!("{prefix}_0");
            }
            self.next_synth = self.next_synth.saturating_add(1);
            let candidate = format!("{prefix}_{}", self.next_synth);
            if self.reserved_vars.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    fn fail(&mut self, span: Span, message: String) {
        self.failed = true;
        self.checker.refuse(
            self.file,
            span,
            ids::OPERATION_BODY,
            message,
            ids::OPERATION_BODY.remedy(),
        );
    }

    fn fail_with_fix(&mut self, span: Span, message: String, fix: String) {
        self.failed = true;
        self.checker.refuse(
            self.file,
            span,
            ids::OPERATION_BODY,
            message,
            Remedy::of_form(fix),
        );
    }

    fn hoist_let(
        &mut self,
        span: Span,
        prefix: &str,
        value: OperationExpr,
        out_steps: &mut Vec<OperationStep>,
    ) -> Option<OperationExpr> {
        self.steps_emitted = self.steps_emitted.saturating_add(1);
        if self.steps_emitted > MAX_OPERATION_STEPS {
            self.fail(
                span,
                format!("operation exceeds maximum of {MAX_OPERATION_STEPS} steps"),
            );
            return None;
        }
        let tmp = self.alloc_synth(prefix);
        out_steps.push(OperationStep::Let {
            bind: tmp.clone(),
            value,
        });
        Some(OperationExpr::Var {
            name: tmp,
            path: None,
        })
    }

    /// Builds the `OperationExpr` that extracts binder `b_idx` from a tagged-enum
    /// object `subj` across `alts` (single field access when every alternative
    /// uses the same slot, or a conditional dispatch on `tag_expr`).
    fn tagged_extract_expr(
        &mut self,
        span: Span,
        subj: &OperationExpr,
        tag_expr: &OperationExpr,
        alts: &[out::TaggedVariantAlt],
        b_idx: usize,
    ) -> Option<OperationExpr> {
        let first_idx = alts.first().and_then(|a| a.field_indices.get(b_idx)).copied()?;
        let same_slot = self
            .checker
            .meter
            .each(alts)
            .all(|a| a.field_indices.get(b_idx).copied() == Some(first_idx));
        if same_slot {
            let field = format!("__f{first_idx}");
            if !self.charge_expr_budget(span, 1, 16) {
                return None;
            }
            return append_path(subj.clone(), &field);
        }
        let mut acc: Option<OperationExpr> = None;
        for alt in self.checker.meter.each(alts.iter().rev()) {
            let fidx = alt.field_indices.get(b_idx).copied()?;
            let field_expr = append_path(subj.clone(), &format!("__f{fidx}"))?;
            acc = match acc {
                None => Some(field_expr),
                Some(other) => {
                    if !self.charge_expr_budget(span, 4, 48) {
                        return None;
                    }
                    let tag_num = f64::from(u32::try_from(alt.variant).unwrap_or(u32::MAX));
                    Some(OperationExpr::If {
                        cond: Box::new(OperationExpr::Binary {
                            op: OperationBinOp::Eq,
                            left: Box::new(tag_expr.clone()),
                            right: Box::new(OperationExpr::Number(tag_num)),
                        }),
                        then_expr: Box::new(field_expr),
                        else_expr: Box::new(other),
                    })
                }
            };
        }
        acc
    }

    /// Builds a budgeted condition expression for one open-value `match` arm in an
    /// `export operation`, charging the IR node and byte budget *before* cloning
    /// `subj` for each OR-pattern alternative. Returns `None` if budget exceeded,
    /// `Some(None)` for the catch-all `case _` arm, or `Some(Some(cond))`.
    fn build_open_cond(
        &mut self,
        span: Span,
        subj: &OperationExpr,
        key: &OpenCaseKey,
    ) -> Option<Option<OperationExpr>> {
        let root_ctx = LowerCtx::root();
        match key {
            OpenCaseKey::Else => Some(None),
            OpenCaseKey::Text(vals) => match vals.as_slice() {
                [] => Some(Some(OperationExpr::Bool(false))),
                [only] => {
                    let left = self.clone_subst_bounded(span, subj, 0, &root_ctx)?;
                    if !self.charge_expr_budget(span, 3, only.len().saturating_add(48)) {
                        return None;
                    }
                    Some(Some(OperationExpr::Binary {
                        op: OperationBinOp::Eq,
                        left: Box::new(left),
                        right: Box::new(OperationExpr::String(only.clone())),
                    }))
                }
                many => {
                    let mut args = Vec::new();
                    for v in self.checker.meter.each(many) {
                        let left = self.clone_subst_bounded(span, subj, 0, &root_ctx)?;
                        if !self.charge_expr_budget(span, 3, v.len().saturating_add(48)) {
                            return None;
                        }
                        args.push(OperationExpr::Binary {
                            op: OperationBinOp::Eq,
                            left: Box::new(left),
                            right: Box::new(OperationExpr::String(v.clone())),
                        });
                    }
                    if !self.charge_expr_budget(span, 1, 16) {
                        return None;
                    }
                    Some(Some(OperationExpr::Logic {
                        op: OperationLogicOp::Or,
                        args,
                    }))
                }
            },
            OpenCaseKey::Number(vals) => match vals.as_slice() {
                [] => Some(Some(OperationExpr::Bool(false))),
                [only] => {
                    let left = self.clone_subst_bounded(span, subj, 0, &root_ctx)?;
                    if !self.charge_expr_budget(span, 3, 48) {
                        return None;
                    }
                    Some(Some(OperationExpr::Binary {
                        op: OperationBinOp::Eq,
                        left: Box::new(left),
                        right: Box::new(OperationExpr::Number(*only)),
                    }))
                }
                many => {
                    let mut args = Vec::new();
                    for &v in self.checker.meter.each(many) {
                        let left = self.clone_subst_bounded(span, subj, 0, &root_ctx)?;
                        if !self.charge_expr_budget(span, 3, 48) {
                            return None;
                        }
                        args.push(OperationExpr::Binary {
                            op: OperationBinOp::Eq,
                            left: Box::new(left),
                            right: Box::new(OperationExpr::Number(v)),
                        });
                    }
                    if !self.charge_expr_budget(span, 1, 16) {
                        return None;
                    }
                    Some(Some(OperationExpr::Logic {
                        op: OperationLogicOp::Or,
                        args,
                    }))
                }
            },
        }
    }

    fn charge_expr_budget(&mut self, span: Span, count: usize, bytes: usize) -> bool {
        let meter_units = count.max(1).saturating_add(bytes / 64);
        if !self.checker.meter.charge(meter_units) {
            self.failed = true;
            return false;
        }
        self.expr_nodes_emitted = self.expr_nodes_emitted.saturating_add(count);
        if self.expr_nodes_emitted > MAX_OPERATION_INSTRUCTIONS {
            self.fail(
                span,
                format!(
                    "operation expression exceeds maximum of {MAX_OPERATION_INSTRUCTIONS} IR nodes"
                ),
            );
            return false;
        }
        self.expr_bytes_emitted = self.expr_bytes_emitted.saturating_add(bytes);
        if self.expr_bytes_emitted > MAX_OPERATION_IR_BYTES {
            self.fail(
                span,
                format!(
                    "operation expression exceeds maximum of {MAX_OPERATION_IR_BYTES} IR bytes"
                ),
            );
            return false;
        }
        true
    }

    fn measure_op_expr(&self, expr: &OperationExpr) -> Option<(usize, usize, usize)> {
        let mut nodes = 0usize;
        let mut max_depth = 0usize;
        let mut bytes = 0usize;
        let mut stack: Vec<(&OperationExpr, usize)> = vec![(expr, 0)];
        while let Some((node, depth)) = stack.pop() {
            if !self.checker.meter.charge(1) {
                return None;
            }
            nodes = nodes.saturating_add(1);
            if depth > max_depth {
                max_depth = depth;
            }
            let node_bytes: usize = match node {
                OperationExpr::Null => 4,
                OperationExpr::Bool(_) => 5,
                OperationExpr::Number(_) => 16,
                OperationExpr::String(s) => s.len().saturating_add(4),
                OperationExpr::Input { path } | OperationExpr::Item { path } => {
                    24usize.saturating_add(path.as_ref().map_or(0, String::len))
                }
                OperationExpr::Var { name, path } => 28usize
                    .saturating_add(name.len())
                    .saturating_add(path.as_ref().map_or(0, String::len)),
                OperationExpr::Sum { field, .. } => {
                    32usize.saturating_add(field.as_ref().map_or(0, String::len))
                }
                OperationExpr::CountWhere { field, .. } | OperationExpr::SortBy { field, .. } => {
                    40usize.saturating_add(field.len())
                }
                OperationExpr::Project { fields, .. } | OperationExpr::Object(fields) => {
                    let mut sum = 24usize;
                    for (k, _) in self.checker.meter.each(fields) {
                        sum = sum.saturating_add(k.len().saturating_add(4));
                    }
                    sum
                }
                _ => 24,
            };
            bytes = bytes.saturating_add(node_bytes);
            if nodes > MAX_OPERATION_INSTRUCTIONS
                || depth > MAX_OPERATION_DEPTH
                || bytes > MAX_OPERATION_IR_BYTES
            {
                return Some((nodes, depth, bytes));
            }
            let next = depth.saturating_add(1);
            match node {
                OperationExpr::Null
                | OperationExpr::Bool(_)
                | OperationExpr::Number(_)
                | OperationExpr::String(_)
                | OperationExpr::Input { .. }
                | OperationExpr::Var { .. }
                | OperationExpr::Item { .. } => {}
                OperationExpr::Coalesce(args)
                | OperationExpr::Logic { args, .. }
                | OperationExpr::Array(args) => {
                    for arg in self.checker.meter.each(args) {
                        stack.push((arg, next));
                    }
                }
                OperationExpr::Not(inner)
                | OperationExpr::Round { arg: inner, .. }
                | OperationExpr::Len(inner)
                | OperationExpr::Sum { items: inner, .. }
                | OperationExpr::SortBy { items: inner, .. } => {
                    stack.push((inner, next));
                }
                OperationExpr::Binary { left, right, .. } => {
                    stack.push((left, next));
                    stack.push((right, next));
                }
                OperationExpr::If {
                    cond,
                    then_expr,
                    else_expr,
                } => {
                    stack.push((cond, next));
                    stack.push((then_expr, next));
                    stack.push((else_expr, next));
                }
                OperationExpr::CountWhere { items, equals, .. } => {
                    stack.push((items, next));
                    stack.push((equals, next));
                }
                OperationExpr::Filter { items, where_expr } => {
                    stack.push((items, next));
                    stack.push((where_expr, next));
                }
                OperationExpr::Project { items, fields } => {
                    stack.push((items, next));
                    for (_, val) in self.checker.meter.each(fields) {
                        stack.push((val, next));
                    }
                }
                OperationExpr::Object(fields) => {
                    for (_, val) in self.checker.meter.each(fields) {
                        stack.push((val, next));
                    }
                }
            }
        }
        Some((nodes, max_depth, bytes))
    }

    /// Returns `true` if `expr` contains a **free** `OperationExpr::Item`
    /// reference (i.e. not bound by an inner `Filter` or `Project` operator).
    fn op_expr_has_free_item(&self, expr: &OperationExpr) -> bool {
        let mut stack: Vec<&OperationExpr> = vec![expr];
        while let Some(node) = stack.pop() {
            if !self.checker.meter.charge(1) {
                return false;
            }
            match node {
                OperationExpr::Item { .. } => return true,
                OperationExpr::Null
                | OperationExpr::Bool(_)
                | OperationExpr::Number(_)
                | OperationExpr::String(_)
                | OperationExpr::Input { .. }
                | OperationExpr::Var { .. } => {}
                OperationExpr::Coalesce(args)
                | OperationExpr::Logic { args, .. }
                | OperationExpr::Array(args) => {
                    for arg in self.checker.meter.each(args) {
                        stack.push(arg);
                    }
                }
                OperationExpr::Not(inner)
                | OperationExpr::Round { arg: inner, .. }
                | OperationExpr::Len(inner)
                | OperationExpr::Sum { items: inner, .. }
                | OperationExpr::SortBy { items: inner, .. } => stack.push(inner),
                OperationExpr::Binary { left, right, .. } => {
                    stack.push(left);
                    stack.push(right);
                }
                OperationExpr::If {
                    cond,
                    then_expr,
                    else_expr,
                } => {
                    stack.push(cond);
                    stack.push(then_expr);
                    stack.push(else_expr);
                }
                OperationExpr::CountWhere { items, equals, .. } => {
                    // Both `items` and `equals` evaluate in the enclosing item scope.
                    stack.push(items);
                    stack.push(equals);
                }
                OperationExpr::Filter { items, where_expr: _ } => {
                    // `where_expr` binds its own inner item; only `items` is free.
                    stack.push(items);
                }
                OperationExpr::Project { items, fields: _ } => {
                    // `fields` bind their own inner item; only `items` is free.
                    stack.push(items);
                }
                OperationExpr::Object(fields) => {
                    for (_, val) in self.checker.meter.each(fields) {
                        stack.push(val);
                    }
                }
            }
        }
        false
    }

    fn clone_subst_bounded(
        &mut self,
        span: Span,
        expr: &OperationExpr,
        origin_collection_depth: usize,
        ctx: &LowerCtx<'_>,
    ) -> Option<OperationExpr> {
        if ctx.collection_depth > origin_collection_depth && self.op_expr_has_free_item(expr) {
            self.fail(
                span,
                "cannot capture an outer collection item inside a nested collection operation; bind the outer value with `let` or restructure the expression".to_owned(),
            );
            return None;
        }
        let (nodes, sub_depth, bytes) = self.measure_op_expr(expr)?;
        if ctx.depth.saturating_add(sub_depth) > MAX_OPERATION_DEPTH {
            self.fail(
                span,
                format!("operation expression exceeds maximum nesting depth of {MAX_OPERATION_DEPTH}"),
            );
            return None;
        }
        // One node was already charged by `lower_expr`; charge any extra nodes & full cloned bytes.
        if !self.charge_expr_budget(span, nodes.saturating_sub(1), bytes) {
            return None;
        }
        Some(expr.clone())
    }

    /// Post-lowering pass verifying the final lowered `OperationStep` tree against
    /// the exact step, host-call, frame-depth (root = 1, max = `MAX_OPERATION_DEPTH`),
    /// expression-node, IR-byte, and array-literal ceilings enforced by
    /// `nux-bundle-verify` and `nux-machine`.
    fn validate_program_bounds(&mut self, span: Span, steps: &[OperationStep]) {
        let mut step_count = 0usize;
        let mut host_calls = 0usize;
        let mut expr_nodes = 0usize;
        let mut expr_bytes = 0usize;
        let mut stack: Vec<(&[OperationStep], usize)> = vec![(steps, 1)];
        let mut err_msg: Option<String> = None;
        'outer: while let Some((slice, depth)) = stack.pop() {
            if !self.checker.meter.charge(1) {
                self.failed = true;
                return;
            }
            if depth > MAX_OPERATION_DEPTH {
                err_msg = Some(format!(
                    "operation control-flow exceeds maximum nesting depth of {MAX_OPERATION_DEPTH}"
                ));
                break;
            }
            for step in self.checker.meter.each(slice) {
                step_count = step_count.saturating_add(1);
                if step_count > MAX_OPERATION_STEPS {
                    err_msg = Some(format!(
                        "operation exceeds maximum of {MAX_OPERATION_STEPS} steps"
                    ));
                    break 'outer;
                }
                let exprs: Vec<&OperationExpr> = match step {
                    OperationStep::Call { bind, args, .. } => {
                        if bind.is_empty()
                            || bind.len() > MAX_OPERATION_NAME_BYTES
                            || is_forbidden_operation_key(bind)
                        {
                            err_msg = Some(format!("invalid lowered call binding `{bind}`"));
                            break 'outer;
                        }
                        host_calls = host_calls.saturating_add(1);
                        if host_calls > MAX_OPERATION_HOST_CALLS {
                            err_msg = Some(format!(
                                "operation exceeds maximum of {MAX_OPERATION_HOST_CALLS} host calls"
                            ));
                            break 'outer;
                        }
                        self.checker.meter.each(args).collect()
                    }
                    OperationStep::Let { bind, value } => {
                        if bind.is_empty()
                            || bind.len() > MAX_OPERATION_NAME_BYTES
                            || is_forbidden_operation_key(bind)
                        {
                            err_msg = Some(format!("invalid lowered let binding `{bind}`"));
                            break 'outer;
                        }
                        vec![value]
                    }
                    OperationStep::Return { value } => {
                        vec![value]
                    }
                    OperationStep::If {
                        cond,
                        then_steps,
                        else_steps,
                    } => {
                        let next_depth = depth.saturating_add(1);
                        if let Some(else_slice) = else_steps {
                            stack.push((else_slice, next_depth));
                        }
                        stack.push((then_steps, next_depth));
                        vec![cond]
                    }
                };
                for expr in self.checker.meter.each(exprs) {
                    let Some((n, d, b)) = self.measure_op_expr(expr) else {
                        self.failed = true;
                        return;
                    };
                    if d > MAX_OPERATION_DEPTH {
                        err_msg = Some(format!(
                            "operation expression exceeds maximum nesting depth of {MAX_OPERATION_DEPTH}"
                        ));
                        break 'outer;
                    }
                    expr_nodes = expr_nodes.saturating_add(n);
                    if expr_nodes > MAX_OPERATION_INSTRUCTIONS {
                        err_msg = Some(format!(
                            "operation exceeds maximum of {MAX_OPERATION_INSTRUCTIONS} IR expression nodes"
                        ));
                        break 'outer;
                    }
                    expr_bytes = expr_bytes.saturating_add(b);
                    if expr_bytes > MAX_OPERATION_IR_BYTES {
                        err_msg = Some(format!(
                            "operation exceeds maximum of {MAX_OPERATION_IR_BYTES} IR bytes"
                        ));
                        break 'outer;
                    }
                }
            }
        }
        if let Some(message) = err_msg {
            self.fail(span, message);
        }
    }

    fn lower_steps(&mut self, steps: &[CheckedOpStep], out_steps: &mut Vec<OperationStep>) {
        for step in self.checker.meter.each(steps) {
            if self.failed {
                return;
            }
            match step {
                CheckedOpStep::Call {
                    span,
                    local,
                    ext,
                    arguments,
                } => {
                    self.steps_emitted = self.steps_emitted.saturating_add(1);
                    self.host_calls_emitted = self.host_calls_emitted.saturating_add(1);
                    if self.steps_emitted > MAX_OPERATION_STEPS {
                        self.fail(
                            *span,
                            format!("operation exceeds maximum of {MAX_OPERATION_STEPS} steps"),
                        );
                        return;
                    }
                    if self.host_calls_emitted > MAX_OPERATION_HOST_CALLS {
                        self.fail(
                            *span,
                            format!(
                                "operation exceeds maximum of {MAX_OPERATION_HOST_CALLS} host extern calls"
                            ),
                        );
                        return;
                    }
                    let Some(ext_info) = self.checker.externs.get(*ext) else {
                        self.fail(*span, "unknown extern in operation call".to_owned());
                        return;
                    };
                    let lib_path = self
                        .checker
                        .files
                        .get(ext_info.file)
                        .map(|f| f.path.to_owned())
                        .unwrap_or_default();
                    let ext_name = ext_info.syntax.name.text.clone();
                    let call_kind = if ext_info.source {
                        OperationCallKind::Read
                    } else {
                        OperationCallKind::Send
                    };
                    let param_count = ext_info.signature.parameters.len();
                    let mut arg_exprs: Vec<OperationExpr> = Vec::new();
                    for param_idx in self.checker.meter.each(0..param_count) {
                        let matched_arg = self
                            .checker
                            .meter
                            .each(arguments)
                            .find(|a| a.to == out::To::Parameter(param_idx));
                        match matched_arg {
                            Some(arg) => {
                                let Some(lowered) =
                                    self.lower_expr(&arg.value, &LowerCtx::root(), Some(out_steps))
                                else {
                                    return;
                                };
                                arg_exprs.push(lowered);
                            }
                            None => arg_exprs.push(OperationExpr::Null),
                        }
                    }
                    let bind = self
                        .local_vars
                        .get(*local)
                        .cloned()
                        .unwrap_or_else(|| self.alloc_synth("op_res"));
                    out_steps.push(OperationStep::Call {
                        bind,
                        library: lib_path,
                        name: ext_name,
                        call_kind,
                        args: arg_exprs,
                    });
                }
                CheckedOpStep::Let { local, value } => {
                    self.steps_emitted = self.steps_emitted.saturating_add(1);
                    if self.steps_emitted > MAX_OPERATION_STEPS {
                        self.fail(
                            value.span,
                            format!("operation exceeds maximum of {MAX_OPERATION_STEPS} steps"),
                        );
                        return;
                    }
                    let Some(lowered) = self.lower_expr(value, &LowerCtx::root(), Some(out_steps))
                    else {
                        return;
                    };
                    let bind = self
                        .local_vars
                        .get(*local)
                        .cloned()
                        .unwrap_or_else(|| self.alloc_synth("op_let"));
                    out_steps.push(OperationStep::Let {
                        bind,
                        value: lowered,
                    });
                }
                CheckedOpStep::If {
                    condition,
                    then,
                    otherwise,
                } => {
                    self.steps_emitted = self.steps_emitted.saturating_add(1);
                    if self.steps_emitted > MAX_OPERATION_STEPS {
                        self.fail(
                            condition.span,
                            format!("operation exceeds maximum of {MAX_OPERATION_STEPS} steps"),
                        );
                        return;
                    }
                    let Some(cond) =
                        self.lower_expr(condition, &LowerCtx::root(), Some(out_steps))
                    else {
                        return;
                    };
                    let mut then_steps = Vec::new();
                    self.lower_steps(then, &mut then_steps);
                    let else_steps = match otherwise {
                        Some(other) => {
                            let mut lowered_else = Vec::new();
                            self.lower_steps(other, &mut lowered_else);
                            Some(lowered_else)
                        }
                        None => None,
                    };
                    out_steps.push(OperationStep::If {
                        cond,
                        then_steps,
                        else_steps,
                    });
                }
                CheckedOpStep::MatchOption {
                    subject,
                    none_steps,
                    some_local,
                    some_steps,
                } => {
                    let Some(subj_expr) =
                        self.lower_expr(subject, &LowerCtx::root(), Some(out_steps))
                    else {
                        return;
                    };
                    let subj_ref = if is_trivial_ref(&subj_expr) {
                        subj_expr
                    } else {
                        let Some(hoisted) =
                            self.hoist_let(subject.span, "op_match", subj_expr, out_steps)
                        else {
                            return;
                        };
                        hoisted
                    };
                    self.steps_emitted = self.steps_emitted.saturating_add(1);
                    if self.steps_emitted > MAX_OPERATION_STEPS {
                        self.fail(
                            subject.span,
                            format!("operation exceeds maximum of {MAX_OPERATION_STEPS} steps"),
                        );
                        return;
                    }
                    let mut lowered_none = Vec::new();
                    self.lower_steps(none_steps, &mut lowered_none);
                    let mut lowered_some = Vec::new();
                    if let Some(local_idx) = some_local {
                        self.steps_emitted = self.steps_emitted.saturating_add(1);
                        if self.steps_emitted > MAX_OPERATION_STEPS {
                            self.fail(
                                subject.span,
                                format!("operation exceeds maximum of {MAX_OPERATION_STEPS} steps"),
                            );
                            return;
                        }
                        let bind = self
                            .local_vars
                            .get(*local_idx)
                            .cloned()
                            .unwrap_or_else(|| self.alloc_synth("op_some"));
                        lowered_some.push(OperationStep::Let {
                            bind,
                            value: subj_ref.clone(),
                        });
                    }
                    self.lower_steps(some_steps, &mut lowered_some);
                    out_steps.push(OperationStep::If {
                        cond: OperationExpr::Binary {
                            op: OperationBinOp::Eq,
                            left: Box::new(subj_ref),
                            right: Box::new(OperationExpr::Null),
                        },
                        then_steps: lowered_none,
                        else_steps: Some(lowered_some),
                    });
                }
                CheckedOpStep::MatchEnum { subject, cases } => {
                    let Some(subj_expr) =
                        self.lower_expr(subject, &LowerCtx::root(), Some(out_steps))
                    else {
                        return;
                    };
                    let subj_ref = if is_trivial_match_subject(&subj_expr) {
                        subj_expr
                    } else {
                        let Some(hoisted) =
                            self.hoist_let(subject.span, "op_match", subj_expr, out_steps)
                        else {
                            return;
                        };
                        hoisted
                    };
                    let mut lowered_cases: Vec<(Vec<String>, Vec<OperationStep>)> = Vec::new();
                    for (variants, branch_steps) in self.checker.meter.each(cases) {
                        let mut lowered_branch = Vec::new();
                        self.lower_steps(branch_steps, &mut lowered_branch);
                        lowered_cases.push((variants.clone(), lowered_branch));
                    }
                    let enum_cond = |meter: &super::meter::Meter, subj: &OperationExpr, variants: &[String]| -> OperationExpr {
                        if variants.len() == 1 {
                            OperationExpr::Binary {
                                op: OperationBinOp::Eq,
                                left: Box::new(subj.clone()),
                                right: Box::new(OperationExpr::String(variants[0].clone())),
                            }
                        } else {
                            let args = meter
                                .each(variants)
                                .map(|v| OperationExpr::Binary {
                                    op: OperationBinOp::Eq,
                                    left: Box::new(subj.clone()),
                                    right: Box::new(OperationExpr::String(v.clone())),
                                })
                                .collect();
                            OperationExpr::Logic {
                                op: OperationLogicOp::Or,
                                args,
                            }
                        }
                    };
                    // When every non-final case unconditionally returns, emit a flat
                    // sequence of guarded `if` steps (depth 1) instead of right-nested
                    // `else` chains, so exhaustive matches over >16 enum members stay
                    // within MAX_OPERATION_DEPTH across compiler, verifier, and machine.
                    let all_non_final_return = lowered_cases.len() > 1
                        && self
                            .checker
                            .meter
                            .each(&lowered_cases[..lowered_cases.len().saturating_sub(1)])
                            .all(|(variants, branch)| {
                                !variants.is_empty() && steps_always_return(branch)
                            });
                    if all_non_final_return {
                        let last_idx = lowered_cases.len().saturating_sub(1);
                        for (idx, (variants, branch)) in
                            self.checker.meter.each(lowered_cases.into_iter().enumerate())
                        {
                            if idx == last_idx {
                                for step in self.checker.meter.each(branch) {
                                    out_steps.push(step);
                                }
                            } else if !variants.is_empty() {
                                self.steps_emitted = self.steps_emitted.saturating_add(1);
                                if self.steps_emitted > MAX_OPERATION_STEPS {
                                    self.fail(
                                        subject.span,
                                        format!(
                                            "operation exceeds maximum of {MAX_OPERATION_STEPS} steps"
                                        ),
                                    );
                                    return;
                                }
                                out_steps.push(OperationStep::If {
                                    cond: enum_cond(&self.checker.meter, &subj_ref, &variants),
                                    then_steps: branch,
                                    else_steps: None,
                                });
                            }
                        }
                    } else {
                        let mut built_else: Option<Vec<OperationStep>> = None;
                        for (variants, branch) in
                            self.checker.meter.each(lowered_cases.into_iter().rev())
                        {
                            if built_else.is_none() || variants.is_empty() {
                                // Last exhaustive enum branch becomes the `else` block.
                                built_else = Some(branch);
                            } else {
                                self.steps_emitted = self.steps_emitted.saturating_add(1);
                                if self.steps_emitted > MAX_OPERATION_STEPS {
                                    self.fail(
                                        subject.span,
                                        format!(
                                            "operation exceeds maximum of {MAX_OPERATION_STEPS} steps"
                                        ),
                                    );
                                    return;
                                }
                                built_else = Some(vec![OperationStep::If {
                                    cond: enum_cond(&self.checker.meter, &subj_ref, &variants),
                                    then_steps: branch,
                                    else_steps: built_else,
                                }]);
                            }
                        }
                        if let Some(top) = built_else {
                            for step in self.checker.meter.each(top) {
                                out_steps.push(step);
                            }
                        }
                    }
                }
                CheckedOpStep::MatchTaggedEnum { subject, cases } => {
                    let Some(subj_expr) =
                        self.lower_expr(subject, &LowerCtx::root(), Some(out_steps))
                    else {
                        return;
                    };
                    let subj_ref = if append_path(subj_expr.clone(), "__case").is_some() {
                        subj_expr
                    } else {
                        let Some(hoisted) =
                            self.hoist_let(subject.span, "op_enum", subj_expr, out_steps)
                        else {
                            return;
                        };
                        hoisted
                    };
                    let Some(tag_expr) = append_path(subj_ref.clone(), "__case") else {
                        self.fail(
                            subject.span,
                            "cannot inspect declared `enum` case on a computed expression in an `export operation`; bind it to a `let` first".to_owned(),
                        );
                        return;
                    };
                    let mut lowered_cases: Vec<(Vec<usize>, Vec<OperationStep>)> = Vec::new();
                    for (alts, binding_locals, branch_steps) in self.checker.meter.each(cases) {
                        let mut lowered_branch = Vec::new();
                        for (b_idx, &local) in self.checker.meter.each(binding_locals.iter().enumerate()) {
                            let Some(bind_name) = self.local_vars.get(local).cloned() else {
                                return;
                            };
                            let Some(extract_expr) = self.tagged_extract_expr(
                                subject.span,
                                &subj_ref,
                                &tag_expr,
                                alts,
                                b_idx,
                            ) else {
                                return;
                            };
                            self.steps_emitted = self.steps_emitted.saturating_add(1);
                            if self.steps_emitted > MAX_OPERATION_STEPS {
                                self.fail(
                                    subject.span,
                                    format!(
                                        "operation exceeds maximum of {MAX_OPERATION_STEPS} steps"
                                    ),
                                );
                                return;
                            }
                            lowered_branch.push(OperationStep::Let {
                                bind: bind_name,
                                value: extract_expr,
                            });
                        }
                        self.lower_steps(branch_steps, &mut lowered_branch);
                        if self.failed {
                            return;
                        }
                        let ordinals: Vec<usize> = self
                            .checker
                            .meter
                            .each(alts)
                            .map(|alt| alt.variant)
                            .collect();
                        lowered_cases.push((ordinals, lowered_branch));
                    }
                    let tag_cond = |meter: &super::meter::Meter, tag: &OperationExpr, variants: &[usize]| -> OperationExpr {
                        if variants.len() == 1 {
                            let tag_num = f64::from(u32::try_from(variants[0]).unwrap_or(u32::MAX));
                            OperationExpr::Binary {
                                op: OperationBinOp::Eq,
                                left: Box::new(tag.clone()),
                                right: Box::new(OperationExpr::Number(tag_num)),
                            }
                        } else {
                            let args = meter
                                .each(variants)
                                .map(|&v| {
                                    let tag_num = f64::from(u32::try_from(v).unwrap_or(u32::MAX));
                                    OperationExpr::Binary {
                                        op: OperationBinOp::Eq,
                                        left: Box::new(tag.clone()),
                                        right: Box::new(OperationExpr::Number(tag_num)),
                                    }
                                })
                                .collect();
                            OperationExpr::Logic {
                                op: OperationLogicOp::Or,
                                args,
                            }
                        }
                    };
                    let all_non_final_return = lowered_cases.len() > 1
                        && self
                            .checker
                            .meter
                            .each(&lowered_cases[..lowered_cases.len().saturating_sub(1)])
                            .all(|(variants, branch)| {
                                !variants.is_empty() && steps_always_return(branch)
                            });
                    if all_non_final_return {
                        let last_idx = lowered_cases.len().saturating_sub(1);
                        for (idx, (variants, branch)) in
                            self.checker.meter.each(lowered_cases.into_iter().enumerate())
                        {
                            if idx == last_idx || variants.is_empty() {
                                for step in self.checker.meter.each(branch) {
                                    out_steps.push(step);
                                }
                            } else {
                                self.steps_emitted = self.steps_emitted.saturating_add(1);
                                if self.steps_emitted > MAX_OPERATION_STEPS {
                                    self.fail(
                                        subject.span,
                                        format!(
                                            "operation exceeds maximum of {MAX_OPERATION_STEPS} steps"
                                        ),
                                    );
                                    return;
                                }
                                out_steps.push(OperationStep::If {
                                    cond: tag_cond(&self.checker.meter, &tag_expr, &variants),
                                    then_steps: branch,
                                    else_steps: None,
                                });
                            }
                        }
                    } else {
                        let mut built_else: Option<Vec<OperationStep>> = None;
                        for (variants, branch) in
                            self.checker.meter.each(lowered_cases.into_iter().rev())
                        {
                            if built_else.is_none() && variants.is_empty() {
                                if !branch.is_empty() {
                                    built_else = Some(branch);
                                }
                            } else if built_else.is_none() {
                                built_else = Some(branch);
                            } else {
                                self.steps_emitted = self.steps_emitted.saturating_add(1);
                                if self.steps_emitted > MAX_OPERATION_STEPS {
                                    self.fail(
                                        subject.span,
                                        format!(
                                            "operation exceeds maximum of {MAX_OPERATION_STEPS} steps"
                                        ),
                                    );
                                    return;
                                }
                                built_else = Some(vec![OperationStep::If {
                                    cond: tag_cond(&self.checker.meter, &tag_expr, &variants),
                                    then_steps: branch,
                                    else_steps: built_else,
                                }]);
                            }
                        }
                        if let Some(top) = built_else {
                            for step in self.checker.meter.each(top) {
                                out_steps.push(step);
                            }
                        }
                    }
                }
                CheckedOpStep::MatchOpen { subject, cases } => {
                    let Some(subj_expr) =
                        self.lower_expr(subject, &LowerCtx::root(), Some(out_steps))
                    else {
                        return;
                    };
                    let total_lits: usize = self
                        .checker
                        .meter
                        .each(cases)
                        .map(|(k, _)| match k {
                            OpenCaseKey::Else => 0,
                            OpenCaseKey::Text(vs) => vs.len(),
                            OpenCaseKey::Number(vs) => vs.len(),
                        })
                        .sum();
                    let should_hoist = !is_trivial_match_subject(&subj_expr)
                        || (total_lits > 1
                            && matches!(&subj_expr, OperationExpr::String(s) if s.len() > 32));
                    let subj_ref = if !should_hoist {
                        subj_expr
                    } else {
                        let Some(hoisted) =
                            self.hoist_let(subject.span, "op_match", subj_expr, out_steps)
                        else {
                            return;
                        };
                        hoisted
                    };
                    let mut lowered_cases: Vec<(&OpenCaseKey, Vec<OperationStep>)> = Vec::new();
                    for (key, branch_steps) in self.checker.meter.each(cases) {
                        let mut lowered_branch = Vec::new();
                        self.lower_steps(branch_steps, &mut lowered_branch);
                        if self.failed {
                            return;
                        }
                        lowered_cases.push((key, lowered_branch));
                    }
                    let all_non_final_return = lowered_cases.len() > 1
                        && self
                            .checker
                            .meter
                            .each(lowered_cases.iter().take(lowered_cases.len().saturating_sub(1)))
                            .all(|(key, branch)| {
                                !matches!(key, OpenCaseKey::Else) && steps_always_return(branch)
                            });
                    if all_non_final_return {
                        let last_idx = lowered_cases.len().saturating_sub(1);
                        for (idx, (key, branch)) in
                            self.checker.meter.each(lowered_cases.into_iter().enumerate())
                        {
                            if idx == last_idx || matches!(key, OpenCaseKey::Else) {
                                for step in self.checker.meter.each(branch) {
                                    out_steps.push(step);
                                }
                            } else {
                                let Some(cond_opt) = self.build_open_cond(subject.span, &subj_ref, key) else {
                                    return;
                                };
                                if let Some(cond) = cond_opt {
                                    self.steps_emitted = self.steps_emitted.saturating_add(1);
                                    if self.steps_emitted > MAX_OPERATION_STEPS {
                                        self.fail(
                                            subject.span,
                                            format!(
                                                "operation exceeds maximum of {MAX_OPERATION_STEPS} steps"
                                            ),
                                        );
                                        return;
                                    }
                                    out_steps.push(OperationStep::If {
                                        cond,
                                        then_steps: branch,
                                        else_steps: None,
                                    });
                                }
                            }
                        }
                    } else {
                        let mut built_else: Option<Vec<OperationStep>> = None;
                        for (key, branch) in
                            self.checker.meter.each(lowered_cases.into_iter().rev())
                        {
                            let Some(cond_opt) = self.build_open_cond(subject.span, &subj_ref, key) else {
                                return;
                            };
                            match cond_opt {
                                None => {
                                    built_else = Some(branch);
                                }
                                Some(cond) => {
                                    self.steps_emitted = self.steps_emitted.saturating_add(1);
                                    if self.steps_emitted > MAX_OPERATION_STEPS {
                                        self.fail(
                                            subject.span,
                                            format!(
                                                "operation exceeds maximum of {MAX_OPERATION_STEPS} steps"
                                            ),
                                        );
                                        return;
                                    }
                                    built_else = Some(vec![OperationStep::If {
                                        cond,
                                        then_steps: branch,
                                        else_steps: built_else,
                                    }]);
                                }
                            }
                        }
                        if let Some(top) = built_else {
                            for step in self.checker.meter.each(top) {
                                out_steps.push(step);
                            }
                        }
                    }
                }
                CheckedOpStep::Return { value } => {
                    self.steps_emitted = self.steps_emitted.saturating_add(1);
                    if self.steps_emitted > MAX_OPERATION_STEPS {
                        self.fail(
                            value.span,
                            format!("operation exceeds maximum of {MAX_OPERATION_STEPS} steps"),
                        );
                        return;
                    }
                    let Some(lowered) = self.lower_expr(value, &LowerCtx::root(), Some(out_steps))
                    else {
                        return;
                    };
                    out_steps.push(OperationStep::Return { value: lowered });
                }
            }
        }
    }

    fn lower_expr(
        &mut self,
        expr: &Expr,
        ctx: &LowerCtx<'_>,
        mut hoist: Option<&mut Vec<OperationStep>>,
    ) -> Option<OperationExpr> {
        if self.failed || !self.charge_expr_budget(expr.span, 1, 24) {
            return None;
        }
        if ctx.depth > MAX_OPERATION_DEPTH {
            self.fail(
                expr.span,
                format!("operation expression exceeds maximum nesting depth of {MAX_OPERATION_DEPTH}"),
            );
            return None;
        }
        let next_ctx = ctx.deeper();
        match &expr.kind {
            ExprKind::Number(n) => Some(OperationExpr::Number(*n)),
            ExprKind::Boolean(b) => Some(OperationExpr::Bool(*b)),
            ExprKind::Text(s) => {
                if !self.charge_expr_budget(expr.span, 0, s.len()) {
                    return None;
                }
                Some(OperationExpr::String(s.clone()))
            }
            ExprKind::None => Some(OperationExpr::Null),
            ExprKind::List(items) => {
                if items.len() > MAX_OPERATION_ARRAY_LITERAL_ITEMS {
                    self.fail(
                        expr.span,
                        format!(
                            "list literal in an `export operation` exceeds maximum of {MAX_OPERATION_ARRAY_LITERAL_ITEMS} items"
                        ),
                    );
                    return None;
                }
                let mut lowered = Vec::new();
                for item in self.checker.meter.each(items) {
                    lowered.push(self.lower_expr(item, &next_ctx, hoist.as_deref_mut())?);
                }
                Some(OperationExpr::Array(lowered))
            }
            ExprKind::Read(read) => match read {
                Read::Parameter(idx) => {
                    if let Some(subst) = ctx.fn_subst {
                        let (bound, origin_col_depth) = subst.get(*idx)?;
                        return self.clone_subst_bounded(
                            expr.span,
                            bound,
                            *origin_col_depth,
                            ctx,
                        );
                    }
                    if let Some(name) = self.param_names.get(*idx) {
                        Some(OperationExpr::Input {
                            path: Some(name.clone()),
                        })
                    } else {
                        let var = self.local_vars.get(*idx)?;
                        Some(OperationExpr::Var {
                            name: var.clone(),
                            path: None,
                        })
                    }
                }
                Read::Let(idx) => {
                    let var = self.local_vars.get(*idx)?;
                    Some(OperationExpr::Var {
                        name: var.clone(),
                        path: None,
                    })
                }
                Read::Resource(res_id) => {
                    let res = self.checker.resources.get(res_id.0)?;
                    let name = res.syntax.name.text.clone();
                    if name.len() > MAX_OPERATION_NAME_BYTES {
                        self.fail(
                            expr.span,
                            format!(
                                "resource `{name}` exceeds maximum identifier length of {MAX_OPERATION_NAME_BYTES} bytes"
                            ),
                        );
                        return None;
                    }
                    if is_forbidden_operation_key(&name) {
                        self.fail(
                            expr.span,
                            format!("resource `{name}` uses a forbidden key name"),
                        );
                        return None;
                    }
                    Some(OperationExpr::Var { name, path: None })
                }
                Read::Value { of, value } => {
                    let member_len = self
                        .checker
                        .sets
                        .get(of.set)
                        .and_then(|s| s.members.get(*value))?
                        .len();
                    if !self.charge_expr_budget(expr.span, 0, member_len) {
                        return None;
                    }
                    let member = self
                        .checker
                        .sets
                        .get(of.set)
                        .and_then(|s| s.members.get(*value))?
                        .clone();
                    Some(OperationExpr::String(member))
                }
                Read::Matched(id) => {
                    if ctx.item_id == Some(*id) {
                        return Some(OperationExpr::Item { path: None });
                    }
                    if let Some((_, bound, origin_col_depth)) = self
                        .checker
                        .meter
                        .each(ctx.matched_exprs)
                        .find(|(mid, _, _)| *mid == *id)
                    {
                        return self.clone_subst_bounded(
                            expr.span,
                            bound,
                            *origin_col_depth,
                            ctx,
                        );
                    }
                    self.fail(
                        expr.span,
                        "cannot capture an outer collection item or unbound pattern variable inside a nested collection operation".to_owned(),
                    );
                    None
                }
                _ => {
                    self.fail(
                        expr.span,
                        "this read is not supported inside an `export operation`".to_owned(),
                    );
                    None
                }
            },
            ExprKind::Field { of, field } => {
                let Field::Shape { shape, index } = field else {
                    self.fail(
                        expr.span,
                        "only `shape` field reads are supported inside an `export operation`"
                            .to_owned(),
                    );
                    return None;
                };
                let field_name = self
                    .checker
                    .shapes
                    .get(shape.0)
                    .and_then(|s| s.fields.get(*index))
                    .map(|f| f.name.text.clone())?;
                if is_forbidden_operation_key(&field_name) {
                    self.fail(
                        expr.span,
                        format!("field `{field_name}` uses a forbidden key name"),
                    );
                    return None;
                }
                let base = self.lower_expr(of, &next_ctx, hoist.as_deref_mut())?;
                match append_path(base, &field_name) {
                    Some(expr_with_path) => Some(expr_with_path),
                    None => {
                        self.fail(
                            expr.span,
                            format!(
                                "cannot read `.{field_name}` directly from a computed expression in an `export operation`; bind the expression to a `let` first"
                            ),
                        );
                        None
                    }
                }
            }
            ExprKind::Unwrap(inner) | ExprKind::As(inner) => {
                self.lower_expr(inner, &next_ctx, hoist)
            }
            ExprKind::Not(inner) => {
                let arg = self.lower_expr(inner, &next_ctx, hoist)?;
                Some(OperationExpr::Not(Box::new(arg)))
            }
            ExprKind::Negative(inner) => {
                if let ExprKind::Number(n) = inner.kind {
                    let negated = if -n == 0.0 { 0.0 } else { -n };
                    return Some(OperationExpr::Number(negated));
                }
                let right = self.lower_expr(inner, &next_ctx, hoist)?;
                if let OperationExpr::Number(n) = right {
                    let negated = if -n == 0.0 { 0.0 } else { -n };
                    return Some(OperationExpr::Number(negated));
                }
                if !self.charge_expr_budget(expr.span, 1, 16) {
                    return None;
                }
                Some(OperationExpr::Binary {
                    op: OperationBinOp::Sub,
                    left: Box::new(OperationExpr::Number(0.0)),
                    right: Box::new(right),
                })
            }
            ExprKind::Given { value, equal } => {
                let left = self.lower_expr(value, &next_ctx, hoist)?;
                if !self.charge_expr_budget(expr.span, 1, 8) {
                    return None;
                }
                Some(OperationExpr::Binary {
                    op: if *equal {
                        OperationBinOp::Eq
                    } else {
                        OperationBinOp::Neq
                    },
                    left: Box::new(left),
                    right: Box::new(OperationExpr::Null),
                })
            }
            ExprKind::IsVariant { value, of, variant } => {
                let mut base = self.lower_expr(value, &next_ctx, hoist.as_deref_mut())?;
                if append_path(base.clone(), "__case").is_none() {
                    if let Some(steps) = hoist.as_deref_mut() {
                        base = self.hoist_let(value.span, "op_enum", base, steps)?;
                    } else {
                        self.fail_with_fix(
                            value.span,
                            "cannot test `is` on a computed expression inside a lazy expression or collection lambda in an `export operation`".to_owned(),
                            "Bind the expression with `let v = …` before the expression, then test `v is …`.".to_owned(),
                        );
                        return None;
                    }
                }
                let Some(tag_expr) = append_path(base, "__case") else {
                    self.fail(value.span, "cannot read enum tag in `export operation`".to_owned());
                    return None;
                };
                if self.checker.tagged_enums.get(of.0).and_then(|info| info.variants.get(*variant)).is_none() {
                    return None;
                }
                if !self.charge_expr_budget(expr.span, 3, 24) {
                    return None;
                }
                let tag_num = f64::from(u32::try_from(*variant).unwrap_or(u32::MAX));
                Some(OperationExpr::Binary {
                    op: OperationBinOp::Eq,
                    left: Box::new(tag_expr),
                    right: Box::new(OperationExpr::Number(tag_num)),
                })
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let is_lazy = matches!(
                    operator,
                    Operator::Otherwise | Operator::And | Operator::Or
                );
                let l = self.lower_expr(left, &next_ctx, hoist.as_deref_mut())?;
                let r = if is_lazy {
                    self.lower_expr(right, &next_ctx, None)?
                } else {
                    self.lower_expr(right, &next_ctx, hoist)?
                };
                match operator {
                    Operator::Otherwise => Some(OperationExpr::Coalesce(vec![l, r])),
                    Operator::And => Some(OperationExpr::Logic {
                        op: OperationLogicOp::And,
                        args: vec![l, r],
                    }),
                    Operator::Or => Some(OperationExpr::Logic {
                        op: OperationLogicOp::Or,
                        args: vec![l, r],
                    }),
                    Operator::Equal => Some(OperationExpr::Binary {
                        op: OperationBinOp::Eq,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::NotEqual => Some(OperationExpr::Binary {
                        op: OperationBinOp::Neq,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::Less => Some(OperationExpr::Binary {
                        op: OperationBinOp::Lt,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::AtMost => Some(OperationExpr::Binary {
                        op: OperationBinOp::Lte,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::Greater => Some(OperationExpr::Binary {
                        op: OperationBinOp::Gt,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::AtLeast => Some(OperationExpr::Binary {
                        op: OperationBinOp::Gte,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::Add => Some(OperationExpr::Binary {
                        op: OperationBinOp::Add,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::Subtract => Some(OperationExpr::Binary {
                        op: OperationBinOp::Sub,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::Multiply => Some(OperationExpr::Binary {
                        op: OperationBinOp::Mul,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::Divide => Some(OperationExpr::Binary {
                        op: OperationBinOp::Div,
                        left: Box::new(l),
                        right: Box::new(r),
                    }),
                    Operator::Remainder => {
                        self.fail(
                            expr.span,
                            "`%` remainder is not supported inside an `export operation`"
                                .to_owned(),
                        );
                        None
                    }
                }
            }
            ExprKind::If {
                condition,
                then,
                otherwise,
            } => {
                let cond = self.lower_expr(condition, &next_ctx, hoist)?;
                let then_expr = self.lower_expr(then, &next_ctx, None)?;
                let else_expr = self.lower_expr(otherwise, &next_ctx, None)?;
                Some(OperationExpr::If {
                    cond: Box::new(cond),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                })
            }
            ExprKind::Match { value, cases } => {
                let mut subj = self.lower_expr(value, &next_ctx, hoist.as_deref_mut())?;
                let is_open = matches!(value.ty, Ty::Text | Ty::Number);
                let is_tagged = matches!(value.ty, Ty::TaggedEnum(_));
                let total_lits: usize = self
                    .checker
                    .meter
                    .each(cases)
                    .map(|c| match &c.pattern {
                        out::Pattern::Text(vs) => vs.len(),
                        out::Pattern::Number(vs) => vs.len(),
                        out::Pattern::Enum { values, .. } => values.len(),
                        out::Pattern::TaggedVariant { alts, .. } => alts.len(),
                        _ => 0,
                    })
                    .sum();
                let large_str_subj =
                    total_lits > 1 && matches!(&subj, OperationExpr::String(s) if s.len() > 32);
                let needs_tag_hoist = is_tagged && append_path(subj.clone(), "__case").is_none();
                if needs_tag_hoist || !is_trivial_match_subject(&subj) || (large_str_subj && hoist.is_some()) {
                    if let Some(steps) = hoist.as_deref_mut() {
                        subj = self.hoist_let(value.span, "op_match", subj, steps)?;
                    } else if is_open || needs_tag_hoist {
                        self.fail_with_fix(
                            value.span,
                            "computed `match` subject cannot be evaluated inside a lazy expression (`and`/`or`/`? :`/`??`), nested `match` arm, or collection lambda in an `export operation`".to_owned(),
                            "Guard with an `if` step or bind `let s = …` before the expression, then match `s`.".to_owned(),
                        );
                        return None;
                    }
                }
                let tagged_tag = if is_tagged {
                    append_path(subj.clone(), "__case")
                } else {
                    None
                };
                let mut acc: Option<OperationExpr> = None;
                for case in self.checker.meter.each(cases.iter().rev()) {
                    let mut extended: Vec<(usize, OperationExpr, usize)> = Vec::new();
                    for item in self.checker.meter.each(ctx.matched_exprs) {
                        extended.push(item.clone());
                    }
                    if let Some(id) = case.declares {
                        extended.push((id, subj.clone(), ctx.collection_depth));
                    }
                    if let out::Pattern::TaggedVariant { alts, .. } = &case.pattern
                        && !case.bindings.is_empty()
                    {
                        let Some(ref tag_expr) = tagged_tag else {
                            self.fail(case.span, "cannot extract enum payload from computed subject in `export operation`".to_owned());
                            return None;
                        };
                        for (b_idx, &(mid, _)) in self.checker.meter.each(case.bindings.iter().enumerate()) {
                            let extracted = self.tagged_extract_expr(
                                case.span,
                                &subj,
                                tag_expr,
                                alts,
                                b_idx,
                            )?;
                            extended.push((mid, extracted, ctx.collection_depth));
                        }
                    }
                    let case_ctx = LowerCtx {
                        depth: next_ctx.depth,
                        collection_depth: ctx.collection_depth,
                        item_id: ctx.item_id,
                        fn_subst: ctx.fn_subst,
                        matched_exprs: &extended,
                    };
                    let val_expr = self.lower_expr(&case.value, &case_ctx, None)?;
                    acc = match (&case.pattern, acc) {
                        (out::Pattern::Else, _) => Some(val_expr),
                        (out::Pattern::None | out::Pattern::NotGiven, Some(other)) => {
                            let cond_subj = self.clone_subst_bounded(
                                case.span,
                                &subj,
                                ctx.collection_depth,
                                &next_ctx,
                            )?;
                            if !self.charge_expr_budget(case.span, 3, 48) {
                                return None;
                            }
                            Some(OperationExpr::If {
                                cond: Box::new(OperationExpr::Binary {
                                    op: OperationBinOp::Eq,
                                    left: Box::new(cond_subj),
                                    right: Box::new(OperationExpr::Null),
                                }),
                                then_expr: Box::new(val_expr),
                                else_expr: Box::new(other),
                            })
                        }
                        (out::Pattern::None | out::Pattern::NotGiven, None) => Some(val_expr),
                        (
                            out::Pattern::Enum { .. }
                            | out::Pattern::TaggedVariant { .. }
                            | out::Pattern::Text(_)
                            | out::Pattern::Number(_),
                            None,
                        ) => Some(val_expr),
                        (out::Pattern::TaggedVariant { alts, .. }, Some(other)) => {
                            let Some(ref tag_expr) = tagged_tag else {
                                self.fail(case.span, "cannot match enum tag in `export operation`".to_owned());
                                return None;
                            };
                            let mut checks = Vec::new();
                            for alt in self.checker.meter.each(alts) {
                                let cond_tag = self.clone_subst_bounded(
                                    case.span,
                                    tag_expr,
                                    ctx.collection_depth,
                                    &next_ctx,
                                )?;
                                if !self.charge_expr_budget(case.span, 3, 48) {
                                    return None;
                                }
                                let tag_num = f64::from(u32::try_from(alt.variant).unwrap_or(u32::MAX));
                                checks.push(OperationExpr::Binary {
                                    op: OperationBinOp::Eq,
                                    left: Box::new(cond_tag),
                                    right: Box::new(OperationExpr::Number(tag_num)),
                                });
                            }
                            let cond = match checks.len() {
                                0 => OperationExpr::Bool(false),
                                1 => checks.pop().unwrap_or(OperationExpr::Bool(false)),
                                _ => OperationExpr::Logic {
                                    op: OperationLogicOp::Or,
                                    args: checks,
                                },
                            };
                            Some(OperationExpr::If {
                                cond: Box::new(cond),
                                then_expr: Box::new(val_expr),
                                else_expr: Box::new(other),
                            })
                        }
                        (out::Pattern::Enum { of, values }, Some(other)) => {
                            let matched_names: Vec<String> = self
                                .checker
                                .sets
                                .get(of.set)
                                .map(|s| {
                                    self.checker
                                        .meter
                                        .each(values)
                                        .filter_map(|&pos| s.members.get(pos).cloned())
                                        .collect()
                                })
                                .unwrap_or_default();
                            let mut checks = Vec::new();
                            for member in self.checker.meter.each(matched_names) {
                                let cond_subj = self.clone_subst_bounded(
                                    case.span,
                                    &subj,
                                    ctx.collection_depth,
                                    &next_ctx,
                                )?;
                                if !self.charge_expr_budget(case.span, 3, 48) {
                                    return None;
                                }
                                checks.push(OperationExpr::Binary {
                                    op: OperationBinOp::Eq,
                                    left: Box::new(cond_subj),
                                    right: Box::new(OperationExpr::String(member)),
                                });
                            }
                            let cond = match checks.len() {
                                0 => OperationExpr::Bool(false),
                                1 => checks.pop().unwrap_or(OperationExpr::Bool(false)),
                                _ => OperationExpr::Logic {
                                    op: OperationLogicOp::Or,
                                    args: checks,
                                },
                            };
                            Some(OperationExpr::If {
                                cond: Box::new(cond),
                                then_expr: Box::new(val_expr),
                                else_expr: Box::new(other),
                            })
                        }
                        (out::Pattern::Text(values), Some(other)) => {
                            let mut checks = Vec::new();
                            for text in self.checker.meter.each(values) {
                                let cond_subj = self.clone_subst_bounded(
                                    case.span,
                                    &subj,
                                    ctx.collection_depth,
                                    &next_ctx,
                                )?;
                                if !self.charge_expr_budget(case.span, 3, text.len().saturating_add(48)) {
                                    return None;
                                }
                                checks.push(OperationExpr::Binary {
                                    op: OperationBinOp::Eq,
                                    left: Box::new(cond_subj),
                                    right: Box::new(OperationExpr::String(text.clone())),
                                });
                            }
                            let cond = match checks.len() {
                                0 => OperationExpr::Bool(false),
                                1 => checks.pop().unwrap_or(OperationExpr::Bool(false)),
                                _ => OperationExpr::Logic {
                                    op: OperationLogicOp::Or,
                                    args: checks,
                                },
                            };
                            Some(OperationExpr::If {
                                cond: Box::new(cond),
                                then_expr: Box::new(val_expr),
                                else_expr: Box::new(other),
                            })
                        }
                        (out::Pattern::Number(values), Some(other)) => {
                            let mut checks = Vec::new();
                            for &num in self.checker.meter.each(values) {
                                let cond_subj = self.clone_subst_bounded(
                                    case.span,
                                    &subj,
                                    ctx.collection_depth,
                                    &next_ctx,
                                )?;
                                if !self.charge_expr_budget(case.span, 3, 48) {
                                    return None;
                                }
                                checks.push(OperationExpr::Binary {
                                    op: OperationBinOp::Eq,
                                    left: Box::new(cond_subj),
                                    right: Box::new(OperationExpr::Number(num)),
                                });
                            }
                            let cond = match checks.len() {
                                0 => OperationExpr::Bool(false),
                                1 => checks.pop().unwrap_or(OperationExpr::Bool(false)),
                                _ => OperationExpr::Logic {
                                    op: OperationLogicOp::Or,
                                    args: checks,
                                },
                            };
                            Some(OperationExpr::If {
                                cond: Box::new(cond),
                                then_expr: Box::new(val_expr),
                                else_expr: Box::new(other),
                            })
                        }
                    };
                }
                acc
            }
            ExprKind::Call(call) => match call {
                Call::TaggedVariant { of, variant, arguments } => {
                    if self.checker.tagged_enums.get(of.0).and_then(|info| info.variants.get(*variant)).is_none() {
                        return None;
                    }
                    if !self.charge_expr_budget(expr.span, 2, 16) {
                        return None;
                    }
                    self.checker.meter.charge(arguments.len().saturating_add(1));
                    let mut pairs = Vec::with_capacity(arguments.len().saturating_add(1)); // unmetered: charged above
                    let tag_num = f64::from(u32::try_from(*variant).unwrap_or(u32::MAX));
                    pairs.push(("__case".to_owned(), OperationExpr::Number(tag_num)));
                    for (idx, arg) in self.checker.meter.each(arguments.iter().enumerate()) {
                        let lowered = self.lower_expr(arg, &next_ctx, hoist.as_deref_mut())?;
                        pairs.push((format!("__f{idx}"), lowered));
                    }
                    Some(OperationExpr::Object(pairs))
                }
                Call::Shape { shape, spread, fields } => {
                    let base_op = if let Some(base) = spread {
                        let lowered = self.lower_expr(base, &next_ctx, hoist.as_deref_mut())?;
                        if !is_trivial_ref(&lowered) {
                            self.fail(
                                base.span,
                                "cannot spread a computed expression directly in an `export operation`; bind the expression to a `let` first".to_owned(),
                            );
                            return None;
                        }
                        Some((base.span, lowered))
                    } else {
                        None
                    };
                    let field_names: Vec<String> = self
                        .checker
                        .shapes
                        .get(shape.0)
                        .map(|s| {
                            self.checker
                                .meter
                                .each(&s.fields)
                                .map(|f| f.name.text.clone())
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut pairs = Vec::new();
                    for (name, field_src) in self.checker.meter.each(field_names.into_iter().zip(fields)) {
                        if is_forbidden_operation_key(&name) {
                            let err_span = match field_src {
                                ShapeField::Explicit(val) => val.span,
                                ShapeField::Copied { .. } => expr.span,
                            };
                            self.fail(
                                err_span,
                                format!("shape field `{name}` uses a forbidden key name"),
                            );
                            return None;
                        }
                        let lowered = match field_src {
                            ShapeField::Explicit(val) => {
                                self.lower_expr(val, &next_ctx, hoist.as_deref_mut())?
                            }
                            ShapeField::Copied { field_name, .. } => {
                                let Some((base_span, ref base_expr)) = base_op else {
                                    self.fail(expr.span, "copied shape field without spread base".to_owned());
                                    return None;
                                };
                                if is_forbidden_operation_key(field_name) {
                                    self.fail(
                                        base_span,
                                        format!("field `{field_name}` uses a forbidden key name"),
                                    );
                                    return None;
                                }
                                if !self.charge_expr_budget(base_span, 1, field_name.len().saturating_add(24)) {
                                    return None;
                                }
                                match append_path(base_expr.clone(), field_name) {
                                    Some(expr_with_path) => expr_with_path,
                                    None => {
                                        self.fail(
                                            base_span,
                                            format!(
                                                "cannot read `.{field_name}` from spread base in an `export operation`; bind the expression to a `let` first"
                                            ),
                                        );
                                        return None;
                                    }
                                }
                            }
                        };
                        pairs.push((name, lowered));
                    }
                    Some(OperationExpr::Object(pairs))
                }
                Call::Function {
                    function,
                    arguments,
                } => {
                    let Some(fn_info) = self.checker.functions.get(function.0) else {
                        return None;
                    };
                    let param_count = fn_info.signature.parameters.len();
                    let Some(body) = fn_info.body.clone() else {
                        return None;
                    };
                    let mut arg_values: Vec<(OperationExpr, usize)> = Vec::new();
                    for param_idx in self.checker.meter.each(0..param_count) {
                        let matched_arg = self
                            .checker
                            .meter
                            .each(arguments)
                            .find(|a| a.to == out::To::Parameter(param_idx));
                        match matched_arg {
                            Some(arg) => {
                                arg_values.push((
                                    self.lower_expr(&arg.value, &next_ctx, hoist.as_deref_mut())?,
                                    ctx.collection_depth,
                                ));
                            }
                            None => arg_values.push((OperationExpr::Null, ctx.collection_depth)),
                        }
                    }
                    let fn_ctx = LowerCtx {
                        depth: next_ctx.depth,
                        collection_depth: ctx.collection_depth,
                        item_id: None,
                        fn_subst: Some(&arg_values),
                        matched_exprs: &[],
                    };
                    self.lower_expr(&body, &fn_ctx, hoist)
                }
                Call::BuiltinLength(inner) => {
                    // Lower `length(filter(xs, x => x.field == val))` or
                    // `length(filter(xs, x => x.bool_field))` directly into `count_where`
                    // when the predicate matches an item field comparison.
                    if let ExprKind::Call(Call::BuiltinFilter {
                        list,
                        item_id,
                        body,
                    }) = &inner.kind
                        && let Some((field, eq_expr)) = self.try_count_where(body, *item_id, &next_ctx)
                    {
                        let items = self.lower_expr(list, &next_ctx, hoist)?;
                        return Some(OperationExpr::CountWhere {
                            items: Box::new(items),
                            field,
                            equals: Box::new(eq_expr),
                        });
                    }
                    if self.failed {
                        return None;
                    }
                    let arg = self.lower_expr(inner, &next_ctx, hoist)?;
                    Some(OperationExpr::Len(Box::new(arg)))
                }
                Call::BuiltinAbs(inner) => {
                    let arg = self.lower_expr(inner, &next_ctx, hoist)?;
                    if let OperationExpr::Number(n) = arg {
                        return Some(OperationExpr::Number(if n == 0.0 { 0.0 } else { n.abs() }));
                    }
                    let (arg_nodes, arg_depth, arg_bytes) = self.measure_op_expr(&arg)?;
                    if ctx.depth.saturating_add(arg_depth).saturating_add(2) > MAX_OPERATION_DEPTH {
                        self.fail(
                            expr.span,
                            format!("operation expression exceeds maximum nesting depth of {MAX_OPERATION_DEPTH}"),
                        );
                        return None;
                    }
                    // Lowering `abs(arg)` into `if arg < 0 then 0 - arg else arg` duplicates `arg` twice
                    // and adds 5 wrapper nodes (`if`, `<`, `0`, `-`, `0`). Charge nodes & bytes before cloning.
                    let added_nodes = arg_nodes.saturating_mul(2).saturating_add(5);
                    let added_bytes = arg_bytes.saturating_mul(2).saturating_add(80);
                    if !self.charge_expr_budget(expr.span, added_nodes, added_bytes) {
                        return None;
                    }
                    Some(OperationExpr::If {
                        cond: Box::new(OperationExpr::Binary {
                            op: OperationBinOp::Lt,
                            left: Box::new(arg.clone()),
                            right: Box::new(OperationExpr::Number(0.0)),
                        }),
                        then_expr: Box::new(OperationExpr::Binary {
                            op: OperationBinOp::Sub,
                            left: Box::new(OperationExpr::Number(0.0)),
                            right: Box::new(arg.clone()),
                        }),
                        else_expr: Box::new(arg),
                    })
                }
                Call::BuiltinFilter {
                    list,
                    item_id,
                    body,
                } => {
                    let items = self.lower_expr(list, &next_ctx, hoist)?;
                    let body_ctx = LowerCtx {
                        depth: next_ctx.depth,
                        collection_depth: ctx.collection_depth.saturating_add(1),
                        item_id: Some(*item_id),
                        fn_subst: ctx.fn_subst,
                        matched_exprs: ctx.matched_exprs,
                    };
                    let where_expr = self.lower_expr(body, &body_ctx, None)?;
                    Some(OperationExpr::Filter {
                        items: Box::new(items),
                        where_expr: Box::new(where_expr),
                    })
                }
                Call::BuiltinCount {
                    list,
                    item_id,
                    body,
                } => {
                    if let Some((field, eq_expr)) = self.try_count_where(body, *item_id, &next_ctx) {
                        let items = self.lower_expr(list, &next_ctx, hoist)?;
                        return Some(OperationExpr::CountWhere {
                            items: Box::new(items),
                            field,
                            equals: Box::new(eq_expr),
                        });
                    }
                    if self.failed {
                        return None;
                    }
                    let items = self.lower_expr(list, &next_ctx, hoist)?;
                    let body_ctx = LowerCtx {
                        depth: next_ctx.depth.saturating_add(1),
                        collection_depth: ctx.collection_depth.saturating_add(1),
                        item_id: Some(*item_id),
                        fn_subst: ctx.fn_subst,
                        matched_exprs: ctx.matched_exprs,
                    };
                    let where_expr = self.lower_expr(body, &body_ctx, None)?;
                    if !self.charge_expr_budget(expr.span, 1, 24) {
                        return None;
                    }
                    Some(OperationExpr::Len(Box::new(OperationExpr::Filter {
                        items: Box::new(items),
                        where_expr: Box::new(where_expr),
                    })))
                }
                Call::BuiltinAny {
                    list,
                    item_id,
                    body,
                } => {
                    let items = self.lower_expr(list, &next_ctx, hoist)?;
                    let body_ctx = LowerCtx {
                        depth: next_ctx.depth.saturating_add(2),
                        collection_depth: ctx.collection_depth.saturating_add(1),
                        item_id: Some(*item_id),
                        fn_subst: ctx.fn_subst,
                        matched_exprs: ctx.matched_exprs,
                    };
                    let where_expr = self.lower_expr(body, &body_ctx, None)?;
                    if !self.charge_expr_budget(expr.span, 3, 64) {
                        return None;
                    }
                    Some(OperationExpr::Binary {
                        op: OperationBinOp::Gt,
                        left: Box::new(OperationExpr::Len(Box::new(OperationExpr::Filter {
                            items: Box::new(items),
                            where_expr: Box::new(where_expr),
                        }))),
                        right: Box::new(OperationExpr::Number(0.0)),
                    })
                }
                Call::BuiltinAll {
                    list,
                    item_id,
                    body,
                } => {
                    let items = self.lower_expr(list, &next_ctx, hoist)?;
                    let body_ctx = LowerCtx {
                        depth: next_ctx.depth.saturating_add(3),
                        collection_depth: ctx.collection_depth.saturating_add(1),
                        item_id: Some(*item_id),
                        fn_subst: ctx.fn_subst,
                        matched_exprs: ctx.matched_exprs,
                    };
                    let where_expr = self.lower_expr(body, &body_ctx, None)?;
                    if !self.charge_expr_budget(expr.span, 4, 88) {
                        return None;
                    }
                    Some(OperationExpr::Binary {
                        op: OperationBinOp::Eq,
                        left: Box::new(OperationExpr::Len(Box::new(OperationExpr::Filter {
                            items: Box::new(items),
                            where_expr: Box::new(OperationExpr::Not(Box::new(where_expr))),
                        }))),
                        right: Box::new(OperationExpr::Number(0.0)),
                    })
                }
                Call::BuiltinContains { list, value } => {
                    let items = self.lower_expr(list, &next_ctx, hoist.as_deref_mut())?;
                    let val_expr = self.lower_expr(value, &next_ctx, hoist.as_deref_mut())?;
                    if self.op_expr_has_free_item(&val_expr) {
                        self.fail(
                            value.span,
                            "cannot capture an outer collection item inside `contains`; bind the outer value with `let` or restructure".to_owned(),
                        );
                        return None;
                    }
                    let val_ref = if is_trivial_collection_val(&val_expr) {
                        val_expr
                    } else if let Some(steps) = hoist.as_deref_mut() {
                        self.hoist_let(value.span, "op_val", val_expr, steps)?
                    } else {
                        self.fail_with_fix(
                            value.span,
                            "computed value in `contains` cannot be evaluated inside a lazy expression (`and`/`or`/`? :`/`??`), `match` arm, or collection lambda in an `export operation`".to_owned(),
                            "Guard with an `if` step or bind `let v = …` before the expression, then call `contains(xs, v)`.".to_owned(),
                        );
                        return None;
                    };
                    if !self.charge_expr_budget(expr.span, 5, 112) {
                        return None;
                    }
                    Some(OperationExpr::Binary {
                        op: OperationBinOp::Gt,
                        left: Box::new(OperationExpr::Len(Box::new(OperationExpr::Filter {
                            items: Box::new(items),
                            where_expr: Box::new(OperationExpr::Binary {
                                op: OperationBinOp::Eq,
                                left: Box::new(OperationExpr::Item { path: None }),
                                right: Box::new(val_ref),
                            }),
                        }))),
                        right: Box::new(OperationExpr::Number(0.0)),
                    })
                }
                Call::BuiltinRemove { list, value } => {
                    let items = self.lower_expr(list, &next_ctx, hoist.as_deref_mut())?;
                    let val_expr = self.lower_expr(value, &next_ctx, hoist.as_deref_mut())?;
                    if self.op_expr_has_free_item(&val_expr) {
                        self.fail(
                            value.span,
                            "cannot capture an outer collection item inside `remove`; bind the outer value with `let` or restructure".to_owned(),
                        );
                        return None;
                    }
                    let val_ref = if is_trivial_collection_val(&val_expr) {
                        val_expr
                    } else if let Some(steps) = hoist.as_deref_mut() {
                        self.hoist_let(value.span, "op_val", val_expr, steps)?
                    } else {
                        self.fail_with_fix(
                            value.span,
                            "computed value in `remove` cannot be evaluated inside a lazy expression (`and`/`or`/`? :`/`??`), `match` arm, or collection lambda in an `export operation`".to_owned(),
                            "Guard with an `if` step or bind `let v = …` before the expression, then call `remove(xs, v)`.".to_owned(),
                        );
                        return None;
                    };
                    if !self.charge_expr_budget(expr.span, 3, 72) {
                        return None;
                    }
                    Some(OperationExpr::Filter {
                        items: Box::new(items),
                        where_expr: Box::new(OperationExpr::Binary {
                            op: OperationBinOp::Neq,
                            left: Box::new(OperationExpr::Item { path: None }),
                            right: Box::new(val_ref),
                        }),
                    })
                }
                Call::BuiltinFind { .. } => {
                    self.fail(
                        expr.span,
                        "`find` is not supported inside an `export operation`".to_owned(),
                    );
                    None
                }
                Call::BuiltinAppend { .. } => {
                    self.fail(
                        expr.span,
                        "`append` is not supported inside an `export operation`".to_owned(),
                    );
                    None
                }
                Call::BuiltinToggle { .. } => {
                    self.fail(
                        expr.span,
                        "`toggle` is not supported inside an `export operation`".to_owned(),
                    );
                    None
                }
                Call::BuiltinMap {
                    list,
                    item_id,
                    body,
                } => {
                    let mut shape_body = body.as_ref();
                    while let ExprKind::As(inner) = &shape_body.kind {
                        if !self.checker.meter.charge(1) {
                            return None;
                        }
                        shape_body = inner;
                    }
                    let ExprKind::Call(Call::Shape { shape, spread, fields }) = &shape_body.kind else {
                        self.fail(
                            body.span,
                            "`map` inside an `export operation` must construct a `shape` so it lowers to bounded projection"
                                .to_owned(),
                        );
                        return None;
                    };
                    let items = self.lower_expr(list, &next_ctx, hoist)?;
                    let field_names: Vec<String> = self
                        .checker
                        .shapes
                        .get(shape.0)
                        .map(|s| {
                            self.checker
                                .meter
                                .each(&s.fields)
                                .map(|f| f.name.text.clone())
                                .collect()
                        })
                        .unwrap_or_default();
                    let body_ctx = LowerCtx {
                        depth: next_ctx.depth,
                        collection_depth: ctx.collection_depth.saturating_add(1),
                        item_id: Some(*item_id),
                        fn_subst: ctx.fn_subst,
                        matched_exprs: ctx.matched_exprs,
                    };
                    let base_op = if let Some(base) = spread {
                        let lowered = self.lower_expr(base, &body_ctx, None)?;
                        if !is_trivial_ref(&lowered) {
                            self.fail(
                                base.span,
                                "cannot spread a computed expression directly inside `map` in an `export operation`; bind the expression to a `let` first".to_owned(),
                            );
                            return None;
                        }
                        Some((base.span, lowered))
                    } else {
                        None
                    };
                    let mut pairs = Vec::new();
                    for (name, field_src) in self.checker.meter.each(field_names.into_iter().zip(fields)) {
                        if is_forbidden_operation_key(&name) {
                            let err_span = match field_src {
                                ShapeField::Explicit(val) => val.span,
                                ShapeField::Copied { .. } => body.span,
                            };
                            self.fail(
                                err_span,
                                format!("shape field `{name}` uses a forbidden key name"),
                            );
                            return None;
                        }
                        let lowered = match field_src {
                            ShapeField::Explicit(val) => self.lower_expr(val, &body_ctx, None)?,
                            ShapeField::Copied { field_name, .. } => {
                                let Some((base_span, ref base_expr)) = base_op else {
                                    self.fail(body.span, "copied shape field without spread base".to_owned());
                                    return None;
                                };
                                if is_forbidden_operation_key(field_name) {
                                    self.fail(
                                        base_span,
                                        format!("field `{field_name}` uses a forbidden key name"),
                                    );
                                    return None;
                                }
                                if !self.charge_expr_budget(base_span, 1, field_name.len().saturating_add(24)) {
                                    return None;
                                }
                                match append_path(base_expr.clone(), field_name) {
                                    Some(expr_with_path) => expr_with_path,
                                    None => {
                                        self.fail(
                                            base_span,
                                            format!(
                                                "cannot read `.{field_name}` from spread base inside `map` in an `export operation`"
                                            ),
                                        );
                                        return None;
                                    }
                                }
                            }
                        };
                        pairs.push((name, lowered));
                    }
                    Some(OperationExpr::Project {
                        items: Box::new(items),
                        fields: pairs,
                    })
                }
                Call::BuiltinRound { value, digits } => {
                    let arg = self.lower_expr(value, &next_ctx, hoist)?;
                    Some(OperationExpr::Round {
                        arg: Box::new(arg),
                        digits: *digits,
                    })
                }
                Call::BuiltinSum { list, field } => {
                    let items = self.lower_expr(list, &next_ctx, hoist)?;
                    Some(OperationExpr::Sum {
                        items: Box::new(items),
                        field: field.clone(),
                    })
                }
                Call::BuiltinSortBy { list, field, desc } => {
                    let items = self.lower_expr(list, &next_ctx, hoist)?;
                    Some(OperationExpr::SortBy {
                        items: Box::new(items),
                        field: field.clone(),
                        dir: Some(if *desc {
                            OperationSortDir::Desc
                        } else {
                            OperationSortDir::Asc
                        }),
                    })
                }
                _ => {
                    self.fail(
                        expr.span,
                        "this call is not supported inside an `export operation`".to_owned(),
                    );
                    None
                }
            },
            ExprKind::Index { .. } | ExprKind::Template(_) | ExprKind::Duration(_) => {
                self.fail(
                    expr.span,
                    "this expression form is not supported inside an `export operation`".to_owned(),
                );
                None
            }
            ExprKind::Refused => None,
        }
    }

    fn try_count_where(
        &mut self,
        body: &Expr,
        item_id: usize,
        ctx: &LowerCtx<'_>,
    ) -> Option<(String, OperationExpr)> {
        if let Some(path) = self.checker.extract_item_field_path(body, item_id) {
            return Some((path, OperationExpr::Bool(true)));
        }
        if let ExprKind::Not(inner) = &body.kind
            && let Some(path) = self.checker.extract_item_field_path(inner, item_id)
        {
            return Some((path, OperationExpr::Bool(false)));
        }
        if let ExprKind::Binary {
            operator: Operator::Equal,
            left,
            right,
        } = &body.kind
        {
            if let Some(path) = self.checker.extract_item_field_path(left, item_id)
                && !expr_reads_matched(right, item_id)
            {
                let eq = self.lower_expr(right, ctx, None)?;
                return Some((path, eq));
            }
            if let Some(path) = self.checker.extract_item_field_path(right, item_id)
                && !expr_reads_matched(left, item_id)
            {
                let eq = self.lower_expr(left, ctx, None)?;
                return Some((path, eq));
            }
        }
        None
    }
}

struct LowerCtx<'a> {
    depth: usize,
    collection_depth: usize,
    item_id: Option<usize>,
    fn_subst: Option<&'a [(OperationExpr, usize)]>,
    matched_exprs: &'a [(usize, OperationExpr, usize)],
}

impl<'a> LowerCtx<'a> {
    const fn root() -> Self {
        Self {
            depth: 0,
            collection_depth: 0,
            item_id: None,
            fn_subst: None,
            matched_exprs: &[],
        }
    }

    const fn deeper(&self) -> Self {
        Self {
            depth: self.depth.saturating_add(1),
            collection_depth: self.collection_depth,
            item_id: self.item_id,
            fn_subst: self.fn_subst,
            matched_exprs: self.matched_exprs,
        }
    }
}

fn is_trivial_ref(expr: &OperationExpr) -> bool {
    matches!(
        expr,
        OperationExpr::Input { .. } | OperationExpr::Var { .. } | OperationExpr::Item { .. }
    )
}

fn is_trivial_match_subject(expr: &OperationExpr) -> bool {
    matches!(
        expr,
        OperationExpr::Null
            | OperationExpr::Bool(_)
            | OperationExpr::Number(_)
            | OperationExpr::String(_)
            | OperationExpr::Input { .. }
            | OperationExpr::Var { .. }
            | OperationExpr::Item { .. }
    )
}

fn is_trivial_collection_val(expr: &OperationExpr) -> bool {
    matches!(
        expr,
        OperationExpr::Null
            | OperationExpr::Bool(_)
            | OperationExpr::Number(_)
            | OperationExpr::String(_)
            | OperationExpr::Input { .. }
            | OperationExpr::Var { .. }
    )
}

fn append_path(base: OperationExpr, field: &str) -> Option<OperationExpr> {
    let join = |prev: Option<String>| -> Option<String> {
        let next = match prev {
            Some(p) => format!("{p}.{field}"),
            None => field.to_owned(),
        };
        is_valid_operation_path(&next).then_some(next)
    };
    match base {
        OperationExpr::Input { path } => Some(OperationExpr::Input { path: Some(join(path)?) }),
        OperationExpr::Var { name, path } => Some(OperationExpr::Var {
            name,
            path: Some(join(path)?),
        }),
        OperationExpr::Item { path } => Some(OperationExpr::Item { path: Some(join(path)?) }),
        _ => None,
    }
}

fn sanitize_var_base(raw: &str) -> String {
    const MAX_SANITIZED_BASE: usize = 48;
    let mut out = String::new();
    for ch in raw.chars() { // unmetered: capped at MAX_SANITIZED_BASE <= 48 ASCII bytes
        if out.len() >= MAX_SANITIZED_BASE {
            break;
        }
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' {
            out.push(ch);
        } else if ch.is_ascii_uppercase() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    if out.is_empty()
        || !out.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || is_forbidden_operation_key(&out)
    {
        format!("op_{out}")
    } else {
        out
    }
}

fn expr_reads_matched(expr: &Expr, item_id: usize) -> bool {
    let mut found = false;
    let mut stack = vec![expr];
    while let Some(node) = stack.pop() { // unmetered: bounded AST depth checked by reader
        if let ExprKind::Read(Read::Matched(id)) = node.kind
            && id == item_id
        {
            found = true;
            break;
        }
        node.each_part(&mut |child| stack.push(child));
    }
    found
}

impl<'a> Checker<'a> {
    /// Resolves parameter and return types for every declared `operation`
    /// (called during phase 4 [`Checker::resolve`]).
    pub(super) fn resolve_operations(&mut self) {
        let count = self.operations.len();
        for index in self.meter.each(0..count) {
            let Some((file, syntax)) = self
                .operations
                .get(index)
                .map(|info| (info.file, info.syntax))
            else {
                continue;
            };
            let signature = self.signature(
                file,
                &syntax.parameters,
                super::TypeAt::Parameter,
                super::Untyped::Refused(syntax.span.start),
            );
            let returns = self
                .declared_type(Site::File(file), &syntax.returns, super::TypeAt::Parameter)
                .unwrap_or_else(poison);
            if let Some(info) = self.operations.get_mut(index) {
                info.signature = signature;
                info.returns = returns;
            }
        }
    }

    /// Phase 6c: validates, type-checks, and lowers every `export operation`
    /// into [`primer_plan::OperationProgram`] + [`OperationDescriptor`].
    pub(super) fn check_operations(&mut self) {
        let count = self.operations.len();
        if count == 0 {
            return;
        }
        let root_file = self.components.get(self.root).map(|c| c.file).unwrap_or(0);
        if count > MAX_OPERATIONS_PER_BUNDLE {
            if let Some(info) = self.operations.get(MAX_OPERATIONS_PER_BUNDLE) {
                let message = format!(
                    "program declares {count} operations, exceeding the maximum of {MAX_OPERATIONS_PER_BUNDLE}"
                );
                self.refuse(
                    info.file,
                    info.syntax.name.span,
                    ids::OPERATION_DECLARATION,
                    message,
                    ids::OPERATION_DECLARATION.remedy(),
                );
            }
        }

        let mut seen_names: HashSet<&'a str> = HashSet::new();
        for index in self.meter.each(0..count) {
            let Some((file, exported, syntax)) = self
                .operations
                .get(index)
                .map(|info| (info.file, info.exported, info.syntax))
            else {
                continue;
            };
            let name = syntax.name.text.as_str();
            let before = self.refusals.len();

            if !exported {
                let message = format!(
                    "operation `{name}` must be exported: write `export operation {name}(…): …` (or use `fn` for an internal pure helper)"
                );
                self.refuse(
                    file,
                    syntax.name.span,
                    ids::OPERATION_DECLARATION,
                    message,
                    ids::OPERATION_DECLARATION.remedy(),
                );
            }
            if file != root_file {
                let message = format!(
                    "`export operation {name}` must be declared in the root file"
                );
                self.refuse(
                    file,
                    syntax.name.span,
                    ids::OPERATION_DECLARATION,
                    message,
                    ids::OPERATION_DECLARATION.remedy(),
                );
            }
            if !is_valid_operation_name(name) {
                let message = format!(
                    "operation name `{name}` must be lowercase snake_case (`^[a-z][a-z0-9_]{{0,63}}$`)"
                );
                self.refuse(
                    file,
                    syntax.name.span,
                    ids::OPERATION_DECLARATION,
                    message,
                    ids::OPERATION_DECLARATION.remedy(),
                );
            }
            if !seen_names.insert(name) {
                let message = format!("duplicate exported operation `{name}`");
                self.refuse(
                    file,
                    syntax.name.span,
                    ids::OPERATION_DECLARATION,
                    message,
                    ids::OPERATION_DECLARATION.remedy(),
                );
            }

            let (params, returns) = match self.operations.get(index) {
                Some(info) => (info.signature.parameters.clone(), info.returns.clone()),
                None => continue,
            };

            // Validate parameter names and JSON-serializable types.
            for param in self.meter.each(&params) {
                if param.name.text.len() > MAX_OPERATION_NAME_BYTES {
                    let message = format!(
                        "operation `{name}` parameter `{}` exceeds maximum identifier length of {MAX_OPERATION_NAME_BYTES} bytes",
                        param.name.text
                    );
                    self.refuse(
                        file,
                        param.name.span,
                        ids::OPERATION_DECLARATION,
                        message,
                        ids::OPERATION_DECLARATION.remedy(),
                    );
                }
                if is_forbidden_operation_key(&param.name.text) {
                    let message = format!(
                        "operation `{name}` parameter `{}` uses a forbidden property name",
                        param.name.text
                    );
                    self.refuse(
                        file,
                        param.name.span,
                        ids::OPERATION_DECLARATION,
                        message,
                        ids::OPERATION_DECLARATION.remedy(),
                    );
                }
                if !is_poison(&param.ty)
                    && let Some(reason) = self.validate_operation_json_type(&param.ty, 0)
                {
                    let message = format!(
                        "operation `{name}` parameter `{}` is not JSON-serializable: {reason}",
                        param.name.text
                    );
                    self.refuse(
                        file,
                        param.span,
                        ids::OPERATION_DECLARATION,
                        message,
                        ids::OPERATION_DECLARATION.remedy(),
                    );
                }
            }

            // Return type must be a JSON-serializable `shape`.
            if !is_poison(&returns) {
                match &returns {
                    Ty::Shape(_) => {
                        if let Some(reason) = self.validate_operation_json_type(&returns, 0) {
                            let message = format!(
                                "operation `{name}` output shape is not JSON-serializable: {reason}"
                            );
                            self.refuse(
                                file,
                                syntax.returns.span,
                                ids::OPERATION_DECLARATION,
                                message,
                                ids::OPERATION_DECLARATION.remedy(),
                            );
                        }
                    }
                    other => {
                        let shown = self.show(other);
                        let message = format!(
                            "`export operation {name}` must return a `shape`, not `{shown}`"
                        );
                        self.refuse(
                            file,
                            syntax.returns.span,
                            ids::OPERATION_DECLARATION,
                            message,
                            ids::OPERATION_DECLARATION.remedy(),
                        );
                    }
                }
            }

            let description = self.extract_operation_description(syntax);
            if description.len() > MAX_OPERATION_DESCRIPTION_BYTES {
                let message = format!(
                    "operation `{name}` doc description is {} bytes, exceeding the maximum of {MAX_OPERATION_DESCRIPTION_BYTES} bytes",
                    description.len()
                );
                self.refuse(
                    file,
                    syntax.name.span,
                    ids::OPERATION_DECLARATION,
                    message,
                    ids::OPERATION_DECLARATION.remedy(),
                );
            }

            if self.refusals.len() > before {
                continue;
            }

            // Type-check operation body.
            let mut cx = self.cx(Site::Operation(index));
            let mut local_names: Vec<String> = Vec::new();
            for (param_idx, param) in self.meter.each(params.iter().enumerate()) {
                cx.local_types.push(param.ty.clone());
                cx.locals.insert(syntax.parameters.get(param_idx).map_or("", |p| p.name.text.as_str()), param_idx);
                local_names.push(param.name.text.clone());
            }

            let mut stats = OpCheckStats {
                mode: OperationMode::Read,
                inferred_draft: false,
                extern_calls: Vec::new(),
                local_names,
            };
            let (checked_steps, definitely_returns) =
                self.check_operation_block(&mut cx, &syntax.steps, &returns, &mut stats);

            if !definitely_returns && self.refusals.len() == before {
                let shown = self.show(&returns);
                let message = format!(
                    "operation `{name}` has a path that does not return `{shown}`"
                );
                self.refuse(
                    file,
                    syntax.name.span,
                    ids::OPERATION_BODY,
                    message,
                    ids::OPERATION_BODY.remedy(),
                );
            }

            if self.refusals.len() > before {
                continue;
            }

            // Build input and output JSON Schemas (enforcing byte, depth, node, and enum bounds).
            let input_schema_json = match self.params_to_json_schema(&params) {
                Ok(schema) => schema,
                Err(reason) => {
                    self.refuse(
                        file,
                        syntax.name.span,
                        ids::OPERATION_DECLARATION,
                        format!("operation `{name}` input schema {reason}"),
                        ids::OPERATION_DECLARATION.remedy(),
                    );
                    continue;
                }
            };
            let output_schema_json = match self.ty_to_json_schema(&returns) {
                Ok(schema) => schema,
                Err(reason) => {
                    self.refuse(
                        file,
                        syntax.returns.span,
                        ids::OPERATION_DECLARATION,
                        format!("operation `{name}` output schema {reason}"),
                        ids::OPERATION_DECLARATION.remedy(),
                    );
                    continue;
                }
            };

            // Lower checked steps into bounded `OperationProgram`.
            let mut reserved_vars: HashSet<String> = HashSet::new();
            for res in self.meter.each(&self.resources) {
                reserved_vars.insert(res.syntax.name.text.clone());
            }
            let param_names: Vec<String> = self
                .meter
                .each(&params)
                .map(|p| p.name.text.clone())
                .collect();
            let mut lower = LowerState {
                checker: self,
                file,
                param_names,
                local_vars: Vec::new(),
                reserved_vars,
                next_synth: 0,
                steps_emitted: 0,
                host_calls_emitted: 0,
                expr_nodes_emitted: 0,
                expr_bytes_emitted: 0,
                failed: false,
            };
            let mut local_vars = Vec::new();
            for raw_name in lower.checker.meter.each(&stats.local_names) {
                local_vars.push(lower.alloc_var(raw_name));
            }
            lower.local_vars = local_vars;
            let mut lowered_steps = Vec::new();
            lower.lower_steps(&checked_steps, &mut lowered_steps);
            if !lower.failed {
                lower.validate_program_bounds(syntax.name.span, &lowered_steps);
            }
            let failed = lower.failed;
            if failed {
                continue;
            }

            // Analyze independent server/operation reads AFTER bounded
            // lowering succeeds (so oversized operations exceeding host-call
            // or step limits are already refused), while `checked_steps` still
            // retains source spans.
            let op_advisories = {
                let file_path = self.files.get(file).map_or("", |f| f.path);
                let extern_meta = |ext_idx: usize| -> Option<crate::read_deps::ExternMeta<'_>> {
                    let ext = self.externs.get(ext_idx)?;
                    let library = self
                        .files
                        .get(ext.file)
                        .filter(|f| f.is_library())
                        .map(|f| f.path);
                    Some(crate::read_deps::ExternMeta {
                        name: ext.syntax.name.text.as_str(),
                        library,
                        source: ext.source,
                        needs: ext.needs.as_ref(),
                    })
                };
                crate::read_deps::analyze_operation_steps(
                    file_path,
                    name,
                    &checked_steps,
                    &extern_meta,
                    self.meter,
                )
            };
            self.server_read_advisories.extend(self.meter.each(op_advisories));

            let entrypoint = format!("ops/{name}");
            let descriptor = OperationDescriptor {
                name: name.to_owned(),
                description,
                mode: stats.mode,
                required_capabilities: Vec::new(),
                input_schema_json,
                output_schema_json,
                entrypoint: entrypoint.clone(),
            };
            let program = OperationProgram {
                version: 1,
                entrypoint,
                steps: lowered_steps,
            };
            if let Some(info) = self.operations.get_mut(index) {
                info.inferred_draft = stats.inferred_draft;
                info.mode = stats.mode;
                info.extern_calls = stats.extern_calls;
                info.descriptor = Some(descriptor);
                info.program = Some(program);
            }
        }
    }

    /// Operation-only pure built-ins (`round`, `sum`, `sort_by`) admitted inside
    /// `Site::Operation(_)`.
    pub(super) fn operation_builtin_call(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        name: &str,
        arguments: &'a [syn::Argument],
    ) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{name}`")) {
            return super::poisoned(span);
        }
        match name {
            words::app::BUILTIN_ROUND => {
                let (val_arg, digits_arg) = match arguments {
                    [a] if a.name.is_none() => (&a.value, None),
                    [a, b]
                        if a.name.is_none()
                            && b.name.as_ref().is_none_or(|n| n.text == "digits") =>
                    {
                        (&a.value, Some(&b.value))
                    }
                    _ => {
                        let message =
                            "`round` takes a number and optional `digits` (0..=8): `round(x, 2)` or `round(x, digits=2)`"
                                .to_owned();
                        return self.refused_with(
                            cx,
                            span,
                            ids::SYNTAX_EXPECTED,
                            message,
                            ids::SYNTAX_EXPECTED.remedy(),
                        );
                    }
                };
                let value = self.expr(cx, val_arg, Some(super::expected::Want::Hint(&Ty::Number)));
                if is_poison(&value.ty) {
                    return super::poisoned(span);
                }
                if value.ty != Ty::Number {
                    let shown = self.show(&value.ty);
                    let message = format!("`round` takes a `number`, and this is `{shown}`");
                    return self.refused_with(
                        cx,
                        val_arg.span,
                        ids::TYPE_MISMATCH,
                        message,
                        ids::TYPE_MISMATCH.remedy(),
                    );
                }
                let digits = match digits_arg {
                    None => None,
                    Some(d_expr) => match &d_expr.kind {
                        syn::ExprKind::Number(n)
                            if n.is_finite()
                                && n.fract() == 0.0
                                && *n >= 0.0
                                && *n <= 8.0 =>
                        {
                            Some(*n as u8)
                        }
                        _ => {
                            let message =
                                "`round` `digits` must be a whole number literal from `0` to `8`"
                                    .to_owned();
                            return self.refused_with(
                                cx,
                                d_expr.span,
                                ids::OPERATION_BODY,
                                message,
                                ids::OPERATION_BODY.remedy(),
                            );
                        }
                    },
                };
                Expr {
                    span,
                    ty: Ty::Number,
                    kind: ExprKind::Call(Call::BuiltinRound {
                        value: Box::new(value),
                        digits,
                    }),
                }
            }
            words::app::BUILTIN_SUM => match arguments {
                [syn::Argument { name: None, value: list_arg, .. }] => {
                    let list = self.part(cx, list_arg, None);
                    if is_poison(&list.ty) {
                        return super::poisoned(span);
                    }
                    if !matches!(&list.ty, Ty::List(inner) if inner.as_ref() == &Ty::Number) {
                        let shown = self.show(&list.ty);
                        let message = format!(
                            "`sum(xs)` takes a `number[]` (or pass a field selector `sum(xs, x => x.amount)`), and this is `{shown}`"
                        );
                        return self.refused_with(
                            cx,
                            list_arg.span,
                            ids::TYPE_MISMATCH,
                            message,
                            ids::TYPE_MISMATCH.remedy(),
                        );
                    }
                    Expr {
                        span,
                        ty: Ty::Number,
                        kind: ExprKind::Call(Call::BuiltinSum {
                            list: Box::new(list),
                            field: None,
                        }),
                    }
                }
                [
                    syn::Argument { name: None, value: list_arg, .. },
                    syn::Argument { name: None, value: fn_arg, .. },
                ] => {
                    let list = self.part(cx, list_arg, None);
                    if is_poison(&list.ty) {
                        return super::poisoned(span);
                    }
                    let Ty::List(elem_ty) = &list.ty else {
                        let shown = self.show(&list.ty);
                        let message =
                            format!("`sum` takes a list first, and this is `{shown}`");
                        return self.refused_with(
                            cx,
                            list_arg.span,
                            ids::TYPE_MISMATCH,
                            message,
                            ids::TYPE_MISMATCH.remedy(),
                        );
                    };
                    let Some((field, field_ty)) =
                        self.check_item_field_selector(cx, list_arg, elem_ty.as_ref(), fn_arg, "sum")
                    else {
                        return super::poisoned(span);
                    };
                    if field_ty != Ty::Number {
                        let shown = self.show(&field_ty);
                        let message = format!(
                            "`sum` selector field `{field}` must have type `number`, not `{shown}`"
                        );
                        return self.refused_with(
                            cx,
                            fn_arg.span,
                            ids::TYPE_MISMATCH,
                            message,
                            ids::TYPE_MISMATCH.remedy(),
                        );
                    }
                    Expr {
                        span,
                        ty: Ty::Number,
                        kind: ExprKind::Call(Call::BuiltinSum {
                            list: Box::new(list),
                            field: Some(field),
                        }),
                    }
                }
                _ => {
                    let message =
                        "`sum` takes `sum(numbers)` or `sum(items, x => x.field)`".to_owned();
                    self.refused_with(
                        cx,
                        span,
                        ids::SYNTAX_EXPECTED,
                        message,
                        ids::SYNTAX_EXPECTED.remedy(),
                    )
                }
            },
            words::app::BUILTIN_SORT_BY => {
                let (list_arg, fn_arg, dir_arg) = match arguments {
                    [a, b] if a.name.is_none() && b.name.is_none() => (&a.value, &b.value, None),
                    [a, b, c]
                        if a.name.is_none()
                            && b.name.is_none()
                            && c.name.as_ref().is_none_or(|n| n.text == "dir") =>
                    {
                        (&a.value, &b.value, Some(&c.value))
                    }
                    _ => {
                        let message =
                            "`sort_by` takes a list, field selector `x => x.field`, and optional `\"asc\"` / `\"desc\"`"
                                .to_owned();
                        return self.refused_with(
                            cx,
                            span,
                            ids::SYNTAX_EXPECTED,
                            message,
                            ids::SYNTAX_EXPECTED.remedy(),
                        );
                    }
                };
                let list = self.part(cx, list_arg, None);
                if is_poison(&list.ty) {
                    return super::poisoned(span);
                }
                let Ty::List(elem_ty) = &list.ty else {
                    let shown = self.show(&list.ty);
                    let message =
                        format!("`sort_by` takes a list first, and this is `{shown}`");
                    return self.refused_with(
                        cx,
                        list_arg.span,
                        ids::TYPE_MISMATCH,
                        message,
                        ids::TYPE_MISMATCH.remedy(),
                    );
                };
                let Some((field, field_ty)) =
                    self.check_item_field_selector(cx, list_arg, elem_ty.as_ref(), fn_arg, "sort_by")
                else {
                    return super::poisoned(span);
                };
                if !matches!(
                    bare(&field_ty),
                    Ty::Text | Ty::Number | Ty::Boolean | Ty::Enum(_)
                ) {
                    let shown = self.show(&field_ty);
                    let message = format!(
                        "`sort_by` key `{field}` must be a string, number, boolean, or enum, not `{shown}`"
                    );
                    return self.refused_with(
                        cx,
                        fn_arg.span,
                        ids::OPERATION_BODY,
                        message,
                        ids::OPERATION_BODY.remedy(),
                    );
                }
                let desc = match dir_arg {
                    None => false,
                    Some(d_expr) => match &d_expr.kind {
                        syn::ExprKind::Text(dir) if dir == "asc" => false,
                        syn::ExprKind::Text(dir) if dir == "desc" => true,
                        _ => {
                            let message =
                                "`sort_by` direction must be `\"asc\"` or `\"desc\"`".to_owned();
                            return self.refused_with(
                                cx,
                                d_expr.span,
                                ids::OPERATION_BODY,
                                message,
                                ids::OPERATION_BODY.remedy(),
                            );
                        }
                    },
                };
                let ty = list.ty.clone();
                Expr {
                    span,
                    ty,
                    kind: ExprKind::Call(Call::BuiltinSortBy {
                        list: Box::new(list),
                        field,
                        desc,
                    }),
                }
            }
            _ => super::poisoned(span),
        }
    }

    fn check_item_field_selector(
        &mut self,
        cx: &mut Cx<'a>,
        list_arg: &'a syn::Expr,
        elem_ty: &Ty,
        fn_arg: &'a syn::Expr,
        builtin_name: &str,
    ) -> Option<(String, Ty)> {
        let syn::ExprKind::Lambda {
            receives,
            value: body_syn,
        } = &fn_arg.kind
        else {
            let message = format!("`{builtin_name}` takes a field selector lambda `x => x.field`");
            self.refuse(
                cx.file(),
                fn_arg.span,
                ids::SYNTAX_EXPECTED,
                message,
                ids::SYNTAX_EXPECTED.remedy(),
            );
            return None;
        };
        let item_id = self.matched.len();
        self.matched.push(None);
        let matched = super::scope::Matched {
            subject: list_arg,
            ty: elem_ty.clone(),
            id: item_id,
            refused: false,
            fact: None,
        };
        cx.declare_matched(receives.text.as_str(), matched);
        let body = self.expr(cx, body_syn, None);
        cx.leave_matched();
        if is_poison(&body.ty) {
            return None;
        }
        let Some(path) = self.extract_item_field_path(&body, item_id) else {
            let message = format!(
                "`{builtin_name}` selector must be a direct field path on `{}`, such as `{} => {}.id`",
                receives.text, receives.text, receives.text
            );
            self.refuse(
                cx.file(),
                body_syn.span,
                ids::OPERATION_BODY,
                message,
                ids::OPERATION_BODY.remedy(),
            );
            return None;
        };
        Some((path, body.ty))
    }

    fn extract_item_field_path(&self, expr: &Expr, item_id: usize) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut current = expr;
        loop {
            if !self.meter.charge(1) {
                return None;
            }
            match &current.kind {
                ExprKind::Read(Read::Matched(id)) if *id == item_id => break,
                ExprKind::Field {
                    of,
                    field: Field::Shape { shape, index },
                } => {
                    let field_name = self
                        .shapes
                        .get(shape.0)
                        .and_then(|s| s.fields.get(*index))
                        .map(|f| f.name.text.clone())?;
                    if is_forbidden_operation_key(&field_name) {
                        return None;
                    }
                    parts.push(field_name);
                    current = of;
                }
                ExprKind::Unwrap(inner) | ExprKind::As(inner) => {
                    current = inner;
                }
                _ => return None,
            }
        }
        if parts.is_empty() {
            return None;
        }
        parts.reverse();
        let mut joined = String::new();
        for (idx, part) in self.meter.each(parts.iter().enumerate()) {
            if idx > 0 {
                joined.push('.');
            }
            joined.push_str(part);
        }
        is_valid_operation_path(&joined).then_some(joined)
    }

    fn check_operation_block(
        &mut self,
        cx: &mut Cx<'a>,
        steps: &'a [syn::OperationStep],
        returns: &Ty,
        stats: &mut OpCheckStats,
    ) -> (Vec<CheckedOpStep>, bool) {
        let mut out_steps = Vec::new();
        let mut declared: Vec<&'a str> = Vec::new();
        let mut returned = false;

        for (step_idx, step) in self.meter.each(steps.iter().enumerate()) {
            let is_last = step_idx.saturating_add(1) == steps.len();
            if returned {
                self.refuse(
                    cx.file(),
                    op_step_span(step),
                    ids::OPERATION_BODY,
                    "unreachable step after returning from operation".to_owned(),
                    ids::OPERATION_BODY.remedy(),
                );
                break;
            }
            match step {
                syn::OperationStep::Let {
                    span,
                    name,
                    is,
                    value,
                    ..
                } => {
                    self.not_reserved(cx.file(), name, Declares::Value);
                    if let Some((callee, arguments)) = called(value) {
                        let found = self.find(cx, callee, Space::Value);
                        match found {
                            Found::Item(Item::Extern(ext_idx)) => {
                                let callee_span = match &value.kind {
                                    syn::ExprKind::Call { name, .. } => name.span,
                                    _ => value.span,
                                };
                                self.record_ref(
                                    cx.file(),
                                    callee_span,
                                    crate::refs::SymbolId::Extern(crate::checked::ExternId(ext_idx)),
                                    crate::refs::RefKind::Call,
                                    Some(callee),
                                );
                                if self.is_count(ext_idx) || self.is_assigned(ext_idx) {
                                    let message = format!(
                                        "`{callee}` is not available inside an `export operation`"
                                    );
                                    self.refuse(
                                        cx.file(),
                                        value.span,
                                        ids::OPERATION_BODY,
                                        message,
                                        ids::OPERATION_BODY.remedy(),
                                    );
                                    continue;
                                }
                                let is_lib = self
                                    .externs
                                    .get(ext_idx)
                                    .and_then(|e| self.files.get(e.file))
                                    .is_some_and(|f| f.is_library());
                                if !is_lib {
                                    let message = format!(
                                        "`{callee}` is not an imported library extern; `export operation` calls library `source` and `send` externs"
                                    );
                                    self.refuse(
                                        cx.file(),
                                        value.span,
                                        ids::OPERATION_BODY,
                                        message,
                                        ids::OPERATION_BODY.remedy(),
                                    );
                                    continue;
                                }
                                let forbidden_core = self
                                    .externs
                                    .get(ext_idx)
                                    .and_then(|e| e.needs.as_ref())
                                    .and_then(|n| n.forbidden_operation_core())
                                    .map(|(_, cap)| cap);
                                let is_source = self
                                    .externs
                                    .get(ext_idx)
                                    .is_some_and(|e| e.source);
                                if let Some(cap) = forbidden_core {
                                    let message = format!(
                                        "`{callee}` needs `{}` and cannot be invoked inside an `export operation`",
                                        cap.as_str()
                                    );
                                    self.refuse(
                                        cx.file(),
                                        value.span,
                                        ids::OPERATION_HOST_UI,
                                        message,
                                        ids::OPERATION_HOST_UI.remedy(),
                                    );
                                    if self.let_name_free(cx, name) {
                                        let local = cx.local_types.len();
                                        cx.local_types.push(Ty::Refused);
                                        cx.locals.insert(name.text.as_str(), local);
                                        stats.local_names.push(name.text.clone());
                                        declared.push(name.text.as_str());
                                    }
                                    continue;
                                }
                                let requires_draft = self
                                    .externs
                                    .get(ext_idx)
                                    .and_then(|e| e.needs.as_ref())
                                    .is_some_and(|n| n.requires_draft());
                                if requires_draft
                                    || (!is_source
                                        && self
                                            .externs
                                            .get(ext_idx)
                                            .is_some_and(|e| e.needs.is_none()))
                                {
                                    stats.inferred_draft = true;
                                    stats.mode = OperationMode::StageDraft;
                                }

                                let given: Vec<&'a syn::Argument> =
                                    self.meter.each(arguments.iter()).collect();
                                let bound =
                                    self.arguments(cx, *span, Callee::Extern(ext_idx), &given);
                                if !self.let_name_free(cx, name) {
                                    continue;
                                }
                                let ty = self.operation_extern_return_type(
                                    cx.file(),
                                    ext_idx,
                                    name,
                                    is.as_ref(),
                                    value.span,
                                );
                                let local = cx.local_types.len();
                                cx.local_types.push(ty);
                                cx.locals.insert(name.text.as_str(), local);
                                stats.local_names.push(name.text.clone());
                                declared.push(name.text.as_str());
                                stats
                                    .extern_calls
                                    .push((*span, ext_idx, bound.arguments.clone()));
                                out_steps.push(CheckedOpStep::Call {
                                    span: *span,
                                    local,
                                    ext: ext_idx,
                                    arguments: bound.arguments,
                                });
                                continue;
                            }
                            Found::Item(Item::Send(_)) => {
                                let message = format!(
                                    "`{callee}` has no answer type and cannot be bound with `let` in an `export operation`"
                                );
                                self.refuse(
                                    cx.file(),
                                    value.span,
                                    ids::OPERATION_BODY,
                                    message,
                                    ids::OPERATION_BODY.remedy(),
                                );
                                continue;
                            }
                            _ => {}
                        }
                    }

                    // Pure `let` binding (internal to the operation, not crossing a host boundary).
                    let annotated = is.as_ref().and_then(|t| {
                        self.declared_type(Site::File(cx.file()), t, super::TypeAt::Field)
                    });
                    let checked_val = match &annotated {
                        Some(ann_ty) => {
                            let file = cx.file();
                            self.value(
                                cx,
                                value,
                                ann_ty,
                                super::expected::Expected::declared(
                                    super::expected::Set::State,
                                    file,
                                    name,
                                ),
                            )
                        }
                        None => self.expr(cx, value, None),
                    };
                    if !self.let_name_free(cx, name) {
                        continue;
                    }
                    let ty = annotated.unwrap_or_else(|| checked_val.ty.clone());
                    let local = cx.local_types.len();
                    cx.local_types.push(ty);
                    cx.locals.insert(name.text.as_str(), local);
                    stats.local_names.push(name.text.clone());
                    declared.push(name.text.as_str());
                    out_steps.push(CheckedOpStep::Let {
                        local,
                        value: checked_val,
                    });
                }
                syn::OperationStep::If {
                    condition,
                    then,
                    otherwise,
                    ..
                } => {
                    let cond = self.condition(cx, condition, super::expected::Condition::Step);
                    let (then_steps, then_returns) =
                        self.check_operation_block(cx, then, returns, stats);
                    let (else_steps, else_returns) = match otherwise {
                        Some(other) => {
                            let (steps, ret) =
                                self.check_operation_block(cx, &other.steps, returns, stats);
                            (Some(steps), ret)
                        }
                        None => (None, false),
                    };
                    if then_returns && else_returns {
                        returned = true;
                    }
                    out_steps.push(CheckedOpStep::If {
                        condition: cond,
                        then: then_steps,
                        otherwise: else_steps,
                    });
                }
                syn::OperationStep::IfCase {
                    head,
                    then,
                    otherwise,
                    ..
                } => {
                    let checked_head = self.check_if_case_head(cx, head);
                    let mut binding_locals = Vec::new();
                    let mut field_indices = Vec::new();
                    for (bname, field_idx, fty) in self.meter.each(&checked_head.binders) {
                        let local = cx.declare_case_slot(bname.text.as_str(), fty.clone());
                        stats.local_names.push(bname.text.clone());
                        binding_locals.push(local);
                        field_indices.push(*field_idx);
                    }
                    let (then_steps, then_returns) =
                        self.check_operation_block(cx, then, returns, stats);
                    for _ in self.meter.each(0..binding_locals.len()) {
                        cx.leave_case_slot();
                    }
                    let (else_steps, else_returns) = match otherwise {
                        Some(other) => {
                            let (steps, ret) =
                                self.check_operation_block(cx, &other.steps, returns, stats);
                            (steps, ret)
                        }
                        None => (Vec::new(), false),
                    };
                    if then_returns && else_returns {
                        returned = true;
                    }
                    if !checked_head.refused {
                        let alt = out::TaggedVariantAlt {
                            variant: checked_head.variant,
                            field_indices,
                        };
                        out_steps.push(CheckedOpStep::MatchTaggedEnum {
                            subject: checked_head.subject,
                            cases: vec![
                                (vec![alt], binding_locals, then_steps),
                                (Vec::new(), Vec::new(), else_steps),
                            ],
                        });
                    }
                }
                syn::OperationStep::Match {
                    span,
                    subject,
                    cases,
                    ..
                } => {
                    let subj = self.expr(cx, subject, None);
                    if is_poison(&subj.ty) {
                        continue;
                    }
                    match subj.ty.clone() {
                        Ty::Optional(inner) => {
                            let mut none_steps: Option<Vec<CheckedOpStep>> = None;
                            let mut none_returns = false;
                            let mut some_steps: Option<Vec<CheckedOpStep>> = None;
                            let mut some_local: Option<usize> = None;
                            let mut some_returns = false;
                            for case in self.meter.each(cases) {
                                match &case.pattern {
                                    syn::Pattern::None => {
                                        if none_steps.is_some() {
                                            self.refuse(
                                                cx.file(),
                                                case.at,
                                                ids::OPERATION_BODY,
                                                "duplicate `case none` in operation `match`"
                                                    .to_owned(),
                                                ids::OPERATION_BODY.remedy(),
                                            );
                                            continue;
                                        }
                                        let (c_steps, c_ret) = self.check_operation_block(
                                            cx,
                                            &case.steps,
                                            returns,
                                            stats,
                                        );
                                        none_steps = Some(c_steps);
                                        none_returns = c_ret;
                                    }
                                    syn::Pattern::Some(bind_name) => {
                                        if some_steps.is_some() {
                                            self.refuse(
                                                cx.file(),
                                                case.at,
                                                ids::OPERATION_BODY,
                                                "duplicate `case some(...)` in operation `match`"
                                                    .to_owned(),
                                                ids::OPERATION_BODY.remedy(),
                                            );
                                            continue;
                                        }
                                        self.not_reserved(cx.file(), bind_name, Declares::Value);
                                        let local = cx.declare_case_slot(
                                            bind_name.text.as_str(),
                                            (*inner).clone(),
                                        );
                                        stats.local_names.push(bind_name.text.clone());
                                        let (c_steps, c_ret) = self.check_operation_block(
                                            cx,
                                            &case.steps,
                                            returns,
                                            stats,
                                        );
                                        cx.leave_case_slot();
                                        some_local = Some(local);
                                        some_steps = Some(c_steps);
                                        some_returns = c_ret;
                                    }
                                    syn::Pattern::Else => {
                                        if some_steps.is_none() {
                                            let (c_steps, c_ret) = self.check_operation_block(
                                                cx,
                                                &case.steps,
                                                returns,
                                                stats,
                                            );
                                            some_steps = Some(c_steps);
                                            some_returns = c_ret;
                                        } else if none_steps.is_none() {
                                            let (c_steps, c_ret) = self.check_operation_block(
                                                cx,
                                                &case.steps,
                                                returns,
                                                stats,
                                            );
                                            none_steps = Some(c_steps);
                                            none_returns = c_ret;
                                        } else {
                                            self.refuse(
                                                cx.file(),
                                                case.at,
                                                ids::OPERATION_BODY,
                                                "unreachable `case else` in operation `match`"
                                                    .to_owned(),
                                                ids::OPERATION_BODY.remedy(),
                                            );
                                        }
                                    }
                                    _ => {
                                        self.refuse(
                                            cx.file(),
                                            case.at,
                                            ids::OPERATION_BODY,
                                            "matching an `option` takes `case none` and `case some(v)`"
                                                .to_owned(),
                                            ids::OPERATION_BODY.remedy(),
                                        );
                                    }
                                }
                            }
                            if none_steps.is_none() || some_steps.is_none() {
                                self.refuse(
                                    cx.file(),
                                    *span,
                                    ids::OPERATION_BODY,
                                    "`match` on an `option` in an operation must handle both `case none` and `case some(v)`"
                                        .to_owned(),
                                    ids::OPERATION_BODY.remedy(),
                                );
                            } else {
                                if none_returns && some_returns {
                                    returned = true;
                                }
                                out_steps.push(CheckedOpStep::MatchOption {
                                    subject: subj,
                                    none_steps: none_steps.unwrap_or_default(),
                                    some_local,
                                    some_steps: some_steps.unwrap_or_default(),
                                });
                            }
                        }
                        Ty::Enum(enum_id) => {
                            let members: Vec<String> = self
                                .meter
                                .each(self.written_members(enum_id))
                                .cloned()
                                .collect();
                            let mut covered: HashSet<String> = HashSet::new();
                            let mut checked_cases: Vec<(Vec<String>, Vec<CheckedOpStep>)> = Vec::new();
                            let mut all_return = true;
                            let mut refused_case = false;
                            for case in self.meter.each(cases) {
                                let header_ok = case.word
                                    && ((case.one_line && case.mark == syn::CaseMark::Lambda)
                                        || (!case.one_line && case.mark == syn::CaseMark::None));
                                if !header_ok {
                                    refused_case = true;
                                    let expected_form = if case.one_line {
                                        format!("`{} … {}`", words::CASE, words::LAMBDA)
                                    } else {
                                        format!("`{} …`", words::CASE)
                                    };
                                    self.refuse(
                                        cx.file(),
                                        case.at,
                                        ids::MATCH_CASE_FORM,
                                        format!("a case of a `{}` on an enum must be written {expected_form}", words::MATCH),
                                        Remedy::of_form(format!("Write each case starting with `{}` (with `{}` for one-line arms).", words::CASE, words::LAMBDA)),
                                    );
                                }
                                let single = [(case.at, case.pattern.clone())];
                                let items: &[(Span, syn::Pattern)] = match &case.pattern {
                                    syn::Pattern::Or(items) => items.as_slice(),
                                    _ => &single,
                                };
                                let mut arm_variants = Vec::new();
                                for (item_span, item_pat) in self.meter.each(items) {
                                    match item_pat {
                                        syn::Pattern::Text(val) => {
                                            if !self.meter.each(&members).any(|m| m == val) {
                                                refused_case = true;
                                                let shown = words::quoted(val).unwrap_or_else(|| val.clone());
                                                self.refuse(
                                                    cx.file(),
                                                    *item_span,
                                                    ids::MATCH_UNKNOWN_CASE,
                                                    format!("`{shown}` is not a value of this enum"),
                                                    ids::MATCH_UNKNOWN_CASE.remedy(),
                                                );
                                                continue;
                                            }
                                            if !covered.insert(val.clone()) {
                                                refused_case = true;
                                                let shown = words::quoted(val).unwrap_or_else(|| val.clone());
                                                self.refuse(
                                                    cx.file(),
                                                    *item_span,
                                                    ids::MATCH_DUPLICATE_CASE,
                                                    format!("`{shown}` is already handled by an earlier case in this `{}`", words::MATCH),
                                                    ids::MATCH_DUPLICATE_CASE.remedy(),
                                                );
                                                continue;
                                            }
                                            arm_variants.push(val.clone());
                                        }
                                        syn::Pattern::Name(name) if name == "_" => {
                                            refused_case = true;
                                            self.refuse(
                                                cx.file(),
                                                *item_span,
                                                ids::MATCH_ENUM_WILDCARD,
                                                format!("a `{}` on a closed enum takes no wildcard `_`: list each enum value explicitly", words::MATCH),
                                                ids::MATCH_ENUM_WILDCARD.remedy(),
                                            );
                                        }
                                        syn::Pattern::Else => {
                                            refused_case = true;
                                            self.refuse(
                                                cx.file(),
                                                *item_span,
                                                ids::MATCH_ENUM_WILDCARD,
                                                format!("a `{}` on a closed enum takes no `{}` wildcard: list each enum value explicitly", words::MATCH, words::ELSE),
                                                ids::MATCH_ENUM_WILDCARD.remedy(),
                                            );
                                        }
                                        _ => {
                                            refused_case = true;
                                            self.refuse(
                                                cx.file(),
                                                *item_span,
                                                ids::MATCH_CASE_FORM,
                                                "matching an `enum` takes quoted enum values (`case \"a\"` or `case \"a\", \"b\"`)"
                                                    .to_owned(),
                                                ids::MATCH_CASE_FORM.remedy(),
                                            );
                                        }
                                    }
                                }
                                let (c_steps, c_ret) = self.check_operation_block(
                                    cx,
                                    &case.steps,
                                    returns,
                                    stats,
                                );
                                all_return = all_return && c_ret;
                                if !arm_variants.is_empty() {
                                    checked_cases.push((arm_variants, c_steps));
                                }
                            }
                            if !refused_case && covered.len() < members.len() {
                                let missing: Vec<String> = self
                                    .meter
                                    .each(&members)
                                    .filter(|m| !covered.contains(m.as_str()))
                                    .map(|m| words::quoted(m).unwrap_or_else(|| m.clone()))
                                    .collect();
                                self.meter.charge(missing.len());
                                let missing_list = missing.join(", "); // unmetered: charged above
                                self.refuse(
                                    cx.file(),
                                    *span,
                                    ids::MATCH_NOT_EXHAUSTIVE,
                                    format!("this `{}` does not cover {missing_list}", words::MATCH),
                                    ids::MATCH_NOT_EXHAUSTIVE.remedy(),
                                );
                            } else if !refused_case {
                                if all_return && !checked_cases.is_empty() {
                                    returned = true;
                                }
                                out_steps.push(CheckedOpStep::MatchEnum {
                                    subject: subj,
                                    cases: checked_cases,
                                });
                            }
                        }
                        Ty::TaggedEnum(enum_id) => {
                            let enum_name = self
                                .tagged_enums
                                .get(enum_id.0)
                                .map_or("enum", |info| info.syntax.name.text.as_str())
                                .to_string();
                            let variant_count = self
                                .tagged_enums
                                .get(enum_id.0)
                                .map_or(0, |info| info.variants.len());
                            let mut covered: HashSet<usize> = HashSet::new();
                            let mut first_seen: HashMap<usize, Span> = HashMap::new();
                            let mut checked_cases: Vec<(Vec<out::TaggedVariantAlt>, Vec<usize>, Vec<CheckedOpStep>)> = Vec::new();
                            let mut all_return = true;
                            let mut refused_case = false;
                            let mut wildcard_spans: Vec<(Span, bool)> = Vec::new();
                            for case in self.meter.each(cases) {
                                let header_ok = case.word
                                    && ((case.one_line && case.mark == syn::CaseMark::Lambda)
                                        || (!case.one_line && case.mark == syn::CaseMark::None));
                                if !header_ok {
                                    refused_case = true;
                                    let expected_form = if case.one_line {
                                        format!("`{} … {}`", words::CASE, words::LAMBDA)
                                    } else {
                                        format!("`{} …`", words::CASE)
                                    };
                                    self.refuse(
                                        cx.file(),
                                        case.at,
                                        ids::MATCH_CASE_FORM,
                                        format!("a case of a `{}` on `{enum_name}` must be written {expected_form}", words::MATCH),
                                        Remedy::of_form(format!("Write each case starting with `{}` (with `{}` for one-line arms).", words::CASE, words::LAMBDA)),
                                    );
                                }
                                let items: Vec<(Span, &'a syn::Pattern)> = match &case.pattern {
                                    syn::Pattern::Or(items) => self.meter.each(items.iter()).map(|(s, p)| (*s, p)).collect(),
                                    _ => vec![(case.at, &case.pattern)],
                                };
                                let mut alts: Vec<out::TaggedVariantAlt> = Vec::new();
                                let mut canonical: Option<Vec<(&'a syn::Name, Ty)>> = None;
                                for (item_span, item_pat) in self.meter.each(items) {
                                    match item_pat {
                                        syn::Pattern::Name(name) if name == "_" => {
                                            refused_case = true;
                                            wildcard_spans.push((item_span, false));
                                        }
                                        syn::Pattern::Else => {
                                            refused_case = true;
                                            wildcard_spans.push((item_span, true));
                                        }
                                        syn::Pattern::Name(name) => {
                                            match self.check_tagged_variant_pattern(cx, enum_id, item_span, None, name.as_str(), item_span, None, false) {
                                                Some((vid, _)) => {
                                                    if !covered.insert(vid) {
                                                        refused_case = true;
                                                        let also = first_seen
                                                            .get(&vid)
                                                            .map(|&at| vec![Seen { file: cx.file(), at, note: format!("`{name}` is first handled here") }])
                                                            .unwrap_or_default();
                                                        self.raise(Raised {
                                                            also,
                                                            ..Raised::new(
                                                                cx.file(),
                                                                item_span,
                                                                ids::MATCH_DUPLICATE_CASE,
                                                                format!("`{name}` is already handled by an earlier case in this `{}`", words::MATCH),
                                                                ids::MATCH_DUPLICATE_CASE.remedy(),
                                                            )
                                                        });
                                                    } else {
                                                        first_seen.insert(vid, item_span);
                                                    }
                                                    if let Some(canon) = &canonical {
                                                        if !canon.is_empty() {
                                                            refused_case = true;
                                                            self.refuse(
                                                                cx.file(),
                                                                item_span,
                                                                ids::MATCH_CASE_FORM,
                                                                format!("every case in a shared `{}` arm must bind the same names with matching types", words::CASE),
                                                                ids::MATCH_CASE_FORM.remedy(),
                                                            );
                                                        } else {
                                                            alts.push(out::TaggedVariantAlt { variant: vid, field_indices: Vec::new() });
                                                        }
                                                    } else {
                                                        canonical = Some(Vec::new());
                                                        alts.push(out::TaggedVariantAlt { variant: vid, field_indices: Vec::new() });
                                                    }
                                                }
                                                None => refused_case = true,
                                            }
                                        }
                                        syn::Pattern::Variant { qualifier, name, binders } => {
                                            match self.check_tagged_variant_pattern(cx, enum_id, item_span, qualifier.as_deref(), name.text.as_str(), name.span, binders.as_deref(), false) {
                                                Some((vid, bound)) => {
                                                    if !covered.insert(vid) {
                                                        refused_case = true;
                                                        let also = first_seen
                                                            .get(&vid)
                                                            .map(|&at| vec![Seen { file: cx.file(), at, note: format!("`{}` is first handled here", name.text) }])
                                                            .unwrap_or_default();
                                                        self.raise(Raised {
                                                            also,
                                                            ..Raised::new(
                                                                cx.file(),
                                                                item_span,
                                                                ids::MATCH_DUPLICATE_CASE,
                                                                format!("`{}` is already handled by an earlier case in this `{}`", name.text, words::MATCH),
                                                                ids::MATCH_DUPLICATE_CASE.remedy(),
                                                            )
                                                        });
                                                    } else {
                                                        first_seen.insert(vid, item_span);
                                                    }
                                                    if let Some(canon) = &canonical {
                                                        let mut by_name: HashMap<&str, (usize, Ty)> = HashMap::new();
                                                        for (bname, fidx, fty) in self.meter.each(&bound) {
                                                            by_name.insert(bname.text.as_str(), (*fidx, fty.clone()));
                                                        }
                                                        let mut field_indices = Vec::new();
                                                        let mut ok = by_name.len() == canon.len();
                                                        let mut type_mismatched = false;
                                                        if ok {
                                                            for (cname, cty) in self.meter.each(canon) {
                                                                match by_name.get(cname.text.as_str()) {
                                                                    Some((fidx, fty)) if fty == cty => field_indices.push(*fidx),
                                                                    Some((_, fty)) => {
                                                                        ok = false;
                                                                        type_mismatched = true;
                                                                        self.refuse(
                                                                            cx.file(),
                                                                            item_span,
                                                                            ids::TYPE_MISMATCH,
                                                                            format!(
                                                                                "shared `{}` binding `{}` has type `{}` here but `{}` in an earlier case of this arm",
                                                                                words::CASE,
                                                                                cname.text,
                                                                                self.show(fty),
                                                                                self.show(cty),
                                                                            ),
                                                                            ids::TYPE_MISMATCH.remedy(),
                                                                        );
                                                                        break;
                                                                    }
                                                                    None => {
                                                                        ok = false;
                                                                        break;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        if !ok {
                                                            refused_case = true;
                                                            if !type_mismatched {
                                                                let message = if canon.is_empty() {
                                                                    format!(
                                                                        "earlier cases in this shared `{}` arm bind nothing, so `{}` cannot introduce bindings",
                                                                        words::CASE,
                                                                        name.text,
                                                                    )
                                                                } else {
                                                                    format!(
                                                                        "every case in a shared `{}` arm must bind the exact same names with matching types",
                                                                        words::CASE,
                                                                    )
                                                                };
                                                                self.refuse(
                                                                    cx.file(),
                                                                    item_span,
                                                                    ids::MATCH_CASE_FORM,
                                                                    message,
                                                                    ids::MATCH_CASE_FORM.remedy(),
                                                                );
                                                            }
                                                        } else {
                                                            alts.push(out::TaggedVariantAlt { variant: vid, field_indices });
                                                        }
                                                    } else {
                                                        let mut canon_vec = Vec::new();
                                                        let mut field_indices = Vec::new();
                                                        for (bname, fidx, fty) in self.meter.each(bound) {
                                                            canon_vec.push((bname, fty));
                                                            field_indices.push(fidx);
                                                        }
                                                        canonical = Some(canon_vec);
                                                        alts.push(out::TaggedVariantAlt { variant: vid, field_indices });
                                                    }
                                                }
                                                None => refused_case = true,
                                            }
                                        }
                                        _ => {
                                            refused_case = true;
                                            self.refuse(
                                                cx.file(),
                                                item_span,
                                                ids::MATCH_CASE_FORM,
                                                format!("a case of a `{}` on `{enum_name}` must name one of its declared cases", words::MATCH),
                                                ids::MATCH_CASE_FORM.remedy(),
                                            );
                                        }
                                    }
                                }
                                let mut binding_locals = Vec::new();
                                if let Some(canon) = &canonical {
                                    for (bname, bty) in self.meter.each(canon) {
                                        let local = cx.declare_case_slot(bname.text.as_str(), bty.clone());
                                        stats.local_names.push(bname.text.clone());
                                        binding_locals.push(local);
                                    }
                                }
                                let (c_steps, c_ret) = self.check_operation_block(
                                    cx,
                                    &case.steps,
                                    returns,
                                    stats,
                                );
                                for _ in self.meter.each(0..binding_locals.len()) {
                                    cx.leave_case_slot();
                                }
                                all_return = all_return && c_ret;
                                if !alts.is_empty() {
                                    checked_cases.push((alts, binding_locals, c_steps));
                                }
                            }
                            for (wspan, is_else) in self.meter.each(wildcard_spans) {
                                let missing: Vec<String> = self
                                    .tagged_enums
                                    .get(enum_id.0)
                                    .map(|info| {
                                        self.meter
                                            .each(info.variants.iter().enumerate())
                                            .filter_map(|(vid, v)| (!covered.contains(&vid)).then(|| format!("`{}`", v.syntax.name.text)))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                self.meter.charge(missing.len());
                                let word = if is_else { words::ELSE } else { "_" };
                                let message = if missing.is_empty() {
                                    format!("a `{}` on `{enum_name}` takes no wildcard `{word}`: every case is already listed explicitly", words::MATCH)
                                } else {
                                    format!(
                                        "a `{}` on `{enum_name}` takes no wildcard `{word}`: list missing cases explicitly ({})",
                                        words::MATCH,
                                        missing.join(", "), // unmetered: charged above
                                    )
                                };
                                self.refuse(cx.file(), wspan, ids::MATCH_ENUM_WILDCARD, message, ids::MATCH_ENUM_WILDCARD.remedy());
                            }
                            if !refused_case && covered.len() < variant_count {
                                let missing: Vec<String> = self
                                    .tagged_enums
                                    .get(enum_id.0)
                                    .map(|info| {
                                        self.meter
                                            .each(info.variants.iter().enumerate())
                                            .filter_map(|(vid, v)| (!covered.contains(&vid)).then(|| format!("`{}`", v.syntax.name.text)))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                self.meter.charge(missing.len());
                                self.refuse(
                                    cx.file(),
                                    *span,
                                    ids::MATCH_NOT_EXHAUSTIVE,
                                    format!("this `{}` does not cover {}", words::MATCH, missing.join(", ")), // unmetered: charged above
                                    ids::MATCH_NOT_EXHAUSTIVE.remedy(),
                                );
                            } else if !refused_case {
                                if all_return && !checked_cases.is_empty() {
                                    returned = true;
                                }
                                out_steps.push(CheckedOpStep::MatchTaggedEnum {
                                    subject: subj,
                                    cases: checked_cases,
                                });
                            }
                        }
                        Ty::Text | Ty::Number => {
                            let is_text = subj.ty == Ty::Text;
                            let expected_lit = if is_text {
                                "a quoted string literal (`case \"a\"`)"
                            } else {
                                "a numeric literal (`case 1`)"
                            };
                            let mut seen_text: HashMap<String, Span> = HashMap::new();
                            let mut seen_num: HashMap<u64, Span> = HashMap::new();
                            let mut checked_cases: Vec<(OpenCaseKey, Vec<CheckedOpStep>)> = Vec::new();
                            let mut all_return = true;
                            let mut refused_case = false;
                            let mut wildcard_seen = false;
                            let mut has_trailing_wildcard = false;
                            let count = cases.len();
                            for (case_idx, case) in self.meter.each(cases.iter().enumerate()) {
                                let header_ok = case.word
                                    && ((case.one_line && case.mark == syn::CaseMark::Lambda)
                                        || (!case.one_line && case.mark == syn::CaseMark::None));
                                if !header_ok {
                                    refused_case = true;
                                    let shown = self.show(&subj.ty);
                                    let expected_form = if case.one_line {
                                        format!("`{} … {}`", words::CASE, words::LAMBDA)
                                    } else {
                                        format!("`{} …`", words::CASE)
                                    };
                                    self.refuse(
                                        cx.file(),
                                        case.at,
                                        ids::MATCH_CASE_FORM,
                                        format!("a case of a `{}` on `{shown}` must be written {expected_form}", words::MATCH),
                                        Remedy::of_form(format!("Write each case starting with `{}` (with `{}` for one-line arms).", words::CASE, words::LAMBDA)),
                                    );
                                }
                                let is_last = case_idx.saturating_add(1) == count;
                                let is_standalone_wildcard = matches!(&case.pattern, syn::Pattern::Name(name) if name == "_");
                                if is_standalone_wildcard {
                                    if wildcard_seen {
                                        refused_case = true;
                                        self.refuse(
                                            cx.file(),
                                            case.at,
                                            ids::MATCH_DUPLICATE_CASE,
                                            format!("`_` is already handled by an earlier case in this `{}`", words::MATCH),
                                            ids::MATCH_DUPLICATE_CASE.remedy(),
                                        );
                                    } else if !is_last {
                                        refused_case = true;
                                        self.refuse(
                                            cx.file(),
                                            case.at,
                                            ids::MATCH_CASE_FORM,
                                            format!("`{} _` must be the final case of a `{}`: cases after it are unreachable", words::CASE, words::MATCH),
                                            Remedy::of_form(format!("Move `{} _` to the final case of this `{}`.", words::CASE, words::MATCH)),
                                        );
                                    } else {
                                        has_trailing_wildcard = true;
                                    }
                                    wildcard_seen = true;
                                    let (c_steps, c_ret) = self.check_operation_block(
                                        cx,
                                        &case.steps,
                                        returns,
                                        stats,
                                    );
                                    all_return = all_return && c_ret;
                                    checked_cases.push((OpenCaseKey::Else, c_steps));
                                    continue;
                                }
                                let single = [(case.at, case.pattern.clone())];
                                let (is_or, items): (bool, &[(Span, syn::Pattern)]) = match &case.pattern {
                                    syn::Pattern::Or(items) => (true, items.as_slice()),
                                    _ => (false, &single),
                                };
                                let mut arm_texts: Vec<String> = Vec::new();
                                let mut arm_nums: Vec<f64> = Vec::new();
                                for (item_span, item_pat) in self.meter.each(items) {
                                    match item_pat {
                                        syn::Pattern::Text(val) if is_text => {
                                            if let Some(&first_span) = seen_text.get(val.as_str()) {
                                                refused_case = true;
                                                let shown = words::quoted(val).unwrap_or_else(|| val.clone());
                                                let also = vec![Seen { file: cx.file(), at: first_span, note: format!("`{shown}` is first handled here") }];
                                                self.raise(Raised {
                                                    also,
                                                    ..Raised::new(
                                                        cx.file(),
                                                        *item_span,
                                                        ids::MATCH_DUPLICATE_CASE,
                                                        format!("`{shown}` is already handled by an earlier case in this `{}`", words::MATCH),
                                                        ids::MATCH_DUPLICATE_CASE.remedy(),
                                                    )
                                                });
                                            } else {
                                                seen_text.insert(val.clone(), *item_span);
                                                arm_texts.push(val.clone());
                                            }
                                        }
                                        syn::Pattern::Number(n) if !is_text => {
                                            let canon = if *n == 0.0 { 0.0 } else { *n };
                                            let bits = canon.to_bits();
                                            if let Some(&first_span) = seen_num.get(&bits) {
                                                refused_case = true;
                                                let also = vec![Seen { file: cx.file(), at: first_span, note: format!("`{canon}` is first handled here") }];
                                                self.raise(Raised {
                                                    also,
                                                    ..Raised::new(
                                                        cx.file(),
                                                        *item_span,
                                                        ids::MATCH_DUPLICATE_CASE,
                                                        format!("`{canon}` is already handled by an earlier case in this `{}`", words::MATCH),
                                                        ids::MATCH_DUPLICATE_CASE.remedy(),
                                                    )
                                                });
                                            } else {
                                                seen_num.insert(bits, *item_span);
                                                arm_nums.push(canon);
                                            }
                                        }
                                        syn::Pattern::Name(name) if name == "_" && is_or => {
                                            refused_case = true;
                                            self.refuse(
                                                cx.file(),
                                                *item_span,
                                                ids::MATCH_CASE_FORM,
                                                format!("`_` cannot be combined with other patterns in a `{}` list", words::CASE),
                                                Remedy::of_form(format!("Write `{} _` alone as the final case of this `{}`.", words::CASE, words::MATCH)),
                                            );
                                        }
                                        syn::Pattern::Else => {
                                            refused_case = true;
                                            self.refuse(
                                                cx.file(),
                                                *item_span,
                                                ids::MATCH_CASE_FORM,
                                                format!("an open `{}` uses `{} _` as its trailing catch-all, not `{}`", words::MATCH, words::CASE, words::ELSE),
                                                Remedy::of_form(format!("Write `{} _` as the final case of this `{}`.", words::CASE, words::MATCH)),
                                            );
                                        }
                                        _ => {
                                            refused_case = true;
                                            let shown = self.show(&subj.ty);
                                            self.refuse(
                                                cx.file(),
                                                *item_span,
                                                ids::MATCH_CASE_FORM,
                                                format!("a case of a `{}` on `{shown}` takes {expected_lit} or trailing `{} _`", words::MATCH, words::CASE),
                                                Remedy::of_form(format!("Write {expected_lit} or trailing `{} _`.", words::CASE)),
                                            );
                                        }
                                    }
                                }
                                let (c_steps, c_ret) = self.check_operation_block(
                                    cx,
                                    &case.steps,
                                    returns,
                                    stats,
                                );
                                all_return = all_return && c_ret;
                                if is_text {
                                    checked_cases.push((OpenCaseKey::Text(arm_texts), c_steps));
                                } else {
                                    checked_cases.push((OpenCaseKey::Number(arm_nums), c_steps));
                                }
                            }
                            if !refused_case && !has_trailing_wildcard {
                                let shown = self.show(&subj.ty);
                                self.refuse(
                                    cx.file(),
                                    *span,
                                    ids::MATCH_NOT_EXHAUSTIVE,
                                    format!("this `{}` on `{shown}` needs a trailing `{} _` case to cover all other values", words::MATCH, words::CASE),
                                    Remedy::of_form(format!("Add a trailing `{} _` case as the final arm of this `{}`.", words::CASE, words::MATCH)),
                                );
                            } else if !refused_case {
                                if all_return && !checked_cases.is_empty() {
                                    returned = true;
                                }
                                out_steps.push(CheckedOpStep::MatchOpen {
                                    subject: subj,
                                    cases: checked_cases,
                                });
                            }
                        }
                        other => {
                            let shown = self.show(&other);
                            self.refuse(
                                cx.file(),
                                subject.span,
                                ids::OPERATION_BODY,
                                format!(
                                    "`match` in an `export operation` matches an `option`, `enum`, `string`, or `number`, not `{shown}`"
                                ),
                                ids::OPERATION_BODY.remedy(),
                            );
                        }
                    }
                }
                syn::OperationStep::Expr { span, value, .. } => {
                    if !is_last {
                        self.refuse(
                            cx.file(),
                            *span,
                            ids::OPERATION_BODY,
                            "a value expression in an `export operation` must be the final line of its block; bind intermediate values with `let`"
                                .to_owned(),
                            ids::OPERATION_BODY.remedy(),
                        );
                        continue;
                    }
                    let checked = self.expr(cx, value, Some(super::expected::Want::Hint(returns)));
                    if !is_poison(returns)
                        && !is_poison(&checked.ty)
                        && fits(returns, &checked.ty) != Fit::Yes
                    {
                        let message = format!(
                            "operation returns `{}`, and this expression has type `{}`",
                            self.show(returns),
                            self.show(&checked.ty)
                        );
                        self.refuse(
                            cx.file(),
                            value.span,
                            ids::TYPE_MISMATCH,
                            message,
                            ids::TYPE_MISMATCH.remedy(),
                        );
                    }
                    returned = true;
                    out_steps.push(CheckedOpStep::Return { value: checked });
                }
            }
        }
        self.leave(cx, declared);
        (out_steps, returned)
    }

    fn operation_extern_return_type(
        &mut self,
        file: usize,
        ext_idx: usize,
        name: &'a syn::Name,
        is: Option<&'a syn::Type>,
        call_span: Span,
    ) -> Ty {
        let declared = self.externs.get(ext_idx).and_then(|e| e.answer.clone());
        match (declared, is) {
            (Some(ans), None) => ans,
            (Some(ans), Some(ann)) => {
                let resolved = self
                    .declared_type(Site::File(file), ann, super::TypeAt::Parameter)
                    .unwrap_or_else(poison);
                if !is_poison(&ans)
                    && !is_poison(&resolved)
                    && self.fits_value(&resolved, &ans) != Fit::Yes
                {
                    let message = format!(
                        "`{}` is typed as `{}`, and the called extern returns `{}`",
                        name.text,
                        self.show(&resolved),
                        self.show(&ans)
                    );
                    self.refuse(
                        file,
                        ann.span,
                        ids::TYPE_MISMATCH,
                        message,
                        ids::TYPE_MISMATCH.remedy(),
                    );
                }
                resolved
            }
            (None, Some(ann)) => self
                .declared_type(Site::File(file), ann, super::TypeAt::Parameter)
                .unwrap_or_else(poison),
            (None, None) => {
                self.refuse(
                    file,
                    call_span,
                    ids::OPERATION_BODY,
                    format!(
                        "this source declares no answer type; annotate `let {}: <Type> = …`",
                        name.text
                    ),
                    ids::OPERATION_BODY.remedy(),
                );
                poison()
            }
        }
    }

    fn extract_operation_description(&self, syntax: &syn::Operation) -> String {
        let mut out = String::new();
        for comment in self.meter.each(&syntax.comments) {
            let trimmed = comment.text.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
        }
        out
    }

    fn validate_operation_json_type(&self, ty: &Ty, depth: usize) -> Option<String> {
        if !self.meter.charge(1) {
            return None;
        }
        if depth > MAX_OPERATION_DEPTH {
            return Some(format!(
                "type nesting exceeds maximum depth of {MAX_OPERATION_DEPTH}"
            ));
        }
        match ty {
            Ty::Text | Ty::Number | Ty::Boolean | Ty::Enum(_) => None,
            Ty::Optional(inner) => self.validate_operation_json_type(inner, depth.saturating_add(1)),
            Ty::List(inner) => self.validate_operation_json_type(inner, depth.saturating_add(1)),
            Ty::Shape(shape_id) => {
                let Some(shape) = self.shapes.get(shape_id.0) else {
                    return None;
                };
                for field in self.meter.each(&shape.fields) {
                    if field.name.text.len() > MAX_OPERATION_NAME_BYTES {
                        return Some(format!(
                            "field `{}` exceeds maximum identifier length of {MAX_OPERATION_NAME_BYTES} bytes",
                            field.name.text
                        ));
                    }
                    if is_forbidden_operation_key(&field.name.text) {
                        return Some(format!(
                            "field `{}` uses a forbidden property name",
                            field.name.text
                        ));
                    }
                    if let Some(reason) =
                        self.validate_operation_json_type(&field.ty, depth.saturating_add(1))
                    {
                        return Some(reason);
                    }
                }
                None
            }
            Ty::TaggedEnum(_) => Some(format!(
                "named `{}` `{}` cannot cross an `export operation` boundary yet",
                words::ENUM,
                self.show(ty),
            )),
            other => Some(format!("`{}` cannot be represented as JSON", self.show(other))),
        }
    }

    fn params_to_json_schema(&self, params: &[FieldDecl]) -> Result<String, String> {
        let mut out = String::new();
        let mut nodes = 0usize;
        self.write_params_json_schema(&mut out, params, &mut nodes)?;
        Ok(out)
    }

    fn ty_to_json_schema(&self, ty: &Ty) -> Result<String, String> {
        let mut out = String::new();
        let mut nodes = 0usize;
        self.write_ty_json_schema(&mut out, ty, 0, &mut nodes)?;
        Ok(out)
    }

    fn write_params_json_schema(
        &self,
        out: &mut String,
        params: &[FieldDecl],
        nodes: &mut usize,
    ) -> Result<(), String> {
        charge_schema_node(nodes)?;
        let mut props: BTreeMap<&str, &Ty> = BTreeMap::new();
        let mut required: BTreeSet<&str> = BTreeSet::new();
        for param in self.meter.each(params) {
            props.insert(param.name.text.as_str(), &param.ty);
            if !matches!(param.ty, Ty::Optional(_)) {
                required.insert(param.name.text.as_str());
            }
        }
        schema_push_str(out, "{\"additionalProperties\":false,\"properties\":{")?;
        for (idx, (name, ty)) in self.meter.each(props.into_iter().enumerate()) {
            if idx > 0 {
                schema_push_str(out, ",")?;
            }
            schema_push_json_string(out, name)?;
            schema_push_str(out, ":")?;
            self.write_ty_json_schema(out, ty, 1, nodes)?;
        }
        schema_push_str(out, "},\"required\":[")?;
        for (idx, name) in self.meter.each(required.into_iter().enumerate()) {
            if idx > 0 {
                schema_push_str(out, ",")?;
            }
            schema_push_json_string(out, name)?;
        }
        schema_push_str(out, "],\"type\":\"object\"}")
    }

    fn write_ty_json_schema(
        &self,
        out: &mut String,
        ty: &Ty,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<(), String> {
        if !self.meter.charge(1) {
            return Err("exceeded compiler work budget".to_owned());
        }
        if depth > MAX_OPERATION_DEPTH {
            return Err(format!(
                "exceeds maximum nesting depth of {MAX_OPERATION_DEPTH}"
            ));
        }
        match ty {
            Ty::Text => {
                charge_schema_node(nodes)?;
                schema_push_str(out, "{\"type\":\"string\"}")
            }
            Ty::Number => {
                charge_schema_node(nodes)?;
                schema_push_str(out, "{\"type\":\"number\"}")
            }
            Ty::Boolean => {
                charge_schema_node(nodes)?;
                schema_push_str(out, "{\"type\":\"boolean\"}")
            }
            Ty::Enum(enum_id) => {
                charge_schema_node(nodes)?;
                schema_push_str(out, "{\"enum\":[")?;
                if let Some(set) = self.sets.get(enum_id.set) {
                    if set.members.is_empty() || set.members.len() > MAX_OPERATION_SCHEMA_ENUM_VALUES
                    {
                        return Err(format!(
                            "enum has {} values, exceeding maximum of {MAX_OPERATION_SCHEMA_ENUM_VALUES}",
                            set.members.len()
                        ));
                    }
                    for (idx, val) in self.meter.each(set.members.iter().enumerate()) {
                        if idx > 0 {
                            schema_push_str(out, ",")?;
                        }
                        schema_push_json_string(out, val)?;
                    }
                }
                schema_push_str(out, "],\"type\":\"string\"}")
            }
            Ty::List(inner) => {
                charge_schema_node(nodes)?;
                schema_push_str(out, "{\"items\":")?;
                self.write_ty_json_schema(out, inner, depth.saturating_add(1), nodes)?;
                schema_push_str(out, ",\"type\":\"array\"}")
            }
            Ty::Shape(shape_id) => self.write_shape_json_schema(out, *shape_id, false, depth, nodes),
            Ty::Optional(inner) => match inner.as_ref() {
                Ty::Text => {
                    charge_schema_node(nodes)?;
                    schema_push_str(out, "{\"nullable\":true,\"type\":[\"string\",\"null\"]}")
                }
                Ty::Number => {
                    charge_schema_node(nodes)?;
                    schema_push_str(out, "{\"nullable\":true,\"type\":[\"number\",\"null\"]}")
                }
                Ty::Boolean => {
                    charge_schema_node(nodes)?;
                    schema_push_str(out, "{\"nullable\":true,\"type\":[\"boolean\",\"null\"]}")
                }
                Ty::Enum(enum_id) => {
                    charge_schema_node(nodes)?;
                    schema_push_str(out, "{\"enum\":[")?;
                    let mut wrote = false;
                    if let Some(set) = self.sets.get(enum_id.set) {
                        let total_values = set.members.len().saturating_add(1);
                        if total_values > MAX_OPERATION_SCHEMA_ENUM_VALUES {
                            return Err(format!(
                                "optional enum has {total_values} values (including null), exceeding maximum of {MAX_OPERATION_SCHEMA_ENUM_VALUES}"
                            ));
                        }
                        for val in self.meter.each(set.members.iter()) {
                            if wrote {
                                schema_push_str(out, ",")?;
                            }
                            schema_push_json_string(out, val)?;
                            wrote = true;
                        }
                    }
                    if wrote {
                        schema_push_str(out, ",")?;
                    }
                    schema_push_str(out, "null],\"nullable\":true,\"type\":[\"string\",\"null\"]}")
                }
                Ty::List(elem) => {
                    charge_schema_node(nodes)?;
                    schema_push_str(out, "{\"items\":")?;
                    self.write_ty_json_schema(out, elem, depth.saturating_add(1), nodes)?;
                    schema_push_str(out, ",\"nullable\":true,\"type\":[\"array\",\"null\"]}")
                }
                Ty::Shape(shape_id) => {
                    self.write_shape_json_schema(out, *shape_id, true, depth, nodes)
                }
                other => self.write_ty_json_schema(
                    out,
                    &optional(other.clone()),
                    depth.saturating_add(1),
                    nodes,
                ),
            },
            _ => {
                charge_schema_node(nodes)?;
                schema_push_str(out, "{}")
            }
        }
    }

    fn write_shape_json_schema(
        &self,
        out: &mut String,
        shape_id: ShapeId,
        nullable: bool,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<(), String> {
        if depth > MAX_OPERATION_DEPTH {
            return Err(format!(
                "exceeds maximum nesting depth of {MAX_OPERATION_DEPTH}"
            ));
        }
        charge_schema_node(nodes)?;
        let Some(shape) = self.shapes.get(shape_id.0) else {
            return schema_push_str(
                out,
                "{\"additionalProperties\":false,\"properties\":{},\"required\":[],\"type\":\"object\"}",
            );
        };
        let mut props: BTreeMap<&str, &Ty> = BTreeMap::new();
        let mut required: BTreeSet<&str> = BTreeSet::new();
        for field in self.meter.each(&shape.fields) {
            props.insert(field.name.text.as_str(), &field.ty);
            if !matches!(field.ty, Ty::Optional(_)) {
                required.insert(field.name.text.as_str());
            }
        }
        schema_push_str(out, "{\"additionalProperties\":false,")?;
        if nullable {
            schema_push_str(out, "\"nullable\":true,")?;
        }
        schema_push_str(out, "\"properties\":{")?;
        for (idx, (name, ty)) in self.meter.each(props.into_iter().enumerate()) {
            if idx > 0 {
                schema_push_str(out, ",")?;
            }
            schema_push_json_string(out, name)?;
            schema_push_str(out, ":")?;
            self.write_ty_json_schema(out, ty, depth.saturating_add(1), nodes)?;
        }
        schema_push_str(out, "},\"required\":[")?;
        for (idx, name) in self.meter.each(required.into_iter().enumerate()) {
            if idx > 0 {
                schema_push_str(out, ",")?;
            }
            schema_push_json_string(out, name)?;
        }
        if nullable {
            schema_push_str(out, "],\"type\":[\"object\",\"null\"]}")
        } else {
            schema_push_str(out, "],\"type\":\"object\"}")
        }
    }

    /// Message when an expression inside an `export operation` attempts to call
    /// a host extern outside a `let` step.
    pub(super) fn operation_call_said(
        &self,
        at: Span,
        name: &str,
        found: Found,
    ) -> Option<super::near::Said> {
        match found {
            Found::Item(Item::Extern(_)) => Some(super::near::Said {
                at,
                kind: ids::OPERATION_BODY,
                message: format!(
                    "`{name}` is a host extern and must be bound directly in a `{}` step: `{} answer = {name}(…)`",
                    words::LET,
                    words::LET
                ),
                fix: ids::OPERATION_BODY.remedy(),
            }),
            Found::Item(Item::Send(_)) => Some(super::near::Said {
                at,
                kind: ids::OPERATION_BODY,
                message: format!(
                    "`{name}` has no answer type and cannot be called inside an `export operation`"
                ),
                fix: ids::OPERATION_BODY.remedy(),
            }),
            _ => None,
        }
    }
}

fn steps_always_return(steps: &[OperationStep]) -> bool {
    match steps.last() {
        Some(OperationStep::Return { .. }) => true,
        Some(OperationStep::If {
            then_steps,
            else_steps: Some(else_steps),
            ..
        }) => steps_always_return(then_steps) && steps_always_return(else_steps),
        _ => false,
    }
}

fn charge_schema_node(nodes: &mut usize) -> Result<(), String> {
    *nodes = nodes.saturating_add(1);
    if *nodes > MAX_OPERATION_SCHEMA_NODES {
        return Err(format!(
            "exceeds maximum of {MAX_OPERATION_SCHEMA_NODES} schema nodes"
        ));
    }
    Ok(())
}

fn schema_push_str(out: &mut String, s: &str) -> Result<(), String> {
    if out.len().saturating_add(s.len()) > MAX_OPERATION_SCHEMA_BYTES {
        return Err(format!(
            "exceeds maximum size of {MAX_OPERATION_SCHEMA_BYTES} bytes"
        ));
    }
    out.push_str(s);
    Ok(())
}

fn schema_push_json_string(out: &mut String, s: &str) -> Result<(), String> {
    let mut encoded = String::new();
    write_json_string(&mut encoded, s);
    schema_push_str(out, &encoded)
}

fn op_step_span(step: &syn::OperationStep) -> Span {
    match step {
        syn::OperationStep::Let { span, .. }
        | syn::OperationStep::If { span, .. }
        | syn::OperationStep::IfCase { span, .. }
        | syn::OperationStep::Match { span, .. }
        | syn::OperationStep::Expr { span, .. } => *span,
    }
}
