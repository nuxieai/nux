use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::luau::{Error, Function, Lua, MultiValue, Result, Table, Value};

const MEMORY_EXHAUSTED: &str = "not enough memory";
const MEMORY_LIMIT_ERROR: &str = "script VM exceeded its 16 MiB memory ceiling";
const SAFEPOINT_LIMIT_ERROR: &str = "script cycle exceeds 100000 script safepoints";
const ORIGINAL_PCALL: &str = "nuxie.resource_limits.pcall";
const ORIGINAL_XPCALL: &str = "nuxie.resource_limits.xpcall";
const ORIGINAL_RESUME: &str = "nuxie.resource_limits.resume";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptResourceLimit {
    Memory,
    Safepoints,
    /// A terminal resource identity supplied by an embedding-host module.
    Extension(&'static str),
}

impl ScriptResourceLimit {
    /// Stable machine-readable identity for diagnostics above the VM layer.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Memory => "script.resource.memory",
            Self::Safepoints => "script.resource.safepoints",
            Self::Extension(code) => code,
        }
    }
}

/// Cloneable access to the VM's terminal resource-exhaustion side channel.
///
/// Product hosts can make their own limits survive Luau protected calls
/// without teaching the baseline VM their vocabulary or resource policy.
#[derive(Clone)]
pub struct ScriptResourceGuard {
    tracker: ResourceLimitTracker,
}

impl ScriptResourceGuard {
    pub(super) fn new(tracker: ResourceLimitTracker) -> Self {
        Self { tracker }
    }

    pub fn reject_if_tripped(&self) -> Result<()> {
        self.tracker.reject_if_tripped()
    }

    pub fn fail(&self, code: &'static str, message: impl Into<String>) -> Error {
        self.tracker
            .fail_with_message(ScriptResourceLimit::Extension(code), message)
    }

    /// First authored callback failure observed in the active script cycle.
    /// Module-registration retries are intentionally excluded: only live
    /// [`LuaScriptInstance`](crate::vm::LuaScriptInstance) callbacks record
    /// this side channel.
    pub fn callback_failure(&self) -> Option<String> {
        self.tracker.callback_failure()
    }

    pub(crate) fn note_host_command(&self) {
        self.tracker
            .host_commands
            .set(self.tracker.host_commands.get().saturating_add(1));
    }

    pub(crate) fn host_callback_failure(&self) -> Option<String> {
        self.tracker
            .host_callback_failure
            .try_borrow()
            .ok()
            .and_then(|failure| failure.clone())
    }
}

/// Per-VM, per-cycle terminal resource state. Nuxie-owned limit sites trip this
/// tracker before raising their ordinary Luau error. Protected-call wrappers
/// then consult the typed side channel instead of trying to recover the kind
/// from Luau's stringified callback error.
#[derive(Clone, Default)]
pub(super) struct ResourceLimitTracker {
    tripped: Rc<Cell<Option<ScriptResourceLimit>>>,
    message: Rc<RefCell<Option<String>>>,
    callback_failure: Rc<RefCell<Option<String>>>,
    host_callback_failure: Rc<RefCell<Option<String>>>,
    host_commands: Rc<Cell<usize>>,
}

impl ResourceLimitTracker {
    pub(super) fn begin_cycle(&self) {
        self.tripped.set(None);
        if let Ok(mut message) = self.message.try_borrow_mut() {
            message.take();
        }
        if let Ok(mut failure) = self.callback_failure.try_borrow_mut() {
            failure.take();
        }
        if let Ok(mut failure) = self.host_callback_failure.try_borrow_mut() {
            failure.take();
        }
        self.host_commands.set(0);
    }

    pub(super) fn host_command_count(&self) -> usize {
        self.host_commands.get()
    }

    pub(super) fn terminal_limit(&self) -> Option<ScriptResourceLimit> {
        self.tripped.get()
    }

    pub(super) fn fail(&self, limit: ScriptResourceLimit) -> Error {
        let terminal = self.record(limit);
        self.error(terminal)
    }

    pub(super) fn fail_with_message(
        &self,
        limit: ScriptResourceLimit,
        message: impl Into<String>,
    ) -> Error {
        let terminal = match self.tripped.get() {
            Some(terminal) => terminal,
            None => {
                self.tripped.set(Some(limit));
                if let Ok(mut slot) = self.message.try_borrow_mut() {
                    *slot = Some(message.into());
                }
                limit
            }
        };
        self.error(terminal)
    }

