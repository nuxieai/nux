//! Declarations of sends, told and answered, and the mutations answers land
//! in; sources and the reads that ask them: what the loader accepts and how
//! it names what it refuses.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::limits::{MAX_MUTATIONS, MAX_READS};
use primer_plan::{
    ActionId, AnsweredBy, Builder, ExternId, Home, LoadError, Malformed, Mode, MutationId, Needs, Place, Plan, Presentation,
    Problem, Provides, Read, ReadId, RefreshRow, SlotId, StrId, Table, Tables, TypeId,
};

/// One number slot; the told declarations `log(n)`, running client, and
/// `seen(n)`, running server; the actions `ok` (row 0, no params) and
/// `got(x)` (row 1).
struct Base {
    b: Builder,
    n: SlotId,
    log: ExternId,
    seen: ExternId,
    ok: ActionId,
    got: ActionId,
}

fn fresh() -> Base {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let n = b.slot("n", num, |e| {
        e.number(0.0);
    });
    let log = b.declare_told("log", &[("n", num)], Place::Client);
    let seen = b.declare_told("seen", &[("n", num)], Place::Server);
    let ok = b.action("ok", &[], &[], |_| {});
    let got = b.action("got", &[("x", num)], &[n], |e| {
        e.param(0).store(n);
    });
    Base {
        b,
        n,
        log,
        seen,
        ok,
        got,
    }
}

/// A host that performs nothing: a told send needs nothing of it.
fn host() -> Provides {
    Provides::nothing()
}

fn malformed(tables: Tables) -> Malformed {
    match Plan::load(tables, &host()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed plan, got {other:?}"),
    }
}

fn expect(m: &Malformed, table: Table, row: u32, field: &str, at: Option<u32>, problem: Problem) {
    assert_eq!((m.table, m.row, m.field, m.at, m.problem), (table, row, field, at, problem), "{m}");
}

/// Base plus an action `tell` (row 2) that tells `ext` with `n` as its
/// argument: slot, record, send at offsets 0, 1, 2.
fn telling(ext: fn(&Base) -> ExternId) -> Tables {
    let mut base = fresh();
    let (n, ext) = (base.n, ext(&base));
    base.b.action("tell", &[], &[], |e| {
        e.slot(n).send(ext, 1);
    });
    base.b.finish()
}

#[test]
fn a_plan_with_told_sends_loads_and_dumps_them() {
    let tables = telling(|b| b.seen);
    let plan = Plan::load(tables.clone(), &host()).unwrap();
    assert_eq!(plan.tables().externs.len(), 2);
    assert!(plan.writes_send(ExternId(1)));
    assert!(!plan.writes_send(ExternId(0)));
    let dump = tables.dump();
    let lines: Vec<&str> = dump.lines().collect();
    let has = |want: &str| assert!(lines.iter().any(|line| line.contains(want)), "{want} in {dump}");
    has("place=client");
    has("place=server");
    has("send x1");
    assert!(!dump.contains("answer="), "{dump}");
    // A declaration runs on the client or the server; there is no third place.
    assert_eq!(Place::ALL.len(), 2);
}

#[test]
fn a_told_send_needs_nothing_of_the_host_and_an_answered_one_needs_it_performed() {
    // Told sends load with a host that performs nothing.
    assert!(Plan::load(telling(|b| b.log), &Provides::nothing()).is_ok());
    // A declaration with an answer type is performed by the host, where it
    // runs.
    let tables = with_send(answered(Place::Client, Mode::Newest, None));
    let wrong_place = Provides::nothing().performing([("save", Place::Server)]);
    assert_eq!(
        Plan::load(tables.clone(), &wrong_place).unwrap_err(),
        LoadError::Needs(Needs::Extern {
            name: "save".into(),
            place: Place::Client,
        })
    );
    assert!(Plan::load(tables, &Provides::nothing().performing([("save", Place::Client)])).is_ok());
}

#[test]
fn a_told_send_in_a_derive_is_refused() {
    let mut base = fresh();
    let seen = base.seen;
    let boolean = base.b.boolean();
    base.b.derive("d", boolean, |e| {
        e.number(1.0).send(seen, 1).boolean(true);
    });
    expect(&malformed(base.b.finish()), Table::Derives, 0, "body", Some(2), Problem::RequestNotAllowed);
}

#[test]
fn a_told_send_names_a_declaration_with_no_answer_type() {
    // A row past the table.
    let mut base = fresh();
    let n = base.n;
    base.b.action("post", &[], &[], |e| {
        e.slot(n).send(ExternId(3), 1);
    });
    expect(&malformed(base.b.finish()), Table::Actions, 2, "body", Some(2), Problem::OutOfRange);
    // A declaration with an answer type is only sent into a mutation.
    let mut a = answered(Place::Client, Mode::Newest, None);
    let save = a.save;
    a.b.action("go", &[], &[], |e| {
        e.text("Ada").send(save, 1);
    });
    expect(&refused(a.b.finish()), Table::Actions, 2, "body", Some(2), Problem::WrongKind);
}

#[test]
fn a_told_send_of_a_client_declaration_needs_a_client() {
    // The builder marks the telling action to need one, as the compiler does.
    let tables = telling(|b| b.log);
    assert!(tables.actions[2].needs_client());
    assert!(Plan::load(tables.clone(), &host()).is_ok());
    // Marked by hand to run anywhere, it is refused.
    let mut tables = tables;
    tables.actions[2].home = Home::Either;
    let m = malformed(tables);
    assert_eq!((m.table, m.row, m.problem), (Table::Actions, 2, Problem::HomeNeedsClient), "{m}");
    // A server declaration needs none.
    assert!(!telling(|b| b.seen).actions[2].needs_client());
}

#[test]
fn declaration_rows_are_checked() {
    // Parameters that are not a shape.
    let mut tables = fresh().b.finish();
    tables.externs[0].params = tables.slots[0].ty;
    expect(&malformed(tables), Table::Externs, 0, "params", None, Problem::WrongKind);
}

