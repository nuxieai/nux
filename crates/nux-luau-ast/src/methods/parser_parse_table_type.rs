use crate::enums::ast_table_access::AstTableAccess;
use crate::records::ast_array::AstArray;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;
use crate::records::ast_table_indexer::AstTableIndexer;
use crate::records::ast_table_prop::AstTableProp;
use crate::records::ast_type::AstType;
use crate::records::ast_type_reference::AstTypeReference;
use crate::records::ast_type_table::AstTypeTable;
use crate::records::cst_expr_constant_string::CstExprConstantString;
use crate::records::cst_node::CstNode;
use crate::records::cst_type_table::{CstTypeTable, CstTypeTable_Item, CstTypeTable_Item_Kind};
use crate::records::lexeme::{Lexeme, Type};
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::records::temp_vector::TempVector;

impl Parser {
    #[inline(never)]
    fn parse_table_type_access(&mut self) -> (AstTableAccess, Option<Location>) {
        if self.lexer.current().r#type == Type::Name
            && self.lexer.lookahead().r#type != Type(':' as i32)
        {
            let current_name = self.lexer.current().data.as_name();
            if AstName::ast_name_c_char(current_name).operator_eq_c_char(c"read".as_ptr()) {
                let loc = Some(self.lexer.current().location);
                self.next_lexeme();
                return (AstTableAccess::Read, loc);
            } else if AstName::ast_name_c_char(current_name).operator_eq_c_char(c"write".as_ptr()) {
                let loc = Some(self.lexer.current().location);
                self.next_lexeme();
                return (AstTableAccess::Write, loc);
            }
        }
        (AstTableAccess::ReadWrite, None)
    }

    #[inline(never)]
    fn finish_array_table_type(
        &mut self,
        start: Location,
        match_brace: MatchLexeme,
        access: AstTableAccess,
        access_location: Option<Location>,
        elem_type: *mut AstType,
    ) -> Result<*mut AstType, crate::records::parser::ParseAbort> {
        let null_type_location = Location::with_length(start.begin, 0);
        let index = {
            let __alloc_val = AstTypeReference::new(
                null_type_location,
                None,
                self.name_number,
                None,
                null_type_location,
                false,
                AstArray::default(),
                core::ptr::null_mut(),
            );
            self.alloc(__alloc_val)
        } as *mut AstType;
        let type_loc = unsafe { (*elem_type).base.location };
        let indexer = self.alloc(AstTableIndexer {
            index_type: index,
            result_type: elem_type,
            location: type_loc,
            access,
            access_location,
        });

        let mut end = self.lexer.current().location;
        if !self.expect_match_and_consume('}', &match_brace, true)? {
            end = *self.lexer.previous_location();
        }

        let node = self.alloc(AstTypeTable::new(
            Location::new(start.begin, end.end),
            AstArray::default(),
            indexer,
        ));
        if self.options.store_cst_data {
            let cst_node = self.alloc(CstTypeTable::new(AstArray::default(), true));
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }
        Ok(node as *mut AstType)
    }

    #[inline(never)]
    fn table_type_cst_separator(
        &mut self,
    ) -> (crate::records::cst_expr_table::Separator, Position) {
        let sep = self.table_separator();
        let separator = match sep {
            crate::enums::separator::Separator::Comma => {
                crate::records::cst_expr_table::Separator::Comma
            }
            crate::enums::separator::Separator::Semicolon => {
                crate::records::cst_expr_table::Separator::Semicolon
            }
            crate::enums::separator::Separator::Missing => {
                crate::records::cst_expr_table::Separator::Missing
            }
        };
        let separator_position = if separator != crate::records::cst_expr_table::Separator::Missing
        {
            self.lexer.current().location.begin
        } else {
            Position::missing()
        };
        (separator, separator_position)
    }

