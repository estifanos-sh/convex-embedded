import Embedded.Framed

/-!
# What a function on the deployment counts for itself

The model of `docs/spec/runtime/meta.yaml, Nested` on the deployment. `State` holds two sets of index
ranges, those plain Convex would have read (`scanned`) and those the transaction did (`read`). A
function on the deployment holds neither. Convex tells it only how many ranges the transaction has
read, so it sees by how many an act of its own moved that, and each function adds up its own acts.

For a range of one of the application's indexes that is enough (`range_counts`): only the application
reads those, so the two sets agree there, and Convex's own merging counts for both. A row the
application asks for by its id the transaction reads at the ask, or before the next call starts where
the record has it on its snapshot, so no row is asked for that a call's transaction has not read
(`known`). The code that reads a row for its lineage names it as it does, and leaves it out
(`Act.name`).

A handler starts acts together, and two acts whose counts of Convex's fall between each other's count
the same read twice (`Turns.beside`). So in a function handed a limit, or in a call that was, every read
of the transaction takes the function's turn, a lineage read and the limit check too, and the acts count
as if made one after another (`Turns.turned`, `Turns.allows`).

One count is left short. A row one function only named, another then asks for: Convex's count does not
move, where plain Convex's would. So a call may use one more range than it was handed for each row
another function of the transaction only named and it, or a call of its own, then gets (`lenient`),
and never one less. No list of rows crosses to say so. It takes the transaction past no limit of
Convex's (`lent`): that range was read and counted when the row was named, and the whole transaction
is held to all it read, whatever any call was handed.

The module of a call or a schedule is not counted so, for the deployment runs a function in its
transport's module, and a schedule reads the function's own: which modules the transaction loaded each
call is told (`packages/embedded/src/component/loaded.ts`).

Not covered: a range over a table's index by id, which plain Convex would join to the rows read there.
-/

namespace Embedded.Framed.Known

/-- The indexes read one point at a time, by id: a table's rows and the modules, a call's and a
schedule's. -/
def pointed (x : Span) : Bool := x.index < 3

/-- Whether a point was read. -/
def hit (spans : List Span) (x : Span) : Bool := spans.any x.meets

/-- Every range of a pointed index is one point. -/
def Points (spans : List Span) : Prop := ∀ x ∈ spans, pointed x = true → x.low = x.high

/-- The ranges both sets must agree on: those of the application's own indexes. -/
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

theorem foldl_low_le (met : List Span) : ∀ (n : Nat) (z : Span), z ∈ met →
    met.foldl (min · ·.low) n ≤ z.low := by
  induction met with
  | nil => intro _ _ mem; exact absurd mem List.not_mem_nil
  | cons y rest ih =>
    intro n z mem
    rcases List.mem_cons.mp mem with rfl | mem
    · exact Nat.le_trans (fold_low rest _) (Nat.min_le_right ..)
    · exact ih _ z mem

theorem foldl_high_ge (met : List Span) : ∀ (n : Nat) (z : Span), z ∈ met →
    z.high ≤ met.foldl (max · ·.high) n := by
  induction met with
  | nil => intro _ _ mem; exact absurd mem List.not_mem_nil
  | cons y rest ih =>
    intro n z mem
    rcases List.mem_cons.mp mem with rfl | mem
    · exact Nat.le_trans (Nat.le_max_right ..) (fold_high rest _)
    · exact ih _ z mem

/-! ## The count -/

/-- What an act of function `by_` reads. -/
inductive Act where
  /-- A row the application asks for by its id, read in the transaction unless it already was. -/
  | ask (x : Span) (by_ : Nat)
  /-- A row Embedded reads by its id for itself. -/
  | name (x : Span) (by_ : Nat)
  /-- A range of one of the application's indexes. -/
  | range (x : Span) (by_ : Nat)

def Act.fair : Act → Prop
  | .ask x _ | .name x _ => pointed x = true ∧ x.low = x.high
  | .range x _ => pointed x = false ∧ x.low ≤ x.high

def Act.span : Act → Span
  | .ask x _ | .name x _ | .range x _ => x

def Act.by_ : Act → Nat
  | .ask _ f | .name _ f | .range _ f => f

/-- The two sets, what the functions counted together, and the rows each read first, for itself, and
has not been asked for since. A function looks only at its own. -/
structure Count where
  scanned : List Span := []
  read : List Span := []
  tally : Int := 0
  named : List (Span × Nat) := []

/-- By how many Convex's count moves. -/
def Count.moved (c : Count) (x : Span) : Int := (merge c.read x).length - c.read.length

/-- What a function adds for an act: what Convex's count moved by, nothing for a row it reads for
itself, and one for such a row asked of it for the first time. A range that joins others may leave
fewer. -/
def Count.adds (c : Count) : Act → Int
  | .ask x f => if c.named.contains (x, f) then 1 else c.moved x
  | .name _ _ => 0
  | .range x _ => c.moved x

def Count.after (c : Count) (a : Act) : Count where
  scanned := match a with
    | .name _ _ => c.scanned
    | a => merge c.scanned a.span
  read := merge c.read a.span
  tally := c.tally + c.adds a
  named := match a with
    | .ask x f => c.named.filter (· != (x, f))
    | .name x f => if hit c.read x then c.named else (x, f) :: c.named
    | .range _ _ => c.named

/-- The rows asked for that no function counted: another only named each. -/
def Count.short (c : Count) : Nat := (c.named.filter fun n => hit c.scanned n.1).length

/-- What holds of the two sets. -/
structure Sets (scanned read : List Span) : Prop where
  scans : Ranges scanned
  reads : Ranges read
  agree : shared scanned = shared read
  /-- No row was asked for that the transaction did not read. -/
  asked : ∀ x, pointed x = true → x.low = x.high → hit scanned x = true → hit read x = true

structure Kept (c : Count) : Prop extends Sets c.scanned c.read where
  points : ∀ n ∈ c.named, pointed n.1 = true ∧ n.1.low = n.1.high ∧ hit c.read n.1 = true
  /-- The one function whose read was a row's first. -/
  once : (c.named.map (·.1)).Nodup
  /-- A row read that no function was asked for, one named. -/
  told : ∀ x, pointed x = true → x.low = x.high → hit c.read x = true → hit c.scanned x = false →
    ∃ f, (x, f) ∈ c.named

theorem hit_more {spans : List Span} {x y : Span} (h : hit spans y = true) :
    hit (merge spans x) y = true := by
  obtain ⟨z, mem, meets⟩ := List.any_eq_true.mp h
  by_cases joined : x.meets z = true
  · refine List.any_eq_true.mpr ⟨_, List.mem_cons_self, ?_⟩
    have i := same_index joined
    have low := foldl_low_le (spans.filter x.meets) x.low z (List.mem_filter.mpr ⟨mem, joined⟩)
    have high := foldl_high_ge (spans.filter x.meets) x.high z (List.mem_filter.mpr ⟨mem, joined⟩)
    simp only [Span.meets, Bool.and_eq_true, beq_iff_eq, decide_eq_true_eq] at meets ⊢
    exact ⟨⟨meets.1.1.trans i.symm, Nat.le_trans meets.1.2 high⟩, Nat.le_trans low meets.2⟩
  · exact List.any_eq_true.mpr
      ⟨z, List.mem_cons_of_mem _ (List.mem_filter.mpr ⟨mem, by simpa using joined⟩), meets⟩

/-- An act of a point keeps the sets, whether plain Convex reads it too or not. -/
theorem Sets.point {scanned read : List Span} (sets : Sets scanned read) (x : Span)
    (own : pointed x = true) (px : x.low = x.high) (plain : Bool) :
    Sets (if plain then merge scanned x else scanned) (merge read x) where
  scans := by
    cases plain
    · exact sets.scans
    · exact merge_ranges sets.scans x (by omega) fun _ => px
  reads := merge_ranges sets.reads x (by omega) fun _ => px
  agree := by cases plain <;> simp [shared_point _ x own, sets.agree]
  asked := by
    intro y oy py h
    cases plain
    · exact hit_more (sets.asked y oy py h)
    · rcases (hit_point sets.scans x y own px py).mp h with rfl | h
      · exact (hit_point sets.reads y y own px py).mpr (.inl rfl)
      · exact hit_more (sets.asked y oy py h)

theorem Sets.range {scanned read : List Span} (sets : Sets scanned read) (x : Span)
    (own : pointed x = false) (fair : x.low ≤ x.high) : Sets (merge scanned x) (merge read x) where
  scans := merge_ranges sets.scans x fair (by rw [own]; exact nofun)
  reads := merge_ranges sets.reads x fair (by rw [own]; exact nofun)
  agree := by rw [shared_range _ x own, shared_range _ x own, sets.agree]
  asked := by
    intro y oy py
    rw [hit_range _ x y own oy, hit_range _ x y own oy]; exact sets.asked y oy py

theorem moved_one {read : List Span} (set : Ranges read) (x : Span) (own : pointed x = true)
    (px : x.low = x.high) :
    ((merge read x).length : Int) - read.length = if hit read x then 0 else 1 := by
  rw [point_counts set x own px]; split <;> omega

/-- An act keeps what holds. -/
theorem keeps {c : Count} (kept : Kept c) (a : Act) (fair : a.fair) : Kept (c.after a) := by
  cases a with
  | range x f =>
    refine { kept.toSets.range x fair.1 fair.2 with points := ?_, once := kept.once, told := ?_ }
    · intro n mem
      obtain ⟨own, px, h⟩ := kept.points n mem
      exact ⟨own, px, hit_more h⟩
    · intro y oy py
      simp only [Count.after, Act.span, hit_range _ x y fair.1 oy]; exact kept.told y oy py
  | ask x f =>
    refine { kept.toSets.point x fair.1 fair.2 true with points := ?_, once := ?_, told := ?_ }
    · intro n mem
      obtain ⟨own, px, h⟩ := kept.points n (List.mem_filter.mp mem).1
      exact ⟨own, px, hit_more h⟩
    · exact kept.once.sublist (List.filter_sublist.map _)
    · intro y oy py read unasked
      change hit (merge c.scanned x) y = false at unasked
      have apart : y ≠ x := by
        rintro rfl
        rw [show hit (merge c.scanned y) y = true from
          (hit_point kept.scans y y fair.1 fair.2 fair.2).mpr (.inl rfl)] at unasked
        exact absurd unasked (by decide)
      have was : hit c.scanned y = false := by
        cases h : hit c.scanned y
        · rfl
        · rw [show hit (merge c.scanned x) y = true from hit_more h] at unasked; exact unasked
      have read := ((hit_point kept.reads x y fair.1 fair.2 py).mp read).resolve_left apart
      obtain ⟨g, mem⟩ := kept.told y oy py read was
      exact ⟨g, List.mem_filter.mpr ⟨mem, by simp [apart]⟩⟩
  | name x f =>
    refine { kept.toSets.point x fair.1 fair.2 false with points := ?_, once := ?_, told := ?_ }
    · intro n mem
      by_cases h : hit c.read x = true
      · simp only [Count.after, h, ite_true] at mem
        obtain ⟨own, px, h⟩ := kept.points n mem
        exact ⟨own, px, hit_more h⟩
      · simp only [Count.after, h, ite_false, Bool.false_eq_true] at mem
        rcases List.mem_cons.mp mem with rfl | mem
        · exact ⟨fair.1, fair.2,
            (hit_point kept.reads x x fair.1 fair.2 fair.2).mpr (.inl rfl)⟩
        · obtain ⟨own, px, h⟩ := kept.points n mem
          exact ⟨own, px, hit_more h⟩
    · by_cases h : hit c.read x = true
      · simpa only [Count.after, h, ite_true] using kept.once
      · simp only [Count.after, h, ite_false, Bool.false_eq_true, List.map_cons]
        refine List.nodup_cons.mpr ⟨fun mem => ?_, kept.once⟩
        obtain ⟨n, mem, same⟩ := List.mem_map.mp mem
        exact h (same ▸ (kept.points n mem).2.2)
    · intro y oy py read unasked
      by_cases h : hit c.read x = true
      · simp only [Count.after, h, ite_true]
        refine kept.told y oy py ?_ unasked
        rcases (hit_point kept.reads x y fair.1 fair.2 py).mp read with rfl | read
        · exact h
        · exact read
      · simp only [Count.after, h, ite_false, Bool.false_eq_true]
        rcases (hit_point kept.reads x y fair.1 fair.2 py).mp read with rfl | read
        · exact ⟨f, List.mem_cons_self⟩
        · obtain ⟨g, mem⟩ := kept.told y oy py read unasked
          exact ⟨g, List.mem_cons_of_mem _ mem⟩

