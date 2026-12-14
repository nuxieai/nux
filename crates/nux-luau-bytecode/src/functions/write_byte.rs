extern crate alloc;
use alloc::vec::Vec;

pub(crate) fn write_byte(ss: &mut Vec<u8>, value: u8) {
    ss.push(value);
}

#[allow(non_snake_case)]
pub(crate) fn writeByte(ss: &mut Vec<u8>, value: u8) {
    write_byte(ss, value);
}
