//! Flat pools for rich text shaping, single-shape multi-width-probe Taffy
//! measurement, and O(dirty) glyph outline construction (`TextTable`).
//!
//! Key optimization over `mechanical_port`:
//! - HarfRust shaping (`Font::shape`) runs **once** per text change (`shape_dirty`),
//!   and the shaped `Vec<Paragraph>` stays resident on `TextEntry`.
//! - When Taffy probes a `Text` leaf across multiple candidate widths
//!   (`min-content`, `max-content`, `final`), `measure_for_taffy` runs pure
//!   arithmetic `GlyphLine::break_lines_with_word_break` over the already-shaped
//!   paragraphs — **zero** repeated HarfRust calls.
//! - Per-style GPU `RenderPath`s are reused in place (`rewind()` + `add_raw_path`)
//!   and rebuilt strictly in `O(dirty)`.

use crate::compact_map::{CompactStringU32Map, CompactU64HashMap};

use nux_kernels::math::{aabb::Aabb, mat2d::Mat2D, raw_path::RawPath, vec2d::Vec2D};
use nux_kernels::text::glyph_lookup::GlyphLookup;
use nux_kernels::text::text_engine::{
    Coord, Feature, FontRef, GlyphLine, GlyphRenderKind, GlyphRun, OrderedLine, Paragraph,
    TextAlign, TextDirection, TextOrigin, TextOverflow, TextRun, TextSizing, TextWordBreak,
    TextWrap, Unichar, VerticalTextAlign,
};
use nux_render_api::{Factory, FillRule, PaintGlyphMeta, RenderPath};
use taffy::prelude::{AvailableSpace, Size};

use crate::id::{NodeIdx, PaintId, TextId, TextRunId, TextStyleId};
use crate::nxcb::BorrowedValue;
use crate::tree::{NodeKind, TreeTable};

/// Schema type keys for text objects.
pub const TYPE_TEXT: u16 = 134;
pub const TYPE_TEXT_RUN: u16 = 135;
pub const TYPE_TEXT_STYLE_AXIS: u16 = 144;
pub const TYPE_TEXT_STYLE_FEATURE: u16 = 164;
pub const TYPE_TEXT_STYLE: u16 = 573;
pub const TYPE_TEXT_STYLE_DECORATION: u16 = 60002;

/// Schema property keys for `Text` (134).
pub const PROP_TEXT_ALIGN: u16 = 281;
pub const PROP_TEXT_SIZING: u16 = 284;
pub const PROP_TEXT_WIDTH: u16 = 285;
pub const PROP_TEXT_HEIGHT: u16 = 286;
pub const PROP_TEXT_OVERFLOW: u16 = 287;
pub const PROP_TEXT_ORIGIN_X: u16 = 366;
pub const PROP_TEXT_ORIGIN_Y: u16 = 367;
pub const PROP_TEXT_PARAGRAPH_SPACING: u16 = 371;
pub const PROP_TEXT_ORIGIN: u16 = 377;
pub const PROP_TEXT_WORD_BREAK: u16 = 446;
pub const PROP_TEXT_WRAP: u16 = 683;
pub const PROP_TEXT_VERTICAL_ALIGN: u16 = 685;

/// Schema property keys for `TextValueRun` (135).
pub const PROP_TEXT_RUN_TEXT: u16 = 268;
pub const PROP_TEXT_RUN_STYLE_ID: u16 = 272;
pub const PROP_TEXT_RUN_PRESSABLE: u16 = 60050;

/// Schema property keys for `TextStyleDecoration` (60002).
pub const PROP_TEXT_DECORATION_LINE: u16 = 60022;

/// Schema property keys for `TextStyle` (573).
pub const PROP_TEXT_STYLE_FONT_SIZE: u16 = 274;
pub const PROP_TEXT_STYLE_FONT_ASSET_ID: u16 = 279;
pub const PROP_TEXT_STYLE_LINE_HEIGHT: u16 = 370;
pub const PROP_TEXT_STYLE_LETTER_SPACING: u16 = 390;

/// Schema property keys for `TextStyleAxis` (144) and `TextStyleFeature` (164).
pub const PROP_TEXT_AXIS_VALUE: u16 = 288;
pub const PROP_TEXT_AXIS_TAG: u16 = 289;
pub const PROP_TEXT_FEATURE_TAG: u16 = 356;
pub const PROP_TEXT_FEATURE_VALUE: u16 = 357;

/// Schema type/property keys for `TextStyleCssText` (61005).
pub const TYPE_TEXT_CSS_TEXT: u16 = 61005;
pub const PROP_TEXT_TRANSFORM: u16 = 61104;
pub const PROP_WHITE_SPACE: u16 = 61105;

/// Schema type/property keys for `TextModifierGroup` (159) and `TextModifierRange` (158).
pub const TYPE_TEXT_MODIFIER_RANGE: u16 = 158;
pub const TYPE_TEXT_MODIFIER_GROUP: u16 = 159;
pub const PROP_MOD_GROUP_FLAGS: u16 = 335;
pub const PROP_MOD_GROUP_ORIGIN_X: u16 = 328;
pub const PROP_MOD_GROUP_ORIGIN_Y: u16 = 329;
pub const PROP_MOD_GROUP_OPACITY: u16 = 324;
pub const PROP_MOD_GROUP_X: u16 = 322;
pub const PROP_MOD_GROUP_Y: u16 = 323;
pub const PROP_MOD_GROUP_ROTATION: u16 = 332;
pub const PROP_MOD_GROUP_SCALE_X: u16 = 330;
pub const PROP_MOD_GROUP_SCALE_Y: u16 = 331;
pub const PROP_MOD_RANGE_UNITS: u16 = 316;
pub const PROP_MOD_RANGE_FALLOFF_FROM: u16 = 317;
pub const PROP_MOD_RANGE_FALLOFF_TO: u16 = 318;
pub const PROP_MOD_RANGE_OFFSET: u16 = 319;
pub const PROP_MOD_RANGE_TYPE: u16 = 325;
pub const PROP_MOD_RANGE_MODE: u16 = 326;
pub const PROP_MOD_RANGE_MODIFY_FROM: u16 = 327;
pub const PROP_MOD_RANGE_CLAMP: u16 = 333;
pub const PROP_MOD_RANGE_STRENGTH: u16 = 334;
pub const PROP_MOD_RANGE_MODIFY_TO: u16 = 336;

const MOD_FLAG_TRANSLATION: u32 = 1 << 2;
const MOD_FLAG_SCALE: u32 = 1 << 4;
const MOD_FLAG_OPACITY: u32 = 1 << 5;
const MOD_FLAG_INVERT_OPACITY: u32 = 1 << 6;

#[derive(Clone, Debug)]
pub struct TextModifierRangeEntry {
    pub alive: bool,
    pub owner_group: u32,
    pub node: NodeIdx,
    pub units: u32,
    pub range_type: u32,
    pub mode: u32,
    pub modify_from: f32,
    pub modify_to: f32,
    pub falloff_from: f32,
    pub falloff_to: f32,
    pub offset: f32,
    pub strength: f32,
    pub clamp: bool,
}

#[derive(Clone, Debug)]
pub struct TextModifierGroupEntry {
    pub alive: bool,
    pub owner_text: TextId,
    pub node: NodeIdx,
    pub modifier_flags: u32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub opacity: f32,
    pub ranges: Vec<u32>,
}

/// Per-style (and optional per-opacity-bucket) GPU path buffer owned by a [`TextEntry`].
pub struct TextStylePath {
    pub style_id: TextStyleId,
    pub opacity_mod: f32,
    pub raw: RawPath,
    pub render_path: Option<Box<dyn RenderPath>>,
    pub has_glyphs: bool,
}

/// One laid-out outline glyph prepared for per-glyph `ShaderPaint` rendering.
pub struct GlyphPaintItem {
    /// Owning text style for per-glyph fallback painting if shader paint fails mid-batch.
    pub style_id: TextStyleId,
    /// Glyph outline path in text-local pixels.
    pub raw_path: RawPath,
    /// Per-glyph metadata uploaded to `NuxPaintMeta` (`glyph_box`, `glyph_index`,
    /// `glyph_count`, `line_index`, `index_in_line`, `run_index`).
    pub meta: PaintGlyphMeta,
    /// Opacity multiplier from any active `TextModifierGroup` (`1.0` by default).
    pub opacity_mod: f32,
}

/// Per-style underline / line-through decoration geometry in text-local pixels,
/// preserved when `ShaderPaint` replaces glyph fills.
pub struct TextDecorationPath {
    pub style_id: TextStyleId,
    pub raw_path: RawPath,
}

pub struct TextAxisEntry {
    pub alive: bool,
    pub owner_style: TextStyleId,
    pub node: NodeIdx,
    pub tag: u32,
    pub value: f32,
}

pub struct TextFeatureEntry {
    pub alive: bool,
    pub owner_style: TextStyleId,
    pub node: NodeIdx,
    pub tag: u32,
    pub value: u32,
}

pub struct TextStyleEntry {
    pub alive: bool,
    pub owner_text: TextId,
    pub node: NodeIdx,
    pub font_size: f32,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub font_asset_id: u32,
    /// Decoration bitmask from `TextStyleDecoration::line` (bit 0 = underline, bit 1 = line-through).
    pub decoration_line: u32,
    /// CSS `text-transform` (`0=none, 1=uppercase, 2=lowercase, 3=capitalize`).
    pub text_transform: u32,
    /// CSS `white-space` (`0=normal, 1=pre, 2=nowrap, 3=pre-line, 4=pre-wrap`).
    pub white_space: u32,
    pub has_css_text: bool,
    pub paints: Vec<PaintId>,
    pub axes: Vec<u32>,
    pub features: Vec<u32>,
    font_options_dirty: bool,
    resolved_font: Option<FontRef>,
}

pub struct TextRunEntry {
    pub alive: bool,
    pub owner_text: TextId,
    pub node: NodeIdx,
    pub style_id: TextStyleId,
    pub text: String,
    pub pressable: bool,
}

/// Ephemeral shaped preview for [`TextEntry::reveal_before_text`].
///
/// Leaves [`TextEntry`]'s authored `paragraphs`, `lines`, `bounds`, `codepoints`,
/// `glyph_lookup`, and Taffy layout 100% untouched (zero reflow).
struct RevealBeforeShaped {
    codepoints: Vec<Unichar>,
    paragraphs: Vec<Paragraph>,
    glyph_lookup: GlyphLookup,
    lines: Vec<Vec<GlyphLine>>,
    bounds: Aabb,
    last_wrap_width: f32,
    align_width_bits: u32,
    style_id: TextStyleId,
    run_codepoint_ranges: Vec<(u32, u32, u32)>,
}

pub struct TextEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub align: TextAlign,
    pub sizing: TextSizing,
    pub overflow: TextOverflow,
    pub wrap: TextWrap,
    pub word_break: TextWordBreak,
    pub origin: TextOrigin,
    pub vertical_align: VerticalTextAlign,
    pub width: f32,
    pub height: f32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub paragraph_spacing: f32,
    /// Solved layout dimensions written back by `LayoutTable` (NaN when not in layout).
    pub layout_width: f32,
    pub layout_height: f32,
    /// Whether this text is owned by a CSS layout box (uses CSS line-box metrics & `shape_at_size`).
    pub css_owned: bool,
    /// Disable OpenType ligatures so per-glyph `ShaderPaint` receives distinct glyph indices.
    pub separate_glyphs: bool,
    css_strut: Option<TextRun>,
    pub styles: Vec<TextStyleId>,
    pub runs: Vec<TextRunId>,
    pub modifier_groups: Vec<u32>,
    /// HarfRust shaped paragraphs — invalidated ONLY when text/font/style/axes change.
    shape_dirty: bool,
    codepoints: Vec<Unichar>,
    /// Authored displayed-scalar offset (counting ALL alive runs with alive styles
    /// after CSS `text-transform` / `white-space`, even if an earlier run's font is
    /// not loaded yet) for each shaped codepoint in `codepoints`.
    codepoint_display_offsets: Vec<usize>,
    /// Display string after CSS `text-transform` and `white-space` processing.
    display_text: String,
    /// Whether any style on this text disables line wrapping via CSS `white-space: nowrap`.
    css_nowrap: bool,
    paragraphs: Vec<Paragraph>,
    glyph_lookup: GlyphLookup,
    /// Cached line-breaking result for `last_wrap_width`.
    last_wrap_width: f32,
    lines: Vec<Vec<GlyphLine>>,
    pub bounds: Aabb,
    /// Per-style GPU paths rebuilt in O(dirty).
    paths_dirty: bool,
    queued: bool,
    pub render_styles: Vec<TextStylePath>,
    /// Codepoint ranges for authored runs `(start_cp, end_cp, run_index)`.
    run_codepoint_ranges: Vec<(u32, u32, u32)>,
    /// Lazily built per-glyph paint records (populated only for texts with `ShaderPaint`).
    glyph_paint_items: Vec<GlyphPaintItem>,
    /// Lazily built per-style decoration paths (underline/strikethrough) for `ShaderPaint` texts.
    decoration_paths: Vec<TextDecorationPath>,
    glyph_paint_items_dirty: bool,
    /// Codepoint ranges for pressable runs `(start_cp, end_cp, run_node)`.
    pressable_run_ranges: Vec<(u32, u32, NodeIdx)>,
    /// Local-space hit boxes for pressable `TextValueRun`s rebuilt during `rebuild_dirty`.
    pub pressable_run_bounds: Vec<(NodeIdx, Aabb)>,
    /// Ephemeral paint-only reveal limit in displayed Unicode scalars (`entry.codepoints`
    /// after CSS `text-transform` / `white-space`). Never mutates shaping or Taffy layout.
    reveal_char_limit: Option<usize>,
    /// Ephemeral paint-only pre-edit string painted inside the reserved `after` layout box.
    /// Never mutates `TextValueRun::text`, `shape_dirty`, or Taffy layout.
    reveal_before_text: Option<String>,
    /// Cached ephemeral shaping/line-breaking for `reveal_before_text`.
    reveal_before_shaped: Option<RevealBeforeShaped>,
}

impl TextEntry {
    /// Returns `true` while GPU/raw glyph paths have not yet been rebuilt for the
    /// current shaped text state.
    #[inline]
    pub(crate) fn is_paths_dirty(&self) -> bool {
        self.paths_dirty
    }
}

/// Shared displayed-scalar-to-shaped-glyph cutoff helper backed by [`GlyphLookup`].
///
/// Counts **displayed** Unicode scalar values in `codepoints` (after CSS
/// `text-transform` / `white-space` processing). Every shaped glyph whose
/// cluster's starting displayed scalar index is `< visible_chars` is revealed,
/// so entering a ligature (`"fi"`, `"office"`) or combining sequence
/// (`"cafe\u{0301}"`) reveals the entire cluster immediately on its first
/// scalar while subsequent scalars inside the same cluster clamp cleanly to
/// that cluster's trailing edge without ever overshooting.
fn scalar_limit_to_shaped_glyph_cutoff_parts(
    codepoints: &[Unichar],
    display_offsets: Option<&[usize]>,
    glyph_lookup: &GlyphLookup,
    visible_chars: usize,
) -> usize {
    if visible_chars == 0 || codepoints.is_empty() || glyph_lookup.empty() {
        return 0;
    }
    let shaped_visible = match display_offsets {
        Some(offsets) if offsets.len() == codepoints.len() => {
            offsets.partition_point(|&off| off < visible_chars)
        }
        _ => visible_chars.min(codepoints.len()),
    };
    if shaped_visible == 0 {
        return 0;
    }
    let last_scalar = shaped_visible.saturating_sub(1);
    if last_scalar >= glyph_lookup.size() {
        return 0;
    }
    let last_glyph = glyph_lookup.get(last_scalar as u32);
    if last_glyph == u32::MAX {
        return 0;
    }
    (last_glyph as usize).saturating_add(1)
}

/// Shared displayed-scalar-to-shaped-glyph cutoff for a [`TextEntry`], reading
/// the active preview snapshot when `reveal_before_text` is set so painting,
/// `displayed_len`, and `reveal_caret_rect` stay 1-to-1 consistent.
pub(crate) fn scalar_limit_to_shaped_glyph_cutoff(
    entry: &TextEntry,
    visible_chars: usize,
) -> usize {
    if entry.reveal_before_text.is_some() {
        let Some(before) = entry.reveal_before_shaped.as_ref() else {
            return 0;
        };
        scalar_limit_to_shaped_glyph_cutoff_parts(
            &before.codepoints,
            None,
            &before.glyph_lookup,
            visible_chars,
        )
    } else {
        scalar_limit_to_shaped_glyph_cutoff_parts(
            &entry.codepoints,
            Some(&entry.codepoint_display_offsets),
            &entry.glyph_lookup,
            visible_chars,
        )
    }
}

/// Whether the next visible line after `(pidx, lidx)` — either in the same
/// paragraph or in a subsequent non-empty paragraph after a hard line break —
/// exceeds `box_height`.
fn next_line_clips_height(
    active_lines: &[Vec<GlyphLine>],
    pidx: usize,
    lidx: usize,
    y: f32,
    paragraph_spacing: f32,
    box_height: f32,
) -> bool {
    if let Some(next_in_para) = active_lines
        .get(pidx)
        .and_then(|pl| pl.get(lidx.saturating_add(1)))
    {
        return y + next_in_para.bottom > box_height + 0.5;
    }
    let Some(cur_last) = active_lines.get(pidx).and_then(|pl| pl.last()) else {
        return false;
    };
    let mut next_y = y + cur_last.bottom + paragraph_spacing;
    for next_para in active_lines.get(pidx.saturating_add(1)..).unwrap_or(&[]) {
        if let Some(first_line) = next_para.first() {
            return next_y + first_line.bottom > box_height + 0.5;
        }
        next_y += paragraph_spacing;
    }
    false
}

