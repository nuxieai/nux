use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_continue::AstStatContinue;

impl crate::records::compiler::Compiler<'_, '_> {
    pub fn extract_stat_continue(&mut self, block: *mut AstStatBlock) -> *mut AstStatContinue {
        let body = unsafe { (*block).body.as_slice() };
        if let &[stat] = body {
            unsafe { nux_luau_ast::rtti::ast_node_as::<AstStatContinue>(stat as *mut AstNode) }
        } else {
            core::ptr::null_mut()
        }
    }
}
