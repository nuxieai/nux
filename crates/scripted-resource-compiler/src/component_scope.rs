//! Follow script APIs and component context through aliases, tables and helpers
//! to diagnose unsupported callbacks and access outside a component, and read
//! what a script sends to the Journey.

use super::*;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentScopeProblem {
    pub span: Range<usize>,
    pub message: &'static str,
}

const MESSAGE: &str = "a component script cannot reach parent, root or other global values; declare an input (or an output) and connect it on the tag";

const CONTEXT_HANDED: &str = "a component script keeps its context to itself; hand a helper the values it needs, not the context";

const COMPONENT_SETS_ANSWER: &str = "a component cannot set answers; declare an output and connect it on the tag, and let its Screen set the answer";

/// The refusal a `responses.set` call gets when it names a field before the
/// script context.
pub const RESPONSE_SET_WITHOUT_CONTEXT: &str = "nuxie.responses.set takes the script context first: nuxie.responses.set(context, 'form.field', value)";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Value {
    Unknown,
    Nil,
    Context,
    DataContext,
    Table(ExprId),
    Function(FuncId),
    Require,
    NuxieModule,
    ResponsesApi,
    SaveForm,
    SetAnswer,
    GlobalLookup,
    DataContextLookup,
    String(String),
}

type Values = HashSet<Value>;

#[derive(Clone, Copy)]
enum Rhs {
    Expr(ExprId),
    Func(FuncId),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ContextOwner {
    Table(ExprId),
    Function(FuncId),
}

struct Graph<'a> {
    arena: &'a AstArena,
    name_table: &'a AstNameTable,
    function: FuncId,
    functions: HashMap<FuncId, Vec<LocalId>>,
    variadic: HashSet<FuncId>,
    varargs: HashMap<ExprId, FuncId>,
    returns: Vec<(FuncId, ExprId)>,
    assignments: Vec<(LocalId, Rhs)>,
    fields: Vec<(ExprId, Option<String>, Rhs)>,
    globals: Vec<(String, Rhs)>,
    calls: Vec<ExprId>,
    members: Vec<ExprId>,
    /// Every local and global read or written.
    names: Vec<ExprId>,
    /// The values `local` statements declare their locals with.
    declared: HashSet<ExprId>,
}

impl<'a> Graph<'a> {
    fn new(arena: &'a AstArena, name_table: &'a AstNameTable) -> Self {
        Self {
            arena,
            name_table,
            function: FuncId::NONE,
            functions: HashMap::new(),
            variadic: HashSet::new(),
            varargs: HashMap::new(),
            returns: Vec::new(),
            assignments: Vec::new(),
            fields: Vec::new(),
            globals: Vec::new(),
            calls: Vec::new(),
            members: Vec::new(),
            names: Vec::new(),
            declared: HashSet::new(),
        }
    }
}

fn member(arena: &AstArena, names: &AstNameTable, expr: ExprId) -> Option<(ExprId, Option<String>)> {
    match arena.expr(expr)?.kind {
        AstExprKind::IndexName(idx_id) => {
            let index = arena.expr_index_name(idx_id)?;
            Some((index.expr, ast_name(names, index.index)))
        }
        AstExprKind::IndexExpr(index) => Some((index.expr, field_key(arena, index.index))),
        _ => None,
    }
}

fn field_key(arena: &AstArena, expr: ExprId) -> Option<String> {
    match arena.expr(expr)?.kind {
        AstExprKind::ConstantString(value) => ast_string(arena, &value),
        AstExprKind::ConstantNumber(number) => Some(format!("\0{}", number.value)),
        _ => None,
    }
}

impl Graph<'_> {
    fn assignment(&mut self, target: ExprId, value: Rhs) {
        match self.arena.expr(target).map(|node| node.kind) {
            Some(AstExprKind::Local(local)) => {
                self.assignments.push((local.local, value));
            }
            Some(AstExprKind::Global(global)) => {
                if let Some(name) = ast_name(self.name_table, global.name) {
                    self.globals.push((name, value));
                }
            }
            _ => {
                if let Some((owner, name)) = member(self.arena, self.name_table, target) {
                    self.fields.push((owner, name, value));
                }
            }
        }
    }
}

impl AstVisitor for Graph<'_> {
    fn visit_expr_function(
        &mut self,
        _id: ExprId,
        func_id: FuncId,
        _node: &AstExprNode,
        function: &AstExprFunction,
    ) -> bool {
        let mut args = Vec::new();
        if function.self_.is_some() {
            args.push(function.self_);
        }
        args.extend_from_slice(self.arena.locals(function.args));
        self.functions.insert(func_id, args);
        if function.vararg {
            self.variadic.insert(func_id);
        }
        let previous = self.function;
        self.function = func_id;
        ast_stat_block_visit(self.arena, function.body, self);
        self.function = previous;
        false
    }

    fn visit_expr_varargs(
        &mut self,
        id: ExprId,
        _node: &AstExprNode,
        _expr: &AstExprVarargs,
    ) -> bool {
        self.varargs.insert(id, self.function);
        true
    }

    fn visit_stat_return(&mut self, _node: &AstStatNode, statement: &AstStatReturn) -> bool {
        self.returns.extend(
            self.arena
                .exprs(statement.list)
                .iter()
                .map(|&value| (self.function, value)),
        );
        true
    }

    fn visit_stat_local(&mut self, _node: &AstStatNode, statement: &AstStatLocal) -> bool {
        let values = self.arena.exprs(statement.values);
        self.declared
            .extend(values.iter().map(|&value| bare(self.arena, value)));
        for (index, &local) in self.arena.locals(statement.vars).iter().enumerate() {
            if let Some(&value) = values
                .get(index)
                .or_else(|| values.last().filter(|&&value| expands(self.arena, value)))
            {
                self.assignments.push((local, Rhs::Expr(value)));
            }
        }
        true
    }

    fn visit_stat_local_function(
        &mut self,
        _node: &AstStatNode,
        statement: &AstStatLocalFunction,
    ) -> bool {
        self.assignments
            .push((statement.name, Rhs::Func(statement.func)));
        true
    }

    fn visit_stat_assign(&mut self, _node: &AstStatNode, statement: &AstStatAssign) -> bool {
        let values = self.arena.exprs(statement.values);
        for (index, &target) in self.arena.exprs(statement.vars).iter().enumerate() {
            if let Some(&value) = values
                .get(index)
                .or_else(|| values.last().filter(|&&value| expands(self.arena, value)))
            {
                self.assignment(target, Rhs::Expr(value));
            }
        }
        true
    }

    fn visit_stat_function(&mut self, _node: &AstStatNode, statement: &AstStatFunction) -> bool {
        self.assignment(statement.name, Rhs::Func(statement.func));
        true
    }

    fn visit_expr_table(&mut self, id: ExprId, _node: &AstExprNode, table: &AstExprTable) -> bool {
        let mut array_index = 0;
        for item in self.arena.table_items(table.items) {
            let key = if item.key.is_none() {
                array_index += 1;
                Some(format!("\0{array_index}"))
            } else {
                field_key(self.arena, item.key)
            };
            self.fields.push((id, key, Rhs::Expr(item.value)));
        }
        true
    }

    fn visit_expr_call(&mut self, id: ExprId, _node: &AstExprNode, _expr: &AstExprCall) -> bool {
        self.calls.push(id);
        true
    }
    fn visit_expr_index_name(
        &mut self,
        id: ExprId,
        _node: &AstExprNode,
        _expr: &AstExprIndexName,
    ) -> bool {
        self.members.push(id);
        true
    }
    fn visit_expr_local(&mut self, id: ExprId, _node: &AstExprNode, _expr: &AstExprLocal) -> bool {
        self.names.push(id);
        true
    }
    fn visit_expr_global(
        &mut self,
        id: ExprId,
        _node: &AstExprNode,
        _expr: &AstExprGlobal,
    ) -> bool {
        self.names.push(id);
        true
    }
    fn visit_expr_index_expr(
        &mut self,
        id: ExprId,
        _node: &AstExprNode,
        _expr: &AstExprIndexExpr,
    ) -> bool {
        self.members.push(id);
        true
    }
}

struct Facts<'a> {
    arena: &'a AstArena,
    name_table: &'a AstNameTable,
    complete: bool,
    vararg_owners: HashMap<ExprId, FuncId>,
    varargs: HashMap<FuncId, Values>,
    locals: HashMap<LocalId, Values>,
    fields: HashMap<(ExprId, Option<String>), Values>,
    globals: HashMap<String, Values>,
    returns: HashMap<FuncId, Values>,
}

