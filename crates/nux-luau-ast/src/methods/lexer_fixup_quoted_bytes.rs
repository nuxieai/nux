use crate::functions::is_digit_lexer::is_digit;
use crate::functions::is_hex_digit::is_hex_digit;
use crate::functions::is_space::is_space;
use crate::functions::to_utf_8::to_utf_8;
use crate::functions::unescape::unescape;
use crate::records::lexer::Lexer;
use alloc::vec::Vec;
use nux_luau_common::LUAU_ASSERT;

impl Lexer<'static, 'static> {
    #[allow(non_snake_case)]
    pub fn fixup_quoted_bytes(data: &mut Vec<u8>) -> bool {
        if data.is_empty() || !data.contains(&b'\\') {
            return true;
        }

        let size = data.len();
        let mut write = 0usize;
        let mut i = 0usize;

        while let Some(&b) = data.get(i) {
            if b != b'\\' {
                if let Some(slot) = data.get_mut(write) {
                    *slot = b;
                }
                write = write.saturating_add(1);
                i = i.saturating_add(1);
                continue;
            }

            let Some(&esc_byte) = data.get(i.saturating_add(1)) else {
                return false;
            };

            let escape = esc_byte as char;
            i = i.saturating_add(2); // skip \e

            match escape {
                '\n' => {
                    if let Some(slot) = data.get_mut(write) {
                        *slot = b'\n';
                    }
                    write = write.saturating_add(1);
                }

                '\r' => {
                    if let Some(slot) = data.get_mut(write) {
                        *slot = b'\n';
                    }
                    write = write.saturating_add(1);
                    if data.get(i).copied() == Some(b'\n') {
                        i = i.saturating_add(1);
                    }
                }

                '\0' => {
                    return false;
                }

                'x' => {
                    // hex escape codes are exactly 2 hex digits long
                    let Some(hex_slice) = data.get(i..i.saturating_add(2)) else {
                        return false;
                    };

                    let mut code: u32 = 0;

                    for &hb in hex_slice {
                        let ch = hb as char;
                        if !is_hex_digit(ch) {
                            return false;
                        }

                        // use or trick to convert to lower case
                        let digit = if is_digit(ch) {
                            (ch as u32).wrapping_sub('0' as u32)
                        } else {
                            ((ch as u32) | 32).wrapping_sub('a' as u32).wrapping_add(10)
                        };
                        code = code.wrapping_mul(16).wrapping_add(digit);
                    }

                    if let Some(slot) = data.get_mut(write) {
                        *slot = code as u8;
                    }
                    write = write.saturating_add(1);
                    i = i.saturating_add(2);
                }

                'z' => {
                    while data.get(i).is_some_and(|&c| is_space(c as char)) {
                        i = i.saturating_add(1);
                    }
                }

                'u' => {
                    // unicode escape codes are at least 3 characters including braces
                    if i.saturating_add(3) > size {
                        return false;
                    }

                    if data.get(i).copied() != Some(b'{') {
                        return false;
                    }
                    i = i.saturating_add(1);

                    if data.get(i).copied() == Some(b'}') {
                        return false;
                    }

                    let mut code: u32 = 0;

                    let mut found_brace = false;
                    for _ in 0..16 {
                        let Some(&ub) = data.get(i) else {
                            return false;
                        };

                        let ch = ub as char;

                        if ch == '}' {
                            found_brace = true;
                            break;
                        }

                        if !is_hex_digit(ch) {
                            return false;
                        }

                        // use or trick to convert to lower case.
                        // C++ `code` is `unsigned int` and wraps on overflow.
                        let digit = if is_digit(ch) {
                            (ch as u32).wrapping_sub('0' as u32)
                        } else {
                            ((ch as u32) | 32).wrapping_sub('a' as u32).wrapping_add(10)
                        };
                        code = code.wrapping_mul(16).wrapping_add(digit);
                        i = i.saturating_add(1);
                    }

                    if !found_brace || data.get(i).copied() != Some(b'}') {
                        return false;
                    }
                    i = i.saturating_add(1);

                    let Some(dst) = data.get_mut(write..) else {
                        return false;
                    };
                    let utf8_len = to_utf_8(dst, code);
                    if utf8_len == 0 {
                        return false;
                    }

                    write = write.saturating_add(utf8_len);
                }

                _ => {
                    if is_digit(escape) {
                        let mut code = (escape as u32).wrapping_sub('0' as u32);

                        for _ in 0..2 {
                            let Some(&db) = data.get(i) else {
                                break;
                            };
                            if !is_digit(db as char) {
                                break;
                            }

                            code = code
                                .wrapping_mul(10)
                                .wrapping_add((db as u32).wrapping_sub('0' as u32));
                            i = i.saturating_add(1);
                        }

                        if code > 255 {
                            return false;
                        }

                        if let Some(slot) = data.get_mut(write) {
                            *slot = code as u8;
                        }
                        write = write.saturating_add(1);
                    } else {
                        if let Some(slot) = data.get_mut(write) {
                            *slot = unescape(escape) as u8;
                        }
                        write = write.saturating_add(1);
                    }
                }
            }
        }

        LUAU_ASSERT!(write <= size);
        data.truncate(write);

        true
    }
}
