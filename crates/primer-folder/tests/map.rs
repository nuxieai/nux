//! The editor's map of folders the compiler builds ([`primer_compile::map`]),
//! held to the reader and to the views.
//!
//! Every folder of the compiler's fixtures that builds: each element a
//! view draws, as the reader reads the files, has one row, and every
//! extent the map gives is one the reader gave a node of the kind it
//! names. Each element that is an object of the plan is at the box the
//! views' address table names for that object. Stillwater's rows and a
//! small folder's say where each value comes from as written out here by
//! hand.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::PathBuf;

use primer_compile::map::{ArgumentOrigin, ArgumentType, Extent, Map, MapComponent, MapElement, MapVersions, Origin, WordsOrigin};
use primer_compile::syntax::{self as syn, Pos, Span};
use primer_folder::{Built, Compiled, Folder, ROOT, compile};
use primer_plan::{Plan, PlanKind, Provides, Tables, decode_plan};

/// The compiler's fixtures, beside this crate.
fn fixtures() -> PathBuf {
    let crate_dir = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    crate_dir.parent().expect("the folder of the crates").join("primer-compile/fixtures")
}

/// Every `.pr` file of the fixture folder `name`, by its path in the
/// folder, in the order of the paths.
fn folder(name: &str) -> Vec<(String, String)> {
    let at = fixtures().join(name);
    let mut files: Vec<(String, String)> = fs::read_dir(&at)
        .unwrap_or_else(|error| panic!("{}: {error}", at.display()))
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
        .filter(|path| path.ends_with(".pr"))
        .map(|path| {
            let text = fs::read_to_string(at.join(&path)).expect("a file");
            (path, text)
        })
        .collect();
    files.sort();
    files
}

fn built(files: &[(&str, &str)]) -> Option<Built> {
    match compile(&Folder { root: ROOT, header: primer_folder::header("map"), files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => Some(built),
        Compiled::Refused(_) => None,
    }
}

/// What the reader gives of one file: each node of each kind the map
/// names, by its span.
#[derive(Default)]
struct Written {
    components: HashSet<Span>,
    /// Each element and use of a view.
    elements: HashSet<Span>,
    /// Each element a view draws: no use of a component, and no part of
    /// an `svg`'s drawing.
    drawn: Vec<Span>,
    /// Each `for` of a view.
    fors: HashSet<Span>,
    /// Each value written after a tag, as an attribute or as an argument,
    /// on a view's element or in a style.
    values: HashSet<Span>,
    /// Each argument's value on a use.
    arguments: HashSet<Span>,
    /// Each line of a style.
    members: HashSet<Span>,
    /// Each color of a theme.
    entries: HashSet<Span>,
}

/// The names a file declares as components, and that its `use` lines
/// bring in.
fn component_names(files: &[(String, String)]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for (_, text) in files {
        let read = primer_compile::read(text);
        for declaration in &read.file.declarations {
            if let syn::Declaration::Component(component) = declaration {
                names.insert(component.name.text.clone());
            }
        }
        for used in &read.file.uses {
            names.extend(used.names.iter().map(|name| name.local().text.clone()));
        }
    }
    names
}

fn read_nodes(nodes: &[syn::Node], components: &BTreeSet<String>, in_drawing: bool, out: &mut Written) {
    for node in nodes {
        match node {
            syn::Node::Element(element) => {
                out.elements.insert(element.span);
                let used = components.contains(&element.tag.text);
                if !used && !in_drawing {
                    out.drawn.push(element.span);
                }
                if let Some(content) = &element.content {
                    out.values.insert(content.span);
                }
                for attribute in element.attributes.iter().chain(element.parts.iter().flat_map(|part| part.attributes.iter())) {
                    out.values.insert(attribute.value.span);
                    // A use may give a prop as an attribute too.
                    if used {
                        out.arguments.insert(attribute.value.span);
                    }
                }
                for argument in element.arguments.iter().flatten() {
                    out.values.insert(argument.value.span);
                    out.arguments.insert(argument.value.span);
                }
                let paragraph = !in_drawing && element.tag.text == "text" && element.content.is_none() && !element.children.is_empty();
                read_nodes(&element.children, components, in_drawing || element.tag.text == "svg" || paragraph, out);
            }
            syn::Node::If { then, otherwise, .. } | syn::Node::IfCase { then, otherwise, .. } => {
                read_nodes(then, components, in_drawing, out);
                if let Some(otherwise) = otherwise {
                    read_nodes(&otherwise.nodes, components, in_drawing, out);
                }
            }
            syn::Node::For { span, body, .. } => {
                out.fors.insert(*span);
                read_nodes(body, components, in_drawing, out);
            }
            syn::Node::Match { cases, .. } => {
                for case in cases {
                    read_nodes(&case.nodes, components, in_drawing, out);
                }
            }
        }
    }
}

fn written(text: &str, components: &BTreeSet<String>) -> Written {
    let read = primer_compile::read(text);
    let mut out = Written::default();
    for declaration in &read.file.declarations {
        match declaration {
            syn::Declaration::Component(component) => {
                out.components.insert(component.span);
                for member in &component.members {
                    if let syn::Member::View { nodes: view, .. } = member {
                        read_nodes(view, components, false, &mut out);
                    }
                }
            }
            syn::Declaration::Style(style) => {
                for line in style.attributes.iter().chain(style.parts.iter().flat_map(|part| part.attributes.iter())) {
                    out.members.insert(line.span);
                    out.values.insert(line.value.span);
                }
            }
            syn::Declaration::Theme(theme) => out.entries.extend(theme.tokens.iter().map(|token| token.span)),
            _ => {}
        }
    }
    out
}

/// The host a plan was loaded for: its features and every extern it
/// names.
fn provides(t: &Tables) -> Provides {
    let features = t.features.iter().map(|row| t.string(row.name).unwrap_or_default().to_owned());
    let externs = t.externs.iter().map(|row| (t.string(row.name).unwrap_or_default().to_owned(), row.place));
    let provides = Provides::new(features).performing(externs);
    if t.header.kind == PlanKind::Server { provides.on_server() } else { provides }
}

/// Holds `map` to the reader's tree of `files` and to the views of
/// `built`. `what` names the folder in a failure.
fn hold(what: &str, files: &[(String, String)], built: &Built) {
    let map = &built.map;
    let components = component_names(files);
    let by_path: BTreeMap<&str, Written> = files.iter().map(|(path, text)| (path.as_str(), written(text, &components))).collect();
    let file_of = |extent: &Extent| -> Option<&Written> {
        let file = &map.files[extent.file as usize];
        if file.shipped {
            return None;
        }
        Some(by_path.get(file.path.as_str()).unwrap_or_else(|| panic!("{what}: a file the folder does not hold: {}", file.path)))
    };
    let tables = decode_plan(&built.plan).expect("the plan's bytes");
    let plan = Plan::load(tables, &provides(&decode_plan(&built.plan).expect("again"))).expect("the plan loads");

    // Each element the reader reads in a view is drawn by one row, and
    // every row is of one.
    let mut rows: BTreeMap<&str, Vec<Span>> = BTreeMap::new();
    for color in &map.theme {
        if let Some(entry) = &color.entry
            && let Some(written) = file_of(entry)
        {
            assert!(written.entries.contains(&entry.span), "{what}: theme color {} where the reader read a theme entry", color.name);
        }
    }

    for component in &map.components {
        for element in &component.elements {
            if let Some(written) = file_of(&element.at) {
                let _ = written;
                rows.entry(map.files[element.at.file as usize].path.as_str()).or_default().push(element.at.span);
            }
        }
    }
    for (path, written) in &by_path {
        let mut drawn = written.drawn.clone();
        let mut mapped = rows.remove(path).unwrap_or_default();
        drawn.sort_by_key(|span| (span.start, span.end));
        mapped.sort_by_key(|span| (span.start, span.end));
        assert_eq!(mapped, drawn, "{what}: {path}: the rows of the elements its views draw");
    }

    for component in &map.components {
        if let Some(written) = file_of(&component.at) {
            assert!(written.components.contains(&component.at.span), "{what}: {}: where it is written", component.name);
        }
        let mut boxes = HashSet::new();
        for (place, element) in component.elements.iter().enumerate() {
            assert_eq!(element.key.component, component.component);
            assert_eq!(element.key.element as usize, place, "{what}: {}: an element at its place", component.name);
            assert!(boxes.insert(element.local_id), "{what}: {}: one box for each element", component.name);
            if let Some(parent) = element.parent {
                assert!((parent as usize) < place, "{what}: {}: an element after the one it is in", component.name);
            }
            let Some(written) = file_of(&element.at) else { continue };
            assert!(written.elements.contains(&element.at.span), "{what}: an element the reader read");
            if let Some(content) = &element.content {
                assert!(written.values.contains(&content.value.span), "{what}: its text, where the reader read a value");
            }
            for look in &element.looks {
                hold_look(what, &map, look.value, &look.origin, &file_of);
            }
        }
        for used in &component.uses {
            assert!(boxes.insert(used.local_id), "{what}: {}: one host for each use", component.name);
            let Some(written) = file_of(&used.at) else { continue };
            assert!(written.elements.contains(&used.at.span), "{what}: a use the reader read");
            if let Some(rows) = &used.rows {
                assert!(written.fors.contains(&rows.span), "{what}: a `for` the reader read");
            }
            for look in &used.looks {
                hold_look(what, &map, look.value, &look.origin, &file_of);
            }
            for argument in &used.arguments {
                assert!(written.arguments.contains(&argument.value.span), "{what}: {}: an argument the reader read", argument.name);
            }
        }
        for prop in &component.props {
            for fill in &prop.fills {
                if let Some(written) = file_of(&fill.value) {
                    assert!(written.arguments.contains(&fill.value.span), "{what}: {}: an argument the reader read", prop.name);
                }
            }
        }
    }
}

fn hold_look<'w>(what: &str, map: &Map, value: Extent, origin: &Origin, file_of: &impl Fn(&Extent) -> Option<&'w Written>) {
    if let Some(written) = file_of(&value) {
        assert!(written.values.contains(&value.span), "{what}: a value the reader read");
    }
    let token = match origin {
        Origin::Style { member, token, .. } => {
            assert_eq!(member.file, value.file, "{what}: a style's value in the style's file");
            if let Some(written) = file_of(member) {
                assert!(written.members.contains(&member.span), "{what}: a line of a style the reader read");
            }
            token.as_ref()
        }
        Origin::Theme { token } => Some(token),
        _ => None,
    };
    if let Some(entry) = token.and_then(|token| token.entry.as_ref()) {
        let _ = map;
        if let Some(written) = file_of(entry) {
            assert!(written.entries.contains(&entry.span), "{what}: a color of a theme the reader read");
        }
    }
}

