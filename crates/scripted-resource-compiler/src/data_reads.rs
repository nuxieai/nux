//! Read-only Luau view-model use analysis for destructive declaration edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptFieldRead {
    Named,
    Computed,
}

use super::*;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary_Op;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Origin {
    path: Vec<String>,
    property: bool,
    computed: bool,
}
struct Uses<'a> {
    arena: &'a AstArena,
    names: &'a AstNameTable,
    definitions: HashMap<LocalId, Vec<ExprId>>,
    members: Vec<ExprId>,
    calls: Vec<ExprId>,
    escapes: Vec<ExprId>,
}
impl<'a> Uses<'a> {
    fn new(arena: &'a AstArena, names: &'a AstNameTable) -> Self {
        Self {
            arena,
            names,
            definitions: HashMap::new(),
            members: Vec::new(),
            calls: Vec::new(),
            escapes: Vec::new(),
        }
    }
}
impl AstVisitor for Uses<'_> {
    fn visit_stat_local(&mut self, _node: &AstStatNode, statement: &AstStatLocal) -> bool {
        for (&binding, &value) in self
            .arena
            .locals(statement.vars)
            .iter()
            .zip(self.arena.exprs(statement.values))
        {
            self.definitions.entry(binding).or_default().push(value);
        }
        true
    }
    fn visit_stat_assign(&mut self, _node: &AstStatNode, statement: &AstStatAssign) -> bool {
        for (&binding, &value) in self
            .arena
            .exprs(statement.vars)
            .iter()
            .zip(self.arena.exprs(statement.values))
        {
            if let Some(AstExprKind::Local(local)) = self.arena.expr(binding).map(|expr| expr.kind)
            {
                self.definitions.entry(local.local).or_default().push(value);
            } else {
                self.escapes.push(value);
            }
        }
        true
    }
    fn visit_stat_return(&mut self, _node: &AstStatNode, statement: &AstStatReturn) -> bool {
        self.escapes
            .extend_from_slice(self.arena.exprs(statement.list));
        true
    }
    fn visit_expr_table(&mut self, _id: ExprId, _node: &AstExprNode, table: &AstExprTable) -> bool {
        self.escapes.extend(
            self.arena
                .table_items(table.items)
                .iter()
                .map(|item| item.value),
        );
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
    fn visit_expr_index_expr(
        &mut self,
        id: ExprId,
        _node: &AstExprNode,
        _expr: &AstExprIndexExpr,
    ) -> bool {
        self.members.push(id);
        true
    }
    fn visit_expr_call(&mut self, id: ExprId, _node: &AstExprNode, _expr: &AstExprCall) -> bool {
        self.calls.push(id);
        true
    }
}
fn member(arena: &AstArena, names: &AstNameTable, expr: ExprId) -> Option<(ExprId, Option<String>)> {
    match arena.expr(expr)?.kind {
        AstExprKind::IndexName(idx_id) => {
            let index = arena.expr_index_name(idx_id)?;
            Some((index.expr, ast_name(names, index.index)))
        }
        AstExprKind::IndexExpr(index) => {
            Some((index.expr, expr_constant_string(arena, index.index)))
        }
        _ => None,
    }
}
fn root_method(name: &str) -> bool {
    matches!(name, "viewModel" | "rootViewModel")
}
fn field_method(name: &str) -> bool {
    matches!(
        name,
        "getViewModel"
            | "getString"
            | "getNumber"
            | "getBoolean"
            | "getColor"
            | "getEnum"
            | "getTrigger"
            | "getList"
            | "getImage"
            | "getArtboard"
    )
}
impl Uses<'_> {
    fn keys(&self, expr: ExprId, seen: &mut HashSet<ExprId>) -> Option<BTreeSet<String>> {
        if expr.is_none() || !seen.insert(expr) {
            return None;
        }
        let result = (|| {
            match self.arena.expr(expr)?.kind {
                AstExprKind::ConstantString(value) => {
                    ast_string(self.arena, &value).map(|value| BTreeSet::from([value]))
                }
                AstExprKind::Local(local) => {
                    let definitions = self.definitions.get(&local.local)?;
                    let mut keys = BTreeSet::new();
                    for &value in definitions {
                        keys.extend(self.keys(value, seen)?);
                    }
                    Some(keys)
                }
                AstExprKind::Group(group) => self.keys(group.expr, seen),
                AstExprKind::TypeAssertion(assertion) => self.keys(assertion.expr, seen),
                AstExprKind::IfElse(choice) => {
                    let mut keys = self.keys(choice.true_expr, seen)?;
                    keys.extend(self.keys(choice.false_expr, seen)?);
                    Some(keys)
                }
                _ => None,
            }
        })();
        seen.remove(&expr);
        result
    }
    fn accessed(origin: Origin, keys: &Option<BTreeSet<String>>, unwrap: bool) -> BTreeSet<Origin> {
        if origin.computed {
            return BTreeSet::from([origin]);
        }
        match keys {
            Some(keys) => keys
                .iter()
                .map(|key| {
                    let mut origin = origin.clone();
                    if unwrap && origin.property && key == "value" {
                        origin.property = false;
                    } else {
                        origin.path.push(key.clone());
                        origin.property = true;
                    }
                    origin
                })
                .collect(),
            None => BTreeSet::from([Origin {
                computed: true,
                ..origin
            }]),
        }
    }
    fn origins(&self, expr: ExprId, seen: &mut HashSet<ExprId>) -> BTreeSet<Origin> {
        if expr.is_none() || !seen.insert(expr) {
            return BTreeSet::new();
        }
        let mut out = BTreeSet::new();
        if is_nuxie_require(self.arena, self.names, expr) {
            out.insert(Origin {
                path: vec!["nuxie".into()],
                property: false,
                computed: false,
            });
        } else if let Some(node) = self.arena.expr(expr) {
            match node.kind {
                AstExprKind::Local(local) => {
                    if let Some(definitions) = self.definitions.get(&local.local) {
                        for &value in definitions {
                            out.extend(self.origins(value, seen));
                        }
                    }
                }
                AstExprKind::Group(group) => {
                    out.extend(self.origins(group.expr, seen));
                }
                AstExprKind::TypeAssertion(assertion) => {
                    out.extend(self.origins(assertion.expr, seen));
                }
                AstExprKind::Binary(binary) => {
                    if matches!(binary.op, AstExprBinary_Op::And | AstExprBinary_Op::Or) {
                        out.extend(self.origins(binary.left, seen));
                        out.extend(self.origins(binary.right, seen));
                    }
                }
                AstExprKind::IfElse(choice) => {
                    out.extend(self.origins(choice.true_expr, seen));
                    out.extend(self.origins(choice.false_expr, seen));
                }
                AstExprKind::Call(call_id) => {
                    if let Some(call) = self.arena.expr_call(call_id)
                        && let Some((base, Some(method))) =
                            member(self.arena, self.names, call.func)
                    {
                        if root_method(&method) {
                            out.insert(Origin {
                                path: vec![],
                                property: false,
                                computed: false,
                            });
                        } else if field_method(&method) {
                            let keys = self
                                .arena
                                .exprs(call.args)
                                .first()
                                .and_then(|&arg| self.keys(arg, &mut HashSet::new()));
                            for origin in self.origins(base, seen) {
                                out.extend(Self::accessed(origin, &keys, false));
                            }
                        }
                    }
                }
                AstExprKind::IndexName(_) | AstExprKind::IndexExpr(_) => {
                    if let Some((base, key)) = member(self.arena, self.names, expr) {
                        let keys = if let AstExprKind::IndexExpr(index) = node.kind {
                            self.keys(index.index, &mut HashSet::new())
                        } else {
                            key.map(|key| BTreeSet::from([key]))
                        };
                        for origin in self.origins(base, seen) {
                            out.extend(Self::accessed(origin, &keys, true));
                        }
                    }
                }
                _ => {}
            }
        }
        seen.remove(&expr);
        out
    }
    fn response_api_read(&self, target: &[&str]) -> Option<ScriptFieldRead> {
        if target.first() != Some(&"responses") || !(2..=3).contains(&target.len()) {
            return None;
        }
        let methods: &[&str] = if target.len() == 2 {
            &["save"]
        } else {
            &["set", "unset"]
        };
        let table = if target.len() == 2 {
            "responses"
        } else {
            "response"
        };
        let name = target[target.len() - 1];
        let matches_api = |origin: &Origin| {
            methods.iter().any(|method| {
                let api = ["nuxie", table, *method];
                origin.path.len() <= api.len()
                    && origin
                        .path
                        .iter()
                        .zip(api)
                        .all(|(part, expected)| part == expected)
                    && (origin.computed || origin.path.len() == api.len())
            })
        };
        let escapes_api = |expr| {
            self.origins(expr, &mut HashSet::new())
                .iter()
                .any(|origin| {
                    methods.iter().any(|method| {
                        let api = ["nuxie", table, *method];
                        !origin.path.is_empty()
                            && origin.path.len() <= api.len()
                            && origin
                                .path
                                .iter()
                                .zip(api)
                                .all(|(part, expected)| part == expected)
                    })
                })
        };
        let mut computed = self.escapes.iter().any(|&expr| escapes_api(expr));
        for &call_id in &self.calls {
            let Some(call) = expr_call(self.arena, call_id) else {
                continue;
            };
            let args = self.arena.exprs(call.args);
            for origin in self.origins(call.func, &mut HashSet::new()) {
                if !matches_api(&origin) {
                    continue;
                }
                if origin.computed {
                    computed = true;
                    continue;
                }
                match args
                    .first()
                    .and_then(|&arg| self.keys(arg, &mut HashSet::new()))
                {
                    Some(keys) if keys.contains(name) => return Some(ScriptFieldRead::Named),
                    None => computed = true,
                    _ => (),
                }
            }
            computed |= args.iter().any(|&arg| escapes_api(arg));
        }
        computed.then_some(ScriptFieldRead::Computed)
    }
    fn read(&self, target: &[&str]) -> Option<ScriptFieldRead> {
        let mut named = false;
        let mut computed = false;
        let mut examine = |origins: BTreeSet<Origin>, escapes: bool| {
            for mut origin in origins {
                if target.first() == Some(&"responses") {
                    origin.path = response_path(origin.path);
                }
                let shared = origin.path.iter().zip(target).all(|(a, b)| a == b);
                if !shared {
                    continue;
                }
                if origin.computed || escapes {
                    computed = true;
                } else if origin.path.len() >= target.len() {
                    named = true;
                }
            }
        };
        let direct_methods: HashSet<ExprId> = self
            .calls
            .iter()
            .filter_map(|&call_id| expr_call(self.arena, call_id).map(|call| call.func))
            .collect();
        for &expr in &self.members {
            examine(self.origins(expr, &mut HashSet::new()), false);
            if !direct_methods.contains(&expr) {
                if let Some((base, Some(method))) = member(self.arena, self.names, expr) {
                    if field_method(&method) {
                        examine(self.origins(base, &mut HashSet::new()), true);
                    }
                    if root_method(&method) {
                        examine(
                            BTreeSet::from([Origin {
                                path: vec![],
                                property: false,
                                computed: true,
                            }]),
                            true,
                        );
                    }
                }
            }
        }
        for &call_id in &self.calls {
            let Some(call) = expr_call(self.arena, call_id) else {
                continue;
            };
            examine(self.origins(call_id, &mut HashSet::new()), false);
            let known = member(self.arena, self.names, call.func)
                .and_then(|(_, method)| method)
                .is_some_and(|m| root_method(&m) || field_method(&m));
            if !known {
                if let Some((base, _)) = member(self.arena, self.names, call.func) {
                    examine(self.origins(base, &mut HashSet::new()), true);
                }
                for &arg in self.arena.exprs(call.args) {
                    examine(self.origins(arg, &mut HashSet::new()), true);
                }
            }
        }
        for &expr in &self.escapes {
            examine(self.origins(expr, &mut HashSet::new()), true);
        }
        if named {
            Some(ScriptFieldRead::Named)
        } else if computed {
            Some(ScriptFieldRead::Computed)
        } else {
            None
        }
    }
}

