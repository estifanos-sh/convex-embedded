/-!
# Containers nested at any depth on the chunk core

The model of a list or tree whose items nest a list, a tree or a map holding a text
(`docs/spec/fields/kinds.yaml`, Composed; `docs/spec/fields/merge.yaml`, Holds). `Items.lean` proves
one level: an item's container is addressed by the item's id. Here an address is a path of such ids,
a drop takes everything below it, and what a push reads is counted.

- **Addresses.** A container stands at the ids of the items above it, outermost first. A write whose
  path names an item that is gone is no work (`absent`); a drop frees every container under its item
  and no other (`drop_frees`, `drop_keeps`), and a write on one item leaves every other container as
  it stood (`write_apart`).
- **What is owed.** What one transaction can't free, a drop leaves in one document of its own
  (`Owed`), written once. A reader is answered the same before, during and after the passes that free
  it and the one that deletes it (`pass_unseen`, `close_unseen`), and a pass frees nothing that is
  not owed (`pass_spares`), an item put meanwhile among them (`put_between`), which a range of ids
  would lose (`range_loses`). Containers are kept by the state's generation, so a re-seed that puts a
  dropped id again answers its value whole (`reseed_whole`); in one generation it loses the item
  (`one_generation_loses`). A follow reads only the documents of drops since it asked
  (`since_answers`), so no pass over an older one runs it again (`since_quiet`).
- **One drop names many items** (`runs`), as runs of consecutive counters of one author, each a
  counter the writer's view held. The runs cover those items and no other (`runs_exact`), so an item
  the writer never saw stays (`unseen_stays`), and clearing a list is one command: of one run where
  one author pasted it (`clear_once`), of one run an item where they came one at a time
  (`runs_apart`). A re-key maps each id and builds the runs again (`rekey_exact`), never a run by its
  ends (`ends_lose`). A drop owes what it removed, so a second clear owes nothing (`cleared_twice`).
- **A dropped node takes the nodes under it**, out of the tree's index in the drop's own fold, so no
  later move or edit reaches them (`taken_stays`). Only containers are ever owed. Left in the
  index, a child another writer put under the node would stay stored, hidden, and no page would show
  it. Taking it out instead shows the same field after every history in which no put names an id already stored
  (`taken_shows`), and stores nothing that is not shown (`taken_whole`). A put that names a dropped id again is the one place the two differ
  (`reput_differs`), and a device does that to take a landing back. It leaves the tree the landing
  replaced where it puts back or hangs every node after its parent (`back_restores`), and loses a
  node where it hangs the moved ones first (`hangs_first_loses`). Each node it puts back has its
  containers still, for a device keeps those a retained landing names (`parted_keeps`). At the deployment every history is
  `Fair`: a written `_id` the base lacks is refused (`docs/spec/fields/kinds.yaml`, Opaque), a new one
  is assigned at commit, a restore mints its own, and a record folds once, resent or replayed after an
  emptying, for it keeps its claim and a filed counter runs nothing again
  (`docs/spec/mutations/admission.yaml`, Claim; `docs/spec/storage/outbox.md`, Twice).
- **A fold searches the tree it has made** (`look`). The nodes under a dropped one are found in the
  row's value overlaid with what the fold placed itself (`look_fold`), never in the two joined: a
  node the fold hung elsewhere still stands under the dropped one in the value (`joined_takes`).
- **What the search starts from** (`stale_search`). The render of the tree the fold reads, never a
  document carrying pending writes, and the overlay holds every change since, across records and
  kept folds.
- **A write beside what is owed** is judged by the items above it (`owed_write`), so no container a
  document names is written after its drop (`writes_quiet`, `drops_quiet`).
- **A generation's start decides what every later writer of a container needs** (`Gen`). The whole
  first state is computed once, as today: every `_id` comes from one counter over the value
  (`named_apart`; a counter per container gives siblings one `_id`, `siblings_meet`), and the writer
  and tie it picks are recorded, for a later pick would see other writers (`two_ties`). A container
  laid later keeps the `_id`s its value names and mints only character and place keys, each read
  with its container's address.
- **Incarnations start at the generation's floor** and the control keeps the top of all used, which
  is the next generation's floor, so no incarnation of one generation is another's (`floor_apart`)
  and a row naming one below the floor is keyed against a replaced state (`stale_below`); numbering
  each generation from its own start reuses them (`restart_reuses`).
- **A row spans as many queries as it needs.** The key space of a follow is cut into ranges, each
  its own query: they hold every key once (`split_covers`), each fits where each container does
  (`parts_fit`), and Convex answers a client's queries at one snapshot, which this model takes as
  given. Answers from two snapshots state what no version had (`torn`), so a row lands only with all
  its parts.
- **A container is written when it is first edited** (`lazy_is_eager`). Until then it is the first
  state of its item's value alone, so a re-seed and a plain write lay nothing, and no transaction
  holds a row's containers at once. This asks that an item's first state number from its own value,
  never from a counter shared across the field.
- **Cost** (`Cost`). A push reads the control, the chunk its item stands in and the containers it
  names. `today` reads every item's container and rewrites every item's router.
- **Names** (`placedName`). A push's check asks for the name of a writer only where an op places a
  key. A delete and a mark place none: a mark is kept by the positions its span covers.
-/

namespace Embedded.Nested

/-! ## Addresses -/

abbrev Address := List Nat

/-- `p` is `a` or stands above it. -/
def above : Address → Address → Bool
  | [], _ => true
  | _ :: _, [] => false
  | x :: p, y :: a => x == y && above p a

/-- What each address holds: nothing, or a container's content. -/
abbrev Store := Address → Option (List Nat)

/-- A write reaches the container only where it stands. -/
def write (s : Store) (a : Address) (f : List Nat → List Nat) : Store :=
  fun b => if b = a then (s b).map f else s b

/-- A put makes the item's container, empty, where the container it goes in stands. -/
def put (s : Store) (a : Address) (x : Nat) : Store :=
  fun b => if b = a ++ [x] ∧ s b = none ∧ (s a).isSome then some [] else s b

/-- A drop frees the item's container and all below it. -/
def drop (s : Store) (p : Address) : Store := fun b => if above p b then none else s b

theorem above_refl (p : Address) : above p p = true := by
  induction p with
  | nil => rfl
  | cons x p ih => simp [above, ih]

theorem above_append (p q : Address) : above p (p ++ q) = true := by
  induction p with
  | nil => rfl
  | cons x p ih => simp [above, ih]

/-- **A drop frees every container under its item**, however deep. -/
theorem drop_frees (s : Store) (p q : Address) : drop s p (p ++ q) = none := by
  simp [drop, above_append]

/-- **And no other.** -/
theorem drop_keeps (s : Store) (p b : Address) (h : above p b = false) : drop s p b = s b := by
  simp [drop, h]

theorem absent (s : Store) (a : Address) (f : List Nat → List Nat) (h : s a = none) :
    write s a f = s := by
  funext b
  by_cases e : b = a
  · subst e; simp [write, h]
  · simp [write, e]

/-- A write folded after the drop of an item above it, or before it, leaves the same store. -/
theorem write_drop (s : Store) (p q : Address) (f : List Nat → List Nat) :
    drop (write s (p ++ q) f) p = write (drop s p) (p ++ q) f := by
  rw [absent _ _ _ (drop_frees s p q)]
  funext b
  by_cases h : above p b = true
  · simp [drop, h]
  · by_cases e : b = p ++ q
    · subst e; exact absurd (above_append p q) h
    · simp [drop, write, e]

theorem write_apart (s : Store) (a b : Address) (f : List Nat → List Nat) (h : b ≠ a) :
    write s a f b = s b := by simp [write, h]

/-- A pass run again frees nothing more. -/
theorem drop_twice (s : Store) (p : Address) : drop (drop s p) p = drop s p := by
  funext b
  by_cases h : above p b <;> simp [drop, h]

theorem above_trans {p q b : Address} (h : above p q = true) (k : above q b = true) :
    above p b = true := by
  induction p generalizing q b with
  | nil => rfl
  | cons x p ih =>
    cases q with
    | nil => simp [above] at h
    | cons y q =>
      cases b with
      | nil => simp [above] at k
      | cons z b =>
        simp only [above, Bool.and_eq_true, beq_iff_eq] at h k ⊢
        exact ⟨h.1.trans k.1, ih h.2 k.2⟩

