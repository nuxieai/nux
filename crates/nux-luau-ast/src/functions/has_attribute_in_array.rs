use crate::arena::{AstArena, AstSlice, AttrId};
use crate::functions::find_attribute_in_array::find_attribute_in_array;
use crate::records::ast_attr::AstAttrType;

#[allow(non_snake_case)]
pub(crate) fn has_attribute_in_array(
    arena: &AstArena,
    attributes: AstSlice<AttrId>,
    attribute_type: AstAttrType,
) -> bool {
    find_attribute_in_array(arena, attributes, attribute_type).is_some()
}
