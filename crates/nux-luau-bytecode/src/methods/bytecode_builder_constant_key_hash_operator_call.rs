use crate::enums::r#type::Type;
use crate::records::constant_key::ConstantKey;
use crate::records::constant_key_hash::ConstantKeyHash;

#[allow(non_snake_case)]
impl ConstantKeyHash {
    pub fn call(&self, key: &ConstantKey) -> usize {
        if key.r#type == Type::Type_Vectorf {
            let mut i0 = key.value as u32;
            let mut i1 = (key.value >> 32) as u32;
            let mut i2 = key.extra1 as u32;
            let mut i3 = (key.extra1 >> 32) as u32;

            // scramble bits to make sure that integer coordinates have entropy in lower bits
            i0 ^= i0 >> 17;
            i1 ^= i1 >> 17;
            i2 ^= i2 >> 17;
            i3 ^= i3 >> 17;

            // Optimized Spatial Hashing for Collision Detection of Deformable Objects
            let h = i0.wrapping_mul(73856093)
                ^ i1.wrapping_mul(19349663)
                ^ i2.wrapping_mul(83492791)
                ^ i3.wrapping_mul(39916801);

            h as usize
        } else if key.r#type == Type::Type_Vectord {
            let i0 = key.value ^ (key.value >> 32);
            let i1 = key.extra1 ^ (key.extra1 >> 32);
            let i2 = key.extra2 ^ (key.extra2 >> 32);
            let i3 = key.extra3 ^ (key.extra3 >> 32);

            let h = (i0.wrapping_mul(73856093) as u32)
                ^ (i1.wrapping_mul(19349663) as u32)
                ^ (i2.wrapping_mul(83492791) as u32)
                ^ (i3.wrapping_mul(39916801) as u32);

            h as usize
        } else {
            // finalizer from MurmurHash64B
            const M: u32 = 0x5bd1e995;

            let mut h1 = key.value as u32;
            let mut h2 = (key.value >> 32) as u32 ^ ((key.r#type as u32).wrapping_mul(M));

            h1 ^= h2 >> 18;
            h1 = h1.wrapping_mul(M);
            h2 ^= h1 >> 22;
            h2 = h2.wrapping_mul(M);
            h1 ^= h2 >> 17;
            h1 = h1.wrapping_mul(M);
            h2 ^= h1 >> 19;
            h2 = h2.wrapping_mul(M);

            // ... truncated to 32-bit output
            h2 as usize
        }
    }
}
