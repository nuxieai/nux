//! Browser host boundary. Only copied bytes and shared-object descriptors cross
//! Wasm instances; Lua values, Arc addresses and allocator state never do.
use serde_json::Value;

#[allow(unsafe_code)]
mod host;
pub use host::{alloc, free, kernel_request};

/// Processor execution deadlines need the host clock. Hostless builds refuse
/// every processor, offline lanes included, instead of running unbounded.
pub(super) fn require_host() -> Result<(), String> {
    if cfg!(feature = "browser-audio-host") {
        Ok(())
    } else {
        Err("audio needs the browser audio host".into())
    }
}

pub(super) fn request(value: Value) -> Result<Value, String> {
    let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    let mut output = vec![0; 1024];
    // A short output buffer must not execute the operation twice: operation 2
    // drains the response cached by the host on the same synchronous call stack.
    let mut length = host::call(1, &bytes, &mut output);
    if length < 0 {
        let required = length
            .checked_neg()
            .ok_or("invalid browser audio response")? as usize;
        output
            .try_reserve_exact(required.saturating_sub(output.len()))
            .map_err(|_| "cannot allocate browser audio response")?;
        output.resize(required, 0);
        length = host::call(2, &[], &mut output);
    }
    let response = usize::try_from(length)
        .ok()
        .and_then(|length| output.get(..length))
        .ok_or("invalid browser audio response length")?;
    let result: Value = serde_json::from_slice(response).map_err(|e| e.to_string())?;
    if result.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        return Err(result
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("browser audio host failed")
            .into());
    }
    Ok(result.get("value").cloned().unwrap_or_default())
}

/// Binary shared operations avoid JSON serialization on the audio callback.
pub(super) fn raw_shared(
    op: u32,
    owner: u32,
    id: u32,
    bytes: &mut [u8],
    offset: u32,
    value: u32,
) -> Result<usize, String> {
    let result = host::shared(op, owner, id, bytes, offset, value);
    if result < 0.0 {
        Err("invalid or closed shared audio transport".into())
    } else {
        Ok(result as usize)
    }
}

/// Browser worklets may lack `performance`; the host supplies the same
/// performance.now / Date.now selection as upstream's lane implementation.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub(super) struct Instant(f64);
impl Instant {
    pub fn now() -> Self {
        Self(host::now())
    }
    /// Never `None`: the clock is a float. Matches `std::time::Instant`.
    pub fn checked_add(self, value: std::time::Duration) -> Option<Self> {
        Some(Self(self.0 + value.as_secs_f64() * 1000.0))
    }
}

use super::luau_audio_processor_engine::BrowserKernel;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Aggregate byte ceiling for all modules staged into one browser audio
/// worklet instance before `BrowserKernel::start` builds its processor VM.
pub(super) const MAX_STAGED_MODULE_BYTES: usize = 64 << 20;
const MAX_STAGED_MODULES: usize = 4_096;

struct StagedModule {
    chunks: Vec<Box<[u8]>>,
    bytes: usize,
}

impl StagedModule {
    fn into_arc(mut self) -> Result<std::sync::Arc<[u8]>, String> {
        if self.chunks.is_empty() {
            return Ok(std::sync::Arc::from(&[][..]));
        }
        if self.chunks.len() == 1
            && let Some(only) = self.chunks.pop()
        {
            return Ok(std::sync::Arc::from(only));
        }
        let mut out = Vec::new();
        out.try_reserve_exact(self.bytes)
            .map_err(|_| "cannot allocate staged processor module")?;
        for chunk in self.chunks {
            out.extend_from_slice(&chunk);
        }
        Ok(std::sync::Arc::from(out))
    }
}

pub(super) struct StagedModules {
    modules: BTreeMap<String, StagedModule>,
    total_bytes: usize,
}

impl StagedModules {
    const fn new() -> Self {
        Self {
            modules: BTreeMap::new(),
            total_bytes: 0,
        }
    }

