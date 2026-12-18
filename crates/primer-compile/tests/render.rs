//! The two forms a [`Refused`] value is written in: text and JSON. Each
//! is held to the value it was written from, never to the words of a
//! message or a fix: the JSON parses and holds exactly what the value
//! holds, and the text names each refusal's place and id, with carets
//! under exactly the columns its span covers.
//!
//! The JSON is read here by a strict reader written from the JSON grammar
//! ([`json`]), not by the renderer's code: the crate's lock has a JSON
//! library, but its Bazel dependency graph does not give it to this
//! crate, and adding it means repinning the editor's whole graph.

mod support;

use json::Value;
use primer_compile::refusals::{self, Edit, Fault, Place, Refusal, Refused, Spot, Stage};
use primer_compile::syntax::{Pos, Span};

const MAIN: &str = "component App\n  state count = 1\n  derive label = \"one\n  state é = 2\n";
const OTHER: &str = "component Other\n  state x = 1\n";

fn files() -> [(&'static str, &'static str); 2] {
    [("main.pr", MAIN), ("other.pr", OTHER)]
}

fn span(line: u32, column: u32, end_line: u32, end_column: u32) -> Span {
    Span::new(Pos::new(line, column), Pos::new(end_line, end_column))
}

/// A value that uses every field: an edit, another place, a span over
/// several lines, an empty span about a whole file, a fault with a place
/// and one without, refusals cut from the list, a refusal that counts
/// more like it, and text that JSON must escape.
fn sample() -> Refused {
    Refused {
        refusals: vec![
            Refusal {
                id: "use.not_found",
                file: "main".to_string(),
                at: span(1, 1, 1, 1),
                message: "a whole file".to_string(),
                write: None,
                fix: "a fix".to_string(),
                also: Vec::new(),
                repeats: 0,
                written: None,
                path: Vec::new(),
                ways: 1,
            },
            Refusal {
                id: "name.declared_twice",
                file: "main".to_string(),
                at: span(2, 9, 2, 14),
                message: "quotes \" and a backslash \\ and a line\nbreak, a tab\t, a bell \u{7}, and é ✓".to_string(),
                write: Some(Edit { at: span(2, 9, 2, 14), text: "total \"x\"".to_string() }),
                fix: "write \\ this".to_string(),
                also: vec![
                    Place { file: "other".to_string(), at: span(2, 9, 2, 10), note: "the other `x`".to_string() },
                    Place { file: "main".to_string(), at: span(1, 11, 1, 14), note: "and é here".to_string() },
                ],
                repeats: 0,
                written: None,
                path: Vec::new(),
                ways: 1,
            },
            Refusal {
                id: "syntax.unexpected",
                file: "main".to_string(),
                at: span(3, 18, 4, 3),
                message: "over two lines".to_string(),
                write: None,
                fix: "close it".to_string(),
                also: Vec::new(),
                repeats: 0,
                written: None,
                path: Vec::new(),
                ways: 1,
            },
            Refusal {
                id: "type.mismatch",
                file: "main".to_string(),
                at: span(4, 9, 4, 10),
                message: "after é".to_string(),
                write: None,
                fix: "f".to_string(),
                also: Vec::new(),
                repeats: 9,
                written: None,
                path: Vec::new(),
                ways: 1,
            },
        ],
        faults: vec![
            Fault { detail: "a detail with \"quotes\" and a\nbreak".to_string(), place: Some(Spot { file: "other".to_string(), at: span(2, 3, 2, 8) }) },
            Fault { detail: "nowhere".to_string(), place: None },
        ],
        more: 21,
        stage: Stage::Checking,
        ran_out: false,
    }
}

fn at_json(value: &Value) -> Span {
    let pos = |pos: &Value| {
        let number = |key: &str| u32::try_from(pos[key].as_u64().expect("a whole number")).expect("in range");
        Pos::new(number("line"), number("column"))
    };
    Span::new(pos(&value["start"]), pos(&value["end"]))
}

fn text_json(value: &Value) -> &str {
    value.as_str().unwrap_or_else(|| panic!("{value:?} is not a string"))
}

