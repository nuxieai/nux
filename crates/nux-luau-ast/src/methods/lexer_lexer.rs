//! `Lexer::Lexer(const char* buffer, size_t buffer_size, AstNameTable& names, Position startPosition)`
//! — Ast/src/Lexer.cpp:346.

use crate::records::ast_name_table::AstNameTable;
use crate::records::lexeme::{Lexeme, Type};
use crate::records::lexer::Lexer;
use crate::records::location::Location;
use crate::records::position::Position;

impl<'src, 'names> Lexer<'src, 'names> {
    pub fn new(
        buffer: &'src [u8],
        names: &'names mut AstNameTable,
        start_position: Position,
    ) -> Lexer<'src, 'names> {
        // Cap the slice to `u32::MAX` bytes so `self.offset: u32` and
        // `Lexeme` byte offsets/lengths can never saturate or overflow.
        let buffer = buffer.get(..u32::MAX as usize).unwrap_or(buffer);
        Lexer {
            buffer,
            offset: 0,
            line: start_position.line,
            // `lineOffset(0u - startPosition.column)` — wrapping so that
            // `position()` reports `offset - lineOffset` == the start column.
            line_offset: 0u32.wrapping_sub(start_position.column),
            lexeme: Lexeme::new(
                Location::with_length(
                    Position {
                        line: start_position.line,
                        column: start_position.column,
                    },
                    0,
                ),
                Type::Eof,
            ),
            prev_location: Location::default(),
            names,
            skip_comments: false,
            read_names: true,
            brace_stack: alloc::vec::Vec::new(),
        }
    }
}
