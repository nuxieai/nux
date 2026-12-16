use crate::functions::is_whitespace::isWhitespace;

#[allow(non_snake_case)]
pub fn strip(mut s: &str) -> &str {
    while let Some(c) = s.chars().next() {
        if !isWhitespace(c) {
            break;
        }
        s = s.get(c.len_utf8()..).unwrap_or("");
    }

    while let Some(c) = s.chars().next_back() {
        if !isWhitespace(c) {
            break;
        }
        s = s.get(..s.len().saturating_sub(c.len_utf8())).unwrap_or("");
    }

    s
}
