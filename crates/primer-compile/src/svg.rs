//! Converts standard SVG XML markup into idiomatic Nux inline `svg` lines
//! accepted by [`crate::check`] (Goal 2 Ask C2).
//!
//! Supported elements follow [`crate::words::SVG_PARTS`] (`g`, `path`,
//! `circle`, `ellipse`, `rect`, `line`, `polyline`, `polygon`), plus direct
//! `title` and `desc` children of the root `svg`. Inline `style="..."`
//! declarations are decomposed into presentation attributes, and unsupported
//! elements (such as `defs`, `filter`, `clipPath`, `text`) or attributes
//! (`url(#...)` paints, `clip-path`, `mask`, `filter`) are dropped and
//! recorded by name in [`SvgConversion::dropped`].

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use crate::words;

/// One error raised while parsing or converting SVG markup into Nux lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvgConvertRefusal {
    pub message: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl SvgConvertRefusal {
    fn new(message: impl Into<String>, line: Option<u32>, column: Option<u32>) -> Self {
        Self { message: message.into(), line, column }
    }
}

/// Output of converting SVG markup into Nux inline `svg` lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvgConversion {
    /// Indented Nux inline `svg` lines ready to paste into a component's `view`.
    pub lines: String,
    /// Names of unsupported elements or attributes dropped during conversion,
    /// in order of first encounter.
    pub dropped: Vec<String>,
}

/// Converts standard SVG XML `markup` into Nux inline `svg` lines indented by
/// `indent` spaces, returning both the emitted lines and the names of any
/// dropped unsupported parts or attributes.
pub fn convert_markup(markup: &str, indent: usize) -> Result<SvgConversion, Vec<SvgConvertRefusal>> {
    let nodes = parse_xml(markup)?;
    let root = nodes
        .iter()
        .find_map(|node| match node {
            XmlNode::Element(el) if local_name(&el.name).eq_ignore_ascii_case("svg") => Some(el),
            _ => None,
        })
        .ok_or_else(|| vec![SvgConvertRefusal::new("no `<svg>` root element found in markup", Some(1), Some(1))])?;

    let mut dropped = Dropped::default();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut out = String::new();
    emit_root_svg(root, indent, &mut seen_ids, &mut dropped, &mut out)?;
    Ok(SvgConversion { lines: out, dropped: dropped.list })
}

/// Converts standard SVG XML `markup` into Nux inline `svg` lines indented by
/// `indent` spaces (Goal 2 Ask C2 library entry point).
pub fn lines_from_markup(markup: &str, indent: usize) -> Result<String, Vec<SvgConvertRefusal>> {
    convert_markup(markup, indent).map(|conversion| conversion.lines)
}

#[derive(Default)]
struct Dropped {
    seen: HashSet<String>,
    list: Vec<String>,
}

impl Dropped {
    fn record(&mut self, name: impl Into<String>) {
        let name = name.into();
        if self.seen.insert(name.clone()) {
            self.list.push(name);
        }
    }
}

/// Numeric SVG attributes emitted as bare Nux numbers when they parse as finite floats.
const NUMERIC_ATTRS: &[&str] = &[
    "width",
    "height",
    "x",
    "y",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x1",
    "y1",
    "x2",
    "y2",
    "opacity",
    "fill-opacity",
    "stroke-opacity",
    "stroke-width",
    "stroke-miterlimit",
    "stroke-dashoffset",
];

/// Boilerplate XML/HTML attributes silently ignored without reporting a dropped SVG feature.
fn is_boilerplate_attr(name: &str) -> bool {
    name == "xmlns"
        || name.starts_with("xmlns:")
        || name.starts_with("xml:")
        || name.starts_with("data-")
        || name.starts_with("aria-")
        || matches!(
            name,
            "version" | "baseProfile" | "class" | "role" | "focusable" | "enable-background" | "tabindex" | "style"
        )
}

fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn merged_attributes(el: &XmlElement) -> Vec<(String, String)> {
    let mut order: Vec<String> = Vec::new();
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in &el.attributes {
        if name == "style" {
            continue;
        }
        if !values.contains_key(name) {
            order.push(name.clone());
        }
        values.insert(name.clone(), value.clone());
    }
    if let Some((_, style_text)) = el.attributes.iter().rev().find(|(k, _)| k == "style") {
        for decl in style_text.split(';') {
            let trimmed = decl.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((raw_prop, raw_val)) = trimmed.split_once(':') else {
                continue;
            };
            let prop = raw_prop.trim().to_ascii_lowercase();
            let val = raw_val.trim();
            let val = val.strip_suffix("!important").map_or(val, str::trim);
            if prop.is_empty() || val.is_empty() {
                continue;
            }
            if !values.contains_key(&prop) {
                order.push(prop.clone());
            }
            values.insert(prop, val.to_owned());
        }
    }
    order
        .into_iter()
        .filter_map(|k| values.remove(&k).map(|v| (k, v)))
        .collect()
}

fn parse_numeric_px(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    let (stripped, scale) = if let Some(s) = trimmed.strip_suffix("px") {
        (s.trim(), 1.0)
    } else if let Some(s) = trimmed.strip_suffix("pt") {
        (s.trim(), 96.0 / 72.0)
    } else {
        (trimmed, 1.0)
    };
    let n = stripped.parse::<f64>().ok()?;
    let px = n * scale;
    px.is_finite().then_some(px)
}

fn parse_unitless_number(raw: &str) -> Option<f64> {
    let n = raw.trim().parse::<f64>().ok()?;
    n.is_finite().then_some(n)
}

fn format_number(n: f64) -> String {
    let clean = if n == 0.0 { 0.0 } else { n };
    let mut s = format!("{clean}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    s
}

fn parse_view_box_size(vb: &str) -> Option<(f64, f64)> {
    let nums: Vec<f64> = vb
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<f64>().ok())
        .filter(|n| n.is_finite())
        .collect();
    if nums.len() == 4 {
        let w = *nums.get(2)?;
        let h = *nums.get(3)?;
        if w > 0.0 && h > 0.0 {
            return Some((w, h));
        }
    }
    None
}

fn format_attr(name: &str, raw_value: &str) -> Option<String> {
    let trimmed = raw_value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if NUMERIC_ATTRS.contains(&name) {
        let n = parse_numeric_px(trimmed)?;
        return Some(format!("{name}={}", format_number(n)));
    }
    let quoted = words::quoted(trimmed)?;
    Some(format!("{name}={quoted}"))
}

