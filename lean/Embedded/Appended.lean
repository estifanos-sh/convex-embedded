import Spec.sync.push.Resent

/-!
# Appended: pipelined pushes into one row's held fields, its settles and outside writes

`docs/spec/sync/push.yaml, Serial, Refused, Resent, Behind, Untyped` and
`docs/spec/fields/log.yaml, Hold, Settled, Adopted`. One device's records go pipelined on its
session, at most Convex's 1,000 unanswered; other writers append beside them; an outside write (a
plain mutation, a dashboard edit) overwrites the live row; the settle folds a field's log one row
at a time, serially per field, and is the only writer of the fields' state besides a mixed push.

The row is one document: `doc` is its live size, plain columns and every held field as rendered,
which Convex holds to its bound `B` on every write. A record is `pure` when all it writes is its
ops into the row's held fields: its push appends its log row and touches no document a settle or
another push writes, reading on its stale snapshot. A record is `mixed` when it writes anything
else: its push settles the row inline, in its own transaction, with the settle's own fold
(`Settled`: every unfolded row of every field of the row, an outside write adopted first), then
writes its plain columns and renders its own ops, refusing itself whole unless the row fits. So a
concurrent plain write, a second mixed record or another field's growth meets the row as it
committed, never a deferred render, and only a pure row is ever refused at a settle, for its size
or for a transaction limit.

A call is taken whenever the deployment takes it: in order, out of order after a resend, after its
socket closed, twice, or failing untyped, any call; its answer travels on its socket and is lost
when that socket closes, a commit's answer among them. The deployment files a counter only as the
writer's next. A failure the device cannot pin on its record (an error answer, a 1011) sends the
first unanswered record alone on a session of its own that holds no query and no other call; only a
second such failure of that call stubs it, and a stub that fails so ends replication. A stub
carries its record's seed, so a counter already filed answers its receipt. A mixed record
whose row holds more backlog than one transaction folds is answered behind the settle at the row's
control version, filing nothing; the device parks it, sending nothing, until a version past that one
lands, then sends it again with its counter and seed. Every settle moves the version, so the wait
ends.

- `no_lost`, `half_none`, `row_bound`: each filed counter's row is in the log exactly once when it
  committed and absent when refused; a mixed record's plain writes stand only beside its field
  write applied, whatever plain writes and other mixed records ran beside it; the live row never
  passes the bound.
- `receipts_stable`, `committed_never_stubbed`, `answers_true`, `known_true`, `seeds_match`: a
  receipt never changes once filed, a stub never refuses a record that committed, matched by its
  seed alone, and what the device learns of a counter is its receipt.
- `receipts_next`, `filed_order`: the deployment files counters in order, each once.
- `queue_bound`: a session's queue never holds more than Convex's 1,000 mutations, so no reconnect
  meets a 1013 for its backlog.
- `stub_isolated`, `stub_head`: a stub goes only for the first unanswered record after an untyped
  failure met it alone on its session.
- `mode_resent`: each step's move of the device's mode is the step of `Resent` its event names.
- `busy_nothing`, `parked_ends`: an answer behind the settle files nothing and moves no field; a
  parked record's version is passed already or passed by the next settle, which is always enabled.
- `pure_appends`, `field_writers`: a pure push appends one log row and writes nothing else of the
  row; only a settle, a mixed push or an outside write moves the row or the fields' state.
- `folded_grows`: no step rewrites what is folded, so the tail a page's watch reads only grows.
- `render_exact`, `folded_moves`: a writer's render at the row's state is exactly its unfolded rows
  over the row, and each row folds once plus once a move of the row it waited through.

A pure record writes one or more held fields of its row (`Row.fields`); a settle folds or refuses
it whole, after every earlier row sharing a field with it, so no record is half-folded.
-/

namespace Embedded.Appended

open Spec.sync.push

/-- Convex's `OPERATION_QUEUE_BUFFER_SIZE`: the mutations one session queues before it closes 1013. -/
def window : Nat := 1000

inductive Kind where
  | pure
  | mixed
  deriving DecidableEq, Repr

structure Row where
  writer : Nat
  counter : Nat
  /-- The held fields of the row the record writes, folded or refused together. -/
  fields : List Nat
  kind : Kind
  growth : Nat
  deriving DecidableEq, Repr

inductive Entry where
  | row (r : Row)
  | adopted
  deriving DecidableEq, Repr

/-- The row's held fields: what the settles folded, with each verdict; the log rows not folded yet;
whether an outside write moved the row since the last fold; and the live row's size. -/
structure Field where
  folded : List (Entry × Bool)
  pending : List Row
  moved : Bool
  doc : Nat

def rowsOf : List (Entry × Bool) → List Row
  | [] => []
  | (.row r, _) :: es => r :: rowsOf es
  | (.adopted, _) :: es => rowsOf es

def Field.log (f : Field) : List Row := rowsOf f.folded ++ f.pending

/-- The device's own row of counter `c`. -/
def mine (c : Nat) (r : Row) : Bool := r.writer == 0 && r.counter == c

def Field.owns (f : Field) (c : Nat) : Nat := f.log.countP (mine c)

variable (B : Nat)

/-- One settle of the row: it adopts an outside write first, then folds the head row of a field's
log, or refuses a pure row the row has no room for or a transaction limit stops. -/
inductive Settle : Field → Field → Prop where
  | adopt : f.moved = true →
      Settle f { f with moved := false, folded := f.folded ++ [(.adopted, true)] }
  | apply (a rest : List Row) (r : Row) : f.moved = false → f.pending = a ++ r :: rest →
      (∀ q ∈ a, ∀ x ∈ q.fields, x ∉ r.fields) → f.doc + r.growth ≤ B →
      Settle f { f with
        pending := a ++ rest, doc := f.doc + r.growth, folded := f.folded ++ [(.row r, true)] }
  | refuse (a rest : List Row) (r : Row) : f.moved = false → f.pending = a ++ r :: rest →
      (∀ q ∈ a, ∀ x ∈ q.fields, x ∉ r.fields) →
      Settle f { f with pending := a ++ rest, folded := f.folded ++ [(.row r, false)] }

/-- The settles a mixed push runs inline: every unfolded row of the row, until none is left. -/
inductive Settled : Field → Field → Prop where
  | done : f.pending = [] → f.moved = false → Settled f f
  | step : Settle B f g → Settled g h → Settled f h

inductive Outcome where
  | logged
  | applied
  | refused
  | stubbed
  deriving DecidableEq, Repr

/-- The rows the log holds of a counter filed so: one for a record that committed, none else. -/
def weight : Option Outcome → Nat
  | some .logged => 1
  | some .applied => 1
  | _ => 0

def Outcome.committed : Outcome → Bool
  | .logged => true
  | .applied => true
  | _ => false

/-- What a call carries: a record, a stub of one, or an `upload` or `forward`. -/
inductive Load where
  | record
  | stub
  | other
  deriving DecidableEq, Repr

structure Call where
  counter : Nat
  load : Load
  session : Nat
  /-- The record's seed, drawn at its mint, which a stub carries too. -/
  seed : Nat
  deriving DecidableEq, Repr

inductive Answer where
  | filed (o : Outcome)
  | behind
  /-- Behind the settle: the row's backlog is more than one transaction folds, at control
  version `v`. -/
  | busy (v : Nat)
  | failed
  | done
  deriving DecidableEq, Repr

structure Reply where
  call : Call
  answer : Answer
  deriving DecidableEq, Repr

structure Sys where
  /-- The device's next counter the deployment files, and its receipts by counter. -/
  next : Nat
  receipts : List Outcome
  /-- Counters whose plain writes committed. -/
  plain : List Nat
  f : Field
  /-- Calls the deployment received and has not taken; answers on their way. -/
  inbox : List Call
  replies : List Reply
  /-- The device: its session, its first unanswered counter, the next it sends, what it learned
  of the counters before it, the calls on its session, its mode. -/
  session : Nat
  acked : Nat
  sent : Nat
  known : List Outcome
  flight : List Call
  mode : Resent.State
  /-- The seed the device drew for each counter, never changed. -/
  seeds : Nat → Nat

def take (s : Sys) (c : Call) (a : Answer) : Sys :=
  { s with inbox := s.inbox.erase c, replies := s.replies ++ [⟨c, a⟩] }

def file (s : Sys) (o : Outcome) : Sys :=
  { s with next := s.next + 1, receipts := s.receipts ++ [o] }

/-- `docs/spec/sync/push.yaml, Resent`, as a function of its deterministic transitions. -/
def adv : Resent.State → Resent.Input → Resent.State
  | .Ended, _ => .Ended
  | _, .Answered => .Piped
  | .Piped, .Untyped => .Alone
  | .Alone, .Untyped => .Stubbed
  | .Stubbed, .Untyped => .Ended
  | .Parked w v, .Untyped => .Parked w v
  | .Prepared, .Untyped => .Isolated
  | .Isolated, .Untyped => .Stubbed
  | .Piped, .Stale | .Alone, .Stale => .Prepared
  | m, .Stale => m
  | m, .Again => m
  | m, .Busy _ _ => m
  | m, .Folded _ => m

/-- A 1011 blames a record only when one was on the session. -/
def blame (s : Sys) : Resent.Input :=
  if s.flight.any (fun c => c.load != .other) then .Untyped else .Again

/-- The device leaves its session: what was on it is lost with it, and it sends again from its
first unanswered record. -/
def leave (s : Sys) (m : Resent.State) : Sys :=
  { s with mode := m, session := s.session + 1, flight := [], sent := s.acked }

/-- The one call a session holds while the device is `Alone` or `Stubbed`. -/
def lone (s : Sys) : Call :=
  ⟨s.acked, if s.mode = .Stubbed then .stub else .record, s.session, s.seeds s.acked⟩

def cur (s : Sys) (c : Call) : Bool := c.session == s.session

/-- The answer of the device's first unanswered record reaches it. -/
def received (s : Sys) (r : Reply) (o : Outcome) : Sys :=
  { s with
    replies := s.replies.erase r, known := s.known ++ [o], acked := s.acked + 1,
    sent := max s.sent (s.acked + 1), flight := s.flight.erase r.call }

