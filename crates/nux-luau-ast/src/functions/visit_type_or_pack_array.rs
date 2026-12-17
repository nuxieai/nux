use crate::arena::{AstArena, AstSlice};
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::ast_visitor::AstVisitor;

pub(crate) fn visit_type_or_pack_array(
    arena: &AstArena,
    visitor: &mut dyn AstVisitor,
    array_of_type_or_pack: AstSlice<AstTypeOrPack>,
) {
    for &param in arena.type_or_packs(array_of_type_or_pack) {
        match param {
            AstTypeOrPack::None => {}
            AstTypeOrPack::Type(ty) => {
                crate::visit::ast_type_visit(arena, ty, visitor);
            }
            AstTypeOrPack::Pack(pack) => {
                crate::visit::ast_type_pack_visit(arena, pack, visitor);
            }
        }
    }
}
