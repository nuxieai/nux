//! Async `Context:decodeImage` owner for pinned `src/lua/lua_image_decode.cpp`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::luau::{AnyUserData, Buffer, Lua, RegistryKey, Result, Value};
use nux_image_codec::{
    DecodedImageRgba, decode_image_rgba, decoded_rgba_len, preflight_encoded_image,
};
use nux_runtime::{
    WorkCallbacks, WorkCancellationHandle, WorkPool, WorkTask, get_global_work_pool,
};

use super::host_memory_budget::{HostMemoryBudget, HostMemoryCharge};
use super::lua_promise;

const DECODE_ERROR: &str = "failed to decode image data";
/// Decodes one VM may have submitted and not yet settled or dropped: a fixed
/// count beside the host memory budget, so cancelled requests that still
/// hold their copies on the pool cannot pile up.
const MAX_IMAGE_DECODES_IN_FLIGHT: usize = 16;
// Assigned by work-pool delivery, not background execution: separate VM
// queues must retain the global callback order when the root drains them.
static NEXT_COMPLETION_SEQUENCE: AtomicU64 = AtomicU64::new(0);
pub(super) fn next_completion_sequence() -> u64 {
    NEXT_COMPLETION_SEQUENCE.fetch_add(1, Ordering::Relaxed)
}

/// Completion handle handed to an asynchronous
/// [`ScriptImageDecoder::start_decode`] implementation.
///
/// Call [`Self::resolve`] with premultiplied RGBA8 pixels or [`Self::reject`]
/// once decoding finishes (from a background thread or a later browser
/// event-loop turn). Dropping an unsettled handle rejects the Luau promise with
/// `"failed to decode image data"` unless the request was already cancelled.
pub struct ScriptImageDecodeHandle {
    request_id: u64,
    completions: Arc<Mutex<CompletionQueue>>,
    in_flight: Option<InFlight>,
    cancelled: Arc<AtomicBool>,
    budget: HostMemoryBudget,
    preflight_decoded_bytes: usize,
    settled: bool,
}

impl ScriptImageDecodeHandle {
    /// Returns `true` if the Luau promise was cancelled or its VM was dropped.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Settles the decode with tightly-packed premultiplied RGBA8 pixels.
    ///
    /// Dimensions, byte length, and the VM's host memory budget are validated
    /// before enqueueing the pixels for delivery on the next `poll_async_work`.
    pub fn resolve(mut self, image: DecodedImageRgba) {
        self.settled = true;
        if self.is_cancelled() {
            return;
        }
        match validate_and_charge_decoded_image(image, &self.budget, self.preflight_decoded_bytes) {
            Ok((image, extra_charge)) => {
                lock_unpoisoned(&self.completions).push_back(DecodeCompletion::Success {
                    sequence: next_completion_sequence(),
                    request_id: self.request_id,
                    image,
                    _extra_charge: extra_charge,
                    _in_flight: self.in_flight.take(),
                });
            }
            Err(message) => {
                lock_unpoisoned(&self.completions).push_back(DecodeCompletion::Failure {
                    sequence: next_completion_sequence(),
                    request_id: self.request_id,
                    message,
                    _in_flight: self.in_flight.take(),
                });
            }
        }
    }

    /// Rejects the Luau promise with `message` (falling back to the canonical
    /// `"failed to decode image data"` message when `message` is empty).
    pub fn reject(mut self, message: impl Into<String>) {
        self.settled = true;
        if self.is_cancelled() {
            return;
        }
        let msg = message.into();
        let message = if msg.is_empty() {
            DECODE_ERROR.to_owned()
        } else {
            msg
        };
        lock_unpoisoned(&self.completions).push_back(DecodeCompletion::Failure {
            sequence: next_completion_sequence(),
            request_id: self.request_id,
            message,
            _in_flight: self.in_flight.take(),
        });
    }

    fn into_work_parts(mut self) -> (Option<InFlight>, HostMemoryBudget, usize) {
        self.settled = true;
        (
            self.in_flight.take(),
            self.budget.clone(),
            self.preflight_decoded_bytes,
        )
    }
}

impl Drop for ScriptImageDecodeHandle {
    fn drop(&mut self) {
        if self.settled || self.is_cancelled() {
            return;
        }
        self.settled = true;
        lock_unpoisoned(&self.completions).push_back(DecodeCompletion::Failure {
            sequence: next_completion_sequence(),
            request_id: self.request_id,
            message: DECODE_ERROR.to_owned(),
            _in_flight: self.in_flight.take(),
        });
    }
}

/// Validates a host-decoded image against baseline dimension/byte ceilings and
/// charges any decoded capacity beyond `preflight_decoded_bytes` against the
/// VM's [`HostMemoryBudget`] before the pixels enter the completion queue.
fn validate_and_charge_decoded_image(
    mut image: DecodedImageRgba,
    budget: &HostMemoryBudget,
    preflight_decoded_bytes: usize,
) -> std::result::Result<(DecodedImageRgba, Option<HostMemoryCharge>), String> {
    let Some(expected_len) = decoded_rgba_len(image.width, image.height) else {
        return Err(DECODE_ERROR.to_owned());
    };
    if image.pixels.len() != expected_len {
        return Err(DECODE_ERROR.to_owned());
    }
    image.pixels.shrink_to_fit();
    let actual_bytes = image.pixels.capacity().max(expected_len);
    let extra_bytes = actual_bytes.saturating_sub(preflight_decoded_bytes);
    let extra_charge = if extra_bytes > 0 {
        Some(
            HostMemoryCharge::from_budget(budget.clone(), extra_bytes)
                .map_err(|err| err.to_string())?,
        )
    } else {
        None
    };
    Ok((image, extra_charge))
}

/// Host-injectable still-image decoder backing Luau `context:decodeImage(buf)`.
///
/// Implementations must return tightly-packed **premultiplied RGBA8** pixels
/// (`width * height * 4` bytes) within the baseline image import ceilings
/// (`1..=8192` per side, `<= 64 MiB` decoded). Returning `None` (or pixels
/// outside those ceilings / with mismatched length / exceeding the VM's host
/// memory budget) rejects the Luau promise.
///
/// Synchronous/cache/native decoders only need to implement [`Self::decode_rgba`],
/// which runs on the runtime `WorkPool`. Asynchronous platform decoders (such
/// as browser WASM `createImageBitmap` or WebCodecs `ImageDecoder`) can override
/// [`Self::start_decode`] to take ownership of [`ScriptImageDecodeHandle`] and
/// resolve or reject it on a later event-loop turn without blocking the thread.
///
/// May be called from a background `WorkPool` worker thread when `threading`
/// is enabled, so implementations must be `Send + Sync + 'static`.
pub trait ScriptImageDecoder: Send + Sync {
    fn decode_rgba(&self, encoded: &[u8]) -> Option<DecodedImageRgba>;

