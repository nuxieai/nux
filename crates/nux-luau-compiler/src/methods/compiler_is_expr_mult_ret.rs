use crate::functions::get_builtin_info::get_builtin_info;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn is_expr_mult_ret(&self, node: ExprId) -> bool {
        let Some(expr_node) = self.arena.expr(node) else {
            return false;
        };
        let call_id = match expr_node.kind {
            AstExprKind::Call(call_id) => call_id,
            AstExprKind::Varargs(_) => return true,
            _ => return false,
        };
        let Some(expr) = self.arena.expr_call(call_id) else {
            return false;
        };

        if self.options.optimization_level <= 1 {
            return true;
        }

        if self.is_constant(node) {
            return false;
        }

        if self.options.optimization_level >= 2 {
            if let Some(bfid) = self.builtins.find(&node) {
                if *bfid != LuauBuiltinFunction::LBF_NONE as i32 {
                    return get_builtin_info(*bfid).results != 1;
                }
            }
        }

        let func = self.get_function_expr(expr.func);
        let fi = if func.is_none() {
            None
        } else {
            self.functions.find(&func)
        };

        if fi.is_some_and(|fi| fi.returns_one) {
            return false;
        }

        true
    }
}
