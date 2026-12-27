/-!
# A release held while a page is subscribed again

The model of `crates/remote/src/driver/reads.rs`, `Reads`, for `docs/spec/sync/pages.yaml`,
Restated and Applied: which transitions land, and when this device's writes are released by the
session's version (`Pages::land` releases through `client.version()`, `reads.rs`, `transition`).

A query's subscription is `Behind` a page whose cursor it names, `Asked`, `Open` (answered on its
current wire; `live` is `Open` alone) or `Restated` (asked again to name more texts, not answered
yet). `restate` drops the old wire and asks the new one in the same call, so one unsent
`ModifyQuerySet` carries both and no transition falls between them; that is one event here. The
client's reads (`take_read`) are `read`; `held` is what `transition` took and kept back. A turn
takes the reads; while a `Restated` query's new wire has no answer among them, it keeps them all
and lands nothing, so it releases nothing; otherwise it lands them all in one landing, which
releases through the client's version.

Proved of `code` (`reads.rs` as written):

- while a query is `Restated` and unanswered, a turn keeps every read and releases nothing
  (`held_while_restated`);
- a turn that releases does so through the client's version, every `Restated` query was answered
  in it, none is left `Restated`, and every read it held lands in that one landing with the
  answering one (`release_answers`);
- in every reachable state an `Open` query has answered on its wire (`invariant`), so **no write is
  released before every live page has answered** (`released_live`).

`goesOn` releases by the session's version while it holds, as `pages.yaml, Restated` says
("Releases go on"): it releases past a transition that a `Restated` page has not answered
(`goes_on_releases_unanswered`), where `code` holds the release and lands it with the answer
(`code_holds`).

Not modelled: a `Woken` holder (`rouse`), the texts named (`Seats`) and what a landing writes.
A restart clears `held` and asks every `Open` query again (`restarted`).
-/

namespace Embedded.Restated

/-- A subscription on the socket: the asking's number and the query. -/
abbrev Wire := Nat × Nat

inductive Sub where
  | behind (after : Nat)
  | asked (wire : Wire)
  | «open» (wire : Wire)
  | restated (wire : Wire)
  deriving DecidableEq, Repr

def Sub.wire : Sub → Option Wire
  | .behind _ => none
  | .asked w | .«open» w | .restated w => some w

def Sub.answer : Sub → Sub
  | .asked w | .«open» w | .restated w => .«open» w
  | s => s

structure Driver where
  subs : List (Nat × Sub) := []
  /-- Reads `transition` took and holds, with the version of the transition that brought each. -/
  held : List (Wire × Nat) := []
  /-- The client's reads not yet taken. -/
  read : List (Wire × Nat) := []
  /-- `client.version()`. -/
  version : Nat := 0
  wires : Nat := 0
  /-- Every read landed. -/
  answered : List (Wire × Nat) := []
  deriving DecidableEq, Repr

inductive Event where
  | watch (q : Nat) (after : Option Nat)
  | unwatch (q : Nat)
  /-- `rename`'s `restate`: the query is asked again under a new wire. -/
  | restate (q : Nat)
  /-- A transition to `version` answers `wires`. -/
  | receive (version : Nat) (wires : List Wire)
  /-- `transition`. -/
  | turn
  | restart
  deriving DecidableEq, Repr

inductive Rule where
  | code
  | goesOn
  deriving DecidableEq, Repr

def Driver.has (d : Driver) (q : Nat) : Bool := d.subs.any (·.1 == q)

/-- `follow`: a query behind an answered one is asked. -/
def follow (n : Nat) (qs : List Nat) (subs : List (Nat × Sub)) : List (Nat × Sub) :=
  subs.map fun p => match p.2 with
    | .behind a => if qs.contains a then (p.1, .asked (n, p.1)) else p
    | _ => p

def heard (held : List (Wire × Nat)) (s : Sub) : Bool :=
  match s.wire with
  | some w => held.any (·.1 == w)
  | none => false

/-- A `Restated` query whose new wire has no answer among `held`. -/
def awaited (subs : List (Nat × Sub)) (held : List (Wire × Nat)) : Bool :=
  subs.any fun p => match p.2 with
    | .restated w => !held.any (·.1 == w)
    | _ => false

/-- One landing of everything held; it releases through the client's version. -/
def land (d : Driver) : Driver × Option Nat :=
  let qs := (d.subs.filter (fun p => heard d.held p.2)).map (·.1)
  let subs := d.subs.map fun p => if heard d.held p.2 then (p.1, p.2.answer) else p
  ({ d with subs := follow d.wires qs subs, held := [], wires := d.wires + 1,
            answered := d.answered ++ d.held }, some d.version)