def answered (s : Sys) (r : Reply) (o : Outcome) : Sys :=
  if s.mode = .Piped then received s r o else leave (received s r o) .Piped

inductive Label where
  | device (i : Option Resent.Input)
  | answer
  | refuse
  | append
  | mixed
  | settle
  | outside
  deriving DecidableEq, Repr

variable (kind : Nat → Kind) (growth : Nat → Nat)

inductive Step : Sys → Label → Sys → Prop where
  /-- The device pipelines its next record behind the calls on its session. -/
  | send : s.mode = .Piped → s.flight.length < window →
      Step s (.device none) { s with
        sent := s.sent + 1, flight := s.flight ++ [⟨s.sent, .record, s.session, s.seeds s.sent⟩],
        inbox := s.inbox ++ [⟨s.sent, .record, s.session, s.seeds s.sent⟩] }
  /-- An `upload` or `forward` goes only while the device pipelines. -/
  | other : s.mode = .Piped → s.flight.length < window →
      Step s (.device none) { s with
        flight := s.flight ++ [⟨0, .other, s.session, 0⟩], inbox := s.inbox ++ [⟨0, .other, s.session, 0⟩] }
  /-- After an untyped failure, the first unanswered record alone on a session of its own. -/
  | alone : s.mode = .Alone → s.flight = [] →
      Step s (.device none) { s with flight := [lone s], inbox := s.inbox ++ [lone s] }
  | stub : s.mode = .Stubbed → s.flight = [] →
      Step s (.device none) { s with flight := [lone s], inbox := s.inbox ++ [lone s] }
  | answered (r : Reply) (o : Outcome) : s.mode ≠ .Ended → r ∈ s.replies →
      r.call.session = s.session → r.call.load ≠ .other → r.answer = .filed o →
      r.call.counter = s.acked → Step s (.device (some .Answered)) (answered s r o)
  /-- Any other answer on the session: an `upload`'s or `forward`'s, a `behind` the device sends
  again, or a resend's. -/
  | dropped (r : Reply) : s.mode ≠ .Ended → r ∈ s.replies → r.call.session = s.session →
      (r.call.load = .other ∨ r.answer = .behind ∨ (∃ o, r.answer = .filed o ∧ r.call.counter ≠ s.acked) ∨
        ∃ v, r.answer = .busy v ∧ r.call.counter ≠ s.acked) →
      Step s (.device none) { s with
        replies := s.replies.erase r, flight := s.flight.erase r.call,
        sent := if r.call.load ≠ .other ∧ s.acked < r.call.counter then min s.sent r.call.counter
          else s.sent }
  /-- Its first unanswered record is behind the settle: the device parks it, sending nothing, until
  the row's control version passes `v`. -/
  | parked (r : Reply) (v : Nat) : s.mode = .Piped ∨ s.mode = .Alone → r ∈ s.replies →
      r.call.session = s.session → r.answer = .busy v → r.call.counter = s.acked →
      Step s (.device (some (.Busy 0 v))) (leave { s with replies := s.replies.erase r } (.Parked 0 v))
  /-- A version past the one it waits on lands through the page's watch: it sends the record
  again, the same counter and seed. -/
  | unpark (w v : Nat) : s.mode = .Parked w v → v < s.f.folded.length →
      Step s (.device (some (.Folded w))) { s with mode := .Piped }
  | failed (r : Reply) : s.mode ≠ .Ended → r ∈ s.replies → r.call.session = s.session →
      r.call.load ≠ .other → r.answer = .failed →
      Step s (.device (some .Untyped)) (leave { s with replies := s.replies.erase r } (adv s.mode .Untyped))
  /-- The socket closes 1011. -/
  | closed : s.mode ≠ .Ended →
      Step s (.device (some (blame s))) (leave s (adv s.mode (blame s)))
  /-- The socket closes for load (1013) or the network. -/
  | again : s.mode ≠ .Ended → Step s (.device (some .Again)) (leave s (adv s.mode .Again))
  /-- A filed counter answers from its receipt when its seed is the receipt's, a stub's too. -/
  | receipt (c : Call) (o : Outcome) : c ∈ s.inbox → c.load ≠ .other →
      c.seed = s.seeds c.counter → s.receipts[c.counter]? = some o →
      Step s .answer (take s c (.filed o))
  | behind (c : Call) : c ∈ s.inbox → c.load ≠ .other → s.next < c.counter →
      Step s .answer (take s c .behind)
  /-- A mixed record meets a backlog one transaction cannot fold: it is answered behind the settle
  at the row's control version, filing nothing. -/
  | busy (c : Call) : c ∈ s.inbox → c.load = .record → c.counter = s.next → kind s.next = .mixed →
      s.f.pending ≠ [] → Step s .answer (take s c (.busy s.f.folded.length))
  /-- Any call fails untyped, filing nothing. -/
  | fail (c : Call) : c ∈ s.inbox → Step s .answer (take s c .failed)
  | done (c : Call) : c ∈ s.inbox → c.load = .other → Step s .answer (take s c .done)
  | stubbed (j x : Nat) : ⟨s.next, .stub, j, x⟩ ∈ s.inbox →
      Step s .refuse (take (file s .stubbed) ⟨s.next, .stub, j, x⟩ (.filed .stubbed))
  /-- The handler throws, a Convex limit among it: its writes roll back and the refusal is filed. -/
  | thrown (j x : Nat) : ⟨s.next, .record, j, x⟩ ∈ s.inbox →
      Step s .refuse (take (file s .refused) ⟨s.next, .record, j, x⟩ (.filed .refused))
  /-- A pure record appends its log row, reading on its stale snapshot. -/
  | pure (j x : Nat) (fs : List Nat) : ⟨s.next, .record, j, x⟩ ∈ s.inbox → kind s.next = .pure →
      Step s .append (take { (file s .logged) with
        f := { s.f with pending := s.f.pending ++ [⟨0, s.next, fs, .pure, growth s.next⟩] } }
        ⟨s.next, .record, j, x⟩ (.filed .logged))
  /-- A mixed record's handler writes its plain columns, leaving the row at `v`, and in the same
  nested call settles the row inline and renders its ops, which fit; a mixed record that does not
  fit throws there, rolling back the handler and the inline settle together (`thrown`). -/
  | mixed (j x v : Nat) (fs : List Nat) (u : Field) : ⟨s.next, .record, j, x⟩ ∈ s.inbox → kind s.next = .mixed →
      Settled B s.f u → v + growth s.next ≤ B →
      Step s .mixed (take { (file s .applied) with
        plain := s.plain ++ [s.next],
        f := { u with
          doc := v + growth s.next,
          folded := u.folded ++ [(.row ⟨0, s.next, fs, .mixed, growth s.next⟩, true)] } }
        ⟨s.next, .record, j, x⟩ (.filed .applied))
  | foreign (w n g : Nat) (fs : List Nat) : w ≠ 0 →
      Step s .append { s with f := { s.f with pending := s.f.pending ++ [⟨w, n, fs, .pure, g⟩] } }
  | foreignMixed (w n g v : Nat) (fs : List Nat) (u : Field) : w ≠ 0 → Settled B s.f u → v + g ≤ B →
      Step s .mixed { s with
        f := { u with doc := v + g, folded := u.folded ++ [(.row ⟨w, n, fs, .mixed, g⟩, true)] } }
  /-- A write outside the replicated functions, within Convex's bound. -/
  | outside (v : Nat) : v ≤ B → Step s .outside { s with f := { s.f with doc := v, moved := true } }
  | settle (g : Field) : Settle B s.f g → Step s .settle { s with f := g }

def init (seeds : Nat → Nat) : Sys :=
  { next := 0, receipts := [], plain := [], f := ⟨[], [], false, 0⟩, inbox := [], replies := [],
    session := 0, acked := 0, sent := 0, known := [], flight := [], mode := .Piped, seeds }

inductive Reach : Sys → Prop where
  | init : Reach (init seeds)
  | step : Reach s → Step B kind growth s l t → Reach t

/-! ## Lists -/

theorem get_snoc {α : Type} (l : List α) (o : α) (c : Nat) :
    (l ++ [o])[c]? = if c = l.length then some o else l[c]? := by
  split
  · next e => subst e; exact List.getElem?_concat_length
  · next e =>
    rcases Nat.lt_or_ge c l.length with h | h
    · exact List.getElem?_append_left h
    · rw [List.getElem?_eq_none (by simp; omega), List.getElem?_eq_none h]

theorem get_lt {α : Type} {l : List α} {c : Nat} {o : α} (h : l[c]? = some o) : c < l.length := by
  rcases Nat.lt_or_ge c l.length with k | k
  · exact k
  · rw [List.getElem?_eq_none k] at h; cases h

theorem get_snoc_old {α : Type} {l : List α} {c : Nat} {o x : α} (h : l[c]? = some o) :
    (l ++ [x])[c]? = some o := by
  rw [List.getElem?_append_left (get_lt h)]; exact h

theorem countP_erase {α : Type} [DecidableEq α] (p : α → Bool) {l : List α} {a : α} (h : a ∈ l) :
    l.countP p = (l.erase a).countP p + if p a then 1 else 0 := by
  rw [(List.perm_cons_erase h).countP_eq p, List.countP_cons]

theorem length_erase_ge {α : Type} [DecidableEq α] (l : List α) (a : α) :
    l.length ≤ (l.erase a).length + 1 := by
  by_cases h : a ∈ l
  · rw [List.length_erase_of_mem h]; omega
  · rw [List.erase_of_not_mem h]; omega

theorem rowsOf_append (a b : List (Entry × Bool)) : rowsOf (a ++ b) = rowsOf a ++ rowsOf b := by
  induction a with
  | nil => rfl
  | cons e es ih => obtain ⟨e, _⟩ := e; cases e <;> simp [rowsOf, ih]

theorem log_row (f : Field) (r : Row) (b : Bool) (p : List Row) :
    rowsOf (f.folded ++ [(.row r, b)]) ++ p = rowsOf f.folded ++ r :: p := by
  simp [rowsOf_append, rowsOf]

/-! ## The settle -/

structure Room (f : Field) : Prop where
  doc : f.doc ≤ B
  pending : ∀ r ∈ f.pending, r.kind = .pure
  refused : ∀ r, (Entry.row r, false) ∈ f.folded → r.kind = .pure

