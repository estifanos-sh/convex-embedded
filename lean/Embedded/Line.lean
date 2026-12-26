/-!
# Line: Straight's judgment, one call at a time

The first piece of `Straight` to be built, modelled before its code. A store sends one call at a
time. The handler runs before the row judges its record, and a handler that fails fails the call:
nothing of it stays and the store is told nothing (`failed_silent`). The record then goes as its
stub (`Piece.stub`), a call that runs no handler and, at a counter nothing has filed, files the
record's refusal under its counter and seed, a receipt kept beside `Straight`'s row
(`Piece.stubbed`). Its answer may be lost (`stub_lost`), and every later call of the record is
answered refused from that receipt (`stub_resent`, `lost_resent`). A record the store ends unsent
goes as its stub too. It would replace the filing of a handler's refusal by the call that met it
(`docs/spec/sync/push.yaml, Refused`); `Serial`, `Behind` and
`docs/spec/mutations/admission.yaml, Counter, Gap` stand, a writer's next counter one past the
newest its row holds filed, refused or under its watermark.

A store calls a record only once every record below it is committed, filed refused, or under the
watermark its row holds (`Call.Waited`). Nothing sends the watermark alone.

- `refused_unapplied`: a store told a record was refused holds one that never commits, for it is
  told so only on an answer from the refusal's receipt, and no counter is filed both ways.
- `line_above`, `line_order`: every counter the deployment runs for such a store is above every one
  committed, so its records commit in counter order, as `Counter` and `Behind` have it today. The
  history `Straight` admits and they forbid, a record committed after a later one of its writer,
  needs calls sent together (`late`).
- `serve`, `served_order`: the deployment may so keep one comparison of today's, answering `passed`
  a counter at or below one committed that it would otherwise run, and then a writer's records
  commit in counter order whoever sends, a copy of the store among them (`kept`). No store that
  sends one call at a time meets that answer (`line_serve`).
- `held`, `line_judge`, `restore_caught`: the deployment keeps today's other comparison too,
  leaving a counter past the next one unrun. No store that waits meets it while its row stands, and
  a row moved back below what the store names is moved by neither its next call nor its next stub.
- `owed`, `unstubbed`, `through_take`, `through_stub`: the store is never stuck, whatever order it
  refused or ended its records in; it may not call past one it has not stubbed; and what it found
  as it sent a call still holds as the call arrives.
- `unheard`: a call that is answered and neither commits nor is heard changes nothing. `stale`, a
  record prepared first and a resend rolled back are such calls, so the handler running before its
  judgment is no state of the model.

A carrier is a step of the model (`Lines`). A store hands a carrier its queue in counter order
(`hand`), whose first record has every record below it applied, refused or under the watermark. The
carrier calls the lowest record it holds, and goes on to the next only past an answer of `applied`;
any other answer drops that record and every later one it holds, in one write (`Custody.after`),
and they wait for their author. A call whose answer is lost goes again (`lost`). A carried call
names no watermark and is judged under the row's own (`carry`), so it raises nothing
(`carry_keeps`). Every carried call is then a call of such a store (`lines_line`), so what is proved
of one holds with its carriers. A carrier that drops a failed record and still calls the one after
it breaks this: its author's own call of the dropped record is answered `passed`, and the record
never ran (`skipped`).

A record asked of by its counter and seed (`Call.ask`) and answered not filed is not committed
(`ask_unfiled`), and one that committed on a call whose answer was lost is answered `applied`
(`asked_applied`).

Assumed of a carrier: its custody is durable, so a restart calls no record it dropped.

Not modelled, as in `Straight`: what a record's handler reads or merges, the receipt an applied
record keeps beside its seed, and the identity a carried call runs under. `answer` keeps
`Straight`'s `beyond`, which the first piece does not build: a call more than `window` past its
watermark is run by the code and is no step here.
-/

namespace Embedded.Straight



/-- Convex's `OPERATION_QUEUE_BUFFER_SIZE`: the mutations one session queues, and how far past its
watermark a sender's call may be. -/
def window : Nat := 1000

structure Record where
  counter : Nat
  seed : Nat
  deriving DecidableEq

/-- The writer's admission row. -/
structure Row where
  /-- The counter through which a sender of the writer's has had every answer under a fence. -/
  heard : Nat
  /-- The counters above `heard` whose records committed. -/
  filed : List Nat
  /-- The seed of the record each filed counter committed. -/
  seed : Nat → Nat

/-- The row as a commit of counter `c` and seed `s`, sent heard through `h`, leaves it. -/
def Row.file (r : Row) (c s h : Nat) : Row where
  heard := max r.heard h
  filed := (c :: r.filed).filter (max r.heard h < ·)
  seed := fun x => if x = c then s else r.seed x

theorem mem_file {r : Row} {c s h x : Nat} :
    x ∈ (r.file c s h).filed ↔ (x = c ∨ x ∈ r.filed) ∧ max r.heard h < x := by
  simp only [Row.file, List.mem_filter, List.mem_cons, decide_eq_true_eq]

/-- What a sender holds of a record it has settled. -/
inductive Told where
  | applied
  | refused
  | passed
  /-- Ended by its own store, never sent. -/
  | ended
  deriving DecidableEq

/-- One call of a record, as the deployment takes it. -/
structure Call where
  counter : Nat
  seed : Nat
  /-- The counter through which its sender had every answer under a fence as it sent the call. -/
  heard : Nat
  /-- Its session is the one the writer's row is bound to. -/
  bound : Bool
  /-- Its handler commits on the rows it meets. -/
  commits : Bool
  /-- Its answer reaches its sender. -/
  reaches : Bool

def Call.record (k : Call) : Record := ⟨k.counter, k.seed⟩

inductive Answer where
  | unbound
  | beyond
  | passed
  | applied
  | filed
  | failed
  deriving DecidableEq

structure World where
  row : Row
  /-- The records whose handlers committed, the newest first. -/
  applied : List Record
  told : Record → Option Told
  /-- The records committed after their sender was told they were refused. -/
  late : List Record
  /-- The counter through which the one store's fences cover its settlements. -/
  fenced : Nat
  /-- The records the one store has sent a call of, or handed a carrier. -/
  sent : List Record

def World.init : World where
  row := { heard := 0, filed := [], seed := fun _ => 0 }
  applied := []
  told := fun _ => none
  late := []
  fenced := 0
  sent := []

def World.answer (w : World) (k : Call) : Answer :=
  if k.bound = false then .unbound
  else if k.heard < k.counter ∧ k.counter ≤ k.heard + window then
    if k.counter ≤ w.row.heard then .passed
    else if k.counter ∈ w.row.filed then
      if w.row.seed k.counter = k.seed then .applied else .passed
    else if k.commits = true then .filed
    else .failed
  else .beyond

/-- The sender settles the call's record at the first answer it hears of it. -/
def World.hear (w : World) (k : Call) (t : Told) : World :=
  if k.reaches = true ∧ w.told k.record = none then
    { w with told := fun x => if x = k.record then some t else w.told x }
  else w

def World.commit (w : World) (k : Call) : World :=
  { w with
    row := w.row.file k.counter k.seed k.heard
    applied := k.record :: w.applied
    late := if w.told k.record = some .refused then k.record :: w.late else w.late }

def World.take (w : World) (k : Call) : World :=
  match w.answer k with
  | .unbound => w
  | .beyond => w
  | .passed => w.hear k .passed
  | .applied => w.hear k .applied
  | .failed => w.hear k .refused
  | .filed => (w.commit k).hear k .applied

/-- A settlement is lost. -/
def World.forget (w : World) (r : Record) : World :=
  { w with told := fun x => if x = r then none else w.told x }

/-- The store's fence covers its settlements through `n`. -/
def World.fence (w : World) (n : Nat) : World := { w with fenced := max w.fenced n }

/-- The watermark alone lands, under the session its writer's row is bound to. -/
def World.mark (w : World) (h : Nat) : World :=
  { w with
    row :=
      { w.row with
        heard := max w.row.heard h
        filed := w.row.filed.filter (max w.row.heard h < ·) } }

/-- The store sends a call of a record, or hands it to a carrier. -/
def World.send (w : World) (r : Record) : World := { w with sent := r :: w.sent }

/-- The store ends a record itself. -/
def World.ended (w : World) (r : Record) : World :=
  { w with told := fun x => if x = r then some .ended else w.told x }

/-- Any senders: any call, any settlement lost or laid. -/
inductive Any : World → Prop where
  | init : Any World.init
  | take {w : World} {k : Call} : Any w → Any (w.take k)
  | forget {w : World} {r : Record} : Any w → Any (w.forget r)
  | fence {w : World} {n : Nat} : Any w → Any (w.fence n)
  | send {w : World} {r : Record} : Any w → Any (w.send r)
  | ended {w : World} {r : Record} : Any w → Any (w.ended r)
  | mark {w : World} {h : Nat} : Any w → Any (w.mark h)

