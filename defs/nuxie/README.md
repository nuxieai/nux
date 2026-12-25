# Nuxie scene extensions

These definitions extend the ordinary RIV record stream. They are inputs to
`nux-codegen`, alongside the pinned upstream `dev/defs` directory. They do
not define a package/archive or duplicate the upstream definitions.

Type keys and property keys are independent namespaces. Allocate both from
60000–65535. The generator rejects upstream definitions that claim this band
(including alternate keys), other than properties a Nuxie `augments` file adds
to them (StateTransition.isHold, 60023; ArtboardComponentList.rowArtboardId,
60024, and isPageRows, 60026; TextValueRun.pressable, 60050;
StateMachineLayer.blendMode, 60052, mixValue, 60053, and mixInputId, 60054); it also rejects
owned keys outside the band, and duplicate definitions and keys.
Upstream has not reserved this band; a future overlap blocks adoption until
resolved explicitly.

- VideoAsset: type 60000; properties 60000–60002.
- Video: type 60001; properties 60003–60021.
- TextStyleDecoration: type 60002; property 60022.
- KeyedRowArtboard: type 60003; property 60025.
- SpringInterpolator: type 60004; properties 60029–60032 (60027–60028, its retired kind and strength, are never reused).
- PropertyTransition: type 60005; properties 60033–60037 and 60051.
- AnimationFollow: type 60006; properties 60038–60043.
- DragSource: type 60007; properties 60044–60047 and 60057–60059.
- ScriptInputImage: type 60008; property 60048.
- ScriptInputVideo: type 60009; property 60049.
- KeyFrameHaptic: type 60010 (extends upstream KeyFrame 29); properties 60055–60056.
- StateTransition (upstream type 65, augmented by `state_transition_hold.json`): property 60023.
- ArtboardComponentList (upstream type 559, augmented by `artboard_component_list_rows.json`): properties 60024 and 60026.
- TextValueRun (upstream type 135, augmented by `text_value_run_pressable.json`): property 60050.
- StateMachineLayer (upstream type 57, augmented by `state_machine_layer_mix.json`): properties 60052–60054.
- LayoutCssStyle: type 61000; properties 61000–61082, 61099–61100 and 61106–61114.
- BoxBorder: type 61001; properties 61083 and 61103.
- BoxGradient: type 61002; properties 61084–61095.
- BoxShadow: type 61003; property 61096.
- LiveStep: type 62001; properties 62006–62008 and 62030.
- LiveStepUnit: type 62002; properties 62009–62012, 62026 and 62029.
- LiveFlight: type 62003; properties 62031–62049.
- BoxPaint: type 61004; properties 61097–61098 and 61101–61102.
- TextStyleCssText: type 61005; properties 61104–61105.
- BoxFilter: type 61006; properties 61120–61135.
- ShaderDrawable: type 63000; properties 63000–63009.
- ShaderEffect: type 63001; properties 63010–63018.
- ShaderPaint: type 63002; properties 63020–63023.
- ShaderInputFloat: type 63003; property 63030.
- ShaderInputVec2: type 63004; properties 63031–63032.
- ShaderInputVec3: type 63005; properties 63033–63035.
- ShaderInputVec4: type 63006; properties 63036–63039.
- ShaderInputColor: type 63007; property 63040.
- ShaderInputBool: type 63008; property 63041.
- ShaderInputInt: type 63009; property 63042.
- ShaderInputImage: type 63010; property 63043.
- ShaderInputVideo: type 63011; property 63044.
- ShaderPass: type 63012; properties 63050–63053.
- Model3dAsset: type 63013; properties 63055–63056.
- Model3d: type 63014; properties 63060–63073.
- Scene3d: type 63100; properties 63100–63108.
- Scene3dEventSlot: type 63101; property 63110.
- ScriptInputModel3d: type 63102; property 63111.
- ScriptInputMaterial3d: type 63103; property 63112.

Types 61000–61099 and properties 61000–61999 are reserved for CSS layout,
box paint and CSS text (docs/CSS_LAYOUT.md); types 63000–63199 and properties
63000–63199 are reserved for declarative GPU shaders, native 3D models, and
procedural Luau 3D scenes; other definitions allocate outside those blocks.

The JSON files are authoritative for allocations and defaults. Generate the
schema with `cargo run -p nux-codegen -- --defs <upstream>/dev/defs --out crates/nux-schema/src/generated/schema.rs`.
The optional `--extensions` argument overrides this directory.

