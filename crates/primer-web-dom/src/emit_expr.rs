//! Forward-only stack VM lowering: compiles `primer_plan::Code` bytecode
//! slices (`Instr`) into clean JavaScript expressions and transactional action
//! blocks without shipping a bytecode interpreter loop.

use std::collections::{BTreeMap, BTreeSet};
use core::fmt::Write as _;

use primer_plan::{
    AnsweredBy, Builtin, Code, EnvField, FactRef, Format, Instr, Place, RouterOp, RowId, RuleKind,
    Tables, TypeId, TypeKind, Value,
};

use crate::json::{js_number, js_string};

/// Tracks named ES imports from `@nuxie/nux-web-rt` and pooled long string
/// literals (`>= 64` bytes -> module-level `const _strN = ...;`).
#[derive(Clone)]
pub struct EmitCtx {
    uses: BTreeSet<&'static str>,
    strings: Vec<String>,
    string_ids: BTreeMap<String, usize>,
    max_value_size: u32,
}

impl Default for EmitCtx {
    fn default() -> Self {
        Self {
            uses: BTreeSet::new(),
            strings: Vec::new(),
            string_ids: BTreeMap::new(),
            max_value_size: primer_plan::limits::MAX_VALUE_SIZE,
        }
    }
}

impl EmitCtx {
    pub fn with_max_value_size(max_value_size: u32) -> Self {
        Self {
            max_value_size,
            ..Self::default()
        }
    }

    pub fn max_value_size(&self) -> u32 {
        self.max_value_size
    }

    /// Marks `sym` as used and returns its bare identifier for direct named import.
    pub fn use_rt(&mut self, sym: &'static str) -> &'static str {
        self.uses.insert(sym);
        sym
    }

    /// Emits a JS string literal, pooling strings of length `>= 64` bytes into
    /// deduplicated module-level constants `const _strN = ...;`.
    pub fn string_lit(&mut self, s: &str) -> String {
        if s.len() >= 64 {
            if let Some(&id) = self.string_ids.get(s) {
                return format!("_str{id}");
            }
            let id = self.strings.len();
            self.strings.push(s.to_owned());
            self.string_ids.insert(s.to_owned(), id);
            return format!("_str{id}");
        }
        js_string(s)
    }

    /// Renders a sorted runtime destructuring statement (`const { ... } = rt;`)
    /// inside `createBundle(rt)` so generated modules have zero bare ES imports.
    pub fn emit_rt_destructure(&self) -> String {
        if self.uses.is_empty() {
            return String::new();
        }
        let names: Vec<&str> = self.uses.iter().copied().collect();
        format!("  const {{ {} }} = rt;\n", names.join(", "))
    }

    /// Renders pooled module-level string constants (`const _str0 = ...;`).
    pub fn emit_string_pool(&self) -> String {
        let mut out = String::new();
        for (idx, s) in self.strings.iter().enumerate() {
            let _ = writeln!(out, "const _str{idx} = {};", js_string(s));
        }
        out
    }
}

/// Scope in which a `Code` body is lowered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyScope {
    /// Root expression (slot starts, derives, read args/when, task when/key/moment, route props).
    RootExpr,
    /// Root transactional action (reads pre-action snapshot via `tx.peek`, writes via `tx.write`, defers requests).
    RootAction,
    /// Component expression (own slots, props, bindings, region subjects, handler args).
    ComponentExpr,
    /// Component transactional action (`StoreOwn`, `CallProp`, `Fire`).
    ComponentAction,
}

impl BodyScope {
    pub const fn is_action(self) -> bool {
        matches!(self, BodyScope::RootAction | BodyScope::ComponentAction)
    }
}

/// Lowered JS expression plus whether it is guaranteed to evaluate to a JS
/// primitive (number, boolean, or string), enabling `===`/`!==` fast paths.
#[derive(Clone, Debug)]
struct ExprVal {
    code: String,
    is_prim: bool,
}

impl ExprVal {
    fn prim(code: String) -> Self {
        Self { code, is_prim: true }
    }

    fn dyn_val(code: String) -> Self {
        Self { code, is_prim: false }
    }
}

fn value_is_prim(value: &Value) -> bool {
    matches!(
        value,
        Value::Number(_) | Value::Bool(_) | Value::Text(_) | Value::Duration(_) | Value::Moment(_)
    )
}

/// Serializes a constant `primer_plan::Value` into a JS literal expression.
pub fn emit_value(value: &Value, ctx: &mut EmitCtx) -> String {
    match value {
        Value::Number(n) => js_number(n.get()),
        Value::Bool(b) => if *b { "true".to_owned() } else { "false".to_owned() },
        Value::Text(s) => ctx.string_lit(s),
        Value::None => ctx.use_rt("NONE").to_owned(),
        Value::Some(inner) => {
            let s = ctx.use_rt("some");
            format!("{s}({})", emit_value(inner, ctx))
        }
        Value::Record(fields) | Value::List(fields) => {
            let mut out = String::from("[");
            for (idx, item) in fields.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                out.push_str(&emit_value(item, ctx));
            }
            out.push(']');
            out
        }
        Value::Duration(ms) | Value::Moment(ms) => ms.to_string(),
    }
}

/// Lowers an expression `Code` body into a JS expression string.
///
/// Linear bodies and structured conditional diamonds (`JumpIfFalse`/`Jump`,
/// `JumpIfNone`/`Jump`, and leading SSA locals) fold directly into concise JS
/// expressions; general forward-branching bodies lower into a loop-free IIFE
/// over ascending basic blocks.
pub fn emit_expr(tables: &Tables, code: Code, scope: BodyScope, ctx: &mut EmitCtx) -> String {
    let Some(body) = tables.body(code) else {
        return "undefined".to_owned();
    };
    if body.is_empty() {
        return "undefined".to_owned();
    }
    let mut trial = ctx.clone();
    if let Some(folded) = try_fold_linear_expr(tables, body, scope, &mut trial) {
        *ctx = trial;
        return folded;
    }
    let empty_declared = BTreeSet::new();
    let lowered = lower_region(tables, body, 0, body.len(), code.locals, &empty_declared, scope, false, ctx);
    format!("(() => {{\n{lowered}}})()")
}

