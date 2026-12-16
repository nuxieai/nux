use crate::records::bytecode_builder::BytecodeBuilder;

impl BytecodeBuilder<'_> {
    pub fn set_debug_line(&mut self, line: i32) {
        self.debug_line = line;
    }
}