structure Inv (w : World) : Prop where
  applied_kept : ∀ r ∈ w.applied,
    r.counter ≤ w.row.heard ∨ (r.counter ∈ w.row.filed ∧ w.row.seed r.counter = r.seed)
  filed_applied : ∀ c ∈ w.row.filed, ⟨c, w.row.seed c⟩ ∈ w.applied
  filed_above : ∀ c ∈ w.row.filed, w.row.heard < c ∧ c ≤ w.row.heard + window
  filed_nodup : w.row.filed.Nodup
  once : (w.applied.map (·.counter)).Nodup
  applied_true : ∀ r, w.told r = some .applied → r ∈ w.applied
  refused_late : ∀ r, w.told r = some .refused → r ∈ w.applied → r ∈ w.late

theorem hear_row (w : World) (k : Call) (t : Told) : (w.hear k t).row = w.row := by
  unfold World.hear
  split <;> rfl

theorem hear_applied (w : World) (k : Call) (t : Told) : (w.hear k t).applied = w.applied := by
  unfold World.hear
  split <;> rfl

theorem hear_late (w : World) (k : Call) (t : Told) : (w.hear k t).late = w.late := by
  unfold World.hear
  split <;> rfl

theorem hear_fenced (w : World) (k : Call) (t : Told) : (w.hear k t).fenced = w.fenced := by
  unfold World.hear
  split <;> rfl

theorem hear_keeps {w : World} {k : Call} {t : Told} {x : Record} (known : w.told x ≠ none) :
    (w.hear k t).told x ≠ none := by
  unfold World.hear
  split
  · show (if x = k.record then some t else w.told x) ≠ none
    split
    · simp
    · exact known
  · exact known

theorem hear_from {w : World} {k : Call} {t s : Told} {x : Record}
    (now : (w.hear k t).told x = some s) :
    w.told x = some s ∨ (x = k.record ∧ s = t ∧ w.told x = none) := by
  unfold World.hear at now
  split at now
  next heard =>
    by_cases same : x = k.record
    · have : some t = some s := by simpa [same] using now
      exact .inr ⟨same, (Option.some.inj this).symm, same ▸ heard.2⟩
    · exact .inl (by simpa [same] using now)
  next => exact .inl now

theorem forget_from {w : World} {r x : Record} {t : Told} (now : (w.forget r).told x = some t) :
    w.told x = some t := by
  have now : (if x = r then none else w.told x) = some t := now
  split at now
  · cases now
  · exact now

theorem ended_from {w : World} {r x : Record} {t : Told} (now : (w.ended r).told x = some t)
    (other : t ≠ .ended) : w.told x = some t := by
  have now : (if x = r then some .ended else w.told x) = some t := now
  split at now
  · exact absurd (Option.some.inj now).symm other
  · exact now

/-- A call that runs its handler is shaped, and names a counter above the watermark and not
filed. -/
theorem answer_run {w : World} {k : Call} (a : w.answer k = .filed ∨ w.answer k = .failed) :
    (k.heard < k.counter ∧ k.counter ≤ k.heard + window) ∧
      w.row.heard < k.counter ∧ k.counter ∉ w.row.filed := by
  unfold World.answer at a
  split at a
  · rcases a with a | a <;> cases a
  · split at a
    · next shape =>
      split at a
      · rcases a with a | a <;> cases a
      · split at a
        · split at a <;> rcases a with a | a <;> cases a
        · exact ⟨shape, by omega, by assumption⟩
    · rcases a with a | a <;> cases a

theorem answer_applied {w : World} {k : Call} (a : w.answer k = .applied) :
    k.counter ∈ w.row.filed ∧ w.row.seed k.counter = k.seed := by
  unfold World.answer at a
  split at a
  · cases a
  · split at a
    · split at a
      · cases a
      · split at a
        · split at a
          · exact ⟨by assumption, by assumption⟩
          · cases a
        · split at a <;> cases a
    · cases a

theorem hear_inv {w : World} {k : Call} {t : Told} (inv : Inv w)
    (applied : t = .applied → k.record ∈ w.applied)
    (refused : t = .refused → k.record ∉ w.applied) : Inv (w.hear k t) := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rw [hear_row, hear_applied]; exact inv.applied_kept
  · rw [hear_row, hear_applied]; exact inv.filed_applied
  · rw [hear_row]; exact inv.filed_above
  · rw [hear_row]; exact inv.filed_nodup
  · rw [hear_applied]; exact inv.once
  · intro r now
    rw [hear_applied]
    rcases hear_from now with old | ⟨same, kind, _⟩
    · exact inv.applied_true r old
    · subst same
      exact applied kind.symm
  · intro r now held
    rw [hear_applied] at held
    rw [hear_late]
    rcases hear_from now with old | ⟨same, kind, _⟩
    · exact inv.refused_late r old held
    · subst same
      exact absurd held (refused kind.symm)

theorem commit_row (w : World) (k : Call) :
    (w.commit k).row = w.row.file k.counter k.seed k.heard := rfl

theorem commit_applied (w : World) (k : Call) : (w.commit k).applied = k.record :: w.applied := rfl

theorem file_seed (r : Row) (c s h x : Nat) :
    (r.file c s h).seed x = if x = c then s else r.seed x := rfl

theorem commit_inv {w : World} {k : Call} (inv : Inv w) (a : w.answer k = .filed) :
    Inv (w.commit k) := by
  have ⟨⟨before, window⟩, above, fresh⟩ := answer_run (.inl a)
  have unheld : ∀ r ∈ w.applied, r.counter ≠ k.counter := by
    intro r held same
    rcases inv.applied_kept r held with low | ⟨kept, _⟩
    · omega
    · exact fresh (same ▸ kept)
  have past : max w.row.heard k.heard < k.counter := by omega
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro r held
    rw [commit_row, file_seed]
    rw [commit_applied] at held
    rcases List.mem_cons.mp held with same | held
    · subst same
      exact .inr ⟨mem_file.mpr ⟨.inl rfl, past⟩, by simp [Call.record]⟩
    · by_cases low : r.counter ≤ max w.row.heard k.heard
      · exact .inl low
      · rcases inv.applied_kept r held with old | ⟨kept, seed⟩
        · exact absurd (Nat.le_trans old (Nat.le_max_left _ _)) low
        · refine .inr ⟨mem_file.mpr ⟨.inr kept, by omega⟩, ?_⟩
          simpa [unheld r held] using seed
  · intro c held
    rw [commit_row] at held
    rw [commit_row, commit_applied, file_seed]
    rcases (mem_file.mp held).1 with same | old
    · subst same
      simp [Call.record]
    · have other : c ≠ k.counter := fun same => fresh (same ▸ old)
      have kept : (if c = k.counter then k.seed else w.row.seed c) = w.row.seed c := by
        simp [other]
      rw [kept]
      exact List.mem_cons_of_mem _ (inv.filed_applied c old)
  · intro c held
    rw [commit_row] at held ⊢
    have ⟨from_, over⟩ := mem_file.mp held
    refine ⟨over, ?_⟩
    show c ≤ max w.row.heard k.heard + Straight.window
    rcases from_ with same | old
    · omega
    · have := (inv.filed_above c old).2
      omega
  · rw [commit_row]
    exact (List.nodup_cons.mpr ⟨fresh, inv.filed_nodup⟩).sublist List.filter_sublist
  · rw [commit_applied]
    show (k.counter :: w.applied.map (·.counter)).Nodup
    refine List.nodup_cons.mpr ⟨?_, inv.once⟩
    intro held
    obtain ⟨r, held, same⟩ := List.mem_map.mp held
    exact unheld r held same
  · intro r now
    exact List.mem_cons_of_mem _ (inv.applied_true r now)
  · intro r now held
    show r ∈ (if w.told k.record = some .refused then k.record :: w.late else w.late)
    rcases List.mem_cons.mp held with same | held
    · subst same
      split
      · exact List.mem_cons_self
      · next other => exact absurd now other
    · have was := inv.refused_late r now held
      split
      · exact List.mem_cons_of_mem _ was
      · exact was

theorem take_inv {w : World} {k : Call} (inv : Inv w) : Inv (w.take k) := by
  unfold World.take
  split
  next => exact inv
  next => exact inv
  next => exact hear_inv inv (fun kind => by cases kind) (fun kind => by cases kind)
  next a =>
    have ⟨kept, seed⟩ := answer_applied a
    have held := inv.filed_applied _ kept
    rw [seed] at held
    exact hear_inv inv (fun _ => held) (fun kind => by cases kind)
  next a =>
    have ⟨_, above, fresh⟩ := answer_run (.inr a)
    refine hear_inv inv (fun kind => by cases kind) (fun _ held => ?_)
    rcases inv.applied_kept _ held with low | ⟨kept, _⟩
    · have low : k.counter ≤ w.row.heard := low
      omega
    · exact fresh kept
  next a =>
    exact hear_inv (commit_inv inv a) (fun _ => List.mem_cons_self)
      (fun kind => by cases kind)

theorem forget_inv {w : World} (r : Record) (inv : Inv w) : Inv (w.forget r) :=
  ⟨inv.applied_kept, inv.filed_applied, inv.filed_above, inv.filed_nodup, inv.once,
    fun x now => inv.applied_true x (forget_from now),
    fun x now held => inv.refused_late x (forget_from now) held⟩

theorem mem_mark {w : World} {h c : Nat} :
    c ∈ (w.mark h).row.filed ↔ c ∈ w.row.filed ∧ max w.row.heard h < c := by
  simp only [World.mark, List.mem_filter, decide_eq_true_eq]

