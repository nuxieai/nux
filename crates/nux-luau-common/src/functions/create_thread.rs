use crate::records::global_context::GlobalContext;

pub fn create_thread(context: &GlobalContext) -> u32 {
    let mut state = context.state.lock().unwrap_or_else(|e| e.into_inner());
    state.next_thread_id = state.next_thread_id.wrapping_add(1);
    let id = state.next_thread_id;
    state.threads.push(id);
    id
}
