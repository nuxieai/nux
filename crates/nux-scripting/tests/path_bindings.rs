#![cfg(feature = "luau-host")]

use nux_scripting::vm::ScriptVm;

fn rive_vm() -> ScriptVm {
    let vm = ScriptVm::new();
    vm.install_rive_globals().unwrap();
    vm
}

#[test]
fn path_exposes_raw_verbs_as_one_based_commands() {
    let vm = rive_vm();

    let values: (
        i64,
        String,
        i64,
        String,
        i64,
        String,
        i64,
        String,
        i64,
        String,
        i64,
    ) = vm
        .eval(
            r#"
            local path = Path.new()
            path:moveTo(Vector(1, 2))
            path:lineTo(Vector(3, 4))
            path:quadTo(Vector(5, 6), Vector(7, 8))
            path:cubicTo(Vector(9, 10), Vector(11, 12), Vector(13, 14))
            path:close()
            return #path,
                path[1].type, #path[1],
                path[2].type, #path[2],
                path[3].type, #path[3],
                path[4].type, #path[4],
                path[5].type, #path[5]
            "#,
        )
        .unwrap();

    assert_eq!(
        values,
        (
            5,
            "moveTo".to_owned(),
            1,
            "lineTo".to_owned(),
            1,
            "quadTo".to_owned(),
            2,
            "cubicTo".to_owned(),
            3,
            "close".to_owned(),
            0,
        )
    );
}

#[test]
fn path_commands_preserve_raw_quad_and_cubic_point_order() {
    let vm = rive_vm();

    let values: (f64, f64, f64, f64, f64, f64, f64, f64, f64, f64) = vm
        .eval(
            r#"
            local path = Path.new()
            path:moveTo(Vector(1, 2))
            path:quadTo(Vector(3, 4), Vector(5, 6))
            path:cubicTo(Vector(7, 8), Vector(9, 10), Vector(11, 12))
            local quad = path[2]
            local cubic = path[3]
            return quad[1].x, quad[1].y, quad[2].x, quad[2].y,
                cubic[1].x, cubic[1].y, cubic[2].x, cubic[2].y,
                cubic[3].x, cubic[3].y
            "#,
        )
        .unwrap();

    assert_eq!(
        values,
        (3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0)
    );
}

#[test]
fn path_indexing_matches_cpp_out_of_range_behavior_and_keeps_methods() {
    let vm = rive_vm();

    let values: (String, i64, bool, bool, bool, i64) = vm
        .eval(
            r#"
            local path = Path.new()
            path:moveTo(Vector(1, 2))
            local absent = path[100]
            local command = path[1]
            local unknownPropertyOk = pcall(function()
                return command.points
            end)
            path:reset()
            return absent.type, #absent, command[0] == nil,
                command[2] == nil, unknownPropertyOk, #path
            "#,
        )
        .unwrap();

    assert_eq!(values, ("none".to_owned(), 0, true, true, false, 0));
}
mod support;
use support::ScriptVmSourceTestExt as _;

#[test]
fn path_add_self_matches_upstream_raw_path_self_append() {
    let vm = rive_vm();
    let exact: bool = vm
        .eval(
            r#"
        local path = Path.new()
        path:moveTo(Vector(1, 2))
        path:lineTo(Vector(3, 4))
        path:close()
        path:add(path)
        assert(#path == 6)
        assert(path[4].type == "moveTo")
        assert(path[4][1].x == 1 and path[4][1].y == 2)
        assert(path[5][1].x == 3 and path[5][1].y == 4)
        path:add(path, Mat2D.values(1, 0, 0, 1, 10, 20))
        assert(#path == 12)
        assert(path[7][1].x == 11 and path[7][1].y == 22)
        assert(path[11][1].x == 13 and path[11][1].y == 24)
        assert(path[10].type == "moveTo")
        return true
    "#,
        )
        .unwrap();
    assert!(exact);
}

#[test]
fn contour_iterator_owns_its_source_across_path_mutation_and_collection() {
    let vm = rive_vm();
    vm.eval::<()>(
        r#"
        local path = Path.new()
        path:moveTo(Vector(0, 0))
        path:lineTo(Vector(3, 4))
        path:moveTo(Vector(10, 20))
        path:lineTo(Vector(10, 30))
        contourSnapshot = path:contours()
        -- The second contour has not been measured yet. Upstream's
        -- RefCntContourMeasureIter owns a copy, not a view of this path.
        path:reset()
        path:moveTo(Vector(100, 100))
        path:lineTo(Vector(200, 100))
        "#,
    )
    .unwrap();
    vm.lua().gc_collect().unwrap();
    vm.lua().gc_collect().unwrap();

    let actual: (f64, f64, bool, f64, f64, f64, f64) = vm
        .eval(
            r#"
            local second = contourSnapshot.next
            local position, tangent = second:positionAndTangent(5)
            return contourSnapshot.length, second.length, second.next == nil,
                position.x, position.y, tangent.x, tangent.y
            "#,
        )
        .unwrap();
    assert_eq!(actual, (5.0, 10.0, true, 10.0, 25.0, 0.0, 1.0));
}
