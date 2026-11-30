/-!
# A copied store's held field: every wait ends (`docs/spec/sync/reclaim.yaml, Wait, Ahead, Rotate`)

One held field `F` of a store whose writer `W` a copy of the store pushed under too. The deployment
admitted `W` through the push a chunk answer names (`ready`), none where it admitted nothing. The
device holds an answer for each push below `unheard`, the front of its queue; its queued pushes are
`unheard ‥ next`, and `field` names those carrying a record of `F`, each unanswered.

The waits, and the events their old rule waited on:

- a record of `F` goes only keyed (`docs/spec/fields/log.yaml, Unlanded`): on a landed chunk answer;
- a chunk answer of `W` admitted at or past `unheard` waits while `F` holds a record unanswered
  (Wait), for its answer, an answer through that push, or the store's rotation;
- the store rotates once nothing at or below its reclaim is unanswered (Rotate), and the held state
  rotates after it once no answered record of `F` awaits its fold while `F` lacks `W`'s index.

Under the old rule these wait on each other: the front push's record waits for a landing, the
landing for that record's answer (`old_strands`, a closed set no event leaves); and after a store
rotation the held state waits for the index, which only a landing gives, which waits on the records
the rotation moved (`old_strands_rotated`). Its wire read `ready` 0 as nothing admitted, so a copy
that pushed only push 0 landed as the device's own (`old_zero_own`).

The rule kept (`new`) breaks both with two transitions:

- `front_goes`: a record whose push is at or below the held-back answer's admission goes as it
  stands. The deployment admits that push already, so it answers it from its receipt or refuses it
  `reclaimed`, never running its rows (`docs/spec/mutations/admission.yaml, Resend`), and its keys
  need no landing. While an answer is held back, the front push is at or below its admission
  (`inv_step`), so the queue always moves, and the answer lands within `k + 1 - unheard` answers
  whatever they are (`ends`).
- `rotated_lands`: once the store rotated, no record of `W` is unanswered, so an answer of `W`
  lands as the device's own (`rotate_releases`), at the rotation and at every later answer, which
  gives the held state the index its rotation waits on, or lands the fold it waits on (`turns`).

A copy that pushed nothing lands at once (`none_lands`); with no record unanswered, any admission
lands as any writer's (`empty_lands`); 0, 1 or `k` pushes are the one bound `k`.
-/

namespace Embedded.Copied

/-- A chunk answer of `W`: the push its admission is decided through, whether it names `W`'s index,
and whether its status shows the answered records of `F` folded. -/
structure Ans where
  ready : Option Nat
  ix : Bool
  folded : Bool
deriving DecidableEq, Repr

inductive Admits
  | own
  | any
  | wait
deriving DecidableEq, Repr

structure S where
  unheard : Nat
  next : Nat
  field : List Nat
  reclaimed : Option Nat
  landed : Bool
  deferred : Option Ans
  pending : Bool
  own : Bool
  rotated : Bool
  moved : Bool
  held : Bool
deriving DecidableEq, Repr

def init : S :=
  ⟨0, 0, [], none, false, none, false, false, false, false, false⟩

inductive E
  | chunk (a : Ans)
  | author (f : Bool)
  /-- The front push is answered; `r` the `readyThrough` of a `reclaimed` answer. -/
  | send (r : Option Nat)
  | ahead (k : Nat)
  | rotate
  | turn
deriving DecidableEq, Repr

inductive Rule
  | old
  | new
deriving DecidableEq, Repr

/-- `Held::admits`: the old one read `ready` 0 as nothing admitted and lands only against the
store's current writer. -/
def admits : Rule → S → Option Nat → Admits
  | .old, _, none => .own
  | .old, _, some 0 => .own
  | .old, s, some k =>
    if !s.rotated && decide (k < s.unheard) then .own
    else if s.field ≠ [] || s.moved then .wait else .any
  | .new, _, none => .own
  | .new, s, some k =>
    if s.rotated || decide (k < s.unheard) then .own
    else if s.field ≠ [] || s.moved then .wait else .any

/-- `Held::keys` for the record of push `c`. -/
def keyed : Rule → S → Nat → Bool
  | .old, s, _ => s.landed
  | .new, s, c =>
    s.landed ||
      match s.deferred with
      | some ⟨some k, _, _⟩ => !s.rotated && decide (c ≤ k)
      | _ => false

def land (s : S) (a : Ans) (as : Admits) : S :=
  { s with
    landed := true
    deferred := none
    own := s.own || (as == .own && a.ix)
    pending := s.pending && !a.folded }

