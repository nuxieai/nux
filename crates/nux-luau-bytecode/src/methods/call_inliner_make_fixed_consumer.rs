use crate::records::bc_call::BcCall;
use crate::records::bc_call_fb::BcCallFB;
use crate::records::bc_op::BcOp;
use crate::records::bc_return::BcReturn;
use crate::records::bc_set_list::BcSetList;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> crate::records::call_inliner::CallInliner<'a> {
    pub fn make_fixed_consumer(&mut self, inst_op: BcOp) {
        let opcode = self
            .caller
            .instructions
            .get(inst_op.index as usize)
            .map(|inst| inst.op)
            .unwrap_or(LuauOpcode::LOP__COUNT);
        match opcode {
            LuauOpcode::LOP_SETLIST => {
                let mut set_list = BcSetList::<BcOp>::from(self.caller, inst_op);
                let count = set_list.params().len() as u32;
                if count == 0 {
                    set_list.base.detach();
                } else {
                    set_list.set_count(count);
                }
            }
            LuauOpcode::LOP_RETURN => {
                let mut ret = BcReturn::<BcOp>::from(self.caller, inst_op);
                let count = ret.values().len() as u32;
                ret.set_return_count(count);
            }
            LuauOpcode::LOP_CALLFB => {
                let mut call_fb = BcCallFB::<BcOp>::from(self.caller, inst_op);
                let count = call_fb.params().len() as u32;
                call_fb.set_param_count(count);
            }
            LuauOpcode::LOP_CALL => {
                let mut call = BcCall::<BcOp>::from(self.caller, inst_op);
                let count = call.params().len() as u32;
                call.set_param_count(count);
            }
            _ => {
                LUAU_ASSERT!(false, "unexpected fixed consumer opcode");
            }
        }
    }
}
