use super::*;

/// An element the editable walk reads: a roxmltree node, or an element of
/// the Experience compiler's own parsed markup.
pub trait SvgElement<'a>: Copy {
    /// The tag, with SVG's case (`linearGradient`).
    fn name(self) -> &'a str;
    /// An attribute's value; `Some("")` when it is written without one.
    fn attr(self, name: &str) -> Option<&'a str>;
    /// Every attribute, as name and value.
    fn attrs(self) -> impl Iterator<Item = (&'a str, &'a str)>;
    /// The child elements, in order.
    fn elements(self) -> impl Iterator<Item = Self>;
    /// Raw stylesheet text, when this is a style element.
    fn text(self) -> Option<&'a str> {
        None
    }
    fn parent(self) -> Option<Self> {
        None
    }
    /// File-authored shapes remain editable when their paint is cleared.
    fn retains_unpainted(self) -> bool {
        false
    }
}

impl<'a, 'input: 'a> SvgElement<'a> for Node<'a, 'input> {
    fn name(self) -> &'a str {
        self.tag_name().name()
    }

    fn attr(self, name: &str) -> Option<&'a str> {
        self.attribute(name)
    }

    fn attrs(self) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.attributes().map(|a| (a.name(), a.value()))
    }

    fn elements(self) -> impl Iterator<Item = Self> {
        self.children().filter(Node::is_element)
    }
    fn text(self) -> Option<&'a str> {
        Node::text(&self)
    }
    fn parent(self) -> Option<Self> {
        self.parent_element()
    }
}

/// What the editable walk refused, and the attribute at fault when there is
/// one.
#[derive(Clone, Copy, Debug)]
pub struct SvgRefusal<'a, N> {
    pub node: N,
    pub attribute: Option<&'a str>,
    pub what: SvgUnsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvgUnsupported {
    Element,
    Attribute,
    Length,
    Opacity,
    PaintRule,
    Points,
    PositionedRoot,
    MissingViewport,
    ViewBox,
    TooLarge,
    /// CSS gives the box no width or no height.
    EmptyBox,
    AspectRatio,
    Hidden,
    EmptyArtwork,
    Complexity,
    EmptyShape,
    PathComplexity,
    NonfiniteCoordinates,
    PathData,
    Transform,
    /// A `fill`, `stroke` or `color` that is not a solid color.
    Paint(&'static str),
    /// `clip-path`, `mask`, `filter` or a marker.
    Effect(&'static str),
    DashArray,
    GroupOpacity,
    OpacityWithFillAndStroke,
    NonuniformStroke,
}

impl SvgUnsupported {
    /// The feature as the import names it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Element => "element outside the editable SVG subset",
            Self::Attribute => "attribute outside the editable SVG subset",
            Self::Length => "length outside the editable SVG subset (use pixels)",
            Self::Opacity => "invalid opacity",
            Self::PaintRule => "invalid paint rule",
            Self::Points => "invalid points",
            Self::PositionedRoot => "positioned root viewport",
            Self::MissingViewport => "missing viewport (supply viewBox or width and height)",
            Self::ViewBox => "invalid viewBox, width or height",
            Self::TooLarge => "viewport larger than 16384 pixels",
            Self::EmptyBox => {
                "CSS gives this SVG an empty box, which draws nothing; give it a width and height above 0, or leave the SVG out"
            }
            Self::AspectRatio => "preserveAspectRatio policy",
            Self::Hidden => "hidden imported artwork",
            Self::EmptyArtwork => "empty artwork",
            Self::Complexity => "import complexity limit",
            Self::EmptyShape => "empty or compound import element",
            Self::PathComplexity => "path complexity limit",
            Self::NonfiniteCoordinates => "nonfinite path coordinates",
            Self::PathData => "invalid path data",
            Self::Transform => "invalid transform",
            Self::Paint(name) | Self::Effect(name) => name,
            Self::DashArray => "stroke-dasharray",
            Self::GroupOpacity => "group opacity (requires compositing)",
            Self::OpacityWithFillAndStroke => "object opacity with fill and stroke",
            Self::NonuniformStroke => "nonuniform stroke transform",
        }
    }
}

impl<'a, 'input: 'a> From<SvgRefusal<'a, Node<'a, 'input>>> for SvgToRiveError {
    fn from(refusal: SvgRefusal<'a, Node<'a, 'input>>) -> Self {
        match refusal.what {
            SvgUnsupported::PathData => SvgToRiveError::InvalidPath,
            SvgUnsupported::Transform => SvgToRiveError::InvalidTransform,
            SvgUnsupported::ViewBox => SvgToRiveError::InvalidViewBox,
            what => unsupported(refusal.node, what.label()),
        }
    }
}

