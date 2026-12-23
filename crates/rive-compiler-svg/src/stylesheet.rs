//! The static SVG presentation cascade used by exported artwork.
use super::*;
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub(crate) struct Stylesheet {
    rules: Vec<Rule>,
}
#[derive(Clone, Debug)]
struct Rule {
    selector: Selector,
    declarations: Vec<(String, String)>,
}
#[derive(Clone, Debug)]
struct Selector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}
impl Selector {
    fn parse(text: &str) -> Option<Self> {
        let mut selector = Self {
            tag: None,
            id: None,
            classes: Vec::new(),
        };
        let mut rest = text.trim();
        while !rest.is_empty() {
            let kind = rest.as_bytes()[0];
            if kind == b'.' || kind == b'#' {
                rest = &rest[1..];
            }
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
                .unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            let word = rest[..end].to_owned();
            match kind {
                b'.' => selector.classes.push(word),
                b'#' => {
                    if selector.id.replace(word).is_some() {
                        return None;
                    }
                }
                _ => {
                    if selector.tag.replace(word).is_some() {
                        return None;
                    }
                }
            }
            rest = &rest[end..];
        }
        Some(selector)
    }
    fn matches<'a, N: SvgElement<'a>>(&self, node: N) -> bool {
        self.tag.as_ref().is_none_or(|tag| tag == node.name())
            && self
                .id
                .as_ref()
                .is_none_or(|id| Some(id.as_str()) == node.attr("id"))
            && self.classes.iter().all(|class| {
                node.attr("class")
                    .unwrap_or("")
                    .split_ascii_whitespace()
                    .any(|c| c == class)
            })
    }
    fn rank(&self) -> (usize, usize, usize) {
        (
            usize::from(self.id.is_some()),
            self.classes.len(),
            usize::from(self.tag.is_some()),
        )
    }
}
impl Stylesheet {
    pub(crate) fn matching<'a, N: SvgElement<'a>>(&self, node: N) -> Vec<(&str, &str)> {
        let mut matches: Vec<_> = self
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.selector.matches(node))
            .collect();
        matches.sort_by_key(|(i, r)| (r.selector.rank(), *i));
        matches
            .into_iter()
            .flat_map(|(_, r)| r.declarations.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .collect()
    }
}

/// The drawing's own style sheet, held to the import's caps when
/// `capped` ([`super::editable::WalkOptions::capped`]).
pub(crate) fn collect<'a, N: SvgElement<'a>>(
    root: N,
    capped: bool,
) -> Result<Arc<Stylesheet>, SvgRefusal<'a, N>> {
    let mut sheet = Stylesheet::default();
    let mut stack = vec![(root, 0)];
    let mut budget = 0;
    while let Some((node, depth)) = stack.pop() {
        budget += 1;
        if capped && (budget > 8192 || depth > 64) {
            return Err(refuse(node, None, SvgUnsupported::Complexity));
        }
        if matches!(node.name(), "metadata" | "title" | "desc") {
            continue;
        }
        if node.name() == "style" {
            for (attr, value) in node.attrs() {
                if !(attr == "type" && value == "text/css") {
                    return Err(refuse(node, Some(attr), SvgUnsupported::Attribute));
                }
            }
            let failure = || {
                refuse(
                    node,
                    None,
                    SvgUnsupported::Paint(
                        "unsupported SVG stylesheet; use type, class or id selectors with presentation declarations",
                    ),
                )
            };
            let mut css = node.text().unwrap_or("").to_owned();
            while let Some(start) = css.find("/*") {
                let end = css[start + 2..].find("*/").ok_or_else(failure)? + start + 4;
                css.replace_range(start..end, "");
            }
            let mut rest = css.as_str();
            while !rest.trim().is_empty() {
                let (selectors, body) = rest.split_once('{').ok_or_else(failure)?;
                let (declarations, next) = body.split_once('}').ok_or_else(failure)?;
                if declarations.contains('{') {
                    return Err(failure());
                }
                let mut values = Vec::new();
                for declaration in declarations.split(';').filter(|s| !s.trim().is_empty()) {
                    let (name, value) = declaration.split_once(':').ok_or_else(failure)?;
                    if name.trim().is_empty()
                        || value.trim().is_empty()
                        || value.contains("!important")
                    {
                        return Err(failure());
                    }
                    values.push((name.trim().to_owned(), value.trim().to_owned()));
                }
                for selector in selectors.split(',') {
                    sheet.rules.push(Rule {
                        selector: Selector::parse(selector).ok_or_else(failure)?,
                        declarations: values.clone(),
                    });
                    if sheet.rules.len() > 4096 {
                        return Err(refuse(node, None, SvgUnsupported::Complexity));
                    }
                }
                rest = next;
            }
        }
        stack.extend(
            node.elements()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(|child| (child, depth + 1)),
        );
    }
    Ok(Arc::new(sheet))
}
