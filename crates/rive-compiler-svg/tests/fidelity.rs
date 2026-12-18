use rive_compiler_core::RuntimeGraphPropertyValueSpec;
use rive_compiler_svg::{lower_svg_to_runtime_graph, parse_vector_icon, SvgToRiveOptions};

#[test]
fn paint_opacity_overrides_inherited_values() {
    for property in ["fill-opacity", "stroke-opacity"] {
        for (child, alpha) in [("", 128), ("inherit", 128), (".5", 128), ("1", 255)] {
            for inline in [false, true] {
                let attr = if child.is_empty() {
                    String::new()
                } else if inline {
                    format!("style='{property}:{child}'")
                } else {
                    format!("{property}='{child}'")
                };
                let svg = format!("<svg viewBox='0 0 24 24'><g {property}='.5'><rect width='16' height='16' fill='red' stroke='blue' {attr}/></g></svg>");
                let icon = parse_vector_icon(&svg, 0xff000000).unwrap();
                let color = if property == "fill-opacity" {
                    icon.shapes[0].fill.unwrap().color
                } else {
                    icon.shapes[0].stroke.unwrap().color
                };
                assert_eq!(color >> 24, alpha, "{svg}");
            }
        }
    }
}

#[test]
fn inverse_scales_preserve_stroke_width() {
    let icon = parse_vector_icon(include_str!("fixtures/inverse-scales.svg"), 0xff000000).unwrap();
    assert_eq!(icon.shapes[0].stroke.unwrap().width, 4.0);
}

#[test]
fn evenodd_remains_semantic_in_vector_and_scene() {
    let svg = include_str!("fixtures/intersecting-evenodd.svg");
    let icon = parse_vector_icon(svg, 0xff000000).unwrap();
    assert_eq!(icon.shapes[0].fill_rule, 1);
    let graph = lower_svg_to_runtime_graph(svg, SvgToRiveOptions::default()).unwrap();
    let fill = graph
        .spec
        .objects
        .iter()
        .find(|o| o.type_key == 20)
        .unwrap();
    assert_eq!(
        fill.properties.iter().find(|p| p.key == 40).unwrap().value,
        RuntimeGraphPropertyValueSpec::Uint(1)
    );
}

#[test]
fn stroke_transform_support_is_explicit_and_scale_independent() {
    for (transform, width) in [
        ("scale(3)", 6.0),
        ("rotate(90)", 2.0),
        ("scale(-1,1)", 2.0),
        ("scale(.000001)", 0.000002),
    ] {
        let svg = format!("<svg viewBox='0 0 64 64'><path transform='{transform}' d='M8 32H56' fill='none' stroke='blue' stroke-width='2'/></svg>");
        let icon = parse_vector_icon(&svg, 0).unwrap();
        assert!((icon.shapes[0].stroke.unwrap().width - width).abs() < 1e-12);
    }
    for transform in [
        "scale(2,1)",
        "skewX(20)",
        "scale(.000002,.000001)",
        "scale(0,1)",
    ] {
        let svg = format!("<svg viewBox='0 0 64 64'>\n<path transform='{transform}' d='M8 8H56V56Z' stroke='blue'/></svg>");
        assert!(matches!(
            parse_vector_icon(&svg, 0),
            Err(rive_compiler_svg::SvgToRiveError::UnsupportedFeature {
                feature: "nonuniform stroke transform",
                line: 2,
                column: 1,
                ..
            })
        ));
        assert!(parse_vector_icon(&svg.replace("stroke='blue'", "fill='blue'"), 0).is_ok());
    }
}

#[test]
fn opacity_compositing_is_not_silently_distributed() {
    for svg in [
        include_str!("fixtures/group-opacity.svg"),
        include_str!("fixtures/object-opacity.svg"),
    ] {
        assert!(matches!(
            parse_vector_icon(svg, 0),
            Err(rive_compiler_svg::SvgToRiveError::UnsupportedFeature {
                feature: "group opacity (requires compositing)"
                    | "object opacity with fill and stroke",
                ..
            })
        ));
    }
    let icon = parse_vector_icon("<svg viewBox='0 0 64 64'><g opacity='0'><rect width='32' height='32'/></g><rect width='16' height='16' opacity='.5' fill='#ff000080'/></svg>", 0).unwrap();
    assert_eq!(icon.shapes.len(), 1);
    assert_eq!(icon.shapes[0].fill.unwrap().color >> 24, 64);
}

