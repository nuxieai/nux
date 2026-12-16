use crate::records::ast_array::AstArray;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::cst_type_instantiation::CstTypeInstantiation;
use crate::records::lexeme::Lexeme;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::scratch::ScratchPosition;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    pub fn parse_type_instantiation_expr(
        &mut self,
        mut cst_node_out: Option<&mut CstTypeInstantiation>,
        end_location_out: Option<&mut Location>,
    ) -> Result<AstArray<AstTypeOrPack>, crate::records::parser::ParseAbort> {
        LUAU_ASSERT!(
            self.lexer.current().r#type == crate::records::lexeme::Type::Less
                && self.lexer.lookahead().r#type == crate::records::lexeme::Type::Less
        );

        if let Some(cst_node) = cst_node_out.as_deref_mut() {
            cst_node.left_arrow_1_position = self.lexer.current().location.begin;
        }

        let begin = *self.lexer.current();
        self.next_lexeme();

        let mut guard = self.scratch_guard::<ScratchPosition>();
        let comma_positions = guard.mark();
        let p = guard.parser();

        let type_or_packs = if let Some(cst_node) = cst_node_out.as_deref_mut() {
            p.parse_type_params(
                Some(&mut cst_node.left_arrow_2_position),
                Some(comma_positions),
                Some(&mut cst_node.right_arrow_1_position),
            )?
        } else {
            p.parse_type_params(None, None, None)?
        };

        if let Some(cst_node) = cst_node_out {
            cst_node.comma_positions = p.copy_scratch(comma_positions);
            if p.lexer.current().r#type == crate::records::lexeme::Type::Greater {
                cst_node.right_arrow_2_position = p.lexer.current().location.begin;
            }
        }

        if let Some(end_location_out) = end_location_out {
            *end_location_out = p.lexer.current().location;
        }

        let begin_match = Lexeme::new(begin.location, begin.r#type);
        p.expect_match_and_consume('>', &MatchLexeme::new(&begin_match), false)?;

        Ok(type_or_packs)
    }
}
