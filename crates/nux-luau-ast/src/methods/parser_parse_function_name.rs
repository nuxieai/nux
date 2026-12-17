use crate::arena::ExprId;
use crate::records::ast_name::AstName;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_function_name(
        &mut self,
        hasself: &mut bool,
        debugname: &mut AstName,
    ) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let current = self.lexer.current();
        if current.r#type == Type::Name {
            *debugname = current.data.as_name();
        }

        // parse funcname into a chain of indexing operators
        let mut expr = self.parse_name_expr("function name")?;

        let old_recursion_count = self.recursion_counter;

        while self.lexer.current().r#type == Type('.' as i32) {
            let op_position = self.lexer.current().location.begin;
            self.next_lexeme();

            let name = self.parse_name("field name")?;

            // while we could concatenate the name chain, for now let's just write the short name
            *debugname = name.name;

            let location = Location::new(self.arena.expr_location(expr).begin, name.location.end);
            expr = self.arena.alloc_expr_index_name(
                location,
                expr,
                name.name,
                name.location,
                op_position,
                '.' as core::ffi::c_char,
            );

            // note: while the parser isn't recursive here, we're generating recursive structures of unbounded depth
            self.increment_recursion_counter("function name")?;
        }

        self.recursion_counter = old_recursion_count;

        // finish with :
        if self.lexer.current().r#type == Type(':' as i32) {
            let op_position = self.lexer.current().location.begin;
            self.next_lexeme();

            let name = self.parse_name("method name")?;

            // while we could concatenate the name chain, for now let's just write the short name
            *debugname = name.name;

            let location = Location::new(self.arena.expr_location(expr).begin, name.location.end);
            expr = self.arena.alloc_expr_index_name(
                location,
                expr,
                name.name,
                name.location,
                op_position,
                ':' as core::ffi::c_char,
            );

            *hasself = true;
        }

        Ok(expr)
    }
}