/// `log` (client) and `seen` (server) of [`fresh`], and a told `event`
/// (server), each answered as `by` says.
fn answered_as(by: [fn(&mut Builder) -> AnsweredBy; 3]) -> Tables {
    let mut base = fresh();
    let num = base.b.number();
    let event = base.b.declare_told("event", &[("n", num)], Place::Server);
    for (ext, by) in [base.log, base.seen, event].into_iter().zip(by) {
        let by = by(&mut base.b);
        base.b.answered_by(ext, by);
    }
    base.b.finish()
}

fn by_app(_: &mut Builder) -> AnsweredBy {
    AnsweredBy::App
}

fn by_steps(_: &mut Builder) -> AnsweredBy {
    AnsweredBy::Steps
}

fn by_person(b: &mut Builder) -> AnsweredBy {
    AnsweredBy::Library(b.string("nuxie/person"))
}

/// Each row says who answers it: the app unwritten, as `source=yes` is
/// written only for a source; steps; or a library, by the string of its
/// path. The table reads it back.
#[test]
fn who_answers_a_row_is_dumped_and_read() {
    let tables = answered_as([by_app, by_steps, by_person]);
    let plan = Plan::load(tables.clone(), &host()).unwrap();
    let t = plan.tables();
    let path = t.strings.iter().position(|s| s == "nuxie/person").unwrap();
    assert_eq!(t.answered_by(ExternId(0)), Some(AnsweredBy::App));
    assert_eq!(t.answered_by(ExternId(1)), Some(AnsweredBy::Steps));
    assert!(matches!(t.answered_by(ExternId(2)), Some(AnsweredBy::Library(s)) if s.0 as usize == path));
    assert_eq!(t.answered_by(ExternId(3)), None);
    let dump = tables.dump();
    let lines: Vec<&str> = dump.lines().filter(|line| line.starts_with("extern ")).collect();
    assert_eq!(lines.len(), 3, "{dump}");
    assert!(!lines[0].contains("by="), "{dump}");
    assert!(lines[1].ends_with(" place=server by=steps"), "{dump}");
    assert!(lines[2].ends_with(&format!(" place=server by=library s{path}")), "{dump}");
    // A plan the app answers dumps no `by`.
    assert!(!fresh().b.finish().dump().contains("by="));
}

/// Steps run on Nuxie's server: a `client` row answered by steps is
/// refused, and a `server` one loads in an Experience plan, where no entry
/// answers it.
#[test]
fn steps_answer_only_a_server_row() {
    expect(&malformed(answered_as([by_steps, by_app, by_app])), Table::Externs, 0, "by", None, Problem::StepsNotOnServer);
    assert!(Plan::load(answered_as([by_app, by_steps, by_steps]), &host()).is_ok());
}

/// A library is named by a string of the plan that is not empty.
#[test]
fn a_library_is_named_by_a_path_in_range_and_not_empty() {
    let far: fn(&mut Builder) -> AnsweredBy = |_| AnsweredBy::Library(StrId(9999));
    expect(&malformed(answered_as([by_app, by_app, far])), Table::Externs, 2, "by", None, Problem::OutOfRange);
    let empty: fn(&mut Builder) -> AnsweredBy = |b| AnsweredBy::Library(b.string(""));
    expect(&malformed(answered_as([empty, by_app, by_app])), Table::Externs, 0, "by", None, Problem::EmptyPath);
    // A `client` row may be a library's, as a purchase is.
    let store: fn(&mut Builder) -> AnsweredBy = |b| AnsweredBy::Library(b.string("nux/store"));
    assert!(Plan::load(answered_as([store, by_person, by_app]), &host()).is_ok());
}

/// A backend function target runs only on the server and carries a valid
/// `(tool_handle, function_name)` pair; it round-trips through bytes and dump
/// and exposes structured `FunctionTarget` metadata on `Tables` and `Plan`.
#[test]
fn function_targets_validate_dump_and_round_trip() {
    use primer_plan::FunctionTarget;

    assert_eq!(
        FunctionTarget::parse_capability("functions.support.send_message"),
        Some(FunctionTarget {
            tool_handle: "support".to_owned(),
            function_name: "send_message".to_owned(),
        })
    );
    assert_eq!(
        FunctionTarget::parse_capability("functions.ai-queue.retry_job"),
        Some(FunctionTarget {
            tool_handle: "ai-queue".to_owned(),
            function_name: "retry_job".to_owned(),
        })
    );
    for invalid in [
        "functions.self.list_queue",
        "functions.support",
        "functions.support.send_message.extra",
        "functions.Support.send_message",
        "functions.support.send-message",
        "functions.1tool.send_message",
        "functions.tool-.send_message",
        "records.public.campaigns",
    ] {
        assert_eq!(FunctionTarget::parse_capability(invalid), None, "{invalid}");
    }

    let valid_fn: fn(&mut Builder) -> AnsweredBy = |b| AnsweredBy::Function {
        tool: b.string("support"),
        function: b.string("send_message"),
    };
    let tables = answered_as([by_app, valid_fn, by_app]);
    let bytes = primer_plan::encode_plan(&tables).unwrap();
    let decoded = primer_plan::decode_plan(&bytes).unwrap();
    assert_eq!(decoded, tables);

    let plan = Plan::load(decoded, &host()).unwrap();
    let expected = FunctionTarget {
        tool_handle: "support".to_owned(),
        function_name: "send_message".to_owned(),
    };
    assert_eq!(plan.function_target(ExternId(0)), None);
    assert_eq!(plan.function_target(ExternId(1)), Some(expected.clone()));
    assert_eq!(plan.function_targets(), vec![("seen", expected.clone())]);
    assert_eq!(expected.capability_id(), "functions.support.send_message");

    let dump = tables.dump();
    assert!(dump.contains(" place=server by=function s"), "{dump}");

    // Client row answered by Function is refused.
    expect(
        &malformed(answered_as([valid_fn, by_app, by_app])),
        Table::Externs,
        0,
        "by",
        None,
        Problem::FunctionNotOnServer,
    );
    // Out-of-range StrId on tool or function is refused.
    let bad_tool_id: fn(&mut Builder) -> AnsweredBy = |b| AnsweredBy::Function {
        tool: StrId(9999),
        function: b.string("send_message"),
    };
    expect(
        &malformed(answered_as([by_app, bad_tool_id, by_app])),
        Table::Externs,
        1,
        "by",
        None,
        Problem::OutOfRange,
    );
    let bad_fn_id: fn(&mut Builder) -> AnsweredBy = |b| AnsweredBy::Function {
        tool: b.string("support"),
        function: StrId(9999),
    };
    expect(
        &malformed(answered_as([by_app, bad_fn_id, by_app])),
        Table::Externs,
        1,
        "by",
        None,
        Problem::OutOfRange,
    );
    // Invalid tool handle ("self", uppercase) or invalid function name (hyphen) is refused.
    let self_tool: fn(&mut Builder) -> AnsweredBy = |b| AnsweredBy::Function {
        tool: b.string("self"),
        function: b.string("send_message"),
    };
    expect(
        &malformed(answered_as([by_app, self_tool, by_app])),
        Table::Externs,
        1,
        "by",
        None,
        Problem::InvalidFunctionTarget,
    );
    let bad_fn_name: fn(&mut Builder) -> AnsweredBy = |b| AnsweredBy::Function {
        tool: b.string("support"),
        function: b.string("send-message"),
    };
    expect(
        &malformed(answered_as([by_app, bad_fn_name, by_app])),
        Table::Externs,
        1,
        "by",
        None,
        Problem::InvalidFunctionTarget,
    );
}

