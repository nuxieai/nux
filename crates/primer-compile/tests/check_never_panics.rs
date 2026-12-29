//! Damaged programs never panic the checker, on a small stack, and every
//! refusal it gives is one of the table's, in a file of the program, and
//! no more than the cap. One that happens to check clean holds nothing
//! that stands for what was refused.

mod support;

use primer_compile::check_with_work;
use primer_compile::limits::MAX_REFUSALS;
use primer_compile::refusals::Refusal;
use primer_compile::refusals;

const STILLWATER: &[(&str, &str)] = &[
    ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
    ("main.test.pr", include_str!("../fixtures/stillwater/main.test.pr")),
    ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
];

/// Pieces a damaged program is built from: words and names of the
/// language and of Stillwater, marks, and words from other languages.
const PIECES: &[&str] = &[
    "component", "use", "from", "shape", "resource", "extern", "runs", "outcomes", "send", "mutation", "let", "answers", "fails", "fn", "derive",
    "enum", "props", "state", "action", "view", "routes", "entry", "task", "on", "event", "if", "else", "then", "once",
    "goal", "within", "after", "shown", "do", "when", "every", "change", "next", "for", "match", "and", "or", "not", "none",
    "client", "server", "map", "enum", "variant", "open", "go", "back", "dismiss", "exit", "replace", "pending", "here",
    "offline", "plan", "Plan", "annual", "\"annual\"", "enum<\"annual\", \"monthly\">", "annual_product", "purchase", "product", "owned", "customer", "access",
    "buy", "close", "start", "show_offer", "Paywall", "Offer", "Product", "\"main\"", "\"nux/store\"", "18:00",
    "14d", "6h", "1", "\"text\"", "(", ")", "[", "]", ",", ".", "?.", "??", ":", "=", "==", "->", "-", "+", "?", "…",
    " ", "  ", "\n", "\n  ", "\n    ", "\n      ",
    // Words the checker looks up in the table of forms from other
    // languages.
    "null", "None", "navigate", "bool", "String", "void", "div", "span", "VStack", "Text", "onClick", "style", "key",
    // Names spelled near Stillwater's, and templates in quotes.
    "plna", "Paywal", "offerDue", "OFFER_DUE", "purchse", "anual", "\"${plan}\"", "${", "\\$", "$",
    // Names other files declare, and `use` lines, so a file may lack one.
    "Done", "Thanks", "Paywall", "monthly", "use Done from \"done\"\n", "use Plan from \"paywall\"\n",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }
}

/// Checks `files` on a thread with a small stack, and requires what any
/// result must be. Gives the refusals, if any.
fn checked_on_a_small_stack(stack: usize, files: Vec<(String, String)>) -> Vec<Refusal> {
    let paths: Vec<String> = files.iter().map(|(path, _)| path.trim_end_matches(".pr").to_string()).collect();
    let checking = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            check_with_work(&handed, "main")
        })
        .expect("a thread");
    let (result, work) = checking.join().unwrap_or_else(|_| panic!("the checker panicked"));
    // No program takes more than its budget.
    assert!(work.spent <= work.budget + 1, "{work:?}");
    let refusals = match result {
        Ok(program) => {
            support::assert_whole(&program);
            return Vec::new();
        }
        Err(refused) => refused.refusals,
    };
    assert!(!refusals.is_empty() && refusals.len() <= MAX_REFUSALS, "{refusals:#?}");
    for refusal in &refusals {
        assert!(refusals::kind_of(refusal.id).is_some(), "{refusal:?}");
        let known = paths.contains(&refusal.file) || refusal.file.starts_with("nuxie/") || refusal.file == "main";
        assert!(known, "{refusal:?}");
    }
    refusals
}

