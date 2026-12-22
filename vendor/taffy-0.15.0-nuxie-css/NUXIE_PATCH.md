# Nuxie patches for taffy 0.15.0

Every changed site in `src` carries a `// nuxie-css:` comment. Everything
else is the published package unchanged.

## Measure replaced wrappers before placing their children

`src/tree/taffy_tree.rs`, `TaffyView::compute_child_layout`: a visible replaced
node with children and a measurement context calls the measurement callback
before container layout. Its measured border-box size becomes the known size
for placing those children. Hidden nodes and ordinary containers keep their
existing dispatch.

The runtime uses this for a CSS picture box with a filling Image or Video
participant. The ordinary leaf callback cannot size that box because Taffy
dispatches nodes with children straight to block, flex or grid layout. This
hook lets the runtime use the same measurement resolver as a direct picture
participant, then preserve the child's layout, paint and fit. No natural
ratio is stored in Style::aspect_ratio or in a separate style field. The
runtime reads current picture dimensions whenever invalidated layout measures
the node, and authored aspect-ratio stays in its existing style field.

Runtime guards in `layout_fit_content_tests.rs` cover natural block size,
column stretching, definite width in a flex row, padding with border-box
sizing, height constraints and frame changes without manual invalidation.

## In-flow children count their margin boxes in scrollable overflow

Stock 0.15.0 counts a child's border box (and the descendant overflow it
lets escape) in its parent's scrollable overflow, leaves the child's margins
out, and adds a scroll container's end padding after all of that overflow.
Chrome extends the end padding past the margin boxes of the scroll
container's own in-flow children, and counts everything else as it is: a
last item's end margin and the padding extend a scroll range, while a
descendant overflowing its parent, a descendant's margin and an absolutely
positioned child get neither.
[CSS Overflow 3](https://www.w3.org/TR/css-overflow-3/#scrollable) requires
the margin boxes for flex and grid items and leaves other boxes undefined;
Chrome does it for block children as well, including a margin collapsed
through a child. The padding placement is ported from the Taffy copy in
Expo's Exact (its patch 67) and rewritten against this copy.

`src/compute/common/scrollable_overflow.rs` keeps the two parts apart in
`InflowOverflow`: `overflow` is the stock rectangle, `margin_boxes` the union
of the in-flow children's margin boxes. `InflowOverflow::rect` joins them: a
scroll container gets `overflow` joined with `margin_boxes` grown by its end
padding; any other box gets `overflow` alone.
`compute_inflow_overflow_contribution` gives what one child adds to both.
Callers:

- `src/compute/flexbox.rs`, `calculate_flex_item` and `final_layout_pass`:
  every flex item, with its used margins (auto margins included).
- `overflow_from_border_box` in the same file, called at every contribution
  site (block, flex, grid, absolute): a child's overflow rectangle is
  measured from its padding box and joined at its border-box location, so
  it is first moved by the child's start border. Stock left that out (a
  200-point descendant of a child with 10-point borders ended 10 short),
  which the earlier every-level end padding had hidden.
- `src/compute/grid/types/grid_item.rs`, `minimum_contribution`: the
  result is floored by the item's padding and border, whatever it comes
  from (a preferred size, `min-height: 0`, a scroll container, a flexible
  track), so a
  border-box `height: 0` item with 20 of padding gets a 40-point track, as
  in Chrome (stock sized the track to the margin alone).
- `src/compute/grid/mod.rs`: a grid's `margin_boxes` is the extent of its
  tracks. Chrome pads the tracks: an item wider than its column, or its
  margin past it, gets no padding, and an empty track still counts. Items
  add their overflow only (`src/compute/grid/alignment.rs`).
- `src/compute/block.rs`, `compute_inner`: after `align-content` has moved
  the flow, in-flow block children add their inline margins (a float
  adds its whole margin box), and the block-axis end comes from the flow:
  `perform_final_layout_on_in_flow_children` returns the in-flow content's
  end after its trailing collapsed margins. A `relative_offset` field on the
  block item keeps each child's relative shift.
- `src/compute/grid/alignment.rs`: `relative_offset`, the relative shift
  `align_item_within_area` applied inline, is a helper of its own (the
  earlier margin patch shared it).

Rules:

- The padded margin boxes are joined with the overflow, so a negative margin
  never hides a border box or descendant overflow.
- The margin box sits at the child's in-flow position: callers pass the
  `position: relative` shift already in the location, and the stock
  contribution keeps the shifted border box, as Chrome counts both.
- In block flow the flow's end after the trailing collapsed margins counts,
  also when those margins collapse through the container to its parent. A
  child with a height also counts to its own bottom margin edge:
  its margin collapsed with its last descendants' that adjoin it, and not
  with what follows it (a 120-point child followed by an empty one with a
  -40 top margin still ends at 120; an auto-height child with a 120 bottom
  margin whose last child has -50 ends 70 past its border box). A self-collapsing child counts only where it
  sits; its margins count through the collapsed end.
- RTL callers pass mirrored locations, so the logical start margin is the
  physical right one.
- The margin box counts even when the border box is empty (an empty spacer
  with a bottom margin), as in Chrome. Each axis counts on its
  own, and a negative end margin pulls the end edge back no further than
  the border box's start edge.
- A box with no width or no height still passes on a descendant that
  overflows it toward the start (`compute_scrollable_overflow_contribution`
  judged emptiness from the end extent alone).
- Only a scroll container's own children count. The runtime puts a content
  box between a CSS scroller and its items, which are the scroller's
  children in the source HTML. `Style::scroll_content` (not a CSS property;
  `CoreStyle::scroll_content`) marks that box: it reports its own children's
  margin boxes in `LayoutOutput::scroll_content_margin_boxes`, and its
  parent counts them as its own children's. A marked box that clips or
  contains its overflow keeps them in. The runtime sets the flag on a
  CSS viewport's content box in `LayoutComponent::apply_scroll_content_minimum`.

### Measurements

Headless Chrome 156, a 100 by 96 scroller with 5 and 11 points of vertical
padding (or the horizontal equivalent), a 120-point item and a 17-point end
margin:

| Case | Chrome | Stock | Fork |
|---|---|---|---|
| flex column, grid, block, flex row, RTL flex row, block row | 57 | 40 | 57 |
| block, the margin collapsed through an auto-height child | 57 | 40 | 57 |
| empty last item with a 17-point bottom margin (flex and block) | 57 | 40 | 57 |

A 100 by 80 scroller without padding:

| Case | Chrome | Stock | Fork |
|---|---|---|---|
| 120-point item, `top: 30px`, 17-point bottom margin (flex, grid, block) | 70 | 70 | 70 |
| the same with `top: -30px` (flex) | 57 | 10 | 57 |
| empty block (margins 10, 17) between a 120-point and a 1-point block | 58 | 58 | 58 |
| the empty block last, margins 10 and 17, or 30 and 17 | 57, 70 | 40 | 57, 70 |
| the empty block, then a 1-point block with a 20-point top margin | 61 | 61 | 61 |
| the empty flex item last, margins 10 and 17 (flex margins do not collapse) | 67 | 40 | 67 |

nuxie-dev's Chrome differential fixtures, ranges at widths 360, 402, 520:

| Case | Chrome |
|---|---|
| c045, flex | (132, 176), (128, 176), (116, 176) |
| c147, grid | (0, 594), (0, 494), (0, 494) |
| c297, flex | (41, 298), (12, 298), (0, 298) |

### End padding, Chrome 152

The same 100 by 96 scroller with 5 and 11 points of vertical padding:

| Case | Chrome | Stock | Before this port | Fork |
|---|---|---|---|---|
| a 200-point descendant overflowing the 120-point item | 109 | 120 | 120 | 109 |
| the same, the descendant with a 17-point bottom margin | 109 | 120 | 137 | 109 |
| a last child with a -10 bottom margin | 30 | 40 | 40 | 30 |

### Known differences from Chrome

A `row-reverse` or `column-reverse` flex scroller scrolls toward its start
in Chrome (a 300-point item with a 15-point margin in a 200-point scroller
with 10 points of padding reads 335); stock and the fork read no range
there. Not part of this patch.

A grid scroller with tracks and no children scrolls to its tracks in Chrome
(a 300 by 200 track in a 200 by 100 scroller with 10 points of padding
reads 320 by 220). `TaffyTree` lays out a childless node as a leaf, so the
grid code does not run and there is no range.

Overflow wholly before the scroller's origin cannot be scrolled to in
Chrome (a 200 by 20 box in a zero-height column, pulled 100 above a 100 by
96 scroller, leaves the scroll width at 100). Inside the runtime's content
box it still counts (200): the content box is not the scroller and does not
know the scroller's start padding, which can reach such overflow (a box
pulled 30 up into 20 of top padding reads 200 in Chrome and here). Stock
has the same difference for a box with a size.

### Guard tests

In the runtime's
`crates/nuxie-runtime/src/mechanical_port/source/layout_css_mode_tests.rs`:

- `css_scroll_overflow_taffy_fork_counts_the_last_items_margin`: a plain
  Taffy tree for flex, grid and block scrollers; 57 with the patch, 40
  without it. A Taffy update that drops the patch fails here first.
- `css_scroll_overflow_flex_row_includes_final_margin_and_padding`,
  `css_scroll_overflow_flex_column_and_grid_include_final_margin_and_padding`,
  `css_scroll_overflow_rtl_includes_end_margin_and_padding`,
  `css_scroll_overflow_block_child_includes_its_end_margin`,
  `css_scroll_overflow_block_includes_a_margin_collapsed_through_a_child`,
  `css_scroll_overflow_empty_last_item_keeps_its_margin`,
  `css_scroll_overflow_block_row_includes_the_end_margin`,
  `css_scroll_overflow_relative_items_count_their_margin_before_the_shift`,
  `css_scroll_overflow_self_collapsing_spacers_count_their_collapsed_margin`:
  the Chrome measurements above, through the runtime's CSS records.
- `css_scroll_overflow_taffy_fork_end_padding_extends_children_not_descendants`:
  116 Chrome 152 scrollWidth by scrollHeight rows on plain Taffy trees, for
  block, flex and grid scrollers.
- `css_scroll_overflow_taffy_fork_block_margins_collapse_through_a_child`:
  8 Chrome 152 rows for a block child whose bottom margin collapses with
  its last descendants', 6 for a bordered or padded child's descendant, and 5 for a grid track floored by its item's
  padding.
- `css_scroll_overflow_end_padding_passes_through_the_content_box`: the end
  padding table above through the runtime's content box.
- `css_scroll_overflow_taffy_fork_clipping_content_box_keeps_its_items_in`
  and
  `css_scroll_overflow_taffy_fork_content_box_keeps_overflow_in_the_start_padding`:
  a marked content box passes nothing up when it clips, and does not drop
  overflow before its own origin, which the scroller's start padding can
  still reach.
- `css_scroll_overflow_descendants_do_not_gain_the_items_margin`: an item's
  margin is not added after its descendants' overflow (Chrome 120).
- `css_scroll_overflow_c045_flex_item_margin_box`,
  `css_scroll_overflow_c147_grid_final_margin`,
  `css_scroll_overflow_c297_flex_margin_and_viewport_padding`: the
  differential fixtures at all three widths.
- `translated_scroll_overflow_keeps_content_bounds_range`: translated
  (Rive) scrollers do not use Taffy's overflow and keep their range.

## Intrinsic single-line columns use outer hypothetical main sizes

In `src/compute/flexbox.rs`, `determine_container_main_size`, a column
with `flex-wrap: nowrap` sized under a min-content or max-content
constraint sums its items' outer hypothetical main sizes, then adds the
main-axis gaps and the container's padding and border insets. This applies
to every flex basis and does not depend on the grow or shrink factor.

`determine_flex_base_size` runs first and already computes
`hypothetical_inner_size` by clamping the flex base size by the resolved
minimum and maximum. The automatic minimum participates in this clamp:
for the non-replaced block items in the guard tests it is the smaller of
content size and a definite specified height, or zero for a scroll
container. `hypothetical_outer_size` adds the used margins. The patch
reuses that field rather than measuring content or resolving the limits
again. Flexible-length resolution then initializes each item's target
size from its hypothetical size as usual.

Upstream's preferred-size shortcut avoids an expensive measurement by
assuming an inherent-size measurement would return the preferred main
size. That is insufficient for intrinsic columns: an unresolved percentage
basis uses content and can size either below or above the specified
height. For example, `flex: 2; height: 80px` with 120 points of content
uses 120, while empty content uses zero.

Bypassing that shortcut alone also differs from Chrome. The general
column path measures content and floors it by the flex basis, allowing
content past a definite preferred height to enlarge the column. Chrome
156 instead uses the hypothetical size: `height: 80px` with 120 points of
content stays 80, as do `flex-basis: 0; height: 80px` and
`flex: 1 1 30px; height: 80px` with that content. The latter two reach 80
through their automatic minimum. A 100-point basis with the same content
stays 100.

Rows and wrapping columns (`wrap` and `wrap-reverse`) retain the upstream
intrinsic-sizing path, including both preferred-size shortcuts unchanged.
Only nowrap columns take the new branch, which requires
`!constants.is_wrap`, even when a wrapping container happens to collect
only one line. Wrapping columns have not been measured against Chrome.

A runtime layout root with definite available height can bypass the
intrinsic path. A block parent measures its children with max-content
available height and exposes the difference. Reverse direction, margins,
paint, sibling padding and borders, and scrolling are not required.

Guard tests in the runtime's `layout_css_mode_tests.rs`:

- `css_intrinsic_column_uses_hypothetical_item_heights`: all 15 supplied
  Chrome 156 measurements, each with a block parent, normal and reverse
  columns, and auto, min-content and max-content column heights. Covers
  auto, percentage and length bases, content below and above the specified
  height, explicit minimum and maximum heights, and hidden overflow.
- `css_intrinsic_column_sums_outer_hypothetical_sizes_and_gaps`: multiple
  items, positive and negative margins, a gap, padding and borders; the
  expected sizes are 80 and 50 for the items and 174 for the column.