def arrive (r : Rule) (s : S) (a : Ans) : S :=
  match admits r s a.ready with
  | .wait => { s with deferred := some a }
  | as => land s a as

def release (r : Rule) (s : S) : S :=
  match s.deferred with
  | none => s
  | some a =>
    match admits r s a.ready with
    | .wait => s
    | as => land s a as

def enabled (r : Rule) (s : S) : E → Prop
  | .chunk _ => s.held = false
  | .author _ => s.rotated = false
  | .send _ =>
    s.rotated = false ∧ s.unheard < s.next ∧ (s.unheard ∈ s.field → keyed r s s.unheard = true)
  | .ahead _ => s.rotated = false
  | .rotate => s.rotated = false ∧ s.reclaimed.any (fun t => decide (t < s.unheard)) = true
  | .turn => s.rotated = true ∧ s.held = false ∧ (s.pending = false ∨ s.own = true)

/-- The greater of two reclaims. -/
def mx : Option Nat → Option Nat → Option Nat
  | some a, some b => some (max a b)
  | some a, none => some a
  | none, b => b

/-- The front push answered: an answer of one of `F`'s records leaves it awaiting its fold. -/
def sent (s : S) (t : Option Nat) : S :=
  { s with
    unheard := s.unheard + 1
    field := s.field.filter (· != s.unheard)
    pending := s.pending || decide (s.unheard ∈ s.field)
    reclaimed := mx s.reclaimed t }

def step (r : Rule) (s : S) : E → S
  | .chunk a => arrive r s a
  | .author f => { s with next := s.next + 1, field := if f then s.field ++ [s.next] else s.field }
  | .send t => release r (sent s t)
  | .ahead k =>
    if s.next < k + 1 then { s with next := k + 1, reclaimed := mx s.reclaimed (some k) } else s
  | .rotate =>
    let s' := { s with rotated := true, moved := s.field ≠ [], field := [], next := s.unheard }
    match r with
    | .old => s'
    | .new => release r s'
  | .turn => { s with held := true }

def steps (r : Rule) (s : S) : List E → S
  | [] => s
  | e :: es => steps r (step r s e) es

/-! ## The old rule strands -/

/-- A copy pushed pushes 0 and 1; the device authored push 0, a record of `F`, and push 1, and
holds no answer. The copy's chunk answer is held back for the record, which waits on a landing. -/
def stuck : S := steps .old init [.author true, .author false, .chunk ⟨some 1, true, false⟩]

theorem stuck_is :
    stuck = ⟨0, 2, [0], none, false, some ⟨some 1, true, false⟩, false, false, false, false,
      false⟩ := by
  decide

/-- The strand: the front push carries an unkeyed record of `F`, an answer admitted past `unheard`
is held back, and no reclaim the store holds lets it rotate. -/
def Strand (s : S) : Prop :=
  s.landed = false ∧ s.unheard ∈ s.field ∧ s.rotated = false ∧ s.held = false ∧
    (∀ t, s.reclaimed = some t → s.unheard ≤ t) ∧ s.unheard ≤ s.next ∧
    ∃ a k, s.deferred = some a ∧ a.ready = some k ∧ s.unheard ≤ k ∧ 1 ≤ k

/-- Under the old rule no event leaves the strand: the queue's front never goes, a later answer of
the copy (its admission only grows) is held back again, a write or an `Ahead` changes neither. -/
theorem old_strands (s : S) (h : Strand s) (e : E)
    (he : enabled .old s e)
    (mono : ∀ a, e = .chunk a → ∃ k, a.ready = some k ∧ s.unheard ≤ k ∧ 1 ≤ k) :
    Strand (step .old s e) := by
  obtain ⟨hl, hf, hr, hh, hrc, hn, a, k, hd, ha, hk, h1⟩ := h
  cases e with
  | chunk b =>
    obtain ⟨k', hb, hk', h1'⟩ := mono b rfl
    have hne : s.field ≠ [] := List.ne_nil_of_mem hf
    have hw : admits .old s b.ready = .wait := by
      rw [hb]
      obtain ⟨j, rfl⟩ : ∃ j, k' = j + 1 := ⟨k' - 1, by omega⟩
      simp [admits, hr, hne]
      omega
    simp only [step, arrive, hw]
    exact ⟨hl, hf, hr, hh, hrc, hn, b, k', rfl, hb, hk', h1'⟩
  | author f =>
    refine ⟨hl, ?_, hr, hh, hrc, ?_, a, k, hd, ha, hk, h1⟩
    · cases f <;> simp [step, hf]
    · cases f <;> simp [step] <;> omega
  | send t =>
    obtain ⟨-, -, hkey⟩ := he
    have := hkey hf
    simp [keyed, hl] at this
  | ahead j =>
    simp only [step]
    split
    · next hlt =>
      refine ⟨hl, hf, hr, hh, ?_, by simp; omega, a, k, hd, ha, hk, h1⟩
      intro t ht
      show s.unheard ≤ t
      simp only at ht
      cases hre : s.reclaimed with
      | none => simp [hre, mx] at ht; omega
      | some u =>
        have := hrc u hre
        simp [hre, mx] at ht
        omega
    · exact ⟨hl, hf, hr, hh, hrc, hn, a, k, hd, ha, hk, h1⟩
  | rotate =>
    obtain ⟨-, hre⟩ := he
    cases ht : s.reclaimed with
    | none => simp [ht] at hre
    | some t =>
      have := hrc t ht
      simp [ht] at hre
      omega
  | turn =>
    obtain ⟨hr', -⟩ := he
    simp [hr] at hr'

