// Shared compatibility facade for renderer bindings plus the Lua Gradient
// binding, whose upstream row is outside owner-split cluster C4.
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{Error, Loan, reborrow_loan, with_lent_vm_result};
use nux_render_api::{ColorInt, RenderShader};

use super::host_memory_budget::{HostMemoryCharge, bytes_of, grown_capacity};
use super::non_finite::report_non_finite_vm;
use super::userdata_tags::{self, get_arg};

pub(super) use super::lua_path::call_path_effect_update;
pub(crate) use super::lua_renderer_library::RendererBindings;

impl RendererBindings {
    pub(super) fn install_gradient_vm(&self, vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
        ensure_gradient_tag(vm)?;
        userdata_tags::install_global_table(
            vm,
            "Gradient",
            &[("linear", gradient_linear), ("radial", gradient_radial)],
            true,
            true,
        )
    }
}

enum GradientKind {
    Linear { from: [f32; 3], to: [f32; 3] },
    Radial { center: [f32; 3], radius: f32 },
}

#[inline(never)]
fn gradient_common(
    ctx: &mut HostCtx<'_>,
    kind: GradientKind,
) -> std::result::Result<usize, HostError> {
    let stops = ctx.get::<vm::Table>(3)?;
    let bindings = crate::luau::facade_app_data::<RendererBindings>(ctx).unwrap_or_default();
    let (vm, mut loan) = ctx.vm_and_loan();
    let (colors, positions, charge) = gradient_stops_vm(vm, &mut loan, &stops)?;
    let (call_name, non_finite) = match kind {
        GradientKind::Linear { from, to } => (
            "Gradient.linear",
            non_finite_gradient(
                &[
                    ("from", from[0]),
                    ("from", from[1]),
                    ("to", to[0]),
                    ("to", to[1]),
                ],
                &positions,
            ),
        ),
        GradientKind::Radial { center, radius } => (
            "Gradient.radial",
            non_finite_gradient(
                &[
                    ("center", center[0]),
                    ("center", center[1]),
                    ("radius", radius),
                ],
                &positions,
            ),
        ),
    };
    let is_non_finite = non_finite.is_some();
    let shader = with_lent_vm_result(vm, || {
        bindings
            .with_factory(|factory| {
                Ok(match kind {
                    GradientKind::Linear { from, to } => {
                        if is_non_finite {
                            factory.make_linear_gradient(
                                0.0,
                                0.0,
                                1.0,
                                0.0,
                                &TRANSPARENT_COLORS,
                                &TRANSPARENT_POSITIONS,
                            )
                        } else {
                            factory.make_linear_gradient(
                                from[0], from[1], to[0], to[1], &colors, &positions,
                            )
                        }
                    }
                    GradientKind::Radial { center, radius } => {
                        if is_non_finite {
                            factory.make_radial_gradient(
                                0.0,
                                0.0,
                                1.0,
                                &TRANSPARENT_COLORS,
                                &TRANSPARENT_POSITIONS,
                            )
                        } else {
                            factory.make_radial_gradient(
                                center[0], center[1], radius, &colors, &positions,
                            )
                        }
                    }
                })
            })
            .map_err(Error::into_host)
    })?;
    if let Some(what) = non_finite
        && let Err(err) = report_non_finite_vm(vm, call_name, "draws nothing", &what)
    {
        let _ = with_lent_vm_result(vm, move || {
            drop(shader);
            Ok(())
        });
        return Err(err);
    }
    push_gradient(
        ctx,
        ScriptedGradient {
            shader: Rc::from(shader),
            _charge: Rc::new(charge),
        },
    )?;
    Ok(1)
}

fn gradient_linear(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let from = ctx.get::<[f32; 3]>(1)?;
    let to = ctx.get::<[f32; 3]>(2)?;
    gradient_common(ctx, GradientKind::Linear { from, to })
}

fn gradient_radial(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let center = ctx.get::<[f32; 3]>(1)?;
    let radius = get_arg::<f32>(ctx, 2)?;
    gradient_common(ctx, GradientKind::Radial { center, radius })
}

/// A gradient and the charge for the stops its shader keeps, shared by every
/// paint the gradient is set on.
#[derive(Clone)]
pub(super) struct ScriptedGradient {
    pub(super) shader: Rc<dyn RenderShader>,
    /// Kept for its refund on drop.
    _charge: Rc<HostMemoryCharge>,
}

impl ScriptedGradient {
    #[inline]
    pub(super) fn charge_bytes(&self) -> usize {
        self._charge.bytes()
    }

    #[inline]
    pub(super) fn budget_has_pool_headroom(&self) -> bool {
        self._charge.budget_has_pool_headroom()
    }
}

/// The stops of the gradient that stands in for one made with a number
/// that is not finite: a definition every factory accepts, which shows
/// nothing wherever it is drawn.
const TRANSPARENT_COLORS: [ColorInt; 2] = [0, 0];
const TRANSPARENT_POSITIONS: [f32; 2] = [0.0, 1.0];

/// Names the first number a gradient was made from that is not finite:
/// one of `values`, or a stop's position.
fn non_finite_gradient(values: &[(&str, f32)], positions: &[f32]) -> Option<String> {
    if let Some((name, value)) = values.iter().find(|(_, value)| !value.is_finite()) {
        return Some(format!("its {name} ({value})"));
    }
    positions
        .iter()
        .enumerate()
        .find(|(_, position)| !position.is_finite())
        .map(|(index, position)| {
            format!("its stop {} position ({position})", index.saturating_add(1))
        })
}

