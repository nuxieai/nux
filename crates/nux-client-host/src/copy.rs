//! A copy comes and goes (the build plan's 2.5, working choice 10, the
//! model's `takeCopy` and `sentEnd`): whether the device takes a copy it is
//! offered, whether it keeps one that arrived, and the three ways it lets
//! a copy go ([`LetGo`]).
//!
//! Taking a copy is three calls. [`Device::takes`] decides whether the
//! offer is taken at all. [`Device::arrive`] holds the copy and hands back
//! the `arrive` event for the host to step, with what the copy held before
//! it ([`Arrival`]). Once the host has run that step on the copy,
//! [`Device::keeps`] decides whether the copy stays; one it does not keep
//! is let go, and nothing is said of it.
//!
//! Every way a copy leaves the device but a kill goes through
//! [`Device::lets_go`].

use nux_conversation::Said;
use nux_machine::{Environment, Event, EventKind, GivenValue, KnownItem, Moment, Record, RecordId, Side, TaskState, View, tracked_name};
use primer_plan::{Plan, Tables};

use crate::device::Device;

/// What a copy held as it arrived, before its `arrive` step: whether
/// anything was owed on it, and the moment each of its tasks last fired.
/// [`Device::arrive`] hands it back, and [`Device::keeps`] reads it once the
/// step is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrival {
    owed: bool,
    fired: Vec<Option<Moment>>,
}

/// Which of the three ways the device lets its copy go
/// ([`Device::lets_go`]).
#[derive(Clone, Debug, PartialEq)]
pub enum LetGo<'t> {
    /// Its take kept nothing ([`Device::keeps`]): nothing ran on the copy
    /// as it arrived and nothing waits on it. Nothing is said of it.
    KeptNothing,
    /// The server answered that the copy is not current (`Answer::current`,
    /// in `nux-conversation`): nothing runs on it and nothing is said from
    /// it. What came of it goes with it; the app's word, the next times it
    /// worked out and the tracks it made (`tracked_name`, read from the
    /// plan's `tables`) are the device's and stay: she saw what they
    /// track. The fresh view it is left with is seeded with the host's
    /// `environment`.
    NotCurrent { environment: Environment, tables: &'t Tables },
    /// The server heard its ending, of record `id` at `generation` (the
    /// model's `sentEnd`): the device remembers that Client Experience as
    /// the one it last ended (`OnDisk::ended`), so it does not open it
    /// twice, and lets go the copy of that record and generation, found by
    /// both, never by position. A newer copy is not let go by an older
    /// ending said again.
    EndingHeard { id: RecordId, generation: u32 },
}

impl<K> Device<K> {
    /// Whether it takes `offer` at `now`, the model's `takeCopy` before a
    /// copy is made: not while it has a copy, nor once it has ended that
    /// Client Experience, nor when it is too late to open. Too late is
    /// decided from the offer, with the machine's own deadline, the one
    /// `verdict` reads (`Owed::deadlines`, `owed_deadline` with the open
    /// mark: none while a Client Experience is open): an owed entry whose
    /// deadline has come is let go, no copy is made and nothing is said,
    /// and what happens next is the server's `else`. An offer with a task
    /// due is still taken for the task.
    pub fn takes(&self, t: &Tables, offer: &Record, now: Moment) -> bool {
        let late = offer.owed().deadlines(t, offer.entry(), offer.is_open()).any(|deadline| deadline.is_some_and(|deadline| deadline <= now));
        let due = offer.tasks().iter().any(|task| matches!(task.state, TaskState::Due { .. }));
        self.alive.copy.is_none() && self.disk.ended != Some((offer.id(), offer.generation())) && (!late || due)
    }