/-- A row the function reads first for itself is under no other name. -/
theorem lone {named : List (Span × Nat)} (once : (named.map (·.1)).Nodup) {x : Span} {f : Nat}
    (mem : (x, f) ∈ named) (p : Span → Bool) :
    (named.filter fun n => p n.1).length =
      ((named.filter (· != (x, f))).filter fun n => p n.1).length + if p x then 1 else 0 := by
  induction named with
  | nil => exact absurd mem List.not_mem_nil
  | cons n rest ih =>
    obtain ⟨out, once⟩ := List.nodup_cons.mp once
    rcases List.mem_cons.mp mem with rfl | mem
    · have none : rest.filter (· != (x, f)) = rest := List.filter_eq_self.mpr fun n mem => by
        have : n ≠ (x, f) := fun same => out (List.mem_map.mpr ⟨n, mem, by rw [same]⟩)
        simpa using this
      simp only [List.filter_cons, bne_self_eq_false, Bool.false_eq_true, ite_false, none]
      split <;> simp
    · have apart : n ≠ (x, f) := fun same => out (List.mem_map.mpr ⟨_, mem, by rw [same]⟩)
      have keep : (n != (x, f)) = true := by simpa using apart
      have := ih once mem
      simp only [List.filter_cons, keep, ite_true]
      split <;> simp_all <;> omega

theorem inj {named : List (Span × Nat)} (once : (named.map (·.1)).Nodup) {a b : Span × Nat}
    (ma : a ∈ named) (mb : b ∈ named) (same : a.1 = b.1) : a = b := by
  induction named with
  | nil => exact absurd ma List.not_mem_nil
  | cons n rest ih =>
    obtain ⟨out, once⟩ := List.nodup_cons.mp once
    have off : ∀ c ∈ rest, c.1 ≠ n.1 := fun c mem same =>
      out (List.mem_map.mpr ⟨c, mem, same⟩)
    rcases List.mem_cons.mp ma with ha | ha <;> rcases List.mem_cons.mp mb with hb | hb
    · rw [ha, hb]
    · exact absurd (by rw [← same, ha]) (off b hb)
    · exact absurd (by rw [same, hb]) (off a ha)
    · exact ih once ha hb

/-- Asking for a row makes short what others named it alone. -/
theorem asks_short {c : Count} (kept : Kept c) (x : Span) (own : pointed x = true)
    (px : x.low = x.high) (l : List (Span × Nat)) (sub : ∀ n ∈ l, n ∈ c.named)
    (free : hit c.scanned x = true ∨ ∀ n ∈ l, n.1 ≠ x) :
    (l.filter fun n => hit (merge c.scanned x) n.1).length =
      (l.filter fun n => hit c.scanned n.1).length := by
  congr 1
  apply List.filter_congr
  intro n mem
  obtain ⟨on, pn, _⟩ := kept.points n (sub n mem)
  rw [Bool.eq_iff_iff, hit_point kept.scans x n.1 own px pn]
  rcases free with h | h
  · exact ⟨fun | .inl same => same ▸ h | .inr h => h, .inr⟩
  · exact ⟨fun | .inl same => absurd same (h n mem) | .inr h => h, .inr⟩

/-- What the functions counted, and the rows short of it, are what plain Convex counts. -/
def Count.right (c : Count) : Prop := c.tally + c.short = (c.scanned.length : Int)

theorem counts {c : Count} (kept : Kept c) (right : c.right) (a : Act) (fair : a.fair) :
    (c.after a).right := by
  simp only [Count.right] at right ⊢
  cases a with
  | range x f =>
    have := range_counts kept.agree x fair.1
    have same : (c.after (.range x f)).short = c.short := by
      simp only [Count.short, Count.after, Act.span]
      congr 1
      exact List.filter_congr fun n mem => hit_range _ x n.1 fair.1 (kept.points n mem).1
    rw [same]
    simp only [Count.after, Count.adds, Count.moved, Act.span] at *
    omega
  | name x f =>
    obtain ⟨own, px⟩ := fair
    simp only [Count.after, Count.adds, Count.short, Int.add_zero]
    by_cases h : hit c.read x = true
    · simp only [h, ite_true]; exact right
    · have unasked : hit c.scanned x = false := by
        cases there : hit c.scanned x
        · rfl
        · exact absurd (kept.asked x own px there) h
      simp only [h, ite_false, Bool.false_eq_true, List.filter_cons, unasked]; exact right
  | ask x f =>
    obtain ⟨own, px⟩ := fair
    have plain := point_counts kept.scans x own px
    have moved := moved_one kept.reads x own px
    by_cases mine : (x, f) ∈ c.named
    · have read := (kept.points _ mine).2.2
      have was := lone kept.once mine (hit c.scanned)
      have none : ∀ n ∈ c.named.filter (· != (x, f)), n.1 ≠ x := by
        intro n mem same
        obtain ⟨mem, apart⟩ := List.mem_filter.mp mem
        exact absurd (inj kept.once mem mine same) (by simpa using apart)
      have still := asks_short kept x own px _ (fun n mem => (List.mem_filter.mp mem).1) (.inr none)
      have adds : c.adds (.ask x f) = 1 := by
        simp only [Count.adds, List.contains_iff_mem.mpr mine, ite_true]
      simp only [Count.short] at right
      simp only [Count.after, adds, Count.short, Act.span, plain, still]
      rw [was] at right
      by_cases asked : hit c.scanned x = true <;>
        simp only [asked, ite_true, ite_false, Bool.false_eq_true] at right ⊢ <;> omega
    · have same : c.named.filter (· != (x, f)) = c.named := List.filter_eq_self.mpr fun n mem => by
        have : n ≠ (x, f) := fun same => mine (same ▸ mem)
        simpa using this
      have adds : c.adds (.ask x f) = if hit c.read x then 0 else 1 := by
        have : c.named.contains (x, f) = false := by simpa using mine
        simp only [Count.adds, this, Bool.false_eq_true, ite_false, Count.moved, moved]
      simp only [Count.after, adds, Count.short, Act.span, plain, same]
      by_cases asked : hit c.scanned x = true
      · have still := asks_short kept x own px c.named (fun _ => id) (.inl asked)
        have read := kept.asked x own px asked
        simp only [Count.short] at right
        rw [still]; simp only [asked, read, ite_true]; omega
      · by_cases read : hit c.read x = true
        · /- Another function only named it: this one's count is one short. -/
          obtain ⟨g, other⟩ := kept.told x own px read (by simpa using asked)
          have was := lone kept.once other (hit c.scanned)
          have now := lone kept.once other (hit (merge c.scanned x))
          have none : ∀ n ∈ c.named.filter (· != (x, g)), n.1 ≠ x := by
            intro n mem same
            obtain ⟨mem, apart⟩ := List.mem_filter.mp mem
            exact absurd (inj kept.once mem other same) (by simpa using apart)
          have still := asks_short kept x own px _ (fun n mem => (List.mem_filter.mp mem).1)
            (.inr none)
          have there : hit (merge c.scanned x) x = true :=
            (hit_point kept.scans x x own px px).mpr (.inl rfl)
          simp only [Count.short] at right
          rw [now, still]; rw [was] at right
          simp only [asked, read, there, ite_true, ite_false, Bool.false_eq_true] at right ⊢; omega
        · have none : ∀ n ∈ c.named, n.1 ≠ x := fun n mem same =>
            read (same ▸ (kept.points n mem).2.2)
          have still := asks_short kept x own px c.named (fun _ => id) (.inr none)
          simp only [Count.short] at right
          rw [still]; simp only [asked, read, ite_false, Bool.false_eq_true]; omega

/-- A run starts so. -/
theorem first : Kept {} ∧ ({} : Count).right :=
  ⟨{ scans := ⟨nofun, .nil, nofun⟩, reads := ⟨nofun, .nil, nofun⟩, agree := rfl, asked := nofun
     points := nofun, once := .nil, told := nofun }, rfl⟩

def Count.run (c : Count) (acts : List Act) : Count := acts.foldl .after c

theorem runs (acts : List Act) : ∀ {c : Count}, Kept c → c.right → (∀ a ∈ acts, a.fair) →
    Kept (c.run acts) ∧ (c.run acts).right := by
  induction acts with
  | nil => intro _ kept right _; exact ⟨kept, right⟩
  | cons a rest ih =>
    intro _ kept right fair
    have one := fair a List.mem_cons_self
    exact ih (keeps kept a one) (counts kept right a one) fun b mem =>
      fair b (List.mem_cons_of_mem _ mem)

/-- A row short stays short until the function that named it asks for it. -/
theorem stays (acts : List Act) : ∀ {c : Count} (l : List (Span × Nat)),
    (∀ n ∈ l, n ∈ c.named ∧ hit c.scanned n.1 = true) → (∀ a ∈ acts, ∀ n ∈ l, a.by_ ≠ n.2) →
      ∀ n ∈ l, n ∈ (c.run acts).named ∧ hit (c.run acts).scanned n.1 = true := by
  induction acts with
  | nil => intro _ _ held _; exact held
  | cons a rest ih =>
    intro c l held other
    refine ih (c := c.after a) l (fun n mem => ?_) fun b mem => other b (List.mem_cons_of_mem _ mem)
    obtain ⟨named, scanned⟩ := held n mem
    have apart := other a List.mem_cons_self n mem
    cases a with
    | range x f => exact ⟨named, hit_more scanned⟩
    | ask x f =>
      refine ⟨List.mem_filter.mpr ⟨named, ?_⟩, hit_more scanned⟩
      simp only [bne_iff_ne, ne_eq]; rintro rfl; exact apart rfl
    | name x f =>
      refine ⟨?_, scanned⟩
      simp only [Count.after]; split
      · exact named
      · exact List.mem_cons_of_mem _ named

theorem named_nodup {named : List (Span × Nat)} (once : (named.map (·.1)).Nodup) :
    named.Nodup := by
  induction named with
  | nil => exact .nil
  | cons n rest ih =>
    obtain ⟨out, once⟩ := List.nodup_cons.mp once
    exact List.nodup_cons.mpr ⟨fun mem => out (List.mem_map.mpr ⟨n, mem, rfl⟩), ih once⟩

/-- What a call handed a limit counts, with all it calls: never more than plain Convex counts, so it
refuses nothing plain Convex lets it do, and less by at most the rows of the transaction that were
only named and then asked for. The functions in it began with it, so none named a row before. -/
theorem lenient {c : Count} (kept : Kept c) (right : c.right) (acts : List Act)
    (fair : ∀ a ∈ acts, a.fair) (new : ∀ a ∈ acts, ∀ n ∈ c.named, a.by_ ≠ n.2) :
    let e := c.run acts
    let plain := (e.scanned.length : Int) - c.scanned.length
    e.tally - c.tally ≤ plain ∧ plain ≤ e.tally - c.tally + e.short := by
  obtain ⟨kept', right'⟩ := runs acts kept right fair
  have held := stays acts (c.named.filter fun n => hit c.scanned n.1)
    (fun n mem => List.mem_filter.mp mem)
    fun a mem n there => new a mem n (List.mem_filter.mp there).1
  have more : c.short ≤ (c.run acts).short := by
    exact List.Nodup.length_le_of_subset (List.Pairwise.filter _ (named_nodup kept.once))
      fun n mem => List.mem_filter.mpr (held n mem)
  simp only [Count.right] at right right'
  constructor <;> omega

/-- One range a row for the whole transaction, not one a call: from its first act to its last, what
all its functions counted is short of what plain Convex would have by the rows that were named and
then asked for, each once, however many calls ask for it. -/
theorem once_each (acts : List Act) (fair : ∀ a ∈ acts, a.fair) :
    let e := Count.run {} acts
    (e.scanned.length : Int) - e.tally = e.short ∧
      e.short ≤ e.named.length ∧ (e.named.map (·.1)).Nodup := by
  obtain ⟨kept, right⟩ := runs acts first.1 first.2 fair
  simp only [Count.right] at right
  exact ⟨by omega, List.length_filter_le .., kept.once⟩