    #[inline(never)]
    fn parse_table_type_string_prop(
        &mut self,
        begin: Lexeme,
        access: AstTableAccess,
        access_location: Option<Location>,
        props: &mut TempVector<'_, AstTableProp>,
        cst_items: &mut TempVector<'_, CstTypeTable_Item>,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        let mut style = crate::enums::quote_style_cst::QuoteStyle::QuotedDouble;
        let mut block_depth = 0;
        if self.options.store_cst_data {
            let (s, bd) = self.extract_string_details();
            style = s;
            block_depth = bd;
        }

        let string_position = self.lexer.current().location.begin;
        let mut source_string = AstArray::default();
        let chars = self.parse_char_array(if self.options.store_cst_data {
            Some(&mut source_string)
        } else {
            None
        });

        let begin_match = Lexeme::new(begin.location, begin.r#type);
        let closing_bracket_found =
            self.expect_match_and_consume(']', &MatchLexeme::new(&begin_match), false)?;
        let indexer_close_position = if closing_bracket_found {
            self.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let colon_found = self.expect_and_consume_char(':', "table field")?;
        let colon_position = if colon_found {
            self.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let r#type = self.parse_type_bool(false)?;

        // since AstName contains a char*, it can't contain null
        let mut contains_null = false;
        if let Some(ref c) = chars {
            for &ch in c.as_slice() {
                if ch == 0 {
                    contains_null = true;
                    break;
                }
            }
        }

        if let Some(chars_unwrapped) = chars.filter(|_| !contains_null) {
            props.push_back(AstTableProp {
                name: AstName {
                    value: chars_unwrapped.data,
                },
                location: begin.location,
                r#type,
                access,
                access_location,
            });
            if self.options.store_cst_data {
                let (separator, separator_position) = self.table_type_cst_separator();
                let string_info = self.alloc(CstExprConstantString {
                    base: CstNode {
                        class_index:
                            <CstExprConstantString as crate::rtti::CstNodeClass>::CLASS_INDEX,
                    },
                    source_string,
                    quote_style: style,
                    block_depth,
                });
                cst_items.push_back(CstTypeTable_Item {
                    kind: CstTypeTable_Item_Kind::StringProperty,
                    indexer_open_position: begin.location.begin,
                    indexer_close_position,
                    colon_position,
                    separator,
                    separator_position,
                    string_info,
                    string_position,
                });
            }
        } else {
            self.report_location_c_char_item(
                begin.location,
                format_args!("String literal contains malformed escape sequence or \\0"),
            )?;
        }
        Ok(())
    }

    #[inline(never)]
    fn parse_table_type_bracket_indexer(
        &mut self,
        begin: Lexeme,
        access: AstTableAccess,
        access_location: Option<Location>,
        indexer: &mut *mut AstTableIndexer,
        cst_items: &mut TempVector<'_, CstTypeTable_Item>,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        if !(*indexer).is_null() {
            let table_indexer_result = self.parse_table_indexer(access, access_location, begin)?;
            let bad_indexer = table_indexer_result.node;
            self.report_location_c_char_item(
                unsafe { (*bad_indexer).location },
                format_args!("Cannot have more than one table indexer"),
            )?;
        } else {
            let table_indexer_result = self.parse_table_indexer(access, access_location, begin)?;
            *indexer = table_indexer_result.node;
            if self.options.store_cst_data {
                let (separator, separator_position) = self.table_type_cst_separator();
                cst_items.push_back(CstTypeTable_Item {
                    kind: CstTypeTable_Item_Kind::Indexer,
                    indexer_open_position: table_indexer_result.indexer_open_position,
                    indexer_close_position: table_indexer_result.indexer_close_position,
                    colon_position: table_indexer_result.colon_position,
                    separator,
                    separator_position,
                    string_info: core::ptr::null_mut(),
                    string_position: Position::missing(),
                });
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn parse_table_type_named_prop(
        &mut self,
        in_declaration_context: bool,
        access: AstTableAccess,
        access_location: Option<Location>,
        props: &mut TempVector<'_, AstTableProp>,
        cst_items: &mut TempVector<'_, CstTypeTable_Item>,
    ) -> Result<bool, crate::records::parser::ParseAbort> {
        let name = self.parse_name_opt("table field")?;
        let Some(name_unwrapped) = name else {
            return Ok(false);
        };

        let colon_found = self.expect_and_consume_char(':', "table field")?;
        let colon_position = if colon_found {
            self.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let r#type = self.parse_type_bool(in_declaration_context)?;

        props.push_back(AstTableProp {
            name: name_unwrapped.name,
            location: name_unwrapped.location,
            r#type,
            access,
            access_location,
        });

        if self.options.store_cst_data {
            let (separator, separator_position) = self.table_type_cst_separator();
            cst_items.push_back(CstTypeTable_Item {
                kind: CstTypeTable_Item_Kind::Property,
                indexer_open_position: Position::missing(),
                indexer_close_position: Position::missing(),
                colon_position,
                separator,
                separator_position,
                string_info: core::ptr::null_mut(),
                string_position: Position::missing(),
            });
        }
        Ok(true)
    }

    #[inline(never)]
    fn parse_table_type_entries(
        &mut self,
        in_declaration_context: bool,
        start: Location,
        match_brace: MatchLexeme,
        mut first_access: Option<(AstTableAccess, Option<Location>)>,
    ) -> Result<*mut AstType, crate::records::parser::ParseAbort> {
        let mut props = TempVector::new(&mut self.scratch_table_type_props);
        let mut cst_items = TempVector::new(&mut self.scratch_cst_table_type_props);
        let mut indexer: *mut AstTableIndexer = core::ptr::null_mut();

        while first_access.is_some() || self.lexer.current().r#type != Type('}' as i32) {
            let (access, access_location) = match first_access.take() {
                Some(parsed) => parsed,
                None => self.parse_table_type_access(),
            };

            if self.lexer.current().r#type == Type('[' as i32) {
                let begin = *self.lexer.current();
                self.next_lexeme(); // [

                if (self.lexer.current().r#type == Type::RawString
                    || self.lexer.current().r#type == Type::QuotedString)
                    && self.lexer.lookahead().r#type == Type(']' as i32)
                {
                    self.parse_table_type_string_prop(
                        begin,
                        access,
                        access_location,
                        &mut props,
                        &mut cst_items,
                    )?;
                } else {
                    self.parse_table_type_bracket_indexer(
                        begin,
                        access,
                        access_location,
                        &mut indexer,
                        &mut cst_items,
                    )?;
                }
            } else if props.empty()
                && indexer.is_null()
                && !(self.lexer.current().r#type == Type::Name
                    && self.lexer.lookahead().r#type == Type(':' as i32))
            {
                let elem_type = self.parse_type_bool(false)?;
                return self.finish_array_table_type(
                    start,
                    match_brace,
                    access,
                    access_location,
                    elem_type,
                );
            } else if !self.parse_table_type_named_prop(
                in_declaration_context,
                access,
                access_location,
                &mut props,
                &mut cst_items,
            )? {
                break;
            }

            if self.lexer.current().r#type == Type(',' as i32)
                || self.lexer.current().r#type == Type(';' as i32)
            {
                self.next_lexeme();
            } else if self.lexer.current().r#type != Type('}' as i32) {
                break;
            }
        }

        let mut end = self.lexer.current().location;
        if !self.expect_match_and_consume('}', &match_brace, true)? {
            end = *self.lexer.previous_location();
        }

        let props_array = self.copy_temp_vector_t(&props);
        let node = self.alloc(AstTypeTable::new(
            Location::new(start.begin, end.end),
            props_array,
            indexer,
        ));

        if self.options.store_cst_data {
            let cst_items_array = self.copy_temp_vector_t(&cst_items);
            let cst_node = self.alloc(CstTypeTable::new(cst_items_array, false));
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }

        Ok(node as *mut AstType)
    }

    pub fn parse_table_type(
        &mut self,
        in_declaration_context: bool,
    ) -> Result<*mut AstType, crate::records::parser::ParseAbort> {
        self.increment_recursion_counter("type annotation")?;

        let start = self.lexer.current().location;
        let match_brace = MatchLexeme::new(self.lexer.current());
        self.expect_and_consume_char('{', "table type")?;

        if self.lexer.current().r#type != Type('}' as i32) {
            let (access, access_location) = self.parse_table_type_access();
            let cur = self.lexer.current().r#type;
            if cur != Type('[' as i32)
                && !(cur == Type::Name && self.lexer.lookahead().r#type == Type(':' as i32))
            {
                let elem_type = self.parse_type_bool(false)?;
                return self.finish_array_table_type(
                    start,
                    match_brace,
                    access,
                    access_location,
                    elem_type,
                );
            }
            return self.parse_table_type_entries(
                in_declaration_context,
                start,
                match_brace,
                Some((access, access_location)),
            );
        }

        self.parse_table_type_entries(in_declaration_context, start, match_brace, None)
    }
}
