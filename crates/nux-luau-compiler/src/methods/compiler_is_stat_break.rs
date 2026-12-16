use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_break::AstStatBreak;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn is_stat_break(&mut self, node: *mut AstStat) -> bool {
        unsafe {
            if node.is_null() {
                return false;
            }

            let stat_block = nux_luau_ast::rtti::ast_node_as::<AstStatBlock>(node as *mut AstNode);
            if !stat_block.is_null() {
                let stat_block = &*stat_block;

                stat_block.body.size == 1
                    && !nux_luau_ast::rtti::ast_node_as::<AstStatBreak>(
                        *stat_block.body.data.add(0) as *mut AstNode,
                    )
                    .is_null()
            } else {
                !nux_luau_ast::rtti::ast_node_as::<AstStatBreak>(node as *mut AstNode).is_null()
            }
        }
    }
}
