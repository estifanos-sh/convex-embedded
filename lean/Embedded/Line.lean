import Embedded.Straight

/-!
# Line: Straight's judgment, one call at a time

The first piece of `Straight` to be built, modelled before its code: the deployment judges a call as
`Straight` does and a failed call files nothing, while a store still sends one call at a time and
the handler still runs before the crossing that judges it. It would replace
`docs/spec/mutations/admission.yaml, Counter, Gap` and `docs/spec/sync/push.yaml, Behind` and the
filed refusal of `Refused`; `Serial` stands.

A store that sends one call at a time sends a record, or hands it to a carrier, only once every
record below it is settled, and each one it does not hold applied is under a watermark: the one the
call bears, or one the deployment answered (`Call.Next`). So the watermark alone goes, and is
answered, between a refused record and the next. A carrier sends an author's records in counter
order and stops at the first that fails, so its calls are such calls too. A carried call names no
watermark and is judged under the row's own (`carry`): it is a call of its author's store
(`carry_own`) and raises nothing (`carry_keeps`).

- `line_above`: every counter the deployment runs for such a store is above every one committed, so
  its records commit in counter order (`line_order`), as `Counter` and `Behind` have it today. The
  history `Straight` admits and they forbid, a record committed after a later one of its writer,
  needs calls sent together (`late`).
- `serve`, `served_order`: the deployment may so keep one comparison of today's, answering `passed`
  a counter at or below one committed that it would otherwise run, and then a writer's records
  commit in counter order whoever sends, a copy of the store among them (`kept`). No store that
  sends one call at a time meets that answer (`line_serve`), so what `Straight` proves of one store
  stands under it (`line_reach`).
- `unheard`: a call that is answered and neither commits nor is heard changes nothing. `stale`, a
  record prepared first and a resend rolled back are such calls, so the handler running before its
  judgment, in a nested call the crossing can roll back, is no state of the model.

Not modelled, as in `Straight`: what a record's handler reads or merges, the receipt a filed counter
keeps beside its seed, and the identity a carried call runs under.
-/

namespace Embedded.Straight

/-- The deployment as the first piece judges: a counter at or below one committed never runs. -/
def World.serve (w : World) (k : Call) : World :=
  if (w.answer k = .filed ∨ w.answer k = .failed) ∧ ∃ r ∈ w.applied, k.counter ≤ r.counter then
    w.hear k .passed
  else w.take k

/-- Any senders, judged as the first piece judges. -/
inductive Served : World → Prop where
  | init : Served World.init
  | serve {w : World} {k : Call} : Served w → Served (w.serve k)
  | forget {w : World} {r : Record} : Served w → Served (w.forget r)
  | fence {w : World} {n : Nat} : Served w → Served (w.fence n)
  | send {w : World} {r : Record} : Served w → Served (w.send r)
  | ended {w : World} {r : Record} : Served w → Served (w.ended r)
  | mark {w : World} {h : Nat} : Served w → Served (w.mark h)

theorem served_inv {w : World} (served : Served w) : Inv w := by
  induction served with
  | init => exact init_inv
  | @serve w k _ inv =>
    unfold World.serve
    split
    · exact hear_inv inv (fun kind => by cases kind) (fun kind => by cases kind)
    · exact take_inv inv
  | forget _ inv => exact forget_inv _ inv
  | fence _ inv => exact ⟨inv.applied_kept, inv.filed_applied, inv.filed_above, inv.filed_nodup,
      inv.once, inv.applied_true, inv.refused_late⟩
  | send _ inv => exact ⟨inv.applied_kept, inv.filed_applied, inv.filed_above, inv.filed_nodup,
      inv.once, inv.applied_true, inv.refused_late⟩
  | ended _ inv => exact ⟨inv.applied_kept, inv.filed_applied, inv.filed_above, inv.filed_nodup,
      inv.once, fun x now => inv.applied_true x (ended_from now (by decide)),
      fun x now held => inv.refused_late x (ended_from now (by decide)) held⟩
  | mark _ inv => exact mark_inv _ inv

/-- A writer's records commit in counter order, whoever sends. -/
theorem served_order {w : World} (served : Served w) :
    (w.applied.map (·.counter)).Pairwise (· > ·) := by
  induction served with
  | init => exact List.Pairwise.nil
  | @serve w k _ order =>
    unfold World.serve
    split
    · rw [hear_applied]; exact order
    · next free =>
      unfold World.take
      split
      next => exact order
      next => exact order
      next => rw [hear_applied]; exact order
      next => rw [hear_applied]; exact order
      next => rw [hear_applied]; exact order
      next a =>
        rw [hear_applied, commit_applied, List.map_cons, List.pairwise_cons]
        refine ⟨fun c kept => ?_, order⟩
        obtain ⟨r, held, rfl⟩ := List.mem_map.mp kept
        exact Nat.lt_of_not_le fun le => free ⟨.inl a, r, held, le⟩
  | forget _ order => exact order
  | fence _ order => exact order
  | send _ order => exact order
  | ended _ order => exact order
  | mark _ order => exact order

