//! The facade's own contracts where they differ from a plain pass-through
//! to the safe VM.

use super::{CallbackCause, Error, Function, Lua};

fn destructed_callback(lua: &Lua) -> Function {
    lua.scope(|scope| {
        let callback = scope.create_function(|_, ()| Ok(()))?;
        lua.globals().set("destructed", callback)
    })
    .unwrap();
    lua.globals().get("destructed").unwrap()
}

/// The old binding crate raises the scope-destruction errors as a userdata error
/// object and recovers them at each protected boundary as `CallbackError`. The
/// old binding crate added one layer per boundary; here a relayed callback error
/// keeps its root cause and stays one layer deep (lane E2a), with the same text.
#[test]
fn scope_destruction_errors_stay_structured_across_boundaries() {
    let lua = Lua::new();
    let destructed = destructed_callback(&lua);

    let error = destructed.call::<()>(()).unwrap_err();
    let Error::CallbackError { cause, .. } = &error else {
        panic!("a direct call keeps the cause: {error}");
    };
    assert_eq!(*cause, CallbackCause::CallbackDestructed);
    let direct = error.to_string();

    // A script sees an error object, not text.
    let (ok, kind): (bool, String) = lua
        .load("local ok, e = pcall(destructed); return ok, type(e)")
        .eval()
        .unwrap();
    assert!(!ok);
    assert_eq!(kind, "userdata");

    // A Rust callback that passes the error on adds no layer.
    let relay = lua
        .create_function(|lua, ()| {
            let destructed: Function = lua.globals().get("destructed")?;
            destructed.call::<()>(())
        })
        .unwrap();
    let error = relay.call::<()>(()).unwrap_err();
    let Error::CallbackError { cause, .. } = &error else {
        panic!("the relay keeps the cause: {error}");
    };
    assert_eq!(*cause, CallbackCause::CallbackDestructed);
    assert_eq!(error.to_string(), direct);
}

/// Other callback errors stay text, raised as their `Display` (so a
/// `RuntimeError` gains a second `runtime error: ` prefix, as in the old binding
/// crate); a script's own non-string error object is still `<non-string error>`.
#[test]
fn other_errors_stay_flat() {
    let lua = Lua::new();
    let failing = lua
        .create_function(|_, ()| -> super::Result<()> { Err(Error::runtime("plain")) })
        .unwrap();
    let error = failing.call::<()>(()).unwrap_err();
    assert!(
        matches!(&error, Error::RuntimeError(m) if m == "runtime error: plain"),
        "{error}"
    );

    let table_error = lua.load("error({})").exec().unwrap_err();
    assert!(
        matches!(&table_error, Error::RuntimeError(m) if m == "<non-string error>"),
        "{table_error}"
    );
}

/// A string error that reads like the safe VM's rendering of an error
/// object stays the string it is; only a real object becomes
/// `<non-string error>`.
#[test]
fn error_objects_are_told_from_strings_that_look_like_them() {
    let lua = Lua::new();
    let lookalike = lua
        .load("error('(error object is a table value)', 0)")
        .exec()
        .unwrap_err();
    assert!(
        matches!(&lookalike, Error::RuntimeError(m) if m == "(error object is a table value)"),
        "{lookalike}"
    );
    let boolean = lua.load("error(true)").exec().unwrap_err();
    assert!(
        matches!(&boolean, Error::RuntimeError(m) if m == "<non-string error>"),
        "{boolean}"
    );
}

/// `set_memory_limit(0)` removes the cap, as in the old binding crate; the
/// previous cap comes back as `0` when there was none.
#[test]
fn a_zero_memory_limit_means_no_limit() {
    let lua = Lua::new();
    assert_eq!(lua.set_memory_limit(0).unwrap(), 0);
    let grow = "local t = {} for i = 1, 10000 do t[i] = tostring(i) end";
    lua.load(grow).exec().unwrap();
    let cap = lua.used_memory().saturating_mul(8);
    assert_eq!(lua.set_memory_limit(cap).unwrap(), 0);
    assert_eq!(lua.set_memory_limit(0).unwrap(), cap);
    lua.load(grow).exec().unwrap();
}