/-- Dropping what stood under an item already dropped changes nothing, so a nested list cleared before
its item was dropped keeps its own document, whichever pass runs first. -/
theorem drop_under (s : Store) (p q : Address) : drop (drop s p) (p ++ q) = drop s p := by
  funext b
  by_cases h : above (p ++ q) b = true
  · simp [drop, h, above_trans (above_append p q) h]
  · simp [drop, h]

/-- What frees the containers at and under each of `items`. -/
def pass (s : Store) (items : List Address) : Store := items.foldl drop s

theorem pass_keeps (items : List Address) (s : Store) (b : Address)
    (h : items.any (above · b) = false) : pass s items b = s b := by
  induction items generalizing s with
  | nil => rfl
  | cons p items ih =>
    simp only [List.any_cons, Bool.or_eq_false_iff] at h
    simp only [pass, List.foldl_cons] at ih ⊢
    rw [ih _ h.2, drop_keeps s p b h.1]

theorem pass_none (items : List Address) (s : Store) (b : Address) (h : s b = none) :
    pass s items b = none := by
  induction items generalizing s with
  | nil => exact h
  | cons p items ih => exact ih _ (by simp [drop, h])

theorem pass_frees (items : List Address) (s : Store) (b : Address)
    (h : items.any (above · b) = true) : pass s items b = none := by
  induction items generalizing s with
  | nil => simp at h
  | cons p items ih =>
    simp only [List.any_cons, Bool.or_eq_true] at h
    rcases h with h | h
    · exact pass_none items _ b (by simp [drop, h])
    · exact ih _ h

/-! ## What is owed

A field's containers are kept under the generation of its state, the version its control names as
`seeded` (`docs/spec/fields/log.yaml`, Reseeded), ahead of their address. -/

/-- One drop's document: the generation it dropped in, the control's version at the drop, and the
items it took. It is written once, by the drop, and deleted once nothing it names is left. -/
structure Owed where
  gen : Nat
  version : Nat
  items : List Address
  deriving DecidableEq

structure Field where
  gen : Nat
  held : Nat → Store
  owed : List Owed

def Owed.names (d : Owed) (g : Nat) (b : Address) : Bool := d.gen == g && d.items.any (above · b)

def Field.owes (f : Field) (b : Address) : Bool := f.owed.any (·.names f.gen b)

/-- What a reader is answered: the state's own containers, and nothing under an owed item. -/
def Field.answer (f : Field) : Store := fun b => if f.owes b then none else f.held f.gen b

/-- Containers freed in one generation. -/
def free (held : Nat → Store) (g : Nat) (now : List Address) : Nat → Store :=
  fun h => if h = g then pass (held g) now else held h

/-- A drop owes its items and frees what its transaction has room for. -/
def Field.drops (f : Field) (version : Nat) (items now : List Address) : Field :=
  ⟨f.gen, free f.held f.gen now, ⟨f.gen, version, items⟩ :: f.owed⟩

/-- A re-seed lays the row's value in a generation of its own and owes the one it replaced whole:
every container stands under the root. -/
def Field.reseeds (f : Field) (version : Nat) (value : Store) : Field :=
  ⟨f.gen + 1, fun h => if h = f.gen + 1 then value else f.held h, ⟨f.gen, version, [[]]⟩ :: f.owed⟩

/-- A pass over one document frees some of what it names. -/
def Field.passes (f : Field) (d : Owed) (now : List Address) : Field :=
  ⟨f.gen, free f.held d.gen now, f.owed⟩

/-- A pass that finds nothing left deletes the document. -/
def Field.closes (f : Field) (d : Owed) : Field := ⟨f.gen, f.held, f.owed.filter (· ≠ d)⟩

/-- No document names a generation still to come. -/
def Field.Past (f : Field) : Prop := ∀ d ∈ f.owed, d.gen ≤ f.gen

theorem drops_past {f : Field} (h : f.Past) (v : Nat) (items now : List Address) :
    (f.drops v items now).Past := by
  intro d m
  rcases List.mem_cons.mp m with m | m
  · simp [m, Field.drops]
  · exact h d m

theorem reseeds_past {f : Field} (h : f.Past) (v : Nat) (value : Store) : (f.reseeds v value).Past := by
  intro d m
  rcases List.mem_cons.mp m with m | m
  · simp [m, Field.reseeds]
  · exact Nat.le_succ_of_le (h d m)

/-- **A re-seed answers its value whole**, whatever ids it puts again and whatever is still owed. -/
theorem reseed_whole {f : Field} (h : f.Past) (v : Nat) (value : Store) :
    (f.reseeds v value).answer = value := by
  have none_ : ∀ b, (f.reseeds v value).owes b = false := by
    intro b
    simp only [Field.owes, List.any_eq_false]
    intro d m
    have : d.gen ≤ f.gen := by
      rcases List.mem_cons.mp m with m | m
      · simp [m]
      · exact h d m
    have : d.gen ≠ f.gen + 1 := by omega
    simp [Owed.names, Field.reseeds, this]
  funext b
  show (if (f.reseeds v value).owes b then none else (f.reseeds v value).held (f.gen + 1) b) = value b
  rw [none_ b]
  simp [Field.reseeds]

/-- What a pass may free: containers its document names. -/
def Owed.Within (d : Owed) (now : List Address) : Prop := ∀ p ∈ now, d.items.any (above · p) = true

/-- **A pass is never seen**, whatever part of its document it freed, and frees no container that is
not owed: not one of an item put since, nor one of a later generation. -/
theorem pass_spares {f : Field} {d : Owed} {now : List Address} (m : d ∈ f.owed) (w : d.Within now)
    (b : Address) (h : f.owes b = false) : (f.passes d now).held f.gen b = f.held f.gen b := by
  by_cases g : f.gen = d.gen
  · have : now.any (above · b) = false := by
      rw [List.any_eq_false]
      intro p k a
      obtain ⟨q, i, u⟩ := List.any_eq_true.mp (w p k)
      have n : d.names f.gen b = true := by
        simp only [Owed.names, g, beq_self_eq_true, Bool.true_and, List.any_eq_true]
        exact ⟨q, i, above_trans u a⟩
      have := List.any_eq_false.mp h d m
      exact this n
    simp [Field.passes, free, g, pass_keeps _ _ _ this]
  · simp [Field.passes, free, g]

theorem pass_unseen {f : Field} {d : Owed} {now : List Address} (m : d ∈ f.owed) (w : d.Within now) :
    (f.passes d now).answer = f.answer := by
  funext b
  have same : (f.passes d now).owes b = f.owes b := rfl
  cases h : f.owes b with
  | true => simp [Field.answer, same, h]
  | false =>
    show (if (f.passes d now).owes b then none else (f.passes d now).held f.gen b) = _
    simp [Field.answer, same, h, pass_spares m w b h]

/-- **A document whose items hold nothing more goes unseen too.** -/
theorem close_unseen {f : Field} {d : Owed} (h : ∀ b, d.items.any (above · b) = true → f.held d.gen b = none) :
    (f.closes d).answer = f.answer := by
  funext b
  have split : f.owes b = true → (f.closes d).owes b = false → d.names f.gen b = true := by
    intro o c
    obtain ⟨e, m, n⟩ := List.any_eq_true.mp o
    by_cases k : e = d
    · exact k ▸ n
    · have := List.any_eq_false.mp c e (by simp [Field.closes, m, k])
      exact absurd n this
  have less : (f.closes d).owes b = true → f.owes b = true := by
    intro o
    obtain ⟨e, m, n⟩ := List.any_eq_true.mp o
    exact List.any_eq_true.mpr ⟨e, (List.mem_filter.mp m).1, n⟩
  show (if (f.closes d).owes b then none else f.held f.gen b) = _
  cases c : (f.closes d).owes b with
  | true => simp [Field.answer, less c]
  | false =>
    cases o : f.owes b with
    | false => simp [Field.answer, o]
    | true =>
      have n := split o c
      simp only [Owed.names, Bool.and_eq_true, beq_iff_eq] at n
      simp [Field.answer, o, ← n.1, h b n.2]

/-- A whole pass leaves nothing its document names. -/
theorem pass_empties (f : Field) (d : Owed) (b : Address) (h : d.items.any (above · b) = true) :
    (f.passes d d.items).held d.gen b = none := by
  simp [Field.passes, free, pass_frees _ _ _ h]

/-- **An item put after a drop is kept and answered**, whatever passes run: in one generation it has
an id no document names. -/
theorem put_between {f : Field} {d : Owed} {now : List Address} (m : d ∈ f.owed) (w : d.Within now)
    (a : Address) (x : Nat) (new : f.held f.gen (a ++ [x]) = some [])
    (apart : f.owes (a ++ [x]) = false) : (f.passes d now).answer (a ++ [x]) = some [] := by
  rw [pass_unseen m w]
  simp [Field.answer, apart, new]

