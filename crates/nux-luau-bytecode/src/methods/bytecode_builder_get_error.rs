use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::vec::Vec;

impl BytecodeBuilder<'_> {
    pub fn get_error(message: &str) -> Vec<u8> {
        // 0 acts as a special marker for error bytecode (it's equal to LBC_VERSION_TARGET for valid bytecode blobs)
        let mut result = Vec::with_capacity(message.len().saturating_add(1));
        result.push(0);
        result.extend_from_slice(message.as_bytes());

        result
    }
}
