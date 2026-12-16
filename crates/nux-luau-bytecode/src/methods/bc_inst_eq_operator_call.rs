use crate::records::bc_inst::BcInst;
use crate::records::bc_inst_eq::BcInstEq;

impl BcInstEq {
    #[allow(non_snake_case)]
    pub fn call(&self, a: &BcInst, b: &BcInst) -> bool {
        if a.op != b.op || a.ops.len() != b.ops.len() {
            return false;
        }
        if a.ops.as_slice() != b.ops.as_slice() {
            return false;
        }
        true
    }
}
