/-!
# A push answered `reseal` seals again under the newest generation its device holds

The executable model of `docs/spec/sync/keys.yaml, Resealed` for a push whose sealed values name a
sender handle no record under the keyring's newest generation names. The deployment decides, in the
transaction serving the push, from one read of whether its newest generation seats the account:
seated, it answers `reseal` naming that generation and files nothing, as it answers `stale`
(`docs/spec/sync/push.yaml`, Resent), so the record's counter stays unanswered; not seated, it files
the refusal `moved` at once, which spends the counter, and the device keeps its `rejected` revision
from that receipt (principles.NoLoss), as plain Convex refuses a write its member no longer may make
at the moment it runs. A later re-add does not reopen a filed refusal. The device judges nothing
about refusal. The generation a `reseal` names is the deployment's value and says only how far to
load: once the device holds it, it seals the outboxed push again under the newest generation it
holds, where its verified log seats its account, in one store commit that replaces its sealed values
and keeps its id, seed, counter and place, and sends it again; where that generation does not seat
it, it sends the record as it was and the deployment decides. So no deployment chooses whom a
device's values reach (principles.Reach; Sender): a `reseal` naming an older generation, one still
seating a member removed since, is modelled as `forge`.

One outbox item is one variant of `Item`, each a state its store keeps: sealed under a generation,
asked, answered, waiting for a generation's load, waiting for its keys' unlock, rejected or applied.
The deployment keeps the keyring's generations, each the accounts it seats, and files at most one
outcome of the counter (`filed`): applied or refused, with the claim it ran under
(`docs/spec/mutations/admission.yaml`, Claim), here the generation its record is sealed under, since
sealing again changes the record's bytes and nothing else. It answers a filed counter from its
receipt when the claim agrees and `reclaimed` when it differs (Resend). The device holds the log's
prefix it has loaded (`known`), and a load brings the next generation. Its keys can be locked
(`lock`): opening the old envelope and sealing under the named generation both need them, so an
answer delivered while they are locked waits for the unlock, a load waits for it too, and a wait for
a load becomes a wait for the unlock. A request or answer the wire loses, or a relaunch, leaves the
item as its store kept it (`drop`): the device sends it again, the same bytes, which needs no key.

What is proved, under the invariant every reachable state keeps (`inv_run`):
- A filed refusal is true: the newest generation at its filing does not seat the account
  (`refused_true`); the deployment's verdict alone rejects, the device never (`rejected_filed`).
- A resealed push is sealed under the newest generation its device had loaded, whatever the
  `reseal` named (`resealed_newest`, `forged_older`, `forged_unseated`). An honest `reseal` names a
  generation newer than the push's that seats the account (`reseal_newer`), a push sealed under the
  newest by a seated account is never answered `reseal` (`newest_accepted`), and sealing again only
  moves to a newer generation (`resealed_newer`). The resend names the generation the `reseal` it
  answers named, and the deployment files `moved` for a resend still carrying a value under an
  older one, which its device could not open to seal again (`unsealed_refused`, `lacked_moved`); a relaunch forgets it (`drop_forgets`), which costs one
  round, the deployment answering `reseal` again and the resend after it ending `moved`
  (`relaunched_moved`), so
  a `reseal` answering a resend names a newer generation than the one before (`reseal_rises`):
  each `reseal` after the first follows a re-key (`raced`), and the loop ends once the keyring
  stops re-keying.
- The counter's outcome is filed once and never changes (`filed_stays`); a resend of the record
  filed answers its receipt (`replayed`), and `reclaimed` is never answered (`never_reclaimed`), so
  a resealed record is the same record under its mutation id.
- A push waiting for a load changes on a load or a lock alone (`waits_until_load`), and the load of
  the generation it names seals it again or sends it as it was (`load_ends`), a load the invariant
  keeps enabled. A push waiting
  for its keys changes on the unlock alone (`locked_until_unlock`), and the unlock ends that wait
  (`unlock_ends`).
- A rejected or applied push has its outcome filed (`rejected_filed`, `applied_filed`), and every
  generation a push is sealed under seats the device's account (`sealed_member`).
Every envelope a push lays has a place its device can open it at (`docs/spec/fields/sealed.yaml`,
Call, Bound): an after-image by its table and field, a sealed argument declaring an audience by its
declaration and the row its audience argument names, and one declaring none by the equal bytes of
the field its run wrote it to, since a run that wrote it to no row is refused and lays nothing. So
the device can seal every value under a `reseal`'s keyring again, and the model's one item stands
for all of them: `settle` moves every value of the keyring to `known - 1`, whatever older
generations they were under, so the deployment's test is whether any value is under an older
generation. One `log` is one keyring, and a push sealing to several audiences is decided per
keyring and folded over the record: the deployment files `moved` if any keyring's newest generation
does not seat the account, otherwise answers `reseal` if any value is under an older generation of
its keyring, naming each such handle with its own keyring's newest, and otherwise applies; one
refusal covers the whole record (principles.Deterministic), and the device seals each keyring's
values under that keyring's newest it holds, where it seats its account, each keyring the reading
this model proves.
-/

namespace Embedded.Resealed

/-- What the deployment filed of the counter. -/
inductive Outcome where
  | applied
  | refused
deriving DecidableEq, Repr

inductive Reply where
  | receipt
  /-- Unfiled: the push's handle is not under the newest generation, which seats the account and
  is named here. -/
  | reseal (n : Nat)
  /-- The filed refusal `moved`. -/
  | refused
  /-- A filed counter resent under another claim. -/
  | reclaimed
deriving DecidableEq, Repr

inductive Item where
  | sealed (g : Nat)
  | asked (g : Nat)
  | answered (g : Nat) (r : Reply)
  /-- Answered `reseal` naming generation `n`, which the device's loaded log does not reach yet: a
  load ends it. -/
  | waits (g n : Nat)
  /-- Answered `reseal` naming generation `n` while the device's keys are locked: the unlock ends
  it. -/
  | locked (g n : Nat)
  | rejected
  | applied
deriving DecidableEq, Repr