/-- A call of a store that sends one call at a time: every record below its own is committed, or
under the watermark the call bears or the row holds. -/
structure Call.Next (made : Nat → Nat) (k : Call) (w : World) : Prop where
  below : ∀ c, 0 < c → c < k.counter →
    c ≤ k.heard ∨ c ≤ w.row.heard ∨ (⟨c, made c⟩ : Record) ∈ w.applied

/-- One store, never copied, that sends one call at a time, and its carriers. -/
inductive Line (made : Nat → Nat) : World → Prop where
  | init : Line made World.init
  | take {w : World} {k : Call} : Line made w → k.Own made w → k.Next made w →
      Line made (w.take k)
  | forget {w : World} {r : Record} : Line made w → w.fenced < r.counter →
      w.told r ≠ some .refused ∧ w.told r ≠ some .ended → Line made (w.forget r)
  | fence {w : World} {n : Nat} : Line made w →
      (∀ c, 0 < c → c ≤ n → w.told ⟨c, made c⟩ ≠ none) → Line made (w.fence n)
  | send {w : World} {r : Record} : Line made w → w.told r ≠ some .ended →
      Line made (w.send r)
  | ended {w : World} {r : Record} : Line made w → r ∉ w.sent → Line made (w.ended r)
  | mark {w : World} {h : Nat} : Line made w → h ≤ w.fenced → Line made (w.mark h)

/-- One call at a time is a behaviour of the one store `Straight` proves of. -/
theorem line_reach {made : Nat → Nat} {w : World} (line : Line made w) : Reach made w := by
  induction line with
  | init => exact .init
  | take _ own _ reach => exact .take reach own
  | forget _ past kind reach => exact .forget reach past kind
  | fence _ told reach => exact .fence reach told
  | send _ live reach => exact .send reach live
  | ended _ unsent reach => exact .ended reach unsent
  | mark _ under reach => exact .mark reach under

structure Lined (made : Nat → Nat) (w : World) : Prop where
  own : ∀ r ∈ w.applied, r.seed = made r.counter
  below : ∀ r ∈ w.applied, ∀ c, 0 < c → c < r.counter →
    c ≤ w.row.heard ∨ (⟨c, made c⟩ : Record) ∈ w.applied

theorem hear_lined {made : Nat → Nat} {w : World} (k : Call) (t : Told) (lined : Lined made w) :
    Lined made (w.hear k t) := by
  refine ⟨?_, ?_⟩
  · rw [hear_applied]; exact lined.own
  · rw [hear_applied, hear_row]; exact lined.below

theorem commit_lined {made : Nat → Nat} {w : World} {k : Call} (lined : Lined made w)
    (own : k.Own made w) (next : k.Next made w) : Lined made (w.commit k) := by
  refine ⟨?_, ?_⟩
  · intro r kept
    have kept : r ∈ k.record :: w.applied := kept
    rcases List.mem_cons.mp kept with same | old
    · rw [same]; exact own.seed
    · exact lined.own r old
  · intro r kept c pos low
    have kept : r ∈ k.record :: w.applied := kept
    show c ≤ max w.row.heard k.heard ∨ (⟨c, made c⟩ : Record) ∈ k.record :: w.applied
    rcases List.mem_cons.mp kept with same | old
    · have low : c < k.counter := by rw [same] at low; exact low
      rcases next.below c pos low with under | under | held
      · exact .inl (by omega)
      · exact .inl (by omega)
      · exact .inr (List.mem_cons_of_mem _ held)
    · rcases lined.below r old c pos low with under | held
      · exact .inl (by omega)
      · exact .inr (List.mem_cons_of_mem _ held)

theorem line_lined {made : Nat → Nat} {w : World} (line : Line made w) : Lined made w := by
  induction line with
  | init => exact ⟨fun r kept => (by cases kept), fun r kept => (by cases kept)⟩
  | @take w k _ own next lined =>
    unfold World.take
    split
    next => exact lined
    next => exact lined
    next => exact hear_lined k _ lined
    next => exact hear_lined k _ lined
    next => exact hear_lined k _ lined
    next => exact hear_lined k _ (commit_lined lined own next)
  | forget _ _ _ lined => exact ⟨lined.own, lined.below⟩
  | fence _ _ lined => exact ⟨lined.own, lined.below⟩
  | send _ _ lined => exact ⟨lined.own, lined.below⟩
  | ended _ _ lined => exact ⟨lined.own, lined.below⟩
  | @mark w h _ _ lined =>
    refine ⟨lined.own, fun r kept c pos low => ?_⟩
    show c ≤ max w.row.heard h ∨ (⟨c, made c⟩ : Record) ∈ w.applied
    rcases lined.below r kept c pos low with under | held
    · exact .inl (by omega)
    · exact .inr held