- `css_flex_basis_percentage_in_a_column_under_a_block`: the minimal record
  tree, with normal and reverse columns and with and without an explicit
  column width.
- `css_flex_basis_taffy_intrinsic_columns_use_content`: a fresh plain Taffy
  tree under min-content and max-content constraints, both column
  directions, percentage, length and content bases, empty and 50-point
  content, and explicit minimum and maximum heights.
- `css_flex_basis_percentage_in_a_reverse_column_under_a_block_scroller`:
  the compiler's viewport/content-box lowering and the differential
  fixture's full geometry. Chrome 156 at width 360 gives the flexible
  item `[2, 453, 110, 0]`, its column `[-4, 431, 368, 144]`, and scroll
  range `(4, 433)`. Before either patch the item was 80 points tall and the
  vertical range was 513.
- The existing
  `css_flex_basis_percentage_ignores_the_height_against_an_indefinite_column`
  still covers painted and unpainted items, including growth to 140 in a
  definite 200-point column.

## Flex alignment follows Chrome on overflow

Three changes ported from the Taffy copy in Expo's Exact
(github.com/expo/exact, `vendor/taffy`, MIT; its patches 52, 53 and 55),
with Chrome 151 numbers from that project's fixtures.

- `src/compute/flexbox.rs`, `resolve_cross_axis_auto_margins`: auto
  cross-axis margins take positive free space only. An item larger than its
  line stays at the start edge: the top in a row, the left in a column, and
  the right in a right-to-left column, where the negative space becomes the
  item's cross offset. Stock gives the auto margin the negative space, so an
  80-point item with `margin-left: auto` in a 50-point column sits at -30
  where Chrome has 0.
- `src/compute/flexbox.rs`, `determine_used_cross_size`: a stretched item's
  cross size is floored at its padding and border, also when its maximum is
  smaller. Stock applies that floor only in child layout, so alignment
  places a narrower box than the one laid out: a stretched item with 40
  points of side padding in a 10-point right-to-left column sits at 0 where
  Chrome has -30.
- `src/compute/common/alignment.rs`, `apply_alignment_fallback`: when lines
  or items overflow, or there is one of them, `stretch` and `space-between`
  fall back to unsafe `flex-start`. Stock makes the fallback safe, which
  turns it into `start` on overflow and loses the reversal under
  `wrap-reverse`, a reversed main axis and a right-to-left column. CSS Align
  asks for safe `flex-start` for `space-between`; Chrome uses the unsafe
  one, and this follows Chrome. `space-around` and `space-evenly` keep their
  safe center. Grid and block callers share the function and are unchanged
  in effect: without flex reversal `start` and `flex-start` are the same
  edge.

Guard tests in the runtime's `layout_css_mode_tests.rs`, each on a plain
Taffy tree and each failing on stock 0.15.0:

- `css_flex_taffy_fork_cross_auto_margins_take_positive_space_only`: 13
  cases across rows, columns, a reversed column and right-to-left columns,
  with overflowing and fitting items.
- `css_flex_taffy_fork_stretched_item_is_never_narrower_than_its_padding`:
  the right-to-left and left-to-right 10-point columns and a fitting
  control.
- `css_flex_taffy_fork_overflowing_lines_keep_their_flex_start_edge`: 16
  cases of two wrapped lines, overflowing and fitting, under `wrap`,
  `wrap-reverse`, right-to-left columns, and the default, `stretch` and
  `space-between`.

## Flex container main size follows Chrome

Four changes in `determine_container_main_size` (`src/compute/flexbox.rs`),
ported from the Taffy copy in Expo's Exact (its patches 14, 33, 45 and 46),
with Chrome 151 numbers from that project's fixtures. The intrinsic nowrap
column arm above is kept as it is.

- In a column, an item's length on a line (definite space, and the wrapping
  min-content arm) is its flex base size clamped by the minimum that flexing enforces,
  the automatic minimum included, and by its max main size, floored by its
  padding and border, with the margin added last. Stock floors the base size
  by `min-*` alone and applies the padding floor after the margin. A
  wrapping column of three items with `flex-basis: 60px` around 100-point
  children was 60 tall where Chrome has 100; with `max-height: 70px` on the
  items Chrome has 70; with `margin-top: -10px` Chrome has 90. Rows are
  sized from intrinsic contributions (next section).
- A multi-line container is at least as long as its offered space only when
  it is a row. A wrapping column's automatic height is its longest line:
  three 60-point items in a 300-wide column with `max-height: 100px` make a
  column 60 tall in Chrome, where stock gave 100.
- An item's intrinsic contribution is clamped by its flex base size first
  and its min and max main size last (CSS Flexbox 9.9.1), and a scroll
  container's contribution is its base size clamped the same way, floored
  by its padding and border.
- The contribution's margin is added after the inner size is clamped. Added
  first, a negative margin was erased by `max(flex_basis)` and by the min
  and max clamp.
- A contribution is never smaller than the item's padding and border, also
  when its `max-*` is smaller than they are.

Guard tests in the runtime's `layout_css_mode_tests.rs`, on plain Taffy
trees built from Chrome rows:

- `css_flex_taffy_fork_wrapping_column_is_as_tall_as_its_longest_line`: 14
  rows of wrapping and nowrap columns with `max-height`, `min-height`,
  inverted bounds, padding, a gap, and reversed directions.
- `css_flex_taffy_fork_item_length_uses_the_enforced_minimum_and_maximum`:
  13 rows of columns whose items have a content-based minimum, a maximum, an
  explicit zero minimum, hidden overflow, padding and border, and negative
  and positive margins.
- `css_flex_taffy_fork_intrinsic_contribution_keeps_padding_under_a_small_maximum`:
  a max-content wrapping column of three padded items whose `max-height` is
  below their padding stays on one line, 90 tall.
- `css_flex_taffy_fork_auto_width_rows_keep_their_width`: two auto-width
  rows (a negative margin on a zero-basis item, and an item with a maximum
  under `max-width`) that the column change must not touch.

## Flex rows size from their items' intrinsic contributions

Ported from the Taffy copy in Expo's Exact (its patches 41, 47, 48 and 51),
with Chrome 151 rows from that project's fixtures, plus one change of our
own that the port made necessary (the first item). All in
`src/compute/flexbox.rs`.

- `determine_container_main_size`, definite arm: a row with an automatic
  width in definite space is fit-content sized,
  `min(max-content, max(min-content, available))`, from its items'
  intrinsic contributions. Stock summed flex bases, so a shrink-to-fit row
  of `flex: 1` items had no width, a row never grew to its min-content
  width, and a flex container that is a start-aligned item of a 100-point
  column was as wide as its unwrapped text (Chrome: 100, text wrapped).
  This one is ours: Exact gets fit-content from its own callers. A
  wrapping row that comes out wider than the space its lines were broken
  at is laid out again at its width (`compute_preliminary`).
- `intrinsic_line_item_sum` (the body of the stock intrinsic arm, now a
  function): in a row, an item with a definite flex basis that cannot flex
  to its contribution contributes its hypothetical size; a row has no
  clamping basis; a scroll container in a row is measured like any item;
  outer contributions are summed as they are. Stock went through a flex
  fraction and back, which lost a negative margin on an item with a zero
  inner basis (`width: 100px; flex-basis: 0; margin-right: -10px` beside a
  30-point item: Chrome 20, stock 30). `FlexItem::content_flex_fraction`
  is gone and `used_flex_basis_is_definite` is new.
- The same function: a stretched cross size is used for a contribution only
  from a definite cross size on a single line, without auto cross margins.
- `wrapping_row_min_content`: a wrapping row's min-content width is its
  widest item's own min-content contribution, and its max-content width is
  never narrower than that. Three items with `flex-basis: 60px` around
  100-point children in an 80-point box: Chrome 100 wide on three lines,
  stock 180 on one.
- `collect_flex_lines` and `compute_preliminary`: a row's max-content width
  is measured on one line also when it has a `max-width`; lines are then
  broken at the clamped width. Under min-content the row is laid out again
  at its resolved width. Line breaking sums items and gaps apart with
  1/1024 of a pixel of slack.

The fit-content arm made rows shrink in places where stock gave them the
whole offered width, so these follow from it (all ours, each a Chrome 152
row in the shrink-to-fit guard test):

- `measure_item_content_main_size` is the one measurement of an item's
  content: the base size step, the intrinsic sums and the wrapping row's
  min-content all measure in `SizingMode::ContentSize` with the cross size
  clamped by the item's cross minimum and maximum. Measuring in two sizing
  modes threw a node's cached sizes away at every level of nesting.
- Keyword sizes. A `min-content` or `max-content` width on a row's item is
  the constraint the item is measured under for its contribution
  (`main_size_keyword_constraint`), also when it has a flex basis; the same
  keyword as a flex basis does not replace the contribution. An item's
  keyword cross size is the space every measurement of it uses
  (`cross_size_keyword_available_space`), and a column's item with a keyword
  width is first measured for that width and then for its height at it
  (`column_item_keyword_width`).
- Cyclic percentages. An item's percentage minimum main size against an
  unknown container size is zero while the container is sized
  (`min_main_size_is_cyclic_percentage`). A row whose items have a
  percentage basis, width, minimum or maximum is laid out again once its
  width is known (`main_size_is_cyclic_percentage`), as is a wrapping row
  that came out at another width than its lines were broken at. A column
  whose width comes from its content measures items with a percentage
  width, minimum or maximum again once it has its width
  (`cross_size_is_cyclic_percentage`).
- `determine_container_cross_size`: the min-content width of a wrapping
  column is its widest line, not the sum of its lines.

Guard tests in the runtime's `layout_css_mode_tests.rs`, Chrome rows on
plain Taffy trees:

- `css_flex_taffy_fork_row_intrinsic_width_follows_chrome`: 39 rows.
- `css_flex_taffy_fork_wrapping_row_min_content_is_its_widest_item`: 38
  rows.
- `css_flex_taffy_fork_capped_row_wraps_at_its_clamped_width`: 16 rows.
- `css_fit_content_container_preserves_intrinsic_queries_and_size_limits`
  (`layout_fit_content_tests.rs`): its automatic-width case now expects
  Chrome's 100 instead of stock's 400.
- `css_flex_taffy_fork_shrink_to_fit_row_breaks_lines_at_its_own_width`:
  30 Chrome 152 rows for the items above.
- `css_flex_taffy_fork_nested_shrink_to_fit_rows_measure_each_level_once`:
  24 nested wrapping rows lay out in linear time.

## A height from bounds or from content is not a percentage basis

The aim of Exact's patches 43 and 44 (height bounds do not give a definite
height), written for this copy from Chrome 152 rows. The rows from Exact's
own tests for those two patches that do not need `aspect-ratio` already
matched here; the percentage cases below did not. The non-ratio half of
their patch 49 is already here (`item_known_dimension_definiteness`).

- `compute_flexbox_layout` (`src/compute/flexbox.rs`): a height the
  container has only because `max-height` is not above `min-height`, or one
  its parent measured from its content and passed as not definite, is a used
  height. `AlgoConstants::height_is_percentage_basis` is false for it, and
  `generate_anonymous_flex_items` and `determine_flex_base_size` then leave
  percentage heights, minimums, maximums and (in a column) flex bases of the
  items unresolved, so they behave as automatic. A stretched item's height
  is still definite for its own children. `min-height: 100px;
  max-height: 100px` row with a `height: 50%` item around 30 points of
  content: Chrome 30, stock 50. An absolutely positioned column still
  breaks its lines at its measured height.
- `src/compute/oof.rs`: an absolutely positioned box's height is passed as
  definite only when it was known before the box was measured (its own
  height, both insets, a ratio or a keyword). Stock passed a measured
  height as definite, so `position: absolute; max-height: 100px` around a
  `height: 50%` child gave the child half the content height in block and
  flex boxes alike.
- `item_known_dimension_definiteness`: in a column whose height is not a
  percentage basis, an item's flexed height is not definite for its own
  children either.
- `determine_container_cross_size`: a wrapping column's automatic width in
  definite space is fit-content, `min(lines, max(widest line, available))`.
  Stock gave the sum of the lines, wider than the space when one line fit.
- `collect_flex_lines`: a column bounded by `max-height` breaks its lines
  at that bound also when its known height is not definite, as it did when
  it was measured.

Guard test `css_flex_taffy_fork_height_bounds_do_not_size_an_intrinsic_width`
in the runtime's `layout_css_mode_tests.rs`: 118 Chrome rows (10 from
Exact's fixtures, Chrome 151; 108 measured in Chrome 152), 31 of the
first 99 differed before.

## A fit-content row's width is definite

The aim of Exact's patches 25 (its fit-content half) and 28: a column's
item that is not stretched is fit-content wide and as tall as its content
at that width. Their `common::fit_content_width` helper is not ported: with
the fit-content arm of `determine_container_main_size` (above) 180 of 192
Chrome 152 rows already matched. The 12 that did not had one cause, ours:

- `compute_preliminary` (`src/compute/flexbox.rs`): a row whose automatic
  width was resolved in definite space has a definite main size from then
  on (`AlgoConstants::has_definite_main_size`), so the widths its items flex
  to are definite. Stock kept it indefinite, and a wrapping row among the
  items, given a narrower width than its content, stayed on one line. A
  start-aligned row in a 200-point column around a wrapping row of two
  120-point boxes: Chrome 200 by 20, before 200 by 10.

Guard test `css_flex_taffy_fork_column_items_are_fit_content_wide` in the
runtime's `layout_css_mode_tests.rs`: 199 Chrome 152 rows.

## Sizes go through `aspect-ratio` in one place

Exact's patch 12. Stock applied the ratio to the size, the minimum and the
maximum each on its own (`Size::maybe_apply_aspect_ratio`), before
`box-sizing`. That transferred a limit into an axis the box sizes itself
(a 200-point width with `max-height: 60px` became 120 wide), fixed a
derived height the content should be able to pass, and ignored padding in
a border-box ratio.

