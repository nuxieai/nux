import NuxMachine.Begin

/-!
The text form of a transcript, line for line the harness's stable text form
(`nux-machine-harness`'s `transcript.rs`, which is the reference for the
format): one line for the event, one per effect, one for the record after;
for a delivery of sends, one line naming them and one for the record; for
a copy given out, a forwarded start and a client's ending, the lines their
own functions below write; for `begin`, `noted` and `goal`, one line saying what was asked and
found and one for the counts after; for a new record the host made, one
line naming it and one for the record.
The view and `scene` effects are not modeled: the case writer leaves the
view lines and the `scene` effect lines out of the Rust text, and the model
writes neither.

A number is written as the Rust writes it: its shortest readable form, `#`,
and its 16 hex digit bit pattern. The model compares numbers by their bits
only. The readable part is a function of the bits, worked out by Rust's
float printing, which the model does not reproduce: it is looked up by bits
in a table the case writer hands over (`spell`). The table holds every number
Rust wrote, so a number the model makes that Rust never wrote has no entry
and is written `?#bits`, which matches no line Rust wrote.
-/

namespace NuxMachine

/-- `n` in lowercase hex, at least `width` digits. -/
def hex (n : Nat) (width : Nat := 0) : String :=
  let digits := Nat.toDigits 16 n
  String.ofList (List.replicate (width - digits.length) '0' ++ digits)

/-- A text in quotes on one line: a quote and a backslash escaped, a control
character as its code. -/
def quote (s : String) : String :=
  let body := s.toList.foldl (init := "") fun out c =>
    if c == '"' then out ++ "\\\""
    else if c == '\\' then out ++ "\\\\"
    else if c.toNat < 0x20 || c.toNat == 0x7f then out ++ "\\u{" ++ hex c.toNat ++ "}"
    else out.push c
  "\"" ++ body ++ "\""

/-- How a number's bits are written readably. -/
abbrev Spell := UInt64 → String

mutual
def showValue (spell : Spell) : Value → String
  | .number n => spell n.toBits ++ "#" ++ hex n.toBits.toNat 16
  | .bool b => toString b
  | .text s => quote s
  | .none => "none"
  | .some v => "some(" ++ showValue spell v ++ ")"
  | .record items => "{" ++ showItems spell items ++ "}"
  | .list items => "[" ++ showItems spell items ++ "]"
  | .duration ms => s!"duration({ms})"
  | .moment ms => s!"moment({ms})"

def showItems (spell : Spell) : List Value → String
  | [] => ""
  | [v] => showValue spell v
  | v :: rest => showValue spell v ++ ", " ++ showItems spell rest
end

def showValues (spell : Spell) (items : List Value) : String := "[" ++ showItems spell items ++ "]"

/-- A row by its number and, when the plan has one, its name. -/
def named (pfx : String) (n : Nat) (name : Option String) : String :=
  pfx ++ toString n ++ (name.map (":" ++ quote ·)).getD ""

/-- A route by its row: of `routes`, or in a plan with a router of
`stackRoutes`. -/
def showRoute (p : Plan) (route : Nat) : String :=
  match p.router with
  | none => named "p" route (p.routes[route]? >>= fun r => p.strings[r.name]?)
  | some _ => named "p" route (p.stackRoutes[route]? >>= fun r => p.strings[r.name]?)

def showHandler (p : Plan) (handler : Nat) : String :=
  named "h" handler (p.handlers[handler]? >>= fun h => p.strings[h.event]?)

def showAction (p : Plan) (action : Nat) : String :=
  named "a" action (p.actions[action]? >>= fun a => p.strings[a.name]?)

def showExtern (p : Plan) (ext : Nat) : String :=
  named "x" ext (p.externs[ext]? >>= fun x => p.strings[x.name]?)

def showResource (p : Plan) (r : Nat) : String :=
  named "r" r (p.resources[r]? >>= fun x => p.strings[x.name]?)

def showFact (p : Plan) (f : Nat) : String :=
  named "f" f (p.facts[f]? >>= fun x => p.strings[x.name]?)

def showTask (p : Plan) (k : Nat) : String :=
  named "t" k (p.tasks[k]? >>= fun x => p.strings[x.name]?)

def showDerive (p : Plan) (d : Nat) : String :=
  named "d" d (p.derives[d]? >>= fun x => p.strings[x.name]?)