    /// A copy the server gave it arrives at `now` ([`Device::takes`] decided
    /// it is taken): it is the copy the server last gave it
    /// (`OnDisk::told`), it holds it with a fresh view seeded with the
    /// host's `environment`, and it hands back the `arrive` event for the
    /// host to step on it, carrying `items`, what the device holds of its
    /// own (`holders_items`, in `nux-machine`), in place of what the copy
    /// held, and `given`, the saved values the server gave beside the copy
    /// (`CopyGiven`, in `nux-conversation`), which the step lays on it.
    /// Beside the event comes what the copy held before the step, for
    /// [`Device::keeps`] to read once the step is done.
    pub fn arrive(&mut self, plan: &Plan, copy: Record, items: Vec<KnownItem>, given: Vec<GivenValue>, environment: Environment, now: Moment) -> (Event, Arrival) {
        self.alive.view = View {
            environment,
            shared_surface: self.alive.view.shared_surface,
            ..View::default()
        };
        let before = Arrival {
            owed: !copy.owed().is_empty(),
            fired: copy.tasks().iter().map(|task| task.fired).collect(),
        };
        let arrive = Event {
            now,
            side: Side::Client,
            plan: plan.name(),
            generation: copy.generation(),
            kind: EventKind::Arrive { items, given },
        };
        self.disk.told = Some((copy.id(), copy.generation()));
        self.alive.copy = Some(copy);
        (arrive, before)
    }

    /// Whether it keeps the copy that arrived at `now`, once the host has
    /// stepped its `arrive` ([`Device::arrive`]): only if something it did
    /// ran in that step or is waiting to run. That is, the entry's `do`,
    /// owed as the step began (`before`), is no longer owed; or a task
    /// fired in the step; or a task is due on it. Otherwise the copy is
    /// thrown away and nothing is said of it. The one place this rule is
    /// written.
    pub fn keeps(&mut self, before: Arrival, now: Moment) -> bool {
        let kept = self.alive.copy.as_ref().is_some_and(|after| {
            let due = after.tasks().iter().any(|task| matches!(task.state, TaskState::Due { .. }));
            let owed_ran = before.owed && after.owed().is_empty();
            let task_ran = after.tasks().iter().zip(&before.fired).any(|(task, fired)| task.fired == Some(now) && *fired != Some(now));
            owed_ran || task_ran || due
        });
        if !kept {
            self.lets_go(LetGo::KeptNothing);
        }
        kept
    }

    /// It lets its copy go, the one way `way` says, and whether it had a
    /// copy that way lets go. The one place a copy leaves the device but a
    /// kill. A copy whose ending is still unsaid is not let go: its ending
    /// is heard first.
    pub fn lets_go(&mut self, way: LetGo<'_>) -> bool {
        match way {
            LetGo::KeptNothing => {
                if self.alive.copy.take().is_none() {
                    return false;
                }
                self.forget_alive_calls();
                true
            }
            LetGo::NotCurrent { environment, tables } => {
                if self.alive.copy.take().is_none() {
                    return false;
                }
                self.forget_alive_calls();
                self.disk.outbox.unsaid.retain(|said| match said {
                    Said::Word { .. } | Said::Told(_) => true,
                    Said::Send { sent, .. } => tracked_name(tables, sent).is_some(),
                    _ => false,
                });
                self.alive.closed_learned = None;
                self.alive.view = View {
                    environment,
                    shared_surface: self.alive.view.shared_surface,
                    ..View::default()
                };
                true
            }
            LetGo::EndingHeard { id, generation } => {
                self.disk.ended = Some((id, generation));
                if !self.alive.copy.as_ref().is_some_and(|held| (held.id(), held.generation()) == (id, generation)) {
                    return false;
                }
                self.alive.copy = None;
                self.forget_alive_calls();
                true
            }
        }
    }

    /// Forget every server call belonging to the copy just let go, keeping any
    /// persisted call arrivals restored from disk before a kill.
    fn forget_alive_calls(&mut self) {
        let sent = core::mem::take(&mut self.alive.sent);
        self.alive.read_arrivals.clear();
        if !sent.is_empty() {
            self.disk.call_arrivals.retain(|arrival| !sent.contains(&arrival.call));
        }
    }
}
