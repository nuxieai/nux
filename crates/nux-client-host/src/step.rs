//! What a step of the device's copy leaves it to say (the build plan's
//! 2.3, working choice 2).

use nux_conversation::Said;
use nux_machine::{Effect, Moment, SentId, ends};

use crate::device::Device;

impl<K> Device<K> {
    /// Working choice 2. After each step of its copy, what the step made
    /// that the server should hear goes into what the device has still to
    /// say, in order: the start it took (`start`), its saves and its notes
    /// in the order the step made them, each at the step's moment `now`,
    /// and its told sends, which leave the copy (their ids come back, for
    /// the host to keep). An ending the
    /// copy's last step left unsaid is this step's to replace or take back:
    /// the unsaid ending of this copy's record and generation goes,
    /// wherever it is (the app's closed word may follow it,
    /// [`crate::Outbox::owe_closed`]), and the copy's ending is said again,
    /// last, if the copy has ended its Client Experience (`ends`) or ended
    /// the record. An ending an earlier copy left unsaid is that copy's,
    /// found by its record and generation, and stays where it is. With no
    /// connection all of it waits and the device carries on.
    ///
    /// A copy that ends, or that nothing keeps (it has ended the record),
    /// has its ending said ([UNIV-7273](https://universe.basis.dev/issue/UNIV-7273)),
    /// once: not again for the Client Experience it last ended.
    pub fn after_step(&mut self, effects: &[Effect], start: Option<Said>, now: Moment) -> Vec<SentId> {
        let unsaid = &mut self.disk.outbox.unsaid;
        let Some(copy) = self.alive.copy.as_mut() else {
            return Vec::new();
        };
        let (id, generation, entry) = (copy.id(), copy.generation(), copy.entry());
        let own = |said: &Said| matches!(said, Said::Ending(ended) if (ended.id(), ended.generation()) == (id, generation));
        if let Some(at) = unsaid.iter().rposition(own) {
            unsaid.remove(at);
        }
        unsaid.extend(start);
        for effect in effects {
            match effect {
                Effect::Save { generation, slots } => unsaid.push_back(Said::Saved {
                    id,
                    generation: *generation,
                    entry,
                    slots: slots.clone(),
                    at: now,
                }),
                Effect::Note { kind, id: note } => {
                    if let Some(entry) = copy.entry() {
                        unsaid.push_back(Said::Note {
                            entry,
                            kind: *kind,
                            id: *note,
                            at: now,
                        });
                    }
                }
                _ => {}
            }
        }
        let told: Vec<SentId> = copy.sends().iter().map(|sent| sent.id).collect();
        for sent in copy.sends() {
            unsaid.push_back(Said::Send {
                id,
                generation,
                entry,
                sent: sent.clone(),
                at: now,
            });
        }
        if !told.is_empty() {
            *copy = copy.clone().delivered(&told);
        }
        // A copy no entry has started is no Client Experience: nothing ends.
        // An ended copy kept after its ending was said says it once.
        if copy.entry().is_some() && (ends(copy) || copy.ended().is_some()) && self.disk.ended != Some((id, generation)) {
            unsaid.push_back(Said::Ending(copy.clone()));
        }
        told
    }

    /// Standalone equivalent of [`Device::after_step`]: retires dispatched
    /// told sends locally via [`nux_machine::Record::delivered`] without
    /// recording anything into the server replication outbox, so continuously
    /// open standalone Experiences never hit `MAX_SENDS` or queue cloud sync.
    pub fn after_step_standalone(&mut self) -> Vec<SentId> {
        let Some(copy) = self.alive.copy.as_mut() else {
            return Vec::new();
        };
        let told: Vec<SentId> = copy.sends().iter().map(|sent| sent.id).collect();
        if !told.is_empty() {
            *copy = copy.clone().delivered(&told);
        }
        told
    }
}
