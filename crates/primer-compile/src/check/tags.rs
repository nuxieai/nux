//! A tag a library brings in, as the checker reads it: its declaration in
//! a library Nuxie ships, and each use of it in a view.
//!
//! **A declaration.** `tag text-range  engine="TextModifierRange"
//! inside="text-motion"`, its attributes beneath it as fields, each with
//! its type and the property of the engine object it sets
//! (`property="offset"`). Only a library Nuxie ships writes one
//! (`tag.place`): an Experience's own files build a view from the
//! language's tags, the tags a library brings in, and their own
//! components. A file brings a tag in by name, as any declaration, and a
//! view that writes one it does not bring in is refused with the `use`
//! line it lacks (`use.missing`).
//!
//! **Where it stands.** A tag with `inside=` stands directly beneath one
//! of the tags it names, and a tag holds only the tags whose `inside=`
//! names it (`tag.inside`); one with no `inside=` stands wherever an
//! element does, outside any `if` or `match` (`tag.inside`): what a tag
//! on a side of one means is not settled. A tag takes no space and draws
//! nothing of its own.
//!
//! **What it takes.** `id`, and the attributes its library declares
//! (`tag.attribute`), each it does not declare optional given
//! (`tag.missing`), each written out as its type says (`tag.value`): a
//! number, quoted text, one of an `enum`'s words, or an element of the
//! same view by its `id`. A library holds some of its own to a rule of its
//! own: `nux/text`'s `target=` names a `text` that has words
//! (`text-motion.target`), and its `unit=` is a unit the engine counts by
//! (`text-range.unit`).
//!
//! **Where it goes.** A tag that names an element by its `id` is checked
//! once the whole view is ([`Checker::place_tags`]), and goes with that
//! element ([`out::ElementDecl::tags`]): its object is the engine's under
//! the element's, wherever in the view the tag stands. Its tags beneath it
//! go with it.

use super::headings::{IdPlace, Step};
use super::look::Within;
use super::meter::Meter;
use super::view::Named;
use super::near::{Pick, What};
use super::{Checker, Found, Item, Site, Space, TypeAt, Untyped, near};
use crate::checked::{
    self as out, Animation, FieldDecl, HostTagAttribute, HostTagDecl, HostTagFrame, HostTagJoin, HostTagKey, HostTagPlace, HostTagValue, Leads, TagDecl, TagFrame, TagJoin, TagKey, TagValue, Ty, ViewNode,
};
use crate::hashed::HashMap;
use crate::library;
use crate::refusals::{self as ids, Edit, Kind, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span};
use crate::words;

/// Internal metadata stored parallel to [`ComponentInfo::host_tags`]: the
/// declared tag index and the view-tree steps to its enclosing element.
pub(super) struct HostTagMeta {
    pub(super) declared: usize,
    pub(super) at: Vec<Step>,
}

/// One typed event declared beneath an external library host widget tag
/// (`event on_select(id: string)` or `event on_sort(key: string, dir: string)`).
#[derive(Clone)]
pub(super) struct WidgetEvent<'a> {
    pub(super) name: &'a str,
    pub(super) params: Vec<Ty>,
}

/// Whether a library's tag makes an engine object, is read by a shipped host
/// tool (such as recording), or is a renderer-agnostic external-library host
/// widget lowered as a layout host-module leaf (`TYPE_HOST_MODULE`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum TagKind<'a> {
    Engine(&'a str),
    Host { host: &'a str, boxed: bool },
    Widget { host: &'a str },
}

/// A tag a library declares, read from its declaration.
pub(super) struct TagInfo<'a> {
    pub(super) file: usize,
    pub(super) syntax: &'a syn::Tag,
    /// Whether it makes an engine object (`engine=`), is read by a shipped host
    /// (`host=`, with optional `layout="box"`), or is an external-library host
    /// widget (`tag <hyphenated-name> host="..."`).
    kind: TagKind<'a>,
    /// The tags it stands directly beneath, `inside="text-motion"`; none
    /// when it stands wherever an element does.
    inside: Vec<&'a str>,
    /// The attributes it takes, in the order declared (shipped tags).
    fields: Vec<TagField<'a>>,
    /// Fully typed Primer prop declarations for `TagKind::Widget` (resolved in [`Checker::resolve_library_widgets`]).
    pub(super) widget_props: Vec<FieldDecl>,
    /// Index into `widget_props` by prop name.
    pub(super) widget_props_by_name: HashMap<&'a str, usize>,
    /// Typed event declarations for `TagKind::Widget` (resolved in [`Checker::resolve_library_widgets`]).
    pub(super) widget_events: Vec<WidgetEvent<'a>>,
    /// Parsed `// @capability` annotation on a library `tag` declaration.
    pub(super) capability: Option<crate::capabilities::CapabilityAnnotation>,
}

impl<'a> TagInfo<'a> {
    pub(super) fn is_host(&self) -> bool {
        matches!(self.kind, TagKind::Host { .. })
    }

    pub(super) fn is_widget(&self) -> bool {
        matches!(self.kind, TagKind::Widget { .. })
    }

    pub(super) fn has_keyable(&self) -> bool {
        self.is_host() || self.fields.iter().any(|field| field.keyable) // unmetered: fields declared by shipped library
    }
}

impl<'a> Checker<'a> {
    /// Whether `declared` is `nux/graphics`'s `canvas` tag, which behaves
    /// like a visual element (layout box, quoted script path, dynamic inputs)
    /// rather than a static `TagDecl`.
    pub(super) fn is_canvas_tag(&self, declared: usize) -> bool {
        self.is_graphics_tag(declared, library::CANVAS)
    }

    pub(super) fn is_shader_tag(&self, declared: usize) -> bool {
        self.is_graphics_tag(declared, library::SHADER)
    }

    pub(super) fn is_shader_effect_tag(&self, declared: usize) -> bool {
        self.is_graphics_tag(declared, library::SHADER_EFFECT)
    }

    pub(super) fn is_shader_paint_tag(&self, declared: usize) -> bool {
        self.is_graphics_tag(declared, library::SHADER_PAINT)
    }

    pub(super) fn is_model3d_tag(&self, declared: usize) -> bool {
        self.is_graphics_tag(declared, library::MODEL3D)
    }

    pub(super) fn is_scene3d_tag(&self, declared: usize) -> bool {
        self.is_graphics_tag(declared, library::SCENE3D)
    }

    pub(super) fn is_library_widget_tag(&self, declared: usize) -> bool {
        self.tags.get(declared).is_some_and(TagInfo::is_widget)
    }

    /// Resolves full Primer prop types and event parameter types on every
    /// external-library `tag <name> host="..."` widget once shapes are resolved.
    pub(super) fn resolve_library_widgets(&mut self) {
        for idx in self.meter.each(0..self.tags.len()) {
            let Some((file, syntax, is_widget)) = self
                .tags
                .get(idx)
                .map(|info| (info.file, info.syntax, info.is_widget()))
            else {
                continue;
            };
            if !is_widget {
                continue;
            }
            let (widget_props, widget_props_by_name) =
                self.fields(Site::File(file), &syntax.fields, TypeAt::Field);
            let mut widget_events = Vec::new();
            let mut seen_events: HashMap<&'a str, Span> = HashMap::new();
            for ev in self.meter.each(&syntax.events) {
                let ev_name = ev.name.text.as_str();
                if matches!(
                    ev_name,
                    words::ID
                        | words::SHARED_ELEMENT
                        | words::CLASS
                        | words::PRESS
                        | words::CONTENT_KEY
                        | words::app::HATCH
                        | words::app::POPOVER
                        | words::app::POPOVER_TARGET
                        | words::app::COMMAND_FOR
                        | words::app::COMMAND
                        | words::app::EVENT_HOVER
                        | words::app::EVENT_CONTEXTMENU
                        | words::app::EVENT_DBLCLICK
                        | words::app::EVENT_KEY
                        | words::app::EVENT_KEYUP
                        | words::SWIPERIGHT
                        | words::SWIPELEFT
                        | words::SWIPEUP
                        | words::SWIPEDOWN
                        | words::SWIPE_MODE
                        | words::SWIPE_THRESHOLD
                        | words::DRAG_CROSS_AXIS
                        | primer_plan::TAP_EVENT
                        | "keydown"
                ) || ev_name.starts_with("data-")
                {
                    let message = format!(
                        "host widget `{}` cannot declare event `{ev_name}`: that event or attribute name is reserved by Primer elements",
                        syntax.name.text
                    );
                    self.refuse(file, ev.name.span, ids::TAG_ATTRIBUTE, message, ids::TAG_ATTRIBUTE.remedy());
                    continue;
                }
                if seen_events.insert(ev_name, ev.name.span).is_some() {
                    let message = format!(
                        "event `{ev_name}` is declared twice on `{}`",
                        syntax.name.text
                    );
                    self.refuse(
                        file,
                        ev.name.span,
                        ids::NAME_DECLARED_TWICE,
                        message,
                        ids::NAME_DECLARED_TWICE.remedy(),
                    );
                    continue;
                }
                if widget_props_by_name.contains_key(ev_name) {
                    let message = format!(
                        "`{ev_name}` is declared as both a prop and an event on `{}`",
                        syntax.name.text
                    );
                    self.refuse(
                        file,
                        ev.name.span,
                        ids::NAME_DECLARED_TWICE,
                        message,
                        ids::NAME_DECLARED_TWICE.remedy(),
                    );
                    continue;
                }
                let sig = self.signature(
                    file,
                    &ev.parameters,
                    TypeAt::Parameter,
                    Untyped::Refused(ev.span.start),
                );
                let params = self.meter.each(sig.parameters).map(|p| p.ty).collect();
                widget_events.push(WidgetEvent { name: ev_name, params });
            }
            if let Some(info) = self.tags.get_mut(idx) {
                info.widget_props = widget_props;
                info.widget_props_by_name = widget_props_by_name;
                info.widget_events = widget_events;
            }
        }
    }

    fn is_graphics_tag(&self, declared: usize, expected: &str) -> bool {
        let Some(tag) = self.tags.get(declared) else { return false };
        let path = self.files.get(tag.file).map_or("", |file| file.path);
        path == library::GRAPHICS && tag.syntax.name.text == expected
    }
}

/// One attribute a tag takes, as its library declares it.
#[derive(Clone)]
struct TagField<'a> {
    name: &'a str,
    is: TagType<'a>,
    /// Written `option<T>`: a use may leave it out.
    optional: bool,
    /// Written `keyable`: a `keyframes` block may move this attribute under a
    /// heading naming the tag.
    keyable: bool,
    /// The property of the engine object it sets; none for one the
    /// compiler or host reads itself.
    property: Option<&'a str>,
}

