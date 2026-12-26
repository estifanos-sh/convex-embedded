import Embedded.Nested

/-! # An item's containers are written when first edited

`docs/spec/fields/kinds.yaml, Composed`; `fields/merge.yaml, Born`; `fields/log.yaml, Named, Reseeded`.

A container under an item is **unwritten** (the control does not list it: its state is derived from
the floor and the value its row holds at its address), **written** (listed, its documents hold its
state), **dropped** (the row no longer holds its item) or **owed** (dropped, its documents waiting
on their pass). A value here is a container's own content, less the containers it nests. A field's
root is always written and is not modelled.

**Which row.** `Field.row` is the row the deployment answered at the same snapshot as the floor and
the listed containers, and `Field.read` is one function every side shares, so `lazy_is_eager` and
`answer_decides` say nothing of any other row. A device's stored document may carry pending writes,
or lag or lead the control, so no device derives from it: the deployment derives each unlisted
container from that row and carries it in a whole answer, which the device keeps as the document
moves (`answer_decides`).

**Assumed by the pass.** `.free` runs on no item that stands again. The product's `Free.step` tests
no such thing: it holds because the deployment puts no dropped `_id` again within a generation.
A device's take-back does (`Embedded.Nested.reput_differs`), and runs no pass. -/

namespace Embedded.Lazy

open Embedded.Nested (Address above)

/-- A char's key: its place in a first state, or its writer's counter. -/
inductive Key where
  | seed (off : Nat)
  | wrote (clock : Nat)
  deriving DecidableEq

structure Id where
  inc : Nat
  key : Key
  deriving DecidableEq

abbrev Chars := List (Id × Nat)

/-- The first state of a value: chunks of `B` chars numbered past the floor, keyed by offset. It
names no writer, tie or counter. -/
def born (B floor : Nat) (v : List Nat) : Chars :=
  v.mapIdx fun i c => (⟨floor + 1 + i / B, .seed (i % B)⟩, c)

/-- The containers of a row's value. -/
abbrev Value := List (Address × List Nat)

/-- The incarnations the largest container of a value takes. -/
def width (B : Nat) : Value → Nat
  | [] => 1
  | e :: v => max (e.2.length / B + 1) (width B v)

structure Field where
  floor : Nat
  /-- The control's `next`: what the following generation takes as its floor. -/
  top : Nat
  /-- The value this generation started from; no side stores it. -/
  gen : Address → Option (List Nat)
  row : Address → Option (List Nat)
  written : Address → Option Chars
  minted : List Nat

def Field.start (B floor : Nat) (minted : List Nat) (v : Value) : Field :=
  ⟨floor, floor + width B v, fun a => v.lookup a, fun a => v.lookup a, fun _ => none, minted⟩

/-- What every side reads, the deployment, a device and a chunk answer's reader alike. -/
def Field.read (B : Nat) (s : Field) (a : Address) : Option Chars :=
  (s.row a).map fun v => (s.written a).getD (born B s.floor v)

def Field.lay (s : Field) (a : Address) (l : Chars) : Field :=
  { s with
    written := fun b => if b = a then some l else s.written b
    row := fun b => if b = a then some (l.map Prod.snd) else s.row b }

inductive Op where
  | edit (a : Address) (i c : Nat)
  | delete (a : Address) (i : Nat)
  /-- A pending record's delete of an id it was keyed against. -/
  | unkey (a : Address) (d : Id)
  | drop (a : Address)
  /-- A record puts an item, new or dropped before: its containers are written. -/
  | put (a : Address) (v : List Nat)
  /-- The pass over a dropped container. As `Embedded.Nested.put_between`, it runs on none that
  stands again. -/
  | free (a : Address)
  /-- A plain write of the row. -/
  | reseed (v : Value)

def Field.writes (B : Nat) (s : Field) (a : Address) (f : Chars → Chars) : Field :=
  match s.read B a with
  | some l => s.lay a (f l)
  | none => s

