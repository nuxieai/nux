//! Source: `Common/src/TimeTrace.cpp:142-251` (hand-ported)
//! Appends the buffered events for one thread to the Chrome-trace `trace.json`
//! file, byte-for-byte matching the C++ formatter (Enter/Leave/ArgName/ArgValue).
use crate::enums::event_type::EventType;
use crate::functions::format_append::formatAppend;
use crate::macros::luau_assert::LUAU_ASSERT;
use crate::records::event::Event;
use crate::records::global_context::GlobalContext;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, CStr};
use std::io::Write;

/// Reads the NUL-terminated string at byte offset `pos` in the data buffer.
fn data_str(data: &[c_char], pos: u32) -> String {
    let Some(tail) = data.get(pos as usize..) else {
        return String::new();
    };
    let mut bytes = Vec::new();
    for &c in tail {
        if c == 0 {
            break;
        }
        bytes.push(c as u8);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn flush_events(context: &GlobalContext, thread_id: u32, events: &[Event], data: &[c_char]) {
    // std::scoped_lock lock(context.mutex);
    let mut state = context
        .state
        .lock()
        .expect("TimeTrace GlobalContext mutex poisoned");

    // if (!context.traceFile) { context.traceFile = fopen("trace.json", "w"); ... fprintf(..., "[\n"); }
    if state.trace_file.is_none() {
        match std::fs::File::create("trace.json") {
            Ok(mut file) => {
                let _ = file.write_all(b"[\n");
                state.trace_file = Some(file);
            }
            Err(_) => return,
        }
    }

    let mut temp = String::new();
    const TEMP_RESERVE: usize = 64 * 1024;
    temp.reserve(TEMP_RESERVE);

    // Formatting state
    let mut unfinished_enter = false;
    let mut unfinished_args = false;

    for ev in events {
        match ev.r#type {
            EventType::Enter => {
                if unfinished_args {
                    formatAppend(&mut temp, format_args!("}}"));
                    unfinished_args = false;
                }
                if unfinished_enter {
                    formatAppend(&mut temp, format_args!("}},\n"));
                    unfinished_enter = false;
                }

                if let Some(&token) = state.tokens.get(ev.token as usize) {
                    let name = unsafe { CStr::from_ptr(token.name) }.to_string_lossy();
                    let category = unsafe { CStr::from_ptr(token.category) }.to_string_lossy();
                    let microsec = ev.data.microsec();

                    formatAppend(
                        &mut temp,
                        format_args!(
                            r#"{{"name": "{}", "cat": "{}", "ph": "B", "ts": {}, "pid": 0, "tid": {}"#,
                            name, category, microsec, thread_id
                        ),
                    );
                    unfinished_enter = true;
                }
            }
            EventType::Leave => {
                if unfinished_args {
                    formatAppend(&mut temp, format_args!("}}"));
                    unfinished_args = false;
                }
                if unfinished_enter {
                    formatAppend(&mut temp, format_args!("}},\n"));
                    unfinished_enter = false;
                }

                let microsec = ev.data.microsec();
                formatAppend(
                    &mut temp,
                    format_args!(
                        "{{\"ph\": \"E\", \"ts\": {}, \"pid\": 0, \"tid\": {}}},\n",
                        microsec, thread_id
                    ),
                );
            }
            EventType::ArgName => {
                LUAU_ASSERT!(unfinished_enter);

                let pos = ev.data.data_pos();
                let arg = data_str(data, pos);
                if !unfinished_args {
                    formatAppend(&mut temp, format_args!(r#", "args": {{ "{}": "#, arg));
                    unfinished_args = true;
                } else {
                    formatAppend(&mut temp, format_args!(r#", "{}": "#, arg));
                }
            }
            EventType::ArgValue => {
                LUAU_ASSERT!(unfinished_args);
                let pos = ev.data.data_pos();
                let value = data_str(data, pos);
                formatAppend(&mut temp, format_args!(r#""{}""#, value));
            }
        }

        // Don't want to hit the string capacity and reallocate
        if temp.len() > TEMP_RESERVE.saturating_sub(1024) {
            if let Some(file) = state.trace_file.as_mut() {
                let _ = file.write_all(temp.as_bytes());
            }
            temp.clear();
        }
    }

    if unfinished_args {
        formatAppend(&mut temp, format_args!("}}"));
    }
    if unfinished_enter {
        formatAppend(&mut temp, format_args!("}},\n"));
    }

    if let Some(file) = state.trace_file.as_mut() {
        let _ = file.write_all(temp.as_bytes());
        let _ = file.flush();
    }
}
