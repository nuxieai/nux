use crate::records::ast_expr::AstExpr;
use crate::records::parser::Parser;
use crate::scratch::{ScratchCstItem, ScratchItem, ScratchMark};

impl Parser<'_, '_> {
    #[inline(never)]
    fn push_cst_table_constructor_item(
        &mut self,
        indexer_open_position: crate::records::position::Position,
        indexer_close_position: crate::records::position::Position,
        equals_position: crate::records::position::Position,
    ) {
        use crate::records::position::Position;

        let sep = self.table_separator();
        let separator = match sep {
            crate::enums::separator::Separator::Comma => {
                crate::records::cst_expr_table::CstExprTableSeparator::Comma
            }
            crate::enums::separator::Separator::Semicolon => {
                crate::records::cst_expr_table::CstExprTableSeparator::Semicolon
            }
            crate::enums::separator::Separator::Missing => {
                crate::records::cst_expr_table::CstExprTableSeparator::Missing
            }
        };
        let separator_position =
            if separator == crate::records::cst_expr_table::CstExprTableSeparator::Missing {
                Position::missing()
            } else {
                self.lexer.current().location.begin
            };
        self.scratch_cst_item
            .push(crate::records::cst_expr_table::CstExprTableItem {
                indexer_open_position,
                indexer_close_position,
                equals_position,
                separator,
                separator_position,
            });
    }

    #[inline(never)]
    fn parse_table_constructor_record_item(
        &mut self,
        store_cst: bool,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        use crate::records::ast_array::AstArray;
        use crate::records::position::Position;

        let name = self.parse_name("table field")?;

        let equals_position = self.lexer.current().location.begin;
        self.expect_and_consume_char('=', "table field")?;

        let len = unsafe { core::ffi::CStr::from_ptr(name.name.value).to_bytes().len() };
        let name_string = AstArray {
            data: name.name.value as *mut core::ffi::c_char,
            size: len,
        };

        let key = self.alloc(
            crate::methods::ast_expr_constant_string_ast_expr_constant_string::ast_expr_constant_string_ast_expr_constant_string(
                name.location,
                name_string,
                crate::enums::quote_style_ast::QuoteStyle::Unquoted,
            ),
        ) as *mut crate::records::ast_expr::AstExpr;
        let value = self.parse_expr_i32(0)?;

        let func = unsafe {
            crate::rtti::ast_node_as::<crate::records::ast_expr_function::AstExprFunction>(
                value as *mut crate::records::ast_node::AstNode,
            )
        };
        if !func.is_null() {
            unsafe {
                (*func).debugname = name.name;
            }
        }

        self.scratch_item
            .push(crate::records::ast_expr_table::Item {
                kind: crate::records::ast_expr_table::ItemKind::Record,
                key,
                value,
            });

        if store_cst {
            self.push_cst_table_constructor_item(
                Position::missing(),
                Position::missing(),
                equals_position,
            );
        }
        Ok(())
    }

