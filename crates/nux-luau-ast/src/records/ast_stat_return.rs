use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;

#[derive(Debug, Clone, Copy)]
#[allow(non_camel_case_types)]
pub struct AstStatReturn {
    pub list: AstArray<*mut AstExpr>,
}
