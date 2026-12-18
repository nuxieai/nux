# The Nux machine in Lean

A small Lean 4 model of `nux-machine`'s step, written from
`specs/experience-machine.md` section 4, and a difference test that runs the
same cases through the model and the Rust.

## What it checks

`nux_machine_difftest` (in `nux-machine-harness`) writes every scripted
scenario the harness tests use, plus seeded random walks of valid and invalid
events over their plans, plus walks over plans from the harness's seeded plan
generator (`src/generate.rs`), into one generated Lean file: each plan, its starting
record, every event, and the transcript text the Rust harness wrote for it.
The model steps the same events from the same record, writes the same text
form (each event, its effects, the record after it) and compares line for
line. Each disagreement prints with the case name, the event number and both
lines. A second line counts the cases, events and disagreements that came
from the plan generator.

A shape's rules (`NuxMachine/Rules.lean`) are checked twice. The generated
plans carry rules and programs that run `valid` and `problem`, so the walks
compare them, and the case writer says how many cases hold each. Before the
cases run, the model judges every row of `nux-plan`'s
`tests/vectors/formats.tsv` and measures every text of its
`tests/vectors/lengths.tsv`, the same lists the Rust's `tests/rules.rs`
reads, and the run fails on any row it answers otherwise.

`NuxMachine/Props.lean` holds the properties of the spec's section 12. The
check in step 1 leaving the record unchanged (`step1_unchanged`) is proved;
so are `begin_declined_unchanged` (a declined trigger counts nothing) and
`counted_never_met` with `met_is_counted` (a goal window is counted at most
once); the others are stated as propositions still to prove.

What the model leaves out: the Rust's limits and budgets (the cases stay well
inside them, the generation's `MAX_GENERATION` among them), and the
loader's own checks. Loading promises
a record that is safe to step, not one some step could have left (the
module note in `src/record.rs` says what that means). The part loading
cannot check is proved here for every record, loaded or not: on the server
no step presents or calls a `client` declaration (`server_never_presents`).

Tasks, `known`, `wake`, time worked out from `now`, `home`, run or owe, the
owed list, `arrive` and `hand over` are modelled, and so are section 6's
counts, `begin` and `goal` (`NuxMachine/Begin.lean`). The harness plays both hosts; its
catching up (delivering each asked-for `wake` when its clock moves) and its
moving the record (raising the generation, then `arrive` on the host that
took it) reach the model as ordinary `wake` and `arrive` events and `handed`
inputs in the transcript. Its triggers reach the model as `begin` inputs
with what the side knew and the answers it held for reads of the root, the notes it takes into the counts as `noted`
inputs, its goal checks as `goal` inputs, and each new record it made for a
`start` as a `fresh` input.

An opened link's address (`navigate`) is modelled with the router: the
matcher and `query`'s decoding (`NuxMachine/Address.lean`), the query an
entry and a location carry, and the step that runs the root's `on
navigate` line. The walks hand generated addresses to plans whose root
hears one. The matcher's count of its work and the length an address may
have are limits, left out with the others.

## Running it

From the repository root, with [elan](https://github.com/leanprover/elan)
installed:

```sh
bash tools/nuxie-editor/crates/nux-machine/lean/difftest.sh [walks] [seed] [plans]
```

It builds and runs the case writer through the repository's Bazel entry
point, builds the model with `lake build`, and runs the cases. It exits
nonzero on any disagreement. `walks` (default 25) is the number of walks per
plan; `seed` (default 1) seeds them; `plans` (default 40) is how many
generated plans get three walks each. A walk that catches up past the
harness's limit is left out and counted in the case writer's line.

It is run by hand. No Buildkite lane runs it yet.
