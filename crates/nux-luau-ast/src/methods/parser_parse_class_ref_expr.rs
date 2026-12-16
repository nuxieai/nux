use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_index_expr::AstExprIndexExpr;
use crate::records::ast_expr_index_name::AstExprIndexName;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    // classrefexp -> NAME { `.' NAME | `[' exp `]' }
    pub fn parse_class_ref_expr(
        &mut self,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location.begin;
        let name = self.parse_name_expr("class reference expression")?;
        let dot_or_bracket = *self.lexer.current();

        Ok(if dot_or_bracket.r#type == Type('.' as i32) {
            self.next_lexeme();
            let dot_position = dot_or_bracket.location.begin;
            let index = self.parse_index_name("class reference expression", &dot_position)?;

            self.alloc(AstExprIndexName::new(
                Location::new(start, index.location.end),
                name,
                index.name,
                index.location,
                dot_position,
                b'.' as core::ffi::c_char,
            )) as *mut AstExpr
        } else if dot_or_bracket.r#type == Type('[' as i32) {
            self.next_lexeme();
            let key = self.parse_expr_i32(0)?;
            self.expect_and_consume_char(']', "class reference expression")?;

            {
                let __alloc_val = AstExprIndexExpr::new(
                    Location::new(start, self.lexer.previous_location().end),
                    name,
                    key,
                );
                self.alloc(__alloc_val) as *mut AstExpr
            }
        } else {
            name
        })
    }
}
