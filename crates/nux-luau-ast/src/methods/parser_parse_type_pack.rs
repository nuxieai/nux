use crate::arena::TypePackId;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    pub fn parse_type_pack(&mut self) -> Result<TypePackId, crate::records::parser::ParseAbort> {
        Ok(if self.lexer.current().r#type == Type::Dot3 {
            let start = self.lexer.current().location;
            self.next_lexeme();
            let vararg_ty = self.parse_type_bool(false)?;
            let vararg_end = self.arena.type_location(vararg_ty).end;
            self.arena
                .alloc_type_pack_variadic(Location::new(start.begin, vararg_end), vararg_ty)
        } else if self.lexer.current().r#type == Type::Name
            && self.lexer.lookahead().r#type == Type::Dot3
        {
            let name = self.parse_name("generic name")?;
            let end = self.lexer.current().location;
            self.expect_and_consume_type(Type::Dot3, "generic type pack annotation")?;
            let node = self
                .arena
                .alloc_type_pack_generic(Location::new(name.location.begin, end.end), name.name);
            if self.options.store_cst_data {
                self.record_cst_type_pack_generic(node, end.begin);
            }
            node
        } else {
            LUAU_ASSERT!(false);
            TypePackId::NONE
        })
    }
}
