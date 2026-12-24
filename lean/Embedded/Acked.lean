/-!
# The landing a client is held to

The model of the floor below which a held field keeps no landing (runtime/kernel.yaml, Acked). The
core holds a record for each client that is attached, and the client tells it each landing it
applies. A client applies none while a call it made is untaken (queries/watches.yaml, Taken), from
the task in which the call read the landing it names, through its stage and its wait for a worker,
so a call always names what its client stands at. A client that comes back names the landing it
stands at, and its record opens there, or at the floor where that passed it while it was away. A
page that suspends (`suspend`) is handed nothing more and shows what it last applied, so its record
stands until it comes back or its client ends (`depart`, runtime/tabs.yaml, Carried). A
call the core took holds the landing it names until it settles, whatever joins, gates, orders or
parks it, past its client's next landing and its end, and across a reopen.

A client here is a page's or an application's, whichever id it calls under: a page that takes a new
id forgets the calls of the old one, applies what those held back, then departs and attaches.
`reopen` renames each token to what it reads (fields/base.yaml, Restart): the field as it reopened,
or, past a landing of another writer, a state no longer held, which is refused.

- A call that runs, whenever it does, finds every landing past the one it names (`named_kept`).
- A client that never departs is refused none (`present_kept`), nor is one that came back in time,
  until it departs again (`standing_stays`, `standing_kept`).
- Once every record is at the head and no call holds, nothing is kept (`idle_empties`).
- Each part is needed: a call that holds nothing (`unheld_lost`), one that lets go as it first runs
  (`parked_lost`) or as the store reopens (`reopened_lost`), a call counted untaken only once it is
  posted (`uncounted_lost`), and a client that comes back naming nothing (`unnamed_lost`).
-/

namespace Embedded.Acked

abbrev Client := Nat

/-- How long a call taken holds the landing it names. -/
inductive Hold where
  | never
  | run
  | open
  | settled
  deriving DecidableEq

structure Rules where
  /-- A call is untaken from the task that reads the landing it names. -/
  counts : Prop
  /-- A client that attaches names the landing it stands at. -/
  names : Prop
  /-- Clients depart and stores reopen. -/
  parts : Prop
  hold : Hold

abbrev ruled (parts : Prop) : Rules := ⟨True, True, parts, .settled⟩

/-- Landings are numbered from 1; 0 names none. -/
structure World where
  head : Nat
  /-- The last landing that carried another writer's record. -/
  other : Nat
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
  /-- Landings named by calls taken and not settled. -/
  waiting : Nat → Prop
  held : Nat → Prop

def start : World where
  head := 0
  other := 0
  cut := 0
  applied _ := 0
  record _ := none
  handed _ _ := False
  sent _ _ := False
  told _ _ := False
  waiting _ := False
  held _ := False

def put {α : Type} (f : Client → α) (c : Client) (v : α) : Client → α :=
  fun x => if x = c then v else f x

/-- What a token handed before a reopen reads after it. -/
def World.reads (w : World) (n : Nat) : Nat := if n ≠ 0 ∧ w.other ≤ n then w.head else n

