use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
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
    pub(crate) result: &'a mut DenseHashMap<*mut AstExprCall, i32>,
    pub(crate) builtin_is_disabled: [bool; 256],
    pub(crate) globals: &'a DenseHashMap<AstName, Global>,
    pub(crate) variables: &'a DenseHashMap<*mut AstLocal, Variable>,
    pub(crate) options: &'a ResolvedCompileOptions<'a>,
}

impl<'a> BuiltinVisitor<'a> {
    pub(crate) fn new(
        result: &'a mut DenseHashMap<*mut AstExprCall, i32>,
        globals: &'a DenseHashMap<AstName, Global>,
        variables: &'a DenseHashMap<*mut AstLocal, Variable>,
        options: &'a ResolvedCompileOptions<'a>,
        names: &AstNameTable,
    ) -> Self {
        let mut builtin_is_disabled = [false; 256];

        for disabled in options.disabled_builtins.iter() {
            if let Some((lib_str, name_str)) = disabled.split_once('.') {
                let library = lookup_ast_name(names, lib_str);
                let name = lookup_ast_name(names, name_str);

                if !library.value.is_null()
                    && !name.value.is_null()
                    && get_global_state(globals, name) == Global::Default
                {
                    let builtin = Builtin {
                        object: library,
                        method: name,
                    };
                    let bfid = get_builtin_function_id(&builtin, options);
                    if let Some(slot) = usize::try_from(bfid)
                        .ok()
                        .and_then(|i| builtin_is_disabled.get_mut(i))
                    {
                        *slot = true;
                    }
                }
            } else {
                let name = lookup_ast_name(names, disabled);
                if !name.value.is_null() && get_global_state(globals, name) == Global::Default {
                    let builtin = Builtin {
                        object: AstName::new(),
                        method: name,
                    };
                    let bfid = get_builtin_function_id(&builtin, options);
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
            result,
            builtin_is_disabled,
            globals,
            variables,
            options,
        }
    }

    pub(crate) fn visit(&mut self, node: *mut AstExprCall) -> bool {
        let Some(call) = (unsafe { node.as_ref() }) else {
            return true;
        };

        let builtin = if call.self_ {
            Builtin::default()
        } else {
            get_builtin(call.func, self.globals, self.variables)
        };

        if builtin.empty() {
            return true;
        }

        let mut bfid = get_builtin_function_id(&builtin, self.options);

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
            let args = call.args.as_slice();
            let second_arg_is_vararg = args.len() == 2
                && args.get(1).is_some_and(|&arg1| {
                    nux_luau_ast::rtti::ast_node_is::<AstExprVarargs>(arg1 as *mut AstNode)
                });

            if !second_arg_is_vararg {
                bfid = -1;
            }
        }

        if bfid >= 0 {
            // C++ `result[node] = bfid` overwrites.
            *self.result.get_or_insert(node) = bfid;
        }

        true
    }
}

impl nux_luau_ast::records::ast_visitor::AstVisitor for BuiltinVisitor<'_> {
    fn visit_expr_call(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit(node as *mut AstExprCall)
    }
}
