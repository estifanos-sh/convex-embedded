/-!
The two marks a query's answer carries of the rows its run read and did not return
(docs/spec/sync/pages.yaml, Unreturned) and what a device shows by them
(docs/spec/queries/watches.yaml, Unreturned, Landed).

A handler is a tree of reads: what each read handed it decides the next. The deployment runs it over
every row; the device runs it over the rows it holds, each row of the copy among them. `agrees`: where
the device shows its own run, that run is the copy, so no withheld row moves the answer unseen.
A `.unique()` that threw was handed several rows, as a scan is, so it sets the scan's mark: `caught`
is why. A row the device itself deleted is no missed one. `agrees` assumes
the device wrote nothing. `inserted` gives its own write under a `.unique()` by example only: the
general case rests on the gate row in `bench/core/src/scale/withheld.rs` (`doubled_by`), and on
Rebuilt for a range a run reads.
-/

namespace Embedded.Marked

structure Row where
  id : Nat
  key : Nat
  value : Nat
  deriving DecidableEq, Repr

inductive Found where
  | none
  | one (row : Row)
  | many
  deriving DecidableEq, Repr

inductive Run where
  | ret (rows : List Row) (value : Nat)
  | scan (key : Nat) (next : List Row → Run)
  | unique (key : Nat) (next : Found → Run)
  | get (id : Nat) (next : Option Row → Run)

def under (rows : List Row) (key : Nat) : List Row := rows.filter (·.key == key)

def found : List Row → Found
  | [] => .none
  | [row] => .one row
  | _ => .many

def named (rows : List Row) (id : Nat) : Option Row := rows.find? (·.id == id)

def answer (rows : List Row) : Run → List Row × Nat
  | .ret returned value => (returned, value)
  | .scan key next => answer rows (next (under rows key))
  | .unique key next => answer rows (next (found (under rows key)))
  | .get id next => answer rows (next (named rows id))

/-- The rows a run's scans handed it, those a `.unique()` threw over among them. -/
def scanned (rows : List Row) : Run → List Row
  | .ret _ _ => []
  | .scan key next => under rows key ++ scanned rows (next (under rows key))
  | .unique key next =>
      (if found (under rows key) = .many then under rows key else []) ++
        scanned rows (next (found (under rows key)))
  | .get id next => scanned rows (next (named rows id))

/-- The rows a run's `.unique()`s found, each the one row under its key. -/
def singled (rows : List Row) : Run → List Row
  | .ret _ _ => []
  | .scan key next => singled rows (next (under rows key))
  | .unique key next =>
      (if found (under rows key) = .many then [] else under rows key) ++
        singled rows (next (found (under rows key)))
  | .get id next => singled rows (next (named rows id))

/-- Whether a `.unique()` of a run found nothing, or one row not among those under its key in `base`,
the deployment's images of the rows the device holds: a row the device wrote there. -/
def unmatched (base rows : List Row) : Run → Bool
  | .ret _ _ => false
  | .scan key next => unmatched base rows (next (under rows key))
  | .unique key next =>
      (match found (under rows key) with
        | .none => true
        | .one row => !(under base key).any (·.id == row.id)
        | .many => false) ||
        unmatched base rows (next (found (under rows key)))
  | .get id next => unmatched base rows (next (named rows id))

/-- Whether a run named by id a row the store lacks. -/
def missed (rows : List Row) : Run → Bool
  | .ret _ _ => false
  | .scan key next => missed rows (next (under rows key))
  | .unique key next => missed rows (next (found (under rows key)))
  | .get id next => (named rows id).isNone || missed rows (next (named rows id))

/-- What the deployment sends: its answer and the two marks, nothing else of what the run read. -/
structure Wire where
  copy : List Row × Nat
  scan : Bool
  unique : Bool
  deriving DecidableEq, Repr

def withheld (returned handed : List Row) : Bool := handed.any (!returned.contains ·)

def sent (rows : List Row) (run : Run) : Wire where
  copy := answer rows run
  scan := withheld (answer rows run).1 (scanned rows run)
  unique := withheld (answer rows run).1 (singled rows run)

def hides (wire : Wire) (base held : List Row) (run : Run) : Bool :=
  wire.scan || (wire.unique && unmatched base held run) || missed held run

/-- What the device shows, of the wire and its own store alone. -/
def shown (wire : Wire) (base held : List Row) (run : Run) : List Row × Nat :=
  if hides wire base held run then wire.copy else answer held run

theorem returns {returned handed : List Row} (none : withheld returned handed = false) :
    ∀ row ∈ handed, row ∈ returned := by
  intro row at_
  simp only [withheld, List.any_eq_false] at none
  simpa using none row at_

