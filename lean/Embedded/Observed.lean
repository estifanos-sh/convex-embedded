/-!
# A peers report sent as the rooms that moved reads as the whole one

The model of `docs/spec/sync/peers.yaml, Observed` and `docs/spec/runtime/client.yaml, Reports`. A
core holds its rooms, each room's part a value, and `dirty`, the rooms lent since its last report.
A turn's end sends `whole`, every room, as the first report since its host began to observe, and
`moved`, the dirty rooms alone, after it. The host keeps no report: it forwards each frame to the
readers observing, and a reader folds the frames it hears. An observation is an input the core has
yet to hear, and a frame may be under way at both hops, so a reader can leave and return between
two reports it never saw.

Two rules keep a fold whole: a reader that begins to observe begins the core's observation again,
so a whole report follows, and the host forwards a reader no `moved` until a whole one since it
began (`ready`).

`genuine` is the ask: a reader shows only what the core reported, never the rooms of two reports
together. `converged`: once nothing is under way, an observing reader shows the core's last report,
and `answered`: a core one waits on will report. `cost`: a report after the first carries the rooms
lent since the last, whatever the number held. `mixes` is the design without the second rule: a
`moved` under way as a reader returns lands on the copy it left with, and shows rooms no report
held.
-/

namespace Embedded.Observed

abbrev Rooms := Nat → Option Nat

def set (r : Rooms) (c : Nat × Option Nat) : Rooms := fun k => if k = c.1 then c.2 else r k

def fold (r : Rooms) (cs : List (Nat × Option Nat)) : Rooms := cs.foldl set r

inductive Frame where
  | whole (rooms : Rooms)
  | moved (changes : List (Nat × Option Nat))

def take : Option Rooms → Frame → Option Rooms
  | _, .whole r => some r
  | some r, .moved cs => some (fold r cs)
  | none, .moved _ => none

def run (v : Option Rooms) (q : List Frame) : Option Rooms := q.foldl take v

inductive Mode where
  | off
  | fresh
  | sent (rooms : Rooms)

def hear : Mode → Bool → Mode
  | _, false => .off
  | .off, true => .fresh
  | m, true => m

structure World where
  core : Rooms
  dirty : List Nat
  mode : Mode
  /-- Observations the core has yet to hear. -/
  asks : List Bool
  /-- Reports the host has yet to hear. -/
  out : List Frame
  /-- What the reports the host heard fold to, which the host itself never keeps. -/
  heard : Option Rooms
  /-- The readers beside the one followed. -/
  others : Nat
  on : Bool
  /-- Whether the host forwarded the reader a whole report since it began. -/
  ready : Bool
  /-- Frames the reader has yet to hear. -/
  wire : List Frame
  view : Option Rooms
  /-- Every report the core made. -/
  told : Rooms → Prop

def report (w : World) : Frame :=
  .moved (w.dirty.map fun k => (k, w.core k))

/-- What a reader's beginning asks of the core, beside `n` others: an observation, ended first
where one stands. -/
def begins : Nat → List Bool
  | 0 => [true]
  | _ => [false, true]

/-- What the host does with a frame: the reader's gate, and whether it forwards. -/
def gate : Bool → Bool → Frame → Bool × Bool
  | false, r, _ => (r, false)
  | true, _, .whole _ => (true, true)
  | true, r, .moved _ => (r, r)

inductive Op : World → World → Prop where
  | write {w : World} (k : Nat) (v : Option Nat) :
      Op w { w with core := set w.core (k, v), dirty := k :: w.dirty }
  | first {w : World} : w.mode = .fresh →
      Op w { w with
        dirty := [], mode := .sent w.core, out := w.out ++ [.whole w.core]
        told := fun r => w.told r ∨ r = w.core }
  | next {w : World} {s : Rooms} : w.mode = .sent s →
      Op w { w with
        dirty := [], mode := .sent w.core, out := w.out ++ [report w]
        told := fun r => w.told r ∨ r = w.core }
  | hears {w : World} {b : Bool} {asks : List Bool} : w.asks = b :: asks →
      Op w { w with mode := hear w.mode b, asks := asks }
  | join {w : World} : w.on = false →
      Op w { w with on := true, ready := false, asks := w.asks ++ begins w.others }
  | leave {w : World} : w.on = true →
      Op w { w with
        on := false, ready := false
        asks := if w.others = 0 then w.asks ++ [false] else w.asks }
  | other {w : World} :
      Op w { w with
        others := w.others + 1, asks := w.asks ++ begins (w.others + w.on.toNat) }
  | fewer {w : World} {n : Nat} : w.others = n + 1 →
      Op w { w with
        others := n
        asks := if n + w.on.toNat = 0 then w.asks ++ [false] else w.asks }
  | hands {w : World} {f : Frame} {out : List Frame} : w.out = f :: out →
      Op w { w with
        out := out
        heard := take w.heard f
        ready := (gate w.on w.ready f).1
        wire := if (gate w.on w.ready f).2 then w.wire ++ [f] else w.wire }
  | read {w : World} {f : Frame} {wire : List Frame} : w.wire = f :: wire →
      Op w { w with wire := wire, view := take w.view f }

