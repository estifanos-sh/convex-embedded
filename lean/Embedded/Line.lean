import Embedded.Straight

/-!
# Line: Straight's judgment, one call at a time

The first piece of `Straight` to be built, modelled before its code: the deployment judges a call as
`Straight` does and a failed call files nothing, while a store still sends one call at a time and
the handler still runs before the crossing that judges it. It would replace the filing of a
handler's refusal by the call that met it (`docs/spec/sync/push.yaml, Refused`); `Serial`, `Behind`
and `docs/spec/mutations/admission.yaml, Counter, Gap` stand, a writer's next counter one past the
newest its row holds filed or under its watermark.

A store that sends one call at a time calls a record only once every record below it is committed
or under the watermark the row holds (`Call.Waited`, a `Call.Next`). So a record it holds refused,
one it ended itself among them, stays queued until a call has passed its counter (`World.pass`),
and is neither acknowledged nor named at a connect before that. In `Straight` that call is the
watermark alone; the first piece sends the record's stub, which spends the counter under its seed.
After either, the row holds the counter and runs nothing at or below it again, and the model takes
the stub as the watermark (`Straight` models no refusal's receipt, so what a later call of a passed
counter is answered differs). Nothing else is owed for a refusal.

A store refuses a record it has sent only on an answer of a call the row judged: its own call's
failure, or its asking of the record by counter and seed (`Call.ask`), a call that runs no handler.
A record that committed on a call whose answer was lost is so answered `applied` and never refused
(`asked_applied`), and one answered not filed is not committed (`ask_unfiled`). No store refuses a
sent record on its own word: the record's calls failing with no answer of the row's say nothing of
it.

A carrier is a step of the model (`Lines`). A store hands a carrier its queue in counter order
(`hand`), whose first record has every record below it applied or under a watermark the deployment
answered. The carrier calls the lowest record it holds, and goes on to the next only past an
answer of `applied`; any other answer drops that record and every later one it holds, in one write
(`Custody.after`), and they wait for their author. A call whose answer is lost goes again (`lost`).
A carried call names no watermark and is judged under the row's own (`carry`), so it raises nothing
(`carry_keeps`). Every carried call is then a call of such a store (`lines_line`), so what is proved
of one holds with its carriers. A carrier that drops a failed record and still calls the one after
it breaks this: its author's own call of the dropped record is answered `passed`, and the record
never ran (`skipped`).

- `line_above`: every counter the deployment runs for such a store is above every one committed, so
  its records commit in counter order (`line_order`), as `Counter` and `Behind` have it today. The
  history `Straight` admits and they forbid, a record committed after a later one of its writer,
  needs calls sent together (`late`).
- `serve`, `served_order`: the deployment may so keep one comparison of today's, answering `passed`
  a counter at or below one committed that it would otherwise run, and then a writer's records
  commit in counter order whoever sends, a copy of the store among them (`kept`). No store that
  sends one call at a time meets that answer (`line_serve`), so what `Straight` proves of one store
  stands under it (`line_reach`).
- `judge`, `line_judge`, `restore_caught`: the deployment keeps today's other comparison too,
  answering a counter past the next one unrun. No store that waits meets it while its row stands,
  and a row moved back below what the store names is moved by neither its next call nor its pass.
- `owed`, `unpassed`, `through_take`: the store is never stuck, whatever order it refused its
  records in; it may not call past one it has not passed; and what it found as it sent a call still
  holds as the call arrives.
- `unheard`: a call that is answered and neither commits nor is heard changes nothing. `stale`, a
  record prepared first and a resend rolled back are such calls, so the handler running before its
  judgment, in a nested call the crossing can roll back, is no state of the model.

Assumed of a carrier: its custody is durable, so a restart calls no record it dropped. Assumed of a
store: what it holds refused is as durable as the record it queues, so a restart passes it and
never calls it whole.

Not modelled, as in `Straight`: what a record's handler reads or merges, the receipt a filed counter
keeps beside its seed, and the identity a carried call runs under. `answer` keeps `Straight`'s
`beyond`, which the first piece does not build: a call more than `window` past its watermark is run
by the code and is no step here.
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