#[test]
fn a_routes_close_action_takes_nothing() {
    let route_with = |close: fn(&Base) -> ActionId| {
        let mut base = fresh();
        let close = close(&base);
        let main = base.b.component("Main");
        let route = base.b.route("main", main, Presentation::Push);
        base.b.on_close(route, close);
        base.b.finish()
    };
    assert!(Plan::load(route_with(|b| b.ok), &host()).is_ok());
    expect(&malformed(route_with(|b| b.got)), Table::Routes, 0, "close", None, Problem::WrongCount);
    expect(&malformed(route_with(|_| ActionId(30))), Table::Routes, 0, "close", None, Problem::OutOfRange);
}

/// A plan with a `User` shape, the extern `save(name) -> User` running
/// `place`, a mutation `saved` of `User` in `mode` running `then` (the
/// action `done`, row 0, which takes nothing, or `took(x)`, row 1), the
/// `Failure` shape, and an action `go` (row 2) that sends a text into it.
struct Answered {
    b: Builder,
    user: TypeId,
    failure: TypeId,
    save: ExternId,
    saved: MutationId,
    done: ActionId,
    took: ActionId,
}

fn answered(place: Place, mode: Mode, then: Option<fn(&Answered) -> ActionId>) -> Answered {
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let num = b.number();
    let user = b.shape(&[("name", text)]);
    let failure = b.failure_type();
    let save = b.declare_answered("save", &[("name", text)], place, user);
    let done = b.action("done", &[], &[], |_| {});
    let took = b.action("took", &[("x", num)], &[], |_| {});
    let mut a = Answered {
        b,
        user,
        failure,
        save,
        saved: MutationId(0),
        done,
        took,
    };
    let then = then.map(|then| then(&a));
    a.saved = a.b.mutation("saved", user, mode, then);
    a
}

fn with_send(mut a: Answered) -> Tables {
    let (save, saved) = (a.save, a.saved);
    a.b.action("go", &[], &[], |e| {
        e.text("Ada").send_into(save, saved, 1);
    });
    a.b.finish()
}

fn answering_host() -> Provides {
    Provides::nothing().performing([("save", Place::Client), ("save", Place::Server)])
}

fn refused(tables: Tables) -> Malformed {
    match Plan::load(tables, &answering_host()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed plan, got {other:?}"),
    }
}

#[test]
fn a_send_into_a_mutation_loads_reads_and_dumps() {
    let mut a = answered(Place::Server, Mode::Queue, Some(|a| a.done));
    let (save, saved, failure) = (a.save, a.saved, a.failure);
    let boolean = a.b.boolean();
    let user = a.user;
    let maybe_user = a.b.optional(user);
    let maybe_failure = a.b.optional(failure);
    a.b.derive("busy", boolean, |e| {
        e.mutation_pending(saved);
    });
    a.b.derive("broke", boolean, |e| {
        e.mutation_failed(saved);
    });
    a.b.derive("who", maybe_user, |e| {
        e.mutation_value(saved);
    });
    a.b.derive("why", maybe_failure, |e| {
        e.mutation_failure(saved, failure);
    });
    a.b.action("forget", &[], &[], |e| {
        e.clear_mutation(saved);
    });
    let tables = with_send(a);
    let plan = Plan::load(tables.clone(), &answering_host()).unwrap();
    assert!(plan.sends_into(save, saved));
    assert!(!plan.sends_into(save, MutationId(1)));
    assert_eq!(plan.derive_reads(primer_plan::DeriveId(0)), &[Read::Mutation(saved)]);
    let dump = tables.dump();
    let has = |want: &str| assert!(dump.contains(want), "{want} in {dump}");
    has(&format!("place=server answer=t{}", user.0));
    has("mutation 0 name=s");
    has("mode=queue then=a0");
    has("send_into x0 m0");
    has("clear_mutation m0");
    has("mutation_pending m0");
    has("mutation_failed m0");
    has(&format!("mutation_failure m0 t{}", failure.0));
    has("mutation m0");
}