pub(crate) fn refuse<'a, N>(
    node: N,
    attribute: Option<&'a str>,
    what: SvgUnsupported,
) -> SvgRefusal<'a, N> {
    SvgRefusal {
        node,
        attribute,
        what,
    }
}

pub(crate) fn paint<'a, N>(node: N, name: &'static str) -> SvgRefusal<'a, N> {
    refuse(node, Some(name), SvgUnsupported::Paint(name))
}

/// A color as SVG and CSS write one, as ARGB.
pub fn parse_color(value: &str) -> Option<u32> {
    Color::from_str(value.trim()).ok().map(argb_from_svg_color)
}

/// The artwork an editable walk found: the viewport's size, and its groups
/// and shapes with the elements they came from.
#[derive(Clone, Debug)]
pub struct SvgArtwork<N> {
    pub width: f64,
    pub height: f64,
    /// Container alpha has been baked into the descendant paints.
    pub baked_container_opacity: bool,
    pub layers: Vec<SvgLayer<N>>,
    /// The work it took of [`WalkOptions::work`], when the walk is not
    /// capped. 0 when capped.
    pub work: usize,
}

#[derive(Clone, Debug)]
pub struct SvgLayer<N> {
    pub node: N,
    pub referenced: bool,
    /// Motion must not replace the alpha or invalidate its coverage proof.
    pub baked_container_opacity: bool,
    /// Gradient stops already contain the shape's non-unit object alpha.
    pub baked_object_opacity: bool,
    /// This layer carries a clip owned by one of its ancestors.
    pub inherited_clip: bool,
    pub shape: Option<VectorShape>,
    /// Object opacity is separate from the color the inspector edits.
    pub opacity: f64,
    pub fill_color: Option<u32>,
    pub stroke_color: Option<u32>,
    pub children: Vec<SvgLayer<N>>,
}

/// The CSS sizes of an `<svg>` box, in px. `None` leaves an axis to the
/// `width` and `height` attributes, which CSS overrides as it overrides
/// any presentation attribute; `width_auto` and `height_auto` say CSS
/// wrote `auto`, which overrides the attribute too.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SvgCssSize {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub width_auto: bool,
    pub height_auto: bool,
    pub min_width: Option<f64>,
    pub max_width: Option<f64>,
    pub min_height: Option<f64>,
    pub max_height: Option<f64>,
}

impl SvgCssSize {
    /// The box CSS gives a drawing: each axis from CSS, else from its
    /// attribute. CSS `auto` overrides an attribute's size but not the
    /// intrinsic size and ratio it gives, as in Blink
    /// (`LayoutSVGRoot::UnscaledIntrinsicSizingInfo`): the intrinsic size is
    /// the attributes', and the ratio is theirs when both are given, else
    /// the `viewBox`'s. An axis CSS and its attribute leave unsized follows
    /// the other through that ratio; with both unsized the drawing takes
    /// its intrinsic size. The limits then apply as CSS 2.2 10.4 applies
    /// them to a replaced element with an intrinsic ratio.
    fn resolve(self, attributes: (Option<f64>, Option<f64>), viewport: SvgViewBox) -> (f64, f64) {
        let min_w = self.min_width.unwrap_or(0.0);
        let min_h = self.min_height.unwrap_or(0.0);
        // A maximum below its minimum is the minimum.
        let max_w = self.max_width.unwrap_or(f64::INFINITY).max(min_w);
        let max_h = self.max_height.unwrap_or(f64::INFINITY).max(min_h);
        let clamp_w = |w: f64| w.clamp(min_w, max_w);
        let clamp_h = |h: f64| h.clamp(min_h, max_h);
        let width = if self.width_auto {
            None
        } else {
            self.width.or(attributes.0)
        };
        let height = if self.height_auto {
            None
        } else {
            self.height.or(attributes.1)
        };
        // A zero attribute is still an intrinsic size, but gives no ratio.
        let intrinsic = attributes;
        let ratio = match intrinsic {
            (Some(w), Some(h)) if w > 0.0 && h > 0.0 => h / w,
            _ => viewport.height / viewport.width,
        };
        match (width, height) {
            (Some(width), Some(height)) => (clamp_w(width), clamp_h(height)),
            (Some(width), None) => {
                let width = clamp_w(width);
                (width, clamp_h(width * ratio))
            }
            (None, Some(height)) => {
                let height = clamp_h(height);
                (clamp_w(height / ratio), height)
            }
            // A zero intrinsic size gives no ratio: the intrinsic width
            // leads and the viewBox ratio holds, scaled to the nearest size
            // the limits allow, as Chrome sizes it. Limits that no size of
            // the ratio meets are met one axis at a time.
            (None, None) if intrinsic.0 == Some(0.0) || intrinsic.1 == Some(0.0) => {
                let start = intrinsic.0.unwrap_or(0.0);
                let low = min_w.max(min_h / ratio);
                let high = max_w.min(max_h / ratio);
                if low <= high {
                    let width = start.clamp(low, high);
                    (width, width * ratio)
                } else {
                    let width = clamp_w(start);
                    (width, clamp_h(width * ratio))
                }
            }
            (None, None) => {
                // Both auto: CSS 2.2 10.4's table, which keeps the ratio
                // wherever the limits allow.
                let (w, h) = match intrinsic {
                    (Some(w), Some(h)) => (w, h),
                    (Some(w), None) => (w, w * ratio),
                    (None, Some(h)) => (h / ratio, h),
                    (None, None) => (viewport.width, viewport.height),
                };
                let (over_w, under_w) = (w > max_w, w < min_w);
                let (over_h, under_h) = (h > max_h, h < min_h);
                match (over_w, under_w, over_h, under_h) {
                    (true, _, true, _) if max_w / w <= max_h / h => {
                        (max_w, (max_w * h / w).max(min_h))
                    }
                    (true, _, true, _) => ((max_h * w / h).max(min_w), max_h),
                    (_, true, _, true) if min_w / w <= min_h / h => {
                        ((min_h * w / h).min(max_w), min_h)
                    }
                    (_, true, _, true) => (min_w, (min_w * h / w).min(max_h)),
                    (_, true, true, _) => (min_w, max_h),
                    (true, _, _, true) => (max_w, min_h),
                    (true, ..) => (max_w, (max_w * h / w).max(min_h)),
                    (_, true, ..) => (min_w, (min_w * h / w).min(max_h)),
                    (.., true, _) => ((max_h * w / h).max(min_w), max_h),
                    (.., true) => ((min_h * w / h).min(max_w), min_h),
                    _ => (w, h),
                }
            }
        }
    }
}