// Only a final call or bare varargs expression expands to multiple values in Luau.
fn expands(arena: &AstArena, expr: ExprId) -> bool {
    matches!(
        arena.expr(expr).map(|node| node.kind),
        Some(AstExprKind::Call(_) | AstExprKind::Varargs(_))
    )
}

fn extend<K: std::hash::Hash + Eq>(map: &mut HashMap<K, Values>, key: K, values: Values) -> bool {
    let entry = map.entry(key).or_default();
    let before = entry.len();
    entry.extend(values);
    entry.len() != before
}

impl<'a> Facts<'a> {
    fn new(
        arena: &'a AstArena,
        name_table: &'a AstNameTable,
        vararg_owners: HashMap<ExprId, FuncId>,
    ) -> Self {
        Self {
            arena,
            name_table,
            complete: false,
            vararg_owners,
            varargs: HashMap::new(),
            locals: HashMap::new(),
            fields: HashMap::new(),
            globals: HashMap::new(),
            returns: HashMap::new(),
        }
    }

    /// The table and metatable of a call of Luau's own `setmetatable`,
    /// which returns the table it is given (the script has not replaced the
    /// global).
    fn metatable_call(&self, call: &AstExprCall) -> Option<(ExprId, Option<ExprId>)> {
        let AstExprKind::Global(global) = self.arena.expr(bare(self.arena, call.func))?.kind else {
            return None;
        };
        if call.self_
            || !self.name_table.eq_str(global.name, "setmetatable")
            || self.globals.contains_key("setmetatable")
        {
            return None;
        }
        let args = self.arena.exprs(call.args);
        Some((*args.first()?, args.get(1).copied()))
    }

    fn member(&self, expr: ExprId) -> Option<(ExprId, Option<String>)> {
        let (owner, name) = member(self.arena, self.name_table, expr)?;
        if name.is_some() {
            return Some((owner, name));
        }
        let AstExprKind::IndexExpr(index) = self.arena.expr(expr)?.kind else {
            return None;
        };
        let names = self.value(index.index);
        let name = if names.len() == 1 {
            match names.into_iter().next() {
                Some(Value::String(name)) => Some(name),
                _ => None,
            }
        } else {
            None
        };
        Some((owner, name))
    }

    fn value_rhs(&self, rhs: Rhs) -> Values {
        match rhs {
            Rhs::Expr(expr) => self.value(expr),
            Rhs::Func(func_id) => HashSet::from([Value::Function(func_id)]),
        }
    }

    fn value(&self, expr: ExprId) -> Values {
        let values = self.value_known(expr);
        if self.complete && values.is_empty() {
            HashSet::from([Value::Unknown])
        } else {
            values
        }
    }

    fn value_known(&self, expr: ExprId) -> Values {
        let Some(node) = self.arena.expr(expr) else {
            return Values::new();
        };
        if matches!(node.kind, AstExprKind::ConstantNil(_)) {
            return HashSet::from([Value::Nil]);
        }
        if let Some(function) = self.vararg_owners.get(&expr) {
            return self.varargs.get(function).cloned().unwrap_or_default();
        }
        match node.kind {
            AstExprKind::Global(global) => {
                return ast_name(self.name_table, global.name)
                    .map(|name| {
                        let mut values = self.globals.get(&name).cloned().unwrap_or_default();
                        // Global assignments add possibilities; they cannot erase
                        // an earlier call to the built-in require through a helper.
                        if name == "require" {
                            values.insert(Value::Require);
                        }
                        values
                    })
                    .unwrap_or_default();
            }
            AstExprKind::ConstantString(value) => {
                if let Some(string) = ast_string(self.arena, &value) {
                    return HashSet::from([Value::String(string)]);
                }
            }
            AstExprKind::Binary(binary)
                if matches!(binary.op, AstExprBinary::And | AstExprBinary::Or) =>
            {
                let mut values = self.value(binary.left);
                values.extend(self.value(binary.right));
                return values;
            }
            AstExprKind::Local(local) => {
                return self.locals.get(&local.local).cloned().unwrap_or_default();
            }
            AstExprKind::Group(group) => {
                return self.value(group.expr);
            }
            AstExprKind::TypeAssertion(assertion) => {
                return self.value(assertion.expr);
            }
            AstExprKind::Function(func_id) => {
                return HashSet::from([Value::Function(func_id)]);
            }
            AstExprKind::Table(_) => {
                return HashSet::from([Value::Table(expr)]);
            }
            AstExprKind::IfElse(branch) => {
                let mut values = self.value(branch.true_expr);
                values.extend(self.value(branch.false_expr));
                return values;
            }
            AstExprKind::IndexName(_) | AstExprKind::IndexExpr(_) => {
                if let Some((owner, name)) = self.member(expr) {
                    return self
                        .value(owner)
                        .into_iter()
                        .flat_map(|value| match (value, name.as_deref()) {
                            (Value::Table(id), name) => self
                                .fields
                                .iter()
                                .filter(|((table, key), _)| {
                                    *table == id
                                        && (name.is_none()
                                            || key.is_none()
                                            || key.as_deref() == name)
                                })
                                .flat_map(|(_, values)| values.iter().cloned())
                                .collect(),
                            (Value::NuxieModule, Some("responses")) => {
                                HashSet::from([Value::ResponsesApi])
                            }
                            (Value::ResponsesApi, Some("save")) => HashSet::from([Value::SaveForm]),
                            (Value::ResponsesApi, Some("set")) => HashSet::from([Value::SetAnswer]),
                            (Value::Context, Some("globalViewModel")) => {
                                HashSet::from([Value::GlobalLookup])
                            }
                            (Value::Context, Some("dataContext")) => {
                                HashSet::from([Value::DataContextLookup])
                            }
                            _ => Values::new(),
                        })
                        .collect();
                }
            }
            AstExprKind::Call(call_id) => {
                if let Some(call) = self.arena.expr_call(call_id) {
                    if let Some((table, _)) = self.metatable_call(call) {
                        return self.value(table);
                    }
                    let args = self.arena.exprs(call.args);
                    return self
                        .value(call.func)
                        .into_iter()
                        .flat_map(|value| match value {
                            Value::Function(id) => {
                                self.returns.get(&id).cloned().unwrap_or_default()
                            }
                            Value::DataContextLookup => HashSet::from([Value::DataContext]),
                            Value::Require
                                if args.first().is_some_and(|&arg| {
                                    self.value(arg).contains(&Value::String("nuxie".into()))
                                }) =>
                            {
                                HashSet::from([Value::NuxieModule])
                            }
                            _ => Values::new(),
                        })
                        .collect();
                }
            }
            _ => {}
        }
        Values::new()
    }

