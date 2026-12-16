use nux_luau_common::LUAU_ASSERT;

#[allow(non_snake_case)]
pub(crate) fn log2(mut v: i32) -> i32 {
    LUAU_ASSERT!(v != 0);

    let mut r: i32 = 0;

    while r < 30 && v >= (2i32 << r) {
        r = r.saturating_add(1);
    }

    r
}
