use crate::records::ast_node::AstNode;
use crate::records::ast_type_pack::AstTypePack;
use crate::records::ast_type_pack_generic::AstTypePackGeneric;
use crate::records::ast_type_pack_variadic::AstTypePackVariadic;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn parse_variadic_argument_type_pack(
        &mut self,
    ) -> Result<*mut AstTypePack, crate::records::parser::ParseAbort> {
        Ok(
            if self.lexer.current().r#type == Type::Name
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
                let variadic_annotation = self.parse_type_bool(false)?;
                let variadic_loc = unsafe { (*variadic_annotation).base.location };
                self.alloc(AstTypePackVariadic::new(variadic_loc, variadic_annotation))
                    as *mut AstTypePack
            },
        )
    }
}
