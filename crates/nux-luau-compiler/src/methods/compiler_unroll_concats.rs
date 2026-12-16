use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::{AstExprBinary, AstExprBinary_Op};

use crate::records::compiler::Compiler;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[allow(non_snake_case)]
    pub fn unroll_concats(&mut self, args: &mut Vec<*mut AstExpr>) {
        while let Some(&back) = args.last() {
            if back.is_null() {
                break;
            }

            let Some(be) = (unsafe {
                nux_luau_ast::rtti::ast_node_as::<AstExprBinary>(
                    back as *mut nux_luau_ast::records::ast_node::AstNode,
                )
                .as_ref()
            }) else {
                break;
            };

            if be.op != AstExprBinary_Op::Concat {
                break;
            }

            args.pop();
            args.push(be.left);
            args.push(be.right);
        }
    }
}