theorem mark_inv {w : World} (h : Nat) (inv : Inv w) : Inv (w.mark h) := by
  refine ⟨?_, ?_, ?_, inv.filed_nodup.sublist List.filter_sublist, inv.once, inv.applied_true,
    inv.refused_late⟩
  · intro r held
    show r.counter ≤ max w.row.heard h ∨
      (r.counter ∈ (w.mark h).row.filed ∧ w.row.seed r.counter = r.seed)
    by_cases low : r.counter ≤ max w.row.heard h
    · exact .inl low
    · rcases inv.applied_kept r held with old | ⟨kept, seed⟩
      · exact absurd (Nat.le_trans old (Nat.le_max_left _ _)) low
      · exact .inr ⟨mem_mark.mpr ⟨kept, by omega⟩, seed⟩
  · intro c held
    exact inv.filed_applied c (mem_mark.mp held).1
  · intro c held
    have ⟨kept, over⟩ := mem_mark.mp held
    refine ⟨over, ?_⟩
    show c ≤ max w.row.heard h + window
    have := (inv.filed_above c kept).2
    omega

theorem init_inv : Inv World.init := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro r held; cases held
  · intro c held; cases held
  · intro c held; cases held
  · exact List.nodup_nil
  · exact List.nodup_nil
  · intro r told; cases told
  · intro r told; cases told

theorem any_inv {w : World} (any : Any w) : Inv w := by
  induction any with
  | init => exact init_inv
  | take _ inv => exact take_inv inv
  | forget _ inv => exact forget_inv _ inv
  | fence _ inv => exact ⟨inv.applied_kept, inv.filed_applied, inv.filed_above, inv.filed_nodup,
      inv.once, inv.applied_true, inv.refused_late⟩
  | send _ inv => exact ⟨inv.applied_kept, inv.filed_applied, inv.filed_above, inv.filed_nodup,
      inv.once, inv.applied_true, inv.refused_late⟩
  | ended _ inv => exact ⟨inv.applied_kept, inv.filed_applied, inv.filed_above, inv.filed_nodup,
      inv.once, fun x now => inv.applied_true x (ended_from now (by decide)),
      fun x now held => inv.refused_late x (ended_from now (by decide)) held⟩
  | mark _ inv => exact mark_inv _ inv

/-- At most one record commits at a counter, whoever sends. -/
theorem once {w : World} (any : Any w) : (w.applied.map (·.counter)).Nodup := (any_inv any).once

/-- A record answered `applied` was committed. -/
theorem applied_true {w : World} (any : Any w) {k : Call} (a : w.answer k = .applied) :
    k.record ∈ w.applied := by
  have ⟨kept, seed⟩ := answer_applied a
  have held := (any_inv any).filed_applied _ kept
  rw [seed] at held
  exact held

/-- A record told refused and committed all the same was committed after its sender was told. -/
theorem refused_late {w : World} (any : Any w) {r : Record} (told : w.told r = some .refused)
    (held : r ∈ w.applied) : r ∈ w.late := (any_inv any).refused_late r told held

/-- No call lowers the row's watermark. -/
theorem heard_grows (w : World) (k : Call) : w.row.heard ≤ (w.take k).row.heard := by
  unfold World.take
  split
  · exact Nat.le_refl _
  · exact Nat.le_refl _
  · rw [hear_row]; exact Nat.le_refl _
  · rw [hear_row]; exact Nat.le_refl _
  · rw [hear_row]; exact Nat.le_refl _
  · rw [hear_row]; exact Nat.le_max_left _ _

/-- A call of the one store: of a record it sent, its own at that counter, its watermark under a
fence. -/
structure Call.Own (made : Nat → Nat) (k : Call) (w : World) : Prop where
  sent : k.record ∈ w.sent
  seed : k.seed = made k.counter
  fenced : k.heard ≤ w.fenced

/-- One store, never copied: it loses only settlements no fence covers, never a refusal or its own
ending of a record, and ends only a record it never sent. -/
inductive Reach (made : Nat → Nat) : World → Prop where
  | init : Reach made World.init
  | take {w : World} {k : Call} : Reach made w → k.Own made w → Reach made (w.take k)
  | forget {w : World} {r : Record} : Reach made w → w.fenced < r.counter →
      w.told r ≠ some .refused ∧ w.told r ≠ some .ended → Reach made (w.forget r)
  | fence {w : World} {n : Nat} : Reach made w →
      (∀ c, 0 < c → c ≤ n → w.told ⟨c, made c⟩ ≠ none) → Reach made (w.fence n)
  | send {w : World} {r : Record} : Reach made w → w.told r ≠ some .ended →
      Reach made (w.send r)
  | ended {w : World} {r : Record} : Reach made w → r ∉ w.sent → Reach made (w.ended r)
  | mark {w : World} {h : Nat} : Reach made w → h ≤ w.fenced → Reach made (w.mark h)

structure Held (made : Nat → Nat) (w : World) : Prop where
  heard_fenced : w.row.heard ≤ w.fenced
  fenced_told : ∀ c, 0 < c → c ≤ w.fenced → w.told ⟨c, made c⟩ ≠ none
  filed_made : ∀ c ∈ w.row.filed, w.row.seed c = made c
  applied_sent : ∀ r ∈ w.applied, r ∈ w.sent
  ended_unsent : ∀ r, w.told r = some .ended → r ∉ w.sent

theorem hear_sent (w : World) (k : Call) (t : Told) : (w.hear k t).sent = w.sent := by
  unfold World.hear
  split <;> rfl

theorem hear_held {made : Nat → Nat} {w : World} {k : Call} {t : Told} (held : Held made w)
    (other : t ≠ .ended) : Held made (w.hear k t) := by
  refine ⟨?_, ?_, ?_, ?_, ?_⟩
  · rw [hear_row, hear_fenced]; exact held.heard_fenced
  · intro c pos low
    rw [hear_fenced] at low
    exact hear_keeps (held.fenced_told c pos low)
  · rw [hear_row]; exact held.filed_made
  · rw [hear_applied, hear_sent]; exact held.applied_sent
  · intro r now
    rw [hear_sent]
    rcases hear_from now with old | ⟨_, kind, _⟩
    · exact held.ended_unsent r old
    · exact absurd kind.symm other

theorem commit_held {made : Nat → Nat} {w : World} {k : Call} (held : Held made w)
    (own : k.Own made w) : Held made (w.commit k) := by
  refine ⟨?_, held.fenced_told, ?_, ?_, held.ended_unsent⟩
  · show max w.row.heard k.heard ≤ w.fenced
    have := held.heard_fenced
    have := own.fenced
    omega
  · intro c kept
    rw [commit_row] at kept
    rw [commit_row, file_seed]
    by_cases same : c = k.counter
    · simpa [same] using own.seed
    · have old := (mem_file.mp kept).1.resolve_left same
      simpa [same] using held.filed_made c old
  · intro r kept
    rw [commit_applied] at kept
    rcases List.mem_cons.mp kept with same | old
    · exact same ▸ own.sent
    · exact held.applied_sent r old

theorem take_held {made : Nat → Nat} {w : World} {k : Call} (held : Held made w)
    (own : k.Own made w) : Held made (w.take k) := by
  unfold World.take
  split
  · exact held
  · exact held
  · exact hear_held held (by decide)
  · exact hear_held held (by decide)
  · exact hear_held held (by decide)
  · exact hear_held (commit_held held own) (by decide)

theorem reach_held {made : Nat → Nat} {w : World} (reach : Reach made w) : Held made w := by
  induction reach with
  | init =>
    refine ⟨Nat.le_refl _, ?_, ?_, ?_, ?_⟩
    · intro c pos low
      have : c ≤ 0 := low
      omega
    · intro c kept; cases kept
    · intro r kept; cases kept
    · intro r told; cases told
  | take _ own held => exact take_held held own
  | @forget w r _ past _ held =>
    refine ⟨held.heard_fenced, ?_, held.filed_made, held.applied_sent,
      fun x now => held.ended_unsent x (forget_from now)⟩
    intro c pos low
    have low : c ≤ w.fenced := low
    show (if (⟨c, made c⟩ : Record) = r then none else w.told ⟨c, made c⟩) ≠ none
    split
    · next same =>
      have at_ : c = r.counter := congrArg Record.counter same
      omega
    · exact held.fenced_told c pos low
  | @fence w n _ told held =>
    refine ⟨?_, ?_, held.filed_made, held.applied_sent, held.ended_unsent⟩
    · show w.row.heard ≤ max w.fenced n
      have := held.heard_fenced
      omega
    · intro c pos low
      have low : c ≤ max w.fenced n := low
      by_cases old : c ≤ w.fenced
      · exact held.fenced_told c pos old
      · exact told c pos (by omega)
  | @send w r _ live held =>
    refine ⟨held.heard_fenced, held.fenced_told, held.filed_made,
      fun x kept => List.mem_cons_of_mem _ (held.applied_sent x kept), ?_⟩
    intro x now kept
    rcases List.mem_cons.mp kept with same | old
    · exact live (same ▸ now)
    · exact held.ended_unsent x now old
  | @ended w r _ unsent held =>
    refine ⟨held.heard_fenced, ?_, held.filed_made, held.applied_sent, ?_⟩
    · intro c pos low
      show (if (⟨c, made c⟩ : Record) = r then some Told.ended else w.told ⟨c, made c⟩) ≠ none
      split
      · simp
      · exact held.fenced_told c pos low
    · intro x now
      have now : (if x = r then some Told.ended else w.told x) = some .ended := now
      split at now
      · next same => exact same ▸ unsent
      · exact held.ended_unsent x now
  | @mark w h _ under held =>
    refine ⟨?_, held.fenced_told, ?_, held.applied_sent, held.ended_unsent⟩
    · show max w.row.heard h ≤ w.fenced
      have := held.heard_fenced
      omega
    · intro c kept
      exact held.filed_made c (mem_mark.mp kept).1

