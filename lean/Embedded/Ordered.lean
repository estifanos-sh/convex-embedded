/-!
# A push waits for the sender records it seals under

The executable model of `docs/spec/sync/keys.yaml, Ordered` as a device's store and driver keep it
(`crates/kernel/src/sealer/keys/seals.rs`, `Keys::drawn`; `crates/remote/src/driver/dispatch.rs`,
`unordered`): a run that seals draws its device's sender record, which its own commit keeps among
the unanswered records, ahead of the commit that queues the run's push; the driver sends the
queue's front unless an unanswered record blocks it, one whose handle a sealed value the push
carries or a sealed file it names begins with, and whose root no carrier the push holds bears
(Borne); and an append's answer, successful or final, ends the record it carried.

The process can end between the two commits: the record is kept and the push it was drawn for is
not (`crash`). The store keeps what its commits wrote and the run's memory goes; a reopen serves on
from the store.

A handle is the first 8 bytes of a sender key's id, a function of the key (`h`), so two keys may
share one. What is proved: a record blocks only a push sealing under a key whose handle is its own
(`blocks_handle`), so under an injective handle only a push sealing under its own key
(`blocks_own`), and a leftover record that no queued push seals under holds none of them
(`leftover_idle`); a record answered blocks nothing (`answered_releases`), and nothing brings it
back while no run draws its key again, as a fresh key never is (`answered_stays`); and the crash
between the two commits is reachable, leaving the record kept and no push sealing under it
(`crashed`). Under a handle two keys share, a leftover record does hold a push sealing under the
other key until the leftover is answered (`collided_holds`): a wait its answer ends, never a
refusal.
-/

namespace Embedded.Ordered

/-- A sender record: its key's id and the root of the audience it is filed under. -/
structure Rec where
  key : Nat
  root : Nat
deriving DecidableEq, Repr

/-- A queued push: the keys its sealed values and the sealed files it names are sealed under, and
the roots whose carrier it holds (Borne). -/
structure Push where
  keys : List Nat
  carries : List Nat
deriving DecidableEq, Repr

structure State where
  /-- The store's unanswered records. -/
  unsent : List Rec
  /-- The store's queued pushes, front first. -/
  queue : List Push
  /-- The push of the run sealing now, before its commit: memory alone. -/
  run : Option Push
  sent : List Push
  live : Bool
deriving DecidableEq, Repr

/-- Whether `r` holds `p`: a key `p` seals under shares `r`'s handle, and `p` holds no carrier of
`r`'s root. -/
def blocks (h : Nat → Nat) (r : Rec) (p : Push) : Bool :=
  (p.keys.map h).contains (h r.key) && !p.carries.contains r.root

def held (h : Nat → Nat) (s : State) (p : Push) : Bool := s.unsent.any (blocks h · p)

inductive Event where
  /-- A run begins, to queue `p` once it commits. -/
  | begin (p : Push)
  /-- The run draws `r`, kept by a commit of its own. -/
  | draw (r : Rec)
  /-- The run's commit queues its push. -/
  | commit
  /-- The process ends: the run goes, the store stays. -/
  | crash
  | reopen
  /-- The deployment answers the append carrying the record of key `k`, successfully or finally. -/
  | answer (k : Nat)
  /-- The driver sends the queue's front unless a record holds it. -/
  | dispatch
deriving DecidableEq, Repr

def step (h : Nat → Nat) (s : State) : Event → State
  | .begin p => if s.live then { s with run := some p } else s
  | .draw r => if s.live && s.run.isSome then { s with unsent := s.unsent ++ [r] } else s
  | .commit =>
    match s.run with
    | some p => if s.live then { s with queue := s.queue ++ [p], run := none } else s
    | none => s
  | .crash => { s with run := none, live := false }
  | .reopen => { s with live := true }
  | .answer k => if s.live then { s with unsent := s.unsent.filter (·.key != k) } else s
  | .dispatch =>
    match s.queue with
    | p :: ps => if s.live && !held h s p then { s with queue := ps, sent := s.sent ++ [p] } else s
    | [] => s

def run (h : Nat → Nat) (s : State) (es : List Event) : State := es.foldl (step h) s

def start : State := ⟨[], [], none, [], true⟩

