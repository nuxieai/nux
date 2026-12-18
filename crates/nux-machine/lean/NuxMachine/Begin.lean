import NuxMachine.Step

/-!
Starting a record and goals, written from section 6 of
`specs/experience-machine.md`: the person's counts for each entry, `begin`,
which decides whether a trigger starts a record, `noted`, which takes a
record's `shown` and `ended` notes into the counts, and `goal`, which says
which open goal windows are met or have closed and the next moment to look
again. Each is a function of its inputs; the counts change only in what
`begin` returns when it starts something, in `noted` and in `goal`.

**`begin`, in section 6's order** (the Rust's `begin`): the counts are this
plan's and name the entry; the trigger is the entry's `on` and this side
starts it; what this side knows holds at `now` (`Known.holds`); the fields fit the entry's action (`Plan.admit`); the `if` is
true, read with what this side knows; the frequency allows it (`once`: never
started; `every d`: `now` at or past the last start plus `d`); no record of
any entry of the program is open (provisional choice 4: one record of a
program at a time); and, for an entry whose `do` needs
a client and has no `within`, `here` and then `clear` are true. Anything
else declines with its reason and returns no counts, so a declined trigger
counts nothing (`Props.begin_declined_unchanged`). A start is one call: it
returns the record with the counts, the record made with what the host
knows, or, when its derives trip on that, already ended in the fault with
the counts seeing it start and end (`Props.forStart_ended_or_fresh`).

**Where the documents are silent, decided here and in the Rust alike.**

- A window is open at moments before its close, the moment it opened plus
  its duration (saturating, as every sum of moments does). At its close or
  later it has closed and its condition is not read: "at or past the
  deadline" in run or owe.
- A window met is counted, and stays until its close, when it is reported
  closed with whether it was counted. A counted window is never met again
  (`Props.counted_never_met`).
- `begin` marks the entry open and counts nothing (`opened`); a start is
  counted when the host takes its `started` note (`noted`), once for each
  record opened (`said`). A start that faulted as its record was made is the
  one `begin` counts itself. `noted` takes a note only while a record of the
  entry is open: `started` counts the start and opens the `after entry`
  windows; the first `shown` sets the moment first shown and opens the
  `after shown` windows; `ended` marks no record open. It returns new
  counts only when they change. A start whose step ended it `unstarted` is
  taken in by `unstarted`: no record open, nothing counted.
- At rest (`beginAtRest`, with the host's own `Marks`) it picks the
  side's `on rest` entry itself: it reads every task that starts through
  an entry of its side on a fresh record; one whose `when` holds and whose
  mark is false rises. Among the risen, in task row order, it starts
  through the first whose entry's limit allows a start (`pick`). Every
  judged mark is set to what was read, but a risen task of its own `once`
  entry that did not start this record and whose entry still allows a
  start keeps false. When none rises it declines `rest`; when some rose
  and none may start, the first such entry's limit; and the host keeps the
  marks `rested` gives. The marks are the host's own, beside the counts
  and never in them; `begin` offered `rest` declines `notItsTrigger`.
- A condition that trips, or gives other than a boolean, is a fault: an
  `if` that does declines the start (`ifTrips`), and a goal's makes `goal`
  report the fault and change nothing, never part of a pass.
- The counts keep the latest moment a change to them was made at (`now`), so
  they load on their own as a record does.

**Not in the model.** The Rust's limits (the counts' bounds and the budget)
and its check that what the host hands in is known well (`Known::holds`):
the cases stay inside the one and never fail the other.
-/

namespace NuxMachine

/-- One person's counts for one entry. -/
structure EntryCounts where
  starts : Nat
  lastStart : Option Int
  firstShown : Option Int
  «open» : Bool
  /-- The open record's `started` note has been taken: its start is
  counted. -/
  said : Bool

/-- One person's counts for every entry of a plan, and the latest moment a
change to them was made at. -/
structure Counts where
  plan : UInt64
  now : Option Int
  entries : List EntryCounts

/-- No start yet for any entry. -/
def Counts.new (p : Plan) : Counts :=
  ⟨p.name, none, p.entries.toList.map (fun _ => ⟨0, none, none, false, false⟩)⟩

