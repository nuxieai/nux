//! A server program is a plan of the other kind: the header says so, its
//! entries answer sends, and it holds nothing that presents, runs tasks,
//! exits or reads. Only the server loads one.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::{
    ActionId, AnsweredBy, Answers, Builder, EnvField, Frequency, Home, LoadError, Malformed, Mode, MutationId, Needs, On, Place, Plan, PlanKind,
    Presentation, Problem, Provides, ReadId, Table, Tables, TypeId,
};

/// The server, performing every extern these programs send or read.
fn server() -> Provides {
    let externs = ["create_contact", "post_message", "lookup", "contacts", "make_contact"].map(|name| (name, Place::Server));
    Provides::nothing().performing(externs).on_server()
}

/// The connector's `book_call`, by hand: the entry stores the email and
/// sends `create_contact` into a mutation; its `then` tells sales and
/// answers with the contact.
fn book_call() -> (Builder, TypeId) {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text = b.text();
    let contact = b.shape(&[("id", text)]);
    let email = b.slot("email", text, |e| {
        e.text("");
    });
    let create = b.declare_answered("create_contact", &[("email", text)], Place::Server, contact);
    let post = b.declare_told("post_message", &[("text", text)], Place::Server);
    let made = MutationId(0);
    let after = b.action("after_contact", &[], &[], |e| {
        e.text("New coach call").send(post, 1);
        e.mutation_value(made).unwrap().answer();
    });
    b.mutation("contact", contact, Mode::Newest, Some(after));
    let start = b.action("start", &[("email", text)], &[email], |e| {
        e.param(0).store(email);
        e.slot(email).send_into(create, made, 1);
    });
    b.answering("book_call", Some(contact), start);
    (b, contact)
}

fn refused(tables: Tables) -> Malformed {
    match Plan::load(tables, &server()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed plan, got {other:?}"),
    }
}

fn expect(m: &Malformed, table: Table, row: u32, field: &str, problem: Problem) {
    assert_eq!((m.table, m.row, m.field, m.problem), (table, row, field, problem), "{m}");
}

#[test]
fn a_server_program_with_no_component_and_no_scene_loads_on_the_server() {
    let (b, contact) = book_call();
    let plan = Plan::load(b.finish(), &server()).unwrap();
    let t = plan.tables();
    assert_eq!(t.header.kind, PlanKind::Server);
    assert!(t.components.is_empty() && t.routes.is_empty());
    let answers = t.entries[0].answers.unwrap();
    assert_eq!(t.string(answers.send), Some("book_call"));
    assert_eq!(answers.answer, Some(contact));
    assert_eq!((t.entries[0].starts, t.entries[0].on), (Place::Server, On::Api));
}

#[test]
fn a_server_step_that_reads_the_environment_is_refused_when_the_plan_loads() {
    let program = |read: bool| {
        let mut b = Builder::new("app", "exp", 1);
        b.server_program();
        let boolean = b.boolean();
        let dark = b.slot("dark", boolean, |e| {
            e.boolean(false);
        });
        let start = b.action("start", &[], &[dark], |e| {
            if read {
                e.env(EnvField::Dark);
            } else {
                e.boolean(true);
            }
            e.store(dark);
        });
        b.answering("look", None, start);
        b.finish()
    };
    assert!(Plan::load(program(false), &server()).is_ok());
    expect(&refused(program(true)), Table::Actions, 0, "body", Problem::ReadNotAllowed);
}

#[test]
fn a_client_host_refuses_a_server_program() {
    let (b, _) = book_call();
    let err = Plan::load(b.finish(), &Provides::nothing()).unwrap_err();
    assert_eq!(err, LoadError::Needs(Needs::Server));
    assert_eq!(err.to_string(), "the plan is a server program, which only the server loads");
}

#[test]
fn the_server_loads_an_experience_plan_too() {
    let mut b = Builder::new("app", "exp", 1);
    let start = b.action("start", &[], &[], |_| {});
    b.entry(start, &[]);
    Plan::load(b.finish(), &server()).unwrap();
}

