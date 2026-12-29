# nux-wire vectors

Each `.bin` file is one thing in the Nux byte form, at the format version in
its header (bytes 6 and 7, little-endian). The form itself is written in the
doc comment of `../../src/lib.rs`. An encoder in another language (an SDK,
the server) is right when it makes exactly these bytes for these values, and
a decoder when it reads them back as these values.

`../vectors.rs` builds every value below by hand and checks both ways: the
file decodes to the value, and the value encodes to the file.

The records are made up to cover the form. They name a plan
(`0123456789abcdef`) that does not exist, so no plan loads them; loading is
`Record::load`'s job, not the form's.

## Records (kind 1)

| file | holds |
| --- | --- |
| `record-not-started.bin` | A record not started: no entry, no step run, three slots at their starting values (a number, a text, an empty list), one empty mutation, one empty read, one idle task, and what a new record knows. |
| `record-shown-and-sending.bin` | A record started from entry 0, generation 1. A component is up (route 1, instance 4, first shown at 2 seconds). A told send is waiting delivery, made by task 0's firing (its cause). A held exposure waits on read 0 for declaration 2. A send into mutation 0 is out and another waits its turn. Read 0 has an answer and an ask out, with a refresh owed. Task 0 is armed with a key. The entry's `do` is owed. A Client Experience is open. It knows one ready resource, one fact that became true, and `app.open`. |
| `record-read-retrying.bin` | The record above with read 0 waiting in exponential backoff (`retry_attempts = 2`, `retry_at` at 5 seconds, `retry_for = ("us")`, `out = none`), encoded at record wire version 8. |
| `record-ended-finished.bin` | The record above, ended `finished`: nothing presented, sent, out or owed, its task spent. |
| `record-ended-exited.bin` | The same, ended `exited`. |
| `record-ended-fault.bin` | The same, ended with the fault `record.full`. |
| `record-ended-answered.bin` | The same, ended `answered` with the fields `"ok"` and `3`. |
| `record-ended-failed.bin` | The same, ended `failed` with a `timeout` failure, reason `"slow"`, message `"It took too long."`. |
| `record-ended-unstarted.bin` | The same, ended `unstarted`. |

## Other kinds

| file | kind | holds |
| --- | --- | --- |
| `counts-open-window.bin` | 2, counts | Counts for two entries at 5 seconds: the first started twice, its record open and its start said; the second never started. |
| `marks.bin` | 3, marks | Three tasks' marks: yes, no, yes. |
| `known.bin` | 4, what a record knows | What `record-shown-and-sending.bin` knows. |
| `tally.bin` | 6, a tally | A device's tally of tracks: told 2 for `count("offer_shown")` through its item 4, and 0 for `count("offer_closed", within=7d)` through 4, both told at 5 seconds; an `offer_closed` track at 10 seconds said as item 6, and one at 20 seconds waiting to be said with its told send's id; and `offer_shown` folded, one track said as item 5 and one waiting. |

## Values (kind 5), one of each case

| file | tag | holds |
| --- | --- | --- |
| `value-number.bin` | 1 | `-2.5` |
| `value-bool.bin` | 2 | yes |
| `value-text.bin` | 3 | `"héllo"` (6 bytes of UTF-8) |
| `value-none.bin` | 4 | `none` |
| `value-some.bin` | 5 | `some(1)` |
| `value-record.bin` | 6 | a shape of three fields: `"Ada"`, `36`, no |
| `value-list.bin` | 7 | a list of two moments, 2026-01-01T00:00:00Z and one millisecond after |
| `value-duration.bin` | 9 | `-1500` milliseconds |
| `value-moment.bin` | 10 | 2026-01-01T00:00:00Z, `1767225600000` milliseconds |

## Making them again

The vectors change only when the form does, and the form changes only with
`WIRE_VERSION`. When it moves, write them again from the values in
`../vectors.rs` and commit what changes. From the repository's root:

```text
NUXIE_WIRE_WRITE_VECTORS=1 bash tools/nuxie-editor/scripts/bazel.sh test -p nux-wire --test vectors -- --nocapture > vectors.log
grep '^vector ' vectors.log | while read -r _ name hex; do
  printf '%s' "$hex" | xxd -r -p > "tools/nuxie-editor/crates/nux-wire/tests/vectors/$name.bin"
done
```

With the variable set the test prints each vector as a line
`vector <name> <hex>`, and writes the file too when it can. On the build
pool the test runs where it cannot write into this checkout, so the printed
lines are its output, and the loop above turns them into the files. The
test fails on that run while the kept files are old; run it again without
the variable to check them. Without the variable the test only checks.
