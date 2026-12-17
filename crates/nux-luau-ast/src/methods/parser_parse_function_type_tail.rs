use crate::arena::{
    AstSlice, AttrId, GenericTypeId, GenericTypePackId, LocalId, TypeId, TypePackId,
};
use crate::records::ast_type_list::AstTypeList;
use crate::records::lexeme::{Lexeme, Type};
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::type_aliases::ast_argument_name::AstArgumentName;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    #[allow(clippy::too_many_arguments)]
    pub fn parse_function_type_tail(
        &mut self,
        begin: &Lexeme,
        attributes: AstSlice<AttrId>,
        generics: AstSlice<GenericTypeId>,
        generic_packs: AstSlice<GenericTypePackId>,
        params: AstSlice<TypeId>,
        param_names: AstSlice<Option<AstArgumentName>>,
        vararg_annotation: TypePackId,
    ) -> Result<TypeId, crate::records::parser::ParseAbort> {
        self.increment_recursion_counter("type annotation")?;

        if self.lexer.current().r#type == Type(':' as i32) {
            self.report_location_c_char_item(
                self.lexer.current().location,
                format_args!(
                    "Return types in function type annotations are written after '->' instead of ':'"
                ),
            )?;
            self.next_lexeme();
        } else if self.lexer.current().r#type != Type::SkinnyArrow
            && generics.is_empty()
            && generic_packs.is_empty()
            && params.is_empty()
        {
            self.report_location_c_char_item(
                Location::new(begin.location.begin, self.lexer.previous_location().end),
                format_args!(
                    "Expected '->' after '()' when parsing function type; did you mean 'nil'?"
                ),
            )?;
            return Ok(self.arena.alloc_type_reference(
                begin.location,
                None,
                self.name_nil,
                None,
                begin.location,
                false,
                AstSlice::EMPTY,
                LocalId::NONE,
            ));
        } else {
            self.expect_and_consume_type(Type::SkinnyArrow, "function type")?;
        }

        let return_type = self.parse_return_type()?;
        LUAU_ASSERT!(return_type.is_some());

        let return_type_end = self.arena.type_pack_location(return_type).end;
        Ok(self.arena.alloc_type_function(
            Location::new(begin.location.begin, return_type_end),
            attributes,
            generics,
            generic_packs,
            AstTypeList {
                types: params,
                tail_type: vararg_annotation,
            },
            param_names,
            return_type,
        ))
    }
}