/// Handles compare by identity within their VM; strings by content.
#[test]
fn handle_equality_is_per_vm_identity_and_string_content() {
    let (a, b) = (Lua::new(), Lua::new());
    let (ta, tb) = (a.create_table(), b.create_table());
    assert_ne!(ta, tb, "tables of two VMs are never equal");
    assert_eq!(ta, ta.clone());
    assert_ne!(ta, a.create_table());

    let (x, y) = (a.create_string("x"), b.create_string("x"));
    assert_eq!(x, y, "strings compare by content");
    assert_ne!(x, a.create_string("y"));
}

/// A scope that returns an error still revokes its callbacks: one that escaped
/// before the failure is `CallbackDestructed` afterwards.
#[test]
fn scoped_callbacks_are_revoked_when_the_scope_returns_err() {
    let lua = Lua::new();
    let failed = lua.scope(|scope| -> super::Result<()> {
        let callback = scope.create_function(|_, ()| Ok(()))?;
        lua.globals().set("escaped", callback)?;
        Err(Error::runtime(
            "the scope body fails after publishing a callback",
        ))
    });
    assert!(failed.is_err());

    let escaped: Function = lua.globals().get("escaped").unwrap();
    let error = escaped.call::<()>(()).unwrap_err();
    let Error::CallbackError { cause, .. } = &error else {
        panic!("a revoked callback reports why: {error}");
    };
    assert_eq!(*cause, CallbackCause::CallbackDestructed);
}

/// A userdata made in a callback whose payload keeps a handle (as the canvases
/// keep theirs) does not keep its VM alive: the `Lua` a callback receives does
/// not own the VM, as the old binding crate's borrowed `LuaInner` does not.
/// Dropping the owning `Lua` drops the VM and the payload with it.
#[test]
fn handles_made_in_callbacks_do_not_keep_the_vm_alive() {
    use std::cell::Cell;
    use std::rc::Rc;

    struct Holder {
        _kept: super::AnyUserData,
        _table: super::Table,
        dropped: Rc<Cell<bool>>,
    }
    impl Drop for Holder {
        fn drop(&mut self) {
            self.dropped.set(true);
        }
    }
    struct Leaf;

    let dropped = Rc::new(Cell::new(false));
    let lua = Lua::new();
    let flag = Rc::clone(&dropped);
    let make = lua
        .create_function(move |lua, ()| {
            let holder = Holder {
                _kept: lua.create_tagged_userdata(Leaf, 0)?,
                _table: lua.create_table(),
                dropped: Rc::clone(&flag),
            };
            lua.create_tagged_userdata(holder, 0)
        })
        .unwrap();
    lua.globals().set("make", make).unwrap();
    lua.load("held = make()").exec().unwrap();
    assert!(!dropped.get());

    let weak = lua.weak();
    drop(lua);
    assert!(dropped.get(), "the VM and the payload went with the owner");
    assert!(weak.try_upgrade().is_none());
}

/// A handle that outlives its VM reports the VM dropped instead of
/// reaching a VM that is gone; one made through the owning `Lua` keeps the
/// VM, as in the old binding crate.
#[test]
fn a_handle_outliving_its_vm_reports_it() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let lua = Lua::new();
    let owned = lua.create_table();
    let escaped: Rc<RefCell<Option<super::Table>>> = Rc::default();
    let slot = Rc::clone(&escaped);
    let keep = lua
        .create_function(move |lua, ()| {
            *slot.borrow_mut() = Some(lua.create_table());
            Ok(())
        })
        .unwrap();
    keep.call::<()>(()).unwrap();
    drop((lua, keep));

    owned.set("k", 1).unwrap();
    drop(owned);
    let escaped = escaped.borrow_mut().take().unwrap();
    let error = escaped.set("k", 1).unwrap_err();
    assert!(
        matches!(&error, Error::RuntimeError(m) if m == "the Lua VM was dropped"),
        "{error}"
    );
}

/// A VM operation that returns an error puts the VM back, outside a callback
/// and inside one.
#[test]
fn a_failing_vm_operation_puts_the_vm_back() {
    let lua = Lua::new();
    lua.globals().set("kept", 99).unwrap();

    let failed =
        lua.with_vm(|_| -> super::Result<()> { Err(Error::runtime("an operation fails mid-way")) });
    assert!(failed.is_err());
    assert_eq!(lua.globals().get::<i64>("kept").unwrap(), 99);

    let failing = lua
        .create_function(|lua, ()| {
            lua.with_vm(|_| -> super::Result<()> {
                Err(Error::runtime("a callback's operation fails"))
            })
        })
        .unwrap();
    assert!(failing.call::<()>(()).is_err());
    assert_eq!(lua.globals().get::<i64>("kept").unwrap(), 99);
}

