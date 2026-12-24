/-!
# A push waits for the sender records it seals under, and a refused record refuses it

The executable model of `docs/spec/sync/keys.yaml, Withheld, Declined, Stubbed, Filed`: what a device's store and driver keep of
its sender records, its queued pushes and what the deployment decided of each.

A run that seals under a key the deployment never filed draws that key's sender record, which a
commit of its own keeps ahead of the commit that queues the run's push. The driver sends the
queue's front, in order. A record not yet answered holds every push sealing under its key, unless
the push carries the record's root (Borne). The answer to a record is one of three:

- `filed`: the deployment holds it, and the device drops it.
- `refused`: the deployment read the keyring and refused the record: the caller holds no seat in it,
  no keyring stands under its root, or the record is malformed. The device keeps the record as
  refused, in its store, as long as it keeps the key, which still opens what its author wrote, and
  seals under that key no more.
  A record sent again that the deployment holds is answered `filed`, whoever has a seat then: its
  admission was decided as it was first filed (`filed_stands`).
- `undecided`: the deployment decided nothing of the record: a reset or another wire contract
  stands, the call came signed out, or it failed untyped. The record stays as it was.

A push sealing under a refused record goes as a stub: its identity and the refusal, none of its
values, so its counter is taken, its caller hears a typed refusal and its device keeps it as a
`rejected` revision. A push the deployment refuses that carries a root refuses the records under that
root, as the root was never filed.

`refused` is the deployment's decision as it answers, never a claim that it would answer so for
good: a member seated again meanwhile has lost the writes the refusal took, each told, as he would
had they been sent while he was out. His next seal draws a key of its own.

The answers are any the deployment may give, in any order, so a member removed, seated again, or
removed from one space of two is a sequence of them and needs no state here.

A sealed value names its key by a handle, `h`, alone (`docs/spec/sync/seal.yaml, Enveloped`). A draw
takes no key whose handle another key of the device has, among those it keeps a record of and those
the deployment filed, so a handle names one key of the device's. An emptying, which the model leaves
out, drops records its replayed pushes still name, so the device's draw passes over the handles of the
pushes a reopen queues again too. The limit: a member who learns a refused handle can seal a value
under a key of that handle, and a push of the device's that copies his value is refused as a stub.

What is proved, for any handle `h`:

- No push lands sealing under a key the deployment never filed (`landed_filed`), whatever is
  answered, lost, crashed or refused.
- No write is lost: a queued push stays queued or is sent, whole or as a stub (`kept`).
- Every hold ends: decided answers to the unanswered records leave none (`decided_ends`), and a queue
  no record holds empties (`drains`).
- An undecided answer changes nothing (`undecided_idle`).
- A refusal survives a crash and a reopen (`refusal_stands`), so a push queued behind it, or queued
  by a run that sealed before it, is never sent whole.
- A push sealing under no refused or unanswered record goes whole (`other_goes`), whatever handles
  the keys were drawn with: a space that refused nothing loses nothing.

`landed_filed` needs both halves. Dropping a record on an undecided answer, or on a refusal, lands a
push that opens for no one (`dropped_lands`).

What the model assumes and today's build does not do: a push that carries a root files the sender
records under it in its own transaction, as outbox format 26 does. Today such a record goes by an
append of its own once the root is answered, so a refusal between the two finds the push landed.
A record is sent only once its root is answered, so no refusal of it is for a root still unanswered.
-/

namespace Embedded.Ordered

inductive Status where
  | unanswered
  | refused
deriving DecidableEq, Repr

/-- A sender record the store keeps: its key's id, its audience's root, and what the deployment
decided of it. -/
structure Rec where
  key : Nat
  root : Nat
  status : Status
deriving DecidableEq, Repr

/-- A push: the keys its sealed values and the sealed files it names are sealed under, and the roots
it carries (Borne). -/
structure Push where
  id : Nat
  keys : List Nat
  carries : List Nat
deriving DecidableEq, Repr

inductive Answer where
  | filed
  | refused
  | undecided
deriving DecidableEq, Repr

inductive Out where
  /-- Sent whole, and applied. -/
  | landed
  /-- Sent whole, and refused by the deployment's own checks or the application. -/
  | denied
  /-- Sent as a stub, for a record the deployment refused. -/
  | stub
deriving DecidableEq, Repr

structure State where
  records : List Rec
  /-- The store's queued pushes, front first. -/
  queue : List Push
  /-- The push of the run sealing now, before its commit: memory alone. -/
  run : Option Push
  sent : List (Push × Out)
  /-- The sender keys the deployment holds a record of. -/
  filed : List Nat
  live : Bool
deriving DecidableEq, Repr

def start : State := ⟨[], [], none, [], [], true⟩

/-- Whether `r` names a key `p` seals under, by the handle a sealed value begins with. -/
def names (h : Nat → Nat) (r : Rec) (p : Push) : Bool := (p.keys.map h).contains (h r.key)

/-- Whether `r` holds `p`. -/
def blocks (h : Nat → Nat) (p : Push) (r : Rec) : Bool :=
  r.status = .unanswered && names h r p && !p.carries.contains r.root

