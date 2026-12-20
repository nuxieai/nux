//! What an `input`'s field of one line does to text typed into it, so the
//! checker, the test harness and the machine's driver count and keep the
//! text the engine keeps; the keyboard it asks for ([`InputKind`]); how a
//! control is drawn ([`Appearance`]); which control an island row names
//! ([`ControlKind`]); and how a `slider` clamps and snaps its value.

/// `appearance="platform"` or `appearance="custom"`: whether a control is
/// drawn by the platform as a native island or by our engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    Platform,
    Custom,
}

impl Appearance {
    /// Every appearance, in order.
    pub const ALL: [Appearance; 2] = [Appearance::Platform, Appearance::Custom];

    /// The word `appearance=` takes for it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Appearance::Platform => "platform",
            Appearance::Custom => "custom",
        }
    }

    /// The appearance `word` names, if it names one.
    pub fn from_word(word: &str) -> Option<Appearance> {
        Appearance::ALL.into_iter().find(|appearance| appearance.as_str() == word)
    }

    /// Its number in an island row (`crate::IslandRow::appearance`).
    pub const fn number(self) -> u8 {
        match self {
            Appearance::Platform => 0,
            Appearance::Custom => 1,
        }
    }

    /// The appearance numbered `number`, if valid.
    pub const fn from_number(number: u8) -> Option<Appearance> {
        match number {
            0 => Some(Appearance::Platform),
            1 => Some(Appearance::Custom),
            _ => None,
        }
    }
}

/// Which control an island row describes (`crate::IslandRow::control_kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControlKind {
    #[default]
    Input,
    Button,
    Toggle,
    Slider,
    Select,
}

impl ControlKind {
    /// Every control kind, in wire order.
    pub const ALL: [ControlKind; 5] = [
        ControlKind::Input,
        ControlKind::Button,
        ControlKind::Toggle,
        ControlKind::Slider,
        ControlKind::Select,
    ];

    /// Its number in an island row (`crate::IslandRow::control_kind`).
    pub const fn number(self) -> u8 {
        match self {
            ControlKind::Input => 0,
            ControlKind::Button => 1,
            ControlKind::Toggle => 2,
            ControlKind::Slider => 3,
            ControlKind::Select => 4,
        }
    }

    /// The control kind numbered `number`, if valid.
    pub const fn from_number(number: u8) -> Option<ControlKind> {
        match number {
            0 => Some(ControlKind::Input),
            1 => Some(ControlKind::Button),
            2 => Some(ControlKind::Toggle),
            3 => Some(ControlKind::Slider),
            4 => Some(ControlKind::Select),
            _ => None,
        }
    }
}

/// Clamps `value` to `[min, max]` and snaps it to `step` (from `min`) when
/// `step` is `Some(s)` with `s > 0.0` and finite. Normalizes `-0.0` to `0.0`.
pub fn snap_slider(value: f64, min: f64, max: f64, step: Option<f64>) -> f64 {
    if !min.is_finite() || !max.is_finite() {
        return 0.0;
    }
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    let clamped = if value.is_finite() { value.clamp(lo, hi) } else { lo };
    let snapped = match step {
        Some(s) if s.is_finite() && s > 0.0 => {
            let steps = ((clamped - lo) / s).round();
            (lo + steps * s).clamp(lo, hi)
        }
        _ => clamped,
    };
    if snapped == 0.0 { 0.0 } else { snapped }
}

/// `type="email"`: the keyboard an `input` asks for. With no `type` it is
/// [`Self::Text`]. [`Self::Password`] also hides what is typed, on the
/// screen and from a screen reader. A host reads it from the `input`'s
/// island row ([`crate::IslandRow::input_kind`], [`Self::number`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputKind {
    #[default]
    Text,
    Email,
    Password,
    Search,
    Tel,
    Url,
    Number,
}

impl InputKind {
    /// Every kind, in the order `type` names them.
    pub const ALL: [InputKind; 7] = [InputKind::Text, InputKind::Email, InputKind::Password, InputKind::Search, InputKind::Tel, InputKind::Url, InputKind::Number];

