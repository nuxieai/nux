import NuxMachine.Value

/-!
The plan as the step reads it, mirroring `nux-plan` row for row in names.
Only the tables and columns the step reads are here: no features, no
components table (a route and a handler name their component by number and
the step only compares the numbers). An action's
`home`, the entries' `within` and `else`, and the header's flag
for whether the program ever needs the server are here: run or owe and
step 13 read them, and so is whether a slot is saved as the person goes,
which step 13 reads on a client.
The sends' declarations (`externs`: a told send has no answer type, a send
whose reply lands in a mutation has one) are here, since the step reads
them, and so are the mutations a reply lands in, and so are what is known
(`resources` and the host's `facts`) and `tasks`. The entries' side, `on`,
`if` and frequency, and the `goals`, are here for `begin` and `goal`.
A row number is a `Nat`; whether it names a row is checked where it is read,
as the Rust does.

A plan is not loaded or checked here: the loader is not part of the model.
The cases hand the model plans the Rust loader accepted.
-/

namespace NuxMachine

/-- A range of rows of one table: `len` rows from `start`. -/
structure Rows where
  start : Nat
  len : Nat

/-- A code body: `len` instructions of the code pool from `start`, with
`locals` local values. -/
structure Code where
  start : Nat
  len : Nat
  locals : Nat

/-- A row of `types`. -/
inductive TypeKind where
  | number
  | boolean
  | text
  | duration
  | moment
  /-- Its values are these rows of `enum_values`. -/
  | enum (values : Rows)
  /-- Its fields are these rows of `fields`. -/
  | shape (fields : Rows)
  | list (item : Nat)
  | optional (item : Nat)
  /-- A map keyed by an enum: a record with one value per key. -/
  | map (key value : Nat)
  /-- A nominal tagged union (`enum Name`): its variants are these rows of
  `variants`. A value is a record `[text variantName, ...fields]`. -/
  | taggedEnum (variants : Rows)

/-- How a route is presented. The step only carries it to the host. -/
inductive Presentation where
  | push | sheet | cover | fade | none | move | custom

/-- Where an action can run. An action needs a client exactly when its home
is `client`. -/
inductive Home where
  | client | server | either

/-- Where an extern runs: exactly one place. -/
inductive Place where
  | client | server

/-- Which fact `since` reads the moment it last became true of: one of the
two core facts, a fact the host hands in, or a derive marked as a fact. -/
inductive FactRef where
  | here
  | clear
  | host (fact : Nat)
  | derive (d : Nat)

def Place.name : Place → String
  | .client => "client"
  | .server => "server"

def Presentation.name : Presentation → String
  | .push => "push"
  | .sheet => "sheet"
  | .cover => "cover"
  | .fade => "fade"
  | .none => "none"
  | .move => "move"
  | .custom => "custom"

/-- One of the router's functions (`nux-plan`'s `RouterOp`), each pure: the
empty stack, a place made of a route and its parameter values, the stack's
changes, and reads of a stack and of an entry: its id, its route's name, a
parameter by position, and the first value of a name in its query, the name
a string. -/
inductive RouterOp where
  | new
  | path (route count : Nat)
  | push | back | replace | go
  /-- The stack replaced by a place's chain: the rows its row is nested
  under, outermost first, then its own. -/
  | «open»
  | empty
  | top | depth
  | entryId | entryRoute
  | entryParam (position : Nat)
  | query (name : Nat)

/-- Whether the function can leave the stack with an entry it did not have:
an action holding one needs a client. -/
def RouterOp.grows : RouterOp → Bool
  | .push | .replace | .go | .«open» => true
  | _ => false

