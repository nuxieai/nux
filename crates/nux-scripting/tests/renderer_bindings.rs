#![cfg(feature = "luau-host")]

use nux_render_api::{PersistentFactory, RecordingFactory};
use nux_scripting::{NoopScriptHost, ScriptInstance};
use nux_scripting::vm::ScriptVm;

#[test]
fn scripted_draw_can_emit_renderer_path_calls() {
    let vm = ScriptVm::new();
    let mut factory = PersistentFactory::new(RecordingFactory::new());
    vm.install_render_factory(&mut factory).unwrap();
    vm.install_rive_globals().unwrap();
    let chunk = vm
        .load(
            "scripted-draw",
            "return function(_)\n\
                 return {\n\
                   draw = function(self, renderer)\n\
                     renderer:save()\n\
                     renderer:transform(Mat2D.withTranslation(3, 4))\n\
                     local path = Path.new()\n\
                     path:moveTo(Vector(0, 0))\n\
                     path:lineTo(Vector(10, 0))\n\
                     path:lineTo(Vector(10, 20))\n\
                     path:close()\n\
                     local paint = Paint.with({ color = 0xffff0000 })\n\
                     renderer:drawPath(path, paint)\n\
                   end,\n\
                 }\n\
               end",
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let table: nux_scripting::luau::Table =
        generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance = vm.script_instance_from_table(table);
    let mut host = NoopScriptHost;

    let mut renderer = factory.borrow().make_renderer();
    factory.borrow_mut().add_sample(0.0);
    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();
    factory.borrow_mut().add_frame();

    let stream = factory.borrow().stream();
    assert!(
        stream.contains("save\ntransform matrix=[1,0,0,1,3,4]\n"),
        "{stream}"
    );
    assert!(
        stream.contains("makeRenderPaint {id=1,style=fill,color=0xff000000"),
        "{stream}"
    );
    assert!(
        stream.contains(
            "drawPath path={id=1,fillRule=2,path={verbs=[move,line,line,close],points=[(0,0),(10,0),(10,20)]}} paint={id=1,style=fill,color=0xffff0000"
        ),
        "{stream}"
    );
    assert!(stream.contains("restore\nframe\n"), "{stream}");
}

#[test]
fn scripted_mat2d_multiplication_matches_rive_composition_order() {
    let vm = ScriptVm::new();
    vm.install_rive_globals().unwrap();
    let chunk = vm
        .load(
            "scripted-mat2d-multiply",
            "return function(_)\n\
                 local matrix = Mat2D.withTranslation(3, 4) * Mat2D.withScale(2, 5)\n\
                 return { xx = matrix.xx, yy = matrix.yy, tx = matrix.tx, ty = matrix.ty }\n\
               end",
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let result: nux_scripting::luau::Table =
        generator.call(nux_scripting::luau::Value::Nil).unwrap();

    assert_eq!(result.get::<f32>("xx").unwrap(), 2.0);
    assert_eq!(result.get::<f32>("yy").unwrap(), 5.0);
    assert_eq!(result.get::<f32>("tx").unwrap(), 3.0);
    assert_eq!(result.get::<f32>("ty").unwrap(), 4.0);
}

#[test]
fn scripted_draw_can_allocate_and_apply_gradients() {
    let vm = ScriptVm::new();
    let mut factory = PersistentFactory::new(RecordingFactory::new());
    vm.install_render_factory(&mut factory).unwrap();
    vm.install_rive_globals().unwrap();
    let chunk = vm
        .load(
            "scripted-gradient",
            "return function(_)\n\
                 return {\n\
                   draw = function(self, renderer)\n\
                     local path = Path.new()\n\
                     path:moveTo(Vector(0, 0))\n\
                     path:lineTo(Vector(10, 0))\n\
                     local gradient = Gradient.linear(\n\
                       Vector(1, 2), Vector(3, 4),\n\
                       { { position = 0, color = 0xff000000 },\n\
                         { position = 1, color = 0xffffffff } })\n\
                     local paint = Paint.with({ gradient = gradient })\n\
                     local retained = paint.gradient\n\
                     paint.gradient = nil\n\
                     paint.gradient = retained\n\
                     renderer:drawPath(path, paint)\n\
                   end,\n\
                 }\n\
               end",
        )
        .unwrap();
    let generator: nux_scripting::luau::Function = chunk.call(()).unwrap();
    let table: nux_scripting::luau::Table =
        generator.call(nux_scripting::luau::Value::Nil).unwrap();
    let mut instance = vm.script_instance_from_table(table);
    let mut host = NoopScriptHost;
    let mut renderer = factory.borrow().make_renderer();

    instance
        .call_draw(&mut factory, &mut renderer, &mut host)
        .unwrap();

    let stream = factory.borrow().stream();
    assert!(
        stream.contains(
            "makeLinearGradient id=1 start=(1,2) end=(3,4) stops=[{color=0xff000000,stop=0},{color=0xffffffff,stop=1}]"
        ),
        "{stream}"
    );
    assert!(stream.contains("shader=1"), "{stream}");
}

#[test]
fn gradient_stops_end_at_the_first_non_table_and_wrap_unsigned_colors() {
    let vm = ScriptVm::new();
    let mut factory = PersistentFactory::new(RecordingFactory::new());
    vm.install_render_factory(&mut factory).unwrap();
    vm.install_rive_globals().unwrap();

    vm.eval::<()>(
        "Gradient.linear(\n\
             Vector(0, 0), Vector(10, 0),\n\
             { { position = '0.25', color = -1 }, false,\n\
               { position = 1, color = 0xff000000 } })",
    )
    .expect("the pinned stop parser accepts the valid prefix");

    let stream = factory.borrow().stream();
    assert!(
        stream.contains(
            "makeLinearGradient id=1 start=(0,0) end=(10,0) stops=[{color=0xffffffff,stop=0.25}]"
        ),
        "{stream}"
    );
}
mod support;
use support::ScriptVmSourceTestExt as _;
