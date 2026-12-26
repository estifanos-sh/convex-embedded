/-!
# When a settled held record goes

The model of `docs/spec/fields/merge.yaml, Verdicts` and `docs/spec/sync/pages.yaml, Applied` for
a written collaborative field whose push answer carries no correction and no verdict. The record is
the write's ops over the stored row, which is the row as the deployment last answered it, never as
the local run wrote it.

- Its answer stores its commit in it. It goes at the first sync transition at or past that commit,
  at once where the device's transition is already there, in the commit that lands that
  transition's pages, and its ops are never folded into the stored row.
- A record on a row this device inserted that no page has carried stays. Its settled records are
  one a row and field, at the newest of their commits.

A field's state is the ops folded into it, and a view the union of the stored row's and the
records'; folding an op twice changes nothing, which the engine's keyed ops are assumed to do. A
commit whose run left the field unwritten retracts its op. Everything is on the device's store, so
a restart or an offline reopen is no event: it is a run with no transition.

After any events (`invariant`):

- the stored row holds only what the deployment held (`stored_answered`);
- on a watched row, a write the run kept stays shown, where each transition brings every watched
  row changed at or before its version (`kept_shown`);
- on a row a page carried, no record outlives the transition that reached its commit, so what the
  deployment retracted stops showing (`settled_goes`);
- every write on an inserted row no page has carried stays shown (`uncarried_shown`);
- at a transition current with the deployment the records left are the unanswered writes and one a
  row and field of the uncarried rows (`bounded`);
- the answer is the same whether the run kept or retracted the write (`answer_says_nothing`).

What it gives up:

- an unwatched row shows its older value once the transition passes, offline too
  (`unwatched_shows_older`);
- a retracted or corrected write on an inserted row no page has carried shows until a page carries
  the row (`inserted_shows_retracted`).

Both parts are needed: keeping only an inserted row's first record leaves the row with the older
text (`insert_only_shows_older`), and keeping the locally written row shows a retracted write for
good (`local_row_keeps_retracted`).

There is no bit saying the run wrote what was sent: it would tell a caller whether a row it cannot
read holds its guess (`a_bit_would_leak`).

A transition's `rows` are what every subscribed page brought by it, so a record goes as its
write's rows are released (`docs/spec/sync/pages.yaml, Applied`).

Not modelled: a refusal (`Pending.lean`), a resend's `reminted` rows, an inserted row the run did
not make, or one deleted before any page carried it.
-/

namespace Embedded.Retire

/-- A row and one of its fields. -/
abbrev Key := Nat × Nat

structure Record where
  key : Key
  ops : List Nat
  /-- The commit its answer named. -/
  commit : Option Nat
  deriving DecidableEq, Repr

inductive Rule where
  | design
  | insertOnly
  | local
  deriving DecidableEq, Repr

structure World where
  /-- The deployment's version, the ops its fields hold with their commits, the writes it ran with
  theirs, and those it retracted. -/
  now : Nat := 0
  log : List (Key × Nat × Nat) := []
  ran : List (Nat × Nat) := []
  retracted : List Nat := []
  /-- The device: the rows as last answered, its transition's version, the rows it inserted that no
  page has carried, its records and each write's field, a write named by its place. -/
  stored : List (Key × Nat) := []
  version : Nat := 0
  uncarried : List Nat := []
  records : List Record := []
  wrote : List Key := []
  deriving DecidableEq, Repr

inductive Event where
  | insert (row : Nat)
  | write (key : Key)
  /-- The deployment runs write `op`; `keeps` says whether the run wrote the field. -/
  | commit (op : Nat) (keeps : Bool)
  /-- Another change of the deployment. -/
  | other
  /-- The answer of `op`'s run, or a resend's of it, lands. -/
  | answer (op : Nat)
  /-- A transition to `version` lands, its pages bringing `rows`. -/
  | transition (version : Nat) (rows : List Nat)
  deriving DecidableEq, Repr

def waits (op : Nat) (r : Record) : Bool := r.commit.isNone && r.ops.contains op

/-- Whether `r` is on a row no page has carried, and so stays. -/
def stays (rule : Rule) (wrote : List Key) (uncarried : List Nat) (r : Record) : Bool :=
  uncarried.contains r.key.1 &&
    (rule != .insertOnly || r.ops.any fun op => wrote.findIdx? (·.1 == r.key.1) == some op)

/-- A record that a transition to `version` ends. -/
def ended (version : Nat) (stays : Record → Bool) (r : Record) : Bool :=
  match r.commit with
  | some c => decide (c ≤ version) && !stays r
  | none => false

def twin (key : Key) (r : Record) : Bool := r.commit.isSome && r.key == key

def coalesced (key : Key) (op commit : Nat) (records : List Record) : Record :=
  let twins := records.filter (twin key)
  ⟨key, twins.flatMap (·.ops) ++ [op],
    some (twins.foldl (fun c r => max c (r.commit.getD 0)) commit)⟩

/-- The answer of `op`, committed at `c`, on the record of `key`. -/
def settle (rule : Rule) (w : World) (key : Key) (op c : Nat) : World :=
  let rest := w.records.filter (!waits op ·)
  let first := w.wrote.findIdx? (·.1 == key.1) == some op
  let kept := w.uncarried.contains key.1 && (rule != .insertOnly || first)
  let w := if rule = .local then { w with stored := w.stored ++ [(key, op)] } else w
  if kept then
    { w with records := rest.filter (!twin key ·) ++ [coalesced key op c rest] }
  else if c ≤ w.version then { w with records := rest }
  else { w with records := rest ++ [⟨key, [op], some c⟩] }