theorem blocks_handle (h : Nat → Nat) (r : Rec) (p : Push) (b : blocks h r p = true) :
    ∃ k ∈ p.keys, h k = h r.key := by
  simp [blocks] at b
  obtain ⟨⟨k, hk, e⟩, _⟩ := b
  exact ⟨k, hk, e⟩

theorem blocks_own (h : Nat → Nat) (inj : ∀ a b, h a = h b → a = b) (r : Rec) (p : Push)
    (b : blocks h r p = true) : r.key ∈ p.keys := by
  obtain ⟨k, hk, e⟩ := blocks_handle h r p b
  exact inj k r.key e ▸ hk

theorem leftover_idle (h : Nat → Nat) (inj : ∀ a b, h a = h b → a = b) (s : State) (r : Rec)
    (idle : ∀ p ∈ s.queue, r.key ∉ p.keys) : ∀ p ∈ s.queue, blocks h r p = false := by
  intro p hp
  cases b : blocks h r p
  · rfl
  · exact absurd (blocks_own h inj r p b) (idle p hp)

theorem answered_releases (h : Nat → Nat) (s : State) (k : Nat) (l : s.live = true) :
    ∀ r ∈ (step h s (.answer k)).unsent, r.key ≠ k := by
  intro r hr
  simp [step, l, List.mem_filter] at hr
  exact hr.2

theorem step_stays (h : Nat → Nat) (s : State) (e : Event) (k : Nat)
    (fresh : ∀ r, e = .draw r → r.key ≠ k) (gone : ∀ r ∈ s.unsent, r.key ≠ k) :
    ∀ r ∈ (step h s e).unsent, r.key ≠ k := by
  intro r hr
  cases e with
  | begin p => simp only [step] at hr; split at hr <;> exact gone r hr
  | draw d =>
    simp only [step] at hr
    split at hr
    · rcases List.mem_append.1 hr with m | m
      · exact gone r m
      · simp at m; subst m; exact fresh r rfl
    · exact gone r hr
  | commit =>
    simp only [step] at hr
    split at hr
    · split at hr <;> exact gone r hr
    · exact gone r hr
  | crash => exact gone r hr
  | reopen => exact gone r hr
  | answer a =>
    simp only [step] at hr
    split at hr
    · exact gone r (List.mem_filter.1 hr).1
    · exact gone r hr
  | dispatch =>
    simp only [step] at hr
    split at hr
    · split at hr <;> exact gone r hr
    · exact gone r hr

theorem answered_stays (h : Nat → Nat) (s : State) (es : List Event) (k : Nat)
    (fresh : ∀ e ∈ es, ∀ r, e = .draw r → r.key ≠ k) (gone : ∀ r ∈ s.unsent, r.key ≠ k) :
    ∀ r ∈ (run h s es).unsent, r.key ≠ k := by
  induction es generalizing s with
  | nil => exact gone
  | cons e es ih =>
    exact ih (step h s e) (fun e' m => fresh e' (List.mem_cons_of_mem e m))
      (step_stays h s e k (fresh e List.mem_cons_self) gone)

/-- The run that crashed between its two commits: the record kept, no push sealing under it, and a
later push sealing under another key goes out past it under an injective handle. -/
theorem crashed :
    let r : Rec := ⟨0, 0⟩
    let s := run id start [.begin ⟨[0], []⟩, .draw r, .crash, .reopen]
    s.unsent = [r] ∧ s.queue = [] ∧ s.run = none ∧
      (run id s [.begin ⟨[1], []⟩, .draw ⟨1, 0⟩, .commit, .answer 1, .dispatch]).sent =
        [⟨[1], []⟩] := by
  decide

/-- Under a handle keys 0 and 1 share, the leftover of key 0 holds the push sealing under key 1
until its own answer, and that push then goes out. -/
theorem collided_holds :
    let h : Nat → Nat := fun _ => 0
    let s := run h start
      [.begin ⟨[0], []⟩, .draw ⟨0, 0⟩, .crash, .reopen,
        .begin ⟨[1], []⟩, .draw ⟨1, 0⟩, .commit, .answer 1, .dispatch]
    s.sent = [] ∧ s.queue = [⟨[1], []⟩] ∧ (run h s [.answer 0, .dispatch]).sent = [⟨[1], []⟩] := by
  decide

end Embedded.Ordered
