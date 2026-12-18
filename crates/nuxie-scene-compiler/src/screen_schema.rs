//! Host-owned screen lifecycle values shared by files and editor metadata.

pub const EXIT_REASON_PROPERTY: &str = "exitReason";
pub const EXIT_REASONS: &[&str] = &["none", "dismissed", "navigation"];
pub const PHASES: &[&str] = &["hidden", "entering", "active", "exiting"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScreenExitReason {
    #[default]
    None,
    Dismissed,
    Navigation,
}

impl ScreenExitReason {
    pub const fn ordinal(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Dismissed => 1,
            Self::Navigation => 2,
        }
    }

    pub const fn wire_value(self) -> &'static str {
        EXIT_REASONS[self.ordinal() as usize]
    }
}

impl serde::Serialize for ScreenExitReason {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.wire_value())
    }
}