- `src/compute/ratio.rs` (new): `Ratio` holds the ratio and the inset
  between the border box and the box the ratio relates (`box-sizing`).
  `Ratio::resolve` takes the given border-box size, minimum and maximum:
  one dimension given is clamped by its own limits and gives the other,
  which is clamped on its own; two given ignore the ratio; a limit
  transfers only into a dimension that is not given; a derived height of a
  box that is not replaced and not a scroll container, with
  `min-height: auto`, is a minimum the content can pass (CSS Sizing 4
  §5.1). `sizes_through_ratio`, `container_sizes_through_ratio`,
  `transfer_into_unsized`, `resolve_through` and `percentage_height` are
  the forms the algorithms call.
- `src/compute/block.rs`: the container's own sizes, the incoming known
  dimensions and each block item's sizes go through it; the ratio height
  from a known width is the percentage basis.
- `src/compute/leaf.rs`: a leaf's sizes go through it; with neither
  dimension given the content width gives the height (a floor or a size as
  above). A replaced leaf keeps the stock floor until replaced sizing is
  ported.
- `src/compute/mod.rs`: the root's sizes.
- `src/compute/flexbox.rs`: the container's sizes; `compute_constants`
  transfers the incoming dimensions and reads the main size from the outer
  size (a ratio height in the inner size is a percentage basis, not a used
  height); `FlexItem::ratio` replaces the bare number; an item's limits
  transfer only into axes it does not size (`transfer_into_unsized`); a
  column item's width is left to follow its flexed height; a stretched
  cross size that is not definite is not transferred through the ratio
  when the item is measured.
- `src/compute/oof.rs`: an absolutely positioned box's sizes go through
  it; a height the ratio gives is not stretched between insets; with
  neither dimension known the shrink-to-fit width gives the height.

Rules Chrome follows that Exact's copy does not, found in review and
guarded by rows in `TAFFY_FORK_ASPECT_RATIO_ROWS`:

- A transferred minimum never passes the maximum of the axis it lands in
  (`Ratio::resolve`).
- `height` or `min-height` as a percentage with nothing to resolve against
  is not `auto`: the derived height is then a size, not a floor
  (`floors_height`). A content-size probe leaves the box's own `height`
  out, so it floors whatever that height is (`floors_height_in`).
- Percentage heights of a ratio box's children resolve against the ratio
  height within `min-height` and `max-height`, also when content made the
  box taller (`percentage_height`; `AlgoConstants::ratio_percentage_height`
  in flex; an absolutely positioned box passes its grown height as not
  definite). In a min-content height query (a column flex item's automatic
  minimum) they stay automatic.
- A flex container's ratio height is also where a wrapping column breaks
  its lines and the cross space a row sizes its items in; a ratio width
  from a set height is the column's cross size.
- An absolutely positioned box stretched between vertical insets: the
  width the ratio gives is clamped by `min-width` and `max-width` and gives
  the height back, unless `align-self: stretch` is set, which keeps the
  stretched height.

- A block container that finds its width from its content generates its
  items again against that width before it measures its height
  (`compute_inner`), so an item's size and its percentage padding are of
  one resolution: a content-box ratio item with `padding-left: 10%` in a
  shrink-to-fit parent was measured 20 points short.

### A ratio box with no width is at least as wide as its content

Exact's patches 50 and 64, with Chrome 152 rows in
`TAFFY_FORK_RATIO_MINIMUM_ROWS`.

- `ratio::minimum_ratio_width`: a non-replaced ratio box with a height,
  `width: auto`, `min-width: auto` and no scrolling overflow is at least
  the larger of its min-content width and the height's transfer, capped by
  `max-width` but never under its padding and border (`height:100px;
  aspect-ratio:2` with a 300 wide child is 300 wide, not 200). Called for a
  block item, also one whose height is `stretch` (`block.rs`, in the final
  layout and in the container's content width), a row flex item (`flexbox.rs`), and an absolutely
  positioned box (`oof.rs`).
- A row item's height from its ratio follows the width it is flexed to
  (`FlexItem::row_height_from_ratio`), unless it is stretched in a single
  line of definite height; the base size and minimum probes still see the
  height for its authored width.
- A `max-height` under the padding and border transfers as that much
  (`Ratio::resolve`, `transfer_into_unsized`); a minimum does not.
- A cross size the flex container's ratio fixes (`min-height` set, so not a
  floor) sizes a single line and stretches lines as a passed-in one does.
- A block whose height comes only from `max-height` not being above
  `min-height` is not a percentage basis for its children (as the flex
  container already was), and a child's `stretch` height is known while the
  block's content width is found (`block.rs`).

Left out: column flex items with a ratio keep their earlier sizing, and a
shrink-to-fit ratio box has no least width from its padding (UNIV-6229).
The minimum reads its box's min-content width, so where that is wrong for
a column flex container with ratio items inside, the minimum is too.
Two layouts are worse than before this change (UNIV-6230): a row item
with `width: min-content`, a ratio and `min-height` equal to `max-height`
under its padding is too wide, and a `height: stretch` ratio box whose
parent's height comes from content gets the content minimum.
Known differences left (UNIV-6228): an absolutely positioned box with
width, height and ratio all set keeps a content minimum in Chrome; a row
item's flex base size from a transferred `min-height`.

### Ratio sizes in grid

Exact's patches 12 and 56 at the grid sites, and 58. Grid kept the stock
`maybe_apply_aspect_ratio` after the block and flex sites moved to
`compute::ratio`, so a grid item with a ratio had a fixed ratio height its
content could not pass, limits transferred wrongly, and a border-box ratio
ignored its padding.

- `grid/mod.rs`: the container's own size, minimum and maximum go through
  `container_sizes_through_ratio`, as a block's and a flex container's do.
- `grid/types/grid_item.rs`: `known_dimensions` and `minimum_contribution`
  resolve through `Ratio` (`aspect_ratio_content_box` and
  `ratio_floors_unsized_height` are kept on the item). A height the ratio
  derives from the column width is a floor of the row, not a known height.
  A width the ratio transfers is not a preferred width for the column's
  minimum. The inline contributions take `minimum_ratio_width`. A ratio
  item's row contributions ask for its height as indefinite, not as
  min-content, so percentages in it resolve against the ratio height as in
  its final layout.
- `grid/alignment.rs`: the final size resolves through `Ratio` after each
  step that can give a width or a height; the padding and border floor is
  applied after the ratio, not before. An explicit `justify-self: stretch`
  gives the width on its own, with no ratio minimum; otherwise
  `minimum_ratio_width` is a floor of the width.

- A ratio grid container's ratio height is the space its rows are sized in
  (flexible rows share it), while content can still make it taller; not in
  a min-content height query, which is a column flex item's minimum.
- A `stretch` keyword size is given before limits transfer, so a
  `min-height` does not widen `width: stretch`. A `min-height` the ratio
  transfers is the item's minimum width for its column, as before the port.
- `Ratio::resolve` (shared with block and flex): a height under the padding
  and border is raised to them before it gives the width.
- An explicit `align-self: stretch` gives the height on its own, and the
  width then comes from it (Chrome: `aspect-ratio: 2` stretched in a 100
  point row is 200 by 100).
- A size the ratio derives is not a preferred size for the track minimum
  in either axis, so `min-height: 0` and a scroll container keep their zero
  minimum. Rows asked for under a min-content height grow to their content
  as under max-content (a grid has one content height), which a grid in a
  column flex container needs once an item's minimum can be zero.

Left out (UNIV-6231): a ratio item whose width comes from its content
(`start` or `center` alignment, or a keyword width) does not get its
height from that width; an empty padded border-box ratio item has no least
width from its padding; a measured width beside a set height (wrong in
block too); a few stretch cases. The ratio minimum reads its box's
min-content width, and a grid's min-content width counts an item with
`min-width: 0` or hidden overflow at its content width (Chrome: zero), so a
ratio grid with a height holding such an item is too wide, in a grid parent
now as in a block parent before. Three random layouts that
matched before differ now, all where Chrome sizes a column once and does
not follow the row afterwards: a ratio grid container holding a
`height: stretch` ratio item, an explicitly stretched item with both
`max-width` and `max-height` and wide content, and a `min-height: 0`
ratio item with tall content in flexible rows of a `min-height` grid.
Two more from review, both from a derived height no longer being a row
minimum: a hidden-overflow ratio item spanning two flexible rows makes them
too tall, and a centered `min-height: 0` ratio item with an auto top
margin that overflows its row is centered, not placed at the top.

Chrome 152, a 400-point grid, one `aspect-ratio: 2` item:

| Case | Chrome | Before |
|---|---|---|
| `width: 100px`, a 30 by 150 child | 100 by 150 | 100 by 50 |
| `padding: 10px` | 400 by 210 | 400 by 200 |
| `width: 100px; max-height: 30px` | 100 by 30 | 60 by 30 |
| `height: 100px`, a 300 wide child | 300 by 100 | 200 by 100 |

A later change (UNIV-6231, UNIV-6234) is about a ratio item whose width is
not stretched: a content keyword width (`max-content`, `min-content`,
`fit-content`), or an automatic width with `justify-self` other than
stretch or with automatic side margins. With `normal` block alignment
Chrome gives such an item the width its area's height gives through the
ratio. Stock sized it as for `start` in both axes, so an empty one was 0
by 0.

- `grid/alignment.rs`, `ratio_stretched_width`: the area's height, within
  the item's own `min-height` and `max-height` and not below its padding
  and border, through the ratio. It is the item's preferred width only.
  The height then follows the width within the limits as for any ratio
  box, and content can make the item taller than its area.
- `grid/types/grid_item.rs`, `block_contribution_known_dimensions`: such
  an item gives its rows the height its own content width gives through
  the ratio, in its min-content and max-content contributions and so in
  its automatic minimum. Stock gave the content's height alone, so a
  `max-content` row around `aspect-ratio: 2; width: max-content` and a
  300-wide child was 10 tall where Chrome has 150.
- With the rows sized that way there is no separate rule for content: the
  item is as wide as its area's height gives. A row that takes the item's
  contribution is tall enough for the content width; a row that does not
  (a set length, `minmax(0, 1fr)`, `min-height: 0` under an `auto` row
  that a set grid height fills, a span across flexible rows) leaves the
  item narrower than its content, as in Chrome. An earlier version of
  this change kept the row sizes and floored the width by the content
  instead; four review rounds each found a row form that floor got
  wrong.

| Case (grid 400 wide) | Chrome | Before |
|---|---|---|
| `aspect-ratio: 2; width: max-content`, grid 300 tall | 600 by 300 | 0 by 0 |
| `aspect-ratio: 0.5; max-width: 120px; justify-self: start`, grid 300 tall | 120 by 240 | 0 by 0 |
| `aspect-ratio: 4; justify-self: start`, a 60 by 60 child | 240 by 60 | 60 by 60 |
| `aspect-ratio: 2; width: max-content`, a 40px row, an 80 by 120 child | 80 by 120 | 80 by 40 |

Of 29,172 Chrome 152 layouts (the picture set of "Replaced boxes" below),
1,488 differed before this change and 1,112 differ now: 376 now match and
none match no longer.

Guard test `css_aspect_ratio_grid_taffy_fork_matches_chrome`: 895 Chrome
152 rows; 137 of the first 382 differed before, and of the last 452, 119
differed before the later change, 15 are layouts earlier versions of it
broke, and 318 are review probes (each kind of row with and without a
grid height, spans, each width form, each minimum; 222 of the last 248
differed before). Two random comparisons, 4,890 grid layouts: 1,643 that differed
before now match, 5 that matched before differ (UNIV-6231).


Chrome 152, a 400-point parent, `aspect-ratio: 2`:

| Case | Chrome | Before |
|---|---|---|
| block, `width: 200px; height: 50px` | 200 by 50 | 200 by 100 |
| `width: 200px; max-height: 60px` | 200 by 60 | 120 by 60 |
| `height: 100px; max-width: 150px` | 150 by 100 | 150 by 75 |
| `width: 200px`, a 150-point child | 200 by 150 | 200 by 100 |
| flex row, `flex-grow: 1`, no sizes | 400 by 200 | 400 by 0 |
| absolute, no sizes, a 60 by 10 child | 60 by 30 | 60 by 10 |

Guard test `css_aspect_ratio_taffy_fork_matches_chrome` in the runtime's
`layout_css_mode_tests.rs`: 175 Chrome 152 rows (block children, flex
items in rows and columns, containers with children, absolute boxes); 60
of them differed before.

## Replaced boxes in shrink-to-fit parents

Exact's patch 36. Exact's patches 5 and 37 to 39 size a replaced leaf by
the CSS 2.1 section 10.4 table inside Taffy's leaf code; they are not
ported, because the runtime sizes a picture in its own resolver
(`css_layout/replaced.rs`), which already follows that table: 6,829 of
7,860 Chrome 152 picture layouts matched before this port.