#[inline]
fn glyph_cluster_end_index(glyph_lookup: &GlyphLookup, cp_opt: Option<u32>) -> Option<usize> {
    let cp = cp_opt?;
    if glyph_lookup.empty() || (cp as usize) >= glyph_lookup.size() {
        return None;
    }
    let idx = glyph_lookup.get(cp);
    if idx == u32::MAX {
        return None;
    }
    Some(idx as usize)
}

#[inline]
fn glyph_is_revealed(
    glyph_lookup: &GlyphLookup,
    cp_opt: Option<u32>,
    cutoff: Option<usize>,
) -> bool {
    let Some(limit) = cutoff else {
        return true;
    };
    if limit == 0 {
        return false;
    }
    glyph_cluster_end_index(glyph_lookup, cp_opt).is_some_and(|cluster_end| cluster_end < limit)
}

#[inline]
fn line_spacing_align_width(wrap_width: f32, fallback_width: f32) -> f32 {
    if wrap_width >= 0.0 {
        wrap_width
    } else {
        fallback_width
    }
}

/// Statistics returned by [`TextTable::rebuild_dirty`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextRebuildStats {
    pub texts_shaped: usize,
    pub texts_rebuilt: usize,
}

/// Flat pools for all text nodes, styles, runs, axes, features, and font assets.
pub struct TextTable {
    texts: Vec<TextEntry>,
    styles: Vec<TextStyleEntry>,
    runs: Vec<TextRunEntry>,
    axes: Vec<TextAxisEntry>,
    features: Vec<TextFeatureEntry>,
    modifier_groups: Vec<TextModifierGroupEntry>,
    modifier_ranges: Vec<TextModifierRangeEntry>,
    dirty_texts: Vec<TextId>,
    free_texts: Vec<TextId>,
    free_styles: Vec<TextStyleId>,
    free_runs: Vec<TextRunId>,
    free_axes: Vec<u32>,
    free_features: Vec<u32>,
    fonts: CompactU64HashMap<u32, FontRef>,
    font_names: CompactStringU32Map<u32>,
    default_font: Option<FontRef>,
}

impl TextTable {
    pub fn new() -> Self {
        Self {
            texts: Vec::new(),
            styles: Vec::new(),
            runs: Vec::new(),
            axes: Vec::new(),
            features: Vec::new(),
            modifier_groups: Vec::new(),
            modifier_ranges: Vec::new(),
            dirty_texts: Vec::new(),
            free_texts: Vec::new(),
            free_styles: Vec::new(),
            free_runs: Vec::new(),
            free_axes: Vec::new(),
            free_features: Vec::new(),
            fonts: CompactU64HashMap::new(),
            font_names: CompactStringU32Map::new(),
            default_font: None,
        }
    }

    /// Register a decoded font under `asset_id` (and mark all live texts using it dirty).
    pub fn register_font(&mut self, asset_id: u32, font: FontRef) {
        self.fonts.insert(asset_id, font);
        self.invalidate_all_fonts();
    }

    /// Register a decoded font under both `asset_id` and `name` so `NXCB`
    /// `BorrowedValue::Asset(name)` resolves directly to `asset_id`.
    pub fn register_named_font(&mut self, asset_id: u32, name: impl Into<String>, font: FontRef) {
        self.fonts.insert(asset_id, font);
        self.font_names.insert(name.into(), asset_id);
        self.invalidate_all_fonts();
    }

    /// Register a fallback/default font used when `font_asset_id` is 0 or not explicitly mapped.
    pub fn set_default_font(&mut self, font: FontRef) {
        self.default_font = Some(font);
        self.invalidate_all_fonts();
    }

