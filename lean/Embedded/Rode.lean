/-!
# A fresh root's first `Key` rides the root

A fresh audience root names one member, its creator's account (`docs/spec/sync/keys.yaml,
Keyring`, `Root{name, member, public}`), and only a device's own fresh root is sealed under before
its first `Key` (Rooted; a successor's seals wait until it is adopted, Succeeded). So the root's own
call carries, besides the root, that root's first `Key`, wrapped to the creator's account alone,
and the creator's sender record: a constant few rows whatever the audience's size, appended in the
transaction that replays the carrier's insert (Borne). Every other member, those the creating run
adds included, joins after it as an `Add` carrying its wrap of the newest generation (Added).

The run that inserts the carrier signs the three and keeps them at its commit as one value, the
root's own call (`S.kept`), so a device whose keys are not loaded sends it whole from the kept
bytes and no state holds one without the others (`kept_whole`). The deployment files the carrier's
rows, the root, the `Key`, the wrap and the sender record together or refuses them all
(`refused_whole`); a reply lost is answered from its receipt, rerunning nothing (`resend_reruns`).
The wrap is to the creator's account, the generation of its account log every device of that
account holds, never to one device (Recipient), so the author's device lost right after the call
leaves every other device of the account opening the carrier (`reported_opens`).

What is proved: a record reported applied has its row filed under a keyed generation every device
of the creator's account opens (`reported_opens`); no root is ever filed without its `Key`
(`never_staged`); no step rewrites a filed row (`row_kept`); a removed member holds no wrap of the
generation its removal keys (`removed_unwrapped`); a member the creating run added and the app
removed before its `Add` landed never holds a wrap (`cancelled_unwrapped`); no settled root lacks
its creator's `Key`, the oracle tape main fails (`settled_keyed`); and an `Add` or `Invite` another
device of the creator's account signs, which an app can make before main's first `Key` lands,
wraps a generation already keyed (`joins_keyed`).

The four rounds before it fail where this holds: `Recovered` round 1 reported a copy under a dead
generation (here `reported_opens`); round 2 relabelled a copy whose answer was lost and could
reseal over a newer write, and `Awaited` round 3 resent the carrier, answered from its receipt or
applied twice (here `resend_reruns` and `row_kept`: nothing is resealed); `Awaited` round 4 let a
removed member open later writes, wedged a root in `staged` and had no step for a refused first
`Key` (here `removed_unwrapped`, `never_staged`, `refused_whole`).
-/

namespace Embedded.Rode

/-- The creator's account, the `account` member the root names. -/
def creator : Nat := 0

structure S where
  /-- The root's own call kept at the carrier's commit: the root, the first `Key` of this
  generation wrapped to the creator's account, and the creator's sender record. -/
  kept : Option Nat
  /-- The carrier's record in the outbox, sealed under this generation. -/
  outbox : Option Nat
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
  /-- Accounts the creating run's membership rows add, their `Add`s not yet appended. -/
  owed : List Nat
  used : List Nat

def S.init : S :=
  ⟨none, none, false, none, false, [], none, [], [(0, creator)], [], [], [], []⟩

def S.opens (s : S) (d g : Nat) : Prop := g ∈ s.keyed ∧ ∃ a, (d, a) ∈ s.devices ∧ (g, a) ∈ s.wraps

inductive Step : S → S → Prop
  | run (s : S) (g : Nat) (adds : List Nat) (k : s.kept = none) (o : s.outbox = none)
      (r : s.row = none) (f : g ∉ s.used) :
      Step s { s with kept := some g, outbox := some g, owed := adds, used := g :: s.used }
  | apply (s : S) (g : Nat) (o : s.outbox = some g) (k : s.kept = some g) (r : s.row = none) :
      Step s { s with row := some g, receipt := true, keyed := g :: s.keyed, newest := some g,
                      wraps := (g, creator) :: s.wraps, members := [creator],
                      ever := creator :: s.ever }
  | refuse (s : S) (g : Nat) (o : s.outbox = some g) (r : s.row = none) :
      Step s { s with kept := none, outbox := none, owed := [] }
  | answer (s : S) (g : Nat) (o : s.outbox = some g) (r : s.receipt = true) :
      Step s { s with kept := none, outbox := none, reported := true }
  | resend (s : S) (g : Nat) (o : s.outbox = some g) (r : s.receipt = true) :
      Step s { s with kept := none, outbox := none, reported := true }
  | storeLoss (s : S) : Step s { s with kept := none, outbox := none, owed := [] }
  | landAdd (s : S) (a n : Nat) (o : a ∈ s.owed) (w : s.newest = some n) :
      Step s { s with members := a :: s.members, ever := a :: s.ever,
                      wraps := (n, a) :: s.wraps, owed := s.owed.filter (· != a) }
  | cancel (s : S) (a : Nat) (o : a ∈ s.owed) : Step s { s with owed := s.owed.filter (· != a) }
  /-- An `Add` or an `Invite`'s escrow another device signs, of the creator's account or another
  member's: the log takes it only past the root, so it wraps the newest keyed generation. -/
  | join (s : S) (a n : Nat) (w : s.newest = some n) :
      Step s { s with members := a :: s.members, ever := a :: s.ever, wraps := (n, a) :: s.wraps }
  | remove (s : S) (a g' n : Nat) (m : a ∈ s.members) (c : a ≠ creator) (w : s.newest = some n)
      (f : g' ∉ s.used) :
      Step s { s with members := s.members.filter (· != a), keyed := g' :: s.keyed,
                      newest := some g', used := g' :: s.used,
                      wraps := (s.members.filter (· != a)).map (fun m => (g', m)) ++ s.wraps }
  | addDevice (s : S) (d a : Nat) : Step s { s with devices := (d, a) :: s.devices }
  | depart (s : S) (d : Nat) : Step s { s with devices := s.devices.filter (·.1 != d) }

inductive Reach : S → Prop
  | init : Reach S.init
  | step {s t : S} : Reach s → Step s t → Reach t

structure Inv (s : S) : Prop where
  whole : ∀ g, s.outbox = some g → s.kept = some g ∧ g ∈ s.used
  filed : ∀ g, s.row = some g → g ∈ s.keyed ∧ (g, creator) ∈ s.wraps
  receipt : s.receipt = true → ∃ g, s.row = some g
  reported : s.reported = true → ∃ g, s.row = some g
  newest : ∀ n, s.newest = some n → n ∈ s.keyed ∧ (n, creator) ∈ s.wraps ∧ creator ∈ s.members
  used : ∀ p ∈ s.wraps, p.1 ∈ s.used
  ever : ∀ p ∈ s.wraps, p.2 ∈ s.ever
  members : ∀ a ∈ s.members, a ∈ s.ever

theorem init_inv : Inv S.init := by
  constructor <;> simp [S.init]

theorem step_inv {s t : S} (i : Inv s) (st : Step s t) : Inv t := by
  cases st with
  | run g adds k o r f =>
    refine ⟨?_, i.filed, i.receipt, i.reported, i.newest, fun p hp => List.mem_cons_of_mem _ (i.used p hp),
      i.ever, i.members⟩
    intro x hx
    simp only [Option.some.injEq] at hx
    subst hx
    exact ⟨rfl, List.mem_cons_self⟩
  | apply g o k r =>
    have gu := (i.whole g o).2
    refine ⟨fun x hx => i.whole x hx, ?_, fun _ => ⟨g, rfl⟩, fun _ => ⟨g, rfl⟩, ?_, ?_, ?_, ?_⟩
    · intro x hx
      simp only [Option.some.injEq] at hx
      subst hx
      exact ⟨List.mem_cons_self, List.mem_cons_self⟩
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
  | refuse g o r =>
    exact ⟨fun x hx => by simp at hx, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever,
      i.members⟩
  | answer g o r =>
    exact ⟨fun x hx => by simp at hx, i.filed, i.receipt, fun _ => i.receipt r, i.newest, i.used,
      i.ever, i.members⟩
  | resend g o r =>
    exact ⟨fun x hx => by simp at hx, i.filed, i.receipt, fun _ => i.receipt r, i.newest, i.used,
      i.ever, i.members⟩
  | storeLoss =>
    exact ⟨fun x hx => by simp at hx, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever,
      i.members⟩
  | landAdd a n o w =>
    have nu : n ∈ s.used := i.used (n, creator) (i.newest n w).2.1
    refine ⟨i.whole, fun x hx => ⟨(i.filed x hx).1, List.mem_cons_of_mem _ (i.filed x hx).2⟩,
      i.receipt, i.reported, ?_, ?_, ?_, ?_⟩
    · intro x hx
      obtain ⟨a1, a2, a3⟩ := i.newest x hx
      exact ⟨a1, List.mem_cons_of_mem _ a2, List.mem_cons_of_mem _ a3⟩
    · intro p hp
      simp only [List.mem_cons] at hp
      rcases hp with rfl | hp
      · exact nu
      · exact i.used p hp
    · intro p hp
      simp only [List.mem_cons] at hp
      rcases hp with rfl | hp
      · exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (i.ever p hp)
    · intro x hx
      simp only [List.mem_cons] at hx
      rcases hx with rfl | hx
      · exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (i.members x hx)
  | cancel a o =>
    exact ⟨i.whole, i.filed, i.receipt, i.reported, i.newest, i.used, i.ever, i.members⟩
  | join a n w =>
    have nu : n ∈ s.used := i.used (n, creator) (i.newest n w).2.1
    refine ⟨i.whole, fun x hx => ⟨(i.filed x hx).1, List.mem_cons_of_mem _ (i.filed x hx).2⟩,
      i.receipt, i.reported, ?_, ?_, ?_, ?_⟩
    · intro x hx
      obtain ⟨a1, a2, a3⟩ := i.newest x hx
      exact ⟨a1, List.mem_cons_of_mem _ a2, List.mem_cons_of_mem _ a3⟩
    · intro p hp
      simp only [List.mem_cons] at hp
      rcases hp with rfl | hp
      · exact nu
      · exact i.used p hp
    · intro p hp
      simp only [List.mem_cons] at hp
      rcases hp with rfl | hp
      · exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (i.ever p hp)
    · intro x hx
      simp only [List.mem_cons] at hx
      rcases hx with rfl | hx
      · exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (i.members x hx)
  | remove a g' n m c w f =>
    have cm : creator ∈ s.members.filter (· != a) := by
      simp only [List.mem_filter, bne_iff_ne, ne_eq]
      exact ⟨(i.newest n w).2.2, fun e => c e.symm⟩
    refine ⟨fun x hx => ⟨(i.whole x hx).1, List.mem_cons_of_mem _ (i.whole x hx).2⟩, ?_, i.receipt,
      i.reported, ?_, ?_, ?_, ?_⟩
    · intro x hx
      exact ⟨List.mem_cons_of_mem _ (i.filed x hx).1, List.mem_append_right _ (i.filed x hx).2⟩
    · intro x hx
      simp only [Option.some.injEq] at hx
      subst hx
      refine ⟨List.mem_cons_self, List.mem_append_left _ ?_, cm⟩
      exact List.mem_map.2 ⟨creator, cm, rfl⟩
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

theorem reach_inv {s : S} (h : Reach s) : Inv s := by
  induction h with
  | init => exact init_inv
  | step _ st ih => exact step_inv ih st

/-- The root's own call is kept whole while its carrier waits in the outbox, so a device whose keys
are not loaded sends the root, its first `Key` and the sender record together from kept bytes. -/
theorem kept_whole {s : S} (h : Reach s) {g : Nat} (o : s.outbox = some g) : s.kept = some g :=
  ((reach_inv h).whole g o).1

/-- A record reported applied has its row filed under a keyed generation that every device of the
creator's account opens, whichever device the author used and whether its store survives. -/
theorem reported_opens {s : S} (h : Reach s) (r : s.reported = true) :
    ∃ g, s.row = some g ∧ ∀ d, (d, creator) ∈ s.devices → s.opens d g := by
  have i := reach_inv h
  obtain ⟨g, hg⟩ := i.reported r
  obtain ⟨k, w⟩ := i.filed g hg
  exact ⟨g, hg, fun d hd => ⟨k, creator, hd, w⟩⟩

/-- No root is filed without its first `Key`: there is no staged state for a fresh root. -/
theorem never_staged {s : S} (h : Reach s) {g : Nat} (r : s.row = some g) : g ∈ s.keyed :=
  ((reach_inv h).filed g r).1

/-- The planted tape (`[invite 0 sealed, stall 0, serve 0, empty 0, quiet]`): no reachable state
holds a settled root without its creator's `Key`, whatever the author's store does after. -/
theorem settled_keyed {s : S} (h : Reach s) (r : s.receipt = true) :
    ∃ g, s.row = some g ∧ g ∈ s.keyed ∧ (g, creator) ∈ s.wraps := by
  have i := reach_inv h
  obtain ⟨g, hg⟩ := i.receipt r
  exact ⟨g, hg, i.filed g hg⟩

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
theorem refused_whole {s t : S} {g : Nat} (o : s.outbox = some g) (r : s.row = none)
    (e : t = { s with kept := none, outbox := none, owed := [] }) :
    Step s t ∧ t.row = none ∧ t.keyed = s.keyed ∧ t.wraps = s.wraps := by
  subst e
  exact ⟨Step.refuse s g o r, r, rfl, rfl⟩

/-- A resend is answered from the receipt: the deployment's state is the one the first apply left. -/
theorem resend_reruns {s t : S} {g : Nat} (o : s.outbox = some g) (r : s.receipt = true)
    (e : t = { s with kept := none, outbox := none, reported := true }) :
    Step s t ∧ t.row = s.row ∧ t.keyed = s.keyed ∧ t.wraps = s.wraps := by
  subst e
  exact ⟨Step.resend s g o r, rfl, rfl, rfl⟩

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

end Embedded.Rode