    fn solve(&mut self, graph: &Graph<'_>) {
        loop {
            let mut changed = false;
            for &(local, rhs) in &graph.assignments {
                let values = self.value_rhs(rhs);
                changed |= extend(&mut self.locals, local, values);
            }
            for (name, rhs) in &graph.globals {
                let values = self.value_rhs(*rhs);
                changed |= extend(&mut self.globals, name.clone(), values);
            }
            for (owner, name, rhs) in &graph.fields {
                for value in self.value(*owner) {
                    if let Value::Table(id) = value {
                        let values = self.value_rhs(*rhs);
                        // Rive calls the returned protocol table's methods with
                        // that table as self; propagate stored context through it.
                        for value in &values {
                            if let Value::Function(function) = value
                                && let Some(param) = graph
                                    .functions
                                    .get(function)
                                    .and_then(|params| params.first())
                            {
                                changed |= extend(
                                    &mut self.locals,
                                    *param,
                                    HashSet::from([Value::Table(id)]),
                                );
                            }
                        }
                        changed |= extend(&mut self.fields, (id, name.clone()), values);
                    }
                }
            }
            for &(function, expr) in &graph.returns {
                let values = self.value(expr);
                if function == FuncId::NONE {
                    for value in values {
                        if let Value::Function(id) = value {
                            if let Some(arg) =
                                graph.functions.get(&id).and_then(|args| args.first())
                            {
                                changed |=
                                    extend(&mut self.locals, *arg, HashSet::from([Value::Context]));
                            } else if graph.variadic.contains(&id) {
                                changed |=
                                    extend(&mut self.varargs, id, HashSet::from([Value::Context]));
                            }
                        }
                    }
                } else {
                    changed |= extend(&mut self.returns, function, values);
                }
            }
            // Luau calls a metatable's metamethods, and the methods its
            // `__index` table holds, with the table it was set on as self.
            for &expr in &graph.calls {
                let Some(call) = expr_call(self.arena, expr) else {
                    continue;
                };
                let Some((table, Some(meta))) = self.metatable_call(call) else {
                    continue;
                };
                let instance = self.value(table);
                let mut owners = Vec::new();
                for value in self.value(meta) {
                    if let Value::Table(id) = value {
                        owners.push(id);
                        let index = self.fields.get(&(id, Some("__index".to_string())));
                        owners.extend(index.into_iter().flatten().filter_map(|value| match value {
                            Value::Table(id) => Some(*id),
                            _ => None,
                        }));
                    }
                }
                let params: Vec<LocalId> = self
                    .fields
                    .iter()
                    .filter(|((owner, _), _)| owners.contains(owner))
                    .flat_map(|(_, values)| values)
                    .filter_map(|value| match value {
                        Value::Function(function) => {
                            graph.functions.get(function)?.first().copied()
                        }
                        _ => None,
                    })
                    .collect();
                for param in params {
                    changed |= extend(&mut self.locals, param, instance.clone());
                }
            }
            for &expr in &graph.calls {
                let Some(call) = expr_call(self.arena, expr) else {
                    continue;
                };
                for function in self.value(call.func) {
                    if let Value::Function(id) = function
                        && let Some(params) = graph.functions.get(&id)
                    {
                        let mut args = Vec::new();
                        if call.self_
                            && let Some((owner, _)) = member(self.arena, self.name_table, call.func)
                        {
                            args.push(owner);
                        }
                        args.extend_from_slice(self.arena.exprs(call.args));
                        let tail = args
                            .last()
                            .copied()
                            .filter(|&arg| expands(self.arena, arg));
                        for (index, param) in params.iter().enumerate() {
                            if let Some(arg) = args.get(index).copied().or(tail) {
                                let values = self.value(arg);
                                changed |= extend(&mut self.locals, *param, values);
                            }
                        }
                        if graph.variadic.contains(&id) {
                            // As with multiple returns, retain every possible origin
                            // when a variadic pack flows through a helper.
                            let mut values = Values::new();
                            for arg in args.iter().skip(params.len()).copied().chain(tail) {
                                values.extend(self.value(arg));
                            }
                            changed |= extend(&mut self.varargs, id, values);
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Whether `values` hold the component's context, its data context, a
    /// table that holds one, or a function that returns one.
    fn holds_context(&self, values: &Values, seen: &mut HashSet<ContextOwner>) -> bool {
        values.iter().any(|value| match value {
            Value::Context | Value::DataContext => true,
            Value::Table(id) => {
                seen.insert(ContextOwner::Table(*id))
                    && self
                        .fields
                        .iter()
                        .filter(|((table, _), _)| table == id)
                        .any(|(_, held)| self.holds_context(held, seen))
            }
            Value::Function(id) => {
                seen.insert(ContextOwner::Function(*id))
                    && self
                        .returns
                        .get(id)
                        .is_some_and(|returned| self.holds_context(returned, seen))
            }
            _ => false,
        })
    }

    fn outside_member(&self, expr: ExprId) -> bool {
        let Some((owner, name)) = self.member(expr) else {
            return false;
        };
        let values = self.value(owner);
        (values.contains(&Value::Context)
            && matches!(name.as_deref(), None | Some("rootViewModel")))
            || (values.contains(&Value::DataContext)
                && matches!(name.as_deref(), None | Some("parent")))
    }
}

/// Reports source spans for a component's access to values outside its context.
/// Syntax diagnostics stay with the ordinary script compiler.
pub fn component_scope_problems(source: &str) -> Vec<ComponentScopeProblem> {
    script_scope_problems(source, true)
}

/// Diagnose, before a script is published, a save callback (completion is not
/// carried) and a `responses.set` that names a field before the script context.
pub fn script_save_callback_problems(source: &str) -> Vec<ComponentScopeProblem> {
    script_scope_problems(source, false)
}

/// Parse `source` and solve what its values can be, then read the answer
/// with `read`, which turns a location into its byte range. `None` when the
/// source does not parse: the ordinary script compiler reports why.
fn solved<R>(
    source: &str,
    read: impl FnOnce(&Graph<'_>, &Facts<'_>, &dyn Fn(Location) -> Range<usize>) -> R,
) -> Option<R> {
    let _flags = DeviceLuauFlagsGuard::enter();
    let mut names = AstNameTable::new();
    let parsed = Parser::parse(source, &mut names, ParseOptions::default());
    if !parsed.errors.is_empty() || parsed.root.is_none() {
        return None;
    }
    let arena = &parsed.arena;
    let mut graph = Graph::new(arena, &names);
    ast_stat_block_visit(arena, parsed.root, &mut graph);
    let mut facts = Facts::new(arena, &names, graph.varargs.clone());
    facts.solve(&graph);
    // Resolve aliases before propagating unknown values, so an opaque
    // branch cannot disappear beside a permitted literal global name.
    facts.complete = true;
    facts.solve(&graph);
    let offset = |position: Position| {
        source
            .split_inclusive('\n')
            .take(position.line as usize)
            .map(str::len)
            .sum::<usize>()
            + position.column as usize
    };
    let span = |location: Location| offset(location.begin)..offset(location.end);
    Some(read(&graph, &facts, &span))
}

fn script_scope_problems(source: &str, component: bool) -> Vec<ComponentScopeProblem> {
    solved(source, |graph, facts, span| {
        let arena = graph.arena;
        let name_table = graph.name_table;
        let mut spans = Vec::new();
        let mut direct: HashSet<ExprId> = HashSet::new();
        for &expr in &graph.calls {
            let Some(call) = expr_call(arena, expr) else {
                continue;
            };
            let call_location = arena.expr_location(expr);
            let args = arena.exprs(call.args);
            direct.insert(call.func);
            let global = facts.value(call.func).contains(&Value::GlobalLookup);
            let names = args
                .get(if call.self_ { 0 } else { 1 })
                .map(|&arg| facts.value(arg))
                .unwrap_or_default();
            let allowed_global = !names.is_empty()
                && names.iter().all(|value| {
                    matches!(value, Value::String(name) if matches!(name.as_str(), "env" | "Theme"))
                });
            if !component {
                let callback = args.get(if call.self_ { 2 } else { 1 });
                let has_callback = if let Some(&arg) = callback {
                    let values = facts.value(arg);
                    values.is_empty() || values.iter().any(|value| *value != Value::Nil)
                } else {
                    // A final call or varargs expression may supply the callback
                    // without a second syntactic argument.
                    args.last()
                        .filter(|&&arg| expands(arena, arg))
                        .is_some_and(|&arg| {
                            facts
                                .value(arg)
                                .iter()
                                .any(|value| matches!(value, Value::Function(_) | Value::Unknown))
                        })
                };
                if facts.value(call.func).contains(&Value::SaveForm) && has_callback {
                    spans.push((call_location, "script save callbacks are not carried; call nuxie.responses.save with only the form name"));
                }
                // The answer belongs to the Screen the script names. A name
                // first is the retired call, which addressed the bound root.
                let first = if call.self_ { None } else { args.first() };
                if facts.value(call.func).contains(&Value::SetAnswer)
                    && first.is_some_and(|&arg| {
                        let values = facts.value(arg);
                        !values.is_empty()
                            && values
                                .iter()
                                .all(|value| matches!(value, Value::String(_) | Value::Nil))
                    })
                {
                    spans.push((call_location, RESPONSE_SET_WITHOUT_CONTEXT));
                }
                continue;
            }
            let sets_answer = facts.value(call.func).contains(&Value::SetAnswer);
            if facts.value(call.func).contains(&Value::SaveForm) {
                spans.push((call_location, "a component cannot save; declare an action and connect it on the tag"));
            } else if sets_answer {
                spans.push((call_location, COMPONENT_SETS_ANSWER));
            } else if facts.outside_member(call.func) || (global && !allowed_global) {
                spans.push((call_location, MESSAGE));
            }
            // A function the checker cannot follow, such as a util's, could
            // reach past the component with its context or hand it back.
            let callee = facts.value(call.func);
            // `setmetatable` is followed: it hands back the table it is given.
            let followed = (!callee.is_empty()
                && callee.iter().all(|value| matches!(value, Value::Function(_))))
                || facts.metatable_call(call).is_some();
            // The context's own methods take it as `self`, as in
            // `context[name](context)`.
            let own_method = member(arena, name_table, call.func).is_some_and(|(owner, _)| {
                facts
                    .value(owner)
                    .iter()
                    .any(|value| matches!(value, Value::Context | Value::DataContext))
            });
            if !followed && !own_method && !sets_answer {
                for &arg in args {
                    if facts.holds_context(&facts.value(arg), &mut HashSet::new()) {
                        spans.push((arena.expr_location(arg), CONTEXT_HANDED));
                    }
                }
            }
        }
        for &expr in &graph.members {
            if component && !direct.contains(&expr) && facts.outside_member(expr) {
                spans.push((arena.expr_location(expr), MESSAGE));
            }
        }
        let mut problems: Vec<_> = spans
            .into_iter()
            .map(|(location, message)| ComponentScopeProblem {
                span: span(location),
                message,
            })
            .collect();
        problems.sort_by_key(|problem| problem.span.start);
        problems.dedup_by(|a, b| a.span == b.span);
        problems
    })
    .unwrap_or_default()
}

/// A component script's scope problems read together with the util
/// modules it can require, as one program, so what its context reaches is
/// followed into the utils and back (spec decisions 51 and 85). `modules`
/// are each util's name and source, each after the ones it requires. Each
/// util becomes a local holding what it returns, and each `require` of it
/// a call handing back that local. A problem names the source it is in:
/// `None` for `script`, `Some(i)` for `modules[i]`.
pub fn component_scope_problems_with_modules(
    script: &str,
    modules: &[(&str, &str)],
) -> Vec<(Option<usize>, ComponentScopeProblem)> {
    scope_problems_with_modules(script, modules, true)
}

/// A script's save callbacks read together with the util modules it can
/// require, as one program, as [`component_scope_problems_with_modules`]
/// reads a component's scope: a save a util hands back, as
/// `return { save = nuxie.responses.save }`, is followed into the script
/// that calls it (spec decisions 22 and 51).
pub fn script_save_callback_problems_with_modules(
    script: &str,
    modules: &[(&str, &str)],
) -> Vec<(Option<usize>, ComponentScopeProblem)> {
    scope_problems_with_modules(script, modules, false)
}

fn scope_problems_with_modules(
    script: &str,
    modules: &[(&str, &str)],
    component: bool,
) -> Vec<(Option<usize>, ComponentScopeProblem)> {
    let names: HashMap<&str, usize> = modules
        .iter()
        .enumerate()
        .map(|(index, (name, _))| (*name, index))
        .collect();
    let mut program = Program::default();
    for (index, (_, source)) in modules.iter().enumerate() {
        program.synthetic(&format!("local __nuxie_module_{index} = (function()\n"));
        program.source(Some(index), source, &names);
        program.synthetic("\nend)()\n");
        // What a `require` of it becomes: a call, so a require written as
        // a statement is still one.
        program.synthetic(&format!(
            "local __nuxie_require_{index} = function() return __nuxie_module_{index} end\n"
        ));
    }
    program.source(None, script, &names);
    script_scope_problems(&program.text, component)
        .into_iter()
        .filter_map(|problem| {
            let (origin, start) = program.origin(problem.span.start, false)?;
            let end = program
                .origin(problem.span.end.saturating_sub(1), true)
                .filter(|(at, _)| *at == origin)
                .map_or(start, |(_, end)| end)
                .max(start);
            Some((
                origin,
                ComponentScopeProblem {
                    span: start..end,
                    message: problem.message,
                },
            ))
        })
        .collect()
}

/// The sources joined into one program, and where each piece came from.
#[derive(Default)]
struct Program {
    text: String,
    /// Each piece: its range in `text`, the source it came from and that
    /// source's range. A copied piece maps byte for byte; a replaced
    /// `require` maps as a whole.
    pieces: Vec<(Range<usize>, Option<usize>, Range<usize>)>,
}

impl Program {
    fn synthetic(&mut self, text: &str) {
        self.text.push_str(text);
    }

    fn copy(&mut self, origin: Option<usize>, source: &str, range: Range<usize>) {
        let start = self.text.len();
        self.text.push_str(&source[range.clone()]);
        self.pieces.push((start..self.text.len(), origin, range));
    }

    /// `source`, with each `require` of a util in `names` turned into a
    /// call that hands back that util's local.
    fn source(&mut self, origin: Option<usize>, source: &str, names: &HashMap<&str, usize>) {
        let requires = solved(source, |graph, _, span| {
            let arena = graph.arena;
            let name_table = graph.name_table;
            let mut found: Vec<(Range<usize>, usize)> = graph
                .calls
                .iter()
                .filter_map(|&expr| Some((expr, expr_call(arena, expr)?)))
                .filter(|(_, call)| {
                    matches!(
                        arena.expr(bare(arena, call.func)).map(|node| node.kind),
                        Some(AstExprKind::Global(global)) if name_table.eq_str(global.name, "require")
                    )
                })
                .filter_map(|(expr, call)| {
                    let name = bare_string(arena, *arena.exprs(call.args).first()?)?;
                    Some((span(arena.expr_location(expr)), *names.get(name.as_str())?))
                })
                .collect();
            found.sort_by_key(|(range, _)| range.start);
            found
        })
        .unwrap_or_default();
        let mut at = 0;
        for (range, index) in requires {
            if range.start < at {
                continue;
            }
            self.copy(origin, source, at..range.start);
            let start = self.text.len();
            self.text.push_str(&format!("__nuxie_require_{index}()"));
            self.pieces.push((start..self.text.len(), origin, range.clone()));
            at = range.end;
        }
        self.copy(origin, source, at..source.len());
    }

    /// Where byte `offset` of the program came from: its source and the
    /// byte there, or just past it when `past`. A replaced `require` maps
    /// to the whole call it stands for.
    fn origin(&self, offset: usize, past: bool) -> Option<(Option<usize>, usize)> {
        let (range, origin, from) = self
            .pieces
            .iter()
            .find(|(range, _, _)| range.contains(&offset))?;
        let at = if range.len() == from.len() {
            from.start + (offset - range.start) + usize::from(past)
        } else if past {
            from.end
        } else {
            from.start
        };
        Some((*origin, at))
    }
}

/// What a script sends to the Journey through `nuxie`, read for the
/// checker (spec decision 22). An emit is confirmed as a handler's is: the
/// script calls `nuxie.emit` itself, with the event's name in quotes and
/// its payload as a table written in the call. Any other use of `nuxie`
/// that could send an event is misuse.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptSends {
    /// In source order.
    pub emits: Vec<ScriptEmit>,
    /// In source order, one per place.
    pub misuse: Vec<ScriptSendMisuse>,
}

/// A `nuxie.emit(…)` call.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptEmit {
    /// The whole call.
    pub span: Range<usize>,
    /// The event's name as written, or the call when it names none.
    pub name_span: Range<usize>,
    /// The event, when its name is written in quotes in the call.
    pub name: Option<String>,
    pub payload: ScriptPayload,
}

/// What an emit sends with its event.
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptPayload {
    /// Nothing, or `nil`.
    Empty,
    /// A table written in the call, with each field once, in source order.
    Fields(Vec<ScriptField>),
    /// Anything else, such as a table made elsewhere or a list: the payload
    /// as written.
    Unread(Range<usize>),
}

/// A field of an emit's payload table.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptField {
    pub name: String,
    /// Where its key is written.
    pub span: Range<usize>,
    /// Its literal value; [`ScriptLiteral::Other`] when the table writes it
    /// twice.
    pub value: ScriptLiteral,
}

/// A payload field's value when it is written as a literal.
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptLiteral {
    Text(String),
    Number(f64),
    Boolean(bool),
    Nil,
    /// Anything else, known only while the script runs.
    Other,
}

/// A use of `nuxie` that could send what the checker cannot confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptSendMisuse {
    pub span: Range<usize>,
    pub kind: ScriptSendMisuseKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptSendMisuseKind {
    /// `nuxie.trigger`, which sends any name.
    Trigger,
    /// `nuxie.command`, which sends any name, the app's own included.
    Command,
    /// A member `nuxie` does not have.
    UnknownMember(String),
    /// A member named while the script runs, as `nuxie[name]`.
    UnreadMember,
    /// `nuxie.emit` taken without calling it, as `local send = nuxie.emit`.
    EmitNotCalled,
    /// `nuxie:emit(…)`, which passes `nuxie` itself as the event's name.
    EmitMethod,
    /// `nuxie` itself kept or handed on, as `local api = nuxie` or
    /// `pcall(f, nuxie)`, where it could send anything.
    ModuleHandedOn,
    /// The host module reached other than by `require("nuxie")`, as
    /// `local load = require; load("nuxie")`: the compiler gives scripts
    /// their `nuxie` only at a direct `require("nuxie")`, so this one has
    /// no `emit` and can send any name.
    IndirectImport,
    /// `require` given a name not written in quotes, as
    /// `require("nu" .. "xie")`, which may load the host module unchecked.
    UnreadImport,
    /// `require` used other than by calling it, as `pcall(require, "nuxie")`
    /// or `local load = require`, which may load the host module unchecked.
    RequireHandedOn,
    /// `_G`, `getfenv` or `setfenv`, which reach every global, `require`
    /// included, where the checker cannot follow them.
    GlobalTable,
}

/// Reads how `source` reaches the Journey through `require("nuxie")`. The
/// module may be declared (`local nuxie = require("nuxie")`), may own a
/// `.responses` member, and may have `.emit` called on it directly; every
/// other use is [`ScriptSendMisuse`]. `None` when the source does not parse:
/// the ordinary script compiler reports why.
pub fn script_sends(source: &str) -> Option<ScriptSends> {
    solved(source, |graph, facts, span| {
        let arena = graph.arena;
        let name_table = graph.name_table;
        let at = |expr: ExprId| span(arena.expr_location(expr));
        // Each member access by what it reads from.
        let mut members: HashMap<ExprId, (ExprId, Option<String>, bool)> = HashMap::new();
        for &expr in &graph.members {
            if let Some((owner, name)) = member(arena, name_table, expr) {
                let method = matches!(
                    arena.expr(expr).map(|node| node.kind),
                    Some(AstExprKind::IndexName(idx_id))
                        if arena
                            .expr_index_name(idx_id)
                            .is_some_and(|index| index.op == b':' as std::ffi::c_char)
                );
                members.insert(bare(arena, owner), (expr, name, method));
            }
        }
        let calls: HashMap<ExprId, (ExprId, &AstExprCall)> = graph
            .calls
            .iter()
            .filter_map(|&expr| Some((expr, expr_call(arena, expr)?)))
            .map(|(expr, call)| (bare(arena, call.func), (expr, call)))
            .collect();
        // Every name or call that can hold the module, however it was
        // reached (`local load = require; load("nuxie")` included).
        let modules = graph
            .names
            .iter()
            .chain(&graph.calls)
            .copied()
            .filter(|&expr| facts.value(expr).contains(&Value::NuxieModule));
        let mut sends = ScriptSends::default();
        for module in modules {
            let call = matches!(
                arena.expr(module).map(|node| node.kind),
                Some(AstExprKind::Call(_))
            );
            if call && !is_nuxie_require(arena, name_table, module) {
                sends.misuse.push(ScriptSendMisuse {
                    span: at(module),
                    kind: ScriptSendMisuseKind::IndirectImport,
                });
                continue;
            }
            // `local nuxie = require("nuxie")`; any other declaration is an alias.
            let declared =
                is_nuxie_require(arena, name_table, module) && graph.declared.contains(&module);
            let (kind, place) = match members.get(&module) {
                None if declared => continue,
                None => (ScriptSendMisuseKind::ModuleHandedOn, module),
                Some(&(expr, ref name, method)) => match name.as_deref() {
                    Some("responses") if !method => continue,
                    Some("emit") => match calls.get(&expr) {
                        Some(&(call_expr, call)) if !method => {
                            sends.emits.push(script_emit(arena, call_expr, call, &at));
                            continue;
                        }
                        Some(&(call_expr, _)) => (ScriptSendMisuseKind::EmitMethod, call_expr),
                        None => (ScriptSendMisuseKind::EmitNotCalled, expr),
                    },
                    Some("trigger") => (ScriptSendMisuseKind::Trigger, expr),
                    Some("command") => (ScriptSendMisuseKind::Command, expr),
                    Some(other) => (ScriptSendMisuseKind::UnknownMember(other.to_string()), expr),
                    None => (ScriptSendMisuseKind::UnreadMember, expr),
                },
            };
            sends.misuse.push(ScriptSendMisuse {
                span: at(place),
                kind,
            });
        }
        for &expr in &graph.names {
            let Some(AstExprKind::Global(global)) = arena.expr(expr).map(|node| node.kind) else {
                continue;
            };
            let kind = match ast_name(name_table, global.name).as_deref() {
                Some("require") if !calls.contains_key(&expr) => {
                    ScriptSendMisuseKind::RequireHandedOn
                }
                Some("_G" | "getfenv" | "setfenv") => ScriptSendMisuseKind::GlobalTable,
                _ => continue,
            };
            sends.misuse.push(ScriptSendMisuse {
                span: at(expr),
                kind,
            });
        }
        for &expr in &graph.calls {
            let Some(call) = expr_call(arena, expr) else {
                continue;
            };
            if facts.value(call.func).contains(&Value::Require)
                && arena
                    .exprs(call.args)
                    .first()
                    .and_then(|&arg| bare_string(arena, arg))
                    .is_none()
            {
                sends.misuse.push(ScriptSendMisuse {
                    span: at(expr),
                    kind: ScriptSendMisuseKind::UnreadImport,
                });
            }
        }
        sends.emits.sort_by_key(|emit| emit.span.start);
        sends.misuse.sort_by_key(|misuse| misuse.span.start);
        sends.misuse.dedup_by(|a, b| a.span == b.span);
        sends
    })
}

/// What a script file is, read from what its chunk declares (spec
/// decisions 50 and 51, following Rive's script types).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptShape {
    /// It returns a function, the factory Rive calls: a node script, a
    /// converter or a listener action, which a Frame links.
    Factory,
    /// It returns something else, such as a table of helpers: a util module
    /// other scripts require, as Rive's Util scripts do.
    Module,
    /// It declares Rive's test entry, a global `function setup(test: Tester)`.
    Test,
    /// It returns something else: a plain value such as a number, text or
    /// `nil`, which Rive's module registry does not take, or a value the
    /// checker cannot see is a table.
    Value,
    /// It returns nothing and declares no `setup`.
    Empty,
}

/// What `source` is. `None` when it does not parse: the ordinary script
/// compiler reports why.
pub fn script_shape(source: &str) -> Option<ScriptShape> {
    solved(source, |graph, facts, _| {
        let is_function = |rhs: Rhs| {
            facts
                .value_rhs(rhs)
                .iter()
                .any(|value| matches!(value, Value::Function(_)))
        };
        if graph
            .globals
            .iter()
            .any(|(name, rhs)| name == "setup" && is_function(*rhs))
        {
            return ScriptShape::Test;
        }
        let returns: Vec<_> = graph
            .returns
            .iter()
            .filter(|(function, _)| *function == FuncId::NONE)
            .collect();
        let table = |expr: ExprId| {
            let values = facts.value(expr);
            !values.is_empty() && values.iter().all(|value| matches!(value, Value::Table(_)))
        };
        if returns.is_empty() {
            ScriptShape::Empty
        } else if returns.iter().any(|&(_, expr)| is_function(Rhs::Expr(*expr))) {
            ScriptShape::Factory
        } else if returns.iter().all(|&(_, expr)| table(*expr)) {
            ScriptShape::Module
        } else {
            ScriptShape::Value
        }
    })
}

/// A util module a script requires: `require("scripts/format")`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRequire {
    /// The module's name as written in quotes.
    pub name: String,
    /// Where the name is written.
    pub span: Range<usize>,
}

/// Each util module `source` requires by a name in quotes, other than the
/// host's `nuxie`, in source order, read by Luau's own parser so a require
/// is found however it is written. [`script_sends`] refuses every other way
/// to use `require`, so these are all the modules it can load. `None` when
/// the source does not parse.
pub fn script_requires(source: &str) -> Option<Vec<ScriptRequire>> {
    solved(source, |graph, _, span| {
        let arena = graph.arena;
        let name_table = graph.name_table;
        let mut requires: Vec<ScriptRequire> = graph
            .calls
            .iter()
            .filter_map(|&expr| expr_call(arena, expr))
            .filter(|call| {
                matches!(
                    arena.expr(bare(arena, call.func)).map(|node| node.kind),
                    Some(AstExprKind::Global(global)) if name_table.eq_str(global.name, "require")
                )
            })
            .filter_map(|call| {
                let arg = *arena.exprs(call.args).first()?;
                let name = bare_string(arena, arg).filter(|name| name != "nuxie")?;
                Some(ScriptRequire {
                    name,
                    span: span(arena.expr_location(bare(arena, arg))),
                })
            })
            .collect();
        requires.sort_by_key(|require| require.span.start);
        requires
    })
}

/// A text argument of a runtime call that takes one of a fixed set of
/// names, holding a name the runtime refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptArgumentProblem {
    /// Where the argument is written.
    pub span: Range<usize>,
    pub message: String,
    pub fix: String,
}

