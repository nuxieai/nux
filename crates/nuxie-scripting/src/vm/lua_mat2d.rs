// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/math/lua_mat2d.cpp
// Installed directly on `nuxie_luau_vm`'s tagged plain userdata + direct-field
// `GETTABLEKS` getters + `HostCtx` functions (modeled on `lua_mat4_safe.rs`).

use std::cell::RefCell;
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result, Value};
use nuxie_render_api::Mat2D;

const MAT2D_USERDATA_TAG: u8 = 14 + 61;
const MAT2D_METHODS_KEY: &str = "nuxie.mat2d.methods";

type HostFn = fn(&mut HostCtx<'_>) -> std::result::Result<usize, HostError>;

struct Mat2DTagInstalled;

#[derive(Clone, Copy)]
pub(super) struct ScriptedMat2D(pub(super) Mat2D);

/// Create a tagged `Mat2D` userdata (with shared tag metatable and direct
/// `xx`/`xy`/`yx`/`yy`/`tx`/`ty` fields) from facade-hosted bindings.
pub(super) fn create_mat2d_userdata(lua: &Lua, matrix: Mat2D) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_mat2d_tag(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(ScriptedMat2D(matrix), MAT2D_USERDATA_TAG)
}

fn ensure_mat2d_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<Mat2DTagInstalled>().is_some() {
        return Ok(());
    }
    let methods = vm.create_table()?;
    let invert_fn = vm.create_host_function("invert", mat2d_method_invert)?;
    let is_identity_fn = vm.create_host_function("isIdentity", mat2d_method_is_identity)?;
    methods.set(vm, "invert", invert_fn)?;
    methods.set(vm, "isIdentity", is_identity_fn)?;
    methods.set_readonly(vm, true)?;
    vm.set_named_registry_value(MAT2D_METHODS_KEY, &methods)?;

    let metatable = vm.create_table()?;
    for (name, function) in [
        ("__index", mat2d_index as HostFn),
        ("__newindex", mat2d_newindex),
        ("__mul", mat2d_mul),
        ("__eq", mat2d_eq),
        ("__namecall", mat2d_namecall),
    ] {
        let f = vm.create_host_function(name, function)?;
        metatable.set(vm, name, f)?;
    }
    metatable.set_readonly(vm, true)?;
    vm.set_tag_metatable(MAT2D_USERDATA_TAG, Some(&metatable))?;
    vm.register_direct_fields::<ScriptedMat2D>(
        MAT2D_USERDATA_TAG,
        &[
            ("xx", |m| f64::from(m.0.0[0])),
            ("xy", |m| f64::from(m.0.0[1])),
            ("yx", |m| f64::from(m.0.0[2])),
            ("yy", |m| f64::from(m.0.0[3])),
            ("tx", |m| f64::from(m.0.0[4])),
            ("ty", |m| f64::from(m.0.0[5])),
        ],
    )?;
    vm.set_app_data(Mat2DTagInstalled);
    Ok(())
}

pub(super) fn install_mat2d_global(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| install(vm).map_err(Error::from))
}

fn install(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    ensure_mat2d_tag(vm)?;
    let table = vm.create_table()?;
    for (name, function) in [
        ("identity", mat2d_identity as HostFn),
        ("values", mat2d_values),
        ("invert", mat2d_static_invert),
        ("withTranslation", mat2d_with_translation),
        ("withScale", mat2d_with_scale),
        ("withScaleAndTranslation", mat2d_with_scale_and_translation),
        ("withRotation", mat2d_with_rotation),
    ] {
        let f = vm.create_host_function(name, function)?;
        table.set(vm, name, f)?;
    }
    table.set_readonly(vm, true)?;
    let globals = vm.globals()?;
    globals.set(vm, "Mat2D", table)
}

fn push_mat2d(ctx: &mut HostCtx<'_>, matrix: Mat2D) -> std::result::Result<(), HostError> {
    let ud = ctx.create_userdata_tagged(ScriptedMat2D(matrix), MAT2D_USERDATA_TAG)?;
    ctx.push(ud)
}

fn check_mat2d(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedMat2D>>, HostError> {
    match ctx.to_userdata_tagged::<ScriptedMat2D>(n, MAT2D_USERDATA_TAG) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, "Mat2D")),
    }
}