/// Every folder of the compiler's fixtures that builds with no other file
/// and no drawing has its map held to the reader and the views, and the
/// map is of every component with a view.
#[test]
fn every_drawn_element_of_the_fixtures_has_a_row_the_reader_gave() {
    let mut names: Vec<String> = fs::read_dir(fixtures())
        .expect("the fixtures")
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
        .filter(|name| fixtures().join(name).join("main.pr").is_file())
        .collect();
    names.sort();
    let mut held = 0;
    let mut elements = 0;
    for name in &names {
        let files = folder(name);
        let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let Some(built) = built(&handed) else { continue };
        hold(name, &files, &built);
        held += 1;
        elements += built.map.components.iter().map(|component| component.elements.len()).sum::<usize>();
    }
    assert!(held >= 30, "{held} of {} folders built", names.len());
    assert!(elements >= 200, "{elements} elements held");
}

/// Stillwater's files, by path.
fn stillwater() -> (Vec<(String, String)>, Built) {
    let files = folder("stillwater");
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let built = built(&handed).expect("Stillwater builds");
    (files, built)
}

/// The span of the first `needle` on `line` of `text`, as the reader
/// counts: lines and columns from one, a column in characters.
fn span_of(text: &str, line: u32, needle: &str) -> Span {
    let written = text.lines().nth(line as usize - 1).expect("the line");
    let at = written.find(needle).unwrap_or_else(|| panic!("`{needle}` on line {line}: {written}"));
    let column = written[..at].chars().count() as u32 + 1;
    Span::new(Pos::new(line, column), Pos::new(line, column + needle.chars().count() as u32))
}

fn text_of<'f>(files: &'f [(String, String)], path: &str) -> &'f str {
    files.iter().find(|(at, _)| at == path).map(|(_, text)| text.as_str()).expect("the file")
}

fn component<'m>(map: &'m Map, name: &str) -> &'m MapComponent {
    map.components.iter().find(|component| component.name == name).unwrap_or_else(|| panic!("a component `{name}`"))
}

/// The element of `component` that starts on `line`.
fn element_on<'m>(component: &'m MapComponent, line: u32) -> &'m MapElement {
    component.elements.iter().find(|element| element.at.span.start.line == line).unwrap_or_else(|| panic!("an element of {} on line {line}", component.name))
}

/// Each look of `element`, as its property, the text of its value, and
/// its origin's kind with the style or color it names.
fn looks(map: &Map, files: &[(String, String)], element: &MapElement) -> Vec<(String, String, String)> {
    element
        .looks
        .iter()
        .map(|look| {
            let path = &map.files[look.value.file as usize].path;
            let value = cut(text_of(files, path), look.value.span);
            let origin = match &look.origin {
                Origin::Literal => "literal".to_owned(),
                Origin::Expression => "expression".to_owned(),
                Origin::Theme { token } => format!("theme {}", token.name),
                Origin::Style { style, token: Some(token), .. } => format!("style {style} theme {}", token.name),
                Origin::Style { style, token: None, .. } => format!("style {style}"),
                Origin::Argument { prop } => format!("argument {prop}"),
                Origin::Row { prop } => format!("row {prop}"),
            };
            (look.property.clone(), value, origin)
        })
        .collect()
}

/// The text `span` covers in `text`, on one line.
fn cut(text: &str, span: Span) -> String {
    assert_eq!(span.start.line, span.end.line, "a value on one line");
    let line = text.lines().nth(span.start.line as usize - 1).expect("the line");
    line.chars().skip(span.start.column as usize - 1).take((span.end.column - span.start.column) as usize).collect()
}

fn owned(rows: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    rows.iter().map(|(a, b, c)| ((*a).to_owned(), (*b).to_owned(), (*c).to_owned())).collect()
}

