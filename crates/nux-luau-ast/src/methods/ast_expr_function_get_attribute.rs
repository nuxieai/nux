use crate::arena::AstArena;
use crate::functions::find_attribute_in_array::find_attribute_in_array;
use crate::records::ast_attr::{AstAttr, AstAttrType};
use crate::records::ast_expr_function::AstExprFunction;

impl AstExprFunction {
    #[allow(non_snake_case)]
    pub fn get_attribute<'a>(
        &self,
        arena: &'a AstArena,
        attribute_type: AstAttrType,
    ) -> Option<&'a AstAttr> {
        find_attribute_in_array(arena, self.attributes, attribute_type)
    }
}
