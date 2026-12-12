use super::work_task::{DynWorkTask, WorkStatus, WorkStatusHandle};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

#[cfg(feature = "threading")]
use std::{
    collections::HashMap,
    sync::atomic::AtomicI32,
    thread::{self, JoinHandle},
};

fn execute_joined(task: &mut dyn DynWorkTask) {
    if task.is_cancelled() {
        task.set_status(WorkStatus::Cancelled);
        return;
    }
    task.set_status(WorkStatus::Running);
    let success = task.execute();
    task.set_status(if task.is_cancelled() {
        WorkStatus::Cancelled
    } else if success {
        WorkStatus::Completed
    } else {
        WorkStatus::Failed
    });
}
fn deliver_joined(task: &mut dyn DynWorkTask) {
    match task.status() {
        WorkStatus::Completed => task.on_complete(),
        WorkStatus::Failed => task.on_error(),
        WorkStatus::Cancelled => task.on_cancel(),
        _ => {}
    }
}

static NEXT_OWNER_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(not(feature = "threading"))]
pub struct WorkPool {
    queue: Mutex<QueueState>,
    completed: Condvar,
}

#[cfg(not(feature = "threading"))]
struct QueueState {
    work_queue: VecDeque<Box<dyn DynWorkTask>>,
    next_handle: u64,
}

#[cfg(not(feature = "threading"))]
impl Default for WorkPool {
    fn default() -> Self {
        Self {
            queue: Mutex::new(QueueState {
                work_queue: VecDeque::new(),
                next_handle: 1,
            }),
            completed: Condvar::new(),
        }
    }
}

#[cfg(not(feature = "threading"))]
impl WorkPool {
    pub fn thread_count(&self) -> usize {
        0
    }

    pub fn next_owner_id() -> u64 {
        NEXT_OWNER_ID.fetch_add(1, Ordering::Relaxed)
    }

    pub fn submit(&self, task: Option<Box<dyn DynWorkTask>>) -> u64 {
        let Some(mut task) = task else { return 0 };
        let mut queue = self.queue.lock().unwrap();
        task.set_status(WorkStatus::Pending);
        task.set_submit_generation(queue.next_handle);
        queue.work_queue.push_back(task);
        let handle = queue.next_handle;
        queue.next_handle = queue.next_handle.wrapping_add(1);
        handle
    }

    /// Join only this task. Like upstream JobPool::join, an unstarted task
    /// is claimed and executed here; timeout applies to an already running task.
    pub fn join_task(&self, status: &WorkStatusHandle, timeout: std::time::Duration) -> bool {
        if status.delivering_here() {
            return true;
        }
        let task = {
            let mut queue = self.queue.lock().unwrap();
            queue
                .work_queue
                .iter()
                .position(|task| task.status_handle().same_task(status))
                .and_then(|index| queue.work_queue.remove(index))
        };
        if let Some(mut task) = task {
            execute_joined(task.as_mut());
            deliver_joined(task.as_mut());
            self.notify_delivery();
        }
        let queue = self.queue.lock().unwrap();
        let (_queue, _) = self
            .completed
            .wait_timeout_while(queue, timeout, |_| !status.is_delivered())
            .unwrap();
        status.is_delivered()
    }

    fn notify_delivery(&self) {
        let _queue = self.queue.lock().unwrap();
        self.completed.notify_all();
    }

    pub fn poll_completed_work(&self, max_callbacks: u32) -> u32 {
        let mut processed = 0;
        // A nested poll may drain earlier work and submit more. The outer poll
        // still stops at its original submit-order boundary.
        let submitted_before = self.queue.lock().unwrap().next_handle;
        while processed < max_callbacks {
            let mut task = {
                let mut queue = self.queue.lock().unwrap();
                if !queue
                    .work_queue
                    .front()
                    .is_some_and(|task| task.submit_generation() < submitted_before)
                {
                    break;
                }
                queue.work_queue.pop_front().unwrap()
            };
            // Execution and callbacks may submit or recursively poll this pool.
            // No queue guard or exclusive pool borrow crosses that boundary.
            if task.is_cancelled() {
                task.set_status(WorkStatus::Cancelled);
                task.on_cancel();
                self.notify_delivery();
                processed += 1;
                continue;
            }
            task.set_status(WorkStatus::Running);
            let success = task.execute();
            if task.is_cancelled() {
                task.set_status(WorkStatus::Cancelled);
                task.on_cancel();
            } else if success {
                task.set_status(WorkStatus::Completed);
                task.on_complete();
            } else {
                task.set_status(WorkStatus::Failed);
                task.on_error();
            }
            self.notify_delivery();
            processed += 1;
        }
        processed
    }