Loop, muted, paused and ended are bool fields. Volume, playbackRate, loopStart,
loopEnd, position, duration and state are number fields (`double` in the schema).
Duration, ended and state are read only; the schema has no read-only marker, so
the descriptions record this and Video refuses their setters. Autoplay retains
its uint starting attribute.

Video inherits the Image asset reference and component properties; VideoAsset
inherits DrawableAsset metadata and FileAsset loading, including ordinary
FileAssetContents records.

Qualification regeneration uses the repository Makefile upstream pin
`5892bb05be7ae966b751625b4ee12239e6860dc1`. The upstream sampler metadata
(keys 1073–1078) is present in that input and is retained by generation.

Video property 60013 stores an optional normalized caption track as JSON:
`{"version":1,"language":"en","cues":[{"start":0,"end":1,"text":"Hello"}]}`.
Times are seconds, starts inclusive and ends exclusive. Text is plain text;
source subtitle formats must be normalized before serialization. Unknown
versions, malformed cues, and oversized tracks fail scene validation.

Video loopStart (60014) and loopEnd (60015) are seconds. Zero loopEnd selects
the source duration; explicit ends are exclusive and clamped to duration.
Looping is enabled independently by property 60004. Invalid intervals reject
scene import; a start beyond the loaded duration fails playback admission.

TextStyleDecoration (60002) is a child of a TextStylePaint, as upstream's
TextStyleBackground is. Its `line` (60022) is a bit set: 1 draws an underline
and 2 a line-through on every run drawn with that style. Text adds one
rectangle per decorated run on each drawn line to the style's own glyph path,
so the lines share the glyphs' paint. Thickness and position come from the
run font's `post` underline and `OS/2` strikeout metrics, with a fallback of
0.06 em thick at 0.1 em below (underline) or 0.3 em above (line-through) the
baseline. Readers without the type skip the record and its typed property, and
draw the text undecorated.

An `augments` file adds properties to one upstream definition and nothing else:
it names the upstream file and carries only `properties`. Its keys stay in this
band, and its property names must be new across the target's whole hierarchy
(the target, its ancestors and every definition that extends it).
StateTransition's `isHold` (60023), from `state_transition_hold.json`, marks a
state hold (docs/live-moves.md, State holds). It is a bool on the wire, and
writers list it in the property ToC as a uint so readers without it skip it.
ArtboardComponentList's `rowArtboardId` (60024), from
`artboard_component_list_rows.json`, makes the list keyed: its rows are
instances of that artboard, named by the index in the file's artboards as
`ArtboardListMapRule.artboardId` names one, and a host driver mounts, removes
and moves them by key (docs/page-player.md, Host driver). An id that names
no artboard leaves the list keyed and empty: every mount is refused. It is a
uint, unset at -1 (the largest uint), not an upstream `Id`. Readers without it
skip it and see an empty list.

ArtboardComponentList's `isPageRows` (60026), from the same file, marks a
keyed list's rows as a page's rows. An unhosted root whose own artboard holds
a keyed list with the flag is a page (docs/page-player.md, Driver pages): a
host can put the list's rows to sleep and wake them by key, and the page's
content height is read from its top row. It counts only on a keyed list; on
a list that is not keyed it is ignored. A root that is already a page through
its `screens` list keeps that and ignores the flag, and with two flagged
lists the first in file order is the page's. Like `isHold`, it is a bool on
the wire, and writers list it in the property ToC as a uint so readers
without it skip it and see an ordinary keyed list.

TextValueRun's `pressable` (60050), from `text_value_run_pressable.json`,
makes a text run take presses with no listener object, as a box whose
`LayoutCssStyle` says `pressable` (61110) does: a bound state machine
instance derives a press group for the run on its glyphs' hit, and reports
a tap there by the run's name, not the text box's
(`crates/nux-runtime/src/mechanical_port/source/animation/press_group.rs`).
A run is the innermost pressable around its glyphs, so it takes a press
before the pressable boxes it is in. A batch writes it with a `Set`, which
rebuilds so bound machines derive their presses again; a run made by a batch
can be pressable, where a listener cannot be made. Like `isHold`, it is a
bool on the wire, and writers list it in the property ToC as a uint so
readers without it skip it and see a run heard only through a listener.