theorem reach_any {made : Nat → Nat} {w : World} (reach : Reach made w) : Any w := by
  induction reach with
  | init => exact .init
  | take _ _ any => exact .take any
  | forget _ _ _ any => exact .forget any
  | fence _ _ any => exact .fence any
  | send _ _ any => exact .send any
  | ended _ _ any => exact .ended any
  | mark _ _ any => exact .mark any

/-- The record's own call: it fails, and its store hears so. -/
def own : Call :=
  { counter := 1, seed := 0, heard := 0, bound := true, commits := false, reaches := true }

/-- An older call of the same record, on a closed socket or a carrier's: it commits, unheard. -/
def stray : Call := { own with commits := true, reaches := false }

/-- The store's next record, sent once a fence covered the first's refusal. -/
def next : Call :=
  { counter := 2, seed := 0, heard := 1, bound := true, commits := true, reaches := true }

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

/-- The store asks of a record by its counter and seed: a call that runs no handler. -/
def Call.ask (k : Call) : Call := { k with commits := false }

/-- The row could run this call: no watermark, session or filed counter answers it. -/
def World.Free (w : World) (k : Call) : Prop := w.answer k = .filed ∨ w.answer k = .failed

instance (w : World) (k : Call) : Decidable (w.Free k) := by
  unfold World.Free
  infer_instance

/-- The first piece's deployment: `Straight`'s, and the refusals its stubs filed, each the receipt
of its record's counter and seed. -/
structure Piece where
  world : World
  stubbed : List Record

def Piece.init : Piece := ⟨World.init, []⟩

/-- A refusal is filed at `n`. -/
def Piece.Spent (p : Piece) (n : Nat) : Prop := ∃ r ∈ p.stubbed, r.counter = n

instance (p : Piece) (n : Nat) : Decidable (p.Spent n) := by
  unfold Piece.Spent
  infer_instance

/-- The answer from a filed refusal: refused for its record, `passed` for another. -/
def Piece.receipt (p : Piece) (k : Call) : World :=
  p.world.hear k (if k.record ∈ p.stubbed then .refused else .passed)

/-- A record's call, its handler run before the row judges it: a handler that fails leaves nothing
and tells nothing, unless the row or a receipt answers the call without its run. -/
def Piece.take (p : Piece) (k : Call) : Piece :=
  if p.world.Free k then
    if p.Spent k.counter then { p with world := p.receipt k }
    else if k.commits = true then { p with world := p.world.serve k }
    else p
  else { p with world := p.world.serve k }

/-- A record's stub: a call that runs no handler and, at a counter nothing has filed, files its
refusal. -/
def Piece.stub (p : Piece) (k : Call) : Piece :=
  if p.world.Free k.ask then
    if p.Spent k.counter then { p with world := p.receipt k }
    else { world := p.world.hear k .refused, stubbed := k.record :: p.stubbed }
  else { p with world := p.world.serve k.ask }

/-- The row holds `n`: under its watermark, or at or below a counter it filed, applied or
refused. -/
def Piece.Holds (p : Piece) (n : Nat) : Prop :=
  n ≤ p.world.row.heard ∨ (∃ c ∈ p.world.row.filed, n ≤ c) ∨ ∃ r ∈ p.stubbed, n ≤ r.counter

instance (p : Piece) (n : Nat) : Decidable (p.Holds n) := by
  unfold Piece.Holds
  infer_instance

/-- Every record through `n` is committed, filed refused, or under the watermark the row holds:
what a store has of the counter before its next record, and of the counter it names at a connect
(`docs/spec/sync/drift.yaml, Diverged`), the one before the first record it still queues. -/
def Piece.Through (made : Nat → Nat) (p : Piece) (n : Nat) : Prop :=
  ∀ c, 0 < c → c ≤ n → c ≤ p.world.row.heard ∨ (⟨c, made c⟩ : Record) ∈ p.world.applied ∨
    (⟨c, made c⟩ : Record) ∈ p.stubbed

/-- A call of a store that sends one call at a time. -/
structure Call.Waited (made : Nat → Nat) (k : Call) (p : Piece) : Prop where
  below : p.Through made (k.counter - 1)

/-- One store, never copied, that sends one call at a time, and its carriers. -/
inductive Line (made : Nat → Nat) : Piece → Prop where
  | init : Line made Piece.init
  | take {p : Piece} {k : Call} : Line made p → k.Own made p.world → k.Waited made p →
      Line made (p.take k)
  /-- The stub of a record the store sent, whose call failed, or of one it ended unsent. -/
  | stub {p : Piece} {k : Call} : Line made p → k.seed = made k.counter →
      k.heard ≤ p.world.fenced →
      k.record ∈ p.world.sent ∨ p.world.told k.record = some .ended → k.Waited made p →
      Line made (p.stub k)
  | forget {p : Piece} {r : Record} : Line made p → p.world.fenced < r.counter →
      p.world.told r ≠ some .refused ∧ p.world.told r ≠ some .ended →
      Line made { p with world := p.world.forget r }
  | fence {p : Piece} {n : Nat} : Line made p →
      (∀ c, 0 < c → c ≤ n → p.world.told ⟨c, made c⟩ ≠ none) →
      Line made { p with world := p.world.fence n }
  | send {p : Piece} {r : Record} : Line made p → p.world.told r ≠ some .ended →
      Line made { p with world := p.world.send r }
  | ended {p : Piece} {r : Record} : Line made p → r ∉ p.world.sent →
      Line made { p with world := p.world.ended r }

theorem free_shape {w : World} {k : Call} (free : w.Free k) :
    w.row.heard < k.counter ∧ k.counter ∉ w.row.filed :=
  ⟨(answer_run free).2.1, (answer_run free).2.2⟩

/-- A counter the row could run is one an asking of it answers not filed. -/
theorem free_ask {w : World} {k : Call} (free : w.Free k) : w.answer k.ask = .failed := by
  unfold World.Free World.answer at free
  unfold World.answer Call.ask
  dsimp only
  split at free
  · rcases free with a | a <;> cases a
  · next bound =>
    split at free
    · next shape =>
      split at free
      · rcases free with a | a <;> cases a
      · next above =>
        split at free
        · split at free <;> rcases free with a | a <;> cases a
        · next fresh => simp [bound, shape, above, fresh]
    · rcases free with a | a <;> cases a

theorem free_commits {w : World} {k : Call} (free : w.Free k) (commits : k.commits = true) :
    w.answer k = .filed := by
  unfold World.Free World.answer at free
  unfold World.answer
  split at free
  · rcases free with a | a <;> cases a
  · next bound =>
    split at free
    · next shape =>
      split at free
      · rcases free with a | a <;> cases a
      · next above =>
        split at free
        · split at free <;> rcases free with a | a <;> cases a
        · next fresh => simp [bound, shape, above, fresh, commits]
    · rcases free with a | a <;> cases a

theorem serve_taken {w : World} {k : Call} (taken : ¬w.Free k) : w.serve k = w.take k := by
  unfold World.serve
  split
  · next both => exact absurd both.1 taken
  · rfl

/-- A call that runs nothing changes only what its store is told. -/
theorem take_unfiled {w : World} {k : Call} (a : w.answer k ≠ .filed) :
    (w.take k).row = w.row ∧ (w.take k).applied = w.applied ∧ (w.take k).fenced = w.fenced ∧
      (w.take k).sent = w.sent := by
  unfold World.take
  split
  next => exact ⟨rfl, rfl, rfl, rfl⟩
  next => exact ⟨rfl, rfl, rfl, rfl⟩
  next => exact ⟨hear_row _ _ _, hear_applied _ _ _, hear_fenced _ _ _, hear_sent _ _ _⟩
  next => exact ⟨hear_row _ _ _, hear_applied _ _ _, hear_fenced _ _ _, hear_sent _ _ _⟩
  next => exact ⟨hear_row _ _ _, hear_applied _ _ _, hear_fenced _ _ _, hear_sent _ _ _⟩
  next filed => exact absurd filed a

/-- A store already told of a record is told nothing new by a call that runs nothing. -/
theorem take_told {w : World} {k : Call} (a : w.answer k ≠ .filed) (told : w.told k.record ≠ none) :
    w.take k = w := by
  have quiet : ∀ t, w.hear k t = w := by
    intro t
    unfold World.hear
    simp [told]
  unfold World.take
  split
  next => rfl
  next => rfl
  next => exact quiet _
  next => exact quiet _
  next => exact quiet _
  next filed => exact absurd filed a