/// Lowers an action `Code` body into JS statements executed inside `act((tx) => { ... })`.
pub fn emit_action_body(tables: &Tables, code: Code, scope: BodyScope, ctx: &mut EmitCtx) -> String {
    let Some(body) = tables.body(code) else {
        return String::new();
    };
    if body.is_empty() {
        return String::new();
    }
    let empty_declared = BTreeSet::new();
    lower_region(tables, body, 0, body.len(), code.locals, &empty_declared, scope, true, ctx)
}

/// Fast path (`TernaryScan`): folds linear expressions, leading SSA `SetLocal`
/// bindings, and structured `JumpIfFalse`/`Jump` + `JumpIfNone`/`Jump` diamonds
/// into inline `(cond ? a : b)` expressions without `_j` state-machine blocks.
fn try_fold_linear_expr(
    tables: &Tables,
    body: &[Instr],
    scope: BodyScope,
    ctx: &mut EmitCtx,
) -> Option<String> {
    let mut bindings: Vec<(u16, String)> = Vec::new();
    let mut bound_slots: BTreeSet<u16> = BTreeSet::new();
    let mut stack: Vec<ExprVal> = Vec::new();
    let hi = body.len();
    let mut pc = 0usize;

    while pc < hi {
        let &instr = body.get(pc)?;
        match instr {
            Instr::SetLocal(slot) => {
                if stack.len() != 1 || bound_slots.contains(&slot) {
                    return None;
                }
                let val = stack.pop()?;
                bindings.push((slot, val.code));
                bound_slots.insert(slot);
            }
            Instr::Return => {
                if pc.saturating_add(1) != hi {
                    return None;
                }
                let expr = stack.pop().filter(|_| stack.is_empty())?;
                return Some(wrap_ssa_bindings(&bindings, &expr.code));
            }
            _ => {
                pc = step_fold_instr(tables, body, pc, hi, scope, &bound_slots, &mut stack, ctx)?;
                continue;
            }
        }
        pc = pc.saturating_add(1);
    }

    let expr = stack.pop().filter(|_| stack.is_empty())?;
    Some(wrap_ssa_bindings(&bindings, &expr.code))
}

fn wrap_ssa_bindings(bindings: &[(u16, String)], expr: &str) -> String {
    if bindings.is_empty() {
        return expr.to_owned();
    }
    let mut out = String::from("(() => { ");
    for (slot, init) in bindings {
        let _ = write!(out, "const _l{slot} = {init}; ");
    }
    let _ = write!(out, "return {expr}; }})()");
    out
}

/// Recursively folds a pure bytecode slice `body[lo..hi]` into a single `ExprVal`.
#[allow(clippy::too_many_arguments)]
fn try_fold_slice(
    tables: &Tables,
    body: &[Instr],
    lo: usize,
    hi: usize,
    scope: BodyScope,
    bound_slots: &BTreeSet<u16>,
    ctx: &mut EmitCtx,
) -> Option<ExprVal> {
    let mut stack: Vec<ExprVal> = Vec::new();
    let mut pc = lo;
    while pc < hi {
        pc = step_fold_instr(tables, body, pc, hi, scope, bound_slots, &mut stack, ctx)?;
    }
    stack.pop().filter(|_| stack.is_empty())
}

#[allow(clippy::too_many_arguments)]
fn step_fold_instr(
    tables: &Tables,
    body: &[Instr],
    pc: usize,
    hi: usize,
    scope: BodyScope,
    bound_slots: &BTreeSet<u16>,
    stack: &mut Vec<ExprVal>,
    ctx: &mut EmitCtx,
) -> Option<usize> {
    let &instr = body.get(pc)?;
    match instr {
        Instr::JumpIfFalse(else_target) => {
            let else_pc = else_target as usize;
            if else_pc <= pc.saturating_add(1) || else_pc > hi {
                return None;
            }
            let jump_pc = else_pc.saturating_sub(1);
            let Some(&Instr::Jump(join_target)) = body.get(jump_pc) else {
                return None;
            };
            let join_pc = join_target as usize;
            if join_pc < else_pc || join_pc > hi {
                return None;
            }
            let cond = stack.pop()?;
            let then_val = try_fold_slice(tables, body, pc.saturating_add(1), jump_pc, scope, bound_slots, ctx)?;
            let else_val = try_fold_slice(tables, body, else_pc, join_pc, scope, bound_slots, ctx)?;
            stack.push(ExprVal {
                code: format!("({} ? {} : {})", cond.code, then_val.code, else_val.code),
                is_prim: then_val.is_prim && else_val.is_prim,
            });
            Some(join_pc)
        }
        Instr::JumpIfNone(none_target) => {
            let none_pc = none_target as usize;
            // Pattern: `JumpIfNone(none_pc); Jump(join_pc); <fallback>` (option unwrap-or-default).
            if none_pc != pc.saturating_add(2) || none_pc > hi {
                return None;
            }
            let Some(&Instr::Jump(join_target)) = body.get(pc.saturating_add(1)) else {
                return None;
            };
            let join_pc = join_target as usize;
            if join_pc < none_pc || join_pc > hi {
                return None;
            }
            let opt = stack.pop()?;
            let fallback = try_fold_slice(tables, body, none_pc, join_pc, scope, bound_slots, ctx)?;
            let none_sym = ctx.use_rt("NONE");
            stack.push(ExprVal::dyn_val(format!(
                "((_o) => (_o === {none_sym} ? {} : _o.$some))({})",
                fallback.code, opt.code
            )));
            Some(join_pc)
        }
        Instr::Local(slot) => {
            if !bound_slots.contains(&slot) {
                return None;
            }
            stack.push(ExprVal::dyn_val(format!("_l{slot}")));
            Some(pc.saturating_add(1))
        }
        Instr::Map { item, len } | Instr::Filter { item, len } => {
            let list_expr = stack.pop()?;
            let sub_lo = pc.checked_add(1)?;
            let sub_hi = sub_lo.checked_add(len as usize)?;
            if sub_hi > hi {
                return None;
            }
            let is_filter = matches!(instr, Instr::Filter { .. });
            let mut inner_declared = bound_slots.clone();
            inner_declared.insert(item);
            let sub = lower_region(
                tables,
                body,
                sub_lo,
                sub_hi,
                item.saturating_add(1),
                &inner_declared,
                scope,
                false,
                ctx,
            );
            let method = if is_filter { "filter" } else { "map" };
            stack.push(ExprVal::dyn_val(format!(
                "({}).{method}((_l{item}) => {{\n{sub}}})",
                list_expr.code
            )));
            Some(sub_hi)
        }
        Instr::Jump(_)
        | Instr::SetLocal(_)
        | Instr::Return
        | Instr::EndRegion
        | Instr::StoreSlot(_)
        | Instr::StoreOwn(_)
        | Instr::Go { .. }
        | Instr::Back
        | Instr::Dismiss
        | Instr::Exit
        | Instr::Answer
        | Instr::Send(_)
        | Instr::SendInto { .. }
        | Instr::ClearMutation(_)
        | Instr::Refresh(_)
        | Instr::CallProp(_)
        | Instr::Fire { .. } => None,
        other => {
            apply_pure_instr(tables, other, scope, stack, ctx)?;
            Some(pc.saturating_add(1))
        }
    }
}