- `block.rs`, `BlockItem::compressed_min_content_width` and
  `determine_content_based_container_width`: a compressible replaced child
  whose `width` or `max-width` is a percentage gives its authored
  `min-width` (percentages against zero, as a border box) as its
  min-content contribution, not its natural width and not a minimum
  transferred from its height
  (<https://drafts.csswg.org/css-sizing-3/#replaced-percentage-min-contribution>).
  In a definite space the same child is no wider than the space unless
  its compressed minimum is, which is what shrink-to-fit gives a parent
  whose only wide content is that picture. Exact's patch covers the
  min-content query only.
- `grid/mod.rs`, the column rerun check: an item whose max-content
  contribution was used and has changed after the rows were sized reruns
  column sizing, as a changed min-content contribution does. A block
  holding a `width: 100%; height: 50%` picture keeps a zero min-content
  contribution, while its max-content one follows the height the rows
  resolve. Two random sets of 4,890 grid layouts without pictures are
  unchanged by this.
- `grid/types/grid_item.rs`, `minimum_contribution`: the preferred and
  maximum sizes that cap a replaced item's content-based minimum are
  border-box sizes (stock Taffy compared a content-box `max-width` with a
  border-box contribution), and a minimum the ratio transfers does not
  replace a replaced item's content-based minimum.

- `flexbox.rs`, `determine_flex_base_size` and the second pass in
  `compute_preliminary` (ours, not from Exact): a stretched replaced item
  takes the cross space offered as its size, and its other dimension
  through its natural ratio, only when that stretch is real. In a row that
  is a definite container height on a single line (CSS Flexbox 1 section
  9.2 step 3B). Stock Taffy used the offered space, clamped by the item's
  own limits, whenever the item was stretched: a 40 by 40 picture with
  `padding: 10px; max-height: 200px` in a flex row without a height was
  220 by 220 (Chrome: 60 by 60). A column's width is its inline size,
  which a browser knows before it lays out the items, so there a width
  passed in is real on a single line, and a width that will come from the
  content is found first: the column is laid out a second time at that
  width, the way it already is for items with percentage widths, and a
  request for its height alone waits for that pass. In the first pass a
  replaced item gives the width of its own height (not of the height
  flexing gave it), and its percentage limits do not resolve against a
  height the column has from its content. A `stretch` keyword on the
  cross size is real whenever the container's cross size is definite.
  Kept as before: a replaced item whose `width` or `max-width` is a
  percentage, in a column that shrinks to fit under a min-content width
  or in a space narrower than the item (its contribution there is its
  authored minimum, as in a block parent); and a container with an
  `aspect-ratio` of its own.

Of 19,688 Chrome 152 picture layouts (7,743 saved from the port, 11,663
new random flex layouts in three sets, and the review cases), 2,267
differed before this change and 1,014 differ now: 1,263 now match and 10
match no longer. Each of the ten matched before only because the offered
space happened to be the size Chrome treats as definite (UNIV-6234): a
flex container with a keyword width (`fit-content`, `max-content`) that
is a grid item, where grid measures the width before the item is
stretched to its area's height (7); a row inside a column sized by the
column's own `aspect-ratio` (2); and a percentage `max-height` on a
picture in a content-sized column inside a column with a set height (1).

A later change takes up the first group (UNIV-6234):

- `grid/alignment.rs`: a grid item whose width is a keyword that is
  measured (`fit-content`, `max-content`, `min-content`) and that will be
  stretched to its area's height is measured at that height, as the track
  contributions already are. A flex row holding a stretched picture is as
  wide as the picture is at the area's height (Chrome).
- `flexbox.rs`, `FlexItem::flexed_height_awaits_width`: a column whose
  width comes from its content is as wide as its items are at their own
  heights, not at the heights flexing gave them (Chrome): a
  `height: 80px; aspect-ratio: 2` item shrunk to 40px still makes the
  column 160px wide. The item is measured at its own height while the
  column finds its width, and the existing second pass then gives it the
  width of its flexed height. A height that is a percentage or a keyword,
  and an item whose width is a percentage of the column's, keep the
  flexed height as before. Without this, measuring a grid item at its
  stretched height narrowed or widened columns of ordinary boxes.

Of 29,157 Chrome 152 layouts (the 19,688 above, 4,890 grid layouts
without pictures, and 4,579 new random layouts of flex and grid boxes
inside grid items and set-height parents), 2,623 differed before this
change and 2,086 differ now: 542 now match and 5 match no longer. Six of
the seven grid layouts above match. The seventh and the five lost came
from one cause, which the next change takes up.

A third change is about heights that are known but not set (UNIV-6234).
Chrome measures a box's width before its parent has stretched it, and
keeps that width unless something inside depends on the height by a
percentage. We pass the stretched height into the measurement, so we say
which kind of height it is:

- `LayoutInput::known_height_is_stretch_only` (new, part of the measure
  cache key): the known height is one the node is stretched to by a
  parent that has not fixed it by a set size. Grid sets it when it
  measures an item's width and a row the item spans has no set length
  for its minimum and maximum (`GridItem::rows_are_set`); a column sets
  it when it measures the width of an item with an automatic height at
  the item's flexed height.
- `flexbox.rs`: under that flag a picture's `height: stretch` in a row
  does not resolve (`stretch_height_is_withheld`: the picture is
  measured as if the row had no height), and a column does not resolve
  `height: stretch` items while it finds its width. Items still stretch
  to the height, and percentage heights still resolve. When the measured
  width of an item comes from the height, the flag is dropped: Chrome
  measures again in that case, and the keyword resolves. That is an item
  whose height follows the container (a percentage height, minimum or
  maximum, or an automatic height stretched across a row) and whose
  width follows its height (a picture, or a ratio item with an automatic
  width). A ratio item's `height: stretch` counts; a picture's does not.
  A height the node's own style sets as a length is not stretch-only; a
  percentage height, a `min-height` or a `max-height` leaves it so.
- `flexbox.rs`: where the column's height is set (a set grid row, the
  column's own `height`), a `height: stretch` item is measured at that
  height while the column finds its width, not at its flexed height.
- `flexbox.rs`, `probe_definiteness`: the stand-in height a wrapping row
  offers an item before its lines are sized is passed as known but not
  definite, so nothing inside the item resolves against it.

Of 29,172 Chrome 152 layouts (the 29,157 above and 15 probes of set and
unset rows), 2,090 differed before this change and 1,943 differ now: 148
now match and 1 matches no longer (a picture with a percentage
`max-height` in a row that is an item of a wrapping row with a set
height: Chrome resolves the percentage against the natural line). All
seven grid layouts and the five lost above match.

Left out: an automatic-width grid item with `justify-self: start` holding
a picture with `height: stretch` is still measured at the stretched
height.

A fourth change is about percentage limits against a height that comes
from content (UNIV-6234). A flex container with no set height took its
height from its items and then resolved an item's percentage `max-height`
or `min-height` against that height, so a picture with `max-height: 50%`
in a plain column came out half as tall as in Chrome. A percentage against
a height that depends on content is automatic (CSS 2.1 10.7).

- `flexbox.rs`, `laid_out_percent_resolution_size`: the size an item's own
  percentages resolve against once the container is sized. Its height is
  kept only when the container's height was definite before its items were
  measured. Used for the final layout of each item, for the cross size
  measure, and for the maximum the stretch step clamps to.
- `flexbox.rs`, `row_height_is_item_percentage_basis`: a row's height that
  is known but not definite is not passed as the parent height while an
  item's flex base size and content size are measured.

Of the 29,172 Chrome 152 layouts above, 1,943 differed before this change
and 1,722 differ now: 220 now match and 2 match no longer (a column that
is a grid item in an `auto` column, stretched to its row, holding a
picture with a percentage `max-height`: Chrome measures the column's
width against the stretched height, and before this change the percentage
resolved by accident).

A fifth change is about pictures with a percentage width inside a flex
container sized by its content (UNIV-6234). A picture whose `width` or
`max-width` is a percentage adds nothing to its container's min-content
width beyond its own minimum (CSS Sizing 3 5.2.2, compressible replaced
elements). Stock measured it at its natural width, so a column inside a
100 wide row stayed 120 wide around a 120 wide picture with
`width: 100%`, where Chrome gives 100.

- `flexbox.rs`, `compressed_item_parent_size`: while a flex container with
  no known width is measured under a min-content width, such an item is
  given a parent width of zero. Used for the flex base size (not for a row
  item that cannot shrink: it contributes its base size), the content main
  size, and a column's cross size measure.
- The runtime's picture resolver (`css_layout/replaced.rs`) applies a
  percentage width or max-width of a zero parent width also under
  `SizingMode::ContentSize`, which otherwise ignores the authored width.

Of the 29,172 Chrome 152 layouts above, 1,722 differed before this change
and 1,488 differ now: 234 now match and none match no longer.

Left out (UNIV-6234): the same pictures where the container is sized by
its own `aspect-ratio` or the picture's width follows a stretched height.

A sixth change is about a `stretch` keyword height on a row item whose
alignment is not stretch (UNIV-6234). Stock stretched an item's height
before measuring its width only when its alignment was `stretch`, so
under `align-items: center` or `flex-start` an `aspect-ratio: 2; height:
stretch` item in a 100-tall row had the right height and a width of 0
where Chrome has 200, and a 60 by 120 picture stayed 60 wide where Chrome
has 50.

- `flexbox.rs`, `determine_flex_base_size` and
  `measure_item_content_main_size`, `keyword_stretches`: the keyword
  stretches the item whatever its alignment is, in its flex base size and
  in the row's own content width.
- A picture's does so only in its flex base size and only once the row
  has its width. Chrome measures a row that is an item of a column with
  the picture at its natural width, and a row measured anywhere else with
  the picture at the width its height gives. This copy cannot tell the
  two rows apart, so a measured row keeps the picture's natural width in
  both, as before.

Of 29,742 Chrome 152 layouts, 1,246 differed before this change and 1,115
differ now: 131 now match and none match no longer.

Left out (UNIV-6234): a row whose width is measured around a picture
with a `stretch` keyword height, outside a column (the row keeps the
picture's natural width).

A seventh change is the same keyword in columns and block parents
(UNIV-6234).

- `flexbox.rs`, `determine_flex_base_size`, `stretch_main_size`: a column
  item's `height: stretch` is a specified size, so it caps the item's
  automatic minimum as a length does. Stock capped it only by a length: a
  60 by 120 picture with `height: stretch` in a 300 by 100 column had a
  base height of 100 and a minimum of 600 (its stretched width through
  its shape), and came out 600 tall.
- `block.rs`, `perform_final_layout_on_in_flow_children`: a picture keeps
  its `stretch` keyword height (stock dropped it with the rest of the
  known size, since a picture finds its own width), so a 60 by 120
  picture in a 100-tall block is 50 by 100. Not against a height the
  block is only stretched to in a row (`picture_stretch_height_resolves`).
- The same function, `ratio_width`: a ratio box with a `stretch` height
  and an automatic width takes its width from that height (`aspect-ratio:
  2` in a 300 by 100 block is 200 by 100) unless `justify-self: stretch`
  asks for the full width. Stock stretched the width.

Of 29,914 Chrome 152 layouts, 1,198 differed before this change and 1,018
differ now: 184 now match and 4 that matched before differ. The 4 are a
picture with `height: stretch` in a block whose height comes only from a
grid row its content sizes: Chrome leaves the picture at its natural
size there, and the grid does not yet tell the block where its height
came from (telling it changed 11 flex layouts inside grids for the
worse).

Left out (UNIV-6234): those 4; `stretch` keyword heights on grid items.

Left out (UNIV-6234): the same percentage limits on pictures inside grid
and block parents, and inside containers sized by their own
`aspect-ratio`; pictures with percentage
sizes inside nested flex or grid boxes that shrink to fit; a picture with
`justify-self: stretch` in a block parent; opposing minimums and maximums
with an authored `aspect-ratio` on a picture in flex; pictures in
wrapping flex containers.

Guard test `css_replaced_taffy_fork_matches_chrome`: 1,842 Chrome 152 rows
(285 from the port, 163 of which differed before it; 235 for the
stretched picture change, all of which differed before it or were lost
and regained in review; 195 for the grid item change, all of which
differed before it or are review cases; 177 for heights that are known
but not set, 138 of which differed before it, the rest probes and
review cases; 100 for percentage limits against a content height, all of
which differed before it; 128 for percentage widths in a box sized by its
content, 104 of which differed before it, the rest layouts an earlier
version of the change broke; 252 for the `stretch` keyword height in a
row, 131 of which differed before it, the rest probes; 270 for the
keyword in columns and block parents, 184 of which differed before it,
the rest probes; 35 for a flex row sized by its own `aspect-ratio` 14 for a
column and 11 for ratio items wider than a capped height gives, all of
which differed before).

### A flex row sized by its own ratio

Exact's patch 65 and the row half of its patch 61, in `flexbox.rs`.

- `determine_hypothetical_cross_size`: a single-line row whose height its
  own `aspect-ratio` gives (no height passed in) stretches an item with an
  automatic height to that height while the item is measured, within the
  item's own height limits. What overflows the item no longer makes the
  row taller than its ratio (`display:flex; aspect-ratio:2; width:100px`
  holding a 60x120 picture with `flex-grow:1` is 100x50, not 100x200).
  Wrapping rows, items that are not stretched, items with automatic cross
  margins and items with a height keep their content measurement.
- `compute_preliminary`: a row with a ratio whose width came from its
  content sizes its items once more at that width, so the ratio height is
  there for the items to stretch to and resolve percentages against (an
  absolutely positioned `display:flex; aspect-ratio:2` holding the same
  picture is 60x30, not 60x120).

Of 29,914 Chrome 152 layouts, 35 that differed now match and none that
matched differ.

- `compute_preliminary`, columns: a column with a ratio and neither size
  known sizes its items once more at the width its content gave it (the
  column half of Exact's patch 61), also when only its height was asked
  for. Its height is then at least the ratio's height for that width (a
  `display:flex; flex-direction:column; aspect-ratio:1` holding a 40x40
  picture with a 10px left margin is 50x50, not 50x40). Of the 29,914
  layouts, 14 more match and none that matched differ.

### A ratio flex item wider than its capped height gives

Exact's patch 57 at the row item's automatic minimum, and the minimum of
its patch 54 for column items, in `flexbox.rs` and `ratio.rs`.

- `determine_flex_base_size`: a row item that is not replaced and has a
  definite height keeps a content minimum wider than its `max-height`
  gives through the ratio; only its own `max-width` caps it (in a 400 by
  200 row, `display:grid; aspect-ratio:1; max-height:80px` holding a 300
  wide child is 300 by 80, not 80 by 80). Replaced items, items without a
  definite height and column items keep the transferred cap.
- `determine_hypothetical_cross_size`, `ratio::minimum_ratio_width_at`: a
  column item with a ratio, a height of its own and no width, that is not
  stretched across the column, is at least
  as wide as its content, measured at the height flexing gave it (the same
  grid box with `height:300px` in a column is 300 by 80). An item without
  a height of its own keeps the width its capped height gives (Chrome),
  and a stretched item takes the line's width without widening the line.
  The column sizes its line from the widened item, once its own width is
  known: a column still finding its content width measures the item at its
  own height.

Of the 29,914 layouts, 11 more match and none that matched differ.

Left out (UNIV-6229, UNIV-6234): the rest of Exact's patch 54 (a column
item's width following its flexed height where no content minimum is
involved).

### A column item's content minimum under a `max-width` and a ratio

The flex half of Exact's patch 59, in `determine_flex_base_size`. A column
item's automatic minimum height is its content height capped by its
`max-width` through the ratio. The cap applies when the item also has a
height or a `max-height` of its own (the authored `max-height` still caps
the result), and a larger `min-width` wins over the `max-width` before the
transfer. In a 200 by 50 column, `width:80px; aspect-ratio:1;
min-width:100px; max-width:60px` holding a 120 tall child is 100 by 100,
not 100 by 60; with `width:80px; height:100px; max-width:70px` it is 70 by
70, not 70 by 100. A `max-width` under the item's horizontal padding and
border counts as that much. Replaced items keep the transferred cap.

Exact's 91 fixtures for the patch were re-measured in Chrome 152 and agree
with its Chrome 151 frames. 76 already matched (the block, absolute and
grid half was here already); the 15 that differed are guard rows, with one
row for a column that finds its own width before its ratio item flexes
and four for a `max-width` under the padding.
The 29,914 layouts are unchanged.

### A percentage height inside a ratio row item that grew with its content

Exact's patch 49, in `determine_hypothetical_cross_size` and
`calculate_flex_item`. Stretching makes a row item's height a percentage
basis when it changes that height. A ratio item with an automatic height
whose content already made it as tall as its line is not changed by the
stretch, and percentages inside it keep the ratio's height as their basis.
In a 100 wide row, `width:100px; aspect-ratio:2` holding a `height:100%`
child above an 80 tall one is 130 tall and the first child is 50 tall, not
130.

- The item must be taller than its ratio makes it (content grew it), and
  its height before and after the stretch must be the same layout unit.
- A single-line row with a height of its own always stretches its items:
  `height:130px` on that row makes the first child 130 tall.
- Sizes are compared in `layout_unit`, 1/128 of a CSS pixel: Blink's 1/64
  of a device pixel at the device scale of 2 the reference rows were
  measured at.

Of 648 of Exact's fixtures that the test helper reads, re-measured in
Chrome 152, 42 more match within rounding and none that matched differ; the
29,914 layouts are unchanged. 34 whole-pixel versions are guard rows.

Left out: sizes within one layout unit of each other at other device
scales, and the fixtures' wrapping-container group (34 layouts).

### A stretched item's height in a wrapping column

Ours, in `determine_flex_base_size`. A wrapping column's lines have no
width until its items are placed (CSS Flexbox 9.2: a stretched cross size
is definite only in a single-line container). Stock measured a stretched
item's height at the column's full width. Chrome measures it at the item's
fit-content width, within its `min-width` and `max-width`, and stretches it
afterwards without changing that height.

A column holding a 120 by 60 picture, as an item of a wrapping column 800
wide, is 60 tall; the picture in it is stretched to 800 by 400 and
overflows. Stock made the item 400 tall.

A `stretch` keyword width still takes the column's width, and single-line
columns and rows are unchanged.

Of the 29,914 layouts, 31 more match and none that matched differ. All 31
are guard rows.

### Rows keep the height a ratio item first gave them

Ours, in `grid/mod.rs`, the rerun after column sizing. A ratio item with
neither size of its own gives its row the height of its first column
width. Its width then follows that row height into the columns, which are
sized again, and the item ends wider and taller. Chrome does not size the
rows a second time for it: the row keeps the first height and the item
overflows it.

In a 400 wide grid with two automatic columns, one `aspect-ratio: 1` item
is 300 by 300 and the grid 200 tall. Stock made the grid 300 tall.

Held to the shape measured: a grid with no height and no ratio of its own,
none of whose items has a percentage height, and an item that crosses no
flexible row. Outside it the rows are sized again as before (grids with a
height, a ratio, flexible rows or percentage-height items were measured
and match Chrome that way).

Of the 29,914 layouts, 24 more match and none that matched differ. All 24
are guard rows.

### A row measured around a picture with a `stretch` height

Ours. `LayoutInput::pictures_follow_stretch_height` is a new input a parent
sets when it asks a node for its width after giving it its height: a flex
row measuring an item's base size and automatic minimum
(`determine_flex_base_size`), and a grid measuring an item's width
(`measure_child_size_stretched`). A flex column does not set it.

A flex row that receives it lets a replaced item with a `stretch` keyword
height take the row's height while the row's width is measured, in
`determine_flex_base_size` and in the row's content-width sum. The row is
then as wide as the stretched picture.

In a 300 by 100 row, an inner row holding a 40 by 40 picture with
`height: stretch` is 100 wide (stock: 40, with the picture overflowing at
100). The same inner row with `height: 100px` as an item of a column stays
40 wide, as in Chrome.

The input is part of the measure cache key.

Of the 29,914 layouts, 31 more match and none that matched differ. All 31
are guard rows.

## A column that shrinks to fit stops at the space for a percentage-width picture

A replaced item whose width or max-width is a percentage adds only its own
minimum to its container's min-content width (CSS Sizing 3, compressible
replaced elements). A column whose width comes from its content and that is
offered a definite space is therefore no wider than that space on the
picture's account, and under a min-content request the picture adds only
its minimum. `determine_hypothetical_cross_size` caps the item's cross
contribution accordingly; stock kept the column as wide as the picture.

