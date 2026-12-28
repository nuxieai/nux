//! Reverse paint-order hit-testing, pressable state + pressed look overrides,
//! keyboard focus management, and flat `TextInput` editing (`InputTable`).

use crate::compact_map::CompactU64HashMap;

use nux_kernels::css_layout::paint::overflow_clip_contains;
use nux_kernels::math::{aabb::Aabb, mat2d::Mat2D, vec2d::Vec2D};
use nux_render_api::ColorInt;

use crate::draw_order::{DrawOrder, NodeIsolation};
use crate::id::{BoxId, DragId, NodeIdx, ScrollId, TextId, TextInputId};
use crate::layout::LayoutTable;
use crate::nxcb::BorrowedValue;
use crate::scroll::{
    DEFAULT_EDGE_POP_INSET, DragAnim, DragReleasePending, IOS_SINGLE_AXIS_ANGLE_TAN,
    ImpulseVelocityTracker, LIFT_STILL_S, PresentationDragPhase, PresentationDragReport,
    SWIPE_PAST_RESISTANCE, ScrollPlatform, ScrollTable, SwipeReport, TransitionDragConfig,
    TransitionDragMode, VelocityEstimator, rubberband_displacement,
};
use crate::semantics::SemanticsTable;
use crate::shader::ShaderTable;
use crate::text::TextTable;
use crate::transform::TransformTable;
use crate::tree::{NodeFlags, NodeKind, TreeTable};

/// Schema type key for `TextInput`.
pub const TYPE_TEXT_INPUT: u16 = 569;

/// Schema property keys for `TextInput` (569).
pub const PROP_TEXT_INPUT_ALIGN: u16 = 222;
pub const PROP_TEXT_INPUT_MAX_CHARS: u16 = 489;
pub const PROP_TEXT_INPUT_MAX_LINES: u16 = 490;
pub const PROP_TEXT_INPUT_TEXT: u16 = 817;
pub const PROP_TEXT_INPUT_MULTILINE: u16 = 979;
pub const PROP_TEXT_INPUT_OBSCURED: u16 = 1095;
pub const PROP_TEXT_INPUT_SELECT_ALL_ON_FOCUS: u16 = 1099;

/// Visual overrides applied while a pressable box is actively held down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressedLook {
    pub background_color: Option<ColorInt>,
    pub opacity: Option<f32>,
    pub scale: Option<f32>,
}

/// Result returned by pointer dispatch (`pointer_down`, `pointer_move`, `pointer_up`, `pointer_cancel`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerOutcome {
    pub hit: Option<NodeIdx>,
    pub pressed_node: Option<NodeIdx>,
    pub clicked_node: Option<NodeIdx>,
    pub focused_node: Option<NodeIdx>,
    pub tapped_text_input: Option<(NodeIdx, Vec2D)>,
    pub scroll_active: Option<ScrollId>,
    /// `true` on the pointer-move event that crossed the scroll threshold and
    /// took ownership of the pointer (listed once in `taken_pointer_ids`).
    pub scroll_just_started: bool,
    pub drag_active: Option<DragId>,
    pub swipe: Option<SwipeReport>,
    pub presentation_drag: Option<PresentationDragReport>,
    pub slide: Option<(NodeIdx, f32)>,
    pub orbit_active: Option<NodeIdx>,
    pub script_captured: Option<NodeIdx>,
}

impl PointerOutcome {
    /// Returns `true` when the pointer event landed on or engaged an interactive
    /// target (pressable, text input, scroll container, drag source, presentation drag, slider, orbit 3D model, captured script/scene3d, or swipe)
    /// rather than an inert background node.
    #[inline]
    pub fn is_interactive_hit(&self) -> bool {
        self.pressed_node.is_some()
            || self.clicked_node.is_some()
            || self.tapped_text_input.is_some()
            || self.scroll_active.is_some()
            || self.drag_active.is_some()
            || self.swipe.is_some()
            || self.presentation_drag.is_some()
            || self.slide.is_some()
            || self.orbit_active.is_some()
            || self.script_captured.is_some()
    }
}

pub struct TextInputEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub text: String,
    pub cursor_byte: usize,
    pub selection_anchor_byte: usize,
    pub max_characters: u32,
    pub max_lines: u32,
    pub align_value: u32,
    pub multiline: bool,
    pub obscured: bool,
    pub select_all_on_focus: bool,
    pub marked_range: Option<(usize, usize)>,
    pub pre_mark_text: Option<String>,
    pre_mark_selection: (usize, usize),
    pub held_outside_text: Option<String>,
    pub caret_blink_elapsed: f32,
    undo_stack: Vec<(String, usize, usize)>,
    redo_stack: Vec<(String, usize, usize)>,
}

impl TextInputEntry {
    pub const CARET_BLINK_PERIOD_SECONDS: f32 = 0.5;

    #[inline]
    pub fn caret_visible(&self) -> bool {
        let phase = (self.caret_blink_elapsed / Self::CARET_BLINK_PERIOD_SECONDS).floor() as u64;
        phase.is_multiple_of(2)
    }

    #[inline]
    pub fn reset_caret_blink(&mut self) {
        self.caret_blink_elapsed = 0.0;
    }

    /// Length of `self.text` in UTF-16 code units.
    #[inline]
    pub fn utf16_len(&self) -> usize {
        self.text.encode_utf16().count()
    }

    /// Convert a byte offset in `self.text` to a UTF-16 code-unit offset.
    #[inline]
    pub fn byte_to_utf16(&self, byte_offset: usize) -> usize {
        let clamped = clamp_char_boundary(&self.text, byte_offset);
        self.text[..clamped].encode_utf16().count()
    }

    /// Ordered `(start, end)` selection range in UTF-16 code units.
    #[inline]
    pub fn selection_utf16_range(&self) -> (usize, usize) {
        let (lo, hi) = self.selection_byte_range();
        (self.byte_to_utf16(lo), self.byte_to_utf16(hi))
    }

    /// Ordered `(start, end)` marked composition range in UTF-16 code units, if composing.
    #[inline]
    pub fn marked_utf16_range(&self) -> Option<(usize, usize)> {
        self.marked_range
            .map(|(lo, hi)| (self.byte_to_utf16(lo), self.byte_to_utf16(hi)))
    }

    /// Returns the ordered `(lo, hi)` byte range of the current selection.
    #[inline]
    pub fn selection_byte_range(&self) -> (usize, usize) {
        let a = clamp_char_boundary(&self.text, self.cursor_byte);
        let b = clamp_char_boundary(&self.text, self.selection_anchor_byte);
        (a.min(b), a.max(b))
    }

    fn push_undo(&mut self) {
        self.undo_stack.push((
            self.text.clone(),
            self.cursor_byte,
            self.selection_anchor_byte,
        ));
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn insert_str(&mut self, s: &str) -> bool {
        if s.is_empty() {
            return false;
        }
        let filtered = normalize_text_for_field(s, self.multiline);
        if filtered.is_empty() {
            return false;
        }
        let (sel_lo, sel_hi) = if let Some((m_lo, m_hi)) = self.marked_range.take() {
            self.pre_mark_text = None;
            self.held_outside_text = None;
            (
                clamp_char_boundary(&self.text, m_lo),
                clamp_char_boundary(&self.text, m_hi),
            )
        } else {
            self.selection_byte_range()
        };
        let has_selection = sel_lo < sel_hi;
        let to_insert: String = if self.max_characters > 0 {
            // HTML / web `maxlength` counts UTF-16 code units, keeping whole
            // scalar values while they fit (matching `lengths.tsv`).
            let before_utf16: usize = self.text[..sel_lo].encode_utf16().count();
            let after_utf16: usize = self.text[sel_hi..].encode_utf16().count();
            let mut room =
                (self.max_characters as usize).saturating_sub(before_utf16 + after_utf16);
            let mut kept = String::new();
            for ch in filtered.chars() {
                let u16_len = ch.len_utf16();
                if u16_len > room {
                    break;
                }
                room -= u16_len;
                kept.push(ch);
            }
            kept
        } else {
            filtered
        };
        if to_insert.is_empty() && !has_selection {
            return false;
        }
        self.push_undo();
        if has_selection {
            self.text.drain(sel_lo..sel_hi);
            self.cursor_byte = sel_lo;
            self.selection_anchor_byte = sel_lo;
        }
        self.text.insert_str(self.cursor_byte, &to_insert);
        self.cursor_byte += to_insert.len();
        self.selection_anchor_byte = self.cursor_byte;
        self.reset_caret_blink();
        true
    }

    pub fn backspace(&mut self) -> bool {
        self.marked_range = None;
        self.pre_mark_text = None;
        self.held_outside_text = None;
        if self.cursor_byte != self.selection_anchor_byte {
            self.push_undo();
            self.reset_caret_blink();
            return self.delete_selection();
        }
        if self.cursor_byte == 0 {
            return false;
        }
        self.push_undo();
        let prev = prev_char_boundary(&self.text, self.cursor_byte);
        self.text.drain(prev..self.cursor_byte);
        self.cursor_byte = prev;
        self.selection_anchor_byte = prev;
        self.reset_caret_blink();
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        self.marked_range = None;
        self.pre_mark_text = None;
        self.held_outside_text = None;
        if self.cursor_byte != self.selection_anchor_byte {
            self.push_undo();
            self.reset_caret_blink();
            return self.delete_selection();
        }
        if self.cursor_byte >= self.text.len() {
            return false;
        }
        self.push_undo();
        let next = next_char_boundary(&self.text, self.cursor_byte);
        self.text.drain(self.cursor_byte..next);
        self.reset_caret_blink();
        true
    }

    pub fn select_all(&mut self) {
        self.selection_anchor_byte = 0;
        self.cursor_byte = self.text.len();
        self.reset_caret_blink();
    }

    /// Select a UTF-16 range `(start, end)`, clamping to valid scalar boundaries.
    pub fn select_utf16(&mut self, start_utf16: usize, end_utf16: usize) {
        if start_utf16 == end_utf16 {
            let b = utf16_to_byte_floor(&self.text, start_utf16);
            self.selection_anchor_byte = b;
            self.cursor_byte = b;
        } else if start_utf16 < end_utf16 {
            self.selection_anchor_byte = utf16_to_byte_floor(&self.text, start_utf16);
            self.cursor_byte = utf16_to_byte_ceil(&self.text, end_utf16);
        } else {
            self.selection_anchor_byte = utf16_to_byte_ceil(&self.text, start_utf16);
            self.cursor_byte = utf16_to_byte_floor(&self.text, end_utf16);
        }
        self.reset_caret_blink();
    }

    /// Replace a UTF-16 range `(start, end)` with `replacement` (applying one-line
    /// normalization and UTF-16 `max_characters`). Returns `true` when text changed.
    pub fn replace_utf16(
        &mut self,
        start_utf16: usize,
        end_utf16: usize,
        replacement: &str,
    ) -> bool {
        self.marked_range = None;
        self.pre_mark_text = None;
        self.held_outside_text = None;
        let normalized = normalize_text_for_field(replacement, self.multiline);
        let (lo_u16, hi_u16) = (start_utf16.min(end_utf16), start_utf16.max(end_utf16));
        let lo = utf16_to_byte_floor(&self.text, lo_u16);
        let hi = if lo_u16 == hi_u16 {
            lo
        } else {
            utf16_to_byte_ceil(&self.text, hi_u16)
        };
        let to_insert: String = if self.max_characters > 0 {
            let before_utf16 = self.text[..lo].encode_utf16().count();
            let after_utf16 = self.text[hi..].encode_utf16().count();
            let mut room =
                (self.max_characters as usize).saturating_sub(before_utf16 + after_utf16);
            let mut kept = String::new();
            for ch in normalized.chars() {
                let u16_len = ch.len_utf16();
                if u16_len > room {
                    break;
                }
                room -= u16_len;
                kept.push(ch);
            }
            kept
        } else {
            normalized
        };
        let changed = self.text[lo..hi] != to_insert;
        if changed {
            self.push_undo();
            self.text.replace_range(lo..hi, &to_insert);
        }
        let next_caret = lo + to_insert.len();
        self.cursor_byte = next_caret;
        self.selection_anchor_byte = next_caret;
        self.reset_caret_blink();
        changed
    }

    /// Begin or update IME marked composition text without applying `max_characters`
    /// while composing. `sel_start_utf16..sel_end_utf16` is relative to `marked_text`.
    /// Returns `(dirty, ended_with_change)` where `dirty` indicates text/layout
    /// changed (including flushing held outside text) and `ended_with_change` is
    /// `true` when ending composition with empty text left the field value
    /// different from before composition began.
    pub fn set_marked_text(
        &mut self,
        marked_text: &str,
        sel_start_utf16: usize,
        sel_end_utf16: usize,
    ) -> (bool, bool) {
        let normalized = normalize_text_for_field(marked_text, self.multiline);
        let (rep_lo, rep_hi) = if let Some((m_lo, m_hi)) = self.marked_range {
            (
                clamp_char_boundary(&self.text, m_lo),
                clamp_char_boundary(&self.text, m_hi),
            )
        } else {
            self.pre_mark_text = Some(self.text.clone());
            self.pre_mark_selection = (self.selection_anchor_byte, self.cursor_byte);
            self.selection_byte_range()
        };
        let text_changed = self.text[rep_lo..rep_hi] != normalized;
        if text_changed {
            self.text.replace_range(rep_lo..rep_hi, &normalized);
        }
        let mut flushed = false;
        let mut ended_with_change = false;
        if normalized.is_empty() {
            self.marked_range = None;
            let prev_before_mark = self.pre_mark_text.take();
            self.cursor_byte = rep_lo;
            self.selection_anchor_byte = rep_lo;
            if let Some(held) = self.held_outside_text.take() {
                flushed = self.apply_outside_text(&held);
            }
            if prev_before_mark.is_some_and(|p| p != self.text) {
                ended_with_change = true;
            }
        } else {
            let new_hi = rep_lo + normalized.len();
            self.marked_range = Some((rep_lo, new_hi));
            let sub = &self.text[rep_lo..new_hi];
            let (s_byte, e_byte) = if sel_start_utf16 == sel_end_utf16 {
                let b = utf16_to_byte_floor(sub, sel_start_utf16);
                (b, b)
            } else if sel_start_utf16 < sel_end_utf16 {
                (
                    utf16_to_byte_floor(sub, sel_start_utf16),
                    utf16_to_byte_ceil(sub, sel_end_utf16),
                )
            } else {
                (
                    utf16_to_byte_ceil(sub, sel_start_utf16),
                    utf16_to_byte_floor(sub, sel_end_utf16),
                )
            };
            self.selection_anchor_byte = rep_lo + s_byte;
            self.cursor_byte = rep_lo + e_byte;
        }
        self.reset_caret_blink();
        (text_changed || flushed, ended_with_change)
    }

    /// Commit active IME composition: apply UTF-16 `max_characters` cut to the
    /// committed run only, then flush any `held_outside_text` received while composing.
    /// Returns `true` if composition was active or held text changed the field.
    pub fn commit_marked_text(&mut self) -> bool {
        let Some((raw_lo, raw_hi)) = self.marked_range.take() else {
            if let Some(held) = self.held_outside_text.take() {
                return self.apply_outside_text(&held);
            }
            return false;
        };
        if let Some(prev) = self.pre_mark_text.take() {
            let (prev_anchor, prev_cursor) = self.pre_mark_selection;
            self.undo_stack.push((prev, prev_cursor, prev_anchor));
            if self.undo_stack.len() > 64 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
        }
        let m_lo = clamp_char_boundary(&self.text, raw_lo);
        let mut m_hi = clamp_char_boundary(&self.text, raw_hi).max(m_lo);
        if self.max_characters > 0 {
            let before_utf16 = self.text[..m_lo].encode_utf16().count();
            let after_utf16 = self.text[m_hi..].encode_utf16().count();
            let room = (self.max_characters as usize).saturating_sub(before_utf16 + after_utf16);
            let mut kept_bytes = 0usize;
            let mut used_utf16 = 0usize;
            for (bidx, ch) in self.text[m_lo..m_hi].char_indices() {
                let u16_len = ch.len_utf16();
                if used_utf16 + u16_len > room {
                    break;
                }
                used_utf16 += u16_len;
                kept_bytes = bidx + ch.len_utf8();
            }
            if kept_bytes < m_hi - m_lo {
                self.text.drain((m_lo + kept_bytes)..m_hi);
                m_hi = m_lo + kept_bytes;
            }
        }
        self.cursor_byte = m_hi;
        self.selection_anchor_byte = m_hi;
        if let Some(held) = self.held_outside_text.take() {
            self.apply_outside_text(&held);
        }
        self.reset_caret_blink();
        true
    }

    /// Cancel active IME composition, restoring `pre_mark_text` and flushing any
    /// `held_outside_text` received during composition.
    pub fn cancel_marked_text(&mut self) -> bool {
        let was_marked = self.marked_range.take().is_some();
        if let Some(prev) = self.pre_mark_text.take() {
            self.text = prev;
            let (anchor, cursor) = self.pre_mark_selection;
            self.selection_anchor_byte = clamp_char_boundary(&self.text, anchor);
            self.cursor_byte = clamp_char_boundary(&self.text, cursor);
        }
        let flushed = if let Some(held) = self.held_outside_text.take() {
            self.apply_outside_text(&held)
        } else {
            false
        };
        if was_marked || flushed {
            self.reset_caret_blink();
        }
        was_marked || flushed
    }

    /// Apply an external `PROP_TEXT_INPUT_TEXT` write while not composing,
    /// preserving or clamping caret and selection cleanly.
    pub fn apply_outside_text(&mut self, s: &str) -> bool {
        let normalized = normalize_text_for_field(s, self.multiline);
        if self.text == normalized {
            return false;
        }
        let was_at_end = self.text.is_empty()
            || (self.cursor_byte == self.text.len()
                && self.selection_anchor_byte == self.text.len());
        self.text = normalized;
        if was_at_end {
            self.cursor_byte = self.text.len();
            self.selection_anchor_byte = self.text.len();
        } else {
            self.cursor_byte = clamp_char_boundary(&self.text, self.cursor_byte);
            self.selection_anchor_byte =
                clamp_char_boundary(&self.text, self.selection_anchor_byte);
        }
        self.reset_caret_blink();
        true
    }

    pub fn move_caret(&mut self, direction: i8, to_boundary: bool, extend_selection: bool) {
        let next = if to_boundary {
            if direction < 0 { 0 } else { self.text.len() }
        } else if direction < 0 {
            if !extend_selection && self.cursor_byte != self.selection_anchor_byte {
                self.cursor_byte.min(self.selection_anchor_byte)
            } else {
                prev_char_boundary(&self.text, self.cursor_byte)
            }
        } else if !extend_selection && self.cursor_byte != self.selection_anchor_byte {
            self.cursor_byte.max(self.selection_anchor_byte)
        } else {
            next_char_boundary(&self.text, self.cursor_byte)
        };
        self.cursor_byte = next;
        if !extend_selection {
            self.selection_anchor_byte = next;
        }
        self.reset_caret_blink();
    }

    pub fn set_caret_char_index(&mut self, char_index: usize) {
        let byte = self
            .text
            .char_indices()
            .nth(char_index)
            .map_or(self.text.len(), |(b, _)| b);
        self.cursor_byte = byte;
        self.selection_anchor_byte = byte;
        self.reset_caret_blink();
    }

    pub fn undo(&mut self) -> bool {
        self.marked_range = None;
        self.pre_mark_text = None;
        self.held_outside_text = None;
        let Some((prev_text, prev_cursor, prev_anchor)) = self.undo_stack.pop() else {
            return false;
        };
        let changed = prev_text != self.text;
        self.redo_stack.push((
            std::mem::replace(&mut self.text, prev_text),
            self.cursor_byte,
            self.selection_anchor_byte,
        ));
        self.cursor_byte = clamp_char_boundary(&self.text, prev_cursor);
        self.selection_anchor_byte = clamp_char_boundary(&self.text, prev_anchor);
        self.reset_caret_blink();
        changed
    }

    pub fn redo(&mut self) -> bool {
        self.marked_range = None;
        self.pre_mark_text = None;
        self.held_outside_text = None;
        let Some((next_text, next_cursor, next_anchor)) = self.redo_stack.pop() else {
            return false;
        };
        let changed = next_text != self.text;
        self.undo_stack.push((
            std::mem::replace(&mut self.text, next_text),
            self.cursor_byte,
            self.selection_anchor_byte,
        ));
        self.cursor_byte = clamp_char_boundary(&self.text, next_cursor);
        self.selection_anchor_byte = clamp_char_boundary(&self.text, next_anchor);
        self.reset_caret_blink();
        changed
    }

    pub fn move_cursor_left(&mut self, extend_selection: bool) {
        self.move_caret(-1, false, extend_selection);
    }

    pub fn move_cursor_right(&mut self, extend_selection: bool) {
        self.move_caret(1, false, extend_selection);
    }

    fn delete_selection(&mut self) -> bool {
        if self.cursor_byte == self.selection_anchor_byte {
            return false;
        }
        let lo = self.cursor_byte.min(self.selection_anchor_byte);
        let hi = self.cursor_byte.max(self.selection_anchor_byte);
        self.text.drain(lo..hi);
        self.cursor_byte = lo;
        self.selection_anchor_byte = lo;
        true
    }
}

/// Active pointer/gesture/focus/text-input state table.
pub struct InputTable {
    text_inputs: Vec<TextInputEntry>,
    free_text_inputs: Vec<TextInputId>,

