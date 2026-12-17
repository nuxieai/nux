use crate::arena::{AstSlice, StatId};
use crate::records::ast_stat_block::AstStatBlock;
use crate::records::location::Location;

impl AstStatBlock {
    pub fn new(location: Location, body: AstSlice<StatId>, has_end: bool) -> Self {
        Self {
            location,
            body,
            has_end,
            has_semicolon: false,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_block_ast_stat_block(
    location: Location,
    body: AstSlice<StatId>,
    has_end: bool,
) -> AstStatBlock {
    AstStatBlock::new(location, body, has_end)
}
