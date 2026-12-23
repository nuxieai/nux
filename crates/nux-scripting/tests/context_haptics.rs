#![cfg(feature = "luau-host")]

mod support;

use nux_render_api::{PersistentFactory, RecordingFactory};
use nux_scripting::{
    NoopScriptHost, ScriptHapticPulse, ScriptHapticRequest, ScriptInstance, ScriptMethod,
};
use nux_scripting::vm::ScriptVm;
use support::compile_source;

fn instantiate(source: &str) -> Box<dyn ScriptInstance> {
    let bytecode = compile_source(source).expect("compile Luau");
    let mut payload = Vec::with_capacity(bytecode.len() + 1);
    payload.push(0);
    payload.extend_from_slice(&bytecode);
    let vm = ScriptVm::new();
    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let program = vm
        .register_protocol_script_with_factory("context-haptics-test", &payload, &mut factory)
        .expect("register script");
    vm.instantiate_registered_script_with_factory(&program, &mut NoopScriptHost, &mut factory)
        .expect("instantiate script")
}

#[test]
fn context_haptic_all_overloads_namecall_and_index_and_coalescing() {
    let mut inst = instantiate(
        r#"
        return function(context)
            local ctx = context
            return {
                step = 0,
                init = function(self, c)
                    ctx = c
                    -- Unknown preset & non-positive/non-finite intensities are silent no-ops:
                    c:haptic("unknown_preset", 0.5)
                    c:haptic("light", 0)
                    c:haptic("light", -0.2)
                    c:haptic("light", 0/0)
                    c:haptic("light", math.huge)
                    c:haptic({})
                    -- Valid preset via __namecall, intensity clamped > 1.0 -> 1.0:
                    c:haptic("heavy", 2.5)
                    return true
                end,
                advance = function(self, dt)
                    self.step = self.step + 1
                    if self.step == 1 then
                        -- Single pulse via __index dot call:
                        local h = ctx.haptic
                        h(ctx, { at = -5, duration = 0.25 })
                    elseif self.step == 2 then
                        -- Multi-pulse array with dropped silent/non-finite entries and clamping:
                        ctx:haptic({
                            { at = 50000, duration = 1e12, intensity = 5.0 },
                            { at = 10, duration = 0, intensity = 1.0 },
                            { at = 10, duration = 20, intensity = 0 },
                            { at = 10, duration = 0/0, intensity = 0.5 },
                            { at = 25, duration = 30 },
                        })
                    elseif self.step == 3 then
                        -- Coalescing: play then stop -> [Stop]; stop then play -> [Stop, Preset]
                        ctx:haptic("light")
                        ctx:stopHaptics()
                        local stop = ctx.stopHaptics
                        stop(ctx)
                        ctx:haptic("selection", 0.4)
                    elseif self.step == 4 then
                        -- Reentrancy via __index metamethod calling stopHaptics on same Context:
                        local proxy = setmetatable({}, {
                            __index = function(_t, k)
                                if k == "duration" then
                                    ctx:stopHaptics()
                                    return 42
                                elseif k == "at" then
                                    return 12
                                elseif k == "intensity" then
                                    return 0.75
                                end
                                return nil
                            end
                        })
                        ctx:haptic(proxy)
                    end
                    return true
                end,
            }
        end
        "#,
    );

    let mut host = NoopScriptHost;
    assert!(inst.call_init(&mut host).expect("init"));
    assert_eq!(
        inst.drain_haptic_requests(),
        vec![ScriptHapticRequest::Preset {
            preset: "heavy",
            intensity: 1.0,
        }]
    );

    // Step 1: single pulse via __index (`at = -5 -> 0`, `duration = 0.25 -> 1`, default `intensity = 0.5`).
    assert!(inst.call_advance_truthy(0.016, &mut host).expect("step 1"));
    assert_eq!(
        inst.drain_haptic_requests(),
        vec![ScriptHapticRequest::Pulses(vec![ScriptHapticPulse {
            at_ms: 0.0,
            duration_ms: 1,
            intensity: 0.5,
        }])]
    );

    // Step 2: multi-pulse clamping & silent drops.
    assert!(inst.call_advance_truthy(0.016, &mut host).expect("step 2"));
    assert_eq!(
        inst.drain_haptic_requests(),
        vec![ScriptHapticRequest::Pulses(vec![
            ScriptHapticPulse {
                at_ms: 30_000.0,
                duration_ms: 10_000,
                intensity: 1.0,
            },
            ScriptHapticPulse {
                at_ms: 25.0,
                duration_ms: 30,
                intensity: 0.5,
            },
        ])]
    );

    // Step 3: O(1) coalescing preserves leading Stop before trailing Preset.
    assert!(inst.call_advance_truthy(0.016, &mut host).expect("step 3"));
    assert_eq!(
        inst.drain_haptic_requests(),
        vec![
            ScriptHapticRequest::Stop,
            ScriptHapticRequest::Preset {
                preset: "selection",
                intensity: 0.4,
            }
        ]
    );

    // Step 4: reentrant __index metamethod calling stopHaptics during haptic(proxy).
    assert!(inst.call_advance_truthy(0.016, &mut host).expect("step 4"));
    assert_eq!(
        inst.drain_haptic_requests(),
        vec![
            ScriptHapticRequest::Stop,
            ScriptHapticRequest::Pulses(vec![ScriptHapticPulse {
                at_ms: 12.0,
                duration_ms: 42,
                intensity: 0.75,
            }])
        ]
    );
}

#[test]
fn context_haptic_rejects_invalid_arguments_and_over_64_pulses() {
    let mut inst = instantiate(
        r#"
        return function(context)
            local ctx = context
            return {
                init = function(self, c)
                    ctx = c
                    -- Non-number arg2 errors:
                    assert(not pcall(function() c:haptic("light", "bad") end))
                    -- Non-string / non-table arg1 errors:
                    assert(not pcall(function() c:haptic(123) end))
                    assert(not pcall(function() c:haptic() end))
                    -- Non-table element in array errors:
                    assert(not pcall(function() c:haptic({ { duration = 20 }, "bad" }) end))
                    -- Missing duration in non-empty pulse table errors:
                    assert(not pcall(function() c:haptic({ at = 10 }) end))
                    -- Non-number field errors:
                    assert(not pcall(function() c:haptic({ duration = "20" }) end))
                    -- 64 pulses succeed:
                    local ok64 = {}
                    for i = 1, 64 do
                        ok64[i] = { at = i * 5, duration = 2 }
                    end
                    c:haptic(ok64)
                    -- 65 pulses error:
                    local bad65 = {}
                    for i = 1, 65 do
                        bad65[i] = { at = i * 5, duration = 2 }
                    end
                    assert(not pcall(function() c:haptic(bad65) end))
                    return true
                end,
                advance = function(self, _dt)
                    return false
                end,
            }
        end
        "#,
    );

    let mut host = NoopScriptHost;
    assert!(inst.call_init(&mut host).expect("init assertions pass"));
    let reqs = inst.drain_haptic_requests();
    assert_eq!(reqs.len(), 1);
    match &reqs[0] {
        ScriptHapticRequest::Pulses(p) => assert_eq!(p.len(), 64),
        other => panic!("expected 64-pulse batch, got {other:?}"),
    }
    assert!(
        !inst
            .call_method(ScriptMethod::Advance, &[], &mut host)
            .map(|_| false)
            .unwrap()
    );
}
