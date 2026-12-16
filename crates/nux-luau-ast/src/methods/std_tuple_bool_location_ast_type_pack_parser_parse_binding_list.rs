use crate::records::ast_array::AstArray;
use crate::records::ast_type_pack::AstTypePack;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchBinding, ScratchMark, ScratchPosition};

impl Parser<'_, '_> {
    pub(crate) fn parse_binding_list(
        &mut self,
        result: ScratchMark<ScratchBinding>,
        allow_dot_3: bool,
        comma_positions: Option<&mut AstArray<Position>>,
        initial_comma_position: Option<Position>,
        vararg_annotation_colon_position: Option<&mut Position>,
        is_const: bool,
    ) -> Result<(bool, Location, *mut AstTypePack), crate::records::parser::ParseAbort> {
        let mut guard = self.scratch_guard::<ScratchPosition>();
        let local_comma_positions = guard.mark();
        let p = guard.parser();

        if comma_positions.is_some() {
            if let Some(initial_pos) = initial_comma_position {
                p.scratch_push(local_comma_positions, initial_pos);
            }
        }

        loop {
            if p.lexer.current().r#type == crate::records::lexeme::Type::Dot3 && allow_dot_3 {
                let vararg_location = p.lexer.current().location;
                p.next_lexeme();

                let mut tail_annotation: *mut AstTypePack = core::ptr::null_mut();
                if p.lexer.current().r#type == crate::records::lexeme::Type::Colon {
                    if let Some(colon_pos) = vararg_annotation_colon_position {
                        *colon_pos = p.lexer.current().location.begin;
                    }

                    p.next_lexeme();
                    tail_annotation = p.parse_variadic_argument_type_pack()?;
                }

                if let Some(commas_out) = comma_positions {
                    *commas_out = p.copy_scratch(local_comma_positions);
                }

                return Ok((true, vararg_location, tail_annotation));
            }

            let binding = p.parse_binding(is_const)?;
            p.scratch_push(result, binding);

            if p.lexer.current().r#type != crate::records::lexeme::Type::Comma {
                break;
            }

            if comma_positions.is_some() {
                let pos = p.lexer.current().location.begin;
                p.scratch_push(local_comma_positions, pos);
            }

            p.next_lexeme();
        }

        if let Some(commas_out) = comma_positions {
            *commas_out = p.copy_scratch(local_comma_positions);
        }

        Ok((false, Location::default(), core::ptr::null_mut()))
    }
}
