import NuxMachine.Plan

/-!
What is known to a record (section 2's `known`, section 5 of the plan's
tables): for each resource its state (loading, ready with a value, failed)
and the moment it last changed; for each fact the host hands in, `here` and
`clear` included, its value, the moment it last changed and the moment it
last became true. The host gives every moment; the step never stamps them.

Also time as the evaluator sees it: which values grow with time (a mark),
the one rule for what may be done with them, and when a comparison of one
with a fixed value next changes its answer.
-/

namespace NuxMachine

inductive ResourceState where
  | loading
  | ready (v : Value)
  | failed
  /-- Not told here: what only her device knows, as the server's record
  holds it once it has taken the record back. No value, never changed; a
  host never hands it in. It reads as `none` and its state as `loading`. -/
  | «open»

structure ResourceKnown where
  state : ResourceState
  changed : Option Int

structure FactKnown where
  value : Value
  changed : Option Int
  becameTrue : Option Int

/-- A fact as a new record holds it: its starting value, never changed. -/
def FactKnown.start (v : Value) : FactKnown := ⟨v, none, none⟩

/-- What a body read of what is known: whether any of it is open (an open
resource, or a derive that read one), and the latest moment a row of it it
read last changed. Worked out with each derive, never saved; a derive
marked as a fact is stamped by it (the Rust's `Seen`). -/
structure Seen where
  «open» : Bool := false
  latest : Option Int := none

/-- What two reads together read. -/
def Seen.join (a b : Seen) : Seen :=
  { «open» := a.«open» || b.«open»,
    latest := match a.latest, b.latest with
      | some x, some y => some (max x y)
      | some x, none => some x
      | none, y => y }

/-- A read of a resource as what is known holds it. -/
def Seen.ofResource (k : ResourceKnown) : Seen :=
  { «open» := (match k.state with | .«open» => true | _ => false), latest := k.changed }

structure Known where
  /-- One per row of `resources`. -/
  resources : List ResourceKnown
  /-- One per row of `facts`. -/
  facts : List FactKnown
  here : FactKnown
  clear : FactKnown

/-- What a new record knows: every resource loading, every host fact at
its row's starting value, `here` and `clear` false, nothing changed. -/
def Known.start (p : Plan) : Except String Known := do
  let facts ← p.facts.toList.mapM fun row =>
    match p.data[row.start]? with
    | some v => pure (FactKnown.start v)
    | none => throw s!"no constant {row.start}"
  pure { resources := p.resources.toList.map fun _ => ⟨.loading, none⟩, facts,
         here := .start (.bool false), clear := .start (.bool false) }

/-- Whether a fact's value and moments go together: a moment it became true
only for a boolean and only once it has changed, never after its last
change; and a boolean that is true became true at its last change. -/
def factHolds (isBool : Bool) (value : Value) (changed becameTrue : Option Int) : Bool :=
  match changed with
  | none => becameTrue.isNone
  | some c =>
    becameTrue.all (· ≤ c) &&
    (if isBool then
      match value with
      | .bool true => becameTrue == some c
      | .bool false => true
      | _ => false
    else becameTrue.isNone)

/-- What the evaluator reads beyond state: the event's `now`, what is
known, and the moment each derive marked as a fact last became true, by
derive row. -/
structure World where
  now : Int
  known : Known
  stamps : List (Option Int)

/-- The mark of a moment or a duration worked out from `now` (or an
optional holding one): the value is what plain evaluation gives at that
`now`, each shift saturating at the `i64` edges as unmarked arithmetic does.
A chain of saturating shifts of `now` is always `now + offset` held to
`lo..hi` (`Mark.at`), and another shift keeps that form (`Mark.shift`), so
the mark says exactly what the value is at every `now`, however long the
chain. The Rust keeps the same three numbers, its offset in an `i128`. -/
structure Mark where
  offset : Int
  lo : Int
  hi : Int
deriving BEq, Repr, Inhabited

/-- The mark of `now` itself. -/
def Mark.now : Mark := ⟨0, i64Min, i64Max⟩

/-- The value at `now`. -/
def Mark.at (k : Mark) (now : Int) : Int := max k.lo (min k.hi (now + k.offset))

/-- The mark of `v + d`, for `v` marked `k`, saturating as plain
arithmetic does: `clamp (clamp (x + o) lo hi + d)` is
`clamp (x + o + d) (clamp (lo + d)) (clamp (hi + d))`. -/
def Mark.shift (k : Mark) (d : Int) : Mark :=
  ⟨k.offset + d, saturateI64 (k.lo + d), saturateI64 (k.hi + d)⟩

/-- The mark of `now - moment`, as plain `since` gives it. -/
def Mark.since (moment : Int) : Mark := Mark.now.shift (-moment)

/-- A value the evaluator holds, and its mark when it is worked out from
`now`. Knowing the mark, rather than only that the value grows, is what
lets a comparison with a fixed value say exactly when its answer changes,
at the ends of the range too. -/
structure Entry where
  value : Value
  mark : Option Mark := none

/-- The earlier of two optional moments. -/
def earliest : Option Int → Option Int → Option Int
  | some a, some b => some (min a b)
  | some a, none => some a
  | none, b => b

/-- What an operation does with time. -/
inductive TimeOp where
  | add | subtract | compare | other

/-- The whole milliseconds of a moment or a duration; 0 for anything else. -/
def millisOf : Value → Int
  | .moment ms | .duration ms => ms
  | _ => 0

/-- Provisional choice 6 of the night log: what may be done with a value
that grows with time. The checker will refuse time compared with time
(`time.compared`), and the loader refuses any other use (`nux-plan`'s
`load_time.rs`); the machine still trips, never giving a wrong answer.
Adding an unmarked value to a marked one, or subtracting one from it, keeps
the mark, shifted by the unmarked value; comparing a marked value with an
unmarked one gives an unmarked boolean; anything else with a marked operand
(two marked values, a marked value subtracted from an unmarked one,
multiplying, dividing, negating, `since` of one) is a trip. The answer is
the result's mark, if it is marked. -/
def marksOf (op : TimeOp) (a b : Entry) : Except String (Option Mark) :=
  match op, a.mark, b.mark with
  | _, none, none => .ok none
  | .add, some k, none => .ok (some (k.shift (millisOf b.value)))
  | .add, none, some k => .ok (some (k.shift (millisOf a.value)))
  | .subtract, some k, none => .ok (some (k.shift (-millisOf b.value)))
  | .compare, some _, none | .compare, none, some _ => .ok none
  | _, _, _ => .error "time worked out from now where the machine cannot say when it changes"

inductive Cmp where
  | lt | le | gt | ge | eq | ne

/-- `a cmp b` is `b (mirror cmp) a`. -/
def Cmp.mirror : Cmp → Cmp
  | .lt => .gt | .le => .ge | .gt => .lt | .ge => .le | .eq => .eq | .ne => .ne

def Cmp.holds : Cmp → Int → Int → Bool
  | .lt, x, c => x < c
  | .le, x, c => x ≤ c
  | .gt, x, c => x > c
  | .ge, x, c => x ≥ c
  | .eq, x, c => x == c
  | .ne, x, c => x != c

/-- Two time values of the same kind, with `some` taken off both in step. -/
def pairTimes : Value → Value → Option (Int × Int)
  | .some a, .some b => pairTimes a b
  | .duration a, .duration b => some (a, b)
  | .moment a, .moment b => some (a, b)
  | _, _ => none

/-- When `v cmp c` next changes its answer, where `v` is `k.at now` and `c`
is fixed. `v` never falls as `now` grows: it is below `c` until the first
`now` where `now + offset` reaches `c` (or always, or never, as `lo` and
`hi` allow), then equal to `c` until the first where `now + offset` passes
it. So the answer can change only at `c - offset` or the moment after: of
those two, the first later than `now`, not past the range, where the answer
differs from now's. -/
def flip (cmp : Cmp) (k : Mark) (c now : Int) : Option Int :=
  let answer := fun t => cmp.holds (k.at t) c
  [c - k.offset, c + 1 - k.offset].find? fun t => now < t && t ≤ i64Max && answer t != answer now

/-- The moment the comparison `a cmp b` next changes by time alone, when
exactly one operand is marked. -/
def flipOf (cmp : Cmp) (now : Int) (a b : Entry) : Option Int :=
  match a.mark, b.mark with
  | some k, none => (pairTimes a.value b.value).bind fun (_, c) => flip cmp k c now
  | none, some k => (pairTimes b.value a.value).bind fun (_, c) => flip cmp.mirror k c now
  | _, _ => none

end NuxMachine