theorem stuck_strands : Strand stuck := by
  rw [stuck_is]
  refine ⟨rfl, by decide, rfl, rfl, by simp, by decide, ⟨some 1, true, false⟩, 1, rfl, rfl, by decide,
    by decide⟩

/-- The same store under the rule kept: its front push goes. -/
theorem stuck_goes (t : Option Nat) : enabled .new stuck (.send t) := by
  rw [stuck_is]
  simp [enabled, keyed]

/-- A rotation strands too. Push 0, a record of `F`, was answered and awaits its fold; push 1 was
answered `reclaimed` through 1; push 2, a record of `F`, is unsent when the copy's answer through
push 3 arrives and is held back; the store rotates, moving push 2. The held state's rotation waits
for `W`'s index, which only a landing gives, which waits on the moved record. -/
def rotated : S :=
  steps .old init
    [.author true, .chunk ⟨none, false, false⟩, .send none, .author false, .send (some 1),
      .author true, .chunk ⟨some 3, true, false⟩, .rotate]

theorem rotated_is :
    rotated = ⟨2, 2, [], some 1, true, some ⟨some 3, true, false⟩, true, false, true, true,
      false⟩ := by
  decide

/-- No event of the device is enabled, and every answer of the copy (admitted through 1 or more,
as it already was) is held back again. -/
theorem old_strands_rotated :
    (∀ e, (∀ a, e ≠ .chunk a) → ¬ enabled .old rotated e) ∧
      ∀ a k, a.ready = some (k + 1) → (step .old rotated (.chunk a)).deferred = some a := by
  rw [rotated_is]
  refine ⟨?_, ?_⟩
  · intro e he
    cases e with
    | chunk a => exact absurd rfl (he a)
    | author f => simp [enabled]
    | send t => simp [enabled]
    | ahead k => simp [enabled]
    | rotate => simp [enabled]
    | turn => simp [enabled]
  · intro a k ha
    simp [step, arrive, admits, ha]

/-- The old wire read `ready` 0 as nothing admitted: a copy that pushed only push 0 lands as the
device's own while the device's own push 0 is unanswered, taking `W`'s index (Wait broken). -/
theorem old_zero_own :
    let s := steps .old init [.author true]
    admits .old s (some 0) = .own ∧ admits .new s (some 0) = .wait := by
  decide

/-! ## The rule kept: every wait ends -/

def Inv (s : S) : Prop :=
  (∀ c ∈ s.field, s.unheard ≤ c ∧ c < s.next) ∧ s.unheard ≤ s.next ∧
    (s.rotated = false → s.moved = false) ∧
    ∀ a, s.deferred = some a →
      ∃ k, a.ready = some k ∧ s.unheard ≤ k ∧ s.field ≠ [] ∧ s.rotated = false

theorem inv_init : Inv init := by
  refine ⟨?_, ?_, ?_, ?_⟩ <;> simp [init]

theorem release_none (s : S) (h : s.deferred = none) : release .new s = s := by
  simp [release, h]

