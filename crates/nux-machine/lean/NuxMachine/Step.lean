import NuxMachine.Action

/-!
The record, events, effects and one step, written from section 4 of
`specs/experience-machine.md` for what the machine has today: events
`start`, `scene`, `closed`, `reply`, `known`, `wake`, `arrive`,
`environment`, `place`, `opened` and `navigate`; requests
`go`, `back`, `dismiss`, `exit`, told sends, sends into mutations and
`refresh`; asked reads of sources;
effects `present`,
`pop`, `dismiss`, `end`, `note`, `call`, `wake at` and `hand over`; what is
owed, run or owe, and which side the host is. Bindings and the view are not
modeled: step 11 writes only `scene` effects and the view, which the case
writer leaves out of the Rust text, and when its work trips the Rust says
in which fault (`viewTrips`).

The step, in section 4's order:

1. The check. The event names this plan and the record's generation, the
   record has not ended, and the event's `now` is not earlier than the
   record's (`inOrder`). A `start` is for a record no entry has started,
   names an entry, and carries the fields its action takes. A `scene` or
   `closed` comes from a client and names a presented instance, in a plan
   with a router an entry whose row lets a swipe close it; whether a
   `scene`'s path names a live instance under it, whether what it heard (a
   handler or an engine event) is that instance's component's, and whether
   its values are the ones that row carries turn on the view, which the
   model does not hold, so the Rust says so (`SceneDoes.refused`). A `reply`
   names a send into a mutation that is out, or a read's ask out, and
   carries the fields of its declaration's answer type or a failure. A `known` is for a started
   record, and each item names a
   row (or `here` or `clear`) once, with a value of its type and moments that
   go together and are not later than `now`. A `wake` is for the moment the
   record last asked for. An `arrive` is for a started record, its
   items hold as a `known`'s do; the values it was given never refuse it
   (step 2 holds those that do not fit, `givenKept`). An
   `environment` comes from a client and is for a started record. A `place`
   comes from a client and names a presented instance, as a `closed` does.
   An `opened` comes to the server for a started record. A `navigate`
   comes from a client for a started record, in a plan whose root hears
   it (its `on navigate` line, `Plan.navigate`), when the address gives a
   location (`Address.matched?`) and the line has not been spent here: a
   line that may start only once, or once in a span, and started this very
   record hears no address in it.
   Anything else returns the record unchanged with no effects.
2. `now` is taken in. A `start` begins the record: a `started` note, and the
   entry is stored. A `known` or an `arrive` replaces the stored values and
   their moments, and an `arrive` then lays the values it was given that fit
   on their slots (`givenKept`, `Record.layGiven`) and holds the rest; one
   equal to the value held changes nothing.
   Every derive is worked out again (`now` moved), the reads' `when`s and
   arguments with them (`rework`), then exit is checked.
3. The action: the entry's `do`, or, for a `scene`, what the Rust worked
   out it reaches (`SceneDoes`): the root action at the end of a chain of
   action props, up through the instances above, with its arguments,
   nothing, or a trip. A `closed` removes the instance and everything above it,
   top first, then runs the closed route's close action if it has one; in a
   plan with a router it stores the router cut below the entry
   (`Router.cut`), runs no action, works the derives out again and checks
   exit, and the comparison at the end of the step pops what left. A
   `reply` takes the send off what is out, lands its value or its failure,
   works the derives out again (`rework`), then a value runs the
   mutation's `then`; a value owes the reads the mutation refreshes a newer
   answer first. A `reply` to a read's ask lands its answer or its failure
   (the answer kept) for the arguments it was asked with, works the derives
   out again and checks exit; it runs nothing. A `known`, a
   `wake`, an `arrive`, an `environment` or a `place` runs none. An
   `environment`, and a `place` for its instance, go into the view, which is
   not modeled: what they write there is step 11's, and whether that trips
   the Rust says (`viewTrips`).
4. The action runs as one transaction (`transact`). The entry's `do`, and
   a reply's `then` that presents arriving with nothing presented, first go
   through run or owe (`runOrOwe`).
5. Its requests apply in order. Each `go` takes an instance number from the
   record's counter, then a `shown` note does. Each told send takes an id
   and joins the record's sends, except an `nuxie/experiments` `exposed(name)`
   whose matching `assigned(name, ...)` read has no answer yet, which is held
   with no id until that read's answer lands. Each send into a mutation made now takes
   an id and emits `call`. An `exit` request is seen once all the requests
   have applied.
6. Exit is checked again, on the new values. The check is made with the
   transaction (`commit`), before anything applies, so a condition that
   trips lands nothing, as a trip in the action does: nothing can fail
   after the commit. The commit reads every read as the step will leave
   it: a read's `when` and arguments are worked out in every pass over the
   derives (`recompute`), and what it is from its facts and them.
7. to 9. The tasks and what is owed (`loop`), in passes over the plan's
   rows. A pass that finds a task to fire stops there; its action runs, as
   steps 4 to 6 do, then a new pass starts from the top. A pass that finds
   none is followed by step 9: the owed action, when run or owe does not
   leave it owed (`findOwed`), leaves the list in the same commit as its
   action, or its `else`, and a new pass starts. When there is none, the
   tasks fired in this step that are idle with `when` true are armed again.
   Then the reads' facts catch up with the values (`lookReads`): an ask out for
   arguments that are no longer the read's, or while its `when` is false,
   is dropped, and a read that is pending with nothing out asks, a call
   under a new id, on the side that can. It changes nothing a read is.
10. Nothing presented, no send out, no task armed or due and nothing owed:
    the record ends as finished.
11. On a client, when the Rust says the view's work trips, the record ends
    in that fault.