def refuses (h : Nat → Nat) (p : Push) (r : Rec) : Bool := r.status = .refused && names h r p

def held (h : Nat → Nat) (s : State) (p : Push) : Bool := s.records.any (blocks h p)
def stubbed (h : Nat → Nat) (s : State) (p : Push) : Bool := s.records.any (refuses h p)

def refuse (which : Rec → Bool) (rs : List Rec) : List Rec :=
  rs.map fun r => if which r then { r with status := .refused } else r

/-- The unanswered records a push carrying `roots` files. -/
def borne (roots : List Nat) (r : Rec) : Bool := r.status = .unanswered && roots.contains r.root

inductive Event where
  | begin (id : Nat) (carries : List Nat)
  /-- The run seals under `k` of `root`: its record is drawn if the deployment never filed it and
  the store holds none; a key whose record is refused, or whose handle another key has, seals
  nothing. -/
  | seals (k root : Nat)
  | commit
  | crash
  | reopen
  /-- The answer to `k`'s unanswered record. -/
  | answer (k : Nat) (a : Answer)
  /-- The deployment files `k`'s record and its answer is lost. -/
  | unheard (k : Nat)
  /-- The driver sends the front; the deployment applies it where `ok`, if it went whole. -/
  | dispatch (ok : Bool)
  /-- The deployment answers the push `id`, sent whole, `reseal`, naming a generation whose key is
  `k` of `root`: sealed again under it, at the queue's front (`Embedded.Resealed`). -/
  | reseal (id k root : Nat)
deriving DecidableEq, Repr

def known (s : State) (k : Nat) : Bool := s.filed.contains k || s.records.any (·.key = k)
def dead (s : State) (k : Nat) : Bool := s.records.any fun r => r.key = k && r.status = .refused
def waits (s : State) (k : Nat) : Bool :=
  s.records.any fun r => r.key = k && r.status = .unanswered

/-- Whether another key of the device's has `k`'s handle. -/
def clash (h : Nat → Nat) (s : State) (k : Nat) : Bool :=
  (s.filed ++ s.records.map (·.key)).any fun j => j != k && h j == h k

def draw (s : State) (k root : Nat) : List Rec :=
  if known s k then s.records else s.records ++ [⟨k, root, .unanswered⟩]

def step (h : Nat → Nat) (s : State) : Event → State
  | .begin id carries =>
    if s.live && s.run.isNone then { s with run := some ⟨id, [], carries⟩ } else s
  | .seals k root =>
    match s.run with
    | some p =>
      if s.live && !dead s k && !clash h s k then
        { s with run := some { p with keys := p.keys ++ [k] }, records := draw s k root }
      else s
    | none => s
  | .commit =>
    match s.run with
    | some p => if s.live then { s with queue := s.queue ++ [p], run := none } else s
    | none => s
  | .crash => { s with run := none, live := false }
  | .reopen => { s with live := true }
  | .answer k a =>
    if s.live && waits s k then
      match a with
      | .filed =>
        { s with filed := k :: s.filed, records := s.records.filter (·.key != k) }
      | .refused =>
        if s.filed.contains k then { s with records := s.records.filter (·.key != k) }
        else { s with records := refuse (·.key = k) s.records }
      | .undecided => s
    else s
  | .unheard k => if waits s k then { s with filed := k :: s.filed } else s
  | .dispatch ok =>
    match s.queue with
    | [] => s
    | p :: ps =>
      if !s.live then s
      else if stubbed h s p then
        { s with queue := ps, sent := s.sent ++ [(p, .stub)],
                 records := refuse (borne p.carries) s.records }
      else if held h s p then s
      else if ok then
        { s with queue := ps, sent := s.sent ++ [(p, .landed)],
                 filed := (s.records.filter (borne p.carries)).map (·.key) ++ s.filed,
                 records := s.records.filter fun r => !borne p.carries r }
      else
        { s with queue := ps, sent := s.sent ++ [(p, .denied)],
                 records := refuse (borne p.carries) s.records }
  | .reseal id k root =>
    match s.sent.find? (fun e => e.1.id = id && e.2 = .denied) with
    | some (p, _) =>
      if s.live && !s.queue.any (·.id = id) && !dead s k && !clash h s k then
        { s with queue := { p with keys := [k] } :: s.queue, records := draw s k root }
      else s
    | none => s

def run (h : Nat → Nat) (s : State) (es : List Event) : State := es.foldl (step h) s

/-! ## No push lands that opens for no one -/

def Known (s : State) (p : Push) : Prop :=
  ∀ k ∈ p.keys, k ∈ s.filed ∨ ∃ r ∈ s.records, r.key = k

/-- Every push queued or being sealed names keys the deployment filed or the store keeps a record of,
and every push that landed names filed keys alone. -/
structure Inv (s : State) : Prop where
  queued : ∀ p ∈ s.queue, Known s p
  running : ∀ p, s.run = some p → Known s p
  landed : ∀ p, (p, Out.landed) ∈ s.sent → ∀ k ∈ p.keys, k ∈ s.filed