fn mat2d_at(ctx: &mut HostCtx<'_>, n: usize) -> std::result::Result<Mat2D, HostError> {
    let cell = check_mat2d(ctx, n)?;
    let matrix = cell
        .try_borrow()
        .map_err(|_| HostError::new("Mat2D is in use"))?
        .0;
    Ok(matrix)
}

fn field_index_bytes(name: &[u8]) -> Option<usize> {
    match name {
        b"xx" => Some(0),
        b"xy" => Some(1),
        b"yx" => Some(2),
        b"yy" => Some(3),
        b"tx" => Some(4),
        b"ty" => Some(5),
        _ => None,
    }
}

fn field_index_value(ctx: &mut HostCtx<'_>, value: &vm::Value) -> Option<usize> {
    match value {
        vm::Value::String(s) => field_index_bytes(&s.as_bytes(ctx).ok()?),
        vm::Value::Number(n) => {
            let i = *n as i32;
            if f64::from(i) == *n && (1..=6).contains(&i) {
                usize::try_from(i.wrapping_sub(1)).ok()
            } else {
                None
            }
        }
        vm::Value::Integer(i) if (1..=6).contains(i) => usize::try_from(i.wrapping_sub(1)).ok(),
        _ => None,
    }
}

fn mat2d_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let matrix = mat2d_at(ctx, 1)?;
    let key = ctx.value(2)?;
    if let Some(index) = field_index_value(ctx, &key)
        && let Some(&val) = matrix.0.get(index)
    {
        ctx.push(f64::from(val))?;
        return Ok(1);
    }
    if let vm::Value::String(s) = &key {
        let bytes = s.as_bytes(ctx)?;
        if matches!(bytes.as_slice(), b"invert" | b"isIdentity")
            && let Ok(vm::Value::Table(methods)) = ctx.named_registry_value(MAT2D_METHODS_KEY)
        {
            let value: vm::Value = methods.raw_get(ctx, key)?;
            ctx.push(value)?;
            return Ok(1);
        }
    }
    ctx.push(vm::Value::Nil)?;
    Ok(1)
}

fn parse_lua_string_f64(
    ctx: &mut HostCtx<'_>,
    s: &vm::LuaString,
) -> std::result::Result<Option<f64>, HostError> {
    let bytes = s.as_bytes(ctx)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim().parse::<f64>().ok())
}

fn check_f64_arg(ctx: &mut HostCtx<'_>, n: usize) -> std::result::Result<f64, HostError> {
    if n > ctx.top() {
        return Err(ctx.type_error(n, "number"));
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    match val {
        vm::Value::Number(v) => Ok(if v == 0.0 { 0.0 } else { v }),
        vm::Value::Integer(v) => Ok(v as f64),
        vm::Value::String(ref s) => {
            parse_lua_string_f64(ctx, s)?.ok_or_else(|| ctx.type_error(n, "number"))
        }
        _ => Err(ctx.type_error(n, "number")),
    }
}

fn mat2d_newindex(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_mat2d(ctx, 1)?;
    let key = ctx.value(2)?;
    let value = check_f64_arg(ctx, 3)? as f32;
    let Some(index) = field_index_value(ctx, &key) else {
        return Err(HostError::new("invalid index for Mat2D"));
    };
    let mut guard = cell
        .try_borrow_mut()
        .map_err(|_| HostError::new("Mat2D is in use"))?;
    if let Some(slot) = guard.0.0.get_mut(index) {
        *slot = value;
    }
    Ok(0)
}

fn mat2d_method_invert(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let matrix = mat2d_at(ctx, 1)?;
    match matrix.invert() {
        Some(inv) => push_mat2d(ctx, inv)?,
        None => ctx.push(vm::Value::Nil)?,
    }
    Ok(1)
}

fn mat2d_method_is_identity(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let matrix = mat2d_at(ctx, 1)?;
    ctx.push(matrix == Mat2D::IDENTITY)?;
    Ok(1)
}

fn mat2d_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing Mat2D method name"))?;
    match method.as_slice() {
        b"invert" => mat2d_method_invert(ctx),
        b"isIdentity" => mat2d_method_is_identity(ctx),
        _ => {
            let name = String::from_utf8_lossy(&method);
            Err(HostError::new(format!(
                "'{name}' is not a valid method of Mat2D"
            )))
        }
    }
}