inductive Reach : World → Prop where
  | init (core : Rooms) :
      Reach ⟨core, [], .off, [], [], none, 0, false, false, [], none, fun _ => False⟩
  | op {v w : World} : Reach v → Op v w → Reach w

/-- Every report a fold of `q` onto `v` passes through is one the core made. -/
def Good (told : Rooms → Prop) : Option Rooms → List Frame → Prop
  | v, [] => ∀ r, v = some r → told r
  | v, f :: q => (∀ r, v = some r → told r) ∧ Good told (take v f) q

theorem Good.here {t v q} (g : Good t v q) : ∀ r, v = some r → t r := by
  cases q with
  | nil => exact g
  | cons _ _ => exact g.1

theorem Good.mono {t u : Rooms → Prop} (h : ∀ r, t r → u r) {v q} (g : Good t v q) :
    Good u v q := by
  induction q generalizing v with
  | nil => exact fun r e => h r (g r e)
  | cons f q ih => exact ⟨fun r e => h r (g.1 r e), ih g.2⟩

theorem Good.push {t v q f} (g : Good t v q)
    (h : ∀ r, take (run v q) f = some r → t r) : Good t v (q ++ [f]) := by
  induction q generalizing v with
  | nil => exact ⟨g, h⟩
  | cons e q ih => exact ⟨g.1, ih g.2 h⟩

theorem run_push (v q f) : run v (q ++ [f]) = take (run v q) f := by simp [run]

theorem fold_at (r : Rooms) (core : Rooms) (ks : List Nat) (k : Nat) :
    fold r (ks.map fun k => (k, core k)) k = if k ∈ ks then core k else r k := by
  induction ks generalizing r with
  | nil => simp [fold]
  | cons a ks ih =>
    have := ih (set r (a, core a))
    simp only [fold, List.map_cons, List.foldl_cons] at this ⊢
    rw [this]
    by_cases h : k ∈ ks
    · simp [h]
    · by_cases e : k = a
      · subst e; simp [set]
      · simp [h, e, set]

theorem awake {m n : Mode} (hm : m ≠ .off) (hn : n ≠ .off) (asks : List Bool) :
    asks.foldl hear m = .off ↔ asks.foldl hear n = .off := by
  induction asks generalizing m n with
  | nil => simp [hm, hn]
  | cons b l ih =>
    cases b with
    | false => simp [hear]
    | true =>
      have k : ∀ {x : Mode}, x ≠ .off → hear x true = x := by
        intro x h; cases x <;> simp_all [hear]
      simpa [k hm, k hn] using ih hm hn

def total (w : World) : Nat := w.others + w.on.toNat

/-- A whole report is still to come: the core has one to make once it hears, or it is under way. -/
def Owes (w : World) : Prop :=
  (∀ s, w.mode ≠ .sent s) ∨ false ∈ w.asks ∨ ∃ r, Frame.whole r ∈ w.out

structure Inv (w : World) : Prop where
  /-- The core's last report differs from its rooms only where lent. -/
  lent : ∀ s, w.mode = .sent s → ∀ k, k ∉ w.dirty → w.core k = s k
  /-- What the host heard and is yet to hear folds to the core's last report. -/
  chain : ∀ s, w.mode = .sent s → run w.heard w.out = some s
  /-- What the core has yet to hear leaves it observed as its readers are. -/
  asked : w.asks.foldl hear w.mode = .off ↔ total w = 0
  source : Good w.told w.heard w.out
  shown : Good w.told w.view w.wire
  /-- A ready reader's fold ends where the host's hearing has. -/
  level : w.ready = true → ∃ h, w.heard = some h ∧ run w.view w.wire = some h
  owes : w.on = true → w.ready = false → Owes w
  gated : w.ready = true → w.on = true

theorem begins_on (m : Mode) (n : Nat) : (begins n).foldl hear m ≠ .off := by
  cases n <;> cases m <;> simp [begins, hear]

theorem inv_init (core : Rooms) :
    Inv ⟨core, [], .off, [], [], none, 0, false, false, [], none, fun _ => False⟩ := by
  constructor <;> simp [total, Good]

theorem hears_off {asks : List Bool} {s : Rooms}
    (h : asks.foldl hear (.sent s) = .off) : false ∈ asks := by
  induction asks with
  | nil => simp at h
  | cons b l ih =>
    cases b with
    | false => simp
    | true => exact List.mem_cons_of_mem _ (ih (by simpa [hear] using h))

