use crate::records::ast_array::AstArray;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;
use alloc::boxed::Box;
use core::ffi::c_char;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    pub(crate) fn parse_char_array(
        &mut self,
        original_string: Option<&mut Box<[u8]>>,
    ) -> Option<AstArray<c_char>> {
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
        let Some(value) = self.copy_fixed_string_bytes(bytes, quoted) else {
            self.next_lexeme();
            return None;
        };

        self.next_lexeme();
        Some(value)
    }
}

#[allow(non_snake_case)]
pub fn parser_parse_char_array(
    this: &mut Parser<'_, '_>,
    original_string: Option<&mut Box<[u8]>>,
) -> Option<AstArray<c_char>> {
    this.parse_char_array(original_string)
}