#[test]
fn unsupported_features_report_location_without_source_payload() {
    for (attribute, feature) in [
        ("fill='url(#secret)'", "fill"),
        ("style='mask:url(#secret)'", "mask"),
        ("stroke-dasharray='1 -2'", "stroke-dasharray"),
    ] {
        let svg =
            format!("<svg viewBox='0 0 64 64'>\n<rect width='12' height='12' {attribute}/></svg>");
        let error = parse_vector_icon(&svg, 0).unwrap_err();
        assert!(
            matches!(&error, rive_compiler_svg::SvgToRiveError::UnsupportedFeature { element, feature: actual, line: 2, column: 1 } if element == "rect" && *actual == feature)
        );
        assert!(!error.to_string().contains("secret"));
    }
}

#[test]
fn cache_identity_is_deterministic_and_retires_v9_outputs() {
    let svg = include_str!("fixtures/nonzero.svg");
    let options = SvgToRiveOptions::default();
    let first = lower_svg_to_runtime_graph(svg, options.clone())
        .unwrap()
        .metadata;
    let again = lower_svg_to_runtime_graph(svg, options.clone())
        .unwrap()
        .metadata;
    assert_eq!(first.cache_key, again.cache_key);
    // Recorded v9 key for this source/options on the supported 64-bit worker host.
    assert_ne!(
        first.cache_key,
        "riv-icon-3b9ed7ce61d52d191d3643e645a7236b44e237f7bf3d9855e1b5fd7bd780bf90"
    );
    assert_ne!(first.lowerer_version, "svg-to-rive.v9");
    let recolored = lower_svg_to_runtime_graph(
        svg,
        SvgToRiveOptions {
            current_color: 0xff123456,
            ..options
        },
    )
    .unwrap();
    assert_ne!(first.cache_key, recolored.metadata.cache_key);
}

#[test]
fn svg_artwork_gradients_compile_as_native_paint() {
    let svg = r##"<svg viewBox="0 0 100 100"><defs>
      <linearGradient id="base"><stop stop-color="#ff0000"/><stop offset="100%" stop-color="#0000ff" stop-opacity=".5"/></linearGradient>
      <linearGradient id="paint" href="#base" gradientUnits="userSpaceOnUse" x1="10" x2="90" gradientTransform="translate(0 5)"/>
      <radialGradient id="radial"><stop stop-color="white"/><stop offset="1" stop-color="black"/></radialGradient>
    </defs><rect width="100" height="100" fill="url(#paint)" stroke="url(#radial)" stroke-width="4"/></svg>"##;
    let document = roxmltree::Document::parse(svg).unwrap();
    let imported =
        rive_compiler_svg::walk_editable_svg(document.root_element(), 0xff000000).unwrap();
    assert_eq!(imported.layers.len(), 1);
    let output = rive_compiler_svg::compile_svg_to_rive(svg, SvgToRiveOptions::default()).unwrap();
    let decoded =
        rive_compiler_core::decode_riv_file(&output.riv_bytes, &Default::default()).unwrap();
    assert!(decoded.objects.iter().any(|o| o.type_key == 22));
    assert!(decoded.objects.iter().any(|o| o.type_key == 17));
    assert_eq!(
        decoded.objects.iter().filter(|o| o.type_key == 19).count(),
        4
    );
}

#[test]
fn gradient_affine_coordinates_and_spread_match_svg_scalar_fields() {
    let svg = r##"<svg viewBox="0 0 200 200"><defs><linearGradient id="ink" gradientUnits="userSpaceOnUse" x2="100" y2="100"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect width="100" height="100" transform="scale(2 1)" fill="url(#ink)"/></svg>"##;
    let graph = lower_svg_to_runtime_graph(svg, Default::default()).unwrap();
    let gradient = graph
        .spec
        .objects
        .iter()
        .find(|o| o.type_key == 22)
        .unwrap();
    // t=(x/2+y)/200, so the transformed gradient vector is (80,160).
    for (key, expected) in [(34, 80.0), (35, 160.0)] {
        assert_eq!(
            gradient
                .properties
                .iter()
                .find(|p| p.key == key)
                .unwrap()
                .value,
            RuntimeGraphPropertyValueSpec::Double(expected)
        );
    }
    for spread in ["repeat", "reflect"] {
        let svg = format!(
            r##"<svg viewBox="-10 0 40 20"><defs><linearGradient id="ink" gradientUnits="userSpaceOnUse" x2="10" spreadMethod="{spread}"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect x="-10" y="5" width="40" height="10" fill="url(#ink)"/></svg>"##
        );
        let graph = lower_svg_to_runtime_graph(&svg, Default::default()).unwrap();
        let gradient = graph
            .spec
            .objects
            .iter()
            .find(|o| o.type_key == 22)
            .unwrap();
        assert_eq!(
            gradient
                .properties
                .iter()
                .find(|p| p.key == 42)
                .unwrap()
                .value,
            RuntimeGraphPropertyValueSpec::Double(0.0)
        );
        assert_eq!(
            gradient
                .properties
                .iter()
                .find(|p| p.key == 34)
                .unwrap()
                .value,
            RuntimeGraphPropertyValueSpec::Double(40.0)
        );
        assert_eq!(
            graph
                .spec
                .objects
                .iter()
                .filter(|o| o.type_key == 19)
                .count(),
            8
        );
    }
}