    pub fn has_pending_work(&self) -> bool {
        !self.queue.lock().unwrap().work_queue.is_empty()
    }

    /// Some owner's work is undelivered: has_pending_work_for_owner holds for
    /// at least one owner.
    pub fn has_undelivered_work(&self) -> bool {
        self.has_pending_work()
    }

    pub fn has_pending_work_for_owner(&self, owner_id: u64) -> bool {
        // Tasks leave this queue as they are delivered.
        self.queue
            .lock()
            .unwrap()
            .work_queue
            .iter()
            .any(|task| task.owner_id() == owner_id)
    }

    pub fn cancel_all_for_owner(&self, owner_id: u64) {
        // Polling delivers the single cancellation callback.
        for task in &self.queue.lock().unwrap().work_queue {
            if task.owner_id() == owner_id {
                task.cancel();
            }
        }
    }
}

#[cfg(not(feature = "threading"))]
impl Drop for WorkPool {
    fn drop(&mut self) {
        // Only tasks already marked cancelled receive destruction callbacks.
        for mut task in self.queue.get_mut().unwrap().work_queue.drain(..) {
            if task.is_cancelled() {
                task.set_status(WorkStatus::Cancelled);
                task.on_cancel();
            }
        }
    }
}

#[cfg(feature = "threading")]
struct QueueState {
    work_queue: VecDeque<Box<dyn DynWorkTask>>,
    cancelled_owners: HashMap<u64, u64>,
    // Submitted but not yet delivered, including tasks running on a worker.
    undelivered_by_owner: HashMap<u64, u32>,
    cancel_generation: u64,
    next_handle: u64,
    shutdown: bool,
}

#[cfg(feature = "threading")]
struct ThreadedState {
    queue: Mutex<QueueState>,
    completed_queue: Mutex<VecDeque<Box<dyn DynWorkTask>>>,
    have_work: Condvar,
    completed: Condvar,
    in_flight_count: AtomicI32,
}

#[cfg(feature = "threading")]
pub struct WorkPool {
    state: Arc<ThreadedState>,
    threads: Vec<JoinHandle<()>>,
}

#[cfg(feature = "threading")]
impl Default for WorkPool {
    fn default() -> Self {
        let state = Arc::new(ThreadedState {
            queue: Mutex::new(QueueState {
                work_queue: VecDeque::new(),
                cancelled_owners: HashMap::new(),
                undelivered_by_owner: HashMap::new(),
                cancel_generation: 0,
                next_handle: 1,
                shutdown: false,
            }),
            completed_queue: Mutex::new(VecDeque::new()),
            have_work: Condvar::new(),
            completed: Condvar::new(),
            in_flight_count: AtomicI32::new(0),
        });
        let thread_count = thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .max(1)
            .min(4);
        let mut threads = Vec::with_capacity(thread_count);
        for _ in 0..thread_count {
            let worker_state = Arc::clone(&state);
            threads.push(thread::spawn(move || worker_loop(worker_state)));
        }
        Self { state, threads }
    }
}

#[cfg(feature = "threading")]
fn worker_loop(state: Arc<ThreadedState>) {
    loop {
        let mut task = {
            let mut queue = state.queue.lock().unwrap();
            queue = state
                .have_work
                .wait_while(queue, |queue| {
                    !queue.shutdown && queue.work_queue.is_empty()
                })
                .unwrap();
            if queue.shutdown && queue.work_queue.is_empty() {
                return;
            }
            queue.work_queue.pop_front().unwrap()
        };

        state.in_flight_count.fetch_add(1, Ordering::Relaxed);
        if task.is_cancelled() {
            task.set_status(WorkStatus::Cancelled);
            {
                let mut completed = state.completed_queue.lock().unwrap();
                completed.push_back(task);
                state.in_flight_count.fetch_sub(1, Ordering::Relaxed);
            }
            state.completed.notify_all();
            continue;
        }
        task.set_status(WorkStatus::Running);
        let success = task.execute();
        if task.is_cancelled() {
            task.set_status(WorkStatus::Cancelled);
        } else if success {
            task.set_status(WorkStatus::Completed);
        } else {
            task.set_status(WorkStatus::Failed);
        }
        state.completed_queue.lock().unwrap().push_back(task);
        state.in_flight_count.fetch_sub(1, Ordering::Relaxed);
        state.completed.notify_all();
    }
}

#[cfg(feature = "threading")]
impl WorkPool {
    pub fn thread_count(&self) -> usize {
        self.threads.len()
    }

