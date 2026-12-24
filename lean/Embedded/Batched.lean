/-!
# Batched: one push unanswered, and a read that stops at its page's version

`docs/spec/sync/push.yaml, Batch, Serial, Resent`. A device's push carries one record, the `send`
step with `hi = known + 1`, which every size admits (`admits_one`), so each theorem here holds of
it; the limit (`Size`) is a sender's that carries more, which no driver runs and the deployment
refuses. The read is PROPOSED,
for review: no code runs it yet. It changes `docs/spec/fields/feeds.yaml, Renewed`, which the driver runs today: a `renew`
field waits for its page's next answer, and no run of the page's query is made apart for it.

## The push
A device has at most one push unanswered. It carries the records then waiting, in counter order, up
to the next call that is no record (a `forward`, an `upload`). The deployment files them as one
nested call each would (`Passes.push_serial`), from its writer's next counter, and stops short at a
record that is `stale` or that the room left does not hold; what it filed commits. The first record
it runs always has the whole transaction, so a push that ends for room filed one. How many records a
push carries has one limit (`Size`): twice what the last push filed where it stopped for room, half
what it carried where it failed whole, raised to twice what it carried where it filed all, never
while a record made before the last whole failure waits, and gone once nothing waits.

- `known_true`, `filed_order`, `calls_reach`: what the device knows is the receipts, each counter
  is filed once and in order, and no call, one of a closed session's included, finds a gap.
- `heard_moves`: an answer the device hears files a record or names one stale, and then everything
  made goes prepared first.