def fresh (floor clock : Nat) (v : List Nat) : Chars :=
  v.mapIdx fun i c => (⟨floor + 1, .wrote (clock + i)⟩, c)

def Field.step (B : Nat) (s : Field) : Op → Field
  | .edit a i c =>
    { s.writes B a (·.insertIdx i (⟨s.floor + 1, .wrote s.minted.length⟩, c)) with
      minted := s.minted ++ [c] }
  | .delete a i => s.writes B a (·.eraseIdx i)
  | .unkey a d => s.writes B a (·.filter (·.1 ≠ d))
  | .drop a => { s with row := fun b => if above a b then none else s.row b }
  | .put a v =>
    match s.row a with
    | some _ => s
    | none => { s.lay a (fresh s.floor s.minted.length v) with minted := s.minted ++ v }
  | .free a =>
    match s.row a with
    | some _ => s
    | none => { s with written := fun b => if b = a then none else s.written b }
  | .reseed v => Field.start B s.top s.minted v

/-! ## Unwritten is as written at the generation's start

The eager field writes every container when a generation starts, as a device may and as today's
deployment does. -/

def Field.eagerStart (B floor : Nat) (minted : List Nat) (v : Value) : Field :=
  { Field.start B floor minted v with written := fun a => (v.lookup a).map (born B floor) }

def Field.eagerStep (B : Nat) (s : Field) : Op → Field
  | .reseed v => Field.eagerStart B s.top s.minted v
  | o => s.step B o

structure Same (B : Nat) (s t : Field) : Prop where
  floor : s.floor = t.floor
  top : s.top = t.top
  row : s.row = t.row
  minted : s.minted = t.minted
  read : ∀ a, s.read B a = t.read B a

theorem read_lay (B : Nat) (s : Field) (a b : Address) (l : Chars) :
    (s.lay a l).read B b = if b = a then some l else s.read B b := by
  by_cases h : b = a <;> simp [Field.lay, Field.read, h]

theorem same_lay {B : Nat} {s t : Field} (h : Same B s t) (a : Address) (l : Chars) :
    Same B (s.lay a l) (t.lay a l) :=
  ⟨h.floor, h.top, by simp [Field.lay, h.row], h.minted, fun b => by simp [read_lay, h.read]⟩

theorem same_writes {B : Nat} {s t : Field} (h : Same B s t) (a : Address) (f : Chars → Chars) :
    Same B (s.writes B a f) (t.writes B a f) := by
  simp only [Field.writes, h.read a]
  split
  · exact same_lay h a _
  · exact h

theorem same_minted {B : Nat} {s t : Field} (h : Same B s t) (m : List Nat) :
    Same B { s with minted := m } { t with minted := m } :=
  ⟨h.floor, h.top, h.row, rfl, h.read⟩

theorem read_free (B : Nat) (s : Field) (a b : Address) :
    (s.step B (.free a)).read B b = s.read B b := by
  simp only [Field.step]
  split
  · rfl
  · next gone =>
    by_cases h : b = a
    · simp [Field.read, h, gone]
    · simp [Field.read, h]