/-- What a settle keeps: the row within the bound, the rows of the log each once, what is folded,
and a refused row one the log held. -/
structure Kept (f g : Field) : Prop where
  room : Room B g
  owns : ∀ c, g.owns c = f.owns c
  grows : f.folded <+: g.folded
  pending : ∀ r ∈ g.pending, r ∈ f.pending
  refused : ∀ r, (Entry.row r, false) ∈ g.folded → (Entry.row r, false) ∈ f.folded ∨ r ∈ f.pending

theorem kept_refl {f : Field} (h : Room B f) : Kept B f f :=
  ⟨h, fun _ => rfl, List.prefix_refl _, fun _ m => m, fun _ m => Or.inl m⟩

theorem kept_trans {f g h : Field} (a : Kept B f g) (b : Kept B g h) : Kept B f h := by
  refine ⟨b.room, fun c => by rw [b.owns, a.owns], a.grows.trans b.grows,
    fun r m => a.pending r (b.pending r m), fun r m => ?_⟩
  rcases b.refused r m with m | m
  · exact a.refused r m
  · exact Or.inr (a.pending r m)

theorem settle_kept (h : Room B f) (hs : Settle B f g) : Kept B f g := by
  cases hs with
  | adopt hm =>
    refine ⟨⟨h.doc, h.pending, fun r m => h.refused r ?_⟩, fun c => ?_, List.prefix_append _ _,
      fun _ m => m, fun r m => Or.inl ?_⟩
    · simpa using m
    · simp [Field.owns, Field.log, rowsOf_append, rowsOf]
    · simpa using m
  | apply a rest r hm hp hf hroom =>
    have hmem : ∀ q, q ∈ a ++ rest → q ∈ f.pending := fun q m => by
      rw [hp]; simp only [List.mem_append, List.mem_cons] at m ⊢; rcases m with m | m <;> simp [m]
    refine ⟨⟨hroom, fun q m => h.pending q (hmem q m), fun q m => h.refused q ?_⟩, fun c => ?_,
      List.prefix_append _ _, hmem, fun q m => Or.inl ?_⟩
    · simpa using m
    · simp only [Field.owns, Field.log]; rw [log_row, hp]
      simp only [List.countP_append, List.countP_cons]; omega
    · simpa using m
  | refuse a rest r hm hp hf =>
    have hmem : ∀ q, q ∈ a ++ rest → q ∈ f.pending := fun q m => by
      rw [hp]; simp only [List.mem_append, List.mem_cons] at m ⊢; rcases m with m | m <;> simp [m]
    have hr : r ∈ f.pending := by rw [hp]; simp
    refine ⟨⟨h.doc, fun q m => h.pending q (hmem q m), fun q m => ?_⟩, fun c => ?_,
      List.prefix_append _ _, hmem, fun q m => ?_⟩
    · simp only [List.mem_append, List.mem_singleton, Prod.mk.injEq, Entry.row.injEq,
        and_true] at m
      rcases m with m | rfl
      · exact h.refused q m
      · exact h.pending _ hr
    · simp only [Field.owns, Field.log]; rw [log_row, hp]
      simp only [List.countP_append, List.countP_cons]; omega
    · simp only [List.mem_append, List.mem_singleton, Prod.mk.injEq, Entry.row.injEq,
        and_true] at m
      rcases m with m | rfl
      · exact Or.inl m
      · exact Or.inr hr

theorem settled_kept (h : Room B f) (hs : Settled B f g) : Kept B f g ∧ g.pending = [] := by
  induction hs with
  | done hp _ => exact ⟨kept_refl B h, hp⟩
  | step s _ ih =>
    have k := settle_kept B h s
    obtain ⟨k2, e⟩ := ih k.room
    exact ⟨kept_trans B k k2, e⟩

/-! ## The invariant -/

/-- What the deployment and the device hold true together, whatever is on the wire. -/
structure Core (s : Sys) : Prop where
  room : Room B s.f
  counted : s.receipts.length = s.next
  owns : ∀ c, s.f.owns c = weight s.receipts[c]?
  plain : ∀ c, c ∈ s.plain ↔ s.receipts[c]? = some .applied
  applied : ∀ c, s.receipts[c]? = some .applied →
    ∃ r, (Entry.row r, true) ∈ s.f.folded ∧ r.writer = 0 ∧ r.counter = c
  pending : ∀ r ∈ s.f.pending, r.writer = 0 → s.receipts[r.counter]? = some .logged
  refused : ∀ r, (Entry.row r, false) ∈ s.f.folded → r.writer = 0 →
    s.receipts[r.counter]? = some .logged
  answers : ∀ r ∈ s.replies, ∀ o, r.answer = .filed o → s.receipts[r.call.counter]? = some o
  known : s.known = s.receipts.take s.acked
  acked : s.acked ≤ s.next
  inbox : ∀ c ∈ s.inbox, c.session ≤ s.session
  replies : ∀ r ∈ s.replies, r.call.session ≤ s.session

structure Inv (s : Sys) : Prop where
  core : Core B s
  /-- The session's calls queued or answered, each one the device has not heard back of. -/
  queue : s.inbox.countP (cur s) + s.replies.countP (fun r => cur s r.call) ≤ s.flight.length
  window : s.flight.length ≤ window
  lone : s.mode = .Alone ∨ s.mode = .Stubbed →
    (∀ c ∈ s.flight, c = lone s) ∧ (∀ c ∈ s.inbox, cur s c = true → c = lone s) ∧
      ∀ r ∈ s.replies, cur s r.call = true → r.call = lone s

theorem init_inv (seeds : Nat → Nat) : Inv B (init seeds) := by
  refine ⟨⟨⟨Nat.zero_le _, by simp [init], by simp [init]⟩, rfl, fun c => ?_, by simp [init],
    by simp [init], by simp [init], by simp [init], by simp [init], rfl, Nat.le_refl _,
    by simp [init], by simp [init]⟩, by simp [init], by simp [init, window], by simp [init]⟩
  simp [init, Field.owns, Field.log, rowsOf, weight]

theorem fresh_zero {l : List α} (g : α → Nat) (n : Nat) (h : ∀ c ∈ l, g c ≤ n) :
    l.countP (fun c => g c == n + 1) = 0 := by
  rw [List.countP_eq_zero]; intro c m; have := h c m; simp; omega

/-- Leaving a session empties it of every call the device has not heard back of. -/
theorem leave_inv (h : Core B s) (m : Resent.State) : Inv B (leave s m) := by
  refine ⟨⟨h.room, h.counted, h.owns, h.plain, h.applied, h.pending, h.refused, h.answers, h.known,
    h.acked, fun c k => by have := h.inbox c k; simp [leave]; omega,
    fun r k => by have := h.replies r k; simp [leave]; omega⟩, ?_, by simp [leave], ?_⟩
  · have a := fresh_zero (fun c : Call => c.session) s.session h.inbox
    have b := fresh_zero (fun r : Reply => r.call.session) s.session h.replies
    show List.countP (fun c : Call => c.session == s.session + 1) s.inbox +
      List.countP (fun r : Reply => r.call.session == s.session + 1) s.replies ≤ 0
    rw [a, b]; simp
  · intro _
    refine ⟨by simp [leave], fun c k e => ?_, fun r k e => ?_⟩
    · have := h.inbox c k; simp [leave, cur] at e; omega
    · have := h.replies r k; simp [leave, cur] at e; omega

/-- The deployment takes a call and answers it on the call's own session. -/
theorem take_inv (h : Inv B s) (hc : c ∈ s.inbox)
    (ha : ∀ o, a = .filed o → s.receipts[c.counter]? = some o) : Inv B (take s c a) := by
  obtain ⟨h, q, w, l⟩ := h
  have mem : ∀ d ∈ s.inbox.erase c, d ∈ s.inbox := fun d m => List.mem_of_mem_erase m
  refine ⟨⟨h.room, h.counted, h.owns, h.plain, h.applied, h.pending, h.refused, ?_, h.known,
    h.acked, fun d m => h.inbox d (mem d m), ?_⟩, ?_, w, ?_⟩
  · intro r m o e
    simp only [take, List.mem_append, List.mem_singleton] at m
    rcases m with m | rfl
    · exact h.answers r m o e
    · exact ha o e
  · intro r m
    simp only [take, List.mem_append, List.mem_singleton] at m
    rcases m with m | rfl
    · exact h.replies r m
    · exact h.inbox c hc
  · have := countP_erase (cur s) hc
    simp only [take, List.countP_append, List.countP_singleton]
    show (s.inbox.erase c).countP (cur s) + (s.replies.countP (fun r => cur s r.call) +
      (if cur s c = true then 1 else 0)) ≤ s.flight.length
    omega
  · intro md
    obtain ⟨l1, l2, l3⟩ := l md
    refine ⟨l1, fun d m e => l2 d (mem d m) e, fun r m e => ?_⟩
    simp only [take, List.mem_append, List.mem_singleton] at m
    rcases m with m | rfl
    · exact l3 r m e
    · exact l2 c hc e

