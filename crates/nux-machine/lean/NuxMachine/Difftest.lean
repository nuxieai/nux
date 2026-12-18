import NuxMachine.Observe
import NuxMachine.Props
import Std.Data.HashMap

/-!
The run that holds the Rust step to this one. A case is a plan, the record
the Rust started from, and every input the Rust harness gave it (an event,
or a delivery of sends) with the text the harness wrote for it. The model
starts from the same record, takes the same inputs, writes its own text and
compares line for line.
-/

namespace NuxMachine

/-- A record as saved: everything but its derives. -/
structure Saved where
  plan : UInt64
  version : Nat
  id : Nat
  generation : Nat
  counter : Nat
  entry : Option Nat
  slots : List Value
  presented : List Presented
  firstShown : Option Int
  ended : Option Ending
  sends : List Sent
  heldExposures : List HeldExposure := []
  now : Option Int
  wake : Option Int
  known : Known
  stamps : List (Option Int)
  owed : Owed
  mutations : List MutationRecord := []
  reads : List ReadRecord := []
  tasks : List TaskRecord := []
  «open» : Bool := false
  given : Bool := false
  unsaid : Bool := false

/-- Where a case's record comes from. -/
inductive Start where
  /-- A new record with this id. -/
  | fresh (id : Nat)
  /-- A saved record, which the Rust loaded. Its derives are worked out from
  its slots and what it knows at its clock, as loading does, reading its
  stamps as they are; the loader's own checks are not modelled. -/
  | saved (s : Saved)

/-- What the harness hands the record: an event, the host saying these
sends were delivered, or one of the server's operations on copies and
endings. Or what it asks of the person's counts: a trigger
offered to an entry's `begin` with what the side knows and the id a record
it starts gets (a start gives the record and the counts together), a
record's note taken into them, `goal` asked with what is known. -/
inductive Input where
  | event (e : Event)
  /-- The server gives a copy out (`Record.give`): the record is the
  server's after it. -/
  | copied
  /-- The server's record of a start a client forwarded
  (`Record.forwarded`): it becomes the record, and the counts are counted. -/
  | forwarded (known : Known) (entry : Nat) (fields : List Value) (unsaid : Bool) (now : Int) (id : Nat)
  /-- The server takes a client's ending, this saved copy
  (`takeEnding`). -/
  | takeEnding (copy : Saved)
  /-- `begin` with what this client was offered: the saved copy and whether
  it ended that Client Experience here. At rest, with the host's own marks
  (`beginAtRest`). -/
  | beginOut (known : Known) (held : List HeldAnswer) (entry : Nat) (trigger : Trigger) (side : Side) (now : Int)
      (id : Nat) (marks : Option Marks) (offered : Saved) (endedHere : Bool)
  /-- An event whose step 11 trips, as the Rust says, in this fault. -/
  | viewTrips (e : Event) (code : FaultCode)
  | delivered (ids : List Id)
  /-- `begin`, with what the side knew and the answers it held for reads;
  at rest, with the host's own marks (`beginAtRest`). -/
  | begin (known : Known) (held : List HeldAnswer) (entry : Nat) (trigger : Trigger) (side : Side) (now : Int)
      (id : Nat) (marks : Option Marks)
  | noted (entry : Nat) (kind : NoteKind) (now : Int)
  /-- `begin` declined `rest`, and the host kept the marks `rested` gave
  for its own (`marks`). -/
  | rested (known : Known) (held : List HeldAnswer) (side : Side) (now : Int) (marks : Marks)
  /-- A start's step ended its record `unstarted`: the host dropped it and
  holds the record it held before the start again (`unstarted`). -/
  | unstarted (entry : Nat)

structure Case where
  name : String
  plan : Plan
  start : Start
  /-- The counts of the host whose record this is, as they stood when the
  case began: a client's, for a copy it started or joined, are its own. -/
  counts : Counts
  /-- Each input the Rust harness gave, and the text it wrote for it. -/
  events : List (Input × String)