def showMutation (p : Plan) (m : Nat) : String :=
  named "m" m (p.mutations[m]? >>= fun x => p.strings[x.name]?)

def showRead (p : Plan) (q : Nat) : String :=
  named "q" q (p.reads[q]? >>= fun x => p.strings[x.name]?)

def showFailure (f : Failure) : String :=
  f.code ++ "(" ++ quote f.reason ++ ", " ++ quote f.message ++ ")"

def showMoment (m : Option Int) : String := (m.map toString).getD "none"

def showResourceState (spell : Spell) : ResourceState → String
  | .loading => "loading"
  | .ready v => "ready(" ++ showValue spell v ++ ")"
  | .failed => "failed"
  | .«open» => "open"

def showFactKnown (spell : Spell) (k : FactKnown) : String :=
  showValue spell k.value ++ " changed=" ++ showMoment k.changed ++ " became_true=" ++ showMoment k.becameTrue

def showTarget (p : Plan) : FactTarget → String
  | .here => "here"
  | .clear => "clear"
  | .fact f => showFact p f

def showItem (spell : Spell) (p : Plan) : KnownItem → String
  | .resource r state changed =>
    showResource p r ++ " " ++ showResourceState spell state ++ s!" changed={changed}"
  | .fact target value changed becameTrue =>
    showTarget p target ++ " " ++ showFactKnown spell ⟨value, some changed, becameTrue⟩

/-- A task: its row, where it is (armed with when it next comes due), the
moment it last fired and its key. -/
def showTaskRecord (spell : Spell) (p : Plan) (i : Nat) (k : TaskRecord) : String :=
  let state := match k.state with
    | .idle => "idle"
    | .spent => "spent"
    | .due at_ => s!"due(at={at_})"
    | .armed at_ due =>
      s!"armed(at={at_} due={showMoment due} next={showMoment (p.tasks[i]? >>= fun row => nextDue row at_ due k.fired)})"
  showTask p i ++ " " ++ state ++ " fired=" ++ showMoment k.fired ++ " key="
    ++ ((k.key.map (showValue spell)).getD "none")

def showId (id : Id) : String := s!"{id.record}/{id.generation}/{id.counter}"

def showIds (ids : List Id) : String := "[" ++ ", ".intercalate (ids.map showId) ++ "]"

def showEvent (spell : Spell) (p : Plan) (e : Event) : String :=
  let head := s!"event {e.kind.name} now={e.now} side={e.side.name} plan={hex e.plan.toNat 16} generation={e.generation}"
  match e.kind with
  | .start entry fields => head ++ s!" entry=e{entry} fields=" ++ showValues spell fields
  | .scene inst heard values _ =>
    head ++ s!" instance=#{inst}" ++ heard ++ " values=" ++ showValues spell values
  | .closed inst => head ++ s!" instance=#{inst}"
  | .reply call (.value fields) => head ++ " call=" ++ showId call ++ " value=" ++ showValues spell fields
  | .reply call (.failure f) => head ++ " call=" ++ showId call ++ " failure=" ++ showFailure f
  | .known items => head ++ " items=[" ++ ", ".intercalate (items.map (showItem spell p)) ++ "]"
  | .arrive items given =>
    let given := if given.isEmpty then "" else
      let one := fun (g : GivenValue) =>
        s!"{g.slot}" ++ ((p.slots[g.slot]? >>= fun row => p.strings[row.name]?).map (" " ++ quote · ++ "=")).getD "="
          ++ showValue spell g.value ++ s!" changed={g.changed}"
      " given=[" ++ ", ".intercalate (given.map one) ++ "]"
    head ++ " items=[" ++ ", ".intercalate (items.map (showItem spell p)) ++ "]" ++ given
  | .wake | .opened => head
  | .environment values => head ++ " environment=" ++ showValues spell values
  | .place inst values => head ++ s!" instance=#{inst} place=" ++ showValues spell values
  | .carried into intoPath from_ fromPath _ => head ++ s!" into=#{into}" ++ intoPath ++ s!" from=#{from_}" ++ fromPath
  | .navigate address => head ++ " address=" ++ quote address
  | .refreshed answers =>
    head ++ " answers=[" ++ ", ".intercalate (answers.map fun (q, args, reply) =>
      showRead p q ++ " arguments=" ++ showValues spell args ++ match reply with
        | .value fields => " value=" ++ showValues spell fields
        | .failure f => " failure=" ++ showFailure f) ++ "]"