A 120 by 60 picture with `width: 50%` in an absolutely positioned column
(`align-items: flex-start`) inside a 100 wide box: the column is 100 wide
and the picture 50 by 25 (stock: 120, and 60 by 30).

A height-only request to such a column no longer returns before the width
is found (`awaits_width` in `compute_preliminary` counts an item whose
cross size is a cyclic percentage), so a parent column or grid sees the
height the items have at the final width.

Of the 29,914 layouts, 29 more match and none that matched differ. Those
29 and 84 further Chrome 152 layouts are guard rows.

## A ratio grid item's `min-height` does not hide its content width

`GridItem::minimum_contribution` took a minimum width the ratio transfers
from `min-height` as the item's whole minimum in the inline axis. The
column then never saw the width the item has at its row's height, so
`aspect-ratio: 2; min-height: 100px` in a 400 by 300 grid stayed 400 by 200
where Chrome makes it 600 by 300 (as both do without the `min-height`).

The transferred minimum is now a floor under the content-based minimum.
It still stands alone for an item under a flexible row of a grid with no
height of its own (`GridItem::flexible_row_awaits_height`): that row has
no height the width could follow while the columns are sized (Chrome:
`aspect-ratio: 4; min-height: 80px` under `1fr` rows of a grid with only a
`min-height` is 320 by 80).

Of the 29,914 layouts, 14 more match and none that matched differ. Of 508
further Chrome 152 layouts measured for this change, 93 differed and 14
differ now; those 14 are grids sized by `min-height` alone with an
`auto 1fr` row pair or automatic columns under flexible rows.

## A grid row follows a ratio item's new width; the grid's height does not

The earlier rule froze a row at the height a ratio item first gave it once
the item's width had followed that height into the columns. Chrome freezes
only the grid's own height. The row is sized again when the item's minimum
height is automatic, because its ratio height at the new width is then its
minimum: in a 400 wide grid with two automatic columns, an
`aspect-ratio: 1; align-self: stretch` item is 300 by 300, a neighbor in the
row is 300 tall, and the grid is 200 tall (the frozen row made the item 200
by 200). With an authored `min-height`, even 0, the row keeps its first
height, as before.

`compute_grid_layout` now reruns row sizing for such an item without taking
the grid's height from the new rows.

Of the 29,914 layouts, 9 more match and none that matched differ. Of 1,458
further Chrome 152 layouts measured for this change, 142 differed and 112
differ now; all 112 have a flexible row in a grid with no height of its own.

## Flexible rows in a grid with no height of its own

Two changes in `compute_grid_layout`, both for a grid whose height is not
set.

The row rule above (a row follows a ratio item's new width, the grid keeps
its height) now also covers an item under a flexible row. Chrome treats a
`1fr` row there like an automatic one: with two automatic columns and
`grid-template-rows: 1fr`, an `aspect-ratio: 1` item is 300 by 300 and the
grid 200 tall, as without the row template.

A grid with a `min-height` sizes its flexible rows from their content
first (`flexible_rows_await_min_height`), and sizes them again in the
grid's final height after the column rerun. Items whose width follows
their row's height therefore take the content height into the columns, not
the height the minimum stretches the row to. With `min-height: 300px`
added to the grid above, the item is still 300 wide (stock: 350).

Of the 29,914 layouts, 3 more match and none that matched differ. Of the
2,050 Chrome 152 layouts measured for the ratio-in-grid changes, 126
differed and 6 differ now (`grid-template-rows: auto 1fr` in a grid sized
by `min-height`).

## A ratio grid item stretched in neither axis

A grid item with an `aspect-ratio`, an automatic height and a width that
is not stretched takes its width from its content, and its height then
follows that width through the ratio. Chrome: `aspect-ratio: 2;
align-self: start; justify-self: start` around a 300-wide, 10-tall child
is 300 by 150. Stock measured both axes from the content (300 by 10), so
the ratio and the limits it carries (`min-height: 80px` at ratio 2 is a
160 minimum width) never applied.

