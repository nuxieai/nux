use crate::records::global_context::GlobalContext;

pub fn release_thread(context: &GlobalContext, thread_id: u32) {
    let mut state = context.state.lock().unwrap_or_else(|e| e.into_inner());

    if let Some(pos) = state.threads.iter().position(|&id| id == thread_id) {
        state.threads.remove(pos);
    }
}
