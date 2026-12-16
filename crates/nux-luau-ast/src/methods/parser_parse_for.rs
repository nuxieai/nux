//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:726:parseFor`
//!
//! Faithful port of `Parser::parseFor` — both numeric `for i = a, b [, c] do`
//! and generic `for a, b in exprs do` loops. The first binding is parsed before
//! the `=`/`in` is known; numeric loops push the single control variable, while
//! generic loops parse a binding list and an expression list, copying both into
//! arena `AstArray`s for `AstStatForIn`. CST positions (commas / `=` / colon
//! annotations) are recorded only under `store_cst_data`.

use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_node::AstNode;
use crate::records::ast_stat::AstStat;
use crate::records::ast_stat_for::AstStatFor;
use crate::records::ast_stat_for_in::AstStatForIn;
use crate::records::binding::Binding;
use crate::records::cst_node::CstNode;
use crate::records::cst_stat_for::CstStatFor;
use crate::records::cst_stat_for_in::CstStatForIn;
use crate::records::lexeme::Type;
use crate::records::location::Location;
use crate::records::match_lexeme::MatchLexeme;
use crate::records::parser::Parser;
use crate::records::position::Position;
use crate::scratch::{
    ExprScratch, PositionScratch, ScratchBinding, ScratchExpr, ScratchLocal, ScratchPosition,
};

impl Parser<'_, '_> {
    #[inline(never)]
    fn parse_for_numeric(
        &mut self,
        start: Location,
        varname: Binding,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        let equals_position = self.lexer.current().location.begin;
        self.next_lexeme();

        let from = self.parse_expr_i32(0)?;

        let has_end_comma = self.expect_and_consume_char(',', "index range")?;
        let end_comma_position = if has_end_comma {
            self.lexer.previous_location().begin
        } else {
            Position::missing()
        };

        let to = self.parse_expr_i32(0)?;

        let mut step_comma_position = Position::missing();
        let mut step: *mut AstExpr = core::ptr::null_mut();

        if self.lexer.current().r#type == Type(b',' as i32) {
            step_comma_position = self.lexer.current().location.begin;
            self.next_lexeme();

            step = self.parse_expr_i32(0)?;
        }

        let match_do = *self.lexer.current();
        let has_do = self.expect_and_consume_type(Type::ReservedDo, "for loop")?;

        let locals_begin = self.save_locals();

        unsafe {
            self.inc_loop_depth();
        }

        let var = self.push_local(&varname);

        let body = self.parse_block()?;

        unsafe {
            self.dec_loop_depth();
        }

        self.restore_locals(locals_begin);

        let end = self.lexer.current().location;

        let has_end =
            self.expect_match_end_and_consume(Type::ReservedEnd, &MatchLexeme::new(&match_do))?;
        unsafe {
            (*body).has_end = has_end;
        }

        let node = self.alloc(AstStatFor::new(
            Location::new(start.begin, end.end),
            var,
            from,
            to,
            step,
            body,
            has_do,
            match_do.location,
        ));

        if self.options.store_cst_data {
            let cst_node = self.alloc(CstStatFor::new(
                varname.colon_position,
                equals_position,
                end_comma_position,
                step_comma_position,
            ));
            self.cst_node_map
                .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
        }

        Ok(node as *mut AstStat)
    }

    #[inline(never)]
    fn parse_for_in(
        &mut self,
        start: Location,
        varname: Binding,
    ) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        let mut guard =
            self.scratch_guard4::<ScratchBinding, ScratchExpr, ScratchPosition, ScratchLocal>();
        let (names, values, values_comma_positions, vars) = guard.marks();
        let p = guard.parser();
        let mut vars_comma_position: AstArray<Position> = AstArray::default();
        p.scratch_push(names, varname);

        if p.lexer.current().r#type == Type(b',' as i32) {
            if p.options.store_cst_data {
                let initial_comma_position = p.lexer.current().location.begin;
                p.next_lexeme();
                let _ = p.parse_binding_list(
                    names,
                    false,
                    Some(&mut vars_comma_position),
                    Some(initial_comma_position),
                    None,
                    false,
                )?;
            } else {
                p.next_lexeme();
                let _ = p.parse_binding_list(names, false, None, None, None, false)?;
            }
        }

        let in_location = p.lexer.current().location;
        let has_in = p.expect_and_consume_type(Type::ReservedIn, "for loop")?;

        let comma_slot = if p.options.store_cst_data {
            Some(PositionScratch::Primary)
        } else {
            None
        };
        p.parse_expr_list(ExprScratch::Primary, comma_slot)?;

        let match_do = *p.lexer.current();
        let has_do = p.expect_and_consume_type(Type::ReservedDo, "for loop")?;

        let locals_begin = p.save_locals();

        unsafe {
            p.inc_loop_depth();
        }

        let names_len = p.scratch_len(names);
        for i in 0..names_len {
            if let Some(binding) = p.scratch_get(names, i).cloned() {
                let local = p.push_local(&binding);
                p.scratch_push(vars, local);
            }
        }

        let body = p.parse_block()?;

        unsafe {
            p.dec_loop_depth();
        }

        p.restore_locals(locals_begin);

        let end = p.lexer.current().location;

        let has_end =
            p.expect_match_end_and_consume(Type::ReservedEnd, &MatchLexeme::new(&match_do))?;
        unsafe {
            (*body).has_end = has_end;
        }

        let vars_array = p.copy_scratch(vars);
        let values_array = p.copy_scratch(values);

        let node = p.alloc(AstStatForIn::new(
            Location::new(start.begin, end.end),
            vars_array,
            values_array,
            body,
            has_in,
            in_location,
            has_do,
            match_do.location,
        ));

        if p.options.store_cst_data {
            let annotation = p.extract_annotation_colon_positions(names);
            let values_comma = p.copy_scratch(values_comma_positions);
            let cst_node = p.alloc(CstStatForIn::new(
                annotation,
                vars_comma_position,
                values_comma,
            ));
            p.cst_node_map
                .try_insert(node as *mut AstNode, cst_node as *mut CstNode);
        }

        Ok(node as *mut AstStat)
    }

    pub fn parse_for(&mut self) -> Result<*mut AstStat, crate::records::parser::ParseAbort> {
        let start = self.lexer.current().location;

        self.next_lexeme(); // for

        let varname = self.parse_binding(false)?;

        if self.lexer.current().r#type == Type(b'=' as i32) {
            self.parse_for_numeric(start, varname)
        } else {
            self.parse_for_in(start, varname)
        }
    }
}
