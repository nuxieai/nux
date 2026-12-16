use crate::records::ast_array::AstArray;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    pub fn copy_string(&mut self, data: &str) -> AstArray<core::ffi::c_char> {
        // Delegate to `copy_bytes` so empty strings never read past their
        // non-NUL-terminated Rust buffer and the result still has a trailing NUL.
        self.copy_bytes(data.as_bytes())
    }
}
