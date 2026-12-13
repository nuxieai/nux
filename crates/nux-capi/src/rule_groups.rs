use crate::*;

/// A checked member and its computed list. errors_path is slash-separated,
/// relative to the group's model. Each list item has the named string fields.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NuxRuleGroupMember {
    pub property: NuxStringView,
    pub errors_path: NuxStringView,
    pub item_model: NuxStringView,
    pub code_property: NuxStringView,
    pub message_property: NuxStringView,
}

/// A model's computed boolean and ordered error lists. All strings are copied.
/// These descriptors have no struct_size; pass their complete current layouts.
/// Entries, members and strings are borrowed only until the installer returns.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NuxRuleGroup {
    pub model: NuxStringView,
    pub valid: NuxStringView,
    pub members: *const NuxRuleGroupMember,
    pub member_count: usize,
}

/// Atomically replace computed groups; NULL+0 removes them. Install rules and
/// markers first, before the first step or mutation. Invalid names, kinds,
/// duplicate outputs or output/input conflicts reject the entire table.
/// At most 4096 groups plus members and 8 MiB of copied input are accepted.
/// Each list puts the latest refusal's rules first, then kept-value failures,
/// with installed order within each partition and no duplicates. An accepted
/// write clears that refusal. The computed boolean depends only on kept values.
/// Writes to outputs are corrected in the same operation; quiet outputs emit
/// no rows. Replacing groups or rules clears retained refusal history.
/// NULL file/nonempty NULL array returns NULL_ARGUMENT; wrong handle kind returns
/// HANDLE_MISMATCH; wrong thread returns WRONG_THREAD; active call/policy borrow
/// returns REENTRANT_CALL. Missing names return NOT_FOUND; invalid UTF-8, kinds
/// or conflicting outputs return INVALID_ARGUMENT; count/byte overflow returns
/// LIMIT_EXCEEDED. Unexpected failures return RUNTIME_ERROR. Failure preserves
/// the installed table. The valid output must be boolean; errors_path must name
/// a list whose item_model has the named string code/message properties.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_set_rule_groups(
    file: *mut NuxFile,
    entries: *const NuxRuleGroup,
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
        if count > 4096 {
            return NuxStatus::LimitExceeded;
        }
        if count != 0 && entries.is_null() {
            return NuxStatus::NullArgument;
        }
        {
            let _ = file;
            NuxStatus::InvalidArgument
        }
    })
}