/// How a walk reads a drawing, beside its root and its colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WalkOptions {
    /// Whether the drawing is held to the import's caps: at most 64
    /// levels deep, 8192 units of work, 1024 contours or 4096 vertices
    /// in a path or in its dashes, 4096 lengths in a dash pattern, and a
    /// viewport at most 16384 pixels on a side. A caller that bounds its
    /// own work turns them off, and the walk draws a drawing of any size,
    /// paying for what it does beyond reading what is written once from
    /// [`Self::work`].
    pub capped: bool,
    /// Whether a shape that draws nothing, such as a `circle` with `r` 0
    /// or a `path` with an empty `d`, is a layer with no shape, kept for
    /// the element it came from, rather than refused.
    pub keeps_empty: bool,
    /// When the walk is not capped, the most work it may do beyond reading
    /// what is written once, in all: a unit for each byte of a dash
    /// pattern and offset read for a shape (an inherited one is read
    /// again for each shape it strokes), each dash or gap, and each vertex
    /// of a dash. Everything else the walk does is linear in what is
    /// written. A caller that bounds its own work by what is written
    /// gives what it has left; past it the walk is refused
    /// (`PathComplexity`).
    pub work: usize,
    /// Whether a dashed stroke's dashes are read ([`VectorShape::dash`])
    /// and not cut into contours: its `stroke_contours` are empty, and the
    /// walk does no work for each dash. A caller that draws the dashes
    /// with a dash object of its own, as a keyed dash is, asks for this.
    pub dashes_uncut: bool,
}

impl Default for WalkOptions {
    fn default() -> Self {
        Self {
            capped: true,
            keeps_empty: false,
            work: 0,
            dashes_uncut: false,
        }
    }
}

/// Walks an `<svg>` element's artwork. `current_color` is the color
/// `currentColor` takes where the artwork sets no `color`.
pub fn walk_editable_svg<'a, N: SvgElement<'a>>(
    root: N,
    current_color: u32,
) -> Result<SvgArtwork<N>, SvgRefusal<'a, N>> {
    walk(root, current_color, false, None, WalkOptions::default())
}

/// [`walk_editable_svg`] in a box CSS sizes: the drawing fits the box by
/// its `viewBox`, as it fits the box its attributes give. `css_color`
/// says CSS set the outer `<svg>`'s own `color`, and `current_color` is
/// that color: it wins over the root's `color` attribute and the
/// drawing's own stylesheet, as the caller's cascade resolved it.
pub fn walk_editable_svg_sized<'a, N: SvgElement<'a>>(
    root: N,
    current_color: u32,
    css_color: bool,
    size: SvgCssSize,
) -> Result<SvgArtwork<N>, SvgRefusal<'a, N>> {
    walk(
        root,
        current_color,
        css_color,
        Some(size),
        WalkOptions::default(),
    )
}

