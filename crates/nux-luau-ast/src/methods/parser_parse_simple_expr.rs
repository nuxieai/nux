use crate::arena::{AstSlice, ExprId};
use crate::records::ast_name::AstName;
use crate::records::lexeme::Type;
use crate::records::parser::{ParseAbort, Parser};

impl Parser<'_, '_> {
    /// Cold/non-primary arms of `parse_simple_expr`, kept out-of-line so the
    /// recursive expression path (`parse_expr_i32 -> parse_assertion_expr ->
    /// parse_simple_expr -> parse_primary_expr -> parse_prefix_expr`) stays
    /// within a minimal stack frame even in unoptimized debug builds.
    #[inline(never)]
    fn parse_simple_expr_other(&mut self) -> Result<ExprId, ParseAbort> {
        let start = self.lexer.current().location;
        let ty = self.lexer.current().r#type;

        if ty == Type::Attribute || ty == Type::AttributeOpen {
            return self.parse_attributed_function(start);
        }

        if ty == Type::ReservedNil {
            self.next_lexeme();
            return Ok(self.arena.alloc_expr_constant_nil(start));
        }
        if ty == Type::ReservedTrue {
            self.next_lexeme();
            return Ok(self.arena.alloc_expr_constant_bool(start, true));
        }
        if ty == Type::ReservedFalse {
            self.next_lexeme();
            return Ok(self.arena.alloc_expr_constant_bool(start, false));
        }
        if ty == Type::ReservedFunction {
            let match_function = *self.lexer.current();
            self.next_lexeme();

            let (func_id, _) = self.parse_function_body(
                false,
                &match_function,
                &AstName::new(),
                None,
                AstSlice::EMPTY,
                false,
                None,
            )?;
            let loc = self.arena.func_location(func_id);
            return Ok(self.arena.alloc_expr_function(loc, func_id));
        }
        if ty == Type::BrokenString {
            self.next_lexeme();
            return self.report_expr_error(
                start,
                AstSlice::EMPTY,
                format_args!("Malformed string; did you forget to finish it?"),
            );
        }
        if ty == Type::BrokenInterpDoubleBrace {
            self.next_lexeme();
            return self.report_expr_error(
                start,
                AstSlice::EMPTY,
                format_args!("Double braces are not permitted within interpolated strings; did you mean '\\{{'?"),
            );
        }
        if ty == Type::Dot3 {
            if self.function_stack.last().is_some_and(|f| f.vararg) {
                self.next_lexeme();
                return Ok(self.arena.alloc_expr_varargs(start));
            }
            self.next_lexeme();
            return self.report_expr_error(
                start,
                AstSlice::EMPTY,
                format_args!("Cannot use '...' outside of a vararg function"),
            );
        }

        self.parse_primary_expr(false)
    }

    pub fn parse_simple_expr(&mut self) -> Result<ExprId, ParseAbort> {
        let ty = self.lexer.current().r#type;
        if ty == Type::Name || ty == Type('(' as i32) {
            return self.parse_primary_expr(false);
        }
        if ty == Type::Number {
            return self.parse_number();
        }
        if ty == Type::RawString || ty == Type::QuotedString || ty == Type::InterpStringSimple {
            return self.parse_string();
        }
        if ty == Type::InterpStringBegin {
            return self.parse_interp_string();
        }
        if ty == Type('{' as i32) {
            return self.parse_table_constructor();
        }
        if ty == Type::ReservedIf {
            return self.parse_if_else_expr();
        }
        self.parse_simple_expr_other()
    }
}
