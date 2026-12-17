use nux_luau_ast::arena::FuncId;

#[derive(Debug, Clone)]
pub struct InlineFrame {
    pub(crate) func: FuncId,
    pub(crate) local_offset: usize,
    pub(crate) target: u8,
    pub(crate) target_count: u8,
    pub(crate) return_jumps: alloc::vec::Vec<usize>,
}
