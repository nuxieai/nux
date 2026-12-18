# primer-plan vectors

Each `.bin` file is one plan in its byte form, at the format version in its
header (bytes 4 and 5, little-endian). The form itself is written in the doc
comment of `../../src/bytes/mod.rs`. An encoder in another language is right
when it makes exactly these bytes for these plans, and a decoder when it
reads them back as these plans' tables.

`../bytes_round_trip.rs` builds every plan below with `primer_plan::Builder` and
checks both ways: the file decodes to the plan's tables, and the tables
encode to the file. Each one also loads, to the same name as the plan built
there.

| file | holds |
| --- | --- |
| `experience-smallest.bin` | The smallest Experience plan: its header and the two strings that name the app and the Experience. Every table is empty and there is no router. |
| `experience-router-and-task.bin` | An Experience plan whose stack is a router slot with three routes: the second a sheet nested under the first, with three detents and a swipe's control and a prop filled from the route's path, and the third nested under the second, its second parameter filling the second's one; an action that opens the third; a flag slot; a task that sets the flag 250 milliseconds after it holds, with a waiting condition that reads the flag; an entry on the event `opened` that pushes the first route; and a fact that answers the call `count("opened")` of `nuxie/person`, its span left out. |
| `experience-rules.bin` | An Experience plan with a form shape of a name, an age and a contact shape, and rules on them: the name required and at least 2 characters, the age at least 18, the contact's email required and of the email form. An action stores whether a form is valid and the problem with its name. |
| `experience-view-arms.bin` | An Experience plan whose component `Card` holds an `if` on its prop `open`, held by its root: the first arm shows `body`, which holds a `text` whose binding reads the prop `label`, and the second shows `empty`. Its `object_arms` rows say that `body` and `empty` sit beneath their arms and the text beneath the first. |
| `experience-created.bin` | An Experience plan with created content: its component `Screen` holds an `if` on its prop `open` whose first arm is on the created route, its seat in `holder` after `sibling`, and whose second shows `empty` from the scene file. The element made at the first arm is a card and a text under it, the text's binding reading the prop `label` and writing two engine properties (`binding_targets`). With each instance a box is made in `frame`, with an element under it. Its constants hold every case of an engine value. |
| `server-program.bin` | A server program: the entry answering `book_call` stores an email and sends `create_contact` into a mutation, whose `then` tells `post_message` and answers with the contact. |

## Making them again

The vectors change only when the form does, and the form changes only with
`PLAN_FORMAT_VERSION`, or when a plan built in `../bytes_round_trip.rs`
changes. Then write them again and commit what changes. From the
repository's root:

```text
NUXIE_PLAN_WRITE_VECTORS=1 bash tools/nuxie-editor/scripts/bazel.sh test -p primer-plan --test bytes_round_trip -- --nocapture > vectors.log
grep '^vector ' vectors.log | while read -r _ name hex; do
  printf '%s' "$hex" | xxd -r -p > "tools/nuxie-editor/crates/primer-plan/tests/vectors/$name.bin"
done
```

With the variable set the test prints each vector as a line
`vector <name> <hex>`, and writes the file too when it can. On the build
pool the test runs where it cannot write into this checkout, so the printed
lines are its output, and the loop above turns them into the files. The
test fails on that run while the kept files are old; run it again without
the variable to check them. Without the variable the test only checks.
