use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::bc_op_kind::BcOpKind;
use crate::enums::constness::Constness;
use crate::records::bc_op::BcOp;
use crate::records::constness_lattice::ConstnessLattice;
use crate::records::sccp::Sccp;
use nux_luau_common::enums::luau_capture_type::LuauCaptureType;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn visit_inst(&mut self, inst_op: BcOp) {
        let Some((opcode, ops, uses, block)) = self
            .func
            .instructions
            .get(inst_op.index as usize)
            .map(|inst| (inst.op, inst.ops.clone(), inst.uses.clone(), inst.block))
        else {
            return;
        };

        if opcode == LuauOpcode::LOP_CAPTURE {
            if let (Some(&op0), Some(&source)) = (ops.first(), ops.get(1)) {
                LUAU_ASSERT!(op0.kind == BcOpKind::Imm);
                if let Some(capture) = self.func.immediates.get(op0.index as usize).copied() {
                    if capture.kind == BcImmKind::Int
                        && capture.value.as_int() == LuauCaptureType::LCT_REF as i32
                    {
                        let previous = self
                            .state
                            .op_constness
                            .get_or_insert(source)
                            .copied()
                            .unwrap_or_default();
                        if previous.kind != Constness::NotAConstant
                            && matches!(source.kind, BcOpKind::Inst | BcOpKind::Phi)
                        {
                            self.state
                                .op_constness
                                .set(source, ConstnessLattice::from_kind(Constness::NotAConstant));
                            let source_uses = if source.kind == BcOpKind::Inst {
                                self.func
                                    .instructions
                                    .get(source.index as usize)
                                    .map(|i| i.uses.clone())
                                    .unwrap_or_default()
                            } else {
                                self.func
                                    .phis
                                    .get(source.index as usize)
                                    .map(|p| p.uses.clone())
                                    .unwrap_or_default()
                            };
                            self.ssa_worklist.extend(source_uses);
                        }
                    }
                }
            }
        }

        let lattice = self
            .interpreter
            .evaluate(&mut self.state, opcode, self.func, inst_op);
        let previous = self
            .state
            .op_constness
            .get_or_insert(inst_op)
            .copied()
            .unwrap_or_default();
        let new_value = lattice.merge(&previous);
        if new_value != previous {
            self.ssa_worklist.extend(uses);
        }

        for target in self.jump_targets(inst_op) {
            let block_index = target.block_op.index;
            if !target.dead {
                if let Some(uses) = self.block_uses.get_or_insert(block_index) {
                    uses.insert(block);
                }
                if !self.flow_worklist_set.contains(&target.block_op) {
                    self.flow_worklist.push_back(target.block_op);
                }
            }
        }
        self.state.op_constness.set(inst_op, new_value);
    }
}