/// Where Stillwater's values come from, written out by hand from its
/// files: a value on the tag, a theme's color named on the tag, a style's
/// line and the color it names, the words a `text` shows, and the argument
/// a `for`'s row gives a prop.
#[test]
fn stillwater_says_where_each_value_comes_from() {
    let (files, built) = stillwater();
    let map = &built.map;
    let paywall = component(map, "Paywall");
    let card = component(map, "PlanCard");
    let paywall_text = text_of(&files, "paywall.pr");

    // The mark's dot: each value on its tag, its color a theme's.
    let dot = element_on(paywall, 70);
    assert_eq!(dot.tag, "box");
    assert_eq!(
        looks(map, &files, dot),
        owned(&[("width", "12", "literal"), ("height", "12", "literal"), ("border-radius", "6", "literal"), ("background-color", "\"mint\"", "theme mint")])
    );
    let Origin::Theme { token } = &dot.looks[3].origin else { panic!("a theme's color") };
    let entry = token.entry.expect("the theme's line");
    assert_eq!(map.files[entry.file as usize].path, "paywall.pr");
    assert_eq!(entry.span.start, span_of(paywall_text, 13, "mint = ").start);
    assert_eq!(dot.arm, None);

    // The headline: its words a prop's, its look all its style's.
    let headline = element_on(paywall, 71);
    assert_eq!(headline.tag, "text");
    let content = headline.content.expect("its words");
    assert!(!content.literal);
    assert_eq!(content.origin, WordsOrigin::Argument { prop: 0 });
    assert_eq!(content.value.span, span_of(paywall_text, 71, "headline"));
    assert_eq!(
        looks(map, &files, headline),
        owned(&[
            ("margin-top", "28", "style Title"),
            ("color", "\"ink\"", "style Title theme ink"),
            ("font-size", "\"1.88rem\"", "style Title"),
            ("font-weight", "700", "style Title"),
            ("line-height", "\"2.24rem\"", "style Title"),
            ("letter-spacing", "-0.4", "style Title"),
        ])
    );
    let Origin::Style { member, .. } = &headline.looks[1].origin else { panic!("a style's") };
    assert_eq!(member.span, span_of(paywall_text, 28, "color=\"ink\""));

    // The buy label's words are worked out; "Not now" is written out,
    // with a theme's color on its own tag.
    let buy_words = element_on(paywall, 79).content.expect("words");
    assert!(!buy_words.literal);
    assert_eq!(buy_words.origin, WordsOrigin::Expression);
    let not_now = element_on(paywall, 85);
    let not_now_words = not_now.content.expect("words");
    assert!(not_now_words.literal);
    assert_eq!(not_now_words.origin, WordsOrigin::Literal);
    assert_eq!(not_now_words.value.span, span_of(paywall_text, 85, "\"Not now\""));
    assert_eq!(looks(map, &files, not_now)[0], ("color".to_owned(), "\"soft\"".to_owned(), "theme soft".to_owned()));

    // The error shows on a side of an `if`.
    assert!(element_on(paywall, 82).arm.is_some());

    // The plan card: its look its style's, `padding` one line however
    // many sides it sets. Its border chooses by `checked=on` as the view
    // runs, so neither line of it is named.
    let card_text = text_of(&files, "plan-card.pr");
    let button = element_on(card, 22);
    assert_eq!(
        looks(map, &files, button),
        owned(&[
            ("height", "\"4.24rem\"", "style Card"),
            ("padding", "\"0 20\"", "style Card"),
            ("gap", "14", "style Card"),
            ("flex-direction", "\"row\"", "style Card"),
            ("align-items", "\"center\"", "style Card"),
            ("background-color", "\"panel\"", "style Card theme panel"),
            ("border-radius", "18", "style Card"),
        ])
    );
    let name = element_on(card, 26);
    assert_eq!(looks(map, &files, name)[0], ("flex".to_owned(), "1".to_owned(), "literal".to_owned()));
    let name_words = name.content.expect("words");
    assert!(!name_words.literal);
    assert_eq!(name_words.origin, WordsOrigin::Row { prop: 0 });
    assert_eq!(name_words.value.span, span_of(card_text, 26, "name"));
    let price = element_on(card, 27);
    let price_words = price.content.expect("words");
    assert!(!price_words.literal);
    assert_eq!(price_words.origin, WordsOrigin::Row { prop: 1 });
    assert_eq!(price_words.value.span, span_of(card_text, 27, "price"));

    // The card's props are given by the row of the paywall's `for`.
    let given = &card.props.iter().find(|prop| prop.name == "name").expect("the prop").fills;
    assert_eq!(given.len(), 1);
    assert!(given[0].row);
    assert_eq!(map.files[given[0].value.file as usize].path, "paywall.pr");
    assert_eq!(given[0].value.span, span_of(paywall_text, 77, "choice.name"));

    // The `for` is a row of the paywall's uses, at its list, carrying each
    // written argument with its prop index, name, type, extent, and origin.
    let row = paywall.uses.iter().find(|used| used.rows.is_some()).expect("the `for`'s row");
    assert_eq!(row.component, card.component);
    assert_eq!(row.at.span.start.line, 77);
    assert_eq!(row.rows.expect("the for").span.start.line, 76);
    assert!(row.object.is_none(), "a placed command-made `for` needs no scene-file list host object");
    let row_args: Vec<(u32, &str, ArgumentType, ArgumentOrigin, Span)> =
        row.arguments.iter().map(|arg| (arg.prop, arg.name.as_str(), arg.ty, arg.origin, arg.value.span)).collect();
    assert_eq!(
        row_args,
        vec![
            (0, "name", ArgumentType::String, ArgumentOrigin::Expression, span_of(paywall_text, 77, "choice.name")),
            (1, "price", ArgumentType::String, ArgumentOrigin::Expression, span_of(paywall_text, 77, "choice.product.price")),
            (2, "on", ArgumentType::Boolean, ArgumentOrigin::Argument { prop: 2 }, span_of(paywall_text, 77, "selected == choice.plan")),
            (3, "press", ArgumentType::Action, ArgumentOrigin::Action, span_of(paywall_text, 77, "select(choice.plan)")),
        ]
    );

    // The root's table presents the paywall: its view gives the
    // paywall's props.
    let main_text = text_of(&files, "main.pr");
    let headline = &paywall.props.iter().find(|prop| prop.name == "headline").expect("the prop").fills;
    assert_eq!(headline.len(), 1);
    assert!(!headline[0].row);
    assert_eq!(map.files[headline[0].value.file as usize].path, "main.pr");
    // The line is found by its words: the root's file grows with other work.
    let presents = main_text.lines().position(|line| line.contains("Paywall(headline=headline_text")).expect("the line that presents the paywall");
    assert_eq!(headline[0].value.span, span_of(main_text, u32::try_from(presents + 1).unwrap(), "headline_text"));

    // The theme's colors are listed in declaration order with their light,
    // dark and source lines.
    let theme_rows: Vec<(&str, &str, Option<&str>, u32)> = map
        .theme
        .iter()
        .map(|color| {
            let entry = color.entry.expect("Stillwater theme color has a line");
            assert_eq!(map.files[entry.file as usize].path, "paywall.pr");
            (color.name.as_str(), color.light.as_str(), color.dark.as_deref(), entry.span.start.line)
        })
        .collect();
    assert_eq!(
        theme_rows,
        vec![
            ("night", "#f6f8f7", Some("#0d1214"), 10),
            ("panel", "#ffffff", Some("#151c1f"), 11),
            ("edge", "#dde4e1", Some("#232c30"), 12),
            ("mint", "#2f7d63", Some("#9fcdb9"), 13),
            ("mint_off", "#a9c4b9", Some("#4f665e"), 14),
            ("ring", "#a9c6ba", Some("#4f6b61"), 15),
            ("radio", "#9aa7a3", Some("#5d6a67"), 16),
            ("ink", "#16211d", Some("#eef3f1"), 17),
            ("soft", "#3c4a46", Some("#c9d3d0"), 18),
            ("quiet", "#5f6c68", Some("#8a9794"), 19),
            ("faint", "#7d8986", Some("#6c7875"), 20),
            ("alarm", "#b4472e", Some("#f0a28e"), 21),
        ]
    );
    let json = map.json();
    assert!(json.contains("\"theme\":[{"), "theme array serialized in map JSON");
    assert!(json.contains("\"name\":\"ink\""), "theme color name serialized");
    assert!(json.contains("\"light\":\"#16211d\",\"dark\":\"#eef3f1\""), "theme color values serialized");

    // Stillwater's Paywall receives `headline_text` from `assigned("headline")`
    // (2 cases); Offer, Thanks, Done and PlanCard have no experiment versions.
    assert_eq!(paywall.versions, Some(MapVersions { experiment: "headline".to_owned(), cases: 2 }));
    assert_eq!(component(map, "Offer").versions, None);
    assert_eq!(component(map, "Thanks").versions, None);
    assert_eq!(component(map, "Done").versions, None);
    assert_eq!(component(map, "PlanCard").versions, None);
    assert!(json.contains("\"versions\":{\"experiment\":\"headline\",\"cases\":2}"), "versions serialized in map JSON");
}

const MAIN: &str = "use Card from \"card\"\n\nroutes nav\n  card \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n\n  action begin\n    nav = push(nav, path(\"card\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Card(names=[\"a\", \"b\"])\n";
const CARD: &str = "use Tile from \"tile\"\nuse Chip from \"chip\"\n\ncomponent Card\n  props\n    names: string[]\n\n  state wide = false\n\n  view\n    column width=(wide ? 320 : 160)\n      Tile(size=48)\n      for name in names key=name\n        Tile(size=24)\n      for name in names key=name\n        Chip(size=12)\n";
const TILE: &str = "component Tile\n  props\n    size: number\n\n  view\n    box width=size height=24\n";
const CHIP: &str = "component Chip\n  props\n    size: number\n\n  view\n    box width=size\n";

/// A value worked out on the tag, a prop one use and one row give, and a
/// prop only rows give: an expression, an argument, and a row's. Oracle:
/// the folder written here.
#[test]
fn a_prop_is_given_by_a_use_or_by_a_row() {
    let files: Vec<(String, String)> =
        [("card.pr", CARD), ("chip.pr", CHIP), ("main.pr", MAIN), ("tile.pr", TILE)].iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect();
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let built = match compile(&Folder { root: ROOT, header: primer_folder::header("map"), files: &handed, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&handed)),
    };
    hold("a prop", &files, &built);
    let map = &built.map;
    let card = component(map, "Card");
    assert_eq!(looks(map, &files, &card.elements[0]), owned(&[("width", "wide ? 320 : 160", "expression")]));
    let tile = component(map, "Tile");
    assert_eq!(looks(map, &files, &tile.elements[0]), owned(&[("width", "size", "argument 0"), ("height", "24", "literal")]));
    let fills: Vec<bool> = tile.props[0].fills.iter().map(|fill| fill.row).collect();
    assert_eq!(fills, [false, true]);
    let chip = component(map, "Chip");
    assert_eq!(looks(map, &files, &chip.elements[0]), owned(&[("width", "size", "row 0")]));
    assert_eq!(card.uses.len(), 3);
    let use_args: Vec<(u32, &str, ArgumentType, ArgumentOrigin, String)> = card
        .uses
        .iter()
        .flat_map(|used| &used.arguments)
        .map(|arg| {
            let path = &map.files[arg.value.file as usize].path;
            (arg.prop, arg.name.as_str(), arg.ty, arg.origin, cut(text_of(&files, path), arg.value.span))
        })
        .collect();
    assert_eq!(
        use_args,
        vec![
            (0, "size", ArgumentType::Number, ArgumentOrigin::Literal, "48".to_owned()),
            (0, "size", ArgumentType::Number, ArgumentOrigin::Literal, "24".to_owned()),
            (0, "size", ArgumentType::Number, ArgumentOrigin::Literal, "12".to_owned()),
        ]
    );
    assert!(map.theme.is_empty());
}

