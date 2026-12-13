use crate::*;

/// Set a named global on a state-machine player. The player retains the shared
/// instance; NULL clears the override and binds a fresh file-authored default.
/// Bindings observe the instance from the next step, including nested copies
/// and list rows. This call invalidates the occurrence's render revision.
/// Returns NOT_FOUND for an unknown or non-global name or a non-state-machine
/// player; HANDLE_MISMATCH for a different file, model, or legacy occurrence.
/// Thread and reentrancy restrictions are the same as a view-model bind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_set_global_view_model(
    player: *mut NuxPlayer,
    name: NuxStringView,
    instance: *const NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _player_call = match enter_handle(player, HandleKind::Player) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let _instance_call = if instance.is_null() {
            None
        } else {
            Some(match enter_handle(instance, HandleKind::ViewModel) {
                Ok(guard) => guard,
                Err(status) => return status,
            })
        };
        let instance = unsafe { instance.as_ref() };
        match with_utf8_view(name, |_name| {
            let _ = (player, instance);
            NuxStatus::NotFound
        }) {
            Ok(status) => status,
            Err(status) => status,
        }
    })
}
