//! Rive's global Color helpers, mirroring `math/lua_color.cpp`, installed
//! directly on `nux_luau_vm`'s `HostCtx` without going through the facade
//! callback trampoline.

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{Error, Lua, Result};
use nux_render_api::ColorInt;
use nux_runtime::source::shapes::paint::color::color_lerp;

type HostFn = fn(&mut HostCtx<'_>) -> std::result::Result<usize, HostError>;

pub(super) fn install_color_global(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| install(vm).map_err(Error::from))
}

fn install(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    let table = vm.create_table()?;
    for (name, function) in [
        ("red", color_red as HostFn),
        ("green", color_green),
        ("blue", color_blue),
        ("alpha", color_alpha),
        ("opacity", color_opacity),
        ("lerp", color_lerp_fn),
        ("rgb", color_rgb),
        ("rgba", color_rgba),
        ("toFloat", color_to_float),
    ] {
        let f = vm.create_host_function(name, function)?;
        table.set(vm, name, f)?;
    }
    table.set_readonly(vm, true)?;
    let globals = vm.globals()?;
    globals.set(vm, "Color", table)
}

fn ctx_required_unsigned(
    ctx: &mut HostCtx<'_>,
    n: usize,
    name: &str,
) -> std::result::Result<u32, HostError> {
    if n > ctx.top() {
        return Err(HostError::new(format!("expected numeric {name}")));
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    ctx.coerce_number(&val)?
        .map(|v| (v as i64) as u32)
        .ok_or_else(|| HostError::new(format!("expected numeric {name}")))
}

fn ctx_optional_unsigned(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Option<u32>, HostError> {
    if n > ctx.top() {
        return Ok(None);
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    Ok(ctx.coerce_number(&val)?.map(|v| (v as i64) as u32))
}

fn ctx_required_number(
    ctx: &mut HostCtx<'_>,
    n: usize,
    name: &str,
) -> std::result::Result<f32, HostError> {
    if n > ctx.top() {
        return Err(HostError::new(format!("expected numeric {name}")));
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    ctx.coerce_number(&val)?
        .map(|v| v as f32)
        .ok_or_else(|| HostError::new(format!("expected numeric {name}")))
}

fn ctx_optional_number(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Option<f32>, HostError> {
    if n > ctx.top() {
        return Ok(None);
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    Ok(ctx.coerce_number(&val)?.map(|v| v as f32))
}

fn color_channel(ctx: &mut HostCtx<'_>, shift: u32) -> std::result::Result<usize, HostError> {
    let color = ctx_required_unsigned(ctx, 1, "color")?;
    let out = match ctx_optional_unsigned(ctx, 2)? {
        Some(component) => replace_color_component(color, shift, component),
        None => color_component(color, shift),
    };
    ctx.push(f64::from(out))?;
    Ok(1)
}

fn color_red(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    color_channel(ctx, 16)
}

fn color_green(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    color_channel(ctx, 8)
}

fn color_blue(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    color_channel(ctx, 0)
}

fn color_alpha(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    color_channel(ctx, 24)
}

fn color_opacity(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let color = ctx_required_unsigned(ctx, 1, "color")?;
    let out = match ctx_optional_number(ctx, 2)? {
        Some(opacity) => f64::from(replace_color_component(
            color,
            24,
            opacity_to_alpha(opacity),
        )),
        None => (color_component(color, 24) as f32 / 255.0) as f64,
    };
    ctx.push(out)?;
    Ok(1)
}

fn color_lerp_fn(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let from = ctx_required_unsigned(ctx, 1, "from color")?;
    let to = ctx_required_unsigned(ctx, 2, "to color")?;
    let mix = ctx_required_number(ctx, 3, "mix")?;
    ctx.push(f64::from(color_lerp(from, to, mix)))?;
    Ok(1)
}

fn color_rgb(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let red = ctx_required_unsigned(ctx, 1, "red")?;
    let green = ctx_required_unsigned(ctx, 2, "green")?;
    let blue = ctx_required_unsigned(ctx, 3, "blue")?;
    ctx.push(f64::from(rgba(red, green, blue, 255)))?;
    Ok(1)
}

fn color_rgba(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let red = ctx_required_unsigned(ctx, 1, "red")?;
    let green = ctx_required_unsigned(ctx, 2, "green")?;
    let blue = ctx_required_unsigned(ctx, 3, "blue")?;
    let alpha = ctx_required_unsigned(ctx, 4, "alpha")?;
    ctx.push(f64::from(rgba(red, green, blue, alpha)))?;
    Ok(1)
}

fn color_to_float(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let color = ctx_required_unsigned(ctx, 1, "color")?;
    let components = ctx.create_table_with_capacity(4, 0)?;
    components.raw_set(ctx, 1i64, color_component(color, 16) as f64 / 255.0)?;
    components.raw_set(ctx, 2i64, color_component(color, 8) as f64 / 255.0)?;
    components.raw_set(ctx, 3i64, color_component(color, 0) as f64 / 255.0)?;
    components.raw_set(ctx, 4i64, color_component(color, 24) as f64 / 255.0)?;
    ctx.push(components)?;
    Ok(1)
}

fn rgba(red: u32, green: u32, blue: u32, alpha: u32) -> ColorInt {
    ((alpha & 0xff) << 24) | ((red & 0xff) << 16) | ((green & 0xff) << 8) | (blue & 0xff)
}

pub(super) fn required_unsigned_vm(
    vm: &mut vm::Vm,
    value: Option<&vm::Value>,
    name: &str,
) -> std::result::Result<u32, HostError> {
    let value =
        value.ok_or_else(|| Error::runtime(format!("expected numeric {name}")).into_host())?;
    vm.coerce_number(value)?
        .map(|value| (value as i64) as u32)
        .ok_or_else(|| Error::runtime(format!("expected numeric {name}")).into_host())
}

fn color_component(color: ColorInt, shift: u32) -> u32 {
    (color >> shift) & 0xff
}

fn replace_color_component(color: ColorInt, shift: u32, component: u32) -> ColorInt {
    (color & !(0xff << shift)) | ((component & 0xff) << shift)
}

fn opacity_to_alpha(opacity: f32) -> u32 {
    // Keep the comparison order from C++ std::min/std::max, including its
    // behavior for NaN, before applying std::lround-equivalent rounding.
    let opacity = if opacity < 1.0 { opacity } else { 1.0 };
    let opacity = if 0.0 < opacity { opacity } else { 0.0 };
    (255.0 * opacity).round() as u32
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use crate::luau::Table;

    use super::*;

    fn color_lua() -> Lua {
        let lua = Lua::new();
        install_color_global(&lua).expect("Color global installs");
        lua
    }

    #[test]
    fn color_construction_and_component_overloads_match_cpp() {
        let lua = color_lua();
        let result: Table = lua
            .load(
                r#"
                local original = Color.rgba(225, 48, 108, 255)
                local red = Color.red(original, 129)
                local green = Color.green(original, 129)
                local blue = Color.blue(original, 129)
                local alpha = Color.alpha(original, 129)
                local wrapped = Color.red(original, -1)
                local truncated = Color.green(original, 129.9)
                return {
                    white = Color.rgba(255, 255, 255, 255),
                    yellow = Color.rgba(255, 255, 0, 255),
                    opaqueRed = Color.rgb(255, 0, 0),
                    original = original,
                    red = Color.red(original),
                    redSet = Color.red(red),
                    green = Color.green(original, nil),
                    greenSet = Color.green(green),
                    blue = Color.blue(original, false),
                    blueSet = Color.blue(blue),
                    alpha = Color.alpha(original),
                    alphaSet = Color.alpha(alpha),
                    wrapped = Color.red(wrapped),
                    truncated = Color.green(truncated),
                }
                "#,
            )
            .eval()
            .expect("Color component script runs");

        assert_eq!(result.get::<u32>("white").unwrap(), 0xffff_ffff);
        assert_eq!(result.get::<u32>("yellow").unwrap(), 0xffff_ff00);
        assert_eq!(result.get::<u32>("opaqueRed").unwrap(), 0xffff_0000);
        assert_eq!(result.get::<u32>("original").unwrap(), 0xffe1_306c);
        assert_eq!(result.get::<u32>("red").unwrap(), 225);
        assert_eq!(result.get::<u32>("redSet").unwrap(), 129);
        assert_eq!(result.get::<u32>("green").unwrap(), 48);
        assert_eq!(result.get::<u32>("greenSet").unwrap(), 129);
        assert_eq!(result.get::<u32>("blue").unwrap(), 108);
        assert_eq!(result.get::<u32>("blueSet").unwrap(), 129);
        assert_eq!(result.get::<u32>("alpha").unwrap(), 255);
        assert_eq!(result.get::<u32>("alphaSet").unwrap(), 129);
        assert_eq!(result.get::<u32>("wrapped").unwrap(), 255);
        assert_eq!(result.get::<u32>("truncated").unwrap(), 129);
    }

    #[test]
    fn color_opacity_lerp_and_float_conversion_match_cpp() {
        let lua = color_lua();
        let result: Table = lua
            .load(
                r#"
                local color = Color.rgba(225, 48, 108, 255)
                local sixtyPercent = Color.opacity(color, 0.6)
                local floats = Color.toFloat(Color.rgba(255, 128, 0, 64))
                return {
                    opaque = Color.opacity(color),
                    sixtyPercent = Color.opacity(sixtyPercent),
                    sixtyPercentAlpha = Color.alpha(sixtyPercent),
                    clampedLow = Color.alpha(Color.opacity(color, -1)),
                    clampedHigh = Color.alpha(Color.opacity(color, 2)),
                    halfway = Color.lerp(Color.rgb(0, 0, 0), Color.rgb(255, 255, 255), 0.5),
                    extrapolatedLow = Color.lerp(Color.rgb(64, 64, 64), Color.rgb(255, 255, 255), -1),
                    extrapolatedHigh = Color.lerp(Color.rgb(0, 0, 0), Color.rgb(192, 192, 192), 2),
                    floats = floats,
                }
                "#,
            )
            .eval()
            .expect("Color opacity/lerp script runs");

        assert_eq!(result.get::<f64>("opaque").unwrap(), 1.0);
        assert!((result.get::<f64>("sixtyPercent").unwrap() - 0.6).abs() < 1e-6);
        assert_eq!(result.get::<u32>("sixtyPercentAlpha").unwrap(), 153);
        assert_eq!(result.get::<u32>("clampedLow").unwrap(), 0);
        assert_eq!(result.get::<u32>("clampedHigh").unwrap(), 255);
        assert_eq!(result.get::<u32>("halfway").unwrap(), 0xff80_8080);
        assert_eq!(result.get::<u32>("extrapolatedLow").unwrap(), 0xff00_0000);
        assert_eq!(result.get::<u32>("extrapolatedHigh").unwrap(), 0xffff_ffff);

        let floats = result.get::<Table>("floats").unwrap();
        assert_eq!(floats.get::<f64>(1).unwrap(), 1.0);
        assert_eq!(floats.get::<f64>(2).unwrap(), 128.0 / 255.0);
        assert_eq!(floats.get::<f64>(3).unwrap(), 0.0);
        assert_eq!(floats.get::<f64>(4).unwrap(), 64.0 / 255.0);
    }

    #[test]
    fn installed_color_lerp_uses_the_shared_source_arithmetic_mode() {
        let lua = color_lua();
        let colors = lua.globals().get::<Table>("Color").unwrap();
        let lerp = colors.get::<crate::luau::Function>("lerp").unwrap();
        let from = 0xff65_677a_u32;
        let to = 0xff68_fa2f_u32;
        for mix in [f32::from_bits(0x3e99_9998), f32::NAN] {
            let actual = lerp
                .call::<f64>((from as f64, to as f64, mix as f64))
                .unwrap();
            assert_eq!(actual as u32, color_lerp(from, to, mix));
            if mix.is_nan() {
                assert_eq!(actual as u32, 0xffff_ffff);
            }
        }
    }
}
