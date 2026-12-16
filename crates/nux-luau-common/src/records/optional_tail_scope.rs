use crate::type_aliases::thread_context_provider::ThreadContextHandle;

#[allow(non_snake_case)]
#[derive(Debug)]
pub struct OptionalTailScope {
    pub(crate) context: Option<ThreadContextHandle>,
    pub(crate) token: u16,
    pub(crate) threshold: u32,
    pub(crate) microsec: u32,
    pub(crate) pos: u32,
}

impl Drop for OptionalTailScope {
    fn drop(&mut self) {}
}
