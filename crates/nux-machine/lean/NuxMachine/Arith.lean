import NuxMachine.Value

/-!
Arithmetic, written from the rule in section 4 of the machine document: it
always gives a finite number. A result too large to hold is the largest
number that can be held, with its sign; dividing by zero gives 0. The
document is silent on the remainder: by zero it gives 0 too, which is
provisional (build plan, section 7, "For the parent thread" 1). A NaN, which
only `inf - inf` and the like could make, gives 0.

Durations and moments are whole milliseconds and saturate at the ends of
`i64`.
-/

namespace NuxMachine

/-- The largest finite double. -/
def maxFloat : Float := Float.ofBits 0x7FEFFFFFFFFFFFFF

/-- Every number arithmetic makes passes through this. -/
def saturate (x : Float) : Float :=
  if x.isNaN then 0.0
  else if x.isInf then (if x > 0.0 then maxFloat else -maxFloat)
  else x

/-- A finite double as its sign, a whole number `m` and a power `e`, its
value `± m * 2^e`. -/
def decompose (x : Float) : Bool × Nat × Int :=
  let bits : Nat := x.toBits.toNat
  let negative := bits / 2 ^ 63 == 1
  let exponent : Nat := (bits / 2 ^ 52) % 2048
  let fraction : Nat := bits % 2 ^ 52
  if exponent == 0 then (negative, fraction, -1074)
  else (negative, fraction + 2 ^ 52, (exponent : Int) - 1075)

/-- The double `± m * 2^e`, for a value that is exactly a double. -/
def compose (negative : Bool) (m : Nat) (e : Int) : Float :=
  let sign := if negative then 2 ^ 63 else 0
  if m == 0 then Float.ofBits (UInt64.ofNat sign) else
  let top := Nat.log2 m
  let power := e + top - 52
  if power ≥ -1074 then
    let mantissa := if top ≥ 52 then m / 2 ^ (top - 52) else m * 2 ^ (52 - top)
    let biased := (power + 1075).toNat
    Float.ofBits (UInt64.ofNat (sign + biased * 2 ^ 52 + (mantissa - 2 ^ 52)))
  else
    let shift := e + 1074
    let fraction := if shift ≥ 0 then m * 2 ^ shift.toNat else m / 2 ^ (-shift).toNat
    Float.ofBits (UInt64.ofNat (sign + fraction))

/-- C's `fmod`, which Rust's `%` on doubles is: `a - n * b` for `n` the
quotient truncated, exact, with the sign of `a`. Worked out on whole numbers,
since `Float` has no remainder of its own. `b` is finite and not zero. -/
def fmod (a b : Float) : Float :=
  let (negative, ma, ea) := decompose a
  let (_, mb, eb) := decompose b
  let e := min ea eb
  let left := ma * 2 ^ (ea - e).toNat
  let right := mb * 2 ^ (eb - e).toNat
  compose negative (left % right) e

def numberDivide (a b : Float) : Float := if b == 0.0 then 0.0 else a / b

/-- Provisional: by zero it is 0, as dividing is. -/
def numberRemainder (a b : Float) : Float := if b == 0.0 then 0.0 else fmod a b

/-! **A number as text** (`nux-plan`'s `Number::text`, PROVISIONAL,
UNIV-6504). A whole number has no decimal point; otherwise the text has the
fewest digits that read back as the same double, and of two such texts of
that length the one nearer the number, the one farther from zero when they are equally near.
There is never an exponent, negative zero is `0`, and any other negative
number leads with `-`.

It is worked out here from the number's bits with whole numbers only, not
with the Rust's printing or `Float.toString`: for 1 digit, then 2, up to 17,
the number cut down and rounded up to that many digits from its first; the
first count at which one of the two reads back (`nearestDouble`) gives the
digits. At 17 digits one always does. -/

/-- The double nearest the positive fraction `n / d`, ties to even, as the
whole number and power `decompose` gives a positive double, or none when it
is past the largest double. -/
def nearestDouble (n d : Nat) : Option (Nat × Int) :=
  let divided (e : Int) : Nat × Nat × Nat :=
    if e ≥ 0 then
      let below := d * 2 ^ e.toNat
      (n / below, n % below, below)
    else
      let above := n * 2 ^ (-e).toNat
      (above / d, above % d, d)
  -- `n / d` lies between `2^(log2 n - log2 d - 1)` and `2^(log2 n - log2 d + 1)`,
  -- so `n / (d * 2^e)` for this `e` lies between `2^51` and `2^53`; one
  -- power less when it is under `2^52`.
  let e : Int := (Nat.log2 n : Int) - (Nat.log2 d : Int) - 52
  let e := if (divided e).1 < 2 ^ 52 then e - 1 else e
  -- Below the smallest power a double has, it has fewer digits.
  let e := max e (-1074)
  let (q, r, below) := divided e
  let q := if 2 * r > below || (2 * r == below && q % 2 == 1) then q + 1 else q
  let (q, e) := if q == 2 ^ 53 then (q / 2, e + 1) else (q, e)
  if e > 971 then none else some (q, e)