fn mat2d_mul(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let lhs = mat2d_at(ctx, 1)?;
    let rhs = ctx.value(2)?;
    if let vm::Value::Vector(v) = rhs {
        let point = lhs.transform_point(nuxie_render_api::Vec2D::new(v[0], v[1]));
        ctx.push([point.x, point.y, 0.0f32])?;
        return Ok(1);
    }
    if let Some(rhs_cell) = ctx.to_userdata_tagged::<ScriptedMat2D>(2, MAT2D_USERDATA_TAG) {
        let rhs_mat = rhs_cell
            .try_borrow()
            .map_err(|_| HostError::new("Mat2D is in use"))?
            .0;
        push_mat2d(ctx, multiply_mat2d(lhs, rhs_mat))?;
        return Ok(1);
    }
    Err(HostError::new("Mat2D can multiply a Vector or Mat2D"))
}

fn mat2d_eq(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let lhs = mat2d_at(ctx, 1)?;
    let rhs = mat2d_at(ctx, 2)?;
    ctx.push(lhs == rhs)?;
    Ok(1)
}

fn mat2d_identity(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    push_mat2d(ctx, Mat2D::IDENTITY)?;
    Ok(1)
}

fn mat2d_values(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let xx = check_f64_arg(ctx, 1)? as f32;
    let xy = check_f64_arg(ctx, 2)? as f32;
    let yx = check_f64_arg(ctx, 3)? as f32;
    let yy = check_f64_arg(ctx, 4)? as f32;
    let tx = check_f64_arg(ctx, 5)? as f32;
    let ty = check_f64_arg(ctx, 6)? as f32;
    push_mat2d(ctx, Mat2D([xx, xy, yx, yy, tx, ty]))?;
    Ok(1)
}

fn mat2d_static_invert(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let output = check_mat2d(ctx, 1)?;
    let input = mat2d_at(ctx, 2)?;
    let Some(inverse) = input.invert() else {
        ctx.push(false)?;
        return Ok(1);
    };
    output
        .try_borrow_mut()
        .map_err(|_| HostError::new("Mat2D is in use"))?
        .0 = inverse;
    ctx.push(true)?;
    Ok(1)
}

fn ctx_number_arg(
    ctx: &mut HostCtx<'_>,
    n: usize,
    name: &str,
) -> std::result::Result<f32, HostError> {
    if n > ctx.top() {
        return Err(HostError::new(format!("expected numeric {name}")));
    }
    match ctx.value(isize::try_from(n).unwrap_or(isize::MAX))? {
        vm::Value::Number(v) => Ok((if v == 0.0 { 0.0 } else { v }) as f32),
        vm::Value::Integer(v) => Ok(v as f32),
        _ => Err(HostError::new(format!("expected numeric {name}"))),
    }
}

fn mat2d_with_translation(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let (x, y) = if ctx.top() >= 1 {
        match ctx.value(1)? {
            vm::Value::Vector(v) => (v[0], v[1]),
            vm::Value::Number(x) => (
                (if x == 0.0 { 0.0 } else { x }) as f32,
                ctx_number_arg(ctx, 2, "y")?,
            ),
            vm::Value::Integer(x) => (x as f32, ctx_number_arg(ctx, 2, "y")?),
            _ => return Err(HostError::new("expected Vector or x/y numbers")),
        }
    } else {
        return Err(HostError::new("expected Vector or x/y numbers"));
    };
    push_mat2d(ctx, Mat2D([1.0, 0.0, 0.0, 1.0, x, y]))?;
    Ok(1)
}

fn mat2d_with_scale(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let (x, y) = if ctx.top() >= 1 {
        match ctx.value(1)? {
            vm::Value::Vector(v) => (v[0], v[1]),
            vm::Value::Number(x) => {
                let sx = (if x == 0.0 { 0.0 } else { x }) as f32;
                let sy = ctx_number_arg(ctx, 2, "scaleY").unwrap_or(sx);
                (sx, sy)
            }
            vm::Value::Integer(x) => {
                let sx = x as f32;
                let sy = ctx_number_arg(ctx, 2, "scaleY").unwrap_or(sx);
                (sx, sy)
            }
            _ => return Err(HostError::new("expected Vector or scale numbers")),
        }
    } else {
        return Err(HostError::new("expected Vector or scale numbers"));
    };
    push_mat2d(ctx, Mat2D([x, 0.0, 0.0, y, 0.0, 0.0]))?;
    Ok(1)
}