/-- And one already asked for is short no more, whoever asks again. -/
theorem again {c : Count} (kept : Kept c) (x : Span) (f : Nat) (own : pointed x = true)
    (px : x.low = x.high) (asked : hit c.scanned x = true) : (c.after (.ask x f)).short ≤ c.short := by
  have still := asks_short kept x own px (c.named.filter (· != (x, f)))
    (fun n mem => (List.mem_filter.mp mem).1) (.inl asked)
  simp only [Count.short, Count.after, Act.span, still]
  exact (List.filter_sublist.filter _).length_le

/-- Where a function asks for no row another only named, it counts what plain Convex does. -/
theorem exact_ {c : Count} (kept : Kept c) (right : c.right) (a : Act) (fair : a.fair)
    (known : ∀ n ∈ c.named, a.span ≠ n.1) :
    c.adds a = ((c.after a).scanned.length : Int) - c.scanned.length := by
  have now := counts kept right a fair
  have same : (c.after a).short = c.short := by
    cases a with
    | range x f =>
      simp only [Count.short, Count.after, Act.span]
      congr 1
      exact List.filter_congr fun n mem => hit_range _ x n.1 fair.1 (kept.points n mem).1
    | ask x f =>
      have none : c.named.filter (· != (x, f)) = c.named := List.filter_eq_self.mpr fun n mem => by
        have : n ≠ (x, f) := fun same => known n mem (by rw [same]; rfl)
        simpa using this
      simp only [Count.short, Count.after, Act.span, none]
      exact asks_short kept x fair.1 fair.2 _ (fun _ => id) (.inr fun n mem => (known n mem).symm)
    | name x f =>
      have unasked (h : ¬ hit c.read x = true) : hit c.scanned x = false := by
        cases there : hit c.scanned x
        · rfl
        · exact absurd (kept.asked x fair.1 fair.2 there) h
      by_cases h : hit c.read x = true
      · simp only [Count.short, Count.after, h, ite_true]
      · simp only [Count.short, Count.after, h, ite_false, Bool.false_eq_true, List.filter_cons,
          unasked h]
  simp only [Count.right] at right now
  have tally : (c.after a).tally = c.tally + c.adds a := by cases a <;> rfl
  omega

/-- Measured on a local Convex backend, plain and through Embedded: a caller names row 1 and a call
handed no range then gets it. Plain Convex counts one and refuses it; Convex's count does not move,
so Embedded lets it. A second call that gets it gains nothing plain Convex would not give it, and so
it is for the caller, or a call after the one that named it. A row a function named itself it counts. -/
theorem named_then_got :
    let tally (acts : List Act) := (Count.run {} acts).tally
    let plain (acts : List Act) := (Count.run {} acts).scanned.length
    let row := Span.row 1
    let short (acts : List Act) := (plain acts : Int) - tally acts
    short [.name row 0, .ask row 1] = 1 ∧ short [.name row 0, .ask row 1, .ask row 2] = 1 ∧
      short [.name row 1, .ask row 0] = 1 ∧ short [.name row 1, .ask row 2] = 1 ∧
      short [.name row 0, .ask row 0] = 0 ∧ short [.name row 0, .ask row 1, .ask row 0] = 0 := by
  decide

/-! ## Acts started together

A function counts an act with three calls to Convex: it reads the count, makes the read, and reads the
count again. A handler starts acts together (`Promise.all`), and Convex takes one call at a time in the
order they were made, so the calls of one act fall between those of another. Then one act's two counts
enclose another's read (`beside`). A function handed a limit, or in a call that was, therefore gives
each act its turn (`packages/embedded/src/server/turn.ts`): the next begins once the one before has
read its last count and been held to the limit. -/

namespace Turns

/-- One call to Convex of an act, which holds what its first count said. -/
inductive Syscall where
  | sample (act : Nat)
  | read (x : Span)
  | close (act : Nat)

/-- What acts that take no turn count: each what moved between its own two counts. -/
def loose : List Syscall → (read : List Span) → (from_ : List (Nat × Nat)) → Nat
  | [], _, _ => 0
  | .sample a :: rest, read, from_ => loose rest read ((a, read.length) :: from_)
  | .read x :: rest, read, from_ => loose rest (merge read x) from_
  | .close a :: rest, read, from_ =>
    read.length - ((from_.find? (·.1 = a)).map (·.2)).getD 0 + loose rest read from_

/-- Measured on a local Convex backend, in a call handed exactly the ranges plain Convex counts: two
rows got together with no turn count four and not two, and one row got twice counts two and not one,
so both calls were refused. No lineage read is needed for it. -/
theorem beside :
    let gets (x y : Span) := loose [.sample 0, .sample 1, .read x, .read y, .close 0, .close 1] [] []
    let turns (x y : Span) := loose [.sample 0, .read x, .close 0, .sample 1, .read y, .close 1] [] []
    gets (.row 1) (.row 2) = 4 ∧ turns (.row 1) (.row 2) = 2 ∧
      gets (.row 1) (.row 1) = 2 ∧ turns (.row 1) (.row 1) = 1 := by decide

/-- What takes a turn: an act, or a nested call, which Convex runs whole as one call of its own and
whose functions give their acts turns of their own. -/
inductive Work where
  | act (a : Act)
  | call (acts : List Act)

def Work.acts : Work → List Act
  | .act a => [a]
  | .call acts => acts

/-- Who holds the turn, and how far it is. -/
inductive Holder where
  | none
  | sampled (a : Act) (from_ : Nat)
  /-- `own` where this function had read the row only for itself. -/
  | read (a : Act) (from_ : Nat) (own : Bool)
  | call (acts : List Act)

structure Turn where
  count : Count := {}
  holder : Holder := .none
  queue : List Work := []
  /-- The tally each work was held to the limit at, as its turn ended, the last first. -/
  checked : List Int := []

/-- What happens to a turn: the handler starts work, whenever it likes, or Convex answers one call. -/
inductive Event where
  | start (w : Work)
  | answer

def own (c : Count) : Act → Bool
  | .ask x f => c.named.contains (x, f)
  | _ => false

/-- What the two counts of an act tell it to add. -/
def told (a : Act) (own : Bool) (from_ now : Nat) : Int :=
  match a with
  | .name _ _ => 0
  | _ => if own then 1 else (now : Int) - from_

def Turn.on (t : Turn) : Event → Turn
  | .start w => { t with queue := t.queue ++ [w] }
  | .answer =>
    match t.holder with
    | .none =>
      match t.queue with
      | [] => t
      | .act a :: rest => { t with holder := .sampled a t.count.read.length, queue := rest }
      | .call acts :: rest => { t with holder := .call acts, queue := rest }
    | .sampled a from_ =>
      { t with count := { t.count.after a with tally := t.count.tally }
               holder := .read a from_ (own t.count a) }
    | .read a from_ mine =>
      let tally := t.count.tally + told a mine from_ t.count.read.length
      { t with count := { t.count with tally }, holder := .none, checked := tally :: t.checked }
    | .call acts =>
      let count := t.count.run acts
      { t with count, holder := .none, checked := count.tally :: t.checked }

/-- The work a handler started, in the order it did. -/
def started : List Event → List Work
  | [] => []
  | .start w :: rest => w :: started rest
  | .answer :: rest => started rest

/-- One work after another from count `c`: the count at the end, and the tally as each ended, the last
first. -/
def inOrder (c : Count) (works : List Work) : Count × List Int :=
  works.foldl (fun (c, checked) w => (c.run w.acts, (c.run w.acts).tally :: checked)) (c, [])

theorem inOrder_snoc (c : Count) (works : List Work) (w : Work) :
    inOrder c (works ++ [w]) =
      (((inOrder c works).1.run w.acts), ((inOrder c works).1.run w.acts).tally :: (inOrder c works).2) := by
  simp [inOrder, List.foldl_append]

theorem inOrder_run (c : Count) (works : List Work) :
    (inOrder c works).1 = c.run (works.flatMap Work.acts) := by
  suffices h : ∀ (c : Count) (l : List Int),
      (works.foldl (fun (c, checked) w => (Count.run c w.acts, (Count.run c w.acts).tally :: checked))
        (c, l)).1 = c.run (works.flatMap Work.acts) from h c []
  induction works with
  | nil => intro c l; rfl
  | cons w rest ih =>
    intro c l
    simp only [List.foldl_cons, List.flatMap_cons, ih]
    simp [Count.run, List.foldl_append]

/-- Where a turn stands: the works done are counted one after another, the holder's own calls stand on
that count, and the rest wait in the order they were started. -/
def Turn.Stands (c : Count) (t : Turn) (works : List Work) : Prop :=
  ∃ done, t.checked = (inOrder c done).2 ∧
    match t.holder with
    | .none => works = done ++ t.queue ∧ t.count = (inOrder c done).1
    | .sampled a from_ => works = done ++ .act a :: t.queue ∧ t.count = (inOrder c done).1 ∧
        from_ = t.count.read.length
    | .read a from_ mine => works = done ++ .act a :: t.queue ∧
        t.count = { (inOrder c done).1.after a with tally := (inOrder c done).1.tally } ∧
        from_ = (inOrder c done).1.read.length ∧ mine = own (inOrder c done).1 a
    | .call acts => works = done ++ .call acts :: t.queue ∧ t.count = (inOrder c done).1

theorem told_adds (c : Count) (a : Act) :
    told a (own c a) c.read.length (merge c.read a.span).length = c.adds a := by
  cases a <;> simp [told, own, Count.adds, Count.moved, Act.span]

theorem stands {c : Count} {t : Turn} {works : List Work} (h : t.Stands c works) (e : Event) :
    (t.on e).Stands c (works ++ started [e]) := by
  obtain ⟨count, holder, queue, checked⟩ := t
  obtain ⟨done, same, h⟩ := h
  cases e with
  | start w =>
    refine ⟨done, same, ?_⟩
    cases holder <;> simp_all [Turn.on, started]
  | answer =>
    simp only [started, List.append_nil]
    cases holder with
    | none =>
      obtain ⟨all, at_⟩ := h
      cases queue with
      | nil => exact ⟨done, same, all, at_⟩
      | cons w rest => cases w <;> exact ⟨done, same, by simp_all [Turn.on]⟩
    | sampled a from_ =>
      obtain ⟨all, at_, sampled⟩ := h
      simp only at at_ sampled
      subst at_
      exact ⟨done, same, all, rfl, sampled, rfl⟩
    | read a from_ mine =>
      obtain ⟨all, at_, sampled, was⟩ := h
      simp only at at_ all same
      have adds := told_adds (inOrder c done).1 a
      have now : (inOrder c done).1.tally + told a mine from_ count.read.length =
          ((inOrder c done).1.after a).tally := by
        rw [at_, sampled, was]
        exact congrArg _ adds
      have tally : count.tally = (inOrder c done).1.tally := by rw [at_]
      refine ⟨done ++ [.act a], ?_, ?_⟩
      · simp only [Turn.on, inOrder_snoc, Work.acts, Count.run, List.foldl_cons, List.foldl_nil,
          tally, now, same]
      · refine ⟨by simp [Turn.on, all], ?_⟩
        simp only [Turn.on, inOrder_snoc, Work.acts, Count.run, List.foldl_cons, List.foldl_nil,
          tally, now]
        rw [at_]
    | call acts =>
      obtain ⟨all, at_⟩ := h
      simp only at at_ all same
      subst at_
      refine ⟨done ++ [.call acts], ?_, ?_⟩
      · simp [Turn.on, inOrder_snoc, Work.acts, same]
      · exact ⟨by simp [Turn.on, all], by simp [Turn.on, inOrder_snoc, Work.acts]⟩

def Turn.run (t : Turn) (events : List Event) : Turn := events.foldl .on t

theorem stood {c : Count} (events : List Event) : ∀ {t : Turn} {works : List Work}, t.Stands c works →
    (t.run events).Stands c (works ++ started events) := by
  induction events with
  | nil => intro _ _ h; simpa [started, Turn.run] using h
  | cons e rest ih =>
    intro t works h
    have := ih (stands h e)
    have split : started (e :: rest) = started [e] ++ started rest := by cases e <;> rfl
    rwa [split, ← List.append_assoc]