#[test]
fn a_plan_with_no_answer_types_dumps_no_answer_column() {
    let dump = fresh().b.finish().dump();
    assert!(!dump.contains("answer="), "{dump}");
    assert!(!dump.contains("mutation "), "{dump}");
}

#[test]
fn a_send_through_an_extern_whose_answer_is_not_the_mutations_type_is_refused() {
    // An answer of another shape.
    let mut a = answered(Place::Client, Mode::Newest, None);
    let text = a.b.text();
    let other = a.b.shape(&[("name", text)]);
    a.b.mutation("other", other, Mode::Newest, None);
    let save = a.save;
    a.b.action("go", &[], &[], |e| {
        e.text("Ada").send_into(save, MutationId(1), 1);
    });
    expect(&refused(a.b.finish()), Table::Actions, 2, "body", Some(2), Problem::AnswerMismatch);
    // An extern with no answer type.
    let mut a = answered(Place::Client, Mode::Newest, None);
    let saved = a.saved;
    let text = a.b.text();
    let plain = a.b.declare_told("plain", &[("name", text)], Place::Client);
    a.b.action("go", &[], &[], |e| {
        e.text("Ada").send_into(plain, saved, 1);
    });
    expect(&refused(a.b.finish()), Table::Actions, 2, "body", Some(2), Problem::AnswerMismatch);
    // A mutation past the table.
    let mut a = answered(Place::Client, Mode::Newest, None);
    let save = a.save;
    a.b.action("go", &[], &[], |e| {
        e.text("Ada").send_into(save, MutationId(4), 1);
    });
    expect(&refused(a.b.finish()), Table::Actions, 2, "body", Some(2), Problem::OutOfRange);
}

#[test]
fn an_answer_type_is_a_shape() {
    let mut tables = with_send(answered(Place::Client, Mode::Newest, None));
    tables.externs[0].answer = Some(TypeId(0));
    expect(&refused(tables), Table::Externs, 0, "answer", None, Problem::WrongKind);
}

#[test]
fn a_mutations_then_takes_nothing_and_a_parallel_one_has_none() {
    assert!(Plan::load(with_send(answered(Place::Client, Mode::Newest, Some(|a| a.done))), &answering_host()).is_ok());
    let m = refused(with_send(answered(Place::Client, Mode::Queue, Some(|a| a.took))));
    expect(&m, Table::Mutations, 0, "then", None, Problem::WrongCount);
    let m = refused(with_send(answered(Place::Client, Mode::Parallel, Some(|a| a.done))));
    expect(&m, Table::Mutations, 0, "then", None, Problem::ParallelThen);
    assert!(Plan::load(with_send(answered(Place::Client, Mode::Parallel, None)), &answering_host()).is_ok());
    // Rows naming what is not there, or a type that is not a shape.
    let mut tables = with_send(answered(Place::Client, Mode::Newest, None));
    tables.mutations[0].then = Some(ActionId(40));
    expect(&refused(tables), Table::Mutations, 0, "then", None, Problem::OutOfRange);
    let mut tables = with_send(answered(Place::Client, Mode::Newest, None));
    tables.mutations[0].ty = TypeId(0);
    expect(&refused(tables), Table::Mutations, 0, "type", None, Problem::WrongKind);

    // `then_takes_value` and `else_action` / `else_takes_failure` validation:
    // 1. Flag set without handler -> WrongKind.
    let mut tables = with_send(answered(Place::Client, Mode::Newest, None));
    tables.mutations[0].then_takes_value = true;
    expect(&refused(tables), Table::Mutations, 0, "then_takes_value", None, Problem::WrongKind);

    let mut tables = with_send(answered(Place::Client, Mode::Newest, None));
    tables.mutations[0].else_takes_failure = true;
    expect(&refused(tables), Table::Mutations, 0, "else_takes_failure", None, Problem::WrongKind);

    // 2. `else_action` on `parallel` mutation -> ParallelThen.
    let a = answered(Place::Client, Mode::Parallel, None);
    let done = a.done;
    let mut tables = with_send(a);
    tables.mutations[0].else_action = Some(done);
    expect(&refused(tables), Table::Mutations, 0, "else", None, Problem::ParallelThen);

    // 3. `then_takes_value` with 0-param action -> WrongCount; with wrong param type -> WrongKind.
    let a = answered(Place::Client, Mode::Newest, Some(|a| a.done));
    let mut tables = with_send(a);
    tables.mutations[0].then_takes_value = true;
    expect(&refused(tables), Table::Mutations, 0, "then", None, Problem::WrongCount);

    let a = answered(Place::Client, Mode::Newest, Some(|a| a.took));
    let mut tables = with_send(a);
    tables.mutations[0].then_takes_value = true;
    expect(&refused(tables), Table::Mutations, 0, "then", None, Problem::WrongKind);

    // 4. `then_takes_value` with exact mutation shape param succeeds!
    let mut a = answered(Place::Client, Mode::Newest, None);
    let user = a.user;
    let take_user = a.b.action("take_user", &[("u", user)], &[], |_| {});
    let mut tables = with_send(a);
    tables.mutations[0].then = Some(take_user);
    tables.mutations[0].then_takes_value = true;
    assert!(Plan::load(tables, &answering_host()).is_ok());

    // 5. `else_action` with out-of-range id, wrong arity, wrong type, and valid Failure param.
    let mut tables = with_send(answered(Place::Client, Mode::Newest, None));
    tables.mutations[0].else_action = Some(ActionId(40));
    expect(&refused(tables), Table::Mutations, 0, "else", None, Problem::OutOfRange);

    let a = answered(Place::Client, Mode::Newest, None);
    let took = a.took;
    let mut tables = with_send(a);
    tables.mutations[0].else_action = Some(took);
    expect(&refused(tables), Table::Mutations, 0, "else", None, Problem::WrongCount);

    let a = answered(Place::Client, Mode::Newest, None);
    let took = a.took;
    let mut tables = with_send(a);
    tables.mutations[0].else_action = Some(took);
    tables.mutations[0].else_takes_failure = true;
    expect(&refused(tables), Table::Mutations, 0, "else", None, Problem::WrongKind);

    let mut a = answered(Place::Client, Mode::Newest, None);
    let done = a.done;
    let failure_ty = a.b.failure_type();
    let take_fail = a.b.action("take_fail", &[("err", failure_ty)], &[], |_| {});
    let mut tables = with_send(a);
    tables.mutations[0].else_action = Some(done);
    assert!(Plan::load(tables.clone(), &answering_host()).is_ok());
    tables.mutations[0].else_action = Some(take_fail);
    tables.mutations[0].else_takes_failure = true;
    assert!(Plan::load(tables, &answering_host()).is_ok());
}