theorem hear_refused {w : World} {k : Call} (a : w.answer k.ask = .failed) :
    w.hear k .refused = w.take k.ask := by
  unfold World.take
  rw [a]
  rfl

theorem serve_hears {w : World} {k : Call} {x : Record} (a : w.answer k ≠ .filed)
    (told : (w.serve k).told x = some .refused) (not : w.answer k ≠ .failed) :
    w.told x = some .refused := by
  have taken : ¬w.Free k := fun free => free.elim a not
  rw [serve_taken taken] at told
  unfold World.take at told
  split at told
  next => exact told
  next => exact told
  next =>
    rcases hear_from told with old | ⟨_, kind, _⟩
    · exact old
    · cases kind
  next =>
    rcases hear_from told with old | ⟨_, kind, _⟩
    · exact old
    · cases kind
  next other => exact absurd other not
  next other => exact absurd other a

theorem through_holds {made : Nat → Nat} {p : Piece} {n : Nat} (inv : Inv p.world)
    (through : p.Through made n) : p.Holds n := by
  rcases Nat.eq_zero_or_pos n with zero | pos
  · exact .inl (by omega)
  · rcases through n pos (Nat.le_refl n) with under | held | refused
    · exact .inl under
    · rcases inv.applied_kept _ held with low | ⟨filed, _⟩
      · exact .inl low
      · exact .inr (.inl ⟨n, filed, Nat.le_refl n⟩)
    · exact .inr (.inr ⟨_, refused, Nat.le_refl n⟩)

/-- What holds of every store that sends one call at a time. -/
structure Lined (made : Nat → Nat) (p : Piece) : Prop where
  reach : Reach made p.world
  seeds : ∀ r ∈ p.stubbed, r.seed = made r.counter
  /-- No counter is filed both applied and refused. -/
  apart : ∀ r ∈ p.stubbed, ∀ x ∈ p.world.applied, x.counter ≠ r.counter
  own : ∀ r ∈ p.world.applied, r.seed = made r.counter
  below : ∀ r ∈ p.world.applied, ∀ c, 0 < c → c < r.counter →
    c ≤ p.world.row.heard ∨ (⟨c, made c⟩ : Record) ∈ p.world.applied ∨
      (⟨c, made c⟩ : Record) ∈ p.stubbed
  refused : ∀ x, p.world.told x = some .refused → x ∈ p.stubbed
  order : (p.world.applied.map (·.counter)).Pairwise (· > ·)

theorem unfiled_counter {made : Nat → Nat} {p : Piece} {k : Call} (lined : Lined made p)
    (free : p.world.Free k) : ∀ x ∈ p.world.applied, x.counter ≠ k.counter := by
  intro x held same
  have ⟨above, fresh⟩ := free_shape free
  rcases (any_inv (reach_any lined.reach)).applied_kept x held with low | ⟨filed, _⟩
  · omega
  · exact fresh (same ▸ filed)

theorem lined_above {made : Nat → Nat} {p : Piece} {k : Call} (lined : Lined made p)
    (free : p.world.Free k) (unspent : ¬p.Spent k.counter) :
    ∀ r ∈ p.world.applied, r.counter < k.counter := by
  intro r kept
  have other := unfiled_counter lined free
  have above := (free_shape free).1
  refine Nat.lt_of_le_of_ne (Nat.le_of_not_lt fun past => ?_) (other r kept)
  rcases lined.below r kept k.counter (by omega) past with low | held | refused
  · omega
  · exact other _ held rfl
  · exact unspent ⟨_, refused, rfl⟩

theorem spent_record {made : Nat → Nat} {p : Piece} {k : Call} (lined : Lined made p)
    (seed : k.seed = made k.counter) (spent : p.Spent k.counter) : k.record ∈ p.stubbed := by
  obtain ⟨r, held, same⟩ := spent
  have record : r = k.record := by
    show r = ⟨k.counter, k.seed⟩
    rw [seed, ← same, ← lined.seeds r held]
  exact record ▸ held

/-- Telling a store its filed refusal, or a stub's filing of it, keeps what holds of it. -/
theorem lined_refused {made : Nat → Nat} {p : Piece} {w : World} {k : Call}
    {stubbed : List Record} (lined : Lined made p) (reach : Reach made w)
    (row : w.row = p.world.row) (applied : w.applied = p.world.applied)
    (told : ∀ x, w.told x = some .refused → p.world.told x = some .refused ∨ x = k.record)
    (within : ∀ x ∈ p.stubbed, x ∈ stubbed) (mine : k.record ∈ stubbed)
    (seeds : ∀ r ∈ stubbed, r.seed = made r.counter)
    (apart : ∀ r ∈ stubbed, ∀ x ∈ p.world.applied, x.counter ≠ r.counter) :
    Lined made ⟨w, stubbed⟩ := by
  refine ⟨reach, seeds, ?_, ?_, ?_, ?_, ?_⟩
  · dsimp only; rw [applied]; exact apart
  · dsimp only; rw [applied]; exact lined.own
  · dsimp only
    rw [applied, row]
    intro r kept c pos low
    rcases lined.below r kept c pos low with under | held | refused
    · exact .inl under
    · exact .inr (.inl held)
    · exact .inr (.inr (within _ refused))
  · intro x now
    rcases told x now with old | same
    · exact within _ (lined.refused x old)
    · exact same ▸ mine
  · dsimp only; rw [applied]; exact lined.order

/-- A call that runs nothing and tells no refusal keeps what holds of the store. -/
theorem lined_quiet {made : Nat → Nat} {p : Piece} {w : World} (lined : Lined made p)
    (reach : Reach made w) (row : w.row = p.world.row) (applied : w.applied = p.world.applied)
    (told : ∀ x, w.told x = some .refused → p.world.told x = some .refused) :
    Lined made { p with world := w } := by
  refine ⟨reach, lined.seeds, ?_, ?_, ?_, fun x now => lined.refused x (told x now), ?_⟩
  · dsimp only; rw [applied]; exact lined.apart
  · dsimp only; rw [applied]; exact lined.own
  · dsimp only; rw [applied, row]; exact lined.below
  · dsimp only; rw [applied]; exact lined.order

theorem lined_receipt {made : Nat → Nat} {p : Piece} {k : Call} (lined : Lined made p)
    (seed : k.seed = made k.counter) (free : p.world.answer k.ask = .failed)
    (spent : p.Spent k.counter)
    (sent : k.record ∈ p.world.sent ∨ p.world.told k.record = some .ended)
    (fenced : k.heard ≤ p.world.fenced) : Lined made { p with world := p.receipt k } := by
  have mine := spent_record lined seed spent
  have heard : p.receipt k = p.world.hear k .refused := by
    unfold Piece.receipt
    rw [if_pos mine]
  rw [heard]
  have reach : Reach made (p.world.hear k .refused) := by
    rcases sent with sent | ended
    · rw [hear_refused free]
      exact .take lined.reach ⟨sent, seed, fenced⟩
    · have : p.world.hear k .refused = p.world := by
        unfold World.hear
        simp [ended]
      rw [this]
      exact lined.reach
  refine lined_refused (k := k) lined reach (hear_row _ _ _) (hear_applied _ _ _) ?_
    (fun _ held => held) mine lined.seeds lined.apart
  intro x now
  rcases hear_from now with old | ⟨same, _, _⟩
  · exact .inl old
  · exact .inr same

