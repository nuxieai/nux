import NuxMachine.Plan
import NuxMachine.Arith
import NuxMachine.Known
import NuxMachine.Address
import NuxMachine.Rules

/-!
The evaluator: the plan's stack machine as a total function.

It returns a value or a trip. A trip is any failed check (an operand of the
wrong kind, an `unwrap` of nothing, an index that is not there, a jump that
is not forward inside its body or region, a store or request where none is
allowed). Which check tripped is kept only as a message: what the step does
with a trip is the same for all of them.

**What the model leaves out.** The Rust bounds every evaluation and every
step: a work budget, a memory meter, the size rule on values, the stack
depth, the number of locals, how deeply regions nest, the number of requests
and how deep the presented stack can go. The model reproduces none of these,
here or in the step, but one: how many sends into mutations may be out
(`maxOut`), which a walk reaches with sends never answered. The difference test keeps its cases far inside them, so
the Rust never trips a limit on a case and the two can be compared.

**Time.** Every value on the stack and in a local is an `Entry`: the value
and its mark, for a time worked out from `now`, which says what it is at
every `now` (`Known.lean`). A derive's value keeps its mark. Storing, passing as an
argument, putting in a record or list, or sending drops it; the loader
refuses a plan that drops it in a derive or a condition, where a horizon is
needed, so on a loaded plan that happens only in an action or an argument,
whose values are read once. Comparing a marked value with an unmarked one
records when its answer will change; the earliest such moment of one
evaluation is its horizon, returned with its value. `marksOf` is the one
rule for what else may be done with a marked value.

Termination: jumps only go forward and a region lies inside its body, so a
body of `n` instructions runs at most `n` of them before it ends, and each
region pass at most its own length. The evaluator takes the body's length as
fuel, spends one unit per instruction and hands what is left to each region
pass, so it never runs out on a body it can finish. Running out is a trip.
-/

namespace NuxMachine

/-- A request an action makes, collected in order and applied after it lands. -/
inductive Request where
  | go (route : Nat) (replace : Bool)
  | back
  | dismiss (reason : Option String)
  | exit
  /-- End a call's record with this value, its answer: a value of the
  entry's answer type, checked when the action lands. -/
  | answer (value : Value)
  /-- Write a told send of declaration `ext` with these fields. -/
  | send (ext : Nat) (fields : List Value)
  /-- Send these arguments to an extern whose answer lands in mutation `m`. -/
  | sendInto (ext m : Nat) (args : List Value)
  /-- Assign `none` to mutation `m`. -/
  | clearMutation (m : Nat)
  /-- Let read `q`'s newest ask go. -/
  | refresh (q : Nat)

/-- An id made from the record's id, its generation and a number from its
counter: a note's, a call's or a told send's. -/
structure Id where
  record : Nat
  generation : Nat
  counter : Nat
  deriving BEq

/-- Why a send into a mutation got no answer: its code's word, one of the
five failure codes, a short word for the program and a sentence for the
person. -/
structure Failure where
  code : String
  reason : String
  message : String

/-- The failure as a record of the `Failure` shape `ty`: its code's word,
a value of the shape's first field's enum, then its two texts. -/
def Failure.value (p : Plan) (f : Failure) (ty : Nat) : Option Value :=
  if p.isFailure ty then some (.record [.text f.code, .text f.reason, .text f.message]) else none

