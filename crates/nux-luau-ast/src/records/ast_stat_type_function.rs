use crate::records::ast_expr_function::AstExprFunction;
use crate::records::ast_name::AstName;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatTypeFunction {
    pub name: AstName,
    pub name_location: Location,
    pub body: *mut AstExprFunction,
    pub exported: bool,
    pub has_errors: bool,
}
