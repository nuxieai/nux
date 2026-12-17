use crate::arena::AstSlice;
use crate::records::ast_name::AstName;
use crate::records::lexeme::Type;
use crate::records::lexer::Lexer;
use crate::records::parser::Parser;
use alloc::boxed::Box;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

const SCRATCH_DATA_REUSE_LIMIT: usize = 4096;

impl Parser<'_, '_> {
    #[inline(never)]
    pub(crate) fn copy_ast_name_bytes_to_arena(&mut self, name: AstName) -> AstSlice<u8> {
        self.arena.alloc_bytes(self.lexer.names().as_bytes(name))
    }

    /// Applies string escape/newline fixup to `bytes` and stores the decoded
    /// bytes safely in `self.arena.bytes`. Reuses `self.scratch_data` for small
    /// literals and uses a short-lived temporary buffer for large literals so
    /// the parser does not retain multi-megabyte scratch allocations.
    #[inline(never)]
    pub(crate) fn copy_fixed_string_bytes_to_arena(
        &mut self,
        bytes: &[u8],
        quoted: bool,
    ) -> Option<AstSlice<u8>> {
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
            Some(self.arena.alloc_bytes(&self.scratch_data))
        } else {
            let mut data = bytes.to_vec();
            if quoted {
                if !Lexer::fixup_quoted_bytes(&mut data) {
                    return None;
                }
            } else {
                Lexer::fixup_multiline_bytes(&mut data);
            }
            Some(self.arena.alloc_bytes(&data))
        }
    }

    /// Parses the current string lexeme into `AstArena::bytes` (used by
    /// `AstTypeSingletonString`).
    #[inline(never)]
    pub(crate) fn parse_arena_bytes(
        &mut self,
        original_string: Option<&mut Box<[u8]>>,
    ) -> Option<AstSlice<u8>> {
        let current_lexeme = *self.lexer.current();
        let current_type = current_lexeme.r#type;
        LUAU_ASSERT!(
            current_type == Type::QuotedString
                || current_type == Type::RawString
                || current_type == Type::InterpStringSimple
        );

        let bytes = current_lexeme
            .data_bytes(self.lexer.source())
            .unwrap_or(&[]);

        if let Some(original) = original_string {
            *original = bytes.to_vec().into_boxed_slice();
        }

        let quoted = current_type == Type::QuotedString || current_type == Type::InterpStringSimple;
        let Some(value) = self.copy_fixed_string_bytes_to_arena(bytes, quoted) else {
            self.next_lexeme();
            return None;
        };

        self.next_lexeme();
        Some(value)
    }

    /// Parses the current string lexeme into an interned [`AstName`] without
    /// retaining a duplicate copy of the decoded bytes in `self.arena.bytes`.
    /// Returns `None` if escape decoding fails or the decoded bytes contain a
    /// NUL byte (matching Luau's `AstName` contract).
    #[inline(never)]
    pub(crate) fn parse_string_name(
        &mut self,
        original_string: Option<&mut Box<[u8]>>,
    ) -> Option<AstName> {
        let current_lexeme = *self.lexer.current();
        let current_type = current_lexeme.r#type;
        LUAU_ASSERT!(
            current_type == Type::QuotedString
                || current_type == Type::RawString
                || current_type == Type::InterpStringSimple
        );

        let bytes = current_lexeme
            .data_bytes(self.lexer.source())
            .unwrap_or(&[]);

        if let Some(original) = original_string {
            *original = bytes.to_vec().into_boxed_slice();
        }

        let quoted = current_type == Type::QuotedString || current_type == Type::InterpStringSimple;
        let name = if bytes.len() <= SCRATCH_DATA_REUSE_LIMIT {
            self.scratch_data.clear();
            self.scratch_data.extend_from_slice(bytes);
            let ok = if quoted {
                Lexer::fixup_quoted_bytes(&mut self.scratch_data)
            } else {
                Lexer::fixup_multiline_bytes(&mut self.scratch_data);
                true
            };
            let result = if ok && !self.scratch_data.contains(&0) {
                Some(self.lexer.names.get_or_add_bytes(&self.scratch_data))
            } else {
                None
            };
            self.scratch_data.clear();
            result
        } else {
            let mut data = bytes.to_vec();
            let ok = if quoted {
                Lexer::fixup_quoted_bytes(&mut data)
            } else {
                Lexer::fixup_multiline_bytes(&mut data);
                true
            };
            if ok && !data.contains(&0) {
                Some(self.lexer.names.get_or_add_bytes(&data))
            } else {
                None
            }
        };

        self.next_lexeme();
        name
    }
}