/-- However a handler's starts fall among Convex's answers, a turn left with nothing to do has counted
its work as if each had been started once the one before had ended, in the order they were started, and
held each to the limit at that tally. So all proved of acts one after another holds of these. -/
theorem turned (c : Count) (events : List Event)
    (idle : (Turn.run { count := c } events).holder = .none)
    (empty : (Turn.run { count := c } events).queue = []) :
    (Turn.run { count := c } events).count = c.run ((started events).flatMap Work.acts) ∧
      (Turn.run { count := c } events).checked = (inOrder c (started events)).2 := by
  have h : Turn.Stands c { count := c } [] := ⟨[], rfl, rfl, rfl⟩
  obtain ⟨done, same, h⟩ := stood events h
  rw [idle, empty] at h
  simp only [List.nil_append, List.append_nil] at h
  obtain ⟨all, at_⟩ := h
  exact ⟨by rw [at_, ← all, inOrder_run], by rw [same, ← all]⟩

/-- Every tally of `works` in order, with the works it was held to the limit after. -/
theorem checked_after (c : Count) (works : List Work) : ∀ tally ∈ (inOrder c works).2,
    ∃ done rest, works = done ++ rest ∧ tally = (c.run (done.flatMap Work.acts)).tally := by
  suffices h : ∀ back : List Work, ∀ tally ∈ (inOrder c back.reverse).2,
      ∃ done rest, back.reverse = done ++ rest ∧ tally = (c.run (done.flatMap Work.acts)).tally by
    have := h works.reverse; rwa [List.reverse_reverse] at this
  intro back
  induction back with
  | nil => intro _ mem; simp [inOrder] at mem
  | cons w back ih =>
    intro tally mem
    rw [List.reverse_cons, inOrder_snoc] at mem
    rcases List.mem_cons.mp mem with here | before
    · refine ⟨back.reverse ++ [w], [], by simp, ?_⟩
      rw [here, ← inOrder_run, inOrder_snoc]
    · obtain ⟨done, rest, all, at_⟩ := ih tally before
      exact ⟨done, rest ++ [w], by rw [List.reverse_cons, all, List.append_assoc], at_⟩

/-- A call handed a limit, from the count `c` it began at, refuses no act plain Convex lets it make,
however its acts overlap: each tally it was held to the limit at is no more than plain Convex counts
for the works started up to there. -/
theorem allows {c : Count} (kept : Kept c) (right : c.right) (events : List Event)
    (idle : (Turn.run { count := c } events).holder = .none)
    (empty : (Turn.run { count := c } events).queue = [])
    (fair : ∀ w ∈ started events, ∀ a ∈ w.acts, a.fair)
    (new : ∀ w ∈ started events, ∀ a ∈ w.acts, ∀ n ∈ c.named, a.by_ ≠ n.2) :
    ∀ tally ∈ (Turn.run { count := c } events).checked, ∃ done rest, started events = done ++ rest ∧
      tally - c.tally ≤
        ((c.run (done.flatMap Work.acts)).scanned.length : Int) - c.scanned.length := by
  intro tally mem
  rw [(turned c events idle empty).2] at mem
  obtain ⟨done, rest, all, at_⟩ := checked_after c _ tally mem
  have inside (a : Act) (mem : a ∈ done.flatMap Work.acts) : ∃ w ∈ started events, a ∈ w.acts := by
    obtain ⟨w, on, of⟩ := List.mem_flatMap.mp mem
    exact ⟨w, by rw [all]; exact List.mem_append_left _ on, of⟩
  refine ⟨done, rest, all, at_ ▸ (lenient kept right (done.flatMap Work.acts) ?_ ?_).1⟩
  · intro a mem; obtain ⟨w, on, of⟩ := inside a mem; exact fair w on a of
  · intro a mem; obtain ⟨w, on, of⟩ := inside a mem; exact new w on a of

/-- What a turn has yet to be answered before it is left with nothing. -/
def Turn.left (t : Turn) : Nat :=
  3 * t.queue.length + match t.holder with
    | .none => 0
    | .sampled _ _ => 2
    | .read _ _ _ | .call _ => 1

/-- Every answer brings a turn nearer its end, three an act at most, so none waits on another. -/
theorem nearer (t : Turn) (work : 0 < t.left) : (t.on .answer).left < t.left := by
  obtain ⟨count, holder, queue, checked⟩ := t
  cases holder with
  | none =>
    cases queue with
    | nil => simp [Turn.left] at work
    | cons w rest => cases w <;> simp [Turn.left, Turn.on] <;> omega
  | _ => simp [Turn.left, Turn.on]

/-- E5's two cases at the limit plain Convex counts, both acts started before any answer: neither act
is past it, at two rows and two ranges, nor at one row twice and one range. With a lineage read of the
second row between them the tally is the same, and a range too few still refuses the last. -/
theorem together :
    let checks (works : List Work) :=
      (Turn.run {} (works.map .start ++ List.replicate (3 * works.length) .answer)).checked.reverse
    let get (r : Nat) := Work.act (.ask (.row r) 0)
    let name (r : Nat) := Work.act (.name (.row r) 0)
    checks [get 1, get 2] = [1, 2] ∧ checks [get 1, get 1] = [1, 1] ∧
      checks [get 1, name 2, get 2] = [1, 1, 2] ∧ checks [name 1, get 1, get 1] = [0, 1, 1] ∧
      checks [get 1, .call [.ask (.row 2) 1, .ask (.row 1) 1], get 2] = [1, 2, 2] := by decide

end Turns

/-! ## The acts are those of a handler

What the count rests on, of every run of the frames: whatever a limit refuses, a handler catches or a
call throws. -/

/-- A range as Convex reads one: a row's or a module's is a point. -/
def Whole (x : Span) : Prop := x.low ≤ x.high ∧ (pointed x = true → x.low = x.high)

/-- What reading ranges in order leaves. -/
theorem all_ranges (xs : List Span) (whole : ∀ x ∈ xs, Whole x) : ∀ {spans : List Span},
    Ranges spans → Ranges (xs.foldl merge spans) ∧
      (∀ y, pointed y = true → y.low = y.high →
        (hit (xs.foldl merge spans) y = true ↔ hit spans y = true ∨ y ∈ xs)) ∧
      shared (xs.foldl merge spans) = (shared xs).foldl merge (shared spans) := by
  induction xs with
  | nil => intro _ set; exact ⟨set, by simp, rfl⟩
  | cons x rest ih =>
    intro spans set
    obtain ⟨fair, point⟩ := whole x List.mem_cons_self
    obtain ⟨a, b, c⟩ := ih (fun y mem => whole y (List.mem_cons_of_mem _ mem))
      (merge_ranges set x fair point)
    refine ⟨a, fun y oy py => ?_, ?_⟩
    · rw [List.foldl_cons, b y oy py, List.mem_cons]
      cases own : pointed x
      · rw [hit_range _ x y own oy]
        have : y ≠ x := by rintro rfl; rw [own] at oy; exact absurd oy (by decide)
        simp [this]
      · rw [hit_point set x y own (point own) py, or_assoc, or_left_comm]
    · rw [List.foldl_cons, c]
      cases own : pointed x
      · rw [shared_range _ x own]; simp [shared, own]
      · rw [shared_point _ x own]; simp [shared, own]

/-- Whether a read of the row by its id moves Convex's count no more. -/
def _root_.Embedded.Framed.State.has (s : State) (row : Nat) : Prop :=
  hit s.read (.row row) = true ∨ row ∈ s.born

/-- Whether the row waits for its seat, or no call starts any more. -/
def _root_.Embedded.Framed.Seats.awaits (seats : Seats) (row : Nat) : Bool :=
  match seats with
  | .queued rows => rows.any (·.1 == row)
  | .refused => true

/-- What a function remembers of a row the transaction has: one of the record's own snapshot only
the record's own function has. -/
def Entry.stands (e : Entry) (has nested : Prop) : Prop :=
  match e with
  | .read | .inserted => has
  | .stood => ¬nested
  | .gone => True

/-- What holds between a function's acts; but for the rows `open_`, within one. -/
structure Good (open_ : Nat → Prop) (s : State) : Prop where
  scans : Ranges s.scanned
  reads : Ranges s.read
  agree : shared s.scanned = shared s.read
  knows : ∀ row e, (row, e) ∈ s.own.knows → Entry.stands e (s.has row) (s.own.nested = true)
  asked : ∀ row, hit s.scanned (.row row) = true →
    s.has row ∨ (s.own.nested = false ∧ s.seats.awaits row = true) ∨ open_ row

/-- A charge of a function that has the rows `has`. -/
structure Fine (has open_ : Nat → Prop) (nested : Prop) (c : Charge) : Prop where
  scans : ∀ x ∈ c.scans, Whole x
  reads : ∀ x ∈ c.reads, Whole x
  even : shared c.scans = shared c.reads
  rows : ∀ row, .row row ∈ c.scans → .row row ∈ c.reads ∨ has row ∨ open_ row
  knows : ∀ row e, (row, e) ∈ c.knows →
    Entry.stands e (.row row ∈ c.reads ∨ row ∈ c.born ∨ has row) nested

theorem Entry.stands.mono {e : Entry} {a b n : Prop} (h : Entry.stands e a n) (sub : a → b) :
    Entry.stands e b n := by
  cases e <;> simp only [Entry.stands] at * <;> first | exact sub h | exact h

theorem Fine.mono {a b o : Nat → Prop} {n : Prop} {c : Charge} (fine : Fine a o n c)
    (sub : ∀ r, a r → b r) : Fine b o n c :=
  { fine with
    rows := fun r mem => (fine.rows r mem).imp id (.imp (sub r) id)
    knows := fun r e mem => (fine.knows r e mem).mono (.imp id (.imp id (sub r))) }

theorem row_whole (row : Nat) : Whole (.row row) := ⟨Nat.le_refl _, fun _ => rfl⟩

section
variable (limits : Limits)

theorem charge_reads (s : State) (c : Charge) :
    (charge limits s c).1.scanned = c.scans.foldl merge s.scanned ∧
      (charge limits s c).1.read = c.reads.foldl merge s.read := by
  simp only [charge]; split <;> exact ⟨rfl, rfl⟩

theorem ask_awaits (rows : List Nat) : ∀ (seats : Seats) (row : Nat),
    seats.awaits row = true ∨ row ∈ rows → (rows.foldl .ask seats).awaits row = true := by
  induction rows with
  | nil => intro _ _ h; simpa using h
  | cons r rest ih =>
    intro seats row h
    rw [List.foldl_cons]
    refine ih _ row ?_
    cases seats with
    | refused => exact .inl rfl
    | queued rows =>
      simp only [Seats.ask, Seats.awaits] at h ⊢
      rcases h with h | h
      · left; split
        · exact h
        · rw [List.any_append, h]; rfl
      · rcases List.mem_cons.mp h with rfl | h
        · left; split
          · assumption
          · simp
        · exact .inr h

theorem queue_awaits (w : Wait) (row : Nat) : ∀ rows : List (Nat × List (Nat × Nat × Bool)),
    rows.any (·.1 == row) = true → (queue w rows).any (·.1 == row) = true := by
  intro rows
  induction rows with
  | nil => intro h; simp at h
  | cons first rest ih =>
    intro h
    simp only [queue]
    simp only [List.any_cons, Bool.or_eq_true] at h
    split <;> simp only [List.any_cons, Bool.or_eq_true]
    · exact h
    · exact h.imp id ih

theorem wait_awaits (ws : List Wait) (row : Nat) : ∀ seats : Seats, seats.awaits row = true →
    (ws.foldl .wait seats).awaits row = true := by
  induction ws with
  | nil => intro _ h; exact h
  | cons w rest ih =>
    intro seats h
    rw [List.foldl_cons]
    refine ih _ ?_
    cases seats with
    | refused => rfl
    | queued rows => exact queue_awaits w row rows h

