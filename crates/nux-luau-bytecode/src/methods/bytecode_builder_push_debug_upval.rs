use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::debug_upval::DebugUpval;
use crate::records::string_ref::StringRef;

impl BytecodeBuilder<'_> {
    pub fn push_debug_upval(&mut self, name: StringRef) {
        let index = self.add_string_table_entry(name);
        self.debug_upvals.push(DebugUpval { name: index });
    }

    pub fn push_debug_upval_bytes(&mut self, name: &[u8]) {
        let index = self.add_string_table_entry_bytes(name);
        self.debug_upvals.push(DebugUpval { name: index });
    }
}
