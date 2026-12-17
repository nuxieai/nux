use crate::arena::{AstSlice, LocalId};
use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_class::AstStatClass;
use crate::type_aliases::ast_class_member::AstClassMember;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl AstStatClass {
    pub fn new(
        name: LocalId,
        super_: *mut AstExpr,
        members: AstSlice<AstClassMember>,
        exported: bool,
    ) -> Self {
        LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
        Self {
            name,
            super_,
            members,
            exported,
        }
    }
}

#[export_name = "luaur_ast_stat_class_ast_stat_class"]
pub extern "C" fn ast_stat_class_ast_stat_class(
    name: LocalId,
    super_: *mut AstExpr,
    members: AstSlice<AstClassMember>,
    exported: bool,
) -> AstStatClass {
    AstStatClass::new(name, super_, members, exported)
}