/// The type of an attribute a tag takes.
#[derive(Clone, PartialEq)]
enum TagType<'a> {
    Number,
    Text,
    Boolean,
    /// One of a few quoted words, `enum<"letter", "word">`.
    Choice(Vec<&'a str>),
    /// An element or tag of the same view, by its `id` ([`words::ID_TYPE`]).
    Id,
    /// An element of the Experience's views by its quoted `id`, or bare `none`.
    ElementId,
    /// A file in the folder, quoted path checked against handed-in assets.
    File,
    /// A time in `ms` or `s`, whole or decimal (`3.2s`, `600ms`).
    Time,
    /// A bare `take` name declared in any non-test file of the Experience.
    Take,
}

impl TagType<'_> {
    /// Whether a keyed attribute of this type eases continuously between keys
    /// (`number` and `time`); all other types are held with easing progress.
    fn eases(&self) -> bool {
        matches!(self, TagType::Number | TagType::Time)
    }
}

/// A tag of a view that names an element by its `id`, waiting for the
/// whole view to be checked ([`Checker::place_tags`]).
pub(super) struct Placed<'a> {
    component: usize,
    /// The declaration of its tag.
    declared: usize,
    /// The attribute that names the element, and the `id` it names.
    field: &'a str,
    named: &'a syn::Expr,
    tag: TagDecl,
}

/// A `shader-effect` written with `target="id"`, waiting to attach to its
/// target element in [`Checker::place_tags`].
pub(super) struct PlacedShaderEffect<'a> {
    pub(super) component: usize,
    pub(super) named: &'a syn::Expr,
    pub(super) effect: out::ShaderEffect,
}

/// A `shader-paint` written with `target="id"`, waiting to attach to its
/// target element in [`Checker::place_tags`].
pub(super) struct PlacedShaderPaint<'a> {
    pub(super) component: usize,
    pub(super) named: &'a syn::Expr,
    pub(super) paint: out::ShaderPaint,
}

/// An attribute of type `id` on a host tag, waiting for the whole view to be
/// checked ([`Checker::place_tags`]).
pub(super) struct PlacedHostId<'a> {
    component: usize,
    declared: usize,
    field: &'a str,
    tag_name: &'a str,
    named: &'a syn::Expr,
}

/// An attribute of type `element-id` on a host tag, waiting for every route's
/// view to be checked ([`Checker::check_host_element_ids`]).
pub(super) struct PendingElementId<'a> {
    file: usize,
    field: &'a str,
    named: &'a syn::Expr,
}

/// The refusal a library holds one of its own attributes to, in place of
/// `tag.value`, by the library's path, the tag and the attribute.
fn own_kind(path: &str, tag: &str, field: &str) -> Option<Kind> {
    match (path, tag, field) {
        (library::TEXT, library::TEXT_MOTION, library::TEXT_TARGET) => Some(ids::TEXT_MOTION_TARGET),
        (library::TEXT, library::TEXT_RANGE, library::TEXT_UNIT) => Some(ids::TEXT_RANGE_UNIT),
        _ => None,
    }
}

/// The tags of the language's an attribute of type `id` may name, by the
/// library's path, the tag and the attribute.
fn target_tags(path: &str, tag: &str, field: &str) -> &'static [&'static str] {
    match (path, tag, field) {
        (library::TEXT, library::TEXT_MOTION, library::TEXT_TARGET) => &[words::TEXT],
        (library::RECORDING, library::RECORDING_CAMERA, library::RECORDING_TARGET_DEVICE) => &[library::RECORDING_DEVICE],
        _ => &[],
    }
}

/// The engine's value for the word `word` of a choice, by the library's
/// path, the tag and the attribute: `nux/text`'s units by
/// [`library::TEXT_UNITS`], and any other by its place among the words.
fn choice_value(path: &str, tag: &str, field: &str, words: &[&str], word: &str) -> Option<u32> {
    if (path, tag, field) == (library::TEXT, library::TEXT_RANGE, library::TEXT_UNIT) {
        return library::TEXT_UNITS.iter().find(|(unit, _)| *unit == word).map(|(_, value)| *value); // unmetered: the units its library declares
    }
    words.iter().position(|known| *known == word).and_then(|at| u32::try_from(at).ok()) // unmetered: the words of a choice its library declares
}

/// A list of words in backticks, `a`, `b` and `c`, with `last` before the
/// last ("and", "or").
fn listed(names: &[&str], last: &str, mark: impl Fn(&str) -> String) -> String {
    match names {
        [] => String::new(),
        [one] => mark(one),
        [before @ .., end] => format!("{} {last} {}", before.iter().map(|name| mark(name)).collect::<Vec<_>>().join(", "), mark(end)), // unmetered: a list its library declares
    }
}

/// `a `text-motion``, or `an `id``.
fn a(name: &str) -> String {
    let article = if name.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
    format!("{article} `{name}`")
}

