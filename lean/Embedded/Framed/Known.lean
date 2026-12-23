import Embedded.Framed

/-!
# What a nested call on the deployment knows of its callers' reads

The model of `docs/spec/runtime/meta.yaml, Nested` on the deployment. `State` holds two sets of index
ranges, those plain Convex would have read (`scanned`) and those the transaction did (`read`). A
function on the deployment holds neither. Convex tells it only how many ranges the transaction has
read, so it sees by how many an act of its own moved that.

For a range of one of the application's indexes that is enough (`range_counts`): only the application
reads those, so the two sets agree there (`charged`), and Convex's own merging counts for both.

A row read by its id is in one set and not the other in two cases. The application asked for a row
the function already held, from the record's snapshot or from another index, so the transaction never
read it (`asked`). Or Embedded read a row's lineage by its id and the application never did
(`silent`). Those rows alone cross, down with a call and back with its answer or its throw, which
forgets no range (`State.back`). For every other row what Convex counts is right.

A call that was handed a limit counts each act as it makes it. So it reads in the transaction, once,
each row its handler asks for by its id, as plain Convex does, and the model of the push already
charges it that read (`fetch`, `rowPatch`). A call handed none counts nothing and reads as before.

`counted` puts them together: each act counts what plain Convex would. `without` is why the rows
must cross.

Not covered: a range over a table's index by id, which plain Convex would join to the rows read there.
-/

namespace Embedded.Framed.Known

/-- The indexes read one point at a time, by id: a table's rows and the modules. -/
def pointed (x : Span) : Bool := x.index < 2

/-- Whether a point was read. -/
def hit (spans : List Span) (x : Span) : Bool := spans.any x.meets

/-- Every range of a pointed index is one point. -/
def Points (spans : List Span) : Prop := ∀ x ∈ spans, pointed x = true → x.low = x.high

/-- The ranges both sets must agree on: the application's own indexes, and Convex's of jobs. -/
def shared (spans : List Span) : List Span := spans.filter (!pointed ·)

theorem same_index {a b : Span} (meets : a.meets b = true) : a.index = b.index := by
  simp only [Span.meets, Bool.and_eq_true, beq_iff_eq] at meets; exact meets.1.1

theorem merge_length (spans : List Span) (x : Span) :
    (merge spans x).length + (spans.filter x.meets).length = spans.length + 1 := by
  simp only [merge, List.length_cons]
  induction spans with
  | nil => rfl
  | cons y rest ih => cases h : x.meets y <;> simp [h] <;> omega

/-- The ranges one meets are of its own index, so they are the same in two sets that agree there. -/
theorem met_shared (spans : List Span) (x : Span) (own : pointed x = false) :
    spans.filter x.meets = (shared spans).filter x.meets := by
  simp only [shared, List.filter_filter]
  apply List.filter_congr
  intro y _
  cases h : x.meets y
  · rfl
  · have := same_index h
    simp only [pointed] at own ⊢; rw [← this]; simp [own]

/-- A range of the application's index adds to what plain Convex would have read what it adds to what
the transaction did. -/
theorem range_counts {scanned read : List Span} (agree : shared scanned = shared read) (x : Span)
    (own : pointed x = false) :
    (merge scanned x).length + read.length = (merge read x).length + scanned.length := by
  have a := merge_length scanned x
  have b := merge_length read x
  rw [met_shared _ x own] at a b
  rw [agree] at a
  omega

theorem shared_range (spans : List Span) (x : Span) (own : pointed x = false) :
    shared (merge spans x) = merge (shared spans) x := by
  have head : pointed ⟨x.index, (spans.filter x.meets).foldl (min · ·.low) x.low,
      (spans.filter x.meets).foldl (max · ·.high) x.high⟩ = false := own
  simp only [merge]
  rw [← met_shared spans x own]
  simp only [shared, List.filter_cons, head, Bool.not_false, ite_true, List.filter_filter]
  congr 1
  exact List.filter_congr fun y _ => Bool.and_comm ..

