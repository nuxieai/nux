use crate::cst::CstInstantiationSlot;
use crate::records::ast_array::AstArray;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::ScratchPosition;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    pub(crate) fn parse_type_instantiation_expr(
        &mut self,
        store_cst: bool,
        end_location_out: Option<&mut Location>,
    ) -> Result<
        (AstArray<AstTypeOrPack>, Option<CstInstantiationSlot>),
        crate::records::parser::ParseAbort,
    > {
        LUAU_ASSERT!(
            self.lexer.current().r#type == crate::records::lexeme::Type::Less
                && self.lexer.lookahead().r#type == crate::records::lexeme::Type::Less
        );

        let begin_match = MatchLexeme::new(self.lexer.current());
        let left_arrow_1_position = if store_cst {
            begin_match.position
        } else {
            Position::missing()
        };
        self.next_lexeme();

        let mut guard = self.scratch_guard::<ScratchPosition>();
        let comma_positions = guard.mark();
        let p = guard.parser();

        let mut left_arrow_2_position = Position::missing();
        let mut right_arrow_1_position = Position::missing();
        let type_or_packs = if store_cst {
            p.parse_type_params(
                Some(&mut left_arrow_2_position),
                Some(comma_positions),
                Some(&mut right_arrow_1_position),
            )?
        } else {
            p.parse_type_params(None, None, None)?
        };

        let cst_slot = if store_cst {
            let right_arrow_2_position =
                if p.lexer.current().r#type == crate::records::lexeme::Type::Greater {
                    p.lexer.current().location.begin
                } else {
                    Position::missing()
                };
            p.push_cst_type_instantiation(
                left_arrow_1_position,
                left_arrow_2_position,
                comma_positions,
                right_arrow_1_position,
                right_arrow_2_position,
            )
        } else {
            None
        };

        if let Some(end_location_out) = end_location_out {
            *end_location_out = p.lexer.current().location;
        }

        p.expect_match_and_consume('>', &begin_match, false)?;

        Ok((type_or_packs, cst_slot))
    }
}
