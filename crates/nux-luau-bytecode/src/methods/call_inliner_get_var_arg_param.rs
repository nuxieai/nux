use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> CallInliner<'a> {
    pub fn get_var_arg_param(&self, get_var_args_op: BcOp, idx: u32) -> BcOp {
        let param = self
            .var_arg_moves
            .get(&get_var_args_op)
            .and_then(|moves| moves.get(idx as usize))
            .copied();
        LUAU_ASSERT!(param.is_some());
        param.unwrap_or_default()
    }
}
