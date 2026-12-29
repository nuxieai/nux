//! The byte form of a plan: its header, every table and the three pools,
//! as bytes that leave one build and load in another.
//!
//! This comment is the form. A decoder in another language follows it,
//! and the vectors in `tests/vectors/` are its test: a decoder is right
//! when it reads them back as the tables they hold, and an encoder when it
//! makes the same bytes for the same tables. To change the form, follow
//! `README.md` in this folder.
//!
//! # What decoding promises
//!
//! [`decode_plan`] gives [`Tables`], a draft, never a [`crate::Plan`]: it
//! promises only well-formed bytes. The caller hands the tables to
//! [`crate::Plan::load`] with what it provides, and loading is checking:
//! every row number, range and piece of code is checked there, as for a
//! plan built in memory. A plan decoded from its bytes and loaded has the
//! same tables, the same name and the same marks as the plan that was
//! encoded.
//!
//! # The header
//!
//! | bytes | what                                                                         |
//! | ----- | ---------------------------------------------------------------------------- |
//! | 4     | the magic, `N` `U` `X` `P` (`4e 55 58 50`)                                    |
//! | 2     | the format version, [`PLAN_FORMAT_VERSION`], a little-endian `u16`          |
//! | 4     | `level`, a `u32`: the machine level the plan needs                           |
//! | 4     | `app`, a string                                                              |
//! | 4     | `experience`, a string                                                       |
//! | 4     | `version`, a `u32`: the published version                                    |
//! | 1     | `needs_server`, a yes or no                                                  |
//! | 1     | `kind`: 1 an Experience plan, 2 a server program                             |
//!
//! A reader checks the magic, then the version, and reads no further when
//! either is not what it expects: other magic is [`BytesError::NotPlan`],
//! another version [`BytesError::UnknownVersion`]. A reader reads its own
//! version only. The version moves whenever the bytes change: a field
//! added, removed or reordered, a table added, a new case or a new number.
//! It moves too when a row may hold what the last version's loader refuses,
//! such as a case a row takes for the first time, so an older reader says
//! the version rather than reading a plan it would refuse.
//!
//! After the last pool nothing may follow: bytes left over are
//! [`BytesError::Trailing`], so two different byte strings never decode to
//! the same tables.
//!
//! # The parts
//!
//! Every whole number is little-endian, at its full width, with no
//! variable-length encoding.
//!
//! | part          | bytes                                                                      |
//! | ------------- | -------------------------------------------------------------------------- |
//! | `u8`, `u16`, `u32`, `u64` | 1, 2, 4, 8                                                     |
//! | `i64`         | 8, two's complement                                                        |
//! | double        | 8: the bits of an IEEE 754 double, as a `u64`, whatever they are. Only in an instruction (`number`), a detent and a rule, where a number that is not finite is the loader's to refuse |
//! | yes or no     | 1: `0` for no, `1` for yes, any other byte refused ([`BytesError::BadFlag`]) |
//! | optional      | a mark, 1 byte, `0` when there is nothing, `1` when the inside follows; any other byte refused ([`BytesError::BadFlag`]) |
//! | text          | a `u32` length in bytes, then that many bytes of UTF-8 ([`BytesError::BadText`] when they are not) |
//! | list          | a `u32` count, then each item                                              |
//! | row number    | a `u32`: a row of a table, or an entry of the string or data pool. A string is the row number of a text in the string pool; an object is a number below its component's count |
//! | rows          | 8: a range of rows of one table, its first row then how many, each a `u32` |
//! | code          | 10: a body of the code pool, its first instruction, a `u32`; how many instructions, a `u32`; its locals, a `u16` |
//! | case          | 1: a number from one of the tables below, then what that case carries      |
//!
//! # A value
//!
//! The data pool holds values in the form `nux-wire` writes them: one tag
//! byte, then the body.
//!
//! | tag | case       | body                                                              |
//! | --- | ---------- | ----------------------------------------------------------------- |
//! | 1   | number     | 8 bytes, the bits of a double; bits that are not a finite number are refused ([`BytesError::BadNumber`]) |
//! | 2   | yes or no  | a yes or no                                                       |
//! | 3   | text       | a text                                                            |
//! | 4   | `none`     | nothing                                                           |
//! | 5   | `some`     | the value it holds                                                |
//! | 6   | shape      | a list of its fields' values, by position                         |
//! | 7   | list       | a list of its values                                              |
//! | 8   | retired    | read as an unknown tag                                            |
//! | 9   | duration   | an `i64` of whole milliseconds                                    |
//! | 10  | moment     | an `i64` of whole milliseconds since the Unix epoch               |
//!
//! A value nested deeper than `MAX_VALUE_DEPTH` (32, a value with nothing
//! inside being depth 1) is refused ([`BytesError::TooDeep`]).
//!
//! # The tables, in order
//!
//! After the header, each table is a list of its rows, in this order; the
//! router and the goal are optionals, not lists:
//!
//! `types`, `fields`, `rules`, `enum_values`, `variants`, `variant_fields`, `features`, `slots`, `derives`,
//! `actions`, `writes`, `components`, `props`, `component_slots`,
//! `component_actions`, `bindings`, `regions`, `arms`, `object_arms`,
//! `elements`, `element_objects`, `constants`, `binding_targets`, `site_constants`, `site_targets`,
//! `exit_animations`, `exit_objects`, `exit_constants`, `exit_targets`, `faces`, `face_slots`, `follows`,
//! `follow_parts`, `follow_constants`, `follow_targets`, `motions`,
//! `motion_parts`, `motion_constants`, `motion_targets`, `motion_inputs`, `motion_triggers`, `arm_props`,
//! `handed`, `inputs`, `engine_events`, `event_arguments`, `routes`,
//! `route_props`, the router, `stack_routes`, `path_params`, `detents`,
//! `stack_props`, `swipe_controls`, `swipe_sides`, `islands`, `anchors`, `overlays`, `handlers`,
//! `arguments`, `entries`, `exits`, `entry_wait_reads`, the goal, `externs`, `mutations`,
//! `refreshes`, `reads`, `prepared`, `resources`, `facts`, `tasks`,
//! `hearings`, `assets`, `transitions`, `shared_elements`; then the
//! pools:
//! `strings`, a list of texts; `code`, a list of instructions; `data`, a
//! list of values.
//!
//! # The rows
//!
//! Each row's fields, in order. "Row" names the table its number is of.
//!
//! | table | fields |
//! | ----- | ------ |
//! | `types` | a case of [type](#types) |
//! | `fields` | `shape`, a type row; `name`, a string; `ty`, a type row; `label`, an optional string |
//! | `rules` | `field`, a field row; `kind`, a case of [rule kind](#rule-kind) |
//! | `enum_values` | `of`, a type row; `name`, a string |
//! | `variants` | `enum_ty`, a type row; `name`, a string; `fields`, rows of `variant_fields` |
//! | `variant_fields` | `variant`, a variant row; `name`, a string; `ty`, a type row |
//! | `features` | `name`, a string |
//! | `slots` | `name`, a string; `ty`, a type row; `start`, code; `in_record`, a yes or no; `saved`, a yes or no; `persist`, a yes or no |
//! | `derives` | `name`, a string; `ty`, a type row; `body`, code; `fact`, a yes or no |
//! | `actions` | `name`, a string; `params`, a type row; `writes`, rows; `body`, code; `home`, a case of [home](#home) |
//! | `writes` | `action`, an action row; `slot`, a slot row |
//! | `components` | `name`, a string; `props`, `slots`, `actions`, `bindings`, `regions`, `inputs`, `engine_events`, each rows; `objects`, a `u32`; `root`, an object; `canvas`, a `u32` (0xAARRGGBB); `status_bar`, a case of [status bar appearance]; `home_bar`, a case of [home bar appearance]; `root_color_scheme`, a case of [root color scheme]; `root_backdrop_light`, `root_backdrop_dark`, each a `u32` (0xAARRGGBB) |
//! | `props` | `component`, a component row; `name`, a string; `ty`, a case of [prop type](#prop-type) |
//! | `component_slots` | `component`, a component row; `name`, a string; `ty`, a type row; `start`, code |
//! | `component_actions` | `component`, a component row; `name`, a string; `params`, a type row; `body`, code |
//! | `bindings` | `component`, a component row; `object`, an object; `key`, a string; `value`, code; `when`, a case of [when](#when) |
//! | `regions` | `component`, a component row; `kind`, a case of [region kind](#region-kind); `subject`, optional code; `key`, optional code; `item`, an optional type row; `object`, an object; `reset`, a yes or no; `arms`, rows; `seat`, an optional [seat](#a-seat) |
//! | `arms` | `region`, a region row; `route`, a case of [arm route](#arm-route); `shows`, a case of [shows](#shows); `site`, rows of `site_constants`; `slot`, an optional of: `component`, a component row, then `props`, rows of `arm_props` |
//! | `object_arms` | `component`, a component row; `object`, an object; `arm`, an arm row |
//! | `elements` | `component`, a component row; `at`, a case of [element at](#element-at); `objects`, rows of `element_objects` |
//! | `element_objects` | `kind`, a `u16`: the engine's type key; `parent`, an optional `u32`: a position among the element's objects; `constants`, rows; `object`, an optional object |
//! | `constants` | `property`, a `u16`: the engine's property key; `value`, a case of [engine value](#engine-value) |
//! | `binding_targets` | `binding`, a binding row; `element`, an element row; `position`, a `u32`; `property`, a `u16`; `kind`, a case of [value kind](#value-kind) |
//! | `site_constants` | `root`, a `u32`; `position`, a `u32`; `property`, a `u16`; `value`, a case of [engine value](#engine-value) |
//! | `site_targets` | `binding`, a binding row; `arm`, an arm row; `root`, a `u32`; `position`, a `u32`; `property`, a `u16`; `kind`, a case of [value kind](#value-kind) |
//! | `exit_animations` | `element`, an element row; `definition`, a `u32`; `objects`, rows of `exit_objects`; `targets`, rows of `exit_targets` |
//! | `exit_objects` | `kind`, a `u16`: the engine's type key; `constants`, rows of `exit_constants` |
//! | `exit_constants` | `property`, a `u16`: the engine's property key; `value`, a case of [engine value](#engine-value) |
//! | `exit_targets` | `element`, an element row; `position`, a `u32` |
//! | `faces` | `slots`, rows of `face_slots` |
//! | `face_slots` | `weights`, two doubles (lightest first); `italic`, a yes or no; `asset`, a string |
//! | `follows` | `component`, a component row; `arm`, an optional arm row; `parts`, rows of `follow_parts`; `animation`, a `u32`; `targets`, rows of `follow_targets`; `source`, a case of [follow ref](#follow-ref) |
//! | `follow_parts` | `kind`, a `u16`: the engine's type key; `constants`, rows of `follow_constants` |
//! | `follow_constants` | `property`, a `u16`: the engine's property key; `value`, a case of [engine value](#engine-value) |
//! | `follow_targets` | `target`, a case of [follow ref](#follow-ref) |
//! | `motions` | `component`, a component row; `arm`, an optional arm row; `parts`, rows of `motion_parts`; `definition`, a `u32`; `targets`, rows of `motion_targets`; `inputs`, rows of `motion_inputs`; `triggers`, rows of `motion_triggers`; `has_events`, a yes or no |
//! | `motion_parts` | `kind`, a `u16`: the engine's type key; `constants`, rows of `motion_constants` |
//! | `motion_constants` | `property`, a `u16`: the engine's property key; `value`, a case of [engine value](#engine-value) |
//! | `motion_targets` | `target`, a case of [motion target](#motion-target) |
//! | `motion_inputs` | `input`, an input row; `part`, a `u32` |
//! | `motion_triggers` | `object`, an object; `trigger`, a string; `part`, a `u32` |
//! | `arm_props` | `arm`, an arm row; `fill`, a case of [arm prop fill](#arm-prop-fill) |
//! | `handed` | `fill`, an arm prop row; `body`, code |
//! | `inputs` | `component`, a component row; `object`, an object; `input`, a string; `ty`, a type row; `value`, code |
//! | `engine_events` | `component`, a component row; `object`, an object; `event`, a string; `values`, a type row; `does`, a case of [does](#does); `arguments`, rows |
//! | `event_arguments` | `event`, an engine event row; `body`, code |
//! | `routes` | `name`, a string; `component`, a component row; `presentation`, a case of [presentation](#presentation); `close`, an optional action row; `props`, rows |
//! | `route_props` | `route`, a route row; `fill`, a case of [fill](#fill) |
//! | the router | an optional: `slot`, a slot row; `location`, an optional type row; `notfound`, an optional stack route row; `navigate`, an optional entry row |
//! | `stack_routes` | `name`, a string; `path`, a string; `params`, rows; `component`, a component row; `presentation`, a case of [presentation](#presentation); `detents`, rows; `swipe`, a case of [swipe](#swipe); `props`, rows; `parent`, an optional stack route row; `fills`, a list of positions, each a `u8`: for each parameter of the parent, in its order, the position among this row's parameters of the one that fills it; `moveend`, an optional action row; `surface`, a case of [route surface](#route-surface) |
//! | `path_params` | `route`, a stack route row; `name`, a string |
//! | `detents` | `route`, a stack route row; `detent`, a case of [detent](#detent) |
//! | `stack_props` | `route`, a stack route row; `fill`, a case of [fill](#fill) |
//! | `swipe_controls` | `component`, a component row; `id`, a string; `object`, an object; `handler`, a handler row; `sides`, rows; `disabled`, a case of [swipe disabled](#swipe-disabled) |
//! | `swipe_sides` | `control`, a swipe control row; `region`, a region row; `arm`, a `u32` |
//! | `islands` | `component`, a component row; `object`, an object; `control_kind`, a `u8` (0 input, 1 button, 2 toggle, 3 slider, 4 select); `appearance`, a `u8` (0 platform, 1 custom); `input_kind`, a `u8` (0 text, 1 email, 2 password, 3 search, 4 tel, 5 url, 6 number for input; 0 otherwise); `maxlength`, a `u32` (>= 1 for input; 0 otherwise); `autofocus`, a yes or no; `autocomplete`, a `u8` (0..=11 for input, 0 otherwise); `return_key`, a `u8` (0..=6 for input, 0 otherwise) |
//! | `anchors` | `component`, a component row; `object`, an object; `name`, a string (`"--..."`) |
//! | `overlays` | `component`, a component row; `object`, an object; `anchor`, an object; `anchor_name`, a string; `placement`, a case of [overlay placement](#overlay-placement); `offset`, a `u32` (IEEE 754 single bits, finite); `flip`, a yes or no; `trap_focus`, a yes or no; `dismiss`, an optional handler row |
//! | `handlers` | `component`, a component row; `object`, an object; `event`, a string; `values`, a type row; `does`, a case of [does](#does); `arguments`, rows |
//! | `arguments` | `handler`, a handler row; `body`, code |
//! | `entries` | `starts`, a case of [place](#place); `on`, a case of [on](#on); `if_`, optional code; `frequency`, a case of [frequency](#frequency); `action`, an action row; `exits`, rows; `within`, an optional `i64` of milliseconds; `else_`, an optional action row; `answers`, an optional of: `send`, a string, then `answer`, an optional type row; `wait_reads`, rows of `entry_wait_reads`; `entry_surface`, a case of [entry surface](#entry-surface) |
//! | `exits` | `entry`, an entry row; `condition`, code |
//! | `entry_wait_reads` | `entry`, an entry row; `read`, a read row |
//! | `goal` (optional) | `event`, a string; `within_ms`, an `i64` of milliseconds |
//! | `externs` | `name`, a string; `params`, a type row; `place`, a case of [place](#place); `answer`, an optional type row; `source`, a yes or no; `by`, a case of [answered by](#answered-by) |
//! | `mutations` | `name`, a string; `ty`, a type row; `mode`, a case of [mode](#mode); `then`, an optional action row; `then_takes_value`, a yes or no; `else_action`, an optional action row; `else_takes_failure`, a yes or no; `refreshes`, rows |
//! | `refreshes` | `mutation`, a mutation row; `read`, a read row |
//! | `reads` | `name`, a string; `source`, an extern row; `arguments`, code; `when`, optional code; `position`, a `u32`; `transient`, a yes or no; `answer`, an optional type row; `retry`, an optional of: `max_attempts`, a `u8`, `base_ms`, an `i64`, `max_ms`, an `i64` |
//! | `prepared` | `read`, a read row |
//! | `resources` | `name`, a string; `ty`, a type row; `from`, a case of [place](#place); `host_sets`, a yes or no; `holder`, a yes or no |
//! | `facts` | `name`, a string; `ty`, a type row; `start`, a data pool entry; `holder`, a yes or no; `call`, an optional of: `library`, a string; `function`, a string; `params`, a type row; `arguments`, rows of the data pool |
//! | `tasks` | `name`, a string; `when`, code; `key`, optional code; `schedule`, a case of [schedule](#schedule); `action`, an action row; `phone`, a yes or no; `starts`, an optional entry row; `waits`, optional code |
//!
//! # The cases
//!
//! Each small enum's numbers, then what each case carries. A number no
//! case has is refused ([`BytesError::UnknownTag`], naming the table).
//!
//! ## Types
//!
//! 1 number, 2 boolean, 3 text, 4 duration, 5 moment: nothing more.
//! 6 enum: its values, rows. 7 shape: its fields, rows, then `label`, an optional string. 8 list: its item, a
//! type row. 9 optional: what it holds, a type row. 10 map: its key, then
//! its value, each a type row. 11 tagged enum: its variants, rows of `variants`.
//!
//! ## Rule kind
//!
//! 1 required: nothing more. 2 format: a case of [format](#format). 3 least,
//! 4 most: the number, a double.
//!
//! ## Format
//!
//! 1 email, 2 url, 3 tel.
//!
//! ## Home
//!
//! 1 client, 2 server, 3 either.
//!
//! ## Place
//!
//! 1 client, 2 server.
//!
//! ## Answered by
//!
//! 1 the app, 2 steps: nothing more. 3 a library: its path, a string. 4 a
//! backend function: its tool handle and function name, each a string.
//!
//! ## Mode
//!
//! 1 newest (`latest`), 2 queue, 3 parallel, 4 drop (default single-flight).
//!
//! ## Prop type
//!
//! 1 a value: its type row. 2 an action: its arguments' shape, a type row.
//!
//! ## When
//!
//! 1 when its inputs change, 2 every frame.
//!
//! ## Region kind
//!
//! 1 if, 2 hidden, 3 match, 4 for, 5 use, 6 children.
//!
//! ## Shows
//!
//! 1 an object: the object. 2 a component: its component row, then its
//! props, rows.
//!
//! ## Arm route
//!
//! 1 the scene file's, 2 created.
//!
//! ## A seat
//!
//! Not a case: `after`, an optional object; `order`, a `u32`.
//!
//! ## Element at
//!
//! 1 an arm: its arm row. 2 an instance: its holder, an object, then a
//! [seat](#a-seat). 3 under an element: its element row, then the
//! position, a `u32`.
//!
//! ## Engine value
//!
//! 1 a number: the bits of an IEEE 754 single, as a `u32`, whatever they
//! are (a number that is not finite is the loader's to refuse). 2 an
//! unsigned, 4 a color (0xAARRGGBB): a `u32`. 3 a yes or no. 5 a text,
//! 8 an asset by name: a string. 6 bytes: a `u32` length, then that many
//! bytes. 7 an object of the same element: its position, a `u32`.
//!
//! ## Value kind
//!
//! The numbers the views' bytes give a target's kind. 1 number, 2 size,
//! 3 unsigned, 4 yes or no, 5 color, 6 faded, 7 text, 8 a text's role,
//! 9 role, 10 enablable, 11 check state, 12 focus flags, 13 platform
//! opacity, 14 platform display, 15 weight, 16 line height, 17 share,
//! 18 size kind, 19 basis kind, 20 flex shrink, 21 flex basis length,
//! 22 limit kind, 23 inset kind, 28 fraction, 31 image asset, 32 video
//! asset, 33 playback rate, 34 flight key: nothing more. 24 points,
//! 25 percent: the side, a `u8`, then whether it is at least 0, a yes or
//! no. 26 a property's words: a case of [keywords](#keywords). 27 a face:
//! its table's position, a `u32`. 29 a gradient's stop: the stop's place
//! among those the engine draws, a `u32`, then whether it is the color of
//! the band after it, a yes or no. 30 a box shadow's part: 1 color,
//! 2 offsetX, 3 offsetY, 4 blur, 5 spread.
//!
//! ## Keywords
//!
//! 1 direction, 2 justify, 3 align, 4 align self, 5 text align, 6 visibility, 7 border style, 8 overflow, 9 text decoration, 10 text overflow, 11 white-space wrap, 12 white-space, 13 text transform.
//!
//! ## Arm prop fill
//!
//! 1 a value: code. 2 an action: a case of [does](#does), then the values
//! it hands ahead, rows.
//!
//! ## Does
//!
//! 1 one of its component's actions, 2 one of its component's action
//! props: each then the position, a `u16`.
//!
//! ## Fill
//!
//! 1 a value: code. 2 an action: its action row, then its leading
//! constants, rows of the data pool.
//!
//! ## Presentation
//!
//! 1 push, 2 sheet, 3 cover, 4 fade, 5 none, 6 custom.
//!
//! ## Detent
//!
//! 1 medium, 2 large, 5 fit content: nothing more. 3 points, 4 percent:
//! the number, a double.
//!
//! ## Swipe
//!
//! 1 not said, 2 none: nothing more. 3 a control: its id, a string, then its mode (1 content-left, 2 edge-left, 3 down).
//!
//! ## Swipe disabled
//!
//! 1 never, 2 always: nothing more. 3 bound: the binding row.
//!
//! ## Route surface
//!
//! 1 default, 2 web.
//!
//! ## Entry surface
//!
//! 1 client, 2 server, 3 web.
//!
//! ## Overlay placement
//!
//! 1 top, 2 top-start, 3 top-end, 4 bottom, 5 bottom-start, 6 bottom-end,
//! 7 left, 8 left-start, 9 left-end, 10 right, 11 right-start, 12 right-end.
//!
//! ## On
//!
//! 1 an event: its name, a string. 2 a fact becoming true, 3 a fact
//! becoming not true: the fact row. 4 a call through the API: nothing
//! more. 5 at rest: an optional task row, the task whose own row it is.
//!
//! ## Frequency
//!
//! 1 always, 2 once: nothing more. 3 every: an `i64` of milliseconds.
//!
//! ## Schedule
//!
//! 1 after: an `i64` of milliseconds. 2 after a moment: code. 3 every: an
//! `i64` of milliseconds. 4 on change: nothing more.
//!
//! # An instruction
//!
//! Its tag, one byte, then what it carries. "u16" is a position, a count
//! or a local, as the instruction says.
//!
//! | tag | instruction | then |
//! | --- | ----------- | ---- |
//! | 1 | `number` | a double |
//! | 2 | `bool` | a yes or no |
//! | 3 | `text` | a string |
//! | 4 | `none` | |
//! | 5 | `duration` | an `i64` |
//! | 6 | `moment` | an `i64` |
//! | 7 | `const` | a data pool entry |
//! | 8 | retired | read as an unknown tag |
//! | 9 | `some` | |
//! | 10 | `record` | a `u16` count |
//! | 11 | `list` | a `u16` count |
//! | 12 | `slot` | a slot row |
//! | 13 | `derive` | a derive row |
//! | 14 | `mutation` | a mutation row |
//! | 15 | `mutation_pending` | a mutation row |
//! | 16 | `mutation_failed` | a mutation row |
//! | 17 | `mutation_failure` | a mutation row, then a type row |
//! | 18 | `read_value` | a read row |
//! | 19 | `read_pending` | a read row |
//! | 20 | `read_failed` | a read row |
//! | 21 | `read_failure` | a read row, then a type row |
//! | 22 | `read_current` | a read row |
//! | 23 | `param` | a `u16` |
//! | 24 | `own` | a `u16` |
//! | 25 | `prop` | a `u16` |
//! | 26 | `local` | a `u16` |
//! | 27 | `set_local` | a `u16` |
//! | 28 | `field` | a `u16` |
//! | 29 | `item` | |
//! | 30 | `add` | |
//! | 31 | `subtract` | |
//! | 32 | `multiply` | |
//! | 33 | `divide` | |
//! | 34 | `remainder` | |
//! | 35 | `negate` | |
//! | 36 | `equal` | |
//! | 37 | `not_equal` | |
//! | 38 | `less` | |
//! | 39 | `less_or_equal` | |
//! | 40 | `greater` | |
//! | 41 | `greater_or_equal` | |
//! | 42 | `not` | |
//! | 43 | `concat` | |
//! | 44 | `jump` | a `u32` offset |
//! | 45 | `jump_if_false` | a `u32` offset |
//! | 46 | `jump_if_none` | a `u32` offset |
//! | 47 | `unwrap` | |
//! | 48 | `return` | |
//! | 49 | `map` | its item's local, a `u16`; then its length, a `u32` |
//! | 50 | `filter` | its item's local, a `u16`; then its length, a `u32` |
//! | 51 | `end_region` | |
//! | 52 | `call` | the built-in's number, a `u16` (table below) |
//! | 53 | `router` | one of the router's functions (table below) |
//! | 54 | `store_slot` | a slot row |
//! | 55 | `store_own` | a `u16` |
//! | 56 | `go` | a route row, then `replace`, a yes or no |
//! | 57 | `back` | |
//! | 58 | `dismiss` | |
//! | 59 | `exit` | |
//! | 60 | `answer` | |
//! | 61 | `send` | an extern row |
//! | 62 | `send_into` | an extern row, then a mutation row |
//! | 63 | `clear_mutation` | a mutation row |
//! | 64 | `refresh` | a read row |
//! | 65 | `call_prop` | a `u16` |
//! | 66 | `fire` | an object, then its trigger, a string |
//! | 67 | `now` | |
//! | 68 | `here` | |
//! | 69 | `clear` | |
//! | 70 | `resource` | a resource row |
//! | 71 | `resource_state` | a resource row, then a type row |
//! | 72 | `fact` | a fact row |
//! | 73 | `since` | |
//! | 74 | `since_fact` | which fact (table below) |
//! | 75 | `env` | which field of the environment (table below) |
//! | 76 | `valid` | a type row |
//! | 77 | `problem` | a field row |
//! | 78 | `haptic` | `has_intensity`, a yes or no |
//!
//! A built-in, by the number `call` carries: 0 `length`, 1 `abs`,
//! 2 `number_text`, 3 `parse_digits`, 4 `parse_int`, 5 `parse_number`, 6 `append`. The form carries the number as it is; a number no
//! built-in has is the loader's to refuse.
//!
//! The router's functions: 1 `router_new`; 2 `path`: a stack route row,
//! then its count, a `u16`; 3 `router_push`; 4 `router_back`;
//! 5 `router_empty`; 6 `router_replace`; 7 `router_go`; 8 `router_top`;
//! 9 `router_depth`; 10 `entry_id`; 11 `entry_route`; 12 `entry_param`: a
//! `u16`; 13 `router_open`; 14 `router_query`: a string; 15 `entry_presented`.
//!
//! Which fact `since` reads: 1 `here`, 2 `clear`: nothing more. 3 a host
//! fact: its fact row. 4 a derive marked as a fact: its derive row.
//!
//! The fields of the environment: 1 dark, 2 text size, 3 inset top,
//! 4 inset right, 5 inset bottom, 6 inset left, 7 width, 8 height; 9 to 19
//! the size of each of the phone's text styles, and 20 to 30 its weight,
//! each range in the styles' order: `large-title`, `title1`, `title2`,
//! `title3`, `headline`, `body`, `callout`, `subheadline`, `footnote`,
//! `caption1`, `caption2`; 31 platform controls; 32 locale; 33 platform;
//! 34 keyboard inset height; 35 bottom inset.
//!
//! # Bounds
//!
//! Each length is read, then checked against its bound
//! ([`BytesError::TooLong`]), then against the bytes left
//! ([`BytesError::Truncated`]), before anything is made for it. The bounds
//! are the loader's own, from [`crate::limits`], and never tighter than
//! what the loader admits, so every plan that loads encodes. A writer
//! refuses what a reader would, so whatever encodes decodes.
//!
//! | length | at most |
//! | ------ | ------- |
//! | each table, `strings`, `code`, `data` | `MAX_PLAN_SIZE` |
//! | a text of `strings`, in bytes | `MAX_VALUE_SIZE` |
//! | a text in a value, in bytes; a shape's fields; a list's items | `MAX_VALUE_SIZE` |
//! | a constant's bytes | `MAX_VALUE_SIZE` |
//! | a stack route's `fills` | `MAX_ROUTE_PARAMS` |
//!
//! Every row takes at least 4 bytes (each holds a row number), a type or
//! an instruction at least 1, a text at least 4, a value and a position at least 1, and
//! a length is refused as cut short when that many bytes for each item
//! would pass the bytes left.
//!
//! # Changing the form
//!
//! The form is written by hand here and in the files beside this one: each
//! row is taken apart with every field named, and each case goes to its
//! number by a `match` with no wildcard, so a field or a case another
//! change adds fails to compile in this folder until it is written here.
//! `README.md` in this folder says what to do then.