    /// Currently pressed pressable node (if pointer is down and inside bounds).
    pressed_node: Option<NodeIdx>,
    /// Press target latched on `pointer_down`.
    press_origin: Option<NodeIdx>,
    /// Active drag-to-scroll container latched on `pointer_down` / `pointer_move`.
    active_scroll: Option<ScrollId>,
    /// Full ancestor chain of interactive scroll containers (innermost first) for nested arbitration.
    scroll_chain: Vec<ScrollId>,
    /// Active drag source latched on `pointer_down` / `pointer_move`.
    active_drag: Option<DragId>,
    /// True once `active_drag` won ownership after touch slop (mutually exclusive with scroll/presentation drag).
    drag_started: bool,
    pointer_down_pos: Vec2D,
    last_pointer_pos: Vec2D,
    scroll_drag_started: bool,
    /// Pre-slop pan samples collected from `pointer_down` until a scroll latches,
    /// matching `UIPanGestureRecognizer._centroidMovedTo:`.
    pre_drag_velocity: VelocityEstimator,
    /// Pre-slop samples for AOSP Android `ImpulseVelocityTrackerStrategy`.
    pre_drag_impulse: ImpulseVelocityTracker,
    /// Single-axis scrollers in `scroll_chain` that refused this gesture via UIKit's 60° gate.
    scroll_rejected: Vec<ScrollId>,

    /// Per-route interactive presentation drag constraints (`PROP_TRANSITION_DRAG_MODE`/`TRAVEL`).
    transition_drags: CompactU64HashMap<NodeIdx, TransitionDragConfig>,
    /// Candidate presentation drag latched on `pointer_down`: `(node, config, resolved_travel)`.
    candidate_presentation_drag: Option<(NodeIdx, TransitionDragConfig, f32)>,
    /// True once the candidate presentation drag crossed slop and owns the pointer.
    presentation_drag_active: bool,
    /// Latest normalized presentation progress (`1.0` = on top, `0.0` = dismissed).
    presentation_drag_progress: f32,
    /// Raw velocity trackers for presentation drag release velocity.
    presentation_drag_vel: VelocityEstimator,
    presentation_drag_impulse: ImpulseVelocityTracker,
    /// Accumulated idle duration (seconds) since last non-zero movement on active presentation drag.
    presentation_drag_idle_s: f32,

    /// Active slider box captured on `pointer_down` (`(box_node, pointer_id)`).
    active_slider: Option<(NodeIdx, i32)>,
    /// Pointer ID currently owning `press_origin`/`scroll_chain`/`active_drag`/`presentation_drag`.
    gesture_pointer_id: Option<i32>,

    /// Currently focused node (`TextInput` or focusable box).
    focused_node: Option<NodeIdx>,
    /// `TextInput` nodes whose active composition was committed on focus loss.
    blur_committed_text_inputs: Vec<(NodeIdx, TextInputId)>,
}

impl InputTable {
    pub fn new() -> Self {
        Self {
            text_inputs: Vec::new(),
            free_text_inputs: Vec::new(),
            pressed_node: None,
            press_origin: None,
            active_scroll: None,
            scroll_chain: Vec::new(),
            active_drag: None,
            drag_started: false,
            pointer_down_pos: Vec2D::default(),
            last_pointer_pos: Vec2D::default(),
            scroll_drag_started: false,
            pre_drag_velocity: VelocityEstimator::default(),
            pre_drag_impulse: ImpulseVelocityTracker::new(),
            scroll_rejected: Vec::new(),
            transition_drags: CompactU64HashMap::new(),
            candidate_presentation_drag: None,
            presentation_drag_active: false,
            presentation_drag_progress: 1.0,
            presentation_drag_vel: VelocityEstimator::default(),
            presentation_drag_impulse: ImpulseVelocityTracker::new(),
            presentation_drag_idle_s: 0.0,
            active_slider: None,
            gesture_pointer_id: None,
            focused_node: None,
            blur_committed_text_inputs: Vec::new(),
        }
    }

    /// Configure interactive presentation drag mode & RTL flag for `node`.
    pub fn set_transition_drag_mode(&mut self, node: NodeIdx, raw_mode: u32) -> bool {
        let (mode, rtl) = TransitionDragMode::decode_property(raw_mode);
        if mode == TransitionDragMode::None {
            return self.transition_drags.remove(&node).is_some();
        }
        let Some(entry) = self.transition_drags.get_or_default(node) else {
            return false;
        };
        let changed = entry.mode != mode || entry.rtl != rtl;
        entry.mode = mode;
        entry.rtl = rtl;
        changed
    }

    /// Configure interactive presentation drag travel distance (points) for `node`.
    pub fn set_transition_drag_travel(&mut self, node: NodeIdx, travel: f32) -> bool {
        let clamped = if travel.is_finite() && travel > 0.0 {
            travel
        } else {
            0.0
        };
        let Some(entry) = self.transition_drags.get_or_default(node) else {
            return false;
        };
        let changed = entry.travel.to_bits() != clamped.to_bits();
        entry.travel = clamped;
        changed
    }

    /// Remove any interactive presentation drag constraint attached to `node`.
    pub fn remove_transition_drag(&mut self, node: NodeIdx) {
        self.transition_drags.remove(&node);
        if self
            .candidate_presentation_drag
            .is_some_and(|(n, _, _)| n == node)
        {
            self.candidate_presentation_drag = None;
            self.presentation_drag_active = false;
            self.presentation_drag_progress = 1.0;
        }
    }

    #[inline]
    pub fn pressed_node(&self) -> Option<NodeIdx> {
        self.pressed_node
    }

    /// True while a pressable owns the active pointer gesture (including when
    /// the pointer temporarily moves outside the pressable before release).
    #[inline]
    pub fn has_active_press(&self) -> bool {
        self.pressed_node.is_some() || self.press_origin.is_some()
    }

    /// True while `pointer_id` owns an active pressable gesture.
    #[inline]
    pub fn has_active_press_for(&self, pointer_id: i32) -> bool {
        self.has_active_press() && self.gesture_pointer_id == Some(pointer_id)
    }

    /// True while a scroll drag has latched, a drag source/constraint, or a presentation drag owns the gesture.
    #[inline]
    pub fn has_active_scroll_or_drag(&self) -> bool {
        self.scroll_drag_started || self.drag_started || self.presentation_drag_active
    }

    /// True while `pointer_id` owns an active latched scroll drag, drag source, or presentation drag.
    #[inline]
    pub fn has_active_scroll_or_drag_for(&self, pointer_id: i32) -> bool {
        self.has_active_scroll_or_drag() && self.gesture_pointer_id == Some(pointer_id)
    }

    #[inline]
    pub fn clear_press(&mut self) {
        self.pressed_node = None;
        self.press_origin = None;
        self.active_slider = None;
        if self.scroll_chain.is_empty()
            && self.active_drag.is_none()
            && self.candidate_presentation_drag.is_none()
        {
            self.gesture_pointer_id = None;
        }
    }

    /// Drain any `TextInput` nodes whose active composition was committed when
    /// focus moved away from them.
    pub fn drain_blur_committed_text_inputs(
        &mut self,
    ) -> std::vec::Drain<'_, (NodeIdx, TextInputId)> {
        self.blur_committed_text_inputs.drain(..)
    }

    /// Advance the focused `TextInput`'s caret blink timer by `dt`.
    /// Returns `(owes_time, visibility_toggled)`.
    pub fn advance_caret_blink(&mut self, tree: &TreeTable, dt: f32) -> (bool, bool) {
        let Some(node) = self.focused_node else {
            return (false, false);
        };
        if !tree.is_idx_alive(node) || tree.kind(node) != NodeKind::TextInput {
            return (false, false);
        }
        let id = TextInputId(tree.payload(node));
        let Some(ti) = self.text_input_mut(id) else {
            return (false, false);
        };
        let (sel_lo, sel_hi) = ti.selection_byte_range();
        if sel_lo != sel_hi {
            return (false, false);
        }
        let was_visible = ti.caret_visible();
        if dt.is_finite() && dt > 0.0 {
            let full_cycle = 2.0 * TextInputEntry::CARET_BLINK_PERIOD_SECONDS;
            ti.caret_blink_elapsed = (ti.caret_blink_elapsed + dt) % full_cycle;
        }
        let now_visible = ti.caret_visible();
        (true, was_visible != now_visible)
    }

    #[inline]
    pub fn focused_node(&self) -> Option<NodeIdx> {
        self.focused_node
    }

    #[inline]
    pub fn text_input(&self, id: TextInputId) -> Option<&TextInputEntry> {
        self.text_inputs.get(id.as_usize()).filter(|t| t.alive)
    }

    #[inline]
    pub fn text_input_mut(&mut self, id: TextInputId) -> Option<&mut TextInputEntry> {
        self.text_inputs.get_mut(id.as_usize()).filter(|t| t.alive)
    }

