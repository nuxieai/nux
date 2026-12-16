use crate::records::ast_array::AstArray;
use crate::records::lexer::Lexer;
use crate::records::parser::Parser;
use core::ffi::c_char;

const SCRATCH_DATA_REUSE_LIMIT: usize = 4096;

impl Parser<'_, '_> {
    fn copy_bytes_inner(&mut self, data: Option<&[u8]>) -> AstArray<c_char> {
        let slice = data.unwrap_or(&self.scratch_data);
        let len = slice.len();
        let mut result: AstArray<c_char> = AstArray {
            data: core::ptr::null_mut(),
            size: len,
        };

        unsafe {
            let storage = (*self.allocator).allocate(len.saturating_add(1)) as *mut c_char;

            if len > 0 {
                core::ptr::copy_nonoverlapping(slice.as_ptr() as *const c_char, storage, len);
            }
            *storage.add(len) = 0;

            result.data = storage;
        }

        result
    }

    pub fn copy_bytes(&mut self, data: &[u8]) -> AstArray<c_char> {
        self.copy_bytes_inner(Some(data))
    }

    pub(crate) fn copy_scratch_data(&mut self) -> AstArray<c_char> {
        self.copy_bytes_inner(None)
    }

    /// Applies string escape/newline fixup to `bytes` and copies the decoded
    /// bytes into the parser arena. Reuses `self.scratch_data` for small
    /// literals and uses a short-lived temporary buffer for large literals so
    /// the parser does not retain multi-megabyte scratch allocations.
    pub(crate) fn copy_fixed_string_bytes(
        &mut self,
        bytes: &[u8],
        quoted: bool,
    ) -> Option<AstArray<c_char>> {
        if bytes.len() <= SCRATCH_DATA_REUSE_LIMIT {
            self.scratch_data.clear();
            self.scratch_data.extend_from_slice(bytes);
            if quoted {
                if !Lexer::fixup_quoted_bytes(&mut self.scratch_data) {
                    return None;
                }
            } else {
                Lexer::fixup_multiline_bytes(&mut self.scratch_data);
            }
            Some(self.copy_scratch_data())
        } else {
            let mut data = bytes.to_vec();
            if quoted {
                if !Lexer::fixup_quoted_bytes(&mut data) {
                    return None;
                }
            } else {
                Lexer::fixup_multiline_bytes(&mut data);
            }
            Some(self.copy_bytes(&data))
        }
    }
}
