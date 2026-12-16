use crate::records::ast_array::AstArray;
use crate::records::ast_attr::{AstAttr, AstAttrType};
use crate::records::ast_expr::AstExpr;
use crate::records::ast_name::AstName;
use crate::records::cst_attr::CstAttr;
use crate::records::cst_node::CstNode;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;
use crate::scratch::{ScratchAttr, ScratchMark};

impl Parser<'_, '_> {
    pub(crate) fn parse_attribute(
        &mut self,
        attributes: ScratchMark<ScratchAttr>,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        nux_luau_common::LUAU_ASSERT!(self.lexer.current().r#type == Type::Attribute);

        let empty: AstArray<*mut AstExpr> = AstArray::default();
        let loc = self.lexer.current().location;
        let name = self.lexer.current().data.as_name();
        let name_str = unsafe { core::ffi::CStr::from_ptr(name).to_string_lossy() };
        let ty = self.validate_attribute(loc, &name_str, attributes, &empty)?;

        self.next_lexeme();

        let node = self.alloc(
            AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                loc,
                ty.unwrap_or(AstAttrType::Unknown),
                empty,
                AstName { value: name },
            ),
        );
        self.scratch_push(attributes, node);

        if self.options.store_cst_data {
            let cst_node = self.alloc(CstAttr::new(true));
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut CstNode,
            );
        }
        Ok(())
    }
}