theorem known_mono {s t : State} {p : Push}
    (m : ∀ k, (k ∈ s.filed ∨ ∃ r ∈ s.records, r.key = k) →
      (k ∈ t.filed ∨ ∃ r ∈ t.records, r.key = k))
    (a : Known s p) : Known t p := fun k hk => m k (a k hk)

theorem refuse_keys (w : Rec → Bool) (rs : List Rec) (k : Nat) (a : ∃ r ∈ rs, r.key = k) :
    ∃ r ∈ refuse w rs, r.key = k := by
  obtain ⟨r, m, e⟩ := a
  refine ⟨if w r then { r with status := .refused } else r, List.mem_map.2 ⟨r, m, rfl⟩, ?_⟩
  split <;> exact e

theorem known_iff (s : State) (k : Nat) :
    known s k = true ↔ k ∈ s.filed ∨ ∃ r ∈ s.records, r.key = k := by
  simp [known, List.any_eq_true]

theorem draw_keeps (s : State) (k root j : Nat) (a : ∃ r ∈ s.records, r.key = j) :
    ∃ r ∈ draw s k root, r.key = j := by
  obtain ⟨r, m, e⟩ := a
  refine ⟨r, ?_, e⟩
  unfold draw; split
  · exact m
  · exact List.mem_append_left _ m

theorem draw_has (s : State) (k root : Nat) :
    k ∈ s.filed ∨ ∃ r ∈ draw s k root, r.key = k := by
  unfold draw
  split
  · next e => exact (known_iff s k).1 e
  · exact .inr ⟨⟨k, root, .unanswered⟩, List.mem_append_right _ (by simp), rfl⟩

/-- A push the driver sends whole names keys filed already or filed with it. -/
theorem whole_filed (h : Nat → Nat) (s : State) (p : Push) (a : Known s p)
    (ns : stubbed h s p = false) (nh : held h s p = false) :
    ∀ k ∈ p.keys, k ∈ (s.records.filter (borne p.carries)).map (·.key) ++ s.filed := by
  intro k hk
  rcases a k hk with f | ⟨r, m, e⟩
  · exact List.mem_append_right _ f
  · refine List.mem_append_left _ (List.mem_map.2 ⟨r, List.mem_filter.2 ⟨m, ?_⟩, e⟩)
    have named : names h r p = true := by
      simp only [names, List.contains_iff_mem, List.mem_map]
      exact ⟨k, hk, by rw [e]⟩
    have x := List.any_eq_false.1 ns r m
    have y := List.any_eq_false.1 nh r m
    cases st : r.status <;> simp_all [refuses, blocks, borne]

