use crate::records::bytecode_builder::BytecodeBuilder;

impl BytecodeBuilder<'_> {
    pub fn set_debug_function_line_defined(&mut self, line: i32) {
        if let Some(func) = self.functions.get_mut(self.current_function as usize) {
            func.debuglinedefined = line;
        }
    }
}