inductive Step (r : Rules) (w : World) : World → Prop where
  | land (other : Bool) : Step r w { w with
      head := w.head + 1
      other := if other then w.head + 1 else w.other }
  | attach (c : Client) (new : w.record c = none) (stands : w.applied c ≠ 0) (h : r.names) :
      Step r w { w with record := put w.record c (some (max w.cut (w.applied c))) }
  | hand (c : Client) (pos : 0 < w.head) (h : r.names → w.record c = none → w.applied c = 0) :
      Step r w { w with
        record := put w.record c (some ((w.record c).getD w.head))
        handed := put w.handed c (fun n => n = w.head ∨ w.handed c n) }
  | apply (c : Client) (n : Nat) (h : w.handed c n) (up : w.applied c ≤ n)
      (taken : r.counts → ∀ m, ¬ w.sent c m) : Step r w { w with
      applied := put w.applied c n
      told := put w.told c (fun m => m = n ∨ w.told c m) }
  | make (c : Client) : Step r w { w with
      sent := put w.sent c (fun n => n = w.applied c ∨ w.sent c n) }
  | take (c : Client) (n : Nat) (h : w.sent c n) (stands : n = 0 ∨ w.cut ≤ n)
      (rest : Nat → Prop) (left : ∀ m, rest m → w.sent c m) : Step r w { w with
      sent := put w.sent c rest
      record := put w.record c ((w.record c).map (max n))
      waiting := fun m => m = n ∨ w.waiting m
      held := fun m => (m = n ∧ r.hold ≠ .never) ∨ w.held m }
  /-- A call naming a landing collected is refused and its edit kept, never run at the head
  (docs/spec/runtime/kernel.yaml, Passed). -/
  | refuse (c : Client) (n : Nat) (h : w.sent c n) (gone : n ≠ 0 ∧ n < w.cut)
      (rest : Nat → Prop) (left : ∀ m, rest m → w.sent c m) :
      Step r w { w with sent := put w.sent c rest }
  /-- Calls of an id its page gave up, which run naming nothing. -/
  | forget (c : Client) : Step r w { w with sent := put w.sent c (fun _ => False) }
  | hear (c : Client) (n : Nat) (h : w.told c n) : Step r w { w with
      record := put w.record c ((w.record c).map (max n)) }
  /-- A call runs, finds what it needs missing, and waits to run again. -/
  | parks (n : Nat) (h : w.waiting n) : Step r w { w with
      held := fun m => w.held m ∧ (r.hold = .run → m ≠ n) }
  | settle (keep : Nat → Prop) (h : ∀ n, keep n → w.waiting n) : Step r w { w with
      waiting := keep
      held := fun m => w.held m ∧ keep m }
  /-- A page's worker departs and the page lives on. -/
  | suspend (c : Client) : Step r w { w with handed := put w.handed c (fun _ => False) }
  | depart (c : Client) (h : r.parts) : Step r w { w with
      record := put w.record c none
      handed := put w.handed c (fun _ => False) }
  | leave (c : Client) : Step r w { w with
      applied := put w.applied c 0
      record := put w.record c none
      handed := put w.handed c (fun _ => False)
      sent := put w.sent c (fun _ => False)
      told := put w.told c (fun _ => False) }
  | reopen (h : r.parts) : Step r w { w with
      cut := w.head
      applied := fun c => w.reads (w.applied c)
      record := fun _ => none
      handed := fun _ _ => False
      sent := fun c m => ∃ n, w.sent c n ∧ m = w.reads n
      told := fun _ _ => False
      waiting := fun m => ∃ n, w.waiting n ∧ (n = 0 ∨ w.other ≤ n) ∧ m = w.reads n
      held := fun m => r.hold = .settled ∧
        ∃ n, w.waiting n ∧ (n = 0 ∨ w.other ≤ n) ∧ m = w.reads n }
  | collect (n : Nat) (top : n ≤ w.head) (records : ∀ c q, w.record c = some q → n ≤ q)
      (calls : ∀ m, w.held m → m ≠ 0 → n ≤ m) :
      Step r w { w with cut := max w.cut n }

inductive Reach (r : Rules) : World → Prop where
  | start : Reach r start
  | step {w v : World} : Reach r w → Step r w v → Reach r v

structure Safe (parts : Prop) (w : World) : Prop where
  cut_head : w.cut ≤ w.head
  record_head : ∀ c q, w.record c = some q → w.cut ≤ q ∧ q ≤ w.head
  applied_record : ∀ c, w.applied c ≠ 0 →
    (∃ q, w.record c = some q ∧ q ≤ w.applied c) ∨
      (parts ∧ (w.record c = none ∨ w.applied c < w.cut))
  handed_record : ∀ c n, w.handed c n →
    0 < n ∧ n ≤ w.head ∧ ∃ q, w.record c = some q ∧ q ≤ max n (w.applied c)
  sent_applied : ∀ c n, w.sent c n → n = w.applied c
  told_applied : ∀ c n, w.told c n → n ≤ w.applied c
  applied_head : ∀ c, w.applied c ≤ w.head
  waiting_kept : ∀ n, w.waiting n → n ≠ 0 → w.cut ≤ n
  waiting_held : ∀ n, w.waiting n → w.held n

theorem start_safe (p : Prop) : Safe p start := by
  constructor <;> simp [start]

private theorem put_at {α : Type} (f : Client → α) (c x : Client) (v : α) :
    put f c v x = if x = c then v else f x := rfl

