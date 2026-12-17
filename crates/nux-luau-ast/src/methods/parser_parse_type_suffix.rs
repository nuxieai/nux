use crate::arena::TypeId;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchMark, ScratchPosition, ScratchType};
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    #[inline(never)]
    fn report_unexpected_dot3_after_type(
        &mut self,
    ) -> Result<(), crate::records::parser::ParseAbort> {
        self.report_location_c_char_item(
            self.lexer.current().location,
            format_args!("Unexpected '...' after type annotation"),
        )?;
        self.next_lexeme();
        Ok(())
    }

    #[inline(never)]
    fn finish_type_suffix(
        &mut self,
        begin: Location,
        is_union: bool,
        is_intersection: bool,
        leading_position: Position,
        parts: ScratchMark<ScratchType>,
        separator_positions: ScratchMark<ScratchPosition>,
    ) -> Result<TypeId, crate::records::parser::ParseAbort> {
        if is_union && is_intersection {
            let last_location = self
                .scratch_last(parts)
                .copied()
                .map_or(begin, |last| self.arena.type_location(last));
            let error_location = Location::between(begin, last_location);
            let error_types = self.copy_scratch_types(parts);
            return self.report_type_error(
                error_location,
                error_types,
                format_args!(
                    "Mixing union and intersection types is not allowed; consider wrapping in parentheses."
                ),
            );
        }

        let mut location = begin;
        if let Some(last) = self.scratch_last(parts).copied() {
            location.end = self.arena.type_location(last).end;
        }

        if is_union {
            let copied_parts = self.copy_scratch_types(parts);
            let node = self.arena.alloc_type_union(location, copied_parts);
            if self.options.store_cst_data {
                self.record_cst_type_union(node, leading_position, separator_positions);
            }
            return Ok(node);
        }

        if is_intersection {
            let copied_parts = self.copy_scratch_types(parts);
            let node = self.arena.alloc_type_intersection(location, copied_parts);
            if self.options.store_cst_data {
                self.record_cst_type_intersection(node, leading_position, separator_positions);
            }
            return Ok(node);
        }

        LUAU_ASSERT!(false);
        Err(self.abort_parse(
            begin,
            alloc::string::String::from("Composite type was not an intersection or union."),
        ))
    }

    pub fn parse_type_suffix(
        &mut self,
        type_: TypeId,
        begin: &Location,
    ) -> Result<TypeId, crate::records::parser::ParseAbort> {
        let mut guard = self.scratch_guard2::<ScratchType, ScratchPosition>();
        let (parts, separator_positions) = guard.marks();
        let p = guard.parser();
        let mut leading_position = Position::missing();

        if type_.is_some() {
            p.scratch_push(parts, type_);
        }

        p.increment_recursion_counter("type annotation")?;

        let mut is_union = false;
        let mut is_intersection = false;
        let mut optional_count = 0u32;

        loop {
            let c = p.lexer.current().r#type;
            let separator_position = p.lexer.current().location.begin;

            if c == Type::Pipe {
                p.next_lexeme();

                let old_recursion_count = p.recursion_counter;
                let part = p.parse_simple_type(false, false)?.type_id();
                p.recursion_counter = old_recursion_count;

                p.scratch_push(parts, part);
                is_union = true;

                if p.options.store_cst_data {
                    if type_.is_none() && !leading_position.has_value() {
                        leading_position = separator_position;
                    } else {
                        p.scratch_push(separator_positions, separator_position);
                    }
                }
            } else if c == Type::Question {
                LUAU_ASSERT!(p.scratch_len(parts) >= 1);

                let loc = p.lexer.current().location;
                p.next_lexeme();

                let opt = p.arena.alloc_type_optional(loc);
                p.scratch_push(parts, opt);
                optional_count = optional_count.saturating_add(1);

                is_union = true;
            } else if c == Type::Ampersand {
                p.next_lexeme();

                let old_recursion_count = p.recursion_counter;
                let part = p.parse_simple_type(false, false)?.type_id();
                p.recursion_counter = old_recursion_count;

                p.scratch_push(parts, part);
                is_intersection = true;

                if p.options.store_cst_data {
                    if type_.is_none() && !leading_position.has_value() {
                        leading_position = separator_position;
                    } else {
                        p.scratch_push(separator_positions, separator_position);
                    }
                }
            } else if c == Type::Dot3 {
                p.report_unexpected_dot3_after_type()?;
            } else {
                break;
            }

            let limit = nux_luau_common::FInt::LuauTypeLengthLimit.get() as u32;
            if p.scratch_len(parts) as u32 > limit.saturating_add(optional_count) {
                let last_location = p
                    .scratch_last(parts)
                    .copied()
                    .map_or(*begin, |last| p.arena.type_location(last));
                return Err(p.abort_parse(
                    last_location,
                    alloc::string::String::from(
                        "Exceeded allowed type length; simplify your type annotation to make the code compile",
                    ),
                ));
            }
        }

        if p.scratch_len(parts) == 1 && !is_union && !is_intersection {
            if let Some(&first) = p.scratch_first(parts) {
                return Ok(first);
            }
        }

        p.finish_type_suffix(
            *begin,
            is_union,
            is_intersection,
            leading_position,
            parts,
            separator_positions,
        )
    }
}
