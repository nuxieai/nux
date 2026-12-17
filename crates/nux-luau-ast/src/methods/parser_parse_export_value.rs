use crate::arena::{AstSlice, AttrId, StatId};
use crate::records::ast_array::AstArray;
use crate::records::ast_name::AstName;
use crate::records::ast_stat::AstStatKind;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{ScratchCstAttrList, ScratchMark};
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl Parser<'_, '_> {
    fn check_duplicate_export_value(&mut self, name: AstName, location: Location) -> bool {
        if self.declared_export_bindings.find(&name).is_some() {
            return false;
        }

        self.declared_export_bindings.set(name, location);
        true
    }

    fn export_local_stat_value(
        &mut self,
        stat: StatId,
        keyword_location: Location,
    ) -> Result<StatId, crate::records::parser::ParseAbort> {
        if let Some(AstStatKind::Local(local_stat_id)) = self.arena.stat(stat).map(|n| n.kind) {
            let vars = if let Some(local_stat) = self.arena.stat_local_mut(local_stat_id) {
                local_stat.is_exported = true;
                local_stat.vars
            } else {
                AstSlice::EMPTY
            };
            for i in 0..vars.len() {
                let Some(&local_id) = self.arena.locals(vars).get(i) else {
                    continue;
                };
                let Some((local_name, local_loc)) = self
                    .arena
                    .local(local_id)
                    .map(|local| (local.name, local.location))
                else {
                    continue;
                };
                if !self.check_duplicate_export_value(local_name, local_loc) {
                    let dup_name = self.lexer.names().as_str_lossy(local_name).into_owned();
                    self.report_location_c_char_item(
                        local_loc,
                        format_args!("Duplicate exported identifier '{}'", dup_name),
                    )?;
                    continue;
                }

                if let Some(local) = self.arena.local_mut(local_id) {
                    local.is_exported = true;
                }
            }

            if let Some(local_stat) = self.arena.stat_local_mut(local_stat_id) {
                local_stat.keyword_location = Some(keyword_location);
            }
        } else {
            LUAU_ASSERT!(
                false,
                "Expected export local/const to parse as AstStatLocal"
            );
        }

        Ok(stat)
    }

    pub(crate) fn parse_export_value(
        &mut self,
        start: &Location,
        keyword_position: Position,
        attributes: AstSlice<AttrId>,
        cst_attr_lists: Option<ScratchMark<ScratchCstAttrList>>,
    ) -> Result<StatId, crate::records::parser::ParseAbort> {
        if self.function_stack.len() != 1 || self.recursion_counter != 1 {
            self.report_location_c_char_item(
                *start,
                format_args!("'export' may only be applied to top-level statements"),
            )?;
        }

        if self.has_module_return {
            self.report_location_c_char_item(
                *start,
                format_args!("Exporting values is not compatible with top-level return (export/return conflict)"),
            )?;
        }

        if !attributes.is_empty() && self.lexer.current().r#type != Type::ReservedFunction {
            let loc = self.lexer.current().location;
            let current_str = self
                .lexer
                .current()
                .to_string(self.lexer.source(), self.lexer.names());
            self.report_location_c_char_item(
                loc,
                format_args!(
                    "Expected 'function' after export declaration with attribute, but got {} instead",
                    current_str
                ),
            )?;
        }

        Ok(if self.lexer.current().r#type == Type::ReservedLocal {
            let local_keyword_location = self.lexer.current().location;

            if self.lexer.lookahead().r#type == Type::ReservedFunction {
                self.report_location_c_char_item(
                    *start,
                    format_args!("'export' must be followed by an identifier or 'function'; try removing 'local'"),
                )?;
                return self.parse_local(
                    *start,
                    local_keyword_location.begin,
                    AstSlice::EMPTY,
                    true,
                    None,
                );
            }

            let stat = self.parse_local(*start, keyword_position, AstSlice::EMPTY, false, None)?;
            return self.export_local_stat_value(stat, local_keyword_location);
        } else if self.lexer.current().r#type == Type::ReservedFunction {
            let func_stat =
                self.parse_local(*start, keyword_position, attributes, true, cst_attr_lists)?;
            let Some(AstStatKind::LocalFunction(fn_id)) =
                self.arena.stat(func_stat).map(|n| n.kind)
            else {
                return Ok(func_stat);
            };
            let Some(name) = self.arena.stat_local_function(fn_id).map(|f| f.name) else {
                return Ok(func_stat);
            };

            if let Some((fn_name, fn_loc)) = self
                .arena
                .local(name)
                .map(|local| (local.name, local.location))
            {
                if !self.check_duplicate_export_value(fn_name, fn_loc) {
                    let dup_name = self.lexer.names().as_str_lossy(fn_name).into_owned();
                    self.report_location_c_char_item(
                        fn_loc,
                        format_args!("Duplicate exported identifier '{}'", dup_name),
                    )?;
                }
            }

            if let Some(local) = self.arena.local_mut(name) {
                local.is_exported = true;
                local.is_const = true;
            }
            func_stat
        } else if self.lexer.current().r#type == Type::Name
            && self
                .lexer
                .names()
                .eq_str(self.lexer.current().data.as_name(), "const")
        {
            let const_keyword_location = self.lexer.current().location;
            self.next_lexeme();

            if self.lexer.current().r#type == Type::ReservedFunction {
                self.report_location_c_char_item(
                    *start,
                    format_args!("'export' must be followed by an identifier or 'function'"),
                )?;
                return self.parse_local(
                    *start,
                    const_keyword_location.begin,
                    AstSlice::EMPTY,
                    true,
                    None,
                );
            }

            let stat = self.parse_local(
                *start,
                const_keyword_location.begin,
                AstSlice::EMPTY,
                true,
                None,
            )?;
            return self.export_local_stat_value(stat, const_keyword_location);
        } else if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
            && self.lexer.current().r#type == Type::Name
            && self
                .lexer
                .names()
                .eq_str(self.lexer.current().data.as_name(), "class")
        {
            self.next_lexeme();
            let stat = self.parse_class_stat(start, true)?;
            if let Some(AstStatKind::Class(class_id)) = self.arena.stat(stat).map(|n| n.kind) {
                if let Some(name) = self.arena.stat_class(class_id).map(|c| c.name) {
                    if let Some((cls_name, cls_loc)) = self
                        .arena
                        .local(name)
                        .map(|local| (local.name, local.location))
                    {
                        if !self.check_duplicate_export_value(cls_name, cls_loc) {
                            let dup_name = self.lexer.names().as_str_lossy(cls_name).into_owned();
                            self.report_location_c_char_item(
                                cls_loc,
                                format_args!("Duplicate exported class '{}'", dup_name),
                            )?;
                        }
                    }

                    if let Some(local) = self.arena.local_mut(name) {
                        local.is_exported = true;
                    }
                }
            }
            stat
        } else {
            return self.report_stat_error(
                *start,
                AstArray::default(),
                AstSlice::EMPTY,
                format_args!("'export' must be followed by an identifier or 'function'"),
            );
        })
    }
}
