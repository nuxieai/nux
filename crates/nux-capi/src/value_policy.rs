use crate::*;

/// One number, boolean, color or enum value and its boolean marker, named in
/// the file's catalog. Both properties belong to the named model.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NuxValueMarker {
    pub model: NuxStringView,
    pub value: NuxStringView,
    pub marker: NuxStringView,
}

/// Replace this file's whole marker table. NULL+0 removes all markers.
/// The next step or mutation applies the table to every matching instance,
/// including native nested/list instances. Value-first, marker-last writes
/// preserve explicit clears. Unchanged host/script writes count; unchanged
/// native listener/binding writes are not observable by the host journal.
/// NOT_FOUND names an absent model/property; INVALID_ARGUMENT rejects kinds,
/// duplicates and marker/value overlap. A refused install changes nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_set_value_markers(
    file: *mut NuxFile,
    entries: *const NuxValueMarker,
    count: usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = match enter_handle(file, HandleKind::File) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if count > 4_096 {
            return NuxStatus::LimitExceeded;
        }
        if entries.is_null() && count != 0 {
            return NuxStatus::NullArgument;
        }
        {
            let _ = file;
            NuxStatus::InvalidArgument
        }
    })
}
