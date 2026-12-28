//! One budget per script VM for the host memory its bindings hold.
//!
//! The VM's memory ceiling covers the VM heap only. A binding that grows a
//! host-side container on a script's behalf (path commands, vertex data,
//! text runs, decoded images, copied strings) charges the bytes it is about
//! to reserve against this budget first, and the payload that owns the
//! container refunds them when it drops. The budget counts capacity a binding
//! reserves (or a stated upper bound of it, where the container is not ours),
//! never length, so a container that keeps its capacity after a clear keeps
//! its charge until it is dropped.
//!
//! The budget lives in the VM's app data, so every binding reaches it from
//! the `Lua` it is called with; each charge keeps its own handle, so a
//! payload refunds without a `Lua`.
//!
//! A charge is `Send + Sync`: the native value a charge pays for can hold it
//! (a decoded font is an `Arc<dyn Font>`, which the runtime may hand to
//! another thread), so it is refunded when that value is dropped, wherever.

use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use crate::luau::{Error, Lua, Result};

/// The budget a VM gets when its host does not choose one: the same number
/// as the default ceiling of a File's VM (`DEFAULT_SCRIPT_VM_MEMORY_BYTES`).
pub const DEFAULT_SCRIPT_HOST_MEMORY_BYTES: usize = super::DEFAULT_SCRIPT_VM_MEMORY_BYTES;

type Reconciler = Arc<dyn Fn() + Send + Sync>;
type LocalReconciler = Rc<RefCell<dyn FnMut(&HostMemoryBudget, usize) -> bool>>;

struct LocalReconcilerEntry {
    id: u64,
    budget: Weak<BudgetState>,
    hook: LocalReconciler,
}

static NEXT_LOCAL_RECONCILER_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static LOCAL_RECONCILERS: RefCell<Vec<LocalReconcilerEntry>> =
        const { RefCell::new(Vec::new()) };
}

fn partition_local_reconcilers(
    list: &mut Vec<LocalReconcilerEntry>,
    mut should_remove: impl FnMut(&LocalReconcilerEntry) -> bool,
) -> Vec<LocalReconcilerEntry> {
    let existing = std::mem::take(list);
    let mut removed = Vec::new();
    for entry in existing {
        if should_remove(&entry) {
            removed.push(entry);
        } else {
            list.push(entry);
        }
    }
    removed
}

fn prune_local_reconcilers(remove_id: Option<u64>) {
    let removed = LOCAL_RECONCILERS
        .try_with(|cell| {
            cell.try_borrow_mut()
                .ok()
                .map(|mut list| {
                    partition_local_reconcilers(&mut list, |entry| {
                        entry.budget.strong_count() == 0
                            || remove_id.is_some_and(|id| entry.id == id)
                    })
                })
                .unwrap_or_default()
        })
        .unwrap_or_default();
    drop(removed);
}

/// RAII handle that unregisters a VM-thread-local reconciler on drop so closed
/// VMs leave zero dead entries in `LOCAL_RECONCILERS`.
#[must_use]
pub(crate) struct LocalReconcilerGuard {
    id: u64,
    _not_send: PhantomData<Rc<()>>,
}

impl Drop for LocalReconcilerGuard {
    fn drop(&mut self) {
        prune_local_reconcilers(Some(self.id));
    }
}

struct BudgetState {
    limit: AtomicUsize,
    used: AtomicUsize,
    reconciling: AtomicBool,
    reconcilers: Mutex<Vec<Reconciler>>,
}

impl Drop for BudgetState {
    fn drop(&mut self) {
        prune_local_reconcilers(None);
    }
}

#[cfg(test)]
pub(crate) struct BudgetWeak(Weak<BudgetState>);

#[cfg(test)]
impl BudgetWeak {
    pub(crate) fn strong_count(&self) -> usize {
        self.0.strong_count()
    }
}

/// The host memory one script VM's bindings may hold, in bytes.
#[derive(Clone)]
pub(crate) struct HostMemoryBudget(Arc<BudgetState>);