    fn error(&self, limit: ScriptResourceLimit) -> Error {
        match self.message.try_borrow().ok().and_then(|slot| slot.clone()) {
            Some(message) => Error::runtime(message),
            None => resource_limit_error(limit),
        }
    }

    pub(super) fn observe_vm_error(&self, error: &Error) {
        // A callback error's cause is never a memory error
        // (`CallbackCause`), so there is no chain to follow.
        if let Error::MemoryError(_) = error {
            self.record(ScriptResourceLimit::Memory);
        }
    }

    pub(super) fn observe_callback_failure(&self, error: &Error) {
        self.observe_callback_diagnostic(error);
        if let Ok(mut failure) = self.host_callback_failure.try_borrow_mut()
            && failure.is_none()
        {
            *failure = Some(error.to_string());
        }
    }

    pub(super) fn observe_callback_diagnostic(&self, error: &Error) {
        if let Ok(mut failure) = self.callback_failure.try_borrow_mut()
            && failure.is_none()
        {
            *failure = Some(error.to_string());
        }
    }

    fn callback_failure(&self) -> Option<String> {
        self.callback_failure
            .try_borrow()
            .ok()
            .and_then(|failure| failure.clone())
    }

    fn record(&self, limit: ScriptResourceLimit) -> ScriptResourceLimit {
        match self.tripped.get() {
            Some(terminal) => terminal,
            None => {
                if let Ok(mut slot) = self.message.try_borrow_mut() {
                    slot.take();
                }
                self.tripped.set(Some(limit));
                limit
            }
        }
    }

    pub(super) fn reject_if_tripped(&self) -> Result<()> {
        match self.tripped.get() {
            Some(limit) => Err(self.error(limit)),
            None => Ok(()),
        }
    }

    fn record_protected_memory_error(&self, error: &Value) -> Result<()> {
        let Value::String(message) = error else {
            return Ok(());
        };
        // Luau's allocator longjmp is flattened to this fixed string inside
        // the built-in protected-call functions. All Nuxie-owned limits use
        // the typed tracker directly; this is the sole unavoidable bridge for
        // the VM allocator's existing protected-call representation.
        if message.to_str()? == MEMORY_EXHAUSTED && self.tripped.get().is_none() {
            self.record(ScriptResourceLimit::Memory);
        }
        Ok(())
    }

    fn record_protected_memory_result(&self, results: &MultiValue) -> Result<()> {
        if matches!(results.front(), Some(Value::Boolean(false)))
            && let Some(error) = results.get(1)
        {
            self.record_protected_memory_error(error)?;
        }
        Ok(())
    }
}

enum GuardedCall {
    Simple {
        registry_key: &'static str,
        tracker: ResourceLimitTracker,
    },
    Xpcall {
        handlers: Rc<HandlerStack>,
        tracker: ResourceLimitTracker,
    },
    XpcallHandler {
        handlers: Rc<HandlerStack>,
        id: u64,
        tracker: ResourceLimitTracker,
    },
}

#[inline(never)]
fn invoke_guarded_call(
    lua: &Lua,
    loan: crate::luau::Loan<'_>,
    mut args: MultiValue,
    kind: &GuardedCall,
) -> Result<MultiValue> {
    match kind {
        GuardedCall::Simple {
            registry_key,
            tracker,
        } => {
            tracker.reject_if_tripped()?;
            let original: Function = lua.named_registry_value(registry_key)?;
            let results: MultiValue = original.call_with(loan, args)?;
            tracker.record_protected_memory_result(&results)?;
            tracker.reject_if_tripped()?;
            Ok(results)
        }
        GuardedCall::Xpcall { handlers, tracker } => {
            tracker.reject_if_tripped()?;
            let original: Function = lua.named_registry_value(ORIGINAL_XPCALL)?;
            // A function handler runs behind a guard made for this xpcall;
            // anything else reaches the original xpcall as it is.
            let mut active = None;
            if let Some(slot) = args.get_mut(1)
                && let Value::Function(handler) = slot
            {
                let entry = ActiveHandler::push(handlers, handler.clone())?;
                *slot = Value::Function(create_guarded_call(
                    lua,
                    GuardedCall::XpcallHandler {
                        handlers: Rc::clone(handlers),
                        id: entry.id,
                        tracker: tracker.clone(),
                    },
                )?);
                active = Some(entry);
            }
            let results = original.call_with::<MultiValue>(loan, args);
            drop(active);
            let results = results?;
            tracker.record_protected_memory_result(&results)?;
            tracker.reject_if_tripped()?;
            Ok(results)
        }
        GuardedCall::XpcallHandler {
            handlers,
            id,
            tracker,
        } => {
            let error = args.into_iter().next().unwrap_or(Value::Nil);
            let handler = handlers
                .handler(*id)
                .ok_or_else(|| Error::runtime("xpcall error handler called outside its xpcall"))?;
            tracker.record_protected_memory_error(&error)?;
            tracker.reject_if_tripped()?;
            handler.call_with::<MultiValue>(loan, error)
        }
    }
}

