use crate::records::reg_scope::RegScope;

impl RegScope<'_, '_> {
    #[allow(clippy::should_implement_trait)]
    pub fn drop(&mut self) {
        unsafe {
            (*self.self_).reg_top = self.old_top;
        }
    }
}
