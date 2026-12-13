//! Rive's Luau `Vector` helpers, mirroring `math/lua_vec2d.cpp`, installed
//! directly on `nuxie_luau_vm`'s `HostCtx` without going through the facade
//! callback trampoline.

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{Error, Function, Lua, Result, Table, Value, Vector as LuaVector};

use super::embedded_chunk::EmbeddedChunk;

const VECTOR_METHODS_KEY: &str = "nuxie.vector.methods";

/// `Vector` functions reachable with instance syntax (`value:length()`).
const VECTOR_INSTANCE_METHODS: [&str; 9] = [
    "length",
    "lengthSquared",
    "normalized",
    "distance",
    "distanceSquared",
    "dot",
    "lerp",
    "writeToBuffer",
    "writeVec4",
];

type HostFn = fn(&mut HostCtx<'_>) -> std::result::Result<usize, HostError>;

// Coarsely translated from nuxie-runtime/src/lua/math/lua_vec2d.cpp. The C++
// API is a static-method table; __call retains the constructor shape exposed
// by the initial Rust scripting seam.
pub(super) fn install_vector_global(lua: &Lua) -> Result<()> {
    const VECTOR_MT_TMP_KEY: &str = "nuxie.vector.mt.tmp";
    const VECTOR_FB_TMP_KEY: &str = "nuxie.vector.fb.tmp";

    lua.with_vm(|vm| {
        let mut install = || -> std::result::Result<(), vm::Error> {
            let vector = vm.create_table()?;
            for (name, function) in [
                ("distance", vec_distance as HostFn),
                ("distanceSquared", vec_distance_squared),
                ("dot", vec_dot),
                ("cross", vec_cross),
                ("cross3", vec_cross3),
                ("scaleAndAdd", vec_scale_and_add),
                ("scaleAndSub", vec_scale_and_sub),
                ("lerp", vec_lerp),
                ("xy", vec_xy),
                ("xyz", vec_xyz),
                ("origin", vec_origin),
                ("length", vec_length),
                ("lengthSquared", vec_length_squared),
                ("normalized", vec_normalized),
                ("writeToBuffer", vec_write_to_buffer),
                ("writeVec4", vec_write_vec4),
            ] {
                let f = vm.create_host_function(name, function)?;
                vector.set(vm, name, f)?;
            }

            let metatable = vm.create_table()?;
            let call = vm.create_host_function("__call", vec_call)?;
            metatable.set(vm, "__call", call)?;

            let fallback = vm.create_host_function("__index", vec_index_fallback)?;

            // Register in VM registry for `vec_index_fallback` lookup and to bridge
            // cleanly to `install_vm_constructors` / `methods_first_index`.
            vm.set_named_registry_value(VECTOR_METHODS_KEY, &vector)?;
            vm.set_named_registry_value(VECTOR_MT_TMP_KEY, &metatable)?;
            vm.set_named_registry_value(VECTOR_FB_TMP_KEY, &fallback)?;
            Ok(())
        };
        install().map_err(Error::from)
    })?;

    let vector_tbl: Table = lua.named_registry_value(VECTOR_METHODS_KEY)?;
    let metatable_tbl: Table = lua.named_registry_value(VECTOR_MT_TMP_KEY)?;
    let fallback_fn: Function = lua.named_registry_value(VECTOR_FB_TMP_KEY)?;
    let _ = lua.unset_named_registry_value(VECTOR_MT_TMP_KEY);
    let _ = lua.unset_named_registry_value(VECTOR_FB_TMP_KEY);

    install_vm_constructors(lua, &vector_tbl, &metatable_tbl)?;
    vector_tbl.set_metatable(Some(metatable_tbl))?;

    let value_metatable = lua.create_table();
    let instance_methods = lua.create_table();
    for name in VECTOR_INSTANCE_METHODS {
        instance_methods.raw_set(name, vector_tbl.get::<Value>(name)?)?;
    }
    instance_methods.set_readonly(true);
    value_metatable.set(
        "__index",
        super::host_dispatch::methods_first_index(lua, &instance_methods, fallback_fn)?,
    )?;
    value_metatable.set_readonly(true);
    lua.set_type_metatable::<LuaVector>(Some(value_metatable))?;

    vector_tbl.set_readonly(true);
    lua.globals().set("Vector", vector_tbl)
}

#[inline]
fn dot3(lhs: [f32; 3], rhs: [f32; 3]) -> f32 {
    let xy = lhs[0].mul_add(rhs[0], lhs[1] * rhs[1]);
    lhs[2].mul_add(rhs[2], xy)
}

#[inline]
fn vector_lerp_component(a: f32, b: f32, factor: f32) -> f32 {
    if factor == 1.0 {
        b
    } else {
        (b - a).mul_add(factor, a)
    }
}

fn parse_lua_string_f64(
    ctx: &mut HostCtx<'_>,
    s: &vm::LuaString,
) -> std::result::Result<Option<f64>, HostError> {
    let bytes = s.as_bytes(ctx)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim().parse::<f64>().ok())
}