impl HostMemoryBudget {
    fn new(limit: usize) -> Self {
        Self(Arc::new(BudgetState {
            limit: AtomicUsize::new(limit),
            used: AtomicUsize::new(0),
            reconciling: AtomicBool::new(false),
            reconcilers: Mutex::new(Vec::new()),
        }))
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn add_reconciler(&self, hook: Reconciler) {
        if let Ok(mut hooks) = self.0.reconcilers.lock() {
            hooks.push(hook);
        }
    }

    /// Registers a VM-thread-local reconciler (e.g., for `!Send` `Rc<RefCell<...>>`
    /// render caches) keyed by a `Weak` reference to this budget so every
    /// host-memory consumer in the VM reclaims idle cached resources before
    /// failing with `budget_exceeded`.
    ///
    /// The callback receives `&HostMemoryBudget` directly and MUST NOT capture
    /// a strong `HostMemoryBudget` clone (which would keep `BudgetState` alive
    /// in thread-local storage). Dropping the returned [`LocalReconcilerGuard`],
    /// returning `false` from `hook`, or dropping this budget prunes the entry.
    pub(crate) fn add_local_reconciler(
        &self,
        hook: impl FnMut(&HostMemoryBudget, usize) -> bool + 'static,
    ) -> LocalReconcilerGuard {
        let id = NEXT_LOCAL_RECONCILER_ID.fetch_add(1, Ordering::Relaxed);
        let weak = Arc::downgrade(&self.0);
        let hook: LocalReconciler = Rc::new(RefCell::new(hook));
        let entry = LocalReconcilerEntry {
            id,
            budget: weak,
            hook,
        };
        let removed = LOCAL_RECONCILERS
            .try_with(|cell| {
                cell.try_borrow_mut()
                    .ok()
                    .map(|mut list| {
                        let removed = partition_local_reconcilers(&mut list, |entry| {
                            entry.budget.strong_count() == 0
                        });
                        list.push(entry);
                        removed
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        drop(removed);
        LocalReconcilerGuard {
            id,
            _not_send: PhantomData,
        }
    }

    #[cfg(test)]
    pub(crate) fn downgrade_for_test(&self) -> BudgetWeak {
        BudgetWeak(Arc::downgrade(&self.0))
    }

    #[cfg(test)]
    pub(crate) fn local_reconciler_count() -> usize {
        LOCAL_RECONCILERS
            .try_with(|cell| cell.try_borrow().map(|list| list.len()).unwrap_or(0))
            .unwrap_or(0)
    }

    fn reconcile(&self, needed_bytes: usize) {
        if self
            .0
            .reconciling
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        struct Reset<'a>(&'a AtomicBool);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _reset = Reset(&self.0.reconciling);
        let hooks: Vec<Reconciler> = self
            .0
            .reconcilers
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        for hook in hooks {
            hook();
        }
        let local_hooks: Vec<(u64, LocalReconciler)> = LOCAL_RECONCILERS
            .try_with(|cell| {
                cell.try_borrow()
                    .ok()
                    .map(|list| {
                        list.iter()
                            .filter_map(|entry| {
                                entry
                                    .budget
                                    .upgrade()
                                    .is_some_and(|live| Arc::ptr_eq(&live, &self.0))
                                    .then(|| (entry.id, Rc::clone(&entry.hook)))
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let mut dead_ids = Vec::new();
        for (id, hook) in &local_hooks {
            if let Ok(mut f) = hook.try_borrow_mut()
                && !f(self, needed_bytes)
            {
                dead_ids.push(*id);
            }
        }
        if !dead_ids.is_empty() {
            let removed = LOCAL_RECONCILERS
                .try_with(|cell| {
                    cell.try_borrow_mut()
                        .ok()
                        .map(|mut list| {
                            partition_local_reconcilers(&mut list, |entry| {
                                entry.budget.strong_count() == 0 || dead_ids.contains(&entry.id)
                            })
                        })
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            drop(removed);
        }
    }

    /// Installs the VM's budget with `limit`, or sets the limit of the one
    /// already installed (charges already made are kept).
    pub(crate) fn install(lua: &Lua, limit: usize) -> Result<()> {
        lua.with_vm(|vm| {
            if let Some(budget) = vm.app_data::<Self>() {
                budget.0.limit.store(limit, Ordering::Relaxed);
            } else {
                vm.set_app_data(Self::new(limit));
            }
            Ok(())
        })
    }

    /// The VM's budget. A `Lua` that no `ScriptVm` set up (a test's bare
    /// state) gets the default budget on first use.
    pub(crate) fn for_lua(lua: &Lua) -> Result<Self> {
        lua.with_vm(|vm| Ok(Self::for_vm(vm)))
    }

    /// The VM's budget directly from `&mut vm::Vm` (for `HostCtx` bindings).
    pub(crate) fn for_vm(vm: &mut crate::luau::vm::Vm) -> Self {
        if let Some(budget) = vm.app_data::<Self>() {
            return (*budget).clone();
        }
        let budget = Self::new(DEFAULT_SCRIPT_HOST_MEMORY_BYTES);
        vm.set_app_data(budget.clone());
        budget
    }

    pub(crate) fn limit(&self) -> usize {
        self.0.limit.load(Ordering::Relaxed)
    }

    pub(crate) fn used(&self) -> usize {
        self.0.used.load(Ordering::Relaxed)
    }

    fn try_charge_once(&self, bytes: usize, limit: usize) -> bool {
        self.0
            .used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                // `bytes <= limit - used`, so the sum is at most `limit`.
                (bytes <= limit.saturating_sub(used)).then(|| used.saturating_add(bytes))
            })
            .is_ok()
    }

    pub(crate) fn charge(&self, bytes: usize) -> Result<()> {
        let limit = self.limit();
        if self.try_charge_once(bytes, limit) {
            return Ok(());
        }
        self.reconcile(bytes);
        let limit = self.limit();
        if self.try_charge_once(bytes, limit) {
            Ok(())
        } else {
            Err(budget_exceeded(limit))
        }
    }

    pub(crate) fn refund(&self, bytes: usize) {
        // The closure always returns `Some`, so the update cannot fail.
        let _ = self
            .0
            .used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                Some(used.saturating_sub(bytes))
            });
    }
}

/// The one error every binding raises when its charge does not fit.
pub(crate) fn budget_exceeded(limit: usize) -> Error {
    Error::runtime(format!(
        "script VM exceeded its {limit}-byte host memory budget"
    ))
}

/// Bytes one payload holds against its VM's budget, refunded on drop.
///
/// A charge made without a `Lua` at hand (a payload built by host code) is
/// detached: it counts nothing until [`Self::attach`] gives it the VM's
/// budget, which every growing binding does before it charges.
#[derive(Default)]
pub(crate) struct HostMemoryCharge {
    budget: Option<HostMemoryBudget>,
    bytes: usize,
}

impl HostMemoryCharge {
    /// A charge of `bytes` against the VM's budget.
    pub(crate) fn for_lua(lua: &Lua, bytes: usize) -> Result<Self> {
        let mut charge = Self::default();
        charge.attach(lua)?;
        charge.reserve_to(bytes)?;
        Ok(charge)
    }

    /// A charge of `bytes` against the VM's budget directly from `vm::Vm`.
    pub(crate) fn for_vm(vm: &mut crate::luau::vm::Vm, bytes: usize) -> Result<Self> {
        let mut charge = Self::default();
        charge.attach_vm(vm)?;
        charge.reserve_to(bytes)?;
        Ok(charge)
    }

    /// A charge of `bytes` directly against an existing [`HostMemoryBudget`],
    /// usable from background worker threads or async completion callbacks.
    pub(crate) fn from_budget(budget: HostMemoryBudget, bytes: usize) -> Result<Self> {
        let mut charge = Self {
            budget: Some(budget),
            bytes: 0,
        };
        charge.reserve_to(bytes)?;
        Ok(charge)
    }

    /// Gives a detached charge the VM's budget, charging what it records.
    pub(crate) fn attach(&mut self, lua: &Lua) -> Result<()> {
        if self.budget.is_some() {
            return Ok(());
        }
        let budget = HostMemoryBudget::for_lua(lua)?;
        if self.bytes > 0 {
            budget.charge(self.bytes)?;
        }
        self.budget = Some(budget);
        Ok(())
    }

    /// Gives a detached charge the VM's budget directly from `vm::Vm`.
    pub(crate) fn attach_vm(&mut self, vm: &mut crate::luau::vm::Vm) -> Result<()> {
        if self.budget.is_some() {
            return Ok(());
        }
        let budget = HostMemoryBudget::for_vm(vm);
        if self.bytes > 0 {
            budget.charge(self.bytes)?;
        }
        self.budget = Some(budget);
        Ok(())
    }

    pub(crate) fn is_attached(&self) -> bool {
        self.budget.is_some()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    /// Returns `true` when the attached VM budget still has at least 25%
    /// headroom remaining, so opportunistic cache/pool retention does not crowd
    /// tight-budget workloads.
    pub(crate) fn budget_has_pool_headroom(&self) -> bool {
        self.budget
            .as_ref()
            .is_none_or(|budget| {
                let limit = budget.limit();
                budget.used() <= limit.saturating_sub(limit / 4)
            })
    }

    /// Whether raising the charge to `bytes` would fit the budget.
    pub(crate) fn fits(&self, bytes: usize) -> bool {
        let growth = bytes.saturating_sub(self.bytes);
        self.budget.as_ref().is_none_or(|budget| {
            if growth <= budget.limit().saturating_sub(budget.used()) {
                return true;
            }
            budget.reconcile(growth);
            growth <= budget.limit().saturating_sub(budget.used())
        })
    }

    /// Refuses, with the budget's error, a charge of `bytes` that would not
    /// fit; checked before copying something that is charged once copied.
    pub(crate) fn check_fits(&self, bytes: usize) -> Result<()> {
        match &self.budget {
            Some(budget) if !self.fits(bytes) => Err(budget_exceeded(budget.limit())),
            _ => Ok(()),
        }
    }

    /// Raises the charge to `bytes` if it is lower; never lowers it, since a
    /// container keeps the capacity it grew to.
    pub(crate) fn reserve_to(&mut self, bytes: usize) -> Result<()> {
        let Some(growth) = bytes.checked_sub(self.bytes) else {
            return Ok(());
        };
        if growth == 0 {
            return Ok(());
        }
        if let Some(budget) = &self.budget {
            budget.charge(growth)?;
        }
        self.bytes = bytes;
        Ok(())
    }

    /// Raises the charge by `bytes`.
    pub(crate) fn grow(&mut self, bytes: usize) -> Result<()> {
        let total = self.bytes.checked_add(bytes).ok_or_else(|| {
            budget_exceeded(
                self.budget
                    .as_ref()
                    .map_or(usize::MAX, HostMemoryBudget::limit),
            )
        })?;
        self.reserve_to(total)
    }

    /// Sets the charge to exactly `bytes`, refunding a decrease, for a
    /// container that released its capacity.
    pub(crate) fn set(&mut self, bytes: usize) -> Result<()> {
        if bytes == self.bytes {
            return Ok(());
        }
        match self.bytes.checked_sub(bytes) {
            Some(decrease) => {
                if let Some(budget) = &self.budget {
                    budget.refund(decrease);
                }
                self.bytes = bytes;
                Ok(())
            }
            None => self.reserve_to(bytes),
        }
    }
}

impl std::fmt::Debug for HostMemoryCharge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostMemoryCharge")
            .field("bytes", &self.bytes)
            .field("attached", &self.budget.is_some())
            .finish()
    }
}

impl Drop for HostMemoryCharge {
    fn drop(&mut self) {
        if self.bytes > 0
            && let Some(budget) = &self.budget
        {
            budget.refund(self.bytes);
        }
    }
}

/// Bytes `count` elements of `T` occupy, saturating: a saturated size is
/// refused by any budget.
pub(crate) const fn bytes_of<T>(count: usize) -> usize {
    count.saturating_mul(std::mem::size_of::<T>())
}

/// The capacity `Vec` growth reaches when `len + additional` elements must
/// fit a vector of capacity `capacity`: at least double, as the standard
/// library grows, so that charging it keeps pushes amortized.
pub(crate) fn grown_capacity(capacity: usize, len: usize, additional: usize) -> usize {
    let required = len.saturating_add(additional);
    if required <= capacity {
        capacity
    } else {
        required.max(capacity.saturating_mul(2)).max(4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Lane H2: native values that keep a charge (fonts, blobs) are shared
    // across threads, so a charge must be able to go with them.
    #[test]
    fn a_charge_can_live_in_a_shared_native_value() {
        fn shared<T: Send + Sync + 'static>() {}
        shared::<HostMemoryCharge>();
        let lua = Lua::new();
        HostMemoryBudget::install(&lua, 8).unwrap();
        let budget = HostMemoryBudget::for_lua(&lua).unwrap();
        let charge = HostMemoryCharge::for_lua(&lua, 8).unwrap();
        std::thread::spawn(move || drop(charge)).join().unwrap();
        assert_eq!(budget.used(), 0, "a charge dropped elsewhere refunds");
    }

    #[test]
    fn charges_refund_on_drop_and_refuse_past_the_limit() {
        let lua = Lua::new();
        HostMemoryBudget::install(&lua, 100).unwrap();
        let budget = HostMemoryBudget::for_lua(&lua).unwrap();
        let mut first = HostMemoryCharge::for_lua(&lua, 60).unwrap();
        assert_eq!(budget.used(), 60);
        let error = HostMemoryCharge::for_lua(&lua, 41).err().unwrap();
        assert!(
            error
                .to_string()
                .ends_with("script VM exceeded its 100-byte host memory budget"),
            "{error}"
        );
        // A refused charge leaves the budget as it was.
        assert_eq!(budget.used(), 60);
        first.reserve_to(40).unwrap();
        assert_eq!(first.bytes(), 60, "reserve_to never lowers a charge");
        first.set(10).unwrap();
        assert_eq!(budget.used(), 10);
        let second = HostMemoryCharge::for_lua(&lua, 90).unwrap();
        assert_eq!(budget.used(), 100);
        drop(second);
        drop(first);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn a_detached_charge_counts_once_attached() {
        let lua = Lua::new();
        HostMemoryBudget::install(&lua, 100).unwrap();
        let budget = HostMemoryBudget::for_lua(&lua).unwrap();
        let mut charge = HostMemoryCharge::default();
        charge.grow(70).unwrap();
        assert_eq!(budget.used(), 0);
        charge.attach(&lua).unwrap();
        assert_eq!(budget.used(), 70);
        assert!(charge.grow(31).is_err());
        assert_eq!(charge.bytes(), 70);
    }

    #[test]
    fn growth_at_least_doubles() {
        assert_eq!(grown_capacity(0, 0, 1), 4);
        assert_eq!(grown_capacity(4, 4, 1), 8);
        assert_eq!(grown_capacity(8, 3, 2), 8);
        assert_eq!(grown_capacity(8, 8, 100), 108);
        assert_eq!(grown_capacity(usize::MAX, usize::MAX, 1), usize::MAX);
    }

    #[test]
    fn zero_byte_charge_fast_paths_preserve_accounting() {
        let lua = Lua::new();
        HostMemoryBudget::install(&lua, 64).unwrap();
        let budget = HostMemoryBudget::for_lua(&lua).unwrap();

        let mut charge = HostMemoryCharge::default();
        assert!(!charge.is_attached());
        charge.attach(&lua).unwrap();
        assert!(charge.is_attached());
        assert_eq!(budget.used(), 0);

        charge.reserve_to(0).unwrap();
        charge.set(0).unwrap();
        assert_eq!(budget.used(), 0);

        charge.reserve_to(32).unwrap();
        assert_eq!(budget.used(), 32);
        charge.reserve_to(32).unwrap();
        charge.set(32).unwrap();
        assert_eq!(budget.used(), 32);

        assert!(charge.reserve_to(65).is_err());
        assert_eq!(budget.used(), 32);

        charge.set(0).unwrap();
        assert_eq!(budget.used(), 0);
        drop(charge);
        assert_eq!(budget.used(), 0);
    }
}

/// Each binding that grows host memory for a script, against a small budget:
/// every case grew without limit before the budget.
#[cfg(all(test, feature = "compiler"))]
mod binding_tests {
    use super::HostMemoryBudget;
    use crate::vm::{ScriptExecutionLimits, ScriptVm};
    use nux_render_api::{PersistentFactory, RecordingFactory};

    const EXCEEDED: &str = "host memory budget";

    struct Vm {
        vm: ScriptVm,
        _factory: PersistentFactory<RecordingFactory>,
    }

    impl Vm {
        fn with_budget(bytes: usize) -> Self {
            let vm = ScriptVm::new_with_execution_limits(
                ScriptExecutionLimits::new()
                    .with_max_host_memory_bytes(bytes)
                    .with_max_interrupts_per_callback(1_000_000),
            )
            .unwrap();
            let mut factory = PersistentFactory::new(RecordingFactory::new());
            vm.install_render_factory(&mut factory).unwrap();
            vm.install_rive_globals().unwrap();
            Self {
                vm,
                _factory: factory,
            }
        }

        fn used(&self) -> usize {
            HostMemoryBudget::for_lua(self.vm.lua()).unwrap().used()
        }

        /// Runs `script`, which returns whether its guarded part failed and
        /// the error text.
        fn refused(&self, script: &str) -> String {
            let (failed, error): (bool, String) = self.vm.eval(script).unwrap();
            assert!(failed, "expected a refusal, got success");
            assert!(error.contains(EXCEEDED), "{error}");
            error
        }

        fn set_global(&self, name: &str, value: impl crate::luau::IntoLua) {
            let globals = self.vm.lua().globals();
            let readonly = globals.is_readonly();
            globals.set_readonly(false);
            globals.set(name, value).unwrap();
            globals.set_readonly(readonly);
        }
    }

    #[test]
    fn the_limit_comes_from_the_execution_limits() {
        let vm = Vm::with_budget(12_345);
        let budget = HostMemoryBudget::for_lua(vm.vm.lua()).unwrap();
        assert_eq!(budget.limit(), 12_345);
        let default = ScriptVm::new();
        assert_eq!(
            HostMemoryBudget::for_lua(default.lua()).unwrap().limit(),
            super::DEFAULT_SCRIPT_HOST_MEMORY_BYTES
        );
        assert_eq!(
            ScriptExecutionLimits::new().max_host_memory_bytes(),
            64 * 1024 * 1024
        );
    }

    // Inventory row 1: each `p:add(p)` doubled the path with no bound.
    #[test]
    fn a_path_added_to_itself_stops_at_the_budget() {
        let vm = Vm::with_budget(1024 * 1024);
        let error = vm.refused(
            "p = Path.new() \
             p:moveTo(Vector.xy(0, 0)) p:lineTo(Vector.xy(1, 1)) \
             local ok, err = pcall(function() for i = 1, 30 do p:add(p) end end) \
             return not ok, tostring(err)",
        );
        assert!(error.contains("1048576-byte"), "{error}");
        let verbs: usize = vm.vm.eval("return #p").unwrap();
        // 27 bytes are charged per verb and point pair; the last doubling
        // that fit left at most half the budget's worth.
        assert!(verbs <= 1024 * 1024 / 27, "{verbs}");
        assert!(vm.used() <= 1024 * 1024);
        vm.vm.eval::<()>("p:reset()").unwrap();
        assert_eq!(vm.used(), 0);
    }

    // Inventory row 12: drawing commands in a loop.
    #[test]
    fn path_commands_and_extracts_stop_at_the_budget() {
        let vm = Vm::with_budget(64 * 1024);
        vm.refused(
            "local p = Path.new() \
             local ok, err = pcall(function() \
               for i = 1, 100000 do p:cubicTo(Vector.xy(i, 0), Vector.xy(i, 1), Vector.xy(i, 2)) end \
             end) \
             return not ok, tostring(err)",
        );
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 0, "a collected path refunds");
        vm.refused(
            "local source = Path.new() \
             source:moveTo(Vector.xy(0, 0)) \
             for i = 1, 200 do source:lineTo(Vector.xy(i, i % 2)) end \
             local measure = source:measure() \
             local destination = Path.new() \
             local ok, err = pcall(function() \
               for i = 1, 1000 do measure:extract(0, 1000, destination) end \
             end) \
             return not ok, tostring(err)",
        );
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 0, "every path refunds when collected");
    }

    // Inventory rows 10 and 11.
    #[test]
    fn vertex_and_triangle_buffers_stop_at_the_budget() {
        let vm = Vm::with_budget(64 * 1024);
        vm.refused(
            "local v = VertexBuffer() \
             local ok, err = pcall(function() for i = 1, 100000 do v:add(Vector.xy(i, i)) end end) \
             return not ok, tostring(err)",
        );
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 0);
        vm.refused(
            "local t = TriangleBuffer() \
             local ok, err = pcall(function() for i = 1, 100000 do t:add(0, 1, 2) end end) \
             return not ok, tostring(err)",
        );
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 0);
        // A reset keeps the capacity, and so the charge.
        vm.vm
            .eval::<()>("local t = TriangleBuffer() for i = 1, 100 do t:add(0, 1, 2) end t:reset() keep = t")
            .unwrap();
        assert_eq!(vm.used(), 512 * 2 * 2, "300 indices grow to 512 slots");
    }

    // The mesh instances' bytes are charged to the same budget; their own
    // count limit and its text are unchanged (lua_renderer's test).
    #[test]
    fn mesh_instances_charge_the_shared_budget() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm.eval::<()>("m = MeshInstances(1000)").unwrap();
        assert_eq!(vm.used(), 1000 * 3 * 48);
        let small = Vm::with_budget(100 * 144);
        small.refused(
            "local ok, err = pcall(function() return MeshInstances(101) end) \
             return not ok, tostring(err)",
        );
    }

    // Codex review: an empty interval appends nothing, so it needs no room.
    #[test]
    fn an_empty_extract_needs_no_room() {
        let vm = Vm::with_budget(1000);
        let (empty, contour): (usize, usize) = vm
            .vm
            .eval(
                "local source = Path.new() \
                 source:moveTo(Vector.xy(0, 0)) \
                 for i = 1, 10 do source:lineTo(Vector.xy(i, 0)) end \
                 local dest = Path.new() \
                 source:measure():extract(5, 5, dest) \
                 local contour = Path.new() \
                 source:contours():extract(3, 1, contour) \
                 return #dest, #contour",
            )
            .unwrap();
        assert_eq!((empty, contour), (0, 0));
    }

    fn font_vm(budget: usize) -> Vm {
        let vm = Vm::with_budget(budget);
        let bytes = include_bytes!("../../../../fixtures/fonts/ibm-plex-sans-arabic.ttf");
        vm.set_global("fontBytes", vm.vm.lua().create_buffer(bytes).unwrap());
        vm
    }

    // Inventory row 20: a decoded font keeps its bytes.
    #[test]
    fn font_decode_is_charged() {
        let vm = font_vm(100_000);
        vm.refused(
            "local ok, err = pcall(function() return Font.decode(fontBytes) end) \
             return not ok, tostring(err)",
        );
        let vm = font_vm(1024 * 1024);
        vm.vm.eval::<()>("font = Font.decode(fontBytes)").unwrap();
        assert_eq!(vm.used(), 226_004);
    }

    // Inventory row 24: a string data value's copy.
    #[test]
    fn a_data_value_string_is_charged() {
        let vm = Vm::with_budget(64 * 1024);
        vm.refused(
            "local d = DataValue.string() \
             local ok, err = pcall(function() d.value = string.rep('x', 100000) end) \
             return not ok, tostring(err)",
        );
        vm.vm
            .eval::<()>("d = DataValue.string() d.value = string.rep('x', 1000)")
            .unwrap();
        assert_eq!(vm.used(), 1000);
        vm.vm.eval::<()>("d.value = 'ab'").unwrap();
        assert_eq!(vm.used(), 2, "a shorter string refunds");
    }

    // Codex review: a string cut at its first NUL kept the whole copy's
    // allocation (charged by capacity, or uncharged as a CoreString).
    #[test]
    fn a_data_value_string_cut_at_nul_keeps_only_its_bytes() {
        let vm = Vm::with_budget(256 * 1024);
        vm.vm
            .eval::<()>(
                "d = DataValue.string() \
                 d.value = '\\0' .. string.rep('x', 100000) \
                 assert(d.value == '') \
                 d.value = string.char(255, 0) .. string.rep('x', 100000)",
            )
            .unwrap();
        assert_eq!(vm.used(), 1);
    }

    // Lane E2b review round 4: the whole string was copied out of the VM
    // before the charge was checked, so a string over the budget made the
    // host hold a copy of it first. It is now refused before the copy, even
    // when what is kept (the bytes before a NUL) would fit.
    #[test]
    fn a_data_value_string_is_checked_before_it_is_copied() {
        let vm = Vm::with_budget(64 * 1024);
        vm.refused(
            "local d = DataValue.string() \
             local ok, err = pcall(function() d.value = '\\0' .. string.rep('x', 100000) end) \
             return not ok, tostring(err)",
        );
        assert_eq!(vm.used(), 0);
    }

    // Inventory row 20: a gradient's shader keeps its stops, as many as the
    // script's table holds.
    #[test]
    fn a_gradient_is_charged_for_its_stops() {
        const STOPS: &str = "local stops = {} \
             for i = 1, n do stops[i] = {position = i / n, color = Color.rgba(255, 0, 0, 255)} end";
        let vm = Vm::with_budget(64 * 1024);
        vm.set_global("n", 10_000);
        vm.refused(&format!(
            "{STOPS} local ok, err = pcall(function() \
               return Gradient.radial(Vector.xy(0, 0), 5, stops) end) \
             return not ok, tostring(err)"
        ));
        let vm = Vm::with_budget(1024 * 1024);
        vm.set_global("n", 2);
        vm.vm
            .eval::<()>(&format!(
                "{STOPS} local gradient = Gradient.linear(Vector.xy(0, 0), Vector.xy(1, 0), stops) \
                 paint = Paint.new() paint.gradient = gradient \
                 copy = Paint.with({{gradient = gradient}})"
            ))
            .unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 16, "two stops of 8 bytes, kept by the paints");
        vm.vm
            .eval::<()>("kept = paint.gradient paint = nil copy = nil")
            .unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 16, "a gradient read back shares the charge");
        vm.vm.eval::<()>("kept = nil").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 0);
    }

    // Lane H2: a font `withOptions` derived kept copies of its axis and
    // feature tables uncharged, so derived fonts kept in a table held any
    // number of bytes.
    #[test]
    fn a_derived_font_is_charged_for_its_option_tables() {
        let vm = font_vm(1024 * 1024);
        vm.vm
            .eval::<()>(
                "font = Font.decode(fontBytes) \
                 features = {} \
                 for i = 1, 1000 do features[string.format('%04d', i)] = 1 end",
            )
            .unwrap();
        vm.vm.lua().gc_collect().unwrap();
        let decoded = vm.used();
        vm.vm
            .eval::<()>("derived = font:withOptions(nil, features)")
            .unwrap();
        let one = vm.used() - decoded;
        assert!(
            one > 1000 * 8,
            "a derived font is charged its tables: {one}"
        );
        vm.refused(
            "held = {} \
             local ok, err = pcall(function() \
               for i = 1, 1000 do held[i] = font:withOptions(nil, features) end end) \
             return not ok, tostring(err)",
        );
        vm.vm.eval::<()>("held = nil derived = nil").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(
            vm.used(),
            decoded,
            "a collected variant gives its charge back"
        );
    }

    // Codex review (lane H2): each variant kept its source's whole owner, so
    // a font replaced by its own variant over and over kept every charge in
    // the chain (and dropping the last dropped the chain recursively).
    #[test]
    fn a_chain_of_variants_keeps_one_charge_each() {
        let vm = font_vm(1024 * 1024);
        vm.vm.eval::<()>("f = Font.decode(fontBytes)").unwrap();
        let decoded = vm.used();
        vm.vm.eval::<()>("first = f:withOptions({}, {})").unwrap();
        let variant = vm.used() - decoded;
        for _ in 0..200 {
            vm.vm
                .eval::<()>("for i = 1, 100 do f = f:withOptions({}, {}) end")
                .unwrap();
            vm.vm.lua().gc_collect().unwrap();
        }
        // The face (kept by every variant), `first` and the last variant.
        assert_eq!(vm.used(), decoded + 2 * variant);
        vm.vm.eval::<()>("f = nil first = nil").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 0);
    }

    // Codex review (lane G3): a stop's `__index` added stops after the
    // table's length was charged, and the loop read them uncharged.
    #[test]
    fn gradient_stops_added_while_reading_are_charged() {
        let vm = Vm::with_budget(1000);
        vm.refused(
            "local stops = {} \
             local stop = setmetatable({}, {__index = function(_, key) \
               if key == 'position' and #stops < 1000 then stops[#stops + 1] = stops[1] end \
               return if key == 'position' then 0 else Color.rgba(0, 0, 0, 255) \
             end}) \
             stops[1] = stop \
             local ok, err = pcall(function() \
               return Gradient.linear(Vector.xy(0, 0), Vector.xy(1, 0), stops) end) \
             return not ok, tostring(err)",
        );
        assert_eq!(vm.used(), 0);
    }

    #[test]
    fn reconciler_frees_stale_external_bytes_before_refusing_charge() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let budget = HostMemoryBudget::new(100);
        budget.charge(80).unwrap();
        let released = Arc::new(AtomicBool::new(false));
        let budget_for_hook = budget.clone();
        let released_for_hook = Arc::clone(&released);
        budget.add_reconciler(Arc::new(move || {
            if !released_for_hook.swap(true, Ordering::AcqRel) {
                budget_for_hook.refund(80);
            }
        }));
        // An unrelated 60-byte charge exceeds 100 - 80 = 20, triggers the
        // reconciler, frees the released 80-byte hold, and succeeds.
        budget.charge(60).unwrap();
        assert_eq!(budget.used(), 60);
    }

