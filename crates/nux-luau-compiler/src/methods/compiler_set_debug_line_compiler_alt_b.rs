use crate::records::compiler::Compiler;
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn set_debug_line_location(&mut self, location: &Location) {
        if self.options.debug_level >= 1 {
            {
                self.bytecode
                    .set_debug_line(location.begin.line.saturating_add(1) as i32);
            }
        }
    }
}
