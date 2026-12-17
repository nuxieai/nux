use crate::arena::ExprId;

#[derive(Debug, Clone, Copy)]
pub struct AstExprUnary {
    pub op: AstExprUnaryOp,
    pub expr: ExprId,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(non_camel_case_types)]
pub enum AstExprUnaryOp {
    Not,
    Minus,
    Len,
}

#[allow(non_upper_case_globals)]
impl AstExprUnary {
    pub const Not: AstExprUnaryOp = AstExprUnaryOp::Not;
    pub const Minus: AstExprUnaryOp = AstExprUnaryOp::Minus;
    pub const Len: AstExprUnaryOp = AstExprUnaryOp::Len;
}

pub type AstExprUnary_Op = AstExprUnaryOp;
