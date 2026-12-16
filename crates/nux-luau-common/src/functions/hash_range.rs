pub fn hash_bytes(data: &[u8]) -> usize {
    let mut hash: u32 = 2166136261;

    for &byte in data {
        hash ^= byte as u32;
        hash = hash.wrapping_mul(16777619);
    }

    hash as usize
}

#[allow(non_snake_case)]
pub fn hashRange(data: &[u8]) -> usize {
    hash_bytes(data)
}