    /// Iterate over all alive `(TextInputId, &TextInputEntry)` slots in flat table order.
    pub fn live_text_inputs(&self) -> impl Iterator<Item = (TextInputId, &TextInputEntry)> {
        self.text_inputs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.alive)
            .map(|(i, t)| (TextInputId(i as u32), t))
    }

    pub fn alloc_text_input(&mut self, node: NodeIdx) -> TextInputId {
        if let Some(reused) = self.free_text_inputs.pop() {
            if let Some(entry) = self.text_inputs.get_mut(reused.as_usize()) {
                *entry = TextInputEntry {
                    alive: true,
                    node,
                    text: String::new(),
                    cursor_byte: 0,
                    selection_anchor_byte: 0,
                    max_characters: 0,
                    max_lines: 0,
                    align_value: 0,
                    multiline: true,
                    obscured: false,
                    select_all_on_focus: false,
                    marked_range: None,
                    pre_mark_text: None,
                    pre_mark_selection: (0, 0),
                    held_outside_text: None,
                    caret_blink_elapsed: 0.0,
                    undo_stack: Vec::new(),
                    redo_stack: Vec::new(),
                };
            }
            reused
        } else {
            let id = TextInputId(self.text_inputs.len() as u32);
            self.text_inputs.push(TextInputEntry {
                alive: true,
                node,
                text: String::new(),
                cursor_byte: 0,
                selection_anchor_byte: 0,
                max_characters: 0,
                max_lines: 0,
                align_value: 0,
                multiline: true,
                obscured: false,
                select_all_on_focus: false,
                marked_range: None,
                pre_mark_text: None,
                pre_mark_selection: (0, 0),
                held_outside_text: None,
                caret_blink_elapsed: 0.0,
                undo_stack: Vec::new(),
                redo_stack: Vec::new(),
            });
            id
        }
    }

    pub fn retire_text_input(&mut self, id: TextInputId) {
        if let Some(entry) = self.text_inputs.get_mut(id.as_usize())
            && entry.alive
        {
            if self.focused_node == Some(entry.node) {
                self.focused_node = None;
            }
            entry.alive = false;
            entry.text.clear();
            self.free_text_inputs.push(id);
        }
    }

    pub fn on_node_retired(&mut self, node: NodeIdx) {
        if self.pressed_node == Some(node) {
            self.pressed_node = None;
        }
        if self.press_origin == Some(node) {
            self.press_origin = None;
        }
        if self.active_slider.is_some_and(|(n, _)| n == node) {
            self.active_slider = None;
        }
        self.remove_transition_drag(node);
        if self.pressed_node.is_none()
            && self.press_origin.is_none()
            && self.scroll_chain.is_empty()
            && self.active_drag.is_none()
            && self.candidate_presentation_drag.is_none()
        {
            self.gesture_pointer_id = None;
        }
        if self.focused_node == Some(node) {
            self.focused_node = None;
        }
    }

    pub fn set_text_input_property(
        &mut self,
        id: TextInputId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.text_inputs.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        match (property, value) {
            (PROP_TEXT_INPUT_TEXT, BorrowedValue::Text(s)) => {
                if entry.marked_range.is_some() {
                    entry.held_outside_text = Some(s.to_owned());
                    false
                } else {
                    entry.apply_outside_text(s)
                }
            }
            (PROP_TEXT_INPUT_MAX_CHARS, BorrowedValue::Unsigned(v)) => {
                entry.max_characters = v;
                true
            }
            (PROP_TEXT_INPUT_MAX_LINES, BorrowedValue::Unsigned(v)) => {
                entry.max_lines = v;
                true
            }
            (PROP_TEXT_INPUT_ALIGN, BorrowedValue::Unsigned(v)) => {
                entry.align_value = v;
                true
            }
            (PROP_TEXT_INPUT_MULTILINE, BorrowedValue::Bool(b)) => {
                entry.multiline = b;
                if !b {
                    if entry.text.contains('\n') || entry.text.contains('\r') {
                        entry.text = normalize_text_for_field(&entry.text, false);
                        entry.marked_range = None;
                        entry.pre_mark_text = None;
                        entry.held_outside_text = None;
                        entry.cursor_byte = clamp_char_boundary(&entry.text, entry.cursor_byte);
                        entry.selection_anchor_byte =
                            clamp_char_boundary(&entry.text, entry.selection_anchor_byte);
                    } else if let Some(prev) = entry.pre_mark_text.as_mut()
                        && (prev.contains('\n') || prev.contains('\r'))
                    {
                        *prev = normalize_text_for_field(prev, false);
                    }
                }
                true
            }
            (PROP_TEXT_INPUT_OBSCURED, BorrowedValue::Bool(b)) => {
                entry.obscured = b;
                true
            }
            (PROP_TEXT_INPUT_SELECT_ALL_ON_FOCUS, BorrowedValue::Bool(b)) => {
                entry.select_all_on_focus = b;
                true
            }
            _ => false,
        }
    }

    /// Set keyboard focus to `node` (or clear with `None`).
    /// If focus leaves a composing `TextInput`, commits its active composition
    /// cleanly and records it in `blur_committed_text_inputs`.
    pub fn set_focus(&mut self, tree: &TreeTable, node: Option<NodeIdx>) -> Option<NodeIdx> {
        let valid = node.filter(|&n| {
            tree.is_idx_alive(n)
                && !tree.any_in_ancestry_has_flag(
                    n,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0),
                )
                && tree.node_is_css_visible(n)
        });
        let prev = self.focused_node;
        if let Some(prev_node) = prev
            && prev != valid
            && tree.is_idx_alive(prev_node)
            && tree.kind(prev_node) == NodeKind::TextInput
        {
            let prev_id = TextInputId(tree.payload(prev_node));
            let committed = self
                .text_input_mut(prev_id)
                .is_some_and(|ti| ti.commit_marked_text());
            if committed {
                self.blur_committed_text_inputs.push((prev_node, prev_id));
            }
        }
        self.focused_node = valid;
        if let Some(n) = valid
            && tree.kind(n) == NodeKind::TextInput
            && let Some(ti) = self.text_input_mut(TextInputId(tree.payload(n)))
        {
            ti.reset_caret_blink();
            if ti.select_all_on_focus {
                ti.select_all();
            }
        }
        self.focused_node
    }

    #[inline]
    fn release_drag_entry_on_interrupt(d: &mut crate::scroll::DragEntry) {
        d.active = false;
        if d.is_drag_source {
            if d.offset_x != 0.0 || d.offset_y != 0.0 {
                d.pending_release = Some(DragReleasePending {
                    committed_dir: None,
                    vx_raw: 0.0,
                    vy_raw: 0.0,
                });
            } else {
                d.reset_live_state();
            }
        } else {
            d.raw_delta = 0.0;
            d.presented = 0.0;
            d.offset_x = 0.0;
            d.offset_y = 0.0;
        }
    }

    /// Cancels any latched scroll or drag gesture on `pointer_down` when an
    /// exclusive inner interactive target (such as `<model3d orbit>`) claims the pointer.
    pub fn cancel_latched_scroll_and_drag(&mut self, scrolls: &mut ScrollTable) {
        for &sid in &self.scroll_chain {
            if let Some(s) = scrolls.scroll_mut(sid) {
                s.active_drag = false;
                s.touch_holding = false;
            }
        }
        if let Some(did) = self.active_drag.take()
            && let Some(d) = scrolls.drag_mut(did)
        {
            Self::release_drag_entry_on_interrupt(d);
        }
        self.drag_started = false;
        self.active_scroll = None;
        self.scroll_chain.clear();
        self.scroll_drag_started = false;
        self.pre_drag_velocity.reset();
        self.pre_drag_impulse.reset();
        self.scroll_rejected.clear();
        if self.pressed_node.is_none() && self.press_origin.is_none() {
            self.gesture_pointer_id = None;
        }
    }

    /// Cancels latched scroll or drag state ONLY if owned by `pointer_id`, preserving
    /// any active scroll/drag gesture owned by another pointer during multitouch.
    pub fn cancel_latched_scroll_and_drag_for_pointer(
        &mut self,
        scrolls: &mut ScrollTable,
        pointer_id: i32,
    ) {
        if self.gesture_pointer_id == Some(pointer_id) {
            self.cancel_latched_scroll_and_drag(scrolls);
        }
    }

    pub fn has_active_slider(&self) -> bool {
        self.active_slider.is_some()
    }

    #[inline]
    pub fn has_active_slider_for(&self, pointer_id: i32) -> bool {
        self.active_slider.is_some_and(|(_, id)| id == pointer_id)
    }

    #[inline]
    fn has_active_gesture_for_other_pointer(&self, pointer_id: i32) -> bool {
        self.gesture_pointer_id.is_some_and(|gid| gid != pointer_id)
            && (self.scroll_drag_started
                || !self.scroll_chain.is_empty()
                || self.active_drag.is_some()
                || self.candidate_presentation_drag.is_some()
                || self.press_origin.is_some())
    }

    fn release_active_gesture_flags(&mut self, scrolls: &mut ScrollTable) {
        for &sid in &self.scroll_chain {
            if let Some(s) = scrolls.scroll_mut(sid) {
                s.active_drag = false;
                s.touch_holding = false;
                s.resume_bounce_if_overscrolled();
            }
        }
        if let Some(did) = self.active_drag.take()
            && let Some(d) = scrolls.drag_mut(did)
        {
            Self::release_drag_entry_on_interrupt(d);
        }
        self.drag_started = false;
        self.scroll_drag_started = false;
        self.active_scroll = None;
        self.scroll_chain.clear();
        self.pre_drag_velocity.reset();
        self.pre_drag_impulse.reset();
        self.scroll_rejected.clear();
        self.candidate_presentation_drag = None;
        self.presentation_drag_active = false;
        self.presentation_drag_progress = 1.0;
        self.presentation_drag_vel.reset();
        self.presentation_drag_impulse.reset();
        self.presentation_drag_idle_s = 0.0;
        self.pressed_node = None;
        self.press_origin = None;
        self.gesture_pointer_id = None;
    }

    fn cancel_scroll_and_drag_for_presentation(&mut self, scrolls: &mut ScrollTable) {
        for &sid in &self.scroll_chain {
            if let Some(s) = scrolls.scroll_mut(sid) {
                s.active_drag = false;
                s.touch_holding = false;
                s.resume_bounce_if_overscrolled();
            }
        }
        self.active_scroll = None;
        self.scroll_chain.clear();
        self.scroll_drag_started = false;
        self.scroll_rejected.clear();
        if let Some(did) = self.active_drag.take()
            && let Some(d) = scrolls.drag_mut(did)
        {
            Self::release_drag_entry_on_interrupt(d);
        }
        self.drag_started = false;
        self.pressed_node = None;
        self.press_origin = None;
    }

    fn compute_presentation_progress(
        cfg: TransitionDragConfig,
        travel: f32,
        total_dx: f32,
        total_dy: f32,
        slop: f32,
    ) -> f32 {
        let raw_axis = match cfg.mode {
            TransitionDragMode::ContentLeft | TransitionDragMode::EdgeLeft => {
                if cfg.rtl {
                    -total_dx
                } else {
                    total_dx
                }
            }
            TransitionDragMode::Down => total_dy,
            TransitionDragMode::None => 0.0,
        };
        let dist = if raw_axis > slop {
            raw_axis - slop
        } else if raw_axis < 0.0 {
            // Rubberband opposite-direction pull cleanly without snapping.
            rubberband_displacement(0.0, raw_axis, 0.0, SWIPE_PAST_RESISTANCE)
        } else {
            0.0
        };
        let t = travel.max(1.0);
        let eff = if dist > t {
            t + SWIPE_PAST_RESISTANCE * (dist - t)
        } else {
            dist
        };
        1.0 - (eff / t)
    }

    /// Move focus to the next (or previous) focusable node (`HAS_FOCUS` or `TextInput`).
    pub fn advance_focus(
        &mut self,
        tree: &TreeTable,
        semantics: &SemanticsTable,
        reverse: bool,
        hidden_overlays: &[NodeIdx],
    ) -> Option<NodeIdx> {
        self.advance_focus_in_scope(tree, semantics, NodeIdx::ROOT, reverse, hidden_overlays)
    }

    pub fn advance_focus_in_scope(
        &mut self,
        tree: &TreeTable,
        semantics: &SemanticsTable,
        scope_root: NodeIdx,
        reverse: bool,
        hidden_overlays: &[NodeIdx],
    ) -> Option<NodeIdx> {
        let mut focusables = Vec::new();
        collect_focusables(tree, semantics, scope_root, hidden_overlays, &mut focusables);
        if focusables.is_empty() {
            return self.set_focus(tree, None);
        }
        let next = match self
            .focused_node
            .and_then(|cur| focusables.iter().position(|&n| n == cur))
        {
            Some(pos) => {
                if reverse {
                    if pos == 0 {
                        focusables[focusables.len() - 1]
                    } else {
                        focusables[pos - 1]
                    }
                } else {
                    focusables[(pos + 1) % focusables.len()]
                }
            }
            None => {
                if reverse {
                    focusables[focusables.len() - 1]
                } else {
                    focusables[0]
                }
            }
        };
        self.set_focus(tree, Some(next))
    }

    /// Reverse paint-order hit-test at artboard point `(x, y)`.
    ///
    /// Respects CSS elliptical rounded clips and skips sleeping, collapsed,
    /// hidden-in-place, and leaving subtrees. Tests active top-layer overlays
    /// ahead of the normal document tree.
    #[allow(clippy::too_many_arguments)]
    pub fn hit_test(
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
    ) -> Option<NodeIdx> {
        let pt = Vec2D::new(x, y);
        for &ov in draw_order.active_overlays().iter().rev() {
            if let Some(hit) =
                hit_test_subtree(tree, transforms, layout, texts, draw_order, shaders, ov, pt, true)
            {
                return Some(hit);
            }
        }
        hit_test_subtree(
            tree,
            transforms,
            layout,
            texts,
            draw_order,
            shaders,
            NodeIdx::ROOT,
            pt,
            true,
        )
    }

    /// Hit-test restricted to a single subtree root (used for top-layer overlay containment).
    #[allow(clippy::too_many_arguments)]
    pub fn hit_test_node(
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        root: NodeIdx,
        x: f32,
        y: f32,
    ) -> Option<NodeIdx> {
        hit_test_subtree(
            tree,
            transforms,
            layout,
            texts,
            draw_order,
            shaders,
            root,
            Vec2D::new(x, y),
            true,
        )
    }

    /// Front-to-back reverse paint-order hit-test collecting every drawn node
    /// whose geometry or layout box contains `(x, y)`, along with its world AABB.
    #[allow(clippy::too_many_arguments)]
    pub fn hit_test_all_with_bounds(
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
    ) -> Vec<(NodeIdx, Aabb)> {
        let mut out = Vec::new();
        let pt = Vec2D::new(x, y);
        for &ov in draw_order.active_overlays().iter().rev() {
            collect_hits_subtree(
                tree,
                transforms,
                layout,
                texts,
                draw_order,
                shaders,
                ov,
                pt,
                true,
                &mut out,
            );
        }
        collect_hits_subtree(
            tree,
            transforms,
            layout,
            texts,
            draw_order,
            shaders,
            NodeIdx::ROOT,
            pt,
            true,
            &mut out,
        );
        out
    }

    /// Handle pointer down at `(x, y)` (default pointer ID `0`).
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_down(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        semantics: &SemanticsTable,
        scrolls: &mut ScrollTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
    ) -> PointerOutcome {
        self.pointer_down_with_id(
            tree, transforms, layout, texts, semantics, scrolls, draw_order, shaders, x, y, 0,
        )
    }

    /// Handle pointer down at `(x, y)` for `pointer_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_down_with_id(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        semantics: &SemanticsTable,
        scrolls: &mut ScrollTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
        pointer_id: i32,
    ) -> PointerOutcome {
        let pos = Vec2D::new(x, y);
        let hit = Self::hit_test(tree, transforms, layout, texts, draw_order, shaders, x, y);

        // Preserve any active scroll, drag, press, or slider gesture owned by
        // another pointer so secondary multitouch pointers (e.g. a second finger
        // interacting with a `<scene3d>` or `<canvas>`) never clobber or strand
        // the primary pointer's gesture state.
        if self.has_active_gesture_for_other_pointer(pointer_id)
            || self.active_slider.is_some_and(|(_, id)| id != pointer_id)
        {
            return PointerOutcome {
                hit,
                pressed_node: None,
                clicked_node: None,
                focused_node: self.focused_node,
                tapped_text_input: None,
                scroll_active: None,
                scroll_just_started: false,
                drag_active: None,
                swipe: None,
                presentation_drag: None,
                slide: None,
                orbit_active: None,
                script_captured: None,
            };
        }

        self.release_active_gesture_flags(scrolls);
        self.pointer_down_pos = pos;
        self.last_pointer_pos = pos;

        let pressable = hit
            .and_then(|n| find_ancestor_with_flag(tree, n, NodeFlags::PRESSABLE))
            .filter(|&p| !semantics.nearest_disabled(tree, p));

        // Slider track (`pressable == 2`): capture pointer exclusively so parent
        // scroll regions cannot hijack horizontal drags, and emit initial value.
        if let Some(slider) = pressable
            .filter(|&p| tree.kind(p).is_layout_box() && layout.is_slider(BoxId(tree.payload(p))))
        {
            self.active_slider = Some((slider, pointer_id));
            self.press_origin = None;
            self.pressed_node = Some(slider);
            let value = slider_normalized_value(tree, transforms, layout, slider, pos);
            return PointerOutcome {
                hit,
                pressed_node: Some(slider),
                clicked_node: None,
                focused_node: self.focused_node,
                tapped_text_input: None,
                scroll_active: None,
                scroll_just_started: false,
                drag_active: None,
                swipe: None,
                presentation_drag: None,
                slide: Some((slider, value)),
                orbit_active: None,
                script_captured: None,
            };
        }

        if self.active_slider.is_some_and(|(_, id)| id == pointer_id) {
            self.active_slider = None;
        }
        self.press_origin = pressable;
        self.pressed_node = pressable;

        // Latch ancestor chain of interactive scroll containers (innermost -> outermost),
        // nearest drag source, and nearest enabled presentation drag constraint.
        let mut caught_moving_scroll = false;
        let mut caught_moving_drag = false;
        if let Some(hit_node) = hit {
            let mut cursor = hit_node;
            while cursor.is_some() {
                if let Some(sid) = scrolls.scroll_for_node(cursor)
                    && scrolls.scroll(sid).is_some_and(|s| s.interactive)
                {
                    if let Some(s) = scrolls.scroll_mut(sid) {
                        s.touch_holding = true;
                        if s.is_moving() {
                            caught_moving_scroll = true;
                            s.stop_motion_on_touch_down();
                        }
                    }
                    if self.active_scroll.is_none() {
                        self.active_scroll = Some(sid);
                    }
                    self.scroll_chain.push(sid);
                }
                if self.active_drag.is_none()
                    && let Some(did) = scrolls.drag_for_node(cursor)
                    && !scrolls
                        .drag(did)
                        .is_some_and(|d| d.is_drag_source && d.is_flying_off())
                {
                    self.active_drag = Some(did);
                    if let Some(d) = scrolls.drag_mut(did) {
                        if d.is_drag_source {
                            let was_displaced = d.is_animating()
                                || d.pending_release.is_some()
                                || d.offset_x.abs() > 1e-3
                                || d.offset_y.abs() > 1e-3;
                            if was_displaced {
                                d.anim = DragAnim::None;
                                d.caught_in_flight = true;
                                caught_moving_drag = true;
                                d.presented = if d.axis == 1 { d.offset_x } else { d.offset_y };
                                d.raw_delta = d.raw_from_presented(d.presented);
                                d.catch_raw_delta = d.raw_delta;
                                d.catch_cross_offset = d.cross_offset();
                            } else {
                                d.caught_in_flight = false;
                                d.catch_raw_delta = 0.0;
                                d.catch_cross_offset = 0.0;
                                d.raw_delta = 0.0;
                                d.presented = 0.0;
                            }
                            d.pending_release = None;
                            d.vel_estimator.reset();
                            d.impulse_tracker.reset();
                            d.vel_samples = 0;
                            d.moved_this_frame = false;
                            d.active = true;
                        } else {
                            d.active = true;
                            d.raw_delta = 0.0;
                            d.presented = 0.0;
                        }
                    }
                }
                if self.candidate_presentation_drag.is_none()
                    && let Some(&cfg) = self.transition_drags.get(&cursor)
                    && cfg.mode != TransitionDragMode::None
                    && !tree
                        .flags(cursor)
                        .intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0))
                {
                    let (rx, rw, rh) = if tree.kind(cursor).is_layout_box() {
                        let r = layout.solved_rect(BoxId(tree.payload(cursor)));
                        let world = transforms
                            .world
                            .get(cursor.as_usize())
                            .copied()
                            .unwrap_or_else(Mat2D::identity);
                        (world.tx(), r.width, r.height)
                    } else {
                        (0.0, 320.0, 640.0)
                    };
                    let in_edge = if cfg.mode == TransitionDragMode::EdgeLeft {
                        if cfg.rtl {
                            (rx + rw) - pos.x <= DEFAULT_EDGE_POP_INSET
                        } else {
                            pos.x - rx <= DEFAULT_EDGE_POP_INSET
                        }
                    } else {
                        true
                    };
                    if in_edge {
                        let travel = if cfg.travel > 0.0 {
                            cfg.travel
                        } else if cfg.mode == TransitionDragMode::Down {
                            if rh > 1.0 { rh } else { 400.0 }
                        } else if rw > 1.0 {
                            rw
                        } else {
                            320.0
                        };
                        self.candidate_presentation_drag = Some((cursor, cfg, travel));
                    }
                }
                cursor = tree.parent(cursor);
            }
        }
        // Catching a coasting scroll or springing drag stops motion without pressing content underneath.
        if caught_moving_scroll || caught_moving_drag {
            self.press_origin = None;
            self.pressed_node = None;
        }
        if self.press_origin.is_some()
            || !self.scroll_chain.is_empty()
            || self.active_drag.is_some()
            || self.candidate_presentation_drag.is_some()
        {
            self.gesture_pointer_id = Some(pointer_id);
        }

        // Update focus if a focusable node (`TextInput` or `HAS_FOCUS`) was tapped.
        // An `<input>` box wraps `TextInput` as `input_box -> content_box (HAS_SCROLL) -> words_box -> TextInput`,
        // so tapping anywhere inside the input box (including its placeholder or content box) focuses its `TextInput`.
        let focus_target = hit.and_then(|n| {
            let mut cursor = n;
            while cursor.is_some() && cursor != NodeIdx::ROOT {
                if let Some(ti) = find_input_box_text_input(tree, cursor) {
                    if tree.flags(ti).contains(NodeFlags::HAS_FOCUS)
                        && !semantics.nearest_disabled(tree, ti)
                    {
                        return Some(ti);
                    }
                    return None;
                }
                if tree.flags(cursor).contains(NodeFlags::HAS_FOCUS)
                    && !semantics.nearest_disabled(tree, cursor)
                {
                    return Some(cursor);
                }
                cursor = tree.parent(cursor);
            }
            None
        });
        let tapped_text_input = if let Some(target) = focus_target {
            let focused = self.set_focus(tree, Some(target));
            focused
                .filter(|&f| tree.kind(f) == NodeKind::TextInput)
                .map(|f| (f, pos))
        } else {
            None
        };

        PointerOutcome {
            hit,
            pressed_node: self.pressed_node,
            clicked_node: None,
            focused_node: self.focused_node,
            tapped_text_input,
            scroll_active: self.active_scroll,
            scroll_just_started: false,
            drag_active: self.active_drag,
            swipe: None,
            presentation_drag: None,
            slide: None,
            orbit_active: None,
            script_captured: None,
        }
    }

    /// Handle pointer move at `(x, y)` with frame step `dt` (default pointer ID `0`).
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_move(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        scrolls: &mut ScrollTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
        dt: f32,
    ) -> PointerOutcome {
        self.pointer_move_with_id(
            tree, transforms, layout, texts, scrolls, draw_order, shaders, x, y, dt, 0,
        )
    }

    /// Handle pointer move at `(x, y)` with frame step `dt` for `pointer_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_move_with_id(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        scrolls: &mut ScrollTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
        dt: f32,
        pointer_id: i32,
    ) -> PointerOutcome {
        let pos = Vec2D::new(x, y);
        if let Some((slider, cap_id)) = self.active_slider
            && cap_id == pointer_id
        {
            if tree.is_idx_alive(slider)
                && tree.kind(slider).is_layout_box()
                && layout.is_slider(BoxId(tree.payload(slider)))
            {
                self.last_pointer_pos = pos;
                self.pressed_node = Some(slider);
                let value = slider_normalized_value(tree, transforms, layout, slider, pos);
                return PointerOutcome {
                    hit: Some(slider),
                    pressed_node: Some(slider),
                    clicked_node: None,
                    focused_node: self.focused_node,
                    tapped_text_input: None,
                    scroll_active: None,
                    scroll_just_started: false,
                    drag_active: None,
                    swipe: None,
                    presentation_drag: None,
                    slide: Some((slider, value)),
                    orbit_active: None,
                    script_captured: None,
                };
            }
            self.active_slider = None;
            self.pressed_node = None;
        }
        if self.gesture_pointer_id.is_some_and(|gid| gid != pointer_id) {
            let hit = Self::hit_test(tree, transforms, layout, texts, draw_order, shaders, x, y);
            return PointerOutcome {
                hit,
                pressed_node: None,
                clicked_node: None,
                focused_node: self.focused_node,
                tapped_text_input: None,
                scroll_active: None,
                scroll_just_started: false,
                drag_active: None,
                swipe: None,
                presentation_drag: None,
                slide: None,
                orbit_active: None,
                script_captured: None,
            };
        }
        let dx = pos.x - self.last_pointer_pos.x;
        let dy = pos.y - self.last_pointer_pos.y;
        self.last_pointer_pos = pos;
        let total_dx = pos.x - self.pointer_down_pos.x;
        let total_dy = pos.y - self.pointer_down_pos.y;
        let abs_dx = total_dx.abs();
        let abs_dy = total_dy.abs();
        let platform = scrolls.platform();
        let presentation_slop = if platform == ScrollPlatform::Android {
            8.0
        } else {
            10.0
        };

        if self.candidate_presentation_drag.is_some() {
            if dx.abs() > 1e-4 || dy.abs() > 1e-4 {
                self.presentation_drag_idle_s = 0.0;
            } else {
                self.presentation_drag_idle_s += dt.max(0.0);
            }
            let _ = self.presentation_drag_vel.record_pan_sample(
                f64::from(dx),
                f64::from(dy),
                f64::from(dt),
            );
            self.presentation_drag_impulse.record_sample(
                f64::from(dx),
                f64::from(dy),
                f64::from(dt),
            );
        }

        // 1. Active presentation drag owns the pointer exclusively until lift/cancel.
        if self.presentation_drag_active
            && let Some((node, cfg, travel)) = self.candidate_presentation_drag
        {
            let progress = Self::compute_presentation_progress(
                cfg,
                travel,
                total_dx,
                total_dy,
                presentation_slop,
            );
            self.presentation_drag_progress = progress;
            return PointerOutcome {
                hit: Some(node),
                pressed_node: None,
                clicked_node: None,
                focused_node: self.focused_node,
                tapped_text_input: None,
                scroll_active: None,
                scroll_just_started: false,
                drag_active: None,
                swipe: None,
                presentation_drag: Some(PresentationDragReport {
                    node,
                    object: None,
                    phase: PresentationDragPhase::Scrub,
                    progress,
                    velocity: 0.0,
                    commit: false,
                }),
                slide: None,
                orbit_active: None,
                script_captured: None,
            };
        }

        let presentation_matches_direction = |cfg: TransitionDragConfig| -> bool {
            match cfg.mode {
                TransitionDragMode::ContentLeft | TransitionDragMode::EdgeLeft => {
                    let pop_dx = if cfg.rtl { -total_dx } else { total_dx };
                    if pop_dx < presentation_slop {
                        return false;
                    }
                    if platform == ScrollPlatform::Ios {
                        f64::from(abs_dy) <= IOS_SINGLE_AXIS_ANGLE_TAN * f64::from(abs_dx)
                    } else {
                        abs_dx >= abs_dy
                    }
                }
                TransitionDragMode::Down => {
                    if total_dy < presentation_slop {
                        return false;
                    }
                    if platform == ScrollPlatform::Ios {
                        f64::from(abs_dx) <= IOS_SINGLE_AXIS_ANGLE_TAN * f64::from(abs_dy)
                    } else {
                        abs_dy >= abs_dx
                    }
                }
                TransitionDragMode::None => false,
            }
        };

        // 2. Leading-edge horizontal pop (`EdgeLeft`) takes precedence over inner scrollers.
        if !self.scroll_drag_started
            && !self.drag_started
            && let Some((node, cfg, travel)) = self.candidate_presentation_drag
            && cfg.mode == TransitionDragMode::EdgeLeft
            && presentation_matches_direction(cfg)
        {
            self.cancel_scroll_and_drag_for_presentation(scrolls);
            self.presentation_drag_active = true;
            let progress = Self::compute_presentation_progress(
                cfg,
                travel,
                total_dx,
                total_dy,
                presentation_slop,
            );
            self.presentation_drag_progress = progress;
            return PointerOutcome {
                hit: Some(node),
                pressed_node: None,
                clicked_node: None,
                focused_node: self.focused_node,
                tapped_text_input: None,
                scroll_active: None,
                scroll_just_started: false,
                drag_active: None,
                swipe: None,
                presentation_drag: Some(PresentationDragReport {
                    node,
                    object: None,
                    phase: PresentationDragPhase::Begin,
                    progress,
                    velocity: 0.0,
                    commit: false,
                }),
                slide: None,
                orbit_active: None,
                script_captured: None,
            };
        }

        // Helper: whether the latched inner drag source/constraint competes on axis (0=Y, 1=X).
        let (inner_drag_competes_x, inner_drag_competes_y) = self
            .active_drag
            .and_then(|did| scrolls.drag(did))
            .map_or((false, false), |d| {
                if d.is_drag_source {
                    if d.axis == 1 {
                        (d.accepts_drag_start(total_dx), false)
                    } else {
                        (false, d.accepts_drag_start(total_dy))
                    }
                } else {
                    (d.direction.allows_x(), d.direction.allows_y())
                }
            });
        let inner_drag_competes_axis = |axis: u8| -> bool {
            if axis == 1 {
                inner_drag_competes_x
            } else {
                inner_drag_competes_y
            }
        };

        let mut scroll_just_started = false;
        if !self.scroll_chain.is_empty() && !self.drag_started {
            let mut just_started = false;
            if !self.scroll_drag_started {
                // Find whether any eligible scroll ancestor exceeded its per-axis slop
                // threshold (and on iOS, passed UIKit's SDK 27 60° single-axis angle gate),
                // then latch ONE scroll owner for the whole gesture: innermost scroller with
                // scroll room in the drag direction, or outermost scrollable ancestor on
                // that axis (unless a parent presentation drag claims the boundary pull).
                let mut axis_hint: Option<u8> = None;
                let mut exceeded_slop = false;
                for &sid in &self.scroll_chain {
                    if let Some(s) = scrolls.scroll(sid) {
                        if !s.interactive {
                            continue;
                        }
                        let threshold = s.effective_threshold(platform);
                        if abs_dx >= threshold || abs_dy >= threshold {
                            exceeded_slop = true;
                        }
                    }
                    if self.scroll_rejected.contains(&sid) {
                        continue;
                    }
                    if let Some(s) = scrolls.scroll(sid) {
                        if !s.interactive {
                            continue;
                        }
                        let threshold = s.effective_threshold(platform);
                        let single_x = s.direction.allows_x() && !s.direction.allows_y();
                        let single_y = s.direction.allows_y() && !s.direction.allows_x();
                        if single_x {
                            if !s.can_scroll_x() {
                                continue;
                            }
                            if platform == ScrollPlatform::Ios {
                                if abs_dx >= threshold || abs_dy >= threshold {
                                    if f64::from(abs_dy)
                                        > IOS_SINGLE_AXIS_ANGLE_TAN * f64::from(abs_dx)
                                    {
                                        self.scroll_rejected.push(sid);
                                        continue;
                                    }
                                    if abs_dx >= threshold {
                                        axis_hint = Some(1);
                                        break;
                                    }
                                }
                            } else if abs_dx >= threshold {
                                axis_hint = Some(1);
                                break;
                            }
                        } else if single_y {
                            if !s.can_scroll_y() {
                                continue;
                            }
                            if platform == ScrollPlatform::Ios {
                                if abs_dx >= threshold || abs_dy >= threshold {
                                    if f64::from(abs_dx)
                                        > IOS_SINGLE_AXIS_ANGLE_TAN * f64::from(abs_dy)
                                    {
                                        self.scroll_rejected.push(sid);
                                        continue;
                                    }
                                    if abs_dy >= threshold {
                                        axis_hint = Some(0);
                                        break;
                                    }
                                }
                            } else if abs_dy >= threshold {
                                axis_hint = Some(0);
                                break;
                            }
                        } else {
                            if s.can_scroll_x()
                                && abs_dx >= threshold
                                && (!s.can_scroll_y() || abs_dx >= abs_dy)
                            {
                                axis_hint = Some(1);
                                break;
                            }
                            if s.can_scroll_y()
                                && abs_dy >= threshold
                                && (!s.can_scroll_x() || abs_dy >= abs_dx)
                            {
                                axis_hint = Some(0);
                                break;
                            }
                        }
                    }
                }
                if let Some(axis) = axis_hint {
                    let delta_offset = if axis == 1 { -total_dx } else { -total_dy };
                    let mut picked: Option<ScrollId> = None;
                    for &sid in &self.scroll_chain {
                        if self.scroll_rejected.contains(&sid) {
                            continue;
                        }
                        if scrolls
                            .scroll(sid)
                            .is_some_and(|s| s.interactive && s.has_scroll_room(axis, delta_offset))
                        {
                            picked = Some(sid);
                            break;
                        }
                    }
                    // When every scroll ancestor on this axis is already at its boundary
                    // (no scroll room), yield to a matching parent `ContentLeft` or `Down`
                    // presentation drag instead of rubber-banding the inner scroller.
                    if picked.is_none()
                        && let Some((node, cfg, travel)) = self.candidate_presentation_drag
                    {
                        let mode_matches_axis = (axis == 1
                            && cfg.mode == TransitionDragMode::ContentLeft)
                            || (axis == 0 && cfg.mode == TransitionDragMode::Down);
                        if mode_matches_axis
                            && presentation_matches_direction(cfg)
                            && !inner_drag_competes_axis(axis)
                        {
                            self.cancel_scroll_and_drag_for_presentation(scrolls);
                            self.presentation_drag_active = true;
                            let progress = Self::compute_presentation_progress(
                                cfg,
                                travel,
                                total_dx,
                                total_dy,
                                presentation_slop,
                            );
                            self.presentation_drag_progress = progress;
                            return PointerOutcome {
                                hit: Some(node),
                                pressed_node: None,
                                clicked_node: None,
                                focused_node: self.focused_node,
                                tapped_text_input: None,
                                scroll_active: None,
                                scroll_just_started: false,
                                drag_active: None,
                                swipe: None,
                                presentation_drag: Some(PresentationDragReport {
                                    node,
                                    object: None,
                                    phase: PresentationDragPhase::Begin,
                                    progress,
                                    velocity: 0.0,
                                    commit: false,
                                }),
                                slide: None,
                                orbit_active: None,
                                script_captured: None,
                            };
                        }
                    }
                    if picked.is_none() {
                        for &sid in self.scroll_chain.iter().rev() {
                            if self.scroll_rejected.contains(&sid) {
                                continue;
                            }
                            if let Some(s) = scrolls.scroll(sid)
                                && s.interactive
                                && ((axis == 1 && s.can_scroll_x())
                                    || (axis == 0 && s.can_scroll_y()))
                            {
                                picked = Some(sid);
                                break;
                            }
                        }
                    }
                    if let Some(sid) = picked {
                        let clock_s = scrolls.clock_s();
                        let pixel_scale = scrolls.pixel_scale();
                        self.scroll_drag_started = true;
                        self.active_scroll = Some(sid);
                        just_started = true;
                        scroll_just_started = true;
                        // Mutually exclusive: winning scroll cancels inner drag & presentation drag.
                        if let Some(did) = self.active_drag.take()
                            && let Some(d) = scrolls.drag_mut(did)
                        {
                            d.active = false;
                            if d.is_drag_source {
                                if d.offset_x != 0.0 || d.offset_y != 0.0 {
                                    d.pending_release = Some(DragReleasePending {
                                        committed_dir: None,
                                        vx_raw: 0.0,
                                        vy_raw: 0.0,
                                    });
                                } else {
                                    d.reset_live_state();
                                }
                            } else {
                                d.raw_delta = 0.0;
                                d.presented = 0.0;
                                d.offset_x = 0.0;
                                d.offset_y = 0.0;
                            }
                        }
                        self.drag_started = false;
                        self.candidate_presentation_drag = None;
                        if let Some(s) = scrolls.scroll_mut(sid) {
                            s.begin_drag_for_platform(
                                platform,
                                clock_s,
                                pixel_scale,
                                self.pre_drag_velocity,
                                self.pre_drag_impulse,
                            );
                        }
                        // Scrolling cancels any pending press.
                        self.pressed_node = None;
                        self.press_origin = None;
                    }
                }
                if !self.scroll_drag_started {
                    // Cancel any pending press once pointer travel exceeds touch slop,
                    // even when the scroll container's content fits and stays still.
                    if exceeded_slop {
                        self.pressed_node = None;
                        self.press_origin = None;
                    }
                    let _ = self.pre_drag_velocity.record_pan_sample(
                        f64::from(-dx),
                        f64::from(-dy),
                        f64::from(dt),
                    );
                    self.pre_drag_impulse.record_sample(
                        f64::from(-dx),
                        f64::from(-dy),
                        f64::from(dt),
                    );
                }
            }
            if self.scroll_drag_started
                && let Some(sid) = self.active_scroll
            {
                let pixel_scale = scrolls.pixel_scale();
                if let Some(s) = scrolls.scroll_mut(sid) {
                    if !s.interactive {
                        s.active_drag = false;
                        s.touch_holding = false;
                        self.scroll_drag_started = false;
                        self.active_scroll = None;
                    } else {
                        let threshold = s.effective_threshold(platform);
                        // Subtract touch slop hysteresis on the threshold-crossing frame
                        // (iOS `_removeHysteresisFromTranslation` / Android `ScrollView` line 816),
                        // so content trails the finger instead of jumping forward by slop.
                        let remove_slop = |total: f32, slop: f32| -> f32 {
                            if total.abs() <= slop {
                                0.0
                            } else {
                                total - total.signum() * slop
                            }
                        };
                        let move_x = if just_started {
                            -remove_slop(total_dx, threshold)
                        } else {
                            -dx
                        };
                        let move_y = if just_started {
                            -remove_slop(total_dy, threshold)
                        } else {
                            -dy
                        };
                        let mult = s.drag_multiplier;
                        let step_x = if s.direction.allows_x() {
                            move_x * mult
                        } else {
                            0.0
                        };
                        let step_y = if s.direction.allows_y() {
                            move_y * mult
                        } else {
                            0.0
                        };
                        s.active_drag = true;
                        // Velocity uses the incremental touch delta `(-dx, -dy)`.
                        let vel_dx = if s.direction.allows_x() {
                            -dx * mult
                        } else {
                            0.0
                        };
                        let vel_dy = if s.direction.allows_y() {
                            -dy * mult
                        } else {
                            0.0
                        };
                        let _ = s.apply_scroll_delta_with_vel_for_platform(
                            platform,
                            step_x,
                            step_y,
                            vel_dx,
                            vel_dy,
                            dt,
                            true,
                            pixel_scale,
                        );
                    }
                }
            }
        }

        // 3. Element drag (`DragSource` / `DraggableConstraint`) runs only when scroll has not claimed.
        if !self.scroll_drag_started
            && let Some(did) = self.active_drag
        {
            let drag_info = scrolls.drag(did).map(|d| {
                let axis_signed = if d.axis == 1 { total_dx } else { total_dy };
                (
                    d.is_drag_source,
                    d.axis,
                    d.direction,
                    d.accepts_drag_start(axis_signed),
                )
            });
            if let Some((is_drag_source, d_axis, d_dir, accepts_start)) = drag_info {
                if is_drag_source {
                    if let Some(d) = scrolls.drag_mut(did)
                        && dt > 0.0
                    {
                        let _ = d.vel_estimator.record_drag_update(
                            f64::from(dx),
                            f64::from(dy),
                            f64::from(dt),
                        );
                        d.impulse_tracker.record_sample(
                            f64::from(dx),
                            f64::from(dy),
                            f64::from(dt),
                        );
                        d.moved_this_frame = true;
                        if dx.abs() > 1e-6 || dy.abs() > 1e-6 {
                            d.vel_samples = d.vel_samples.saturating_add(1);
                        }
                    }
                    let axis_delta = if d_axis == 1 { dx } else { dy };
                    let cross_delta = if d_axis == 1 { dy } else { dx };
                    let axis_total = if d_axis == 1 { abs_dx } else { abs_dy };
                    let cross_total = if d_axis == 1 { abs_dy } else { abs_dx };
                    if axis_total >= 10.0 || cross_total >= 10.0 {
                        self.pressed_node = None;
                        self.press_origin = None;
                    }
                    if self.drag_started
                        || (axis_total >= 4.0 && axis_total >= cross_total && accepts_start)
                    {
                        let was_started = self.drag_started;
                        self.drag_started = true;
                        if !was_started {
                            // Mutually exclusive: winning element drag cancels pending scroll & presentation drag.
                            for &sid in &self.scroll_chain {
                                if let Some(s) = scrolls.scroll_mut(sid) {
                                    s.touch_holding = false;
                                    s.resume_bounce_if_overscrolled();
                                }
                            }
                            self.scroll_chain.clear();
                            self.active_scroll = None;
                            self.candidate_presentation_drag = None;
                            self.pressed_node = None;
                            self.press_origin = None;
                        }
                        if let Some(d) = scrolls.drag_mut(did) {
                            let cross_factor = d.effective_cross_axis();
                            let cross_val = if !was_started {
                                let axis_signed = if d.axis == 1 { total_dx } else { total_dy };
                                let cross_signed = if d.axis == 1 { total_dy } else { total_dx };
                                d.raw_delta = d.catch_raw_delta + axis_signed;
                                d.catch_cross_offset + cross_signed * cross_factor
                            } else {
                                d.raw_delta += axis_delta;
                                d.cross_offset() + cross_delta * cross_factor
                            };
                            d.presented = d.presented_from_raw(d.raw_delta);
                            if d.axis == 1 {
                                d.offset_x = d.presented;
                                d.offset_y = cross_val;
                            } else {
                                d.offset_y = d.presented;
                                d.offset_x = cross_val;
                            }
                        }
                    }
                } else {
                    let matches_x = d_dir.allows_x() && abs_dx >= 4.0;
                    let matches_y = d_dir.allows_y() && abs_dy >= 4.0;
                    let can_move =
                        self.drag_started || self.scroll_chain.is_empty() || matches_x || matches_y;
                    if can_move {
                        if !self.drag_started && (matches_x || matches_y) {
                            self.drag_started = true;
                            for &sid in &self.scroll_chain {
                                if let Some(s) = scrolls.scroll_mut(sid) {
                                    s.touch_holding = false;
                                    s.resume_bounce_if_overscrolled();
                                }
                            }
                            self.scroll_chain.clear();
                            self.active_scroll = None;
                            self.candidate_presentation_drag = None;
                            self.pressed_node = None;
                            self.press_origin = None;
                        }
                        if let Some(d) = scrolls.drag_mut(did) {
                            if d.direction.allows_x() {
                                d.offset_x += dx;
                            }
                            if d.direction.allows_y() {
                                d.offset_y += dy;
                            }
                        }
                    }
                }
            }
        }

        // 4. `ContentLeft` / `Down` presentation drag when no scroll or inner drag claimed.
        if !self.scroll_drag_started
            && !self.drag_started
            && let Some((node, cfg, travel)) = self.candidate_presentation_drag
            && matches!(
                cfg.mode,
                TransitionDragMode::ContentLeft | TransitionDragMode::Down
            )
            && presentation_matches_direction(cfg)
        {
            let axis = if cfg.mode == TransitionDragMode::Down {
                0
            } else {
                1
            };
            let delta_offset = if axis == 1 { -total_dx } else { -total_dy };
            let scroll_has_room = self.scroll_chain.iter().any(|&sid| {
                !self.scroll_rejected.contains(&sid)
                    && scrolls
                        .scroll(sid)
                        .is_some_and(|s| s.interactive && s.has_scroll_room(axis, delta_offset))
            });
            if !scroll_has_room && !inner_drag_competes_axis(axis) {
                self.cancel_scroll_and_drag_for_presentation(scrolls);
                self.presentation_drag_active = true;
                let progress = Self::compute_presentation_progress(
                    cfg,
                    travel,
                    total_dx,
                    total_dy,
                    presentation_slop,
                );
                self.presentation_drag_progress = progress;
                return PointerOutcome {
                    hit: Some(node),
                    pressed_node: None,
                    clicked_node: None,
                    focused_node: self.focused_node,
                    tapped_text_input: None,
                    scroll_active: None,
                    scroll_just_started: false,
                    drag_active: None,
                    swipe: None,
                    presentation_drag: Some(PresentationDragReport {
                        node,
                        object: None,
                        phase: PresentationDragPhase::Begin,
                        progress,
                        velocity: 0.0,
                        commit: false,
                    }),
                    slide: None,
                    orbit_active: None,
                    script_captured: None,
                };
            }
        }

        let hit = Self::hit_test(tree, transforms, layout, texts, draw_order, shaders, x, y);
        if let Some(origin) = self.press_origin {
            let still_inside = hit
                .and_then(|n| find_ancestor_with_flag(tree, n, NodeFlags::PRESSABLE))
                .is_some_and(|p| p == origin);
            self.pressed_node = still_inside.then_some(origin);
        }

        PointerOutcome {
            hit,
            pressed_node: self.pressed_node,
            clicked_node: None,
            focused_node: self.focused_node,
            tapped_text_input: None,
            scroll_active: self
                .scroll_drag_started
                .then_some(self.active_scroll)
                .flatten(),
            scroll_just_started,
            drag_active: self.active_drag,
            swipe: None,
            presentation_drag: None,
            slide: None,
            orbit_active: None,
            script_captured: None,
        }
    }

    /// Handle pointer up at `(x, y)` (default pointer ID `0`).
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_up(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        scrolls: &mut ScrollTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
    ) -> PointerOutcome {
        self.pointer_up_with_id(
            tree, transforms, layout, texts, scrolls, draw_order, shaders, x, y, 0,
        )
    }

    /// Handle pointer up at `(x, y)` for `pointer_id`. Emits `slide` when releasing a
    /// captured slider, `clicked_node` if released over a pressed origin, triggers
    /// snap-to-child on snapped scroll containers, and emits `swipe` for armed 64pt `DragSource`s.
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_up_with_id(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        scrolls: &mut ScrollTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
        pointer_id: i32,
    ) -> PointerOutcome {
        self.pointer_up_with_id_and_idle(
            tree, transforms, layout, texts, scrolls, draw_order, shaders, x, y, pointer_id, 0.0,
        )
    }

    /// Handle pointer up at `(x, y)` for `pointer_id` with `release_idle_dt` seconds
    /// elapsed between the last touch move and the lift.
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_up_with_id_and_idle(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        texts: &TextTable,
        scrolls: &mut ScrollTable,
        draw_order: &DrawOrder,
        shaders: &ShaderTable,
        x: f32,
        y: f32,
        pointer_id: i32,
        release_idle_dt: f32,
    ) -> PointerOutcome {
        if let Some((slider, cap_id)) = self.active_slider
            && cap_id == pointer_id
        {
            self.active_slider = None;
            self.pressed_node = None;
            self.press_origin = None;
            self.scroll_drag_started = false;
            let slide = (tree.is_idx_alive(slider)
                && tree.kind(slider).is_layout_box()
                && layout.is_slider(BoxId(tree.payload(slider))))
            .then(|| {
                (
                    slider,
                    slider_normalized_value(tree, transforms, layout, slider, Vec2D::new(x, y)),
                )
            });
            return PointerOutcome {
                hit: slide.map(|(n, _)| n),
                pressed_node: None,
                clicked_node: None,
                focused_node: self.focused_node,
                tapped_text_input: None,
                scroll_active: None,
                scroll_just_started: false,
                drag_active: None,
                swipe: None,
                presentation_drag: None,
                slide,
                orbit_active: None,
                script_captured: None,
            };
        }

        let hit = Self::hit_test(tree, transforms, layout, texts, draw_order, shaders, x, y);
        if self.gesture_pointer_id.is_some_and(|gid| gid != pointer_id) {
            return PointerOutcome {
                hit,
                pressed_node: None,
                clicked_node: None,
                focused_node: self.focused_node,
                tapped_text_input: None,
                scroll_active: None,
                scroll_just_started: false,
                drag_active: None,
                swipe: None,
                presentation_drag: None,
                slide: None,
                orbit_active: None,
                script_captured: None,
            };
        }

        if self.presentation_drag_active
            && let Some((node, cfg, travel)) = self.candidate_presentation_drag.take()
        {
            let platform = scrolls.platform();
            let idle_s = release_idle_dt.max(self.presentation_drag_idle_s);
            let v_progress = if idle_s >= LIFT_STILL_S {
                0.0
            } else {
                let (vx_pts_s, vy_pts_s) = if platform == ScrollPlatform::Android {
                    self.presentation_drag_impulse
                        .release_velocity(f64::from(release_idle_dt))
                } else {
                    let (vx_ms, vy_ms, _) = self
                        .presentation_drag_vel
                        .release_velocity(false, f64::from(release_idle_dt));
                    (vx_ms * 1000.0, vy_ms * 1000.0)
                };
                let pop_vel_pts_s =
                    match cfg.mode {
                        TransitionDragMode::ContentLeft | TransitionDragMode::EdgeLeft => {
                            if cfg.rtl { -vx_pts_s } else { vx_pts_s }
                        }
                        TransitionDragMode::Down => vy_pts_s,
                        TransitionDragMode::None => 0.0,
                    };
                (-pop_vel_pts_s / f64::from(travel.max(1.0))) as f32
            };
            let progress = self.presentation_drag_progress;
            let projected = progress + v_progress * 0.15;
            let commit = progress <= 0.5 || projected <= 0.35 || v_progress <= -1.2;
            self.presentation_drag_active = false;
            self.presentation_drag_progress = 1.0;
            self.presentation_drag_vel.reset();
            self.presentation_drag_impulse.reset();
            self.presentation_drag_idle_s = 0.0;
            self.gesture_pointer_id = None;
            return PointerOutcome {
                hit,
                pressed_node: None,
                clicked_node: None,
                focused_node: self.focused_node,
                tapped_text_input: None,
                scroll_active: None,
                scroll_just_started: false,
                drag_active: None,
                swipe: None,
                presentation_drag: Some(PresentationDragReport {
                    node,
                    object: None,
                    phase: PresentationDragPhase::Release,
                    progress,
                    velocity: v_progress,
                    commit,
                }),
                slide: None,
                orbit_active: None,
                script_captured: None,
            };
        }

        self.candidate_presentation_drag = None;
        self.presentation_drag_active = false;
        self.presentation_drag_progress = 1.0;
        self.presentation_drag_vel.reset();
        self.presentation_drag_impulse.reset();
        self.presentation_drag_idle_s = 0.0;

        let clicked = self.press_origin.filter(|&origin| {
            !self.scroll_drag_started
                && !self.drag_started
                && hit
                    .and_then(|n| find_ancestor_with_flag(tree, n, NodeFlags::PRESSABLE))
                    .is_some_and(|p| p == origin)
        });
        let clock_s = scrolls.clock_s();
        let pixel_scale = scrolls.pixel_scale();
        let platform = scrolls.platform();
        for &sid in &self.scroll_chain {
            let was_dragging = scrolls.scroll(sid).is_some_and(|s| s.active_drag);
            if was_dragging {
                if let Some(s) = scrolls.scroll_mut(sid) {
                    s.touch_holding = false;
                    s.end_drag_for_platform(
                        platform,
                        clock_s,
                        pixel_scale,
                        f64::from(release_idle_dt),
                    );
                }
                scrolls.latch_snap_target(sid, tree, layout);
            } else if let Some(s) = scrolls.scroll_mut(sid) {
                s.touch_holding = false;
                let snapping = s.is_snapping_enabled();
                if !snapping {
                    s.resume_bounce_if_overscrolled();
                } else {
                    scrolls.latch_snap_after_catch(sid, tree, layout);
                }
            }
        }
        self.active_scroll = None;
        self.scroll_chain.clear();
        self.pre_drag_velocity.reset();
        self.pre_drag_impulse.reset();
        self.scroll_rejected.clear();

        let mut swipe = None;
        if let Some(did) = self.active_drag.take()
            && let Some(d) = scrolls.drag_mut(did)
        {
            d.active = false;
            if d.is_drag_source {
                let (vx_raw, vy_raw) = d.release_velocity(platform, release_idle_dt);
                let v_axis_raw = if d.axis == 1 { vx_raw } else { vy_raw } as f32;
                if self.drag_started {
                    swipe = d.evaluate_swipe_on_release_with_velocity(v_axis_raw);
                }
                d.pending_release = Some(DragReleasePending {
                    committed_dir: swipe.map(|s| s.direction),
                    vx_raw,
                    vy_raw,
                });
            }
        }
        self.pressed_node = None;
        self.press_origin = None;
        self.scroll_drag_started = false;
        self.drag_started = false;
        self.gesture_pointer_id = None;

        PointerOutcome {
            hit,
            pressed_node: None,
            clicked_node: clicked,
            focused_node: self.focused_node,
            tapped_text_input: None,
            scroll_active: None,
            scroll_just_started: false,
            drag_active: None,
            swipe,
            presentation_drag: None,
            slide: None,
            orbit_active: None,
            script_captured: None,
        }
    }

    /// Cancel any active pointer gesture without firing click or swipe.
    pub fn pointer_cancel(&mut self, scrolls: &mut ScrollTable) -> PointerOutcome {
        self.pointer_cancel_with_id(scrolls, None)
    }

    /// Cancel active pointer gesture (for `pointer_id`, or unconditionally when `None`).
    pub fn pointer_cancel_with_id(
        &mut self,
        scrolls: &mut ScrollTable,
        pointer_id: Option<i32>,
    ) -> PointerOutcome {
        if let Some(pid) = pointer_id {
            if self.active_slider.is_some_and(|(_, cap)| cap == pid) {
                self.active_slider = None;
                self.pressed_node = None;
                return PointerOutcome {
                    focused_node: self.focused_node,
                    ..PointerOutcome::default()
                };
            }
            if self.gesture_pointer_id.is_some_and(|gid| gid != pid) {
                return PointerOutcome {
                    focused_node: self.focused_node,
                    ..PointerOutcome::default()
                };
            }
        } else {
            self.active_slider = None;
        }
        for &sid in &self.scroll_chain {
            if let Some(s) = scrolls.scroll_mut(sid) {
                s.active_drag = false;
                s.touch_holding = false;
                s.stop_motion_on_touch_down();
                if s.is_snapping_enabled() {
                    s.pending_snap_after_cancel = true;
                } else {
                    s.resume_bounce_if_overscrolled();
                }
            }
        }
        self.active_scroll = None;
        self.scroll_chain.clear();
        self.pre_drag_velocity.reset();
        self.pre_drag_impulse.reset();
        self.scroll_rejected.clear();
        if let Some(did) = self.active_drag.take()
            && let Some(d) = scrolls.drag_mut(did)
        {
            d.active = false;
            if d.is_drag_source {
                d.pending_release = Some(DragReleasePending {
                    committed_dir: None,
                    vx_raw: 0.0,
                    vy_raw: 0.0,
                });
            } else {
                d.raw_delta = 0.0;
                d.presented = 0.0;
                d.offset_x = 0.0;
                d.offset_y = 0.0;
            }
        }
        let cancelled_presentation = if self.presentation_drag_active {
            self.candidate_presentation_drag
                .take()
                .map(|(node, _, _)| PresentationDragReport {
                    node,
                    object: None,
                    phase: PresentationDragPhase::Cancel,
                    progress: self.presentation_drag_progress,
                    velocity: 0.0,
                    commit: false,
                })
        } else {
            self.candidate_presentation_drag = None;
            None
        };
        self.presentation_drag_active = false;
        self.presentation_drag_progress = 1.0;
        self.presentation_drag_vel.reset();
        self.presentation_drag_impulse.reset();
        self.presentation_drag_idle_s = 0.0;
        self.pressed_node = None;
        self.press_origin = None;
        self.scroll_drag_started = false;
        self.drag_started = false;
        self.gesture_pointer_id = None;
        PointerOutcome {
            focused_node: self.focused_node,
            presentation_drag: cancelled_presentation,
            ..PointerOutcome::default()
        }
    }
}

