use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_node::AstNode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn patch_jumps(
        &mut self,
        node: *mut AstNode,
        labels: &[usize],
        target: usize,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        for l in labels.iter().copied() {
            self.patch_jump(node, l, target)?;
        }

        Ok(())
    }
}
