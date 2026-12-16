use crate::records::bytecode_builder::BytecodeBuilder;

impl BytecodeBuilder<'_> {
    pub fn clear_strings(&mut self) {
        self.debug_strings.clear();
        self.string_table.clear();
        self.owned_strings.clear();
        self.pending_owned_strings.clear();
        self.function_string_count = 0;
        self.function_debug_strings_len = 0;
    }
}
