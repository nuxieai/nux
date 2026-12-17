use crate::arena::{AstSlice, ExprId};
use crate::enums::constant_number_parse_result::ConstantNumberParseResult;
use crate::functions::parse_double::parse_double;
use crate::functions::parse_integer_64::parse_integer_64;
use crate::records::parser::Parser;
use alloc::boxed::Box;
use nux_luau_common::FFlag;

impl Parser<'_, '_> {
    pub fn parse_number(&mut self) -> Result<ExprId, crate::records::parser::ParseAbort> {
        let current = *self.lexer.current();
        let start = current.location;
        let bytes = current.data_bytes(self.lexer.source()).unwrap_or(&[]);

        self.scratch_data.clear();
        self.scratch_data.extend_from_slice(bytes);

        let source_data: Box<[u8]> = if self.options.store_cst_data {
            bytes.to_vec().into_boxed_slice()
        } else {
            Box::default()
        };

        // Remove all internal _
        if self.scratch_data.contains(&b'_') {
            self.scratch_data.retain(|&b| b != b'_');
        }

        Ok(
            if FFlag::LuauIntegerType2.get() && self.scratch_data.ends_with(b"i") {
                let mut value: i64 = 0;
                let num_str = core::str::from_utf8(&self.scratch_data).unwrap_or("");
                let result: ConstantNumberParseResult =
                    if num_str.starts_with("0x") || num_str.starts_with("0X") {
                        parse_integer_64(&mut value, num_str, 16)
                    } else if let Some(bin_str) = num_str
                        .strip_prefix("0b")
                        .or_else(|| num_str.strip_prefix("0B"))
                    {
                        parse_integer_64(&mut value, bin_str, 2)
                    } else {
                        parse_integer_64(&mut value, num_str, 10)
                    };

                self.next_lexeme();

                if result == ConstantNumberParseResult::Malformed {
                    return self.report_expr_error(
                        start,
                        AstSlice::EMPTY,
                        format_args!("Malformed integer"),
                    );
                }

                if result != ConstantNumberParseResult::Ok {
                    return self.report_expr_error(
                        start,
                        AstSlice::EMPTY,
                        format_args!("Integer overflow"),
                    );
                }

                let node = self.arena.alloc_expr_constant_integer(start, value, result);

                if self.options.store_cst_data {
                    self.record_cst_expr_constant_integer(node, source_data);
                }

                node
            } else {
                let mut value: f64 = 0.0;
                let num_str = core::str::from_utf8(&self.scratch_data).unwrap_or("");
                let result = parse_double(&mut value, num_str);

                self.next_lexeme();

                if result == ConstantNumberParseResult::Malformed {
                    return self.report_expr_error(
                        start,
                        AstSlice::EMPTY,
                        format_args!("Malformed number"),
                    );
                }

                let node = self.arena.alloc_expr_constant_number(start, value, result);

                if self.options.store_cst_data {
                    self.record_cst_expr_constant_number(node, source_data);
                }

                node
            },
        )
    }
}