impl Default for InputTable {
    fn default() -> Self {
        Self::new()
    }
}

fn find_ancestor_with_flag(
    tree: &TreeTable,
    mut cursor: NodeIdx,
    flag: NodeFlags,
) -> Option<NodeIdx> {
    while cursor.is_some() {
        if tree.flags(cursor).contains(flag) {
            return Some(cursor);
        }
        cursor = tree.parent(cursor);
    }
    None
}

/// Locate the `TextInput` owned by `node` when `node` is a `TextInput`, its
/// `words_box` parent, its `content_box` scroll parent, or its outer `<input>`
/// box (`input_box -> content_box (HAS_SCROLL) -> words_box -> TextInput`).
pub(crate) fn find_input_box_text_input(tree: &TreeTable, node: NodeIdx) -> Option<NodeIdx> {
    let skip = NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0);
    if tree.flags(node).intersects(skip) {
        return None;
    }
    if tree.kind(node) == NodeKind::TextInput {
        return Some(node);
    }
    for c in tree.children(node) {
        if !tree.flags(c).intersects(skip) && tree.kind(c) == NodeKind::TextInput {
            return Some(c);
        }
    }
    if tree.flags(node).contains(NodeFlags::HAS_SCROLL) {
        for c in tree.children(node) {
            if !tree.flags(c).intersects(skip) && tree.kind(c) == NodeKind::Box {
                for gc in tree.children(c) {
                    if !tree.flags(gc).intersects(skip) && tree.kind(gc) == NodeKind::TextInput {
                        return Some(gc);
                    }
                }
            }
        }
    }
    for c in tree.children(node) {
        if !tree.flags(c).intersects(skip)
            && tree.kind(c) == NodeKind::Box
            && tree.flags(c).contains(NodeFlags::HAS_SCROLL)
        {
            for gc in tree.children(c) {
                if !tree.flags(gc).intersects(skip) && tree.kind(gc) == NodeKind::Box {
                    for ggc in tree.children(gc) {
                        if !tree.flags(ggc).intersects(skip)
                            && tree.kind(ggc) == NodeKind::TextInput
                        {
                            return Some(ggc);
                        }
                    }
                }
            }
        }
    }
    None
}

