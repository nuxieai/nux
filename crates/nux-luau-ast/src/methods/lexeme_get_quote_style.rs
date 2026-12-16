use crate::records::lexeme::Lexeme;
use nux_luau_common::LUAU_ASSERT;

impl Lexeme {
    pub fn get_quote_style(&self, source: &[u8]) -> crate::records::lexeme::QuoteStyle {
        LUAU_ASSERT!(self.r#type == crate::records::lexeme::Type::QuotedString);

        // If we have a well-formed string, we are guaranteed to see a closing delimiter after the string
        let Some(offset) = self.data.as_data_offset() else {
            LUAU_ASSERT!(false);
            return crate::records::lexeme::QuoteStyle::Double;
        };

        let closing_idx = (offset as usize).saturating_add(self.length as usize);
        let quote = source.get(closing_idx).copied().unwrap_or(0);
        if quote == b'\'' {
            return crate::records::lexeme::QuoteStyle::Single;
        } else if quote == b'"' {
            return crate::records::lexeme::QuoteStyle::Double;
        }

        LUAU_ASSERT!(false);
        crate::records::lexeme::QuoteStyle::Double // unreachable, but required due to compiler warning
    }
}