fn emit_root_svg(
    root: &XmlElement,
    indent: usize,
    seen_ids: &mut HashSet<String>,
    dropped: &mut Dropped,
    out: &mut String,
) -> Result<(), Vec<SvgConvertRefusal>> {
    let attrs = merged_attributes(root);
    let mut emitted_attrs: Vec<String> = Vec::new();
    let mut view_box: Option<String> = None;
    let mut width_num: Option<f64> = None;
    let mut height_num: Option<f64> = None;
    let mut preserve_aspect_ratio: Option<String> = None;
    let mut rest_attrs: Vec<String> = Vec::new();

    for (raw_name, raw_val) in &attrs {
        let name = raw_name.as_str();
        let val = raw_val.trim();
        if is_boilerplate_attr(name) {
            continue;
        }
        match name {
            "viewBox" => {
                if !val.is_empty() {
                    view_box = Some(val.to_owned());
                }
            }
            "preserveAspectRatio" => {
                if !val.is_empty() {
                    preserve_aspect_ratio = Some(val.to_owned());
                }
            }
            "width" => {
                if let Some(n) = parse_numeric_px(val).filter(|n| *n > 0.0) {
                    width_num = Some(n);
                } else if !val.is_empty() {
                    dropped.record(format!("svg@{name}"));
                }
            }
            "height" => {
                if let Some(n) = parse_numeric_px(val).filter(|n| *n > 0.0) {
                    height_num = Some(n);
                } else if !val.is_empty() {
                    dropped.record(format!("svg@{name}"));
                }
            }
            "id" => {
                if !val.is_empty() && !words::GIVEN_NAMES.contains(&val) && seen_ids.insert(val.to_owned())
                    && let Some(formatted) = format_attr("id", val)
                {
                    rest_attrs.push(formatted);
                }
            }
            "opacity" => {
                if let Some(n) = parse_unitless_number(val) {
                    let clamped = n.clamp(0.0, 1.0);
                    rest_attrs.push(format!("opacity={}", format_number(clamped)));
                } else {
                    dropped.record("svg@opacity");
                }
            }
            "x" | "y" => {
                if parse_numeric_px(val) != Some(0.0) {
                    dropped.record(format!("svg@{name}"));
                }
            }
            _ if words::SVG_PAINT.contains(&name) => {
                if is_unsupported_paint(val) {
                    dropped.record(format!("svg@{name}"));
                } else if let Some(formatted) = format_attr(name, val) {
                    rest_attrs.push(formatted);
                } else if !val.is_empty() {
                    dropped.record(format!("svg@{name}"));
                }
            }
            _ => {
                dropped.record(format!("svg@{name}"));
            }
        }
    }

    // Derive missing `viewBox` from `width` and `height`, or missing `width`/`height` from `viewBox`.
    let vb_size = view_box.as_deref().and_then(parse_view_box_size);
    if view_box.is_none()
        && let (Some(w), Some(h)) = (width_num, height_num)
    {
        view_box = Some(format!("0 0 {} {}", format_number(w), format_number(h)));
    }
    let final_width = width_num.or_else(|| vb_size.map(|(w, _)| w));
    let final_height = height_num.or_else(|| vb_size.map(|(_, h)| h));

    if let Some(vb) = &view_box
        && let Some(formatted) = format_attr(words::VIEW_BOX, vb)
    {
        emitted_attrs.push(formatted);
    }
    if let Some(w) = final_width {
        emitted_attrs.push(format!("width={}", format_number(w)));
    }
    if let Some(h) = final_height {
        emitted_attrs.push(format!("height={}", format_number(h)));
    }
    if let Some(par) = &preserve_aspect_ratio
        && let Some(formatted) = format_attr(words::PRESERVE_ASPECT_RATIO, par)
    {
        emitted_attrs.push(formatted);
    }
    emitted_attrs.extend(rest_attrs);

    push_indent(out, indent);
    out.push_str(words::SVG);
    for attr in &emitted_attrs {
        out.push(' ');
        out.push_str(attr);
    }
    out.push('\n');

    let child_indent = indent.saturating_add(2);
    let mut emitted_title = false;
    let mut emitted_desc = false;
    for child in &root.children {
        let XmlNode::Element(el) = child else { continue };
        let tag = local_name(&el.name);
        if tag == words::SVG_TITLE && !emitted_title {
            let text = collect_text(el);
            let trimmed = text.trim();
            if !trimmed.is_empty()
                && let Some(quoted) = words::quoted(trimmed)
            {
                push_indent(out, child_indent);
                let _ = writeln!(out, "{} {quoted}", words::SVG_TITLE);
                emitted_title = true;
            }
            continue;
        }
        if tag == words::SVG_DESC && !emitted_desc {
            let text = collect_text(el);
            let trimmed = text.trim();
            if !trimmed.is_empty()
                && let Some(quoted) = words::quoted(trimmed)
            {
                push_indent(out, child_indent);
                let _ = writeln!(out, "{} {quoted}", words::SVG_DESC);
                emitted_desc = true;
            }
            continue;
        }
        emit_part(el, child_indent, seen_ids, dropped, out, 0);
    }

    Ok(())
}

