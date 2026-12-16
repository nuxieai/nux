use crate::enums::constant_number_parse_result::ConstantNumberParseResult;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

#[allow(non_snake_case)]
pub fn parse_integer_64(result: &mut i64, data: &str, base: i32) -> ConstantNumberParseResult {
    LUAU_ASSERT!(base == 2 || base == 10 || base == 16);

    // We use a helper to simulate C strtoll/strtoull behavior on a substring.
    // The C++ code expects the string to end with 'i\0' after the number.
    if base == 10 {
        let Some(num_str) = data.strip_suffix('i') else {
            return ConstantNumberParseResult::Malformed;
        };
        if num_str.is_empty() || num_str.contains('i') {
            return ConstantNumberParseResult::Malformed;
        }

        match num_str.parse::<i64>() {
            Ok(val) => {
                *result = val;
                ConstantNumberParseResult::Ok
            }
            Err(e) => {
                if e.kind() == &core::num::IntErrorKind::PosOverflow
                    || e.kind() == &core::num::IntErrorKind::NegOverflow
                {
                    ConstantNumberParseResult::IntOverflow
                } else {
                    ConstantNumberParseResult::Malformed
                }
            }
        }
    } else {
        if nux_luau_common::FFlag::LuauNoDuplicateBinaryPrefix.get()
            && base == 2
            && (data.starts_with("0b") || data.starts_with("0B"))
        {
            return ConstantNumberParseResult::Malformed;
        }

        // hex and binary literals represent bit patterns covering the full uint64 range
        let Some(num_str) = data.strip_suffix('i') else {
            return ConstantNumberParseResult::Malformed;
        };
        if num_str.is_empty() || num_str.contains('i') {
            return ConstantNumberParseResult::Malformed;
        }

        match u64::from_str_radix(num_str, base as u32) {
            Ok(u) => {
                *result = u as i64;
                ConstantNumberParseResult::Ok
            }
            Err(e) => {
                if e.kind() == &core::num::IntErrorKind::PosOverflow {
                    if base == 2 {
                        ConstantNumberParseResult::BinOverflow
                    } else {
                        ConstantNumberParseResult::HexOverflow
                    }
                } else {
                    ConstantNumberParseResult::Malformed
                }
            }
        }
    }
}
