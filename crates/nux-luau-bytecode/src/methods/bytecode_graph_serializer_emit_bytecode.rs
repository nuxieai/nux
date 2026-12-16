use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::enums::bc_block_flag::BcBlockFlag;
use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_block::BcBlock;
use crate::records::bc_function::VmConst;
use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_jump::BcJump;
use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;
use alloc::vec::Vec;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn emit_bytecode(&mut self) -> Vec<u32> {
        let schedule = self.reschedule();
        let mut insns_pc: Vec<u32> = Vec::new();
        insns_pc.resize(self.func.instructions.len(), u32::MAX);

        for (i, &block_op) in schedule.iter().enumerate() {
            let fallthrough = self
                .func
                .blocks
                .get(block_op.index as usize)
                .and_then(|block| {
                    block
                        .successors
                        .iter()
                        .find(|edge| edge.kind == BcBlockEdgeKind::Fallthrough)
                        .map(|edge| edge.target)
                });
            if let Some(fallthrough_op) = fallthrough {
                let Some(target_block) = self.func.blocks.get(fallthrough_op.index as usize) else {
                    self.error = true;
                    continue;
                };
                let is_live = (target_block.flags & BcBlockFlag::Dead as u8) == 0;
                let next_block = schedule.get(i.saturating_add(1)).copied();
                if fallthrough_op != self.func.exit_block
                    && is_live
                    && next_block != Some(fallthrough_op)
                {
                    let mut jump = BcJump::<VmConst>::create(self.func);
                    jump.set_target(fallthrough_op);
                    jump.append_to(block_op);
                    insns_pc.resize(self.func.instructions.len(), u32::MAX);
                }
            }
            let Some(ops) = self
                .func
                .blocks
                .get_mut(block_op.index as usize)
                .map(|block| {
                    block.startpc = self.bcb.get_debug_pc();
                    block.ops.clone()
                })
            else {
                self.error = true;
                continue;
            };
            for op in ops {
                if op.kind != BcOpKind::Inst {
                    self.error = true;
                    continue;
                }
                let Some(slot) = insns_pc.get_mut(op.index as usize) else {
                    self.error = true;
                    continue;
                };
                *slot = self.bcb.get_debug_pc();
                self.emit_instruction(op);
            }
        }

        let mut jumps = core::mem::take(&mut self.jumps);
        for jump in jumps.iter_mut() {
            self.patch_jump(jump);
        }
        self.jumps = jumps;

        if self.error {
            Vec::new()
        } else {
            insns_pc
        }
    }
}