/-- The row holds `n`: under its watermark, or at or below a counter it filed. -/
def World.Holds (w : World) (n : Nat) : Prop := n ≤ w.row.heard ∨ ∃ c ∈ w.row.filed, n ≤ c

instance (w : World) (n : Nat) : Decidable (w.Holds n) := by
  unfold World.Holds
  infer_instance

/-- Every record through `n` is committed or under the watermark the row holds: what such a store
has of the counter before its next record, and of the counter it names at a connect
(`docs/spec/sync/drift.yaml, Diverged`), the one before the first record it still queues. -/
def World.Through (made : Nat → Nat) (w : World) (n : Nat) : Prop :=
  ∀ c, 0 < c → c ≤ n → c ≤ w.row.heard ∨ (⟨c, made c⟩ : Record) ∈ w.applied

/-- The row holds every counter such a store names, so a row that does not hold one lost what it
once answered (`docs/spec/sync/reset.md, Forgotten`). -/
theorem through_holds {made : Nat → Nat} {w : World} {n : Nat} (inv : Inv w)
    (through : w.Through made n) : w.Holds n := by
  rcases Nat.eq_zero_or_pos n with zero | pos
  · exact .inl (by omega)
  · rcases through n pos (Nat.le_refl n) with under | held
    · exact .inl under
    · rcases inv.applied_kept _ held with low | ⟨filed, _⟩
      · exact .inl low
      · exact .inr ⟨n, filed, Nat.le_refl n⟩

/-- A call of such a store: every record below its own is committed or under the watermark the
row holds. A record it holds refused is neither until it is passed, so it stays queued until
then. -/
structure Call.Waited (made : Nat → Nat) (k : Call) (w : World) : Prop where
  below : w.Through made (k.counter - 1)

theorem Call.Waited.next {made : Nat → Nat} {k : Call} {w : World} (waited : k.Waited made w) :
    k.Next made w :=
  ⟨fun c pos low => .inr (waited.below c pos (by omega))⟩

/-- The call that passes a refused record's counter, `h`, as the first piece takes it: held to the
next counter as a record is, so one naming a counter past it raises nothing. It is `Straight`'s
watermark alone; the first piece sends the record's stub, which the row sees the same way. -/
def World.pass (w : World) (h : Nat) : World := if w.Holds (h - 1) then w.mark h else w

/-- The one such a store sends is taken as `Straight` takes it. -/
theorem through_pass {made : Nat → Nat} {w : World} {h : Nat} (inv : Inv w)
    (through : w.Through made (h - 1)) : w.pass h = w.mark h := by
  unfold World.pass
  simp [through_holds inv through]

/-- One store, never copied, that sends one call at a time, and its carriers. -/
inductive Line (made : Nat → Nat) : World → Prop where
  | init : Line made World.init
  | take {w : World} {k : Call} : Line made w → k.Own made w → k.Waited made w →
      Line made (w.take k)
  | forget {w : World} {r : Record} : Line made w → w.fenced < r.counter →
      w.told r ≠ some .refused ∧ w.told r ≠ some .ended → Line made (w.forget r)
  | fence {w : World} {n : Nat} : Line made w →
      (∀ c, 0 < c → c ≤ n → w.told ⟨c, made c⟩ ≠ none) → Line made (w.fence n)
  | send {w : World} {r : Record} : Line made w → w.told r ≠ some .ended →
      Line made (w.send r)
  | ended {w : World} {r : Record} : Line made w → r ∉ w.sent → Line made (w.ended r)
  | pass {w : World} {h : Nat} : Line made w → h ≤ w.fenced → Line made (w.pass h)