#[derive(Clone, Copy)]
enum HitStackingLayer {
    Negative(i32),
    Z0,
    Positive(i32),
    Above(i32, f32),
}

/// Stacking layer classification for true stacking contexts matching
/// `draw_order.rs` paint order. Returns `None` for non-stacking children so the
/// common case stays zero-alloc.
#[inline]
fn child_stacking_layer(
    tree: &TreeTable,
    layout: &LayoutTable,
    child: NodeIdx,
) -> Option<HitStackingLayer> {
    if tree.kind(child) != NodeKind::Box {
        return None;
    }
    let box_id = BoxId(tree.payload(child));
    let z_opt = layout.z_index(box_id);
    let fade_outside = layout.fade_outside(box_id);
    let is_ctx = tree.flags(child).contains(NodeFlags::IS_STACKING_CTX)
        || z_opt.is_some()
        || fade_outside == 3;
    if !is_ctx {
        return None;
    }
    let z_index = z_opt.unwrap_or(0);
    if fade_outside == 3 {
        Some(HitStackingLayer::Above(z_index, layout.above_rank(box_id)))
    } else if z_index < 0 {
        Some(HitStackingLayer::Negative(z_index))
    } else if z_index > 0 {
        Some(HitStackingLayer::Positive(z_index))
    } else {
        Some(HitStackingLayer::Z0)
    }
}

