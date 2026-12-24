import Spec.storage.lifecycle.Copied

/-!
# What the kept items survive

The model of the items a store keeps in its outbox (`docs/spec/storage/outbox.md, Items, Kept,
Compact, Rot, Left, Restored`): each local row and `rejected` revision is a key whose item rides
the commit that writes it, as a record in the file of calls, and a compaction moves the newest
item of each key into the kept file its index names. A key's value is the newest item that
reaches it (`last`, `look`): a `row` sets it and a `gone` unsets it, as a `cleared` of its
partition does among the items the commits wrote (`Point.all`): no record and no kept run holds a
`cleared` (`Point.Good`, `uncleared`), a clear dropping its partition's runs from the index and
laying a `gone` over each record of it in one commit (`Point.clear`).
A `rejected` revision and its `retracted` are a row and a `gone` of its own key, as kept files
and pairs are keys of their partition.

The disk is two kept files of slots (`Disk`), and an index names the slots of one in order
(`Index.runs`). A point is what one header holds (`Point`): its index, the items its file of
calls holds as records, the store as its batches leave it (`Store`: unread, or read under the
schema it holds rows to with its rows and what each partition owes), and, as ghosts, the items its
commits wrote (`all`), whether its file of calls passed rot and what the rot took that no re-keep
has yet written back (`Rot`), and the keys whose truth none could write back (`lost`). Every point a power cut may fall back to since the last fence or barrier
stays in `back`; a reopen keeps them all and names both kept files until its first fence
(`St.cut`, `docs/spec/storage/lifecycle.yaml, Copied`). A compaction or a copy stages its slots
first (`Step.append`, `Step.wipe`), any prefix of them, and lands its header after, so a cut after
any write is a `Step.cut` from a state the trace reaches. A copy is a compaction that lays the
live rows into the other kept file before the records it moves (`St.copy`), its region in the
other file of calls, so the file of calls it left behind still names the kept file copied from.
The schema is set by the setup's commit after an emptying and changed in place by a cutover
(`Step.declare`), each once a compaction moved every record, which owes a restore wherever it takes
a row an earlier schema refused; a row it refuses is kept and unwritten. The file of calls beside
the current one is one value (`Other`), so no state holds three: none, the one a compaction left
behind (`older`), or that one or the newer one left; `prior` is every other header a header a power
cut can leave may have beside it. An open falls back to the older one when the newer region does
not hold (`Step.abandon`), and reads it while the newer file is left (`Step.fallback`), every
header staying where it lies and the store's open refusing until the rejoin, after which the older
one is the one a compaction left behind again (`Step.rejoin`). An open that cannot read the older
one leaves it (`Step.leave`), the store serving from the current file, until it reads whole and is
emptied (`Step.join`). No kept file a file of calls names is emptied, so each of them is claimed
(`St.claimed`), and no step touches a slot a file of calls on disk names (`spares`).

The theorems are the asks. No row is lost or resurrected at any crash point: every header a
power cut can leave reads, from its kept runs and its records, exactly the rows its commits
wrote, wherever no item rot took stands unwritten over them (`truth`, `truth_clean`), with no
ghost reset: a compaction's claim is proved from the re-keep (`compact_truth`). A move, a
restore's reads and a copy read as what they replace (`move_look`, `copy_look`). A clear leaves
nothing of its partition to read, its index naming none of its runs (`cleared_drops`), and that
index and every later move's keep the copy due until a copy lands (`cleared_due`, `clears_stay`), and after that copy, the next compaction and their fences
neither kept file holds a slot that is not a live row or an item the copy's compaction or the next
laid (`copied_clean`, `cleared_gone`). A rot's re-keep is the compaction that
drops the rotted frame: it writes back every row the store manages (`rekeep_holds`), loses only
what an unread store or a schema that refuses a row cannot write back (`rekeep_loses`), and
never repeats until rot strikes again or an open falls back (`rekeep_once`). A restore writes each declared row as its
commits left it (`restore_holds`), and never one deleted since the store owed it
(`skipped_gone`). An emptying is done again until its setup's commit, whatever cut falls between
(`empties_again`, `empty_back`). While a file of calls is left nothing reads a kept run or
changes a kept file (`left_reads`). Each copy costs what the moves since the last laid
(`copy_cost`).
-/

namespace Embedded.Shelf
open Spec.storage.lifecycle

structure Key where
  part : Nat
  id : Nat
  deriving DecidableEq, Repr

inductive Item where
  | row (k : Key) (v : Int)
  | gone (k : Key)
  | cleared (p : Nat)
  deriving DecidableEq, Repr

namespace Item

def key? : Item → Option Key
  | row k _ => some k
  | gone k => some k
  | cleared _ => none

def affects : Item → Key → Bool
  | row j _, k => decide (j = k)
  | gone j, k => decide (j = k)
  | cleared p, k => decide (p = k.part)

def value : Item → Option Int
  | row _ v => some v
  | _ => none

def part : Item → Nat
  | row k _ => k.part
  | gone k => k.part
  | cleared p => p

def isRow : Item → Bool
  | row _ _ => true
  | _ => false

theorem affects_part {x : Item} {k : Key} (h : x.affects k) : x.part = k.part := by
  cases x <;> simp_all [affects, part]

theorem affects_key {x : Item} {j k : Key} (h : x.key? = some j) :
    x.affects k = decide (j = k) := by
  cases x <;> simp_all [key?, affects]

end Item

/-- The newest item of `xs` that reaches `k`. -/
def last (k : Key) : List Item → Option Item
  | [] => none
  | x :: xs =>
    match last k xs with
    | some y => some y
    | none => if x.affects k then some x else none

/-- `k`'s value after `xs`, from nothing. -/
def look (xs : List Item) (k : Key) : Option Int := (last k xs).bind Item.value

theorem last_none {k : Key} {xs : List Item} :
    last k xs = none ↔ ∀ x ∈ xs, x.affects k = false := by
  induction xs with
  | nil => simp [last]
  | cons x xs ih =>
    simp only [last, List.mem_cons, forall_eq_or_imp]
    cases h : last k xs <;> simp_all

theorem last_some {k : Key} {xs : List Item} {y : Item} (h : last k xs = some y) :
    y ∈ xs ∧ y.affects k := by
  induction xs with
  | nil => simp [last] at h
  | cons x xs ih =>
    simp only [last] at h
    cases e : last k xs with
    | some z => simp_all
    | none =>
      simp only [e] at h
      split at h <;> simp_all

theorem last_append (k : Key) (xs ys : List Item) :
    last k (xs ++ ys) = (last k ys).or (last k xs) := by
  induction xs with
  | nil => cases h : last k ys <;> simp [last, h]
  | cons x xs ih =>
    simp only [List.cons_append, last, ih]
    cases h : last k ys <;> cases h' : last k xs <;> simp

theorem look_append {xs ys : List Item} {k : Key} (h : look xs k = look ys k) (zs : List Item) :
    look (xs ++ zs) k = look (ys ++ zs) k := by
  simp only [look, last_append] at *
  cases last k zs <;> simp_all

theorem last_filter {k : Key} {f : Item → Bool} {xs : List Item}
    (h : ∀ x, x.affects k → f x) : last k (xs.filter f) = last k xs := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    by_cases fx : f x
    · simp only [List.filter_cons, fx, ite_true, last, ih]
    · have : x.affects k = false := by
        cases e : x.affects k
        · rfl
        · exact absurd (h x e) fx
      simp only [List.filter_cons, fx, last, this]
      cases h2 : last k xs <;> simp [ih, h2]

theorem last_filter_none {k : Key} {f : Item → Bool} {xs : List Item}
    (h : ∀ x, x.affects k → f x = false) : last k (xs.filter f) = none := by
  rw [last_none]
  intro x hx
  have ⟨mem, fx⟩ := List.mem_filter.mp hx
  cases e : x.affects k
  · rfl
  · simp_all

/-- Whether a later item of `xs` stands over `x`; a `cleared`, which no record is, is never laid. -/
def stale (x : Item) (xs : List Item) : Bool :=
  match x.key? with
  | none => true
  | some j => xs.any (·.affects j)

/-- What a move lays of `xs`, `keep` choosing among the newest items: each key's newest. -/
def lay (keep : Item → Bool) : List Item → List Item
  | [] => []
  | x :: xs => if stale x xs || !keep x then lay keep xs else x :: lay keep xs

theorem stale_of_key {x : Item} {xs : List Item} {j k : Key} (hj : x.key? = some j)
    (ax : x.affects k) : stale x xs = (last k xs).isSome := by
  have jk : j = k := by simpa [Item.affects_key hj] using ax
  subst jk
  simp only [stale, hj]
  cases e : last j xs with
  | none =>
    simp only [Option.isSome_none, List.any_eq_false]
    intro y hy; simp [last_none.mp e y hy]
  | some y =>
    simp only [Option.isSome_some, List.any_eq_true]
    exact ⟨y, (last_some e).1, (last_some e).2⟩

theorem stale_of_none {x : Item} {xs : List Item} (h : x.key? = none) : stale x xs = true := by
  simp [stale, h]