/// Lowers `body[lo..hi]` into structured JS statements using strictly ascending
/// forward basic blocks (zero loops, zero interpreter dispatch).
#[allow(clippy::too_many_arguments)]
fn lower_region(
    tables: &Tables,
    body: &[Instr],
    lo: usize,
    hi: usize,
    locals: u16,
    outer_declared: &BTreeSet<u16>,
    scope: BodyScope,
    is_action: bool,
    ctx: &mut EmitCtx,
) -> String {
    let (depths, peak_depth) = compute_entry_and_peak_depths(body, lo, hi);

    // Collect locals written directly in this region (outside nested Map/Filter
    // callbacks) so we only declare locals not already bound in outer scope or
    // as a Map/Filter parameter.
    let mut region_locals: BTreeSet<u16> = BTreeSet::new();
    let mut scan = lo;
    let mut block_starts: BTreeSet<usize> = BTreeSet::new();
    block_starts.insert(lo);
    while scan < hi {
        let Some(&instr) = body.get(scan) else {
            break;
        };
        match instr {
            Instr::Map { len, .. } | Instr::Filter { len, .. } => {
                scan = scan.saturating_add(1).saturating_add(len as usize);
                continue;
            }
            Instr::SetLocal(slot) | Instr::Local(slot) => {
                if !outer_declared.contains(&slot) {
                    region_locals.insert(slot);
                }
            }
            Instr::Jump(target) | Instr::JumpIfFalse(target) | Instr::JumpIfNone(target) => {
                let t = target as usize;
                if t >= lo && t < hi {
                    block_starts.insert(t);
                }
                let next = scan.saturating_add(1);
                if next < hi {
                    block_starts.insert(next);
                }
            }
            Instr::Return | Instr::EndRegion => {
                let next = scan.saturating_add(1);
                if next < hi {
                    block_starts.insert(next);
                }
            }
            _ => {}
        }
        scan = scan.saturating_add(1);
    }

    let blocks: Vec<usize> = block_starts.into_iter().collect();
    let block_index: BTreeMap<usize, usize> = blocks
        .iter()
        .enumerate()
        .map(|(idx, &start)| (start, idx))
        .collect();

    let mut out = String::new();
    let multi_block = blocks.len() > 1;
    if multi_block {
        out.push_str("  let _j = 0;\n");
    }
    if !region_locals.is_empty() {
        out.push_str("  let ");
        for (idx, slot) in region_locals.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "_l{slot}");
        }
        out.push_str(";\n");
    }
    if peak_depth > 0 {
        out.push_str("  let ");
        for idx in 0..peak_depth {
            if idx > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "_s{idx}");
        }
        out.push_str(";\n");
    }

    let mut visible_locals: BTreeSet<u16> = outer_declared.clone();
    visible_locals.extend(region_locals.iter().copied());

    for (b_idx, &b_start) in blocks.iter().enumerate() {
        let b_end = blocks.get(b_idx.saturating_add(1)).copied().unwrap_or(hi);
        let indent = if multi_block && b_idx > 0 {
            let _ = writeln!(out, "  if (_j <= {b_idx}) {{");
            "    "
        } else {
            "  "
        };

        let mut depth = depths.get(&b_start).copied().unwrap_or(0);
        let mut slot_prim: Vec<bool> = vec![false; peak_depth.max(depth)];
        let mut pc = b_start;
        while pc < b_end {
            let Some(&instr) = body.get(pc) else {
                break;
            };
            match instr {
                Instr::Map { item, len } | Instr::Filter { item, len } => {
                    let top = depth.saturating_sub(1);
                    let sub_lo = pc.saturating_add(1);
                    let sub_hi = sub_lo.saturating_add(len as usize).min(hi);
                    let is_filter = matches!(instr, Instr::Filter { .. });
                    let method = if is_filter { "filter" } else { "map" };
                    let mut inner_declared = visible_locals.clone();
                    inner_declared.insert(item);
                    let sub = lower_region(
                        tables,
                        body,
                        sub_lo,
                        sub_hi,
                        locals.max(item.saturating_add(1)),
                        &inner_declared,
                        scope,
                        false,
                        ctx,
                    );
                    let _ = writeln!(out, "{indent}_s{top} = (_s{top}).{method}((_l{item}) => {{\n{sub}{indent}}});");
                    if let Some(flag) = slot_prim.get_mut(top) {
                        *flag = false;
                    }
                    pc = sub_hi;
                    continue;
                }
                Instr::Jump(target) => {
                    if let Some(&tb) = block_index.get(&(target as usize)) {
                        let _ = writeln!(out, "{indent}_j = {tb};");
                    }
                }
                Instr::JumpIfFalse(target) => {
                    depth = depth.saturating_sub(1);
                    if let Some(&tb) = block_index.get(&(target as usize)) {
                        let _ = writeln!(out, "{indent}if (!_s{depth}) _j = {tb};");
                    }
                }
                Instr::JumpIfNone(target) => {
                    let top = depth.saturating_sub(1);
                    if let Some(&tb) = block_index.get(&(target as usize)) {
                        let none_sym = ctx.use_rt("NONE");
                        let _ = writeln!(
                            out,
                            "{indent}if (_s{top} === {none_sym}) {{ _j = {tb}; }} else {{ _s{top} = _s{top}.$some; }}"
                        );
                    }
                    if let Some(flag) = slot_prim.get_mut(top) {
                        *flag = false;
                    }
                }
                Instr::Return => {
                    if is_action || depth == 0 {
                        let _ = writeln!(out, "{indent}return;");
                    } else {
                        let top = depth.saturating_sub(1);
                        let _ = writeln!(out, "{indent}return _s{top};");
                    }
                    depth = 0;
                }
                Instr::EndRegion => {
                    let top = depth.saturating_sub(1);
                    let _ = writeln!(out, "{indent}return _s{top};");
                    depth = 0;
                }
                Instr::SetLocal(slot) => {
                    depth = depth.saturating_sub(1);
                    let _ = writeln!(out, "{indent}_l{slot} = _s{depth};");
                }
                Instr::Local(slot) => {
                    let _ = writeln!(out, "{indent}_s{depth} = _l{slot};");
                    if slot_prim.len() <= depth {
                        slot_prim.resize(depth.saturating_add(1), false);
                    }
                    if let Some(flag) = slot_prim.get_mut(depth) {
                        *flag = false;
                    }
                    depth = depth.saturating_add(1);
                }
                Instr::StoreSlot(id) => {
                    depth = depth.saturating_sub(1);
                    let idx = id.index();
                    let _ = writeln!(out, "{indent}tx.write(slots[{idx}], _s{depth});");
                }
                Instr::StoreOwn(pos) => {
                    depth = depth.saturating_sub(1);
                    let _ = writeln!(out, "{indent}tx.write(own[{pos}], _s{depth});");
                }
                Instr::Go { route, replace } => {
                    let r = route.index();
                    let _ = writeln!(out, "{indent}tx.defer(() => presentRoute({r}, {replace}));");
                }
                Instr::Back => {
                    let _ = writeln!(out, "{indent}tx.defer(() => popRoute());");
                }
                Instr::Dismiss => {
                    depth = depth.saturating_sub(1);
                    let _ = writeln!(
                        out,
                        "{indent}{{ const _r = _s{depth}; tx.defer(() => dismissExperience(_r)); }}"
                    );
                }
                Instr::Exit => {
                    let _ = writeln!(out, "{indent}tx.defer(() => exitExperience());");
                }
                Instr::Answer => {
                    depth = depth.saturating_sub(1);
                    let _ = writeln!(
                        out,
                        "{indent}{{ const _a = _s{depth}; tx.defer(() => answerRecord(_a)); }}"
                    );
                }
                Instr::Send(ext) => {
                    depth = depth.saturating_sub(1);
                    let row = tables.externs.get(ext.index());
                    let name = row
                        .and_then(|r| tables.string(r.name))
                        .unwrap_or("");
                    let lit = ctx.string_lit(name);
                    let lib_lit = match row.map(|r| r.by) {
                        Some(AnsweredBy::Library(s)) => tables
                            .string(s)
                            .map(|lib| ctx.string_lit(lib))
                            .unwrap_or_else(|| "null".to_owned()),
                        _ => "null".to_owned(),
                    };
                    let side_lit = match row.map(|r| r.place) {
                        Some(Place::Client) => "\"client\"",
                        _ => "\"server\"",
                    };
                    let _ = writeln!(
                        out,
                        "{indent}{{ const _args = _s{depth}; tx.defer(() => host.onSend?.({lit}, _args, {{ library: {lib_lit}, side: {side_lit} }})); }}"
                    );
                }
                Instr::Haptic { has_intensity } => {
                    const HAPTIC_PRESET_RE: &str =
                        "/^(selection|light|medium|heavy|soft|rigid|success|warning|error|nudge|buzz)$/";
                    if has_intensity {
                        depth = depth.saturating_sub(2);
                        let preset_slot = depth;
                        let intensity_slot = depth.saturating_add(1);
                        let _ = writeln!(
                            out,
                            "{indent}{{ const _hp = String(_s{preset_slot}), _hi = Number(_s{intensity_slot}); if ({HAPTIC_PRESET_RE}.test(_hp) && Number.isFinite(_hi) && _hi > 0) tx.defer(() => host.onHaptic?.({{ kind: \"preset\", preset: _hp, intensity: Math.min(1, _hi) }})); }}"
                        );
                    } else {
                        depth = depth.saturating_sub(1);
                        let preset_slot = depth;
                        let _ = writeln!(
                            out,
                            "{indent}{{ const _hp = String(_s{preset_slot}); if ({HAPTIC_PRESET_RE}.test(_hp)) tx.defer(() => host.onHaptic?.({{ kind: \"preset\", preset: _hp, intensity: 1 }})); }}"
                        );
                    }
                }
                Instr::SendInto { ext, mutation } => {
                    depth = depth.saturating_sub(1);
                    let row = tables.externs.get(ext.index());
                    let name = row
                        .and_then(|r| tables.string(r.name))
                        .unwrap_or("");
                    let lit = ctx.string_lit(name);
                    let lib_lit = match row.map(|r| r.by) {
                        Some(AnsweredBy::Library(s)) => tables
                            .string(s)
                            .map(|lib| ctx.string_lit(lib))
                            .unwrap_or_else(|| "null".to_owned()),
                        _ => "null".to_owned(),
                    };
                    let side_lit = match row.map(|r| r.place) {
                        Some(Place::Client) => "\"client\"",
                        _ => "\"server\"",
                    };
                    let m = mutation.index();
                    let _ = writeln!(
                        out,
                        "{indent}{{ const _args = _s{depth}; tx.defer(() => muts[{m}].send({lit}, _args, {{ library: {lib_lit}, side: {side_lit} }})); }}"
                    );
                }
                Instr::ClearMutation(mutation) => {
                    let m = mutation.index();
                    let _ = writeln!(out, "{indent}tx.defer(() => muts[{m}].clear());");
                }
                Instr::Refresh(read) => {
                    let r = read.index();
                    let _ = writeln!(out, "{indent}tx.defer(() => reads[{r}].refresh());");
                }
                Instr::CallProp(pos) => {
                    depth = depth.saturating_sub(1);
                    let _ = writeln!(
                        out,
                        "{indent}{{ const _args = _s{depth}; tx.defer(() => props[{pos}]?.(...(Array.isArray(_args) ? _args : [_args]))); }}"
                    );
                }
                Instr::Fire { object, trigger } => {
                    let obj = object.0;
                    let trig = tables.string(trigger).unwrap_or("");
                    let lit = ctx.string_lit(trig);
                    let _ = writeln!(out, "{indent}tx.defer(() => fireTrigger({obj}, {lit}));");
                }
                other => {
                    emit_stack_slot_instr(tables, other, scope, &mut depth, &mut slot_prim, indent, &mut out, ctx);
                }
            }
            pc = pc.saturating_add(1);
        }

        if multi_block && b_idx > 0 {
            out.push_str("  }\n");
        }
    }

    if !is_action && !out.trim_end().ends_with("return _s0;") && !out.contains("return ") {
        out.push_str("  return _s0;\n");
    }

    out
}

