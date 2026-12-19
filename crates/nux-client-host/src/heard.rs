//! What each of the server's answers does to the device (the build plan's
//! 2.3 and 2.5, working choice 21, the model's `fetch`): the device's side
//! only. Who is asked, in what order, and what the server does are the
//! host's.
//!
//! Each time the device hears from the server it is told whether she has
//! a record, and it keeps the latest ([`Device::hears_of`]), first, as it
//! hears it. Then each answer has its own input:
//!
//! - **The answer to a device that asks before it runs anything**
//!   ([`Device::answer`]), as its app opens or as it connects with the app
//!   closed, which it asks only when [`Device::asks_first`]: it keeps the
//!   answer's held answers for its next start ([`Device::held`]), and a
//!   copy that is not current is let go.
//! - **What a device that asked hears once it has said what it had**
//!   ([`Device::asked`]): reaching the server, it says first whether its
//!   app is open. The counts, the facts and the offer follow, and the
//!   offer is [`Device::takes`]'s.
//! - **What the server tells an open app at once**: the offer only, which
//!   is [`Device::takes`]'s; nothing else of the device changes.

use nux_conversation::{Answer, Said};
use nux_machine::{Environment, Held, RecordId};
use primer_plan::Tables;

use crate::copy::LetGo;
use crate::device::Device;

impl<K> Device<K> {
    /// It heard from the server, which said `has`, the latest record she
    /// has: it keeps the latest record it has heard of (`OnDisk::heard_of`),
    /// and a later answer that names none or an older one does not bring
    /// it down.
    pub fn hears_of(&mut self, has: Option<RecordId>) {
        self.disk.heard_of = self.disk.heard_of.max(has);
    }

    /// Whether it asks whether its copy is current before it runs anything:
    /// not while a start it made is unsaid, or said and not yet taken (a
    /// post that failed, or a kill before the answer). Such a copy was made
    /// here, not given by the server, so there is nothing for it to be
    /// stale against until the server has its start. Its start is said
    /// first, and the server decides; until then it counts her away as a
    /// device with no connection does. Once the server has taken the start
    /// the copy is asked about as any copy is.
    pub fn asks_first(&self) -> bool {
        let outbox = &self.disk.outbox;
        let mut owed = outbox.unsaid.iter().chain(outbox.unanswered().iter().map(|(_, said)| said));
        !owed.any(|said| matches!(said, Said::Start { .. }))
    }

    /// The server's `answer` to a device that asked before it ran anything.
    /// It keeps the answer's held answers in place of the ones it held
    /// ([`Device::held`]), so its next start begins with them. Then a copy
    /// that is not current closes (`LetGo::NotCurrent`), nothing runs on it
    /// and nothing is said from it but the tracks it made (found in the
    /// plan's `tables`), and it is left with a fresh view seeded with the
    /// host's `environment`. Whether it had a copy that went.
    pub fn answer(&mut self, tables: &Tables, answer: Answer, environment: Environment) -> bool {
        self.alive.held = answer.held;
        !answer.current && self.lets_go(LetGo::NotCurrent { environment, tables })
    }

    /// The held answers of the last answer it heard from the server
    /// (`Answer::held`): what a start it makes begins with, handed to
    /// `begin` by whichever host makes the start. None before it has
    /// heard an answer since its process began, and none after an answer
    /// that held none.
    pub fn held(&self) -> &Held {
        &self.alive.held
    }

    /// Clears the held answers kept from the server (e.g. when a host adopts a
    /// replacement plan whose read rows may have changed, so stale `ReadId`s
    /// cannot survive into subsequent starts).
    pub fn clear_held(&mut self) {
        self.alive.held = Held::default();
    }

    /// It asked and reaches the server (the model's `syncUp`): it says
    /// first whether its app is `open`, with or without anything else to
    /// say. From an open app that is hearing from her; a closed app says it
    /// is closed, a background report that is not hearing from her, and a
    /// close made with no connection reaches the server so, with when it
    /// closed (`OnDisk::closed_at`).
    pub fn asked(&mut self, open: bool) {
        let closed = if open { None } else { self.disk.closed_at };
        self.disk.outbox.owe(Said::Word { open: Some(open), here: None, clear: None, closed }, true);
    }
}