`align_and_position_item` measures the content width of such an item
before the final ratio pass, clamped by the limits the ratio transferred.
`GridItem::ratio_follows_content_width` gives its rows the same height
(`block_contribution_known_dimensions`), so an automatic row is as tall as
the item. The item is "stretched in neither axis" when its block alignment
is not `normal` or `stretch` (or a block margin is auto), and its width is
a content keyword or automatic with `justify-self` other than stretch or
with an auto inline margin. The `normal` block alignment case keeps the
existing rule (the width follows the area's height).

The baseline pass (`resolve_item_baselines`) measures such an item the same
way (`GridItem::baseline_known_dimensions`), so the height its ratio gives
is the height its baseline comes from. That pass runs before the columns
are sized: the width is measured in the item's area under fixed columns
and in the grid's own width otherwise, with a keyword width applied. Of
1,876 Chrome 152 layouts with two baseline-aligned items in a row, 1,130
differed and 378 differ now; the 378 are ratio items with a stretched
width, which the baseline pass still measures unstretched.

Of the 29,914 layouts, 21 more match and none that matched differ. Of
5,376 Chrome 152 layouts measured for this change (start, center, end and
baseline alignment, auto margins, keyword widths, fixed and automatic
tracks), 2,856 differed and all match now.

## A measured grid's width follows its rows

A grid that is only measured for its size (a flex item, a shrink-to-fit
box) returned its width from the first column pass, before the rows are
sized and the columns rerun. An item whose width follows its row's height
through a ratio therefore added nothing to the measured width, and then
overflowed the grid when it was laid out. Chrome: a `height: 100px` grid
in a flex row, around one `aspect-ratio: 4` item, is 400 wide (stock: 0
wide, with the item 400 wide inside it).

`compute_grid_layout` now skips both early returns of a size-only run when
the grid's width is not known, the grid has no ratio of its own and an
item has one (`columns_follow_rows`), so the size it reports is the one
after the column rerun.

Of the 29,914 layouts, 20 more match and none that matched differ. Of 360
Chrome 152 layouts measured for this change, 120 differed and 52 differ
now.

### The smallest width of a grid, and a grid with its own ratio

Chrome's min-content width of a grid takes a ratio item's minimum
contribution, not its min-content contribution: a `height: 100px;
width: min-content` grid around an `aspect-ratio: 4` item is 400 wide, and
0 wide once the item has `min-width: 0` or `overflow: hidden`. Under a
min-content constraint `track_sizing` therefore uses the minimum
contribution of an item with a ratio in both places the stock code took
the limited min-content contribution.

A grid with its own `aspect-ratio` and a set height has the width its
ratio gives, floored by that smallest width (Chrome: `height: 100px;
aspect-ratio: 2` around the same item is 400 wide in a flex row, and 200
wide with `min-width: 0` on the item). `columns_follow_rows` covers such a
grid only when it is measured under a min-content constraint and has a
single row: with two automatic rows Chrome keeps the ratio's width.

Of the 29,914 layouts, 30 more match and none that matched differ. Of the
360 layouts above, 52 differed and 24 differ now. Of 108 further Chrome
152 layouts (min-content, max-content and automatic widths, with and
without the grid's own ratio), 12 differed and all match now. Of 1,920
nested ratio grid layouts, 130 differed and 111 differ now.

## A wrapping column's lines are as wide as their pictures' own heights

A column with no width of its own is as wide as its items are at their own
heights, not at the heights flexing gives them (see "the second pass" in
`compute_preliminary`). That rule was limited to columns on one line.
Chrome applies it to each line of a wrapping column too: inside a 100 tall
flex row, `flex-direction: column; flex-wrap: wrap` around a 120x60 picture
with `flex-basis: 100px` is 120 wide while the picture itself is 200 wide,
and with a second line holding a 30 wide box the column is 150 wide.

`replaced_stretch_awaits_width` and `flexed_height_awaits_width` now cover
wrapping columns while the column's width is unknown. In the second pass
the width is known, a wrapping column's stretch is still not a definite
one, and the pictures take the width of their flexed heights. A
`height: stretch` picture whose height only follows from the column's
content height keeps the width of that height, as before.

Of the 29,914 layouts, 18 more match and none that matched differ. Of 420
Chrome 152 layouts of a column in a flex row holding a picture that flexes
or stretches in height, 76 differed and 4 differ now (a tall picture with
`min-height: 0` and a flex basis, where the column's height should follow
the basis).

## A ratio grid item's column is at least as wide as its content

A ratio box with a height and no width is at least as wide as its content
(`ratio::minimum_ratio_width`). In a grid that only held for a height of
the item's own. Chrome applies it to a height the item gets by stretching
to its row as well, for the column's size: in a 40 tall row,
`aspect-ratio: 2` around a 120 wide box gives a 120 wide column, and an 80
wide one with `min-width: 0`. `GridItem::ratio_minimum` now passes the
stretched area height (`minimum_ratio_width_in`). The item's own final
width is unchanged: with `justify-self: start` it is still 80 wide in its
120 wide column, as in Chrome.

A `min-content`, `max-content` or `fit-content` width has the minimum too
in a block and in a grid (`minimum_ratio_width_with_keywords`): `width:
max-content; height: 40px; aspect-ratio: 2` around a 120 wide box is 120
wide, and 80 wide around a 30 wide one. As a flex row's item it is 80 wide
around both, so the flex callers keep the automatic-width rule.

Of the 29,914 layouts, 53 more match and none that matched differ. Of 693
Chrome 152 layouts of keyword-width and automatic-width ratio boxes in
grids, flex containers and blocks, 115 differed and 20 differ now (ratio
boxes with a content-sized width in a column flex container, whose height
should follow that width).

## A column's ratio item takes its height from its content width

A ratio box in a column flex container whose width comes from its content
(not stretched, or a `min-content`, `max-content` or `fit-content` width)
has the height its ratio gives that width. Chrome: in an `align-items:
flex-start` column, `aspect-ratio: 2; min-width: 0` around a 120 by 20 box
is 120 by 60. Around a 30 by 20 box it is 40 by 20: the ratio gives a
height of 15, the content height of 20 is the automatic minimum, and the
width follows that height.

The fork measured the flex base size from the content's height alone (20,
and a width of 40 through the ratio). `determine_flex_base_size` now
measures the item's content width first and transfers it through the
ratio, for a non-replaced item with no definite cross size and no flex
basis of its own.

Of the 29,914 layouts, 10 more match and none that matched differ. Of the
693 layouts of the section above, 20 differed and 2 differ now (a
`display: flex; width: fit-content` item around a narrow box).

## A `stretch` height is definite in a wrapping row with a height

A stretched item's cross size is definite only in a single-line container
with a definite cross size (CSS Flexbox 1 §9.8). A `stretch` keyword on the
cross size is not that alignment stretch: it resolves against the
container's definite cross size on any number of lines. Chrome: in a 100
tall `flex-wrap: wrap` row, `aspect-ratio: 1; height: stretch` is 100 wide.
The fork left the size indefinite in a wrapping row, so the item's flex
base size did not come from its ratio and it was 0 wide.

Of the 29,914 layouts, 39 more match and none that matched differ.

## Lay a node out again as its parent last asked, at another size

An element flying in place (the runtime's `docs/live-moves.md`, "Flying in
place") is laid out twice in a frame. First its parent lays it out as at
rest, so the parent and its other children see exactly what they would
without the flight. Then it is laid out again at the flight size for what is
drawn. That second layout must be the request the parent made, with only the
size replaced: the same margin collapsing, sizing mode, available space and
the parent size that percentages resolve against. Taffy keeps that request
only inside its cache key, packed and lossy, and its public API lays out
roots only.

- `src/tree/taffy_tree.rs`, `NodeData::last_layout_input`: the input of the
  node's last `RunMode::PerformLayout`, stored at the top of
  `TaffyView::compute_child_layout`, cache hit or not. Nothing in Taffy reads
  it.
- `TaffyTree::relayout_at_size(node, size, measure)`: runs
  `compute_child_layout` on the node with that input, its known dimensions
  replaced by `size` (border box, definite in both axes), clamped by the
  node's own minimum and maximum sizes and floored at its padding and border,
  as a parent clamps the size it sends: Taffy's algorithms take a known size
  as already within the node's limits, and lay the inside out at an
  unclamped one while reporting the clamped size. It writes the
  node's descendants; the node's own layout stays the one its parent wrote.
  The stored input is put back, so it stays the parent's. The parent is not
  visited or marked dirty. The result goes into the node's cache under its
  own key, which can only match an identical request.

Nothing changes for any existing caller: the stored input is extra state,
and only the new call reads it.

### Guard tests

On plain Taffy, in the runtime's `layout_flight_hold_tests.rs`:

- `taffy_relayout_at_size_equals_a_fresh_layout_at_that_size`: an element in a
  block parent, with percentage padding, a child whose top margin collapses
  through it and an absolutely placed child. Relaid out at 120x80, its inside
  equals a fresh tree whose element is styled 120x80. Its own place and its
  sibling's stay as at rest, a second call gives the same output, and a
  parent pass lays the inside out at rest again.
- `taffy_relayout_at_size_needs_a_full_layout_first`: a node never laid out gives
  `None`.

## A row item's contribution includes the minimum its ratio transfers

A flex row sized from its content (`fit-content`, a wrapping row, a row in
an automatic grid column) sums its items' contributions, each clamped by
the item's `min-width` and `max-width`. A minimum width the ratio transfers
from `min-height` was left out, though the item's hypothetical size holds
it. Chrome counts it: a `fit-content` row around `aspect-ratio: 1;
min-height: 30px; flex-grow: 1` and a 40 wide picture is 70 wide, and the
two sit on one line. The fork made the row 40 wide and wrapped the picture.

`intrinsic_line_item_sum` now floors a measured row item's contribution by
the transferred minimum when the item has no `min-width` of its own. The
item's `max-width` caps that floor (Chrome: with `max-width: 10px` the
item counts as 10 wide). The same cap holds for the item's hypothetical
size in `determine_flex_base_size`, where the transferred minimum won over
`max-width` (Chrome: `aspect-ratio: 1; min-height: 30px; max-width: 10px`
is 10 wide; the fork made it 30 wide).

Of the 29,914 layouts, 118 more match and one that matched differs: a
`width: max-content` ratio grid around a wrapping row whose item grows
through the same ratio item (Chrome 440 wide, 400 here).

## An absolute box with a height counts stretched pictures at that height

An absolutely positioned box with a height and no width is as wide as its
content. A row or a grid asking a flex row for its width measures a
`height: stretch` picture at the width the row's height gives it
(`LayoutInput::pictures_follow_stretch_height`); the absolute box's own
measurement did not. Chrome: an absolute 60 tall flex row around a 60 by
120 picture with `height: stretch` and a 30 wide box is 60 wide (the
picture is 30 wide). The fork made it 90 wide.

`compute::oof` now sets the flag when the box's height is known and its
width is not.

Of the 29,914 layouts, 6 more match and none that matched differ. A
wrapping absolute row still counts such a picture at its natural width.

## An absolute row's measured height is not a definite one

An absolutely positioned flex container with no height is as tall as its
content. The fork then laid it out treating that measured height as
definite, so a column still breaks its lines at it. For a row that made
the height a definite cross size, and a picture stretched to it took the
width the height gives. Chrome keeps the picture's width: in an absolute
row around a 120 by 60 picture and two 80 by 80 boxes that do not shrink,
the picture is 120 wide and 80 tall. The fork made it 160 wide, which
pushed the boxes out of the row.

`compute_flexbox_layout` now keeps the override for columns only.

Of the 29,914 layouts, 39 more match and none that matched differ.

## A column that shrinks to fit has its width before its items' heights

A flex column with no width, measured in a definite space, is as wide as
its content needs (fit-content). The fork measured the heights of its
stretched items at the width the column was offered, not at the width
the column ends up with. An item that is itself a container around a
picture was then far too tall. Chrome: in an `align-items: flex-start`
column 200 wide, a column in a column around a 60 by 120 picture is 60
wide and 120 tall. The fork made the outer one 400 tall (the picture
measured 200 wide).

`compute_flexbox_layout` now finds such a column's fit-content width
first, the way it already did for `width: fit-content`, whenever the
request is for more than the width.

Of the 29,914 layouts, 24 more match and none that matched differ.
Twelve new Chrome probes of the shape are guard rows.

## A keyword width with a ratio and a definite height is the ratio width

A row item with an aspect ratio, a definite height and a `min-content`,
`max-content` or `fit-content` width has the width its height gives.
Its automatic minimum is capped by that width, as it is by a length.
The fork capped the minimum by lengths and `stretch` only, so an item
that is itself a row stayed as wide as its content. Chrome: in a 300 by
100 row, a row with `width: max-content; aspect-ratio: 2` around two 160
wide boxes is 200 wide. The fork made it 320 wide. With an automatic
width Chrome makes it 320 wide too, and that did not change.

`determine_flex_base_size` now uses the ratio width as the specified
size for such an item.

Of the 29,914 layouts, 8 more match and none that matched differ. Of 44
new Chrome probes of the shape, 5 differed before and all match now.

## A picture's height is not compressed in a grid row

A grid item that is a picture with a percentage width or `max-width` has
its automatic minimum capped by that size resolved against zero (CSS
Sizing 3 §5.2.2, a compressible replaced element). The fork applied the
same cap to a percentage height, so in a grid with a height of its own
the picture's row shrank to whatever space was left. Chrome compresses
the width only: in a 40 tall grid, under an 80 tall box, a 120 by 60
picture with `height: 100%` keeps a 60 tall row and is 120 by 60. The
fork made it 0 by 0. In a grid with no height the row already grew to
the picture's height, and that did not change.

`GridItem::minimum_contribution` now applies the cap in the inline axis
only.

Of the 29,914 layouts, 32 more match and none that matched differ. Of
26 new Chrome probes of the outer contexts, 15 differed before and all
match now.

## A `height: stretch` ratio box counts in a wrapping row's width

A row with a definite height counts an item with an aspect ratio and
`height: stretch` at the width that height gives. The fork did so on a
single line, and on a wrapping line only when the item's `align-self`
was not the default. With the default alignment the item counted as 0
wide, so the row was too narrow and wrapped. Chrome: in an
`align-items: flex-start` column, a 60 tall wrapping row around an 80
wide box and `aspect-ratio: 2; height: stretch` is 200 wide and stays on
one line. The fork made it 120 wide, on two lines.

`measure_item_content_main_size` now takes the keyword whatever the
item's alignment. A picture keeps the old test: on a wrapping line
Chrome counts it at its natural width.

Of the 29,914 layouts, 14 more match and none that matched differ. Of
48 new Chrome probes of the shape, 7 differed before and all match now.

## A grid as wide as its content follows a picture's percentage height

A grid measured for its width sizes its rows and reruns its columns when
an item's width can follow its row's height. The fork did that for items
with an aspect ratio. A picture whose height or `max-height` is a
percentage follows its row the same way, and the grid kept the picture's
natural width. Chrome: a grid in an `align-items: flex-start` column,
around a 120 by 60 picture with `max-height: 50%`, is 60 wide (the
picture is 60 by 30). The fork made the grid 120 wide.

`compute_grid_layout` now counts such a picture in `columns_follow_rows`.
The column rerun for it runs without the first-pass width: held to that
width, an automatic column stretched back to the natural width.

Of the 29,914 layouts, 8 more match and none that matched differ. Of 80
new Chrome probes of the shape, 36 differed before and 16 still do: the
ones whose outer box is a block or a flex column.

## A block with a height measures its children's widths against that height

A block that finds its width from its content measured each child with
no containing size, so a child's percentage height stayed unresolved
there and resolved in the final layout. Chrome: a block item of a 100
tall flex row, around a 120 by 60 picture with `max-height: 50%`, is 100
wide (the picture is 100 by 50). The fork made the block 120 wide.

`determine_content_based_container_width` now passes the container's
height, when it has one, as the height the child's percentages resolve
against.

Of the 29,914 layouts, 2 more match and none that matched differ. Of the
16 Chrome probes left from the grid change above, 3 more match: the
blocks whose height is known when their width is measured.

## A measured width is reused only under the same parent height

The measure lookup matched a stored result on the parent's width and
ignored the parent's height. A node whose percentage height or
`max-height` resolves against the parent's height has a different width
under a different height, and the lookup returned the width from the
first pass. Chrome: in a 400 wide grid with `auto 1fr` columns, a block
around a 120 by 60 picture with `max-height: 50%` is 60 wide (the row is
60 tall, the picture 60 by 30). The grid measured the block again once
the row had its height, the block measured the picture with a 60 tall
parent, and the lookup answered 120 from the pass that had no height.

`Cache::get` now compares the whole parent size for measure entries, as
it already did for the final layout. `x_axis_parent_size` and its mask
are gone.

Of the 29,914 layouts, 6 more match and none that matched differ. The 13
Chrome probes left from the two changes above all match.

## A row with a set height counts a stretch-height picture at its stretched width

A picture with a `stretch` keyword height and an alignment other than
stretch counted at its stretched width only once its row had a width,
or while a parent row or grid was asking for the row's width. Chrome
counts it that way whenever the row's own style sets its height as a
length: a 100 tall `align-items: flex-start` row with
`width: fit-content` in a block, around a 60 by 120 picture with
`height: stretch`, is 50 wide. The fork made it 60 wide.

`AlgoConstants::height_is_set_length` (new) says the row's style sets
its height as a length. With it, and a height that is not stretch-only,
`determine_flex_base_size` and `measure_item_content_main_size` take
the keyword for such a picture on a single line. A row whose height is
itself the `stretch` keyword keeps the natural width (Chrome).

### Where the fork does not follow Chrome

The old condition existed to copy one Chrome result: a 100 tall row
that is an item of a column, around a 40 by 40 picture with
`height: stretch`, is measured 40 wide in Chrome, and the picture in it
is then 100 wide. Blink's `flex_layout_algorithm.cc` shows where that
comes from. For a column item's automatic minimum height, Chrome
measures the item's content height with the item's height unknown. A
`stretch` keyword height inside the item stays unresolved in that
measurement, and the result carries into the layout after it. Chrome
skips the measurement when the item has `flex-shrink: 0` or a
`min-height`, or when the item is alone or on a wrapping line in a
column whose content fits. Then the keyword resolves. So in Chrome a
300 tall column holding a 100 tall block around a 60 by 120 picture
with `height: stretch` shows the picture 50 by 100, and adding a
second small item to the column makes it 60 by 120.

The fork resolves the keyword in every one of these cases. The rows
that record the difference are in
`TAFFY_FORK_STRETCH_IN_COLUMN_ITEM_ROWS` with Chrome's frames and the
fork's. Each was checked in Chrome 152: with `min-height: 0` on the
column's items Chrome gives the fork's frames. Decided by Levi on
2026-11-15.

Of the 32,600 Chrome rows, 6 more match. 58 are confirmed rows of this
kind: 32 of them matched Chrome before through the old condition and
differ now on purpose, and 26 differed before as well.

## A row with a height resolves a stretch-height picture; no flag for who asked

`LayoutInput::pictures_follow_stretch_height` and
`AlgoConstants::height_is_set_length` are removed. A picture with a
`stretch` keyword height in a row that has a height now counts at the
width that height gives, whoever is measuring the row and however the
row got its height.

The flag said "a row or a grid is asking for this row's width", and a
column asking left the picture at its natural width. Forcing the flag
on across the 32,600 Chrome rows changed eight. Three started matching
Chrome (rows inside a grid item or a `fit-content` row, where the flag
was lost on the way down). Five stopped matching, and each is a row
inside a flex column's item: the Chrome measuring-order result described
under "Where the fork does not follow Chrome" above. Checked in Chrome
152: with `min-height: 0` on the column's items (or `flex-shrink: 0`
on the row), Chrome gives the fork's frames for all five. So the flag
only copied that result, and the fork does the consistent thing instead.
Decided by Levi on 2026-11-15.