theorem step_inv (h : Nat → Nat) (s : State) (e : Event) (i : Inv s) : Inv (step h s e) := by
  have ⟨q, r, l⟩ := i
  cases e with
  | begin id carries =>
    simp only [step]; split
    · exact ⟨q, by rintro p ⟨⟩ k hk; simp at hk, l⟩
    · exact i
  | seals k root =>
    simp only [step]; split
    · next p hp =>
      split
      · have m : ∀ j, (j ∈ s.filed ∨ ∃ r ∈ s.records, r.key = j) →
            (j ∈ s.filed ∨ ∃ r ∈ draw s k root, r.key = j) :=
          fun j a => a.imp id (draw_keeps s k root j)
        refine ⟨fun p' hp' => known_mono (t := { s with run := _, records := draw s k root }) m (q p' hp'), ?_, l⟩
        rintro p' ⟨⟩ j hj
        rcases List.mem_append.1 hj with hj | hj
        · exact m j (r p hp j hj)
        · simp at hj; subst hj; exact draw_has s j root
      · exact i
    · exact i
  | commit =>
    simp only [step]; split
    · next p hp =>
      split
      · refine ⟨?_, by simp, l⟩
        intro p' hp'
        rcases List.mem_append.1 hp' with a | a
        · exact q p' a
        · simp at a; subst a; exact r p' hp
      · exact i
    · exact i
  | crash => exact ⟨q, by simp [step], l⟩
  | reopen => exact ⟨q, r, l⟩
  | answer k a =>
    simp only [step]; split
    · cases a with
      | filed =>
        have m : ∀ j, (j ∈ s.filed ∨ ∃ r ∈ s.records, r.key = j) →
            (j ∈ k :: s.filed ∨ ∃ r ∈ s.records.filter (·.key != k), r.key = j) := by
          rintro j (a | ⟨r, a, e⟩)
          · exact .inl (List.mem_cons_of_mem _ a)
          · by_cases c : j = k
            · exact .inl (by simp [c])
            · exact .inr ⟨r, List.mem_filter.2 ⟨a, by simp [e, c]⟩, e⟩
        exact ⟨fun p hp => known_mono (t := { s with filed := _, records := _ }) m (q p hp),
          fun p hp => known_mono (t := { s with filed := _, records := _ }) m (r p hp),
          fun p hp j hj => List.mem_cons_of_mem _ (l p hp j hj)⟩
      | refused =>
        dsimp only; split
        · next f =>
          have m : ∀ j, (j ∈ s.filed ∨ ∃ r ∈ s.records, r.key = j) →
              (j ∈ s.filed ∨ ∃ r ∈ s.records.filter (·.key != k), r.key = j) := by
            rintro j (a | ⟨r, a, e⟩)
            · exact .inl a
            · by_cases c : j = k
              · exact .inl (by simpa [c] using f)
              · exact .inr ⟨r, List.mem_filter.2 ⟨a, by simp [e, c]⟩, e⟩
          exact ⟨fun p hp => known_mono (t := { s with records := _ }) m (q p hp),
            fun p hp => known_mono (t := { s with records := _ }) m (r p hp), l⟩
        · have m : ∀ j, (j ∈ s.filed ∨ ∃ r ∈ s.records, r.key = j) →
              (j ∈ s.filed ∨ ∃ r ∈ refuse (·.key = k) s.records, r.key = j) :=
            fun j a => a.imp id (refuse_keys _ _ j)
          exact ⟨fun p hp => known_mono (t := { s with records := _ }) m (q p hp),
            fun p hp => known_mono (t := { s with records := _ }) m (r p hp), l⟩
      | undecided => exact i
    · exact i
  | unheard k =>
    simp only [step]; split
    · have m : ∀ j, (j ∈ s.filed ∨ ∃ r ∈ s.records, r.key = j) →
          (j ∈ k :: s.filed ∨ ∃ r ∈ s.records, r.key = j) :=
        fun j a => a.imp (List.mem_cons_of_mem _) id
      exact ⟨fun p hp => known_mono (t := { s with filed := _ }) m (q p hp),
        fun p hp => known_mono (t := { s with filed := _ }) m (r p hp),
        fun p hp j hj => List.mem_cons_of_mem _ (l p hp j hj)⟩
    · exact i
  | dispatch ok =>
    simp only [step]; split
    · exact i
    · next p ps hq =>
      have qp : Known s p := q p (by simp [hq])
      have qs : ∀ p' ∈ ps, Known s p' := fun p' a => q p' (by simp [hq, a])
      have m : ∀ j, (j ∈ s.filed ∨ ∃ r ∈ s.records, r.key = j) →
          (j ∈ s.filed ∨ ∃ r ∈ refuse (borne p.carries) s.records, r.key = j) :=
        fun j a => a.imp id (refuse_keys _ _ j)
      split
      · exact i
      · split
        · refine ⟨fun p' a => known_mono (t := { s with records := _ }) m (qs p' a),
            fun p' a => known_mono (t := { s with records := _ }) m (r p' a), ?_⟩
          intro p' a
          exact l p' (by simpa using a)
        · next ns =>
          split
          · exact i
          · next nh =>
            split
            · have m' : ∀ j, (j ∈ s.filed ∨ ∃ r ∈ s.records, r.key = j) →
                  (j ∈ (s.records.filter (borne p.carries)).map (·.key) ++ s.filed ∨
                    ∃ r ∈ s.records.filter (fun r => !borne p.carries r), r.key = j) := by
                rintro j (a | ⟨r, a, e⟩)
                · exact .inl (List.mem_append_right _ a)
                · cases c : borne p.carries r
                  · exact .inr ⟨r, List.mem_filter.2 ⟨a, by simp [c]⟩, e⟩
                  · exact .inl (List.mem_append_left _
                      (List.mem_map.2 ⟨r, List.mem_filter.2 ⟨a, c⟩, e⟩))
              refine ⟨fun p' a => known_mono (t := { s with filed := _, records := _ }) m' (qs p' a),
                fun p' a => known_mono (t := { s with filed := _, records := _ }) m' (r p' a), ?_⟩
              intro p' a j hj
              rcases List.mem_append.1 a with a | a
              · exact List.mem_append_right _ (l p' a j hj)
              · simp at a; subst a
                exact whole_filed h s p' qp (by simpa using ns) (by simpa using nh) j hj
            · refine ⟨fun p' a => known_mono (t := { s with records := _ }) m (qs p' a),
                fun p' a => known_mono (t := { s with records := _ }) m (r p' a), ?_⟩
              intro p' a
              exact l p' (by simpa using a)
  | reseal id k root =>
    simp only [step]; split
    · next p _ _ =>
      split
      · have m : ∀ j, (j ∈ s.filed ∨ ∃ r ∈ s.records, r.key = j) →
            (j ∈ s.filed ∨ ∃ r ∈ draw s k root, r.key = j) :=
          fun j a => a.imp (fun x => x) (draw_keeps s k root j)
        refine ⟨?_, fun p' a => known_mono (t := { s with records := draw s k root }) m (r p' a), l⟩
        intro p' hp'
        rcases List.mem_cons.1 hp' with a | a
        · subst a; intro j hj; simp at hj; subst hj; exact draw_has s j root
        · exact known_mono (t := { s with records := draw s k root }) m (q p' a)
      · exact i
    · exact i

theorem start_inv : Inv start := ⟨by simp [start], by simp [start], by simp [start]⟩

theorem run_inv (h : Nat → Nat) (es : List Event) (s : State) (i : Inv s) : Inv (run h s es) := by
  induction es generalizing s with
  | nil => exact i
  | cons e es ih => exact ih _ (step_inv h s e i)

/-- Whatever is answered, lost, refused or crashed, a push that landed seals under filed keys alone. -/
theorem landed_filed (h : Nat → Nat) (es : List Event) (p : Push)
    (a : (p, Out.landed) ∈ (run h start es).sent) : ∀ k ∈ p.keys, k ∈ (run h start es).filed :=
  (run_inv h es start start_inv).landed p a

/-! ## No write is lost, and every hold ends -/

def placed (s : State) (id : Nat) : Prop :=
  (∃ p ∈ s.queue, p.id = id) ∨ ∃ e ∈ s.sent, e.1.id = id

theorem step_kept (h : Nat → Nat) (s : State) (e : Event) (id : Nat) (a : placed s id) :
    placed (step h s e) id := by
  cases e with
  | dispatch ok =>
    simp only [step]; split
    · exact a
    · next p ps hq =>
      have key : ∀ o : Out, (∃ p' ∈ ps, p'.id = id) ∨ ∃ e ∈ s.sent ++ [(p, o)], e.1.id = id := by
        intro o
        rcases a with ⟨p', m, e⟩ | ⟨x, m, e⟩
        · rw [hq] at m
          rcases List.mem_cons.1 m with m | m
          · subst m; exact .inr ⟨(p', o), by simp, e⟩
          · exact .inl ⟨p', m, e⟩
        · exact .inr ⟨x, List.mem_append_left _ m, e⟩
      split
      · exact a
      · split
        · exact key _
        · split
          · exact a
          · split <;> exact key _
  | commit =>
    simp only [step]; split
    · split
      · exact a.imp (fun ⟨p, m, e⟩ => ⟨p, List.mem_append_left _ m, e⟩) (fun x => x)
      · exact a
    · exact a
  | reseal i k root =>
    simp only [step]; split
    · split
      · exact a.imp (fun ⟨p, m, e⟩ => ⟨p, List.mem_cons_of_mem _ m, e⟩) (fun x => x)
      · exact a
    · exact a
  | answer k x =>
    simp only [step]; split
    · cases x with
      | refused => dsimp only; split <;> exact a
      | filed => exact a
      | undecided => exact a
    · exact a
  | begin _ _ => simp only [step]; split <;> exact a
  | seals _ _ =>
    simp only [step]; split
    · split <;> exact a
    · exact a
  | crash => exact a
  | reopen => exact a
  | unheard _ => simp only [step]; split <;> exact a

/-- A queued push stays queued or is sent. -/
theorem kept (h : Nat → Nat) (es : List Event) (s : State) (id : Nat) (a : placed s id) :
    placed (run h s es) id := by
  induction es generalizing s with
  | nil => exact a
  | cons e es ih => exact ih _ (step_kept h s e id a)

theorem undecided_idle (h : Nat → Nat) (s : State) (k : Nat) :
    step h s (.answer k .undecided) = s := by
  simp only [step]; split <;> rfl

/-- A record the deployment holds is answered filed though its author lost his seat since: the write
behind it ends as one whose device heard the first answer. -/
theorem filed_stands (h : Nat → Nat) (s : State) (k : Nat) (f : k ∈ s.filed) :
    (step h s (.answer k .refused)).records = (step h s (.answer k .filed)).records ∧
      (step h s (.answer k .refused)).queue = (step h s (.answer k .filed)).queue := by
  simp only [step]; split <;> simp [f]

def Decided (a : Answer) : Prop := a = .filed ∨ a = .refused

theorem answered_ends (h : Nat → Nat) (s : State) (k : Nat) (a : Answer) (l : s.live = true)
    (d : Decided a) : (step h s (.answer k a)).live = true ∧
      ∀ r ∈ (step h s (.answer k a)).records, r.status = .unanswered →
        r.key ≠ k ∧ r ∈ s.records := by
  simp only [step, l, Bool.true_and]
  split
  · rcases d with d | d <;> subst d
    · refine ⟨rfl, fun r m _ => ?_⟩
      have := List.mem_filter.1 m
      exact ⟨by simpa using this.2, this.1⟩
    · dsimp only; split
      · refine ⟨rfl, fun r m _ => ?_⟩
        have := List.mem_filter.1 m
        exact ⟨by simpa using this.2, this.1⟩
      · refine ⟨rfl, fun r m u => ?_⟩
        obtain ⟨r', m', e⟩ := List.mem_map.1 m
        split at e
        · subst e; simp at u
        · next ne => subst e; exact ⟨by simpa using ne, m'⟩
  · next no =>
    refine ⟨l, fun r m u => ⟨?_, m⟩⟩
    rintro e
    exact no (List.any_eq_true.2 ⟨r, m, by simp [e, u]⟩)

/-- A decided answer to each unanswered record leaves none. -/
theorem decided_ends (h : Nat → Nat) (as : List (Nat × Answer)) (s : State) (l : s.live = true)
    (d : ∀ x ∈ as, Decided x.2) :
    (run h s (as.map fun x => .answer x.1 x.2)).live = true ∧
      ∀ r ∈ (run h s (as.map fun x => .answer x.1 x.2)).records, r.status = .unanswered →
        r ∈ s.records ∧ ∀ x ∈ as, x.1 ≠ r.key := by
  induction as generalizing s with
  | nil => exact ⟨l, fun r m _ => ⟨m, by simp⟩⟩
  | cons x xs ih =>
    have ⟨l', one⟩ := answered_ends h s x.1 x.2 l (d x (by simp))
    have ⟨l'', rest⟩ := ih (step h s (.answer x.1 x.2)) l' (fun y m => d y (by simp [m]))
    refine ⟨l'', fun r m u => ?_⟩
    have ⟨m', ne⟩ := rest r m u
    have ⟨nk, m''⟩ := one r m' u
    refine ⟨m'', fun y my => ?_⟩
    rcases List.mem_cons.1 my with e | my
    · subst e; exact fun e => nk e.symm
    · exact ne y my

def Clear (s : State) : Prop := ∀ r ∈ s.records, r.status = .refused

theorem clear_unheld (h : Nat → Nat) (s : State) (p : Push) (c : Clear s) : held h s p = false := by
  refine List.any_eq_false.2 fun r m => ?_
  simp [blocks, c r m]

theorem refuse_clear (w : Rec → Bool) (rs : List Rec) (c : ∀ r ∈ rs, r.status = .refused) :
    ∀ r ∈ refuse w rs, r.status = .refused := by
  intro r m
  obtain ⟨r', m', e⟩ := List.mem_map.1 m
  split at e
  · subst e; rfl
  · subst e; exact c _ m'

theorem dispatch_goes (h : Nat → Nat) (s : State) (ok : Bool) (p : Push) (ps : List Push)
    (l : s.live = true) (c : Clear s) (q : s.queue = p :: ps) :
    (step h s (.dispatch ok)).queue = ps ∧ (step h s (.dispatch ok)).live = true ∧
      Clear (step h s (.dispatch ok)) := by
  simp only [step, q, l, Bool.not_true, Bool.false_eq_true, ite_false, clear_unheld h s p c]
  split
  · exact ⟨rfl, rfl, refuse_clear _ _ c⟩
  · split
    · exact ⟨rfl, rfl, fun r m => c r (List.mem_filter.1 m).1⟩
    · exact ⟨rfl, rfl, refuse_clear _ _ c⟩

/-- With no record unanswered, the driver sends every queued push, whatever is answered to each. -/
theorem drains (h : Nat → Nat) (oks : List Bool) (s : State) (l : s.live = true) (c : Clear s)
    (n : oks.length = s.queue.length) : (run h s (oks.map .dispatch)).queue = [] := by
  induction oks generalizing s with
  | nil => simpa [run] using (List.length_eq_zero_iff.1 n.symm)
  | cons ok oks ih =>
    match q : s.queue with
    | [] => simp [q] at n
    | p :: ps =>
      have ⟨q', l', c'⟩ := dispatch_goes h s ok p ps l c q
      exact ih _ l' c' (by rw [q']; simp [q] at n; exact n)

/-! ## What a refusal takes, and what it does not -/

theorem refusal_stands (h : Nat → Nat) (s : State) (p : Push) (a : stubbed h s p = true) :
    stubbed h (run h s [.crash, .reopen]) p = true := a

/-- The keys the device keeps a record of or had filed. -/
def Holds (s : State) (k : Nat) : Prop := k ∈ s.filed ∨ ∃ r ∈ s.records, r.key = k

def Distinct (h : Nat → Nat) (s : State) : Prop :=
  ∀ a b, Holds s a → Holds s b → h a = h b → a = b

theorem distinct_shrinks {h : Nat → Nat} {s t : State} (m : ∀ k, Holds t k → Holds s k)
    (d : Distinct h s) : Distinct h t := fun a b x y => d a b (m a x) (m b y)

theorem draw_holds (s : State) (k root j : Nat) (a : ∃ r ∈ draw s k root, r.key = j) :
    j = k ∨ Holds s j := by
  obtain ⟨r, m, e⟩ := a
  unfold draw at m
  split at m
  · exact .inr (.inr ⟨r, m, e⟩)
  · rcases List.mem_append.1 m with m | m
    · exact .inr (.inr ⟨r, m, e⟩)
    · simp at m; subst m; exact .inl e.symm

theorem draw_distinct (h : Nat → Nat) (s t : State) (k root : Nat) (d : Distinct h s)
    (c : clash h s k = false) (f : t.filed = s.filed) (r : t.records = draw s k root) :
    Distinct h t := by
  have m : ∀ j, Holds t j → j = k ∨ Holds s j := by
    rintro j (a | a)
    · exact .inr (.inl (f ▸ a))
    · exact draw_holds s k root j (r ▸ a)
  have apart : ∀ j, Holds s j → h j = h k → j = k := by
    intro j a e
    by_cases ne : j = k
    · exact ne
    · have mem : j ∈ s.filed ++ s.records.map (·.key) := by
        rcases a with a | ⟨r, a, e⟩
        · exact List.mem_append_left _ a
        · exact List.mem_append_right _ (List.mem_map.2 ⟨r, a, e⟩)
      have := List.any_eq_false.1 c j mem
      simp [ne, e] at this
  intro a b x y e
  rcases m a x with x | x <;> rcases m b y with y | y
  · rw [x, y]
  · subst x; exact (apart b y e.symm).symm
  · subst y; exact apart a x e
  · exact d a b x y e

theorem refuse_holds (w : Rec → Bool) (rs : List Rec) (k : Nat)
    (a : ∃ r ∈ refuse w rs, r.key = k) : ∃ r ∈ rs, r.key = k := by
  obtain ⟨r, m, e⟩ := a
  obtain ⟨r', m', x⟩ := List.mem_map.1 m
  refine ⟨r', m', ?_⟩
  split at x <;> subst x <;> exact e

theorem refuse_distinct (h : Nat → Nat) (s t : State) (w : Rec → Bool) (d : Distinct h s)
    (f : t.filed = s.filed) (r : t.records = refuse w s.records) : Distinct h t := by
  refine distinct_shrinks ?_ d
  rintro j (x | x)
  · exact .inl (f ▸ x)
  · exact .inr (refuse_holds w _ j (r ▸ x))

theorem waits_holds (s : State) (k : Nat) (a : waits s k = true) : ∃ r ∈ s.records, r.key = k := by
  obtain ⟨r, m, e⟩ := List.any_eq_true.1 a
  exact ⟨r, m, by simp at e; exact e.1⟩

theorem step_distinct (h : Nat → Nat) (s : State) (e : Event) (d : Distinct h s) :
    Distinct h (step h s e) := by
  cases e with
  | begin _ _ => simp only [step]; split <;> exact d
  | seals k root =>
    simp only [step]; split
    · split
      · next c =>
        simp only [Bool.and_eq_true, Bool.not_eq_true'] at c
        exact draw_distinct h s _ k root d c.2 rfl rfl
      · exact d
    · exact d
  | commit =>
    simp only [step]; split
    · split <;> exact d
    · exact d
  | crash => exact d
  | reopen => exact d
  | answer k a =>
    simp only [step]; split
    · next c =>
      have w := waits_holds s k (by simp only [Bool.and_eq_true] at c; exact c.2)
      cases a with
      | filed =>
        refine distinct_shrinks ?_ d
        rintro j (x | ⟨r, x, e⟩)
        · rcases List.mem_cons.1 x with x | x
          · subst x; exact .inr w
          · exact .inl x
        · exact .inr ⟨r, (List.mem_filter.1 x).1, e⟩
      | refused =>
        dsimp only; split
        · refine distinct_shrinks ?_ d
          rintro j (x | ⟨r, x, e⟩)
          · exact .inl x
          · exact .inr ⟨r, (List.mem_filter.1 x).1, e⟩
        · exact refuse_distinct h s _ _ d rfl rfl
      | undecided => exact d
    · exact d
  | unheard k =>
    simp only [step]; split
    · next c =>
      refine distinct_shrinks ?_ d
      rintro j (x | x)
      · rcases List.mem_cons.1 x with x | x
        · subst x; exact .inr (waits_holds s j c)
        · exact .inl x
      · exact .inr x
    · exact d
  | dispatch ok =>
    simp only [step]; split
    · exact d
    · next p ps _ =>
      split
      · exact d
      · split
        · exact refuse_distinct h s _ _ d rfl rfl
        · split
          · exact d
          · split
            · refine distinct_shrinks ?_ d
              rintro j (x | ⟨r, x, e⟩)
              · rcases List.mem_append.1 x with x | x
                · obtain ⟨r, x, e⟩ := List.mem_map.1 x
                  exact .inr ⟨r, (List.mem_filter.1 x).1, e⟩
                · exact .inl x
              · exact .inr ⟨r, (List.mem_filter.1 x).1, e⟩
            · exact refuse_distinct h s _ _ d rfl rfl
  | reseal id k root =>
    simp only [step]; split
    · split
      · next c =>
        simp only [Bool.and_eq_true, Bool.not_eq_true'] at c
        exact draw_distinct h s _ k root d c.2 rfl rfl
      · exact d
    · exact d

theorem run_distinct (h : Nat → Nat) (es : List Event) (s : State) (d : Distinct h s) :
    Distinct h (run h s es) := by
  induction es generalizing s with
  | nil => exact d
  | cons e es ih => exact ih _ (step_distinct h s e d)

/-- In any state a device reaches, a push at the queue's front sealing under no kept record goes
whole. -/
theorem other_goes (h : Nat → Nat) (es : List Event) (ok : Bool) (p : Push) (ps : List Push)
    (l : (run h start es).live = true) (q : (run h start es).queue = p :: ps)
    (free : ∀ r ∈ (run h start es).records, r.key ∉ p.keys) :
    (step h (run h start es) (.dispatch ok)).sent =
      (run h start es).sent ++ [(p, if ok then .landed else .denied)] := by
  have d : Distinct h (run h start es) :=
    run_distinct h es start (by rintro a b (x | ⟨r, x, _⟩) <;> simp [start] at x)
  have i := (run_inv h es start start_inv).queued p (by simp [q])
  generalize run h start es = s at *
  have no : ∀ r ∈ s.records, names h r p = false := by
    intro r m
    cases c : names h r p
    · rfl
    · simp only [names, List.contains_iff_mem, List.mem_map] at c
      obtain ⟨k, hk, e⟩ := c
      exact absurd (d k r.key (i k hk) (.inr ⟨r, m, rfl⟩) e ▸ hk) (free r m)
  have ns : stubbed h s p = false :=
    List.any_eq_false.2 fun r m => by simp [refuses, no r m]
  have nh : held h s p = false := List.any_eq_false.2 fun r m => by simp [blocks, no r m]
  cases ok <;> simp [step, q, l, ns, nh]

/-! ## Witnesses -/

/-- A member removed while his first sealed write waited: the write goes as a stub. The same with a
reopen between the refusal and the send, and with the refusal before the run's own commit. -/
theorem removed_told :
    let p : Push := ⟨0, [0], []⟩
    let wrote : List Event := [.begin 0 [], .seals 0 0, .commit]
    (run id start (wrote ++ [.dispatch true, .answer 0 .refused, .dispatch true])).sent =
        [(p, .stub)] ∧
      (run id start (wrote ++ [.answer 0 .refused, .crash, .reopen, .dispatch true])).sent =
        [(p, .stub)] ∧
      (run id start [.begin 0 [], .seals 0 0, .answer 0 .refused, .commit, .dispatch true]).sent =
        [(p, .stub)] := by
  decide

/-- Two spaces, one refused: the refused space's write goes as a stub, the other's lands behind it. -/
theorem two_spaces :
    (run id start
      [.begin 0 [], .seals 0 0, .commit, .begin 1 [], .seals 1 1, .commit, .answer 1 .filed,
        .dispatch true, .answer 0 .refused, .dispatch true, .dispatch true]).sent =
      [(⟨0, [0], []⟩, .stub), (⟨1, [1], []⟩, .landed)] := by
  decide

/-- Seated again before the record is answered, his write lands. Seated again after it was refused,
that write is refused and his next, under a key of its own, lands. -/
theorem seated_again :
    (run id start
      [.begin 0 [], .seals 0 0, .commit, .answer 0 .undecided, .dispatch true, .answer 0 .filed,
        .dispatch true]).sent = [(⟨0, [0], []⟩, .landed)] ∧
      (run id start
        [.begin 0 [], .seals 0 0, .commit, .answer 0 .refused, .begin 1 [], .seals 0 0, .seals 1 0,
          .commit, .answer 1 .filed, .dispatch true, .dispatch true]).sent =
        [(⟨0, [0], []⟩, .stub), (⟨1, [1], []⟩, .landed)] := by
  decide

/-- A record filed, its answer lost, and its author removed before it is sent again: his write lands. -/
theorem unheard_lands :
    (run id start [.begin 0 [], .seals 0 0, .commit, .unheard 0, .crash, .reopen, .answer 0 .refused,
      .dispatch true]).sent = [(⟨0, [0], []⟩, .landed)] := by
  decide

/-- A reset stands while the record is sent: its write waits, and lands once the reset ends. -/
theorem reset_waits :
    let s := run id start
      [.begin 0 [], .seals 0 0, .commit, .answer 0 .undecided, .dispatch true]
    s.sent = [] ∧ s.queue = [⟨0, [0], []⟩] ∧
      (run id s [.answer 0 .filed, .dispatch true]).sent = [(⟨0, [0], []⟩, .landed)] := by
  decide

/-- A creation the application refuses, and a later write to the space it would have made: the later
write goes as a stub, its record's root never filed. -/
theorem founder_refused :
    (run id start
      [.begin 0 [7], .seals 0 7, .commit, .begin 1 [], .seals 0 7, .commit, .dispatch false,
        .dispatch true]).sent = [(⟨0, [0], [7]⟩, .denied), (⟨1, [0], []⟩, .stub)] := by
  decide

/-- A run that crashed after its record's commit leaves the record alone, which holds no other
push. -/
theorem crashed :
    let s := run id start [.begin 0 [], .seals 0 0, .crash, .reopen]
    s.records = [⟨0, 0, .unanswered⟩] ∧ s.queue = [] ∧
      (run id s [.begin 1 [], .seals 1 0, .commit, .answer 1 .filed, .dispatch true]).sent =
        [(⟨1, [1], []⟩, .landed)] := by
  decide

/-- Were a draw to take a key whose handle a filed key has, its refusal would take the filed key's
write: the draw takes none. -/
theorem shared_drawn_again :
    let h : Nat → Nat := fun _ => 0
    let s := run h start [.begin 0 [], .seals 0 0, .commit, .answer 0 .filed]
    run h s [.begin 1 [], .seals 1 1] = run h s [.begin 1 []] := by
  decide

/-- Dropping an unfiled record instead, as an answer that ends the wait whatever it says would, lands
a push whose key no record names. -/
theorem dropped_lands :
    let s := run id start [.begin 0 [], .seals 0 0, .commit]
    let t := run id { s with records := [] } [.dispatch true]
    t.sent = [(⟨0, [0], []⟩, .landed)] ∧ t.filed = [] := by
  decide

end Embedded.Ordered