/// Computes deterministic entry stack depths and peak stack slot usage across `body[lo..hi]`.
fn compute_entry_and_peak_depths(body: &[Instr], lo: usize, hi: usize) -> (BTreeMap<usize, usize>, usize) {
    let mut depths: BTreeMap<usize, usize> = BTreeMap::new();
    depths.insert(lo, 0);
    let mut peak: usize = 0;
    let mut pc = lo;
    while pc < hi {
        let Some(&instr) = body.get(pc) else {
            break;
        };
        let cur = depths.get(&pc).copied().unwrap_or(0);
        peak = peak.max(cur);
        match instr {
            Instr::Map { len, .. } | Instr::Filter { len, .. } => {
                let after = pc.saturating_add(1).saturating_add(len as usize);
                if after < hi {
                    depths.entry(after).or_insert(cur);
                }
                pc = after;
                continue;
            }
            Instr::Jump(target) => {
                let t = target as usize;
                if t >= lo && t < hi {
                    depths.entry(t).or_insert(cur);
                }
            }
            Instr::JumpIfFalse(target) => {
                let after = cur.saturating_sub(1);
                let t = target as usize;
                if t >= lo && t < hi {
                    depths.entry(t).or_insert(after);
                }
                let next = pc.saturating_add(1);
                if next < hi {
                    depths.entry(next).or_insert(after);
                }
            }
            Instr::JumpIfNone(target) => {
                let t = target as usize;
                if t >= lo && t < hi {
                    depths.entry(t).or_insert(cur.saturating_sub(1));
                }
                let next = pc.saturating_add(1);
                if next < hi {
                    depths.entry(next).or_insert(cur);
                }
            }
            Instr::Return | Instr::EndRegion => {}
            other => {
                let (pops, pushes) = other.stack_effect().unwrap_or((0, 0));
                let next_depth = cur.saturating_sub(pops as usize).saturating_add(pushes as usize);
                peak = peak.max(next_depth);
                let next = pc.saturating_add(1);
                if next < hi {
                    depths.entry(next).or_insert(next_depth);
                }
            }
        }
        pc = pc.saturating_add(1);
    }
    (depths, peak)
}