    pub fn next_owner_id() -> u64 {
        NEXT_OWNER_ID.fetch_add(1, Ordering::Relaxed)
    }

    pub fn submit(&self, task: Option<Box<dyn DynWorkTask>>) -> u64 {
        let Some(mut task) = task else { return 0 };
        let handle;
        {
            let mut queue = self.state.queue.lock().unwrap();
            task.set_status(WorkStatus::Pending);
            task.set_submit_generation(queue.cancel_generation);
            handle = queue.next_handle;
            queue.next_handle = queue.next_handle.wrapping_add(1);
            let undelivered = queue
                .undelivered_by_owner
                .entry(task.owner_id())
                .or_default();
            *undelivered = undelivered.wrapping_add(1);
            queue.work_queue.push_back(task);
        }
        self.state.have_work.notify_one();
        handle
    }

    fn notify_delivery(&self) {
        // Synchronize with waiters after the callback's completion publication.
        let _completed = self.state.completed_queue.lock().unwrap();
        self.state.completed.notify_all();
    }

    pub fn join_task(&self, status: &WorkStatusHandle, timeout: std::time::Duration) -> bool {
        if status.delivering_here() {
            return true;
        }
        let claimed = {
            let mut queue = self.state.queue.lock().unwrap();
            queue
                .work_queue
                .iter()
                .position(|task| task.status_handle().same_task(status))
                .and_then(|index| queue.work_queue.remove(index))
        };
        let mut task = if let Some(mut task) = claimed {
            execute_joined(task.as_mut());
            task
        } else {
            let completed = self.state.completed_queue.lock().unwrap();
            let (mut completed, _) = self
                .state
                .completed
                .wait_timeout_while(completed, timeout, |tasks| {
                    !tasks
                        .iter()
                        .any(|task| task.status_handle().same_task(status))
                        && !status.is_delivered()
                })
                .unwrap();
            let Some(index) = completed
                .iter()
                .position(|task| task.status_handle().same_task(status))
            else {
                return status.is_delivered();
            };
            completed.remove(index).unwrap()
        };
        let owner_cancelled = {
            let mut queue = self.state.queue.lock().unwrap();
            if let Some(count) = queue.undelivered_by_owner.get_mut(&task.owner_id()) {
                *count = count.wrapping_sub(1);
                if *count == 0 {
                    queue.undelivered_by_owner.remove(&task.owner_id());
                }
            }
            queue
                .cancelled_owners
                .get(&task.owner_id())
                .is_some_and(|generation| task.submit_generation() < *generation)
        };
        if task.is_cancelled() || owner_cancelled {
            task.set_status(WorkStatus::Cancelled);
        }
        deliver_joined(task.as_mut());
        self.notify_delivery();
        true
    }

    pub fn poll_completed_work(&self, max_callbacks: u32) -> u32 {
        let mut processed = 0;
        // Snapshot the completion count, not the queue itself: nested polls may
        // consume entries. Upstream notes that threaded decode delivery still
        // needs a decoded-byte budget before a production build enables it.
        let completed = self.state.completed_queue.lock().unwrap().len();
        while processed < max_callbacks && (processed as usize) < completed {
            let task = { self.state.completed_queue.lock().unwrap().pop_front() };
            let Some(mut task) = task else {
                break;
            };
            let owner_cancelled = {
                let mut queue = self.state.queue.lock().unwrap();
                if let Some(undelivered) = queue.undelivered_by_owner.get_mut(&task.owner_id()) {
                    *undelivered = undelivered.wrapping_sub(1);
                    if *undelivered == 0 {
                        queue.undelivered_by_owner.remove(&task.owner_id());
                    }
                }
                queue
                    .cancelled_owners
                    .get(&task.owner_id())
                    .is_some_and(|generation| task.submit_generation() < *generation)
            };
            if !task.is_cancelled() && !owner_cancelled {
                if task.status() == WorkStatus::Completed {
                    task.on_complete();
                } else if task.status() == WorkStatus::Failed {
                    task.on_error();
                }
            } else {
                task.set_status(WorkStatus::Cancelled);
                task.on_cancel();
            }
            self.notify_delivery();
            processed += 1;
        }
        processed
    }

    pub fn has_pending_work(&self) -> bool {
        if self.state.in_flight_count.load(Ordering::Relaxed) > 0 {
            return true;
        }
        if !self.state.queue.lock().unwrap().work_queue.is_empty() {
            return true;
        }
        if !self.state.completed_queue.lock().unwrap().is_empty() {
            return true;
        }
        false
    }

