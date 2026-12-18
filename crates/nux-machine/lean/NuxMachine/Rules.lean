import NuxMachine.Plan

/-!
What a rule means (`nux-plan`'s `rules.rs`), stated again so the two can be
compared: `broken` and `passes`, which the `valid` and `problem`
instructions call.

A rule reads its field's value with one `some` taken off. A value is
answered when it is not `none`, a text is not blank and a list is not empty.
A text is blank when every character in it is whitespace, the list the web's
`trim` strips; the empty text is blank. Nothing is taken off a value.
`required` is broken by a value that is not answered; every other rule
passes one. `least n` and `most n` are broken by a number below or above
`n`, a text whose length in UTF-16 code units (`utf16Length`) is, or a list
whose count is. A format is broken by a text not of its form. A rule on
a value of another kind than it reads is not broken: the loader keeps such a
plan out, and the loader is not part of the model.
-/

namespace NuxMachine
namespace Rules

/-- The rule a value breaks first. -/
inductive Broken where
  | required | format | least | most

/-- The word `problem` gives for it. -/
def Broken.word : Broken → String
  | .required => "required"
  | .format => "format"
  | .least => "min"
  | .most => "max"

/-- Whitespace, the list the web's `trim` strips, as `rules.rs` gives it. -/
def whitespace (c : Char) : Bool :=
  let n := c.toNat
  (0x09 ≤ n && n ≤ 0x0D) || n == 0x20 || n == 0xA0 || n == 0x1680 ||
    (0x2000 ≤ n && n ≤ 0x200A) || n == 0x2028 || n == 0x2029 || n == 0x202F || n == 0x205F ||
    n == 0x3000 || n == 0xFEFF

/-- Whether every character of a text is whitespace. The empty text is
blank. -/
def blank (s : String) : Bool := s.toList.all whitespace

/-- U+0000 to U+001F and U+007F to U+009F. -/
def control (c : Char) : Bool :=
  let n := c.toNat
  n ≤ 0x1F || (0x7F ≤ n && n ≤ 0x9F)

/-- No whitespace and no control character. -/
def plain (s : List Char) : Bool := !(s.any fun c => whitespace c || control c)

/-- The ASCII letters in lower case, every other character as it is. -/
def lowerAscii (c : Char) : Char :=
  if 'A' ≤ c && c ≤ 'Z' then Char.ofNat (c.toNat + 32) else c

/-- The text split at each `sep`. -/
def split (sep : Char) (s : List Char) : List (List Char) :=
  let (last, parts) := s.foldl (init := ([], [])) fun (part, parts) c =>
    if c == sep then ([], parts ++ [part]) else (part ++ [c], parts)
  parts ++ [last]

/-- Exactly one `@`, something before it, and after it at least one `.`
with every part between dots not empty. -/
def email (s : List Char) : Bool :=
  plain s &&
    match split '@' s with
    | [before, after] =>
      let parts := split '.' after
      !before.isEmpty && parts.length ≥ 2 && parts.all (!·.isEmpty)
    | _ => false

/-- `http://` or `https://` in any letter case, then something before the
first `/`, `?` or `#`. -/
def url (s : List Char) : Bool :=
  let starts (scheme : String) := (s.take scheme.length).map lowerAscii == scheme.toList
  let rest :=
    if starts "http://" then some (s.drop 7)
    else if starts "https://" then some (s.drop 8)
    else none
  plain s &&
    match rest with
    | some r => !(r.takeWhile fun c => c != '/' && c != '?' && c != '#').isEmpty
    | none => false

/-- An optional leading `+`, then only digits, spaces, `.`, `-`, `(` and
`)`, with 7 to 15 digits. -/
def tel (s : List Char) : Bool :=
  let rest := match s with
    | '+' :: r => r
    | r => r
  let digits := (rest.filter Char.isDigit).length
  rest.all (fun c => c.isDigit || c == ' ' || c == '.' || c == '-' || c == '(' || c == ')') &&
    7 ≤ digits && digits ≤ 15

/-- Whether a text is of the form a format asks. -/
def holds : Format → String → Bool
  | .email, s => email s.toList
  | .url, s => url s.toList
  | .tel, s => tel s.toList

/-- Whether a value, its one `some` already taken off, is answered. -/
def answered : Value → Bool
  | .none => false
  | .text s => !blank s
  | .list items => !items.isEmpty
  | _ => true

/-- A text's length in UTF-16 code units, as the web's `maxlength` counts
it: a character above U+FFFF counts 2. -/
def utf16Length (s : String) : Nat :=
  s.foldl (fun n c => n + if c.toNat < 0x10000 then 1 else 2) 0

/-- What `least` and `most` compare. -/
def measure : Value → Option Float
  | .number n => some n
  | .text s => some (utf16Length s).toFloat
  | .list items => some items.length.toFloat
  | _ => none

/-- A field's rules, by kind: the last row of each kind, as `rules.rs` reads
them (a loaded plan has at most one). -/
structure Of where
  required : Bool := false
  format : Option Format := none
  least : Option Float := none
  most : Option Float := none

def rulesOf (p : Plan) (field : Nat) : Of :=
  p.rules.foldl (init := {}) fun o r =>
    if r.field != field then o
    else match r.kind with
      | .required => { o with required := true }
      | .format f => { o with format := some f }
      | .least n => { o with least := some n }
      | .most n => { o with most := some n }

/-- The first rule of `field` the value breaks, in the fixed order
`required`, `format`, `least`, `most`. -/
def broken (p : Plan) (field : Nat) (v : Value) : Option Broken :=
  let o := rulesOf p field
  let v := match v with
    | .some inner => inner
    | v => v
  if !answered v then
    if o.required then some .required else none
  else
    let formatBroken := match o.format, v with
      | some f, .text s => !holds f s
      | _, _ => false
    if formatBroken then some .format
    else match measure v with
      | none => none
      | some m =>
        let below := match o.least with
          | some n => decide (m < n)
          | none => false
        let above := match o.most with
          | some n => decide (m > n)
          | none => false
        if below then some .least
        else if above then some .most
        else none

/-- How a field's value holds shapes that `passes` reads inward. -/
inductive Holds where
  | one (shape : Nat)
  | optional (shape : Nat)
  | list (shape : Nat)

def holds? (p : Plan) (ty : Nat) : Option Holds :=
  let shape (id : Nat) := match p.types[id]? with
    | some (.shape _) => true
    | _ => false
  match p.types[ty]? with
  | some (.shape _) => some (.one ty)
  | some (.optional inner) => if shape inner then some (.optional inner) else none
  | some (.list item) => if shape item then some (.list item) else none
  | _ => none

mutual
/-- Whether a value of the shape `shape` breaks no rule of its fields, and
each shape value inside a field whose type is a shape, an optional shape or
a list of shapes passes in turn. A value that is not a record passes. -/
def passes (p : Plan) (shape : Nat) : Value → Bool
  | .record items =>
    match p.types[shape]? with
    | some (.shape fields) =>
      if fields.start + fields.len ≤ p.fields.size then passesFields p items fields.start fields.len else true
    | _ => true
  | _ => true

/-- The items against `count` field rows from `field`, as far as both go. -/
def passesFields (p : Plan) : List Value → Nat → Nat → Bool
  | [], _, _ => true
  | _ :: _, _, 0 => true
  | v :: vs, field, count + 1 =>
    let inward := match (p.fields[field]?).bind (fun row => holds? p row.ty) with
      | some (.one inner) => passes p inner v
      | some (.optional inner) => passesSome p inner v
      | some (.list inner) => passesList p inner v
      | none => true
    (broken p field v).isNone && inward && passesFields p vs (field + 1) count

def passesSome (p : Plan) (shape : Nat) : Value → Bool
  | .some held => passes p shape held
  | _ => true

def passesList (p : Plan) (shape : Nat) : Value → Bool
  | .list items => passesAll p shape items
  | _ => true

def passesAll (p : Plan) (shape : Nat) : List Value → Bool
  | [] => true
  | v :: vs => passes p shape v && passesAll p shape vs
end

end Rules
end NuxMachine
