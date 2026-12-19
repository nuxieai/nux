#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use primer_plan::{
    Builder, Fill, Instr, Plan, Presentation, Provides, TypeKind, Value, decode_plan, encode_plan,
};

#[test]
fn builder_string_and_shared_type_indexing_deduplicates_deterministically() {
    let mut b = Builder::new("app", "indexing", 1);

    let s0 = b.string("alpha");
    let s1 = b.string("beta");
    let s2 = b.string("alpha");
    let s3 = b.string("beta");
    assert_eq!(s0, s2);
    assert_eq!(s1, s3);
    assert_ne!(s0, s1);

    // Shared primitive/container types deduplicate cleanly.
    let n0 = b.ty(TypeKind::Number);
    let n1 = b.number();
    assert_eq!(n0, n1);

    let ln0 = b.list(n0);
    let ln1 = b.list(n1);
    assert_eq!(ln0, ln1);

    let on0 = b.optional(ln0);
    let on1 = b.optional(ln1);
    assert_eq!(on0, on1);

    // Nominal Enum and Shape types are NEVER deduplicated by structure.
    let e0 = b.enumeration(&["a", "b"]);
    let e1 = b.enumeration(&["a", "b"]);
    assert_ne!(e0, e1);

    let sh0 = b.shape(&[("x", n0)]);
    let sh1 = b.shape(&[("x", n0)]);
    assert_ne!(sh0, sh1);
}

#[test]
fn builder_constant_remains_append_only_preserving_duplicate_data_ids() {
    let mut b = Builder::new("app", "constants", 1);
    let forty_two = Value::number(42.0).unwrap();
    let same = Value::Text("same".into());

    let d0 = b.constant(forty_two.clone());
    let d1 = b.constant(forty_two.clone());
    let d2 = b.constant(same.clone());
    let d3 = b.constant(same.clone());

    assert_ne!(d0, d1, "Builder::constant must stay append-only");
    assert_ne!(d2, d3, "Builder::constant must stay append-only");
    assert_eq!(d0.0 + 1, d1.0);
    assert_eq!(d2.0 + 1, d3.0);

    let tables = b.finish();
    assert!(tables.data.len() >= 4);
    assert_eq!(tables.data[d0.0 as usize], forty_two);
    assert_eq!(tables.data[d1.0 as usize], forty_two);
    assert_eq!(tables.data[d2.0 as usize], same);
    assert_eq!(tables.data[d3.0 as usize], same);
}

#[test]
fn builder_lay_out_preserves_last_fill_wins_for_routes_and_stack_routes() {
    // 1. Classic routes (a plan with routes has no router).
    let mut b = Builder::new("app", "fills-route", 1);
    let num = b.number();
    let comp = b.component("Card");
    let p0 = b.value_prop(comp, "first", num);
    let p1 = b.value_prop(comp, "second", num);

    let route = b.route("card_route", comp, Presentation::Push);
    b.fill_value(route, p0, |e| {
        e.number(1.0);
        e.ret();
    });
    b.fill_value(route, p1, |e| {
        e.number(20.0);
        e.ret();
    });
    b.fill_value(route, p0, |e| {
        e.number(99.0);
        e.ret();
    });

    let tables = b.finish();
    let encoded = encode_plan(&tables).expect("route plan encodes cleanly");
    let loaded = Plan::load(
        decode_plan(&encoded).expect("decode route plan"),
        &Provides::default(),
    )
    .expect("route plan loads cleanly");
    let t = loaded.tables();

    let r = &t.routes[route.0 as usize];
    let route_props = &t.route_props[r.props.start as usize..(r.props.start + r.props.len) as usize];
    assert_eq!(route_props.len(), 2);
    let Fill::Value(p0_code) = route_props[0].fill else {
        panic!("expected value fill for p0");
    };
    let p0_instrs = &t.code[p0_code.start as usize..(p0_code.start + p0_code.len) as usize];
    assert!(
        p0_instrs
            .iter()
            .any(|instr| matches!(*instr, Instr::Number(n) if (n - 99.0).abs() < f64::EPSILON)),
        "route fill for prop 0 must keep last fill (99.0), got: {p0_instrs:?}"
    );

    // 2. Stack routes (plan with router).
    let mut sb = Builder::new("app", "fills-stack", 1);
    let snum = sb.number();
    let scomp = sb.component("StackCard");
    let sp0 = sb.value_prop(scomp, "first", snum);
    let sp1 = sb.value_prop(scomp, "second", snum);
    let _router = sb.router("nav");
    let sr = sb.stack_route("card_stack", "/card", &[], scomp, Presentation::Push);
    sb.stack_fill_value(sr, sp0, |e| {
        e.number(11.0);
        e.ret();
    });
    sb.stack_fill_value(sr, sp1, |e| {
        e.number(22.0);
        e.ret();
    });
    sb.stack_fill_value(sr, sp0, |e| {
        e.number(77.0);
        e.ret();
    });

    let stables = sb.finish();
    let sencoded = encode_plan(&stables).expect("stack plan encodes cleanly");
    let sloaded = Plan::load(
        decode_plan(&sencoded).expect("decode stack plan"),
        &Provides::default(),
    )
    .expect("stack plan loads cleanly");
    let st = sloaded.tables();

    let s = &st.stack_routes[sr.0 as usize];
    let stack_props = &st.stack_props[s.props.start as usize..(s.props.start + s.props.len) as usize];
    assert_eq!(stack_props.len(), 2);
    let Fill::Value(sp0_code) = stack_props[0].fill else {
        panic!("expected value fill for sp0");
    };
    let sp0_instrs = &st.code[sp0_code.start as usize..(sp0_code.start + sp0_code.len) as usize];
    assert!(
        sp0_instrs
            .iter()
            .any(|instr| matches!(*instr, Instr::Number(n) if (n - 77.0).abs() < f64::EPSILON)),
        "stack route fill for prop 0 must keep last fill (77.0), got: {sp0_instrs:?}"
    );
}
