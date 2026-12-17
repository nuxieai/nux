use nux_luau_ast::arena::{AstArena, ExprId, LocalId};
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary_Op;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::functions::get_global_state::get_global_state;
use crate::records::builtin::Builtin;
use crate::records::variable::Variable;

pub fn get_builtin(
    arena: &AstArena,
    node: ExprId,
    globals: &DenseHashMap<AstName, Global>,
    variables: &DenseHashMap<LocalId, Variable>,
) -> Builtin {
    let Some(expr_node) = arena.expr(node) else {
        return Builtin::default();
    };

    match expr_node.kind {
        AstExprKind::Local(expr) => {
            if let Some(v) = variables.find(&expr.local) {
                if !v.written {
                    if let Some(init_expr) = v.init.as_expr() {
                        return get_builtin(arena, init_expr, globals, variables);
                    }
                }
            }
            Builtin::default()
        }
        AstExprKind::IndexName(idx_id) => {
            let Some(expr) = arena.expr_index_name(idx_id) else {
                return Builtin::default();
            };
            match arena.expr(expr.expr).map(|n| n.kind) {
                Some(AstExprKind::Local(object)) => {
                    if let Some(v) = variables.find(&object.local) {
                        if !v.written {
                            if let Some(init_expr) = v.init.as_expr() {
                                let target_global = match arena.expr(init_expr).map(|n| n.kind) {
                                    Some(AstExprKind::Global(global)) => Some(global),
                                    Some(AstExprKind::Binary(cond))
                                        if cond.op == AstExprBinary_Op::Or =>
                                    {
                                        match arena.expr(cond.left).map(|n| n.kind) {
                                            Some(AstExprKind::Global(global)) => Some(global),
                                            _ => None,
                                        }
                                    }
                                    _ => None,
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
                }
                Some(AstExprKind::Global(object)) => {
                    if get_global_state(globals, object.name) == Global::Default {
                        return Builtin {
                            object: object.name,
                            method: expr.index,
                        };
                    }
                }
                _ => {}
            }
            Builtin::default()
        }
        AstExprKind::Global(expr) => {
            if get_global_state(globals, expr.name) == Global::Default {
                return Builtin {
                    object: AstName::new(),
                    method: expr.name,
                };
            }
            Builtin::default()
        }
        _ => Builtin::default(),
    }
}