/// [`walk_editable_svg_sized`] read as `options` says, the size read from
/// the root's `width` and `height` when `size` is none.
pub fn walk_editable_svg_with<'a, N: SvgElement<'a>>(
    root: N,
    current_color: u32,
    css_color: bool,
    size: Option<SvgCssSize>,
    options: WalkOptions,
) -> Result<SvgArtwork<N>, SvgRefusal<'a, N>> {
    walk(root, current_color, css_color, size, options)
}

/// `size` is the CSS size the caller resolved. Without one, a CSS size in
/// the root's `style` is nobody's, and the walk refuses it as before.
fn walk<'a, N: SvgElement<'a>>(
    root: N,
    current_color: u32,
    css_color: bool,
    css: Option<SvgCssSize>,
    options: WalkOptions,
) -> Result<SvgArtwork<N>, SvgRefusal<'a, N>> {
    let size = css.unwrap_or_default();
    validate_attributes(root, true)?;
    if root.attr("viewBox").is_none()
        && (root.attr("width").is_none() || root.attr("height").is_none())
    {
        return Err(refuse(root, None, SvgUnsupported::MissingViewport));
    }
    let view_box = root.attr("viewBox").map(|_| "viewBox");
    let viewport =
        parse_svg_view_box(root).map_err(|_| refuse(root, view_box, SvgUnsupported::ViewBox))?;
    let (width, height) = size.resolve(
        (
            parse_length_attr(root, "width"),
            parse_length_attr(root, "height"),
        ),
        viewport,
    );
    if size != SvgCssSize::default() && (width <= 0.0 || height <= 0.0) {
        return Err(refuse(root, None, SvgUnsupported::EmptyBox));
    }
    valid_view_box(SvgViewBox {
        x: 0.0,
        y: 0.0,
        width,
        height,
    })
    .map_err(|_| refuse(root, None, SvgUnsupported::ViewBox))?;
    if options.capped && (width > 16384.0 || height > 16384.0) {
        return Err(refuse(root, None, SvgUnsupported::TooLarge));
    }
    // SVG's default xMidYMid meet. Other policies need their own tested import
    // contract; do not quietly substitute a different aspect ratio.
    if root
        .attr("preserveAspectRatio")
        .is_some_and(|value| !matches!(value.trim(), "xMidYMid" | "xMidYMid meet"))
    {
        return Err(refuse(
            root,
            Some("preserveAspectRatio"),
            SvgUnsupported::AspectRatio,
        ));
    }
    let scale = (width / viewport.width).min(height / viewport.height);
    let normalize = Matrix {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: scale,
        e: (width - viewport.width * scale) / 2.0 - viewport.x * scale,
        f: (height - viewport.height * scale) / 2.0 - viewport.y * scale,
    };
    let mut base = SvgStyle::root(current_color);
    base.capped = options.capped;
    base.keeps_empty = options.keeps_empty;
    base.dashes_uncut = options.dashes_uncut;
    base.work = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(options.work));
    let work_left = base.work.clone();
    base.stylesheet = stylesheet::collect(root, options.capped)?;
    base.gradients = gradient::collect(root, options.capped)?;
    base.normalize = normalize;
    base.viewport_width = viewport.width;
    base.viewport_height = viewport.height;
    let mut style = derive_style(root, &base, true, css.is_some(), css_color)?;
    style.resources = Some(std::sync::Arc::new(style.clone()));
    if style.hidden || style.opacity == 0.0 {
        return Err(refuse(root, Some("opacity"), SvgUnsupported::Hidden));
    }
    let references = references(root, options.capped)?;
    let mut budget = 0;
    let mut layers = Vec::new();
    for child in root.elements() {
        if let Some(layer) =
            import_layer(child, &style, normalize, 0, &mut budget, &references, false)?
        {
            layers.push(layer);
        }
    }
    if layers.is_empty() {
        return Err(refuse(root, None, SvgUnsupported::EmptyArtwork));
    }
    let mut root_layer = SvgLayer {
        node: root,
        referenced: false,
        baked_container_opacity: false,
        baked_object_opacity: false,
        inherited_clip: false,
        shape: None,
        opacity: style.opacity,
        fill_color: None,
        stroke_color: None,
        children: layers,
    };
    clipping::apply(
        &mut root_layer,
        &style,
        normalize,
        0,
        &mut budget,
        &references,
    )?;
    opacity::apply(&mut root_layer, style.opacity)?;
    // Gradient stops already contain object and container alpha. Keep solid
    // shapes' object opacity separate so an animation can replace it.
    fn finish_gradient_paint<N>(layer: &mut SvgLayer<N>) {
        if let Some(shape) = layer
            .shape
            .as_ref()
            .filter(|shape| shape.fill_gradient.is_some() || shape.stroke_gradient.is_some())
        {
            layer.baked_object_opacity |= layer.opacity != 1.0;
            layer.opacity = 1.0;
            layer.fill_color = shape.fill.map(|paint| paint.color);
            layer.stroke_color = shape.stroke.map(|paint| paint.color);
        }
        for child in &mut layer.children {
            finish_gradient_paint(child);
        }
    }
    finish_gradient_paint(&mut root_layer);
    let baked_container_opacity = root_layer.baked_container_opacity;
    let layers = root_layer.children;
    let work = if options.capped {
        0
    } else {
        options.work - work_left.load(std::sync::atomic::Ordering::Relaxed)
    };
    Ok(SvgArtwork {
        width,
        height,
        baked_container_opacity,
        layers,
        work,
    })
}

