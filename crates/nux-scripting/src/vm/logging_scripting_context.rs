//! Lua error extraction for the one native logging context owned by the VM.

use crate::luau::Error;

pub use nux_runtime::source::logging_scripting_context::{ScriptingLogLevel, ScriptingLogSink};

type LocalLogSink = std::rc::Rc<dyn Fn(ScriptingLogLevel, &[u8])>;

#[derive(Clone, Default)]
pub(super) struct LoggingScriptingContext {
    sink: std::rc::Rc<std::cell::RefCell<Option<LocalLogSink>>>,
    line: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
}

impl LoggingScriptingContext {
    pub(super) fn for_lua(lua: &crate::luau::Lua) -> Option<Self> {
        lua.app_data_ref::<Self>()
            .map(|logging| logging.clone())
            .or_else(|| {
                lua.with_vm(|vm| Ok(vm.app_data::<Self>().map(|logging| (*logging).clone())))
                    .ok()
                    .flatten()
            })
    }

    pub(super) fn set_sink(&self, sink: LocalLogSink) {
        if let Ok(mut slot) = self.sink.try_borrow_mut() {
            *slot = Some(sink);
        }
    }

    pub(super) fn clear_sink(&self) {
        if let Ok(mut slot) = self.sink.try_borrow_mut() {
            *slot = None;
        }
    }

    pub(super) fn begin_line(&self) {
        if let Ok(mut line) = self.line.try_borrow_mut() {
            line.clear();
        }
    }

    pub(super) fn append(&self, bytes: &[u8]) {
        if let Ok(mut line) = self.line.try_borrow_mut() {
            line.extend_from_slice(bytes);
        }
    }

    pub(super) fn print_separator(&self) {
        if let Ok(mut line) = self.line.try_borrow_mut() {
            line.push(b'\t');
        }
    }

    pub(super) fn end_line(&self) {
        let bytes = self
            .line
            .try_borrow_mut()
            .map(|mut line| std::mem::take(&mut *line))
            .unwrap_or_default();
        let sink = self.sink.try_borrow().ok().and_then(|slot| slot.clone());
        if let Some(sink) = sink {
            sink(ScriptingLogLevel::Info, &bytes);
        }
    }

    pub(super) fn print_warning(&self, message: &[u8]) {
        let sink = self.sink.try_borrow().ok().and_then(|slot| slot.clone());
        if let Some(sink) = sink {
            sink(ScriptingLogLevel::Warn, message);
        }
    }

    pub(super) fn print_error(&self, message: Option<&[u8]>) {
        let sink = self.sink.try_borrow().ok().and_then(|slot| slot.clone());
        if let Some(sink) = sink
            && let Some(bytes) = message
        {
            sink(ScriptingLogLevel::Error, bytes);
        }
    }
}

pub(super) trait LoggingScriptingContextLua {
    fn log_error(&self, error: &Error);
}

impl LoggingScriptingContextLua for LoggingScriptingContext {
    fn log_error(&self, error: &Error) {
        match error {
            // These messages are the values that were on the Lua stack. The
            // Display implementation adds prefixes absent from lua_tostring.
            Error::RuntimeError(message)
            | Error::SyntaxError { message, .. }
            | Error::MemoryError(message) => self.print_error(Some(message.as_bytes())),
            // A callback error prints as its cause does.
            _ => self.print_error(Some(error.to_string().as_bytes())),
        }
    }
}
