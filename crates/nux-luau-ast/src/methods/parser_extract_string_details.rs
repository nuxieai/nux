use crate::enums::quote_style_cst::QuoteStyle;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    pub fn extract_string_details(&mut self) -> (QuoteStyle, u32) {
        let mut style: QuoteStyle = QuoteStyle::QuotedDouble;
        let mut block_depth: u32 = 0;

        let source = self.lexer.source();
        let current = self.lexer.current();

        match current.r#type {
            Type::QuotedString => {
                style = if current.get_quote_style(source)
                    == crate::records::lexeme::QuoteStyle::Double
                {
                    QuoteStyle::QuotedDouble
                } else {
                    QuoteStyle::QuotedSingle
                };
            }
            Type::InterpStringSimple => {
                style = QuoteStyle::QuotedInterp;
            }
            Type::RawString => {
                style = QuoteStyle::QuotedRaw;
                block_depth = current.get_block_depth(source);
            }
            _ => {
                LUAU_ASSERT!(false);
            }
        }

        (style, block_depth)
    }
}
