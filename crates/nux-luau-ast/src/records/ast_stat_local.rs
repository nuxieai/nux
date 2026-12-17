use crate::arena::{AstSlice, LocalId};
use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatLocal {
    pub vars: AstSlice<LocalId>,
    pub values: AstArray<*mut AstExpr>,
    pub is_const: bool,
    pub is_exported: bool,
    pub keyword_location: Option<Location>,
    pub equals_sign_location: Option<Location>,
}
