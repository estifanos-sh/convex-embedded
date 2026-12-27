/-!
# A text's re-key maps retired a fold at a time

The model of `docs/spec/fields/merge.yaml, Floor` for a held text's re-key maps, as
`packages/embedded/src/component/chunked/fold.ts` retires them. A map names the incarnation it
retired, so the maps a fold writes land among the kept ones wherever their incarnations fall: the
deployment keeps them least incarnation first (`chunkMaps.by_inc`), `merged` below, a reordering of
the maps kept before and those written (`Sorted`, `List.Perm`). The field's control keeps their
running total (`held`), the newest version a deleted map was written at (`collected`), and the
least incarnation kept (`Field.least`), the key every walk starts from, never the first of the
field's maps, so the maps deleted before are never read again.

Whether the maps outweigh the field's stored bytes (`weight`) is decided from the control alone, on
every fold. A fold whose maps outweigh the field, and whose field has no logged row waiting
unfolded (`waiting`, the guard `store.oldest` reads), walks them from the least incarnation and
deletes at most one map more than it wrote: the cut runs at the room `bound` gives, those
deletions and one read. It deletes a map unless the maps no longer outweigh the field or the map is
one its own fold wrote (`cut`), and spends its last read on the map past the last it deleted, so the
least incarnation it writes is exact. The theorems below hold for every room, `bound`'s among them.

The theorems: a fold reads at most the maps it deletes and one more, and never past its room
(`fold_reads`); the control's running total is the kept maps' total (`fold_held`); the kept maps
stay ordered, so the control's least incarnation is below every kept map (`fold_least`); a fold
never deletes a map it wrote (`fold_keeps_written`); every map deleted was written at or below the
control's `collected`, which never falls (`fold_collected`); a fold while a row waits deletes none
(`fold_waiting`); and a fold that deletes fewer than its room allows stops because the maps no
longer outweigh the field, because the next is its own, or because none is left (`fold_stops`).
A fold at `bound` deletes and reads a count its own maps give (`bounded_cost`). At a fixed weight,
folds that write no map drain the excess with no job of their own (`bounded_drains`): they delete
what one cut of the rooms they could spend deletes (`drain_same`), so once those rooms add up to
the maps an unbounded cut deletes (`need`, at most the maps kept: `need_le`), the maps no longer
outweigh the field (`drain`). A weight that falls between folds can leave maps outweighing it
past that count; the folds after it drain them in turn.
-/

namespace Embedded.Rekeyed

/-- A re-key map the field's root keeps: the incarnation it retired, its bytes, and the control
version of the fold that wrote it. -/
structure Map where
  inc : Int
  bytes : Nat
  version : Nat
deriving DecidableEq, Repr

def total : List Map → Nat
  | [] => 0
  | m :: ms => m.bytes + total ms

/-- Maps least incarnation first, as `chunkMaps.by_inc` holds them. -/
def Sorted (ms : List Map) : Prop := ms.Pairwise (fun a b => a.inc < b.inc)

/-- What deleting maps least first did: the maps deleted, those kept, the running total and the
newest version deleted. -/
structure Cut where
  deleted : Nat
  kept : List Map
  held : Nat
  collected : Nat

/-- Deleting at most `k` maps least first at the fold of `counter`, from the running total `held`,
each while the maps outweigh `weight` and the map is not the fold's own. -/
def cut (counter weight : Nat) : Nat → Nat → Nat → List Map → Cut
  | 0, held, col, ms => ⟨0, ms, held, col⟩
  | _ + 1, held, col, [] => ⟨0, [], held, col⟩
  | k + 1, held, col, m :: ms =>
    if held ≤ weight ∨ m.version = counter then ⟨0, m :: ms, held, col⟩
    else
      let x := cut counter weight k (held - m.bytes) (max col m.version) ms
      ⟨x.deleted + 1, x.kept, x.held, x.collected⟩

/-- A field's kept maps and what its control keeps of them. -/
structure Field where
  maps : List Map
  held : Nat
  collected : Nat

/-- The least incarnation the control keeps, every walk's starting key. -/
def Field.least (f : Field) : Option Int := f.maps.head?.map (·.inc)

structure Walked where
  reads : Nat
  deleted : Nat