/// The JSON form parses, and holds exactly what the value holds, field by
/// field, with nothing more.
#[test]
fn the_json_form_holds_the_value() {
    let refused = sample();
    let json = json::parse(&refused.json()).expect("the JSON form parses");
    let Refused { refusals, faults, more, stage, ran_out } = &refused;
    let object = json.as_object().expect("an object");
    assert_eq!(object.len(), 5, "{json:?}");
    assert_eq!(text_json(&json["stage"]), stage.name());
    assert!(matches!(json["ran_out"], json::Value::Bool(written) if written == *ran_out), "{json:?}");
    assert_eq!(json["more"].as_u64(), Some(*more as u64));
    let listed = json["refusals"].as_array().expect("a list");
    assert_eq!(listed.len(), refusals.len());
    for (refusal, written) in refusals.iter().zip(listed) {
        let Refusal { id, file, at, message, write, fix, also, repeats, written: _, path: _, ways: _ } = refusal;
        assert_eq!(written.as_object().expect("an object").len(), 10, "{written:?}");
        assert_eq!(written["repeats"].as_u64(), Some(*repeats as u64));
        let kind = refusals::kind_of(id).expect("a kind in the table");
        assert_eq!(text_json(&written["rule"]), kind.rule);
        assert_eq!(text_json(&written["id"]), *id);
        assert_eq!(text_json(&written["file"]), file);
        assert_eq!(at_json(written), *at);
        assert_eq!(text_json(&written["message"]), message);
        assert_eq!(text_json(&written["fix"]), fix);
        match write {
            Some(Edit { at, text }) => {
                assert_eq!(written["write"].as_object().expect("an edit").len(), 3);
                assert_eq!(at_json(&written["write"]), *at);
                assert_eq!(text_json(&written["write"]["text"]), text);
            }
            None => assert!(written["write"].is_null()),
        }
        let places = written["also"].as_array().expect("a list");
        assert_eq!(places.len(), also.len());
        for (place, written) in also.iter().zip(places) {
            let Place { file, at, note } = place;
            assert_eq!(written.as_object().expect("an object").len(), 4);
            assert_eq!(text_json(&written["file"]), file);
            assert_eq!(at_json(written), *at);
            assert_eq!(text_json(&written["note"]), note);
        }
    }
    let listed = json["faults"].as_array().expect("a list");
    assert_eq!(listed.len(), faults.len());
    for (fault, written) in faults.iter().zip(listed) {
        let Fault { detail, place } = fault;
        assert_eq!(written.as_object().expect("an object").len(), 2, "{written:?}");
        assert_eq!(text_json(&written["detail"]), detail);
        match place {
            Some(Spot { file, at }) => {
                assert_eq!(written["place"].as_object().expect("a place").len(), 3);
                assert_eq!(text_json(&written["place"]["file"]), file);
                assert_eq!(at_json(&written["place"]), *at);
            }
            None => assert!(written["place"].is_null()),
        }
    }
}

/// The JSON form of a real program's refusals parses too, and lists each.
#[test]
fn the_json_form_of_a_refused_program_parses() {
    let refused = primer_compile::check(&[("main.pr", "component App\n  state s: string = 1\n")], "main").expect_err("refused");
    let json = json::parse(&refused.json()).expect("the JSON form parses");
    assert_eq!(json["refusals"].as_array().map(Vec::len), Some(refused.refusals.len()));
}

/// The lines of `text` from the one that starts with `header`: the header,
/// then what follows it.
fn after<'t>(text: &'t str, header: &str) -> Vec<&'t str> {
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().position(|line| *line == header).unwrap_or_else(|| panic!("no line `{header}` in:\n{text}"));
    lines[at..].to_vec()
}

/// The count line of `text`: the first line after its last empty line.
fn count(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let empty = lines.iter().rposition(|line| line.is_empty()).map_or(0, |at| at + 1);
    lines.get(empty).unwrap_or_else(|| panic!("no count line in:\n{text}")).to_string()
}

/// The lines of `text` after its count line ([`count`]).
fn after_count(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let empty = lines.iter().rposition(|line| line.is_empty()).map_or(0, |at| at + 1);
    lines[empty + 1..].iter().map(ToString::to_string).collect()
}

/// The source line shown under a header, and the columns its carets
/// cover, counted from one, as a start and the column just past the end.
fn shown(lines: &[&str]) -> (String, u32, u32) {
    let (_, source) = lines[1].split_once(" | ").expect("a source line with its gutter");
    let (_, carets) = lines[2].split_once(" | ").expect("a caret line with its gutter");
    let before = carets.chars().take_while(|c| *c == ' ').count();
    let under = carets.chars().skip(before).take_while(|c| *c == '^').count();
    assert_eq!(before + under, carets.chars().count(), "only spaces and then carets: `{carets}`");
    let start = u32::try_from(before + 1).expect("in range");
    (source.to_string(), start, start + u32::try_from(under).expect("in range"))
}

