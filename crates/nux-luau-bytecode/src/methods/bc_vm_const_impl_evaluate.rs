use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::functions::find_or_add_const::find_or_add_const;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_vm_const::{BcVmConst, BcVmConstValue};
use crate::records::bc_vm_const_impl::BcVmConstImpl;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl BcVmConstImpl {
    pub fn evaluate(
        &self,
        func: &mut BcFunction,
        lhs_op: &BcOp,
        rhs_op: &BcOp,
        op: LuauOpcode,
    ) -> Option<BcOp> {
        let (a, b) = {
            let lhs = func.const_op_ref(*lhs_op)?;
            let rhs = func.const_op_ref(*rhs_op)?;

            if lhs.kind != rhs.kind || lhs.kind != BcVmConstKind::Number {
                return None;
            }

            (lhs.value.as_number(), rhs.value.as_number())
        };
        let r = match op {
            LuauOpcode::LOP_ADD => a + b,
            LuauOpcode::LOP_SUB => a - b,
            LuauOpcode::LOP_MUL => a * b,
            LuauOpcode::LOP_DIV => a / b,
            LuauOpcode::LOP_MOD if b != 0.0 => a - (a / b).floor() * b,
            LuauOpcode::LOP_POW => a.powf(b),
            LuauOpcode::LOP_IDIV => (a / b).floor(),
            _ => return None,
        };

        let result = BcVmConst {
            kind: BcVmConstKind::Number,
            value: BcVmConstValue::Number(r),
        };
        Some(find_or_add_const(func, &result))
    }
}
