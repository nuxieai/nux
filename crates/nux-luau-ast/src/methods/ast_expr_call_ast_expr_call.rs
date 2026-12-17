use crate::arena::{AstSlice, ExprId};
use crate::records::ast_expr_call::AstExprCall;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::location::Location;

impl AstExprCall {
    pub const fn new(
        func: ExprId,
        args: AstSlice<ExprId>,
        self_: bool,
        explicit_types: AstSlice<AstTypeOrPack>,
        arg_location: Location,
    ) -> Self {
        Self {
            func,
            type_arguments: explicit_types,
            args,
            self_,
            arg_location,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_call_ast_expr_call(
    func: ExprId,
    args: AstSlice<ExprId>,
    self_: bool,
    explicit_types: AstSlice<AstTypeOrPack>,
    arg_location: Location,
) -> AstExprCall {
    AstExprCall::new(func, args, self_, explicit_types, arg_location)
}
