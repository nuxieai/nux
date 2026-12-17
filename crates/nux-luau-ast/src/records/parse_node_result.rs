use crate::arena::{AstArena, BlockId, ExprId, StatId, TypeId};
use crate::records::ast_node::AstNode;
use crate::records::comment::Comment;
use crate::records::hot_comment::HotComment;
use crate::records::parse_error::ParseError;
use crate::type_aliases::cst_node_map::CstNodeMap;
use alloc::vec::Vec;

/// Empty-root sentinel provider for [`ParseNodeResult`].
pub trait ParseRoot {
    fn empty() -> Self;
}

impl<T> ParseRoot for *mut T {
    #[inline]
    fn empty() -> Self {
        core::ptr::null_mut()
    }
}

impl ParseRoot for ExprId {
    #[inline]
    fn empty() -> Self {
        ExprId::NONE
    }
}

impl ParseRoot for TypeId {
    #[inline]
    fn empty() -> Self {
        TypeId::NONE
    }
}

impl ParseRoot for StatId {
    #[inline]
    fn empty() -> Self {
        StatId::NONE
    }
}

impl ParseRoot for BlockId {
    #[inline]
    fn empty() -> Self {
        BlockId::NONE
    }
}

#[allow(non_camel_case_types)]
#[derive(Debug, Clone)]
pub struct ParseNodeResult<Root = *mut AstNode> {
    pub root: Root,
    pub lines: usize,
    pub hotcomments: Vec<HotComment>,
    pub errors: Vec<ParseError>,
    pub comment_locations: Vec<Comment>,
    pub arena: AstArena,
    pub cst_node_map: CstNodeMap,
}
