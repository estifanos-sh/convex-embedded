/-! docs/spec/patterns.yaml, Subject -/

namespace Embedded.Order

structure Line where
  socket : List Nat := []
  queue : List Nat := []
  kernel : List Nat := []
  moved : Bool := false
  next : Nat := 0
  deriving DecidableEq, Repr

structure Shape where
  flush : Bool
  ordered : Bool

def design : Shape := ⟨true, true⟩

inductive Event
  | make
  | hand
  | change
  | drop
  | pop
  deriving DecidableEq, Repr

def ins (x : Nat) : List Nat → List Nat
  | [] => [x]
  | y :: ys => if x ≤ y then x :: y :: ys else y :: ins x ys

def sort : List Nat → List Nat
  | [] => []
  | x :: xs => ins x (sort xs)

def rejoin (sh : Shape) (back kernel : List Nat) : List Nat :=
  if sh.ordered then sort (back ++ kernel) else back ++ kernel

def step (sh : Shape) (l : Line) : Event → Line × Option Nat
  | .make => ({ l with kernel := l.kernel ++ [l.next], next := l.next + 1 }, none)
  | .hand => ({ l with queue := l.queue ++ l.kernel, kernel := [] }, none)
  | .change => ({ l with moved := !l.queue.isEmpty }, none)
  | .drop =>
      ({ l with socket := [], kernel := rejoin sh l.socket l.kernel, moved := !l.queue.isEmpty }, none)
  | .pop =>
      match l.queue with
      | [] => (l, none)
      | x :: later =>
          if l.moved then
            if sh.flush then
              ({ l with queue := [], kernel := rejoin sh (x :: later) l.kernel, moved := false }, none)
            else

              ({ l with queue := later, kernel := rejoin sh [x] l.kernel, moved := false }, none)
          else ({ l with queue := later, socket := l.socket ++ [x] }, some x)

def run (sh : Shape) (l : Line) : List Event → Line × List Nat
  | [] => (l, [])
  | e :: es =>
      let next := step sh l e
      let later := run sh next.1 es
      (later.1, (match next.2 with | some x => [x] | none => []) ++ later.2)

example : (run ⟨false, true⟩ {} [.make, .make, .hand, .change, .pop, .pop, .hand, .pop]).2 = [1, 0] := by
  decide
example : (run design {} [.make, .make, .hand, .change, .pop, .pop, .hand, .pop, .pop]).2 = [0, 1] := by
  decide

example : (run ⟨true, false⟩ {} [.make, .hand, .pop, .make, .hand, .drop, .pop, .hand, .pop, .pop]).2 =
    [0, 1, 0] := by decide
example : (run design {} [.make, .hand, .pop, .make, .hand, .drop, .pop, .hand, .pop, .pop]).2 =
    [0, 0, 1] := by decide

theorem mem_ins (a x : Nat) (l : List Nat) : a ∈ ins x l ↔ a = x ∨ a ∈ l := by
  induction l with
  | nil => simp [ins]
  | cons y ys ih =>
      unfold ins
      split
      · simp
      · simp only [List.mem_cons, ih]
        constructor
        · rintro (h | h | h)
          · exact Or.inr (Or.inl h)
          · exact Or.inl h
          · exact Or.inr (Or.inr h)
        · rintro (h | h | h)
          · exact Or.inr (Or.inl h)
          · exact Or.inl h
          · exact Or.inr (Or.inr h)

theorem mem_sort (a : Nat) (l : List Nat) : a ∈ sort l ↔ a ∈ l := by
  induction l with
  | nil => simp [sort]
  | cons x xs ih => simp [sort, mem_ins, ih]

theorem ins_sorted (x : Nat) (l : List Nat) (h : l.Pairwise (· ≤ ·)) : (ins x l).Pairwise (· ≤ ·) := by
  induction l with
  | nil => simp [ins]
  | cons y ys ih =>
      unfold ins
      rw [List.pairwise_cons] at h
      split
      · next hxy =>
          rw [List.pairwise_cons, List.pairwise_cons]
          refine ⟨?_, h.1, h.2⟩
          intro a ha
          rcases List.mem_cons.mp ha with rfl | ha
          · exact hxy
          · exact Nat.le_trans hxy (h.1 a ha)
      · next hxy =>
          rw [List.pairwise_cons]
          refine ⟨?_, ih h.2⟩
          intro a ha
          rcases (mem_ins a x ys).mp ha with rfl | ha
          · omega
          · exact h.1 a ha

theorem sort_sorted (l : List Nat) : (sort l).Pairwise (· ≤ ·) := by
  induction l with
  | nil => simp [sort]
  | cons x xs ih => exact ins_sorted x _ ih

structure Fair (l : Line) : Prop where
  below : ∀ x ∈ l.socket, ∀ y ∈ l.queue ++ l.kernel, x ≤ y
  line : l.moved = false → l.queue.Pairwise (· ≤ ·) ∧ ∀ x ∈ l.queue, ∀ y ∈ l.kernel, x ≤ y
  sorted : l.kernel.Pairwise (· ≤ ·)
  made : ∀ x ∈ l.socket ++ l.queue ++ l.kernel, x < l.next
  idle : l.queue = [] → l.moved = false

