use crate::arena::{AstSlice, StatId};
use crate::functions::get_identifier::get_identifier;
use crate::records::ast_expr::AstExprKind;
use crate::records::lexeme::Type;
use crate::records::parser::Parser;

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_stat_after_keywords(&mut self) -> Result<StatId, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;
        let expr = self.parse_primary_expr(true)?;
        let expr_loc = self.arena.expr_location(expr);

        if matches!(
            self.arena.expr(expr).map(|node| node.kind),
            Some(AstExprKind::Call(_))
        ) {
            return Ok(self.arena.alloc_stat_expr(expr_loc, expr));
        }

        let current_type = self.lexer.current().r#type;
        if current_type == Type(',' as i32) || current_type == Type('=' as i32) {
            return self.parse_assignment(expr);
        }

        if let Some(op) = self.parse_compound_op(self.lexer.current()) {
            return self.parse_compound_assignment(expr, op);
        }

        let ident = get_identifier(&self.arena, expr);

        if self.lexer.names().eq_str(ident, "type") {
            return self.parse_type_alias(&expr_loc, false, expr_loc.begin);
        }

        if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
            && self.lexer.names().eq_str(ident, "class")
        {
            return self.parse_class_stat(&start, false);
        }

        if self.lexer.names().eq_str(ident, "export") {
            if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
                let current = *self.lexer.current();
                let is_local = current.r#type == Type::ReservedLocal;
                let is_function = current.r#type == Type::ReservedFunction;
                let is_const = current.r#type == Type::Name
                    && self.lexer.names().eq_str(current.data.as_name(), "const");
                let is_class = nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
                    && current.r#type == Type::Name
                    && self.lexer.names().eq_str(current.data.as_name(), "class");

                if is_local || is_function || is_const || is_class {
                    return self.parse_export_value(
                        &expr_loc,
                        expr_loc.begin,
                        AstSlice::EMPTY,
                        None,
                    );
                } else if current.r#type == Type::Name
                    && self.lexer.names().eq_str(current.data.as_name(), "type")
                {
                    let type_keyword_position = current.location.begin;
                    self.next_lexeme();
                    return self.parse_type_alias(&expr_loc, true, type_keyword_position);
                }
            } else if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
                && self
                    .lexer
                    .names()
                    .eq_str(self.lexer.current().data.as_name(), "class")
            {
                self.next_lexeme();
                return self.parse_class_stat(&start, true);
            } else if self.lexer.current().r#type == Type::Name
                && self
                    .lexer
                    .names()
                    .eq_str(self.lexer.current().data.as_name(), "type")
            {
                let type_keyword_position = self.lexer.current().location.begin;
                self.next_lexeme();
                return self.parse_type_alias(&expr_loc, true, type_keyword_position);
            }
        }

        if self.lexer.names().eq_str(ident, "continue") {
            return self.parser_parse_continue(&expr_loc);
        }

        if self.lexer.names().eq_str(ident, "const") {
            return self.parse_local(expr_loc, expr_loc.begin, AstSlice::EMPTY, true, None);
        }

        if self.options.allow_declaration_syntax && self.lexer.names().eq_str(ident, "declare") {
            return self.parse_declaration(&expr_loc, AstSlice::EMPTY);
        }

        if start
            .begin
            .operator_eq(&self.lexer.current().location.begin)
        {
            self.next_lexeme();
        }

        let exprs = self.arena.alloc_expr_slice(&[expr]);

        self.report_stat_error(
            expr_loc,
            exprs,
            AstSlice::EMPTY,
            format_args!("Incomplete statement: expected assignment or a function call"),
        )
    }

    pub fn parse_stat(&mut self) -> Result<StatId, crate::records::parser::ParseAbort> {
        match self.lexer.current().r#type {
            Type::ReservedIf => self.parse_if(),
            Type::ReservedWhile => self.parse_while(),
            Type::ReservedDo => self.parse_do(),
            Type::ReservedFor => self.parse_for(),
            Type::ReservedRepeat => self.parse_repeat(),
            Type::ReservedFunction => self.parse_function_stat(AstSlice::EMPTY, None),
            Type::ReservedLocal => {
                let start = self.lexer.current().location;
                self.parse_local(start, start.begin, AstSlice::EMPTY, false, None)
            }
            Type::ReservedReturn => self.parse_return(),
            Type::ReservedBreak => self.parser_parse_break(),
            Type::Attribute | Type::AttributeOpen => self.parse_attribute_stat(),
            _ => self.parse_stat_after_keywords(),
        }
    }
}
