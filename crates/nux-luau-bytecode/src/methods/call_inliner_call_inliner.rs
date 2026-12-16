use crate::records::bc_call_fb::BcCallFB;
use crate::records::bc_function::{BcFunction, VmConst};
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

impl<'a> CallInliner<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn call_inliner(
        caller: &'a mut BcFunction,
        target: &'a mut BcFunction,
        call_op: BcOp,
        caller_fb_vec_size: u32,
    ) -> Self {
        let (call_params, target_reg) = {
            let call = BcCallFB::<VmConst>::from(caller, call_op);
            (call.params(), call.base.get_out_reg())
        };

        CallInliner {
            caller,
            target,
            call_op,
            call_params,
            target_reg,
            caller_fb_vec_size,
            caller_blocks_size_before_inline: 0,
            caller_inst_size_before_inline: 0,
            caller_vm_const_size_before_inline: 0,
            caller_proto_size_before_inline: 0,
            caller_up_val_size_before_inline: 0,
            return_ops: Vec::new(),
            call_projections: DenseHashSet::new(BcOp::new()),
            var_arg_moves: DenseHashMap::new(BcOp::new()),
            mapped_phis: DenseHashMap::new(BcOp::new()),
        }
    }
}
