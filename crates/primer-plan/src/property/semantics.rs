//! The engine's roles of a semantic record, which a screen reader reads,
//! as the one conversion writes a role the machine works out
//! ([`super::ValueKind::Role`], [`super::ValueKind::TextRole`],
//! [`super::ValueKind::Enablable`]).

/// A record's `role`: a button.
pub const ROLE_BUTTON: u32 = 1;
/// A record's `role`: a switch control (`toggle`).
pub const ROLE_SWITCH: u32 = 4;
/// A record's `role`: a slider (`slider`).
pub const ROLE_SLIDER: u32 = 5;
/// A record's `role`: a text field.
pub const ROLE_TEXT_FIELD: u32 = 6;
/// A record's `role`: a text.
pub const ROLE_TEXT: u32 = 7;
/// A record's `role`: an image.
pub const ROLE_IMAGE: u32 = 8;
/// A record's `role`: a group.
pub const ROLE_GROUP: u32 = 9;
/// A record's `role`: a progress bar (`progress`). Uses `ROLE_GROUP` until the
/// runtime defines a dedicated `ProgressBar` semantic role, carrying the
/// percentage string in `SemanticData.value`.
pub const ROLE_PROGRESS_BAR: u32 = ROLE_GROUP;
/// A record's `role`: a radio group.
pub const ROLE_RADIO_GROUP: u32 = 16;
/// A record's `role`: a radio button.
pub const ROLE_RADIO: u32 = 17;
/// A record's `traitFlags` bit that gives it a disabled state (Enablable).
pub const ENABLABLE: u32 = 1 << 5;

/// The engine's role for each of the language's roles, by its word.
pub const ROLE_WORDS: [(&str, u32); 5] =
    [("image", ROLE_IMAGE), ("group", ROLE_GROUP), ("radiogroup", ROLE_RADIO_GROUP), ("button", ROLE_BUTTON), ("radio", ROLE_RADIO)];

/// The engine's role for the language's role `word`; `None` for a word
/// that is none of the roles.
pub fn role_named(word: &str) -> Option<u32> {
    ROLE_WORDS.iter().find(|(role, _)| *role == word).map(|(_, engine)| *engine)
}

/// Whether the language's role `word` is `button`.
pub fn pressable_named(word: &str) -> bool {
    role_named(word) == Some(ROLE_BUTTON)
}
