import NuxMachine.Plan

/-!
An opened link's address, matched against the router's table, and the
query values an entry keeps from it (`nux-machine`'s `address`).

An address is what the host has of the link: a path, then an optional
`?query`, then an optional `#fragment`, not percent-decoded. Only the path
is matched. One leading `/` is dropped and one trailing `/` ignored, and
the rest is split at each `/` into segments, a route's path pattern the
same way. A row matches when it has as many segments as the address: a
pattern segment that starts with `:` is a parameter, which takes one
segment that is not empty, percent-decoded; any other is fixed, compared
with the address's segment once that is percent-decoded. A row whose
pattern names a different number of parameters than its row lists matches
nothing. The first row that matches wins; with none, the `notfound` row;
with no `notfound` row, nothing. A segment that does not decode to text (a
`%` not followed by two hex digits, or bytes that are not UTF-8) matches
nothing at all.

The model leaves out the matcher's count of its work and the length an
address may have, as it leaves out the other limits.
-/

namespace NuxMachine
namespace Address

/-- A hex digit's value, by its byte. -/
def hex (b : Nat) : Option Nat :=
  if 0x30 ≤ b && b ≤ 0x39 then some (b - 0x30)
  else if 0x61 ≤ b && b ≤ 0x66 then some (b - 0x61 + 10)
  else if 0x41 ≤ b && b ≤ 0x46 then some (b - 0x41 + 10)
  else none

/-- A text's UTF-8 bytes. -/
def bytes (s : String) : List Nat := s.toUTF8.data.toList.map (·.toNat)

/-- The ranges each byte after a lead byte must be in, by the lead (the
Unicode standard's table of well-formed UTF-8); none for a byte that leads
nothing. -/
def follows (b : Nat) : Option (List (Nat × Nat)) :=
  if b < 0x80 then some []
  else if 0xC2 ≤ b && b ≤ 0xDF then some [(0x80, 0xBF)]
  else if b == 0xE0 then some [(0xA0, 0xBF), (0x80, 0xBF)]
  else if b == 0xED then some [(0x80, 0x9F), (0x80, 0xBF)]
  else if 0xE1 ≤ b && b ≤ 0xEF then some [(0x80, 0xBF), (0x80, 0xBF)]
  else if b == 0xF0 then some [(0x90, 0xBF), (0x80, 0xBF), (0x80, 0xBF)]
  else if 0xF1 ≤ b && b ≤ 0xF3 then some [(0x80, 0xBF), (0x80, 0xBF), (0x80, 0xBF)]
  else if b == 0xF4 then some [(0x80, 0x8F), (0x80, 0xBF), (0x80, 0xBF)]
  else none

/-- The bytes after a lead that are in their ranges, in order; the bytes
from the first that is not on; and whether every range was met. -/
def takeFollowing : List (Nat × Nat) → List Nat → List Nat × List Nat × Bool
  | [], rest => ([], rest, true)
  | (lo, hi) :: ranges, b :: rest =>
    if lo ≤ b && b ≤ hi then
      let (taken, after, whole) := takeFollowing ranges rest
      (b :: taken, after, whole)
    else ([], b :: rest, false)
  | _ :: _, [] => ([], [], false)

/-- The character a well-formed sequence of a lead and its following
bytes encodes. -/
def codePoint (lead : Nat) (tail : List Nat) : Nat :=
  let first := match tail.length with
    | 0 => lead
    | 1 => lead % 0x20
    | 2 => lead % 0x10
    | _ => lead % 0x08
  tail.foldl (fun acc b => acc * 64 + b % 64) first

/-- Bytes read as UTF-8: each well-formed sequence its character and, but
with `strict`, each maximal part of an ill-formed one a replacement
character, as Rust's `String::from_utf8_lossy` reads them; with `strict`,
none at the first ill-formed one, as `String::from_utf8`. `fuel` is the
bytes' count: each turn reads at least one. -/
def utf8 (strict : Bool) : Nat → List Nat → Option (List Char)
  | 0, _ => some []
  | _, [] => some []
  | fuel + 1, b :: rest =>
    let (read, after) : Option Char × List Nat :=
      match follows b with
      | none => (none, rest)
      | some ranges =>
        match takeFollowing ranges rest with
        | (tail, after, true) => (some (Char.ofNat (codePoint b tail)), after)
        | (_, after, false) => (none, after)
    match read with
    | some c => (c :: ·) <$> utf8 strict fuel after
    | none => if strict then none else ('�' :: ·) <$> utf8 strict fuel after

/-- A path segment's bytes percent-decoded: none for a `%` not followed by
two hex digits. A `+` is itself. -/
def unescapePath : List Nat → Option (List Nat)
  | [] => some []
  | 0x25 :: h :: l :: rest => do
    let hi ← hex h
    let lo ← hex l
    ((hi * 16 + lo) :: ·) <$> unescapePath rest
  | 0x25 :: _ => none
  | b :: rest => (b :: ·) <$> unescapePath rest

/-- A query part's bytes percent-decoded with `+` read as a space: a `%` not
followed by two hex digits stays as it is. -/
def unescapeQuery : List Nat → List Nat
  | [] => []
  | 0x2B :: rest => 0x20 :: unescapeQuery rest
  | 0x25 :: h :: l :: rest =>
    match hex h, hex l with
    | some hi, some lo => (hi * 16 + lo) :: unescapeQuery rest
    | _, _ => 0x25 :: unescapeQuery (h :: l :: rest)
  | b :: rest => b :: unescapeQuery rest
termination_by bytes => bytes.length

/-- A path segment percent-decoded, or none when it does not decode to
text. -/
def decodeText (s : String) : Option String := do
  let b ← unescapePath (bytes s)
  let cs ← utf8 true b.length b
  pure (String.ofList cs)

/-- A query part percent-decoded with `+` read as a space, bytes that are
not UTF-8 replacement characters. -/
def decodeQuery (s : String) : String :=
  let b := unescapeQuery (bytes s)
  String.ofList ((utf8 false b.length b).getD [])

/-- `query(entry, name)` over an entry's query (the Rust's
`address::query_value`): split at each `&`, an empty part skipped, a part
with no `=` a name with an empty value; the first value whose name, decoded,
is `name`, decoded; empty text when there is none. -/
def queryValue (query name : String) : String :=
  let parts := (query.splitOn "&").filter (· ≠ "")
  let found := parts.findSome? fun part =>
    let cs := part.toList
    let key := cs.takeWhile (· != '=')
    let value := (cs.drop key.length).drop 1
    if decodeQuery (String.ofList key) == name then some (decodeQuery (String.ofList value)) else none
  found.getD ""

/-- The path and the query of an address: the path ends at the first `?` or
`#`; the query runs from after a `?` that comes first to the first `#`. -/
def split (address : String) : String × String :=
  let cs := address.toList
  let path := cs.takeWhile fun c => c != '?' && c != '#'
  let query := match cs.drop path.length with
    | '?' :: after => after.takeWhile (· != '#')
    | _ => []
  (String.ofList path, String.ofList query)

/-- A path's segments: one leading `/` dropped, one trailing `/` ignored,
the rest split at each `/`. The empty path and `/` have none. -/
def segments (path : String) : List String :=
  let cs := path.toList
  let cs := match cs with
    | '/' :: rest => rest
    | _ => cs
  let cs := if cs.getLast? == some '/' then cs.dropLast else cs
  if cs.isEmpty then [] else (String.ofList cs).splitOn "/"

/-- Whether a pattern's segments match the decoded segments, and the
parameter values it takes in the order the pattern writes them. -/
def matchRow (pattern : List String) (params : Nat) (segs : List String) : Option (List Value) :=
  if (pattern.filter (·.startsWith ":")).length != params || pattern.length != segs.length then none
  else (pattern.zip segs).foldlM (init := []) fun values (wanted, segment) =>
    if wanted.startsWith ":" then
      if segment.isEmpty then none else some (values ++ [.text segment])
    else if wanted == segment then some values else none

/-- The location an address names in a plan with a router (the Rust's
`address::matched`): the first row whose path matches it, or the
`notfound` row when none does, with its parameter values and the address's
query as handed. None when nothing matches and there is no `notfound` row,
and for a segment that does not decode to text. -/
def matched? (p : Plan) (address : String) : Option (Nat × List Value × String) := do
  let _ ← p.router
  let (path, query) := split address
  let segs ← (segments path).mapM decodeText
  let found := (List.range p.stackRoutes.size).findSome? fun i => do
    let row ← p.stackRoutes[i]?
    let pattern ← p.strings[row.path]?
    let values ← matchRow (segments pattern) row.params segs
    pure (i, values)
  match found with
  | some (route, values) => pure (route, values, query)
  | none =>
    let route ← p.notfound
    pure (route, [], query)

/-- Whether an address is taken (the Rust's `address::takes`): the root
hears `navigate` and the address gives a location. -/
def takes (p : Plan) (address : String) : Bool :=
  p.navigate.isSome && (matched? p address).isSome

end Address
end NuxMachine
