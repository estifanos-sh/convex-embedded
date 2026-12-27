/-!
# An append keeps the bytes it signed until the log decides them

The executable model of `docs/spec/sync/keys.yaml, Ordered`: one entry a device appends to one
log, as one record through its life (LDG-2680, `Append`).

The record is `owed`, `signed` with its bytes and the tip it was signed on, `out` while a call
carries it, `refused` on that tip, or `done`. The store keeps every one of these but `out`,
which an ended session or a reopen leaves as `signed` with the same bytes.

A signature is fresh each time: a root or a `Key` signed again mints other keys, so a value the
device sealed under the first opens for no one if the log takes the first after the device dropped
it.

The deployment may take a call's copy any time after it was sent, only at the tip it was signed on,
and may refuse bytes for good. That a refusal is final for its bytes is assumed: it is what lets a
reopen sign a refused append again on the same tip.

What is proved, over every order of the events:

- The entry the log holds of this device's append is the bytes the device keeps, unless the device
  has it `done` (`log_kept`).
- The log holds it at most once (`log_once`).
- Unanswered bytes stand while their tip does: they change to nothing else, and are owed again only
  once a read found the log past the tip without them (`bytes_stand`).

A reopen that keeps no bytes breaks the first (`forgot`).
-/

namespace Embedded.Appending

inductive Append where
  | owed
  | signed (bytes on : Nat)
  | out (bytes on : Nat)
  | refused (on : Nat)
  | done
deriving DecidableEq, Repr

structure State where
  /-- The deployment's log: `some b` this device's entry of bytes `b`, `none` another's. -/
  log : List (Option Nat)
  /-- The length of the log the device has verified, its tip. -/
  seen : Nat
  append : Append
  /-- Every call sent, its bytes and the tip they were signed on. -/
  wire : List (Nat × Nat)
  /-- Bytes the deployment refused for good. -/
  dead : List Nat
  /-- The next signature's bytes. -/
  next : Nat
deriving DecidableEq, Repr

def start : State := ⟨[], 0, .owed, [], [], 0⟩

inductive Event where
  | other
  | read
  | sign
  | send
  | deliver (bytes on : Nat)
  | kill (bytes : Nat)
  | ordered
  | refused
  | ended
  | opened
deriving DecidableEq, Repr

/-- What a read of the whole log makes of the record. -/
def reread (log : List (Option Nat)) : Append → Append
  | .signed b t =>
    if some b ∈ log then .done else if t < log.length then .owed else .signed b t
  | .out b t => if some b ∈ log then .done else .out b t
  | .refused t => if t < log.length then .owed else .refused t
  | .owed => .owed
  | .done => .done

def step (s : State) : Event → State
  | .other => { s with log := s.log ++ [none] }
  | .read => { s with seen := s.log.length, append := reread s.log s.append }
  | .sign =>
    match s.append with
    | .owed => { s with append := .signed s.next s.seen, next := s.next + 1 }
    | _ => s
  | .send =>
    match s.append with
    | .signed b t =>
      if t = s.seen then { s with append := .out b t, wire := (b, t) :: s.wire } else s
    | _ => s
  | .deliver b t =>
    if (b, t) ∈ s.wire ∧ t = s.log.length ∧ b ∉ s.dead then { s with log := s.log ++ [some b] }
    else s
  | .kill b => if some b ∈ s.log then s else { s with dead := b :: s.dead }
  | .ordered =>
    match s.append with
    | .out b _ => if some b ∈ s.log then { s with append := .done } else s
    | _ => s
  | .refused =>
    match s.append with
    | .out b t => if b ∈ s.dead then { s with append := .refused t } else s
    | _ => s
  | .ended =>
    match s.append with
    | .out b t => { s with append := .signed b t }
    | _ => s
  | .opened =>
    match s.append with
    | .out b t => { s with append := .signed b t }
    | .refused _ => { s with append := .owed }
    | _ => s

def run (s : State) (es : List Event) : State := es.foldl step s

/-- The record holds bytes `b` signed on `t`, unanswered. -/
def On (a : Append) (b t : Nat) : Prop := a = .signed b t ∨ a = .out b t

theorem on_signed {b t b' t' : Nat} : On (.signed b t) b' t' ↔ b = b' ∧ t = t' := by simp [On]

theorem on_out {b t b' t' : Nat} : On (.out b t) b' t' ↔ b = b' ∧ t = t' := by simp [On]

