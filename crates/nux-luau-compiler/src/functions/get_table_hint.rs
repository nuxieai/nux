use nux_luau_ast::arena::{AstArena, ExprId};
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_name_table::AstNameTable;

pub fn get_table_hint(arena: &AstArena, expr: ExprId, names: &AstNameTable) -> ExprId {
    let Some(node) = arena.expr(expr) else {
        return ExprId::NONE;
    };

    match node.kind {
        AstExprKind::Table(_) => expr,
        AstExprKind::Call(call_id) => {
            if let Some(call_ref) = arena.expr_call(call_id) {
                if !call_ref.self_ {
                    if let [arg0, _] = *arena.exprs(call_ref.args) {
                        if let Some(AstExprKind::Global(func_ref)) =
                            arena.expr(call_ref.func).map(|n| n.kind)
                        {
                            if names.eq_str(func_ref.name, "setmetatable")
                                && matches!(
                                    arena.expr(arg0).map(|n| n.kind),
                                    Some(AstExprKind::Table(_))
                                )
                            {
                                return arg0;
                            }
                        }
                    }
                }
            }
            ExprId::NONE
        }
        _ => ExprId::NONE,
    }
}