#[allow(clippy::too_many_arguments)]
fn emit_stack_slot_instr(
    tables: &Tables,
    instr: Instr,
    scope: BodyScope,
    depth: &mut usize,
    slot_prim: &mut Vec<bool>,
    indent: &str,
    out: &mut String,
    ctx: &mut EmitCtx,
) {
    let (pops, pushes) = instr.stack_effect().unwrap_or((0, 0));
    let pops = pops as usize;
    let base = depth.saturating_sub(pops);
    let mut temp_stack: Vec<ExprVal> = (0..pops)
        .map(|i| {
            let slot_idx = base.saturating_add(i);
            ExprVal {
                code: format!("_s{slot_idx}"),
                is_prim: slot_prim.get(slot_idx).copied().unwrap_or(false),
            }
        })
        .collect();

    if apply_pure_instr(tables, instr, scope, &mut temp_stack, ctx).is_some() {
        if pushes == 1 {
            if let Some(expr) = temp_stack.pop() {
                let _ = writeln!(out, "{indent}_s{base} = {};", expr.code);
                if slot_prim.len() <= base {
                    slot_prim.resize(base.saturating_add(1), false);
                }
                if let Some(flag) = slot_prim.get_mut(base) {
                    *flag = expr.is_prim;
                }
            }
        }
    }
    *depth = base.saturating_add(pushes as usize);
}

