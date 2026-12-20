//! 1-based line/column source positions, spans, and Primer name validation.

/// A place in a file. Lines and columns count from one; a column counts
/// characters, not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Pos {
    pub line: u32,
    pub column: u32,
}

impl Pos {
    pub const fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }
}

/// Where a node is written. `start` is its first character and `end` is
/// the place just past its last one, so a node on one line spans
/// `end.column - start.column` characters. A node with lines beneath it
/// ends where the last of them ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: Pos,
    pub end: Pos,
}

impl Span {
    pub const fn new(start: Pos, end: Pos) -> Self {
        Self { start, end }
    }
}

/// Hyphen joining parts of a Primer name (`background-color`).
const NAME_JOIN: char = '-';

/// Whether a Primer name can start with `c`: a letter or `_`.
pub fn starts_name(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

/// Whether a Primer name carries on with `c`: a letter, a digit, or `_`.
pub fn in_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// How many characters of `chars` the name they start with takes: none
/// when they do not start one. Letters, digits and `_`, and a hyphen
/// between two of them, so `else-reset` is one name and `else;` starts
/// with the name `else`.
pub fn name_length(chars: &[char]) -> usize {
    if !chars.first().copied().is_some_and(starts_name) {
        return 0;
    }
    let mut length = 0usize;
    loop {
        length = length.saturating_add(
            chars
                .get(length..)
                .unwrap_or_default()
                .iter()
                .take_while(|c| in_name(**c))
                .count(),
        );
        let next = |ahead: usize| chars.get(length.saturating_add(ahead)).copied();
        if next(0) != Some(NAME_JOIN) || !next(1).is_some_and(char::is_alphanumeric) {
            return length;
        }
        length = length.saturating_add(1);
    }
}

/// Whether `text` reads as one name, whole: letters, digits and `_`,
/// starting with a letter or `_`, its parts joined by single `-`s
/// (`background-color`).
pub fn is_name(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    !chars.is_empty() && name_length(&chars) == chars.len()
}

/// Whether `text` reads as an attribute's name, whole: a name
/// ([`is_name`]), or `-` run into a name (`-primer-drag-timeline`), as the
/// reader reads `name=value` and `-name=value` on an element's line.
pub fn is_attribute_name(text: &str) -> bool {
    is_name(text.strip_prefix('-').unwrap_or(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_and_attribute_validation_matches_primer_rules() {
        assert!(is_name("opacity"));
        assert!(is_name("background-color"));
        assert!(is_name("_private_1"));
        assert!(!is_name(""));
        assert!(!is_name("-leading"));
        assert!(!is_name("trailing-"));
        assert!(!is_name("double--dash"));
        assert!(!is_name("123abc"));
        assert!(is_attribute_name("background-color"));
        assert!(is_attribute_name("-primer-drag-timeline"));
        assert!(!is_attribute_name("--double"));
        assert!(!is_attribute_name("-"));
    }
}