/-- A held-back answer lands, or stays held back with its wait's facts. -/
theorem release_inv (s : S)
    (hb : ∀ c ∈ s.field, s.unheard ≤ c ∧ c < s.next) (hu : s.unheard ≤ s.next)
    (hm : s.rotated = false → s.moved = false) :
    Inv (release .new s) := by
  unfold release
  cases hd : s.deferred with
  | none =>
    refine ⟨hb, hu, hm, ?_⟩
    intro a ha
    simp [hd] at ha
  | some a =>
    simp only
    cases has : admits .new s a.ready with
    | wait =>
      dsimp only
      refine ⟨hb, hu, hm, ?_⟩
      intro b hb'
      rw [hd] at hb'
      cases hb'
      cases hr : a.ready with
      | none => simp [admits, hr] at has
      | some k =>
        rw [hr] at has
        simp only [admits] at has
        by_cases hrot : s.rotated = true
        · simp [hrot] at has
        · have hrot' : s.rotated = false := by simpa using hrot
          by_cases hlt : k < s.unheard
          · simp [hrot', hlt] at has
          · have hne : s.field ≠ [] := by
              intro hnil
              simp [hrot', hlt, hnil, hm hrot'] at has
            exact ⟨k, rfl, by show s.unheard ≤ k; omega, hne, hrot'⟩
    | own | any =>
      refine ⟨hb, hu, hm, ?_⟩
      intro b hb'
      simp [land] at hb'

theorem inv_step (s : S) (h : Inv s) (e : E) (he : enabled .new s e) : Inv (step .new s e) := by
  obtain ⟨hb, hu, hm, hd⟩ := h
  cases e with
  | chunk a =>
    simp only [step, arrive]
    cases has : admits .new s a.ready with
    | wait =>
      dsimp only
      refine ⟨hb, hu, hm, ?_⟩
      intro b hb'
      cases hb'
      cases hr : a.ready with
      | none => simp [admits, hr] at has
      | some k =>
        rw [hr] at has
        simp only [admits] at has
        by_cases hrot : s.rotated = true
        · simp [hrot] at has
        · have hrot' : s.rotated = false := by simpa using hrot
          by_cases hlt : k < s.unheard
          · simp [hrot', hlt] at has
          · have hne : s.field ≠ [] := by
              intro hnil
              simp [hrot', hlt, hnil, hm hrot'] at has
            exact ⟨k, rfl, by show s.unheard ≤ k; omega, hne, hrot'⟩
    | own | any =>
      refine ⟨hb, hu, hm, ?_⟩
      intro b hb'
      simp [land] at hb'
  | author f =>
    refine ⟨?_, by simp [step]; omega, by simpa [step] using hm, ?_⟩
    · intro c hc
      cases f
      · simp [step] at hc
        have := hb c hc
        simp [step]
        omega
      · simp [step] at hc
        rcases hc with hc | hc
        · have := hb c hc
          simp [step]
          omega
        · subst hc
          simp [step]
          omega
    · intro a ha
      obtain ⟨k, hk, hle, hne, hr⟩ := hd a (by simpa [step] using ha)
      refine ⟨k, hk, by simpa [step] using hle, ?_, by simpa [step] using hr⟩
      cases f <;> simp [step, hne]
  | send t =>
    obtain ⟨-, hlt, -⟩ := he
    simp only [step]
    apply release_inv
    · intro c hc
      simp [sent] at hc
      have := hb c hc.1
      constructor <;> simp [sent] <;> omega
    · simp [sent]
      omega
    · simpa [sent] using hm
  | ahead k =>
    simp only [step]
    split
    · refine ⟨?_, by simp; omega, by simpa using hm, ?_⟩
      · intro c hc
        have := hb c hc
        constructor <;> simp <;> omega
      · intro a ha
        exact hd a ha
    · exact ⟨hb, hu, hm, hd⟩
  | rotate =>
    simp only [step]
    apply release_inv
    · intro c hc
      simp at hc
    · simp
    · simp
  | turn =>
    refine ⟨hb, hu, hm, ?_⟩
    intro a ha
    exact hd a ha

/-- A record whose push is at or below the held-back answer's admission goes as it stands: while an
answer is held back the queue's front push goes, whatever it carries. -/
theorem front_goes (s : S) (h : Inv s) (a : Ans) (hd : s.deferred = some a) (t : Option Nat) :
    enabled .new s (.send t) := by
  obtain ⟨hb, -, -, hdd⟩ := h
  obtain ⟨k, hk, hle, hne, hr⟩ := hdd a hd
  obtain ⟨c, hc⟩ := List.exists_mem_of_ne_nil s.field hne
  have := hb c hc
  refine ⟨hr, by omega, ?_⟩
  intro _
  obtain ⟨r, ix, f⟩ := a
  simp at hk
  subst hk
  simp [keyed, hd, hr, hle]

/-- The held-back answer ends within `n` answers of the queue, whatever each answers. -/
def Ends : Nat → S → Prop
  | 0, s => s.deferred = none
  | n + 1, s =>
    s.deferred = none ∨ (∀ t, enabled .new s (.send t) ∧ Ends n (step .new s (.send t)))

/-- Each answer moves `unheard` past one more push; one past the admission lands it. -/
theorem send_moves (s : S) (a : Ans) (k : Nat) (hd : s.deferred = some a) (hk : a.ready = some k)
    (t : Option Nat) :
    (step .new s (.send t)).deferred = none ∨
      ((step .new s (.send t)).deferred = some a ∧
        (step .new s (.send t)).unheard = s.unheard + 1 ∧ s.unheard + 1 ≤ k) := by
  have h1 : (sent s t).deferred = some a := hd
  have h2 : (sent s t).unheard = s.unheard + 1 := rfl
  show (release .new (sent s t)).deferred = none ∨
    ((release .new (sent s t)).deferred = some a ∧
      (release .new (sent s t)).unheard = s.unheard + 1 ∧ s.unheard + 1 ≤ k)
  unfold release
  rw [h1]
  dsimp only
  cases has : admits .new (sent s t) a.ready with
  | wait =>
    right
    refine ⟨h1, h2, ?_⟩
    rw [hk] at has
    simp only [admits, sent] at has
    rcases Nat.lt_or_ge k (s.unheard + 1) with hlt | hge
    · simp [hlt] at has
    · exact hge
  | own | any =>
    left
    rfl

theorem ends : ∀ n (s : S), Inv s → ∀ a k, s.deferred = some a → a.ready = some k →
    k + 1 - s.unheard ≤ n → Ends n s := by
  intro n
  induction n with
  | zero =>
    intro s h a k hd hk hn
    obtain ⟨-, -, -, hdd⟩ := h
    obtain ⟨k', hk', hle, -⟩ := hdd a hd
    rw [hk] at hk'
    cases hk'
    omega
  | succ n ih =>
    intro s h a k hd hk hn
    right
    intro t
    refine ⟨front_goes s h a hd t, ?_⟩
    have hi := inv_step s h (.send t) (front_goes s h a hd t)
    rcases send_moves s a k hd hk t with hnone | ⟨hsome, hu, -⟩
    · cases n with
      | zero => exact hnone
      | succ m => exact Or.inl hnone
    · exact ih _ hi a k hsome hk (by omega)

/-- A copy that pushed nothing lands at once, as the device's own. -/
theorem none_lands (s : S) (a : Ans) (ha : a.ready = none) :
    (step .new s (.chunk a)).deferred = none := by
  simp [step, arrive, admits, ha, land]

/-- With no record of `F` unanswered, any admission lands, as any writer's or the device's own. -/
theorem empty_lands (s : S) (a : Ans) (hf : s.field = []) (hm : s.moved = false) :
    (step .new s (.chunk a)).deferred = none := by
  cases hr : a.ready with
  | none => simp [step, arrive, admits, hr, land]
  | some k =>
    simp only [step, arrive, admits, hr, hf, hm]
    by_cases hc : (s.rotated = true ∨ k < s.unheard) <;> simp [hc, land]

/-- Once the store rotated, every answer of `W` lands as the device's own. -/
theorem rotated_lands (s : S) (a : Ans) (hr : s.rotated = true) :
    admits .new s a.ready = .own := by
  cases ha : a.ready <;> simp [admits, hr]

/-- The store's rotation lands an answer held back. -/
theorem rotate_releases (s : S) : (step .new s .rotate).deferred = none := by
  simp only [step, release]
  split
  · assumption
  · next a hd =>
    cases hr : a.ready <;> simp [admits, land]

/-- After the store's rotation the held state rotates, or waits on a fold whose answer lands and,
showing it folded, lets it rotate. -/
theorem turns (s : S) (hr : s.rotated = true) (hh : s.held = false) :
    enabled .new s .turn ∨
      (s.pending = true ∧ ∀ a, a.folded = true →
        enabled .new (step .new s (.chunk a)) .turn) := by
  by_cases hp : s.pending = true
  · by_cases ho : s.own = true
    · left
      exact ⟨hr, hh, Or.inr ho⟩
    · right
      refine ⟨hp, ?_⟩
      intro a hf
      have := rotated_lands s a hr
      simp [step, arrive, this, land, enabled, hr, hh, hf]
  · left
    exact ⟨hr, hh, Or.inl (by simpa using hp)⟩

/-- The rotation the old rule strands under ends under the rule kept: the store's rotation lands the
answer held back, which names `W`'s index, so the held state rotates. -/
def turned : S :=
  steps .new init
    [.author true, .chunk ⟨none, false, false⟩, .send none, .author false, .send (some 1),
      .author true, .chunk ⟨some 3, true, false⟩, .rotate]

theorem rotated_turns : turned.deferred = none ∧ enabled .new turned .turn := by
  refine ⟨by decide, ?_⟩
  unfold enabled
  decide

end Embedded.Copied
