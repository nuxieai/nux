extern crate alloc;

use alloc::vec::Vec;

pub fn split(mut s: &str, delimiter: char) -> Vec<&str> {
    let mut result = Vec::new();

    while !s.is_empty() {
        if let Some((head, tail)) = s.split_once(delimiter) {
            result.push(head);
            s = tail;
        } else {
            result.push(s);
            break;
        }
    }

    result
}
