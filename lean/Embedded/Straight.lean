/-!
# Straight: one record a call, judged before its handler

A design not yet in the spec, modelled before its code: what would replace
`docs/spec/sync/push.yaml, Refused, Behind, Resent` and
`docs/spec/mutations/admission.yaml, Counter, Claim, Clone`. A call carries one record: its counter,
its seed, and the counter through which its sender had every record settled under a fence
(`heard`), below its own by at most `window`. One crossing judges it before its handler, and four
answers write nothing: `unbound`, under a session its writer's row is not bound to; `beyond`, a
watermark not below its counter by at most `window`; `passed`, at a counter the row's watermark has
passed or one filed for another record; `applied`, at a counter filed for this record. Any other
call runs the record's handler once, in the call's own transaction. A handler that commits files
its counter and seed in that transaction and raises the row's watermark to the call's; one that
fails fails the call as plain Convex fails it, and nothing of it stays. A store whose fence carries
its watermark past a record it holds refused sends that watermark alone: a call judged for its
session as any other is, `unbound` writing nothing, that runs no handler, raises the row's
watermark to it and drops the filed counters it passes.

The writer's row is its watermark and the counters filed above it, each with its record's seed. So
a counter above the watermark and not filed has not committed, whether its record was refused or
has not arrived, and one at or below it is no longer told apart: `passed` says only that its sender
once held it settled. A record's seed is drawn for it alone, from entropy no copy of its store
repeats: counter and seed are the record.

The deployment takes any call of any record, in any order and any number of times, as it was sent:
a resend beside a call still running on a closed socket, a call on a second socket, and a carrier's
call, which bears the watermark its author stamped as it handed the record over, are all some such
call. A carrier sends an author's records one call at a time, in counter order
(`docs/spec/sync/peers.yaml, Carried`), and once a record's call fails it drops that record and
sends none after it: they wait for their author. An answer reaches its sender or is lost, and a
sender settles a record at the first answer it hears. A store ends a record itself only where it never sent it (a call refused as its store signs
out, or dropped as the store is emptied), and fences that it sent a record before the record's
first call, so no call of an ended record exists. It fences every refusal, its own ending of a
record among them, before the caller hears it, so a power cut loses only a settlement that is no
refusal and that no fence covers, and a copy of the store, a restored backup among them, forgets
any and sends other records at counters it repeats (`Any`). One store that is never copied sends
only its own records, with watermarks its fences cover (`Reach`); it sends a record, and hands one
to a carrier, only within `window` of its watermark, and one further waits in its outbox. It sends
its records in counter order, which `Reach` does not hold it to: the theorems stand for any order.

- `once`: at most one record commits at a counter, whoever sends.
- `applied_true`, `told_true`: a record answered `applied` was committed.
- `refused_clean`, `refused_late`: a record is not committed as its call fails, and one told refused
  and committed all the same was committed afterwards, by a call its sender no longer awaited.
- `filed_bound`: the row holds at most `window` filed counters, whatever is sent.
- `passed_settled`: one store never hears `passed` of a record it has not settled under a fence, so
  what it learns of a record is `applied`, which is true, or its call's own failure.
- `ended_unapplied`: a record its store holds ended is not committed, and no step of `Reach` lets
  the store forget that it ended one or send it.

The design admits two histories the rules it replaces do not, and no theorem here orders a
writer's commits.

- A record commits after a later one of its writer, which `Counter` and `Behind` forbid: its call
  failed, the later record's committed, both answers were lost, and its resend runs again and
  commits. Plain Convex does the same with two mutations resent on a new socket, for it records
  only one that succeeds. The carrier's rule above keeps a carrier from adding to it: without it a
  carrier's failed call of a record, then its call of the next, would leave the author's own call
  of the first to commit after the second.
- `race`, `race_ends`, `marked`: a call fails, its store hears so, and an older call of the same
  record, on a closed socket or a carrier's, then commits, over whatever later records of its
  writer wrote. It ends as the watermark alone lands, or at the first commit of a record stamped
  after a fence covered the refusal: a call that commits names a counter above the row's watermark
  (`run_above`), which neither lowers (`heard_grows`, `mark_heard`), so from then the older call is
  answered `passed`. A record already sent bears the earlier watermark and ends nothing, and the
  watermark alone goes only once every record below the refused one is settled. Plain Convex
  admits the closed socket's half, for as long; a carrier's copy commits only until the watermark
  lands.