/-- The failure a read takes for an answer that is not of its answer type:
the code `shape` (the Rust's `Failure::shape`). -/
def Failure.shape : Failure :=
  ⟨"shape", "shape", "The answer is not of the type it is read as."⟩

/-- Whether this failure code is eligible for declarative resource retry:
`offline`, `timeout`, and `error` retry; `refused` and `shape` are terminal. -/
def Failure.isRetryable (f : Failure) : Bool :=
  f.code == "offline" || f.code == "timeout" || f.code == "error"

/-- A send into a mutation that has been made: its call's id and extern. -/
structure Out where
  id : Id
  ext : Nat

/-- A send into a `queue` mutation waiting its turn. -/
structure Waiting where
  ext : Nat
  args : List Value

/-- A mutation in the record: what last landed (a record of its type), the
latest send's failure, the sends out in the order made, and a `queue`'s
sends waiting their turn. -/
structure MutationRecord where
  value : Option Value := none
  failure : Option Failure := none
  out : List Out := []
  waiting : List Waiting := []

namespace MutationRecord

/-- Whether a send into it is out or waits its turn. -/
def pending (r : MutationRecord) : Bool := !r.out.isEmpty || !r.waiting.isEmpty

/-- Whether a send into it now is made at once: always for `newest` and
`parallel`, and only while not pending for `drop` and `queue`. -/
def makesNow (r : MutationRecord) (mode : Mode) : Bool :=
  match mode with
  | .newest | .parallel => true
  | .drop | .queue => !r.pending

/-- Whether its next waiting send is made now: nothing is out and one waits. -/
def nextReady (r : MutationRecord) : Bool := r.out.isEmpty && !r.waiting.isEmpty

/-- A send of `ext` into it: made under `id` (the newest replacing a send
out), ignored when `drop` is already pending, or waiting its turn under
`queue`. Accepted sends clear any prior failure. -/
def send (r : MutationRecord) (mode : Mode) (ext : Nat) (id : Option Id) (args : List Value) : MutationRecord :=
  match mode, id with
  | .drop, none => r
  | .newest, some id => { r with failure := none, out := [⟨id, ext⟩] }
  | _, some id => { r with failure := none, out := r.out ++ [⟨id, ext⟩] }
  | _, none => { r with failure := none, waiting := r.waiting ++ [⟨ext, args⟩] }

/-- `none` assigned: value and failure cleared, the sends out let go. The
sends waiting stay. -/
def clear (r : MutationRecord) : MutationRecord := { r with value := none, failure := none, out := [] }

/-- The next waiting send made under `id`, when `nextReady`: the send, and
the mutation after. -/
def advance (r : MutationRecord) (id : Id) : Option (Waiting × MutationRecord) :=
  if r.nextReady then
    match r.waiting with
    | w :: rest => some (w, { r with out := r.out ++ [⟨id, w.ext⟩], waiting := rest })
    | [] => none
  else none

end MutationRecord

/-- A read's facts in the record: its latest answer (a record of its
source's answer type) and the arguments it answers, its latest failure and
the arguments it failed for, the ask out and its arguments, and whether a
refresh is owed or out. What the read is (pending, current, failed) is
never kept: it is worked out from these and its arguments as they are
(`status`). -/
structure ReadRecord where
  value : Option Value := none
  answers : Option Value := none
  failure : Option Failure := none
  failedFor : Option Value := none
  out : Option Id := none
  outFor : Option Value := none
  refresh : Bool := false
  retryAttempts : Nat := 0
  retryAt : Option Int := none
  retryFor : Option Value := none

/-- What a read is, worked out from its facts and its arguments as they
are. -/
structure ReadStatus where
  pending : Bool := false
  current : Bool := false
  failed : Bool := false

namespace ReadRecord

/-- Whether any retry state field is populated. -/
def hasRetryState (r : ReadRecord) : Bool :=
  r.retryAttempts > 0 || r.retryAt.isSome || r.retryFor.isSome

/-- Clear all retry state for this read. -/
def clearRetry (r : ReadRecord) : ReadRecord :=
  { r with retryAttempts := 0, retryAt := none, retryFor := none }

/-- What it is for its arguments as they are, `none` while its `when` is
false (then it is none of the three). Current: the latest answer answers
these arguments and no later failure is for them; a refresh leaves it so.
Failed: the latest failure is for these arguments and no refresh or retry
cycle is active. Pending: a refresh is owed, a retry cycle is active for
these arguments, or there is neither an answer nor a failure for them. -/
def status (r : ReadRecord) : Option Value → ReadStatus
  | none => {}
  | some args =>
    let retrying := r.retryAttempts > 0 && r.retryFor == some args
    let failedFor := r.failedFor == some args
    let current := r.answers == some args && !failedFor
    { pending := r.refresh || retrying || (!current && !failedFor),
      current,
      failed := failedFor && !r.refresh && !retrying }

/-- A refresh: a newer answer is owed, and the ask out and any retry state are dropped. -/
def refreshed (r : ReadRecord) : ReadRecord :=
  { r with refresh := true, out := none, outFor := none, retryAttempts := 0, retryAt := none, retryFor := none }

/-- A reply lands for `asked`, the arguments its ask was made with: the one
place that says what a read holds after a reply. An answer is the answer for
them and clears the failure. A failure is the failure for them and keeps the
answer, but for a failure with the code `shape`: the newest answer did not
fit, so the answer and the arguments it answers go, and the read is its
type's empty value. -/
def landed (r : ReadRecord) (asked : Option Value) : Except Failure Value → ReadRecord
  | .ok v => { r with value := some v, answers := asked, failure := none, failedFor := none }
  | .error f =>
    let r := if f.code == Failure.shape.code then { r with value := none, answers := none } else r
    { r with failure := some f, failedFor := asked }

/-- The ask out dropped: its reply, when it comes, fails step 1. -/
def dropOut (r : ReadRecord) : ReadRecord := { r with out := none, outFor := none }

/-- Whether it holds nothing, as a record that has not started has it. -/
def isEmpty (r : ReadRecord) : Bool :=
  r.value.isNone && r.answers.isNone && r.failure.isNone && r.failedFor.isNone && r.out.isNone &&
    r.outFor.isNone && !r.refresh && !r.hasRetryState

/-- Whether it holds only what a record that has not started can be made
with (`nux-machine`'s `as_made`): nothing, or what a held answer leaves, an
answer with its arguments or a `shape` failure with its arguments; no ask
out, no refresh owed, and no retry state. -/
def asMade (r : ReadRecord) : Bool :=
  let left := match r.value, r.failure with
    | none, none => r.answers.isNone && r.failedFor.isNone
    | some _, none => r.answers.isSome && r.failedFor.isNone
    | none, some f => f.code == Failure.shape.code && r.answers.isNone && r.failedFor.isSome
    | some _, some _ => false
  left && r.out.isNone && r.outFor.isNone && !r.refresh && !r.hasRetryState

end ReadRecord

/-- What a body may read: the values from before the action (a derive's
with its mark), the mutations, and `now` with what is known (`world`). A
body given no world, a slot's starting value, may read neither. -/
structure Reads where
  slots : List Value := []
  derives : List Value := []
  marks : List (Option Mark) := []
  params : List Value := []
  /-- Each mutation in the record, by row. -/
  mutations : List MutationRecord := []
  /-- Each read of a source in the record, by row. -/
  asks : List ReadRecord := []
  /-- Each read's arguments worked out so far in the pass, `none` while
  its `when` is false: a read past them is not worked out yet, and reading
  what it is trips. -/
  asking : List (Option Value) := []
  /-- What each read's `when` and arguments read of what is known, by row,
  as the pass worked them out: a read of what a read is reads that too.
  Empty outside working out the derives, where nothing is stamped. -/
  askingSeen : List Seen := []
  /-- What each derive read of what is known, by row: a read of a derive
  reads that too. -/
  seen : List Seen := []
  world : Option World := none

/-- The stores and requests of one action, held until it ends. -/
structure Held where
  action : Nat
  /-- Each store's slot and value, in the order made. -/
  stores : Array (Nat × Value) := #[]
  requests : Array Request := #[]

/-- A body being run. The stack's top is the head of the list. A body given
no `held` may not store or request. -/
structure Machine where
  stack : List Entry
  locals : Array (Option Entry)
  held : Option Held
  /-- The earliest moment a comparison made so far will change its answer
  by time alone. -/
  horizon : Option Int := none
  /-- What it has read of what is known so far. -/
  seen : Seen := {}

abbrev Trip := String

structure Ctx where
  plan : Plan
  body : Array Instr
  reads : Reads

/-- Where an instruction leaves the body. -/
inductive Flow where
  | next (m : Machine)
  | goto (target : Nat) (m : Machine)
  | done (v : Entry) (m : Machine)

namespace Machine

/-- Push an unmarked value. -/
def push (m : Machine) (v : Value) : Machine := { m with stack := ⟨v, none⟩ :: m.stack }

def pushEntry (m : Machine) (e : Entry) : Machine := { m with stack := e :: m.stack }

/-- Pop an entry of this body or region: nothing below `floor` is its. -/
def popEntry (m : Machine) (floor : Nat) : Except Trip (Entry × Machine) :=
  if m.stack.length ≤ floor then .error "stack underflow" else
  match m.stack with
  | v :: rest => .ok (v, { m with stack := rest })
  | [] => .error "stack underflow"

/-- Pop a value, dropping its mark. -/
def pop (m : Machine) (floor : Nat) : Except Trip (Value × Machine) := do
  let (e, m) ← m.popEntry floor
  pure (e.value, m)

/-- Pop `count` values, first pushed first, dropping their marks. -/
def popMany (m : Machine) (count floor : Nat) : Except Trip (List Value × Machine) :=
  if m.stack.length < floor + count then .error "stack underflow"
  else .ok (((m.stack.take count).reverse.map (·.value)), { m with stack := m.stack.drop count })

/-- Note a moment a comparison will change its answer. -/
def flipsAt (m : Machine) (at_ : Option Int) : Machine := { m with horizon := earliest m.horizon at_ }

/-- Note what a read of what is known read. -/
def saw (m : Machine) (s : Seen) : Machine := { m with seen := m.seen.join s }

end Machine

/-- The target of a jump at `pc` in a body or region ending at `hi`. -/
def target (t pc hi : Nat) : Except Trip Nat :=
  if t ≤ pc || t ≥ hi then .error s!"{pc}: bad jump" else .ok t

def read (values : List Value) (index : Nat) (table : String) (m : Machine) : Except Trip Flow :=
  match values[index]? with
  | some v => .ok (.next (m.push v))
  | none => .error s!"no {table} {index}"

/-- A binary operation: the value, then what `marksOf` says of its marks. -/
def binary (timeOp : TimeOp) (op : Value → Value → Except String Value)
    (m : Machine) (floor : Nat) : Except Trip Flow := do
  let (b, m) ← m.popEntry floor
  let (a, m) ← m.popEntry floor
  let v ← op a.value b.value
  match ← marksOf timeOp a b with
  | some k => pure (.next (m.pushEntry ⟨v, some k⟩))
  | none => pure (.next (m.push v))

/-- A comparison: an unmarked boolean, and when one operand is marked the
moment its answer changes. -/
def compared (cmp : Cmp) (now : Int) (m : Machine) (floor : Nat) : Except Trip Flow := do
  let (b, m) ← m.popEntry floor
  let (a, m) ← m.popEntry floor
  let answer ← match cmp with
    | .eq => pure (a.value == b.value)
    | .ne => pure (a.value != b.value)
    | .lt => pure ((← Arith.compare a.value b.value) == .lt)
    | .le => pure ((← Arith.compare a.value b.value) != .gt)
    | .gt => pure ((← Arith.compare a.value b.value) == .gt)
    | .ge => pure ((← Arith.compare a.value b.value) != .lt)
  let _ ← marksOf .compare a b
  pure (.next ((m.flipsAt (flipOf cmp now a b)).push (.bool answer)))

/-- The world a read of `now` or of what is known needs. -/
def worldOf (reads : Reads) : Except Trip World :=
  match reads.world with
  | some w => .ok w
  | none => .error "a read of time or of what is known where none is allowed"

/-- A duration that grows with time: `now` less `moment`, as an entry. -/
def sinceEntry (now moment : Int) : Entry :=
  ⟨.duration (saturateI64 (now - moment)), some (Mark.since moment)⟩

/-- The moment a fact of what is known last changed, as a read of it reads
it; a derive's stamp is not a row of what is known. -/
def factChanged (w : World) : FactRef → Option Int
  | .here => w.known.here.changed
  | .clear => w.known.clear.changed
  | .host f => (w.known.facts[f]?).bind (·.changed)
  | .derive _ => none

/-- The moment a fact last became true. -/
def becameTrue (w : World) : FactRef → Except Trip (Option Int)
  | .here => .ok w.known.here.becameTrue
  | .clear => .ok w.known.clear.becameTrue
  | .host f =>
    match w.known.facts[f]? with
    | some k => .ok k.becameTrue
    | none => .error s!"no fact {f}"
  | .derive d =>
    match w.stamps[d]? with
    | some stamp => .ok stamp
    | none => .error s!"no derive {d}"

/-- A read's facts and what it is, from its arguments as the pass has
worked them out: a read not worked out yet trips. -/
def Reads.status (reads : Reads) (q : Nat) : Except Trip (ReadRecord × ReadStatus) :=
  match reads.asks[q]?, reads.asking[q]? with
  | some r, some args => .ok (r, r.status args)
  | _, _ => .error s!"no read {q} worked out"

/-- What a read of what read `q` is reads of what is known: what its `when`
and arguments read. -/
def Reads.askedSeen (reads : Reads) (q : Nat) : Seen := (reads.askingSeen[q]?).getD {}

/-- Hold a request. Only an action's body may make one, outside any region. -/
def request (r : Request) (nesting : Nat) (m : Machine) : Except Trip Flow :=
  if nesting > 0 then .error "a request inside a region" else
  match m.held with
  | none => .error "a request where none is allowed"
  | some held => .ok (.next { m with held := some { held with requests := held.requests.push r } })

/-- The position an index number names in a list of `len`, if any: a whole
number from 0, below `len`. -/
def position (n : Float) (len : Nat) : Option Nat :=
  if n ≥ 0.0 && n.floor == n && n < len.toFloat then some n.toUInt64.toNat else none

/-! The router's value and its functions (`nux-machine`'s `router`). The
stack is an ordinary record: `{entries, next}`, the entries bottom first and
the id the next new entry takes; an entry `{id, route, params, query}`; a
place, which `path` makes and an address is matched to (a location),
`{route, params, query}`. The query is the address's as handed, empty when
`path` made it. Two pages are the same page, for `go` finding one and
`open` keeping one, when route, parameters and query are all the same. Ids
come from `next`, which only grows. -/
namespace Router

def num (n : Nat) : Value := .number (saturate n.toFloat)

/-- The empty stack, whose first entry takes id 1. -/
def empty : Value := .record [.list [], num 1]

def parts : Value → Option (List Value × Nat)
  | .record [.list entries, next] => (whole next).map (entries, ·)
  | _ => Option.none

/-- An entry's id, route and parameter values; its query is
`entryQuery`'s. -/
def entry : Value → Option (Nat × Nat × List Value)
  | .record [id, route, .list params, .text _] => do pure (← whole id, ← whole route, params)
  | _ => Option.none

/-- An entry's query. -/
def entryQuery : Value → Option String
  | .record [_, _, _, .text query] => Option.some query
  | _ => Option.none

/-- The page an entry is at: its route, parameter values and query. -/
def page (v : Value) : Option (Nat × List Value × String) := do
  let (_, route, params) ← entry v
  pure (route, params, ← entryQuery v)

/-- A place's route, parameter values and query. -/
def place : Value → Option (Nat × List Value × String)
  | .record [route, .list params, .text query] => (whole route).map (·, params, query)
  | _ => Option.none

/-- The location of a route, its parameter values and a query, as `path`
and an address make one. -/
def location (route : Nat) (params : List Value) (query : String) : Value :=
  .record [num route, .list params, .text query]

/-- The entry with this id at a page. -/
def made (id : Nat) (route : Nat) (params : List Value) (query : String) : Value :=
  .record [num id, num route, .list params, .text query]

/-- The entries as the step reads them, bottom first: each id and route. -/
def entries (router : Value) : List (Nat × Nat) :=
  match parts router with
  | Option.none => []
  | Option.some (values, _) => values.filterMap fun v => (entry v).map fun (id, route, _) => (id, route)

def count (router : Value) : Nat := ((parts router).map (·.1.length)).getD 0

/-- The router without its entries, its next id kept. -/
def emptied (router : Value) : Value := .record [.list [], num (((parts router).map (·.2)).getD 1)]

/-- The router with `next` as its next id, its entries kept (the Rust's
`router::move_next`): what a commit that keeps an entry of a `push` no
action stored leaves in the router's slot, its next id moved past that
entry's. A value that is not a router is
given back as it is. -/
def moveNext (router : Value) (next : Nat) : Value :=
  match router with
  | .record [.list values, _] => .record [.list values, num next]
  | other => other

/-- The router cut below the entry with id `inst`: that entry and every
entry over it gone, its next id as it was. What a `closed` stores. A router
that does not hold the entry keeps every entry; a value that is not one is
given back as it is. -/
def cut (router : Value) (inst : Nat) : Value :=
  match router with
  | .record [.list values, next] =>
    .record [.list (values.takeWhile fun v => !((entry v).any (·.1 == inst))), next]
  | other => other

/-- Whether two router values hold the same entries, their next ids not
looked at: rule 1 of step 10 asks this of the router's slot. Values that
are not both routers are compared whole. -/
def sameStack (a b : Value) : Bool :=
  match parts a, parts b with
  | some (x, _), some (y, _) => x == y
  | _, _ => a == b

/-- Whether `after` holds an entry `before` did not: every id `before` gave
out is below its next. -/
def grew (before after : Value) : Bool :=
  let next := ((parts before).map (·.2)).getD 0
  (entries after).any (·.1 ≥ next)

/-- Whether a router value is a stack in what is a stack's own (the Rust's
`router::holds` without its depth, which the commit checks beside it):
`stackHolds`, a next id from 1 to `maxEntryId`, and each entry's id above
the one beneath it and below the next. That each entry is one a step of
the plan could make is the fit of the value to its type (`Plan.fits`),
checked first. -/
def holds (v : Value) : Bool := stackHolds v