/-- One instruction of the stack machine (`nux-plan`'s `Instr`). Binary
operators pop the right operand, then the left. Jumps go forward, to an
offset counted from the body's start. -/
inductive Instr where
  -- Values.
  | number (n : Float)
  | bool (b : Bool)
  | text (s : Nat)
  | none
  | duration (ms : Int)
  | moment (ms : Int)
  | const (d : Nat)
  | some
  | record (count : Nat)
  | list (count : Nat)
  -- Reading.
  | slot (s : Nat)
  | derive (d : Nat)
  | param (index : Nat)
  | «local» (index : Nat)
  | setLocal (index : Nat)
  | field (index : Nat)
  | item
  -- Rules (`Rules.lean`).
  /-- Pop a record of this shape, push whether it passes its rules. -/
  | valid (ty : Nat)
  /-- Pop this field's value, push the word of the first of its rules it
  breaks as an optional text. -/
  | problem (field : Nat)
  -- Arithmetic and tests.
  | add | subtract | multiply | divide | remainder | negate
  | equal | notEqual | less | lessOrEqual | greater | greaterOrEqual
  | not
  | concat
  -- Control.
  | jump (target : Nat)
  | jumpIfFalse (target : Nat)
  | jumpIfNone (target : Nat)
  | unwrap
  | «return»
  -- Lists.
  | map (item len : Nat)
  | filter (item len : Nat)
  | endRegion
  -- Calling: a built-in by number, `0` length, `1` abs and `2` number_text.
  | call (number : Nat)
  -- Changing.
  | storeSlot (s : Nat)
  -- Requests.
  | go (route : Nat) (replace : Bool)
  | back
  | dismiss
  | exit
  -- The router, in a plan with one.
  | router (op : RouterOp)
  /-- Pop a record, the answer, and ask to end a call's record with it. -/
  | answer
  /-- Pop a record, a told send's fields, and write the send to the record:
  `ext` is a declaration with no answer type. -/
  | send (ext : Nat)
  /-- Push what landed in a mutation, as an optional. -/
  | mutation (m : Nat)
  /-- Push whether a send into a mutation is out or waits its turn. -/
  | mutationPending (m : Nat)
  /-- Push whether the latest send into a mutation failed. -/
  | mutationFailed (m : Nat)
  /-- Push a mutation's failure as an optional record of the `Failure`
  shape `ty`. -/
  | mutationFailure (m ty : Nat)
  /-- Pop a record, the extern's arguments, and send them to it; its answer
  lands in mutation `m`. -/
  | sendInto (ext m : Nat)
  /-- Assign `none` to a mutation. -/
  | clearMutation (m : Nat)
  /-- Push a read's last answer, as an optional. -/
  | readValue (q : Nat)
  /-- Push whether a read is pending (`ReadRecord.status`). -/
  | readPending (q : Nat)
  /-- Push whether a read failed (`ReadRecord.status`). -/
  | readFailed (q : Nat)
  /-- Push a read's failure as an optional record of the `Failure` shape
  `ty`. -/
  | readFailure (q ty : Nat)
  /-- Push whether a read is current (`ReadRecord.status`). -/
  | readCurrent (q : Nat)
  /-- Owe a read a newer answer, so the look asks again. -/
  | refresh (q : Nat)
  -- What is known, and time.
  /-- Push the event's `now`, a moment that grows with time. -/
  | now
  | here
  | clear
  /-- Push a resource's value as an optional: what it holds when ready,
  `none` while loading or failed. -/
  | resource (r : Nat)
  /-- Push a resource's state as its word, a value of the enum type `ty`:
  `loading`, `ready` or `failed`. -/
  | resourceState (r ty : Nat)
  /-- Push a host fact's value. -/
  | fact (f : Nat)
  /-- Pop a moment, push `now` less it: a duration that grows with time. -/
  | since
  /-- Push how long ago the fact last became true, as an optional duration
  that grows with time: `none` if it never has. -/
  | sinceFact (f : FactRef)
  /-- One of a component's own reads, stores or calls (`own`, `prop`,
  `store_own`, `call_prop`). Component code is not modeled: the root's code
  never holds one, and evaluating one trips. -/
  | view
  /-- Push one field of the environment, by its position (`dark`, the text
  size, the four insets, the width and the height, then each of the phone's
  eleven text styles' size and then each one's weight, and whether the
  platform's controls are placed over the presentation: the host places
  them, and its place says it is the top of its native page). Only a
  binding reads one, and bindings are not modeled: the root's code never
  holds one, and evaluating one trips. -/
  | env (field : Nat)

structure FieldRow where
  shape : Nat
  name : Nat
  ty : Nat

structure VariantRow where
  enumTy : Nat
  name : Nat
  fields : Rows

structure VariantFieldRow where
  variant : Nat
  name : Nat
  ty : Nat

/-- The forms a rule holds a text to. -/
inductive Format where
  | email | url | tel

/-- What a rule asks of a value (`Rules.lean` says what each means). -/
inductive RuleKind where
  | required
  | format (f : Format)
  | least (n : Float)
  | most (n : Float)

/-- A row of `rules`: one rule a field of a shape holds its value to. -/
structure RuleRow where
  field : Nat
  kind : RuleKind

structure SlotRow where
  name : Nat
  ty : Nat
  start : Code
  /-- Saved to the server as the person goes: a step on a client that
  changes it says so (`save`). -/
  saved : Bool

structure DeriveRow where
  name : Nat
  ty : Nat
  body : Code
  /-- Marked as a fact: a boolean whose last moment of becoming true the
  record keeps, so `since` can read it. -/
  fact : Bool

structure ActionRow where
  name : Nat
  /-- A shape type whose fields are the parameters. -/
  params : Nat
  writes : Rows
  body : Code
  home : Home

structure WriteRow where
  action : Nat
  slot : Nat

structure RouteRow where
  name : Nat
  component : Nat
  presentation : Presentation
  /-- The action a `closed` runs once the component has left, if any. -/
  close : Option Nat

/-- What a swipe on a row of the router's stack does (`nux-plan`'s
`Swipe`): not said, nothing, or a press of the control with this id, by its
string. -/
inductive Swipe where
  | unsaid
  | none
  | control (id : Nat)

