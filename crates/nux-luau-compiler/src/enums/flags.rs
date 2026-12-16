#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(i32)]
pub enum Flags {
    #[default]
    Flag_NoneSafe = 1 << 0,
}

impl Flags {
    pub const Flag_NoneSafe: Flags = Flags::Flag_NoneSafe;
}
