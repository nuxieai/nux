//! Faithful port of Luau `Lexeme` (`Ast/include/Luau/Lexer.h`).

pub use crate::enums::type_lexer::Type;
use crate::records::location::Location;

/// `Lexeme::QuoteStyle` (`Ast/include/Luau/Lexer.h`) — the delimiter of a quoted
/// string token, returned by `get_quote_style`.
#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuoteStyle {
    Single,
    Double,
}

#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy)]
pub struct Lexeme {
    pub r#type: Type,
    pub location: Location,
    pub(crate) length: u32,
    pub data: LexemeData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LexemeData {
    #[default]
    None,
    Data(*const core::ffi::c_char),
    Name(*const core::ffi::c_char),
    Codepoint(u32),
}

impl LexemeData {
    #[inline]
    pub fn as_data(self) -> *const core::ffi::c_char {
        match self {
            Self::Data(p) => p,
            _ => core::ptr::null(),
        }
    }

    #[inline]
    pub fn as_name(self) -> *const core::ffi::c_char {
        match self {
            Self::Name(p) => p,
            _ => core::ptr::null(),
        }
    }

    #[inline]
    pub fn as_codepoint(self) -> u32 {
        match self {
            Self::Codepoint(cp) => cp,
            _ => 0,
        }
    }
}
