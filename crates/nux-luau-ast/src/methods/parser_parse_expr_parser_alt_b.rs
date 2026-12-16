//! Node: `cxx:Method:Luau.Ast:Ast/src/Parser.cpp:3530:parseExpr`
//!
//! The precedence-climbing expression parser (`Parser::parseExpr(unsigned limit)`).
//! Operands come from `parse_assertion_expr` (and recursively from here for unary
//! operators); binary operators expand while their left priority exceeds `limit`,
//! right-associative ops (`^`, `..`) recurse at one-lower priority. All operand
//! and operator helpers (`parse_unary_op`/`parse_binary_op`/`check_*_confusables`)
//! are already ported; only this driver was a stub.

use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_binary::{AstExprBinary, AstExprBinary_Op};
use crate::records::ast_expr_unary::{AstExprUnary, AstExprUnaryOp};
use crate::records::binary_op_priority::BinaryOpPriority;
use crate::records::cst_expr_op::CstExprOp;
use crate::records::location::Location;
use crate::records::parser::{ParseAbort, Parser};
use crate::records::position::Position;

const fn p(left: u8, right: u8) -> BinaryOpPriority {
    BinaryOpPriority { left, right }
}

// Per-operator {left, right} binding priorities, indexed by
// `AstExprBinaryOp as usize` (same order as the C++ table).
const BINARY_PRIORITY: [BinaryOpPriority; 16] = [
    p(6, 6),  // +
    p(6, 6),  // -
    p(7, 7),  // *
    p(7, 7),  // /
    p(7, 7),  // //
    p(7, 7),  // %
    p(10, 9), // ^ (right associative)
    p(5, 4),  // .. (right associative)
    p(3, 3),  // ~=
    p(3, 3),  // ==
    p(3, 3),  // <
    p(3, 3),  // <=
    p(3, 3),  // >
    p(3, 3),  // >=
    p(2, 2),  // and
    p(1, 1),  // or
];
const UNARY_PRIORITY: u32 = 8;

impl Parser<'_, '_> {
    #[inline(never)]
    fn finish_unary_expr(
        &mut self,
        start: Position,
        op_position: Position,
        uop: AstExprUnaryOp,
        subexpr: *mut AstExpr,
    ) -> *mut AstExpr {
        let end = unsafe { (*subexpr).base.location.end };
        let node = self.alloc(AstExprUnary::new(Location::new(start, end), uop, subexpr));
        if self.options.store_cst_data {
            let cst_node = self.alloc(CstExprOp::new(op_position));
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }
        node as *mut AstExpr
    }

    #[inline(never)]
    fn finish_binary_expr(
        &mut self,
        start: Position,
        op_position: Position,
        op: AstExprBinary_Op,
        left: *mut AstExpr,
        right: *mut AstExpr,
    ) -> *mut AstExpr {
        let end = unsafe { (*right).base.location.end };
        let node = self.alloc(AstExprBinary::new(
            Location::new(start, end),
            op,
            left,
            right,
        ));
        if self.options.store_cst_data {
            let cst_node = self.alloc(CstExprOp::new(op_position));
            self.cst_node_map.try_insert(
                node as *mut crate::records::ast_node::AstNode,
                cst_node as *mut crate::records::cst_node::CstNode,
            );
        }
        node as *mut AstExpr
    }

    #[inline(never)]
    fn parse_expr_unary(
        &mut self,
        start: Position,
        uop: AstExprUnaryOp,
    ) -> Result<*mut AstExpr, ParseAbort> {
        let op_position = self.lexer.current().location.begin;
        self.next_lexeme();
        let subexpr = self.parse_expr_i32(UNARY_PRIORITY)?;
        Ok(self.finish_unary_expr(start, op_position, uop, subexpr))
    }

    #[inline(never)]
    fn parse_expr_binary_tail(
        &mut self,
        start: Position,
        limit: u32,
        mut expr: *mut AstExpr,
        mut op: Option<AstExprBinary_Op>,
    ) -> Result<*mut AstExpr, ParseAbort> {
        while let Some(o) = op {
            let Some(prio) = BINARY_PRIORITY.get(o as usize) else {
                break;
            };
            if prio.left as u32 <= limit {
                break;
            }
            let op_position = self.lexer.current().location.begin;
            self.next_lexeme();
            let next = self.parse_expr_i32(prio.right as u32)?;
            expr = self.finish_binary_expr(start, op_position, o, expr, next);
            op = self.parse_binary_op(self.lexer.current());
            if op.is_none() {
                op = self.check_binary_confusables(&BINARY_PRIORITY, limit)?;
            }

            // note: while the parser isn't recursive here, we're generating
            // recursive structures of unbounded depth
            self.increment_recursion_counter("expression")?;
        }
        Ok(expr)
    }

    pub fn parse_expr_i32(&mut self, limit: u32) -> Result<*mut AstExpr, ParseAbort> {
        let start = self.lexer.current().location.begin;

        // C++ parseExpr enforces the recursion limit here (the port dropped it
        // entirely, so deeply-nested expressions never hit LuauRecursionLimit).
        let old_recursion_count = self.recursion_counter;
        // this handles recursive calls to parse_sub_expr/parse_expr
        self.increment_recursion_counter("expression")?;

        let mut uop = self.parse_unary_op(self.lexer.current());
        if uop.is_none() {
            uop = self.check_unary_confusables()?;
        }

        let mut expr: *mut AstExpr = if let Some(uop) = uop {
            self.parse_expr_unary(start, uop)?
        } else {
            self.parse_assertion_expr()?
        };

        // Expand while operators have priority higher than `limit`.
        let mut op = self.parse_binary_op(self.lexer.current());
        if op.is_none() {
            op = self.check_binary_confusables(&BINARY_PRIORITY, limit)?;
        }
        if op.is_some() {
            expr = self.parse_expr_binary_tail(start, limit, expr, op)?;
        }

        self.recursion_counter = old_recursion_count;

        Ok(expr)
    }
}