fn emit_part(
    el: &XmlElement,
    indent: usize,
    seen_ids: &mut HashSet<String>,
    dropped: &mut Dropped,
    out: &mut String,
    depth: usize,
) {
    const MAX_DEPTH: usize = 64;
    if depth >= MAX_DEPTH {
        dropped.record(format!("<{}>", local_name(&el.name)));
        return;
    }
    let tag = local_name(&el.name);
    if !words::SVG_PARTS.contains(&tag) {
        dropped.record(format!("<{tag}>"));
        return;
    }
    let geom = words::svg_geometry(tag);
    let attrs = merged_attributes(el);
    let mut emitted_attrs: Vec<String> = Vec::new();
    for (raw_name, raw_val) in &attrs {
        let name = raw_name.as_str();
        let val = raw_val.trim();
        if is_boilerplate_attr(name) {
            continue;
        }
        if name == words::ID {
            if !val.is_empty() && !words::GIVEN_NAMES.contains(&val) && seen_ids.insert(val.to_owned())
                && let Some(formatted) = format_attr(words::ID, val)
            {
                emitted_attrs.push(formatted);
            }
            continue;
        }
        let allowed = geom.contains(&name) || words::SVG_PAINT.contains(&name) || words::SVG_PART_OWN.contains(&name);
        if !allowed {
            dropped.record(format!("{tag}@{name}"));
            continue;
        }
        if (name == "fill" || name == "stroke") && is_unsupported_paint(val) {
            dropped.record(format!("{tag}@{name}"));
            continue;
        }
        if matches!(name, "opacity" | "fill-opacity" | "stroke-opacity") {
            if let Some(n) = parse_unitless_number(val) {
                emitted_attrs.push(format!("{name}={}", format_number(n.clamp(0.0, 1.0))));
            } else {
                dropped.record(format!("{tag}@{name}"));
            }
            continue;
        }
        if let Some(formatted) = format_attr(name, val) {
            emitted_attrs.push(formatted);
        } else if !val.is_empty() {
            dropped.record(format!("{tag}@{name}"));
        }
    }

    push_indent(out, indent);
    out.push_str(tag);
    for attr in &emitted_attrs {
        out.push(' ');
        out.push_str(attr);
    }
    out.push('\n');

    if tag == words::SVG_GROUP {
        let next_indent = indent.saturating_add(2);
        let next_depth = depth.saturating_add(1);
        for child in &el.children {
            if let XmlNode::Element(child_el) = child {
                emit_part(child_el, next_indent, seen_ids, dropped, out, next_depth);
            }
        }
    }
}

fn is_unsupported_paint(val: &str) -> bool {
    let lower = val.trim().to_ascii_lowercase();
    lower.starts_with("url(") || lower.starts_with("var(")
}

fn collect_text(el: &XmlElement) -> String {
    let mut out = String::new();
    for child in &el.children {
        if let XmlNode::Text(text) = child {
            out.push_str(text);
        }
    }
    out
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push(' ');
    }
}

// ---------------------------------------------------------------------------
// Minimal, panic-free XML subset parser tailored for SVG markup
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum XmlNode {
    Element(XmlElement),
    Text(String),
}

#[derive(Debug, Clone)]
struct XmlElement {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<XmlNode>,
}

struct XmlParser<'a> {
    input: &'a str,
    pos: usize,
    line: u32,
    col: u32,
}