/// Each refusal is headed by its `file:line:column id`, shows its line
/// with carets under exactly the columns its span covers on that line,
/// and each other place is named by its `file:line:column`. A refusal
/// about a whole file shows no line. The count line counts what was shown
/// and what was found.
#[test]
fn the_text_form_names_each_place_and_covers_its_span() {
    let refused = sample();
    let text = refused.text(&files());
    let source_line = |line: u32| MAIN.lines().nth(line as usize - 1).expect("a line").to_string();

    let whole = after(&text, "main.pr:1:1 use.not_found");
    assert!(!whole[1].contains(" | "), "a refusal about a whole file shows no line:\n{text}");

    let twice = after(&text, "main.pr:2:9 name.declared_twice");
    assert_eq!(shown(&twice), (source_line(2), 9, 14));
    assert!(twice.iter().any(|line| line.trim_start().starts_with("other.pr:2:9 ")), "{text}");
    assert!(twice.iter().any(|line| line.trim_start().starts_with("main.pr:1:11 ")), "{text}");

    // Over two lines: the carets run to the end of the first.
    let over = after(&text, "main.pr:3:18 syntax.unexpected");
    let line = source_line(3);
    assert_eq!(shown(&over), (line.clone(), 18, u32::try_from(line.chars().count()).expect("in range") + 1));

    // A column counts characters: one caret under `é`, which is two bytes.
    let wide = after(&text, "main.pr:4:9 type.mismatch");
    assert_eq!(shown(&wide), (source_line(4), 9, 10));

    let counted = count(&text);
    // Six listed, nine more like the last one, and 21 more.
    assert!(counted.starts_with("6 of 36 shown"), "{counted}");
}

/// Each fault is headed by its `file:line:column`, shows its line with
/// carets under exactly the columns its place covers, and has its detail
/// on a line of its own; one with no place has neither. The words that
/// say it is the compiler's mistake are one line, written once before the
/// faults, whatever their number.
#[test]
fn the_text_form_shows_each_fault_and_its_detail() {
    let refused = sample();
    let text = refused.text(&files());
    let lines: Vec<&str> = text.lines().collect();
    let placed = after(&text, "other.pr:2:3 compiler fault");
    let source = OTHER.lines().nth(1).expect("a line").to_string();
    assert_eq!(shown(&placed), (source, 3, 8));
    let detail = |fault: &Fault| format!("  detail: {}", fault.detail.replace('\n', "\\u{a}"));
    assert_eq!(placed[3], detail(&refused.faults[0]), "{text}");
    let nowhere = after(&text, "compiler fault");
    assert_eq!(nowhere[1], detail(&refused.faults[1]), "{text}");
    // Between the refusals' last empty line and the first fault: the one
    // line that says whose mistake it is, and an empty line.
    let first = lines.iter().position(|line| *line == "other.pr:2:3 compiler fault").expect("the first fault");
    assert_eq!((lines[first - 1], lines[first - 3]), ("", ""), "{text}");
    assert!(!lines[first - 2].is_empty(), "{text}");
    assert_eq!(lines.iter().filter(|line| line.starts_with("  detail: ")).count(), refused.faults.len(), "{text}");
}

/// The rule of each id the refusals name is printed once, in the order
/// the ids first appear, as `id: rule`, after the refusals and before the
/// count and the line naming `nux explain`: here three refusals of two
/// ids.
#[test]
fn the_text_form_gives_each_ids_rule_once() {
    let base = sample().refusals[3].clone();
    let named = |id: &'static str| Refusal { id, ..base.clone() };
    let refused = Refused {
        refusals: vec![named("type.mismatch"), named("name.unknown"), named("type.mismatch")],
        faults: Vec::new(),
        more: 0,
        stage: Stage::Checking,
        ran_out: false,
    };
    let text = refused.text(&files());
    let rule = |id: &str| {
        let kind = refusals::kind_of(id).expect("a kind in the table");
        format!("{}: {}", kind.id, kind.rule)
    };
    let lines: Vec<&str> = text.lines().collect();
    let rules: Vec<&str> = lines.iter().copied().filter(|line| refusals::ALL.iter().any(|kind| line.starts_with(&format!("{}: ", kind.id)))).collect();
    assert_eq!(rules, [rule("type.mismatch"), rule("name.unknown")], "{text}");
    let first = lines.iter().position(|line| *line == rules[0]).expect("the first rule");
    let heads = lines.iter().rposition(|line| line.starts_with("main.pr:")).expect("a refusal's head");
    assert!(heads < first, "{text}");
    assert_eq!((lines[first + 2], lines.len()), ("", first + 5), "the rules, an empty line, the count, then `nux explain`:\n{text}");
}

