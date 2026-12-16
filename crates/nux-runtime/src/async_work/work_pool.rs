use super::work_task::{DynWorkTask, WorkStatus, WorkStatusHandle};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(not(feature = "threading"))]
fn get_mut_unpoisoned<T>(mutex: &mut Mutex<T>) -> &mut T {
    mutex
        .get_mut()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(feature = "threading")]
fn wait_while_unpoisoned<'a, T>(
    condvar: &Condvar,
    mut guard: MutexGuard<'a, T>,
    mut condition: impl FnMut(&mut T) -> bool,
) -> MutexGuard<'a, T> {
    while condition(&mut *guard) {
        guard = condvar
            .wait(guard)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    guard
}

fn wait_timeout_while_unpoisoned<'a, T>(
    condvar: &Condvar,
    mut guard: MutexGuard<'a, T>,
    dur: std::time::Duration,
    mut condition: impl FnMut(&mut T) -> bool,
) -> MutexGuard<'a, T> {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    let start = std::time::Instant::now();
    while condition(&mut *guard) {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        let elapsed = start.elapsed();
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        let elapsed = dur;
        let Some(remaining) = dur.checked_sub(elapsed) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        let (next_guard, wait_result) = condvar
            .wait_timeout(guard, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard = next_guard;
        if wait_result.timed_out() {
            break;
        }
    }
    guard
}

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
        let mut queue = lock_unpoisoned(&self.queue);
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
            let mut queue = lock_unpoisoned(&self.queue);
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
        let queue = lock_unpoisoned(&self.queue);
        let _queue = wait_timeout_while_unpoisoned(&self.completed, queue, timeout, |_| {
            !status.is_delivered()
        });
        status.is_delivered()
    }

    fn notify_delivery(&self) {
        let _queue = lock_unpoisoned(&self.queue);
        self.completed.notify_all();
    }

    pub fn poll_completed_work(&self, max_callbacks: u32) -> u32 {
        let mut processed = 0u32;
        // A nested poll may drain earlier work and submit more. The outer poll
        // still stops at its original submit-order boundary.
        let submitted_before = lock_unpoisoned(&self.queue).next_handle;
        while processed < max_callbacks {
            let mut task = {
                let mut queue = lock_unpoisoned(&self.queue);
                if !queue
                    .work_queue
                    .front()
                    .is_some_and(|task| task.submit_generation() < submitted_before)
                {
                    break;
                }
                let Some(task) = queue.work_queue.pop_front() else {
                    break;
                };
                task
            };
            // Execution and callbacks may submit or recursively poll this pool.
            // No queue guard or exclusive pool borrow crosses that boundary.
            if task.is_cancelled() {
                task.set_status(WorkStatus::Cancelled);
                task.on_cancel();
                self.notify_delivery();
                processed = processed.saturating_add(1);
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
            processed = processed.saturating_add(1);
        }
        processed
    }

    pub fn has_pending_work(&self) -> bool {
        !lock_unpoisoned(&self.queue).work_queue.is_empty()
    }

    /// Some owner's work is undelivered: has_pending_work_for_owner holds for
    /// at least one owner.
    pub fn has_undelivered_work(&self) -> bool {
        self.has_pending_work()
    }

    pub fn has_pending_work_for_owner(&self, owner_id: u64) -> bool {
        // Tasks leave this queue as they are delivered.
        lock_unpoisoned(&self.queue)
            .work_queue
            .iter()
            .any(|task| task.owner_id() == owner_id)
    }

    pub fn cancel_all_for_owner(&self, owner_id: u64) {
        // Polling delivers the single cancellation callback.
        for task in &lock_unpoisoned(&self.queue).work_queue {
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
        for mut task in get_mut_unpoisoned(&mut self.queue).work_queue.drain(..) {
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
            let queue = lock_unpoisoned(&state.queue);
            let mut queue = wait_while_unpoisoned(&state.have_work, queue, |queue| {
                !queue.shutdown && queue.work_queue.is_empty()
            });
            if queue.shutdown && queue.work_queue.is_empty() {
                return;
            }
            let Some(task) = queue.work_queue.pop_front() else {
                continue;
            };
            // Increment `in_flight_count` before releasing `queue` so
            // `has_pending_work()` (checking `work_queue` -> `in_flight_count`
            // -> `completed_queue`) cannot observe an empty gap during handoff.
            state.in_flight_count.fetch_add(1, Ordering::AcqRel);
            task
        };

        if task.is_cancelled() {
            task.set_status(WorkStatus::Cancelled);
            {
                let mut completed = lock_unpoisoned(&state.completed_queue);
                completed.push_back(task);
                state.in_flight_count.fetch_sub(1, Ordering::AcqRel);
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
        lock_unpoisoned(&state.completed_queue).push_back(task);
        state.in_flight_count.fetch_sub(1, Ordering::AcqRel);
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
            let mut queue = lock_unpoisoned(&self.state.queue);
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
        let _completed = lock_unpoisoned(&self.state.completed_queue);
        self.state.completed.notify_all();
    }

    pub fn join_task(&self, status: &WorkStatusHandle, timeout: std::time::Duration) -> bool {
        if status.delivering_here() {
            return true;
        }
        let claimed = {
            let mut queue = lock_unpoisoned(&self.state.queue);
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
            let completed = lock_unpoisoned(&self.state.completed_queue);
            let mut completed =
                wait_timeout_while_unpoisoned(&self.state.completed, completed, timeout, |tasks| {
                    !tasks
                        .iter()
                        .any(|task| task.status_handle().same_task(status))
                        && !status.is_delivered()
                });
            let Some(index) = completed
                .iter()
                .position(|task| task.status_handle().same_task(status))
            else {
                return status.is_delivered();
            };
            let Some(task) = completed.remove(index) else {
                return status.is_delivered();
            };
            task
        };
        let owner_cancelled = {
            let mut queue = lock_unpoisoned(&self.state.queue);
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
        let mut processed = 0u32;
        // Snapshot the completion count, not the queue itself: nested polls may
        // consume entries. Upstream notes that threaded decode delivery still
        // needs a decoded-byte budget before a production build enables it.
        let completed = lock_unpoisoned(&self.state.completed_queue).len();
        while processed < max_callbacks && (processed as usize) < completed {
            let task = { lock_unpoisoned(&self.state.completed_queue).pop_front() };
            let Some(mut task) = task else {
                break;
            };
            let owner_cancelled = {
                let mut queue = lock_unpoisoned(&self.state.queue);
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
            processed = processed.saturating_add(1);
        }
        processed
    }

    pub fn has_pending_work(&self) -> bool {
        if !lock_unpoisoned(&self.state.queue).work_queue.is_empty() {
            return true;
        }
        if self.state.in_flight_count.load(Ordering::Acquire) > 0 {
            return true;
        }
        if !lock_unpoisoned(&self.state.completed_queue).is_empty() {
            return true;
        }
        false
    }

    /// Some owner's work is undelivered: has_pending_work_for_owner holds for
    /// at least one owner.
    pub fn has_undelivered_work(&self) -> bool {
        !lock_unpoisoned(&self.state.queue)
            .undelivered_by_owner
            .is_empty()
    }

    pub fn has_pending_work_for_owner(&self, owner_id: u64) -> bool {
        lock_unpoisoned(&self.state.queue)
            .undelivered_by_owner
            .contains_key(&owner_id)
    }

    pub fn cancel_all_for_owner(&self, owner_id: u64) {
        {
            let mut queue = lock_unpoisoned(&self.state.queue);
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
            let completed = lock_unpoisoned(&self.state.completed_queue);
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
            let mut queue = lock_unpoisoned(&self.state.queue);
            queue.shutdown = true;
        }
        self.state.have_work.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        for mut task in lock_unpoisoned(&self.state.completed_queue).drain(..) {
            if task.is_cancelled() {
                task.set_status(WorkStatus::Cancelled);
                task.on_cancel();
            }
        }
        for mut task in lock_unpoisoned(&self.state.queue).work_queue.drain(..) {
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
    let mut processed = 0u32;
    if let Some(pool) = get_global_work_pool_if_exists()
        && pool.has_pending_work()
    {
        processed = processed
            .saturating_add(pool.poll_completed_work(max_callbacks.saturating_sub(processed)));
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
    true
}

pub fn rive_has_pending_async_work() -> bool {
    if let Some(pool) = get_global_work_pool_if_exists() {
        if pool.has_pending_work() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{lock_unpoisoned, wait_timeout_while_unpoisoned};
    use std::sync::{Condvar, Mutex};
    use std::time::{Duration, Instant};

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    #[test]
    fn wait_timeout_while_unpoisoned_counts_initial_predicate_time_against_timeout() {
        let mutex = Mutex::new(());
        let condvar = Condvar::new();
        let guard = lock_unpoisoned(&mutex);
        let started = Instant::now();
        let mut calls = 0u32;
        let _guard =
            wait_timeout_while_unpoisoned(&condvar, guard, Duration::from_millis(30), |_| {
                calls += 1;
                std::thread::sleep(Duration::from_millis(50));
                true
            });
        assert_eq!(calls, 1, "expired initial predicate must not sleep again");
        assert!(
            started.elapsed() < Duration::from_millis(120),
            "timeout must not double-sleep after an expensive initial predicate"
        );
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn wait_timeout_while_unpoisoned_rechecks_predicate_after_spurious_wakeup_on_poisoned_mutex() {
        let state = std::sync::Arc::new((Mutex::new(0u32), Condvar::new()));
        // Poison the mutex cleanly under unwind.
        let poison_state = std::sync::Arc::clone(&state);
        let _ = std::thread::spawn(move || {
            let _guard = poison_state.0.lock().expect("initial lock");
            panic!("deliberate poison");
        })
        .join();
        assert!(state.0.is_poisoned());

        let notifier = std::sync::Arc::clone(&state);
        let handle = std::thread::spawn(move || {
            // Wake the waiter before the target condition is met (unrelated completion).
            std::thread::sleep(Duration::from_millis(20));
            *lock_unpoisoned(&notifier.0) = 1;
            notifier.1.notify_all();
            // Satisfy the target condition shortly after.
            std::thread::sleep(Duration::from_millis(60));
            *lock_unpoisoned(&notifier.0) = 2;
            notifier.1.notify_all();
        });

        let guard = lock_unpoisoned(&state.0);
        let guard =
            wait_timeout_while_unpoisoned(&state.1, guard, Duration::from_secs(2), |value| {
                *value < 2
            });
        assert_eq!(*guard, 2);
        drop(guard);
        handle.join().expect("notifier thread");
    }
}