#[cfg(panic = "unwind")]
#[test]
fn a_panicking_host_callback_restores_the_original_vm() {
    let lua = Lua::new();
    lua.globals().set("kept", 42_i64).unwrap();
    let panicking = lua
        .create_function(|_, (): ()| -> super::Result<()> { panic!("host callback boom") })
        .unwrap();
    let err = panicking.call::<()>(()).unwrap_err();
    assert!(
        err.to_string().contains("rust panic: host callback boom"),
        "{err}"
    );
    assert_eq!(lua.globals().get::<i64>("kept").unwrap(), 42);
    // The interpreter call stack and reentry counters must be clean for further chunks.
    assert_eq!(lua.load("return kept + 1").eval::<i64>().unwrap(), 43);
}

#[cfg(feature = "compiler")]
#[test]
fn cached_gettableks_and_namecall_respect_max_meta_chain() {
    use super::{compile, vm};

    let limits = vm::Limits {
        max_meta_chain: 1,
        ..vm::Limits::default()
    };
    let mut raw = vm::Vm::lending(limits).unwrap();
    let gettableks_bc = compile(
        b"local proto = { x = 7 }
          local t = setmetatable({}, { __index = proto })
          return t.x",
    )
    .unwrap();
    let gettableks_fn = raw.load(b"gettableks", &gettableks_bc).unwrap();
    let err = gettableks_fn
        .call::<(), vm::Value>(&mut raw, ())
        .unwrap_err();
    assert!(
        err.message().contains("chain too long"),
        "expected __index chain-limit error on GETTABLEKS with max_meta_chain=1, got: {err}"
    );

    let namecall_bc = compile(
        b"local proto = { ping = function(self) return 1 end }
          local t = setmetatable({}, { __index = proto })
          return t:ping()",
    )
    .unwrap();
    let namecall_fn = raw.load(b"namecall", &namecall_bc).unwrap();
    let err = namecall_fn.call::<(), vm::Value>(&mut raw, ()).unwrap_err();
    assert!(
        err.message().contains("chain too long"),
        "expected __index chain-limit error on NAMECALL with max_meta_chain=1, got: {err}"
    );
}

#[cfg(feature = "compiler")]
#[test]
fn zero_max_meta_chain_is_consistent_across_opcode_fast_paths_and_embed_api() {
    use super::{compile, vm};

    let limits = vm::Limits {
        max_meta_chain: 0,
        ..vm::Limits::default()
    };
    let mut raw = vm::Vm::lending(limits).unwrap();
    let t = raw.create_table().unwrap();
    let api_err = t.get::<_, vm::Value>(&mut raw, "missing").unwrap_err();
    assert!(
        api_err.message().contains("chain too long"),
        "expected __index chain-limit error from Table::get with max_meta_chain=0, got: {api_err}"
    );

    for (name, src) in [
        ("gettableks_missing", "local t = {}; return t.missing"),
        (
            "gettable_missing",
            "local t = {}; local k = 'x'; return t[k]",
        ),
        ("gettablen_missing", "local t = {}; return t[1]"),
        (
            "gettable_array_missing",
            "local t = {}; local k = 1; return t[k]",
        ),
        ("settableks", "local t = { x = 1 }; t.x = 2; return t.x"),
        ("settablen", "local t = { 1 }; t[1] = 2; return t[1]"),
        (
            "namecall",
            "local t = { f = function() return 1 end }; return t:f()",
        ),
    ] {
        let bc = compile(src.as_bytes()).unwrap();
        let f = raw.load(name.as_bytes(), &bc).unwrap();
        let err = f.call::<(), vm::Value>(&mut raw, ()).unwrap_err();
        assert!(
            err.message().contains("chain too long"),
            "expected chain-limit error for {name} with max_meta_chain=0, got: {err}"
        );
    }
}

