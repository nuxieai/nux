use crate::records::string_ref::StringRef;

pub fn bytecode_builder_get_string_hash_bytes(bytes: &[u8]) -> u32 {
    // Keep in sync with Lua 5.1's original hashing algorithm:
    // https://github.com/lua/lua/blob/v5.1.5/lstrlib.c (luaS_hash for short inputs)
    let mut h: u32 = bytes.len() as u32;

    for &ch in bytes.iter().rev() {
        h ^= (h << 5).wrapping_add(h >> 2).wrapping_add(ch as u32);
    }

    h
}

pub fn bytecode_builder_get_string_hash(key: &StringRef) -> u32 {
    bytecode_builder_get_string_hash_bytes(key.as_bytes())
}
