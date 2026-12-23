/-!
# A fresh root's first `Key` rides the root

A fresh audience root names one member, its creator's account (`docs/spec/sync/keys.yaml,
Keyring`, `Root{name, member, public}`), and only a device's own fresh root is sealed under before
its first `Key` (Rooted; a successor's seals wait until it is adopted, Succeeded). So the root's own
call carries, besides the root, that root's first `Key`, wrapped to the creator's account alone,
and the creator's sender record: a constant few rows whatever the audience's size, appended in the
transaction that replays the carrier's insert (Borne). Every other member, those the creating run
adds included, joins after it as an `Add` carrying its wrap of the newest generation (Added).

The carrier's record carries, in the outbox and sealed under the store's key as the rest of it is,
the root's own call as signed and the secret of the generation its values are sealed under, laid in
the transaction of the creating call and dropped when that call settles
(`docs/spec/storage/outbox.md, Frozen`, nothing of which is frozen before 1.0). So a device whose
keys are not loaded sends the own call from the record, and a corrupt end, which keeps the outbox
and empties the rest of the store, keeps what the replay needs (`whole`). The deployment files the
carrier's rows, the root, the `Key`, the wrap and the sender record together or refuses them all
(`refused_whole`); a reply lost is answered from its receipt, rerunning nothing (`resend_reruns`).
The wrap is to the creator's account, the generation of its account log every device of that
account holds, never to one device (Recipient), so the author's store lost after the call leaves
every device of the account opening the carrier (`reported_opens`).

The members the creating run adds are owed `Add`s kept in the keyring store as trailing calls until
each is ordered or its membership row deleted (`docs/spec/sync/sealer.yaml, Owes`). They do not
travel with the record: a store emptied, corrupt or lost, loses its debts, and any device of the
creator's account owes an `Add` for each membership row of the audience the log does not name,
those the deployment holds and those a record still queued inserts (`rederive`), as Owes derives a
debt from its record and Borne a root owed for an audience row no filed root names.

What is proved: a record reported applied has its row filed under a keyed generation every device
of the creator's account opens (`reported_opens`); after a corrupt end, the carrier opens for its
creator whether or not it had applied (`corrupt_opens`), and the record and the deployment's copy
are sealed under one generation, never two (`sealed_once`, `sealed_kept`); no root is ever filed
without its `Key` (`never_staged`, `settled_keyed`); no step rewrites a filed row (`row_kept`); a
removed member holds no wrap of the generation its removal keys (`removed_unwrapped`); a member
the creating run added and the app removed before its `Add` landed never holds a wrap
(`cancelled_unwrapped`); an `Add` or `Invite` another device of the creator's account signs wraps a
generation already keyed (`joins_keyed`); while no emptied store is unrederived, every membership
row is named or owed (`rows_owed`); and every one can be named from any reachable state
(`named_reachable`).

The rounds before it fail where this holds: `Recovered` round 1 reported a copy under a dead
generation (here `reported_opens`); round 2 relabelled a copy whose answer was lost and could
reseal over a newer write, and `Awaited` round 3 resent the carrier, answered from its receipt or
applied twice (here `resend_reruns`, `row_kept`); `Awaited` round 4 let a removed member open later
writes, wedged a root in `staged` and had no step for a refused first `Key` (here
`removed_unwrapped`, `never_staged`, `refused_whole`); Rode round 1 dropped the run-added members'
debts once the carrier settled (here `rows_owed`, `named_reachable`); and Rode round 2 kept the own
call in the keyring store a corrupt end empties (here `corrupt_opens`, `sealed_once`); Rode
round 3 laid the generation's secret in an outbox item a push, a peer and a `rejected` revision see
(here `Kept.kept_secretless`). The oracle
tape main fails, a root settled without its first `Key` after an emptied store, is `settled_keyed`.
-/

namespace Embedded.Rode

/-- The creator's account, the `account` member the root names. -/
def creator : Nat := 0

structure S where
  /-- The carrier's record in the outbox: the generation its values are sealed under, whose
  secret and the root's own call it carries, and the accounts whose membership rows it inserts. -/
  outbox : Option (Nat × List Nat)
  /-- The generation secrets the keyring store holds. -/
  secrets : List Nat
  /-- The generation the carrier's values were sealed under, once. -/
  sealed : Option Nat
  reported : Bool
  /-- The generation the deployment filed the carrier's row and root under. -/
  row : Option Nat
  receipt : Bool
  keyed : List Nat
  newest : Option Nat
  /-- Wraps the deployment holds, by generation and account. -/
  wraps : List (Nat × Nat)
  /-- Devices by account. -/
  devices : List (Nat × Nat)
  members : List Nat
  /-- Every account the log ever named a member. -/
  ever : List Nat
  /-- `Add`s owed, kept in the keyring store until each is ordered or its membership row deleted. -/
  owed : List Nat
  used : List Nat
  /-- The membership rows of the audience the deployment holds, by account. -/
  rows : List Nat
  /-- A store emptied whose debts no device of the creator's account derived again yet. -/
  stale : Bool

def S.init : S :=
  ⟨none, [], none, false, none, false, [], none, [], [(0, creator)], [], [], [], [], [], false⟩

def S.opens (s : S) (d g : Nat) : Prop := g ∈ s.keyed ∧ ∃ a, (d, a) ∈ s.devices ∧ (g, a) ∈ s.wraps

/-- The membership rows the log does not name: the deployment's and the queued record's. -/
def S.unnamed (s : S) : List Nat :=
  (s.rows ++ (s.outbox.map Prod.snd).getD []).filter (· ∉ s.members)

inductive Step : S → S → Prop
  | run (s : S) (g : Nat) (adds : List Nat) (o : s.outbox = none) (r : s.row = none)
      (f : g ∉ s.used) :
      Step s { s with outbox := some (g, adds), secrets := g :: s.secrets, sealed := some g,
                      owed := adds, used := g :: s.used }
  | apply (s : S) (g : Nat) (adds : List Nat) (o : s.outbox = some (g, adds)) (r : s.row = none) :
      Step s { s with row := some g, receipt := true, keyed := g :: s.keyed, newest := some g,
                      wraps := (g, creator) :: s.wraps, members := [creator],
                      ever := creator :: s.ever, rows := adds }
  | refuse (s : S) (g : Nat) (adds : List Nat) (o : s.outbox = some (g, adds)) (r : s.row = none) :
      Step s { s with outbox := none, owed := [] }
  | answer (s : S) (x : Nat × List Nat) (o : s.outbox = some x) (r : s.receipt = true) :
      Step s { s with outbox := none, reported := true }
  | resend (s : S) (x : Nat × List Nat) (o : s.outbox = some x) (r : s.receipt = true) :
      Step s { s with outbox := none, reported := true }
  /-- A corrupt end: the outbox kept, the rest of the store emptied, the record's secret restored. -/
  | corrupt (s : S) :
      Step s { s with secrets := (s.outbox.map Prod.fst).toList, owed := [], stale := true }
  /-- The whole store lost, its outbox with it. -/
  | lost (s : S) : Step s { s with outbox := none, secrets := [], owed := [], stale := true }
  /-- A device of the creator's account owes an `Add` for each membership row the log does not
  name. -/
  | rederive (s : S) (d : Nat) (h : (d, creator) ∈ s.devices) :
      Step s { s with owed := s.unnamed, stale := false }
  | landAdd (s : S) (a n : Nat) (o : a ∈ s.owed) (w : s.newest = some n) :
      Step s { s with members := a :: s.members, ever := a :: s.ever,
                      wraps := (n, a) :: s.wraps, owed := s.owed.filter (· != a) }
  /-- The app deletes a membership row the deployment holds whose `Add` has not landed. -/
  | cancel (s : S) (a : Nat) (r : a ∈ s.rows) (n : a ∉ s.members) :
      Step s { s with owed := s.owed.filter (· != a), rows := s.rows.filter (· != a) }
  /-- An `Add` or an `Invite`'s escrow another device signs, of the creator's account or another
  member's: the log takes it only past the root, so it wraps the newest keyed generation. -/
  | join (s : S) (a n : Nat) (w : s.newest = some n) :
      Step s { s with members := a :: s.members, ever := a :: s.ever, wraps := (n, a) :: s.wraps,
                      rows := a :: s.rows }
  | remove (s : S) (a g' n : Nat) (m : a ∈ s.members) (c : a ≠ creator) (w : s.newest = some n)
      (f : g' ∉ s.used) :
      Step s { s with members := s.members.filter (· != a), rows := s.rows.filter (· != a),
                      keyed := g' :: s.keyed, newest := some g', used := g' :: s.used,
                      wraps := (s.members.filter (· != a)).map (fun m => (g', m)) ++ s.wraps }
  | addDevice (s : S) (d a : Nat) : Step s { s with devices := (d, a) :: s.devices }
  | depart (s : S) (d : Nat) : Step s { s with devices := s.devices.filter (·.1 != d) }

inductive Reach : S → Prop
  | init : Reach S.init
  | step {s t : S} : Reach s → Step s t → Reach t

structure Inv (s : S) : Prop where
  whole : ∀ g as, s.outbox = some (g, as) → s.sealed = some g ∧ g ∈ s.used ∧ g ∈ s.secrets
  filed : ∀ g, s.row = some g → g ∈ s.keyed ∧ (g, creator) ∈ s.wraps ∧ s.sealed = some g
  receipt : s.receipt = true → ∃ g, s.row = some g
  reported : s.reported = true → ∃ g, s.row = some g
  newest : ∀ n, s.newest = some n → n ∈ s.keyed ∧ (n, creator) ∈ s.wraps ∧ creator ∈ s.members
  used : ∀ p ∈ s.wraps, p.1 ∈ s.used
  ever : ∀ p ∈ s.wraps, p.2 ∈ s.ever
  members : ∀ a ∈ s.members, a ∈ s.ever

theorem init_inv : Inv S.init := by
  constructor <;> simp [S.init]

theorem cons_wrap {s : S} (i : Inv s) {a n : Nat} (w : s.newest = some n) :
    (∀ p ∈ (n, a) :: s.wraps, p.1 ∈ s.used) ∧ (∀ p ∈ (n, a) :: s.wraps, p.2 ∈ a :: s.ever) ∧
    (∀ x ∈ a :: s.members, x ∈ a :: s.ever) := by
  have nu : n ∈ s.used := i.used (n, creator) (i.newest n w).2.1
  refine ⟨fun p hp => ?_, fun p hp => ?_, fun x hx => ?_⟩
  · simp only [List.mem_cons] at hp
    rcases hp with rfl | hp
    · exact nu
    · exact i.used p hp
  · simp only [List.mem_cons] at hp
    rcases hp with rfl | hp
    · exact List.mem_cons_self
    · exact List.mem_cons_of_mem _ (i.ever p hp)
  · simp only [List.mem_cons] at hx
    rcases hx with rfl | hx
    · exact List.mem_cons_self
    · exact List.mem_cons_of_mem _ (i.members x hx)

theorem step_inv {s t : S} (i : Inv s) (st : Step s t) : Inv t := by
  cases st with
  | run g adds o r f =>
    refine ⟨?_, fun x hx => ?_, i.receipt, i.reported, i.newest,
      fun p hp => List.mem_cons_of_mem _ (i.used p hp), i.ever, i.members⟩
    · intro x as hx
      simp only [Option.some.injEq, Prod.mk.injEq] at hx
      obtain ⟨rfl, -⟩ := hx
      exact ⟨rfl, List.mem_cons_self, List.mem_cons_self⟩
    · rw [r] at hx; cases hx
  | apply g adds o r =>
    obtain ⟨sg, gu, -⟩ := i.whole g adds o
    refine ⟨i.whole, ?_, fun _ => ⟨g, rfl⟩, fun _ => ⟨g, rfl⟩, ?_, ?_, ?_, ?_⟩
    · intro x hx
      simp only [Option.some.injEq] at hx
      subst hx
      exact ⟨List.mem_cons_self, List.mem_cons_self, sg⟩
    · intro x hx
      simp only [Option.some.injEq] at hx
      subst hx
      exact ⟨List.mem_cons_self, List.mem_cons_self, List.mem_cons_self⟩
    · intro p hp
      simp only [List.mem_cons] at hp
      rcases hp with rfl | hp
      · exact gu
      · exact i.used p hp
    · intro p hp
      simp only [List.mem_cons] at hp
      rcases hp with rfl | hp
      · exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (i.ever p hp)
    · intro a ha
      simp only [List.mem_cons, List.not_mem_nil, or_false] at ha
      subst ha
      exact List.mem_cons_self
  | refuse g adds o r =>
    exact ⟨fun _ _ hx => by simp at hx, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever,
      i.members⟩
  | answer x o r =>
    exact ⟨fun _ _ hx => by simp at hx, i.filed, i.receipt, fun _ => i.receipt r, i.newest, i.used,
      i.ever, i.members⟩
  | resend x o r =>
    exact ⟨fun _ _ hx => by simp at hx, i.filed, i.receipt, fun _ => i.receipt r, i.newest, i.used,
      i.ever, i.members⟩
  | corrupt =>
    refine ⟨fun g as hx => ?_, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever, i.members⟩
    have hx' : s.outbox = some (g, as) := hx
    obtain ⟨sg, gu, -⟩ := i.whole g as hx'
    exact ⟨sg, gu, by rw [hx']; exact List.mem_singleton_self g⟩
  | lost =>
    exact ⟨fun _ _ hx => by simp at hx, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever,
      i.members⟩
  | rederive d h =>
    exact ⟨i.whole, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever, i.members⟩
  | landAdd a n o w =>
    obtain ⟨u, e, m⟩ := cons_wrap (a := a) i w
    refine ⟨i.whole, fun x hx => ?_, i.receipt, i.reported, fun x hx => ?_, u, e, m⟩
    · obtain ⟨k, c, sg⟩ := i.filed x hx
      exact ⟨k, List.mem_cons_of_mem _ c, sg⟩
    · obtain ⟨a1, a2, a3⟩ := i.newest x hx
      exact ⟨a1, List.mem_cons_of_mem _ a2, List.mem_cons_of_mem _ a3⟩
  | cancel a r n =>
    exact ⟨i.whole, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever, i.members⟩
  | join a n w =>
    obtain ⟨u, e, m⟩ := cons_wrap (a := a) i w
    refine ⟨i.whole, fun x hx => ?_, i.receipt, i.reported, fun x hx => ?_, u, e, m⟩
    · obtain ⟨k, c, sg⟩ := i.filed x hx
      exact ⟨k, List.mem_cons_of_mem _ c, sg⟩
    · obtain ⟨a1, a2, a3⟩ := i.newest x hx
      exact ⟨a1, List.mem_cons_of_mem _ a2, List.mem_cons_of_mem _ a3⟩
  | remove a g' n m c w f =>
    have cm : creator ∈ s.members.filter (· != a) := by
      simp only [List.mem_filter, bne_iff_ne, ne_eq]
      exact ⟨(i.newest n w).2.2, fun e => c e.symm⟩
    refine ⟨fun x as hx => ?_, ?_, i.receipt, i.reported, ?_, ?_, ?_, ?_⟩
    · obtain ⟨sg, gu, gl⟩ := i.whole x as hx
      exact ⟨sg, List.mem_cons_of_mem _ gu, gl⟩
    · intro x hx
      obtain ⟨k, cw, sg⟩ := i.filed x hx
      exact ⟨List.mem_cons_of_mem _ k, List.mem_append_right _ cw, sg⟩
    · intro x hx
      simp only [Option.some.injEq] at hx
      subst hx
      exact ⟨List.mem_cons_self, List.mem_append_left _ (List.mem_map.2 ⟨creator, cm, rfl⟩), cm⟩
    · intro p hp
      rcases List.mem_append.1 hp with hp | hp
      · obtain ⟨x, _, e⟩ := List.mem_map.1 hp
        subst e
        exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (i.used p hp)
    · intro p hp
      rcases List.mem_append.1 hp with hp | hp
      · obtain ⟨x, hx, e⟩ := List.mem_map.1 hp
        subst e
        exact i.members x (List.mem_filter.1 hx).1
      · exact i.ever p hp
    · intro x hx
      exact i.members x (List.mem_filter.1 hx).1
  | addDevice d a =>
    exact ⟨i.whole, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever, i.members⟩
  | depart d =>
    exact ⟨i.whole, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever, i.members⟩

/-- What the deployment's membership rows and the device's debts keep in step. -/
structure Rows (s : S) : Prop where
  unfiled : s.row = none → s.rows = [] ∧ s.members = []
  keyedRow : ∀ g, s.row = some g → ∃ n, s.newest = some n
  filedRow : ∀ n, s.newest = some n → ∃ g, s.row = some g
  named : s.stale = false → ∀ a ∈ s.rows, a ∈ s.members ∨ a ∈ s.owed
  pending : s.stale = false → s.row = none → ∀ g as, s.outbox = some (g, as) → ∀ a ∈ as, a ∈ s.owed

theorem rows_step {s t : S} (j : Rows s) (st : Step s t) : Rows t := by
  cases st with
  | run g adds o r f =>
    have e := j.unfiled r
    refine ⟨fun _ => e, j.keyedRow, j.filedRow, fun _ a ha => by simp [e.1] at ha, ?_⟩
    intro _ _ x as hx a ha
    simp only [Option.some.injEq, Prod.mk.injEq] at hx
    obtain ⟨-, rfl⟩ := hx
    exact ha
  | apply g adds o r =>
    refine ⟨fun h => by simp at h, fun _ _ => ⟨g, rfl⟩, fun _ _ => ⟨g, rfl⟩, ?_,
      fun _ h => by simp at h⟩
    intro st a ha
    exact Or.inr (j.pending st r g adds o a ha)
  | refuse g adds o r =>
    have e := j.unfiled r
    exact ⟨fun _ => e, j.keyedRow, j.filedRow, fun _ a ha => by simp [e.1] at ha,
      fun _ _ _ _ hx => by simp at hx⟩
  | answer x o r =>
    exact ⟨j.unfiled, j.keyedRow, j.filedRow, j.named, fun _ _ _ _ hx => by simp at hx⟩
  | resend x o r =>
    exact ⟨j.unfiled, j.keyedRow, j.filedRow, j.named, fun _ _ _ _ hx => by simp at hx⟩
  | corrupt => exact ⟨j.unfiled, j.keyedRow, j.filedRow, fun h => by simp at h, fun h => by simp at h⟩
  | lost => exact ⟨j.unfiled, j.keyedRow, j.filedRow, fun h => by simp at h, fun h => by simp at h⟩
  | rederive d h =>
    have mem : ∀ a, a ∈ s.rows ++ (s.outbox.map Prod.snd).getD [] → a ∉ s.members →
        a ∈ s.unnamed := fun a ha m => List.mem_filter.2 ⟨ha, by simp [m]⟩
    refine ⟨j.unfiled, j.keyedRow, j.filedRow, fun _ a ha => ?_, fun _ r g as hx a ha => ?_⟩
    · by_cases m : a ∈ s.members
      · exact Or.inl m
      · exact Or.inr (mem a (List.mem_append_left _ ha) m)
    · have m : a ∉ s.members := by simp [(j.unfiled r).2]
      have hx' : s.outbox = some (g, as) := hx
      exact mem a (List.mem_append_right _ (by rw [hx']; exact ha)) m
  | landAdd a n o w =>
    obtain ⟨g, hg⟩ := j.filedRow n w
    refine ⟨(fun r => by rw [hg] at r; cases r), j.keyedRow, j.filedRow, fun st b hb => ?_,
      fun _ r => by rw [hg] at r; cases r⟩
    rcases j.named st b hb with m | m
    · exact Or.inl (List.mem_cons_of_mem _ m)
    · by_cases e : b = a
      · subst e; exact Or.inl List.mem_cons_self
      · exact Or.inr (List.mem_filter.2 ⟨m, by simp [e]⟩)
  | cancel a r n =>
    have filed : s.row ≠ none := fun e => by simp [(j.unfiled e).1] at r
    refine ⟨fun e => absurd e filed, j.keyedRow, j.filedRow, fun st b hb => ?_,
      fun _ e => absurd e filed⟩
    obtain ⟨hb, ne⟩ := List.mem_filter.1 hb
    rcases j.named st b hb with m | m
    · exact Or.inl m
    · exact Or.inr (List.mem_filter.2 ⟨m, ne⟩)
  | join a n w =>
    obtain ⟨g, hg⟩ := j.filedRow n w
    refine ⟨(fun r => by rw [hg] at r; cases r), j.keyedRow, j.filedRow, fun st b hb => ?_,
      fun _ r => by rw [hg] at r; cases r⟩
    simp only [List.mem_cons] at hb
    rcases hb with rfl | hb
    · exact Or.inl List.mem_cons_self
    · rcases j.named st b hb with m | m
      · exact Or.inl (List.mem_cons_of_mem _ m)
      · exact Or.inr m
  | remove a g' n m c w f =>
    obtain ⟨g, hg⟩ := j.filedRow n w
    refine ⟨(fun r => by rw [hg] at r; cases r), fun _ _ => ⟨g', rfl⟩, fun _ _ => ⟨g, hg⟩,
      fun st b hb => ?_, fun _ r => by rw [hg] at r; cases r⟩
    obtain ⟨hb, ne⟩ := List.mem_filter.1 hb
    rcases j.named st b hb with m | m
    · exact Or.inl (List.mem_filter.2 ⟨m, ne⟩)
    · exact Or.inr m
  | addDevice d a => exact ⟨j.unfiled, j.keyedRow, j.filedRow, j.named, j.pending⟩
  | depart d => exact ⟨j.unfiled, j.keyedRow, j.filedRow, j.named, j.pending⟩

theorem reach_inv {s : S} (h : Reach s) : Inv s := by
  induction h with
  | init => exact init_inv
  | step _ st ih => exact step_inv ih st

theorem reach_rows {s : S} (h : Reach s) : Rows s := by
  induction h with
  | init => exact ⟨fun _ => ⟨rfl, rfl⟩, fun _ h => by simp [S.init] at h,
      fun _ h => by simp [S.init] at h, fun _ a ha => by simp [S.init] at ha,
      fun _ _ _ _ h => by simp [S.init] at h⟩
  | step _ st ih => exact rows_step ih st

inductive Star : S → S → Prop
  | refl (s : S) : Star s s
  | tail {s t u : S} : Star s t → Step t u → Star s u

/-- While its carrier waits in the outbox, the record carries the root's own call and the
secret of its generation, kept by the device whether its keys are loaded or its store was emptied
by a corrupt end. -/
theorem whole {s : S} (h : Reach s) {g : Nat} {as : List Nat} (o : s.outbox = some (g, as)) :
    s.sealed = some g ∧ g ∈ s.secrets :=
  ⟨((reach_inv h).whole g as o).1, ((reach_inv h).whole g as o).2.2⟩

/-- After a corrupt end the carrier opens for its creator, whether or not it had applied: the
record restores its generation's secret, and a carrier applied is keyed and wrapped to the
creator's account on the deployment. -/
theorem corrupt_opens {s : S} (h : Reach s) {g : Nat} (sg : s.sealed = some g)
    (kept : s.outbox ≠ none ∨ s.row ≠ none) :
    let t : S := { s with secrets := (s.outbox.map Prod.fst).toList, owed := [], stale := true }
    g ∈ t.secrets ∨ (t.row = some g ∧ ∀ d, (d, creator) ∈ t.devices → t.opens d g) := by
  intro t
  have i := reach_inv h
  rcases kept with o | r
  · obtain ⟨⟨g', as⟩, ho⟩ := Option.ne_none_iff_exists'.1 o
    have e := (i.whole g' as ho).1
    rw [sg] at e
    simp only [Option.some.injEq] at e
    subst e
    left
    simp [t, ho]
  · obtain ⟨g', hg⟩ := Option.ne_none_iff_exists'.1 r
    obtain ⟨k, w, e⟩ := i.filed g' hg
    rw [sg] at e
    simp only [Option.some.injEq] at e
    subst e
    exact Or.inr ⟨hg, fun d hd => ⟨k, creator, hd, w⟩⟩

/-- The record in the outbox and the deployment's copy are sealed under one generation. -/
theorem sealed_once {s : S} (h : Reach s) {g g' : Nat} {as : List Nat}
    (o : s.outbox = some (g, as)) (r : s.row = some g') : g = g' := by
  have i := reach_inv h
  have a := (i.whole g as o).1
  have b := (i.filed g' r).2.2
  rw [a] at b
  exact Option.some.inj b

/-- Once the carrier is filed, no step seals it again under another generation. -/
theorem sealed_kept {s t : S} (h : Reach s) (st : Step s t) {g : Nat} (r : s.row = some g) :
    t.sealed = some g := by
  have b := ((reach_inv h).filed g r).2.2
  cases st with
  | run _ _ _ r' => rw [r] at r'; cases r'
  | _ => exact b

/-- A record reported applied has its row filed under a keyed generation that every device of the
creator's account opens, whichever device the author used and whatever its store does. -/
theorem reported_opens {s : S} (h : Reach s) (r : s.reported = true) :
    ∃ g, s.row = some g ∧ ∀ d, (d, creator) ∈ s.devices → s.opens d g := by
  have i := reach_inv h
  obtain ⟨g, hg⟩ := i.reported r
  obtain ⟨k, w, -⟩ := i.filed g hg
  exact ⟨g, hg, fun d hd => ⟨k, creator, hd, w⟩⟩

/-- No root is filed without its first `Key`: there is no staged state for a fresh root. -/
theorem never_staged {s : S} (h : Reach s) {g : Nat} (r : s.row = some g) : g ∈ s.keyed :=
  ((reach_inv h).filed g r).1

/-- The oracle tape main fails (`[invite 0 sealed, stall 0, serve 0, empty 0, quiet]`): no
reachable state holds a settled root without its creator's `Key`, whatever the author's store does
after. -/
theorem settled_keyed {s : S} (h : Reach s) (r : s.receipt = true) :
    ∃ g, s.row = some g ∧ g ∈ s.keyed ∧ (g, creator) ∈ s.wraps := by
  have i := reach_inv h
  obtain ⟨g, hg⟩ := i.receipt r
  exact ⟨g, hg, (i.filed g hg).1, (i.filed g hg).2.1⟩

/-- Another device of the creator's account, or any member's, appending an `Add` or `Invite`
wraps a generation already keyed to the creator: no append meets a staged generation a later
`Remove` could taint. -/
theorem joins_keyed {s : S} (h : Reach s) {n : Nat} (w : s.newest = some n) :
    n ∈ s.keyed ∧ (n, creator) ∈ s.wraps :=
  ⟨((reach_inv h).newest n w).1, ((reach_inv h).newest n w).2.1⟩

/-- No step rewrites a filed row: nothing the deployment holds is resealed. -/
theorem row_kept {s t : S} (st : Step s t) {g : Nat} (r : s.row = some g) : t.row = some g := by
  cases st with
  | apply _ _ _ r' => rw [r] at r'; cases r'
  | _ => exact r

/-- A refusal refuses the whole record: no row, root, `Key` or wrap is filed. -/
theorem refused_whole {s t : S} {g : Nat} {as : List Nat} (o : s.outbox = some (g, as))
    (r : s.row = none) (e : t = { s with outbox := none, owed := [] }) :
    Step s t ∧ t.row = none ∧ t.keyed = s.keyed ∧ t.wraps = s.wraps := by
  subst e
  exact ⟨Step.refuse s g as o r, r, rfl, rfl⟩

/-- A resend is answered from the receipt: the deployment's state is the one the first apply left. -/
theorem resend_reruns {s t : S} {x : Nat × List Nat} (o : s.outbox = some x)
    (r : s.receipt = true) (e : t = { s with outbox := none, reported := true }) :
    Step s t ∧ t.row = s.row ∧ t.keyed = s.keyed ∧ t.wraps = s.wraps := by
  subst e
  exact ⟨Step.resend s x o r, rfl, rfl, rfl⟩

/-- A removed member holds no wrap of the generation its removal keys. -/
theorem removed_unwrapped {s : S} (h : Reach s) {a g' : Nat} (f : g' ∉ s.used) :
    (g', a) ∉ ((s.members.filter (· != a)).map (fun m => (g', m)) ++ s.wraps) := by
  have i := reach_inv h
  intro hp
  rcases List.mem_append.1 hp with hp | hp
  · obtain ⟨x, hx, e⟩ := List.mem_map.1 hp
    simp only [Prod.mk.injEq] at e
    obtain ⟨_, rfl⟩ := e
    simp [List.mem_filter] at hx
  · exact f (i.used _ hp)

/-- A member the creating run added and the app removed before its `Add` landed was never named,
so it holds no wrap. -/
theorem cancelled_unwrapped {s : S} (h : Reach s) {a : Nat} (n : a ∉ s.ever) :
    ∀ g, (g, a) ∉ s.wraps := fun _ hp => n ((reach_inv h).ever _ hp)

/-- While no emptied store is unrederived, every membership row the deployment holds is named by
the log or owed an `Add`: the carrier's settling drops no debt. -/
theorem rows_owed {s : S} (h : Reach s) (st : s.stale = false) {a : Nat} (r : a ∈ s.rows) :
    a ∈ s.members ∨ a ∈ s.owed :=
  (reach_rows h).named st a r

/-- Every membership row the deployment holds can be named, whatever store was emptied or lost:
a device of the creator's account derives its debt from the row and appends its `Add`. -/
theorem named_reachable {s : S} (h : Reach s) {a d : Nat} (r : a ∈ s.rows)
    (dv : (d, creator) ∈ s.devices) : ∃ t, Star s t ∧ a ∈ t.members := by
  by_cases m : a ∈ s.members
  · exact ⟨s, Star.refl s, m⟩
  have j := reach_rows h
  obtain ⟨g, hg⟩ : ∃ g, s.row = some g := by
    cases e : s.row with
    | none => rw [(j.unfiled e).1] at r; cases r
    | some g => exact ⟨g, rfl⟩
  obtain ⟨n, hn⟩ := j.keyedRow g hg
  let s1 : S := { s with owed := s.unnamed, stale := false }
  have o : a ∈ s1.owed := List.mem_filter.2 ⟨List.mem_append_left _ r, by simp [m]⟩
  exact ⟨_, Star.tail (Star.tail (Star.refl s) (Step.rederive s d dv)) (Step.landAdd s1 a n o hn),
    List.mem_cons_self⟩

/-!
## What a queued write keeps

Round 4 states the rule the carrier above is one case of (owner, 2026-12-23): a queued write
keeps, in its own commit, everything only its device holds that its replay needs for its value to
open. That is the root its run signed, keyless or keyed (`docs/spec/sync/keys.yaml, Borne`), the
generation's `Key` and secret when keyed, and the writer's sender record (Sender). The `Add`s a run
owes are not kept: `rederive` above derives them again. A root, a `Key` and a sender record are
entries the deployment appends and a peer may carry, so they ride the write's push. The generation's
secret is the device's alone. A push, a peer's carried copy (`docs/spec/sync/peers.yaml, Carried`)
and a `rejected` revision (`docs/spec/storage/outbox.md, Kept`) see the item through `Item.sent`,
which holds no secret, and a settlement drops the item whichever way the write settles.

Today's design (`Design.later`) holds what a run signed in memory until the turn's keep step writes
it to the keyring store, which a corrupt end empties. Its failures are reproduced. A corrupt end
files the write with nothing its value needs (`later_unrooted`, seed 163, keyed or keyless). A
process end between the run's commit and the keep step files it under a fresh root, which opens
none of the run's values (`later_reminted`). The kept design lays the item in the write's own
commit. It files every write with exactly what its run signed, on every trace of runs, keep steps,
process ends, corrupt ends, key loads, peer carries and settlements (`kept_whole`). No secret
leaves the device (`kept_secretless`), and a settled write's item is gone (`kept_dropped`).

Each write's needs are its own here. Two facts the model takes from the spec rules it cites. First,
an entry two queued writes need, such as a rekey's `Key` that several writes are sealed under,
rides the item of each, and the deployment skips an entry its log already holds, never appending
it again (`docs/spec/sync/keys.yaml, Ordered`); a sender seals under a rekeyed generation only once
its `Key` is ordered (Sender), so that `Key` is always filed already. Second, a write sealed to a row
a refused write inserted is refused too, since a sealed write lands only on a row that stands with
its root (`docs/spec/fields/sealed.yaml, Rooted`); a plain write that only reads that row runs as
Convex runs it. Neither appears as a step.
-/

namespace Kept

/-- An entry a write's replay needs the deployment to hold for its value to open: the root its run
`w` signed, a root signed again later in place of a lost one, a generation's `Key`, or a writer's
sender record under a generation. -/
inductive Fact where
  | root (w : Nat)
  | fresh (w : Nat)
  | key (g : Nat)
  | sender (g w : Nat)
  deriving DecidableEq, Repr

/-- What a write keeps: the entries its replay sends, and its generation's secret when keyed. -/
structure Item where
  facts : List Fact
  secret : Option Nat
  deriving DecidableEq, Repr

/-- The item as a push, a peer's carried copy and a `rejected` revision see it. -/
def Item.sent (i : Item) : Item := { i with secret := none }

inductive Design where
  | later
  | kept
  deriving DecidableEq, Repr

structure D where
  /-- The queued writes in push order, each with the item its commit laid, if any. -/
  outbox : List (Nat × Option Item)
  /-- Items a run signed, in memory until the turn's keep step. -/
  session : List (Nat × Item)
  /-- Items the keyring store holds. -/
  store : List (Nat × Item)
  loaded : Bool
  /-- What each run needs filed, fixed when it runs. -/
  needs : List (Nat × List Fact)
  /-- What left the device: pushes and peers' carried copies. -/
  wire : List (Nat × Item)
  /-- What the deployment filed with each write it applied. -/
  filed : List (Nat × List Fact)
  /-- The writes kept as `rejected` revisions. -/
  rejected : List Nat
  deriving DecidableEq, Repr

def D.init : D := ⟨[], [], [], true, [], [], [], []⟩

inductive Act where
  /-- A run commits write `w`, a new one, and signs `i`, its keys loaded. -/
  | run (w : Nat) (i : Item)
  /-- The turn's keep step writes what memory holds to the keyring store. -/
  | keep
  /-- The process ends: memory is gone, the store and the outbox stay. -/
  | crash
  /-- A corrupt end: the store emptied, the outbox kept. -/
  | corrupt
  | load
  /-- A peer carries the first queued write's record. -/
  | carry
  /-- The first queued write is pushed, applied or refused. -/
  | push (ok : Bool)
  deriving DecidableEq, Repr

/-- What a push of `w` holds when its commit laid no item: what memory or the store holds, else a
root signed again when keys are loaded, else nothing. -/
def found (s : D) (w : Nat) : Item :=
  match (s.session ++ s.store).find? (·.1 = w) with
  | some p => p.2
  | none => if s.loaded then ⟨[.fresh w], none⟩ else ⟨[], none⟩

def item (s : D) (w : Nat) : Option Item → Item
  | some i => i
  | none => found s w

def step (d : Design) (s : D) : Act → D
  | .run w i =>
    if s.loaded ∧ w ∉ s.needs.map Prod.fst then
      match d with
      | .later => { s with outbox := s.outbox ++ [(w, none)], session := s.session ++ [(w, i)],
                           needs := s.needs ++ [(w, i.facts)] }
      | .kept => { s with outbox := s.outbox ++ [(w, some i)], needs := s.needs ++ [(w, i.facts)] }
    else s
  | .keep => { s with store := s.store ++ s.session, session := [] }
  | .crash => { s with session := [], loaded := false }
  | .corrupt => { s with session := [], store := [], loaded := false }
  | .load => { s with loaded := true }
  | .carry =>
    match s.outbox with
    | [] => s
    | (w, o) :: _ => { s with wire := s.wire ++ [(w, (item s w o).sent)] }
  | .push ok =>
    match s.outbox with
    | [] => s
    | (w, o) :: rest =>
      let i := item s w o
      { s with
        outbox := rest
        session := s.session.filter (·.1 ≠ w)
        store := s.store.filter (·.1 ≠ w)
        wire := s.wire ++ [(w, i.sent)]
        filed := if ok then s.filed ++ [(w, i.facts)] else s.filed
        rejected := if ok then s.rejected else s.rejected ++ [w] }

def trace (d : Design) (acts : List Act) : D := acts.foldl (step d) D.init

/-- A keyed write: its root, its generation's `Key` and its sender record, and the secret. -/
def keyedItem : Item := ⟨[.root 0, .key 0, .sender 0 0], some 0⟩

/-- A keyless write: its root alone, and no secret. -/
def keylessItem : Item := ⟨[.root 0], none⟩

/-- Seed 163: a corrupt end after the keep step files the write with nothing its value needs. -/
theorem later_unrooted :
    (trace .later [.run 0 keyedItem, .keep, .corrupt, .push true]).filed = [(0, [])] ∧
    (trace .later [.run 0 keylessItem, .keep, .corrupt, .push true]).filed = [(0, [])] := by
  decide

/-- A process end between the run's commit and the keep step: the write is filed under a root
signed again, which opens none of its values. -/
theorem later_reminted :
    (trace .later [.run 0 keyedItem, .crash, .load, .push true]).filed = [(0, [.fresh 0])] := by
  decide

/-- What the kept design holds: memory is never used, every queued write has its item, the
queue names each write once, the deployment filed only what runs signed, and nothing that left the
device holds a secret. -/
structure Inv (s : D) : Prop where
  session : s.session = []
  queued : ∀ p ∈ s.outbox, ∃ i, p.2 = some i ∧ (p.1, i.facts) ∈ s.needs
  once : (s.outbox.map Prod.fst).Nodup
  fresh : ∀ p ∈ s.outbox, p.1 ∈ s.needs.map Prod.fst
  filed : ∀ p ∈ s.filed, p ∈ s.needs
  wire : ∀ p ∈ s.wire, p.2.secret = none

theorem inv_init : Inv D.init := ⟨rfl, by simp [D.init], by simp [D.init], by simp [D.init],
  by simp [D.init], by simp [D.init]⟩

theorem sent_secret (i : Item) : i.sent.secret = none := rfl

theorem kept_step (s : D) (a : Act) (h : Inv s) : Inv (step .kept s a) := by
  obtain ⟨hs, hq, hn, hf, hd, hw⟩ := h
  cases a with
  | run w i =>
    simp only [step]
    split
    · rename_i g
      refine ⟨hs, ?_, ?_, ?_, ?_, hw⟩
      · intro p hp
        simp only [List.mem_append, List.mem_singleton] at hp
        rcases hp with hp | rfl
        · obtain ⟨j, e, m⟩ := hq p hp
          exact ⟨j, e, List.mem_append_left _ m⟩
        · exact ⟨i, rfl, List.mem_append_right _ (List.mem_singleton_self _)⟩
      · rw [List.map_append, List.nodup_append]
        refine ⟨hn, by simp, ?_⟩
        intro x hx y hy e
        simp only [List.map_cons, List.map_nil, List.mem_singleton] at hy
        obtain ⟨p, hp, rfl⟩ := List.mem_map.1 hx
        exact g.2 (hy ▸ e ▸ hf p hp)
      · intro p hp
        simp only [List.mem_append, List.mem_singleton] at hp
        rcases hp with hp | rfl
        · exact List.map_append .. ▸ List.mem_append_left _ (hf p hp)
        · simp
      · exact fun p hp => List.mem_append_left _ (hd p hp)
    · exact ⟨hs, hq, hn, hf, hd, hw⟩
  | keep => exact ⟨rfl, hq, hn, hf, hd, hw⟩
  | crash => exact ⟨rfl, hq, hn, hf, hd, hw⟩
  | corrupt => exact ⟨rfl, hq, hn, hf, hd, hw⟩
  | load => exact ⟨hs, hq, hn, hf, hd, hw⟩
  | carry =>
    simp only [step]
    split
    · exact ⟨hs, hq, hn, hf, hd, hw⟩
    · refine ⟨hs, hq, hn, hf, hd, ?_⟩
      intro p hp
      simp only [List.mem_append, List.mem_singleton] at hp
      rcases hp with hp | rfl
      · exact hw p hp
      · exact sent_secret _
  | push ok =>
    simp only [step]
    split
    · exact ⟨hs, hq, hn, hf, hd, hw⟩
    · rename_i w o rest ho
      obtain ⟨i, e, m⟩ := hq (w, o) (by simp [ho])
      simp only at e
      subst e
      rw [ho] at hn
      refine ⟨by simp [hs], fun p hp => hq p (by simp [ho, hp]), (List.nodup_cons.1 hn).2,
        fun p hp => hf p (by simp [ho, hp]), ?_, ?_⟩
      · intro p hp
        split at hp
        · simp only [List.mem_append, List.mem_singleton] at hp
          rcases hp with hp | rfl
          · exact hd p hp
          · exact m
        · exact hd p hp
      · intro p hp
        simp only [List.mem_append, List.mem_singleton] at hp
        rcases hp with hp | rfl
        · exact hw p hp
        · exact sent_secret _

theorem kept_inv (acts : List Act) : Inv (trace .kept acts) := by
  unfold trace
  suffices ∀ s, Inv s → Inv (acts.foldl (step .kept) s) from this _ inv_init
  induction acts with
  | nil => exact fun _ h => h
  | cons a rest ih => exact fun s h => ih _ (kept_step s a h)

/-- Every write the deployment files carries exactly what its run signed: its root as signed,
its `Key` and its sender record, whatever process or corrupt end came between. -/
theorem kept_whole (acts : List Act) : ∀ p ∈ (trace .kept acts).filed, p ∈ (trace .kept acts).needs :=
  (kept_inv acts).filed

/-- No push or peer's carried copy holds a generation's secret, and a `rejected` revision names
its write alone. -/
theorem kept_secretless (acts : List Act) : ∀ p ∈ (trace .kept acts).wire, p.2.secret = none :=
  (kept_inv acts).wire

/-- A write pushed, applied or refused, leaves no item in the outbox. -/
theorem kept_dropped (acts : List Act) (ok : Bool) (w : Nat) (o : Option Item) (rest)
    (h : (trace .kept acts).outbox = (w, o) :: rest) :
    w ∉ (step .kept (trace .kept acts) (.push ok)).outbox.map Prod.fst := by
  have n := (kept_inv acts).once
  rw [h] at n
  simp only [step, h]
  exact (List.nodup_cons.1 n).1

/-- The keep step writes nothing a kept write needs: memory never holds an item. -/
theorem kept_keep_idle (acts : List Act) : (trace .kept acts).session = [] :=
  (kept_inv acts).session

end Kept

end Embedded.Rode