- `cut`, `unfenced`: what the two fences keep out of `Reach`: a refusal lost before its fence runs
  its record again, and a watermark sent over a settlement no fence covered answers that record
  `passed`, never `applied`.
- `clone`: a copy's record at a counter filed for another is answered `passed`.
- `stalls`, `resumes`: a record `window` past an unsettled one is answered `beyond`, and goes once
  the store has ended the one it never sent and fenced that.

Assumed: the row outlives every call of its writer, so a writer retired or reset keeps it. Not
modelled: the order one socket takes its calls in, what a record's handler reads or merges, the
value a resend answers, the id an inserted row keeps, and the writer a copy takes once it is told
`passed` (`Clone`).
-/

namespace Embedded.Straight

/-- Convex's `OPERATION_QUEUE_BUFFER_SIZE`: the mutations one session queues, and how far past its
watermark a sender's call may be. -/
def window : Nat := 1000

/-- The counters strictly between `a` and `b`. -/
def between (a b : Nat) : List Nat := (List.range (b - (a + 1))).map (· + (a + 1))

theorem mem_between {a b x : Nat} : x ∈ between a b ↔ a < x ∧ x < b := by
  simp only [between, List.mem_map, List.mem_range]
  constructor
  · rintro ⟨i, hi, rfl⟩
    omega
  · rintro ⟨h1, h2⟩
    exact ⟨x - (a + 1), by omega, by omega⟩

theorem length_between (a b : Nat) : (between a b).length = b - (a + 1) := by
  simp [between]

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

theorem answer_passed {w : World} {k : Call} (a : w.answer k = .passed) :
    k.heard < k.counter ∧
      (k.counter ≤ w.row.heard ∨ (k.counter ∈ w.row.filed ∧ w.row.seed k.counter ≠ k.seed)) := by
  unfold World.answer at a
  split at a
  · cases a
  · split at a
    · next shape =>
      split at a
      · exact ⟨shape.1, .inl (by assumption)⟩
      · split at a
        · split at a
          · cases a
          · exact ⟨shape.1, .inr ⟨by assumption, by assumption⟩⟩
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

/-- A record its sender holds as applied was committed. -/
theorem told_true {w : World} (any : Any w) {r : Record} (told : w.told r = some .applied) :
    r ∈ w.applied := (any_inv any).applied_true r told

/-- A record told refused and committed all the same was committed after its sender was told. -/
theorem refused_late {w : World} (any : Any w) {r : Record} (told : w.told r = some .refused)
    (held : r ∈ w.applied) : r ∈ w.late := (any_inv any).refused_late r told held

/-- As a call fails, its record is not committed. -/
theorem refused_clean {w : World} (any : Any w) {k : Call} (a : w.answer k = .failed) :
    k.record ∉ (w.take k).applied := by
  have inv := any_inv any
  have ⟨_, above, fresh⟩ := answer_run (.inr a)
  have same : (w.take k).applied = w.applied := by
    unfold World.take
    rw [a]
    exact hear_applied _ _ _
  rw [same]
  intro held
  rcases inv.applied_kept _ held with low | ⟨kept, _⟩
  · have low : k.counter ≤ w.row.heard := low
    omega
  · exact fresh kept

/-- A call that commits names a counter above the row's watermark. -/
theorem run_above {w : World} {k : Call} (a : w.answer k = .filed) : w.row.heard < k.counter :=
  (answer_run (.inl a)).2.1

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

/-- The watermark alone raises the row's to its own, and never lowers it. -/
theorem mark_heard (w : World) (h : Nat) :
    h ≤ (w.mark h).row.heard ∧ w.row.heard ≤ (w.mark h).row.heard :=
  ⟨Nat.le_max_right _ _, Nat.le_max_left _ _⟩

/-- The row holds at most `window` filed counters, whatever is sent. -/
theorem filed_bound {w : World} (any : Any w) : w.row.filed.length ≤ window := by
  have inv := any_inv any
  have sub : w.row.filed ⊆ between w.row.heard (w.row.heard + window + 1) := by
    intro c held
    have := inv.filed_above c held
    exact mem_between.mpr ⟨this.1, by omega⟩
  have := inv.filed_nodup.length_le_of_subset sub
  rw [length_between] at this
  omega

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