/-- List 0 holds item 1, whose text says 7. -/
def one : Store := fun b => if b = [0] then some [] else if b = [0, 1] then some [7] else none

/-- **With one generation a re-seed loses the item it puts again**: item 1 was dropped and is owed,
then plain code writes the row's older value back and the put of item 1 meets its document. Before
anything was freed, the put finds the deleted text instead. -/
theorem one_generation_loses :
    (Field.mk 0 (fun _ => put (drop one [0, 1]) [0] 1) [⟨0, 1, [[0, 1]]⟩]).answer [0, 1] = none ∧
    put one [0] 1 [0, 1] = some [7] := by decide

/-- **Owed as a range of ids it is lost too**: items 1 and 9 are dropped, 5 is put, and the range from
1 to 9 spans it. -/
theorem range_loses : (fun x : Nat => 1 ≤ x ∧ x ≤ 9) 5 ∧ [[0, 1], [0, 9]].any (above · [0, 5]) = false := by
  decide

/-! ## A write beside what is owed

An owed container still stands until its pass, so a write is judged by the items above it, never by
whether its document exists. -/

def Field.writes (f : Field) (a : Address) (g : List Nat → List Nat) : Field :=
  if f.owes a then f else ⟨f.gen, fun h => if h = f.gen then write (f.held h) a g else f.held h, f.owed⟩

theorem owed_write {f : Field} {a : Address} (h : f.owes a = true) (g : List Nat → List Nat) :
    f.writes a g = f := by
  simp [Field.writes, h]

/-- No container a document names was written after its drop: what `since_answers` asks. -/
def Field.Quiet (f : Field) (version : Address → Nat) : Prop :=
  ∀ d ∈ f.owed, ∀ b, d.names f.gen b = true → version b ≤ d.version

theorem writes_quiet {f : Field} {version : Address → Nat} (q : f.Quiet version) (a : Address)
    (g : List Nat → List Nat) (now : Nat) (stands : f.owes a = false) :
    (f.writes a g).Quiet (fun b => if b = a then now else version b) := by
  intro d m b n
  simp only [Field.writes, stands, Bool.false_eq_true, ite_false] at m n
  by_cases k : b = a
  · subst k
    have : f.owes b = true := List.any_eq_true.mpr ⟨d, m, n⟩
    simp [stands] at this
  · simpa [k] using q d m b n

theorem drops_quiet {f : Field} {version : Address → Nat} (q : f.Quiet version) (v : Nat)
    (items now : List Address) (earlier : ∀ b, version b ≤ v) :
    (f.drops v items now).Quiet version := by
  intro d m b n
  rcases List.mem_cons.mp m with m | m
  · simpa [m] using earlier b
  · exact q d m b n

/-! ## What a follow reads

`version b` is the control's version at the last write of the container at `b`. -/

/-- A follow asked at `v` reads the containers written since and the documents of drops since. -/
def Field.since (f : Field) (version : Address → Nat) (v : Nat) : Store := fun b =>
  if version b ≤ v then none
  else if f.owed.any (fun d => decide (v < d.version) && d.names f.gen b) then none
  else f.held f.gen b

/-- **It needs no older document**: a dropped container takes no write after its drop. -/
theorem since_answers (f : Field) (version : Address → Nat) (v : Nat) (b : Address)
    (h : ∀ d ∈ f.owed, d.names f.gen b = true → version b ≤ d.version) (n : v < version b) :
    f.since version v b = f.answer b := by
  have : f.owed.any (fun d => decide (v < d.version) && d.names f.gen b) = f.owes b := by
    rw [Bool.eq_iff_iff]
    simp only [Field.owes, List.any_eq_true, Bool.and_eq_true, decide_eq_true_eq]
    constructor
    · exact fun ⟨d, m, _, k⟩ => ⟨d, m, k⟩
    · exact fun ⟨d, m, k⟩ => ⟨d, m, Nat.lt_of_lt_of_le n (h d m k), k⟩
  simp [Field.since, Field.answer, this, Nat.not_le.mpr n]

/-- Whether a pass over `d`, which frees containers last written at `freed` and may delete `d`, runs
again a follow asked at `v`. -/
def reruns (v : Nat) (d : Owed) (freed : List Nat) : Bool :=
  decide (v < d.version) || freed.any (v < ·)

/-- **A follow asked since the drop is run again by none of its passes**, the one that deletes the
document among them. -/
theorem since_quiet (v : Nat) (d : Owed) (freed : List Nat) (h : d.version ≤ v)
    (w : ∀ c ∈ freed, c ≤ d.version) : reruns v d freed = false := by
  have : freed.any (v < ·) = false := by
    rw [List.any_eq_false]
    intro c m
    have := w c m
    simp only [decide_eq_true_eq]; omega
  simp [reruns, this, Nat.not_lt.mpr h]

/-! ## A drop names many items -/

/-- An item's id: its author and the author's counter (`docs/spec/fields/ids.yaml`). -/
abbrev Id := Nat × Nat

/-- Consecutive counters of one author, `len` of them from `first`. -/
structure Run where
  author : Nat
  first : Nat
  len : Nat

def Run.covers (r : Run) (x : Id) : Prop := x.1 = r.author ∧ r.first ≤ x.2 ∧ x.2 < r.first + r.len

/-- The runs a drop of `l` spells: an id joins the run after it only where that run starts at the
author's next counter. -/
def runs : List Id → List Run
  | [] => []
  | x :: l =>
    match runs l with
    | [] => [⟨x.1, x.2, 1⟩]
    | r :: rs =>
      if r.author = x.1 ∧ r.first = x.2 + 1 then ⟨x.1, x.2, r.len + 1⟩ :: rs
      else ⟨x.1, x.2, 1⟩ :: r :: rs

/-- **The runs cover the ids they were made of and no other.** -/
theorem runs_exact (l : List Id) (y : Id) : (∃ r ∈ runs l, r.covers y) ↔ y ∈ l := by
  have one : ∀ x : Id, (Run.mk x.1 x.2 1).covers y ↔ y = x := by
    intro x
    simp only [Run.covers, Prod.ext_iff]
    omega
  induction l with
  | nil => simp [runs]
  | cons x l ih =>
    refine Iff.trans ?_ ((or_congr Iff.rfl ih).trans List.mem_cons.symm)
    simp only [runs]
    cases e : runs l with
    | nil => simp [one]
    | cons r rs =>
      by_cases j : r.author = x.1 ∧ r.first = x.2 + 1
      · have grown : (Run.mk x.1 x.2 (r.len + 1)).covers y ↔ y = x ∨ r.covers y := by
          simp only [Run.covers, Prod.ext_iff]
          omega
        simp [j, grown, or_assoc]
      · simp [j, one]

/-- **An item the writer never saw is in no run of his drop**, whoever put it and whenever. -/
theorem unseen_stays (seen : List Id) (y : Id) (h : y ∉ seen) : ¬∃ r ∈ runs seen, r.covers y :=
  mt (runs_exact seen y).mp h

