use crate::records::compiler::Compiler;
use crate::records::variable::VarInit;
use nux_luau_ast::arena::FuncId;
use nux_luau_ast::records::ast_expr::AstExprKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn should_share_closure(&self, func: FuncId) -> bool {
        let Some(f) = self.functions.find(&func) else {
            return false;
        };

        for &uv in &f.upvals {
            let Some(&ul) = self.variables.find(&uv) else {
                return false;
            };

            if ul.written {
                return false;
            }

            let Some(local) = self.local(uv) else {
                return false;
            };

            if local.function_depth != 0 || local.loop_depth != 0 {
                let uf = match ul.init {
                    VarInit::Func(id) => id,
                    VarInit::Expr(expr_id) => match self.arena.expr(expr_id).map(|n| n.kind) {
                        Some(AstExprKind::Function(id)) => id,
                        _ => FuncId::NONE,
                    },
                    VarInit::None => FuncId::NONE,
                };

                if uf.is_none() {
                    return false;
                }

                if uf != func && !self.should_share_closure(uf) {
                    return false;
                }
            }
        }

        true
    }
}