/-- How a record ended: its name, then what a call's record answered
(` answer=[...]`) or failed with (` failure=...`). -/
def showEnding (spell : Spell) (e : Ending) : String :=
  e.name ++ match e with
    | .answered fields => " answer=" ++ showValues spell fields
    | .failed f => " failure=" ++ showFailure f
    | _ => ""

def showEffect (spell : Spell) (p : Plan) : Effect → String
  | .present route inst presentation =>
    "present route=" ++ showRoute p route ++ s!" instance=#{inst} presentation={presentation.name}"
  | .pop inst => s!"pop instance=#{inst}"
  | .dismiss reason => "dismiss reason=" ++ (reason.map quote).getD "none"
  | .end reason => "end reason=" ++ showEnding spell reason
  | .note kind record generation counter => s!"note {kind.name} id={record}/{generation}/{counter}"
  | .call id ext place args awaited =>
    "call id=" ++ showId id ++ " extern=" ++ showExtern p ext ++ s!" place={place.name} arguments="
      ++ showValues spell args ++ " awaited=" ++ (if awaited then "yes" else "no")
  | .wakeAt at_ => "wake_at at=" ++ showMoment at_
  | .save generation slots =>
    let slot := fun ((i, v) : Nat × Value) =>
      s!"{i}" ++ ((p.slots[i]? >>= fun s => p.strings[s.name]?).map (" " ++ quote · ++ "=")).getD "=" ++ showValue spell v
    s!"save generation={generation} slots=[" ++ ", ".intercalate (slots.map slot) ++ "]"
  | .handOver => "hand_over"

/-- An owed item with the action and `else` its row names, as the Rust
writes it; `?` when the row is missing, which loading refuses. -/
def showOwedItem (spell : Spell) (p : Plan) (rows : Option (Nat × Option Nat)) (args : List Value)
    (since : Int) (deadline : Option Int) : String :=
  let (action, «else») := match rows with
    | some (a, e) => (showAction p a, (e.map (showAction p)).getD "none")
    | none => ("?", "?")
  let deadline := match deadline with
    | some d => s!"{d}"
    | none => "?"
  action ++ " args=" ++ showValues spell args ++ s!" since={since} deadline=" ++ deadline ++ " else="
    ++ «else»

/-- What is owed, in step 9's order, each deadline as counted, open or not. -/
def showOwed (spell : Spell) (p : Plan) (entry : Option Nat) (o : Owed) : List String :=
  (o.entry.map fun e =>
      showOwedItem spell p (o.rows p entry .entry) e.args e.since (o.deadline p entry false .entry)).toList

/-- Each mutation row's place in the record: what landed, the failure, the
sends out and waiting. Written only for a plan that has mutations. -/
def showMutations (spell : Spell) (p : Plan) (r : Record) : String :=
  if p.mutations.size == 0 then "" else
  let one := fun (m : Nat) =>
    let x := (r.mutations[m]?).getD {}
    let out := x.out.map fun o => showId o.id ++ " " ++ showExtern p o.ext
    let waiting := x.waiting.map fun w => showExtern p w.ext ++ " arguments=" ++ showValues spell w.args
    showMutation p m ++ " value=" ++ ((x.value.map (showValue spell)).getD "none")
      ++ " failure=" ++ ((x.failure.map showFailure).getD "none")
      ++ " out=[" ++ ", ".intercalate out ++ "] waiting=[" ++ ", ".intercalate waiting ++ "]"
  " mutations=[" ++ ", ".intercalate ((List.range p.mutations.size).map one) ++ "]"

/-- Each read row's facts in the record: its answer and the arguments it
answers, its failure and the arguments it failed for, the ask out and its
arguments, and whether a newer answer is owed. Written only for a plan that
has reads. -/
def showReads (spell : Spell) (p : Plan) (r : Record) : String :=
  if p.reads.size == 0 then "" else
  let one := fun (q : Nat) =>
    let x := (r.reads[q]?).getD {}
    let opt := fun (v : Option Value) => (v.map (showValue spell)).getD "none"
    let retry := if x.hasRetryState then
      s!" retry_attempts={x.retryAttempts} retry_at={showMoment x.retryAt} retry_for={opt x.retryFor}"
    else ""
    showRead p q ++ " value=" ++ opt x.value ++ " answers=" ++ opt x.answers
      ++ " failure=" ++ ((x.failure.map showFailure).getD "none")
      ++ " failed_for=" ++ opt x.failedFor
      ++ " out=" ++ ((x.out.map showId).getD "none")
      ++ " out_for=" ++ opt x.outFor
      ++ " refresh=" ++ (if x.refresh then "true" else "false") ++ retry
  " reads=[" ++ ", ".intercalate ((List.range p.reads.size).map one) ++ "]"