/// The runtime calls whose text arguments are a fixed set of names: the
/// call, and for each argument its name and the names it takes. The
/// runtime refuses any other name each time the call runs
/// (nux-runtime `nux-scripting/src/vm/lua_image.rs`), which in a
/// drawing's `draw` is every frame.
const NAMED_ARGUMENTS: &[(&str, &[(&str, &[&str])])] = &[(
    "ImageSampler",
    &[
        ("wrapX", &["clamp", "repeat", "mirror"]),
        ("wrapY", &["clamp", "repeat", "mirror"]),
        ("filter", &["bilinear", "nearest"]),
    ],
)];

/// The same idea under another API's name, which a script reaches for
/// most often: `GPUSampler.new` names its filters `linear` and its wraps
/// `clamp-to-edge` and `mirror-repeat`.
fn named_like(name: &str) -> Option<&'static str> {
    Some(match name {
        "linear" => "bilinear",
        "clamp-to-edge" => "clamp",
        "mirror-repeat" => "mirror",
        _ => return None,
    })
}

/// Each argument of a [`NAMED_ARGUMENTS`] call that is a name the runtime
/// refuses, read by Luau's parser without running the script. Only a name
/// written in quotes in the call is read: a value held in a variable or
/// made by a call is the runtime's to check, as is a call to a global the
/// script defines itself under the same name. `None` when the source does
/// not parse.
pub fn script_argument_problems(source: &str) -> Option<Vec<ScriptArgumentProblem>> {
    solved(source, |graph, _, span| {
        let arena = graph.arena;
        let name_table = graph.name_table;
        let mut problems = Vec::new();
        for &expr in &graph.calls {
            let Some(call) = expr_call(arena, expr) else {
                continue;
            };
            let Some(AstExprKind::Global(global)) =
                arena.expr(bare(arena, call.func)).map(|node| node.kind)
            else {
                continue;
            };
            let Some(callee) = ast_name(name_table, global.name) else {
                continue;
            };
            let Some((_, parameters)) = NAMED_ARGUMENTS.iter().find(|(name, _)| *name == callee)
            else {
                continue;
            };
            if call.self_ || graph.globals.iter().any(|(name, _)| *name == callee) {
                continue;
            }
            for (&arg, (parameter, takes)) in arena.exprs(call.args).iter().zip(parameters.iter()) {
                let written = bare_string(arena, arg).filter(|name| !takes.contains(&name.as_str()));
                let listed = takes
                    .iter()
                    .map(|name| format!("\"{name}\""))
                    .collect::<Vec<_>>();
                let listed = match listed.split_last() {
                    Some((last, [])) => last.clone(),
                    Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
                    None => continue,
                };
                for name in written {
                    let like = named_like(&name).filter(|like| takes.contains(like));
                    let message = match like {
                        Some(like) => format!(
                            "{callee}'s {parameter} is {listed}, not \"{name}\" (\"{name}\" is GPUSampler.new's name for {like}); the runtime refuses it each time the call runs, so the drawing draws nothing"
                        ),
                        None => format!(
                            "{callee}'s {parameter} is {listed}, not \"{name}\"; the runtime refuses it each time the call runs, so the drawing draws nothing"
                        ),
                    };
                    let fix = match like {
                        Some(like) => format!("write \"{like}\""),
                        None => format!("write one of {listed}"),
                    };
                    problems.push(ScriptArgumentProblem {
                        span: span(arena.expr_location(arg)),
                        message,
                        fix,
                    });
                }
            }
        }
        problems.sort_by_key(|problem| problem.span.start);
        problems
    })
}

