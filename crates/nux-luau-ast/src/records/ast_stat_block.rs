use crate::arena::{AstSlice, StatId};
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatBlock {
    pub location: Location,
    pub body: AstSlice<StatId>,
    pub has_end: bool,
    pub has_semicolon: bool,
}
