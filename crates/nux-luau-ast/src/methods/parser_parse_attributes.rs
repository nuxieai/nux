use crate::records::ast_array::AstArray;
use crate::records::ast_attr::AstAttr;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;
use crate::scratch::ScratchAttr;

impl Parser<'_, '_> {
    // attributes ::= {attribute}
    pub(crate) fn parse_attributes(
        &mut self,
        collect_cst_attr_lists: bool,
    ) -> Result<AstArray<*mut AstAttr>, crate::records::parser::ParseAbort> {
        let r#type = self.lexer.current().r#type;

        nux_luau_common::macros::luau_assert::LUAU_ASSERT!(
            r#type == Type::Attribute || r#type == Type::AttributeOpen
        );

        let mut guard = self.scratch_guard::<ScratchAttr>();
        let attributes = guard.mark();
        let p = guard.parser();

        while p.lexer.current().r#type == Type::Attribute
            || p.lexer.current().r#type == Type::AttributeOpen
        {
            if p.lexer.current().r#type == Type::Attribute {
                p.parse_attribute(attributes)?;
            } else {
                p.parse_attr_list(attributes, collect_cst_attr_lists)?;
            }
        }

        Ok(p.copy_scratch(attributes))
    }
}
