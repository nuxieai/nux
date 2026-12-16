extern crate alloc;
use alloc::vec::Vec;

pub(crate) fn write_double(ss: &mut Vec<u8>, value: f64) {
    let bytes = value.to_le_bytes();
    ss.extend_from_slice(&bytes);
}

#[allow(non_snake_case)]
pub(crate) fn writeDouble(ss: &mut Vec<u8>, value: f64) {
    write_double(ss, value);
}