/// The JSON and text forms of a program the emitter faults on hold the
/// fault, and no refusal.
#[test]
fn a_fault_is_rendered_apart_from_the_refusals() {
    let refused = Refused { refusals: Vec::new(), more: 0, ..sample() };
    let json = json::parse(&refused.json()).expect("the JSON form parses");
    assert_eq!(json["refusals"].as_array().map(Vec::len), Some(0));
    assert_eq!(json["faults"].as_array().map(Vec::len), Some(2));
    let text = refused.text(&files());
    assert!(text.lines().last().expect("a last line").starts_with("2 compiler faults."), "{text}");
    assert!(!text.contains("nux explain"), "{text}");
}

/// The text form of refusals listed, after its count line.
fn closing(refusals: Vec<Refusal>) -> Vec<String> {
    let refused = Refused { refusals, faults: Vec::new(), more: 0, stage: Stage::Checking, ran_out: false };
    after_count(&refused.text(&files()))
}

/// After the count, one line names `nux explain` with the first listed id
/// that has a kind, so it can be copied as it is, however often that id is
/// listed and whatever ids with no kind come before it; when the listed
/// refusals name another id with a kind, the same line goes on to say so,
/// and stays one line.
#[test]
fn the_text_form_ends_by_naming_nux_explain() {
    let base = sample().refusals[3].clone();
    let named = |id: &'static str| Refusal { id, repeats: 0, ..base.clone() };
    let command = |id: &str| format!("`nux explain {id}` ");

    let one = closing(vec![named("type.mismatch")]);
    assert_eq!(one.len(), 1, "{one:?}");
    assert!(one[0].starts_with(&command("type.mismatch")) && one[0].ends_with('.'), "{one:?}");
    assert_eq!(closing(vec![named("type.mismatch"), named("type.mismatch")]), one);
    assert_eq!(closing(vec![named("made.up"), named("type.mismatch"), named("made.up")]), one);

    let several = closing(vec![named("made.up"), named("type.mismatch"), named("name.unknown"), named("type.mismatch")]);
    assert_eq!(several.len(), 1, "{several:?}");
    let said = one[0].strip_suffix('.').expect("a sentence");
    assert!(several[0].starts_with(&format!("{said}; ")) && several[0].ends_with('.'), "{several:?}");
    assert_eq!(closing(vec![named("name.unknown"), named("type.mismatch")])[0], several[0].replace("type.mismatch", "name.unknown"));
}

/// No line names `nux explain` when no listed refusal's id has a kind:
/// with faults alone, or with ids that have none.
#[test]
fn no_line_names_nux_explain_without_an_id_of_a_kind() {
    let base = sample().refusals[3].clone();
    let named = |id: &'static str| Refusal { id, repeats: 0, ..base.clone() };
    assert!(refusals::kind_of("made.up").is_none());
    assert_eq!(closing(vec![named("made.up"), named("made.up.too")]), Vec::<String>::new());
    let faults = Refused { refusals: Vec::new(), more: 0, ..sample() };
    assert!(after_count(&faults.text(&files())).is_empty());
}