    /// Some owner's work is undelivered: has_pending_work_for_owner holds for
    /// at least one owner.
    pub fn has_undelivered_work(&self) -> bool {
        !self
            .state
            .queue
            .lock()
            .unwrap()
            .undelivered_by_owner
            .is_empty()
    }

    pub fn has_pending_work_for_owner(&self, owner_id: u64) -> bool {
        self.state
            .queue
            .lock()
            .unwrap()
            .undelivered_by_owner
            .contains_key(&owner_id)
    }

    pub fn cancel_all_for_owner(&self, owner_id: u64) {
        {
            let mut queue = self.state.queue.lock().unwrap();
            queue.cancel_generation = queue.cancel_generation.wrapping_add(1);
            let generation = queue.cancel_generation;
            queue.cancelled_owners.insert(owner_id, generation);
            for task in &queue.work_queue {
                if task.owner_id() == owner_id {
                    task.cancel();
                }
            }
        }
        {
            let completed = self.state.completed_queue.lock().unwrap();
            for task in completed.iter() {
                if task.owner_id() == owner_id {
                    task.cancel();
                }
            }
        }
    }
}

#[cfg(feature = "threading")]
impl Drop for WorkPool {
    fn drop(&mut self) {
        {
            let mut queue = self.state.queue.lock().unwrap();
            queue.shutdown = true;
        }
        self.state.have_work.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        for mut task in self.state.completed_queue.lock().unwrap().drain(..) {
            if task.is_cancelled() {
                task.set_status(WorkStatus::Cancelled);
                task.on_cancel();
            }
        }
        for mut task in self.state.queue.lock().unwrap().work_queue.drain(..) {
            if task.is_cancelled() {
                task.set_status(WorkStatus::Cancelled);
                task.on_cancel();
            }
        }
    }
}

static GLOBAL_WORK_POOL: OnceLock<Arc<WorkPool>> = OnceLock::new();

pub fn get_global_work_pool() -> &'static Arc<WorkPool> {
    GLOBAL_WORK_POOL.get_or_init(|| Arc::new(WorkPool::default()))
}

pub fn get_global_work_pool_if_exists() -> Option<&'static Arc<WorkPool>> {
    GLOBAL_WORK_POOL.get()
}

/// Deliver at most `max_callbacks` outcomes; upstream's default budget is 32.
pub fn rive_poll_async_work(max_callbacks: u32) -> u32 {
    #[cfg(feature = "scriptnet")]
    let mut processed =
        crate::mechanical_port::source::scriptnet::net::poll(max_callbacks.wrapping_add(1) / 2);
    #[cfg(not(feature = "scriptnet"))]
    let mut processed = 0;
    if let Some(pool) = get_global_work_pool_if_exists() {
        if pool.has_pending_work() {
            processed += pool.poll_completed_work(max_callbacks - processed);
        }
    }
    processed
}

// Work callbacks hand their results to a scripting VM's own queue, delivered
// on its Lua thread at a root poll. This counts those results across every VM
// until each is taken or dropped, so a root poll with none queued and no work
// pending knows no VM has anything to deliver without finding the VMs.
static QUEUED_VM_COMPLETIONS: AtomicUsize = AtomicUsize::new(0);

/// `count` results were queued for a VM's thread.
pub fn vm_completions_queued(count: usize) {
    QUEUED_VM_COMPLETIONS.fetch_add(count, Ordering::AcqRel);
}

/// `count` queued results were taken for delivery or dropped undelivered.
pub fn vm_completions_taken(count: usize) {
    QUEUED_VM_COMPLETIONS.fetch_sub(count, Ordering::AcqRel);
}

pub fn has_queued_vm_completions() -> bool {
    QUEUED_VM_COMPLETIONS.load(Ordering::Acquire) != 0
}

/// No scripting VM can report pending async work: no completion is queued
/// for any VM, no pool task is undelivered for any owner and no net request
/// is outstanding.
pub fn vm_async_work_idle() -> bool {
    if has_queued_vm_completions() {
        return false;
    }
    if get_global_work_pool_if_exists().is_some_and(|pool| pool.has_undelivered_work()) {
        return false;
    }
    #[cfg(feature = "scriptnet")]
    if crate::mechanical_port::source::scriptnet::net::has_outstanding_requests() {
        return false;
    }
    true
}

pub fn rive_has_pending_async_work() -> bool {
    if let Some(pool) = get_global_work_pool_if_exists() {
        if pool.has_pending_work() {
            return true;
        }
    }
    #[cfg(feature = "scriptnet")]
    return crate::mechanical_port::source::scriptnet::net::has_pending_work();
    #[cfg(not(feature = "scriptnet"))]
    false
}
