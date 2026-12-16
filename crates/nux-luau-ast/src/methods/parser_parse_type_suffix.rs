use crate::records::ast_type::AstType;
use crate::records::ast_type_intersection::AstTypeIntersection;
use crate::records::ast_type_optional::AstTypeOptional;
use crate::records::ast_type_union::AstTypeUnion;
use crate::records::cst_type_intersection::CstTypeIntersection;
use crate::records::cst_type_union::CstTypeUnion;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parse_error::ParseError;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::records::temp_vector::TempVector;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser {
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
        parts: &TempVector<'_, *mut AstType>,
        separator_positions: &TempVector<'_, Position>,
    ) -> Result<*mut AstType, crate::records::parser::ParseAbort> {
        if is_union && is_intersection {
            let error_location =
                Location::between(begin, unsafe { (**parts.back()).base.location });
            let error_types = self.copy_temp_vector_t(parts);
            return Ok(self.report_type_error(
                error_location,
                error_types,
                format_args!(
                    "Mixing union and intersection types is not allowed; consider wrapping in parentheses."
                ),
            )? as *mut AstType);
        }

        let mut location = begin;
        location.end = unsafe { (**parts.back()).base.location.end };

        if is_union {
            let copied_parts = self.copy_temp_vector_t(parts);
            let node = self.alloc(AstTypeUnion::new(location, copied_parts));
            if self.options.store_cst_data {
                let copied_seps = self.copy_temp_vector_t(separator_positions);
                let cst_node = self.alloc(CstTypeUnion::new(leading_position, copied_seps));
                self.cst_node_map.try_insert(
                    node as *mut crate::records::ast_node::AstNode,
                    cst_node as *mut crate::records::cst_node::CstNode,
                );
            }
            return Ok(node as *mut AstType);
        }

        if is_intersection {
            let copied_parts = self.copy_temp_vector_t(parts);
            let node = self.alloc(AstTypeIntersection::new(location, copied_parts));
            if self.options.store_cst_data {
                let copied_seps = self.copy_temp_vector_t(separator_positions);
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
        let mut parts = TempVector::new(&mut self.scratch_type);
        let mut separator_positions = TempVector::new(&mut self.scratch_position);
        let mut leading_position = Position::missing();

        if !type_.is_null() {
            parts.push_back(type_);
        }

        self.increment_recursion_counter("type annotation")?;

        let mut is_union = false;
        let mut is_intersection = false;
        let mut optional_count = 0u32;

        loop {
            let c = self.lexer.current().r#type;
            let separator_position = self.lexer.current().location.begin;

            if c == Type::Pipe {
                self.next_lexeme();

                let old_recursion_count = self.recursion_counter;
                let part = self.parse_simple_type(false, false)?.r#type;
                self.recursion_counter = old_recursion_count;

                parts.push_back(part);
                is_union = true;

                if self.options.store_cst_data {
                    if type_.is_null() && !leading_position.has_value() {
                        leading_position = separator_position;
                    } else {
                        separator_positions.push_back(separator_position);
                    }
                }
            } else if c == Type::Question {
                LUAU_ASSERT!(parts.size() >= 1);

                let loc = self.lexer.current().location;
                self.next_lexeme();

                let opt = self.alloc(AstTypeOptional::new(loc)) as *mut AstType;
                parts.push_back(opt);
                optional_count = optional_count.saturating_add(1);

                is_union = true;
            } else if c == Type::Ampersand {
                self.next_lexeme();

                let old_recursion_count = self.recursion_counter;
                let part = self.parse_simple_type(false, false)?.r#type;
                self.recursion_counter = old_recursion_count;

                parts.push_back(part);
                is_intersection = true;

                if self.options.store_cst_data {
                    if type_.is_null() && !leading_position.has_value() {
                        leading_position = separator_position;
                    } else {
                        separator_positions.push_back(separator_position);
                    }
                }
            } else if c == Type::Dot3 {
                self.report_unexpected_dot3_after_type()?;
            } else {
                break;
            }

            let limit = nux_luau_common::FInt::LuauTypeLengthLimit.get() as u32;
            if parts.size() as u32 > limit.saturating_add(optional_count) {
                return Err(self.abort_parse(
                    unsafe { (**parts.back()).base.location },
                    alloc::string::String::from(
                        "Exceeded allowed type length; simplify your type annotation to make the code compile",
                    ),
                ));
            }
        }

        if parts.size() == 1 && !is_union && !is_intersection {
            return Ok(*parts.front());
        }

        self.finish_type_suffix(
            *begin,
            is_union,
            is_intersection,
            leading_position,
            &parts,
            &separator_positions,
        )
    }
}