#[inline]
fn is_positioned_box(tree: &TreeTable, layout: &LayoutTable, node: NodeIdx) -> bool {
    tree.kind(node) == NodeKind::Box && layout.is_positioned(BoxId(tree.payload(node)))
}

/// Geometric box-clipping predicate for pointer containment (includes
/// `HAS_SCROLL` viewports); stacking isolation uses `DrawOrder::node_isolation`.
#[inline]
fn is_box_geometrically_clipped(tree: &TreeTable, layout: &LayoutTable, node: NodeIdx) -> bool {
    if tree.kind(node) != NodeKind::Box {
        return false;
    }
    let flags = tree.flags(node);
    let box_id = BoxId(tree.payload(node));
    flags.intersects(NodeFlags(
        NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0 | NodeFlags::HAS_SCROLL.0,
    )) || layout.box_clips_overflow(box_id)
}

#[derive(Clone, Copy)]
enum HitZ0Node {
    Ctx(NodeIdx),
    PositionedAuto(NodeIdx),
}

#[inline]
fn box_clip_allows(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    node: NodeIdx,
    point: Vec2D,
) -> bool {
    if is_box_geometrically_clipped(tree, layout, node) {
        let box_id = BoxId(tree.payload(node));
        let Some(local) = world_to_local(transforms.world(node), point) else {
            return false;
        };
        let rect = layout.solved_rect(box_id);
        let bounds = Aabb::new(0.0, 0.0, rect.width, rect.height);
        let radii = layout.box_radii(box_id);
        return overflow_clip_contains(local, bounds, radii, (true, true));
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn collect_hoisted_layers(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    draw_order: &DrawOrder,
    shaders: &ShaderTable,
    parent: NodeIdx,
    point: Vec2D,
    skip_zero_opacity: bool,
    collect_nonzero: bool,
    collect_z0: bool,
    collect_above: bool,
    order: &mut usize,
    pos_above: &mut Vec<(i32, f32, usize, NodeIdx)>,
    pos_gt0: &mut Vec<(i32, usize, NodeIdx)>,
    pos_z0: &mut Vec<HitZ0Node>,
    neg_ctxs: &mut Vec<(i32, usize, NodeIdx)>,
) {
    if !collect_nonzero && !collect_z0 && !collect_above {
        return;
    }
    let mut child = tree.first_child(parent);
    while child.is_some() {
        let flags = tree.flags(child);
        let is_overlay =
            tree.kind(child) == NodeKind::Box && layout.is_box_overlay(BoxId(tree.payload(child)));
        let visible_for_pass = !is_overlay
            && !flags.intersects(NodeFlags(
                NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
            ))
            && (!skip_zero_opacity || transforms.effective_opacity(child) > 0.0);
        if visible_for_pass {
            if let Some(layer) = child_stacking_layer(tree, layout, child) {
                match layer {
                    HitStackingLayer::Above(z_index, above_rank) => {
                        if collect_above && transforms.effective_opacity(child) > 0.0 {
                            let idx = *order;
                            *order += 1;
                            pos_above.push((z_index, above_rank, idx, child));
                        }
                    }
                    HitStackingLayer::Negative(z_index) => {
                        if collect_nonzero {
                            let idx = *order;
                            *order += 1;
                            neg_ctxs.push((z_index, idx, child));
                        }
                    }
                    HitStackingLayer::Positive(z_index) => {
                        if collect_nonzero {
                            let idx = *order;
                            *order += 1;
                            pos_gt0.push((z_index, idx, child));
                        }
                    }
                    HitStackingLayer::Z0 => {
                        if collect_z0 {
                            pos_z0.push(HitZ0Node::Ctx(child));
                        }
                    }
                }
            } else if is_positioned_box(tree, layout, child) {
                if collect_z0 {
                    pos_z0.push(HitZ0Node::PositionedAuto(child));
                }
                match draw_order.node_isolation(tree, layout, shaders, child) {
                    NodeIsolation::Full => {}
                    NodeIsolation::ClipAllowsAbove => {
                        if collect_above {
                            collect_hoisted_layers(
                                tree,
                                transforms,
                                layout,
                                draw_order,
                                shaders,
                                child,
                                point,
                                skip_zero_opacity,
                                false,
                                false,
                                true,
                                order,
                                pos_above,
                                pos_gt0,
                                pos_z0,
                                neg_ctxs,
                            );
                        }
                    }
                    NodeIsolation::None => {
                        let child_clip_ok = box_clip_allows(tree, transforms, layout, child, point);
                        let recurse_nonzero = collect_nonzero && child_clip_ok;
                        if recurse_nonzero || collect_above {
                            collect_hoisted_layers(
                                tree,
                                transforms,
                                layout,
                                draw_order,
                                shaders,
                                child,
                                point,
                                skip_zero_opacity,
                                recurse_nonzero,
                                false,
                                collect_above,
                                order,
                                pos_above,
                                pos_gt0,
                                pos_z0,
                                neg_ctxs,
                            );
                        }
                    }
                }
            } else {
                match draw_order.node_isolation(tree, layout, shaders, child) {
                    NodeIsolation::Full => {}
                    NodeIsolation::ClipAllowsAbove => {
                        if collect_above {
                            collect_hoisted_layers(
                                tree,
                                transforms,
                                layout,
                                draw_order,
                                shaders,
                                child,
                                point,
                                skip_zero_opacity,
                                false,
                                false,
                                true,
                                order,
                                pos_above,
                                pos_gt0,
                                pos_z0,
                                neg_ctxs,
                            );
                        }
                    }
                    NodeIsolation::None => {
                        let child_clip_ok = box_clip_allows(tree, transforms, layout, child, point);
                        if child_clip_ok {
                            collect_hoisted_layers(
                                tree,
                                transforms,
                                layout,
                                draw_order,
                                shaders,
                                child,
                                point,
                                skip_zero_opacity,
                                collect_nonzero,
                                collect_z0,
                                collect_above,
                                order,
                                pos_above,
                                pos_gt0,
                                pos_z0,
                                neg_ctxs,
                            );
                        } else if collect_above {
                            collect_hoisted_layers(
                                tree,
                                transforms,
                                layout,
                                draw_order,
                                shaders,
                                child,
                                point,
                                skip_zero_opacity,
                                false,
                                false,
                                true,
                                order,
                                pos_above,
                                pos_gt0,
                                pos_z0,
                                neg_ctxs,
                            );
                        }
                    }
                }
            }
        }
        child = tree.next_sibling(child);
    }
}

#[allow(clippy::too_many_arguments)]
fn hit_test_in_flow(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    texts: &TextTable,
    draw_order: &DrawOrder,
    shaders: &ShaderTable,
    node: NodeIdx,
    point: Vec2D,
) -> Option<NodeIdx> {
    if tree.kind(node) == NodeKind::Box && layout.is_box_overlay(BoxId(tree.payload(node))) {
        return None;
    }
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags(
        NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
    )) {
        return None;
    }
    let iso = draw_order.node_isolation(tree, layout, shaders, node);
    if iso != NodeIsolation::None {
        return hit_test_subtree(
            tree,
            transforms,
            layout,
            texts,
            draw_order,
            shaders,
            node,
            point,
            iso == NodeIsolation::Full,
        );
    }
    if !box_clip_allows(tree, transforms, layout, node, point) {
        return None;
    }
    let mut child = tree.last_child(node);
    while child.is_some() {
        if child_stacking_layer(tree, layout, child).is_none()
            && !is_positioned_box(tree, layout, child)
            && let Some(hit) = hit_test_in_flow(
                tree, transforms, layout, texts, draw_order, shaders, child, point,
            )
        {
            return Some(hit);
        }
        child = tree.prev_sibling(child);
    }
    hit_test_self(tree, transforms, layout, texts, node, point)
}

#[allow(clippy::too_many_arguments)]
fn hit_test_positioned_auto(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    texts: &TextTable,
    draw_order: &DrawOrder,
    shaders: &ShaderTable,
    node: NodeIdx,
    point: Vec2D,
) -> Option<NodeIdx> {
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags(
        NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
    )) {
        return None;
    }
    let iso = draw_order.node_isolation(tree, layout, shaders, node);
    if iso != NodeIsolation::None {
        return hit_test_subtree(
            tree,
            transforms,
            layout,
            texts,
            draw_order,
            shaders,
            node,
            point,
            iso == NodeIsolation::Full,
        );
    }
    if !box_clip_allows(tree, transforms, layout, node, point) {
        return None;
    }
    let mut pos_above = Vec::new();
    let mut pos_gt0 = Vec::new();
    let mut local_z0 = Vec::new();
    let mut neg_ctxs = Vec::new();
    let mut order = 0usize;
    collect_hoisted_layers(
        tree,
        transforms,
        layout,
        draw_order,
        shaders,
        node,
        point,
        false,
        false,
        true,
        false,
        &mut order,
        &mut pos_above,
        &mut pos_gt0,
        &mut local_z0,
        &mut neg_ctxs,
    );
    for &item in local_z0.iter().rev() {
        let hit = match item {
            HitZ0Node::Ctx(child_ctx) => hit_test_subtree(
                tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true,
            ),
            HitZ0Node::PositionedAuto(child_pos) => hit_test_positioned_auto(
                tree, transforms, layout, texts, draw_order, shaders, child_pos, point,
            ),
        };
        if hit.is_some() {
            return hit;
        }
    }
    let mut child = tree.last_child(node);
    while child.is_some() {
        if child_stacking_layer(tree, layout, child).is_none()
            && !is_positioned_box(tree, layout, child)
            && let Some(hit) = hit_test_in_flow(
                tree, transforms, layout, texts, draw_order, shaders, child, point,
            )
        {
            return Some(hit);
        }
        child = tree.prev_sibling(child);
    }
    hit_test_self(tree, transforms, layout, texts, node, point)
}

