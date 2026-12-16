extern crate alloc;
use nux_luau_common::functions::read_var_int::try_read_var_int;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

pub(crate) fn read_string<'a>(
    strings: &'a [&'a [u8]],
    data: &[u8],
    offset: &mut usize,
) -> &'a [u8] {
    let Some(string_id) = try_read_var_int(data, offset) else {
        return &[];
    };
    LUAU_ASSERT!(string_id as usize <= strings.len());

    (string_id as usize)
        .checked_sub(1)
        .and_then(|idx| strings.get(idx).copied())
        .unwrap_or(&[])
}
