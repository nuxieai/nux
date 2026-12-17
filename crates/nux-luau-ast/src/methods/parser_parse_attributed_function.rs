use crate::arena::{AstSlice, AttrId, ExprId};
use crate::records::ast_name::AstName;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::ScratchCstAttrList;

impl Parser<'_, '_> {
    pub fn parse_attributed_function(
        &mut self,
        start: Location,
    ) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let mut guard = self.scratch_guard::<ScratchCstAttrList>();
        let cst_attr_lists = guard.mark();
        let p = guard.parser();
        let attributes: AstSlice<AttrId> = p.parse_attributes(true)?;

        if p.lexer.current().r#type != Type::ReservedFunction {
            let current_str = p
                .lexer
                .current()
                .to_string(p.lexer.source(), p.lexer.names());
            return p.report_expr_error(
                start,
                AstSlice::EMPTY,
                format_args!(
                    "Expected 'function' declaration after attribute, but got {} instead",
                    current_str
                ),
            );
        }

        let match_function = *p.lexer.current();
        p.next_lexeme();

        let (func_id, _) = p.parse_function_body(
            false,
            &match_function,
            &AstName::new(),
            None,
            attributes,
            false,
            Some(cst_attr_lists),
        )?;
        let loc = p.arena.func_location(func_id);
        Ok(p.arena.alloc_expr_function(loc, func_id))
    }
}
