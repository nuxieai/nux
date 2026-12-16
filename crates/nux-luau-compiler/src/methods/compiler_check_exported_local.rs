use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn check_exported_local(
        &mut self,
        local: *mut AstLocal,
        location: &Location,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        if unsafe { (*local).is_exported } && !self.at_top_level() {
            return Err(self.abort_compile(
                *location,
                format_args!("'export' may only be applied to top-level statements"),
            ));
        }

        Ok(())
    }
}