theorem kept {rows : List Row} {holds : Row → Bool} {key : Nat}
    (all : ∀ row ∈ under rows key, holds row = true) :
    under (rows.filter holds) key = under rows key := by
  unfold under at *
  rw [List.filter_filter]
  apply List.filter_congr
  intro row at_
  cases keyed : row.key == key
  · simp
  · simp [all row (List.mem_filter.mpr ⟨at_, keyed⟩)]

theorem lone {rows : List Row} {holds : Row → Bool} {key : Nat}
    (single : found (under rows key) ≠ .many)
    (some_ : found (under (rows.filter holds) key) ≠ .none) :
    under (rows.filter holds) key = under rows key := by
  have less : (under (rows.filter holds) key).Sublist (under rows key) :=
    List.Sublist.filter _ List.filter_sublist
  match whole : under rows key, part : under (rows.filter holds) key with
  | [], _ => rw [whole, part] at less; exact List.sublist_nil.mp less
  | [_], [] => rw [part] at some_; exact absurd rfl some_
  | [_], _ :: _ =>
      rw [whole, part] at less
      exact less.eq_of_length_le (by simp)
  | _ :: _ :: _, _ => rw [whole] at single; exact absurd rfl single

theorem same_named {rows : List Row} {holds : Row → Bool} {id : Nat}
    (distinct : rows.Pairwise (·.id ≠ ·.id))
    (has : (named (rows.filter holds) id).isNone = false) :
    named (rows.filter holds) id = named rows id := by
  induction rows with
  | nil => rfl
  | cons row rest ih =>
      have ⟨apart, distinct⟩ := List.pairwise_cons.mp distinct
      unfold named at *
      cases held : holds row <;> cases at_ : row.id == id
      · simp only [List.filter_cons, held, List.find?_cons, at_] at has ⊢
        exact ih distinct has
      · exfalso
        simp only [List.filter_cons, held] at has
        cases got : (rest.filter holds).find? (·.id == id) with
        | none => simp [got] at has
        | some other =>
            have inside := (List.mem_filter.mp (List.mem_of_find?_eq_some got)).1
            have equal := List.find?_some got
            exact apart other inside (by simp_all)
      · simp only [List.filter_cons, held, ite_true, List.find?_cons, at_] at has ⊢
        exact ih distinct has
      · simp [held, at_]

theorem follows (rows : List Row) (holds : Row → Bool) (distinct : rows.Pairwise (·.id ≠ ·.id)) :
    ∀ run : Run,
      (∀ row ∈ scanned rows run, holds row = true) →
      ((∀ row ∈ singled rows run, holds row = true) ∨
        unmatched (rows.filter holds) (rows.filter holds) run = false) →
      missed (rows.filter holds) run = false →
      answer (rows.filter holds) run = answer rows run := by
  intro run
  induction run with
  | ret => intros; rfl
  | scan key next ih =>
      intro scans singles misses
      simp only [scanned, List.mem_append] at scans
      have same := kept (fun row at_ => scans row (.inl at_))
      simp only [singled, unmatched, missed, answer, same] at *
      exact ih _ (fun row at_ => scans row (.inr at_)) singles misses
  | unique key next ih =>
      intro scans singles misses
      simp only [scanned, singled, List.mem_append] at scans singles
      have same : under (rows.filter holds) key = under rows key := by
        by_cases many : found (under rows key) = .many
        · exact kept (fun row at_ => scans row (.inl (by simpa [many] using at_)))
        · rcases singles with all | matched
          · exact kept (fun row at_ => all row (.inl (by simpa [many] using at_)))
          · simp only [unmatched, Bool.or_eq_false_iff] at matched
            exact lone many (fun none => by simp [none] at matched)
      simp only [unmatched, missed, answer, same] at *
      refine ih _ (fun row at_ => scans row (.inr at_)) ?_ misses
      rcases singles with all | matched
      · exact .inl (fun row at_ => all row (.inr at_))
      · simp only [Bool.or_eq_false_iff] at matched
        exact .inr matched.2
  | get id next ih =>
      intro scans singles misses
      simp only [missed, Bool.or_eq_false_iff] at misses
      have same := same_named distinct misses.1
      simp only [scanned, singled, unmatched, answer, same] at *
      exact ih _ scans singles misses.2

