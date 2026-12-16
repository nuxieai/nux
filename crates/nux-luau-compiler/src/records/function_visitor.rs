use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_stat_type_function::AstStatTypeFunction;
use nux_luau_ast::records::ast_visitor::AstVisitor;

#[derive(Debug)]
pub struct FunctionVisitor<'a> {
    pub(crate) functions: &'a mut Vec<*mut AstExprFunction>,
    pub(crate) has_types: bool,
    pub(crate) has_native_function: bool,
}

impl<'a> FunctionVisitor<'a> {
    pub fn new(functions: &'a mut Vec<*mut AstExprFunction>) -> Self {
        functions.reserve(16);
        Self {
            functions,
            has_types: false,
            has_native_function: false,
        }
    }
}

impl<'a> AstVisitor for FunctionVisitor<'a> {
    fn visit_expr_function(&mut self, node: &AstExprFunction) -> bool {
        unsafe {
            nux_luau_ast::visit::ast_stat_visit(
                node.body as *mut nux_luau_ast::records::ast_stat::AstStat,
                self,
            );
        }

        for arg_ptr in node.args.iter() {
            let arg = unsafe { &**arg_ptr };
            self.has_types |= !arg.annotation.is_null();
        }

        // this makes sure all functions that are used when compiling this one have been already added to the vector
        let node_ptr = core::ptr::from_ref(node) as *mut AstExprFunction;
        nux_luau_common::LUAU_ASSERT!(self.functions.iter().all(|&f| f != node_ptr));
        self.functions.push(node_ptr);

        if !self.has_native_function && node.has_native_attribute() {
            self.has_native_function = true;
        }

        false
    }

    fn visit_stat_type_function(&mut self, _node: &AstStatTypeFunction) -> bool {
        false
    }
}