fn apply_pure_instr(
    tables: &Tables,
    instr: Instr,
    scope: BodyScope,
    stack: &mut Vec<ExprVal>,
    ctx: &mut EmitCtx,
) -> Option<()> {
    let is_action = scope.is_action();
    match instr {
        Instr::Number(n) => stack.push(ExprVal::prim(js_number(n))),
        Instr::Bool(b) => stack.push(ExprVal::prim(if b { "true".to_owned() } else { "false".to_owned() })),
        Instr::Text(id) => {
            let s = tables.string(id).unwrap_or("");
            stack.push(ExprVal::prim(ctx.string_lit(s)));
        }
        Instr::None => stack.push(ExprVal::dyn_val(ctx.use_rt("NONE").to_owned())),
        Instr::Duration(ms) | Instr::Moment(ms) => stack.push(ExprVal::prim(ms.to_string())),
        Instr::Const(id) => {
            if let Some(val) = tables.data.get(id.index()) {
                let code = emit_value(val, ctx);
                stack.push(ExprVal { code, is_prim: value_is_prim(val) });
            } else {
                stack.push(ExprVal::dyn_val("undefined".to_owned()));
            }
        }
        Instr::Some => {
            let v = stack.pop()?;
            let sym = ctx.use_rt("some");
            stack.push(ExprVal::dyn_val(format!("{sym}({})", v.code)));
        }
        Instr::Record(n) | Instr::List(n) => {
            let count = usize::from(n);
            let start = stack.len().checked_sub(count)?;
            let items: Vec<String> = stack.drain(start..).map(|v| v.code).collect();
            stack.push(ExprVal::dyn_val(format!("[{}]", items.join(", "))));
        }
        Instr::Slot(id) => {
            let i = id.index();
            if is_action {
                stack.push(ExprVal::dyn_val(format!("tx.peek(slots[{i}])")));
            } else {
                stack.push(ExprVal::dyn_val(format!("slots[{i}]()")));
            }
        }
        Instr::Derive(id) => {
            let i = id.index();
            stack.push(ExprVal::dyn_val(format!("derives[{i}]()")));
        }
        Instr::Mutation(id) => stack.push(ExprVal::dyn_val(format!("muts[{}].val()", id.index()))),
        Instr::MutationPending(id) => stack.push(ExprVal::prim(format!("muts[{}].pending()", id.index()))),
        Instr::MutationFailed(id) => stack.push(ExprVal::prim(format!("muts[{}].failed()", id.index()))),
        Instr::MutationFailure { mutation, .. } => {
            stack.push(ExprVal::dyn_val(format!("muts[{}].failure()", mutation.index())));
        }
        Instr::ReadValue(id) => stack.push(ExprVal::dyn_val(format!("reads[{}].val()", id.index()))),
        Instr::ReadPending(id) => stack.push(ExprVal::prim(format!("reads[{}].pending()", id.index()))),
        Instr::ReadFailed(id) => stack.push(ExprVal::prim(format!("reads[{}].failed()", id.index()))),
        Instr::ReadFailure { read, .. } => stack.push(ExprVal::dyn_val(format!("reads[{}].failure()", read.index()))),
        Instr::ReadCurrent(id) => stack.push(ExprVal::dyn_val(format!("reads[{}].current()", id.index()))),
        Instr::Param(pos) => stack.push(ExprVal::dyn_val(format!("params[{pos}]"))),
        Instr::Own(pos) => {
            if is_action {
                stack.push(ExprVal::dyn_val(format!("tx.peek(own[{pos}])")));
            } else {
                stack.push(ExprVal::dyn_val(format!("own[{pos}]()")));
            }
        }
        Instr::Prop(pos) => stack.push(ExprVal::dyn_val(format!("props[{pos}]()"))),
        Instr::Field(pos) => {
            let rec = stack.pop()?;
            stack.push(ExprVal::dyn_val(format!("({})[{pos}]", rec.code)));
        }
        Instr::Item => {
            let idx = stack.pop()?;
            let list = stack.pop()?;
            let sym = ctx.use_rt("itemAt");
            stack.push(ExprVal::dyn_val(format!("{sym}({}, {})", list.code, idx.code)));
        }
        Instr::Valid(ty) => {
            let val = stack.pop()?;
            let sym = ctx.use_rt("valid");
            stack.push(ExprVal::prim(format!("{sym}(SHAPE_RULES[{}] ?? [], {})", ty.index(), val.code)));
        }
        Instr::Problem(field) => {
            let val = stack.pop()?;
            let sym = ctx.use_rt("problem");
            stack.push(ExprVal::dyn_val(format!("{sym}(FIELD_RULES[{}], {})", field.index(), val.code)));
        }
        Instr::Add => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            let sym = ctx.use_rt("add");
            stack.push(ExprVal::prim(format!("{sym}({}, {})", a.code, b.code)));
        }
        Instr::Subtract => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            let sym = ctx.use_rt("sub");
            stack.push(ExprVal::prim(format!("{sym}({}, {})", a.code, b.code)));
        }
        Instr::Multiply => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            let sym = ctx.use_rt("mul");
            stack.push(ExprVal::prim(format!("{sym}({}, {})", a.code, b.code)));
        }
        Instr::Divide => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            let sym = ctx.use_rt("div");
            stack.push(ExprVal::prim(format!("{sym}({}, {})", a.code, b.code)));
        }
        Instr::Remainder => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            let sym = ctx.use_rt("rem");
            stack.push(ExprVal::prim(format!("{sym}({}, {})", a.code, b.code)));
        }
        Instr::Negate => {
            let a = stack.pop()?;
            let sym = ctx.use_rt("neg");
            stack.push(ExprVal::prim(format!("{sym}({})", a.code)));
        }
        Instr::Equal => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            if a.is_prim || b.is_prim {
                stack.push(ExprVal::prim(format!("({} === {})", a.code, b.code)));
            } else {
                let sym = ctx.use_rt("eq");
                stack.push(ExprVal::prim(format!("{sym}({}, {})", a.code, b.code)));
            }
        }
        Instr::NotEqual => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            if a.is_prim || b.is_prim {
                stack.push(ExprVal::prim(format!("({} !== {})", a.code, b.code)));
            } else {
                let sym = ctx.use_rt("eq");
                stack.push(ExprVal::prim(format!("(!{sym}({}, {}))", a.code, b.code)));
            }
        }
        Instr::Less => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            stack.push(ExprVal::prim(format!("({} < {})", a.code, b.code)));
        }
        Instr::LessOrEqual => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            stack.push(ExprVal::prim(format!("({} <= {})", a.code, b.code)));
        }
        Instr::Greater => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            stack.push(ExprVal::prim(format!("({} > {})", a.code, b.code)));
        }
        Instr::GreaterOrEqual => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            stack.push(ExprVal::prim(format!("({} >= {})", a.code, b.code)));
        }
        Instr::Not => {
            let a = stack.pop()?;
            stack.push(ExprVal::prim(format!("(!{})", a.code)));
        }
        Instr::Concat => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            stack.push(ExprVal::prim(format!("(String({}) + String({}))", a.code, b.code)));
        }
        Instr::Unwrap => {
            let a = stack.pop()?;
            let sym = ctx.use_rt("unwrap");
            stack.push(ExprVal::dyn_val(format!("{sym}({})", a.code)));
        }
        Instr::Call(num) => {
            let val = match Builtin::from_number(num) {
                Some(Builtin::ParseDigits) => {
                    let width = stack.pop()?;
                    let text = stack.pop()?;
                    let sym = ctx.use_rt("parseDigits");
                    ExprVal::dyn_val(format!("{sym}({}, {})", text.code, width.code))
                }
                Some(Builtin::Length) => {
                    let arg = stack.pop()?;
                    ExprVal::prim(format!("({}).length", arg.code))
                }
                Some(Builtin::Abs) => {
                    let arg = stack.pop()?;
                    ExprVal::prim(format!("Math.abs({})", arg.code))
                }
                Some(Builtin::NumberText) => {
                    let arg = stack.pop()?;
                    let sym = ctx.use_rt("numText");
                    ExprVal::prim(format!("{sym}({})", arg.code))
                }
                Some(Builtin::ParseInt) => {
                    let arg = stack.pop()?;
                    let sym = ctx.use_rt("parseInt");
                    ExprVal::dyn_val(format!("{sym}({})", arg.code))
                }
                Some(Builtin::ParseNumber) => {
                    let arg = stack.pop()?;
                    let sym = ctx.use_rt("parseNumber");
                    ExprVal::dyn_val(format!("{sym}({})", arg.code))
                }
                Some(Builtin::Append) => {
                    let val = stack.pop()?;
                    let list = stack.pop()?;
                    let sym = ctx.use_rt("appendChecked");
                    ExprVal::dyn_val(format!("{sym}({}, {}, {})", list.code, val.code, ctx.max_value_size()))
                }
                None => {
                    let _ = stack.pop()?;
                    ExprVal::dyn_val("undefined".to_owned())
                }
            };
            stack.push(val);
        }
        Instr::Router(op) => match op {
            RouterOp::New => {
                let sym = ctx.use_rt("routerNew");
                stack.push(ExprVal::dyn_val(format!("{sym}()")));
            }
            RouterOp::Path { route, count } => {
                let n = usize::from(count);
                let start = stack.len().checked_sub(n)?;
                let params: Vec<String> = stack.drain(start..).map(|v| v.code).collect();
                let sym = ctx.use_rt("routerPath");
                stack.push(ExprVal::dyn_val(format!("{sym}({}, [{}])", route.index(), params.join(", "))));
            }
            RouterOp::Push => {
                let place = stack.pop()?;
                let nav = stack.pop()?;
                let sym = ctx.use_rt("routerPush");
                stack.push(ExprVal::dyn_val(format!("{sym}({}, {})", nav.code, place.code)));
            }
            RouterOp::Back => {
                let nav = stack.pop()?;
                let sym = ctx.use_rt("routerBack");
                stack.push(ExprVal::dyn_val(format!("{sym}({})", nav.code)));
            }
            RouterOp::Empty => {
                let nav = stack.pop()?;
                let sym = ctx.use_rt("routerEmpty");
                stack.push(ExprVal::dyn_val(format!("{sym}({})", nav.code)));
            }
            RouterOp::Replace => {
                let place = stack.pop()?;
                let nav = stack.pop()?;
                let sym = ctx.use_rt("routerReplace");
                stack.push(ExprVal::dyn_val(format!("{sym}({}, {})", nav.code, place.code)));
            }
            RouterOp::Go => {
                let place = stack.pop()?;
                let nav = stack.pop()?;
                let sym = ctx.use_rt("routerGo");
                stack.push(ExprVal::dyn_val(format!("{sym}({}, {})", nav.code, place.code)));
            }
            RouterOp::Open => {
                let place = stack.pop()?;
                let nav = stack.pop()?;
                let sym = ctx.use_rt("routerOpen");
                stack.push(ExprVal::dyn_val(format!("{sym}({}, {}, STACK_ROUTES)", nav.code, place.code)));
            }
            RouterOp::Top => {
                let nav = stack.pop()?;
                let sym = ctx.use_rt("routerTop");
                stack.push(ExprVal::dyn_val(format!("{sym}({})", nav.code)));
            }
            RouterOp::Depth => {
                let nav = stack.pop()?;
                let sym = ctx.use_rt("routerDepth");
                stack.push(ExprVal::prim(format!("{sym}({})", nav.code)));
            }
            RouterOp::EntryId => {
                let entry = stack.pop()?;
                let sym = ctx.use_rt("routerEntryId");
                stack.push(ExprVal::prim(format!("{sym}({})", entry.code)));
            }
            RouterOp::EntryRoute => {
                let entry = stack.pop()?;
                let sym = ctx.use_rt("routerEntryRoute");
                stack.push(ExprVal::prim(format!("{sym}({}, ROUTE_NAMES)", entry.code)));
            }
            RouterOp::EntryParam(idx) => {
                let entry = stack.pop()?;
                let sym = ctx.use_rt("routerEntryParam");
                stack.push(ExprVal::dyn_val(format!("{sym}({}, {idx})", entry.code)));
            }
            RouterOp::EntryPresented => {
                let entry = stack.pop()?;
                let peek = if is_action { "true" } else { "false" };
                stack.push(ExprVal::prim(format!("isEntryPresented({}, {peek})", entry.code)));
            }
            RouterOp::Query(key_id) => {
                let entry = stack.pop()?;
                let key = tables.string(key_id).unwrap_or("");
                let sym = ctx.use_rt("routerQuery");
                let key_lit = ctx.string_lit(key);
                stack.push(ExprVal::dyn_val(format!("{sym}({}, {key_lit})", entry.code)));
            }
        },
        Instr::Now => {
            if is_action {
                stack.push(ExprVal::prim("tx.now".to_owned()));
            } else {
                stack.push(ExprVal::prim("now()".to_owned()));
            }
        }
        Instr::AppOpen => stack.push(ExprVal::prim("hereSig()".to_owned())),
        Instr::Clear => stack.push(ExprVal::prim("clearSig()".to_owned())),
        Instr::Resource(id) => stack.push(ExprVal::dyn_val(format!("resources[{}]()", id.index()))),
        Instr::ResourceState { resource, .. } => {
            stack.push(ExprVal::prim(format!("resourceStates[{}]()", resource.index())));
        }
        Instr::Fact(id) => stack.push(ExprVal::dyn_val(format!("facts[{}]()", id.index()))),
        Instr::Since => {
            let m = stack.pop()?;
            let now_expr = if is_action { "tx.now" } else { "now()" };
            let sym = ctx.use_rt("sub");
            stack.push(ExprVal::prim(format!("{sym}({now_expr}, {})", m.code)));
        }
        Instr::SinceFact(fact_ref) => {
            let key = match fact_ref {
                FactRef::AppOpen => "\"here\"".to_owned(),
                FactRef::Clear => "\"clear\"".to_owned(),
                FactRef::Host(id) => format!("\"host:{}\"", id.index()),
                FactRef::Derive(id) => format!("\"derive:{}\"", id.index()),
            };
            stack.push(ExprVal::dyn_val(format!("sinceFact({key})")));
        }
        Instr::Env(field) => stack.push(ExprVal::prim(emit_env_field(field))),
        _ => return None,
    }
    Some(())
}