/-- A saved record as the model holds it: its derives are worked out from
its slots and what it knows at its clock, as loading does. -/
def Saved.record (p : Plan) (s : Saved) : Except Trip Record := do
    -- An ended record keeps no derives, as a step leaves it.
    let st : State := { slots := s.slots, derives := [], stamps := s.stamps, mutations := s.mutations,
                        asks := s.reads }
    let st ← if s.ended.isSome then pure st
      else recompute p ⟨s.now.getD 0, s.known⟩ st false
    pure { plan := s.plan, version := s.version, id := s.id, generation := s.generation,
           counter := s.counter, entry := s.entry, slots := s.slots, derives := st.derives,
           presented := s.presented, firstShown := s.firstShown, ended := s.ended,
           sends := s.sends, heldExposures := s.heldExposures, marks := st.marks, seen := st.seen, stamps := s.stamps,
           horizon := st.horizon, asking := st.asking, now := s.now, wake := s.wake, known := s.known,
           owed := s.owed, mutations := s.mutations, reads := s.reads, tasks := s.tasks,
           «open» := s.«open», given := s.given, unsaid := s.unsaid }

def Start.record (p : Plan) : Start → Except Trip Record
  | .fresh id => Record.new p id
  | .saved s => s.record p

/-- `begin`, or with the host's marks `beginAtRest`, which picks its entry
itself (`entry` is the one the Rust harness saw it pick, for the
transcript): what it gave, and the marks the host keeps after it (the same
marks when it declined). -/
def beginMarked (p : Plan) (c : Counts) (marks : Option Marks) (known : Known) (held : List HeldAnswer)
    (entry : Nat) (trigger : Trigger) (side : Side) (now : Int) (id : Nat) (out : Option Offered) :
    Except Declined Begun × Option Marks :=
  match marks with
  | none => (begin p c known held entry trigger side now id out, none)
  | some m =>
    match beginAtRest p c m known held side now id out with
    | .ok (b, m') => (.ok b, some m')
    | .error why => (.error why, some m)

/-- Line `i` of a text, or a marker past its end. -/
def lineAt (lines : List String) (i : Nat) : String := lines[i]?.getD "(no line)"

