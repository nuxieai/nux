use crate::arena::{AstArena, LocalId};
use crate::records::ast_name::AstName;
use crate::records::position::Position;
use alloc::vec::Vec;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

#[derive(Debug, Clone)]
pub struct FragmentParseResumeSettings {
    pub(crate) arena: AstArena,
    pub(crate) local_map: DenseHashMap<AstName, LocalId>,
    pub(crate) local_stack: Vec<LocalId>,
    pub(crate) resume_position: Position,
}
