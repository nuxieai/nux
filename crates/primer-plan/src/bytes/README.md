# Changing a plan's byte form

The form is written by hand: the doc comment of `mod.rs` says what the bytes
are, and the files beside it write and read them. A change to a row, a table
or an enum of the plan fails to compile in this folder until it is written
here: a row is taken apart with every field named and no `..` ("pattern does
not mention field"), and a case goes to its number by a `match` with no
wildcard ("non-exhaustive patterns"). The line the compiler names is the line
to change.

Every change to the bytes ends the same way:

1. Move `PLAN_FORMAT_VERSION` in `mod.rs` up by one.
2. Write the change in `mod.rs`'s doc comment, in the table or list it
   belongs to.
3. Make the plan vectors again (below) and commit what changes.

## A new field on a row

Find the row's writer: `tables.rs` for the rows of `../tables.rs`, `flow.rs`
for the rows of `../flow.rs`, `known.rs` for the rows of `../known.rs`,
`header.rs` for the header, `mod.rs` for `Code`. Name the field in the
writer's pattern and write it in its place; read it in the same place in the
reader below, and name it where the reader builds the row. Use the part
`mod.rs` has for its kind: `write_id` and `read_id` for a row number,
`write_rows` and `read_rows` for a range, `write_code` and `read_code` for a
body, `mark` and `optional` for an optional.

## A new table

Add it to `write_plan` and `read_plan` in `tables.rs`, at the same place in
both, with `MOST_ROWS` as its bound and `ROW_BYTES` as the fewest bytes a row
takes. Write its row's writer and reader in the file that matches where the
row is declared. Add the table to "The tables, in order" and to "The rows" in
`mod.rs`.

## A new `Instr` case

In `instr.rs`, give it the next unused tag in `mod tag` (never reuse or
renumber a tag), write it in `write_instr` and read it in `read_instr`. Add
its row to the instruction table in `mod.rs`. A new `RouterOp` case or a new
field of the environment is the same, in its own table in `instr.rs`. A new
built-in changes no bytes: give it its number in the test table at the
bottom of `instr.rs` and in `mod.rs`'s list of built-ins.

## A new case of a small enum

In `codes.rs`, give it the next unused number (never reuse or renumber one).
For an enum whose cases carry nothing, add it to both of its functions there.
For one whose cases carry something, add the constant to its `mod` in
`codes.rs`, then write the case and what it carries in the row file's `match`
and read it back in the reader below it. Add it to "The cases" in `mod.rs`.

## Making the plan vectors again

The vectors in `../../tests/vectors/` are made from the plans
`../../tests/bytes_round_trip.rs` builds. From the repository's root:

```text
NUXIE_PLAN_WRITE_VECTORS=1 bash tools/nuxie-editor/scripts/bazel.sh test -p primer-plan --test bytes_round_trip -- --nocapture > vectors.log
grep '^vector ' vectors.log | while read -r _ name hex; do
  printf '%s' "$hex" | xxd -r -p > "tools/nuxie-editor/crates/primer-plan/tests/vectors/$name.bin"
done
```

On the build pool the printed lines are the output, and the loop turns them
into the files (`../../tests/vectors/README.md`).