    /// The word `type=` takes for it.
    pub const fn as_str(self) -> &'static str {
        match self {
            InputKind::Text => "text",
            InputKind::Email => "email",
            InputKind::Password => "password",
            InputKind::Search => "search",
            InputKind::Tel => "tel",
            InputKind::Url => "url",
            InputKind::Number => "number",
        }
    }

    /// The kind `word` names, if it names one.
    pub fn from_word(word: &str) -> Option<InputKind> {
        InputKind::ALL.into_iter().find(|kind| kind.as_str() == word)
    }

    /// Its number in an island row: its place in [`Self::ALL`].
    pub const fn number(self) -> u8 {
        match self {
            InputKind::Text => 0,
            InputKind::Email => 1,
            InputKind::Password => 2,
            InputKind::Search => 3,
            InputKind::Tel => 4,
            InputKind::Url => 5,
            InputKind::Number => 6,
        }
    }

    /// Whether what is typed is hidden.
    pub const fn hides_text(self) -> bool {
        matches!(self, InputKind::Password)
    }
}

/// `autocomplete="one-time-code"`: the autofill / suggestion hint an `input`
/// asks the platform keyboard for. With no `autocomplete` it is [`Self::Unspecified`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputAutocomplete {
    #[default]
    Unspecified,
    Off,
    OneTimeCode,
    Tel,
    Email,
    Name,
    GivenName,
    FamilyName,
    Username,
    NewPassword,
    CurrentPassword,
    PostalCode,
}

impl InputAutocomplete {
    /// Every autocomplete hint, in wire order (`Unspecified` = 0, then the 11 authored words).
    pub const ALL: [InputAutocomplete; 12] = [
        InputAutocomplete::Unspecified,
        InputAutocomplete::Off,
        InputAutocomplete::OneTimeCode,
        InputAutocomplete::Tel,
        InputAutocomplete::Email,
        InputAutocomplete::Name,
        InputAutocomplete::GivenName,
        InputAutocomplete::FamilyName,
        InputAutocomplete::Username,
        InputAutocomplete::NewPassword,
        InputAutocomplete::CurrentPassword,
        InputAutocomplete::PostalCode,
    ];

    /// The 11 authored words `autocomplete=` takes, in wire order.
    pub const AUTHORED: [InputAutocomplete; 11] = [
        InputAutocomplete::Off,
        InputAutocomplete::OneTimeCode,
        InputAutocomplete::Tel,
        InputAutocomplete::Email,
        InputAutocomplete::Name,
        InputAutocomplete::GivenName,
        InputAutocomplete::FamilyName,
        InputAutocomplete::Username,
        InputAutocomplete::NewPassword,
        InputAutocomplete::CurrentPassword,
        InputAutocomplete::PostalCode,
    ];

    /// The word `autocomplete=` takes for it (`""` for [`Self::Unspecified`]).
    pub const fn as_str(self) -> &'static str {
        match self {
            InputAutocomplete::Unspecified => "",
            InputAutocomplete::Off => "off",
            InputAutocomplete::OneTimeCode => "one-time-code",
            InputAutocomplete::Tel => "tel",
            InputAutocomplete::Email => "email",
            InputAutocomplete::Name => "name",
            InputAutocomplete::GivenName => "given-name",
            InputAutocomplete::FamilyName => "family-name",
            InputAutocomplete::Username => "username",
            InputAutocomplete::NewPassword => "new-password",
            InputAutocomplete::CurrentPassword => "current-password",
            InputAutocomplete::PostalCode => "postal-code",
        }
    }

    /// The hint `word` names, if it names one of the authored words.
    pub fn from_word(word: &str) -> Option<InputAutocomplete> {
        InputAutocomplete::AUTHORED.into_iter().find(|hint| hint.as_str() == word)
    }

    /// Its number in an island row (`crate::IslandRow::autocomplete`).
    pub const fn number(self) -> u8 {
        match self {
            InputAutocomplete::Unspecified => 0,
            InputAutocomplete::Off => 1,
            InputAutocomplete::OneTimeCode => 2,
            InputAutocomplete::Tel => 3,
            InputAutocomplete::Email => 4,
            InputAutocomplete::Name => 5,
            InputAutocomplete::GivenName => 6,
            InputAutocomplete::FamilyName => 7,
            InputAutocomplete::Username => 8,
            InputAutocomplete::NewPassword => 9,
            InputAutocomplete::CurrentPassword => 10,
            InputAutocomplete::PostalCode => 11,
        }
    }

    /// The hint numbered `number`, if valid.
    pub const fn from_number(number: u8) -> Option<InputAutocomplete> {
        match number {
            0 => Some(InputAutocomplete::Unspecified),
            1 => Some(InputAutocomplete::Off),
            2 => Some(InputAutocomplete::OneTimeCode),
            3 => Some(InputAutocomplete::Tel),
            4 => Some(InputAutocomplete::Email),
            5 => Some(InputAutocomplete::Name),
            6 => Some(InputAutocomplete::GivenName),
            7 => Some(InputAutocomplete::FamilyName),
            8 => Some(InputAutocomplete::Username),
            9 => Some(InputAutocomplete::NewPassword),
            10 => Some(InputAutocomplete::CurrentPassword),
            11 => Some(InputAutocomplete::PostalCode),
            _ => None,
        }
    }
}

