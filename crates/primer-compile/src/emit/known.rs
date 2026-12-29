//! What the host answers: a row for each resource, each count a read of
//! the root reads, and each `until next` time. A row is what was asked
//! ([`Identity`], a count by its structure, [`super::identity`]); its name in the plan, the text that
//! asks for it, is a second thing worked out from that, and one name is
//! never two rows ([`Emit::host`]). And the one function that writes a
//! value as source text, which names those rows and labels the actions
//! made for requests that run later. It writes every name it reads, as
//! resolved in the component the value is read in: nothing is left out.

use std::collections::BTreeMap;

use primer_plan::{FactId, Instr, Place, ResourceId, RowId, Schedule, Tables, TypeKind, Value};

use super::code::{Code, find, scan};
use super::identity::Structure;
use super::typing::Holds;
use super::{Emit, Gen, Stop};
use crate::checked::{Argument, Call, EntryField, ExprKind, Expr, Field, Part, Pattern, Read, Request, To, Ty};
use crate::refusals::{self as ids, Remedy, Written};
use crate::syntax::{Duration, Operator, Side, TimeOfDay};
use crate::words;

/// A row of what the host answers.
#[derive(Debug, Clone, Copy)]
pub(super) enum Host {
    /// Worked out on the server and handed in: a fact.
    Fact(FactId),
    /// Asked of the client: a resource the host sets.
    Resource(ResourceId),
}

/// What a read asks the host, as the program writes it.
pub(super) enum Asked {
    /// A resource, by its declaration.
    Resource(usize),
    /// A read of the root that is `nuxie/person`'s `count`, by its
    /// position ([`crate::checked::ReadDecl::count`]): a fact named by the
    /// read's call, `count("offer_shown")`, that the server answers and her
    /// device counts as she tracks.
    Count { read: usize },
    /// The next time of day on the person's clock.
    Next(TimeOfDay),
}

/// What a row of the host's is: the declaration asked, or for a count the
/// structure of what its read asks, with every name resolved
/// ([`Structure`], never its printed text). Two reads of one identity are
/// one row; two identities are two rows.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Identity {
    Resource(usize),
    /// A count, by the structure of what its read asks: two reads of one
    /// count, the same name over the same span, are one row.
    Count(Structure),
    Next(u8, u8),
}

/// Every row made so far, by its identity, with the type it was made with
/// and its name; and each name, by the identity it names.
#[derive(Debug, Default)]
pub(super) struct Hosts {
    rows: BTreeMap<Identity, (Ty, Host)>,
    names: BTreeMap<String, Identity>,
}

impl Hosts {
    /// Each row the client works out on the person's clock, in the order
    /// of its time.
    pub(super) fn next_times(&self, meter: &crate::check::meter::Meter) -> Vec<super::test::NextTime> {
        meter
            .each(self.rows.iter())
            .filter_map(|(identity, (_, row))| match (identity, row) {
                (Identity::Next(hour, minute), Host::Resource(row)) => Some(super::test::NextTime { row: *row, hour: *hour, minute: *minute }),
                _ => None,
            })
            .collect()
    }

    /// The row made for the resource declared at `resource`, read whole,
    /// if the program reads it.
    pub(super) fn resource_row(&self, resource: usize) -> Option<ResourceId> {
        match self.rows.get(&Identity::Resource(resource)) {
            Some((_, Host::Resource(row))) => Some(*row),
            _ => None,
        }
    }

    /// The row made for the resource declared at `resource`, read whole,
    /// whichever kind of row it is, if the program reads it.
    fn row_of(&self, resource: usize) -> Option<Host> {
        self.rows.get(&Identity::Resource(resource)).map(|(_, row)| *row)
    }
}

/// What a fact that answers a call asks ([`Emit::lifted`]), ready for the
/// plan's row.
struct Lifted<'p> {
    library: &'p str,
    function: &'p str,
    params: Vec<(&'p str, primer_plan::TypeId)>,
    arguments: Vec<Value>,
}

/// The plan's side for a side of the language: where the host answers a
/// read, or where a task is judged with no Experience open.
pub(super) fn place_of(side: Side) -> Place {
    match side {
        Side::Client | Side::Web => Place::Client,
        Side::Server => Place::Server,
    }
}

