use nux_luau_ast::arena::{AstArena, ExprId, FuncId};
use nux_luau_ast::records::ast_expr::AstExprNode;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_stat::AstStatNode;
use nux_luau_ast::records::ast_stat_type_function::AstStatTypeFunction;
use nux_luau_ast::records::ast_visitor::AstVisitor;

#[derive(Debug)]
pub struct FunctionVisitor<'a> {
    pub(crate) arena: &'a AstArena,
    pub(crate) functions: &'a mut Vec<FuncId>,
    pub(crate) has_types: bool,
    pub(crate) has_native_function: bool,
}

impl<'a> FunctionVisitor<'a> {
    pub fn new(arena: &'a AstArena, functions: &'a mut Vec<FuncId>) -> Self {
        functions.reserve(16);
        Self {
            arena,
            functions,
            has_types: false,
            has_native_function: false,
        }
    }
}

impl<'a> AstVisitor for FunctionVisitor<'a> {
    fn visit_expr_function(
        &mut self,
        _id: ExprId,
        func_id: FuncId,
        _node: &AstExprNode,
        node: &AstExprFunction,
    ) -> bool {
        let arena = self.arena;
        nux_luau_ast::visit::ast_stat_block_visit(arena, node.body, self);

        for &arg_id in self.arena.locals(node.args) {
            if let Some(arg) = self.arena.local(arg_id) {
                self.has_types |= arg.annotation.is_some();
            }
        }

        // this makes sure all functions that are used when compiling this one have been already added to the vector
        nux_luau_common::LUAU_ASSERT!(self.functions.iter().all(|&f| f != func_id));
        self.functions.push(func_id);

        if !self.has_native_function && node.has_native_attribute(self.arena) {
            self.has_native_function = true;
        }

        false
    }

    fn visit_stat_type_function(
        &mut self,
        _node: &AstStatNode,
        _stat: &AstStatTypeFunction,
    ) -> bool {
        false
    }
}
