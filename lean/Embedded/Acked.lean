/-!
# The landing a client is held to

The model of the floor below which a held field keeps no landing (runtime/kernel.yaml, Acked;
fields/held.yaml, Floored). The core holds a record for each client from the first landing it hands
it, and the client tells the core each landing it applies. A client applies none while the core has
not taken a call it made (queries/watches.yaml, Taken), so a call always names what its client
stands at, whatever order its messages arrive in. A call the core took and has not run, one that
waits for keys, holds the landing it names itself, past its client's next landing and its end.

- No landing a call names is collected before it runs (`named_kept`), and none a client may still
  name is (`applied_kept`).
- With the record alone, a call that waits while its client applies a later landing runs past its
  base (`unheld_lost`).
- Once every client applied the head and no call waits, nothing is kept (`idle_empties`).
-/

namespace Embedded.Acked

abbrev Client := Nat

/-- Landings are numbered from 1; 0 names none. -/
structure World where
  head : Nat
  /-- The highest landing collected through. -/
  cut : Nat
  applied : Client → Nat
  record : Client → Option Nat
  /-- Landings the core handed and the client has not applied. -/
  handed : Client → Nat → Prop
  /-- Calls made and not taken, by the landing each names. -/
  sent : Client → Nat → Prop
  /-- Applied landings told and not heard. -/
  told : Client → Nat → Prop
  /-- Landings named by calls taken and not run. -/
  waiting : Nat → Prop

def start : World where
  head := 0
  cut := 0
  applied _ := 0
  record _ := none
  handed _ _ := False
  sent _ _ := False
  told _ _ := False
  waiting _ := False

def put {α : Type} (f : Client → α) (c : Client) (v : α) : Client → α :=
  fun x => if x = c then v else f x

/-- `holds` says whether a waiting call holds the landing it names. -/
inductive Step (holds : Prop) (w : World) : World → Prop where
  | land : Step holds w { w with head := w.head + 1 }
  | hand (c : Client) (h : 0 < w.head) : Step holds w { w with
      record := put w.record c (some ((w.record c).getD w.head))
      handed := put w.handed c (fun n => n = w.head ∨ w.handed c n) }
  | apply (c : Client) (n : Nat) (h : w.handed c n) (up : w.applied c ≤ n)
      (taken : ∀ m, ¬ w.sent c m) : Step holds w { w with
      applied := put w.applied c n
      told := put w.told c (fun m => m = n ∨ w.told c m) }
  | make (c : Client) : Step holds w { w with
      sent := put w.sent c (fun n => n = w.applied c ∨ w.sent c n) }
  | take (c : Client) (n : Nat) (h : w.sent c n) : Step holds w { w with
      sent := put w.sent c (fun _ => False)
      record := put w.record c ((w.record c).map (max n))
      waiting := fun m => m = n ∨ w.waiting m }
  | hear (c : Client) (n : Nat) (h : w.told c n) : Step holds w { w with
      record := put w.record c ((w.record c).map (max n)) }
  | ran (keep : Nat → Prop) (h : ∀ n, keep n → w.waiting n) :
      Step holds w { w with waiting := keep }
  | leave (c : Client) : Step holds w { w with
      applied := put w.applied c 0
      record := put w.record c none
      handed := put w.handed c (fun _ => False)
      sent := put w.sent c (fun _ => False)
      told := put w.told c (fun _ => False) }
  | collect (n : Nat) (top : n ≤ w.head) (records : ∀ c r, w.record c = some r → n ≤ r)
      (calls : holds → ∀ m, w.waiting m → m ≠ 0 → n ≤ m) :
      Step holds w { w with cut := max w.cut n }

inductive Reach (holds : Prop) : World → Prop where
  | start : Reach holds start
  | step {w v : World} : Reach holds w → Step holds w v → Reach holds v