/// The carets sit under the terminal cells the span's text takes in the
/// printed line, whatever comes before it or inside it: wide characters
/// take two cells, combining and zero-width ones none, a tab is shown as
/// one space, and a control or a direction character is spelled out and
/// takes the cells of its spelling. Every span over a line of them is
/// tried. What each character is printed as, and its cells, are written
/// out by hand, and only those are trusted.
#[test]
fn the_carets_sit_under_the_cells_of_the_span() {
    // Each character of the line, what it is printed as, and the cells a
    // terminal gives that.
    const LINE: &[(char, &str, usize)] = &[
        (' ', " ", 1),
        ('\t', " ", 1),
        ('s', "s", 1),
        ('\u{1b}', "\\u{1b}", 6),
        ('[', "[", 1),
        ('2', "2", 1),
        ('J', "J", 1),
        (' ', " ", 1),
        ('漢', "漢", 2),
        (' ', " ", 1),
        ('e', "e", 1),
        ('\u{301}', "\u{301}", 0),
        ('字', "字", 2),
        ('\u{7}', "\\u{7}", 5),
        ('\r', "\\u{d}", 5),
        ('\u{200B}', "\u{200B}", 0),
        ('한', "한", 2),
        ('！', "！", 2),
        ('ｱ', "ｱ", 1),
        ('\u{85}', "\\u{85}", 6),
        ('\u{202e}', "\\u{202e}", 8),
        ('😀', "😀", 2),
        ('é', "é", 1),
        ('\u{2066}', "\\u{2066}", 8),
        ('\u{7f}', "\\u{7f}", 6),
        ('\u{200d}', "\u{200d}", 0),
        (' ', " ", 1),
        ('=', "=", 1),
        (' ', " ", 1),
        (';', ";", 1),
    ];
    let line: String = LINE.iter().map(|(c, _, _)| c).collect();
    let printed: String = LINE.iter().map(|(_, shown, _)| *shown).collect();
    let source = format!("component App\n{line}\n");
    let files = [("main.pr", source.as_str())];
    let cells = |from: usize, to: usize| -> usize { LINE[from..to].iter().map(|(_, _, cells)| cells).sum() };
    for start in 0..LINE.len() {
        for end in start + 1..=LINE.len() {
            let column = |index: usize| u32::try_from(index + 1).expect("in range");
            let refused = Refused {
                faults: Vec::new(),
                refusals: vec![Refusal {
                    id: "syntax.unexpected",
                    file: "main".to_string(),
                    at: span(2, column(start), 2, column(end)),
                    message: "a message".to_string(),
                    write: None,
                    fix: "a fix".to_string(),
                    also: Vec::new(),
                    repeats: 0,
                    written: None,
                    path: Vec::new(),
                    ways: 1,
                }],
                more: 0,
                stage: Stage::Reading,
                ran_out: false,
            };
            let text = refused.text(&files);
            let lines = after(&text, &format!("main.pr:2:{} syntax.unexpected", column(start)));
            let (gutter, shown) = lines[1].split_once(" | ").expect("a source line with its gutter");
            let (caret_gutter, carets) = lines[2].split_once(" | ").expect("a caret line with its gutter");
            assert_eq!(shown, printed, "{text}");
            assert_eq!(gutter.chars().count(), caret_gutter.chars().count(), "{text}");
            let before = carets.chars().take_while(|c| *c == ' ').count();
            let under = carets.chars().skip(before).take_while(|c| *c == '^').count();
            assert_eq!(before + under, carets.chars().count(), "only spaces and then carets: `{carets}`");
            assert_eq!(before, cells(0, start), "carets start where the span's text starts, {start}..{end}:\n{text}");
            assert_eq!(under, cells(start, end).max(1), "carets cover the span's cells, {start}..{end}:\n{text}");
        }
    }
}

/// Text from a file or a refusal cannot steer a terminal or break the
/// text form's lines: with ESC, BEL, CR, LF, a C1 control and direction
/// overrides in the file's name, its line, the message, the fix, the
/// edit and the notes, the form holds none of a set of characters written
/// out by hand, and has exactly the lines its layout makes.
#[test]
fn text_from_a_file_or_a_refusal_cannot_steer_the_terminal() {
    const HOSTILE: &str = "a\u{1b}[2J\u{1b}]0;title\u{7}\r\u{9b}31m\u{202e}b\nc\u{2066}d\u{85}e\u{2028}f";
    // Every C0 control but the line feed the form ends its lines with, DEL,
    // every C1 control, and the line, paragraph and direction characters.
    let mut forbidden: Vec<char> = ('\u{0}'..='\u{1f}').filter(|c| *c != '\n').collect();
    forbidden.extend('\u{7f}'..='\u{9f}');
    forbidden.extend(['\u{61c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}']);
    forbidden.extend('\u{202a}'..='\u{202e}');
    forbidden.extend('\u{2066}'..='\u{2069}');

    let file = format!("ma{HOSTILE}in");
    let path = format!("{file}.pr");
    let line = HOSTILE.replace('\n', " ");
    let source = format!("component App\n  state s = \"{line}\"\n");
    let files = [(path.as_str(), source.as_str())];
    let refused = Refused {
        faults: vec![Fault { detail: format!("a detail {HOSTILE}"), place: Some(Spot { file: file.clone(), at: span(2, 3, 2, 8) }) }],
        refusals: vec![
            Refusal {
                id: "syntax.unexpected",
                file: file.clone(),
                at: span(2, 3, 2, 30),
                message: format!("a message {HOSTILE}"),
                write: Some(Edit { at: span(2, 3, 2, 30), text: format!("write {HOSTILE}") }),
                fix: format!("a fix {HOSTILE}"),
                also: vec![
                    Place { file: file.clone(), at: span(1, 1, 1, 10), note: format!("a note {HOSTILE}") },
                    Place { file: file.clone(), at: span(2, 3, 2, 8), note: format!("another {HOSTILE}") },
                ],
                repeats: 0,
                written: None,
                path: Vec::new(),
                ways: 1,
            },
            Refusal {
                id: "syntax.unexpected",
                file: file.clone(),
                at: span(2, 14, 3, 1),
                message: format!("over two lines {HOSTILE}"),
                write: None,
                fix: format!("a fix {HOSTILE}"),
                also: Vec::new(),
                repeats: 0,
                written: None,
                path: Vec::new(),
                ways: 1,
            },
        ],
        more: 0,
        stage: Stage::Reading,
        ran_out: false,
    };
    let text = refused.text(&files);
    let bad: Vec<char> = text.chars().filter(|c| forbidden.contains(c)).collect();
    assert!(bad.is_empty(), "{bad:?} in:\n{text:?}");
    assert!(text.ends_with('\n'), "{text:?}");
    // The first: its head, its line and carets, the message, the edit,
    // its own fix, two other places and an empty line. The second: its head, its line
    // and carets, the message, the fix and an empty line. The rule of
    // their one id and an empty line. The words about faults and an empty
    // line; the fault: its head, its line and carets, its detail and an
    // empty line. Then the count, and the line naming `nux explain`.
    let lines: Vec<&str> = text.split_terminator('\n').collect();
    assert_eq!(lines.len(), 9 + 6 + 2 + 2 + 5 + 2, "{text}");
    assert_eq!(lines[8], "", "{text}");
    assert_eq!(lines[14], "", "{text}");
    assert_eq!(lines[16], "", "{text}");
    assert_eq!(lines[18], "", "{text}");
    assert_eq!(lines[23], "", "{text}");
}

