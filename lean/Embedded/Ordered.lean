/-!
# A push waits for the sender records it seals under, and every such wait ends

The executable model of `docs/spec/sync/keys.yaml, Ordered` as a device's store and driver keep it
(`crates/kernel/src/sealer/keys/seals.rs`, `Keys::drawn`; `crates/kernel/src/sealer/keys/answers.rs`,
`append_answered`; `crates/remote/src/driver/dispatch.rs`, `unordered`): a run that seals draws its
device's sender record, which its own commit keeps among the device's unanswered records, ahead of
the commit that queues the run's push; the driver sends the queue's front unless a record blocks
it, one whose handle a sealed value the push carries or a sealed file it names begins with, and
whose root no carrier the push holds bears (Borne).

The deployment's answer to the append carrying a record is applied or final, read from its typed
reason, never its message: a malformed record, one under no sender id, a second record of one id
with other bytes, a caller never seated, or `removed`, the caller's seat left. Each ends the record
and so the hold: the push then meets the deployment's own check, which refuses it `moved` where its
sealed values name a record no generation seats, and its device keeps it as a rejected revision.
No refusal waits on a later event. An invitee draws no record before his `Invited` is answered,
as his device holds no Key of the audience until it is ordered and wrapped to him (`bench-core
scale reached`), and a device seals only under a generation the deployment ordered, a fresh root's
first Key aside, whose refusal (outrun or reaped) is final too; so no record is refused for a seat
or a generation a later answer brings.

A send lost in a crash is sent again on the reopen as the same bytes, which the deployment answers
as it answered the first (a second record of one id with the same bytes is that record), so a
record meets one distinct answer. The process can end between a run's two commits: the record is
kept and the push it was drawn for is not (`crash`).

What is proved. Every hold ends: any answer to a record's append ends it (`answered_releases`,
`terminates`), and a store holding no record holds no push (`unheld`), whose front goes out
(`unheld_sends`). No write is lost: no event but the driver's send takes a push off the queue
(`queue_kept`). None is retried forever: a push is sent again only on a `reseal` naming it, each
naming a newer generation (`Embedded.Resealed`). A record blocks only a push sealing under a key
whose handle is its own (`blocks_handle`), under an injective handle only a push sealing under its
own key (`blocks_own`), and a leftover record that no queued push seals under holds none of them
(`leftover_idle`); nothing brings an answered record back while no run draws its key again, as a
fresh key never is (`answered_stays`). Witnesses: the crash between the two commits (`crashed`); a
collided handle's leftover holding until its own answer (`collided_holds`); a final refusal
releasing the push to meet the deployment's check (`refused_releases`); and a push answered
`reseal` sealed again under the newest Key and sent once more once that Key's record is answered
(`resealed_sends`).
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
  id : Nat
  keys : List Nat
  carries : List Nat
deriving DecidableEq, Repr

/-- The deployment's typed answer to an append carrying a record. -/
inductive Answer where
  | applied
  /-- Malformed, under no sender id, a second record of one id, a caller never seated, or
  `removed`. -/
  | final
deriving DecidableEq, Repr

structure State where
  /-- The store's unanswered records. -/
  records : List Rec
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

def held (h : Nat → Nat) (s : State) (p : Push) : Bool := s.records.any (blocks h · p)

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
  /-- The deployment answers the append carrying the record of key `k`. -/
  | answer (k : Nat) (a : Answer)
  /-- The deployment answers the sent push `id` `reseal`, naming a generation whose Key `k`, of
  root `root`, seats the account: the device seals that push again under `k` in one commit that
  draws `k`'s record and puts it back at the queue's front (`Embedded.Resealed`); an answer
  repeated while that push is queued again changes nothing. -/
  | reseal (id k root : Nat)
  /-- The driver sends the queue's front unless a record holds it. -/
  | dispatch
deriving DecidableEq, Repr

def step (h : Nat → Nat) (s : State) : Event → State
  | .begin p => if s.live then { s with run := some p } else s
  | .draw r =>
    if s.live && s.run.isSome then { s with records := s.records ++ [r] } else s
  | .commit =>
    match s.run with
    | some p => if s.live then { s with queue := s.queue ++ [p], run := none } else s
    | none => s
  | .crash => { s with run := none, live := false }
  | .reopen => { s with live := true }
  | .answer k _ =>
    if s.live then
      { s with records := s.records.filter (·.key != k) }
    else s
  | .reseal id k root =>
    match s.sent.find? (·.id = id) with
    | some p =>
      if s.live && !s.queue.any (·.id = id) then
        { s with queue := { p with keys := [k] } :: s.queue,
                 records := s.records ++ [⟨k, root⟩] }
      else s
    | none => s
  | .dispatch =>
    match s.queue with
    | p :: ps => if s.live && !held h s p then { s with queue := ps, sent := s.sent ++ [p] } else s
    | [] => s

