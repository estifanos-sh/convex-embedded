/-!
# What a record is known by when it is sent again

The model of `docs/spec/mutations/admission.yaml, Claim`. A device sends a record, its answer is
lost, and it sends the record again. The deployment answers the second send from the first's
receipt where both carry one claim. Between the two sends any device may insert a row the record
names, a plain write may replace a row whole, the sender may learn a row's hosted id, which it then
spells in the row's place (`docs/spec/storage/ids.md, Bound`), and the sender's store may lower the
record's frontier, another writer's row it stood on having left the fold (`docs/spec/fields/log.yaml,
Lowered`; `fields_lowered`, `crates/storage/src/store/fields/placed.rs`, asks of no record whether
it was sent).

Four claims:

- `hosted`, the rule before: each minted id as the row's hosted id once its insert filed one. An
  insert between the sends changes it (`hosted_loses`).
- `lineage`: each hosted id as the lineage its row carries. A plain replace drops the lineage, and a
  device that learned the hosted id then sends a name nothing maps back (`lineage_loses`). It looks
  one row up for each hosted id the record names (`lineage_cost`).
- `print`: the fingerprint the record carries, its store's hash of the record as the store holds it,
  whole but for its images and its runtime's place, neither an input of its run
  (`docs/spec/sync/push.yaml, Queued`). It stands every event but a lowering (`print_steady`), which
  rewrites what it hashes (`print_loses`).
- `seed`: the record's mutation id, 16 bytes drawn as the record is minted and never again, sent
  whole as `s` and compared whole. It is not the 32-bit seed its run's random numbers start from
  (`seed_of`), which two records share by chance. No event moves it (`seed_steady`), it looks
  nothing up, and the second send gets the first's outcome whatever happened between
  (`seed_answers`). Another record at the counter, a restored copy's, drew another and is answered
  `taken` (`seed_tells_apart`).

That two records draw two ids is assumed here, not proved. The core draws them from entropy its host
hands it at each open and its store never holds (`docs/spec/sync/keys.yaml, Entropy`), so a copy of
a store does not repeat its original's draws. Two records of one id are one call
(`docs/spec/storage/outbox.md, Twice`): the second is answered the first's outcome.

A claim is the sender's word, and the deployment does not check the arguments sent beside it. That is
safe because a filed counter runs nothing whatever its send carries (`lied_writes_nothing`): a false
claim reads the receipt its own writer filed, and what a resend may still append, the roots of rows
the receipt inserted, is decided from that receipt and the committed rows, never from the arguments
(`docs/spec/sync/keys.yaml, Borne`).
-/

namespace Embedded.Claimed

/-- A row's id as a send spells it. -/
inductive Name where
  | minted (row : Nat)
  | hosted (row : Nat)
deriving DecidableEq, Repr

/-- A row at the deployment. -/
inductive Held where
  | absent
  | lineaged
  /-- A plain write replaced it whole, its lineage with it. -/
  | dropped
deriving DecidableEq, Repr

/-- A record as it was minted: the rows its arguments name, by lineage, all else of it, and the seed
drawn for it. -/
structure Record where
  rows : List Nat
  rest : Nat
  seed : Nat
deriving DecidableEq, Repr

/-- A send: the arguments as bound, and the print the record carries. -/
structure Sent where
  args : List Name
  rest : Nat
  print : Record × Nat
  seed : Nat
deriving DecidableEq, Repr

structure World where
  row : Nat → Held
  /-- The rows whose hosted id the sender has learned. -/
  known : Nat → Bool
  /-- The frontier the sender's store holds the record on. -/
  frontier : Nat

inductive Event where
  | insert (row : Nat)
  | replace (row : Nat)
  | learn (row : Nat)
  | lower (to : Nat)
deriving DecidableEq, Repr

def put (f : Nat → α) (r : Nat) (x : α) : Nat → α := fun q => if q = r then x else f q

def World.step (w : World) : Event → World
  | .insert r => if w.row r = .absent then { w with row := put w.row r .lineaged } else w
  | .replace r => if w.row r = .absent then w else { w with row := put w.row r .dropped }
  | .learn r => if w.row r = .absent then w else { w with known := put w.known r true }
  | .lower to => { w with frontier := to }

def World.run (w : World) (events : List Event) : World := events.foldl World.step w

def World.bind (w : World) (r : Nat) : Name := if w.known r then .hosted r else .minted r

/-- The record as its device sends it now. A hash is its input: two prints agree where the records
do. -/
def World.send (w : World) (r : Record) : Sent := ⟨r.rows.map w.bind, r.rest, (r, w.frontier), r.seed⟩

inductive Rule where
  | hosted
  | lineage
  | print
  | seed
deriving DecidableEq, Repr

/-- The mint of a row is filed at its insert and outlives every write of the row. -/
def World.asHosted (w : World) : Name → Name
  | .minted r => if w.row r = .absent then .minted r else .hosted r
  | .hosted r => .hosted r

def World.asLineage (w : World) : Name → Name
  | .minted r => .minted r
  | .hosted r => if w.row r = .lineaged then .minted r else .hosted r