theorem on_owed {b t : Nat} : ¬On .owed b t := by simp [On]

theorem on_done {b t : Nat} : ¬On .done b t := by simp [On]

theorem on_refused {u b t : Nat} : ¬On (.refused u) b t := by simp [On]

structure Inv (s : State) : Prop where
  seen : s.seen ≤ s.log.length
  signed : ∀ b t, On s.append b t → t ≤ s.seen ∧ b < s.next
  sent : ∀ b t, (b, t) ∈ s.wire → t ≤ s.log.length ∧ b < s.next
  /-- A call that can still land carries the bytes the record holds. -/
  live : ∀ b, (b, s.log.length) ∈ s.wire → b ∉ s.dead → On s.append b s.log.length
  gone : ∀ b, b ∈ s.dead → some b ∉ s.log
  kept : ∀ b, some b ∈ s.log →
    b < s.next ∧ (s.append = .done ∨ ∃ t, On s.append b t ∧ t < s.log.length)
  once : (s.log.filterMap id).length ≤ 1

theorem start_inv : Inv start := by
  constructor <;> simp [start, On]

/-- A call that can still land finds no entry of this device's in the log. -/
theorem unlanded {s : State} (i : Inv s) {b : Nat} (on : On s.append b s.log.length) :
    ∀ c, some c ∉ s.log := by
  intro c held
  rcases (i.kept c held).2 with done | ⟨t, other, below⟩
  · exact on_done (done ▸ on)
  · rcases on with h | h <;> rcases other with g | g <;> rw [h] at g <;> cases g <;> omega