fn emit_env_field(field: EnvField) -> String {
    match field {
        EnvField::Dark => "env.dark()".to_owned(),
        EnvField::TextSize => "env.textSize()".to_owned(),
        EnvField::InsetTop => "env.insetTop()".to_owned(),
        EnvField::InsetRight => "env.insetRight()".to_owned(),
        EnvField::InsetBottom => "env.insetBottom()".to_owned(),
        EnvField::InsetLeft => "env.insetLeft()".to_owned(),
        EnvField::Width => "env.width()".to_owned(),
        EnvField::Height => "env.height()".to_owned(),
        EnvField::StyleSize(style) => format!("env.styleSize[{}]()", style.index()),
        EnvField::StyleWeight(style) => format!("env.styleWeight[{}]()", style.index()),
        EnvField::PlatformControls => "env.platformControls()".to_owned(),
        EnvField::Locale => "env.locale()".to_owned(),
        EnvField::Platform => "env.platform()".to_owned(),
        EnvField::KeyboardInsetHeight => "(env.keyboardInsetHeight ? env.keyboardInsetHeight() : 0)".to_owned(),
        EnvField::BottomInset => "Math.max(env.insetBottom(), env.keyboardInsetHeight ? env.keyboardInsetHeight() : 0)".to_owned(),
    }
}