theorem shared_point (spans : List Span) (x : Span) (own : pointed x = true) :
    shared (merge spans x) = shared spans := by
  have head : pointed ⟨x.index, (spans.filter x.meets).foldl (min · ·.low) x.low,
      (spans.filter x.meets).foldl (max · ·.high) x.high⟩ = true := own
  simp only [merge, shared, List.filter_cons, head, Bool.not_true, Bool.false_eq_true, ite_false,
    List.filter_filter]
  apply List.filter_congr
  intro y _
  cases h : x.meets y
  · simp
  · have := same_index h
    have : pointed y = true := by simp only [pointed] at own ⊢; rw [← this]; exact own
    simp [this]

/-- Two points that meet are one. -/
theorem point_eq {x y : Span} (px : x.low = x.high) (py : y.low = y.high)
    (meets : x.meets y = true) : x = y := by
  have i := same_index meets
  simp only [Span.meets, Bool.and_eq_true, decide_eq_true_eq] at meets
  cases x; cases y; simp_all; omega

theorem self_meets (x : Span) (px : x.low = x.high) : x.meets x = true := by
  simp [Span.meets, px]

theorem fold_same (f : Nat → Span → Nat) (x : Span) (n : Nat) (same : f n x = n) :
    ∀ met : List Span, (∀ y ∈ met, y = x) → met.foldl f n = n := by
  intro met
  induction met with
  | nil => intro; rfl
  | cons y rest ih =>
    intro all
    rw [List.foldl_cons, all y List.mem_cons_self, same]
    exact ih fun z mem => all z (List.mem_cons_of_mem _ mem)

/-- A point joins only itself. -/
theorem merge_point {spans : List Span} (points : Points spans) (x : Span) (own : pointed x = true)
    (px : x.low = x.high) : merge spans x = x :: spans.filter (!x.meets ·) := by
  have all : ∀ y ∈ spans.filter x.meets, y = x := by
    intro y mem
    obtain ⟨mem, meets⟩ := List.mem_filter.mp mem
    have : pointed y = true := by simp only [pointed] at own ⊢; rw [← same_index meets]; exact own
    exact (point_eq px (points y mem this) meets).symm
  simp only [merge]
  rw [fold_same (min · ·.low) x x.low (by simp) _ all,
    fold_same (max · ·.high) x x.high (by simp) _ all]

theorem points_point {spans : List Span} (points : Points spans) (x : Span)
    (own : pointed x = true) (px : x.low = x.high) : Points (merge spans x) := by
  rw [merge_point points x own px]
  intro y mem py
  rcases List.mem_cons.mp mem with rfl | mem
  · exact px
  · exact points y (List.mem_filter.mp mem).1 py

theorem points_range {spans : List Span} (points : Points spans) (x : Span)
    (own : pointed x = false) : Points (merge spans x) := by
  intro y mem py
  rcases List.mem_cons.mp mem with rfl | mem
  · exact absurd py (by simp only [pointed] at own ⊢; simp [own])
  · exact points y (List.mem_filter.mp mem).1 py

/-- A set of ranges as Convex keeps one. -/
structure Ranges (spans : List Span) : Prop where
  points : Points spans
  apart : spans.Nodup
  fair : ∀ x ∈ spans, x.low ≤ x.high