def step (rule : Rule) (w : World) : Event → World
  | .insert row =>
    if (∀ k ∈ w.wrote, k.1 ≠ row) ∧ (∀ r ∈ w.records, r.key.1 ≠ row) then
      { w with uncarried := w.uncarried ++ [row] }
    else w
  | .write key =>
    { w with wrote := w.wrote ++ [key], records := w.records ++ [⟨key, [w.wrote.length], none⟩] }
  | .commit op keeps =>
    match w.wrote[op]? with
    | none => w
    | some key =>
      if op ∈ w.ran.map Prod.fst then w else
        { w with now := w.now + 1, ran := w.ran ++ [(op, w.now + 1)],
                 log := if keeps then w.log ++ [(key, op, w.now + 1)] else w.log,
                 retracted := if keeps then w.retracted else w.retracted ++ [op] }
  | .other => { w with now := w.now + 1 }
  | .answer op =>
    match w.records.find? (waits op), w.ran.lookup op with
    | some r, some c => settle rule w r.key op c
    | _, _ => w
  | .transition version rows =>
    if w.version ≤ version ∧ version ≤ w.now then
      let uncarried := w.uncarried.filter (!rows.contains ·)
      { w with
        stored := w.stored.filter (!rows.contains ·.1.1) ++
          (w.log.filter fun e => rows.contains e.1.1 && decide (e.2.2 ≤ version)).map
            fun e => (e.1, e.2.1),
        version := version, uncarried := uncarried,
        records := w.records.filter (!ended version (stays rule w.wrote uncarried) ·) }
    else w

def after (rule : Rule) (es : List Event) : World :=
  es.foldl (step rule) {}

def World.shows (w : World) (key : Key) : List Nat :=
  (w.stored.filter (·.1 == key)).map (·.2) ++
    (w.records.filter (·.key == key)).flatMap (·.ops)

/-- The settled records of uncarried rows. -/
def held (uncarried : List Nat) (records : List Record) : List Record :=
  records.filter fun r => r.commit.isSome && uncarried.contains r.key.1

structure Inv (w : World) : Prop where
  /-- An unanswered record is one write's. -/
  pending : ∀ r ∈ w.records, r.commit = none → ∃ op, r.ops = [op] ∧ w.wrote[op]? = some r.key
  stored : ∀ e ∈ w.stored, ∃ c ≤ w.version, (e.1, e.2, c) ∈ w.log
  settled : ∀ r ∈ w.records, ∀ c, r.commit = some c → r.key.1 ∈ w.uncarried ∨ w.version < c
  single : ((held w.uncarried w.records).map (·.key)).Nodup
  shown : ∀ op key, w.wrote[op]? = some key → key.1 ∈ w.uncarried →
    ∃ r ∈ w.records, r.key = key ∧ op ∈ r.ops

theorem inv_start : Inv {} := by
  constructor <;> simp [held]

theorem le_newest (l : List Record) (c : Nat) :
    c ≤ l.foldl (fun c r => max c (r.commit.getD 0)) c := by
  induction l generalizing c with
  | nil => exact Nat.le_refl _
  | cons r l ih => exact Nat.le_trans (Nat.le_max_left ..) (ih _)

theorem waits_one {w : World} (I : Inv w) {op : Nat} {r : Record} (m : r ∈ w.records)
    (h : waits op r = true) : r.commit = none ∧ r.ops = [op] ∧ w.wrote[op]? = some r.key := by
  simp only [waits, Bool.and_eq_true, Option.isNone_iff_eq_none, List.contains_iff_mem] at h
  obtain ⟨o, ho, hw⟩ := I.pending r m h.1
  rw [ho] at h
  obtain rfl : op = o := by simpa using h.2
  exact ⟨h.1, ho, hw⟩

theorem held_sublist {u v : List Nat} {l m : List Record} (sub : l.Sublist m)
    (le : ∀ x ∈ u, x ∈ v) : (held u l).Sublist (held v m) := by
  have e : held u m = (held v m).filter fun r => u.contains r.key.1 := by
    unfold held
    rw [List.filter_filter]
    apply List.filter_congr
    intro x _
    cases h : u.contains x.key.1 with
    | false => simp
    | true =>
      have := List.contains_iff_mem.2 (le _ (List.contains_iff_mem.1 h))
      simp only [this, Bool.true_and]
  refine (sub.filter _).trans ?_
  show (held u m).Sublist (held v m)
  rw [e]
  exact List.filter_sublist