/-- The deployment files the device's next counter. -/
theorem file_inv (h : Inv B s) (o : Outcome) (p : List Nat) (f : Field) (hr : Room B f)
    (ho : ∀ c, f.owns c = s.f.owns c + if c = s.next then weight (some o) else 0)
    (hp : ∀ c, c ∈ p ↔ c ∈ s.plain ∨ (c = s.next ∧ o = .applied))
    (happ : o = .applied → ∃ r, (Entry.row r, true) ∈ f.folded ∧ r.writer = 0 ∧ r.counter = s.next)
    (hg : s.f.folded <+: f.folded)
    (hpend : ∀ r ∈ f.pending, r.writer = 0 → r ∈ s.f.pending ∨ (r.counter = s.next ∧ o = .logged))
    (hrefused : ∀ r, (Entry.row r, false) ∈ f.folded → r.writer = 0 →
      (Entry.row r, false) ∈ s.f.folded ∨ r ∈ s.f.pending) :
    Inv B { (file s o) with plain := p, f := f } := by
  obtain ⟨h, q, w, l⟩ := h
  have none : s.receipts[s.next]? = none := List.getElem?_eq_none (Nat.le_of_eq h.counted)
  have snoc : ∀ c, (s.receipts ++ [o])[c]? = if c = s.next then some o else s.receipts[c]? := by
    intro c; rw [get_snoc, h.counted]
  refine ⟨⟨hr, by simp [file, h.counted], fun c => ?_, fun c => ?_, fun c e => ?_, fun r m w => ?_,
    fun r m w => ?_, fun r m o' e => ?_, ?_, by show s.acked ≤ s.next + 1; have := h.acked; omega, h.inbox,
    h.replies⟩, q, w, l⟩
  · simp only [file]; rw [ho, snoc, h.owns]
    split
    · next e => subst e; rw [none]; simp [weight]
    · simp
  · simp only [file]; rw [hp, h.plain, snoc]
    split
    · next e => subst e; rw [none]; simp
    · next e => simp [e]
  · simp only [file] at e; rw [snoc] at e
    split at e
    · next k => subst k; simp at e; exact happ e
    · obtain ⟨r, m, rw0, rc⟩ := h.applied c e
      exact ⟨r, hg.subset m, rw0, rc⟩
  · simp only [file]
    rcases hpend r m w with k | ⟨k, e⟩
    · exact get_snoc_old (h.pending r k w)
    · rw [snoc]; simp [k, e]
  · simp only [file]
    rcases hrefused r m w with k | k
    · exact get_snoc_old (h.refused r k w)
    · exact get_snoc_old (h.pending r k w)
  · exact get_snoc_old (h.answers r m o' e)
  · simp only [file]; rw [List.take_append_of_le_length (by rw [h.counted]; exact h.acked)]
    exact h.known

/-- A step of the fields alone keeps the device's rows and receipts. -/
theorem field_inv (h : Inv B s) (g : Field) (hr : Room B g) (ho : ∀ c, g.owns c = s.f.owns c)
    (hg : s.f.folded <+: g.folded) (hpend : ∀ r ∈ g.pending, r.writer = 0 → r ∈ s.f.pending)
    (hrefused : ∀ r, (Entry.row r, false) ∈ g.folded → r.writer = 0 →
      (Entry.row r, false) ∈ s.f.folded ∨ r ∈ s.f.pending) :
    Inv B { s with f := g } := by
  obtain ⟨h, q, w, l⟩ := h
  refine ⟨⟨hr, h.counted, fun c => by rw [ho]; exact h.owns c, h.plain, fun c e => ?_,
    fun r m w => h.pending r (hpend r m w) w, fun r m w => ?_, h.answers, h.known, h.acked,
    h.inbox, h.replies⟩, q, w, l⟩
  · obtain ⟨r, m, rw0, rc⟩ := h.applied c e
    exact ⟨r, hg.subset m, rw0, rc⟩
  · rcases hrefused r m w with k | k
    · exact h.refused r k w
    · exact h.pending r k w

theorem owns_snoc (f : Field) (x : Row) (c : Nat) :
    (rowsOf f.folded ++ (f.pending ++ [x])).countP (mine c) =
      f.owns c + if mine c x then 1 else 0 := by
  simp [Field.owns, Field.log, List.countP_append]; omega

theorem filed_at (h : Core B s) (o : Outcome) : (s.receipts ++ [o])[s.next]? = some o := by
  rw [← h.counted]; exact List.getElem?_concat_length

/-- The deployment files a refusal, writing nothing of the row. -/
theorem refuse_inv (h : Inv B s) (o : Outcome) (ho : weight (some o) = 0) (hna : o ≠ .applied) :
    Inv B { (file s o) with plain := s.plain, f := s.f } :=
  file_inv B h o s.plain s.f h.core.room (fun c => by simp [ho]) (fun c => by simp [hna])
    (fun e => absurd e hna) (List.prefix_refl _) (fun _ m _ => Or.inl m) (fun _ m _ => Or.inl m)

theorem core_erase (h : Core B s) (r : Reply) : Core B { s with replies := s.replies.erase r } :=
  { h with
    answers := fun q m o e => h.answers q (List.mem_of_mem_erase m) o e
    replies := fun q m => h.replies q (List.mem_of_mem_erase m) }

theorem received_core (h : Core B s) (hr : r ∈ s.replies) (ho : r.answer = .filed o)
    (hc : r.call.counter = s.acked) : Core B (received s r o) := by
  have e := h.answers r hr o ho
  rw [hc] at e
  have lt := get_lt e
  refine { core_erase B h r with known := ?_, acked := ?_ }
  · show s.known ++ [o] = s.receipts.take (s.acked + 1)
    rw [List.take_add_one, e, h.known]; rfl
  · show s.acked + 1 ≤ s.next
    rw [← h.counted]; exact lt

theorem queue_drop (h : Inv B s) (hr : r ∈ s.replies) (he : r.call.session = s.session) :
    s.inbox.countP (cur s) + (s.replies.erase r).countP (fun r => cur s r.call) ≤
        (s.flight.erase r.call).length ∧ (s.flight.erase r.call).length ≤ window := by
  have c : cur s r.call = true := by simp [cur, he]
  have a := countP_erase (fun r : Reply => cur s r.call) hr
  simp only [c, ↓reduceIte] at a
  have b := length_erase_ge s.flight r.call
  have d : (s.flight.erase r.call).length ≤ s.flight.length := List.length_erase_le
  exact ⟨by have := h.queue; omega, by have := h.window; omega⟩

theorem drop_inv (h : Inv B s) (hr : r ∈ s.replies) (he : r.call.session = s.session) (x : Nat) :
    Inv B { s with replies := s.replies.erase r, flight := s.flight.erase r.call, sent := x } := by
  obtain ⟨q, w⟩ := queue_drop B h hr he
  refine ⟨{ core_erase B h.core r with }, q, w, fun md => ?_⟩
  obtain ⟨l1, l2, l3⟩ := h.lone md
  exact ⟨fun c m => l1 c (List.mem_of_mem_erase m), l2,
    fun q m e => l3 q (List.mem_of_mem_erase m) e⟩

theorem received_inv (h : Inv B s) (hp : s.mode = .Piped) (hr : r ∈ s.replies)
    (he : r.call.session = s.session) (ho : r.answer = .filed o) (hc : r.call.counter = s.acked) :
    Inv B (received s r o) := by
  obtain ⟨q, w⟩ := queue_drop B h hr he
  refine ⟨received_core B h.core hr ho hc, q, w, fun md => ?_⟩
  simp only [received, hp] at md
  rcases md with md | md <;> cases md

theorem send_inv (h : Inv B s) (hm : s.mode = .Piped) (hw : s.flight.length < window) (c : Call)
    (hc : c.session = s.session) (x : Nat) :
    Inv B { s with sent := x, flight := s.flight ++ [c], inbox := s.inbox ++ [c] } := by
  obtain ⟨h, q, w, l⟩ := h
  refine ⟨{ h with inbox := ?_ }, ?_, ?_, ?_⟩
  · intro d m
    simp only [List.mem_append, List.mem_singleton] at m
    rcases m with m | rfl
    · exact h.inbox d m
    · exact Nat.le_of_eq hc
  · show (s.inbox ++ [c]).countP (cur s) + s.replies.countP (fun r => cur s r.call) ≤
      (s.flight ++ [c]).length
    have e : cur s c = true := by simp [cur, hc]
    simp only [List.countP_append, List.countP_singleton, List.length_append,
      List.length_singleton, e, ↓reduceIte]
    omega
  · show (s.flight ++ [c]).length ≤ window
    simp only [List.length_append, List.length_singleton]; omega
  · intro md; simp only [hm] at md; rcases md with md | md <;> cases md

theorem lone_inv (h : Inv B s) (hf : s.flight = []) :
    Inv B { s with flight := [lone s], inbox := s.inbox ++ [lone s] } := by
  obtain ⟨h, q, w, l⟩ := h
  rw [hf] at q
  simp only [List.length_nil] at q
  have qi : s.inbox.countP (cur s) = 0 := by omega
  have qr : s.replies.countP (fun r => cur s r.call) = 0 := by omega
  rw [List.countP_eq_zero] at qi qr
  have e : cur s (lone s) = true := by simp [cur, lone]
  refine ⟨{ h with inbox := ?_ }, ?_, by simp [window], ?_⟩
  · intro d m
    simp only [List.mem_append, List.mem_singleton] at m
    rcases m with m | rfl
    · exact h.inbox d m
    · simp [lone]
  · show (s.inbox ++ [lone s]).countP (cur s) + s.replies.countP (fun r => cur s r.call) ≤
      [lone s].length
    rw [List.countP_append, (List.countP_eq_zero).mpr qi, (List.countP_eq_zero).mpr qr]
    simp [e]
  · intro _
    refine ⟨fun c m => by simpa [lone] using m, fun c m k => ?_, fun r m k => absurd k (qr r m)⟩
    simp only [List.mem_append, List.mem_singleton] at m
    rcases m with m | rfl
    · exact absurd k (qi c m)
    · rfl

theorem step_inv (h : Inv B s) (hs : Step B kind growth s l t) : Inv B t := by
  cases hs with
  | send hm hw => exact send_inv B h hm hw _ rfl _
  | other hm hw => exact send_inv B h hm hw _ rfl _
  | alone _ hf => exact lone_inv B h hf
  | stub _ hf => exact lone_inv B h hf
  | answered r o _ hr hss _ ho hc =>
    unfold answered; split
    · next hp => exact received_inv B h hp hr hss ho hc
    · exact leave_inv B (received_core B h.core hr ho hc) _
  | dropped r _ hr hss _ => exact drop_inv B h hr hss _
  | parked r v _ _ _ _ _ => exact leave_inv B (core_erase B h.core r) _
  | unpark _ _ _ _ =>
    have c := h.core
    exact ⟨⟨c.room, c.counted, c.owns, c.plain, c.applied, c.pending, c.refused, c.answers, c.known,
      c.acked, c.inbox, c.replies⟩, h.queue, h.window, fun e => by simp at e⟩
  | failed r _ _ _ _ _ => exact leave_inv B (core_erase B h.core r) _
  | closed _ => exact leave_inv B h.core _
  | again _ => exact leave_inv B h.core _
  | receipt c o hc _ _ ho => exact take_inv B h hc (fun o' e => by cases e; exact ho)
  | behind c hc _ _ => exact take_inv B h hc (fun o e => by cases e)
  | busy c hc _ _ _ _ => exact take_inv B h hc (fun o e => by cases e)
  | fail c hc => exact take_inv B h hc (fun o e => by cases e)
  | done c hc _ => exact take_inv B h hc (fun o e => by cases e)
  | stubbed j x hc =>
    exact take_inv B (refuse_inv B h .stubbed rfl (by decide)) hc
      (fun o e => by cases e; exact filed_at B h.core _)
  | thrown j x hc =>
    exact take_inv B (refuse_inv B h .refused rfl (by decide)) hc
      (fun o e => by cases e; exact filed_at B h.core _)
  | pure j x fs hc hk =>
    refine take_inv B (file_inv B h .logged s.plain _ ?_ ?_ (fun c => by simp) (fun e => by cases e)
      (List.prefix_refl _) ?_ (fun _ m _ => Or.inl m)) hc
      (fun o e => by cases e; exact filed_at B h.core _)
    · have r := h.core.room
      refine ⟨r.doc, fun q m => ?_, r.refused⟩
      simp only [List.mem_append, List.mem_singleton] at m
      rcases m with m | rfl
      · exact r.pending q m
      · rfl
    · intro c
      show (rowsOf s.f.folded ++ (s.f.pending ++ _)).countP (mine c) = _
      rw [owns_snoc]
      by_cases e : c = s.next
      · subst e; simp [mine, weight]
      · simp [mine, e, Ne.symm e]
    · intro q m _
      simp only [List.mem_append, List.mem_singleton] at m
      rcases m with m | rfl
      · exact Or.inl m
      · exact Or.inr ⟨rfl, rfl⟩
  | mixed j x v fs u hc hk hu hv =>
    obtain ⟨k, _⟩ := settled_kept B h.core.room hu
    refine take_inv B (file_inv B h .applied (s.plain ++ [s.next]) _ ⟨hv, k.room.pending, ?_⟩ ?_
      (fun c => by simp) (fun _ => ⟨_, List.mem_append_right _ (List.mem_singleton_self _), rfl, rfl⟩)
      (k.grows.trans (List.prefix_append _ _)) (fun q m _ => Or.inl (k.pending q m)) ?_) hc
      (fun o e => by cases e; exact filed_at B h.core _)
    · intro q m
      simp only [List.mem_append, List.mem_singleton, Prod.mk.injEq, Bool.false_eq_true,
        and_false, or_false] at m
      exact k.room.refused q m
    · intro c
      show (rowsOf (u.folded ++ _) ++ u.pending).countP (mine c) = _
      rw [log_row, List.countP_append, List.countP_cons, ← k.owns c]
      simp only [Field.owns, Field.log, List.countP_append]
      by_cases e : c = s.next
      · subst e; simp [mine, weight]; omega
      · simp [mine, e, Ne.symm e]
    · intro q m w
      simp only [List.mem_append, List.mem_singleton, Prod.mk.injEq, Bool.false_eq_true,
        and_false, or_false] at m
      exact k.refused q m
  | foreign w n g fs hw =>
    refine field_inv B h _ ⟨h.core.room.doc, fun q m => ?_, h.core.room.refused⟩ (fun c => ?_)
      (List.prefix_refl _) (fun q m e => ?_) (fun q m _ => Or.inl m)
    · simp only [List.mem_append, List.mem_singleton] at m
      rcases m with m | rfl
      · exact h.core.room.pending q m
      · rfl
    · show (rowsOf s.f.folded ++ (s.f.pending ++ _)).countP (mine c) = _
      rw [owns_snoc]; simp [mine, hw]
    · simp only [List.mem_append, List.mem_singleton] at m
      rcases m with m | rfl
      · exact m
      · exact absurd e hw
  | foreignMixed w n g v fs u hw hu hv =>
    obtain ⟨k, _⟩ := settled_kept B h.core.room hu
    refine field_inv B h _ ⟨hv, k.room.pending, ?_⟩ (fun c => ?_)
      (k.grows.trans (List.prefix_append _ _)) (fun q m _ => k.pending q m) ?_
    · intro q m
      simp only [List.mem_append, List.mem_singleton, Prod.mk.injEq, Bool.false_eq_true,
        and_false, or_false] at m
      exact k.room.refused q m
    · show (rowsOf (u.folded ++ _) ++ u.pending).countP (mine c) = _
      rw [log_row, List.countP_append, List.countP_cons, ← k.owns c]
      simp [Field.owns, Field.log, mine, hw]
    · intro q m _
      simp only [List.mem_append, List.mem_singleton, Prod.mk.injEq, Bool.false_eq_true,
        and_false, or_false] at m
      exact k.refused q m
  | outside v hv =>
    exact field_inv B h _ ⟨hv, h.core.room.pending, h.core.room.refused⟩ (fun _ => rfl)
      (List.prefix_refl _) (fun _ m _ => m) (fun _ m _ => Or.inl m)
  | settle g hg =>
    have k := settle_kept B h.core.room hg
    exact field_inv B h g k.room k.owns k.grows (fun q m _ => k.pending q m)
      (fun q m _ => k.refused q m)

/-! ## The properties, on every reachable state -/

theorem reach_inv (h : Reach B kind growth s) : Inv B s := by
  induction h with
  | init => exact init_inv B _
  | step _ st ih => exact step_inv B kind growth ih st

/-- `docs/spec/sync/push.yaml, Behind`: each counter filed as committed has its one row in the log,
folded or not; one filed refused has none. -/
theorem no_lost (h : Reach B kind growth s) (c : Nat) : s.f.owns c = weight s.receipts[c]? :=
  (reach_inv B kind growth h).core.owns c

/-- `docs/spec/fields/log.yaml, Hold`: a record's plain writes stand only beside its field write
applied, whatever plain writes and other mixed records committed beside it; no row of its counter
is refused or waits to be folded. -/
theorem half_none (h : Reach B kind growth s) (hc : c ∈ s.plain) :
    (∃ r, (Entry.row r, true) ∈ s.f.folded ∧ r.writer = 0 ∧ r.counter = c) ∧
      (∀ r, (Entry.row r, false) ∈ s.f.folded → r.writer = 0 → r.counter ≠ c) ∧
      ∀ r ∈ s.f.pending, r.writer = 0 → r.counter ≠ c := by
  have i := (reach_inv B kind growth h).core
  have a := (i.plain c).mp hc
  refine ⟨i.applied c a, fun r m w e => ?_, fun r m w e => ?_⟩
  · have := i.refused r m w; rw [e, a] at this; cases this
  · have := i.pending r m w; rw [e, a] at this; cases this

/-- The live row never passes Convex's bound, so no write of it fails for its size: a settle
refuses a pure row instead, and a mixed push refuses its own record. -/
theorem row_bound (h : Reach B kind growth s) : s.f.doc ≤ B :=
  (reach_inv B kind growth h).core.room.doc

/-- `docs/spec/fields/log.yaml, Settled`: a settle refuses only a pure row. -/
theorem refused_pure (h : Reach B kind growth s) (hr : (Entry.row r, false) ∈ s.f.folded) :
    r.kind = .pure :=
  (reach_inv B kind growth h).core.room.refused r hr

theorem receipts_stable (hs : Step B kind growth s l t) : s.receipts <+: t.receipts := by
  cases hs with
  | answered => unfold answered; split <;> exact List.prefix_refl _
  | _ => first | exact List.prefix_refl _ | exact List.prefix_append _ _

/-- A receipt never changes once filed: a stub of a counter that committed answers that receipt,
and the record's row stays in the log. -/
theorem committed_never_stubbed (h : Reach B kind growth s) (hs : Step B kind growth s l t)
    (e : s.receipts[c]? = some o) (ho : o.committed = true) :
    t.receipts[c]? = some o ∧ t.f.owns c = 1 := by
  obtain ⟨u, hu⟩ := receipts_stable B kind growth hs
  have k : t.receipts[c]? = some o := by rw [← hu, List.getElem?_append_left (get_lt e)]; exact e
  refine ⟨k, ?_⟩
  rw [no_lost B kind growth (.step h hs), k]
  cases o <;> simp_all [Outcome.committed, weight]

/-- Every answer on its way names its counter's receipt. -/
theorem answers_true (h : Reach B kind growth s) (hr : r ∈ s.replies) (ho : r.answer = .filed o) :
    s.receipts[r.call.counter]? = some o :=
  (reach_inv B kind growth h).core.answers r hr o ho

/-- What the device learned of each counter it no longer waits on is that counter's receipt. -/
theorem known_true (h : Reach B kind growth s) : s.known = s.receipts.take s.acked :=
  (reach_inv B kind growth h).core.known

/-- `docs/spec/sync/push.yaml, Serial`: the deployment holds one receipt a counter below its next. -/
theorem receipts_next (h : Reach B kind growth s) : s.receipts.length = s.next ∧ s.acked ≤ s.next :=
  let i := (reach_inv B kind growth h).core; ⟨i.counted, i.acked⟩

theorem filed_order (hs : Step B kind growth s l t) :
    (t.next = s.next ∧ t.receipts = s.receipts) ∨
      (t.next = s.next + 1 ∧ ∃ o, t.receipts = s.receipts ++ [o]) := by
  cases hs with
  | answered => unfold answered; split <;> exact Or.inl ⟨rfl, rfl⟩
  | _ => first | exact Or.inl ⟨rfl, rfl⟩ | exact Or.inr ⟨rfl, _, rfl⟩

/-- `docs/spec/sync/push.yaml, Serial`: the session's queue never holds more than Convex's 1,000
mutations, however many records wait unanswered across a reconnect. -/
theorem queue_bound (h : Reach B kind growth s) : s.inbox.countP (cur s) ≤ window := by
  have i := reach_inv B kind growth h
  have := i.queue; have := i.window; omega

theorem adv_step (hm : m ≠ .Ended) (hi : i = .Answered ∨ i = .Untyped ∨ i = .Again) :
    Resent.Step m i (adv m i) := by
  cases m <;> rcases hi with rfl | rfl | rfl <;> first | exact absurd rfl hm | constructor

theorem blame_is (s : Sys) : blame s = .Answered ∨ blame s = .Untyped ∨ blame s = .Again := by
  unfold blame; split <;> simp

theorem answered_mode (s : Sys) (r : Reply) (o : Outcome) : (answered s r o).mode = .Piped := by
  unfold answered; split
  · next hp => exact hp
  · rfl

theorem answered_f (s : Sys) (r : Reply) (o : Outcome) : (answered s r o).f = s.f := by
  unfold answered; split <;> rfl

theorem answered_inbox (s : Sys) (r : Reply) (o : Outcome) : (answered s r o).inbox = s.inbox := by
  unfold answered; split <;> rfl

/-- `docs/spec/sync/push.yaml, Resent`: a step moves the device's mode exactly as the machine's
step for the event it names, and a step naming none leaves the mode. -/
theorem mode_resent (hs : Step B kind growth s l t) :
    (∀ i, l = .device (some i) → Resent.Step s.mode i t.mode) ∧
      ((∀ i, l ≠ .device (some i)) → t.mode = s.mode) := by
  cases hs with
  | answered r o hm =>
    refine ⟨fun i e => ?_, fun n => absurd rfl (n _)⟩
    cases e; rw [answered_mode]
    have := adv_step hm (i := .Answered) (Or.inl rfl)
    cases k : s.mode <;> rw [k] at this hm <;> first | exact absurd rfl hm | exact this
  | failed _ hm =>
    exact ⟨fun i e => (by cases e; exact adv_step hm (Or.inr (Or.inl rfl))), fun n => absurd rfl (n _)⟩
  | closed hm =>
    exact ⟨fun i e => (by cases e; exact adv_step hm (blame_is s)), fun n => absurd rfl (n _)⟩
  | again hm =>
    exact ⟨fun i e => (by cases e; exact adv_step hm (Or.inr (Or.inr rfl))), fun n => absurd rfl (n _)⟩
  | parked r v hm =>
    refine ⟨fun i e => ?_, fun n => absurd rfl (n _)⟩
    cases e
    rcases hm with k | k <;> rw [k] <;> constructor
  | unpark w v hm =>
    refine ⟨fun i e => ?_, fun n => absurd rfl (n _)⟩
    cases e; rw [hm]; exact Resent.Step.Parked_Folded_Piped rfl
  | _ => exact ⟨fun i e => (by cases e), fun _ => rfl⟩

theorem adv_stub (h : adv m i = .Stubbed) (hn : m ≠ .Stubbed) :
    (m = .Alone ∨ m = .Isolated) ∧ i = .Untyped := by
  cases m <;> cases i <;> simp_all [adv]

theorem label_stale (hs : Step B kind growth s l t) : l ≠ .device (some .Stale) := by
  cases hs with
  | closed _ =>
    intro e; simp only [Label.device.injEq, Option.some.injEq] at e
    rcases blame_is s with k | k | k <;> rw [k] at e <;> cases e
  | _ => intro e; cases e

theorem resent_prepared (h : Resent.Step m i .Prepared) (hm : m ≠ .Prepared) : i = .Stale := by
  cases h <;> first | rfl | exact absurd rfl hm

theorem resent_isolated (h : Resent.Step m i .Isolated) (hm : m ≠ .Isolated) : m = .Prepared := by
  cases h <;> first | rfl | exact absurd rfl hm

theorem step_unprepared (hs : Step B kind growth s l t)
    (hm : s.mode ≠ .Prepared ∧ s.mode ≠ .Isolated) : t.mode ≠ .Prepared ∧ t.mode ≠ .Isolated := by
  obtain ⟨hd, hn⟩ := mode_resent B kind growth hs
  by_cases e : ∃ i, l = .device (some i)
  · obtain ⟨i, rfl⟩ := e
    have k := hd i rfl
    refine ⟨fun ht => ?_, fun ht => ?_⟩ <;> rw [ht] at k
    · exact label_stale B kind growth hs (by rw [resent_prepared k hm.1])
    · exact hm.1 (resent_isolated k hm.2)
  · rw [hn (fun i e' => e ⟨i, e'⟩)]; exact hm

/-- `docs/spec/sync/push.yaml, Resent`: no step of this model answers stale, so its device never
prepares a record first, nor sends one so prepared alone. -/
theorem reach_unprepared (h : Reach B kind growth s) :
    s.mode ≠ .Prepared ∧ s.mode ≠ .Isolated := by
  induction h with
  | init => simp [init]
  | step _ hs ih => exact step_unprepared B kind growth hs ih

/-- `docs/spec/sync/push.yaml, Resent`: the device stubs a record only after an untyped failure met
it as the one call of its session, which holds no query: the lone record's own error answer, or a
1011 while it was on the wire. -/
theorem stub_isolated (h : Reach B kind growth s) (hs : Step B kind growth s l t)
    (hn : s.mode ≠ .Stubbed) (ht : t.mode = .Stubbed) :
    s.mode = .Alone ∧ l = .device (some .Untyped) ∧
      (⟨s.acked, .record, s.session, s.seeds s.acked⟩ ∈ s.flight ∨
        ∃ r ∈ s.replies, r.call = ⟨s.acked, .record, s.session, s.seeds s.acked⟩ ∧ r.answer = .failed) ∧
      (∀ c ∈ s.flight, c = ⟨s.acked, .record, s.session, s.seeds s.acked⟩) ∧
      (∀ c ∈ s.inbox, cur s c = true → c = ⟨s.acked, .record, s.session, s.seeds s.acked⟩) ∧
      ∀ r ∈ s.replies, cur s r.call = true → r.call = ⟨s.acked, .record, s.session, s.seeds s.acked⟩ := by
  have i := reach_inv B kind growth h
  have alone : s.mode = .Alone → lone s = ⟨s.acked, .record, s.session, s.seeds s.acked⟩ := fun e => by
    simp [lone, e]
  cases hs with
  | answered r o =>
    rw [answered_mode] at ht; cases ht
  | failed r _ hr he hl hf =>
    have am := (adv_stub ht hn).1.resolve_right (reach_unprepared B kind growth h).2
    obtain ⟨l1, l2, l3⟩ := i.lone (Or.inl am)
    rw [alone am] at l1 l2 l3
    exact ⟨am, rfl, Or.inr ⟨r, hr, l3 r hr (by simp [cur, he]), hf⟩, l1, l2, l3⟩
  | closed _ =>
    have am := (adv_stub ht hn).1.resolve_right (reach_unprepared B kind growth h).2
    have ai := (adv_stub ht hn).2
    obtain ⟨l1, l2, l3⟩ := i.lone (Or.inl am)
    rw [alone am] at l1 l2 l3
    refine ⟨am, by rw [ai], Or.inl ?_, l1, l2, l3⟩
    unfold blame at ai
    split at ai
    · next k =>
      obtain ⟨c, m, _⟩ := List.any_eq_true.mp k
      rw [← l1 c m]; exact m
    · cases ai
  | again _ =>
    have := adv_stub ht hn; cases this.2
  | parked => cases ht
  | unpark => cases ht
  | _ => exact absurd ht hn

/-- The only stub the deployment ever receives is the device's first unanswered record, sent
alone once the stubbed mode emptied its session. -/
theorem stub_head (hs : Step B kind growth s l t) (ht : c ∈ t.inbox) (hn : c ∉ s.inbox)
    (hstub : c.load = .stub) : s.mode = .Stubbed ∧ c = ⟨s.acked, .stub, s.session, s.seeds s.acked⟩ ∧ s.flight = [] := by
  cases hs with
  | send =>
    simp only [List.mem_append, List.mem_singleton] at ht
    rcases ht with m | rfl
    · exact absurd m hn
    · cases hstub
  | other =>
    simp only [List.mem_append, List.mem_singleton] at ht
    rcases ht with m | rfl
    · exact absurd m hn
    · cases hstub
  | alone hm hf =>
    simp only [List.mem_append, List.mem_singleton] at ht
    rcases ht with m | rfl
    · exact absurd m hn
    · simp [lone, hm] at hstub
  | stub hm hf =>
    simp only [List.mem_append, List.mem_singleton] at ht
    rcases ht with m | rfl
    · exact absurd m hn
    · exact ⟨hm, by simp [lone, hm], hf⟩
  | answered => rw [answered_inbox] at ht; exact absurd ht hn
  | receipt => exact absurd (List.mem_of_mem_erase ht) hn
  | behind => exact absurd (List.mem_of_mem_erase ht) hn
  | busy => exact absurd (List.mem_of_mem_erase ht) hn
  | fail => exact absurd (List.mem_of_mem_erase ht) hn
  | done => exact absurd (List.mem_of_mem_erase ht) hn
  | stubbed => exact absurd (List.mem_of_mem_erase ht) hn
  | thrown => exact absurd (List.mem_of_mem_erase ht) hn
  | pure => exact absurd (List.mem_of_mem_erase ht) hn
  | mixed => exact absurd (List.mem_of_mem_erase ht) hn
  | _ => exact absurd ht hn

/-- `docs/spec/fields/log.yaml, Hold`: a pure record's push appends its one log row and writes
nothing else of the row: not the live row, its fold or its control. -/
theorem pure_appends (hs : Step B kind growth s .append t) :
    ∃ r : Row, r.kind = .pure ∧ t.f = { s.f with pending := s.f.pending ++ [r] } := by
  cases hs with
  | pure => exact ⟨_, rfl, rfl⟩
  | foreign => exact ⟨_, rfl, rfl⟩

/-- Only a settle, a mixed push settling inline, or an outside write moves the live row or what
the fields folded. -/
theorem field_writers (hs : Step B kind growth s l t)
    (hc : t.f.doc ≠ s.f.doc ∨ t.f.folded ≠ s.f.folded ∨ t.f.moved ≠ s.f.moved) :
    l = .settle ∨ l = .mixed ∨ l = .outside := by
  cases hs with
  | answered => rw [answered_f] at hc; rcases hc with c | c | c <;> exact absurd rfl c
  | settle => exact Or.inl rfl
  | mixed => exact Or.inr (Or.inl rfl)
  | foreignMixed => exact Or.inr (Or.inl rfl)
  | outside => exact Or.inr (Or.inr rfl)
  | _ => exfalso; rcases hc with c | c | c <;> exact c rfl

theorem settle_grows (hs : Settle B f g) : f.folded <+: g.folded := by
  cases hs <;> exact List.prefix_append _ _

theorem settled_grows (hs : Settled B f g) : f.folded <+: g.folded := by
  induction hs with
  | done => exact List.prefix_refl _
  | step s _ ih => exact (settle_grows B s).trans ih

/-- `docs/spec/fields/feeds.yaml, Tail`: no step rewrites what is folded, so the tail a page's
watch reads past its cursor only grows. -/
theorem folded_grows (hs : Step B kind growth s l t) : s.f.folded <+: t.f.folded := by
  cases hs with
  | answered => rw [answered_f]; exact List.prefix_refl _
  | mixed _ _ _ _ _ _ _ hu => exact (settled_grows B hu).trans (List.prefix_append _ _)
  | foreignMixed _ _ _ _ _ _ _ hu => exact (settled_grows B hu).trans (List.prefix_append _ _)
  | settle _ hg => exact settle_grows B hg
  | _ => exact List.prefix_refl _

theorem answered_seeds (s : Sys) (r : Reply) (o : Outcome) : (answered s r o).seeds = s.seeds := by
  unfold answered; split <;> rfl

/-- `docs/spec/mutations/admission.yaml, Claim`: every record or stub the deployment receives
carries its counter's seed, so a stub of a filed counter always meets its receipt. -/
theorem seeds_match (h : Reach B kind growth s) :
    ∀ c ∈ s.inbox, c.load ≠ .other → c.seed = s.seeds c.counter := by
  induction h with
  | init => intro c m; simp [init] at m
  | step _ hs ih =>
    intro c m k
    cases hs with
    | send | other | alone | stub =>
      simp only [List.mem_append, List.mem_singleton] at m
      rcases m with m | rfl
      · exact ih c m k
      · first | rfl | exact absurd rfl k
    | answered => rw [answered_inbox] at m; rw [answered_seeds]; exact ih c m k
    | _ => first | exact ih c m k | exact ih c (List.mem_of_mem_erase m) k

/-! ## A writer's render: its own rows over the row, rebased once a move

`docs/spec/fields/log.yaml, Reads, Render`. A handler reads the row with its writer's own unfolded
rows folded over it. The writer keeps that as a document of its own, `Render`: `over k x`, its
unfolded rows folded over the row at stamp `k`, or `rebase`, holding none. The stamp names the
row's state, its `through`, the control's version and the row's digest together: every settle's
commit, one that refuses or folds nothing included, and a write outside the log each move it. Only the writer's own calls write the render, one at a time, so no
settle writes it and no push conflicts with a settle over it. A push in `over k x` whose row is
still at `k` extends `x` by its own record; one whose row moved, or in `rebase`, folds its
unfolded rows over the row once and returns to `over`. A push whose handler writes the field
without reading it turns the render to `rebase`, so the next read folds its record. A settle commits any prefix of the log,
however its slice was narrowed or capped.

Values are the rows folded so far in order (`List Nat`), so a fold is an append.

- `render_exact`: `over k x` at the row's stamp is exactly its unfolded rows over the row.
- `folded_moves`: each own row is folded once by its own push and at most once more for each move
  of the row or blind write it waited through unfolded, so a burst of `k` pushes across `m` moves folds at most
  `k` rows plus, at each move, the writer's rows still unfolded.
-/

inductive Render where
  | over (k : Nat) (x : List Nat)
  | rebase
  deriving DecidableEq, Repr

structure Writer where
  /-- The writer's own rows, in log order. -/
  log : List Nat
  /-- How many of them the settles consumed. -/
  consumed : Nat
  /-- The row's state and value. -/
  stamp : Nat
  row : List Nat
  render : Render
  /-- How many times each own row was folded into a render. -/
  folds : Nat → Nat
  /-- How many moves of the row each own row waited through unfolded. -/
  waited : Nat → Nat

/-- The render names a state the row has left, or none. -/
def Writer.stale (w : Writer) : Bool :=
  match w.render with
  | .over k _ => k != w.stamp
  | .rebase => true

def Writer.extend (w : Writer) (x : List Nat) (o : Nat) : Writer :=
  { w with
    log := w.log ++ [o], render := .over w.stamp (x ++ [o]),
    folds := fun i => if i = w.log.length then 1 else w.folds i,
    waited := fun i => if i = w.log.length then 0 else w.waited i }

def Writer.rebased (w : Writer) (o : Nat) : Writer :=
  { w with
    log := w.log ++ [o], render := .over w.stamp (w.row ++ w.log.drop w.consumed ++ [o]),
    folds := fun i =>
      if i = w.log.length then 1
      else if w.consumed ≤ i ∧ i < w.log.length then w.folds i + 1 else w.folds i,
    waited := fun i => if i = w.log.length then 0 else w.waited i }

/-- The render a push leaves: the writer's state extended by its record, or rebased once. -/
def Writer.push (w : Writer) (o : Nat) : Writer :=
  match w.render with
  | .over k x => if k = w.stamp then w.extend x o else w.rebased o
  | .rebase => w.rebased o

/-- A push whose handler writes the field without reading it logs its record and turns the render
to `rebase`, folding nothing, so the next read folds it; each own row still unfolded under a fresh
render waits through the flip as through a move. -/
def Writer.blind (w : Writer) (o : Nat) : Writer :=
  { w with
    log := w.log ++ [o], render := .rebase,
    folds := fun i => if i = w.log.length then 0 else w.folds i,
    waited := fun i =>
      if i = w.log.length then 0
      else if w.consumed ≤ i ∧ w.stale = false then w.waited i + 1 else w.waited i }

/-- The row moves to `row`, its own rows below `m` consumed; each own row still unfolded waits
through the move. -/
def Writer.moved (w : Writer) (m : Nat) (row : List Nat) : Writer :=
  { w with
    consumed := m, stamp := w.stamp + 1, row := row,
    waited := fun i => if m ≤ i ∧ i < w.log.length then w.waited i + 1 else w.waited i }

inductive Moves : Writer → Writer → Prop where
  | push (o : Nat) : Moves w (w.push o)
  | blind (o : Nat) : Moves w (w.blind o)
  /-- A settle commits other writers' rows and any prefix of the own rows it has not consumed. -/
  | commit (m : Nat) (others : List Nat) : w.consumed ≤ m → m ≤ w.log.length →
      Moves w (w.moved m (w.row ++ others ++ (w.log.drop w.consumed).take (m - w.consumed)))
  /-- A write outside the log replaces the row. -/
  | outside (row : List Nat) : Moves w (w.moved w.consumed row)

structure Rendered (w : Writer) : Prop where
  bounds : w.consumed ≤ w.log.length
  ahead : ∀ k x, w.render = .over k x → k ≤ w.stamp
  exact : ∀ x, w.render = .over w.stamp x → x = w.row ++ w.log.drop w.consumed
  /-- A row waiting unfolded under a stale render owes the rebase that will fold it again. -/
  budget : ∀ i, i < w.log.length →
    w.folds i + (if w.consumed ≤ i ∧ w.stale = true then 1 else 0) ≤ 1 + w.waited i

def Writer.start : Writer :=
  { log := [], consumed := 0, stamp := 0, row := [], render := .rebase, folds := fun _ => 0,
    waited := fun _ => 0 }

theorem start_rendered : Rendered Writer.start :=
  ⟨Nat.le_refl _, by simp [Writer.start], by simp [Writer.start], by simp [Writer.start]⟩

theorem extend_rendered {w : Writer} (h : Rendered w) (o : Nat)
    (e : w.render = .over w.stamp x) : Rendered (w.extend x o) := by
  have hx := h.exact x e
  have fresh : (w.extend x o).stale = false := by simp [Writer.stale, Writer.extend]
  refine ⟨?_, ?_, ?_, ?_⟩
  · simp only [Writer.extend, List.length_append, List.length_singleton]; have := h.bounds; omega
  · intro k y e'; simp only [Writer.extend, Render.over.injEq] at e' ⊢; omega
  · intro y e'
    simp only [Writer.extend, Render.over.injEq, true_and] at e' ⊢
    rw [← e', hx, List.drop_append_of_le_length h.bounds]; simp
  · intro i hi
    rw [fresh]
    simp only [Writer.extend, List.length_append, List.length_singleton] at hi ⊢
    by_cases k : i = w.log.length
    · simp [k]
    · simp only [k, ↓reduceIte, Bool.false_eq_true, and_false]
      have := h.budget i (by omega); split at this <;> omega

theorem rebased_rendered {w : Writer} (h : Rendered w) (o : Nat) (hs : w.stale = true) :
    Rendered (w.rebased o) := by
  have fresh : (w.rebased o).stale = false := by simp [Writer.stale, Writer.rebased]
  refine ⟨?_, ?_, ?_, ?_⟩
  · simp only [Writer.rebased, List.length_append, List.length_singleton]; have := h.bounds; omega
  · intro k y e'; simp only [Writer.rebased, Render.over.injEq] at e' ⊢; omega
  · intro y e'
    simp only [Writer.rebased, Render.over.injEq, true_and] at e' ⊢
    rw [← e', List.drop_append_of_le_length h.bounds]; simp
  · intro i hi
    rw [fresh]
    simp only [Writer.rebased, List.length_append, List.length_singleton] at hi ⊢
    by_cases k : i = w.log.length
    · simp [k]
    · have b := h.budget i (by omega)
      rw [hs] at b
      simp only [k, ↓reduceIte, Bool.false_eq_true, and_false]
      by_cases c : w.consumed ≤ i
      · simp only [c, true_and, show i < w.log.length by omega, ↓reduceIte] at b ⊢; omega
      · simp only [c, false_and, ↓reduceIte] at b ⊢; omega

theorem moved_rendered {w : Writer} (h : Rendered w) {m : Nat} (row : List Nat)
    (hl : m ≤ w.log.length) : Rendered (w.moved m row) := by
  have stale : (w.moved m row).stale = true := by
    unfold Writer.stale
    split
    · next k x e =>
      have := h.ahead k x (by simpa [Writer.moved] using e)
      simp [Writer.moved]; omega
    · rfl
  refine ⟨by simpa [Writer.moved] using hl, ?_, ?_, ?_⟩
  · intro k x e; have := h.ahead k x (by simpa [Writer.moved] using e); simp [Writer.moved]; omega
  · intro x e
    have := h.ahead _ x (by simpa [Writer.moved] using e)
    omega
  · intro i hi
    rw [stale]
    simp only [Writer.moved] at hi ⊢
    have b := h.budget i hi
    by_cases c : m ≤ i
    · simp only [c, hi, and_self, ↓reduceIte]; split at b <;> omega
    · simp only [c, false_and, ↓reduceIte]; split at b <;> omega

theorem blind_rendered {w : Writer} (h : Rendered w) (o : Nat) : Rendered (w.blind o) := by
  have stale : (w.blind o).stale = true := by simp [Writer.stale, Writer.blind]
  refine ⟨?_, fun k x e => by simp [Writer.blind] at e, fun x e => by simp [Writer.blind] at e, ?_⟩
  · simp only [Writer.blind, List.length_append, List.length_singleton]; have := h.bounds; omega
  · intro i hi
    rw [stale]
    simp only [Writer.blind, List.length_append, List.length_singleton] at hi ⊢
    by_cases k : i = w.log.length
    · simp only [k, ↓reduceIte]; split <;> omega
    · have b := h.budget i (by omega)
      simp only [k, ↓reduceIte]
      by_cases c : w.consumed ≤ i <;> cases e : w.stale <;> simp [c, e] at b ⊢ <;> omega

theorem moves_rendered (h : Rendered w) (m : Moves w t) : Rendered t := by
  cases m with
  | blind o => exact blind_rendered h o
  | push o =>
    unfold Writer.push
    split
    · next k x e =>
      split
      · next same => subst same; exact extend_rendered h o e
      · next moved => exact rebased_rendered h o (by simp [Writer.stale, e, moved])
    · next e => exact rebased_rendered h o (by simp [Writer.stale, e])
  | commit m others _ hl => exact moved_rendered h _ hl
  | outside row => exact moved_rendered h row h.bounds

inductive Run : Writer → Prop where
  | start : Run Writer.start
  | step : Run w → Moves w t → Run t

theorem run_rendered (h : Run w) : Rendered w := by
  induction h with
  | start => exact start_rendered
  | step _ m ih => exact moves_rendered ih m

/-- `docs/spec/fields/log.yaml, Render`: a writer in `over` at the row's stamp holds exactly its
unfolded rows folded over the row. -/
theorem render_exact (h : Run w) (e : w.render = .over w.stamp x) :
    x = w.row ++ w.log.drop w.consumed :=
  (run_rendered h).exact x e

/-- Each own row is folded once by its own push and at most once more for each move of the row,
or blind write of its writer, it waited through unfolded. -/
theorem folded_moves (h : Run w) (hi : i < w.log.length) : w.folds i ≤ 1 + w.waited i := by
  have := (run_rendered h).budget i hi
  omega

/-! ## The settle wait -/

/-- A control version a settle has passed, or the version of a row with backlog left to fold. -/
def ahead (s : Sys) (v : Nat) : Prop :=
  v < s.f.folded.length ∨ (v = s.f.folded.length ∧ s.f.pending ≠ [])

theorem settle_len (hs : Settle B f g) : f.folded.length < g.folded.length := by
  cases hs <;> simp

theorem ahead_le (ha : ahead s v) : v ≤ s.f.folded.length := by
  rcases ha with k | ⟨k, _⟩ <;> omega

/-- No step undoes a version: what folds passes it, what does not keeps its backlog. -/
theorem ahead_step (hs : Step B kind growth s l t) (ha : ahead s v) : ahead t v := by
  have le := ahead_le ha
  cases hs with
  | answered => unfold ahead; rw [answered_f]; exact ha
  | pure =>
    rcases ha with k | ⟨k, _⟩
    · exact Or.inl k
    · exact Or.inr ⟨k, by simp [take, file]⟩
  | foreign =>
    rcases ha with k | ⟨k, _⟩
    · exact Or.inl k
    · exact Or.inr ⟨k, by simp⟩
  | mixed _ _ _ _ _ _ _ hu =>
    have := (settled_grows B hu).length_le
    left; simp only [take, file, List.length_append, List.length_singleton]; omega
  | foreignMixed _ _ _ _ _ _ _ hu =>
    have := (settled_grows B hu).length_le
    left; simp only [List.length_append, List.length_singleton]; omega
  | settle g hg =>
    have := settle_len B hg
    left; show v < g.folded.length; omega
  | _ => exact ha

/-- Every answer behind the settle on its way, and the version the device waits on, is ahead. -/
def Waits (s : Sys) : Prop :=
  (∀ r ∈ s.replies, ∀ v, r.answer = .busy v → ahead s v) ∧
    ∀ w v, s.mode = .Parked w v → ahead s v

theorem adv_parked (h : adv m i = .Parked w v) (hi : i = .Answered ∨ i = .Untyped ∨ i = .Again) :
    m = .Parked w v := by
  rcases hi with rfl | rfl | rfl <;> cases m <;> simp_all [adv]

theorem waits_step (hw : Waits s) (hs : Step B kind growth s l t) : Waits t := by
  have up : ∀ v, ahead s v → ahead t v := fun _ => ahead_step B kind growth hs
  obtain ⟨hr, hm⟩ := hw
  have keep : t.replies ⊆ s.replies → (∀ w v, t.mode = .Parked w v → s.mode = .Parked w v) →
      Waits t := fun a b => ⟨fun r m v e => up v (hr r (a m) v e), fun w v e => up v (hm w v (b w v e))⟩
  have took : ∀ c a, (∀ v, a ≠ .busy v) → t.replies = s.replies ++ [⟨c, a⟩] → t.mode = s.mode →
      Waits t := fun c a na er em => by
    refine ⟨fun r m v e => ?_, fun w v e => up v (hm w v (em ▸ e))⟩
    rw [er] at m
    simp only [List.mem_append, List.mem_singleton] at m
    rcases m with m | rfl
    · exact up v (hr r m v e)
    · exact absurd e (na v)
  cases hs with
  | answered r o =>
    refine keep (fun x m => ?_) (fun w v e => ?_)
    · unfold answered at m; split at m <;> exact List.mem_of_mem_erase m
    · rw [answered_mode] at e; cases e
  | failed r =>
    exact keep (fun _ m => List.mem_of_mem_erase m)
      (fun w v e => adv_parked e (Or.inr (Or.inl rfl)))
  | closed => exact keep (fun _ m => m) (fun w v e => adv_parked e (blame_is s))
  | again => exact keep (fun _ m => m) (fun w v e => adv_parked e (Or.inr (Or.inr rfl)))
  | dropped => exact keep (fun _ m => List.mem_of_mem_erase m) (fun _ _ e => e)
  | parked r v _ hr' _ he =>
    refine ⟨fun q m x e => up x (hr q (List.mem_of_mem_erase m) x e), fun w x e => ?_⟩
    cases e; exact up _ (hr r hr' _ he)
  | unpark => exact keep (fun _ m => m) (fun _ _ e => by cases e)
  | busy c _ _ _ _ hp =>
    refine ⟨fun r m v e => ?_, fun w v e => up v (hm w v e)⟩
    simp only [take, List.mem_append, List.mem_singleton] at m
    rcases m with m | rfl
    · exact up v (hr r m v e)
    · cases e; exact Or.inr ⟨rfl, hp⟩
  | receipt c o => exact took c _ (fun _ e => by cases e) rfl rfl
  | behind c => exact took c _ (fun _ e => by cases e) rfl rfl
  | fail c => exact took c _ (fun _ e => by cases e) rfl rfl
  | done c => exact took c _ (fun _ e => by cases e) rfl rfl
  | stubbed j x => exact took _ _ (fun _ e => by cases e) rfl rfl
  | thrown j x => exact took _ _ (fun _ e => by cases e) rfl rfl
  | pure j x => exact took _ _ (fun _ e => by cases e) rfl rfl
  | mixed j x => exact took _ _ (fun _ e => by cases e) rfl rfl
  | _ => exact keep (fun _ m => m) (fun _ _ e => e)

theorem reach_waits (h : Reach B kind growth s) : Waits s := by
  induction h with
  | init => exact ⟨fun r m => by simp [init] at m, fun w v e => by simp [init] at e⟩
  | step _ st ih => exact waits_step B kind growth ih st

/-- `docs/spec/fields/log.yaml, Hold`: the step that answers a record behind the settle files
nothing, moves no field and keeps nothing as rejected. -/
theorem busy_nothing (hs : Step B kind growth s l t) (hr : (⟨c, .busy v⟩ : Reply) ∈ t.replies)
    (hn : (⟨c, .busy v⟩ : Reply) ∉ s.replies) : t.receipts = s.receipts ∧ t.f = s.f := by
  cases hs
  case busy => exact ⟨rfl, rfl⟩
  all_goals exfalso; apply hn
  all_goals first
    | exact hr
    | exact List.mem_of_mem_erase hr
    | (simp only [take, file, List.mem_append, List.mem_singleton, Reply.mk.injEq, reduceCtorEq,
        and_false, or_false] at hr; exact hr)
    | (unfold answered at hr; split at hr <;> exact List.mem_of_mem_erase hr)

/-- `docs/spec/sync/push.yaml, Resent`: the version a parked record waits on is passed already, or
the next settle passes it, and that settle is always enabled. -/
theorem parked_ends (h : Reach B kind growth s) (hm : s.mode = .Parked w v) :
    v < s.f.folded.length ∨ ∃ g, Settle B s.f g ∧ v < g.folded.length := by
  rcases (reach_waits B kind growth h).2 w v hm with k | ⟨k, hp⟩
  · exact Or.inl k
  · right
    obtain ⟨r, rest, e⟩ : ∃ r rest, s.f.pending = r :: rest := by
      cases q : s.f.pending with
      | nil => exact absurd q hp
      | cons r rest => exact ⟨r, rest, rfl⟩
    cases mv : s.f.moved
    · exact ⟨_, .refuse [] rest r mv (by simp [e]) (by simp), by simp [k]⟩
    · exact ⟨_, .adopt mv, by simp [k]⟩

end Embedded.Appended