/-- A record raised to a landing its client applied. -/
private theorem raised {p : Prop} {w : World} (i : Safe p w) (c : Client) (n : Nat)
    (low : n ≤ w.applied c) :
    let record := put w.record c ((w.record c).map (max n))
    (∀ x q, record x = some q → w.cut ≤ q ∧ q ≤ w.head) ∧
    (∀ x, w.applied x ≠ 0 → (∃ q, record x = some q ∧ q ≤ w.applied x) ∨
      (p ∧ (record x = none ∨ w.applied x < w.cut))) ∧
    (∀ x m, w.handed x m →
      0 < m ∧ m ≤ w.head ∧ ∃ q, record x = some q ∧ q ≤ max m (w.applied x)) := by
  have top := i.applied_head c
  refine ⟨?_, ?_, ?_⟩
  · intro x q h
    by_cases e : x = c
    · subst e
      cases k : w.record x with
      | none => simp [put_at, k] at h
      | some o => simp [put_at, k] at h; have := i.record_head x o k; omega
    · simp only [put_at, e, ite_false] at h; exact i.record_head x q h
  · intro x z
    by_cases e : x = c
    · subst e
      rcases i.applied_record x z with ⟨q, k, l⟩ | ⟨a, b⟩
      · exact .inl ⟨max n q, by simp [put_at, k], by omega⟩
      · rcases b with b | b
        · exact .inr ⟨a, .inl (by simp [put_at, b])⟩
        · exact .inr ⟨a, .inr b⟩
    · simp only [put_at, e, ite_false]; exact i.applied_record x z
  · intro x m h
    obtain ⟨a, b, q, k, l⟩ := i.handed_record x m h
    by_cases e : x = c
    · subst e; exact ⟨a, b, max n q, by simp [put_at, k], by omega⟩
    · exact ⟨a, b, q, by simp [put_at, e, k], l⟩

private theorem fewer {p : Prop} {w : World} (i : Safe p w) (c : Client) (rest : Nat → Prop)
    (left : ∀ m, rest m → w.sent c m) : ∀ x n, put w.sent c rest x n → n = w.applied x := by
  intro x n h
  by_cases e : x = c
  · subst e; simp only [put_at, ite_true] at h; exact i.sent_applied x n (left n h)
  · simp only [put_at, e, ite_false] at h; exact i.sent_applied x n h

private theorem reads_head (w : World) (n : Nat) (h : n ≤ w.head) : w.reads n ≤ w.head := by
  unfold World.reads; split <;> omega

