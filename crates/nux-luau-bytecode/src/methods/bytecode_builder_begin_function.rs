use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn begin_function(&mut self, numparams: u8, isvararg: bool) -> u32 {
        LUAU_ASSERT!(self.current_function == u32::MAX);

        let id = self.functions.len() as u32;

        let func = crate::records::function::Function {
            numparams,
            isvararg,
            ..crate::records::function::Function::default()
        };

        self.functions.push(func);

        self.current_function = id;

        self.has_long_jumps = false;
        self.jump_overflow = false;
        self.debug_line = 0;
        self.function_string_count = self.string_table.size();
        self.function_debug_strings_len = self.debug_strings.len();
        self.function_dump_remarks_len = self.dump_remarks.len();
        self.pending_owned_strings.clear();

        id
    }
}
