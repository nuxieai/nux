use crate::arena::{AstSlice, AttrId, GenericTypeId, GenericTypePackId, TypePackId};
use crate::records::ast_type_function::AstTypeFunction;
use crate::records::ast_type_list::AstTypeList;
use crate::type_aliases::ast_argument_name::AstArgumentName;
use nux_luau_common::LUAU_ASSERT;

impl AstTypeFunction {
    pub fn new(
        attributes: AstSlice<AttrId>,
        generics: AstSlice<GenericTypeId>,
        generic_packs: AstSlice<GenericTypePackId>,
        arg_types: AstTypeList,
        arg_names: AstSlice<Option<AstArgumentName>>,
        return_types: TypePackId,
    ) -> Self {
        LUAU_ASSERT!(arg_names.is_empty() || arg_names.len() == arg_types.types.len());

        Self {
            attributes,
            generics,
            generic_packs,
            arg_types,
            arg_names,
            return_types,
        }
    }

    pub fn ast_type_function_location_ast_array_ast_attr_ast_array_ast_generic_type_ast_array_ast_generic_type_pack_ast_type_list_ast_array_optional_ast_argument_name_ast_type_pack(
        attributes: AstSlice<AttrId>,
        generics: AstSlice<GenericTypeId>,
        generic_packs: AstSlice<GenericTypePackId>,
        arg_types: AstTypeList,
        arg_names: AstSlice<Option<AstArgumentName>>,
        return_types: TypePackId,
    ) -> Self {
        Self::new(
            attributes,
            generics,
            generic_packs,
            arg_types,
            arg_names,
            return_types,
        )
    }
}