theorem step_safe {p : Prop} {w v : World} (s : Step (ruled p) w v) (i : Safe p w) : Safe p v := by
  have ⟨ch, rh, ar, hr, sa, ta, ah, wk, wh⟩ := i
  cases s with
  | land other =>
    exact ⟨by simp; omega, fun c q h => ⟨(rh c q h).1, Nat.le_succ_of_le (rh c q h).2⟩, ar,
      fun c n h => ⟨(hr c n h).1, Nat.le_succ_of_le (hr c n h).2.1, (hr c n h).2.2⟩, sa, ta,
      fun c => Nat.le_succ_of_le (ah c), wk, wh⟩
  | attach c new stands _ =>
    have top := ah c
    refine ⟨ch, ?_, ?_, ?_, sa, ta, ah, wk, wh⟩ <;> try dsimp only
    · intro x q h
      by_cases e : x = c
      · subst e; simp [put_at] at h; omega
      · simp only [put_at, e, ite_false] at h; exact rh x q h
    · intro x z
      by_cases e : x = c
      · subst e
        rcases ar x z with ⟨q, k, _⟩ | ⟨a, _⟩
        · rw [new] at k; cases k
        · by_cases low : w.applied x < w.cut
          · exact .inr ⟨a, .inr low⟩
          · exact .inl ⟨_, by simp [put_at]; rfl, by omega⟩
      · simp only [put_at, e, ite_false]; exact ar x z
    · intro x n h
      by_cases e : x = c
      · subst e; obtain ⟨_, _, q, k, _⟩ := hr x n h; rw [new] at k; cases k
      · simp only [put_at, e, ite_false]; exact hr x n h
  | hand c pos fresh =>
    have opened : ∀ q, (w.record c).getD w.head = q → w.cut ≤ q ∧ q ≤ w.head := by
      intro q h
      cases k : w.record c with
      | none => simp [k] at h; omega
      | some o => simp [k] at h; have := rh c o k; omega
    refine ⟨ch, ?_, ?_, ?_, sa, ta, ah, wk, wh⟩ <;> try dsimp only
    · intro x q h
      by_cases e : x = c
      · subst e; simp only [put_at, ite_true, Option.some.injEq] at h; exact opened q h
      · simp only [put_at, e, ite_false] at h; exact rh x q h
    · intro x z
      by_cases e : x = c
      · subst e
        rcases ar x z with ⟨q, k, l⟩ | ⟨a, b⟩
        · exact .inl ⟨q, by simp [put_at, k], l⟩
        · rcases b with b | b
          · exact absurd (fresh trivial b) z
          · exact .inr ⟨a, .inr b⟩
      · simp only [put_at, e, ite_false]; exact ar x z
    · intro x n h
      by_cases e : x = c
      · subst e
        simp only [put_at, ite_true] at h ⊢
        rcases h with h | h
        · subst h; have := opened _ rfl; exact ⟨pos, Nat.le_refl _, _, rfl, by omega⟩
        · obtain ⟨a, b, q, k, l⟩ := hr x n h; exact ⟨a, b, q, by simp [k], l⟩
      · simp only [put_at, e, ite_false] at h ⊢; exact hr x n h
  | apply c n h up taken =>
    obtain ⟨pos, top, q, k, l⟩ := hr c n h
    refine ⟨ch, rh, ?_, ?_, ?_, ?_, ?_, wk, wh⟩ <;> try dsimp only
    · intro x z
      by_cases e : x = c
      · subst e; exact .inl ⟨q, k, by simp [put_at]; omega⟩
      · simp only [put_at, e, ite_false] at z ⊢; exact ar x z
    · intro x m hm
      obtain ⟨a, b, o, ko, lo⟩ := hr x m hm
      refine ⟨a, b, o, ko, ?_⟩
      by_cases e : x = c
      · subst e; simp only [put_at, ite_true]; omega
      · simp only [put_at, e, ite_false]; exact lo
    · intro x m hm
      by_cases e : x = c
      · subst e; exact absurd hm (taken trivial m)
      · simp only [put_at, e, ite_false]; exact sa x m hm
    · intro x m hm
      by_cases e : x = c
      · subst e
        simp only [put_at, ite_true] at hm ⊢
        rcases hm with hm | hm
        · omega
        · have := ta x m hm; omega
      · simp only [put_at, e, ite_false] at hm ⊢; exact ta x m hm
    · intro x
      by_cases e : x = c
      · subst e; simpa [put_at] using top
      · simp only [put_at, e, ite_false]; exact ah x
  | make c =>
    refine ⟨ch, rh, ar, hr, ?_, ta, ah, wk, wh⟩
    intro x n h
    by_cases e : x = c
    · subst e; simp only [put_at, ite_true] at h; exact h.elim id (sa x n)
    · simp only [put_at, e, ite_false] at h; exact sa x n h
  | take c n h stands rest left =>
    obtain ⟨a, b, d⟩ := raised i c n (Nat.le_of_eq (sa c n h))
    refine ⟨ch, a, b, d, fewer i c rest left, ta, ah, ?_, ?_⟩ <;> dsimp only
    · intro m hm z
      rcases hm with hm | hm
      · omega
      · exact wk m hm z
    · intro m hm
      rcases hm with hm | hm
      · exact .inl ⟨hm, by simp⟩
      · exact .inr (wh m hm)
  | refuse c n h gone rest left => exact ⟨ch, rh, ar, hr, fewer i c rest left, ta, ah, wk, wh⟩
  | forget c => exact ⟨ch, rh, ar, hr, fewer i c _ (fun _ h => h.elim), ta, ah, wk, wh⟩
  | hear c n h =>
    obtain ⟨a, b, d⟩ := raised i c n (ta c n h)
    exact ⟨ch, a, b, d, sa, ta, ah, wk, wh⟩
  | parks n h => exact ⟨ch, rh, ar, hr, sa, ta, ah, wk, fun m hm => ⟨wh m hm, by simp⟩⟩
  | settle keep h =>
    exact ⟨ch, rh, ar, hr, sa, ta, ah, fun n k => wk n (h n k), fun n k => ⟨wh n (h n k), k⟩⟩
  | suspend c =>
    refine ⟨ch, rh, ar, ?_, sa, ta, ah, wk, wh⟩
    intro x n h
    by_cases e : x = c
    · subst e; simp [put_at] at h
    · simp only [put_at, e, ite_false] at h; exact hr x n h
  | depart c parts =>
    refine ⟨ch, ?_, ?_, ?_, sa, ta, ah, wk, wh⟩ <;> intro x <;> by_cases e : x = c <;>
      simp only [put_at, e, ite_true, ite_false]
    · simp
    · exact rh x
    · exact fun _ => .inr ⟨parts, .inl trivial⟩
    · exact ar x
    · simp
    · exact hr x
  | leave c =>
    refine ⟨ch, ?_, ?_, ?_, ?_, ?_, ?_, wk, wh⟩ <;> intro x <;> by_cases e : x = c <;>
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
  | reopen parts =>
    refine ⟨Nat.le_refl _, by simp, fun _ _ => .inr ⟨parts, .inl rfl⟩, by simp, ?_, by simp,
      fun c => reads_head w _ (ah c), ?_, fun m h => ⟨rfl, h⟩⟩ <;> dsimp only
    · rintro c m ⟨n, h, rfl⟩; rw [sa c n h]
    · rintro m ⟨n, _, o, rfl⟩ z
      unfold World.reads at z ⊢
      split
      · exact Nat.le_refl _
      · rename_i k; rw [ite_eq_right k] at z; omega
  | collect n top records calls =>
    refine ⟨by simp; omega, fun c q h => ⟨?_, (rh c q h).2⟩, ?_, hr, sa, ta, ah, ?_, wh⟩
    · have := rh c q h; have := records c q h; simp; omega
    · intro c z
      rcases ar c z with a | ⟨a, b | b⟩
      · exact .inl a
      · exact .inr ⟨a, .inl b⟩
      · exact .inr ⟨a, .inr (by simp; omega)⟩
    · intro m h z
      have := wk m h z; have := calls m (wh m h) z; simp; omega