pub(crate) fn import_layer<'a, N: SvgElement<'a>>(
    node: N,
    parent: &SvgStyle,
    normalize: Matrix,
    depth: usize,
    budget: &mut usize,
    references: &std::collections::HashMap<String, N>,
    clip_mode: bool,
) -> Result<Option<SvgLayer<N>>, SvgRefusal<'a, N>> {
    let tag = node.name();
    if matches!(
        tag,
        "title" | "desc" | "metadata" | "defs" | "style" | "linearGradient" | "radialGradient"
    ) {
        return Ok(None);
    }
    if parent.capped && (depth > 64 || *budget > 8192) {
        return Err(refuse(node, None, SvgUnsupported::Complexity));
    }
    // Import is intentionally stricter than the legacy icon parser. Unsupported
    // browser effects must not become plausible-looking editable content.
    validate_attributes(node, false)?;
    let mut style = derive_style(node, parent, false, false, false)?;
    if clip_mode {
        if style.clip_path.is_some() || style.mask.is_some() {
            return Err(refuse(
                node,
                None,
                SvgUnsupported::Paint(
                    "nested clip sources need path intersections; combine the source into one path before export",
                ),
            ));
        }
        style.fill = PaintValue::Color(0xff000000);
        style.stroke = PaintValue::None;
        style.fill_server = None;
        style.stroke_server = None;
        style.opacity = 1.0;
        style.fill_opacity = 1.0;
        style.stroke_opacity = 1.0;
        style.fill_rule = style.clip_rule;
    }
    if style.hidden || (style.opacity == 0.0 && !node.retains_unpainted()) {
        return Err(refuse(node, Some("opacity"), SvgUnsupported::Hidden));
    }
    if tag == "use" {
        if node.elements().next().is_some() {
            return Err(refuse(node, None, SvgUnsupported::Element));
        }
        let href = node.attr("href").or_else(|| node.attr("xlink:href"));
        let target = href
            .and_then(|s| s.strip_prefix('#'))
            .and_then(|s| references.get(s))
            .copied()
            .ok_or_else(|| {
                refuse(
                    node,
                    Some("href"),
                    SvgUnsupported::Paint(
                        "use needs an existing local #id; include the referenced artwork in defs",
                    ),
                )
            })?;
        style.transform = style.transform.multiply(Matrix::translate(
            style.length(node, "x").unwrap_or(0.0),
            style.length(node, "y").unwrap_or(0.0),
        ));
        *budget += 1;
        let mut children = if target.name() == "symbol" {
            symbol(
                target,
                node,
                &style,
                normalize,
                depth + 1,
                budget,
                references,
                clip_mode,
            )?
        } else {
            import_layer(
                target,
                &style,
                normalize,
                depth + 1,
                budget,
                references,
                clip_mode,
            )?
            .into_iter()
            .collect()
        };
        for child in &mut children {
            mark_reference(child);
        }
        return finish_layer(
            (!children.is_empty()).then_some(SvgLayer {
                node,
                referenced: false,
                baked_container_opacity: false,
                baked_object_opacity: false,
                inherited_clip: false,
                shape: None,
                opacity: style.opacity,
                fill_color: None,
                stroke_color: None,
                children,
            }),
            &style,
            normalize,
            depth,
            budget,
            references,
            clip_mode,
        );
    }
    if tag == "g" {
        let mut children = Vec::new();
        for child in node.elements() {
            if let Some(layer) = import_layer(
                child,
                &style,
                normalize,
                depth + 1,
                budget,
                references,
                clip_mode,
            )? {
                children.push(layer);
            }
        }
        *budget += 1;
        return finish_layer(
            (!children.is_empty() || style.keeps_empty).then_some(SvgLayer {
                node,
                referenced: false,
                baked_container_opacity: false,
                baked_object_opacity: false,
                inherited_clip: false,
                shape: None,
                opacity: style.opacity,
                fill_color: None,
                stroke_color: None,
                children,
            }),
            &style,
            normalize,
            depth,
            budget,
            references,
            clip_mode,
        );
    }
    let mut shapes = Vec::new();
    let transform = normalize.multiply(style.transform);
    let contours = match tag {
        "path" => parse_path_contours(node.attr("d").unwrap_or(""), transform)
            .map_err(|_| refuse(node, Some("d"), SvgUnsupported::PathData))?,
        "rect" => rect_contours(node, transform, &style),
        "circle" => ellipse_contours(node, true, transform, &style),
        "ellipse" => ellipse_contours(node, false, transform, &style),
        "line" => line_contours(node, transform, &style),
        "polyline" => points_contours(node, false, transform),
        "polygon" => points_contours(node, true, transform),
        _ => return Err(refuse(node, None, SvgUnsupported::Element)),
    };
    push_painted_shape_with_policy(&mut shapes, contours, &style, node, false)?;
    if shapes.is_empty() && style.keeps_empty {
        return Ok(Some(SvgLayer {
            node,
            referenced: false,
            baked_container_opacity: false,
            baked_object_opacity: false,
            inherited_clip: false,
            shape: None,
            opacity: style.opacity,
            fill_color: None,
            stroke_color: None,
            children: Vec::new(),
        }));
    }
    if shapes.len() != 1 {
        return Err(refuse(node, None, SvgUnsupported::EmptyShape));
    }
    let mut shape = shapes.pop().unwrap();
    if let Some(stroke) = &mut shape.stroke {
        stroke.width *= normalize.a;
    }
    if style.capped
        && (shape.contours.len() > 1024
            || shape
                .contours
                .iter()
                .map(|c| c.vertices.len())
                .sum::<usize>()
                > 4096)
    {
        return Err(refuse(node, None, SvgUnsupported::PathComplexity));
    }
    // Every number the shape is written with is held to what a 32-bit
    // float holds, as the scene stores it (`held_f32`): its vertices, its
    // dashes' vertices and its stroke's width, each after the transforms
    // worked into them. Only a number that is none, `NaN` (worked out of
    // numbers already past what an `f64` holds), is refused.
    let hold = |v: &mut f64| match held_f32(*v) {
        Some(held) => {
            *v = f64::from(held);
            true
        }
        None => false,
    };
    let mut whole = true;
    for v in shape
        .contours
        .iter_mut()
        .chain(shape.stroke_contours.iter_mut().flatten())
        .flat_map(|c| &mut c.vertices)
    {
        for number in [
            &mut v.x,
            &mut v.y,
            &mut v.in_rotation,
            &mut v.in_distance,
            &mut v.out_rotation,
            &mut v.out_distance,
        ] {
            whole &= hold(number);
        }
    }
    if let Some(stroke) = &mut shape.stroke {
        whole &= hold(&mut stroke.width);
    }
    if !whole {
        return Err(refuse(node, None, SvgUnsupported::NonfiniteCoordinates));
    }
    *budget += shape
        .fill_gradient
        .as_ref()
        .map_or(0, |g| g.stops.len() + 1)
        + shape
            .stroke_gradient
            .as_ref()
            .map_or(0, |g| g.stops.len() + 1);
    *budget += shape.stroke_contours.as_ref().map_or(0, |cs| {
        cs.iter().map(|c| c.vertices.len() + 1).sum::<usize>()
    });
    *budget += shape
        .contours
        .iter()
        .map(|contour| contour.vertices.len())
        .sum::<usize>()
        + 1;
    if style.capped && *budget > 8192 {
        return Err(refuse(node, None, SvgUnsupported::Complexity));
    }
    finish_layer(
        Some(SvgLayer {
            node,
            referenced: false,
            baked_container_opacity: false,
            baked_object_opacity: false,
            inherited_clip: false,
            shape: Some(shape),
            opacity: style.opacity,
            fill_color: paint_to_vector_paint(
                style.fill,
                style.color,
                style.color_is_current,
                style.fill_opacity,
            )
            .map(|p| p.color),
            stroke_color: paint_to_vector_paint(
                style.stroke,
                style.color,
                style.color_is_current,
                style.stroke_opacity,
            )
            .map(|p| p.color),
            children: Vec::new(),
        }),
        &style,
        normalize,
        depth,
        budget,
        references,
        clip_mode,
    )
}