#[test]
fn a_plan_with_too_many_mutations_is_refused() {
    let mut a = answered(Place::Client, Mode::Newest, None);
    let user = a.user;
    for i in 0..MAX_MUTATIONS {
        a.b.mutation(&format!("m{i}"), user, Mode::Newest, None);
    }
    expect(&refused(a.b.finish()), Table::Mutations, MAX_MUTATIONS, "size", None, Problem::TooLarge);
}

#[test]
fn failure_reads_name_the_failure_shape() {
    let mut a = answered(Place::Client, Mode::Newest, None);
    let (saved, user) = (a.saved, a.user);
    let maybe = a.b.optional(user);
    a.b.derive("why", maybe, |e| {
        e.mutation_failure(saved, user);
    });
    expect(&refused(with_send(a)), Table::Derives, 0, "body", Some(0), Problem::WrongKind);
}

#[test]
fn mutation_reads_are_state_and_not_allowed_in_a_starting_value() {
    let mut a = answered(Place::Client, Mode::Newest, None);
    let saved = a.saved;
    let boolean = a.b.boolean();
    a.b.slot("busy", boolean, |e| {
        e.mutation_pending(saved);
    });
    expect(&refused(with_send(a)), Table::Slots, 0, "start", Some(0), Problem::ReadNotAllowed);
}

#[test]
fn a_send_into_a_mutation_is_a_request() {
    let mut a = answered(Place::Client, Mode::Newest, None);
    let (save, saved) = (a.save, a.saved);
    let boolean = a.b.boolean();
    a.b.derive("d", boolean, |e| {
        e.text("Ada").send_into(save, saved, 1).boolean(true);
    });
    expect(&refused(a.b.finish()), Table::Derives, 0, "body", Some(2), Problem::RequestNotAllowed);
    let mut a = answered(Place::Client, Mode::Newest, None);
    let saved = a.saved;
    let boolean = a.b.boolean();
    a.b.derive("d", boolean, |e| {
        e.clear_mutation(saved).boolean(true);
    });
    expect(&refused(a.b.finish()), Table::Derives, 0, "body", Some(0), Problem::RequestNotAllowed);
}

#[test]
fn a_send_whose_then_needs_a_client_needs_one() {
    // `then` presents, so it needs a client; the builder marks the sending
    // action to need one too.
    let mut a = answered(Place::Server, Mode::Newest, None);
    let main = a.b.component("Main");
    let route = a.b.route("main", main, Presentation::Push);
    let show = a.b.action("show", &[], &[], |e| {
        e.go(route, false);
    });
    a.b.home(show, Home::Client);
    let user = a.user;
    let shown = a.b.mutation("shown", user, Mode::Newest, Some(show));
    let save = a.save;
    let go = a.b.action("go", &[], &[], |e| {
        e.text("Ada").send_into(save, shown, 1);
    });
    let tables = a.b.finish();
    assert!(tables.actions[go.0 as usize].needs_client());
    assert!(Plan::load(tables.clone(), &answering_host()).is_ok());
    // Marked by hand to run anywhere, it is refused.
    let mut tables = tables;
    tables.actions[go.0 as usize].home = Home::Either;
    let m = refused(tables);
    assert_eq!((m.table, m.row, m.problem), (Table::Actions, go.0, Problem::AnswerNeedsClient), "{m}");
}

/// A text slot `name`; the source `check(name)`, answering `Free`
/// (`free: boolean`), running on the server; the read `taken` of it with
/// `name` as its argument (row 0); the answered send `save`, into the
/// mutation `saved` of `Free`; and the action `retry` (row 0) that asks
/// `taken` again.
struct Asked {
    b: Builder,
    name: SlotId,
    free: TypeId,
    failure: TypeId,
    check: ExternId,
    taken: ReadId,
    saved: MutationId,
}

fn asked() -> Asked {
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let boolean = b.boolean();
    let free = b.shape(&[("free", boolean)]);
    let failure = b.failure_type();
    let name = b.slot("name", text, |e| {
        e.text("ada");
    });
    let check = b.declare_source("check", &[("name", text)], Place::Server, free);
    let taken = b.read("taken", check, 1, |e| {
        e.slot(name);
    });
    let save = b.declare_answered("save", &[("name", text)], Place::Server, free);
    let saved = b.mutation("saved", free, Mode::Newest, None);
    b.action("retry", &[], &[], |e| {
        e.refresh(taken);
    });
    b.action("send", &[], &[], |e| {
        e.text("ada").send_into(save, saved, 1);
    });
    Asked {
        b,
        name,
        free,
        failure,
        check,
        taken,
        saved,
    }
}

fn asking_host() -> Provides {
    Provides::nothing().performing([("check", Place::Server), ("save", Place::Server)])
}

fn refused_asking(tables: Tables) -> Malformed {
    match Plan::load(tables, &asking_host()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed plan, got {other:?}"),
    }
}

