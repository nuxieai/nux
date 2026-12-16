use crate::records::table_shape::TableShape;
use crate::records::table_shape_hash::TableShapeHash;

impl TableShapeHash {
    #[allow(non_snake_case)]
    pub fn operator_call(&self, v: &TableShape) -> usize {
        // FNV-1a inspired hash (note that we feed integers instead of bytes)
        let mut hash: u32 = 2166136261;

        for (&k, &c) in v
            .keys
            .iter()
            .zip(v.constants.iter())
            .take(v.length as usize)
        {
            hash ^= k as u32;
            hash = hash.wrapping_mul(16777619);

            if v.hasConstants {
                hash ^= c as u32;
                hash = hash.wrapping_mul(16777619);
            }
        }

        hash as usize
    }
}
