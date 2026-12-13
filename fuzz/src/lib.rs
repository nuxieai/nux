//! Shared drivers for the negative-input fuzz targets.
//!
//! These functions mirror the exact call sequence that
//! `tools/rust-golden-runner` performs against the translated native owners in
//! `nuxie-runtime` (the non-`scripting` path), but they deliberately swallow
//! every recoverable `Result`/`Option` error. The *only* thing a fuzz target
//! cares about is a panic: the runtime ships inside customer apps under
//! `panic = "abort"`, so a reachable panic is a host-app kill. Any input that
//! the importer *accepts* must be drivable through instantiate -> advance ->
//! draw without panicking.

use nuxie_render_api::{NullFactory, PersistentFactory};

#[cfg(feature = "legacy-runtime")]
mod legacy {
    use nuxie_binary::read_runtime_file;
    use nuxie_render_api::{NullFactory, PersistentFactory};
    use nuxie_runtime::source::math::vec2d::Vec2D;
    use nuxie_runtime::{
        File, RuntimeArtboardInstanceHandle, RuntimeFactoryHandle,
        RuntimeStateMachineInstanceHandle,
    };

    /// A pointer event replayed against the default state machine.
    #[derive(Clone, Copy)]
    pub struct PointerEvent {
        pub kind: PointerKind,
        pub x: f32,
        pub y: f32,
        pub pointer_id: i32,
    }

    #[derive(Clone, Copy)]
    pub enum PointerKind {
        Down,
        Move,
        Up,
        Exit,
    }

    /// Parser-hardening target: just import the bytes. `read_runtime_file` must
    /// never panic on arbitrary input; it either returns a `RuntimeFile` or an
    /// `Err`.
    #[inline]
    pub fn run_import(data: &[u8]) {
        let _ = read_runtime_file(data);
    }

    /// Runtime target: if native import ACCEPTS, instantiate the default artboard,
    /// advance the default scene twice (t=0 and a small dt), and draw through the
    /// null renderer.
    #[inline]
    pub fn run_runtime(data: &[u8]) {
        let _ = drive(data, &[]);
    }

    /// Pointer target: same as `run_runtime`, but also replays a handful of pointer
    /// events (derived from the input tail) against the default state machine
    /// between the two advances.
    #[inline]
    pub fn run_pointer(data: &[u8]) {
        let events = derive_pointer_events(data);
        let _ = drive(data, &events);
    }

    fn drive(data: &[u8], pointer_events: &[PointerEvent]) -> Option<()> {
        // 1. Import. If the importer rejects, there is nothing for the runtime to
        //    assume about, so we are done.
        let mut factory = PersistentFactory::new(NullFactory::new());
        let retained_factory = RuntimeFactoryHandle::from_factory(&mut factory)?;
        let file = File::import(data, retained_factory, None, None, None)?;

        // 2. Select and instantiate the default (first) artboard, mirroring the
        //    native golden runner.
        let artboard = file.with_file(File::artboard_default)?;

        // 3. Bind the artboard's default view-model occurrence before constructing
        //    its default state-machine occurrence, matching the native loader.
        let view_model = file.with_file_mut(|file| {
            file.create_default_view_model_instance_for_artboard(artboard.core_handle())
                .or_else(|| file.create_view_model_instance_for_artboard(artboard.core_handle()))
        });
        artboard.bind_view_model_instance(view_model.clone());
        let state_machine = artboard.default_state_machine();
        if let (Some(state_machine), Some(view_model)) = (&state_machine, view_model) {
            state_machine.with_instance_mut(|machine| machine.bind_view_model_instance(view_model));
        }

        let mut renderer = factory.borrow().make_renderer();

        // 4. Advance twice (t=0.0 then a small dt), replaying pointer events after
        //    the first advance, drawing after each.
        let mut current_seconds = 0.0f32;
        for (step, &target_seconds) in [0.0f32, 0.016f32].iter().enumerate() {
            advance_scene_to(
                &artboard,
                state_machine.as_ref(),
                target_seconds,
                &mut current_seconds,
            );

            if step == 0 {
                for event in pointer_events {
                    apply_pointer_event(event, state_machine.as_ref());
                }
            }

            artboard.draw(&mut renderer);
        }

        Some(())
    }

    fn advance_scene_to(
        artboard: &RuntimeArtboardInstanceHandle,
        state_machine: Option<&RuntimeStateMachineInstanceHandle>,
        target_seconds: f32,
        current_seconds: &mut f32,
    ) {
        let elapsed_seconds = (target_seconds - *current_seconds).max(0.0);
        if let Some(state_machine) = state_machine {
            state_machine.advance_and_apply(elapsed_seconds);
        } else {
            artboard.advance_default(elapsed_seconds);
        }
        *current_seconds = target_seconds;
    }