impl<'p> Emit<'p> {
    /// The one place that decides which of the plan's rows are
    /// holder-owned: each holder of a record, her device or the server,
    /// keeps its own of such a row, and the record takes it whole when it
    /// changes hands, never compared with what the record held (the
    /// machine's `holders_own`). `here` and `clear` always are, and are no
    /// rows. Of the rows the host answers, these are marked:
    ///
    /// - the fact of `nuxie/person`'s `last_seen`
    ///   ([`crate::library::LAST_SEEN`]), found by the library that declares
    ///   it, never by its name alone: her device counts her away from its
    ///   own app, and the server from what it last heard (the build plan's
    ///   2.8);
    /// - each fact of `nuxie/person`'s `count`, found by its call
    ///   (`nux_machine::count_of`): each holder counts her tracks in a
    ///   tally of its own, so a record that changes hands reads the count
    ///   of its new holder (UNIV-7260);
    /// - each row the client answers, which only her device knows (2.11),
    ///   but a next time: a moment, or an optional one, that a task's
    ///   `after` reads, which her device tells the server.
    ///
    /// Run once over the finished tables, after every row and task is made.
    /// A next time is found here by a schedule that reads it, the rule
    /// the harness held before the mark; finding it by its own declaration
    /// is [UNIV-7111](https://universe.basis.dev/issue/UNIV-7111).
    pub(super) fn mark_holders(&self, t: &mut Tables) {
        let program = self.program;
        let (path, name) = crate::library::LAST_SEEN;
        let last_seen = self.m().each(program.resources.iter()).position(|declared| {
            declared.name.text == name && program.files.get(declared.file.0).is_some_and(|file| file.shipped && file.path == path)
        });
        if let Some(Host::Fact(fact)) = last_seen.and_then(|declared| self.hosts.row_of(declared))
            && let Some(row) = t.facts.get_mut(fact.index())
        {
            row.holder = true;
        }
        self.meter.charge(t.facts.len());
        let counts: Vec<bool> = (0..t.facts.len()).map(|at| u32::try_from(at).is_ok_and(|at| nux_machine::count_of(t, FactId(at)).is_some())).collect();
        // unmetered: the rows charged above.
        for (row, count) in t.facts.iter_mut().zip(counts) {
            row.holder |= count;
        }
        // The resources each task's `after` reads, each body walked once.
        self.meter.charge(t.resources.len());
        let mut scheduled = vec![false; t.resources.len()];
        for task in self.m().each(t.tasks.iter()) {
            let Schedule::AfterMoment(code) = task.schedule else { continue };
            let body = t.body(code).unwrap_or(&[]);
            self.meter.charge(body.len());
            for instr in body {
                if let Instr::Resource(resource) = instr
                    && let Some(read) = scheduled.get_mut(resource.index())
                {
                    *read = true;
                }
            }
        }
        let moment = |ty| match t.type_kind(ty) {
            Some(TypeKind::Moment) => true,
            Some(TypeKind::Optional(inner)) => matches!(t.type_kind(*inner), Some(TypeKind::Moment)),
            _ => false,
        };
        let marks: Vec<bool> = self
            .m()
            .each(t.resources.iter().zip(&scheduled))
            .map(|(row, read)| row.from == Place::Client && !(*read && moment(row.ty)))
            .collect();
        // unmetered: the rows the walk above charged.
        for (row, holder) in t.resources.iter_mut().zip(marks) {
            row.holder = holder;
        }
    }

