extern crate alloc;
use alloc::vec::Vec;

pub(crate) fn write_float(ss: &mut Vec<u8>, value: f32) {
    let bytes = value.to_le_bytes();
    ss.extend_from_slice(&bytes);
}

#[allow(non_snake_case)]
pub(crate) fn writeFloat(ss: &mut Vec<u8>, value: f32) {
    write_float(ss, value);
}