fn mat2d_with_scale_and_translation(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    let (sx, sy, tx, ty) = if ctx.top() >= 2 {
        match (ctx.value(1)?, ctx.value(2)?) {
            (vm::Value::Vector(scale), vm::Value::Vector(translation)) => {
                (scale[0], scale[1], translation[0], translation[1])
            }
            _ => (
                ctx_number_arg(ctx, 1, "scaleX")?,
                ctx_number_arg(ctx, 2, "scaleY")?,
                ctx_number_arg(ctx, 3, "translationX")?,
                ctx_number_arg(ctx, 4, "translationY")?,
            ),
        }
    } else {
        (
            ctx_number_arg(ctx, 1, "scaleX")?,
            ctx_number_arg(ctx, 2, "scaleY")?,
            ctx_number_arg(ctx, 3, "translationX")?,
            ctx_number_arg(ctx, 4, "translationY")?,
        )
    };
    push_mat2d(ctx, Mat2D([sx, 0.0, 0.0, sy, tx, ty]))?;
    Ok(1)
}

fn mat2d_with_rotation(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let radians = check_f64_arg(ctx, 1)? as f32;
    let c = radians.cos();
    let s = radians.sin();
    push_mat2d(ctx, Mat2D([c, s, -s, c, 0.0, 0.0]))?;
    Ok(1)
}

fn multiply_mat2d(lhs: Mat2D, rhs: Mat2D) -> Mat2D {
    let [a0, a1, a2, a3, a4, a5] = lhs.0;
    let [b0, b1, b2, b3, b4, b5] = rhs.0;
    Mat2D([
        a0.mul_add(b0, a2 * b1),
        a1.mul_add(b0, a3 * b1),
        a0.mul_add(b2, a2 * b3),
        a1.mul_add(b2, a3 * b3),
        a0.mul_add(b4, a2 * b5) + a4,
        a1.mul_add(b4, a3 * b5) + a5,
    ])
}

pub(super) fn number_arg(value: Option<&Value>, name: &str) -> Result<f32> {
    match value {
        Some(Value::Integer(value)) => Ok(*value as f32),
        Some(Value::Number(value)) => Ok(*value as f32),
        _ => Err(Error::runtime(format!("expected numeric {name}"))),
    }
}

#[cfg(test)]
mod matrix_tests {
    use super::*;

    #[test]
    fn matrix_multiplication_matches_cpp_contraction_order() {
        let matrix = Mat2D([0.8660254, 0.5, -0.5, 0.8660254, 12.124355, 7.0]);
        let result = multiply_mat2d(matrix, matrix);

        assert_eq!(
            result.0.map(f32::to_bits),
            [
                0x3eff_ffff,
                0x3f5d_b3d7,
                0xbf5d_b3d7,
                0x3f00_0000,
                0x4198_feae,
                0x4198_feae,
            ]
        );
    }

    #[test]
    fn matrix_inverse_reaches_pinned_render_mat2d_owner() {
        let matrix = Mat2D([
            f32::from_bits(0x26cd_29b3),
            f32::from_bits(0x2533_fdc2),
            f32::from_bits(0xd01a_d4bb),
            f32::from_bits(0xce87_d5a9),
            0.0,
            0.0,
        ]);
        assert_eq!(matrix.determinant().to_bits(), 0xa7ee_c560);
        assert_eq!(
            matrix
                .invert()
                .expect("pinned determinant is nonzero")
                .0
                .map(f32::to_bits),
            [
                0x6611_a2d3,
                0x3cc0_fa97,
                0xe7a6_00cd,
                0xbe5b_f782,
                0x8000_0000,
                0x8000_0000,
            ],
        );
    }
}

#[cfg(all(test, feature = "compiler"))]
mod upstream_tests {
    use crate::luau::Table;

    use super::*;

    fn mat2d_lua() -> Lua {
        let lua = Lua::new();
        super::super::lua_vec2d::install_vector_global(&lua).expect("Vector global installs");
        install_mat2d_global(&lua).expect("Mat2D global installs");
        lua
    }

    #[test]
    fn mat2d_can_be_constructed_direct_port() {
        let lua = mat2d_lua();
        let result: Table = lua
            .load(
                r#"
                local mat = Mat2D.values(1, 2, 3, 4, 5, 6)
                return {
                    tx = mat.tx,
                    ty = mat.ty,
                    xx = mat.xx,
                    xy = mat.xy,
                    yx = mat.yx,
                    yy = mat.yy,
                }
                "#,
            )
            .eval()
            .expect("pinned Mat2D constructor script runs");
        assert_eq!(result.get::<f64>("tx").unwrap(), 5.0);
        assert_eq!(result.get::<f64>("ty").unwrap(), 6.0);
        assert_eq!(result.get::<f64>("xx").unwrap(), 1.0);
        assert_eq!(result.get::<f64>("xy").unwrap(), 2.0);
        assert_eq!(result.get::<f64>("yx").unwrap(), 3.0);
        assert_eq!(result.get::<f64>("yy").unwrap(), 4.0);
    }

