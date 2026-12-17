use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_stat::{AstStatKind, AstStatNode};

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn needs_coverage_stat(&self, node: &AstStatNode) -> bool {
        !matches!(node.kind, AstStatKind::Block(_) | AstStatKind::TypeAlias(_))
    }
}
