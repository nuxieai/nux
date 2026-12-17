use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn patch_jump_loc(
        &mut self,
        location: Location,
        label: usize,
        target: usize,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let ok = self.bytecode.patch_jump_d(label, target);
        if !ok {
            return Err(self.abort_compile(
                location,
                format_args!("Exceeded jump distance limit; simplify the code to compile"),
            ));
        }

        Ok(())
    }

    pub fn patch_jump(
        &mut self,
        node: *mut AstNode,
        label: usize,
        target: usize,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let location = if node.is_null() {
            Location::default()
        } else {
            unsafe { (*node).location }
        };
        self.patch_jump_loc(location, label, target)
    }
}