/// Why the walk refuses `value`, trimmed, written as the attribute `name`
/// of the root when `root` and of a part otherwise: none when it reads
/// it. The one check of a written value that [`validate_attributes`] and
/// [`written_value_reads`] share.
fn written_value_refused(name: &str, value: &str, root: bool) -> Option<SvgUnsupported> {
    if matches!(
        name,
        "x" | "y"
            | "width"
            | "height"
            | "rx"
            | "ry"
            | "cx"
            | "cy"
            | "r"
            | "x1"
            | "y1"
            | "x2"
            | "y2"
            | "stroke-width"
    ) {
        // Held, as every number of a drawing is (`held_f32`): only a
        // value that is no number is refused.
        let number = if root {
            parse_length(value)
        } else {
            parse_svg_length(value, 1.0)
        };
        if number.is_none()
            || (matches!(
                name,
                "width" | "height" | "rx" | "ry" | "r" | "stroke-width"
            ) && number.unwrap() < 0.0)
        {
            return Some(SvgUnsupported::Length);
        }
    }
    // SVG alpha accepts a number or a percentage.
    if matches!(name, "opacity" | "fill-opacity" | "stroke-opacity")
        && value != "inherit"
        && parse_svg_length(value, 1.0).is_none()
    {
        return Some(SvgUnsupported::Opacity);
    }
    if (name == "stroke-linecap" && !matches!(value, "inherit" | "butt" | "round" | "square"))
        || (name == "stroke-linejoin" && !matches!(value, "inherit" | "miter" | "round" | "bevel"))
        || (matches!(name, "fill-rule" | "clip-rule")
            && !matches!(value, "inherit" | "nonzero" | "evenodd"))
    {
        return Some(SvgUnsupported::PaintRule);
    }
    if name == "points" {
        // Read by the one number reader, as the shape's points are.
        if listed_numbers(value).map_or(true, |count| count % 2 != 0) {
            return Some(SvgUnsupported::Points);
        }
    }
    None
}

