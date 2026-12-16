//! `std::pair<AstName, Lexeme::Type> Lexer::read_name()` — Ast/src/Lexer.cpp:705.

use crate::functions::is_alpha::is_alpha;
use crate::functions::is_digit_lexer::is_digit;
use crate::records::ast_name::AstName;
use crate::records::lexeme::Type;
use crate::records::lexer::Lexer;
use nux_luau_common::LUAU_ASSERT;

impl Lexer<'_, '_> {
    pub(crate) fn read_name(&mut self) -> (AstName, Type) {
        LUAU_ASSERT!(is_alpha(self.peekch()) || self.peekch() == '_' || self.peekch() == '@');

        let start_offset = self.offset;

        loop {
            self.consume();
            if !(is_alpha(self.peekch()) || is_digit(self.peekch()) || self.peekch() == '_') {
                break;
            }
        }

        let Some(slice) = self
            .buffer
            .get(start_offset as usize..self.offset as usize)
            .filter(|s| !s.is_empty())
        else {
            return (AstName::new(), Type::Name);
        };

        if self.read_names {
            self.names
                .get_or_add_with_type(slice.as_ptr() as *const core::ffi::c_char, slice.len())
        } else {
            self.names
                .get_with_type(slice.as_ptr() as *const core::ffi::c_char, slice.len())
        }
    }
}