/-- A host's own task marks, one per task row: whether its `when` held
when this host last judged it at rest. Kept beside the counts, never
sent. -/
structure Marks where
  held : List Bool
  deriving BEq

/-- No task judged: every mark false, as on a new device. -/
def Marks.new (p : Plan) : Marks :=
  ⟨p.tasks.toList.map fun _ => false⟩

/-- Marks fit their plan: one per task row. -/
def Marks.holds (p : Plan) (m : Marks) : Bool :=
  m.held.length == p.tasks.size

/-- A trigger as it arrives: an event by name with its fields, a host fact
with its new value, an API request with its fields, or what a side knows
changed with no record open (`rest`). -/
inductive Trigger where
  | event (name : String) (fields : List Value)
  | fact (fact : Nat) (value : Bool)
  | api (fields : List Value)
  | rest

def Trigger.fields : Trigger → List Value
  | .event _ fields | .api fields => fields
  | .fact .. | .rest => []

/-- Why `begin` started nothing. -/
inductive Declined where
  | counts | notItsTrigger | otherSide | known | fields | «if» | ifTrips | once | tooSoon | «open»
  | notHere | notClear | full | unmade | rest

def Declined.name : Declined → String
  | .counts => "counts"
  | .notItsTrigger => "not_its_trigger"
  | .otherSide => "other_side"
  | .known => "known"
  | .fields => "fields"
  | .«if» => "if"
  | .ifTrips => "if_trips"
  | .once => "once"
  | .tooSoon => "too_soon"
  | .«open» => "open"
  | .notHere => "not_here"
  | .notClear => "not_clear"
  | .full => "full"
  | .unmade => "unmade"
  | .rest => "rest"

def Side.place : Side → Place
  | .client => .client
  | .server => .server

def Place.same : Place → Place → Bool
  | .client, .client | .server, .server => true
  | _, _ => false

/-- The later clock of the two. -/
def later (clock : Option Int) (now : Int) : Option Int :=
  some ((clock.map (max now)).getD now)

