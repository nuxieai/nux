use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::type_aliases::reg::Reg;

impl crate::records::bytecode_graph_serializer::BytecodeGraphSerializer<'_, '_> {
    fn get_register_depth(&mut self, op: BcOp, remaining_steps: usize) -> Reg {
        match op.kind {
            BcOpKind::Phi => {
                if let Some(&reg) = self.func.regs.get(&op) {
                    return reg;
                }
                if remaining_steps == 0 {
                    self.error = true;
                    return 0;
                }

                let first_op = self
                    .func
                    .phis
                    .get(op.index as usize)
                    .and_then(|phi| phi.ops.first().copied());
                let Some(first_op) = first_op else {
                    self.error = true;
                    return 0;
                };
                if first_op == op {
                    self.error = true;
                    return 0;
                }
                self.get_register_depth(first_op, remaining_steps.saturating_sub(1))
            }
            BcOpKind::Inst => {
                if let Some(&reg) = self.func.regs.get(&op) {
                    reg
                } else {
                    self.error = true;
                    0
                }
            }
            BcOpKind::Proj => {
                if remaining_steps == 0 {
                    self.error = true;
                    return 0;
                }
                let Some(proj) = self.func.projections.get(op.index as usize).copied() else {
                    self.error = true;
                    return 0;
                };
                let base = self.get_register_depth(proj.op, remaining_steps.saturating_sub(1));
                if self.error {
                    return 0;
                }
                let Some(sum) = u32::from(base).checked_add(proj.index) else {
                    self.error = true;
                    return 0;
                };
                if sum >= u32::from(self.func.maxstacksize) {
                    self.error = true;
                    return 0;
                }
                sum as Reg
            }
            BcOpKind::VmReg => {
                if op.index > u32::from(self.func.maxstacksize) {
                    self.error = true;
                    return 0;
                }
                op.index as Reg
            }
            _ => {
                self.error = true;
                0
            }
        }
    }

    pub fn get_register(&mut self, op: BcOp) -> Reg {
        let max_steps = self
            .func
            .phis
            .len()
            .saturating_add(self.func.projections.len())
            .saturating_add(1);
        self.get_register_depth(op, max_steps)
    }
}
