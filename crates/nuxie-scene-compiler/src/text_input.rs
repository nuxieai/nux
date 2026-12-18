//! Presentation of an editable string. The displayed text is never an input
//! value: placeholders and secure masking must not enter reverse conversion.

use std::borrow::Cow;

/// Names the non-rendering value within an artboard. Use the rendered field
/// identity, not its enclosing document owner: one owner can contain several
/// embedded inputs. Repeated occurrences resolve this name in their own scope.
pub fn editable_value_name(rendered_text_name: &str) -> String {
    format!("{rendered_text_name} editable value")
}

pub fn display_text<'a>(value: &'a str, placeholder: &'a str, secure: bool) -> Cow<'a, str> {
    if value.is_empty() {
        Cow::Borrowed(placeholder)
    } else if secure {
        Cow::Owned("•".repeat(value.chars().count()))
    } else {
        Cow::Borrowed(value)
    }
}

#[cfg(test)]
mod tests {
    use super::{display_text, editable_value_name};

    #[test]
    fn editable_endpoints_preserve_distinct_embedded_field_identities() {
        assert_ne!(
            editable_value_name("row/name"),
            editable_value_name("row/email"),
        );
        assert_eq!(editable_value_name("row/name"), "row/name editable value");
    }

    #[test]
    fn placeholder_is_presentation_only_for_both_field_types() {
        for secure in [false, true] {
            assert_eq!(display_text("", "Enter a value", secure), "Enter a value");
            assert_eq!(display_text("", "", secure), "");
        }
    }

    #[test]
    fn secure_presentation_masks_unicode_characters_not_utf8_bytes() {
        let value = "é🔒東京";
        assert_eq!(display_text(value, "Placeholder", false), value);
        assert_eq!(display_text(value, "Placeholder", true), "••••");
    }

    #[test]
    fn literal_bullets_and_placeholder_text_remain_ordinary_values() {
        assert_eq!(
            display_text("Enter a value", "Enter a value", false),
            "Enter a value"
        );
        assert_eq!(display_text("••", "Enter a value", false), "••");
        assert_eq!(display_text(" ", "Enter a value", false), " ");
        assert_eq!(display_text(" ", "Enter a value", true), "•");
    }
}
