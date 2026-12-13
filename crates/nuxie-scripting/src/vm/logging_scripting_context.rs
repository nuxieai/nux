//! Lua error extraction for the one native logging context owned by the VM.

use crate::luau::Error;

pub use nuxie_runtime::source::logging_scripting_context::{ScriptingLogLevel, ScriptingLogSink};

type LocalLogSink = std::rc::Rc<dyn Fn(ScriptingLogLevel, &[u8])>;

#[derive(Clone, Default)]
pub(super) struct LoggingScriptingContext {
    sink: std::rc::Rc<std::cell::RefCell<Option<LocalLogSink>>>,
    line: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
}

impl LoggingScriptingContext {
    pub(super) fn set_sink(&self, sink: LocalLogSink) {
        *self.sink.borrow_mut() = Some(sink);
    }

    pub(super) fn clear_sink(&self) {
        *self.sink.borrow_mut() = None;
    }

    pub(super) fn begin_line(&self) {
        self.line.borrow_mut().clear();
    }

    pub(super) fn append(&self, bytes: &[u8]) {
        self.line.borrow_mut().extend_from_slice(bytes);
    }

    pub(super) fn print_separator(&self) {
        self.line.borrow_mut().push(b'\t');
    }

    pub(super) fn end_line(&self) {
        let bytes = std::mem::take(&mut *self.line.borrow_mut());
        if let Some(sink) = self.sink.borrow().as_ref() {
            sink(ScriptingLogLevel::Info, &bytes);
        }
    }

    pub(super) fn print_warning(&self, message: &[u8]) {
        if let Some(sink) = self.sink.borrow().as_ref() {
            sink(ScriptingLogLevel::Warn, message);
        }
    }

    pub(super) fn print_error(&self, message: Option<&[u8]>) {
        if let Some(sink) = self.sink.borrow().as_ref()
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
