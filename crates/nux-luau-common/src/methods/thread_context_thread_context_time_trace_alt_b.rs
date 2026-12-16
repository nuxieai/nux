use crate::functions::release_thread::release_thread;
use crate::records::thread_context::ThreadContext;

impl ThreadContext {
    #[allow(clippy::should_implement_trait)]
    pub fn drop(&mut self) {
        if !self.events.is_empty() {
            self.flush_events();
        }

        let global_context = self.global_context.clone();
        release_thread(&global_context, self.thread_id);
    }
}