theorem inv_settle {w : World} (I : Inv w) (op c : Nat) (r : Record)
    (found : w.records.find? (waits op) = some r) : Inv (settle .design w r.key op c) := by
  have rm := List.mem_of_find?_eq_some found
  obtain ⟨_, _, rw'⟩ := waits_one I rm (List.find?_some found)
  have sub : (w.records.filter (!waits op ·)).Sublist w.records := List.filter_sublist
  have shown : ∀ op' key', w.wrote[op']? = some key' → key'.1 ∈ w.uncarried →
      (∃ x ∈ w.records.filter (!waits op ·), x.key = key' ∧ op' ∈ x.ops) ∨
        (op' = op ∧ key' = r.key) := by
    intro op' key' at' un
    obtain ⟨x, xm, xk, xo⟩ := I.shown op' key' at' un
    cases q : waits op x with
    | false => exact .inl ⟨x, List.mem_filter.2 ⟨xm, by simp [q]⟩, xk, xo⟩
    | true =>
      obtain ⟨_, one, _⟩ := waits_one I xm q
      rw [one] at xo
      obtain rfl : op' = op := by simpa using xo
      rw [at'] at rw'
      exact .inr ⟨rfl, by simpa using rw'⟩
  simp only [settle, reduceCtorEq, ↓reduceIte]
  split
  · rename_i kept
    have kept' : r.key.1 ∈ w.uncarried := by simpa using kept
    refine { I with pending := ?_, settled := ?_, single := ?_, shown := ?_ }
    · intro x m h
      rcases List.mem_append.1 m with m | m
      · exact I.pending x (sub.subset (List.mem_filter.1 m).1) h
      · obtain rfl := List.mem_singleton.1 m; simp [coalesced] at h
    · intro x m c' h
      rcases List.mem_append.1 m with m | m
      · exact I.settled x (sub.subset (List.mem_filter.1 m).1) c' h
      · obtain rfl := List.mem_singleton.1 m; exact .inl kept'
    · have e : held w.uncarried
          ((w.records.filter (!waits op ·)).filter (!twin r.key ·) ++
            [coalesced r.key op c (w.records.filter (!waits op ·))]) =
          held w.uncarried ((w.records.filter (!waits op ·)).filter (!twin r.key ·)) ++
            [coalesced r.key op c (w.records.filter (!waits op ·))] := by
        unfold held
        rw [List.filter_append]
        congr 1
        simp [coalesced, kept']
      show (List.map (·.key) (held w.uncarried (_ ++ _))).Nodup
      rw [e, List.map_append]
      refine List.nodup_append.2 ⟨?_, by simp, ?_⟩
      · exact I.single.sublist
          ((held_sublist (List.filter_sublist.trans sub) (fun _ m => m)).map _)
      · intro a ha b hb
        obtain rfl : b = r.key := by simpa [coalesced] using hb
        obtain ⟨x, xm, rfl⟩ := List.mem_map.1 ha
        obtain ⟨xm, s⟩ := List.mem_filter.1 xm
        have t := (List.mem_filter.1 xm).2
        intro k
        simp only [Bool.and_eq_true] at s
        simp [twin, s.1, k] at t
    · intro op' key' at' un
      rcases shown op' key' at' un with ⟨x, xm, xk, xo⟩ | ⟨rfl, rfl⟩
      · cases t : twin r.key x with
        | false =>
          exact ⟨x, List.mem_append_left _ (List.mem_filter.2 ⟨xm, by simp [t]⟩), xk, xo⟩
        | true =>
          have k : x.key = r.key := by
            simp only [twin, Bool.and_eq_true, beq_iff_eq] at t; exact t.2
          refine ⟨_, List.mem_append_right _ (List.mem_singleton_self _), k.symm.trans xk, ?_⟩
          exact List.mem_append_left _ (List.mem_flatMap.2 ⟨x, List.mem_filter.2 ⟨xm, t⟩, xo⟩)
      · exact ⟨_, List.mem_append_right _ (List.mem_singleton_self _), rfl,
          List.mem_append_right _ (List.mem_singleton_self _)⟩
  · rename_i kept
    have gone : r.key.1 ∉ w.uncarried := by simpa using kept
    split
    · refine { I with pending := ?_, settled := ?_, single := ?_, shown := ?_ }
      · exact fun x m => I.pending x (sub.subset m)
      · exact fun x m => I.settled x (sub.subset m)
      · exact I.single.sublist ((held_sublist sub (fun _ m => m)).map _)
      · intro op' key' at' un
        rcases shown op' key' at' un with h | ⟨_, rfl⟩
        · exact h
        · exact absurd un gone
    · rename_i late
      refine { I with pending := ?_, settled := ?_, single := ?_, shown := ?_ }
      · intro x m h
        rcases List.mem_append.1 m with m | m
        · exact I.pending x (sub.subset m) h
        · obtain rfl := List.mem_singleton.1 m; simp at h
      · intro x m c' h
        rcases List.mem_append.1 m with m | m
        · exact I.settled x (sub.subset m) c' h
        · obtain rfl := List.mem_singleton.1 m
          obtain rfl : c = c' := by simpa using h
          exact .inr (Nat.lt_of_not_le late)
      · have e : held w.uncarried (w.records.filter (!waits op ·) ++ [⟨r.key, [op], some c⟩]) =
            held w.uncarried (w.records.filter (!waits op ·)) := by
          unfold held
          rw [List.filter_append]
          simp [gone]
        show (List.map (·.key) (held w.uncarried (_ ++ _))).Nodup
        rw [e]
        exact I.single.sublist ((held_sublist sub (fun _ m => m)).map _)
      · intro op' key' at' un
        rcases shown op' key' at' un with ⟨x, xm, xk, xo⟩ | ⟨_, rfl⟩
        · exact ⟨x, List.mem_append_left _ xm, xk, xo⟩
        · exact absurd un gone

theorem inv_step {w : World} (I : Inv w) (e : Event) : Inv (step .design w e) := by
  cases e with
  | insert row =>
    simp only [step]
    split
    case isFalse => exact I
    rename_i fresh
    refine { I with settled := ?_, single := ?_, shown := ?_ }
    · exact fun r m c h => (I.settled r m c h).imp_left (List.mem_append_left _)
    · have e : held (w.uncarried ++ [row]) w.records = held w.uncarried w.records := by
        apply List.filter_congr
        intro r m
        have := fresh.2 r m
        simp [this]
      simpa only [e] using I.single
    · intro op key at' un
      rcases List.mem_append.1 un with un | un
      · exact I.shown op key at' un
      · exact absurd (by simpa using un) (fresh.1 key (List.mem_of_getElem? at'))
  | write key =>
    have old : ∀ (o : Nat) k, w.wrote[o]? = some k → (w.wrote ++ [key])[o]? = some k := by
      intro o k h
      rw [List.getElem?_append_left (List.getElem?_eq_some_iff.1 h).1, h]
    refine { I with pending := ?_, settled := ?_, single := ?_, shown := ?_ }
    · intro r m h
      rcases List.mem_append.1 m with m | m
      · obtain ⟨o, a, b⟩ := I.pending r m h
        exact ⟨o, a, old o _ b⟩
      · obtain rfl := List.mem_singleton.1 m
        exact ⟨w.wrote.length, rfl, by simp [step]⟩
    · intro r m c h
      rcases List.mem_append.1 m with m | m
      · exact I.settled r m c h
      · obtain rfl := List.mem_singleton.1 m; simp at h
    · have e : held w.uncarried (w.records ++ [⟨key, [w.wrote.length], none⟩]) =
          held w.uncarried w.records := by
        unfold held
        rw [List.filter_append]
        simp
      show (List.map (·.key) (held w.uncarried (_ ++ _))).Nodup
      rw [e]; exact I.single
    · intro op k at' un
      simp only [step] at at' un ⊢
      rcases Nat.lt_or_ge op w.wrote.length with lt | ge
      · rw [List.getElem?_append_left lt] at at'
        obtain ⟨r, m, a, b⟩ := I.shown op k at' un
        exact ⟨r, List.mem_append_left _ m, a, b⟩
      · rw [List.getElem?_append_right ge] at at'
        have z : op - w.wrote.length = 0 := by
          have := (List.getElem?_eq_some_iff.1 at').1
          simp at this; omega
        rw [z] at at'
        obtain rfl : key = k := by simpa using at'
        obtain rfl : op = w.wrote.length := by omega
        exact ⟨_, List.mem_append_right _ (List.mem_singleton_self _), rfl, by simp⟩
  | commit op keeps =>
    simp only [step]
    split
    · exact I
    split
    · exact I
    refine { I with stored := ?_ }
    intro x m
    obtain ⟨c, a, b⟩ := I.stored x m
    exact ⟨c, a, by cases keeps <;> simp [b]⟩
  | other => exact { I with }
  | answer op =>
    simp only [step]
    split
    · rename_i r c found _
      exact inv_settle I op c r found
    · exact I
  | transition version rows =>
    simp only [step]
    split
    case isFalse => exact I
    rename_i h
    have less : ∀ x ∈ w.uncarried.filter (!rows.contains ·), x ∈ w.uncarried :=
      fun x m => (List.mem_filter.1 m).1
    refine { I with pending := ?_, stored := ?_, settled := ?_, single := ?_, shown := ?_ }
    · exact fun r m => I.pending r (List.mem_filter.1 m).1
    · intro x m
      rcases List.mem_append.1 m with m | m
      · obtain ⟨c, a, b⟩ := I.stored x (List.mem_filter.1 m).1
        exact ⟨c, Nat.le_trans a h.1, b⟩
      · obtain ⟨⟨k, o, c⟩, a, rfl⟩ := List.mem_map.1 m
        obtain ⟨a, b⟩ := List.mem_filter.1 a
        simp only [Bool.and_eq_true, decide_eq_true_eq] at b
        exact ⟨c, b.2, a⟩
    · intro r m c hc
      have keep := (List.mem_filter.1 m).2
      simp only [ended, hc, Bool.not_and, Bool.not_not, Bool.or_eq_true, Bool.not_eq_true',
        decide_eq_false_iff_not] at keep
      rcases keep with late | st
      · exact .inr (Nat.lt_of_not_le late)
      · simp only [stays, Bool.and_eq_true, List.contains_iff_mem] at st
        exact .inl st.1
    · exact I.single.sublist ((held_sublist List.filter_sublist less).map _)
    · intro op key at' un
      obtain ⟨r, m, a, b⟩ := I.shown op key at' (less _ un)
      refine ⟨r, List.mem_filter.2 ⟨m, ?_⟩, a, b⟩
      have s : stays .design w.wrote (w.uncarried.filter (!rows.contains ·)) r = true := by
        have : r.key.1 ∈ w.uncarried.filter (!rows.contains ·) := a ▸ un
        unfold stays
        rw [List.contains_iff_mem.2 this]
        rfl
      unfold ended
      cases r.commit with
      | none => rfl
      | some c => simp only [s, Bool.not_true, Bool.and_false, Bool.not_false]

theorem invariant (es : List Event) : Inv (after .design es) := by
  suffices ∀ w, Inv w → Inv (es.foldl (step .design) w) from this {} inv_start
  induction es with
  | nil => exact fun w I => I
  | cons e es ih => exact fun w I => ih _ (inv_step I e)

theorem stored_answered (es : List Event) :
    ∀ e ∈ (after .design es).stored, ∃ c ≤ (after .design es).version,
      (e.1, e.2, c) ∈ (after .design es).log :=
  (invariant es).stored

theorem settled_goes (es : List Event) :
    ∀ r ∈ (after .design es).records, ∀ c, r.commit = some c →
      r.key.1 ∉ (after .design es).uncarried → (after .design es).version < c :=
  fun r m c h carried => ((invariant es).settled r m c h).resolve_left carried

theorem uncarried_shown (es : List Event) (op : Nat) (key : Key)
    (at' : (after .design es).wrote[op]? = some key) (un : key.1 ∈ (after .design es).uncarried) :
    op ∈ (after .design es).shows key := by
  obtain ⟨r, m, k, o⟩ := (invariant es).shown op key at' un
  exact List.mem_append_right _
    (List.mem_flatMap.2 ⟨r, List.mem_filter.2 ⟨m, by simp [k]⟩, o⟩)

/-! ## A kept write stays shown on a watched row -/

/-- A transition brings every watched row holding a change at or before its version that the device
does not store: a page that answers and leaves a text unlanded brings nothing of it. -/
def Brings (watched : Nat → Bool) (w : World) : Event → Prop
  | .transition version rows =>
    ∀ e ∈ w.log, e.2.2 ≤ version → watched e.1.1 = true → e.1.1 ∈ rows ∨ (e.1, e.2.1) ∈ w.stored
  | _ => True

inductive Run (watched : Nat → Bool) : World → Prop
  | start : Run watched {}
  | step : Run watched w → (e : Event) → Brings watched w e → Run watched (step .design w e)

structure Seen (watched : Nat → Bool) (w : World) : Prop where
  ran : ∀ op c, (op, c) ∈ w.ran → ∀ key, w.wrote[op]? = some key →
    op ∈ w.retracted ∨ (key, op, c) ∈ w.log
  answered : ∀ r ∈ w.records, ∀ c, r.commit = some c → ∀ op ∈ r.ops,
    w.wrote[op]? = some r.key ∧ ∃ c' ≤ c, (op, c') ∈ w.ran
  named : ∀ op c, (op, c) ∈ w.ran → ∃ key, w.wrote[op]? = some key
  stored : ∀ e ∈ w.log, e.2.2 ≤ w.version → watched e.1.1 = true → (e.1, e.2.1) ∈ w.stored
  shown : ∀ op key, w.wrote[op]? = some key → watched key.1 = true → op ∉ w.retracted →
    op ∈ w.shows key

theorem run_inv {watched : Nat → Bool} {w : World} (r : Run watched w) : Inv w := by
  induction r with
  | start => exact inv_start
  | step _ e _ ih => exact inv_step ih e

theorem lookup_mem {l : List (Nat × Nat)} {k v : Nat} (h : l.lookup k = some v) : (k, v) ∈ l := by
  induction l with
  | nil => simp at h
  | cons e l ih =>
    obtain ⟨a, b⟩ := e
    simp only [List.lookup_cons] at h
    split at h
    · rename_i eq
      simp only [beq_iff_eq] at eq
      cases h
      exact eq ▸ List.mem_cons_self
    · exact List.mem_cons_of_mem _ (ih h)

theorem shows_of {w : World} {key : Key} {op : Nat} :
    op ∈ w.shows key ↔
      (key, op) ∈ w.stored ∨ ∃ r ∈ w.records, r.key = key ∧ op ∈ r.ops := by
  unfold World.shows
  simp only [List.mem_append, List.mem_map, List.mem_filter, List.mem_flatMap, beq_iff_eq]
  constructor
  · rintro (⟨⟨k, o⟩, ⟨m, rfl⟩, rfl⟩ | ⟨r, ⟨m, k⟩, o⟩)
    · exact .inl m
    · exact .inr ⟨r, m, k, o⟩
  · rintro (m | ⟨r, m, k, o⟩)
    · exact .inl ⟨(key, op), ⟨m, rfl⟩, rfl⟩
    · exact .inr ⟨r, ⟨m, k⟩, o⟩

theorem seen_settle {watched : Nat → Bool} {w : World} (I : Inv w) (S : Seen watched w)
    (op c : Nat) (r : Record) (found : w.records.find? (waits op) = some r)
    (at' : (op, c) ∈ w.ran) : Seen watched (settle .design w r.key op c) := by
  have rm := List.mem_of_find?_eq_some found
  obtain ⟨_, _, wr⟩ := waits_one I rm (List.find?_some found)
  have sub : (w.records.filter (!waits op ·)).Sublist w.records := List.filter_sublist
  have mine : ∀ op' key', w.wrote[op']? = some key' → op' ∈ w.shows key' →
      (key', op') ∈ w.stored ∨
        (∃ x ∈ w.records.filter (!waits op ·), x.key = key' ∧ op' ∈ x.ops) ∨
        (op' = op ∧ key' = r.key) := by
    intro op' key' wk h
    rcases shows_of.1 h with s | ⟨x, xm, xk, xo⟩
    · exact .inl s
    cases q : waits op x with
    | false => exact .inr (.inl ⟨x, List.mem_filter.2 ⟨xm, by simp [q]⟩, xk, xo⟩)
    | true =>
      obtain ⟨_, one, _⟩ := waits_one I xm q
      rw [one] at xo
      obtain rfl : op' = op := by simpa using xo
      rw [wk] at wr
      exact .inr (.inr ⟨rfl, by simpa using wr⟩)
  have fresh : ∀ o ∈ [op], w.wrote[o]? = some r.key ∧ ∃ c' ≤ c, (o, c') ∈ w.ran := by
    intro o m
    obtain rfl := List.mem_singleton.1 m
    exact ⟨wr, c, Nat.le_refl _, at'⟩
  simp only [settle, reduceCtorEq, ↓reduceIte]
  split
  · refine { S with answered := ?_, shown := ?_ }
    · intro x m c' h o om
      rcases List.mem_append.1 m with m | m
      · exact S.answered x (sub.subset (List.mem_filter.1 m).1) c' h o om
      · obtain rfl := List.mem_singleton.1 m
        have bound := le_newest ((w.records.filter (!waits op ·)).filter (twin r.key)) c
        simp only [coalesced, Option.some.injEq] at h
        rcases List.mem_append.1 om with om | om
        · obtain ⟨t, tm, to⟩ := List.mem_flatMap.1 om
          obtain ⟨tm', tw⟩ := List.mem_filter.1 tm
          simp only [twin, Bool.and_eq_true, beq_iff_eq, Option.isSome_iff_exists] at tw
          obtain ⟨⟨tc, htc⟩, tk⟩ := tw
          obtain ⟨a, c'', le, rn⟩ := S.answered t (sub.subset tm') tc htc o to
          refine ⟨tk ▸ a, c'', Nat.le_trans le (h ▸ ?_), rn⟩
          have : ∀ (l : List Record) (n : Nat), t ∈ l →
              tc ≤ l.foldl (fun c r => max c (r.commit.getD 0)) n := by
            intro l
            induction l with
            | nil => intro n m; simp at m
            | cons y l ih =>
              intro n m
              rcases List.mem_cons.1 m with rfl | m
              · refine Nat.le_trans ?_ (le_newest l _)
                simp [htc, Nat.le_max_right]
              · exact ih _ m
          exact this _ _ tm
        · obtain ⟨a, c'', le, rn⟩ := fresh o om
          exact ⟨a, c'', Nat.le_trans le (h ▸ bound), rn⟩
    · intro op' key' wk wa kept
      rcases mine op' key' wk (S.shown op' key' wk wa kept) with s | ⟨x, xm, xk, xo⟩ | ⟨rfl, rfl⟩
      · exact shows_of.2 (.inl s)
      · refine shows_of.2 (.inr ?_)
        cases t : twin r.key x with
        | false =>
          exact ⟨x, List.mem_append_left _ (List.mem_filter.2 ⟨xm, by simp [t]⟩), xk, xo⟩
        | true =>
          have k : x.key = r.key := by
            simp only [twin, Bool.and_eq_true, beq_iff_eq] at t; exact t.2
          refine ⟨_, List.mem_append_right _ (List.mem_singleton_self _), k.symm.trans xk, ?_⟩
          exact List.mem_append_left _ (List.mem_flatMap.2 ⟨x, List.mem_filter.2 ⟨xm, t⟩, xo⟩)
      · exact shows_of.2 (.inr ⟨_, List.mem_append_right _ (List.mem_singleton_self _), rfl,
          List.mem_append_right _ (List.mem_singleton_self _)⟩)
  · split
    · rename_i passed
      refine { S with answered := ?_, shown := ?_ }
      · exact fun x m => S.answered x (sub.subset m)
      · intro op' key' wk wa kept
        rcases mine op' key' wk (S.shown op' key' wk wa kept) with s | h | ⟨rfl, rfl⟩
        · exact shows_of.2 (.inl s)
        · exact shows_of.2 (.inr h)
        · refine shows_of.2 (.inl ?_)
          have entry := (S.ran op' c at' r.key wr).resolve_left kept
          exact S.stored _ entry passed wa
    · refine { S with answered := ?_, shown := ?_ }
      · intro x m c' h o om
        rcases List.mem_append.1 m with m | m
        · exact S.answered x (sub.subset m) c' h o om
        · obtain rfl := List.mem_singleton.1 m
          obtain rfl : c = c' := by simpa using h
          exact fresh o om
      · intro op' key' wk wa kept
        rcases mine op' key' wk (S.shown op' key' wk wa kept) with s | ⟨x, xm, xk, xo⟩ | ⟨rfl, rfl⟩
        · exact shows_of.2 (.inl s)
        · exact shows_of.2 (.inr ⟨x, List.mem_append_left _ xm, xk, xo⟩)
        · exact shows_of.2 (.inr ⟨_, List.mem_append_right _ (List.mem_singleton_self _), rfl,
            List.mem_singleton_self _⟩)

structure Past (w : World) : Prop where
  version : w.version ≤ w.now
  log : ∀ e ∈ w.log, e.2.2 ≤ w.now
  ops : ∀ e ∈ w.log, (e.2.1, e.2.2) ∈ w.ran

theorem run_past {watched : Nat → Bool} {w : World} (r : Run watched w) : Past w := by
  induction r with
  | start => exact ⟨Nat.le_refl _, by simp, by simp⟩
  | @step w _ e _ ih =>
    cases e with
    | insert row =>
      simp only [step]; split <;> exact { ih with }
    | write key => exact { ih with }
    | commit op keeps =>
      simp only [step]
      split
      · exact ih
      split
      · exact ih
      refine ⟨Nat.le_succ_of_le ih.version, ?_, ?_⟩
      · intro x m
        cases keeps
        · exact Nat.le_succ_of_le (ih.log x m)
        · rcases List.mem_append.1 m with m | m
          · exact Nat.le_succ_of_le (ih.log x m)
          · obtain rfl := List.mem_singleton.1 m; exact Nat.le_refl _
      · intro x m
        cases keeps
        · exact List.mem_append_left _ (ih.ops x m)
        · rcases List.mem_append.1 m with m | m
          · exact List.mem_append_left _ (ih.ops x m)
          · obtain rfl := List.mem_singleton.1 m
            exact List.mem_append_right _ (List.mem_singleton_self _)
    | other => exact ⟨Nat.le_succ_of_le ih.version, fun x m => Nat.le_succ_of_le (ih.log x m), ih.ops⟩
    | answer op =>
      simp only [step]
      split
      · simp only [settle, reduceCtorEq, ↓reduceIte]
        split
        · exact { ih with }
        · split <;> exact { ih with }
      · exact ih
    | transition version rows =>
      simp only [step]
      split
      · rename_i h; exact ⟨h.2, ih.log, ih.ops⟩
      · exact ih

theorem run_seen {watched : Nat → Bool} {w : World} (run : Run watched w) : Seen watched w := by
  induction run with
  | start => constructor <;> simp
  | @step w before e brings S =>
    have I := run_inv before
    have P := run_past before
    cases e with
    | insert row =>
      simp only [step]
      split <;> exact { S with }
    | write key =>
      have old : ∀ (o : Nat) k, w.wrote[o]? = some k → (w.wrote ++ [key])[o]? = some k := by
        intro o k h
        rw [List.getElem?_append_left (List.getElem?_eq_some_iff.1 h).1, h]
      refine { S with ran := ?_, answered := ?_, named := ?_, shown := ?_ }
      · intro o c m k h
        obtain ⟨k', h'⟩ := S.named o c m
        have h2 := old o k' h'
        simp only [step] at h
        rw [h2] at h
        obtain rfl : k' = k := by simpa using h
        exact S.ran o c m k' h'
      · intro r m c h o om
        rcases List.mem_append.1 m with m | m
        · obtain ⟨a, b⟩ := S.answered r m c h o om
          exact ⟨old o _ a, b⟩
        · obtain rfl := List.mem_singleton.1 m; simp at h
      · intro o c m
        obtain ⟨k, h⟩ := S.named o c m
        exact ⟨k, old o k h⟩
      · intro o k h wa kept
        simp only [step] at h kept ⊢
        refine shows_of.2 ?_
        rcases Nat.lt_or_ge o w.wrote.length with lt | ge
        · rw [List.getElem?_append_left lt] at h
          rcases shows_of.1 (S.shown o k h wa kept) with s | ⟨r, m, a, b⟩
          · exact .inl s
          · exact .inr ⟨r, List.mem_append_left _ m, a, b⟩
        · rw [List.getElem?_append_right ge] at h
          have z : o - w.wrote.length = 0 := by
            have := (List.getElem?_eq_some_iff.1 h).1
            simp at this; omega
          rw [z] at h
          obtain rfl : key = k := by simpa using h
          obtain rfl : o = w.wrote.length := by omega
          exact .inr ⟨_, List.mem_append_right _ (List.mem_singleton_self _), rfl, by simp⟩
    | commit op keeps =>
      simp only [step]
      split
      · exact S
      rename_i key at'
      split
      · exact S
      refine { S with ran := ?_, answered := ?_, named := ?_, stored := ?_, shown := ?_ }
      · intro o c m k h
        rcases List.mem_append.1 m with m | m
        · rcases S.ran o c m k h with x | x
          · exact .inl (by cases keeps <;> simp [x])
          · exact .inr (by cases keeps <;> simp [x])
        · have m := List.mem_singleton.1 m
          simp only [Prod.mk.injEq] at m
          obtain ⟨rfl, rfl⟩ := m
          rw [at'] at h
          obtain rfl : key = k := by simpa using h
          cases keeps
          · exact .inl (by simp)
          · exact .inr (by simp)
      · intro r m c h o om
        obtain ⟨a, c', le, rn⟩ := S.answered r m c h o om
        exact ⟨a, c', le, List.mem_append_left _ rn⟩
      · intro o c m
        rcases List.mem_append.1 m with m | m
        · exact S.named o c m
        · have m := List.mem_singleton.1 m
          simp only [Prod.mk.injEq] at m
          exact ⟨key, m.1 ▸ at'⟩
      · intro x m le wa
        have v := P.version
        cases keeps
        · exact S.stored x m le wa
        · rcases List.mem_append.1 m with m | m
          · exact S.stored x m le wa
          · obtain rfl := List.mem_singleton.1 m
            simp only at le
            omega
      · intro o k h wa kept
        have was : o ∉ w.retracted := by
          intro x; apply kept; cases keeps <;> simp [x]
        exact S.shown o k h wa was
    | other => exact { S with }
    | answer op =>
      simp only [step]
      split
      · rename_i r c found looked
        exact seen_settle I S op c r found (lookup_mem looked)
      · exact S
    | transition version rows =>
      simp only [step]
      split
      case isFalse => exact S
      rename_i h
      have new : ∀ x ∈ w.log, x.2.2 ≤ version → watched x.1.1 = true →
          (x.1, x.2.1) ∈ w.stored.filter (!rows.contains ·.1.1) ++
            (w.log.filter fun e => rows.contains e.1.1 && decide (e.2.2 ≤ version)).map
              fun e => (e.1, e.2.1) := by
        intro x m le wa
        by_cases got : x.1.1 ∈ rows
        · exact List.mem_append_right _ (List.mem_map.2 ⟨x, List.mem_filter.2
            ⟨m, by simp [got, le]⟩, rfl⟩)
        · exact List.mem_append_left _ (List.mem_filter.2
            ⟨(brings x m le wa).resolve_left got, by simp [got]⟩)
      refine { S with answered := ?_, stored := new, shown := ?_ }
      · exact fun r m => S.answered r (List.mem_filter.1 m).1
      · intro o k wk wa kept
        refine shows_of.2 ?_
        rcases shows_of.1 (S.shown o k wk wa kept) with s | ⟨r, m, a, b⟩
        · obtain ⟨c, le, m⟩ := I.stored (k, o) s
          exact .inl (new _ m (Nat.le_trans le h.1) wa)
        · cases gone : ended version (stays .design w.wrote
              (w.uncarried.filter (!rows.contains ·))) r with
          | false => exact .inr ⟨r, List.mem_filter.2 ⟨m, by simpa using gone⟩, a, b⟩
          | true =>
            unfold ended at gone
            cases hc : r.commit with
            | none => simp [hc] at gone
            | some c =>
              simp only [hc, Bool.and_eq_true, decide_eq_true_eq] at gone
              obtain ⟨wk', c', le, rn⟩ := S.answered r m c hc o b
              have entry := (S.ran o c' rn r.key wk').resolve_left kept
              exact .inl (a ▸ new _ entry (Nat.le_trans le gone.1) (a ▸ wa))

/-- **A kept write on a watched row stays shown**, before its answer, after it, and once the
transition that reaches its commit has ended its record. -/
theorem kept_shown {watched : Nat → Bool} {w : World} (run : Run watched w) (op : Nat) (key : Key)
    (at' : w.wrote[op]? = some key) (wa : watched key.1 = true) (kept : op ∉ w.retracted) :
    op ∈ w.shows key :=
  (run_seen run).shown op key at' wa kept

theorem bounded (es : List Event) :
    let w := after .design es
    (∀ r ∈ w.records, ∀ c, r.commit = some c → c ≤ w.version → r.key.1 ∈ w.uncarried) ∧
    ((held w.uncarried w.records).map (·.key)).Nodup :=
  ⟨fun r m c h le => ((invariant es).settled r m c h).resolve_right (by omega),
    (invariant es).single⟩

/-- An answer reads nothing of what the deployment's runs wrote. -/
theorem answer_reads_no_run (rule : Rule) (w : World) (op : Nat) (log : List (Key × Nat × Nat))
    (retracted : List Nat) :
    step rule { w with log := log, retracted := retracted } (.answer op) =
      { step rule w (.answer op) with log := log, retracted := retracted } := by
  simp only [step]
  cases w.records.find? (waits op) <;> cases w.ran.lookup op <;> try rfl
  cases rule <;> simp only [settle, reduceCtorEq, ↓reduceIte] <;> (repeat' split) <;>
    first | rfl | contradiction

theorem answer_says_nothing (rule : Rule) (w : World) (op : Nat) :
    let kept := step rule (step rule w (.commit op true)) (.answer op)
    let dropped := step rule (step rule w (.commit op false)) (.answer op)
    kept.stored = dropped.stored ∧ kept.records = dropped.records ∧
      kept.uncarried = dropped.uncarried := by
  have same : ∃ log retracted, step rule w (.commit op false) =
      { step rule w (.commit op true) with log := log, retracted := retracted } := by
    simp only [step]
    cases w.wrote[op]? with
    | none => exact ⟨w.log, w.retracted, rfl⟩
    | some key =>
      simp only
      split
      · exact ⟨w.log, w.retracted, rfl⟩
      · exact ⟨_, _, rfl⟩
  obtain ⟨log, retracted, e⟩ := same
  simp only [e, answer_reads_no_run, and_self]

/-! ## Cases -/

theorem unwatched_shows_older :
    let w := after .design [.write (0, 0), .commit 0 true, .answer 0, .transition 1 []]
    w.shows (0, 0) = [] ∧ w.records = [] := by decide

theorem inserted_shows_retracted :
    let w := after .design
      [.insert 0, .write (0, 0), .commit 0 false, .answer 0, .transition 1 []]
    w.shows (0, 0) = [0] ∧ w.retracted = [0] := by decide

/-- A page carries the row: the retracted write stops showing. -/
theorem carried_converges :
    let w := after .design
      [.insert 0, .write (0, 0), .commit 0 false, .answer 0, .transition 1 [0]]
    w.shows (0, 0) = [] ∧ w.records = [] := by decide

/-- A later write on a carried row is still pending when an earlier one goes. -/
theorem later_pending :
    let w := after .design
      [.write (0, 0), .commit 0 true, .write (0, 0), .answer 0, .transition 1 [0]]
    w.shows (0, 0) = [0, 1] ∧ w.records.length = 1 := by decide

/-- A transition that passed before the answer ends the record at its answer. -/
theorem transition_first :
    (after .design [.write (0, 0), .commit 0 true, .transition 1 [0], .answer 0]).records = [] := by
  decide

theorem coalesces :
    let w := after .design
      [.insert 0, .write (0, 0), .commit 0 true, .answer 0, .write (0, 0), .commit 1 true,
       .answer 1, .transition 2 []]
    w.records = [⟨(0, 0), [0, 1], some 2⟩] := by decide

theorem insert_only_shows_older :
    let w := after .insertOnly
      [.insert 0, .write (0, 0), .commit 0 true, .answer 0, .write (0, 0), .commit 1 true,
       .answer 1, .transition 2 []]
    w.shows (0, 0) = [0] := by decide

theorem local_row_keeps_retracted :
    let w := after .local [.write (0, 0), .commit 0 false, .answer 0, .transition 1 []]
    w.shows (0, 0) = [0] ∧ w.records = [] := by decide

/-! ## Why the answer carries no bit -/

/-- `ctx.db.patch(id, { body: row.locked ? row.body : args.body })`, returning nothing. -/
def writes (locked : Bool) (body argument : Nat) : Nat := if locked then body else argument

def returns (_locked : Bool) (_body _argument : Nat) : Unit := ()

/-- The proposed bit: the run wrote exactly what was sent. -/
def bit (locked : Bool) (body argument : Nat) : Bool := writes locked body argument == argument

/-- The bit is no function of the handler's return: two deployments differing only in a stored body
the handler never returns give equal returns and different bits. -/
theorem a_bit_would_leak :
    ¬ ∀ body body' argument, returns true body argument = returns true body' argument →
      bit true body argument = bit true body' argument := by
  intro all
  exact absurd (all 7 8 7 rfl) (by decide)

end Embedded.Retire