/-- Whether what a host hands `begin` holds at `now`, as the record a start
makes will hold it (the Rust's `Known::holds`): one state per resource and
one value per fact; each fits its row; a resource has changed unless it is
loading or open, and an open one never has, and a fact that never changed holds its starting value (`here` and
`clear` start false); a fact's moments go together; and no moment is later
than `now`. The Rust's size limit on what is known is not modelled. -/
def Known.holds (k : Known) (p : Plan) (now : Int) : Bool :=
  let byNow := fun (m : Option Int) => m.all (· ≤ now)
  let resource := fun ((r, row) : ResourceKnown × ResourceRow) =>
    (match r.state with
      | .ready v => p.fits v row.ty
      | _ => true) &&
    (match r.state with | .«open» => r.changed.isNone | .loading => true | _ => r.changed.isSome) &&
    byNow r.changed
  let fact := fun ((f, row) : FactKnown × FactRow) =>
    (f.changed.isSome || p.data[row.start]? == some f.value) &&
    p.fits f.value row.ty && factHolds (p.isBoolean row.ty) f.value f.changed f.becameTrue && byNow f.changed
  let core := fun (c : FactKnown) =>
    (match c.value with | .bool _ => true | _ => false) &&
    (c.changed.isSome || c.value == .bool false) &&
    factHolds true c.value c.changed c.becameTrue && byNow c.changed
  k.resources.length == p.resources.size && k.facts.length == p.facts.size &&
    (k.resources.zip p.resources.toList).all resource && (k.facts.zip p.facts.toList).all fact &&
    core k.here && core k.clear

/-- Whether the trigger is the entry's `on`. -/
def Plan.isOn (p : Plan) (on : On) : Trigger → Bool
  | .event name _ => match on with
    | .event s => p.strings[s]? == some name
    | _ => false
  | .fact f true => match on with
    | .becomes g => f == g
    | _ => false
  | .fact f false => match on with
    | .becomesNot g => f == g
    | _ => false
  | .api _ => match on with
    | .api => true
    | _ => false
  | .rest => false

/-- The counts once a start of `entry` is made at `now`: the entry open,
nothing counted (the Rust's `opened`). -/
def Counts.opened (c : Counts) (entry : Nat) (now : Int) : Counts :=
  match c.entries[entry]? with
  | none => { c with now := later c.now now }
  | some e => { c with now := later c.now now, entries := c.entries.set entry { e with «open» := true, said := false } }

/-- The open record's start counted at `now` (the Rust's `counted`): one
more start, the last at `now`, nothing shown yet, and its note taken. -/
def Counts.counted (c : Counts) (_p : Plan) (entry : Nat) (now : Int) : Counts :=
  match c.entries[entry]? with
  | none => c
  | some e =>
    let e' := { e with starts := e.starts + 1, lastStart := some now, firstShown := none, said := true }
    { c with now := later c.now now, entries := c.entries.set entry e' }

/-- A start, all at once: the `start` event, the record it is for, the
counts after, and the effects of a start that faulted (none when the record
has not started and takes the event next). -/
structure Begun where
  event : Event
  record : Record
  counts : Counts
  effects : List Effect
  /-- A join of what was offered: the copy, its event an `arrive`. -/
  joined : Bool := false

/-- What a client's host was offered of this Experience: a copy of the
server's record, whether this client already ended that Client
Experience, and the saved values given beside the copy, each with the
moment it changed, which a join's `arrive` carries. -/
structure Offered where
  record : Record
  endedHere : Bool
  given : List GivenValue := []

/-- The record a `start` is for, made with what its host knows at `now` and
the answers it holds for reads (`Record.make`), with no effects. When its derives trip it is the record's
first fault (section 15): the record, made without its derives, starts and
ends at once in the fault, with that step's effects, as a `start` step whose
derives trip when worked out again. When even its slots' starting values
trip there is no record. -/
def Record.forStart (p : Plan) (id : Nat) (known : Known) (held : List HeldAnswer) (entry : Nat) (side : Side)
    (now : Int) : Except Trip (Record × List Effect) :=
  match Record.make p id known held now with
  | .ok r => pure (r, [])
  | .error _ => do
    let slots ← startSlots p
    let r : Record :=
      { plan := p.name, version := p.version, id := id, generation := 0, counter := 0,
        entry := none, slots := slots, derives := [], presented := [], firstShown := none, ended := none,
        sends := [], marks := [], seen := [], stamps := List.replicate p.derives.size none,
        horizon := none, now := some now, wake := none, known := known,
        owed := {}, tasks := List.replicate p.tasks.size {} }
    let s := (Stepping.begin now side r).note .started
    let s := { s with record := { s.record with entry := some entry } }
    let s := s.finish (.fault .actionCheck)
    pure (s.record, s.effects.toList)

/-- For an entry whose `do` needs a client and has no `within`: `here` is
true and then `clear` is. -/
def hereAndClear (known : Known) (needsClient within : Bool) : Except Declined Unit := do
  if needsClient && !within then
    if known.here.value != .bool true then throw .notHere
    if known.clear.value != .bool true then throw .notClear

/-- A join: the offered copy, its owed entry's values this trigger's
fields, its event an `arrive` at the copy's generation carrying what this
host holds of its own (`holdersItems` over `known`) and the values given
beside the copy (`Offered.given`), the counts unchanged. `here` and
`clear` are asked as for a start. The values given never decline it: the
`arrive` lays those that fit and holds the rest (`givenKept`). -/
def join (p : Plan) (c : Counts) (known : Known) (row : EntryRow) (trigger : Trigger) (side : Side)
    (now : Int) (offered : Offered) : Except Declined Begun := do
  hereAndClear known (p.needsClient row.action) row.within.isSome
  let r := offered.record
  let owed := { r.owed with entry := r.owed.entry.map fun e => { e with args := trigger.fields } }
  let record := { r with owed }
  pure { event := ⟨now, side, p.name, record.generation, .arrive (holdersItems p known) offered.given⟩, record, counts := c, effects := [],
         joined := true }

/-- Whether an entry's frequency allows a start, by its counts at `now`
(the Rust's `limit`). -/
def limit (frequency : Frequency) (e : EntryCounts) (now : Int) : Except Declined Unit :=
  match frequency with
  | .always => pure ()
  | .once => if e.starts != 0 then throw .once else pure ()
  | .every ms =>
    match e.lastStart with
    | some last => if now < saturateI64 (last + ms) then throw .tooSoon else pure ()
    | none => pure ()

/-- Whether `entry` is an `on rest` entry `side` starts. -/
def Plan.restsOn (p : Plan) (entry : Nat) (side : Side) : Bool :=
  (p.entries[entry]?).any fun row => (row.on matches .rest _) && row.starts.same side.place

/-- Every task that starts through an `on rest` entry of `side`, its `when`
read on `r`, a record no step has run: whether it holds, and `none` for
every other task. Nothing when a `when` trips or gives other than a
boolean. -/
def judged (p : Plan) (r : Record) (side : Side) (now : Int) : Option (List (Option Bool)) :=
  let env : Env := ⟨now, r.known⟩
  p.tasks.toList.mapM fun row =>
    if (p.judgedOn row).any (·.same side.place) then
      match evaluate p row.«when» (r.state.reads env) none with
      | .ok ⟨.bool b, _, _, _, _⟩ => some (some b)
      | _ => none
    else some none

/-- The entry a judging at rest starts through, and the marks after it
(the Rust's `pick`): among the tasks that rose (`when` holds, mark
false), in task row order, the first whose entry's limit allows a start;
none rose, `rest`; some rose and none may start, the first such entry's
reason. Every judged mark is set to what was read, but a risen task of its
own `once` entry that is not the one picked and whose entry still allows a
start keeps false. Working choice (a) lives here. -/
def pick (p : Plan) (c : Counts) (m : Marks) (judged : List (Option Bool)) (now : Int) :
    Except Declined Nat × Marks :=
  let allows := fun (entry : Nat) => match p.entries[entry]?, c.entries[entry]? with
    | some row, some e => limit row.frequency e now
    | _, _ => (throw Declined.counts : Except Declined Unit)
  let risen := fun (i : Nat) => judged[i]?.join == some true && !(m.held[i]?.getD true)
  let found := (List.range p.tasks.size).zip p.tasks.toList |>.foldl (init := (none, none))
    fun (acc : Option Nat × Option Declined) (i, row) =>
      match acc.1, row.starts with
      | some _, _ => acc
      | none, some entry =>
        if !risen i then acc else
        match allows entry with
        | .ok () => (some entry, acc.2)
        | .error why => (none, acc.2 <|> some why)
      | none, none => acc
  let picked : Except Declined Nat := match found with
    | (some entry, _) => .ok entry
    | (none, some why) => .error why
    | (none, none) => .error .rest
  let held := ((List.range m.held.length).zip (m.held.zip judged)).map fun (i, mark, holds) =>
    match holds with
    | none => mark
    | some holds =>
      let waits := risen i && ((p.tasks[i]? >>= p.ownRow i).any fun own =>
        (match picked with | .ok e => e != own | .error _ => true) && (allows own matches .ok _))
      holds && !waits
  (picked, ⟨held⟩)

/-- Section 6's `begin` for one entry: a `start` for a new record with id
`id`, the record, and the counts after it, a join of what was offered
(`out`), or why it started nothing. A start whose record faulted is counted
as started and ended. The `rest` trigger is `beginAtRest`'s: here it
declines `notItsTrigger`. `held` is what the host already holds for reads,
which the record starts with; a badly formed one declines `known`, and a
join takes none. -/
def begin (p : Plan) (c : Counts) (known : Known) (held : List HeldAnswer) (entry : Nat) (trigger : Trigger)
    (side : Side) (now : Int) (id : Nat) (out : Option Offered := none) : Except Declined Begun := do
  let some row := p.entries[entry]? | throw .counts
  let some e := c.entries[entry]? | throw .counts
  if c.plan != p.name || c.entries.length != p.entries.size then throw .counts
  if !p.isOn row.on trigger then throw .notItsTrigger
  if !row.starts.same side.place then throw .otherSide
  if !known.holds p now || !heldHolds p held then throw .known
  -- On the server what only her device knows is open from the record's
  -- start, as the server's side of an `arrive` leaves it.
  let known := known.startedOn p side
  let some params := p.params? row.action | throw .fields
  if !p.admit trigger.fields params then throw .fields
  match row.«if» with
  | none => pure ()
  | some code =>
    match evaluate p code { world := some ⟨now, known, []⟩ } none with
    | .ok out =>
      match out.value with
      | .bool true => pure ()
      | .bool false => throw .«if»
      | _ => throw .ifTrips
    | .error _ => throw .ifTrips
  -- Working choice 6: a join reads the `if` too.
  match out with
  | some offered =>
    if offered.record.plan == p.name && offered.record.entry == some entry && !offered.endedHere then
      return (← join p c known row trigger side now offered)
  | none => pure ()
  limit row.frequency e now
  if c.entries.any (·.«open») then throw .«open»
  hereAndClear known (p.needsClient row.action) row.within.isSome
  let event : Event := ⟨now, side, p.name, 0, .start entry trigger.fields⟩
  let (record, effects) ← (Record.forStart p id known held entry side now).mapError fun _ => Declined.unmade
  let opened := c.opened entry now
  -- A start that faulted as its record was made is the one `begin` counts
  -- itself: its `started` and `ended` notes are among its effects.
  let counts := if record.ended.isNone then opened else
    let after := opened.counted p entry now
    match after.entries[entry]? with
    | some e' => { after with entries := after.entries.set entry { e' with «open» := false, said := false } }
    | none => after
  pure { event, record, effects, counts }

/-- Section 6's `begin` at rest, with the host's own task marks: what is
known changed on `side` with no record open, and the side's `on rest`
entry is picked here (`pick`). A `start` with no fields of the picked
entry, its record and the counts with it open, and the marks the host
keeps; a join of what was offered, with the marks as they were; otherwise
why it started nothing. `held` is as for `begin`: the record a start at rest
makes starts with it, and its tasks are judged on it. -/
def beginAtRest (p : Plan) (c : Counts) (m : Marks) (known : Known) (held : List HeldAnswer) (side : Side)
    (now : Int) (id : Nat) (out : Option Offered := none) : Except Declined (Begun × Marks) := do
  if c.plan != p.name || c.entries.length != p.entries.size || !m.holds p then throw .counts
  if !(List.range p.entries.size).any (p.restsOn · side) then throw .notItsTrigger
  if !known.holds p now || !heldHolds p held then throw .known
  let known := known.startedOn p side
  -- A join of the side's record at rest, whichever of its `on rest`
  -- entries started it.
  match out with
  | some offered =>
    if offered.record.plan == p.name && !offered.endedHere then
      if let some entry := offered.record.entry then
        if p.restsOn entry side then
          if let some row := p.entries[entry]? then
            return ((← join p c known row .rest side now offered), m)
  | none => pure ()
  if c.entries.any (·.«open») then throw .«open»
  let record ← (Record.make p id known held now).mapError fun _ => Declined.unmade
  let some judgedNow := judged p record side now | throw .unmade
  let (picked, after) := pick p c m judgedNow now
  let entry ← picked
  let event : Event := ⟨now, side, p.name, 0, .start entry []⟩
  pure ({ event, record, effects := [], counts := c.opened entry now }, after)

/-- A record's note taken into the counts of its entry, while a record of
it is open: `started` counts the start, once for each record opened; the
first `shown`, after the start was counted, sets the moment first shown
and opens the `after shown` windows; `ended` marks none open. -/
def noted (p : Plan) (c : Counts) (entry : Nat) (kind : NoteKind) (now : Int) : Option Counts :=
  match c.entries[entry]? with
  | none => none
  | some e =>
    if !e.«open» || c.plan != p.name then none else
    match kind with
    | .started => if e.said then none else some (c.counted p entry now)
    | .shown =>
      if e.firstShown.isSome || !e.said then none else
      some { c with now := later c.now now,
                    entries := c.entries.set entry { e with firstShown := some now } }
    | .ended =>
      let e' := { e with «open» := false, said := false }
      some { c with now := later c.now now, entries := c.entries.set entry e' }

/-- The counts after a start's step ended its record `unstarted`: no record
of `entry` open, nothing counted. Nothing when none is open. -/
def unstarted (p : Plan) (c : Counts) (entry : Nat) : Option Counts :=
  match c.entries[entry]? with
  | none => none
  | some e =>
    if !e.«open» || c.plan != p.name then none else
    some { c with entries := c.entries.set entry { e with «open» := false, said := false } }

/-- The host's marks after the tasks that start through an `on rest` entry
of `side` were judged at rest and started nothing (`beginAtRest` declined
`rest`, `once` or `tooSoon`): each judged mark set to what was read. The counts
are read, not changed. Nothing when nothing changed, the counts are
another plan's or say a record is open, the marks do not fit the plan,
what is known does not hold at `now`, what is held is not well formed, or a
`when` trips. `held` is what the host handed the `beginAtRest` that
declined. -/
def rested (p : Plan) (c : Counts) (m : Marks) (known : Known) (held : List HeldAnswer) (side : Side) (now : Int) :
    Option Marks :=
  if c.plan != p.name || c.entries.any (·.«open») || !m.holds p || !known.holds p now || !heldHolds p held then
    none else do
  let r ← (Record.make p 0 known held now).toOption
  let judgedNow ← judged p r side now
  let after : Marks := ⟨(m.held.zip judgedNow).map fun (mark, holds) => holds.getD mark⟩
  if after == m then none else some after

/-- The server's record of a start a client made and forwarded, with the
counts after it and the effects of the step that settles it (working choice
12, amended). The start is counted through the client's `started` note it
stands for (`opened`, then `noted`), so that note heard again is taken
already. A start at rest whose note the client has not made (`unsaid`) is
not counted here: the counts mark its record open, the record carries
`unsaid`, and the start is counted when the copy that runs the first task's
action makes the note (`sayStarted`), once. The record has the
entry set, its `do` owed with `fields` from `now`, is open, and numbers from
after the client's `started` note. Then the server runs on it, at `now`, the
step an `opened` runs (`step`), and its notes are taken into the counts as
a host takes them (`noted`). It refuses (`record.mismatch`) counts that are
not this plan's or say a record is open, an entry the plan lacks or a client does not start,
`unsaid` on a start that is not at rest, what is known that does not hold at `now`, and fields its action does not take;
a start whose derives trip is refused in `action.check`. It does not read
the frequency rule or the `if`. The Rust's bounds on the counts are not
modelled. -/
def Record.forwarded (p : Plan) (c : Counts) (id : Nat) (known : Known) (entry : Nat) (fields : List Value)
    (unsaid : Bool) (now : Int) : Except FaultCode (Record × Counts × List Effect) := do
  if c.plan != p.name || c.entries.length != p.entries.size then throw .recordMismatch
  let some row := p.entries[entry]? | throw .recordMismatch
  let some _ := c.entries[entry]? | throw .recordMismatch
  if !row.starts.same .client then throw .recordMismatch
  if unsaid && !(row.on matches .rest _) then throw .recordMismatch
  -- One Experience is open at a time on the server's counts too, as
  -- `begin` declines `open`.
  if c.entries.any (·.«open») then throw .recordMismatch
  if !known.holds p now then throw .recordMismatch
  let some params := p.params? row.action | throw .recordMismatch
  if !p.admit fields params then throw .recordMismatch
  -- A forwarded start is handed no held answers.
  let r ← (Record.make p id (known.startedOn p .server) [] now).mapError fun _ => FaultCode.actionCheck
  let r := { r with entry := some entry, counter := 1, unsaid, owed := { entry := some ⟨fields, now⟩ }, «open» := true }
  let (r, effects) := step p r { now, side := .server, plan := p.name, generation := r.generation, kind := .opened }
  let opened := c.opened entry now
  -- The client's `started` note when it made it; a step's task that makes
  -- it gives it with the step's notes.
  let after := if unsaid then opened else (noted p opened entry .started now).getD opened
  let after := effects.foldl (init := after) fun after effect =>
    match effect with
    | .note kind .. => (noted p after entry kind now).getD after
    | _ => after
  pure (r, after, effects)

/-- The host's side of `begin`: the counts it keeps after offering a
trigger. -/
def offer (p : Plan) (c : Counts) (known : Known) (held : List HeldAnswer) (entry : Nat) (trigger : Trigger)
    (side : Side) (now : Int) (id : Nat) : Counts :=
  match begin p c known held entry trigger side now id with
  | .ok b => b.counts
  | .error _ => c

end NuxMachine
