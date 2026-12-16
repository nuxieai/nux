use crate::enums::bc_imm_kind::BcImmKind;
use crate::enums::constness::Constness;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::constness_lattice::ConstnessLattice;
use crate::records::sccp_interpreter::SccpInterpreter;
use crate::records::sccp_state::SccpState;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> SccpInterpreter<'a> {
    pub fn evaluate_arith(
        &mut self,
        state: &mut SccpState,
        opcode: LuauOpcode,
        func: &mut BcFunction,
        inst_op: BcOp,
    ) -> ConstnessLattice {
        let Some((lhs, rhs)) = func.instructions.get(inst_op.index as usize).and_then(|i| {
            let lhs = *i.ops.first()?;
            let rhs = *i.ops.get(1)?;
            Some((lhs, rhs))
        }) else {
            return ConstnessLattice::from_kind(Constness::NotAConstant);
        };
        let lhs_constness = state.operand_lattice(&lhs);
        let rhs_constness = state.operand_lattice(&rhs);

        if lhs_constness.kind == Constness::ImmConstant
            && rhs_constness.kind == Constness::ImmConstant
        {
            let (Some(lhs_imm), Some(rhs_imm)) = (lhs_constness.imm_const, rhs_constness.imm_const)
            else {
                return ConstnessLattice::from_kind(Constness::NotAConstant);
            };

            if lhs_imm.kind == BcImmKind::Int && rhs_imm.kind == BcImmKind::Int {
                let lv = lhs_imm.value.as_int();
                let rv = rhs_imm.value.as_int();

                if rv == 0
                    && matches!(
                        opcode,
                        LuauOpcode::LOP_DIV | LuauOpcode::LOP_MOD | LuauOpcode::LOP_IDIV
                    )
                {
                    return ConstnessLattice::from_kind(Constness::NotAConstant);
                }

                if matches!(opcode, LuauOpcode::LOP_DIV | LuauOpcode::LOP_POW) {
                    return ConstnessLattice::from_kind(Constness::NotAConstant);
                }

                let lv64 = i64::from(lv);
                let rv64 = i64::from(rv);
                let result = match opcode {
                    LuauOpcode::LOP_ADD => lv64.wrapping_add(rv64),
                    LuauOpcode::LOP_SUB => lv64.wrapping_sub(rv64),
                    LuauOpcode::LOP_MUL => lv64.wrapping_mul(rv64),
                    LuauOpcode::LOP_MOD => {
                        let Some(mut remainder) = lv64.checked_rem(rv64) else {
                            return ConstnessLattice::from_kind(Constness::NotAConstant);
                        };
                        if remainder != 0 && ((lv < 0) != (rv < 0)) {
                            remainder = remainder.wrapping_add(rv64);
                        }
                        remainder
                    }
                    LuauOpcode::LOP_IDIV => {
                        let (Some(mut result), Some(rem)) =
                            (lv64.checked_div(rv64), lv64.checked_rem(rv64))
                        else {
                            return ConstnessLattice::from_kind(Constness::NotAConstant);
                        };
                        if result < 0 && rem != 0 {
                            result = result.wrapping_sub(1);
                        }
                        result
                    }
                    _ => {
                        LUAU_ASSERT!(false, "Unhandled opcode");
                        return ConstnessLattice::from_kind(Constness::NotAConstant);
                    }
                };

                if result < i64::from(i16::MIN) || result > i64::from(i16::MAX) {
                    return ConstnessLattice::from_kind(Constness::NotAConstant);
                }

                return ConstnessLattice::from_imm_const(
                    Constness::ImmConstant,
                    self.impl_.make_imm_int(result as i32),
                );
            }
        } else if lhs_constness.kind == Constness::VmConstant
            && rhs_constness.kind == Constness::VmConstant
        {
            if let (Some(lhs_vm), Some(rhs_vm)) = (lhs_constness.vm_const, rhs_constness.vm_const) {
                if let Some(vm_const) = self.impl_.evaluate(func, &lhs_vm, &rhs_vm, opcode) {
                    return ConstnessLattice::from_vm_const(Constness::VmConstant, vm_const);
                }
            }
            return ConstnessLattice::from_kind(Constness::NotAConstant);
        } else if lhs_constness.kind == Constness::Undetermined
            && rhs_constness.kind == Constness::Undetermined
        {
            return ConstnessLattice::from_kind(Constness::Undetermined);
        }

        ConstnessLattice::from_kind(Constness::NotAConstant)
    }
}