theorem fair_step (l : Line) (e : Event) (h : Fair l) : Fair (step design l e).1 := by
  obtain ⟨socket, queue, kernel, moved, next⟩ := l
  obtain ⟨below, line, sorted, made, idle⟩ := h
  simp only at below line sorted made idle
  cases e
  ·
    refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> simp only [step]
    · intro x hx y hy
      simp only [List.mem_append, List.mem_singleton] at hy
      rcases hy with hy | hy | rfl
      · exact below x hx y (by simp [hy])
      · exact below x hx y (by simp [hy])
      · exact Nat.le_of_lt (made x (by simp [hx]))
    · intro hm
      refine ⟨(line hm).1, ?_⟩
      intro x hx y hy
      simp only [List.mem_append, List.mem_singleton] at hy
      rcases hy with hy | rfl
      · exact (line hm).2 x hx y hy
      · exact Nat.le_of_lt (made x (by simp [hx]))
    · rw [List.pairwise_append]
      refine ⟨sorted, by simp, ?_⟩
      intro a ha b hb
      simp only [List.mem_singleton] at hb
      subst hb
      exact Nat.le_of_lt (made a (by simp [ha]))
    · intro x hx
      simp only [List.mem_append, List.mem_singleton] at hx
      rcases hx with (hx | hx) | hx | rfl
      · exact Nat.lt_succ_of_lt (made x (by simp [hx]))
      · exact Nat.lt_succ_of_lt (made x (by simp [hx]))
      · exact Nat.lt_succ_of_lt (made x (by simp [hx]))
      · exact Nat.lt_succ_self _
    · exact idle
  ·
    refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> simp only [step]
    · intro x hx y hy
      exact below x hx y (by simpa using hy)
    · intro hm
      refine ⟨?_, by simp⟩
      rw [List.pairwise_append]
      exact ⟨(line hm).1, sorted, (line hm).2⟩
    · simp
    · intro x hx
      exact made x (by simpa using hx)
    · intro hq
      simp only [List.append_eq_nil_iff] at hq
      exact idle hq.1
  ·
    refine ⟨below, ?_, sorted, made, ?_⟩ <;> simp only [step]
    · intro hm
      cases queue with
      | nil => simp
      | cons x later => simp at hm
    · intro hq
      simp [hq]
  ·
    refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> simp only [step, design, rejoin, ite_true]
    · intro x hx
      simp at hx
    · intro hm
      cases queue with
      | nil => simp
      | cons x later => simp at hm
    · exact sort_sorted _
    · intro x hx
      simp only [List.mem_append, mem_sort, List.nil_append] at hx
      rcases hx with hx | hx | hx
      · exact made x (by simp [hx])
      · exact made x (by simp [hx])
      · exact made x (by simp [hx])
    · intro hq
      simp [hq]
  ·
    cases queue with
    | nil => exact ⟨below, line, sorted, made, idle⟩
    | cons x later =>
        cases moved with
        | true =>
            refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> simp only [step, design, rejoin, ite_true]
            · intro s hs y hy
              simp only [List.nil_append, mem_sort] at hy
              exact below s hs y hy
            · intro _
              simp
            · exact sort_sorted _
            · intro y hy
              simp only [List.append_nil, List.mem_append, mem_sort] at hy
              rcases hy with hy | hy
              · exact made y (by simp [hy])
              · exact made y (by
                  simp only [List.mem_append] at hy ⊢
                  rcases hy with hy | hy
                  · exact Or.inl (Or.inr hy)
                  · exact Or.inr hy)
            · intro _
              trivial
        | false =>
            obtain ⟨hq, hk⟩ := line rfl
            rw [List.pairwise_cons] at hq
            refine ⟨?_, ?_, sorted, ?_, ?_⟩ <;> simp only [step, Bool.false_eq_true, ite_false]
            · intro s hs y hy
              simp only [List.mem_append, List.mem_singleton] at hs hy
              rcases hs with hs | rfl
              · exact below s hs y (by
                  simp only [List.mem_append, List.mem_cons]
                  rcases hy with hy | hy
                  · exact Or.inl (Or.inr hy)
                  · exact Or.inr hy)
              · rcases hy with hy | hy
                · exact hq.1 y hy
                · exact hk s (by simp) y hy
            · intro _
              exact ⟨hq.2, fun a ha y hy => hk a (by simp [ha]) y hy⟩
            · intro y hy
              apply made y
              simp only [List.mem_append, List.mem_cons] at hy ⊢
              grind
            · intro _
              trivial

theorem pop_oldest (l : Line) (e : Event) (x : Nat) (h : Fair l)
    (hw : (step design l e).2 = some x) :
    ∀ y ∈ (step design l e).1.queue ++ (step design l e).1.kernel, x ≤ y := by
  obtain ⟨socket, queue, kernel, moved, next⟩ := l
  obtain ⟨below, line, sorted, made, idle⟩ := h
  simp only at below line sorted made idle
  cases e <;> simp only [step] at hw ⊢ <;> try cases hw
  cases queue with
  | nil => simp at hw
  | cons a later =>
      cases moved with
      | true => simp [design] at hw
      | false =>
          simp only [Bool.false_eq_true, ite_false, Option.some.injEq] at hw ⊢
          subst hw
          obtain ⟨hq, hk⟩ := line rfl
          rw [List.pairwise_cons] at hq
          intro y hy
          simp only [List.mem_append] at hy
          rcases hy with hy | hy
          · exact hq.1 y hy
          · exact hk a (by simp) y hy

theorem fair_run (es : List Event) : ∀ l, Fair l → Fair (run design l es).1 := by
  induction es with
  | nil => intro l h; exact h
  | cons e es ih => intro l h; exact ih _ (fair_step l e h)

theorem fair_start : Fair {} := by
  refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> simp

end Embedded.Order
