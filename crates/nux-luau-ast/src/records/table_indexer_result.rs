use crate::arena::TableIndexerId;
use crate::records::position::Position;

#[derive(Debug, Clone, Copy)]
pub struct TableIndexerResult {
    pub node: TableIndexerId,
    pub indexer_open_position: Position,
    pub indexer_close_position: Position,
    pub colon_position: Position,
}