impl<'a> XmlParser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0, line: 1, col: 1 }
    }

    fn rest(&self) -> &'a str {
        self.input.get(self.pos..).unwrap_or("")
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn starts_with(&self, needle: &str) -> bool {
        self.rest().starts_with(needle)
    }

    fn advance_char(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos = self.pos.saturating_add(ch.len_utf8());
        if ch == '\n' {
            self.line = self.line.saturating_add(1);
            self.col = 1;
        } else {
            self.col = self.col.saturating_add(1);
        }
        Some(ch)
    }

    fn advance_str(&mut self, prefix: &str) -> bool {
        if !self.starts_with(prefix) {
            return false;
        }
        for _ in prefix.chars() {
            let _ = self.advance_char();
        }
        true
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            let _ = self.advance_char();
        }
    }

    fn error(&self, message: impl Into<String>) -> SvgConvertRefusal {
        SvgConvertRefusal::new(message, Some(self.line), Some(self.col))
    }

    fn skip_until(&mut self, sentinel: &str) -> Result<(), SvgConvertRefusal> {
        let start_line = self.line;
        let start_col = self.col;
        while self.pos < self.input.len() {
            if self.advance_str(sentinel) {
                return Ok(());
            }
            let _ = self.advance_char();
        }
        Err(SvgConvertRefusal::new(format!("unterminated `{sentinel}` in SVG markup"), Some(start_line), Some(start_col)))
    }

    fn read_name(&mut self) -> String {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.') {
                let _ = self.advance_char();
            } else {
                break;
            }
        }
        self.input.get(start..self.pos).unwrap_or("").to_owned()
    }

    fn read_attr_value(&mut self) -> Result<String, SvgConvertRefusal> {
        self.skip_ws();
        let Some(quote @ ('"' | '\'')) = self.peek() else {
            return Err(self.error("expected quoted attribute value in SVG markup"));
        };
        let _ = self.advance_char();
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch == quote {
                let raw = self.input.get(start..self.pos).unwrap_or("");
                let _ = self.advance_char();
                return Ok(unescape_xml(raw));
            }
            let _ = self.advance_char();
        }
        Err(self.error("unterminated quoted attribute value in SVG markup"))
    }

    fn parse_nodes(&mut self, closing: Option<&str>, depth: usize) -> Result<Vec<XmlNode>, SvgConvertRefusal> {
        const MAX_XML_DEPTH: usize = 128;
        if depth > MAX_XML_DEPTH {
            return Err(self.error("SVG nesting depth exceeds limit"));
        }
        let mut nodes = Vec::new();
        while self.pos < self.input.len() {
            if self.starts_with("<!--") {
                let _ = self.advance_str("<!--");
                self.skip_until("-->")?;
                continue;
            }
            if self.starts_with("<![CDATA[") {
                let _ = self.advance_str("<![CDATA[");
                let start = self.pos;
                let mut end = self.pos;
                let mut closed = false;
                while self.pos < self.input.len() {
                    if self.starts_with("]]>") {
                        end = self.pos;
                        let _ = self.advance_str("]]>");
                        closed = true;
                        break;
                    }
                    let _ = self.advance_char();
                }
                if !closed {
                    return Err(self.error("unterminated CDATA section in SVG markup"));
                }
                let text = self.input.get(start..end).unwrap_or("").to_owned();
                nodes.push(XmlNode::Text(text));
                continue;
            }
            if self.starts_with("<?") {
                let _ = self.advance_str("<?");
                self.skip_until("?>")?;
                continue;
            }
            if self.starts_with("<!") {
                let _ = self.advance_str("<!");
                self.skip_doctype()?;
                continue;
            }
            if self.starts_with("</") {
                let _ = self.advance_str("</");
                self.skip_ws();
                let name = self.read_name();
                self.skip_ws();
                if !self.advance_str(">") {
                    return Err(self.error(format!("expected `>` after closing tag `</{name}`")));
                }
                match closing {
                    Some(expected) if expected == name => return Ok(nodes),
                    Some(expected) => return Err(self.error(format!("mismatched closing tag `</{name}>`, expected `</{expected}>`"))),
                    None => return Err(self.error(format!("unexpected closing tag `</{name}>`"))),
                }
            }
            if self.peek() == Some('<') {
                let el = self.parse_element(depth)?;
                nodes.push(XmlNode::Element(el));
                continue;
            }
            let start = self.pos;
            while let Some(ch) = self.peek() {
                if ch == '<' {
                    break;
                }
                let _ = self.advance_char();
            }
            let raw = self.input.get(start..self.pos).unwrap_or("");
            if !raw.is_empty() {
                nodes.push(XmlNode::Text(unescape_xml(raw)));
            }
        }
        if let Some(expected) = closing {
            return Err(self.error(format!("unclosed tag `<{expected}>` in SVG markup")));
        }
        Ok(nodes)
    }

    fn skip_doctype(&mut self) -> Result<(), SvgConvertRefusal> {
        let mut brackets: u32 = 0;
        while let Some(ch) = self.advance_char() {
            if ch == '[' {
                brackets = brackets.saturating_add(1);
            } else if ch == ']' {
                brackets = brackets.saturating_sub(1);
            } else if ch == '>' && brackets == 0 {
                return Ok(());
            }
        }
        Err(self.error("unterminated `<!...>` declaration in SVG markup"))
    }

    fn parse_element(&mut self, depth: usize) -> Result<XmlElement, SvgConvertRefusal> {
        let _ = self.advance_char(); // '<'
        self.skip_ws();
        let name = self.read_name();
        if name.is_empty() {
            return Err(self.error("expected tag name after `<` in SVG markup"));
        }
        let mut attributes = Vec::new();
        let self_closing;
        loop {
            self.skip_ws();
            if self.advance_str("/>") {
                self_closing = true;
                break;
            }
            if self.advance_str(">") {
                self_closing = false;
                break;
            }
            if self.pos >= self.input.len() {
                return Err(self.error(format!("unterminated opening tag `<{name}`")));
            }
            let attr_name = self.read_name();
            if attr_name.is_empty() {
                return Err(self.error(format!("unexpected character in `<{name}>` attribute list")));
            }
            self.skip_ws();
            if !self.advance_str("=") {
                return Err(self.error(format!("expected `=` after attribute `{attr_name}` on `<{name}>`")));
            }
            let attr_value = self.read_attr_value()?;
            attributes.push((attr_name, attr_value));
        }
        let children = if self_closing {
            Vec::new()
        } else {
            self.parse_nodes(Some(&name), depth.saturating_add(1))?
        };
        Ok(XmlElement { name, attributes, children })
    }
}