/-- One fold at `counter`: it writes the maps `wrote`, which leave the kept maps `merged`; leaves
the field's stored bytes at `weight`; has room `room`; and finds a logged row waiting or none. -/
def fold (f : Field) (counter weight room : Nat) (waiting : Bool) (wrote merged : List Map) :
    Field × Walked :=
  let held := f.held + total wrote
  if held ≤ weight ∨ waiting = true ∨ room = 0 then (⟨merged, held, f.collected⟩, ⟨0, 0⟩)
  else
    let x := cut counter weight (room - 1) held f.collected merged
    (⟨x.kept, x.held, x.collected⟩, ⟨x.deleted + (if x.kept = [] then 0 else 1), x.deleted⟩)

theorem total_append (a b : List Map) : total (a ++ b) = total a + total b := by
  induction a with
  | nil => simp [total]
  | cons m ms ih => simp [total, ih]; omega

theorem total_perm {a b : List Map} (p : a.Perm b) : total a = total b := by
  induction p with
  | nil => rfl
  | cons x _ ih => simp [total, ih]
  | swap x y l => simp [total]; omega
  | trans _ _ ih1 ih2 => exact ih1.trans ih2

theorem cut_le (c w k h col : Nat) (ms : List Map) : (cut c w k h col ms).deleted ≤ k := by
  induction k generalizing h col ms with
  | zero => simp [cut]
  | succ k ih =>
    cases ms with
    | nil => simp [cut]
    | cons m ms =>
      simp only [cut]
      split
      · simp
      · have := ih (h - m.bytes) (max col m.version) ms
        simp only
        omega

/-- A cut deletes a prefix of the maps, none of them its fold's own, each written at or below what
it collects, and keeps the running total the kept maps' total. -/
theorem cut_prefix (c w k h col : Nat) (ms : List Map) (held : h = total ms) :
    ∃ p, ms = p ++ (cut c w k h col ms).kept ∧ p.length = (cut c w k h col ms).deleted ∧
      (∀ m ∈ p, m.version ≠ c ∧ m.version ≤ (cut c w k h col ms).collected) ∧
      col ≤ (cut c w k h col ms).collected ∧
      (cut c w k h col ms).held = total (cut c w k h col ms).kept := by
  induction k generalizing h col ms with
  | zero => exact ⟨[], by simp [cut], by simp [cut], by simp, by simp [cut], by simp [cut, held]⟩
  | succ k ih =>
    cases ms with
    | nil => exact ⟨[], by simp [cut], by simp [cut], by simp, by simp [cut], by simp [cut, held]⟩
    | cons m ms =>
      simp only [cut]
      split
      · exact ⟨[], by simp, by simp, by simp, by simp, by simp [held]⟩
      · rename_i stop
        have hm : m.version ≠ c := fun e => stop (Or.inr e)
        have held' : h - m.bytes = total ms := by simp [total] at held; omega
        obtain ⟨p, hp, hl, hv, hc, hh⟩ := ih (h - m.bytes) (max col m.version) ms held'
        refine ⟨m :: p, ?_, ?_, ?_, ?_, hh⟩
        · simp only [List.cons_append]; rw [← hp]
        · simp [hl]
        · intro x hx
          simp only [List.mem_cons] at hx
          rcases hx with rfl | hx
          · exact ⟨hm, Nat.le_trans (Nat.le_max_right _ _) hc⟩
          · exact hv x hx
        · exact Nat.le_trans (Nat.le_max_left _ _) hc

theorem cut_sub (c w k h col : Nat) (ms : List Map) (held : h = total ms) :
    ∀ m ∈ (cut c w k h col ms).kept, m ∈ ms := by
  obtain ⟨p, hp, -⟩ := cut_prefix c w k h col ms held
  intro m hm
  rw [hp]
  exact List.mem_append_right p hm

theorem cut_stops (c w k h col : Nat) (ms : List Map) (short : (cut c w k h col ms).deleted < k) :
    (cut c w k h col ms).kept = [] ∨ (cut c w k h col ms).held ≤ w ∨
      ∃ m rest, (cut c w k h col ms).kept = m :: rest ∧ m.version = c := by
  induction k generalizing h col ms with
  | zero => simp at short
  | succ k ih =>
    cases ms with
    | nil => simp [cut]
    | cons m ms =>
      simp only [cut] at short ⊢
      split
      · rename_i stop
        rcases stop with stop | stop
        · exact Or.inr (Or.inl stop)
        · exact Or.inr (Or.inr ⟨m, ms, rfl, stop⟩)
      · rename_i stop
        simp only [stop, ↓reduceIte] at short
        exact ih (h - m.bytes) (max col m.version) ms (by omega)

