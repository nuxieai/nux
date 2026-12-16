extern crate alloc;

use alloc::vec::Vec;
use core::ffi::c_char;

pub(crate) fn escape_and_append_bytes(buffer: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.contains(&b'%') {
        for &character in bytes {
            buffer.push(character);

            if character == b'%' {
                buffer.push(b'%');
            }
        }
    } else {
        buffer.extend_from_slice(bytes);
    }
}

pub(crate) fn escape_and_append_c_chars(buffer: &mut Vec<u8>, chars: &[c_char]) {
    for &character in chars {
        let byte = character as u8;
        buffer.push(byte);
        if byte == b'%' {
            buffer.push(b'%');
        }
    }
}