theorem line_lined {made : Nat → Nat} {p : Piece} (line : Line made p) : Lined made p := by
  induction line with
  | init =>
    exact ⟨.init, fun _ h => (by cases h), fun _ h => (by cases h), fun _ h => (by cases h),
      fun _ h => (by cases h), fun _ h => (by cases h), List.Pairwise.nil⟩
  | @take p k _ own waited lined =>
    unfold Piece.take
    split
    · next free =>
      split
      · next spent =>
        exact lined_receipt lined own.seed (free_ask free) spent (.inl own.sent) own.fenced
      · next unspent =>
        split
        · next commits =>
          have filed := free_commits free commits
          have above := lined_above lined free unspent
          have served : p.world.serve k = p.world.take k := by
            unfold World.serve
            split
            · next both =>
              obtain ⟨_, r, kept, le⟩ := both
              have := above r kept
              omega
            · rfl
          have took : p.world.take k = (p.world.commit k).hear k .applied := by
            unfold World.take
            rw [filed]
          have applied : (p.world.serve k).applied = k.record :: p.world.applied := by
            rw [served, took, hear_applied, commit_applied]
          have row : (p.world.serve k).row = p.world.row.file k.counter k.seed k.heard := by
            rw [served, took, hear_row, commit_row]
          have grown : p.world.row.heard ≤ (p.world.serve k).row.heard := by
            rw [served]
            exact heard_grows _ _
          refine ⟨served ▸ .take lined.reach own, lined.seeds, ?_, ?_, ?_, ?_, ?_⟩
          · intro r held x kept
            dsimp only at held kept
            rw [applied] at kept
            rcases List.mem_cons.mp kept with same | old
            · rw [same]
              exact fun at_ => unspent ⟨r, held, at_.symm⟩
            · exact lined.apart r held x old
          · intro r kept
            dsimp only at kept
            rw [applied] at kept
            rcases List.mem_cons.mp kept with same | old
            · rw [same]; exact own.seed
            · exact lined.own r old
          · intro r kept c pos low
            dsimp only at kept ⊢
            rw [applied] at kept ⊢
            rcases List.mem_cons.mp kept with same | old
            · have low : c < k.counter := by rw [same] at low; exact low
              rcases waited.below c pos (by omega) with under | held | refused
              · exact .inl (Nat.le_trans under grown)
              · exact .inr (.inl (List.mem_cons_of_mem _ held))
              · exact .inr (.inr refused)
            · rcases lined.below r old c pos low with under | held | refused
              · exact .inl (Nat.le_trans under grown)
              · exact .inr (.inl (List.mem_cons_of_mem _ held))
              · exact .inr (.inr refused)
          · intro x now
            dsimp only at now
            rw [served, took] at now
            rcases hear_from now with old | ⟨_, kind, _⟩
            · exact lined.refused x old
            · cases kind
          · dsimp only
            rw [applied, List.map_cons, List.pairwise_cons]
            refine ⟨fun c held => ?_, lined.order⟩
            obtain ⟨r, kept, rfl⟩ := List.mem_map.mp held
            exact above r kept
        · exact lined
    · next taken =>
      have a : p.world.answer k ≠ .filed := fun h => taken (.inl h)
      have b : p.world.answer k ≠ .failed := fun h => taken (.inr h)
      have same := take_unfiled a
      rw [← serve_taken taken] at same
      exact lined_quiet lined (serve_taken taken ▸ .take lined.reach own) same.1 same.2.1
        (fun x now => serve_hears a now b)
  | @stub p k _ seed fenced sent _ lined =>
    unfold Piece.stub
    split
    · next free =>
      have asked : p.world.answer k.ask = .failed := by
        rcases free with h | h
        · exact absurd h (by
            unfold World.answer Call.ask
            dsimp only
            repeat' split
            all_goals simp_all)
        · exact h
      split
      · next spent => exact lined_receipt lined seed asked spent sent fenced
      · next unspent =>
        have reach : Reach made (p.world.hear k .refused) := by
          rcases sent with sent | ended
          · rw [hear_refused asked]
            exact .take lined.reach ⟨sent, seed, fenced⟩
          · have : p.world.hear k .refused = p.world := by
              unfold World.hear
              simp [ended]
            rw [this]
            exact lined.reach
        refine lined_refused (k := k) lined reach (hear_row _ _ _) (hear_applied _ _ _) ?_
          (fun _ held => List.mem_cons_of_mem _ held) List.mem_cons_self ?_ ?_
        · intro x now
          rcases hear_from now with old | ⟨same, _, _⟩
          · exact .inl old
          · exact .inr same
        · intro r held
          rcases List.mem_cons.mp held with same | old
          · rw [same]; exact seed
          · exact lined.seeds r old
        · intro r held x kept
          rcases List.mem_cons.mp held with same | old
          · rw [same]
            exact unfiled_counter lined (.inr asked) x kept
          · exact lined.apart r old x kept
    · next taken =>
      have a : p.world.answer k.ask ≠ .filed := fun h => taken (.inl h)
      have b : p.world.answer k.ask ≠ .failed := fun h => taken (.inr h)
      have same := take_unfiled a
      rw [← serve_taken taken] at same
      have reach : Reach made (p.world.serve k.ask) := by
        rcases sent with sent | ended
        · exact serve_taken taken ▸ .take lined.reach ⟨sent, seed, fenced⟩
        · have told : p.world.told k.ask.record ≠ none := by
            show p.world.told k.record ≠ none
            simp [ended]
          rw [serve_taken taken, take_told a told]
          exact lined.reach
      exact lined_quiet lined reach same.1 same.2.1 (fun x now => serve_hears a now b)
  | @forget p r _ past kind lined =>
    exact lined_quiet lined (.forget lined.reach past kind) rfl rfl
      (fun x now => forget_from now)
  | @fence p n _ told lined =>
    exact lined_quiet lined (.fence lined.reach told) rfl rfl (fun x now => now)
  | @send p r _ live lined =>
    exact lined_quiet lined (.send lined.reach live) rfl rfl (fun x now => now)
  | @ended p r _ unsent lined =>
    exact lined_quiet lined (.ended lined.reach unsent) rfl rfl
      (fun x now => ended_from now (by decide))

/-- One call at a time is a behaviour of the one store `Straight` proves of. -/
theorem line_reach {made : Nat → Nat} {p : Piece} (line : Line made p) : Reach made p.world :=
  (line_lined line).reach

/-- A store told a record was refused holds one that never commits. -/
theorem refused_unapplied {made : Nat → Nat} {p : Piece} {r : Record} (line : Line made p)
    (told : p.world.told r = some .refused) : r ∉ p.world.applied := fun kept =>
  (line_lined line).apart r ((line_lined line).refused r told) r kept rfl

/-- Every counter the deployment runs for a store that sends one call at a time is above every
one committed. -/
theorem line_above {made : Nat → Nat} {p : Piece} {k : Call} (line : Line made p)
    (free : p.world.Free k) (unspent : ¬p.Spent k.counter) :
    ∀ r ∈ p.world.applied, r.counter < k.counter :=
  lined_above (line_lined line) free unspent

/-- No store that sends one call at a time meets the first piece's own answer. -/
theorem line_serve {made : Nat → Nat} {p : Piece} {k : Call} (line : Line made p)
    (unspent : ¬p.Spent k.counter) : p.world.serve k = p.world.take k := by
  unfold World.serve
  split
  · next both =>
    obtain ⟨free, r, kept, le⟩ := both
    have := line_above line free unspent r kept
    omega
  · rfl

/-- A store that sends one call at a time commits its records in counter order. -/
theorem line_order {made : Nat → Nat} {p : Piece} (line : Line made p) :
    (p.world.applied.map (·.counter)).Pairwise (· > ·) := (line_lined line).order

/-- A call whose handler fails, at a counter nothing has filed, changes nothing. -/
theorem failed_silent {p : Piece} {k : Call} (free : p.world.Free k) (unspent : ¬p.Spent k.counter)
    (fails : k.commits = false) : p.take k = p := by
  unfold Piece.take
  simp [free, unspent, fails]

/-- A later call of a filed refusal runs nothing and is answered refused. -/
theorem stub_resent {p : Piece} {k : Call} (free : p.world.Free k) (filed : k.record ∈ p.stubbed) :
    p.take k = { p with world := p.world.hear k .refused } := by
  have spent : p.Spent k.counter := ⟨_, filed, rfl⟩
  unfold Piece.take Piece.receipt
  simp [free, spent, filed]

/-- A stub whose answer is lost changes nothing its store holds. -/
theorem stub_lost {p : Piece} {k : Call} (lost : k.reaches = false) :
    (p.stub k).world.told = p.world.told := by
  have quiet : ∀ (w : World) (k : Call) (t : Told), k.reaches = false → w.hear k t = w := by
    intro w k t h
    unfold World.hear
    simp [h]
  unfold Piece.stub Piece.receipt
  split
  · split
    · simp [quiet _ _ _ lost]
    · simp [quiet _ _ _ lost]
  · next taken =>
    have a : p.world.answer k.ask ≠ .filed := fun h => taken (.inl h)
    have b : p.world.answer k.ask ≠ .failed := fun h => taken (.inr h)
    have h : k.ask.reaches = false := lost
    show (p.world.serve k.ask).told = p.world.told
    rw [serve_taken taken]
    unfold World.take
    split
    next => rfl
    next => rfl
    next => rw [quiet _ _ _ h]
    next => rw [quiet _ _ _ h]
    next other => exact absurd other b
    next other => exact absurd other a

/-- The deployment as the first piece is built: a call past its writer's next counter leaves
everything, and its store meets that as `Forgotten`. -/
def Piece.held (p : Piece) (k : Call) (judged : Piece) : Piece :=
  if p.Holds (k.counter - 1) then judged else p

/-- No store that waits meets that refusal while its row stands. -/
theorem line_judge {made : Nat → Nat} {p q : Piece} {k : Call} (line : Line made p)
    (waited : k.Waited made p) : p.held k q = q := by
  unfold Piece.held
  simp [through_holds (any_inv (reach_any (line_reach line))) waited.below]

/-- A row moved back below what its store names, by a restore or an edit, is moved by neither the
store's next call nor its next stub. `p` is any piece, whatever a restore left in it. -/
theorem restore_caught {p : Piece} {k : Call} (lost : ¬p.Holds (k.counter - 1)) :
    p.held k (p.take k) = p ∧ p.held k (p.stub k) = p := by
  simp [Piece.held, lost]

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

/-- What a store found as it sent a call still holds as the call arrives. -/
def Piece.Grows (p q : Piece) : Prop :=
  p.world.row.heard ≤ q.world.row.heard ∧ (∀ x ∈ p.world.applied, x ∈ q.world.applied) ∧
    (∀ x ∈ p.stubbed, x ∈ q.stubbed) ∧ q.world.sent = p.world.sent

theorem grows_refl (p : Piece) : p.Grows p := ⟨Nat.le_refl _, fun _ h => h, fun _ h => h, rfl⟩

