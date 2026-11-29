/-!
# Layout: two changes to the component's tables, against today's

Lane wlayoutdesign (`arch/layout-1128.md`). Two models.

## (a) A held field's head not rewritten by a holding push

`docs/spec/fields/log.yaml, Holding`: a push whose transaction holds the row folds the field's
rows and its call's own records into the head and writes the head, the row's render, in one
commit. The candidate: the push writes the render and logs its records, and leaves the head to
the settle, which folds a prefix of the log.

- `rendered_same`: for every interleaving of pushes and settles (each settle folding any prefix
  of the log), the row renders the same value after every step, so every record's outcome, a
  function of the state it folds over, is the same.
- `conflict_same`: under Convex's OCC (a transaction that read a key some transaction committed a
  write of inside its window runs again), the pairs that conflict are the same: every holding push
  and every settle reads and writes the application row, so the head adds no pair the row does not
  already make.
- `reads_grow`: the candidate's push folds every row the settle has not, so with no settle between
  them the k-th push reads k - 1 rows where today's reads none.

## (b) A view's origins resolved by the pages it read (`log.yaml, Highest`)

Today every origin of a placed row costs one `fieldIds` lookup. The change: an origin a page this
view already read holds takes that page's key; any other is looked up, and the page its key names
is read (it is read for the cut anyway).

- `paged_same`: where the map and the pages agree (each id lies in at most one page, and the map
  names the page that holds it), both resolve every origin to the same key.
- `one_page`, `three_pages`: thirty origins in one page cost one lookup, in three pages three
  (today: thirty either way).
- `split_agree`, `moving_same`: a page split in flight (`fieldMoves` written, `fieldIds` not yet
  filed) keeps the map, read through its moves as `Ids.key` reads it, agreeing with the pages, so
  page-first resolution gives `Ids.key`'s keys there too; `file_same`: filing changes no key;
  `split_one`: six ids, three moved, resolve in two lookups to the pages that hold them.
-/

namespace Embedded.Layout

/-! ## (a) -/

section Head

variable {S R V : Type} (ap : S → R → S) (render : S → V)

/-- One step: a push of a call's records, or a settle folding the log's first `n` rows. -/
inductive Step (R : Type)
  | push (records : List R)
  | settle (n : Nat)

/-- Today: the push folds its records into the head; a settle has nothing left to fold. -/
def today (head : S) : Step R → S
  | .push records => records.foldl ap head
  | .settle _ => head

/-- The candidate's state: the head the last settle wrote and the rows logged past it. -/
structure Logged (S R : Type) where
  head : S
  log : List R

/-- The candidate: a push logs its records and renders the head folded over the whole log; a
settle folds a prefix of the log into the head. -/
def later : Logged S R → Step R → Logged S R
  | ⟨head, log⟩, .push records => ⟨head, log ++ records⟩
  | ⟨head, log⟩, .settle n => ⟨(log.take n).foldl ap head, log.drop n⟩

/-- What the candidate's row renders. -/
def shown (state : Logged S R) : V := render (state.log.foldl ap state.head)

def runToday (head : S) (steps : List (Step R)) : List V :=
  (steps.foldl (fun (acc : S × List V) step =>
    let next := today ap acc.1 step
    (next, acc.2 ++ [render next])) (head, [])).2

def runLater (state : Logged S R) (steps : List (Step R)) : List V :=
  (steps.foldl (fun (acc : Logged S R × List V) step =>
    let next := later ap acc.1 step
    (next, acc.2 ++ [shown ap render next])) (state, [])).2

/-- The candidate's head folded over its log is today's head, after every step. -/
theorem later_folds (state : Logged S R) (step : Step R) :
    (later ap state step).log.foldl ap (later ap state step).head =
      today ap (state.log.foldl ap state.head) step := by
  cases state with
  | mk head log =>
    cases step with
    | push records => simp [later, today, List.foldl_append]
    | settle n =>
      simp only [later, today]
      rw [← List.foldl_append, List.take_append_drop]

