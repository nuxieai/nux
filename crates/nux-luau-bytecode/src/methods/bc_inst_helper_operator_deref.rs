use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_inst::BcInst;
use crate::records::bc_inst_helper::BcInstHelper;

impl BcInstHelper<'_> {
    pub fn operator_deref(&self) -> Option<&BcInst> {
        if self.op.kind != BcOpKind::Inst {
            return None;
        }
        self.graph.instructions.get(self.op.index as usize)
    }
}
