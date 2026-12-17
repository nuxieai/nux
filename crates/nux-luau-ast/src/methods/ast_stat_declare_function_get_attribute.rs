use crate::arena::AstArena;
use crate::functions::find_attribute_in_array::find_attribute_in_array;
use crate::records::ast_attr::{AstAttr, AstAttrType};
use crate::records::ast_stat_declare_function::AstStatDeclareFunction;

impl AstStatDeclareFunction {
    pub fn get_attribute<'a>(
        &self,
        arena: &'a AstArena,
        attribute_type: AstAttrType,
    ) -> Option<&'a AstAttr> {
        find_attribute_in_array(arena, self.attributes, attribute_type)
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_declare_function_get_attribute<'a>(
    this: &AstStatDeclareFunction,
    arena: &'a AstArena,
    attribute_type: AstAttrType,
) -> Option<&'a AstAttr> {
    this.get_attribute(arena, attribute_type)
}
