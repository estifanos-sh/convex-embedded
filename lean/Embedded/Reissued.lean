/-!
# A birth's capability, handed again from its receipt

The model of the capabilities an answer read back from a receipt hands (fields/feeds.yaml, Reasked,
Birth; mutations/admission.yaml, Resend). A push answer hands the capability of each collaborative
field of each row its record inserted: the deployment's seal of the caller, the field, a bound
`upTo` and the digest of the value the row stores of the field (fields/disclosure.yaml,
Capability). A follow under it answers the field only where the row still stores that value and
no fold wrote the field's entry past the bound, and `renew`, carrying nothing, otherwise
(fields/feeds.yaml, Renewed).

The first answer seals at its push's snapshot over the row as its transaction leaves it. Three
ways to answer the same record again, its first answer lost:

- `asking` (the deployment before this rule): seal at the asking push's snapshot over the row as
  it stands then. No handler runs, so a caller is handed a capability of whatever the field holds
  now, removed from the row's readers or not (`asking_newer`).
- none: a record of the device waiting on the field goes only once a page hands a capability, and
  a row no held page returns refuses it (fields/log.yaml, Unshown), where the first answer would
  have keyed it (`none_refused`, `first_applies`).
- `reissued` (this rule): the receipt keeps the digest of each such field as its transaction left
  it, and the answer seals at the receipt's commit over that digest. It answers a follow whenever
  the first answer's capability would (`reissued_covers`), the same wherever the insert left the
  field unstarted (`reissued_first`), and never anything but the field as the insert's own
  transaction left it (`reissued_birth`): the row did not exist before that commit, so no write
  lies between the first answer's bound and it.

The value the transaction left is not always the value the handler's run wrote: a logged list or
tree inserted with items that carry no `_id` is started by the same transaction, which names its
items and leaves the row the named value (fields/merge.yaml, Assigned). The receipt keeps the digest
of the named value. A digest of the run's value keys nothing: its capability answers no follow,
and the record waiting on it is refused where the first answer's row was sealed over what the row
stores (`unrendered_renews`, `unrendered_refused`). A field born unstarted is never renamed.

Sealing at the receipt's commit over the row as it stands at the asking, which needs no digest
kept, is no rule: a write no fold made moves the value and leaves the bound, so it discloses that
value (`current_newer`).

The theorems cover the follow. A logged field's tail is read under the capability's bound alone,
no digest (fields/feeds.yaml, Tail), so the receipt's commit adds to it only rows of the insert's
own transaction: none for a field born bare (fields/log.yaml, Born), and for a list or tree the
insert started its one start row, the caller's own write, which the first answer's bound leaves
out and the receipt's covers. So the receipt's capability reads more than the first answer's only
by the caller's own row. A write to the minted id before the insert commits reads it missing
(storage/ids.md, Behind). Only the record's settle stamps the receipt's commit, so the bound never
moves.

What the model leaves out: a capability's seal names its caller, and a receipt answers only the
writer bound to it (mutations/admission.yaml, Bound). The argument hand-off needs only a
capability that verifies, at any bound (fields/log.yaml, Entrusted): it hands the field's head as
it stands to a removed inserter who asks again, as to one who kept the first answer, and the
application's own check in the mutation is what refuses it (principles.yaml, Authorization).
-/

namespace Embedded.Reissued

/-- A capability of the field for its caller: the bound it reads to and the digest of the value it
was sealed over (a value is its own digest here). -/
structure Cap where
  upTo : Nat
  disclosed : Nat
deriving DecidableEq, Repr

/-- The insert: its push's snapshot, its commit, the value the handler's run wrote the field, the
value its transaction left it, and whether that transaction also started the field's head (a held
field is born unstarted, fields/log.yaml, Born). Only a started field is renamed. -/
structure Birth where
  snapshot : Nat
  commit : Nat
  ran : Nat
  value : Nat
  started : Bool
  before : snapshot < commit
  bare : started = false → ran = value

/-- The field as the deployment holds it: the value its row stores, how many folds wrote it since
its birth, the commit of the last (fields/feeds.yaml, Renewed, `at`), whether its inserter may
still read the row, and the deployment's newest commit. -/
structure World where
  value : Nat
  folds : Nat
  head : Option Nat
  member : Bool
  now : Nat
deriving DecidableEq, Repr

def Birth.world (b : Birth) : World :=
  { value := b.value, folds := 0, head := if b.started then some b.commit else none,
    member := true, now := b.commit }