    /// Optional asynchronous decode entry point invoked on the VM thread before
    /// falling back to the `WorkPool` + [`Self::decode_rgba`].
    ///
    /// Return `Ok(())` after taking ownership of `handle` (and later call
    /// `handle.resolve(...)` or `handle.reject(...)`). Return
    /// `Err((encoded, handle))` to fall back to [`Self::decode_rgba`] on the
    /// `WorkPool`.
    fn start_decode(
        &self,
        encoded: Vec<u8>,
        handle: ScriptImageDecodeHandle,
    ) -> std::result::Result<(), (Vec<u8>, ScriptImageDecodeHandle)> {
        Err((encoded, handle))
    }
}

struct RustScriptImageDecoder;

impl ScriptImageDecoder for RustScriptImageDecoder {
    /// The bounded decoder: at most 8,192 pixels a side and 64 MiB decoded,
    /// the image import policy. A larger image fails as any undecodable one.
    fn decode_rgba(&self, encoded: &[u8]) -> Option<DecodedImageRgba> {
        decode_image_rgba(encoded)
    }
}

pub(super) fn default_decoder() -> Arc<dyn ScriptImageDecoder> {
    Arc::new(RustScriptImageDecoder)
}

/// One request counted in flight, from submit until its task, async handle, or
/// completion is dropped, on whichever thread that is. Owning the request's
/// initial [`HostMemoryCharge`] ensures cancelled requests refund immediately
/// when their buffers are released without waiting for another VM poll.
struct InFlight {
    count: Arc<AtomicUsize>,
    charge: Option<HostMemoryCharge>,
}

impl InFlight {
    fn admit(count: &Arc<AtomicUsize>, charge: HostMemoryCharge) -> Option<Self> {
        count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current < MAX_IMAGE_DECODES_IN_FLIGHT).then(|| current.saturating_add(1))
            })
            .ok()
            .map(|_| Self {
                count: Arc::clone(count),
                charge: Some(charge),
            })
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        // Refund before releasing the in-flight slot so any observer that sees
        // `in_flight == 0` with Acquire ordering also observes the refunded budget.
        let _ = self.charge.take();
        // Every token was counted when admitted, so this never goes below 0.
        let _ = self
            .count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                Some(current.saturating_sub(1))
            });
    }
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

enum DecodeCompletion {
    Success {
        sequence: u64,
        request_id: u64,
        image: DecodedImageRgba,
        _extra_charge: Option<HostMemoryCharge>,
        _in_flight: Option<InFlight>,
    },
    Failure {
        sequence: u64,
        request_id: u64,
        message: String,
        _in_flight: Option<InFlight>,
    },
}

/// Completions the work pool delivered for one VM's Lua thread. Each counts
/// toward the runtime's queued tally until it is taken or dropped, which lets
/// a root poll skip finding VMs while none has anything queued.
#[derive(Default)]
struct CompletionQueue(VecDeque<DecodeCompletion>);

impl CompletionQueue {
    fn push_back(&mut self, completion: DecodeCompletion) {
        self.0.push_back(completion);
        nux_runtime::vm_completions_queued(1);
    }

    fn take_front(&mut self, limit: usize) -> Vec<DecodeCompletion> {
        let count = self.0.len().min(limit);
        let taken = self.0.drain(..count).collect();
        nux_runtime::vm_completions_taken(count);
        taken
    }