/// A module is told to have raised an error object by the value it died
/// with: a string that reads like the facade's rendering stays the string.
#[test]
fn a_module_error_is_classified_by_its_value() {
    use std::cell::RefCell;

    let lua = Lua::new();
    let run = |source: &str| -> (Error, String) {
        let body = lua.load(source).into_function().unwrap();
        let thread = lua.create_thread(body).unwrap();
        let top = RefCell::new(String::new());
        let error = thread
            .resume_module::<super::Value, ()>(
                "mod",
                || Ok(()),
                |thread| {
                    if let Ok(super::Value::String(s)) = thread.stack_value(-1) {
                        *top.borrow_mut() = s.to_string_lossy();
                    }
                },
            )
            .unwrap_err();
        (error, top.into_inner())
    };

    let (error, top) = run("error('<non-string error>', 0)");
    assert!(
        matches!(&error, Error::RuntimeError(m) if m == "<non-string error>"),
        "{error}"
    );
    assert_eq!(top, "<non-string error>");

    let (error, top) = run("error({})");
    let unknown = "mod:1: unknown error while running module";
    assert!(
        matches!(&error, Error::RuntimeError(m) if m == unknown),
        "{error}"
    );
    assert_eq!(top, unknown);
}

/// An error object a host handled inside `with_vm` does not classify a
/// later string error that reads like its rendering.
#[test]
fn a_handled_error_object_does_not_classify_a_later_string() {
    use super::vm;

    let lua = Lua::new();
    lua.with_vm(|raw| {
        let object = raw.create_table().map_err(Error::from_vm)?;
        let raise = raw
            .create_function("raise", move |_, (): ()| -> Result<(), vm::HostError> {
                Err(vm::HostError::from_value(vm::Value::Table(object.clone())))
            })
            .map_err(Error::from_vm)?;
        assert!(raise.call::<_, ()>(raw, ()).is_err(), "handled here");
        Ok(())
    })
    .unwrap();

    let lookalike = lua
        .load("error('(error object is a table value)', 0)")
        .exec()
        .unwrap_err();
    assert!(
        matches!(&lookalike, Error::RuntimeError(m) if m == "(error object is a table value)"),
        "{lookalike}"
    );
}

/// An ordinary failed resume takes the thread's error off its stack, as
/// the old binding crate's does; only a module error hook sees it there.
#[test]
fn an_ordinary_failed_resume_consumes_the_thread_error() {
    let lua = Lua::new();
    let body = lua.load("error('boom', 0)").into_function().unwrap();
    let thread = lua.create_thread(body).unwrap();
    assert!(thread.resume::<()>(()).is_err());
    assert!(thread.is_error());
    for index in [-1, 1] {
        assert!(matches!(thread.stack_value(index), Ok(super::Value::Nil)));
    }
}