/// Builds `files` and holds its map to the reader and the views.
fn build(what: &str, files: &[(&str, &str)]) -> (Vec<(String, String)>, Built) {
    let owned: Vec<(String, String)> = files.iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect();
    let built = match compile(&Folder { root: ROOT, header: primer_folder::header("map"), files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{what}: {}", refused.text(files)),
    };
    hold(what, &owned, &built);
    (owned, built)
}

/// Each look of `element`, in the order of the properties' names.
fn sorted(map: &Map, files: &[(String, String)], element: &MapElement) -> Vec<(String, String, String)> {
    let mut rows = looks(map, files, element);
    rows.sort();
    rows
}

const PAGE_MAIN: &str = "use Page from \"page\"\n\nroutes nav\n  page \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n\n  action begin\n    nav = push(nav, path(\"page\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Page(size=48)\n";
const PAGE: &str = "use Badge from \"badge\"\nuse Chip from \"chip\"\n\ntheme\n  mint = \"#2f7d63\"\n  ink = \"#16211d\"\n  faint = \"#7d8986\"\n\nstyle Active\n  background-color=\"mint\"\n\nstyle Idle\n  background-color=\"ink\"\n\nstyle Field\n  color=\"ink\"\n  ::placeholder\n    color=\"faint\"\n\nstyle Slanted\n  font-style=\"italic\"\n\nstyle Card\n  height=40\n  :checked\n    width=200\n\ncomponent Page\n  props\n    size: number\n\n  state on = false\n  state email = \"\"\n\n  action keep(text: string)\n    email = text\n\n  action flip\n    on = true\n\n  view\n    column\n      box width=size\n      box class=(on ? Active : Idle) height=10\n      input id=\"email\" value=email change=keep label=\"Email\" class=Field placeholder=\"you@example.com\"\n      text \"Hi\" class=Slanted\n      button role=\"radio\" checked=on class=Card width=size press=flip\n        text \"Pick\"\n      Badge(width=120)\n      for n in [1, 2] key=n\n        Chip size=12\n";
const BADGE: &str = "component Badge\n  props\n    width: number\n\n  view\n    box width=width\n";
const CHIP_ATTRIBUTE: &str = "component Chip\n  props\n    size: number\n\n  view\n    box width=size\n";

/// Where a look comes from when the root's table gives a prop, a use gives
/// one as an attribute, a prop is named like a look, a style part chooses
/// over a prop on the tag, `class=` chooses between styles, a style colors
/// a placeholder or gives a face's slant. Oracle: the folder written here.
#[test]
fn each_way_a_value_reaches_an_element_says_where_it_comes_from() {
    let (files, built) = build("page", &[("badge.pr", BADGE), ("chip.pr", CHIP_ATTRIBUTE), ("main.pr", PAGE_MAIN), ("page.pr", PAGE)]);
    let map = &built.map;
    let page = component(map, "Page");
    let at = |line: u32| element_on(page, line);
    let line_of = |needle: &str| u32::try_from(PAGE.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();

    // The root's table gives `size`, so a value reading it is an argument.
    let size = &page.props[0].fills;
    assert_eq!(size.len(), 1);
    assert!(!size[0].row);
    assert_eq!(map.files[size[0].value.file as usize].path, "main.pr");
    assert_eq!(looks(map, &files, at(line_of("box width=size"))), owned(&[("width", "size", "argument 0")]));

    // `class=` chooses as the view runs: no one line shows, so none is
    // named.
    assert_eq!(sorted(map, &files, at(line_of("class=(on"))), owned(&[("height", "10", "literal")]));

    // A style colors the field's text and its placeholder.
    let field = sorted(map, &files, at(line_of("input id")));
    assert!(field.contains(&("color".to_owned(), "\"ink\"".to_owned(), "style Field theme ink".to_owned())), "{field:?}");
    assert!(field.contains(&("placeholder-color".to_owned(), "\"faint\"".to_owned(), "style Field theme faint".to_owned())), "{field:?}");

    // A style gives the text its slant, which the checker keeps as its face.
    assert_eq!(looks(map, &files, at(line_of("class=Slanted"))), owned(&[("font-style", "\"italic\"", "style Slanted")]));

    // A `:checked` part of the style can replace the width the tag
    // writes: no origin and no line is named for it.
    let button = sorted(map, &files, at(line_of("button role")));
    assert!(!button.iter().any(|look| look.0 == "width"), "{button:?}");

    // `width` fills the badge's prop: it sits in `arguments`, not `looks`.
    let badge = component(map, "Badge");
    let used = page.uses.iter().find(|used| used.component == badge.component).expect("the badge");
    assert!(used.looks.is_empty(), "{:?}", used.looks);
    assert_eq!(used.arguments.len(), 1);
    assert_eq!((used.arguments[0].prop, used.arguments[0].name.as_str(), used.arguments[0].ty, used.arguments[0].origin), (0, "width", ArgumentType::Number, ArgumentOrigin::Literal));
    assert_eq!(badge.props[0].fills.len(), 1);

    // The chip's prop is given as an attribute, by rows only.
    let chip = component(map, "Chip");
    let chip_use = page.uses.iter().find(|used| used.component == chip.component).expect("the chip");
    assert_eq!(chip_use.arguments.len(), 1);
    assert_eq!((chip_use.arguments[0].prop, chip_use.arguments[0].name.as_str(), chip_use.arguments[0].ty, chip_use.arguments[0].origin), (0, "size", ArgumentType::Number, ArgumentOrigin::Literal));
    let fills: Vec<bool> = chip.props[0].fills.iter().map(|fill| fill.row).collect();
    assert_eq!(fills, [true]);
    assert_eq!(looks(map, &files, &chip.elements[0]), owned(&[("width", "size", "row 0")]));
}

const THING_MAIN: &str = "use Thing from \"a\"\n\nroutes nav\n  thing \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n\n  action begin\n    nav = push(nav, path(\"thing\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Thing\n";
const CHILD: &str = "use Base from \"z\"\n\nstyle Child from Base\n  height=\"50%\"\n\ncomponent Thing\n  view\n    box class=Child\n";
const BASE: &str = "\n\nstyle Base\n  opacity=0.25\n";

/// Two files hold a style's line at the same place: each look is the line
/// that gives its property, in its own file. Oracle: the folder written
/// here, whose two lines are each on line 4, columns 3 to 15.
#[test]
fn a_line_at_the_same_place_in_another_file_is_its_own() {
    assert_eq!(span_of(CHILD, 4, "height=\"50%\""), span_of(BASE, 4, "opacity=0.25"));
    let (files, built) = build("thing", &[("a.pr", CHILD), ("main.pr", THING_MAIN), ("z.pr", BASE)]);
    let map = &built.map;
    let thing = component(map, "Thing");
    assert_eq!(sorted(map, &files, &thing.elements[0]), owned(&[("height", "\"50%\"", "style Child"), ("opacity", "0.25", "style Base")]));
    let mut paths: Vec<&str> = thing.elements[0].looks.iter().map(|look| map.files[look.value.file as usize].path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["a.pr", "z.pr"]);
}

const OWN_MAIN: &str = "use Thing from \"b\"\n\nroutes nav\n  thing \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n\n  action begin\n    nav = push(nav, path(\"thing\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Thing(size=48)\n";
const OTHER_STYLES: &str = "style Title\n  font-style=\"italic\"\n\n\n\n\n\n\nstyle Card\n  height=40\n";
const OWN_STYLES: &str = "theme\n  mint = \"#2f7d63\"\n  ink = \"#16211d\"\n\nstyle Title\n  font=\"title1\"\n  color=\"#16211d\"\n\nstyle Card\n  height=80\n\nstyle Pick\n  background-color=\"ink\"\n  :checked\n    width=200\n\ncomponent Thing\n  props\n    size: number\n\n  state on = false\n\n  action flip\n    on = true\n\n  view\n    column\n      text \"Hi\" class=Title\n      box class=Card\n      box width=(10 + 20)\n      button role=\"radio\" checked=true class=Pick width=size press=flip\n        text \"Pick\"\n";

/// Another file's styles of the same names, one line at the same place,
/// give nothing; a style's text style is a look; a value worked out on
/// the tag is an expression however constant; a part that always chooses
/// keeps the style's color. Oracle: the folder written here.
#[test]
fn a_style_is_the_one_its_file_names() {
    assert_eq!(span_of(OTHER_STYLES, 10, "height=40"), span_of(OWN_STYLES, 10, "height=80"));
    let (files, built) = build("own", &[("a.pr", OTHER_STYLES), ("b.pr", OWN_STYLES), ("main.pr", OWN_MAIN)]);
    let map = &built.map;
    let thing = component(map, "Thing");
    let at = |needle: &str| element_on(thing, u32::try_from(OWN_STYLES.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap());

    // The text takes this file's Title: its text style and color, and no
    // slant from the other file's Title.
    assert_eq!(sorted(map, &files, at("class=Title")), owned(&[("color", "\"#16211d\"", "style Title"), ("font", "\"title1\"", "style Title")]));
    assert_eq!(sorted(map, &files, at("class=Card")), owned(&[("height", "80", "style Card")]));
    assert_eq!(sorted(map, &files, at("width=(10")), owned(&[("width", "10 + 20", "expression")]));

    // A `:checked` part chosen always: the style's color is still the
    // theme's.
    let button = sorted(map, &files, at("button role"));
    assert!(button.contains(&("background-color".to_owned(), "\"ink\"".to_owned(), "style Pick theme ink".to_owned())), "{button:?}");
    for look in &at("button role").looks {
        assert_eq!(map.files[look.value.file as usize].path, "b.pr");
    }
}

const SHOWN_MAIN: &str = "use Thing from \"b\"\n\nroutes nav\n  thing \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n\n  action begin\n    nav = push(nav, path(\"thing\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Thing\n";
const SHOWN_BASE: &str = "\n\n\n\n\n\nstyle Base\n  height=40\n";
const SHOWN: &str = "use Base from \"a\"\n\ntheme\n  ink = \"#16211d\"\n  italic = \"#2f7d63\"\n\nstyle Child from Base\n  height=80\n\nstyle Pick\n  background-color=\"ink\"\n  :checked\n    background-color=\"#ffffff\"\n\nstyle Field\n  :disabled\n    font-style=\"italic\"\n\ncomponent Thing\n  state on = false\n  state email = \"\"\n\n  action flip\n    on = true\n\n  action keep(text: string)\n    email = text\n\n  view\n    column\n      box class=Child\n      text \"Hi\" font-style=\"italic\"\n      button role=\"radio\" checked=true class=Pick press=flip\n        text \"Pick\"\n      button role=\"radio\" checked=true background-color=\"ink\" press=flip\n        text \"Ink\"\n      input id=\"email\" value=email change=keep label=\"Email\" disabled=true class=Field\n";

/// The line a look names is the one that shows: a style's own line over
/// the one it starts from in another file at the same place, none where
/// a part can replace the property, and a theme's color only where the
/// property takes a color. Oracle: the folder written here.
#[test]
fn a_look_names_the_line_that_shows() {
    assert_eq!(span_of(SHOWN_BASE, 8, "height=40"), span_of(SHOWN, 8, "height=80"));
    let (files, built) = build("shown", &[("a.pr", SHOWN_BASE), ("b.pr", SHOWN), ("main.pr", SHOWN_MAIN)]);
    let map = &built.map;
    let thing = component(map, "Thing");
    let at = |needle: &str| element_on(thing, u32::try_from(SHOWN.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap());

    // Child's line overlays Base's at the same place in the other file.
    assert_eq!(sorted(map, &files, at("class=Child")), owned(&[("height", "80", "style Child")]));
    // A slant named like a theme's color is still a slant.
    assert_eq!(sorted(map, &files, at("text \"Hi\"")), owned(&[("font-style", "\"italic\"", "literal")]));
    // A `:checked` part replaces the color: no line is named for it.
    let pick = sorted(map, &files, at("class=Pick"));
    assert!(!pick.iter().any(|look| look.0 == "background-color"), "{pick:?}");
    // A theme's color written on the tag is the theme's, whatever state.
    let ink = sorted(map, &files, at("background-color=\"ink\" press"));
    assert!(ink.contains(&("background-color".to_owned(), "\"ink\"".to_owned(), "theme ink".to_owned())), "{ink:?}");
    // A `:disabled` part replaces the field's slant: no line for it.
    let field = sorted(map, &files, at("class=Field"));
    assert!(!field.iter().any(|look| look.0 == "font-style"), "{field:?}");
}

const PARTS: &str = "theme\n  ink = \"#16211d\"\n\nstyle Base\n  background-color=\"ink\"\n  :disabled\n    background-color=\"#cccccc\"\n    font-style=\"italic\"\n\nstyle Child from Base\n  :checked\n    background-color=\"#ffffff\"\n\nstyle Plain from Base\n  background-color=\"ink\"\n\nstyle Pick\n  background-color=\"ink\"\n  :checked\n    background-color=\"#ffffff\"\n  :disabled\n    background-color=\"#cccccc\"\n\nstyle Parts\n  :disabled\n    background-color=\"#cccccc\"\n  :checked\n    background-color=\"#ffffff\"\n\ncomponent Thing\n  state on = false\n  state email = \"\"\n\n  action flip\n    on = true\n\n  action keep(text: string)\n    email = text\n\n  view\n    column\n      button role=\"radio\" checked=true class=Child press=flip\n        text \"Child\"\n      input id=\"email\" value=email change=keep label=\"Email\" disabled=true class=Plain\n      button role=\"radio\" checked=true disabled=true class=Pick press=flip\n        text \"Pick\"\n      button role=\"radio\" checked=true disabled=false class=Parts press=flip\n        text \"Parts\"\n";

/// A property a part can replace names no line, across the styles a
/// style starts from and whichever part holds, so no line that never
/// shows is named. Oracle: the folder written here.
#[test]
fn a_property_a_part_can_replace_names_no_line() {
    let (files, built) = build("parts", &[("b.pr", PARTS), ("main.pr", SHOWN_MAIN)]);
    let map = &built.map;
    let thing = component(map, "Thing");
    let at = |needle: &str| element_on(thing, u32::try_from(PARTS.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap());
    let lacks = |needle: &str, property: &str| {
        let looks = sorted(map, &files, at(needle));
        assert!(!looks.iter().any(|look| look.0 == property), "{needle}: {looks:?}");
    };

    // Child's `:checked` part over the color Base gives outside it.
    lacks("class=Child", "background-color");
    // Base's `:disabled` part over Plain's own color, and its slant.
    lacks("class=Plain", "background-color");
    lacks("class=Plain", "font-style");
    // `:disabled` and `:checked` both held.
    lacks("class=Pick", "background-color");
    // Only parts give it, and `:checked` holds.
    lacks("class=Parts", "background-color");
}

const CHOSEN: &str = "style Title\n  font-size=20\n  font=\"title1\"\n\nstyle Sized\n  font-size=20\n\nstyle Faced from Sized\n  font=\"title1\"\n\nstyle Slant\n  :disabled\n    font-style=\"italic\"\n\nstyle Grey\n  :disabled\n    background-color=\"#cccccc\"\n\nstyle White\n  background-color=\"#ffffff\"\n\nstyle Parts\n  :disabled\n    background-color=\"#cccccc\"\n  :checked\n    background-color=\"#ffffff\"\n\nstyle Busy\n  background-color=\"#2f7d63\"\n  :disabled\n    opacity=0.5\n\nstyle Wide\n  :checked\n    width=200\n\nstyle Plain\n  color=\"#000000\"\n\nstyle Big\n  font=\"title1\"\n  font-size=20\n  font-weight=700\n\nstyle Tall\n  height=40\n\nstyle Swap\n  background-color=\"#222222\"\n  :checked\n    background-color=\"#ffffff\"\n\nstyle Sizes\n  font-size=20\n  :disabled\n    font=\"title1\"\n\ncomponent Thing\n  state on = false\n  state busy = false\n  state email = \"\"\n\n  action flip\n    on = true\n\n  action go\n    busy = true\n\n  action keep(text: string)\n    email = text\n\n  view\n    column\n      text \"Title\" class=Title\n      text \"Faced\" class=Faced\n      text \"Slant\" class=Slant\n      box class=(on ? Grey : White) height=10\n      button role=\"radio\" checked=on disabled=false class=Parts press=flip\n        text \"Parts\"\n      button disabled=busy class=Busy press=go\n        text \"Busy\"\n      button role=\"radio\" checked=true class=Wide width=120 press=flip\n        text \"Wide\"\n      button disabled=true background-color=\"#000000\" class=Grey press=flip\n        text \"Grey\"\n      text \"Big\" class=(on ? Plain : Big)\n      button role=\"radio\" checked=true class=(on ? Tall : Swap) press=flip\n        text \"Swap\"\n      input id=\"email\" value=email change=keep label=\"Email\" disabled=busy class=Sizes\n";

/// The line a look names is the one the checker chose for the value, not
/// one worked out beside it: `font=` gives only what `font-size` and
/// `font-weight` leave, and a `:disabled` part counts only while the
/// element can be disabled. A value that chooses as the view runs, by
/// `class=`, names no line, since no one line shows, and a property a part
/// can replace names nothing. Oracle: the folder written here, read as the
/// checker's rules say it draws.
#[test]
fn a_look_names_the_line_the_checker_chose() {
    let (files, built) = build("chosen", &[("b.pr", CHOSEN), ("main.pr", SHOWN_MAIN)]);
    let map = &built.map;
    let thing = component(map, "Thing");
    let at = |needle: &str| element_on(thing, u32::try_from(CHOSEN.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap());

    // `font-size=20` is written, so `font=` gives only the weight.
    assert_eq!(sorted(map, &files, at("class=Title")), owned(&[("font", "\"title1\"", "style Title"), ("font-size", "20", "style Title")]));
    // The same when the size comes from the style Faced starts from.
    assert_eq!(sorted(map, &files, at("class=Faced")), owned(&[("font", "\"title1\"", "style Faced"), ("font-size", "20", "style Sized")]));
    // A text that writes no `disabled=` is never disabled: no slant.
    assert_eq!(sorted(map, &files, at("class=Slant")), owned(&[]));
    // `class=` chooses as the view runs: no style's line.
    assert_eq!(sorted(map, &files, at("class=(on ? Grey")), owned(&[("height", "10", "literal")]));
    // `checked=on` chooses as the view runs, and `disabled=false` never
    // holds the `:disabled` part: neither part's line.
    let parts = sorted(map, &files, at("class=Parts"));
    assert!(!parts.iter().any(|look| look.0 == "background-color"), "{parts:?}");

    // `disabled=busy` chooses as the view runs: Busy's own color shows
    // always, and the `:disabled` opacity names no line.
    let busy = sorted(map, &files, at("class=Busy"));
    assert_eq!(busy, owned(&[("background-color", "\"#2f7d63\"", "style Busy")]));
    // `checked=true` replaces the tag's width with Wide's `:checked` one,
    // and `disabled=true` the tag's color with Grey's `:disabled` one:
    // neither the tag's value nor the part's line is named.
    assert_eq!(sorted(map, &files, at("class=Wide")), owned(&[]));
    assert_eq!(sorted(map, &files, at("class=Grey press")), owned(&[]));
    // A choice of styles where only one gives the text style: no `font=`
    // line named for a size or weight it never gives, and no line at all.
    assert_eq!(sorted(map, &files, at("class=(on ? Plain")), owned(&[]));
    // A choice under `checked=true`: no base line that never shows.
    assert_eq!(sorted(map, &files, at("class=(on ? Tall")), owned(&[]));
    // A `:disabled` `font=` replaces only the weight it fills, not the
    // style's own `font-size=20`: `font` is left out and `font-size` stays.
    assert_eq!(sorted(map, &files, at("class=Sizes")), owned(&[("font-size", "20", "style Sizes")]));
}

const HELD_MAIN: &str = "use Thing from \"b\"\n\nroutes nav\n  thing \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n\n  action begin\n    nav = push(nav, path(\"thing\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Thing(size=48, pad=4)\n";
const HELD: &str = "style Grey\n  :disabled\n    width=200\n\nstyle TopFixed\n  :checked\n    padding-top=8\n\ncomponent Thing\n  props\n    size: number\n    pad: number\n\n  state on = false\n\n  action flip\n    on = true\n\n  view\n    column\n      button disabled=true class=Grey width=size press=flip\n        text \"Grey\"\n      button role=\"radio\" checked=true class=TopFixed padding=pad press=flip\n        text \"Top\"\n";

/// A value written on the tag that a part can replace, whole or by a
/// side, names no origin, so a prop is never called what shows where a
/// part replaces it. Oracle: the folder written here, read as the
/// checker's rules say it draws.
#[test]
fn a_prop_on_the_tag_is_an_argument_only_where_it_shows() {
    let (files, built) = build("held", &[("b.pr", HELD), ("main.pr", HELD_MAIN)]);
    let map = &built.map;
    let thing = component(map, "Thing");
    let at = |needle: &str| element_on(thing, u32::try_from(HELD.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap());

    // `disabled=true` replaces the tag's width with Grey's: neither is
    // named, so the prop is not called the width's.
    assert_eq!(sorted(map, &files, at("class=Grey")), owned(&[]));
    // The `:checked` top replaces one side of `padding=pad`: the property
    // names nothing, rather than one origin for four sides.
    assert_eq!(sorted(map, &files, at("class=TopFixed")), owned(&[]));
}

const KEPT: &str = "style Faced\n  font=\"title1\"\n  :disabled\n    font-style=\"italic\"\n\nstyle Flexed\n  flex=1\n  :disabled\n    flex-direction=\"row\"\n\nstyle Weighed\n  font-size=20\n  :disabled\n    font-weight=700\n\nstyle Picked\n  font-size=20\n  :checked\n    font-weight=700\n\ncomponent Thing\n  state busy = false\n  state email = \"\"\n\n  action go\n    busy = true\n\n  action keep(text: string)\n    email = text\n\n  view\n    column\n      input id=\"email\" value=email change=keep label=\"Email\" disabled=busy class=Faced\n      button disabled=busy class=Flexed press=go\n        text \"Go\"\n      box padding-top=8 padding=16\n      text \"Hi\" font=\"title1\" font-size=20 font-weight=700\n      input id=\"name\" value=email change=keep label=\"Name\" disabled=false font=\"title1\" class=Weighed\n      button \"Pick\" role=\"radio\" checked=false font=\"title1\" class=Picked press=go\n";

/// A part that replaces one property leaves the others named: a slant
/// leaves the `font`, a direction the `flex`. A value the checker keeps no
/// attribute of names nothing: a side given again by `padding`, a `font`
/// whose size and weight are both written. A `font` on the tag that
/// gives a weight a part that never holds names is named. Oracle: the
/// folder written here, read as the checker's rules say it draws.
#[test]
fn only_what_shows_or_a_part_replaces_is_left_out() {
    let (files, built) = build("kept", &[("b.pr", KEPT), ("main.pr", SHOWN_MAIN)]);
    let map = &built.map;
    let thing = component(map, "Thing");
    let at = |needle: &str| element_on(thing, u32::try_from(KEPT.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap());

    assert_eq!(sorted(map, &files, at("class=Faced")), owned(&[("font", "\"title1\"", "style Faced")]));
    assert_eq!(sorted(map, &files, at("class=Flexed")), owned(&[("flex", "1", "style Flexed")]));
    assert_eq!(sorted(map, &files, at("padding-top=8")), owned(&[("padding", "16", "literal")]));
    assert_eq!(sorted(map, &files, at("text \"Hi\"")), owned(&[("font-size", "20", "literal"), ("font-weight", "700", "literal")]));
    // `disabled=false` and `checked=false`: the parts never hold, and the
    // tag's `font` gives the weight.
    let font = ("font", "\"title1\"", "literal");
    assert_eq!(sorted(map, &files, at("class=Weighed")), owned(&[font, ("font-size", "20", "style Weighed")]));
    assert_eq!(sorted(map, &files, at("class=Picked")), owned(&[font, ("font-size", "20", "style Picked")]));
}

const FONT_PARTED: &str = "style CheckedFont\n  font=\"body\"\n  :checked\n    font=\"title1\"\n\nstyle CheckedSized\n  font-size=20\n  :checked\n    font=\"title1\"\n\nstyle DisabledFont\n  font=\"body\"\n  :disabled\n    font=\"title1\"\n\ncomponent Thing\n  state on = false\n  state busy = false\n  state email = \"\"\n\n  action flip\n    on = true\n\n  action keep(text: string)\n    email = text\n\n  view\n    column\n      button \"Size\" role=\"radio\" checked=on font-size=20 class=CheckedFont press=flip\n      button \"Weight\" role=\"radio\" checked=on font-weight=700 class=CheckedFont press=flip\n      button \"Both\" role=\"radio\" checked=on class=CheckedFont press=flip\n      button \"Styled\" role=\"radio\" checked=on class=CheckedSized press=flip\n      input id=\"size\" value=email change=keep label=\"Size\" disabled=busy font-size=20 class=DisabledFont\n      input id=\"weight\" value=email change=keep label=\"Weight\" disabled=busy font-weight=700 class=DisabledFont\n      input id=\"both\" value=email change=keep label=\"Both\" disabled=busy class=DisabledFont\n";

/// A `:checked` or `:disabled` part that sets `font` replaces a size or
/// weight only where that side is left unset: an explicit `font-size` or
/// `font-weight` on the tag (or in the style) still shows in every state
/// and stays in the map with its line, while `font` itself is left out
/// because the other side still changes. Oracle: the folder written here,
/// read as the checker's rules say it draws.
#[test]
fn an_explicit_size_or_weight_stays_mapped_beside_a_parted_font() {
    let (files, built) = build("font-parted", &[("b.pr", FONT_PARTED), ("main.pr", SHOWN_MAIN)]);
    let map = &built.map;
    let thing = component(map, "Thing");
    let line_of = |needle: &str| u32::try_from(FONT_PARTED.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();
    let at = |needle: &str| element_on(thing, line_of(needle));

    // `:checked` changes `font`, while the tag writes `font-size=20` or
    // `font-weight=700` explicitly: each written property stays mapped at
    // its line, and `font` is left out.
    let size = at("button \"Size\"");
    assert_eq!(sorted(map, &files, size), owned(&[("font-size", "20", "literal")]));
    assert_eq!(size.looks[0].value.span, span_of(FONT_PARTED, line_of("button \"Size\""), "20"));

    let weight = at("button \"Weight\"");
    assert_eq!(sorted(map, &files, weight), owned(&[("font-weight", "700", "literal")]));
    assert_eq!(weight.looks[0].value.span, span_of(FONT_PARTED, line_of("button \"Weight\""), "700"));

    // Neither side written: `:checked` replaces both via `font`.
    assert_eq!(sorted(map, &files, at("button \"Both\"")), owned(&[]));

    // Style-given `font-size=20` beside `:checked { font="title1" }`.
    let styled = at("button \"Styled\"");
    assert_eq!(sorted(map, &files, styled), owned(&[("font-size", "20", "style CheckedSized")]));
    let Origin::Style { member, .. } = &styled.looks[0].origin else { panic!("a style's") };
    assert_eq!(member.span, span_of(FONT_PARTED, line_of("font-size=20"), "font-size=20"));

    // `:disabled` changes `font`, while the tag writes `font-size=20` or
    // `font-weight=700` explicitly.
    let disabled_size = at("input id=\"size\"");
    assert_eq!(sorted(map, &files, disabled_size), owned(&[("font-size", "20", "literal")]));
    assert_eq!(disabled_size.looks[0].value.span, span_of(FONT_PARTED, line_of("input id=\"size\""), "20"));

    let disabled_weight = at("input id=\"weight\"");
    assert_eq!(sorted(map, &files, disabled_weight), owned(&[("font-weight", "700", "literal")]));
    assert_eq!(disabled_weight.looks[0].value.span, span_of(FONT_PARTED, line_of("input id=\"weight\""), "700"));

    // Neither side written: `:disabled` replaces both via `font`.
    assert_eq!(sorted(map, &files, at("input id=\"both\"")), owned(&[]));
}

/// A block of the motion page, as the map gives it: its name and whether
/// it is in times, then each frame as its head, its time, its curve and
/// each value it keys with whether it is written out, all cut from the
/// text at the map's extents.
type Block = (String, bool, Vec<(String, f64, Option<String>, Vec<(String, String, bool)>)>);

fn block(map: &Map, files: &[(String, String)], at: u32) -> Block {
    let block = &map.keyframes[at as usize];
    let text = |extent: &Extent| cut(text_of(files, &map.files[extent.file as usize].path), extent.span);
    let frames = block
        .frames
        .iter()
        .map(|frame| {
            let keys = frame.keys.iter().map(|key| (key.property.clone(), text(&key.value), key.literal)).collect();
            (text(&frame.head), frame.time, frame.curve.as_ref().map(text), keys)
        })
        .collect();
    (block.name.clone(), block.timed, frames)
}

const MOTION_MAIN: &str = "use Saving from \"saving\"\n\nroutes nav\n  saving \"/\"\n\nevent client saved()\n\ncomponent App\n  on saved\n    open\n\n  action open\n    nav = push(nav, path(\"saving\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Saving()  presentation=\"cover\"\n";
const MOTION: &str = "fn faded(n: number): number = 1 / n\n\nkeyframes rise\n  // the landing first, as written\n  1.2s opacity=1\n    translate=\"0 0\"\n  0ms opacity=0 translate=\"0 12\" animation-timing-function=\"ease-out\"\n\nkeyframes breathe\n  from opacity=1\n  50% opacity=faded(2)\n  to opacity=1\n";
const SAVING: &str = "component Saving\n  view\n    column padding=24 gap=12\n      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"\n      column animation=\"rise 600ms ease-out 100ms\"\n        text \"Your progress is safe.\"\n";

/// An element that plays an animation names its block and how it plays;
/// each block's frames come earliest first, each with its head, its curve
/// and its values where the file writes them, a value worked out by a
/// `fn` marked as not written out. Oracle: the folder written here.
#[test]
fn an_animation_names_its_block_and_each_key_where_it_is_written() {
    let files: Vec<(String, String)> =
        [("main.pr", MOTION_MAIN), ("motion.pr", MOTION), ("saving.pr", SAVING)].iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect();
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let built = match compile(&Folder { root: ROOT, header: primer_folder::header("map"), files: &handed, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&handed)),
    };
    hold("the motion", &files, &built);
    let map = &built.map;
    let saving = component(map, "Saving");
    let words = element_on(saving, 4).animation.as_ref().expect("the words breathe");
    let column = element_on(saving, 5).animation.as_ref().expect("the column rises");
    assert_eq!(element_on(saving, 3).animation, None);
    assert_eq!(cut(SAVING, column.value.span), "\"rise 600ms ease-out 100ms\"");
    let curve = column.curve.as_ref().expect("the column's curve");
    assert_eq!((curve.name.as_str(), curve.at.map(|at| cut(SAVING, at.span)).as_deref()), ("ease-out", Some("ease-out")));
    assert_eq!((column.duration, column.delay, column.infinite, column.alternate), (600.0, 100.0, false, false));
    assert_eq!((words.duration, words.infinite), (1600.0, true));

    let key = |property: &str, value: &str, literal: bool| (property.to_owned(), value.to_owned(), literal);
    assert_eq!(
        block(map, &files, column.keyframes),
        (
            "rise".to_owned(),
            true,
            vec![
                ("0ms".to_owned(), 0.0, Some("\"ease-out\"".to_owned()), vec![key("opacity", "0", true), key("translate", "\"0 12\"", true)]),
                ("1.2s".to_owned(), 1200.0, None, vec![key("opacity", "1", true), key("translate", "\"0 0\"", true)]),
            ]
        )
    );
    assert_eq!(
        block(map, &files, words.keyframes),
        (
            "breathe".to_owned(),
            false,
            vec![
                ("from".to_owned(), 0.0, None, vec![key("opacity", "1", true)]),
                ("50%".to_owned(), 50.0, None, vec![key("opacity", "faded(2)", false)]),
                ("to".to_owned(), 100.0, None, vec![key("opacity", "1", true)]),
            ]
        )
    );
    // Each frame's extent is its line and the lines beneath it.
    let rise = &map.keyframes[column.keyframes as usize];
    let landing = &rise.frames[1];
    assert_eq!((landing.at.span.start, landing.at.span.end), (Pos::new(5, 3), Pos::new(6, 20)));
    assert_eq!(map.files[rise.at.file as usize].path, "motion.pr");
}

const ESCAPED: &str = "component Saving\n  view\n    column\n      text \"Later\" animation=\"fade 300ms\\nease-out\"\n";
const TWICE: &str = "keyframes fade\n  0ms opacity=0 animation-timing-function=\"linear\" animation-timing-function=\"ease-in\"\n  300ms opacity=1 padding-top=\"50%\"\n";

/// A curve in an `animation=` value with an escape is named, with no place
/// in the file, as no character of the value is placed past the escape;
/// a frame that writes its curve twice eases along the last, as it plays.
/// Oracle: the folder written here.
#[test]
fn an_escaped_animation_names_its_curve_and_a_frame_its_last_curve() {
    let files: Vec<(String, String)> =
        [("main.pr", MOTION_MAIN), ("motion.pr", TWICE), ("saving.pr", ESCAPED)].iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect();
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let built = match compile(&Folder { root: ROOT, header: primer_folder::header("map"), files: &handed, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&handed)),
    };
    let map = &built.map;
    let later = element_on(component(map, "Saving"), 4).animation.as_ref().expect("the words fade");
    let curve = later.curve.as_ref().expect("the curve");
    assert_eq!((curve.name.as_str(), curve.at), ("ease-out", None));
    let (_, _, frames) = block(map, &files, later.keyframes);
    assert_eq!(frames[0].2.as_deref(), Some("\"ease-in\""));
}

const HEADED_MOTION: &str = "keyframes entrance\n  \"hero\"\n    300ms opacity=1\n      translate=\"0 0\"\n    0ms opacity=0 translate=\"0 16\" animation-timing-function=\"ease-in\"\n  \"cta\"\n    0ms opacity=0\n    450ms opacity=1\n";
const HEADED_SAVING: &str = "component Saving\n  view\n    column animation=\"entrance 450ms ease-out\"\n      text \"Hero\" id=\"hero\"\n      button \"Go\" id=\"cta\"\n";

/// A headed `keyframes` block lists each heading's frames with its heading
/// `id`, its head, curve, keys, and extents, and joins each named element
/// to its heading (UNIV-8112 item 2). Oracle: the folder written here.
#[test]
fn a_headed_keyframes_block_lists_each_headings_frames_and_elements() {
    let files: Vec<(String, String)> = [("main.pr", MOTION_MAIN), ("motion.pr", HEADED_MOTION), ("saving.pr", HEADED_SAVING)]
        .iter()
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect();
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let built = match compile(&Folder { root: ROOT, header: primer_folder::header("map"), files: &handed, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&handed)),
    };
    hold("headed motion", &files, &built);
    let map = &built.map;
    let saving = component(map, "Saving");
    let column = element_on(saving, 3).animation.as_ref().expect("column plays entrance");
    let hero = element_on(saving, 4).animation.as_ref().expect("hero joins entrance");
    let cta = element_on(saving, 5).animation.as_ref().expect("cta joins entrance");
    assert_eq!(column.heading.as_deref(), None);
    assert_eq!(hero.heading.as_deref(), Some("hero"));
    assert_eq!(cta.heading.as_deref(), Some("cta"));
    assert_eq!(hero.keyframes, column.keyframes);
    assert_eq!(cta.keyframes, column.keyframes);

    let entrance = &map.keyframes[column.keyframes as usize];
    assert_eq!(entrance.name, "entrance");
    assert!(entrance.timed);
    let text = |extent: &Extent| cut(text_of(&files, &map.files[extent.file as usize].path), extent.span);
    let rows: Vec<(Option<&str>, String, f64, Option<String>, Vec<(&str, String, bool)>)> = entrance
        .frames
        .iter()
        .map(|frame| {
            let keys = frame.keys.iter().map(|key| (key.property.as_str(), text(&key.value), key.literal)).collect();
            (frame.heading.as_deref(), text(&frame.head), frame.time, frame.curve.as_ref().map(text), keys)
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                Some("hero"),
                "0ms".to_owned(),
                0.0,
                Some("\"ease-in\"".to_owned()),
                vec![("opacity", "0".to_owned(), true), ("translate", "\"0 16\"".to_owned(), true)]
            ),
            (
                Some("hero"),
                "300ms".to_owned(),
                300.0,
                None,
                vec![("opacity", "1".to_owned(), true), ("translate", "\"0 0\"".to_owned(), true)]
            ),
            (Some("cta"), "0ms".to_owned(), 0.0, None, vec![("opacity", "0".to_owned(), true)]),
            (Some("cta"), "450ms".to_owned(), 450.0, None, vec![("opacity", "1".to_owned(), true)]),
        ]
    );
    assert_eq!((entrance.frames[1].at.span.start, entrance.frames[1].at.span.end), (Pos::new(3, 5), Pos::new(4, 22)));
}

const RUNS_MAIN: &str = "\
routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"card\"))

  view
    for e in stack(nav) key=e.id
      Card

component Badge
  view
    text \"Pro\"

component Card
  state picked = false

  action choose
    picked = true

  view
    column
      text font-size=16
        text \"Start free. \"
        text \"$4.99\" font-weight=700
      button id=\"cta\" press=choose
        text \"Continue\"
      row
        Badge
      text \"Footer\"
";

/// A component with a paragraph of styled runs followed by a button, a row
/// holding a component use, and a trailing text keeps every element's source
/// extent, parent link, and view address in step (UNIV-8137).
/// Oracle: `hold` against both the reader and `primer_views::open`'s address table.
#[test]
fn paragraph_of_runs_keeps_following_elements_in_step() {
    let files = vec![("main.pr".to_owned(), RUNS_MAIN.to_owned())];
    let handed = [("main.pr", RUNS_MAIN)];
    let built = match compile(&Folder { root: ROOT, header: primer_folder::header("map"), files: &handed, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&handed)),
    };
    hold("paragraph of runs", &files, &built);

    let card = component(&built.map, "Card");
    let tags: Vec<&str> = card.elements.iter().map(|el| el.tag.as_str()).collect();
    assert_eq!(tags, vec!["column", "text", "button", "text", "row", "text"]);
    let line_of = |needle: &str| u32::try_from(RUNS_MAIN.lines().position(|line| line.contains(needle)).expect("the line") + 1).unwrap();
    assert_eq!(card.elements[1].at.span.start.line, line_of("text font-size=16"));
    assert_eq!(card.elements[2].at.span.start.line, line_of("button id=\"cta\""));
    assert_eq!(card.elements[2].parent, Some(0));
    assert_eq!(card.elements[3].at.span.start.line, line_of("text \"Continue\""));
    assert_eq!(card.elements[3].parent, Some(2));
    assert_eq!(card.elements[4].at.span.start.line, line_of("      row"));
    assert_eq!(card.elements[4].parent, Some(0));
    assert_eq!(card.elements[5].at.span.start.line, line_of("text \"Footer\""));
    assert_eq!(card.elements[5].parent, Some(0));
    assert_eq!(card.uses.len(), 1);
    assert_eq!(card.uses[0].parent, Some(4));
}

/// Goal 2 Ask C1: an empty or comment-only `main.pr` starter compiles cleanly
/// with zero refusals and zero warnings so a brand-new Experience opens on an
/// empty canvas, while a non-empty `main.pr` without a component still refuses
/// with `root.no_component`.
#[test]
fn empty_main_nux_starter_compiles_cleanly() {
    for starter in ["", "   \n\n", "// Empty starter\n"] {
        let handed = [("main.pr", starter)];
        let built = match compile(&Folder { root: ROOT, header: primer_folder::header("empty-starter"), files: &handed, assets: &[], drawings: &[] }) {
            Compiled::Built(built) => built,
            Compiled::Refused(refused) => panic!("starter {starter:?} refused:\n{}", refused.text(&handed)),
        };
        assert!(built.warnings.is_empty(), "starter {starter:?} warnings: {:?}", built.warnings);
        let tables = decode_plan(&built.plan).expect("empty starter plan decodes");
        let _plan = Plan::load(tables, &provides(&decode_plan(&built.plan).expect("again"))).expect("empty starter plan loads");
    }

    let non_empty_no_component = [("main.pr", "style Card\n  opacity=1\n")];
    match compile(&Folder { root: ROOT, header: primer_folder::header("no-comp"), files: &non_empty_no_component, assets: &[], drawings: &[] }) {
        Compiled::Built(_) => panic!("non-empty main.pr with no component must still refuse"),
        Compiled::Refused(refused) => {
            assert!(refused.refusals.iter().any(|r| r.id == "root.no_component"), "{:?}", refused.refusals);
        }
    }
}

#[test]
fn map_and_built_expose_web_surface_routes_and_transitions() {
    let source = r#"
routes nav
  paywall "/paywall"
  web_checkout "/checkout"  surface="web"
  done "/done"

event web landed(utm: option<string>)
event client upgrade_tapped()

component App
  on landed
    open_web
  on upgrade_tapped
    open_paywall
  action open_paywall
    nav = push(nav, path("paywall"))
  action open_web(utm: option<string>)
    nav = push(nav, path("web_checkout"))
  action go_web
    nav = push(nav, path("web_checkout"))
  action finish
    nav = replace(nav, path("done"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(go_web=go_web)
      if e.name == "web_checkout"
        WebCheckout(done=finish)
      if e.name == "done"
        Done(close=leave)

component Paywall
  props
    go_web: action
  view
    button press=go_web
      text "Checkout"

component WebCheckout
  props
    done: action
  view
    column
      box id="checkout_slot"
        text "Checkout"
      button press=done
        text "Finish"

component Done
  props
    close: action
  view
    button press=close
      text "Done"
"#;
    let handed = [("main.pr", source)];
    let built = match compile(&Folder {
        root: ROOT,
        header: primer_folder::header("web-surface-map"),
        files: &handed,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&handed)),
    };

    assert!(built.has_web_surface());
    assert_eq!(built.web_entry_event.as_deref(), Some("landed"));
    assert_eq!(built.web_routes(), vec!["web_checkout"]);
    assert_eq!(built.native_to_web_transitions(), vec!["paywall"]);
    assert_eq!(
        built.page_surfaces(),
        vec![
            ("paywall", "Paywall", primer_plan::RouteSurface::Default),
            ("web_checkout", "WebCheckout", primer_plan::RouteSurface::Web),
            ("done", "Done", primer_plan::RouteSurface::Default),
        ]
    );

    assert!(built.map.has_web_surface);
    assert_eq!(built.map.web_entry_event.as_deref(), Some("landed"));
    assert_eq!(built.map.web_routes, vec!["web_checkout"]);
    assert_eq!(built.map.native_to_web_transitions, vec!["paywall"]);
    assert_eq!(built.map.flow.routes.len(), 3);
    assert_eq!(built.map.flow.routes[0].name, "paywall");
    assert_eq!(built.map.flow.routes[0].surface, syn::RouteSurface::Default);
    assert_eq!(built.map.flow.routes[1].name, "web_checkout");
    assert_eq!(built.map.flow.routes[1].surface, syn::RouteSurface::Web);
    assert_eq!(built.map.flow.routes[2].name, "done");
    assert_eq!(built.map.flow.routes[2].surface, syn::RouteSurface::Default);

    let json = built.map.json();
    assert!(json.contains("\"hasWebSurface\":true"), "{json}");
    assert!(json.contains("\"webEntryEvent\":\"landed\""), "{json}");
    assert!(json.contains("\"webRoutes\":[\"web_checkout\"]"), "{json}");
    assert!(json.contains("\"nativeToWebTransitions\":[\"paywall\"]"), "{json}");
    assert!(json.contains("\"name\":\"paywall\",\"component\":0,\"surface\":\"default\""), "{json}");
    assert!(json.contains("\"name\":\"web_checkout\",\"component\":1,\"surface\":\"web\""), "{json}");
    assert!(json.contains("\"name\":\"done\",\"component\":2,\"surface\":\"default\""), "{json}");
}
