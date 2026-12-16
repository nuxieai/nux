use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::vec::Vec;

impl BytecodeBuilder<'_> {
    pub fn get_function_data(&self, id: u32) -> Vec<u8> {
        self.functions
            .get(id as usize)
            .map(|f| f.data.clone())
            .unwrap_or_default()
    }
}
