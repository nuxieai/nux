use crate::records::bc_op::BcOp;
use crate::records::bc_op_hash::BcOpHash;
use nux_luau_common::records::dense_hash_table::DenseHasher;

impl BcOpHash {
    pub fn operator_call(&self, p: &BcOp) -> usize {
        let packed = ((p.kind as u64) << 32) | (p.index as u64);
        (packed ^ (packed >> 32)) as usize
    }
}

impl std::hash::BuildHasher for BcOpHash {
    type Hasher = std::collections::hash_map::DefaultHasher;
    fn build_hasher(&self) -> Self::Hasher {
        std::collections::hash_map::DefaultHasher::new()
    }
}

impl DenseHasher<BcOp> for BcOpHash {
    fn hash(&self, key: &BcOp) -> usize {
        self.operator_call(key)
    }
}