structure State where
  /-- The device's account. -/
  me : Nat
  /-- The keyring's generations, oldest first, each the accounts it seats. -/
  log : List (List Nat)
  /-- The generations the device has loaded, a prefix of `log`. -/
  known : Nat
  item : Item
  /-- The deployment's filing of the counter: the claim it ran under and its outcome. -/
  filed : Option (Nat × Outcome)
  locked : Bool
  /-- Whether the device can open the push's values: false for an envelope that opens `Lacked` or
  `Forged`, which it leaves as it was. -/
  opens : Bool
  /-- The generation the last `reseal` the device took named, which its resend carries; a relaunch
  forgets it. -/
  named : Option Nat
deriving DecidableEq, Repr

def member (s : State) (i : Nat) : Bool := (s.log.getD i []).contains s.me

/-- The resend still carries a value under a generation older than the one the `reseal` it answers
named: the device could not seal it again. -/
def unsealed (s : State) (g : Nat) : Bool := s.named.any (g < ·)

def replyOf : Outcome → Reply
  | .applied => .receipt
  | .refused => .refused

/-- The device's step on a `reseal` of a push sealed under `g` naming generation `n`, a value the
deployment chose: `n` says only how far to load. With its keys unlocked and `n` held, the device
seals again under the newest generation it holds when its verified log seats its account there,
and otherwise sends the record as it was, for the deployment to decide. -/
def settle (s : State) (g n : Nat) : Item :=
  if s.locked then .locked g n
  else if n < s.known then
    (if s.opens && member s (s.known - 1) then .sealed (s.known - 1) else .sealed g)
  else .waits g n

inductive Event where
  | rekey (seats : List Nat)
  | load
  | lock
  | unlock
  | send
  | serve
  /-- The wire loses a request or an answer, or the device relaunches. -/
  | drop
  | deliver
  /-- A deployment answers an unfiled push `reseal` naming a generation of its log it chooses. -/
  | forge (n : Nat)
deriving DecidableEq, Repr

def step (s : State) : Event → State
  | .rekey ms => { s with log := s.log ++ [ms] }
  | .load =>
    if !s.locked && s.known < s.log.length then
      match s.item with
      | .waits g n =>
        { s with known := s.known + 1, item := settle { s with known := s.known + 1 } g n }
      | _ => { s with known := s.known + 1 }
    else s
  | .lock =>
    match s.item with
    | .waits g n => { s with locked := true, item := .locked g n }
    | _ => { s with locked := true }
  | .unlock =>
    match s.item with
    | .locked g n => { s with locked := false, item := settle { s with locked := false } g n }
    | _ => { s with locked := false }
  | .send =>
    match s.item with
    | .sealed g => { s with item := .asked g }
    | _ => s
  | .serve =>
    match s.item with
    | .asked g =>
      match s.filed with
      | some (c, o) => { s with item := .answered g (if g = c then replyOf o else .reclaimed) }
      | none =>
        if g + 1 = s.log.length && member s g then
          { s with item := .answered g .receipt, filed := some (g, .applied) }
        else if unsealed s g then { s with item := .answered g .refused, filed := some (g, .refused) }
        else if member s (s.log.length - 1) then
          { s with item := .answered g (.reseal (s.log.length - 1)) }
        else { s with item := .answered g .refused, filed := some (g, .refused) }
    | _ => s
  | .drop =>
    match s.item with
    | .asked g => { s with item := .sealed g, named := none }
    | .answered g _ => { s with item := .sealed g, named := none }
    | _ => { s with named := none }
  | .deliver =>
    match s.item with
    | .answered _ .receipt => { s with item := .applied }
    | .answered g (.reseal n) => { s with item := settle s g n, named := some n }
    | .answered _ .refused => { s with item := .rejected }
    | .answered _ .reclaimed => { s with item := .rejected }
    | _ => s
  | .forge n =>
    match s.item, s.filed with
    | .asked g, none => if n < s.log.length then { s with item := .answered g (.reseal n) } else s
    | _, _ => s

def run (s : State) (es : List Event) : State := es.foldl step s

/-- What the item's state requires of the device's log, its keys and the deployment's filing. -/
def ItemOk (s : State) : Item → Prop
  | .sealed g | .asked g =>
    g < s.known ∧ member s g = true ∧ (s.filed = none ∨ ∃ o, s.filed = some (g, o))
  | .answered g .receipt => g < s.known ∧ member s g = true ∧ s.filed = some (g, .applied)
  | .answered g .refused => g < s.known ∧ member s g = true ∧ s.filed = some (g, .refused)
  | .answered g (.reseal n) =>
    g < s.known ∧ member s g = true ∧ n < s.log.length ∧ s.filed = none
  | .answered _ .reclaimed => False
  | .waits g n =>
    g < s.known ∧ member s g = true ∧ s.known ≤ n ∧ n < s.log.length ∧ s.locked = false ∧
      s.filed = none
  | .locked g n =>
    g < s.known ∧ member s g = true ∧ n < s.log.length ∧ s.locked = true ∧ s.filed = none
  | .rejected => ∃ c, s.filed = some (c, .refused)
  | .applied => ∃ c, s.filed = some (c, .applied)

structure Inv (s : State) : Prop where
  known_pos : 0 < s.known
  known_le : s.known ≤ s.log.length
  item : ItemOk s s.item

/-- A device seated in the keyring's one generation, its edit sealed under it. -/
def start (me : Nat) (seats : List Nat) : State :=
  ⟨me, [me :: seats], 1, .sealed 0, none, false, true, none⟩

theorem inv_start (me : Nat) (seats : List Nat) : Inv (start me seats) :=
  ⟨by simp [start], by simp [start], by simp [start, ItemOk, member]⟩

theorem member_rekey (t s : State) (ms : List Nat) (i : Nat) (me : t.me = s.me)
    (lg : t.log = s.log ++ [ms]) (h : i < s.log.length) : member t i = member s i := by
  simp [member, me, lg, List.getD_eq_getElem?_getD, List.getElem?_append_left h]

