//! What a task's condition or an `exit when` reads is saved as the person
//! goes, with no word from the author: [`save_what_conditions_read`] on
//! hand-built tables.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::{Builder, Emitter, FactRef, Plan, Provides, RowId, SlotId, Tables, TaskSchedule, save_what_conditions_read, slots_read};

/// A builder with four boolean slots, `a` to `d`, none of them saved, and
/// an action `ping` that changes nothing.
fn four() -> (Builder, [SlotId; 4], primer_plan::ActionId) {
    let mut b = Builder::new("app", "exp", 1);
    let boolean = b.boolean();
    let slots = ["a", "b", "c", "d"].map(|name| {
        b.slot(name, boolean, |e| {
            e.boolean(false);
        })
    });
    let ping = b.action("ping", &[], &[], |_| {});
    (b, slots, ping)
}

/// Each slot's name, for those that are saved.
fn saved(t: &Tables) -> Vec<&str> {
    t.slots.iter().filter(|row| row.saved).map(|row| t.string(row.name).unwrap()).collect()
}

/// The tables `b` finishes as, marked.
fn marked(b: Builder) -> Tables {
    let mut t = b.finish();
    save_what_conditions_read(&mut t);
    t
}

#[test]
fn a_slot_a_task_s_when_reads_is_saved() {
    let (mut b, [a, ..], ping) = four();
    b.task("t", |e| {
        e.slot(a);
    }, TaskSchedule::Change, ping);
    assert_eq!(saved(&marked(b)), ["a"]);
}

#[test]
fn a_slot_read_through_a_derive_is_saved() {
    let (mut b, [a, b_slot, ..], ping) = four();
    let boolean = b.boolean();
    let either = b.derive("either", boolean, |e| {
        e.or(|e| {
            e.slot(a);
        }, |e| {
            e.slot(b_slot);
        });
    });
    b.task("t", |e| {
        e.derive(either);
    }, TaskSchedule::Change, ping);
    assert_eq!(saved(&marked(b)), ["a", "b"]);
}

#[test]
fn a_slot_read_through_a_chain_of_derives_is_saved() {
    let (mut b, [a, _, c, _], ping) = four();
    let boolean = b.boolean();
    let first = b.derive("first", boolean, |e| {
        e.slot(c);
    });
    // A derive no task reads: what it reads is not saved.
    b.derive("unread", boolean, |e| {
        e.slot(a);
    });
    let second = b.derive("second", boolean, |e| {
        e.derive(first).not();
    });
    let third = b.derive("third", boolean, |e| {
        e.derive(second);
    });
    b.task("t", |e| {
        e.derive(third);
    }, TaskSchedule::Change, ping);
    assert_eq!(saved(&marked(b)), ["c"]);
}

#[test]
fn a_slot_read_through_how_long_a_derive_has_been_true_is_saved() {
    let (mut b, [a, ..], ping) = four();
    let since = b.derive_fact("since_a", |e| {
        e.slot(a);
    });
    b.task("t", |e| {
        e.since_fact(FactRef::Derive(since));
        e.duration(1000).greater_or_equal();
    }, TaskSchedule::Change, ping);
    assert_eq!(saved(&marked(b)), ["a"]);
}

#[test]
fn a_slot_a_task_s_key_reads_is_saved() {
    let (mut b, [_, b_slot, ..], ping) = four();
    let task = b.task("t", |e| {
        e.boolean(true);
    }, TaskSchedule::Change, ping);
    b.task_key(task, |e| {
        e.slot(b_slot);
    });
    assert_eq!(saved(&marked(b)), ["b"]);
}

/// A slot only a task's waiting condition reads is saved: the server reads
/// it after an ending to tell whether the task still waits.
#[test]
fn a_slot_a_task_s_waiting_condition_reads_is_saved() {
    let (mut b, [_, _, c, _], ping) = four();
    let task = b.task("t", |e| {
        e.here_fact();
    }, TaskSchedule::Change, ping);
    b.task_waits(task, |e| {
        e.slot(c);
    });
    assert_eq!(saved(&marked(b)), ["c"]);
}