/// The text form says the edit and then the fix, each once: the fix
/// follows an edit only when it is the place's own, which says what the
/// edit does not; with no edit the fix is all there is to say.
#[test]
fn the_fix_follows_the_edit_when_it_says_more() {
    let kind = refusals::NAME_UNKNOWN;
    let edit = Some(Edit { at: span(2, 9, 2, 14), text: "total".to_string() });
    let base = sample().refusals[1].clone();
    let shown = |write: Option<Edit>, fix: &str| {
        let refusal = Refusal { id: kind.id, write, fix: fix.to_string(), also: Vec::new(), repeats: 0, ..base.clone() };
        let one = Refused { refusals: vec![refusal], faults: Vec::new(), more: 0, stage: Stage::Checking, ran_out: false };
        let text = one.text(&files());
        let writes = text.lines().filter(|line| line.starts_with("  write:")).count();
        let fixes: Vec<usize> = text.lines().enumerate().filter(|(_, line)| line.starts_with("  fix:")).map(|(index, _)| index).collect();
        let write_at = text.lines().position(|line| line.starts_with("  write:"));
        (writes, fixes, write_at)
    };
    // An edit with the kind's general remedy: the edit alone.
    let (writes, fixes, _) = shown(edit.clone(), kind.fix);
    assert_eq!((writes, fixes.len()), (1, 0));
    // An edit with a fix of the place's own: the edit, then the fix.
    let (writes, fixes, write_at) = shown(edit, "Declare `total` in this component.");
    assert_eq!((writes, fixes.len()), (1, 1));
    assert!(write_at.is_some_and(|write| fixes[0] == write + 1));
    // No edit: the fix, the general one or the place's own.
    for fix in [kind.fix, "Declare `total` in this component."] {
        let (writes, fixes, _) = shown(None, fix);
        assert_eq!((writes, fixes.len()), (0, 1));
    }
}

#[test]
fn the_count_line_counts_what_was_found() {
    let last = |refused: &Refused| count(&refused.text(&files()));
    let none_counted = |refused: Refused| Refused { refusals: refused.refusals.into_iter().map(|refusal| Refusal { repeats: 0, ..refusal }).collect(), ..refused };
    let one = none_counted(Refused { more: 0, faults: Vec::new(), ..sample() });
    let one = Refused { refusals: one.refusals[3..].to_vec(), ..one };
    assert!(last(&one).starts_with("1 refusal."));
    let all = none_counted(Refused { more: 0, faults: Vec::new(), ..sample() });
    assert!(last(&all).starts_with("4 refusals."));
    let both = none_counted(Refused { more: 0, ..sample() });
    let both = Refused { faults: both.faults[1..].to_vec(), ..both };
    assert!(last(&both).starts_with("4 refusals and 1 compiler fault."));
    // A listed refusal that counts more like it: the count says how many
    // of how many found are listed.
    let repeated = Refused { more: 0, faults: Vec::new(), ..sample() };
    let repeated = Refused { refusals: repeated.refusals[3..].to_vec(), ..repeated };
    assert!(last(&repeated).starts_with("1 of 10 shown."), "{}", last(&repeated));
}

