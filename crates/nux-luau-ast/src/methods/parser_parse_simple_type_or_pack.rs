use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_simple_type_or_pack(
        &mut self,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        let old_recursion_count = self.recursion_counter;

        let begin = self.lexer.current().location;

        let result = self.parse_simple_type(true, false)?;

        if result.type_pack_id().is_some() {
            return Ok(result);
        }

        self.recursion_counter = old_recursion_count;

        Ok(AstTypeOrPack::Type(
            self.parse_type_suffix(result.type_id(), &begin)?,
        ))
    }
}