use core::fmt;

use crate::ids::{RowId, Rows};
use crate::instr::Code;
use crate::limits::MAX_PLAN_SIZE;
use crate::tables::Tables;

mod codes;
mod flow;
mod header;
mod instr;
mod known;
mod read;
mod scene;
mod tables;
pub mod value;
mod write;

pub use read::Reader;
pub use write::Writer;

/// The format version every plan's bytes carry in their header. It moves
/// whenever the bytes change, or a row may hold what the last version's
/// loader refuses. Version 17 added a slot's `persist`; version 18 an
/// arm's route, a region's seat and the four element tables; version 19
/// lets a created arm show a component on a `use`, `if` or `match` region
/// and adds use-site rows (`ArmRow::site`, `site_constants`, `site_targets`);
/// version 20 adds exit animations (`exit_animations`, `exit_objects`,
/// `exit_constants`, `exit_targets`); version 21 adds `faces` and
/// `face_slots` for command-route `ValueKind::Face` targets; version 22
/// replaces `EntryRow.goals` and `GoalRow` with a plan-level optional `goal`
/// (`PlanGoal`); version 23 adds command-route follow tables (`follows`,
/// `follow_parts`, `follow_constants`, `follow_targets`); version 24 adds
/// `RegionKind::Children` and `ArmRow::slot` for content passed into a
/// component's `slot` (UNIV-7598); version 25 adds command-route motion
/// tables (`motions`, `motion_parts`, `motion_constants`, `motion_targets`,
/// `motion_inputs`); version 26 adds `ValueKind::ImageAsset` (tag 31) for
/// command-route runtime `image <string>` bindings (UNIV-8019); version 27
/// adds `ValueKind::VideoAsset` (tag 32) and `ValueKind::PlaybackRate`
/// (tag 33) for reactive `video` bindings (UNIV-8051); version 28 extends
/// `IslandRow` with `control_kind` and `appearance` for `appearance="platform"|"custom"`
/// and `toggle`/`slider`/`select` controls (UNIV-7142, UNIV-7520, UNIV-7170);
/// version 29 adds `EntryRow.wait_reads` + `entry_wait_reads` (UNIV-6488),
/// `EnvField::Locale` (32) and `EnvField::Platform` (33), optional `label` on
/// shapes and fields (UNIV-7310), `MotionRow.triggers` + `motion_triggers`,
/// and `StackRouteRow.moveend`; version 30 folds scene metadata (`hearings`,
/// `assets`, and per-component `transitions`) into `plan.bin` and removes
/// `views.bin` (UNIV-8605); version 31 adds `StackRouteRow.surface`
/// (`RouteSurface`) and `EntryRow.entry_surface` (`EntrySurface`) (UNIV-8755);
/// version 32 adds `ValueKind::Filter(FilterPart)` (tag 34) for CSS `filter`
/// and `backdrop-filter` (`BoxFilter` `61006`); version 33 renames
/// `Presentation::Move` to `Presentation::Custom`, `StackRouteRow.moveend` to
/// `presentationend`, adds `StackRouteRow.timing`, `SwipeMode`,
/// `FollowRef::Presentation`, `ValueKind::FlightKey` (tag 35), typed
/// `PresentationTiming` on `ComponentTransition`, and the `shared_elements`
/// table for dynamic `shared-element=` keys; version 34 adds `Instr::Haptic`
/// (tag 78), `KeyFrameHaptic` (`60010`) motion parts, `LayoutCssStyle.hapticPrepare`
/// (`61114`), and the 4-field `Device` shape (`supportsHaptics`); version 35
/// adds `EnvField::KeyboardInsetHeight` (34), `EnvField::BottomInset` (35),
/// and `IslandRow.{autofocus, autocomplete, return_key}` for `<input>`;
/// version 36 adds `ComponentRow.system_bars` (`status_bar`, `home_bar`,
/// `root_color_scheme`, `root_backdrop_light`, `root_backdrop_dark`);
/// version 37 renames `Instr::Here`/`FactRef::Here` to `AppOpen` and adds
/// `TaskRow.{within, else_}` for finite owed task delivery; version 38 adds
/// `AnsweredBy::Function { tool, function }` (tag 4) for `W54`
/// `needs cloud, functions.<tool>.<fn>` externs; version 39 extends
/// `MutationRow` with `then_takes_value`, `else_action`, and
/// `else_takes_failure`, and adds `Builtin::{ParseDigits, ParseInt, ParseNumber}`;
/// version 40 adds `RouterOp::EntryPresented` (tag 15) for reactive
/// `e.presented` and generalizes `presentationend=` across all six
/// `presentation=` modes (UNIV-8989); version 41 adds `anchors` (`AnchorRow`)
/// and `overlays` (`OverlayRow`) tables for component-/row-scoped anchored
/// overlays alongside declarative control `focus=`/`blur=`; version 42 adds
/// `Mode::Drop` (tag 4) as the single-flight default mutation concurrency mode
/// alongside explicit `latest` (`Mode::Newest`, tag 1); version 43 adds
/// `Builtin::Append` (number 6), `TypeKind::TaggedEnum` (tag 11), and the
/// `variants` (`VariantRow`) and `variant_fields` (`VariantFieldRow`) tables
/// for associated-value enums; version 44 extends `ReadRow` with an optional
/// `retry` policy (`ReadRetry { max_attempts, base_ms, max_ms }`) for
/// declarative resource retries (`retry=backoff(...)`).
pub const PLAN_FORMAT_VERSION: u16 = 44;