The five rows moved from `TAFFY_FORK_REPLACED_ROWS` to
`TAFFY_FORK_STRETCH_IN_COLUMN_ITEM_ROWS`; the three joined the guard
rows. One less field in the measure cache key.

## A picture's stretch height counts like a percentage; the stretch-only flag is gone

`LayoutInput::known_height_is_stretch_only` is removed, with
`AlgoConstants::height_is_stretch_only`, `GridItem::rows_are_set`,
`measure_child_size_stretched`, the block container's
`picture_stretch_height_resolves` and the list in
`compute_flexbox_layout` that decided when a row's items are measured
again against a stretched height.

The flag said: this height is one the node is stretched to, and a
picture's `stretch` keyword height inside does not resolve against it
while the node's width is measured. It was set for a grid item in rows
that are not set lengths and for a flex column's item with an automatic
height. Percentage heights, minimums and maximums, and a ratio box's
`stretch` height already resolved there; only a picture's `stretch`
height did not.

Blink shows why Chrome behaves that way. A grid sizes its columns with
row heights unknown, sizes its rows, and sizes the columns again when an
item's width depends on its height
(`grid_layout_algorithm.cc`, `is_sizing_dependent_on_block_size`). For a
picture that dependence is decided in `length_utils.cc`,
`ComputeMinAndMaxContentContributionForReplaced`, which checks for
percentage heights and carries the note "TODO(https://crbug.com/40339056):
These should also check for 'stretch' values." So a picture with
`height: 100%` is measured again and one with `height: stretch` is not.
That is an omission in Chrome, not a rule.

The fork treats the keyword like the percentage. Checked in Chrome 152:
144 probes of a picture or a ratio box in a grid item (block, row,
column; `stretch`, percentage, minimum, maximum; rows set or not) show
every case resolving except the picture with `height: stretch` in rows
that are not set. Of the 32,600 Chrome rows, 25 change and none start
matching; for each, the fork's frames are the ones the fork gives the
same row with `height: 100%`, and for 19 of the 25 those are Chrome's
frames for that row too (the others carry a separate open difference,
or pad the picture so the two heights differ).

The rows that record the difference are in
`TAFFY_FORK_CHROME_PICTURE_STRETCH_ROWS` with Chrome's frames and the
fork's: 33 moved from `TAFFY_FORK_REPLACED_ROWS` and 12 new probes. 182
new Chrome guard rows cover the cases that do resolve in Chrome. One
less field in the measure cache key. Decided by Levi on 2026-11-15.

## Evidence for the rows where the fork does not follow Chrome

The two recorded tables were checked against a second engine: WebKit
(Safari 27.2's engine, run through Playwright) on the same probe page.

`TAFFY_FORK_STRETCH_IN_COLUMN_ITEM_ROWS` (a `stretch` height inside a
flex column's item): of 115 rows WebKit gives the fork's frames for 108
and Chrome's for none. In the other seven it sizes the contested box as
the fork does and differs only in how it draws the picture inside. So
two engines out of three resolve the keyword there.

Seven rows are removed from that table: `h0430`, `h0669`, `h1966`,
`h2396`, `h2600`, `h3626`, `h4039`. None has a `stretch` height. They
were recorded on one check, that Chrome gives the fork's frames once
the column's items have `min-height: 0`. That check also changes any
layout that depends on an automatic minimum height, so it proves
nothing for them. WebKit gives Chrome's frames for six of the seven.
They are differences the fork still owes, not deliberate ones.

`TAFFY_FORK_CHROME_PICTURE_STRETCH_ROWS` (a picture with a `stretch`
height in a box whose height is known late): WebKit is no second
opinion. It draws such a picture 0 wide inside a flex row in 33 of the
45 rows. That table rests on the note in Blink's own source
(`length_utils.cc`, crbug.com/40339056).

The tables are named for what they hold. An earlier name called the
first one a Chrome quirk, which claimed more than was shown.

## A grid measured for its width always sizes its rows and redoes its columns

When only a grid's width is asked for (a `fit-content` grid, a grid as
a flex or grid item), the fork used to finish after the first column
pass unless one of the grid's own items had a ratio or was a picture
with a percentage height. That list missed every case where the
dependence sits deeper: an item that is a flex row holding a ratio box
with a percentage or `stretch` height, for one. The grid was then
measured narrower than the columns its layout ends up with, and its
items overflowed it.

The list is gone. A grid measured for its width now runs the same
passes as a grid being laid out: columns, rows, then columns again
where an item's contribution changed. A grid with its own ratio keeps
its earlier rule. This is what Chrome's grid does when it computes a
grid's intrinsic width with an item whose width depends on its height.

Chrome 152: `display: grid; width: fit-content` around a flex row
holding an `aspect-ratio: 1; height: 50%` box and a 20 tall box is 10
wide (the fork said 0). With `min-height: 150px` around a padded flex
row holding an `aspect-ratio: 2; height: stretch` box it is 280 wide
(the fork said 20).

Of the 32,600 Chrome rows 19 more match and none that matched stops
matching. One row (`k1306`) joins `TAFFY_FORK_CHROME_PICTURE_STRETCH_ROWS`:
it is a picture with a `stretch` height in a `fit-content` grid, the
case that table records. Two rows already in that table (`k2004`,
`k5042`) now get the frames Chrome gives them with `height: 100%`.
Layout work over the row set: computed layouts 495,680 before, 497,066
after; requests 729,996 before, 737,116 after.

## A column finding its width measures every item at its own height

A column whose width comes from its content measures each item at the item's own height,
not the height flexing gave it, and measures again once the width is known
(`flexed_height_awaits_width`). Items whose width, minimum width or maximum width is a
percentage of the column's width were left out of that rule and were measured at their
flexed height, so a picture with `flex-basis: 100px` or `flex-grow: 1` and
`max-width: 50%` made its column as wide as the picture is at the flexed height.

The exception is removed. In Chrome an item's content contribution is found from its own
style, with a percentage of an unknown width behaving as automatic
(`ComputeMinAndMaxContentContributionForReplaced` and `ResolveInlineLengthInternal` in
`length_utils.cc`); the height flexing gives the item is not part of it.

Example: a 40 by 40 picture with `max-width: 50%; flex-basis: 100px` in a column with
`align-items: flex-start`. Chrome: column 40 wide, picture 20 by 100. Before: column 100
wide, picture 50 by 100.

Of the 32,600 compared layouts, 460 differ from Chrome (474 before): 14 fixed, none
regressed. 480 new probes of a picture under `width`, `min-width` and `max-width`
percentages in columns, rows, grids and fit-content blocks all match (40 differed
before). Guard rows: the 14 fixed rows and 8 of the probes.

## A grid asked for its min-content width uses every item's minimum contribution

For a track with an automatic minimum, stock Taffy follows the spec sentence "if the grid
container is being sized under a min- or max-content constraint, use the items' limited
min-content contributions in place of their minimum contributions", except for scroll
containers. The fork had added a second exception: an item with a ratio under a
min-content constraint.

Under a min-content constraint the substitution is now never made. Chrome asks an
automatic minimum track for the item's minimum contribution whatever the constraint
(`GridItemContributionType::kForIntrinsicMinimums` in `ContributionSizeForGridItem`, with
the automatic minimum from `CalculateIntrinsicMinimumContribution`), so an item with a
`min-width` gives that width, and a picture whose `width` or `max-width` is a percentage
gives its compressed minimum. The ratio exception is a case of this rule and is gone.

Example: a `width: min-content` grid around a 120 by 60 picture with `min-width: 50%`.
Chrome: grid 0 wide, picture 120 wide. Before: grid 120 wide.

Under a max-content constraint the substitution stays: taking it out too moves eight
ratio-in-grid rows away from Chrome.

Of the 32,600 compared layouts, 440 differ from Chrome (460 before): 20 fixed, none
regressed. Of 882 new probes (a picture with percentage widths in a grid inside a row,
column, grid or block), 20 differ (352 before); the 20 are a grid with one `1fr` column
that shrinks to fit, left for later. Guard rows: the 20 fixed rows and 24 of the probes.

## A shrink-to-fit grid with flexible columns is laid out at its fit-content width

A grid with no width of its own expands its flexible columns to its items' max-content
contributions (stock: definite available space is treated as max-content for the two
expansion steps, since the space is not the grid's size). When the grid shrinks to fit a
definite space (an item of a column with `align-items: flex-start`, a grid item with
`justify-self: start`, an absolutely positioned box), that made it its max-content width
even when the space was narrower.

Now, when the first column pass comes out wider than the space and the grid has a
flexible column, the grid's width is its fit-content width: the space (or the grid's own
minimum width), or its min-content width when that is wider. The min-content width is
found by one column pass under a min-content request, with percentage columns still
automatic; the columns are then sized inside the settled width (`compute_grid_layout`,
after the first inline pass). Chrome lays a shrink-to-fit grid out at its fit-content
width. The two extra passes run only for a grid that overflows its space.

Examples, in a 90 wide column with `align-items: flex-start`:

- one `1fr` column around a 120 by 60 picture with `max-width: 100%`: Chrome has grid and
  picture 90 wide. Before: 120 wide.
- one `minmax(0, 0.5fr)` column around a 240 wide box: Chrome has the grid 90 wide and
  the column 45. Before: grid 120 wide.
- `100% 1fr` columns around a 120 and a 100 wide box: Chrome has the grid 220 wide (its
  min-content width), the second box starting at 220. Unchanged.

The 32,600 compared layouts do not contain the case (440 differ, unchanged). Of 2,473
probes of shrink-to-fit grids (pictures with percentage widths in nested grids; six
flexible column lists with gaps, padding, minimum and maximum widths; absolutely
positioned grids; flex factors below one; percentage columns beside flexible ones), 92
differ where 390 did, and no probe moves away from Chrome. Of the 92, 15 are sub-pixel
and the rest differed before for causes left for later: flex factors that sum below one
(30), a `minmax(50%, 1fr)` column (18), and the row height under a picture beside a
percentage column (18). The test harness's column lists now accept percentages. Guard
rows: 53.

## Columns are sized again only when an item's contribution really changed

After the rows are sized, the columns are sized again when an item's min-content
contribution has changed. Stock compares the new contribution with the cached one, and an
item whose contribution was never asked for (nothing cached) counted as changed. The
rerun then sized the columns inside the width the first pass gave the grid, and the grid
took the new column total as its width.

That is wrong when flex factors sum below one: the columns fill only part of the grid.
A grid with `0.25fr 0.25fr` columns around a 240 wide box is 300 wide in Chrome (240 and
60 under an unknown width); its columns laid out in 300 are 240 and 15, and the fork
then reported the grid 255 wide. An item with nothing cached now does not count as
changed, so the grid keeps the width of the first pass.

The 32,600 compared layouts are unchanged. Of the shrink-to-fit grid probes, 10 more
match (flex factors below one around boxes); none moves away. Guard rows: 10.

## A wrapping column has one content height

Stock gives a wrapping column asked for its min-content height the height of its tallest
item (every item on its own line), as a wrapping row's min-content width is its widest
item. A flex or grid container uses that as the column's automatic minimum height, so a
wrapping column with no height of its own shrank to its container's height and wrapped
there.

In CSS only widths have a narrower content size; a box's min-content height is its
max-content height. The min-content height request is now answered as a max-content one
for a wrapping column (`compute_preliminary`): all items in one column. Chrome's
automatic minimum then keeps the column at that height.

Example: a wrapping column around a 60 and an 80 tall box, inside a 100 tall column or
grid. Chrome: 140 tall, one column, overflowing. Before: 100 tall, two columns. With
`min-height: 0` on it Chrome shrinks it to 100 and wraps, as before and now.

Of the 32,600 compared layouts, 409 differ from Chrome (432 before): 23 fixed, none
regressed. Six of them are rows that an earlier change had recorded as deliberate
differences and that were taken out again (`h0430`, `h0669`, `h1966`, `h2396`, `h2600`,
`h3626`). Of 630 new probes, 23 differ (144 before): 14 are sub-pixel and 9 are a
`min-height: 0` wrapping column in a container with a `max-height`, left for later.
Guard rows: 43.

## A ratio item stretched in a row is as wide as its content

A ratio box with a height and no width is at least as wide as its content (the automatic
minimum of CSS Sizing 4). The fork gave a grid item that minimum for a height of its own
but not for the height `align-self: stretch` gives it. Chrome counts an explicit
`stretch` as a height (`may_apply_aspect_ratio` in `ComputeInlineSizeForFragmentInternal`:
the block size is the item's own or comes from an explicit stretch), and `normal`
alignment as none: there the width stretches and the ratio gives the height.

Three changes, one rule:

- Final size (`align_and_position_item`): the height an explicit `align-self: stretch`
  gives goes into the automatic minimum width.
- Row contribution (`block_contribution_known_dimensions`): a ratio item whose width is
  not stretched gives its rows the height its content width gives through the ratio for
  every block alignment. Explicit `stretch` was the one alignment left out.
- Column contribution (`minimum_ratio_width_in`): a percentage width with no width to
  resolve against is automatic, so it has the minimum.

Example: a 400 wide grid with a 60 tall row; `aspect-ratio: 2; align-self: stretch`
around a 300 wide box. Chrome: 300 by 60. Before: 120 by 60. With `justify-self: start`
and an automatic row in an 80 tall grid, Chrome makes the row and the item 150 tall
(300 wide content through the ratio); before, 80.

Of the 32,600 compared layouts, 387 differ from Chrome (409 before): 22 fixed, none
regressed. Of 1,640 new probes (ratio items in set, automatic and flexible rows, with
alignment, size, margin and limit variants), all match (98 differed before). Guard
rows: 22.

## A percentage height with no row height is automatic for a ratio item's rows

A ratio grid item whose width is not stretched gives its rows the height its content
width gives through the ratio (`block_contribution_known_dimensions`). That applied only
with `height: auto`. A percentage height has nothing to resolve against while the rows
are being sized, and CSS then treats it as automatic; the fork measured such an item at
its content height instead and ignored the ratio. The row contribution now counts an
unresolvable percentage height as automatic. The ratio height is then exact: content
taller than it does not raise the row, since only a real `auto` height has the content
floor.

Example: a 400 wide grid with `justify-items: start`; `aspect-ratio: 2; height: 50%`
around a 300 by 10 box. Chrome: the row is 150 tall (300 through the ratio) and the item
300 by 75. Before: row 10, item 300 by 5. Around a 60 by 60 box Chrome's row is 30 tall;
before, 60.

Of the 32,600 compared layouts, 369 differ from Chrome (387 before): 18 fixed, none
regressed. Of 1,008 new probes, 12 differ (320 before): a padded content-box item with
`height: 100%` and a stretched width, where Chrome's item is taller than its row
resolves to; left for later. Guard rows: 30.

## A grid's automatic height is its rows after the first pass

A grid sizes its columns, then its rows, and may size both again when an item's
contribution changed. Stock gave a grid with no height of its own the sum of the rerun
rows. Chrome takes the grid's height before that second pass (`ComputeGridGeometry`
calculates the intrinsic block size after the first column and row pass, then reruns the
tracks inside it): rows that grow in the rerun overflow the grid.

The fork had this for one case only, a ratio item with neither size of its own, by
keeping such items out of the height. The rule is now general (`compute_grid_layout`): a
grid whose width is known before layout keeps the height of its first row pass. The
one-case bookkeeping is removed; what stays is that such an item's row keeps its first
height when the item has an authored `min-height`.

A grid that finds its width from its content is different: its first passes are the
content measurement, and the rerun is its first pass at the final width. Its height
still follows the rerun, as in stock (Chrome: the guard rows `hv-k0404` and `hv-k1420`,
a `width: fit-content` grid around a column holding a `height: 100%` picture).

Example: a 400 wide grid with two automatic columns, a 50 by 200 box and an
`aspect-ratio: 0.5; height: stretch` item. Chrome: the grid is 350 tall and the item
262.5 by 525. Before: the grid was 525 tall. The same holds for `width: stretch`, a
percentage height and padded items.

Of the 32,600 compared layouts, 343 differ from Chrome (369 before): 26 fixed, none
regressed. Of 720 new probes, 4 differ (78 before): a `height: stretch;
justify-self: start` ratio item in its own row, left for later. Of 1,200 probes of the
same items in content-width grids, 267 differ before and after: 246 are `1fr 1fr`
columns in a content-width grid (Chrome makes them equal), left for later. Guard rows:
24.

## A content-width grid finds its columns again without its first width

A grid with no width of its own sizes its columns from its content, sizes its rows, and
sizes the columns again when an item's width contribution changed with the rows (a ratio
item, or a picture with a percentage height). Stock ran that second column pass inside
the width of the first. Flexible columns then could not share the new content: with
`1fr 1fr`, the column whose item grew became wider than the other.