/-- A list one author pasted is one run, however long, so clearing it is one command. -/
theorem clear_once (a n : Nat) (h : 0 < n) :
    ∀ k, runs ((List.range' k n).map (a, ·)) = [⟨a, k, n⟩] := by
  induction n with
  | zero => omega
  | succ n ih =>
    intro k
    cases n with
    | zero => simp [runs]
    | succ n =>
      rw [List.range'_succ, List.map_cons, runs, ih (by omega) (k + 1)]
      simp

/-- Items added one at a time never have consecutive counters, for a put mints its keys and its ids from
one counter: a clear of `n` of them is one command of `n` runs. -/
theorem runs_apart (l : List Id) (h : l.Pairwise fun x y => ¬(y.1 = x.1 ∧ y.2 = x.2 + 1)) :
    runs l = l.map fun x => ⟨x.1, x.2, 1⟩ := by
  induction l with
  | nil => rfl
  | cons x l ih =>
    rw [List.pairwise_cons] at h
    simp only [runs, ih h.2, List.map_cons]
    cases l with
    | nil => rfl
    | cons y l =>
      have := h.1 y (by simp)
      simp [this]

/-- **Re-keyed one id at a time, a drop still names those items and no other.** -/
theorem rekey_exact (l : List Id) (to : Id → Id) (y : Id) :
    (∃ r ∈ runs (l.map to), r.covers y) ↔ ∃ x ∈ l, to x = y := by
  rw [runs_exact, List.mem_map]

/-- **Re-keyed by its ends a run names an item its writer never saw**: items 1, 2 and 3 become 10, 20
and 12, and the run from 10 to 12 covers 11 and not 20. -/
theorem ends_lose : (Run.mk 3 10 3).covers (3, 11) ∧ ¬(Run.mk 3 10 3).covers (3, 20) := by
  simp [Run.covers]

/-- What a drop owes: the items of its runs that still stood. -/
def removed (stood : Id → Bool) (l : List Id) : List Id := l.filter stood

/-- **A second clear of the same items owes nothing.** -/
theorem cleared_twice (stood : Id → Bool) (l : List Id) :
    removed (fun x => stood x && !l.contains x) l = [] := by
  simp only [removed, List.filter_eq_nil_iff]
  intro x m
  simp [m]

/-- Writes on two containers commute, at any depths. -/
theorem write_write (s : Store) (a b : Address) (f g : List Nat → List Nat) (h : a ≠ b) :
    write (write s a f) b g = write (write s b g) a f := by
  funext c
  by_cases ha : c = a
  · subst ha; simp [write, h]
  · by_cases hb : c = b
    · subst hb; simp [write, ha]
    · simp [write, ha, hb]

/-- A put under an item that is gone places nothing, so a drop is never undone from below. -/
theorem put_gone (s : Store) (p q : Address) (x : Nat) :
    put (drop s p) (p ++ q) x = drop s p := by
  funext b
  simp [put, drop_frees]

/-! ## A tree's nodes -/

/-- A stored node: its parent, none for a root, and its content. -/
abbrev Node := Option Nat × Nat

abbrev Tree := Nat → Option Node

/-- `x` is stored and so is every node above it, up to a root. -/
inductive Stands (t : Tree) : Nat → Prop where
  | root : t x = some (none, c) → Stands t x
  | under : t x = some (some p, c) → Stands t p → Stands t x

/-- `x` is `d` or stands under it. -/
inductive Below (t : Tree) (d : Nat) : Nat → Prop where
  | here : Below t d d
  | under : t x = some (some p, c) → Below t d p → Below t d x

def set (t : Tree) (x : Nat) (n : Option Node) : Tree := fun y => if y = x then n else t y

/-- The parent a node is put or hung under stands, or there is none. -/
def Holds (t : Tree) : Option Nat → Prop
  | none => True
  | some p => Stands t p

inductive Op where
  | nest (x : Nat) (parent : Option Nat) (content : Nat)
  | hang (x : Nat) (parent : Option Nat)
  | edit (x : Nat) (content : Nat)
  | drop (x : Nat)

/-- The parent `x` is hung under is not under `x`. -/
def Open (t : Tree) (x : Nat) : Option Nat → Prop
  | none => True
  | some p => ¬Below t x p

open Classical in
/-- Every op but a drop: one rule in both folds. -/
noncomputable def other (t : Tree) : Op → Tree
  | .nest x p c => if t x = none ∧ Holds t p then set t x (some (p, c)) else t
  | .hang x p => match t x with
    | some (_, c) => if Stands t x ∧ Holds t p ∧ Open t x p then set t x (some (p, c)) else t
    | none => t
  | .edit x c => match t x with
    | some (p, _) => if Stands t x then set t x (some (p, c)) else t
    | none => t
  | .drop _ => t

open Classical in
/-- The dropped node alone leaves the store. -/
noncomputable def hides (t : Tree) : Op → Tree
  | .drop x => if Stands t x then set t x none else t
  | op => other t op

open Classical in
/-- The change: the nodes under it leave with it. -/
noncomputable def takes (t : Tree) : Op → Tree
  | .drop x => if Stands t x then fun y => if Below t x y then none else t y else t
  | op => other t op

open Classical in
/-- What a page shows: the nodes that stand. -/
noncomputable def shown (t : Tree) : Tree := fun x => if Stands t x then t x else none

/-- Every stored node stands. -/
def Whole (t : Tree) : Prop := ∀ x, t x ≠ none → Stands t x

theorem Stands.stored {t : Tree} (h : Stands t x) : t x ≠ none := by
  cases h with
  | root h => simp [h]
  | under h _ => simp [h]

theorem shown_whole {t : Tree} (h : Whole t) : shown t = t := by
  funext x
  by_cases s : Stands t x
  · simp [shown, s]
  · have : t x = none := Classical.byContradiction fun n => s (h x n)
    simp [shown, this]

/-- What stands is read off what is shown. -/
theorem stands_shown (t : Tree) (x : Nat) : Stands (shown t) x ↔ Stands t x := by
  constructor
  · intro h
    exact Classical.byContradiction fun n => h.stored (by simp [shown, n])
  · intro h
    induction h with
    | @root x c h => exact .root (c := c) (by simp [shown, Stands.root h, h])
    | @under x p c h s ih => exact .under (c := c) (by simp [shown, Stands.under h s, h]) ih

theorem shown_is_whole (t : Tree) : Whole (shown t) := by
  intro x h
  refine (stands_shown t x).mpr (Classical.byContradiction fun n => h ?_)
  simp [shown, n]

theorem stored_shown {t : Tree} (h : shown t x = some n) : t x = some n := by
  by_cases s : Stands t x <;> simp_all [shown]

theorem shown_of {t : Tree} (h : Stands t x) : shown t x = t x := by simp [shown, h]

theorem Stands.parent {t : Tree} (h : Stands t x) (e : t x = some (some p, c)) : Stands t p := by
  cases h with
  | root h => simp [h] at e
  | under h s => simp [h] at e; exact e.1 ▸ s

/-- What stands under `d` is read off what is shown too. -/
theorem below_shown {t : Tree} (h : Stands t x) : Below (shown t) d x ↔ Below t d x := by
  constructor
  · intro b
    clear h
    induction b with
    | here => exact .here
    | under e _ ih => exact .under (stored_shown e) ih
  · intro b
    induction b with
    | here => exact .here
    | under e _ ih => exact .under ((shown_of h).trans e) (ih (h.parent e))

/-- A node not under `x` stands whatever becomes of `x`. -/
theorem avoids {t : Tree} (n : Option Node) (h : Stands t y) (b : ¬Below t x y) :
    Stands (set t x n) y := by
  induction h with
  | @root y c e =>
    have : y ≠ x := fun k => b (k ▸ .here)
    exact .root (c := c) (by simp [set, this, e])
  | @under y p c e _ ih =>
    have : y ≠ x := fun k => b (k ▸ .here)
    exact .under (c := c) (by simp [set, this, e]) (ih fun k => b (.under e k))

theorem holds_shown (t : Tree) (p : Option Nat) : Holds (shown t) p ↔ Holds t p := by
  cases p with
  | none => exact Iff.rfl
  | some p => exact stands_shown t p

theorem seated {t : Tree} (h : Holds (set t x (some (p, c))) p) : Stands (set t x (some (p, c))) x := by
  cases p with
  | none => exact .root (c := c) (by simp [set])
  | some p => exact .under (c := c) (by simp [set]) h

theorem avoids_parent {t : Tree} (n : Option Node) {p : Option Nat} (h : Holds t p) (o : Open t x p) :
    Holds (set t x n) p := by
  cases p with
  | none => trivial
  | some p => exact avoids n h o

/-- A standing node hung under an open place leaves the same nodes standing. -/
theorem stands_set {t : Tree} (sx : Stands t x) (h : Holds t p) (o : Open t x p) :
    Stands (set t x (some (p, c))) y ↔ Stands t y := by
  have at_ := seated (avoids_parent (some (p, c)) h o)
  constructor
  · intro s
    induction s with
    | @root y d e =>
      by_cases k : y = x
      · exact k ▸ sx
      · exact .root (c := d) (by simpa [set, k] using e)
    | @under y q d e _ ih =>
      by_cases k : y = x
      · exact k ▸ sx
      · exact .under (c := d) (by simpa [set, k] using e) ih
  · intro s
    induction s with
    | @root y d e =>
      by_cases k : y = x
      · exact k ▸ at_
      · exact .root (c := d) (by simp [set, k, e])
    | @under y q d e _ ih =>
      by_cases k : y = x
      · exact k ▸ at_
      · exact .under (c := d) (by simp [set, k, e]) ih

theorem shown_set {t : Tree} (sx : Stands t x) (h : Holds t p) (o : Open t x p) :
    shown (set t x (some (p, c))) = set (shown t) x (some (p, c)) := by
  funext y
  by_cases k : y = x
  · subst k; simp [shown, stands_set sx h o, sx, set]
  · by_cases s : Stands t y <;> simp [shown, stands_set sx h o, s, set, k]

/-- No node stands under itself, so its own parent is open to it. -/
theorem open_own {t : Tree} (h : Stands t x) (e : t x = some (p, c)) : Open t x p := by
  suffices ∀ y, Stands t y → ∀ q d, t y = some (some q, d) → ¬Below t y q by
    cases p with
    | none => trivial
    | some p => exact this x h p c e
  intro y s
  induction s with
  | root e => intro q d k; simp [e] at k
  | @under y p c e s ih =>
    intro q d k b
    have : q = p := by simp [e] at k; exact k.1.symm
    subst this
    cases b with
    | here => exact ih _ _ e (.here)
    | @under _ r a f b =>
      refine ih r a f ?_
      clear ih s k h
      have : ∀ z, Below t y z → Below t q z := by
        intro z bz
        induction bz with
        | here => exact .under e .here
        | under g _ jh => exact .under g jh
      exact this r b

/-- A put's id is one already standing, whose put is no work, or one no stored node is or names. -/
def New (t : Tree) : Op → Prop
  | .nest x _ _ => Stands t x ∨ (t x = none ∧ ∀ y c, t y ≠ some (some x, c))
  | _ => True

theorem fresh_below {t : Tree} (n : ∀ y c, t y ≠ some (some x, c)) (b : Below t x y) : y = x := by
  induction b with
  | here => rfl
  | under e _ ih => exact absurd (ih ▸ e) (n _ _)

theorem shown_nest {t : Tree} (e : t x = none) (n : ∀ y c, t y ≠ some (some x, c)) (h : Holds t p) :
    shown (set t x (some (p, c))) = set (shown t) x (some (p, c)) := by
  have off : ∀ y, Stands t y → ¬Below t x y := fun y s b =>
    s.stored (fresh_below n b ▸ e)
  have o : Open t x p := by
    cases p with
    | none => trivial
    | some p => exact off p h
  have at_ := seated (avoids_parent (some (p, c)) h o)
  have iff : ∀ y, y ≠ x → (Stands (set t x (some (p, c))) y ↔ Stands t y) := by
    intro y k
    constructor
    · intro s
      induction s with
      | @root y d f => exact .root (c := d) (by simpa [set, k] using f)
      | @under y q d f _ ih =>
        have f : t y = some (some q, d) := by simpa [set, k] using f
        exact .under f (ih fun j => n y d (j ▸ f))
    · exact fun s => avoids _ s (off y s)
  funext y
  by_cases k : y = x
  · subst k; simp [shown, at_, set]
  · by_cases s : Stands t y <;> simp [shown, iff y k, s, set, k]

theorem stands_drop {t : Tree} : Stands (set t x none) y ↔ Stands t y ∧ ¬Below t x y := by
  constructor
  · intro s
    induction s with
    | @root y c e =>
      have k : y ≠ x := fun k => by simp [set, k] at e
      have e : t y = some (none, c) := by simpa [set, k] using e
      refine ⟨.root e, fun b => ?_⟩
      cases b with
      | here => exact k rfl
      | under f _ => simp [e] at f
    | @under y p c e _ ih =>
      have k : y ≠ x := fun k => by simp [set, k] at e
      have e : t y = some (some p, c) := by simpa [set, k] using e
      refine ⟨.under e ih.1, fun b => ?_⟩
      cases b with
      | here => exact k rfl
      | under f b => simp [e] at f; exact ih.2 (f.1 ▸ b)
  · exact fun ⟨s, b⟩ => avoids none s b

/-- One op shows the same field, whether a drop hides the nodes under its node or takes them. -/
theorem step_shows (t : Tree) (o : Op) (n : New t o) : shown (hides t o) = takes (shown t) o := by
  cases o with
  | nest x p c =>
    simp only [hides, takes, other, holds_shown]
    rcases n with s | ⟨e, n⟩
    · simp [s.stored, shown_of s]
    · have : shown t x = none := by simp [shown, e]
      by_cases h : Holds t p
      · simp [e, this, h, (holds_shown t p).mpr h, shown_nest e n h]
      · simp [h, mt (holds_shown t p).mp h]
  | hang x p =>
    simp only [hides, takes, other]
    by_cases s : Stands t x
    · rw [shown_of s]
      cases e : t x with
      | none => exact absurd e s.stored
      | some n =>
        obtain ⟨q, c⟩ := n
        have o : Holds t p → (Open (shown t) x p ↔ Open t x p) := by
          cases p with
          | none => exact fun _ => Iff.rfl
          | some p => exact fun h => not_congr (below_shown h)
        by_cases h : Holds t p
        · by_cases k : Open t x p
          · simp [stands_shown, holds_shown, s, h, o h, k, shown_set s h k]
          · simp [stands_shown, holds_shown, s, h, o h, k]
        · simp [holds_shown, h]
    · have : shown t x = none := by simp [shown, s]
      rw [this]
      cases t x <;> simp [s]
  | edit x c =>
    simp only [hides, takes, other]
    by_cases s : Stands t x
    · rw [shown_of s]
      cases e : t x with
      | none => exact absurd e s.stored
      | some n =>
        obtain ⟨q, d⟩ := n
        have h : Holds t q := by
          cases q with
          | none => trivial
          | some q => exact s.parent e
        simp [stands_shown, s, shown_set s h (open_own s e)]
    · have : shown t x = none := by simp [shown, s]
      rw [this]
      cases t x <;> simp [s]
  | drop x =>
    simp only [hides, takes]
    by_cases s : Stands t x
    · rw [ite_eq_left_of_eq_true _ _ (eq_true s), ite_eq_left_of_eq_true _ _ (eq_true ((stands_shown t x).mpr s))]
      funext y
      by_cases sy : Stands t y
      · by_cases b : Below t x y
        · simp [(below_shown sy).mpr b, shown, stands_drop, b]
        · have k : y ≠ x := fun k => b (k ▸ .here)
          simp [mt (below_shown sy).mp b, shown, stands_drop, sy, b, set, k]
      · simp [shown, stands_drop, sy]
    · simp [s, mt (stands_shown t x).mp s]

noncomputable def hidden (t : Tree) (l : List Op) : Tree := l.foldl hides t
noncomputable def taken (t : Tree) (l : List Op) : Tree := l.foldl takes t

/-- Every put of the history names a new id, or one standing. -/
def Fair (t : Tree) : List Op → Prop
  | [] => True
  | o :: l => New t o ∧ Fair (hides t o) l

/-- **Taking the nodes under a dropped one shows the same field**, after any history. -/
theorem taken_shows (l : List Op) (t : Tree) (f : Fair t l) :
    shown (hidden t l) = taken (shown t) l := by
  induction l generalizing t with
  | nil => rfl
  | cons o l ih =>
    simp only [hidden, taken, List.foldl_cons] at ih ⊢
    rw [ih _ f.2, step_shows t o f.1]

/-- **It stores nothing it does not show.** -/
theorem taken_whole (l : List Op) (t : Tree) (f : Fair t l) : Whole (taken (shown t) l) :=
  taken_shows l t f ▸ shown_is_whole _

/-- Node 1, a root, and node 2 under it. -/
def pair : Tree := fun x => if x = 1 then some (none, 0) else if x = 2 then some (some 1, 0) else none

/-- **What `hides` keeps**: node 1 dropped, node 2 stays stored and no page shows it. -/
theorem hides_keeps : hidden pair [.drop 1] 2 = some (some 1, 0) ∧
    shown (hidden pair [.drop 1]) 2 = none := by
  have one : Stands pair 1 := .root (c := 0) (by simp [pair])
  have b : Below pair 1 2 := .under (c := 0) (by simp [pair]) .here
  constructor
  · simp [hidden, hides, one, set, pair]
  · simp [hidden, hides, one, shown, stands_drop, b]

/-- **A put that names a dropped id again** brings node 2 back under `hides`, and not once it was
taken. -/
theorem reput_differs : shown (hidden pair [.drop 1, .nest 1 none 5]) 2 = some (some 1, 0) ∧
    taken pair [.drop 1, .nest 1 none 5] 2 = none := by
  have one : Stands pair 1 := .root (c := 0) (by simp [pair])
  have b : Below pair 1 2 := .under (c := 0) (by simp [pair]) .here
  constructor
  · have e : hidden pair [.drop 1, .nest 1 none 5] = set (set pair 1 none) 1 (some (none, 5)) := by
      simp [hidden, hides, other, one, set, Holds]
    have r : Stands (set (set pair 1 none) 1 (some (none, 5))) 1 := .root (c := 5) (by simp [set])
    have two : Stands (set (set pair 1 none) 1 (some (none, 5))) 2 :=
      .under (c := 0) (by simp [set, pair]) r
    rw [e, shown_of two]
    simp [set, pair]
  · have h : Below pair 1 1 := .here
    simp [taken, takes, other, one, b, h, Holds, set]

/-- **Nothing brings back a node a drop took but a put**: its entry left the index in the drop's own
fold, so a move or an edit of it is no work, whatever its containers still owe. -/
theorem taken_stays {t : Tree} (s : Stands t x) (b : Below t x y) (p : Option Nat) (c : Nat) :
    other (takes t (.drop x)) (.hang y p) = takes t (.drop x) ∧
    other (takes t (.drop x)) (.edit y c) = takes t (.drop x) := by
  have : takes t (.drop x) y = none := by simp [takes, s, b]
  simp [other, this]

/-! ## Taking a landing back

A device reads what its page showed before a landing by folding ops that undo it
(`docs/spec/fields/held.yaml`, Undone), and those put dropped ids again, where `Fair` is false. `t` is
the tree the landing replaced and `u` the one it left; both hold only nodes that stand. -/

open Classical in
/-- `x` put back where `t` holds it: again if the landing dropped it, else hung and written. -/
noncomputable def back (t u : Tree) (x : Nat) : Tree :=
  match t x with
  | none => u
  | some (p, c) =>
    if u x = none then other u (.nest x p c) else other (other u (.hang x p)) (.edit x c)

/-- Every node `l` names comes after its parent, once. -/
def Down (t : Tree) (done : List Nat) : List Nat → Prop
  | [] => True
  | x :: l => x ∉ done ∧ (∀ p c, t x = some (some p, c) → p ∈ done) ∧ Down t (x :: done) l

/-- `done` stands in `u` as `t` holds it, parents and all. -/
def Same (t u : Tree) (done : List Nat) : Prop :=
  ∀ x ∈ done, u x = t x ∧ Stands u x ∧ ∀ p c, t x = some (some p, c) → p ∈ done

theorem same_apart {t u : Tree} (s : Same t u done) (n : x ∉ done) (h : y ∈ done) : ¬Below u x y := by
  intro b
  induction b with
  | here => exact n h
  | @under y p c e _ ih =>
    have := s y h
    exact ih (this.2.2 p c (this.1 ▸ e))

theorem whole_none {u : Tree} (e : u x = none) (s : Stands u y) : ¬Below u x y := by
  intro b
  induction b with
  | here => exact s.stored e
  | under f _ ih => exact ih (s.parent f)

/-- One node put back leaves it, and those before it, as `t` holds them. -/
theorem back_step {t u : Tree} (w : Whole u) (s : Same t u done) (n : x ∉ done)
    (e : t x = some (p, c)) (above : ∀ q, p = some q → q ∈ done) :
    Whole (back t u x) ∧ Same t (back t u x) (x :: done) := by
  have hold : Holds u p := by
    cases p with
    | none => trivial
    | some q => exact (s q (above q rfl)).2.1
  have opened : Open u x p := by
    cases p with
    | none => trivial
    | some q => exact same_apart s n (above q rfl)
  have made : back t u x = set u x (some (p, c)) := by
    by_cases f : u x = none
    · simp [back, e, f, other, hold]
    · have sx := w x f
      obtain ⟨⟨q, d⟩, g⟩ := Option.ne_none_iff_exists'.mp f
      have hung : other u (.hang x p) = set u x (some (p, d)) := by
        simp [other, g, sx, hold, opened]
      have there : Stands (set u x (some (p, d))) x := (stands_set sx hold opened).mpr sx
      have twice : set (set u x (some (p, d))) x (some (p, c)) = set u x (some (p, c)) := by
        funext y; by_cases k : y = x <;> simp [set, k]
      have edited : other (set u x (some (p, d))) (.edit x c) = set u x (some (p, c)) := by
        have at_ : set u x (some (p, d)) x = some (p, d) := by simp [set]
        simp only [other, at_, there, ite_true, twice]
      simp only [back, e, f, ite_false, hung, edited]
  have here : Stands (set u x (some (p, c))) x := seated (avoids_parent _ hold opened)
  have keeps : ∀ y, y ≠ x → Stands u y → Stands (set u x (some (p, c))) y := by
    intro y k sy
    by_cases f : u x = none
    · exact avoids _ sy (whole_none f sy)
    · exact (stands_set (w x f) hold opened).mpr sy
  rw [made]
  constructor
  · intro y h
    by_cases k : y = x
    · exact k ▸ here
    · exact keeps y k (w y (by simpa [set, k] using h))
  · intro y h
    by_cases k : y = x
    · subst k
      refine ⟨by simp [set, e], here, fun q d f => ?_⟩
      have : p = some q := by simp [e] at f; exact f.1
      exact List.mem_cons_of_mem _ (above q this)
    · have m : y ∈ done := by simpa [k] using h
      obtain ⟨a, b, d⟩ := s y m
      exact ⟨by simpa [set, k] using a, keeps y k b, fun q f g => List.mem_cons_of_mem _ (d q f g)⟩

theorem back_all {t : Tree} (l : List Nat) (u : Tree) (done : List Nat) (w : Whole u)
    (s : Same t u done) (o : Down t done l) (h : ∀ x ∈ l, t x ≠ none) :
    Whole (l.foldl (back t) u) ∧ ∀ x, x ∈ done ∨ x ∈ l → l.foldl (back t) u x = t x := by
  induction l generalizing u done with
  | nil => exact ⟨w, fun x m => (s x (by simpa using m)).1⟩
  | cons x l ih =>
    obtain ⟨n, up, o⟩ := o
    obtain ⟨⟨p, c⟩, e⟩ := Option.ne_none_iff_exists'.mp (h x (by simp))
    have step := back_step w s n e (fun q k => up q c (k ▸ e))
    have := ih _ _ step.1 step.2 o (fun y m => h y (by simp [m]))
    refine ⟨this.1, fun y m => this.2 y ?_⟩
    simp only [List.mem_cons] at m ⊢
    rcases m with m | m | m <;> simp [m]

/-- A node of `t` is under none the landing added. -/
theorem added_apart {t v : Tree} (same : ∀ x, t x ≠ none → v x = t x) (n : t a = none)
    (s : Stands t x) : ¬Below v a x := by
  induction s with
  | @root x c e =>
    intro b
    cases b with
    | here => simp [n] at e
    | under f _ => rw [same x (by simp [e]), e] at f; simp at f
  | @under x p c e _ ih =>
    intro b
    cases b with
    | here => simp [n] at e
    | under f b =>
      rw [same x (by simp [e]), e] at f
      simp at f
      exact ih (f.1 ▸ b)

theorem takes_whole {v : Tree} (w : Whole v) : Whole (takes v (.drop a)) := by
  by_cases sa : Stands v a
  · have kept : ∀ y, Stands v y → ¬Below v a y → Stands (takes v (.drop a)) y := by
      intro y s
      induction s with
      | @root y c e => exact fun b => .root (c := c) (by simp [takes, sa, b, e])
      | @under y p c e _ ih =>
        exact fun b => .under (c := c) (by simp [takes, sa, b, e]) (ih fun k => b (.under e k))
    intro y h
    by_cases b : Below v a y
    · simp [takes, sa, b] at h
    · exact kept y (w y (by simpa [takes, sa, b] using h)) b
  · simpa [takes, sa] using w

/-- **Taken back, a landing leaves the tree it replaced**: every node of `t` put back or hung, each
after its parent, then every node the landing added dropped. -/
theorem back_restores {t u : Tree} (wt : Whole t) (wu : Whole u) (l added : List Nat)
    (o : Down t [] l) (all : ∀ x, x ∈ l ↔ t x ≠ none)
    (new : ∀ a ∈ added, t a = none)
    (rest : ∀ x, l.foldl (back t) u x ≠ none → t x = none → x ∈ added) :
    taken (l.foldl (back t) u) (added.map .drop) = t := by
  obtain ⟨w, s⟩ := back_all l u [] wu (fun _ h => absurd h (by simp)) o (fun x h => (all x).mp h)
  have same : ∀ x, t x ≠ none → l.foldl (back t) u x = t x := fun x h => s x (.inr ((all x).mpr h))
  revert rest w same
  generalize l.foldl (back t) u = v
  clear s
  intro rest w same
  induction added generalizing v with
  | nil =>
    funext x
    by_cases h : t x = none
    · have : v x = none := Classical.byContradiction fun k => absurd (rest x k h) (by simp)
      simp [taken, this, h]
    · exact same x h
  | cons a added ih =>
    have n := new a (by simp)
    refine ih (fun b m => new b (by simp [m])) (takes v (.drop a)) ?_ (takes_whole w) ?_
    · intro x h k
      by_cases sa : Stands v a
      · by_cases b : Below v a x
        · simp [takes, sa, b] at h
        · have m := rest x (by simpa [takes, sa, b] using h) k
          rcases List.mem_cons.mp m with m | m
          · exact absurd (m ▸ .here) b
          · exact m
      · have h : v x ≠ none := by simpa [takes, sa] using h
        rcases List.mem_cons.mp (rest x h k) with m | m
        · exact absurd (m ▸ w x h) sa
        · exact m
    · intro x h
      have := added_apart same n (wt x h)
      by_cases sa : Stands v a <;> simp [takes, sa, this, same x h]

/-- Each node's containers on a device, by node. -/
abbrev Inner := Nat → Option (List Nat)

/-- What a device keeps: the containers of the nodes that stand now, and of each node a landing it
still retains names. -/
noncomputable def parted (retained : List Tree) (now : Tree) (c : Inner) : Inner :=
  open Classical in fun x => if now x ≠ none ∨ ∃ t ∈ retained, t x ≠ none then c x else none

/-- **Every node a retained landing puts back still has its containers.** -/
theorem parted_keeps (retained : List Tree) (now : Tree) (c : Inner) {t : Tree} (m : t ∈ retained)
    (h : t x ≠ none) : parted retained now c x = c x := by
  simp only [parted]
  exact ite_eq_left_of_eq_true _ _ (eq_true (.inr ⟨t, m, h⟩))

/-- **And once no landing names it, a dropped node's are gone.** -/
theorem parted_frees (retained : List Tree) (now : Tree) (c : Inner) (h : now x = none)
    (n : ∀ t ∈ retained, t x = none) : parted retained now c x = none := by
  simp only [parted]
  refine ite_eq_right_of_eq_false _ _ (eq_false ?_)
  rintro (k | ⟨t, m, k⟩)
  · exact k h
  · exact k (n t m)

/-- What a landing left that put node 3, moved node 2 under it and dropped node 1. -/
def landed : Tree := fun x => if x = 3 then some (none, 0) else if x = 2 then some (some 3, 0) else none

/-- **Hung before their parents are put back, nodes are lost**: node 2's hang names node 1, which is
gone still, so it stays under node 3 and the drop of node 3 takes it. -/
theorem hangs_first_loses :
    taken landed [.hang 2 (some 1), .nest 1 none 0, .drop 3] 2 = none ∧ pair 2 ≠ none := by
  have gone : ¬Holds landed (some 1) := fun h => Stands.stored h (by simp [landed])
  have one : other landed (.hang 2 (some 1)) = landed := by simp [other, landed, gone]
  have two : other landed (.nest 1 none 0) = set landed 1 (some (none, 0)) := by
    simp [other, landed, Holds]
  have three : Stands (set landed 1 (some (none, 0))) 3 := .root (c := 0) (by simp [set, landed])
  have b : Below (set landed 1 (some (none, 0))) 3 2 := .under (c := 0) (by simp [set, landed]) .here
  refine ⟨?_, by simp [pair]⟩
  simp [taken, takes, one, two, three, b]

/-! ## A fold searches the tree it has made -/

/-- What a fold placed, over the row's value: a node, or none where it took one out. -/
abbrev Placed := Nat → Option (Option Node)

def place (o : Placed) (c : Nat × Option Node) : Placed := fun y => if y = c.1 then some c.2 else o y

/-- A node as the fold has it: what it placed, else what the value says. -/
def look (v : Tree) (o : Placed) : Tree := fun x => (o x).getD (v x)

theorem look_place (v : Tree) (o : Placed) (c : Nat × Option Node) :
    look v (place o c) = set (look v o) c.1 c.2 := by
  funext y
  by_cases h : y = c.1 <;> simp [look, place, set, h]

/-- **The overlay is the live tree after any run of changes.** -/
theorem look_fold (v : Tree) (l : List (Nat × Option Node)) (o : Placed) :
    look v (l.foldl place o) = l.foldl (fun t c => set t c.1 c.2) (look v o) := by
  induction l generalizing o with
  | nil => rfl
  | cons c l ih => simp only [List.foldl_cons, ih, look_place]

/-- So every stored node is one the value or the fold names, and the search has its candidates. -/
theorem look_stored {v : Tree} {o : Placed} (h : look v o x ≠ none) : v x ≠ none ∨ o x ≠ none := by
  cases e : o x with
  | none => exact .inl (by simpa [look, e] using h)
  | some n => exact .inr (by simp)

/-- **Joining the two takes a node that left**: 2 is hung out from under 1, and the value still says
it is under it. -/
theorem joined_takes : pair 2 = some (some 1, 0) ∧
    look pair (place (fun _ => none) (2, some (none, 0))) 2 = some (none, 0) := by decide

/-- A base tree: 3 stands under 1, and 2 is a root beside it. -/
def apart : Tree := fun x =>
  if x = 1 ∨ x = 2 then some (none, 0) else if x = 3 then some (some 1, 0) else none

/-- **The search reads the tree the fold starts from, and every change since.** A document with a
pending hang of 3 under 2 names 3 under 2 where the base does not, so a drop of 2 searched in it
takes 3 out of the base. Read the other way, the same two trees are a search that forgot the fold's
earlier record, which hung 3 under 2. -/
theorem stale_search :
    Below (set apart 3 (some (some 2, 0))) 2 3 ∧ ¬Below apart 2 3 := by
  refine ⟨.under (p := 2) (c := 0) (by simp [set]) .here, fun h => ?_⟩
  cases h with
  | under e b =>
    simp [apart] at e
    obtain ⟨rfl, _⟩ := e
    cases b with
    | under e _ => simp [apart] at e

/-! ## A row spans queries

A query answers the containers whose key falls in its range. -/

/-- **A range split in two holds every key once.** -/
theorem split_covers {lo mid hi key : Nat} (l : lo ≤ mid) (h : mid ≤ hi) :
    ((lo ≤ key ∧ key < mid) ∨ (mid ≤ key ∧ key < hi)) ↔ (lo ≤ key ∧ key < hi) := by
  omega

theorem split_apart {lo mid hi key : Nat} : ¬((lo ≤ key ∧ key < mid) ∧ (mid ≤ key ∧ key < hi)) := by
  omega

/-- The containers of a row, each by what it costs to read, cut into queries. -/
def parts (room : Nat) : List Nat → List (List Nat)
  | [] => []
  | cost :: rest =>
    match parts room rest with
    | part :: more =>
      if cost + part.sum ≤ room then (cost :: part) :: more else [cost] :: part :: more
    | [] => [[cost]]

theorem parts_whole (room : Nat) (l : List Nat) : (parts room l).flatten = l := by
  induction l with
  | nil => rfl
  | cons c l ih =>
    simp only [parts]
    split
    · next part more e =>
      rw [e] at ih
      split <;> simp_all
    · next e =>
      rw [e] at ih
      simp_all

/-- **Every query fits where every container does**, however many the row holds. -/
theorem parts_fit {room : Nat} (l : List Nat) (each : ∀ c ∈ l, c ≤ room) :
    ∀ part ∈ parts room l, part.sum ≤ room := by
  induction l with
  | nil => simp [parts]
  | cons c l ih =>
    have hc : c ≤ room := each c List.mem_cons_self
    have rest := ih fun x m => each x (List.mem_cons_of_mem _ m)
    simp only [parts]
    split
    · next part more e =>
      rw [e] at rest
      split
      · next fits =>
        intro p m
        rcases List.mem_cons.mp m with rfl | m
        · simpa using fits
        · exact rest p (List.mem_cons_of_mem _ m)
      · intro p m
        rcases List.mem_cons.mp m with rfl | m
        · simpa using hc
        · exact rest p m
    · intro p m
      simp only [List.mem_singleton] at m
      subst m
      simpa using hc

/-- **Two snapshots state what no version had**: one record wrote both containers, and a query
answered on each side of it holds one old and one new. -/
theorem torn :
    let before := (0, 0)
    let after := (1, 1)
    let paged := (before.1, after.2)
    paged ≠ before ∧ paged ≠ after := by decide

/-! ## A container is written when first edited -/

/-- The rows' rendered values, and the containers written so far. -/
structure Lazy (α β : Type) where
  value : Address → α
  held : Address → Option β

variable {α β : Type} (born : α → β) (render : β → α)

/-- A container unwritten is the first state of its own value. -/
def Lazy.read (s : Lazy α β) (a : Address) : β := (s.held a).getD (born (s.value a))

/-- A write lays its one container and renders it back into the row. -/
def Lazy.write (s : Lazy α β) (c : Address × (β → β)) : Lazy α β :=
  let after := c.2 (s.read born c.1)
  ⟨fun a => if a = c.1 then render after else s.value a,
   fun a => if a = c.1 then some after else s.held a⟩

theorem read_write (s : Lazy α β) (c : Address × (β → β)) :
    (s.write born render c).read born
      = fun a => if a = c.1 then c.2 (s.read born c.1) else s.read born a := by
  funext a
  by_cases h : a = c.1 <;> simp [Lazy.write, Lazy.read, h]

/-- **Laying on first write reads as laying every container at once**, after any writes. -/
theorem lazy_is_eager (value : Address → α) (l : List (Address × (β → β))) :
    (l.foldl (Lazy.write born render) ⟨value, fun _ => none⟩).read born
      = (l.foldl (Lazy.write born render) ⟨value, fun a => some (born (value a))⟩).read born := by
  have same : ∀ (l : List (Address × (β → β))) (s t : Lazy α β), s.read born = t.read born →
      (l.foldl (Lazy.write born render) s).read born
        = (l.foldl (Lazy.write born render) t).read born := by
    intro l
    induction l with
    | nil => exact fun _ _ h => h
    | cons c l ih =>
      intro s t h
      exact ih _ _ (by rw [read_write, read_write, h])
  exact same l _ _ (by funext a; simp [Lazy.read])

/-! ## Cost, in index ranges and documents -/

/-- A list of `items`, each holding one written text `depth` lists down. -/
structure Shape where
  items : Nat
  depth : Nat

/-- Today: the control, the item's chunk and its index, and every item's container. -/
def Shape.today (s : Shape) : Nat := 3 + s.items

/-- The change: the control, then an index and a container's head at each level, then the chunk. -/
def Shape.edit (s : Shape) : Nat := 2 + 2 * s.depth

/-- The control's bytes: 20 of router for every item today, none after. -/
def Shape.control (s : Shape) : Nat := 200 + 20 * s.items

def ranges : Nat := 4096

/-- **What an edit reads does not grow with the items.** -/
theorem edit_flat (n m d : Nat) : (Shape.mk n d).edit = (Shape.mk m d).edit := rfl

/-- At 1, 100 and 10,000 items; today's passes Convex's bound at 4,094. -/
theorem counted :
    [1, 100, 10000].map (fun n => (Shape.mk n 1).today) = [4, 103, 10003] ∧
    [1, 100, 10000].map (fun n => (Shape.mk n 1).edit) = [4, 4, 4] ∧
    [1, 100, 10000].map (fun n => (Shape.mk n 3).edit) = [8, 8, 8] ∧
    (Shape.mk 4093 1).today ≤ ranges ∧ ranges < (Shape.mk 4094 1).today := by decide

/-- A drop leaves `left` containers to free and each pass frees up to `room`. -/
def drain (room : Nat) : Nat → Nat → Nat
  | 0, left => left
  | n + 1, left => drain room n (left - room)

/-- **Every dropped container is freed**, in as many passes as its rooms take. -/
theorem drained (room : Nat) (h : 0 < room) (left : Nat) : drain room left left = 0 := by
  suffices ∀ n l, l ≤ n → drain room n l = 0 from this left left (Nat.le_refl _)
  intro n
  induction n with
  | zero => intro l h; simpa [drain] using h
  | succ n ih => intro l k; exact ih _ (by omega)

/-! ## Names a push's check reads -/

/-- An op of a record: the other writers its keys name, and whether it places a key. -/
structure Named where
  writers : Nat
  places : Bool

def everyName (ops : List Named) : Nat := (ops.map (·.writers)).sum
def placedName (ops : List Named) : Nat := ((ops.filter (·.places)).map (·.writers)).sum

/-- **A record that only deletes reads no name**, however many people wrote what it deletes. -/
theorem deletes_free (ops : List Named) (h : ∀ o ∈ ops, o.places = false) : placedName ops = 0 := by
  have : ops.filter (·.places) = [] := by
    rw [List.filter_eq_nil_iff]
    intro o k
    simp [h o k]
  simp [placedName, this]

/-- The text 5,000 people wrote, in 127 chunks, deleted whole: over the bound today. -/
theorem emptied : ranges < 127 + everyName [⟨4998, false⟩] ∧
    127 + placedName [⟨4998, false⟩] ≤ ranges := by decide

/-! ## A generation's constants -/

/-- The `_id`s a generation start assigns, container after container, from one counter. -/
def named (next : Nat) : List Nat → List (List Nat)
  | [] => []
  | size :: rest => List.range' next size :: named (next + size) rest

theorem named_all (next : Nat) (sizes : List Nat) :
    (named next sizes).flatten = List.range' next sizes.sum := by
  induction sizes generalizing next with
  | nil => rfl
  | cons size rest ih => simp [named, ih, List.range'_append_1]

/-- **No two items of a row share an `_id`**, whichever containers hold them. -/
theorem named_apart (next : Nat) (sizes : List Nat) : (named next sizes).flatten.Nodup := by
  rw [named_all]
  exact List.nodup_range'

/-- A counter per container gives two sibling lists' first items one `_id`. -/
theorem siblings_meet : ¬([1, 1].map List.range).flatten.Nodup := by decide

/-- The first candidate tie no standing writer holds. -/
def pick (taken candidates : List Nat) : Option Nat := candidates.find? (fun c => !taken.contains c)

/-- **A tie picked when a container is laid depends on when**: a writer joined between. -/
theorem two_ties : pick [] [1, 2] ≠ pick [1] [1, 2] := by decide

/-- What a generation's start records in its control. -/
structure Gen where
  writer : Nat
  tie : Nat
  floor : Nat
  top : Nat

/-- A container took incarnation `inc`, which the fold's control write records. -/
def Gen.use (g : Gen) (inc : Nat) : Gen := { g with top := max g.top (inc + 1) }

theorem used_below (g : Gen) (inc : Nat) : inc < (g.use inc).top := by
  simp [Gen.use]; omega

theorem below_stays (g : Gen) (inc other : Nat) (h : other < g.top) : other < (g.use inc).top := by
  simp [Gen.use]; omega

/-- The next generation starts at the last one's top. -/
def Gen.next (g : Gen) (writer tie laid : Nat) : Gen := ⟨writer, tie, g.top, g.top + laid⟩

/-- **A row naming an incarnation of a replaced generation is told apart.** -/
theorem stale_below (g : Gen) (writer tie laid inc : Nat) (used : inc < g.top) :
    inc < (g.next writer tie laid).floor := used

theorem floor_apart (g : Gen) (writer tie laid old new : Nat) (was : old < g.top)
    (is : (g.next writer tie laid).floor ≤ new) : old ≠ new := by
  simp [Gen.next] at is
  omega

/-- Each generation numbering from 1: a delete naming the old text's chunk finds the new one. -/
theorem restart_reuses : (1 : Nat) ∈ [1, 2] ∧ (1 : Nat) ∈ [1] := by decide

/-- **A container is the same first state whenever it is laid**: writes elsewhere leave its value
and leave it unwritten. -/
theorem unwritten_kept (s : Lazy α β) (l : List (Address × (β → β))) (a : Address)
    (other : ∀ c ∈ l, c.1 ≠ a) :
    (l.foldl (Lazy.write born render) s).value a = s.value a ∧
      (l.foldl (Lazy.write born render) s).held a = s.held a := by
  induction l generalizing s with
  | nil => exact ⟨rfl, rfl⟩
  | cons c l ih =>
    have here : a ≠ c.1 := fun e => other c List.mem_cons_self e.symm
    have rest := ih (s.write born render c) fun x m => other x (List.mem_cons_of_mem _ m)
    simpa [Lazy.write, here] using rest

end Embedded.Nested