fn opt_f32_arg(ctx: &mut HostCtx<'_>, n: usize) -> std::result::Result<f32, HostError> {
    if n > ctx.top() {
        return Ok(0.0);
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    match val {
        vm::Value::Nil => Ok(0.0),
        vm::Value::Number(num) => {
            let num = if num == 0.0 { 0.0 } else { num };
            Ok(num as f32)
        }
        vm::Value::Integer(i) => Ok(i as f32),
        vm::Value::String(ref s) => {
            let Some(num) = parse_lua_string_f64(ctx, s)? else {
                return Err(HostError::raw("error converting Lua string to f32"));
            };
            Ok(num as f32)
        }
        other => Err(HostError::raw(format!(
            "error converting Lua {} to f32",
            other.type_name()
        ))),
    }
}

fn vec_distance(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let lhs = ctx.check_vector(1)?;
    let rhs = ctx.check_vector(2)?;
    let delta = [rhs[0] - lhs[0], rhs[1] - lhs[1], rhs[2] - lhs[2]];
    ctx.push(f64::from(dot3(delta, delta).sqrt()))?;
    Ok(1)
}

fn vec_distance_squared(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let lhs = ctx.check_vector(1)?;
    let rhs = ctx.check_vector(2)?;
    let delta = [rhs[0] - lhs[0], rhs[1] - lhs[1], rhs[2] - lhs[2]];
    ctx.push(f64::from(dot3(delta, delta)))?;
    Ok(1)
}

fn vec_dot(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let lhs = ctx.check_vector(1)?;
    let rhs = ctx.check_vector(2)?;
    ctx.push(f64::from(dot3(lhs, rhs)))?;
    Ok(1)
}

fn vec_cross(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let lhs = ctx.check_vector(1)?;
    let rhs = ctx.check_vector(2)?;
    ctx.push(f64::from(lhs[0].mul_add(rhs[1], -(lhs[1] * rhs[0]))))?;
    Ok(1)
}

fn vec_cross3(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let a = ctx.check_vector(1)?;
    let b = ctx.check_vector(2)?;
    ctx.push([
        a[1].mul_add(b[2], -(a[2] * b[1])),
        a[2].mul_add(b[0], -(a[0] * b[2])),
        a[0].mul_add(b[1], -(a[1] * b[0])),
    ])?;
    Ok(1)
}

fn check_f64_arg(ctx: &mut HostCtx<'_>, n: usize) -> std::result::Result<f64, HostError> {
    if n > ctx.top() {
        return Err(ctx.type_error(n, "number"));
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    match val {
        vm::Value::Number(v) => Ok(v),
        vm::Value::Integer(v) => Ok(v as f64),
        vm::Value::String(ref s) => {
            parse_lua_string_f64(ctx, s)?.ok_or_else(|| ctx.type_error(n, "number"))
        }
        _ => Err(ctx.type_error(n, "number")),
    }
}

fn vec_scale_and_add(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let a = ctx.check_vector(1)?;
    let b = ctx.check_vector(2)?;
    let scale = check_f64_arg(ctx, 3)? as f32;
    ctx.push([
        b[0].mul_add(scale, a[0]),
        b[1].mul_add(scale, a[1]),
        b[2].mul_add(scale, a[2]),
    ])?;
    Ok(1)
}

fn vec_scale_and_sub(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let a = ctx.check_vector(1)?;
    let b = ctx.check_vector(2)?;
    let scale = check_f64_arg(ctx, 3)? as f32;
    ctx.push([
        b[0].mul_add(-scale, a[0]),
        b[1].mul_add(-scale, a[1]),
        b[2].mul_add(-scale, a[2]),
    ])?;
    Ok(1)
}

fn vec_lerp(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let lhs = ctx.check_vector(1)?;
    let rhs = ctx.check_vector(2)?;
    let factor = check_f64_arg(ctx, 3)? as f32;
    ctx.push([
        vector_lerp_component(lhs[0], rhs[0], factor),
        vector_lerp_component(lhs[1], rhs[1], factor),
        vector_lerp_component(lhs[2], rhs[2], factor),
    ])?;
    Ok(1)
}

fn vec_xy(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let x = opt_f32_arg(ctx, 1)?;
    let y = opt_f32_arg(ctx, 2)?;
    ctx.push([x, y, 0.0f32])?;
    Ok(1)
}

fn vec_xyz(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let x = opt_f32_arg(ctx, 1)?;
    let y = opt_f32_arg(ctx, 2)?;
    let z = opt_f32_arg(ctx, 3)?;
    ctx.push([x, y, z])?;
    Ok(1)
}

fn vec_origin(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    ctx.push([0.0f32, 0.0, 0.0])?;
    Ok(1)
}

fn vec_length(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let v = ctx.check_vector(1)?;
    ctx.push(f64::from(dot3(v, v).sqrt()))?;
    Ok(1)
}

fn vec_length_squared(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let v = ctx.check_vector(1)?;
    ctx.push(f64::from(dot3(v, v)))?;
    Ok(1)
}

fn vec_normalized(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let v = ctx.check_vector(1)?;
    let length_squared = dot3(v, v);
    let scale = if length_squared > 0.0 {
        1.0 / length_squared.sqrt()
    } else {
        1.0
    };
    ctx.push([v[0] * scale, v[1] * scale, v[2] * scale])?;
    Ok(1)
}

fn write_vector_buffer_ctx(
    ctx: &mut HostCtx<'_>,
    w: Option<f32>,
    method: &'static str,
) -> std::result::Result<usize, HostError> {
    let value = ctx.check_vector(1)?;
    let buffer = ctx.check_buffer(2)?;
    let offset_num = check_f64_arg(ctx, 3)?;
    let err = || HostError::new(format!("Vector:{method} offset out of range"));
    if !offset_num.is_finite() {
        return Err(err());
    }
    let truncated = offset_num.trunc();
    let xb = value[0].to_ne_bytes();
    let yb = value[1].to_ne_bytes();
    let zb = value[2].to_ne_bytes();
    let (stack, byte_len) = if let Some(w) = w {
        let wb = w.to_ne_bytes();
        (
            [
                xb[0], xb[1], xb[2], xb[3], yb[0], yb[1], yb[2], yb[3], zb[0], zb[1], zb[2], zb[3],
                wb[0], wb[1], wb[2], wb[3],
            ],
            16usize,
        )
    } else {
        (
            [
                xb[0], xb[1], xb[2], xb[3], yb[0], yb[1], yb[2], yb[3], zb[0], zb[1], zb[2], zb[3],
                0, 0, 0, 0,
            ],
            12usize,
        )
    };
    let buf_len = buffer.len(ctx)?;
    if buf_len < byte_len
        || truncated < 0.0
        || truncated > (buf_len.saturating_sub(byte_len) as f64)
    {
        return Err(err());
    }
    let offset = truncated as usize;
    let bytes = stack.get(..byte_len).unwrap_or_default();
    buffer.write_bytes(ctx, offset, bytes)?;
    Ok(0)
}

fn vec_write_to_buffer(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    write_vector_buffer_ctx(ctx, None, "writeToBuffer")
}

fn check_f32_zero_normalized(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<f32, HostError> {
    if n > ctx.top() {
        return Err(ctx.type_error(n, "number"));
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    match val {
        vm::Value::Number(num) => Ok((if num == 0.0 { 0.0 } else { num }) as f32),
        vm::Value::Integer(i) => Ok(i as f32),
        vm::Value::String(ref s) => parse_lua_string_f64(ctx, s)?
            .map(|num| num as f32)
            .ok_or_else(|| ctx.type_error(n, "number")),
        _ => Err(ctx.type_error(n, "number")),
    }
}

fn vec_write_vec4(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let w = check_f32_zero_normalized(ctx, 4)?;
    write_vector_buffer_ctx(ctx, Some(w), "writeVec4")
}

fn vec_call(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let x = opt_f32_arg(ctx, 2)?;
    let y = opt_f32_arg(ctx, 3)?;
    let z = opt_f32_arg(ctx, 4)?;
    ctx.push([x, y, z])?;
    Ok(1)
}

fn vec_index_fallback(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let value = ctx.check_vector(1)?;
    let key = ctx.value(2)?;
    let component = match &key {
        vm::Value::String(s) => match s.as_bytes(ctx)?.as_slice() {
            b"x" | b"1" => Some(value[0]),
            b"y" | b"2" => Some(value[1]),
            b"z" | b"3" => Some(value[2]),
            _ => None,
        },
        vm::Value::Integer(1) => Some(value[0]),
        vm::Value::Integer(2) => Some(value[1]),
        vm::Value::Integer(3) => Some(value[2]),
        vm::Value::Number(n) if *n == 1.0 => Some(value[0]),
        vm::Value::Number(n) if *n == 2.0 => Some(value[1]),
        vm::Value::Number(n) if *n == 3.0 => Some(value[2]),
        _ => None,
    };
    if let Some(c) = component {
        ctx.push(f64::from(c))?;
        return Ok(1);
    }
    if let vm::Value::String(s) = &key {
        let bytes = s.as_bytes(ctx)?;
        if let Ok(name) = std::str::from_utf8(&bytes)
            && VECTOR_INSTANCE_METHODS.contains(&name)
        {
            let methods: vm::Table = ctx.named_registry_value(VECTOR_METHODS_KEY)?;
            let method: vm::Value = methods.get(ctx, name)?;
            if !matches!(method, vm::Value::Nil) {
                ctx.push(method)?;
                return Ok(1);
            }
        }
    }
    let name = match &key {
        vm::Value::String(s) => s
            .as_bytes(ctx)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_else(|| "<non-utf8 string>".to_owned()),
        other => format!("{other:?}"),
    };
    Err(HostError::new(format!(
        "'{name}' is not a valid index of Vector"
    )))
}

/// Replace `Vector.xy`, `Vector.xyz`, `Vector.origin` and `Vector(...)` with
/// Luau functions that build the value with the VM's native vector
/// constructor, so constructing a vector makes no host call. Any argument
/// that is not a plain number goes to the Rust version, so conversions and
/// errors are unchanged.
fn install_vm_constructors(lua: &Lua, vector: &Table, metatable: &Table) -> Result<()> {
    let Value::Table(native) = lua.globals().get::<Value>("vector")? else {
        return Ok(());
    };
    if !matches!(native.get::<Value>("create")?, Value::Function(_)) {
        return Ok(());
    }
    let make: Function = EmbeddedChunk::VectorConstructors.run(lua)?;
    let (xy, xyz, origin, call): (Function, Function, Function, Function) =
        super::embedded_chunk::call(
            lua,
            &make,
            (
                vector.get::<Function>("xy")?,
                vector.get::<Function>("xyz")?,
                metatable.get::<Function>("__call")?,
            ),
        )?;
    vector.set("xy", xy)?;
    vector.set("xyz", xyz)?;
    vector.set("origin", origin)?;
    metatable.set("__call", call)
}

#[cfg(all(test, feature = "compiler"))]
pub(super) const VECTOR_CONSTRUCTORS_SOURCE: &str = r#"
-- The Rust constructors read integral numbers through i64, which turns -0
-- into 0. `n == 0` holds only for zeros, so this keeps every other value,
-- NaN included, exactly as the native constructor would read it.
return function(xy, xyz, call)
    local function fastXy(x, y)
        if type(x) == "number" and type(y) == "number" then
            if x == 0 then x = 0 end
            if y == 0 then y = 0 end
            return vector.create(x, y, 0)
        end
        return xy(x, y)
    end
    local function fastXyz(x, y, z)
        if type(x) == "number" and type(y) == "number" and type(z) == "number" then
            if x == 0 then x = 0 end
            if y == 0 then y = 0 end
            if z == 0 then z = 0 end
            return vector.create(x, y, z)
        end
        return xyz(x, y, z)
    end
    local function origin()
        return vector.create(0, 0, 0)
    end
    local function fastCall(self, x, y, z)
        if type(x) == "number" and type(y) == "number" and type(z) == "number" then
            if x == 0 then x = 0 end
            if y == 0 then y = 0 end
            if z == 0 then z = 0 end
            return vector.create(x, y, z)
        end
        return call(self, x, y, z)
    end
    return fastXy, fastXyz, origin, fastCall
end
"#;

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use crate::luau::{Lua, Value};

    use super::install_vector_global;
    use crate::vm::host_dispatch::function_source;

    /// Each call's result, or its error, rendered for comparison.
    fn observe(lua: &Lua) -> Vec<String> {
        [
            "Vector.xy(1.1, 2.5)",
            "Vector.xy(-0, 1e40)",
            "Vector.xyz(-0, -0.5, -0)",
            "Vector(-0, 2^63, -2^70)",
            "Vector.xy(0/0, 3)",
            "Vector.xy(1)",
            "Vector.xy()",
            "Vector.xy('3', 4)",
            "Vector.xy(1, 2, 3)",
            "Vector.xy(true, 1)",
            "Vector.xy({}, 1)",
            "Vector.xyz(1, 2, 3.3)",
            "Vector.xyz(1, 2)",
            "Vector.xyz(1, 2, 'x')",
            "Vector.origin()",
            "Vector.origin(5)",
            "Vector(1, 2, 3)",
            "Vector(1, 2)",
            "Vector(1, false, 3)",
            "Vector.xy(1.1, 2.5) == vector.create(1.1, 2.5, 0)",
            "type(Vector.xy(1, 2))",
            "select('#', Vector.xy(1, 2))",
            "Vector.xy(3, 4):length()",
        ]
        .iter()
        .map(|expression| {
            let source = format!(
                "local ok, a, b = pcall(function() return {expression} end) \
                 return tostring(ok) .. ' ' .. tostring(a) .. ' ' .. tostring(b)"
            );
            lua.load(source).eval::<String>().expect(expression)
        })
        .collect()
    }

    #[test]
    fn vm_constructors_match_the_rust_constructors() {
        let native = Lua::new();
        install_vector_global(&native).expect("Vector installs");

        // Without the native `vector` library the Rust constructors stay.
        let rust_only = Lua::new();
        let library = rust_only
            .globals()
            .get::<Value>("vector")
            .expect("vector library");
        rust_only
            .globals()
            .set("vector", Value::Nil)
            .expect("hide vector library");
        install_vector_global(&rust_only).expect("Vector installs");
        rust_only
            .globals()
            .set("vector", library)
            .expect("restore vector library");

        let rust_xy = rust_only
            .load("return Vector.xy")
            .eval::<Value>()
            .expect("xy");
        let native_xy = native.load("return Vector.xy").eval::<Value>().expect("xy");
        let source = |lua: &Lua, value: &Value| match value {
            Value::Function(f) => function_source(lua, f),
            other => format!("{other:?}"),
        };
        assert_eq!(source(&rust_only, &rust_xy), "[C]");
        assert_eq!(source(&native, &native_xy), "nuxie_vector_constructors");

        assert_eq!(observe(&native), observe(&rust_only));
    }

    #[test]
    fn vector_accepts_luau_integers_and_truncates_negative_fraction_offsets() {
        let lua = Lua::new();
        install_vector_global(&lua).expect("Vector installs");
        // Seed actual `vm::Value::Integer` values directly on the underlying VM
        // (bypassing the facade's `to_vm` number conversion).
        lua.with_vm(|vm| {
            let g = vm.globals()?;
            g.set(vm, "i0", nuxie_luau_vm::Value::Integer(0))?;
            g.set(vm, "i1", nuxie_luau_vm::Value::Integer(1))?;
            g.set(vm, "i2", nuxie_luau_vm::Value::Integer(2))?;
            g.set(vm, "i4", nuxie_luau_vm::Value::Integer(4))?;
            Ok(())
        })
        .unwrap();
        assert!(
            lua.load(
                "local a = Vector.xyz(1, 2, 3) \
                 local b = Vector.xyz(4, 5, 6) \
                 local added = Vector.scaleAndAdd(a, b, i2) \
                 local subbed = Vector.scaleAndSub(a, b, i1) \
                 local lerped = a:lerp(b, i1) \
                 local buf = buffer.create(16) \
                 a:writeToBuffer(buf, -0.5) \
                 local x0 = buffer.readf32(buf, 0) \
                 a:writeVec4(buf, i0, i4) \
                 local w0 = buffer.readf32(buf, 12) \
                 local neg_ok = pcall(function() a:writeToBuffer(buf, -1) end) \
                 local nan_ok = pcall(function() a:writeToBuffer(buf, 0/0) end) \
                 local neg_zero = Vector.xy('-0', 0) \
                 neg_zero:writeToBuffer(buf, 0) \
                 local neg_zero_bits = buffer.readu32(buf, 0) \
                 a:writeVec4(buf, 0, -0) \
                 local w_neg_zero_num = buffer.readu32(buf, 12) \
                 a:writeVec4(buf, 0, '-0') \
                 local w_neg_zero_str = buffer.readu32(buf, 12) \
                 local nbsp_vec = Vector.xy('\u{00A0}3\u{00A0}', '\u{00A0}4\u{00A0}') \
                 return added.x == 9 and subbed.x == -3 and lerped.z == 6 \
                     and x0 == 1 and w0 == 4 and not neg_ok and not nan_ok \
                     and neg_zero_bits == 0x80000000 \
                     and w_neg_zero_num == 0x00000000 \
                     and w_neg_zero_str == 0x80000000 \
                     and nbsp_vec.x == 3 and nbsp_vec.y == 4"
            )
            .eval::<bool>()
            .unwrap()
        );
    }
}