theorem reach_safe {p : Prop} {w : World} (r : Reach (ruled p) w) : Safe p w := by
  induction r with
  | start => exact start_safe p
  | step _ s i => exact step_safe s i

/-- A call taken finds every landing past the one it names, whenever it runs. -/
theorem named_kept {p : Prop} {w : World} (r : Reach (ruled p) w) (n : Nat) (h : w.waiting n)
    (z : n ≠ 0) : w.cut ≤ n := (reach_safe r).waiting_kept n h z

/-- A client whose record is no higher than what it stands at has every call it made or may make
taken, never refused. -/
theorem standing_kept {p : Prop} {w : World} (r : Reach (ruled p) w) (c : Client) (q : Nat)
    (k : w.record c = some q) (l : q ≤ w.applied c) :
    w.cut ≤ w.applied c ∧ ∀ n, w.sent c n → w.cut ≤ n := by
  have i := reach_safe r
  have := i.record_head c q k
  exact ⟨by omega, fun n h => by have := i.sent_applied c n h; omega⟩

/-- An attach before the floor passed the client opens such a record. -/
theorem attach_stands (w : World) (c : Client) (h : w.cut ≤ w.applied c) :
    put w.record c (some (max w.cut (w.applied c))) c = some (w.applied c) := by
  simp [put_at]; omega