/-- One call at a time is a behaviour of the one store `Straight` proves of. -/
theorem line_reach {made : Nat → Nat} {w : World} (line : Line made w) : Reach made w := by
  induction line with
  | init => exact .init
  | take _ own _ reach => exact .take reach own
  | forget _ past kind reach => exact .forget reach past kind
  | fence _ told reach => exact .fence reach told
  | send _ live reach => exact .send reach live
  | ended _ unsent reach => exact .ended reach unsent
  | pass _ under reach =>
    unfold World.pass
    split
    · exact .mark reach under
    · exact reach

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
  | @take w k _ own waited lined =>
    unfold World.take
    split
    next => exact lined
    next => exact lined
    next => exact hear_lined k _ lined
    next => exact hear_lined k _ lined
    next => exact hear_lined k _ lined
    next => exact hear_lined k _ (commit_lined lined own waited.next)
  | forget _ _ _ lined => exact ⟨lined.own, lined.below⟩
  | fence _ _ lined => exact ⟨lined.own, lined.below⟩
  | send _ _ lined => exact ⟨lined.own, lined.below⟩
  | ended _ _ lined => exact ⟨lined.own, lined.below⟩
  | @pass w h _ _ lined =>
    unfold World.pass
    split
    · refine ⟨lined.own, fun r kept c pos low => ?_⟩
      show c ≤ max w.row.heard h ∨ (⟨c, made c⟩ : Record) ∈ w.applied
      rcases lined.below r kept c pos low with under | held
      · exact .inl (by omega)
      · exact .inr held
    · exact lined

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
  | pass _ _ served =>
    unfold World.pass
    split
    · exact .mark served
    · exact served

/-- A store that sends one call at a time commits its records in counter order. -/
theorem line_order {made : Nat → Nat} {w : World} (line : Line made w) :
    (w.applied.map (·.counter)).Pairwise (· > ·) := served_order (line_served line)

/-- The deployment as the first piece is built: a call past its writer's next counter runs
nothing, and its store meets it as `Forgotten`; any other is judged by `serve`. -/
def World.judge (w : World) (k : Call) : World := if w.Holds (k.counter - 1) then w.serve k else w

/-- No store that waits meets that refusal while its row stands. -/
theorem line_judge {made : Nat → Nat} {w : World} {k : Call} (line : Line made w)
    (waited : k.Waited made w) : w.judge k = w.take k := by
  unfold World.judge
  simp [through_holds (any_inv (reach_any (line_reach line))) waited.below, line_serve k line]

/-- A row moved back below what its store names, by a restore or an edit, is moved by neither the
store's next call nor the pass of it. `w` is any world, whatever row a restore left in it. -/
theorem restore_caught {w : World} {k : Call} (lost : ¬w.Holds (k.counter - 1)) :
    w.judge k = w ∧ w.pass k.counter = w := by
  simp [World.judge, World.pass, lost]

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

/-- The store asks of a record by its counter and seed: a call that runs no handler. -/
def Call.ask (k : Call) : Call := { k with commits := false }

/-- A record asked of and answered not filed is not committed. -/
theorem ask_unfiled {w : World} (any : Any w) {k : Call} (a : w.answer k.ask = .failed) :
    k.record ∉ w.applied := by
  have inv := any_inv any
  have ⟨_, above, fresh⟩ := answer_run (.inr a)
  intro held
  rcases inv.applied_kept _ held with low | ⟨kept, _⟩
  · have low : k.counter ≤ w.row.heard := low
    have above : w.row.heard < k.counter := above
    omega
  · exact fresh kept

/-- A record that committed on a call whose answer was lost is answered `applied` when asked. -/
theorem asked_applied : (World.init.take stray).answer own.ask = .applied := by
  decide

theorem take_applied {w : World} {r : Record} (k : Call) (held : r ∈ w.applied) :
    r ∈ (w.take k).applied := by
  unfold World.take
  split
  next => exact held
  next => exact held
  next => rw [hear_applied]; exact held
  next => rw [hear_applied]; exact held
  next => rw [hear_applied]; exact held
  next => rw [hear_applied, commit_applied]; exact List.mem_cons_of_mem _ held

theorem take_sent (w : World) (k : Call) : (w.take k).sent = w.sent := by
  unfold World.take
  split
  next => rfl
  next => rfl
  next => exact hear_sent _ _ _
  next => exact hear_sent _ _ _
  next => exact hear_sent _ _ _
  next => rw [hear_sent]; rfl

/-- A record whose call is answered `filed` or `applied` is committed. -/
theorem take_applies {w : World} {k : Call} (inv : Inv w)
    (a : w.answer k = .filed ∨ w.answer k = .applied) : k.record ∈ (w.take k).applied := by
  unfold World.take
  split
  next other => rw [other] at a; rcases a with a | a <;> cases a
  next other => rw [other] at a; rcases a with a | a <;> cases a
  next other => rw [other] at a; rcases a with a | a <;> cases a
  next same =>
    rw [hear_applied]
    have ⟨kept, seed⟩ := answer_applied same
    have held := inv.filed_applied _ kept
    rw [seed] at held
    exact held
  next other => rw [other] at a; rcases a with a | a <;> cases a
  next => rw [hear_applied, commit_applied]; exact List.mem_cons_self