def showRecord (spell : Spell) (p : Plan) (r : Record) : String :=
  let slots := (List.range r.slots.length).zip r.slots |>.map fun (i, v) =>
    let name := (p.slots[i]? >>= fun s => p.strings[s.name]?).map (quote · ++ "=")
    name.getD "" ++ showValue spell v
  let presented := r.presented.map fun q => showRoute p q.route ++ s!"#{q.inst}"
  let sends := r.sends.map fun x =>
    showId x.id ++ " " ++ showExtern p x.send ++ " fields=" ++ showValues spell x.fields
      ++ ((x.cause.map fun c => s!" cause=t{c.task}@{c.armed}~{c.due}#{c.index}").getD "")
  s!"plan={hex r.plan.toNat 16} version={r.version} id={r.id} generation={r.generation} counter={r.counter} entry="
    ++ (r.entry.map (s!"e{·}")).getD "none"
    ++ " slots=[" ++ ", ".intercalate slots ++ "]"
    ++ " presented=[" ++ ", ".intercalate presented ++ "]"
    ++ " first_shown=" ++ (r.firstShown.map toString).getD "none"
    ++ " ended=" ++ (r.ended.map (showEnding spell)).getD "no"
    ++ " sends=[" ++ ", ".intercalate sends ++ "]"
    ++ " now=" ++ showMoment r.now ++ " wake=" ++ showMoment r.wake
    ++ " resources=[" ++ ", ".intercalate (((List.range r.known.resources.length).zip r.known.resources).map
        fun (i, k) => showResource p i ++ " " ++ showResourceState spell k.state ++ " changed=" ++ showMoment k.changed) ++ "]"
    ++ " facts=[" ++ ", ".intercalate (((List.range r.known.facts.length).zip r.known.facts).map
        fun (i, k) => showFact p i ++ " " ++ showFactKnown spell k) ++ "]"
    ++ " here=(" ++ showFactKnown spell r.known.here ++ ")"
    ++ " clear=(" ++ showFactKnown spell r.known.clear ++ ")"
    ++ " stamps=[" ++ ", ".intercalate (((List.range r.stamps.length).zip r.stamps).filterMap
        fun (i, m) => if (p.derives[i]?.map (·.fact)).getD false then some (showDerive p i ++ "=" ++ showMoment m) else none) ++ "]"
    ++ " owed=[" ++ ", ".intercalate (showOwed spell p r.entry r.owed) ++ "]"
    ++ showMutations spell p r
    ++ showReads spell p r
    ++ (if p.tasks.isEmpty then "" else
      " tasks=[" ++ ", ".intercalate (((List.range r.tasks.length).zip r.tasks).map
        fun (i, k) => showTaskRecord spell p i k) ++ "]")
    ++ (if r.«open» then " open=yes" else "")
    ++ (if r.given then " given=yes" else "")
    ++ (if r.unsaid then " unsaid=yes" else "")

/-- The lines one delivered event gives: the event, each effect, the record
after. -/
def observe (spell : Spell) (p : Plan) (e : Event) (effects : List Effect) (r : Record) : List String :=
  [showEvent spell p e] ++ effects.map ("  effect " ++ showEffect spell p ·) ++ ["  record " ++ showRecord spell p r]

/-- The lines a delivery of sends gives: what was delivered, the record
after. -/
def observeDelivered (spell : Spell) (p : Plan) (ids : List Id) (r : Record) : List String :=
  ["delivered ids=" ++ showIds ids, "  record " ++ showRecord spell p r]

def yesNo (b : Bool) : String := if b then "yes" else "no"

def showEntryCounts (i : Nat) (e : EntryCounts) : String :=
  s!"e{i} starts={e.starts} last_start={showMoment e.lastStart} first_shown={showMoment e.firstShown} open={yesNo e.open}"
    ++ (if e.said then " said=yes" else "")

