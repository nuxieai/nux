use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::debug_local_bytecode_builder::DebugLocal;
use crate::records::string_ref::StringRef;

impl BytecodeBuilder<'_> {
    pub fn push_debug_local(&mut self, name: StringRef, reg: u8, startpc: u32, endpc: u32) {
        let index = self.add_string_table_entry(name);
        self.debug_locals.push(DebugLocal {
            name: index,
            reg,
            startpc,
            endpc,
        });
    }

    pub fn push_debug_local_bytes(&mut self, name: &[u8], reg: u8, startpc: u32, endpc: u32) {
        let index = self.add_string_table_entry_bytes(name);
        self.debug_locals.push(DebugLocal {
            name: index,
            reg,
            startpc,
            endpc,
        });
    }
}