theorem same_step {B : Nat} {s t : Field} (h : Same B s t) (o : Op) :
    Same B (s.step B o) (t.eagerStep B o) := by
  cases o with
  | edit a i c =>
    have := same_minted (same_writes h a (·.insertIdx i (⟨s.floor + 1, .wrote s.minted.length⟩, c)))
      (s.minted ++ [c])
    simpa [Field.step, Field.eagerStep, h.floor, h.minted] using this
  | delete a i => exact same_writes h a _
  | unkey a d => exact same_writes h a _
  | drop a =>
    refine ⟨h.floor, h.top, by simp [Field.step, Field.eagerStep, h.row], h.minted, fun b => ?_⟩
    have r := h.read b
    simp only [Field.read] at r
    simp only [Field.step, Field.eagerStep, Field.read, ← h.row]
    by_cases k : above a b = true
    · simp [k]
    · simpa [k, ← h.row] using r
  | put a v =>
    simp only [Field.step, Field.eagerStep, ← h.row]
    split
    · exact h
    · rw [← h.floor, ← h.minted]
      exact same_minted (same_lay h a _) _
  | free a =>
    refine ⟨?_, ?_, ?_, ?_, fun b => ?_⟩
    case _ => simp only [Field.step, Field.eagerStep, ← h.row]; split <;> exact h.floor
    case _ => simp only [Field.step, Field.eagerStep, ← h.row]; split <;> exact h.top
    case _ => simp only [Field.step, Field.eagerStep, ← h.row]; split <;> first | exact h.row | rfl
    case _ => simp only [Field.step, Field.eagerStep, ← h.row]; split <;> exact h.minted
    case _ =>
      show (s.step B (.free a)).read B b = (t.step B (.free a)).read B b
      rw [read_free, read_free]; exact h.read b
  | reseed v =>
    simp only [Field.step, Field.eagerStep, ← h.top, ← h.minted]
    refine ⟨rfl, rfl, rfl, rfl, fun a => ?_⟩
    simp only [Field.read, Field.eagerStart, Field.start]
    cases v.lookup a <;> simp

/-- **Ids and chars agree on every side, whenever a container is written**: a field that writes on
first edit reads as one that wrote everything at each generation's start, after any history. -/
theorem lazy_is_eager (B floor : Nat) (minted : List Nat) (v : Value) (ops : List Op) :
    Same B (ops.foldl (Field.step B) (Field.start B floor minted v))
      (ops.foldl (Field.eagerStep B) (Field.eagerStart B floor minted v)) := by
  have start : Same B (Field.start B floor minted v) (Field.eagerStart B floor minted v) := by
    refine ⟨rfl, rfl, rfl, rfl, fun a => ?_⟩
    simp only [Field.read, Field.eagerStart, Field.start]
    cases v.lookup a <;> simp
  have all : ∀ (ops : List Op) (s t : Field), Same B s t →
      Same B (ops.foldl (Field.step B) s) (ops.foldl (Field.eagerStep B) t) := by
    intro ops
    induction ops with
    | nil => exact fun _ _ h => h
    | cons o ops ih => exact fun _ _ h => ih _ _ (same_step h o)
  exact all ops _ _ start

/-! ## No id names two chars -/

def Shows (B : Nat) (s : Field) (a : Address) (d : Id) (c : Nat) : Prop :=
  ∃ l, s.read B a = some l ∧ (d, c) ∈ l

/-- Every char any side has read, at any step. -/
inductive Run (B : Nat) : Field → (Address → Id → Nat → Prop) → Prop where
  | start (v : Value) : Run B (Field.start B 0 [] v) (Shows B (Field.start B 0 [] v))
  | step : Run B s seen → (o : Op) →
      Run B (s.step B o) (fun a d c => seen a d c ∨ Shows B (s.step B o) a d c)

/-- What an id once read may name, in the generation `s` is in. -/
def Ok (B : Nat) (s : Field) (a : Address) (d : Id) (c : Nat) : Prop :=
  d.inc ≤ s.top ∧
    match d.key with
    | .wrote k => s.minted[k]? = some c
    | .seed off =>
      d.inc ≤ s.floor ∨
        ∃ v, s.gen a = some v ∧ off < B ∧ v[(d.inc - s.floor - 1) * B + off]? = some c

/-- And what one read now is: none of an earlier generation's places. -/
def Live (B : Nat) (s : Field) (a : Address) (d : Id) (c : Nat) : Prop :=
  Ok B s a d c ∧ s.floor < d.inc