    #[test]
    fn mat2d_static_methods_work_direct_port() {
        let lua = mat2d_lua();
        let result: Table = lua
            .load(
                r#"
                return {
                    translationX = Mat2D.withTranslation(10, 20).tx,
                    translationY = Mat2D.withTranslation(10, 20).ty,
                    vectorTranslationX = Mat2D.withTranslation(Vector.xy(10, 20)).tx,
                    vectorTranslationY = Mat2D.withTranslation(Vector.xy(10, 20)).ty,
                    vectorScaleX = Mat2D.withScale(Vector.xy(10, 20)).xx,
                    vectorScaleY = Mat2D.withScale(Vector.xy(10, 20)).yy,
                    pairScaleX = Mat2D.withScale(10, 20).xx,
                    pairScaleY = Mat2D.withScale(10, 20).yy,
                    uniformScaleY = Mat2D.withScale(3).yy,
                    uniformScaleX = Mat2D.withScale(3).xx,
                    vectorScaleTranslationX = Mat2D.withScaleAndTranslation(Vector.xy(2, 3), Vector.xy(10, 20)).xx,
                    vectorScaleTranslationY = Mat2D.withScaleAndTranslation(Vector.xy(2, 3), Vector.xy(10, 20)).yy,
                    vectorScaleTranslationTx = Mat2D.withScaleAndTranslation(Vector.xy(2, 3), Vector.xy(10, 20)).tx,
                    vectorScaleTranslationTy = Mat2D.withScaleAndTranslation(Vector.xy(2, 3), Vector.xy(10, 20)).ty,
                    numberScaleTranslationX = Mat2D.withScaleAndTranslation(2, 3, 10, 20).xx,
                    numberScaleTranslationY = Mat2D.withScaleAndTranslation(2, 3, 10, 20).yy,
                    numberScaleTranslationTx = Mat2D.withScaleAndTranslation(2, 3, 10, 20).tx,
                    numberScaleTranslationTy = Mat2D.withScaleAndTranslation(2, 3, 10, 20).ty,
                }
                "#,
            )
            .eval()
            .expect("pinned Mat2D static-method script runs");
        for (field, expected) in [
            ("translationX", 10.0),
            ("translationY", 20.0),
            ("vectorTranslationX", 10.0),
            ("vectorTranslationY", 20.0),
            ("vectorScaleX", 10.0),
            ("vectorScaleY", 20.0),
            ("pairScaleX", 10.0),
            ("pairScaleY", 20.0),
            ("uniformScaleY", 3.0),
            ("uniformScaleX", 3.0),
            ("vectorScaleTranslationX", 2.0),
            ("vectorScaleTranslationY", 3.0),
            ("vectorScaleTranslationTx", 10.0),
            ("vectorScaleTranslationTy", 20.0),
            ("numberScaleTranslationX", 2.0),
            ("numberScaleTranslationY", 3.0),
            ("numberScaleTranslationTx", 10.0),
            ("numberScaleTranslationTy", 20.0),
        ] {
            assert_eq!(result.get::<f64>(field).unwrap(), expected, "{field}");
        }
    }

    #[test]
    fn mat2d_methods_work_direct_port() {
        let lua = mat2d_lua();
        assert_eq!(
            lua.load("return Mat2D.identity():invert().xx")
                .eval::<f64>()
                .expect("invert identity"),
            1.0
        );
        assert!(
            lua.load("return Mat2D.values(0,0,0,0,0,0):invert()")
                .eval::<Value>()
                .expect("invert singular")
                .is_nil()
        );
        assert!(
            !lua.load("return Mat2D.values(0,0,0,0,0,0):isIdentity()")
                .eval::<bool>()
                .expect("zero identity query")
        );
        assert!(
            lua.load("return Mat2D.values(1,0,0,1,0,0):isIdentity()")
                .eval::<bool>()
                .expect("literal identity query")
        );
        assert!(
            lua.load("return Mat2D.identity():isIdentity()")
                .eval::<bool>()
                .expect("identity query")
        );
        assert!(
            lua.load(
                r#"
                local mat = Mat2D.identity()
                mat.tx = 23
                local result = Mat2D.identity()
                if not Mat2D.invert(result, mat) then return false end
                return result == Mat2D.values(1,0,0,1,-23,0)
                "#,
            )
            .eval::<bool>()
            .expect("static invert")
        );
    }