- `stale_rises`: a `stale` heard names a record made after the last one was heard, so a backlog
  costs one however long it is. It rests on a prepared record never being `stale`. A rule that hands
  a prepared record back for further texts (T-01a2a072's hidden-text answers) needs that rule's bound
  here instead; whichever lands second changes `Ran.stale`.
- `runs_bound`, `burnt_bound`: counted as one nested call a record (`Passes.runs_bound` bounds what
  passes run again), pushes that answer run a handler once a filed record and once more a push;
  pushes that fail whole run at most two a record made, and one more each time a record sent alone
  fails. Counted apart and unbounded here: a call the network dropped that then fails (`lost`). Not
  counted: Convex's own retries of one call, at most four.
- `sent_bound`, `pushes_bound`, `admits_one`: however the deployment stops or fails each push, the
  pushes carry at most seven records a record made, so they end, and one may always carry a record.
  Counted apart: a record that fails alone (`lone`), and the records of a push whose answer a closed
  socket took (`unheard`). The bound is on records, not on one record's sends: a record behind
  others may go again with each push that stops before it, each at most twice what the last filed.
- `barred_order`: a call that is no record runs after the records before it and before those after.

## The read
A page names a version. The device asks for the folds up to it and holds at most one later version
to ask for next. Where the head's kept folds do not reach, the read is `renew`, and the device runs
its page's query once more, apart from the standing page, naming the field: that run answers it whole
at its own snapshot, and its first answer ends it. A run that returns the row or the field no more
ends the follow.

- `lands_in_three`: a version a page named is landed by the third answer after it, however many
  folds and pages come meanwhile and whichever reads are `renew`, while its page returns the field.
- `gone_ends`: a follow whose page returns the field no more lands nothing and asks nothing.
- `head_starves`: a read answered only at the head lands nothing while one fold comes each round.
-/

namespace Embedded.Batched

inductive Outcome where
  | committed
  | refused
  deriving DecidableEq, Repr

/-- The records `lo ≤ c < hi`, those below `prep` prepared first. -/
structure Call where
  lo : Nat
  hi : Nat
  prep : Nat

structure Answer where
  outs : List Outcome
  stale : Bool

/-- The session's one push: on its way, or its answer on its way back. -/
inductive Wire where
  | idle
  | sent (c : Call)
  | told (c : Call) (a : Answer)

/-- How many records a push may carry: every waiting one; at most `most`; or at most `most` with no
rise until the records below `through` are filed, a push having failed whole. -/
inductive Size where
  | whole
  | fit (most : Nat)
  | held (most through : Nat)

def Size.admits (n : Nat) : Size → Prop
  | .whole => True
  | .fit most => n ≤ most
  | .held most _ => n ≤ most

/-- The records below `known` are filed. -/
def Size.reach (known : Nat) : Size → Size
  | .held most through => if through ≤ known then .fit most else .held most through
  | size => size

/-- A push of `n` records, none `stale`, filed `f` of them. -/
def Size.filed (n f : Nat) : Size → Size
  | .whole => if f < n then .fit (2 * f) else .whole
  | .fit most => .fit (if f < n then 2 * f else max most (2 * f))
  | .held most through => .held (if f < n then min most (2 * f) else most) through

/-- A push of `n` records failed whole. One record's failure is that record's (`Resent`). -/
def Size.failed (n made : Nat) (size : Size) : Size :=
  if n = 1 then size else .held (n / 2) made

/-- What the handlers of pushes that failed whole are paid by. -/
def Size.pays (known made burnt lone : Nat) : Size → Prop
  | .whole => burnt ≤ 2 * known + lone
  | .fit most => 0 < most ∧ burnt ≤ 2 * known + lone
  | .held most through => 0 < most ∧ through ≤ made ∧ burnt + 2 * most ≤ 2 * through + lone

/-- What the records sent are paid by: six for each filed, one for each a `stale` answer prepared,
and those whose push failed alone or went unheard. -/
def Size.bears (known made prep extra sent : Nat) : Size → Prop
  | .whole => sent ≤ 6 * known + prep + extra
  | .fit most => sent + 2 * most ≤ 4 * known + 2 * made + prep + extra
  | .held most _ => sent + 2 * most ≤ 4 * known + 2 * made + prep + extra

theorem Size.reach_pays {size : Size} (h : size.pays k made burnt lone) (g : k ≤ k') :
    (size.reach k').pays k' made burnt lone := by
  cases size with
  | held => simp only [Size.reach]; split <;> simp only [Size.pays] at h ⊢ <;> omega
  | _ => simp only [Size.reach, Size.pays] at h ⊢; omega

theorem Size.filed_pays {size : Size} (h : size.pays k made burnt lone) (g : 0 < f) :
    (size.filed n f).pays k made burnt lone := by
  cases size <;> simp only [Size.filed] <;> split <;> simp only [Size.pays] at h ⊢ <;> omega

theorem Size.filed_bears {size : Size} (h : size.bears k made prep (x + n) sent)
    (a : size.admits n) (g : 0 < f) (m : k + n ≤ made) :
    ((size.reach (k + f)).filed n f).bears (k + f) made prep x sent := by
  cases size <;> simp only [Size.reach] <;> (try split) <;> simp only [Size.filed] <;> split <;>
    simp only [Size.bears, Size.admits] at h a ⊢ <;> omega

theorem Size.stale_bears {size : Size} (h : size.bears k made prep (x + n) sent)
    (p : prep ≤ k + f) (m : k + n ≤ made) :
    (size.reach (k + f)).bears (k + f) made made x sent := by
  cases size <;> simp only [Size.reach] <;> (try split) <;> simp only [Size.bears] at h ⊢ <;> omega

structure Sys where
  receipts : List Outcome
  made : Nat
  known : List Outcome
  prep : Nat
  wire : Wire
  /-- Calls of closed sessions the deployment may still run. -/
  strays : List Call
  size : Size
  /-- Where a call that is no record (a `forward`, an `upload`) waits: before that counter. -/
  bars : List Nat
  /-- The counters each `stale` heard named, newest first. -/
  stales : List Nat
  pushes : Nat
  runs : Nat
  /-- Handlers run by pushes that failed whole, and how many such pushes carried one record. -/
  burnt : Nat
  lone : Nat
  /-- Handlers run by failed calls of closed sessions. -/
  lost : Nat
  /-- The records every push carried, and those of pushes whose answer a closed socket took. -/
  sent : Nat
  unheard : Nat

/-- The deployment runs `c` over `R`: it files `new` and stops short, or not. -/
structure Ran (c : Call) (R new : List Outcome) (a : Answer) : Prop where
  within : new = [] ∨ R.length + new.length ≤ c.hi
  outs : a.outs = ((R ++ new).take c.hi).drop c.lo
  /-- Only a record not prepared is stale, and only one the call carries. -/
  stale : a.stale = true → R.length + new.length < c.hi ∧ c.prep ≤ R.length + new.length
  /-- The first record run has the whole transaction, so a push that is not stale answers one. -/
  first : a.stale = false → c.lo < c.hi → c.lo < R.length + new.length

/-- The device hears `a`: a stale one speaks for every record made. -/
def hear (s : Sys) (c : Call) (a : Answer) : Sys :=
  { s with
    known := s.known ++ a.outs, wire := .idle,
    size :=
      let size := s.size.reach (s.known.length + a.outs.length)
      if a.stale then size else size.filed (c.hi - c.lo) a.outs.length,
    prep := if a.stale then s.made else s.prep,
    stales := if a.stale then (s.known.length + a.outs.length) :: s.stales else s.stales }

/-- The records of the push unanswered. -/
def Wire.carries : Wire → Nat
  | .idle => 0
  | .sent c => c.hi - c.lo
  | .told c _ => c.hi - c.lo

/-- What a closed session leaves the deployment to run. -/
def left (s : Sys) : List Call :=
  match s.wire with
  | .sent c => c :: s.strays
  | _ => s.strays

inductive Step : Sys → Sys → Prop where
  | make : Step s { s with made := s.made + 1 }
  /-- `p`: what the device knows to prepare first, no less than what a `stale` told it. -/
  | send (p hi : Nat) : s.wire = .idle → s.known.length < hi → hi ≤ s.made → s.prep ≤ p →
      s.size.admits (hi - s.known.length) →
      (∀ b ∈ s.bars, s.known.length < b ∧ hi ≤ b) →
      Step s { s with wire := .sent ⟨s.known.length, hi, p⟩, pushes := s.pushes + 1,
                      sent := s.sent + (hi - s.known.length) }
  /-- Nothing waits. -/
  | drain : s.wire = .idle → s.known.length = s.made → Step s { s with size := .whole }
  /-- A call that is no record is made after the records made so far, and runs after them. -/
  | bar : Step s { s with bars := s.made :: s.bars }
  | other : s.wire = .idle →
      Step s { s with bars := s.bars.filter (· ≠ s.known.length) }
  /-- The push fails whole, untyped or past Convex's conflict retries, having run `n`. -/
  | fail (c : Call) (n : Nat) : s.wire = .sent c → n ≤ c.hi - c.lo →
      Step s { s with wire := .idle, burnt := s.burnt + n,
                      size := s.size.failed (c.hi - c.lo) s.made,
                      lone := s.lone + if c.hi - c.lo = 1 then 1 else 0 }
  | run (c : Call) (new : List Outcome) (a : Answer) : s.wire = .sent c → Ran c s.receipts new a →
      Step s { s with receipts := s.receipts ++ new, wire := .told c a,
                      runs := s.runs + new.length + 1 }
  /-- A call left by a closed session runs; nobody hears it. -/
  | stray (a b : List Call) (c : Call) (new : List Outcome) (x : Answer) :
      s.strays = a ++ c :: b → Ran c s.receipts new x →
      Step s { s with receipts := s.receipts ++ new, strays := a ++ b,
                      runs := s.runs + new.length + 1 }
  | strayFail (a b : List Call) (c : Call) (n : Nat) : s.strays = a ++ c :: b →
      Step s { s with strays := a ++ b, lost := s.lost + n }
  | hear (c : Call) (a : Answer) : s.wire = .told c a → Step s (hear s c a)
  /-- The socket closes: the answer, if there was one, is lost. -/
  | close : Step s { s with wire := .idle, strays := left s, unheard := s.unheard + s.wire.carries }

def init : Sys := ⟨[], 0, [], 0, .idle, [], .whole, [], [], 0, 0, 0, 0, 0, 0, 0⟩

inductive Reach : Sys → Prop where
  | init : Reach init
  | step : Reach s → Step s t → Reach t

/-- Calls the deployment has not run. -/
def owed (s : Sys) : Nat := (left s).length

structure Good (s : Sys) (c : Call) : Prop where
  reach : c.lo ≤ s.receipts.length
  made : c.hi ≤ s.made
  bars : ∀ b ∈ s.bars, c.hi ≤ b

structure Inv (s : Sys) : Prop where
  known : s.known = s.receipts.take s.known.length
  filed : s.receipts.length ≤ s.made
  prep : s.prep ≤ s.made
  strays : ∀ c ∈ s.strays, Good s c
  sent : ∀ c, s.wire = .sent c →
    Good s c ∧ c.lo = s.known.length ∧ c.lo < c.hi ∧ s.prep ≤ c.prep ∧
      s.size.admits (c.hi - c.lo)
  told : ∀ c a, s.wire = .told c a →
    s.known ++ a.outs = s.receipts.take (s.known.length + a.outs.length) ∧
      (a.stale = true → s.prep ≤ s.known.length + a.outs.length ∧
        s.known.length + a.outs.length < s.made) ∧
      (a.stale = false → 0 < a.outs.length) ∧
      (c.lo = s.known.length ∧ s.known.length + a.outs.length ≤ c.hi ∧ c.lo < c.hi ∧ c.hi ≤ s.made ∧
        s.size.admits (c.hi - c.lo))
  stales : ∀ n ∈ s.stales, n < s.prep
  rises : s.stales.Pairwise (· > ·)
  runs : s.runs + owed s ≤ s.receipts.length + s.pushes
  burnt : s.size.pays s.known.length s.made s.burnt s.lone
  sentBy : s.size.bears s.known.length s.made s.prep (s.lone + s.unheard + s.wire.carries) s.sent
  barred : ∀ b ∈ s.bars, s.receipts.length ≤ b ∧ b ≤ s.made

theorem ran_joins {c : Call} {R new k : List Outcome} (h : Ran c R new a)
    (hk : k = R.take k.length) (hl : c.lo = k.length) (hr : c.lo ≤ R.length) (hc : c.lo ≤ c.hi) :
    k ++ a.outs = (R ++ new).take (k.length + a.outs.length) := by
  have e : (R ++ new).take k.length = k := by
    rw [List.take_append_of_le_length (by omega)]; exact hk.symm
  have l : a.outs.length = min c.hi (R ++ new).length - c.lo := by
    rw [h.outs]; simp [List.length_drop, List.length_take]
  have t : (R ++ new).take c.hi = (R ++ new).take (k.length + a.outs.length) := by
    rw [List.take_eq_take_iff]; rw [l]; simp only [List.length_append] at *; omega
  conv => lhs; rw [h.outs, t, ← e, hl]
  rw [e]
  have := List.take_append_drop k.length ((R ++ new).take (k.length + a.outs.length))
  rw [List.take_take, Nat.min_eq_left (by omega), e] at this
  exact this

theorem good_grow {s t : Sys} {c : Call} (h : Good s c)
    (hr : s.receipts.length ≤ t.receipts.length) (hm : s.made ≤ t.made)
    (hb : ∀ b ∈ t.bars, b ∈ s.bars ∨ s.made ≤ b) : Good t c :=
  ⟨Nat.le_trans h.reach hr, Nat.le_trans h.made hm, fun b m => by
    rcases hb b m with k | k
    · exact h.bars b k
    · exact Nat.le_trans h.made k⟩

theorem known_le (h : Inv s) : s.known.length ≤ s.receipts.length := by
  have := congrArg List.length h.known; simp at this; omega

/-- Filing keeps every call's reach and every bar's place. -/
theorem filed_le {c : Call} (h : Inv s) (g : Good s c) (hr : Ran c s.receipts new a) :
    (s.receipts ++ new).length ≤ s.made ∧ ∀ b ∈ s.bars, (s.receipts ++ new).length ≤ b := by
  rw [List.length_append]
  rcases hr.within with k | k
  · subst k; exact ⟨h.filed, fun b m => (h.barred b m).1⟩
  · exact ⟨Nat.le_trans k g.made, fun b m => Nat.le_trans k (g.bars b m)⟩

theorem step_inv (h : Inv s) (st : Step s t) : Inv t := by
  have kl := known_le h
  cases st with
  | make =>
    have grow : ∀ {c}, Good s c → Good { s with made := s.made + 1 } c := fun g =>
      good_grow g (Nat.le_refl _) (Nat.le_succ _) (fun _ m => Or.inl m)
    refine ⟨h.known, Nat.le_succ_of_le h.filed, Nat.le_succ_of_le h.prep,
      fun c m => grow (h.strays c m), fun c e => ?_, fun c a e => ?_, h.stales, h.rises, h.runs, ?_,
      ?_, fun b m => ⟨(h.barred b m).1, Nat.le_succ_of_le (h.barred b m).2⟩⟩
    · obtain ⟨g, r⟩ := h.sent c e; exact ⟨grow g, r⟩
    · obtain ⟨x, y, z, w⟩ := h.told c a e
      exact ⟨x, fun q => ⟨(y q).1, Nat.lt_succ_of_lt (y q).2⟩, z, w.1, w.2.1, w.2.2.1,
        Nat.le_succ_of_le w.2.2.2.1, w.2.2.2.2⟩
    · have := h.burnt
      cases k : s.size <;> simp only [Size.pays, k] at this ⊢ <;> omega
    · have := h.sentBy
      cases k : s.size <;> simp only [Size.bears, k] at this ⊢ <;> omega
  | send p hi hw hk hh hp ha hb =>
    refine ⟨h.known, h.filed, h.prep,
      fun c m => good_grow (h.strays c m) (Nat.le_refl _) (Nat.le_refl _) (fun _ m => Or.inl m),
      fun c e => ?_, fun c a e => by simp at e, h.stales, h.rises, ?_, h.burnt, ?_, h.barred⟩
    · simp only [Wire.sent.injEq] at e; subst e
      exact ⟨⟨kl, hh, fun b m => (hb b m).2⟩, rfl, hk, hp, ha⟩
    · have := h.runs; simp only [owed, left, hw, List.length_cons] at this ⊢; omega
    · have := h.sentBy
      cases k : s.size <;> simp only [Size.bears, Wire.carries, hw, k] at this ⊢ <;> omega
  | drain hw hk =>
    have b := h.burnt
    have t := h.sentBy
    refine ⟨h.known, h.filed, h.prep,
      fun c m => good_grow (h.strays c m) (Nat.le_refl _) (Nat.le_refl _) (fun _ m => Or.inl m),
      fun c e => by simp [hw] at e,
      fun c a e => by simp [hw] at e, h.stales, h.rises, h.runs, ?_, ?_, h.barred⟩
    · cases k : s.size <;> simp only [Size.pays, k] at b ⊢ <;> omega
    · cases k : s.size <;> simp only [Size.bears, k] at t ⊢ <;> omega
  | bar =>
    have grow : ∀ {c}, Good s c → Good { s with bars := s.made :: s.bars } c := fun g =>
      good_grow g (Nat.le_refl _) (Nat.le_refl _) (fun b m => by
        rcases List.mem_cons.mp m with rfl | m
        · exact Or.inr (Nat.le_refl _)
        · exact Or.inl m)
    refine ⟨h.known, h.filed, h.prep, fun c m => grow (h.strays c m), fun c e => ?_, h.told,
      h.stales, h.rises, h.runs, h.burnt, h.sentBy, fun b m => ?_⟩
    · obtain ⟨g, r⟩ := h.sent c e; exact ⟨grow g, r⟩
    · rcases List.mem_cons.mp m with rfl | m
      · exact ⟨h.filed, Nat.le_refl _⟩
      · exact h.barred b m
  | other hw =>
    refine ⟨h.known, h.filed, h.prep,
      fun c m => good_grow (h.strays c m) (Nat.le_refl _) (Nat.le_refl _)
        (fun _ m => Or.inl (List.mem_filter.mp m).1),
      fun c e => by simp [hw] at e, fun c a e => by simp [hw] at e, h.stales, h.rises, h.runs,
      h.burnt, h.sentBy, fun b m => h.barred b (List.mem_filter.mp m).1⟩
  | fail c n hw hn =>
    obtain ⟨g, e1, e2, e3, e4⟩ := h.sent c hw
    refine ⟨h.known, h.filed, h.prep,
      fun d m => good_grow (h.strays d m) (Nat.le_refl _) (Nat.le_refl _) (fun _ m => Or.inl m),
      fun d e => by simp at e, fun d a e => by simp at e, h.stales, h.rises, ?_, ?_, ?_, h.barred⟩
    · have := h.runs; simp only [owed, left, hw, List.length_cons] at this ⊢; omega
    · have b := h.burnt
      have m := g.made
      simp only [Size.failed]
      by_cases one : c.hi - c.lo = 1
      · simp only [one, ↓reduceIte]
        cases k : s.size <;> simp only [Size.pays, k] at b ⊢ <;> omega
      · simp only [one, ↓reduceIte, Size.pays]
        cases k : s.size <;> simp only [Size.pays, Size.admits, k] at b e4 <;> omega
    · have b := h.sentBy
      have m := g.made
      simp only [Size.failed]
      by_cases one : c.hi - c.lo = 1
      · simp only [one, ↓reduceIte]
        cases k : s.size <;> simp only [Size.bears, Wire.carries, hw, k] at b ⊢ <;> omega
      · simp only [one, ↓reduceIte, Size.bears, Wire.carries]
        cases k : s.size <;> simp only [Size.bears, Size.admits, Wire.carries, hw, k] at b e4 <;>
          omega
  | run c new a hw hr =>
    obtain ⟨g, e1, e2, e3, e4⟩ := h.sent c hw
    obtain ⟨hin, hbar⟩ := filed_le h g hr
    have l : a.outs.length = min c.hi (s.receipts ++ new).length - c.lo := by
      rw [hr.outs]; simp [List.length_drop, List.length_take]
    rw [List.length_append] at l
    refine ⟨?_, hin, h.prep,
      fun d m => good_grow (h.strays d m) (by simp) (Nat.le_refl _) (fun _ m => Or.inl m),
      fun d e => by simp at e, fun d b e => ?_, h.stales, h.rises, ?_, h.burnt,
      by simpa [Wire.carries, hw] using h.sentBy, fun b m => ⟨hbar b m, (h.barred b m).2⟩⟩
    · show s.known = (s.receipts ++ new).take s.known.length
      rw [List.take_append_of_le_length kl]; exact h.known
    · simp only [Wire.told.injEq] at e; obtain ⟨rfl, rfl⟩ := e
      have r := g.reach
      have m := g.made
      refine ⟨ran_joins hr h.known e1 r (by omega), fun q => ?_, fun q => ?_,
        e1, ?_, e2, m, e4⟩
      · obtain ⟨u, v⟩ := hr.stale q
        show s.prep ≤ s.known.length + _ ∧ s.known.length + _ < s.made; omega
      · have := hr.first q e2; omega
      · show s.known.length + a.outs.length ≤ c.hi; omega
    · have := h.runs
      simp only [owed, left, hw, List.length_cons, List.length_append] at this ⊢; omega
  | stray a b c new x hs hr =>
    have g := h.strays c (by rw [hs]; simp)
    obtain ⟨hin, hbar⟩ := filed_le h g hr
    have grow : ∀ {d}, Good s d → Good { s with
        receipts := s.receipts ++ new, strays := a ++ b, runs := s.runs + new.length + 1 } d :=
      fun g => good_grow g (by simp) (Nat.le_refl _) (fun _ m => Or.inl m)
    refine ⟨?_, hin, h.prep, fun d m => grow (h.strays d ?_), fun d e => ?_, fun d y e => ?_,
      h.stales, h.rises, ?_, h.burnt, h.sentBy, fun b m => ⟨hbar b m, (h.barred b m).2⟩⟩
    · show s.known = (s.receipts ++ new).take s.known.length
      rw [List.take_append_of_le_length kl]; exact h.known
    · rw [hs]; simp only [List.mem_append, List.mem_cons] at m ⊢
      rcases m with m | m <;> simp [m]
    · obtain ⟨g, r⟩ := h.sent d e; exact ⟨grow g, r⟩
    · obtain ⟨u, v, w⟩ := h.told d y e
      refine ⟨?_, v, w⟩
      show _ = (s.receipts ++ new).take _
      have : s.known.length + y.outs.length ≤ s.receipts.length := by
        have := congrArg List.length u; simp at this; omega
      rw [List.take_append_of_le_length this]; exact u
    · have := h.runs
      cases k : s.wire <;>
        simp only [owed, left, k, hs, List.length_cons, List.length_append] at this ⊢ <;> omega
  | strayFail a b c n hs =>
    refine ⟨h.known, h.filed, h.prep, fun d m => ?_, fun d e => ?_, h.told, h.stales, h.rises, ?_,
      h.burnt, h.sentBy, h.barred⟩
    · refine good_grow (h.strays d ?_) (Nat.le_refl _) (Nat.le_refl _) (fun _ m => Or.inl m)
      rw [hs]; simp only [List.mem_append, List.mem_cons] at m ⊢
      rcases m with m | m <;> simp [m]
    · obtain ⟨g, r⟩ := h.sent d e
      exact ⟨good_grow g (Nat.le_refl _) (Nat.le_refl _) (fun _ m => Or.inl m), r⟩
    · have := h.runs
      cases k : s.wire <;>
        simp only [owed, left, k, hs, List.length_cons, List.length_append] at this ⊢ <;> omega
  | hear c a hw =>
    obtain ⟨u, v, w, x1, x2, x3, x4, x5⟩ := h.told c a hw
    refine ⟨by simpa [hear] using u, h.filed, ?_,
      fun c m => good_grow (h.strays c m) (Nat.le_refl _) (Nat.le_refl _) (fun _ m => Or.inl m),
      fun d e => by simp [hear] at e, fun d b e => by simp [hear] at e, ?_, ?_, ?_,
      ?_, ?_, h.barred⟩
    · simp only [hear]; split
      · exact Nat.le_refl _
      · exact h.prep
    · intro n m
      cases k : a.stale
      · simp only [hear, k, Bool.false_eq_true, ↓reduceIte] at m ⊢; exact h.stales n m
      · have := v k
        simp only [hear, k, ↓reduceIte, List.mem_cons] at m ⊢
        rcases m with rfl | m
        · exact this.2
        · have := h.stales n m; omega
    · cases k : a.stale
      · simp only [hear, k, Bool.false_eq_true, ↓reduceIte]; exact h.rises
      · have := v k
        simp only [hear, k, ↓reduceIte, List.pairwise_cons]
        exact ⟨fun n m => by have := h.stales n m; omega, h.rises⟩
    · have := h.runs; simp only [owed, left, hw, hear] at this ⊢; exact this
    · have b := Size.reach_pays h.burnt (Nat.le_add_right _ a.outs.length)
      simp only [hear, List.length_append]
      cases q : a.stale
      · exact Size.filed_pays b (w q)
      · exact b
    · have b := h.sentBy
      have p := h.prep
      rw [hw, Wire.carries] at b
      simp only [hear, List.length_append, Wire.carries, Nat.add_zero]
      cases q : a.stale
      · exact Size.filed_bears b x5 (w q) (by omega)
      · have v := v q
        exact Size.stale_bears b (by omega) (by omega)
  | close =>
    have grow : ∀ {c}, Good s c →
        Good { s with wire := .idle, strays := left s, unheard := s.unheard + s.wire.carries } c := fun g =>
      good_grow g (Nat.le_refl _) (Nat.le_refl _) (fun _ m => Or.inl m)
    refine ⟨h.known, h.filed, h.prep, fun c m => grow ?_, fun c e => by simp at e,
      fun c a e => by simp at e, h.stales, h.rises, ?_, h.burnt, ?_, h.barred⟩
    · cases k : s.wire <;> simp only [left, k] at m
      · exact h.strays c m
      · rcases List.mem_cons.mp m with rfl | m
        · exact (h.sent _ k).1
        · exact h.strays c m
      · exact h.strays c m
    · have := h.runs; simp only [owed, left] at this ⊢; exact this
    · have := h.sentBy
      cases k : s.size <;> simp only [Size.bears, Wire.carries, k] at this ⊢ <;> omega

theorem reach_inv (h : Reach s) : Inv s := by
  induction h with
  | init => exact ⟨rfl, Nat.le_refl _, Nat.le_refl _, by simp [init], by simp [init],
      by simp [init], by simp [init], by simp [init], by simp [init, owed, left],
      by simp [init, Size.pays], by simp [init, Size.bears], by simp [init]⟩
  | step _ st ih => exact step_inv ih st

/-- What the device knows of its records is their receipts. -/
theorem known_true (h : Reach s) : s.known <+: s.receipts := by
  rw [(reach_inv h).known]; exact List.take_prefix _ _

/-- A receipt never changes, and each counter is filed once, in order. -/
theorem filed_order (st : Step s t) : ∃ new, t.receipts = s.receipts ++ new := by
  cases st with
  | run _ new => exact ⟨new, rfl⟩
  | stray _ _ _ new => exact ⟨new, rfl⟩
  | _ => exact ⟨[], (List.append_nil _).symm⟩

/-- No call, whatever session sent it and whenever it runs, starts past the writer's next. -/
theorem calls_reach (h : Reach s) : ∀ c ∈ left s, c.lo ≤ s.receipts.length := by
  have i := reach_inv h
  intro c m
  cases k : s.wire <;> simp only [left, k] at m
  · exact (i.strays c m).reach
  · rcases List.mem_cons.mp m with rfl | m
    · exact (i.sent _ k).1.reach
    · exact (i.strays c m).reach
  · exact (i.strays c m).reach

/-- An answer heard settles a record, or was `stale` and prepares everything made. -/
theorem heard_moves (h : Reach s) (hw : s.wire = .told c a) :
    s.known.length < (hear s c a).known.length ∨ (a.stale = true ∧ (hear s c a).prep = s.made) := by
  cases k : a.stale
  · have := ((reach_inv h).told c a hw).2.2.1 k
    left; simp only [hear, List.length_append]; omega
  · right; simp [hear, k]

/-- Each `stale` heard names a later record than the one before, one made since. -/
theorem stale_rises (h : Reach s) : s.stales.Pairwise (· > ·) ∧ ∀ n ∈ s.stales, n < s.prep :=
  ⟨(reach_inv h).rises, (reach_inv h).stales⟩

/-- The handlers run by pushes that answer: one a filed record, and at most one more a push. -/
theorem runs_bound (h : Reach s) : s.runs ≤ s.receipts.length + s.pushes := by
  have := (reach_inv h).runs; omega

/-- The handlers run by pushes that fail whole: at most two a record made, and one more each time a
record sent alone fails. A push that fails is followed by none more than half its size until all it
carried is filed, so what one record's failures cost is a halving sum. -/
theorem burnt_bound (h : Reach s) : s.burnt ≤ 2 * s.made + s.lone := by
  have i := reach_inv h
  have := i.burnt; have := known_le i; have := i.filed
  cases k : s.size <;> simp only [Size.pays, k] at * <;> omega

/-- The records every push carried: at most seven a record made, whatever stops a push partway and
however often, and those of pushes that carried one record and failed, or went unheard. -/
theorem sent_bound (h : Reach s) : s.sent ≤ 7 * s.made + s.lone + s.unheard + s.wire.carries := by
  have i := reach_inv h
  have := i.sentBy; have := known_le i; have := i.filed; have := i.prep
  cases k : s.size <;> simp only [Size.bears, k] at * <;> omega

/-- Every push carries a record, so the pushes end with the records: no backlog keeps a device
halving and doubling. -/
theorem pushes_bound (h : Reach s) :
    s.pushes ≤ 7 * s.made + s.lone + s.unheard + s.wire.carries := by
  refine Nat.le_trans ?_ (sent_bound h)
  induction h with
  | init => exact Nat.le_refl _
  | step _ st ih => cases st <;> simp only [Embedded.Batched.hear] at * <;> omega

/-- While a record waits and no push is out, a push may carry it: the limit is never none. -/
theorem admits_one (h : Reach s) : s.size.admits 1 := by
  have := (reach_inv h).burnt
  cases k : s.size <;> simp only [Size.pays, Size.admits, k] at * <;> omega

/-- A call that is no record waits until every record made before it is filed, and no record made
after it is filed before it runs. -/
theorem barred_order (h : Reach s) : ∀ b ∈ s.bars, s.receipts.length ≤ b :=
  fun b m => ((reach_inv h).barred b m).1

/-! ## The read -/

/-- The row's follow: the version landed; the read out and the one version to ask for after it; or,
its kept folds not reaching, one run of its page's query apart from the standing page that names the
field, ended by its first answer; or, that run having returned the field no more, nothing out. -/
inductive Follow where
  | landed (v : Nat)
  | asked (v to : Nat) (next : Option Nat)
  | whole (v need : Nat)
  | gone (v : Nat)

/-- A page names version `p`. A page run answers in the session's order, so the one that answers the
field whole stands at or past every version a page named before it. -/
def Follow.page (p : Nat) : Follow → Follow
  | .landed v => if p ≤ v then .landed v else .asked v p none
  | .asked v to next => if p ≤ to then .asked v to next else .asked v to (some (max p (next.getD 0)))
  | .whole v need => .whole v (max p need)
  | .gone v => .asked v p none

/-- The device's own fold lands from a page without a read, one standing or not. Any `q` here; in the
product a fold lands so only by its key at exactly the version after the device's (T-01a2a0bd). -/
def Follow.own (q : Nat) : Follow → Follow
  | .landed v => .landed (max v q)
  | .asked v to next => .asked (max v q) to next
  | .whole v need => .whole (max v q) need
  | .gone v => .gone v

/-- What is out answers. A read lands the version it was asked for where the kept folds reach
(`kept`), else it is `renew` and the field goes whole with its page, which stands `more` past what
was needed. An answer the device is past already moves it nowhere. -/
def Follow.answer (kept : Bool) (more : Nat) : Follow → Follow
  | .landed v => .landed v
  | .asked v to next =>
    if kept then
      match next with
      | none => .landed (max v to)
      | some n => if n ≤ max v to then .landed (max v to) else .asked (max v to) n none
    else .whole v (max to (next.getD 0))
  | .whole v need => .landed (max v (need + more))
  | .gone v => .gone v

/-- The page's own run returns the row or the field no more: barred, deleted or off the page. -/
def Follow.lose : Follow → Follow
  | .whole v _ => .gone v
  | f => f

def Follow.at : Follow → Nat
  | .landed v => v
  | .asked v _ _ => v
  | .whole v _ => v
  | .gone v => v

inductive Event where
  | page (p : Nat)
  | own (q : Nat)
  | answer (kept : Bool) (more : Nat)
  | lose

def Follow.on (f : Follow) : Event → Follow
  | .page p => f.page p
  | .own q => f.own q
  | .answer kept more => f.answer kept more
  | .lose => f.lose

def answers (es : List Event) : Nat := es.countP fun | .answer .. => true | _ => false

/-- `p` is landed within `k` answers. -/
def Due (f : Follow) (p k : Nat) : Prop :=
  p ≤ f.at ∨ (match f with
    | .landed _ => False
    | .asked _ to next => (p ≤ to ∧ 2 ≤ k) ∨ (p ≤ next.getD 0 ∧ 3 ≤ k)
    | .whole _ need => p ≤ need ∧ 1 ≤ k
    | .gone _ => False)

theorem due_page (f : Follow) (p : Nat) : Due (f.page p) p 3 := by
  cases f with
  | landed v => simp only [Follow.page]; split <;> simp_all [Due, Follow.at]
  | asked v to next =>
    simp only [Follow.page]; split
    · simp_all [Due]
    · simp only [Due, Option.getD_some]; right; right; omega
  | whole v need => simp only [Follow.page, Due]; right; omega
  | gone v => simp [Follow.page, Due]

theorem due_later (h : Due f p k) (q : Nat) : Due (f.page q) p k := by
  cases f with
  | landed v =>
    simp only [Due, Follow.at, or_false] at h
    simp only [Follow.page]; split <;> simp [Due, Follow.at, h]
  | asked v to next =>
    simp only [Follow.page]; split
    · exact h
    · simp only [Due, Follow.at, Option.getD_some] at h ⊢
      rcases h with h | h | h
      · exact Or.inl h
      · exact Or.inr (Or.inl h)
      · exact Or.inr (Or.inr ⟨by omega, h.2⟩)
  | whole v need => simp only [Due, Follow.at, Follow.page] at h ⊢; omega
  | gone v => simp only [Due, Follow.at, Follow.page, or_false] at h ⊢; exact Or.inl h

theorem due_own (h : Due f p k) (q : Nat) : Due (f.own q) p k := by
  cases f <;> simp only [Due, Follow.at, Follow.own, or_false] at h ⊢ <;> omega

theorem due_answer (h : Due f p (k + 1)) (kept : Bool) (more : Nat) :
    Due (f.answer kept more) p k := by
  cases f with
  | landed v => simpa [Due, Follow.at, Follow.answer] using h
  | whole v need => simp only [Due, Follow.at, Follow.answer, or_false] at h ⊢; omega
  | gone v => simpa [Due, Follow.at, Follow.answer] using h
  | asked v to next =>
    cases kept with
    | false => simp only [Follow.answer, Bool.false_eq_true, ↓reduceIte, Due, Follow.at] at h ⊢; omega
    | true =>
      cases next with
      | none =>
        simp only [Due, Follow.at, Follow.answer, Option.getD_none, or_false, ↓reduceIte] at h ⊢
        omega
      | some n =>
        simp only [Follow.answer, ↓reduceIte]; split <;>
          simp only [Due, Follow.at, Option.getD_some, Option.getD_none, or_false] at h ⊢ <;> omega

theorem due_run (es : List Event) : ∀ {f : Follow} {k : Nat}, Event.lose ∉ es → Due f p k →
    k ≤ answers es → p ≤ (es.foldl Follow.on f).at := by
  induction es with
  | nil =>
    intro f k _ h e; simp only [answers, List.countP_nil, Nat.le_zero] at e; subst e
    cases f <;> simp_all [Due]
  | cons x es ih =>
    intro f k l h e
    have ih := fun {f k} => @ih f k fun m => l (List.mem_cons_of_mem _ m)
    cases x with
    | lose => exact absurd (List.mem_cons_self ..) l
    | page q => exact ih (due_later h q) (by simpa [answers] using e)
    | own q => exact ih (due_own h q) (by simpa [answers] using e)
    | answer kept more =>
      cases k with
      | zero =>
        have h0 : p ≤ f.at := by cases f <;> simp_all [Due]
        exact ih (k := 0) (due_answer (Or.inl h0) kept more) (Nat.zero_le _)
      | succ k => exact ih (due_answer h kept more) (by simp [answers] at e ⊢; omega)

/-- The version a page names is landed by the third answer after it, whichever reads are `renew`,
whatever pages come between and however far the head has gone, while the page returns the field. -/
theorem lands_in_three (f : Follow) (p : Nat) (es : List Event) (l : Event.lose ∉ es)
    (h : 3 ≤ answers es) :
    p ≤ (es.foldl Follow.on (f.page p)).at :=
  due_run es l (due_page f p) h

/-- A follow whose page returns the field no more stands where it was, and only a page that names a
version of it again asks. -/
theorem gone_ends (v : Nat) (es : List Event) (h : ∀ p, Event.page p ∉ es) :
    es.foldl Follow.on (.gone v) = .gone v := by
  induction es with
  | nil => rfl
  | cons x es ih =>
    have ih := ih fun p m => h p (List.mem_cons_of_mem _ m)
    cases x with
    | page p => exact absurd (List.mem_cons_self ..) (h p)
    | _ => exact ih

/-- Main's rule: a read is answered only while the head stands where its page did, else `renew`,
and is asked again under the newest page. One round: a page names the head, one more fold lands
before the read does. -/
def round (s : Nat × Nat) : Nat × Nat :=
  let (landed, head) := s
  let asked := head
  let head := head + 1
  (if head = asked then asked else landed, head)

def rounds : Nat → Nat × Nat → Nat × Nat
  | 0, s => s
  | n + 1, s => rounds n (round s)

/-- So a reader lands nothing while one fold comes in each of its rounds, however many. -/
theorem head_starves (n v h : Nat) : (rounds n (v, h)).1 = v := by
  induction n generalizing h with
  | zero => rfl
  | succ n ih => simp only [rounds, round]; rw [ite_eq_right (by omega)]; exact ih _

end Embedded.Batched