#[test]
fn the_dump_marks_a_server_program_and_its_answers_and_leaves_an_experience_as_it_was() {
    let (b, _) = book_call();
    let plan = Plan::load(b.finish(), &server()).unwrap();
    let dump = plan.dump();
    let header = dump.lines().next().unwrap();
    assert!(header.ends_with(" needs_server=no kind=server"), "{header}");
    assert!(dump.lines().any(|line| line.starts_with("answers 0 send=s") && line.ends_with(" answer=t1")), "{dump}");
    assert!(dump.lines().any(|line| line.starts_with("code ") && line.ends_with(" answer")), "{dump}");

    let mut b = Builder::new("app", "exp", 1);
    let start = b.action("start", &[], &[], |_| {});
    b.entry(start, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let dump = plan.dump();
    assert!(dump.lines().next().unwrap().ends_with(" needs_server=no"), "{dump}");
    assert!(!dump.contains("answers"), "{dump}");
}

#[test]
fn a_server_program_holds_no_component() {
    let (mut b, _) = book_call();
    b.component("card");
    expect(&refused(b.finish()), Table::Components, 0, "kind", Problem::NotOnServer);
}

#[test]
fn a_server_program_holds_no_route() {
    let (mut b, _) = book_call();
    let card = b.component("card");
    b.route("card", card, Presentation::Push);
    // The component is named first: it is the first table looked at.
    expect(&refused(b.finish()), Table::Components, 0, "kind", Problem::NotOnServer);
}

#[test]
fn a_server_program_holds_no_read() {
    let (mut b, _) = book_call();
    let text = b.text();
    let shape = b.shape(&[("id", text)]);
    let source = b.declare_source("contacts", &[], Place::Server, shape);
    b.read_row("contacts", source);
    expect(&refused(b.finish()), Table::Reads, 0, "kind", Problem::NotOnServer);
}

#[test]
fn a_server_program_holds_no_read_to_prepare() {
    let (mut b, _) = book_call();
    b.prepare(ReadId(0));
    expect(&refused(b.finish()), Table::Prepared, 0, "kind", Problem::NotOnServer);
}

#[test]
fn a_server_program_holds_no_task() {
    let (mut b, _) = book_call();
    let nothing = b.action("nothing", &[], &[], |_| {});
    b.task("later", |e| {
        e.boolean(true);
    }, primer_plan::TaskSchedule::After(1000), nothing);
    expect(&refused(b.finish()), Table::Tasks, 0, "kind", Problem::NotOnServer);
}

#[test]
fn a_server_program_holds_no_exit() {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let start = b.action("start", &[], &[], |_| {});
    let entry = b.entry(start, &[&|e| {
        e.boolean(false);
    }]);
    let send = b.string("ping");
    b.entry_on(entry, Place::Server, On::Api).entry_answers(entry, Some(Answers { send, answer: None }));
    expect(&refused(b.finish()), Table::Exits, 0, "kind", Problem::NotOnServer);
}

#[test]
fn a_server_programs_actions_never_need_a_client() {
    let (mut b, _) = book_call();
    b.home(ActionId(0), Home::Client);
    expect(&refused(b.finish()), Table::Actions, 0, "home", Problem::NotOnServer);
}

/// A told server program whose one entry runs a body written by `body`.
fn told(body: impl FnOnce(&mut primer_plan::Emitter)) -> Tables {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let start = b.action("start", &[], &[], body);
    b.answering("ping", None, start);
    b.finish()
}

#[test]
fn a_call_s_record_never_leaves_a_screen_or_exits() {
    let m = refused(told(|e| {
        e.back();
    }));
    assert_eq!((m.table, m.row, m.field, m.at, m.problem), (Table::Actions, 0, "body", Some(0), Problem::NotOnServer), "{m}");
    let m = refused(told(|e| {
        e.dismiss_with(None);
    }));
    assert_eq!((m.table, m.field, m.at, m.problem), (Table::Actions, "body", Some(1), Problem::NotOnServer), "{m}");
    let m = refused(told(|e| {
        e.exit();
    }));
    assert_eq!((m.table, m.field, m.at, m.problem), (Table::Actions, "body", Some(0), Problem::NotOnServer), "{m}");
}

#[test]
fn every_entry_of_a_server_program_answers_a_send() {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let start = b.action("start", &[], &[], |_| {});
    let entry = b.entry(start, &[]);
    b.entry_on(entry, Place::Server, On::Api);
    expect(&refused(b.finish()), Table::Entries, 0, "answers", Problem::NotOnServer);
}

#[test]
fn a_server_program_s_entry_starts_on_the_server_on_api_every_time_with_nothing_else() {
    let cases: [(&str, &dyn Fn(&mut Builder, primer_plan::EntryId)); 6] = [
        ("starts", &|b, entry| {
            b.entry_on(entry, Place::Client, On::Api);
        }),
        ("on", &|b, entry| {
            b.entry_on_event(entry, Place::Server, "call");
        }),
        ("on", &|b, entry| {
            b.entry_on(entry, Place::Server, On::Rest(None));
        }),
        ("if", &|b, entry| {
            b.entry_if(entry, |e| {
                e.boolean(true);
            });
        }),
        ("frequency", &|b, entry| {
            b.entry_frequency(entry, Frequency::Once);
        }),
        ("within", &|b, entry| {
            b.entry_within(entry, 1000);
        }),
    ];
    for (field, change) in cases {
        let mut b = Builder::new("app", "exp", 1);
        b.server_program();
        let start = b.action("start", &[], &[], |_| {});
        let entry = b.answering("ping", None, start);
        change(&mut b, entry);
        expect(&refused(b.finish()), Table::Entries, 0, field, Problem::NotOnServer);
    }
}

#[test]
fn two_entries_never_answer_one_send() {
    // The host finds an entry by the name of the send it answers, so a
    // second entry answering it is never reached.
    let (mut b, contact) = book_call();
    let again = b.action("again", &[], &[], |_| {});
    b.answering("book_call", Some(contact), again);
    let m = refused(b.finish());
    expect(&m, Table::Entries, 1, "answers", Problem::AnsweredTwice);
    assert_eq!(m.to_string(), "entries row 1 field answers answers a send another entry answers");
}

/// `book_call`'s steps wait for `make_contact`, a send with steps of its
/// own that the program also answers, so the program has a row for it,
/// answered as `by` says.
fn nested(by: fn(&mut Builder) -> AnsweredBy) -> Tables {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text = b.text();
    let contact = b.shape(&[("id", text)]);
    let make = b.declare_answered("make_contact", &[("email", text)], Place::Server, contact);
    let by = by(&mut b);
    b.answered_by(make, by);
    let made = MutationId(0);
    let done = b.action("done", &[], &[], |e| {
        e.mutation_value(made).unwrap().answer();
    });
    b.mutation("made", contact, Mode::Newest, Some(done));
    let book = b.action("book", &[("email", text)], &[], |e| {
        e.param(0).send_into(make, made, 1);
    });
    let inner = b.action("make", &[("email", text)], &[], |e| {
        e.param(0).record(1).answer();
    });
    b.answering("book_call", Some(contact), book);
    b.answering("make_contact", Some(contact), inner);
    b.finish()
}

/// A row whose name an entry answers is answered by those steps: the app
/// or a library answering it is refused.
#[test]
fn a_row_an_entry_answers_is_answered_by_steps() {
    let plan = Plan::load(nested(|_| AnsweredBy::Steps), &server()).unwrap();
    assert!(plan.dump().contains(" place=server answer=t1 by=steps"), "{}", plan.dump());
    let m = refused(nested(|_| AnsweredBy::App));
    expect(&m, Table::Externs, 0, "by", Problem::NotSteps);
    assert_eq!(m.to_string(), "externs row 0 field by has a name an entry answers but is not answered by steps");
    let library = refused(nested(|b| AnsweredBy::Library(b.string("nuxie/person"))));
    expect(&library, Table::Externs, 0, "by", Problem::NotSteps);
}

/// A row answered by steps is one an entry of the program answers.
#[test]
fn a_row_answered_by_steps_is_one_an_entry_answers() {
    let (mut b, _) = book_call();
    b.answered_by(primer_plan::ExternId(0), AnsweredBy::Steps);
    let m = refused(b.finish());
    expect(&m, Table::Externs, 0, "by", Problem::StepsUnanswered);
    assert_eq!(m.to_string(), "externs row 0 field by is answered by steps that no entry answers");
}

/// A send with steps that no other send's steps call has no row in the
/// program, only its entry: the rule holds over the rows there are.
#[test]
fn a_send_with_steps_only_answered_has_no_row() {
    let (b, _) = book_call();
    let plan = Plan::load(b.finish(), &server()).unwrap();
    let t = plan.tables();
    let names: Vec<_> = t.externs.iter().map(|row| (t.string(row.name), row.by)).collect();
    assert_eq!(names, [(Some("create_contact"), AnsweredBy::App), (Some("post_message"), AnsweredBy::App)]);
}

#[test]
fn entries_answering_different_sends_load() {
    let (mut b, _) = book_call();
    let again = b.action("again", &[], &[], |_| {});
    b.answering("ping", None, again);
    Plan::load(b.finish(), &server()).unwrap();
}

/// What an entry answers with is any type: a shape for a send, any type
/// for a source with steps (`source server lapsed(): boolean`). A type past
/// the table is refused.
#[test]
fn an_answer_type_is_any_type_of_the_plan() {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text = b.text();
    let start = b.action("start", &[], &[], |_| {});
    b.answering("ping", Some(text), start);
    Plan::load(b.finish(), &server()).unwrap();
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let start = b.action("start", &[], &[], |_| {});
    b.answering("ping", Some(TypeId(40)), start);
    expect(&refused(b.finish()), Table::Entries, 0, "answer", Problem::OutOfRange);
}

#[test]
fn an_experience_plan_holds_no_entry_that_answers_a_send() {
    let mut b = Builder::new("app", "exp", 1);
    let start = b.action("start", &[], &[], |_| {});
    let entry = b.entry(start, &[]);
    let send = b.string("ping");
    b.entry_answers(entry, Some(Answers { send, answer: None }));
    let err = Plan::load(b.finish(), &server()).unwrap_err();
    let LoadError::Malformed(m) = err else { panic!("{err:?}") };
    expect(&m, Table::Entries, 0, "answers", Problem::ServerOnly);
}

#[test]
fn an_experience_plan_never_answers() {
    let mut b = Builder::new("app", "exp", 1);
    let start = b.action("start", &[], &[], |e| {
        e.record(0).answer();
    });
    b.entry(start, &[]);
    let err = Plan::load(b.finish(), &Provides::nothing()).unwrap_err();
    let LoadError::Malformed(m) = err else { panic!("{err:?}") };
    assert_eq!((m.table, m.row, m.field, m.at, m.problem), (Table::Actions, 0, "body", Some(1), Problem::ServerOnly), "{m}");
}

#[test]
fn a_told_send_s_steps_never_answer() {
    let m = refused(told(|e| {
        e.record(0).answer();
    }));
    assert_eq!((m.table, m.row, m.field, m.at, m.problem), (Table::Actions, 0, "body", Some(1), Problem::NoAnswerType), "{m}");
}

#[test]
fn a_told_send_s_steps_never_answer_after_a_call_either() {
    // The answer is in the `then` of a mutation the entry's action sends
    // into: the record reaches it when the call answers.
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text = b.text();
    let shape = b.shape(&[("id", text)]);
    let lookup = b.declare_answered("lookup", &[], Place::Server, shape);
    let made = MutationId(0);
    let after = b.action("after", &[], &[], |e| {
        e.mutation_value(made).unwrap().answer();
    });
    b.mutation("found", shape, Mode::Newest, Some(after));
    let start = b.action("start", &[], &[], |e| {
        e.send_into(lookup, made, 0);
    });
    b.answering("ping", None, start);
    let m = refused(b.finish());
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Actions, 0, "body", Problem::NoAnswerType), "{m}");
}

