use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::{AstExprBinary, AstExprBinary_Op};
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::rtti;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::functions::get_global_state::get_global_state;
use crate::records::builtin::Builtin;
use crate::records::variable::Variable;

pub fn get_builtin(
    node: *mut AstExpr,
    globals: &DenseHashMap<AstName, Global>,
    variables: &DenseHashMap<*mut AstLocal, Variable>,
) -> Builtin {
    if node.is_null() {
        return Builtin::default();
    }
    let ast_node = node as *mut AstNode;

    if let Some(expr) = unsafe { rtti::ast_node_as::<AstExprLocal>(ast_node).as_ref() } {
        if let Some(v) = variables.find(&expr.local) {
            if !v.written && !v.init.is_null() {
                return get_builtin(v.init, globals, variables);
            }
        }
        return Builtin::default();
    }

    if let Some(expr) = unsafe { rtti::ast_node_as::<AstExprIndexName>(ast_node).as_ref() } {
        if let Some(object) =
            unsafe { rtti::ast_node_as::<AstExprLocal>(expr.expr as *mut AstNode).as_ref() }
        {
            if let Some(v) = variables.find(&object.local) {
                if !v.written && !v.init.is_null() {
                    let target_global = unsafe {
                        if let Some(global) =
                            rtti::ast_node_as::<AstExprGlobal>(v.init as *mut AstNode).as_ref()
                        {
                            Some(global)
                        } else if let Some(cond) =
                            rtti::ast_node_as::<AstExprBinary>(v.init as *mut AstNode).as_ref()
                        {
                            if cond.op == AstExprBinary_Op::Or {
                                rtti::ast_node_as::<AstExprGlobal>(cond.left as *mut AstNode)
                                    .as_ref()
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };

                    if let Some(global) = target_global {
                        if get_global_state(globals, global.name) == Global::Default {
                            return Builtin {
                                object: global.name,
                                method: expr.index,
                            };
                        }
                    }
                }
            }
        }

        if let Some(object) =
            unsafe { rtti::ast_node_as::<AstExprGlobal>(expr.expr as *mut AstNode).as_ref() }
        {
            if get_global_state(globals, object.name) == Global::Default {
                return Builtin {
                    object: object.name,
                    method: expr.index,
                };
            }
        }

        return Builtin::default();
    }

    if let Some(expr) = unsafe { rtti::ast_node_as::<AstExprGlobal>(ast_node).as_ref() } {
        if get_global_state(globals, expr.name) == Global::Default {
            return Builtin {
                object: AstName::new(),
                method: expr.name,
            };
        }
    }

    Builtin::default()
}
