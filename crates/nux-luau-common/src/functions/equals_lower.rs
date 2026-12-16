#[allow(non_snake_case)]
pub fn equalsLower(lhs: &[u8], rhs: &[u8]) -> bool {
    lhs.eq_ignore_ascii_case(rhs)
}