    fn front(&self) -> Option<&DecodeCompletion> {
        self.0.front()
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Drop for CompletionQueue {
    fn drop(&mut self) {
        nux_runtime::vm_completions_taken(self.0.len());
    }
}

struct ImageDecodeTask {
    request_id: u64,
    decoder: Arc<dyn ScriptImageDecoder>,
    encoded: Mutex<Vec<u8>>,
    decoded: Mutex<Option<(DecodedImageRgba, Option<HostMemoryCharge>)>>,
    completions: Arc<Mutex<CompletionQueue>>,
    budget: HostMemoryBudget,
    preflight_decoded_bytes: usize,
    /// Moves into the completion, which then holds the decoded image.
    in_flight: Option<InFlight>,
}

impl ImageDecodeTask {
    fn new(
        request_id: u64,
        decoder: Arc<dyn ScriptImageDecoder>,
        encoded: Vec<u8>,
        completions: Arc<Mutex<CompletionQueue>>,
        budget: HostMemoryBudget,
        preflight_decoded_bytes: usize,
        in_flight: Option<InFlight>,
    ) -> Self {
        Self {
            request_id,
            decoder,
            encoded: Mutex::new(encoded),
            decoded: Mutex::new(None),
            completions,
            budget,
            preflight_decoded_bytes,
            in_flight,
        }
    }

    fn release_buffers(&self) {
        let mut encoded = lock_unpoisoned(&self.encoded);
        encoded.clear();
        encoded.shrink_to_fit();
        lock_unpoisoned(&self.decoded).take();
    }
}

impl WorkCallbacks for ImageDecodeTask {
    fn execute(&mut self, error_message: &mut String) -> bool {
        let encoded = lock_unpoisoned(&self.encoded);
        let Some(decoded) = self.decoder.decode_rgba(&encoded) else {
            *error_message = DECODE_ERROR.to_owned();
            return false;
        };
        match validate_and_charge_decoded_image(decoded, &self.budget, self.preflight_decoded_bytes)
        {
            Ok(charged) => {
                *lock_unpoisoned(&self.decoded) = Some(charged);
                true
            }
            Err(message) => {
                *error_message = message;
                false
            }
        }
    }

    fn on_complete(&mut self) {
        if let Some((image, extra_charge)) = lock_unpoisoned(&self.decoded).take() {
            lock_unpoisoned(&self.completions).push_back(DecodeCompletion::Success {
                sequence: next_completion_sequence(),
                request_id: self.request_id,
                image,
                _extra_charge: extra_charge,
                _in_flight: self.in_flight.take(),
            });
        }
        self.release_buffers();
    }

    fn on_error(&mut self, error: &str) {
        lock_unpoisoned(&self.completions).push_back(DecodeCompletion::Failure {
            sequence: next_completion_sequence(),
            request_id: self.request_id,
            message: error.to_owned(),
            _in_flight: self.in_flight.take(),
        });
        self.release_buffers();
    }

    fn on_cancel(&mut self) {
        self.release_buffers();
        let _ = self.in_flight.take();
    }
}

struct PendingDecode {
    promise: RegistryKey,
    cancellation: Option<WorkCancellationHandle>,
    cancelled: Arc<AtomicBool>,
}

struct PendingDecodeMap {
    index: HashMap<u64, u32>,
    slots: Vec<Option<PendingDecode>>,
    free: Vec<u32>,
}

impl PendingDecodeMap {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    fn contains_key(&self, key: &u64) -> bool {
        self.index.contains_key(key)
    }

    fn get_mut(&mut self, key: &u64) -> Option<&mut PendingDecode> {
        let slot = *self.index.get(key)?;
        self.slots.get_mut(slot as usize)?.as_mut()
    }

    fn insert(&mut self, key: u64, value: PendingDecode) {
        if let Some(&slot) = self.index.get(&key) {
            if let Some(cell) = self.slots.get_mut(slot as usize) {
                *cell = Some(value);
            }
            return;
        }
        if let Some(slot) = self.free.pop() {
            if let Some(cell) = self.slots.get_mut(slot as usize) {
                *cell = Some(value);
                self.index.insert(key, slot);
            }
            return;
        }
        if let Ok(slot) = u32::try_from(self.slots.len()) {
            self.slots.push(Some(value));
            self.index.insert(key, slot);
        }
    }

    fn remove(&mut self, key: &u64) -> Option<PendingDecode> {
        let slot = self.index.remove(key)?;
        let prev = self.slots.get_mut(slot as usize)?.take();
        if prev.is_some() {
            self.free.push(slot);
        }
        prev
    }

    fn drain_values(&mut self) -> Vec<PendingDecode> {
        self.index.clear();
        self.free.clear();
        self.slots.drain(..).flatten().collect()
    }
}

pub(super) struct ImageDecodeRegistry {
    next_request_id: Cell<u64>,
    owner_id: u64,
    decoder: RefCell<Arc<dyn ScriptImageDecoder>>,
    pending: RefCell<PendingDecodeMap>,
    completions: Arc<Mutex<CompletionQueue>>,
    in_flight: Arc<AtomicUsize>,
}

impl ImageDecodeRegistry {
    fn new(decoder: Arc<dyn ScriptImageDecoder>) -> Self {
        Self {
            next_request_id: Cell::new(1),
            owner_id: WorkPool::next_owner_id(),
            decoder: RefCell::new(decoder),
            pending: RefCell::new(PendingDecodeMap::new()),
            completions: Arc::new(Mutex::new(CompletionQueue::default())),
            in_flight: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn set_decoder(&self, decoder: Arc<dyn ScriptImageDecoder>) {
        if let Ok(mut slot) = self.decoder.try_borrow_mut() {
            *slot = decoder;
        }
    }

    fn next_request_id(&self) -> u64 {
        let request_id = self.next_request_id.get();
        let mut next = request_id.wrapping_add(1);
        if let Ok(pending) = self.pending.try_borrow() {
            while next == 0 || pending.contains_key(&next) {
                next = next.wrapping_add(1);
            }
        }
        self.next_request_id.set(next);
        request_id
    }

    fn cancel(&self, request_id: u64) {
        let removed = self
            .pending
            .try_borrow_mut()
            .ok()
            .and_then(|mut pending| pending.remove(&request_id));
        if let Some(pending) = removed {
            pending.cancelled.store(true, Ordering::Release);
            if let Some(cancellation) = pending.cancellation {
                cancellation.cancel();
            }
        }
    }

    fn cancel_all(&self) {
        if let Ok(mut pending_map) = self.pending.try_borrow_mut() {
            for pending in pending_map.drain_values() {
                pending.cancelled.store(true, Ordering::Release);
                if let Some(cancellation) = pending.cancellation {
                    cancellation.cancel();
                }
            }
        }
    }
}

struct ImageDecodeRegistryOwner(Rc<ImageDecodeRegistry>);

impl Drop for ImageDecodeRegistryOwner {
    fn drop(&mut self) {
        self.0.cancel_all();
    }
}

pub(super) fn install(lua: &Lua) {
    if lua.app_data_ref::<ImageDecodeRegistryOwner>().is_none() {
        lua.set_app_data(ImageDecodeRegistryOwner(Rc::new(ImageDecodeRegistry::new(
            default_decoder(),
        ))));
    }
}

pub(super) fn set_decoder(lua: &Lua, decoder: Arc<dyn ScriptImageDecoder>) {
    if let Some(owner) = lua.app_data_ref::<ImageDecodeRegistryOwner>() {
        owner.0.set_decoder(decoder);
        return;
    }
    lua.set_app_data(ImageDecodeRegistryOwner(Rc::new(ImageDecodeRegistry::new(
        decoder,
    ))));
}

fn registry(lua: &Lua) -> Result<Rc<ImageDecodeRegistry>> {
    lua.app_data_ref::<ImageDecodeRegistryOwner>()
        .map(|owner| Rc::clone(&owner.0))
        .ok_or_else(|| crate::luau::Error::runtime("image decode registry is not installed"))
}

pub(super) fn start(lua: &Lua, encoded: Buffer) -> Result<AnyUserData> {
    if encoded.is_empty() {
        return Err(crate::luau::Error::runtime("decodeImage: empty buffer"));
    }

    let registry = registry(lua)?;
    // The copy is charged before it is made, the decoded image before it is
    // submitted, from the header. If a custom host decoder later produces
    // larger pixels (or decodes bytes without a recognized header), any delta
    // is charged before the decoded pixels enter the completion queue.
    // Check in-flight cap before charging so rejected 17th requests fail with
    // the in-flight error even under a tight memory budget.
    if registry.in_flight.load(Ordering::Acquire) >= MAX_IMAGE_DECODES_IN_FLIGHT {
        return Err(crate::luau::Error::runtime(format!(
            "decodeImage: at most {MAX_IMAGE_DECODES_IN_FLIGHT} images may be decoding at once"
        )));
    }
    let budget = HostMemoryBudget::for_lua(lua)?;
    let mut charge = HostMemoryCharge::for_lua(lua, encoded.len())?;
    let encoded = encoded.to_vec();
    let decoded_bytes = preflight_encoded_image(&encoded)
        .and_then(|image| decoded_rgba_len(image.width, image.height))
        .unwrap_or(0);
    charge.grow(decoded_bytes)?;
    let in_flight = InFlight::admit(&registry.in_flight, charge).ok_or_else(|| {
        crate::luau::Error::runtime(format!(
            "decodeImage: at most {MAX_IMAGE_DECODES_IN_FLIGHT} images may be decoding at once"
        ))
    })?;
    let cancelled = Arc::new(AtomicBool::new(false));
    let promise = lua_promise::new_pending(lua)?;
    let promise_ref = lua.create_registry_value(promise.clone())?;
    let request_id = registry.next_request_id();
    let cancel_registry = Rc::clone(&registry);
    let on_cancel = lua.create_function(move |_, ()| {
        cancel_registry.cancel(request_id);
        Ok(())
    })?;
    lua_promise::set_on_cancel(lua, promise.clone(), on_cancel)?;
    crate::SafeRefCell::safe_borrow_mut(&registry.pending)?.insert(
        request_id,
        PendingDecode {
            promise: promise_ref,
            cancellation: None,
            cancelled: Arc::clone(&cancelled),
        },
    );

    let decoder = Arc::clone(&*crate::SafeRefCell::safe_borrow(&registry.decoder)?);
    let handle = ScriptImageDecodeHandle {
        request_id,
        completions: Arc::clone(&registry.completions),
        in_flight: Some(in_flight),
        cancelled,
        budget,
        preflight_decoded_bytes: decoded_bytes,
        settled: false,
    };
    if let Err((encoded, handle)) = decoder.start_decode(encoded, handle) {
        let (in_flight, budget, preflight_decoded_bytes) = handle.into_work_parts();
        let mut task = WorkTask::new(ImageDecodeTask::new(
            request_id,
            decoder,
            encoded,
            Arc::clone(&registry.completions),
            budget,
            preflight_decoded_bytes,
            in_flight,
        ));
        task.set_owner_id(registry.owner_id);
        let cancel_handle = task.cancellation_handle();
        let still_pending = if let Ok(mut pending) = registry.pending.try_borrow_mut() {
            if let Some(entry) = pending.get_mut(&request_id) {
                entry.cancellation = Some(cancel_handle);
                true
            } else {
                false
            }
        } else {
            false
        };
        if still_pending {
            get_global_work_pool().submit(Some(Box::new(task)));
        }
    }
    Ok(promise)
}

/// The registry `install` placed in this VM's app data, if any. The VM keeps
/// it once found, so per-frame async polling skips the app-data lookup.
pub(super) fn installed_registry(lua: &Lua) -> Option<Rc<ImageDecodeRegistry>> {
    lua.app_data_ref::<ImageDecodeRegistryOwner>()
        .map(|owner| Rc::clone(&owner.0))
}

pub(super) fn registry_has_pending_work(registry: &ImageDecodeRegistry) -> bool {
    if !lock_unpoisoned(&registry.completions).is_empty() {
        return true;
    }
    if registry
        .pending
        .try_borrow()
        .is_ok_and(|pending| !pending.is_empty())
    {
        return true;
    }
    nux_runtime::get_global_work_pool_if_exists()
        .is_some_and(|pool| pool.has_pending_work_for_owner(registry.owner_id))
}

pub(super) fn poll_completed(lua: &Lua) -> Result<bool> {
    poll_completed_limit(lua, usize::MAX)
}

pub(super) fn registry_pending_completion_sequence(registry: &ImageDecodeRegistry) -> Option<u64> {
    let completions = lock_unpoisoned(&registry.completions);
    completions.front().map(|completion| match completion {
        DecodeCompletion::Success { sequence, .. } | DecodeCompletion::Failure { sequence, .. } => {
            *sequence
        }
    })
}

fn poll_completed_limit(lua: &Lua, limit: usize) -> Result<bool> {
    let Some(registry) = lua
        .app_data_ref::<ImageDecodeRegistryOwner>()
        .map(|owner| Rc::clone(&owner.0))
    else {
        return Ok(false);
    };
    poll_registry_completed(lua, registry, limit)
}

pub(super) fn poll_registry_completed(
    lua: &Lua,
    registry: Rc<ImageDecodeRegistry>,
    limit: usize,
) -> Result<bool> {
    let completions = lock_unpoisoned(&registry.completions).take_front(limit);
    let mut settled = false;
    for completion in completions {
        let request_id = match &completion {
            DecodeCompletion::Success { request_id, .. }
            | DecodeCompletion::Failure { request_id, .. } => *request_id,
        };
        let Some(pending) =
            crate::SafeRefCell::safe_borrow_mut(&registry.pending)?.remove(&request_id)
        else {
            continue;
        };
        settled = true;
        let promise = lua.registry_value::<AnyUserData>(&pending.promise)?;
        match completion {
            DecodeCompletion::Success { image, .. } => {
                let result = lua.create_table();
                let result = (|| {
                    result.set("data", lua.create_buffer(image.pixels)?)?;
                    result.set("width", image.width)?;
                    result.set("height", image.height)?;
                    Result::Ok(Value::Table(result))
                })();
                match result {
                    Ok(result) => lua_promise::resolve(lua, promise, result)?,
                    Err(_) => lua_promise::reject(lua, promise, DECODE_ERROR.to_owned())?,
                }
            }
            DecodeCompletion::Failure { message, .. } => {
                lua_promise::reject(lua, promise, message)?;
            }
        }
    }
    Ok(settled)
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    #[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
    use crate::luau::Table;
    #[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
    use nux_runtime::{ScriptInstance, ScriptingVm as RuntimeScriptingVm};

    use crate::vm::view_model::{ScriptedContext, create_scripted_context};
    #[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
    use crate::vm::{LuaScriptInstance, ScriptVm};

    fn lua_with_context() -> Lua {
        let lua = Lua::new();
        lua_promise::install_promise_globals(&lua).unwrap();
        install(&lua);
        let context = create_scripted_context(
            &lua,
            ScriptedContext::new(
                &lua,
                Rc::new(RefCell::new(None)),
                Vec::new(),
                Rc::new(Cell::new(false)),
                None,
            ),
        )
        .unwrap();
        lua.globals().set("context", context).unwrap();
        lua
    }

    fn poll_work_until(mut complete: impl FnMut() -> bool) {
        let start = Instant::now();
        loop {
            get_global_work_pool().poll_completed_work(16);
            if complete() {
                return;
            }
            // With threading, polling only delivers completed callbacks; it
            // does not execute the decode. A poll count is not a worker deadline.
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "image decode did not settle"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn drain_work(lua: &Lua) {
        poll_work_until(|| {
            poll_completed(lua).unwrap();
            registry(lua).unwrap().pending.borrow().is_empty()
        });
    }

    // Inventory row 4: requests in flight had no bound.
    #[test]
    fn decodes_in_flight_are_capped() {
        let lua = lua_with_context();
        let (failed, error): (bool, String) = lua
            .load(
                "pending = {} \
                 for i = 1, 16 do pending[i] = context:decodeImage(buffer.create(4)) end \
                 local ok, err = pcall(function() return context:decodeImage(buffer.create(4)) end) \
                 return not ok, tostring(err)",
            )
            .eval()
            .unwrap();
        assert!(failed);
        assert!(
            error.contains("at most 16 images may be decoding at once"),
            "{error}"
        );
        drain_work(&lua);
        lua.load("context:decodeImage(buffer.create(4))")
            .exec()
            .unwrap();
        drain_work(&lua);
    }

    // Inventory rows 3 and 4: the encoded copy and the decoded image are
    // charged to the VM's host memory budget until the promise settles.
    #[test]
    fn a_decode_is_charged_until_it_settles() {
        let lua = lua_with_context();
        super::super::host_memory_budget::HostMemoryBudget::install(&lua, 64).unwrap();
        let budget = super::super::host_memory_budget::HostMemoryBudget::for_lua(&lua).unwrap();
        let (failed, error): (bool, String) = lua
            .load(
                "local ok, err = pcall(function() return context:decodeImage(buffer.create(65)) end) \
                 return not ok, tostring(err)",
            )
            .eval()
            .unwrap();
        assert!(failed);
        assert!(error.contains("64-byte host memory budget"), "{error}");
        lua.load("context:decodeImage(buffer.create(40))")
            .exec()
            .unwrap();
        assert_eq!(budget.used(), 40);
        drain_work(&lua);
        assert_eq!(budget.used(), 0);
    }

    // Codex review: a cancelled request was refunded while its task still
    // held the encoded copy.
    #[test]
    fn a_cancelled_decode_is_charged_until_its_task_lets_go() {
        let lua = lua_with_context();
        let budget = super::super::host_memory_budget::HostMemoryBudget::for_lua(&lua).unwrap();
        lua.load("context:decodeImage(buffer.create(40)):cancel()")
            .exec()
            .unwrap();
        // The pool has not delivered the task's callbacks: it holds the copy.
        assert_eq!(budget.used(), 40);
        let registry = registry(&lua).unwrap();
        poll_work_until(|| {
            poll_completed(&lua).unwrap();
            registry.in_flight.load(Ordering::Acquire) == 0
        });
        poll_completed(&lua).unwrap();
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn upstream_decode_image_cancel_sets_promise_to_cancelled() {
        let lua = lua_with_context();
        let status: String = lua
            .load(
                "local p = context:decodeImage(buffer.create(4)); \
                 p:cancel(); return p:getStatus()",
            )
            .eval()
            .unwrap();
        assert_eq!(status, "Cancelled");
    }

    #[test]
    fn upstream_decode_image_cancel_does_not_fire_and_then() {
        let lua = lua_with_context();
        let called: bool = lua
            .load(
                "local called = false; \
                 local p = context:decodeImage(buffer.create(4)); \
                 p:andThen(function() called = true end); \
                 p:cancel(); return called",
            )
            .eval()
            .unwrap();
        assert!(!called);
    }

    #[test]
    fn upstream_decode_image_cancel_fires_on_cancel_hook() {
        let lua = lua_with_context();
        let fired: bool = lua
            .load(
                "local fired = false; \
                 local p = context:decodeImage(buffer.create(4)); \
                 p:onCancel(function() fired = true end); \
                 p:cancel(); return fired",
            )
            .eval()
            .unwrap();
        assert!(fired);
    }

    #[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
    #[test]
    fn decode_image_resolves_premultiplied_rgba_after_work_pool_poll() {
        let lua = lua_with_context();
        let mut encoded = Vec::new();
        image_webp::WebPEncoder::new(&mut encoded)
            .encode(
                &[240, 120, 60, 128, 10, 20, 30, 255],
                2,
                1,
                image_webp::ColorType::Rgba8,
            )
            .unwrap();
        lua.globals()
            .set("encoded", lua.create_buffer(encoded).unwrap())
            .unwrap();
        lua.load(
            "decoded = nil; decodeError = nil; \
             decodePromise = context:decodeImage(encoded); \
             decodePromise:andThen( \
                 function(value) decoded = value end, \
                 function(reason) decodeError = reason end)",
        )
        .exec()
        .unwrap();

        assert_eq!(
            lua.load("return decodePromise:getStatus()")
                .eval::<String>()
                .unwrap(),
            "Pending"
        );
        drain_work(&lua);

        let status = lua
            .load("return decodePromise:getStatus()")
            .eval::<String>()
            .unwrap();
        let decoded_value = lua.globals().get::<Value>("decoded").unwrap();
        assert!(
            matches!(decoded_value, Value::Table(_)),
            "status={status} decoded={decoded_value:?}"
        );
        let decoded: Table = lua.globals().get("decoded").unwrap();
        let pixels: Buffer = decoded.get("data").unwrap();
        assert_eq!(decoded.get::<u32>("width").unwrap(), 2);
        assert_eq!(decoded.get::<u32>("height").unwrap(), 1);
        assert_eq!(pixels.to_vec(), [120, 60, 30, 128, 10, 20, 30, 255]);
        assert_eq!(status, "Fulfilled");
        assert!(matches!(
            lua.globals().get::<Value>("decodeError"),
            Ok(Value::Nil)
        ));
    }

    #[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
    #[test]
    fn parked_script_settles_decode_from_root_async_poll_without_lua_reentry() {
        let lua = lua_with_context();
        let mut encoded = Vec::new();
        image_webp::WebPEncoder::new(&mut encoded)
            .encode(&[4, 8, 12, 255], 1, 1, image_webp::ColorType::Rgba8)
            .unwrap();
        lua.globals()
            .set("encoded", lua.create_buffer(encoded).unwrap())
            .unwrap();
        lua.load(
            "settled = false; decodePromise = context:decodeImage(encoded); \
             decodePromise:andThen(function() settled = true end)",
        )
        .exec()
        .unwrap();
        let table = lua.create_table();
        let mut instance = LuaScriptInstance::new(table);

        poll_work_until(|| instance.poll_async_work().unwrap());

        assert!(lua.globals().get::<bool>("settled").unwrap());
    }

    #[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
    #[test]
    fn script_callbacks_leave_async_completion_for_the_root_poll_boundary() {
        let lua = lua_with_context();
        let mut encoded = Vec::new();
        image_webp::WebPEncoder::new(&mut encoded)
            .encode(&[4, 8, 12, 255], 1, 1, image_webp::ColorType::Rgba8)
            .unwrap();
        lua.globals()
            .set("encoded", lua.create_buffer(encoded).unwrap())
            .unwrap();
        let table: Table = lua
            .load(
                "decodePromise = context:decodeImage(encoded); \
                 return { advance = function() \
                     observedStatus = decodePromise:getStatus(); return false \
                 end }",
            )
            .eval()
            .unwrap();
        let mut instance = LuaScriptInstance::new(table);

        poll_work_until(|| !lock_unpoisoned(&registry(&lua).unwrap().completions).is_empty());
        assert!(
            !lock_unpoisoned(&registry(&lua).unwrap().completions).is_empty(),
            "decode completion never reached the VM-owned queue"
        );

        assert!(
            !instance
                .call_advance_truthy(1.0 / 60.0, &mut nux_runtime::NoopScriptHost)
                .unwrap()
        );
        assert_eq!(
            lua.globals().get::<String>("observedStatus").unwrap(),
            "Pending",
            "ordinary script callbacks must not replace Artboard::advance as the async poll authority"
        );

        assert!(instance.poll_async_work().unwrap());
        assert_eq!(
            lua.load("return decodePromise:getStatus()")
                .eval::<String>()
                .unwrap(),
            "Fulfilled"
        );
    }

    #[cfg(any(target_vendor = "apple", feature = "software-decoders"))]
    #[test]
    fn vm_callbacks_leave_async_completion_for_the_artboard_poll_boundary() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();
        let context = create_scripted_context(
            lua,
            ScriptedContext::new(
                lua,
                Rc::new(RefCell::new(None)),
                Vec::new(),
                Rc::new(Cell::new(false)),
                None,
            ),
        )
        .unwrap();
        lua.globals().set("context", context).unwrap();
        let mut encoded = Vec::new();
        image_webp::WebPEncoder::new(&mut encoded)
            .encode(&[4, 8, 12, 255], 1, 1, image_webp::ColorType::Rgba8)
            .unwrap();
        lua.globals()
            .set("encoded", lua.create_buffer(encoded).unwrap())
            .unwrap();
        lua.load("decodePromise = context:decodeImage(encoded)")
            .exec()
            .unwrap();

        poll_work_until(|| !lock_unpoisoned(&registry(lua).unwrap().completions).is_empty());
        vm.eval::<()>("local callbackRan = true").unwrap();
        assert_eq!(
            lua.load("return decodePromise:getStatus()")
                .eval::<String>()
                .unwrap(),
            "Pending",
            "ordinary VM callbacks must not replace Artboard::advance as the async poll authority"
        );

        assert!(RuntimeScriptingVm::poll_async_work(&vm).unwrap());
        assert_eq!(
            lua.load("return decodePromise:getStatus()")
                .eval::<String>()
                .unwrap(),
            "Fulfilled"
        );
    }

    #[test]
    fn decode_image_rejects_invalid_encoded_bytes_after_work_pool_poll() {
        let lua = lua_with_context();
        lua.load(
            "decodeError = nil; decodePromise = context:decodeImage(buffer.create(4)); \
             decodePromise:catch(function(reason) decodeError = reason end)",
        )
        .exec()
        .unwrap();
        drain_work(&lua);

        assert_eq!(
            lua.load("return decodePromise:getStatus()")
                .eval::<String>()
                .unwrap(),
            "Rejected"
        );
        assert_eq!(
            lua.globals().get::<String>("decodeError").unwrap(),
            DECODE_ERROR
        );
    }
}

#[cfg(test)]
mod custom_decoder_tests {
    use super::*;
    use std::time::{Duration, Instant};

    use crate::luau::Table;
    use crate::vm::ScriptVm;
    use crate::vm::view_model::{ScriptedContext, create_scripted_context};
    use nux_runtime::ScriptingVm as RuntimeScriptingVm;

    fn exec_source_via_bytecode(vm: &ScriptVm, name: &str, source: &str) {
        let bytecode = nux_luau_compiler::compile_source_bytes(
            source.as_bytes(),
            &nux_luau_compiler::SafeCompileOptions::default(),
        )
        .expect("compile Luau source via dev-dep compiler");
        let func = vm.load_bytecode(name, &bytecode).expect("load bytecode");
        func.call::<()>(()).expect("exec bytecode");
    }

    fn poll_vm_until_settled(vm: &ScriptVm) {
        let start = Instant::now();
        loop {
            get_global_work_pool().poll_completed_work(16);
            if RuntimeScriptingVm::poll_async_work(vm).expect("poll_async_work") {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "custom ScriptImageDecoder decode did not settle"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    struct StubScriptImageDecoder {
        expected_magic: Vec<u8>,
        output: DecodedImageRgba,
        calls: Arc<AtomicUsize>,
    }

    impl ScriptImageDecoder for StubScriptImageDecoder {
        fn decode_rgba(&self, encoded: &[u8]) -> Option<DecodedImageRgba> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            (encoded == self.expected_magic.as_slice()).then(|| self.output.clone())
        }
    }

    #[test]
    fn custom_script_image_decoder_services_context_decode_image_without_software_decoders() {
        let calls_first = Arc::new(AtomicUsize::new(0));
        let first_decoder = Arc::new(StubScriptImageDecoder {
            expected_magic: b"HOST_IMG_1".to_vec(),
            output: DecodedImageRgba {
                width: 2,
                height: 1,
                pixels: vec![120, 60, 30, 128, 10, 20, 30, 255],
            },
            calls: Arc::clone(&calls_first),
        });

        // Setting the custom decoder BEFORE `install_rive_globals()` must be
        // preserved when globals are installed.
        let vm = ScriptVm::new();
        vm.set_image_decoder(Some(first_decoder));
        vm.install_rive_globals().expect("install globals");
        let lua = vm.lua();
        let context = create_scripted_context(
            lua,
            ScriptedContext::new(
                lua,
                Rc::new(RefCell::new(None)),
                Vec::new(),
                Rc::new(Cell::new(false)),
                None,
            ),
        )
        .expect("context");
        lua.globals().set("context", context).expect("set context");
        lua.globals()
            .set(
                "encoded1",
                lua.create_buffer(b"HOST_IMG_1".to_vec()).expect("buf1"),
            )
            .expect("set encoded1");

        exec_source_via_bytecode(
            &vm,
            "decode_first",
            "decoded1 = nil; err1 = nil; \
             p1 = context:decodeImage(encoded1); \
             p1:andThen(function(v) decoded1 = v end, function(e) err1 = e end)",
        );
        poll_vm_until_settled(&vm);

        assert_eq!(calls_first.load(Ordering::Acquire), 1);
        assert!(matches!(lua.globals().get::<Value>("err1"), Ok(Value::Nil)));
        let decoded1: Table = lua.globals().get("decoded1").expect("decoded1 table");
        let pixels1: Buffer = decoded1.get("data").expect("data buffer");
        assert_eq!(decoded1.get::<u32>("width").expect("width"), 2);
        assert_eq!(decoded1.get::<u32>("height").expect("height"), 1);
        assert_eq!(pixels1.to_vec(), [120, 60, 30, 128, 10, 20, 30, 255]);

        // Replacing the decoder AFTER `install_rive_globals()` updates the
        // live registry in place for subsequent `context:decodeImage` calls.
        let calls_second = Arc::new(AtomicUsize::new(0));
        let second_decoder = Arc::new(StubScriptImageDecoder {
            expected_magic: b"HOST_IMG_2".to_vec(),
            output: DecodedImageRgba {
                width: 1,
                height: 1,
                pixels: vec![9, 8, 7, 255],
            },
            calls: Arc::clone(&calls_second),
        });
        vm.set_image_decoder(Some(second_decoder));
        lua.globals()
            .set(
                "encoded2",
                lua.create_buffer(b"HOST_IMG_2".to_vec()).expect("buf2"),
            )
            .expect("set encoded2");
        exec_source_via_bytecode(
            &vm,
            "decode_second",
            "decoded2 = nil; err2 = nil; \
             p2 = context:decodeImage(encoded2); \
             p2:andThen(function(v) decoded2 = v end, function(e) err2 = e end)",
        );
        poll_vm_until_settled(&vm);
        assert_eq!(calls_second.load(Ordering::Acquire), 1);
        let decoded2: Table = lua.globals().get("decoded2").expect("decoded2 table");
        let pixels2: Buffer = decoded2.get("data").expect("data buffer");
        assert_eq!(decoded2.get::<u32>("width").expect("width"), 1);
        assert_eq!(decoded2.get::<u32>("height").expect("height"), 1);
        assert_eq!(pixels2.to_vec(), [9, 8, 7, 255]);

        // A buggy custom decoder returning mismatched pixel length must fail
        // closed with the canonical decode error string.
        struct BadLenDecoder;
        impl ScriptImageDecoder for BadLenDecoder {
            fn decode_rgba(&self, _encoded: &[u8]) -> Option<DecodedImageRgba> {
                Some(DecodedImageRgba {
                    width: 2,
                    height: 2,
                    pixels: vec![0; 4], // expected 16 bytes
                })
            }
        }
        vm.set_image_decoder(Some(Arc::new(BadLenDecoder)));
        exec_source_via_bytecode(
            &vm,
            "decode_bad_len",
            "errBad = nil; \
             pBad = context:decodeImage(encoded2); \
             pBad:catch(function(e) errBad = e end)",
        );
        poll_vm_until_settled(&vm);
        assert_eq!(
            lua.globals().get::<String>("errBad").expect("errBad"),
            DECODE_ERROR
        );

        // Passing `None` restores the default built-in decoder (which rejects
        // our synthetic non-image bytes).
        vm.set_image_decoder(None);
        exec_source_via_bytecode(
            &vm,
            "decode_default",
            "errDefault = nil; \
             pDefault = context:decodeImage(encoded2); \
             pDefault:catch(function(e) errDefault = e end)",
        );
        poll_vm_until_settled(&vm);
        assert_eq!(
            lua.globals()
                .get::<String>("errDefault")
                .expect("errDefault"),
            DECODE_ERROR
        );
    }

    #[test]
    fn async_script_image_decoder_resolves_cancels_and_enforces_host_memory_budget() {
        type PendingSlot = Arc<Mutex<Vec<(Vec<u8>, ScriptImageDecodeHandle)>>>;

        struct AsyncHostDecoder {
            pending: PendingSlot,
        }

        impl ScriptImageDecoder for AsyncHostDecoder {
            fn decode_rgba(&self, _encoded: &[u8]) -> Option<DecodedImageRgba> {
                None
            }

            fn start_decode(
                &self,
                encoded: Vec<u8>,
                handle: ScriptImageDecodeHandle,
            ) -> std::result::Result<(), (Vec<u8>, ScriptImageDecodeHandle)> {
                lock_unpoisoned(&self.pending).push((encoded, handle));
                Ok(())
            }
        }

        let pending: PendingSlot = Arc::new(Mutex::new(Vec::new()));
        let vm = ScriptVm::new();
        vm.set_image_decoder(Some(Arc::new(AsyncHostDecoder {
            pending: Arc::clone(&pending),
        })));
        vm.install_rive_globals().expect("install globals");
        let lua = vm.lua();
        // Tighten the VM's host memory budget to 40 bytes so we verify actual
        // host-decoded pixel accounting when preflight returns 0 bytes.
        HostMemoryBudget::install(lua, 40).expect("install budget");
        let budget = HostMemoryBudget::for_lua(lua).expect("budget");

        let context = create_scripted_context(
            lua,
            ScriptedContext::new(
                lua,
                Rc::new(RefCell::new(None)),
                Vec::new(),
                Rc::new(Cell::new(false)),
                None,
            ),
        )
        .expect("context");
        lua.globals().set("context", context).expect("set context");
        lua.globals()
            .set("raw", lua.create_buffer(b"ASYNC_8B".to_vec()).expect("buf"))
            .expect("set raw");

        // 1. Start an async decode; before JS resolves, `has_pending_async_work`
        //    is true (even though WorkPool has no task), `poll_async_work` is
        //    false, and encoded bytes (8) are charged.
        exec_source_via_bytecode(
            &vm,
            "async_ok",
            "asyncVal = nil; asyncErr = nil; \
             pAsync = context:decodeImage(raw); \
             pAsync:andThen(function(v) asyncVal = v end, function(e) asyncErr = e end)",
        );
        assert!(RuntimeScriptingVm::has_pending_async_work(&vm));
        assert!(!RuntimeScriptingVm::poll_async_work(&vm).expect("poll pending"));
        assert_eq!(budget.used(), 8);

        // Resolve asynchronously on a later "event-loop turn" with 2x2 RGBA (16 bytes).
        let (encoded, handle) = lock_unpoisoned(&pending).pop().expect("queued handle");
        assert_eq!(encoded, b"ASYNC_8B");
        assert!(!handle.is_cancelled());
        handle.resolve(DecodedImageRgba {
            width: 2,
            height: 2,
            pixels: vec![99u8; 16],
        });
        // While queued in CompletionQueue before poll, both encoded (8) AND
        // decoded pixels (16) must be charged against HostMemoryBudget!
        assert_eq!(budget.used(), 24);
        assert!(RuntimeScriptingVm::poll_async_work(&vm).expect("poll settled"));
        assert!(!RuntimeScriptingVm::has_pending_async_work(&vm));
        assert_eq!(budget.used(), 0);
        let decoded: Table = lua.globals().get("asyncVal").expect("asyncVal table");
        assert_eq!(decoded.get::<u32>("width").expect("w"), 2);
        assert_eq!(decoded.get::<u32>("height").expect("h"), 2);
        assert_eq!(
            decoded.get::<Buffer>("data").expect("data").to_vec(),
            vec![99u8; 16]
        );

        // 2. Host-decoded pixels exceeding HostMemoryBudget (8 encoded + 36 decoded = 44 > 40)
        //    must be rejected BEFORE entering the completion queue without leaking budget.
        exec_source_via_bytecode(
            &vm,
            "async_oom",
            "oomErr = nil; \
             pOom = context:decodeImage(raw); \
             pOom:catch(function(e) oomErr = e end)",
        );
        let (_, oom_handle) = lock_unpoisoned(&pending).pop().expect("oom handle");
        oom_handle.resolve(DecodedImageRgba {
            width: 3,
            height: 3,
            pixels: vec![1u8; 36],
        });
        assert_eq!(budget.used(), 8);
        assert!(RuntimeScriptingVm::poll_async_work(&vm).expect("poll oom"));
        assert_eq!(budget.used(), 0);
        let oom_err: String = lua.globals().get("oomErr").expect("oomErr");
        assert!(oom_err.contains("40-byte host memory budget"), "{oom_err}");

        // 3. Cancelling an in-flight async decode sets `handle.is_cancelled()`
        //    and retains its encoded charge until the handle drops, then refunds
        //    immediately on drop WITHOUT needing another `poll_async_work`.
        exec_source_via_bytecode(
            &vm,
            "async_cancel",
            "pCancel = context:decodeImage(raw); pCancel:cancel()",
        );
        let (_, cancel_handle) = lock_unpoisoned(&pending).pop().expect("cancel handle");
        assert!(cancel_handle.is_cancelled());
        assert!(!RuntimeScriptingVm::has_pending_async_work(&vm));
        assert_eq!(budget.used(), 8);
        drop(cancel_handle);
        assert_eq!(
            budget.used(),
            0,
            "dropping a cancelled async handle must refund HostMemoryBudget immediately without polling"
        );

        // 4. Dropping an unsettled async handle without calling resolve/reject
        //    fails closed with DECODE_ERROR instead of hanging the promise.
        exec_source_via_bytecode(
            &vm,
            "async_drop",
            "dropErr = nil; \
             pDrop = context:decodeImage(raw); \
             pDrop:catch(function(e) dropErr = e end)",
        );
        let (_, drop_handle) = lock_unpoisoned(&pending).pop().expect("drop handle");
        drop(drop_handle);
        assert!(RuntimeScriptingVm::poll_async_work(&vm).expect("poll drop"));
        assert_eq!(
            lua.globals().get::<String>("dropErr").expect("dropErr"),
            DECODE_ERROR
        );
        assert_eq!(budget.used(), 0);

        // 5. Synchronous `decode_rgba` host decoders also enforce HostMemoryBudget
        //    on actual decoded pixel buffers when preflight returns 0.
        struct OversizedSyncDecoder;
        impl ScriptImageDecoder for OversizedSyncDecoder {
            fn decode_rgba(&self, _encoded: &[u8]) -> Option<DecodedImageRgba> {
                Some(DecodedImageRgba {
                    width: 3,
                    height: 3,
                    pixels: vec![1u8; 36], // 8 encoded + 36 decoded = 44 > 40
                })
            }
        }
        vm.set_image_decoder(Some(Arc::new(OversizedSyncDecoder)));
        exec_source_via_bytecode(
            &vm,
            "sync_oom",
            "syncOomErr = nil; \
             pSyncOom = context:decodeImage(raw); \
             pSyncOom:catch(function(e) syncOomErr = e end)",
        );
        poll_vm_until_settled(&vm);
        let sync_oom_err: String = lua.globals().get("syncOomErr").expect("syncOomErr");
        assert!(
            sync_oom_err.contains("40-byte host memory budget"),
            "{sync_oom_err}"
        );
        assert_eq!(budget.used(), 0);
    }
}