theorem serve_grows (w : World) (k : Call) :
    w.row.heard ≤ (w.serve k).row.heard ∧ (∀ x ∈ w.applied, x ∈ (w.serve k).applied) ∧
      (w.serve k).sent = w.sent := by
  unfold World.serve
  split
  · refine ⟨?_, ?_, hear_sent _ _ _⟩
    · rw [hear_row]; exact Nat.le_refl _
    · rw [hear_applied]; exact fun _ h => h
  · exact ⟨heard_grows _ _, fun _ h => take_applied k h, take_sent _ _⟩

theorem hear_grows (p : Piece) (k : Call) (t : Told) {stubbed : List Record}
    (within : ∀ x ∈ p.stubbed, x ∈ stubbed) : p.Grows ⟨p.world.hear k t, stubbed⟩ := by
  refine ⟨?_, ?_, within, hear_sent _ _ _⟩
  · show p.world.row.heard ≤ (p.world.hear k t).row.heard
    rw [hear_row]; exact Nat.le_refl _
  · show ∀ x ∈ p.world.applied, x ∈ (p.world.hear k t).applied
    rw [hear_applied]; exact fun _ h => h

theorem take_grows (p : Piece) (k : Call) : p.Grows (p.take k) := by
  have served : p.Grows { p with world := p.world.serve k } :=
    ⟨(serve_grows _ _).1, (serve_grows _ _).2.1, fun _ h => h, (serve_grows _ _).2.2⟩
  unfold Piece.take Piece.receipt
  split
  · split
    · exact hear_grows p k _ (fun _ h => h)
    · split
      · exact served
      · exact grows_refl p
  · exact served

theorem stub_grows (p : Piece) (k : Call) : p.Grows (p.stub k) := by
  unfold Piece.stub Piece.receipt
  split
  · split
    · exact hear_grows p k _ (fun _ h => h)
    · exact hear_grows p k _ (fun _ h => List.mem_cons_of_mem _ h)
  · exact ⟨(serve_grows _ _).1, (serve_grows _ _).2.1, fun _ h => h, (serve_grows _ _).2.2⟩

theorem through_grows {made : Nat → Nat} {p q : Piece} {n : Nat} (grows : p.Grows q)
    (through : p.Through made n) : q.Through made n := by
  intro c pos low
  rcases through c pos low with under | held | refused
  · exact .inl (Nat.le_trans under grows.1)
  · exact .inr (.inl (grows.2.1 _ held))
  · exact .inr (.inr (grows.2.2.1 _ refused))

theorem through_take {made : Nat → Nat} {p : Piece} {n : Nat} (k : Call)
    (through : p.Through made n) : (p.take k).Through made n :=
  through_grows (take_grows p k) through

theorem through_stub {made : Nat → Nat} {p : Piece} {n : Nat} (k : Call)
    (through : p.Through made n) : (p.stub k).Through made n :=
  through_grows (stub_grows p k) through

/-- A store is never stuck: whatever it was told of its records through `n`, in whatever order it
refused or ended them, a stub for each one neither committed nor filed refused, at its turn and
under a fence, brings it to where its next call goes, told nothing new. -/
theorem owed {made : Nat → Nat} {p : Piece} (line : Line made p) :
    ∀ n, (∀ c, 0 < c → c ≤ n → p.world.told ⟨c, made c⟩ ≠ none) →
      ∃ q, Line made q ∧ q.Through made n ∧ q.world.applied = p.world.applied ∧
        q.world.told = p.world.told
  | 0, _ => ⟨p, line, fun _ _ _ => by omega, rfl, rfl⟩
  | n + 1, told => by
    obtain ⟨q, line', through, applied, same⟩ :=
      owed line n (fun c pos low => told c pos (by omega))
    have covered : ∀ r : Piece, r.Through made n → (n + 1 ≤ r.world.row.heard ∨
        (⟨n + 1, made (n + 1)⟩ : Record) ∈ r.world.applied ∨
        (⟨n + 1, made (n + 1)⟩ : Record) ∈ r.stubbed) → r.Through made (n + 1) := by
      intro r below last c pos low
      by_cases at_ : c = n + 1
      · exact at_ ▸ last
      · exact below c pos (by omega)
    by_cases done : n + 1 ≤ q.world.row.heard ∨
        (⟨n + 1, made (n + 1)⟩ : Record) ∈ q.world.applied ∨
        (⟨n + 1, made (n + 1)⟩ : Record) ∈ q.stubbed
    · exact ⟨q, line', covered q through done, applied, same⟩
    · have known : ∀ c, 0 < c → c ≤ n + 1 → q.world.told ⟨c, made c⟩ ≠ none := same ▸ told
      have mine : q.world.told ⟨n + 1, made (n + 1)⟩ ≠ none := known _ (by omega) (by omega)
      let k : Call := ⟨n + 1, made (n + 1), n, true, false, true⟩
      -- Fence what came before, and hand the record to the wire unless the store ended it.
      let f : Piece := { q with world := q.world.fence n }
      have fenced : Line made f := .fence line' (fun c pos low => known c pos (by omega))
      obtain ⟨s, line'', row, held, filedset, tellings, fence, sent⟩ :
          ∃ s : Piece, Line made s ∧ s.world.row = q.world.row ∧
            s.world.applied = q.world.applied ∧ s.stubbed = q.stubbed ∧
            s.world.told = q.world.told ∧ n ≤ s.world.fenced ∧
            (k.record ∈ s.world.sent ∨ s.world.told k.record = some .ended) := by
        by_cases ended : q.world.told k.record = some .ended
        · exact ⟨f, fenced, rfl, rfl, rfl, rfl, Nat.le_max_right _ _, .inr ended⟩
        · exact ⟨{ f with world := f.world.send k.record }, .send fenced ended, rfl, rfl, rfl,
            rfl, Nat.le_max_right _ _, .inl List.mem_cons_self⟩
      have below : s.Through made n := by
        intro c pos low
        rw [row, held, filedset]
        exact through c pos low
      have inv := any_inv (reach_any (line_reach line''))
      have above : ¬(n + 1 ≤ s.world.row.heard) := by
        rw [row]; exact fun h => done (.inl h)
      have fresh : n + 1 ∉ s.world.row.filed := by
        intro kept
        have seed := (reach_held (line_reach line'')).filed_made _ kept
        have committed := inv.filed_applied _ kept
        rw [seed, held] at committed
        exact done (.inr (.inl committed))
      have asked : s.world.answer k.ask = .failed := by
        have shape : n < n + 1 ∧ n + 1 ≤ n + window := by
          unfold window; omega
        unfold World.answer Call.ask
        simp [k, shape, above, fresh]
      have unspent : ¬s.Spent k.counter := by
        intro spent
        have record := spent_record (line_lined line'') (k := k) rfl spent
        rw [filedset] at record
        exact done (.inr (.inr record))
      have stubbed : s.stub k =
          ⟨s.world.hear k .refused, k.record :: s.stubbed⟩ := by
        have free : s.world.Free k.ask := .inr asked
        unfold Piece.stub
        simp [free, unspent]
      have quiet : s.world.hear k .refused = s.world := by
        have : s.world.told k.record ≠ none := by rw [tellings]; exact mine
        unfold World.hear
        simp [this]
      have next : Line made (s.stub k) :=
        .stub line'' rfl fence sent ⟨below⟩
      refine ⟨s.stub k, next, covered _ (through_stub k below) (.inr (.inr ?_)), ?_, ?_⟩
      · rw [stubbed]; exact List.mem_cons_self
      · rw [stubbed, quiet]; exact held.trans applied
      · rw [stubbed, quiet]; exact tellings.trans same

/-- The answer a call of the piece gets, for a carrier to judge. -/
def Piece.answer (p : Piece) (k : Call) : Answer :=
  if p.world.Free k ∧ p.Spent k.counter then .failed else p.world.answer k

/-- A record whose call is answered `filed` or `applied` is committed. -/
theorem take_applies {made : Nat → Nat} {p : Piece} {k : Call} (line : Line made p)
    (a : p.answer k = .filed ∨ p.answer k = .applied) : k.record ∈ (p.take k).world.applied := by
  have inv := any_inv (reach_any (line_reach line))
  unfold Piece.answer at a
  split at a
  · rcases a with a | a <;> cases a
  · next clear =>
    rcases a with a | a
    · have free : p.world.Free k := .inl a
      have unspent : ¬p.Spent k.counter := fun spent => clear ⟨free, spent⟩
      have commits : k.commits = true := by
        unfold World.answer at a
        repeat' split at a
        all_goals simp_all
      unfold Piece.take
      simp only [free, unspent, commits, if_true, if_false]
      rw [line_serve line unspent]
      unfold World.take
      rw [a]
      rw [hear_applied, commit_applied]
      exact List.mem_cons_self
    · have taken : ¬p.world.Free k := by
        unfold World.Free
        rw [a]
        rintro (h | h) <;> cases h
      have ⟨kept, seed⟩ := answer_applied a
      have held := inv.filed_applied _ kept
      rw [seed] at held
      exact (take_grows p k).2.1 _ held

/-- A carrier's custody of the store's records: it calls `next`, and holds through `upto - 1`. -/
structure Custody where
  next : Nat
  upto : Nat

/-- The custody after its call is answered: past a record answered `applied`, or holding none. -/
def Custody.after (c : Custody) (a : Answer) : Custody :=
  if a = .filed ∨ a = .applied then { c with next := c.next + 1 } else { c with upto := c.next }

