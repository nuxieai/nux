use crate::records::ast_type::AstType;
use crate::records::ast_type_intersection::AstTypeIntersection;
use crate::records::ast_type_optional::AstTypeOptional;
use crate::records::ast_type_union::AstTypeUnion;
use crate::records::cst_type_intersection::CstTypeIntersection;
use crate::records::cst_type_union::CstTypeUnion;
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
    ) -> Result<*mut AstType, crate::records::parser::ParseAbort> {
        if is_union && is_intersection {
            let last_location = self
                .scratch_last(parts)
                .copied()
                .map_or(begin, |last| unsafe { (*last).base.location });
            let error_location = Location::between(begin, last_location);
            let error_types = self.copy_scratch(parts);
            return Ok(self.report_type_error(
                error_location,
                error_types,
                format_args!(
                    "Mixing union and intersection types is not allowed; consider wrapping in parentheses."
                ),
            )? as *mut AstType);
        }

        let mut location = begin;
        if let Some(last) = self.scratch_last(parts).copied() {
            location.end = unsafe { (*last).base.location.end };
        }

        if is_union {
            let copied_parts = self.copy_scratch(parts);
            let node = self.alloc(AstTypeUnion::new(location, copied_parts));
            if self.options.store_cst_data {
                let copied_seps = self.copy_scratch(separator_positions);
                let cst_node = self.alloc(CstTypeUnion::new(leading_position, copied_seps));
                self.cst_node_map.try_insert(
                    node as *mut crate::records::ast_node::AstNode,
                    cst_node as *mut crate::records::cst_node::CstNode,
                );
            }
            return Ok(node as *mut AstType);
        }

        if is_intersection {
            let copied_parts = self.copy_scratch(parts);
            let node = self.alloc(AstTypeIntersection::new(location, copied_parts));
            if self.options.store_cst_data {
                let copied_seps = self.copy_scratch(separator_positions);
                let cst_node = self.alloc(CstTypeIntersection::new(leading_position, copied_seps));
                self.cst_node_map.try_insert(
                    node as *mut crate::records::ast_node::AstNode,
                    cst_node as *mut crate::records::cst_node::CstNode,
                );
            }
            return Ok(node as *mut AstType);
        }

        LUAU_ASSERT!(false);
        Err(self.abort_parse(
            begin,
            alloc::string::String::from("Composite type was not an intersection or union."),
        ))
    }

    pub fn parse_type_suffix(
        &mut self,
        type_: *mut AstType,
        begin: &Location,
    ) -> Result<*mut AstType, crate::records::parser::ParseAbort> {
        let mut guard = self.scratch_guard2::<ScratchType, ScratchPosition>();
        let (parts, separator_positions) = guard.marks();
        let p = guard.parser();
        let mut leading_position = Position::missing();

        if !type_.is_null() {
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
                let part = p.parse_simple_type(false, false)?.r#type;
                p.recursion_counter = old_recursion_count;

                p.scratch_push(parts, part);
                is_union = true;

                if p.options.store_cst_data {
                    if type_.is_null() && !leading_position.has_value() {
                        leading_position = separator_position;
                    } else {
                        p.scratch_push(separator_positions, separator_position);
                    }
                }
            } else if c == Type::Question {
                LUAU_ASSERT!(p.scratch_len(parts) >= 1);

                let loc = p.lexer.current().location;
                p.next_lexeme();

                let opt = p.alloc(AstTypeOptional::new(loc)) as *mut AstType;
                p.scratch_push(parts, opt);
                optional_count = optional_count.saturating_add(1);

                is_union = true;
            } else if c == Type::Ampersand {
                p.next_lexeme();

                let old_recursion_count = p.recursion_counter;
                let part = p.parse_simple_type(false, false)?.r#type;
                p.recursion_counter = old_recursion_count;

                p.scratch_push(parts, part);
                is_intersection = true;

                if p.options.store_cst_data {
                    if type_.is_null() && !leading_position.has_value() {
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
                    .map_or(*begin, |last| unsafe { (*last).base.location });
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
