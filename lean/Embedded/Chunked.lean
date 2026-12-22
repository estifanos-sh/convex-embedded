import Spec.sync.pages.Chunked

/-!
# A read's chunks land, fail or refuse, and never wait on nothing

The model of `docs/spec/sync/pages.yaml, Chunked`. A read whose answer spans more than one chunk
holds a set of chunk queries beside its open, each a slot of the rule's machine: `Asked` until its
first answer, then what it last heard, `Failed`, `Bad` (a chunk the device cannot read, a count
past Convex's limits among them), `Held` with its text or `Landed` once that text was joined and
let go. Convex sends a query's result again only once it changes (`SyncState::complete_fetch`), its
text included, so each subscription keeps beside its slot the answer the deployment last sent it
(`sent`), and a round answers every subscription at one world, sending only what changed
(`round`). Whether texts spell the digest they name is `spells`, any function.

A read is `own`, its open alone answering a one-chunk answer, or `set`, its chunk queries
answering one evaluation of the open; an answer the deployment sends the open of a set is a new
evaluation, which lets the set go and makes the read its open again. After a round the device settles the read once
(`settle`) by what its slots say (`says`), in the rule's order: a slot still asked waits, for
Convex answers every query it is newly asked; a bad slot refuses the read, and so do slots naming
more than one count or digest, whatever else failed; a failed one answers its failure; slots
agreeing at the set's count and all held are checked and land, or refuse the read when their text
is not the one their digest names; slots agreeing and all let go keep what the read shows; slots
agreeing at one chunk land the first alone, checked; any other agreement asks for one fresh set of
its count, which answers every text at once.

`settle_quiet` is the ask: every state settles to a wait on Convex's answer to a fresh set or to
what its slots say, landed, failed or refused (`Quiet`). `checked` says a read never shows a
landed answer over a text it holds unchecked. `round_mirrors` and `settle_known` say the slots are
the deployment's current answers, whatever it left unsent, so what the slots say is what the
deployment answers. `fresh_answers` says a fresh set's answers never ask for another at the world
its open was last sent, so no wait repeats itself.
-/

namespace Embedded.Chunked
open Spec.sync.pages.Chunked (State Input Step)

/-- What a slot takes from its query's answer; `Joined` lets a held chunk's text go. -/
def take : State → Input → State
  | _, .Chunk c d t => .Held c d t
  | _, .Fail => .Failed
  | _, .Malformed => .Bad
  | .Held c d _, .Joined => .Landed c d
  | s, .Joined => s

theorem take_step {s : State} {i : Input} (h : i ≠ .Joined) : Step s i (take s i) := by
  cases s <;> cases i <;> first | exact absurd rfl h | constructor

theorem joined_step (c d t : Nat) : Step (.Held c d t) .Joined (take (.Held c d t) .Joined) := by
  constructor

/-- Whether a slot names the answer last sent its query, a let go text aside. -/
def fits : State → Option Input → Bool
  | .Asked, none => true
  | .Failed, some .Fail => true
  | .Bad, some .Malformed => true
  | .Held c d t, some (.Chunk c' d' t') => c == c' && d == d' && t == t'
  | .Landed c d, some (.Chunk c' d' _) => c == c' && d == d'
  | _, _ => false

/-- A subscription: the device's slot and the answer the deployment last sent it. -/
structure Query where
  slot : State
  sent : Option Input
  deriving DecidableEq, Repr

inductive Phase where
  | own (opened : Query)
  | set (opened : Query) (chunks : List Query)
  deriving DecidableEq, Repr

/-- What the read answers the application. -/
inductive Shown where
  | blank
  | landed (digest : Nat)
  | failed
  | refused
  deriving DecidableEq, Repr

/-- What a read's slots say. -/
inductive Says where
  | wait
  | refused
  | failed
  | agree (count digest : Nat)
  deriving DecidableEq, Repr

def named : State → Option (Nat × Nat)
  | .Held c d _ => some (c, d)
  | .Landed c d => some (c, d)
  | _ => none

def isAsked : State → Bool
  | .Asked => true
  | _ => false

def isBad : State → Bool
  | .Bad => true
  | _ => false

def isFailed : State → Bool
  | .Failed => true
  | _ => false

def held : State → Bool
  | .Held _ _ _ => true
  | _ => false

def landed : State → Bool
  | .Landed _ _ => true
  | _ => false

def text : State → Option Nat
  | .Held _ _ t => some t
  | _ => none

/-- A wait on an asked slot, then a bad slot or a disagreement among the named, then a failure. -/
def says (xs : List State) : Says :=
  if xs.any isAsked then .wait
  else if xs.any isBad then .refused
  else
    match xs.filterMap named with
    | [] => if xs.any isFailed then .failed else .refused
    | p :: rest =>
      if rest.all (· == p) then (if xs.any isFailed then .failed else .agree p.1 p.2)
      else .refused

def slots (xs : List Query) : List State := xs.map (·.slot)

def texts (xs : List State) : List Nat := xs.filterMap text

def asked (c : Nat) : List Query := List.replicate c ⟨.Asked, none⟩

def fresh (o : Query) (c : Nat) : Phase := .set o (asked c)

def letGo (q : Query) : Query := { q with slot := take q.slot .Joined }

section
variable (spells : List Nat → Nat → Bool)

/-- What a checked text shows. -/
def checks (ts : List Nat) (d : Nat) : Shown := if spells ts d then .landed d else .refused

def settle : Phase → Shown → Phase × Shown
  | .own o, s =>
    match says [o.slot] with
    | .wait => (.own o, s)
    | .refused => (.own o, .refused)
    | .failed => (.own o, .failed)
    | .agree c d =>
      if c = 0 then (.own o, .refused)
      else if c = 1 then
        match o.slot with
        | .Held _ _ t => (.own { o with slot := .Landed 1 d }, checks spells [t] d)
        | _ => if s = .landed d ∨ s = .refused then (.own o, s) else (fresh o 1, s)
      else (fresh o c, s)
  | .set o xs, s =>
    match says (slots xs) with
    | .wait => (.set o xs, s)
    | .refused => (.set o xs, .refused)
    | .failed => (.set o xs, .failed)
    | .agree c d =>
      if c = 0 then (.set o xs, .refused)
      else if c = xs.length ∧ (slots xs).all held = true then
        if c = 1 then (.own { o with slot := .Landed 1 d }, checks spells (texts (slots xs)) d)
        else (.set o (xs.map letGo), checks spells (texts (slots xs)) d)
      else if c = xs.length ∧ (slots xs).all landed = true ∧ (s = .landed d ∨ s = .refused) then
        (.set o xs, s)
      else if c = 1 then
        match (slots xs).head? with
        | some (.Held _ _ t) => (.own { o with slot := .Landed 1 d }, checks spells [t] d)
        | _ => (fresh o c, s)
      else (fresh o c, s)

end

/-- A settled read: it waits on an asked slot, or shows what its slots say. -/
def Quiet : Phase → Shown → Prop
  | .own o, s =>
    match says [o.slot] with
    | .wait => True
    | .refused => s = .refused
    | .failed => s = .failed
    | .agree c d =>
      (c = 0 ∧ s = .refused) ∨ (c = 1 ∧ o.slot = .Landed 1 d ∧ (s = .landed d ∨ s = .refused))
  | .set _ xs, s =>
    match says (slots xs) with
    | .wait => True
    | .refused => s = .refused
    | .failed => s = .failed
    | .agree c d =>
      (c = 0 ∧ s = .refused) ∨
        (c = xs.length ∧ (slots xs).all landed = true ∧ (s = .landed d ∨ s = .refused))

theorem says_asked {c : Nat} (h : 0 < c) : says (slots (asked c)) = .wait := by
  obtain ⟨k, rfl⟩ : ∃ k, c = k + 1 := ⟨c - 1, by omega⟩
  simp [says, slots, asked, List.replicate_succ, isAsked]

theorem says_landed (d : Nat) : says [.Landed 1 d] = .agree 1 d := by
  simp [says, named, isAsked, isBad, isFailed]

theorem says_wait {xs : List State} (h : says xs = .wait) : xs.any isAsked = true := by
  unfold says at h
  split at h
  · assumption
  · split at h
    · cases h
    · split at h
      · split at h <;> cases h
      · split at h
        · split at h <;> cases h
        · cases h

/-- Slots that agree are all named alike, none asked, bad or failed. -/
theorem says_agree {xs : List State} (h : says xs = .agree c d) :
    xs.any isFailed = false ∧ ∀ x ∈ xs, named x = some (c, d) := by
  unfold says at h
  split at h
  · cases h
  rename_i hask
  split at h
  · cases h
  rename_i hbad
  split at h
  · split at h <;> cases h
  rename_i p rest hf
  split at h
  · rename_i hall
    split at h
    · cases h
    rename_i hfail
    simp only [Says.agree.injEq] at h
    obtain ⟨rfl, rfl⟩ := h
    refine ⟨by simpa using hfail, fun x hx => ?_⟩
    have ha : isAsked x = false := by simpa using (List.any_eq_false.mp (by simpa using hask)) x hx
    have hb : isBad x = false := by simpa using (List.any_eq_false.mp (by simpa using hbad)) x hx
    have hfa : isFailed x = false := by
      simpa using (List.any_eq_false.mp (by simpa using hfail)) x hx
    cases hn : named x with
    | none => cases x <;> simp_all [named, isAsked, isBad, isFailed]
    | some q =>
      have hq : q ∈ p :: rest := by rw [← hf]; exact List.mem_filterMap.mpr ⟨x, hx, hn⟩
      rcases List.mem_cons.mp hq with rfl | hq
      · rfl
      · have := List.all_eq_true.mp hall q hq
        simp only [beq_iff_eq] at this
        rw [this]
  · cases h

theorem named_cases {x : State} (h : named x = some (c, d)) :
    (∃ t, x = .Held c d t) ∨ x = .Landed c d := by
  cases x <;> simp_all [named]

theorem says_letGo (xs : List Query) : says (slots (xs.map letGo)) = says (slots xs) := by
  have hs : slots (xs.map letGo) = (slots xs).map (take · .Joined) := by
    simp [slots, letGo, Function.comp_def]
  have ha : ∀ x, isAsked (take x .Joined) = isAsked x := by intro x; cases x <;> rfl
  have hb : ∀ x, isBad (take x .Joined) = isBad x := by intro x; cases x <;> rfl
  have hf : ∀ x, isFailed (take x .Joined) = isFailed x := by intro x; cases x <;> rfl
  have hn : ∀ x, named (take x .Joined) = named x := by intro x; cases x <;> rfl
  rw [hs]
  simp [says, List.any_map, List.filterMap_map, Function.comp_def, ha, hb, hf, hn]

theorem landed_letGo {xs : List Query} (h : ∀ x ∈ slots xs, named x = some (c, d)) :
    (slots (xs.map letGo)).all landed = true := by
  simp only [slots, List.map_map, List.all_map, List.all_eq_true, Function.comp_def, letGo]
  intro q hq
  rcases named_cases (h q.slot (List.mem_map.mpr ⟨q, hq, rfl⟩)) with ⟨t, ht⟩ | ht <;>
    simp [ht, take, landed]

theorem checks_shows (spells : List Nat → Nat → Bool) (ts : List Nat) (d : Nat) :
    checks spells ts d = .landed d ∨ checks spells ts d = .refused := by
  unfold checks; split <;> simp

theorem settle_quiet (spells : List Nat → Nat → Bool) (p : Phase) (s : Shown) :
    Quiet (settle spells p s).1 (settle spells p s).2 := by
  cases p with
  | own o =>
    cases h : says [o.slot] with
    | wait => simp [settle, Quiet, h]
    | refused => simp [settle, Quiet, h]
    | failed => simp [settle, Quiet, h]
    | agree c d =>
      have hn := (says_agree h).2 o.slot (List.mem_singleton_self _)
      by_cases h0 : c = 0
      · simp [settle, Quiet, h, h0]
      by_cases h1 : c = 1
      · subst h1
        rcases named_cases hn with ⟨t, ht⟩ | ht
        · have e : settle spells (.own o) s =
              (.own { o with slot := .Landed 1 d }, checks spells [t] d) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos rfl, ht]
          rw [e]; simp [Quiet, says_landed, checks_shows]
        · by_cases hs : s = .landed d ∨ s = .refused
          · have e : settle spells (.own o) s = (.own o, s) := by
              simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos rfl, ht]
              simp only [if_pos hs]
            rw [e]; simp only [Quiet, ht, says_landed]; exact Or.inr ⟨trivial, trivial, hs⟩
          · have e : settle spells (.own o) s = (fresh o 1, s) := by
              simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos rfl, ht]
              simp only [if_neg hs]
            rw [e]; simp [Quiet, fresh, says_asked]
      · have e : settle spells (.own o) s = (fresh o c, s) := by
          simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_neg h1]
        rw [e]; simp [Quiet, fresh, says_asked (Nat.pos_of_ne_zero h0)]
  | set o xs =>
    cases h : says (slots xs) with
    | wait => simp [settle, Quiet, h]
    | refused => simp [settle, Quiet, h]
    | failed => simp [settle, Quiet, h]
    | agree c d =>
      have hall := (says_agree h).2
      by_cases h0 : c = 0
      · simp [settle, Quiet, h, h0]
      by_cases hc : c = xs.length ∧ (slots xs).all held = true
      · by_cases h1 : c = 1
        · have e : settle spells (.set o xs) s =
              (.own { o with slot := .Landed 1 d }, checks spells (texts (slots xs)) d) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos hc, if_pos h1]
          rw [e]; simp [Quiet, says_landed, checks_shows]
        · have e : settle spells (.set o xs) s =
              (.set o (xs.map letGo), checks spells (texts (slots xs)) d) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos hc, if_neg h1]
          rw [e]
          simp only [Quiet, says_letGo, h, List.length_map]
          exact Or.inr ⟨hc.1, landed_letGo hall, checks_shows _ _ _⟩
      · by_cases hk : c = xs.length ∧ (slots xs).all landed = true ∧ (s = .landed d ∨ s = .refused)
        · have e : settle spells (.set o xs) s = (.set o xs, s) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_neg hc, if_pos hk]
          rw [e]; simp only [Quiet, h]; exact Or.inr hk
        · by_cases h1 : c = 1
          · cases hh : (slots xs).head? with
            | none =>
              have e : settle spells (.set o xs) s = (fresh o c, s) := by
                simp only [settle]; rw [h]; dsimp only
                rw [if_neg h0, if_neg hc, if_neg hk, if_pos h1, hh]
              rw [e]; simp [Quiet, fresh, says_asked (Nat.pos_of_ne_zero h0)]
            | some x =>
              cases x with
              | Held c' d' t =>
                have e : settle spells (.set o xs) s =
                    (.own { o with slot := .Landed 1 d }, checks spells [t] d) := by
                  simp only [settle]; rw [h]; dsimp only
                  rw [if_neg h0, if_neg hc, if_neg hk, if_pos h1, hh]
                rw [e]; simp [Quiet, says_landed, checks_shows]
              | _ =>
                have e : settle spells (.set o xs) s = (fresh o c, s) := by
                  simp only [settle]; rw [h]; dsimp only
                  rw [if_neg h0, if_neg hc, if_neg hk, if_pos h1, hh]
                rw [e]; simp [Quiet, fresh, says_asked (Nat.pos_of_ne_zero h0)]
          · have e : settle spells (.set o xs) s = (fresh o c, s) := by
              simp only [settle]; rw [h]; dsimp only
              rw [if_neg h0, if_neg hc, if_neg hk, if_neg h1]
            rw [e]; simp [Quiet, fresh, says_asked (Nat.pos_of_ne_zero h0)]

