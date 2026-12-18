/-!
Values as the machine has them (`nux-plan`'s `Value`).

A number is an IEEE double, compared by value (so `-0 == 0`) and printed by
its bits. Durations and moments are whole milliseconds, held inside the
`i64` range by saturating arithmetic.
-/

namespace NuxMachine

inductive Value where
  | number (n : Float)
  | bool (b : Bool)
  | text (s : String)
  /-- The empty optional. -/
  | none
  /-- A present optional. -/
  | some (v : Value)
  /-- A shape's fields, or a map's values, by position. -/
  | record (items : List Value)
  | list (items : List Value)
  | duration (ms : Int)
  | moment (ms : Int)

namespace Value

mutual
/-- Equality as the Rust derives it: numbers by value, everything else by
structure. -/
def beq : Value → Value → Bool
  | .number a, .number b => a == b
  | .bool a, .bool b => a == b
  | .text a, .text b => a == b
  | .none, .none => true
  | .some a, .some b => beq a b
  | .record a, .record b => beqList a b
  | .list a, .list b => beqList a b
  | .duration a, .duration b => a == b
  | .moment a, .moment b => a == b
  | _, _ => false

def beqList : List Value → List Value → Bool
  | [], [] => true
  | a :: as, b :: bs => beq a b && beqList as bs
  | _, _ => false
end

instance : BEq Value := ⟨beq⟩

/-- The name of a value's kind, for trip messages. -/
def kind : Value → String
  | .number _ => "number"
  | .bool _ => "boolean"
  | .text _ => "text"
  | .none | .some _ => "optional"
  | .record _ => "record"
  | .list _ => "list"
  | .duration _ => "duration"
  | .moment _ => "moment"

end Value

/-- The ends of the `i64` range, where durations and moments saturate. -/
def i64Min : Int := -9223372036854775808
def i64Max : Int := 9223372036854775807

/-- A whole number held at the ends of the `i64` range. -/
def saturateI64 (n : Int) : Int := max i64Min (min i64Max n)

end NuxMachine
