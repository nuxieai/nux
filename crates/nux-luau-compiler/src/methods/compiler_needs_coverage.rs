use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat::{AstStatKind, AstStatNode};

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn needs_coverage_stat(&self, node: &AstStatNode) -> bool {
        !matches!(node.kind, AstStatKind::Block(_) | AstStatKind::TypeAlias(_))
    }

    pub fn needs_coverage(&mut self, _node: *mut AstNode) -> bool {
        // Remaining legacy AstNode pointers are expressions, all of which need coverage.
        true
    }
}