12. The next wake, worked out from the record as the step leaves it
    (`schedule`, as the Rust's loading works it out too): the earliest moment
    later than `now` among an armed task's next due moment, the owed
    action's deadline, and the moments the derives, the exit conditions,
    the reads' `when`s and arguments and a pass over the tasks with none
    fired change by time alone. It is stored, and `wake at` is the step's
    effect.
13. On a client, each slot the plan saves as the person goes whose value
    differs from the one it had as the step began, in slot order with its
    new value, in one `save` with the record's generation (`saves`), after
    everything else, an ending included. None on the server, and none when
    no saved slot changed.
    Then `hand over`, a lookup over the record and the side, applied after
    everything else: on a client, the copy has ended its Client Experience
    (`ends`: not ended, nothing presented, owed, due or awaited); on the
    server, the record is offered (`offers`: not ended, something owed or a
    task due). Then `hand over` is the step's last effect. The record does
    not change for it.

Ending closes whatever is presented with one `dismiss`, notes `ended` and
emits `end` with its reason. It lets go of every send into a mutation out
or waiting, everything owed and any held exposures, so a late reply changes
nothing (step 1), sets every task idle (each keeps the moment it last fired)
and asks for no wake. An ended record's derives are not kept: nothing reads them. A trip
ends the record in
the fault `action.check`, an owed action's and an `else`'s included. Told
sends not yet delivered stay, ended or not: the host delivers them later and says
so with `Record.delivered`, which is not an event.

**Run or owe** (`verdict`, the one place it is decided). An action that
does not need a client runs. An entry's `do` that does has a deadline,
worked out once when it first comes up: its `within` counted from `now`;
with no `within`, none. At or past its deadline it does not run and its
`else` does. A client host with
`here` true and something presented or `clear` true runs it, and so does a
client for an entry's `do` with no `within`, for which `begin` found `here`
and `clear` true (section 6). Otherwise it is owed until its deadline, or
dropped when it has none. A task's action takes the same test with no
deadline, and one that cannot run leaves its task due. Presses and closes
skip the test, and so does a reply's `then`, unless nothing is presented
and it presents.

**Where the document is silent, decided here and in the Rust alike.** An
`else` that needs a client goes through the same test with no deadline, so
it runs or is dropped (`runElse`). A tripped owed action, or a tripped `else`, ends
the record in a fault as any tripped action does, and ending leaves nothing
owed; the owed list leaves an entry only in the commit of its own action.

**Exit, where the document is unclear.** Section 4 says that once exit holds
"the step stops running things", and that effects already asked for by the
action that ran stay. It does not say whether requests written after an
`exit` in the same action still apply. The Rust applies them all and then
ends, and the model does the same (`runAction`).

**The `shown` note, where the document is unclear.** Section 5.4's first
row lists `note started, present` for a start, with no `shown` note, while
step 5 has every `go` followed by one. The Rust notes `shown` after every
`present`, the first included, and the model does the same (`.go` in
`apply`).

**Not in the model.** Limits and budgets: the cases stay well inside them,
so the Rust's fault for the generation's bound does not arise. Two limits are kept, because walks reach them: sends into
mutations out (`maxOut`) and routes presented at once (`maxPresented`).

**The counter.** Every id a step hands out (a note's, an instance's, a
call's, a told send's) comes from the record's counter. A step that has less room
left than the most one step can take ends the record in the fault
`record.full` instead, after a `start`'s `started` note. The two numbers kept
back (`endNumbers`) are what that ending needs. A step runs at most one
action for its event, one for the owed action it settles and one per task
firing (`maxStepActions`).

**Copies and endings** (the Rust's `step.rs`, `record.rs`). An `opened`
marks the record open and runs nothing; while it is open the deadlines of
what is owed do not count (`owedDeadline` answers none), and run or owe
owes what it would drop for having no deadline. A step on the server that
commits an action on a record it gave out and has not heard opened
(`acted`), or runs an owed action's `else` because its deadline came
(`overByDeadline`), raises the generation once, at the end of the step
(`raiseGeneration`), so every id the step made carries the generation it
began with; at `maxGeneration` the record ends in `record.full`. In an
`arrive` step on a client, what is owed whose deadline has come is dropped
and its `else` does not run. A told send made by the action a task's
firing ran says its cause: the task, the moment that firing armed, the
first moment the firing may happen (the beat for `every`), and which told
send of the run it is. `ends`, `offers`, `Record.give` and
`takeEnding` are lookups and changes outside a step; no step calls them.

**Tasks.** Looked at in each turn of `loop` (`passTasks`): a task arms
when its `when` turns true, comes due on its schedule, fires its action at
most once a step, starts again when its key changes, and stays due while
its action waits for a client (`lookTask`). It arms as of `now`, but in the
one look right after an `arrive`'s given values are laid (`armGiven`),
before anything else in the step runs, one whose `when` holds then and
that reads a slot they changed arms from the latest moment one of them
changed, no later than `now` and no earlier than its last firing
(`givenIn`); every later arming is from `now`. An `after` moment that reads
`none` is read again each pass until it has one (`readMoment`), and once
it has one it is not read again, so it gives no horizon: the due moment
is the wake.
-/

namespace NuxMachine

/-- The bounds on the record's counter, as `nux-plan`'s limits give them. -/
def maxRequests : Nat := 64
def maxTasks : Nat := 64
/-- The event's action, one for the owed action settled (the entry's `do`
or its `else`, of which a record owes at most one), and one per task
firing. -/
def maxStepActions : Nat := 1 + 1 + 2 * maxTasks
/-- At most one ask per read, in the one look a step makes. -/
def maxReads : Nat := 32
/-- `nux-plan`'s `MAX_SENDS`, the most told sends a record holds. -/
def maxSends : Nat := 256
/-- The most numbers one step takes from the counter: a `note` when the
record starts, an instance and a `note` for each `go` of each action it
runs (a send takes one id), a `note` when it ends, at most one ask per
read, and an answer to an `assigned(...)` read may flush up to
`MAX_SENDS` held `exposed` sends, an id each. -/
def maxStepNumbers : Nat := 2 + 2 * maxRequests * maxStepActions + maxReads + maxSends
def maxCounter : Nat := 2 ^ 62
/-- The highest generation, as `nux-plan`'s `MAX_GENERATION` says. -/
def maxGeneration : Nat := 2 ^ 30
def endNumbers : Nat := 2
def maxOpenCounter : Nat := maxCounter - endNumbers

/-- Whether the requests, applied in order over `depth` routes presented,
never present more than `maxPresented` at once: a `go` adds one (a
replacing one leaves at least one), a `back` takes one away and a dismiss
leaves none. As the Rust's held requests count them. -/
def presentedFits (depth : Nat) : List Ready → Bool
  | [] => true
  | r :: rest =>
    let depth := match r with
      | .go _ false _ => depth + 1
      | .go _ true _ => max depth 1
      | .back => depth - 1
      | .dismiss _ => 0
      | _ => depth
    depth ≤ maxPresented && presentedFits depth rest

inductive Side where
  | client | server

def Side.name : Side → String
  | .client => "client"
  | .server => "server"

def Side.isClient : Side → Bool
  | .client => true
  | .server => false

def Place.isServer : Place → Bool
  | .server => true
  | .client => false

/-- Which fact a `known` item gives. -/
inductive FactTarget where
  | here | clear
  | fact (f : Nat)
  deriving BEq

/-- A value a copy is given beside the record: a slot the plan saves, its
value as the server has it, and the moment it changed on the device that
saved it (the Rust's `GivenValue`). -/
structure GivenValue where
  slot : Nat
  value : Value
  changed : Int

/-- One new value in a `known`, with its moments as the host gave them. -/
inductive KnownItem where
  | resource (r : Nat) (state : ResourceState) (changed : Int)
  | fact (target : FactTarget) (value : Value) (changed : Int) (becameTrue : Option Int)

/-- What a `scene` reaches, as the Rust worked it out over the view, which
the model does not hold: nothing at the root (component actions, in the
instance heard or the ones above it, that end without reaching a route's
prop), the root action a route's action prop names with its arguments, or
a trip in the handler's arguments, a component action, a value an arm
hands ahead, or starting an instance's view. Only read once step 1 has
admitted the event. -/
inductive SceneDoes where
  | refused
  | none
  | root (action : Nat) (args : List Value)
  | trip

/-- What came back for a send into a mutation: the fields of its extern's
answer type, or a failure. -/
inductive Reply where
  | value (fields : List Value)
  | failure (f : Failure)

/-- What happened. -/
inductive EventKind where
  | start (entry : Nat) (fields : List Value)
  /-- `heard` is the text the Rust transcript writes for the path and the
  handler or engine event the `scene` names. -/
  | scene (inst : Nat) (heard : String) (values : List Value) (does : SceneDoes)
  | closed (inst : Nat)
  /-- The answer to a send into a mutation. -/
  | reply (call : Id) (reply : Reply)
  | known (items : List KnownItem)
  | wake
  /-- The host that has just taken the record, with items as a `known`
  carries them, and the saved values a copy was given, each with the
  moment it changed. -/
  | arrive (items : List KnownItem) (values : List GivenValue := [])
  /-- The session's environment, its fields' values in order. -/
  | environment (values : List Value)
  /-- Where a presented instance is shown, its fields' values in order: its
  four insets, its width and its height, then whether it is the top of its
  native page. -/
  | place (inst : Nat) (values : List Value)
  /-- One living instance of a `transferable` component carried from one
  use to another: the presented instance the use it went into is under,
  then the text the Rust transcript writes for the path to it; the same
  for the use it came from; and whether the Rust's step 1 takes it, which
  turns on the view the model does not keep (`carried_taken`). -/
  | carried (into : Nat) (intoPath : String) (from_ : Nat) (fromPath : String) (taken : Bool)
  /-- A client opened a copy of the record at this generation: a Client
  Experience is open. Server only, for a started record; it carries
  nothing. -/
  | opened
  /-- An opened link's address, handed by a client: the path, then an
  optional `?query`, as the host has it. -/
  | navigate (address : String)
  /-- A host's newer answers for reads, landed together: each the read,
  the arguments it answers, and what came back. -/
  | refreshed (answers : List (Nat × List Value × Reply))

def EventKind.name : EventKind → String
  | .start .. => "start"
  | .scene .. => "scene"
  | .closed .. => "closed"
  | .reply .. => "reply"
  | .known .. => "known"
  | .wake => "wake"
  | .arrive .. => "arrive"
  | .environment _ => "environment"
  | .place .. => "place"
  | .carried .. => "carried"
  | .opened => "opened"
  | .navigate _ => "navigate"
  | .refreshed _ => "refreshed"

/-- An event in its envelope: `now`, the side, and what step 1 needs, the
plan's name and the record's generation. -/
structure Event where
  now : Int
  side : Side
  plan : UInt64
  generation : Nat
  kind : EventKind

/-- Why a record ended. -/
inductive Ending where
  | finished
  | exited
  | fault (code : FaultCode)
  /-- A call's record answered its send with these fields. -/
  | answered (fields : List Value)
  /-- A call the record made failed, and the record with it. -/
  | failed (failure : Failure)
  /-- The step that took its `start` changed nothing: the start did not
  happen, and its one effect is this ending. -/
  | unstarted
  /-- The loop over the tasks and what is owed ran out of fuel, which `loop`
  shows it cannot. Only the model has it, so a case where it happened would
  disagree with the Rust. -/
  | outOfFuel

def Ending.name : Ending → String
  | .finished => "finished"
  | .exited => "exited"
  | .fault code => code.name
  | .answered _ => "answered"
  | .failed _ => "failed"
  | .unstarted => "unstarted"
  | .outOfFuel => "lean.out_of_fuel"

inductive NoteKind where
  | started | shown | ended

def NoteKind.name : NoteKind → String
  | .started => "started"
  | .shown => "shown"
  | .ended => "ended"

/-- What a step asks the host to do. A note's id is the record's id, its
generation and a number from its counter. -/
inductive Effect where
  | present (route inst : Nat) (presentation : Presentation)
  | pop (inst : Nat)
  | dismiss (reason : Option String)
  | «end» (reason : Ending)
  | note (kind : NoteKind) (record generation counter : Nat)
  /-- Perform a send into a mutation under this id, where its declaration
  runs; every call is awaited. -/
  | call (id : Id) (ext : Nat) (place : Place) (args : List Value) (awaited : Bool)
  /-- Send `wake` at this moment, or none. -/
  | wakeAt («at» : Option Int)
  /-- The slots saved as the person goes that the step changed, each with
  its new value, and the record's generation. -/
  | save (generation : Nat) (slots : List (Nat × Value))
  /-- Step 13. On a client: this copy has ended its Client Experience, so
  its ending is said; the record is not ended. On the server: the record is
  offered to the person's clients, and the server keeps it. -/
  | handOver

/-- Whether a host on `side` may be asked for this effect: the server never
presents and never calls a `client` declaration (section 7). -/
def Effect.allowedOn (side : Side) : Effect → Bool
  | .present .. => side.isClient
  | .call _ _ place _ _ => side.isClient || place.isServer
  | _ => true

/-- Whether a request may apply on `side`: the one it would emit is
allowed there (`Effect.allowedOn`), and the server never keeps a told send
of a `client` declaration. -/
def Ready.allowedOn (side : Side) : Ready → Bool
  | .go .. => side.isClient
  | .send _ place _ => side.isClient || place.isServer
  | .sendInto _ _ _ place _ => side.isClient || place.isServer
  | _ => true

/-- One presented route. (`instance` is a word Lean keeps, so `inst`.) -/
structure Presented where
  route : Nat
  inst : Nat

/-- What caused a told send that the action a task's firing ran made: the
task, the moment the firing that ran the action was armed, the first moment
the firing may happen, which names it within that arming (the beat, for
`every`; for any other schedule, which fires once an arming, the arming, or
just after the last firing when the task was armed again at that firing's
moment), and which told send of that run it is, from 0 (working choice
22). -/
structure Cause where
  task : Nat
  armed : Int
  due : Int
  index : Nat

/-- A told send not yet delivered: its id, its declaration, its field
values and, when a task's firing made it, its cause. -/
structure Sent where
  id : Id
  send : Nat
  fields : List Value
  cause : Option Cause := none

/-- An `exposed(name)` send held while its `assigned(name, ...)` read has no
answer yet: saved with the record, released into `Record.sends` (taking its
id then) when that read's answer lands, and dropped if the record ends before
any answer. -/
structure HeldExposure where
  read : Nat
  send : Nat
  fields : List Value
  cause : Option Cause := none

/-- Where a task is. Armed keeps the moment it armed (or started again at
its key's change) and, for `after` a moment, the moment once read; when it
next comes due is `nextDue`, not kept. Due: it came due, armed since
`at`, and its action waits for a client that can run it. -/
inductive TaskState where
  | idle
  | armed («at» : Int) (due : Option Int)
  | due («at» : Int)
  | spent
  deriving BEq

/-- Whether a task keeps a record open: armed or due. -/
def TaskState.isOpen : TaskState → Bool
  | .armed .. | .due _ => true
  | _ => false

def TaskState.isDue : TaskState → Bool
  | .due _ => true
  | _ => false

/-- A task in the record: where it is, the moment it last fired, and its
key's last value while it is not idle. -/
structure TaskRecord where
  state : TaskState := .idle
  fired : Option Int := none
  key : Option Value := none
  deriving BEq

/-- The moment an armed task comes due (the Rust's `next_due`): `after` a
length, that long after `at`; `after` a moment, the moment kept; `every` a
length, the first beat (`at` plus a whole number of lengths, at least one)
strictly after its last firing, or the first when it last fired before
`at`; `change`, `at`. Saturating. -/
def nextDue (row : TaskRow) («at» : Int) (due : Option Int) (fired : Option Int) : Option Int :=
  match row.schedule with
  | .after ms => some (saturateI64 («at» + ms))
  | .afterMoment _ => due
  | .every ms =>
    let ms := max ms 1
    let beats := match fired with
      | some f => if f ≥ «at» then (f - «at») / ms + 1 else 1
      | none => 1
    some (saturateI64 («at» + beats * ms))
  | .change => some «at»

/-- Whether a value is one a key may hold: a string (an enum's value among
them, as its word), a number or a boolean. -/
def isKey : Value → Bool
  | .text _ | .number _ | .bool _ => true
  | _ => false

/-- The entry's `do`, owed since the `start`: its arguments and the moment
of the `start`, which its deadline is counted from (`owedDeadline`). -/
structure OwedEntry where
  args : List Value
  since : Int

/-- The deadline of the entry's `do` owed since `since`: plus the entry's
`within`, saturating as every sum of moments does. The one place a
deadline is worked out: the step owing it, the schedule and loading all ask
this, so none recovers a moment by undoing a sum. `none` for an entry with
no `within` or a row the plan lacks, and while a Client Experience is open
(`isOpen`, the record's mark): then the deadline of what is owed does not
count. -/
def owedDeadline (p : Plan) (entry : Option Nat) (since : Int) (isOpen : Bool := false) : Option Int :=
  if isOpen then none else
  ((entry >>= (p.entries[·]?)) >>= (·.within)).map fun ms => saturateI64 (since + ms)

/-- What a record owes a client, as the Rust keeps it: the entry's `do`,
owed only by the `start`, so there is at most one. The action it runs and
its `else` are the ones the entry's row names (`Owed.rows`). -/
structure Owed where
  entry : Option OwedEntry := none

/-- Where in what is owed: the entry's `do`, its one item. -/
inductive OwedAt where
  | entry

def Owed.isEmpty (o : Owed) : Bool := o.entry.isNone

def Owed.length (o : Owed) : Nat := if o.entry.isSome then 1 else 0

/-- Every item, in step 9's order. -/
def Owed.items (o : Owed) : List OwedAt :=
  if o.entry.isSome then [OwedAt.entry] else []

/-- The action the item at `a` runs and its `else`: the record's entry's
`do` and `else`. -/
def Owed.rows (p : Plan) (entry : Option Nat) (o : Owed) : OwedAt → Option (Nat × Option Nat)
  | .entry => o.entry >>= fun _ => (entry >>= (p.entries[·]?)).map fun row => (row.action, row.«else»)

/-- The deadline of the item at `a` (`owedDeadline`), none while the
record is open. -/
def Owed.deadline (p : Plan) (entry : Option Nat) (isOpen : Bool) (o : Owed) : OwedAt → Option Int
  | .entry => o.entry >>= fun e => owedDeadline p entry e.since isOpen

/-- Every item's deadline, in step 9's order. -/
def Owed.deadlines (p : Plan) (entry : Option Nat) (isOpen : Bool) (o : Owed) : List (Option Int) :=
  o.items.map (o.deadline p entry isOpen)

/-- The item at `a` leaves. -/
def Owed.remove (o : Owed) : OwedAt → Owed
  | .entry => { o with entry := none }

/-- Where an action came up from, for run or owe: an entry's `do` (and
whether the entry has a `within`), the owed list, an `else`, a task's
action, or an event's own action. -/
inductive Source where
  | start (within : Bool)
  | owed
  | «else»
  | scene
  | closed
  /-- The `then` of the mutation a reply lands in. -/
  | reply
  /-- A task's action. -/
  | task

/-- An action's deadline as run or owe sees it: none, still to come, or
come (`now` at or past it). -/
inductive DeadlineIs where
  | none
  | later
  | come
  deriving DecidableEq

/-- What run or owe does with an action. -/
inductive Verdict where
  | run
  | runElse
  | owe
  | drop
  deriving DecidableEq

/-- Everything run or owe reads. -/
structure Situation where
  source : Source
  deadline : DeadlineIs
  needsClient : Bool
  presents : Bool
  side : Side
  presented : Bool
  here : Bool
  clear : Bool
  /-- Whether this step's event is `arrive`. -/
  arriving : Bool := false
  /-- Whether a Client Experience is open. -/
  «open» : Bool := false

/-- Run or owe (section 4), the one place it is decided. Presses and closes
skip the test; a reply's `then` does too, unless nothing is presented and
it presents. An entry's `do` and an `else` that need a client, and
everything owed, take it. The test: at or past the deadline the
`else` runs; a client host where `here` is true and something is presented
or `clear` is true runs it, and so does a client for an entry with no
`within`, for which `begin` found `here` and `clear` true (section 6);
otherwise it is owed with a deadline and dropped without one, except while
a Client Experience is open: then what could be owed (an entry's `do`, or
what is owed already) is owed. A task's action that needs a
client takes it too, with no deadline: dropped there means the task stays
due. Late on arrival: what is owed whose deadline has come is dropped on a
client's `arrive`, and its `else` does not run. -/
def verdict (x : Situation) : Verdict :=
  let owable := match x.source with
    | .start _ | .owed => true
    | _ => false
  let arrivingLate := (x.source matches .owed) && (x.side matches .client) && x.arriving
  let test := fun (begun : Bool) =>
    if x.deadline = .come then (if arrivingLate then Verdict.drop else .runElse)
    else if (x.side matches .client) && (begun || (x.here && (x.presented || x.clear))) then .run
    else if x.deadline = .later || (x.«open» && owable) then .owe
    else .drop
  match x.source with
  | .scene | .closed => .run
  | .reply => if x.presents && !x.presented then test false else .run
  | .start within => if x.needsClient then test (!within) else .run
  | .«else» | .task => if x.needsClient then test false else .run
  | .owed => test false

/-- A record. Its derives (with their marks and horizon) are kept beside its
slots, as the Rust's state keeps them; they are never saved. -/
structure Record where
  plan : UInt64
  version : Nat
  id : Nat
  generation : Nat
  /-- The next number for an id. -/
  counter : Nat
  entry : Option Nat
  slots : List Value
  derives : List Value
  /-- Bottom first. -/
  presented : List Presented
  firstShown : Option Int
  ended : Option Ending
  /-- In the order they were written. -/
  sends : List Sent
  /-- `exposed(...)` sends held while their `assigned(...)` read is
  unanswered, in the order they were written. -/
  heldExposures : List HeldExposure := []
  marks : List (Option Mark)
  /-- What each derive read of what is known: worked out, not saved, as the
  derives are. -/
  seen : List Seen
  /-- One per derive row: the moment a derive marked as a fact last became
  true. -/
  stamps : List (Option Int)
  horizon : Option Int
  /-- The `now` of the last step. -/
  now : Option Int
  /-- The moment last asked for. -/
  wake : Option Int
  known : Known
  owed : Owed
  /-- One per task row. -/
  tasks : List TaskRecord := []
  /-- One per mutation row. -/
  mutations : List MutationRecord := []
  /-- One per read row. -/
  reads : List ReadRecord := []
  /-- Each read's arguments as the last pass worked them out, `none` while
  its `when` is false: worked out, not saved, as the derives are. -/
  asking : List (Option Value) := []
  /-- A client opened a copy at this generation: a Client Experience is
  open. -/
  «open» : Bool := false
  /-- The server gave a copy out at this generation and has not heard it
  opened. -/
  given : Bool := false
  /-- Started at rest, its `started` note not made yet: number 0 is kept
  for it, made when the first task's action runs (`sayStarted`). -/
  unsaid : Bool := false

/-- The stack as the step reads it: the presented routes, or in a plan
with a router (`router` its slot) the router's entries, each entry's id its
instance and its row of `stackRoutes` its route. -/
def Record.stackAt (router : Option Nat) (r : Record) : List Presented :=
  match router with
  | none => r.presented
  | some slot => (Router.entries ((r.slots[slot]?).getD .none)).map fun (inst, route) => { route, inst }

def Record.stack (p : Plan) (r : Record) : List Presented := r.stackAt p.router

def Record.state (r : Record) : State :=
  { slots := r.slots, derives := r.derives, marks := r.marks, seen := r.seen, stamps := r.stamps, horizon := r.horizon,
    mutations := r.mutations, asks := r.reads, asking := r.asking }

/-- Setting the state leaves the mutations and the reads' facts: they
change only as requests apply, after the commit, as replies land and in
the look. -/
def Record.setState (r : Record) (st : State) : Record :=
  { r with slots := st.slots, derives := st.derives, marks := st.marks, seen := st.seen, stamps := st.stamps,
           horizon := st.horizon, asking := st.asking }

/-- The `now` a record's derives were worked out at: its last step's, or 0
for a record never stepped. -/
def Record.clock (r : Record) : Int := r.now.getD 0

/-- Whether it awaits anything: a send into a mutation out or waiting, a
read's ask out, or a read's scheduled retry backoff deadline. -/
def Record.awaits (r : Record) : Bool :=
  r.mutations.any MutationRecord.pending || r.reads.any (fun x => x.out.isSome || x.retryAt.isSome)

/-- A record that has not started: each slot at its starting value, knowing
`known`, every task idle, and the derives worked out at its clock (`now`, or
the moment 0). Each read starts empty but for one its host already holds an
answer for (`held`), which lands where the derives are worked out
(`recompute`). -/
def Record.made (p : Plan) (id : Nat) (known : Known) (held : List HeldAnswer) (now : Option Int) :
    Except Trip Record := do
  let slots ← startSlots p
  let mutations := List.replicate p.mutations.size {}
  let reads := List.replicate p.reads.size {}
  let st ← recompute p ⟨now.getD 0, known⟩
    { slots, derives := [], stamps := List.replicate p.derives.size none, mutations, asks := reads } false held
  pure { plan := p.name, version := p.version, id, generation := 0, counter := 0, entry := none,
         slots := st.slots, derives := st.derives, presented := [], firstShown := none,
         ended := none, sends := [], marks := st.marks, seen := st.seen, stamps := st.stamps,
         horizon := st.horizon, now, wake := none, known,
         owed := {}, mutations, reads := st.asks, asking := st.asking,
         tasks := List.replicate p.tasks.size {} }

/-- A new record knowing only the facts' starting values. -/
def Record.new (p : Plan) (id : Nat) : Except Trip Record := do
  Record.made p id (← Known.start p) [] none

/-- A new record for a `start`, made at `now` with what its host knows and
the answers it holds for reads, so its start reads them (a provisional
choice: a new record is made with what its host knows). -/
def Record.make (p : Plan) (id : Nat) (known : Known) (held : List HeldAnswer) (now : Int) : Except Trip Record :=
  Record.made p id known held (some now)

/-- Step 2 for a `known`: the values and moments replace the stored ones. -/
def Known.learn (k : Known) : KnownItem → Known
  | .resource r state changed => { k with resources := k.resources.set r ⟨state, some changed⟩ }
  | .fact .here value changed becameTrue => { k with here := ⟨value, some changed, becameTrue⟩ }
  | .fact .clear value changed becameTrue => { k with clear := ⟨value, some changed, becameTrue⟩ }
  | .fact (.fact f) value changed becameTrue => { k with facts := k.facts.set f ⟨value, some changed, becameTrue⟩ }

/-- Whether the plan marks fact row `f` holder-owned. -/
def Plan.factHolder (p : Plan) (f : Nat) : Bool := (p.facts[f]?.map (·.holder)).getD false

/-- Whether the plan marks resource row `r` holder-owned. -/
def Plan.resourceHolder (p : Plan) (r : Nat) : Bool := (p.resources[r]?.map (·.holder)).getD false

/-- Whether a holder of a record, her device or the server, keeps its own
of the row an item names, which the record takes whole when it changes
hands and never compares with what it held: `here` and `clear` always,
and a fact or resource row the plan marks holder-owned (the Rust's
`holders_own`). -/
def holdersOwn (p : Plan) : KnownItem → Bool
  | .fact .here .. | .fact .clear .. => true
  | .fact (.fact f) .. => p.factHolder f
  | .resource r .. => p.resourceHolder r

/-- What a holder hands in on an `arrive`: each holder-owned row it has
learned, as it has it, in row order (`here`, `clear`, the facts, the
resources). A row it never learned is not handed in (the Rust's
`holders_items`). -/
def holdersItems (p : Plan) (k : Known) : List KnownItem :=
  let fact (target : FactTarget) (held : FactKnown) : List KnownItem :=
    match held.changed with
    | some c => [.fact target held.value c held.becameTrue]
    | none => []
  let facts := (k.facts.mapIdx fun i held => if p.factHolder i then fact (.fact i) held else []).flatten
  let resources := (k.resources.mapIdx fun i held =>
    match held.changed with
    | some c => if p.resourceHolder i then [KnownItem.resource i held.state c] else []
    | none => []).flatten
  fact .here k.here ++ fact .clear k.clear ++ facts ++ resources

/-- The server's side of the give-back: each holder-owned `client`
resource open, with no moment, whatever was held; nothing else changes. An
`arrive` on the server does this as it gives back, and every record the
server starts holds it from its start (`begin` on the server,
`Record.forwarded`, and the server's step of a `start`, so a record made
fresh holds it too). The Rust's `Known::open_holders_own`. -/
def Known.openHolders (k : Known) (p : Plan) : Known :=
  { k with
    resources := k.resources.mapIdx fun i held =>
      match p.resources[i]? with
      | some row =>
        if !row.holder then held
        else match row.source with
          | .client => ⟨.«open», none⟩
          | _ => held
      | none => held }

/-- What is known as a record started on `side` holds it: on the server
with what only her device knows open (`Known.openHolders`), on a client as
handed in. -/
def Known.startedOn (k : Known) (p : Plan) : Side → Known
  | .server => k.openHolders p
  | .client => k

/-- Every holder-owned row back to its start, as a new record knows it, on
`side`: `here` and `clear` false, a marked fact its starting value, a
marked resource loading, none of them changed; on the server a marked
`client` resource is then open (`Known.openHolders`). An `arrive` does this
before it learns its items (the Rust's `Known::give_back_holders_own`). -/
def Known.giveBack (k : Known) (p : Plan) (side : Side) : Known :=
  let back : Known :=
    { k with
      here := .start (.bool false)
      clear := .start (.bool false)
      facts := k.facts.mapIdx fun i held =>
        match p.facts[i]? with
        | some row => if row.holder then ((p.data[row.start]?.map FactKnown.start).getD held) else held
        | none => held
      resources := k.resources.mapIdx fun i held =>
        match p.resources[i]? with
        | some row => if row.holder then ⟨.loading, none⟩ else held
        | none => held }
  back.startedOn p side

/-- Whether a type row is `boolean`. -/
def Plan.isBoolean (p : Plan) (ty : Nat) : Bool :=
  match p.types[ty]? with
  | some .boolean => true
  | _ => false

/-- Step 1 for one `known` item: it names a row, its value fits its type
(a resource is never handed in open), and its moments go together and are
not later than `now`. -/
def itemHolds (p : Plan) (now : Int) : KnownItem → Bool
  | .resource r state changed =>
    changed ≤ now &&
    match p.resources[r]? with
    | none => false
    | some row => match state with
      | .ready v => p.fits v row.ty
      | .«open» => false
      | _ => true
  | .fact target value changed becameTrue =>
    changed ≤ now &&
    let isBool := match target with
      | .fact f => (p.facts[f]?.map fun row => p.isBoolean row.ty).getD false
      | _ => true
    let fits := match target with
      | .fact f => (p.facts[f]?.map fun row => p.fits value row.ty).getD false
      | _ => match value with | .bool _ => true | _ => false
    fits && factHolds isBool value (some changed) becameTrue

/-- What a `known` item replaces, to find two for the same one. -/
def KnownItem.target : KnownItem → Option Nat × Option FactTarget
  | .resource r .. => (some r, none)
  | .fact t .. => (none, some t)

/-- Step 1 for a `known`: every item holds, and no two give the same
value. -/
def itemsHold (p : Plan) (now : Int) (items : List KnownItem) : Bool :=
  items.all (itemHolds p now) &&
    (items.map KnownItem.target).Pairwise (fun a b => !(a.1 == b.1 && a.2 == b.2)) |> decide

/-- Step 2 for an `arrive`'s given values: the ones it lays, in the order
given. A slot of the plan is looked at once: the first value naming it
decides, and is taken when the plan saves the slot and the value is of
its type; every later value naming it, and one naming no slot of the
plan, is held. A value held leaves its slot as the record has it, and
nothing given refuses the event or faults the record. The Rust also holds
one past what one value holds, or that would carry the event past
`MAX_EVENT_SIZE` or the slots past `MAX_STATE_SIZE`, charges its walks to
the step's budget while holding back a reserve for the rest of the step,
and once that share of the budget runs out holds every remaining value
without walking it; this model does not measure sizes or count work. The
moment each changed is not checked (`givenIn` holds one later than `now`
to `now`). -/
def givenKept (p : Plan) (values : List GivenValue) : List GivenValue :=
  (values.foldl (fun (acc : List Nat × List GivenValue) g =>
    match p.slots[g.slot]? with
    | some row =>
      if acc.1.contains g.slot then acc
      else (g.slot :: acc.1, if row.saved && p.fits g.value row.ty then g :: acc.2 else acc.2)
    | none => acc) ([], [])).2.reverse

/-- The values an `arrive` was given laid on their slots, in order (step 2
keeps those that fit, `givenKept`). -/
def Record.layGiven (r : Record) (values : List GivenValue) : Record :=
  { r with slots := values.foldl (fun slots g => slots.set g.slot g.value) r.slots }

/-- Hosts deliver a record's events in the order they happened: an event
whose `now` is earlier than the record's last step changes nothing. An
engineering choice of this model and the Rust, not the document's. -/
def inOrder (r : Record) (e : Event) : Bool := r.now.all (· ≤ e.now)

/-- The host delivered these told sends: they leave the record. Not an event and
not a step. -/
def Record.delivered (r : Record) (ids : List Id) : Record :=
  { r with sends := r.sends.filter fun s => !ids.contains s.id }

/-- What step 1 found an event to be for. -/
inductive Found where
  | start (entry action : Nat)
  | scene (does : SceneDoes)
  /-- The closed instance's position in the stack. -/
  | closed (position : Nat)
  /-- In a plan with a router, the closed entry's id: its row lets a swipe
  close it. -/
  | cut (inst : Nat)
  /-- The mutation a reply lands in, its send's position among those out,
  and what came back. -/
  | reply (mutation position : Nat) (reply : Reply)
  /-- The read whose ask out a reply answers, and what came back. -/
  | asked (read : Nat) (reply : Reply)
  | known (items : List KnownItem)
  | wake
  | arrive (items : List KnownItem) (values : List GivenValue)
  | environment
  | place
  | carried
  | opened
  /-- An address the root hears: its `on navigate` line's action, and the
  location the address matched. -/
  | navigate (action : Nat) (location : Value)
  /-- A host's newer answers, as the event carries them. -/
  | refreshed (answers : List (Nat × List Value × Reply))

/-- Whether an entry may start any number of times. -/
def Frequency.isAlways : Frequency → Bool
  | .always => true
  | _ => false

/-- Step 1 for a `navigate`, past the envelope: from a client, for a
started record, in a plan with a router whose root hears it, its line not
spent here (one that may start only once, or once in a span, and started
this very record), and the address gives a location. Found, it runs the
line's action with that location. -/
def checkNavigate (p : Plan) (r : Record) (side : Side) (address : String) : Option Found :=
  match side, r.entry, p.router, p.navigate with
  | .client, some started, some _, some entry =>
    match p.entries[entry]? with
    | none => none
    | some row =>
      if started == entry && !row.frequency.isAlways then none else
      (Address.matched? p address).map fun (route, params, query) =>
        .navigate row.action (Router.location route params query)
  | _, _, _, _ => none

/-- Step 1: is this event for this record? A `scene` or a `closed` comes
only from a client. -/
def check (p : Plan) (r : Record) (e : Event) : Option Found :=
  if e.plan != p.name || r.plan != p.name || e.generation != r.generation || r.ended.isSome ||
      !inOrder r e then
    none
  else
    match e.kind with
    | .start entry fields => do
      guard r.entry.isNone
      let row ← p.entries[entry]?
      let params ← p.params? row.action
      guard (p.admit fields params)
      pure (.start entry row.action)
    | .scene inst _ _ does => do
      guard (e.side matches .client)
      let _ ← (r.stack p).find? (·.inst == inst)
      guard (!(does matches .refused))
      pure (.scene does)
    | .closed inst => do
      guard (e.side matches .client)
      match p.router with
      | none => (r.presented.findIdx? (·.inst == inst)).map .closed
      | some _ =>
        -- In a plan with a router, only an entry whose row lets a swipe
        -- close it.
        let q ← (r.stack p).find? (·.inst == inst)
        guard (p.closes q.route)
        pure (.cut inst)
    | .reply call reply => do
      let sent : Option (Nat × Nat × Nat) := (List.range r.mutations.length).findSome? fun m => do
        let x ← r.mutations[m]?
        let position ← x.out.findIdx? (·.id == call)
        let out ← x.out[position]?
        pure (m, position, out.ext)
      -- A reply's values are the parts of the type it answers as: the
      -- mutation's, or the read's (`Plan.readAnswer?`).
      -- A record with a send or an ask out stays where it was made, and
      -- the server makes none through a `client` declaration.
      let ours (ext : Nat) : Bool :=
        e.side.isClient || (match p.externs[ext]? with
          | some (x : ExternRow) => x.place.isServer
          | none => false)
      match sent with
      | some (m, position, ext) =>
        guard (ours ext)
        match reply with
        | .value fields => guard (p.admitAs fields (← p.mutations[m]?).ty)
        | .failure _ => pure ()
        pure (.reply m position reply)
      | none =>
        let q ← (List.range r.reads.length).find? fun q => (r.reads[q]? >>= (·.out)) == some call
        let row ← p.reads[q]?
        guard (ours row.source)
        -- An answer to a read that states its own type, which the one
        -- answering cannot know, is taken when it is not of that type, and
        -- lands as a failure with the code `shape`; a source that declares
        -- its type is answered as it says.
        let ty ← p.readAnswer? q
        match reply, row.answer with
        | .value fields, none => guard (p.admitAs fields ty)
        | _, _ => pure ()
        pure (.asked q reply)
    | .known items => do
      guard r.entry.isSome
      guard (itemsHold p e.now items)
      pure (.known items)
    | .wake => do
      guard r.entry.isSome
      guard (r.wake == some e.now)
      pure .wake
    | .arrive items given => do
      guard r.entry.isSome
      guard (itemsHold p e.now items)
      pure (.arrive items given)
    | .environment _ => do
      guard (e.side matches .client)
      guard r.entry.isSome
      pure .environment
    | .place inst _ => do
      guard (e.side matches .client)
      let _ ← (r.stack p).find? (·.inst == inst)
      pure .place
    -- Which uses are live, and which left in the latest change of the
    -- stack, is the view's: the Rust says whether it takes the event.
    | .carried _ _ _ _ taken => do
      guard (e.side matches .client)
      guard taken
      pure .carried
    -- Working choice 18: an `opened` does not ask that anything is owed.
    | .opened => do
      guard r.entry.isSome
      guard (e.side matches .server)
      pure .opened
    | .navigate address => checkNavigate p r e.side address
    -- A host's newer answers: for a started record, each for a read of the
    -- plan named once, on the server none of a `client` source's reads, each
    -- reply one the read would take as the reply to its ask, and at least
    -- one for the arguments its read has now, as the last pass worked them
    -- out: an event that would land nothing is refused.
    | .refreshed answers => do
      guard r.entry.isSome
      let reads := answers.map (·.1)
      guard (reads.eraseDups.length == reads.length)
      for (q, _, reply) in answers do
        let row ← p.reads[q]?
        guard (e.side.isClient || (match p.externs[row.source]? with
          | some (x : ExternRow) => x.place.isServer
          | none => false))
        let ty ← p.readAnswer? q
        match reply, row.answer with
        | .value fields, none => guard (p.admitAs fields ty)
        | _, _ => pure ()
      guard (answers.any fun (q, args, _) => (r.asking[q]?).join == some (.record args))
      pure (.refreshed answers)

/-- A step under way, past step 1, on `side`. Every effect it holds is
allowed there (`Effect.allowedOn`): the type says so, and `emit`, the one
way an effect joins, asks for it. -/
structure Stepping (side : Side) where
  now : Int
  record : Record
  effects : Array Effect
  allowed : ∀ e ∈ effects, e.allowedOn side = true
  /-- Whether this step's event is `arrive`. -/
  arriving : Bool := false
  /-- The values an `arrive` was given that changed a slot, each with the
  moment it changed: a task they switch on arms from it (`givenIn`), and
  step 13 does not save them back (`Stepping.save`). -/
  given : List GivenValue := []
  /-- Whether this is the one look at the tasks right after the given
  values are laid (`armGiven`), the only arming that may be backdated. -/
  backdate : Bool := false
  /-- The task whose firing runs the action now, the moment that firing was
  armed and what names the firing within that arming: what causes its
  told sends. -/
  firing : Option (Nat × Int × Int) := none
  /-- How many told sends the action running now has made. -/
  told : Nat := 0
  /-- Whether the generation rises at the end of this step. -/
  raise : Bool := false
  /-- Whether this step takes a `start`, by an event or at rest. -/
  starting : Bool := false
  /-- In a plan with a router: its slot and each stack route's
  presentation, and the stack as the step began or as it was last compared
  (`flush`). -/
  router : Option (Nat × Array Presentation) := none
  before : List Presented := []

namespace Stepping

variable {side : Side}

/-- A step on `side` at `now` for this record, before it has done
anything. -/
def begin (now : Int) (side : Side) (record : Record) : Stepping side :=
  { now, record, effects := #[], allowed := by simp }

def env (s : Stepping side) : Env := ⟨s.now, s.record.known⟩

def setState (s : Stepping side) (st : State) : Stepping side := { s with record := s.record.setState st }

/-- An effect joins: one the side allows, which for every effect but a
`present` or a call is so by its form. -/
def emit (s : Stepping side) (effect : Effect) (h : effect.allowedOn side = true := by rfl) : Stepping side :=
  { s with
    effects := s.effects.push effect
    allowed := fun e he => by
      rcases Array.mem_push.mp he with he | rfl
      · exact s.allowed e he
      · exact h }

/-- The next number from the counter. -/
def take (s : Stepping side) : Nat × Stepping side :=
  (s.record.counter, { s with record := { s.record with counter := s.record.counter + 1 } })

/-- The next id: the record's id, its generation, and the next number. -/
def nextId (s : Stepping side) : Id × Stepping side :=
  let (n, s) := s.take
  (⟨s.record.id, s.record.generation, n⟩, s)

def note (s : Stepping side) (kind : NoteKind) : Stepping side :=
  let (n, s) := s.take
  s.emit (.note kind s.record.id s.record.generation n)

/-- In a plan with a router, the stack now compared with the stack as the
step began or as it was last compared, by instance: one `pop` for each that
left, top first, then one `present` for each that came, bottom first, with
its row's presentation; the first time the stack is not empty, the record's
first moment shown and the `shown` note. -/
def flush (s : Stepping side) : Stepping side :=
  match s.router with
  | none => s
  | some (slot, presentations) =>
    let after := s.record.stackAt (some slot)
    let before := s.before
    let kept := fun (l : List Presented) (q : Presented) => l.any (·.inst == q.inst)
    let s := (before.reverse.filter (!kept after ·)).foldl (fun s q => s.emit (.pop q.inst)) s
    let s := (after.filter (!kept before ·)).foldl (fun s q =>
      let presentation := (presentations[q.route]?).getD .push
      if h : (Effect.present q.route q.inst presentation).allowedOn side = true then
        s.emit (.present q.route q.inst presentation) h
      else s) s
    let s := if !after.isEmpty && s.record.firstShown.isNone then
        { s with record := { s.record with firstShown := some s.now } }.note .shown
      else s
    { s with before := after }

/-- End the record: close whatever is presented, note it, and say why. Its
derives are dropped, and so is everything owed, and its sends into
mutations out or waiting, and every read's ask out (what landed stays, and
the reads' arguments, worked out with the derives, go with them);
every task is idle (keeping the moment it last fired, its key dropped) and
no wake is asked for. -/
def finish (s : Stepping side) (reason : Ending) : Stepping side :=
  let s := if s.record.presented.isEmpty then s
    else { s with record := { s.record with presented := [] } }.emit (.dismiss none)
  -- In a plan with a router: what the step changed first, then one
  -- `dismiss` for a stack not empty, which the end empties.
  let s := match s.router with
    | none => s
    | some (slot, _) =>
      let s := s.flush
      if (s.record.stackAt (some slot)).isEmpty then s
      else { s with before := [], record := { s.record with
        slots := s.record.slots.modify slot Router.emptied } }.emit (.dismiss none)
  -- An unstarted record makes no note; its number is kept.
  let s := match reason with
    | .unstarted => s.take.2.emit (.end reason)
    | _ => (s.note .ended).emit (.end reason)
  let tasks := s.record.tasks.map fun k => { k with state := .idle, key := none }
  let mutations := s.record.mutations.map fun x => { x with out := [], waiting := [] }
  let reads := s.record.reads.map (fun x => x.dropOut.clearRetry)
  let r := { s.record with
    ended := some reason, derives := [], marks := [], seen := [], owed := {}, heldExposures := [],
    mutations, reads, asking := [], «open» := false, given := false }
  { s with record := { r with horizon := none, wake := none, tasks } }

/-- Whatever ends the record, it has ended for that reason. -/
theorem finish_ended (s : Stepping side) (reason : Ending) : (s.finish reason).record.ended = some reason := by
  unfold finish
  cases reason <;> rfl

/-- Before a task's action runs: the `started` note of a start at rest
not yet made, under number 0, which the start kept for it, at the
generation of the copy that makes it, so a host hears it as it hears that
copy's other notes; the counts take it once whichever copy makes it. -/
def sayStarted (s : Stepping side) : Stepping side :=
  if s.record.unsaid then
    let s := { s with record := { s.record with unsaid := false } }
    s.emit (.note .started s.record.id s.record.generation 0)
  else s

/-- Rule 1's comparison of the slots' starting values with the slots, the
`i`th first: the router's slot (`router`) by its entries alone
(`Router.sameStack`), every other slot whole. -/
def sameSlots (router : Option Nat) (i : Nat) : List Value → List Value → Bool
  | [], [] => true
  | a :: as, b :: bs =>
    (if router == some i then Router.sameStack a b else a == b) && sameSlots router (i + 1) as bs
  | _, _ => false

/-- Whether `slots` are the plan's starting values (`sameSlots`), the
router's next id not looked at; an error when a starting value trips (the
Rust's `state::at_starting_values`). Rule 1 asks it of a start, and
loading of a record that has not started: the one comparison for both. -/
def atStart (p : Plan) (slots : List Value) : Except Unit Bool :=
  match startSlots p with
  | .ok start => pure (sameSlots p.router 0 start slots)
  | .error _ => throw ()

/-- Rule 1 of step 10: whether a `start` step changed nothing: no send
told, no call asked for, and every slot at the value the record was made
with, its starting value (`atStart`): a record that has not started loads
only so. With `exited`, the record ended by an `exit` the author wrote,
which takes every page away: the router's slot is compared with its stack
emptied (`Router.emptied`), so the pages up when the `exit` ran are not
something the start left behind (the Rust's `changed_nothing`). -/
def changedNothing (s : Stepping side) (p : Plan) (exited : Bool := false) : Except Unit Bool :=
  if !s.record.sends.isEmpty || s.effects.any (· matches .call ..) then pure false else
  let slots := match p.router, exited with
    | some i, true => s.record.slots.modify i Router.emptied
    | _, _ => s.record.slots
  atStart p slots

/-- Step 10: with nothing presented, nothing awaited, no task armed or due
and nothing owed the record has finished; a call's record whose send waits
for an answer and has none ends in a tripped check instead. In an
Experience plan, a `start` step (`starting`) that changed nothing ends
`unstarted`, its effects only that ending (rule 1). -/
def finishIfIdle (s : Stepping side) (p : Plan) (starting : Bool := false) : Stepping side :=
  if (s.record.stack p).isEmpty && !s.record.awaits && !s.record.tasks.any (·.state.isOpen) &&
      s.record.owed.isEmpty
  then
    let waitsForAnswer := ((s.record.entry >>= (p.entries[·]?)) >>= (·.answer)).isSome
    if waitsForAnswer then s.finish (.fault .actionCheck)
    else if starting && !p.server then
      match s.changedNothing p with
      | .ok true => ({ s with effects := #[], allowed := by simp } : Stepping side).finish .unstarted
      | .ok false => s.finish .finished
      | .error _ => s.finish (.fault .actionCheck)
    else s.finish .finished
  else s

/-- An `exit` the author wrote ends the record. In the step that takes a
`start` of an Experience plan, by an event or at rest, a start that changed
nothing (`changedNothing`) did not happen, an `exit` in it too: it ends
`unstarted`, its effects only that ending, nothing presented, as step 10's
rule 1 ends one. The `exit` takes every page away, so in a plan with a
router its stack is compared emptied and is left so, its next id kept, and
nothing is popped or dismissed. A fault is still a fault. An `exit` after
something changed is a counted start that exited (the Rust's `exited`). -/
def finishExited (s : Stepping side) (p : Plan) : Stepping side :=
  if s.starting && !p.server then
    match s.changedNothing p (exited := true) with
    | .ok true =>
      let r := { s.record with presented := [] }
      let r := match s.router with
        | none => r
        | some (slot, _) => { r with slots := r.slots.modify slot Router.emptied }
      ({ s with effects := #[], allowed := by simp, record := r, before := [] } : Stepping side).finish
        .unstarted
    | .ok false => s.finish .exited
    | .error _ => s.finish (.fault .actionCheck)
  else s.finish .exited

/-- Steps 2 and 6: when one of the entry's exit conditions holds, end the
record as exited (`finishExited`); when one trips, in a fault. `true` when
it ended. -/
def exitNow (p : Plan) (s : Stepping side) : Stepping side × Bool :=
  match s.record.entry with
  | none => (s, false)
  | some entry =>
    match exitHolds p s.env s.record.state entry with
    | .ok (false, _) => (s, false)
    | .ok (true, _) => (s.finishExited p, true)
    | .error code => (s.finish (.fault code), true)

/-- Read `q` owed a newer answer (`ReadRecord.refreshed`). -/
def refreshRead (s : Stepping side) (q : Nat) : Stepping side :=
  { s with record := { s.record with reads := s.record.reads.modify q ReadRecord.refreshed } }

/-- A `queue` mutation's next waiting send is made, when nothing is out:
its call under a new id. One the side does not allow is left waiting: a
send is made on the side its record was on when it was queued. -/
def advance (s : Stepping side) (p : Plan) (m : Nat) : Stepping side :=
  match s.record.mutations[m]? with
  | some x =>
    if x.nextReady then
      let (id, s') := s.nextId
      match x.advance id with
      | some (w, x) =>
        let place := (p.externs[w.ext]?.map (·.place)).getD .client
        if h : (Effect.call id w.ext place w.args true).allowedOn side = true then
          let s' := { s' with record := { s'.record with mutations := s'.record.mutations.set m x } }
          s'.emit (.call id w.ext place w.args true) h
        else s
      | none => s
    else s
  | none => s

/-- The library whose `assigned` and `exposed` declare and count experiments
(the Rust's `events::EXPERIMENTS`). -/
def experimentsLibrary : String := "nuxie/experiments"

/-- Whether an extern declaration is answered by `nuxie/experiments` under
`name`. -/
def isExperimentsExtern (p : Plan) (row : ExternRow) (name : String) : Bool :=
  match row.answeredBy with
  | .library lib => p.strings[lib]? == some experimentsLibrary && p.strings[row.name]? == some name
  | _ => false

/-- The experiment name of `send` with `fields` when it is
`nuxie/experiments`'s `exposed(name)` (the Rust's `exposed_experiment`). -/
def exposedExperiment (p : Plan) (send : Nat) (fields : List Value) : Option String := do
  let row ← p.externs[send]?
  guard (isExperimentsExtern p row "exposed")
  let parameters ← p.fieldsOf? row.params
  let at_ ← parameters.findIdx? fun parameter => p.strings[parameter.name]? == some "name"
  match fields[at_]? with
  | some (.text name) => if !Rules.blank name then some name else none
  | _ => none

/-- What read `q`'s arguments evaluate to with nothing read of the record or
world (the Rust's `state::constant_arguments`). -/
def constantArguments (p : Plan) (q : Nat) : Option (List Value) := do
  let row ← p.reads[q]?
  match evaluate p row.arguments {} none with
  | .ok out => match out.value with
    | .record values => some values
    | _ => none
  | .error _ => none

/-- The `nuxie/experiments::assigned(...)` read in `p` whose constant
experiment name equals `experiment`, if any (the Rust's `assigned_read_for`). -/
def assignedReadFor (p : Plan) (experiment : String) : Option Nat :=
  (List.range p.reads.size).find? fun q =>
    match p.reads[q]? >>= fun row => p.externs[row.source]? with
    | some ext =>
      isExperimentsExtern p ext "assigned" &&
      match constantArguments p q with
      | some (.text name :: _) => name == experiment
      | _ => false
    | none => false

/-- Step 5 for one request, resolved by the transaction and allowed on this
side (`commit`): it cannot fail. -/
def apply (p : Plan) (s : Stepping side) : (r : Ready) → r.allowedOn side = true → Stepping side
  | .go route replace presentation, h =>
    let s := if replace then
        match s.record.presented.getLast? with
        | some top => { s with record := { s.record with presented := s.record.presented.dropLast } }.emit (.pop top.inst)
        | none => s
      else s
    let (inst, s) := s.take
    let s := { s with record := { s.record with
      presented := s.record.presented ++ [({ route, inst } : Presented)]
      firstShown := s.record.firstShown.orElse fun _ => some s.now } }
    (s.emit (.present route inst presentation) h).note .shown
  | .back, _ =>
    match s.record.presented.getLast? with
    | some top => { s with record := { s.record with presented := s.record.presented.dropLast } }.emit (.pop top.inst)
    | none => s
  | .dismiss reason, _ => { s with record := { s.record with presented := [] } }.emit (.dismiss reason)
  | .exit, _ => s
  -- An answer ends the record after the others (`runAction`).
  | .answer _, _ => s
  | .send send place fields, h =>
    let cause := s.firing.map fun (task, armed, due) => ({ task, armed, due, index := s.told } : Cause)
    let s := { s with told := s.told + 1 }
    let emitClientCall (id : Id) (s : Stepping side) : Stepping side :=
      if side.isClient && !place.isServer then s.emit (.call id send place fields false) h else s
    match exposedExperiment p send fields >>= assignedReadFor p with
    | some read =>
      if (s.record.reads[read]?.map (·.value.isNone)).getD false then
        { s with record := { s.record with
          heldExposures := s.record.heldExposures ++ [({ read, send, fields, cause } : HeldExposure)] } }
      else
        let (id, s) := s.nextId
        let s := emitClientCall id s
        { s with record := { s.record with sends := s.record.sends ++ [({ id, send, fields, cause } : Sent)] } }
    | none =>
      let (id, s) := s.nextId
      let s := emitClientCall id s
      { s with record := { s.record with sends := s.record.sends ++ [({ id, send, fields, cause } : Sent)] } }
  | .sendInto ext m mode place args, h =>
    match s.record.mutations[m]? with
    | none => s
    | some x =>
      if x.makesNow mode then
        let (id, s) := s.nextId
        let s := { s with record := { s.record with
          mutations := s.record.mutations.modify m (·.send mode ext (some id) args) } }
        s.emit (.call id ext place args true) h
      else { s with record := { s.record with mutations := s.record.mutations.modify m (·.send mode ext none args) } }
  | .clearMutation m, _ =>
    let s := { s with record := { s.record with mutations := s.record.mutations.modify m MutationRecord.clear } }
    s.advance p m
  | .refresh q, _ => s.refreshRead q

/-- The look for read `q`: its facts catch up with its arguments as the
last pass worked them out. An ask out or active retry generation for other
arguments, or while its `when` is false, is dropped; a read in backoff waits
until `now ≥ retryAt`, then clears `retryAt` and dispatches the next attempt
preserving `retryAttempts` and `retryFor`. -/
def lookAt (p : Plan) (s : Stepping side) (q : Nat) : Stepping side :=
  match p.reads[q]?, s.record.reads[q]? with
  | some row, some x =>
    let args := (s.record.asking[q]?).join
    let x := if x.out.isSome && x.outFor != args then x.dropOut else x
    let x := if x.hasRetryState && x.retryFor != args then x.clearRetry else x
    let s := { s with record := { s.record with reads := s.record.reads.set q x } }
    match args with
    | none => s
    | some args =>
      let (wait, x, s) := match x.retryAt with
        | some due =>
          if s.now < due then (true, x, s)
          else
            let x := { x with retryAt := none }
            (false, x, { s with record := { s.record with reads := s.record.reads.set q x } })
        | none => (false, x, s)
      if wait then s else
      let place := (p.externs[row.source]?.map (·.place)).getD .client
      if x.out.isNone && (x.status (some args)).pending && (side.isClient || place.isServer) then
        let fields := match args with
          | .record fs => fs
          | _ => []
        let (id, s') := s.nextId
        if h : (Effect.call id row.source place fields true).allowedOn side = true then
          { s' with record := { s'.record with reads := s'.record.reads.modify q fun x =>
              { x with out := some id, outFor := some args } } }.emit (.call id row.source place fields true) h
        else s
      else s
  | _, _ => s

/-- The look, once in a step, after the values have settled (steps 7 to
9) and before step 10: every read, in the plan's order (`lookAt`). It
changes nothing a read is, so nothing worked out before it is behind. -/
def lookReads (p : Plan) (s : Stepping side) : Stepping side :=
  (List.range p.reads.size).foldl (lookAt p) s

/-- The derives, and the reads' `when`s and arguments with them, worked out
again at `now`. `true` when the record ended. -/
def rework (p : Plan) (s : Stepping side) : Stepping side × Bool :=
  match recompute p s.env s.record.state true with
  | .error _ => (s.finish (.fault .actionCheck), true)
  | .ok st => (s.setState st, false)

/-- The router's slot stored with that entry and every entry over it
removed, its next id kept (`Router.cut`): what a `closed` stores in a plan
with a router. Nothing else changes. -/
def cutRouter (s : Stepping side) (slot inst : Nat) : Stepping side :=
  { s with record := { s.record with slots := s.record.slots.modify slot (Router.cut · inst) } }

/-- Requests every one of which may apply on `side`. -/
abbrev Allowed (side : Side) := { ready : List Ready // ready.all (Ready.allowedOn side) = true }

/-- Steps 4 and 6, decided before anything applies: the transaction, then
the side's rule (on the server no `go` and no send of a `client`
declaration, told or into a mutation, whatever the record says: a tripped
check, as the Rust's `prepare`), then, unless the action asked for `exit`, the entry's exit
conditions over its new values. The new state, the requests ready to
apply, whether the record then ends as exited, and the exit conditions'
horizon. A trip in any lands nothing. -/
def commit (p : Plan) (s : Stepping side) (action : Nat) (args : Args) :
    Except FaultCode (State × Allowed side × Bool × Option Int) :=
  let answer := (s.record.entry >>= (p.entries[·]?)) >>= (·.answer)
  match transact p s.env s.record.state action args answer (side matches .server) with
  | .error _ => .error .actionCheck
  | .ok (st, ready) =>
    if !presentedFits s.record.presented.length ready then .error .actionCheck else
    if h : ready.all (Ready.allowedOn side) = true then do
      if ready.any Ready.isExit then pure (st, ⟨ready, h⟩, true, none) else
      match s.record.entry with
      | none => pure (st, ⟨ready, h⟩, false, none)
      | some entry =>
        let (holds, horizon) ← exitHolds p s.env st entry
        pure (st, ⟨ready, h⟩, holds, horizon)
    else .error .actionCheck

/-- The server commits an action, or releases a held exposure, on a record it
gave out and has not heard opened (working choice 19): the generation rises at
the end of the step. -/
def acted (s : Stepping side) : Stepping side :=
  if (side matches .server) && s.record.given && !s.record.«open» then { s with raise := true } else s

/-- Release any `exposed(name)` sends held for `read` now that an answer has
landed on a still-running record, taking their ids in the order they were held
(the Rust's `flush_held_exposures`). Releasing on a server record that was
given out and has not been heard opened voids that copy (`acted`). -/
def flushHeldExposures (s : Stepping side) (read : Nat) : Stepping side :=
  if s.record.ended.isSome || !(s.record.reads[read]?.map (·.value.isSome)).getD false then s
  else
    let held := s.record.heldExposures
    let init := ({ s with record := { s.record with heldExposures := [] } }, false)
    let (s, released) := held.foldl (init := init) fun (s, released) entry =>
      if entry.read == read then
        let (id, s) := s.nextId
        ({ s with record := { s.record with
          sends := s.record.sends ++ [({ id, send := entry.send, fields := entry.fields, cause := entry.cause } : Sent)] } }, true)
      else
        ({ s with record := { s.record with heldExposures := s.record.heldExposures ++ [entry] } }, released)
    if released then s.acted else s

/-- Over by deadline: on the server, an owed action's deadline came and its
`else` runs. The generation rises at the end of the step. -/
def overByDeadline (s : Stepping side) : Stepping side :=
  if side matches .server then { s with raise := true } else s

/-- The end of a step that `acted` or `overByDeadline` marked: the
generation rises by one and `given` clears; at `maxGeneration` a record that
has not ended ends in `record.full`. -/
def raiseGeneration (s : Stepping side) : Stepping side :=
  if !s.raise then s else
  let s := { s with raise := false, record := { s.record with given := false } }
  if s.record.generation + 1 ≤ maxGeneration then
    { s with record := { s.record with generation := s.record.generation + 1 } }
  else if s.record.ended.isNone then s.finish (.fault .recordFull)
  else s

/-- Steps 4, 5 and 6 for one action. After the commit nothing can fail:
`settle` changes the record as part of the same commit (an owed action
leaving the list), then the requests apply in order, the ones after an
`exit` too. `true` when the record ended. -/
def runAction (p : Plan) (s : Stepping side) (action : Nat) (args : Args)
    (settle : Record → Record := id) : Stepping side × Bool :=
  let s := { s with told := 0 }
  match commit p s action args with
  | .error code => (s.finish (.fault code), true)
  | .ok (st, ready, exits, _) =>
    let s := s.acted
    let s := s.setState st
    let s := { s with record := settle s.record }
    let s := ready.val.attach.foldl
      (fun s r => apply p s r.val (List.all_eq_true.mp ready.property r.val r.property)) s
    match ready.val.findSome? Ready.answered with
    | some fields => (s.finish (.answered fields), true)
    | none => if exits then (s.finishExited p, true) else (s, false)

/-- What run or owe reads of this step for an action from `source`, with
this deadline. -/
def situation (p : Plan) (s : Stepping side) (source : Source) (action : Nat) (deadline : Option Int) :
    Situation :=
  let isTrue := fun (k : FactKnown) => match k.value with | .bool true => true | _ => false
  { source
    deadline := match deadline with
      | none => .none
      | some d => if d ≤ s.now then .come else .later
    needsClient := p.needsClient action
    presents := p.presents action
    side
    presented := !(s.record.stack p).isEmpty
    here := isTrue s.record.known.here
    clear := isTrue s.record.known.clear
    arriving := s.arriving
    «open» := s.record.«open» }

/-- An `else`, run once its action's deadline has come. It is an ordinary
action: run or owe with no deadline, so it runs or is dropped. `settle` as
for `runAction`, and applied when nothing runs. -/
def runElse (p : Plan) (s : Stepping side) (action : Option Nat) (settle : Record → Record := id) :
    Stepping side × Bool :=
  match action with
  | some a =>
    match verdict (s.situation p .«else» a none) with
    | .run => runAction p s a (.values []) settle
    | _ => ({ s with record := settle s.record }, false)
  | none => ({ s with record := settle s.record }, false)

/-- An entry's `do` come up: its arguments, the moment its deadline is
counted from (`owedDeadline` works it out, none for no `within`), and its
`else`. -/
structure Due where
  action : Nat
  args : List Value
  since : Int
  «else» : Option Nat

/-- Run or owe (section 4) for an action as it first comes up. -/
def runOrOwe (p : Plan) (s : Stepping side) (d : Due) (source : Source) : Stepping side × Bool :=
  match verdict (s.situation p source d.action (owedDeadline p s.record.entry d.since s.record.«open»)) with
  | .run => runAction p s d.action (.values d.args)
  | .runElse => runElse p s d.«else»
  | .owe =>
    -- The entry's is owed by the `start`, before anything else.
    ({ s with record := { s.record with owed := { entry := some ⟨d.args, d.since⟩ } } }, false)
  | .drop => (s, false)

/-- What run or owe does with the owed item at `a` now. -/
def owedVerdict (p : Plan) (s : Stepping side) (a : OwedAt) : Verdict :=
  match s.record.owed.rows p s.record.entry a with
  | some (action, _) =>
    verdict (s.situation p .owed action (s.record.owed.deadline p s.record.entry s.record.«open» a))
  | none => .drop

/-- Step 9: the owed item, when run or owe does not leave it owed. -/
def findOwed (p : Plan) (s : Stepping side) : Option OwedAt :=
  s.record.owed.items.find? (fun a => owedVerdict p s a != .owe)

/-- Step 9 for the owed item at `a`: at or past its deadline its `else`
runs, otherwise it runs; it leaves in the same commit. -/
def settleOwed (p : Plan) (s : Stepping side) (a : OwedAt) : Stepping side × Bool :=
  let leave := fun (r : Record) => { r with owed := r.owed.remove a }
  let args := match a, s.record.owed.entry with
    | .entry, some e => e.args
    | _, _ => []
  match s.record.owed.rows p s.record.entry a, owedVerdict p s a with
  | some (_, «else»), .runElse => runElse p s.overByDeadline «else» leave
  | some (action, _), .run => runAction p s action (.values args) leave
  | _, _ => ({ s with record := leave s.record }, false)

/-- A task's key, if its row has one, and the moment it changes by time
alone. -/
def readKey (p : Plan) (s : Stepping side) (row : TaskRow) : Except FaultCode (Option Value × Option Int) :=
  match row.key with
  | none => pure (none, none)
  | some c =>
    match evaluate p c (s.record.state.reads s.env) none with
    | .ok ⟨v, _, _, h, _⟩ => if isKey v then pure (some v, h) else throw .actionCheck
    | _ => throw .actionCheck

/-- A task's moment, for `after` a moment that has none yet (read again each
pass while it reads `none`, then kept): the moment it is due, and the
horizon of reading it. Any other schedule keeps `due`. -/
def readMoment (p : Plan) (s : Stepping side) (row : TaskRow) (due : Option Int) :
    Except FaultCode (Option Int × Option Int) :=
  match row.schedule, due with
  | .afterMoment c, none =>
    match evaluate p c (s.record.state.reads s.env) none with
    | .ok ⟨.none, _, _, h, _⟩ => pure (none, h)
    | .ok ⟨.some (.moment m), _, _, _, _⟩ => pure (some m, none)
    | _ => throw .actionCheck
  | _, _ => pure (due, none)

/-- How a pass looks at the tasks marked her phone's: on a client, as
every task; on the server, none of its bodies read, one that is spent
staying spent with its key while the server is told she is `here`, and any
other held idle with its key forgotten; at step 12, which a saved record
does not tell the side of, one that is idle or spent stays so, its `when`
(and, spent, its key) read only for its horizon, and one armed or due is
looked at as a client looks at it. -/
inductive PhoneLook where
  | looked | held | either

/-- The record a pass is over, for a task that starts through an `on rest`
entry of its own: the record's entry (the Rust's `tasks::Own`). -/
structure OwnLook where
  entry : Option Nat

/-- Whether a task whose own row is `row` is looked at: in a record of that
row, until it has fired there. A fact of the record, so every copy of it
answers alike. -/
def OwnLook.looks (own : OwnLook) (row : Nat) (k : TaskRecord) : Bool :=
  own.entry == some row && k.fired.isNone

/-- What a task does in a pass. -/
inductive TaskLook where
  /-- It stays or becomes this, and gives this horizon. `again`: it fired
  earlier in this step and is idle with `when` true. -/
  | keep (k : TaskRecord) (again : Bool) (horizon : Option Int)
  /-- It fires now: its action runs. `armed`: the moment the arming that
  fired was made; `due`: what names this firing within that arming.
  Together they name its told sends (`Cause`). -/
  | fires (k : TaskRecord) (armed : Int) (due : Int)

/-- The later of two moments, either of which may be missing. -/
def latest : Option Int → Option Int → Option Int
  | some a, some b => some (max a b)
  | a, none => a
  | none, b => b

/-- The latest moment among `given` (the slots an `arrive`'s values
changed, each with the moment it changed) whose slot the code `c` reads:
directly, through a derive, or through a read's value or status, which
reads what that read's `when` and arguments read (the Rust's
`tasks::given_moments`). Each step of the walk goes to a derive or read
worked out before the one it came from, so fuel of the derives and reads
together, plus one, is enough. -/
def givenIn (p : Plan) (laid : List GivenValue) : Nat → Code → Option Int
  | 0, _ => none
  | fuel + 1, c =>
    ((p.body? c).getD #[]).toList.foldl (fun at_ instr => latest at_ (match instr with
      | .slot slot => laid.foldl (fun m g => if g.slot == slot then latest m (some g.changed) else m) none
      | .derive d | .sinceFact (.derive d) => (p.derives[d]?).bind fun row => givenIn p laid fuel row.body
      | .readValue q | .readPending q | .readFailed q | .readCurrent q | .readFailure q _ =>
        (p.reads[q]?).bind fun row => latest (givenIn p laid fuel row.arguments) (row.«when».bind (givenIn p laid fuel))
      | _ => none)) none

/-- The moment a task armed in this step arms from: `now`, or, in the one
look right after an `arrive`'s given values are laid (`backdate`), when
they changed a slot its `when` or key reads, the latest moment one of them
changed, no later than `now` and no earlier than its last firing. -/
def armedFrom (p : Plan) (s : Stepping side) (row : TaskRow) (k : TaskRecord) : Int :=
  let fuel := p.derives.size + p.reads.size + 1
  let from_ := if s.backdate
    then latest (givenIn p s.given fuel row.«when») (row.key.bind (givenIn p s.given fuel))
    else none
  let armed := match from_ with
    | some m => min m s.now
    | none => s.now
  match k.fired with
  | some f => max armed f
  | none => armed

/-- Step 7 for one task, given the tasks fired in this step and whether an
action can run now (`runs`). Idle with `when` true, or with its key
changed, it arms as of `now`, or as of the moment given values that
switched it on changed (`armedFrom`); coming due, it fires when its action
can run and is due otherwise; a due task fires in the first pass that can
run it. -/
def lookTask (p : Plan) (s : Stepping side) (fired : List Nat) (runs : Nat → Bool) (phone : PhoneLook)
    (own : OwnLook) (i : Nat) (row : TaskRow) (k : TaskRecord) : Except FaultCode TaskLook := do
  -- A task of its own `on rest` row runs only in a record of that row,
  -- once: any other time it is held, before anything here reads one of its
  -- bodies, whatever side or pass this is.
  if let some entry := p.ownRow i row then
    if !own.looks entry k then
      if k.state matches .spent then return .keep k false none
      return .keep { k with state := .idle, key := none } false none
  -- A marked task's `when` holds only while she is here (`task.here`): the
  -- server keeps one spent while it is told she is.
  let here := s.record.known.here.value matches .bool true
  if row.phone && (phone matches .held) then
    if (k.state matches .spent) && here then return .keep k false none
    return .keep { k with state := .idle, key := none } false none
  let (holds, hWhen) ← match evaluate p row.«when» (s.record.state.reads s.env) none with
    | .ok ⟨.bool b, _, _, h, _⟩ => pure (b, h)
    | _ => throw .actionCheck
  if row.phone && (phone matches .either) && (k.state matches .idle) then return .keep k false hWhen
  if row.phone && (phone matches .either) && (k.state matches .spent) then
    let (_, hKey) ← readKey p s row
    return .keep k false (earliest hWhen hKey)
  if !holds then return .keep { k with state := .idle, key := none } false hWhen
  let firedHere := fired.contains i
  if (k.state matches .idle) && firedHere then return .keep k true hWhen
  let (key, hKey) ← readKey p s row
  let horizon := earliest hWhen hKey
  let changed := k.key != key
  let kept : Option (Int × Option Int × Bool) ← match k.state with
    | .idle => pure none
    | .spent => if changed then pure none else return .keep k false horizon
    | .armed at_ due => pure (if changed then none else some (at_, due, false))
    | .due at_ => pure (if changed then none else some (at_, none, true))
  let (armedAt, due, waiting) := kept.getD (armedFrom p s row k, none, false)
  let (due, hMoment) ← if waiting then pure (none, none) else readMoment p s row due
  let horizon := earliest horizon hMoment
  let may := k.fired != some s.now && !firedHere
  let come := waiting || (nextDue row armedAt due k.fired).any (· ≤ s.now)
  if may && come && runs row.action then
    -- What names this firing within its arming, the first moment it may
    -- happen (working choice 22): read only from what a due task keeps,
    -- its arming and last firing. For `every` the beat, before the firing
    -- changes `fired`; for any other schedule, which fires once an arming,
    -- the arming, or just after the last firing when that is at or after
    -- the arming.
    let came := match row.schedule with
      | .every _ => (nextDue row armedAt none k.fired).getD armedAt
      | _ => match k.fired with
        | some f => if f ≥ armedAt then saturateI64 (f + 1) else armedAt
        | none => armedAt
    let state := match row.schedule with
      | .every _ => TaskState.armed armedAt none
      | _ => .spent
    return .fires { state, fired := some s.now, key } armedAt came
  let state := if waiting || (may && come) then TaskState.due armedAt else .armed armedAt due
  pure (.keep { k with state, key } false horizon)

/-- What one pass over the tasks found. -/
inductive TaskPass where
  /-- Task `i` fires, from the arming made at `armed`, named by `due`:
  every task as the pass leaves it (the ones after `i` not looked at). -/
  | fires (tasks : List TaskRecord) (i : Nat) (armed : Int) (due : Int)
  /-- Nothing fires: every task as the pass leaves it, the tasks to arm
  again, and the horizon of the bodies looked at. -/
  | quiet (tasks : List TaskRecord) (again : List Nat) (horizon : Option Int)

/-- One pass over the tasks in the plan's order, from task `i`. -/
def passTasks (p : Plan) (s : Stepping side) (fired : List Nat) (runs : Nat → Bool) (phone : PhoneLook)
    (own : OwnLook) : Nat → List TaskRow → List TaskRecord → Except FaultCode TaskPass
  | _, [], _ | _, _, [] => pure (.quiet [] [] none)
  | i, row :: rows, k :: ks => do
    match ← lookTask p s fired runs phone own i row k with
    | .fires k armed due => pure (.fires (k :: ks) i armed due)
    | .keep k again horizon =>
      match ← passTasks p s fired runs phone own (i + 1) rows ks with
      | .fires rest j armed due => pure (.fires (k :: rest) j armed due)
      | .quiet rest agains h =>
        pure (.quiet (k :: rest) (if again then i :: agains else agains) (earliest horizon h))

/-- After the last pass: each task fired in this step that is idle with
`when` true is armed again, as of `now`, its key and moment read as arming
reads them. -/
def armAgainTasks (p : Plan) (s : Stepping side) (again : List Nat) : Except FaultCode (Stepping side) :=
  (List.range p.tasks.size).zip p.tasks.toList |>.foldlM (init := s) fun s (i, row) => do
    if !again.contains i then return s
    let (key, _) ← readKey p s row
    let (due, _) ← readMoment p s row none
    let tasks := s.record.tasks.modify i fun k => { k with state := .armed s.now due, key }
    pure { s with record := { s.record with tasks } }

/-- Step 2's end for an `arrive` whose given values changed a slot: the
tasks are looked at once over the record right after the values are laid
and the derives worked out again, before anything else in the step runs,
with no action allowed to run. A task whose `when` holds then and that
arms or starts again is armed from the given moments (`armedFrom` with
`backdate`); one already past due is left due for the first pass of
`loop`. Every later arming in the step is from `now`. `true` when the
record ended. -/
def armGiven (p : Plan) (s : Stepping side) : Stepping side × Bool :=
  if s.given.isEmpty then (s, false) else
  match passTasks p { s with backdate := true } [] (fun _ => false) (if side.isClient then .looked else .held)
      ⟨s.record.entry⟩ 0 p.tasks.toList s.record.tasks with
  | .error code => (s.finish (.fault code), true)
  | .ok (.fires ks _ _ _) | .ok (.quiet ks _ _) => ({ s with record := { s.record with tasks := ks } }, false)

/-- Whether a task's action can run now: run or owe's test, with no
deadline. -/
def taskRuns (p : Plan) (s : Stepping side) (action : Nat) : Bool :=
  verdict (s.situation p .task action none) == .run

/-- Steps 6 to 9: passes over the tasks, each firing one task or, when it
fires none, settling the owed action, until no pass fires and nothing owed
can be settled. Each firing pass adds its task to `doneTasks`, and one on
it does not fire again, so at most as many turns fire as there are tasks;
settling removes the owed action, and a task owes nothing. So fuel of the
tasks, plus the owed at the start, plus one is enough. `true` when the
record ended. -/
def loop (p : Plan) : Nat → Stepping side → List Nat → Stepping side × Bool
  | 0, s, _ => (s.finish .outOfFuel, true)
  | fuel + 1, s, doneTasks =>
    match passTasks p s doneTasks (taskRuns p s) (if side.isClient then .looked else .held)
        ⟨s.record.entry⟩ 0 p.tasks.toList s.record.tasks with
    | .error code => (s.finish (.fault code), true)
    | .ok (.fires ks i armed due) =>
      let s := { s with record := { s.record with tasks := ks } }
      match p.tasks[i]? with
      | some row =>
        let s := s.sayStarted
        let (s, ended) := runAction p { s with firing := some (i, armed, due) } row.action (.values [])
        let s := { s with firing := none }
        if ended then (s, true) else loop p fuel s (doneTasks ++ [i])
      | none => loop p fuel s (doneTasks ++ [i])
    | .ok (.quiet ks againTasks _) =>
      let s := { s with record := { s.record with tasks := ks } }
      match findOwed p s with
      | some a =>
        let (s, ended) := settleOwed p s a
        if ended then (s, true) else loop p fuel s doneTasks
      | none =>
        match armAgainTasks p s againTasks with
        | .error code => (s.finish (.fault code), true)
        | .ok s => (s, false)

/-- Step 12's wake, worked out from the record as the step leaves it, the
one way it is decided (the Rust's loading works it out the same way from a
saved record): the earliest moment later than `now` among the owed
action's deadline, the horizons of the derives and the reads' `when`s and
arguments (worked out together), the exit conditions over the record's
values, the armed tasks' next due moments, and a pass over the tasks with
none fired (an action that runs anywhere running; a due task asks for no
wake of its own). -/
def schedule (p : Plan) (s : Stepping side) : Except FaultCode (Option Int) := do
  let some entry := s.record.entry | throw .recordMismatch
  let (_, hExit) ← exitHolds p s.env s.record.state entry
  let hTasks ← match ← passTasks p s [] (fun a => !p.needsClient a) .either ⟨some entry⟩ 0 p.tasks.toList
      s.record.tasks with
    | .quiet _ _ h => pure h
    | .fires .. => pure none
  let moments := s.record.owed.deadlines p s.record.entry s.record.«open» ++ [s.record.horizon, hExit]
    ++ s.record.reads.map (·.retryAt)
    ++ (p.tasks.toList.zip s.record.tasks).flatMap (fun (row, k) => match k.state with
      | .armed at_ due => [nextDue row at_ due k.fired]
      | _ => []) ++ [hTasks]
  pure (moments.foldl (fun best m => earliest best (m.filter (· > s.now))) none)

/-- Step 12: the wake `schedule` works out; stored, and asked for. -/
def nextWake (p : Plan) (s : Stepping side) : Stepping side :=
  match schedule p s with
  | .error code => s.finish (.fault code)
  | .ok wake => { s with record := { s.record with wake } }.emit (.wakeAt wake)

/-- A reply to a send into a mutation, in a record it does not end at
once: the send leaves what is out, and its value or failure lands. `true`
when the record ended. -/
def replied (p : Plan) (s : Stepping side) (m position : Nat) (reply : Reply) : Stepping side × Bool :=
    -- The send leaves what is out; its value lands (the failure cleared),
    -- or its failure does (the value kept).
    let mutRow := p.mutations[m]?
    let landedVal := match reply with
      | .value fields => mutRow.bind fun row => p.answerValue? row.ty fields
      | .failure _ => none
    let land := fun (x : MutationRecord) =>
      let x := { x with out := x.out.eraseIdx position }
      match reply with
      | .value _ => { x with value := landedVal, failure := none }
      | .failure f => { x with failure := some f }
    -- A value owes each read the mutation refreshes a newer answer.
    let s := match reply with
      | .value _ => ((mutRow.map MutationRow.refreshes).getD []).foldl refreshRead s
      | .failure _ => s
    let s := { s with record := { s.record with mutations := s.record.mutations.modify m land } }
    match rework p s with
    | (s, true) => (s, true)
    | (s, false) =>
      -- A value runs the mutation's `then` once (passing the unwrapped value
      -- when `thenTakesValue` is set); a failure runs `elseAction` once
      -- (passing the unwrapped `Failure` record when `elseTakesFailure` is set).
      let (s, ended) := match reply, mutRow with
        | .value _, some row =>
          match row.«then» with
          | some action =>
            let args := if row.thenTakesValue then landedVal.toList else []
            match verdict (s.situation p .reply action none) with
            | .run => runAction p s action (.values args)
            | _ => exitNow p s
          | none => exitNow p s
        | .failure f, some row =>
          match row.elseAction with
          | some action =>
            let args : List Value := if row.elseTakesFailure then
              [Value.record [.text f.code, .text f.reason, .text f.message]]
            else []
            match verdict (s.situation p .reply action none) with
            | .run => runAction p s action (.values args)
            | _ => exitNow p s
          | none => exitNow p s
        | _, none => exitNow p s
      if ended then (s, true) else (s.advance p m, false)

/-- Steps 3 to 6 for the event's action. `true` when the record ended. -/
def eventAction (p : Plan) (s : Stepping side) (found : Found) (values : List Value) : Stepping side × Bool :=
  match found with
  | .start entry action =>
    let row := p.entries[entry]?
    let within := row >>= (·.within)
    runOrOwe p s ⟨action, values, s.now, row >>= (·.«else»)⟩ (.start within.isSome)
  | .scene .none | .scene .refused => (s, false)
  | .scene (.root action args) => runAction p s action (.values args)
  | .scene .trip => (s.finish (.fault .actionCheck), true)
  | .closed position =>
    let close := (s.record.presented[position]? >>= fun q => p.routes[q.route]?) >>= (·.close)
    let above := s.record.presented.drop position
    let s := { s with record := { s.record with presented := s.record.presented.take position } }
    let s := above.reverse.foldl (fun s top => s.emit (.pop top.inst)) s
    match close with
    | some action => runAction p s action (.values [])
    | none => (s, false)
  | .cut inst =>
    -- The router stored cut below the entry, and no action runs. The
    -- derives are worked out again over it and exit is checked, as when a
    -- read's answer lands; `flush` pops what left.
    match p.router with
    | none => (s, false)
    | some slot =>
      match rework p (s.cutRouter slot inst) with
      | (s, true) => (s, true)
      | (s, false) => exitNow p s
  | .reply m position (.failure f) =>
    -- In a call's record a failed call ends the record with its failure:
    -- nothing after the call runs.
    if p.server then (s.finish (.failed f), true) else replied p s m position (.failure f)
  | .reply m position reply => replied p s m position reply
  | .asked q reply =>
    -- The ask leaves what is out, and what the read holds for the
    -- arguments it was made with is `ReadRecord.landed`'s to say (or a
    -- scheduled backoff retry on retryable failure within `maxAttempts`).
    let asking := (s.record.asking[q]?).join
    let retryPolicy := (p.reads[q]?).bind (·.retry)
    let land := fun (x : ReadRecord) =>
      let asked := x.outFor
      let x := { x with out := none, outFor := none }
      let sameAsking := asked.isSome && asked == asking
      -- An answer that is not of the read's type is a failure with the
      -- code `shape`.
      let value := fun parts => (p.readAnswer? q).bind fun ty =>
        if p.admitAs parts ty then p.answerValue? ty parts else none
      let resolved : Except Failure Value := match reply with
        | .value fields =>
          match value fields with
          | some v => .ok v
          | none => .error Failure.shape
        | .failure f => .error f
      match resolved with
      | .ok v =>
        let x := if sameAsking then { x with refresh := false } else x
        x.clearRetry.landed asked (.ok v)
      | .error f =>
        let priorAttempts := if x.retryFor == asked then x.retryAttempts else 0
        let nextRetry : Option (Nat × Int) := retryPolicy.bind fun policy =>
          if sameAsking && f.isRetryable && priorAttempts < policy.maxAttempts then
            let attempt := priorAttempts + 1
            let due := saturateI64 (s.now + policy.delayMs attempt)
            if due > s.now then some (attempt, due) else none
          else none
        match nextRetry with
        | some (attempt, due) =>
          { x with retryAttempts := attempt, retryAt := some due, retryFor := asked }
        | none =>
          let x := if sameAsking then { x with refresh := false } else x
          x.clearRetry.landed asked (.error f)
    let s := { s with record := { s.record with reads := s.record.reads.modify q land } }
    let s := s.flushHeldExposures q
    match rework p s with
    | (s, true) => (s, true)
    | (s, false) => exitNow p s
  -- An address the root hears runs its `on navigate` line's action with
  -- the location, as a press runs a handler's: it skips run or owe.
  | .navigate action location => runAction p s action (.values [location])
  | .refreshed answers =>
    -- Each answer for the arguments its read has now drops the ask out,
    -- clears retry state, settles a refresh owed, and lands for those
    -- arguments as a reply to an ask lands; one for other arguments is
    -- skipped. Then the derives are worked out once and exit is checked.
    let s := answers.foldl (fun s (q, args, reply) =>
      let asking := (s.record.asking[q]?).join
      if asking != some (.record args) then s else
      let land := fun (x : ReadRecord) =>
        let x := { x.clearRetry with out := none, outFor := none, refresh := false }
        let value := fun parts => (p.readAnswer? q).bind fun ty =>
          if p.admitAs parts ty then p.answerValue? ty parts else none
        match reply with
        | .value fields =>
          match value fields with
          | some v => x.landed asking (.ok v)
          | none => x.landed asking (.error Failure.shape)
        | .failure f => x.landed asking (.error f)
      let s := { s with record := { s.record with reads := s.record.reads.modify q land } }
      s.flushHeldExposures q) s
    match rework p s with
    | (s, true) => (s, true)
    | (s, false) => exitNow p s
  | .known _ | .wake | .arrive .. | .environment | .place | .carried | .opened => (s, false)

/-- Everything after step 1, before the generation is raised. -/
def pastCheckBody (p : Plan) (s : Stepping side) (found : Found) (values : List Value)
    (viewTrips : Option FaultCode := none) : Stepping side :=
  -- Step 2: what the event brings is taken in at this one point, before
  -- anything can end the step, so every way it ends keeps it: `now` and
  -- what a `known` or an `arrive` brings, before anything owed or due is
  -- judged, an `arrive` first giving every holder-owned row back to its
  -- start, so nothing another holder knew survives. (The environment and
  -- a place are view state, not modeled.)
  let s := { s with record := { s.record with now := some s.now } }
  let s := match found with
    | .known items => { s with record := { s.record with known := items.foldl Known.learn s.record.known } }
    -- An `arrive` then lays the values it was given; each that changed a
    -- slot is kept with its moment, for the tasks it switches on.
    | .arrive items given =>
      let r := { s.record with known := items.foldl Known.learn (s.record.known.giveBack p side) }
      let laid := (givenKept p given).filter fun g => r.slots[g.slot]? != some g.value
      { s with record := r.layGiven laid, given := laid }
    -- A Client Experience is open, and the copy given out is the one
    -- opened.
    | .opened => { s with record := { s.record with «open» := true, given := false } }
    | _ => s
  let full := s.record.counter + maxStepNumbers > maxOpenCounter
  let s := match found with
    -- On the server what only her device knows is open from the `start`
    -- (`Known.startedOn`), as the server's side of an `arrive` leaves it, so
    -- a record made fresh holds it as one `begin` makes there does.
    | .start entry _ =>
      -- A start at rest keeps number 0 for its `started` note, made when
      -- the first task's action runs (`sayStarted`).
      let s := if (p.entries[entry]?).any (·.on matches .rest _)
        then { s.take.2 with record := { s.take.2.record with unsaid := true } }
        else s.note .started
      { s with record := { s.record with entry := some entry, known := s.record.known.startedOn p side } }
    | _ => s
  if full then s.finish (.fault .recordFull) else
  let (s, ended) := rework p s
  if ended then s else
  let (s, ended) := exitNow p s
  if ended then s else
  let (s, ended) := armGiven p s
  if ended then s else
  let (s, ended) := eventAction p s found values
  if ended then s else
  let (s, ended) := loop p (p.tasks.size + s.record.owed.length + 1) s []
  if ended then s else
  let s := s.lookReads p
  -- In a plan with a router, what its stack's change over the step asks
  -- of the host, where a `go` would have asked it.
  let s := s.flush
  let s := s.finishIfIdle p (found matches .start ..)
  if s.record.ended.isSome then s else
  -- Step 11, on a client: the view is not modeled, so whether its work
  -- trips is the Rust's (`viewTrips`), and a trip ends the record.
  match viewTrips with
  | some code => s.finish (.fault code)
  | none => s.nextWake p

/-- A step for this plan: in a plan with a router, its slot, each stack
route's presentation, and the stack as the record holds it. -/
def forPlan (s : Stepping side) (p : Plan) : Stepping side :=
  match p.router with
  | none => s
  | some slot => { s with router := some (slot, p.stackRoutes.map (·.presentation)),
                          before := s.record.stack p }

/-- Everything after step 1: the step (`pastCheckBody`), in an `arrive`
step for `arrive`, then the generation raised at its end
(`raiseGeneration`), as the Rust's `run` does before step 13. -/
def pastCheck (p : Plan) (s : Stepping side) (found : Found) (values : List Value)
    (viewTrips : Option FaultCode := none) : Stepping side :=
  (pastCheckBody p { s.forPlan p with arriving := found matches .arrive .., starting := found matches .start .. } found
    values viewTrips).raiseGeneration

end Stepping

/-- The values an event carries to its action. -/
def EventKind.values : EventKind → List Value
  | .start _ fields => fields
  | .scene _ _ values _ => values
  | .closed _ => []
  | .reply _ (.value fields) => fields
  | .reply _ (.failure _) => []
  | .known _ | .wake | .arrive .. | .environment _ | .place .. | .carried .. | .opened | .navigate _
  | .refreshed _ => []

/-- Step 13's first part, on a client: each slot the plan saves as the
person goes whose value in `after` differs from its value in `before`, in
slot order, with its value in `after`. None on the server. -/
def saves (p : Plan) (side : Side) (before after : Record) : List (Nat × Value) :=
  match side with
  | .server => []
  | .client => (List.range p.slots.size).filterMap fun i => do
    let row ← p.slots[i]?
    guard row.saved
    let value ← after.slots[i]?
    if before.slots[i]? == some value then none else some (i, value)

/-- Step 13's first part: one `save` with the record's generation when
`saves` lists a slot, none otherwise. The record does not change for it.
What an `arrive` was given is not saved back: the saved slots are compared
with `before` once those values are laid on it. -/
def Stepping.save {side : Side} (p : Plan) (before : Record) (s : Stepping side) : Stepping side :=
  match saves p side (before.layGiven s.given) s.record with
  | [] => s
  | slots => s.emit (.save s.record.generation slots)

@[simp] theorem Stepping.save_record {side : Side} (p : Plan) (before : Record) (s : Stepping side) :
    (s.save p before).record = s.record := by
  unfold Stepping.save
  split <;> rfl

/-- The client half of step 13: a copy has ended its Client Experience.
Not ended, nothing presented, nothing owed, no task due and nothing
awaited. -/
def ends (p : Plan) (r : Record) : Bool :=
  r.ended.isNone && (r.stack p).isEmpty && r.owed.isEmpty && !r.tasks.any (·.state.isDue) && !r.awaits

/-- The server half of step 13: the server offers its record, and keeps
it. Not ended, and something owed or a task due. -/
def offers (r : Record) : Bool :=
  r.ended.isNone && (!r.owed.isEmpty || r.tasks.any (·.state.isDue))

/-- A record as an ending or a copy carries it (the Rust's
`reset_unsaved`): each slot not saved as she goes at its starting value,
but the router's, which is the machine's own and keeps its stack and next
id. A record that has started and not ended has its derives worked out
again at its own last `now`, stamping as a step does (working choice: that
moment, so no clock is read). What landed in a mutation, a read's answer,
the tasks and the counter stay (working choice). Then what loading decides
of it: no exit holds, a pass over the tasks changes nothing, and the wake
worked out. Refused otherwise, or when a starting value or derive trips. -/
def Record.resetUnsaved (p : Plan) (r : Record) : Except Unit Record := do
  let starts ← (startSlots p).mapError fun _ => ()
  let keep := fun i => ((p.slots[i]?).map (·.saved)).getD false || p.router == some i
  let slots := ((List.range r.slots.length).zip r.slots).map fun (i, v) =>
    if keep i then v else (starts[i]?).getD v
  let r := { r with slots }
  match r.entry, r.ended with
  | some entry, none =>
    let st ← (recompute p ⟨r.clock, r.known⟩ r.state true).mapError fun _ => ()
    let r := r.setState st
    let s := (Stepping.begin r.clock .server r).forPlan p
    let (exits, _) ← (exitHolds p s.env r.state entry).mapError fun _ => ()
    if exits then throw ()
    match ← (Stepping.passTasks p s [] (fun a => !p.needsClient a) .either ⟨some entry⟩ 0 p.tasks.toList r.tasks).mapError
        fun _ => () with
    | .quiet ks again _ => if !again.isEmpty || ks != r.tasks then throw ()
    | .fires .. => throw ()
    if r.reads.any (fun x => x.retryAt.any (· ≤ r.clock)) then throw ()
    let wake ← (Stepping.schedule p s).mapError fun _ => ()
    pure { r with wake }
  | _, _ => pure { r with wake := none }

/-- The server gives a copy out: the copy, `given` cleared, `open` as the
server's record has it, the generation kept, and each slot not saved as
she goes at its starting value (`resetUnsaved`); and its record marked
`given` (when it has started, not ended and is not open). A copy that
`resetUnsaved` refuses is not given, and the record is not marked. Working
choice 24: a copy of an open record is open. -/
def Record.give (p : Plan) (r : Record) : Except Unit (Record × Record) := do
  let copy ← ({ r with given := false } : Record).resetUnsaved p
  let server := if r.entry.isSome && r.ended.isNone && !r.«open» then { r with given := true } else r
  pure (server, copy)

/-- What the server does with a client's ending. -/
inductive Taken where
  | record (r : Record)
  | dropped
  | full (r : Record) (effects : List Effect)

/-- The server takes a client's ending (`take_ending`): for this plan and
record at the server's generation, the server's record open and not ended,
and the copy, its unsaved slots at their start (`resetUnsaved`), with
nothing presented, nothing owed, no task due and nothing awaited: that
record with its generation raised and no mark; at `maxGeneration` the
server's record ends in `record.full`. `holds` is what loading the copy
decides that the model can (`Loads`' lifecycle, ending and owed list),
which the caller passes in. -/
def takeEnding (p : Plan) (server copy : Record) (holds : Bool) : Taken :=
  if !(copy.plan == p.name && server.plan == p.name && copy.id == server.id &&
      copy.generation == server.generation && server.«open» && server.ended.isNone) then .dropped
  else match copy.resetUnsaved p with
  | .error _ => .dropped
  | .ok copy =>
  if !holds || !(copy.stack p).isEmpty || !copy.owed.isEmpty || copy.tasks.any (·.state.isDue) ||
      copy.awaits then .dropped
  else if copy.generation + 1 ≤ maxGeneration then
    .record { copy with generation := copy.generation + 1, «open» := false, given := false }
  else
    let s := ((Stepping.begin server.clock .server server).forPlan p).finish (.fault .recordFull)
    .full s.record s.effects.toList

/-- Step 13's lookup on this side: `ends` on a client, `offers` on the
server. -/
def handOver (p : Plan) (side : Side) (r : Record) : Bool :=
  match side with
  | .client => ends p r
  | .server => offers r

/-- One step: the record after the event, and the effects in order, the
last `hand over` when a client's copy has ended its Client Experience or
the server offers its record.
`viewTrips` is the fault step 11's work ends the record in, which the Rust
says, since the view is not modeled. -/
def step (p : Plan) (r : Record) (e : Event) (viewTrips : Option FaultCode := none) : Record × List Effect :=
  match check p r e with
  | none => (r, [])
  | some found =>
    let s := Stepping.pastCheck p (Stepping.begin e.now e.side r) found
      e.kind.values viewTrips
    let s := s.save p r
    let s := if handOver p e.side s.record then s.emit .handOver else s
    (s.record, s.effects.toList)

end NuxMachine
