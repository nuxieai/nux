use crate::arena::{AstSlice, ExprId, LocalId};
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatLocal {
    pub vars: AstSlice<LocalId>,
    pub values: AstSlice<ExprId>,
    pub is_const: bool,
    pub is_exported: bool,
    pub keyword_location: Option<Location>,
    pub equals_sign_location: Option<Location>,
}