theorem last_lay (keep : Item → Bool) (k : Key) (xs : List Item) :
    last k (lay keep xs) = (last k xs).filter (fun y => y.key?.isSome && keep y) := by
  induction xs with
  | nil => simp [lay, last]
  | cons x xs ih =>
    cases e : last k xs with
    | none =>
      have ih' : last k (lay keep xs) = none := by simp [ih, e]
      by_cases ax : x.affects k = true
      · cases kx : x.key? with
        | none =>
          simp [lay, stale_of_none kx, ih', last, e, ax, kx, Option.filter_some]
        | some j =>
          have st := stale_of_key (xs := xs) kx ax
          rw [e] at st
          cases kp : keep x <;> simp [lay, st, kp, ih', last, e, ax, kx, Option.filter_some]
      · have ax' : x.affects k = false := by simpa using ax
        by_cases A : (stale x xs || !keep x) = true
        · simp [lay, A, ih', last, e, ax']
        · simp [lay, A, last, ih', e, ax']
    | some y =>
      by_cases A : (stale x xs || !keep x) = true
      · simp only [lay, A, ite_true, ih, e, last]
      · simp only [lay, A, last, e]
        cases g : (y.key?.isSome && keep y)
        · have ax : x.affects k = false := by
            cases ax : x.affects k
            · rfl
            · exfalso
              cases kx : x.key? with
              | none => simp [stale_of_none kx] at A
              | some j =>
                have st := stale_of_key (xs := xs) kx ax
                simp [st, e] at A
          simp [last, ih, e, Option.filter_some, g, ax]
        · simp [last, ih, e, Option.filter_some, g]

/-- A move: the runs the index names, then each newest record. -/
def moved (named calls : List Item) : List Item := named ++ lay (fun _ => true) calls

theorem move_look (named : List Item) {calls : List Item} (u : ∀ x ∈ calls, x.key?.isSome)
    (k : Key) : look (moved named calls) k = look (named ++ calls) k := by
  simp only [moved, look, last_append, last_lay]
  cases e : last k calls with
  | none => simp
  | some y => simp [Option.filter_some, u y (last_some e).1]

/-- The `gone`s a clear of partition `p` lays over its records: one for each key they hold. -/
def gones (p : Nat) (calls : List Item) : List Item :=
  ((calls.filterMap Item.key?).filter (fun k => k.part = p)).map .gone

theorem gones_mem {p : Nat} {calls : List Item} {x : Item} (m : x ∈ gones p calls) :
    ∃ k, x = .gone k ∧ k.part = p ∧ ∃ y ∈ calls, y.key? = some k := by
  simp only [gones, List.mem_map, List.mem_filter, List.mem_filterMap, decide_eq_true_eq] at m
  obtain ⟨k, ⟨⟨y, my, ky⟩, kp⟩, e⟩ := m
  exact ⟨k, e.symm, kp, y, my, ky⟩

/-- A clear's `gone`s reach no row of another partition. -/
theorem gones_other {p : Nat} (calls : List Item) {k : Key} (n : k.part ≠ p) :
    ∀ x ∈ gones p calls, x.affects k = false := by
  intro x m
  obtain ⟨j, e, jp, _⟩ := gones_mem m
  subst e
  simp only [Item.affects, decide_eq_false_iff_not]
  intro jk; subst jk; exact n jp

/-- What a clear leaves of its partition reads as nothing. -/
theorem gones_look {p : Nat} {named calls : List Item} {k : Key} (kp : k.part = p)
    (n : ∀ x ∈ named, x.affects k = false) (u : ∀ x ∈ calls, x.key?.isSome) :
    look (named ++ (calls ++ gones p calls)) k = none := by
  simp only [look, last_append, last_none.mpr n, Option.or_none]
  cases g : last k (gones p calls) with
  | some y =>
    obtain ⟨j, e, _⟩ := gones_mem (last_some g).1
    subst e; rfl
  | none =>
    cases c : last k calls with
    | none => rfl
    | some y =>
      exfalso
      have ⟨my, ay⟩ := last_some c
      obtain ⟨j, kj⟩ := Option.isSome_iff_exists.mp (u y my)
      have jk : j = k := by simpa [Item.affects_key kj] using ay
      subst jk
      have : Item.gone j ∈ gones p calls := by
        simp only [gones, List.mem_map, List.mem_filter, List.mem_filterMap, decide_eq_true_eq]
        exact ⟨j, ⟨⟨y, my, kj⟩, kp⟩, rfl⟩
      have := last_none.mp g _ this
      simp [Item.affects] at this

/-- A copy lays each live row alone. -/
def copied (named : List Item) : List Item := lay Item.isRow named

theorem copy_look (named : List Item) (k : Key) : look (copied named) k = look named k := by
  simp only [copied, look, last_lay]
  cases last k named with
  | none => rfl
  | some y => cases y <;> simp [Option.filter_some, Item.key?, Item.isRow, Item.value]

/-- A kept index: the file it names, its runs as that file's slots in order, the items the last
copy laid and the moves since laid (`docs/spec/storage/outbox.md, Compact`), and the partitions a
clear dropped whose bytes a copy must still take (`cleared_due`). -/
structure Index where
  file : Bool
  runs : List Nat
  laid : Nat
  moves : Nat
  clears : List Nat

/-- The two kept files, `false` and `true`: what each slot holds and the first slot no write
reached. -/
structure Disk where
  slot : Bool → Nat → Option Item
  top : Bool → Nat

theorem filterMap_eq {α β : Type} {f g : α → Option β} :
    ∀ {l : List α}, (∀ x ∈ l, f x = g x) → l.filterMap f = l.filterMap g
  | [], _ => rfl
  | x :: xs, h => by
    simp only [List.filterMap_cons, h x (by simp),
      filterMap_eq (fun y hy => h y (List.mem_cons_of_mem x hy))]

namespace Disk

def named (d : Disk) (i : Index) : List Item := i.runs.filterMap (d.slot i.file)

/-- `x` laid at the end of file `f`. -/
def write (d : Disk) (f : Bool) (x : Item) : Disk where
  slot g n := if g = f ∧ n = d.top f then some x else d.slot g n
  top g := if g = f then d.top f + 1 else d.top g

def writes (d : Disk) (f : Bool) : List Item → Disk
  | [] => d
  | x :: xs => (d.write f x).writes f xs

/-- File `f` emptied. -/
def wipe (d : Disk) (f : Bool) : Disk where
  slot g n := if g = f then none else d.slot g n
  top g := if g = f then 0 else d.top g

/-- Every slot `i` names lies below its file's top. -/
def Below (d : Disk) (i : Index) : Prop := ∀ r ∈ i.runs, r < d.top i.file

theorem write_named {d : Disk} {i : Index} (h : d.Below i) (f : Bool) (x : Item) :
    (d.write f x).named i = d.named i := by
  simp only [named, write]
  apply filterMap_eq
  intro r hr
  have := h r hr
  by_cases e : i.file = f
  · subst e; simp; omega
  · simp [e]

theorem write_below {d : Disk} {i : Index} (h : d.Below i) (f : Bool) (x : Item) :
    (d.write f x).Below i := by
  intro r hr
  have := h r hr
  simp only [write]
  split <;> simp_all <;> omega

theorem writes_named {d : Disk} {i : Index} (h : d.Below i) (f : Bool) (xs : List Item) :
    (d.writes f xs).named i = d.named i ∧ (d.writes f xs).Below i := by
  induction xs generalizing d with
  | nil => exact ⟨rfl, h⟩
  | cons x xs ih =>
    have := ih (write_below h f x)
    simp only [writes]
    exact ⟨this.1.trans (write_named h f x), this.2⟩

theorem writes_top (d : Disk) (f g : Bool) (xs : List Item) :
    (d.writes f xs).top g = if g = f then d.top f + xs.length else d.top g := by
  induction xs generalizing d with
  | nil => by_cases e : g = f <;> simp [writes, e]
  | cons x xs ih =>
    simp only [writes, ih, write]
    by_cases e : g = f <;> simp [e] <;> omega

/-- The slots a write of `xs` at the end of file `f` lays, named after `rs`. -/
theorem writes_tail {d : Disk} (f : Bool) (rs : List Nat) (hr : ∀ r ∈ rs, r < d.top f)
    (xs : List Item) (l m : Nat) (c : List Nat) :
    (d.writes f xs).named ⟨f, rs ++ List.range' (d.top f) xs.length, l, m, c⟩ =
      d.named ⟨f, rs, l, m, c⟩ ++ xs := by
  induction xs generalizing d rs with
  | nil => simp [writes, named]
  | cons x xs ih =>
    have hr' : ∀ r ∈ rs ++ [d.top f], r < (d.write f x).top f := by
      intro r h
      simp only [write, ite_true]
      rcases List.mem_append.mp h with h | h
      · have := hr r h; omega
      · simp at h; omega
    have step := ih (d := d.write f x) (rs ++ [d.top f]) hr'
    have top : (d.write f x).top f = d.top f + 1 := by simp [write]
    rw [top] at step
    simp only [writes, List.length_cons, List.range'_succ, List.append_assoc,
      List.singleton_append] at step ⊢
    rw [step]
    have below : d.Below ⟨f, rs, l, m, c⟩ := hr
    have := write_named below f x
    simp only [named, List.filterMap_append, List.filterMap_cons, List.filterMap_nil] at this ⊢
    rw [this]
    simp [write]

theorem wipe_named {d : Disk} {i : Index} {f : Bool} (h : i.file ≠ f) :
    (d.wipe f).named i = d.named i ∧ ((d.wipe f).Below i ↔ d.Below i) := by
  simp [named, wipe, Below, h]

/-- The runs of `i` whose items `p` keeps. -/
def keep (d : Disk) (i : Index) (p : Item → Bool) : List Nat :=
  i.runs.filter (fun r => (d.slot i.file r).any p)

theorem keep_named (d : Disk) (i : Index) (p : Item → Bool) (l m : Nat) (c : List Nat) :
    d.named ⟨i.file, d.keep i p, l, m, c⟩ = (d.named i).filter p := by
  simp only [named, keep]
  induction i.runs with
  | nil => rfl
  | cons r rs ih =>
    simp only [List.filter_cons]
    cases e : d.slot i.file r with
    | none => simp [e, ih]
    | some x => cases px : p x <;> simp [e, px, ih]

theorem keep_sub (d : Disk) (i : Index) (p : Item → Bool) : ∀ r ∈ d.keep i p, r ∈ i.runs :=
  fun _ h => (List.mem_filter.mp h).1

end Disk

namespace Item

/-- Whether `x` stands over `y` whatever comes between: a row or a `gone` over every item of its
key, a `cleared` over every item of its partition. -/
def over : Item → Item → Bool
  | row j _, y => decide (y.key? = some j)
  | gone j, y => decide (y.key? = some j)
  | cleared p, y => decide (y.part = p)

theorem over_affects {x y : Item} {k : Key} (o : x.over y = true) (a : y.affects k = true) :
    x.affects k = true := by
  cases x <;> cases y <;> simp_all [over, affects, key?, part]

end Item

/-- What a partition owes: nothing, or a restore, holding the ids of the rows deleted since it
began, which the restore writes no more (`docs/spec/storage/outbox.md, Restored`). -/
inductive Debt where
  | settled
  | owed (skipped : List Nat)

namespace Debt

def owes : Debt → Bool
  | settled => false
  | owed _ => true

def holds : Debt → Nat → Bool
  | settled, _ => false
  | owed s, i => decide (i ∈ s)

/-- A delete of row `i`: a restore owed skips it, its id held once. -/
def skip : Debt → Nat → Debt
  | settled, _ => settled
  | owed s, i => if i ∈ s then owed s else owed (i :: s)

/-- A write of row `i`: a restore owed no longer skips it, since the row stands again. -/
def unskip : Debt → Nat → Debt
  | settled, _ => settled
  | owed s, i => owed (s.filter (· ≠ i))

@[simp] theorem skip_owes (d : Debt) (i : Nat) : (d.skip i).owes = d.owes := by
  cases d with
  | settled => rfl
  | owed s => by_cases m : i ∈ s <;> simp [skip, owes, m]

@[simp] theorem unskip_owes (d : Debt) (i : Nat) : (d.unskip i).owes = d.owes := by
  cases d <;> rfl

@[simp] theorem skip_holds (d : Debt) (i j : Nat) :
    (d.skip i).holds j = (d.holds j || (d.owes && decide (i = j))) := by
  cases d with
  | settled => rfl
  | owed s =>
    by_cases m : i ∈ s
    · by_cases e : i = j
      · subst e; simp [skip, holds, owes, m]
      · simp [skip, holds, owes, m, e]
    · by_cases e : i = j
      · subst e; simp [skip, holds, owes, m]
      · simp [skip, holds, owes, m, e, Ne.symm e]

@[simp] theorem unskip_holds (d : Debt) (i j : Nat) :
    (d.unskip i).holds j = (d.holds j && decide (i ≠ j)) := by
  cases d with
  | settled => rfl
  | owed s => by_cases e : i = j <;> simp [unskip, holds, e, Ne.symm, eq_comm]

/-- A restore owed, by a schema change that takes rows an earlier schema refused: the ids a
restore owed already skips stay skipped. -/
def owe : Debt → Debt
  | settled => owed []
  | owed s => owed s

@[simp] theorem owe_owes (d : Debt) : d.owe.owes = true := by cases d <;> rfl

@[simp] theorem owe_holds (d : Debt) (i : Nat) : d.owe.holds i = d.holds i := by
  cases d <;> rfl

/-- A skip holds each id once and grows the set by at most the row it deleted. -/
theorem skip_bound {s : List Nat} (n : s.Nodup) (i : Nat) :
    match (owed s).skip i with
    | owed t => t.Nodup ∧ t.length ≤ s.length + 1
    | settled => False := by
  by_cases m : i ∈ s <;> simp [skip, m, n]

end Debt

/-- Whether a file of calls passed rot: not, or so, holding what the rot took that no re-keep has
yet written back (`docs/spec/storage/outbox.md, Rot`). -/
inductive Rot where
  | clean
  | passed (torn : List Item)

namespace Rot

/-- A commit of `x`: it stands over what rot took of its key or partition. -/
def put (x : Item) : Rot → Rot
  | clean => clean
  | passed t => passed (t.filter (fun y => !x.over y))

end Rot

/-- The store as a header's batches leave it: one this build cannot read, holding nothing and
owing a restore in every partition, or one read under schema `decl`, its local rows and what each
partition owes (`docs/spec/storage/outbox.md, Recovery, Restored`). -/
inductive Store where
  | unread
  | read (decl : Key → Bool) (rows : Key → Option Int) (debt : Nat → Debt)

namespace Store

def readable : Store → Bool
  | unread => false
  | read .. => true

def rows : Store → Key → Option Int
  | unread => fun _ => none
  | read _ r _ => r

def debt : Store → Nat → Debt
  | unread => fun _ => .owed []
  | read _ _ b => b

def decl : Store → Key → Bool
  | unread => fun _ => false
  | read d _ _ => d

/-- A commit of `x`, which only a store this build reads takes. -/
def put (x : Item) : Store → Store
  | unread => unread
  | read d r b => read d (fun k => if x.affects k then x.value else r k) (fun p => match x with
      | .row j _ => if j.part = p then (b p).unskip j.id else b p
      | .gone j => if j.part = p then (b p).skip j.id else b p
      | .cleared c => if c = p then .settled else b p)

/-- A schema change in place to `decl`: the store keeps only the rows it takes, and each
partition `owe` names owes a restore. -/
def declare (decl : Key → Bool) (owe : Nat → Bool) : Store → Store
  | unread => unread
  | read _ r b => read decl (fun k => if decl k then r k else none)
      (fun p => if owe p then (b p).owe else b p)

/-- A restore's write of `k` with value `v`. -/
def write (k : Key) (v : Option Int) : Store → Store
  | unread => unread
  | read d r b => read d (fun j => if j = k then v else r j) b

/-- The end of what partition `p` owes. -/
def settle (p : Nat) : Store → Store
  | unread => unread
  | read d r b => read d r (fun c => if c = p then .settled else b c)

end Store

/-- What one header a power cut can leave holds: its kept index, the items its file of calls
holds as records, the store as its batches leave it, and, as ghosts, the items every commit
wrote, whether its file of calls passed rot and what the rot took, and the keys a re-keep could
not write back, the store being unread or not their truth (`lost`), each until a later commit
reaches it. -/
structure Point where
  index : Index
  calls : List Item
  state : Store
  all : List Item
  rot : Rot
  lost : Key → Bool

namespace Point

def readable (q : Point) : Bool := q.state.readable

def store (q : Point) : Key → Option Int := q.state.rows

def debt (q : Point) : Nat → Debt := q.state.debt

def decl (q : Point) : Key → Bool := q.state.decl

def rotted (q : Point) : Bool :=
  match q.rot with
  | .clean => false
  | .passed _ => true

def torn (q : Point) : List Item :=
  match q.rot with
  | .clean => []
  | .passed t => t

/-- Rot not passed holds nothing it took. -/
theorem torn_clean {q : Point} (r : q.rotted = false) : q.torn = [] := by
  unfold rotted at r; unfold torn; split <;> simp_all

/-- An unread store holds nothing, owes a restore in every partition and skips no row. -/
theorem unread_store {q : Point} (r : q.readable = false) (k : Key) :
    q.store k = none ∧ (q.debt k.part).owes = true ∧ (q.debt k.part).holds k.id = false := by
  unfold readable at r; unfold store debt
  cases e : q.state <;> simp_all [Store.readable, Store.rows, Store.debt, Debt.owes, Debt.holds]

def owes (q : Point) (p : Nat) : Bool := (q.debt p).owes

def passed (q : Point) (k : Key) : Bool := (q.debt k.part).holds k.id

def view (q : Point) (d : Disk) : List Item := d.named q.index ++ q.calls

/-- No item a re-keep could not write back stands over `k`. -/
def Kept (q : Point) (k : Key) : Prop := q.lost k = false

/-- No item rot took stands unwritten over `k`. -/
def Whole (q : Point) (k : Key) : Prop := (∀ x ∈ q.torn, x.affects k = false) ∧ q.Kept k

/-- A commit the store takes under schema `decl`: a row of a table it declares, a `gone` of a
row it holds, a clear, which is no record (`clear`). -/
def Valid (decl : Key → Bool) (q : Point) : Item → Prop
  | .row k _ => decl k = true
  | .gone k => q.store k ≠ none
  | .cleared _ => True

/-- A commit of `x`, its item riding its frame. -/
def put (q : Point) (x : Item) : Point :=
  { q with
    calls := q.calls ++ [x]
    all := q.all ++ [x]
    state := q.state.put x
    rot := q.rot.put x
    lost := fun k => q.lost k && !x.affects k }

theorem put_store {q : Point} (r : q.readable = true) (x : Item) (k : Key) :
    (q.put x).store k = if x.affects k then x.value else q.store k := by
  unfold readable at r; simp only [store, put]
  cases e : q.state <;> simp_all [Store.readable, Store.put, Store.rows]
@[simp] theorem put_all (q : Point) (x : Item) : (q.put x).all = q.all ++ [x] := rfl
@[simp] theorem put_calls (q : Point) (x : Item) : (q.put x).calls = q.calls ++ [x] := rfl
@[simp] theorem put_index (q : Point) (x : Item) : (q.put x).index = q.index := rfl
@[simp] theorem put_rotted (q : Point) (x : Item) : (q.put x).rotted = q.rotted := by
  simp only [rotted, put]; cases q.rot <;> rfl
@[simp] theorem put_readable (q : Point) (x : Item) : (q.put x).readable = q.readable := by
  simp only [readable, put]; cases q.state <;> rfl
@[simp] theorem put_torn (q : Point) (x : Item) :
    (q.put x).torn = q.torn.filter (fun y => !x.over y) := by
  simp only [torn, put]; cases q.rot <;> rfl
@[simp] theorem put_lost (q : Point) (x : Item) (k : Key) :
    (q.put x).lost k = (q.lost k && !x.affects k) := rfl
@[simp] theorem put_decl (q : Point) (x : Item) : (q.put x).decl = q.decl := by
  simp only [decl, put]; cases q.state <;> rfl

theorem put_debt {q : Point} (r : q.readable = true) (x : Item) (p : Nat) :
    (q.put x).debt p = match x with
      | .row j _ => if j.part = p then (q.debt p).unskip j.id else q.debt p
      | .gone j => if j.part = p then (q.debt p).skip j.id else q.debt p
      | .cleared c => if c = p then .settled else q.debt p := by
  unfold readable at r; simp only [debt, put]
  cases e : q.state <;> simp_all [Store.readable, Store.put, Store.debt]

theorem put_owes {q : Point} (r : q.readable = true) (x : Item) (p : Nat) :
    (q.put x).owes p = match x with
      | .cleared c => if c = p then false else q.owes p
      | _ => q.owes p := by
  simp only [owes, put_debt r]
  cases x with
  | row j => by_cases h : j.part = p <;> simp [h]
  | gone j => by_cases h : j.part = p <;> simp [h]
  | cleared c => by_cases cp : c = p <;> simp [cp, Debt.owes]

theorem put_passed {q : Point} (r : q.readable = true) (x : Item) (k : Key) :
    (q.put x).passed k = match x with
      | .row j _ => if j = k then false else q.passed k
      | .gone j => if j = k then q.passed k || q.owes k.part else q.passed k
      | .cleared c => if c = k.part then false else q.passed k := by
  have idne : ∀ j : Key, j ≠ k → j.part = k.part → j.id ≠ k.id :=
    fun j ne jp e => ne (by cases j; cases k; simp_all)
  simp only [passed, owes, put_debt r]
  cases x with
  | row j =>
    by_cases jk : j = k
    · subst jk; simp
    · by_cases jp : j.part = k.part
      · simp [jk, jp, idne j jk jp]
      · simp [jk, jp]
  | gone j =>
    by_cases jk : j = k
    · subst jk; simp
    · by_cases jp : j.part = k.part
      · simp [jk, jp, idne j jk jp]
      · simp [jk, jp]
  | cleared c =>
    by_cases ck : c = k.part <;> simp [ck, Debt.holds]

/-- A clear of partition `p`: in one commit, an index naming none of its runs and a `gone` over
each record of it (`docs/spec/storage/outbox.md, Kept`). -/
def clear (q : Point) (d : Disk) (p : Nat) : Point :=
  { q.put (.cleared p) with
    index := ⟨q.index.file, d.keep q.index (fun x => decide (x.part ≠ p)), q.index.laid,
      q.index.moves, q.index.clears ++ [p]⟩
    calls := q.calls ++ gones p q.calls }

/-- Whether the store is the truth of `k` a re-keep writes: the schema declares it, and its
partition owes no restore, or the store holds or deleted the row. -/
def managed (decl : Key → Bool) (q : Point) (k : Key) : Bool :=
  decl k && (!q.owes k.part || (q.store k).isSome || q.passed k)

/-- The item a re-keep writes for `k`: the store's row, or its `gone`, where the view differs. -/
def fix (decl : Key → Bool) (q : Point) (d : Disk) (k : Key) : Option Item :=
  if q.managed decl k && decide (look (q.view d) k ≠ q.store k) then
    some (match q.store k with
      | some v => .row k v
      | none => .gone k)
  else none

/-- The re-keep's items: one for each key the kept runs, the records or the store may hold
(`all` only lists them: every key the store holds is one a commit wrote). -/
def fixes (decl : Key → Bool) (q : Point) (d : Disk) : List Item :=
  ((q.view d ++ q.all).filterMap Item.key?).filterMap (q.fix decl d)

/-- What a compaction moves into the kept file: each newest record, and, past rot, the store's
rows where the view differs (`docs/spec/storage/outbox.md, Kept`). -/
def fresh (decl : Key → Bool) (q : Point) (d : Disk) : List Item :=
  lay (fun _ => true) q.calls ++ if q.rotted then q.fixes decl d else []

/-- The store emptied: unread, holding nothing, owing a restore in every partition. -/
def unread (q : Point) : Point := { q with state := .unread }

@[simp] theorem unread_readable (q : Point) : q.unread.readable = false := rfl

/-- A schema change in place to `decl`: the store keeps only the rows it takes, and each
partition `owe` names owes a restore, as every one holding a row it takes that the schema before
refused must (`docs/spec/storage/outbox.md, Restored`). -/
def declare (q : Point) (decl : Key → Bool) (owe : Nat → Bool) : Point :=
  { q with state := q.state.declare decl owe }

theorem declare_debt {q : Point} (r : q.readable = true) (decl : Key → Bool) (owe : Nat → Bool)
    (p : Nat) : (q.declare decl owe).debt p = if owe p then (q.debt p).owe else q.debt p := by
  unfold readable at r; simp only [debt, declare]
  cases e : q.state <;> simp_all [Store.readable, Store.declare, Store.debt]
theorem declare_store {q : Point} (r : q.readable = true) (decl : Key → Bool) (owe : Nat → Bool)
    (k : Key) : (q.declare decl owe).store k = if decl k then q.store k else none := by
  unfold readable at r; simp only [store, declare]
  cases e : q.state <;> simp_all [Store.readable, Store.declare, Store.rows]
theorem declare_decl {q : Point} (r : q.readable = true) (decl : Key → Bool) (owe : Nat → Bool) :
    (q.declare decl owe).decl = decl := by
  unfold readable at r; simp only [Point.decl, declare]
  cases e : q.state <;> simp_all [Store.readable, Store.declare, Store.decl]
@[simp] theorem declare_calls (q : Point) (decl : Key → Bool) (owe : Nat → Bool) :
    (q.declare decl owe).calls = q.calls := rfl
@[simp] theorem declare_torn (q : Point) (decl : Key → Bool) (owe : Nat → Bool) :
    (q.declare decl owe).torn = q.torn := rfl
@[simp] theorem declare_index (q : Point) (decl : Key → Bool) (owe : Nat → Bool) :
    (q.declare decl owe).index = q.index := rfl
@[simp] theorem declare_all (q : Point) (decl : Key → Bool) (owe : Nat → Bool) :
    (q.declare decl owe).all = q.all := rfl
@[simp] theorem declare_readable (q : Point) (decl : Key → Bool) (owe : Nat → Bool) :
    (q.declare decl owe).readable = q.readable := by
  simp only [readable, declare]; cases q.state <;> rfl
@[simp] theorem declare_rotted (q : Point) (decl : Key → Bool) (owe : Nat → Bool) :
    (q.declare decl owe).rotted = q.rotted := rfl

end Point

/-- A copy is due once the moves since the last match what it laid, or a clear dropped
its partition's runs whose bytes a kept file still holds. -/
def Index.due (i : Index) : Bool := decide (i.laid < i.moves) || !i.clears.isEmpty

/-- The file of calls beside the current one (`docs/spec/storage/outbox.md, Current, Left`): none,
emptied or abandoned; the one a compaction left behind, which a fallback can read (`older`); that
one left, a read of it failing, while the store serves from the current one (`earlier`); or the
one of the later epoch left, a read of it failing, the current header being the one a compaction
left behind, while the store's open refuses (`later`). There are two files of calls, so one value
holds the other. -/
inductive Other where
  | none
  | older (o : Point)
  | earlier (o : Point)
  | later (a : Point)

namespace Other

/-- The header a fallback can read. -/
def olders : Other → List Point
  | older o => [o]
  | _ => []

/-- The header of the file left, which its rejoin reads again. -/
def lefts : Other → List Point
  | earlier o => [o]
  | later a => [a]
  | _ => []

def map (f : Point → Point) : Other → Other
  | none => none
  | older o => older (f o)
  | earlier o => earlier (f o)
  | later a => later (f a)

def isLeft : Other → Bool
  | earlier _ => true
  | later _ => true
  | _ => false

/-- Whether the store serves: no file of calls of the later epoch is left. -/
def serves : Other → Bool
  | later _ => false
  | _ => true

theorem lefts_nil {o : Other} (l : o.isLeft = false) : o.lefts = [] := by
  cases o <;> simp_all [isLeft, lefts]

@[simp] theorem olders_map (f : Point → Point) (o : Other) :
    (o.map f).olders = o.olders.map f := by cases o <;> rfl

@[simp] theorem lefts_map (f : Point → Point) (o : Other) :
    (o.map f).lefts = o.lefts.map f := by cases o <;> rfl

end Other

/-- The outbox and the store: the kept files, the header a reopen reads and every other a power
cut can leave, the copy's gate, the file of calls beside the current one (`other`), and every
other header the file of calls beside a header in `back` may hold (`prior`). -/
structure St where
  disk : Disk
  head : Point
  back : List Point
  gate : Copied.State
  other : Other
  prior : List Point

namespace St

def points (s : St) : List Point := s.head :: s.back

/-- The headers a fallback can read: the file of calls a compaction left behind, beside the
current header or one a power cut can leave. -/
def olders (s : St) : List Point := s.other.olders ++ s.prior

/-- The headers the claims hold of: every one a power cut can leave, every one a fallback can
read, and the left one, which its rejoin reads again. -/
def claimed (s : St) : List Point := s.points ++ s.olders ++ s.other.lefts

/-- The headers of the files of calls on disk: the current one and the one beside it. -/
def files (s : St) : List Point := s.head :: (s.other.olders ++ s.other.lefts)

def put (s : St) (x : Item) : St := { s with head := s.head.put x, back := s.head :: s.back }

def clear (s : St) (p : Nat) : St :=
  { s with head := s.head.clear s.disk p, back := s.head :: s.back }

/-- A compaction: the newest records and the re-keep laid past the runs of the file its index
names, then the region's header naming those runs and them, no record and no rotted
frame in its region, over the file of calls a fallback read, which now holds the header before
it. What rot took and the re-keep could not write back is lost: every key it reached, where the
store is unread, and otherwise the keys the store is not the truth of. -/
def compact (s : St) : St :=
  let q := s.head
  let f := q.index.file
  let xs := q.fresh q.decl s.disk
  let runs := q.index.runs ++ List.range' (s.disk.top f) xs.length
  let d := s.disk.writes f xs
  let i : Index := ⟨f, runs, q.index.laid, q.index.moves + xs.length, q.index.clears⟩
  { s with
    disk := d
    head := { q with
      index := i, calls := [], rot := .clean
      lost := fun k => q.lost k ||
        (q.torn.any (·.affects k) && (!q.readable || !q.managed q.decl k)) }
    back := q :: s.back
    other := .older q
    prior := s.olders }

/-- The first half of a copy: the other kept file emptied, each live row laid into it, and the
header's index naming it, its records not yet moved. No header holds this alone. -/
def shift (s : St) : St :=
  let q := s.head
  let g := !q.index.file
  let xs := copied (s.disk.named q.index)
  { s with
    disk := (s.disk.wipe g).writes g xs
    head := { q with index := ⟨g, List.range' 0 xs.length, xs.length, 0, []⟩ }
    back := []
    gate := .Both }

/-- A copy, which a compaction runs (`docs/spec/storage/outbox.md, Compact`): the live rows laid
into the other kept file, then the records moved past them, and the region's header naming them
lands in the other file of calls, so the header before it is the file of calls the compaction left
behind, still naming the kept file copied from. -/
def copy (s : St) : St :=
  { s.shift.compact with back := s.head :: s.back, other := .older s.head, prior := s.olders }

/-- Whether a fence empties the kept file the current header does not name: no file of calls
is left and the one a compaction left behind names it neither. -/
def wipes (s : St) : Bool :=
  match s.other with
  | .none => true
  | .older o => decide (o.index.file = s.head.index.file)
  | _ => false

/-- A fence or a barrier: the current file ordered, so a power cut keeps the newest header and
the file of calls beside it, and the kept file neither names emptied unless a file of calls is
left (`docs/spec/storage/outbox.md, Compact`). -/
def fence (s : St) : St :=
  { s with
    disk := if s.wipes then s.disk.wipe (!s.head.index.file) else s.disk
    back := []
    prior := []
    gate := .One }

/-- A reopen reading header `q`: after a power cut the one it kept, after a crash the newest the
page cache holds, beside the file of calls `o` a fallback may read, or the file left, which stays
left. Until its first fence a later power cut may still fall back to any header that was a point,
so every one stays one, and both kept files are named. -/
def cut (s : St) (q : Point) (o : Other) : St :=
  { s with head := q, back := s.points, other := o, prior := s.olders, gate := .Both }

/-- A restore's write of `k`, read from the kept runs alone. -/
def restore (s : St) (k : Key) : St :=
  let q := s.head
  { s with
    head := { q with state := q.state.write k (look (s.disk.named q.index) k) }
    back := q :: s.back }

/-- The end of what partition `p` owes, the rows it deleted meanwhile forgotten. -/
def restored (s : St) (p : Nat) : St :=
  let q := s.head
  { s with
    head := { q with state := q.state.settle p }
    back := q :: s.back }

/-- The store emptied, its files deleted: no header any open reads finds it. -/
def unread (s : St) : St :=
  { s with
    head := s.head.unread
    back := s.back.map Point.unread
    other := s.other.map Point.unread
    prior := s.prior.map Point.unread }

/-- The setup's commit of a store an emptying left, under the schema `decl` it opens with, owing
a restore in every partition. -/
def empty (s : St) (decl : Key → Bool) : St :=
  { s with
    head := { s.head with state := .read decl (fun _ => none) (fun _ => .owed []) }
    back := s.head :: s.back }

/-- A schema change in place, its commit owing a restore in each partition `owe` names. -/
def declare (s : St) (decl : Key → Bool) (owe : Nat → Bool) : St :=
  { s with head := s.head.declare decl owe, back := s.head :: s.back }

/-- A read of the current file of calls failing at an open: the file a compaction left behind is
read instead, the current one left whole, and the store's open refuses
(`docs/spec/storage/outbox.md, Batch, Left`). Every header stays where it lies. -/
def fallback (s : St) (o : Point) : St :=
  { s with head := o, other := .later s.head, gate := .Both }

/-- The current file's region not holding at an open: the file a compaction left behind is the
current one, and the newer abandoned (`docs/spec/storage/outbox.md, Current`). -/
def abandon (s : St) (o : Point) : St :=
  { s with head := o, back := [], other := .none, prior := [], gate := .Both }

/-- The left file of the later epoch reading again: its header is the current one once more,
and the file a fallback read is the one a compaction left behind again. -/
def rejoin (s : St) (a : Point) : St :=
  { s with head := a, other := .older s.head, gate := .Both }

/-- A read of the file of calls a compaction left behind failing at an open: it is left whole,
named left by the current header, and the store serves from the current file. -/
def leave (s : St) (o : Point) : St :=
  { s with other := .earlier o }

/-- The left file of the earlier epoch reading again: the live calls it holds that the current
file lacks are appended to it, no item among them, and it is emptied, so the current header
stands and no fallback reads it again. -/
def join (s : St) : St :=
  { s with other := .none }

end St

/-- The steps of a store's life. Each write a compaction or a copy lays before its header is a
step of its own (`append`, `wipe`), so a power cut after any of them is a `cut` of a reachable
state. Nothing reads or rewrites a kept run while a file of calls is left, and nothing empties
or overwrites a kept file a file of calls a fallback reads names. -/
inductive Step : St → St → Prop where
  | put {s : St} {x : Item} : s.other.serves = true → s.head.readable = true →
      x.key?.isSome → s.head.Valid s.head.decl x → Step s (s.put x)
  | clear {s : St} (p : Nat) : s.other.serves = true → s.head.readable = true →
      Step s (s.clear p)
  | append {s : St} (f : Bool) (xs : List Item) : Step s { s with disk := s.disk.writes f xs }
  | wipe {s : St} {g : Bool} : s.other.isLeft = false → g ≠ s.head.index.file →
      s.gate = .One → (∀ o ∈ s.olders, o.index.file ≠ g) → Step s { s with disk := s.disk.wipe g }
  | compact {s : St} : s.other.isLeft = false → s.back = [] → Copied.Step s.gate .Move s.gate →
      Step s s.compact
  /-- A compaction that copies, once a sync made the current file the one a power cut keeps,
  into the kept file no file of calls a fallback reads names. -/
  | copy {s : St} : s.other.isLeft = false → s.back = [] →
      (∀ o ∈ s.olders, o.index.file = s.head.index.file) →
      Copied.Step s.gate .Copy .Both → Step s s.copy
  | fence {s : St} : Copied.Step s.gate .Fence .One → Step s s.fence
  /-- A reopen: the file left stays left, else the file a fallback may read is any older one. -/
  | cut {s : St} {q : Point} {o : Other} : s.other.serves = true → q ∈ s.points →
      (s.other.isLeft = true ∧ o = s.other ∨
        s.other.isLeft = false ∧ (o = .none ∨ ∃ p ∈ s.olders, o = .older p)) →
      Copied.Step s.gate .Cut .Both → Step s (s.cut q o)
  | restore {s : St} {k : Key} : s.other.isLeft = false → s.head.readable = true →
      s.head.decl k = true → s.head.owes k.part = true → s.head.store k = none →
      s.head.passed k = false → Step s (s.restore k)
  | restored {s : St} {p : Nat} : s.other.isLeft = false → s.head.readable = true →
      s.head.owes p = true →
      (∀ k : Key, k.part = p → s.head.decl k = true → s.head.store k ≠ none ∨
        s.head.passed k = true ∨ look (s.disk.named s.head.index) k = none) →
      Step s (s.restored p)
  /-- An emptying of a store this build reads (`docs/spec/sync/reset.md, Epoch`): only once no
  header a power cut can leave passed rot, so every re-keep landed first, and behind a fence. -/
  | drop {s : St} : s.other.isLeft = false → s.back = [] → (∀ q ∈ s.points, q.rotted = false) →
      s.head.readable = true → Step s s.unread
  /-- The setup's commit, once the compaction of the emptying open moved every record. -/
  | empty {s : St} (decl : Key → Bool) : s.other.isLeft = false →
      (∀ q ∈ s.points, q.readable = false) → s.head.calls = [] → s.head.rotted = false →
      Step s (s.empty decl)
  /-- A cutover's commit, once the compaction before it moved every record and dropped every
  rotted frame (`docs/spec/storage/outbox.md, Restored`), owing a restore in every partition that
  may hold a row it takes and the schema before refused. -/
  | declare {s : St} (decl : Key → Bool) (owe : Nat → Bool) : s.other.isLeft = false →
      s.head.readable = true → s.head.calls = [] → s.head.rotted = false →
      (∀ k : Key, decl k = true → s.head.decl k = false → owe k.part = true) →
      Step s (s.declare decl owe)
  /-- A fallback, at an open, which wrote nothing since the last fence. -/
  | fallback {s : St} {o : Point} : s.other = .older o → s.back = [] → Step s (s.fallback o)
  | abandon {s : St} {o : Point} : s.other = .older o → Step s (s.abandon o)
  | rejoin {s : St} {a : Point} : s.other = .later a → Step s (s.rejoin a)
  | leave {s : St} {o : Point} : s.other = .older o → Step s (s.leave o)
  | join {s : St} {o : Point} : s.other = .earlier o → Step s s.join

/-- What an open finds and no step chose: rot, a frame of the current file of calls passed by
its length, its records lost, the store whole; or a store this build cannot read (another
layout's, or bytes a checksum refuses), emptied. -/
inductive Fault : St → St → Prop where
  | rot {s : St} (pre mid post : List Item) : s.other.isLeft = false →
      s.head.calls = pre ++ mid ++ post →
      Fault s { s with head := { s.head with
        calls := pre ++ post, rot := .passed (s.head.torn ++ mid) } }
  | unread {s : St} : Fault s s.unread

def init (decl : Key → Bool) : St where
  disk := ⟨fun _ _ => none, fun _ => 0⟩
  head := ⟨⟨false, [], 0, 0, []⟩, [], .read decl (fun _ => none) (fun _ => .settled), [], .clean,
    fun _ => false⟩
  back := []
  gate := .One
  other := .none
  prior := []

inductive Reach : St → Prop where
  | init (decl : Key → Bool) : Reach (init decl)
  | step {s t : St} : Reach s → Step s t → Reach t
  | fault {s t : St} : Reach s → Fault s t → Reach t

theorem look_snoc (xs : List Item) (x : Item) (k : Key) :
    look (xs ++ [x]) k = if x.affects k then x.value else look xs k := by
  simp only [look, last_append, last]
  cases x.affects k <;> simp

theorem look_unkeyed {xs : List Item} {k : Key} (h : ∀ x ∈ xs, x.key? ≠ some k) :
    look xs k = none := by
  simp only [look]
  cases e : last k xs with
  | none => rfl
  | some y =>
    have ⟨my, ay⟩ := last_some e
    cases y with
    | row j v =>
      have : j = k := by simpa [Item.affects] using ay
      subst this; exact absurd rfl (h _ my)
    | gone j =>
      have : j = k := by simpa [Item.affects] using ay
      subst this; exact absurd rfl (h _ my)
    | cleared p => rfl

/-- Items each of which reaches only the key it was made for. -/
theorem last_fixes {fx : Key → Option Item} (h : ∀ j y, fx j = some y → y.key? = some j)
    (k : Key) : ∀ keys : List Key,
      last k (keys.filterMap fx) = if k ∈ keys then fx k else none
  | [] => by simp [last]
  | j :: js => by
    have ih := last_fixes h k js
    cases e : fx j with
    | none =>
      simp only [List.filterMap_cons, e, ih, List.mem_cons]
      by_cases jk : k = j
      · subst jk; simp [e]
      · simp [jk]
    | some y =>
      have ky := h j y e
      simp only [List.filterMap_cons, e, last, ih, List.mem_cons]
      by_cases kj : k ∈ js
      · simp only [kj, or_true, ite_true]
        cases e2 : fx k with
        | some z => simp
        | none =>
          have jk : j ≠ k := fun jk => by subst jk; simp [e] at e2
          simp [Item.affects_key ky, jk]
      · by_cases jk : k = j
        · subst jk; simp [kj, e, Item.affects_key ky]
        · simp [kj, jk, Item.affects_key ky, Ne.symm jk]

/-- Items none of which reaches `k` change nothing of it, wherever they stand. -/
theorem look_skip {a b c : List Item} {k : Key} (h : ∀ x ∈ b, x.affects k = false) :
    look (a ++ b ++ c) k = look (a ++ c) k := by
  have : last k b = none := last_none.mpr h
  simp only [look, last_append, this]
  cases last k c <;> simp

/-- An item no later commit stood over still stands over what it reached. -/
theorem over_free {x : Item} {k : Key} {ys : List Item} (n : x.affects k = false)
    (h : ∀ y ∈ ys.filter (fun y => !x.over y), y.affects k = false) :
    ∀ y ∈ ys, y.affects k = false := by
  intro y m
  cases o : x.over y
  · exact h y (List.mem_filter.mpr ⟨m, by simp [o]⟩)
  · cases a : y.affects k
    · rfl
    · have := Item.over_affects o a
      rw [n] at this; cases this

namespace Point

/-- The store is the truth of every row it holds, of every row of a declared table in a
partition that owes no restore, and of every row it deleted while its partition owed one,
wherever no item lost stands over it, and the store holds no row its schema refuses. -/
def Held (decl : Key → Bool) (q : Point) : Prop :=
  ∀ k, (q.Kept k → (q.store k = none ∨ q.store k = look q.all k) ∧
      (decl k = true → q.owes k.part = false → q.store k = look q.all k)) ∧
    (q.passed k = true → q.store k = none ∧ look q.all k = none ∧ q.owes k.part = true) ∧
    (decl k = false → q.store k = none)

/-- The kept runs and the records read as the rows the commits wrote, wherever no item rot took
stands unwritten over them. -/
def Truth (q : Point) (d : Disk) : Prop :=
  ∀ k, q.Whole k → look (q.view d) k = look q.all k

/-- Of a row the store is not the truth of in a store this build reads: of a declared table, no
record and no item rot took reaches it, and the kept runs alone read as its commits wrote it,
unless an item lost stands over it, so a restore that writes it writes that; of a table the
schema refuses, neither reaches it. -/
def Unmanaged (decl : Key → Bool) (q : Point) (d : Disk) : Prop :=
  q.readable = true → ∀ k, q.managed decl k = false →
    (decl k = true → (∀ x ∈ q.calls ++ q.torn, x.affects k = false) ∧
      (q.Kept k → look (d.named q.index) k = look q.all k)) ∧
    (decl k = false → ∀ x ∈ q.calls ++ q.torn, x.affects k = false)

/-- The runs an index names count no more than the items laid and moved since. -/
def Cost (q : Point) : Prop := q.index.runs.length ≤ q.index.laid + q.index.moves

theorem put_kept {q : Point} {x : Item} {k : Key} (n : x.affects k = false)
    (h : (q.put x).Kept k) : q.Kept k := by
  simpa [Kept, n] using h

theorem put_whole {q : Point} {x : Item} {k : Key} (n : x.affects k = false)
    (h : (q.put x).Whole k) : q.Whole k :=
  ⟨over_free n (by rw [← put_torn]; exact h.1), put_kept n h.2⟩

theorem put_affects_owes {q : Point} {x : Item} {k : Key} (r : q.readable = true)
    (n : x.affects k = false) : (q.put x).owes k.part = q.owes k.part := by
  rw [put_owes r]
  cases x with
  | row => rfl
  | gone => rfl
  | cleared c =>
    have : c ≠ k.part := by simpa [Item.affects] using n
    simp [this]

theorem put_affects_passed {q : Point} {x : Item} {k : Key} (r : q.readable = true)
    (n : x.affects k = false) : (q.put x).passed k = q.passed k := by
  rw [put_passed r]
  cases x with
  | row j =>
    have : j ≠ k := by simpa [Item.affects] using n
    simp [this]
  | gone j =>
    have : j ≠ k := by simpa [Item.affects] using n
    simp [this]
  | cleared c =>
    have : c ≠ k.part := by simpa [Item.affects] using n
    simp [this]

theorem put_held {decl : Key → Bool} {q : Point} {x : Item} (r : q.readable = true)
    (v : q.Valid decl x) (h : q.Held decl) : (q.put x).Held decl := by
  intro k
  have hk := h k
  by_cases a : x.affects k = true
  · have look_x : look (q.put x).all k = x.value := by simp [look_snoc, a]
    have st : (q.put x).store k = x.value := by simp [put_store r, a]
    refine ⟨fun _ => ⟨Or.inr (st.trans look_x.symm), fun _ _ => st.trans look_x.symm⟩, ?_, ?_⟩
    · intro ps
      rw [put_passed r] at ps
      cases x with
      | row j w =>
        have : j = k := by simpa [Item.affects] using a
        subst this; simp at ps
      | gone j =>
        have : j = k := by simpa [Item.affects] using a
        subst this
        simp only [ite_true, Bool.or_eq_true] at ps
        refine ⟨by simp [put_store r, Item.affects, Item.value],
          by simp [look_snoc, Item.affects, Item.value], ?_⟩
        rw [put_owes r]
        rcases ps with ps | ps
        · exact (hk.2.1 ps).2.2
        · exact ps
      | cleared c =>
        have : c = k.part := by simpa [Item.affects] using a
        simp [this] at ps
    · intro dk
      rw [put_store r]
      cases x with
      | row j w =>
        have : j = k := by simpa [Item.affects] using a
        subst this; simp only [Valid] at v; rw [v] at dk; cases dk
      | gone j => simp [Item.affects, Item.value] at a ⊢; simp [a]
      | cleared c => simp [Item.affects, Item.value] at a ⊢; simp [a]
  · have n : x.affects k = false := by simpa using a
    have st : (q.put x).store k = q.store k := by simp [put_store r, n]
    have lk : look (q.put x).all k = look q.all k := by simp [look_snoc, n]
    refine ⟨fun kp => ?_, ?_, ?_⟩
    · have := hk.1 (put_kept n kp)
      rw [st, lk, put_affects_owes r n]
      exact this
    · rw [put_affects_passed r n, st, lk, put_affects_owes r n]; exact hk.2.1
    · rw [st]; exact hk.2.2

theorem put_truth {q : Point} {x : Item} {d : Disk} (h : q.Truth d) : (q.put x).Truth d := by
  intro k w
  simp only [view, put_calls, ← List.append_assoc, put_all, look_snoc, put_index]
  by_cases a : x.affects k = true
  · simp [a]
  · have n : x.affects k = false := by simpa using a
    simp only [n, Bool.false_eq_true, ite_false]
    exact h k (put_whole n w)

theorem put_managed {decl : Key → Bool} {q : Point} {x : Item} {k : Key} (r : q.readable = true)
    (n : x.affects k = false) : (q.put x).managed decl k = q.managed decl k := by
  simp [managed, put_affects_owes r n, put_affects_passed r n, put_store r, n]

theorem put_unmanaged {decl : Key → Bool} {q : Point} {x : Item} {d : Disk}
    (c : x.key?.isSome) (v : q.Valid decl x) (h : q.Held decl) (u : q.Unmanaged decl d) :
    (q.put x).Unmanaged decl d := by
  intro r k m
  have r' : q.readable = true := by simpa using r
  by_cases a : x.affects k = true
  · cases x with
    | row j w =>
      have jk : j = k := by simpa [Item.affects] using a
      subst jk
      simp [managed, put_store r', Item.value, Valid.eq_def] at m v
      simp_all
    | gone j =>
      have jk : j = k := by simpa [Item.affects] using a
      subst jk
      have dk : decl j = true := by
        cases e : decl j
        · exact absurd ((h j).2.2 e) v
        · rfl
      simp [managed, put_store r', put_owes r', put_passed r', dk, Item.value] at m
      cases e : q.owes j.part <;> simp_all
    | cleared c => simp [Item.key?] at c
  · have n : x.affects k = false := by simpa using a
    have old : q.managed decl k = false := by rw [← put_managed r' n]; exact m
    have uk := u r' k old
    refine ⟨fun dk => ⟨fun y my => ?_, fun kp => ?_⟩, fun dk y my => ?_⟩
    · simp only [put_calls, put_torn, List.mem_append, List.mem_singleton,
        List.mem_filter] at my
      rcases my with (my | my) | ⟨my, _⟩
      · exact (uk.1 dk).1 y (List.mem_append_left _ my)
      · subst my; exact n
      · exact (uk.1 dk).1 y (List.mem_append_right _ my)
    · simp only [put_index, put_all, look_snoc, n, Bool.false_eq_true, ite_false]
      exact (uk.1 dk).2 (put_kept n kp)
    · simp only [put_calls, put_torn, List.mem_append, List.mem_singleton,
        List.mem_filter] at my
      rcases my with (my | my) | ⟨my, _⟩
      · exact uk.2 dk y (List.mem_append_left _ my)
      · subst my; exact n
      · exact uk.2 dk y (List.mem_append_right _ my)

end Point

namespace Point

theorem fix_key (decl : Key → Bool) (q : Point) (d : Disk) :
    ∀ j y, q.fix decl d j = some y → y.key? = some j := by
  intro j y e
  simp only [fix] at e
  split at e
  · cases hs : q.store j <;> simp [hs] at e <;> subst e <;> rfl
  · cases e

/-- The store is the truth of every row it manages that no lost item stands over. -/
theorem managed_truth {decl : Key → Bool} {q : Point} (h : q.Held decl) {k : Key}
    (kp : q.Kept k) (m : q.managed decl k = true) : q.store k = look q.all k := by
  have ⟨c1, c2⟩ := (h k).1 kp
  simp only [managed, Bool.and_eq_true, Bool.or_eq_true, Bool.not_eq_true'] at m
  rcases m with ⟨dk, (o | s) | p⟩
  · exact c2 dk o
  · rcases c1 with n | e
    · simp [n] at s
    · exact e
  · have ⟨n, l, _⟩ := (h k).2.1 p
    rw [n, l]

/-- Past rot, the moved runs and records and the re-keep read as the store for every row it
manages. -/
theorem rekeep_look {decl : Key → Bool} {q : Point} {d : Disk} {k : Key}
    (u : ∀ x ∈ q.calls, x.key?.isSome)
    (s1 : q.store k = none ∨ q.store k = look q.all k) (m : q.managed decl k = true) :
    look (moved (d.named q.index) q.calls ++ q.fixes decl d) k = q.store k := by
  have mv := move_look (d.named q.index) u k
  simp only [fixes, look, last_append, last_fixes (fix_key decl q d)] at mv ⊢
  by_cases kin : k ∈ (q.view d ++ q.all).filterMap Item.key?
  · simp only [kin, ite_true]
    cases e : q.fix decl d k with
    | some y =>
      simp only [fix, m, Bool.true_and] at e
      split at e
      · cases hs : q.store k <;> simp [hs] at e <;> subst e <;> simp [Item.value]
      · cases e
    | none =>
      simp only [fix, m, Bool.true_and] at e
      split at e
      · cases e
      · rename_i ne
        simp only [decide_eq_true_eq, Classical.not_not] at ne
        simpa [mv, view, look, last_append] using ne
  · simp only [kin, ite_false, Option.none_or]
    have nk : ∀ x ∈ q.view d ++ q.all, x.key? ≠ some k := by
      intro x hx e
      exact kin (List.mem_filterMap.mpr ⟨x, hx, e⟩)
    have v := look_unkeyed (fun x hx => nk x (List.mem_append_left _ hx))
    have a := look_unkeyed (fun x hx => nk x (List.mem_append_right (q.view d) hx))
    have s : q.store k = none := by
      rcases s1 with s | s
      · exact s
      · rw [s, a]
    rw [mv, s]
    simpa [look, view, last_append] using v

/-- Where the re-keep writes nothing for `k`, the moved runs and records read as before. -/
theorem unfixed_look {decl : Key → Bool} {q : Point} {d : Disk} {k : Key}
    (u : ∀ x ∈ q.calls, x.key?.isSome)
    (m : q.managed decl k = false) :
    look (moved (d.named q.index) q.calls ++ q.fixes decl d) k =
      look (d.named q.index ++ q.calls) k := by
  have mv := move_look (d.named q.index) u k
  have none : q.fix decl d k = none := by simp [fix, m]
  simp only [fixes, look, last_append, last_fixes (fix_key decl q d), none, ite_self,
    Option.none_or] at mv ⊢
  exact mv

/-- Every claim of one header on disk `d` under schema `decl`. -/
structure Good (decl : Key → Bool) (d : Disk) (q : Point) : Prop where
  below : d.Below q.index
  held : q.Held decl
  truth : q.Truth d
  unmanaged : q.Unmanaged decl d
  cost : q.Cost
  uncleared : ∀ x ∈ q.calls ++ q.torn, x.key?.isSome

/-- No record is a `cleared`. -/
theorem Good.keyed {decl : Key → Bool} {d : Disk} {q : Point} (g : q.Good decl d) :
    ∀ x ∈ q.calls, x.key?.isSome := fun x m => g.uncleared x (List.mem_append_left _ m)

theorem Good.disk {decl : Key → Bool} {d e : Disk} {q : Point} (g : q.Good decl d)
    (n : e.named q.index = d.named q.index) (b : e.Below q.index) : q.Good decl e where
  below := b
  held := g.held
  truth k w := by simpa [view, n] using g.truth k w
  unmanaged r k m := by
    have := g.unmanaged r k m
    simpa [n] using this
  cost := g.cost
  uncleared := g.uncleared

theorem Good.put {decl : Key → Bool} {d : Disk} {q : Point} {x : Item} (g : q.Good decl d)
    (r : q.readable = true) (c : x.key?.isSome) (v : q.Valid decl x) :
    (q.put x).Good decl d where
  below := by simpa using g.below
  held := put_held r v g.held
  truth := put_truth g.truth
  unmanaged := put_unmanaged c v g.held g.unmanaged
  cost := by simpa [Cost] using g.cost
  uncleared := by
    intro y m
    simp only [put_calls, put_torn, List.mem_append, List.mem_singleton, List.mem_filter] at m
    rcases m with (m | m) | ⟨m, _⟩
    · exact g.uncleared y (List.mem_append_left _ m)
    · subst m; exact c
    · exact g.uncleared y (List.mem_append_right _ m)

/-- A clear keeps every claim: of its partition nothing stands, in the store, the runs its index
names or the records, and it reaches no other. -/
theorem Good.clear {decl : Key → Bool} {d : Disk} {q : Point} (g : q.Good decl d)
    (r : q.readable = true) (p : Nat) : (q.clear d p).Good decl d where
  below n m := g.below n (Disk.keep_sub d q.index _ n m)
  held := put_held (x := .cleared p) r trivial g.held
  truth := by
    intro k w
    have named : d.named (q.clear d p).index =
        (d.named q.index).filter (fun x => decide (x.part ≠ p)) := Disk.keep_named _ _ _ _ _ _
    have all : look (q.clear d p).all k = if p = k.part then none else look q.all k := by
      simp [Point.clear, look_snoc, Item.affects, Item.value]
    rw [all]
    simp only [view, named]
    by_cases kp : k.part = p
    · rw [ite_eq_left kp.symm]
      refine gones_look kp (fun x m => ?_) g.keyed
      cases a : x.affects k
      · rfl
      · have := (List.mem_filter.mp m).2
        simp [Item.affects_part a, kp] at this
    · rw [ite_eq_right (Ne.symm kp)]
      have n : (Item.cleared p).affects k = false := by simp [Item.affects, Ne.symm kp]
      rw [← g.truth k (put_whole n w)]
      have keep : ∀ x : Item, x.affects k → decide (x.part ≠ p) = true := by
        intro x a; simp [Item.affects_part a, kp]
      simp only [Point.clear, view, look, last_append, last_filter keep,
        last_none.mpr (gones_other q.calls kp), Option.none_or]
  unmanaged := by
    intro _ k m
    have torn : ∀ x ∈ (q.clear d p).torn, x ∈ q.torn := by
      intro x h
      have : x ∈ (q.put (.cleared p)).torn := h
      rw [put_torn] at this
      exact (List.mem_filter.mp this).1
    have none_of : (∀ x ∈ q.calls ++ q.torn, x.affects k = false) →
        ∀ x ∈ (q.clear d p).calls ++ (q.clear d p).torn, x.affects k = false := by
      intro h x mx
      rcases List.mem_append.mp mx with mx | mx
      · rcases List.mem_append.mp mx with mx | mx
        · exact h x (List.mem_append_left _ mx)
        · obtain ⟨j, e, _, y, my, ky⟩ := gones_mem mx
          have := h y (List.mem_append_left _ my)
          rw [Item.affects_key ky] at this
          subst e; exact this
      · exact h x (List.mem_append_right _ (torn x mx))
    have m' : (q.put (.cleared p)).managed decl k = false := m
    by_cases kp : k.part = p
    · subst kp
      have dk : decl k = false := by simpa [managed, put_store r, put_owes r, put_passed r] using m'
      have old : q.managed decl k = false := by simp [managed, dk]
      exact ⟨fun e => (by rw [dk] at e; cases e), fun _ => none_of ((g.unmanaged r k old).2 dk)⟩
    · have n : (Item.cleared p).affects k = false := by simp [Item.affects, Ne.symm kp]
      have old : q.managed decl k = false := by rw [← put_managed r n]; exact m'
      have uk := g.unmanaged r k old
      refine ⟨fun dk => ⟨none_of (uk.1 dk).1, fun kept => ?_⟩, fun dk => none_of (uk.2 dk)⟩
      have named : d.named (q.clear d p).index =
          (d.named q.index).filter (fun x => decide (x.part ≠ p)) := Disk.keep_named _ _ _ _ _ _
      have all : look (q.clear d p).all k = look q.all k := by
        simp [Point.clear, look_snoc, Item.affects, Ne.symm kp]
      have keep : ∀ x : Item, x.affects k → decide (x.part ≠ p) = true := by
        intro x a; simp [Item.affects_part a, kp]
      rw [all, named, ← (uk.1 dk).2 (put_kept n kept)]
      simp only [look, last_filter keep]
  cost := by
    have := g.cost
    have := List.length_filter_le (fun r => (d.slot q.index.file r).any
      (fun x => decide (x.part ≠ p))) q.index.runs
    simp only [Cost, Point.clear, Disk.keep] at *
    omega
  uncleared := by
    intro x mx
    rcases List.mem_append.mp mx with mx | mx
    · rcases List.mem_append.mp mx with mx | mx
      · exact g.uncleared x (List.mem_append_left _ mx)
      · obtain ⟨j, e, _⟩ := gones_mem mx
        subst e; rfl
    · have : x ∈ (q.put (.cleared p)).torn := mx
      rw [put_torn] at this
      exact g.uncleared x (List.mem_append_right _ (List.mem_filter.mp this).1)

theorem unread_held {decl : Key → Bool} (q : Point) : q.unread.Held decl := by
  intro k
  have u := unread_store (q := q.unread) rfl k
  refine ⟨fun _ => ⟨Or.inl u.1, fun _ o => ?_⟩, fun p => ?_, fun _ => u.1⟩
  · simp [owes, u.2.1] at o
  · simp [passed, u.2.2] at p

theorem Good.unread {decl : Key → Bool} {d : Disk} {q : Point} (g : q.Good decl d) :
    q.unread.Good q.unread.decl d where
  below := g.below
  held := unread_held q
  truth k w := g.truth k w
  unmanaged r := by simp at r
  cost := g.cost
  uncleared := g.uncleared

/-- A schema change in place keeps every claim: the store drops the rows the new schema refuses,
and each row it takes that the one before refused lies in a partition that now owes a restore,
whose kept runs read as its commits wrote it, the compaction before it having moved every
record. -/
theorem Good.declare {d : Disk} {q : Point} {decl : Key → Bool} {owe : Nat → Bool}
    (g : q.Good q.decl d) (rd : q.readable = true) (calls : q.calls = [])
    (r : q.rotted = false)
    (adm : ∀ k : Key, decl k = true → q.decl k = false → owe k.part = true) :
    (q.declare decl owe).Good (q.declare decl owe).decl d := by
  rw [declare_decl rd]
  have t : q.torn = [] := torn_clean r
  have ow : ∀ p, (q.declare decl owe).owes p = (owe p || q.owes p) := by
    intro p; by_cases o : owe p <;> simp [owes, declare_debt rd, o]
  have ps : ∀ k, (q.declare decl owe).passed k = q.passed k := by
    intro k; by_cases o : owe k.part <;> simp [passed, declare_debt rd, o]
  have st : ∀ k, (q.declare decl owe).store k = if decl k then q.store k else none :=
    fun k => declare_store rd decl owe k
  exact {
    below := g.below
    held := by
      intro k
      have hk := g.held k
      refine ⟨fun kp => ⟨?_, fun dk o => ?_⟩, fun p => ?_, fun dk => ?_⟩
      · rw [st]; split
        · exact (hk.1 kp).1
        · exact Or.inl rfl
      · rw [ow] at o
        simp only [Bool.or_eq_false_iff] at o
        simp only [st, dk, ↓reduceIte]
        cases e : q.decl k
        · rw [adm k dk e] at o; cases o.1
        · exact (hk.1 kp).2 e o.2
      · rw [ps] at p
        have ⟨n, a, o⟩ := hk.2.1 p
        refine ⟨by rw [st]; split <;> simp [n], a, by rw [ow, o]; simp⟩
      · simp only [st, dk, Bool.false_eq_true, ↓reduceIte]
    truth := g.truth
    unmanaged := by
      intro _ k _
      refine ⟨fun _ => ⟨by simp [calls, t], fun kp => ?_⟩, fun _ x m => by
        simp [calls, t] at m⟩
      have := g.truth k ⟨by simp [t], kp⟩
      simpa [Point.view, calls] using this
    cost := g.cost
    uncleared := g.uncleared }

end Point

namespace St

theorem mem_points {s : St} {q : Point} : q ∈ s.points ↔ q = s.head ∨ q ∈ s.back := by
  simp [St.points]

theorem mem_claimed {s : St} {q : Point} :
    q ∈ s.claimed ↔ q ∈ s.points ∨ q ∈ s.olders ∨ q ∈ s.other.lefts := by
  simp [claimed]

theorem points_claimed {s : St} {q : Point} (m : q ∈ s.points) : q ∈ s.claimed :=
  mem_claimed.mpr (Or.inl m)

theorem olders_claimed {s : St} {q : Point} (m : q ∈ s.olders) : q ∈ s.claimed :=
  mem_claimed.mpr (Or.inr (Or.inl m))

theorem left_claimed {s : St} {q : Point} (m : q ∈ s.other.lefts) : q ∈ s.claimed :=
  mem_claimed.mpr (Or.inr (Or.inr m))

theorem head_claimed (s : St) : s.head ∈ s.claimed := points_claimed (by simp [points])

theorem compact_kept {s : St} {k : Key} (kp : s.compact.head.Kept k) : s.head.Kept k := by
  have : (s.head.lost k || (s.head.torn.any (·.affects k) &&
      (!s.head.readable || !s.head.managed s.head.decl k))) = false := kp
  simp only [Bool.or_eq_false_iff] at this
  exact this.1

end St

/-- What every header the claims hold of keeps, each under its own schema. -/
structure Inv (s : St) : Prop where
  good : ∀ q ∈ s.claimed, q.Good q.decl s.disk
  gate : s.gate = .One → ∀ q ∈ s.back, q.index.file = s.head.index.file

theorem Inv.head {s : St} (h : Inv s) : s.head.Good s.head.decl s.disk :=
  h.good _ s.head_claimed

/-- A change of the disk that leaves what each claimed header names, and its slots below the
tops. -/
theorem Inv.disk {s : St} (h : Inv s) {d : Disk}
    (keep : ∀ q ∈ s.claimed, d.named q.index = s.disk.named q.index ∧ d.Below q.index) :
    Inv { s with disk := d } where
  good q m := (h.good q m).disk (keep q m).1 (keep q m).2
  gate := h.gate

theorem writes_keep {s : St} (h : Inv s) (f : Bool) (xs : List Item) :
    ∀ q ∈ s.claimed, (s.disk.writes f xs).named q.index = s.disk.named q.index ∧
      (s.disk.writes f xs).Below q.index :=
  fun q m => Disk.writes_named ((h.good q m).below) f xs

/-- A new header over the headers a power cut can leave. -/
theorem Inv.push {s : St} (h : Inv s) {q : Point}
    (g : q.Good q.decl s.disk) (file : s.gate = .One → q.index.file = s.head.index.file) :
    Inv { s with head := q, back := s.head :: s.back } where
  good p m := by
    rcases St.mem_claimed.mp m with m | m | m
    · change p ∈ q :: s.points at m
      rcases List.mem_cons.mp m with e | e
      · subst e; exact g
      · exact h.good p (St.points_claimed e)
    · exact h.good p (St.olders_claimed m)
    · exact h.good p (St.left_claimed m)
  gate g' p m := by
    simp only [List.mem_cons] at m
    rcases m with e | e
    · subst e; exact (file g').symm
    · exact (h.gate g' p e).trans (file g').symm

theorem compact_named (s : St) (hb : s.disk.Below s.head.index) :
    s.compact.disk.named s.compact.head.index =
      moved (s.disk.named s.head.index) s.head.calls ++
        (if s.head.rotted then s.head.fixes s.head.decl s.disk else []) := by
  simp only [St.compact]
  rw [Disk.writes_tail _ _ hb]
  simp [moved, Point.fresh, Disk.named, List.append_assoc]

/-- What a compaction lays reads as the commits wrote every row no lost key is: the re-keep
writes back what rot took of each row the store manages, and what rot took of the others is
lost. -/
theorem compact_truth {s : St} (g : s.head.Good s.head.decl s.disk) (k : Key)
    (kp : s.compact.head.Kept k) :
    look (s.compact.disk.named s.compact.head.index) k = look s.head.all k := by
  have kp' : (s.head.lost k || (s.head.torn.any (·.affects k) &&
      (!s.head.readable || !s.head.managed s.head.decl k))) = false := kp
  simp only [Bool.or_eq_false_iff] at kp'
  have kept : s.head.Kept k := kp'.1
  rw [compact_named s g.below]
  cases r : s.head.rotted
  · have t : s.head.torn = [] := Point.torn_clean r
    simp only [Bool.false_eq_true, ite_false, List.append_nil, move_look _ g.keyed]
    exact g.truth k ⟨by simp [t], kept⟩
  · simp only [ite_true]
    cases m : s.head.managed s.head.decl k
    · rw [Point.unfixed_look g.keyed m]
      apply g.truth k
      refine ⟨fun x hx => ?_, kept⟩
      have := kp'.2
      simp only [m, Bool.not_false, Bool.or_true, Bool.and_true, List.any_eq_false] at this
      simpa using this x hx
    · rw [Point.rekeep_look g.keyed ((g.held k).1 kept).1 m]
      exact Point.managed_truth g.held kept m

theorem compact_inv {s : St} (h : Inv s) (b : s.back = []) :
    Inv s.compact := by
  have g := h.head
  let d := s.disk.writes s.head.index.file (s.head.fresh s.head.decl s.disk)
  have hd : Inv { s with disk := d } := h.disk (writes_keep h _ _)
  have gq : s.head.Good s.head.decl d := hd.head
  have : s.compact = { { s with disk := d } with
      head := s.compact.head, back := s.head :: s.back, other := .older s.head,
      prior := s.olders } := rfl
  rw [this]
  have truth : ∀ k, s.compact.head.Kept k →
      look (s.compact.disk.named s.compact.head.index) k = look s.compact.head.all k :=
    fun k kp => compact_truth g k kp
  have g' : s.compact.head.Good s.compact.head.decl d := {
    below := by
      intro r m
      simp only [St.compact, d] at m ⊢
      rw [Disk.writes_top]
      simp only [ite_true]
      rcases List.mem_append.mp m with m | m
      · have := g.below r m; omega
      · have := List.mem_range'_1.mp m; omega
    held := by
      intro k
      have hk := g.held k
      refine ⟨fun kp => ?_, hk.2.1, hk.2.2⟩
      exact hk.1 (St.compact_kept kp)
    truth := by
      intro k w
      have := truth k w.2
      simpa [Point.view, St.compact] using this
    unmanaged := by
      intro _ k _
      refine ⟨fun _ => ⟨by simp [St.compact, Point.torn], fun kp => truth k kp⟩, fun _ x m => ?_⟩
      simp [St.compact, Point.torn] at m
    cost := by
      have c := g.cost
      simp only [Point.Cost, St.compact, List.length_append, List.length_range'] at c ⊢
      omega
    uncleared := by simp [St.compact, Point.torn] }
  exact {
    good := fun p m => by
      rcases St.mem_claimed.mp m with m | m | m
      · change p ∈ s.compact.head :: s.head :: s.back at m
        simp only [b, List.mem_cons, List.not_mem_nil, or_false] at m
        rcases m with e | e
        · subst e; exact g'
        · subst e; exact gq
      · change p ∈ s.head :: s.olders at m
        rcases List.mem_cons.mp m with e | m
        · subst e; exact gq
        · exact hd.good p (St.olders_claimed m)
      · change p ∈ Other.lefts (.older s.head) at m
        simp [Other.lefts] at m
    gate := fun _ p m => by
      simp only [b, List.mem_cons, List.not_mem_nil, or_false] at m
      subst m; rfl }

theorem shift_inv {s : St} (h : Inv s) (l : s.other.isLeft = false) (b : s.back = [])
    (o : ∀ p ∈ s.olders, p.index.file = s.head.index.file) : Inv s.shift := by
  let g := !s.head.index.file
  have ne : s.head.index.file ≠ g := by simp [g]
  have other : ∀ q ∈ s.claimed, q.index.file ≠ g := by
    intro q m
    rcases St.mem_claimed.mp m with m | m | m
    · rcases St.mem_points.mp m with e | e
      · subst e; exact ne
      · rw [b] at e; cases e
    · rw [o q m]; exact ne
    · rw [Other.lefts_nil l] at m; simp at m
  let xs := copied (s.disk.named s.head.index)
  have h1 : Inv { s with disk := s.disk.wipe g } :=
    h.disk (fun q m => ⟨(Disk.wipe_named (other q m)).1,
      (Disk.wipe_named (other q m)).2.mpr ((h.good q m).below)⟩)
  have h2 : Inv { s with disk := (s.disk.wipe g).writes g xs } :=
    h1.disk (fun q m => Disk.writes_named ((h1.good q m).below) g xs)
  have top : (s.disk.wipe g).top g = 0 := by simp [Disk.wipe]
  have named : ((s.disk.wipe g).writes g xs).named ⟨g, List.range' 0 xs.length, xs.length, 0, []⟩
      = xs := by
    have := Disk.writes_tail (d := s.disk.wipe g) g [] (by simp) xs xs.length 0 []
    rw [top] at this
    simpa [Disk.named] using this
  have gh := h.head
  have gq : Point.Good s.head.decl ((s.disk.wipe g).writes g xs)
      { s.head with index := ⟨g, List.range' 0 xs.length, xs.length, 0, []⟩ } := {
    below := by
      intro n m
      simp only [Disk.writes_top, ite_true, top] at m ⊢
      have := List.mem_range'_1.mp m; omega
    held := gh.held
    truth := by
      intro k w
      simp only [Point.view, named]
      rw [look_append (copy_look _ k)]
      exact gh.truth k w
    unmanaged := by
      intro rd k m
      have u := gh.unmanaged rd k m
      simp only [named]
      refine ⟨fun dk => ⟨(u.1 dk).1, fun kp => ?_⟩, u.2⟩
      rw [show xs = copied (s.disk.named s.head.index) from rfl, copy_look]
      exact (u.1 dk).2 kp
    cost := by simp [Point.Cost]
    uncleared := gh.uncleared }
  exact {
    good := fun p m => by
      rcases St.mem_claimed.mp m with m | m | m
      · change p ∈ [_] at m
        rw [List.mem_singleton] at m; subst m; exact gq
      · exact h2.good p (St.olders_claimed m)
      · change p ∈ s.other.lefts at m
        rw [Other.lefts_nil l] at m; simp at m
    gate := fun e => by cases e }

/-- The kept file a copy writes, and every write a compaction lays past it, leave each slot an
index of the kept file copied from names. -/
theorem other_keep {d : Disk} {i : Index} {g : Bool} (ne : i.file ≠ g) (b : d.Below i)
    (xs ys : List Item) :
    (((d.wipe g).writes g xs).writes g ys).named i = d.named i ∧
      (((d.wipe g).writes g xs).writes g ys).Below i := by
  have w := Disk.wipe_named (d := d) ne
  have b1 : (d.wipe g).Below i := w.2.mpr b
  have x1 := Disk.writes_named b1 g xs
  have x2 := Disk.writes_named x1.2 g ys
  exact ⟨x2.1.trans (x1.1.trans w.1), x2.2⟩

theorem copy_inv {s : St} (h : Inv s) (l : s.other.isLeft = false) (b : s.back = [])
    (o : ∀ p ∈ s.olders, p.index.file = s.head.index.file) : Inv s.copy := by
  have hs := shift_inv h l b o
  have hc := compact_inv hs rfl
  let g := !s.head.index.file
  have ne : ∀ f : Bool, f = s.head.index.file → f ≠ g := by
    intro f e; rw [e]; show s.head.index.file ≠ !s.head.index.file
    cases s.head.index.file <;> simp
  have keep : ∀ q ∈ s.claimed, q.index.file = s.head.index.file →
      q.Good q.decl s.copy.disk := by
    intro q m e
    have k := other_keep (ne _ e) (h.good q m).below
      (copied (s.disk.named s.head.index)) (s.shift.head.fresh s.shift.head.decl s.shift.disk)
    exact (h.good q m).disk k.1 k.2
  exact {
    good := fun p m => by
      rcases St.mem_claimed.mp m with m | m | m
      · change p ∈ s.shift.compact.head :: s.head :: s.back at m
        simp only [b, List.mem_cons, List.not_mem_nil, or_false] at m
        rcases m with e | e
        · subst e; exact hc.head
        · subst e; exact keep _ s.head_claimed rfl
      · change p ∈ s.head :: s.olders at m
        rcases List.mem_cons.mp m with e | m
        · subst e; exact keep _ s.head_claimed rfl
        · exact keep _ (St.olders_claimed m) (o p m)
      · change p ∈ Other.lefts (.older s.head) at m
        simp [Other.lefts] at m
    gate := fun e => by cases e }

theorem St.wipes_left {s : St} (w : s.wipes = true) : s.other.isLeft = false := by
  unfold St.wipes at w; split at w <;> simp_all [Other.isLeft]

theorem St.wipes_older {s : St} (w : s.wipes = true) {o : Point} (e : s.other = .older o) :
    o.index.file = s.head.index.file := by
  simpa [St.wipes, e] using w

theorem fence_inv {s : St} (h : Inv s) : Inv s.fence := by
  cases w : s.wipes
  · have : s.fence = { s with back := [], prior := [], gate := .One } := by
      simp [St.fence, w]
    rw [this]
    exact {
      good := fun q m => by
        rcases St.mem_claimed.mp m with m | m | m
        · change q ∈ [s.head] at m
          simp only [List.mem_singleton] at m
          subst m; exact h.head
        · change q ∈ s.other.olders ++ [] at m
          rw [List.append_nil] at m
          exact h.good q (St.olders_claimed (List.mem_append_left _ m))
        · exact h.good q (St.left_claimed m)
      gate := fun _ q m => by simp at m }
  · have l := St.wipes_left w
    have : s.fence = { s with
        disk := s.disk.wipe (!s.head.index.file)
        back := []
        prior := []
        gate := .One } := by
      simp [St.fence, w]
    rw [this]
    have other : ∀ q, (q = s.head ∨ s.other = .older q) → q.index.file ≠ !s.head.index.file := by
      intro q e
      rcases e with e | e
      · rw [e]; cases s.head.index.file <;> simp
      · rw [St.wipes_older w e]; cases s.head.index.file <;> simp
    exact {
      good := fun q m => by
        have e : q = s.head ∨ s.other = .older q := by
          rcases St.mem_claimed.mp m with m | m | m
          · change q ∈ [s.head] at m
            exact Or.inl (List.mem_singleton.mp m)
          · change q ∈ s.other.olders ++ [] at m
            right; cases o : s.other <;> simp_all [Other.olders]
          · change q ∈ s.other.lefts at m
            rw [Other.lefts_nil l] at m; simp at m
        have mq : q ∈ s.claimed := by
          rcases e with e | e
          · subst e; exact s.head_claimed
          · exact St.olders_claimed (by simp [St.olders, e, Other.olders])
        have w' := Disk.wipe_named (d := s.disk) (other q e)
        exact (h.good q mq).disk w'.1 (w'.2.mpr (h.good q mq).below)
      gate := fun _ q m => by simp at m }

/-- The headers a reopen choosing `o` claims: every one claimed before. -/
theorem cut_claimed {s : St} {o : Other}
    (mo : s.other.isLeft = true ∧ o = s.other ∨
      s.other.isLeft = false ∧ (o = .none ∨ ∃ p ∈ s.olders, o = .older p)) :
    ∀ p ∈ o.olders ++ o.lefts, p ∈ s.claimed := by
  intro p e
  rcases mo with ⟨_, mo⟩ | ⟨_, mo | ⟨p', mp', mo⟩⟩
  · subst mo
    rcases List.mem_append.mp e with e | e
    · exact St.olders_claimed (List.mem_append_left _ e)
    · exact St.left_claimed e
  · subst mo; simp [Other.olders, Other.lefts] at e
  · subst mo; simp [Other.olders, Other.lefts] at e; subst e; exact St.olders_claimed mp'

theorem cut_inv {s : St} {q : Point} {o : Other} (h : Inv s)
    (m : q ∈ s.points) (mo : s.other.isLeft = true ∧ o = s.other ∨
      s.other.isLeft = false ∧ (o = .none ∨ ∃ p ∈ s.olders, o = .older p)) :
    Inv (s.cut q o) where
  good p mp := by
    rcases St.mem_claimed.mp mp with e | e | e
    · change p ∈ q :: s.points at e
      rcases List.mem_cons.mp e with e | e
      · subst e; exact h.good _ (St.points_claimed m)
      · exact h.good _ (St.points_claimed e)
    · change p ∈ o.olders ++ s.olders at e
      rcases List.mem_append.mp e with e | e
      · exact h.good _ (cut_claimed mo p (List.mem_append_left _ e))
      · exact h.good _ (St.olders_claimed e)
    · exact h.good _ (cut_claimed mo p (List.mem_append_right _ e))
  gate e := by simp [St.cut] at e

namespace Point

/-- A restore's write of `k`, read from the kept runs alone. -/
def restore (q : Point) (d : Disk) (k : Key) : Point :=
  { q with state := q.state.write k (look (d.named q.index) k) }

/-- The end of what partition `p` owes. -/
def settle (q : Point) (p : Nat) : Point :=
  { q with state := q.state.settle p }

@[simp] theorem restore_debt (q : Point) (d : Disk) (k : Key) :
    (q.restore d k).debt = q.debt := by
  simp only [restore, debt]; cases q.state <;> rfl
@[simp] theorem restore_owes (q : Point) (d : Disk) (k : Key) (p : Nat) :
    (q.restore d k).owes p = q.owes p := by simp [owes]
@[simp] theorem restore_passed (q : Point) (d : Disk) (k j : Key) :
    (q.restore d k).passed j = q.passed j := by simp [passed]
theorem restore_store {q : Point} (r : q.readable = true) (d : Disk) (k j : Key) :
    (q.restore d k).store j = if j = k then look (d.named q.index) k else q.store j := by
  unfold readable at r; simp only [restore, store]
  cases e : q.state <;> simp_all [Store.readable, Store.write, Store.rows]
@[simp] theorem restore_decl (q : Point) (d : Disk) (k : Key) :
    (q.restore d k).decl = q.decl := by
  simp only [restore, decl]; cases q.state <;> rfl
@[simp] theorem restore_kept (q : Point) (d : Disk) (k j : Key) :
    (q.restore d k).Kept j = q.Kept j := rfl
@[simp] theorem restore_all (q : Point) (d : Disk) (k : Key) : (q.restore d k).all = q.all := rfl
@[simp] theorem restore_readable (q : Point) (d : Disk) (k : Key) :
    (q.restore d k).readable = q.readable := by
  simp only [restore, readable]; cases q.state <;> rfl
@[simp] theorem restore_index (q : Point) (d : Disk) (k : Key) :
    (q.restore d k).index = q.index := rfl
@[simp] theorem restore_calls (q : Point) (d : Disk) (k : Key) :
    (q.restore d k).calls = q.calls := rfl
@[simp] theorem restore_torn (q : Point) (d : Disk) (k : Key) :
    (q.restore d k).torn = q.torn := rfl

theorem Good.restore {decl : Key → Bool} {d : Disk} {q : Point} {k : Key} (g : q.Good decl d)
    (rd : q.readable = true) (dk : decl k = true) (o : q.owes k.part = true)
    (st : q.store k = none) (ps : q.passed k = false) : (q.restore d k).Good decl d := by
  have um : q.managed decl k = false := by simp [managed, o, st, ps]
  have u := g.unmanaged rd k um
  exact {
    below := g.below
    held := by
      intro j
      have hj := g.held j
      by_cases jk : j = k
      · subst jk
        refine ⟨fun kp => ⟨Or.inr ?_, fun _ o' => ?_⟩, fun p => ?_, fun e => ?_⟩
        · simpa [restore_store rd] using (u.1 dk).2 kp
        · simp [o] at o'
        · simp [ps] at p
        · rw [dk] at e; cases e
      · simpa [restore_store rd, jk] using hj
    truth := g.truth
    unmanaged := by
      intro _ j m
      by_cases jk : j = k
      · subst jk
        have mj : q.managed decl j = false := um
        simpa using g.unmanaged rd j mj
      · have mj : q.managed decl j = false := by
          simpa [managed, restore_store rd, jk] using m
        simpa using g.unmanaged rd j mj
    cost := g.cost
    uncleared := g.uncleared }

theorem settle_debt {q : Point} (r : q.readable = true) (p c : Nat) :
    (q.settle p).debt c = if c = p then .settled else q.debt c := by
  unfold readable at r; simp only [settle, debt]
  cases e : q.state <;> simp_all [Store.readable, Store.settle, Store.debt]
theorem settle_owes {q : Point} (r : q.readable = true) (p c : Nat) :
    (q.settle p).owes c = if c = p then false else q.owes c := by
  by_cases e : c = p <;> simp [owes, settle_debt r, e, Debt.owes]
theorem settle_passed {q : Point} (r : q.readable = true) (p : Nat) (k : Key) :
    (q.settle p).passed k = if k.part = p then false else q.passed k := by
  by_cases e : k.part = p <;> simp [passed, settle_debt r, e, Debt.holds]
@[simp] theorem settle_store (q : Point) (p : Nat) (k : Key) :
    (q.settle p).store k = q.store k := by
  simp only [settle, store]; cases q.state <;> rfl
@[simp] theorem settle_decl (q : Point) (p : Nat) : (q.settle p).decl = q.decl := by
  simp only [settle, decl]; cases q.state <;> rfl
@[simp] theorem settle_kept (q : Point) (p : Nat) (k : Key) :
    (q.settle p).Kept k = q.Kept k := rfl
@[simp] theorem settle_all (q : Point) (p : Nat) : (q.settle p).all = q.all := rfl
@[simp] theorem settle_readable (q : Point) (p : Nat) :
    (q.settle p).readable = q.readable := by
  simp only [settle, readable]; cases q.state <;> rfl

theorem Good.settle {decl : Key → Bool} {d : Disk} {q : Point} {p : Nat} (g : q.Good decl d)
    (rd : q.readable = true)
    (done : ∀ k : Key, k.part = p → decl k = true → q.store k ≠ none ∨
      q.passed k = true ∨ look (d.named q.index) k = none) : (q.settle p).Good decl d := by
  exact {
    below := g.below
    held := by
      intro k
      have hk := g.held k
      simp only [settle_store, settle_all, settle_kept, settle_owes rd, settle_passed rd]
      by_cases kp : k.part = p
      · refine ⟨fun kk => ⟨(hk.1 kk).1, fun dk _ => ?_⟩, fun ps => ?_, hk.2.2⟩
        · show q.store k = look q.all k
          rcases done k kp dk with dd | dd | dd
          · rcases (hk.1 kk).1 with n | e
            · exact absurd n dd
            · exact e
          · have ⟨n, a, _⟩ := hk.2.1 dd
            rw [n, a]
          · cases e : q.store k with
            | some v =>
              rcases (hk.1 kk).1 with n | n
              · rw [e] at n; cases n
              · rw [← e]; exact n
            | none =>
              cases ps : q.passed k
              · cases o : q.owes k.part
                · rw [← e]; exact (hk.1 kk).2 dk o
                · have um : q.managed decl k = false := by simp [managed, o, e, ps]
                  have := ((g.unmanaged rd k um).1 dk).2 kk
                  rw [← this, dd]
              · have ⟨_, a, _⟩ := hk.2.1 ps
                rw [a]
        · simp [kp] at ps
      · refine ⟨fun kk => ⟨(hk.1 kk).1, fun dk o' => (hk.1 kk).2 dk (by simpa [kp] using o')⟩,
          fun ps => ?_, hk.2.2⟩
        have := hk.2.1 (by simpa [kp] using ps)
        simpa [kp] using this
    truth := g.truth
    unmanaged := by
      intro _ k m
      have mk : q.managed decl k = false := by
        simp only [managed, settle_store, settle_owes rd, settle_passed rd] at m
        by_cases kp : k.part = p
        · cases dk : decl k
          · simp [managed, dk]
          · simp [kp, dk] at m
        · simpa [managed, kp] using m
      exact g.unmanaged rd k mk
    cost := g.cost
    uncleared := g.uncleared }

end Point

theorem restore_inv {s : St} {k : Key} (h : Inv s)
    (rd : s.head.readable = true) (dk : s.head.decl k = true) (o : s.head.owes k.part = true)
    (st : s.head.store k = none) (ps : s.head.passed k = false) : Inv (s.restore k) := by
  have : s.restore k =
      { s with head := s.head.restore s.disk k, back := s.head :: s.back } := rfl
  rw [this]
  exact Inv.push h (by rw [Point.restore_decl]; exact h.head.restore rd dk o st ps) (fun _ => rfl)

theorem restored_inv {s : St} {p : Nat} (h : Inv s)
    (rd : s.head.readable = true)
    (done : ∀ k : Key, k.part = p → s.head.decl k = true → s.head.store k ≠ none ∨
      s.head.passed k = true ∨ look (s.disk.named s.head.index) k = none) :
    Inv (s.restored p) := by
  have : s.restored p = { s with head := s.head.settle p, back := s.head :: s.back } := rfl
  rw [this]
  exact Inv.push h (by rw [Point.settle_decl]; exact h.head.settle rd done) (fun _ => rfl)

theorem St.claimed_unread (s : St) : s.unread.claimed = s.claimed.map Point.unread := by
  simp [St.claimed, St.unread, St.points, St.olders]

theorem unread_inv {s : St} (h : Inv s) : Inv s.unread where
  good q m := by
    rw [St.claimed_unread] at m
    obtain ⟨p, mp, e⟩ := List.mem_map.mp m
    subst e
    exact (h.good p mp).unread
  gate g q m := by
    simp only [St.unread, List.mem_map] at m
    obtain ⟨p, mp, e⟩ := m
    subst e
    exact h.gate g p mp

theorem empty_inv {s : St} {decl : Key → Bool} (h : Inv s) (calls : s.head.calls = [])
    (r : s.head.rotted = false) : Inv (s.empty decl) := by
  have g := h.head
  have t : s.head.torn = [] := Point.torn_clean r
  have t' : ({ s.head with state := .read decl (fun _ => none) (fun _ => .owed []) } : Point).torn
      = [] := t
  have g' : Point.Good decl s.disk
      { s.head with state := .read decl (fun _ => none) (fun _ => .owed []) } := {
    below := g.below
    held := fun k => by
      refine ⟨fun _ => ⟨Or.inl rfl, fun _ o' => ?_⟩, fun p => ?_, fun _ => rfl⟩
      · simp [Point.owes, Point.debt, Store.debt, Debt.owes] at o'
      · simp [Point.passed, Point.debt, Store.debt, Debt.holds] at p
    truth := g.truth
    unmanaged := fun _ k _ => by
      refine ⟨fun _ => ⟨by rw [t']; simp [calls], fun kp => ?_⟩, fun _ x m => by
        rw [t'] at m; simp [calls] at m⟩
      have := g.truth k ⟨by simp [t], kp⟩
      simpa [Point.view, calls] using this
    cost := g.cost
    uncleared := g.uncleared }
  exact Inv.push h g' (fun _ => rfl)

theorem declare_inv {s : St} {decl : Key → Bool} {owe : Nat → Bool} (h : Inv s)
    (rd : s.head.readable = true) (calls : s.head.calls = [])
    (r : s.head.rotted = false)
    (adm : ∀ k : Key, decl k = true → s.head.decl k = false → owe k.part = true) :
    Inv (s.declare decl owe) :=
  Inv.push h (h.head.declare rd calls r adm) (fun _ => rfl)

theorem fallback_inv {s : St} {o : Point} (h : Inv s) (e : s.other = .older o)
    (b : s.back = []) : Inv (s.fallback o) where
  good q m := by
    rcases St.mem_claimed.mp m with m | m | m
    · change q ∈ o :: s.back at m
      rw [b, List.mem_singleton] at m; subst m
      exact h.good _ (St.olders_claimed (by simp [St.olders, e, Other.olders]))
    · change q ∈ ([] : List Point) ++ s.prior at m
      exact h.good _ (St.olders_claimed (List.mem_append_right _ (by simpa using m)))
    · change q ∈ [s.head] at m
      rw [List.mem_singleton] at m; subst m; exact h.head
  gate e := by simp [St.fallback] at e

theorem abandon_inv {s : St} {o : Point} (h : Inv s) (e : s.other = .older o) :
    Inv (s.abandon o) where
  good q m := by
    rcases St.mem_claimed.mp m with m | m | m
    · change q ∈ [o] at m
      rw [List.mem_singleton] at m; subst m
      exact h.good _ (St.olders_claimed (by simp [St.olders, e, Other.olders]))
    · change q ∈ ([] : List Point) ++ [] at m
      simp at m
    · change q ∈ ([] : List Point) at m
      simp at m
  gate e := by simp [St.abandon] at e

theorem rejoin_inv {s : St} {a : Point} (h : Inv s) (l : s.other = .later a) :
    Inv (s.rejoin a) where
  good q m := by
    rcases St.mem_claimed.mp m with m | m | m
    · change q ∈ a :: s.back at m
      rcases List.mem_cons.mp m with m | m
      · subst m; exact h.good _ (St.left_claimed (by simp [l, Other.lefts]))
      · exact h.good _ (St.points_claimed (List.mem_cons_of_mem _ m))
    · change q ∈ [s.head] ++ s.prior at m
      rcases List.mem_append.mp m with m | m
      · rw [List.mem_singleton] at m; subst m; exact h.head
      · exact h.good _ (St.olders_claimed (List.mem_append_right _ m))
    · change q ∈ ([] : List Point) at m
      simp at m
  gate e := by simp [St.rejoin] at e

theorem leave_inv {s : St} {o : Point} (h : Inv s) (e : s.other = .older o) :
    Inv (s.leave o) where
  good q m := by
    rcases St.mem_claimed.mp m with m | m | m
    · exact h.good _ (St.points_claimed m)
    · change q ∈ ([] : List Point) ++ s.prior at m
      exact h.good _ (St.olders_claimed (List.mem_append_right _ (by simpa using m)))
    · change q ∈ [o] at m
      rw [List.mem_singleton] at m; subst m
      exact h.good _ (St.olders_claimed (by simp [St.olders, e, Other.olders]))
  gate := h.gate

theorem join_inv {s : St} (h : Inv s) : Inv s.join where
  good q m := by
    rcases St.mem_claimed.mp m with m | m | m
    · exact h.good _ (St.points_claimed m)
    · change q ∈ ([] : List Point) ++ s.prior at m
      exact h.good _ (St.olders_claimed (List.mem_append_right _ (by simpa using m)))
    · change q ∈ ([] : List Point) at m
      simp at m
  gate := h.gate

theorem rot_inv {s : St} (h : Inv s) {pre mid post : List Item}
    (c : s.head.calls = pre ++ mid ++ post) :
    Inv { s with head := { s.head with
      calls := pre ++ post, rot := .passed (s.head.torn ++ mid) } } := by
  have g := h.head
  have sub : ∀ x, x ∈ (pre ++ post) ++ (s.head.torn ++ mid) → x ∈ s.head.calls ++ s.head.torn := by
    intro x m
    simp only [c, List.mem_append] at m ⊢
    rcases m with (m | m) | (m | m) <;> simp [m]
  have g' : Point.Good s.head.decl s.disk
      { s.head with calls := pre ++ post, rot := .passed (s.head.torn ++ mid) } := {
    below := g.below
    held := g.held
    truth := by
      intro k w
      have midf : ∀ x ∈ mid, x.affects k = false :=
        fun x m => w.1 x (by simp [Point.torn, m])
      have whole : s.head.Whole k := ⟨fun x m => w.1 x (by
        show x ∈ s.head.torn ++ mid; exact List.mem_append_left _ m), w.2⟩
      have := g.truth k whole
      simp only [Point.view, c, ← List.append_assoc] at this ⊢
      rw [← this, look_skip (a := s.disk.named s.head.index ++ pre) midf]
    unmanaged := by
      intro rd k m
      have u := g.unmanaged rd k m
      exact ⟨fun dk => ⟨fun x mx => (u.1 dk).1 x (sub x (by simpa [Point.torn] using mx)), (u.1 dk).2⟩,
        fun dk x mx => u.2 dk x (sub x (by simpa [Point.torn] using mx))⟩
    cost := g.cost
    uncleared := fun x mx => g.uncleared x (sub x (by simpa [Point.torn] using mx)) }
  exact {
    good := fun q m => by
      rcases St.mem_claimed.mp m with m | m | m
      · rcases List.mem_cons.mp m with e | e
        · subst e; exact g'
        · exact h.good q (St.points_claimed (List.mem_cons_of_mem _ e))
      · exact h.good q (St.olders_claimed m)
      · exact h.good q (St.left_claimed m)
    gate := fun one q m => h.gate one q m }

theorem put_inv {s : St} {x : Item} (h : Inv s)
    (r : s.head.readable = true) (c : x.key?.isSome) (v : s.head.Valid s.head.decl x) :
    Inv (s.put x) :=
  Inv.push h (by rw [Point.put_decl]; exact h.head.put r c v) (fun _ => rfl)

theorem clear_inv {s : St} (h : Inv s) (r : s.head.readable = true) (p : Nat) :
    Inv (s.clear p) :=
  Inv.push h (by
    have : (s.head.clear s.disk p).decl = s.head.decl := Point.put_decl s.head (.cleared p)
    rw [this]; exact h.head.clear r p) (fun _ => rfl)

theorem copy_one {a b : Copied.State} (g : Copied.Step a .Copy b) : a = .One := by
  cases g; rfl

theorem step_inv {s t : St} (h : Inv s) (step : Step s t) : Inv t := by
  cases step with
  | put _ r c v => exact put_inv h r c v
  | clear p _ r => exact clear_inv h r p
  | append f xs => exact h.disk (writes_keep h f xs)
  | wipe l ne one o =>
    rename_i g
    refine h.disk (fun q m => ?_)
    have f : q.index.file ≠ g := by
      rcases St.mem_claimed.mp m with m | m | m
      · rcases St.mem_points.mp m with e | e
        · subst e; exact Ne.symm ne
        · rw [h.gate one q e]; exact Ne.symm ne
      · exact o q m
      · rw [Other.lefts_nil l] at m; simp at m
    exact ⟨(Disk.wipe_named f).1, (Disk.wipe_named f).2.mpr ((h.good q m).below)⟩
  | compact _ b _ => exact compact_inv h b
  | copy l b o _ => exact copy_inv h l b o
  | fence _ => exact fence_inv h
  | cut _ m mo _ => exact cut_inv h m mo
  | restore _ rd dk o st ps => exact restore_inv h rd dk o st ps
  | restored _ rd _ done => exact restored_inv h rd done
  | drop _ _ _ _ => exact unread_inv h
  | empty _ _ _ calls r => exact empty_inv h calls r
  | declare _ _ _ rd calls r adm => exact declare_inv h rd calls r adm
  | fallback e b => exact fallback_inv h e b
  | abandon e => exact abandon_inv h e
  | rejoin l => exact rejoin_inv h l
  | leave e => exact leave_inv h e
  | join _ => exact join_inv h

theorem fault_inv {s t : St} (h : Inv s) (f : Fault s t) : Inv t := by
  cases f with
  | rot pre mid post _ c => exact rot_inv h c
  | unread => exact unread_inv h

theorem init_inv (decl : Key → Bool) : Inv (init decl) where
  good q m := by
    simp [St.claimed, init, St.points, St.olders, Other.olders, Other.lefts] at m
    subst m
    exact {
      below := by simp [Disk.Below]
      held := fun k => by
        refine ⟨fun _ => ⟨Or.inl rfl, fun _ _ => rfl⟩, ?_, fun _ => rfl⟩
        intro p; simp [Point.passed, Point.debt, Store.debt, Debt.holds] at p
      truth := fun k _ => by simp [Point.view, Disk.named, look, last]
      unmanaged := fun _ k _ =>
        ⟨fun _ => ⟨by simp [Point.torn], fun _ => by simp [Disk.named, look, last]⟩,
          fun _ x m => by simp [Point.torn] at m⟩
      cost := by simp [Point.Cost]
      uncleared := by simp [Point.torn] }
  gate _ q m := by simp [init] at m

theorem reach_inv {s : St} (h : Reach s) : Inv s := by
  induction h with
  | init decl => exact init_inv decl
  | step _ st ih => exact step_inv ih st
  | fault _ f ih => exact fault_inv ih f

/-! ## The asks -/

/-- No row is lost or resurrected at any crash point: every header a power cut can leave, every
header a fallback can read and the left one read, from their kept runs and their records,
exactly the rows their commits wrote, wherever no item rot took stands unwritten over them. -/
theorem truth {s : St} (h : Reach s) {q : Point} (m : q ∈ s.claimed) {k : Key}
    (w : q.Whole k) : look (q.view s.disk) k = look q.all k :=
  ((reach_inv h).good q m).truth k w

/-- Rot alone takes rows, and only those the store could not write back: a header that passed
no rot reads every row it did not lose as its commits wrote it. -/
theorem truth_clean {s : St} (h : Reach s) {q : Point} (m : q ∈ s.claimed)
    (r : q.rotted = false) {k : Key} (kp : q.Kept k) :
    look (q.view s.disk) k = look q.all k := by
  exact truth h m ⟨by simp [Point.torn_clean r], kp⟩

/-- The store holds every row of a partition that owes no restore its schema takes as its
commits wrote it, unless it is lost. -/
theorem held {s : St} (h : Reach s) {q : Point} (m : q ∈ s.claimed) {k : Key} (kp : q.Kept k)
    (dk : q.decl k = true) (o : q.owes k.part = false) : q.store k = look q.all k :=
  (((reach_inv h).good q m).held k).1 kp |>.2 dk o

/-- A restore reads from the kept runs alone the row its commits wrote, for every row it still
writes: one the schema takes that the store neither holds nor deleted since it owed one, unless
it is lost. -/
theorem restore_holds {s : St} (h : Reach s) {k : Key}
    (rd : s.head.readable = true) (dk : s.head.decl k = true) (o : s.head.owes k.part = true)
    (st : s.head.store k = none) (ps : s.head.passed k = false) (kp : s.head.Kept k) :
    (s.restore k).head.store k = look s.head.all k := by
  have g := (reach_inv h).head
  have um : s.head.managed s.head.decl k = false := by simp [Point.managed, o, st, ps]
  have := ((g.unmanaged rd k um).1 dk).2 kp
  have e : (s.restore k).head = s.head.restore s.disk k := rfl
  rw [e, Point.restore_store rd]
  simpa using this

/-- A row deleted while its partition owes a restore stays deleted: its id is held in the debt,
so the restore, which writes no held id, never writes it back, and the truth it would have
written is that the row is gone. -/
theorem skipped_gone {s : St} (h : Reach s) {q : Point} (m : q ∈ s.claimed) {k : Key}
    (ps : q.passed k = true) : q.store k = none ∧ look q.all k = none ∧ q.owes k.part = true :=
  (((reach_inv h).good q m).held k).2.1 ps

/-- Past rot, the compaction that drops the rotted frame keeps, for every row the store manages,
the store's row. -/
theorem rekeep_holds {s : St} (h : Reach s) (r : s.head.rotted = true)
    {k : Key} (kp : s.head.Kept k) (m : s.head.managed s.head.decl k = true) :
    look (s.compact.disk.named s.compact.head.index) k = s.head.store k := by
  have g := (reach_inv h).head
  rw [compact_named s g.below]
  simp only [r, ite_true]
  exact Point.rekeep_look g.keyed ((g.held k).1 kp).1 m

/-- A re-keep loses a key only where rot reached it and the store cannot write it back: the
store is unread, or its schema refuses the row. Every other key rot reached is written back by
the compaction that drops the rot. -/
theorem rekeep_loses {s : St} (h : Reach s) {k : Key} (m : s.compact.head.lost k = true) :
    s.head.lost k = true ∨ (∃ x ∈ s.head.torn, x.affects k = true) ∧
      (s.head.readable = false ∨ s.head.decl k = false) := by
  have g := (reach_inv h).head
  have m' : (s.head.lost k || (s.head.torn.any (·.affects k) &&
      (!s.head.readable || !s.head.managed s.head.decl k))) = true := m
  simp only [Bool.or_eq_true, Bool.and_eq_true, List.any_eq_true, Bool.not_eq_true'] at m'
  rcases m' with m' | ⟨⟨x, hx, a⟩, u⟩
  · exact Or.inl m'
  · refine Or.inr ⟨⟨x, hx, a⟩, ?_⟩
    cases rd : s.head.readable
    · exact Or.inl rfl
    · right
      have um : s.head.managed s.head.decl k = false := by
        rcases u with u | u
        · rw [rd] at u; cases u
        · exact u
      cases dk : s.head.decl k
      · rfl
      · have := ((g.unmanaged rd k um).1 dk).1 x (List.mem_append_right _ hx)
        rw [a] at this; cases this

/-- Rot is the only way to a header that re-keeps: no step but a fallback of either kind, which
reads the file of calls a compaction left behind with whatever rot it held, leads from headers
without rot to one with it. -/
theorem clean_step {s t : St} (st : Step s t) (nf : ∀ a, t.other = .later a → s.other = .later a)
    (na : ∀ o, t ≠ s.abandon o)
    (c : ∀ q ∈ s.points, q.rotted = false) (lf : ∀ a, s.other = .later a → a.rotted = false) :
    (∀ q ∈ t.points, q.rotted = false) ∧ (∀ a, t.other = .later a → a.rotted = false) := by
  have hd : s.head.rotted = false := c _ (by simp [St.points])
  have pushed : ∀ q : Point, q.rotted = false →
      ∀ p ∈ q :: s.points, p.rotted = false := by
    intro q e p m
    rcases List.mem_cons.mp m with m | m
    · subst m; exact e
    · exact c p m
  cases st with
  | put => exact ⟨pushed _ (by simpa [St.put] using hd), lf⟩
  | clear p =>
    exact ⟨pushed _ ((Point.put_rotted _ (.cleared p)).trans hd), lf⟩
  | append => exact ⟨c, lf⟩
  | wipe => exact ⟨c, lf⟩
  | compact => exact ⟨pushed _ rfl, fun a e => lf a (nf a e)⟩
  | copy => exact ⟨pushed _ rfl, fun a e => lf a (nf a e)⟩
  | fence => exact ⟨fun p m => by simp [St.fence, St.points] at m; subst m; exact hd, lf⟩
  | cut _ m _ _ =>
    refine ⟨fun p m' => ?_, fun a e => lf a (nf a e)⟩
    simp only [St.cut, St.points, List.mem_cons] at m'
    rcases m' with e | e | e
    · subst e; exact c _ m
    · subst e; exact hd
    · exact c p (by simp [St.points, e])
  | restore => exact ⟨pushed _ hd, lf⟩
  | restored => exact ⟨pushed _ hd, lf⟩
  | drop =>
    refine ⟨fun p m => ?_, fun a e => ?_⟩
    · simp only [St.unread, St.points, List.mem_cons, List.mem_map] at m
      rcases m with e | ⟨p', m', e⟩
      · subst e; exact hd
      · subst e; exact c p' (by simp [St.points, m'])
    · simp only [St.unread] at e
      cases e' : s.other with
      | later a' => rw [e'] at e; simp [Other.map] at e; subst e; exact lf a' e'
      | _ => rw [e'] at e; simp [Other.map] at e
  | empty => exact ⟨pushed _ hd, lf⟩
  | declare => exact ⟨pushed _ hd, lf⟩
  | fallback l _ => exact absurd (nf _ rfl) (by simp [l])
  | abandon => exact absurd rfl (na _)
  | rejoin l =>
    refine ⟨fun p m => ?_, fun _ e => by simp [St.rejoin] at e⟩
    simp only [St.rejoin, St.points, List.mem_cons] at m
    rcases m with m | m
    · subst m; exact lf _ l
    · exact c p (List.mem_cons_of_mem _ m)
  | leave => exact ⟨c, fun _ e => by simp [St.leave] at e⟩
  | join => exact ⟨c, fun _ e => by simp [St.join] at e⟩

/-- Steps alone, no fault and no fallback between them. -/
inductive Calm : St → St → Prop where
  | refl (s : St) : Calm s s
  | step {s t u : St} : Step s t → (∀ a, t.other = .later a → s.other = .later a) →
      (∀ o, t ≠ s.abandon o) → Calm t u → Calm s u

/-- The re-keep never repeats: once the fence after the compaction that re-kept lands, no header
a power cut can leave holds rot, through every step after it until rot strikes again or an open
falls back to the file the compaction left behind, whose open re-keeps again. -/
theorem rekeep_once (s : St) {t : St} (st : Calm s.compact.fence t) :
    ∀ q ∈ t.points, q.rotted = false := by
  suffices ∀ {u t : St}, Calm u t → (∀ q ∈ u.points, q.rotted = false) →
      (∀ a, u.other = .later a → a.rotted = false) → ∀ q ∈ t.points, q.rotted = false by
    refine this st (fun q m => ?_) (fun a e => ?_)
    · simp [St.fence, St.points] at m; subst m; rfl
    · simp [St.fence, St.compact] at e
  intro u t c
  induction c with
  | refl => exact fun c _ => c
  | step st nf na _ ih =>
    intro c lf
    have ⟨c', lf'⟩ := clean_step st nf na c lf
    exact ih c' lf'

theorem lay_sub {keep : Item → Bool} {x : Item} : ∀ {xs : List Item}, x ∈ lay keep xs → x ∈ xs
  | [], m => by simp [lay] at m
  | y :: ys, m => by
    simp only [lay] at m
    split at m
    · exact List.mem_cons_of_mem y (lay_sub m)
    · rcases List.mem_cons.mp m with e | e
      · exact e ▸ List.mem_cons_self
      · exact List.mem_cons_of_mem y (lay_sub e)

/-- A clear's index names no run of its partition, so nothing it leaves of it reads. -/
theorem cleared_drops {s : St} (h : Reach s) (r : s.head.readable = true) (p : Nat) :
    (∀ x ∈ s.disk.named (s.clear p).head.index, x.part ≠ p) ∧
      ∀ k : Key, k.part = p → (s.clear p).head.store k = none ∧
        look ((s.clear p).head.view s.disk) k = none := by
  have named : s.disk.named (s.clear p).head.index =
      (s.disk.named s.head.index).filter (fun x => decide (x.part ≠ p)) :=
    Disk.keep_named _ _ _ _ _ _
  have other : ∀ x ∈ s.disk.named (s.clear p).head.index, x.part ≠ p := by
    intro x m
    rw [named] at m
    simpa using (List.mem_filter.mp m).2
  refine ⟨other, fun k kp => ⟨?_, gones_look kp (fun x m => ?_) (reach_inv h).head.keyed⟩⟩
  · have : (s.clear p).head.store k = (s.head.put (.cleared p)).store k := rfl
    rw [this, Point.put_store r]
    simp [Item.affects, Item.value, kp]
  · cases a : x.affects k
    · rfl
    · exact absurd ((Item.affects_part a).trans kp) (other x m)

/-- A clear keeps a copy due in the index it lays, until a copy lands. -/
theorem cleared_due (s : St) (p : Nat) :
    p ∈ (s.clear p).head.index.clears ∧ (s.clear p).head.index.due = true := by
  simp [St.clear, Point.clear, Index.due]

theorem writes_slot {f : Bool} {n : Nat} {x : Item} : ∀ {d : Disk} {xs : List Item},
    (d.writes f xs).slot f n = some x → d.slot f n = some x ∨ x ∈ xs
  | _, [], e => Or.inl e
  | d, y :: ys, e => by
    rcases writes_slot (d := d.write f y) e with e | e
    · simp only [Disk.write, true_and] at e
      split at e
      · cases e; exact Or.inr List.mem_cons_self
      · exact Or.inl e
    · exact Or.inr (List.mem_cons_of_mem y e)

theorem lay_last {keep : Item → Bool} {x : Item} : ∀ {xs : List Item}, x ∈ lay keep xs →
    keep x ∧ ∃ k, x.key? = some k ∧ last k xs = some x
  | [], m => by simp [lay] at m
  | y :: ys, m => by
    simp only [lay] at m
    split at m
    · have ⟨kx, k, e, l⟩ := lay_last m
      exact ⟨kx, k, e, by simp [last, l]⟩
    · rename_i hs
      rcases List.mem_cons.mp m with e | e
      · subst e
        simp only [Bool.or_eq_true, Bool.not_eq_true', not_or] at hs
        cases kx : x.key? with
        | none => simp [stale, kx] at hs
        | some j =>
          have none : last j ys = none := by
            rw [last_none]
            intro z hz
            have := hs.1
            simp only [stale, kx, List.any_eq_true, not_exists, not_and] at this
            simpa using this z hz
          refine ⟨by simpa using hs.2, j, rfl, ?_⟩
          simp [last, none, Item.affects_key kx]
      · have ⟨kx, k, ek, l⟩ := lay_last e
        exact ⟨kx, k, ek, by simp [last, l]⟩

theorem fence_wiped {s : St} (w : s.wipes = true) (n : Nat) :
    s.fence.disk.slot (!s.head.index.file) n = none := by
  simp [St.fence, w, Disk.wipe]

theorem fence_slot {s : St} {g : Bool} (n : Nat) (ne : g ≠ !s.head.index.file) :
    s.fence.disk.slot g n = s.disk.slot g n := by
  simp only [St.fence]
  split
  · simp [Disk.wipe, ne]
  · rfl

/-- After a copy, the fence after it, the next compaction and the fence after that, the kept
file copied from is empty and every slot of the other is a live row the copy laid or an item the
copy's compaction or the next laid: no item of a cleared partition, nor any a `gone` or a newer row stood over before
the copy is on either kept file. The fence after the copy alone empties no kept file, since the
file of calls the copy's compaction left behind names the one copied from, so an open that falls
back to it reads its kept runs whole (`truth`); the next compaction writes over that file of calls,
and the fence after it empties the kept file. -/
theorem copied_clean (s : St) (n : Nat) :
    s.copy.fence.compact.fence.disk.slot s.head.index.file n = none ∧
      ∀ x, s.copy.fence.compact.fence.disk.slot (!s.head.index.file) n = some x →
        (x.isRow ∧ ∃ k, x.key? = some k ∧ look (s.disk.named s.head.index) k = x.value) ∨
          x ∈ s.shift.head.fresh s.shift.head.decl s.shift.disk ∨
          x ∈ s.copy.fence.head.fresh s.copy.fence.head.decl s.copy.fence.disk := by
  have ne : ∀ b : Bool, (!b) ≠ b := by intro b; cases b <;> simp
  have file : s.copy.fence.compact.head.index.file = !s.head.index.file := rfl
  have w : s.copy.fence.compact.wipes = true := by
    simp [St.wipes, St.compact, St.fence, St.copy, St.shift]
  have nw : s.copy.wipes = false := by
    simp [St.wipes, St.copy, St.compact, St.shift]
  have first : s.copy.fence.disk = s.copy.disk := by simp [St.fence, nw]
  constructor
  · have := fence_wiped w n
    rw [file, Bool.not_not] at this
    exact this
  · intro x e
    rw [fence_slot n (by rw [file]; exact Ne.symm (ne _))] at e
    rcases writes_slot (f := !s.head.index.file) e with e | e
    · rw [first] at e
      rcases writes_slot (f := !s.head.index.file) e with e | e
      · rcases writes_slot (f := !s.head.index.file) e with e | e
        · simp [Disk.wipe] at e
        · left
          have ⟨row, k, ek, lk⟩ := lay_last e
          exact ⟨row, k, ek, by simp [look, lk]⟩
      · exact Or.inr (Or.inl e)
    · exact Or.inr (Or.inr e)

/-- So once nothing of partition `p` stands after its clear, a copy, the next compaction and
their fences leave on either kept file no item of `p` but those the two compactions laid, from the
records since. -/
theorem cleared_gone {s : St} {p : Nat}
    (none : ∀ k : Key, k.part = p → look (s.disk.named s.head.index) k = none) (n : Nat)
    (f : Bool) (x : Item) (e : s.copy.fence.compact.fence.disk.slot f n = some x)
    (xp : x.part = p) :
    x ∈ s.shift.head.fresh s.shift.head.decl s.shift.disk ∨
      x ∈ s.copy.fence.head.fresh s.copy.fence.head.decl s.copy.fence.disk := by
  have c := copied_clean s n
  by_cases ef : f = s.head.index.file
  · subst ef; rw [c.1] at e; cases e
  · have : f = !s.head.index.file := by
      revert ef; cases f <;> cases s.head.index.file <;> simp
    subst this
    rcases c.2 x e with ⟨row, k, ek, lk⟩ | fr
    · exfalso
      have kp : k.part = p := by
        rw [← xp]
        cases x <;> simp only [Item.key?, Option.some.injEq, reduceCtorEq] at ek <;> subst ek <;> rfl
      rw [none k kp] at lk
      cases x with
      | row j v => simp [Item.value] at lk
      | gone => simp [Item.isRow] at row
      | cleared => simp [Item.isRow] at row
    · exact fr

theorem lay_length (keep : Item → Bool) : ∀ xs : List Item, (lay keep xs).length ≤ xs.length
  | [] => by simp [lay]
  | x :: xs => by
    have := lay_length keep xs
    simp only [lay]; split <;> simp <;> omega

/-- Each copy lays no more than the items the last laid and the moves since. -/
theorem copy_cost {s : St} (h : Reach s) :
    (copied (s.disk.named s.head.index)).length ≤ s.head.index.laid + s.head.index.moves := by
  have c := (reach_inv h).head.cost
  have := lay_length Item.isRow (s.disk.named s.head.index)
  have := List.length_filterMap_le (s.disk.slot s.head.index.file) s.head.index.runs
  simp only [Point.Cost, copied, Disk.named] at *
  omega


/-- A partition a clear dropped stays named in every index the moves after it lay, so the copy
stays due until one lands. -/
theorem clears_stay {s : St} {p : Nat} (m : p ∈ s.head.index.clears) :
    p ∈ s.compact.head.index.clears ∧ s.compact.head.index.due = true := by
  have : p ∈ s.compact.head.index.clears := by
    simp only [St.compact]
    exact m
  refine ⟨this, ?_⟩
  simp only [Index.due, Bool.or_eq_true, Bool.not_eq_true']
  right
  cases e : s.compact.head.index.clears with
  | nil => rw [e] at this; cases this
  | cons => rfl

/-- The store is unread in every header an open can read: those a power cut can leave, those a
fallback can read and the one left. -/
def Unread (s : St) : Prop :=
  (∀ q ∈ s.points, q.readable = false) ∧ (∀ o ∈ s.olders, o.readable = false) ∧
    (∀ a ∈ s.other.lefts, a.readable = false)

theorem unread_all (s : St) : Unread s.unread := by
  refine ⟨fun q m => ?_, fun o m => ?_, fun a m => ?_⟩
  · simp only [St.unread, St.points, List.mem_cons, List.mem_map] at m
    rcases m with e | ⟨_, _, e⟩ <;> subst e <;> rfl
  · simp only [St.unread, St.olders, Other.olders_map, List.map_append.symm, List.mem_map] at m
    obtain ⟨_, _, e⟩ := m; subst e; rfl
  · simp only [St.unread, Other.lefts_map, List.mem_map] at m
    obtain ⟨_, _, e⟩ := m; subst e; rfl

/-- An emptying is done again until its setup's commit: once the store is unread, no step but
that commit reads it again, and a power cut before the commit lands, between the emptying and
the compaction of its open too, leaves only headers whose store is unread, so the next open
empties it again. -/
theorem empties_again {s t : St} (u : Unread s) (st : Step s t) :
    Unread t ∨ ∃ decl, t = s.empty decl := by
  have ⟨c, ol, lf⟩ := u
  have all : ∀ q ∈ s.claimed, q.readable = false := fun q m => by
    rcases St.mem_claimed.mp m with m | m | m
    · exact c q m
    · exact ol q m
    · exact lf q m
  have hd : s.head.readable = false := c _ (by simp [St.points])
  have pushed : ∀ q : Point, q.readable = false → ∀ p ∈ q :: s.points, p.readable = false := by
    intro q e p m
    rcases List.mem_cons.mp m with m | m
    · subst m; exact e
    · exact c p m
  have olds : ∀ o ∈ [s.head] ++ s.olders, o.readable = false := fun o m => by
    rcases List.mem_append.mp m with e | e
    · rw [List.mem_singleton] at e; subst e; exact hd
    · exact ol o e
  have prior : ∀ o ∈ ([] : List Point) ++ s.prior, o.readable = false := fun o m =>
    ol o (List.mem_append_right _ (by simpa using m))
  have none : ∀ o ∈ ([] : List Point), o.readable = false := fun _ m => by simp at m
  cases st with
  | put _ r _ _ => rw [hd] at r; cases r
  | clear _ _ r => rw [hd] at r; cases r
  | append => exact Or.inl u
  | wipe => exact Or.inl u
  | compact => exact Or.inl ⟨pushed _ hd, olds, none⟩
  | copy => exact Or.inl ⟨pushed _ hd, olds, none⟩
  | fence =>
    refine Or.inl ⟨fun p m => by simp [St.fence, St.points] at m; subst m; exact hd,
      fun o m => ol o ?_, lf⟩
    change o ∈ s.other.olders ++ [] at m
    rw [List.append_nil] at m
    exact List.mem_append_left _ m
  | @cut _ o _ m mo _ =>
    refine Or.inl ⟨fun p m' => ?_, fun o' m' => ?_,
      fun a m' => all a (cut_claimed mo a (List.mem_append_right _ m'))⟩
    · simp only [St.cut, St.points, List.mem_cons] at m'
      rcases m' with e | e | e
      · subst e; exact c _ m
      · subst e; exact hd
      · exact c p (by simp [St.points, e])
    · change o' ∈ o.olders ++ s.olders at m'
      rcases List.mem_append.mp m' with e | e
      · exact all o' (cut_claimed mo o' (List.mem_append_left _ e))
      · exact ol o' e
  | restore _ r => rw [hd] at r; cases r
  | restored _ r => rw [hd] at r; cases r
  | drop _ _ _ r => rw [hd] at r; cases r
  | empty decl => exact Or.inr ⟨decl, rfl⟩
  | declare _ _ _ r => rw [hd] at r; cases r
  | fallback o _ =>
    refine Or.inl ⟨fun p m => ?_, prior, fun a m => ?_⟩
    · change p ∈ _ :: s.back at m
      rcases List.mem_cons.mp m with m | m
      · subst m; exact ol _ (by simp [St.olders, o, Other.olders])
      · exact c p (List.mem_cons_of_mem _ m)
    · change a ∈ [s.head] at m
      rw [List.mem_singleton] at m; subst m; exact hd
  | abandon o =>
    refine Or.inl ⟨fun p m => ?_, fun _ m => by simp [St.abandon, St.olders, Other.olders] at m,
      none⟩
    change p ∈ [_] at m
    rw [List.mem_singleton] at m; subst m; exact ol _ (by simp [St.olders, o, Other.olders])
  | rejoin l =>
    refine Or.inl ⟨fun p m => ?_, fun o m => ?_, none⟩
    rotate_left
    · change o ∈ [s.head] ++ s.prior at m
      rcases List.mem_append.mp m with e | e
      · rw [List.mem_singleton] at e; subst e; exact hd
      · exact ol o (List.mem_append_right _ e)
    change p ∈ _ :: s.back at m
    rcases List.mem_cons.mp m with m | m
    · subst m; exact lf _ (by simp [l, Other.lefts])
    · exact c p (List.mem_cons_of_mem _ m)
  | leave o =>
    refine Or.inl ⟨c, prior, fun a m => ?_⟩
    change a ∈ [_] at m
    rw [List.mem_singleton] at m; subst m; exact ol _ (by simp [St.olders, o, Other.olders])
  | join => exact Or.inl ⟨c, prior, none⟩

/-- After the setup's commit, every header a power cut can leave but its own holds the store
unread: a cut back past the commit empties it again. -/
theorem empty_back {s : St} {decl : Key → Bool} (u : Unread s) :
    ∀ q ∈ (s.empty decl).back, q.readable = false :=
  fun q m => u.1 q (by simpa [St.empty, St.points] using m)

/-- While a file of calls is left, no step reads a kept run or the store's rows for one, and none
changes a kept file but by staging writes no header names: a restore, its end, a compaction, a
copy, an emptying, its setup and a schema change each wait for the rejoin, and a fence empties no
kept file. While the file of the later epoch is left the store's open refuses, so no commit lands
either; while the file a compaction left behind is left the store serves from the current file,
whose commits append their records as ever. The header a fallback reads is the one a compaction
left behind, whose kept runs no fence has emptied (`truth`), and each rejoin reads the left header
again, or keeps the current one, every claim of which holds, over the same kept files. -/
theorem St.files_claimed {s : St} {q : Point} (m : q ∈ s.files) : q ∈ s.claimed := by
  rcases List.mem_cons.mp m with e | m
  · subst e; exact s.head_claimed
  · rcases List.mem_append.mp m with m | m
    · exact St.olders_claimed (List.mem_append_left _ m)
    · exact St.left_claimed m

/-- No step empties or writes over a slot of a kept file that a file of calls on disk names, the
current one or the one beside it, whether a fallback reads it or it is left: a fence empties
only the kept file neither names, a copy writes only the one neither names, and every other write
lands past the slots they name (`docs/spec/storage/outbox.md, Compact`). -/
theorem spares {s t : St} (h : Reach s) (st : Step s t) :
    ∀ q ∈ s.files, t.disk.named q.index = s.disk.named q.index := by
  intro q m
  have b := ((reach_inv h).good q (St.files_claimed m)).below
  have side : ∀ {g : Bool}, g ≠ s.head.index.file →
      (∀ o ∈ s.other.olders, o.index.file ≠ g) → s.other.lefts = [] → q.index.file ≠ g := by
    intro g ne o l
    rcases List.mem_cons.mp m with e | m
    · subst e; exact Ne.symm ne
    · rcases List.mem_append.mp m with m | m
      · exact o q m
      · rw [l] at m; cases m
  cases st with
  | append f xs => exact (Disk.writes_named b f xs).1
  | wipe l ne _ o =>
    exact (Disk.wipe_named (side ne (fun p m => o p (List.mem_append_left _ m))
      (Other.lefts_nil l))).1
  | compact => exact (Disk.writes_named b _ _).1
  | copy l _ o _ =>
    have ne : (!s.head.index.file) ≠ s.head.index.file := by cases s.head.index.file <;> simp
    have f := side ne (fun p m' => by rw [o p (List.mem_append_left _ m')]; exact Ne.symm ne)
      (Other.lefts_nil l)
    exact (other_keep f b _ _).1
  | fence =>
    cases w : s.wipes
    · simp [St.fence, w]
    · have ne : (!s.head.index.file) ≠ s.head.index.file := by cases s.head.index.file <;> simp
      have f := side ne (fun p m' => by
          cases e : s.other <;> rw [e] at m' <;> simp [Other.olders] at m'
          subst m'; rw [St.wipes_older w e]; exact Ne.symm ne)
        (Other.lefts_nil (St.wipes_left w))
      simp only [St.fence, w, ite_true]
      exact (Disk.wipe_named f).1
  | put | clear | cut | restore | restored | drop | empty | declare | fallback | abandon | rejoin
  | leave | join => rfl

theorem left_reads {s t : St} (l : s.other.isLeft = true) (st : Step s t) :
    t.disk = s.disk ∨ ∃ f xs, t.disk = s.disk.writes f xs := by
  have n : ∀ {P : Prop}, s.other.isLeft = false → P := fun e => by simp [e] at l
  have o : ∀ {P : Prop} {o : Point}, s.other = .older o → P := fun e => by
    simp [e, Other.isLeft] at l
  cases st with
  | put | clear => exact Or.inl rfl
  | append f xs => exact Or.inr ⟨f, xs, rfl⟩
  | wipe l' => exact n l'
  | compact l' => exact n l'
  | copy l' => exact n l'
  | fence =>
    have w : s.wipes = false := by
      unfold St.wipes; split <;> simp_all [Other.isLeft]
    exact Or.inl (by simp [St.fence, w])
  | cut => exact Or.inl rfl
  | restore l' => exact n l'
  | restored l' => exact n l'
  | drop l' => exact n l'
  | empty _ l' => exact n l'
  | declare _ _ l' => exact n l'
  | fallback e => exact o e
  | abandon e => exact o e
  | rejoin => exact Or.inl rfl
  | leave e => exact o e
  | join => exact Or.inl rfl

end Embedded.Shelf
