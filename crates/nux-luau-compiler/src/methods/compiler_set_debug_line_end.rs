use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn set_debug_line_end_location(&mut self, location: Location) {
        if self.options.debug_level >= 1 {
            let line = location.end.line.saturating_add(1);
            self.bytecode.set_debug_line(line as i32);
        }
    }

    pub fn set_debug_line_end(&mut self, node: *mut AstNode) {
        if self.options.debug_level >= 1 && !node.is_null() {
            let line = unsafe { (*node).location.end.line.saturating_add(1) };
            self.bytecode.set_debug_line(line as i32);
        }
    }
}