/-- What a charge keeps, passed or refused. -/
theorem charge_keeps (s : State) (c : Charge) :
    (∀ row, s.has row → (charge limits s c).1.has row) ∧
      (∀ row, s.seats.awaits row = true → (charge limits s c).1.seats.awaits row = true) ∧
      ((charge limits s c).2 = true → ∀ row ∈ c.later,
        (charge limits s c).1.seats.awaits row = true) := by
  have mono : ∀ (xs spans : List Span) y, hit spans y = true →
      hit (xs.foldl merge spans) y = true := by
    intro xs
    induction xs with
    | nil => intro _ _ h; exact h
    | cons x rest ih => intro _ _ h; exact ih _ _ (hit_more h)
  simp only [charge]
  split
  · refine ⟨fun row h => h.imp (mono _ _ _) (List.mem_append_right _), fun row h => ?_,
      fun _ row mem => ?_⟩
    · exact wait_awaits _ _ _ (ask_awaits _ _ _ (.inl h))
    · exact wait_awaits _ _ _ (ask_awaits _ _ _ (.inr mem))
  · exact ⟨fun row h => h.imp (mono _ _ _) id, fun row h => h, by simp⟩

theorem charge_good {open_ : Nat → Prop} {s : State} (good : Good open_ s) (c : Charge)
    (fine : Fine s.has open_ (s.own.nested = true) c) :
    Good open_ (charge limits s c).1 ∧ ∀ row, .row row ∈ c.reads → (charge limits s c).1.has row := by
  obtain ⟨es, er⟩ := charge_reads limits s c
  obtain ⟨sr, sh, ss⟩ := all_ranges c.scans fine.scans good.scans
  obtain ⟨rr, rh, rs⟩ := all_ranges c.reads fine.reads good.reads
  obtain ⟨has, waits, _⟩ := charge_keeps limits s c
  have own := charge_own limits s c
  have now : ∀ row, .row row ∈ c.reads → (charge limits s c).1.has row := fun row mem =>
    .inl (by rw [er]; exact (rh _ rfl rfl).mpr (.inr mem))
  refine ⟨⟨es ▸ sr, er ▸ rr, by rw [es, er, ss, rs, good.agree, fine.even], ?_, ?_⟩, now⟩
  · intro row e mem
    rw [own]
    have old : (row, e) ∈ s.own.knows →
        Entry.stands e ((charge limits s c).1.has row) (s.own.nested = true) :=
      fun mem => (good.knows row e mem).mono (has row)
    simp only [charge] at mem ⊢
    split at mem
    · next h =>
      rcases List.mem_append.mp mem with mem | mem
      · refine (fine.knows row e mem).mono fun h' => ?_
        rcases h' with h' | h' | h'
        · simpa only [charge, h, ite_true] using now row h'
        · rw [ite_eq_left h]; exact .inr (List.mem_append_left _ h')
        · simpa only [charge] using has row h'
      · simpa only [charge] using old mem
    · simpa only [charge] using old mem
  · intro row h
    rw [es, sh _ rfl rfl] at h
    rcases h with h | h
    · rcases good.asked row h with h | ⟨n, h⟩ | h
      · exact .inl (has row h)
      · exact .inr (.inl ⟨own.trans n, waits row h⟩)
      · exact .inr (.inr h)
    · rcases fine.rows row h with h | h | h
      · exact .inl (now row h)
      · exact .inl (has row h)
      · exact .inr (.inr h)
end

/-- Charges one after another, each of a function that has what those before it read. -/
def Chain (open_ : Nat → Prop) (nested : Prop) : (Nat → Prop) → List Charge → Prop
  | _, [] => True
  | has, c :: rest =>
    Fine has open_ nested c ∧ Chain open_ nested (fun r => .row r ∈ c.reads ∨ has r) rest

theorem Chain.mono {o : Nat → Prop} {n : Prop} (cs : List Charge) : ∀ {a b : Nat → Prop},
    Chain o n a cs → (∀ r, a r → b r) → Chain o n b cs := by
  induction cs with
  | nil => intro _ _ _ _; trivial
  | cons c rest ih =>
    intro _ _ h sub
    exact ⟨h.1.mono sub, ih h.2 fun r => .imp id (sub r)⟩

theorem Chain.append {o : Nat → Prop} {n : Prop} (cs ds : List Charge) : ∀ {a : Nat → Prop},
    Chain o n a cs → Chain o n a ds → Chain o n a (cs ++ ds) := by
  induction cs with
  | nil => intro _ _ h; exact h
  | cons c rest ih => intro _ h k; exact ⟨h.1, ih h.2 (k.mono _ fun _ => .inr)⟩

theorem Chain.all {o : Nat → Prop} {n : Prop} (cs : List Charge) : ∀ {a : Nat → Prop},
    (∀ c ∈ cs, Fine a o n c) → Chain o n a cs := by
  induction cs with
  | nil => intro _ _; trivial
  | cons c rest ih =>
    intro _ h
    exact ⟨h c List.mem_cons_self,
      (ih fun c mem => h c (List.mem_cons_of_mem _ mem)).mono _ fun _ => .inr⟩

theorem Chain.flat {α : Type} {o a : Nat → Prop} {n : Prop} (f : α → List Charge) (ws : List α)
    (h : ∀ w ∈ ws, Chain o n a (f w)) : Chain o n a (ws.flatMap f) := by
  induction ws with
  | nil => trivial
  | cons w rest ih =>
    rw [List.flatMap_cons]
    exact .append _ _ (h w List.mem_cons_self) (ih fun w mem => h w (List.mem_cons_of_mem _ mem))

section
variable (limits : Limits)

theorem charges_good {o : Nat → Prop} (cs : List Charge) : ∀ {has : Nat → Prop} {s : State},
    Good o s → (∀ r, has r → s.has r) → Chain o (s.own.nested = true) has cs →
      Good o (charges limits s cs).1 ∧ (∀ r, s.has r → (charges limits s cs).1.has r) ∧
      (∀ r, s.seats.awaits r = true → (charges limits s cs).1.seats.awaits r = true) ∧
      ((charges limits s cs).2 = true →
        ∀ c ∈ cs, ∀ r, .row r ∈ c.reads → (charges limits s cs).1.has r) := by
  induction cs with
  | nil => intro _ _ good _ _; exact ⟨good, fun _ h => h, fun _ h => h, fun _ _ mem => by simp at mem⟩
  | cons c rest ih =>
    intro has s good sub chain
    obtain ⟨one, now⟩ := charge_good limits good c (chain.1.mono sub)
    obtain ⟨grows, waits, _⟩ := charge_keeps limits s c
    simp only [charges]
    split
    · obtain ⟨a, b, w, d⟩ := ih one (has := fun r => .row r ∈ c.reads ∨ has r)
        (fun r h => h.elim (now r) fun h => grows r (sub r h))
        (by rw [charge_own]; exact chain.2)
      refine ⟨a, fun r h => b r (grows r h), fun r h => w r (waits r h), fun ok c' mem r h => ?_⟩
      rcases List.mem_cons.mp mem with rfl | mem
      · exact b r (now r h)
      · exact d ok c' mem r h
    · exact ⟨one, grows, waits, by simp⟩

theorem together_good {o : Nat → Prop} (cs : List Charge) : ∀ {has : Nat → Prop} {s : State},
    Good o s → (∀ r, has r → s.has r) → (∀ c ∈ cs, Fine has o (s.own.nested = true) c) →
      Good o (together limits s cs).1 ∧ (∀ r, s.has r → (together limits s cs).1.has r) ∧
      ∀ c ∈ cs, ∀ r, .row r ∈ c.reads → (together limits s cs).1.has r := by
  induction cs with
  | nil => intro _ _ good _ _; exact ⟨good, fun _ h => h, fun _ mem => by simp at mem⟩
  | cons c rest ih =>
    intro has s good sub fine
    obtain ⟨one, now⟩ := charge_good limits good c ((fine c List.mem_cons_self).mono sub)
    obtain ⟨grows, _, _⟩ := charge_keeps limits s c
    obtain ⟨a, b, d⟩ := ih one (fun r h => grows r (sub r h)) fun c mem => by
      rw [charge_own]; exact fine c (List.mem_cons_of_mem _ mem)
    refine ⟨a, fun r h => b r (grows r h), fun c' mem r h => ?_⟩
    rcases List.mem_cons.mp mem with rfl | mem
    · exact b r (now r h)
    · exact d c' mem r h

/-- What nothing is spent on, nor asked for past what was handed, passes. -/
theorem free_passes (s : State) (c : Charge) (top : ∀ m, limits.handed m = none)
    (spends : c.spends = nothing) (reads : c.reads = []) (reserves : c.reserves = nothing) :
    (charge limits s c).2 = true := by
  have a : limits.grants s c = true := by
    simp only [Limits.grants, top, under, Bool.or_true, List.all_eq_true]; intros; trivial
  have b : limits.admit s c = true := by
    simp only [Limits.admit, spends, reads, reserves, List.all_eq_true]
    intro m _; cases m <;> rfl
  simp only [charge, a, b, Bool.and_true, ite_true]

end

def none_ : Nat → Prop := fun _ => False

theorem Good.opened {s : State} (good : Good none_ s) (o : Nat → Prop) : Good o s :=
  { good with asked := fun r h => (good.asked r h).imp id (.imp id nofun) }

theorem Good.closed {o : Nat → Prop} {s : State} (good : Good o s)
    (shut : ∀ r, o r → s.has r ∨ (s.own.nested = false ∧ s.seats.awaits r = true)) :
    Good none_ s :=
  { good with
    asked := fun r h => by
      rcases good.asked r h with h | h | h
      · exact .inl h
      · exact .inr (.inl h)
      · exact (shut r h).imp id .inl }

section
variable (limits : Limits) (callers : List Facts) {s : State} {o : Nat → Prop}

theorem at_or (s : State) (row : Nat) : .row row ∈ s.at row ∨ row ∈ s.born := by
  simp only [State.at]; split
  · next h => exact .inr (List.contains_iff_mem.mp h)
  · exact .inl List.mem_cons_self

theorem at_row {s : State} {row : Nat} {x : Span} (mem : x ∈ s.at row) : x = .row row := by
  simp only [State.at] at mem; split at mem <;> simp_all

theorem at_whole {s : State} {row : Nat} {x : Span} (mem : x ∈ s.at row) : Whole x :=
  at_row mem ▸ row_whole row

theorem at_shared (s : State) (row : Nat) : shared (s.at row) = [] := by
  simp only [State.at]; split <;> rfl

theorem read_fine (row : Nat) : Fine s.has o (s.own.nested = true) (rowRead callers s row) where
  scans := nofun
  reads := fun _ mem => at_whole mem
  even := (at_shared s row).symm
  rows := nofun
  knows := by
    intro r e mem
    simp only [rowRead, List.mem_singleton, Prod.mk.injEq] at mem
    obtain ⟨rfl, rfl⟩ := mem
    exact (at_or s r).imp id fun h => .inr (.inr h)

theorem quiet_fine {c : Charge} {has : Nat → Prop} {n : Prop} (scans : c.scans = [])
    (reads : c.reads = [])
    (knows : ∀ row e, (row, e) ∈ c.knows → Entry.stands e (row ∈ c.born ∨ has row) n) :
    Fine has o n c where
  scans := by rw [scans]; nofun
  reads := by rw [reads]; nofun
  even := by rw [scans, reads]
  rows := by rw [scans]; nofun
  knows := fun r e mem => (knows r e mem).mono .inr

theorem fetch_fine (row : Nat) : ∀ c ∈ fetch callers s row,
    Fine s.has o (s.own.nested = true) c ∧ c.scans = [] ∧ shared c.reads = [] := by
  intro c mem
  simp only [fetch] at mem
  (repeat' split at mem) <;> simp only [List.mem_singleton, List.not_mem_nil] at mem <;> subst mem
  · exact ⟨read_fine callers row, rfl, at_shared s row⟩
  · exact ⟨read_fine callers row, rfl, at_shared s row⟩
  · next h =>
    refine ⟨quiet_fine rfl rfl fun r e mem => ?_, rfl, rfl⟩
    simp only [List.mem_singleton, Prod.mk.injEq] at mem
    obtain ⟨rfl, rfl⟩ := mem
    exact h

theorem lookup_mem {row : Nat} {e : Entry} : ∀ {l : List (Nat × Entry)},
    l.lookup row = some e → (row, e) ∈ l
  | (r, f) :: rest, h => by
    simp only [List.lookup] at h
    split at h
    · next same => rw [beq_iff_eq.mp same]; simp_all
    · exact List.mem_cons_of_mem _ (lookup_mem h)

/-- A row the function takes as it has it, or reads, or has on its snapshot alone. -/
theorem fetch_covers (good : Good o s) (row : Nat) :
    (stands s row = true ∧ s.own.nested = false ∧
        ∀ c ∈ fetch callers s row, c.spends = nothing ∧ c.reads = [] ∧ c.reserves = nothing) ∨
      s.has row ∨ ∃ c, fetch callers s row = [c] ∧ .row row ∈ c.reads := by
  rcases at_or s row with here | born
  · have unborn : s.born.contains row = false := by
      cases h : s.born.contains row
      · rfl
      · simp only [State.at, h, ite_true] at here; exact absurd here List.not_mem_nil
    simp only [fetch, stands, unborn]
    cases l : s.own.knows.lookup row with
    | none =>
      cases n : s.own.nested
      · left; refine ⟨by simp, rfl, fun c mem => ?_⟩
        simp only [Bool.false_eq_true, ite_false, List.mem_singleton] at mem
        subst mem; exact ⟨rfl, rfl, rfl⟩
      · right; right; exact ⟨rowRead callers s row, by simp only [ite_true], here⟩
    | some e =>
      have := good.knows row e (lookup_mem l)
      cases e
      · left
        simp only [Entry.stands, Bool.not_eq_true] at this
        exact ⟨rfl, this, nofun⟩
      · exact .inr (.inl this)
      · exact .inr (.inl this)
      · right; right; exact ⟨_, rfl, here⟩
  · exact .inr (.inl (.inr born))

theorem asked_fine (row : Nat) (cs : List Charge) (later : Bool)
    (fine : ∀ c ∈ cs, Fine s.has o (s.own.nested = true) c ∧ c.scans = [] ∧ shared c.reads = [])
    (covered : o row ∨ s.has row ∨ ∃ c, cs = [c] ∧ .row row ∈ c.reads) :
    ∀ c ∈ rowAsked s row cs later, Fine s.has o (s.own.nested = true) c := by
  intro c mem
  cases cs with
  | nil =>
    simp only [rowAsked, List.headD_nil, List.tail_nil, List.mem_singleton] at mem
    subst mem
    refine ⟨fun _ mem => at_whole mem, nofun, at_shared s row, fun r mem => ?_, nofun⟩
    have : r = row := by have := at_row mem; simpa [Span.row] using this
    subst this
    rcases covered with h | h | ⟨_, h, _⟩
    · exact .inr (.inr h)
    · exact .inr (.inl h)
    · exact absurd h (by simp)
  | cons first rest =>
    obtain ⟨fine₁, scans, reads⟩ := fine first List.mem_cons_self
    simp only [rowAsked, List.headD_cons, List.tail_cons, List.mem_cons] at mem
    rcases mem with rfl | mem
    · refine ⟨fun _ mem => at_whole mem, fine₁.reads, by rw [at_shared, reads], fun r mem => ?_,
        fine₁.knows⟩
      have : r = row := by have := at_row mem; simpa [Span.row] using this
      subst this
      rcases covered with h | h | ⟨c, h, there⟩
      · exact .inr (.inr h)
      · exact .inr (.inl h)
      · simp only [List.cons.injEq] at h; exact .inl (h.1 ▸ there)
    · exact (fine c (List.mem_cons_of_mem _ mem)).1

theorem patch_chain (row : Nat) :
    Chain o (s.own.nested = true) s.has (rowPatch callers s row) := by
  refine ⟨⟨nofun, fun _ mem => at_whole mem, (at_shared s row).symm, nofun, nofun⟩, ?_, trivial⟩
  refine quiet_fine rfl rfl fun r e mem => ?_
  simp only [List.mem_singleton, Prod.mk.injEq] at mem
  obtain ⟨rfl, rfl⟩ := mem
  have : r ∈ ([] : List Nat) ∨ .row r ∈ s.at r ∨ s.has r :=
    .inr ((at_or s r).imp id .inr)
  split <;> exact this

theorem seat_chain (row : Nat) (left : List (Nat × Nat × Bool)) :
    Chain o (s.own.nested = true) s.has (rowSeat callers s row left) := by
  refine ⟨⟨nofun, fun _ mem => at_whole mem, (at_shared s row).symm, nofun, nofun⟩, ?_, trivial⟩
  refine quiet_fine rfl rfl fun r e mem => ?_
  simp only [List.mem_singleton, Prod.mk.injEq] at mem
  obtain ⟨rfl, rfl⟩ := mem
  have : r ∈ ([] : List Nat) ∨ .row r ∈ s.at r ∨ s.has r :=
    .inr ((at_or s r).imp id .inr)
  split <;> exact this

end

/-- An act that scans, scans one of the application's indexes: a row or a module is read as such. -/
def _root_.Embedded.Framed.Op.whole : Op → Prop
  | .scan x => pointed x = false ∧ x.low ≤ x.high
  | _ => True

def _root_.Embedded.Framed.Tree.whole : Tree → Prop
  | .done | .throw | .lost => True
  | .op o _ rest => o.whole ∧ rest.whole
  | .call _ body rest => body.whole ∧ rest.whole

/-- The record's own function is handed nothing. -/
def Top (limits : Limits) (s : State) : Prop := s.own.nested = false → ∀ m, limits.handed m = none

section
variable (limits : Limits) (callers : List Facts) {s : State}

theorem spends_fine {has o : Nat → Prop} {n : Prop} (job : Nat) (all : List Amount) : ∀ turn,
    ∀ c ∈ spends job turn all, Fine has o n c := by
  induction all with
  | nil => intro _ _ mem; exact absurd mem List.not_mem_nil
  | cons a rest ih =>
    intro turn c mem
    simp only [spends] at mem
    split at mem <;> rcases List.mem_cons.mp mem with rfl | mem
    · exact quiet_fine rfl rfl nofun
    · exact ih _ c mem
    · have only (y : Span) : ∀ x ∈ (if a .functionsScheduled = 0 then [] else [y]), x = y := by
        intro x mem; split at mem <;> simp_all
      refine ⟨fun x mem => only _ x mem ▸ ⟨Nat.le_refl _, fun _ => rfl⟩,
        fun x mem => only _ x mem ▸ ⟨Nat.le_refl _, fun _ => rfl⟩, ?_,
        fun r mem => absurd (only _ _ mem) (by simp [Span.row, Span.module]), nofun⟩
      split <;> rfl
    · exact ih _ c mem

/-- What a function's act leaves: every row it asked for the transaction has, or waits to read. -/
theorem op_good (good : Good none_ s) (top : Top limits s) (o : Op) (whole : o.whole) :
    Good none_ (charges limits s (o.charges callers s)).1 ∧
      ∀ r, s.has r → (charges limits s (o.charges callers s)).1.has r := by
  have plain {cs : List Charge} (fine : ∀ c ∈ cs, Fine s.has none_ (s.own.nested = true) c) :
      Good none_ (charges limits s cs).1 ∧ ∀ r, s.has r → (charges limits s cs).1.has r :=
    let all := charges_good limits cs good (fun _ h => h) (.all cs fine)
    ⟨all.1, all.2.1⟩
  /- An act that asks for a row and then writes, with nothing read, what waits for its seat. -/
  have written (row : Nat) (c : Charge) (scans : c.scans = []) (reads : c.reads = [])
      (knows : c.knows = []) :
      let cs := rowAsked s row (fetch callers s row) true ++ [c]
      Good none_ (charges limits s cs).1 ∧ ∀ r, s.has r → (charges limits s cs).1.has r := by
    have last {o : Nat → Prop} : Fine s.has o (s.own.nested = true) c :=
      quiet_fine scans reads (by rw [knows]; nofun)
    rcases fetch_covers callers good row with ⟨stood, outer, free⟩ | covered
    · have all := charges_good limits (o := (· = row)) (rowAsked s row (fetch callers s row) true ++ [c])
        (good.opened _) (fun _ h => h) (.append _ _
          (.all _ (asked_fine row _ true (fetch_fine callers row) (.inl rfl))) ⟨last, trivial⟩)
      refine ⟨all.1.closed fun r same => ?_, all.2.1⟩
      subst same
      right
      refine ⟨(charges_own limits _ s).trans outer, ?_⟩
      have few := (fetch_adds callers s r).1
      have first : ∃ d, rowAsked s r (fetch callers s r) true = [d] ∧ d.spends = nothing ∧
          d.reads = [] ∧ d.reserves = nothing ∧ d.later = [r] := by
        simp only [rowAsked, stood, Bool.and_self, ite_true]
        match h : fetch callers s r, few with
        | [], _ => exact ⟨_, rfl, rfl, rfl, rfl, rfl⟩
        | [d], _ =>
          obtain ⟨a, b, e⟩ := free d (by rw [h]; exact List.mem_cons_self)
          exact ⟨_, rfl, a, b, e, rfl⟩
      obtain ⟨d, same, a, b, e, l⟩ := first
      have passes := free_passes limits s d (top outer) a b e
      have waits := (charge_keeps limits s d).2.2 passes r (by rw [l]; exact List.mem_cons_self)
      rw [same]
      simp only [List.cons_append, List.nil_append, charges, passes, ite_true]
      have := (charge_keeps limits (charge limits s d).1 c).2.1 r waits
      split <;> exact this
    · refine plain fun d mem => ?_
      rcases List.mem_append.mp mem with mem | mem
      · exact asked_fine row _ true (fetch_fine callers row) (.inr covered) d mem
      · rw [List.mem_singleton.mp mem]; exact last
  cases o with
  | spend all job => exact plain (spends_fine job all _)
  | scan x =>
    refine plain fun c mem => ?_
    rw [List.mem_singleton.mp mem]
    have one : ∀ y ∈ [x], Whole y := fun y mem => by
      rw [List.mem_singleton.mp mem]
      exact ⟨whole.2, fun h => by rw [whole.1] at h; exact absurd h (by decide)⟩
    exact ⟨one, one, rfl, fun r mem => .inl mem, nofun⟩
  | name row => exact plain fun c mem => (fetch_fine callers row c mem).1
  | get row =>
    refine plain (asked_fine row _ false ?_ ?_)
    · intro c mem
      split at mem
      · exact absurd mem List.not_mem_nil
      · rw [List.mem_singleton.mp mem]; exact ⟨read_fine callers row, rfl, at_shared s row⟩
    · split
      · next h => exact .inr (.inl (good.knows row .read (lookup_mem h)))
      · rcases at_or s row with h | h
        · exact .inr (.inr ⟨_, rfl, h⟩)
        · exact .inr (.inl (.inr h))
  | insert row pre filed =>
    refine plain fun c mem => ?_
    simp only [Op.charges, List.mem_singleton] at mem
    subst mem
    refine quiet_fine rfl rfl fun r e mem => ?_
    simp only [List.mem_singleton, Prod.mk.injEq] at mem
    obtain ⟨rfl, rfl⟩ := mem
    exact .inl List.mem_cons_self
  | sit m =>
    refine plain fun c mem => ?_
    simp only [Op.charges] at mem
    split at mem <;> simp only [List.mem_singleton, List.not_mem_nil] at mem
    subst mem; exact quiet_fine rfl rfl nofun
  | fence row =>
    refine plain fun c mem => ?_
    simp only [Op.charges] at mem
    split at mem <;> simp only [List.mem_singleton, List.not_mem_nil] at mem
    subst mem; exact quiet_fine rfl rfl nofun
  | place row field value => exact written row _ rfl rfl rfl
  | hold row field value => exact written row _ rfl rfl rfl
  | patch row =>
    have middle {o : Nat → Prop} : Fine s.has o (s.own.nested = true) { asks := oneWrite } :=
      quiet_fine rfl rfl nofun
    have chain {o : Nat → Prop} (covered : o row ∨ s.has row ∨
        ∃ c, fetch callers s row = [c] ∧ .row row ∈ c.reads) :
        Chain o (s.own.nested = true) s.has ((Op.patch row).charges callers s) :=
      .append _ _ (.all _ (asked_fine row _ false (fetch_fine callers row) covered))
        ⟨middle, (patch_chain callers row).mono _ fun _ => .inr⟩
    rcases fetch_covers callers good row with ⟨stood, outer, free⟩ | covered
    · have all := charges_good limits (o := (· = row)) _ (good.opened _) (fun _ h => h)
        (chain (.inl rfl))
      refine ⟨all.1.closed fun r same => ?_, all.2.1⟩
      subst same
      left
      have few := (fetch_adds callers s r).1
      have first : ∃ d, rowAsked s r (fetch callers s r) = [d] ∧ d.spends = nothing ∧
          d.reads = [] ∧ d.reserves = nothing := by
        simp only [rowAsked]
        match h : fetch callers s r, few with
        | [], _ => exact ⟨_, rfl, rfl, rfl, rfl⟩
        | [d], _ =>
          obtain ⟨a, b, e⟩ := free d (by rw [h]; exact List.mem_cons_self)
          exact ⟨_, rfl, a, b, e⟩
      obtain ⟨d, same, a, b, e⟩ := first
      have one := free_passes limits s d (top outer) a b e
      have two := free_passes limits (charge limits s d).1 { asks := oneWrite } (top outer) rfl rfl rfl
      simp only [Op.charges, same, List.cons_append, List.nil_append, charges, one, two, ite_true,
        rowPatch]
      generalize u : (charge limits (charge limits s d).1 { asks := oneWrite }).1 = t
      have grows : ∀ r, s.has r → t.has r := fun r h =>
        u ▸ (charge_keeps limits _ _).1 r ((charge_keeps limits _ _).1 r h)
      have read (c : Charge) (reads : c.reads = s.at r) : (charge limits t c).1.has r := by
        rcases at_or s r with h | h
        · refine .inl ?_
          rw [(charge_reads limits t c).2, reads]
          have : s.at r = [.row r] := by simp only [State.at] at h ⊢; split <;> simp_all
          rw [this]
          refine List.any_eq_true.mpr ⟨_, List.mem_cons_self, ?_⟩
          have low := fold_low (t.read.filter (Span.row r).meets) r
          have high := fold_high (t.read.filter (Span.row r).meets) r
          simp only [Span.meets, Span.row, Bool.and_eq_true, beq_iff_eq] at low high ⊢
          exact ⟨⟨trivial, decide_eq_true high⟩, decide_eq_true low⟩
        · exact (charge_keeps limits t c).1 r (grows r (.inr h))
      have one := read { spends := oneRead r, reads := s.at r } rfl
      have pair : ∀ (b : Bool) (x : State), (if b = true then (x, true) else (x, false)).1 = x := by
        intro b x; cases b <;> rfl
      cases (charge limits t { spends := oneRead r, reads := s.at r }).2
      · exact one
      · simp only [ite_true, pair]; exact (charge_keeps limits _ _).1 r one
    · exact (fun all => ⟨all.1, all.2.1⟩) (charges_good limits _ good (fun _ h => h)
        (chain (.inr covered)))

end

section
variable (limits : Limits) (callers : List Facts) {s : State}

theorem still (s : State) (c : Charge) (waits : c.waits = []) (later : c.later = []) :
    (charge limits s c).1.seats = s.seats := by
  simp only [charge]; split <;> simp [State.pass, State.refuse, waits, later]

theorem charges_still (cs : List Charge) (all : ∀ c ∈ cs, c.waits = [] ∧ c.later = []) :
    ∀ s : State, (charges limits s cs).1.seats = s.seats := by
  induction cs with
  | nil => intro; rfl
  | cons c rest ih =>
    intro s
    obtain ⟨a, b⟩ := all c List.mem_cons_self
    simp only [charges]; split
    · rw [ih fun c mem => all c (List.mem_cons_of_mem _ mem), still limits s c a b]
    · exact still limits s c a b

theorem together_still (cs : List Charge) (all : ∀ c ∈ cs, c.waits = [] ∧ c.later = []) :
    ∀ s : State, (together limits s cs).1.seats = s.seats := by
  induction cs with
  | nil => intro; rfl
  | cons c rest ih =>
    intro s
    obtain ⟨a, b⟩ := all c List.mem_cons_self
    simp only [together]
    rw [ih fun c mem => all c (List.mem_cons_of_mem _ mem), still limits s c a b]

/-- Fetching rows makes none one a call wrote since. -/
theorem together_gone (row : Nat) (cs : List Charge) (all : ∀ c ∈ cs, (row, .gone) ∉ c.knows) :
    ∀ s : State, (together limits s cs).1.own.knows.lookup row = some .gone →
      s.own.knows.lookup row = some .gone := by
  induction cs with
  | nil => intro _ h; exact h
  | cons c rest ih =>
    intro s h
    have h := ih (fun c mem => all c (List.mem_cons_of_mem _ mem)) (charge limits s c).1 h
    have none := all c List.mem_cons_self
    have same : (charge limits s c).1.own.knows = c.knows ++ s.own.knows ∨
        (charge limits s c).1.own.knows = s.own.knows := by
      simp only [charge]; split
      · exact .inl rfl
      · exact .inr rfl
    rcases same with same | same <;> rw [same] at h
    · generalize c.knows = l at h none
      induction l with
      | nil => exact h
      | cons first rest ih =>
        obtain ⟨r, e⟩ := first
        simp only [List.cons_append, List.lookup] at h
        split at h
        · next same =>
          have := beq_iff_eq.mp same; simp_all
        · exact ih h fun mem => none (List.mem_cons_of_mem _ mem)
    · exact h

theorem fetch_plain (row r : Nat) : ∀ c ∈ fetch callers s row,
    c.waits = [] ∧ c.later = [] ∧ (r, .gone) ∉ c.knows := by
  intro c mem
  simp only [fetch, rowRead] at mem
  (repeat' split at mem) <;> simp only [List.mem_singleton, List.not_mem_nil] at mem <;>
    subst mem <;> simp

/-- The seats before a call: past them, the transaction has every row the function was asked for. -/
theorem settle_good (good : Good none_ s) :
    Good none_ (settle limits callers s).1 ∧
      (∀ r, s.has r → (settle limits callers s).1.has r) ∧
      (settle limits callers s).1.own.nested = s.own.nested ∧
      ((settle limits callers s).2 = true → (settle limits callers s).1.seats = .queued []) := by
  simp only [settle]
  split
  · exact ⟨good, fun _ h => h, rfl, by simp⟩
  · next rows waiting =>
    let o : Nat → Prop := fun r => s.own.nested = false ∧ ∃ w ∈ rows, w.1 = r
    have begun : Good o { s with seats := .queued [] } :=
      { good with
        asked := fun r h => (good.asked r h).imp id fun h => .inr <| by
          rcases h with ⟨n, h⟩ | h
          · simp only [waiting, Seats.awaits, List.any_eq_true, beq_iff_eq] at h
            exact ⟨n, h⟩
          · exact absurd h id }
    have fetches : ∀ c ∈ rows.flatMap fun w => fetch callers s w.1, ∃ w ∈ rows,
        c ∈ fetch callers s w.1 := fun c mem => List.mem_flatMap.mp mem
    obtain ⟨got, grows, reads⟩ := together_good limits (rows.flatMap fun w => fetch callers s w.1)
      begun (has := s.has) (fun _ h => h) fun c mem => by
        obtain ⟨w, _, mem⟩ := fetches c mem; exact (fetch_fine callers w.1 c mem).1
    have own := together_own limits (rows.flatMap fun w => fetch callers s w.1)
      { s with seats := .queued [] }
    have seats := together_still limits (rows.flatMap fun w => fetch callers s w.1)
      (fun c mem => by
        obtain ⟨w, _, mem⟩ := fetches c mem
        have := fetch_plain callers w.1 0 c mem; exact ⟨this.1, this.2.1⟩)
      { s with seats := .queued [] }
    have gone := fun row => together_gone limits row (rows.flatMap fun w => fetch callers s w.1)
      (fun c mem => by
        obtain ⟨w, _, mem⟩ := fetches c mem; exact (fetch_plain callers w.1 row c mem).2.2)
      { s with seats := .queued [] }
    generalize together limits { s with seats := .queued [] }
      (rows.flatMap fun w => fetch callers s w.1) = t at *
    obtain ⟨t, fetched⟩ := t
    /- Refused: nothing more starts. -/
    have shut (u : State) (good : Good o u) (n : u.own.nested = s.own.nested) :
        Good none_ { u with seats := .refused } :=
      { good with
        asked := fun r h => (good.asked r h).imp id fun h =>
          .inl ⟨h.elim (·.1) fun h => n.trans h.1, rfl⟩ }
    cases fetched with
    | false => exact ⟨shut t got own, grows, own, by simp⟩
    | true =>
      have own : t.own.nested = s.own.nested := own
      have seats : t.seats = .queued [] := seats
      have covered : s.own.nested = false → ∀ w ∈ rows, stands t w.1 = true ∨ t.has w.1 := by
        intro outer w mem
        rcases at_or t w.1 with here | born
        · have unborn : t.born.contains w.1 = false := by
            cases h : t.born.contains w.1
            · rfl
            · simp only [State.at, h, ite_true] at here; exact absurd here List.not_mem_nil
          cases l : t.own.knows.lookup w.1 with
          | none => left; simp only [stands, unborn, l, own, outer, Bool.not_false, Bool.and_self]
          | some e =>
            have := got.knows w.1 e (lookup_mem l)
            cases e with
            | stood => left; simp only [stands, unborn, l, Bool.not_false, Bool.true_and]; rfl
            | inserted | read => exact .inr this
            | gone =>
              right
              have was := gone w.1 l
              have there : rowRead callers s w.1 ∈ rows.flatMap fun w => fetch callers s w.1 :=
                List.mem_flatMap.mpr ⟨w, mem, by simp only [fetch, was]; exact List.mem_cons_self⟩
              rcases at_or s w.1 with h | h
              · exact reads _ there w.1 h
              · exact grows w.1 (.inr h)
        · exact .inr (.inr born)
      let seat := fun w : Nat × List (Nat × Nat × Bool) =>
        if w.2.isEmpty then rowStood callers t w.1 else rowSeat callers t w.1 w.2
      have chain : Chain o (t.own.nested = true) t.has (rows.flatMap seat) :=
        .flat seat rows fun w _ => by
          simp only [seat]; split
          · simp only [rowStood]; split
            · exact ⟨read_fine callers w.1, trivial⟩
            · trivial
          · exact seat_chain callers w.1 w.2
      have none : ∀ c ∈ rows.flatMap seat, c.waits = [] ∧ c.later = [] := by
        intro c mem
        obtain ⟨w, _, mem⟩ := List.mem_flatMap.mp mem
        simp only [seat] at mem; split at mem
        · simp only [rowStood, rowRead] at mem
          split at mem <;> simp only [List.mem_singleton, List.not_mem_nil] at mem
          subst mem; exact ⟨rfl, rfl⟩
        · simp only [rowSeat, List.mem_cons, List.not_mem_nil, or_false] at mem
          rcases mem with rfl | rfl <;> exact ⟨rfl, rfl⟩
      obtain ⟨sat, more, _, all⟩ := charges_good limits (rows.flatMap seat) got (fun _ h => h) chain
      have own' := (charges_own limits (rows.flatMap seat) t).trans own
      have seats' := (charges_still limits (rows.flatMap seat) none t).trans seats
      have read : (charges limits t (rows.flatMap seat)).2 = true → s.own.nested = false →
          ∀ w ∈ rows, (charges limits t (rows.flatMap seat)).1.has w.1 := by
        intro ok outer w mem
        have there (c : Charge) (at_ : c ∈ seat w) (reads : c.reads = t.at w.1) :
            (charges limits t (rows.flatMap seat)).1.has w.1 := by
          rcases at_or t w.1 with h | h
          · exact all ok c (List.mem_flatMap.mpr ⟨w, mem, at_⟩) w.1 (reads ▸ h)
          · exact more w.1 (.inr h)
        rcases covered outer w mem with h | h
        · let flush := !t.own.nested && owes callers t (.flush w.1)
          let first : Charge :=
            { spends := oneRead w.1, reads := t.at w.1, releases := when flush (oneRead w.1) }
          cases empty : w.2.isEmpty
          · exact there first
              (by simp only [seat, empty, rowSeat]; exact List.mem_cons_self) rfl
          · exact there (rowRead callers t w.1)
              (by simp only [seat, empty, ite_true, rowStood, h]; exact List.mem_cons_self) rfl
        · exact more w.1 h
      change Good none_ { (charges limits t (rows.flatMap seat)).1 with
          seats := if (charges limits t (rows.flatMap seat)).2 then .queued [] else .refused } ∧
        (∀ r, s.has r → (charges limits t (rows.flatMap seat)).1.has r) ∧ _
      refine ⟨?_, fun r h => more r (grows r h), own', fun h => by simp only at h ⊢; rw [ite_eq_left h]⟩
      cases ok : (charges limits t (rows.flatMap seat)).2 with
      | false => exact shut _ sat own'
      | true =>
        refine { sat with asked := fun r h => .inl ?_ }
        rcases sat.asked r h with h | ⟨_, h⟩ | ⟨n, w, mem, same⟩
        · exact h
        · rw [seats'] at h; exact absurd h (by simp [Seats.awaits])
        · exact same ▸ read ok n w mem

theorem settles_good (good : Good none_ s) (c : Call) :
    Good none_ (c.settles limits callers s).1 ∧
      (∀ r, s.has r → (c.settles limits callers s).1.has r) ∧
      (c.fate ≠ .start → (c.settles limits callers s).2 = true →
        (c.settles limits callers s).1.seats = .queued []) := by
  obtain ⟨sat, grows, _, seats⟩ := settle_good limits callers good
  simp only [Call.settles]
  split
  · next h => exact ⟨good, fun _ h => h, fun n => absurd h n⟩
  · split
    · next ok =>
      have fine : Fine (settle limits callers s).1.has none_
          ((settle limits callers s).1.own.nested = true)
          (turn callers (settle limits callers s).1 c.module) := by
        refine ⟨fun x mem => ?_, nofun, rfl, fun r mem => ?_, nofun⟩
        · rw [List.mem_singleton.mp mem]; exact ⟨Nat.le_refl _, fun _ => rfl⟩
        · exact absurd (congrArg Span.index (List.mem_singleton.mp mem)) (by simp [Span.row, Span.module])
      refine ⟨(charge_good limits sat _ fine).1,
        fun r h => (charge_keeps limits _ _).1 r (grows r h), fun _ _ => ?_⟩
      rw [still limits _ _ rfl rfl]; exact seats ok
    · exact ⟨sat, grows, fun _ h => by simp at h⟩

/-- Every row a nested call's caller was asked for, the transaction has as the call starts. -/
theorem enter_good {t : State} {within : Limits} (good : Good none_ s) (c : Call)
    (ok : c.starts limits (c.settles limits callers s) = (t, .ok within)) :
    Good none_ t.enter ∧ (∀ r, (c.settles limits callers s).1.has r → t.enter.has r) := by
  obtain ⟨sat, _, seats⟩ := settles_good limits callers good c
  generalize c.settles limits callers s = settled at *
  obtain ⟨u, seated⟩ := settled
  simp only [Call.starts] at ok
  split at ok
  · simp at ok
  · next fate =>
    split at ok
    · simp at ok
    · next h =>
      split at ok
      · simp at ok
      · simp only [Prod.mk.injEq] at ok
        obtain ⟨rfl, _⟩ := ok
        have seats := seats fate (by simpa using h)
        dsimp only at sat seats
        refine ⟨⟨sat.scans, sat.reads, sat.agree, nofun, fun r h => .inl ?_⟩, fun _ h => h⟩
        rcases sat.asked r h with h | ⟨_, h⟩ | h
        · exact h
        · rw [seats] at h; exact absurd h (by simp [Seats.awaits])
        · exact absurd h id

theorem close_good (c : Call) (e : End) (good : Good none_ e.state) :
    Good none_ (close limits callers c e).state ∧
      (∀ r, e.state.has r → (close limits callers c e).state.has r) ∧
      (close limits callers c e).state.own.nested = e.state.own.nested := by
  obtain ⟨sat, grows, own, _⟩ := settle_good limits callers good
  have crossed := charge_good limits sat { spends := c.crossing } (quiet_fine rfl rfl nofun)
  have keeps := charge_keeps limits (settle limits callers e.state).1 { spends := c.crossing }
  have owned := charge_own limits (settle limits callers e.state).1 { spends := c.crossing }
  simp only [close]
  split
  · split
    · exact ⟨good, fun _ h => h, rfl⟩
    · split
      · exact ⟨sat, grows, own⟩
      · split <;>
          exact ⟨crossed.1, fun r h => keeps.1 r (grows r h), owned.trans own⟩
  · exact ⟨good, fun _ h => h, rfl⟩

theorem starts_error {t : State} {at_ : Boundary} (c : Call) (settled : State × Bool)
    (h : c.starts limits settled = (t, .error at_)) : t = settled.1 := by
  simp only [Call.starts] at h
  (repeat' split at h) <;> simp_all

end

/-- What holds of a function holds after whatever it does, so of every function of every run. -/
theorem known (t : Tree) : ∀ limits callers s, Good none_ s → Top limits s → t.whole →
    Good none_ (framed limits callers s t).state ∧
      (∀ r, s.has r → (framed limits callers s t).state.has r) ∧
      (framed limits callers s t).state.own.nested = s.own.nested := by
  induction t with
  | done | throw | lost => intro _ _ _ good _ _; exact ⟨good, fun _ h => h, rfl⟩
  | op o caught rest ih =>
    intro limits callers s good top whole
    obtain ⟨one, grows⟩ := op_good limits callers good top o whole.1
    have own := charges_own limits (o.charges callers s) s
    simp only [framed]
    split
    · obtain ⟨a, b, d⟩ := ih limits callers _ one (fun n => top (own ▸ n)) whole.2
      exact ⟨a, fun r h => b r (grows r h), d.trans own⟩
    · exact ⟨one, grows, own⟩
  | call c body rest ihb ihr =>
    intro limits callers s good top whole
    obtain ⟨sat, grows, _⟩ := settles_good limits callers good c
    have own := settles_own limits callers s c
    rw [framed_call]
    /- What the call leaves, its caller has. -/
    have left : (ended limits callers s c body).state = (c.settles limits callers s).1 ∨
        (Good none_ (ended limits callers s c body).state ∧
          (∀ r, (c.settles limits callers s).1.has r → (ended limits callers s c body).state.has r) ∧
          (ended limits callers s c body).state.own.nested = true) := by
      cases ok : c.starts limits (c.settles limits callers s) with
      | mk t starts =>
        cases starts with
        | error at_ =>
          left; rw [ended_error _ _ _ _ _ _ _ ok]
          exact starts_error limits c _ ok
        | ok within =>
          right; rw [ended_ok _ _ _ _ _ _ _ ok]
          obtain ⟨entered, kept⟩ := enter_good limits callers good c ok
          obtain ⟨a, b, d⟩ := ihb within ((c.settles limits callers s).1.facts :: callers) t.enter
            entered (fun n => absurd n (by simp [State.enter])) whole.1
          obtain ⟨e, f, g⟩ := close_good within ((c.settles limits callers s).1.facts :: callers) c _ a
          exact ⟨e, fun r h => f r (b r (kept r h)), g.trans d⟩
    generalize ended limits callers s c body = e at *
    generalize c.settles limits callers s = settled at *
    obtain ⟨u, seated⟩ := settled
    dsimp only at sat grows own left ⊢
    have has : ∀ r, u.has r → e.state.has r := by
      rcases left with h | h
      · intro r h'; rw [h]; exact h'
      · exact h.2.1
    have back : Good none_ (u.back e.state) := by
      rcases left with h | ⟨h, _, n⟩
      · rw [h, back_self]; exact sat
      · exact ⟨h.scans, h.reads, h.agree, fun r e' mem => (sat.knows r e' mem).mono (has r),
          fun r h' => (h.asked r h').imp id fun h' => by
            rcases h' with h' | h'
            · rw [n] at h'; exact absurd h'.1 (by decide)
            · exact .inr h'⟩
    have joined : Good none_ (u.join e.state) := by
      have knows : ∀ r e', (r, e') ∈ (u.own.join e.state.own).knows →
          Entry.stands e' (e.state.has r) (u.own.nested = true) := by
        intro r e' mem
        rcases List.mem_append.mp mem with mem | mem
        · obtain ⟨_, _, same⟩ := List.mem_map.mp mem
          simp only [Prod.mk.injEq] at same; rw [← same.2]; trivial
        · exact (sat.knows r e' mem).mono (has r)
      rcases left with h | ⟨h, _, n⟩
      · rw [h] at knows ⊢
        exact ⟨sat.scans, sat.reads, sat.agree, knows, sat.asked⟩
      · exact ⟨h.scans, h.reads, h.agree, knows, fun r h' => (h.asked r h').imp id fun h' => by
          rcases h' with h' | h'
          · rw [n] at h'; exact absurd h'.1 (by decide)
          · exact .inr h'⟩
    have onward (v : State) (good : Good none_ v) (sub : ∀ r, u.has r → v.has r)
        (n : v.own.nested = u.own.nested) :
        Good none_ (framed limits callers v rest).state ∧
          (∀ r, s.has r → (framed limits callers v rest).state.has r) ∧
          (framed limits callers v rest).state.own.nested = s.own.nested := by
      obtain ⟨a, b, d⟩ := ihr limits callers v good (fun h => top (own ▸ n ▸ h)) whole.2
      exact ⟨a, fun r h => b r (sub r (grows r h)), d.trans (n.trans own)⟩
    (repeat' split) <;> first
      | exact onward _ joined has rfl
      | exact onward _ back has rfl
      | exact ⟨joined, fun r h => has r (grows r h), own⟩
      | exact ⟨back, fun r h => has r (grows r h), own⟩

/-- So of a whole record, and of a stale query, which runs on a snapshot of its own that has read
nothing and leaves its caller's sets as they were (`docs/spec/runtime/meta.yaml`, Uncharged). -/
theorem known_run (convex : Metric → Option Nat) (t : Tree) (whole : t.whole) :
    Good none_ (run convex t).state ∧
      ∀ limits, Good none_ (framed limits [] { own := { nested := true } } t).state := by
  have empty : Ranges [] := ⟨fun _ mem => absurd mem List.not_mem_nil, .nil,
    fun _ mem => absurd mem List.not_mem_nil⟩
  have fresh : Good none_ { own := { nested := true } } :=
    ⟨empty, empty, rfl, fun _ _ mem => absurd mem List.not_mem_nil, fun _ h => by simp [hit] at h⟩
  have start : Good none_ State.first :=
    ⟨⟨fun x mem _ => by rw [List.mem_singleton.mp mem]; rfl, by simp [State.first],
        fun x mem => by rw [List.mem_singleton.mp mem]; exact Nat.le_refl _⟩,
      empty, rfl, fun _ _ mem => absurd mem List.not_mem_nil, fun r h => by
        simp [State.first, hit, Span.meets, Span.row, Span.module] at h⟩
  refine ⟨?_, fun limits => (known t limits [] _ fresh (fun n => absurd n (by decide)) whole).1⟩
  have := (known t { handed := fun _ => none, convex } [] .first start (fun _ _ => rfl) whole).1
  simp only [run]; split <;> exact this

/-- Handing every call one more range, or any number, lets a record past none of Convex's limits:
one that answers is within them all, of all the transaction read and the push is yet to. -/
def _root_.Embedded.Framed.Tree.lend (more : Nat) : Tree → Tree
  | .op o caught rest => .op o caught (rest.lend more)
  | .call c body rest => .call { c with handed := fun m =>
      if m = .databaseQueries then (c.handed m).map (· + more) else c.handed m }
      (body.lend more) (rest.lend more)
  | t => t

theorem lent (convex : Metric → Option Nat) (more : Nat) (t : Tree)
    (answered : (run convex (t.lend more)).outcome = .answered) :
    Limits.hold { handed := fun _ => none, convex } (run convex (t.lend more)).state = true :=
  completes convex _ answered

end Embedded.Framed.Known