KeyedRowArtboard (60003), from `keyed_row_artboard.json`, is a child of a
keyed list and declares one more artboard its rows may be made from: its
`artboardId` (60025) names it by its index in the file's artboards, as
`rowArtboardId` does. The list's declared set is its `rowArtboardId` and each
child's `artboardId`; a host mounting a row names which of them the row is
made from (docs/page-player.md, Host driver), and a list with no children
makes every row from `rowArtboardId`. Under any parent other than an
ArtboardComponentList the record is refused at import. Upstream chooses a
row's artboard through `ArtboardListMapRule`, keyed by the item's view model;
a keyed list has no view models, so it declares the set instead. It is a
uint, unset at -1. Readers without the type skip the record and mount rows of
`rowArtboardId` only.

SpringInterpolator (60004), from `spring_interpolator.json`, is a keyframe
interpolator beside upstream's cubic and elastic ones: a key's
`interpolatorId` names it as it names an ElasticInterpolator, and anything
else that takes an interpolator takes it too. It holds one of two forms of
a damped spring. The duration form is its `bounce` (60029), from -1 to 1 with
0 for no overshoot: it fills its segment and lands on the next key's value at
the segment's end, the segment being the whole time the spring takes. A
bounce b gives a damping ratio of 1 − b for b ≥ 0, and 1/(1 + b) below 0.
The physics form is its `stiffness` (60030), `damping` (60031) and `mass`
(60032), and a stiffness above 0
selects it: it plays in real time from its key, and from its rest time holds
the next key's value until the segment ends. The rest time is
`nux_runtime::spring_interpolator::rest_time`, so the compiler can refuse a
gap shorter than it by the same number. A key reads its segment's length for
the physics form; where an interpolator is used without one (a state
transition, a converter), the physics form takes its rest time as the
segment. The formulas are in the property descriptions and in
`crates/nux-runtime/src/spring_interpolator.rs`; all are worked in 64-bit
floats. Upstream has no spring: its elastic ring halves every tenth of the
segment whatever it is asked, and its only other route is a
ScriptedInterpolator, which needs scripting in the build. Readers without
the type skip the record, and the key plays linearly. Its first shape, a
`kind` (60027) and a `strength` (60028), is retired before release with no
reader kept, and the two keys are never reused.

PropertyTransition (60005), from `property_transition.json`, is a component
under the object whose property it eases (any component: a layout box, its
CSS record, a solid color). It names the parent's number or color property
by `propertyKey` (60033), and gives a `duration` (60034) and a `delay`
(60035) in seconds, a curve by `interpolatorId` (60036, a keyframe
interpolator of the artboard as a key names one; unset or anything else is
linear), `reducible` (60037), and an optional `endEvent` (60051) reported when the transition settles (and no other running transition on the same target shares that `endEvent`). A host driver's `set_number` or `set_color`
of that property then starts a CSS transition (CSS Transitions 1, section
3) in place of writing at once; `docs/page-player.md`, Host driver, has the
rules. A SpringInterpolator in its physics form runs for its own rest time,
not the `duration`. `reducible` makes the write land at once while the host asks for
reduced motion (`nux_player_set_reduce_motion`); the compiler sets it for
properties that move or resize an element. The record attaches to its
parent without joining its children, so a parent that is not a container
takes it. Readers without the type skip the record, and every write lands at
once.

AnimationFollow (60006), from `animation_follow.json`, links a
`LinearAnimation` to a live position source (a `ScrollConstraint` for scroll,
or a `DragSource` for drag) over a range in points or as a fraction of the
source's travel. Active only on CSS-mode content: a file not in CSS mode keeps
the record and it does nothing. In a scene file, the record attaches to the
artboard (`parentId = 0`) without joining layout children; the artboard
collects its follow links at setup, resolves `animationId` (60038) and
`sourceId` (60039), and owns one `LinearAnimationInstance` per link, seeking
it from the source after the advancing-component loop and before the update
pass. On the command route, it is a definition part (`Part::Follow`) directly
under its `LinearAnimation` definition with `axis` (60040), `rangeUnit`
(60041), `rangeStart` (60042) and `rangeEnd` (60043), started by `PlayFollow`
and rebound by `BindSource`. Readers without the type skip the record.