/-- What `settle` decides, each case with the facts it was decided on. -/
theorem settle_cases (s : State) (g n : Nat) :
    (settle s g n = .locked g n ∧ s.locked = true) ∨
    (settle s g n = .sealed (s.known - 1) ∧ s.locked = false ∧ n < s.known ∧
      member s (s.known - 1) = true) ∨
    (settle s g n = .sealed g ∧ s.locked = false ∧ n < s.known ∧
      (s.opens && member s (s.known - 1)) = false) ∨
    (settle s g n = .waits g n ∧ s.locked = false ∧ s.known ≤ n) := by
  unfold settle
  split
  · left; simp_all
  · split
    · split
      · right; left; simp_all
      · right; right; left; simp_all
    · right; right; right; simp_all

/-- `ItemOk` reads the account, log, loaded prefix and filing, and the keys' lock only for a
wait. -/
theorem itemOk_frame (s t : State) (it : Item) (me : t.me = s.me) (lg : t.log = s.log)
    (kn : t.known = s.known) (fl : t.filed = s.filed)
    (lk : t.locked = s.locked ∨ ((∀ g n, it ≠ .waits g n) ∧ ∀ g n, it ≠ .locked g n)) :
    ItemOk t it ↔ ItemOk s it := by
  rcases lk with lk | ⟨w, l⟩ <;> cases it <;> (try rename_i r; cases r) <;>
    simp_all [ItemOk, member]

/-- A settled `reseal` keeps the invariant for the item it leaves, given the answer's facts. -/
theorem inv_settle (s : State) (g n : Nat) (kp : 0 < s.known) (kl : s.known ≤ s.log.length)
    (nl : n < s.log.length) (gk : g < s.known) (gm : member s g = true) (f : s.filed = none) :
    Inv { s with item := settle s g n } := by
  refine ⟨kp, kl, ?_⟩
  rcases settle_cases s g n with ⟨e, l⟩ | ⟨e, l, k, m⟩ | ⟨e, l, k, m⟩ | ⟨e, l, k⟩ <;> rw [e]
  · exact ⟨gk, gm, nl, l, f⟩
  · exact ⟨by simp; omega, by simpa [member] using m, .inl (by simpa using f)⟩
  · exact ⟨gk, by simpa [member] using gm, .inl (by simpa using f)⟩
  · exact ⟨gk, gm, k, nl, l, f⟩

