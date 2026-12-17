use crate::arena::{AstSlice, ExprId};

#[derive(Debug, Clone, Copy)]
#[allow(non_camel_case_types)]
pub struct AstExprInterpString {
    pub strings: AstSlice<AstSlice<u8>>,
    pub expressions: AstSlice<ExprId>,
}
