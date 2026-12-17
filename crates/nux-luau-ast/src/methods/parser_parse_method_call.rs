use crate::arena::{AstSlice, ExprId};
use crate::records::ast_expr::AstExprKind;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    pub fn parse_method_call(
        &mut self,
        start: Position,
        mut expr: ExprId,
    ) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let op_position = self.lexer.current().location.begin;
        self.next_lexeme();

        let index: Name = self.parse_index_name("method name", &op_position)?;

        let func = self.arena.alloc_expr_index_name(
            Location::new(start, index.location.end),
            expr,
            index.name,
            index.location,
            op_position,
            ':' as core::ffi::c_char,
        );

        let (type_arguments, cst_slot) = if self.lexer.current().r#type == Type('<' as i32)
            && self.lexer.lookahead().r#type == Type('<' as i32)
        {
            self.parse_type_instantiation_expr(self.options.store_cst_data, None)?
        } else {
            (AstSlice::EMPTY, None)
        };

        expr = self.parse_function_args(func, true)?;

        if let Some(slot) = cst_slot {
            self.set_cst_expr_call_explicit_types(expr, slot);
        }

        if expr.is_some() && !type_arguments.is_empty() {
            if let Some(AstExprKind::Call(call_id)) = self.arena.expr(expr).map(|node| node.kind) {
                if let Some(call) = self.arena.expr_call_mut(call_id) {
                    call.type_arguments = type_arguments;
                }
            }
        }

        Ok(expr)
    }
}