    #[inline(never)]
    fn parse_table_constructor_general_item(
        &mut self,
        store_cst: bool,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        use crate::records::match_lexeme::MatchLexeme;
        use crate::records::position::Position;

        let indexer_open_position = self.lexer.current().location.begin;
        let match_location_bracket = MatchLexeme::new(self.lexer.current());
        self.next_lexeme();

        let key = self.parse_expr_i32(0)?;

        let closing_bracket_found =
            self.expect_match_and_consume(']', &match_location_bracket, false)?;
        let indexer_close_position = if closing_bracket_found {
            self.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let equals_found = self.expect_and_consume_char('=', "table field")?;
        let equals_position = if equals_found {
            self.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let value = self.parse_expr_i32(0)?;

        self.scratch_item
            .push(crate::records::ast_expr_table::Item {
                kind: crate::records::ast_expr_table::ItemKind::General,
                key,
                value,
            });

        if store_cst {
            self.push_cst_table_constructor_item(
                indexer_open_position,
                indexer_close_position,
                equals_position,
            );
        }
        Ok(())
    }

    #[inline(never)]
    fn report_expected_comma_after_table_element(
        &mut self,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        self.report(
            self.lexer.current().location,
            format_args!("Expected ',' after table constructor element"),
        )
    }

    #[inline(never)]
    fn parse_table_constructor_cst(
        &mut self,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        use crate::records::lexeme::Type;
        use crate::records::location::Location;
        use crate::records::match_lexeme::MatchLexeme;
        use crate::records::position::Position;

        let mut guard = self.scratch_guard2::<ScratchItem, ScratchCstItem>();
        let (items, cst_items) = guard.marks();
        let p = guard.parser();

        let start = p.lexer.current().location;
        let match_brace = MatchLexeme::new(p.lexer.current());
        p.expect_and_consume_char('{', "table literal")?;

        while p.lexer.current().r#type != Type(b'}' as i32) {
            if p.lexer.current().r#type == Type(b'[' as i32) {
                p.parse_table_constructor_general_item(true)?;
            } else if p.lexer.current().r#type == Type::Name
                && p.lexer.lookahead().r#type == Type(b'=' as i32)
            {
                p.parse_table_constructor_record_item(true)?;
            } else {
                let expr = p.parse_expr_i32(0)?;
                p.scratch_push(
                    items,
                    crate::records::ast_expr_table::Item {
                        kind: crate::records::ast_expr_table::ItemKind::List,
                        key: core::ptr::null_mut(),
                        value: expr,
                    },
                );
                p.push_cst_table_constructor_item(
                    Position::missing(),
                    Position::missing(),
                    Position::missing(),
                );
            }

            let current_type = p.lexer.current().r#type;
            if current_type == Type(b',' as i32) || current_type == Type(b';' as i32) {
                p.next_lexeme();
            } else if current_type == Type(b'[' as i32) || current_type == Type::Name {
                p.report_expected_comma_after_table_element()?;
            } else if current_type != Type(b'}' as i32) {
                break;
            }
        }

        let mut end = p.lexer.current().location;
        if !p.expect_match_and_consume('}', &match_brace, false)? {
            end = *p.lexer.previous_location();
        }

        let items_array = p.copy_scratch(items);
        let node = p.alloc(
            crate::methods::ast_expr_table_ast_expr_table::ast_expr_table_ast_expr_table(
                Location::new(start.begin, end.end),
                items_array,
            ),
        );

        let cst_items_array = p.copy_scratch(cst_items);
        let cst_node = p.alloc(
            crate::methods::cst_expr_table_cst_expr_table::cst_expr_table_cst_expr_table(
                cst_items_array,
            ),
        );
        p.cst_node_map.try_insert(
            node as *mut crate::records::ast_node::AstNode,
            cst_node as *mut crate::records::cst_node::CstNode,
        );

        Ok(node as *mut AstExpr)
    }

    #[inline(never)]
    fn finish_table_constructor(
        &mut self,
        start: crate::records::location::Location,
        match_brace: crate::records::match_lexeme::MatchLexeme,
        items: ScratchMark<ScratchItem>,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        use crate::records::location::Location;

        let mut end = self.lexer.current().location;
        if !self.expect_match_and_consume('}', &match_brace, false)? {
            end = *self.lexer.previous_location();
        }

        let items_array = self.copy_scratch(items);
        let node = self.alloc(
            crate::methods::ast_expr_table_ast_expr_table::ast_expr_table_ast_expr_table(
                Location::new(start.begin, end.end),
                items_array,
            ),
        );

        Ok(node as *mut AstExpr)
    }

    pub fn parse_table_constructor(
        &mut self,
    ) -> Result<*mut AstExpr, crate::records::parser::ParseAbort> {
        use crate::records::lexeme::Type;
        use crate::records::match_lexeme::MatchLexeme;

        if self.options.store_cst_data {
            return self.parse_table_constructor_cst();
        }

        let mut guard = self.scratch_guard::<ScratchItem>();
        let items = guard.mark();
        let p = guard.parser();
        let start = p.lexer.current().location;
        let match_brace = MatchLexeme::new(p.lexer.current());
        p.expect_and_consume_char('{', "table literal")?;

        while p.lexer.current().r#type != Type(b'}' as i32) {
            if p.lexer.current().r#type == Type(b'[' as i32) {
                p.parse_table_constructor_general_item(false)?;
            } else if p.lexer.current().r#type == Type::Name
                && p.lexer.lookahead().r#type == Type(b'=' as i32)
            {
                p.parse_table_constructor_record_item(false)?;
            } else {
                let expr = p.parse_expr_i32(0)?;
                p.scratch_push(
                    items,
                    crate::records::ast_expr_table::Item {
                        kind: crate::records::ast_expr_table::ItemKind::List,
                        key: core::ptr::null_mut(),
                        value: expr,
                    },
                );
            }

            let current_type = p.lexer.current().r#type;
            if current_type == Type(b',' as i32) || current_type == Type(b';' as i32) {
                p.next_lexeme();
            } else if current_type == Type(b'[' as i32) || current_type == Type::Name {
                p.report_expected_comma_after_table_element()?;
            } else if current_type != Type(b'}' as i32) {
                break;
            }
        }

        p.finish_table_constructor(start, match_brace, items)
    }
}