#[test]
fn a_read_of_a_source_loads_reads_and_dumps() {
    let mut a = asked();
    let (taken, failure, free, name, saved) = (a.taken, a.failure, a.free, a.name, a.saved);
    let boolean = a.b.boolean();
    let maybe_free = a.b.optional(free);
    let maybe_failure = a.b.optional(failure);
    a.b.read_when(taken, |e| {
        e.slot(name).text("").not_equal();
    });
    a.b.refreshes(saved, &[taken, taken]);
    a.b.derive("busy", boolean, |e| {
        e.read_pending(taken);
    });
    a.b.derive("broke", boolean, |e| {
        e.read_failed(taken);
    });
    a.b.derive("value", maybe_free, |e| {
        e.read_value(taken);
    });
    a.b.derive("why", maybe_failure, |e| {
        e.read_failure(taken, failure);
    });
    a.b.derive("now_known", boolean, |e| {
        e.read_current(taken);
    });
    let tables = a.b.finish();
    assert_eq!(tables.refreshes, vec![RefreshRow { mutation: saved, read: taken }]);
    let plan = Plan::load(tables.clone(), &asking_host()).unwrap();
    assert_eq!(plan.derive_reads(primer_plan::DeriveId(0)), &[Read::Asked(taken)]);
    assert_eq!(plan.tables().read_source(taken).map(|row| row.source), Some(true));
    let dump = tables.dump();
    let has = |want: &str| assert!(dump.contains(want), "{want} in {dump}");
    has(&format!("place=server answer=t{} source=yes", free.0));
    has("refreshes=0+1");
    has("refresh 0 mutation=m0 read=q0");
    has("read 0 name=s");
    has("source=x0 arguments=");
    has("refresh q0");
    has("read_pending q0");
    has("read_failed q0");
    has(&format!("read_failure q0 t{}", failure.0));
    has("read_current q0");
    has("read q0");
    // A source is looked up in what the host performs, as an answered send
    // is.
    assert_eq!(
        Plan::load(tables, &Provides::nothing().performing([("save", Place::Server)])).unwrap_err(),
        LoadError::Needs(Needs::Extern {
            name: "check".into(),
            place: Place::Server,
        })
    );
}

#[test]
fn a_plan_with_no_reads_dumps_no_read_columns() {
    let dump = with_send(answered(Place::Client, Mode::Newest, None)).dump();
    for absent in ["source=", "refreshes=", "read "] {
        assert!(!dump.contains(absent), "{absent} in {dump}");
    }
}

#[test]
fn a_read_asks_a_source_and_a_source_is_never_sent() {
    // A read of a declaration that is not a source: `save`, an answered
    // send.
    let mut tables = asked().b.finish();
    tables.reads[0].source = ExternId(1);
    expect(&refused_asking(tables), Table::Reads, 0, "source", None, Problem::WrongKind);
    // A read of a row past the table.
    let mut tables = asked().b.finish();
    tables.reads[0].source = ExternId(40);
    expect(&refused_asking(tables), Table::Reads, 0, "source", None, Problem::OutOfRange);
    // A source with no answer type, read by a read that states none.
    let mut tables = asked().b.finish();
    tables.externs[0].answer = None;
    expect(&refused_asking(tables), Table::Reads, 0, "answer", None, Problem::ReadAnswer);
    // A send into a mutation through a source.
    let mut a = asked();
    let (check, saved) = (a.check, a.saved);
    a.b.action("wrong", &[], &[], |e| {
        e.text("ada").send_into(check, saved, 1);
    });
    expect(&refused_asking(a.b.finish()), Table::Actions, 2, "body", Some(2), Problem::SourceSent);
    // A told send through a source.
    let mut a = asked();
    let check = a.check;
    a.b.action("wrong", &[], &[], |e| {
        e.text("ada").send(check, 1);
    });
    expect(&refused_asking(a.b.finish()), Table::Actions, 2, "body", Some(2), Problem::SourceSent);
}

#[test]
fn a_reads_bodies_read_state_and_never_change_it() {
    // Its arguments read no parameter.
    let mut tables = asked().b.finish();
    let start = u32::try_from(tables.code.len()).unwrap();
    tables.code.extend([primer_plan::Instr::Param(0), primer_plan::Instr::Record(1), primer_plan::Instr::Return]);
    tables.reads[0].arguments = primer_plan::Code { start, len: 3, locals: 0 };
    expect(&refused_asking(tables), Table::Reads, 0, "arguments", Some(0), Problem::ReadNotAllowed);
    // Its `when` makes no request.
    let mut a = asked();
    let taken = a.taken;
    a.b.read_when(taken, |e| {
        e.refresh(taken).boolean(true);
    });
    expect(&refused_asking(a.b.finish()), Table::Reads, 0, "when", Some(0), Problem::RequestNotAllowed);
    // A read past the table.
    let mut a = asked();
    a.b.action("wrong", &[], &[], |e| {
        e.refresh(ReadId(9));
    });
    expect(&refused_asking(a.b.finish()), Table::Actions, 2, "body", Some(0), Problem::OutOfRange);
    // A read's state is state: no starting value reads it.
    let mut a = asked();
    let boolean = a.b.boolean();
    a.b.slot("busy", boolean, |e| {
        e.read_pending(taken);
    });
    expect(&refused_asking(a.b.finish()), Table::Slots, 1, "start", Some(0), Problem::ReadNotAllowed);
    // A refresh is a request.
    let mut a = asked();
    let boolean = a.b.boolean();
    a.b.derive("d", boolean, |e| {
        e.refresh(taken).boolean(true);
    });
    expect(&refused_asking(a.b.finish()), Table::Derives, 0, "body", Some(0), Problem::RequestNotAllowed);
}

