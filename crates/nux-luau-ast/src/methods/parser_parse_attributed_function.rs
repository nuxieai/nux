use crate::records::ast_array::AstArray;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_name::AstName;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::ScratchCstAttrList;

impl Parser<'_, '_> {
    pub fn parse_attributed_function(
        &mut self,
        start: Location,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        let mut guard = self.scratch_guard::<ScratchCstAttrList>();
        let cst_attr_lists = guard.mark();
        let p = guard.parser();
        let attributes: AstArray<*mut AstAttr> = p.parse_attributes(true)?;

        if p.lexer.current().r#type != Type::ReservedFunction {
            let current_str = p
                .lexer
                .current()
                .to_string(p.lexer.source(), p.lexer.names());
            return Ok(p.report_expr_error(
                start,
                AstArray::default(),
                format_args!(
                    "Expected 'function' declaration after attribute, but got {} instead",
                    current_str
                ),
            )? as *mut AstExpr);
        }

        let match_function = *p.lexer.current();
        p.next_lexeme();

        Ok(p.parse_function_body(
            false,
            &match_function,
            &AstName::new(),
            None,
            &attributes,
            false,
            Some(cst_attr_lists),
        )?
        .0 as *mut AstExpr)
    }
}
