use crate::records::bytecode_builder::BytecodeBuilder;

impl BytecodeBuilder<'_> {
    pub fn set_dump_flags(&mut self, flags: u32) {
        self.dump_flags = flags;
        self.dump_function_ptr = Some(|this, offs| this.dump_current_function(offs));
    }
}