#[test]
fn a_slot_the_moment_of_an_after_next_reads_is_saved() {
    let (mut b, [.., d], ping) = four();
    let moment = |e: &mut Emitter| {
        e.if_else(
            |e| {
                e.slot(d);
            },
            |e| {
                e.moment(5).some();
            },
            |e| {
                e.none();
            },
        );
    };
    b.task("t", |e| {
        e.boolean(true);
    }, TaskSchedule::AfterMoment(&moment), ping);
    assert_eq!(saved(&marked(b)), ["d"]);
}

#[test]
fn a_slot_only_a_task_s_action_reads_is_not_saved() {
    let (mut b, [a, b_slot, ..], _) = four();
    let flip = b.action("flip", &[], &[b_slot], |e| {
        e.slot(a).not().store(b_slot);
    });
    b.task("t", |e| {
        e.boolean(true);
    }, TaskSchedule::Change, flip);
    let t = marked(b);
    assert_eq!(saved(&t), Vec::<&str>::new());
    // What the action reads is found by the same walk, asked of its body.
    assert_eq!(read_names(&t, &[t.actions[flip.index()].body]), ["a"]);
}

/// The names of the slots `bodies` read.
fn read_names<'t>(t: &'t Tables, bodies: &[primer_plan::Code]) -> Vec<&'t str> {
    slots_read(t, bodies).iter().zip(&t.slots).filter(|(read, _)| **read).map(|(_, row)| t.string(row.name).unwrap()).collect()
}

#[test]
fn the_router_s_slot_is_not_saved_when_a_when_reads_it() {
    let (mut b, [a, ..], ping) = four();
    let nav = b.router("nav");
    let number = b.number();
    let depth = b.derive("depth", number, |e| {
        e.slot(nav).router_depth();
    });
    b.task("t", |e| {
        e.derive(depth).number(0.0).greater();
    }, TaskSchedule::Change, ping);
    b.task("u", |e| {
        e.slot(nav).router_depth().number(1.0).greater().slot(a).equal();
    }, TaskSchedule::Change, ping);
    let t = marked(b);
    assert_eq!(saved(&t), ["a"]);
    // The walk itself reaches it; only the mark leaves it out.
    assert_eq!(read_names(&t, &[t.tasks[0].when]), ["nav"]);
    Plan::load(t, &Provides::nothing()).unwrap();
}

#[test]
fn a_slot_an_exit_condition_reads_is_saved() {
    let (mut b, [_, b_slot, ..], ping) = four();
    b.entry(ping, &[&|e: &mut Emitter| {
        e.slot(b_slot);
    }]);
    assert_eq!(saved(&marked(b)), ["b"]);
}

#[test]
fn a_slot_an_exit_condition_reads_through_a_derive_is_saved() {
    let (mut b, [a, _, c, _], ping) = four();
    let boolean = b.boolean();
    let both = b.derive("both", boolean, |e| {
        e.and(|e| {
            e.slot(a);
        }, |e| {
            e.slot(c);
        });
    });
    b.entry(ping, &[&|e: &mut Emitter| {
        e.derive(both);
    }]);
    assert_eq!(saved(&marked(b)), ["a", "c"]);
}

#[test]
fn a_slot_an_exit_condition_reads_through_how_long_a_derive_has_been_true_is_saved() {
    let (mut b, [.., d], ping) = four();
    let since = b.derive_fact("since_d", |e| {
        e.slot(d);
    });
    b.entry(ping, &[&|e: &mut Emitter| {
        e.since_fact(FactRef::Derive(since));
        e.duration(1000).greater_or_equal();
    }]);
    assert_eq!(saved(&marked(b)), ["d"]);
}

#[test]
fn the_router_s_slot_is_not_saved_when_an_exit_condition_reads_it() {
    let (mut b, [a, ..], ping) = four();
    let nav = b.router("nav");
    b.entry(ping, &[&|e: &mut Emitter| {
        e.slot(nav).router_depth().number(1.0).greater().slot(a).equal();
    }]);
    let t = marked(b);
    assert_eq!(saved(&t), ["a"]);
    // The walk itself reaches it; only the mark leaves it out.
    assert_eq!(read_names(&t, &[t.exits[0].condition]), ["a", "nav"]);
    Plan::load(t, &Provides::nothing()).unwrap();
}

#[test]
fn a_slot_only_an_entry_s_action_reads_is_not_saved_beside_an_exit() {
    let (mut b, [a, b_slot, c, _], _) = four();
    let flip = b.action("flip", &[], &[b_slot], |e| {
        e.slot(a).not().store(b_slot);
    });
    b.entry(flip, &[&|e: &mut Emitter| {
        e.slot(c);
    }]);
    assert_eq!(saved(&marked(b)), ["c"]);
}