/-- A route of the router's stack (`nux-plan`'s `StackRouteRow`), the parts
the step reads: its name, its path as written (a string: what an address
is matched against, `Address.matched`), how many parameters its path takes, how its
component is presented, what a swipe on it does, the row it is nested
under, if any, which `open` puts beneath it, and, for each parameter of
that row in its order, the position among this row's parameters of the one
that fills it. -/
structure StackRouteRow where
  name : Nat
  path : Nat
  params : Nat
  presentation : Presentation
  swipe : Swipe
  parent : Option Nat
  fills : List Nat

/-- Whether a `closed` takes an entry of this row off the stack: a sheet
whose swipe presses a control, or a push whose swipe is not `none`. A
cover, a row whose swipe is `none` and a sheet that says nothing are not. -/
def StackRouteRow.closes (row : StackRouteRow) : Bool :=
  match row.presentation, row.swipe with
  | .sheet, .control _ => true
  | .push, .unsaid => true
  | .push, .control _ => true
  | _, _ => false

/-- Who answers a declaration: the app, Nuxie's server running the steps
written beneath it, or a library Nuxie ships, by the string of its path. -/
inductive AnsweredBy where
  | app | steps
  | library (path : Nat)
  | function (tool : Nat) (fn : Nat)

/-- A row of `externs`: a send's declaration. -/
structure ExternRow where
  name : Nat
  /-- A shape type whose fields are the parameters. -/
  params : Nat
  place : Place
  /-- The type its answer has: a shape for a send whose reply lands in a
  mutation, any type for a source; none for a told send, and for a source
  whose reads each say their own. -/
  answer : Option Nat := none
  /-- A source: never told; in an Experience plan only a read asks it, and
  in a server program a step asks it into a mutation, as a send. -/
  source : Bool := false
  /-- Who answers it: read to identify `nuxie/experiments` declarations and by
  hosts answering by library. -/
  answeredBy : AnsweredBy := .app

/-- How a mutation takes a send while one is out: single-flight ignores it
(`drop`), the newest replaces it (`newest`), it waits its turn (`queue`), or
both are out (`parallel`). -/
inductive Mode where
  | drop | newest | queue | parallel
  deriving DecidableEq

def Mode.name : Mode → String
  | .drop => "drop"
  | .newest => "latest"
  | .queue => "queue"
  | .parallel => "parallel"

/-- A row of `mutations`: where the answer to a send lands. -/
structure MutationRow where
  name : Nat
  /-- The shape its value has. -/
  ty : Nat
  mode : Mode
  /-- The action run when an answer lands. -/
  «then» : Option Nat
  /-- Whether `then` receives the unwrapped answer as parameter 0. -/
  thenTakesValue : Bool := false
  /-- The action run when a send fails at the transport level. -/
  elseAction : Option Nat := none
  /-- Whether `elseAction` receives the unwrapped `Failure` as parameter 0. -/
  elseTakesFailure : Bool := false
  /-- The reads an answer landing lets go, so they ask again. -/
  refreshes : List Nat := []

/-- Exponential backoff retry policy on a read row (`retry=backoff(...)`). -/
structure ReadRetry where
  maxAttempts : Nat
  baseMs : Int
  maxMs : Int
  deriving BEq, Repr

namespace ReadRetry

/-- Deterministic backoff delay in milliseconds for retry `attempt`
(`1 ≤ attempt ≤ maxAttempts`): `min(baseMs * 2^(attempt - 1), maxMs)`. -/
def delayMs (r : ReadRetry) (attempt : Nat) : Int :=
  let shift := min (attempt - 1) 62
  min (r.baseMs * (2 ^ shift : Int)) r.maxMs

end ReadRetry

/-- A row of `reads`: a read that asks a source. -/
structure ReadRow where
  name : Nat
  /-- A row of `externs` that is a source. -/
  source : Nat
  /-- Gives a record of the source's parameters. -/
  arguments : Code
  /-- Gives a boolean: the read asks only while it holds. -/
  «when» : Option Code := none
  /-- Its place among the derives: its `when` and arguments are worked
  out after the first `position` derives, and before the rest. -/
  position : Nat := 0
  /-- Its own answer type, only when its source declares none: read
  through `readAnswer?`. -/
  answer : Option Nat := none
  /-- Optional declarative retry policy (`retry=backoff(...)`). -/
  retry : Option ReadRetry := none

/-- A row of `resources`: typed data coming in. -/
structure ResourceRow where
  name : Nat
  ty : Nat
  /-- Where it comes from. -/
  source : Place
  /-- Whether the host app sets it by name. -/
  hostSets : Bool
  /-- Whether it is holder-owned: each holder of a record keeps its own of
  it, taken whole when the record changes hands, never compared. -/
  holder : Bool