/-- A device that holds what the copy returns, and wrote nothing, shows the copy, whatever else it
holds. -/
theorem agrees (rows : List Row) (holds : Row → Bool) (run : Run)
    (distinct : rows.Pairwise (·.id ≠ ·.id))
    (copied : ∀ row ∈ (answer rows run).1, holds row = true) :
    shown (sent rows run) (rows.filter holds) (rows.filter holds) run = answer rows run := by
  unfold shown
  split
  · rfl
  · rename_i open_
    simp only [hides, sent, Bool.or_eq_true, Bool.and_eq_true, not_or, not_and,
      Bool.not_eq_true] at open_
    obtain ⟨⟨scans, singles⟩, misses⟩ := open_
    refine follows rows holds distinct run
      (fun row at_ => copied row (returns scans row at_)) ?_ misses
    cases mark : withheld (answer rows run).1 (singled rows run)
    · exact .inl (fun row at_ => copied row (returns mark row at_))
    · exact .inr (singles mark)

/-- While the scan mark stands, no write of the device's own moves what it shows. -/
theorem stays (wire : Wire) (base held : List Row) (run : Run) (scan : wire.scan = true) :
    shown wire base held run = wire.copy := by
  simp [shown, hides, scan]

/-! The cases. -/

def a : Row := ⟨1, 10, 20⟩
def b : Row := ⟨2, 10, 21⟩
def c : Row := ⟨3, 20, 0⟩

/-- A first row under the key a user names, both withheld and the answer constant. -/
def chained : Run := .unique 10 fun
  | .one user => .scan user.value fun _ => .ret [] 0
  | _ => .ret [] 0

/-- Two bits, and one answer: no user, a user naming nothing, and one naming a row. -/
theorem two_bits :
    sent [] chained = ⟨([], 0), false, false⟩ ∧
    sent [a] chained = ⟨([], 0), false, true⟩ ∧
    sent [a, c] chained = ⟨([], 0), true, true⟩ := by decide

/-- One where a `.unique()` found a row, and zero where it found none or threw. -/
def exists_ : Run := .unique 10 fun
  | .one _ => .ret [] 1
  | _ => .ret [] 0

/-- A device holding one of the rows the deployment threw over shows the deployment's answer. Were the
throw marked as a `.unique()` that found a row is, it would show its own run's, another. -/
theorem caught :
    sent [a, b] exists_ = ⟨([], 0), true, false⟩ ∧
    shown (sent [a, b] exists_) [a] [a] exists_ = ([], 0) ∧
    shown ⟨([], 0), false, true⟩ [a] [a] exists_ = ([], 1) := by decide

/-- The value of the one row under a key. -/
def valued : Run := .unique 10 fun
  | .one row => .ret [] row.value
  | _ => .ret [] 0

/-- A device lacking the deployment's row that wrote its own under the key keeps the deployment's
answer, and one that holds the row and rewrote it shows its write. -/
theorem inserted :
    shown (sent [a] valued) [] [b] valued = ([], 20) ∧
    shown (sent [a] valued) [a] [{ a with value := 30 }] valued = ([], 30) := by decide

/-! A row's revisions (docs/spec/mutations/revisions.yaml, Replicas) are rows under one key. A
device holds those its pages return and those it alone keeps, `own`, which the deployment lacks. -/

/-- A list that returns every revision it is handed. -/
def list (key : Nat) : Run := .scan key fun handed => .ret handed 0

/-- A device that holds the revisions a list returns shows every one of the deployment's and every
one of its own. -/
theorem listed (rows own : List Row) (holds : Row → Bool) (key : Nat)
    (all : ∀ row ∈ under rows key, holds row = true) :
    shown (sent rows (list key)) (rows.filter holds) (rows.filter holds ++ own) (list key) =
      (under rows key ++ under own key, 0) := by
  have open_ : hides (sent rows (list key)) (rows.filter holds) (rows.filter holds ++ own)
      (list key) = false := by
    simp [hides, sent, list, withheld, answer, scanned, singled, unmatched, missed]
  have both : under (rows.filter holds ++ own) key = under rows key ++ under own key := by
    have same := kept all
    simp only [under] at same ⊢
    rw [List.filter_append, same]
  unfold shown
  rw [open_]
  simp [list, answer, both]

/-- The deployment's saved revision and a refused one the device keeps. -/
def saved : Row := ⟨1, 10, 1⟩
def refused : Row := ⟨2, 10, 2⟩

/-- A page that hands the device no revision and sets no mark drops the deployment's; one that only
marks the list drops the device's own. A page that hands the revision over shows both. -/
theorem unsent :
    shown (sent [saved] (list 10)) [] [refused] (list 10) = ([refused], 0) ∧
    shown ⟨([saved], 0), true, false⟩ [] [refused] (list 10) = ([saved], 0) ∧
    shown (sent [saved] (list 10)) [saved] [saved, refused] (list 10) =
      ([saved, refused], 0) := by decide

