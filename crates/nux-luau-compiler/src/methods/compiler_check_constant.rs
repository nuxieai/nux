use crate::records::compiler::Compiler;
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn check_constant(
        &mut self,
        constant: i32,
        location: &Location,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        if constant < 0 {
            return Err(self.abort_compile(
                *location,
                core::format_args!("Exceeded constant limit; simplify the code to compile"),
            ));
        }

        Ok(())
    }
}