/// Emits compact JS `FIELD_RULES` and `SHAPE_RULES` lookup tables compiled from
/// `Tables::rules` and `Tables::types`.
pub fn emit_rules_tables(tables: &Tables) -> String {
    let mut out = String::new();
    out.push_str("const FIELD_RULES = {\n");
    let mut by_field: BTreeMap<usize, Vec<RuleKind>> = BTreeMap::new();
    for rule in &tables.rules {
        by_field.entry(rule.field.index()).or_default().push(rule.kind);
    }
    for (field_idx, rules) in &by_field {
        let mut parts: Vec<String> = Vec::new();
        for kind in rules {
            match kind {
                RuleKind::Required => parts.push("required: true".to_owned()),
                RuleKind::Format(fmt) => {
                    let word = match fmt {
                        Format::Email => "email",
                        Format::Url => "url",
                        Format::Tel => "tel",
                    };
                    parts.push(format!("format: \"{word}\""));
                }
                RuleKind::Least(n) => parts.push(format!("min: {}", js_number(*n))),
                RuleKind::Most(n) => parts.push(format!("max: {}", js_number(*n))),
            }
        }
        let _ = writeln!(out, "  {field_idx}: {{ {} }},", parts.join(", "));
    }
    out.push_str("};\n");

    out.push_str("const SHAPE_RULES = {};\n");
    for (ty_idx, ty) in tables.types.iter().enumerate() {
        let TypeKind::Shape { fields, .. } = ty else {
            continue;
        };
        let mut has_any = false;
        let mut entries: Vec<String> = Vec::new();
        for fid in fields.iter() {
            let f_idx = fid.index();
            let Some(frow) = tables.fields.get(f_idx) else {
                continue;
            };
            let has_rule = by_field.contains_key(&f_idx);
            let nested = nested_shape(tables, frow.ty);
            if has_rule || nested.is_some() {
                has_any = true;
            }
            let mut fparts: Vec<String> = Vec::new();
            if has_rule {
                fparts.push(format!("rules: FIELD_RULES[{f_idx}]"));
            }
            if let Some((kind, inner_ty)) = nested {
                fparts.push(format!("nested: \"{kind}\""));
                fparts.push(format!("get shape() {{ return SHAPE_RULES[{}]; }}", inner_ty.index()));
            }
            entries.push(format!("{{ {} }}", fparts.join(", ")));
        }
        if has_any {
            let _ = writeln!(out, "SHAPE_RULES[{ty_idx}] = [{}];", entries.join(", "));
        }
    }
    out
}

fn nested_shape(tables: &Tables, ty: TypeId) -> Option<(&'static str, TypeId)> {
    match tables.type_kind(ty)? {
        TypeKind::Shape { .. } => Some(("one", ty)),
        TypeKind::Optional(inner) if matches!(tables.type_kind(*inner), Some(TypeKind::Shape { .. })) => {
            Some(("optional", *inner))
        }
        TypeKind::List(inner) if matches!(tables.type_kind(*inner), Some(TypeKind::Shape { .. })) => {
            Some(("list", *inner))
        }
        _ => None,
    }
}