/-- The door (the Rust's `router::given_out`): every entry `values` bring
into a step from outside the record, read as `fields`, has an id below the
next id of `router`, the router slot's value as the step began, and every
router value they bring is a stack (`Plan.keptBelow`); it holds in a plan
with no router. -/
def givenOut (p : Plan) (router : Option Value) (values : List Value) (fields : List FieldRow) : Bool :=
  match router >>= parts with
  | Option.none => true
  | Option.some (_, next) => (values.zip fields).all fun (v, f) => p.keptBelow next v f.ty

def path (p : Plan) (route : Nat) (params : List Value) : Except Trip Value :=
  match p.stackRoutes[route]? with
  | Option.none => throw s!"no stack route {route}"
  | Option.some row =>
    if row.params != params.length then throw "bad arguments"
    else if params.any (fun | .text _ => false | _ => true) then throw "expected text"
    else pure (location route params "")

/-- `push`, `back`, `replace` or `go` of a router and, but for `back`, a
place. -/
def change (op : RouterOp) (router : Value) (placed : Option Value) : Except Trip Value := do
  let Option.some (entries, next) := parts router | throw s!"expected router, found {router.kind}"
  let made (next : Nat) : Except Trip (Value × Nat) := do
    let Option.some v := placed | throw "stack underflow"
    let Option.some (route, params, query) := place v | throw s!"expected place, found {v.kind}"
    if next ≥ maxEntryId then throw "value limit"
    pure (made next route params query, next + 1)
  match op with
  | .push =>
    let (e, next) ← made next
    pure (.record [.list (entries ++ [e]), num next])
  | .back => pure (.record [.list entries.dropLast, num next])
  -- No entries and the same next id.
  | .empty => pure (.record [.list [], num next])
  | .replace =>
    let (e, next) ← made next
    pure (.record [.list (entries.dropLast ++ [e]), num next])
  | .go =>
    let Option.some v := placed | throw "stack underflow"
    let Option.some wanted := place v | throw s!"expected place, found {v.kind}"
    let at_ := fun (e : Value) => page e == Option.some wanted
    -- The top entry is that place: unchanged. One below: the entries over
    -- the nearest such one go. None: a push.
    match (List.range entries.length).reverse.find? (fun i => (entries[i]?).any at_) with
    | Option.some found => pure (.record [.list (entries.take (found + 1)), num next])
    | Option.none =>
      let (e, next) ← made next
      pure (.record [.list (entries ++ [e]), num next])
  | _ => throw "bad code"

/-- The places above a row in its chain, walked up through its parents:
each parent's row and its values, with the empty query, prepended to `acc`,
so the outermost comes first. A parent's values are its child's at the
positions the child's `fills` name, one per parameter of the parent; no
name is read.
`fuel` bounds the walk (the loader holds every parent to an earlier row, so
a chain is never longer than the plan has rows). -/
def chainUp (p : Plan) :
    Nat → Option Nat → List Nat → List Value → List (Nat × List Value × String) →
      Except Trip (List (Nat × List Value × String))
  | _, Option.none, _, _, acc => pure acc
  | 0, Option.some _, _, _, _ => throw "presented limit"
  | fuel + 1, Option.some parent, fills, values, acc => do
    let Option.some above := p.stackRoutes[parent]? | throw s!"no stack route {parent}"
    let up ← fills.mapM fun i => do
      let Option.some v := values[i]? | throw "no parameter"
      pure v
    chainUp p fuel above.parent above.fills up ((parent, up, "") :: acc)

/-- The chain `open` puts up for a place (the Rust's `router::chain`): the
rows its row is nested under, outermost first, then its own, each with its
parameter values, a parent's taken from its child's by the child's
`fills`; the place's own page keeps its query, and a page beneath it has
the empty query. The model leaves out the Rust's bound on its length, as it leaves
out the other limits: the loader holds a chain to `maxPresented` rows. The
Rust keeps each page as positions among the place's values and copies them
only for the pages it makes; the values are the same. -/
def chain (p : Plan) (placed : Value) : Except Trip (List (Nat × List Value × String)) := do
  let Option.some (route, params, query) := place placed | throw s!"expected place, found {placed.kind}"
  let Option.some row := p.stackRoutes[route]? | throw s!"no stack route {route}"
  chainUp p p.stackRoutes.size row.parent row.fills params [(route, params, query)]

/-- How many entries at the bottom of a stack are a chain's first places:
the same route, the same parameter values and the same query at the same
position. -/
def shared : List Value → List (Nat × List Value × String) → Nat
  | e :: es, c :: cs =>
    if page e == Option.some c then shared es cs + 1 else 0
  | _, _ => 0

/-- `open` (the Rust's `router::open`): the router with its stack replaced
by `chain`, bottom first. The entries it shares with the chain from the
bottom keep their ids; from the first place that differs, each is a new
entry with the next id, so ids still rise and none is used again
(`Router.open_ids_rise`). A stack already the chain comes back as it
was. -/
def openAt (router : Value) (chain : List (Nat × List Value × String)) : Except Trip Value := do
  let Option.some (entries, next) := parts router | throw s!"expected router, found {router.kind}"
  let kept := shared entries chain
  let fresh := chain.drop kept
  if fresh.length > 0 && next + fresh.length > maxEntryId then throw "value limit"
  let added := ((List.range fresh.length).zip fresh).map fun (i, (route, params, query)) =>
    made (next + i) route params query
  pure (.record [.list (entries.take kept ++ added), num (next + fresh.length)])

/-- The settle (the Rust's `router::settle`): what a store of `value` to the
router's slot leaves, the slot holding `held`. Walking `value`'s entries
from the bottom, an entry is kept when no entry beneath it was re-made, its
id is above the one beneath it, and either `held` holds the same entry or
its id is at or past `held`'s next id. Any other entry is re-made with the
next id from the counter, and every entry above it too. The next id is the
largest of `held`'s, `value`'s and one past the largest id now in it. A
value that is not a router, or holds something that is not an entry, is
given back as it is. -/
def settle (held value : Value) : Except Trip Value :=
  match parts held, parts value with
  | Option.some (current, next), Option.some (values, given) => do
    if !(values.all fun v => (entry v).isSome) then return value
    let (settled, counter, _, _) ← values.foldlM (init := (([] : List Value), next, 0, false))
      fun (settled, counter, below, remade) v => do
        let Option.some (id, route, params) := entry v | throw "bad code"
        let query := (entryQuery v).getD ""
        let kept := !remade && below < id && id < maxEntryId && (next ≤ id || current.any (· == v))
        if kept then pure (settled ++ [v], max counter (id + 1), id, false)
        else if counter ≥ maxEntryId then throw "value limit"
        else pure (settled ++ [made counter route params query], counter + 1, counter, true)
    pure (.record [.list settled, num (max counter given)])
  | _, _ => pure value

/-- An entry's id, its route's name, a parameter by position, or the first
value of a name in its query (`Address.queryValue`). -/
def read (p : Plan) (op : RouterOp) (v : Value) : Except Trip Value := do
  let Option.some (id, route, params) := entry v | throw s!"expected entry, found {v.kind}"
  match op with
  | .entryId => pure (num id)
  | .entryRoute =>
    match p.stackRoutes[route]? >>= fun row => p.strings[row.name]? with
    | Option.some name => pure (.text name)
    | Option.none => throw s!"no stack route {route}"
  | .entryParam i =>
    match params[i]? with
    | Option.some v => pure v
    | Option.none => throw s!"no parameter {i}"
  | .query name =>
    match p.strings[name]?, entryQuery v with
    | Option.some name, Option.some query => pure (.text (Address.queryValue query name))
    | Option.none, _ => throw s!"no string {name}"
    | _, Option.none => throw s!"expected entry, found {v.kind}"
  | _ => throw "bad code"

end Router

/-- One of the router's functions: each pops what it takes and pushes what
it gives, unmarked. -/
def routerOp (p : Plan) (op : RouterOp) (m : Machine) (floor : Nat) : Except Trip Flow := do
  match op with
  | .new => pure (.next (m.push Router.empty))
  | .path route count =>
    let (params, m) ← m.popMany count floor
    pure (.next (m.push (← Router.path p route params)))
  | .push | .replace | .go =>
    let (placed, m) ← m.pop floor
    let (stack, m) ← m.pop floor
    pure (.next (m.push (← Router.change op stack (some placed))))
  | .«open» =>
    let (placed, m) ← m.pop floor
    let (stack, m) ← m.pop floor
    pure (.next (m.push (← Router.openAt stack (← Router.chain p placed))))
  | .back | .empty =>
    let (stack, m) ← m.pop floor
    pure (.next (m.push (← Router.change op stack Option.none)))
  | .top =>
    let (stack, m) ← m.pop floor
    let Option.some (entries, _) := Router.parts stack | throw s!"expected router, found {stack.kind}"
    pure (.next (m.push ((entries.getLast?.map Value.some).getD .none)))
  | .depth =>
    let (stack, m) ← m.pop floor
    let Option.some (entries, _) := Router.parts stack | throw s!"expected router, found {stack.kind}"
    pure (.next (m.push (Router.num entries.length)))
  | .entryId | .entryRoute | .entryParam _ | .query _ =>
    let (v, m) ← m.pop floor
    pure (.next (m.push (← Router.read p op v)))

/-- One instruction other than a region. -/
def exec (ctx : Ctx) (instr : Instr) (pc hi nesting floor : Nat) (m : Machine) :
    Except Trip Flow := do
  let p := ctx.plan
  let reads := ctx.reads
  match instr with
  | .number n => if n.isFinite then pure (.next (m.push (.number n))) else throw "not finite"
  | .bool b => pure (.next (m.push (.bool b)))
  | .text s =>
    match p.strings[s]? with
    | some text => pure (.next (m.push (.text text)))
    | none => throw s!"no string {s}"
  | .none => pure (.next (m.push .none))
  | .duration ms => pure (.next (m.push (.duration ms)))
  | .moment ms => pure (.next (m.push (.moment ms)))
  | .const d =>
    match p.data[d]? with
    | some v => pure (.next (m.push v))
    | none => throw s!"no constant {d}"
  | .some =>
    let (v, m) ← m.popEntry floor
    pure (.next (m.pushEntry ⟨.some v.value, v.mark⟩))
  | .record count =>
    let (items, m) ← m.popMany count floor
    pure (.next (m.push (.record items)))
  | .list count =>
    let (items, m) ← m.popMany count floor
    pure (.next (m.push (.list items)))
  | .slot s => read reads.slots s "slot" m
  | .derive d =>
    match reads.derives[d]? with
    | some v => pure (.next ((m.saw ((reads.seen[d]?).getD {})).pushEntry ⟨v, (reads.marks[d]?).getD none⟩))
    | none => throw s!"no derive {d}"
  | .param i => read reads.params i "param" m
  | .local i =>
    match m.locals[i]? with
    | some (some v) => pure (.next (m.pushEntry v))
    | some none => throw s!"local {i} unset"
    | none => throw s!"no local {i}"
  | .setLocal i =>
    let (v, m) ← m.popEntry floor
    if i < m.locals.size then pure (.next { m with locals := m.locals.setIfInBounds i (some v) })
    else throw s!"no local {i}"
  | .field i =>
    let (v, m) ← m.pop floor
    match v with
    | .record items =>
      match items[i]? with
      | some item => pure (.next (m.push item))
      | none => throw s!"no field {i}"
    | other => throw s!"expected record, found {other.kind}"
  | .item =>
    let (index, m) ← m.pop floor
    let (list, m) ← m.pop floor
    match list, index with
    | .list items, .number n =>
      match position n items.length with
      | some at_ =>
        match items[at_]? with
        | some item => pure (.next (m.push (.some item)))
        | none => pure (.next (m.push .none))
      | none => pure (.next (m.push .none))
    | .list _, other => throw s!"expected number, found {other.kind}"
    | other, _ => throw s!"expected list, found {other.kind}"
  | .valid ty =>
    let (v, m) ← m.pop floor
    pure (.next (m.push (.bool (Rules.passes p ty v))))
  | .problem f =>
    let (v, m) ← m.pop floor
    pure (.next (m.push (match Rules.broken p f v with
      | some broken => .some (.text broken.word)
      | none => .none)))
  | .add => binary .add Arith.add m floor
  | .subtract => binary .subtract Arith.subtract m floor
  | .multiply => binary .other Arith.multiply m floor
  | .divide => binary .other Arith.divide m floor
  | .remainder => binary .other Arith.remainder m floor
  | .negate =>
    let (v, m) ← m.popEntry floor
    let r ← Arith.negate v.value
    let _ ← marksOf .other v {value := .none}
    pure (.next (m.push r))
  | .equal => compared .eq ((reads.world.map (·.now)).getD 0) m floor
  | .notEqual => compared .ne ((reads.world.map (·.now)).getD 0) m floor
  | .less => compared .lt ((reads.world.map (·.now)).getD 0) m floor
  | .lessOrEqual => compared .le ((reads.world.map (·.now)).getD 0) m floor
  | .greater => compared .gt ((reads.world.map (·.now)).getD 0) m floor
  | .greaterOrEqual => compared .ge ((reads.world.map (·.now)).getD 0) m floor
  | .not =>
    let (v, m) ← m.pop floor
    match v with
    | .bool b => pure (.next (m.push (.bool !b)))
    | other => throw s!"expected boolean, found {other.kind}"
  | .concat =>
    let (b, m) ← m.pop floor
    let (a, m) ← m.pop floor
    match a, b with
    | .text left, .text right => pure (.next (m.push (.text (left ++ right))))
    | .text _, other | other, _ => throw s!"expected text, found {other.kind}"
  | .jump t => pure (.goto (← target t pc hi) m)
  | .jumpIfFalse t =>
    let t ← target t pc hi
    let (v, m) ← m.pop floor
    match v with
    | .bool false => pure (.goto t m)
    | .bool true => pure (.next m)
    | other => throw s!"expected boolean, found {other.kind}"
  | .jumpIfNone t =>
    let t ← target t pc hi
    let (v, m) ← m.popEntry floor
    match v.value with
    | .none => pure (.goto t m)
    | .some inner => pure (.next (m.pushEntry ⟨inner, v.mark⟩))
    | other => throw s!"expected optional, found {other.kind}"
  | .unwrap =>
    let (v, m) ← m.popEntry floor
    match v.value with
    | .none => throw "unwrap of none"
    | .some inner => pure (.next (m.pushEntry ⟨inner, v.mark⟩))
    | other => throw s!"expected optional, found {other.kind}"
  | .return | .endRegion =>
    let isReturn := match instr with | .return => true | _ => false
    if isReturn == (nesting > 0) then throw "a body or region ended with the other's end"
    let (v, m) ← m.popEntry floor
    pure (.done v m)
  | .map .. | .filter .. => throw "a region is run by `run`"
  | .call number =>
    if number == 3 then
      let (width, m) ← m.pop floor
      let (text, m) ← m.pop floor
      match text, width with
      | .text s, .number w =>
        let out := match parseDigits s w with
          | some n => Value.some (.number n)
          | none => Value.none
        pure (.next (m.push out))
      | .text _, other => throw s!"expected number, found {other.kind}"
      | other, _ => throw s!"expected text, found {other.kind}"
    else if number == 6 then
      let (val, m) ← m.pop floor
      let (list, m) ← m.pop floor
      match list with
      | .list items => pure (.next (m.push (.list (items ++ [val]))))
      | other => throw s!"expected list, found {other.kind}"
    else
      let (argument, m) ← m.pop floor
      match number, argument with
      | 0, .list items => pure (.next (m.push (.number (saturate items.length.toFloat))))
      | 0, other => throw s!"expected list, found {other.kind}"
      | 1, .number n => pure (.next (m.push (.number (saturate n.abs))))
      | 1, other => throw s!"expected number, found {other.kind}"
      | 2, .number n => pure (.next (m.push (.text (numberText n))))
      | 2, other => throw s!"expected number, found {other.kind}"
      | 4, .text s =>
        let out := match parseInt s with
          | some n => Value.some (.number n)
          | none => Value.none
        pure (.next (m.push out))
      | 4, other => throw s!"expected text, found {other.kind}"
      | 5, .text s =>
        let out := match parseNumber s with
          | some n => Value.some (.number n)
          | none => Value.none
        pure (.next (m.push out))
      | 5, other => throw s!"expected text, found {other.kind}"
      | _, _ => throw s!"no function {number}"
  | .storeSlot s =>
    let (v, m) ← m.pop floor
    match m.held with
    | none => throw "a store where none is allowed"
    | some held =>
      match p.writePosition held.action s with
      | none => throw s!"slot {s} is not in the action's writes"
      | some _ =>
        if held.stores.any (·.1 == s) then throw s!"slot {s} stored twice"
        pure (.next { m with held := some { held with stores := held.stores.push (s, v) } })
  | .go route replace =>
    if route < p.routes.size then request (.go route replace) nesting m
    else throw s!"no route {route}"
  | .back => request .back nesting m
  | .exit => request .exit nesting m
  | .router op => routerOp p op m floor
  | .answer =>
    let (v, m) ← m.pop floor
    request (.answer v) nesting m
  | .send ext =>
    let (v, m) ← m.pop floor
    match v with
    | .record fields =>
      if ext < p.externs.size then request (.send ext fields) nesting m else throw s!"no extern {ext}"
    | other => throw s!"expected record, found {other.kind}"
  | .mutation mu =>
    match reads.mutations[mu]? with
    | some r => pure (.next (m.push (match r.value with | some v => .some v | none => .none)))
    | none => throw s!"no mutation {mu}"
  | .mutationPending mu =>
    match reads.mutations[mu]? with
    | some r => pure (.next (m.push (.bool r.pending)))
    | none => throw s!"no mutation {mu}"
  | .mutationFailed mu =>
    match reads.mutations[mu]? with
    | some r => pure (.next (m.push (.bool r.failure.isSome)))
    | none => throw s!"no mutation {mu}"
  | .mutationFailure mu ty =>
    match reads.mutations[mu]? with
    | some r =>
      match r.failure with
      | none => pure (.next (m.push .none))
      | some f =>
        match f.value p ty with
        | some v => pure (.next (m.push (.some v)))
        | none => throw "a failure type that is not the Failure shape"
    | none => throw s!"no mutation {mu}"
  | .sendInto ext mu =>
    let (v, m) ← m.pop floor
    match v with
    | .record args =>
      if ext ≥ p.externs.size then throw s!"no extern {ext}"
      else if mu ≥ p.mutations.size then throw s!"no mutation {mu}"
      else request (.sendInto ext mu args) nesting m
    | other => throw s!"expected record, found {other.kind}"
  | .clearMutation mu =>
    if mu < p.mutations.size then request (.clearMutation mu) nesting m else throw s!"no mutation {mu}"
  | .readValue q =>
    match reads.asks[q]? with
    | some r => pure (.next (m.push (match r.value with | some v => .some v | none => .none)))
    | none => throw s!"no read {q}"
  | .readPending q => do
    let (_, st) ← reads.status q
    pure (.next ((m.saw (reads.askedSeen q)).push (.bool st.pending)))
  | .readFailed q => do
    let (_, st) ← reads.status q
    pure (.next ((m.saw (reads.askedSeen q)).push (.bool st.failed)))
  | .readCurrent q => do
    let (_, st) ← reads.status q
    pure (.next ((m.saw (reads.askedSeen q)).push (.bool st.current)))
  | .readFailure q ty => do
    let (r, st) ← reads.status q
    let m := m.saw (reads.askedSeen q)
    match st.failed, r.failure with
    | true, some f =>
      match f.value p ty with
      | some v => pure (.next (m.push (.some v)))
      | none => throw "a failure type that is not the Failure shape"
    | _, _ => pure (.next (m.push .none))
  | .refresh q =>
    if q < p.reads.size then request (.refresh q) nesting m else throw s!"no read {q}"
  | .dismiss =>
    let (v, m) ← m.pop floor
    match v with
    | .none => request (.dismiss Option.none) nesting m
    | .some (.text reason) => request (.dismiss (Option.some reason)) nesting m
    | .some other => throw s!"expected text, found {other.kind}"
    | other => throw s!"expected optional, found {other.kind}"
  | .now =>
    let w ← worldOf reads
    pure (.next (m.pushEntry ⟨.moment w.now, some Mark.now⟩))
  | .here =>
    let k := (← worldOf reads).known.here
    pure (.next ((m.saw { latest := k.changed }).push k.value))
  | .clear =>
    let k := (← worldOf reads).known.clear
    pure (.next ((m.saw { latest := k.changed }).push k.value))
  | .resource r =>
    match (← worldOf reads).known.resources[r]? with
    | some k =>
      let m := m.saw (Seen.ofResource k)
      match k.state with
      | .ready v => pure (.next (m.push (.some v)))
      | .loading | .failed | .«open» => pure (.next (m.push .none))
    | none => throw s!"no resource {r}"
  | .resourceState r ty =>
    let w ← worldOf reads
    match p.types[ty]?, w.known.resources[r]? with
    | some (.enum values), some k =>
      if !p.holdsExactly values Plan.resourceStates then throw "a resource state type without the three states" else
      let word := match k.state with | .loading | .«open» => "loading" | .ready _ => "ready" | .failed => "failed"
      pure (.next ((m.saw (Seen.ofResource k)).push (.text word)))
    | some (.enum _), none => throw s!"no resource {r}"
    | _, _ => throw "a resource state type that is not an enum"
  | .fact f =>
    match (← worldOf reads).known.facts[f]? with
    | some k => pure (.next ((m.saw { latest := k.changed }).push k.value))
    | none => throw s!"no fact {f}"
  | .since =>
    let w ← worldOf reads
    let (v, m) ← m.popEntry floor
    let _ ← marksOf .other v {value := .none}
    match v.value with
    | .moment at_ => pure (.next (m.pushEntry (sinceEntry w.now at_)))
    | other => throw s!"expected moment, found {other.kind}"
  | .sinceFact f =>
    let w ← worldOf reads
    -- A derive's stamp is no row read, but what that derive read of what
    -- is known is read too, its openness with it, as `.derive` reads it.
    let derived : Seen := match f with
      | .derive d => (reads.seen[d]?).getD {}
      | _ => {}
    let m := (m.saw derived).saw { latest := factChanged w f }
    match ← becameTrue w f with
    | none => pure (.next (m.pushEntry ⟨.none, some Mark.now⟩))
    | some at_ =>
      let e := sinceEntry w.now at_
      pure (.next (m.pushEntry ⟨.some e.value, e.mark⟩))
  | .view => throw "component code is not modeled"
  | .env _ => throw "a read of the environment outside a binding"

/-- A `map` or `filter`: whether it filters, its item's local and its length. -/
def regionOf : Instr → Option (Bool × Nat × Nat)
  | .map item len => some (false, item, len)
  | .filter item len => some (true, item, len)
  | _ => none

/-- Run the body or region ending at `hi` from `pc`, its own values above
`floor`, until it ends.

A region pops a list and runs `[pc + 1, pc + 1 + len)` once per item, with
the item in local `item`. It pushes the list of what the passes gave
(`map`), or of the items whose pass gave `true` (`filter`), clears the local
and goes on after the region. -/
def run (ctx : Ctx) (fuel nesting hi floor pc : Nat) (m : Machine) :
    Except Trip (Entry × Machine) :=
  match fuel with
  | 0 => .error "out of fuel"
  | fuel + 1 =>
    if pc ≥ hi then .error s!"{pc}: ran off the end" else
    match ctx.body[pc]? with
    | none => .error s!"{pc}: bad jump"
    | some instr =>
      match regionOf instr with
      | some (filter, item, len) => do
        let lo := pc + 1
        let stop := lo + len
        if len == 0 || stop ≥ hi then throw s!"{pc}: bad region"
        if item ≥ m.locals.size then throw s!"no local {item}"
        let (source, m) ← m.pop floor
        let .list items := source | throw s!"expected list, found {source.kind}"
        let mut m := m
        let mut out : Array Value := #[]
        for v in items do
          m := { m with locals := m.locals.setIfInBounds item (some ⟨v, none⟩) }
          let (r, m') ← run ctx fuel (nesting + 1) stop m.stack.length lo m
          let r := r.value
          m := m'
          if filter then
            match r with
            | .bool true => out := out.push v
            | .bool false => pure ()
            | other => throw s!"expected boolean, found {other.kind}"
          else
            out := out.push r
        m := { m with locals := m.locals.setIfInBounds item none }
        run ctx fuel nesting hi floor stop (m.push (.list out.toList))
      | none =>
        match exec ctx instr pc hi nesting floor m with
        | .error e => .error e
        | .ok (.next m) => run ctx fuel nesting hi floor (pc + 1) m
        | .ok (.goto t m) => run ctx fuel nesting hi floor t m
        | .ok (.done v m) => .ok (v, { m with stack := m.stack.drop (m.stack.length - floor) })
  termination_by structural fuel

/-- What one evaluation gives: its value with its mark, its held stores and
requests (an action's body), its horizon, and what it read of what is
known. -/
structure Outcome where
  value : Value
  mark : Option Mark
  held : Option Held
  horizon : Option Int
  seen : Seen

/-- Run one body to its `return`, with these reads and, for an action's
body, its held stores and requests. -/
def evaluate (p : Plan) (code : Code) (reads : Reads) (held : Option Held) :
    Except Trip Outcome := do
  let some body := p.body? code | throw "a code range outside the code pool"
  let m : Machine := { stack := [], locals := Array.replicate code.locals none, held }
  let (v, m) ← run ⟨p, body, reads⟩ body.size 0 body.size 0 0 m
  pure ⟨v.value, v.mark, m.held, m.horizon, m.seen⟩

end NuxMachine