impl<'a> Checker<'a> {
    /// `tag name`: a tag of the view a library Nuxie ships declares, read
    /// from its line and its fields. In any other file it is refused where
    /// its name is written (`tag.place`), and its name is broken, so its
    /// uses are refused nothing more.
    pub(super) fn declare_tag(&mut self, file: usize, tag: &'a syn::Tag) -> Item {
        let Some(info) = self.files.get(file) else { return Item::Broken };
        let text = |name: &str| {
            tag.attributes.iter().find(|attribute| attribute.name.text == name).and_then(|attribute| match &attribute.value.kind { // unmetered: the attributes of a tag's header line
                syn::ExprKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
        };
        if !info.shipped {
            let path = info.path;
            let name = &tag.name.text;
            let host = text(words::TAG_HOST);
            let has_engine = text(words::ENGINE).is_some();
            let has_inside = text(words::INSIDE).is_some();
            if info.external && let Some(host) = host && !host.is_empty() && !has_engine && !has_inside {
                if !library::is_valid_host_module_tag(name) {
                    let message = format!(
                        "`{name}` is not a valid library widget tag name in `{path}`: use a lowercase hyphenated name that does not collide with built-in tags"
                    );
                    self.refuse(file, tag.name.span, ids::TAG_PLACE, message, ids::TAG_PLACE.remedy());
                    return Item::Broken;
                }
                let id = self.tags.len();
                self.tags.push(TagInfo {
                    file,
                    syntax: tag,
                    kind: TagKind::Widget { host },
                    inside: Vec::new(),
                    fields: Vec::new(),
                    widget_props: Vec::new(),
                    widget_props_by_name: HashMap::new(),
                    widget_events: Vec::new(),
                    capability: None,
                });
                return Item::Tag(id);
            }
            let message = format!("`{name}` is declared with `{}` in `{path}{}`, and only a library Nuxie ships declares a tag", words::TAG, words::SOURCE_EXTENSION);
            self.refuse(file, tag.name.span, ids::TAG_PLACE, message, ids::TAG_PLACE.remedy());
            return Item::Broken;
        }
        let kind = match text(words::TAG_HOST) {
            Some(host) => TagKind::Host { host, boxed: text(words::LAYOUT) == Some("box") },
            None => TagKind::Engine(text(words::ENGINE).unwrap_or_default()),
        };
        let inside = text(words::INSIDE).map(|names| names.split_whitespace().collect()).unwrap_or_default();
        let mut fields = Vec::new();
        for field in self.meter.each(&tag.fields) {
            let (is, optional) = match &field.is.kind {
                syn::TypeKind::Optional(inner) => (&inner.kind, true),
                other => (other, false),
            };
            let is = match is {
                syn::TypeKind::Named(name) if name == "number" => TagType::Number,
                syn::TypeKind::Named(name) if name == "string" => TagType::Text,
                syn::TypeKind::Named(name) if name == "boolean" => TagType::Boolean,
                syn::TypeKind::Named(name) if name == words::ID_TYPE => TagType::Id,
                syn::TypeKind::Named(name) if name == words::ELEMENT_ID_TYPE => TagType::ElementId,
                syn::TypeKind::Named(name) if name == words::FILE_TYPE => TagType::File,
                syn::TypeKind::Named(name) if name == words::TIME_TYPE => TagType::Time,
                syn::TypeKind::Named(name) if name == words::TAKE_TYPE => TagType::Take,
                syn::TypeKind::Enum(members) => TagType::Choice(members.iter().map(|member| member.text.as_str()).collect()), // unmetered: the words of a choice its library declares
                _ => continue,
            };
            let property = field.rules.iter().find(|rule| rule.name.text == words::PROPERTY).and_then(|rule| match rule.value.as_ref().map(|value| &value.kind) { // unmetered: a field's rules in a shipped library
                Some(syn::ExprKind::Text(text)) => Some(text.as_str()),
                _ => None,
            });
            let keyable = field.rules.iter().any(|rule| rule.name.text == words::KEYABLE && rule.value.is_none()); // unmetered: a field's rules in a shipped library
            fields.push(TagField { name: field.name.text.as_str(), is, optional, keyable, property });
        }
        let id = self.tags.len();
        self.tags.push(TagInfo {
            file,
            syntax: tag,
            kind,
            inside,
            fields,
            widget_props: Vec::new(),
            widget_props_by_name: HashMap::new(),
            widget_events: Vec::new(),
            capability: None,
        });
        Item::Tag(id)
    }

    /// The tag a library declares that `element`, in the view of
    /// `component`, names, when its file brings it in.
    pub(super) fn library_tag_of(&self, component: usize, element: &syn::Element) -> Option<usize> {
        let cx = self.cx(Site::Component(component));
        match self.find(&cx, element.tag.text.as_str(), Space::Value) {
            Found::Item(Item::Tag(declared)) => Some(declared),
            _ => None,
        }
    }

    /// The path of the library that declares the tag `declared`.
    fn tag_path(&self, declared: usize) -> &'a str {
        self.tags.get(declared).and_then(|info| self.files.get(info.file)).map_or("", |file| file.path)
    }

    /// A tag a library declares, written in the view of `component` beneath
    /// an element of the language's or at the top of the view, where
    /// `holder` says: one with `inside=` stands only beneath the tags it
    /// names (`tag.inside`). Its attributes and the tags beneath it are
    /// read, and it waits for the whole view to be checked to go with the
    /// element it names ([`Self::place_tags`]).
    pub(super) fn view_tag(&mut self, component: usize, declared: usize, element: &'a syn::Element, named: &mut Named<'a>) {
        let file = self.site_file(Site::Component(component));
        let Some(inside) = self.tags.get(declared).map(|info| info.inside.clone()) else { return };
        if self.in_side > 0 || !self.view_rows.is_empty() {
            let tag = element.tag.text.as_str();
            let (message, fix) = if self.in_side > 0 {
                (
                    format!("`{tag}` stands outside any `{}` or `{}`, and this one is on a side of one", words::IF, words::MATCH),
                    format!("Move this `{tag}` out of the `{}` or `{}`, beside it.", words::IF, words::MATCH),
                )
            } else {
                (
                    format!("`{tag}` stands outside any `{}`, and this one is inside a row of one", words::FOR),
                    format!("Move this `{tag}` out of the `{}`, beside it.", words::FOR),
                )
            };
            self.refuse(file, element.tag.span, ids::TAG_INSIDE, message, Remedy::written(Written::TagInsideSide, fix));
            return;
        }
        if let Some(first) = inside.first() {
            let tag = element.tag.text.as_str();
            let beneath = match self.view_holder {
                Some(holder) => format!("this one is beneath {}", a(holder)),
                None => "this one is at the top of the view".to_string(),
            };
            let stands = listed(&inside, "or", a);
            let message = format!("`{tag}` stands directly beneath {stands}, and {beneath}");
            let fix = Remedy::written(Written::TagInsideBeneath, format!("Move this `{tag}` beneath {}.", a(first)));
            self.refuse(file, element.tag.span, ids::TAG_INSIDE, message, fix);
            return;
        }
        let kind = match self.tags.get(declared) {
            Some(info) => info.kind,
            None => return,
        };
        match kind {
            TagKind::Engine(_) => {
                let Some((tag, target)) = self.tag_read(component, file, declared, element, named) else { return };
                let Some((field, at)) = target else { return };
                self.placed_tags.push(Placed { component, declared, field, named: at, tag });
            }
            TagKind::Host { host, boxed } => {
                self.host_tag_read(component, file, declared, host, boxed, element, named);
            }
            TagKind::Widget { .. } => {}
        }
    }

    /// Reads a host-read tag (`host=`), checking its attributes (and optional
    /// box placement attributes when `boxed`) and storing it on the component
    /// so the host emitter and recording checker see it while the shipped view
    /// remains untouched.
    #[allow(clippy::too_many_arguments)]
    fn host_tag_read(
        &mut self,
        component: usize,
        file: usize,
        declared: usize,
        host: &'a str,
        boxed: bool,
        element: &'a syn::Element,
        named: &mut Named<'a>,
    ) {
        let path = self.tag_path(declared);
        let Some((canonical_tag, fields)) = self.tags.get(declared).map(|info| (info.syntax.name.text.as_str(), info.fields.clone())) else { return };
        let tag = element.tag.text.as_str();
        let mut takes: Vec<&'a str> = std::iter::once(words::ID).chain(fields.iter().map(|field| field.name)).collect(); // unmetered: the attributes its library declares
        let own_takes_said = listed(&takes, "and", |name| format!("`{name}`"));
        if boxed {
            for placement in words::USE_PLACEMENT { // unmetered: fixed list of placement words
                if !takes.contains(placement) {
                    takes.push(placement);
                }
            }
        }
        let attribute_fix = || tag_attribute_remedy(tag, &own_takes_said, boxed);
        let mut id = None;
        let mut attributes = Vec::new();
        let mut box_attributes = Vec::new();
        let mut given: Vec<&str> = Vec::new();
        let mut meant: Vec<&str> = Vec::new();
        if let Some(content) = &element.content {
            let message = format!("`{tag}` takes no words after its tag: it draws nothing of its own");
            self.refuse(file, content.span, ids::TAG_ATTRIBUTE, message, attribute_fix());
        }
        if let Some(first) = element.arguments.as_ref().and_then(|arguments| arguments.first()) {
            let message = format!("`{tag}` is a tag, and takes its attributes written `name=value`");
            self.refuse(file, first.span, ids::TAG_ATTRIBUTE, message, attribute_fix());
        }
        for part in self.meter.each(&element.parts) {
            let message = format!("`{tag}` takes no `{}` part: it draws nothing of its own", words::PART_MARK);
            self.refuse(file, part.name.span, ids::TAG_ATTRIBUTE, message, attribute_fix());
        }
        for attribute in self.meter.each(&element.attributes) {
            let name = attribute.name.text.as_str();
            if self.meter.each(given.iter()).any(|known| *known == name) {
                let message = format!("`{name}` is given twice on this element");
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            given.push(name);
            if name == words::ID {
                id = self.element_id(file, &attribute.value, named);
                continue;
            }
            if let Some(field) = fields.iter().find(|field| field.name == name) { // unmetered: the attributes its library declares
                if let Some(value) = self.check_host_field_value(file, component, declared, path, canonical_tag, field, &attribute.value) {
                    attributes.push(HostTagAttribute { span: attribute.span, name: name.to_string(), value });
                }
                continue;
            }
            if boxed && words::USE_PLACEMENT.contains(&name) { // unmetered: fixed list of placement words
                if let Some(takes_look) = words::takes(name) {
                    if let Some(shown) = self.look_value(file, Within::Style, name, takes_look, &attribute.value) {
                        if has_env_length(self.meter, &shown) {
                            let message = format!(
                                "`{tag}`'s `{name}=` must be known when the file compiles (points, percent, or a keyword), not a length in `rem` or `env()`"
                            );
                            self.refuse(file, attribute.value.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                        } else {
                            box_attributes.push(out::AttributeDecl {
                                span: attribute.span,
                                name: attribute.name.clone(),
                                value: shown,
                                from: out::AttributeFrom::Element,
                                disabled: None,
                                lines: out::StyleLines::default(),
                            });
                        }
                    }
                } else {
                    self.unwritten_property(file, &attribute.name);
                }
                continue;
            }
            let near = match self.pick(name, |visit| {
                for known in self.meter.each(takes.iter().copied()) {
                    visit(known, What::Word("an attribute"));
                }
            }) {
                Pick::One(near, _) => Some(near),
                Pick::Nothing | Pick::Many(..) => None,
            };
            meant.extend(near); // unmetered: one word at most
            let tail = near.map(|near| format!("; `{near}` is spelled near it")).unwrap_or_default();
            let message = format!("`{tag}` takes no attribute `{name}`{tail}");
            self.refuse(file, attribute.name.span, ids::TAG_ATTRIBUTE, message, attribute_fix());
        }
        for field in self.meter.each(fields.iter().filter(|field| !field.optional)) {
            if self.meter.each(given.iter().chain(&meant)).any(|known| *known == field.name) {
                continue;
            }
            let name = field.name;
            let example = field_example(name, &field.is);
            let message = format!("`{tag}` is given no `{name}`, which it takes");
            let fix = tag_missing_remedy(name, &example);
            self.refuse(file, element.tag.span, ids::TAG_MISSING, message, fix);
        }
        // Children beneath a host tag: currently none of the host tags hold
        // child tags, so any line beneath one is refused (`tag.inside`).
        let holds: Vec<&'a str> = self.tags.iter().filter(|other| other.inside.contains(&canonical_tag)).map(|other| other.syntax.name.text.as_str()).collect(); // unmetered: the tags the shipped libraries declare
        for node in self.meter.each(&element.children) {
            let (at, word) = super::view::node_word(node);
            let holds_said = if holds.is_empty() { "holds nothing".to_string() } else { format!("holds only {}", listed(&holds, "and", |name| format!("`{name}`s"))) };
            let message = format!("`{tag}` {holds_said}, and this is {}", a(word));
            let fix = tag_inside_holds_remedy(word, tag);
            self.refuse(file, at, ids::TAG_INSIDE, message, fix);
        }
        let placement = self.apart(box_attributes);
        self.meter.charge(host.len().saturating_add(path.len()));
        let place = HostTagPlace { parents: self.view_parents.clone(), child_index: self.view_child_index };
        let steps = self.view_steps.clone();
        if let Some(info) = self.components.get_mut(component) {
            info.host_tags.push(HostTagDecl {
                span: element.span,
                tag: syn::Name { text: canonical_tag.to_owned(), span: element.tag.span },
                library: path.to_string(),
                host: host.to_string(),
                boxed,
                id,
                attributes,
                placement,
                place,
                joins: Vec::new(),
            });
            info.host_tag_meta.push(HostTagMeta { declared, at: steps });
        }
    }

    /// Checks one value written for `field` on a host-read tag, used both when
    /// the attribute is written directly on the tag and when a `keyframes`
    /// heading keys that attribute.
    #[allow(clippy::too_many_arguments)]
    fn check_host_field_value(
        &mut self,
        file: usize,
        component: usize,
        declared: usize,
        path: &'a str,
        tag: &'a str,
        field: &TagField<'a>,
        value: &'a syn::Expr,
    ) -> Option<HostTagValue> {
        let name = field.name;
        let own = own_kind(path, tag, name);
        match &field.is {
            TagType::Number => match number_of(value) {
                Some(number) => self.check_recording_number(file, path, tag, name, number, value.span).then_some(HostTagValue::Number(number)),
                None => {
                    if (path, tag, name) == (library::RECORDING, library::RECORDING_EXPORT, "fps") {
                        self.tag_value(file, value, name, "`30` or `60`", "fps=60", Some(ids::EXPORT_FPS));
                    } else {
                        self.tag_value(file, value, name, "a number written out", &format!("{name}=0.5"), own);
                    }
                    None
                }
            },
            TagType::Text => match &value.kind {
                syn::ExprKind::Text(text) => Some(HostTagValue::Text(text.clone())),
                _ => {
                    self.tag_value(file, value, name, "quoted text", &format!("{name}=\"…\""), own);
                    None
                }
            },
            TagType::Boolean => match &value.kind {
                syn::ExprKind::Boolean(flag) => Some(HostTagValue::Boolean(*flag)),
                _ => {
                    self.tag_value(file, value, name, "`true` or `false`", &format!("{name}=true"), own);
                    None
                }
            },
            TagType::Choice(choices) => match &value.kind {
                syn::ExprKind::Text(word) if choices.iter().any(|choice| *choice == word.as_str()) => Some(HostTagValue::Choice(word.clone())), // unmetered: the words of a choice its library declares
                _ => {
                    self.tag_choice(file, value, name, choices, own);
                    None
                }
            },
            TagType::Time => match time_ms_of(value) {
                Some(ms) => Some(HostTagValue::TimeMs(ms)),
                None => {
                    self.tag_value(file, value, name, "a time in `ms` or `s`", &format!("{name}=3.2s"), own);
                    None
                }
            },
            TagType::File => match &value.kind {
                syn::ExprKind::Text(file_path) => {
                    self.asset_row(file, value.span, file_path)?;
                    if (path, tag, name) == (library::RECORDING, library::RECORDING_AUDIO, "file") && !is_recording_audio_file(file_path) {
                        let message = format!(
                            "`{file_path}` is not an `.m4a`, `.mp3`, `.wav` or `.ogg` file: a `{}` plays only those formats",
                            library::RECORDING_AUDIO
                        );
                        self.meter.charge(message.len());
                        self.refuse(file, value.span, ids::AUDIO_KIND, message, ids::AUDIO_KIND.remedy());
                        return None;
                    }
                    Some(HostTagValue::File(file_path.clone()))
                }
                _ => {
                    self.tag_value(file, value, name, "a file path in quotes", &format!("{name}=\"assets/audio.wav\""), own);
                    None
                }
            },
            TagType::Take => match &value.kind {
                syn::ExprKind::Name(take_name) => {
                    // A line the reader refused may have declared
                    // this take: say nothing more of it.
                    if self.declared_takes.contains_key(take_name.as_str()) || self.files.iter().any(|info| !info.refused.is_empty()) { // unmetered: one look at each file handed in
                        Some(HostTagValue::Take(take_name.clone()))
                    } else {
                        self.unknown_take(file, value.span, take_name);
                        None
                    }
                }
                syn::ExprKind::Text(quoted) => {
                    let example = if !quoted.is_empty() && crate::tokens::leading_name(quoted) == quoted.as_str() { quoted.as_str() } else { "departure" };
                    self.tag_value(file, value, name, "a take's name without quotes", &format!("{name}={example}"), own);
                    None
                }
                _ => {
                    self.tag_value(file, value, name, "a take's name", &format!("{name}=departure"), own);
                    None
                }
            },
            TagType::ElementId => match &value.kind {
                syn::ExprKind::None => Some(HostTagValue::ElementId(None)),
                syn::ExprKind::Text(target_id) => {
                    if let Some(bare) = target_id.strip_prefix('#') {
                        let message = format!("`#{bare}` is a selector: name the element by its `{}` alone, `\"{bare}\"`", words::ID);
                        let kind = own.unwrap_or(ids::TAG_VALUE);
                        self.refuse(file, value.span, kind, message, kind.remedy());
                        None
                    } else {
                        self.pending_host_targets.push(PendingElementId { file, field: field.name, named: value });
                        Some(HostTagValue::ElementId(Some(target_id.clone())))
                    }
                }
                _ => {
                    self.tag_value(file, value, name, "an element's `id` in quotes or `none`", &format!("{name}=\"title\""), own);
                    None
                }
            },
            TagType::Id => match &value.kind {
                syn::ExprKind::Text(target_id) => {
                    if let Some(bare) = target_id.strip_prefix('#') {
                        let message = format!("`#{bare}` is a selector: name the element by its `{}` alone, `\"{bare}\"`", words::ID);
                        let kind = own.unwrap_or(ids::TAG_VALUE);
                        self.refuse(file, value.span, kind, message, kind.remedy());
                        None
                    } else {
                        self.placed_host_ids.push(PlacedHostId { component, declared, field: field.name, tag_name: tag, named: value });
                        Some(HostTagValue::ViewId(target_id.clone()))
                    }
                }
                _ => {
                    let takes_targets = target_tags(path, tag, name);
                    let target_desc = if takes_targets.is_empty() { "an `id` in quotes".to_string() } else { format!("{} by its `{}` in quotes", listed(takes_targets, "or", a), words::ID) };
                    self.tag_value(file, value, name, &target_desc, &format!("{name}=\"phone\""), own);
                    None
                }
            },
        }
    }

    /// Checks numeric bounds and allowed values that `nux/recording` holds
    /// its own tag attributes to (`export.fps`, `recording.value`), for both
    /// written attributes and keyed values.
    fn check_recording_number(&mut self, file: usize, path: &str, tag: &str, name: &str, number: f64, at: Span) -> bool {
        if path != library::RECORDING {
            return true;
        }
        match (tag, name) {
            (library::RECORDING_EXPORT, "fps") => {
                if number == 30.0 || number == 60.0 {
                    return true;
                }
                let message = format!("`fps={number}` is not a recording frame rate: a recording exports at `30` or `60` frames a second");
                self.refuse(file, at, ids::EXPORT_FPS, message, ids::EXPORT_FPS.remedy());
                false
            }
            (library::RECORDING_DEVICE, "opacity")
            | (library::RECORDING_CAMERA, "target-framing" | "target-strength")
            | (library::RECORDING_AUDIO, "volume") => {
                if number.is_finite() && (0.0..=1.0).contains(&number) {
                    return true;
                }
                let message = format!("`{name}={number}` is outside `0` to `1`: `{name}` is a share from `0` to `1`");
                let fix = Remedy::written(Written::RecordingValueFraction, format!("Write `{name}` between `0` and `1`, such as `{name}=0.5`."));
                self.refuse(file, at, ids::RECORDING_VALUE, message, fix);
                false
            }
            (library::RECORDING_DEVICE, "scale")
            | (library::RECORDING_CAMERA, "zoom" | "focal-length")
            | (library::RECORDING_AUDIO, "playback-rate") => {
                if number.is_finite() && number > 0.0 {
                    return true;
                }
                let example = if name == "focal-length" { "50" } else { "1" };
                let message = format!("`{name}={number}` must be above `0`: `{name}` takes a number greater than `0`");
                let fix = Remedy::written(Written::RecordingValuePositive, format!("Write `{name}` above `0`, such as `{name}={example}`."));
                self.refuse(file, at, ids::RECORDING_VALUE, message, fix);
                false
            }
            (library::RECORDING_CAMERA, "aperture") => {
                if number.is_finite() && number >= 0.0 {
                    return true;
                }
                let message = format!("`{name}={number}` must be `0` or above: `{name}` cannot be negative");
                let fix = Remedy::written(Written::RecordingValueNonnegative, format!("Write `{name}` as `0` or above, such as `{name}=0`."));
                self.refuse(file, at, ids::RECORDING_VALUE, message, fix);
                false
            }
            _ => true,
        }
    }

    /// Checks a `keyframes` heading that resolved to a host-read tag in
    /// `component`: verifies every keyed attribute is marked `keyable` on that
    /// tag, checks each key's value by the tag's own attribute rules, checks
    /// overlap against earlier animations on the same tag, and attaches the
    /// checked [`HostTagJoin`] to the tag.
    pub(super) fn check_host_tag_heading(
        &mut self,
        component: usize,
        host_index: usize,
        declared: usize,
        player_animation: &Animation,
        heading_index: usize,
    ) {
        let Some((block_file, syntax, block_name, heading_span, heading_id, heading_from, heading_to)) = self
            .keyframes
            .get(player_animation.keyframes)
            .and_then(|info| {
                let block = info.checked.as_ref()?;
                let heading = block.headings.get(heading_index)?;
                Some((info.file, info.syntax, block.name.text.clone(), heading.span, heading.id.text.clone(), heading.from, heading.to))
            })
        else {
            return;
        };
        let Some(written_heading) = self.meter.each(&syntax.headings).find(|h| h.span == heading_span) else { return };
        let path = self.tag_path(declared);
        let Some((tag_name, fields)) = self.tags.get(declared).map(|info| (info.syntax.name.text.as_str(), info.fields.clone())) else {
            return;
        };
        let (comp_file, host_tag_span) = self
            .components
            .get(component)
            .map_or((0, None), |info| (info.file, info.host_tags.get(host_index).map(|t| t.tag.span)));
        let keyable_names: Vec<&'a str> = fields.iter().filter(|f| f.keyable).map(|f| f.name).collect(); // unmetered: fields declared by shipped library
        let keyable_said = listed(&keyable_names, "and", |n| format!("`{n}`"));
        let mut checked_frames: Vec<HostTagFrame> = Vec::new();
        let mut keyed_attrs: Vec<String> = Vec::new();
        for written_frame in self.meter.each(&written_heading.frames) {
            let at = match written_frame.at {
                syn::FrameAt::Time(ms) => ms,
                syn::FrameAt::Percent(pct) => pct,
            };
            let mut curve = None;
            let mut keys: Vec<HostTagKey> = Vec::new();
            for attribute in self.meter.each(&written_frame.attributes) {
                let name = attribute.name.text.as_str();
                if name == words::CUE {
                    continue;
                }
                if name == words::TIMING_FUNCTION {
                    curve = self.host_tag_curve_value(block_file, &attribute.value);
                    continue;
                }
                let field = fields.iter().find(|f| f.name == name); // unmetered: fields declared by shipped library
                if let Some(field) = field.filter(|f| f.keyable) {
                    if let Some(value) = self.check_host_field_value(block_file, component, declared, path, tag_name, field, &attribute.value) {
                        if !self.meter.each(&keyed_attrs).any(|existing| existing == name) {
                            keyed_attrs.push(name.to_string());
                        }
                        keys.push(HostTagKey {
                            span: attribute.span,
                            attribute: name.to_string(),
                            value,
                            eases: field.is.eases(),
                        });
                    }
                    continue;
                }
                self.refuse_tag_keyable_attribute(block_file, comp_file, host_tag_span, &heading_id, &block_name, tag_name, attribute.name.span, name, field.is_some(), &keyable_names, &keyable_said);
            }
            if !keys.is_empty() {
                checked_frames.push(HostTagFrame { span: written_frame.span, at, curve, keys });
            }
        }
        self.meter.charge(checked_frames.len());
        checked_frames.sort_by(|a, b| a.at.total_cmp(&b.at)); // unmetered: charged above
        let joined_anim = Animation { heading: Some(heading_index), ..player_animation.clone() };
        // Refuse overlapping keys on the same host-tag attribute across two
        // blocks (except two states of an animator, which blend in turn).
        let overlap = self.components.get(component).and_then(|info| info.host_tags.get(host_index)).and_then(|tag| {
            let animated = |anim: &Animation| anim.state.is_some();
            for earlier in self.meter.each(&tag.joins) {
                // Entrance and exit animations never run together (matching check/headings.rs).
                if earlier.animation.exit != joined_anim.exit {
                    continue;
                }
                if animated(&earlier.animation) && animated(&joined_anim) {
                    continue;
                }
                for frame in self.meter.each(&earlier.frames) {
                    for key in self.meter.each(&frame.keys) {
                        if self.meter.each(&keyed_attrs).any(|prop| prop == &key.attribute) {
                            let first_block = self
                                .keyframes
                                .get(earlier.animation.keyframes)
                                .and_then(|k| k.checked.as_ref())
                                .map_or(String::new(), |b| b.name.text.clone());
                            return Some((key.attribute.clone(), first_block));
                        }
                    }
                }
            }
            None
        });
        if let Some((property, first_block)) = overlap {
            let quoted = format!("{}{heading_id}{}", words::QUOTE, words::QUOTE);
            let message = if first_block == block_name {
                format!("`{property}` of `{quoted}` is keyed twice because `{block_name}` is already played on this component")
            } else {
                format!("`{property}` of `{quoted}` is keyed twice: by the heading in `{first_block}` and by the heading in `{block_name}`")
            };
            self.meter.charge(message.len());
            self.refuse(comp_file, joined_anim.span, ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy());
            return;
        }
        if let Some(tag) = self.components.get_mut(component).and_then(|info| info.host_tags.get_mut(host_index)) {
            tag.joins.push(HostTagJoin {
                animation: joined_anim,
                from: heading_from,
                to: heading_to,
                frames: checked_frames,
            });
        }
    }

    /// Checks a `keyframes` heading that resolved to an engine tag (such as
    /// `text-motion` or `text-range`) attached to an element in `component`:
    /// verifies every keyed attribute is marked `keyable` with an engine
    /// `property="..."`, checks each key's numeric value, checks overlap
    /// against earlier animations on the same tag, and attaches the checked
    /// [`TagJoin`] to the tag.
    pub(super) fn check_engine_tag_heading(
        &mut self,
        component: usize,
        element_at: &[Step],
        tag_path: &[usize],
        declared: usize,
        player_animation: &Animation,
        heading_index: usize,
    ) {
        let Some((block_file, syntax, block_name, heading_span, heading_id)) = self
            .keyframes
            .get(player_animation.keyframes)
            .and_then(|info| {
                let block = info.checked.as_ref()?;
                let heading = block.headings.get(heading_index)?;
                Some((info.file, info.syntax, block.name.text.clone(), heading.span, heading.id.text.clone()))
            })
        else {
            return;
        };
        let Some(written_heading) = self.meter.each(&syntax.headings).find(|h| h.span == heading_span) else { return };
        let path = self.tag_path(declared);
        let Some((tag_name, fields)) = self.tags.get(declared).map(|info| (info.syntax.name.text.as_str(), info.fields.clone())) else {
            return;
        };
        let (comp_file, tag_span) = self.components.get(component).map_or((0, None), |info| {
            let span = tag_at(&info.view, element_at, tag_path).map(|t| t.tag.span);
            (info.file, span)
        });
        let keyable_names: Vec<&'a str> = fields.iter().filter(|f| f.keyable && f.property.is_some()).map(|f| f.name).collect(); // unmetered: fields declared by shipped library
        let keyable_said = listed(&keyable_names, "and", |n| format!("`{n}`"));
        let mut checked_frames: Vec<TagFrame> = Vec::new();
        let mut keyed_attrs: Vec<String> = Vec::new();
        for written_frame in self.meter.each(&written_heading.frames) {
            let at = match written_frame.at {
                syn::FrameAt::Time(ms) => ms,
                syn::FrameAt::Percent(pct) => pct,
            };
            let mut curve = None;
            let mut keys: Vec<TagKey> = Vec::new();
            for attribute in self.meter.each(&written_frame.attributes) {
                let name = attribute.name.text.as_str();
                if name == words::CUE {
                    continue;
                }
                if name == words::TIMING_FUNCTION {
                    curve = self.curve_value(block_file, &attribute.value);
                    continue;
                }
                let field = fields.iter().find(|f| f.name == name); // unmetered: fields declared by shipped library
                if let Some((field, property)) = field.filter(|f| f.keyable).and_then(|f| f.property.map(|p| (f, p))) {
                    let own = own_kind(path, tag_name, field.name);
                    match (&field.is, number_of(&attribute.value)) {
                        (TagType::Number, Some(number)) => {
                            if !self.meter.each(&keyed_attrs).any(|existing| existing == name) {
                                keyed_attrs.push(name.to_string());
                            }
                            keys.push(TagKey {
                                span: attribute.span,
                                attribute: name.to_string(),
                                property: property.to_string(),
                                value: number,
                            });
                        }
                        _ => {
                            self.tag_value(block_file, &attribute.value, field.name, "a number written out", &format!("{name}=0.5"), own);
                        }
                    }
                    continue;
                }
                self.refuse_tag_keyable_attribute(block_file, comp_file, tag_span, &heading_id, &block_name, tag_name, attribute.name.span, name, field.is_some(), &keyable_names, &keyable_said);
            }
            if !keys.is_empty() {
                checked_frames.push(TagFrame { span: written_frame.span, at, curve, keys });
            }
        }
        self.meter.charge(checked_frames.len());
        checked_frames.sort_by(|a, b| a.at.total_cmp(&b.at)); // unmetered: charged above
        let joined_anim = Animation { heading: Some(heading_index), ..player_animation.clone() };
        let overlap = self.components.get(component).and_then(|info| tag_at(&info.view, element_at, tag_path)).and_then(|tag| {
            let animated = |anim: &Animation| anim.state.is_some();
            for earlier in self.meter.each(&tag.joins) {
                // Entrance and exit animations never run together (matching check/headings.rs).
                if earlier.animation.exit != joined_anim.exit {
                    continue;
                }
                if animated(&earlier.animation) && animated(&joined_anim) {
                    continue;
                }
                for frame in self.meter.each(&earlier.frames) {
                    for key in self.meter.each(&frame.keys) {
                        if self.meter.each(&keyed_attrs).any(|prop| prop == &key.attribute) {
                            let first_block = self
                                .keyframes
                                .get(earlier.animation.keyframes)
                                .and_then(|k| k.checked.as_ref())
                                .map_or(String::new(), |b| b.name.text.clone());
                            return Some((key.attribute.clone(), first_block));
                        }
                    }
                }
            }
            None
        });
        if let Some((property, first_block)) = overlap {
            let quoted = format!("{}{heading_id}{}", words::QUOTE, words::QUOTE);
            let message = if first_block == block_name {
                format!("`{property}` of `{quoted}` is keyed twice because `{block_name}` is already played on this component")
            } else {
                format!("`{property}` of `{quoted}` is keyed twice: by the heading in `{first_block}` and by the heading in `{block_name}`")
            };
            self.meter.charge(message.len());
            self.refuse(comp_file, joined_anim.span, ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy());
            return;
        }
        if let Some(tag) = self.components.get_mut(component).and_then(|info| tag_at_mut(&mut info.view, element_at, tag_path)) {
            tag.joins.push(TagJoin {
                animation: joined_anim,
                frames: checked_frames,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn refuse_tag_keyable_attribute(
        &mut self,
        block_file: usize,
        comp_file: usize,
        tag_span: Option<Span>,
        heading_id: &str,
        block_name: &str,
        tag_name: &str,
        attr_span: Span,
        name: &str,
        known_field: bool,
        keyable_names: &[&'a str],
        keyable_said: &str,
    ) {
        let also: Vec<Seen> = tag_span
            .map(|at| vec![Seen { file: comp_file, at, note: format!("`\"{heading_id}\"` is {} here", a(tag_name)) }])
            .unwrap_or_default();
        let (message, fix) = if keyable_names.is_empty() {
            let message = if known_field {
                format!("`{name}` on `{tag_name}` is not keyable: `{tag_name}` has no attributes a key can move")
            } else {
                format!("`{tag_name}` has no attribute `{name}`, and no attributes a key can move")
            };
            let fix = Remedy::written(
                Written::KeyframesTagNoKeyable,
                format!("Remove this key from `{block_name}`: `{tag_name}` has no keyable attributes."),
            );
            (message, fix)
        } else {
            let tail = match self.pick(name, |visit| {
                for known in self.meter.each(keyable_names.iter().copied()) {
                    visit(known, What::Word("a keyable attribute"));
                }
            }) {
                Pick::One(near, _) => format!("; `{near}` is spelled near it"),
                Pick::Nothing | Pick::Many(..) => String::new(),
            };
            let message = if known_field {
                format!("`{name}` on `{tag_name}` is not keyable{tail}; a key can move {keyable_said}")
            } else {
                format!("`{tag_name}` has no keyable attribute `{name}`{tail}; a key can move {keyable_said}")
            };
            let fix = Remedy::written(
                Written::KeyframesTagAttribute,
                format!("Key one of `{tag_name}`'s keyable attributes ({keyable_said}), and set any other setting on the tag itself."),
            );
            (message, fix)
        };
        self.meter.charge(message.len());
        self.raise(Raised { also, ..Raised::new(block_file, attr_span, ids::KEYFRAMES_TAG_ATTRIBUTE, message, fix) });
    }

    /// Refuses a `take=` attribute whose bare name matches no `take` declared
    /// anywhere in the Experience's non-test files (`take.unknown`), listing
    /// the takes that exist and offering an edit when one is spelled near it.
    fn unknown_take(&mut self, file: usize, at: Span, name: &str) {
        let list: Vec<&str> = self.declared_take_list.clone();
        let pick = self.pick(name, |visit| {
            for take in self.meter.each(list.iter().copied()) {
                visit(take, What::Word("a take"));
            }
        });
        let (message, fix_text, write) = if list.is_empty() {
            let message = format!("no `{}` in this Experience is named `{name}`", words::TAKE);
            let fix_text = format!("Declare `{} {name}` at the top of a `.pr` file, or name an existing take.", words::TAKE);
            (message, fix_text, None)
        } else {
            let existing = listed(&list, "and", |one| format!("`{one}`"));
            let (tail, write, fix_text) = match pick {
                Pick::One(near, _) => (
                    format!("; `{near}` is spelled near it"),
                    Some(Edit { at, text: near.to_string() }),
                    format!("Write `{near}`, or declare `{} {name}` at the top of a `.pr` file.", words::TAKE),
                ),
                Pick::Many(one, two, 2) => (
                    format!("; `{one}` and `{two}` are each spelled near it"),
                    None,
                    format!("Name one of the takes declared here ({existing}), or declare `{} {name}`.", words::TAKE),
                ),
                Pick::Many(one, two, count) => (
                    format!("; `{one}`, `{two}` and {} more are each spelled near it", count.saturating_sub(2)),
                    None,
                    format!("Name one of the takes declared here ({existing}), or declare `{} {name}`.", words::TAKE),
                ),
                Pick::Nothing => (
                    String::new(),
                    None,
                    format!("Name one of the takes declared here ({existing}), or declare `{} {name}`.", words::TAKE),
                ),
            };
            let message = format!("no `{}` in this Experience is named `{name}`; takes declared here are {existing}{tail}", words::TAKE);
            (message, fix_text, write)
        };
        let fix = Remedy::written(Written::TakeUnknown, fix_text);
        self.raise(Raised { write, ..Raised::new(file, at, ids::TAKE_UNKNOWN, message, fix) });
    }

    /// A tag's attributes and the tags beneath it, read into what it
    /// makes: `None` when any is refused. With it, the attribute of type
    /// `id` it is given and what that names.
    fn tag_read(&mut self, component: usize, file: usize, declared: usize, element: &'a syn::Element, named: &mut Named<'a>) -> Option<(TagDecl, Option<(&'a str, &'a syn::Expr)>)> {
        let before = self.refusals.len();
        let path = self.tag_path(declared);
        let info = self.tags.get(declared)?;
        let TagKind::Engine(engine) = info.kind else { return None };
        let canonical_tag = info.syntax.name.text.as_str();
        let fields = info.fields.clone();
        let tag = element.tag.text.as_str();
        let takes: Vec<&'a str> = std::iter::once(words::ID).chain(fields.iter().map(|field| field.name)).collect(); // unmetered: the attributes its library declares
        let takes_said = listed(&takes, "and", |name| format!("`{name}`"));
        let attribute_fix = || tag_attribute_remedy(tag, &takes_said, false);
        let mut id = None;
        let mut settings = Vec::new();
        let mut target = None;
        let mut given: Vec<&str> = Vec::new();
        let mut meant: Vec<&str> = Vec::new();
        // What it is given that is no attribute.
        if let Some(content) = &element.content {
            let message = format!("`{tag}` takes no words after its tag: it draws nothing of its own");
            self.refuse(file, content.span, ids::TAG_ATTRIBUTE, message, attribute_fix());
        }
        if let Some(first) = element.arguments.as_ref().and_then(|arguments| arguments.first()) {
            let message = format!("`{tag}` is a tag, and takes its attributes written `name=value`");
            self.refuse(file, first.span, ids::TAG_ATTRIBUTE, message, attribute_fix());
        }
        for part in self.meter.each(&element.parts) {
            let mark = if part.doubled { words::PART_MARK } else { words::COLON };
            let message = format!("`{tag}` takes no `{mark}` part: it draws nothing of its own");
            self.refuse(file, part.name.span, ids::TAG_ATTRIBUTE, message, attribute_fix());
        }
        for attribute in self.meter.each(&element.attributes) {
            let name = attribute.name.text.as_str();
            if self.meter.each(given.iter()).any(|known| *known == name) {
                let message = format!("`{name}` is given twice on this element");
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            given.push(name);
            if name == words::ID {
                id = self.element_id(file, &attribute.value, named);
                continue;
            }
            let Some(field) = fields.iter().find(|field| field.name == name) else { // unmetered: the attributes its library declares
                // The one attribute it takes spelled near it, as every
                // lookup is judged ([`Self::pick`]).
                let near = match self.pick(name, |visit| {
                    for known in self.meter.each(takes.iter().copied()) {
                        visit(known, What::Word("an attribute"));
                    }
                }) {
                    Pick::One(near, _) => Some(near),
                    Pick::Nothing | Pick::Many(..) => None,
                };
                // The attribute meant is refused here, misspelled, and
                // not again as missing.
                meant.extend(near); // unmetered: one word at most
                let tail = near.map(|near| format!("; `{near}` is spelled near it")).unwrap_or_default();
                let message = format!("`{tag}` takes no attribute `{name}`{tail}");
                self.refuse(file, attribute.name.span, ids::TAG_ATTRIBUTE, message, attribute_fix());
                continue;
            };
            let own = own_kind(path, canonical_tag, name);
            let value = &attribute.value;
            match &field.is {
                TagType::Number => {
                    match number_of(value) {
                        Some(number) => {
                            if let Some(property) = field.property {
                                settings.push((property.to_string(), TagValue::Number(number)));
                            }
                        }
                        None => self.tag_value(file, value, name, "a number written out", &format!("{name}=0.5"), own),
                    }
                }
                TagType::Text => {
                    if !matches!(value.kind, syn::ExprKind::Text(_)) {
                        self.tag_value(file, value, name, "quoted text", &format!("{name}=\"…\""), own);
                    }
                }
                TagType::Boolean => {
                    if !matches!(value.kind, syn::ExprKind::Boolean(_)) {
                        self.tag_value(file, value, name, "`true` or `false`", &format!("{name}=true"), own);
                    }
                }
                TagType::Choice(choices) => {
                    let chosen = match &value.kind {
                        syn::ExprKind::Text(word) => choices.iter().find(|choice| **choice == word.as_str()).and_then(|word| choice_value(path, canonical_tag, name, choices, word)), // unmetered: the words of a choice its library declares
                        _ => None,
                    };
                    match chosen {
                        Some(chosen) => {
                            if let Some(property) = field.property {
                                settings.push((property.to_string(), TagValue::Choice(chosen)));
                            }
                        }
                        None => self.tag_choice(file, value, name, choices, own),
                    }
                }
                TagType::Id => target = Some((field.name, value)),
                TagType::ElementId | TagType::File | TagType::Time | TagType::Take => {
                    self.tag_value(file, value, name, "a written value", &field_example(name, &field.is), own);
                }
            }
        }
        for field in self.meter.each(fields.iter().filter(|field| !field.optional)) {
            if self.meter.each(given.iter().chain(&meant)).any(|known| *known == field.name) {
                continue;
            }
            let name = field.name;
            let example = field_example(name, &field.is);
            let message = format!("`{tag}` is given no `{name}`, which it takes");
            let fix = tag_missing_remedy(name, &example);
            self.refuse(file, element.tag.span, ids::TAG_MISSING, message, fix);
        }
        // The tags beneath it: each a tag whose `inside=` names it.
        let mut children = Vec::new();
        let holds: Vec<&'a str> = self.tags.iter().filter(|other| other.inside.contains(&canonical_tag)).map(|other| other.syntax.name.text.as_str()).collect(); // unmetered: the tags the shipped libraries declare
        for node in self.meter.each(&element.children) {
            let (at, word) = super::view::node_word(node);
            let child = match node {
                syn::Node::Element(child) => self.library_tag_of(component, child).filter(|child| self.tags.get(*child).is_some_and(|info| info.inside.contains(&canonical_tag))).map(|declared| (declared, child)),
                _ => None,
            };
            let Some((child_declared, child)) = child else {
                // A tag this one holds, in reach of nothing: the `use`
                // line it lacks. Any other line is refused as standing
                // here, and no `use` line is offered for it.
                if let syn::Node::Element(unknown) = node {
                    let cx = self.cx(Site::Component(component));
                    let name = unknown.tag.text.as_str();
                    let held = self.meter.each(&holds).any(|holds| *holds == name);
                    if held && matches!(self.find(&cx, name, Space::Value), Found::Nothing) && self.lacked(&cx, name, near::Reads::Name(near::Takes::Element), unknown.tag.span) {
                        continue;
                    }
                }
                let holds_said = if holds.is_empty() { "holds nothing".to_string() } else { format!("holds only {}", listed(&holds, "and", |name| format!("`{name}`s"))) };
                let message = format!("`{tag}` {holds_said}, and this is {}", a(word));
                let fix = tag_inside_holds_remedy(word, tag);
                self.refuse(file, at, ids::TAG_INSIDE, message, fix);
                continue;
            };
            if let Some((child, _)) = self.tag_read(component, file, child_declared, child, named) {
                children.push(child);
            }
        }
        if self.refusals.len() > before {
            return None;
        }
        self.meter.charge(engine.len());
        Some((TagDecl { span: element.span, tag: syn::Name { text: canonical_tag.to_owned(), span: element.tag.span }, id, engine: engine.to_string(), declared, settings, joins: Vec::new(), children }, target))
    }

    /// A tag's setting that is not written out as its type says
    /// (`tag.value`), or as its library's own rule says.
    fn tag_value(&mut self, file: usize, value: &syn::Expr, name: &str, takes: &str, example: &str, own: Option<Kind>) {
        let got = match value.kind {
            syn::ExprKind::Text(_) => "quoted text",
            syn::ExprKind::Number(_) | syn::ExprKind::Negative(_) => "a number",
            syn::ExprKind::Boolean(_) => "a boolean",
            syn::ExprKind::Duration { .. } | syn::ExprKind::Time { .. } => "a length of time",
            syn::ExprKind::None => "`none`",
            _ => "worked out as the view runs",
        };
        let message = format!("`{name}=` takes {takes}, as `{example}`, and this is {got}");
        let kind = own.unwrap_or(ids::TAG_VALUE);
        self.refuse(file, value.span, kind, message, kind.remedy());
    }

    /// A setting of a few quoted words given none of them: refused as its
    /// library's own rule says, or `tag.value`, with the word spelled near
    /// what is written.
    fn tag_choice(&mut self, file: usize, value: &syn::Expr, name: &str, choices: &[&'a str], own: Option<Kind>) {
        let quoted = |word: &str| format!("`\"{word}\"`");
        let takes = listed(choices, "or", quoted);
        let message = match &value.kind {
            syn::ExprKind::Text(word) => {
                // The one word spelled near it, as every lookup is judged
                // ([`Self::pick`]).
                let pick = self.pick(word, |visit| {
                    for choice in self.meter.each(choices.iter().copied()) {
                        visit(choice, What::Word("a word it takes"));
                    }
                });
                let tail = match pick {
                    Pick::One(near, _) => format!("; {} is spelled near it", quoted(near)),
                    Pick::Nothing | Pick::Many(..) => String::new(),
                };
                format!("`{name}=` takes {takes}, and this is {}{tail}", quoted(word))
            }
            _ => format!("`{name}=` takes {takes}, written in quotes"),
        };
        let kind = own.unwrap_or(ids::TAG_VALUE);
        self.refuse(file, value.span, kind, message, kind.remedy());
    }

    /// Each tag of `component`'s view that names an element by its `id`,
    /// once the whole view is checked: it goes with the element it names
    /// ([`out::ElementDecl::tags`]), which is an element of the view of a
    /// tag its library says it may name. Else it is refused where the
    /// `id` is written, as its library says (`text-motion.target`).
    pub(super) fn place_tags(&mut self, component: usize, view: &mut [ViewNode]) {
        let (mine, others): (Vec<Placed<'a>>, Vec<Placed<'a>>) = std::mem::take(&mut self.placed_tags).into_iter().partition(|placed| placed.component == component); // unmetered: each tag of the view once, charged as it was read
        self.placed_tags = others;
        let file = self.site_file(Site::Component(component));
        let shown = self.components.get(component).map_or(String::new(), |info| info.syntax.name.text.clone());
        let view_syntax = self.components.get(component).and_then(|info| info.view_syntax);
        for Placed { component: _, declared, field, named, tag } in self.meter.each(mine) {
            let path = self.tag_path(declared);
            let name = tag.tag.text.as_str();
            let kind = own_kind(path, name, field).unwrap_or(ids::TAG_VALUE);
            let takes = target_tags(path, name, field);
            let takes_said = listed(takes, "or", a);
            let syn::ExprKind::Text(id) = &named.kind else {
                let message = format!("`{field}=` names {takes_said} by its `{}` in quotes, as `{field}=\"title\"`", words::ID);
                self.refuse(file, named.span, kind, message, kind.remedy());
                continue;
            };
            if let Some(bare) = id.strip_prefix('#') {
                let message = format!("`#{bare}` is a selector: name the element by its `{}` alone, `\"{bare}\"`", words::ID);
                self.refuse(file, named.span, kind, message, kind.remedy());
                continue;
            }
            match found_mut(self.meter, view, id) {
                Some(element) if takes.contains(&element.tag.text.as_str()) && element.content.is_none() => {
                    let message = format!("`{field}=` names `\"{id}\"`, {} with no words, and {} moves the words of {takes_said}", a(&element.tag.text), a(name));
                    self.refuse(file, named.span, kind, message, kind.remedy());
                }
                Some(element) if takes.contains(&element.tag.text.as_str()) => element.tags.push(tag),
                Some(element) => {
                    let message = format!("`{field}=` names `\"{id}\"`, which is {}, and {} moves the words of {takes_said}", a(&element.tag.text), a(name));
                    self.refuse(file, named.span, kind, message, kind.remedy());
                }
                None => {
                    // The `id`s of the view spelled near it, as every
                    // lookup is judged ([`Self::pick`]).
                    let pick = self.pick(id, |visit| {
                        if let Some(nodes) = view_syntax {
                            self.ids_in(nodes, visit);
                        }
                    });
                    let tail = match pick {
                        Pick::Nothing => String::new(),
                        Pick::One(near, _) => format!("; `{near}` is spelled near it"),
                        Pick::Many(one, two, 2) => format!("; `{one}` and `{two}` are each spelled near it"),
                        Pick::Many(one, two, count) => format!("; `{one}`, `{two}` and {} more are each spelled near it", count.saturating_sub(2)),
                    };
                    let message = format!("no element of `{shown}`'s view has `{}=\"{id}\"`, which `{field}=` names{tail}", words::ID);
                    self.refuse(file, named.span, kind, message, kind.remedy());
                }
            }
        }
        // Attach `shader-effect` tags written with `target="id"`.
        let (fx_mine, fx_others): (Vec<PlacedShaderEffect<'a>>, Vec<PlacedShaderEffect<'a>>) =
            std::mem::take(&mut self.placed_shader_effects).into_iter().partition(|placed| placed.component == component); // unmetered: each tag of the view once
        self.placed_shader_effects = fx_others;
        for PlacedShaderEffect { component: _, named, effect } in self.meter.each(fx_mine) {
            let syn::ExprKind::Text(id) = &named.kind else {
                let message = format!("`{}=` names an element by its `{}` in quotes, as `{}=\"card\"`", words::SHADER_TARGET, words::ID, words::SHADER_TARGET);
                self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                continue;
            };
            if let Some(element) = found_mut(self.meter, view, id) {
                if !element.shader_effects.is_empty() {
                    let message = format!("`\"{id}\"` already has a `{}`", library::SHADER_EFFECT);
                    self.refuse(file, effect.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                } else {
                    element.shader_effects.push(effect);
                }
            } else {
                let message = format!("no element of `{shown}`'s view has `{}=\"{id}\"`, which `{}=` names", words::ID, words::SHADER_TARGET);
                self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
            }
        }
        // Attach `shader-paint` tags written with `target="id"`.
        let (pt_mine, pt_others): (Vec<PlacedShaderPaint<'a>>, Vec<PlacedShaderPaint<'a>>) =
            std::mem::take(&mut self.placed_shader_paints).into_iter().partition(|placed| placed.component == component); // unmetered: each tag of the view once
        self.placed_shader_paints = pt_others;
        for PlacedShaderPaint { component: _, named, paint } in self.meter.each(pt_mine) {
            let syn::ExprKind::Text(id) = &named.kind else {
                let message = format!("`{}=` names an element by its `{}` in quotes, as `{}=\"badge\"`", words::SHADER_TARGET, words::ID, words::SHADER_TARGET);
                self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                continue;
            };
            if let Some(element) = found_mut(self.meter, view, id) {
                if element.run {
                    let message = format!(
                        "`{}` cannot target a `{}` run `\"{id}\"`; target the enclosing `{}` paragraph or a standalone `{}` element",
                        library::SHADER_PAINT,
                        words::TEXT,
                        words::TEXT,
                        words::TEXT,
                    );
                    self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                } else if element.shader_paint.is_some() {
                    let message = format!("`\"{id}\"` already has a `{}`", library::SHADER_PAINT);
                    self.refuse(file, paint.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                } else {
                    element.shader_paint = Some(paint);
                }
            } else {
                let message = format!("no element of `{shown}`'s view has `{}=\"{id}\"`, which `{}=` names", words::ID, words::SHADER_TARGET);
                self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
            }
        }
        // Check attributes of type `id` on host tags in this component's view.
        let (host_mine, host_others): (Vec<PlacedHostId<'a>>, Vec<PlacedHostId<'a>>) =
            std::mem::take(&mut self.placed_host_ids).into_iter().partition(|placed| placed.component == component); // unmetered: each host tag `id` attribute once
        self.placed_host_ids = host_others;
        for PlacedHostId { component: _, declared, field, tag_name, named } in self.meter.each(host_mine) {
            let syn::ExprKind::Text(id) = &named.kind else { continue };
            let path = self.tag_path(declared);
            let takes = target_tags(path, tag_name, field);
            let takes_said = listed(takes, "or", a);
            let host_found = self
                .components
                .get(component)
                .and_then(|info| self.meter.each(&info.host_tags).find(|one| one.id.as_ref().is_some_and(|own| own.text == *id)).map(|one| one.tag.text.clone()));
            if let Some(found_tag) = host_found {
                if takes.is_empty() || takes.contains(&found_tag.as_str()) {
                    continue;
                }
                let message = format!("`{field}=` names `\"{id}\"`, which is {}, and `{tag_name}` targets {takes_said}", a(&found_tag));
                self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                continue;
            }
            if let Some(element) = found_mut(self.meter, view, id) {
                if takes.is_empty() || takes.contains(&element.tag.text.as_str()) {
                    continue;
                }
                let message = format!("`{field}=` names `\"{id}\"`, which is {}, and `{tag_name}` targets {takes_said}", a(&element.tag.text));
                self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                continue;
            }
            let pick = self.pick(id, |visit| {
                if let Some(nodes) = view_syntax {
                    self.ids_in(nodes, visit);
                }
            });
            let tail = match pick {
                Pick::Nothing => String::new(),
                Pick::One(near, _) => format!("; `{near}` is spelled near it"),
                Pick::Many(one, two, 2) => format!("; `{one}` and `{two}` are each spelled near it"),
                Pick::Many(one, two, count) => format!("; `{one}`, `{two}` and {} more are each spelled near it", count.saturating_sub(2)),
            };
            let target_noun = if takes.is_empty() { "element".to_string() } else { takes.join(" or ") }; // unmetered: the tags its library declares
            let message = format!("no `{target_noun}` of `{shown}`'s view has `{}=\"{id}\"`, which `{field}=` names{tail}", words::ID);
            self.refuse(file, named.span, ids::ID_UNKNOWN, message, ids::ID_UNKNOWN.remedy());
        }
    }

    /// Checks every host-tag attribute of type `element-id` against the
    /// Experience's presented views, once `stack_view()` has populated the
    /// root's route components: uses the same lookup a `take`'s `tap` uses.
    pub(super) fn check_host_element_ids(&mut self) {
        let pending = std::mem::take(&mut self.pending_host_targets);
        if pending.is_empty() {
            return;
        }
        let mut presented = self.presented(self.root);
        if presented.is_empty() && self.table.is_none() {
            presented.push(self.root);
        }
        for PendingElementId { file, field, named } in self.meter.each(pending) {
            let syn::ExprKind::Text(id) = &named.kind else { continue };
            let mut found_element = false;
            let mut left_out = false;
            let mut wrong_tag: Option<String> = None;
            let mut is_row = false;
            for component in self.meter.each(presented.iter().copied()) {
                let Some(info) = self.components.get(component) else { continue };
                match info.ids.get(id.as_str()) {
                    None => continue,
                    Some(IdPlace::Element { .. } | IdPlace::Part { .. } | IdPlace::Run) => {
                        found_element = true;
                        break;
                    }
                    Some(IdPlace::Use(used)) => {
                        let used = *used;
                        if let Some(root_view) = self.components.get(used).map(|c| c.view.as_slice()) {
                            let lead = match root_view.first() {
                                Some(ViewNode::Element(_)) => Some(Leads::NoElement), // Element at top of used component
                                Some(ViewNode::Use(u)) => Some(crate::checked::leads(
                                    self.meter,
                                    |at| self.components.get(at).map(|c| c.view.as_slice()),
                                    u,
                                )),
                                _ => None,
                            };
                            if matches!(root_view.first(), Some(ViewNode::Element(_))) || matches!(lead, Some(Leads::Element(..))) {
                                found_element = true;
                                break;
                            }
                        }
                        left_out = true;
                    }
                    Some(IdPlace::Tag { tag, .. } | IdPlace::HostTag { tag, .. }) => {
                        wrong_tag.get_or_insert_with(|| tag.clone());
                    }
                    Some(IdPlace::Row(_) | IdPlace::RowElement { .. }) => {
                        is_row = true;
                    }
                    Some(IdPlace::Refused) => {
                        left_out = true;
                    }
                }
            }
            if found_element {
                continue;
            }
            if let Some(tag) = wrong_tag {
                let message = format!("`{field}=` names `\"{id}\"`, which is {}, and `{field}=` names an element", a(&tag));
                self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                continue;
            }
            if is_row {
                let message = format!("`{field}=` names `\"{id}\"`, which is every row of a `{}`, and `{field}=` names one element", words::FOR);
                self.refuse(file, named.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                continue;
            }
            if left_out || (self.read_refused && self.may_hold_id()) {
                continue;
            }
            let pick = self.pick(id, |visit| {
                for component in self.meter.each(presented.iter().copied()) {
                    if let Some(nodes) = self.components.get(component).and_then(|info| info.view_syntax) {
                        self.ids_in(nodes, visit);
                    }
                }
            });
            let tail = match pick {
                Pick::Nothing => String::new(),
                Pick::One(near, _) => format!("; `{near}` is spelled near it"),
                Pick::Many(one, two, 2) => format!("; `{one}` and `{two}` are each spelled near it"),
                Pick::Many(one, two, count) => format!("; `{one}`, `{two}` and {} more are each spelled near it", count.saturating_sub(2)),
            };
            let message = format!("no element of the Experience has `{}=\"{id}\"`, which `{field}=` names{tail}", words::ID);
            self.refuse(file, named.span, ids::ID_UNKNOWN, message, ids::ID_UNKNOWN.remedy());
        }
    }
}

fn tag_attribute_remedy(tag: &str, takes_said: &str, boxed: bool) -> Remedy {
    let text = if boxed {
        format!("Use one of `{tag}`'s attributes ({takes_said}) or a placement attribute such as `width`, `height`, `top` or `left`.")
    } else {
        format!("Use one of the attributes `{tag}` takes: {takes_said}.")
    };
    Remedy::written(Written::TagAttribute, text)
}

fn tag_missing_remedy(name: &str, example: &str) -> Remedy {
    Remedy::written(Written::TagMissing, format!("Give it `{name}=`, as `{example}`."))
}

fn tag_inside_holds_remedy(word: &str, tag: &str) -> Remedy {
    Remedy::written(Written::TagInsideHolds, format!("Move this `{word}` out of the `{tag}`."))
}

/// Whether `path` names a file whose extension is one of
/// [`library::RECORDING_AUDIO_EXTENSIONS`] (case-insensitive, with a non-empty
/// file stem).
fn is_recording_audio_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    !stem.is_empty() && library::RECORDING_AUDIO_EXTENSIONS.iter().any(|known| ext.eq_ignore_ascii_case(known)) // unmetered: fixed list of four audio extensions
}

/// Written number literal (positive or negated) from an expression.
fn number_of(value: &syn::Expr) -> Option<f64> {
    match &value.kind {
        syn::ExprKind::Number(number) => Some(*number),
        syn::ExprKind::Negative(inner) => match inner.kind {
            syn::ExprKind::Number(number) => Some(-number),
            _ => None,
        },
        _ => None,
    }
}

/// Written time literal (`ms` or `s`, whole or decimal) in milliseconds.
fn time_ms_of(value: &syn::Expr) -> Option<f64> {
    match &value.kind {
        syn::ExprKind::Duration { count, unit: syn::Unit::Milliseconds } => Some(f64::from(*count)),
        syn::ExprKind::Duration { count, unit: syn::Unit::Seconds } => Some(f64::from(*count) * 1000.0),
        syn::ExprKind::Time { value, unit: syn::Unit::Milliseconds } => Some(*value),
        syn::ExprKind::Time { value, unit: syn::Unit::Seconds } => Some(*value * 1000.0),
        _ => None,
    }
}

/// Example `name=value` shown when a required attribute is missing.
fn field_example(name: &str, is: &TagType<'_>) -> String {
    match is {
        TagType::Number => format!("{name}=0"),
        TagType::Text => format!("{name}=\"…\""),
        TagType::Boolean => format!("{name}=true"),
        TagType::Choice(choices) => format!("{name}=\"{}\"", choices.first().copied().unwrap_or_default()),
        TagType::Id => format!("{name}=\"title\""),
        TagType::ElementId => format!("{name}=\"title\""),
        TagType::File => format!("{name}=\"assets/audio.wav\""),
        TagType::Time => format!("{name}=3.2s"),
        TagType::Take => format!("{name}=departure"),
    }
}

/// The tag at `tag_path` beneath the element at `element_at` in `view`.
fn tag_at<'v>(view: &'v [ViewNode], element_at: &[Step], tag_path: &[usize]) -> Option<&'v TagDecl> {
    let element = super::headings::element_at(view, element_at)?;
    let (first, rest) = tag_path.split_first()?;
    let mut tag = element.tags.get(*first)?;
    for idx in rest { // unmetered: bounded by tag nesting depth
        tag = tag.children.get(*idx)?;
    }
    Some(tag)
}

/// Mutable [`tag_at`].
fn tag_at_mut<'v>(view: &'v mut [ViewNode], element_at: &[Step], tag_path: &[usize]) -> Option<&'v mut TagDecl> {
    let element = super::headings::element_at_mut(view, element_at)?;
    let (first, rest) = tag_path.split_first()?;
    let mut tag = element.tags.get_mut(*first)?;
    for idx in rest { // unmetered: bounded by tag nesting depth
        tag = tag.children.get_mut(*idx)?;
    }
    Some(tag)
}

/// The element of `nodes`, at any depth, whose `id` is `id`, each node
/// walked one unit of `meter`.
fn found_mut<'v>(meter: &Meter, nodes: &'v mut [ViewNode], id: &str) -> Option<&'v mut out::ElementDecl> {
    for node in meter.each(nodes) {
        let found = match node {
            ViewNode::Element(element) => {
                if element.id.as_ref().is_some_and(|own| own.text == id) {
                    return Some(element);
                }
                found_mut(meter, &mut element.children, id)
            }
            ViewNode::If { then, otherwise, .. } => found_mut(meter, std::slice::from_mut(&mut **then), id).or_else(|| otherwise.as_mut().and_then(|otherwise| found_mut(meter, std::slice::from_mut(&mut **otherwise), id))),
            ViewNode::Match { cases, .. } => meter.each(cases.iter_mut()).find_map(|case| found_mut(meter, std::slice::from_mut(&mut *case.shows), id)),
            ViewNode::Use(used) => found_mut(meter, &mut used.children, id),
            ViewNode::For(row) => {
                if row.inline {
                    found_mut(meter, &mut row.body, id)
                } else {
                    found_mut(meter, &mut row.row.children, id)
                }
            }
            ViewNode::Children { .. } => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Whether `shown` contains an environment-dependent length (`rem`,
/// `env(safe-area-inset-*)`, or `calc(...)` reading one), directly or as a
/// side of a shorthand.
fn has_env_length(meter: &Meter, shown: &out::Shown) -> bool {
    meter.charge(1);
    match shown {
        out::Shown::Length(_) => true,
        out::Shown::Apart(parts) => meter.each(parts).any(|part| has_env_length(meter, part)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::library;
    use crate::read::read;
    use crate::syntax as syn;

    /// Each tag a shipped library declares is read whole: an engine kind,
    /// the tags it stands beneath declared in the same library, and each
    /// field of a type a tag takes, its rules only `property=` in quotes;
    /// and `nux/text`'s names the compiler reads are its own.
    #[test]
    fn each_shipped_tag_reads_whole() {
        let mut failures = Vec::new();
        for (path, text) in library::LIBRARIES {
            let parsed = read(text);
            let tags: Vec<&syn::Tag> = parsed.file.declarations.iter().filter_map(|declaration| match declaration {
                syn::Declaration::Tag(tag) => Some(tag),
                _ => None,
            }).collect();
            for tag in &tags {
                let name = &tag.name.text;
                let engine = tag.attributes.iter().any(|attribute| attribute.name.text == crate::words::ENGINE && matches!(attribute.value.kind, syn::ExprKind::Text(_)));
                let host = tag.attributes.iter().any(|attribute| attribute.name.text == crate::words::TAG_HOST && matches!(attribute.value.kind, syn::ExprKind::Text(_)));
                if engine == host {
                    failures.push(format!("{path} {name}: must declare exactly one of `engine=` or `host=` in quotes"));
                }
                for attribute in &tag.attributes {
                    if attribute.name.text == crate::words::INSIDE
                        && let syn::ExprKind::Text(inside) = &attribute.value.kind
                    {
                        for holder in inside.split_whitespace() {
                            if !tags.iter().any(|other| other.name.text == holder) {
                                failures.push(format!("{path} {name}: `inside=` names `{holder}`, which the library does not declare"));
                            }
                        }
                    } else if attribute.name.text == crate::words::LAYOUT
                        && let syn::ExprKind::Text(layout) = &attribute.value.kind
                        && host
                        && layout == "box"
                    {
                    } else if attribute.name.text != crate::words::ENGINE && attribute.name.text != crate::words::TAG_HOST {
                        failures.push(format!("{path} {name}: `{}=` on its line", attribute.name.text));
                    }
                }
                for field in &tag.fields {
                    let is = match &field.is.kind {
                        syn::TypeKind::Optional(inner) => &inner.kind,
                        other => other,
                    };
                    let known = match is {
                        syn::TypeKind::Named(named) => [
                            "number",
                            "string",
                            "boolean",
                            crate::words::ID_TYPE,
                            crate::words::ELEMENT_ID_TYPE,
                            crate::words::FILE_TYPE,
                            crate::words::TIME_TYPE,
                            crate::words::TAKE_TYPE,
                        ]
                        .contains(&named.as_str()),
                        syn::TypeKind::Enum(_) => true,
                        _ => false,
                    };
                    if !known {
                        failures.push(format!("{path} {name}: `{}` is of a type no tag takes", field.name.text));
                    }
                    for rule in &field.rules {
                        if host {
                            if !(rule.name.text == crate::words::KEYABLE && rule.value.is_none()) {
                                failures.push(format!("{path} {name}: host tag field `{}` has `{}` rule", field.name.text, rule.name.text));
                            }
                        } else if rule.name.text == crate::words::KEYABLE && rule.value.is_none() {
                            // Allowed on engine tag fields too (e.g. `nux/text`).
                        } else if rule.name.text != crate::words::PROPERTY || !matches!(rule.value.as_ref().map(|value| &value.kind), Some(syn::ExprKind::Text(_))) {
                            failures.push(format!("{path} {name}: `{}` has `{}` after its type", field.name.text, rule.name.text));
                        }
                    }
                }
            }
            if *path == library::RECORDING {
                for expected in [library::RECORDING_DEVICE, library::RECORDING_CAMERA, library::RECORDING_AUDIO, library::RECORDING_EXPORT] {
                    if !tags.iter().any(|one| one.name.text == expected) {
                        failures.push(format!("nux/recording declares no `{expected}`"));
                    }
                }
                let target_device = tags
                    .iter()
                    .find(|one| one.name.text == library::RECORDING_CAMERA)
                    .and_then(|one| one.fields.iter().find(|field| field.name.text == library::RECORDING_TARGET_DEVICE));
                if target_device.is_none() {
                    failures.push("nux/recording declares no `recording-camera` with `target-device`".to_string());
                }
            }
            if *path == library::GRAPHICS {
                for expected in [library::CANVAS, library::SHADER, library::SHADER_EFFECT, library::SHADER_PAINT, library::MODEL3D] {
                    if !tags.iter().any(|one| one.name.text == expected) {
                        failures.push(format!("nux/graphics declares no `{expected}`"));
                    }
                }
            }
            if *path == library::TEXT {
                let field = |tag: &str, field: &str| tags.iter().find(|one| one.name.text == tag).and_then(|one| one.fields.iter().find(|one| one.name.text == field));
                if field(library::TEXT_MOTION, library::TEXT_TARGET).is_none() {
                    failures.push("nux/text declares no `text-motion` with `target`".to_string());
                }
                let units: Option<Vec<&str>> = field(library::TEXT_RANGE, library::TEXT_UNIT).and_then(|unit| match &unit.is.kind {
                    syn::TypeKind::Enum(members) => Some(members.iter().map(|member| member.text.as_str()).collect()),
                    _ => None,
                });
                let ours: Vec<&str> = library::TEXT_UNITS.iter().map(|(unit, _)| *unit).collect();
                if units.as_ref() != Some(&ours) {
                    failures.push(format!("nux/text's `unit` is {units:?}, and the compiler's units are {ours:?}"));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
