use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_node::AstNode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn should_share_closure(&mut self, func: *mut AstExprFunction) -> bool {
        let f = match self.functions.find(&func) {
            Some(f) => f,
            None => return false,
        };

        let upvals = f.upvals.clone();

        for uv in upvals {
            let ul = match self.variables.find(&uv) {
                Some(ul) => *ul,
                None => return false,
            };

            if ul.written {
                return false;
            }

            let Some(local) = self.local(uv) else {
                return false;
            };

            if local.function_depth != 0 || local.loop_depth != 0 {
                let uf = if !ul.init.is_null() {
                    unsafe {
                        nux_luau_ast::rtti::ast_node_as::<AstExprFunction>(ul.init as *mut AstNode)
                    }
                } else {
                    core::ptr::null_mut()
                };

                if uf.is_null() {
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
