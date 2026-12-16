use crate::functions::get_identifier::get_identifier;
use crate::records::ast_array::AstArray;
use crate::records::ast_attr::AstAttr;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_binary::AstExprBinaryOp;
use crate::records::ast_expr_call::AstExprCall;
use crate::records::ast_name::AstName;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_expr::AstStatExpr;
use crate::records::lexeme::Lexeme;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::parser::Parser;

impl Parser {
    #[inline(never)]
    fn parse_stat_after_keywords(
        &mut self,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;
        let expr = self.parse_primary_expr(true)?;

        if unsafe { crate::rtti::ast_node_is::<AstExprCall>(&(*expr).base) } {
            let expr_loc = unsafe { (*expr).base.location };
            return Ok(self.alloc(AstStatExpr::new(expr_loc, expr)) as *mut AstStat);
        }

        let current_type = self.lexer.current().r#type;
        if current_type == Type(',' as i32) || current_type == Type('=' as i32) {
            return self.parse_assignment(expr);
        }

        if let Some(op) = self.parse_compound_op(self.lexer.current()) {
            return self.parse_compound_assignment(expr, op);
        }

        let ident = get_identifier(expr);

        if ident.operator_eq_c_char(c"type".as_ptr()) {
            return self.parse_type_alias(&unsafe { (*expr).base.location }, false, unsafe {
                (*expr).base.location.begin
            });
        }

        if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
            && ident.operator_eq_c_char(c"class".as_ptr())
        {
            return self.parse_class_stat(&start, false);
        }

        if ident.operator_eq_c_char(c"export".as_ptr()) {
            if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
                let current = self.lexer.current();
                let is_local = current.r#type == Type::ReservedLocal;
                let is_function = current.r#type == Type::ReservedFunction;
                let is_const = current.r#type == Type::Name
                    && AstName::ast_name_c_char(current.data.as_name())
                        .operator_eq_c_char(c"const".as_ptr());
                let is_class = nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
                    && current.r#type == Type::Name
                    && AstName::ast_name_c_char(current.data.as_name())
                        .operator_eq_c_char(c"class".as_ptr());

                if is_local || is_function || is_const || is_class {
                    return self.parse_export_value(
                        &unsafe { (*expr).base.location },
                        unsafe { (*expr).base.location.begin },
                        &AstArray {
                            data: core::ptr::null_mut(),
                            size: 0,
                        },
                        core::ptr::null_mut(),
                    );
                } else if current.r#type == Type::Name
                    && AstName::ast_name_c_char(current.data.as_name())
                        .operator_eq_c_char(c"type".as_ptr())
                {
                    let type_keyword_position = current.location.begin;
                    self.next_lexeme();
                    return self.parse_type_alias(
                        &unsafe { (*expr).base.location },
                        true,
                        type_keyword_position,
                    );
                }
            } else if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
                && AstName::ast_name_c_char(self.lexer.current().data.as_name())
                    .operator_eq_c_char(c"class".as_ptr())
            {
                self.next_lexeme();
                return self.parse_class_stat(&start, true);
            } else if self.lexer.current().r#type == Type::Name
                && AstName::ast_name_c_char(self.lexer.current().data.as_name())
                    .operator_eq_c_char(c"type".as_ptr())
            {
                let type_keyword_position = self.lexer.current().location.begin;
                self.next_lexeme();
                return self.parse_type_alias(
                    &unsafe { (*expr).base.location },
                    true,
                    type_keyword_position,
                );
            }
        }

        if ident.operator_eq_c_char(c"continue".as_ptr()) {
            return self.parser_parse_continue(&unsafe { (*expr).base.location });
        }

        if ident.operator_eq_c_char(c"const".as_ptr()) {
            return self.parse_local(
                unsafe { (*expr).base.location },
                unsafe { (*expr).base.location.begin },
                &AstArray {
                    data: core::ptr::null_mut(),
                    size: 0,
                },
                true,
                core::ptr::null_mut(),
            );
        }

        if self.options.allow_declaration_syntax && ident.operator_eq_c_char(c"declare".as_ptr()) {
            return self.parse_declaration(
                &unsafe { (*expr).base.location },
                &AstArray {
                    data: core::ptr::null_mut(),
                    size: 0,
                },
            );
        }

        if start
            .begin
            .operator_eq(&self.lexer.current().location.begin)
        {
            self.next_lexeme();
        }

        let expr_location = unsafe { (*expr).base.location };
        let exprs = self.copy_initializer_list_t(&[expr]);

        Ok(self.report_stat_error(
            expr_location,
            exprs,
            AstArray {
                data: core::ptr::null_mut(),
                size: 0,
            },
            format_args!("Incomplete statement: expected assignment or a function call"),
        )? as *mut AstStat)
    }

    pub fn parse_stat(&mut self) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        match self.lexer.current().r#type {
            Type::ReservedIf => self.parse_if(),
            Type::ReservedWhile => self.parse_while(),
            Type::ReservedDo => self.parse_do(),
            Type::ReservedFor => self.parse_for(),
            Type::ReservedRepeat => self.parse_repeat(),
            Type::ReservedFunction => Ok(self.parse_function_stat(
                &AstArray {
                    data: core::ptr::null_mut(),
                    size: 0,
                },
                core::ptr::null_mut(),
            )? as *mut AstStat),
            Type::ReservedLocal => {
                let start = self.lexer.current().location;
                self.parse_local(
                    start,
                    start.begin,
                    &AstArray {
                        data: core::ptr::null_mut(),
                        size: 0,
                    },
                    false,
                    core::ptr::null_mut(),
                )
            }
            Type::ReservedReturn => self.parse_return(),
            Type::ReservedBreak => self.parser_parse_break(),
            Type::Attribute | Type::AttributeOpen => self.parse_attribute_stat(),
            _ => self.parse_stat_after_keywords(),
        }
    }
}