/-- A read of one revision that the answer does not return whole marks as a `.unique()` that found a
row does; unmarked, a device lacking it answers that there is none. -/
theorem fetched :
    sent [saved] exists_ = ⟨([], 1), false, true⟩ ∧
    shown (sent [saved] exists_) [] [] exists_ = ([], 1) ∧
    shown ⟨([], 1), false, false⟩ [] [] exists_ = ([], 0) := by decide

/-! Which revisions are the device's own (docs/spec/mutations/revisions.yaml, Own). Its store
writes `replaced` revisions, and so does the deployment (Displaced), so the origin names no writer;
a savepoint its store writes, the deployment takes. A device keeps what is its own (Kept) and what a
page returns. A marked answer shows the copy (`stays`), which lacks its own refusals (Listed). -/

inductive Origin where
  | rejected
  | replaced
  | unseen
  | savepoint
  | displaced
  | delete
  deriving DecidableEq, Repr

structure Revision where
  row : Row
  origin : Origin
  /-- Its device's store wrote it. -/
  wrote : Bool
  deriving DecidableEq, Repr

/-- The origins the deployment never takes from a device. -/
def byName (revision : Revision) : Bool :=
  revision.origin == .rejected || revision.origin == .replaced || revision.origin == .unseen

/-- A device's own: what its store wrote and the deployment never takes. -/
def mine (revision : Revision) : Bool := revision.wrote && byName revision

/-- What the device holds once its pages return `listed`: those, and its own. -/
def stored (own : Revision → Bool) (store : List Revision) (listed : List Row) : List Revision :=
  store.filter fun revision => own revision || listed.contains revision.row

/-- A device's own revision stays, whatever a page lists, and every other it holds is one a page
lists. -/
theorem owned (store : List Revision) (listed : List Row) :
    (∀ revision ∈ store, mine revision = true → revision ∈ stored mine store listed) ∧
    (∀ revision ∈ stored mine store listed, mine revision = false → revision.row ∈ listed) := by
  constructor
  · intro revision at_ own
    exact List.mem_filter.mpr ⟨at_, by simp [own]⟩
  · intro revision at_ other
    simpa [other] using (List.mem_filter.mp at_).2

/-- A device that holds none of its own shows the deployment's list once its page answers, and
nothing the deployment dropped. -/
theorem followed (rows : List Row) (store : List Revision) (key : Nat)
    (none : ∀ revision ∈ store, mine revision = false) :
    ∀ revision ∈ stored mine store (under rows key), revision.row ∈ under rows key :=
  fun revision at_ => (owned store _).2 revision at_ (none revision (List.mem_filter.mp at_).1)

/-- Once the deployment drops them: owned by name, a `replaced` revision a page brought stays; owned
by writer, a savepoint the device wrote stays. A device's own leaves neither, and keeps the
`replaced` one its store wrote. -/
theorem counted :
    stored byName [⟨saved, .replaced, false⟩] [] = [⟨saved, .replaced, false⟩] ∧
    stored (·.wrote) [⟨saved, .savepoint, true⟩] [] = [⟨saved, .savepoint, true⟩] ∧
    stored mine [⟨saved, .replaced, false⟩, ⟨saved, .savepoint, true⟩] [] = [] ∧
    stored mine [⟨saved, .replaced, true⟩] [] = [⟨saved, .replaced, true⟩] := by decide

/-! What a run leaves its watch, and when a client's turn is released
(docs/spec/queries/watches.yaml, Landed). -/

inductive Ran where
  | answered
  | kept
  | waits
  deriving DecidableEq, Repr

/-- A run whose copy is `hidden` from its own run, over a write of the device's `own`, whose watch
`stands` on an answer; `moved` is a deployment's transition not yet whole. -/
def ran (hidden own stands moved : Bool) : Ran :=
  if !hidden then .answered
  else if own && stands then .kept
  else if own || moved then .waits
  else .answered

def released (turn : List Ran) : Bool := !turn.contains .waits

/-- A turn of the device's own write over watches that have answered is released whatever the marks
of each, so a watch that keeps its answer holds back no other and no settlement. -/
theorem releases (watches : List (Bool × Bool)) :
    released (watches.map fun (hidden, moved) => ran hidden true true moved) = true := by
  simp only [released, Bool.not_eq_true', List.contains_eq_any_beq, List.any_eq_false,
    List.mem_map]
  rintro _ ⟨⟨hidden, moved⟩, _, rfl⟩
  cases hidden <;> cases moved <;> decide

/-- A deployment's transition no write of the device's touches still waits to land whole. -/
theorem whole : released [ran false false true true, ran true false true true] = false := by decide

end Embedded.Marked