fn hit_test_self(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    texts: &TextTable,
    node: NodeIdx,
    point: Vec2D,
) -> Option<NodeIdx> {
    // Self hit test for pressable text runs, boxes, and text inputs.
    if !tree.node_is_css_visible(node) {
        return None;
    }
    match tree.kind(node) {
        NodeKind::Text => {
            let text_id = TextId(tree.payload(node));
            let local = world_to_local(transforms.world(node), point)?;
            if let Some(run_node) = texts.hit_test_pressable_run(text_id, local) {
                return Some(run_node);
            }
        }
        NodeKind::Box => {
            let box_id = BoxId(tree.payload(node));
            let local = world_to_local(transforms.world(node), point)?;
            let rect = layout.solved_rect(box_id);
            let bounds = Aabb::new(0.0, 0.0, rect.width, rect.height);
            let radii = layout.box_radii(box_id);
            if overflow_clip_contains(local, bounds, radii, (true, true)) {
                return Some(node);
            }
        }
        NodeKind::TextInput | NodeKind::Model3d | NodeKind::ShaderDrawable | NodeKind::Scene3d => {
            let local = world_to_local(transforms.world(node), point)?;
            let (w, h) = resolve_drawable_hit_size(tree, transforms, layout, node);
            if w > 0.0
                && h > 0.0
                && local.x >= 0.0
                && local.y >= 0.0
                && local.x <= w
                && local.y <= h
            {
                return Some(node);
            }
        }
        NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout => {
            if !tree.flags(node).contains(NodeFlags::INTERACTIVE_SCRIPT) {
                return None;
            }
            let local = world_to_local(transforms.world(node), point)?;
            let (w, h) = resolve_drawable_hit_size(tree, transforms, layout, node);
            if w > 0.0
                && h > 0.0
                && local.x >= 0.0
                && local.y >= 0.0
                && local.x <= w
                && local.y <= h
            {
                return Some(node);
            }
        }
        _ => {}
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn hit_test_subtree(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    texts: &TextTable,
    draw_order: &DrawOrder,
    shaders: &ShaderTable,
    node: NodeIdx,
    point: Vec2D,
    collect_above: bool,
) -> Option<NodeIdx> {
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags(
        NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
    )) {
        return None;
    }
    let collect_above = collect_above && draw_order.has_above_ctxs();
    let clip_ok = box_clip_allows(tree, transforms, layout, node, point);
    let node_is_full = node != NodeIdx::ROOT
        && draw_order.node_isolation(tree, layout, shaders, node) == NodeIsolation::Full;

    // Collect hoisted child stacking layers in forward tree order across
    // non-stacking, non-isolating wrappers (matching draw_order.rs / CSS 2.1
    // Appendix E Step 8). All Vecs stay zero-allocation when empty.
    let mut pos_above: Vec<(i32, f32, usize, NodeIdx)> = Vec::new();
    let mut pos_gt0: Vec<(i32, usize, NodeIdx)> = Vec::new();
    let mut pos_z0: Vec<HitZ0Node> = Vec::new();
    let mut neg_ctxs: Vec<(i32, usize, NodeIdx)> = Vec::new();
    let mut order = 0usize;

    if !clip_ok {
        if collect_above && !node_is_full {
            collect_hoisted_layers(
                tree,
                transforms,
                layout,
                draw_order,
                shaders,
                node,
                point,
                false,
                false,
                false,
                true,
                &mut order,
                &mut pos_above,
                &mut pos_gt0,
                &mut pos_z0,
                &mut neg_ctxs,
            );
            if !pos_above.is_empty() {
                crate::compact_sort::sort_by(&mut pos_above, |a, b| {
                    b.0.cmp(&a.0)
                        .then_with(|| b.1.total_cmp(&a.1))
                        .then_with(|| b.2.cmp(&a.2))
                });
                for &(_, _, _, child_ctx) in &pos_above {
                    if let Some(hit) = hit_test_subtree(
                        tree, transforms, layout, texts, draw_order, shaders, child_ctx, point,
                        true,
                    ) {
                        return Some(hit);
                    }
                }
            }
        }
        return None;
    }

    collect_hoisted_layers(
        tree,
        transforms,
        layout,
        draw_order,
        shaders,
        node,
        point,
        false,
        true,
        true,
        collect_above,
        &mut order,
        &mut pos_above,
        &mut pos_gt0,
        &mut pos_z0,
        &mut neg_ctxs,
    );

    // 1. `fadeOutside == 3` above-list stacking contexts (front-to-back).
    if !pos_above.is_empty() {
        crate::compact_sort::sort_by(&mut pos_above, |a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.total_cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
        });
        for &(_, _, _, child_ctx) in &pos_above {
            if let Some(hit) = hit_test_subtree(
                tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true,
            ) {
                return Some(hit);
            }
        }
    }

    // 2. Positive z-index stacking contexts (front-to-back).
    if !pos_gt0.is_empty() {
        crate::compact_sort::sort_by(&mut pos_gt0, |a, b| {
            b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1))
        });
        for &(_, _, child_ctx) in &pos_gt0 {
            if let Some(hit) = hit_test_subtree(
                tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true,
            ) {
                return Some(hit);
            }
        }
    }

    // 3. CSS Step 8 (z-level 0): positioned `z-index: auto` boxes and `z-index: 0` /
    //    `opacity < 1` stacking contexts interleaved in reverse tree order.
    for &item in pos_z0.iter().rev() {
        let hit = match item {
            HitZ0Node::Ctx(child_ctx) => hit_test_subtree(
                tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true,
            ),
            HitZ0Node::PositionedAuto(child_pos) => hit_test_positioned_auto(
                tree, transforms, layout, texts, draw_order, shaders, child_pos, point,
            ),
        };
        if hit.is_some() {
            return hit;
        }
    }

    // 4. Normal in-flow non-positioned descendants in reverse tree order.
    let mut child = tree.last_child(node);
    while child.is_some() {
        if child_stacking_layer(tree, layout, child).is_none()
            && !is_positioned_box(tree, layout, child)
            && let Some(hit) = hit_test_in_flow(
                tree, transforms, layout, texts, draw_order, shaders, child, point,
            )
        {
            return Some(hit);
        }
        child = tree.prev_sibling(child);
    }

    let neg_behind_self = (node == NodeIdx::ROOT
        || flags.contains(NodeFlags::IS_STACKING_CTX)
        || child_stacking_layer(tree, layout, node).is_some())
        && !flags.intersects(NodeFlags(NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0));
    if neg_behind_self {
        // 5a. Stacking context owner itself (paints in front of negative z-index children).
        if let Some(hit) = hit_test_self(tree, transforms, layout, texts, node, point) {
            return Some(hit);
        }
        // 6a. Negative z-index stacking contexts (front-to-back; painted behind owner).
        if !neg_ctxs.is_empty() {
            crate::compact_sort::sort_by(&mut neg_ctxs, |a, b| {
                b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1))
            });
            for &(_, _, child_ctx) in &neg_ctxs {
                if let Some(hit) = hit_test_subtree(
                    tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true,
                ) {
                    return Some(hit);
                }
            }
        }
    } else {
        // 5b. Isolated non-stacking container paints negative z-index children
        //     after its own box paint and inside its isolation scope.
        if !neg_ctxs.is_empty() {
            crate::compact_sort::sort_by(&mut neg_ctxs, |a, b| {
                b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1))
            });
            for &(_, _, child_ctx) in &neg_ctxs {
                if let Some(hit) = hit_test_subtree(
                    tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true,
                ) {
                    return Some(hit);
                }
            }
        }
        if let Some(hit) = hit_test_self(tree, transforms, layout, texts, node, point) {
            return Some(hit);
        }
    }

    None
}

