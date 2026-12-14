//! One worklet lane. Initialization is invoked by the worklet's message handler;
//! only render() is invoked by its AudioWorkletProcessor.process callback.
use super::*;
use serde_json::Value;

pub(in super::super) struct BrowserKernel {
    processor: Processor,
    output: Vec<f32>,
}
impl BrowserKernel {
    pub(in super::super) fn start(
        value: &Value,
        staged_modules: BTreeMap<String, Vec<u8>>,
    ) -> Result<Self, String> {
        let mut total_bytes: usize = 0;
        let mut modules: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
        for (name, bytes) in staged_modules {
            total_bytes = total_bytes
                .checked_add(bytes.len())
                .filter(|&n| n <= super::super::luau_audio_web::MAX_STAGED_MODULE_BYTES)
                .ok_or("processor modules exceed 64 MiB limit")?;
            modules.insert(name, Arc::from(bytes));
        }
        match value.get("modules") {
            Some(inline) => {
                let obj = inline.as_object().ok_or("missing processor modules")?;
                for (name, bytes) in obj {
                    let bytes = serde_json::from_value::<Vec<u8>>(bytes.clone())
                        .map_err(|e| e.to_string())?;
                    let replaced = modules.get(name).map_or(0, |old| old.len());
                    total_bytes = total_bytes
                        .saturating_sub(replaced)
                        .checked_add(bytes.len())
                        .filter(|&n| n <= super::super::luau_audio_web::MAX_STAGED_MODULE_BYTES)
                        .ok_or("processor modules exceed 64 MiB limit")?;
                    modules.insert(name.clone(), Arc::from(bytes));
                }
            }
            None if modules.is_empty() => return Err("missing processor modules".into()),
            None => {}
        }
        let name = value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or("missing processor name")?
            .to_owned();
        let number = |key: &str| -> Result<u32, String> {
            value
                .get("format")
                .and_then(|format| format.get(key))
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| format!("invalid processor {key}"))
        };
        let rate = number("sampleRate")?;
        let channels = number("channels")?;
        let max_frames = number("maxFrames")?;
        let count = (channels as usize)
            .checked_mul(max_frames as usize)
            .ok_or("processor output too large")?;
        let mut output = Vec::new();
        output
            .try_reserve_exact(count)
            .map_err(|_| "cannot allocate processor output")?;
        output.resize(count, 0.0);
        let input = super::super::luau_audio_shared::decode_wire(
            value.get("input").cloned().unwrap_or_default(),
        )?;
        let hard_blocks = value
            .get("hardBlocks")
            .and_then(serde_json::Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or("invalid hardBlocks")?;
        let memory_limit = value
            .get("memoryLimit")
            .and_then(serde_json::Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .ok_or("invalid memoryLimit")?;
        let hash_seed = match value.get("hashSeed") {
            Some(Value::Array(words)) if words.len() == 4 => {
                let mut parsed = [0u32; 4];
                for (slot, word) in parsed.iter_mut().zip(words.iter()) {
                    *slot = word
                        .as_u64()
                        .and_then(|v| u32::try_from(v).ok())
                        .ok_or("invalid hashSeed")?;
                }
                let [w0, w1, w2, w3] = parsed;
                let k0 = u64::from(w0) | (u64::from(w1) << 32);
                let k1 = u64::from(w2) | (u64::from(w3) << 32);
                Some((k0, k1))
            }
            Some(_) => return Err("invalid hashSeed".into()),
            None => nuxie_runtime::host_entropy_seed(),
        };
        let processor = Processor::new_with_hash_seed(
            Arc::new(Shared::new(RUNNING)),
            name,
            modules,
            input,
            rate,
            channels,
            max_frames,
            hard_blocks,
            memory_limit,
            hash_seed,
        )?;
        Ok(Self { processor, output })
    }
    pub(in super::super) fn render(&mut self, frames: u32, start_frame: u64) -> *const f32 {
        if frames > self.processor.max_frames {
            self.processor
                .shared()
                .fail("audio format exceeds initialized processor format".into());
            return std::ptr::null();
        }
        if self.processor.shared().state.load(Ordering::Acquire) != RUNNING {
            return std::ptr::null();
        }
        // `frames` is at most `max_frames`, so this is a prefix of `output`.
        let Some(output) = (frames as usize)
            .checked_mul(self.processor.channels as usize)
            .and_then(|count| self.output.get_mut(..count))
        else {
            self.processor
                .shared()
                .fail("audio format exceeds initialized processor format".into());
            return std::ptr::null();
        };
        self.processor.render(output, frames, start_frame);
        if self.processor.shared().state.load(Ordering::Acquire) != RUNNING {
            std::ptr::null()
        } else {
            self.output.as_ptr()
        }
    }
    pub(in super::super) fn poll(&self) -> Value {
        let shared = self.processor.shared();
        shared.poll_notification();
        serde_json::json!({"state":if shared.state.load(Ordering::Acquire) == RUNNING {"running"} else {"failed"},
            "error":shared.error.get(), "logs":shared.logs.take()})
    }
}
impl Drop for BrowserKernel {
    fn drop(&mut self) {
        self.processor.shared().retire();
    }
}
