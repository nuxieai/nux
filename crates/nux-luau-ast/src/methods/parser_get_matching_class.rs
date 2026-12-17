use crate::arena::{ExprId, StatId};
use crate::records::ast_expr::AstExprKind;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn get_matching_class(&self, expr: ExprId) -> StatId {
        nux_luau_common::LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
        if let Some(AstExprKind::Global(global)) = self.arena.expr(expr).map(|node| node.kind) {
            if let Some(&class_decl) = self.classes_within_module.find(&global.name) {
                return class_decl;
            }
        }
        StatId::NONE
    }
}