/-- Every counter the deployment runs for a store that sends one call at a time is above every
one committed. -/
theorem line_above {made : Nat → Nat} {w : World} {k : Call} (line : Line made w)
    (a : w.answer k = .filed ∨ w.answer k = .failed) : ∀ r ∈ w.applied, r.counter < k.counter := by
  intro r kept
  have inv := any_inv (reach_any (line_reach line))
  have lined := line_lined line
  have ⟨⟨before, _⟩, above, fresh⟩ := answer_run a
  have other : ∀ x ∈ w.applied, x.counter ≠ k.counter := by
    intro x held same
    rcases inv.applied_kept x held with low | ⟨filed, _⟩
    · omega
    · exact fresh (same ▸ filed)
  refine Nat.lt_of_le_of_ne (Nat.le_of_not_lt fun past => ?_) (other r kept)
  rcases lined.below r kept k.counter (by omega) past with low | held
  · omega
  · exact other _ held rfl

/-- No store that sends one call at a time meets the first piece's own answer. -/
theorem line_serve {made : Nat → Nat} {w : World} (k : Call) (line : Line made w) :
    w.serve k = w.take k := by
  unfold World.serve
  split
  · next both =>
    obtain ⟨runs, r, kept, le⟩ := both
    have := line_above line runs r kept
    omega
  · rfl

theorem line_served {made : Nat → Nat} {w : World} (line : Line made w) : Served w := by
  induction line with
  | init => exact .init
  | @take w k line _ _ served => exact line_serve k line ▸ Served.serve served
  | forget _ _ _ served => exact .forget served
  | fence _ _ served => exact .fence served
  | send _ _ served => exact .send served
  | ended _ _ served => exact .ended served
  | mark _ _ served => exact .mark served

/-- A store that sends one call at a time commits its records in counter order. -/
theorem line_order {made : Nat → Nat} {w : World} (line : Line made w) :
    (w.applied.map (·.counter)).Pairwise (· > ·) := served_order (line_served line)

/-- A call that is answered and neither commits nor is heard changes nothing. -/
theorem unheard {w : World} {k : Call} (a : w.answer k ≠ .filed) (lost : k.reaches = false) :
    w.take k = w := by
  have quiet : ∀ t, w.hear k t = w := by
    intro t
    unfold World.hear
    simp [lost]
  unfold World.take
  split
  next => rfl
  next => rfl
  next => exact quiet _
  next => exact quiet _
  next => exact quiet _
  next filed => exact absurd filed a

/-- A carried call of `r`: it names no watermark and is judged under the row's own. -/
def World.carry (w : World) (r : Record) (commits reaches : Bool) : Call :=
  { counter := r.counter, seed := r.seed, heard := min w.row.heard (r.counter - 1), bound := true,
    commits, reaches }

/-- A carried call of a record its author handed over is a call of the author's store. -/
theorem carry_own {made : Nat → Nat} {w : World} {r : Record} (reach : Reach made w)
    (sent : r ∈ w.sent) (seed : r.seed = made r.counter) (commits reaches : Bool) :
    (w.carry r commits reaches).Own made w :=
  ⟨sent, seed, Nat.le_trans (Nat.min_le_left _ _) (reach_held reach).heard_fenced⟩

/-- A carried call that commits leaves the row's watermark where it stood. -/
theorem carry_keeps (w : World) (r : Record) (commits reaches : Bool) :
    (w.commit (w.carry r commits reaches)).row.heard = w.row.heard := by
  show max w.row.heard (min w.row.heard (r.counter - 1)) = w.row.heard
  omega

/-- A copy's call of a counter above the store's next. -/
def ahead : Call :=
  { counter := 2, seed := 7, heard := 0, bound := true, commits := true, reaches := true }

/-- The store's own first record, sent beside it. -/
def first : Call := { stray with reaches := true }

/-- What `Straight` admits once calls go together: a record commits after a later one of its
writer. -/
theorem late : ((World.init.take ahead).take first).applied.map (·.counter) = [1, 2] := by
  decide

/-- The first piece answers that record `passed` and commits nothing below a counter committed. -/
theorem kept :
    ((World.init.serve ahead).serve first).applied.map (·.counter) = [2] ∧
      ((World.init.serve ahead).serve first).told first.record = some .passed := by
  decide

end Embedded.Straight
