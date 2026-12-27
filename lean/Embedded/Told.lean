/-!
# The deployment tells a device the removal its run could not see

The executable model of `docs/spec/sync/keys.yaml, Told`: one device's queued push whose run on the
deployment deletes a membership row, the user that row names, and the audience's keyring log. The
device's own run deleted the row only where its store held it (`held`), and only then owes the
`Remove` from its commit (`docs/spec/sync/keys.yaml, Removed`). The deployment commits the delete
only where the log no longer names the user a member; otherwise its `rekey` answer names the
removal, which the device owes and orders before it sends again (`Preceded`), or, where it can
order none (`signs = false`), declines, and the deployment refuses the record `EMBEDDED_UNHELD`.
Another member may remove the user, or add them again, at any time.

What is proved:

- No delete commits while the log names the user a member (`removed_first`), whatever the device
  held and whoever adds or removes the user meanwhile.
- The push is never held for good (`drains`).

What fails without each part:

- A deployment that commits whatever the log names leaves the removed user a member, the device
  owing nothing (`unasked_leaks`, oracle seed 578967).
- A device that cannot sign and cannot decline is told again for ever (`undeclined_loops`).
-/

namespace Embedded.Told

inductive Owe where
  | none
  | owed
  /-- An append carrying it is out, its answer unheard. -/
  | staged
deriving DecidableEq, Repr

structure S where
  /-- The deployment still holds the membership row. -/
  row : Bool
  /-- The keyring's log names the user a member. -/
  member : Bool
  /-- The delete's push is in the outbox. -/
  queued : Bool
  /-- Kept beside the push (`docs/spec/storage/outbox.md, Seals`). -/
  owe : Owe
  /-- The device can order no `Remove` of this removal, and says so on the push. -/
  declined : Bool
  /-- The keys are loaded and the audience's log read. -/
  loaded : Bool
deriving DecidableEq, Repr

/-- The call's commit: a device that held the row owes its `Remove`. -/
def start (held member loaded : Bool) : S :=
  { row := true, member, queued := true, owe := if held then .owed else .none,
    declined := false, loaded }

/-- `Preceded`: the push waits for the keys, for an append that is out and for an owe the device
can order, and goes where the device declined. -/
def Free (signs : Bool) (s : S) : Prop :=
  s.loaded = true ∧ s.owe ≠ .staged ∧ (s.owe = .owed → signs = true → s.member = false)

/-- What an emptied store keeps: the queued push and its owe, never that it declined. -/
def emptied (s : S) : S :=
  { s with loaded := false, declined := false, owe := if s.owe = .staged then .owed else s.owe }

/-- Every step but the push's own send. -/
inductive Move (signs : Bool) : S → S → Prop where
  | load (s) : Move signs s { s with loaded := true }
  | relaunch (s) : Move signs s (emptied s)
  | sign (s) : signs = true → s.loaded = true → s.owe = .owed → s.member = true →
      Move signs s { s with owe := .staged }
  | ordered (s) : s.owe = .staged → Move signs s { s with member := false, owe := .none }
  | refused (s) : s.owe = .staged → Move signs s { s with owe := .owed }
  | settled (s) : s.loaded = true → s.owe = .owed → s.member = false →
      Move signs s { s with owe := .none }
  | elsewhere (s) (member : Bool) : Move signs s { s with member }

/-- What the deployment answers a push that arrives. -/
def answer (signs : Bool) (s : S) : S :=
  if s.member = false then { s with row := false, queued := false }
  else if s.declined then { s with queued := false }
  else if signs then { s with owe := .owed }
  else { s with declined := true }

inductive Step (signs : Bool) : S → S → Prop where
  | move {s t} : Move signs s t → Step signs s t
  | push (s) : s.queued = true → Free signs s → Step signs s (answer signs s)

inductive Reachable (signs : Bool) : S → Prop where
  | start (held member loaded) : Reachable signs (start held member loaded)
  | step {s t} : Reachable signs s → Step signs s t → Reachable signs t