def showCounts (c : Counts) : String :=
  s!"plan={hex c.plan.toNat 16} now={showMoment c.now} entries=["
    ++ ", ".intercalate (((List.range c.entries.length).zip c.entries).map fun (i, e) => showEntryCounts i e) ++ "]"

/-- A host's own task marks, one per task row in order. -/
def showMarks (m : Marks) : String :=
  "[" ++ ", ".intercalate (m.held.map yesNo) ++ "]"

def showTrigger (spell : Spell) (p : Plan) : Trigger → String
  | .event name fields => "event " ++ quote name ++ " fields=" ++ showValues spell fields
  | .fact f value => "fact " ++ showFact p f ++ " becomes " ++ toString value
  | .api fields => "api fields=" ++ showValues spell fields
  | .rest => "rest"

/-- The lines a `begin` gives: what was offered and what came of it, the
counts after, and at rest the marks the host keeps. -/
def observeBegin (spell : Spell) (p : Plan) (entry : Nat) (trigger : Trigger) (side : Side) (now : Int)
    (id : Nat) (result : Except Declined Begun) (c : Counts) (marks : Option Marks) : List String :=
  let head := s!"begin entry=e{entry} trigger=" ++ showTrigger spell p trigger ++ s!" side={side.name} now={now} "
  let kept := match marks with
    | some m => ["  marks " ++ showMarks m]
    | none => []
  match result with
  | .ok b =>
    [head ++ (if b.joined then "joined" else s!"started id={id}")] ++ b.effects.map ("  effect " ++ showEffect spell p ·)
      ++ ["  record " ++ showRecord spell p b.record, "  counts " ++ showCounts c] ++ kept
  | .error why => [head ++ "declined=" ++ why.name, "  counts " ++ showCounts c] ++ kept

/-- The lines a copy given out gives: the server's record after, the
copy. -/
def observeCopied (spell : Spell) (p : Plan) (server copy : Record) : List String :=
  ["copied", "  record " ++ showRecord spell p server, "  copy " ++ showRecord spell p copy]

/-- The lines a copy that was not given gives: the server's record, as it
was. -/
def observeCopyRefused (spell : Spell) (p : Plan) (server : Record) : List String :=
  ["copy refused", "  record " ++ showRecord spell p server]

/-- The lines a forwarded start gives: what was forwarded and what came of
it, the effects of the step that settled it, the record and the counts
after. -/
def observeForwarded (spell : Spell) (p : Plan) (entry : Nat) (now : Int) (id : Nat)
    (result : Except FaultCode (Record × List Effect)) (c : Counts) : List String :=
  let head := s!"forwarded entry=e{entry} now={now} id={id} "
  match result with
  | .ok (r, effects) =>
    [head ++ "started"] ++ effects.map ("  effect " ++ showEffect spell p ·)
      ++ ["  record " ++ showRecord spell p r, "  counts " ++ showCounts c]
  | .error code => [head ++ "refused=" ++ code.name, "  counts " ++ showCounts c]

/-- The lines a client's ending gives: taken, dropped or full, its effects,
and the server's record after. -/
def observeTaken (spell : Spell) (p : Plan) (taken : Taken) (r : Record) : List String :=
  match taken with
  | .record _ => ["ending taken", "  record " ++ showRecord spell p r]
  | .dropped => ["ending dropped", "  record " ++ showRecord spell p r]
  | .full _ effects =>
    ["ending full"] ++ effects.map ("  effect " ++ showEffect spell p ·) ++ ["  record " ++ showRecord spell p r]

def observeNoted (entry : Nat) (kind : NoteKind) (now : Int) (c : Counts) : List String :=
  [s!"noted {kind.name} entry=e{entry} now={now}", "  counts " ++ showCounts c]

/-- The lines `rested` gives: the side and moment, the counts (as they
were), the marks the host keeps. -/
def observeRested (side : Side) (now : Int) (c : Counts) (m : Marks) : List String :=
  [s!"rested side={side.name} now={now}", "  counts " ++ showCounts c, "  marks " ++ showMarks m]

/-- The lines a dropped `unstarted` record gives: the record held again,
the counts after. -/
def observeUnstarted (spell : Spell) (p : Plan) (entry : Nat) (r : Record) (c : Counts) : List String :=
  [s!"unstarted entry=e{entry}", "  record " ++ showRecord spell p r, "  counts " ++ showCounts c]

end NuxMachine
