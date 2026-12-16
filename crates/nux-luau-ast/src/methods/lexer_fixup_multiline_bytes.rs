use crate::records::lexer::Lexer;
use alloc::vec::Vec;

impl Lexer<'static, 'static> {
    pub fn fixup_multiline_bytes(data: &mut Vec<u8>) {
        if data.is_empty() {
            return;
        }

        let mut src = 0usize;
        let mut dst = 0usize;

        // skip leading newline
        if data.get(src..src.saturating_add(2)) == Some(b"\r\n") {
            src = src.saturating_add(2);
        } else if data.get(src).copied() == Some(b'\n') {
            src = src.saturating_add(1);
        }

        // parse the rest of the string, converting newlines as we go
        while let Some(&b) = data.get(src) {
            if b == b'\r' && data.get(src.saturating_add(1)).copied() == Some(b'\n') {
                if let Some(slot) = data.get_mut(dst) {
                    *slot = b'\n';
                }
                dst = dst.saturating_add(1);
                src = src.saturating_add(2);
            } else {
                if let Some(slot) = data.get_mut(dst) {
                    *slot = b;
                }
                dst = dst.saturating_add(1);
                src = src.saturating_add(1);
            }
        }

        data.truncate(dst);
    }
}
