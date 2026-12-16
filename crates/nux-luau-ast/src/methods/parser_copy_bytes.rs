use crate::records::allocator::Allocator;
use crate::records::ast_array::AstArray;
use crate::records::ast_name::AstName;
use crate::records::lexer::Lexer;
use crate::records::parser::Parser;
use core::ffi::c_char;

const SCRATCH_DATA_REUSE_LIMIT: usize = 4096;

fn alloc_copy_bytes(allocator: *mut Allocator, slice: &[u8]) -> AstArray<c_char> {
    let len = slice.len();
    let mut result: AstArray<c_char> = AstArray {
        data: core::ptr::null_mut(),
        size: len,
    };

    unsafe {
        let storage = (*allocator).allocate(len.saturating_add(1)) as *mut c_char;

        if len > 0 {
            core::ptr::copy_nonoverlapping(slice.as_ptr() as *const c_char, storage, len);
        }
        *storage.add(len) = 0;

        result.data = storage;
    }

    result
}

impl Parser<'_, '_> {
    pub fn copy_bytes(&mut self, data: &[u8]) -> AstArray<c_char> {
        alloc_copy_bytes(self.allocator, data)
    }

    pub(crate) fn copy_scratch_data(&mut self) -> AstArray<c_char> {
        alloc_copy_bytes(self.allocator, &self.scratch_data)
    }

    pub(crate) fn copy_ast_name_bytes(&mut self, name: AstName) -> AstArray<c_char> {
        alloc_copy_bytes(self.allocator, self.lexer.names().as_bytes(name))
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
