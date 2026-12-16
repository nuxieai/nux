#[cfg(feature = "luau_enable_time_trace")]
use crate::functions::create_thread::create_thread;
use crate::functions::get_global_context::get_global_context;
use crate::records::thread_context::ThreadContext;

impl ThreadContext {
    #[allow(clippy::self_named_constructors)]
    pub fn thread_context() -> Self {
        #[cfg(not(feature = "luau_enable_time_trace"))]
        {
            ThreadContext {
                global_context: get_global_context(),
                thread_id: 0,
                events: Vec::new(),
                data: Vec::new(),
            }
        }

        #[cfg(feature = "luau_enable_time_trace")]
        {
            let global_context = get_global_context();
            let thread_id = create_thread(&global_context);
            ThreadContext {
                global_context,
                thread_id,
                events: Vec::new(),
                data: Vec::new(),
            }
        }
    }
}
