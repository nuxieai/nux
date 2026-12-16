use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::vec::Vec;

impl BytecodeBuilder<'_> {
    pub fn set_function_type_info(&mut self, value: Vec<u8>) {
        if let Some(func) = self.functions.get_mut(self.current_function as usize) {
            func.typeinfo = value;
        }
    }
}