/// A read is worked out at its position in each pass over the derives: its
/// bodies read only the derives before its position and the reads before
/// it, a derive only the reads at or before its row, and the rows'
/// positions never fall.
#[test]
fn a_read_is_worked_out_in_order_with_the_derives() {
    // `taken` (row 0) comes before every derive; `pending` reads it; the
    // read `second` comes after `pending` and reads both.
    let ordered = || {
        let mut a = asked();
        let (check, taken) = (a.check, a.taken);
        let boolean = a.b.boolean();
        let busy = a.b.derive("busy", boolean, |e| {
            e.read_pending(taken);
        });
        let second = a.b.read("second", check, 1, |e| {
            e.text("bea");
        });
        a.b.read_when(second, |e| {
            e.and(
                |e| {
                    e.derive(busy).not();
                },
                |e| {
                    e.read_current(taken);
                },
            );
        });
        (a, busy, second)
    };
    let (a, ..) = ordered();
    let tables = a.b.finish();
    assert_eq!((tables.reads[0].position, tables.reads[1].position), (0, 1));
    let plan = Plan::load(tables.clone(), &asking_host()).unwrap();
    assert!(plan.ask_reads(ReadId(1)).contains(&Read::Asked(ReadId(0))));
    assert!(tables.dump().contains("position=1"));
    // A derive reading a read worked out after it.
    let mut wrong = tables.clone();
    wrong.reads[0].position = 1;
    wrong.reads[1].position = 1;
    expect(&refused_asking(wrong), Table::Derives, 0, "body", Some(0), Problem::ReadsLaterRead);
    // A read's `when` reading a derive at or after its position.
    let mut wrong = tables.clone();
    wrong.reads[1].position = 0;
    expect(&refused_asking(wrong), Table::Reads, 1, "when", Some(0), Problem::ReadsLaterDerive);
    // A read's `when` reading itself.
    let (mut a, _, second) = ordered();
    a.b.read_when(second, |e| {
        e.read_pending(second).not();
    });
    expect(&refused_asking(a.b.finish()), Table::Reads, 1, "when", Some(0), Problem::ReadsLaterRead);
    // Positions that fall, or point past the derives.
    let mut wrong = tables.clone();
    wrong.reads[0].position = 1;
    wrong.reads[1].position = 0;
    expect(&refused_asking(wrong), Table::Reads, 1, "position", None, Problem::OutOfOrder);
    let mut wrong = tables;
    wrong.reads[1].position = 2;
    expect(&refused_asking(wrong), Table::Reads, 1, "position", None, Problem::OutOfRange);
}

#[test]
fn a_mutations_refreshes_are_its_own_and_in_order() {
    let mut a = asked();
    let (check, saved, name) = (a.check, a.saved, a.name);
    let second = a.b.read("second", check, 1, |e| {
        e.slot(name);
    });
    let taken = a.taken;
    a.b.refreshes(saved, &[second, taken]);
    let tables = a.b.finish();
    assert!(Plan::load(tables.clone(), &asking_host()).is_ok());
    // Out of order.
    let mut wrong = tables.clone();
    wrong.refreshes.swap(0, 1);
    for row in &mut wrong.refreshes {
        row.mutation = saved;
    }
    expect(&refused_asking(wrong), Table::Mutations, 0, "refreshes", None, Problem::OutOfOrder);
    // A read past the table.
    let mut wrong = tables.clone();
    wrong.refreshes[1].read = ReadId(9);
    expect(&refused_asking(wrong), Table::Refreshes, 1, "read", None, Problem::OutOfRange);
    // Another mutation's row.
    let mut wrong = tables.clone();
    wrong.refreshes[0].mutation = MutationId(3);
    expect(&refused_asking(wrong), Table::Mutations, 0, "refreshes", None, Problem::NotOwned);
    // A row no mutation holds.
    let mut wrong = tables;
    wrong.refreshes.push(RefreshRow { mutation: saved, read: taken });
    expect(&refused_asking(wrong), Table::Refreshes, 2, "mutation", None, Problem::NotOwned);
}

/// `refreshes` replaces what a mutation refreshes: a second call, or an
/// empty list, leaves no row behind, and another mutation's rows stay its
/// own, so the plan still loads.
#[test]
fn replacing_a_mutations_refreshes_leaves_a_plan_that_loads() {
    let mut a = asked();
    let (check, saved, name, free, taken) = (a.check, a.saved, a.name, a.free, a.taken);
    let second = a.b.read("second", check, 1, |e| {
        e.slot(name);
    });
    let other = a.b.mutation("other", free, Mode::Newest, None);
    a.b.refreshes(saved, &[taken, second]);
    a.b.refreshes(other, &[second]);
    a.b.refreshes(saved, &[taken]);
    let tables = a.b.finish();
    assert_eq!(tables.refreshes_of(saved).map(<[RefreshRow]>::to_vec), Some(vec![RefreshRow { mutation: saved, read: taken }]));
    assert_eq!(tables.refreshes_of(other).map(<[RefreshRow]>::to_vec), Some(vec![RefreshRow { mutation: other, read: second }]));
    assert!(Plan::load(tables, &asking_host()).is_ok());
    // Replaced with nothing.
    let mut a = asked();
    let (saved, taken) = (a.saved, a.taken);
    a.b.refreshes(saved, &[taken]);
    a.b.refreshes(saved, &[]);
    let tables = a.b.finish();
    assert!(tables.refreshes.is_empty());
    assert!(Plan::load(tables, &asking_host()).is_ok());
}

#[test]
fn a_plan_with_too_many_reads_is_refused() {
    let mut a = asked();
    let (check, name) = (a.check, a.name);
    for i in 1..MAX_READS {
        a.b.read(&format!("r{i}"), check, 1, |e| {
            e.slot(name);
        });
    }
    assert!(Plan::load(a.b.finish(), &asking_host()).is_ok());
    let mut a = asked();
    for i in 0..MAX_READS {
        a.b.read(&format!("r{i}"), check, 1, |e| {
            e.slot(name);
        });
    }
    expect(&refused_asking(a.b.finish()), Table::Reads, MAX_READS, "size", None, Problem::TooLarge);
}

