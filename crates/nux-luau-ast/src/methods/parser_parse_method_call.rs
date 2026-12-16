use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_call::AstExprCall;
use crate::records::ast_expr_index_name::AstExprIndexName;
use crate::records::ast_node::AstNode;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::name::Name;
use crate::records::parser::Parser;
use crate::records::position::Position;

impl Parser<'_, '_> {
    pub fn parse_method_call(
        &mut self,
        start: Position,
        mut expr: *mut AstExpr,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let op_position = self.lexer.current().location.begin;
        self.next_lexeme();

        let index: Name = self.parse_index_name("method name", &op_position)?;

        let func = self.alloc(AstExprIndexName::new(
            Location::new(start, index.location.end),
            expr,
            index.name,
            index.location,
            op_position,
            ':' as core::ffi::c_char,
        ));

        let (type_arguments, cst_slot) = if self.lexer.current().r#type == Type('<' as i32)
            && self.lexer.lookahead().r#type == Type('<' as i32)
        {
            self.parse_type_instantiation_expr(self.options.store_cst_data, None)?
        } else {
            (AstArray::default(), None)
        };

        expr = self.parse_function_args(func as *mut AstExpr, true)?;

        if let Some(slot) = cst_slot {
            self.set_cst_expr_call_explicit_types(expr as *mut AstNode, slot);
        }

        if !expr.is_null() && type_arguments.size > 0 {
            let call = unsafe {
                crate::rtti::ast_node_as::<AstExprCall>(
                    expr as *mut crate::records::ast_node::AstNode,
                )
            };
            if !call.is_null() {
                unsafe {
                    (*call).type_arguments = type_arguments;
                }
            }
        }

        Ok(expr)
    }
}
