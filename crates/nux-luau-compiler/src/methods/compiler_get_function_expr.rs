use crate::records::compiler::Compiler;
use crate::records::variable::VarInit;
use nux_luau_ast::arena::{ExprId, FuncId};
use nux_luau_ast::records::ast_expr::AstExprKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_function_expr(&self, node: ExprId) -> FuncId {
        let Some(expr_node) = self.arena.expr(node) else {
            return FuncId::NONE;
        };

        match expr_node.kind {
            AstExprKind::Local(expr_local) => {
                let Some(lv) = self.variables.find(&expr_local.local) else {
                    return FuncId::NONE;
                };
                if lv.written {
                    return FuncId::NONE;
                }
                match lv.init {
                    VarInit::None => FuncId::NONE,
                    VarInit::Func(func_id) => func_id,
                    VarInit::Expr(init_expr) => self.get_function_expr(init_expr),
                }
            }
            AstExprKind::IndexName(idx_id) => {
                if let Some(expr_index) = self.arena.expr_index_name(idx_id) {
                    let value = self.try_index_constant_table(expr_index);
                    if value.is_some() {
                        return self.get_function_expr(value);
                    }
                }
                FuncId::NONE
            }
            AstExprKind::Group(expr_group) => self.get_function_expr(expr_group.expr),
            AstExprKind::TypeAssertion(expr_assertion) => {
                self.get_function_expr(expr_assertion.expr)
            }
            AstExprKind::Instantiate(expr_instantiate) => {
                self.get_function_expr(expr_instantiate.expr)
            }
            AstExprKind::Function(func_id) => func_id,
            _ => FuncId::NONE,
        }
    }
}