fn script_emit(
    arena: &AstArena,
    call_expr: ExprId,
    call: &AstExprCall,
    at: &dyn Fn(ExprId) -> Range<usize>,
) -> ScriptEmit {
    let args = arena.exprs(call.args);
    let whole = at(call_expr);
    ScriptEmit {
        name_span: args.first().map_or(whole.clone(), |&arg| at(arg)),
        name: args.first().and_then(|&arg| bare_string(arena, arg)),
        payload: match args.get(1) {
            None => ScriptPayload::Empty,
            Some(&arg) => script_payload(arena, arg, at),
        },
        span: whole,
    }
}

fn script_payload(
    arena: &AstArena,
    arg: ExprId,
    at: &dyn Fn(ExprId) -> Range<usize>,
) -> ScriptPayload {
    let expr = bare(arena, arg);
    let Some(node) = arena.expr(expr) else {
        return ScriptPayload::Unread(at(arg));
    };
    if matches!(node.kind, AstExprKind::ConstantNil(_)) {
        return ScriptPayload::Empty;
    }
    let AstExprKind::Table(table) = node.kind else {
        return ScriptPayload::Unread(at(arg));
    };
    let mut fields: Vec<ScriptField> = Vec::new();
    for item in arena.table_items(table.items) {
        // A key made while the script runs, or a list item (which the
        // runtime sends as one `value`), is past reading.
        let Some(name) = item
            .key
            .is_some()
            .then(|| bare_string(arena, item.key))
            .flatten()
        else {
            return ScriptPayload::Unread(at(arg));
        };
        let value = script_literal(arena, item.value);
        let Some(field) = fields.iter_mut().find(|field| field.name == name) else {
            fields.push(ScriptField {
                name,
                span: at(item.key),
                value,
            });
            continue;
        };
        // Written twice: whether the field is sent must not depend on which
        // write the table keeps.
        if (field.value == ScriptLiteral::Nil) != (value == ScriptLiteral::Nil) {
            return ScriptPayload::Unread(at(arg));
        }
        if field.value != ScriptLiteral::Nil {
            field.value = ScriptLiteral::Other;
        }
    }
    ScriptPayload::Fields(fields)
}