def run (h : Nat → Nat) (s : State) (es : List Event) : State := es.foldl (step h) s

def start : State := ⟨[], [], none, [], true⟩

/-! ## Every hold ends -/

/-- Any answer ends the record it answers. -/
theorem answered_releases (h : Nat → Nat) (s : State) (k : Nat) (a : Answer) (l : s.live = true) :
    ∀ r ∈ (step h s (.answer k a)).records, r.key ≠ k := by
  intro r hr
  simp [step, l, List.mem_filter] at hr
  exact hr.2

theorem run_answers (h : Nat → Nat) (as : List (Nat × Answer)) (s : State) (l : s.live = true) :
    (run h s (as.map fun (k, a) => .answer k a)).live = true ∧
      (run h s (as.map fun (k, a) => .answer k a)).records =
        s.records.filter (fun r => !as.any (·.1 == r.key)) := by
  induction as generalizing s with
  | nil => simp only [run, List.map_nil, List.foldl_nil, List.any_nil, Bool.not_false]; exact ⟨l, (List.filter_eq_self.2 (fun _ _ => rfl)).symm⟩
  | cons x xs ih =>
    obtain ⟨k, a⟩ := x
    have ⟨l', e⟩ := ih (step h s (.answer k a)) (by simp [step, l])
    simp only [run, List.map_cons, List.foldl_cons] at l' e ⊢
    refine ⟨l', ?_⟩
    rw [e]
    simp only [step, l, ite_true, List.filter_filter]
    congr 1
    funext r
    simp only [List.any_cons]
    cases hk : (k == r.key) <;> cases hr : (r.key != k) <;> simp_all [bne] <;> omega

/-- Under fairness, an answer to each record's append: every record is gone. -/
theorem terminates (h : Nat → Nat) (s : State) (l : s.live = true) (as : List (Nat × Answer))
    (fair : ∀ r ∈ s.records, ∃ a, (r.key, a) ∈ as) :
    (run h s (as.map fun (k, a) => .answer k a)).records = [] := by
  rw [(run_answers h as s l).2, List.filter_eq_nil_iff]
  intro r m
  obtain ⟨a, ha⟩ := fair r m
  have : as.any (·.1 == r.key) = true := List.any_eq_true.2 ⟨(r.key, a), ha, by simp⟩
  simp [this]

theorem unheld (h : Nat → Nat) (s : State) (p : Push) (e : s.records = []) : held h s p = false := by
  simp [held, e]

theorem unheld_sends (h : Nat → Nat) (s : State) (p : Push) (ps : List Push) (l : s.live = true)
    (e : s.records = []) (q : s.queue = p :: ps) :
    (step h s .dispatch).sent = s.sent ++ [p] ∧ (step h s .dispatch).queue = ps := by
  simp [step, q, l, unheld h s p e]

/-- No event but the driver's send takes a push off the queue. -/
theorem queue_kept (h : Nat → Nat) (s : State) (e : Event) (ne : e ≠ .dispatch) (p : Push)
    (m : p ∈ s.queue) : p ∈ (step h s e).queue := by
  cases e with
  | begin _ => simp only [step]; split <;> exact m
  | draw _ => simp only [step]; split <;> exact m
  | commit =>
    simp only [step]
    split
    · split
      · exact List.mem_append_left _ m
      · exact m
    · exact m
  | crash => exact m
  | reopen => exact m
  | answer _ _ => simp only [step]; split <;> exact m
  | reseal _ _ _ =>
    simp only [step]
    split
    · split
      · exact List.mem_cons_of_mem _ m
      · exact m
    · exact m
  | dispatch => exact absurd rfl ne

/-! ## What a record holds -/

theorem blocks_handle (h : Nat → Nat) (r : Rec) (p : Push) (b : blocks h r p = true) :
    ∃ k ∈ p.keys, h k = h r.key := by
  simp [blocks] at b
  obtain ⟨⟨k, hk, e⟩, _⟩ := b
  exact ⟨k, hk, e⟩

theorem blocks_own (h : Nat → Nat) (inj : ∀ a b, h a = h b → a = b) (r : Rec) (p : Push)
    (b : blocks h r p = true) : r.key ∈ p.keys := by
  obtain ⟨k, hk, e⟩ := blocks_handle h r p b
  exact inj k r.key e ▸ hk

theorem leftover_idle (h : Nat → Nat) (inj : ∀ a b, h a = h b → a = b) (r : Rec) (qs : List Push)
    (idle : ∀ p ∈ qs, r.key ∉ p.keys) : ∀ p ∈ qs, blocks h r p = false := by
  intro p hp
  cases b : blocks h r p
  · rfl
  · exact absurd (blocks_own h inj r p b) (idle p hp)

