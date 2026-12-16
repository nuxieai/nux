use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_type_assertion::AstExprTypeAssertion;
use crate::records::cst_expr_type_assertion::CstExprTypeAssertion;
use crate::records::location::Location;
use crate::records::parser::{ParseAbort, Parser};
use crate::records::position::Position;

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_assertion_expr_tail(
        &mut self,
        start: Position,
        expr: *mut AstExpr,
    ) -> Result<*mut AstExpr, ParseAbort> {
        let op_position = self.lexer.current().location.begin;
        self.next_lexeme();
        let annotation = self.parse_type_bool(false)?;

        let ann_end = unsafe { (*annotation).base.location.end };
        let node = self.alloc(AstExprTypeAssertion::new(
            Location::new(start, ann_end),
            expr,
            annotation,
        ));

        if self.options.store_cst_data {
            let cst_node = self.alloc(CstExprTypeAssertion::new(op_position));
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }

        Ok(node as *mut AstExpr)
    }

    pub fn parse_assertion_expr(&mut self) -> Result<*mut AstExpr, ParseAbort> {
        let start = self.lexer.current().location.begin;
        let expr = self.parse_simple_expr()?;

        if self.lexer.current().r#type == crate::records::lexeme::Type::DoubleColon {
            return self.parse_assertion_expr_tail(start, expr);
        }

        Ok(expr)
    }
}