structure Safe (w : World) : Prop where
  cut_head : w.cut ≤ w.head
  record_head : ∀ c r, w.record c = some r → w.cut ≤ r ∧ r ≤ w.head
  applied_record : ∀ c, w.applied c ≠ 0 → ∃ r, w.record c = some r ∧ r ≤ w.applied c
  handed_record : ∀ c n, w.handed c n →
    0 < n ∧ n ≤ w.head ∧ ∃ r, w.record c = some r ∧ (w.applied c = 0 → r ≤ n)
  sent_applied : ∀ c n, w.sent c n → n = w.applied c
  told_applied : ∀ c n, w.told c n → n ≠ 0 ∧ n ≤ w.applied c
  applied_head : ∀ c, w.applied c ≤ w.head
  waiting_kept : ∀ n, w.waiting n → n ≠ 0 → w.cut ≤ n

theorem start_safe : Safe start := by
  constructor <;> simp [start]

private theorem put_at {α : Type} (f : Client → α) (c x : Client) (v : α) :
    put f c v x = if x = c then v else f x := rfl

theorem step_safe {w v : World} (s : Step True w v) (i : Safe w) : Safe v := by
  obtain ⟨ch, rh, ar, hr, sa, ta, ah, wk⟩ := i
  cases s with
  | land =>
    exact ⟨by simp; omega, fun c r h => ⟨(rh c r h).1, Nat.le_succ_of_le (rh c r h).2⟩, ar,
      fun c n h => ⟨(hr c n h).1, Nat.le_succ_of_le (hr c n h).2.1, (hr c n h).2.2⟩, sa, ta,
      fun c => Nat.le_succ_of_le (ah c), wk⟩
  | hand c pos =>
    refine ⟨ch, ?_, ?_, ?_, sa, ta, ah, wk⟩ <;> try dsimp only
    · intro x r h
      by_cases e : x = c
      · subst e
        cases k : w.record x with
        | none => simp [put_at, k] at h; subst h; exact ⟨ch, Nat.le_refl _⟩
        | some q => simp [put_at, k] at h; subst h; exact rh x q k
      · simp [put_at, e] at h; exact rh x r h
    · intro x h
      obtain ⟨r, k, l⟩ := ar x h
      by_cases e : x = c
      · subst e; exact ⟨r, by simp [put_at, k], l⟩
      · exact ⟨r, by simp [put_at, e, k], l⟩
    · intro x n h
      by_cases e : x = c
      · subst e
        simp only [put_at, ite_true] at h ⊢
        rcases h with h | h
        · subst h
          refine ⟨pos, Nat.le_refl _, _, rfl, fun _ => ?_⟩
          cases k : w.record x with
          | none => simp
          | some q => simpa using (rh x q k).2
        · obtain ⟨a, b, r, k, l⟩ := hr x n h
          exact ⟨a, b, r, by simp [k], l⟩
      · simp only [put_at, e, ite_false] at h ⊢; exact hr x n h
  | apply c n h up taken =>
    obtain ⟨pos, top, r, k, l⟩ := hr c n h
    have low : r ≤ n := by
      by_cases z : w.applied c = 0
      · exact l z
      · obtain ⟨q, kq, lq⟩ := ar c z
        rw [k] at kq; cases kq; omega
    refine ⟨ch, rh, ?_, ?_, ?_, ?_, ?_, wk⟩ <;> try dsimp only
    · intro x hx
      by_cases e : x = c
      · subst e; exact ⟨r, k, by simpa [put_at] using low⟩
      · simp only [put_at, e, ite_false] at hx ⊢; exact ar x hx
    · intro x m hm
      obtain ⟨a, b, q, kq, lq⟩ := hr x m hm
      refine ⟨a, b, q, kq, fun z => ?_⟩
      by_cases e : x = c
      · subst e; simp [put_at] at z; omega
      · simp only [put_at, e, ite_false] at z; exact lq z
    · intro x m hm
      by_cases e : x = c
      · subst e; exact absurd hm (taken m)
      · simp only [put_at, e, ite_false]; exact sa x m hm
    · intro x m hm
      by_cases e : x = c
      · subst e
        simp only [put_at, ite_true] at hm ⊢
        rcases hm with hm | hm
        · subst hm; omega
        · have := ta x m hm; omega
      · simp only [put_at, e, ite_false] at hm ⊢; exact ta x m hm
    · intro x
      by_cases e : x = c
      · subst e; simpa [put_at] using top
      · simp only [put_at, e, ite_false]; exact ah x
  | make c =>
    refine ⟨ch, rh, ar, hr, ?_, ta, ah, wk⟩
    intro x n h
    by_cases e : x = c
    · subst e; simp only [put_at, ite_true] at h
      exact h.elim id (sa x n)
    · simp only [put_at, e, ite_false] at h; exact sa x n h
  | take c n h =>
    have same := sa c n h
    have raised : ∀ x r, put w.record c ((w.record c).map (max n)) x = some r →
        ∃ q, w.record x = some q ∧ (r = q ∨ x = c ∧ n ≠ 0 ∧ r = max n q) := by
      intro x r hx
      by_cases e : x = c
      · subst e
        cases k : w.record x with
        | none => simp [put_at, k] at hx
        | some q =>
          simp [put_at, k] at hx
          refine ⟨q, rfl, ?_⟩
          rcases Nat.eq_zero_or_pos n with z | z
          · left; subst z; omega
          · right; exact ⟨rfl, by omega, by omega⟩
      · simp only [put_at, e, ite_false] at hx; exact ⟨r, hx, .inl rfl⟩
    have lifted : ∀ x q, w.record x = some q →
        ∃ r, put w.record c ((w.record c).map (max n)) x = some r ∧
          (r = q ∨ x = c ∧ n ≠ 0 ∧ r = max n q) := by
      intro x q k
      by_cases e : x = c
      · subst e
        refine ⟨max n q, by simp [put_at, k], ?_⟩
        rcases Nat.eq_zero_or_pos n with z | z
        · left; omega
        · right; exact ⟨rfl, by omega, rfl⟩
      · exact ⟨q, by simp [put_at, e, k], .inl rfl⟩
    have top := ah c
    refine ⟨ch, ?_, ?_, ?_, ?_, ta, ah, ?_⟩ <;> try dsimp only
    · intro x r hx
      obtain ⟨q, k, o⟩ := raised x r hx
      have := rh x q k
      rcases o with o | ⟨_, _, o⟩ <;> omega
    · intro x hx
      obtain ⟨q, k, l⟩ := ar x hx
      obtain ⟨r, kr, o⟩ := lifted x q k
      refine ⟨r, kr, ?_⟩
      rcases o with o | ⟨e, _, o⟩
      · omega
      · subst e; omega
    · intro x m hm
      obtain ⟨a, b, q, k, l⟩ := hr x m hm
      obtain ⟨r, kr, o⟩ := lifted x q k
      refine ⟨a, b, r, kr, fun z => ?_⟩
      have := l z
      rcases o with o | ⟨e, nz, _⟩
      · omega
      · subst e; omega
    · intro x m hm
      by_cases e : x = c
      · subst e; simp [put_at] at hm
      · simp only [put_at, e, ite_false] at hm; exact sa x m hm
    · intro m hm z
      rcases hm with hm | hm
      · subst hm
        obtain ⟨r, k, l⟩ := ar c (by omega)
        have := rh c r k; omega
      · exact wk m hm z
  | hear c n h =>
    have low := ta c n h
    have top := ah c
    have lifted : ∀ x q, w.record x = some q →
        ∃ r, put w.record c ((w.record c).map (max n)) x = some r ∧
          (r = q ∨ x = c ∧ r = max n q) := by
      intro x q k
      by_cases e : x = c
      · subst e; exact ⟨max n q, by simp [put_at, k], .inr ⟨rfl, rfl⟩⟩
      · exact ⟨q, by simp [put_at, e, k], .inl rfl⟩
    refine ⟨ch, ?_, ?_, ?_, sa, ta, ah, wk⟩ <;> try dsimp only
    · intro x r hx
      by_cases e : x = c
      · subst e
        cases k : w.record x with
        | none => simp [put_at, k] at hx
        | some q => simp [put_at, k] at hx; have := rh x q k; omega
      · simp only [put_at, e, ite_false] at hx; exact rh x r hx
    · intro x hx
      obtain ⟨q, k, l⟩ := ar x hx
      obtain ⟨r, kr, o⟩ := lifted x q k
      refine ⟨r, kr, ?_⟩
      rcases o with o | ⟨e, o⟩
      · omega
      · subst e; omega
    · intro x m hm
      obtain ⟨a, b, q, k, l⟩ := hr x m hm
      obtain ⟨r, kr, o⟩ := lifted x q k
      refine ⟨a, b, r, kr, fun z => ?_⟩
      have := l z
      rcases o with o | ⟨e, _⟩
      · omega
      · subst e; omega
  | ran keep h => exact ⟨ch, rh, ar, hr, sa, ta, ah, fun n k => wk n (h n k)⟩
  | leave c =>
    refine ⟨ch, ?_, ?_, ?_, ?_, ?_, ?_, wk⟩ <;> intro x <;> by_cases e : x = c <;>
      simp only [put_at, e, ite_true, ite_false]
    · simp
    · exact rh x
    · simp
    · exact ar x
    · simp
    · exact hr x
    · simp
    · exact sa x
    · simp
    · exact ta x
    · omega
    · exact ah x
  | collect n top records calls =>
    exact ⟨by simp; omega, fun c r h => ⟨by have := rh c r h; have := records c r h; simp; omega,
      (rh c r h).2⟩, ar, hr, sa, ta, ah,
      fun m h z => by have := wk m h z; have := calls trivial m h z; simp; omega⟩