    #[test]
    fn mat2d_meta_methods_work_direct_port() {
        let lua = mat2d_lua();
        for (source, expected) in [
            (
                "return Mat2D.identity() == Mat2D.values(1,2,3,4,5,6)",
                false,
            ),
            ("return Mat2D.identity() ~= Mat2D.values(1,2,3,4,5,6)", true),
            ("return Mat2D.identity() == Mat2D.values(1,0,0,1,0,0)", true),
            (
                "return Mat2D.identity() ~= Mat2D.values(1,0,0,1,0,0)",
                false,
            ),
        ] {
            assert_eq!(lua.load(source).eval::<bool>().unwrap(), expected);
        }
        assert_eq!(
            lua.load("return (Mat2D.withScale(2) * Vector.xy(1,1)).x")
                .eval::<f64>()
                .unwrap(),
            2.0
        );
        assert_eq!(
            lua.load("return (Mat2D.withScale(2) * Mat2D.withScale(2)).xx")
                .eval::<f64>()
                .unwrap(),
            4.0
        );
    }

    #[test]
    fn mat2d_setters_work_direct_port() {
        let lua = mat2d_lua();
        for (field, index, value, expected) in [
            ("xx", 1, 23, "Mat2D.values(23,0,0,1,0,0)"),
            ("xy", 2, 23, "Mat2D.values(1,23,0,1,0,0)"),
            ("yx", 3, 24, "Mat2D.values(1,0,24,1,0,0)"),
            ("yy", 4, 25, "Mat2D.values(1,0,0,25,0,0)"),
            ("tx", 5, 26, "Mat2D.values(1,0,0,1,26,0)"),
            ("ty", 6, 27, "Mat2D.values(1,0,0,1,0,27)"),
        ] {
            let named = format!(
                "local mat = Mat2D.identity(); mat.{field} = {value}; return mat == {expected}"
            );
            assert!(lua.load(&named).eval::<bool>().unwrap(), "named {field}");
            let indexed = format!(
                "local mat = Mat2D.identity(); mat[{index}] = {value}; return mat == {expected}"
            );
            assert!(
                lua.load(&indexed).eval::<bool>().unwrap(),
                "indexed {index}"
            );
        }
    }

    #[test]
    fn mat2d_method_lookups_reuse_the_same_function_handle() {
        let lua = mat2d_lua();
        assert!(
            lua.load(
                "local a = Mat2D.identity(); local b = Mat2D.withScale(2); \
                 local t = {}; t[a.invert] = 7; \
                 return a.invert == b.invert and a.isIdentity == b.isIdentity and t[b.invert] == 7"
            )
            .eval::<bool>()
            .unwrap()
        );
    }

    #[test]
    fn mat2d_accepts_luau_integer_arguments() {
        let lua = mat2d_lua();
        // Seed actual `vm::Value::Integer` values directly on the underlying VM
        // (bypassing the facade's `to_vm` number conversion).
        lua.with_vm(|vm| {
            let g = vm.globals()?;
            g.set(vm, "i0", nuxie_luau_vm::Value::Integer(0))?;
            g.set(vm, "i1", nuxie_luau_vm::Value::Integer(1))?;
            g.set(vm, "i5", nuxie_luau_vm::Value::Integer(5))?;
            Ok(())
        })
        .unwrap();
        assert!(
            lua.load(
                "local m = Mat2D.values(i1, i0, i0, i1, i5, i0) \
                 m.ty = i5 \
                 local r = Mat2D.withRotation(i0) \
                 local s = Mat2D.values('\u{00A0}2\u{00A0}', 0, 0, 1, 0, 0) \
                 local nz_num = Mat2D.values(1, 0, 0, 1, -0, 0) \
                 local nz_str = Mat2D.values(1, 0, 0, 1, '-0', 0) \
                 return m.xx == 1 and m.tx == 5 and m.ty == 5 and r:isIdentity() and s.xx == 2 \
                     and tostring(nz_num.tx) == '0' and tostring(nz_str.tx) == '-0'"
            )
            .eval::<bool>()
            .unwrap()
        );
    }
}