/-- A row of `facts`: a value the host works out and hands in. -/
structure FactRow where
  name : Nat
  ty : Nat
  /-- Its starting value: a constant of the data pool. -/
  start : Nat
  /-- Whether it is holder-owned: each holder of a record keeps its own of
  it, taken whole when the record changes hands, never compared. -/
  holder : Bool

/-- When a task, while it is armed, runs its action. -/
inductive Schedule where
  /-- Once, this long after it armed. -/
  | after (ms : Int)
  /-- Once, at the moment this code gives (an optional moment), read when
  the task arms and again each pass while it reads `none`. -/
  | afterMoment (c : Code)
  /-- On each beat this long apart, the first this long after it armed. -/
  | every (ms : Int)
  /-- Once, in the step its `when` becomes true. -/
  | change

/-- A row of `tasks`. -/
structure TaskRow where
  name : Nat
  /-- Code giving a boolean: armed while true. -/
  «when» : Code
  /-- Code giving a string, number, boolean or enum value: a change starts
  the task again. -/
  key : Option Code
  schedule : Schedule
  /-- An action taking nothing. -/
  action : Nat
  /-- Its `when` or key reads what only the person's phone knows: the
  server never arms it (`Stepping.lookTask`). -/
  phone : Bool
  /-- The `on rest` entry it starts a record through, when it can start
  one: its side's shared row, or its own row, which names it. The side that
  judges its `when` with no record open is that entry's
  (`Plan.judgedOn`). -/
  starts : Option Nat

/-- A handler as step 1 reads it: what it does, its arguments and the
component's own code are not modeled. The case writer gives each `scene`
what the Rust worked out it reaches (`SceneDoes`). -/
structure HandlerRow where
  component : Nat
  /-- The kind of engine event, from the string pool. -/
  event : Nat
  /-- A shape type whose fields are the values the event carries. -/
  values : Nat

/-- An entry's `on`: an event by its name (a string row), a host fact that
becomes true, one that becomes not true, or `api`. -/
inductive On where
  | event (name : Nat)
  | becomes (fact : Nat)
  | becomesNot (fact : Nat)
  | api
  /-- A root task's `when` came true with no record: the side's shared
  row (`none`), or the own row of the task it names (`once`). -/
  | rest (task : Option Nat)

/-- How often an entry may start for one person: every time, once, or
once every fixed duration. -/
inductive Frequency where
  | always
  | once
  | every (ms : Int)

structure EntryRow where
  action : Nat
  exits : Rows
  /-- How long `do` may wait for a client, if it says. -/
  within : Option Int
  /-- The action run instead when `do` comes too late, taking nothing. -/
  «else» : Option Nat
  /-- The side that runs `begin` for it. -/
  starts : Place
  on : On
  /-- Code giving a boolean, read with what the starting side knows. -/
  «if» : Option Code
  frequency : Frequency
  /-- In a server program, the answer type of the send it answers, when
  that send waits for an answer. -/
  answer : Option Nat := none

structure ExitRow where
  entry : Nat
  condition : Code

