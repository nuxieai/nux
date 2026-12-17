use crate::arena::AstArena;
use crate::functions::has_attribute_in_array::has_attribute_in_array;
use crate::records::ast_attr::AstAttrType;
use crate::records::ast_stat_declare_function::AstStatDeclareFunction;

impl AstStatDeclareFunction {
    pub fn has_attribute(&self, arena: &AstArena, attribute_type: AstAttrType) -> bool {
        has_attribute_in_array(arena, self.attributes, attribute_type)
    }
}
