// Pinned implementation: src/text/text_engine.cpp;
// primary header: include/rive/text_engine.hpp.
use std::any::Any;
use std::sync::Arc;

use crate::math::raw_path::RawPath;
use crate::math::vec2d::Vec2D;
use crate::text::glyph_lookup::GlyphLookup;
pub use nuxie_render_api::ColorInt;
use nuxie_render_api::line_break::{
    LineBreak, LineBreakClass, compute_line_breaks, line_break_props,
};

// No-break spaces U+00A0, U+2007 and U+202F are deliberately excluded.
pub fn is_white_space(c: u32) -> bool {
    c <= u32::from(b' ')
        || c == 0x0085
        || c == 0x1680
        || (0x2000..=0x200B).contains(&c) && c != 0x2007
        || matches!(c, 0x2028 | 0x2029 | 0x205F | 0x3000)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSizing {
    AutoWidth,
    AutoHeight,
    Fixed,
    Unknown(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOverflow {
    Visible,
    Hidden,
    Clipped,
    Ellipsis,
    Fit,
    FitFontSize,
    Unknown(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOrigin {
    Top,
    Baseline,
    Unknown(u32),
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextTrimTop(pub u8);

impl TextTrimTop {
    pub const None: Self = Self(0);
    pub const Cap: Self = Self(1);
    pub const Ex: Self = Self(2);
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextTrimBottom(pub u8);

impl TextTrimBottom {
    pub const None: Self = Self(0);
    pub const Alphabetic: Self = Self(1);
    pub const Text: Self = Self(2);
}

pub const TEXT_TRIM_TOP_SHIFT: u32 = 0;
pub const TEXT_TRIM_BOTTOM_SHIFT: u32 = 8;
pub const TEXT_TRIM_FIELD_MASK: u32 = 0xff;

pub fn text_trim_top(packed: u32) -> TextTrimTop {
    TextTrimTop(((packed >> TEXT_TRIM_TOP_SHIFT) & TEXT_TRIM_FIELD_MASK) as u8)
}

pub fn text_trim_bottom(packed: u32) -> TextTrimBottom {
    TextTrimBottom(((packed >> TEXT_TRIM_BOTTOM_SHIFT) & TEXT_TRIM_FIELD_MASK) as u8)
}

pub fn pack_text_vertical_trim(top: TextTrimTop, bottom: TextTrimBottom) -> u32 {
    ((top.0 as u32) << TEXT_TRIM_TOP_SHIFT) | ((bottom.0 as u32) << TEXT_TRIM_BOTTOM_SHIFT)
}

pub type Unichar = u32;

/// Heap bytes a vector's buffer occupies (its capacity).
pub fn vec_bytes<T>(values: &Vec<T>) -> usize {
    std::mem::size_of::<T>().saturating_mul(values.capacity())
}

/// Heap bytes a copy of a vector occupies: a clone holds exactly its
/// elements.
fn copied_vec_bytes<T>(values: &Vec<T>) -> usize {
    std::mem::size_of::<T>().saturating_mul(values.len())
}

/// The capacity a vector reaches when `count` values are pushed into an
/// empty one, one at a time: it doubles from the standard library's
/// smallest non-zero capacity (8 for one-byte elements, 4 up to 1 KiB,
/// else 1).
fn pushed_capacity<T>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let smallest = match std::mem::size_of::<T>() {
        1 => 8,
        size if size <= 1024 => 4,
        _ => 1,
    };
    count
        .checked_next_power_of_two()
        .unwrap_or(usize::MAX)
        .max(smallest)
}

/// The most heap bytes a vector's buffer can occupy after `additional`
/// more pushes, one at a time: growth doubles, so its capacity stays under
/// twice what it needs (and at least the 4 `Vec` starts with).
pub fn grown_bytes<T>(values: &Vec<T>, additional: usize) -> usize {
    let required = values.len().saturating_add(additional);
    let capacity = if required <= values.capacity() {
        values.capacity()
    } else {
        required.saturating_mul(2).max(4)
    };
    std::mem::size_of::<T>().saturating_mul(capacity)
}
pub type GlyphId = u16;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDirection {
    Ltr = 0,
    Rtl = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Right,
    Center,
    Unknown(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextWrap {
    Wrap,
    NoWrap,
    Unknown(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextWordBreak {
    /// Move an overflowing word to its own line, then split if necessary.
    BreakWord,
    /// A word that cannot fit on its own line overflows without splitting.
    Normal,
    /// Pack lines by splitting words at cluster boundaries.
    BreakAll,
    /// Unrecognized authored values keep the historical break-word behavior.
    Unknown(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalTextAlign {
    Top,
    Bottom,
    Middle,
    Unknown(u32),
}

#[derive(Clone, Debug)]
pub struct GlyphLine {
    pub start_run_index: u32,
    pub start_glyph_index: u32,
    pub end_run_index: u32,
    pub end_glyph_index: u32,
    pub start_x: f32,
    pub top: f32,
    pub baseline: f32,
    pub bottom: f32,
}

impl PartialEq for GlyphLine {
    fn eq(&self, other: &Self) -> bool {
        self.start_run_index == other.start_run_index
            && self.start_glyph_index == other.start_glyph_index
            && self.end_run_index == other.end_run_index
            && self.end_glyph_index == other.end_glyph_index
    }
}

impl Default for GlyphLine {
    fn default() -> Self {
        Self {
            start_run_index: 0,
            start_glyph_index: 0,
            end_run_index: 0,
            end_glyph_index: 0,
            start_x: 0.0,
            top: 0.0,
            baseline: 0.0,
            bottom: 0.0,
        }
    }
}

impl GlyphLine {
    pub fn at(run: u32, index: u32) -> Self {
        Self {
            start_run_index: run,
            start_glyph_index: index,
            end_run_index: run,
            end_glyph_index: index,
            start_x: 0.0,
            top: 0.0,
            baseline: 0.0,
            bottom: 0.0,
        }
    }

    pub fn empty(&self) -> bool {
        self.start_run_index == self.end_run_index && self.start_glyph_index == self.end_glyph_index
    }
}

#[derive(Clone)]
pub struct Paragraph {
    pub runs: Vec<GlyphRun>,
    pub level: u8,
}

impl Paragraph {
    /// Heap bytes the paragraph's shaped runs occupy.
    pub fn heap_bytes(&self) -> usize {
        self.runs.iter().fold(vec_bytes(&self.runs), |bytes, run| {
            bytes.saturating_add(run.heap_bytes())
        })
    }
    pub fn base_direction(&self) -> TextDirection {
        if self.level & 1 != 0 {
            TextDirection::Rtl
        } else {
            TextDirection::Ltr
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    pub x_height: f32,
}

/// Positive font ascent and descent, and line gap, for CSS line boxes.
#[derive(Clone, Copy, Debug)]
pub struct CssLineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Axis {
    pub tag: u32,
    pub min: f32,
    pub def: f32,
    pub max: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Coord {
    pub axis: u32,
    pub value: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Feature {
    pub tag: u32,
    pub value: u32,
}

// Rust spellings for the nested C++ Font::Coord and Font::Feature records.
pub type FontCoord = Coord;
pub type FontFeature = Feature;

#[derive(Clone, Copy, Debug)]
pub struct GradientStop {
    pub offset: f32,
    pub color: ColorInt,
    pub is_foreground: bool,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorGlyphPaintType {
    Solid,
    LinearGradient,
    RadialGradient,
    SweepGradient,
    Image,
}

#[derive(Clone)]
pub struct ColorGlyphLayer {
    pub path: RawPath,
    pub paint_type: ColorGlyphPaintType,
    pub color: ColorInt,
    pub use_foreground: bool,
    pub stops: Vec<GradientStop>,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub r0: f32,
    pub r1: f32,
    pub start_angle: f32,
    pub end_angle: f32,
    pub radial_transform: crate::math::mat2d::Mat2D,
    pub image_bytes: Arc<[u8]>,
    pub image_width: u32,
    pub image_height: u32,
    pub image_bearing_x: f32,
    pub image_bearing_y: f32,
    pub image_extent_x: f32,
    pub image_extent_y: f32,
}

impl Default for ColorGlyphLayer {
    fn default() -> Self {
        Self {
            path: RawPath::default(),
            paint_type: ColorGlyphPaintType::Solid,
            color: 0xff000000,
            use_foreground: false,
            stops: Vec::new(),
            x0: 0.0,
            y0: 0.0,
            x1: 0.0,
            y1: 0.0,
            r0: 0.0,
            r1: 0.0,
            start_angle: 0.0,
            end_angle: 0.0,
            radial_transform: crate::math::mat2d::Mat2D::default(),
            image_bytes: Arc::from([]),
            image_width: 0,
            image_height: 0,
            image_bearing_x: 0.0,
            image_bearing_y: 0.0,
            image_extent_x: 0.0,
            image_extent_y: 0.0,
        }
    }
}

/// Nuxie addition: one decoration line a font suggests, per unit font size.
/// `offset` is the line's top above the baseline (y up, as fonts store it).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DecorationMetric {
    pub offset: f32,
    pub thickness: f32,
}

/// Nuxie addition: the underline (`post`) and strikeout (`OS/2`) lines a font
/// suggests. Upstream Rive has no text decoration and never reads these.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DecorationMetrics {
    pub underline: Option<DecorationMetric>,
    pub strikeout: Option<DecorationMetric>,
}

pub struct FontBase {
    line_metrics: LineMetrics,
    decoration_metrics: DecorationMetrics,
}

impl FontBase {
    pub fn new(line_metrics: LineMetrics) -> Self {
        Self {
            line_metrics,
            decoration_metrics: DecorationMetrics::default(),
        }
    }

    pub fn with_decoration_metrics(mut self, decoration_metrics: DecorationMetrics) -> Self {
        self.decoration_metrics = decoration_metrics;
        self
    }

    pub fn line_metrics(&self) -> &LineMetrics {
        &self.line_metrics
    }

    pub fn decoration_metrics(&self) -> DecorationMetrics {
        self.decoration_metrics
    }
}

pub trait Font: Any + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn base(&self) -> &FontBase;
    fn get_axis_count(&self) -> u16;
    fn get_axis(&self, index: u16) -> Axis;
    fn get_axis_value(&self, axis_tag: u32) -> f32;
    fn get_weight(&self) -> u16;
    fn is_italic(&self) -> bool;
    fn features(&self) -> Vec<u32>;
    fn has_glyph(&self, value: Unichar) -> bool;
    /// Nominal Unicode scalar coverage in ascending order, without fallback.
    fn codepoints(&self) -> Vec<Unichar>;
    fn get_feature_value(&self, feature_tag: u32) -> u32;
    fn with_options(&self, variable_axes: &[Coord], features: &[Feature]) -> FontRef;
    fn get_path(&self, glyph: GlyphId) -> RawPath;
    /// Shared immutable outline: the safe Rust equivalent of Font::glyphPath.
    /// Keeping a handle alive across another lookup cannot invalidate it.
    fn glyph_path(&self, glyph: GlyphId) -> Arc<RawPath> {
        Arc::new(self.get_path(glyph))
    }
    fn on_shape_text(
        &self,
        text: &[Unichar],
        runs: &[TextRun],
        text_direction_flag: i32,
    ) -> Vec<Paragraph>;

    fn line_metrics(&self) -> &LineMetrics {
        self.base().line_metrics()
    }

    /// Nuxie addition: CSS extents at the used size, rounded to whole points.
    fn css_line_metrics(&self, size: f32) -> CssLineMetrics {
        let metrics = self.line_metrics();
        CssLineMetrics {
            ascent: (-metrics.ascent * size).round(),
            descent: (metrics.descent * size).round(),
            line_gap: 0.0,
        }
    }

    /// Nuxie addition: the font's suggested decoration lines.
    fn decoration_metrics(&self) -> DecorationMetrics {
        self.base().decoration_metrics()
    }

    fn ascent(&self, size: f32) -> f32 {
        self.line_metrics().ascent * size
    }

    fn descent(&self, size: f32) -> f32 {
        self.line_metrics().descent * size
    }

    fn cap_height(&self, size: f32) -> f32 {
        self.line_metrics().cap_height * size
    }

    fn x_height(&self, size: f32) -> f32 {
        self.line_metrics().x_height * size
    }

    fn make_at_coords(&self, coords: &[Coord]) -> FontRef {
        self.with_options(coords, &[])
    }

    fn make_at_coord(&self, coord: Coord) -> FontRef {
        self.make_at_coords(&[coord])
    }

    fn has_color_glyphs(&self) -> bool {
        false
    }

    fn is_color_glyph(&self, _glyph: GlyphId) -> bool {
        false
    }

    fn host_picture_scope(&self) -> Option<HostPictureScope> {
        None
    }

    /// Native/host color query with cluster context. Cluster-scoped sources
    /// require the logical leader; shaped consumers use glyph_render_kind.
    /// Glyph-only queries stay native.
    fn is_color_glyph_with_text(&self, glyph: GlyphId, cluster: &[Unichar]) -> bool {
        self.is_color_glyph(glyph) || self.host_picture_layer(glyph, cluster).is_some()
    }

    /// Resolve the additive host answer for this exact glyph and cluster.
    /// Native color glyphs and glyph zero never ask the host.
    fn host_picture_layer(
        &self,
        _glyph: GlyphId,
        _cluster: &[Unichar],
    ) -> Option<Arc<ColorGlyphLayer>> {
        None
    }

    fn get_color_layers_with_text(
        &self,
        glyph: GlyphId,
        cluster: &[Unichar],
        out: &mut Vec<ColorGlyphLayer>,
        foreground: ColorInt,
    ) -> usize {
        let count = self.get_color_layers(glyph, out, foreground);
        if count != 0 {
            return count;
        }
        if let Some(layer) = self.host_picture_layer(glyph, cluster) {
            out.push((*layer).clone());
            1
        } else {
            0
        }
    }

    fn get_color_layers(
        &self,
        _glyph: GlyphId,
        _out: &mut Vec<ColorGlyphLayer>,
        _foreground: ColorInt,
    ) -> usize {
        0
    }

    fn shape_text(
        &self,
        text: &[Unichar],
        runs: &[TextRun],
        text_direction_flag: i32,
    ) -> Vec<Paragraph> {
        #[cfg(test)]
        SHAPE_COUNT.with(|count| count.set(count.get().wrapping_add(1)));
        debug_assert!({
            let count: usize = runs
                .iter()
                .map(|run| {
                    assert!(run.unichar_count > 0);
                    run.unichar_count as usize
                })
                .sum();
            count <= text.len()
        });

        let mut paragraphs = self.on_shape_text(text, runs, text_direction_flag);
        let mut inline_breaks = [LineBreak::None; 257];
        let mut heap_breaks = Vec::new();
        let break_count = text.len() + 1;
        if break_count > inline_breaks.len() {
            heap_breaks.resize(break_count, LineBreak::None);
        }
        let line_breaks = if heap_breaks.is_empty() {
            &mut inline_breaks[..break_count]
        } else {
            heap_breaks.as_mut_slice()
        };
        compute_line_breaks(text, line_breaks);
        let mut in_word = false;
        // Upstream reserves a quarter of the whole text for every run; each
        // run's breaks are reserved for a quarter of its own glyphs, so many
        // short runs hold what their glyphs need, not runs x text.
        let mut breaks = Vec::new();
        let mut joiners = Vec::new();
        let mut last_run: Option<(usize, usize)> = None;

        for paragraph_index in 0..paragraphs.len() {
            for run_index in 0..paragraphs[paragraph_index].runs.len() {
                if let Some((previous_paragraph, previous_run)) = last_run {
                    let previous = &mut paragraphs[previous_paragraph].runs[previous_run];
                    previous.breaks = std::mem::take(&mut breaks);
                    previous.joiners = std::mem::take(&mut joiners);
                }

                let glyph_run = &mut paragraphs[paragraph_index].runs[run_index];
                let reserve_size = glyph_run.text_indices.len() / 4;
                breaks.reserve(reserve_size);
                joiners.reserve(reserve_size);
                let mut last_offset = u32::MAX;
                for (glyph_index, offset) in glyph_run.text_indices.iter().copied().enumerate() {
                    if offset == last_offset {
                        continue;
                    }
                    last_offset = offset;
                    let unicode = text[offset as usize];
                    if line_breaks[offset as usize + 1] == LineBreak::Mandatory {
                        breaks.push(glyph_index as u32);
                        breaks.push(glyph_index as u32);
                    }
                    if unicode >= 0x2060 && line_break_props(unicode).cls == LineBreakClass::WJ {
                        joiners.push(offset);
                    }
                    if in_word {
                        if is_white_space(unicode) {
                            breaks.push(glyph_index as u32);
                            in_word = false;
                        } else if line_breaks[offset as usize] == LineBreak::Allowed
                            && text[offset as usize - 1] != 0x00AD
                        {
                            breaks.push(glyph_index as u32);
                            breaks.push(glyph_index as u32);
                        }
                    } else if !is_white_space(unicode) {
                        breaks.push(glyph_index as u32);
                        in_word = true;
                    }
                }

                last_run = Some((paragraph_index, run_index));
            }
        }

        if let Some((paragraph_index, run_index)) = last_run {
            let last_run = &mut paragraphs[paragraph_index].runs[run_index];
            if in_word {
                breaks.push(last_run.glyphs.len() as u32);
            } else {
                let last_break = breaks.last().copied().unwrap_or(0);
                breaks.push(last_break);
                breaks.push(last_run.glyphs.len() as u32);
            }
            last_run.breaks = breaks;
            last_run.joiners = joiners;
        }

        debug_assert!(
            paragraphs
                .iter()
                .all(
                    |paragraph| paragraph.runs.iter().all(|run| !run.glyphs.is_empty()
                        && run.glyphs.len() == run.text_indices.len()
                        && run.glyphs.len() + 1 == run.xpos.len())
                )
        );
        paragraphs
    }
}

pub type FontRef = Arc<dyn Font>;
pub type FallbackProc = fn(Unichar, u32, &dyn Font) -> Option<FontRef>;
thread_local! {
    // Scoped host overrides do not invalidate unrelated owner threads.
    static HOST_FALLBACK_PROC: std::cell::Cell<Option<FallbackProc>> = const { std::cell::Cell::new(None) };
    static HOST_FALLBACK_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
fn change_host_fallback(callback: Option<FallbackProc>) -> Option<FallbackProc> {
    let previous = HOST_FALLBACK_PROC.with(|slot| slot.replace(callback));
    HOST_FALLBACK_GENERATION.with(|generation| generation.set(generation.get().wrapping_add(1)));
    previous
}
pub fn with_host_fallback_proc<R>(callback: FallbackProc, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<FallbackProc>);
    impl Drop for Restore {
        fn drop(&mut self) {
            change_host_fallback(self.0);
        }
    }
    let _restore = Restore(change_host_fallback(Some(callback)));
    work()
}
// Rust exposes setters rather than C++'s writable globals. Keep the observed
// configuration and generation together: a reader cannot see a new provider
// with the old generation. As upstream, capture generation before shaping.
struct FallbackConfiguration {
    callback: Option<FallbackProc>,
    enabled: bool,
    generation: u32,
    // Upstream 8e1862e2 `g_fallbackFontsGeneration` (font_hb.cpp): moves with
    // `generation` except for `enabled`.
    fonts_generation: u32,
}
static FALLBACK_CONFIGURATION: std::sync::Mutex<FallbackConfiguration> =
    std::sync::Mutex::new(FallbackConfiguration {
        callback: None,
        enabled: true,
        generation: 0,
        fonts_generation: 0,
    });
pub const REGULAR_WEIGHT: u32 = 400;

pub fn set_fallback_proc(value: Option<FallbackProc>) {
    let mut config = FALLBACK_CONFIGURATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let same = match (config.callback, value) {
        (None, None) => true,
        (Some(a), Some(b)) => std::ptr::fn_addr_eq(a, b),
        _ => false,
    };
    if !same {
        config.generation = config.generation.wrapping_add(1);
        // A new proc may pick other fonts (upstream 8e1862e2,
        // `Font::fallbackGeneration`).
        config.fonts_generation = config.fonts_generation.wrapping_add(1);
        config.callback = value;
    }
}
pub fn fallback_proc() -> Option<FallbackProc> {
    HOST_FALLBACK_PROC.with(|slot| slot.get()).or_else(|| {
        FALLBACK_CONFIGURATION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .callback
    })
}
pub fn set_fallback_proc_enabled(value: bool) {
    let mut config = FALLBACK_CONFIGURATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if config.enabled != value {
        config.generation = config.generation.wrapping_add(1);
        config.enabled = value;
    }
}
pub fn fallback_proc_enabled() -> bool {
    FALLBACK_CONFIGURATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .enabled
}
pub fn fallback_generation() -> u32 {
    FALLBACK_CONFIGURATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .generation
}
/// Changes with [`fallback_generation`], except for
/// [`set_fallback_proc_enabled`]: when the fonts fallbacks are picked from may
/// have changed, not whether they are used. Every Text and TextInput reshapes
/// on its next advance once it moves (upstream 8e1862e2,
/// `Font::fallbackFontsGeneration`). A scoped host proc
/// ([`with_host_fallback_proc`]) does not move it: a host that sets its proc
/// around each operation tells [`fallback_fonts_changed`] when its fonts change.
pub fn fallback_fonts_generation() -> u32 {
    FALLBACK_CONFIGURATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .fonts_generation
}
/// The fonts a host's fallback proc picks from changed, so text already
/// shaped reshapes on its next advance (upstream 8e1862e2,
/// `Font::fallbackFontsChanged`).
pub fn fallback_fonts_changed() {
    let mut config = FALLBACK_CONFIGURATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The reuse generation first, under the same lock, so text that reshapes
    // for the new fonts never reuses a shape made before them.
    config.generation = config.generation.wrapping_add(1);
    config.fonts_generation = config.fonts_generation.wrapping_add(1);
}
pub type FallbackState = (u32, u64);

#[cfg(test)]
thread_local! {
    static SHAPE_COUNT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
#[cfg(test)]
pub fn shape_count() -> u64 {
    SHAPE_COUNT.with(std::cell::Cell::get)
}

thread_local! {
    static FALLBACK_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts a call into the fallback callback, so a caller can tell whether a
/// shaping depended on what the callback returned.
pub fn note_fallback_call() {
    FALLBACK_CALLS.with(|calls| calls.set(calls.get().wrapping_add(1)));
}

pub fn fallback_calls() -> u64 {
    FALLBACK_CALLS.with(std::cell::Cell::get)
}

/// Snapshot of global fallback fonts and the owning thread's host override.
/// Shapes which invoked a callback still obey the conservative host contract:
/// callback results may change without an explicit fonts-changed notification.
pub fn fallback_state() -> FallbackState {
    (
        fallback_generation(),
        HOST_FALLBACK_GENERATION.with(std::cell::Cell::get),
    )
}

#[derive(Clone)]
pub struct TextRun {
    pub font: Option<FontRef>,
    pub size: f32,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub unichar_count: u32,
    pub script: u32,
    pub style_id: u16,
    pub level: u8,
    /// Shape at `size` as the point size, so a font's size-specific tracking
    /// (AAT `trak`) applies as browsers apply it. Set for CSS text only;
    /// Rive-made text shapes without a size, as upstream does.
    pub shape_at_size: bool,
    /// Disable OpenType ligature / contextual-alternate features (`liga`, `clig`,
    /// `dlig`, `hlig`, `calt`) at shaping time so per-glyph `ShaderPaint` receives
    /// distinct glyphs without creating a font variant or dropping host outlines.
    pub disable_ligatures: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphRenderKind {
    Outline,
    Color,
    Suppressed,
}

/// Whether a host rasterizes a shaped glyph or the complete cluster text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostPictureScope {
    Glyph,
    Cluster,
}

#[derive(Clone)]
pub struct GlyphRun {
    pub font: Option<FontRef>,
    pub size: f32,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub glyphs: Vec<GlyphId>,
    pub text_indices: Vec<u32>,
    /// Retained only for host-picture fonts, before fallback/ellipsis slicing.
    pub cluster_texts: Vec<Arc<[Unichar]>>,
    /// Original logical leader, retained when fallback/ellipsis slices a run.
    pub cluster_leaders: Vec<GlyphId>,
    pub cluster_leader_flags: Vec<bool>,
    pub advances: Vec<f32>,
    pub xpos: Vec<f32>,
    pub offsets: Vec<Vec2D>,
    pub breaks: Vec<u32>,
    pub style_id: u16,
    pub level: u8,
    pub joiners: Vec<u32>,
    /// CSS preserved tab glyph indices, suppressed when drawing.
    pub css_tabs: Vec<usize>,
    /// Shaped from a run with `TextRun::shape_at_size`.
    pub shape_at_size: bool,
    /// Shaped from a run with `TextRun::disable_ligatures`.
    pub disable_ligatures: bool,
}

impl Default for GlyphRun {
    fn default() -> Self {
        Self::new(0)
    }
}

impl GlyphRun {
    pub fn new(glyph_count: usize) -> Self {
        Self {
            font: None,
            size: 0.0,
            line_height: 0.0,
            letter_spacing: 0.0,
            glyphs: vec![0; glyph_count],
            text_indices: vec![0; glyph_count],
            cluster_texts: Vec::new(),
            cluster_leaders: Vec::new(),
            cluster_leader_flags: Vec::new(),
            advances: vec![0.0; glyph_count],
            xpos: vec![0.0; glyph_count + 1],
            offsets: vec![Vec2D::default(); glyph_count],
            breaks: Vec::new(),
            style_id: 0,
            level: 0,
            joiners: Vec::new(),
            css_tabs: Vec::new(),
            shape_at_size: false,
            disable_ligatures: false,
        }
    }

    pub fn from_arrays(
        glyphs: Vec<GlyphId>,
        text_indices: Vec<u32>,
        advances: Vec<f32>,
        xpos: Vec<f32>,
        offsets: Vec<Vec2D>,
    ) -> Self {
        Self {
            font: None,
            size: 0.0,
            line_height: 0.0,
            letter_spacing: 0.0,
            glyphs,
            text_indices,
            cluster_texts: Vec::new(),
            cluster_leaders: Vec::new(),
            cluster_leader_flags: Vec::new(),
            advances,
            xpos,
            offsets,
            breaks: Vec::new(),
            style_id: 0,
            level: 0,
            joiners: Vec::new(),
            css_tabs: Vec::new(),
            shape_at_size: false,
            disable_ligatures: false,
        }
    }

    /// Heap bytes the run's per-glyph tables occupy (their capacity), and
    /// the cluster text it retains for host-picture fonts. The font is
    /// shared and not counted.
    pub fn heap_bytes(&self) -> usize {
        let clusters = self.cluster_texts.iter().fold(0usize, |bytes, text| {
            bytes.saturating_add(std::mem::size_of_val::<[Unichar]>(text))
        });
        [
            vec_bytes(&self.glyphs),
            vec_bytes(&self.text_indices),
            vec_bytes(&self.cluster_texts),
            clusters,
            vec_bytes(&self.cluster_leaders),
            vec_bytes(&self.cluster_leader_flags),
            vec_bytes(&self.advances),
            vec_bytes(&self.xpos),
            vec_bytes(&self.offsets),
            vec_bytes(&self.breaks),
            vec_bytes(&self.joiners),
            vec_bytes(&self.css_tabs),
        ]
        .into_iter()
        .fold(0, usize::saturating_add)
    }

    /// What [`Self::heap_bytes`] reads for a copy of this run: each cloned
    /// vector holds exactly its elements.
    pub fn copied_heap_bytes(&self) -> usize {
        let clusters = self.cluster_texts.iter().fold(0usize, |bytes, text| {
            bytes.saturating_add(std::mem::size_of_val::<[Unichar]>(text))
        });
        [
            copied_vec_bytes(&self.glyphs),
            copied_vec_bytes(&self.text_indices),
            copied_vec_bytes(&self.cluster_texts),
            clusters,
            copied_vec_bytes(&self.cluster_leaders),
            copied_vec_bytes(&self.cluster_leader_flags),
            copied_vec_bytes(&self.advances),
            copied_vec_bytes(&self.xpos),
            copied_vec_bytes(&self.offsets),
            copied_vec_bytes(&self.breaks),
            copied_vec_bytes(&self.joiners),
            copied_vec_bytes(&self.css_tabs),
        ]
        .into_iter()
        .fold(0, usize::saturating_add)
    }

    pub fn cluster_text(&self, glyph_index: usize) -> &[Unichar] {
        self.cluster_texts
            .get(glyph_index)
            .map_or(&[], AsRef::as_ref)
    }

    /// Share shaped text with retained draw commands. Native-only runs share
    /// one empty allocation instead of allocating an empty Arc per glyph.
    pub fn cluster_text_arc(&self, glyph_index: usize) -> Arc<[Unichar]> {
        static EMPTY: std::sync::OnceLock<Arc<[Unichar]>> = std::sync::OnceLock::new();
        self.cluster_texts
            .get(glyph_index)
            .cloned()
            .unwrap_or_else(|| EMPTY.get_or_init(|| Arc::from([])).clone())
    }

    /// Cluster pictures replace this font's whole cluster; glyph pictures
    /// replace only their own glyph. Advances and metrics are unchanged.
    pub fn is_css_tab(&self, index: usize) -> bool {
        self.css_tabs.binary_search(&index).is_ok()
    }
    pub fn glyph_render_kind(&self, index: usize) -> GlyphRenderKind {
        if self.is_css_tab(index) {
            return GlyphRenderKind::Suppressed;
        }
        let font = self.font.as_ref().expect("shaped run retains its font");
        if font.host_picture_scope() == Some(HostPictureScope::Glyph) {
            return if font.is_color_glyph_with_text(self.glyphs[index], self.cluster_text(index)) {
                GlyphRenderKind::Color
            } else {
                GlyphRenderKind::Outline
            };
        }
        if let Some(&leader) = self.cluster_leaders.get(index) {
            if font
                .host_picture_layer(leader, self.cluster_text(index))
                .is_some()
            {
                return if self.cluster_leader_flags[index] {
                    GlyphRenderKind::Color
                } else {
                    GlyphRenderKind::Suppressed
                };
            }
        }
        if font.is_color_glyph(self.glyphs[index]) {
            GlyphRenderKind::Color
        } else {
            GlyphRenderKind::Outline
        }
    }

    pub fn dir(&self) -> TextDirection {
        if self.level & 1 != 0 {
            TextDirection::Rtl
        } else {
            TextDirection::Ltr
        }
    }
}

#[derive(Clone)]
pub struct OrderedLine {
    start_logical: Option<usize>,
    end_logical: Option<usize>,
    start_glyph_index: u32,
    end_glyph_index: u32,
    runs: Vec<OrderedRun>,
    glyph_line: GlyphLine,
    start_x: f32,
    y: f32,
    css_line_box: bool,
}

#[derive(Clone)]
struct OrderedRun {
    run: GlyphRun,
    logical_index: Option<usize>,
    /// Authored paragraph codepoint index where truncation occurred for a
    /// synthetic ellipsis run (`logical_index.is_none()`). Kept separate from
    /// `run.text_indices` so consumers never confuse buffer-local `"..."`
    /// offsets with authored paragraph offsets or pressable hit ranges.
    ellipsis_source_text_index: Option<u32>,
}

impl OrderedLine {
    /// Heap bytes the line's copied runs occupy.
    pub fn heap_bytes(&self) -> usize {
        self.runs.iter().fold(vec_bytes(&self.runs), |bytes, run| {
            bytes.saturating_add(run.run.heap_bytes())
        })
    }
    /// The most [`Self::heap_bytes`] the line [`Self::new`] builds for
    /// `line` of `paragraph` holds, known before it is built: a copy of each
    /// run the line touches, in the vector those copies are pushed into.
    /// An ellipsis line also builds the ellipsis run, which this does not
    /// count.
    pub fn heap_bytes_bound(paragraph: &Paragraph, line: &GlyphLine) -> usize {
        let runs = paragraph
            .runs
            .get(line.start_run_index as usize..=line.end_run_index as usize)
            .unwrap_or_default();
        runs.iter().fold(
            std::mem::size_of::<OrderedRun>()
                .saturating_mul(pushed_capacity::<OrderedRun>(runs.len())),
            |bytes, run| bytes.saturating_add(run.copied_heap_bytes()),
        )
    }
    pub fn new(
        paragraph: &Paragraph,
        line: &GlyphLine,
        line_width: f32,
        align: TextAlign,
        want_ellipsis: bool,
        is_ellipsis_line_last: bool,
        ellipsis_run: &mut GlyphRun,
        y: f32,
    ) -> Self {
        let mut result = Self {
            start_logical: None,
            end_logical: None,
            start_glyph_index: line.start_glyph_index,
            end_glyph_index: line.end_glyph_index,
            runs: Vec::new(),
            glyph_line: line.clone(),
            start_x: line.start_x,
            y,
            css_line_box: false,
        };
        let mut logical_runs = Vec::new();

        let ellipsized_width = if want_ellipsis {
            result.build_ellipsis_runs(
                &mut logical_runs,
                paragraph,
                line,
                line_width,
                is_ellipsis_line_last,
                ellipsis_run,
            )
        } else {
            -1.0
        };
        if ellipsized_width >= 0.0 {
            let full_width = paragraph.runs[line.end_run_index as usize].xpos
                [line.end_glyph_index as usize]
                - paragraph.runs[line.start_run_index as usize].xpos
                    [line.start_glyph_index as usize];
            match align {
                TextAlign::Right => result.start_x += full_width - ellipsized_width,
                TextAlign::Center => result.start_x += (full_width - ellipsized_width) / 2.0,
                _ => {}
            }
        } else {
            for i in line.start_run_index..line.end_run_index + 1 {
                logical_runs.push(OrderedRun {
                    run: paragraph.runs[i as usize].clone(),
                    logical_index: Some(i as usize),
                    ellipsis_source_text_index: None,
                });
            }
            if !logical_runs.is_empty() {
                result.start_logical = logical_runs[0].logical_index;
                result.end_logical = logical_runs[logical_runs.len() - 1].logical_index;
            }
        }

        let mut max_level = 0;
        for run in &logical_runs {
            let level = run.run.level;
            if level > max_level {
                max_level = level;
            }
        }
        for new_level in (1..=max_level).rev() {
            let mut start = logical_runs.len() as i32 - 1;
            while start >= 0 {
                if logical_runs[start as usize].run.level >= new_level {
                    let mut count = 1;
                    while start > 0 && logical_runs[start as usize - 1].run.level >= new_level {
                        start -= 1;
                        count += 1;
                    }
                    reverse_runs(&mut logical_runs[start as usize..start as usize + count]);
                }
                start -= 1;
            }
        }
        result.runs = logical_runs;
        result
    }

    pub fn start_x(&self) -> f32 {
        self.start_x
    }

    pub fn start_logical(&self) -> Option<usize> {
        self.start_logical
    }

    pub fn end_logical(&self) -> Option<usize> {
        self.end_logical
    }

    pub fn runs(&self) -> impl ExactSizeIterator<Item = &GlyphRun> {
        self.runs.iter().map(|run| &run.run)
    }

    pub fn begin(&self) -> GlyphItr<'_> {
        let mut iterator = GlyphItr {
            line: self,
            run_index: 0,
            glyph_index: self.start_glyph_index(0),
        };
        iterator.try_advance_run();
        iterator
    }

    pub fn end(&self) -> GlyphItr<'_> {
        let run_index = if self.runs.is_empty() {
            0
        } else {
            self.runs.len() - 1
        };
        GlyphItr {
            line: self,
            run_index,
            glyph_index: self.end_glyph_index(run_index),
        }
    }

    pub fn glyph_line(&self) -> &GlyphLine {
        &self.glyph_line
    }

    pub fn y(&self) -> f32 {
        self.y
    }

    pub fn with_css_line_box(mut self, enabled: bool) -> Self {
        self.css_line_box = enabled;
        self
    }

    pub fn run_vertical_bounds(&self, run: &GlyphRun) -> (f32, f32) {
        if self.css_line_box {
            let top = self.y - self.glyph_line.baseline + self.glyph_line.top;
            (top, self.bottom())
        } else {
            let font = run.font.as_ref().expect("shaped text retains its font");
            (
                self.y + font.ascent(run.size),
                self.y + font.descent(run.size),
            )
        }
    }

    pub fn bottom(&self) -> f32 {
        self.y - self.glyph_line().baseline + self.glyph_line().bottom
    }

    pub fn is_empty(&self) -> bool {
        self.begin() == self.end()
    }

    pub fn empty_line_code_point_index(&self) -> Option<u32> {
        if !self.is_empty() {
            return None;
        }
        let logical = self.start_logical?;
        let run = &self
            .runs
            .iter()
            .find(|run| run.logical_index == Some(logical))?
            .run;
        run.text_indices
            .get(self.start_glyph_index as usize)
            .copied()
    }

    pub fn first_code_point_index(&self, glyph_lookup: &GlyphLookup) -> u32 {
        if let Some(index) = self.empty_line_code_point_index() {
            return index.min(glyph_lookup.last_code_point_index().wrapping_sub(1));
        }
        let index = self.begin();
        let glyph_index = index.glyph_index();
        let run = index.run();
        let mut first = run.text_indices[glyph_index as usize];
        if run.dir() == TextDirection::Rtl {
            first += glyph_lookup.count(run.text_indices[glyph_index as usize]);
        }
        first.min(glyph_lookup.last_code_point_index().wrapping_sub(1))
    }

    pub fn last_code_point_index(&self, glyph_lookup: &GlyphLookup) -> u32 {
        if let Some(index) = self.empty_line_code_point_index() {
            return index.min(glyph_lookup.last_code_point_index().wrapping_sub(1));
        }
        let mut index = self.begin();
        let mut last_index = index;
        while index != self.end() {
            last_index = index;
            index.advance();
        }
        let glyph_index = last_index.glyph_index();
        let run = last_index.run();
        let mut last = run.text_indices[glyph_index as usize];
        if run.dir() == TextDirection::Ltr {
            last += glyph_lookup.count(run.text_indices[glyph_index as usize]);
        }
        last.min(glyph_lookup.last_code_point_index().wrapping_sub(1))
    }

    pub fn contains_code_point_index(
        &self,
        glyph_lookup: &GlyphLookup,
        code_point_index: u32,
    ) -> bool {
        code_point_index >= self.first_code_point_index(glyph_lookup)
            && code_point_index <= self.last_code_point_index(glyph_lookup)
    }

    pub fn last_run(&self) -> &GlyphRun {
        &self.runs[self.runs.len() - 1].run
    }

    pub fn start_glyph_index(&self, run_index: usize) -> u32 {
        let ordered = &self.runs[run_index];
        let run = &ordered.run;
        match run.dir() {
            TextDirection::Ltr => {
                if self.start_logical == ordered.logical_index {
                    self.start_glyph_index
                } else {
                    0
                }
            }
            TextDirection::Rtl => (if self.end_logical == ordered.logical_index {
                self.end_glyph_index
            } else {
                run.glyphs.len() as u32
            })
            .wrapping_sub(1),
        }
    }

    pub fn end_glyph_index(&self, run_index: usize) -> u32 {
        let ordered = &self.runs[run_index];
        let run = &ordered.run;
        match run.dir() {
            TextDirection::Ltr => {
                if self.end_logical == ordered.logical_index {
                    self.end_glyph_index
                } else {
                    run.glyphs.len() as u32
                }
            }
            TextDirection::Rtl => (if self.start_logical == ordered.logical_index {
                self.start_glyph_index
            } else {
                0
            })
            .wrapping_sub(1),
        }
    }

    fn build_ellipsis_runs(
        &mut self,
        logical_runs: &mut Vec<OrderedRun>,
        paragraph: &Paragraph,
        line: &GlyphLine,
        line_width: f32,
        is_ellipsis_line_last: bool,
        stored_ellipsis_run: &mut GlyphRun,
    ) -> f32 {
        let mut x = 0.0;
        let glyph_runs = &paragraph.runs;
        let mut start_glyph_index = line.start_glyph_index;
        if is_ellipsis_line_last {
            let mut fits = true;
            'measured: for i in line.start_run_index..line.end_run_index + 1 {
                let run = &glyph_runs[i as usize];
                let end_glyph_index = if i == line.end_run_index {
                    line.end_glyph_index
                } else {
                    run.glyphs.len() as u32
                };
                for j in start_glyph_index..end_glyph_index {
                    x += run.advances[j as usize];
                    if x > line_width {
                        fits = false;
                        break 'measured;
                    }
                }
                start_glyph_index = 0;
            }
            if fits {
                return -1.0;
            }
        }

        let ellipsis_code_points = vec![b'.' as Unichar, b'.' as Unichar, b'.' as Unichar];
        let mut ellipsis_font: Option<FontRef> = None;
        let mut ellipsis_font_size = 0.0;
        let mut ellipsis_run = GlyphRun::new(0);
        let mut ellipsis_width = 0.0;
        let mut ellipsis_overflowed = false;
        start_glyph_index = line.start_glyph_index;
        x = 0.0;

        for i in line.start_run_index..line.end_run_index + 1 {
            let run = &glyph_runs[i as usize];
            let fonts_differ = match (&run.font, &ellipsis_font) {
                (Some(left), Some(right)) => !Arc::ptr_eq(left, right),
                (None, None) => false,
                _ => true,
            };
            if fonts_differ || run.size != ellipsis_font_size {
                ellipsis_font = run.font.clone();
                ellipsis_font_size = run.size;
                let ellipsis_runs = [TextRun {
                    font: ellipsis_font.clone(),
                    size: ellipsis_font_size,
                    line_height: run.line_height,
                    letter_spacing: run.letter_spacing,
                    unichar_count: ellipsis_code_points.len() as u32,
                    script: 0,
                    style_id: run.style_id,
                    level: 0,
                    shape_at_size: run.shape_at_size,
                    disable_ligatures: run.disable_ligatures,
                }];
                let next_shape = ellipsis_font.as_ref().unwrap().shape_text(
                    &ellipsis_code_points,
                    &ellipsis_runs,
                    i32::from(paragraph.level & 1),
                );
                let next_run = &next_shape[0].runs[0];
                let mut next_width = 0.0;
                for advance in &next_run.advances {
                    next_width += *advance;
                }
                if ellipsis_run.font.is_none() || x + next_width <= line_width {
                    ellipsis_width = next_width;
                    ellipsis_run = next_run.clone();
                }
            } else if ellipsis_run.font.is_some() && x + ellipsis_width <= line_width {
                ellipsis_run.style_id = run.style_id;
            }

            let end_glyph_index = if i == line.end_run_index {
                line.end_glyph_index
            } else {
                run.glyphs.len() as u32
            };
            for j in start_glyph_index..end_glyph_index {
                let advance = run.advances[j as usize];
                if x + advance + ellipsis_width > line_width {
                    self.end_glyph_index = j;
                    ellipsis_overflowed = true;
                    break;
                }
                x += advance;
            }
            start_glyph_index = 0;
            logical_runs.push(OrderedRun {
                run: run.clone(),
                logical_index: Some(i as usize),
                ellipsis_source_text_index: None,
            });
            self.end_logical = Some(i as usize);

            if ellipsis_overflowed && ellipsis_run.font.is_some() {
                let source_cp = run
                    .text_indices
                    .get(self.end_glyph_index as usize)
                    .or_else(|| run.text_indices.last())
                    .copied()
                    .or_else(|| {
                        (line.start_run_index..=i)
                            .rev()
                            .find_map(|ri| glyph_runs[ri as usize].text_indices.last().copied())
                    });
                *stored_ellipsis_run = ellipsis_run.clone();
                logical_runs.push(OrderedRun {
                    run: stored_ellipsis_run.clone(),
                    logical_index: None,
                    ellipsis_source_text_index: source_cp,
                });
                break;
            }
        }

        if !ellipsis_overflowed && ellipsis_run.font.is_some() {
            let last_run = &glyph_runs[line.end_run_index as usize];
            let last_gi = line.end_glyph_index.saturating_sub(1) as usize;
            let source_cp = last_run
                .text_indices
                .get(last_gi)
                .or_else(|| last_run.text_indices.last())
                .copied()
                .or_else(|| {
                    (line.start_run_index..=line.end_run_index)
                        .rev()
                        .find_map(|ri| glyph_runs[ri as usize].text_indices.last().copied())
                });
            *stored_ellipsis_run = ellipsis_run;
            logical_runs.push(OrderedRun {
                run: stored_ellipsis_run.clone(),
                logical_index: None,
                ellipsis_source_text_index: source_cp,
            });
        }
        self.start_logical = logical_runs[0].logical_index;
        x + ellipsis_width
    }
}

fn reverse_runs(runs: &mut [OrderedRun]) {
    let half_count = runs.len() / 2;
    let final_index = runs.len() - 1;
    for index in 0..half_count {
        let tie_index = final_index - index;
        runs.swap(index, tie_index);
    }
}

#[derive(Clone, Copy)]
pub struct GlyphItr<'a> {
    line: &'a OrderedLine,
    run_index: usize,
    glyph_index: u32,
}

impl PartialEq for GlyphItr<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.run_index == other.run_index && self.glyph_index == other.glyph_index
    }
}

impl<'a> GlyphItr<'a> {
    pub fn try_advance_run(&mut self) {
        loop {
            if self.glyph_index == self.line.end_glyph_index(self.run_index)
                && self.run_index + 1 < self.line.runs.len()
            {
                self.run_index += 1;
                self.glyph_index = self.line.start_glyph_index(self.run_index);
            } else {
                break;
            }
        }
    }

    pub fn advance(&mut self) {
        let run = self.run();
        self.glyph_index = if run.dir() == TextDirection::Ltr {
            self.glyph_index + 1
        } else {
            self.glyph_index.wrapping_sub(1)
        };
        self.try_advance_run();
    }

    pub fn run(&self) -> &'a GlyphRun {
        &self.line.runs[self.run_index].run
    }

    pub fn glyph_index(&self) -> u32 {
        self.glyph_index
    }

    /// Returns `true` when the iterator currently points at a synthetic ellipsis run
    /// rather than an authored paragraph run.
    pub fn is_ellipsis(&self) -> bool {
        self.line.runs[self.run_index].logical_index.is_none()
    }

    /// For a synthetic ellipsis run, returns the authored paragraph codepoint index
    /// where truncation occurred (or `None` for non-ellipsis runs).
    pub fn ellipsis_source_text_index(&self) -> Option<u32> {
        self.line.runs[self.run_index].ellipsis_source_text_index
    }
}

pub struct GlyphItrIterator<'a> {
    current: GlyphItr<'a>,
    end: GlyphItr<'a>,
}

impl<'a> Iterator for GlyphItrIterator<'a> {
    type Item = (&'a GlyphRun, u32);

    fn next(&mut self) -> Option<Self::Item> {
        if self.current == self.end {
            return None;
        }
        let run = self.current.run();
        let glyph_index = self.current.glyph_index();
        self.current.advance();
        Some((run, glyph_index))
    }
}

impl<'a> IntoIterator for &'a OrderedLine {
    type Item = (&'a GlyphRun, u32);
    type IntoIter = GlyphItrIterator<'a>;

    fn into_iter(self) -> Self::IntoIter {
        GlyphItrIterator {
            current: self.begin(),
            end: self.end(),
        }
    }
}