/-- What commits after the birth: another writer's fold, a write no fold made, the inserter's
removal. -/
inductive Event
  | fold (value : Nat)
  | outside (value : Nat)
  | expel
deriving DecidableEq, Repr

def World.step (w : World) : Event → World
  | .fold value =>
    { w with value := value, folds := w.folds + 1, head := some (w.now + 1), now := w.now + 1 }
  | .outside value => { w with value := value, now := w.now + 1 }
  | .expel => { w with member := false, now := w.now + 1 }

def World.run (w : World) : List Event → World
  | [] => w
  | e :: es => (w.step e).run es

/-- A follow's answer: nothing, or the field as it stands (its folds and the value its row
stores, which an unstarted field's answer carries, fields/log.yaml, Confirmed). -/
inductive Follow
  | renew
  | read (folds value : Nat)
deriving DecidableEq, Repr

/-- fields/feeds.yaml, Renewed -/
def World.follow (w : World) (c : Cap) : Follow :=
  if c.disclosed ≠ w.value then .renew
  else match w.head with
    | some wrote => if c.upTo < wrote then .renew else .read w.folds w.value
    | none => .read w.folds w.value

/-- The first answer's capability. -/
def Birth.first (b : Birth) : Cap := { upTo := b.snapshot, disclosed := b.value }

/-- The capability an answer read back from the receipt hands: the receipt's commit and the digest
it keeps. -/
def Birth.reissued (b : Birth) : Cap := { upTo := b.commit, disclosed := b.value }

/-- The receipt's commit over the value the handler's run wrote: a digest taken before the
transaction named the value. -/
def Birth.unrendered (b : Birth) : Cap := { upTo := b.commit, disclosed := b.ran }

/-- The capability the deployment handed before: the asking push's snapshot, the row as it
stands. -/
def World.asking (w : World) : Cap := { upTo := w.now, disclosed := w.value }

/-- The receipt's commit over the row as it stands: no digest kept. -/
def Birth.current (b : Birth) (w : World) : Cap := { upTo := b.commit, disclosed := w.value }

/-- Nothing folded since the birth, or the last fold committed past it. -/
def Birth.Sound (b : Birth) (w : World) : Prop :=
  b.commit ≤ w.now ∧
    ((w.folds = 0 ∧ w.head = b.world.head) ∨ (∃ wrote, w.head = some wrote ∧ b.commit < wrote))

theorem sound_step (b : Birth) (w : World) (e : Event) (h : b.Sound w) : b.Sound (w.step e) := by
  obtain ⟨le, held⟩ := h
  cases e with
  | fold value => exact ⟨by simp [World.step]; omega, .inr ⟨w.now + 1, rfl, by omega⟩⟩
  | outside value => exact ⟨by simp [World.step]; omega, held⟩
  | expel => exact ⟨by simp [World.step]; omega, held⟩

theorem sound_run (b : Birth) (es : List Event) : ∀ w, b.Sound w → b.Sound (w.run es) := by
  induction es with
  | nil => intro w h; exact h
  | cons e es ih => intro w h; exact ih _ (sound_step b w e h)

theorem sound_birth (b : Birth) : b.Sound b.world := ⟨Nat.le_refl _, .inl ⟨rfl, rfl⟩⟩

/-- An answer from the receipt reads the field only as the insert's transaction left it. -/
theorem reissued_birth (b : Birth) (es : List Event) (folds value : Nat)
    (read : (b.world.run es).follow b.reissued = .read folds value) :
    folds = 0 ∧ value = b.value := by
  have sound := sound_run b es b.world (sound_birth b)
  generalize b.world.run es = w at read sound
  obtain ⟨_, held⟩ := sound
  unfold World.follow at read
  simp only [Birth.reissued] at read
  by_cases same : b.value ≠ w.value
  · simp [same] at read
  · simp only [same, ↓reduceIte] at read
    rcases held with ⟨none, _⟩ | ⟨wrote, head, past⟩
    · cases shown : w.head with
      | none =>
        rw [shown] at read
        injection read with folded valued
        exact ⟨by omega, by omega⟩
      | some wrote =>
        rw [shown] at read
        by_cases late : b.commit < wrote
        · simp [late] at read
        · simp only [late, ↓reduceIte] at read
          injection read with folded valued
          exact ⟨by omega, by omega⟩
    · rw [head] at read
      simp [past] at read