/// `return-key="done"`: the action key label / glyph an `input` asks the
/// platform keyboard to show. With no `return-key` it is [`Self::Default`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputReturnKey {
    #[default]
    Default,
    Done,
    Next,
    Go,
    Search,
    Send,
    Continue,
}

impl InputReturnKey {
    /// Every return-key hint, in wire order.
    pub const ALL: [InputReturnKey; 7] = [
        InputReturnKey::Default,
        InputReturnKey::Done,
        InputReturnKey::Next,
        InputReturnKey::Go,
        InputReturnKey::Search,
        InputReturnKey::Send,
        InputReturnKey::Continue,
    ];

    /// The word `return-key=` takes for it.
    pub const fn as_str(self) -> &'static str {
        match self {
            InputReturnKey::Default => "default",
            InputReturnKey::Done => "done",
            InputReturnKey::Next => "next",
            InputReturnKey::Go => "go",
            InputReturnKey::Search => "search",
            InputReturnKey::Send => "send",
            InputReturnKey::Continue => "continue",
        }
    }

    /// The return key `word` names, if it names one.
    pub fn from_word(word: &str) -> Option<InputReturnKey> {
        InputReturnKey::ALL.into_iter().find(|key| key.as_str() == word)
    }

    /// Its number in an island row (`crate::IslandRow::return_key`).
    pub const fn number(self) -> u8 {
        match self {
            InputReturnKey::Default => 0,
            InputReturnKey::Done => 1,
            InputReturnKey::Next => 2,
            InputReturnKey::Go => 3,
            InputReturnKey::Search => 4,
            InputReturnKey::Send => 5,
            InputReturnKey::Continue => 6,
        }
    }

    /// The return key numbered `number`, if valid.
    pub const fn from_number(number: u8) -> Option<InputReturnKey> {
        match number {
            0 => Some(InputReturnKey::Default),
            1 => Some(InputReturnKey::Done),
            2 => Some(InputReturnKey::Next),
            3 => Some(InputReturnKey::Go),
            4 => Some(InputReturnKey::Search),
            5 => Some(InputReturnKey::Send),
            6 => Some(InputReturnKey::Continue),
            _ => None,
        }
    }
}

/// `text` typed into a field of one line: each run of `\n` and `\r` one
/// space, as the engine's `TextInput::stripped_line_breaks` makes it.
pub fn one_line(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut in_line_break = false;
    for character in text.chars() {
        if character == '\n' || character == '\r' {
            if !in_line_break {
                stripped.push(' ');
                in_line_break = true;
            }
        } else {
            stripped.push(character);
            in_line_break = false;
        }
    }
    stripped
}

