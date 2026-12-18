//! What a device owes the server, by itself: where each thing it owes goes
//! among what it has still to say, which items take an unsaid one's place,
//! and the number each item takes as it is said.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_client_host::Outbox;
use nux_conversation::{ItemNumber, ItemTaken, Said};
use nux_machine::{KnownFact, KnownItem, Moment, Record, RecordId};
use primer_plan::{Builder, FactId, Plan, Provides, Value};

/// A plan whose one entry does nothing.
fn plan() -> Plan {
    let mut b = Builder::new("app", "exp", 1);
    let ping = b.action("ping", &[], &[], |_| {});
    b.entry(ping, &[]);
    nux_machine::load_plan(b.finish(), &Provides::nothing()).unwrap()
}

/// An ending, of a record that has not started: what it carries does not
/// matter here, only where it sits.
fn ending() -> Said {
    Said::Ending(Record::new(&plan(), RecordId(1)).unwrap())
}

fn opened() -> Said {
    Said::Opened { id: RecordId(1), generation: 0 }
}

fn word(open: Option<bool>, here: Option<bool>, clear: Option<bool>, closed: Option<Moment>) -> Said {
    Said::Word { open, here, clear, closed }
}

/// A next time the device worked out: fact `fact` is `value`.
fn told(fact: u32, value: bool) -> Said {
    Said::Told(KnownItem::Fact { fact: KnownFact::Fact(FactId(fact)), value: Value::Bool(value), changed: Moment(1), became_true: None })
}

fn outbox(unsaid: Vec<Said>) -> Outbox {
    let mut outbox = Outbox::default();
    for said in unsaid {
        outbox.owe(said, false);
    }
    outbox
}

fn unsaid(outbox: &Outbox) -> Vec<Said> {
    outbox.unsaid().iter().cloned().collect()
}

#[test]
fn a_later_word_takes_an_unsaid_ones_place_keeping_what_it_does_not_say() {
    let mut out = outbox(vec![opened(), word(Some(false), Some(false), Some(true), Some(Moment(5))), told(0, true)]);
    out.owe(word(None, Some(true), None, None), false);
    assert_eq!(unsaid(&out), vec![opened(), word(Some(false), Some(true), Some(true), Some(Moment(5))), told(0, true)]);
}

#[test]
fn a_word_that_it_is_open_again_drops_when_it_closed() {
    let mut out = outbox(vec![word(Some(false), Some(false), None, Some(Moment(5)))]);
    out.owe(word(Some(true), Some(true), None, None), false);
    assert_eq!(unsaid(&out), vec![word(Some(true), Some(true), None, None)]);
}

#[test]
fn a_later_closed_word_keeps_the_latest_closing() {
    let mut out = outbox(vec![word(Some(false), None, None, Some(Moment(5)))]);
    out.owe(word(Some(false), None, None, Some(Moment(9))), false);
    out.owe(word(None, Some(false), None, None), false);
    assert_eq!(unsaid(&out), vec![word(Some(false), Some(false), None, Some(Moment(9)))]);
}

#[test]
fn a_later_next_time_of_the_same_fact_takes_its_place_and_another_fact_is_added() {
    let mut out = outbox(vec![told(0, false), opened()]);
    out.owe(told(0, true), false);
    assert_eq!(unsaid(&out), vec![told(0, true), opened()]);
    out.owe(told(1, true), false);
    assert_eq!(unsaid(&out), vec![told(0, true), opened(), told(1, true)]);
}

#[test]
fn what_else_is_owed_goes_ahead_of_an_unsaid_ending() {
    let mut out = outbox(vec![opened(), ending()]);
    out.owe(told(0, true), false);
    out.owe(word(Some(true), Some(true), None, None), false);
    assert_eq!(unsaid(&out), vec![opened(), told(0, true), word(Some(true), Some(true), None, None), ending()]);
}

#[test]
fn what_is_owed_first_goes_ahead_of_everything() {
    let mut out = outbox(vec![opened(), ending()]);
    out.owe(word(Some(true), None, None, None), true);
    assert_eq!(unsaid(&out), vec![word(Some(true), None, None, None), opened(), ending()]);
}

#[test]
fn a_word_owed_first_still_takes_an_unsaid_words_place() {
    let mut out = outbox(vec![opened(), word(Some(true), Some(true), None, None)]);
    out.owe(word(Some(false), None, None, Some(Moment(3))), true);
    assert_eq!(unsaid(&out), vec![opened(), word(Some(false), Some(true), None, Some(Moment(3)))]);
}

#[test]
fn the_closed_word_goes_after_an_unsaid_ending() {
    let mut out = outbox(vec![opened(), ending()]);
    out.owe_closed(Moment(7));
    assert_eq!(unsaid(&out), vec![opened(), ending(), word(Some(false), Some(false), None, Some(Moment(7)))]);
}

#[test]
fn the_closed_word_takes_an_unsaid_words_place() {
    let mut out = outbox(vec![word(Some(true), Some(true), Some(true), None), opened(), ending()]);
    out.owe_closed(Moment(7));
    assert_eq!(unsaid(&out), vec![word(Some(false), Some(false), Some(true), Some(Moment(7))), opened(), ending()]);
}

#[test]
fn each_item_said_takes_the_next_number_and_is_kept_until_an_answer_passes_it() {
    let mut out = Outbox::default();
    assert_eq!(out.numbered(), ItemNumber(0));
    assert_eq!(out.number(&opened()), ItemNumber(1));
    assert_eq!(out.number(&told(0, true)), ItemNumber(2));
    assert_eq!(out.number(&ending()), ItemNumber(3));
    assert_eq!(out.unanswered(), &[(ItemNumber(1), opened()), (ItemNumber(2), told(0, true)), (ItemNumber(3), ending())]);
    out.answered(ItemTaken { taken: ItemNumber(2) });
    assert_eq!(out.unanswered(), &[(ItemNumber(3), ending())]);
    // An answer that passes less than one heard already forgets nothing
    // more and brings nothing back.
    out.answered(ItemTaken { taken: ItemNumber(1) });
    assert_eq!(out.unanswered(), &[(ItemNumber(3), ending())]);
    assert_eq!(out.number(&opened()), ItemNumber(4));
    assert_eq!(out.numbered(), ItemNumber(4));
    out.answered(ItemTaken { taken: ItemNumber(4) });
    assert!(out.unanswered().is_empty());
}

#[test]
fn an_item_said_again_is_said_anew_under_a_new_number() {
    let mut out = Outbox::default();
    out.number(&ending());
    out.number(&ending());
    assert_eq!(out.unanswered(), &[(ItemNumber(1), ending()), (ItemNumber(2), ending())]);
}

#[test]
fn numbering_leaves_what_is_unsaid_alone() {
    let mut out = outbox(vec![opened()]);
    out.number(&told(0, true));
    out.answered(ItemTaken { taken: ItemNumber(1) });
    assert_eq!(unsaid(&out), vec![opened()]);
}

#[test]
fn the_host_takes_what_it_says_next_in_order_until_nothing_is_left() {
    let mut out = outbox(vec![opened(), word(Some(true), Some(true), None, None), ending()]);
    assert_eq!(out.next_to_say(), Some(opened()));
    assert_eq!(unsaid(&out), vec![word(Some(true), Some(true), None, None), ending()], "what it took is no longer unsaid");
    assert_eq!(out.next_to_say(), Some(word(Some(true), Some(true), None, None)));
    assert_eq!(out.next_to_say(), Some(ending()));
    assert_eq!(out.next_to_say(), None);
    assert_eq!(out.numbered(), ItemNumber(0), "taking an item does not number it; saying it does");
}