Chrome finds a grid's content width with the whole algorithm and then lays it out at
that width, so the content width already reflects the rows. The rerun now sizes the
columns as the first pass did, with no width, for every content-width grid without
percentage columns (the fork did this for one case, a picture with a percentage height;
`picture_follows_rows` is removed). The shrink-to-fit step that follows the first pass
(`shrink_columns_to_fit`) now follows the rerun as well, so columns that outgrow the
space are clamped to the grid's fit-content width.

Example: a `width: max-content` grid with `1fr 1fr` columns, a 50 by 200 box and an
`aspect-ratio: 0.5` item. Chrome: 200 wide, two 100 wide columns. Before: 150 wide,
columns 50 and 100. With `aspect-ratio: 2` and `width: fit-content` in a 400 wide block
Chrome's grid is 450 wide with columns 50 and 400, before and now.

Of the 32,600 compared layouts, 341 differ from Chrome (343 before): 2 fixed, none
regressed. Of 1,200 probes of content-width grids, 25 differ (267 before). Guard rows:
30.

## A scrolling ratio item has no transferred minimum height in its row

A grid item's automatic minimum is zero when the item is a scroll container. The fork
still gave such an item, when it has a ratio, the minimum height its `min-width` gives
through the ratio. Chrome does not (`CalculateIntrinsicMinimumContribution` resolves
only the `min-height` length for a scroll container and carries a TODO about transferred
sizes), so its row can stay shorter than the item, which then overflows the row.

The ratio's floor on the row minimum (`minimum_contribution`) now applies only to an
item that is not a scroll container in the block axis.

Example: a 400 by 100 grid with two automatic rows; `aspect-ratio: 0.5; min-width:
250px; overflow: hidden` and an empty item. Chrome: the first row is 100 tall (the item
is 250 by 500 and overflows) and the second starts at 100. Before: the row was 500 tall.

Of the 32,600 compared layouts, 334 differ from Chrome (341 before): 7 fixed, none
regressed. Of 672 new probes, all match (176 differed before). Guard rows: 26.

## A picture's `width: stretch` applies in every flex column

A `stretch` keyword on an item's cross size stretches it whatever its alignment. For a
picture the fork applied that only once the container had a main size, a limit meant for
`height: stretch` in a row, where the row's height can be known late. In a column the
cross size is the width, which the container has from the start, so the limit left a
picture with `width: stretch` in an auto-height column measured at its natural size: it
got the stretched width but kept its natural height.

The keyword now stretches a picture's width in every column
(`determine_flex_base_size`), so its height follows the stretched width through its
ratio, as its flex base size and as its automatic minimum.

Example: a 200 wide column with `align-items: flex-start` around a 40 by 40 picture with
`width: stretch`. Chrome: 200 by 200. Before: 200 by 40.

Of the 32,600 compared layouts, 326 differ from Chrome (334 before): 8 fixed, none
regressed. Of 468 new probes, 9 differ (219 before). Guard rows: 30.

## A picture in a wrapping row sized by its ratio keeps its natural width

A stretched picture in a row is as wide as its ratio makes the row's height only when
that height is definite for the item, which it is not on a wrapping row: the line's
height comes from its items. The fork measured the picture at its natural size in a
wrapping row with a set height, but a row whose height came from its own
`aspect-ratio` was left out of that rule, so the picture took the ratio height as its
own and was as wide as that made it.

The exception for a container with its own ratio (`determine_flex_base_size`) now
covers single-line rows and columns only.

Example: a 300 wide wrapping row with `aspect-ratio: 2` around a 40 by 40 picture.
Chrome: the picture is 40 by 150. Before: 150 by 150.

Of the 32,600 compared layouts, 315 differ from Chrome (326 before): 11 fixed, none
regressed. Of 1,910 new probes, 72 differ (268 before). Guard rows: 32.

## A picture in a wrapping column sized by its ratio keeps its natural width

The same rule as the section above, for columns. A wrapping column's lines are as wide
as their items, so the column's width does not size a stretched picture before the lines
are known. With a ratio on the column the fork still measured the picture at the
column's width, so a picture wider than the column was narrowed to it and the column's
content height came out too short.

The exception for a container with its own ratio (`determine_flex_base_size`) now
covers single-line containers only.

Example: a 100 wide wrapping column with `aspect-ratio: 2` around a 120 by 60 picture
with 10 of padding. Chrome: the picture is 140 by 80 and the column 100 by 80. Before:
the picture was 100 by 60 and the column 100 by 60.

Of the 32,600 compared layouts, 315 differ from Chrome, as before: none fixed, none
regressed. Of the 1,910 probes of the section above, 44 differ (72 before). Guard
rows: 28.

## A `fit-content` row keeps the width its height gives through its ratio

A flex container with `width: fit-content` is measured without its authored width
limits, which its parent applies afterwards. The fork dropped every width minimum for
that measurement, among them the width a supplied height gives through the container's
own `aspect-ratio`. So a `fit-content` container with a ratio, given a height by a
column, stayed as narrow as its content, where the same container with `min-content`
or `max-content` (and a block or a grid with any of the three) was as wide as the
ratio made that height.

The measurement (`compute_preliminary`) now keeps that ratio width as the least content
width and still leaves the authored limits out.

Example: a 300 wide `align-items: flex-start` column around `display: flex; width:
fit-content; aspect-ratio: 2` holding a 40 by 40 box. Chrome: the row is 80 by 40.
Before: 40 by 40.

Of the 32,600 compared layouts, 311 differ from Chrome (315 before): 4 fixed, none
regressed. Of 1,485 new probes, 45 differ (132 before); of the 1,910 probes of the
sections above, 8 differ (44 before). Guard rows: 30.

## A column item's minimum height counts its ratio at a keyword width

A column item with `width: min-content`, `max-content` or `fit-content` has its width
from its content before its height is found. Its automatic minimum height is its
content height at that width, and with an `aspect-ratio` that is at least the height
the ratio gives the width. The fork measured the minimum without the keyword width when
the item had a ratio, so the ratio's floor was missing and a smaller `flex-basis` made
the item shorter than Chrome does.

The minimum is now measured at the keyword width (`determine_flex_base_size`) unless
the item has a height of its own, where the keyword width itself comes from that height.

Example: a column around `width: min-content; aspect-ratio: 0.5; flex-basis: 70px`
holding a 40 by 40 box. Chrome: the item is 40 by 80. Before: 40 by 70.

Of the 32,600 compared layouts, 311 differ from Chrome, as before: none fixed, none
regressed. Of the 1,485 probes of the section above, 27 differ (45 before). The flex
base size keeps its own measurement: 360 probes of growing and shrinking items of this
kind all match. Guard rows: 42.

## A picture with a percentage width and its own ratio can shrink in a row

A row item's automatic minimum width is the smaller of its specified width and its
content width (CSS Flexbox 1 §4.5). For a picture with `width: 100%` and an
`aspect-ratio`, the fork measured the content width at the height the ratio gives that
same width, so the content width came back as the width itself and the picture could
not shrink below it. Its siblings were pushed out of the row or squeezed to nothing.

The minimum is now measured (`determine_flex_base_size`) at the height the row
stretches the picture to when that height is definite, and at the picture's natural
size otherwise. Only pictures whose height here comes from their own ratio are affected.

Example: a 400 by 100 row around a 120 by 60 picture with `width: 100%; aspect-ratio:
3; padding: 10px; box-sizing: border-box` and a 150 wide box. Chrome: the picture is 300
wide and the box 100. Before: the picture was 400 wide and the box 0.

Four recorded Chrome layouts now match; none that matched stops matching. Guard rows: 4.

## Items of a column sized by its ratio have definite flexed heights

When a column has a definite height, the heights flexing gives its items are definite:
a percentage height inside an item resolves against the item's flexed height (CSS
Flexbox 1 §9.8). The fork applied that to a column with a set height but not to one
whose height comes from its own `aspect-ratio` and a definite width, although that
height is just as known before the items are laid out. A `height: 100%` inside such an
item stayed automatic.

A column's ratio height from a definite width now counts as a definite main size for
its items' flexed heights (`item_known_dimension_definiteness`). Nothing else that reads
the column's main size changes.

Example: a 300 wide column with `aspect-ratio: 2` around a row holding a 40 by 40
picture with `height: 100%` and a 120 by 60 box. Chrome: the picture is 60 by 60. Before:
40 by 40. With `height: 150px` on the column in place of the ratio, both already agreed.

Twenty recorded Chrome layouts now match; none that matched stops matching. Guard rows: 20.

## Grid track-sizing code-size deduplication (behavior-preserving)

`src/compute/grid/track_sizing.rs` previously marked `distribute_item_space_to_base_size`,
`distribute_space_up_to_limits`, and `find_size_of_fr` `#[inline(always)]` with generic
`impl Fn(&GridTrack) -> bool` / `impl Fn(&GridTrack) -> f32` parameters, producing 185
monomorphized copies (~46.6 KB in WASM `-Oz`). All three functions plus
`distribute_item_space_to_base_size_inner` and `distribute_item_space_to_growth_limit` are
now `#[inline(never)]` taking `&dyn Fn(&GridTrack) -> bool` and `fn(&GridTrack) -> f32`
with identical semantics.

`src/compute/grid/track_sizing.rs` (`resolve_item_baselines`, `resolve_intrinsic_track_sizes`)
and `src/compute/grid/types/named.rs` (`NamedLineResolver::new`, `detailed_line_names`)
also avoid monomorphizing `core::slice::sort` on `&mut GridItem`, `u32`, and `&(u32, S)` via
compact zero-unsafe O(n log n) heapsorts and direct 1-based line bucketing (preserving exact
source order of named lines within each explicit line).
