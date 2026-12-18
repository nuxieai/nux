# Mistake corpus

Stillwater (`../stillwater`) with one mistake in each case, the kind an author
who knows other languages and not Nux would plausibly make.

Every case lives in its own folder under `cases/<number>-<slug>/` so two PRs
adding different cases never touch the same file:

- `<file>.pr`: the case's changed file (replacing Stillwater's file of the same
  path, or added beside Stillwater's files when Stillwater does not have it,
  including nested paths such as `tests/main.test.pr`). A case whose mistake
  spans two files holds both.
- `case.tsv`: one tab-separated row recording `number`, `slug`, `file` (joined
  by `+` when a case has more than one file, e.g. `main+main.test`), the habit
  the mistake comes from, what the author meant, and what the compiler answers
  today (`refused` with the first refusal's id, start `line:column`, and end
  `line:column`; or `compiles`).
- `answer.txt`: what the compiler says in full, written by the `mistakes`
  example and checked by `primer-folder`'s `stillwater` test.

Every case is checked beside the shared non-`.pr` files listed in `assets.tsv`.

While open PRs still land on the old layout, `cases.tsv` stays in the tree as an
inbox for not-yet-converted rows. `primer-compile`'s `tests/mistakes.rs` and
`examples/mistakes.rs` read both per-case folders and any rows in `cases.tsv`.
The other readers (`nux-cli` `tests/check.rs`, `primer-folder`, `primer-compile`
`tests/remedies.rs`, `primer-writeback`, and `nux-run.mjs`) read folders only and
skip flat files; a case is seen by those tests once it is converted with
`python3 scripts/dev/convert-mistake-corpus.py`.

## Adding a case

Two PRs picking the same number merge without a git conflict and then fail
`each_case_is_stillwater_changed`, so take the next free number after fetching
main.

1. Create `cases/<number>-<slug>/` with the case's `<file>.pr` file(s).
2. Add `cases/<number>-<slug>/case.tsv` with the first five tab-separated
   columns: `number`, `slug`, `file`, `habit`, `meant`.
3. Regenerate the case's recorded answer and `answer.txt`:

```bash
bash tools/nuxie-editor/scripts/bazel.sh run -p primer-compile --example mistakes
```

4. Run the tests:

```bash
bash tools/nuxie-editor/scripts/bazel.sh test -p primer-compile -p nux-cli -p primer-folder -p primer-writeback
```

No shared table, test count, `include_str!` list, or `BUILD.bazel` file needs
to be edited.

## Moving an open PR onto this layout

1. Record your current head (`OLD=$(git rev-parse HEAD)`) and rebase onto `origin/main` (`git rebase origin/main`).
2. At each commit of the rebase that touched these files, run `git checkout --ours` only for `cases.tsv` and generated `BUILD.bazel` files, run `git rm` on deleted `answers.txt`, and in `nux-cli/tests/check.rs` and `primer-compile/tests/mistakes.rs` drop only your added `include_str!` case lines and your case-count edit (main no longer has either) while keeping your other changes to those files.
3. Run `python3 scripts/dev/convert-mistake-corpus.py --from "$OLD"` (or without `--from` if you kept your added rows in `cases.tsv`).
4. Regenerate per-case answers with `bash tools/nuxie-editor/scripts/bazel.sh run -p primer-compile --example mistakes` and run `bash tools/nuxie-editor/scripts/bazel.sh test -p primer-compile -p nux-cli -p primer-folder -p primer-writeback`.
5. Stage the new `cases/<number>-<slug>/` folder(s) (and resolved files) and finish the rebase or commit.