def turn (rule : Rule) (d : Driver) : Driver × Option Nat :=
  if d.read.isEmpty && d.held.isEmpty then (d, none) else
  let d := { d with held := d.held ++ d.read, read := [] }
  if awaited d.subs d.held then
    match rule with
    | .code => (d, none)
    | .goesOn => (d, some d.version)
  else land d

def step (rule : Rule) (d : Driver) : Event → Driver × Option Nat
  | .watch q after =>
    if d.has q then (d, none) else
    let s := match after with
      | some a => if d.has a then .behind a else .asked (d.wires, q)
      | none => .asked (d.wires, q)
    ({ d with subs := (q, s) :: d.subs, wires := d.wires + 1 }, none)
  | .unwatch q =>
    if d.has q then
      ({ d with subs := follow d.wires [q] (d.subs.filter (·.1 != q)), wires := d.wires + 1 }, none)
    else (d, none)
  | .restate q =>
    ({ d with
        subs := d.subs.map fun p =>
          if p.1 == q && p.2.wire.isSome then (p.1, .restated (d.wires, q)) else p,
        wires := d.wires + 1 }, none)
  | .receive v ws => ({ d with version := v, read := d.read ++ ws.map (·, v) }, none)
  | .turn => turn rule d
  | .restart =>
    ({ d with
        held := [],
        subs := d.subs.map fun p => match p.2 with
          | .«open» w => (p.1, .asked w)
          | _ => p }, none)