    fn apply_pointer_event(
        event: &PointerEvent,
        state_machine: Option<&RuntimeStateMachineInstanceHandle>,
    ) {
        let Some(state_machine) = state_machine else {
            return;
        };
        let position = Vec2D::new(event.x, event.y);
        state_machine.with_instance_mut(|state_machine| match event.kind {
            PointerKind::Down => state_machine.pointer_down(position, event.pointer_id),
            PointerKind::Move => state_machine.pointer_move(position, 0.016, event.pointer_id),
            PointerKind::Up => state_machine.pointer_up(position, event.pointer_id),
            PointerKind::Exit => state_machine.pointer_exit(position, event.pointer_id),
        });
    }

    /// Derive up to four pointer events from the tail of the input so that
    /// libFuzzer's mutations steer both the file bytes *and* the pointer stream.
    fn derive_pointer_events(data: &[u8]) -> Vec<PointerEvent> {
        // Use the last few bytes so mutating the .riv body and the pointer stream
        // stay largely independent.
        let tail = if data.len() > 16 {
            &data[data.len() - 16..]
        } else {
            data
        };
        let mut events = Vec::new();
        for chunk in tail.chunks(4) {
            if chunk.len() < 4 {
                break;
            }
            let kind = match chunk[0] & 0b11 {
                0 => PointerKind::Down,
                1 => PointerKind::Move,
                2 => PointerKind::Up,
                _ => PointerKind::Exit,
            };
            // Map bytes to a mix of in-bounds and out-of-bounds coordinates so we
            // exercise hit-testing edges without going fully degenerate.
            let x = f32::from(chunk[1]) * 4.0 - 128.0;
            let y = f32::from(chunk[2]) * 4.0 - 128.0;
            let pointer_id = i32::from(chunk[3] & 0b11);
            events.push(PointerEvent {
                kind,
                x,
                y,
                pointer_id,
            });
        }
        events
    }
} // mod legacy

#[cfg(feature = "legacy-runtime")]
pub use legacy::{run_import, run_pointer, run_runtime};

/// Bytecode validator + safe VM execution target: raw bytes -> validate -> load -> run
/// with strict memory and instruction budgets. Must never panic.
pub fn run_luau_bytecode(data: &[u8]) {
    if nuxie_luau_vm::validate_bytecode(data).is_err() {
        return;
    }
    let limits = nuxie_luau_vm::Limits {
        max_memory_bytes: Some(4 << 20),
        max_calls: 256,
        max_c_calls: 64,
        max_stack_slots: 16_384,
        ..nuxie_luau_vm::Limits::default()
    };
    let Ok(mut vm) = nuxie_luau_vm::Vm::with_limits(limits) else {
        return;
    };
    let mut steps = 0u32;
    vm.set_interrupt(move || {
        steps = steps.saturating_add(1);
        if steps > 10_000 {
            Err(nuxie_luau_vm::HostError::new("fuzz instruction cap"))
        } else {
            Ok(())
        }
    });
    let _ = vm.sandbox();
    if let Ok(func) = vm.load(b"fuzz", data) {
        let _ = func.call::<(), nuxie_luau_vm::MultiValue>(&mut vm, ());
    }
    vm.collect();
}

/// Envelope parser + signature verification target. Must never panic.
pub fn run_luau_envelope_and_verify(data: &[u8]) {
    if let Ok(env) = nuxie_scripting::envelope::SignedContent::parse(data) {
        if let Some(sig) = env.signature {
            let pk = [0x42u8; nuxie_script_signature::PUBLIC_KEY_BYTES];
            let ctx = *b"RiveCode";
            let _ = nuxie_script_signature::verify(sig, env.content, &ctx, &pk);
        }
        let _ = nuxie_luau_vm::validate_bytecode(env.content);
    }
}

/// Hostile `ScriptVm` target: full host bindings + sandbox + strict budgets.
pub fn run_luau_scriptvm_hostile(data: &[u8]) {
    let limits = nuxie_scripting::vm::ScriptExecutionLimits::new()
        .with_max_memory_bytes(8 << 20)
        .with_max_host_memory_bytes(8 << 20)
        .with_max_interrupts_per_callback(20_000);
    let Ok(vm) = nuxie_scripting::vm::ScriptVm::new_with_execution_limits(limits) else {
        return;
    };
    let mut factory = PersistentFactory::new(NullFactory::new());
    if vm.install_render_factory(&mut factory).is_err() || vm.install_rive_globals().is_err() {
        return;
    }
    if let Ok(thread) = vm.load_script_asset_payload("fuzz", data) {
        let _ = vm.execute_module::<nuxie_scripting::Value>("fuzz", thread);
    }
    let _ = vm.lua().gc_collect();
}

/// Luau source compiler -> validator -> safe VM target.
pub fn run_luau_compile(data: &[u8]) {
    if data.len() > 16 * 1024 {
        return;
    }
    if let Ok(bytecode) = nuxie_scripting::luau::compile(data) {
        run_luau_bytecode(&bytecode);
    }
}
