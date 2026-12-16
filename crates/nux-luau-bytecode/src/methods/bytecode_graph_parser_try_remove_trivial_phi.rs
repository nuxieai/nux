use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;

impl BytecodeGraphParser<'_> {
    pub fn try_remove_trivial_phi(&mut self, phi_op: BcOp) -> BcOp {
        let mut trivial_value = None;
        let Some(phi_ops) = self
            .func
            .phis
            .get(phi_op.index as usize)
            .map(|p| p.ops.clone())
        else {
            return phi_op;
        };
        for op in &phi_ops {
            if *op == phi_op || trivial_value == Some(*op) {
                continue;
            }
            if trivial_value.is_some() {
                return phi_op;
            }
            trivial_value = Some(*op);
        }

        let Some(&reg) = self.func.regs.get(&phi_op) else {
            return phi_op;
        };
        let trivial_value = trivial_value
            .unwrap_or_else(|| BcOp::bc_op_bc_op_kind_u32(BcOpKind::VmReg, reg as u32));
        let users = self
            .func
            .phis
            .get_mut(phi_op.index as usize)
            .map(|p| core::mem::take(&mut p.uses))
            .unwrap_or_default();

        for user in &users {
            if *user == phi_op {
                continue;
            }

            let mut replacements = 0usize;
            let user_ops = if user.kind == BcOpKind::Phi {
                self.func
                    .phis
                    .get_mut(user.index as usize)
                    .map(|p| &mut p.ops)
            } else {
                nux_luau_common::LUAU_ASSERT!(user.kind == BcOpKind::Inst);
                self.func
                    .instructions
                    .get_mut(user.index as usize)
                    .map(|inst| &mut inst.ops)
            };
            if let Some(user_ops) = user_ops {
                for op in user_ops.iter_mut() {
                    if *op == phi_op {
                        *op = trivial_value;
                        replacements = replacements.saturating_add(1);
                    }
                }
            }
            for _ in 0..replacements {
                self.func.record_use(trivial_value, *user);
            }
        }

        if let Some(block) = self.phi_block.remove(&phi_op) {
            if let Some(b) = self.func.blocks.get_mut(block.index as usize) {
                b.phis.retain(|op| *op != phi_op);
            }
            if let Some(producers) = self.producers.get_mut(block.index as usize) {
                if producers.cached.get(&reg) == Some(&phi_op) {
                    producers.cached.insert(reg, trivial_value);
                }
            }
        }

        for user in users {
            if user.kind == BcOpKind::Phi && user != phi_op {
                self.try_remove_trivial_phi(user);
            }
        }

        trivial_value
    }
}
