import NuxMachine.Eval

/-!
An action as one transaction (section 4, step 4): reads see the values from
before the action; each store is held, and a slot stored twice trips; each
request is collected in the order written. At the end the held stores must
fit their slots' types, then land together, and every derive is recomputed
in row order. A trip anywhere lands nothing and requests nothing.

A send's arguments must fit its declaration's parameters, checked with the
stores; nothing lands otherwise.

Each request is resolved here into a `Ready` (`prepare`), holding all that
applying it needs, so the step's applying of it cannot fail: nothing can
fail after the commit.

A send into a mutation, or `none` assigned to one, changes what the derives
and exit conditions read. The commit reads the mutations as the requests
leave them (`whatIf`, each send made under a stand-in id); the step applies
the requests, with their sends' ids, after the commit, and leaves the same.
A `refresh` owes the read a newer answer, which the commit reads as the
step will leave it.

Each read's `when` and arguments are worked out in every pass over the
derives, at the read's place among them, so what a read is (`pending`,
`current`, `failed`) is worked out from its facts and its arguments as the
values are, wherever it is read.

Also the root state at the start (each slot's starting value, then every
derive), and the entry's exit conditions, which the step checks. Every
recompute after `now` is set stamps the derives marked as facts.
-/

namespace NuxMachine