#[test]
fn real_export_and_local_use_artwork_import_without_images() {
    for svg in [
        include_str!("fixtures/nuxie-logo.svg"),
        include_str!("fixtures/filled-star-use.svg"),
    ] {
        let document = roxmltree::Document::parse(svg).unwrap();
        rive_compiler_svg::walk_editable_svg(document.root_element(), 0xff000000).unwrap();
        let graph = lower_svg_to_runtime_graph(svg, Default::default()).unwrap();
        assert!(graph.metadata.shape_count >= 2);
        assert!(!graph.spec.objects.iter().any(|o| o.type_key == 100));
    }
}

#[test]
fn xml_stylesheet_artwork_uses_the_same_presentation_cascade() {
    let document = roxmltree::Document::parse(r##"<svg viewBox="0 0 20 20"><style>.ink { fill: red; } #mark { fill: blue; }</style><rect id="mark" class="ink" width="20" height="20"/></svg>"##).unwrap();
    let imported =
        rive_compiler_svg::walk_editable_svg(document.root_element(), 0xff000000).unwrap();
    assert_eq!(
        imported.layers[0]
            .shape
            .as_ref()
            .unwrap()
            .fill
            .unwrap()
            .color,
        0xff0000ff
    );
}

#[test]
fn native_svg_clip_references_use_artboard_local_shape_ids() {
    let svg="<svg viewBox='0 0 100 100'><defs><clipPath id='cut'><circle cx='50' cy='50' r='30'/></clipPath></defs><rect width='100' height='100' fill='red' clip-path='url(#cut)'/></svg>";
    let output = rive_compiler_svg::compile_svg_to_rive(svg, Default::default()).unwrap();
    let decoded =
        rive_compiler_core::decode_riv_file(&output.riv_bytes, &Default::default()).unwrap();
    let clip = decoded.objects.iter().find(|o| o.type_key == 42).unwrap();
    let source = clip.properties.iter().find(|p| p.key == 92).unwrap();
    let rive_compiler_core::DecodedRuntimePropertyValue::Uint(id) = source.value else {
        panic!("clip source is an id")
    };
    assert!(id > 0);
    assert_eq!(decoded.objects[id as usize + 1].type_key, 3);
}

#[test]
fn svg_dashes_keep_native_curve_handles_and_reset_each_subpath() {
    let svg="<svg viewBox='0 0 120 100'><path d='M10 20H110 M10 40H110' fill='none' stroke='red' stroke-width='4' stroke-dasharray='10 5' stroke-dashoffset='2' stroke-miterlimit='4'/></svg>";
    let icon = parse_vector_icon(svg, 0).unwrap();
    let paths = icon.shapes[0].stroke_contours.as_ref().unwrap();
    assert_eq!(paths.len(), 14);
    assert_eq!(paths[0].vertices[0].x, 10.0);
    assert_eq!(paths[0].vertices[1].x, 18.0);
    assert_eq!(paths[7].vertices[0].x, 10.0);
    assert_eq!(paths[7].vertices[1].x, 18.0);
    let svg="<svg viewBox='0 0 100 100'><path d='M0 0 C0 100 100 100 100 0' fill='none' stroke='red' stroke-dasharray='20 10 5' stroke-dashoffset='-5'/></svg>";
    let icon = parse_vector_icon(svg, 0).unwrap();
    let paths = icon.shapes[0].stroke_contours.as_ref().unwrap();
    assert!(paths.len() > 2);
    assert!(paths
        .iter()
        .flat_map(|p| &p.vertices)
        .any(|v| v.in_distance > 0.0 || v.out_distance > 0.0));
    rive_compiler_svg::compile_svg_to_rive(svg, Default::default()).unwrap();
}

#[test]
fn a_css_size_in_the_root_style_needs_a_caller_that_resolves_it() {
    // Only `walk_editable_svg_sized` applies a CSS size. Without it the size
    // would be dropped and the drawing drawn at the wrong size, so the
    // unsized walk and the icon import refuse it.
    let svg = r#"<svg viewBox="0 0 20 20" style="width:40px;height:20px"><style>rect{fill:red}</style><rect width="20" height="20"/></svg>"#;
    let document = roxmltree::Document::parse(svg).unwrap();
    assert!(rive_compiler_svg::walk_editable_svg(document.root_element(), 0xff000000).is_err());
    assert!(parse_vector_icon(svg, 0xff000000).is_err());
    let size = rive_compiler_svg::SvgCssSize {
        width: Some(40.0),
        height: Some(20.0),
        ..Default::default()
    };
    let sized =
        rive_compiler_svg::walk_editable_svg_sized(document.root_element(), 0xff000000, false, size)
            .unwrap();
    assert_eq!((sized.width, sized.height), (40.0, 20.0));
}

/// Each fill and stroke paint says whether it is the current color the
/// parse was given: `currentColor` under no `color` but `currentColor`.
/// A color written out, or a `currentColor` under a `color` written out,
/// is not, though the color may be the same. The marked paint keeps its
/// opacity in its color, as every paint does.
///
/// Oracle: each drawing's own attributes.
#[test]
fn a_paint_says_whether_it_is_the_current_color() {
    let paints = |body: &str| -> Vec<(Option<(u32, bool)>, Option<(u32, bool)>)> {
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'>{body}</svg>");
        parse_vector_icon(&svg, 0xff11_2233)
            .unwrap()
            .shapes
            .iter()
            .map(|shape| {
                (
                    shape.fill.map(|paint| (paint.color, paint.current_color)),
                    shape.stroke.map(|stroke| (stroke.color, stroke.current_color)),
                )
            })
            .collect()
    };
    let current = 0xff11_2233;
    assert_eq!(paints("<path fill='currentColor' d='M0 0h8v8z'/>"), [(Some((current, true)), None)]);
    assert_eq!(
        paints("<path fill='none' stroke='currentColor' stroke-width='2' d='M2 2L22 22'/>"),
        [(None, Some((current, true)))]
    );
    assert_eq!(
        paints("<path fill='#112233' stroke='currentColor' d='M0 0h8v8z'/>"),
        [(Some((current, false)), Some((current, true)))]
    );
    assert_eq!(paints("<g color='#112233'><path fill='currentColor' d='M0 0h8v8z'/></g>"), [(Some((current, false)), None)]);
    assert_eq!(paints("<g color='currentColor'><path fill='currentColor' d='M0 0h8v8z'/></g>"), [(Some((current, true)), None)]);
    assert_eq!(
        paints("<path fill='currentColor' fill-opacity='.5' d='M0 0h8v8z'/>"),
        [(Some((0x8011_2233, true)), None)]
    );
    // A shape with no fill named draws in black, written out.
    assert_eq!(paints("<path d='M0 0h8v8z'/>"), [(Some((0xff00_0000, false)), None)]);
}

#[test]
fn uncapped_walk_draws_past_the_import_caps() {
    use rive_compiler_svg::{walk_editable_svg, walk_editable_svg_with, SvgUnsupported, WalkOptions};
    let deep = format!(
        "<svg viewBox='0 0 24 24'>{}<rect width='4' height='4'/>{}</svg>",
        "<g>".repeat(70),
        "</g>".repeat(70)
    );
    let points: Vec<String> = (0..5000).map(|i| format!("{},{}", i % 24, (i * 7) % 24)).collect();
    let dense = format!("<svg viewBox='0 0 24 24'><polygon points='{}'/></svg>", points.join(" "));
    let wide = "<svg viewBox='0 0 40000 10'><rect width='40000' height='10'/></svg>".to_string();
    for (svg, refused) in [
        (deep, SvgUnsupported::Complexity),
        (dense, SvgUnsupported::PathComplexity),
        (wide, SvgUnsupported::TooLarge),
    ] {
        let document = roxmltree::Document::parse(&svg).unwrap();
        let root = document.root_element();
        assert_eq!(walk_editable_svg(root, 0xff000000).unwrap_err().what, refused);
        let options = WalkOptions { capped: false, ..WalkOptions::default() };
        let artwork = walk_editable_svg_with(root, 0xff000000, false, None, options).unwrap();
        assert!(!artwork.layers.is_empty());
    }
}

#[test]
fn uncapped_dashes_are_held_to_the_work_the_caller_gives() {
    use rive_compiler_svg::{walk_editable_svg, walk_editable_svg_with, SvgUnsupported, WalkOptions};
    // 1500 dashes and 1500 gaps, past the import's 1024 dashes.
    let svg = "<svg viewBox='0 0 3000 10'><path d='M0 5 H3000' stroke='#000' stroke-dasharray='1 1'/></svg>";
    let document = roxmltree::Document::parse(svg).unwrap();
    let root = document.root_element();
    assert_eq!(walk_editable_svg(root, 0xff000000).unwrap_err().what, SvgUnsupported::PathComplexity);
    let drawn = |work| walk_editable_svg_with(root, 0xff000000, false, None, WalkOptions { capped: false, work, ..WalkOptions::default() });
    let artwork = drawn(1 << 20).unwrap();
    let shape = artwork.layers[0].shape.as_ref().unwrap();
    let dashes = shape.stroke_contours.as_ref().unwrap();
    assert_eq!(dashes.len(), 1500);
    let vertices: usize = dashes.iter().map(|dash| dash.vertices.len()).sum();
    assert_eq!(artwork.work, "1 1".len() + "0".len() + 3000 + vertices, "a unit for each byte of the pattern and offset, each dash and gap, and each vertex");
    // A dash or gap is a unit and each vertex another: too little work
    // given is refused, never drawn short.
    assert_eq!(drawn(3000).unwrap_err().what, SvgUnsupported::PathComplexity);
    // A pattern past the import's 4096 lengths is read whole.
    let lengths = vec!["1"; 5000].join(" ");
    let long = format!("<svg viewBox='0 0 3000 10'><path d='M0 5 H3000' stroke='#000' stroke-dasharray='{lengths}'/></svg>");
    let document = roxmltree::Document::parse(&long).unwrap();
    let root = document.root_element();
    assert_eq!(walk_editable_svg(root, 0xff000000).unwrap_err().what, SvgUnsupported::DashArray);
    let options = WalkOptions { capped: false, work: 1 << 20, ..WalkOptions::default() };
    let artwork = walk_editable_svg_with(root, 0xff000000, false, None, options).unwrap();
    assert_eq!(artwork.layers[0].shape.as_ref().unwrap().stroke_contours.as_ref().unwrap().len(), 1500);
    // A path of many short segments is dashed in work linear in its
    // segments and dashes: each dash reads on from where the last ended.
    // Reading each from the start would visit five billion segments.
    let steps: String = (0..100000).map(|_| "h1").collect();
    let stepped = format!("<svg viewBox='0 0 100000 10'><path d='M0 5 {steps}' stroke='#000' stroke-dasharray='1 1'/></svg>");
    let document = roxmltree::Document::parse(&stepped).unwrap();
    let root = document.root_element();
    let started = std::time::Instant::now();
    let artwork = walk_editable_svg_with(root, 0xff000000, false, None, options).unwrap();
    assert_eq!(artwork.layers[0].shape.as_ref().unwrap().stroke_contours.as_ref().unwrap().len(), 50000);
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
    // Many subpaths under a long pattern with an offset near its end:
    // where each subpath starts in the pattern is found once for the
    // shape. Finding it again for each would step 1.6 billion times.
    let subpaths: String = (0..40000).map(|i| format!("M0 {i} h1")).collect();
    let lengths = vec!["1"; 40000].join(" ");
    let offset = format!("<svg viewBox='0 0 2 40000'><path d='{subpaths}' stroke='#000' stroke-dasharray='{lengths}' stroke-dashoffset='39999'/></svg>");
    let document = roxmltree::Document::parse(&offset).unwrap();
    let root = document.root_element();
    let started = std::time::Instant::now();
    let options = WalkOptions { capped: false, work: 1 << 22, ..WalkOptions::default() };
    walk_editable_svg_with(root, 0xff000000, false, None, options).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
}