/// A read of a source that declares no answer type states its own, any
/// type: it loads, `Tables::read_answer` gives it, and the dump prints it.
/// A read whose source declares one and that states one too, or whose
/// source declares none and that states none, is refused.
#[test]
fn a_read_has_its_answer_type_from_its_source_or_itself_and_never_both() {
    let stated = || {
        let mut b = Builder::new("app", "exp", 1);
        let text = b.text();
        let headline = b.enumeration(&["calm", "sleep"]);
        let source = b.declare_untyped_source("assigned", &[("name", text)], Place::Server);
        let read = b.read("headline", source, 1, |e| {
            e.text("headline");
        });
        (b, read, headline)
    };
    let host = || Provides::nothing().performing([("assigned", Place::Server)]);
    let (mut b, read, headline) = stated();
    b.read_answer(read, headline);
    let plan = Plan::load(b.finish(), &host()).unwrap();
    assert_eq!(plan.tables().read_answer(read), Some(headline));
    let read_line = |plan: &Plan| plan.dump().lines().find(|line| line.starts_with("read 0 ")).map(str::to_owned).expect("the read's line");
    assert!(read_line(&plan).ends_with(&format!(" answer=t{}", headline.0)), "{}", plan.dump());
    // A source that declares its type: the read's is the source's, and the
    // dump prints none of its own.
    let a = asked();
    let plan = Plan::load(a.b.finish(), &asking_host()).unwrap();
    assert_eq!(plan.tables().read_answer(a.taken), Some(a.free));
    assert!(!read_line(&plan).contains(" answer="), "{}", plan.dump());

    let (b, _, _) = stated();
    let m = match Plan::load(b.finish(), &host()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed plan, got {other:?}"),
    };
    expect(&m, Table::Reads, 0, "answer", None, Problem::ReadAnswer);
    let mut a = asked();
    let free = a.free;
    a.b.read_answer(a.taken, free);
    expect(&refused_asking(a.b.finish()), Table::Reads, 0, "answer", None, Problem::ReadAnswer);
}

/// One declaration whose call states the shape of a parameter has a row
/// for each shape it is handed, all of one name: two told rows of `log`,
/// one taking a `plan` and one a `reason`, and two answered rows of `save`,
/// load together, and a host that performs `save` where it runs performs
/// both rows.
#[test]
fn two_rows_of_one_name_load_and_need_the_name_performed_once() {
    let mut a = answered(Place::Client, Mode::Newest, None);
    let text = a.b.text();
    let bought = a.b.shape(&[("plan", text)]);
    let closed = a.b.shape(&[("reason", text)]);
    let first = a.b.declare_told("log", &[("name", text), ("props", bought)], Place::Server);
    let second = a.b.declare_told("log", &[("name", text), ("props", closed)], Place::Server);
    let key = a.b.shape(&[("id", text)]);
    let again = a.b.declare_answered("save", &[("name", text), ("key", key)], Place::Client, a.user);
    let tables = with_send(a);
    let row = |id: ExternId| &tables.externs[usize::try_from(id.0).unwrap()];
    assert_eq!((row(first).name, row(again).name), (row(second).name, tables.externs[0].name));
    assert_ne!(row(first).params, row(second).params);
    assert!(Plan::load(tables.clone(), &Provides::nothing().performing([("save", Place::Client)])).is_ok());
    assert_eq!(
        Plan::load(tables, &Provides::nothing()).unwrap_err(),
        LoadError::Needs(Needs::Extern {
            name: "save".into(),
            place: Place::Client,
        })
    );
}

#[test]
fn read_retry_validates_bounds_dumps_and_computes_deterministic_backoff() {
    use primer_plan::ReadRetry;

    let policy = ReadRetry {
        max_attempts: 3,
        base_ms: 500,
        max_ms: 5_000,
    };
    assert!(policy.is_valid());
    assert_eq!(policy.delay_ms(1), 500);
    assert_eq!(policy.delay_ms(2), 1_000);
    assert_eq!(policy.delay_ms(3), 2_000);

    let capped = ReadRetry {
        max_attempts: 10,
        base_ms: 60_000,
        max_ms: 300_000,
    };
    assert!(capped.is_valid());
    assert_eq!(capped.delay_ms(1), 60_000);
    assert_eq!(capped.delay_ms(2), 120_000);
    assert_eq!(capped.delay_ms(3), 240_000);
    assert_eq!(capped.delay_ms(4), 300_000);
    assert_eq!(capped.delay_ms(10), 300_000);

    // Valid policy loads, dumps, and round-trips through bytes.
    let mut a = asked();
    let taken = a.taken;
    a.b.read_retry(taken, policy);
    let tables = a.b.finish();
    let plan = Plan::load(tables.clone(), &asking_host()).expect("valid ReadRetry loads");
    assert_eq!(plan.tables().reads[0].retry, Some(policy));
    assert!(plan.dump().contains("retry=backoff(3,base=500,max=5000)"), "{}", plan.dump());
    let encoded = primer_plan::encode_plan(&tables).expect("encodes");
    assert_eq!(primer_plan::decode_plan(&encoded).expect("decodes"), tables);

    // Every out-of-bounds combination is refused by the loader.
    let bad_cases = [
        ReadRetry { max_attempts: 0, base_ms: 500, max_ms: 5_000 },
        ReadRetry { max_attempts: 11, base_ms: 500, max_ms: 5_000 },
        ReadRetry { max_attempts: 1, base_ms: 0, max_ms: 5_000 },
        ReadRetry { max_attempts: 1, base_ms: -1, max_ms: 5_000 },
        ReadRetry { max_attempts: 1, base_ms: 60_001, max_ms: 100_000 },
        ReadRetry { max_attempts: 1, base_ms: 5_000, max_ms: 4_999 },
        ReadRetry { max_attempts: 1, base_ms: 500, max_ms: 300_001 },
    ];
    for bad in bad_cases {
        assert!(!bad.is_valid(), "{bad:?} must be invalid");
        let mut t = asked().b.finish();
        t.reads[0].retry = Some(bad);
        expect(&refused_asking(t), Table::Reads, 0, "retry", None, Problem::OutOfRange);
    }
}