/// Whether the work ran out is read from the value's field, never from
/// which refusals are listed: listing the refusal of the work running out,
/// or cutting it, leaves the count line as the field has it.
#[test]
fn the_count_line_reads_whether_the_work_ran_out_from_the_value() {
    let last = |refused: &Refused| count(&refused.text(&files()));
    let base = Refused { more: 0, faults: Vec::new(), ..sample() };
    let ran_out = Refused { ran_out: true, ..base.clone() };
    assert_ne!(last(&base), last(&ran_out));
    let work = Refusal { id: refusals::LIMIT_WORK.id, at: span(1, 1, 1, 1), repeats: 0, also: Vec::new(), write: None, ..base.refusals[0].clone() };
    for refused in [&base, &ran_out] {
        let listed = Refused { refusals: [vec![work.clone()], refused.refusals[1..].to_vec()].concat(), ..refused.clone() };
        assert_eq!(last(&listed), last(refused));
    }
}

/// The text form of a real program's refusals names each one, with its
/// line and carets under its span.
#[test]
fn the_text_form_of_a_refused_program_covers_each_span() {
    let source = "component App\n  state s: string = 1\ncomponent App\n";
    let files = [("main.pr", source)];
    let refused = support::checked(&files, "main").expect_err("refused");
    let text = refused.text(&files);
    for refusal in &refused.refusals {
        let header = format!("main.pr:{}:{} {}", refusal.at.start.line, refusal.at.start.column, refusal.id);
        let lines = after(&text, &header);
        let (line, start, end) = shown(&lines);
        assert_eq!(line, source.lines().nth(refusal.at.start.line as usize - 1).expect("a line"));
        assert_eq!((start, end), (refusal.at.start.column, refusal.at.end.column), "{text}");
        for also in &refusal.also {
            let place = format!("{}.pr:{}:{} ", also.file, also.at.start.line, also.at.start.column);
            assert!(lines.iter().any(|line| line.trim_start().starts_with(&place)), "{text}");
        }
    }
}

