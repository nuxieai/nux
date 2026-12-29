import NuxMachine.Begin

/-!
The properties of section 12 of the machine document.

Two hold by construction: `step` is a total Lean function (no `partial`, the
evaluator spends fuel taken from the code's length), so a step always ends,
and the same inputs give the same outputs.

Proved here: an event that fails the check in step 1 returns the record
unchanged with no effects (`step1_unchanged`), and from it the envelope's
cases and the late and repeated events.

Also proved, from the first: an event whose `now` is earlier than the
record's last step, a `wake` for a moment the record did not ask for last,
and a `known` before the record has started change nothing.

Also proved, in a plan with a router: `open` keeps the ids rising and uses
no id given out before again (`Router.open_ids_rise`, over the ids it
keeps and the ones it adds). And a `closed` on an entry whose row no
swipe closes, or on one not on the stack, changes nothing
(`router_closed_not_swipable_unchanged`); step 1 finds one only as a cut at
an entry a swipe closes (`router_closed_found`); and that cut leaves
exactly the entries beneath it and runs no action (`router_closed_cuts`).

Also proved, for an opened link's address (`navigate`): one from the
server, for a record that has not started, in a plan whose root does not
hear it, for an address that gives no location, or on a line spent in this
record changes nothing (`navigate_from_server_unchanged`,
`navigate_before_start_unchanged`, `navigate_unheard_unchanged`,
`navigate_unmatched_unchanged`, `navigate_spent_unchanged`); step 1 finds
one only for an address the plan takes (`navigate_found_takes`, the C
call `navigate_would`'s answer); a taken address on a client's started
record whose line is not spent is found as its line's action with the
location matched (`navigate_taken_found`); and what is found runs that
action with the location, skipping run or owe (`navigate_runs`).

Also proved: a client's copy that has ended its Client Experience always
says so (`client_ends`). After a client step that passed the check, of a
record that has not ended, with nothing presented, nothing awaited,
nothing owed and no task due, the last effect is `hand over`. On the
server, a record that has not ended and owes something is always offered
(`server_offers_owed`), and a client's copy with a send out never says it
ended (`unanswered_stays`). And on the server no effect is a `present` or a
call to a `client` declaration, whatever the record says
(`server_never_presents`).

Also proved, for `begin` and `goal` (section 6): a `begin` that declines
leaves the host's counts as they were (`begin_declined_unchanged`), and a
goal window is counted at most once: a counted window is never met again
(`counted_never_met`), and one met comes back counted (`met_is_counted`).

Stated and not yet proved, as propositions rather than theorems:
`stepKeepsLoading`, which reads each task through `taskHolds`;
`idsNeverReturn`, an id below the router's next id that is not on the
stack is on no later stack;
`taskPassNeverRefires`, a pass over the tasks never fires one already fired
in the step, from which a task fires at most once in a step (each firing
pass adds its task to the list); and `taskWakeIsLater`, the wake a step's
schedule works out is later than its `now`, so two tasks that switch each
other on cannot hold the host at one moment, and a due task asks for none
of its own.
-/

namespace NuxMachine

/-- Step 1: an event that fails the check returns the record unchanged with
no effects. -/
theorem step1_unchanged (p : Plan) (r : Record) (e : Event) (h : check p r e = none) :
    step p r e = (r, []) := by
  simp [step, h]

/-- An event for another plan changes nothing. -/
theorem other_plan_unchanged (p : Plan) (r : Record) (e : Event) (h : e.plan ≠ p.name) :
    step p r e = (r, []) :=
  step1_unchanged p r e (by simp [check, h])

/-- An event for another generation of the record changes nothing. -/
theorem other_generation_unchanged (p : Plan) (r : Record) (e : Event)
    (h : e.generation ≠ r.generation) : step p r e = (r, []) :=
  step1_unchanged p r e (by simp [check, h])

/-- Any event after the record has ended changes nothing. -/
theorem ended_unchanged (p : Plan) (r : Record) (e : Event) (h : r.ended.isSome) :
    step p r e = (r, []) :=
  step1_unchanged p r e (by simp [check, h])

/-- A second `start`, for a record an entry has already started, changes
nothing. -/
theorem repeated_start_unchanged (p : Plan) (r : Record) (e : Event) (entry : Nat)
    (fields : List Value) (hk : e.kind = .start entry fields) (h : r.entry.isSome) :
    step p r e = (r, []) := by
  apply step1_unchanged
  obtain ⟨started, hs⟩ := Option.isSome_iff_exists.mp h
  unfold check
  split
  · rfl
  · simp [hk, hs, guard]

/-- A late `scene` or `closed`, for an instance no longer presented, changes
nothing. -/
theorem late_closed_unchanged (p : Plan) (r : Record) (e : Event) (inst : Nat)
    (hk : e.kind = .closed inst) (h : ∀ q ∈ r.stack p, q.inst ≠ inst) :
    step p r e = (r, []) := by
  apply step1_unchanged
  unfold check
  split
  · rfl
  · cases hr : p.router with
    | none =>
      have gone : r.presented.findIdx? (·.inst == inst) = none := by
        rw [List.findIdx?_eq_none_iff]
        intro q hq
        simpa using h q (by simpa [Record.stack, Record.stackAt, hr] using hq)
      simp [hk, gone]
    | some slot =>
      have gone : (r.stack p).find? (·.inst == inst) = none := by
        rw [List.find?_eq_none]
        intro q hq
        simpa using h q hq
      simp [hk, gone]

theorem late_scene_unchanged (p : Plan) (r : Record) (e : Event) (inst : Nat) (heard : String)
    (values : List Value) (does : SceneDoes) (hk : e.kind = .scene inst heard values does)
    (h : ∀ q ∈ r.stack p, q.inst ≠ inst) : step p r e = (r, []) := by
  have gone : (r.stack p).find? (·.inst == inst) = none := by
    rw [List.find?_eq_none]
    intro q hq
    simpa using h q hq
  apply step1_unchanged
  unfold check
  split
  · rfl
  · simp [hk, gone]

/-- In a plan with a router, a `closed` for an instance that is not on the
stack, or whose row no swipe closes (a cover, any row whose swipe is
`none`, a sheet that says nothing), changes nothing. -/
theorem router_closed_not_swipable_unchanged (p : Plan) (r : Record) (e : Event) (inst : Nat)
    (hk : e.kind = .closed inst) (hr : p.router.isSome = true)
    (h : ∀ q ∈ r.stack p, q.inst = inst → p.closes q.route = false) :
    step p r e = (r, []) := by
  obtain ⟨slot, hs⟩ := Option.isSome_iff_exists.mp hr
  apply step1_unchanged
  unfold check
  split
  · rfl
  · cases hf : (r.stack p).find? (·.inst == inst) with
    | none => simp [hk, hs, hf]
    | some q =>
      have hq : p.closes q.route = false :=
        h q (List.mem_of_find?_eq_some hf) (by simpa using List.find?_some hf)
      simp [hk, hs, hf, hq, guard]

/-- In a plan with a router, step 1 finds a `closed` only for an entry on
the stack whose row a swipe closes, and finds it as a cut at that entry. -/
theorem router_closed_found (p : Plan) (r : Record) (e : Event) (inst : Nat) (found : Found)
    (hk : e.kind = .closed inst) (hr : p.router.isSome = true) (hc : check p r e = some found) :
    found = .cut inst ∧ ∃ q ∈ r.stack p, q.inst = inst ∧ p.closes q.route = true := by
  obtain ⟨slot, hs⟩ := Option.isSome_iff_exists.mp hr
  unfold check at hc
  split at hc
  · contradiction
  · cases hf : (r.stack p).find? (·.inst == inst) with
    | none => simp [hk, hs, hf] at hc
    | some q =>
      cases hq : p.closes q.route
      · cases hside : e.side <;> simp [hk, hs, hf, hq, guard, hside, failure] at hc
      · have hfound : found = .cut inst := by
          cases hside : e.side <;> simp [hk, hs, hf, hq, guard, hside, failure] at hc <;> exact hc.symm
        exact ⟨hfound, q, List.mem_of_find?_eq_some hf, by simpa using List.find?_some hf, hq⟩

/-- A `navigate` that `checkNavigate` finds nothing for fails step 1. -/
theorem navigate_check_none (p : Plan) (r : Record) (e : Event) (address : String)
    (hk : e.kind = .navigate address) (h : checkNavigate p r e.side address = none) : check p r e = none := by
  unfold check
  split
  · rfl
  · simp only [hk]
    exact h

/-- What step 1 finds for a `navigate` is what `checkNavigate` finds. -/
theorem navigate_check_some (p : Plan) (r : Record) (e : Event) (address : String) (found : Found)
    (hk : e.kind = .navigate address) (h : check p r e = some found) :
    checkNavigate p r e.side address = some found := by
  unfold check at h
  split at h
  · contradiction
  · simpa only [hk] using h

/-- An address from the server changes nothing: only a client hands one. -/
theorem navigate_from_server_unchanged (p : Plan) (r : Record) (e : Event) (address : String)
    (hk : e.kind = .navigate address) (hs : e.side = .server) : step p r e = (r, []) := by
  apply step1_unchanged p r e (navigate_check_none p r e address hk _)
  unfold checkNavigate
  split <;> simp_all

/-- An address for a record no entry has started changes nothing. -/
theorem navigate_before_start_unchanged (p : Plan) (r : Record) (e : Event) (address : String)
    (hk : e.kind = .navigate address) (he : r.entry = none) : step p r e = (r, []) := by
  apply step1_unchanged p r e (navigate_check_none p r e address hk _)
  unfold checkNavigate
  split <;> simp_all

/-- An address in a plan whose root has no `on navigate` changes nothing. -/
theorem navigate_unheard_unchanged (p : Plan) (r : Record) (e : Event) (address : String)
    (hk : e.kind = .navigate address) (hn : p.navigate = none) : step p r e = (r, []) := by
  apply step1_unchanged p r e (navigate_check_none p r e address hk _)
  unfold checkNavigate
  split <;> simp_all

/-- `checkNavigate` finds nothing for an address that gives no location. -/
theorem checkNavigate_unmatched (p : Plan) (r : Record) (side : Side) (address : String)
    (hm : Address.matched? p address = none) : checkNavigate p r side address = none := by
  unfold checkNavigate
  repeat' split
  all_goals simp_all

/-- An address that gives no location (no row's path matches it and there
is no `notfound` row, or a segment does not decode) changes nothing. -/
theorem navigate_unmatched_unchanged (p : Plan) (r : Record) (e : Event) (address : String)
    (hk : e.kind = .navigate address) (hm : Address.matched? p address = none) : step p r e = (r, []) :=
  step1_unchanged p r e (navigate_check_none p r e address hk (checkNavigate_unmatched p r e.side address hm))

/-- An address on a line that may start only once, or once in a span, and
started this very record changes nothing: the line is spent here. -/
theorem navigate_spent_unchanged (p : Plan) (r : Record) (e : Event) (address : String) (entry : Nat)
    (row : EntryRow) (hk : e.kind = .navigate address) (hn : p.navigate = some entry)
    (hr : p.entries[entry]? = some row) (he : r.entry = some entry)
    (hf : row.frequency.isAlways = false) : step p r e = (r, []) := by
  apply step1_unchanged p r e (navigate_check_none p r e address hk _)
  unfold checkNavigate
  repeat' split
  all_goals simp_all

/-- Step 1 finds a `navigate` only for an address the plan takes
(`Address.takes`, what `navigate_would` answers). -/
theorem navigate_found_takes (p : Plan) (r : Record) (e : Event) (address : String) (found : Found)
    (hk : e.kind = .navigate address) (hc : check p r e = some found) : Address.takes p address = true := by
  have h := navigate_check_some p r e address found hk hc
  unfold Address.takes
  cases hn : p.navigate with
  | none =>
    have hnone : checkNavigate p r e.side address = none := by
      unfold checkNavigate
      split <;> simp_all
    simp_all
  | some entry =>
    cases hm : Address.matched? p address with
    | none => simp_all [checkNavigate_unmatched]
    | some _ => simp

/-- A taken address on a client's started record, in a plan with a router,
whose `on navigate` line is not spent here (the record was not started by
it, or it may start any number of times), is found as that line's action
with the location the address matched. -/
theorem navigate_taken_found (p : Plan) (r : Record) (e : Event) (address : String) (entry : Nat)
    (row : EntryRow) (route : Nat) (params : List Value) (query : String)
    (hs : e.side = .client) (he : r.entry.isSome = true)
    (hrt : p.router.isSome = true) (hn : p.navigate = some entry) (hr : p.entries[entry]? = some row)
    (hspent : r.entry ≠ some entry ∨ row.frequency.isAlways = true)
    (hm : Address.matched? p address = some (route, params, query)) :
    checkNavigate p r e.side address = some (.navigate row.action (Router.location route params query)) := by
  obtain ⟨started, hst⟩ := Option.isSome_iff_exists.mp he
  obtain ⟨slot, hslot⟩ := Option.isSome_iff_exists.mp hrt
  simp only [checkNavigate, hs, hst, hslot, hn, hr]
  rcases hspent with h | h <;> simp_all

/-- What step 1 finds for an address runs its line's action with the
location, as a press runs a handler's: it skips run or owe. -/
theorem navigate_runs {side : Side} (p : Plan) (s : Stepping side) (action : Nat) (location : Value)
    (values : List Value) :
    Stepping.eventAction p s (.navigate action location) values = Stepping.runAction p s action (.values [location]) :=
  rfl

/-- `Router.cut` keeps the entries below the first with that id. -/
theorem Router.entries_cut (v : Value) (inst : Nat) :
    Router.entries (Router.cut v inst) = (Router.entries v).takeWhile (·.1 != inst) := by
  unfold Router.cut
  split
  · rename_i values next
    simp only [Router.entries, Router.parts]
    cases hw : Router.whole next with
    | none => simp
    | some n =>
      simp only [Option.map_some]
      induction values with
      | nil => simp
      | cons v vs ih =>
        cases he : Router.entry v with
        | none => simp [he, ih]
        | some x =>
          obtain ⟨id, route, params⟩ := x
          by_cases hi : id = inst <;> simp [he, hi, ih]
  · rename_i other hother
    simp only [Router.entries, Router.parts]
    first
      | simp
      | (split <;> simp_all)

/-- Working the derives out again changes no slot. -/
theorem recompute_slots {p : Plan} {env : Env} {st st' : State} {stamp : Bool}
    (h : recompute p env st stamp = .ok st') : st'.slots = st.slots := by
  unfold recompute at h
  simp only [bind, Except.bind] at h
  split at h
  · contradiction
  · simp only [pure, Except.pure, Except.ok.injEq] at h
    rw [← h]

/-- An exit check that does not end the record leaves the step as it was. -/
theorem Stepping.exitNow_kept {side : Side} {p : Plan} {s s' : Stepping side}
    (h : Stepping.exitNow p s = (s', false)) : s' = s := by
  unfold Stepping.exitNow at h
  split at h
  · simp only [Prod.mk.injEq] at h
    exact h.1.symm
  · split at h <;> simp_all

/-- Among entries whose ids are all different, the ones before the entry
with `q`'s id are the ones beneath `q`. -/
theorem takeWhile_inst_eq_take (l : List Presented) (position : Nat) (q : Presented)
    (hq : l[position]? = some q) (hn : (l.map (·.inst)).Nodup) :
    l.takeWhile (·.inst != q.inst) = l.take position := by
  induction l generalizing position with
  | nil => simp at hq
  | cons a rest ih =>
    rw [List.map_cons, List.nodup_cons] at hn
    cases position with
    | zero =>
      simp at hq
      simp [hq]
    | succ k =>
      simp only [List.getElem?_cons_succ] at hq
      have hne : a.inst ≠ q.inst := by
        intro he
        exact hn.1 (he ▸ List.mem_map_of_mem (List.mem_of_getElem? hq))
      simp [hne, ih k hq hn.2]

/-- In a plan with a router, a `closed` on an entry whose row a swipe
closes (step 1 finds it as a cut, `router_closed_found`): the event's part
of the step stores the router with that entry and every entry over it
removed and runs no action. Unless the derives worked out again over it or
an exit condition end the record, the stack it leaves is exactly the
entries beneath that entry (ids on the stack all differ, as `routerHolds`
says they rise), and its effects, told sends, counter and mutations are the
ones it began with: no action ran. -/
theorem router_closed_cuts {side : Side} (p : Plan) (s s' : Stepping side) (slot position : Nat)
    (q : Presented) (values : List Value) (hr : p.router = some slot)
    (hq : (s.record.stack p)[position]? = some q) (hn : ((s.record.stack p).map (·.inst)).Nodup)
    (h : Stepping.eventAction p s (.cut q.inst) values = (s', false)) :
    s'.record.stack p = (s.record.stack p).take position ∧ s'.effects = s.effects ∧
      s'.record.counter = s.record.counter ∧ s'.record.sends = s.record.sends ∧
      s'.record.mutations = s.record.mutations := by
  simp only [Stepping.eventAction, hr, Stepping.rework] at h
  cases hrc : recompute p (s.cutRouter slot q.inst).env (s.cutRouter slot q.inst).record.state true with
  | error _ => simp [hrc] at h
  | ok st =>
    simp only [hrc] at h
    have hs := Stepping.exitNow_kept h
    subst hs
    have hslots := recompute_slots hrc
    refine ⟨?_, rfl, rfl, rfl, rfl⟩
    rw [← takeWhile_inst_eq_take _ position q hq hn]
    simp only [Stepping.setState, Record.setState, Record.stack, Record.stackAt, hr, hslots,
      Record.state, Stepping.cutRouter, List.getElem?_modify]
    cases hv : s.record.slots[slot]? with
    | none => simp [Router.cut, Router.entries, Router.parts]
    | some v => simp [Router.entries_cut, List.takeWhile_map, Function.comp_def]

/-- An event earlier than the record's last step changes nothing. -/
theorem earlier_now_unchanged (p : Plan) (r : Record) (e : Event) (last : Int)
    (hn : r.now = some last) (h : e.now < last) : step p r e = (r, []) := by
  apply step1_unchanged
  have : inOrder r e = false := by simp [inOrder, hn]; omega
  simp [check, this]

/-- A `wake` for any moment but the one last asked for changes nothing. -/
theorem stale_wake_unchanged (p : Plan) (r : Record) (e : Event) (hk : e.kind = .wake)
    (h : r.wake ≠ some e.now) : step p r e = (r, []) := by
  apply step1_unchanged
  unfold check
  split
  · rfl
  · simp [hk, guard, h]

/-- A `known` for a record no entry has started changes nothing. -/
theorem known_before_start_unchanged (p : Plan) (r : Record) (e : Event) (items : List KnownItem)
    (hk : e.kind = .known items) (h : r.entry = none) : step p r e = (r, []) := by
  apply step1_unchanged
  unfold check
  split
  · rfl
  · simp [hk, guard, h]

/-- An `arrive` for a record no entry has started changes nothing. -/
theorem arrive_before_start_unchanged (p : Plan) (r : Record) (e : Event) (items : List KnownItem)
    (values : List GivenValue) (hk : e.kind = .arrive items values) (h : r.entry = none) : step p r e = (r, []) := by
  apply step1_unchanged
  unfold check
  split
  · rfl
  · simp [hk, guard, h]

/-- To prove: a pass over the tasks never fires a task already fired in this
step. With `Stepping.loop` adding each fired task to its list, a task fires
at most once in a step. -/
def taskPassNeverRefires : Prop :=
  ∀ (p : Plan) (side : Side) (s : Stepping side) (fired : List Nat) (runs : Nat → Bool) (phone : Stepping.PhoneLook)
    (own : Stepping.OwnLook) (i : Nat) (rows : List TaskRow) (ks : List TaskRecord) (ks' : List TaskRecord) (j : Nat)
    (armed due : Int),
    Stepping.passTasks p s fired runs phone own i rows ks = .ok (.fires ks' j armed due) → j ∉ fired

/-- To prove: the wake `schedule` works out is later than the step's `now`,
with or without tasks; so a task that fired at `now` and is armed again at
`now` cannot hold the host at one moment, and a due task asks for no wake
of its own. -/
def taskWakeIsLater : Prop :=
  ∀ (p : Plan) (side : Side) (s : Stepping side) (wake : Option Int),
    Stepping.schedule p s = .ok wake → wake.all (· > s.now)

/-- Step 13 on a client: a step that passed the check and leaves the copy
open with nothing presented, nothing awaited (no send into a mutation out
or waiting), nothing owed and no task due ends with `hand over`: the
copy's Client Experience has ended, and its ending is said. -/
theorem client_ends (p : Plan) (r : Record) (e : Event) (found : Found)
    (hc : check p r e = some found) (hs : e.side = .client)
    (hend : (step p r e).1.ended = none) (hp : (step p r e).1.stack p = [])
    (hcalls : (step p r e).1.awaits = false) (ho : (step p r e).1.owed.isEmpty = true)
    (ht : (step p r e).1.tasks.any (·.state.isDue) = false) :
    (step p r e).2.getLast? = some .handOver := by
  simp only [step, hc] at hend hp hcalls ho ht ⊢
  generalize (Stepping.pastCheck p (Stepping.begin e.now e.side r) found
    e.kind.values).save p r = s at hend hp hcalls ho ht ⊢
  by_cases hh : handOver p e.side s.record = true
  · simp [hh, Stepping.emit]
  · exfalso
    simp only [hh, Bool.false_eq_true, ite_false] at hend hp hcalls ho ht
    simp [handOver, ends, hs, hend, hp, hcalls, ho, ht] at hh

/-- Step 13 on the server: a step that passed the check and leaves the
record open with something owed ends with `hand over`: the record is
offered, whatever else it waits on. -/
theorem server_offers_owed (p : Plan) (r : Record) (e : Event) (found : Found)
    (hc : check p r e = some found) (hs : e.side = .server)
    (hend : (step p r e).1.ended = none) (ho : (step p r e).1.owed.isEmpty = false) :
    (step p r e).2.getLast? = some .handOver := by
  simp only [step, hc] at hend ho ⊢
  generalize (Stepping.pastCheck p (Stepping.begin e.now e.side r) found
    e.kind.values).save p r = s at hend ho ⊢
  by_cases hh : handOver p e.side s.record = true
  · simp [hh, Stepping.emit]
  · exfalso
    simp only [hh, Bool.false_eq_true, ite_false] at hend ho
    simp [handOver, offers, hs, hend, ho] at hh

/-- Step 13 on a client with a send into a mutation out or waiting: the
copy's Client Experience has not ended. The step adds nothing after what
the steps before it emitted and step 13's `save`. -/
theorem unanswered_stays (p : Plan) (r : Record) (e : Event) (found : Found)
    (hc : check p r e = some found) (hs : e.side = .client) (hcalls : (step p r e).1.awaits = true) :
    (step p r e).2 = ((Stepping.pastCheck p
        (Stepping.begin e.now e.side r) found e.kind.values).save p r).effects.toList := by
  simp only [step, hc] at hcalls ⊢
  generalize (Stepping.pastCheck p (Stepping.begin e.now e.side r) found
    e.kind.values).save p r = s at hcalls ⊢
  by_cases hh : handOver p e.side s.record = true
  · exfalso
    simp only [hh, ite_true, Stepping.emit] at hcalls
    simp [handOver, ends, hs, hcalls] at hh
  · simp [hh]

/-- Section 7 on the server: no effect of a server step is a `present` or
a call to a `client` declaration, whatever the record says, one that loads
or not. Effects join a step only through `emit`, which asks that the side
allows each (`Effect.allowedOn`), and `commit` refuses, as a tripped check
that lands nothing, a transaction whose requests the side does not allow:
the guard, not how the record was loaded, is what this rests on. -/
theorem server_never_presents (p : Plan) (r : Record) (e : Event) (hs : e.side = .server) :
    ∀ eff ∈ (step p r e).2, eff.allowedOn .server = true := by
  intro eff he
  unfold step at he
  split at he
  · simp at he
  · dsimp only at he
    rw [← hs]
    split at he <;> exact Stepping.allowed _ eff (Array.mem_toList_iff.mp he)

/-- The record's lifecycle fields go together: the one table of
combinations a run of steps can leave (`nux-machine`'s `lifecycle_holds`).

`out` is a send into a mutation out or waiting.

| entry | ended | stack     | first shown | out   | tasks armed or due, or owed | counter |
| ----- | ----- | --------- | ----------- | ----- | ------------------- | -------------- |
| none  | no    | empty     | none        | none  | none        | 0, and no sends        |
| set   | no    | not empty | set         | any   | any         | 3 to `maxOpenCounter`  |
| set   | no    | empty     | none        | some  | any         | 2 to `maxOpenCounter`  |
| set   | no    | empty     | set         | some  | any         | 4 to `maxOpenCounter`  |
| set   | no    | empty     | none        | none  | some        | 1 to `maxOpenCounter`  |
| set   | no    | empty     | set         | none  | some        | 3 to `maxOpenCounter`  |
| set   | yes   | empty     | none        | none  | none        | 2 to `maxCounter`      |
| set   | yes   | empty     | set         | none  | none        | 4 to `maxCounter`      |

A record that waits with nothing out took only its `started` note, and, if it
showed, an instance and a `shown` note. Something owed, or a task armed or
due, keeps a record open, and ending leaves nothing owed and every task
idle. A record that has not started holds nothing in its mutations, and no
task of it has fired.

The marks: `open` only on a record that has not ended, and `given` only on
one started and not ended. Neither hangs on what is owed (working choice
18). `unsaid` only on a record of an `on rest` entry on which no task has
fired (the Rust's `unsaid_holds`).

A record that has not started holds its slots' starting values (`Stepping.atStart`,
the router's next id not looked at): no step changes a slot of one, and
`Record::load` refuses one that does not.
-/
def lifecycleHolds (p : Plan) (r : Record) : Bool :=
  let c := r.counter
  -- Showing took two numbers, an instance and its `shown` note; in a plan
  -- with a router one, the note: an entry's id is the router's.
  let unshown := if p.router.isSome then 1 else 0
  let armed := r.tasks.any (·.state.isOpen) || !r.owed.isEmpty
  let idle := r.tasks.all fun k => k.state matches .idle
  -- A step ends a record as finished, exited, answered or failed, or in a
  -- tripped check or a full record; the other codes are the host's. Which
  -- of them its plan allows is `endingHolds`.
  let ending := match r.ended with
    | none | some .finished | some .exited | some (.answered _) | some (.failed _) | some .unstarted
    | some (.fault .actionCheck) | some (.fault .recordFull) => true
    | _ => false
  let atRest := ((r.entry >>= (p.entries[·]?)).any (·.on matches .rest _)) && r.tasks.all (·.fired.isNone)
  let marks := !(r.«open» && r.ended.isSome) && !(r.given && (r.ended.isSome || r.entry.isNone)) &&
    (!r.unsaid || atRest)
  let made := r.entry.isSome || (match Stepping.atStart p r.slots with | .ok true => true | _ => false)
  marks && made && ending && match r.entry.isSome, r.ended.isSome, !(r.stack p).isEmpty, r.firstShown.isSome, r.awaits, armed with
  | false, false, false, false, false, false =>
    c == 0 && r.sends.isEmpty && r.heldExposures.isEmpty && r.tasks.all (·.fired.isNone) &&
      (r.mutations.all fun x => x.value.isNone && x.failure.isNone && x.out.isEmpty && x.waiting.isEmpty) &&
      r.reads.all ReadRecord.asMade
  | true, false, true, true, _, _ => 3 - unshown ≤ c && c ≤ maxOpenCounter
  | true, false, false, false, true, _ => 2 ≤ c && c ≤ maxOpenCounter
  | true, false, false, true, true, _ => 4 - unshown ≤ c && c ≤ maxOpenCounter
  | true, false, false, false, false, true => 1 ≤ c && c ≤ maxOpenCounter
  | true, false, false, true, false, true => 3 - unshown ≤ c && c ≤ maxOpenCounter
  | true, true, false, false, false, false =>
    idle && r.heldExposures.isEmpty && r.reads.all (fun x => !x.hasRetryState) && 2 ≤ c && c ≤ maxCounter
  | true, true, false, true, false, false =>
    idle && r.heldExposures.isEmpty && r.reads.all (fun x => !x.hasRetryState) && 4 - unshown ≤ c && c ≤ maxCounter
  | _, _, _, _, _, _ => false

/-- Whether a record's ending is one a step of its plan could leave
(`nux-machine`'s `ending_holds`, without its size bounds): `exited` and
`unstarted` only in an Experience plan; `finished` only when its entry has no answer type;
`answered` only in a server program whose entry has one, its fields
admitted as a reply of that type is; `failed` only in a server program. -/
def endingHolds (p : Plan) (r : Record) : Bool :=
  let answer := (r.entry >>= (p.entries[·]?)) >>= (·.answer)
  match r.ended with
  | none | some (.fault _) => true
  | some .exited | some .unstarted => !p.server
  | some .finished => answer.isNone
  | some (.answered fields) =>
    match (if p.server then answer else none) with
    | some answer => p.admitAs fields answer
    | none => false
  | some (.failed _) => p.server
  -- Only the model has it, and `lifecycleHolds` refuses it.
  | some .outOfFuel => false

/-- Every number the record has handed out to something still in it (each
instance and its `shown` note, each told send, each send into a mutation
out, each read's ask out) is distinct, at least 1 and below the counter; for an ended record,
below its `ended` note. Told sends, and each mutation's sends out, are in
the order their numbers were taken. -/
def numbersHold (r : Record) : Bool :=
  let outs := r.mutations.flatMap (fun x => x.out.map (·.id)) ++ r.reads.filterMap (·.out)
  let numbers := r.presented.flatMap (fun q => [q.inst, q.inst + 1]) ++
    r.sends.map (·.id.counter) ++ outs.map (·.counter)
  let below := if r.ended.isSome then r.counter - 1 else r.counter
  let ids := r.sends.map (·.id) ++ outs
  numbers.all (fun n => 1 ≤ n && n < below) && decide numbers.Nodup &&
    ids.all (fun i => i.record == r.id && i.generation ≤ r.generation) &&
    decide ((r.sends.map (·.id.counter)).Pairwise (· < ·)) &&
    r.mutations.all fun x => decide ((x.out.map (·.id.counter)).Pairwise (· < ·))

/-- Instances go up the stack, each at least 1 and its `shown` note's number
below the counter. A plan with a router keeps no `presented`
(`routerHolds`), so this holds of it trivially. -/
def instancesNumbered (counter : Nat) : Option Nat → List Presented → Bool
  | _, [] => true
  | below, q :: rest =>
    below.all (· < q.inst) && 1 ≤ q.inst && q.inst + 1 < counter &&
      instancesNumbered counter (some q.inst) rest

/-- In a plan with a router, its slot holds a stack a step could have left
(`nux-machine`'s `router::holds`): at most `maxPresented` entries, ids
rising from 1 and below the next id, which is at most `Router.maxEntryId`;
and the record's `presented` is empty. That each entry's route is a row
with as many parameters as it holds, each a text, is the slot's fit
(`Loads`). A plan with routes has no router. Every router function leaves
it so, `open` included: `open` keeps the entries it shares with its chain
from the bottom and gives each other place the next id, so the ids still
rise and none given out before is used again (`Router.open_ids_rise`), and
its chain is at most `maxPresented` long (the loader's bound). -/
def routerHolds (p : Plan) (r : Record) : Bool :=
  match p.router with
  | none => true
  | some slot =>
    r.presented.isEmpty &&
    match Router.parts ((r.slots[slot]?).getD .none) with
    | none => false
    | some (values, next) =>
      values.length ≤ maxPresented && 1 ≤ next && next ≤ Router.maxEntryId &&
        (values.foldl (fun (acc : Option Nat) v => do
            let below ← acc
            let (id, _, _) ← Router.entry v
            guard (below < id && id < next)
            pure id) (some 0)).isSome

/-- Ids rising up a stack from above `lo`, each below `hi`: what
`Router.stackHolds` asks of a stack's entries, with `hi` its next id. -/
def Router.Rising : Nat → Nat → List Nat → Prop
  | _, _, [] => True
  | lo, hi, id :: rest => lo < id ∧ id < hi ∧ Router.Rising id hi rest

namespace Router

theorem rising_below {lo hi : Nat} : ∀ {ids : List Nat}, Rising lo hi ids → ∀ id ∈ ids, lo < id ∧ id < hi
  | [], _, _, h => by simp at h
  | x :: xs, ⟨hl, hh, hr⟩, id, hm => by
    rcases List.mem_cons.mp hm with rfl | hm
    · exact ⟨hl, hh⟩
    · have := rising_below hr id hm
      exact ⟨by omega, this.2⟩

theorem rising_lower {lo lo' hi : Nat} (hle : lo' ≤ lo) : ∀ {ids : List Nat}, Rising lo hi ids → Rising lo' hi ids
  | [], _ => trivial
  | _ :: _, ⟨hl, hh, hr⟩ => ⟨by omega, hh, hr⟩

theorem rising_take {lo hi : Nat} : ∀ (k : Nat) {ids : List Nat}, Rising lo hi ids → Rising lo hi (ids.take k)
  | 0, _, _ => by simp [Rising]
  | _ + 1, [], _ => by simp [Rising]
  | k + 1, _ :: _, ⟨hl, hh, hr⟩ => by simpa [Rising] using ⟨hl, hh, rising_take k hr⟩

theorem rising_raise {lo hi hi' : Nat} (hle : hi ≤ hi') : ∀ {ids : List Nat}, Rising lo hi ids → Rising lo hi' ids
  | [], _ => trivial
  | _ :: _, ⟨hl, hh, hr⟩ => ⟨hl, by omega, rising_raise hle hr⟩

theorem rising_append {lo c hi : Nat} : ∀ {xs ys : List Nat}, Rising lo hi xs → Rising c hi ys →
    lo ≤ c → (∀ x ∈ xs, x ≤ c) → Rising lo hi (xs ++ ys)
  | [], _, _, hy, hlc, _ => rising_lower hlc hy
  | _ :: _, _, ⟨hl, hh, hr⟩, hy, _, hx => by
    refine ⟨hl, hh, rising_append hr hy (hx _ (List.mem_cons_self ..)) fun x hm => hx x (List.mem_cons_of_mem _ hm)⟩

theorem rising_range' {hi : Nat} : ∀ (len : Nat) {c s : Nat}, c < s → s + len ≤ hi → Rising c hi (List.range' s len)
  | 0, _, _, _, _ => trivial
  | len + 1, c, s, hc, hs => by
    simp only [List.range'_succ]
    exact ⟨hc, by omega, rising_range' len (by omega) (by omega)⟩

/-- What `openAt` does to the ids of a stack whose ids rise from 1 below
its next id `next` (`stackHolds`): it keeps the first `k` and adds `len`
new ones from `next`, and its next id is `next + len`. The ids still rise,
each below the new next id, and every id not on the stack before is at or
past `next`: no id given out before, and since gone, is used again. -/
theorem open_ids_rise (ids : List Nat) (k next len : Nat) (hn : 1 ≤ next) (h : Rising 0 next ids) :
    Rising 0 (next + len) (ids.take k ++ List.range' next len) ∧
      ∀ id ∈ ids.take k ++ List.range' next len, id ∈ ids ∨ next ≤ id := by
  have ht := rising_take k h
  refine ⟨rising_append (c := next - 1) (rising_raise (by omega) ht) (rising_range' len (by omega) (by omega))
      (by omega) fun x hm => ?_, fun id hm => ?_⟩
  · have := (rising_below ht x hm).2
    omega
  · rcases List.mem_append.mp hm with hm | hm
    · exact Or.inl (List.mem_of_mem_take hm)
    · obtain ⟨i, _, rfl⟩ := List.mem_range'.mp hm
      exact Or.inr (by omega)

end Router

/-- In a plan with a router, every entry kept in a slot other than the
router's, outside a router value, has an id below the router's next id, and
every router value kept there is a stack (`Record::load`'s line over
`Plan::kept_slots`, which a slot of no such type holds trivially).

The step that takes an ending (`takeEnding`) has no kept check in this
model. An ending, and a copy the server gives out, carry only the saved
slots, and no saved slot can keep an entry (the plan loader refuses one
whose type can hold it); every other slot goes back to its starting value
before the record loads again, so the kept slots that load would look at
hold their starting values. That the clearing comes before the load, so a
hostile kept entry in an ending or a copy never reaches it, is held by the
Rust's `a_hostile_kept_entry_in_a_copy_is_reset_before_it_is_loaded`
(`nux-machine/src/tests.rs`). -/
def keptHolds (p : Plan) (r : Record) : Bool :=
  match p.router with
  | none => true
  | some slot =>
    match Router.parts ((r.slots[slot]?).getD .none) with
    | none => false
    | some (_, next) =>
      ((List.range r.slots.length).zip r.slots).all fun (i, v) =>
        i == slot || ((p.slots[i]?).all fun row => p.keptBelow next v row.ty)

/-- A task in the record is one a step could have left (the Rust's
`task_holds`): every moment at or before `now`; a key exactly while it is
not idle and its row has one, of a kind a key holds; a due moment only for
`after` a moment; spent only after firing and never for `every`; armed or
due, but `every`, fired at or before its arming; due only with an action
that needs a client; and armed and come only when it fired at `now`. -/
def taskHolds (p : Plan) (now : Option Int) (row : TaskRow) (k : TaskRecord) : Bool :=
  let byNow := fun (m : Int) => now.any (m ≤ ·)
  let every := match row.schedule with | .every _ => true | _ => false
  let isMoment := match row.schedule with | .afterMoment _ => true | _ => false
  let keyed := !(k.state matches .idle) && row.key.isSome
  let since := fun (a : Int) => every || k.fired.all (· ≤ a)
  k.fired.all byNow && k.key.isSome == keyed && k.key.all isKey &&
  match k.state with
  | .idle => true
  | .spent => k.fired.isSome && !every
  | .armed at_ due =>
    let come := (nextDue row at_ due k.fired).any byNow
    byNow at_ && (isMoment || due.isNone) && since at_ && (!come || k.fired == now)
  | .due at_ => byNow at_ && since at_ && p.needsClient row.action

/-- What is owed is what some run of steps leaves (the Rust's
`owed_holds`, without the arguments' check): the entry's `do`, whose action
needs a client and whose deadline (`owedDeadline` of what it keeps) is
later than `now`, owed since a moment at or before `now`. While the record
is open, its action need not need a client and its deadline does not
count. -/
def owedHolds (p : Plan) (r : Record) : Bool :=
  match r.owed.entry with
  | none => true
  | some e =>
    match r.now, r.entry >>= (p.entries[·]?) with
    | some now, some row =>
      (r.«open» || (owedDeadline p r.entry e.since).any (· > now)) && e.since ≤ now &&
        (r.«open» || p.needsClient row.action)
    | _, _ => false

/-- A record loads against its plan: what `Record::load` checks, without
its size bounds, and its derives are the ones its slots give. -/
def Loads (p : Plan) (r : Record) : Prop :=
  r.plan = p.name ∧ r.version = p.version ∧ lifecycleHolds p r = true ∧ endingHolds p r = true ∧
  r.slots.length = p.slots.size ∧
  (∀ i (h : i < r.slots.length) (row : SlotRow), p.slots[i]? = some row →
    p.fits (r.slots[i]'h) row.ty = true) ∧
  r.entry.all (· < p.entries.size) = true ∧
  r.presented.all (p.goesTo ·.route) = true ∧
  instancesNumbered r.counter none r.presented = true ∧
  routerHolds p r = true ∧
  keptHolds p r = true ∧
  r.sends.all (fun x => p.writesSend x.send &&
    (p.externs[x.send]?.map fun row => row.answer.isNone && p.fitsShape x.fields row.params) == some true &&
    x.cause.all fun c => c.task < p.tasks.size && c.armed ≤ c.due && c.index < maxRequests) = true ∧
  r.heldExposures.all (fun x => x.read < p.reads.size && p.writesSend x.send &&
    (p.externs[x.send]?.map fun row => row.answer.isNone && p.fitsShape x.fields row.params) == some true &&
    x.cause.all fun c => c.task < p.tasks.size && c.armed ≤ c.due && c.index < maxRequests) = true ∧
  numbersHold r = true ∧
  r.mutations.length = p.mutations.size ∧
  r.reads.length = p.reads.size ∧
  (∀ (i : Nat) (row : ReadRow) (x : ReadRecord), p.reads[i]? = some row → r.reads[i]? = some x →
    x.value.isSome == x.answers.isSome && x.failure.isSome == x.failedFor.isSome &&
    x.out.isSome == x.outFor.isSome && !(x.out.isSome && x.retryAt.isSome) &&
    (!x.hasRetryState || (row.retry.any fun pol =>
      x.retryAttempts > 0 && x.retryAttempts ≤ pol.maxAttempts && x.retryFor.isSome)) &&
    x.retryAt.all (fun due => r.now.any (· < due)) = true) ∧
  r.tasks.length = p.tasks.size ∧
  (∀ (i : Nat) (row : TaskRow) (k : TaskRecord), p.tasks[i]? = some row → r.tasks[i]? = some k →
    taskHolds p r.now row k = true) ∧
  r.wake.all (fun w => r.now.any (· < w)) = true ∧
  (r.ended.isSome → r.wake = none ∧ r.tasks.all (fun k => k.state matches .idle) = true) ∧
  r.stamps.length = p.derives.size ∧
  owedHolds p r = true ∧
  (if r.ended.isSome then r.derives = [] else
    (recompute p ⟨r.clock, r.known⟩ r.state false).map (·.derives) = .ok r.derives)

/-- To prove: a record that loads against its plan still loads after any
step (section 12). -/
def stepKeepsLoading : Prop :=
  ∀ (p : Plan) (r : Record) (e : Event), Loads p r → Loads p (step p r e).1

/-- In a plan with a router, its next id as the record holds it; 0 in a
plan with routes. -/
def Record.routerNext (p : Plan) (r : Record) : Nat :=
  match p.router with
  | none => 0
  | some slot => ((Router.parts ((r.slots[slot]?).getD .none)).map (·.2)).getD 0

/-- To prove: after any step, every id below the router's next id that is
not on the stack is on no later stack. One step of a record that loads
puts no such id back on the stack, and the next id never goes down, so by
induction over the steps (each leaving a record that loads,
`stepKeepsLoading`) no later stack holds it either: an entry that left and
comes back in an old router value is settled to a new id
(`Router.settle`). -/
def idsNeverReturn : Prop :=
  ∀ (p : Plan) (r : Record) (e : Event) (id : Nat), Loads p r →
    id < r.routerNext p → id ∉ (r.stack p).map (·.inst) →
    id ∉ ((step p r e).1.stack p).map (·.inst) ∧ r.routerNext p ≤ (step p r e).1.routerNext p

/-- Section 6: a trigger `begin` declines starts nothing and counts nothing:
the counts the host keeps are the ones it had. -/
theorem begin_declined_unchanged (p : Plan) (c : Counts) (known : Known) (held : List HeldAnswer) (entry : Nat)
    (trigger : Trigger) (side : Side) (now : Int) (id : Nat) (why : Declined)
    (h : begin p c known held entry trigger side now id = .error why) :
    offer p c known held entry trigger side now id = c := by
  simp [offer, h]

/-- Section 6 with 15: the record a start is for comes with it, and either
has not started and takes the `start` next (no effects), or has already
ended in its fault with that step's effects. A host never holds a counted
start with no record, nor one left open by a fault. -/
theorem forStart_ended_or_fresh (p : Plan) (id : Nat) (known : Known) (held : List HeldAnswer) (entry : Nat)
    (side : Side) (now : Int) (r : Record) (effects : List Effect)
    (h : Record.forStart p id known held entry side now = .ok (r, effects)) :
    (effects = [] ∧ r.entry = none) ∨ r.ended = some (.fault .actionCheck) := by
  unfold Record.forStart at h
  split at h
  · rename_i r' hm
    simp only [pure, Except.pure, Except.ok.injEq, Prod.mk.injEq] at h
    obtain ⟨rfl, rfl⟩ := h
    left
    refine ⟨rfl, ?_⟩
    unfold Record.make Record.made at hm
    simp only [bind, Except.bind] at hm
    split at hm <;> try contradiction
    split at hm <;> try contradiction
    simp only [pure, Except.pure, Except.ok.injEq] at hm
    rw [← hm]
  · simp only [bind, Except.bind] at h
    split at h
    · contradiction
    · simp only [pure, Except.pure, Except.ok.injEq, Prod.mk.injEq] at h
      obtain ⟨rfl, -⟩ := h
      right
      exact Stepping.finish_ended _ _

end NuxMachine