/// `app_data` lives in one shared store visible to facade handles, interrupt
/// callbacks, and direct `HostCtx` callbacks (via `facade_app_data`).
#[test]
fn app_data_is_unified_with_vm_and_reports_busy_vm() {
    let lua = Lua::new();
    assert!(lua.try_app_data_ref::<u32>().unwrap().is_none());
    lua.set_app_data(7_u32);
    assert_eq!(lua.try_app_data_ref::<u32>().unwrap().as_deref(), Some(&7));
    assert!(lua.try_app_data_ref::<u64>().unwrap().is_none());

    // Visible directly from `&vm::Vm` via `facade_app_data`, and untouched by
    // independent raw `vm.set_app_data` entries of the same type.
    let from_vm = lua
        .with_vm(|vm| {
            let val = super::facade_app_data::<u32>(vm);
            vm.set_app_data(99_u32);
            assert_eq!(super::facade_app_data::<u32>(vm), Some(7));
            assert_eq!(lua.try_app_data_ref::<u32>().unwrap().as_deref(), Some(&7));
            Ok(val)
        })
        .unwrap();
    assert_eq!(from_vm, Some(7));

    // Mutable access via `app_data_mut` / `AppDataRefMut` updates the shared
    // store in place, blocks conflicting facade borrows while held (falling
    // back to VM-side app_data so unrelated bindings like `RendererBindings`
    // stay available), and is visible to `facade_app_data` once dropped.
    {
        let mut guard: super::AppDataRefMut<'_, u32> = lua.app_data_mut::<u32>().unwrap();
        *guard += 5;
        assert!(lua.app_data_ref::<u32>().is_none());
        assert!(lua.try_app_data_ref::<u32>().is_err());
        assert!(lua.app_data_mut::<u32>().is_none());
        assert!(lua.try_set_app_data(0_u32).is_err());
        assert_eq!(lua.remove_app_data::<u32>(), None);
        lua.with_vm(|vm| {
            assert_eq!(super::facade_app_data::<u32>(vm), Some(99));
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(lua.app_data_ref::<u32>().as_deref(), Some(&12));
    lua.with_vm(|vm| {
        assert_eq!(super::facade_app_data::<u32>(vm), Some(12));
        Ok(())
    })
    .unwrap();
    lua.set_app_data(7_u32);

    // While an `AppDataRef<T>` is held, replacing or removing `T` refuses
    // before mutating the store even if `vm.set_app_data` also wrote `T`.
    let held = lua.app_data_ref::<u32>().unwrap();
    assert!(lua.try_set_app_data(123_u32).is_err());
    assert_eq!(lua.remove_app_data::<u32>(), None);
    assert_eq!(*held, 7);
    assert_eq!(lua.try_app_data_ref::<u32>().unwrap().as_deref(), Some(&7));
    drop(held);
    assert_eq!(lua.try_set_app_data(123_u32).unwrap(), Some(7));
    assert_eq!(lua.remove_app_data::<u32>(), Some(123));
    assert!(lua.try_app_data_ref::<u32>().unwrap().is_none());

    // Dropping a rejected replacement happens after `with_vm` returns the VM
    // to its slot, so a destructor that touches `Lua` succeeds.
    struct DropTouchesLua {
        lua: Lua,
        saw_vm_available: std::rc::Rc<std::cell::Cell<bool>>,
    }
    impl Drop for DropTouchesLua {
        fn drop(&mut self) {
            if self.lua.with_vm(|_| Ok(())).is_ok() {
                self.saw_vm_available.set(true);
            }
        }
    }
    let first_flag = std::rc::Rc::new(std::cell::Cell::new(false));
    lua.set_app_data(DropTouchesLua {
        lua: lua.clone(),
        saw_vm_available: first_flag,
    });
    let held_drop = lua.app_data_ref::<DropTouchesLua>().unwrap();
    let rejected_flag = std::rc::Rc::new(std::cell::Cell::new(false));
    let rejected = lua.try_set_app_data(DropTouchesLua {
        lua: lua.clone(),
        saw_vm_available: rejected_flag.clone(),
    });
    assert!(rejected.is_err());
    assert!(
        rejected_flag.get(),
        "rejected app_data replacement must drop after returning VM to slot"
    );
    drop(held_drop);
    let _ = lua.remove_app_data::<DropTouchesLua>();
}

/// A string's length is read in place: the same as its bytes, NULs included.
#[test]
fn string_length_matches_its_bytes() {
    let lua = Lua::new();
    for bytes in [&b""[..], b"abc", b"a\0b", &[0xff; 70_000]] {
        let string = lua.create_string(bytes);
        assert_eq!(string.len(), bytes.len());
        assert_eq!(string.len(), string.as_bytes().len());
        assert_eq!(string.is_empty(), bytes.is_empty());
    }
}

#[test]
fn public_facade_helpers_variadic_and_external_result_work() {
    use super::{DebugWhat, ExternalResult, LightUserData, Variadic};

    let lua = Lua::new();
    let sum = lua
        .create_function(|_, args: Variadic<i64>| Ok(args.iter().sum::<i64>()))
        .unwrap();
    let fail = lua
        .create_function(|_, (): ()| -> super::Result<()> {
            Err(std::io::Error::other("io boom")).into_lua_err()
        })
        .unwrap();
    let inspect = lua
        .create_function(|lua, (): ()| Ok(lua.inspect_stack(0).map(|d| d.what() == DebugWhat::C)))
        .unwrap();
    lua.globals().set("sum", sum).unwrap();
    lua.globals().set("fail", fail).unwrap();
    lua.globals().set("inspect", inspect).unwrap();
    let total: i64 = lua.load("return sum(1, 2, 3, 4)").eval().unwrap();
    assert_eq!(total, 10);
    let err = lua.load("fail()").exec().unwrap_err();
    assert!(err.to_string().contains("io boom"), "{err}");
    let is_c: Option<bool> = lua.load("return inspect()").eval().unwrap();
    assert_eq!(is_c, Some(true));
    let _ = LightUserData(std::ptr::null_mut());
}

#[test]
fn interrupt_callbacks_can_read_installed_app_data() {
    use super::VmState;
    use std::cell::Cell;
    use std::rc::Rc;

    let lua = Lua::new();
    lua.set_app_data(42u64);

    let observed_set = Rc::new(Cell::new(None::<Option<u64>>));
    let observed_set_cb = Rc::clone(&observed_set);
    lua.set_interrupt(move |lua| {
        if observed_set_cb.get().is_none() {
            observed_set_cb.set(Some(lua.app_data_ref::<u64>().map(|v| *v)));
        }
        Ok(VmState::Continue)
    });
    lua.load("local s = 0; for i = 1, 200 do s += i end")
        .exec()
        .unwrap();
    assert_eq!(observed_set.get(), Some(Some(42)));
    lua.remove_interrupt();

    let observed_scoped = Rc::new(Cell::new(None::<Option<u64>>));
    let observed_scoped_cb = Rc::clone(&observed_scoped);
    {
        let _guard = lua.scoped_interrupt(move |lua| {
            if observed_scoped_cb.get().is_none() {
                observed_scoped_cb.set(Some(lua.try_app_data_ref::<u64>()?.map(|v| *v)));
            }
            Ok(VmState::Continue)
        });
        lua.load("local s = 0; for i = 1, 200 do s += i end")
            .exec()
            .unwrap();
    }
    assert_eq!(observed_scoped.get(), Some(Some(42)));

    assert_eq!(lua.remove_app_data::<u64>(), Some(42));
    let observed_after_remove = Rc::new(Cell::new(None::<Option<u64>>));
    let observed_after_remove_cb = Rc::clone(&observed_after_remove);
    {
        let _guard = lua.scoped_interrupt(move |lua| {
            if observed_after_remove_cb.get().is_none() {
                observed_after_remove_cb.set(Some(lua.app_data_ref::<u64>().map(|v| *v)));
            }
            Ok(VmState::Continue)
        });
        lua.load("local s = 0; for i = 1, 200 do s += i end")
            .exec()
            .unwrap();
    }
    assert_eq!(observed_after_remove.get(), Some(None));
}

#[test]
fn reserve_userdata_tag_allocates_disjoint_host_tags_below_builtins() {
    use super::{FIRST_BUILTIN_USERDATA_TAG, FIRST_RESERVED_HOST_USERDATA_TAG};
    use std::collections::HashSet;

    let lua = Lua::new();
    // Claim several tags manually — in the manual low range (1) and inside the
    // automatic range via metatable (32, 63), direct fields (33), and a bare
    // tagged userdata with neither metatable nor direct fields (34).
    let manual_in_auto = [
        FIRST_RESERVED_HOST_USERDATA_TAG,
        FIRST_RESERVED_HOST_USERDATA_TAG + 1,
        FIRST_RESERVED_HOST_USERDATA_TAG + 2,
        FIRST_BUILTIN_USERDATA_TAG - 1,
    ];
    let _bare_tagged = lua
        .with_vm(|vm| {
            let mt = vm.create_table()?;
            vm.set_tag_metatable(1, Some(&mt))?;
            vm.set_tag_metatable(manual_in_auto[0], Some(&mt))?;
            vm.register_direct_fields::<u32>(manual_in_auto[1], &[("x", |v| f64::from(*v))])?;
            let bare = vm.create_userdata_tagged(7_u32, manual_in_auto[2])?;
            vm.set_tag_metatable(manual_in_auto[3], Some(&mt))?;
            Ok(bare)
        })
        .unwrap();

    let mut seen = HashSet::new();
    let total_auto = usize::from(FIRST_BUILTIN_USERDATA_TAG - FIRST_RESERVED_HOST_USERDATA_TAG);
    let expected_count = total_auto - manual_in_auto.len();
    for _ in 0..expected_count {
        let tag = lua.reserve_userdata_tag().unwrap();
        assert!(
            tag >= FIRST_RESERVED_HOST_USERDATA_TAG && tag < FIRST_BUILTIN_USERDATA_TAG,
            "reserved tag {tag} out of automatic range"
        );
        assert!(
            !manual_in_auto.contains(&tag),
            "reserved tag {tag} collided with manually claimed tag"
        );
        assert!(seen.insert(tag), "duplicate reserved tag {tag}");
    }
    assert_eq!(seen.len(), expected_count);
    assert!(
        lua.reserve_userdata_tag().is_err(),
        "exhausting host userdata tags must return an error"
    );
}