fn parse_xml(input: &str) -> Result<Vec<XmlNode>, Vec<SvgConvertRefusal>> {
    let trimmed = input.trim_start_matches('\u{feff}');
    if trimmed.trim().is_empty() {
        return Err(vec![SvgConvertRefusal::new("SVG markup is empty", Some(1), Some(1))]);
    }
    let mut parser = XmlParser::new(trimmed);
    parser.parse_nodes(None, 0).map_err(|err| vec![err])
}

fn unescape_xml(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        if let Some(before) = rest.get(..amp) {
            out.push_str(before);
        }
        let after_amp = rest.get(amp.saturating_add(1)..).unwrap_or("");
        if let Some(semi) = after_amp.find(';') {
            let entity = after_amp.get(..semi).unwrap_or("");
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => entity
                    .get(2..)
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .and_then(char::from_u32),
                _ if entity.starts_with('#') => entity
                    .get(1..)
                    .and_then(|dec| dec.parse::<u32>().ok())
                    .and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = after_amp.get(semi.saturating_add(1)..).unwrap_or("");
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    #[test]
    fn converts_standard_svg_and_compiles_cleanly_in_nux() {
        let markup = r##"<?xml version="1.0" encoding="UTF-8"?>
<!-- Badge icon -->
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="48px" height="48px" fill="none">
  <title>Check &amp; Done</title>
  <defs><linearGradient id="g"><stop offset="0%"/></linearGradient></defs>
  <g id="icon" transform="translate(1 2)">
    <circle id="ring" cx="12" cy="12" r="10" style="stroke: #16a34a; stroke-width: 2px; opacity: 0.9" />
    <rect x="4" y="4" width="16" height="16" rx="3" fill="url(#g)" stroke="#111111" />
    <path id="tick" d="M7 12 L11 16 L17 8" stroke="currentColor" stroke-width="2" stroke-linecap="round" />
    <ellipse cx="12" cy="12" rx="6" ry="4" fill="none" />
    <line x1="2" y1="2" x2="6" y2="6" stroke="#333333" />
    <polyline points="1,1 3,3 5,1" stroke="#333333" />
    <polygon points="10,2 12,6 8,6" fill="#222222" />
  </g>
</svg>"##;

        let conversion = convert_markup(markup, 6).expect("conversion succeeds");
        assert!(conversion.lines.starts_with("      svg viewBox=\"0 0 24 24\" width=48 height=48 fill=\"none\"\n"), "{}", conversion.lines);
        assert!(conversion.lines.contains("        title \"Check & Done\"\n"), "{}", conversion.lines);
        assert!(conversion.lines.contains("        g id=\"icon\" transform=\"translate(1 2)\"\n"), "{}", conversion.lines);
        assert!(conversion.lines.contains("          circle id=\"ring\" cx=12 cy=12 r=10 stroke=\"#16a34a\" stroke-width=2 opacity=0.9\n"), "{}", conversion.lines);
        assert!(conversion.dropped.contains(&"<defs>".to_owned()), "{:?}", conversion.dropped);
        assert!(conversion.dropped.contains(&"rect@fill".to_owned()), "{:?}", conversion.dropped);

        // Round-trip through the real Nux compiler!
        let program_src = format!(
            "\
routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column
{}
",
            conversion.lines
        );
        let files = [("main.pr", program_src.as_str())];
        let checked = crate::check(&files, "main").unwrap_or_else(|r| panic!("converted SVG failed to compile:\n{}\n{}", conversion.lines, r.text(&files)));
        assert_eq!(checked.components.len(), 2);
    }

    #[test]
    fn refuses_empty_and_malformed_svg() {
        assert!(lines_from_markup("", 0).is_err());
        assert!(lines_from_markup("<div>not svg</div>", 0).is_err());
        assert!(lines_from_markup("<svg><path d=\"M0 0\"></svg>", 0).is_err());
    }

    /// UNIV-8400 P2 #1 & #4: convert `pt` units by 96/72 (`72pt` -> `96`) and
    /// drop non-numeric percentage/relative lengths on `NUMERIC_ATTRS` rather
    /// than emitting invalid quoted strings that `primer-compile::check` refuses.
    #[test]
    fn converts_pt_lengths_and_drops_non_numeric_units() {
        let markup = r##"<svg viewBox="0 0 96 96" width="72pt" height="36pt" stroke-width="2em">
  <rect x="0" y="0" width="50%" height="24pt" stroke="#111111" stroke-width="1.5em" />
  <circle cx="12" cy="12" r="25%" fill="#222222" />
</svg>"##;
        let conversion = convert_markup(markup, 6).expect("conversion succeeds");
        assert!(
            conversion.lines.starts_with("      svg viewBox=\"0 0 96 96\" width=96 height=48\n"),
            "{}",
            conversion.lines
        );
        assert!(conversion.lines.contains("height=32"), "24pt -> 32px:\n{}", conversion.lines);
        assert!(!conversion.lines.contains("50%"), "percentage width must be omitted:\n{}", conversion.lines);
        assert!(!conversion.lines.contains("2em"), "em stroke-width must be omitted:\n{}", conversion.lines);
        assert!(!conversion.lines.contains("1.5em"), "em stroke-width must be omitted:\n{}", conversion.lines);
        assert!(!conversion.lines.contains("25%"), "percentage radius must be omitted:\n{}", conversion.lines);
        assert!(conversion.dropped.contains(&"svg@stroke-width".to_owned()), "{:?}", conversion.dropped);
        assert!(conversion.dropped.contains(&"rect@width".to_owned()), "{:?}", conversion.dropped);
        assert!(conversion.dropped.contains(&"rect@stroke-width".to_owned()), "{:?}", conversion.dropped);
        assert!(conversion.dropped.contains(&"circle@r".to_owned()), "{:?}", conversion.dropped);

        // Resulting Nux lines must compile cleanly with zero refusals.
        let program_src = format!(
            "\
routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column
{}
",
            conversion.lines
        );
        let files = [("main.pr", program_src.as_str())];
        crate::check(&files, "main")
            .unwrap_or_else(|r| panic!("converted SVG failed to compile:\n{}\n{}", conversion.lines, r.text(&files)));
    }
}