/-- What a store found as it sent a call still holds as the call arrives. -/
theorem through_take {made : Nat → Nat} {w : World} {n : Nat} (k : Call)
    (through : w.Through made n) : (w.take k).Through made n := by
  intro c pos low
  rcases through c pos low with under | held
  · have := heard_grows w k
    exact .inl (by omega)
  · exact .inr (take_applied k held)

/-- A store is never stuck: whatever it was told of its records through `n`, in whatever order it
refused or ended them, passing each one not committed, at its turn and under a fence, brings it to
where its next call goes. -/
theorem owed {made : Nat → Nat} {w : World} (line : Line made w) :
    ∀ n, (∀ c, 0 < c → c ≤ n → w.told ⟨c, made c⟩ ≠ none) →
      ∃ w', Line made w' ∧ w'.Through made n ∧ w'.applied = w.applied ∧ w'.told = w.told
  | 0, _ => ⟨w, line, fun _ _ _ => by omega, rfl, rfl⟩
  | n + 1, told => by
    obtain ⟨w', line', through, applied, same⟩ :=
      owed line n (fun c pos low => told c pos (by omega))
    by_cases committed : (⟨n + 1, made (n + 1)⟩ : Record) ∈ w'.applied
    · refine ⟨w', line', fun c pos low => ?_, applied, same⟩
      by_cases last : c = n + 1
      · exact .inr (last ▸ committed)
      · exact through c pos (by omega)
    · have heard : ∀ c, 0 < c → c ≤ n + 1 → w'.told ⟨c, made c⟩ ≠ none := same ▸ told
      have inv : Inv (w'.fence (n + 1)) :=
        any_inv (reach_any (line_reach (.fence line' heard)))
      have taken := through_pass (made := made) (w := w'.fence (n + 1)) (h := n + 1) inv through
      have under : n + 1 ≤ (w'.fence (n + 1)).fenced := Nat.le_max_right _ _
      refine ⟨(w'.fence (n + 1)).pass (n + 1), .pass (.fence line' heard) under, ?_, ?_, ?_⟩
      · intro c pos low
        rw [taken]
        exact .inl (Nat.le_trans low (Nat.le_max_right _ _))
      · rw [taken]; exact applied
      · rw [taken]; exact same

/-- A carrier's custody of the store's records: it calls `next`, and holds through `upto - 1`. -/
structure Custody where
  next : Nat
  upto : Nat

/-- The custody after its call is answered: past a record answered `applied`, or holding none. -/
def Custody.after (c : Custody) (a : Answer) : Custody :=
  if a = .filed ∨ a = .applied then { c with next := c.next + 1 } else { c with upto := c.next }

/-- Every record below the one a carrier calls next is committed or under the row's watermark, and
its store handed over each record it holds. -/
structure Custody.Kept (made : Nat → Nat) (c : Custody) (w : World) : Prop where
  below : ∀ x, 0 < x → x < c.next → x ≤ w.row.heard ∨ (⟨x, made x⟩ : Record) ∈ w.applied
  sent : ∀ x, c.next ≤ x → x < c.upto → (⟨x, made x⟩ : Record) ∈ w.sent

theorem kept_take {made : Nat → Nat} {c : Custody} {w : World} (k : Call)
    (kept : c.Kept made w) : c.Kept made (w.take k) := by
  refine ⟨fun x pos low => ?_, fun x low high => ?_⟩
  · rcases kept.below x pos low with under | held
    · have := heard_grows w k
      exact .inl (by omega)
    · exact .inr (take_applied k held)
  · rw [take_sent]; exact kept.sent x low high

/-- One store that sends one call at a time, and the carriers it hands its queue to. -/
inductive Lines (made : Nat → Nat) : World → List Custody → Prop where
  | init : Lines made World.init []
  | take {w : World} {k : Call} {cs : List Custody} : Lines made w cs → k.Own made w →
      k.Waited made w → Lines made (w.take k) cs
  | forget {w : World} {r : Record} {cs : List Custody} : Lines made w cs →
      w.fenced < r.counter → w.told r ≠ some .refused ∧ w.told r ≠ some .ended →
      Lines made (w.forget r) cs
  | fence {w : World} {n : Nat} {cs : List Custody} : Lines made w cs →
      (∀ c, 0 < c → c ≤ n → w.told ⟨c, made c⟩ ≠ none) → Lines made (w.fence n) cs
  | send {w : World} {r : Record} {cs : List Custody} : Lines made w cs →
      w.told r ≠ some .ended → Lines made (w.send r) cs
  | ended {w : World} {r : Record} {cs : List Custody} : Lines made w cs → r ∉ w.sent →
      Lines made (w.ended r) cs
  | pass {w : World} {h : Nat} {cs : List Custody} : Lines made w cs → h ≤ w.fenced →
      Lines made (w.pass h) cs
  /-- The store hands a carrier its queue from `c.next`. -/
  | hand {w : World} {cs : List Custody} {c : Custody} : Lines made w cs →
      (∀ x, 0 < x → x < c.next → x ≤ w.row.heard ∨ (⟨x, made x⟩ : Record) ∈ w.applied) →
      (∀ x, c.next ≤ x → x < c.upto → (⟨x, made x⟩ : Record) ∈ w.sent) →
      Lines made w (c :: cs)
  /-- A carrier calls the lowest record it holds; its author does not hear the answer. -/
  | carry {w : World} {before behind : List Custody} {c : Custody} (commits : Bool) :
      Lines made w (before ++ c :: behind) → c.next < c.upto →
      Lines made (w.take (w.carry ⟨c.next, made c.next⟩ commits false))
        (before ++ c.after (w.answer (w.carry ⟨c.next, made c.next⟩ commits false)) :: behind)
  /-- A carrier's call whose answer is lost: it holds what it held, and calls again. -/
  | lost {w : World} {cs : List Custody} {c : Custody} (commits : Bool) : Lines made w cs →
      c ∈ cs → c.next < c.upto →
      Lines made (w.take (w.carry ⟨c.next, made c.next⟩ commits false)) cs

theorem lines_kept {made : Nat → Nat} {w : World} {cs : List Custody} (lines : Lines made w cs) :
    Line made w ∧ ∀ c ∈ cs, c.Kept made w := by
  induction lines with
  | init => exact ⟨.init, fun c held => (by cases held)⟩
  | take _ own waited ih =>
    exact ⟨.take ih.1 own waited, fun c held => kept_take _ (ih.2 c held)⟩
  | forget _ past kind ih =>
    exact ⟨.forget ih.1 past kind, fun c held => ⟨(ih.2 c held).below, (ih.2 c held).sent⟩⟩
  | fence _ told ih =>
    exact ⟨.fence ih.1 told, fun c held => ⟨(ih.2 c held).below, (ih.2 c held).sent⟩⟩
  | send _ live ih =>
    exact ⟨.send ih.1 live, fun c held => ⟨(ih.2 c held).below,
      fun x low high => List.mem_cons_of_mem _ ((ih.2 c held).sent x low high)⟩⟩
  | ended _ unsent ih =>
    exact ⟨.ended ih.1 unsent, fun c held => ⟨(ih.2 c held).below, (ih.2 c held).sent⟩⟩
  | @pass w h _ _ under ih =>
    refine ⟨.pass ih.1 under, fun c held => ?_⟩
    unfold World.pass
    split
    · refine ⟨fun x pos low => ?_, (ih.2 c held).sent⟩
      show x ≤ max w.row.heard h ∨ (⟨x, made x⟩ : Record) ∈ w.applied
      rcases (ih.2 c held).below x pos low with low | kept
      · exact .inl (by omega)
      · exact .inr kept
    · exact ih.2 c held
  | hand _ below sent ih =>
    refine ⟨ih.1, fun c held => ?_⟩
    rcases List.mem_cons.mp held with same | old
    · exact same ▸ ⟨below, sent⟩
    · exact ih.2 c old
  | @carry w before behind c commits _ more ih =>
    have kept := ih.2 c (List.mem_append.mpr (.inr List.mem_cons_self))
    have inv := any_inv (reach_any (line_reach ih.1))
    have sent := kept.sent c.next (Nat.le_refl _) more
    have own := carry_own (line_reach ih.1) sent rfl commits false
    have waited : (w.carry ⟨c.next, made c.next⟩ commits false).Waited made w :=
      ⟨fun x pos (low : x ≤ c.next - 1) => kept.below x pos (by omega)⟩
    refine ⟨.take ih.1 own waited, fun d held => ?_⟩
    rcases List.mem_append.mp held with early | rest
    · exact kept_take _ (ih.2 d (List.mem_append.mpr (.inl early)))
    rcases List.mem_cons.mp rest with same | later
    · rw [same]
      unfold Custody.after
      split
      · next applies =>
        refine ⟨fun x pos low => ?_, fun x low high => ?_⟩
        · have low : x < c.next + 1 := low
          by_cases at_ : x = c.next
          · subst at_
            exact .inr (take_applies inv applies)
          · exact (kept_take _ kept).below x pos (by omega)
        · have low : c.next + 1 ≤ x := low
          exact (kept_take _ kept).sent x (by omega) high
      · refine ⟨(kept_take _ kept).below, fun x low high => ?_⟩
        have low : c.next ≤ x := low
        have high : x < c.next := high
        omega
    · exact kept_take _ (ih.2 d (List.mem_append.mpr (.inr (List.mem_cons_of_mem _ later))))
  | @lost w cs c commits _ holds more ih =>
    have kept := ih.2 c holds
    have sent := kept.sent c.next (Nat.le_refl _) more
    have own := carry_own (line_reach ih.1) sent rfl commits false
    have waited : (w.carry ⟨c.next, made c.next⟩ commits false).Waited made w :=
      ⟨fun x pos (low : x ≤ c.next - 1) => kept.below x pos (by omega)⟩
    exact ⟨.take ih.1 own waited, fun d held => kept_take _ (ih.2 d held)⟩

/-- Every call of a carrier is a call of a store that sends one call at a time. -/
theorem lines_line {made : Nat → Nat} {w : World} {cs : List Custody} (lines : Lines made w cs) :
    Line made w := (lines_kept lines).1

/-- A store and its carriers commit its records in counter order. -/
theorem lines_order {made : Nat → Nat} {w : World} {cs : List Custody}
    (lines : Lines made w cs) : (w.applied.map (·.counter)).Pairwise (· > ·) :=
  line_order (lines_line lines)

/-- A carrier's call of the first record: it fails, and its author does not hear. -/
def dropped : Call := { own with reaches := false }

/-- The call of the second record by a carrier that dropped the first alone. -/
def onward : Call :=
  { counter := 2, seed := 0, heard := 0, bound := true, commits := true, reaches := false }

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

/-- A store that ended its first record unsent may not call its second until it has passed the
first: the row holds nothing below it. -/
theorem unpassed :
    ¬next.Waited (fun _ => 0) (((World.init.ended own.record).fence 1).send next.record) ∧
      next.Waited (fun _ => 0)
        ((((World.init.ended own.record).fence 1).send next.record).pass 1) := by
  refine ⟨fun waited => ?_, ⟨fun c pos (low : c ≤ 1) => .inl ?_⟩⟩
  · rcases waited.below 1 (by decide) (by decide) with under | held
    · exact absurd under (by decide)
    · cases held
  · have first : c = 1 := by omega
    subst first
    decide

/-- A refused record not yet passed is not held by the row: a store that named it at a connect
would read a healthy row as one moved back. The counter before it is held. -/
theorem unmarked : ¬(World.init.take own).Holds 1 ∧ (World.init.take own).Holds 0 := by
  decide

/-- A pass past the next counter raises nothing: the row a restore moved back stays where the
restore left it, and the record after it meets a counter past the next. -/
theorem restored : (World.init.pass 2).row.heard = 0 ∧ ¬(World.init.pass 2).Holds 2 := by
  decide

/-- A carrier that drops a failed record and still calls the one after it: its author's own call of
the dropped record is answered `passed`, and the record never ran. -/
theorem skipped :
    (((World.init.serve dropped).serve onward).serve first).told first.record = some .passed ∧
      first.record ∉ (((World.init.serve dropped).serve onward).serve first).applied := by
  decide

end Embedded.Straight