structure Plan where
  /-- The plan's name, which the Rust works out from its text dump; the
  model takes it as given. -/
  name : UInt64
  /-- The header's published version. -/
  version : Nat
  /-- The header's flag: whether the program ever needs the server. -/
  needsServer : Bool
  /-- The header's kind: whether the plan is a server program, whose
  records are calls' records. -/
  server : Bool := false
  strings : Array String
  data : Array Value
  types : Array TypeKind
  /-- Each row of `enum_values`: the string its word is. -/
  enumValues : Array Nat := #[]
  variants : Array VariantRow := #[]
  variantFields : Array VariantFieldRow := #[]
  fields : Array FieldRow
  /-- The rules fields hold their values to, in any order. -/
  rules : Array RuleRow := #[]
  slots : Array SlotRow
  derives : Array DeriveRow
  actions : Array ActionRow
  writes : Array WriteRow
  routes : Array RouteRow
  handlers : Array HandlerRow
  entries : Array EntryRow
  exits : Array ExitRow
  externs : Array ExternRow
  resources : Array ResourceRow
  facts : Array FactRow
  tasks : Array TaskRow := #[]
  mutations : Array MutationRow := #[]
  reads : Array ReadRow := #[]
  /-- In a plan with a router, the root slot that holds its stack. Such a
  plan has no `routes`. -/
  router : Option Nat := none
  stackRoutes : Array StackRouteRow := #[]
  /-- In a plan with a router, the type of a location, if the plan names one
  (the router row's `location`): a record of a route, its parameter values
  and a query, which `path` makes and an opened link's address is matched
  to. -/
  location : Option Nat := none
  /-- In a plan with a router, the row of `stackRoutes` an address no row
  matches is taken to, if any (the router row's `notfound`). -/
  notfound : Option Nat := none
  /-- In a plan with a router, the entry whose `on navigate` line the root
  hears an address by, if any (the router row's `navigate`): an entry a
  client starts, on the event `navigate`, whose action takes one location. -/
  navigate : Option Nat := none
  code : Array Instr

namespace Router

/-- One past the largest id a stack gives an entry, and so the largest next
id, as `nux-plan`'s `MAX_ENTRY_ID`. -/
def maxEntryId : Nat := 2 ^ 53

/-- A number that is a whole count, as an id or a row. -/
def whole : Value → Option Nat
  | .number n =>
    if n ≥ 0 && n.floor == n && n ≤ maxEntryId.toFloat then some n.toUInt64.toNat else Option.none
  | _ => Option.none

/-- Whether a value of the router's type is a stack in what is a stack's own
(the Rust's `nux_plan::stack_holds`): its next id a whole number from 1 to
`maxEntryId`, and its entries' ids whole numbers rising from above 0, each
below that next id. That each entry is one a step could make is the value's
fit (`Plan.fits`), checked first; how many entries the router's slot may
hold is the commit's to check. The router's slot, and a router value
anywhere else (`Plan.largestKept`), are each held to it. -/
def stackHolds : Value → Bool
  | .record [.list entries, next] =>
    match whole next with
    | Option.some next =>
      1 ≤ next &&
        (entries.foldl (init := Option.some 0) fun below e => do
          let below ← below
          let id ← match e with
            | .record (id :: _) => whole id
            | _ => Option.none
          if below < id && id < next then Option.some id else Option.none).isSome
    | Option.none => false
  | _ => false

end Router

namespace Plan

/-- The rows `r` of a table, when every one exists. -/
def rows {α : Type} (table : Array α) (r : Rows) : Option (List α) :=
  if r.start + r.len ≤ table.size then
    some ((table.extract r.start (r.start + r.len)).toList)
  else
    none

/-- The instructions of a body, when its range is inside the code pool. -/
def body? (p : Plan) (c : Code) : Option (Array Instr) :=
  if c.start + c.len ≤ p.code.size then some (p.code.extract c.start (c.start + c.len)) else none

/-- The fields of a shape type, when it is one whose field rows exist. -/
def fieldsOf? (p : Plan) (shape : Nat) : Option (List FieldRow) :=
  match p.types[shape]? with
  | some (.shape fields) => rows p.fields fields
  | _ => none

/-- An action's parameters: the fields of its params shape. -/
def params? (p : Plan) (action : Nat) : Option (List FieldRow) := do
  let row ← p.actions[action]?
  p.fieldsOf? row.params

/-- The values a handler's event carries. -/
def eventValues? (p : Plan) (handler : Nat) : Option (List FieldRow) := do
  let row ← p.handlers[handler]?
  p.fieldsOf? row.values

def exitsOf? (p : Plan) (entry : Nat) : Option (List ExitRow) := do
  let row ← p.entries[entry]?
  rows p.exits row.exits

/-- Whether an action needs a client: its home is `client`. -/
def needsClient (p : Plan) (action : Nat) : Bool :=
  match p.actions[action]? with
  | some { home := .client, .. } => true
  | _ => false

/-- Whether an action presents: its body holds a `go`, or a router
function that can add an entry, or it stores a handed router in the
router's slot: the body stores the slot and reads a parameter, a derive or
another slot of the router's type, which may hold entries the stack does
not. Worked out from the body, as the Rust's loader works it out once; not
a column of the plan. -/
def presents (p : Plan) (action : Nat) : Bool :=
  match p.actions[action]?, p.actions[action]? >>= fun row => p.body? row.body with
  | some row, some instrs =>
    let grows := instrs.any fun | .go .. => true | .router op => op.grows | _ => false
    let handed := match p.router with
      | none => false
      | some slot =>
        let ty := (p.slots[slot]?).map (·.ty)
        let params := (p.fieldsOf? row.params).getD []
        instrs.any (fun | .storeSlot s => s == slot | _ => false) && instrs.any fun
          | .param i => (params[i]?).map (·.ty) == ty
          | .derive d => (p.derives[d]?).map (·.ty) == ty
          | .slot s => s != slot && (p.slots[s]?).map (·.ty) == ty
          | _ => false
    grows || handed
  | _, _ => false

/-- Whether some `go` in an action's body presents this route. -/
def goesTo (p : Plan) (route : Nat) : Bool :=
  p.actions.toList.any fun row =>
    (p.body? row.body).any fun instrs => instrs.any fun | .go r _ => r == route | _ => false

/-- Whether some `send` in an action's body writes this told send. -/
def writesSend (p : Plan) (send : Nat) : Bool :=
  p.actions.toList.any fun row =>
    (p.body? row.body).any fun instrs => instrs.any fun | .send x => x == send | _ => false

/-- The type a read's answer is read as: its source's answer type when the
source declares one, and the read's own when it does not (the Rust's
`Tables::read_answer`). -/
def readAnswer? (p : Plan) (q : Nat) : Option Nat := do
  let row ← p.reads[q]?
  let source ← p.externs[row.source]?
  source.answer <|> row.answer

/-- The type of the answer to `ext` sent into a mutation of type `target`:
the target, when the declaration answers it or is a source that declares
no answer type (the Rust's `Tables::sent_answer`). -/
def sentAnswer? (p : Plan) (ext target : Nat) : Option Nat := do
  let row ← p.externs[ext]?
  match row.answer with
  | some answer => if answer == target then some target else none
  | none => if row.source then some target else none

/-- The types of the values a reply answering as `ty` carries, in order: a
shape's fields, or the one value of any other type (the Rust's
`Tables::answer_parts`). -/
def answerTypes? (p : Plan) (ty : Nat) : Option (List Nat) :=
  match p.types[ty]? with
  | some (.shape _) => (p.fieldsOf? ty).map (·.map (·.ty))
  | some _ => some [ty]
  | none => none

/-- The answer a reply's values make: a record of a shape's fields, or the
one value. -/
def answerValue? (p : Plan) (ty : Nat) (parts : List Value) : Option Value :=
  match p.types[ty]?, parts with
  | some (.shape _), parts =>
    (p.fieldsOf? ty).bind fun fields => if parts.length == fields.length then some (.record parts) else none
  | some _, [one] => some one
  | _, _ => none

/-- The values an answer arrives as: the inverse of `answerValue?`. -/
def answerParts? (p : Plan) (ty : Nat) (v : Value) : Option (List Value) :=
  match p.types[ty]?, v with
  | some (.shape _), .record fields => some fields
  | some (.shape _), _ => none
  | some _, v => some [v]
  | none, _ => none

/-- The words of the enum rows `values`, when every row exists and names a
string. -/
def wordsOf? (p : Plan) (values : Rows) : Option (List String) :=
  (rows p.enumValues values).bind fun names => names.mapM fun name => p.strings[name]?

/-- Whether `word` is one of the words the enum rows `values` name. -/
def holdsWord (p : Plan) (values : Rows) (word : String) : Bool :=
  match p.wordsOf? values with
  | some words => words.contains word
  | none => false

/-- The failure codes (the Rust's `FAILURE_CODES`). -/
def failureCodes : List String := ["offline", "timeout", "refused", "shape", "error"]

/-- The words a resource's state is read as (the Rust's `RESOURCE_STATES`). -/
def resourceStates : List String := ["loading", "ready", "failed"]

/-- Whether the enum rows `values` name exactly the words `words`, in any
order (the Rust's `Tables::holds_exactly`). -/
def holdsExactly (p : Plan) (values : Rows) (words : List String) : Bool :=
  match p.wordsOf? values with
  | some held => held.length == words.length && words.all held.contains
  | none => false

/-- Whether `ty` is the known `Failure` shape: a code that is an enum of
the five failure codes in any order, then two texts. -/
def isFailure (p : Plan) (ty : Nat) : Bool :=
  match p.fieldsOf? ty with
  | some [code, reason, message] =>
    (match p.types[code.ty]? with | some (.enum values) => p.holdsExactly values failureCodes | _ => false) &&
    (match p.types[reason.ty]? with | some .text => true | _ => false) &&
    (match p.types[message.ty]? with | some .text => true | _ => false)
  | _ => false

/-- Where `slot` is among the writes `action` declares. The Rust finds it
by binary search over writes the loader keeps in slot order; on a plan the
loader accepted the two agree. -/
def writePosition (p : Plan) (action slot : Nat) : Option Nat := do
  let row ← p.actions[action]?
  let writes ← rows p.writes row.writes
  let at_ ← writes.findIdx? (fun w => w.slot == slot)
  let w ← writes[at_]?
  if w.action == action then some at_ else none

/-- In a plan with a router, its slot's type (the Rust's `RouterTypes`'s
`router`). -/
def routerType? (p : Plan) : Option Nat := do
  let slot ← p.router
  let row ← p.slots[slot]?
  pure row.ty

/-- In a plan with a router, the type of one of its entries: the item type
of the first field of the router slot's shape (the Rust's
`Tables::entry_type`). -/
def entryType? (p : Plan) : Option Nat := do
  let ty ← p.routerType?
  let fields ← p.fieldsOf? ty
  let first ← fields.head?
  match p.types[first.ty]? with
  | some (.list item) => some item
  | _ => none

/-- In a plan with a router whose row names one, the type of a location:
the router row's `location` (the Rust's `RouterTypes`'s `place`). An `on
navigate` line's action takes a value of it. -/
def locationType? (p : Plan) : Option Nat := do
  let _ ← p.router
  p.location

/-- Whether a route and its parameter values are a place of this plan (the
Rust's `Tables::makes_place`): the route a whole number that is a row, with
as many parameters as that row takes, each a text. -/
def makesPlace (p : Plan) (route : Value) (params : List Value) : Bool :=
  match Router.whole route with
  | some route =>
    ((p.stackRoutes[route]?).any fun row => row.params == params.length) &&
      params.all fun | .text _ => true | _ => false
  | none => false

/-- Whether a record's fields are an entry a step of this plan could make
(the Rust's `Tables::makes_entry`): its id a whole number at least 1 and
below `maxEntryId` (no stack gives `maxEntryId` itself), its route and
parameters a place of this plan (`makesPlace`), and its query a text. -/
def makesEntry (p : Plan) : List Value → Bool
  | [id, route, .list params, .text _] =>
    match Router.whole id with
    | some id => 1 ≤ id && id < Router.maxEntryId && p.makesPlace route params
    | none => false
  | _ => false

/-- Whether a record's fields are a location of this plan (the Rust's
`Tables::makes_location`): a place of it and a query, a text. -/
def makesLocation (p : Plan) : List Value → Bool
  | [route, .list params, .text _] => p.makesPlace route params
  | _ => false

/-- Finds a variant row of a tagged enum by its variant name string. -/
def findVariant? (p : Plan) (variants : Rows) (tag : String) : Option VariantRow :=
  (rows p.variants variants).bind fun vs =>
    vs.find? fun v => p.strings[v.name]? == some tag

mutual
/-- Whether a value is a value of type `ty`. A type row that does not exist
fits nothing. In a plan with a router, a value of its entries' type fits
only when it is an entry a step of this plan could make (`makesEntry`),
wherever it is, and a value of its location type only when it is a
location of this plan (`makesLocation`). -/
def fits (p : Plan) : Value → Nat → Bool
  | v, ty =>
    match p.types[ty]?, v with
    | some .number, .number _ => true
    | some .boolean, .bool _ => true
    | some .text, .text _ => true
    | some .duration, .duration _ => true
    | some .moment, .moment _ => true
    | some (.optional _), .none => true
    | some (.enum values), .text word => p.holdsWord values word
    | some (.shape fields), .record items =>
      items.length == fields.len && (p.entryType? != some ty || p.makesEntry items) &&
        (p.locationType? != some ty || p.makesLocation items) && fitsFields p items fields.start
    | some (.list item), .list items => fitsAll p items item
    | some (.optional inner), .some item => fits p item inner
    | some (.map key value), .record items =>
      match p.types[key]? with
      | some (.enum values) => items.length == values.len && fitsAll p items value
      | _ => false
    | some (.taggedEnum variants), .record (.text tag :: rest) =>
      match p.findVariant? variants tag with
      | some row => rest.length == row.fields.len && fitsVariantFields p rest row.fields.start
      | none => false
    | _, _ => false

def fitsAll (p : Plan) : List Value → Nat → Bool
  | [], _ => true
  | v :: vs, ty => fits p v ty && fitsAll p vs ty

/-- Each item fits the field row at its position from `field`. -/
def fitsFields (p : Plan) : List Value → Nat → Bool
  | [], _ => true
  | v :: vs, field =>
    match p.fields[field]? with
    | some row => fits p v row.ty && fitsFields p vs (field + 1)
    | none => false

/-- Each active payload item fits the variant field row at its position from `field`. -/
def fitsVariantFields (p : Plan) : List Value → Nat → Bool
  | [], _ => true
  | v :: vs, field =>
    match p.variantFields[field]? with
    | some row => fits p v row.ty && fitsVariantFields p vs (field + 1)
    | none => false
end

mutual
/-- What a value keeps outside the router's slot, read as a value of type
`ty` (the Rust's `Tables::largest_kept`): the largest id of an entry it
holds outside any router value (0 when it holds none), or `none` when a
router value in it is not a stack (`Router.stackHolds`). A router value
anywhere but the router's slot is held to a stack's own rules and no more:
its entries are not held to the router slot's next id, since a `push` not
yet stored rightly holds its new entry at that id. In a plan with no router
it is `some 0`. -/
def largestKept (p : Plan) : Value → Nat → Option Nat
  | v, ty =>
    if p.routerType? == some ty then
      if Router.stackHolds v then some 0 else none
    else if p.entryType? == some ty then
      match v with
      | .record (id :: _) => Router.whole id
      | _ => none
    else
      match p.types[ty]?, v with
      | some (.shape fields), .record items => largestKeptFields p items fields.start
      | some (.list item), .list items => largestKeptAll p items item
      | some (.optional inner), .some item => largestKept p item inner
      | some (.map _ value), .record items => largestKeptAll p items value
      | some (.taggedEnum variants), .record (.text tag :: rest) =>
        match p.findVariant? variants tag with
        | some row =>
          if rest.length == row.fields.len then
            largestKeptVariantFields p rest row.fields.start
          else none
        | none => none
      | some (.taggedEnum _), _ => none
      | _, _ => some 0

def largestKeptAll (p : Plan) : List Value → Nat → Option Nat
  | [], _ => some 0
  | v :: vs, ty =>
    match largestKept p v ty, largestKeptAll p vs ty with
    | some a, some b => some (max a b)
    | _, _ => none

def largestKeptFields (p : Plan) : List Value → Nat → Option Nat
  | [], _ => some 0
  | v :: vs, field =>
    match p.fields[field]? with
    | some row =>
      match largestKept p v row.ty, largestKeptFields p vs (field + 1) with
      | some a, some b => some (max a b)
      | _, _ => none
    | none => none

def largestKeptVariantFields (p : Plan) : List Value → Nat → Option Nat
  | [], _ => some 0
  | v :: vs, field =>
    match p.variantFields[field]? with
    | some row =>
      match largestKept p v row.ty, largestKeptVariantFields p vs (field + 1) with
      | some a, some b => some (max a b)
      | _, _ => none
    | none => none
end

/-- Whether every entry a value keeps outside a router value, read as a
value of type `ty`, has an id below `next`, the router's next id, and every
router value in it is a stack: the id line of a load and of the door. -/
def keptBelow (p : Plan) (next : Nat) (v : Value) (ty : Nat) : Bool :=
  (p.largestKept v ty).any (· < next)

/-- Which types can keep an entry or a router value outside the router's
slot (the Rust's `load_router::kept_types`), by type row: the entries'
type, the router's type, and an optional, a list, a shape or a map that
holds either, however deep. Each pass marks a type that holds a marked one;
the passes stop when one marks nothing new, and there are never more than
there are types. -/
def keptMarks (p : Plan) : Array Bool :=
  let n := p.types.size
  let entry := p.entryType?
  let router := p.routerType?
  let pass (marks : Array Bool) : Array Bool :=
    (Array.range n).map fun ty =>
      marks.getD ty false || entry == some ty || router == some ty ||
        match p.types[ty]? with
        | some (.optional inner) => marks.getD inner false
        | some (.list inner) => marks.getD inner false
        | some (.map _ value) => marks.getD value false
        | some (.shape fields) => ((rows p.fields fields).getD []).any fun f => marks.getD f.ty false
        | some (.taggedEnum variants) =>
          ((rows p.variants variants).getD []).any fun v =>
            ((rows p.variantFields v.fields).getD []).any fun f => marks.getD f.ty false
        | _ => false
  let rec go : Nat → Array Bool → Array Bool
    | 0, marks => marks
    | fuel + 1, marks =>
      let next := pass marks
      if next == marks then marks else go fuel next
  go (n + 1) (Array.replicate n false)

/-- Whether a root slot is one that can keep an entry or a router value
(the Rust's `Plan::kept_slots`), read from `marks` (`keptMarks`): a slot
other than the router's whose type is marked, in a plan with a router. -/
def keptSlot (p : Plan) (marks : Array Bool) (slot : Nat) : Bool :=
  p.router.isSome && p.router != some slot && (p.slots[slot]?).any fun row => marks.getD row.ty false

/-- Values for a shape's fields: one per field, each fitting its type. -/
def fitsShape (p : Plan) (values : List Value) (shape : Nat) : Bool :=
  match p.fieldsOf? shape with
  | some fields => values.length == fields.length && (values.zip fields).all (fun (v, f) => p.fits v f.ty)
  | none => false

/-- Values arriving from outside, against the fields they must fit: one per
field, each fitting its field's type. -/
def admit (p : Plan) (values : List Value) (fields : List FieldRow) : Bool :=
  values.length == fields.length && (values.zip fields).all (fun (v, f) => p.fits v f.ty)

/-- Whether a reply's values are the parts of an answer of type `ty`
(`answerTypes?`), each fitting its type (the Rust's `admit_reply`, without
its size bounds). -/
def admitAs (p : Plan) (values : List Value) (ty : Nat) : Bool :=
  match p.answerTypes? ty with
  | some types => values.length == types.length && (values.zip types).all (fun (v, t) => p.fits v t)
  | none => false

/-- Whether a `closed` takes an entry of this stack route off the stack
(`StackRouteRow.closes`); not for a route the plan has no row for. -/
def closes (p : Plan) (route : Nat) : Bool := (p.stackRoutes[route]?).any StackRouteRow.closes

/-- The side that judges a task at rest: its `on rest` entry's, none for a
task that starts nothing (the Rust's `tasks::judged_on`). -/
def judgedOn (p : Plan) (row : TaskRow) : Option Place :=
  (row.starts >>= (p.entries[·]?)).map (·.starts)

/-- The `on rest` entry of its own that task `i` starts through (`once`),
when that row names it (the Rust's `tasks::own_row`). -/
def ownRow (p : Plan) (i : Nat) (row : TaskRow) : Option Nat := do
  let entry ← row.starts
  let e ← p.entries[entry]?
  match e.on with
  | .rest (some named) => if named == i then some entry else none
  | _ => none

end Plan

end NuxMachine
