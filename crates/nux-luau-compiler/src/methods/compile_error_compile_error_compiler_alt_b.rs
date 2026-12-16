use crate::records::compile_error::CompileError;

impl CompileError {
    #[allow(clippy::should_implement_trait)]
    pub fn drop(&mut self) {
        // The destructor is trivial: std::string and Location have their own destructors
    }
}
