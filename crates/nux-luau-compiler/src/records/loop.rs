use nux_luau_ast::arena::StatId;

#[derive(Debug, Clone, Copy)]
pub struct Loop {
    pub(crate) local_offset: usize,
    pub(crate) local_offset_continue: usize,
    pub(crate) continue_used: StatId,
}
