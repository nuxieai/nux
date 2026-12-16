#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(i32)]
pub enum Global {
    #[default]
    Default = 0,
    Mutable,
    Written,
}

impl Global {
    pub const Default: Self = Self::Default;
    pub const Mutable: Self = Self::Mutable;
    pub const Written: Self = Self::Written;
}
