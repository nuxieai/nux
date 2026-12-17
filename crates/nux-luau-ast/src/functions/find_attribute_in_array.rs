use crate::arena::{AstArena, AstSlice, AttrId};
use crate::records::ast_attr::{AstAttr, AstAttrType};

#[allow(non_snake_case)]
pub(crate) fn find_attribute_in_array(
    arena: &AstArena,
    attributes: AstSlice<AttrId>,
    attribute_type: AstAttrType,
) -> Option<&AstAttr> {
    for &attr_id in arena.attrs(attributes) {
        if let Some(attribute) = arena.attr(attr_id) {
            if attribute.r#type == attribute_type {
                return Some(attribute);
            }
        }
    }

    None
}