    fn clear(&mut self) {
        self.modules.clear();
        self.total_bytes = 0;
    }

    fn take(&mut self) -> BTreeMap<String, StagedModule> {
        self.total_bytes = 0;
        std::mem::take(&mut self.modules)
    }

    /// Charge both payload bytes and per-chunk metadata so neither many tiny
    /// chunks nor oversized module names can bypass `MAX_STAGED_MODULE_BYTES`.
    fn chunk_charge(len: usize) -> Option<usize> {
        if len == 0 {
            Some(0)
        } else {
            len.checked_add(std::mem::size_of::<Box<[u8]>>())
        }
    }

    fn stage(&mut self, name: &str, chunk: Vec<u8>, reset: bool) -> Result<(), String> {
        let existing_charge = self.modules.get(name).map_or(0, |m| {
            m.bytes.saturating_add(
                m.chunks
                    .len()
                    .saturating_mul(std::mem::size_of::<Box<[u8]>>()),
            )
        });
        let is_new = !self.modules.contains_key(name);
        if is_new && self.modules.len() >= MAX_STAGED_MODULES {
            return Err("too many staged processor modules".into());
        }
        let add_charge = Self::chunk_charge(chunk.len())
            .ok_or("staged processor modules exceed 64 MiB limit")?;
        let name_charge = if is_new { name.len() } else { 0 };
        let base_total = if reset {
            self.total_bytes.saturating_sub(existing_charge)
        } else {
            self.total_bytes
        };
        let next_total = base_total
            .checked_add(name_charge)
            .and_then(|n| n.checked_add(add_charge))
            .filter(|&n| n <= MAX_STAGED_MODULE_BYTES)
            .ok_or("staged processor modules exceed 64 MiB limit")?;

        let boxed = if chunk.is_empty() {
            None
        } else {
            Some(chunk.into_boxed_slice())
        };

        if reset {
            let mut chunks = Vec::new();
            let bytes = if let Some(b) = boxed {
                let len = b.len();
                chunks
                    .try_reserve_exact(1)
                    .map_err(|_| "cannot allocate staged processor module")?;
                chunks.push(b);
                len
            } else {
                0
            };
            self.modules
                .insert(name.to_owned(), StagedModule { chunks, bytes });
            self.total_bytes = next_total;
            return Ok(());
        }

        if let Some(existing) = self.modules.get_mut(name) {
            if let Some(b) = boxed {
                let len = b.len();
                existing
                    .chunks
                    .try_reserve(1)
                    .map_err(|_| "cannot allocate staged processor module")?;
                existing.chunks.push(b);
                existing.bytes = existing.bytes.saturating_add(len);
            }
        } else {
            let mut chunks = Vec::new();
            let bytes = if let Some(b) = boxed {
                let len = b.len();
                chunks
                    .try_reserve_exact(1)
                    .map_err(|_| "cannot allocate staged processor module")?;
                chunks.push(b);
                len
            } else {
                0
            };
            self.modules
                .insert(name.to_owned(), StagedModule { chunks, bytes });
        }
        self.total_bytes = next_total;
        Ok(())
    }
}

pub(super) fn take_staged_as_arcs(
    staged: BTreeMap<String, StagedModule>,
) -> Result<(BTreeMap<String, std::sync::Arc<[u8]>>, usize), String> {
    let mut total_bytes = 0usize;
    let mut out = BTreeMap::new();
    for (name, module) in staged {
        total_bytes = total_bytes
            .checked_add(module.bytes)
            .filter(|&n| n <= MAX_STAGED_MODULE_BYTES)
            .ok_or("processor modules exceed 64 MiB limit")?;
        out.insert(name, module.into_arc()?);
    }
    Ok((out, total_bytes))
}