#[test]
fn damaged_stillwater_never_panics() {
    let mut rng = Rng(0x6368_6563_6b65_7221);
    for _ in 0..1500 {
        let mut files: Vec<(String, String)> = STILLWATER.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect();
        for _ in 0..=rng.below(4) {
            let which = rng.below(files.len());
            let mut chars: Vec<char> = files[which].1.chars().collect();
            let at = rng.below(chars.len().saturating_add(1));
            match rng.below(5) {
                0 if at < chars.len() => {
                    let end = (at + rng.below(30)).min(chars.len());
                    chars.drain(at..end);
                }
                1 | 2 => {
                    let piece = PIECES[rng.below(PIECES.len())];
                    for (offset, c) in piece.chars().enumerate() {
                        chars.insert(at + offset, c);
                    }
                }
                3 => {
                    // Swap two lines.
                    let text: String = chars.iter().collect();
                    let mut lines: Vec<&str> = text.split('\n').collect();
                    let (a, b) = (rng.below(lines.len()), rng.below(lines.len()));
                    lines.swap(a, b);
                    chars = lines.join("\n").chars().collect();
                }
                _ if at + 1 < chars.len() => chars.swap(at, at + 1),
                _ => {}
            }
            files[which].1 = chars.into_iter().collect();
        }
        checked_on_a_small_stack(256 << 10, files);
    }
}

/// Programs whose parts point at each other in every way the checker
/// follows.
#[test]
fn loops_never_panic() {
    let programs: &[&[(&str, &str)]] = &[
        &[("main.pr", "use B from \"b\"\ncomponent App\n"), ("b.pr", "use App from \"main\"\ncomponent B\n")],
        &[("main.pr", "use main from \"main\"\ncomponent App\n")],
        &[("main.pr", "shape A\n  b: B\nshape B\n  a: A[]\ncomponent App\n")],
        &[("main.pr", "fn f(x: number): number = f(x)\ncomponent App\n")],
        &[("main.pr", "derive a = a\ncomponent App\n")],
        &[("main.pr", "component App\n  state s = s\n  derive d = d\n")],
        &[("main.pr", "component App\n  action a\n    a\n")],
        &[("main.pr", "shape R\n  ok: boolean\nsend x(): R  needs client\ncomponent App\n  mutation m: R  then a\n  action a\n    send m = x()\n")],
        &[("main.pr", "routes nav\n  r \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      App\n")],
        // What runs later, reading what is out of its reach.
        &[(
            "main.pr",
            "routes nav\n  r \"/r\"\n\ncomponent App\n  state s: option<string> = none\n  action a(p: string)\n    if s != none\n      exit\n  task w  when s != none\n    after(3d, a(match s { case some(s) => s, case none => p }))\n  view\n    for e in stack(nav) key=e.id\n      B(close=a(p))\n\ncomponent B\n  props\n    close: action\n",
        )],
        &[("main.pr", "")],
        &[],
    ];
    for program in programs {
        let files = program.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect();
        checked_on_a_small_stack(256 << 10, files);
    }
}

/// Programs that read names other files declare without a `use`, from
/// files whose paths no quoted text holds as written, or no `use` can name.
#[test]
fn lacking_words_never_panic() {
    let reads = "routes nav\n  done \"/\"\n\ncomponent App\n  derive y = twice(1)\n  state z: option<Plan> = none\n  view\n    for e in stack(nav) key=e.id\n      Done\n";
    let declares = "component Done\nshape Plan\n  id: string\nfn twice(x: number): number = x\n";
    for path in ["do\0ne.pr", "${x}.pr", "\".pr", "\\.pr", "\n.pr", ".pr", "main2", "nuxie/x.pr"] {
        let files = vec![("main.pr".to_string(), reads.to_string()), (path.to_string(), declares.to_string())];
        checked_on_a_small_stack(256 << 10, files);
    }
    let twice = vec![
        ("main.pr".to_string(), reads.to_string()),
        ("a.pr".to_string(), declares.to_string()),
        ("b.pr".to_string(), format!("{declares}{declares}")),
    ];
    checked_on_a_small_stack(256 << 10, twice);
}

