//! Transient document-input provenance observed while lowering scene values.
//!
//! The paths identify durable document values without depending on the editor's
//! address type. They are mount-time metadata only: [`crate::SceneView`] skips
//! them during serde so compiler payloads and published records stay unchanged.

use std::cell::RefCell;
use std::collections::BTreeSet;

/// One address-neutral input needed to re-resolve a lowered scene value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DocumentInput {
    /// Exact authored row input, used by retained literal color edges.
    Node { node_id: String, path: Vec<String> },
    /// A path from the durable project envelope, not from
    /// [`crate::document_lowering::DocumentSource::project_data`].
    Project { path: Vec<String> },
    /// A path inside the keyed design-system entry.
    DesignSystem {
        design_system_id: String,
        path: Vec<String>,
    },
    /// A path inside the keyed per-screen design-system binding.
    ScreenDesignSystem {
        screen_id: String,
        path: Vec<String>,
    },
}

thread_local! {
    static CSS_VARIABLE_TRACES: RefCell<Vec<BTreeSet<String>>> = const {
        RefCell::new(Vec::new())
    };
}

struct TraceScope {
    active: bool,
}

impl TraceScope {
    fn begin() -> Self {
        CSS_VARIABLE_TRACES.with(|traces| traces.borrow_mut().push(BTreeSet::new()));
        Self { active: true }
    }

    fn finish(mut self, propagate: bool) -> BTreeSet<String> {
        self.active = false;
        pop_trace(propagate)
    }
}

impl Drop for TraceScope {
    fn drop(&mut self) {
        if self.active {
            let _ = pop_trace(false);
        }
    }
}

fn pop_trace(propagate: bool) -> BTreeSet<String> {
    CSS_VARIABLE_TRACES.with(|traces| {
        let mut traces = traces.borrow_mut();
        let completed = traces.pop().unwrap_or_default();
        if propagate {
            if let Some(parent) = traces.last_mut() {
                parent.extend(completed.iter().cloned());
            }
        }
        completed
    })
}

pub(crate) fn trace_css_variable_inputs<T>(lower: impl FnOnce() -> T) -> (T, BTreeSet<String>) {
    let scope = TraceScope::begin();
    let lowered = lower();
    (lowered, scope.finish(true))
}

/// Trace one field independently of an enclosing lowering trace.
///
/// This lets a retained value edge own exactly the dependencies of that field
/// while the enclosing trace continues collecting every other structural
/// dependency consumed by the same mount rule.
pub(crate) fn trace_css_variable_inputs_isolated<T>(
    lower: impl FnOnce() -> T,
) -> (T, BTreeSet<String>) {
    let scope = TraceScope::begin();
    let lowered = lower();
    (lowered, scope.finish(false))
}

pub(crate) fn css_variable_trace_active() -> bool {
    CSS_VARIABLE_TRACES.with(|traces| !traces.borrow().is_empty())
}

pub(crate) fn record_css_variable_input(variable: &str) {
    CSS_VARIABLE_TRACES.with(|traces| {
        if let Some(trace) = traces.borrow_mut().last_mut() {
            trace.insert(variable.to_string());
        }
    });
}