inductive Claim where
  | spelled (args : List Name) (rest : Nat)
  | printed (print : Record × Nat)
  | seeded (seed : Nat)
deriving DecidableEq, Repr

def World.claim (w : World) (s : Sent) : Rule → Claim
  | .hosted => .spelled (s.args.map w.asHosted) s.rest
  | .lineage => .spelled (s.args.map w.asLineage) s.rest
  | .print => .printed s.print
  | .seed => .seeded s.seed

/-- The rows a claim looks up. -/
def cost (s : Sent) : Rule → Nat
  | .hosted => (s.args.filter fun | .minted _ => true | .hosted _ => false).length
  | .lineage => (s.args.filter fun | .minted _ => false | .hosted _ => true).length
  | .print | .seed => 0

/-- A second send of the record `r` meets the claim of its first, whatever happened between. -/
def Meets (rule : Rule) (w : World) (r : Record) (events : List Event) : Prop :=
  (w.run events).claim ((w.run events).send r) rule = w.claim (w.send r) rule

def start : World := ⟨fun _ => .absent, fun _ => false, 0⟩

theorem hosted_loses : ¬ Meets .hosted start ⟨[0], 0, 0⟩ [.insert 0] := by
  unfold Meets; decide

theorem lineage_loses : ¬ Meets .lineage start ⟨[0], 0, 0⟩ [.insert 0, .learn 0, .replace 0] := by
  unfold Meets; decide

/-- The learned id of a row still carrying its lineage reads back as its lineage. -/
theorem lineage_reads (w : World) (r : Nat) (h : w.known r = true → w.row r = .lineaged) :
    w.asLineage (w.bind r) = .minted r := by
  unfold World.bind
  cases k : w.known r with
  | false => simp [World.asLineage]
  | true => simp [World.asLineage, h k]

theorem lineage_steady (w : World) (r : Record) (events : List Event)
    (before : ∀ q ∈ r.rows, w.known q = true → w.row q = .lineaged)
    (after : ∀ q ∈ r.rows, (w.run events).known q = true → (w.run events).row q = .lineaged) :
    Meets .lineage w r events := by
  simp only [Meets, World.claim, World.send, List.map_map, Claim.spelled.injEq, and_true]
  apply List.map_congr_left
  intro q m
  simp only [Function.comp_apply]
  rw [lineage_reads _ _ (after q m), lineage_reads _ _ (before q m)]

theorem print_loses : ¬ Meets .print start ⟨[0], 0, 0⟩ [.lower 1] := by
  unfold Meets; decide

theorem kept_frontier (events : List Event) (none : ∀ to, .lower to ∉ events) (w : World) :
    (w.run events).frontier = w.frontier := by
  induction events generalizing w with
  | nil => rfl
  | cons e es ih =>
    have hs : (w.step e).frontier = w.frontier := by
      cases e with
      | lower to => exact absurd List.mem_cons_self (none to)
      | _ => simp only [World.step]; split <;> rfl
    exact (ih (fun to m => none to (List.mem_cons_of_mem _ m)) _).trans hs

theorem print_steady (w : World) (r : Record) (events : List Event)
    (none : ∀ to, .lower to ∉ events) : Meets .print w r events := by
  simp [Meets, World.claim, World.send, kept_frontier events none w]

theorem seed_steady (w : World) (r : Record) (events : List Event) : Meets .seed w r events := rfl

theorem print_cost (s : Sent) : cost s .print = 0 := rfl

theorem lineage_cost (w : World) (r : Record) (h : ∀ q ∈ r.rows, w.known q = true) :
    cost (w.send r) .lineage = r.rows.length := by
  show ((r.rows.map w.bind).filter _).length = _
  rw [List.filter_eq_self.mpr, List.length_map]
  intro n m
  obtain ⟨q, hq, rfl⟩ := List.mem_map.mp m
  simp [World.bind, h q hq]

/-! ## A send at a filed counter -/

structure Receipt where
  claim : Claim
  outcome : Nat

inductive Answer where
  | ran
  | receipted (outcome : Nat)
  /-- Another record holds the counter. -/
  | other
deriving DecidableEq, Repr

/-- `docs/spec/mutations/admission.yaml, Resend`: a counter of one writer. -/
def answer (filed : Option Receipt) (claim : Claim) : Answer :=
  match filed with
  | none => .ran
  | some receipt => if receipt.claim = claim then .receipted receipt.outcome else .other

theorem lied_writes_nothing (receipt : Receipt) (claim : Claim) :
    answer (some receipt) claim ≠ .ran := by
  simp only [answer]; split <;> simp

theorem seed_answers (w : World) (r : Record) (events : List Event) (outcome : Nat) :
    answer (some ⟨w.claim (w.send r) .seed, outcome⟩)
      ((w.run events).claim ((w.run events).send r) .seed) = .receipted outcome := by
  simp [answer, World.claim, World.send]

theorem seed_tells_apart (v w : World) (a b : Record) (outcome : Nat) (h : a.seed ≠ b.seed) :
    answer (some ⟨v.claim (v.send a) .seed, outcome⟩) (w.claim (w.send b) .seed) = .other := by
  simp [answer, World.claim, World.send, h]

end Embedded.Claimed
