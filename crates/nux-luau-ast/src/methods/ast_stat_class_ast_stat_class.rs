use crate::arena::{AstSlice, ExprId, LocalId};
use crate::records::ast_stat_class::AstStatClass;
use crate::type_aliases::ast_class_member::AstClassMember;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl AstStatClass {
    pub fn new(
        name: LocalId,
        super_: ExprId,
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

#[allow(non_snake_case)]
pub fn ast_stat_class_ast_stat_class(
    name: LocalId,
    super_: ExprId,
    members: AstSlice<AstClassMember>,
    exported: bool,
) -> AstStatClass {
    AstStatClass::new(name, super_, members, exported)
}
