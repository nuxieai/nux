use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_call_fb::BcCallFB;
use crate::records::bc_function::VmConst;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use alloc::vec::Vec;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> CallInliner<'a> {
    pub fn migrate_instructions(&mut self) {
        let call_line = self
            .caller
            .instructions
            .get(self.call_op.index as usize)
            .map(|inst| inst.line)
            .unwrap_or(0);
        let target_insts_len = self.target.instructions.len() as u32;
        for i in 0..target_insts_len {
            let target_insn_op = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Inst, i);
            let caller_insn_op = BcOp::bc_op_bc_op_kind_u32(
                BcOpKind::Inst,
                self.caller_inst_size_before_inline.saturating_add(i),
            );
            let Some(target_inst_data) = self.target.instructions.get(i as usize).cloned() else {
                break;
            };
            let target_ops: Vec<BcOp> = target_inst_data.ops.iter().copied().collect();
            let target_reg = self.target.regs.get(&target_insn_op).copied();
            let is_multi_consumer = match target_inst_data.op {
                LuauOpcode::LOP_SETLIST
                | LuauOpcode::LOP_RETURN
                | LuauOpcode::LOP_CALLFB
                | LuauOpcode::LOP_CALL => {
                    let imm_idx = if target_inst_data.op == LuauOpcode::LOP_SETLIST {
                        1
                    } else {
                        0
                    };
                    target_inst_data
                        .ops
                        .get(imm_idx)
                        .and_then(|imm_op| self.target.immediates.get(imm_op.index as usize))
                        .is_some_and(|imm| imm.value.as_int() < 0)
                }
                _ => false,
            };

            if target_inst_data.op == LuauOpcode::LOP_RETURN
                || target_inst_data.op == LuauOpcode::LOP_GETVARARGS
                || target_inst_data.op == LuauOpcode::LOP_PREPVARARGS
            {
                continue;
            }

            LUAU_ASSERT!(target_inst_data.block.kind == BcOpKind::Block);
            let mapped_block = BcOp::bc_op_bc_op_kind_u32(
                BcOpKind::Block,
                self.caller_blocks_size_before_inline
                    .saturating_add(target_inst_data.block.index),
            );
            if let Some(inst) = self
                .caller
                .instructions
                .get_mut(caller_insn_op.index as usize)
            {
                inst.op = target_inst_data.op;
                inst.block = mapped_block;
                inst.line = call_line;
            }

            let last = target_ops.last().copied().unwrap_or_default();
            let last_is_get_var_arg = last.kind == BcOpKind::Inst
                && self
                    .target
                    .instructions
                    .get(last.index as usize)
                    .is_some_and(|inst| inst.op == LuauOpcode::LOP_GETVARARGS);

            if self.target.is_vararg && is_multi_consumer && last_is_get_var_arg {
                for inp in target_ops {
                    if inp != last {
                        let mapped = self.map_to_caller_op(inp);
                        self.caller.add_use_inst(caller_insn_op, mapped);
                    } else {
                        LUAU_ASSERT!(self.var_arg_moves.contains_key(&inp));
                        if let Some(moves) = self.var_arg_moves.get(&inp).cloned() {
                            for move_op in moves {
                                self.caller.add_use_inst(caller_insn_op, move_op);
                            }
                        }
                    }
                }
                self.make_fixed_consumer(caller_insn_op);
            } else {
                for inp in target_ops {
                    let mapped = self.map_to_caller_op(inp);
                    self.caller.add_use_inst(caller_insn_op, mapped);
                }
            }

            if let Some(reg) = target_reg {
                let mapped_reg = self.map_to_caller_reg(reg);
                self.caller.regs.insert(caller_insn_op, mapped_reg);
            }

            if self
                .caller
                .instructions
                .get(caller_insn_op.index as usize)
                .is_some_and(|inst| inst.op == LuauOpcode::LOP_CALLFB)
            {
                let mut fb_call = BcCallFB::<VmConst>::from(self.caller, caller_insn_op);
                if let Some(fb_slot) = fb_call.fb_slot() {
                    if fb_slot != -1 {
                        fb_call.set_fb_slot((fb_slot as u32).wrapping_add(self.caller_fb_vec_size));
                    }
                }
            }
        }
    }
}