/-- Whether the read waits on a query's first answer. -/
def awaits : Phase → Bool
  | .own o => isAsked o.slot
  | .set _ xs => (slots xs).any isAsked

/-- The slots a read heeds. -/
def heeded : Phase → List State
  | .own o => [o.slot]
  | .set _ xs => slots xs

/-- A read that holds a text and settles to a landed answer, waiting on nothing, checked that
text: every held text of its slots, or its first alone where it lands that. -/
theorem checked (spells : List Nat → Nat → Bool) {p : Phase} {s : Shown}
    (hh : (heeded p).any held = true) (ha : awaits (settle spells p s).1 = false)
    (hl : (settle spells p s).2 = .landed d) :
    spells (texts (heeded p)) d = true ∨
      ∃ t c' d', (heeded p).head? = some (.Held c' d' t) ∧ spells [t] d = true := by
  have hc : ∀ {ts : List Nat} {d' : Nat}, checks spells ts d' = .landed d → spells ts d = true := by
    intro ts d' h
    unfold checks at h
    split at h
    · cases h; assumption
    · cases h
  cases p with
  | own o =>
    cases h : says [o.slot] with
    | wait =>
      have := says_wait h
      simp [settle, h, awaits] at ha; simp_all
    | refused => simp [settle, h] at hl
    | failed => simp [settle, h] at hl
    | agree c e =>
      have hn := (says_agree h).2 o.slot (List.mem_singleton_self _)
      by_cases h0 : c = 0
      · simp [settle, h, h0] at hl
      by_cases h1 : c = 1
      · subst h1
        rcases named_cases hn with ⟨t, ht⟩ | ht
        · have e' : settle spells (.own o) s =
              (.own { o with slot := .Landed 1 e }, checks spells [t] e) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos rfl, ht]
          rw [e'] at hl
          left; simpa [heeded, texts, ht, text] using hc hl
        · simp [heeded, ht, held] at hh
      · have e' : settle spells (.own o) s = (fresh o c, s) := by
          simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_neg h1]
        rw [e'] at ha
        have := says_asked (Nat.pos_of_ne_zero h0)
        simp [awaits, fresh, slots, asked] at ha
        obtain ⟨k, rfl⟩ : ∃ k, c = k + 1 := ⟨c - 1, by omega⟩
        simp [List.replicate_succ, isAsked] at ha
  | set o xs =>
    cases h : says (slots xs) with
    | wait =>
      have e : settle spells (.set o xs) s = (.set o xs, s) := by simp [settle, h]
      rw [e] at ha
      simp only [awaits] at ha
      rw [says_wait h] at ha
      cases ha
    | refused => simp [settle, h] at hl
    | failed => simp [settle, h] at hl
    | agree c e =>
      have hfresh : 0 < c → awaits (fresh o c) = true := by
        intro hp
        obtain ⟨k, rfl⟩ : ∃ k, c = k + 1 := ⟨c - 1, by omega⟩
        simp [awaits, fresh, slots, asked, List.replicate_succ, isAsked]
      by_cases h0 : c = 0
      · simp [settle, h, h0] at hl
      by_cases hc' : c = xs.length ∧ (slots xs).all held = true
      · by_cases h1 : c = 1
        · have e' : settle spells (.set o xs) s =
              (.own { o with slot := .Landed 1 e }, checks spells (texts (slots xs)) e) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos hc', if_pos h1]
          rw [e'] at hl; exact Or.inl (hc hl)
        · have e' : settle spells (.set o xs) s =
              (.set o (xs.map letGo), checks spells (texts (slots xs)) e) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos hc', if_neg h1]
          rw [e'] at hl; exact Or.inl (hc hl)
      · by_cases hk : c = xs.length ∧ (slots xs).all landed = true ∧ (s = .landed e ∨ s = .refused)
        · exfalso
          obtain ⟨x, hx, hxh⟩ := List.any_eq_true.mp hh
          have := List.all_eq_true.mp hk.2.1 x hx
          cases x <;> simp_all [held, landed]
        · by_cases h1 : c = 1
          · cases hh' : (slots xs).head? with
            | none =>
              have e' : settle spells (.set o xs) s = (fresh o c, s) := by
                simp only [settle]; rw [h]; dsimp only
                rw [if_neg h0, if_neg hc', if_neg hk, if_pos h1, hh']
              rw [e'] at ha; simp [hfresh (by omega)] at ha
            | some x =>
              cases x with
              | Held c' d' t =>
                have e' : settle spells (.set o xs) s =
                    (.own { o with slot := .Landed 1 e }, checks spells [t] e) := by
                  simp only [settle]; rw [h]; dsimp only
                  rw [if_neg h0, if_neg hc', if_neg hk, if_pos h1, hh']
                rw [e'] at hl
                exact Or.inr ⟨t, c', d', hh', hc hl⟩
              | _ =>
                have e' : settle spells (.set o xs) s = (fresh o c, s) := by
                  simp only [settle]; rw [h]; dsimp only
                  rw [if_neg h0, if_neg hc', if_neg hk, if_pos h1, hh']
                rw [e'] at ha; simp [hfresh (by omega)] at ha
          · have e' : settle spells (.set o xs) s = (fresh o c, s) := by
              simp only [settle]; rw [h]; dsimp only
              rw [if_neg h0, if_neg hc', if_neg hk, if_neg h1]
            rw [e'] at ha; simp [hfresh (by omega)] at ha

/-- The deployment answers `a` to a subscription, sent only where it differs from what it last
sent; the device takes it into the slot of a query it heeds. -/
def Query.hear (heed : Bool) (a : Input) (q : Query) : Query :=
  if q.sent = some a then q
  else { slot := if heed then take q.slot a else q.slot, sent := some a }

def hearAll (w : Nat → Input) (i : Nat) : List Query → List Query
  | [] => []
  | q :: qs => q.hear true (w i) :: hearAll w (i + 1) qs

/-- One transition at world `w`: chunk index `i` answers `w i` and the open `w 0`; a set whose open
is sent another answer is let go for the open alone. -/
def round (w : Nat → Input) : Phase → Phase
  | .own o => .own (o.hear true (w 0))
  | .set o xs => if o.sent = some (w 0) then .set o (hearAll w 0 xs) else .own (o.hear true (w 0))

def Query.Known (q : Query) : Prop := fits q.slot q.sent = true

/-- Each slot names what the deployment last sent its query, and a set's first chunk was last
sent what its open was, or nothing yet. -/
def Known : Phase → Prop
  | .own o => o.Known
  | .set o xs => (∀ q ∈ xs, q.Known) ∧ ∀ q ∈ xs.head?, q.sent = none ∨ q.sent = o.sent

/-- A deployment answers each chunk index a chunk, a failure or one the device cannot read. -/
def Answers (w : Nat → Input) : Prop := ∀ i, w i ≠ .Joined

/-- Each query, from index `i`, names the deployment's current answer. -/
def Mirrors (w : Nat → Input) : Nat → List Query → Prop
  | _, [] => True
  | i, q :: qs => fits q.slot (some (w i)) = true ∧ q.sent = some (w i) ∧ Mirrors w (i + 1) qs

theorem fits_take {a : Input} (ha : a ≠ .Joined) (x : State) : fits (take x a) (some a) = true := by
  cases a with
  | Joined => exact absurd rfl ha
  | _ => simp [take, fits]

theorem hear_mirrors {q : Query} {a : Input} (hq : q.Known) (ha : a ≠ .Joined) :
    fits (q.hear true a).slot (some a) = true ∧ (q.hear true a).sent = some a := by
  unfold Query.hear
  by_cases h : q.sent = some a
  · rw [if_pos h]; exact ⟨h ▸ hq, h⟩
  · rw [if_neg h]; exact ⟨fits_take ha _, rfl⟩

theorem hearAll_mirrors {w : Nat → Input} (hw : Answers w) :
    ∀ (xs : List Query) (i : Nat), (∀ q ∈ xs, q.Known) → Mirrors w i (hearAll w i xs)
  | [], _, _ => trivial
  | q :: qs, i, h =>
    have hq := hear_mirrors (h q (List.mem_cons_self ..)) (hw i)
    ⟨hq.1, hq.2, hearAll_mirrors hw qs (i + 1) fun x hx => h x (List.mem_cons_of_mem _ hx)⟩

theorem Mirrors.known : ∀ {i : Nat} {xs : List Query}, Mirrors w i xs → ∀ q ∈ xs, q.Known
  | _, [], _, _, hq => absurd hq List.not_mem_nil
  | _, _ :: _, ⟨hk, hs, hr⟩, q, hq => by
    rcases List.mem_cons.mp hq with rfl | hq
    · show fits _ _ = true; rw [hs]; exact hk
    · exact Mirrors.known hr q hq

theorem hear_sent (heed : Bool) (a : Input) (q : Query) : (q.hear heed a).sent = some a := by
  unfold Query.hear; by_cases h : q.sent = some a <;> simp [h]

/-- After a transition every slot of the read names the deployment's current answer to its query,
its text included, whatever Convex left unsent. -/
theorem round_mirrors {w : Nat → Input} (hw : Answers w) {p : Phase} (hp : Known p) :
    Known (round w p) ∧
      match round w p with
      | .own o => fits o.slot (some (w 0)) = true
      | .set _ xs => Mirrors w 0 xs := by
  cases p with
  | own o =>
    have h := hear_mirrors (show o.Known from hp) (hw 0)
    refine ⟨?_, h.1⟩
    show fits _ _ = true; rw [h.2]; exact h.1
  | set o xs =>
    by_cases ho : o.sent = some (w 0)
    · have e : round w (.set o xs) = .set o (hearAll w 0 xs) := by simp [round, ho]
      rw [e]
      have hm := hearAll_mirrors hw xs 0 hp.1
      refine ⟨⟨hm.known, ?_⟩, hm⟩
      intro q hq
      cases xs with
      | nil => simp [hearAll] at hq
      | cons x rest =>
        simp only [hearAll, List.head?_cons, Option.mem_def, Option.some.injEq] at hq
        subst hq
        exact Or.inr ((hear_sent _ _ _).trans ho.symm)
    · have e : round w (.set o xs) = .own (o.hear true (w 0)) := by simp [round, ho]
      have hf : fits (o.hear true (w 0)).slot (some (w 0)) = true ∧
          (o.hear true (w 0)).sent = some (w 0) := by
        unfold Query.hear; rw [if_neg ho]; exact ⟨fits_take (hw 0) _, rfl⟩
      rw [e]
      refine ⟨?_, hf.1⟩
      show fits _ _ = true; rw [hf.2]; exact hf.1

theorem fits_landed {x : State} {a : Option Input} (h : fits x a = true)
    (hn : named x = some (c, d)) : fits (.Landed c d) a = true := by
  cases x <;> cases a <;> simp_all [named, fits]
  all_goals (rename_i i; cases i <;> simp_all [fits])

theorem fits_letGo (x : State) (a : Option Input) (h : fits x a = true) :
    fits (take x .Joined) a = true := by
  cases x <;> cases a <;> simp_all [take, fits]
  all_goals (rename_i i; cases i <;> simp_all [fits])

theorem fresh_known (o : Query) (c : Nat) : Known (fresh o c) := by
  refine ⟨fun q hq => ?_, fun q hq => ?_⟩
  · simp only [asked, List.mem_replicate] at hq; rw [hq.2]; rfl
  · cases c with
    | zero => simp [asked] at hq
    | succ k =>
      simp only [asked, List.replicate_succ, List.head?_cons, Option.mem_def,
        Option.some.injEq] at hq
      exact Or.inl (by rw [← hq])

/-- Where a set's first chunk is named, its open was last sent what that chunk was. -/
theorem opened_fits {o q : Query} {xs : List Query} (hk : Known (.set o (q :: xs)))
    (h : named q.slot = some (c, d)) : fits (.Landed c d) o.sent = true := by
  have hq : fits q.slot q.sent = true := hk.1 q (List.mem_cons_self ..)
  rcases hk.2 q rfl with hn | ho
  · rw [hn] at hq; cases hs : q.slot <;> simp_all [fits, named]
  · rw [← ho]; exact fits_landed hq h

theorem settle_known (spells : List Nat → Nat → Bool) {p : Phase} (hp : Known p) (s : Shown) :
    Known (settle spells p s).1 := by
  cases p with
  | own o =>
    cases h : says [o.slot] with
    | wait => simpa [settle, h] using hp
    | refused => simpa [settle, h] using hp
    | failed => simpa [settle, h] using hp
    | agree c d =>
      have hn := (says_agree h).2 o.slot (List.mem_singleton_self _)
      by_cases h0 : c = 0
      · simpa [settle, h, h0] using hp
      by_cases h1 : c = 1
      · subst h1
        rcases named_cases hn with ⟨t, ht⟩ | ht
        · have e : settle spells (.own o) s =
              (.own { o with slot := .Landed 1 d }, checks spells [t] d) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos rfl, ht]
          rw [e]; exact fits_landed (show fits o.slot o.sent = true from hp) hn
        · by_cases hs : s = .landed d ∨ s = .refused
          · have e : settle spells (.own o) s = (.own o, s) := by
              simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos rfl, ht]
              simp only [if_pos hs]
            rw [e]; exact hp
          · have e : settle spells (.own o) s = (fresh o 1, s) := by
              simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos rfl, ht]
              simp only [if_neg hs]
            rw [e]; exact fresh_known o 1
      · have e : settle spells (.own o) s = (fresh o c, s) := by
          simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_neg h1]
        rw [e]; exact fresh_known o c
  | set o xs =>
    cases h : says (slots xs) with
    | wait => simpa [settle, h] using hp
    | refused => simpa [settle, h] using hp
    | failed => simpa [settle, h] using hp
    | agree c d =>
      have hall := (says_agree h).2
      have hown : xs ≠ [] → Known (.own { o with slot := .Landed c d }) := by
        intro hne
        cases xs with
        | nil => exact absurd rfl hne
        | cons x rest =>
          exact opened_fits hp (hall x.slot (List.mem_cons_self ..))
      have hne : c ≠ 0 → xs ≠ [] := by
        intro h0 hx; subst hx; simp [slots, says] at h
      by_cases h0 : c = 0
      · simpa [settle, h, h0] using hp
      by_cases hc : c = xs.length ∧ (slots xs).all held = true
      · by_cases h1 : c = 1
        · have e : settle spells (.set o xs) s =
              (.own { o with slot := .Landed 1 d }, checks spells (texts (slots xs)) d) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos hc, if_pos h1]
          rw [e]; exact h1 ▸ hown (hne h0)
        · have e : settle spells (.set o xs) s =
              (.set o (xs.map letGo), checks spells (texts (slots xs)) d) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_pos hc, if_neg h1]
          rw [e]
          refine ⟨fun q hq => ?_, fun q hq => ?_⟩
          · obtain ⟨x, hx, rfl⟩ := List.mem_map.mp hq
            exact fits_letGo _ _ (hp.1 x hx)
          · cases xs with
            | nil => simp at hq
            | cons x rest =>
              simp only [List.map_cons, List.head?_cons, Option.mem_def, Option.some.injEq] at hq
              subst hq
              exact hp.2 x rfl
      · by_cases hk : c = xs.length ∧ (slots xs).all landed = true ∧ (s = .landed d ∨ s = .refused)
        · have e : settle spells (.set o xs) s = (.set o xs, s) := by
            simp only [settle]; rw [h]; dsimp only; rw [if_neg h0, if_neg hc, if_pos hk]
          rw [e]; exact hp
        · by_cases h1 : c = 1
          · cases hh : (slots xs).head? with
            | none =>
              have e : settle spells (.set o xs) s = (fresh o c, s) := by
                simp only [settle]; rw [h]; dsimp only
                rw [if_neg h0, if_neg hc, if_neg hk, if_pos h1, hh]
              rw [e]; exact fresh_known o c
            | some x =>
              cases x with
              | Held c' d' t =>
                have e : settle spells (.set o xs) s =
                    (.own { o with slot := .Landed 1 d }, checks spells [t] d) := by
                  simp only [settle]; rw [h]; dsimp only
                  rw [if_neg h0, if_neg hc, if_neg hk, if_pos h1, hh]
                rw [e]; exact h1 ▸ hown (hne h0)
              | _ =>
                have e : settle spells (.set o xs) s = (fresh o c, s) := by
                  simp only [settle]; rw [h]; dsimp only
                  rw [if_neg h0, if_neg hc, if_neg hk, if_pos h1, hh]
                rw [e]; exact fresh_known o c
          · have e : settle spells (.set o xs) s = (fresh o c, s) := by
              simp only [settle]; rw [h]; dsimp only
              rw [if_neg h0, if_neg hc, if_neg hk, if_neg h1]
            rw [e]; exact fresh_known o c

/-- Slots a set's first answers leave: none asked, each held unless bad or failed. -/
def Answered (xs : List Query) : Prop :=
  ∀ q ∈ xs, isAsked q.slot = false ∧ (isBad q.slot = false → isFailed q.slot = false →
    held q.slot = true)

theorem hearAll_asked {w : Nat → Input} (hw : Answers w) : ∀ (n i : Nat),
    Answered (hearAll w i (asked n)) ∧ (hearAll w i (asked n)).length = n ∧
      ∀ q ∈ (hearAll w i (asked n)).head?, q.slot = take .Asked (w i)
  | 0, _ => ⟨by simp [Answered, asked, hearAll], by simp [asked, hearAll], by simp [asked, hearAll]⟩
  | n + 1, i => by
    have r := hearAll_asked hw n (i + 1)
    have hq : (Query.hear true (w i) ⟨.Asked, none⟩).slot = take .Asked (w i) := by
      simp [Query.hear]
    simp only [asked, List.replicate_succ, hearAll] at r ⊢
    refine ⟨?_, by simp [r.2.1], by simp [hq]⟩
    intro q hm
    rcases List.mem_cons.mp hm with rfl | hm
    · rw [hq]
      have ha := hw i
      cases hwi : w i with
      | Joined => exact absurd hwi ha
      | _ => simp [take, isAsked, isBad, isFailed, held]
    · exact r.1 q hm

/-- A fresh set, answered at the world its open was last sent, lands, fails or refuses the read
and asks for no other: its first chunk names the count it was asked at, and every text is held. -/
theorem fresh_answers (spells : List Nat → Nat → Bool) {w : Nat → Input} (hw : Answers w)
    (h0 : w 0 = .Chunk n d t) (hn : 0 < n) (o : Query) (ho : o.sent = some (w 0)) (s : Shown) :
    awaits (settle spells (round w (fresh o n)) s).1 = false := by
  obtain ⟨ha, hl, hh⟩ := hearAll_asked hw n 0
  have hr : round w (fresh o n) = .set o (hearAll w 0 (asked n)) := by simp [round, fresh, ho]
  rw [hr]
  generalize hearAll w 0 (asked n) = xs at ha hl hh
  generalize o = o'
  have hask : (slots xs).any isAsked = false := by
    simp only [slots, List.any_map, List.any_eq_false, Function.comp_def]
    intro q hq; simp [(ha q hq).1]
  cases h : says (slots xs) with
  | wait => exact absurd (says_wait h) (by simp [hask])
  | refused => simp [settle, h, awaits, hask]
  | failed => simp [settle, h, awaits, hask]
  | agree c d' =>
    obtain ⟨hf, hall⟩ := says_agree h
    cases xs with
    | nil => simp at hl; omega
    | cons x rest =>
      have hx : x.slot = .Held n d t := by rw [hh x rfl, h0]; rfl
      have hnd : named x.slot = some (c, d') := hall x.slot (List.mem_cons_self ..)
      rw [hx] at hnd
      simp only [named, Option.some.injEq, Prod.mk.injEq] at hnd
      obtain ⟨rfl, rfl⟩ := hnd
      have hb : (slots (x :: rest)).any isBad = false := by
        unfold says at h; split at h; · cases h
        split at h; · cases h
        rename_i hb; simpa using hb
      have hheld : (slots (x :: rest)).all held = true := by
        simp only [slots, List.all_map, List.all_eq_true, Function.comp_def]
        intro q hq
        simp only [slots, List.any_map, List.any_eq_false, Function.comp_def] at hb hf
        exact (ha q hq).2 (by simpa using hb q hq) (by simpa using hf q hq)
      have hc : n = (x :: rest).length ∧ (slots (x :: rest)).all held = true := ⟨hl.symm, hheld⟩
      have h0' : n ≠ 0 := by omega
      by_cases h1 : n = 1
      · have e : settle spells (.set o' (x :: rest)) s =
            (.own { o' with slot := .Landed 1 d }, checks spells (texts (slots (x :: rest))) d) := by
          simp only [settle]; rw [h]; dsimp only; rw [if_neg h0', if_pos hc, if_pos h1]
        rw [e]; rfl
      · have e : settle spells (.set o' (x :: rest)) s =
            (.set o' ((x :: rest).map letGo), checks spells (texts (slots (x :: rest))) d) := by
          simp only [settle]; rw [h]; dsimp only; rw [if_neg h0', if_pos hc, if_neg h1]
        rw [e]
        have hj : ∀ y, isAsked (take y .Joined) = isAsked y := by intro y; cases y <;> rfl
        simp only [awaits, slots, List.map_map, List.any_map, Function.comp_def, letGo, hj]
        simpa [slots, List.any_map, Function.comp_def] using hask

/-! The sequences the reviews named, run from a fresh read; a text spells its digest when the
texts sum to it. -/

def sums (ts : List Nat) (d : Nat) : Bool := ts.foldl (· + ·) 0 == d

def world (w : List Input) : Nat → Input := fun i => w.getD i .Malformed

def step (ps : Phase × Shown) (w : List Input) : Phase × Shown :=
  settle sums (round (world w) ps.1) ps.2

def run (ws : List (List Input)) : Phase × Shown :=
  ws.foldl step (.own ⟨.Asked, none⟩, .blank)

/-- Two chunks land; chunk 1 fails; it recovers as chunk 0 turns unreadable, which the open is
sent too, so the read is its open again; read again, the open asks a fresh set, which lands. -/
example : (run [[.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 7 4],
    [.Chunk 2 7 3, .Fail], [.Malformed, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 7 4],
    [.Chunk 2 7 3, .Chunk 2 7 4]]).2 = .landed 7 := by decide

/-- Both chunks fail; chunk 1 alone recovers naming one chunk; then chunk 0 does, and the read
lands it alone. -/
example : run [[.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 7 4], [.Fail, .Fail],
    [.Fail, .Chunk 1 8 0], [.Chunk 1 8 8, .Chunk 1 8 0]] =
      (.own ⟨.Landed 1 8, some (.Chunk 1 8 8)⟩, .landed 8) := by decide

/-- After two chunks landed and let their text go, chunk 1 fails and recovers to the value it had:
only it is sent again, so the read asks one fresh set, which lands. -/
example : (run [[.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 7 4],
    [.Chunk 2 7 3, .Fail], [.Chunk 2 7 3, .Chunk 2 7 4]]).1 matches
      .set _ [⟨.Asked, none⟩, ⟨.Asked, none⟩] := by decide

example : (run [[.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 7 4],
    [.Chunk 2 7 3, .Fail], [.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 7 4]]).2 =
      .landed 7 := by decide

/-- A landed set whose open is sent a new answer, a new evaluation, lands nothing its old set
answers beside it: the read keeps its answer and asks a fresh set. -/
example : run [[.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 7 4],
    [.Chunk 2 9 3, .Chunk 2 9 5]] matches (.set _ [⟨.Asked, none⟩, ⟨.Asked, none⟩], .landed 7) := by
  decide

/-- A landed chunk's text changes under the same digest: Convex sends it, and the read refuses. -/
example : (run [[.Chunk 1 7 7], [.Chunk 1 7 5]]).2 = .refused := by decide

/-- Of a landed set, chunk 1's text changes under the same digest: the read asks the whole set
once and refuses it. -/
example : (run [[.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 7 4],
    [.Chunk 2 7 3, .Chunk 2 7 5], [.Chunk 2 7 3, .Chunk 2 7 5]]).2 = .refused := by decide

/-- Chunks naming two digests, or two counts, refuse the read even beside a failed chunk; its next
agreeing answer, a new one of the open, asks a fresh set, which lands. -/
example : (run [[.Chunk 3 7 1, .Chunk 3 7 2, .Chunk 3 7 4],
    [.Chunk 3 7 1, .Chunk 2 7 2, .Fail]]).2 = .refused := by decide

example : (run [[.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 8 4]]).2 = .refused := by
  decide

example : (run [[.Chunk 2 7 3, .Chunk 2 7 4], [.Chunk 2 7 3, .Chunk 2 8 4],
    [.Chunk 2 9 4, .Chunk 2 9 5], [.Chunk 2 9 4, .Chunk 2 9 5]]).2 = .landed 9 := by decide

end Embedded.Chunked