/// The deepest expressions and types the reader allows are checked
/// within a bounded stack.
#[test]
fn the_deepest_trees_the_reader_allows() {
    let depth = 100;
    let programs = [
        format!("component App\n  derive d = {}true\n", "not ".repeat(depth)),
        format!("component App\n  derive d = {}1{}\n", "[".repeat(depth), "]".repeat(depth)),
        format!("component App\n  derive d = {}1{}\n", "(1 + ".repeat(depth), ")".repeat(depth)),
        format!("component App\n  state s: number{} = none\n", "[]?".repeat(depth / 2)),
        format!("component App\n  derive d = {}1{}\n", "true ? ".repeat(depth / 2), " : 1".repeat(depth / 2)),
        format!("component App\n  derive d = x{}\n", ".y".repeat(depth)),
    ];
    for program in programs {
        checked_on_a_small_stack(2 << 20, vec![("main.pr".to_string(), program)]);
    }
}

/// A `match` with ten thousand cases, in an action, in the steps of a send
/// and in a view: its cases are one flat list, read on a small stack, and
/// the `match` is refused once for choosing by a duration, not an option,
/// enum, string, or number.
#[test]
fn a_match_of_very_many_cases_is_flat() {
    let count = 10_000;
    let writes: String = (0..count).map(|i| format!("      k -> n = {i}\n")).collect();
    let action = format!("component App\n  state d = 0s\n  derive k = 0s\n  state n = 0\n  action a\n    match d\n{writes}      else -> n = 0\n");
    let refusals = checked_on_a_small_stack(256 << 10, vec![("main.pr".to_string(), action)]);
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["match.subject"], "{refusals:#?}");
    let tells: String = (0..count).map(|i| format!("    k -> told(n={i})\n")).collect();
    let steps = format!("derive k = 0s\nsend told(n: number)  needs server\nsend note(d: duration)  needs server\n  match d\n{tells}    else -> told(n=0)\ncomponent App\n");
    let refusals = checked_on_a_small_stack(256 << 10, vec![("main.pr".to_string(), steps)]);
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["match.subject"], "{refusals:#?}");
    let shows: String = (0..count).map(|i| format!("        k -> text \"{i}\"\n")).collect();
    let view = format!("component App\n  state n = 0\n\ncomponent Many\n  state d = 0s\n  derive k = 0s\n  view\n    column\n      match d\n{shows}        else -> text \"many\"\n");
    let refusals = checked_on_a_small_stack(256 << 10, vec![("main.pr".to_string(), view)]);
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["match.subject"], "{refusals:#?}");
}

/// A value's type is worked out from what it reads, so a chain of
/// declarations that each wrap the one before in a list would build a type
/// one level deeper for each. The checker builds no type past its limit:
/// the first list that would pass it is refused, once, and the chain
/// after it is not refused again.
#[test]
fn a_chain_of_values_each_a_list_of_the_one_before() {
    let count = 1500;
    let derives: String = (1..count).map(|i| format!("  derive d{i} = [d{}]\n", i - 1)).collect();
    let facts: String = (1..count).map(|i| format!("derive f{i} = [f{}]\n", i - 1)).collect();
    // `d{i}` is `i` lists around a number, `i + 1` levels deep. The first
    // line past the limit: `d{MAX}` on line MAX + 2, and `f{MAX}` on line
    // MAX + 1.
    let max = primer_plan::limits::MAX_VALUE_DEPTH as usize;
    let programs = [
        (format!("component App\n  derive d0 = 1\n{derives}"), max + 2),
        (format!("derive f0 = 1\n{facts}component App\n"), max + 1),
    ];
    for (program, line) in programs {
        let refusals = checked_on_a_small_stack(256 << 10, vec![("main.pr".to_string(), program)]);
        assert_eq!(refusals.len(), 1, "{refusals:#?}");
        assert_eq!(refusals[0].id, "limit.type_nesting");
        assert_eq!(refusals[0].at.start.line, u32::try_from(line).unwrap());
    }
}