/-- A point adds one range where it was not read, and none where it was. -/
theorem point_counts {spans : List Span} (set : Ranges spans) (x : Span) (own : pointed x = true)
    (px : x.low = x.high) :
    (merge spans x).length = spans.length + if hit spans x then 0 else 1 := by
  have len := merge_length spans x
  have all : ∀ y ∈ spans.filter x.meets, y = x := by
    intro y mem
    obtain ⟨mem, meets⟩ := List.mem_filter.mp mem
    have : pointed y = true := by simp only [pointed] at own ⊢; rw [← same_index meets]; exact own
    exact (point_eq px (set.points y mem this) meets).symm
  have nodup := set.apart.filter x.meets
  cases there : hit spans x with
  | true =>
    obtain ⟨y, mem, meets⟩ := List.any_eq_true.mp there
    have mem := List.mem_filter.mpr ⟨mem, meets⟩
    have one : (spans.filter x.meets).length = 1 := by
      match h : spans.filter x.meets with
      | [] => rw [h] at mem; exact absurd mem List.not_mem_nil
      | [_] => rfl
      | a :: b :: rest =>
        rw [h] at nodup all
        have a' := all a List.mem_cons_self
        have b' := all b (List.mem_cons_of_mem _ List.mem_cons_self)
        subst a'; subst b'
        exact absurd List.mem_cons_self (List.nodup_cons.mp nodup).1
    simp only [ite_true]; omega
  | false =>
    have none : spans.filter x.meets = [] := List.filter_eq_nil_iff.mpr fun y mem meets => by
      rw [List.any_eq_true.mpr ⟨y, mem, meets⟩ |> (show hit spans x = true from ·)] at there
      exact absurd there (by decide)
    rw [none, List.length_nil] at len
    simp only [Bool.false_eq_true, ite_false]; omega

/-- No range is there twice. -/
theorem merge_nodup {spans : List Span} (apart : spans.Nodup) (x : Span)
    (fair : ∀ y ∈ spans, y.low ≤ y.high) (px : x.low ≤ x.high) : (merge spans x).Nodup := by
  refine List.nodup_cons.mpr ⟨fun mem => ?_, apart.filter _⟩
  obtain ⟨mem, free⟩ := List.mem_filter.mp mem
  have low : ∀ (met : List Span) (n : Nat), met.foldl (min · ·.low) n ≤ n := by
    intro met; induction met with
    | nil => intro n; exact Nat.le_refl n
    | cons y rest ih => intro n; exact Nat.le_trans (ih _) (Nat.min_le_left ..)
  have high : ∀ (met : List Span) (n : Nat), n ≤ met.foldl (max · ·.high) n := by
    intro met; induction met with
    | nil => intro n; exact Nat.le_refl n
    | cons y rest ih => intro n; exact Nat.le_trans (Nat.le_max_left ..) (ih _)
  have l := low (spans.filter x.meets) x.low
  have h := high (spans.filter x.meets) x.high
  have := fair _ mem
  simp only [Span.meets, Bool.not_eq_true', Bool.and_eq_false_iff, beq_eq_false_iff_ne,
    decide_eq_false_iff_not, ne_eq, not_true_eq_false, false_or] at free
  omega

theorem fold_low (met : List Span) : ∀ n : Nat, met.foldl (min · ·.low) n ≤ n := by
  induction met with
  | nil => intro n; exact Nat.le_refl n
  | cons y rest ih => intro n; exact Nat.le_trans (ih _) (Nat.min_le_left ..)

theorem fold_high (met : List Span) : ∀ n : Nat, n ≤ met.foldl (max · ·.high) n := by
  induction met with
  | nil => intro n; exact Nat.le_refl n
  | cons y rest ih => intro n; exact Nat.le_trans (Nat.le_max_left ..) (ih _)

theorem merge_ranges {spans : List Span} (set : Ranges spans) (x : Span) (fair : x.low ≤ x.high)
    (point : pointed x = true → x.low = x.high) : Ranges (merge spans x) where
  points := by
    cases own : pointed x
    · exact points_range set.points x own
    · exact points_point set.points x own (point own)
  apart := merge_nodup set.apart x set.fair fair
  fair := by
    intro y mem
    rcases List.mem_cons.mp mem with rfl | mem
    · exact Nat.le_trans (fold_low _ _) (Nat.le_trans fair (fold_high _ _))
    · exact set.fair y (List.mem_filter.mp mem).1

