use crate::enums::type_lexer::Type;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_name::AstName;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_error::AstStatError;
use crate::records::ast_stat_function::AstStatFunction;
use crate::records::cst_attr_list::CstAttrList;
use crate::records::location::Location;
use crate::records::parser::Parser;
use crate::scratch::ScratchCstAttrList;

impl Parser<'_, '_> {
    pub fn parse_attribute_stat(
        &mut self,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        let start_location = self.lexer.current().location;
        let mut guard = self.scratch_guard::<ScratchCstAttrList>();
        let cst_attr_lists = guard.mark();
        let p = guard.parser();
        let attributes = p.parse_attributes(true)?;
        let current_type = p.lexer.current().r#type;

        Ok(match current_type {
            Type::ReservedFunction => {
                p.parse_function_stat(&attributes, Some(cst_attr_lists))? as *mut AstStat
            }
            Type::ReservedLocal => {
                let attr_loc = p.get_attribute_start_location(
                    &attributes,
                    Some(cst_attr_lists),
                    start_location,
                );
                let keyword_begin = p.lexer.current().location.begin;

                p.parse_local(
                    attr_loc,
                    keyword_begin,
                    &attributes,
                    false,
                    Some(cst_attr_lists),
                )?
            }
            Type::Name => {
                let current = *p.lexer.current();
                let current_name = current.data.as_name();

                if nux_luau_common::FFlag::LuauExportValueSyntax.get()
                    && unsafe {
                        AstName::operator_eq_c_char(
                            &AstName {
                                value: current_name,
                            },
                            c"export".as_ptr(),
                        )
                    }
                {
                    let keyword_loc = current.location;
                    p.next_lexeme();

                    let attr_loc = p.get_attribute_start_location(
                        &attributes,
                        Some(cst_attr_lists),
                        start_location,
                    );

                    p.parse_export_value(
                        &attr_loc,
                        keyword_loc.begin,
                        &attributes,
                        Some(cst_attr_lists),
                    )?
                } else if unsafe {
                    AstName::operator_eq_c_char(
                        &AstName {
                            value: current_name,
                        },
                        c"const".as_ptr(),
                    )
                } {
                    let keyword_loc = current.location;
                    p.next_lexeme();

                    let attr_loc = p.get_attribute_start_location(
                        &attributes,
                        Some(cst_attr_lists),
                        start_location,
                    );

                    p.parse_local(
                        attr_loc,
                        keyword_loc.begin,
                        &attributes,
                        true,
                        Some(cst_attr_lists),
                    )?
                } else if p.options.allow_declaration_syntax
                    && unsafe {
                        AstName::operator_eq_c_char(
                            &AstName {
                                value: current_name,
                            },
                            c"declare".as_ptr(),
                        )
                    }
                {
                    let expr = p.parse_primary_expr(true)?;
                    p.parse_declaration(&unsafe { (*expr).base.location }, &attributes)?
                } else {
                    p.parse_attribute_stat_fallthrough_to_error(&attributes)? as *mut AstStat
                }
            }
            _ => p.parse_attribute_stat_fallthrough_to_error(&attributes)? as *mut AstStat,
        })
    }

    fn parse_attribute_stat_fallthrough_to_error(
        &mut self,
        _attributes: &crate::records::ast_array::AstArray<*mut AstAttr>,
    ) -> Result<*mut AstStatError, crate::records::parser::ParseAbort> {
        let source = self.lexer.source();
        let current = self.lexer.current();
        let loc = current.location;
        let current_str = current.to_string(source);

        self.report_stat_error(
            loc,
            crate::records::ast_array::AstArray {
                data: core::ptr::null_mut(),
                size: 0,
            },
            crate::records::ast_array::AstArray {
                data: core::ptr::null_mut(),
                size: 0,
            },
            format_args!(
                "Expected 'function', 'local function', 'const function', 'declare function' or a function type declaration after attribute, but got {} instead",
                current_str
            ),
        )
    }
}