theorem agree {B : Nat} {s : Field} {a : Address} {d : Id} {c c' : Nat}
    (l : Live B s a d c) (o : Ok B s a d c') : c = c' := by
  obtain ⟨⟨_, x⟩, f⟩ := l
  obtain ⟨_, y⟩ := o
  cases k : d.key with
  | wrote n =>
    simp only [k] at x y
    exact Option.some.inj (x.symm.trans y)
  | seed off =>
    simp only [k] at x y
    have no : ¬d.inc ≤ s.floor := Nat.not_le.mpr f
    obtain ⟨v, g, _, e⟩ := x.resolve_left no
    obtain ⟨w, g', _, e'⟩ := y.resolve_left no
    cases Option.some.inj (g.symm.trans g')
    exact Option.some.inj (e.symm.trans e')

theorem lookup_width (B : Nat) {v : Value} {a : Address} {w : List Nat} (h : v.lookup a = some w) :
    w.length / B + 1 ≤ width B v := by
  induction v with
  | nil => simp at h
  | cons e v ih =>
    obtain ⟨b, x⟩ := e
    simp only [List.lookup_cons] at h
    simp only [width]
    split at h
    · cases h; exact Nat.le_max_left _ _
    · exact Nat.le_trans (ih h) (Nat.le_max_right _ _)

theorem width_pos (B : Nat) (v : Value) : 0 < width B v := by
  cases v with
  | nil => simp [width]
  | cons e v => exact Nat.lt_of_lt_of_le (Nat.succ_pos _) (Nat.le_max_left _ _)

theorem born_live {B : Nat} (b : 0 < B) (floor : Nat) (m : List Nat) (v : Value) {a : Address}
    {d : Id} {c : Nat} (h : Shows B (Field.start B floor m v) a d c) :
    Live B (Field.start B floor m v) a d c := by
  obtain ⟨l, r, mem⟩ := h
  simp only [Field.read, Field.start, Option.map_eq_some_iff, Option.getD_none] at r
  obtain ⟨w, g, rfl⟩ := r
  simp only [born, List.mem_mapIdx] at mem
  obtain ⟨i, hi, e⟩ := mem
  simp only [Prod.mk.injEq] at e
  obtain ⟨rfl, rfl⟩ := e
  have fits := lookup_width B g
  have le : i / B ≤ w.length / B := Nat.div_le_div_right (Nat.le_of_lt hi)
  refine ⟨⟨?_, ?_⟩, ?_⟩
  · show floor + 1 + i / B ≤ floor + width B v
    rw [Nat.add_assoc, Nat.add_comm 1]
    exact Nat.add_le_add_left (Nat.le_trans (Nat.add_le_add_right le 1) fits) floor
  · refine Or.inr ⟨w, g, Nat.mod_lt _ b, ?_⟩
    have idx : (floor + 1 + i / B - floor - 1) * B + i % B = i := by
      have : floor + 1 + i / B - floor - 1 = i / B := by
        rw [Nat.sub_sub, Nat.add_sub_cancel_left]
      rw [this, Nat.mul_comm]
      exact Nat.div_add_mod i B
    show w[(floor + 1 + i / B - floor - 1) * B + i % B]? = some w[i]
    rw [idx]
    exact List.getElem?_eq_getElem hi
  · show floor < floor + 1 + i / B
    exact Nat.lt_of_lt_of_le (Nat.lt_succ_self floor) (Nat.le_add_right _ _)

/-- A step but a re-seed keeps the generation, appends what it mints and shows nothing but what was
shown or minted: no step derives a container again. -/
structure Kept (B : Nat) (s t : Field) : Prop where
  floor : t.floor = s.floor
  top : t.top = s.top
  gen : t.gen = s.gen
  minted : ∃ m, t.minted = s.minted ++ m
  shows : ∀ a d c, Shows B t a d c →
    Shows B s a d c ∨ (d.inc = s.floor + 1 ∧ ∃ k, d.key = .wrote k ∧ t.minted[k]? = some c)

theorem ok_kept {B : Nat} {s t : Field} (k : Kept B s t) {a : Address} {d : Id} {c : Nat}
    (o : Ok B s a d c) : Ok B t a d c := by
  obtain ⟨le, x⟩ := o
  obtain ⟨m, e⟩ := k.minted
  refine ⟨k.top ▸ le, ?_⟩
  cases h : d.key with
  | wrote n =>
    simp only [h] at x ⊢
    have : n < s.minted.length := by
      obtain ⟨lt, _⟩ := List.getElem?_eq_some_iff.mp x
      exact lt
    rw [e, List.getElem?_append_left this]; exact x
  | seed off =>
    simp only [h] at x ⊢
    rw [k.floor, k.gen]; exact x

theorem shows_writes {B : Nat} {s : Field} {a b : Address} {f : Chars → Chars} {d : Id} {c : Nat}
    (h : Shows B (s.writes B a f) b d c) :
    Shows B s b d c ∨ ∃ l, s.read B a = some l ∧ (d, c) ∈ f l := by
  simp only [Field.writes] at h
  cases r : s.read B a with
  | none => simp only [r] at h; exact .inl h
  | some l =>
    simp only [r] at h
    obtain ⟨l', r', m⟩ := h
    rw [read_lay] at r'
    split at r'
    · cases r'; exact .inr ⟨l, rfl, m⟩
    · exact .inl ⟨l', r', m⟩

theorem writes_fields (B : Nat) (s : Field) (a : Address) (f : Chars → Chars) :
    (s.writes B a f).floor = s.floor ∧ (s.writes B a f).top = s.top ∧
      (s.writes B a f).gen = s.gen ∧ (s.writes B a f).minted = s.minted := by
  simp only [Field.writes]
  split <;> simp [Field.lay]

theorem kept_removing {B : Nat} (s : Field) (a : Address) (f : Chars → Chars)
    (sub : ∀ l x, x ∈ f l → x ∈ l) : Kept B s (s.writes B a f) := by
  obtain ⟨x, y, z, w⟩ := writes_fields B s a f
  refine ⟨x, y, z, ⟨[], by simp [w]⟩, fun b d c h => .inl ?_⟩
  rcases shows_writes h with h' | ⟨l, r, m⟩
  · exact h'
  · simp only [Field.writes, r] at h
    obtain ⟨l', r', m'⟩ := h
    rw [read_lay] at r'
    split at r'
    · next e => cases r'; subst e; exact ⟨l, r, sub _ _ m'⟩
    · exact ⟨l', r', m'⟩

theorem kept_step (B : Nat) (s : Field) (o : Op) (h : ∀ v, o ≠ .reseed v) :
    Kept B s (s.step B o) := by
  cases o with
  | edit a i c =>
    obtain ⟨x, y, z, _⟩ := writes_fields B s a
      (·.insertIdx i (⟨s.floor + 1, .wrote s.minted.length⟩, c))
    refine ⟨x, y, z, ⟨[c], rfl⟩, fun b d e sh => ?_⟩
    have sh : Shows B (s.writes B a (·.insertIdx i (⟨s.floor + 1, .wrote s.minted.length⟩, c))) b d e :=
      sh
    rcases shows_writes sh with old | ⟨l, r, m⟩
    · exact .inl old
    · by_cases le : i ≤ l.length
      · rcases (List.mem_insertIdx le).mp m with m | m
        · cases m
          exact .inr ⟨rfl, _, rfl, by simp [Field.step]⟩
        · simp only [Field.writes, r] at sh
          obtain ⟨l', r', m'⟩ := sh
          rw [read_lay] at r'
          split at r'
          · next same => exact .inl ⟨l, same ▸ r, m⟩
          · exact .inl ⟨l', r', m'⟩
      · rw [List.insertIdx_of_length_lt (Nat.lt_of_not_le le)] at m
        simp only [Field.writes, r] at sh
        obtain ⟨l', r', m'⟩ := sh
        rw [read_lay] at r'
        split at r'
        · next same => exact .inl ⟨l, same ▸ r, m⟩
        · exact .inl ⟨l', r', m'⟩
  | delete a i => exact kept_removing s a _ fun _ _ => List.mem_of_mem_eraseIdx
  | unkey a d => exact kept_removing s a _ fun _ _ m => (List.mem_filter.mp m).1
  | drop a =>
    refine ⟨rfl, rfl, rfl, ⟨[], by simp [Field.step]⟩, fun b d c sh => .inl ?_⟩
    obtain ⟨l, r, m⟩ := sh
    refine ⟨l, ?_, m⟩
    simp only [Field.step, Field.read] at r ⊢
    by_cases k : above a b = true
    · simp [k] at r
    · simpa [k] using r
  | put a v =>
    cases g : s.row a with
    | some w =>
      have : s.step B (.put a v) = s := by simp [Field.step, g]
      rw [this]; exact ⟨rfl, rfl, rfl, ⟨[], by simp⟩, fun _ _ _ x => .inl x⟩
    | none =>
      have e : s.step B (.put a v) =
          { s.lay a (fresh s.floor s.minted.length v) with minted := s.minted ++ v } := by
        simp [Field.step, g]
      rw [e]
      refine ⟨rfl, rfl, rfl, ⟨v, rfl⟩, fun b d c sh => ?_⟩
      obtain ⟨l, r, m⟩ := sh
      have r : (s.lay a (fresh s.floor s.minted.length v)).read B b = some l := r
      rw [read_lay] at r
      split at r
      · cases r
        simp only [fresh, List.mem_mapIdx] at m
        obtain ⟨i, hi, m⟩ := m
        simp only [Prod.mk.injEq] at m
        obtain ⟨rfl, rfl⟩ := m
        refine .inr ⟨rfl, _, rfl, ?_⟩
        show (s.minted ++ v)[s.minted.length + i]? = some v[i]
        rw [List.getElem?_append_right (by omega)]
        simp [hi]
      · exact .inl ⟨l, r, m⟩
  | free a =>
    have same : (s.step B (.free a)).floor = s.floor ∧ (s.step B (.free a)).top = s.top ∧
        (s.step B (.free a)).gen = s.gen ∧ (s.step B (.free a)).minted = s.minted := by
      simp only [Field.step]; split <;> simp
    refine ⟨same.1, same.2.1, same.2.2.1, ⟨[], by simp [same.2.2.2]⟩, fun b d c sh => .inl ?_⟩
    obtain ⟨l, r, m⟩ := sh
    exact ⟨l, read_free B s a b ▸ r, m⟩
  | reseed v => exact absurd rfl (h v)

structure Sound (B : Nat) (s : Field) (seen : Address → Id → Nat → Prop) : Prop where
  room : s.floor < s.top
  ok : ∀ a d c, seen a d c → Ok B s a d c
  live : ∀ a d c, Shows B s a d c → Live B s a d c ∧ seen a d c
  one : ∀ a d c c', seen a d c → seen a d c' → c = c'

theorem sound_more {B : Nat} {s : Field} {seen : Address → Id → Nat → Prop}
    (room : s.floor < s.top) (ok : ∀ a d c, seen a d c → Ok B s a d c)
    (live : ∀ a d c, Shows B s a d c → Live B s a d c)
    (one : ∀ a d c c', seen a d c → seen a d c' → c = c') :
    Sound B s (fun a d c => seen a d c ∨ Shows B s a d c) := by
  refine ⟨room, fun a d c h => ?_, fun a d c h => ⟨live a d c h, .inr h⟩, fun a d c c' x y => ?_⟩
  · rcases h with h | h
    · exact ok a d c h
    · exact (live a d c h).1
  · rcases x with x | x <;> rcases y with y | y
    · exact one a d c c' x y
    · exact (agree (live a d c' y) (ok a d c x)).symm
    · exact agree (live a d c x) (ok a d c' y)
    · exact agree (live a d c x) (live a d c' y).1

theorem run_sound {B : Nat} (b : 0 < B) {s : Field} {seen : Address → Id → Nat → Prop}
    (r : Run B s seen) : Sound B s seen := by
  induction r with
  | start v =>
    refine ⟨?_, fun a d c h => (born_live b 0 [] v h).1, fun a d c h => ⟨born_live b 0 [] v h, h⟩,
      fun a d c c' x y => agree (born_live b 0 [] v x) (born_live b 0 [] v y).1⟩
    have := width_pos B v
    show 0 < 0 + width B v
    omega
  | @step s seen _ o ih =>
    by_cases h : ∃ v, o = .reseed v
    · obtain ⟨v, rfl⟩ := h
      have w := width_pos B v
      refine sound_more (seen := seen) ?_ ?_ (fun a d c h => born_live b _ _ v h) ih.one
      · show s.top < s.top + width B v
        omega
      · intro a d c x
        obtain ⟨le, y⟩ := ih.ok a d c x
        refine ⟨Nat.le_trans le (Nat.le_add_right _ _), ?_⟩
        cases k : d.key with
        | wrote n =>
          simp only [k] at y ⊢
          exact y
        | seed off => exact .inl le
    · have k := kept_step B s o (fun v e => h ⟨v, e⟩)
      have room : (s.step B o).floor < (s.step B o).top := by
        rw [k.floor, k.top]; exact ih.room
      refine sound_more room (fun a d c x => ok_kept k (ih.ok a d c x)) (fun a d c x => ?_) ih.one
      rcases k.shows a d c x with old | ⟨inc, n, key, said⟩
      · have := (ih.live a d c old).1
        exact ⟨ok_kept k this.1, k.floor ▸ this.2⟩
      · refine ⟨⟨?_, ?_⟩, ?_⟩
        · have := ih.room; rw [k.top]; omega
        · simpa only [key] using said
        · rw [k.floor]; omega

/-- **No id of a container names two chars**, across every edit, drop, put, pass and re-seed. -/
theorem one_name {B : Nat} (b : 0 < B) {s : Field} {seen : Address → Id → Nat → Prop}
    (r : Run B s seen) {a : Address} {d : Id} {c c' : Nat} (x : seen a d c) (y : seen a d c') :
    c = c' :=
  (run_sound b r).one a d c c' x y

/-- **No id read before a re-seed is read after it**: the floor passes every incarnation an
unwritten container took. -/
theorem reseed_apart {B : Nat} (b : 0 < B) {s : Field} {seen : Address → Id → Nat → Prop}
    (r : Run B s seen) {a x : Address} {d : Id} {c c' : Nat} (was : seen a d c) (v : Value) :
    ¬Shows B (s.step B (.reseed v)) x d c' := by
  intro h
  have le := ((run_sound b r).ok a d c was).1
  exact absurd (born_live b _ _ v h).2 (Nat.not_lt.mpr le)

/-- So a pending record keyed before it takes out nothing of the new generation. -/
theorem pending_across {B : Nat} (b : 0 < B) {s : Field} {seen : Address → Id → Nat → Prop}
    (r : Run B s seen) {a x : Address} {d : Id} {c : Nat} (was : seen a d c) (v : Value)
    {l : Chars} (h : (s.step B (.reseed v)).read B x = some l) :
    l.filter (·.1 ≠ d) = l := by
  rw [List.filter_eq_self]
  intro y m
  have : y.1 ≠ d := fun e => reseed_apart b r was v (x := x) (c' := y.2) ⟨l, h, e ▸ m⟩
  simpa using this

/-! ## No write is lost -/

theorem write_lands (B : Nat) (s : Field) {a : Address} {l : Chars} (h : s.read B a = some l)
    (i c : Nat) :
    (s.step B (.edit a i c)).read B a
        = some (l.insertIdx i (⟨s.floor + 1, .wrote s.minted.length⟩, c)) ∧
      ∀ b, b ≠ a → (s.step B (.edit a i c)).read B b = s.read B b ∧
        (s.step B (.edit a i c)).written b = s.written b := by
  have at_ : ∀ b, (s.step B (.edit a i c)).read B b
      = (s.lay a (l.insertIdx i (⟨s.floor + 1, .wrote s.minted.length⟩, c))).read B b := by
    intro b; simp only [Field.step, Field.writes, h]; rfl
  refine ⟨by simp [at_, read_lay], fun b k => ⟨by simp [at_, read_lay, k], ?_⟩⟩
  simp [Field.step, Field.writes, h, Field.lay, k]

/-- A write to a dropped item's container lays nothing, written or not. -/
theorem dropped_stays (B : Nat) (s : Field) (a : Address) (gone : s.row a = none)
    (f : Chars → Chars) : s.writes B a f = s := by
  simp [Field.writes, Field.read, gone]

/-! ## Cost and disclosure -/

/-- **A generation starts writing no container**, however many the value holds. -/
theorem start_writes_none (B floor : Nat) (m : List Nat) (v : Value) (a : Address) :
    (Field.start B floor m v).written a = none := rfl

/-- **An unwritten container is a function of the floor and the value its reader was handed**: no
history, writer or other value enters it. -/
theorem unwritten_derived (B : Nat) (s : Field) (a : Address) (h : s.written a = none) :
    s.read B a = (s.row a).map (born B s.floor) := by
  simp [Field.read, h]

/-- So a device lands an answer as the floor, the listed containers and the row, whatever it held. -/
theorem answer_decides (B : Nat) (s t : Field) (a : Address) (f : s.floor = t.floor)
    (w : s.written a = t.written a) (r : s.row a = t.row a) : s.read B a = t.read B a := by
  simp [Field.read, f, w, r]

/-- The incarnations an unlisted container holds, which a landing asks of a pending row. -/
theorem unwritten_holds {B : Nat} (s : Field) {a : Address} {v : List Nat} (g : s.row a = some v)
    (h : s.written a = none) {d : Id} {c : Nat} (x : Shows B s a d c) :
    s.floor < d.inc ∧ d.inc ≤ s.floor + v.length / B + 1 := by
  obtain ⟨l, r, m⟩ := x
  simp only [Field.read, g, h, Option.map_some, Option.getD_none, Option.some.injEq] at r
  subst r
  simp only [born, List.mem_mapIdx] at m
  obtain ⟨i, hi, e⟩ := m
  simp only [Prod.mk.injEq] at e
  obtain ⟨rfl, rfl⟩ := e
  have : i / B ≤ v.length / B := Nat.div_le_div_right (Nat.le_of_lt hi)
  exact ⟨Nat.lt_of_lt_of_le (Nat.lt_succ_self _) (Nat.le_add_right _ _),
    by
      show s.floor + 1 + i / B ≤ s.floor + v.length / B + 1
      rw [Nat.add_right_comm]
      exact Nat.add_le_add_right (Nat.add_le_add_left this _) 1⟩

/-! ## What a naive version does -/

/-- A put that leaves the container unwritten: the item comes back with other text. -/
def Field.putBare (s : Field) (a : Address) (v : List Nat) : Field :=
  { s with row := fun b => if b = a then some v else s.row b }

/-- **A put-back left unwritten gives the dropped text's ids to the new text.** -/
theorem put_back_reuses :
    let s := Field.start 4 0 [] [([0], [7])]
    let t := (s.step 4 (.drop [0])).putBare [0] [9]
    s.read 4 [0] = some [(⟨1, .seed 0⟩, 7)] ∧ t.read 4 [0] = some [(⟨1, .seed 0⟩, 9)] := by
  decide

/-- **A counter shared across containers gives two sides different ids**: the device numbers the
second after the first, a deployment writing only the second does not. -/
theorem shared_counter_differs :
    (Embedded.Nested.named 0 [1, 1])[1]? ≠ (Embedded.Nested.named 0 [1])[0]? := by decide

/-- **Numbered without the floor, a record keyed before a re-seed takes out a char of the new
value.** -/
theorem unfloored_reuses :
    (born 4 0 [7]).map Prod.fst = (born 4 0 [9]).map Prod.fst := by decide

/-- **A floor that counts one incarnation for an unwritten container of two is met**: chunks of one
char, the next generation numbering from 1. -/
theorem short_floor_reuses :
    (⟨2, .seed 0⟩, 8) ∈ born 1 0 [7, 8] ∧ (⟨2, .seed 0⟩, 9) ∈ born 1 1 [9] := by decide

end Embedded.Lazy