    /// Populate each entry's `wait_reads` (`UNIV-6488`): the sorted,
    /// deduplicated `Place::Client` reads transitively referenced by the
    /// entry's `if_` condition and `action` body, excluding reads whose
    /// `when` guard transitively reads mutable state (`Slot` or `Mutation*`).
    pub(super) fn populate_entry_wait_reads(&self, t: &mut Tables) {
        if t.entries.is_empty() || t.reads.is_empty() {
            return;
        }
        let read_count = t.reads.len();
        let derive_count = t.derives.len();

        // Precompute whether each read's `when` condition transitively reads
        // mutable state (a root slot or mutation).
        self.meter.charge(read_count);
        let mut when_mutable = vec![false; read_count]; // unmetered: charged above
        for (idx, row) in self.m().each(&t.reads).enumerate() {
            let Some(when_code) = row.when else { continue };
            self.meter.charge(derive_count.saturating_add(read_count.saturating_mul(2)));
            let mut seen_derives = vec![false; derive_count]; // unmetered: charged above
            let mut seen_reads = vec![false; read_count]; // unmetered: charged above
            let mut stack: Vec<primer_plan::Code> = vec![when_code];
            let mut is_mutable = false;
            while let Some(code) = stack.pop() { // unmetered: bounded by derive_count + 2 * read_count, each body charged below
                let body = t.body(code).unwrap_or(&[]);
                self.meter.charge(body.len());
                for instr in body {
                    match *instr {
                        Instr::Slot(_)
                        | Instr::Mutation(_)
                        | Instr::MutationPending(_)
                        | Instr::MutationFailed(_)
                        | Instr::MutationFailure { .. } => {
                            is_mutable = true;
                            break;
                        }
                        Instr::Derive(d) => {
                            if let Some(seen) = seen_derives.get_mut(d.index())
                                && !*seen
                            {
                                *seen = true;
                                if let Some(row) = t.derives.get(d.index()) {
                                    stack.push(row.body);
                                }
                            }
                        }
                        Instr::ReadValue(r)
                        | Instr::ReadPending(r)
                        | Instr::ReadFailed(r)
                        | Instr::ReadFailure { read: r, .. }
                        | Instr::ReadCurrent(r) => {
                            if let Some(seen) = seen_reads.get_mut(r.index())
                                && !*seen
                            {
                                *seen = true;
                                if let Some(rrow) = t.reads.get(r.index()) {
                                    stack.push(rrow.arguments);
                                    if let Some(w) = rrow.when {
                                        stack.push(w);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if is_mutable {
                    break;
                }
            }
            if let Some(slot) = when_mutable.get_mut(idx) {
                *slot = is_mutable;
            }
        }

        // For each entry, walk `if_` and `action.body` transitively.
        let entry_count = t.entries.len();
        self.meter.charge(entry_count);
        let mut per_entry: Vec<Vec<primer_plan::ReadId>> = Vec::with_capacity(entry_count); // unmetered: charged above
        for entry in self.m().each(&t.entries) {
            let mut stack: Vec<primer_plan::Code> = Vec::new();
            if let Some(cond) = entry.if_ {
                stack.push(cond);
            }
            if let Some(action) = t.actions.get(entry.action.index()) {
                stack.push(action.body);
            }
            self.meter.charge(derive_count.saturating_add(read_count.saturating_mul(2)));
            let mut seen_derives = vec![false; derive_count]; // unmetered: charged above
            let mut seen_reads = vec![false; read_count]; // unmetered: charged above
            let mut client_reads: Vec<primer_plan::ReadId> = Vec::new();

            while let Some(code) = stack.pop() { // unmetered: bounded by derive_count + 2 * read_count, each body charged below
                let body = t.body(code).unwrap_or(&[]);
                self.meter.charge(body.len());
                for instr in body {
                    match *instr {
                        Instr::Derive(d) => {
                            if let Some(seen) = seen_derives.get_mut(d.index())
                                && !*seen
                            {
                                *seen = true;
                                if let Some(row) = t.derives.get(d.index()) {
                                    stack.push(row.body);
                                }
                            }
                        }
                        Instr::ReadValue(r)
                        | Instr::ReadPending(r)
                        | Instr::ReadFailed(r)
                        | Instr::ReadFailure { read: r, .. }
                        | Instr::ReadCurrent(r) => {
                            if let Some(seen) = seen_reads.get_mut(r.index())
                                && !*seen
                            {
                                *seen = true;
                                if let Some(rrow) = t.reads.get(r.index()) {
                                    let gated = when_mutable.get(r.index()).copied().unwrap_or(false);
                                    let is_client = t.externs.get(rrow.source.index()).is_some_and(|e| e.place == Place::Client);
                                    if is_client && !gated {
                                        client_reads.push(r);
                                    }
                                    if !gated {
                                        stack.push(rrow.arguments);
                                        if let Some(w) = rrow.when {
                                            stack.push(w);
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.meter.charge(client_reads.len().saturating_mul(usize::try_from(client_reads.len().checked_ilog2().unwrap_or(0)).unwrap_or(0).saturating_add(1)));
            client_reads.sort_unstable(); // unmetered: charged above
            client_reads.dedup();
            per_entry.push(client_reads);
        }

        // Write into `t.entry_wait_reads` and attach spans to `t.entries`.
        for (entry_idx, (entry, reads)) in t.entries.iter_mut().zip(per_entry).enumerate() { // unmetered: bounded by entry_count charged above
            if reads.is_empty() {
                entry.wait_reads = primer_plan::Rows::empty();
                continue;
            }
            let Ok(entry_id) = u32::try_from(entry_idx).map(primer_plan::EntryId) else {
                continue;
            };
            let start = t.entry_wait_reads.len();
            for read in self.m().each(&reads) {
                t.entry_wait_reads.push(primer_plan::EntryWaitReadRow { entry: entry_id, read: *read });
            }
            let count = t.entry_wait_reads.len().saturating_sub(start);
            if let (Ok(start), Ok(count)) = (u32::try_from(start), u32::try_from(count)) {
                entry.wait_reads = primer_plan::Rows::new(start, count);
            }
        }
    }

    /// What `asked` is, its name in the plan, and the side that answers
    /// it: the one function that decides each. Writing the name of a call
    /// is charged as [`Emit::print`] charges.
    fn identity(&self, asked: &Asked) -> (Identity, String, Side) {
        let program = self.program;
        match asked {
            Asked::Resource(resource) => {
                let declared = program.resources.get(*resource);
                let name = declared.map_or(words::REST, |declared| declared.name.text.as_str()).to_string();
                (Identity::Resource(*resource), name, declared.map_or(Side::Client, |declared| declared.from))
            }
            Asked::Count { read } => {
                let (name, structure) = match self.count_read(*read) {
                    Some((declared, read)) => {
                        let mut name = String::new();
                        self.call_text_of(&mut name, &declared.name.text, &declared.parameters, &read.arguments, self.root_index());
                        (name, self.count_structure(read.source.0, declared.parameters.len(), &read.arguments))
                    }
                    None => (String::new(), self.count_structure(usize::MAX, 0, &[])),
                };
                self.meter.charge(name.len().saturating_add(structure.len()));
                (Identity::Count(structure), name, Side::Server)
            }
            Asked::Next(time) => {
                let name = format!("{} {:02}{}{:02}", words::NEXT, time.hour, words::CLOCK_MARK, time.minute);
                (Identity::Next(time.hour, time.minute), name, Side::Client)
            }
        }
    }

    /// Where an identity is declared, for a message.
    fn declared_at(&self, identity: &Identity) -> String {
        let program = self.program;
        let path = |file: crate::checked::FileId| program.files.get(file.0).map_or(words::REST, |file| file.path.as_str());
        match identity {
            Identity::Resource(resource) => program.resources.get(*resource).map_or_else(String::new, |declared| {
                format!("the resource `{}` declared in `{}`", declared.name.text, path(declared.file))
            }),
            Identity::Count(_) => format!("a read of `{}` of `{}`", crate::library::COUNT.1, crate::library::COUNT.0),
            Identity::Next(..) => "the time of day on the person's clock".to_string(),
        }
    }

    /// The root's read at `read` with the source it reads, when it is a
    /// count.
    fn count_read(&self, read: usize) -> Option<(&'p crate::checked::ExternDecl, &'p crate::checked::ReadDecl)> {
        let program = self.program;
        let read = program.components.get(program.root.0)?.reads.get(read).filter(|read| read.count)?;
        Some((program.externs.get(read.source.0)?, read))
    }

    /// The row the host answers `asked` in, of type `ty`, made the first
    /// time it is read. One identity is one row of one type: each is read
    /// as its declaration's type. Its name is one row's: a second identity
    /// with the same name, another declaration of the same name in another
    /// file, is refused where it is first read (`host.one_name`), never
    /// merged and never renamed.
    ///
    /// PROVISIONAL, UNIV-6445: what the server works out is a fact, which
    /// holds the empty value of its type ([`Emit::empty_value`]) until the
    /// server hands it in. What the client is asked is a resource whose
    /// value the host sets, read as its value or, until it is ready, the
    /// empty value of its type (the language's rule for a plain read).
    pub(super) fn host(&mut self, asked: &Asked, ty: &Ty) -> Result<Host, Stop> {
        let (identity, name, side) = self.identity(asked);
        let key = match &identity {
            Identity::Count(structure) => structure.len(),
            Identity::Resource(_) | Identity::Next(..) => 1,
        };
        self.meter.charge(find(self.hosts.rows.len(), key).saturating_add(find(self.hosts.names.len(), name.len())));
        if let Some((made, row)) = self.hosts.rows.get(&identity) {
            if made == ty {
                return Ok(*row);
            }
            return Err(self.fault("one row of the host's read as two types"));
        }
        if let Some(other) = self.hosts.names.get(&name) {
            let message = format!(
                "the host would answer `{name}` for both {} and {}, and it answers one name with one value: rename one of them",
                self.declared_at(other),
                self.declared_at(&identity)
            );
            return Err(self.refuse_here(ids::HOST_ONE_NAME, message, ids::HOST_ONE_NAME.remedy()));
        }
        let plan_ty = self.ty(ty)?;
        let row = match side {
            Side::Server => {
                let start = self.empty_value(ty)?;
                let call = self.lifted(asked)?;
                self.names(&[name.as_str()]);
                let fact = self.b.fact(&name, plan_ty, start);
                if let Some(call) = call {
                    let mut names = vec![call.library, call.function];
                    names.extend(self.m().each(&call.params).map(|(name, _)| *name));
                    self.names(&names);
                    self.shape_row_made();
                    self.b.fact_call(fact, call.library, call.function, &call.params, &call.arguments);
                }
                Host::Fact(fact)
            }
            Side::Client | Side::Web => {
                self.names(&[name.as_str()]);
                Host::Resource(self.b.resource(&name, plan_ty, place_of(side), true))
            }
        };
        // The name and the identity are each kept once more.
        self.meter.charge(name.len().saturating_mul(2));
        self.hosts.rows.insert(identity.clone(), (ty.clone(), row));
        self.hosts.names.insert(name, identity);
        Ok(row)
    }

    /// What a count asks, for the fact that answers it
    /// ([`primer_plan::FactCall`]): the path of the library that declares the
    /// source, its name, its parameters, and what the read gives each, by
    /// position. `None` for anything that is not a count.
    ///
    /// A parameter of type `T?` the call leaves out, or gives `none`, is
    /// given `none`, and one it gives a value is given that value as a `T`:
    /// `resource closed = count("offer_closed", within=7d)` gives
    /// `"offer_closed"` and `7d`. What a host is asked is fixed when the
    /// plan is made: a value the plan cannot hold as a constant (an `if`,
    /// a call of a function) is refused with
    /// `fact.history_args` where it is written.
    fn lifted(&mut self, asked: &Asked) -> Result<Option<Lifted<'p>>, Stop> {
        let program = self.program;
        let (file, name, parameters, arguments, component) = match asked {
            Asked::Count { read } => {
                let Some((declared, read)) = self.count_read(*read) else {
                    return Err(self.fault("a count the root does not read"));
                };
                (declared.file, declared.name.text.as_str(), declared.parameters.as_slice(), read.arguments.as_slice(), self.root_index())
            }
            Asked::Resource(_) | Asked::Next(_) => return Ok(None),
        };
        let Some(file) = program.files.get(file.0) else {
            return Err(self.fault("a source declared in a file the program does not hold"));
        };
        // The first argument for each parameter, as the checker reads them.
        let mut by_parameter: Vec<Option<&'p Argument>> = Vec::new();
        for _ in self.m().each(0..parameters.len()) {
            by_parameter.push(None);
        }
        for argument in self.m().each(arguments) {
            let To::Parameter(at) = argument.to;
            if let Some(slot @ None) = by_parameter.get_mut(at) {
                *slot = Some(argument);
            }
        }
        let mut params = Vec::new();
        let mut values = Vec::new();
        for (parameter, given) in self.m().each(parameters.iter().zip(by_parameter)) {
            let want = parameter.ty.clone();
            params.push((parameter.name.text.as_str(), self.ty(&want)?));
            let Some(given) = given else {
                values.push(Value::None);
                continue;
            };
            let at = self.at;
            self.at = (at.0, given.value.span);
            let value = match self.fixed(&given.value, &want) {
                // A value for a `T?` is held as the `T`.
                Ok(Some(Value::Some(ref inner))) if matches!(want, Ty::Optional(_)) => Ok(Value::clone(inner)),
                Ok(Some(value)) => Ok(value),
                Ok(None) => {
                    let mut written = String::new();
                    self.print(&mut written, &given.value, component);
                    let message = "a host is asked this call before the step runs, so what it is handed is fixed when the program is compiled, and this is worked out".to_string();
                    let fix = Remedy::written(Written::HostAskedWritten, format!("Write the literal or enum value itself in this call, in place of `{written}`."));
                    Err(self.refuse_here(ids::FACT_HISTORY_ARGS, message, fix))
                }
                Err(stop) => Err(stop),
            };
            self.at = at;
            values.push(value?);
        }
        Ok(Some(Lifted { library: file.path.as_str(), function: name, params, arguments: values }))
    }

    /// The row the host answers `asked` in, which a test gives a value:
    /// one the program made, never a new one. One the program never reads
    /// is refused (`test.not_answered`), and one it reads as another type
    /// (`type.mismatch`).
    pub(super) fn answered(&mut self, asked: &Asked, ty: &Ty) -> Result<Host, Stop> {
        let (identity, name, _) = self.identity(asked);
        let key = match &identity {
            Identity::Count(structure) => structure.len(),
            Identity::Resource(_) | Identity::Next(..) => 1,
        };
        self.meter.charge(find(self.hosts.rows.len(), key));
        match self.hosts.rows.get(&identity) {
            Some((made, row)) if made == ty => Ok(*row),
            Some((made, _)) => {
                let (made, given) = (self.show(made), self.show(ty));
                let (a_made, a_given) = (crate::check::article(&made), crate::check::article(&given));
                let message = format!("the program reads `{name}` as {a_made} `{made}`, and this gives {a_given} `{given}`");
                let fix = Remedy::written(Written::AnswerType, format!("Give `{name}` {a_made} `{made}` here, the type the program reads it as."));
                Err(self.refuse_here(ids::TYPE_MISMATCH, message, fix))
            }
            None => {
                let message = format!("the program never reads `{name}`, so nothing reads what this answers");
                Err(self.refuse_here(ids::TEST_NOT_ANSWERED, message, ids::TEST_NOT_ANSWERED.remedy()))
            }
        }
    }

    /// Reads what the host answers for `asked`, a value of type `ty`.
    pub(super) fn host_read(&mut self, code: &mut Code<'p>, asked: Asked, ty: &Ty) -> Gen {
        match self.host(&asked, ty)? {
            Host::Fact(fact) => code.of(primer_plan::Instr::Fact(fact), ty),
            Host::Resource(resource) => {
                let empty = self.empty_value(ty)?;
                let ready = code.label();
                // The machine gives the host's value inside a `some` of its
                // own, a level the type does not hold.
                let program = self.program;
                let holds = match asked {
                    Asked::Resource(at) => Holds::Resource(program.resources.get(at).map_or(words::REST, |declared| declared.name.text.as_str())),
                    // A count is the server's fact, never a resource the
                    // host sets; named by its source for a fault's sake.
                    Asked::Count { read } => Holds::Resource(self.count_read(read).map_or(words::REST, |(declared, _)| declared.name.text.as_str())),
                    Asked::Next(_) => Holds::Resource(words::NEXT),
                };
                code.of_held(primer_plan::Instr::Resource(resource), ty, holds);
                code.jump_if_none(ready);
                let end = code.label();
                code.jump(end);
                code.place(ready);
                code.constant(empty, ty);
                code.place(end);
            }
        }
        Ok(())
    }

    /// The moment `after(next 18:00, …)` runs at, which the client works
    /// out on the person's clock: a resource the host sets, named by its
    /// text, read as the `moment?` a task's schedule takes.
    pub(super) fn next_time(&mut self, code: &mut Code<'p>, time: TimeOfDay) -> Gen {
        match self.host(&Asked::Next(time), &Ty::Moment)? {
            Host::Resource(resource) => code.of(primer_plan::Instr::Resource(resource), &Ty::Moment),
            Host::Fact(_) => return Err(self.fault("the client's clock answered as a fact")),
        }
        Ok(())
    }

    /// The label a request that runs later gives the action made for it:
    /// the request as written, `exit`. It is a label, not what the
    /// action is: the action is found by its structure
    /// ([`Emit::request_structure`]), and two actions with one label are
    /// told apart where they are gathered.
    pub(super) fn request_name(&self, request: &Request) -> String {
        let mut out = String::new();
        match request {
            Request::Exit => out.push_str(words::EXIT),
        }
        self.meter.charge(scan(1, out.len()));
        out
    }

    /// Writes a call of a function as written: its parameters in order (by
    /// name once one is left out), each argument read in `component`'s
    /// code. Each argument is placed by what it fills in one
    /// pass, so this is linear in the call.
    pub(super) fn call_text(&self, out: &mut String, function: usize, arguments: &[Argument], component: Option<usize>) {
        let program = self.program;
        let Some(declared) = program.functions.get(function) else { return };
        self.call_text_of(out, &declared.name.text, &declared.parameters, arguments, component);
    }

    /// [`Self::call_text`] of a call of what is named `name`, with these
    /// parameters: a function, or the source a count reads, whose fact is
    /// named by its read's call as written, `count("offer_closed", 7d)`.
    pub(super) fn call_text_of(&self, out: &mut String, name: &str, parameters: &[crate::checked::FieldDecl], arguments: &[Argument], component: Option<usize>) {
        let mut by_parameter: Vec<Option<&Argument>> = Vec::new();
        for _ in self.m().each(0..parameters.len()) {
            by_parameter.push(None);
        }
        for argument in self.m().each(arguments) {
            let To::Parameter(at) = argument.to;
            // The first argument for each, as the checker reads them.
            if let Some(slot @ None) = by_parameter.get_mut(at) {
                *slot = Some(argument);
            }
        }
        out.push_str(name);
        out.push_str(words::OPEN);
        let mut first = true;
        let mut separate = |out: &mut String| {
            if !first {
                out.push_str(words::COMMA);
                out.push(' ');
            }
            first = false;
        };
        let mut gap = false;
        for (parameter, given) in self.m().each(parameters.iter().zip(&by_parameter)) {
            let Some(given) = given else {
                gap = true;
                continue;
            };
            separate(out);
            if gap {
                out.push_str(&parameter.name.text);
                out.push_str(words::EQUALS);
            }
            self.print(out, &given.value, component);
        }
        out.push_str(words::CLOSE);
    }

    /// Writes a value as source text, as the language writes it, every
    /// operator and condition in brackets so the text reads one way. The
    /// one place a name of what the host answers or of an action made for
    /// a request is written. `component` names the component whose members
    /// it may read.
    ///
    /// It recurses once for each node of the tree, which the reader bounds
    /// ([`crate::limits::MAX_DEPTH`]), and charges one unit a node, which
    /// pays for the names and marks it writes there (each bounded), and a
    /// unit a byte of each literal it writes.
    pub(super) fn print(&self, out: &mut String, expr: &Expr, component: Option<usize>) {
        if !self.meter.charge(1) {
            return;
        }
        let program = self.program;
        let members = component.and_then(|component| program.components.get(component));
        match &expr.kind {
            ExprKind::Number(number) => out.push_str(&number.to_string()),
            ExprKind::Boolean(value) => out.push_str(if *value { words::TRUE } else { words::FALSE }),
            ExprKind::Text(text) => {
                // A literal is the one leaf of unbounded size: its bytes
                // are charged as they are written.
                self.meter.charge(text.len());
                quote(out, text);
            }
            ExprKind::None => out.push_str(words::NONE),
            ExprKind::Duration(duration) => duration_text(out, duration),
            ExprKind::Template(parts) => {
                out.push(words::TEMPLATE);
                for part in self.m().each(parts) {
                    match part {
                        Part::Text(text) => {
                            self.meter.charge(text.len());
                            escape(out, text, words::TEMPLATE);
                        }
                        Part::Value(value) => {
                            out.push(words::TEMPLATE_VALUE);
                            out.push(words::TEMPLATE_VALUE_OPEN);
                            self.print(out, value, component);
                            out.push(words::TEMPLATE_VALUE_CLOSE);
                        }
                    }
                }
                out.push(words::TEMPLATE);
            }
            ExprKind::List(items) => {
                out.push_str(words::OPEN_LIST);
                self.print_all(out, items, component);
                out.push_str(words::CLOSE_LIST);
            }
            // An enum's value is written as it is read: quoted text.
            ExprKind::Read(Read::Value { of, value }) => match program.members(*of).get(*value) {
                Some(text) => {
                    self.meter.charge(text.len());
                    quote(out, text);
                }
                None => out.push_str(words::REST),
            },
            ExprKind::Read(read) => {
                let name = match read {
                    Read::Prop(index) => members.and_then(|c| c.props.get(*index)).map(|field| field.name.text.as_str()),
                    Read::State(index) => members.and_then(|c| c.states.get(*index)).map(|state| state.name.text.as_str()),
                    Read::Derive(index) => members.and_then(|c| c.derives.get(*index)).map(|derive| derive.name.text.as_str()),
                    Read::Fact(fact) => program.facts.get(fact.0).map(|fact| fact.name.text.as_str()),
                    Read::Resource(resource) => program.resources.get(resource.0).map(|resource| resource.name.text.as_str()),
                    Read::Value { .. } => None,
                    Read::AppOpen => Some("app.open"),
                    Read::Mutation(index) => members.and_then(|c| c.mutations.get(*index)).map(|mutation| mutation.name.text.as_str()),
                    Read::Asked(index) => members.and_then(|c| c.reads.get(*index)).map(|read| read.name.text.as_str()),
                    Read::Parameter(_) | Read::Let(_) | Read::Matched(_) => None,
                };
                match (name, read) {
                    (Some(name), _) => out.push_str(name),
                    // What a value receives has no name here: it is written
                    // by its position, `$0`.
                    (None, Read::Parameter(index) | Read::Let(index)) => {
                        out.push(words::TEMPLATE_VALUE);
                        out.push_str(&index.to_string());
                    }
                    // A member the component does not declare, which the
                    // checker never gives: written by its position, so
                    // nothing is left out even then.
                    (None, Read::Prop(index) | Read::State(index) | Read::Derive(index)) => {
                        out.push_str(words::REST);
                        out.push_str(&index.to_string());
                    }
                    (None, _) => out.push_str(words::REST),
                }
            }
            ExprKind::Field { of, field } => {
                self.print(out, of, component);
                out.push_str(words::DOT);
                match field {
                    Field::Shape { shape, index } => {
                        let name = program.shapes.get(shape.0).and_then(|shape| shape.fields.get(*index)).map_or(words::REST, |field| field.name.text.as_str());
                        out.push_str(name);
                    }
                    Field::Entry(entry) => out.push_str(match entry {
                        EntryField::Id => words::ENTRY_ID,
                        EntryField::Name => words::ENTRY_NAME,
                        EntryField::Params => words::ENTRY_PARAMS,
                        EntryField::Presented => words::ENTRY_PRESENTED,
                        EntryField::Param { name, .. } => name,
                    }),
                }
            }
            ExprKind::Index { of, index } => {
                self.print(out, of, component);
                out.push_str(words::OPEN_LIST);
                self.print(out, index, component);
                out.push_str(words::CLOSE_LIST);
            }
            // A value known not to be `none` is written as it is read.
            ExprKind::Unwrap(inner) | ExprKind::As(inner) => self.print(out, inner, component),
            ExprKind::Call(call) => match call {
                Call::Function { function, arguments, .. } => self.call_text(out, function.0, arguments, component),
                Call::Shape { shape, spread, fields } => {
                    let Some(declared) = program.shapes.get(shape.0) else { return };
                    out.push_str(&declared.name.text);
                    out.push_str(words::OPEN);
                    let mut wrote = false;
                    if let Some(base) = spread.as_deref() {
                        out.push_str(words::SPREAD);
                        self.print(out, base, component);
                        wrote = true;
                    }
                    for (field, value) in self.m().each(declared.fields.iter().zip(fields)) {
                        let crate::checked::ShapeField::Explicit(expr) = value else { continue };
                        if wrote {
                            out.push_str(words::COMMA);
                            out.push(' ');
                        }
                        out.push_str(&field.name.text);
                        out.push_str(words::EQUALS);
                        self.print(out, expr, component);
                        wrote = true;
                    }
                    out.push_str(words::CLOSE);
                }
                Call::TaggedVariant { of, variant, arguments } => {
                    let Some(declared) = program.tagged_enums.get(of.0) else { return };
                    let Some(vdecl) = declared.variants.get(*variant) else { return };
                    out.push_str(&declared.name.text);
                    out.push_str(words::DOT);
                    out.push_str(&vdecl.name.text);
                    if !arguments.is_empty() {
                        out.push_str(words::OPEN);
                        for (idx, arg) in self.m().each(arguments.iter().enumerate()) {
                            if idx > 0 {
                                out.push_str(words::COMMA);
                                out.push(' ');
                            }
                            self.print(out, arg, component);
                        }
                        out.push_str(words::CLOSE);
                    }
                }
                Call::Pending(mutation) | Call::Failed(mutation) | Call::Failure(mutation) => {
                    let word = match call {
                        Call::Pending(_) => words::PENDING,
                        Call::Failed(_) => words::FAILED,
                        _ => words::FAILURE,
                    };
                    out.push_str(word);
                    out.push_str(words::OPEN);
                    let root = program.components.get(program.root.0);
                    out.push_str(root.and_then(|root| root.mutations.get(*mutation)).map_or(words::REST, |held| held.name.text.as_str()));
                    out.push_str(words::CLOSE);
                }
                Call::ReadPending(read) | Call::ReadFailed(read) | Call::ReadFailure(read) | Call::Current(read) => {
                    let word = match call {
                        Call::ReadPending(_) => words::PENDING,
                        Call::ReadFailed(_) => words::FAILED,
                        Call::ReadFailure(_) => words::FAILURE,
                        _ => words::CURRENT,
                    };
                    out.push_str(word);
                    out.push_str(words::OPEN);
                    let root = program.components.get(program.root.0);
                    out.push_str(root.and_then(|root| root.reads.get(*read)).map_or(words::REST, |read| read.name.text.as_str()));
                    out.push_str(words::CLOSE);
                }
                Call::Since(of) => {
                    out.push_str(words::SINCE);
                    out.push_str(words::OPEN);
                    self.print(out, of, component);
                    out.push_str(words::CLOSE);
                }
                Call::Valid { of, .. } | Call::Problem { of, .. } => {
                    out.push_str(if matches!(call, Call::Valid { .. }) { words::VALID } else { words::PROBLEM });
                    out.push_str(words::OPEN);
                    self.print(out, of, component);
                    out.push_str(words::CLOSE);
                }
                Call::BuiltinParseDigits { text, width } => {
                    out.push_str(words::PARSE_DIGITS);
                    out.push_str(words::OPEN);
                    self.print(out, text, component);
                    out.push_str(", ");
                    self.print(out, width, component);
                    out.push_str(words::CLOSE);
                }
                Call::BuiltinParseInt(of) | Call::BuiltinParseNumber(of) => {
                    out.push_str(if matches!(call, Call::BuiltinParseInt(_)) { words::PARSE_INT } else { words::PARSE_NUMBER });
                    out.push_str(words::OPEN);
                    self.print(out, of, component);
                    out.push_str(words::CLOSE);
                }
                // What a host is asked never holds the router or app builtins.
                Call::Router(_)
                | Call::Env(_)
                | Call::HasSlot(_)
                | Call::BuiltinLength(_)
                | Call::BuiltinAbs(_)
                | Call::BuiltinMap { .. }
                | Call::BuiltinFilter { .. }
                | Call::BuiltinFind { .. }
                | Call::BuiltinAny { .. }
                | Call::BuiltinAll { .. }
                | Call::BuiltinCount { .. }
                | Call::BuiltinContains { .. }
                | Call::BuiltinRemove { .. }
                | Call::BuiltinAppend { .. }
                | Call::BuiltinToggle { .. }
                | Call::BuiltinRound { .. }
                | Call::BuiltinSum { .. }
                | Call::BuiltinSortBy { .. } => out.push_str(words::REST),
            },
            ExprKind::Not(inner) => {
                out.push_str(words::OPEN);
                out.push_str(words::NOT);
                out.push(' ');
                self.print(out, inner, component);
                out.push_str(words::CLOSE);
            }
            ExprKind::Negative(inner) => {
                out.push_str(words::MINUS);
                self.print(out, inner, component);
            }
            ExprKind::IsVariant { value, of, variant } => {
                out.push_str(words::OPEN);
                self.print(out, value, component);
                out.push(' ');
                out.push_str(words::IS);
                out.push(' ');
                if let Some(declared) = program.tagged_enums.get(of.0) {
                    out.push_str(&declared.name.text);
                    out.push_str(words::DOT);
                    if let Some(vdecl) = declared.variants.get(*variant) {
                        out.push_str(&vdecl.name.text);
                    }
                }
                out.push_str(words::CLOSE);
            }
            ExprKind::Binary { operator, left, right } => {
                out.push_str(words::OPEN);
                self.print(out, left, component);
                out.push(' ');
                out.push_str(words::spelled(*operator));
                out.push(' ');
                self.print(out, right, component);
                out.push_str(words::CLOSE);
            }
            ExprKind::Given { value, equal } => {
                let operator = if *equal { Operator::Equal } else { Operator::NotEqual };
                out.push_str(words::OPEN);
                self.print(out, value, component);
                out.push(' ');
                out.push_str(words::spelled(operator));
                out.push(' ');
                out.push_str(words::NONE);
                out.push_str(words::CLOSE);
            }
            ExprKind::If { condition, then, otherwise } => {
                out.push_str(words::OPEN);
                self.print(out, condition, component);
                for (mark, part) in [(words::OPTIONAL, then), (words::COLON, otherwise)] { // unmetered: two parts
                    out.push(' ');
                    out.push_str(mark);
                    out.push(' ');
                    self.print(out, part, component);
                }
                out.push_str(words::CLOSE);
            }
            // `match v { case none => a, case some(…) => b }`: the name a
            // case gives is read as `…`, as any name with none here is.
            ExprKind::Match { value, cases } => {
                out.push_str(words::MATCH);
                out.push(' ');
                self.print(out, value, component);
                out.push(' ');
                out.push_str(words::BRACE_OPEN);
                for (index, case) in self.m().each(cases.iter().enumerate()) {
                    if index > 0 {
                        out.push_str(words::COMMA);
                    }
                    out.push(' ');
                    out.push_str(words::CASE);
                    out.push(' ');
                    match &case.pattern {
                        Pattern::None | Pattern::NotGiven => out.push_str(words::NONE),
                        Pattern::Else => {
                            if matches!(value.ty, crate::checked::Ty::Optional(_)) {
                                out.push_str(words::SOME);
                                out.push_str(words::OPEN);
                                out.push_str(words::REST);
                                out.push_str(words::CLOSE);
                            } else {
                                out.push('_');
                            }
                        }
                        Pattern::Enum { of, values } => {
                            let members = self.program.members(*of);
                            for (vi, &v) in self.m().each(values.iter().enumerate()) {
                                if vi > 0 {
                                    out.push_str(words::COMMA);
                                    out.push(' ');
                                }
                                let shown = members.get(v).and_then(|m| words::quoted(m)).unwrap_or_else(|| words::REST.to_string());
                                out.push_str(&shown);
                            }
                        }
                        Pattern::TaggedVariant { of, alts } => {
                            let variants = self.program.tagged_enums.get(of.0).map(|e| e.variants.as_slice()).unwrap_or(&[]);
                            for (ai, alt) in self.m().each(alts.iter().enumerate()) {
                                if ai > 0 {
                                    out.push_str(words::COMMA);
                                    out.push(' ');
                                }
                                if let Some(v) = variants.get(alt.variant) {
                                    out.push_str(&v.name.text);
                                    if !v.fields.is_empty() {
                                        out.push_str(words::OPEN);
                                        out.push_str(words::REST);
                                        out.push_str(words::CLOSE);
                                    }
                                } else {
                                    out.push_str(words::REST);
                                }
                            }
                        }
                        Pattern::Text(values) => {
                            for (vi, v) in self.m().each(values.iter().enumerate()) {
                                if vi > 0 {
                                    out.push_str(words::COMMA);
                                    out.push(' ');
                                }
                                let shown = words::quoted(v).unwrap_or_else(|| words::REST.to_string());
                                out.push_str(&shown);
                            }
                        }
                        Pattern::Number(values) => {
                            for (vi, &v) in self.m().each(values.iter().enumerate()) {
                                if vi > 0 {
                                    out.push_str(words::COMMA);
                                    out.push(' ');
                                }
                                let canonical = if v == 0.0 { 0.0 } else { v };
                                out.push_str(&canonical.to_string());
                            }
                        }
                    }
                    out.push(' ');
                    out.push_str(words::LAMBDA);
                    out.push(' ');
                    self.print(out, &case.value, component);
                }
                out.push(' ');
                out.push_str(words::BRACE_CLOSE);
            }
            ExprKind::Refused => out.push_str(words::REST),
        }
    }

    fn print_all(&self, out: &mut String, items: &[Expr], component: Option<usize>) {
        for (index, item) in self.m().each(items.iter().enumerate()) {
            if index > 0 {
                out.push_str(words::COMMA);
                out.push(' ');
            }
            self.print(out, item, component);
        }
    }
}

fn duration_text(out: &mut String, duration: &Duration) {
    out.push_str(&duration.count.to_string());
    let unit = words::UNITS.iter().find(|(_, unit)| *unit == duration.unit).map_or(words::REST, |(text, _)| text); // unmetered: the units, a fixed table
    out.push_str(unit);
}

/// Text in quotes, each mark that needs one escaped as the reader reads it.
fn quote(out: &mut String, text: &str) {
    out.push(words::QUOTE);
    escape(out, text, words::QUOTE);
    out.push(words::QUOTE);
}

/// Text inside the marks `close` ends, escaped where the reader needs it:
/// an escape mark, a new line and `close` itself, and in a template the
/// mark that starts a value. Nothing else is escaped, so the text is
/// written as an author writes it: `"$purchase_completed"`.
fn escape(out: &mut String, text: &str, close: char) {
    for c in text.chars() { // unmetered: the text, charged by its length where `print` writes it
        let needs = c == words::ESCAPE || c == '\n' || c == close || (close == words::TEMPLATE && c == words::TEMPLATE_VALUE);
        let escaped = if needs { words::ESCAPES.iter().find(|(_, read)| *read == c) } else { None }; // unmetered: the escapes, a fixed table
        match escaped {
            Some((written, _)) => {
                out.push(words::ESCAPE);
                out.push(*written);
            }
            None => out.push(c),
        }
    }
}