theorem op_inv {v w : World} (i : Inv v) (o : Op v w) : Inv w := by
  obtain ⟨lent, chain, asked, source, shown, level, owes, gated⟩ := i
  have weak : ∀ r, v.told r → v.told r ∨ r = v.core := fun _ => Or.inl
  cases o with
  | write k x =>
    refine ⟨fun s e j h => ?_, chain, asked, source, shown, level, owes, gated⟩
    simp only [List.mem_cons, not_or] at h
    simp only [set, h.1, ite_false]
    exact lent s e j h.2
  | first m =>
    refine ⟨fun s e _ _ => by cases e; rfl, fun s e => ?_, ?_, ?_, shown.mono weak, level,
      fun _ _ => Or.inr (Or.inr ⟨v.core, by simp⟩), gated⟩
    · cases e; simp [run_push, take]
    · exact (awake (by simp) (by simp [m]) v.asks).trans asked
    · exact (source.mono weak).push fun r e => by
        simp only [take, Option.some.injEq] at e; exact Or.inr e.symm
  | @next s m =>
    have whole : fold s (v.dirty.map fun k => (k, v.core k)) = v.core := by
      funext k
      rw [fold_at]
      by_cases h : k ∈ v.dirty
      · simp [h]
      · simp [h, lent s m k h]
    refine ⟨fun s e _ _ => by cases e; rfl, fun s' e => ?_, ?_, ?_, shown.mono weak, level,
      fun on r => ?_, gated⟩
    · cases e; simp [run_push, chain s m, report, take, whole]
    · exact (awake (by simp) (by simp [m]) v.asks).trans asked
    · refine (source.mono weak).push fun r e => ?_
      simp only [chain s m, report, take, whole, Option.some.injEq] at e
      exact Or.inr e.symm
    · rcases owes on r with h | h | ⟨x, h⟩
      · exact absurd m (h s)
      · exact Or.inr (Or.inl h)
      · exact Or.inr (Or.inr ⟨x, by simp [h]⟩)
  | @hears b asks e =>
    have kept : ∀ {s}, hear v.mode b = .sent s → v.mode = .sent s := by
      intro s m
      cases b with
      | false => simp [hear] at m
      | true => cases h : v.mode <;> simp_all [hear]
    refine ⟨fun s m => lent s (kept m), fun s m => chain s (kept m), ?_, source, shown, level,
      fun on r => ?_, gated⟩
    · rw [e] at asked; exact asked
    · rcases owes on r with h | h | h
      · exact Or.inl fun s m => h s (kept m)
      · cases b with
        | false => exact Or.inl fun s m => by simp [hear] at m
        | true => exact Or.inr (Or.inl (by simpa [e] using h))
      · exact Or.inr (Or.inr h)
  | join off =>
    refine ⟨lent, chain, ?_, source, shown, fun r => by simp at r, fun _ _ => ?_, fun _ => rfl⟩
    · simp [List.foldl_append, begins_on, total]
    · by_cases n : v.others = 0
      · cases m : v.mode with
        | off => exact Or.inl fun s h => by simp at h
        | fresh => exact Or.inl fun s h => by simp at h
        | sent s =>
          have := asked.2 (by simp [total, n, off])
          rw [m] at this
          exact Or.inr (Or.inl (by simp [hears_off this]))
      · obtain ⟨k, e⟩ := Nat.exists_eq_succ_of_ne_zero n
        exact Or.inr (Or.inl (by simp [e, begins]))
  | leave on =>
    refine ⟨lent, chain, ?_, source, shown, fun r => by simp at r, fun o => by simp at o,
      fun r => by simp at r⟩
    by_cases n : v.others = 0
    · simp [n, List.foldl_append, hear, total]
    · simp only [n, ite_false]; rw [asked]; simp [total, on]; omega
  | other =>
    refine ⟨lent, chain, ?_, source, shown, level, fun on r => ?_, gated⟩
    · simp [List.foldl_append, begins_on, total]
    · rcases owes on r with h | h | h
      · exact Or.inl h
      · exact Or.inr (Or.inl (by simp [h]))
      · exact Or.inr (Or.inr h)
  | @fewer n e =>
    refine ⟨lent, chain, ?_, source, shown, level, fun on r => ?_, gated⟩
    · by_cases z : n + v.on.toNat = 0
      · simp only [z, ite_true, List.foldl_append, List.foldl_cons, List.foldl_nil, total]
        simp [hear]
      · have t : total v ≠ 0 := by simp only [total, e]; omega
        simp only [z, ite_false, total, iff_false]
        exact fun h => t (asked.1 h)
    · rcases owes on r with h | h | h
      · exact Or.inl h
      · refine Or.inr (Or.inl ?_)
        show false ∈ (if n + v.on.toNat = 0 then v.asks ++ [false] else v.asks)
        split <;> simp [h]
      · exact Or.inr (Or.inr h)
  | @hands f out e =>
    rw [e] at source
    have told := source.2.here
    refine ⟨lent, fun s m => by simpa [e, run] using chain s m, asked, source.2, ?_, ?_, ?_, ?_⟩
    · by_cases g : (gate v.on v.ready f).2 = true
      · simp only [g, ite_true]
        refine shown.push fun r t => ?_
        cases f with
        | whole x => exact told r (by simpa [take] using t)
        | moved cs =>
          have rd : v.ready = true := by cases h : v.on <;> simp_all [gate]
          obtain ⟨h, a, b⟩ := level rd
          rw [b] at t
          exact told r (by rw [a]; exact t)
      · simpa [g] using shown
    · intro r
      cases on : v.on with
      | false => simp only [on, gate] at r; exact absurd (gated r) (by simp [on])
      | true =>
        cases f with
        | whole x => exact ⟨x, rfl, by simp [gate, run_push, take]⟩
        | moved cs =>
          have rd : v.ready = true := by simpa [on, gate] using r
          obtain ⟨h, a, b⟩ := level rd
          exact ⟨fold h cs, by simp [a, take], by simp [gate, rd, run_push, b, take]⟩
    · intro on r
      have on' : v.on = true := on
      cases f with
      | whole x => simp [on', gate] at r
      | moved cs =>
        have rd : v.ready = false := by simpa [on', gate] using r
        rcases owes on' rd with h | h | ⟨x, h⟩
        · exact Or.inl h
        · exact Or.inr (Or.inl h)
        · exact Or.inr (Or.inr ⟨x, by simpa [e] using h⟩)
    · intro r
      cases on : v.on with
      | true => rfl
      | false => simp only [on, gate] at r; exact absurd (gated r) (by simp [on])
  | @read f wire e =>
    rw [e] at shown
    refine ⟨lent, chain, asked, source, shown.2, fun r => ?_, owes, gated⟩
    obtain ⟨h, a, b⟩ := level r
    exact ⟨h, a, by simpa [e, run] using b⟩

theorem reach_inv {w : World} (r : Reach w) : Inv w := by
  induction r with
  | init core => exact inv_init core
  | op _ o ih => exact op_inv ih o

/-- A reader shows only a report the core made. -/
theorem genuine {w : World} (r : Reach w) : ∀ x, w.view = some x → w.told x :=
  (reach_inv r).shown.here

/-- With nothing under way an observing reader shows the core's last report. -/
theorem converged {w : World} (r : Reach w) (on : w.on = true) {s : Rooms}
    (m : w.mode = .sent s) (a : w.asks = []) (o : w.out = []) (q : w.wire = []) :
    w.view = some s := by
  have i := reach_inv r
  have h : w.heard = some s := by simpa [o, run] using i.chain s m
  cases g : w.ready with
  | true =>
    obtain ⟨x, e, f⟩ := i.level g
    rw [h] at e; cases e
    simpa [q, run] using f
  | false =>
    rcases i.owes on g with n | n | ⟨_, n⟩
    · exact absurd m (n s)
    · simp [a] at n
    · simp [o] at n

/-- A core that heard every observation and that a reader waits on reports at its next turn. -/
theorem answered {w : World} (r : Reach w) (on : w.on = true) (a : w.asks = []) :
    w.mode ≠ .off := by
  intro m
  have := (reach_inv r).asked.1 (by simp [a, m])
  simp [total, on] at this

def size (held : Nat) : Frame → Nat
  | .whole _ => held
  | .moved cs => cs.length

/-- A report after the first carries the rooms lent since the last, whatever the number held. -/
theorem cost (w : World) (held : Nat) : size held (report w) = w.dirty.length := by
  simp [size, report]

/-- A host with no gate: the reader left showing rooms 1 and 2 at 1, room 1 moved to 2 unseen, and
a `moved` of room 2 lands on its old copy, room 1 at 1 and room 2 at 2, which no report held. -/
theorem mixes : ∃ left missed : Rooms, ∃ cs : List (Nat × Option Nat),
    fold left cs ≠ left ∧ fold left cs ≠ missed ∧ fold left cs ≠ fold missed cs := by
  let left : Rooms := fun _ => some 1
  refine ⟨left, set left (1, some 2), [(2, some 2)], ?_, ?_, ?_⟩
  · intro h; have := congrFun h 2; simp [fold, set, left] at this
  · intro h; have := congrFun h 1; simp [fold, set, left] at this
  · intro h; have := congrFun h 1; simp [fold, set, left] at this

end Embedded.Observed