theorem reach_safe {w : World} (r : Reach True w) : Safe w := by
  induction r with
  | start => exact start_safe
  | step _ s i => exact step_safe s i

/-- A call that waits finds every landing past the one it names, whenever it runs. -/
theorem named_kept {w : World} (r : Reach True w) (n : Nat) (h : w.waiting n) (z : n ≠ 0) :
    w.cut ≤ n := (reach_safe r).waiting_kept n h z

/-- So does a call its client has made and the core not taken, or may still make. -/
theorem applied_kept {w : World} (r : Reach True w) (c : Client) (z : w.applied c ≠ 0) :
    w.cut ≤ w.applied c ∧ ∀ n, w.sent c n → w.cut ≤ n := by
  have i := reach_safe r
  obtain ⟨q, k, l⟩ := i.applied_record c z
  have := i.record_head c q k
  exact ⟨by omega, fun n h => by have := i.sent_applied c n h; omega⟩

/-- Every client at the head and no call waiting, the next collection keeps nothing. -/
theorem idle_empties {w : World} (r : Reach True w)
    (all : ∀ c q, w.record c = some q → q = w.head) (none : ∀ n, ¬ w.waiting n) :
    ∃ v, Step True w v ∧ v.cut = v.head := by
  have := (reach_safe r).cut_head
  exact ⟨_, .collect w.head (Nat.le_refl _) (fun c q h => by have := all c q h; omega)
    (fun _ m h => absurd h (none m)), by simp; omega⟩

/-- A call names landing 1 and waits; its client applies landing 2, which another member wrote, and
says so; landing 1 is collected through 2, and the call runs on a base that holds landing 2. -/
theorem unheld_lost : ∃ w, Reach False w ∧ w.waiting 1 ∧ w.cut = 2 := by
  have a := Reach.start (holds := False)
  have b := a.step .land
  have c := b.step (.hand 0 (by simp [start]))
  have d := c.step (.apply 0 1 (by simp [put, start]) (by simp [start]) (by simp [start]))
  have e := d.step (.make 0)
  have f := e.step (.take 0 1 (by simp [put, start]))
  have g := f.step .land
  have h := g.step (.hand 0 (by simp))
  have i := h.step (.apply 0 2 (by simp [put, start]) (by simp [put]) (by simp [put]))
  have j := i.step (.hear 0 2 (by simp [put]))
  have k := j.step (.collect 2 (by simp [start])
    (by intro c r; by_cases e : c = 0 <;> simp [put, e, start]; omega) (by simp))
  exact ⟨_, k, by simp [start], by simp [start]⟩

end Embedded.Acked