/// The text a field keeps of `text`, whatever reported it (the engine, a
/// host's platform field, a test's `type`): [`one_line`], then its first
/// whole characters while they fit in `most` UTF-16 code units, as the
/// web's `maxlength` counts them and as the engine's
/// `RawTextInput::fitting_count` counts a field's `maxCharacters` in CSS
/// content. Most emoji take 2, and the cut may split a skin tone or a
/// joined sequence from its emoji.
pub fn kept(text: &str, most: u32) -> String {
    let line = one_line(text);
    let mut used = 0usize;
    let cut = line.char_indices().find(|(_, character)| {
        used = used.saturating_add(character.len_utf16());
        used > most as usize
    });
    match cut {
        Some((at, _)) => line.get(..at).unwrap_or_default().to_owned(),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
    use super::{InputKind, kept, one_line};

    /// Oracle: the seven words `type` takes, the web's kinds.
    #[test]
    fn each_kind_is_named_by_its_word() {
        let seven = ["text", "email", "password", "search", "tel", "url", "number"];
        let words: Vec<&str> = InputKind::ALL.iter().map(|kind| kind.as_str()).collect();
        assert_eq!(words, seven);
        assert_eq!(InputKind::from_word("url"), Some(InputKind::Url));
        assert_eq!(InputKind::from_word("date"), None);
        let numbers: Vec<u8> = InputKind::ALL.iter().map(|kind| kind.number()).collect();
        assert_eq!(numbers, [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(InputKind::default(), InputKind::Text);
    }

    /// Oracle: the engine's `stripped_line_breaks`, which turns each run
    /// of line breaks into one space and keeps every other character.
    #[test]
    fn each_run_of_line_breaks_is_one_space() {
        assert_eq!(one_line("a\n\nb"), "a b");
        assert_eq!(one_line("a\r\nb\rc"), "a b c");
        assert_eq!(one_line("\nada\n"), " ada ");
        assert_eq!(one_line("ada lovelace"), "ada lovelace");
    }

    /// Oracle: the engine keeps whole characters in `maxCharacters` UTF-16
    /// code units of the text with its line breaks made one space
    /// (nux-runtime's `a_css_field_counts_its_limit_in_utf16_code_units`).
    #[test]
    fn a_field_keeps_its_most_code_units_of_one_line() {
        assert_eq!(kept("é€🙂é", 3), "é€");
        assert_eq!(kept("ada\nlovelace", 5), "ada l");
        assert_eq!(kept("ada", 3), "ada");
        assert_eq!(kept("ada", 16383), "ada");
    }

    /// Oracle: `tests/vectors/lengths.tsv`, which the plan's rules and the
    /// Lean model are held to as well: a field keeps the row's text of its
    /// limit, and the whole text when its limit is the text's length.
    #[test]
    fn a_field_keeps_what_the_lengths_list_says() {
        let manifest = std::path::PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
        let path = manifest.join("tests/vectors/lengths.tsv");
        let list = std::fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        let mut rows = 0;
        for line in list.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            let [written, limit, left, length] = fields[..] else {
                panic!("a row of four fields: {line:?}");
            };
            rows += 1;
            let (written, left) = (unescape(written), unescape(left));
            let limit: u32 = limit.parse().expect("a limit");
            let length: u32 = length.parse().expect("a length");
            assert_eq!(kept(&written, limit), left, "{written:?} in {limit}");
            assert_eq!(kept(&written, length.max(1)), written, "{written:?} in its length");
        }
        assert!(rows >= 19, "the list's rows: {rows}");
    }

    /// A text of the lengths list: `\\` a backslash, `\u{hex}` that
    /// character.
    fn unescape(written: &str) -> String {
        let mut out = String::new();
        let mut rest = written;
        while let Some(at) = rest.find('\\') {
            out.push_str(&rest[..at]);
            rest = &rest[at + 1..];
            if let Some(after) = rest.strip_prefix('\\') {
                out.push('\\');
                rest = after;
            } else if let Some(after) = rest.strip_prefix("u{") {
                let end = after.find('}').expect("a closed escape");
                let code = u32::from_str_radix(&after[..end], 16).expect("a hex escape");
                out.push(char::from_u32(code).expect("a character"));
                rest = &after[end + 1..];
            } else {
                panic!("an escape the list does not use in {written:?}");
            }
        }
        out.push_str(rest);
        out
    }

    #[test]
    fn appearance_and_control_kind_round_trip() {
        use super::{Appearance, ControlKind};
        assert_eq!(Appearance::ALL.map(Appearance::as_str), ["platform", "custom"]);
        assert_eq!(Appearance::from_word("platform"), Some(Appearance::Platform));
        assert_eq!(Appearance::from_word("custom"), Some(Appearance::Custom));
        assert_eq!(Appearance::from_word("none"), None);
        assert_eq!(Appearance::from_word("auto"), None);
        for a in Appearance::ALL {
            assert_eq!(Appearance::from_number(a.number()), Some(a));
        }
        assert_eq!(Appearance::from_number(2), None);
        assert_eq!(ControlKind::ALL.map(ControlKind::number), [0, 1, 2, 3, 4]);
        for c in ControlKind::ALL {
            assert_eq!(ControlKind::from_number(c.number()), Some(c));
        }
        assert_eq!(ControlKind::from_number(5), None);
    }

    #[test]
    fn slider_clamps_and_snaps() {
        use super::snap_slider;
        assert_eq!(snap_slider(50.0, 0.0, 100.0, None), 50.0);
        assert_eq!(snap_slider(-10.0, 0.0, 100.0, None), 0.0);
        assert_eq!(snap_slider(150.0, 0.0, 100.0, None), 100.0);
        assert_eq!(snap_slider(13.0, 0.0, 100.0, Some(5.0)), 15.0);
        assert_eq!(snap_slider(12.0, 0.0, 100.0, Some(5.0)), 10.0);
        assert_eq!(snap_slider(0.0, -10.0, 10.0, Some(2.5)), 0.0);
        assert!(!snap_slider(-0.0, -10.0, 10.0, None).is_sign_negative());
        assert_eq!(snap_slider(f64::NAN, 10.0, 20.0, Some(1.0)), 10.0);
    }
}