/// The first four bytes of a plan.
pub const PLAN_MAGIC: [u8; 4] = *b"PRMP";

/// The magic and the format version: what a reader checks before it reads
/// anything else.
pub const PREFIX_LEN: usize = 6;

/// The most rows of one table, and the most entries of one pool: every
/// row and entry is at least one unit of a plan's size.
const MOST_ROWS: u32 = MAX_PLAN_SIZE;

/// The fewest bytes a row of a table takes: each holds a row number.
const ROW_BYTES: usize = 4;

/// The fewest bytes a type takes: its case's number.
const TYPE_BYTES: usize = 1;

/// The fewest bytes a text of the string pool takes: its length.
const TEXT_BYTES: usize = 4;

/// The reader and writer of a plan's bytes.
type R<'a> = PlanReader<'a>;
type ReadResult<T> = Result<T, ()>;
type W = Writer<BytesError>;

/// Internal compact-error plan decoder storing any [`BytesError`] out-of-line
/// so every internal `read_*` helper returns `Result<T, ()>` in registers
/// rather than copying a 24-byte `BytesError` across ~700 `?` sites.
pub(super) struct PlanReader<'a> {
    bytes: &'a [u8],
    err: Option<BytesError>,
}

impl<'a> PlanReader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, err: None }
    }

    pub(super) fn left(&self) -> usize {
        self.bytes.len()
    }

    #[cold]
    #[inline(never)]
    pub(super) fn fail<T>(&mut self, err: BytesError) -> ReadResult<T> {
        self.err = Some(err);
        Err(())
    }

    #[cold]
    #[inline(never)]
    fn fail_form<T>(&mut self, err: FormError) -> ReadResult<T> {
        self.err = Some(err.into());
        Err(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn unknown<T>(&mut self, table: TagTable, found: u8) -> ReadResult<T> {
        self.fail(BytesError::UnknownTag { table, found })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn take_err(self) -> BytesError {
        self.err.unwrap_or(BytesError::NotPlan)
    }

    #[inline(never)]
    pub(super) fn finish(mut self) -> Result<(), BytesError> {
        match read::raw_finish(self.bytes) {
            Ok(()) => Ok(()),
            Err(e) => {
                self.err = Some(e.into());
                Err(self.take_err())
            }
        }
    }

    #[inline(never)]
    pub(super) fn array4(&mut self) -> ReadResult<[u8; 4]> {
        let taken = match read::raw_take(&mut self.bytes, 4) {
            Ok(taken) => taken,
            Err(e) => return self.fail_form(e),
        };
        match <[u8; 4]>::try_from(taken) {
            Ok(arr) => Ok(arr),
            Err(_) => self.fail(BytesError::Truncated { needed: 4, left: 0 }),
        }
    }

    #[inline(never)]
    pub(super) fn u8(&mut self) -> ReadResult<u8> {
        match read::raw_u8(&mut self.bytes) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn u16(&mut self) -> ReadResult<u16> {
        match read::raw_u16(&mut self.bytes) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn u32(&mut self) -> ReadResult<u32> {
        match read::raw_u32(&mut self.bytes) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn i64(&mut self) -> ReadResult<i64> {
        match read::raw_i64(&mut self.bytes) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn float(&mut self) -> ReadResult<f64> {
        match read::raw_u64(&mut self.bytes) {
            Ok(bits) => Ok(f64::from_bits(bits)),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn flag(&mut self) -> ReadResult<bool> {
        match read::raw_flag(&mut self.bytes) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn len(&mut self, field: &'static str, most: u32, each: usize) -> ReadResult<usize> {
        match read::raw_len(&mut self.bytes, field, most, each) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn text(&mut self, field: &'static str, most: u32) -> ReadResult<String> {
        match read::raw_text(&mut self.bytes, field, most) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn bytes(&mut self, field: &'static str, most: u32) -> ReadResult<Vec<u8>> {
        match read::raw_bytes(&mut self.bytes, field, most) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline(never)]
    pub(super) fn value(&mut self) -> ReadResult<crate::value::Value> {
        match value::read_at_form(&mut self.bytes, 1) {
            Ok(v) => Ok(v),
            Err(e) => self.fail_form(e),
        }
    }

    #[inline]
    pub(super) fn tag<T>(&mut self, table: TagTable, parse: fn(u8) -> Option<T>) -> ReadResult<T> {
        let found = self.u8()?;
        match parse(found) {
            Some(v) => Ok(v),
            None => self.unknown(table, found),
        }
    }

    #[inline(never)]
    pub(super) fn optional_u32(&mut self) -> ReadResult<Option<u32>> {
        if self.flag()? {
            Ok(Some(self.u32()?))
        } else {
            Ok(None)
        }
    }

    pub(super) fn optional<T>(
        &mut self,
        inside: impl FnOnce(&mut Self) -> ReadResult<T>,
    ) -> ReadResult<Option<T>> {
        if self.flag()? {
            inside(self).map(Some)
        } else {
            Ok(None)
        }
    }

    pub(super) fn list<T>(
        &mut self,
        field: &'static str,
        most: u32,
        each: usize,
        mut item: impl FnMut(&mut Self) -> ReadResult<T>,
    ) -> ReadResult<Vec<T>> {
        let mut items = Vec::new();
        self.list_into(field, most, each, &mut items, |r| item(r))?;
        Ok(items)
    }

    pub(super) fn list_into<T>(
        &mut self,
        field: &'static str,
        most: u32,
        each: usize,
        out: &mut Vec<T>,
        mut item: impl FnMut(&mut Self) -> ReadResult<T>,
    ) -> ReadResult<()> {
        let length = self.len(field, most, each)?;
        out.reserve_exact(length.min(read::FIRST_ROOM));
        for _ in 0..length {
            out.push(item(self)?);
        }
        Ok(())
    }

    pub(super) fn rows_into<T>(
        &mut self,
        field: &'static str,
        out: &mut Vec<T>,
        item: fn(&mut Self) -> ReadResult<T>,
    ) -> ReadResult<()> {
        self.list_into(field, MOST_ROWS, ROW_BYTES, out, item)
    }
}

/// Why a part of the form did not read, or would not write: what the
/// reader, the writer and the value form give, before a format built on
/// them (a plan, `nux-wire`'s record) turns it into its own error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormError {
    /// The bytes ended first: `needed` more were wanted where `left` were.
    Truncated { needed: usize, left: usize },
    /// Bytes were left after the last field.
    Trailing { left: usize },
    /// A length past the form's bound for that field.
    TooLong { field: &'static str, length: u64, most: u32 },
    /// A value nested deeper than `MAX_VALUE_DEPTH`.
    TooDeep { most: u32 },
    /// A value's tag that no case has.
    UnknownValueTag { found: u8 },
    /// A yes or no, or an optional's mark, that is neither 0 nor 1.
    BadFlag { found: u8 },
    /// A text that is not UTF-8.
    BadText,
    /// A number whose bits are not a finite number.
    BadNumber { bits: u64 },
}

/// The table of numbers a number was read against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagTable {
    Value,
    PlanKind,
    TypeKind,
    RuleKind,
    Format,
    Home,
    Place,
    AnsweredBy,
    Mode,
    PropType,
    When,
    RegionKind,
    Shows,
    ArmRoute,
    ElementAt,
    EngineValue,
    FollowRef,
    MotionTarget,
    ValueKind,
    Keywords,
    ShadowPart,
    FilterPart,
    ArmPropFill,
    Does,
    Fill,
    Presentation,
    Detent,
    Swipe,
    SwipeMode,
    SwipeDisabled,
    On,
    Frequency,
    Schedule,
    FactRef,
    Instr,
    RouterOp,
    EnvField,
    SceneAsset,
    FlightSizeMode,
    TimingCurve,
    SharedElementTarget,
    SharedElementKey,
    RouteSurface,
    StatusBarAppearance,
    HomeBarAppearance,
    RootColorScheme,
    EntrySurface,
    OverlayPlacement,
}

/// Why bytes did not decode to a plan's tables, or tables did not encode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BytesError {
    /// The bytes do not start with [`PLAN_MAGIC`].
    NotPlan,
    /// The header names a format version this reader does not read.
    UnknownVersion { found: u16, known: u16 },
    /// The bytes ended first: `needed` more were wanted where `left` were.
    Truncated { needed: usize, left: usize },
    /// Bytes were left after the last pool.
    Trailing { left: usize },
    /// A length past the form's bound for that field.
    TooLong { field: &'static str, length: u64, most: u32 },
    /// A value nested deeper than `MAX_VALUE_DEPTH`.
    TooDeep { most: u32 },
    /// A number no case of `table` has.
    UnknownTag { table: TagTable, found: u8 },
    /// A yes or no, or an optional's mark, that is neither 0 nor 1.
    BadFlag { found: u8 },
    /// A text that is not UTF-8.
    BadText,
    /// A value's number whose bits are not a finite number.
    BadNumber { bits: u64 },
}

impl From<FormError> for BytesError {
    fn from(error: FormError) -> BytesError {
        match error {
            FormError::Truncated { needed, left } => BytesError::Truncated { needed, left },
            FormError::Trailing { left } => BytesError::Trailing { left },
            FormError::TooLong { field, length, most } => BytesError::TooLong { field, length, most },
            FormError::TooDeep { most } => BytesError::TooDeep { most },
            FormError::UnknownValueTag { found } => BytesError::UnknownTag {
                table: TagTable::Value,
                found,
            },
            FormError::BadFlag { found } => BytesError::BadFlag { found },
            FormError::BadText => BytesError::BadText,
            FormError::BadNumber { bits } => BytesError::BadNumber { bits },
        }
    }
}

impl fmt::Display for FormError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&BytesError::from(self.clone()), f)
    }
}

impl std::error::Error for FormError {}

impl fmt::Display for BytesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BytesError::NotPlan => write!(f, "not a plan's bytes: the magic is not PRMP"),
            BytesError::UnknownVersion { found, known } => write!(f, "plan format version {found}; this reader reads {known}"),
            BytesError::Truncated { needed, left } => write!(f, "cut short: {needed} bytes needed, {left} left"),
            BytesError::Trailing { left } => write!(f, "{left} bytes left after the last pool"),
            BytesError::TooLong { field, length, most } => write!(f, "{field}: length {length}, at most {most}"),
            BytesError::TooDeep { most } => write!(f, "a value nested deeper than {most}"),
            BytesError::UnknownTag { table, found } => write!(f, "{table:?}: no case numbered {found}"),
            BytesError::BadFlag { found } => write!(f, "a yes or no of {found}, not 0 or 1"),
            BytesError::BadText => write!(f, "a text that is not UTF-8"),
            BytesError::BadNumber { bits } => write!(f, "the bits {bits:#018x} are not a finite number"),
        }
    }
}

impl std::error::Error for BytesError {}

/// A plan's tables, as bytes at [`PLAN_FORMAT_VERSION`]. Any tables encode,
/// checked or not, as long as every length is inside its bound.
pub fn encode_plan(tables: &Tables) -> Result<Vec<u8>, BytesError> {
    let mut w = W::new();
    tables::write_plan(&mut w, tables)?;
    Ok(w.finish())
}

/// A plan's tables, from bytes. Load them with [`crate::Plan::load`] before
/// using them.
pub fn decode_plan(bytes: &[u8]) -> Result<Tables, BytesError> {
    let mut r = PlanReader::new(bytes);
    match tables::read_plan(&mut r) {
        Ok(tables) => r.finish().map(|()| tables),
        Err(()) => Err(r.take_err()),
    }
}

/// A row number: a `u32`.
fn write_id<I: RowId>(w: &mut W, id: I) {
    w.u32(id.number());
}

#[inline]
fn read_id<I: RowId>(r: &mut R<'_>) -> ReadResult<I> {
    Ok(I::from_number(r.u32()?))
}

#[inline]
fn read_opt_id<I: RowId>(r: &mut R<'_>) -> ReadResult<Option<I>> {
    Ok(r.optional_u32()?.map(I::from_number))
}

/// A range of rows: its first row, then how many.
#[inline(never)]
fn write_rows_raw(w: &mut W, start: u32, len: u32) {
    w.u32(start);
    w.u32(len);
}

#[inline]
fn write_rows<I: RowId>(w: &mut W, rows: Rows<I>) {
    write_rows_raw(w, rows.start, rows.len);
}

#[inline(never)]
fn read_rows_raw(r: &mut R<'_>) -> ReadResult<(u32, u32)> {
    let start = r.u32()?;
    let len = r.u32()?;
    Ok((start, len))
}

#[inline]
fn read_rows<I: RowId>(r: &mut R<'_>) -> ReadResult<Rows<I>> {
    let (start, len) = read_rows_raw(r)?;
    Ok(Rows::new(start, len))
}

/// A code body: its first instruction, how many, and its locals.
#[inline(never)]
fn write_code(w: &mut W, code: Code) {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let Code { start, len, locals } = code;
    w.u32(start);
    w.u32(len);
    w.u16(locals);
}

#[inline(never)]
fn read_code(r: &mut R<'_>) -> ReadResult<Code> {
    let start = r.u32()?;
    let len = r.u32()?;
    let locals = r.u16()?;
    Ok(Code { start, len, locals })
}
