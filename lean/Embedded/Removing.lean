/-!
# A removal lands only once its `Remove` is ordered

The executable model of `docs/spec/sync/keys.yaml, Preceded`: one device's removal of one user
from one audience, its queued push of the membership row's delete, and the `Remove` it owes of the
user's account.

The device keeps the owe beside the push (`docs/spec/storage/outbox.md, Seals`), so an emptied
store owes it again from the outbox. It signs the `Remove` once its keys are loaded and the log is
read, and the deployment orders it, refuses it (a stale tip), or applies it and loses the answer.
The push waits while the device's keys are not loaded, while an append carrying the owe is out, and
while the log names the user a member (`Free`). Another member may remove the user too, and the app
may refuse the push. A device that can order no `Remove` at all (Preceded) is outside the
model.

What is proved:

- No removal lands while the user is still a member of the keyring (`removed_first`), whatever is
  refused, lost, emptied or relaunched.
- The owe is never lost while the user is a member and the push is queued (`owed_while_queued`).
- The push is never held for good: from every reachable state with a queued push, loading the keys
  and hearing the append lets it go (`drains`).

A push sent once the `Remove` is signed, as before this rule, lands a removal whose user stays a
member, and an emptied store then owes nothing (`unheld_leaks`).
-/

namespace Embedded.Removing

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
  /-- The delete's push is in the outbox, its owe kept beside it. -/
  queued : Bool
  owe : Owe
  /-- The keys are loaded and the audience's log read. -/
  loaded : Bool
deriving DecidableEq, Repr

/-- The removal as its commit leaves it, the user a member or a pending add never ordered. -/
def start (member loaded : Bool) : S :=
  { row := true, member, queued := true, owe := .owed, loaded }

def Free (s : S) : Prop :=
  s.loaded = true ∧ s.owe ≠ .staged ∧ s.member = false

/-- What an emptied store owes again: what the queued push keeps. -/
def emptied (s : S) : S :=
  { s with owe := if s.queued then .owed else .none, loaded := false }

/-- Every step but the push's own send. -/
inductive Move : S → S → Prop where
  | load (s) : Move s { s with loaded := true }
  /-- A relaunch, the keys to load again and an append's answer unheard. -/
  | relaunch (s) :
      Move s { s with loaded := false, owe := if s.owe = .staged then .owed else s.owe }
  | empty (s) : Move s (emptied s)
  | sign (s) : s.loaded = true → s.owe = .owed → s.member = true → Move s { s with owe := .staged }
  | ordered (s) : s.owe = .staged → Move s { s with member := false, owe := .none }
  | refused (s) : s.owe = .staged → Move s { s with owe := .owed }
  /-- Applied, or not, with the answer lost. -/
  | lost (s) (member : Bool) : s.owe = .staged → (s.member = false → member = false) →
      Move s { s with member, owe := .owed }
  | settled (s) : s.loaded = true → s.owe = .owed → s.member = false → Move s { s with owe := .none }
  | elsewhere (s) : Move s { s with member := false }

inductive Step (send : S → Prop) : S → S → Prop where
  | move {s t} : Move s t → Step send s t
  | push (s) : s.queued = true → send s → Step send s { s with row := false, queued := false }
  | declined (s) : s.queued = true → send s → Step send s { s with queued := false }

inductive Reachable (send : S → Prop) : S → Prop where
  | start (member loaded) : Reachable send (start member loaded)
  | step {s t} : Reachable send s → Step send s t → Reachable send t

def Inv (s : S) : Prop :=
  (s.row = false → s.member = false) ∧ (s.queued = true → s.member = true → s.owe ≠ .none)

theorem inv (s : S) (h : Reachable Free s) : Inv s := by
  induction h with
  | start member loaded => simp [Inv, start]
  | @step s t _ hstep ih =>
    obtain ⟨hrow, howe⟩ := ih
    cases hstep with
    | move m =>
      cases m with
      | load => exact ⟨hrow, howe⟩
      | relaunch =>
        refine ⟨hrow, fun hq hm => ?_⟩
        have := howe hq hm
        simp only
        split <;> simp [*]
      | empty => exact ⟨hrow, fun hq _ => by simp [emptied] at hq ⊢; simp [hq]⟩
      | sign => exact ⟨hrow, fun _ _ => by simp⟩
      | ordered => exact ⟨fun _ => rfl, fun _ hm => by simp at hm⟩
      | refused => exact ⟨hrow, fun _ _ => by simp⟩
      | lost member _ himp => exact ⟨fun h => himp (hrow h), fun _ _ => by simp⟩
      | settled _ _ hm => exact ⟨hrow, fun _ h => by simp [hm] at h⟩
      | elsewhere => exact ⟨fun _ => rfl, fun _ hm => by simp at hm⟩
    | push _ free => exact ⟨fun _ => free.2.2, fun hq => by simp at hq⟩
    | declined => exact ⟨hrow, fun hq => by simp at hq⟩

theorem removed_first (s : S) (h : Reachable Free s) : s.row = false → s.member = false :=
  (inv s h).1

theorem owed_while_queued (s : S) (h : Reachable Free s) :
    s.queued = true → s.member = true → s.owe ≠ .none :=
  (inv s h).2

theorem drains (s : S) (h : Reachable Free s) (hq : s.queued = true) :
    ∃ t, Reachable Free t ∧ t.queued = false ∧ t.member = false := by
  have loaded : Reachable Free { s with loaded := true } := h.step (.move (.load s))
  have send : ∀ u : S, Reachable Free u → u.queued = true → Free u →
      ∃ t, Reachable Free t ∧ t.queued = false ∧ t.member = false := fun u hu huq free =>
    ⟨_, hu.step (.push u huq free), rfl, free.2.2⟩
  have order : ∀ u : S, Reachable Free u → u.queued = true → u.loaded = true → u.owe = .staged →
      ∃ t, Reachable Free t ∧ t.queued = false ∧ t.member = false := fun u hu huq hl hs =>
    send _ (hu.step (.move (.ordered u hs))) huq ⟨hl, by simp, rfl⟩
  cases hm : s.member with
  | false =>
    cases ho : s.owe with
    | staged => exact order _ loaded hq rfl ho
    | owed => exact send _ loaded hq ⟨rfl, by simp [ho], hm⟩
    | none => exact send _ loaded hq ⟨rfl, by simp [ho], hm⟩
  | true =>
    cases ho : s.owe with
    | staged => exact order _ loaded hq rfl ho
    | owed =>
      exact order _ (loaded.step (.move (.sign _ rfl ho hm))) hq rfl rfl
    | none => exact absurd ho (owed_while_queued s h hq hm)

/-- The push sent once its `Remove` is signed: the removal lands, the answer is a refusal, and an
emptied store owes nothing. -/
theorem unheld_leaks :
    ∃ s, Reachable (fun s => s.owe = .staged) s ∧
      s.row = false ∧ s.member = true ∧ s.owe = .none := by
  let send : S → Prop := fun s => s.owe = .staged
  have a : Reachable send (start true true) := .start _ _
  have b := a.step (.move (.sign _ rfl rfl rfl))
  have c := b.step (.push _ rfl rfl)
  have d := c.step (.move (.refused _ rfl))
  have e := d.step (.move (.empty _))
  exact ⟨_, e, rfl, rfl, rfl⟩

end Embedded.Removing
