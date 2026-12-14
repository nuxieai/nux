use nux_render_api::{PersistentFactory, RecordingFactory};
use nux_runtime::{NoopScriptHost, ScriptInterpolatorMethod, ScriptOptionalNumberResult};
use nux_scripting::vm::ScriptVm;

#[cfg(panic = "unwind")]
fn compile_protocol(source: &str) -> Vec<u8> {
    nux_luau_common::set_all_flags(true);
    let bytecode = nux_luau_compiler::compile_source(
        source,
        &nux_luau_compiler::SafeCompileOptions::default(),
    )
    .unwrap_or_else(|error| panic!("pinned Luau compiler failed: {error}"));
    let mut payload = vec![0];
    payload.extend(bytecode);
    payload
}

#[cfg(not(panic = "unwind"))]
fn compile_protocol(source: &str) -> Vec<u8> {
    use nux_luau_compiler::functions::compile::compile_bytes;
    use nux_luau_compiler::records::compile_options::CompileOptions;
    use nux_luau_compiler::{BytecodeEncoder, ParseOptions};

    struct NoopEncoder;
    impl BytecodeEncoder for NoopEncoder {
        fn encode(&mut self, _data: &mut [u32]) {}
    }

    nux_luau_common::set_all_flags(true);
    let mut encoder = NoopEncoder;
    let bytecode = compile_bytes(
        source.as_bytes(),
        &CompileOptions::default(),
        &ParseOptions::default(),
        &mut encoder as *mut dyn BytecodeEncoder,
    );
    match bytecode.split_first() {
        Some((0, message)) => panic!(
            "pinned Luau compiler failed: {}",
            String::from_utf8_lossy(message)
        ),
        Some(_) => {}
        None => panic!("pinned Luau compiler returned no bytecode"),
    }
    let mut payload = vec![0];
    payload.extend(bytecode);
    payload
}

#[test]
fn registered_lua_protocol_drives_both_interpolator_callbacks() {
    let vm = ScriptVm::new();
    vm.install_rive_globals().expect("Rive globals install");
    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let program = vm
        .register_protocol_script_with_factory(
            "scripted-interpolator",
            &compile_protocol(
                r#"
                return function(_context)
                    return {
                        transform = function(_self, factor)
                            return " 0.25 "
                        end,
                        transformValue = function(_self, from, to, factor)
                            return from + (to - from) * factor * factor
                        end,
                    }
                end
            "#,
            ),
            &mut factory,
        )
        .expect("protocol registers");
    let mut instance = vm
        .instantiate_registered_script_with_context(&program, None, Vec::new())
        .expect("protocol instantiates");
    let mut host = NoopScriptHost;

    assert_eq!(
        instance
            .call_interpolator(ScriptInterpolatorMethod::Transform, &[0.5], &mut host,)
            .expect("transform callback succeeds"),
        ScriptOptionalNumberResult::Returned(0.25)
    );
    assert_eq!(
        instance
            .call_interpolator(
                ScriptInterpolatorMethod::TransformValue,
                &[10.0, 30.0, 0.5],
                &mut host,
            )
            .expect("transformValue callback succeeds"),
        ScriptOptionalNumberResult::Returned(15.0)
    );
}