theorem inv_step (s : State) (e : Event) (i : Inv s) : Inv (step s e) := by
  obtain ⟨kp, kl, it⟩ := i
  cases e with
  | rekey ms =>
    have mr : ∀ it i, i < s.log.length →
        member { s with log := s.log ++ [ms], item := it } i = member s i :=
      fun _ i h => member_rekey _ s ms i rfl rfl h
    refine ⟨kp, by simp [step]; omega, ?_⟩
    simp only [step]
    cases h : s.item with
    | sealed g => rw [h] at it; obtain ⟨a, b, c⟩ := it; exact ⟨a, (mr _ g (by omega)).trans b, c⟩
    | asked g => rw [h] at it; obtain ⟨a, b, c⟩ := it; exact ⟨a, (mr _ g (by omega)).trans b, c⟩
    | answered g r =>
      rw [h] at it
      cases r <;> simp only [ItemOk] at it ⊢
      · obtain ⟨a, b, c⟩ := it; exact ⟨a, (mr _ g (by omega)).trans b, c⟩
      · obtain ⟨a, b, d, f⟩ := it
        exact ⟨a, (mr _ g (by omega)).trans b, by simp; omega, f⟩
      · obtain ⟨a, b, c⟩ := it; exact ⟨a, (mr _ g (by omega)).trans b, c⟩
    | waits g n =>
      rw [h] at it; obtain ⟨a, b, d, f, l, x⟩ := it
      exact ⟨a, (mr _ g (by omega)).trans b, d, by simp; omega, l, x⟩
    | locked g n =>
      rw [h] at it; obtain ⟨a, b, f, l, x⟩ := it
      exact ⟨a, (mr _ g (by omega)).trans b, by simp; omega, l, x⟩
    | rejected => rw [h] at it; exact it
    | applied => rw [h] at it; exact it
  | load =>
    simp only [step]
    split
    · rename_i c
      simp at c
      split
      · rename_i g n hw
        rw [hw] at it; obtain ⟨a, b, kn, nl, l, x⟩ := it
        exact inv_settle { s with known := s.known + 1 } g n (by simp) (by simp; omega) nl
          (by simp; omega) b x
      · rename_i nw
        refine ⟨by simp, by simp; omega, ?_⟩
        cases h : s.item with
        | waits g n => exact absurd h (nw g n)
        | sealed g => rw [h] at it; obtain ⟨a, b, x⟩ := it; exact ⟨by simp; omega, b, x⟩
        | asked g => rw [h] at it; obtain ⟨a, b, x⟩ := it; exact ⟨by simp; omega, b, x⟩
        | answered g r =>
          rw [h] at it
          cases r <;> simp only [ItemOk] at it ⊢
          · obtain ⟨a, b, x⟩ := it; exact ⟨by omega, b, x⟩
          · obtain ⟨a, b, x⟩ := it; exact ⟨by omega, b, x⟩
          · obtain ⟨a, b, x⟩ := it; exact ⟨by omega, b, x⟩
        | locked g n => rw [h] at it; obtain ⟨a, b, x⟩ := it; exact ⟨by simp; omega, b, x⟩
        | rejected => rw [h] at it; exact it
        | applied => rw [h] at it; exact it
    · exact ⟨kp, kl, it⟩
  | lock =>
    simp only [step]
    split
    · rename_i g n hw
      rw [hw] at it; obtain ⟨a, b, _, f, _, x⟩ := it
      exact ⟨kp, kl, a, b, f, rfl, x⟩
    · rename_i nw
      refine ⟨kp, kl, ?_⟩
      cases h : s.item with
      | waits g n => exact absurd h (nw g n)
      | locked g n =>
        rw [h] at it; obtain ⟨a, b, f, _, x⟩ := it; exact ⟨a, b, f, rfl, x⟩
      | _ =>
        rw [h] at it
        exact (itemOk_frame s _ _ (by rfl) (by rfl) (by rfl) (by rfl)
          (.inr ⟨by simp, by simp⟩)).2 it
  | unlock =>
    simp only [step]
    split
    · rename_i g n hu
      rw [hu] at it; obtain ⟨a, b, f, _, x⟩ := it
      exact inv_settle { s with locked := false } g n kp kl f a b x
    · rename_i nu
      refine ⟨kp, kl, ?_⟩
      cases h : s.item with
      | locked g n => exact absurd h (nu g n)
      | waits g n =>
        rw [h] at it; obtain ⟨a, b, d, f, _, x⟩ := it; exact ⟨a, b, d, f, rfl, x⟩
      | _ =>
        rw [h] at it
        exact (itemOk_frame s _ _ (by rfl) (by rfl) (by rfl) (by rfl)
          (.inr ⟨by simp, by simp⟩)).2 it
  | send =>
    simp only [step]
    split
    · rename_i g hs; rw [hs] at it; exact ⟨kp, kl, it⟩
    · exact ⟨kp, kl, it⟩
  | serve =>
    simp only [step]
    split
    · rename_i g hs
      rw [hs] at it; obtain ⟨a, b, x⟩ := it
      have b' := b
      simp [member] at b'
      split
      · rename_i c o hf
        rw [hf] at x
        simp at x
        subst x
        refine ⟨kp, kl, ?_⟩
        cases o <;> simp [ItemOk, replyOf, member, a, b', hf]
      · rename_i hf
        split
        · exact ⟨kp, kl, by simp [ItemOk, member, a, b']⟩
        · split
          · exact ⟨kp, kl, by simp [ItemOk, member, a, b']⟩
          · split
            · exact ⟨kp, kl, a, by simpa [member] using b, by simp; omega, by simp [hf]⟩
            · exact ⟨kp, kl, by simp [ItemOk, member, a, b']⟩
    · exact ⟨kp, kl, it⟩
  | drop =>
    simp only [step]
    split
    · rename_i g hs; rw [hs] at it; exact ⟨kp, kl, it⟩
    · rename_i g r hs
      rw [hs] at it
      refine ⟨kp, kl, ?_⟩
      cases r <;> simp only [ItemOk] at it ⊢
      · obtain ⟨a, b, x⟩ := it; exact ⟨a, b, .inr ⟨_, x⟩⟩
      · obtain ⟨a, b, _, x⟩ := it; exact ⟨a, b, .inl x⟩
      · obtain ⟨a, b, x⟩ := it; exact ⟨a, b, .inr ⟨_, x⟩⟩
    · exact ⟨kp, kl, it⟩
  | deliver =>
    simp only [step]
    split
    · rename_i g hs; rw [hs] at it; obtain ⟨_, _, x⟩ := it; exact ⟨kp, kl, ⟨g, x⟩⟩
    · rename_i g n hs
      rw [hs] at it; obtain ⟨a, b, d, x⟩ := it
      have v := inv_settle s g n kp kl d a b x
      exact ⟨v.1, v.2, (itemOk_frame _ _ _ rfl rfl rfl rfl (.inl rfl)).2 v.3⟩
    · rename_i g hs; rw [hs] at it; obtain ⟨_, _, x⟩ := it; exact ⟨kp, kl, ⟨g, x⟩⟩
    · rename_i g hs; rw [hs] at it; exact it.elim
    · exact ⟨kp, kl, it⟩
  | forge n =>
    simp only [step]
    split
    · rename_i g hs hf
      split
      · rename_i nl
        rw [hs] at it; obtain ⟨a, b, _⟩ := it
        exact ⟨kp, kl, a, b, nl, hf⟩
      · exact ⟨kp, kl, it⟩
    · exact ⟨kp, kl, it⟩

theorem inv_run (s : State) (es : List Event) (i : Inv s) : Inv (run s es) := by
  induction es generalizing s with
  | nil => exact i
  | cons e es ih => exact ih (step s e) (inv_step s e i)

def sealedAt : Item → Option Nat
  | .sealed g | .asked g | .answered g _ | .waits g _ | .locked g _ => some g
  | _ => none

/-- A sealed push that `settle` leaves is the one it was, or one sealed under the newest generation
the device holds, which seats its account. -/
theorem settle_sealed (t : State) (g n g' : Nat) (h : sealedAt (settle t g n) = some g') :
    g' = g ∨ (g' = t.known - 1 ∧ member t g' = true) := by
  rcases settle_cases t g n with ⟨e, _⟩ | ⟨e, _, _, m⟩ | ⟨e, _⟩ | ⟨e, _⟩ <;> rw [e] at h <;>
    simp [sealedAt] at h
  · exact .inl h.symm
  · subst h; exact .inr ⟨rfl, m⟩
  · exact .inl h.symm
  · exact .inl h.symm

/-- A resealed push is sealed under the newest generation the device had loaded when it resealed,
whatever generation the `reseal` named. -/
theorem resealed_newest (t : State) (g n g' : Nat) (h : settle t g n = .sealed g')
    (ne : g' ≠ g) : g' = t.known - 1 ∧ member t g' = true := by
  have := settle_sealed t g n g' (by simp [h, sealedAt])
  exact this.resolve_left ne

/-- A filed refusal is true: the newest generation does not seat the account, or the resend still
carries a value under a generation older than the one its `reseal` named, which its device could not
open to seal again. -/
theorem refused_true (s : State) (c : Nat) (f : s.filed = none)
    (h : (step s .serve).filed = some (c, .refused)) :
    member s (s.log.length - 1) = false ∨ unsealed s c = true := by
  simp only [step] at h
  split at h
  · rw [f] at h
    simp only at h
    split at h
    · simp at h
    · split at h
      · rename_i u; simp at h; subst h; exact .inr u
      · split at h
        · simp at h
        · rename_i m; exact .inl (by simpa using m)
  · rw [f] at h; simp at h

/-- An honest `reseal` names a generation newer than the push's that seats the account. -/
theorem reseal_newer (s : State) (i : Inv s) (g n : Nat) (h : s.item = .asked g)
    (f : s.filed = none) (r : (step s .serve).item = .answered g (.reseal n)) :
    g < n ∧ member s n = true := by
  have it := i.item; rw [h] at it
  have kl := i.known_le
  simp only [step, h, f] at r
  split at r
  · simp at r
  · split at r
    · simp at r
    · split at r
      · rename_i nn _ m
        simp at r; subst r
        refine ⟨?_, m⟩
        have : g + 1 ≠ s.log.length := by intro e; apply nn; simp [e, it.2.1]
        have := it.1
        omega
      · simp at r

/-- What ends a reseal: a `reseal` answering a resend names a generation newer than the one the
`reseal` before it named, so with no re-key the second answer is the last. -/
theorem reseal_rises (s : State) (i : Inv s) (g n m : Nat) (h : s.item = .asked g)
    (f : s.filed = none) (nm : s.named = some n)
    (r : (step s .serve).item = .answered g (.reseal m)) : n < m := by
  have it := i.item; rw [h] at it
  have kl := i.known_le
  simp only [step, h, f] at r
  split at r
  · simp at r
  · split at r
    · simp at r
    · rename_i nn u
      split at r
      · simp at r; subst r
        have : g + 1 ≠ s.log.length := by intro e; apply nn; simp [e, it.2.1]
        have := it.1
        simp [unsealed, nm] at u
        omega
      · simp at r

/-- The generation a resend names is one of the keyring's. -/
def NamedOk (s : State) : Prop := ∀ n, s.named = some n → n < s.log.length

/-- Only a re-key, a drop and a delivery change the log or the generation a resend names. -/
theorem kept (s : State) (e : Event) (r : ∀ ms, e ≠ .rekey ms) (d : e ≠ .drop) (v : e ≠ .deliver) :
    (step s e).log = s.log ∧ (step s e).named = s.named := by
  cases e with
  | rekey ms => exact absurd rfl (r ms)
  | drop => exact absurd rfl d
  | deliver => exact absurd rfl v
  | _ => simp only [step] <;> (repeat' split) <;> simp

theorem named_step (s : State) (e : Event) (i : Inv s) (o : NamedOk s) : NamedOk (step s e) := by
  have it := i.item
  intro n hn
  cases e with
  | rekey ms => simp [step] at hn ⊢; have := o n hn; omega
  | deliver =>
    simp only [step] at hn ⊢
    split at hn
    · exact o n hn
    · rename_i g m hs
      rw [hs] at it
      simp at hn; subst hn; exact it.2.2.1
    · exact o n hn
    · exact o n hn
    · exact o n hn
  | drop => simp only [step] at hn; split at hn <;> simp at hn
  | load | lock | unlock | send | serve | forge _ =>
    first
    | (obtain ⟨l, m⟩ := kept s .load (by simp) (by simp) (by simp)
       rw [l]; rw [m] at hn; exact o n hn)
    | (obtain ⟨l, m⟩ := kept s .lock (by simp) (by simp) (by simp)
       rw [l]; rw [m] at hn; exact o n hn)
    | (obtain ⟨l, m⟩ := kept s .unlock (by simp) (by simp) (by simp)
       rw [l]; rw [m] at hn; exact o n hn)
    | (obtain ⟨l, m⟩ := kept s .send (by simp) (by simp) (by simp)
       rw [l]; rw [m] at hn; exact o n hn)
    | (obtain ⟨l, m⟩ := kept s .serve (by simp) (by simp) (by simp)
       rw [l]; rw [m] at hn; exact o n hn)
    | (rename_i k
       obtain ⟨l, m⟩ := kept s (.forge k) (by simp) (by simp) (by simp)
       rw [l]; rw [m] at hn; exact o n hn)

theorem named_run (s : State) (es : List Event) (i : Inv s) (o : NamedOk s) :
    NamedOk (run s es) := by
  induction es generalizing s with
  | nil => exact o
  | cons e es ih => exact ih (step s e) (inv_step s e i) (named_step s e i o)

/-- A resend still carrying a value its device could not seal again is refused `moved` at its
serve, the filing final: one push is answered `reseal` once for each generation it names. -/
theorem unsealed_refused (s : State) (g : Nat) (h : s.item = .asked g) (f : s.filed = none)
    (o : NamedOk s) (u : unsealed s g = true) :
    step s .serve = { s with item := .answered g .refused, filed := some (g, .refused) } := by
  obtain ⟨n, hn, gn⟩ : ∃ n, s.named = some n ∧ g < n := by
    cases hn : s.named with
    | none => simp [unsealed, hn] at u
    | some n => exact ⟨n, rfl, by simpa [unsealed, hn] using u⟩
  have := o n hn
  have nn : g + 1 ≠ s.log.length := by omega
  simp [step, h, f, u, nn]

theorem newest_accepted (s : State) (i : Inv s) (g : Nat) (h : s.item = .asked g)
    (f : s.filed = none) (newest : g + 1 = s.log.length) :
    (step s .serve).item = .answered g .receipt := by
  have it := i.item; rw [h] at it
  simp [step, h, f, newest, it.2.1]

theorem resealed_newer (s : State) (i : Inv s) (e : Event) (g g' : Nat)
    (h : sealedAt s.item = some g) (h' : sealedAt (step s e).item = some g') (ne : g' ≠ g) :
    g < g' ∧ g' < (step s e).known := by
  have i' := inv_step s e i
  have below : ∀ (t : State) (it : Item), ItemOk t it → sealedAt it = some g' → g' < t.known := by
    intro t it ok hs
    cases it <;> simp [sealedAt] at hs <;> subst hs <;>
      (try rename_i r; cases r) <;> simp only [ItemOk] at ok <;> first | exact ok.1 | exact ok.elim
  refine ⟨?_, below _ _ i'.item h'⟩
  have it := i.item
  cases e with
  | load =>
    simp only [step] at h'
    split at h'
    · split at h'
      · rename_i g0 n hw
        rw [hw] at h it; simp [sealedAt] at h; subst h
        rcases settle_sealed _ g0 n g' h' with e | ⟨e, _⟩
        · exact absurd e ne
        · have := it.1; simp at e; omega
      · simp_all
    · simp_all
  | unlock =>
    simp only [step] at h'
    split at h'
    · rename_i g0 n hu
      rw [hu] at h it; simp [sealedAt] at h; subst h
      rcases settle_sealed { s with locked := false } g0 n g' h' with e | ⟨e, _⟩
      · exact absurd e ne
      · have := it.1; simp at e; omega
    · simp_all
  | deliver =>
    simp only [step] at h'
    split at h'
    · simp [sealedAt] at h'
    · rename_i g0 n hs
      rw [hs] at h it; simp [sealedAt] at h; subst h
      rcases settle_sealed _ g0 n g' h' with e | ⟨e, _⟩
      · exact absurd e ne
      · have := it.1; omega
    · simp [sealedAt] at h'
    · simp [sealedAt] at h'
    · simp_all
  | rekey ms => simp_all [step]
  | lock => simp only [step] at h'; split at h' <;> simp_all [sealedAt]
  | send => simp only [step] at h'; split at h' <;> simp_all [sealedAt]
  | serve =>
    simp only [step] at h'
    split at h'
    · split at h'
      · simp_all [sealedAt]
      · split at h'
        · simp_all [sealedAt]
        · split at h'
          · simp_all [sealedAt]
          · split at h' <;> simp_all [sealedAt]
    · simp_all
  | drop => simp only [step] at h'; split at h' <;> simp_all [sealedAt]
  | forge n =>
    simp only [step] at h'
    split at h'
    · split at h' <;> simp_all [sealedAt]
    · simp_all

theorem filed_stays (s : State) (e : Event) (f : Nat × Outcome) (h : s.filed = some f) :
    (step s e).filed = some f := by
  cases e with
  | serve =>
    simp only [step]
    split
    · split
      · exact h
      · rename_i hf; rw [hf] at h; exact absurd h (by simp)
    · exact h
  | load => simp only [step]; split <;> (try split) <;> simp [h]
  | lock => simp only [step]; split <;> simp [h]
  | unlock => simp only [step]; split <;> simp [h]
  | send => simp only [step]; split <;> simp [h]
  | drop => simp only [step]; split <;> simp [h]
  | deliver => simp only [step]; split <;> simp [h]
  | rekey ms => simp [step, h]
  | forge n => simp only [step]; split <;> (try split) <;> simp [h]

theorem replayed (s : State) (c : Nat) (o : Outcome) (f : s.filed = some (c, o))
    (h : s.item = .asked c) : (step s .serve).item = .answered c (replyOf o) := by
  simp [step, h, f]

theorem never_reclaimed (s : State) (es : List Event) (i : Inv s) (g : Nat) :
    (run s es).item ≠ .answered g .reclaimed := by
  intro h; have it := (inv_run s es i).item; rw [h] at it; exact it

theorem waits_until_load (s : State) (g n : Nat) (h : s.item = .waits g n) (e : Event)
    (nl : e ≠ .load) (nk : e ≠ .lock) : (step s e).item = .waits g n := by
  cases e <;> simp_all [step]

theorem load_ends (s : State) (i : Inv s) (g n : Nat) (h : s.item = .waits g n) (k : s.known = n) :
    (step s .load).item = .sealed n ∨ (step s .load).item = .sealed g := by
  have it := i.item; rw [h] at it
  obtain ⟨_, _, _, nl, l, _⟩ := it
  simp only [step, l, h, settle, k, nl]
  simp only [Bool.not_false, Bool.true_and, decide_true, ite_true, Bool.false_eq_true, ite_false,
    show n < n + 1 by omega, Nat.add_sub_cancel]
  split
  · exact .inl rfl
  · exact .inr rfl

theorem locked_until_unlock (s : State) (i : Inv s) (g n : Nat) (h : s.item = .locked g n)
    (e : Event) (nu : e ≠ .unlock) : (step s e).item = .locked g n := by
  have it := i.item; rw [h] at it
  have l := it.2.2.2.1
  cases e <;> simp_all [step]

theorem unlock_ends (s : State) (g n : Nat) (h : s.item = .locked g n) :
    (step s .unlock).item = .sealed (s.known - 1) ∨ (step s .unlock).item = .sealed g ∨
      (step s .unlock).item = .waits g n := by
  simp only [step, h, settle, Bool.false_eq_true, ite_false]
  split
  · split
    · exact .inl rfl
    · exact .inr (.inl rfl)
  · exact .inr (.inr rfl)

theorem rejected_filed (s : State) (i : Inv s) (h : s.item = .rejected) :
    ∃ c, s.filed = some (c, .refused) := by
  have it := i.item; rw [h] at it; exact it

theorem applied_filed (s : State) (i : Inv s) (h : s.item = .applied) :
    ∃ c, s.filed = some (c, .applied) := by
  have it := i.item; rw [h] at it; exact it

theorem sealed_member (s : State) (es : List Event) (i : Inv s) (g : Nat)
    (h : sealedAt (run s es).item = some g) : member (run s es) g = true := by
  have it := (inv_run s es i).item
  cases hi : (run s es).item <;> rw [hi] at it h <;> simp [sealedAt] at h <;> subst h <;>
    (try rename_i r; cases r) <;> simp only [ItemOk] at it <;> first | exact it.2.1 | exact it.elim

/-- E1's run: removed at 1, the push served before the re-add at 2: the refusal is filed true at
the serve, and the re-add after it does not reopen it. -/
theorem readded_after :
    run (start 0 [1]) [.rekey [1], .send, .serve, .load, .deliver, .rekey [0, 1], .send, .serve,
        .deliver] = ⟨0, [[0, 1], [1], [0, 1]], 2, .rejected, some (0, .refused), false, true, none⟩ := by
  decide

/-- Removed at 1 and seated again at 2 before the serve: the deployment answers `reseal` naming 2,
the device seals under 2, and the push is applied once. -/
theorem readded_before :
    run (start 0 [1]) [.rekey [1], .rekey [0, 1], .send, .serve, .load, .load, .deliver, .send,
        .serve, .deliver] = ⟨0, [[0, 1], [1], [0, 1]], 3, .applied, some (2, .applied), false, true, some 2⟩ := by
  decide

/-- A re-key lands while the push seals again: answered `reseal` at 0 naming 1, sealed again under
1, answered `reseal` naming 2 before the device holds 2, waiting for its load, then sealed under 2
and applied once. -/
theorem raced :
    let s := run (start 0 [1])
      [.rekey [0], .send, .serve, .load, .deliver, .send, .rekey [0, 2], .serve, .deliver]
    s.item = .waits 1 2 ∧
      run s [.load, .send, .serve, .deliver] =
        ⟨0, [[0, 1], [0], [0, 2]], 3, .applied, some (2, .applied), false, true, some 2⟩ := by
  decide

/-- The push ran and its answer was lost; a re-key lands before it is sent again, and the same
mutation id answers its receipt, filed once. -/
theorem lost_answer :
    run (start 0 []) [.send, .serve, .drop, .rekey [0], .load, .send, .serve, .deliver] =
      ⟨0, [[0], [0]], 2, .applied, some (0, .applied), false, true, none⟩ := by
  decide

/-- Removed before the serve: the refusal is filed at once and kept rejected from its receipt. -/
theorem removed_served :
    run (start 0 [1]) [.rekey [1], .send, .serve, .deliver] =
      ⟨0, [[0, 1], [1]], 1, .rejected, some (0, .refused), false, true, none⟩ := by
  decide

/-- Removed between a `reseal` and the resealed send: that send is refused, filed at its serve. -/
theorem removed_resealing :
    run (start 0 [1]) [.rekey [0], .send, .serve, .rekey [1], .load, .deliver, .send, .serve,
        .deliver] = ⟨0, [[0, 1], [0], [1]], 2, .rejected, some (1, .refused), false, true, some 1⟩ := by
  decide

/-- The refusal's answer is lost: the push goes again, the same bytes, and the deployment answers
the refusal it filed. -/
theorem refused_lost :
    run (start 0 [1]) [.rekey [1], .send, .serve, .drop, .send, .serve, .deliver] =
      ⟨0, [[0, 1], [1]], 1, .rejected, some (0, .refused), false, true, none⟩ := by
  decide

/-- The `reseal` lands while the keys are locked: the push waits for the unlock, a load waits too,
and after the unlock it waits for the load, seals under the named generation and is applied once. -/
theorem locked_waiting :
    let s := run (start 0 [1]) [.rekey [0], .send, .serve, .lock, .deliver, .load]
    s.item = .locked 0 1 ∧
      run s [.unlock, .load, .send, .serve, .deliver] =
        ⟨0, [[0, 1], [0]], 2, .applied, some (1, .applied), false, true, some 1⟩ := by
  decide

/-- The device relaunches between the commit that seals again and the send, its keys locked: it
sends the resealed push, which needs no key, and it is applied once. -/
theorem relaunched :
    let s := run (start 0 [1]) [.rekey [0], .send, .serve, .load, .deliver]
    s.item = .sealed 1 ∧
      run s [.drop, .lock, .send, .serve, .deliver] =
        ⟨0, [[0, 1], [0]], 2, .applied, some (1, .applied), true, true, none⟩ := by
  decide

/-- A deployment names generation 1, which still seats account 1 removed at 2: the device seals
under 2, the newest it holds, so account 1 cannot open the values. -/
theorem forged_older :
    (run (start 0 [1]) [.rekey [0, 1], .rekey [0], .send, .forge 1, .load, .load, .deliver]).item =
      .sealed 2 := by
  decide

/-- A deployment names generation 0 to a device whose newest generation, 1, does not seat it: the
device sends the record as it was, and the deployment files it refused. -/
theorem forged_unseated :
    let s := run (start 0 [1]) [.rekey [1], .load, .send, .forge 0, .deliver]
    s.item = .sealed 0 ∧
      run s [.send, .serve, .deliver] =
        ⟨0, [[0, 1], [1]], 2, .rejected, some (0, .refused), false, true, some 0⟩ := by
  decide

/-- Seated, its envelope opening `Lacked` or `Forged`: answered `reseal` naming 1, the device
leaves the value under 0 and resends it naming 1, and the deployment files `moved` at that serve,
so the push ends rejected after one resend. -/
theorem lacked_moved :
    run ⟨0, [[0]], 1, .sealed 0, none, false, false, none⟩
        [.rekey [0], .send, .serve, .load, .deliver, .send, .serve, .deliver] =
      ⟨0, [[0], [0]], 2, .rejected, some (0, .refused), false, false, some 1⟩ := by
  decide

/-- A relaunch forgets the generation the last `reseal` named. -/
theorem drop_forgets (s : State) : (step s .drop).named = none := by
  simp only [step]; split <;> rfl

/-- `lacked_moved` with a relaunch between the `reseal` and the resend: the plain resend is answered
`reseal` again, naming the same generation, and the resend after it ends `moved`, one round more. -/
theorem relaunched_moved :
    let s := run ⟨0, [[0]], 1, .sealed 0, none, false, false, none⟩
      [.rekey [0], .send, .serve, .load, .deliver, .drop]
    s.named = none ∧ s.item = .sealed 0 ∧
      run s [.send, .serve] = { s with item := .answered 0 (.reseal 1) } ∧
      run s [.send, .serve, .deliver, .send, .serve, .deliver] =
        ⟨0, [[0], [0]], 2, .rejected, some (0, .refused), false, false, some 1⟩ := by
  decide

/-! ## A push across several keyrings

The deployment decides each keyring a push seals to and folds them over the record: `moved` if any
keyring's newest generation does not seat the account, otherwise `reseal` if any value is under an
older generation of its keyring, otherwise applied. One refusal covers the whole record. The device
seals each keyring's values under the newest generation of it that it holds, where that generation
seats its account. With every keyring loaded to the generation its `reseal` names, the push it sends
next is applied (`fold_settles`); a keyring that moved refuses it whole (`fold_refused`), and a
`reseal` needs a value under an older generation of a keyring that seats the account
(`fold_reseal`). `Fold` is a stateless decision, not a second machine: the step model's theorems
(`filed_stays`, `replayed`, `never_reclaimed`, `resealed_newest`, `refused_true`) hold for the
record as a whole, `serve`'s one-keyring condition read as this fold's decision. -/

namespace Fold

/-- One keyring a push seals to: its generations, oldest first, each the accounts it seats; the
prefix the device holds; and the generation the push's values of it are sealed under. -/
structure Ring where
  log : List (List Nat)
  known : Nat
  g : Nat
deriving DecidableEq, Repr

def seats (me : Nat) (r : Ring) : Bool := (r.log.getD (r.log.length - 1) []).contains me

def stale (r : Ring) : Bool := r.g + 1 < r.log.length

inductive Answer where
  | applied
  | refused
  | reseal
deriving DecidableEq, Repr

def serve (me : Nat) (rs : List Ring) : Answer :=
  if rs.any (fun r => !seats me r) then .refused
  else if rs.any stale then .reseal
  else .applied

/-- The device's reseal of one keyring's values: under the newest generation it holds where that
seats its account, otherwise as they were. -/
def reseal (me : Nat) (r : Ring) : Ring :=
  if (r.log.getD (r.known - 1) []).contains me then { r with g := r.known - 1 } else r

theorem fold_refused (me : Nat) (rs : List Ring) :
    serve me rs = .refused ↔ ∃ r ∈ rs, seats me r = false := by
  unfold serve
  by_cases h : rs.any (fun r => !seats me r) = true
  · simp only [h, ite_true, true_iff]
    obtain ⟨r, hr, c⟩ := List.any_eq_true.1 h
    exact ⟨r, hr, by simpa using c⟩
  · simp only [h, Bool.false_eq_true, ite_false]
    constructor
    · intro e; split at e <;> simp at e
    · rintro ⟨r, hr, c⟩
      exact absurd (List.any_eq_true.2 ⟨r, hr, by simp [c]⟩) h

theorem fold_reseal (me : Nat) (rs : List Ring) (h : serve me rs = .reseal) :
    (∀ r ∈ rs, seats me r = true) ∧ ∃ r ∈ rs, stale r = true := by
  unfold serve at h
  by_cases a : rs.any (fun r => !seats me r) = true
  · simp [a] at h
  · simp only [a, Bool.false_eq_true, ite_false] at h
    refine ⟨fun r hr => ?_, ?_⟩
    · cases c : seats me r
      · exact absurd (List.any_eq_true.2 ⟨r, hr, by simp [c]⟩) a
      · rfl
    · by_cases b : rs.any stale = true
      · exact List.any_eq_true.1 b
      · simp [b] at h

/-- A push answered `reseal`, each keyring loaded to its newest, is applied once sealed again. -/
theorem fold_settles (me : Nat) (rs : List Ring) (loaded : ∀ r ∈ rs, r.known = r.log.length)
    (h : serve me rs = .reseal) : serve me (rs.map (reseal me)) = .applied := by
  have hs := (fold_reseal me rs h).1
  have keep : ∀ r ∈ rs, seats me (reseal me r) = true ∧ stale (reseal me r) = false := by
    intro r hr
    have s := hs r hr
    have k := loaded r hr
    unfold seats at s
    unfold reseal
    rw [k, s]
    simp only [ite_true, seats, stale]
    exact ⟨s, by simp; omega⟩
  have a1 : (rs.map (reseal me)).any (fun r => !seats me r) = false := by
    apply List.any_eq_false.2
    intro r hr
    obtain ⟨r0, h0, e⟩ := List.mem_map.1 hr
    subst e
    simp [(keep r0 h0).1]
  have a2 : (rs.map (reseal me)).any stale = false := by
    apply List.any_eq_false.2
    intro r hr
    obtain ⟨r0, h0, e⟩ := List.mem_map.1 hr
    subst e
    simp [(keep r0 h0).2]
  simp [serve, a1, a2]

/-- Seated in A's newest generation, removed from B's: the push is refused whole. -/
theorem mixed_refused :
    serve 0 [⟨[[0], [0]], 2, 0⟩, ⟨[[0, 1], [1]], 2, 0⟩] = .refused := by
  decide

/-- A's values under its older generation, B's under its newest, seated in both: `reseal`, and
once A's values are sealed again the push is applied. -/
theorem mixed_settles :
    serve 0 [⟨[[0], [0]], 2, 0⟩, ⟨[[0, 1]], 1, 0⟩] = .reseal ∧
      serve 0 ([⟨[[0], [0]], 2, 0⟩, ⟨[[0, 1]], 1, 0⟩].map (reseal 0)) = .applied := by
  decide

end Fold

/-!
A handle no record names: its author's record was lost with its store's emptying, or refused after
his removal. The deployment knows whether the newest generation seats the write's account, and
whether the write is a resend naming the handle, which says no device can seal the value again. A
hosted run has no device to answer, so each of its handles counts as named.
-/

inductive Lost where
  | reseal
  /-- Refused `moved`. -/
  | unseated
  /-- Refused with no reason: the record is lost. -/
  | lost
deriving DecidableEq, Repr

def lost (seated named : Bool) : Lost :=
  if !seated then .unseated else if named then .lost else .reseal

/-- `moved` is answered to no account the newest generation seats. -/
theorem lost_unseated (s n : Bool) : lost s n = .unseated ↔ s = false := by
  cases s <;> cases n <;> decide

/-- A resend naming the handle, and a hosted run, are refused: no value without a record lands. -/
theorem lost_ends (s : Bool) : lost s true ≠ .reseal := by cases s <;> decide

/-- A seated author is asked once to seal the value again, and refused only once he could not. -/
theorem lost_refused (s n : Bool) : lost s n = .lost ↔ s = true ∧ n = true := by
  cases s <;> cases n <;> decide

end Embedded.Resealed
