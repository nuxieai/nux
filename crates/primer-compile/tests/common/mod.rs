//! Helpers shared by the reader's tests.
#![allow(dead_code)]

use primer_compile::limits::MAX_SOURCE_BYTES;
use primer_compile::refusals::ABOUT_A_WHOLE_FILE;
use primer_compile::read;
use primer_compile::syntax::{
    Argument, Component, Declaration, Expr, ExprKind, File, Member, Operator, Parsed, Pattern, Pos, Refused, Span, TemplatePart,
    Type, TypeKind, Unit,
};

/// `source` with a comment above every line that is not blank, at that
/// line's indentation, and one after the last line.
pub fn commented(source: &str) -> String {
    let mut out = String::new();
    for (index, line) in source.lines().enumerate() {
        if !line.trim().is_empty() {
            let indent = line.len() - line.trim_start().len();
            out.push_str(&format!("{}// above line {}\n", &line[..indent], index + 1));
        }
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("// after the last line\n");
    out
}

pub fn span(line: u32, column: u32, end_line: u32, end_column: u32) -> Span {
    Span::new(Pos::new(line, column), Pos::new(end_line, end_column))
}

/// Reads `source` and holds every refusal to its place: it lies inside
/// the text and covers some of it, and so does its edit. Only a refusal
/// about a whole file (a file too large to read, or written in another
/// language) is at its start with an empty place.
pub fn read_placed(source: &str) -> Parsed {
    let parsed = read(source);
    assert_read_places(source, &parsed.refusals);
    parsed
}

/// The rule of [`read_placed`].
pub fn assert_read_places(source: &str, refusals: &[Refused]) {
    let too_large = source.len() > MAX_SOURCE_BYTES;
    for refusal in refusals {
        if too_large || ABOUT_A_WHOLE_FILE.iter().any(|kind| kind.id == refusal.id) {
            assert_eq!(refusal.at, span(1, 1, 1, 1), "{refusal:?}");
            continue;
        }
        assert!(covers(source, refusal.at), "{refusal:?} does not cover text of {source:?}");
        if let Some(edit) = &refusal.write {
            assert!(covers(source, edit.at), "the edit of {refusal:?} does not cover text of {source:?}");
        }
    }
}

/// Whether `at` starts before it ends and both ends are places in `text`:
/// on one of its lines, at most one column past the line's last
/// character.
pub fn covers(text: &str, at: Span) -> bool {
    let place = |pos: Pos| {
        let line = text.split('\n').nth((pos.line as usize).wrapping_sub(1));
        line.is_some_and(|line| pos.column >= 1 && pos.column as usize <= line.chars().count() + 1)
    };
    at.start < at.end && place(at.start) && place(at.end)
}

/// Reads `source` and requires no refusal.
pub fn clean(source: &str) -> File {
    let parsed = read(source);
    assert_eq!(parsed.refusals, Vec::new(), "in:\n{source}");
    parsed.file
}

pub fn component(file: &File) -> &Component {
    file.declarations
        .iter()
        .find_map(|declaration| match declaration {
            Declaration::Component(component) => Some(component),
            _ => None,
        })
        .expect("a component")
}

/// The members of the first component.
pub fn members(file: &File) -> &[Member] {
    &component(file).members
}

/// The value of `derive x = <text>` at the top of a file: columns of the
/// value start at 12.
pub fn expr(text: &str) -> Expr {
    let file = clean(&format!("derive x = {text}"));
    match file.declarations.into_iter().next() {
        Some(Declaration::Derive(derive)) => derive.value,
        other => panic!("not a derive: {other:?}"),
    }
}

/// An expression as a small tree of brackets, so a test can say what it
/// expects in one line.
pub fn tree(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Number(number) => format!("{number}"),
        ExprKind::Percent(number) => format!("{number}%"),
        ExprKind::Rem(number) => format!("{number}rem"),
        ExprKind::Duration { count, unit } => format!("{count}{}", unit_name(*unit)),
        ExprKind::Time { value, unit } => format!("{value}{}", unit_name(*unit)),
        ExprKind::TimeOfDay { hour, minute } => format!("{hour:02}:{minute:02}"),
        ExprKind::Text(text) => format!("{text:?}"),
        ExprKind::Template(parts) => {
            let parts: Vec<String> = parts
                .iter()
                .map(|part| match part {
                    TemplatePart::Text(text) => format!("{text:?}"),
                    TemplatePart::Value(value) => tree(value),
                })
                .collect();
            format!("(template {})", parts.join(" "))
        }
        ExprKind::Color(color) => color.clone(),
        ExprKind::Boolean(value) => value.to_string(),
        ExprKind::None => "none".to_string(),
        ExprKind::Name(name) => name.clone(),
        ExprKind::List(items) => format!("[{}]", items.iter().map(tree).collect::<Vec<_>>().join(" ")),
        ExprKind::Field { of, name, optional } => {
            format!("({} {} {})", if *optional { "?." } else { "." }, tree(of), name.text)
        }
        ExprKind::Index { of, index, .. } => format!("(index {} {})", tree(of), tree(index)),
        ExprKind::Call { name, arguments } => {
            let mut text = format!("(call {}", name.text);
            for argument in arguments {
                text.push(' ');
                text.push_str(&argument_tree(argument));
            }
            text.push(')');
            text
        }
        ExprKind::QualifiedCall { target, name, arguments } => {
            let mut text = format!("(qcall {} {}", tree(target), name.text);
            for argument in arguments {
                text.push(' ');
                text.push_str(&argument_tree(argument));
            }
            text.push(')');
            text
        }
        ExprKind::Is { value, qualifier, variant } => match qualifier {
            Some(q) => format!("(is {} {}.{})", tree(value), q.text, variant.text),
            None => format!("(is {} {})", tree(value), variant.text),
        },
        ExprKind::Lambda { receives, value } => format!("(=> {} {})", receives.text, tree(value)),
        ExprKind::Not(of) => format!("(not {})", tree(of)),
        ExprKind::Negative(of) => format!("(- {})", tree(of)),
        ExprKind::Binary { operator, left, right } => format!("({} {} {})", operator_name(*operator), tree(left), tree(right)),
        ExprKind::If { condition, then, otherwise } => format!("(if {} {} {})", tree(condition), tree(then), tree(otherwise)),
        ExprKind::Match { value, cases, .. } => {
            let mut text = format!("(match {}", tree(value));
            for case in cases {
                let pattern = pattern_tree(&case.pattern);
                text.push_str(&format!(" [{pattern} {}]", tree(&case.value)));
            }
            text.push(')');
            text
        }
    }
}

