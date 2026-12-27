//! Declarations a library may write, generated from the grammar of declared
//! types: each shape a type can take, in each place a library declares one
//! (a resource, a source a host answers, a function worked out from a body,
//! a told send, a send with an answer type and the shape it answers, a
//! shape's field, a component's prop).
//! Each is checked with a small program that uses it in the ways a program
//! can, and every program that checks clean must be whole, by the walker
//! that visits every type and expression of a checked program
//! (`support::placeholders`).
//!
//! The generator is seeded, so each run checks the same programs.

mod support;

use primer_compile::check;

/// A small seeded generator (xorshift64*), so the test needs no crate.
struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap()).unwrap()
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

/// The enum the declared types write in place.
const ENUM: &str = "enum<\"a\", \"b\">";

/// Every word a declared type is built from: the core's, a shape in reach,
/// an enum, and words that are no type (`variant`, `open`), which are
/// refused.
const LEAVES: &[&str] = &["number", "string", "boolean", "duration", "moment", "Product", ENUM, "variant", "open", "action"];

/// What a map is keyed by: an enum, and words that key no map.
const KEYS: &[&str] = &["name", ENUM, "number"];

/// A declared type, nesting at most `depth` deep.
fn ty(seeded: &mut Seeded, depth: usize) -> String {
    if depth == 0 || seeded.below(3) == 0 {
        return seeded.pick(LEAVES).to_string();
    }
    match seeded.below(4) {
        0 => format!("{}[]", ty(seeded, depth - 1)),
        1 => support::option_of(&ty(seeded, depth - 1)),
        2 => format!("map({}, {})", seeded.pick(KEYS), ty(seeded, depth - 1)),
        _ => format!("action({})", ty(seeded, depth - 1)),
    }
}

/// A value of a declared type, written out, when one can be.
fn value(ty: &str) -> Option<String> {
    if support::is_option(ty) {
        return Some("none".to_string());
    }
    if ty.ends_with("[]") {
        return Some("[]".to_string());
    }
    Some(
        match ty {
            "number" => "1",
            "string" => "\"s\"",
            "boolean" => "true",
            "duration" => "1s",
            ENUM => "\"a\"",
            "variant" => "a",
            "Product" => "Product(id=\"p\")",
            "action" => "leave",
            _ => return None,
        }
        .to_string(),
    )
}

/// One library declaration, and the programs that use it.
struct Case {
    library: String,
    /// The names `main` brings in from the library.
    names: &'static str,
    /// Each a set of members of the root, or of `Box` for a prop.
    uses: Vec<Use>,
}

enum Use {
    /// Members of the root.
    Root(String),
    /// A prop of `Box` of the type given, filled on the root's row, and
    /// members of `Box`.
    Prop { ty: String, fill: String, members: String },
}

/// What reads a value of a declared type: itself, an index, a field, a
/// fallback.
fn reads(of: &str) -> Vec<String> {
    vec![
        format!("  derive d = {of}\n"),
        format!("  derive d = {of}[\"a\"]\n"),
        format!("  derive d = match first({of}) {{ case some(x) => x, case none => 1 }}\n"),
        format!("  derive d = match {of}.at(0) {{ case some(x) => x, case none => 1 }}\n"),
        format!("  derive d = match {of}.x {{ case some(x) => x, case none => 1 }}\n"),
        format!("  derive d = match {of}.x {{ case some(x) => x, case none => \"s\" }}\n"),
        format!("  derive d = {of}.x == true\n"),
        format!("  derive d = {of}.x\n"),
        format!("  derive d = {of} != none\n"),
        format!("  derive d = [{of}]\n"),
    ]
}

