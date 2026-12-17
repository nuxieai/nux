use crate::arena::{AstSlice, TypeId, TypePackId};
use crate::functions::is_type_follow::is_type_follow;
use crate::functions::should_parse_type_pack::should_parse_type_pack;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::ast_type_pack::AstTypePackKind;
use crate::records::lexeme::Type;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchMark, ScratchPosition, ScratchTypeOrPack};

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_type_param_open_paren(
        &mut self,
    ) -> Result<AstTypeOrPack, crate::records::parser::ParseAbort> {
        let begin_loc = self.lexer.current().location;
        let mut type_ = TypeId::NONE;
        let mut type_pack = TypePackId::NONE;
        let c = self.lexer.current().r#type;

        if c != Type::Char_PIPE && c != Type::Char_AMPERSAND {
            let type_or_type_pack = self.parse_simple_type(true, false)?;
            type_ = type_or_type_pack.type_id();
            type_pack = type_or_type_pack.type_pack_id();
        }

        if type_pack.is_some() {
            let single_explicit = self.arena.type_pack(type_pack).and_then(|pack| {
                let AstTypePackKind::Explicit(explicit) = &pack.kind else {
                    return None;
                };
                if explicit.type_list.tail_type.is_some() {
                    return None;
                }
                let types = self.arena.types(explicit.type_list.types);
                if types.len() == 1 {
                    types.first().copied()
                } else {
                    None
                }
            });
            if let Some(parenthesized_type) =
                single_explicit.filter(|_| is_type_follow(self.lexer.current().r#type))
            {
                let parenthesized_loc = self.arena.type_location(parenthesized_type);
                let type_group = self
                    .arena
                    .alloc_type_group(parenthesized_loc, parenthesized_type);

                if self.options.store_cst_data {
                    self.record_cst_type_group_from_pack(type_pack, type_group);
                }

                Ok(AstTypeOrPack::Type(
                    self.parse_type_suffix(type_group, &begin_loc)?,
                ))
            } else {
                Ok(AstTypeOrPack::Pack(type_pack))
            }
        } else {
            Ok(AstTypeOrPack::Type(
                self.parse_type_suffix(type_, &begin_loc)?,
            ))
        }
    }

    pub(crate) fn parse_type_params(
        &mut self,
        opening_position: Option<&mut Position>,
        comma_positions: Option<ScratchMark<ScratchPosition>>,
        closing_position: Option<&mut Position>,
    ) -> Result<AstSlice<AstTypeOrPack>, crate::records::parser::ParseAbort> {
        let mut guard = self.scratch_guard::<ScratchTypeOrPack>();
        let parameters = guard.mark();
        let p = guard.parser();

        if p.lexer.current().r#type == Type::Less {
            let begin = *p.lexer.current();
            if let Some(pos) = opening_position {
                *pos = begin.location.begin;
            }
            p.next_lexeme();

            loop {
                if should_parse_type_pack(&mut p.lexer) {
                    let type_pack = p.parse_type_pack()?;
                    p.scratch_push(parameters, AstTypeOrPack::Pack(type_pack));
                } else if p.lexer.current().r#type == Type::Char_OPEN {
                    let param = p.parse_type_param_open_paren()?;
                    p.scratch_push(parameters, param);
                } else if p.lexer.current().r#type == Type::Greater
                    && p.scratch_is_empty(parameters)
                {
                    break;
                } else {
                    let ty = p.parse_type_bool(false)?;
                    p.scratch_push(parameters, AstTypeOrPack::Type(ty));
                }

                if p.lexer.current().r#type == Type::Char_COMMA {
                    if let Some(commas) = comma_positions {
                        let pos = p.lexer.current().location.begin;
                        p.scratch_push(commas, pos);
                    }
                    p.next_lexeme();
                } else {
                    break;
                }
            }

            let closing_bracket_found =
                p.expect_match_and_consume('>', &MatchLexeme::new(&begin), false)?;
            if let Some(pos) = closing_position {
                if closing_bracket_found {
                    *pos = p.lexer.previous_location().begin;
                }
            }
        }

        Ok(p.copy_scratch_type_or_packs(parameters))
    }
}
