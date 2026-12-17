use nux_luau_ast::arena::{AstArena, ExprId, LocalId};
use nux_luau_ast::records::ast_expr::{AstExprKind, AstExprNode};
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::functions::get_builtin::get_builtin;
use crate::functions::get_builtin_function_id::get_builtin_function_id;
use crate::functions::get_global_state::get_global_state;
use crate::records::builtin::Builtin;
use crate::records::compile_options::{lookup_ast_name, ResolvedCompileOptions};
use crate::records::variable::Variable;

#[allow(non_camel_case_types)]
#[derive(Debug)]
pub(crate) struct BuiltinVisitor<'a> {
    pub(crate) arena: &'a AstArena,
    pub(crate) result: &'a mut DenseHashMap<ExprId, i32>,
    pub(crate) builtin_is_disabled: [bool; 256],
    pub(crate) globals: &'a DenseHashMap<AstName, Global>,
    pub(crate) variables: &'a DenseHashMap<LocalId, Variable>,
    pub(crate) options: &'a ResolvedCompileOptions<'a>,
    pub(crate) names: &'a AstNameTable,
}

impl<'a> BuiltinVisitor<'a> {
    pub(crate) fn new(
        arena: &'a AstArena,
        result: &'a mut DenseHashMap<ExprId, i32>,
        globals: &'a DenseHashMap<AstName, Global>,
        variables: &'a DenseHashMap<LocalId, Variable>,
        options: &'a ResolvedCompileOptions<'a>,
        names: &'a AstNameTable,
    ) -> Self {
        let mut builtin_is_disabled = [false; 256];

        for disabled in options.disabled_builtins.iter() {
            if let Some((lib_str, name_str)) = disabled.split_once('.') {
                let library = lookup_ast_name(names, lib_str);
                let name = lookup_ast_name(names, name_str);

                if !library.is_empty()
                    && !name.is_empty()
                    && get_global_state(globals, name) == Global::Default
                {
                    let builtin = Builtin {
                        object: library,
                        method: name,
                    };
                    let bfid = get_builtin_function_id(&builtin, names, options);
                    if let Some(slot) = usize::try_from(bfid)
                        .ok()
                        .and_then(|i| builtin_is_disabled.get_mut(i))
                    {
                        *slot = true;
                    }
                }
            } else {
                let name = lookup_ast_name(names, disabled);
                if !name.is_empty() && get_global_state(globals, name) == Global::Default {
                    let builtin = Builtin {
                        object: AstName::new(),
                        method: name,
                    };
                    let bfid = get_builtin_function_id(&builtin, names, options);
                    if let Some(slot) = usize::try_from(bfid)
                        .ok()
                        .and_then(|i| builtin_is_disabled.get_mut(i))
                    {
                        *slot = true;
                    }
                }
            }
        }

        Self {
            arena,
            result,
            builtin_is_disabled,
            globals,
            variables,
            options,
            names,
        }
    }

    pub(crate) fn visit(&mut self, expr_id: ExprId, call: &AstExprCall) -> bool {
        let builtin = if call.self_ {
            Builtin::default()
        } else {
            get_builtin(self.arena, call.func, self.globals, self.variables)
        };

        if builtin.empty() {
            return true;
        }

        let mut bfid = get_builtin_function_id(&builtin, self.names, self.options);

        if usize::try_from(bfid)
            .ok()
            .and_then(|i| self.builtin_is_disabled.get(i))
            .copied()
            .unwrap_or(false)
        {
            bfid = -1;
        }

        // getBuiltinFunctionId optimistically assumes all select() calls are builtin but actually
        // the second argument must be a vararg.
        if bfid == LuauBuiltinFunction::LBF_SELECT_VARARG as i32 {
            let args = self.arena.exprs(call.args);
            let second_arg_is_vararg = args.len() == 2
                && args.get(1).is_some_and(|&arg1| {
                    matches!(
                        self.arena.expr(arg1).map(|n| n.kind),
                        Some(AstExprKind::Varargs(_))
                    )
                });

            if !second_arg_is_vararg {
                bfid = -1;
            }
        }

        if bfid >= 0 {
            // C++ `result[node] = bfid` overwrites.
            self.result.set(expr_id, bfid);
        }

        true
    }
}

impl nux_luau_ast::records::ast_visitor::AstVisitor for BuiltinVisitor<'_> {
    fn visit_expr_call(&mut self, id: ExprId, _node: &AstExprNode, call: &AstExprCall) -> bool {
        self.visit(id, call)
    }
}
