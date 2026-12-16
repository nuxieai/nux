use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_imm::BcImm;
use crate::records::bc_inst::BcInst;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeGraphSerializer<'_, '_> {
    pub(crate) fn try_get_imm(&mut self, insn: &mut BcInst, index: u8) -> Option<&mut BcImm> {
        let Some(&inp) = insn.ops.get(index as usize) else {
            self.error = true;
            return None;
        };
        if inp.kind != BcOpKind::Imm {
            self.error = true;
            return None;
        }
        let Some(imm) = self.func.immediates.get_mut(inp.index as usize) else {
            self.error = true;
            return None;
        };
        Some(imm)
    }

    pub fn get_imm(&mut self, insn: &mut BcInst, index: u8) -> &mut BcImm {
        LUAU_ASSERT!((index as usize) < insn.ops.len());
        let inp = insn.ops.get(index as usize).copied().unwrap_or_default();
        if (index as usize) >= insn.ops.len()
            || inp.kind != BcOpKind::Imm
            || (inp.index as usize) >= self.func.immediates.len()
        {
            self.error = true;
        }
        LUAU_ASSERT!(inp.kind == BcOpKind::Imm);
        self.func.imm_op(inp)
    }
}