thread_local! {
    static KERNEL: RefCell<Option<BrowserKernel>> = const { RefCell::new(None) };
    static STAGED_MODULES: RefCell<StagedModules> = const { RefCell::new(StagedModules::new()) };
    static RESPONSE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// One kernel request (`host::kernel_request`): runs the JSON request in
/// `bytes` and returns the address of its JSON response, `response_len()`
/// bytes kept until the next request.
fn run_kernel_request(bytes: &[u8]) -> *const u8 {
    let result = (|| -> Result<Value, String> {
        let request: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        KERNEL.with(|slot| {
            // Starting a processor runs its script; a request arriving from
            // inside that (a re-entrant host call) is refused, not a panic.
            let mut slot = slot
                .try_borrow_mut()
                .map_err(|_| "processor kernel is busy")?;
            match request.get("op").and_then(Value::as_str) {
                Some("stage_module") => {
                    if slot.is_some() {
                        return Err("processor already initialized".into());
                    }
                    let name = request
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or("missing staged module name")?;
                    let chunk: Vec<u8> = serde_json::from_value(
                        request
                            .get("bytes")
                            .cloned()
                            .ok_or("missing staged module bytes")?,
                    )
                    .map_err(|e| e.to_string())?;
                    let reset = request
                        .get("reset")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    STAGED_MODULES.with(|staged| {
                        let mut staged = staged
                            .try_borrow_mut()
                            .map_err(|_| "processor module staging is busy")?;
                        staged.stage(name, chunk, reset)?;
                        Ok(Value::Null)
                    })
                }
                Some("start") => {
                    if slot.is_some() {
                        return Err("processor already initialized".into());
                    }
                    let staged = STAGED_MODULES.with(|staged| {
                        staged
                            .try_borrow_mut()
                            .map(|mut staged| staged.take())
                            .map_err(|_| "processor module staging is busy".to_owned())
                    })?;
                    let (staged_arcs, staged_bytes) = take_staged_as_arcs(staged)?;
                    *slot = Some(BrowserKernel::start(&request, staged_arcs, staged_bytes)?);
                    Ok(Value::Null)
                }
                Some("poll") => Ok(slot.as_ref().map(BrowserKernel::poll).unwrap_or_else(
                    || serde_json::json!({"state":"stopped","error":null,"logs":[]}),
                )),
                Some("stop") => {
                    *slot = None;
                    STAGED_MODULES.with(|staged| {
                        if let Ok(mut staged) = staged.try_borrow_mut() {
                            staged.clear();
                        }
                    });
                    Ok(Value::Null)
                }
                _ => Err("unknown processor kernel operation".into()),
            }
        })
    })();
    let value = match result {
        Ok(value) => serde_json::json!({"ok":true,"value":value}),
        Err(error) => serde_json::json!({"ok":false,"error":error}),
    };
    // A `Value` has string keys only, so it always serializes.
    let bytes = serde_json::to_vec(&value)
        .unwrap_or_else(|_| br#"{"ok":false,"error":"cannot encode response"}"#.to_vec());
    RESPONSE.with(|slot| match slot.try_borrow_mut() {
        Ok(mut slot) => {
            *slot = bytes;
            slot.as_ptr()
        }
        Err(_) => std::ptr::null(),
    })
}
pub fn response_len() -> usize {
    RESPONSE.with(|slot| slot.try_borrow().map_or(0, |slot| slot.len()))
}
/// Renders `frames` frames; null when nothing was rendered (no processor, a
/// failed one, or a call from inside a running processor).
pub fn render(frames: u32, low: u32, high: u32) -> *const f32 {
    KERNEL.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return std::ptr::null();
        };
        slot.as_mut().map_or(std::ptr::null(), |lane| {
            lane.render(frames, u64::from(low) | (u64::from(high) << 32))
        })
    })
}

/// Wake the main runtime after a worklet state/log event. Embedders attach this
/// export to createAudioHost so idle artboards also observe asynchronous errors.
pub fn notify(id: u32) {
    super::luau_audio_processor_engine::browser_notify(id);
}
