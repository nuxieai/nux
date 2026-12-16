use crate::records::constant::Constant;
use crate::records::cost::Cost;
use crate::records::cost_visitor::CostVisitor;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

impl<'a> CostVisitor<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn cost_visitor(
        builtins: &'a DenseHashMap<*mut AstExprCall, i32>,
        constants: &'a DenseHashMap<*mut AstExpr, Constant>,
    ) -> Self {
        Self {
            builtins,
            constants,
            vars: DenseHashMap::new(core::ptr::null_mut()),
            result: Cost::default(),
        }
    }
}