#[inline]
fn transform_local_bounds(world: Mat2D, width: f32, height: f32) -> Aabb {
    let corners = [
        world * Vec2D::new(0.0, 0.0),
        world * Vec2D::new(width, 0.0),
        world * Vec2D::new(0.0, height),
        world * Vec2D::new(width, height),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for c in corners {
        min_x = min_x.min(c.x);
        min_y = min_y.min(c.y);
        max_x = max_x.max(c.x);
        max_y = max_y.max(c.y);
    }
    Aabb::new(min_x, min_y, max_x, max_y)
}

#[allow(clippy::too_many_arguments)]
fn collect_hits_in_flow(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    texts: &TextTable,
    draw_order: &DrawOrder,
    shaders: &ShaderTable,
    node: NodeIdx,
    point: Vec2D,
    out: &mut Vec<(NodeIdx, Aabb)>,
) {
    if tree.kind(node) == NodeKind::Box && layout.is_box_overlay(BoxId(tree.payload(node))) {
        return;
    }
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags(
        NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
    )) {
        return;
    }
    if transforms.effective_opacity(node) <= 0.0 {
        return;
    }
    let iso = draw_order.node_isolation(tree, layout, shaders, node);
    if iso != NodeIsolation::None {
        collect_hits_subtree(
            tree,
            transforms,
            layout,
            texts,
            draw_order,
            shaders,
            node,
            point,
            iso == NodeIsolation::Full,
            out,
        );
        return;
    }
    if !box_clip_allows(tree, transforms, layout, node, point) {
        return;
    }
    let mut child = tree.last_child(node);
    while child.is_some() {
        if child_stacking_layer(tree, layout, child).is_none()
            && !is_positioned_box(tree, layout, child)
        {
            collect_hits_in_flow(
                tree, transforms, layout, texts, draw_order, shaders, child, point, out,
            );
        }
        child = tree.prev_sibling(child);
    }
    collect_hits_self(tree, transforms, layout, texts, node, point, out);
}

#[allow(clippy::too_many_arguments)]
fn collect_hits_positioned_auto(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    texts: &TextTable,
    draw_order: &DrawOrder,
    shaders: &ShaderTable,
    node: NodeIdx,
    point: Vec2D,
    out: &mut Vec<(NodeIdx, Aabb)>,
) {
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags(
        NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
    )) {
        return;
    }
    if transforms.effective_opacity(node) <= 0.0 {
        return;
    }
    let iso = draw_order.node_isolation(tree, layout, shaders, node);
    if iso != NodeIsolation::None {
        collect_hits_subtree(
            tree,
            transforms,
            layout,
            texts,
            draw_order,
            shaders,
            node,
            point,
            iso == NodeIsolation::Full,
            out,
        );
        return;
    }
    if !box_clip_allows(tree, transforms, layout, node, point) {
        return;
    }
    let mut pos_above = Vec::new();
    let mut pos_gt0 = Vec::new();
    let mut local_z0 = Vec::new();
    let mut neg_ctxs = Vec::new();
    let mut order = 0usize;
    collect_hoisted_layers(
        tree,
        transforms,
        layout,
        draw_order,
        shaders,
        node,
        point,
        true,
        false,
        true,
        false,
        &mut order,
        &mut pos_above,
        &mut pos_gt0,
        &mut local_z0,
        &mut neg_ctxs,
    );
    for &item in local_z0.iter().rev() {
        match item {
            HitZ0Node::Ctx(child_ctx) => collect_hits_subtree(
                tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true, out,
            ),
            HitZ0Node::PositionedAuto(child_pos) => collect_hits_positioned_auto(
                tree, transforms, layout, texts, draw_order, shaders, child_pos, point, out,
            ),
        }
    }
    let mut child = tree.last_child(node);
    while child.is_some() {
        if child_stacking_layer(tree, layout, child).is_none()
            && !is_positioned_box(tree, layout, child)
        {
            collect_hits_in_flow(
                tree, transforms, layout, texts, draw_order, shaders, child, point, out,
            );
        }
        child = tree.prev_sibling(child);
    }
    collect_hits_self(tree, transforms, layout, texts, node, point, out);
}

#[allow(clippy::too_many_arguments)]
fn collect_hits_subtree(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    texts: &TextTable,
    draw_order: &DrawOrder,
    shaders: &ShaderTable,
    node: NodeIdx,
    point: Vec2D,
    collect_above: bool,
    out: &mut Vec<(NodeIdx, Aabb)>,
) {
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags(
        NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
    )) {
        return;
    }
    if transforms.effective_opacity(node) <= 0.0 {
        return;
    }

    let collect_above = collect_above && draw_order.has_above_ctxs();
    let clip_ok = box_clip_allows(tree, transforms, layout, node, point);
    let node_is_full = node != NodeIdx::ROOT
        && draw_order.node_isolation(tree, layout, shaders, node) == NodeIsolation::Full;
    let mut pos_above: Vec<(i32, f32, usize, NodeIdx)> = Vec::new();
    let mut pos_gt0: Vec<(i32, usize, NodeIdx)> = Vec::new();
    let mut pos_z0: Vec<HitZ0Node> = Vec::new();
    let mut neg_ctxs: Vec<(i32, usize, NodeIdx)> = Vec::new();
    let mut order = 0usize;

    if !clip_ok {
        if collect_above && !node_is_full {
            collect_hoisted_layers(
                tree,
                transforms,
                layout,
                draw_order,
                shaders,
                node,
                point,
                true,
                false,
                false,
                true,
                &mut order,
                &mut pos_above,
                &mut pos_gt0,
                &mut pos_z0,
                &mut neg_ctxs,
            );
            if !pos_above.is_empty() {
                crate::compact_sort::sort_by(&mut pos_above, |a, b| {
                    b.0.cmp(&a.0)
                        .then_with(|| b.1.total_cmp(&a.1))
                        .then_with(|| b.2.cmp(&a.2))
                });
                for &(_, _, _, child_ctx) in &pos_above {
                    collect_hits_subtree(
                        tree, transforms, layout, texts, draw_order, shaders, child_ctx, point,
                        true, out,
                    );
                }
            }
        }
        return;
    }

    collect_hoisted_layers(
        tree,
        transforms,
        layout,
        draw_order,
        shaders,
        node,
        point,
        true,
        true,
        true,
        collect_above,
        &mut order,
        &mut pos_above,
        &mut pos_gt0,
        &mut pos_z0,
        &mut neg_ctxs,
    );

    if !pos_above.is_empty() {
        crate::compact_sort::sort_by(&mut pos_above, |a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.total_cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
        });
        for &(_, _, _, child_ctx) in &pos_above {
            collect_hits_subtree(
                tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true, out,
            );
        }
    }
    if !pos_gt0.is_empty() {
        crate::compact_sort::sort_by(&mut pos_gt0, |a, b| {
            b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1))
        });
        for &(_, _, child_ctx) in &pos_gt0 {
            collect_hits_subtree(
                tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true, out,
            );
        }
    }
    for &item in pos_z0.iter().rev() {
        match item {
            HitZ0Node::Ctx(child_ctx) => collect_hits_subtree(
                tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true, out,
            ),
            HitZ0Node::PositionedAuto(child_pos) => collect_hits_positioned_auto(
                tree, transforms, layout, texts, draw_order, shaders, child_pos, point, out,
            ),
        }
    }
    let mut child = tree.last_child(node);
    while child.is_some() {
        if child_stacking_layer(tree, layout, child).is_none()
            && !is_positioned_box(tree, layout, child)
        {
            collect_hits_in_flow(
                tree, transforms, layout, texts, draw_order, shaders, child, point, out,
            );
        }
        child = tree.prev_sibling(child);
    }

    let neg_behind_self = (node == NodeIdx::ROOT
        || flags.contains(NodeFlags::IS_STACKING_CTX)
        || child_stacking_layer(tree, layout, node).is_some())
        && !flags.intersects(NodeFlags(NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0));
    if neg_behind_self {
        collect_hits_self(tree, transforms, layout, texts, node, point, out);
        if !neg_ctxs.is_empty() {
            crate::compact_sort::sort_by(&mut neg_ctxs, |a, b| {
                b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1))
            });
            for &(_, _, child_ctx) in &neg_ctxs {
                collect_hits_subtree(
                    tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true,
                    out,
                );
            }
        }
    } else {
        if !neg_ctxs.is_empty() {
            crate::compact_sort::sort_by(&mut neg_ctxs, |a, b| {
                b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1))
            });
            for &(_, _, child_ctx) in &neg_ctxs {
                collect_hits_subtree(
                    tree, transforms, layout, texts, draw_order, shaders, child_ctx, point, true,
                    out,
                );
            }
        }
        collect_hits_self(tree, transforms, layout, texts, node, point, out);
    }
}

fn collect_hits_self(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    texts: &TextTable,
    node: NodeIdx,
    point: Vec2D,
    out: &mut Vec<(NodeIdx, Aabb)>,
) {
    if !tree.node_is_css_visible(node) {
        return;
    }
    let ni = node.as_usize();
    match tree.kind(node) {
        NodeKind::Text => {
            let text_id = TextId(tree.payload(node));
            let world = transforms.world(node);
            if let Some(local) = world_to_local(world, point) {
                let rect = layout.leaf_solved_rect(node);
                let (w, h) = if rect.width > 0.0 || rect.height > 0.0 {
                    (rect.width, rect.height)
                } else if let Some(entry) = texts.text(text_id) {
                    (entry.width.max(0.0), entry.height.max(0.0))
                } else {
                    (0.0, 0.0)
                };
                if let Some(run_node) = texts.hit_test_pressable_run(text_id, local) {
                    out.push((run_node, transform_local_bounds(world, w, h)));
                }
                if w > 0.0
                    && h > 0.0
                    && local.x >= 0.0
                    && local.y >= 0.0
                    && local.x <= w
                    && local.y <= h
                {
                    out.push((node, transform_local_bounds(world, w, h)));
                }
            }
        }
        NodeKind::Box => {
            let box_id = BoxId(tree.payload(node));
            let world = transforms.world(node);
            if let Some(local) = world_to_local(world, point) {
                let rect = layout.solved_rect(box_id);
                if rect.width > 0.0 && rect.height > 0.0 {
                    let bounds = Aabb::new(0.0, 0.0, rect.width, rect.height);
                    let radii = layout.box_radii(box_id);
                    if overflow_clip_contains(local, bounds, radii, (true, true)) {
                        out.push((node, transform_local_bounds(world, rect.width, rect.height)));
                    }
                }
            }
        }
        NodeKind::Image | NodeKind::Video => {
            let world = transforms.world(node);
            if let Some(local) = world_to_local(world, point) {
                let rect = layout.leaf_solved_rect(node);
                let (w, h) = if rect.width > 0.0 || rect.height > 0.0 {
                    (rect.width, rect.height)
                } else {
                    (
                        transforms.width.get(ni).copied().unwrap_or(0.0),
                        transforms.height.get(ni).copied().unwrap_or(0.0),
                    )
                };
                if w > 0.0
                    && h > 0.0
                    && local.x >= 0.0
                    && local.y >= 0.0
                    && local.x <= w
                    && local.y <= h
                {
                    out.push((node, transform_local_bounds(world, w, h)));
                }
            }
        }
        NodeKind::TextInput
        | NodeKind::ScriptedDrawable
        | NodeKind::ScriptedLayout
        | NodeKind::Model3d
        | NodeKind::Scene3d
        | NodeKind::ShaderDrawable => {
            let world = transforms.world(node);
            if let Some(local) = world_to_local(world, point) {
                let (w, h) = resolve_drawable_hit_size(tree, transforms, layout, node);
                if w > 0.0
                    && h > 0.0
                    && local.x >= 0.0
                    && local.y >= 0.0
                    && local.x <= w
                    && local.y <= h
                {
                    out.push((node, transform_local_bounds(world, w, h)));
                }
            }
        }
        _ => {}
    }
}

#[inline]
fn resolve_drawable_hit_size(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    node: NodeIdx,
) -> (f32, f32) {
    if tree.kind(node) == NodeKind::Scene3d {
        return crate::scene3d::resolve_scene3d_dimensions(tree, layout, transforms, node);
    }
    let rect = layout.leaf_solved_rect(node);
    if rect.width > 0.0 || rect.height > 0.0 {
        return (rect.width, rect.height);
    }
    let ni = node.as_usize();
    let tw = transforms.width.get(ni).copied().unwrap_or(0.0);
    let th = transforms.height.get(ni).copied().unwrap_or(0.0);
    if tw > 0.0 || th > 0.0 {
        return (tw, th);
    }
    let parent = tree.parent(node);
    if parent.is_some() && parent != NodeIdx::ROOT && tree.kind(parent) == NodeKind::Box {
        let pr = layout.solved_rect(BoxId(tree.payload(parent)));
        return (pr.width, pr.height);
    }
    (0.0, 0.0)
}

#[inline]
fn world_to_local(world: Mat2D, point: Vec2D) -> Option<Vec2D> {
    let mut inv = Mat2D::default();
    if !world.invert(&mut inv) {
        return None;
    }
    Some(inv * point)
}

fn collect_focusables(
    tree: &TreeTable,
    semantics: &SemanticsTable,
    node: NodeIdx,
    hidden_overlays: &[NodeIdx],
    out: &mut Vec<NodeIdx>,
) {
    if hidden_overlays.contains(&node) {
        return;
    }
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags(
        NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
    )) {
        return;
    }
    let is_input_wrapper =
        tree.kind(node) == NodeKind::Box && find_input_box_text_input(tree, node).is_some();
    if !is_input_wrapper
        && flags.contains(NodeFlags::HAS_FOCUS)
        && tree.node_is_css_visible(node)
        && !semantics.nearest_disabled(tree, node)
    {
        out.push(node);
    }
    let mut child = tree.first_child(node);
    while child.is_some() {
        collect_focusables(tree, semantics, child, hidden_overlays, out);
        child = tree.next_sibling(child);
    }
}

fn prev_char_boundary(s: &str, mut byte_idx: usize) -> usize {
    if byte_idx == 0 {
        return 0;
    }
    byte_idx = byte_idx.min(s.len()).saturating_sub(1);
    while byte_idx > 0 && !s.is_char_boundary(byte_idx) {
        byte_idx -= 1;
    }
    byte_idx
}

fn next_char_boundary(s: &str, mut byte_idx: usize) -> usize {
    if byte_idx >= s.len() {
        return s.len();
    }
    byte_idx += 1;
    while byte_idx < s.len() && !s.is_char_boundary(byte_idx) {
        byte_idx += 1;
    }
    byte_idx
}

#[inline]
fn slider_normalized_value(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    slider_node: NodeIdx,
    world_pos: Vec2D,
) -> f32 {
    let Some(local) = world_to_local(transforms.world(slider_node), world_pos) else {
        return 0.0;
    };
    let box_id = BoxId(tree.payload(slider_node));
    let content = layout.solved_content_rect(box_id);
    if !content.width.is_finite() || content.width <= 0.0 {
        return 0.0;
    }
    ((local.x - content.x) / content.width).clamp(0.0, 1.0)
}

/// Normalize text for single-line fields (`\r\n`, `\n`, `\r` -> single `' '`).
pub(crate) fn normalize_text_for_field(s: &str, multiline: bool) -> String {
    if multiline {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
        } else if c == '\n' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// Clamp `byte_idx` down to the nearest valid UTF-8 character boundary `<= s.len()`.
#[inline]
pub(crate) fn clamp_char_boundary(s: &str, byte_idx: usize) -> usize {
    let mut b = byte_idx.min(s.len());
    while b > 0 && !s.is_char_boundary(b) {
        b -= 1;
    }
    b
}

/// Convert a UTF-16 code-unit offset to a valid UTF-8 byte offset in `s`,
/// snapping mid-surrogate offsets down to the start of the scalar value.
pub(crate) fn utf16_to_byte_floor(s: &str, utf16_offset: usize) -> usize {
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        let next_u16 = u16_pos + ch.len_utf16();
        if utf16_offset < next_u16 {
            return byte_idx;
        }
        u16_pos = next_u16;
    }
    s.len()
}

/// Convert a UTF-16 code-unit offset to a valid UTF-8 byte offset in `s`,
/// snapping mid-surrogate offsets up to the end of the scalar value.
pub(crate) fn utf16_to_byte_ceil(s: &str, utf16_offset: usize) -> usize {
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if utf16_offset <= u16_pos {
            return byte_idx;
        }
        let next_u16 = u16_pos + ch.len_utf16();
        if utf16_offset <= next_u16 {
            return byte_idx + ch.len_utf8();
        }
        u16_pos = next_u16;
    }
    s.len()
}