/-- Every record below the one a carrier calls next is committed, refused or under the row's
watermark, and its store handed over each record it holds. -/
structure Custody.Kept (made : Nat → Nat) (c : Custody) (p : Piece) : Prop where
  below : p.Through made (c.next - 1)
  sent : ∀ x, c.next ≤ x → x < c.upto → (⟨x, made x⟩ : Record) ∈ p.world.sent

theorem kept_grows {made : Nat → Nat} {c : Custody} {p q : Piece} (grows : p.Grows q)
    (kept : c.Kept made p) : c.Kept made q :=
  ⟨through_grows grows kept.below, fun x low high => grows.2.2.2 ▸ kept.sent x low high⟩

/-- One store that sends one call at a time, and the carriers it hands its queue to. -/
inductive Lines (made : Nat → Nat) : Piece → List Custody → Prop where
  | init : Lines made Piece.init []
  | take {p : Piece} {k : Call} {cs : List Custody} : Lines made p cs → k.Own made p.world →
      k.Waited made p → Lines made (p.take k) cs
  | stub {p : Piece} {k : Call} {cs : List Custody} : Lines made p cs → k.seed = made k.counter →
      k.heard ≤ p.world.fenced →
      k.record ∈ p.world.sent ∨ p.world.told k.record = some .ended → k.Waited made p →
      Lines made (p.stub k) cs
  | forget {p : Piece} {r : Record} {cs : List Custody} : Lines made p cs →
      p.world.fenced < r.counter →
      p.world.told r ≠ some .refused ∧ p.world.told r ≠ some .ended →
      Lines made { p with world := p.world.forget r } cs
  | fence {p : Piece} {n : Nat} {cs : List Custody} : Lines made p cs →
      (∀ c, 0 < c → c ≤ n → p.world.told ⟨c, made c⟩ ≠ none) →
      Lines made { p with world := p.world.fence n } cs
  | send {p : Piece} {r : Record} {cs : List Custody} : Lines made p cs →
      p.world.told r ≠ some .ended → Lines made { p with world := p.world.send r } cs
  | ended {p : Piece} {r : Record} {cs : List Custody} : Lines made p cs → r ∉ p.world.sent →
      Lines made { p with world := p.world.ended r } cs
  /-- The store hands a carrier its queue from `c.next`. -/
  | hand {p : Piece} {cs : List Custody} {c : Custody} : Lines made p cs →
      p.Through made (c.next - 1) →
      (∀ x, c.next ≤ x → x < c.upto → (⟨x, made x⟩ : Record) ∈ p.world.sent) →
      Lines made p (c :: cs)
  /-- A carrier calls the lowest record it holds; its author does not hear the answer. -/
  | carry {p : Piece} {before behind : List Custody} {c : Custody} (commits : Bool) :
      Lines made p (before ++ c :: behind) → c.next < c.upto →
      Lines made (p.take (p.world.carry ⟨c.next, made c.next⟩ commits false))
        (before ++ c.after (p.answer (p.world.carry ⟨c.next, made c.next⟩ commits false)) :: behind)
  /-- A carrier's call whose answer is lost: it holds what it held, and calls again. -/
  | lost {p : Piece} {cs : List Custody} {c : Custody} (commits : Bool) : Lines made p cs →
      c ∈ cs → c.next < c.upto →
      Lines made (p.take (p.world.carry ⟨c.next, made c.next⟩ commits false)) cs

theorem lines_kept {made : Nat → Nat} {p : Piece} {cs : List Custody}
    (lines : Lines made p cs) : Line made p ∧ ∀ c ∈ cs, c.Kept made p := by
  induction lines with
  | init => exact ⟨.init, fun c held => (by cases held)⟩
  | @take p k cs _ own waited ih =>
    exact ⟨.take ih.1 own waited, fun c held => kept_grows (take_grows p k) (ih.2 c held)⟩
  | @stub p k cs _ seed fenced sent waited ih =>
    exact ⟨.stub ih.1 seed fenced sent waited,
      fun c held => kept_grows (stub_grows p k) (ih.2 c held)⟩
  | forget _ past kind ih =>
    exact ⟨.forget ih.1 past kind, fun c held => ⟨(ih.2 c held).below, (ih.2 c held).sent⟩⟩
  | fence _ told ih =>
    exact ⟨.fence ih.1 told, fun c held => ⟨(ih.2 c held).below, (ih.2 c held).sent⟩⟩
  | send _ live ih =>
    exact ⟨.send ih.1 live, fun c held => ⟨(ih.2 c held).below,
      fun x low high => List.mem_cons_of_mem _ ((ih.2 c held).sent x low high)⟩⟩
  | ended _ unsent ih =>
    exact ⟨.ended ih.1 unsent, fun c held => ⟨(ih.2 c held).below, (ih.2 c held).sent⟩⟩
  | hand _ below sent ih =>
    refine ⟨ih.1, fun c held => ?_⟩
    rcases List.mem_cons.mp held with same | old
    · exact same ▸ ⟨below, sent⟩
    · exact ih.2 c old
  | @carry p before behind c commits _ more ih =>
    have kept := ih.2 c (List.mem_append.mpr (.inr List.mem_cons_self))
    have sent := kept.sent c.next (Nat.le_refl _) more
    have own := carry_own (line_reach ih.1) sent rfl commits false
    have waited : (p.world.carry ⟨c.next, made c.next⟩ commits false).Waited made p :=
      ⟨kept.below⟩
    have grows := take_grows p (p.world.carry ⟨c.next, made c.next⟩ commits false)
    refine ⟨.take ih.1 own waited, fun d held => ?_⟩
    rcases List.mem_append.mp held with early | rest
    · exact kept_grows grows (ih.2 d (List.mem_append.mpr (.inl early)))
    rcases List.mem_cons.mp rest with same | later
    · rw [same]
      unfold Custody.after
      split
      · next applies =>
        refine ⟨fun x pos low => ?_, fun x low high => ?_⟩
        · have low : x ≤ c.next + 1 - 1 := low
          by_cases at_ : x = c.next
          · subst at_
            exact .inr (.inl (take_applies ih.1 applies))
          · exact through_grows grows kept.below x pos (by omega)
        · have low : c.next + 1 ≤ x := low
          exact (kept_grows grows kept).sent x (by omega) high
      · refine ⟨(kept_grows grows kept).below, fun x low high => ?_⟩
        have low : c.next ≤ x := low
        have high : x < c.next := high
        omega
    · exact kept_grows grows
        (ih.2 d (List.mem_append.mpr (.inr (List.mem_cons_of_mem _ later))))
  | @lost p cs c commits _ holds more ih =>
    have kept := ih.2 c holds
    have sent := kept.sent c.next (Nat.le_refl _) more
    have own := carry_own (line_reach ih.1) sent rfl commits false
    have waited : (p.world.carry ⟨c.next, made c.next⟩ commits false).Waited made p :=
      ⟨kept.below⟩
    exact ⟨.take ih.1 own waited, fun d held => kept_grows (take_grows _ _) (ih.2 d held)⟩

/-- Every call of a carrier is a call of a store that sends one call at a time. -/
theorem lines_line {made : Nat → Nat} {p : Piece} {cs : List Custody}
    (lines : Lines made p cs) : Line made p := (lines_kept lines).1

/-- A store and its carriers commit its records in counter order. -/
theorem lines_order {made : Nat → Nat} {p : Piece} {cs : List Custody}
    (lines : Lines made p cs) : (p.world.applied.map (·.counter)).Pairwise (· > ·) :=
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

/-- A store that ended its first record unsent may not call its second until it has sent the
first's stub: the row holds nothing below it. -/
theorem unstubbed :
    ¬next.Waited (fun _ => 0)
        ⟨((World.init.ended own.record).fence 1).send next.record, []⟩ ∧
      next.Waited (fun _ => 0)
        (Piece.stub ⟨((World.init.ended own.record).fence 1).send next.record, []⟩ own) := by
  refine ⟨fun waited => ?_, ⟨fun c pos (low : c ≤ 1) => .inr (.inr ?_)⟩⟩
  · rcases waited.below 1 (by decide) (by decide) with under | held | refused
    · exact absurd under (by decide)
    · cases held
    · cases refused
  · have first : c = 1 := by omega
    subst first
    decide

/-- A stub files the refusal though its answer is lost, and the record's later call is answered
refused from it. -/
theorem lost_resent :
    ((Piece.init.stub { own with reaches := false }).take own).world.told own.record =
        some .refused ∧
      ((Piece.init.stub { own with reaches := false }).take own).world.applied = [] := by
  decide

/-- A record whose call failed and whose stub is not yet filed is not held by the row: a store that
named it at a connect would read a healthy row as one moved back. The counter before it is held. -/
theorem unfiled_unheld :
    ¬(Piece.init.take own).Holds 1 ∧ (Piece.init.take own).Holds 0 := by
  decide

/-- A carrier that drops a failed record and still calls the one after it: its author's own call of
the dropped record is answered `passed`, and the record never ran. -/
theorem skipped :
    (((World.init.serve dropped).serve onward).serve first).told first.record = some .passed ∧
      first.record ∉ (((World.init.serve dropped).serve onward).serve first).applied := by
  decide

end Embedded.Straight