theorem run_same (head : S) (state : Logged S R) (h : state.log.foldl ap state.head = head)
    (acc : List V) (steps : List (Step R)) :
    (steps.foldl (fun (acc : Logged S R × List V) step =>
        let next := later ap acc.1 step
        (next, acc.2 ++ [shown ap render next])) (state, acc)).2 =
      (steps.foldl (fun (acc : S × List V) step =>
        let next := today ap acc.1 step
        (next, acc.2 ++ [render next])) (head, acc)).2 := by
  induction steps generalizing head state acc with
  | nil => rfl
  | cons step rest ih =>
    simp only [List.foldl_cons]
    have hs := later_folds ap state step
    rw [h] at hs
    have hshown : shown ap render (later ap state step) = render (today ap head step) := by
      simp only [shown, hs]
    rw [hshown]
    exact ih _ _ hs _

/-- `rendered_same`: from the same start, the row renders the same value after every step of
every interleaving. -/
theorem rendered_same (head : S) (steps : List (Step R)) :
    runLater ap render ⟨head, []⟩ steps = runToday ap render head steps :=
  run_same ap render head ⟨head, []⟩ rfl [] steps

/-- `reads_grow`: with no settle between them, the candidate's pushes log every record, which the
next push folds again (today's push folds none of them again). -/
theorem reads_grow (head : S) (calls : List (List R)) :
    ((calls.map Step.push).foldl (later ap) ⟨head, []⟩).log = calls.flatten := by
  suffices h : ∀ (log : List R), ((calls.map Step.push).foldl (later ap) ⟨head, log⟩).log =
      log ++ calls.flatten by simpa using h []
  induction calls with
  | nil => simp
  | cons c cs ih => intro log; simp [later, ih, List.append_assoc]

end Head

/-- The documents a transaction reads or writes. `range` is the field's log past the cursor, which
an insert into the log writes. -/
inductive Key
  | row
  | head
  | range
  deriving DecidableEq, Repr

/-- The transactions that meet on a held field. -/
inductive Kind
  | push
  | settle
  deriving DecidableEq, Repr

def readsToday : Kind → List Key
  | .push => [.row, .head]
  | .settle => [.row, .head, .range]

def writesToday : Kind → List Key
  | .push => [.row, .head]
  | .settle => [.row, .head, .range]

/-- The candidate's push also reads the log past the head, and inserts into it. -/
def readsLater : Kind → List Key
  | .push => [.row, .head, .range]
  | .settle => [.row, .head, .range]

def writesLater : Kind → List Key
  | .push => [.row, .range]
  | .settle => [.row, .head, .range]

/-- Convex's OCC on a pair: `t` runs again when `t'` commits inside its window a write of a key
`t` read. -/
def conflicts (reads writes : Kind → List Key) (t t' : Kind) : Bool :=
  (writes t').any (fun key => (reads t).contains key)

/-- `conflict_same`: the head rewrite adds no conflicting pair. -/
theorem conflict_same (t t' : Kind) :
    conflicts readsToday writesToday t t' = conflicts readsLater writesLater t t' := by
  cases t <;> cases t' <;> decide

/-- And every pair conflicts on the row alone. -/
theorem row_alone (t t' : Kind) : conflicts readsToday writesToday t t' = true := by
  cases t <;> cases t' <;> decide

/-! ## (b) -/

section Ids

variable {I K : Type} [DecidableEq I]

/-- A view's resolution of its origins. `map` is the `fieldIds` lookup; `page k` the ids the page
keyed `k` holds. -/
structure Pages (I K : Type) where
  map : I → Option K
  page : K → List I

/-- The map and the pages agree: the map names the page an id lies in, and no other page holds
it (`log.yaml, Filed`, `Split`). -/
def Pages.agree (p : Pages I K) : Prop :=
  ∀ i k, i ∈ p.page k ↔ p.map i = some k

/-- Today: one lookup an origin. -/
def resolveToday (p : Pages I K) (ids : List I) : List (Option K) := ids.map p.map

/-- The change: an origin a loaded page holds takes its key; any other is looked up and the
page its key names is loaded. Returns the keys and the lookups made. -/
def resolvePaged (p : Pages I K) : List K → List I → List (Option K) × Nat
  | _, [] => ([], 0)
  | loaded, i :: rest =>
    match loaded.find? (fun k => (p.page k).contains i) with
    | some k =>
      let (keys, n) := resolvePaged p loaded rest
      (some k :: keys, n)
    | none =>
      let k := p.map i
      let (keys, n) := resolvePaged p (match k with | some k => k :: loaded | none => loaded) rest
      (k :: keys, n + 1)

theorem paged_same (p : Pages I K) (h : p.agree) (loaded : List K) (ids : List I) :
    (resolvePaged p loaded ids).1 = resolveToday p ids := by
  induction ids generalizing loaded with
  | nil => rfl
  | cons i rest ih =>
    simp only [resolvePaged, resolveToday, List.map_cons]
    split
    · next k hk =>
      have hin : i ∈ p.page k := by
        have := List.find?_some hk
        simpa using this
      simp only [List.cons.injEq]
      exact ⟨((h i k).mp hin).symm, ih loaded⟩
    · simp only [List.cons.injEq, true_and]
      exact ih _

/-- A lookup is made only for an origin no loaded page holds, and each found one loads a page no
loaded page was: the lookups are the pages loaded plus the origins no page holds. -/
def onePage : Pages Nat Nat :=
  ⟨fun i => if i < 30 then some 0 else none, fun k => if k = 0 then List.range 30 else []⟩

theorem one_page : (resolvePaged onePage [] (List.range 30)).2 = 1 := by decide

theorem one_page_today : (resolveToday onePage (List.range 30)).length = 30 := by decide

def threePages : Pages Nat Nat :=
  ⟨fun i => if i < 30 then some (i % 3) else none,
   fun k => (List.range 30).filter (fun i => i % 3 = k)⟩

theorem three_pages : (resolvePaged threePages [] (List.range 30)).2 = 3 := by decide

theorem three_pages_same :
    (resolvePaged threePages [] (List.range 30)).1 = resolveToday threePages (List.range 30) := by
  decide

/-! ### A split in flight (`log.yaml, Split`)

A fold that splits page `k` writes the new pages and a `fieldMoves` document naming, for each id
it moved, the page that now holds it; `fieldIds` still names `k` until a later fold files the
moves. A view between the two resolves an id as `Ids.key` does: its filed page, or where a
pending move of that page sent it. -/

variable [DecidableEq K]

/-- `ids` is `fieldIds`; `moves k` the pending moves of page `k`. -/
structure Filed (I K : Type) where
  ids : I → Option K
  moves : K → I → Option K

/-- `Ids.key`: the filed page, or the page a pending move of it names. -/
def Filed.key (f : Filed I K) (i : I) : Option K :=
  match f.ids i with
  | none => none
  | some k => match f.moves k i with
    | some k' => some k'
    | none => some k

/-- The pages after splitting `k`: an id `dest` sends to `j` leaves `k` for `j`. -/
def splitPages (page : K → List I) (k : K) (dest : I → Option K) (j : K) : List I :=
  if j = k then (page k).filter (fun i => dest i = none)
  else page j ++ (page k).filter (fun i => dest i = some j)

/-- The split's `fieldMoves`: each id of `k` that `dest` sends on names its new page. -/
def Filed.split (f : Filed I K) (page : K → List I) (k : K) (dest : I → Option K) : Filed I K :=
  { f with moves := fun j i => if j = k ∧ i ∈ page k then
      (match dest i with | some k' => some k' | none => f.moves j i) else f.moves j i }

/-- `split_agree`: a split keeps the map, read through its moves, agreeing with the pages, so
`paged_same` holds while it is in flight. The fold that splits `k` holds no moves of it
(`Field.fold` refuses a field whose ids are moving), files every id of `k` at `k`, and sends ids
only to fresh pages. -/
theorem split_agree (f : Filed I K) (page : K → List I) (k : K) (dest : I → Option K)
    (h : ∀ i j, i ∈ page j ↔ f.key i = some j)
    (still : ∀ i, f.moves k i = none)
    (src : ∀ i, i ∈ page k → f.ids i = some k)
    (fresh : ∀ i j, dest i = some j → j ≠ k ∧ page j = []) :
    ∀ i j, i ∈ splitPages page k dest j ↔ (f.split page k dest).key i = some j := by
  intro i j
  by_cases hi : i ∈ page k
  · have hid := src i hi
    have hkey : (f.split page k dest).key i = (match dest i with | some k' => some k' | none => some k) := by
      simp only [Filed.key, Filed.split, hid, hi, and_self, ite_true]
      cases dest i <;> simp [still]
    rw [hkey]
    cases hd : dest i with
    | none =>
      simp only [splitPages]
      by_cases hj : j = k
      · subst hj; simp [hi, hd]
      · simp only [hj, ite_false, List.mem_append, List.mem_filter, hd, reduceCtorEq, decide_false,
          and_false, or_false, Option.some.injEq]
        constructor
        · intro hm
          have := (h i j).mp hm
          have := (h i k).mp hi
          simp_all
        · intro e; exact absurd e.symm hj
    | some d =>
      have ⟨hdk, hempty⟩ := fresh i d hd
      simp only [splitPages]
      by_cases hj : j = k
      · subst hj; simp [hi, hd, hdk]
      · simp only [hj, ite_false, List.mem_append, List.mem_filter, hd, Option.some.injEq,
          decide_eq_true_eq]
        constructor
        · rintro (hm | ⟨_, e⟩)
          · have := (h i j).mp hm
            have := (h i k).mp hi
            simp_all
          · exact e
        · intro e; subst e; exact Or.inr ⟨hi, rfl⟩
  · have hkey : (f.split page k dest).key i = f.key i := by
      simp only [Filed.key, Filed.split]
      cases f.ids i with
      | none => rfl
      | some k0 => simp [hi]
    rw [hkey, ← h i j]
    simp only [splitPages]
    by_cases hj : j = k
    · subst hj; simp [hi]
    · simp [hj, hi]

/-- Filing the moves (`Ids.file`) rewrites `fieldIds` to what the moves named and drops them: the
key of every id is unchanged, so the agreement and `paged_same` survive it. -/
def Filed.file (f : Filed I K) : Filed I K := ⟨f.key, fun _ _ => none⟩

omit [DecidableEq I] [DecidableEq K] in
theorem file_same (f : Filed I K) (i : I) : f.file.key i = f.key i := by
  show (match f.key i with
    | none => none
    | some k => match (none : Option K) with
      | some k' => some k'
      | none => some k) = f.key i
  cases f.key i <;> rfl

/-- `moving_same`: while a split is in flight, page-first resolution gives the keys `Ids.key`
gives through the moves. -/
theorem moving_same (f : Filed I K) (page : K → List I) (k : K) (dest : I → Option K)
    (h : ∀ i j, i ∈ page j ↔ f.key i = some j)
    (still : ∀ i, f.moves k i = none)
    (src : ∀ i, i ∈ page k → f.ids i = some k)
    (fresh : ∀ i j, dest i = some j → j ≠ k ∧ page j = [])
    (loaded : List K) (ids : List I) :
    (resolvePaged ⟨(f.split page k dest).key, splitPages page k dest⟩ loaded ids).1 =
      resolveToday ⟨(f.split page k dest).key, splitPages page k dest⟩ ids :=
  paged_same ⟨(f.split page k dest).key, splitPages page k dest⟩
    (split_agree f page k dest h still src fresh) loaded ids

/-- One page of six ids split at `0`: ids 3 to 5 move to page `1`. -/
def splitOne : Filed Nat Nat := ⟨fun i => if i < 6 then some 0 else none, fun _ _ => none⟩

def splitBefore : Nat → List Nat := fun k => if k = 0 then List.range 6 else []

def splitDest : Nat → Option Nat := fun i => if 3 ≤ i ∧ i < 6 then some 1 else none

theorem split_one :
    let moved : Pages Nat Nat :=
      ⟨(splitOne.split splitBefore 0 splitDest).key, splitPages splitBefore 0 splitDest⟩
    (resolvePaged moved [] (List.range 6)).1 = [some 0, some 0, some 0, some 1, some 1, some 1] ∧
      (resolvePaged moved [] (List.range 6)).2 = 2 := by
  decide

end Ids

end Embedded.Layout
