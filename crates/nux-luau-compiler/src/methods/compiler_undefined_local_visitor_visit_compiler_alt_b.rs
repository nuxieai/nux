use crate::records::undefined_local_visitor::UndefinedLocalVisitor;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl UndefinedLocalVisitor<'_, '_, '_> {
    pub fn visit_ast_expr_function(&mut self, node: *mut AstExprFunction) -> bool {
        unsafe {
            let Some(f) = self.self_.functions.find(&node) else {
                LUAU_ASSERT!(false);
                return false;
            };

            for uv in &f.upvals {
                LUAU_ASSERT!((*(*uv)).function_depth < (*node).function_depth);

                if (*(*uv)).function_depth == (*node).function_depth.saturating_sub(1) {
                    self.check(*uv);
                }
            }
        }
        false
    }
}