/-- The fixed list of fault codes (`nux-machine`'s `FaultCode`). The model
raises `record.mismatch`, `record.full` and `action.check`. -/
inductive FaultCode where
  | planUnreadable | planNeeds | recordMismatch | recordFull | actionCheck
  | engineFailed | engineDeadline | firstFrameDeadline

def FaultCode.name : FaultCode → String
  | .planUnreadable => "plan.unreadable"
  | .planNeeds => "plan.needs"
  | .recordMismatch => "record.mismatch"
  | .recordFull => "record.full"
  | .actionCheck => "action.check"
  | .engineFailed => "engine.failed"
  | .engineDeadline => "engine.deadline"
  | .firstFrameDeadline => "first_frame.deadline"

/-- How many routes may be presented at once, as `nux-plan`'s
`MAX_PRESENTED` says, and in a plan with a router the most entries its
stack may hold as a commit leaves it. A limit the model keeps, as it keeps
`maxOut`: a walk reaches it with a task that presents on every beat. -/
def maxPresented : Nat := 32

/-- `now` and what is known, as a step has them. -/
structure Env where
  now : Int
  known : Known

/-- The root slots, the derives worked out from them with each one's mark,
the moment each derive marked as a fact last became true (`stamps`, one per
derive row), and the earliest moment a derive's comparison changes by time
alone (`horizon`). The stamps are here so that they roll back with a
transaction that trips. -/
structure State where
  slots : List Value
  derives : List Value
  marks : List (Option Mark) := []
  /-- What each derive read of what is known, worked out with it. -/
  seen : List Seen := []
  stamps : List (Option Int) := []
  horizon : Option Int := none
  /-- The mutations as the body reads them. -/
  mutations : List MutationRecord := []
  /-- The reads of sources as the body reads them (`asks`, since `reads`
  names what a body reads over a state). -/
  asks : List ReadRecord := []
  /-- Each read's arguments as the last pass worked them out, `none` while
  its `when` is false. -/
  asking : List (Option Value) := []

/-- What a body reads over a state. -/
def State.reads (st : State) (env : Env) (params : List Value := []) : Reads :=
  { slots := st.slots, derives := st.derives, marks := st.marks, seen := st.seen, params,
    mutations := st.mutations, asks := st.asks, asking := st.asking,
    world := some ⟨env.now, env.known, st.stamps⟩ }

/-- A read's `when` and, while it holds, its arguments, over what a pass
has worked out so far: `none` while the `when` is false. The arguments are
a record that fits the source's parameters; anything else, or a `when` that
gives other than a boolean, trips. Also the earliest moment either changes
by time alone, and what the two read of what is known. -/
def askingOf (p : Plan) (reads : Reads) (row : ReadRow) : Except Trip (Option Value × Option Int × Seen) := do
  let (holds, hWhen, sWhen) ← match row.«when» with
    | none => pure (true, none, ({} : Seen))
    | some c => do
      let out ← evaluate p c reads none
      match out.value with
      | .bool b => pure (b, out.horizon, out.seen)
      | _ => throw "a read's when that is not a boolean"
  if !holds then return (none, hWhen, sWhen)
  let out ← evaluate p row.arguments reads none
  match out.value, p.externs[row.source]? with
  | .record fields, some source =>
    if p.fitsShape fields source.params then pure (some (.record fields), earliest hWhen out.horizon, sWhen.join out.seen)
    else throw "a read's arguments that do not fit its source"
  | _, _ => throw "a read's arguments that do not fit its source"

/-- One read's answer a host already holds as it starts a record (the
Rust's `HeldAnswer`): the read's row and the value. -/
structure HeldAnswer where
  read : Nat
  value : Value

/-- Whether what a host holds for reads is well formed for the plan, as the
Rust's `Held::holds` judges it: each read one the plan has, named once.
The Rust's size rule on each value is not modelled. -/
def heldHolds (p : Plan) (held : List HeldAnswer) : Bool :=
  held.all (·.read < p.reads.size) && (held.map (·.read)).eraseDups.length == held.length

/-- Read `q`'s held answer, as a new record is made, lands for `args`, the
arguments the pass worked out for it, through `ReadRecord.landed`: the
answer when it fits the read's answer type, else the `shape` failure. A
read whose `when` is false (`args` none) takes none. -/
def landHeld (p : Plan) (held : List HeldAnswer) (q : Nat) (args : Option Value) (asks : List ReadRecord) :
    List ReadRecord :=
  match args, held.find? (·.read == q) with
  | some a, some h =>
    let fits := (p.readAnswer? q).any (p.fits h.value ·)
    asks.modify q fun x => x.landed (some a) (if fits then .ok h.value else .error Failure.shape)
  | _, _ => asks

/-- Every derive, in row order, and each read's `when` and arguments at its
place among them (`ReadRow.position`). A derive reads the slots, only the
derives before it and only the reads before it; a read's `when` and
arguments the same. A derive's value must fit its type. With `stamp`, a
derive marked as a fact is stamped: an open one (it read an open resource
or an open derive) has no moment, whatever its value; one true that was
not true before became true at `now`; one true before too that was open
then and has no moment became true at the latest moment of what it read,
or at `now` when it read nothing that changed; any other true one with no
moment became true at `now`. The derives after it read that moment.
Without it (loading a record, or one never stepped) the stamps are read as
they are. With `held`, a new record's held answers: each lands on its read
as soon as the read's arguments are worked out (`landHeld`), so the derives
after it read it in the same pass. -/
def recompute (p : Plan) (env : Env) (st : State) (stamp : Bool) (held : List HeldAnswer := []) :
    Except Trip State := do
  let rows := p.reads.toList
  let (done, marks, seen, stamps, asking, _, horizon, asks) ← (List.range (p.derives.size + 1)).foldlM
    (init := (([] : List Value), ([] : List (Option Mark)), ([] : List Seen), st.stamps,
      ([] : List (Option Value)), ([] : List Seen), (none : Option Int), st.asks))
    fun (done, marks, seen, stamps, asking, askingSeen, horizon, asks) i => do
      let world : World := ⟨env.now, env.known, stamps⟩
      let readsAt : List ReadRecord → List (Option Value) → List Seen → Reads := fun asks asking askingSeen =>
        { slots := st.slots, derives := done, marks := marks, seen := seen, mutations := st.mutations,
          asks := asks, asking := asking, askingSeen := askingSeen, world := some world }
      -- The reads placed before this derive.
      let (asking, askingSeen, horizon, asks) ← ((rows.drop asking.length).takeWhile (·.position ≤ i)).foldlM
        (init := (asking, askingSeen, horizon, asks)) fun (asking, askingSeen, horizon, asks) row => do
          let (args, h, s) ← askingOf p (readsAt asks asking askingSeen) row
          pure (asking ++ [args], askingSeen ++ [s], earliest horizon h, landHeld p held asking.length args asks)
      match p.derives[i]? with
      | none => pure (done, marks, seen, stamps, asking, askingSeen, horizon, asks)
      | some row =>
        let out ← evaluate p row.body (readsAt asks asking askingSeen) none
        if !p.fits out.value row.ty then throw "a derive that does not fit its type"
        let isTrue := out.value == .bool true
        let before := st.derives[i]? == some (.bool true)
        let wasOpen := ((st.seen[i]?).map (·.«open»)).getD false
        let kept := (stamps[i]?).join
        let stamps :=
          if !(stamp && row.fact) then stamps
          else if out.seen.«open» then stamps.set i none
          else if isTrue && before && wasOpen && kept.isNone then stamps.set i (some (out.seen.latest.getD env.now))
          else if isTrue && (!before || kept.isNone) then stamps.set i (some env.now)
          else stamps
        pure (done ++ [out.value], marks ++ [out.mark], seen ++ [out.seen], stamps, asking, askingSeen,
          earliest horizon out.horizon, asks)
  pure { st with derives := done, marks, seen, stamps, asking, horizon, asks }

/-- The slots a new record starts with: each slot's starting value, which
reads nothing. -/
def startSlots (p : Plan) : Except Trip (List Value) :=
  p.slots.toList.mapM fun row => do
    let out ← evaluate p row.start {} none
    if p.fits out.value row.ty then pure out.value else throw "a starting value that does not fit its slot"

/-- Where an action's arguments come from. -/
inductive Args where
  /-- Given, as a `start`'s trigger fields are, or as the root action a
  `scene` reaches is given its arguments. -/
  | values (vs : List Value)

/-- The action's arguments, checked against its parameters. An action whose
parameter shape is missing takes none, as in the Rust. In a plan with a
router, the door: every entry they bring in has an id the router has given
out (`Router.givenOut`). -/
def arguments (p : Plan) (env : Env) (st : State) (action : Nat) :
    Args → Except Trip (List Value)
  | .values vs =>
    let params := (p.params? action).getD []
    if !p.admit vs params then throw "bad arguments"
    else if !Router.givenOut p (p.router >>= (st.slots[·]?)) vs params then throw "bad arguments"
    else pure vs

/-- A request checked and resolved inside the transaction: a `go` with its
route's presentation, a send with its declaration's place (and, into a
mutation, the mutation's mode). Applying one cannot fail. -/
inductive Ready where
  | go (route : Nat) (replace : Bool) (presentation : Presentation)
  | back
  | dismiss (reason : Option String)
  | exit
  | answer (fields : List Value)
  | send (ext : Nat) (place : Place) (fields : List Value)
  | sendInto (ext m : Nat) (mode : Mode) (place : Place) (args : List Value)
  | clearMutation (m : Nat)
  | refresh (q : Nat)

def Ready.isExit : Ready → Bool
  | .exit => true
  | _ => false

/-- The values an answer arrives as at its caller (`Plan.answerParts?`). -/
def Ready.answered : Ready → Option (List Value)
  | .answer fields => some fields
  | _ => none

/-- Resolve one request: a `go`'s route exists; a told send names a
declaration with no answer type and its fields fit; a send into a mutation
names a declaration whose answer is the mutation's type, with arguments
that fit; an answer is admitted as a reply of `answer`, the answer type of
the record's entry, is. -/
def prepare (p : Plan) (answer : Option Nat) : Request → Except Trip Ready
  | .go route replace =>
    match p.routes[route]? with
    | some row => pure (.go route replace row.presentation)
    | none => throw s!"no route {route}"
  | .back => pure .back
  | .dismiss reason => pure (.dismiss reason)
  | .exit => pure .exit
  -- Admitted as the reply its caller receives is (`check`, step 1).
  | .answer value =>
    match answer with
    | some answer =>
      match p.answerParts? answer value with
      | some parts => if p.admitAs parts answer then pure (.answer parts) else throw "an answer that does not fit"
      | none => throw "an answer that does not fit"
    | none => throw "an answer with no answer type"
  | .send ext fields =>
    match p.externs[ext]? with
    | some row => if row.answer.isNone && p.fitsShape fields row.params then pure (.send ext row.place fields)
      else throw "a told send that does not fit"
    | none => throw s!"no extern {ext}"
  | .sendInto ext m args =>
    match p.mutations[m]? with
    | none => throw s!"no mutation {m}"
    | some target =>
      match p.externs[ext]? with
      | some row =>
        if (p.sentAnswer? ext target.ty).isSome && p.fitsShape args row.params then
          pure (.sendInto ext m target.mode row.place args)
        else throw "a send into a mutation that does not fit"
      | none => throw "a send into a mutation that does not fit"
  | .clearMutation m => if m < p.mutations.size then pure (.clearMutation m) else throw s!"no mutation {m}"
  | .refresh q => if q < p.reads.size then pure (.refresh q) else throw s!"no read {q}"

/-- The id a send made inside a transaction stands under while what it
leaves is read. -/
def standIn : Id := ⟨0, 0, 0⟩

/-- How many sends into mutations a record may hold out or waiting, as
`nux-plan`'s `MAX_OUT` says. The one limit the model keeps: a walk reaches
it with sends that are never answered. -/
def maxOut : Nat := 32

/-- How many sends into mutations are out or waiting. -/
def held (ms : List MutationRecord) : Nat := ms.foldl (fun n x => n + x.out.length + x.waiting.length) 0

/-- What the sends into mutations and the `none`s assigned leave, applied in
order, for the derives and exit conditions to read. More than `maxOut` out
or waiting at any point trips. -/
def whatIf (mutations : List MutationRecord) (ready : List Ready) : Except Trip (List MutationRecord) :=
  ready.foldlM (init := mutations) fun ms r => do
    let ms := match r with
      | .sendInto ext m mode _ _ =>
        ms.modify m fun x => x.send mode ext (if x.makesNow mode then some standIn else none) []
      | .clearMutation m =>
        ms.modify m fun x => let x := x.clear; ((x.advance standIn).map (·.2)).getD x
      | _ => ms
    if held ms > maxOut then throw "more sends into mutations out or waiting than the limit" else pure ms

/-- Run an action as one transaction: the state after it, and its requests
in order, each resolved. The state's mutations are as the requests leave
them (`whatIf`), and each refreshed read owes a newer answer; the step
keeps neither: it applies the requests. `answer` is the answer type of the
record's entry; an action answers at most once. `server` is whether it runs
on the server. On a trip nothing lands. -/
def transact (p : Plan) (env : Env) (st : State) (action : Nat) (args : Args) (answer : Option Nat := none)
    (server : Bool := false) : Except Trip (State × List Ready) := do
  let some row := p.actions[action]? | throw s!"no action {action}"
  let args ← arguments p env st action args
  let out ← evaluate p row.body (st.reads env args) (some { action })
  let held := out.held.getD { action }
  -- The commit: every held value fits its slot, and only then lands.
  for (slot, v) in held.stores do
    let some slotRow := p.slots[slot]? | throw s!"no slot {slot}"
    if !p.fits v slotRow.ty || slot ≥ st.slots.length then throw "a store that does not fit its slot"
  let ready ← held.requests.toList.mapM (prepare p answer)
  if (ready.filterMap Ready.answered).length > 1 then throw "an action that answers twice"
  -- A store to the router's slot is settled against the stack it holds
  -- (`Router.settle`), so an id is never used for a second visit; then it
  -- holds at most `maxPresented` entries, is a stack the record may hold
  -- (`Router.holds`) and, on the server, holds none it did not have, as a
  -- `go` trips there. Checked here, before the kept line, as the Rust's
  -- commit checks it with the store.
  let slots ← held.stores.foldlM (init := st.slots) fun slots (slot, v) => do
    let before := (st.slots[slot]?).getD .none
    let v ← if p.router == some slot then Router.settle before v else pure v
    if p.router == some slot then
      if !(Router.count v ≤ maxPresented && Router.holds v) then throw "a stack the record may not hold"
      if server && Router.grew before v then throw "a stack the server grew"
    pure (slots.set slot v)
  -- The record as it will be is whole. Every router value a store keeps in
  -- a slot that can keep one (`Plan.keptSlot`, the Rust's
  -- `Plan::kept_slots`) is a stack. Every entry such a store keeps outside a
  -- router value has an id below the router's next id as the commit leaves
  -- it (the settled stack's, when the router is stored). One at or past it,
  -- an entry of a `push` no action stored, moves the router's next id past
  -- the largest such id, so no later entry on the stack takes it, and the
  -- router's slot is written with it, though the action does not store it.
  -- Two such entries may hold the same id: an id is one entry's only on the
  -- stack, and `Router.settle` compares the whole entry.
  -- The commit may write the next id where the body may not store the
  -- router (`server`, or an action the plan does not mark as needing a
  -- client): that rule is about showing a page, and the counter shows
  -- nothing.
  let slots ← match p.router with
    | none => pure slots
    | some router => do
      let next := (Router.parts ((slots[router]?).getD .none)).map (·.2)
      let marks := p.keptMarks
      let given ← held.stores.foldlM (init := next) fun given (slot, v) => do
        if p.keptSlot marks slot then
          let some slotRow := p.slots[slot]? | throw s!"no slot {slot}"
          match p.largestKept v slotRow.ty, given with
          | some largest, some n => pure (some (if largest ≥ n then largest + 1 else n))
          | _, _ => throw "a kept router that is no stack, or no next id"
        else pure given
      match next, given with
      | some n, some g => pure (if g > n then slots.modify router (Router.moveNext · g) else slots)
      | _, _ => pure slots
  let mutations ← whatIf st.mutations ready
  -- A refresh owes the read a newer answer before the derives and the
  -- exit conditions read it, as the step does after the commit.
  let asks := ready.foldl (fun asks r => match r with
    | .refresh q => asks.modify q ReadRecord.refreshed
    | _ => asks) st.asks
  let st ← recompute p env { st with slots, mutations, asks } true
  pure (st, ready)

/-- Whether one of the entry's exit conditions holds over the state: the
first that gives `true` ends the check. An entry the plan does not have is a
record that does not match it; a condition that trips or gives something
other than a boolean is a tripped check. Also the earliest moment a
condition looked at changes by time alone. -/
def exitHolds (p : Plan) (env : Env) (st : State) (entry : Nat) :
    Except FaultCode (Bool × Option Int) := do
  let some exits := p.exitsOf? entry | throw .recordMismatch
  let reads := st.reads env
  exits.foldlM (init := (false, none)) fun (found, horizon) row =>
    if found then pure (true, horizon) else
    match evaluate p row.condition reads none with
    | .ok ⟨.bool b, _, _, h, _⟩ => pure (b, earliest horizon h)
    | _ => throw .actionCheck

end NuxMachine
