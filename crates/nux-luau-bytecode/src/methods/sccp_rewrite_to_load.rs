use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::constness::Constness;
use crate::records::bc_op::BcOp;
use crate::records::constness_lattice::ConstnessLattice;
use crate::records::sccp::Sccp;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn rewrite_to_load(&mut self, op: BcOp, lattice: ConstnessLattice) {
        let Some(used_ops) = self
            .func()
            .instructions
            .get(op.index as usize)
            .map(|inst| inst.ops.clone())
        else {
            return;
        };
        let (new_opcode, new_operand) = if lattice.kind == Constness::VmConstant {
            let Some(vm_const) = lattice.vm_const else {
                return;
            };
            (LuauOpcode::LOP_LOADK, vm_const)
        } else {
            let Some(imm) = lattice.imm_const else {
                return;
            };
            let imm_op = self.func_mut().add_imm_value(&imm);
            let opcode = if imm.kind == BcImmKind::Boolean {
                LuauOpcode::LOP_LOADB
            } else {
                LuauOpcode::LOP_LOADN
            };
            (opcode, imm_op)
        };
        for used_op in used_ops.iter().copied() {
            self.func_mut().erase_use(op, used_op);
        }
        if let Some(inst) = self.func_mut().instructions.get_mut(op.index as usize) {
            inst.ops.clear();
            inst.op = new_opcode;
            inst.ops.push(new_operand);
        }
    }
}