/// The JSON reader is held to the grammar on its own: what it accepts and
/// what it reads each escape as.
#[test]
fn the_json_reader_reads_the_grammar() {
    let read = json::parse(r#" { "a" : [1, -2.5e1, true, false, null], "b": "\"\\\/\b\f\n\r\t\u00e9\ud83d\ude00 é" } "#)
        .expect("valid JSON");
    assert_eq!(read["a"].as_array().map(Vec::len), Some(5));
    assert_eq!(read["a"].as_array().and_then(|a| a[1].as_number()), Some(-25.0));
    assert_eq!(read["b"].as_str(), Some("\"\\/\u{8}\u{c}\n\r\té😀 é"));
    for wrong in [r#""#, r#"{"#, r#"[1,]"#, r#"{"a":1,}"#, r#""\x""#, r#""\u00""#, r#"01"#, r#"1 2"#, r#"{"a":1,"a":2}"#, r#""\ud83d""#, r#"tru"#] {
        assert!(json::parse(wrong).is_none(), "accepted {wrong:?}");
    }
    assert!(json::parse("\"\u{1}\"").is_none(), "a raw control character in a string");
}

/// A strict reader of one JSON value, written from the grammar of RFC
/// 8259: objects (keys unique, in order), arrays, strings with every
/// escape, numbers, `true`, `false` and `null`, with white space between,
/// and nothing after.
mod json {
    use std::ops::Index;

    #[derive(Debug, Clone, PartialEq)]
    pub enum Value {
        Null,
        Bool(bool),
        Number(f64),
        String(String),
        Array(Vec<Value>),
        Object(Vec<(String, Value)>),
    }

    const NULL: Value = Value::Null;

    impl Value {
        pub fn as_str(&self) -> Option<&str> {
            if let Value::String(text) = self { Some(text) } else { None }
        }
        pub fn as_number(&self) -> Option<f64> {
            if let Value::Number(number) = self { Some(*number) } else { None }
        }
        pub fn as_u64(&self) -> Option<u64> {
            self.as_number().filter(|n| n.fract() == 0.0 && *n >= 0.0).map(|n| n as u64)
        }
        pub fn as_array(&self) -> Option<&Vec<Value>> {
            if let Value::Array(items) = self { Some(items) } else { None }
        }
        pub fn as_object(&self) -> Option<&Vec<(String, Value)>> {
            if let Value::Object(fields) = self { Some(fields) } else { None }
        }
        pub fn is_null(&self) -> bool {
            *self == Value::Null
        }
    }

    /// A field of an object, or `null` when there is none.
    impl Index<&str> for Value {
        type Output = Value;
        fn index(&self, key: &str) -> &Value {
            self.as_object().and_then(|fields| fields.iter().find(|(name, _)| name == key)).map_or(&NULL, |(_, value)| value)
        }
    }

    pub fn parse(text: &str) -> Option<Value> {
        let mut reader = Reader { chars: text.chars().collect(), at: 0 };
        let value = reader.value()?;
        reader.space();
        (reader.at == reader.chars.len()).then_some(value)
    }

    struct Reader {
        chars: Vec<char>,
        at: usize,
    }

    impl Reader {
        fn peek(&self) -> Option<char> {
            self.chars.get(self.at).copied()
        }
        fn next(&mut self) -> Option<char> {
            let c = self.peek()?;
            self.at += 1;
            Some(c)
        }
        fn space(&mut self) {
            while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
                self.at += 1;
            }
        }
        fn eat(&mut self, c: char) -> bool {
            self.space();
            let found = self.peek() == Some(c);
            if found {
                self.at += 1;
            }
            found
        }
        fn word(&mut self, word: &str, value: Value) -> Option<Value> {
            word.chars().all(|c| self.next() == Some(c)).then_some(value)
        }
        fn value(&mut self) -> Option<Value> {
            self.space();
            match self.peek()? {
                '{' => self.object(),
                '[' => self.array(),
                '"' => self.string().map(Value::String),
                't' => self.word("true", Value::Bool(true)),
                'f' => self.word("false", Value::Bool(false)),
                'n' => self.word("null", Value::Null),
                _ => self.number(),
            }
        }
        fn object(&mut self) -> Option<Value> {
            self.next();
            let mut fields: Vec<(String, Value)> = Vec::new();
            if self.eat('}') {
                return Some(Value::Object(fields));
            }
            loop {
                self.space();
                let key = self.string()?;
                if fields.iter().any(|(name, _)| *name == key) || !self.eat(':') {
                    return None;
                }
                fields.push((key, self.value()?));
                if self.eat('}') {
                    return Some(Value::Object(fields));
                }
                if !self.eat(',') {
                    return None;
                }
            }
        }
        fn array(&mut self) -> Option<Value> {
            self.next();
            let mut items = Vec::new();
            if self.eat(']') {
                return Some(Value::Array(items));
            }
            loop {
                items.push(self.value()?);
                if self.eat(']') {
                    return Some(Value::Array(items));
                }
                if !self.eat(',') {
                    return None;
                }
            }
        }
        fn hex(&mut self) -> Option<u32> {
            (0..4).try_fold(0, |sum, _| Some(sum * 16 + self.next()?.to_digit(16)?))
        }
        fn string(&mut self) -> Option<String> {
            if self.next()? != '"' {
                return None;
            }
            let mut text = String::new();
            loop {
                match self.next()? {
                    '"' => return Some(text),
                    '\\' => text.push(match self.next()? {
                        '"' => '"',
                        '\\' => '\\',
                        '/' => '/',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'u' => {
                            let high = self.hex()?;
                            let code = if (0xd800..0xdc00).contains(&high) {
                                if self.next()? != '\\' || self.next()? != 'u' {
                                    return None;
                                }
                                let low = self.hex()?;
                                if !(0xdc00..0xe000).contains(&low) {
                                    return None;
                                }
                                0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)
                            } else {
                                high
                            };
                            char::from_u32(code)?
                        }
                        _ => return None,
                    }),
                    c if (c as u32) < 0x20 => return None,
                    c => text.push(c),
                }
            }
        }
        fn number(&mut self) -> Option<Value> {
            let start = self.at;
            let digits = |reader: &mut Reader| {
                let from = reader.at;
                while reader.peek().is_some_and(|c| c.is_ascii_digit()) {
                    reader.at += 1;
                }
                reader.at > from
            };
            if self.peek() == Some('-') {
                self.at += 1;
            }
            if self.peek() == Some('0') {
                self.at += 1;
            } else if !digits(self) {
                return None;
            }
            if self.peek() == Some('.') {
                self.at += 1;
                if !digits(self) {
                    return None;
                }
            }
            if matches!(self.peek(), Some('e' | 'E')) {
                self.at += 1;
                if matches!(self.peek(), Some('+' | '-')) {
                    self.at += 1;
                }
                if !digits(self) {
                    return None;
                }
            }
            let text: String = self.chars[start..self.at].iter().collect();
            text.parse().ok().map(Value::Number)
        }
    }
}
