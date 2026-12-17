use crate::arena::{AstSlice, GenericTypeId, GenericTypePackId, TypeId, TypePackId};
use crate::records::ast_generic_type::AstGenericType;
use crate::records::ast_generic_type_pack::AstGenericTypePack;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchGenericTypePacks, ScratchGenericTypes, ScratchMark, ScratchPosition};

impl Parser<'_, '_> {
    pub(crate) fn parse_generic_type_list(
        &mut self,
        with_default_values: bool,
        open_position: Option<&mut Position>,
        comma_positions: Option<ScratchMark<ScratchPosition>>,
        close_position: Option<&mut Position>,
    ) -> Result<
        (AstSlice<GenericTypeId>, AstSlice<GenericTypePackId>),
        crate::records::parser::ParseAbort,
    > {
        let mut guard = self.scratch_guard2::<ScratchGenericTypes, ScratchGenericTypePacks>();
        let (names, name_packs) = guard.marks();
        let p = guard.parser();

        if p.lexer.current().r#type == crate::records::lexeme::Type::Less {
            let begin = *p.lexer.current();
            // C++ saves `Lexeme begin = lexer.current()` (the `<`) and later passes
            // MatchLexeme(begin) to expectMatchAndConsume('>'). The port passed
            // MatchLexeme::missing() instead, whose position is {MAX,MAX} -> the
            // "to close '<' at column N" message did `MAX + 1` and overflow-panicked.
            let begin_match = crate::records::match_lexeme::MatchLexeme::new(&begin);
            if let Some(open_position) = open_position {
                *open_position = begin.location.begin;
            }
            p.next_lexeme();

            let mut seen_pack = false;
            let mut seen_default = false;

            loop {
                let name_location = p.lexer.current().location;
                // C++ `parseName()` here passes NO context (nullptr default), so the
                // error is "Expected identifier, got X" — not "...when parsing
                // generic type parameter". Pass "" to match.
                let name = p.parse_name("")?;
                if p.lexer.current().r#type == crate::records::lexeme::Type::Dot3 || seen_pack {
                    seen_pack = true;

                    let mut ellipsis_position = Position::missing();
                    if p.lexer.current().r#type != crate::records::lexeme::Type::Dot3 {
                        let loc = p.lexer.current().location;
                        p.report(
                            loc,
                            format_args!("Generic types come before generic type packs"),
                        )?;
                    } else {
                        ellipsis_position = p.lexer.current().location.begin;
                        p.next_lexeme();
                    }

                    if with_default_values
                        && p.lexer.current().r#type == crate::records::lexeme::Type::Operator
                    {
                        seen_default = true;
                        let equals_position = p.lexer.current().location.begin;
                        p.next_lexeme();

                        if crate::functions::should_parse_type_pack::should_parse_type_pack(
                            &mut p.lexer,
                        ) {
                            let type_pack = p.parse_type_pack()?;

                            let node = p.arena.alloc_generic_type_pack(AstGenericTypePack::new(
                                name_location,
                                name.name,
                                type_pack,
                            ));
                            if p.options.store_cst_data {
                                p.record_cst_generic_type_pack(
                                    node,
                                    ellipsis_position,
                                    equals_position,
                                );
                            }
                            p.scratch_push(name_packs, node);
                        } else {
                            let type_or_pack = p.parse_simple_type_or_pack()?;
                            let ty = type_or_pack.type_id();
                            let type_pack = type_or_pack.type_pack_id();

                            if ty.is_some() {
                                let loc = p.arena.type_location(ty);
                                p.report(
                                    loc,
                                    format_args!("Expected type pack after '=', got type"),
                                )?;
                            }

                            let node = p.arena.alloc_generic_type_pack(AstGenericTypePack::new(
                                name_location,
                                name.name,
                                type_pack,
                            ));
                            if p.options.store_cst_data {
                                p.record_cst_generic_type_pack(
                                    node,
                                    ellipsis_position,
                                    equals_position,
                                );
                            }
                            p.scratch_push(name_packs, node);
                        }
                    } else {
                        if seen_default {
                            let loc = p.lexer.current().location;
                            p.report_location_c_char_item(
                                loc,
                                format_args!("Expected default type pack after type pack name"),
                            )?;
                        }

                        let node = p.arena.alloc_generic_type_pack(AstGenericTypePack::new(
                            name_location,
                            name.name,
                            TypePackId::NONE,
                        ));
                        if p.options.store_cst_data {
                            p.record_cst_generic_type_pack(
                                node,
                                ellipsis_position,
                                Position::missing(),
                            );
                        }
                        p.scratch_push(name_packs, node);
                    }
                } else if with_default_values
                    && p.lexer.current().r#type == crate::records::lexeme::Type::Operator
                {
                    seen_default = true;
                    let equals_position = p.lexer.current().location.begin;
                    p.next_lexeme();

                    let default_type = p.parse_type_bool(false)?;

                    let node = p.arena.alloc_generic_type(AstGenericType::new(
                        name_location,
                        name.name,
                        default_type,
                    ));
                    if p.options.store_cst_data {
                        p.record_cst_generic_type(node, equals_position);
                    }
                    p.scratch_push(names, node);
                } else {
                    if seen_default {
                        let loc = p.lexer.current().location;
                        p.report_location_c_char_item(
                            loc,
                            format_args!("Expected default type after type name"),
                        )?;
                    }

                    let node = p.arena.alloc_generic_type(AstGenericType::new(
                        name_location,
                        name.name,
                        TypeId::NONE,
                    ));
                    if p.options.store_cst_data {
                        p.record_cst_generic_type(node, Position::missing());
                    }
                    p.scratch_push(names, node);
                }

                if p.lexer.current().r#type == crate::records::lexeme::Type::Comma {
                    if let Some(commas) = comma_positions {
                        let pos = p.lexer.current().location.begin;
                        p.scratch_push(commas, pos);
                    }
                    p.next_lexeme();

                    if p.lexer.current().r#type == crate::records::lexeme::Type::Greater {
                        let loc = p.lexer.current().location;
                        p.report_location_c_char_item(
                            loc,
                            format_args!("Expected type after ',' but got '>' instead"),
                        )?;
                        break;
                    }
                } else {
                    break;
                }
            }

            let closing_bracket_found = p.expect_match_and_consume('>', &begin_match, false)?;
            if let Some(close_position) = close_position {
                if closing_bracket_found {
                    *close_position = p.lexer.previous_location().begin;
                }
            }
        }

        let generics = p.copy_scratch_generic_types(names);
        let generic_packs = p.copy_scratch_generic_type_packs(name_packs);
        Ok((generics, generic_packs))
    }
}
