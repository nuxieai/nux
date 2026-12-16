use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::constness::Constness;
use crate::records::bc_imm::{BcImm, BcImmValue};
use crate::records::bc_op::BcOp;
use crate::records::constness_lattice::ConstnessLattice;
use crate::records::sccp::Sccp;
use alloc::vec::Vec;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn arith_to_k(&mut self) {
        let block_count = self.func.blocks.len();
        for block_index in 0..block_count {
            if self
                .block_uses
                .get_or_insert(block_index as u32)
                .is_none_or(|uses| uses.is_empty())
            {
                continue;
            }
            let ops: Vec<BcOp> = self
                .func
                .blocks
                .get(block_index)
                .map(|b| b.ops.iter().copied().collect())
                .unwrap_or_default();
            let mut to_erase = Vec::new();
            for op in ops {
                let Some((opcode, operands)) = self
                    .func
                    .instructions
                    .get(op.index as usize)
                    .map(|inst| (inst.op, inst.ops.clone()))
                else {
                    continue;
                };
                let Some(mut k_opcode) = Self::arith_to_k_opcode(opcode) else {
                    continue;
                };
                if operands.len() != 2 {
                    continue;
                }
                let (Some(&lhs), Some(&rhs)) = (operands.first(), operands.get(1)) else {
                    continue;
                };
                let lhs_lattice = self.state.operand_lattice(&lhs);
                let rhs_lattice = self.state.operand_lattice(&rhs);
                let is_const_number = |lattice: &ConstnessLattice| {
                    lattice.kind == Constness::VmConstant
                        && lattice
                            .vm_const
                            .is_some_and(|vm| self.impl_.is_arithmetic_constant(self.func, &vm))
                };
                let (non_constant, constant, rk) = if is_const_number(&rhs_lattice)
                    && lhs_lattice.kind == Constness::NotAConstant
                {
                    (lhs, rhs_lattice, false)
                } else if is_const_number(&lhs_lattice)
                    && rhs_lattice.kind == Constness::NotAConstant
                    && matches!(
                        opcode,
                        LuauOpcode::LOP_ADD
                            | LuauOpcode::LOP_MUL
                            | LuauOpcode::LOP_SUB
                            | LuauOpcode::LOP_DIV
                    )
                {
                    let rk = if opcode == LuauOpcode::LOP_SUB {
                        k_opcode = LuauOpcode::LOP_SUBRK;
                        true
                    } else if opcode == LuauOpcode::LOP_DIV {
                        k_opcode = LuauOpcode::LOP_DIVRK;
                        true
                    } else {
                        false
                    };
                    (rhs, lhs_lattice, rk)
                } else {
                    continue;
                };
                let previous_constant = if non_constant == lhs { rhs } else { lhs };
                let Some(const_vm) = constant.vm_const else {
                    continue;
                };
                let value = self.impl_.as_number(self.func, &const_vm);
                if value == 0.0 {
                    if matches!(opcode, LuauOpcode::LOP_ADD | LuauOpcode::LOP_SUB) {
                        if let Some(inst) = self.func.instructions.get_mut(op.index as usize) {
                            inst.op = LuauOpcode::LOP_MOVE;
                        }
                        self.func.set_ops(op, &[non_constant]);
                    } else if opcode == LuauOpcode::LOP_MUL {
                        let immediate = self.func.add_imm_value(&BcImm {
                            kind: BcImmKind::Int,
                            value: BcImmValue::Int(0),
                        });
                        if let Some(inst) = self.func.instructions.get_mut(op.index as usize) {
                            inst.op = LuauOpcode::LOP_LOADN;
                        }
                        self.func.set_ops(op, &[immediate]);
                    } else if opcode == LuauOpcode::LOP_POW {
                        let immediate = self.func.add_imm_value(&BcImm {
                            kind: BcImmKind::Int,
                            value: BcImmValue::Int(1),
                        });
                        if let Some(inst) = self.func.instructions.get_mut(op.index as usize) {
                            inst.op = LuauOpcode::LOP_LOADN;
                        }
                        self.func.set_ops(op, &[immediate]);
                    }
                } else if value == 1.0 {
                    if matches!(
                        opcode,
                        LuauOpcode::LOP_MUL | LuauOpcode::LOP_POW | LuauOpcode::LOP_DIV
                    ) {
                        if let Some(inst) = self.func.instructions.get_mut(op.index as usize) {
                            inst.op = LuauOpcode::LOP_MOVE;
                        }
                        self.func.set_ops(op, &[non_constant]);
                    }
                } else {
                    if let Some(inst) = self.func.instructions.get_mut(op.index as usize) {
                        inst.op = k_opcode;
                    }
                    if rk {
                        self.func.set_ops(op, &[const_vm, non_constant]);
                    } else {
                        self.func.set_ops(op, &[non_constant, const_vm]);
                    }
                }
                to_erase.push(previous_constant);
            }
            for op in to_erase {
                self.erase_dead_producer(op);
            }
        }
    }
}