// Native response models use flattened names under the Experience model.
// Present these to the edit guard in the same vocabulary as markup paths.
fn response_path(path: Vec<String>) -> Vec<String> {
    if path.first().is_none_or(|part| part != "experience") {
        return path;
    }
    if path.len() == 1 {
        return vec!["responses".into()];
    }
    let Some(form) = path[1].strip_prefix("responses:") else {
        return path;
    };
    let mut result = vec!["responses".into(), form.into()];
    let mut rest = path.into_iter().skip(2);
    if let Some(question) = rest.next() {
        if question == "errors" {
            result.extend(rest);
        } else if let Some(key) = question.strip_prefix("isset:") {
            result.push(key.into());
            result.extend(rest);
        } else if let Some(option) = question.strip_prefix("option:") {
            result.push(option.split(':').next().unwrap_or(option).into());
            result.extend(rest);
        } else {
            result.push(question);
            result.extend(rest);
        }
    }
    result
}

pub fn script_field_read(source: &str, root: &str, field: &str) -> Option<ScriptFieldRead> {
    script_path_read(source, &[root, field])
}

/// Finds an authored path, including a question inside a native response form.
pub fn script_path_read(source: &str, path: &[&str]) -> Option<ScriptFieldRead> {
    let _flags = DeviceLuauFlagsGuard::enter();
    let mut names = AstNameTable::new();
    let parsed = Parser::parse(source, &mut names, ParseOptions::default());
    // Broken source cannot prove that a destructive declaration edit is safe.
    if parsed.errors.iter().next().is_some() || parsed.root.is_none() {
        return Some(ScriptFieldRead::Computed);
    }
    let mut uses = Uses::new(&parsed.arena, &names);
    ast_stat_block_visit(&parsed.arena, parsed.root, &mut uses);
    uses.read(path).or_else(|| uses.response_api_read(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn response_api_uses_follow_aliases_but_ignore_unrelated_strings() {
        let save = r#"local sdk = require("nuxie") local api = sdk.responses local save = api.save local name = "onboarding" save(name)"#;
        assert_eq!(
            script_path_read(save, &["responses", "onboarding"]),
            Some(ScriptFieldRead::Named)
        );
        assert_eq!(script_path_read(save, &["responses", "feedback"]), None);
        assert_eq!(
            script_path_read(save, &["responses", "onboarding", "daily_goal"]),
            None
        );
        for verb in ["set", "unset"] {
            let source = format!(
                r#"local sdk = require("nuxie") local write = sdk.response.{verb} write("daily_goal", 10)"#
            );
            for form in ["onboarding", "feedback"] {
                assert_eq!(
                    script_path_read(&source, &["responses", form, "daily_goal"]),
                    Some(ScriptFieldRead::Named)
                );
                assert_eq!(
                    script_path_read(&source, &["responses", form, "name"]),
                    None
                );
            }
        }
        let dynamic = r#"local sdk = require("nuxie") sdk.responses.save(getForm())"#;
        assert_eq!(
            script_path_read(dynamic, &["responses", "onboarding"]),
            Some(ScriptFieldRead::Computed)
        );
        let escaped = r#"local sdk = require("nuxie") return sdk.responses.save"#;
        assert_eq!(
            script_path_read(escaped, &["responses", "onboarding"]),
            Some(ScriptFieldRead::Computed)
        );
        let unrelated = r#"local note = 'responses.onboarding'; local sdk = {}; sdk.responses.save("onboarding") -- nuxie.response.set("daily_goal", 1)"#;
        assert_eq!(
            script_path_read(unrelated, &["responses", "onboarding"]),
            None
        );
    }
    #[test]
    fn response_question_reads_follow_the_native_form_model_and_aliases() {
        for access in [
            "local value = alias:getNumber(\"daily_goal\").value",
            "local value = alias:getBoolean(\"isset:daily_goal\").value",
            "local value = alias:getViewModel(\"errors\").value:getList(\"daily_goal\").value",
            "local value = alias:getViewModel(\"option:daily_goal:656e\").value:getBoolean(\"picked\").value",
        ] {
            let source = format!(
                "return function(context) local model = context:rootViewModel():getViewModel(\"experience\").value:getViewModel(\"responses:onboarding\").value local alias = model {access} return {{}} end"
            );
            assert_eq!(
                script_path_read(&source, &["responses", "onboarding", "daily_goal"]),
                Some(ScriptFieldRead::Named),
                "{source}"
            );
            assert_eq!(
                script_path_read(&source, &["responses", "onboarding", "other"]),
                None
            );
            assert_eq!(
                script_path_read(&source, &["responses", "feedback", "daily_goal"]),
                None
            );
            assert_eq!(
                script_path_read(&source, &["responses", "onboarding"]),
                Some(ScriptFieldRead::Named)
            );
        }
    }

    #[test]
    fn named_reads_follow_local_aliases_and_ignore_strings_and_comments() {
        let source = r#"return function(context)
            local model = context:rootViewModel():getViewModel("state").value
            local copy = model
            -- model:getString("ignored")
            local label = "state.ignored"
            local field = copy:getString("title")
            return { init = function() print(field.value) end }
        end"#;
        assert_eq!(
            script_field_read(source, "state", "title"),
            Some(ScriptFieldRead::Named)
        );
        assert_eq!(script_field_read(source, "state", "ignored"), None);
        assert_eq!(script_field_read(source, "experience", "title"), None);
    }
    #[test]
    fn computed_names_and_escaped_models_refuse_only_the_affected_model() {
        for use_model in [
            "local field = model[key]",
            "local field = model:getString(key)",
            "inspect(model)",
            "self.model = model",
        ] {
            let source = format!(
                "return function(context) local model = context:viewModel().state.value {use_model} return {{}} end"
            );
            assert_eq!(
                script_field_read(&source, "state", "title"),
                Some(ScriptFieldRead::Computed),
                "{use_model}"
            );
            assert_eq!(
                script_field_read(&source, "experience", "title"),
                None,
                "{use_model}"
            );
        }
    }
    #[test]
    fn an_unrelated_static_field_and_pure_converter_do_not_block() {
        assert_eq!(
            script_field_read(
                "return function(context) local model = context:viewModel().state.value local count = model.count.value return {} end",
                "state",
                "title"
            ),
            None
        );
        assert_eq!(
            script_field_read(
                "return function() return { convert = function(self, value) return value end } end",
                "state",
                "title"
            ),
            None
        );
    }
    #[test]
    fn a_type_assertion_keeps_the_model_read_visible() {
        let source = "return function(context) local model = context:viewModel().state.value local alias = model :: any local value = alias.title.value return {} end";
        assert_eq!(
            script_field_read(source, "state", "title"),
            Some(ScriptFieldRead::Named)
        );
    }
    #[test]
    fn selecting_a_model_with_or_keeps_both_possible_reads_visible() {
        let source = "return function(context) local model = context:viewModel().state.value or context:viewModel().experience.value local value = model.title.value return {} end";
        assert_eq!(
            script_field_read(source, "state", "title"),
            Some(ScriptFieldRead::Named)
        );
        assert_eq!(
            script_field_read(source, "experience", "title"),
            Some(ScriptFieldRead::Named)
        );
    }
    #[test]
    fn a_statically_known_field_name_does_not_block_other_fields() {
        let source = "return function(context) local model = context:viewModel().state.value local key = 'count' local value = model[key].value return {} end";
        assert_eq!(
            script_field_read(source, "state", "count"),
            Some(ScriptFieldRead::Named)
        );
        assert_eq!(script_field_read(source, "state", "title"), None);
    }
    #[test]
    fn a_computed_model_name_stays_unknown_through_later_static_access() {
        let source = "return function(context) local model = context:viewModel()[key].value local value = model.title.value return {} end";
        assert_eq!(
            script_field_read(source, "state", "title"),
            Some(ScriptFieldRead::Computed)
        );
        assert_eq!(
            script_field_read(source, "experience", "title"),
            Some(ScriptFieldRead::Computed)
        );
    }
}
