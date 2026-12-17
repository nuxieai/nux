use crate::arena::AstArena;
use crate::records::ast_attr::AstAttrType;
use crate::records::ast_expr_function::AstExprFunction;

impl AstExprFunction {
    pub fn has_native_attribute(&self, arena: &AstArena) -> bool {
        self.has_attribute(arena, AstAttrType::Native)
    }
}

#[allow(non_snake_case)]
pub fn ast_expr_function_has_native_attribute(this: &AstExprFunction, arena: &AstArena) -> bool {
    this.has_native_attribute(arena)
}
