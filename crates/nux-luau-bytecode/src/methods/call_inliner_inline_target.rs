use crate::enums::bc_block_edge_kind::BcBlockEdgeKind;
use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_block_edge::BcBlockEdge;
use crate::records::bc_call_fb::BcCallFB;
use crate::records::bc_function::VmConst;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

const k_max_inliner_combined_stack_size: u8 = 250;

impl<'a> CallInliner<'a> {
    pub fn inline_target(&mut self, target_proto_id: u32) -> bool {
        LUAU_ASSERT!(self.validate());
        let mut new_max_stack_size: u32 =
            (self.caller.maxstacksize as u32).saturating_add(self.target.maxstacksize as u32);

        if self.target.is_vararg {
            new_max_stack_size = new_max_stack_size
                .wrapping_add((self.call_params.len() as u8).max(self.target.numparams) as u32);
        }

        if new_max_stack_size >= k_max_inliner_combined_stack_size as u32 {
            return false;
        }

        let (param_count, return_count, mut target_op) = {
            let mut call = BcCallFB::<VmConst>::from(self.caller, self.call_op);
            (call.param_count(), call.return_count(), call.target())
        };
        let (Some(param_count), Some(return_count)) = (param_count, return_count) else {
            return false;
        };
        if param_count < 0 || return_count < 0 {
            return false;
        }

        // inlining of upvalues is not supported yet
        if self.target.nups > 0 {
            return false;
        }

        self.caller.maxstacksize = new_max_stack_size as u8;

        let (prev_block_op, next_block_op) = self.split_block_on_op(self.call_op);

        if let Some(last_op) = self
            .caller
            .blocks
            .get(prev_block_op.index as usize)
            .and_then(|b| b.ops.back().copied())
        {
            if self
                .caller
                .instructions
                .get(last_op.index as usize)
                .is_some_and(|inst| inst.op == LuauOpcode::LOP_NAMECALL)
            {
                target_op = self.replace_namecall(last_op, prev_block_op);
            }
        }

        self.append_cmp_proto(prev_block_op, target_op, target_proto_id);

        // Seal the feedback slot of the inlined call.
        {
            let mut call = BcCallFB::<VmConst>::from(self.caller, self.call_op);
            call.set_fb_slot(u32::MAX);
        }

        self.allocate_graph_entities_for_target();
        self.fill_under_call_arguments();
        self.find_target_call_projections();

        if !self.migrate_blocks(next_block_op) {
            return false;
        }

        let caller_inlined_entry_op = self.map_block_op(self.target.entry_block);

        // Remove prevBlock fallthrough to call block from its predecessors
        let call_block = self
            .caller
            .instructions
            .get(self.call_op.index as usize)
            .map(|inst| inst.block)
            .unwrap_or_default();
        if let Some(call_blk) = self.caller.blocks.get_mut(call_block.index as usize) {
            let retained: Vec<_> = call_blk
                .predecessors
                .iter()
                .cloned()
                .filter(|p| !(p.kind == BcBlockEdgeKind::Fallthrough && p.target == prev_block_op))
                .collect();
            call_blk.predecessors.clear();
            for edge in retained {
                call_blk.predecessors.push_back(edge);
            }
        }

        if let Some(prev_blk) = self.caller.blocks.get_mut(prev_block_op.index as usize) {
            let mut found = false;
            for edge in prev_blk.successors.iter_mut() {
                if edge.kind == BcBlockEdgeKind::Fallthrough {
                    edge.target = caller_inlined_entry_op;
                    found = true;
                    break;
                }
            }
            if !found {
                prev_blk.successors.push_back(BcBlockEdge {
                    kind: BcBlockEdgeKind::Fallthrough,
                    target: caller_inlined_entry_op,
                });
            }
        }
        if let Some(entry_blk) = self
            .caller
            .blocks
            .get_mut(caller_inlined_entry_op.index as usize)
        {
            let mut found = false;
            for edge in entry_blk.predecessors.iter_mut() {
                if edge.kind == BcBlockEdgeKind::Fallthrough {
                    edge.target = prev_block_op;
                    found = true;
                    break;
                }
            }
            if !found {
                entry_blk.predecessors.push_back(BcBlockEdge {
                    kind: BcBlockEdgeKind::Fallthrough,
                    target: prev_block_op,
                });
            }
        }

        self.migrate_block_phis();
        self.migrate_instructions();
        self.replace_call_usages_with_return_phis();

        if let Some(next_blk) = self.caller.blocks.get_mut(next_block_op.index as usize) {
            for &return_op in &self.return_ops {
                if return_op.kind == BcOpKind::Phi {
                    next_blk.phis.push_back(return_op);
                }
            }
        }

        LUAU_ASSERT!(self.validate());

        true
    }
}