/-- Whatever the first answer's capability reads, the receipt's reads. -/
theorem reissued_covers (b : Birth) (w : World) (folds value : Nat)
    (read : w.follow b.first = .read folds value) : w.follow b.reissued = .read folds value := by
  unfold World.follow at read ⊢
  have before := b.before
  simp only [Birth.first, Birth.reissued] at read ⊢
  by_cases same : b.value ≠ w.value
  · simp [same] at read
  · simp only [same, ↓reduceIte] at read ⊢
    cases shown : w.head with
    | none => simpa [shown] using read
    | some wrote =>
      simp only [shown] at read ⊢
      by_cases late : b.snapshot < wrote
      · simp [late] at read
      · have : ¬ b.commit < wrote := by omega
        simpa [late, this] using read

/-- Where the insert left the field unstarted, the two capabilities answer every follow alike. -/
theorem reissued_first (b : Birth) (unstarted : b.started = false) (es : List Event) :
    (b.world.run es).follow b.reissued = (b.world.run es).follow b.first := by
  have sound := sound_run b es b.world (sound_birth b)
  generalize b.world.run es = w at sound
  obtain ⟨_, held⟩ := sound
  have before := b.before
  unfold World.follow
  simp only [Birth.first, Birth.reissued]
  rcases held with ⟨_, head⟩ | ⟨wrote, head, past⟩
  · simp [head, Birth.world, unstarted]
  · have early : b.snapshot < wrote := by omega
    simp [head, past, early]

/-- The fate of a record of the device waiting on the field's capability (fields/log.yaml,
Unshown). -/
inductive Fate
  | applies
  | refused
deriving DecidableEq, Repr

/-- The record goes once a follow under a capability the device holds answers, or a page it holds
hands another; with neither it is refused. -/
def World.fate (w : World) (held : Option Cap) (page : Bool) : Fate :=
  match held.map w.follow with
  | some (.read _ _) => .applies
  | _ => if page then .applies else .refused

/-- No capability from a receipt and no page returning the row: the record is refused. -/
theorem none_refused (w : World) : w.fate none false = .refused := rfl

/-- The same record under the first answer's capability, the field born unstarted, applies. -/
theorem first_applies (b : Birth) (unstarted : b.started = false) :
    b.world.fate (some b.first) false = .applies := by
  simp [World.fate, World.follow, Birth.first, Birth.world, unstarted]

/-- And under the receipt's, however the field was born. -/
theorem reissued_applies (b : Birth) : b.world.fate (some b.reissued) false = .applies := by
  cases started : b.started <;>
    simp [World.fate, World.follow, Birth.reissued, Birth.world, started]

/-- A record's fate under the receipt's capability is its fate under the first answer's. -/
theorem reissued_fate (b : Birth) (unstarted : b.started = false) (es : List Event) (page : Bool) :
    (b.world.run es).fate (some b.reissued) page = (b.world.run es).fate (some b.first) page := by
  simp [World.fate, reissued_first b unstarted es]

/-- Sealed over the run's value, a renamed field's capability answers no follow. -/
theorem unrendered_renews (b : Birth) (renamed : b.ran ≠ b.value) :
    b.world.follow b.unrendered = .renew := by
  simp [World.follow, Birth.unrendered, Birth.world, renamed]

/-- And the record waiting on it is refused, where the receipt's digest of the named value applies
it (`reissued_applies`). -/
theorem unrendered_refused (b : Birth) (renamed : b.ran ≠ b.value) :
    b.world.fate (some b.unrendered) false = .refused := by
  simp [World.fate, unrendered_renews b renamed]

/-- A field born unstarted is sealed over the same value either way. -/
theorem unrendered_bare (b : Birth) (unstarted : b.started = false) :
    b.unrendered = b.reissued := by
  simp [Birth.unrendered, Birth.reissued, b.bare unstarted]

def born : Birth :=
  { snapshot := 1, commit := 2, ran := 5, value := 5, started := false, before := by decide,
    bare := by decide }

/-- Sealed at the asking, a removed inserter reads what another writer folded since. -/
theorem asking_newer :
    let w := born.world.run [.expel, .fold 7]
    w.member = false ∧ w.follow w.asking = .read 1 7 := by decide

/-- Sealed at the receipt's commit over the row as it stands, it reads a write no fold made. -/
theorem current_newer :
    let w := born.world.run [.expel, .outside 7]
    w.follow (born.current w) = .read 0 7 ∧ w.follow born.reissued = .renew := by decide

/-- The receipt's capability reads neither. -/
theorem reissued_renews :
    (born.world.run [.expel, .fold 7]).follow born.reissued = .renew := by decide

end Embedded.Reissued