pub(super) const GRADIENT_USERDATA_TAG: u8 = userdata_tags::GRADIENT;

struct GradientTagInstalled;

pub(super) fn ensure_gradient_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<GradientTagInstalled>().is_some() {
        return Ok(());
    }
    userdata_tags::install_marker_tag(vm, GRADIENT_USERDATA_TAG)?;
    vm.set_app_data(GradientTagInstalled);
    Ok(())
}

pub(super) fn push_gradient(
    ctx: &mut HostCtx<'_>,
    gradient: ScriptedGradient,
) -> std::result::Result<(), HostError> {
    ensure_gradient_tag(ctx)?;
    let ud = userdata_tags::create_tagged_userdata(ctx, gradient, GRADIENT_USERDATA_TAG)?;
    ctx.push(ud)
}

/// What a shader of `stops` stops keeps: a color and a position per stop.
fn gradient_bytes(stops: usize) -> usize {
    bytes_of::<ColorInt>(stops).saturating_add(bytes_of::<f32>(stops))
}

/// The stops of a gradient, charged before they are read; an `__index` a
/// stop runs gets the loan of the call that made the gradient.
fn gradient_stops_vm(
    vm: &mut vm::Vm,
    loan: &mut Loan<'_>,
    stops: &vm::Table,
) -> std::result::Result<(Vec<ColorInt>, Vec<f32>, HostMemoryCharge), HostError> {
    let capacity = stops.raw_len(vm)?;
    let mut charge =
        HostMemoryCharge::for_vm(vm, gradient_bytes(capacity)).map_err(Error::into_host)?;
    let mut colors = Vec::with_capacity(capacity);
    let mut positions = Vec::with_capacity(capacity);
    for index in 1_i64.. {
        let vm::Value::Table(stop) = stops.raw_get::<_, vm::Value>(vm, index)? else {
            break;
        };
        // A stop's `__index` may have added stops past the length read
        // above: what the vectors grow to is charged before they grow.
        charge
            .reserve_to(gradient_bytes(grown_capacity(
                colors.capacity(),
                colors.len(),
                1,
            )))
            .map_err(Error::into_host)?;
        let position: vm::Value =
            userdata_tags::table_get_lent(&stop, vm, reborrow_loan(loan), "position")?;
        positions.push(userdata_tags::from_vm_arg::<f32>(vm, position)?);
        let color: vm::Value =
            userdata_tags::table_get_lent(&stop, vm, reborrow_loan(loan), "color")?;
        colors.push(super::lua_color::required_unsigned_vm(
            vm,
            Some(&color),
            "gradient stop color",
        )?);
    }
    Ok((colors, positions, charge))
}

#[cfg(all(test, feature = "compiler"))]
mod upstream_gradient_tests {
    use super::ScriptedGradient;
    use crate::luau::AnyUserData;
    use crate::vm::ScriptVm;
    use nux_render_api::{NullFactory, PersistentFactory};

    // tests/unit_tests/runtime/scripting/scripting_gradient_test.cpp, 36780f92.
    #[test]
    fn gradient_takes_more_stops_than_the_lua_c_stack_limit() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let gradient: AnyUserData = vm
            .eval(
                r#"local stops = {}
for i = 1, 9000 do
  stops[i] = { position = i / 9000, color = Color.rgba(255, 0, 0, 255) }
end
return Gradient.linear(Vector.xy(), Vector.xy(10, 0), stops)"#,
            )
            .unwrap();
        assert!(gradient.is::<ScriptedGradient>());
    }

    #[test]
    fn gradient_stop_position_uses_facade_numeric_coercion() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let (linear_ok, radial_ok, linear_nul_ok, radial_nul_ok): (bool, bool, bool, bool) = vm
            .eval(
                r#"
                local good_stops = {
                    { position = "0.25\u{00A0}", color = Color.rgba(255, 0, 0, 255) },
                    { position = "\u{00A0}0.75", color = Color.rgba(0, 0, 255, 255) },
                }
                local bad_stops = {
                    { position = "0.25\0trailing", color = Color.rgba(255, 0, 0, 255) },
                }
                local linear_ok = pcall(Gradient.linear, Vector.xy(), Vector.xy(10, 0), good_stops)
                local radial_ok = pcall(Gradient.radial, Vector.xy(), 10, good_stops)
                local linear_nul_ok = pcall(Gradient.linear, Vector.xy(), Vector.xy(10, 0), bad_stops)
                local radial_nul_ok = pcall(Gradient.radial, Vector.xy(), 10, bad_stops)
                return linear_ok, radial_ok, linear_nul_ok, radial_nul_ok
                "#,
            )
            .unwrap();
        assert!(
            linear_ok,
            "Unicode-padded stop position should be accepted by Gradient.linear"
        );
        assert!(
            radial_ok,
            "Unicode-padded stop position should be accepted by Gradient.radial"
        );
        assert!(
            !linear_nul_ok,
            "NUL-suffixed stop position must be rejected by Gradient.linear"
        );
        assert!(
            !radial_nul_ok,
            "NUL-suffixed stop position must be rejected by Gradient.radial"
        );
    }
}