/-- `digits` with its trailing zeros taken off, each raising `power` by one. -/
def trimZeros : Nat → Nat → Int → Nat × Int
  | 0, digits, power => (digits, power)
  | fuel + 1, digits, power =>
    if digits != 0 && digits % 10 == 0 then trimZeros fuel (digits / 10) (power + 1) else (digits, power)

/-- `count` zeros. -/
def zeros (count : Nat) : String := String.ofList (List.replicate count '0')

/-- A finite number as text. -/
def numberText (x : Float) : String :=
  let (negative, m, e) := decompose x
  if m == 0 then "0" else
  -- The number's size is exactly `num / den`.
  let num := if e ≥ 0 then m * 2 ^ e.toNat else m
  let den := if e ≥ 0 then 1 else 2 ^ (-e).toNat
  -- Its first digit is at `10^lead`: `10^lead ≤ num / den < 10^(lead + 1)`.
  let atLeast (j : Int) : Bool :=
    if j ≥ 0 then den * 10 ^ j.toNat ≤ num else den ≤ num * 10 ^ (-j).toNat
  let guess : Int := ((toString num).length : Int) - ((toString den).length : Int)
  let lead := if atLeast guess then guess else guess - 1
  -- Whether `digits * 10^k` reads back as this number.
  let readsBack (digits : Nat) (k : Int) : Bool :=
    let read := if k ≥ 0 then nearestDouble (digits * 10 ^ k.toNat) 1 else nearestDouble digits (10 ^ (-k).toNat)
    read == some (m, e)
  -- The number cut down to `count` digits: the digits, what is left over
  -- out of `bottom`, and the power of ten of the last digit.
  let cut (count : Nat) : Nat × Nat × Nat × Int :=
    let k : Int := lead + 1 - count
    let (top, bottom) := if k ≥ 0 then (num, den * 10 ^ k.toNat) else (num * 10 ^ (-k).toNat, den)
    (top / bottom, top % bottom, bottom, k)
  let pick (count : Nat) : Option (Nat × Int) :=
    let (d, r, bottom, k) := cut count
    if r == 0 then some (d, k) else
    match readsBack d k, readsBack (d + 1) k with
    | true, true => some (if 2 * r ≥ bottom then d + 1 else d, k)
    | true, false => some (d, k)
    | false, true => some (d + 1, k)
    | false, false => none
  -- Never reached: at 17 digits the nearer always reads back.
  let nearest : Nat × Int :=
    let (d, r, bottom, k) := cut 17
    (if 2 * r ≥ bottom then d + 1 else d, k)
  let (digits, k) := ((List.range 17).findSome? (fun i => pick (i + 1))).getD nearest
  let (digits, k) := trimZeros 20 digits k
  let s := toString digits
  let body :=
    if k ≥ 0 then s ++ zeros k.toNat
    else
      let point := (-k).toNat
      if s.length > point then
        String.ofList (s.toList.take (s.length - point)) ++ "." ++ String.ofList (s.toList.drop (s.length - point))
      else "0." ++ zeros (point - s.length) ++ s
  (if negative then "-" else "") ++ body

/-- Whether a character is an ASCII decimal digit `'0'..'9'`. -/
def isAsciiDigit (c : Char) : Bool :=
  '0' ≤ c && c ≤ '9'

/-- `parse_digits(text, width) -> option<number>`: exact `width` (integer in
`1..=15`) ASCII digits parsed as a non-negative integer. -/
def parseDigits (s : String) (w : Float) : Option Float :=
  if w.isNaN || w.isInf || w < 1.0 || w > 15.0 then none
  else
    let wi := w.toUInt64.toNat
    if wi < 1 || wi > 15 || wi.toFloat != w then none
    else
      let cs := s.toList
      if cs.length != wi || !cs.all isAsciiDigit then none
      else
        let acc := cs.foldl (fun a c => a * 10 + (c.toNat - '0'.toNat)) 0
        some acc.toFloat

/-- `parse_int(text) -> option<number>`: optional leading `-` + 1+ ASCII digits
within IEEE-754 safe integer bounds (`-9007199254740991..=9007199254740991`),
normalizing `"-0"` to `0`. -/
def parseInt (s : String) : Option Float :=
  let maxSafeInt : Nat := 9007199254740991
  let (neg, cs) := match s.toList with
    | '-' :: rest => (true, rest)
    | rest => (false, rest)
  if cs.isEmpty || !cs.all isAsciiDigit then none
  else
    let rec go (acc : Nat) : List Char → Option Nat
      | [] => some acc
      | c :: rest =>
        let next := acc * 10 + (c.toNat - '0'.toNat)
        if next > maxSafeInt then none else go next rest
    match go 0 cs with
    | none => none
    | some acc =>
      if acc == 0 then some 0.0
      else some (if neg then -acc.toFloat else acc.toFloat)