/-- Cuts of `a` then `b` maps are one cut of `a + b`. -/
theorem cut_add (c w a b h col : Nat) (ms : List Map) :
    let x := cut c w a h col ms
    let y := cut c w b x.held x.collected x.kept
    (cut c w (a + b) h col ms).kept = y.kept ∧ (cut c w (a + b) h col ms).held = y.held ∧
      (cut c w (a + b) h col ms).collected = y.collected ∧
      (cut c w (a + b) h col ms).deleted = x.deleted + y.deleted := by
  induction a generalizing h col ms with
  | zero => simp [cut]
  | succ a ih =>
    cases ms with
    | nil => cases b <;> simp [cut]
    | cons m ms =>
      rw [show a + 1 + b = (a + b) + 1 by omega]
      simp only [cut]
      split
      · rename_i stop
        cases b with
        | zero => simp [cut]
        | succ b => simp [cut, stop]
      · have := ih (h - m.bytes) (max col m.version) ms
        simp only at this ⊢
        exact ⟨this.1, this.2.1, this.2.2.1, by omega⟩

theorem cut_light (c w k h col : Nat) (ms : List Map) (light : h ≤ w) :
    (cut c w k h col ms).kept = ms ∧ (cut c w k h col ms).held = h ∧
      (cut c w k h col ms).collected = col ∧ (cut c w k h col ms).deleted = 0 := by
  cases k with
  | zero => simp [cut]
  | succ k => cases ms <;> simp [cut, light]

/-- A cut reads only the versions of the maps it meets, so a counter no kept map was written at
cuts as any other. -/
theorem cut_counter (c d w k h col : Nat) (ms : List Map) (fc : ∀ m ∈ ms, m.version ≠ c)
    (fd : ∀ m ∈ ms, m.version ≠ d) : cut c w k h col ms = cut d w k h col ms := by
  induction k generalizing h col ms with
  | zero => simp [cut]
  | succ k ih =>
    cases ms with
    | nil => simp [cut]
    | cons m ms =>
      have hc := fc m (by simp)
      have hd := fd m (by simp)
      simp only [cut, hc, hd, or_false]
      rw [ih (h - m.bytes) (max col m.version) ms (fun x hx => fc x (by simp [hx]))
        (fun x hx => fd x (by simp [hx]))]

theorem cut_none (c w k h col : Nat) (ms : List Map) (none : (cut c w k h col ms).deleted = 0) :
    (cut c w k h col ms).held = h := by
  cases k with
  | zero => simp [cut]
  | succ k =>
    cases ms with
    | nil => simp [cut]
    | cons m ms =>
      by_cases stop : h ≤ w ∨ m.version = c
      · simp [cut, stop]
      · simp [cut, stop] at none