/-- A committed delete left the user no member when it landed; a later add is another act. -/
theorem removed_first (signs : Bool) (s t : S) (step : Step signs s t) :
    s.row = true → t.row = false → t.member = false := by
  intro held gone
  cases step with
  | move m => cases m <;> simp_all [emptied]
  | push _ _ =>
    unfold answer at *
    split at gone
    · simp_all
    · split at gone
      · simp_all
      · split at gone <;> simp_all

/-- Loading, ordering what is owed and sending lets the push go, from every state. -/
theorem drains (signs : Bool) (s : S) (h : Reachable signs s) (hq : s.queued = true) :
    ∃ t, Reachable signs t ∧ t.queued = false := by
  have push : ∀ u : S, Reachable signs u → u.queued = true → Free signs u →
      (answer signs u).queued = false → ∃ t, Reachable signs t ∧ t.queued = false :=
    fun u hu hq free done => ⟨_, hu.step (.push u hq free), done⟩
  -- A state with the keys loaded and nothing owed: at most two answers away.
  have clear : ∀ u : S, Reachable signs u → u.queued = true → u.loaded = true → u.owe = .none →
      ∃ t, Reachable signs t ∧ t.queued = false := by
    intro u hu huq hl ho
    have free : Free signs u := ⟨hl, by simp [ho], by simp [ho]⟩
    cases hm : u.member with
    | false => exact push u hu huq free (by simp [answer, hm])
    | true =>
      cases hd : u.declined with
      | true => exact push u hu huq free (by simp [answer, hm, hd])
      | false =>
        by_cases hs : signs = true
        · have told : Reachable signs (answer signs u) := hu.step (.push u huq free)
          have shape : answer signs u = { u with owe := .owed } := by
            simp [answer, hm, hd, hs]
          rw [shape] at told
          have signed := told.step (.move (.sign _ hs hl rfl hm))
          have done := signed.step (.move (.ordered _ rfl))
          exact push _ done huq ⟨hl, by simp, by simp⟩ (by simp [answer])
        · have told : Reachable signs (answer signs u) := hu.step (.push u huq free)
          have shape : answer signs u = { u with declined := true } := by
            simp [answer, hm, hd, hs]
          rw [shape] at told
          exact push _ told huq ⟨hl, by simp [ho], by simp [ho]⟩ (by simp [answer, hm])
  have loaded : Reachable signs { s with loaded := true } := h.step (.move (.load s))
  cases ho : s.owe with
  | none => exact clear _ loaded hq rfl ho
  | staged => exact clear _ (loaded.step (.move (.ordered _ ho))) hq rfl rfl
  | owed =>
    cases hm : s.member with
    | false => exact clear _ (loaded.step (.move (.settled _ rfl ho hm))) hq rfl rfl
    | true =>
      by_cases hs : signs = true
      · have signed := loaded.step (.move (.sign _ hs rfl ho hm))
        exact clear _ (signed.step (.move (.ordered _ rfl))) hq rfl rfl
      · have free : Free signs { s with loaded := true } :=
          ⟨rfl, by simp [ho], by simp [hs]⟩
        cases hd : s.declined with
        | true => exact push _ loaded hq free (by simp [answer, hm, hd])
        | false =>
          have told : Reachable signs (answer signs { s with loaded := true }) :=
            loaded.step (.push _ hq free)
          have shape :
              answer signs { s with loaded := true } =
                { s with loaded := true, declined := true } := by
            simp [answer, hm, hd, hs]
          rw [shape] at told
          exact push _ told hq ⟨rfl, by simp [ho], by simp [hs]⟩ (by simp [answer, hm])

/-- The deployment commits whatever the log names: the row goes, the user stays a member and the
device owes nothing. -/
theorem unasked_leaks :
    let s := start false true true
    let t := { s with row := false, queued := false }
    t.row = false ∧ t.member = true ∧ t.owe = .none :=
  ⟨rfl, rfl, rfl⟩

/-- Told without a way to decline, a device that cannot sign stands where it stood. -/
theorem undeclined_loops :
    let s := start false true true
    Free false s ∧ { answer false s with declined := false } = s := by
  refine ⟨⟨rfl, by simp [start], by simp⟩, ?_⟩
  simp [answer, start]

end Embedded.Told