/-- It stays so through every step, until the client departs. -/
theorem standing_stays {p : Prop} {w v : World} (r : Reach (ruled p) w) (s : Step (ruled p) w v)
    (c : Client) (q : Nat) (k : w.record c = some q) (l : q ≤ w.applied c) :
    v.record c = none ∨ ∃ o, v.record c = some o ∧ o ≤ v.applied c := by
  have i := reach_safe r
  have up : ∀ d n, n ≤ w.applied d →
      ∃ o, put w.record d ((w.record d).map (max n)) c = some o ∧ o ≤ w.applied c := by
    intro d n low
    by_cases e : c = d
    · subst e; exact ⟨max n q, by simp [put_at, k], by omega⟩
    · exact ⟨q, by simp [put_at, e, k], l⟩
  cases s with
  | attach d new =>
    by_cases e : c = d
    · subst e; rw [new] at k; cases k
    · exact .inr ⟨q, by simp [put_at, e, k], l⟩
  | hand d =>
    by_cases e : c = d
    · subst e; exact .inr ⟨q, by simp [put_at, k], l⟩
    · exact .inr ⟨q, by simp [put_at, e, k], l⟩
  | apply d n h low =>
    by_cases e : c = d
    · subst e; exact .inr ⟨q, k, by simp [put_at]; omega⟩
    · exact .inr ⟨q, k, by simpa [put_at, e] using l⟩
  | take d n h => exact .inr (up d n (Nat.le_of_eq (i.sent_applied d n h)))
  | hear d n h => exact .inr (up d n (i.told_applied d n h))
  | depart d =>
    by_cases e : c = d
    · exact .inl (by simp [put_at, e])
    · exact .inr ⟨q, by simp [put_at, e, k], l⟩
  | leave d =>
    by_cases e : c = d
    · exact .inl (by simp [put_at, e])
    · exact .inr ⟨q, by simp [put_at, e, k], by simpa [put_at, e] using l⟩
  | reopen => exact .inl rfl
  | _ => exact .inr ⟨q, k, l⟩

/-- Where no client departs, no call is refused. -/
theorem present_kept {w : World} (r : Reach (ruled False) w) (c : Client) (z : w.applied c ≠ 0) :
    w.cut ≤ w.applied c ∧ ∀ n, w.sent c n → w.cut ≤ n := by
  rcases (reach_safe r).applied_record c z with ⟨q, k, l⟩ | ⟨a, _⟩
  · exact standing_kept r c q k l
  · exact a.elim

/-- Every record at the head and no call holding, the next collection keeps nothing. -/
theorem idle_empties {p : Prop} {w : World} (r : Reach (ruled p) w)
    (all : ∀ c q, w.record c = some q → q = w.head) (none : ∀ n, ¬ w.held n) :
    ∃ v, Step (ruled p) w v ∧ v.cut = v.head := by
  have := (reach_safe r).cut_head
  exact ⟨_, .collect w.head (Nat.le_refl _) (fun c q h => by have := all c q h; omega)
    (fun m h => absurd h (none m)), by simp; omega⟩

/-- Landing 1 applied by client 0. -/
private theorem first (r : Rules) : ∃ w, Reach r w ∧ w.head = 1 ∧ w.other = 1 ∧ w.cut = 0 ∧
    w.applied 0 = 1 ∧ w.record = put start.record 0 (some 1) ∧ w.sent = start.sent ∧
    w.waiting = start.waiting ∧ w.held = start.held := by
  have a := (Reach.start (r := r)).step (.land true)
  have b := a.step (.hand 0 (by simp [start]) (by simp [start]))
  have c := b.step (.apply 0 1 (by simp [put, start]) (by simp [start]) (by simp [start]))
  exact ⟨_, c, by simp [start], by simp [start], by simp [start], by simp [put], by simp [start],
    rfl, rfl, rfl⟩

/-- A call names landing 1 and waits; its client applies landing 2, which another member wrote, and
says so; 1 is collected through 2, and the call runs on a base that holds landing 2. -/
private theorem passed (r : Rules) (w : World) (a : Reach r w) (one : w.head = 1)
    (low : w.cut = 0) (stands : w.applied 0 = 1) (record : w.record = put start.record 0 (some 1))
    (none : w.sent = start.sent) (free : ∀ n, ¬ w.held n) (h : w.waiting 1) :
    ∃ v, Reach r v ∧ v.waiting 1 ∧ v.cut = 2 := by
  have b := a.step (.land true)
  have c := b.step (.hand 0 (by simp) (by simp [record, put]))
  have d := c.step (.apply 0 2 (by simp [put, one]) (by simp [stands]) (by simp [none, start]))
  have e := d.step (.hear 0 2 (by simp [put]))
  have f := e.step (.collect 2 (by simp [one])
    (by intro c q; by_cases e : c = 0 <;> simp [put, e, record, start]; omega)
    (fun m k => absurd k (free m)))
  exact ⟨_, f, h, by simp [low]⟩