    fn invalidate_all_fonts(&mut self) {
        for style in &mut self.styles {
            if style.alive {
                style.font_options_dirty = true;
                style.resolved_font = None;
            }
        }
        let ids: Vec<TextId> = self
            .texts
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.alive.then_some(TextId(i as u32)))
            .collect();
        for id in ids {
            self.mark_shape_dirty(id);
        }
    }

    #[inline]
    pub fn text(&self, id: TextId) -> Option<&TextEntry> {
        self.texts.get(id.as_usize()).filter(|t| t.alive)
    }

    #[inline]
    pub fn style(&self, id: TextStyleId) -> Option<&TextStyleEntry> {
        self.styles.get(id.as_usize()).filter(|s| s.alive)
    }

    #[inline]
    pub fn run(&self, id: TextRunId) -> Option<&TextRunEntry> {
        self.runs.get(id.as_usize()).filter(|r| r.alive)
    }

    #[inline]
    pub fn style_paints(&self, id: TextStyleId) -> &[PaintId] {
        self.style(id).map_or(&[], |s| &s.paints)
    }

    pub fn alloc_text(&mut self, node: NodeIdx) -> TextId {
        let id = if let Some(reused) = self.free_texts.pop() {
            if let Some(entry) = self.texts.get_mut(reused.as_usize()) {
                entry.alive = true;
                entry.node = node;
                entry.align = TextAlign::Left;
                entry.sizing = TextSizing::AutoWidth;
                entry.overflow = TextOverflow::Visible;
                entry.wrap = TextWrap::Wrap;
                entry.word_break = TextWordBreak::BreakWord;
                entry.origin = TextOrigin::Top;
                entry.vertical_align = VerticalTextAlign::Top;
                entry.width = 0.0;
                entry.height = 0.0;
                entry.origin_x = 0.0;
                entry.origin_y = 0.0;
                entry.paragraph_spacing = 0.0;
                entry.layout_width = f32::NAN;
                entry.layout_height = f32::NAN;
                entry.css_owned = false;
                entry.separate_glyphs = false;
                entry.css_strut = None;
                entry.styles.clear();
                entry.runs.clear();
                entry.modifier_groups.clear();
                entry.shape_dirty = true;
                entry.codepoints.clear();
                entry.codepoint_display_offsets.clear();
                entry.display_text.clear();
                entry.css_nowrap = false;
                entry.paragraphs.clear();
                entry.last_wrap_width = f32::NAN;
                entry.lines.clear();
                entry.bounds = Aabb::default();
                entry.paths_dirty = true;
                entry.queued = false;
                entry.render_styles.clear();
                entry.run_codepoint_ranges.clear();
                entry.glyph_paint_items.clear();
                entry.decoration_paths.clear();
                entry.glyph_paint_items_dirty = true;
                entry.pressable_run_ranges.clear();
                entry.pressable_run_bounds.clear();
                entry.reveal_char_limit = None;
                entry.reveal_before_text = None;
                entry.reveal_before_shaped = None;
            }
            reused
        } else {
            let id = TextId(self.texts.len() as u32);
            self.texts.push(TextEntry {
                alive: true,
                node,
                align: TextAlign::Left,
                sizing: TextSizing::AutoWidth,
                overflow: TextOverflow::Visible,
                wrap: TextWrap::Wrap,
                word_break: TextWordBreak::BreakWord,
                origin: TextOrigin::Top,
                vertical_align: VerticalTextAlign::Top,
                width: 0.0,
                height: 0.0,
                origin_x: 0.0,
                origin_y: 0.0,
                paragraph_spacing: 0.0,
                layout_width: f32::NAN,
                layout_height: f32::NAN,
                css_owned: false,
                separate_glyphs: false,
                css_strut: None,
                styles: Vec::new(),
                runs: Vec::new(),
                modifier_groups: Vec::new(),
                shape_dirty: true,
                codepoints: Vec::new(),
                codepoint_display_offsets: Vec::new(),
                display_text: String::new(),
                css_nowrap: false,
                paragraphs: Vec::new(),
                glyph_lookup: GlyphLookup::default(),
                last_wrap_width: f32::NAN,
                lines: Vec::new(),
                bounds: Aabb::default(),
                paths_dirty: true,
                queued: false,
                render_styles: Vec::new(),
                run_codepoint_ranges: Vec::new(),
                glyph_paint_items: Vec::new(),
                decoration_paths: Vec::new(),
                glyph_paint_items_dirty: true,
                pressable_run_ranges: Vec::new(),
                pressable_run_bounds: Vec::new(),
                reveal_char_limit: None,
                reveal_before_text: None,
                reveal_before_shaped: None,
            });
            id
        };
        self.mark_shape_dirty(id);
        id
    }

    pub fn alloc_style(&mut self, owner_text: TextId, node: NodeIdx) -> TextStyleId {
        let id = if let Some(reused) = self.free_styles.pop() {
            if let Some(entry) = self.styles.get_mut(reused.as_usize()) {
                entry.alive = true;
                entry.owner_text = owner_text;
                entry.node = node;
                entry.font_size = 12.0;
                entry.line_height = -1.0;
                entry.letter_spacing = 0.0;
                entry.font_asset_id = 0;
                entry.decoration_line = 0;
                entry.text_transform = 0;
                entry.white_space = 0;
                entry.has_css_text = false;
                entry.paints.clear();
                entry.axes.clear();
                entry.features.clear();
                entry.font_options_dirty = true;
                entry.resolved_font = None;
            }
            reused
        } else {
            let id = TextStyleId(self.styles.len() as u32);
            self.styles.push(TextStyleEntry {
                alive: true,
                owner_text,
                node,
                font_size: 12.0,
                line_height: -1.0,
                letter_spacing: 0.0,
                font_asset_id: 0,
                decoration_line: 0,
                text_transform: 0,
                white_space: 0,
                has_css_text: false,
                paints: Vec::new(),
                axes: Vec::new(),
                features: Vec::new(),
                font_options_dirty: true,
                resolved_font: None,
            });
            id
        };
        if let Some(text) = self.texts.get_mut(owner_text.as_usize())
            && text.alive
        {
            text.styles.push(id);
        }
        self.mark_shape_dirty(owner_text);
        id
    }

    pub fn alloc_run(&mut self, owner_text: TextId, node: NodeIdx) -> TextRunId {
        let default_style = self
            .texts
            .get(owner_text.as_usize())
            .and_then(|t| t.styles.first().copied())
            .unwrap_or(TextStyleId::NONE);
        let id = if let Some(reused) = self.free_runs.pop() {
            if let Some(entry) = self.runs.get_mut(reused.as_usize()) {
                entry.alive = true;
                entry.owner_text = owner_text;
                entry.node = node;
                entry.style_id = default_style;
                entry.text.clear();
                entry.pressable = false;
            }
            reused
        } else {
            let id = TextRunId(self.runs.len() as u32);
            self.runs.push(TextRunEntry {
                alive: true,
                owner_text,
                node,
                style_id: default_style,
                text: String::new(),
                pressable: false,
            });
            id
        };
        if let Some(text) = self.texts.get_mut(owner_text.as_usize())
            && text.alive
        {
            text.runs.push(id);
        }
        self.mark_shape_dirty(owner_text);
        id
    }

    pub fn alloc_axis(&mut self, owner_style: TextStyleId, node: NodeIdx) -> u32 {
        let id = if let Some(reused) = self.free_axes.pop() {
            if let Some(entry) = self.axes.get_mut(reused as usize) {
                entry.alive = true;
                entry.owner_style = owner_style;
                entry.node = node;
                entry.tag = 0;
                entry.value = 0.0;
            }
            reused
        } else {
            let id = self.axes.len() as u32;
            self.axes.push(TextAxisEntry {
                alive: true,
                owner_style,
                node,
                tag: 0,
                value: 0.0,
            });
            id
        };
        if let Some(style) = self.styles.get_mut(owner_style.as_usize())
            && style.alive
        {
            style.axes.push(id);
            style.font_options_dirty = true;
            let owner_text = style.owner_text;
            self.mark_shape_dirty(owner_text);
        }
        id
    }

    pub fn alloc_feature(&mut self, owner_style: TextStyleId, node: NodeIdx) -> u32 {
        let id = if let Some(reused) = self.free_features.pop() {
            if let Some(entry) = self.features.get_mut(reused as usize) {
                entry.alive = true;
                entry.owner_style = owner_style;
                entry.node = node;
                entry.tag = 0;
                entry.value = 0;
            }
            reused
        } else {
            let id = self.features.len() as u32;
            self.features.push(TextFeatureEntry {
                alive: true,
                owner_style,
                node,
                tag: 0,
                value: 0,
            });
            id
        };
        if let Some(style) = self.styles.get_mut(owner_style.as_usize())
            && style.alive
        {
            style.features.push(id);
            style.font_options_dirty = true;
            let owner_text = style.owner_text;
            self.mark_shape_dirty(owner_text);
        }
        id
    }

    pub fn attach_style_paint(&mut self, style_id: TextStyleId, paint_id: PaintId) {
        if let Some(style) = self.styles.get_mut(style_id.as_usize())
            && style.alive
        {
            style.paints.push(paint_id);
        }
    }

    pub fn detach_style_paint(&mut self, style_id: TextStyleId, paint_id: PaintId) {
        if let Some(style) = self.styles.get_mut(style_id.as_usize())
            && style.alive
        {
            style.paints.retain(|&p| p != paint_id);
        }
    }

    pub fn retire_text(&mut self, id: TextId) {
        if let Some(entry) = self.texts.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            entry.separate_glyphs = false;
            entry.styles.clear();
            entry.runs.clear();
            entry.codepoints.clear();
            entry.codepoint_display_offsets.clear();
            entry.paragraphs.clear();
            entry.lines.clear();
            entry.render_styles.clear();
            entry.run_codepoint_ranges.clear();
            entry.glyph_paint_items.clear();
            entry.decoration_paths.clear();
            entry.glyph_paint_items_dirty = true;
            entry.reveal_char_limit = None;
            entry.reveal_before_text = None;
            entry.reveal_before_shaped = None;
            entry.queued = false;
            self.free_texts.push(id);
        }
    }

    pub fn retire_style(&mut self, id: TextStyleId) {
        let owner = if let Some(entry) = self.styles.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            entry.paints.clear();
            entry.axes.clear();
            entry.features.clear();
            entry.resolved_font = None;
            let owner = entry.owner_text;
            self.free_styles.push(id);
            Some(owner)
        } else {
            None
        };
        if let Some(owner) = owner
            && let Some(text) = self.texts.get_mut(owner.as_usize())
            && text.alive
        {
            text.styles.retain(|&s| s != id);
            self.mark_shape_dirty(owner);
        }
    }

    pub fn retire_run(&mut self, id: TextRunId) {
        let owner = if let Some(entry) = self.runs.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            entry.text.clear();
            let owner = entry.owner_text;
            self.free_runs.push(id);
            Some(owner)
        } else {
            None
        };
        if let Some(owner) = owner
            && let Some(text) = self.texts.get_mut(owner.as_usize())
            && text.alive
        {
            text.runs.retain(|&r| r != id);
            self.mark_shape_dirty(owner);
        }
    }

    pub fn retire_axis(&mut self, id: u32) {
        let owner = if let Some(entry) = self.axes.get_mut(id as usize)
            && entry.alive
        {
            entry.alive = false;
            let owner = entry.owner_style;
            self.free_axes.push(id);
            Some(owner)
        } else {
            None
        };
        if let Some(owner) = owner
            && let Some(style) = self.styles.get_mut(owner.as_usize())
            && style.alive
        {
            style.axes.retain(|&a| a != id);
            style.font_options_dirty = true;
            let text = style.owner_text;
            self.mark_shape_dirty(text);
        }
    }

    pub fn retire_feature(&mut self, id: u32) {
        let owner = if let Some(entry) = self.features.get_mut(id as usize)
            && entry.alive
        {
            entry.alive = false;
            let owner = entry.owner_style;
            self.free_features.push(id);
            Some(owner)
        } else {
            None
        };
        if let Some(owner) = owner
            && let Some(style) = self.styles.get_mut(owner.as_usize())
            && style.alive
        {
            style.features.retain(|&f| f != id);
            style.font_options_dirty = true;
            let text = style.owner_text;
            self.mark_shape_dirty(text);
        }
    }

    #[inline]
    pub fn mark_shape_dirty(&mut self, id: TextId) {
        if let Some(entry) = self.texts.get_mut(id.as_usize())
            && entry.alive
        {
            entry.shape_dirty = true;
            entry.last_wrap_width = f32::NAN;
            entry.paths_dirty = true;
            entry.glyph_paint_items_dirty = true;
            entry.reveal_before_shaped = None;
            if !entry.queued {
                entry.queued = true;
                self.dirty_texts.push(id);
            }
        }
    }

    #[inline]
    pub fn mark_layout_dirty(&mut self, id: TextId) {
        if let Some(entry) = self.texts.get_mut(id.as_usize())
            && entry.alive
        {
            entry.last_wrap_width = f32::NAN;
            entry.paths_dirty = true;
            entry.glyph_paint_items_dirty = true;
            entry.reveal_before_shaped = None;
            if !entry.queued {
                entry.queued = true;
                self.dirty_texts.push(id);
            }
        }
    }

    /// Record solved Taffy layout dimensions for a `Text` leaf.
    ///
    /// Invalidates line wrapping / glyph paths ONLY if the solved size changed.
    /// Never invalidates HarfRust shaping (`shape_dirty` stays false!).
    pub fn set_solved_size(&mut self, id: TextId, width: f32, height: f32) {
        if let Some(entry) = self.texts.get_mut(id.as_usize())
            && entry.alive
            && (entry.layout_width.to_bits() != width.to_bits()
                || entry.layout_height.to_bits() != height.to_bits())
        {
            entry.layout_width = width;
            entry.layout_height = height;
            entry.paths_dirty = true;
            entry.glyph_paint_items_dirty = true;
            entry.reveal_before_shaped = None;
            if !entry.queued {
                entry.queued = true;
                self.dirty_texts.push(id);
            }
        }
    }

    /// Ephemeral paint-only character reveal limit in displayed Unicode scalars
    /// (`entry.codepoints`, after CSS `text-transform` / `white-space`).
    ///
    /// Leaves `TextValueRun::text`, `shape_dirty`, and Taffy layout completely untouched
    /// (zero sibling reflow). Returns `None` if `id` is dead/invalid, `Some(true)` if the
    /// limit changed (and `id` was enqueued onto `dirty_texts`), or `Some(false)` if unchanged.
    pub fn set_reveal_chars(&mut self, id: TextId, visible_chars: Option<usize>) -> Option<bool> {
        let entry = self.texts.get_mut(id.as_usize())?;
        if !entry.alive {
            return None;
        }
        if entry.reveal_char_limit == visible_chars {
            return Some(false);
        }
        entry.reveal_char_limit = visible_chars;
        entry.paths_dirty = true;
        entry.glyph_paint_items_dirty = true;
        if !entry.queued {
            entry.queued = true;
            self.dirty_texts.push(id);
        }
        Some(true)
    }

    /// Ephemeral paint-only replacement string painted inside the reserved `after`
    /// layout box while a changed label is held before reveal.
    ///
    /// Leaves `TextValueRun::text`, `shape_dirty`, and Taffy layout completely untouched
    /// (zero sibling reflow). Returns `None` if `id` is dead/invalid, `Some(true)` if the
    /// before-text changed (and `id` was enqueued onto `dirty_texts`), or `Some(false)` if unchanged.
    pub fn set_reveal_before_text(&mut self, id: TextId, before: Option<&str>) -> Option<bool> {
        let entry = self.texts.get_mut(id.as_usize())?;
        if !entry.alive {
            return None;
        }
        if entry.reveal_before_text.as_deref() == before {
            return Some(false);
        }
        entry.reveal_before_text = before.map(str::to_owned);
        entry.reveal_before_shaped = None;
        entry.paths_dirty = true;
        entry.glyph_paint_items_dirty = true;
        if !entry.queued {
            entry.queued = true;
            self.dirty_texts.push(id);
        }
        Some(true)
    }

    /// Compute post-CSS-transform scalar count directly from alive runs without
    /// requiring resolved fonts (used before fonts load so `displayed_len` stays
    /// consistent across pre-font and post-font queries and matches `reveal_before_text`).
    fn authored_displayed_len(&self, entry: &TextEntry) -> usize {
        let fallback_style = entry.styles.first().copied().unwrap_or(TextStyleId::NONE);
        let mut count = 0usize;
        for &run_id in &entry.runs {
            let Some(run) = self.runs.get(run_id.as_usize()).filter(|r| r.alive) else {
                continue;
            };
            if run.text.is_empty() {
                continue;
            }
            let style_id = if run.style_id.is_some() {
                run.style_id
            } else {
                fallback_style
            };
            let Some(style) = self.styles.get(style_id.as_usize()).filter(|s| s.alive) else {
                continue;
            };
            if style.has_css_text {
                count = count.saturating_add(
                    apply_css_text_transform(&run.text, style.text_transform, style.white_space)
                        .chars()
                        .count(),
                );
            } else {
                count = count.saturating_add(run.text.chars().count());
            }
        }
        count
    }

    /// Number of displayed Unicode scalar values in `id` (after CSS `text-transform` /
    /// `white-space`), matching the active preview text when `reveal_before_text` is set.
    pub fn displayed_len(&mut self, id: TextId) -> Option<usize> {
        if !self.texts.get(id.as_usize()).is_some_and(|t| t.alive) {
            return None;
        }
        self.ensure_shaped(id);
        let has_before = self
            .texts
            .get(id.as_usize())
            .is_some_and(|t| t.reveal_before_text.is_some());
        if has_before {
            let wrap_width = match self.texts.get(id.as_usize()) {
                Some(t) if t.layout_width.is_finite() => t.layout_width.max(0.0),
                Some(t) if t.sizing != TextSizing::AutoWidth && t.width > 0.0 => t.width,
                _ => -1.0,
            };
            self.ensure_reveal_before_shaped(id, wrap_width);
            return self.text(id).map(|entry| {
                entry
                    .reveal_before_shaped
                    .as_ref()
                    .map_or(0, |b| b.codepoints.len())
            });
        }
        self.text(id).map(|entry| self.authored_displayed_len(entry))
    }

    /// Compute the text-local caret rectangle immediately after the last revealed cluster
    /// for `visible_chars` displayed scalars, using the shared `scalar_limit_to_shaped_glyph_cutoff`
    /// helper over the active (preview or authored) lines without mutating Taffy layout.
    pub fn reveal_caret_rect(&mut self, id: TextId, visible_chars: usize) -> Option<Aabb> {
        if !self.texts.get(id.as_usize()).is_some_and(|t| t.alive) {
            return None;
        }
        self.ensure_shaped(id);
        let wrap_width = match self.texts.get(id.as_usize()) {
            Some(t) if t.layout_width.is_finite() => t.layout_width.max(0.0),
            Some(t) if t.sizing != TextSizing::AutoWidth && t.width > 0.0 => t.width,
            _ => -1.0,
        };
        self.layout_lines_for_width(id, wrap_width);
        self.ensure_reveal_before_shaped(id, wrap_width);

        let entry = self.text(id)?;
        let use_before = entry.reveal_before_text.is_some();
        let (
            active_codepoints,
            active_display_offsets,
            active_paragraphs,
            active_lines,
            active_glyph_lookup,
            active_bounds,
        ) = if use_before {
            if let Some(before) = entry.reveal_before_shaped.as_ref() {
                (
                    before.codepoints.as_slice(),
                    None,
                    before.paragraphs.as_slice(),
                    before.lines.as_slice(),
                    &before.glyph_lookup,
                    before.bounds,
                )
            } else {
                (&[][..], None, &[][..], &[][..], &entry.glyph_lookup, Aabb::default())
            }
        } else {
            (
                entry.codepoints.as_slice(),
                Some(entry.codepoint_display_offsets.as_slice()),
                entry.paragraphs.as_slice(),
                entry.lines.as_slice(),
                &entry.glyph_lookup,
                entry.bounds,
            )
        };
        let align_width = if wrap_width >= 0.0 {
            wrap_width
        } else {
            entry.bounds.width().max(active_bounds.width())
        };
        let box_height = if entry.layout_height.is_finite() && entry.layout_height > 0.0 {
            entry.layout_height
        } else if entry.sizing == TextSizing::Fixed && entry.height > 0.0 {
            entry.height
        } else {
            0.0
        };
        let y_offset = if box_height > active_bounds.height() {
            match entry.vertical_align {
                VerticalTextAlign::Middle => (box_height - active_bounds.height()) * 0.5,
                VerticalTextAlign::Bottom => box_height - active_bounds.height(),
                VerticalTextAlign::Top | VerticalTextAlign::Unknown(_) => 0.0,
            }
        } else {
            0.0
        };
        let clip_height = matches!(
            entry.overflow,
            TextOverflow::Hidden | TextOverflow::Clipped | TextOverflow::Ellipsis
        ) && box_height > 0.0;

        let clamped_visible = match active_display_offsets {
            Some(offsets) if offsets.len() == active_codepoints.len() => {
                offsets.partition_point(|&off| off < visible_chars)
            }
            _ => visible_chars.min(active_codepoints.len()),
        };
        let cutoff = scalar_limit_to_shaped_glyph_cutoff(entry, visible_chars);
        let line_raw_min_cp = |paragraph: &Paragraph, line: &GlyphLine| -> (Option<usize>, Option<usize>) {
            let mut min_cp: Option<usize> = None;
            let r_start = line.start_run_index as usize;
            let r_end = (line.end_run_index as usize).min(paragraph.runs.len().saturating_sub(1));
            if r_start < paragraph.runs.len() {
                for ridx in r_start..=r_end {
                    let Some(run) = paragraph.runs.get(ridx) else {
                        continue;
                    };
                    let g_start = if ridx == r_start {
                        line.start_glyph_index as usize
                    } else {
                        0
                    };
                    let g_end = if ridx == r_end {
                        (line.end_glyph_index as usize).min(run.text_indices.len())
                    } else {
                        run.text_indices.len()
                    };
                    if let Some(slice) = run.text_indices.get(g_start..g_end)
                        && let (Some(&first), Some(&last)) = (slice.first(), slice.last())
                    {
                        let lo = first.min(last) as usize;
                        min_cp = Some(min_cp.map_or(lo, |prev| prev.min(lo)));
                    }
                }
            }
            let fallback_start = min_cp.or_else(|| {
                paragraph
                    .runs
                    .get(r_start)
                    .and_then(|r| {
                        r.text_indices
                            .get(line.start_glyph_index as usize)
                            .or_else(|| r.text_indices.first())
                    })
                    .map(|&c| c as usize)
            });
            (min_cp, fallback_start)
        };

        // Locate the winning visible line in O(lines) without constructing
        // `OrderedLine` (which clones touched runs) for every wrapped line.
        let mut y = y_offset;
        let mut total_line_idx: usize = 0;
        let mut prev_candidate: Option<(usize, usize, f32, bool, usize)> = None;
        let mut target_candidate: Option<(usize, usize, f32, bool, usize)> = None;

        'para_loop: for (pidx, paragraph) in active_paragraphs.iter().enumerate() {
            let Some(para_lines) = active_lines.get(pidx) else {
                continue;
            };
            for (lidx, line) in para_lines.iter().enumerate() {
                if clip_height && total_line_idx > 0 && y + line.bottom > box_height + 0.5 {
                    break 'para_loop;
                }
                let next_clips = clip_height
                    && next_line_clips_height(
                        active_lines,
                        pidx,
                        lidx,
                        y,
                        entry.paragraph_spacing,
                        box_height,
                    );
                let (raw_min_cp, start_cp) = line_raw_min_cp(paragraph, line);
                let is_hard_line_start = total_line_idx == 0
                    || lidx == 0
                    || start_cp
                        .and_then(|s| s.checked_sub(1))
                        .and_then(|prev| active_codepoints.get(prev))
                        .is_some_and(|&cp| {
                            matches!(cp, 0x0A | 0x0B | 0x0C | 0x0D | 0x85 | 0x2028 | 0x2029)
                        });
                let has_revealed = cutoff > 0
                    && raw_min_cp
                        .and_then(|cp| glyph_cluster_end_index(active_glyph_lookup, Some(cp as u32)))
                        .is_some_and(|ce| ce < cutoff);
                let is_candidate = total_line_idx == 0
                    || (is_hard_line_start && start_cp.is_some_and(|s| clamped_visible >= s))
                    || has_revealed;
                if is_candidate {
                    prev_candidate = target_candidate;
                    target_candidate = Some((pidx, lidx, y, next_clips, total_line_idx));
                } else if total_line_idx > 0
                    && start_cp.is_some_and(|s| s > clamped_visible)
                {
                    break 'para_loop;
                }

                total_line_idx = total_line_idx.saturating_add(1);
                if next_clips {
                    break 'para_loop;
                }
            }
            if let Some(last) = para_lines.last() {
                y += last.bottom;
            }
            if pidx.saturating_add(1) < active_paragraphs.len() {
                y += entry.paragraph_spacing;
            }
        }

        let mut ellipsis_run = GlyphRun::new(0);
        let want_ellipsis = entry.overflow == TextOverflow::Ellipsis && wrap_width >= 0.0;
        let eval_candidate = |(pidx, lidx, line_y, next_clips, cand_total_idx): (
            usize,
            usize,
            f32,
            bool,
            usize,
        ),
                              ellipsis_run: &mut GlyphRun|
         -> Option<Aabb> {
            let paragraph = active_paragraphs.get(pidx)?;
            let line = active_lines.get(pidx)?.get(lidx)?;
            let ordered = OrderedLine::new(
                paragraph,
                line,
                align_width,
                entry.align,
                want_ellipsis,
                !next_clips,
                ellipsis_run,
                line_y + line.baseline,
            );
            let mut x = ordered.start_x();
            let line_top = line_y + line.top;
            let line_bottom = line_y + line.bottom;
            let line_empty_rect = Aabb::new(x, line_top, x + 1.5, line_bottom);
            let mut line_min_cp: Option<usize> = None;
            let mut line_first_leading: Option<(usize, Aabb)> = None;
            let mut line_best_revealed: Option<(usize, Aabb)> = None;
            let mut itr = ordered.begin();
            let end = ordered.end();
            while itr != end {
                let run = itr.run();
                let is_ellipsis = itr.is_ellipsis();
                let gi = itr.glyph_index() as usize;
                let adv = run.advances.get(gi).copied().unwrap_or(0.0);
                let cp_opt = if is_ellipsis {
                    itr.ellipsis_source_text_index()
                } else {
                    run.text_indices.get(gi).copied()
                };
                if let Some(cp) = cp_opt {
                    let cp_usize = cp as usize;
                    line_min_cp = Some(line_min_cp.map_or(cp_usize, |prev| prev.min(cp_usize)));
                }
                if let Some(cluster_end) = glyph_cluster_end_index(active_glyph_lookup, cp_opt) {
                    let leading_x = if run.dir() == TextDirection::Ltr {
                        x
                    } else {
                        x + adv
                    };
                    let leading_rect = Aabb::new(leading_x, line_top, leading_x + 1.5, line_bottom);
                    match line_first_leading {
                        None => line_first_leading = Some((cluster_end, leading_rect)),
                        Some((prev_cluster, _)) if cluster_end < prev_cluster => {
                            line_first_leading = Some((cluster_end, leading_rect));
                        }
                        Some((prev_cluster, prev_rect)) if cluster_end == prev_cluster => {
                            let chosen_x = if run.dir() == TextDirection::Ltr {
                                leading_x.min(prev_rect.min_x)
                            } else {
                                leading_x.max(prev_rect.min_x)
                            };
                            line_first_leading = Some((
                                cluster_end,
                                Aabb::new(chosen_x, line_top, chosen_x + 1.5, line_bottom),
                            ));
                        }
                        Some(_) => {}
                    }
                    if cutoff > 0 && cluster_end < cutoff {
                        let edge_x = if run.dir() == TextDirection::Ltr {
                            x + adv
                        } else {
                            x
                        };
                        let rect = Aabb::new(edge_x, line_top, edge_x + 1.5, line_bottom);
                        match line_best_revealed {
                            None => line_best_revealed = Some((cluster_end, rect)),
                            Some((prev_cluster, _)) if cluster_end > prev_cluster => {
                                line_best_revealed = Some((cluster_end, rect));
                            }
                            Some((prev_cluster, prev_rect)) if cluster_end == prev_cluster => {
                                let chosen_x = if run.dir() == TextDirection::Ltr {
                                    edge_x.max(prev_rect.min_x)
                                } else {
                                    edge_x.min(prev_rect.min_x)
                                };
                                line_best_revealed = Some((
                                    cluster_end,
                                    Aabb::new(chosen_x, line_top, chosen_x + 1.5, line_bottom),
                                ));
                            }
                            Some(_) => {}
                        }
                    }
                }
                x += adv;
                itr.advance();
            }

            let line_start_cp = line_min_cp
                .or_else(|| ordered.empty_line_code_point_index().map(|c| c as usize))
                .or_else(|| {
                    paragraph
                        .runs
                        .get(line.start_run_index as usize)
                        .and_then(|r| {
                            r.text_indices
                                .get(line.start_glyph_index as usize)
                                .or_else(|| r.text_indices.first())
                        })
                        .map(|&c| c as usize)
                });
            let line_leading_rect = line_first_leading
                .map(|(_, rect)| rect)
                .unwrap_or(line_empty_rect);
            let is_hard_line_start = cand_total_idx == 0
                || lidx == 0
                || line_start_cp
                    .and_then(|s| s.checked_sub(1))
                    .and_then(|prev| active_codepoints.get(prev))
                    .is_some_and(|&cp| {
                        matches!(cp, 0x0A | 0x0B | 0x0C | 0x0D | 0x85 | 0x2028 | 0x2029)
                    });
            let mut out = None;
            if cand_total_idx == 0
                || (is_hard_line_start
                    && line_start_cp.is_some_and(|start_cp| clamped_visible >= start_cp))
            {
                out = Some(line_leading_rect);
            }
            if let Some((_, rect)) = line_best_revealed {
                out = Some(rect);
            }
            out
        };

        let caret = target_candidate
            .and_then(|c| eval_candidate(c, &mut ellipsis_run))
            .or_else(|| prev_candidate.and_then(|c| eval_candidate(c, &mut ellipsis_run)));

        caret.or_else(|| {
            let primary_sid = self.primary_style_for_entry(entry);
            let raw_h = self
                .style(primary_sid)
                .map(|s| {
                    if s.line_height > 0.0 {
                        s.line_height
                    } else if let Some(font) = self.resolve_style_font_readonly(primary_sid) {
                        if entry.css_owned {
                            let m = font.css_line_metrics(s.font_size);
                            (-m.ascent + m.descent).max(s.font_size)
                        } else {
                            let m = font.line_metrics();
                            ((-m.ascent + m.descent) * s.font_size).max(s.font_size)
                        }
                    } else {
                        s.font_size
                    }
                })
                .unwrap_or(14.0)
                .max(1.0);
            let fallback_h = if box_height > 0.0 {
                raw_h.min(box_height)
            } else {
                raw_h
            };
            let empty_x = match entry.align {
                TextAlign::Center => align_width * 0.5,
                TextAlign::Right => align_width,
                TextAlign::Left | TextAlign::Unknown(_) => 0.0,
            };
            let empty_y = if box_height > fallback_h {
                match entry.vertical_align {
                    VerticalTextAlign::Middle => (box_height - fallback_h) * 0.5,
                    VerticalTextAlign::Bottom => box_height - fallback_h,
                    VerticalTextAlign::Top | VerticalTextAlign::Unknown(_) => 0.0,
                }
            } else {
                0.0
            };
            Some(Aabb::new(empty_x, empty_y, empty_x + 1.5, empty_y + fallback_h))
        })
    }

    fn primary_style_for_entry(&self, entry: &TextEntry) -> TextStyleId {
        let fallback = entry.styles.first().copied().unwrap_or(TextStyleId::NONE);
        for &run_id in &entry.runs {
            if let Some(run) = self.runs.get(run_id.as_usize()).filter(|r| r.alive) {
                return if run.style_id.is_some() {
                    run.style_id
                } else {
                    fallback
                };
            }
        }
        fallback
    }

    fn build_reveal_before_shaped(
        &self,
        entry: &TextEntry,
        before: &str,
        wrap_width: f32,
    ) -> RevealBeforeShaped {
        let style_id = self.primary_style_for_entry(entry);
        let style_slot = entry
            .render_styles
            .iter()
            .position(|rs| rs.style_id == style_id && (rs.opacity_mod - 1.0).abs() < 1e-4)
            .unwrap_or(0) as u16;
        let (font_size, line_height, letter_spacing, css_opts) = self
            .styles
            .get(style_id.as_usize())
            .filter(|s| s.alive)
            .map_or((12.0, -1.0, 0.0, None), |s| {
                let opts = s.has_css_text.then_some((s.text_transform, s.white_space));
                (s.font_size, s.line_height, s.letter_spacing, opts)
            });
        let transformed = if let Some((tt, ws)) = css_opts {
            apply_css_text_transform(before, tt, ws)
        } else {
            before.to_owned()
        };
        let codepoints: Vec<Unichar> = transformed.chars().map(u32::from).collect();
        let paragraphs = if let Some(font) = self.resolve_style_font_readonly(style_id)
            && !codepoints.is_empty()
        {
            let run = TextRun {
                font: Some(font.clone()),
                size: font_size,
                line_height,
                letter_spacing,
                unichar_count: codepoints.len() as u32,
                script: 0,
                style_id: style_slot,
                level: 0,
                shape_at_size: entry.css_owned,
                disable_ligatures: entry.separate_glyphs,
            };
            font.shape_text(&codepoints, &[run], 0)
        } else {
            Vec::new()
        };
        let mut glyph_lookup = GlyphLookup::default();
        glyph_lookup.compute(&codepoints, &paragraphs);

        let effective_wrap = if entry.wrap == TextWrap::NoWrap || entry.css_nowrap {
            -1.0
        } else {
            wrap_width
        };
        let mut lines = Vec::with_capacity(paragraphs.len());
        let mut max_width = 0.0f32;
        for paragraph in &paragraphs {
            let para_lines = GlyphLine::break_lines_with_word_break(
                &paragraph.runs,
                effective_wrap,
                entry.word_break,
            );
            let para_max = GlyphLine::compute_max_width(&para_lines, &paragraph.runs);
            max_width = max_width.max(para_max);
            lines.push(para_lines);
        }
        let reserved_fallback = if entry.bounds.width() > 0.0 {
            entry.bounds.width()
        } else {
            max_width
        };
        let align_width = line_spacing_align_width(wrap_width, reserved_fallback);
        let mut y = 0.0f32;
        for (pidx, paragraph) in paragraphs.iter().enumerate() {
            let Some(para_lines) = lines.get_mut(pidx) else {
                continue;
            };
            if para_lines.is_empty() {
                continue;
            }
            if let Some(strut) = entry.css_strut.as_ref() {
                GlyphLine::compute_css_line_spacing(
                    para_lines,
                    &paragraph.runs,
                    align_width,
                    entry.align,
                    strut,
                );
            } else {
                GlyphLine::compute_line_spacing(
                    pidx == 0,
                    para_lines,
                    &paragraph.runs,
                    align_width,
                    entry.align,
                );
            }
            if let Some(last) = para_lines.last() {
                y += last.bottom;
            }
            if pidx.saturating_add(1) < paragraphs.len() {
                y += entry.paragraph_spacing;
            }
        }
        let measured_w = if effective_wrap >= 0.0 {
            max_width.min(effective_wrap).max(0.0)
        } else {
            max_width.max(0.0)
        };
        let bounds = Aabb::new(0.0, 0.0, measured_w, y.max(0.0));
        let run_codepoint_ranges = if codepoints.is_empty() {
            Vec::new()
        } else {
            vec![(0, codepoints.len() as u32, 0)]
        };
        RevealBeforeShaped {
            codepoints,
            paragraphs,
            glyph_lookup,
            lines,
            bounds,
            last_wrap_width: wrap_width,
            align_width_bits: align_width.to_bits(),
            style_id,
            run_codepoint_ranges,
        }
    }

    fn ensure_reveal_before_shaped(&mut self, id: TextId, wrap_width: f32) {
        let Some((before_owned, primary_style, needs_slot, already_valid)) =
            self.texts.get(id.as_usize()).filter(|t| t.alive).and_then(|entry| {
                let before = entry.reveal_before_text.as_ref()?;
                let style_id = self.primary_style_for_entry(entry);
                let has_slot = !style_id.is_some()
                    || entry
                        .render_styles
                        .iter()
                        .any(|rs| rs.style_id == style_id && (rs.opacity_mod - 1.0).abs() < 1e-4);
                let valid = has_slot
                    && entry.reveal_before_shaped.as_ref().is_some_and(|cached| {
                        let reserved_fallback = if entry.bounds.width() > 0.0 {
                            entry.bounds.width()
                        } else {
                            cached.bounds.width()
                        };
                        cached.last_wrap_width.to_bits() == wrap_width.to_bits()
                            && cached.style_id == style_id
                            && cached.align_width_bits
                                == line_spacing_align_width(wrap_width, reserved_fallback)
                                    .to_bits()
                    });
                Some((before.clone(), style_id, !has_slot, valid))
            })
        else {
            return;
        };
        if already_valid {
            return;
        }
        let _ = self.resolve_style_font(primary_style);
        if needs_slot
            && primary_style.is_some()
            && let Some(entry) = self.texts.get_mut(id.as_usize())
            && entry.alive
        {
            entry.render_styles.push(TextStylePath {
                style_id: primary_style,
                opacity_mod: 1.0,
                raw: RawPath::default(),
                render_path: None,
                has_glyphs: false,
            });
        }
        let shaped = self
            .texts
            .get(id.as_usize())
            .filter(|t| t.alive)
            .map(|entry| self.build_reveal_before_shaped(entry, &before_owned, wrap_width));
        if let (Some(shaped), Some(entry)) = (shaped, self.texts.get_mut(id.as_usize()))
            && entry.alive
        {
            entry.reveal_before_shaped = Some(shaped);
        }
    }

    /// Write a property on a `Text` (134). Returns `true` if a layout-affecting field changed.
    pub fn set_text_property(
        &mut self,
        id: TextId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.texts.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        let changed = match (property, value) {
            (PROP_TEXT_ALIGN, BorrowedValue::Unsigned(v)) => {
                let next = match v {
                    1 => TextAlign::Right,
                    2 => TextAlign::Center,
                    _ => TextAlign::Left,
                };
                if entry.align != next {
                    entry.align = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_SIZING, BorrowedValue::Unsigned(v)) => {
                let next = match v {
                    1 => TextSizing::AutoHeight,
                    2 => TextSizing::Fixed,
                    _ => TextSizing::AutoWidth,
                };
                if entry.sizing != next {
                    entry.sizing = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_OVERFLOW, BorrowedValue::Unsigned(v)) => {
                let next = match v {
                    1 => TextOverflow::Hidden,
                    2 => TextOverflow::Clipped,
                    3 => TextOverflow::Ellipsis,
                    4 => TextOverflow::Fit,
                    5 => TextOverflow::FitFontSize,
                    _ => TextOverflow::Visible,
                };
                if entry.overflow != next {
                    entry.overflow = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_WRAP, BorrowedValue::Unsigned(v)) => {
                let next = match v {
                    1 => TextWrap::NoWrap,
                    _ => TextWrap::Wrap,
                };
                if entry.wrap != next {
                    entry.wrap = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_WORD_BREAK, BorrowedValue::Unsigned(v)) => {
                let next = match v {
                    1 => TextWordBreak::Normal,
                    2 => TextWordBreak::BreakAll,
                    _ => TextWordBreak::BreakWord,
                };
                if entry.word_break != next {
                    entry.word_break = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_ORIGIN, BorrowedValue::Unsigned(v)) => {
                let next = match v {
                    1 => TextOrigin::Baseline,
                    _ => TextOrigin::Top,
                };
                if entry.origin != next {
                    entry.origin = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_VERTICAL_ALIGN, BorrowedValue::Unsigned(v)) => {
                let next = match v {
                    1 => VerticalTextAlign::Bottom,
                    2 => VerticalTextAlign::Middle,
                    _ => VerticalTextAlign::Top,
                };
                if entry.vertical_align != next {
                    entry.vertical_align = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_WIDTH, BorrowedValue::Number(v)) => set_f32(&mut entry.width, v),
            (PROP_TEXT_HEIGHT, BorrowedValue::Number(v)) => set_f32(&mut entry.height, v),
            (PROP_TEXT_ORIGIN_X, BorrowedValue::Number(v)) => set_f32(&mut entry.origin_x, v),
            (PROP_TEXT_ORIGIN_Y, BorrowedValue::Number(v)) => set_f32(&mut entry.origin_y, v),
            (PROP_TEXT_PARAGRAPH_SPACING, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.paragraph_spacing, v)
            }
            _ => false,
        };
        if changed {
            self.mark_layout_dirty(id);
        }
        changed
    }

    /// Write a property on a `TextStyle` (573). Returns the owning `TextId` if changed.
    pub fn set_style_property(
        &mut self,
        id: TextStyleId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> Option<TextId> {
        let resolved_font_asset = match (property, value) {
            (PROP_TEXT_STYLE_FONT_ASSET_ID, BorrowedValue::Unsigned(v)) => Some(v),
            (PROP_TEXT_STYLE_FONT_ASSET_ID, BorrowedValue::Asset(name)) => {
                self.font_names.get(name)
            }
            _ => None,
        };
        let entry = self.styles.get_mut(id.as_usize())?;
        if !entry.alive {
            return None;
        }
        let owner = entry.owner_text;
        let changed = if let Some(next) = resolved_font_asset {
            if entry.font_asset_id != next {
                entry.font_asset_id = next;
                entry.font_options_dirty = true;
                entry.resolved_font = None;
                true
            } else {
                false
            }
        } else {
            match (property, value) {
                (PROP_TEXT_STYLE_FONT_SIZE, BorrowedValue::Number(v)) => {
                    set_f32(&mut entry.font_size, v)
                }
                (PROP_TEXT_STYLE_LINE_HEIGHT, BorrowedValue::Number(v)) => {
                    set_f32(&mut entry.line_height, v)
                }
                (PROP_TEXT_STYLE_LETTER_SPACING, BorrowedValue::Number(v)) => {
                    set_f32(&mut entry.letter_spacing, v)
                }
                _ => false,
            }
        };
        if changed {
            self.mark_shape_dirty(owner);
            Some(owner)
        } else {
            None
        }
    }

    /// Write a property on a `TextValueRun` (135). Returns the owning `TextId` if changed.
    pub fn set_run_property(
        &mut self,
        id: TextRunId,
        property: u16,
        value: BorrowedValue<'_>,
        resolved_style: Option<TextStyleId>,
    ) -> Option<TextId> {
        let entry = self.runs.get_mut(id.as_usize())?;
        if !entry.alive {
            return None;
        }
        let owner = entry.owner_text;
        let changed = match (property, value) {
            (PROP_TEXT_RUN_TEXT, BorrowedValue::Text(s)) => {
                if entry.text != s {
                    entry.text.clear();
                    entry.text.push_str(s);
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_RUN_STYLE_ID, _) => {
                if let Some(style_id) = resolved_style
                    && entry.style_id != style_id
                {
                    entry.style_id = style_id;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_RUN_PRESSABLE, BorrowedValue::Bool(b)) => {
                if entry.pressable != b {
                    entry.pressable = b;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            self.mark_shape_dirty(owner);
            Some(owner)
        } else {
            None
        }
    }

    pub fn set_axis_property(
        &mut self,
        id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> Option<TextId> {
        let entry = self.axes.get_mut(id as usize)?;
        if !entry.alive {
            return None;
        }
        let owner_style = entry.owner_style;
        let changed = match (property, value) {
            (PROP_TEXT_AXIS_TAG, BorrowedValue::Unsigned(v)) => {
                let next = v as u32;
                if entry.tag != next {
                    entry.tag = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_AXIS_VALUE, BorrowedValue::Number(v)) => set_f32(&mut entry.value, v),
            _ => false,
        };
        if changed && let Some(style) = self.styles.get_mut(owner_style.as_usize()) {
            style.font_options_dirty = true;
            let owner = style.owner_text;
            self.mark_shape_dirty(owner);
            return Some(owner);
        }
        None
    }

    pub fn set_feature_property(
        &mut self,
        id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> Option<TextId> {
        let entry = self.features.get_mut(id as usize)?;
        if !entry.alive {
            return None;
        }
        let owner_style = entry.owner_style;
        let changed = match (property, value) {
            (PROP_TEXT_FEATURE_TAG, BorrowedValue::Unsigned(v)) => {
                let next = v as u32;
                if entry.tag != next {
                    entry.tag = next;
                    true
                } else {
                    false
                }
            }
            (PROP_TEXT_FEATURE_VALUE, BorrowedValue::Unsigned(v)) => {
                let next = v as u32;
                if entry.value != next {
                    entry.value = next;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed && let Some(style) = self.styles.get_mut(owner_style.as_usize()) {
            style.font_options_dirty = true;
            let owner = style.owner_text;
            self.mark_shape_dirty(owner);
            return Some(owner);
        }
        None
    }

    fn resolve_style_font_readonly(&self, style_id: TextStyleId) -> Option<FontRef> {
        let style = self.styles.get(style_id.as_usize())?;
        if !style.alive {
            return None;
        }
        if !style.font_options_dirty && style.resolved_font.is_some() {
            return style.resolved_font.clone();
        }
        let base = self
            .fonts
            .get(&style.font_asset_id)
            .cloned()
            .or_else(|| self.default_font.clone())?;
        let coords: Vec<Coord> = style
            .axes
            .iter()
            .filter_map(|&aid| self.axes.get(aid as usize))
            .filter(|a| a.alive && a.tag != 0)
            .map(|a| Coord {
                axis: a.tag,
                value: a.value,
            })
            .collect();
        let features: Vec<Feature> = style
            .features
            .iter()
            .filter_map(|&fid| self.features.get(fid as usize))
            .filter(|f| f.alive && f.tag != 0)
            .map(|f| Feature {
                tag: f.tag,
                value: f.value,
            })
            .collect();
        if coords.is_empty() && features.is_empty() {
            Some(base)
        } else {
            Some(base.with_options(&coords, &features))
        }
    }

    fn resolve_style_font(&mut self, style_id: TextStyleId) -> Option<FontRef> {
        let style = self.styles.get(style_id.as_usize())?;
        if !style.alive {
            return None;
        }
        if !style.font_options_dirty && style.resolved_font.is_some() {
            return style.resolved_font.clone();
        }
        let base = self
            .fonts
            .get(&style.font_asset_id)
            .cloned()
            .or_else(|| self.default_font.clone())?;
        let coords: Vec<Coord> = style
            .axes
            .iter()
            .filter_map(|&aid| self.axes.get(aid as usize))
            .filter(|a| a.alive && a.tag != 0)
            .map(|a| Coord {
                axis: a.tag,
                value: a.value,
            })
            .collect();
        let features: Vec<Feature> = style
            .features
            .iter()
            .filter_map(|&fid| self.features.get(fid as usize))
            .filter(|f| f.alive && f.tag != 0)
            .map(|f| Feature {
                tag: f.tag,
                value: f.value,
            })
            .collect();
        let resolved = if coords.is_empty() && features.is_empty() {
            base
        } else {
            base.with_options(&coords, &features)
        };
        if let Some(style_mut) = self.styles.get_mut(style_id.as_usize()) {
            style_mut.resolved_font = Some(resolved.clone());
            style_mut.font_options_dirty = false;
        }
        Some(resolved)
    }

    /// Mark whether `id` disables OpenType ligatures during shaping so per-glyph
    /// `ShaderPaint` receives separate glyph indices for ligature pairs like `fi`.
    ///
    /// Returns `true` when the flag changed and shaping was invalidated.
    pub fn set_separate_glyphs(&mut self, id: TextId, separate: bool) -> bool {
        let Some(entry) = self.texts.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive || entry.separate_glyphs == separate {
            return false;
        }
        entry.separate_glyphs = separate;
        self.mark_shape_dirty(id);
        true
    }

    /// Mark whether `id` is owned by a CSS layout box (CSS line-box metrics & `shape_at_size`).
    pub fn set_css_owned(&mut self, id: TextId, css_owned: bool) {
        if let Some(entry) = self.texts.get_mut(id.as_usize())
            && entry.alive
            && entry.css_owned != css_owned
        {
            entry.css_owned = css_owned;
            self.mark_shape_dirty(id);
        }
    }

    /// Ensure HarfRust shaping is up to date for `id`.
    ///
    /// Returns `true` if HarfRust ran during this call, `false` if already shaped.
    pub fn ensure_shaped(&mut self, id: TextId) -> bool {
        let Some(entry) = self.texts.get(id.as_usize()) else {
            return false;
        };
        if !entry.alive || !entry.shape_dirty {
            return false;
        }
        let css_owned = entry.css_owned;
        let separate_glyphs = entry.separate_glyphs;
        let run_ids = entry.runs.clone();
        let fallback_style = entry.styles.first().copied().unwrap_or(TextStyleId::NONE);

        let mut codepoints: Vec<Unichar> = Vec::new();
        let mut codepoint_display_offsets: Vec<usize> = Vec::new();
        let mut authored_offset: usize = 0;
        let mut text_runs: Vec<TextRun> = Vec::new();
        let mut style_order: Vec<TextStyleId> = Vec::new();
        let mut run_codepoint_ranges: Vec<(u32, u32, u32)> = Vec::new();
        let mut pressable_ranges: Vec<(u32, u32, NodeIdx)> = Vec::new();
        let mut first_font: Option<FontRef> = None;
        let mut css_strut: Option<TextRun> = None;

        for (run_idx, run_id) in run_ids.into_iter().enumerate() {
            let Some((style_id, text_str, run_node, is_pressable)) = self
                .runs
                .get(run_id.as_usize())
                .filter(|r| r.alive)
                .map(|r| {
                    let sid = if r.style_id.is_some() {
                        r.style_id
                    } else {
                        fallback_style
                    };
                    (sid, r.text.clone(), r.node, r.pressable)
                })
            else {
                continue;
            };
            let Some((font_size, line_height, letter_spacing, css_opts)) = self
                .styles
                .get(style_id.as_usize())
                .filter(|s| s.alive)
                .map(|s| {
                    let opts = s.has_css_text.then_some((s.text_transform, s.white_space));
                    (s.font_size, s.line_height, s.letter_spacing, opts)
                })
            else {
                continue;
            };
            let transformed = if text_str.is_empty() {
                String::new()
            } else if let Some((tt, ws)) = css_opts {
                apply_css_text_transform(&text_str, tt, ws)
            } else {
                text_str
            };
            let Some(font) = self.resolve_style_font(style_id) else {
                if !transformed.is_empty() {
                    authored_offset = authored_offset.saturating_add(transformed.chars().count());
                }
                continue;
            };
            if css_owned && css_strut.is_none() {
                css_strut = Some(TextRun {
                    font: Some(font.clone()),
                    size: font_size,
                    line_height,
                    letter_spacing: 0.0,
                    unichar_count: 0,
                    script: 0,
                    style_id: run_idx as u16,
                    level: 0,
                    shape_at_size: true,
                    disable_ligatures: separate_glyphs,
                });
            }
            if transformed.is_empty() {
                continue;
            }
            let style_slot = match style_order.iter().position(|&s| s == style_id) {
                Some(pos) => pos as u16,
                None => {
                    let pos = style_order.len() as u16;
                    style_order.push(style_id);
                    pos
                }
            };
            let before = codepoints.len();
            for ch in transformed.chars() {
                codepoints.push(u32::from(ch));
                codepoint_display_offsets.push(authored_offset);
                authored_offset = authored_offset.saturating_add(1);
            }
            let count = (codepoints.len() - before) as u32;
            if count == 0 {
                continue;
            }
            run_codepoint_ranges.push((before as u32, codepoints.len() as u32, run_idx as u32));
            if is_pressable {
                pressable_ranges.push((before as u32, codepoints.len() as u32, run_node));
            }
            if first_font.is_none() {
                first_font = Some(font.clone());
            }
            text_runs.push(TextRun {
                font: Some(font),
                size: font_size,
                line_height,
                letter_spacing,
                unichar_count: count,
                script: 0,
                style_id: style_slot,
                level: 0,
                shape_at_size: css_owned,
                disable_ligatures: separate_glyphs,
            });
        }

        let display_text: String = codepoints
            .iter()
            .filter_map(|&cp| char::from_u32(cp))
            .collect();
        let css_nowrap = self.texts.get(id.as_usize()).is_some_and(|t| {
            t.styles.iter().any(|&sid| {
                self.styles
                    .get(sid.as_usize())
                    .is_some_and(|s| s.alive && s.white_space == 2)
            })
        });

        let paragraphs = if let Some(font) = first_font
            && !codepoints.is_empty()
            && !text_runs.is_empty()
        {
            font.shape_text(&codepoints, &text_runs, 0)
        } else {
            Vec::new()
        };

        if let Some(entry) = self.texts.get_mut(id.as_usize()) {
            entry.glyph_lookup.compute(&codepoints, &paragraphs);
            entry.codepoints = codepoints;
            entry.codepoint_display_offsets = codepoint_display_offsets;
            entry.display_text = display_text;
            entry.css_nowrap = css_nowrap;
            entry.paragraphs = paragraphs;
            entry.css_strut = css_strut;
            entry.run_codepoint_ranges = run_codepoint_ranges;
            entry.pressable_run_ranges = pressable_ranges;
            entry.shape_dirty = false;
            entry.last_wrap_width = f32::NAN;
            entry.paths_dirty = true;
            entry.glyph_paint_items_dirty = true;
            // Sync `render_styles` slots to `style_order` while reusing existing GPU `RenderPath`s.
            let mut old = std::mem::take(&mut entry.render_styles);
            for sid in style_order {
                if let Some(pos) = old
                    .iter()
                    .position(|rs| rs.style_id == sid && (rs.opacity_mod - 1.0).abs() < 1e-4)
                {
                    entry.render_styles.push(old.swap_remove(pos));
                } else {
                    entry.render_styles.push(TextStylePath {
                        style_id: sid,
                        opacity_mod: 1.0,
                        raw: RawPath::default(),
                        render_path: None,
                        has_glyphs: false,
                    });
                }
            }
        }
        true
    }

    /// Break lines and compute bounds at `wrap_width` without re-shaping.
    ///
    /// Returns `(measured_width, measured_height)`.
    fn layout_lines_for_width(&mut self, id: TextId, wrap_width: f32) -> (f32, f32) {
        let Some(entry) = self.texts.get_mut(id.as_usize()) else {
            return (0.0, 0.0);
        };
        if !entry.alive {
            return (0.0, 0.0);
        }
        if entry.last_wrap_width.to_bits() == wrap_width.to_bits() {
            return (entry.bounds.width(), entry.bounds.height());
        }
        entry.lines.clear();
        if entry.paragraphs.is_empty() {
            entry.bounds = Aabb::default();
            entry.last_wrap_width = wrap_width;
            return (0.0, 0.0);
        }

        let effective_wrap = if entry.wrap == TextWrap::NoWrap || entry.css_nowrap {
            -1.0
        } else {
            wrap_width
        };

        let mut max_width = 0.0f32;
        for paragraph in &entry.paragraphs {
            let para_lines = GlyphLine::break_lines_with_word_break(
                &paragraph.runs,
                effective_wrap,
                entry.word_break,
            );
            let para_max = GlyphLine::compute_max_width(&para_lines, &paragraph.runs);
            max_width = max_width.max(para_max);
            entry.lines.push(para_lines);
        }

        let align_width = line_spacing_align_width(wrap_width, max_width);

        let mut y = 0.0f32;
        for (pidx, paragraph) in entry.paragraphs.iter().enumerate() {
            let Some(para_lines) = entry.lines.get_mut(pidx) else {
                continue;
            };
            if para_lines.is_empty() {
                continue;
            }
            if let Some(strut) = entry.css_strut.as_ref() {
                GlyphLine::compute_css_line_spacing(
                    para_lines,
                    &paragraph.runs,
                    align_width,
                    entry.align,
                    strut,
                );
            } else {
                GlyphLine::compute_line_spacing(
                    pidx == 0,
                    para_lines,
                    &paragraph.runs,
                    align_width,
                    entry.align,
                );
            }
            if let Some(last) = para_lines.last() {
                y += last.bottom;
            }
            if pidx.saturating_add(1) < entry.paragraphs.len() {
                y += entry.paragraph_spacing;
            }
        }

        let measured_w = if effective_wrap >= 0.0 {
            max_width.min(effective_wrap).max(0.0)
        } else {
            max_width.max(0.0)
        };
        let measured_h = y.max(0.0);
        entry.bounds = Aabb::new(0.0, 0.0, measured_w, measured_h);
        entry.last_wrap_width = wrap_width;
        (measured_w, measured_h)
    }

    /// Taffy measure callback for a `Text` leaf.
    ///
    /// Runs HarfRust **at most once** across all width probes (`min-content`,
    /// `max-content`, `Definite(w)`). Subsequent probes run pure line-breaking math.
    pub fn measure_for_taffy(
        &mut self,
        id: TextId,
        known_dimensions: Size<Option<f32>>,
        available_space: Size<AvailableSpace>,
    ) -> Size<f32> {
        self.ensure_shaped(id);
        let wrap_width = if let Some(w) = known_dimensions.width {
            w.max(0.0)
        } else {
            match available_space.width {
                AvailableSpace::Definite(w) => w.max(0.0),
                AvailableSpace::MinContent => 0.0,
                AvailableSpace::MaxContent => -1.0,
            }
        };
        let (measured_w, measured_h) = self.layout_lines_for_width(id, wrap_width);
        Size {
            width: known_dimensions.width.unwrap_or(measured_w),
            height: known_dimensions.height.unwrap_or(measured_h),
        }
    }

    /// Rebuild glyph outlines and GPU `RenderPath`s strictly for dirty texts (`O(dirty)`).
    pub fn rebuild_dirty(&mut self, factory: &mut dyn Factory) -> TextRebuildStats {
        let mut stats = TextRebuildStats::default();
        let mut idx = 0usize;
        while idx < self.dirty_texts.len() {
            let Some(&text_id) = self.dirty_texts.get(idx) else {
                break;
            };
            idx = idx.saturating_add(1);
            let ti = text_id.as_usize();
            let Some(alive) = self.texts.get_mut(ti).map(|t| {
                t.queued = false;
                t.alive
            }) else {
                continue;
            };
            if !alive {
                continue;
            }
            if self.ensure_shaped(text_id) {
                stats.texts_shaped = stats.texts_shaped.saturating_add(1);
            }

            let wrap_width = match self.texts.get(ti) {
                Some(t) if t.layout_width.is_finite() => t.layout_width.max(0.0),
                Some(t) if t.sizing != TextSizing::AutoWidth && t.width > 0.0 => t.width,
                _ => -1.0,
            };
            self.layout_lines_for_width(text_id, wrap_width);
            if self
                .texts
                .get(ti)
                .is_some_and(|t| t.alive && t.reveal_before_text.is_some())
            {
                self.ensure_reveal_before_shaped(text_id, wrap_width);
            }

            // Snapshot per-style decoration flags and active modifier groups before mutating `entry`.
            let style_decorations: Vec<u32> = self
                .texts
                .get(ti)
                .map(|t| {
                    t.render_styles
                        .iter()
                        .map(|rs| {
                            self.styles
                                .get(rs.style_id.as_usize())
                                .filter(|s| s.alive)
                                .map_or(0, |s| s.decoration_line)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let glyph_mods: Option<Vec<GlyphModifierSample>> = self
                .texts
                .get(ti)
                .filter(|t| !t.modifier_groups.is_empty())
                .and_then(|t| {
                    let cps = match t.reveal_before_shaped.as_ref() {
                        Some(before) if t.reveal_before_text.is_some() => before.codepoints.as_slice(),
                        _ => t.codepoints.as_slice(),
                    };
                    (!cps.is_empty()).then(|| {
                        compute_glyph_modifiers(
                            cps,
                            &t.modifier_groups,
                            &self.modifier_groups,
                            &self.modifier_ranges,
                        )
                    })
                });

            let Some(entry) = self.texts.get_mut(ti) else {
                continue;
            };
            if !entry.paths_dirty {
                continue;
            }
            // Drop any extra opacity buckets from prior modifier passes while keeping base slots.
            if glyph_mods.is_none() {
                entry
                    .render_styles
                    .retain(|rs| (rs.opacity_mod - 1.0).abs() < 1e-4);
            }
            for rs in &mut entry.render_styles {
                rs.raw.rewind();
                rs.has_glyphs = false;
            }
            entry.pressable_run_bounds.clear();

            let use_before = entry.reveal_before_text.is_some();
            let (active_paragraphs, active_lines, active_codepoints, active_glyph_lookup, active_bounds) =
                if use_before {
                    if let Some(before) = entry.reveal_before_shaped.as_ref() {
                        (
                            before.paragraphs.as_slice(),
                            before.lines.as_slice(),
                            before.codepoints.as_slice(),
                            &before.glyph_lookup,
                            before.bounds,
                        )
                    } else {
                        (
                            &[][..],
                            &[][..],
                            &[][..],
                            &entry.glyph_lookup,
                            Aabb::default(),
                        )
                    }
                } else {
                    (
                        entry.paragraphs.as_slice(),
                        entry.lines.as_slice(),
                        entry.codepoints.as_slice(),
                        &entry.glyph_lookup,
                        entry.bounds,
                    )
                };

            let reveal_cutoff = entry.reveal_char_limit.map(|limit| {
                scalar_limit_to_shaped_glyph_cutoff_parts(
                    active_codepoints,
                    (!use_before).then_some(entry.codepoint_display_offsets.as_slice()),
                    active_glyph_lookup,
                    limit,
                )
            });

            let align_width = if wrap_width >= 0.0 {
                wrap_width
            } else {
                entry.bounds.width().max(active_bounds.width())
            };
            let box_height = if entry.layout_height.is_finite() && entry.layout_height > 0.0 {
                entry.layout_height
            } else if entry.sizing == TextSizing::Fixed && entry.height > 0.0 {
                entry.height
            } else {
                0.0
            };
            let y_offset = if box_height > active_bounds.height() {
                match entry.vertical_align {
                    VerticalTextAlign::Middle => (box_height - active_bounds.height()) * 0.5,
                    VerticalTextAlign::Bottom => box_height - active_bounds.height(),
                    VerticalTextAlign::Top | VerticalTextAlign::Unknown(_) => 0.0,
                }
            } else {
                0.0
            };
            let clip_height = matches!(
                entry.overflow,
                TextOverflow::Hidden | TextOverflow::Clipped | TextOverflow::Ellipsis
            ) && box_height > 0.0;
            let mut y = y_offset;
            let mut ellipsis_run = GlyphRun::new(0);
            let want_ellipsis = entry.overflow == TextOverflow::Ellipsis && wrap_width >= 0.0;

            let align = entry.align;
            let paragraph_spacing = entry.paragraph_spacing;
            let render_styles = &mut entry.render_styles;
            let pressable_run_ranges = &entry.pressable_run_ranges;
            let pressable_run_bounds = &mut entry.pressable_run_bounds;

            let mut total_line_idx: usize = 0;

            'para_loop: for (pidx, paragraph) in active_paragraphs.iter().enumerate() {
                let Some(para_lines) = active_lines.get(pidx) else {
                    continue;
                };
                for (lidx, line) in para_lines.iter().enumerate() {
                    if clip_height && total_line_idx > 0 && y + line.bottom > box_height + 0.5 {
                        break 'para_loop;
                    }
                    let next_clips = clip_height
                        && next_line_clips_height(
                            active_lines,
                            pidx,
                            lidx,
                            y,
                            paragraph_spacing,
                            box_height,
                        );
                    let ordered = OrderedLine::new(
                        paragraph,
                        line,
                        align_width,
                        align,
                        want_ellipsis,
                        !next_clips,
                        &mut ellipsis_run,
                        y + line.baseline,
                    );
                    let mut x = ordered.start_x();
                    let baseline_y = ordered.y();
                    let line_top = y + line.top;
                    let line_bottom = y + line.bottom;
                    let mut itr = ordered.begin();
                    let end = ordered.end();
                    while itr != end {
                        let run = itr.run();
                        let is_ellipsis = itr.is_ellipsis();
                        let gi = itr.glyph_index() as usize;
                        if let Some(font) = run.font.as_ref()
                            && gi < run.glyphs.len()
                        {
                            let adv = run.advances.get(gi).copied().unwrap_or(0.0);
                            let cp_opt = if is_ellipsis {
                                itr.ellipsis_source_text_index()
                            } else {
                                run.text_indices.get(gi).copied()
                            };
                            if glyph_is_revealed(active_glyph_lookup, cp_opt, reveal_cutoff) {
                                if run.glyph_render_kind(gi) == GlyphRenderKind::Outline
                                    && let Some(&glyph_id) = run.glyphs.get(gi)
                                {
                                    let offset = run.offsets.get(gi).copied().unwrap_or_default();
                                    let glyph_path = font.glyph_path(glyph_id);
                                    if !glyph_path.empty() {
                                        let gm = if is_ellipsis {
                                            GlyphModifierSample::default()
                                        } else {
                                            let cp = cp_opt.unwrap_or(0) as usize;
                                            glyph_mods
                                                .as_ref()
                                                .and_then(|v| v.get(cp))
                                                .copied()
                                                .unwrap_or_default()
                                        };
                                        let base_style_id = render_styles
                                            .get(run.style_id as usize)
                                            .map(|rs| rs.style_id);
                                        if let Some(style_id) = base_style_id {
                                            let target_idx = if (gm.opacity - 1.0).abs() < 1e-3 {
                                                run.style_id as usize
                                            } else {
                                                let q = (gm.opacity.clamp(0.0, 1.0) * 255.0).round()
                                                    / 255.0;
                                                if let Some(pos) =
                                                    render_styles.iter().position(|rs| {
                                                        rs.style_id == style_id
                                                            && (rs.opacity_mod - q).abs() < 1e-3
                                                    })
                                                {
                                                    pos
                                                } else {
                                                    let pos = render_styles.len();
                                                    render_styles.push(TextStylePath {
                                                        style_id,
                                                        opacity_mod: q,
                                                        raw: RawPath::default(),
                                                        render_path: None,
                                                        has_glyphs: false,
                                                    });
                                                    pos
                                                }
                                            };
                                            if let Some(rs) = render_styles.get_mut(target_idx) {
                                                let sx = run.size * gm.scale_x;
                                                let sy = run.size * gm.scale_y;
                                                let mat = Mat2D::new(
                                                    sx,
                                                    0.0,
                                                    0.0,
                                                    sy,
                                                    x + offset.x + gm.dx,
                                                    baseline_y + offset.y + gm.dy,
                                                );
                                                rs.raw.add_path(&glyph_path, Some(&mat));
                                                rs.has_glyphs = true;
                                            }
                                        }
                                    }
                                }
                                let deco = style_decorations
                                    .get(run.style_id as usize)
                                    .copied()
                                    .unwrap_or(0);
                                if deco != 0
                                    && adv > 0.0
                                    && let Some(rs) = render_styles.get_mut(run.style_id as usize)
                                {
                                    let thickness = (run.size * 0.07).max(1.0);
                                    if (deco & 1) != 0 {
                                        let uy = baseline_y + thickness * 1.5;
                                        add_rect_quad(&mut rs.raw, x, uy, adv, thickness);
                                        rs.has_glyphs = true;
                                    }
                                    if (deco & 2) != 0 {
                                        let sy = baseline_y - run.size * 0.32;
                                        add_rect_quad(&mut rs.raw, x, sy, adv, thickness);
                                        rs.has_glyphs = true;
                                    }
                                }
                                if !use_before
                                    && !pressable_run_ranges.is_empty()
                                    && !is_ellipsis
                                    && adv > 0.0
                                    && let Some(cp) = cp_opt
                                {
                                    for &(start_cp, end_cp, run_node) in pressable_run_ranges {
                                        if cp >= start_cp && cp < end_cp {
                                            let glyph_box =
                                                Aabb::new(x, line_top, x + adv, line_bottom);
                                            if let Some(existing) =
                                                pressable_run_bounds.iter_mut().find(|(n, b)| {
                                                    *n == run_node && (b.min_y - line_top).abs() < 0.5
                                                })
                                            {
                                                existing.1.min_x =
                                                    existing.1.min_x.min(glyph_box.min_x);
                                                existing.1.max_x =
                                                    existing.1.max_x.max(glyph_box.max_x);
                                                existing.1.min_y =
                                                    existing.1.min_y.min(glyph_box.min_y);
                                                existing.1.max_y =
                                                    existing.1.max_y.max(glyph_box.max_y);
                                            } else {
                                                pressable_run_bounds.push((run_node, glyph_box));
                                            }
                                            break;
                                        }
                                    }
                                }
                            }
                            x += adv;
                        }
                        itr.advance();
                    }
                    total_line_idx = total_line_idx.saturating_add(1);
                    if next_clips {
                        break 'para_loop;
                    }
                }
                if let Some(last) = para_lines.last() {
                    y += last.bottom;
                }
                if pidx.saturating_add(1) < active_paragraphs.len() {
                    y += paragraph_spacing;
                }
            }

            // Upload into reused GPU RenderPaths.
            for rs in &mut entry.render_styles {
                if rs.has_glyphs {
                    let rp = rs
                        .render_path
                        .get_or_insert_with(|| factory.make_empty_render_path());
                    rp.rewind();
                    rp.fill_rule(FillRule::NonZero);
                    rp.add_raw_path(rs.raw.as_render_path_ref());
                } else if let Some(rp) = rs.render_path.as_mut() {
                    rp.rewind();
                }
            }
            entry.paths_dirty = false;
            entry.glyph_paint_items_dirty = true;
            stats.texts_rebuilt = stats.texts_rebuilt.saturating_add(1);
        }
        self.dirty_texts.clear();
        stats
    }

    /// Logical paint box `(width, height)` in text-local pixels used to normalize
    /// `NuxPaint.uv` and `NuxFrame.size` when drawing a `ShaderPaint` on `id`.
    pub fn paint_box_size(&self, id: TextId) -> (f32, f32) {
        let Some(entry) = self.text(id) else {
            return (0.0, 0.0);
        };
        let fallback_bounds = if entry.bounds.width() > 0.0 || entry.bounds.height() > 0.0 {
            entry.bounds
        } else if entry.reveal_before_text.is_some()
            && let Some(before) = entry.reveal_before_shaped.as_ref()
        {
            before.bounds
        } else {
            entry.bounds
        };
        let w = if entry.layout_width.is_finite() && entry.layout_width > 0.0 {
            entry.layout_width.max(fallback_bounds.width())
        } else if entry.sizing != TextSizing::AutoWidth && entry.width > 0.0 {
            entry.width.max(fallback_bounds.width())
        } else {
            fallback_bounds.width()
        };
        let h = if entry.layout_height.is_finite() && entry.layout_height > 0.0 {
            entry.layout_height.max(fallback_bounds.height())
        } else if entry.sizing == TextSizing::Fixed && entry.height > 0.0 {
            entry.height.max(fallback_bounds.height())
        } else {
            fallback_bounds.height()
        };
        (w.max(0.0), h.max(0.0))
    }

    /// Collects laid-out per-glyph outline paths and [`PaintGlyphMeta`] records
    /// (`glyph_box`, `glyph_index`, `glyph_count`, `line_index`, `index_in_line`,
    /// `run_index`) for `id` in visual line order.
    pub fn collect_glyph_paint_items(&self, id: TextId) -> Vec<GlyphPaintItem> {
        let Some(entry) = self.text(id) else {
            return Vec::new();
        };
        let wrap_width = if entry.layout_width.is_finite() {
            entry.layout_width.max(0.0)
        } else if entry.sizing != TextSizing::AutoWidth && entry.width > 0.0 {
            entry.width
        } else {
            -1.0
        };
        let owned_before: Option<RevealBeforeShaped> = match entry.reveal_before_text.as_deref() {
            Some(before) if entry.reveal_before_shaped.is_none() => {
                Some(self.build_reveal_before_shaped(entry, before, wrap_width))
            }
            _ => None,
        };
        let before_ref = if entry.reveal_before_text.is_some() {
            entry.reveal_before_shaped.as_ref().or(owned_before.as_ref())
        } else {
            None
        };
        let (
            active_paragraphs,
            active_lines,
            active_codepoints,
            active_glyph_lookup,
            active_bounds,
            active_run_ranges,
            before_style_id,
        ) = if let Some(before) = before_ref {
            (
                before.paragraphs.as_slice(),
                before.lines.as_slice(),
                before.codepoints.as_slice(),
                &before.glyph_lookup,
                before.bounds,
                before.run_codepoint_ranges.as_slice(),
                Some(before.style_id),
            )
        } else {
            (
                entry.paragraphs.as_slice(),
                entry.lines.as_slice(),
                entry.codepoints.as_slice(),
                &entry.glyph_lookup,
                entry.bounds,
                entry.run_codepoint_ranges.as_slice(),
                None,
            )
        };
        if active_paragraphs.is_empty() || active_lines.is_empty() {
            return Vec::new();
        }
        let reveal_cutoff = entry.reveal_char_limit.map(|limit| {
            scalar_limit_to_shaped_glyph_cutoff_parts(
                active_codepoints,
                before_ref
                    .is_none()
                    .then_some(entry.codepoint_display_offsets.as_slice()),
                active_glyph_lookup,
                limit,
            )
        });
        let align_width = if wrap_width >= 0.0 {
            wrap_width
        } else {
            entry.bounds.width().max(active_bounds.width())
        };
        let box_height = if entry.layout_height.is_finite() && entry.layout_height > 0.0 {
            entry.layout_height
        } else if entry.sizing == TextSizing::Fixed && entry.height > 0.0 {
            entry.height
        } else {
            0.0
        };
        let y_offset = if box_height > active_bounds.height() {
            match entry.vertical_align {
                VerticalTextAlign::Middle => (box_height - active_bounds.height()) * 0.5,
                VerticalTextAlign::Bottom => box_height - active_bounds.height(),
                VerticalTextAlign::Top | VerticalTextAlign::Unknown(_) => 0.0,
            }
        } else {
            0.0
        };
        let clip_height = matches!(
            entry.overflow,
            TextOverflow::Hidden | TextOverflow::Clipped | TextOverflow::Ellipsis
        ) && box_height > 0.0;
        let glyph_mods: Option<Vec<GlyphModifierSample>> =
            (!entry.modifier_groups.is_empty() && !active_codepoints.is_empty()).then(|| {
                compute_glyph_modifiers(
                    active_codepoints,
                    &entry.modifier_groups,
                    &self.modifier_groups,
                    &self.modifier_ranges,
                )
            });

        let mut items: Vec<GlyphPaintItem> = Vec::new();
        let mut total_outline_glyphs: u32 = 0;
        let mut y = y_offset;
        let mut ellipsis_run = GlyphRun::new(0);
        let want_ellipsis = entry.overflow == TextOverflow::Ellipsis && wrap_width >= 0.0;
        let mut line_index: u32 = 0;

        'para_loop: for (pidx, paragraph) in active_paragraphs.iter().enumerate() {
            let Some(para_lines) = active_lines.get(pidx) else {
                continue;
            };
            for (lidx, line) in para_lines.iter().enumerate() {
                if clip_height && line_index > 0 && y + line.bottom > box_height + 0.5 {
                    break 'para_loop;
                }
                let next_clips = clip_height
                    && next_line_clips_height(
                        active_lines,
                        pidx,
                        lidx,
                        y,
                        entry.paragraph_spacing,
                        box_height,
                    );
                let ordered = OrderedLine::new(
                    paragraph,
                    line,
                    align_width,
                    entry.align,
                    want_ellipsis,
                    !next_clips,
                    &mut ellipsis_run,
                    y + line.baseline,
                );
                let mut x = ordered.start_x();
                let baseline_y = ordered.y();
                let mut index_in_line: u32 = 0;
                let mut last_authored_run_index: Option<u32> = None;
                let mut itr = ordered.begin();
                let end = ordered.end();
                while itr != end {
                    let run = itr.run();
                    let is_ellipsis = itr.is_ellipsis();
                    let gi = itr.glyph_index() as usize;
                    if let Some(font) = run.font.as_ref()
                        && gi < run.glyphs.len()
                    {
                        let adv = run.advances.get(gi).copied().unwrap_or(0.0);
                        if run.glyph_render_kind(gi) == GlyphRenderKind::Outline {
                            let glyph_id = run.glyphs[gi];
                            let offset = run.offsets.get(gi).copied().unwrap_or_default();
                            let glyph_path = font.glyph_path(glyph_id);
                            if !glyph_path.empty() {
                                let cp_opt = if is_ellipsis {
                                    itr.ellipsis_source_text_index()
                                } else {
                                    run.text_indices.get(gi).copied()
                                };
                                let glyph_index = total_outline_glyphs;
                                total_outline_glyphs = total_outline_glyphs.saturating_add(1);
                                let run_index = cp_opt
                                    .and_then(|cp_u32| {
                                        active_run_ranges
                                            .iter()
                                            .find(|&&(start_cp, end_cp, _)| {
                                                cp_u32 >= start_cp && cp_u32 < end_cp
                                            })
                                            .map(|&(_, _, ridx)| ridx)
                                    })
                                    .unwrap_or_else(|| {
                                        if is_ellipsis {
                                            last_authored_run_index
                                                .unwrap_or(u32::from(run.style_id))
                                        } else {
                                            u32::from(run.style_id)
                                        }
                                    });
                                if !is_ellipsis {
                                    last_authored_run_index = Some(run_index);
                                }
                                if glyph_is_revealed(active_glyph_lookup, cp_opt, reveal_cutoff) {
                                    let gm = if is_ellipsis {
                                        GlyphModifierSample::default()
                                    } else {
                                        cp_opt
                                            .and_then(|cp| {
                                                glyph_mods.as_ref().and_then(|v| v.get(cp as usize))
                                            })
                                            .copied()
                                            .unwrap_or_default()
                                    };
                                    let sx = run.size * gm.scale_x;
                                    let sy = run.size * gm.scale_y;
                                    let mat = Mat2D::new(
                                        sx,
                                        0.0,
                                        0.0,
                                        sy,
                                        x + offset.x + gm.dx,
                                        baseline_y + offset.y + gm.dy,
                                    );
                                    let mut raw_path = RawPath::default();
                                    raw_path.add_path(&glyph_path, Some(&mat));
                                    let b = raw_path.bounds();
                                    let gw = (b.max_x - b.min_x).max(0.0);
                                    let gh = (b.max_y - b.min_y).max(0.0);
                                    let style_id = before_style_id.unwrap_or_else(|| {
                                        entry
                                            .render_styles
                                            .get(run.style_id as usize)
                                            .map_or(TextStyleId::NONE, |rs| rs.style_id)
                                    });
                                    items.push(GlyphPaintItem {
                                        style_id,
                                        raw_path,
                                        meta: PaintGlyphMeta {
                                            glyph_box: [b.min_x, b.min_y, gw, gh],
                                            glyph_index,
                                            glyph_count: 0,
                                            line_index,
                                            index_in_line,
                                            run_index,
                                        },
                                        opacity_mod: gm.opacity.clamp(0.0, 1.0),
                                    });
                                }
                                index_in_line = index_in_line.saturating_add(1);
                            }
                        }
                        x += adv;
                    }
                    itr.advance();
                }
                line_index = line_index.saturating_add(1);
                if next_clips {
                    break 'para_loop;
                }
            }
            if let Some(last) = para_lines.last() {
                y += last.bottom;
            }
            if pidx.saturating_add(1) < active_paragraphs.len() {
                y += entry.paragraph_spacing;
            }
        }

        for item in &mut items {
            item.meta.glyph_count = total_outline_glyphs;
        }
        items
    }

    /// Collects authored underline / line-through decoration geometry grouped by
    /// `TextStyleId` so decorations stay visible when `ShaderPaint` replaces glyph fills.
    pub fn collect_decoration_paths(&self, id: TextId) -> Vec<TextDecorationPath> {
        let Some(entry) = self.text(id) else {
            return Vec::new();
        };
        let wrap_width = if entry.layout_width.is_finite() {
            entry.layout_width.max(0.0)
        } else if entry.sizing != TextSizing::AutoWidth && entry.width > 0.0 {
            entry.width
        } else {
            -1.0
        };
        let owned_before: Option<RevealBeforeShaped> = match entry.reveal_before_text.as_deref() {
            Some(before) if entry.reveal_before_shaped.is_none() => {
                Some(self.build_reveal_before_shaped(entry, before, wrap_width))
            }
            _ => None,
        };
        let before_ref = if entry.reveal_before_text.is_some() {
            entry.reveal_before_shaped.as_ref().or(owned_before.as_ref())
        } else {
            None
        };
        let (
            active_paragraphs,
            active_lines,
            active_codepoints,
            active_glyph_lookup,
            active_bounds,
            before_style_id,
        ) = if let Some(before) = before_ref {
            (
                before.paragraphs.as_slice(),
                before.lines.as_slice(),
                before.codepoints.as_slice(),
                &before.glyph_lookup,
                before.bounds,
                Some(before.style_id),
            )
        } else {
            (
                entry.paragraphs.as_slice(),
                entry.lines.as_slice(),
                entry.codepoints.as_slice(),
                &entry.glyph_lookup,
                entry.bounds,
                None,
            )
        };
        if active_paragraphs.is_empty() || active_lines.is_empty() {
            return Vec::new();
        }
        let style_decorations: Vec<(TextStyleId, u32)> = if let Some(sid) = before_style_id {
            let deco = self
                .styles
                .get(sid.as_usize())
                .filter(|s| s.alive)
                .map_or(0, |s| s.decoration_line);
            vec![(sid, deco)]
        } else {
            entry
                .render_styles
                .iter()
                .map(|rs| {
                    let deco = self
                        .styles
                        .get(rs.style_id.as_usize())
                        .filter(|s| s.alive)
                        .map_or(0, |s| s.decoration_line);
                    (rs.style_id, deco)
                })
                .collect()
        };
        if !style_decorations.iter().any(|&(_, d)| d != 0) {
            return Vec::new();
        }
        let reveal_cutoff = entry.reveal_char_limit.map(|limit| {
            scalar_limit_to_shaped_glyph_cutoff_parts(
                active_codepoints,
                before_ref
                    .is_none()
                    .then_some(entry.codepoint_display_offsets.as_slice()),
                active_glyph_lookup,
                limit,
            )
        });

        let align_width = if wrap_width >= 0.0 {
            wrap_width
        } else {
            entry.bounds.width().max(active_bounds.width())
        };
        let box_height = if entry.layout_height.is_finite() && entry.layout_height > 0.0 {
            entry.layout_height
        } else if entry.sizing == TextSizing::Fixed && entry.height > 0.0 {
            entry.height
        } else {
            0.0
        };
        let y_offset = if box_height > active_bounds.height() {
            match entry.vertical_align {
                VerticalTextAlign::Middle => (box_height - active_bounds.height()) * 0.5,
                VerticalTextAlign::Bottom => box_height - active_bounds.height(),
                VerticalTextAlign::Top | VerticalTextAlign::Unknown(_) => 0.0,
            }
        } else {
            0.0
        };
        let clip_height = matches!(
            entry.overflow,
            TextOverflow::Hidden | TextOverflow::Clipped | TextOverflow::Ellipsis
        ) && box_height > 0.0;

        let mut out: Vec<TextDecorationPath> = Vec::new();
        let mut y = y_offset;
        let mut ellipsis_run = GlyphRun::new(0);
        let want_ellipsis = entry.overflow == TextOverflow::Ellipsis && wrap_width >= 0.0;
        let mut total_line_idx: usize = 0;

        'para_loop: for (pidx, paragraph) in active_paragraphs.iter().enumerate() {
            let Some(para_lines) = active_lines.get(pidx) else {
                continue;
            };
            for (lidx, line) in para_lines.iter().enumerate() {
                if clip_height && total_line_idx > 0 && y + line.bottom > box_height + 0.5 {
                    break 'para_loop;
                }
                let next_clips = clip_height
                    && next_line_clips_height(
                        active_lines,
                        pidx,
                        lidx,
                        y,
                        entry.paragraph_spacing,
                        box_height,
                    );
                let ordered = OrderedLine::new(
                    paragraph,
                    line,
                    align_width,
                    entry.align,
                    want_ellipsis,
                    !next_clips,
                    &mut ellipsis_run,
                    y + line.baseline,
                );
                let mut x = ordered.start_x();
                let baseline_y = ordered.y();
                let mut itr = ordered.begin();
                let end = ordered.end();
                while itr != end {
                    let run = itr.run();
                    let is_ellipsis = itr.is_ellipsis();
                    let gi = itr.glyph_index() as usize;
                    if run.font.is_some() && gi < run.glyphs.len() {
                        let adv = run.advances.get(gi).copied().unwrap_or(0.0);
                        let cp_opt = if is_ellipsis {
                            itr.ellipsis_source_text_index()
                        } else {
                            run.text_indices.get(gi).copied()
                        };
                        let deco_entry = if before_style_id.is_some() {
                            style_decorations.first()
                        } else {
                            style_decorations.get(run.style_id as usize)
                        };
                        if adv > 0.0
                            && glyph_is_revealed(active_glyph_lookup, cp_opt, reveal_cutoff)
                            && let Some(&(style_id, deco)) = deco_entry
                            && deco != 0
                        {
                            let slot = if let Some(pos) =
                                out.iter().position(|d| d.style_id == style_id)
                            {
                                pos
                            } else {
                                out.push(TextDecorationPath {
                                    style_id,
                                    raw_path: RawPath::default(),
                                });
                                out.len() - 1
                            };
                            let raw = &mut out[slot].raw_path;
                            let thickness = (run.size * 0.07).max(1.0);
                            if (deco & 1) != 0 {
                                let uy = baseline_y + thickness * 1.5;
                                add_rect_quad(raw, x, uy, adv, thickness);
                            }
                            if (deco & 2) != 0 {
                                let sy = baseline_y - run.size * 0.32;
                                add_rect_quad(raw, x, sy, adv, thickness);
                            }
                        }
                        x += adv;
                    }
                    itr.advance();
                }
                total_line_idx = total_line_idx.saturating_add(1);
                if next_clips {
                    break 'para_loop;
                }
            }
            if let Some(last) = para_lines.last() {
                y += last.bottom;
            }
            if pidx.saturating_add(1) < active_paragraphs.len() {
                y += entry.paragraph_spacing;
            }
        }
        out
    }

    /// Lazily builds and caches per-glyph [`GlyphPaintItem`]s and decoration paths
    /// for `id` so animated `ShaderPaint` text frames reuse them without re-walking
    /// `OrderedLine`s on every frame.
    pub fn prepare_glyph_paint_data(&mut self, id: TextId) {
        let needs_build = self
            .texts
            .get(id.as_usize())
            .is_some_and(|t| t.alive && t.glyph_paint_items_dirty);
        if needs_build {
            if self
                .texts
                .get(id.as_usize())
                .is_some_and(|t| t.alive && t.reveal_before_text.is_some())
            {
                let wrap_width = match self.texts.get(id.as_usize()) {
                    Some(t) if t.layout_width.is_finite() => t.layout_width.max(0.0),
                    Some(t) if t.sizing != TextSizing::AutoWidth && t.width > 0.0 => t.width,
                    _ => -1.0,
                };
                self.ensure_reveal_before_shaped(id, wrap_width);
            }
            let built_glyphs = self.collect_glyph_paint_items(id);
            let built_decos = self.collect_decoration_paths(id);
            if let Some(entry) = self.texts.get_mut(id.as_usize())
                && entry.alive
            {
                entry.glyph_paint_items = built_glyphs;
                entry.decoration_paths = built_decos;
                entry.glyph_paint_items_dirty = false;
            }
        }
    }

    #[inline]
    pub fn glyph_paint_items(&self, id: TextId) -> &[GlyphPaintItem] {
        self.text(id).map_or(&[], |t| &t.glyph_paint_items)
    }

    #[inline]
    pub fn decoration_paths(&self, id: TextId) -> &[TextDecorationPath] {
        self.text(id).map_or(&[], |t| &t.decoration_paths)
    }

    /// Lazily builds and returns cached per-glyph [`GlyphPaintItem`]s for `id`.
    pub fn ensure_glyph_paint_items(&mut self, id: TextId) -> &[GlyphPaintItem] {
        self.prepare_glyph_paint_data(id);
        self.glyph_paint_items(id)
    }

    /// Set `TextStyleDecoration::line` on a `TextStyle`.
    pub fn set_style_decoration_line(&mut self, id: TextStyleId, line: u32) -> Option<TextId> {
        let entry = self.styles.get_mut(id.as_usize())?;
        if !entry.alive || entry.decoration_line == line {
            return None;
        }
        entry.decoration_line = line;
        let owner = entry.owner_text;
        self.mark_layout_dirty(owner);
        Some(owner)
    }

    /// Attach a `TextStyleCssText` record to `id`.
    pub fn attach_style_css_text(&mut self, id: TextStyleId) -> Option<TextId> {
        let entry = self.styles.get_mut(id.as_usize())?;
        if !entry.alive {
            return None;
        }
        entry.has_css_text = true;
        let owner = entry.owner_text;
        self.mark_shape_dirty(owner);
        Some(owner)
    }

    /// Set a `TextStyleCssText` property (`61104 = text-transform`, `61105 = white-space`).
    pub fn set_style_css_text_property(
        &mut self,
        id: TextStyleId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> Option<TextId> {
        let BorrowedValue::Unsigned(v) = value else {
            return None;
        };
        let entry = self.styles.get_mut(id.as_usize())?;
        if !entry.alive {
            return None;
        }
        let next = (v as u8) as u32;
        let changed = match property {
            PROP_TEXT_TRANSFORM => {
                if entry.text_transform != next {
                    entry.text_transform = next;
                    true
                } else {
                    false
                }
            }
            PROP_WHITE_SPACE => {
                if entry.white_space != next {
                    entry.white_space = next;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed {
            entry.has_css_text = true;
            let owner = entry.owner_text;
            self.mark_shape_dirty(owner);
            Some(owner)
        } else {
            None
        }
    }

    /// Shaped display string after CSS `text-transform` and `white-space` processing.
    pub fn display_text(&self, id: TextId) -> String {
        let Some(entry) = self.text(id) else {
            return String::new();
        };
        if !entry.shape_dirty {
            return entry.display_text.clone();
        }
        self.settled_text(id)
    }

    /// Allocate a `TextModifierGroup` attached to `owner_text`.
    pub fn alloc_modifier_group(&mut self, owner_text: TextId, node: NodeIdx) -> u32 {
        let gid = self.modifier_groups.len() as u32;
        self.modifier_groups.push(TextModifierGroupEntry {
            alive: true,
            owner_text,
            node,
            modifier_flags: 0,
            origin_x: 0.0,
            origin_y: 0.0,
            x: 0.0,
            y: 0.0,
            rotation: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            opacity: 1.0,
            ranges: Vec::new(),
        });
        if let Some(t) = self.texts.get_mut(owner_text.as_usize())
            && t.alive
        {
            t.modifier_groups.push(gid);
        }
        self.mark_layout_dirty(owner_text);
        gid
    }

    /// Allocate a `TextModifierRange` attached to `owner_group`.
    pub fn alloc_modifier_range(&mut self, owner_group: u32, node: NodeIdx) -> u32 {
        let rid = self.modifier_ranges.len() as u32;
        self.modifier_ranges.push(TextModifierRangeEntry {
            alive: true,
            owner_group,
            node,
            units: 0,
            range_type: 0,
            mode: 0,
            modify_from: 0.0,
            modify_to: 1.0,
            falloff_from: 0.0,
            falloff_to: 1.0,
            offset: 0.0,
            strength: 1.0,
            clamp: false,
        });
        if let Some(g) = self.modifier_groups.get_mut(owner_group as usize)
            && g.alive
        {
            g.ranges.push(rid);
            let owner_text = g.owner_text;
            self.mark_layout_dirty(owner_text);
        }
        rid
    }

    /// Update a property on a `TextModifierGroup`.
    pub fn set_modifier_group_property(
        &mut self,
        gid: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> Option<TextId> {
        let g = self.modifier_groups.get_mut(gid as usize)?;
        if !g.alive {
            return None;
        }
        let changed = match (property, value) {
            (PROP_MOD_GROUP_FLAGS, BorrowedValue::Unsigned(v)) => {
                let c = g.modifier_flags != v;
                g.modifier_flags = v;
                c
            }
            (PROP_MOD_GROUP_ORIGIN_X, BorrowedValue::Number(v)) => set_f32(&mut g.origin_x, v),
            (PROP_MOD_GROUP_ORIGIN_Y, BorrowedValue::Number(v)) => set_f32(&mut g.origin_y, v),
            (PROP_MOD_GROUP_X, BorrowedValue::Number(v)) => set_f32(&mut g.x, v),
            (PROP_MOD_GROUP_Y, BorrowedValue::Number(v)) => set_f32(&mut g.y, v),
            (PROP_MOD_GROUP_ROTATION, BorrowedValue::Number(v)) => set_f32(&mut g.rotation, v),
            (PROP_MOD_GROUP_SCALE_X, BorrowedValue::Number(v)) => set_f32(&mut g.scale_x, v),
            (PROP_MOD_GROUP_SCALE_Y, BorrowedValue::Number(v)) => set_f32(&mut g.scale_y, v),
            (PROP_MOD_GROUP_OPACITY, BorrowedValue::Number(v)) => set_f32(&mut g.opacity, v),
            _ => false,
        };
        if changed {
            let owner = g.owner_text;
            self.mark_layout_dirty(owner);
            Some(owner)
        } else {
            None
        }
    }

    /// Update a property on a `TextModifierRange`.
    pub fn set_modifier_range_property(
        &mut self,
        rid: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> Option<TextId> {
        let r = self.modifier_ranges.get_mut(rid as usize)?;
        if !r.alive {
            return None;
        }
        let owner_group = r.owner_group;
        let changed = match (property, value) {
            (PROP_MOD_RANGE_UNITS, BorrowedValue::Unsigned(v)) => {
                let c = r.units != v;
                r.units = v;
                c
            }
            (PROP_MOD_RANGE_TYPE, BorrowedValue::Unsigned(v)) => {
                let c = r.range_type != v;
                r.range_type = v;
                c
            }
            (PROP_MOD_RANGE_MODE, BorrowedValue::Unsigned(v)) => {
                let c = r.mode != v;
                r.mode = v;
                c
            }
            (PROP_MOD_RANGE_MODIFY_FROM, BorrowedValue::Number(v)) => {
                set_f32(&mut r.modify_from, v)
            }
            (PROP_MOD_RANGE_MODIFY_TO, BorrowedValue::Number(v)) => set_f32(&mut r.modify_to, v),
            (PROP_MOD_RANGE_FALLOFF_FROM, BorrowedValue::Number(v)) => {
                set_f32(&mut r.falloff_from, v)
            }
            (PROP_MOD_RANGE_FALLOFF_TO, BorrowedValue::Number(v)) => set_f32(&mut r.falloff_to, v),
            (PROP_MOD_RANGE_OFFSET, BorrowedValue::Number(v)) => set_f32(&mut r.offset, v),
            (PROP_MOD_RANGE_STRENGTH, BorrowedValue::Number(v)) => set_f32(&mut r.strength, v),
            (PROP_MOD_RANGE_CLAMP, BorrowedValue::Bool(v)) => {
                let c = r.clamp != v;
                r.clamp = v;
                c
            }
            _ => false,
        };
        if changed && let Some(g) = self.modifier_groups.get(owner_group as usize) {
            let owner = g.owner_text;
            self.mark_layout_dirty(owner);
            return Some(owner);
        }
        None
    }

    /// Hit-test pressable `TextValueRun` glyph boxes in `Text` local coordinates.
    pub fn hit_test_pressable_run(&self, id: TextId, local_pt: Vec2D) -> Option<NodeIdx> {
        let entry = self.text(id)?;
        for &(run_node, bounds) in entry.pressable_run_bounds.iter().rev() {
            if local_pt.x >= bounds.min_x
                && local_pt.x <= bounds.max_x
                && local_pt.y >= bounds.min_y
                && local_pt.y <= bounds.max_y
            {
                return Some(run_node);
            }
        }
        None
    }

    /// Compute the local-space caret rectangle at `codepoint_index`.
    pub fn caret_rect(&self, id: TextId, codepoint_index: usize) -> Option<Aabb> {
        let entry = self.text(id)?;
        let cp = codepoint_index.min(entry.codepoints.len()) as u32;
        let mut y = 0.0f32;
        let align_width = if entry.last_wrap_width >= 0.0 {
            entry.last_wrap_width
        } else {
            entry.bounds.width()
        };
        let mut ellipsis_run = GlyphRun::new(0);
        let mut fallback: Option<Aabb> = None;

        for (pidx, paragraph) in entry.paragraphs.iter().enumerate() {
            let Some(para_lines) = entry.lines.get(pidx) else {
                continue;
            };
            for line in para_lines {
                let ordered = OrderedLine::new(
                    paragraph,
                    line,
                    align_width,
                    entry.align,
                    false,
                    false,
                    &mut ellipsis_run,
                    y + line.baseline,
                );
                let mut x = ordered.start_x();
                let line_top = y + line.top;
                let line_bottom = y + line.bottom;
                let mut itr = ordered.begin();
                let end = ordered.end();
                while itr != end {
                    let run = itr.run();
                    let gi = itr.glyph_index() as usize;
                    let text_idx = run.text_indices.get(gi).copied().unwrap_or(0);
                    let adv = run.advances.get(gi).copied().unwrap_or(0.0);
                    if text_idx == cp {
                        return Some(Aabb::new(x, line_top, x + 1.5, line_bottom));
                    }
                    if text_idx < cp {
                        fallback = Some(Aabb::new(x + adv, line_top, x + adv + 1.5, line_bottom));
                    }
                    x += adv;
                    itr.advance();
                }
                if fallback.is_none() {
                    fallback = Some(Aabb::new(x, line_top, x + 1.5, line_bottom));
                }
            }
            if let Some(last) = para_lines.last() {
                y += last.bottom;
            }
            if pidx.saturating_add(1) < entry.paragraphs.len() {
                y += entry.paragraph_spacing;
            }
        }
        fallback.or_else(|| Some(Aabb::new(0.0, 0.0, 1.5, entry.bounds.height().max(14.0))))
    }

    /// Compute local-space selection highlight rectangles for codepoint range `[start_cp, end_cp)`.
    pub fn selection_rects(&self, id: TextId, start_cp: usize, end_cp: usize) -> Vec<Aabb> {
        let mut out = Vec::new();
        let lo = start_cp.min(end_cp) as u32;
        let hi = start_cp.max(end_cp) as u32;
        if lo == hi {
            return out;
        }
        let Some(entry) = self.text(id) else {
            return out;
        };
        let align_width = if entry.last_wrap_width >= 0.0 {
            entry.last_wrap_width
        } else {
            entry.bounds.width()
        };
        let mut y = 0.0f32;
        let mut ellipsis_run = GlyphRun::new(0);
        for (pidx, paragraph) in entry.paragraphs.iter().enumerate() {
            let Some(para_lines) = entry.lines.get(pidx) else {
                continue;
            };
            for line in para_lines {
                let ordered = OrderedLine::new(
                    paragraph,
                    line,
                    align_width,
                    entry.align,
                    false,
                    false,
                    &mut ellipsis_run,
                    y + line.baseline,
                );
                let mut x = ordered.start_x();
                let mut min_x = f32::INFINITY;
                let mut max_x = f32::NEG_INFINITY;
                let mut itr = ordered.begin();
                let end = ordered.end();
                while itr != end {
                    let run = itr.run();
                    let gi = itr.glyph_index() as usize;
                    let text_idx = run.text_indices.get(gi).copied().unwrap_or(0);
                    let adv = run.advances.get(gi).copied().unwrap_or(0.0);
                    if text_idx >= lo && text_idx < hi {
                        min_x = min_x.min(x);
                        max_x = max_x.max(x + adv);
                    }
                    x += adv;
                    itr.advance();
                }
                if min_x < max_x {
                    out.push(Aabb::new(min_x, y + line.top, max_x, y + line.bottom));
                }
            }
            if let Some(last) = para_lines.last() {
                y += last.bottom;
            }
            if pidx.saturating_add(1) < entry.paragraphs.len() {
                y += entry.paragraph_spacing;
            }
        }
        out
    }

    /// Walk up from `cursor` to find the enclosing `TextId`.
    pub fn find_enclosing_text(tree: &TreeTable, mut cursor: NodeIdx) -> Option<TextId> {
        while cursor.is_some() {
            if tree.kind(cursor) == NodeKind::Text {
                return Some(TextId(tree.payload(cursor)));
            }
            cursor = tree.parent(cursor);
        }
        None
    }

    /// Walk up from `cursor` to find the enclosing `TextStyleId`.
    pub fn find_enclosing_style(tree: &TreeTable, mut cursor: NodeIdx) -> Option<TextStyleId> {
        while cursor.is_some() {
            if tree.kind(cursor) == NodeKind::TextStyle {
                return Some(TextStyleId(tree.payload(cursor)));
            }
            cursor = tree.parent(cursor);
        }
        None
    }

    /// Read a variable-font axis entry's current value by axis pool ID.
    #[inline]
    pub fn axis_value(&self, id: u32) -> Option<f32> {
        self.axes
            .get(id as usize)
            .filter(|a| a.alive)
            .map(|a| a.value)
    }

    /// Read a variable-font axis value (e.g. `wght` = `u32::from_be_bytes(*b"wght")`) on `id`.
    pub fn style_axis_value(&self, id: TextStyleId, tag: u32) -> Option<f32> {
        let style = self.style(id)?;
        style.axes.iter().find_map(|&axis_id| {
            let axis = self.axes.get(axis_id as usize).filter(|a| a.alive)?;
            (axis.tag == tag).then_some(axis.value)
        })
    }

    /// Whether a font asset with `asset_id` is currently registered in this table.
    #[inline]
    pub fn has_font_asset(&self, asset_id: u32) -> bool {
        self.fonts.contains_key(&asset_id)
    }

    /// Concatenated text across all live runs of `TextId` in run order.
    pub fn settled_text(&self, id: TextId) -> String {
        let Some(text) = self.text(id) else {
            return String::new();
        };
        let mut out = String::new();
        for &run_id in &text.runs {
            if let Some(run) = self.runs.get(run_id.as_usize()).filter(|r| r.alive) {
                out.push_str(&run.text);
            }
        }
        out
    }

    /// First shaped line's baseline Y in local text coordinates, if shaped.
    pub fn first_baseline(&self, id: TextId) -> Option<f32> {
        let entry = self.text(id)?;
        let line = entry.lines.first()?.first()?;
        let box_height = if entry.layout_height.is_finite() && entry.layout_height > 0.0 {
            entry.layout_height
        } else if entry.sizing == TextSizing::Fixed && entry.height > 0.0 {
            entry.height
        } else {
            0.0
        };
        let y_offset = if box_height > entry.bounds.height() {
            match entry.vertical_align {
                VerticalTextAlign::Middle => (box_height - entry.bounds.height()) * 0.5,
                VerticalTextAlign::Bottom => box_height - entry.bounds.height(),
                VerticalTextAlign::Top | VerticalTextAlign::Unknown(_) => 0.0,
            }
        } else {
            0.0
        };
        Some(y_offset + line.baseline)
    }

    /// First live run's `TextStyleId` on `id`, if any.
    pub fn first_run_style(&self, id: TextId) -> Option<TextStyleId> {
        let text = self.text(id)?;
        text.runs.iter().find_map(|&run_id| {
            let run = self.runs.get(run_id.as_usize()).filter(|r| r.alive)?;
            (run.style_id != TextStyleId::NONE).then_some(run.style_id)
        })
    }

    /// Shape a single-line `TextInput` using its child `TextStyle` with CSS line-box metrics
    /// (left-aligned, intrinsic width).
    pub fn shape_text_input(
        &mut self,
        style_id: Option<TextStyleId>,
        display_text: &str,
    ) -> TextInputShaped {
        self.shape_text_input_aligned(style_id, display_text, 0, 0.0)
    }

    /// Shape a single-line `TextInput` using its child `TextStyle`, honoring
    /// horizontal alignment (`0=Left, 1=Right, 2=Center`) inside `box_width`.
    pub fn shape_text_input_aligned(
        &mut self,
        style_id: Option<TextStyleId>,
        display_text: &str,
        align_value: u32,
        box_width: f32,
    ) -> TextInputShaped {
        if let Some(sid) = style_id {
            let _ = self.resolve_style_font(sid);
        }
        self.shape_text_input_readonly(style_id, display_text, align_value, box_width)
    }

    /// Read-only variant of [`Self::shape_text_input_aligned`] for immutable scene queries.
    pub fn shape_text_input_readonly(
        &self,
        style_id: Option<TextStyleId>,
        display_text: &str,
        align_value: u32,
        box_width: f32,
    ) -> TextInputShaped {
        let align = match align_value {
            1 => TextAlign::Right,
            2 => TextAlign::Center,
            _ => TextAlign::Left,
        };
        let box_w = if box_width.is_finite() && box_width > 0.0 {
            box_width
        } else {
            0.0
        };
        let empty_start_x = match align {
            TextAlign::Right => box_w,
            TextAlign::Center => box_w * 0.5,
            TextAlign::Left | TextAlign::Unknown(_) => 0.0,
        };
        let Some((font, font_size, line_height, letter_spacing)) = style_id
            .and_then(|sid| {
                let font = self.resolve_style_font_readonly(sid)?;
                let style = self.styles.get(sid.as_usize()).filter(|s| s.alive)?;
                Some((
                    font,
                    style.font_size,
                    style.line_height,
                    style.letter_spacing,
                ))
            })
            .or_else(|| {
                let font = self
                    .default_font
                    .clone()
                    .or_else(|| self.fonts.values().next().cloned())?;
                let (font_size, line_height, letter_spacing) = style_id
                    .and_then(|sid| self.styles.get(sid.as_usize()).filter(|s| s.alive))
                    .map_or((17.0, -1.0, 0.0), |s| {
                        (s.font_size, s.line_height, s.letter_spacing)
                    });
                Some((font, font_size, line_height, letter_spacing))
            })
        else {
            let font_size = style_id
                .and_then(|sid| self.style(sid))
                .map_or(17.0, |s| s.font_size);
            return TextInputShaped {
                paragraphs: Vec::new(),
                lines: Vec::new(),
                width: 0.0,
                layout_width: box_w,
                height: font_size,
                baseline: font_size * 0.8,
                align,
                char_xs: vec![empty_start_x; display_text.chars().count() + 1],
            };
        };
        let strut = TextRun {
            font: Some(font.clone()),
            size: font_size,
            line_height,
            letter_spacing: 0.0,
            unichar_count: 0,
            script: 0,
            style_id: 0,
            level: 0,
            shape_at_size: true,
            disable_ligatures: false,
        };
        let css_metrics = font.css_line_metrics(font_size);
        let strut_height = if line_height >= 0.0 {
            line_height
        } else {
            (-css_metrics.ascent + css_metrics.descent).max(font_size)
        };
        let strut_baseline = if line_height >= 0.0 {
            let half_leading = (line_height - (-css_metrics.ascent + css_metrics.descent)) * 0.5;
            -css_metrics.ascent + half_leading
        } else {
            -css_metrics.ascent
        };
        if display_text.is_empty() {
            return TextInputShaped {
                paragraphs: Vec::new(),
                lines: Vec::new(),
                width: 0.0,
                layout_width: box_w,
                height: strut_height,
                baseline: strut_baseline,
                align,
                char_xs: vec![empty_start_x],
            };
        }
        let codepoints: Vec<Unichar> = display_text.chars().map(u32::from).collect();
        let char_count = codepoints.len();
        let runs = vec![TextRun {
            font: Some(font.clone()),
            size: font_size,
            line_height,
            letter_spacing,
            unichar_count: char_count as u32,
            script: 0,
            style_id: 0,
            level: 0,
            shape_at_size: true,
            disable_ligatures: false,
        }];
        let paragraphs = font.shape_text(&codepoints, &runs, 0);
        let mut lines = Vec::with_capacity(paragraphs.len());
        let mut max_w = 0.0f32;
        let mut total_h = 0.0f32;
        let mut first_baseline = strut_baseline;
        for (pidx, paragraph) in paragraphs.iter().enumerate() {
            let mut para_lines = GlyphLine::break_lines_with_word_break(
                &paragraph.runs,
                -1.0,
                TextWordBreak::BreakWord,
            );
            let para_w = GlyphLine::compute_max_width(&para_lines, &paragraph.runs);
            max_w = max_w.max(para_w);
            GlyphLine::compute_css_line_spacing(
                &mut para_lines,
                &paragraph.runs,
                box_w.max(para_w),
                align,
                &strut,
            );
            if pidx == 0
                && let Some(first) = para_lines.first()
            {
                first_baseline = first.baseline;
            }
            if let Some(last) = para_lines.last() {
                total_h += last.bottom;
            }
            lines.push(para_lines);
        }
        let height = if total_h > 0.0 { total_h } else { strut_height };
        let layout_width = box_w.max(max_w);
        let mut char_xs = vec![0.0f32; char_count + 1];
        let mut start_x = 0.0f32;
        let mut cursor_x = 0.0f32;
        let mut filled = vec![false; char_count + 1];
        let mut ellipsis_run = GlyphRun::new(0);
        if let (Some(paragraph), Some(line)) =
            (paragraphs.first(), lines.first().and_then(|pl| pl.first()))
        {
            let ordered = OrderedLine::new(
                paragraph,
                line,
                layout_width,
                align,
                false,
                true,
                &mut ellipsis_run,
                line.baseline,
            );
            start_x = ordered.start_x();
            cursor_x = start_x;
            char_xs[0] = start_x;
            filled[0] = true;
            let mut itr = ordered.begin();
            let end = ordered.end();
            while itr != end {
                let run = itr.run();
                let gi = itr.glyph_index() as usize;
                let adv = run.advances.get(gi).copied().unwrap_or(0.0);
                let cp_idx = run.text_indices.get(gi).copied().unwrap_or(0) as usize;
                if cp_idx <= char_count && !filled[cp_idx] {
                    char_xs[cp_idx] = cursor_x;
                    filled[cp_idx] = true;
                }
                cursor_x += adv;
                if cp_idx + 1 <= char_count {
                    char_xs[cp_idx + 1] = cursor_x;
                    filled[cp_idx + 1] = true;
                }
                itr.advance();
            }
        } else {
            char_xs[0] = start_x;
            filled[0] = true;
        }
        for i in 1..=char_count {
            if !filled[i] {
                char_xs[i] = char_xs[i - 1];
            }
        }
        let run_width = (cursor_x - start_x).max(max_w);
        char_xs[char_count] = start_x + run_width;
        TextInputShaped {
            paragraphs,
            lines,
            width: run_width,
            layout_width: box_w.max(run_width),
            height,
            baseline: first_baseline,
            align,
            char_xs,
        }
    }

    /// Taffy measure callback for a `TextInput` leaf.
    pub fn measure_text_input_for_taffy(
        &mut self,
        style_id: Option<TextStyleId>,
        display_text: &str,
        known_dimensions: Size<Option<f32>>,
    ) -> Size<f32> {
        let shaped = self.shape_text_input(style_id, display_text);
        Size {
            width: known_dimensions.width.unwrap_or(shaped.width),
            height: known_dimensions.height.unwrap_or(shaped.height),
        }
    }
}

/// Shaped single-line layout for a `TextInput` (used for Taffy measure, caret hit-testing, and draw).
pub struct TextInputShaped {
    pub paragraphs: Vec<Paragraph>,
    pub lines: Vec<Vec<GlyphLine>>,
    pub width: f32,
    pub layout_width: f32,
    pub height: f32,
    pub baseline: f32,
    pub align: TextAlign,
    /// X offset for each character boundary `0..=char_count`.
    pub char_xs: Vec<f32>,
}

impl TextInputShaped {
    /// X position for character index `char_idx` (clamped to `0..=len`).
    #[inline]
    pub fn x_for_char(&self, char_idx: usize) -> f32 {
        self.char_xs
            .get(char_idx)
            .or_else(|| self.char_xs.last())
            .copied()
            .unwrap_or(0.0)
    }

    /// Nearest character boundary to local coordinate `x`.
    pub fn char_for_x(&self, x: f32) -> usize {
        if self.char_xs.len() <= 1 || x <= self.char_xs[0] {
            return 0;
        }
        let mut best = 0usize;
        let mut best_dist = (x - self.char_xs[0]).abs();
        for (i, &cx) in self.char_xs.iter().enumerate().skip(1) {
            let d = (x - cx).abs();
            if d < best_dist {
                best_dist = d;
                best = i;
            }
        }
        best
    }

    /// Build glyph outline `RawPath` for the shaped text input.
    pub fn build_glyph_path(&self, out: &mut RawPath) -> bool {
        out.rewind();
        let mut has_glyphs = false;
        let mut ellipsis_run = GlyphRun::new(0);
        let mut y = 0.0f32;
        let line_width = self.layout_width.max(self.width);
        for (pidx, paragraph) in self.paragraphs.iter().enumerate() {
            let Some(para_lines) = self.lines.get(pidx) else {
                continue;
            };
            for line in para_lines {
                let ordered = OrderedLine::new(
                    paragraph,
                    line,
                    line_width,
                    self.align,
                    false,
                    true,
                    &mut ellipsis_run,
                    y + line.baseline,
                );
                let mut x = ordered.start_x();
                let baseline_y = ordered.y();
                let mut itr = ordered.begin();
                let end = ordered.end();
                while itr != end {
                    let run = itr.run();
                    let gi = itr.glyph_index() as usize;
                    if let Some(font) = run.font.as_ref()
                        && gi < run.glyphs.len()
                    {
                        let adv = run.advances.get(gi).copied().unwrap_or(0.0);
                        if run.glyph_render_kind(gi) == GlyphRenderKind::Outline {
                            let glyph_id = run.glyphs[gi];
                            let offset = run.offsets.get(gi).copied().unwrap_or_default();
                            let glyph_path = font.glyph_path(glyph_id);
                            if !glyph_path.empty() {
                                let mat = Mat2D::new(
                                    run.size,
                                    0.0,
                                    0.0,
                                    run.size,
                                    x + offset.x,
                                    baseline_y + offset.y,
                                );
                                out.add_path(&glyph_path, Some(&mat));
                                has_glyphs = true;
                            }
                        }
                        x += adv;
                    }
                    itr.advance();
                }
            }
            if let Some(last) = para_lines.last() {
                y += last.bottom;
            }
        }
        has_glyphs
    }
}

impl Default for TextTable {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn set_f32(slot: &mut f32, value: f32) -> bool {
    if slot.to_bits() != value.to_bits() {
        *slot = value;
        true
    } else {
        false
    }
}

fn add_rect_quad(out: &mut RawPath, x: f32, y: f32, w: f32, h: f32) {
    out.move_to(x, y);
    out.line_to(x + w, y);
    out.line_to(x + w, y + h);
    out.line_to(x, y + h);
    out.close();
}

#[derive(Clone, Copy, Debug)]
struct GlyphModifierSample {
    dx: f32,
    dy: f32,
    scale_x: f32,
    scale_y: f32,
    opacity: f32,
}

impl Default for GlyphModifierSample {
    fn default() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            opacity: 1.0,
        }
    }
}

fn compute_glyph_modifiers(
    codepoints: &[Unichar],
    group_ids: &[u32],
    groups: &[TextModifierGroupEntry],
    ranges: &[TextModifierRangeEntry],
) -> Vec<GlyphModifierSample> {
    let n = codepoints.len();
    let mut out = vec![GlyphModifierSample::default(); n];
    // Precompute whitespace-delimited word indices for `units == 2` (words).
    let mut word_of_cp: Vec<Option<usize>> = vec![None; n];
    let mut word_count = 0usize;
    let mut in_word = false;
    for (i, &cp) in codepoints.iter().enumerate() {
        let is_ws = char::from_u32(cp).is_none_or(char::is_whitespace);
        if is_ws {
            in_word = false;
        } else {
            if !in_word {
                in_word = true;
                word_count += 1;
            }
            word_of_cp[i] = Some(word_count - 1);
        }
    }

    for &gid in group_ids {
        let Some(g) = groups.get(gid as usize).filter(|g| g.alive) else {
            continue;
        };
        let mut coverage = vec![0.0f32; n];
        for (ri, &rid) in g.ranges.iter().enumerate() {
            let Some(r) = ranges.get(rid as usize).filter(|r| r.alive) else {
                continue;
            };
            let from = r.modify_from + r.offset;
            let to = r.modify_to + r.offset;
            for i in 0..n {
                let pos = match r.units {
                    // Words (`units == 2`): normalized center `(word_idx + 0.5) / word_count`.
                    2 => {
                        let Some(w) = word_of_cp[i] else {
                            continue;
                        };
                        if word_count == 0 {
                            continue;
                        }
                        if r.range_type == 1 {
                            w as f32 + 0.5
                        } else {
                            (w as f32 + 0.5) / word_count as f32
                        }
                    }
                    // Characters (`units == 0 | 1`).
                    _ => {
                        if r.range_type == 1 {
                            i as f32 + 0.5
                        } else {
                            (i as f32 + 0.5) / n.max(1) as f32
                        }
                    }
                };
                let raw = if pos >= from && pos <= to {
                    r.strength
                } else {
                    0.0
                };
                let val = if r.clamp { raw.clamp(0.0, 1.0) } else { raw };
                coverage[i] = if ri == 0 {
                    val
                } else {
                    match r.mode {
                        1 => coverage[i] - val,
                        2 => coverage[i] * val,
                        3 => coverage[i].min(val),
                        4 => coverage[i].max(val),
                        5 => (coverage[i] - val).abs(),
                        _ => coverage[i] + val,
                    }
                };
            }
        }
        let flags = g.modifier_flags;
        for i in 0..n {
            let cov = coverage[i].clamp(0.0, 1.0);
            if (flags & MOD_FLAG_TRANSLATION) != 0 {
                out[i].dx += g.x * cov;
                out[i].dy += g.y * cov;
            }
            if (flags & MOD_FLAG_SCALE) != 0 {
                out[i].scale_x *= 1.0 + (g.scale_x - 1.0) * cov;
                out[i].scale_y *= 1.0 + (g.scale_y - 1.0) * cov;
            }
            if (flags & MOD_FLAG_OPACITY) != 0 {
                let factor = if (flags & MOD_FLAG_INVERT_OPACITY) != 0 {
                    1.0 + (g.opacity - 1.0) * cov
                } else {
                    1.0 + (g.opacity - 1.0) * (1.0 - cov)
                };
                out[i].opacity *= factor.clamp(0.0, 1.0);
            }
        }
    }
    out
}

/// Apply CSS Text 3 `text-transform` (`0=none, 1=uppercase, 2=lowercase, 3=capitalize`)
/// and `white-space` (`0=normal, 1=pre, 2=nowrap, 3=pre-line, 4=pre-wrap`) to a run.
fn apply_css_text_transform(source: &str, text_transform: u32, white_space: u32) -> String {
    let collapse = matches!(white_space, 0 | 2 | 3 | 4);
    let collapse_newlines = matches!(white_space, 0 | 2 | 4);

    // Step 1: whitespace normalization (matching CSS Text 3 / `css_text.rs`).
    let mut normalized = String::with_capacity(source.len());
    let chars: Vec<char> = source.chars().collect();
    let mut prev_collapsible_space = false;
    let mut i = 0;
    while i < chars.len() {
        let mut ch = chars[i];
        if ch == '\r' {
            if chars.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            ch = '\n';
        } else if ch == '\u{c}' {
            ch = '\n';
        }
        if collapse && (ch == ' ' || ch == '\t' || (ch == '\n' && collapse_newlines)) {
            if !normalized.is_empty() && !prev_collapsible_space && !normalized.ends_with('\n') {
                normalized.push(' ');
                prev_collapsible_space = true;
            }
        } else if ch == '\n' {
            if prev_collapsible_space {
                normalized.pop();
                prev_collapsible_space = false;
            }
            normalized.push('\n');
        } else {
            prev_collapsible_space = false;
            normalized.push(ch);
        }
        i += 1;
    }
    if prev_collapsible_space {
        normalized.pop();
    }

    // Step 2: `text-transform`.
    match text_transform {
        1 => normalized.to_uppercase(),
        2 => normalized.to_lowercase(),
        3 => {
            let mut out = String::with_capacity(normalized.len());
            let mut in_word = false;
            let nchars: Vec<char> = normalized.chars().collect();
            for (idx, &ch) in nchars.iter().enumerate() {
                let first = !in_word && ch.is_alphabetic();
                if first && ch.is_lowercase() {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                } else {
                    out.push(ch);
                }
                if ch.is_alphanumeric() {
                    in_word = true;
                } else if !(matches!(ch, '\'' | '\u{2019}')
                    && in_word
                    && nchars.get(idx + 1).is_some_and(|c| c.is_alphabetic()))
                {
                    in_word = false;
                }
            }
            out
        }
        _ => normalized,
    }
}
