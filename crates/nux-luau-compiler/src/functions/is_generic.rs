use nux_luau_ast::arena::{AstArena, AstSlice, GenericTypeId};
use nux_luau_ast::records::ast_name::AstName;

pub fn is_generic(arena: &AstArena, name: AstName, generics: AstSlice<GenericTypeId>) -> bool {
    for &gt_id in arena.generic_types(generics) {
        if let Some(gt_ref) = arena.generic_type(gt_id) {
            if gt_ref.name == name {
                return true;
            }
        }
    }
    false
}