theorem unheld_lost : ∃ w, Reach ⟨True, True, True, .never⟩ w ∧ w.waiting 1 ∧ w.cut = 2 := by
  obtain ⟨w, a, one, _, low, stands, record, none, _, free⟩ := first ⟨True, True, True, .never⟩
  have b := a.step (.make 0)
  have c := b.step (.take 0 1 (by simp [put, stands]) (by simp [low]) (fun _ => False) (by simp))
  exact passed _ _ c one low stands
    (by funext x; by_cases e : x = 0 <;> simp [put, record, e])
    (by funext x; by_cases e : x = 0 <;> simp [put, none, start, e])
    (by simp [free, start]) (by simp)

/-- The same, the call having run once and found its keys missing. -/
theorem parked_lost : ∃ w, Reach ⟨True, True, True, .run⟩ w ∧ w.waiting 1 ∧ w.cut = 2 := by
  obtain ⟨w, a, one, _, low, stands, record, none, _, free⟩ := first ⟨True, True, True, .run⟩
  have b := a.step (.make 0)
  have c := b.step (.take 0 1 (by simp [put, stands]) (by simp [low]) (fun _ => False) (by simp))
  have d := c.step (.parks 1 (by simp))
  exact passed _ _ d one low stands
    (by funext x; by_cases e : x = 0 <;> simp [put, record, e])
    (by funext x; by_cases e : x = 0 <;> simp [put, none, start, e])
    (by intro n; simp [free, start]) (by simp)

/-- The same, the store having reopened while the call waited, with no client back yet. -/
theorem reopened_lost : ∃ w, Reach ⟨True, True, True, .open⟩ w ∧ w.waiting 1 ∧ w.cut = 2 := by
  obtain ⟨w, a, one, other, low, stands, record, none, _, free⟩ := first ⟨True, True, True, .open⟩
  have b := a.step (.make 0)
  have c := b.step (.take 0 1 (by simp [put, stands]) (by simp [low]) (fun _ => False) (by simp))
  have d := c.step (.reopen trivial)
  have e := d.step (.land true)
  have f := e.step (.collect 2 (by simp [one]) (by simp) (by simp))
  exact ⟨_, f, ⟨1, by simp, by simp [other], by simp [World.reads, one, other]⟩, by simp [one]⟩

/-- A save still being staged names landing 1; its client, counting it untaken only once posted,
applies landing 2 and says so ahead of it: an ordinary save is refused. -/
theorem uncounted_lost : ∃ w, Reach ⟨False, True, False, .settled⟩ w ∧ w.sent 0 1 ∧ w.cut = 2 := by
  obtain ⟨w, a, one, _, low, stands, record, none, _, free⟩ := first ⟨False, True, False, .settled⟩
  have b := a.step (.make 0)
  have c := b.step (.land true)
  have d := c.step (.hand 0 (by simp) (by simp [record, put]))
  have e := d.step (.apply 0 2 (by simp [put, one]) (by simp [stands]) (by simp))
  have f := e.step (.hear 0 2 (by simp [put]))
  have g := f.step (.collect 2 (by simp [one])
    (by intro c q; by_cases e : c = 0 <;> simp [put, e, record, start]; omega)
    (by simp [free, start]))
  exact ⟨_, g, by simp [put, stands], by simp [low]⟩

/-- A page at landing 1 departs, comes back naming nothing and saves; landing 2 is the first it is
handed, its record opens there, and the save is refused though no other client was ahead. -/
theorem unnamed_lost : ∃ w, Reach ⟨True, False, True, .settled⟩ w ∧ w.sent 0 1 ∧ w.cut = 2 := by
  obtain ⟨w, a, one, _, low, stands, record, none, _, free⟩ := first ⟨True, False, True, .settled⟩
  have b := a.step (.depart 0 trivial)
  have c := b.step (.make 0)
  have d := c.step (.land true)
  have e := d.step (.hand 0 (by simp) (by simp))
  have f := e.step (.collect 2 (by simp [one])
    (by intro c q; by_cases e : c = 0 <;> simp [put, e, record, start, one]; omega)
    (by simp [free, start]))
  exact ⟨_, f, by simp [put, stands], by simp [low]⟩

end Embedded.Acked