/-- A smaller cut that still covers what a larger one deletes leaves the same total. -/
theorem cut_ge (c w k k' h col : Nat) (ms : List Map) (le : k ≤ k')
    (few : (cut c w k' h col ms).deleted ≤ k) :
    (cut c w k h col ms).held = (cut c w k' h col ms).held := by
  induction k generalizing k' h col ms with
  | zero => rw [cut_none c w k' h col ms (by omega)]; simp [cut]
  | succ k ih =>
    obtain ⟨j, rfl⟩ : ∃ j, k' = j + 1 := ⟨k' - 1, by omega⟩
    cases ms with
    | nil => simp [cut]
    | cons m ms =>
      by_cases stop : h ≤ w ∨ m.version = c
      · simp [cut, stop]
      · simp only [cut, stop, ↓reduceIte] at few ⊢
        exact ih j (h - m.bytes) (max col m.version) ms (by omega) (by omega)

/-- A cut that may delete every kept map, none of them its fold's own, leaves them not outweighing
the field. -/
theorem cut_whole (c w k h col : Nat) (ms : List Map) (room : ms.length ≤ k) (held : h = total ms)
    (fresh : ∀ m ∈ ms, m.version ≠ c) : (cut c w k h col ms).held ≤ w := by
  induction ms generalizing k h col with
  | nil => cases k <;> simp [cut, total] at held ⊢ <;> omega
  | cons m ms ih =>
    cases k with
    | zero => simp at room
    | succ k =>
      simp only [cut]
      split
      · rename_i stop
        rcases stop with stop | stop
        · exact stop
        · exact absurd stop (fresh m (by simp))
      · exact ih k (h - m.bytes) (max col m.version) (by simp at room; omega)
          (by simp [total] at held; omega) (fun x hx => fresh x (by simp [hx]))

theorem fold_reads (f : Field) (c w room : Nat) (waiting : Bool) (wrote merged : List Map) :
    (fold f c w room waiting wrote merged).2.reads ≤
        (fold f c w room waiting wrote merged).2.deleted + 1 ∧
      (fold f c w room waiting wrote merged).2.reads ≤ room := by
  unfold fold
  simp only
  split
  · simp
  · rename_i busy
    have hr : room ≠ 0 := fun e => busy (Or.inr (Or.inr e))
    have := cut_le c w (room - 1) (f.held + total wrote) f.collected merged
    simp only
    split <;> omega

theorem fold_held (f : Field) (c w room : Nat) (waiting : Bool) (wrote merged : List Map)
    (held : f.held = total f.maps) (perm : merged.Perm (f.maps ++ wrote)) :
    (fold f c w room waiting wrote merged).1.held =
      total (fold f c w room waiting wrote merged).1.maps := by
  have tm : f.held + total wrote = total merged := by rw [total_perm perm, total_append, held]
  unfold fold
  simp only
  split
  · exact tm
  · obtain ⟨_, -, -, -, -, h⟩ := cut_prefix c w (room - 1) _ f.collected merged tm
    exact h

theorem fold_sorted (f : Field) (c w room : Nat) (waiting : Bool) (wrote merged : List Map)
    (held : f.held = total f.maps) (perm : merged.Perm (f.maps ++ wrote)) (sorted : Sorted merged) :
    Sorted (fold f c w room waiting wrote merged).1.maps := by
  have tm : f.held + total wrote = total merged := by rw [total_perm perm, total_append, held]
  unfold fold
  simp only
  split
  · exact sorted
  · obtain ⟨p, hp, -⟩ := cut_prefix c w (room - 1) _ f.collected merged tm
    have s : List.Pairwise (fun a b : Map => a.inc < b.inc) merged := sorted
    rw [hp] at s
    exact (List.pairwise_append.1 s).2.1

theorem least_le (f : Field) (sorted : Sorted f.maps) : ∀ l ∈ f.least, ∀ m ∈ f.maps, l ≤ m.inc := by
  intro l hl m hm
  unfold Field.least at hl
  cases hmaps : f.maps with
  | nil => rw [hmaps] at hm; simp at hm
  | cons x xs =>
    rw [hmaps] at hl hm
    have s : List.Pairwise (fun a b : Map => a.inc < b.inc) (x :: xs) := hmaps ▸ sorted
    simp at hl
    subst hl
    simp only [List.mem_cons] at hm
    rcases hm with rfl | hm
    · exact Int.le_refl _
    · exact Int.le_of_lt (List.rel_of_pairwise_cons s hm)

theorem fold_least (f : Field) (c w room : Nat) (waiting : Bool) (wrote merged : List Map)
    (held : f.held = total f.maps) (perm : merged.Perm (f.maps ++ wrote)) (sorted : Sorted merged) :
    ∀ l ∈ (fold f c w room waiting wrote merged).1.least,
      ∀ m ∈ (fold f c w room waiting wrote merged).1.maps, l ≤ m.inc :=
  least_le _ (fold_sorted f c w room waiting wrote merged held perm sorted)

theorem fold_keeps_written (f : Field) (c w room : Nat) (waiting : Bool) (wrote merged : List Map)
    (held : f.held = total f.maps) (perm : merged.Perm (f.maps ++ wrote))
    (mine : ∀ m ∈ wrote, m.version = c) :
    ∀ m ∈ wrote, m ∈ (fold f c w room waiting wrote merged).1.maps := by
  have tm : f.held + total wrote = total merged := by rw [total_perm perm, total_append, held]
  intro m hm
  have inm : m ∈ merged := perm.mem_iff.2 (List.mem_append_right _ hm)
  unfold fold
  simp only
  split
  · exact inm
  · obtain ⟨p, hp, -, hv, -, -⟩ := cut_prefix c w (room - 1) _ f.collected merged tm
    rw [hp] at inm
    rcases List.mem_append.1 inm with hp' | hk
    · exact absurd (mine m hm) (hv m hp').1
    · exact hk

theorem fold_collected (f : Field) (c w room : Nat) (waiting : Bool) (wrote merged : List Map)
    (held : f.held = total f.maps) (perm : merged.Perm (f.maps ++ wrote)) :
    ∃ p, merged = p ++ (fold f c w room waiting wrote merged).1.maps ∧
      (∀ m ∈ p, m.version ≠ c ∧ m.version ≤ (fold f c w room waiting wrote merged).1.collected) ∧
      f.collected ≤ (fold f c w room waiting wrote merged).1.collected := by
  have tm : f.held + total wrote = total merged := by rw [total_perm perm, total_append, held]
  unfold fold
  simp only
  split
  · exact ⟨[], by simp, by simp, Nat.le_refl _⟩
  · obtain ⟨p, hp, -, hv, hc, -⟩ := cut_prefix c w (room - 1) _ f.collected merged tm
    exact ⟨p, hp, hv, hc⟩

theorem fold_waiting (f : Field) (c w room : Nat) (waiting : Bool) (wrote merged : List Map)
    (wait : waiting = true) : (fold f c w room waiting wrote merged).1.maps = merged := by
  unfold fold
  simp [wait]

theorem fold_stops (f : Field) (c w room : Nat) (waiting : Bool) (wrote merged : List Map)
    (heavy : w < f.held + total wrote) (ready : waiting = false)
    (short : (fold f c w room waiting wrote merged).2.deleted < room - 1) :
    (fold f c w room waiting wrote merged).1.maps = [] ∨
      (fold f c w room waiting wrote merged).1.held ≤ w ∨
      ∃ m rest, (fold f c w room waiting wrote merged).1.maps = m :: rest ∧ m.version = c := by
  have busy : ¬(f.held + total wrote ≤ w ∨ waiting = true ∨ room = 0) := by
    rintro (h | h | h)
    · omega
    · rw [ready] at h; exact Bool.false_ne_true h
    · subst h; simp at short
  unfold fold at short ⊢
  simp only [busy, ↓reduceIte] at short ⊢
  exact cut_stops c w (room - 1) _ f.collected merged short

/-- A fold that writes no map: its counter, its room and whether a logged row waits. -/
structure Step where
  counter : Nat
  room : Nat
  waiting : Bool

/-- The maps a step may delete: all its room but the read past them, none while a row waits. -/
def eligible (s : Step) : Nat := if s.waiting then 0 else s.room - 1

/-- Folds that write no map, the field's stored bytes standing at `weight`. -/
def drained (f : Field) (weight : Nat) : List Step → Field
  | [] => f
  | s :: more => drained (fold f s.counter weight s.room s.waiting [] f.maps).1 weight more

/-- Folds that write no map delete what one cut of the rooms they could spend deletes. -/
theorem drain_same (f : Field) (weight c : Nat) (steps : List Step)
    (held : f.held = total f.maps) (fresh : ∀ m ∈ f.maps, m.version ≠ c)
    (fresh' : ∀ s ∈ steps, ∀ m ∈ f.maps, m.version ≠ s.counter) :
    (drained f weight steps).maps =
        (cut c weight (steps.map eligible).sum f.held f.collected f.maps).kept ∧
      (drained f weight steps).held =
        (cut c weight (steps.map eligible).sum f.held f.collected f.maps).held := by
  induction steps generalizing f with
  | nil => simp [drained, cut]
  | cons s more ih =>
    have hc : ∀ m ∈ f.maps, m.version ≠ s.counter := fresh' s (by simp)
    have rest : ∀ q ∈ more, ∀ m ∈ f.maps, m.version ≠ q.counter :=
      fun q hq => fresh' q (by simp [hq])
    simp only [drained, List.map_cons, List.sum_cons]
    have step := cut_add c weight (eligible s) (more.map eligible).sum f.held f.collected f.maps
    simp only at step
    rw [step.1, step.2.1]
    unfold fold
    simp only [total, Nat.add_zero]
    by_cases idle : f.held ≤ weight ∨ s.waiting = true ∨ s.room = 0
    · simp only [idle, ↓reduceIte]
      have same : (cut c weight (eligible s) f.held f.collected f.maps).kept = f.maps ∧
          (cut c weight (eligible s) f.held f.collected f.maps).held = f.held ∧
          (cut c weight (eligible s) f.held f.collected f.maps).collected = f.collected := by
        rcases idle with light | wait | zero
        · have l := cut_light c weight (eligible s) f.held f.collected f.maps light
          exact ⟨l.1, l.2.1, l.2.2.1⟩
        · have e : eligible s = 0 := by simp [eligible, wait]
          rw [e]; simp [cut]
        · have e : eligible s = 0 := by simp [eligible, zero]
          rw [e]; simp [cut]
      rw [same.1, same.2.1, same.2.2]
      exact ih ⟨f.maps, f.held, f.collected⟩ held fresh rest
    · simp only [idle, ↓reduceIte]
      have ready : s.waiting = false := by
        cases hw : s.waiting
        · rfl
        · exact absurd (Or.inr (Or.inl hw)) idle
      have e : eligible s = s.room - 1 := by simp [eligible, ready]
      rw [e, cut_counter s.counter c weight (s.room - 1) f.held f.collected f.maps hc fresh]
      have kept := cut_sub c weight (s.room - 1) f.held f.collected f.maps held
      obtain ⟨_, -, -, -, -, total'⟩ :=
        cut_prefix c weight (s.room - 1) f.held f.collected f.maps held
      exact ih _ total' (fun m hm => fresh m (kept m hm))
        (fun q hq m hm => rest q hq m (kept m hm))

/-- The maps an unbounded cut deletes. -/
def need (c weight : Nat) (f : Field) : Nat :=
  (cut c weight f.maps.length f.held f.collected f.maps).deleted

theorem need_le (c weight : Nat) (f : Field) : need c weight f ≤ f.maps.length :=
  cut_le _ _ _ _ _ _

/-- Once the rooms folds that write no map could spend add up to the maps an unbounded cut
deletes, the maps no longer outweigh the field. -/
theorem drain (f : Field) (weight c : Nat) (steps : List Step)
    (held : f.held = total f.maps) (fresh : ∀ m ∈ f.maps, m.version ≠ c)
    (fresh' : ∀ s ∈ steps, ∀ m ∈ f.maps, m.version ≠ s.counter)
    (enough : need c weight f ≤ (steps.map eligible).sum) :
    (drained f weight steps).held ≤ weight := by
  rw [(drain_same f weight c steps held fresh fresh').2]
  by_cases cover : f.maps.length ≤ (steps.map eligible).sum
  · exact cut_whole c weight _ f.held f.collected f.maps cover held fresh
  · rw [cut_ge c weight _ f.maps.length f.held f.collected f.maps (by omega) enough]
    exact cut_whole c weight _ f.held f.collected f.maps (Nat.le_refl _) held fresh

/-- The room of a fold that deletes at most one map more than it wrote, whatever its transaction
has left: those deletions and the read of the map past them. -/
def bound (wrote : List Map) : Nat := wrote.length + 2

theorem bounded_cost (f : Field) (c w : Nat) (waiting : Bool) (wrote merged : List Map) :
    (fold f c w (bound wrote) waiting wrote merged).2.deleted ≤ wrote.length + 1 ∧
      (fold f c w (bound wrote) waiting wrote merged).2.reads ≤ wrote.length + 2 := by
  refine ⟨?_, (fold_reads f c w (bound wrote) waiting wrote merged).2⟩
  unfold fold bound
  simp only
  split
  · simp
  · exact cut_le _ _ _ _ _ _

/-- A backlog shrinks with every fold that writes no map: as many such folds, no row waiting, as an
unbounded cut deletes maps leave them not outweighing the field. -/
theorem bounded_drains (f : Field) (weight c : Nat) (counters : List Nat)
    (held : f.held = total f.maps) (fresh : ∀ m ∈ f.maps, m.version ≠ c)
    (fresh' : ∀ n ∈ counters, ∀ m ∈ f.maps, m.version ≠ n)
    (enough : need c weight f ≤ counters.length) :
    (drained f weight (counters.map fun n => ⟨n, bound [], false⟩)).held ≤ weight := by
  refine drain f weight c _ held fresh ?_ ?_
  · intro s hs m hm
    obtain ⟨n, hn, rfl⟩ := List.mem_map.mp hs
    exact fresh' n hn m hm
  · have one : ∀ l : List Nat, ((l.map fun n => (⟨n, bound [], false⟩ : Step)).map eligible).sum =
        l.length := by
      intro l
      induction l with
      | nil => rfl
      | cons n rest ih =>
        simp only [List.map_cons, List.sum_cons, List.length_cons, ih]
        simp [eligible, bound]
        omega
    rw [one]
    exact enough

end Embedded.Rekeyed