/// Whether the walk reads `value`, written as the attribute `name` of the
/// root `svg` when `root` and of a part otherwise: by the check of a
/// written value it makes of every attribute, and, for a paint, a
/// `color`, a dash pattern and a miter limit, by the readers it draws
/// them with ([`paint_reads`], [`color_reads`], [`dash_reads`],
/// [`miter_limit_reads`]). A caller that offers to write a value asks
/// this, so the walk and the offer cannot disagree.
pub fn written_value_reads(name: &str, value: &str, root: bool) -> bool {
    let value = value.trim();
    if written_value_refused(name, value, root).is_some() {
        return false;
    }
    match name {
        "fill" | "stroke" => paint_reads(value),
        "color" => color_reads(value),
        "stroke-dasharray" => dash_reads(value),
        "stroke-miterlimit" => is_inherit(value) || miter_limit_reads(value),
        // Read when the stroke is dashed, by the reader of a length.
        "stroke-dashoffset" => is_inherit(value) || parse_svg_length(value, 1.0).is_some(),
        _ => true,
    }
}

pub(crate) fn validate_attributes<'a, N: SvgElement<'a>>(
    node: N,
    root: bool,
) -> Result<(), SvgRefusal<'a, N>> {
    for (name, value) in node.attrs() {
        let value = value.trim();
        let fail = |what| Err(refuse(node, Some(name), what));
        if !matches!(
            name,
            "id" | "label"
                | "class"
                | "style"
                | "clip-rule"
                | "clip-path"
                | "mask"
                | "transform"
                | "fill"
                | "fill-opacity"
                | "fill-rule"
                | "stroke"
                | "stroke-width"
                | "stroke-opacity"
                | "stroke-linecap"
                | "stroke-linejoin"
                | "stroke-dasharray"
                | "stroke-dashoffset"
                | "stroke-miterlimit"
                | "opacity"
                | "color"
                | "d"
                | "x"
                | "y"
                | "width"
                | "height"
                | "rx"
                | "ry"
                | "cx"
                | "cy"
                | "r"
                | "x1"
                | "y1"
                | "x2"
                | "y2"
                | "points"
        ) && !matches!(name, "data-color" | "data-stroke" | "data-name")
            && !(node.name() == "use" && matches!(name, "href" | "xlink:href"))
            && !(node.name() == "clipPath" && name == "clipPathUnits")
            && !(node.name() == "mask"
                && matches!(name, "maskUnits" | "maskContentUnits" | "mask-type"))
            && !(node.name() == "symbol" && matches!(name, "viewBox" | "preserveAspectRatio"))
            && !(root
                && matches!(
                    name,
                    "viewBox" | "preserveAspectRatio" | "version" | "xmlns" | "xmlns:xlink"
                ))
        {
            return fail(SvgUnsupported::Attribute);
        }
        if let Some(what) = written_value_refused(name, value, root) {
            return fail(what);
        }
        if root && matches!(name, "x" | "y") && parse_length(value) != Some(0.0) {
            return fail(SvgUnsupported::PositionedRoot);
        }
    }
    Ok(())
}