DragSource (60007), from `drag_source.json`, is a component under the
`LayoutComponent` a pointer drag moves. Active only on CSS-mode content: a
file not in CSS mode keeps the record and it does nothing. It holds `axis`
(60044: 0 for y, 1 for x), `armedPositive` (60045: +x right on x, +y down on
y), `armedNegative` (60046: -x left on x, -y up on y) and `travel` (60047:
declared travel in points for fraction-unit follow ranges, 0 when none).
While held, the parent box follows the finger 1:1 up to 64 points and 0.2x
past that as a presented translate without mutating the box's authored `x`/`y`.
Lifting at or past 64 points in an armed direction reports a swipe for the
parent box and direction; release, cancel and exit return to rest via the
box's `PropertyTransition` on `x` or `y` (or at once with none). As a follow
source, `DragSource` reports its live presented displacement on its active
axis during both drag and spring-back, `Unconstrained` on the other axis, and
`Absent` when collapsed, leaving or dropped. Readers without the type skip the
record.

ScriptInputImage (60008), from `script_input_image.json`, and ScriptInputVideo
(60009), from `script_input_video.json`, extend `CustomProperty` and attach as
children of a scripted object like the upstream `ScriptInput*` kinds.
ScriptInputImage's `assetId` (60048) names an `ImageAsset` of the file; hydration
writes the same picture userdata `context:image` returns into `self[name]` (or
`nil` when unset or undecoded). ScriptInputVideo's `assetId` (60049) names a
`VideoAsset` of the file; while live on an artboard instance, the input owns a
hidden `Video` occurrence (`drawnByScript = true`, bound to the asset, with the
owning scripted object registered as its script reader) and writes the same video
userdata `context:video` returns into `self[name]`. On the command route, both
are created under a `ScriptedDrawable` with `assetId` given by asset name, and a
mid-life `Set` of `assetId` swaps the image or replaces the hidden `Video` as a
`SetClass::Value` write with no rebuild. Readers without the types skip the
records.

The CSS layout, box paint and text records (LayoutCssStyle, BoxBorder,
BoxGradient, BoxShadow, BoxPaint, TextStyleCssText)
are specified in [docs/CSS_LAYOUT.md](../../docs/CSS_LAYOUT.md): their
encodings, what is refused at load, and how the runtime uses them.

Types 62000–62009 and properties 62000–62099 are reserved for live moves.
LiveStep is attached to the page root, LiveStepUnit to a LiveStep, and
LiveFlight to the Screen artboard that holds the step's flight timeline.
Progress, path offsets, fade, the four corners and the shadow controls are
keyable doubles. Type 62000 and properties 62000–62005 and 62013–62025
belonged to the retired LiveSlot and are never reused: published files still
carry them (docs/live-moves.md, Files of the retired slot shape).

Each matched element carries a nonzero `flightKey` (61108) on its
LayoutCssStyle, unique on its Screen; each flying copy has a LiveFlight with a
nonzero `key` unique among that Screen's LiveFlight records. A step unit's
`outgoingUnitKey` and `incomingUnitKey` name the two elements' flight keys,
and its `outgoingFlightKey` and `incomingFlightKey` two different LiveFlight
records, or one record twice when the unit sets `transfers`: one instance, one
flight. Import refuses a duplicate flight key or LiveFlight key on one Screen.
A reader without LiveFlight or `flightKey` skips both, as it skips any record
or property whose keys the file lists, so it draws the Screens as authored and refuses
every step.

Scene3d (63100), from `scene3d.json`, extends `Drawable` and hosts a procedural
Luau 3D scene backed by a `ScriptAsset` (`scriptAssetId`, 63100), simulation
controls (`paused` 63101, `timeScale` 63102, `reduceMotionPolicy` 63108), and
rendering controls (`environmentPreset` 63103, `exposure` 63104, `toneMapping`
63105, `shadowMode` 63106, `resolutionScale` 63107). Scene3dEventSlot (63101),
from `scene3d_event_slot.json`, extends `Component` under a `Scene3d` node and
declares an outbound event port by inherited `Component.name` (4) and
`payloadKind` (63110: 0 = None, 1 = Number, 2 = Bool, 3 = String).
ScriptInputModel3d (63102), from `script_input_model3d.json`, and
ScriptInputMaterial3d (63103), from `script_input_material3d.json`, extend
`CustomProperty` alongside `ScriptInputImage`/`ScriptInputVideo` and bind a
`Model3dAsset` (`assetId` 63111) or `Material3D` `ShaderAsset` (`assetId` 63112)
onto `self[name]` of their owning `Scene3d` or scripted object. Readers without
these types skip the records.