fn case(seeded: &mut Seeded, kind: usize) -> Case {
    let t = ty(seeded, 3);
    let u = ty(seeded, 3);
    let side = seeded.pick(&["client", "server"]);
    let given = value(&t).unwrap_or_else(|| "1".to_string());
    let root = |members: Vec<String>| members.into_iter().map(Use::Root).collect::<Vec<_>>();
    // A source is asked in the root, and what it answers is read there.
    let asked = |call: &str| {
        reads("now").into_iter().map(|read| Use::Root(format!("  resource now = {call}\n{read}"))).collect::<Vec<_>>()
    };
    match kind {
        0 => Case { library: format!("resource {side} r: {t}\n"), names: "r", uses: root(reads("r")) },
        1 => Case {
            library: format!("source {side} f(p: {ENUM}, x: {t}): {u}\n"),
            names: "f",
            uses: asked(&format!("f(\"a\", {given})")),
        },
        2 => Case {
            library: format!("source {side} f(x: {t}): {u}\n"),
            names: "f",
            uses: asked(&format!("f({given})")),
        },
        3 => Case {
            library: format!("source {side} f(p: {ENUM}, x: {t}, y: {t}): {u}\n"),
            names: "f",
            uses: asked(&format!("f(\"a\", x={given}, y={given})")),
        },
        4 => Case {
            library: format!("source {side} f(x: {t}): {u}\n"),
            names: "f",
            uses: asked(&format!("f(x={given})")),
        },
        5 => {
            let body = value(&u).unwrap_or_else(|| "x".to_string());
            Case {
                library: format!("fn f(x: {t}): {u} = {body}\nfn g(x: {t}): {t} = x\n"),
                names: "f, g",
                uses: root([reads(&format!("f({given})")), reads(&format!("g({given})"))].concat()),
            }
        }
        6 => Case {
            library: format!("send s(x: {t})  needs server\n"),
            names: "s",
            uses: root(vec![format!("  action fire\n    s({given})\n"), format!("  action fire\n    s(x={given})\n")]),
        },
        7 => {
            let sends = format!("  mutation got: A\n  action fire\n    send got = e({given})\n");
            let mut uses = vec![
                sends.clone(),
                format!("  mutation got: A  then leave\n  action fire\n    send got = e({given})\n"),
            ];
            uses.extend(reads("got.y").into_iter().map(|read| format!("{sends}{read}")));
            Case { library: format!("shape A\n  y: {u}\nsend {side} e(x: {t}): A\n"), names: "e, A", uses: root(uses) }
        }
        8 => Case {
            library: format!("shape S\n  f: {t}\n"),
            names: "S",
            uses: root(vec![format!("  derive d = S(f={given})\n"), format!("  derive d = S(f={given}).f\n")]),
        },
        _ => Case {
            library: String::new(),
            names: "",
            uses: vec![
                Use::Prop { ty: t.clone(), fill: given.clone(), members: "  action run\n    p\n".to_string() },
                Use::Prop {
                    ty: t.clone(),
                    fill: given.clone(),
                    members: "  action run\n    match p\n      case some(p)\n        p\n      case none\n".to_string(),
                },
                Use::Prop { ty: t.clone(), fill: "none".to_string(), members: "  derive d = p\n".to_string() },
                Use::Prop { ty: t.clone(), fill: given.clone(), members: "  derive d = [p]\n".to_string() },
                Use::Prop { ty: t, fill: given, members: "  state s = p\n".to_string() },
            ],
        },
    }
}

/// The files of a program that uses `case` one way.
fn program(case: &Case, using: &Use) -> (String, String) {
    let library = format!("shape Product\n  id: string\n{}", case.library);
    let bring = if case.names.is_empty() { String::new() } else { format!("use {} from \"lib\"\n", case.names) };
    let (table, members, view, rest) = match using {
        Use::Root(members) => (String::new(), members.clone(), String::new(), String::new()),
        Use::Prop { ty, fill, members } => (
            "routes nav\n  box \"/\"\n\n".to_string(),
            String::new(),
            format!("  view\n    for e in stack(nav) key=e.id\n      Box(p={fill})\n"),
            format!("component Box\n  props\n    p: {ty}\n{members}"),
        ),
    };
    let main = format!(
        "use Product from \"lib\"\n{bring}{table}component App\n{members}  action leave\n    exit\n{view}{rest}"
    );
    (main, library)
}

#[test]
fn every_clean_program_using_a_generated_declaration_is_whole() {
    let mut seeded = Seeded(0x9E37_79B9_7F4A_7C15);
    let kinds = 10;
    let mut checked = 0usize;
    let mut clean = vec![0usize; kinds];
    for round in 0..300 {
        for kind in 0..kinds {
            let case = case(&mut seeded, kind);
            for using in &case.uses {
                let (main, library) = program(&case, using);
                checked += 1;
                let Ok(program) = check(&[("main.pr", &main), ("lib.pr", &library)], "main") else { continue };
                clean[kind] += 1;
                let found = support::placeholders(&program);
                assert!(
                    found.is_empty(),
                    "round {round}: a clean program holds what only a refused one may: {found:#?}\n--- main.pr\n{main}\n--- lib.pr\n{library}"
                );
            }
        }
    }
    // Each place a declaration is written is used cleanly many times, so the
    // walk above is not of refusals alone.
    assert!(clean.iter().all(|&count| count >= 20), "too few clean programs of a kind: {clean:?} of {checked}");
}