theorem hit_point {spans : List Span} (set : Ranges spans) (x y : Span)
    (own : pointed x = true) (px : x.low = x.high) (py : y.low = y.high) :
    hit (merge spans x) y = true ↔ y = x ∨ hit spans y = true := by
  rw [merge_point set.points x own px]
  simp only [hit, List.any_cons, Bool.or_eq_true, List.any_eq_true, List.mem_filter,
    Bool.not_eq_true']
  constructor
  · rintro (meets | ⟨z, ⟨mem, _⟩, meets⟩)
    · exact .inl (point_eq py px meets)
    · exact .inr ⟨z, mem, meets⟩
  · rintro (rfl | ⟨z, mem, meets⟩)
    · exact .inl (self_meets _ py)
    · by_cases same : x.meets z = true
      · left
        have pz : z.low = z.high :=
          set.points z mem (by simp only [pointed] at own ⊢; rw [← same_index same]; exact own)
        rw [point_eq px pz same]; exact meets
      · exact .inr ⟨z, ⟨mem, by simpa using same⟩, meets⟩

theorem hit_range (spans : List Span) (x y : Span) (own : pointed x = false)
    (py : pointed y = true) : hit (merge spans x) y = hit spans y := by
  have off : ∀ z : Span, z.index = x.index → y.meets z = false := by
    intro z i
    cases h : y.meets z
    · rfl
    · have := same_index h
      simp only [pointed] at own py
      rw [this, i] at py; rw [py] at own; exact absurd own (by decide)
  have head : y.meets ⟨x.index, (spans.filter x.meets).foldl (min · ·.low) x.low,
      (spans.filter x.meets).foldl (max · ·.high) x.high⟩ = false := off _ rfl
  simp only [hit, merge, List.any_cons, head, Bool.false_or, List.any_filter]
  clear head
  induction spans with
  | nil => rfl
  | cons z rest ih =>
    simp only [List.any_cons, ih]
    cases h : x.meets z
    · simp
    · simp [off z (same_index h).symm]

/-- Which of the two sets a row is in, where it is in one alone. A row asked stays so named after the
transaction read it too, for the application still asked for it. -/
inductive Side where
  | asked | silent
deriving DecidableEq, Repr

/-- The rows that cross, newest first, each by its id. -/
abbrev Rows := List (Span × Side)

/-- What one act reads. A row a function asks for by its id a second time is no act: it counts nothing
and tells nothing (`again`). -/
inductive Reads where
  /-- A row the application asks for by its id, and whether the transaction reads it. -/
  | point (x : Span) (transacted : Bool)
  /-- A row Embedded reads by its id for itself. -/
  | silent (x : Span)
  /-- A range of one of the application's indexes, or of Convex's jobs. -/
  | range (x : Span)

/-- The acts covered: a point is a point of an index read so, and a range is of any other. -/
def Reads.fair : Reads → Prop
  | .point x _ | .silent x => pointed x = true ∧ x.low = x.high
  | .range x => pointed x = false ∧ x.low ≤ x.high

def Reads.scans (scanned : List Span) : Reads → List Span
  | .point x _ | .range x => merge scanned x
  | .silent _ => scanned

def Reads.reads (read : List Span) : Reads → List Span
  | .point x true | .silent x | .range x => merge read x
  | .point _ false => read

def Reads.span : Reads → Span
  | .point x _ | .silent x | .range x => x

/-- By how many ranges Convex's count moved. -/
def Reads.moved (read : List Span) (a : Reads) : Int := (a.reads read).length - read.length

/-- What a function will tell after an act, of what it was told, what it would have told and what
Convex's count moved by. A row asked for is told where it was silent, or the transaction did not read
it; one Embedded read, where the transaction had not. One the transaction reads after it was asked
for, as a seat's write reads it, is in both sets, and is told no more unless the caller told it. -/
def Reads.tells (told own : Rows) (moved : Int) : Reads → Rows
  | .point x transacted =>
    if (own ++ told).lookup x = some .silent || !transacted then (x, .asked) :: own else own
  | .silent x =>
    if (own ++ told).lookup x = none then if moved = 1 then (x, .silent) :: own else own
    else if own.lookup x = some .asked && told.lookup x = none then own.filter (·.1 != x)
    else own
  | .range _ => own

/-- What a call handed a limit counts for an act. -/
def Reads.counts (known : Rows) (moved : Int) : Reads → Int
  | .point x _ =>
    match known.lookup x with
    | some .asked => 0
    | some .silent => 1
    | none => moved
  | .silent _ => 0
  | .range _ => moved

/-- What holds of a function on the deployment at any time. -/
structure Kept (known : Rows) (scanned read : List Span) : Prop where
  scans : Ranges scanned
  reads : Ranges read
  agree : shared scanned = shared read
  knows : ∀ x, pointed x = true → x.low = x.high →
    match known.lookup x with
    | some .asked => hit scanned x = true
    | some .silent => hit read x = true ∧ hit scanned x = false
    | none => hit scanned x = hit read x

theorem lookup_cons (known : Rows) (x y : Span) (side : Side) :
    List.lookup y ((x, side) :: known) = if y = x then some side else known.lookup y := by
  simp only [List.lookup]
  by_cases h : y = x
  · simp [h]
  · have : (y == x) = false := by simpa using h
    simp [this, h]

theorem moved_point {read : List Span} (set : Ranges read) (x : Span) (own : pointed x = true)
    (px : x.low = x.high) :
    (Reads.silent x).moved read = if hit read x then 0 else 1 := by
  simp only [Reads.moved, Reads.reads, point_counts set x own px]; split <;> omega

theorem lookup_append (own told : Rows) (x : Span) :
    (own ++ told).lookup x = (own.lookup x).or (told.lookup x) := by
  induction own with
  | nil => simp
  | cons first rest ih =>
    obtain ⟨y, side⟩ := first
    rw [List.cons_append, lookup_cons, lookup_cons, ih]; split <;> simp

theorem lookup_dropped (own : Rows) (x y : Span) :
    (own.filter (·.1 != x)).lookup y = if y = x then none else own.lookup y := by
  induction own with
  | nil => simp
  | cons first rest ih =>
    obtain ⟨z, side⟩ := first
    by_cases h : z = x
    · subst h
      have : List.filter (·.1 != z) ((z, side) :: rest) = rest.filter (·.1 != z) := by simp
      rw [this, ih, lookup_cons]; split <;> simp_all
    · have : List.filter (·.1 != x) ((z, side) :: rest) = (z, side) :: rest.filter (·.1 != x) := by
        simp [h]
      rw [this, lookup_cons, lookup_cons, ih]
      by_cases i : y = z
      · subst i; simp [h]
      · simp [i]

/-- An act keeps what the function knows right. -/
theorem keeps {told own : Rows} {scanned read : List Span} (kept : Kept (own ++ told) scanned read)
    (a : Reads) (fair : a.fair) :
    Kept (a.tells told own (a.moved read) ++ told) (a.scans scanned) (a.reads read) := by
  cases a with
  | range x =>
    obtain ⟨pt, px⟩ := fair
    have not : pointed x = true → x.low = x.high := by rw [pt]; exact nofun
    refine ⟨merge_ranges kept.scans x px not, merge_ranges kept.reads x px not, ?_, ?_⟩
    · simp only [Reads.scans, Reads.reads, shared_range _ x pt, kept.agree]
    · intro y oy py
      have := kept.knows y oy py
      simpa only [Reads.scans, Reads.reads, Reads.tells, hit_range _ x y pt oy] using this
  | point x transacted =>
    obtain ⟨pt, px⟩ := fair
    have scans := merge_ranges kept.scans x (by omega) fun _ => px
    refine ⟨scans, ?_, ?_, ?_⟩
    · cases transacted
      · exact kept.reads
      · exact merge_ranges kept.reads x (by omega) fun _ => px
    · cases transacted <;> simp only [Reads.scans, Reads.reads, shared_point _ x pt, kept.agree]
    · intro y oy py
      have was := kept.knows y oy py
      have a := hit_point kept.scans x y pt px py
      have b := hit_point kept.reads x y pt px py
      by_cases same : y = x
      · subst same
        have a : hit (merge scanned y) y = true := a.mpr (.inl rfl)
        have b : hit (merge read y) y = true := b.mpr (.inl rfl)
        simp only [Reads.scans, Reads.tells]
        by_cases new : ((own ++ told).lookup y = some .silent || !transacted) = true
        · rw [ite_eq_left new, List.cons_append, lookup_cons, ite_eq_left rfl]; exact a
        · rw [ite_eq_right new]
          cases transacted
          · simp at new
          · cases l : (own ++ told).lookup y with
            | none => simp only [Reads.reads, a, b]
            | some side =>
              cases side
              · exact a
              · simp [l] at new
      · have a : hit (merge scanned x) y = hit scanned y := by
          rw [Bool.eq_iff_iff, a]; simp [same]
        have b : hit (merge read x) y = hit read y := by
          rw [Bool.eq_iff_iff, b]; simp [same]
        have c : hit ((Reads.point x transacted).reads read) y = hit read y := by
          cases transacted
          · rfl
          · exact b
        simp only [Reads.scans, Reads.tells, a, c]
        by_cases new : ((own ++ told).lookup x = some .silent || !transacted) = true
        · rw [ite_eq_left new, List.cons_append, lookup_cons, ite_eq_right same]; exact was
        · rw [ite_eq_right new]; exact was
  | silent x =>
    obtain ⟨pt, px⟩ := fair
    refine ⟨kept.scans, merge_ranges kept.reads x (by omega) fun _ => px, ?_, ?_⟩
    · simp only [Reads.scans, Reads.reads, shared_point _ x pt, kept.agree]
    · intro y oy py
      have was := kept.knows y oy py
      have b := hit_point kept.reads x y pt px py
      rw [moved_point kept.reads x pt px]
      by_cases same : y = x
      · subst same
        have b : hit (merge read y) y = true := b.mpr (.inl rfl)
        simp only [Reads.scans, Reads.reads, Reads.tells, b]
        cases l : (own ++ told).lookup y with
        | none =>
          simp only [l] at was
          cases h : hit read y
          · simp [was, h]
          · simp [was, h, l]
        | some side =>
          simp only [l] at was
          simp only [reduceCtorEq, ite_false]
          by_cases drop : (own.lookup y = some .asked && told.lookup y = none) = true
          · rw [ite_eq_left drop, lookup_append, lookup_dropped, ite_eq_left rfl]
            simp only [Bool.and_eq_true, decide_eq_true_eq] at drop
            rw [lookup_append, drop.1] at l
            simp only [Option.some_or, Option.some.injEq] at l
            subst l
            simp only [drop.2, Option.or_none]; exact was
          · rw [ite_eq_right drop, l]; cases side
            · exact was
            · exact ⟨trivial, was.2⟩
      · have b : hit (merge read x) y = hit read y := by
          rw [Bool.eq_iff_iff, b]; simp [same]
        simp only [Reads.scans, Reads.reads, Reads.tells, b]
        have dropped : (own.filter (·.1 != x) ++ told).lookup y = (own ++ told).lookup y := by
          rw [lookup_append, lookup_dropped, ite_eq_right same, lookup_append]
        have put : ((x, Side.silent) :: own ++ told).lookup y = (own ++ told).lookup y := by
          rw [List.cons_append, lookup_cons, ite_eq_right same]
        have all : ∀ (a b c : Prop) [Decidable a] [Decidable b] [Decidable c],
            ((if a then if b then (x, Side.silent) :: own else own
              else if c then own.filter (·.1 != x) else own) ++ told).lookup y =
              (own ++ told).lookup y := by
          intro a b c _ _ _
          by_cases a <;> by_cases b <;> by_cases c <;> simp only [*, ite_true, ite_false]
        rw [all]; exact was

/-- An act of a call handed a limit counts what plain Convex would: a row it asks for the transaction
reads, or the call knows it was asked. -/
theorem counted {known : Rows} {scanned read : List Span} (kept : Kept known scanned read)
    (a : Reads) (fair : a.fair)
    (reads : ∀ x, a = .point x false → known.lookup x = some .asked) :
    ((a.scans scanned).length : Int) - scanned.length = a.counts known (a.moved read) := by
  cases a with
  | silent x => simp [Reads.scans, Reads.counts]
  | range x =>
    have := range_counts kept.agree x fair.1
    simp only [Reads.scans, Reads.reads, Reads.counts, Reads.moved]; omega
  | point x transacted =>
    obtain ⟨own, px⟩ := fair
    have a := point_counts kept.scans x own px
    have b := point_counts kept.reads x own px
    have was := kept.knows x own px
    simp only [Reads.scans, Reads.counts, a]
    cases l : known.lookup x with
    | some side => cases side <;> simp only [l] at was <;> simp [was] <;> omega
    | none =>
      cases transacted
      · exact absurd (reads x rfl) (by simp [l])
      · simp only [l] at was
        simp only [Reads.moved, Reads.reads, b, was]; split <;> simp <;> omega

theorem again {scanned : List Span} (set : Ranges scanned) (x : Span) (own : pointed x = true)
    (px : x.low = x.high) :
    (merge (merge scanned x) x).length = (merge scanned x).length := by
  rw [point_counts (merge_ranges set x (by omega) fun _ => px) x own px,
    ite_eq_left ((hit_point set x x own px px).mpr (.inl rfl))]; rfl

/-- What acts leave: what they tell, and the two sets. A call is told what its caller knows, and what
it tells, with its answer or its throw, its caller puts before its own. -/
def after (told own : Rows) (scanned read : List Span) : List Reads → Rows × List Span × List Span
  | [] => (own, scanned, read)
  | a :: rest => after told (a.tells told own (a.moved read)) (a.scans scanned) (a.reads read) rest

theorem all_kept (told : Rows) (acts : List Reads) : ∀ {own : Rows} {scanned read : List Span},
    Kept (own ++ told) scanned read → (∀ a ∈ acts, a.fair) →
      let t := after told own scanned read acts
      Kept (t.1 ++ told) t.2.1 t.2.2 := by
  induction acts with
  | nil => intro _ _ _ kept _; exact kept
  | cons a rest ih =>
    intro _ _ _ kept fair
    exact ih (keeps kept a (fair a List.mem_cons_self)) fun b mem => fair b (List.mem_cons_of_mem _ mem)

/-- So a caller knows right once it put what a call told before its own. -/
theorem returned {told own : Rows} {scanned read : List Span} (kept : Kept (own ++ told) scanned read)
    (acts : List Reads) (fair : ∀ a ∈ acts, a.fair) :
    let t := after (own ++ told) [] scanned read acts
    Kept ((t.1 ++ own) ++ told) t.2.1 t.2.2 := by
  have := all_kept (own ++ told) acts (own := []) kept fair
  simpa only [List.append_assoc] using this

/-- An act tells at most one row more. -/
theorem few (told : Rows) (acts : List Reads) : ∀ (own : Rows) (scanned read : List Span),
    (after told own scanned read acts).1.length ≤ own.length + acts.length := by
  induction acts with
  | nil => intros; exact Nat.le_refl _
  | cons a rest ih =>
    intro own scanned read
    have next := ih (a.tells told own (a.moved read)) (a.scans scanned) (a.reads read)
    have one : (a.tells told own (a.moved read)).length ≤ own.length + 1 := by
      have := fun x => List.length_filter_le (fun e : Span × Side => e.1 != x) own
      cases a with
      | range x => exact Nat.le_succ _
      | point x _ =>
        simp only [Reads.tells]; split
        · exact Nat.le_refl _
        · exact Nat.le_succ _
      | silent x =>
        have := this x
        simp only [Reads.tells]
        (repeat' split) <;> (try simp only [List.length_cons]) <;> omega
    simp only [after, List.length_cons]; omega

/-- And a function none told tells none of the rows its handler asked for and the transaction then
read. -/
theorem quiet (acts : List Reads) : ∀ (scanned read : List Span),
    (∀ a ∈ acts, (∃ x, a = .point x true) ∨ ∃ x, a = .range x) →
      (after [] [] scanned read acts).1 = [] := by
  induction acts with
  | nil => intros; rfl
  | cons a rest ih =>
    intro scanned read plain
    have next := ih (a.scans scanned) (a.reads read) fun b mem => plain b (List.mem_cons_of_mem _ mem)
    rcases plain a List.mem_cons_self with ⟨x, rfl⟩ | ⟨x, rfl⟩ <;> exact next

/-- Nor one it asked for that a seat then wrote. -/
theorem seated (x : Span) (scanned read : List Span) :
    (after [] [] scanned read [.point x false, .silent x]).1 = [] := by
  simp [after, Reads.tells]

/-- A run starts so. -/
theorem first : Kept [] [] [] :=
  ⟨⟨nofun, .nil, nofun⟩, ⟨nofun, .nil, nofun⟩, rfl, fun _ _ _ => rfl⟩

/-- Why the rows cross. Measured on a local Convex backend: a caller patches row 1 to what it holds,
and a call it hands a limit then reads it, which plain Convex counts none for. The transaction read
it first in the call, so Convex's count moves by 1, and only the row handed says otherwise. A row
whose lineage Embedded read is the other way round. -/
theorem without :
    let patched := after [] [] [] [] [.point (.row 1) false]
    let named := after [] [] [] [] [.silent (.row 1)]
    let get := Reads.point (.row 1) true
    (get.counts patched.1 (get.moved patched.2.2) = 0 ∧ get.counts [] (get.moved patched.2.2) = 1) ∧
      get.counts named.1 (get.moved named.2.2) = 1 ∧ get.counts [] (get.moved named.2.2) = 0 := by
  decide

/-- What each act of a handler scans that is no row or module, the transaction reads, and it reads
nothing else there. So the acts of a handler are those above. -/
theorem charged (callers : List Facts) (s : State) (o : Op) :
    ∀ c ∈ o.charges callers s, shared c.scans = shared c.reads := by
  have read : ∀ row, shared (rowRead callers s row).reads = [] := fun _ => rfl
  have fetched : ∀ row, ∀ c ∈ fetch callers s row, c.scans = [] ∧ shared c.reads = [] := by
    intro row c mem
    simp only [fetch, rowRead] at mem
    (repeat' split at mem) <;> simp only [List.mem_singleton, List.not_mem_nil] at mem <;>
      subst mem <;> exact ⟨rfl, rfl⟩
  have asked : ∀ row cs, (∀ c ∈ cs, c.scans = [] ∧ shared c.reads = []) →
      ∀ c ∈ rowAsked row cs, shared c.scans = shared c.reads := by
    intro row cs all c mem
    simp only [rowAsked, List.mem_cons] at mem
    rcases mem with rfl | mem
    · cases cs with
      | nil => rfl
      | cons first rest => exact (all first List.mem_cons_self).2.symm
    · have := all c (List.mem_of_mem_tail mem); rw [this.1, this.2]; rfl
  have spent : ∀ (all : List Amount) (t : Amount),
      ∀ c ∈ spends t all, shared c.scans = shared c.reads := by
    intro all
    induction all with
    | nil => intro _ _ mem; exact absurd mem List.not_mem_nil
    | cons a rest ih =>
      intro t c mem
      simp only [spends] at mem
      split at mem <;> rcases List.mem_cons.mp mem with rfl | mem <;>
        first | rfl | exact ih _ c mem
  intro c mem
  cases o with
  | spend all => exact spent all _ c mem
  | scan span => simp only [Op.charges, List.mem_singleton] at mem; subst mem; rfl
  | get row =>
    refine asked row _ ?_ c mem
    intro c mem
    split at mem
    · exact absurd mem List.not_mem_nil
    · rw [List.mem_singleton.mp mem]; exact ⟨rfl, read row⟩
  | insert | sit | fence =>
    simp only [Op.charges] at mem
    (repeat' split at mem) <;> simp only [List.mem_singleton, List.not_mem_nil] at mem <;>
      subst mem <;> rfl
  | place row | hold row =>
    simp only [Op.charges, List.mem_append, List.mem_singleton] at mem
    rcases mem with mem | rfl
    · exact asked row _ (fetched row) c mem
    · rfl
  | patch row =>
    simp only [Op.charges, rowPatch, List.mem_append, List.mem_cons, List.not_mem_nil,
      or_false] at mem
    rcases mem with mem | rfl | rfl | rfl
    · exact asked row _ (fetched row) c mem
    all_goals rfl

end Embedded.Framed.Known
