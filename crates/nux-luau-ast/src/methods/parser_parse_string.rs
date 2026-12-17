use crate::arena::{AstSlice, ExprId};
use crate::records::ast_expr_constant_string::AstExprConstantString;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use alloc::boxed::Box;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    pub fn parse_string(&mut self) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let location: Location = self.lexer.current().location;

        let style = match self.lexer.current().r#type {
            Type::QuotedString | Type::InterpStringSimple => AstExprConstantString::QuotedSimple,
            Type::RawString => AstExprConstantString::QuotedRaw,
            _ => {
                LUAU_ASSERT!(false);
                AstExprConstantString::QuotedSimple
            }
        };

        let mut full_style = crate::enums::quote_style_cst::QuoteStyle::QuotedDouble;
        let mut block_depth: u32 = 0;

        if self.options.store_cst_data {
            let (fs, bd) = self.extract_string_details();
            full_style = fs;
            block_depth = bd;
        }

        let mut original_string: Box<[u8]> = Box::default();

        Ok(
            if let Some(value) = self.parse_arena_bytes(if self.options.store_cst_data {
                Some(&mut original_string)
            } else {
                None
            }) {
                let node = self
                    .arena
                    .alloc_expr_constant_string(location, value, style);

                if self.options.store_cst_data {
                    self.record_cst_expr_constant_string(
                        node,
                        original_string,
                        full_style,
                        block_depth,
                    );
                }

                node
            } else {
                self.report_expr_error(
                    location,
                    AstSlice::EMPTY,
                    format_args!("String literal contains malformed escape sequence"),
                )?
            },
        )
    }
}