    #[test]
    fn opening_and_dropping_scripted_vms_releases_budget_and_local_reconcilers() {
        use crate::NoopScriptHost;
        use crate::contract::ScriptInstance;

        std::thread::spawn(|| {
            assert_eq!(HostMemoryBudget::local_reconciler_count(), 0);

            // 1. Sequential open + draw (populating PathCache/PaintCache + charges)
            //    + drop must release every BudgetState and shrink LOCAL_RECONCILERS to 0.
            let mut sequential_weaks = Vec::new();
            for _ in 0..8 {
                let vm = Vm::with_budget(1024 * 1024);
                let weak = HostMemoryBudget::for_lua(vm.vm.lua())
                    .unwrap()
                    .downgrade_for_test();
                assert!(weak.strong_count() >= 1);
                assert_eq!(HostMemoryBudget::local_reconciler_count(), 1);

                let chunk = vm
                    .vm
                    .load(
                        "reconciler-lifecycle",
                        r#"
                        local paint = Paint.with({ color = 0xff112233 })
                        return function(_)
                            return {
                                draw = function(self, renderer)
                                    local p = Path.new()
                                    p:moveTo(Vector.xy(0, 0))
                                    p:lineTo(Vector.xy(10, 0))
                                    p:lineTo(Vector.xy(10, 10))
                                    p:close()
                                    renderer:drawPath(p, paint)
                                end,
                            }
                        end
                        "#,
                    )
                    .unwrap();
                let generator: crate::luau::Function = chunk.call(()).unwrap();
                let tbl: crate::luau::Table = generator.call(crate::luau::Value::Nil).unwrap();
                let mut instance = vm.vm.script_instance_from_table(tbl);
                let mut host = NoopScriptHost;
                let mut factory = vm._factory;
                for _ in 0..2 {
                    vm.vm.advance_render_frame();
                    let mut renderer = factory.borrow().make_renderer();
                    instance
                        .call_draw(&mut factory, &mut renderer, &mut host)
                        .unwrap();
                    vm.vm.lua().gc_collect().unwrap();
                }
                assert!(
                    HostMemoryBudget::for_lua(vm.vm.lua()).unwrap().used() > 0,
                    "drawing paths should populate charged PathCache entries"
                );
                drop(instance);
                drop(generator);
                drop(chunk);
                drop(vm.vm);
                drop(factory);

                assert_eq!(
                    weak.strong_count(),
                    0,
                    "BudgetState strong count must drop to 0 when ScriptVm closes"
                );
                assert_eq!(
                    HostMemoryBudget::local_reconciler_count(),
                    0,
                    "LOCAL_RECONCILERS must shrink back to 0 when ScriptVm closes"
                );
                sequential_weaks.push(weak);
            }
            assert!(sequential_weaks.iter().all(|w| w.strong_count() == 0));

            // 2. Multiple concurrent VMs on the same thread register one entry each
            //    and cleanly release both BudgetState and LOCAL_RECONCILERS on drop.
            let vm1 = Vm::with_budget(256 * 1024);
            let vm2 = Vm::with_budget(256 * 1024);
            let weak1 = HostMemoryBudget::for_lua(vm1.vm.lua())
                .unwrap()
                .downgrade_for_test();
            let weak2 = HostMemoryBudget::for_lua(vm2.vm.lua())
                .unwrap()
                .downgrade_for_test();
            assert_eq!(HostMemoryBudget::local_reconciler_count(), 2);

            drop(vm1);
            assert_eq!(weak1.strong_count(), 0);
            assert!(weak2.strong_count() >= 1);
            assert_eq!(HostMemoryBudget::local_reconciler_count(), 1);

            drop(vm2);
            assert_eq!(weak2.strong_count(), 0);
            assert_eq!(HostMemoryBudget::local_reconciler_count(), 0);
        })
        .join()
        .unwrap();
    }
}