#[test]
fn a_slot_outside_the_record_is_not_saved() {
    let (mut b, [a, b_slot, ..], ping) = four();
    b.task("t", |e| {
        e.slot(a).slot(b_slot).equal();
    }, TaskSchedule::Change, ping);
    let mut t = b.finish();
    t.slots[a.index()].in_record = false;
    save_what_conditions_read(&mut t);
    assert_eq!(saved(&t), ["b"]);
}

#[test]
fn marking_twice_changes_nothing() {
    let (mut b, [a, _, c, _], ping) = four();
    b.slot_saved(c);
    b.task("t", |e| {
        e.slot(a);
    }, TaskSchedule::Change, ping);
    let once = marked(b);
    assert_eq!(saved(&once), ["a", "c"]);
    let mut twice = once.clone();
    save_what_conditions_read(&mut twice);
    assert_eq!(twice, once);
}

/// A source `look` of one boolean parameter, answering a boolean.
fn look(b: &mut Builder) -> primer_plan::ExternId {
    let boolean = b.boolean();
    b.declare_source("look", &[("on", boolean)], primer_plan::Place::Server, boolean)
}

#[test]
fn what_a_read_reads_is_saved_when_a_task_reads_its_status() {
    let (mut b, [a, b_slot, c, _], ping) = four();
    let source = look(&mut b);
    let read = b.read("found", source, 1, |e| {
        e.slot(a);
    });
    b.read_when(read, |e| {
        e.slot(b_slot);
    });
    b.task("t", |e| {
        e.and(|e| {
            e.slot(c);
        }, |e| {
            e.read_current(read);
        });
    }, TaskSchedule::Change, ping);
    assert_eq!(saved(&marked(b)), ["a", "b", "c"]);
}

#[test]
fn what_a_read_reads_is_saved_when_an_exit_reads_its_value() {
    let (mut b, [_, _, c, _], ping) = four();
    let source = look(&mut b);
    let read = b.read("found", source, 1, |e| {
        e.slot(c);
    });
    // The tables are only marked, never loaded, so the condition need not
    // be a boolean: it reads the read's value, which is what counts.
    b.entry(ping, &[&|e: &mut Emitter| {
        e.read_value(read);
    }]);
    assert_eq!(saved(&marked(b)), ["c"]);
}

#[test]
fn what_a_read_reads_is_saved_through_a_derive_over_its_status() {
    let (mut b, [_, _, _, d], ping) = four();
    let source = look(&mut b);
    let boolean = b.boolean();
    let read = b.read("found", source, 1, |e| {
        e.slot(d);
    });
    let waiting = b.derive("waiting", boolean, |e| {
        e.read_pending(read);
    });
    b.task("t", |e| {
        e.derive(waiting);
    }, TaskSchedule::Change, ping);
    assert_eq!(saved(&marked(b)), ["d"]);
}

#[test]
fn what_a_read_of_a_read_reads_is_saved() {
    let (mut b, [a, b_slot, ..], ping) = four();
    let source = look(&mut b);
    let boolean = b.boolean();
    let first = b.read("first", source, 1, |e| {
        e.slot(a);
    });
    let ready = b.derive("ready", boolean, |e| {
        e.read_current(first);
    });
    let second = b.read("second", source, 1, |e| {
        e.slot(b_slot);
    });
    b.read_when(second, |e| {
        e.derive(ready);
    });
    b.task("t", |e| {
        e.read_failed(second);
    }, TaskSchedule::Change, ping);
    assert_eq!(saved(&marked(b)), ["a", "b"]);
}

#[test]
fn what_a_read_only_an_action_reads_reads_is_not_saved() {
    let (mut b, [a, b_slot, c, _], _) = four();
    let source = look(&mut b);
    let read = b.read("found", source, 1, |e| {
        e.slot(a);
    });
    let copy = b.action("copy", &[], &[b_slot], |e| {
        e.read_current(read).store(b_slot);
    });
    b.task("t", |e| {
        e.slot(c);
    }, TaskSchedule::Change, copy);
    assert_eq!(saved(&marked(b)), ["c"]);
}