fn references<'a, N: SvgElement<'a>>(
    root: N,
    capped: bool,
) -> Result<std::collections::HashMap<String, N>, SvgRefusal<'a, N>> {
    let mut refs = std::collections::HashMap::new();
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
        if matches!(node.name(), "script" | "foreignObject") {
            return Err(refuse(node, None, SvgUnsupported::Element));
        }
        if let Some(id) = node.attr("id") {
            if refs.insert(id.to_owned(), node).is_some() {
                return Err(refuse(
                    node,
                    Some("id"),
                    SvgUnsupported::Paint("duplicate SVG id; give each definition a unique id"),
                ));
            }
        }
        stack.extend(node.elements().map(|child| (child, depth + 1)));
    }
    Ok(refs)
}
fn mark_reference<N>(layer: &mut SvgLayer<N>) {
    layer.referenced = true;
    for child in &mut layer.children {
        mark_reference(child);
    }
}

fn symbol<'a, N: SvgElement<'a>>(
    target: N,
    instance: N,
    parent: &SvgStyle,
    normalize: Matrix,
    depth: usize,
    budget: &mut usize,
    refs: &std::collections::HashMap<String, N>,
    clip_mode: bool,
) -> Result<Vec<SvgLayer<N>>, SvgRefusal<'a, N>> {
    validate_attributes(target, false)?;
    let width = parent
        .length(instance, "width")
        .unwrap_or(parent.viewport_width);
    let height = parent
        .length(instance, "height")
        .unwrap_or(parent.viewport_height);
    let viewport = if target.attr("viewBox").is_some() {
        parse_svg_view_box(target)
            .map_err(|_| refuse(target, Some("viewBox"), SvgUnsupported::ViewBox))?
    } else {
        SvgViewBox {
            x: 0.0,
            y: 0.0,
            width,
            height,
        }
    };
    if width <= 0.0 || height <= 0.0 {
        return Err(refuse(instance, None, SvgUnsupported::ViewBox));
    }
    if target
        .attr("preserveAspectRatio")
        .is_some_and(|v| !matches!(v.trim(), "xMidYMid" | "xMidYMid meet"))
    {
        return Err(refuse(
            target,
            Some("preserveAspectRatio"),
            SvgUnsupported::AspectRatio,
        ));
    }
    let scale = (width / viewport.width).min(height / viewport.height);
    let mut style = derive_style(target, parent, false, false, false)?;
    style.transform = style.transform.multiply(Matrix {
        a: scale,
        d: scale,
        e: (width - viewport.width * scale) / 2.0 - viewport.x * scale,
        f: (height - viewport.height * scale) / 2.0 - viewport.y * scale,
        ..Matrix::identity()
    });
    style.viewport_width = viewport.width;
    style.viewport_height = viewport.height;
    let mut children = Vec::new();
    for child in target.elements() {
        if let Some(layer) =
            import_layer(child, &style, normalize, depth + 1, budget, refs, clip_mode)?
        {
            children.push(layer);
        }
    }
    if let Ok(inverse) = normalize.multiply(parent.transform).inverse() {
        let mut stack: Vec<_> = children.iter().collect();
        while let Some(layer) = stack.pop() {
            if let Some(shape) = &layer.shape {
                let bounds = gradient::bounds(&shape.contours, inverse);
                let pad = shape.stroke.map_or(0.0, |s| s.width)
                    / 2.0
                    / normalize
                        .multiply(parent.transform)
                        .stroke_scale()
                        .unwrap_or(1.0);
                if bounds[0] - pad < -1e-7
                    || bounds[1] - pad < -1e-7
                    || bounds[2] + pad > width + 1e-7
                    || bounds[3] + pad > height + 1e-7
                {
                    return Err(refuse(
                        instance,
                        Some("href"),
                        SvgUnsupported::Paint(
                            "symbol artwork extends its viewport; expand its viewBox or use an explicit clipped group",
                        ),
                    ));
                }
            }
            stack.extend(layer.children.iter());
        }
    }
    if !clip_mode {
        let mut group = SvgLayer {
            node: target,
            referenced: false,
            baked_container_opacity: false,
            baked_object_opacity: false,
            inherited_clip: false,
            shape: None,
            opacity: style.opacity,
            fill_color: None,
            stroke_color: None,
            children,
        };
        opacity::apply(&mut group, style.opacity)?;
        children = group.children;
    }
    Ok(children)
}

fn finish_layer<'a, N: SvgElement<'a>>(
    layer: Option<SvgLayer<N>>,
    style: &SvgStyle,
    normalize: Matrix,
    depth: usize,
    budget: &mut usize,
    refs: &std::collections::HashMap<String, N>,
    clip_mode: bool,
) -> Result<Option<SvgLayer<N>>, SvgRefusal<'a, N>> {
    let Some(mut layer) = layer else {
        return Ok(None);
    };
    if !clip_mode {
        clipping::apply(&mut layer, style, normalize, depth, budget, refs)?;
        if layer.shape.is_none() {
            opacity::apply(&mut layer, style.opacity)?;
        }
    }
    Ok(Some(layer))
}