#[test]
fn an_answered_send_s_steps_answer_after_a_call() {
    let (b, _) = book_call();
    Plan::load(b.finish(), &server()).unwrap();
}

/// A server program whose entry `find` asks the source `lookup` into a
/// mutation, whose `then` answers with what landed; or tells `lookup`
/// when `told`.
fn asks_lookup(told: bool) -> Tables {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text = b.text();
    let contact = b.shape(&[("id", text)]);
    let lookup = b.declare_source("lookup", &[("email", text)], Place::Server, contact);
    let found = MutationId(0);
    let after = b.action("after", &[], &[], |e| {
        e.mutation_value(found).unwrap().answer();
    });
    b.mutation("found", contact, Mode::Newest, Some(after));
    let start = b.action("start", &[("email", text)], &[], |e| {
        if told {
            e.param(0).send(lookup, 1);
        } else {
            e.param(0).send_into(lookup, found, 1);
        }
    });
    b.answering("find", Some(contact), start);
    b.finish()
}

/// A step waits for a source as for a send: in a server program, which
/// has no reads, a send into a mutation may name a source. The host
/// performs it where it runs, as any declaration with an answer type.
#[test]
fn a_server_program_s_steps_ask_a_source_into_a_mutation() {
    let plan = Plan::load(asks_lookup(false), &server()).unwrap();
    let t = plan.tables();
    assert!(t.externs[0].source && t.reads.is_empty());
    let missing = Provides::nothing().performing([("create_contact", Place::Server)]).on_server();
    assert_eq!(
        Plan::load(asks_lookup(false), &missing).unwrap_err(),
        LoadError::Needs(Needs::Extern { name: "lookup".to_owned(), place: Place::Server })
    );
}

/// Only a send into a mutation: a source is never told, in a server
/// program as in an Experience plan.
#[test]
fn a_server_program_never_tells_a_source() {
    let m = refused(asks_lookup(true));
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Actions, 1, "body", Problem::SourceSent), "{m}");
}

#[test]
fn an_answer_is_a_request_so_never_in_a_region() {
    let m = refused(told(|e| {
        let item = e.local();
        e.list(0).map(item, |e| {
            e.record(0).answer().get_local(item);
        });
    }));
    assert_eq!(m.problem, Problem::RequestNotAllowed, "{m}");
}