/-- The driver after `es`, and the version of each release, in order. -/
def run (rule : Rule) (d : Driver) : List Event → Driver × List Nat
  | [] => (d, [])
  | e :: es =>
    let (d', r) := step rule d e
    let (d'', rs) := run rule d' es
    (d'', r.toList ++ rs)

/-! ## Holding -/

theorem held_while_restated (d : Driver) (h : awaited d.subs (d.held ++ d.read) = true) :
    turn .code d = ({ d with held := d.held ++ d.read, read := [] }, none) := by
  unfold turn
  split
  · rename_i e
    simp only [Bool.and_eq_true, List.isEmpty_iff] at e
    obtain ⟨e1, e2⟩ := e
    cases d
    simp_all
  · simp [h]

theorem follow_restated {n : Nat} {qs : List Nat} {subs : List (Nat × Sub)} {p : Nat × Sub}
    (m : p ∈ follow n qs subs) {w : Wire} (hp : p.2 = .restated w) :
    ∃ q, (q, Sub.restated w) ∈ subs := by
  simp only [follow, List.mem_map] at m
  obtain ⟨⟨q, s⟩, m, rfl⟩ := m
  cases s <;> simp_all
  · split at hp <;> simp_all
  · exact ⟨q, m⟩

theorem release_answers (d : Driver) {v : Nat} (h : (turn .code d).2 = some v) :
    v = d.version ∧
      (∀ p ∈ d.subs, ∀ w, p.2 = .restated w → ∃ v', (w, v') ∈ d.held ++ d.read) ∧
      (∀ p ∈ (turn .code d).1.subs, ∀ w, p.2 ≠ .restated w) ∧
      (turn .code d).1.held = [] ∧ (turn .code d).1.read = [] ∧
      (turn .code d).1.answered = d.answered ++ (d.held ++ d.read) := by
  unfold turn at h ⊢
  split at h
  · simp at h
  rename_i e
  simp only [e] at h ⊢
  by_cases hw : awaited d.subs (d.held ++ d.read) = true
  · simp [hw] at h
  have hw' : awaited d.subs (d.held ++ d.read) = false := by simpa using hw
  simp only [hw', Bool.false_eq_true, ite_false, land] at h ⊢
  simp only [Option.some.injEq] at h
  simp only [awaited, List.any_eq_true, not_exists, not_and, Bool.not_eq_true] at hw
  have answeredAll : ∀ p ∈ d.subs, ∀ w, p.2 = .restated w → ∃ v', (w, v') ∈ d.held ++ d.read := by
    intro p m w hp
    have := hw p m
    rw [hp] at this
    simp only [Bool.not_eq_false', List.any_eq_true, beq_iff_eq] at this
    obtain ⟨⟨w', v'⟩, m', rfl⟩ := this
    exact ⟨v', m'⟩
  refine ⟨h.symm, answeredAll, ?_, trivial, trivial, trivial⟩
  intro p m w hp
  obtain ⟨q, m⟩ := follow_restated m hp
  simp only [List.mem_map] at m
  obtain ⟨⟨q', s⟩, m', e'⟩ := m
  split at e'
  · rename_i hh
    cases s <;> simp [Sub.answer] at e'
  · rename_i hh
    simp only [Prod.mk.injEq] at e'
    obtain ⟨rfl, rfl⟩ := e'
    obtain ⟨v', mv⟩ := answeredAll _ m' w rfl
    exact hh (by simp only [heard, Sub.wire, List.any_eq_true, beq_iff_eq]; exact ⟨_, mv, rfl⟩)

/-! ## Live pages -/

/-- An `Open` query has answered on its wire. -/
def Live (d : Driver) : Prop := ∀ p ∈ d.subs, ∀ w, p.2 = .«open» w → ∃ v, (w, v) ∈ d.answered

theorem live_follow {n : Nat} {qs : List Nat} {subs : List (Nat × Sub)} {ans : List (Wire × Nat)}
    (h : ∀ p ∈ subs, ∀ w, p.2 = .«open» w → ∃ v, (w, v) ∈ ans) :
    ∀ p ∈ follow n qs subs, ∀ w, p.2 = .«open» w → ∃ v, (w, v) ∈ ans := by
  intro p m w hp
  simp only [follow, List.mem_map] at m
  obtain ⟨⟨q, s⟩, m, rfl⟩ := m
  cases s with
  | behind a => simp only at hp; split at hp <;> simp at hp
  | asked w' => simp at hp
  | «open» w' => exact h _ m w hp
  | restated w' => simp at hp

theorem live_land {d : Driver} (h : Live d) : Live (land d).1 := by
  unfold land Live
  simp only
  apply live_follow
  intro p m w hp
  simp only [List.mem_map] at m
  obtain ⟨⟨q, s⟩, m, rfl⟩ := m
  split at hp
  · rename_i hh
    have hw : s.wire = some w := by cases s <;> simp_all [Sub.answer, Sub.wire]
    simp only [heard, hw, List.any_eq_true, beq_iff_eq] at hh
    obtain ⟨⟨w', v⟩, mv, rfl⟩ := hh
    exact ⟨v, List.mem_append_right _ mv⟩
  · obtain ⟨v, mv⟩ := h _ m w hp
    exact ⟨v, List.mem_append_left _ mv⟩

theorem live_step {d : Driver} (h : Live d) (e : Event) : Live (step .code d e).1 := by
  cases e with
  | watch q after =>
    simp only [step]
    split
    · exact h
    intro p m w hp
    simp only [List.mem_cons] at m
    rcases m with rfl | m
    · cases after <;> simp_all
      split at hp <;> simp_all
    · exact h p m w hp
  | unwatch q =>
    simp only [step]
    split
    · exact live_follow fun p m w hp => h p ((List.mem_filter.mp m).1) w hp
    · exact h
  | restate q =>
    intro p m w hp
    simp only [step, List.mem_map] at m
    obtain ⟨⟨q', s⟩, m, rfl⟩ := m
    split at hp
    · simp at hp
    · exact h _ m w hp
  | receive v ws => exact h
  | turn =>
    simp only [step, turn]
    split
    · exact h
    split
    · exact h
    · exact live_land h
  | restart =>
    intro p m w hp
    simp only [step, List.mem_map] at m
    obtain ⟨⟨q, s⟩, m, rfl⟩ := m
    cases s <;> simp_all

theorem invariant (es : List Event) : Live (run .code {} es).1 := by
  suffices ∀ d, Live d → Live (run .code d es).1 from this {} (by simp [Live])
  induction es with
  | nil => exact fun _ h => h
  | cons e es ih => exact fun d h => ih _ (live_step h e)

/-- **No write is released before every live page has answered**: a turn that releases leaves no
query `Restated`, and every `Open` one has answered on its wire. -/
theorem released_live {d : Driver} (h : Live d) {v : Nat} (r : (turn .code d).2 = some v) :
    (∀ p ∈ (turn .code d).1.subs, ∀ w, p.2 ≠ .restated w) ∧ Live (turn .code d).1 := by
  refine ⟨(release_answers d r).2.2.1, ?_⟩
  have := live_step h .turn
  simpa [step] using this

/-! ## Traces -/

/-- Two queries answer; the first is asked again; a transition already on its way answers only the
second; then the first's new wire answers. -/
def inFlight : List Event :=
  [.watch 0 none, .watch 1 none, .receive 1 [(0, 0), (1, 1)], .turn, .restate 0,
    .receive 2 [(1, 1)], .turn, .receive 3 [(3, 0)], .turn]

/-- `reads.rs` holds the in-flight transition and lands it with the answer, releasing once,
through version 3. -/
theorem code_holds :
    (run .code {} inFlight).2 = [1, 3] ∧
      (run .code {} inFlight).1.answered = [((0, 0), 1), ((1, 1), 1), ((1, 1), 2), ((3, 0), 3)] := by
  decide

/-- Releasing by the session's version while held releases through version 2, which the
restated page has not answered. -/
theorem goes_on_releases_unanswered :
    (run .goesOn {} (inFlight.take 7)).2 = [1, 2] ∧
      (run .goesOn {} (inFlight.take 7)).1.subs = [(1, .«open» (1, 1)), (0, .restated (3, 0))] := by
  decide

end Embedded.Restated
