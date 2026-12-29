//! What a `symbol`'s name names, and every drawing a program's `symbol`s
//! name ([`symbols_named`]), so a host can hand in only those drawings
//! rather than every drawing of the six sets.
//!
//! A `symbol`'s name is quoted text written out in the source: a bare
//! name ([`words::SYMBOL_NAMES`]), which draws the Lucide icon it stands
//! for, or `set:name` with the set one of [`words::SYMBOL_SETS`]. So every
//! drawing a program can draw is known from its text before it is
//! checked. The checker reads a name the same way ([`symbol_name`]).

use crate::read;
use crate::syntax as syn;
use crate::words;

/// What a `symbol`'s quoted name names.
pub(crate) enum SymbolName<'t> {
    /// A drawing of one of the six sets: `set:name` written out, or a bare
    /// name and the Lucide icon it draws.
    Drawing { set: &'static str, name: &'t str },
    /// `set:name` with a set that is none of the six.
    NoSet(&'t str),
    /// A name with no set that is not one of the bare names.
    NotBare,
}

/// What the quoted name `named` names.
pub(crate) fn symbol_name(named: &str) -> SymbolName<'_> {
    match named.split_once(words::SYMBOL_SET_MARK) {
        Some((set, name)) => match words::SYMBOL_SETS.iter().find(|known| **known == set) {
            Some(set) => SymbolName::Drawing { set, name },
            None => SymbolName::NoSet(set),
        },
        None => match words::SYMBOL_NAMES.iter().find(|(bare, _)| *bare == named) {
            Some((_, drawn)) => SymbolName::Drawing { set: words::SYMBOL_BARE_SET, name: drawn },
            None => SymbolName::NotBare,
        },
    }
}

/// Every drawing the `symbol`s of `files` name, as its set and its name,
/// each once, in the order of sets and names: in the files handed in, as
/// [`crate::check_in`] takes them, and in each library the compiler ships
/// that a `use` among them names. A bare name is listed as the Lucide
/// icon it draws. A name of a set that is none of the six, a name with no
/// set that is not a bare name, and a name not written out in quotes name
/// no drawing, and are not listed: the checker refuses them whatever
/// drawings are handed in.
///
/// A host that hands the compiler the drawings listed here, every drawing
/// of each, gets the same answer as with every drawing of the six sets,
/// except where a listed name is one its set has no drawing of: the
/// nearest name the refusal offers is the nearest among the drawings of
/// that set handed in, so the host hands in that set whole.
pub fn symbols_named(files: &[(&str, &str)]) -> Vec<(&'static str, String)> {
    let handed: Vec<&str> = files.iter().map(|(path, _)| path.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(path)).collect();
    let mut named = Vec::new();
    let mut reached: Vec<&str> = Vec::new();
    let mut texts: Vec<&str> = files.iter().map(|(_, text)| *text).collect();
    while let Some(text) = texts.pop() {
        let file = read::read(text).file;
        for used in &file.uses {
            let path = used.from.text.as_str();
            if handed.contains(&path) || reached.iter().any(|known| *known == path) {
                continue;
            }
            if let Some((shipped, library)) = crate::library::shipped(path) {
                reached.push(shipped);
                texts.push(library);
            }
        }
        for declaration in &file.declarations {
            let syn::Declaration::Component(component) = declaration else { continue };
            for member in &component.members {
                if let syn::Member::View { nodes, .. } = member {
                    in_nodes(nodes, &mut named);
                }
            }
        }
    }
    named.sort_unstable();
    named.dedup();
    named
}

/// Adds the drawing each `symbol` among `nodes`, and the nodes beneath
/// them, names to `named`.
fn in_nodes(nodes: &[syn::Node], named: &mut Vec<(&'static str, String)>) {
    for node in nodes {
        match node {
            syn::Node::Element(element) => {
                if element.tag.text == words::SYMBOL
                    && let Some(syn::Expr { kind: syn::ExprKind::Text(text), .. }) = &element.content
                    && let SymbolName::Drawing { set, name } = symbol_name(text)
                {
                    named.push((set, name.to_owned()));
                }
                in_nodes(&element.children, named);
            }
            syn::Node::If { then, otherwise, .. } | syn::Node::IfCase { then, otherwise, .. } => {
                in_nodes(then, named);
                if let Some(otherwise) = otherwise {
                    in_nodes(&otherwise.nodes, named);
                }
            }
            syn::Node::For { body, .. } => in_nodes(body, named),
            syn::Node::Match { cases, .. } => cases.iter().for_each(|case| in_nodes(&case.nodes, named)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::symbols_named;
    use crate::library::with_libraries;

    /// A library the compiler ships for the test, which a `use` reaches,
    /// and one no `use` reaches.
    const LIBRARIES: &[(&str, &str)] = &[
        ("test/icons", "component Badge\n  view\n    symbol \"ph:star\"\n"),
        ("test/unused", "component Unused\n  view\n    symbol \"ph:unused\"\n"),
    ];

    const MAIN: &str = "use Badge from \"test/icons\"
use Bell from \"bell\"

component Main
  state on = true
  view
    column
      symbol \"close\"
      button press=go
        symbol \"tabler:x\"
      if on
        symbol \"ph:heart\"
      else
        symbol \"material-symbols:home\"
      for item in items key=item
        symbol \"heroicons:star\"
      if mood == \"calm\"
        symbol \"solar:sun-bold\"
      else
        row
          symbol \"lucide:\"
      for e in stack(nav) key=e.id
        if e.name == \"home\"
          symbol \"tabler:home\"
      symbol \"feather:x\"
      symbol \"clos\"
      symbol name
      symbol \"close\"
";

    const BELL: &str = "component Bell\n  view\n    symbol \"lucide:bell\"\n";

    /// Every `symbol` of the files handed in, beneath an element, each
    /// side of an `if`, a `for`, each kind of `match`, and of a library a
    /// `use` reaches, is listed once by its set and name, a bare name as
    /// the Lucide icon it draws (`close` is `x`), in order; a set that is
    /// none of the six, a name that is not a bare name and a name not in
    /// quotes are not, nor is a library no `use` reaches. Oracle: the
    /// language's rules for a `symbol`'s name.
    #[test]
    fn every_drawing_a_program_names_is_listed_once() {
        let named = with_libraries(LIBRARIES, || symbols_named(&[("main.pr", MAIN), ("bell.pr", BELL)]));
        let expected = [
            ("heroicons", "star"),
            ("lucide", ""),
            ("lucide", "bell"),
            ("lucide", "x"),
            ("material-symbols", "home"),
            ("ph", "heart"),
            ("ph", "star"),
            ("solar", "sun-bold"),
            ("tabler", "home"),
            ("tabler", "x"),
        ];
        let expected: Vec<(&str, String)> = expected.iter().map(|(set, name)| (*set, (*name).to_owned())).collect();
        assert_eq!(named, expected);
    }
}