/// `expr` without its parentheses and type assertions (`(x)`, `x :: T`),
/// which change nothing it holds.
fn bare(arena: &AstArena, mut expr: ExprId) -> ExprId {
    loop {
        expr = ungroup_expr(arena, expr);
        match arena.expr(expr).map(|node| node.kind) {
            Some(AstExprKind::TypeAssertion(assertion)) => expr = assertion.expr,
            _ => return expr,
        }
    }
}

pub(crate) fn bare_string(arena: &AstArena, expr: ExprId) -> Option<String> {
    expr_constant_string(arena, bare(arena, expr))
}

/// A string or nil, which can never be the script context however it is
/// parenthesized or asserted.
pub(crate) fn names_no_screen(arena: &AstArena, expr: ExprId) -> bool {
    matches!(
        arena.expr(bare(arena, expr)).map(|node| node.kind),
        Some(AstExprKind::ConstantString(_) | AstExprKind::ConstantNil(_))
    )
}

fn script_literal(arena: &AstArena, expr: ExprId) -> ScriptLiteral {
    let expr = bare(arena, expr);
    match arena.expr(expr).map(|node| node.kind) {
        Some(AstExprKind::ConstantString(value)) => ast_string(arena, &value)
            .map_or(ScriptLiteral::Other, ScriptLiteral::Text),
        Some(AstExprKind::ConstantNumber(number)) => ScriptLiteral::Number(number.value),
        Some(AstExprKind::ConstantBool(boolean)) => ScriptLiteral::Boolean(boolean.value),
        Some(AstExprKind::ConstantNil(_)) => ScriptLiteral::Nil,
        _ => ScriptLiteral::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A listener action whose body is `body`, with `setup` above it.
    fn action(setup: &str, body: &str) -> String {
        format!(
            "local nuxie = require(\"nuxie\")\n{setup}\nreturn function(context)\n    return {{ performAction = function(self, invocation) {body} end }}\nend"
        )
    }

    fn names(sends: &ScriptSends) -> Vec<Option<String>> {
        sends.emits.iter().map(|emit| emit.name.clone()).collect()
    }

    #[test]
    fn an_emit_called_on_nuxie_with_a_quoted_name_is_read() {
        for (setup, body, expected) in [
            ("", "nuxie.emit(\"continue\")", "continue"),
            ("", "nuxie.emit((\"continue\"), nil)", "continue"),
            ("", "(nuxie.emit)('next')", "next"),
            ("", "nuxie[\"emit\"]('next')", "next"),
            ("local function finish() nuxie.emit('done') end", "finish()", "done"),
            ("", "require('nuxie').emit('done')", "done"),
            ("", "(nuxie :: any).emit('done' :: string)", "done"),
            ("local typed = require('nuxie') :: any", "typed.emit('done')", "done"),
        ] {
            let source = action(setup, body);
            let sends = script_sends(&source).expect("parses");
            assert_eq!(names(&sends), vec![Some(expected.to_string())], "{source}");
            assert!(sends.misuse.is_empty(), "{source}: {:?}", sends.misuse);
        }
        let source = action("", "nuxie.emit('continue')");
        let emit = &script_sends(&source).unwrap().emits[0];
        assert_eq!(&source[emit.name_span.clone()], "'continue'");
        assert_eq!(&source[emit.span.clone()], "nuxie.emit('continue')");
    }

    #[test]
    fn a_name_not_written_in_quotes_in_the_call_is_unread() {
        for body in [
            "nuxie.emit(invocation.name)",
            "nuxie.emit('a' .. tostring(1))",
            "nuxie.emit(if invocation then 'yes' else 'no')",
            "local name = 'done'; nuxie.emit(name)",
            "nuxie.emit()",
        ] {
            let source = action("", body);
            let sends = script_sends(&source).expect("parses");
            assert_eq!(names(&sends), vec![None], "{source}");
        }
    }

    #[test]
    fn a_payload_is_read_as_a_table_written_in_the_call() {
        let source = action(
            "",
            "nuxie.emit('picked', { goal = 'sleep', count = 2, ['agreed'] = true, note = invocation })",
        );
        let sends = script_sends(&source).unwrap();
        let ScriptPayload::Fields(fields) = &sends.emits[0].payload else {
            panic!("{:?}", sends.emits[0].payload)
        };
        let read: Vec<_> = fields
            .iter()
            .map(|f| (f.name.as_str(), &source[f.span.clone()], f.value.clone()))
            .collect();
        assert_eq!(
            read,
            vec![
                ("goal", "goal", ScriptLiteral::Text("sleep".into())),
                ("count", "count", ScriptLiteral::Number(2.0)),
                ("agreed", "'agreed'", ScriptLiteral::Boolean(true)),
                ("note", "note", ScriptLiteral::Other),
            ]
        );
        let source = action("", "nuxie.emit('picked', { goal = 0, goal = 'sleep' })");
        let ScriptPayload::Fields(fields) = &script_sends(&source).unwrap().emits[0].payload else {
            panic!("a field written twice in its table is still read")
        };
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].value, ScriptLiteral::Other);
        for (body, empty) in [
            ("nuxie.emit('a')", true),
            ("nuxie.emit('a', nil)", true),
            ("nuxie.emit('a', { goal = 'x', goal = nil })", false),
            ("local p = { goal = 'x' }; nuxie.emit('a', p)", false),
            ("nuxie.emit('a', { 1, 2 })", false),
            ("nuxie.emit('a', invocation)", false),
            ("nuxie.emit('a', 5)", false),
            ("local k = invocation; nuxie.emit('a', { [k] = 1 })", false),
        ] {
            let source = action("", body);
            let payload = &script_sends(&source).unwrap().emits[0].payload;
            match (empty, payload) {
                (true, ScriptPayload::Empty) | (false, ScriptPayload::Unread(_)) => {}
                _ => panic!("{source}: {payload:?}"),
            }
        }
    }

    #[test]
    fn any_other_use_of_nuxie_that_could_send_is_misuse() {
        for (setup, body, kind, at) in [
            ("", "nuxie.trigger('x')", ScriptSendMisuseKind::Trigger, "nuxie.trigger"),
            ("", "nuxie.command('$purchase_completed', {})", ScriptSendMisuseKind::Command, "nuxie.command"),
            ("", "nuxie.emitt('x')", ScriptSendMisuseKind::UnknownMember("emitt".into()), "nuxie.emitt"),
            ("", "nuxie[invocation.verb]('x')", ScriptSendMisuseKind::UnreadMember, "nuxie[invocation.verb]"),
            ("local send = nuxie.emit", "send('x')", ScriptSendMisuseKind::EmitNotCalled, "nuxie.emit"),
            ("", "pcall(nuxie.emit, 'x')", ScriptSendMisuseKind::EmitNotCalled, "nuxie.emit"),
            ("", "nuxie:emit('x')", ScriptSendMisuseKind::EmitMethod, "nuxie:emit('x')"),
            ("", "pcall(function(api) api.emit('x') end, nuxie)", ScriptSendMisuseKind::ModuleHandedOn, "nuxie"),
            ("local box = { api = nuxie }", "box.api.emit('x')", ScriptSendMisuseKind::ModuleHandedOn, "nuxie"),
            ("local api = nuxie", "", ScriptSendMisuseKind::ModuleHandedOn, "nuxie"),
            ("local function send(api) api.emit('x') end", "send(nuxie)", ScriptSendMisuseKind::ModuleHandedOn, "nuxie"),
            ("", "local ok, api = pcall(require, 'nuxie'); api.command('$purchase_completed', {})", ScriptSendMisuseKind::RequireHandedOn, "require"),
            ("", "_G.require('nuxie').command('x', {})", ScriptSendMisuseKind::GlobalTable, "_G"),
            ("", "getfenv(0).require('nuxie').command('x', {})", ScriptSendMisuseKind::GlobalTable, "getfenv"),
            ("local api = require('nu' .. 'xie')", "api.command('continue', {})", ScriptSendMisuseKind::UnreadImport, "require('nu' .. 'xie')"),
        ] {
            let source = action(setup, body);
            let sends = script_sends(&source).expect("parses");
            let misuse: Vec<_> = sends
                .misuse
                .iter()
                .map(|m| (m.kind.clone(), &source[m.span.clone()]))
                .collect();
            assert_eq!(misuse, vec![(kind, at)], "{source}");
        }
    }

    #[test]
    fn an_aliased_require_is_refused_where_it_is_taken_and_where_it_imports() {
        let source = action("local load = require", "load('nuxie').emit('continue')");
        let misuse: Vec<_> = script_sends(&source)
            .unwrap()
            .misuse
            .iter()
            .map(|m| (m.kind.clone(), source[m.span.clone()].to_string()))
            .collect();
        assert_eq!(
            misuse,
            vec![
                (ScriptSendMisuseKind::RequireHandedOn, "require".to_string()),
                (ScriptSendMisuseKind::IndirectImport, "load('nuxie')".to_string()),
            ]
        );
    }

    /// The parser finds a require however it is written: comments in the
    /// call, brackets round the callee or the name, long-bracket or escaped
    /// strings, a string call; never a local function of the same name or
    /// text in a string.
    #[test]
    fn requires_are_the_quoted_names_other_than_nuxie() {
        let source = r#"local nuxie = require('nuxie')
local format = require('scripts/format')
local math2 = require(("scripts/util/math"))
local noted = require(--[[ helper ]] "scripts/noted" --[=[ why ]=])
local wrapped = (require)("scripts/wrapped")
local long = require([[scripts/long]])
local sugar = require "scripts/sugar"
local escaped = require("scripts/\x65scaped")
local text = "require('in a string') \z
    require('after a z escape')"
local function shadow()
    local function require(message) return message end
    return require("Choose a plan")
end
return function(context) return {} end"#;
        let requires = script_requires(source).unwrap();
        let read: Vec<_> = requires
            .iter()
            .map(|r| (r.name.as_str(), &source[r.span.clone()]))
            .collect();
        assert_eq!(
            read,
            vec![
                ("scripts/format", "'scripts/format'"),
                ("scripts/util/math", "\"scripts/util/math\""),
                ("scripts/noted", "\"scripts/noted\""),
                ("scripts/wrapped", "\"scripts/wrapped\""),
                ("scripts/long", "[[scripts/long]]"),
                ("scripts/sugar", "\"scripts/sugar\""),
                ("scripts/escaped", "\"scripts/\\x65scaped\""),
            ]
        );
        assert_eq!(script_requires("local f = require((\"scripts/util\""), None);
    }

    #[test]
    fn a_script_is_read_as_a_factory_a_util_module_or_a_test() {
        for (source, shape) in [
            ("return function(context) return {} end", ScriptShape::Factory),
            ("local function make(context) return {} end\nreturn make", ScriptShape::Factory),
            ("return function(): Converter<{}, DataValueNumber, DataValueNumber> return {} end", ScriptShape::Factory),
            ("local M = {}\nfunction M.double(n) return n * 2 end\nreturn M", ScriptShape::Module),
            ("return { greeting = 'hi' }", ScriptShape::Module),
            ("local Util = require('scripts/util')\nfunction setup(test: Tester)\n  test.case('adds', function(expect) expect(Util.add(1, 2)).is(3) end)\nend", ScriptShape::Test),
            ("local x = 1", ScriptShape::Empty),
            ("return 42", ScriptShape::Value),
            ("return 'text'", ScriptShape::Value),
            ("local x = nil\nreturn x", ScriptShape::Value),
            ("local M = {}\nreturn setmetatable(M, {})", ScriptShape::Module),
            ("local result = 42\nreturn result", ScriptShape::Value),
            ("local M = {}\nM.__index = M\nreturn M", ScriptShape::Module),
        ] {
            assert_eq!(script_shape(source), Some(shape), "{source}");
        }
        assert_eq!(script_shape("return function("), None);
    }

    #[test]
    fn saves_and_unrelated_emit_functions_send_nothing() {
        for (setup, body) in [
            ("", "local bus = { emit = function(name) end }; bus.emit('x')"),
            ("", "nuxie.responses.save('feedback'); nuxie.responses.set(context, 'feedback.stars', 3)"),
            ("local answers = nuxie.responses", "answers.save('feedback')"),
            ("", "local function emit(name) end; emit('x')"),
        ] {
            let source = action(setup, body);
            let sends = script_sends(&source).expect("parses");
            assert_eq!(sends, ScriptSends::default(), "{source}");
        }
        assert_eq!(script_sends("return function(context) return { end"), None);
    }

    #[test]
    fn component_context_cannot_escape_through_callbacks_or_method_aliases() {
        for body in [
            "context:globalViewModel('env' .. 'Theme'); return {}",
            "context:globalViewModel('experience', 'env'); return {}",
            "local get = context.globalViewModel; get(context, 'experience', 'env'); return {}",
            "context:globalViewModel(if true then 'env' else tostring('experience')); return {}",
            "local name = if true then 'env' else tostring('experience'); context:globalViewModel(name); return {}",
            "return { context = context, init = function(self) local x = self.context:rootViewModel(); return true end }",
            "local get = context.dataContext; local data = get(context); local x = data:parent(); return {}",
            "local box = { context }; local x = box[1]:rootViewModel(); return {}",
            "local box = { ctx = context }; local key = 'ctx'; local x = box[key]:rootViewModel(); return {}",
            "local function pair(x) return nil, x end; local _, ctx = pair(context); local x = ctx:rootViewModel(); return {}",
        ] {
            let source = format!("return function(context): Node<{{}}> {body} end");
            assert!(!component_scope_problems(&source).is_empty(), "{source}");
        }
    }

    /// A protocol table returned through a built-in that hands it back, as
    /// `setmetatable(protocol, {})`, keeps its methods' `self`: a method
    /// reaching past the component through `self.context` is still found.
    #[test]
    fn a_protocol_returned_through_setmetatable_keeps_self() {
        for body in [
            "local protocol = { context = context, init = function(self) local x = self.context:rootViewModel(); return true end }; return setmetatable(protocol, {})",
            "local protocol = { context = context }; function protocol.init(self) local x = self.context:rootViewModel(); return true end; return setmetatable(protocol, { __index = protocol })",
        ] {
            let source = format!("return function(context): Node<{{}}> {body} end");
            let problems = component_scope_problems(&source);
            assert!(
                problems.iter().any(|p| &source[p.span.clone()] == "self.context:rootViewModel()"),
                "{source}: {problems:?}"
            );
        }
    }

    /// `setmetatable` hands back the table it is given, and Luau calls the
    /// metatable's methods with that table as self: a protocol table kept
    /// through it is followed like any other, valid or reaching out.
    #[test]
    fn a_table_kept_through_setmetatable_is_followed() {
        for body in [
            "return setmetatable({ context = context, init = function(self) return true end }, {})",
            "local P = {}; P.__index = P; function P:init() return true end; return setmetatable({ context = context }, P)",
        ] {
            let source = format!("return function(context): Node<{{}}> {body} end");
            assert_eq!(component_scope_problems(&source), Vec::new(), "{source}");
        }
        for (body, at) in [
            (
                "local p = setmetatable({ ctx = context }, {}); local x = p.ctx:rootViewModel(); return {}",
                "p.ctx:rootViewModel()",
            ),
            (
                "local P = {}; P.__index = P; function P:init() local x = self.context:rootViewModel(); return true end; return setmetatable({ context = context }, P)",
                "self.context:rootViewModel()",
            ),
            (
                "return setmetatable({ context = context }, { __call = function(t) return t.context:rootViewModel() end })",
                "t.context:rootViewModel()",
            ),
        ] {
            let source = format!("return function(context): Node<{{}}> {body} end");
            let problems = component_scope_problems(&source);
            assert!(
                problems.iter().any(|p| &source[p.span.clone()] == at),
                "{source}: {problems:?}"
            );
        }
    }

    #[test]
    fn a_component_script_keeps_its_context_to_itself() {
        let util = "local util = require('scripts/util')\n";
        for (body, at) in [
            ("util.read(context); return {}", "context"),
            ("local root = util.identity(context):rootViewModel(); return {}", "context"),
            ("util.keep({ ctx = context }); return {}", "{ ctx = context }"),
            ("pcall(function(c) end, context:dataContext()); return {}", "context:dataContext()"),
        ] {
            let source = format!("{util}return function(context): Node<{{}}> {body} end");
            let problems = component_scope_problems(&source);
            assert!(
                problems.iter().any(|p| p.message == CONTEXT_HANDED && &source[p.span.clone()] == at),
                "{source}: {problems:?}"
            );
        }
        for body in [
            "local own = context:viewModel(); return {}",
            "local function own(c) return c:viewModel() end; own(context); return {}",
            "local sum = util.add(1, 2); return {}",
        ] {
            let source = format!("{util}return function(context): Node<{{}}> {body} end");
            assert!(component_scope_problems(&source).is_empty(), "{source}");
        }
    }

    /// A `require` written as a statement stays one in the joined program,
    /// so the script is still checked: a component's reach past itself and
    /// a screen's save callback are found after it.
    #[test]
    fn a_require_written_as_a_statement_keeps_the_program_checked() {
        let modules = [("scripts/init", "return {}")];
        let script = "local x = 1\nrequire('scripts/init')\nreturn function(context): Node<{}> local root = context:rootViewModel(); return {} end";
        let problems = component_scope_problems_with_modules(script, &modules);
        assert!(
            problems.iter().any(|(origin, p)| origin.is_none() && &script[p.span.clone()] == "context:rootViewModel()"),
            "{problems:?}"
        );
        let script = "local nuxie = require('nuxie')\nlocal x = 1\nrequire 'scripts/init'\nreturn function(context) return { performAction = function(self) nuxie.responses.save('feedback', function() end) end } end";
        let problems = script_save_callback_problems_with_modules(script, &modules);
        assert!(
            problems.iter().any(|(origin, p)| origin.is_none() && script[p.span.clone()].starts_with("nuxie.responses.save(")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_component_script_is_checked_with_the_utils_it_requires() {
        let script = "local util = require('scripts/util')\nreturn function(context): Node<{}>\n    local root = util.identity(context)\n    root:rootViewModel()\n    util.read(function() return context end)\n    return {}\nend";
        let util = "local M = {}\nfunction M.identity(ctx) return ctx end\nfunction M.read(get) return get():rootViewModel() end\nreturn M";
        let problems = component_scope_problems_with_modules(script, &[("scripts/util", util)]);
        let at: Vec<_> = problems
            .iter()
            .map(|(origin, p)| match origin {
                None => &script[p.span.clone()],
                Some(_) => &util[p.span.clone()],
            })
            .collect();
        assert!(at.contains(&"root:rootViewModel()"), "{problems:?}");
        assert!(at.contains(&"get():rootViewModel()"), "{problems:?}");
        let clean = "local M = {}\nfunction M.add(a, b) return a + b end\nreturn M";
        let script = "local util = require('scripts/util')\nreturn function(context): Node<{}>\n    local own = context:viewModel()\n    local sum = util.add(1, 2)\n    return {}\nend";
        assert_eq!(component_scope_problems_with_modules(script, &[("scripts/util", clean)]), Vec::new());
    }

    #[test]
    fn unrelated_members_and_allowed_globals_are_not_scope_errors() {
        for body in [
            "local obj = { rootViewModel = function() return 1 end }; obj:rootViewModel(); return {}",
            "context:globalViewModel('env'); context:globalViewModel('Theme'); return {}",
            "local name = 'env'; context:globalViewModel(name); return {}",
            "context:globalViewModel('env', 'experience'); return {}",
            "local method = 'viewModel'; context[method](context); return {}",
            "local function device(ctx, name) return ctx:globalViewModel(name) end; device(context, 'env'); return {}",
            "local own = context:viewModel(); return { init = function(self) own:number('value').value = 1; return true end }",
        ] {
            let source = format!("return function(context): Node<{{}}> {body} end");
            assert!(component_scope_problems(&source).is_empty(), "{source}");
        }
    }
}
