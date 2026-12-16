use crate::records::ast_node::AstNode;
use crate::records::ast_type_pack::AstTypePack;
use crate::records::ast_type_pack_generic::AstTypePackGeneric;
use crate::records::ast_type_pack_variadic::AstTypePackVariadic;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    pub fn parse_type_pack(
        &mut self,
    ) -> Result<*mut AstTypePack, crate::records::parser::ParseAbort> {
        Ok(if self.lexer.current().r#type == Type::Dot3 {
            let start = self.lexer.current().location;
            self.next_lexeme();
            let vararg_ty = self.parse_type_bool(false)?;
            let vararg_end = unsafe { (*vararg_ty).base.location.end };
            self.alloc(AstTypePackVariadic::new(
                Location::new(start.begin, vararg_end),
                vararg_ty,
            )) as *mut AstTypePack
        } else if self.lexer.current().r#type == Type::Name
            && self.lexer.lookahead().r#type == Type::Dot3
        {
            let name = self.parse_name("generic name")?;
            let end = self.lexer.current().location;
            self.expect_and_consume_type(Type::Dot3, "generic type pack annotation")?;
            let node = self.alloc(AstTypePackGeneric::new(
                Location::new(name.location.begin, end.end),
                name.name,
            ));
            if self.options.store_cst_data {
                self.record_cst_type_pack_generic(node as *mut AstNode, end.begin);
            }
            node as *mut AstTypePack
        } else {
            LUAU_ASSERT!(false);
            core::ptr::null_mut()
        })
    }
}
