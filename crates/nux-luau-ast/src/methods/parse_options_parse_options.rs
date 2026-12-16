use crate::records::parse_options::ParseOptions;

impl ParseOptions {
    /// C++ `ParseOptions{}` — default-initialized parse options.
    #[allow(clippy::self_named_constructors)]
    pub fn parse_options() -> Self {
        Self::default()
    }
}