#[inline(never)]
fn create_guarded_call(lua: &Lua, kind: GuardedCall) -> Result<Function> {
    lua.create_function_lent(move |lua, loan, args: MultiValue| {
        invoke_guarded_call(lua, loan, args, &kind)
    })
}

/// Keep VM and per-cycle resource exhaustion terminal across Luau's protected
/// call surfaces. Ordinary validation/runtime errors remain ordinary false
/// results from `pcall`, `xpcall`, and `coroutine.resume`.
pub(super) fn install_protected_call_guards(
    lua: &Lua,
    tracker: ResourceLimitTracker,
) -> Result<()> {
    let original: Function = lua.globals().get("pcall")?;
    lua.set_named_registry_value(ORIGINAL_PCALL, original)?;
    // Each guard passes on the loan its call carries (a draw call's
    // renderer), so the protected body reaches what the caller could.
    let guarded = create_guarded_call(
        lua,
        GuardedCall::Simple {
            registry_key: ORIGINAL_PCALL,
            tracker: tracker.clone(),
        },
    )?;
    lua.globals().set("pcall", guarded)?;

    let original: Function = lua.globals().get("xpcall")?;
    lua.set_named_registry_value(ORIGINAL_XPCALL, original)?;
    // The script's handlers for the xpcalls in progress, each under the id
    // of the xpcall that passed it.
    let handlers = Rc::new(HandlerStack::default());
    let guarded = create_guarded_call(
        lua,
        GuardedCall::Xpcall {
            handlers,
            tracker: tracker.clone(),
        },
    )?;
    lua.globals().set("xpcall", guarded)?;

    let coroutine: Table = lua.globals().get("coroutine")?;
    let original: Function = coroutine.get("resume")?;
    lua.set_named_registry_value(ORIGINAL_RESUME, original)?;
    let guarded = create_guarded_call(
        lua,
        GuardedCall::Simple {
            registry_key: ORIGINAL_RESUME,
            tracker,
        },
    )?;
    coroutine.set("resume", guarded)
}

/// The script handlers of the xpcalls in progress, innermost last, each
/// under the id of the xpcall that passed it.
#[derive(Default)]
struct HandlerStack {
    next_id: Cell<u64>,
    entries: RefCell<Vec<(u64, Function)>>,
}

impl HandlerStack {
    fn handler(&self, id: u64) -> Option<Function> {
        let entries = self.entries.try_borrow().ok()?;
        entries
            .iter()
            .rev()
            .find_map(|(entry, handler)| (*entry == id).then(|| handler.clone()))
    }
}

/// A script handler on the stack of xpcalls in progress, removed when the
/// xpcall that pushed it returns.
struct ActiveHandler {
    handlers: Rc<HandlerStack>,
    id: u64,
}

impl ActiveHandler {
    fn push(handlers: &Rc<HandlerStack>, handler: Function) -> Result<Self> {
        let id = handlers.next_id.get();
        handlers
            .entries
            .try_borrow_mut()
            .map_err(|_| Error::runtime("xpcall handlers are in use"))?
            .push((id, handler));
        handlers.next_id.set(id.wrapping_add(1));
        Ok(Self {
            handlers: Rc::clone(handlers),
            id,
        })
    }
}

impl Drop for ActiveHandler {
    fn drop(&mut self) {
        // A guarded handler borrows the stack only for the statement that
        // reads it, so this borrow is free; a drop must not panic either way.
        // The removed handle drops after the borrow ends.
        let removed = self
            .handlers
            .entries
            .try_borrow_mut()
            .ok()
            .and_then(|mut entries| {
                let index = entries.iter().rposition(|(entry, _)| *entry == self.id)?;
                Some(entries.remove(index))
            });
        drop(removed);
    }
}

fn resource_limit_error(limit: ScriptResourceLimit) -> Error {
    match limit {
        ScriptResourceLimit::Memory => Error::MemoryError(MEMORY_LIMIT_ERROR.to_owned()),
        ScriptResourceLimit::Safepoints => Error::runtime(SAFEPOINT_LIMIT_ERROR),
        ScriptResourceLimit::Extension(code) => Error::runtime(code),
    }
}
