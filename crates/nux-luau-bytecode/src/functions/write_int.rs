extern crate alloc;
use alloc::vec::Vec;

pub(crate) fn write_int(ss: &mut Vec<u8>, value: i32) {
    let bytes = value.to_ne_bytes();
    ss.extend_from_slice(&bytes);
}

#[allow(non_snake_case)]
pub(crate) fn writeInt(ss: &mut Vec<u8>, value: i32) {
    write_int(ss, value);
}
