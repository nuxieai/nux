#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[repr(u8)]
pub enum Type {
    Checked,
    Native,
    Deprecated,
    DebugNoinline,
    #[default]
    Unknown,
}
