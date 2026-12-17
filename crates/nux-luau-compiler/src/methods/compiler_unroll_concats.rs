use alloc::vec::Vec;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary_Op;

use crate::records::compiler::Compiler;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[allow(non_snake_case)]
    pub fn unroll_concats(&self, args: &mut Vec<ExprId>) {
        while let Some(&back) = args.last() {
            let Some(AstExprKind::Binary(be)) = self.arena.expr(back).map(|n| n.kind) else {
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