theorem step_inv (s : State) (e : Event) (i : Inv s) : Inv (step s e) := by
  cases e with
  | other =>
    refine ⟨?_, i.signed, ?_, ?_, ?_, ?_, ?_⟩
    · have := i.seen; simp [step]; omega
    · intro b t h; have := i.sent b t h; simp [step] at *; omega
    · intro b h _
      have h : (b, s.log.length + 1) ∈ s.wire := by simpa [step] using h
      have := (i.sent b _ h).1; omega
    · intro b h held
      exact i.gone b h (by simpa [step] using held)
    · intro b held
      have held : some b ∈ s.log := by simpa [step] using held
      refine ⟨(i.kept b held).1, (i.kept b held).2.imp id ?_⟩
      rintro ⟨t, on, below⟩
      exact ⟨t, on, by simp [step]; omega⟩
    · simpa [step, List.filterMap_append] using i.once
  | read =>
    have same : ∀ b t, On (reread s.log s.append) b t → On s.append b t := by
      intro b t h
      cases a : s.append <;> rw [a] at h <;> simp only [reread] at h
      all_goals (repeat' split at h) <;> first
        | exact h
        | exact absurd h on_owed
        | exact absurd h on_done
        | exact absurd h on_refused
    refine ⟨by simp [step], ?_, i.sent, ?_, i.gone, ?_, i.once⟩
    · intro b t h
      have := i.signed b t (same b t h)
      have := i.seen
      simp only [step]; omega
    · intro b h alive
      have on := i.live b h alive
      have fresh := unlanded i on b
      show On (reread s.log s.append) b s.log.length
      rcases on with a | a <;> rw [a] <;> simp [reread, fresh, On]
    · intro b held
      refine ⟨(i.kept b held).1, ?_⟩
      show reread s.log s.append = .done ∨ _
      rcases (i.kept b held).2 with done | ⟨t, on, _⟩
      · exact .inl (by rw [done]; rfl)
      · have : some b ∈ s.log := held
        exact .inl (by rcases on with a | a <;> rw [a] <;> simp [reread, this])
  | sign =>
    cases a : s.append with
    | owed =>
      have e : step s .sign = { s with append := .signed s.next s.seen, next := s.next + 1 } := by
        simp [step, a]
      rw [e]
      refine ⟨i.seen, ?_, ?_, ?_, i.gone, ?_, i.once⟩
      · intro b t h
        obtain ⟨rfl, rfl⟩ := on_signed.mp h
        exact ⟨Nat.le_refl _, Nat.lt_succ_self _⟩
      · intro b t h
        have := i.sent b t h
        exact ⟨this.1, Nat.lt_succ_of_lt this.2⟩
      · intro b h alive
        exact absurd (a ▸ i.live b h alive) on_owed
      · intro b held
        rcases (i.kept b held).2 with done | ⟨t, on, _⟩
        · rw [a] at done; cases done
        · exact absurd (a ▸ on) on_owed
    | _ => simpa [step, a] using i
  | send =>
    cases a : s.append with
    | signed b t =>
      by_cases tip : t = s.seen
      · have e : step s .send = { s with append := .out b t, wire := (b, t) :: s.wire } := by
          simp [step, a, tip]
        rw [e]
        have held := i.signed b t (a ▸ on_signed.mpr ⟨rfl, rfl⟩)
        have to : ∀ c u, On (.out b t) c u ↔ On s.append c u := by
          intro c u; rw [a, on_out, on_signed]
        refine ⟨i.seen, fun c u h => i.signed c u ((to c u).mp h), ?_, ?_, i.gone, ?_, i.once⟩
        · intro c u h
          rcases List.mem_cons.mp h with h | h
          · cases h
            exact ⟨Nat.le_trans held.1 i.seen, held.2⟩
          · exact i.sent c u h
        · intro c h alive
          rcases List.mem_cons.mp h with h | h
          · injection h with h₁ h₂
            exact on_out.mpr ⟨h₁.symm, h₂.symm⟩
          · exact (to _ _).mpr (i.live c h alive)
        · intro c h
          refine ⟨(i.kept c h).1, (i.kept c h).2.imp ?_ ?_⟩
          · intro done; rw [a] at done; cases done
          · rintro ⟨u, on, below⟩
            exact ⟨u, (to _ _).mpr on, below⟩
      · simpa [step, a, tip] using i
    | _ => simpa [step, a] using i
  | deliver b t =>
    by_cases ok : (b, t) ∈ s.wire ∧ t = s.log.length ∧ b ∉ s.dead
    · have e : step s (.deliver b t) = { s with log := s.log ++ [some b] } := by
        simp only [step]; rw [ite_eq_left ok]
      rw [e]
      obtain ⟨sent, tip, alive⟩ := ok
      subst tip
      have on := i.live b sent alive
      have fresh := unlanded i on
      refine ⟨?_, i.signed, ?_, ?_, ?_, ?_, ?_⟩
      · have := i.seen; simp; omega
      · intro c u h; have := i.sent c u h; simp; omega
      · intro c h _
        have h : (c, s.log.length + 1) ∈ s.wire := by simpa using h
        have := (i.sent c _ h).1; omega
      · intro c h held
        rcases List.mem_append.mp held with held | held
        · exact i.gone c h held
        · have : c = b := by simpa using held
          exact alive (this ▸ h)
      · intro c held
        have : c = b := by
          rcases List.mem_append.mp held with held | held
          · exact absurd held (fresh c)
          · simpa using held
        subst this
        refine ⟨(i.signed _ _ on).2, .inr ⟨_, on, by simp⟩⟩
      · have none : s.log.filterMap id = [] := by
          rw [List.filterMap_eq_nil_iff]
          intro x h
          cases x with
          | none => rfl
          | some c => exact absurd h (fresh c)
        simp [List.filterMap_append, none]
    · simpa [step, ok] using i
  | kill b =>
    by_cases held : some b ∈ s.log
    · simpa [step, held] using i
    · have e : step s (.kill b) = { s with dead := b :: s.dead } := by simp [step, held]
      rw [e]
      refine ⟨i.seen, i.signed, i.sent, ?_, ?_, i.kept, i.once⟩
      · intro c h alive
        exact i.live c h (fun d => alive (List.mem_cons_of_mem _ d))
      · intro c h
        rcases List.mem_cons.mp h with rfl | h
        · exact held
        · exact i.gone c h
  | ordered =>
    cases a : s.append with
    | out b t =>
      by_cases held : some b ∈ s.log
      · have e : step s .ordered = { s with append := .done } := by simp [step, a, held]
        rw [e]
        refine ⟨i.seen, fun _ _ h => absurd h on_done, i.sent, ?_, i.gone, ?_, i.once⟩
        · intro c h alive
          exact absurd held (unlanded i (i.live c h alive) b)
        · intro c h
          exact ⟨(i.kept c h).1, .inl rfl⟩
      · simpa [step, a, held] using i
    | _ => simpa [step, a] using i
  | refused =>
    cases a : s.append with
    | out b t =>
      by_cases dead : b ∈ s.dead
      · have e : step s .refused = { s with append := .refused t } := by simp [step, a, dead]
        rw [e]
        refine ⟨i.seen, fun _ _ h => absurd h on_refused, i.sent, ?_, i.gone, ?_, i.once⟩
        · intro c h alive
          have on := i.live c h alive
          rw [a, on_out] at on
          exact absurd (on.1 ▸ dead) alive
        · intro c h
          rcases (i.kept c h).2 with done | ⟨u, on, _⟩
          · rw [a] at done; cases done
          · rw [a, on_out] at on
            exact absurd h (i.gone c (on.1 ▸ dead))
      · simpa [step, a, dead] using i
    | _ => simpa [step, a] using i
  | ended =>
    cases a : s.append with
    | out b t =>
      have e : step s .ended = { s with append := .signed b t } := by simp [step, a]
      rw [e]
      have to : ∀ c u, On (.signed b t) c u ↔ On s.append c u := by
        intro c u; rw [a, on_out, on_signed]
      refine ⟨i.seen, fun c u h => i.signed c u ((to c u).mp h), i.sent,
        fun c h alive => (to _ _).mpr (i.live c h alive), i.gone, ?_, i.once⟩
      intro c h
      refine ⟨(i.kept c h).1, (i.kept c h).2.imp ?_ ?_⟩
      · intro done; rw [a] at done; cases done
      · rintro ⟨u, on, below⟩
        exact ⟨u, (to _ _).mpr on, below⟩
    | _ => simpa [step, a] using i
  | opened =>
    cases a : s.append with
    | out b t =>
      have e : step s .opened = { s with append := .signed b t } := by simp [step, a]
      rw [e]
      have to : ∀ c u, On (.signed b t) c u ↔ On s.append c u := by
        intro c u; rw [a, on_out, on_signed]
      refine ⟨i.seen, fun c u h => i.signed c u ((to c u).mp h), i.sent,
        fun c h alive => (to _ _).mpr (i.live c h alive), i.gone, ?_, i.once⟩
      intro c h
      refine ⟨(i.kept c h).1, (i.kept c h).2.imp ?_ ?_⟩
      · intro done; rw [a] at done; cases done
      · rintro ⟨u, on, below⟩
        exact ⟨u, (to _ _).mpr on, below⟩
    | refused t =>
      have e : step s .opened = { s with append := .owed } := by simp [step, a]
      rw [e]
      refine ⟨i.seen, fun _ _ h => absurd h on_owed, i.sent, ?_, i.gone, ?_, i.once⟩
      · intro c h alive
        exact absurd (a ▸ i.live c h alive) on_refused
      · intro c h
        rcases (i.kept c h).2 with done | ⟨u, on, _⟩
        · rw [a] at done; cases done
        · exact absurd (a ▸ on) on_refused
    | _ => simpa [step, a] using i

theorem run_inv (es : List Event) (s : State) (i : Inv s) : Inv (run s es) := by
  induction es generalizing s with
  | nil => exact i
  | cons e es ih => exact ih _ (step_inv s e i)

/-- **The log holds the bytes the device keeps.** -/
theorem log_kept (es : List Event) (b : Nat) (held : some b ∈ (run start es).log) :
    (run start es).append = .done ∨ ∃ t, On (run start es).append b t :=
  ((run_inv es start start_inv).kept b held).2.imp id fun ⟨t, on, _⟩ => ⟨t, on⟩

/-- **The log holds the append once.** -/
theorem log_once (es : List Event) : ((run start es).log.filterMap id).length ≤ 1 :=
  (run_inv es start start_inv).once

/-- **Unanswered bytes stand while their tip does.** -/
theorem bytes_stand (s : State) (e : Event) (b t : Nat) (on : On s.append b t) :
    On (step s e).append b t ∨ (step s e).append = .done ∨ (step s e).append = .refused t ∨
      ((step s e).append = .owed ∧ t < s.log.length ∧ some b ∉ s.log) := by
  rcases on with a | a <;> cases e <;> simp only [step, a] <;>
    (try (by_cases held : some b ∈ s.log)) <;>
    (try (by_cases past : t < s.log.length)) <;>
    (repeat' split) <;> simp_all [reread, On]

/-- A reopen that keeps no bytes: the record is owed again. -/
def forget (s : State) : State := { s with append := .owed }

/-- **Forgotten bytes.** The first call lands after the device signed again on the same tip: the
log holds bytes the device dropped. -/
theorem forgot :
    let s := run (forget (run start [.sign, .send])) [.sign, .send, .deliver 0 0]
    some 0 ∈ s.log ∧ s.append = .out 1 0 := by
  decide

end Embedded.Appending