/-- Each disagreement in one case, as printable text. -/
def Case.disagreements (spell : Spell) (c : Case) : List String :=
  match c.start.record c.plan with
  | .error why => [s!"{c.name}: the model cannot make the starting record: {why}"]
  | .ok record =>
    -- `before`: the record held before the last start, which a dropped
    -- `unstarted` record gives back.
    let (_, _, _, _, out) := c.events.foldl (init := (record, record, c.counts, 1, ([] : List String)))
      fun (r, before, counts, n, out) (input, rust) =>
        let before' := match input with
          | .begin .. | .beginOut .. => r
          | _ => before
        let (r', counts', lean) := match input with
          | .event e =>
            let (r', effects) := step c.plan r e
            (r', counts, observe spell c.plan e effects r')
          | .viewTrips e code =>
            let (r', effects) := step c.plan r e (some code)
            (r', counts, observe spell c.plan e effects r')
          | .delivered ids =>
            let r' := r.delivered ids
            (r', counts, observeDelivered spell c.plan ids r')
          | .copied =>
            match r.give c.plan with
            | .ok (r', copy) => (r', counts, observeCopied spell c.plan r' copy)
            | .error _ => (r, counts, observeCopyRefused spell c.plan r)
          | .forwarded known entry fields unsaid now id =>
            match Record.forwarded c.plan counts id known entry fields unsaid now with
            | .ok (r', counts', effects) =>
              (r', counts', observeForwarded spell c.plan entry now id (.ok (r', effects)) counts')
            | .error code => (r, counts, observeForwarded spell c.plan entry now id (.error code) counts)
          | .takeEnding saved =>
            match saved.record c.plan with
            | .error _ => (r, counts, observeTaken spell c.plan .dropped r)
            | .ok copy =>
              let holds := lifecycleHolds c.plan copy && routerHolds c.plan copy && endingHolds c.plan copy &&
                owedHolds c.plan copy
              match takeEnding c.plan r copy holds with
              | .record r' => (r', counts, observeTaken spell c.plan (.record r') r')
              | .full r' effects => (r', counts, observeTaken spell c.plan (.full r' effects) r')
              | .dropped => (r, counts, observeTaken spell c.plan .dropped r)
          | .beginOut known held entry trigger side now id marks saved endedHere =>
            let offered := (saved.record c.plan).toOption.map fun record => ({ record, endedHere } : Offered)
            let (result, kept) := beginMarked c.plan counts marks known held entry trigger side now id offered
            match result with
            | .ok b => (b.record, b.counts, observeBegin spell c.plan entry trigger side now id result b.counts kept)
            | .error _ => (r, counts, observeBegin spell c.plan entry trigger side now id result counts kept)
          | .begin known held entry trigger side now id marks =>
            let (result, kept) := beginMarked c.plan counts marks known held entry trigger side now id none
            match result with
            | .ok b => (b.record, b.counts, observeBegin spell c.plan entry trigger side now id result b.counts kept)
            | .error _ => (r, counts, observeBegin spell c.plan entry trigger side now id result counts kept)
          | .noted entry kind now =>
            let counts' := (noted c.plan counts entry kind now).getD counts
            (r, counts', observeNoted entry kind now counts')
          | .rested known held side now marks =>
            (r, counts, observeRested side now counts ((rested c.plan counts marks known held side now).getD marks))
          | .unstarted entry =>
            let counts' := (unstarted c.plan counts entry).getD counts
            (before, counts', observeUnstarted spell c.plan entry before counts')
        let rust := (rust.splitOn "\n").filter (· ≠ "")
        let lines := List.range (max lean.length rust.length)
        let differ := lines.filter fun i => lineAt lean i != lineAt rust i
        let report := differ.map fun i =>
          s!"{c.name}, event {n}, line {i + 1}:\n  rust: {lineAt rust i}\n  lean: {lineAt lean i}"
        -- A record a step leaves goes together as `Loads` says, in the
        -- parts the model can decide: its lifecycle and its ending.
        let stepped := match input with | .event _ | .viewTrips .. => true | _ => false
        let loads := !stepped || (lifecycleHolds c.plan r' && routerHolds c.plan r' && keptHolds c.plan r' &&
          endingHolds c.plan r')
        let report := if loads then report else
          report ++ [s!"{c.name}, event {n}: the record the step left does not hold its lifecycle and ending (ended={(r'.ended.map Ending.name).getD "no"})"]
        (r', before', counts', n + 1, out ++ report)
    out

/-- A text of the formats list as it is written there: `\\` is a backslash
and `\u{hex}` the character of that number; every other character is
itself. -/
partial def unescape (cs : List Char) : Option (List Char) :=
  match cs with
  | [] => some []
  | '\\' :: '\\' :: rest => ('\\' :: ·) <$> unescape rest
  | '\\' :: 'u' :: '{' :: rest =>
    let hex := rest.takeWhile (· != '}')
    let after := rest.drop (hex.length + 1)
    let digit (c : Char) : Option Nat :=
      if c.isDigit then some (c.toNat - '0'.toNat)
      else if 'a' ≤ c && c ≤ 'f' then some (c.toNat - 'a'.toNat + 10)
      else if 'A' ≤ c && c ≤ 'F' then some (c.toNat - 'A'.toNat + 10)
      else none
    let number := hex.foldlM (init := 0) fun n c => (n * 16 + ·) <$> digit c
    match number, decide (rest.length > hex.length), hex.isEmpty with
    | some n, true, false => (Char.ofNat n :: ·) <$> unescape after
    | _, _, _ => none
  | '\\' :: _ => none
  | c :: rest => (c :: ·) <$> unescape rest

/-- Judge every row of the formats list (`nux-plan/tests/vectors/formats.tsv`:
a format, a text, and `yes` or `no` for whether it is of that form) with
`Rules.holds`, as Rust's `rules.rs` is held to the same list. Print each row
the two answer differently, then a count; give how many rows differ. -/
def checkFormats (path : String) : IO Nat := do
  let text ← IO.FS.readFile path
  let mut rows := 0
  let mut wrong := 0
  for line in text.splitOn "\n" do
    if line.isEmpty || line.startsWith "#" then continue
    rows := rows + 1
    let fields := line.splitOn "\t"
    let format : Option Format := match fields[0]? with
      | some "email" => some .email
      | some "url" => some .url
      | some "tel" => some .tel
      | _ => none
    let said : Option Bool := match fields[2]? with
      | some "yes" => some true
      | some "no" => some false
      | _ => none
    let written := (fields[1]?).bind fun t => String.ofList <$> unescape t.toList
    match format, written, said, fields.length with
    | some f, some t, some yes, 3 =>
      if Rules.holds f t != yes then
        wrong := wrong + 1
        IO.println s!"formats: the list says {fields[2]!} for {fields[0]!} {fields[1]!}, and Lean does not"
    | _, _, _, _ =>
      wrong := wrong + 1
      IO.println s!"formats: a row Lean cannot read: {line}"
  IO.println s!"formats: {rows} rows, {wrong} where Lean and the list disagree"
  pure wrong

/-- Measure every text of the lengths list (`nux-plan/tests/vectors/lengths.tsv`:
a text, a field's limit, what the field keeps, and the text's length in UTF-16
code units) with `Rules.measure`, as Rust's `rules.rs` is held to the same
list. Print each row whose length the two give differently, then a count;
give how many rows differ. -/
def checkLengths (path : String) : IO Nat := do
  let text ← IO.FS.readFile path
  let mut rows := 0
  let mut wrong := 0
  for line in text.splitOn "\n" do
    if line.isEmpty || line.startsWith "#" then continue
    rows := rows + 1
    let fields := line.splitOn "\t"
    let written := (fields[0]?).bind fun t => String.ofList <$> unescape t.toList
    let length := (fields[3]?).bind String.toNat?
    match written, length, fields.length with
    | some t, some n, 4 =>
      if Rules.measure (.text t) != some n.toFloat then
        wrong := wrong + 1
        IO.println s!"lengths: the list says {fields[0]!} is {n} long, and Lean does not"
    | _, _, _ =>
      wrong := wrong + 1
      IO.println s!"lengths: a row Lean cannot read: {line}"
  IO.println s!"lengths: {rows} rows, {wrong} where Lean and the list disagree"
  pure wrong

/-- Run every case; print each disagreement and a count. Exit 1 on any. -/
def runCases (spellings : List (UInt64 × String)) (cases : List Case) : IO UInt32 := do
  let table : Std.HashMap UInt64 String := Std.HashMap.ofList spellings
  let spell : Spell := fun bits => table.getD bits "?"
  let mut events := 0
  let mut found := 0
  -- The cases from the random plan generator, by their names.
  let mut generated := 0
  let mut generatedEvents := 0
  let mut generatedFound := 0
  for c in cases do
    let fromGenerator := c.name.startsWith "generated"
    events := events + c.events.length
    if fromGenerator then
      generated := generated + 1
      generatedEvents := generatedEvents + c.events.length
    for line in c.disagreements spell do
      found := found + 1
      if fromGenerator then
        generatedFound := generatedFound + 1
      IO.println line
  IO.println s!"{cases.length} cases, {events} events, {found} lines where Lean and Rust disagree"
  IO.println s!"from the plan generator: {generated} cases, {generatedEvents} events, {generatedFound} lines where they disagree"
  pure (if found == 0 then 0 else 1)

/-- The cases, then the formats list at the path given first and the lengths
list at the path given second (`difftest.sh` gives both). Exit 1 on any
disagreement, or without both lists. -/
def runAll (args : List String) (spellings : List (UInt64 × String)) (cases : List Case) : IO UInt32 := do
  let status ← runCases spellings cases
  match args with
  | formats :: lengths :: _ =>
    let wrongFormats ← checkFormats formats
    let wrongLengths ← checkLengths lengths
    pure (if status == 0 && wrongFormats == 0 && wrongLengths == 0 then 0 else 1)
  | _ =>
    IO.println "formats and lengths: both lists are needed, so neither was checked"
    pure 1

end NuxMachine
