use crate::records::bc_inst_hash::BcInstHash;
use crate::records::bc_op::BcOp;

impl BcInstHash {
    pub fn mix_u32_bc_op(h: u32, op: BcOp) -> u32 {
        let h = Self::mix_u32_u32(h, op.kind as u32);
        Self::mix_u32_u32(h, op.index)
    }
}
