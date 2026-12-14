use crate::enums::bc_vm_const_kind::BcVmConstKind;
use crate::records::bc_vm_const::{BcVmConst, BcVmConstValue};

impl BcVmConst {
    pub fn new() -> Self {
        Self {
            kind: BcVmConstKind::Nil,
            value: BcVmConstValue::Nil,
        }
    }
}

impl Default for BcVmConst {
    fn default() -> Self {
        Self::new()
    }
}
