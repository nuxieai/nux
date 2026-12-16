//! Faithful port of Luau `Lexeme` (`Ast/include/Luau/Lexer.h`).

pub use crate::enums::type_lexer::Type;
use crate::records::ast_name::AstName;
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
    /// Byte offset into the lexer's source buffer (`&[u8]`).
    Data(u32),
    Name(AstName),
    Codepoint(u32),
}

impl LexemeData {
    #[inline]
    pub fn as_data_offset(self) -> Option<u32> {
        match self {
            Self::Data(offset) => Some(offset),
            _ => None,
        }
    }

    #[inline]
    pub fn as_name(self) -> AstName {
        match self {
            Self::Name(name) => name,
            _ => AstName::NONE,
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

impl Lexeme {
    /// Returns the raw payload byte slice for a data-bearing lexeme (string,
    /// number, comment, etc.) from the lexer's source buffer, or `None` if
    /// this lexeme does not carry a `Data` offset or falls outside `source`.
    #[inline]
    pub fn data_bytes<'a>(&self, source: &'a [u8]) -> Option<&'a [u8]> {
        let start = self.data.as_data_offset()? as usize;
        let end = start.checked_add(self.length as usize)?;
        source.get(start..end)
    }
}