fn pattern_tree(pattern: &Pattern) -> String {
    match pattern {
        Pattern::Name(name) => name.clone(),
        Pattern::Text(text) => format!("{text:?}"),
        Pattern::Number(number) => format!("{number}"),
        Pattern::None => "none".to_string(),
        Pattern::Else => "else".to_string(),
        Pattern::Some(name) => format!("some({})", name.text),
        Pattern::Variant { qualifier, name, binders } => {
            let head = match qualifier {
                Some(q) => format!("{}.{}", q.text, name.text),
                None => name.text.clone(),
            };
            match binders {
                Some(bs) => format!("{head}({})", bs.iter().map(|b| b.text.as_str()).collect::<Vec<_>>().join(", ")),
                None => head,
            }
        }
        Pattern::Or(items) => items.iter().map(|(_, p)| pattern_tree(p)).collect::<Vec<_>>().join(", "),
    }
}

pub fn argument_tree(argument: &Argument) -> String {
    match &argument.name {
        Some(name) => format!("{}={}", name.text, tree(&argument.value)),
        None => tree(&argument.value),
    }
}

pub fn type_tree(is: &Type) -> String {
    match &is.kind {
        TypeKind::Named(name) => name.clone(),
        TypeKind::List(of) => format!("{}[]", type_tree(of)),
        TypeKind::Optional(of) => format!("option<{}>", type_tree(of)),
        TypeKind::Action(None) => "action".to_string(),
        TypeKind::Action(Some(of)) => format!("action({})", type_tree(of)),
        TypeKind::Map { key, value } => format!("map({}, {})", type_tree(key), type_tree(value)),
        TypeKind::Enum(members) => {
            let members: Vec<String> = members.iter().map(|member| format!("{:?}", member.text)).collect();
            format!("enum<{}>", members.join(", "))
        }
    }
}

fn unit_name(unit: Unit) -> &'static str {
    match unit {
        Unit::Milliseconds => "ms",
        Unit::Seconds => "s",
        Unit::Minutes => "m",
        Unit::Hours => "h",
        Unit::Days => "d",
    }
}

fn operator_name(operator: Operator) -> &'static str {
    match operator {
        Operator::Otherwise => "??",
        Operator::Or => "or",
        Operator::And => "and",
        Operator::Equal => "==",
        Operator::NotEqual => "!=",
        Operator::Less => "<",
        Operator::AtMost => "<=",
        Operator::Greater => ">",
        Operator::AtLeast => ">=",
        Operator::Add => "+",
        Operator::Subtract => "-",
        Operator::Multiply => "*",
        Operator::Divide => "/",
        Operator::Remainder => "%",
    }
}