/-- The one store never hears `passed` of a record it has not settled under a fence. -/
theorem passed_settled {made : Nat → Nat} {w : World} {k : Call} (reach : Reach made w)
    (own : k.Own made w) (a : w.answer k = .passed) :
    w.told k.record ≠ none ∧ k.counter ≤ w.fenced := by
  have held := reach_held reach
  have record : k.record = ⟨k.counter, made k.counter⟩ := by
    show (⟨k.counter, k.seed⟩ : Record) = _
    rw [own.seed]
  have ⟨before, at_⟩ := answer_passed a
  rcases at_ with low | ⟨kept, other⟩
  · have under := Nat.le_trans low held.heard_fenced
    rw [record]
    exact ⟨held.fenced_told _ (by omega) under, under⟩
  · exact absurd ((held.filed_made _ kept).trans own.seed.symm) other

/-- A record its store holds ended is not committed. -/
theorem ended_unapplied {made : Nat → Nat} {w : World} {r : Record} (reach : Reach made w)
    (told : w.told r = some .ended) : r ∉ w.applied :=
  fun kept => (reach_held reach).ended_unsent r told ((reach_held reach).applied_sent r kept)

/-- The record's own call: it fails, and its store hears so. -/
def own : Call :=
  { counter := 1, seed := 0, heard := 0, bound := true, commits := false, reaches := true }

/-- An older call of the same record, on a closed socket or a carrier's: it commits, unheard. -/
def stray : Call := { own with commits := true, reaches := false }

/-- The store's next record, sent once a fence covered the first's refusal. -/
def next : Call :=
  { counter := 2, seed := 0, heard := 1, bound := true, commits := true, reaches := true }

/-- The store's next record, sent before any fence covered the first's refusal. -/
def beside : Call := { next with heard := 0 }

/-- A copy's other record at the first's counter. -/
def copy : Call := { stray with seed := 7 }

/-- The race the design admits: a record its store was told refused is committed by an older call
of it. -/
theorem race :
    (((World.init.send own.record).take own).take stray).told own.record = some .refused ∧
      own.record ∈ (((World.init.send own.record).take own).take stray).applied := by
  decide

theorem race_reach : Reach (fun _ => 0) (((World.init.send own.record).take own).take stray) :=
  .take (.take (.send .init (by decide)) ⟨by decide, rfl, Nat.le_refl _⟩)
    ⟨by decide, rfl, Nat.zero_le _⟩

/-- Once a fence covers the refusal and a record stamped after it has committed, the older call is
answered `passed` and commits nothing. -/
theorem race_ends :
    (((World.init.take own).fence 1).take next).answer stray = .passed ∧
      own.record ∉ ((((World.init.take own).fence 1).take next).take stray).applied := by
  decide

/-- Once a fence covers the refusal and the watermark alone has landed, the older call is answered
`passed` and commits nothing, whatever else its writer sent. -/
theorem marked :
    ((((World.init.send own.record).take own).fence 1).mark 1).answer stray = .passed ∧
      own.record ∉
        (((((World.init.send own.record).take own).fence 1).mark 1).take stray).applied := by
  decide

/-- A refusal lost before its fence: the next record went without it, so the record runs again. -/
theorem cut : (((World.init.take own).take beside).forget own.record).answer own = .failed := by
  decide

/-- A watermark sent over a settlement no fence covered, and that settlement lost: the record is
answered `passed`, never `applied`. -/
theorem unfenced : (((World.init.take own).take next).forget own.record).answer own = .passed := by
  decide

/-- A copy's record at a counter filed for another is answered `passed`. -/
theorem clone : (World.init.take stray).answer copy = .passed := by
  decide

/-- The store's record `window` past its first. -/
def far : Call :=
  { counter := 1001, seed := 0, heard := 0, bound := true, commits := true, reaches := true }

/-- A record `window` past an unsettled one does not go. -/
theorem stalls : World.init.answer far = .beyond := by
  decide

/-- It goes once the store has ended the first, which it never sent, and fenced that. -/
theorem resumes :
    Reach (fun _ => 0) (((World.init.ended own.record).fence 1).send far.record) ∧
      (((World.init.ended own.record).fence 1).send far.record).answer { far with heard := 1 } =
        .filed := by
  refine ⟨.send (.fence (.ended .init (by decide)) ?_) (by decide), by decide⟩
  intro c pos low
  have : c = 1 := by omega
  subst this
  decide

end Embedded.Straight