/-- `parse_number(text) -> option<number>`: optional leading `-` + strict ASCII
decimal (`-?[0-9]+(\.[0-9]+)?`) rounded via exact IEEE-754 round-to-nearest-even
(`nearestDouble` + `compose`), rejecting non-finite overflow and normalizing
`"-0"` / `"-0.0"` to `0`. -/
def parseNumber (s : String) : Option Float :=
  let (neg, cs) := match s.toList with
    | '-' :: rest => (true, rest)
    | rest => (false, rest)
  let rec splitDot (acc : List Char) : List Char → Option (List Char × List Char)
    | [] => some (acc.reverse, [])
    | '.' :: rest =>
      if rest.isEmpty || !rest.all isAsciiDigit then none
      else some (acc.reverse, rest)
    | c :: rest =>
      if isAsciiDigit c then splitDot (c :: acc) rest else none
  match splitDot [] cs with
  | none => none
  | some (intPart, fracPart) =>
    if intPart.isEmpty then none
    else
      -- Trim trailing zeros from fracPart so `1.000000...` stays compact.
      let fracTrim := (fracPart.reverse.dropWhile (· == '0')).reverse
      let allDigits := intPart ++ fracTrim
      let sig := allDigits.dropWhile (· == '0')
      if sig.isEmpty then some 0.0
      else
        let fracLen : Int := (fracTrim.length : Int)
        let decExp : Int := (sig.length : Int) - 1 - fracLen
        if decExp > 309 then none
        else if decExp < -325 then some 0.0
        else
          -- Cap significant digits at 770 with a sticky digit for subnormal exactness.
          let (kept, dropped) :=
            if sig.length > 770 then
              let head := sig.take 769
              let tail := sig.drop 769
              let sticky := if tail.any (· != '0') then ['1'] else ['0']
              (head ++ sticky, sig.length - 770)
            else (sig, 0)
          let scale : Int := (dropped : Int) - fracLen
          let n := kept.foldl (fun a c => a * 10 + (c.toNat - '0'.toNat)) 0
          let res :=
            if scale ≥ 0 then nearestDouble (n * 10 ^ scale.toNat) 1
            else nearestDouble n (10 ^ (-scale).toNat)
          match res with
          | none => none
          | some (q, e) =>
            if q == 0 then some 0.0 else some (compose neg q e)

namespace Arith

abbrev Result := Except String Value

def wrong (expected : String) (found : Value) : Result :=
  .error s!"expected {expected}, found {found.kind}"

def number (x : Float) : Value := .number (saturate x)

def add : Value → Value → Result
  | .number a, .number b => .ok (number (a + b))
  | .duration a, .duration b => .ok (.duration (saturateI64 (a + b)))
  | .moment a, .duration b | .duration b, .moment a => .ok (.moment (saturateI64 (a + b)))
  | .number _, b | .duration _, b | .moment _, b => wrong "number or duration" b
  | a, _ => wrong "number, duration or moment" a

def subtract : Value → Value → Result
  | .number a, .number b => .ok (number (a - b))
  | .duration a, .duration b => .ok (.duration (saturateI64 (a - b)))
  | .moment a, .duration b => .ok (.moment (saturateI64 (a - b)))
  | .moment a, .moment b => .ok (.duration (saturateI64 (a - b)))
  | .number _, b | .duration _, b | .moment _, b => wrong "number, duration or moment" b
  | a, _ => wrong "number, duration or moment" a

def numbers (op : Float → Float → Float) : Value → Value → Result
  | .number a, .number b => .ok (number (op a b))
  | .number _, b => wrong "number" b
  | a, _ => wrong "number" a

def multiply := numbers (· * ·)
def divide := numbers numberDivide
def remainder := numbers numberRemainder

def negate : Value → Result
  | .number a => .ok (number (-a))
  | .duration a => .ok (.duration (saturateI64 (-a)))
  | a => wrong "number or duration" a

/-- The order of two numbers, two durations or two moments. -/
def compare : Value → Value → Except String Ordering
  | .number a, .number b => .ok (if a < b then .lt else if a == b then .eq else .gt)
  | .duration a, .duration b | .moment a, .moment b => .ok (Ord.compare a b)
  | a, b => .error s!"cannot order {a.kind} and {b.kind}"

end Arith

end NuxMachine