theorem step_stays (h : Nat → Nat) (s : State) (e : Event) (k : Nat)
    (fresh : (∀ r, e = .draw r → r.key ≠ k) ∧ ∀ id root, e ≠ .reseal id k root)
    (gone : ∀ r ∈ s.records, r.key ≠ k) :
    ∀ r ∈ (step h s e).records, r.key ≠ k := by
  intro r hr
  cases e with
  | begin p => simp only [step] at hr; split at hr <;> exact gone r hr
  | draw d =>
    simp only [step] at hr
    split at hr
    · rcases List.mem_append.1 hr with m | m
      · exact gone r m
      · simp at m; subst m; exact fresh.1 r rfl
    · exact gone r hr
  | commit =>
    simp only [step] at hr
    split at hr
    · split at hr <;> exact gone r hr
    · exact gone r hr
  | crash => exact gone r hr
  | reopen => exact gone r hr
  | answer a b =>
    simp only [step] at hr
    split at hr
    · exact gone r (List.mem_filter.1 hr).1
    · exact gone r hr
  | reseal id' k' root =>
    simp only [step] at hr
    split at hr
    · split at hr
      · rcases List.mem_append.1 hr with m | m
        · exact gone r m
        · simp at m; subst m
          intro ek; simp at ek; subst ek; exact fresh.2 id' root rfl
      · exact gone r hr
    · exact gone r hr
  | dispatch =>
    simp only [step] at hr
    split at hr
    · split at hr <;> exact gone r hr
    · exact gone r hr

theorem answered_stays (h : Nat → Nat) (s : State) (es : List Event) (k : Nat)
    (fresh : ∀ e ∈ es, (∀ r, e = .draw r → r.key ≠ k) ∧ ∀ id root, e ≠ .reseal id k root)
    (gone : ∀ r ∈ s.records, r.key ≠ k) :
    ∀ r ∈ (run h s es).records, r.key ≠ k := by
  induction es generalizing s with
  | nil => exact gone
  | cons e es ih =>
    exact ih (step h s e) (fun e' m => fresh e' (List.mem_cons_of_mem e m))
      (step_stays h s e k (fresh e List.mem_cons_self) gone)

/-! ## Witnesses -/

/-- The run that crashed between its two commits: the record kept, no push sealing under it, and a
later push sealing under another key goes out past it under an injective handle. -/
theorem crashed :
    let r : Rec := ⟨0, 0⟩
    let s := run id start [.begin ⟨0, [0], []⟩, .draw r, .crash, .reopen]
    s.records = [r] ∧ s.queue = [] ∧ s.run = none ∧
      (run id s [.begin ⟨1, [1], []⟩, .draw ⟨1, 0⟩, .commit, .answer 1 .applied, .dispatch]).sent =
        [⟨1, [1], []⟩] := by
  decide

/-- Under a handle keys 0 and 1 share, the leftover of key 0 holds the push sealing under key 1
until its own answer, and that push then goes out. -/
theorem collided_holds :
    let h : Nat → Nat := fun _ => 0
    let s := run h start
      [.begin ⟨0, [0], []⟩, .draw ⟨0, 0⟩, .crash, .reopen,
        .begin ⟨1, [1], []⟩, .draw ⟨1, 0⟩, .commit, .answer 1 .applied, .dispatch]
    s.sent = [] ∧ s.queue = [⟨1, [1], []⟩] ∧
      (run h s [.answer 0 .final, .dispatch]).sent = [⟨1, [1], []⟩] := by
  decide

/-- A final refusal of the record ends it, and the push goes out to meet the deployment's own
check. -/
theorem refused_releases :
    let s := run id start
      [.begin ⟨0, [0], []⟩, .draw ⟨0, 0⟩, .commit, .answer 0 .final, .dispatch]
    s.records = [] ∧ s.sent = [⟨0, [0], []⟩] := by
  decide

/-- A push answered `reseal` naming Key 1 is sealed again under it and goes out once Key 1's record
is answered, never before; a `reseal` naming no sent push, or repeated while the push is queued
again, changes nothing. -/
theorem resealed_sends :
    let s := run id start
      [.begin ⟨0, [0], []⟩, .draw ⟨0, 0⟩, .commit, .answer 0 .applied, .dispatch, .reseal 0 1 0,
        .dispatch]
    s.sent = [⟨0, [0], []⟩] ∧ s.queue = [⟨0, [1], []⟩] ∧
      (run id s [.answer 1 .applied, .dispatch]).sent = [⟨0, [0], []⟩, ⟨0, [1], []⟩] ∧
      run id s [.reseal 5 2 0] = s ∧ run id s [.reseal 0 1 0] = s := by
  decide

end Embedded.Ordered
