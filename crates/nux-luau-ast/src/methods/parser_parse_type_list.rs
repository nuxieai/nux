//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:2424:parseTypeList`
//!
//! Faithful port of `Parser::parseTypeList` — a comma-separated list of types,
//! optionally with `name:` argument labels (which back-fill empty name slots for
//! earlier unlabelled entries). Returns a trailing `AstTypePack*` when the list
//! ends in a `...`/named pack, else null. `result`/`result_names` and the
//! optional comma / name-colon position scratch marks are filled in place for
//! the caller.

use crate::functions::should_parse_type_pack::should_parse_type_pack;
use crate::records::ast_name::AstName;
use crate::records::ast_type_pack::AstTypePack;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{
    ScratchMark, ScratchOptArgName, ScratchPosition, ScratchPosition2, ScratchType,
};
use crate::type_aliases::ast_argument_name::AstArgumentName;

impl Parser<'_, '_> {
    pub(crate) fn parse_type_list(
        &mut self,
        result: ScratchMark<ScratchType>,
        result_names: ScratchMark<ScratchOptArgName>,
        comma_positions: Option<ScratchMark<ScratchPosition>>,
        name_colon_positions: Option<ScratchMark<ScratchPosition2>>,
    ) -> Result<*mut AstTypePack, crate::records::parser::ParseAbort> {
        loop {
            if should_parse_type_pack(&mut self.lexer) {
                return self.parse_type_pack();
            }

            if self.lexer.current().r#type == Type::Name
                && self.lexer.lookahead().r#type == Type(b':' as i32)
            {
                let result_len = self.scratch_len(result);
                // Fill in previous argument names with empty slots
                while self.scratch_len(result_names) < result_len {
                    self.scratch_push(result_names, None);
                }
                if let Some(name_colons) = name_colon_positions {
                    while self.scratch_len(name_colons) < result_len {
                        self.scratch_push(name_colons, Position::missing());
                    }
                }

                let arg_name: AstArgumentName = (
                    AstName {
                        value: self.lexer.current().data.as_name(),
                    },
                    self.lexer.current().location,
                );
                self.scratch_push(result_names, Some(arg_name));
                self.next_lexeme();

                if let Some(name_colons) = name_colon_positions {
                    let begin = self.lexer.current().location.begin;
                    self.scratch_push(name_colons, begin);
                }
                self.expect_and_consume_char(':', "")?;
            } else if !self.scratch_is_empty(result_names) {
                // If we have a type with named arguments, provide elements for all types
                self.scratch_push(result_names, None);
                if let Some(name_colons) = name_colon_positions {
                    self.scratch_push(name_colons, Position::missing());
                }
            }

            let ty = self.parse_type_bool(false)?;
            self.scratch_push(result, ty);
            if self.lexer.current().r#type != Type(b',' as i32) {
                break;
            }

            if let Some(commas) = comma_positions {
                let begin = self.lexer.current().location.begin;
                self.scratch_push(commas, begin);
            }
            self.next_lexeme();

            if self.lexer.current().r#type == Type(b')' as i32) {
                let loc = self.lexer.current().location;
                self.report(
                    loc,
                    format_args!("Expected type after ',' but got ')' instead"),
                )?;
                break;
            }
        }

        Ok(core::ptr::null_mut())
    }
}
