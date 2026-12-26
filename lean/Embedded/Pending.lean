/-!
# One record a pending write, one push lane

The model of the device's write path as cut W1 replaces it: a local run is one commit of its rows,
its outbox frame and one `Pending` record (`docs/spec/storage/outbox.md, Order`); calls go one at a
time in commit order (`docs/spec/sync/push.yaml, Serial`) from a lane that is `idle` or `sent`; an
outcome settles the oldest write in one commit (`docs/spec/mutations/settlement.yaml, Atomic`), a
refused one filed as a revision (`docs/spec/mutations/revisions.yaml, Archive`).

A push whose handler throws commits nothing on the deployment. The device stores the refusal in the
write's record (`Entry.refused`) and, in place of the next push, sends it to be filed, until
answered, across restarts. The filing call spends the counter and records it refused, or, where the
counter is spent, answers its receipt (`Unrecorded.lean` is the deployment's half). The device
takes the outcome from that receipt alone: with an error the revision is written and the call
answers refused; without one a carried copy applied first, the call answers applied and nothing of
the refusal is kept.

One writer is modelled. A crash may fall between any two events, and loses the lane, the answers on
their way and everything not in `Store`. What was sent reaches the deployment in any order or not
at all, and a carrier may run a copy of any committed write at any time
(`docs/spec/mutations/admission.yaml, Carried`). Not modelled: the seat and the wire's bytes, the
receipt's ids and reminted rows, claims, a writer's rotation, an emptied store, and an untyped
failure.

`invariant` proves of `design` and of `forgetful`, after any events:

- every committed write is queued or answered, once, with the outcome the deployment keeps, and a
  revision is kept exactly for the refused (`once`);
- no call is answered `behind`, so the lane is never stuck (`no_behind`).

The counterexamples:

- `early`: the refusal told before its receipt. A carried copy commits and the caller was told
  both (`early_tells_both`).
- `torn`: the record written in a second commit. A crash between leaves a frame that pushes without
  what its writer read (`torn_pushes_bare`).
- `split`: a refused write dropped, then its revision written. A crash between loses the write
  (`split_loses`).

`forgetful`, the refusal held in no record, is as safe, for the receipt alone decides; what the
stored refusal gives is that the refused handler is not run again (`forgetful_runs_again`).
-/

namespace Embedded.Pending

/-- What a record holds beside its frame: reads, shown rows and room frames, opaque here. -/
abbrev Facts := Nat

inductive Entry where
  | queued (facts : Facts)
  /-- Answered a refusal that no receipt holds yet. -/
  | refused (facts : Facts)
  deriving DecidableEq, Repr

structure Store where
  next : Nat := 0
  /-- The outbox's frames of the writes with no outcome, in commit order. -/
  frames : List Nat := []
  records : List (Nat × Entry) := []
  /-- The writes whose rows the device shows. -/
  rows : List Nat := []
  /-- What each settled write's call was answered, by counter: whether it applied. -/
  told : List Bool := []
  /-- The `rejected` revisions. -/
  kept : List Nat := []
  deriving DecidableEq, Repr

inductive Call where
  | push (facts : Option Facts)
  | file
  deriving DecidableEq, Repr

structure Message where
  counter : Nat
  call : Call
  request : Nat
  deriving DecidableEq, Repr

inductive Reply where
  /-- The push applied, or a receipt with no error. -/
  | applied
  /-- A receipt with an error. -/
  | filed
  /-- The handler threw: nothing is recorded. -/
  | thrown
  | behind
  deriving DecidableEq, Repr

inductive Lane where
  | idle
  | sent (counter : Nat) (request : Nat)
  deriving DecidableEq, Repr

/-- The second of two commits, in the rules that split one. -/
inductive Owed where
  | record (c : Nat) (f : Facts)
  | outcome (c : Nat)
  deriving DecidableEq, Repr

inductive Rule where
  | design
  | forgetful
  | early
  | torn
  | split
  deriving DecidableEq, Repr

structure World where
  store : Store := {}
  lane : Lane := .idle
  /-- Never repeats, so an answer to an earlier socket's call matches no wait. -/
  requests : Nat := 0
  owed : Option Owed := none
  wire : List Message := []
  replies : List (Nat × Reply) := []
  /-- The deployment's receipts by counter: whether each spent counter applied. -/
  receipts : List Bool := []
  deriving DecidableEq, Repr

inductive Event where
  | commit (f : Facts)
  /-- The second commit of a split rule. -/
  | finish
  | send
  /-- The deployment takes the message at `i`; `commits` is what a push's handler does. -/
  | run (i : Nat) (commits : Bool)
  /-- A carrier's copy of the write at counter `c`. -/
  | carry (c : Nat) (commits : Bool)
  | hear (i : Nat)
  | lose (i : Nat)
  /-- A crash and the reopen after it, or a socket replaced. -/
  | crash
  deriving DecidableEq, Repr

def commit (r : Rule) (w : World) (f : Facts) : World :=
  let c := w.store.next
  let s := { w.store with
    next := c + 1, frames := w.store.frames ++ [c], rows := w.store.rows ++ [c] }
  if r = .torn then { w with store := s, owed := some (.record c f) }
  else { w with store := { s with records := s.records ++ [(c, .queued f)] } }

def finish (w : World) : World :=
  match w.owed with
  | none => w
  | some (.record c f) =>
    { w with owed := none,
             store := { w.store with records := w.store.records ++ [(c, .queued f)] } }
  | some (.outcome c) =>
    { w with owed := none,
             store := { w.store with told := w.store.told ++ [false],
                                     kept := w.store.kept ++ [c] } }

def Store.call (s : Store) (c : Nat) : Call :=
  match s.records.lookup c with
  | some (.queued f) => .push (some f)
  | some (.refused _) => .file
  | none => .push none

def send (w : World) : World :=
  match w.lane, w.store.frames.head? with
  | .idle, some c =>
    { w with lane := .sent c w.requests, requests := w.requests + 1,
             wire := w.wire ++ [⟨c, w.store.call c, w.requests⟩] }
  | _, _ => w

/-- What the deployment answers a call of counter `c`, and the receipts after it. -/
def admit (receipts : List Bool) (c : Nat) (call : Call) (commits : Bool) : Reply × List Bool :=
  match receipts[c]? with
  | some true => (.applied, receipts)
  | some false => (.filed, receipts)
  | none =>
    if c ≠ receipts.length then (.behind, receipts)
    else match call with
      | .file => (.filed, receipts ++ [false])
      | .push _ => if commits then (.applied, receipts ++ [true]) else (.thrown, receipts)

def run (w : World) (i : Nat) (commits : Bool) : World :=
  match w.wire[i]? with
  | none => w
  | some m =>
    let a := admit w.receipts m.counter m.call commits
    { w with wire := w.wire.eraseIdx i, replies := w.replies ++ [(m.request, a.1)],
             receipts := a.2 }

def carry (w : World) (c : Nat) (commits : Bool) : World :=
  if c < w.store.next then { w with receipts := (admit w.receipts c (.push none) commits).2 } else w

def Store.drop (s : Store) (c : Nat) : Store :=
  { s with frames := s.frames.filter (· != c), records := s.records.filter (·.1 != c) }

def Store.refuse (s : Store) (c : Nat) : Store :=
  { s with records := s.records.map fun e =>
      match e.2 with
      | .queued f => if e.1 = c then (e.1, .refused f) else e
      | .refused _ => e }

/-- The one commit an answer makes. -/
def settle (r : Rule) (w : World) (c : Nat) : Reply → World
  | .applied =>
    { w with lane := .idle,
             store := { w.store.drop c with told := w.store.told ++ [true] } }
  | .filed =>
    let s := { w.store.drop c with rows := w.store.rows.filter (· != c) }
    if r = .split then { w with lane := .idle, store := s, owed := some (.outcome c) }
    else { w with lane := .idle,
                  store := { s with told := s.told ++ [false], kept := s.kept ++ [c] } }
  | .thrown =>
    match r with
    | .forgetful => { w with lane := .idle }
    | .early =>
      { w with lane := .idle,
               store := { w.store.refuse c with told := w.store.told ++ [false] } }
    | _ => { w with lane := .idle, store := w.store.refuse c }
  | .behind => { w with lane := .idle }

def hear (r : Rule) (w : World) (i : Nat) : World :=
  match w.replies[i]? with
  | none => w
  | some (q, reply) =>
    let w := { w with replies := w.replies.eraseIdx i }
    match w.lane with
    | .sent c q' => if q = q' then settle r w c reply else w
    | .idle => w

def step (r : Rule) (w : World) : Event → World
  | .commit f => commit r w f
  | .finish => finish w
  | .send => send w
  | .run i commits => run w i commits
  | .carry c commits => carry w c commits
  | .hear i => hear r w i
  | .lose i => { w with wire := w.wire.eraseIdx i }
  | .crash => { w with lane := .idle, replies := [], owed := none }

def after (r : Rule) (es : List Event) : World :=
  es.foldl (step r) {}

/-! ## The invariant -/

/-- `h` is the oldest counter with no outcome, `next` where there is none. -/
structure Inv (w : World) (h : Nat) : Prop where
  owed : w.owed = none
  le_next : h ≤ w.store.next
  frames : w.store.frames = List.range' h (w.store.next - h)
  records : w.store.records.map Prod.fst = w.store.frames
  told : w.store.told = w.receipts.take h
  spent : h ≤ w.receipts.length
  committed : w.receipts.length ≤ w.store.next
  kept : ∀ c, c ∈ w.store.kept ↔ c < h ∧ w.receipts[c]? = some false
  wire : ∀ m ∈ w.wire, m.counter ≤ h ∧ m.counter < w.store.next ∧ m.request < w.requests ∧
    ∀ c q, w.lane = .sent c q → m.request = q → m.counter = c
  replies : ∀ q reply, (q, reply) ∈ w.replies → q < w.requests ∧ reply ≠ .behind ∧
    ∀ c, w.lane = .sent c q →
      (reply = .applied → w.receipts[h]? = some true) ∧
      (reply = .filed → w.receipts[h]? = some false)
  lane : ∀ c q, w.lane = .sent c q → c = h ∧ h < w.store.next ∧ q + 1 = w.requests

theorem inv_start : Inv {} 0 := by
  constructor <;> simp

/-- The deployment only appends a receipt, at the counter the call names. -/
theorem admit_appends (receipts : List Bool) (c : Nat) (call : Call) (commits : Bool) :
    (admit receipts c call commits).2 = receipts ∨
      ∃ o, (admit receipts c call commits).2 = receipts ++ [o] ∧ c = receipts.length := by
  unfold admit
  split
  · exact .inl rfl
  · exact .inl rfl
  · split
    · exact .inl rfl
    · rename_i e
      have e : c = receipts.length := by simpa using e
      split
      · exact .inr ⟨_, rfl, e⟩
      · split
        · exact .inr ⟨_, rfl, e⟩
        · exact .inl rfl

/-- What it answers is what it keeps, and no call at or below the next counter is behind. -/
theorem admit_answers (receipts : List Bool) (c : Nat) (call : Call) (commits : Bool)
    (le : c ≤ receipts.length) :
    (admit receipts c call commits).1 ≠ .behind ∧
    ((admit receipts c call commits).1 = .applied →
      (admit receipts c call commits).2[c]? = some true) ∧
    ((admit receipts c call commits).1 = .filed →
      (admit receipts c call commits).2[c]? = some false) := by
  unfold admit
  split
  · rename_i e; simp [e]
  · rename_i e; simp [e]
  · rename_i e
    have : c = receipts.length := by
      have := List.getElem?_eq_none_iff.1 e; omega
    subst this
    cases call <;> cases commits <;> simp

theorem inv_receipts {w h} (I : Inv w h) (c : Nat) (call : Call) (commits : Bool)
    (lt : c < w.store.next) : Inv { w with receipts := (admit w.receipts c call commits).2 } h := by
  rcases admit_appends w.receipts c call commits with e | ⟨o, e, at'⟩
  · rw [e]; exact I
  · rw [e]
    have s := I.spent
    refine { I with told := ?_, spent := ?_, committed := ?_, kept := ?_, replies := ?_ }
    · rw [List.take_append_of_le_length s]; exact I.told
    · simp; omega
    · simp; omega
    · intro x
      rw [I.kept x]
      constructor <;> intro ⟨a, b⟩ <;> refine ⟨a, ?_⟩ <;>
        rw [List.getElem?_append_left (by omega)] at * <;> exact b
    · intro q reply m
      obtain ⟨a, b, f⟩ := I.replies q reply m
      refine ⟨a, b, fun c' l => ?_⟩
      have stays : ∀ o', w.receipts[h]? = some o' → (w.receipts ++ [o])[h]? = some o' := by
        intro o' x
        rw [List.getElem?_append_left (List.getElem?_eq_some_iff.1 x).1, x]
      exact ⟨fun r => stays _ ((f c' l).1 r), fun r => stays _ ((f c' l).2 r)⟩

theorem filter_head (h n : Nat) (lt : h < n) :
    (List.range' h (n - h)).filter (· != h) = List.range' (h + 1) (n - (h + 1)) := by
  have e : n - h = (n - (h + 1)) + 1 := by omega
  rw [e, List.range'_succ, List.filter_cons_of_neg (by simp)]
  apply List.filter_eq_self.2
  intro a ha
  have := (List.mem_range'_1.1 ha).1
  simp only [bne_iff_ne, ne_eq]; omega

theorem map_filter_fst (l : List (Nat × Entry)) (c : Nat) :
    (l.filter (·.1 != c)).map Prod.fst = (l.map Prod.fst).filter (· != c) := by
  rw [List.filter_map]; rfl

theorem refuse_fst (s : Store) (c : Nat) :
    (s.refuse c).records.map Prod.fst = s.records.map Prod.fst := by
  unfold Store.refuse
  rw [List.map_map]
  apply List.map_congr_left
  intro e _
  simp only [Function.comp]
  split
  · split <;> rfl
  · rfl

/-- The oldest write settles with the receipt `o`. -/
theorem inv_settled {w h} (I : Inv w h) (o : Bool) (rows : List Nat)
    (lt : h < w.store.next) (at' : w.receipts[h]? = some o) :
    Inv { w with lane := .idle,
                 store := { w.store.drop h with
                   rows := rows, told := w.store.told ++ [o],
                   kept := if o then w.store.kept else w.store.kept ++ [h] } } (h + 1) := by
  have len := (List.getElem?_eq_some_iff.1 at').1
  refine
    { owed := I.owed, le_next := lt, frames := ?_, records := ?_, told := ?_, spent := len,
      committed := I.committed, kept := ?_,
      wire := fun m x =>
        ⟨Nat.le_succ_of_le (I.wire m x).1, (I.wire m x).2.1, (I.wire m x).2.2.1, by simp⟩,
      replies := fun q r x => ⟨(I.replies q r x).1, (I.replies q r x).2.1, by simp⟩,
      lane := by simp }
  · simp only [Store.drop]; rw [I.frames, filter_head _ _ lt]
  · simp only [Store.drop]; rw [map_filter_fst, I.records]
  · show w.store.told ++ [o] = w.receipts.take (h + 1)
    rw [List.take_add_one, at', I.told]; rfl
  · intro x
    show x ∈ (if o then w.store.kept else w.store.kept ++ [h]) ↔ x < h + 1 ∧ w.receipts[x]? = some false
    by_cases e : x = h
    · subst e
      cases o with
      | true => simp [I.kept, at']
      | false => simp [at']
    · have k : x ∈ (if o then w.store.kept else w.store.kept ++ [h]) ↔ x ∈ w.store.kept := by
        cases o <;> simp [e]
      rw [k, I.kept]
      constructor <;> intro ⟨a, b⟩ <;> exact ⟨by omega, b⟩

theorem inv_step {r : Rule} (safe : r = .design ∨ r = .forgetful) {w h} (I : Inv w h) (e : Event) :
    ∃ h', Inv (step r w e) h' := by
  cases e with
  | commit f =>
    have hn := I.le_next
    have e : w.store.next + 1 - h = (w.store.next - h) + 1 := by omega
    have en : h + (w.store.next - h) = w.store.next := by omega
    have nt : r ≠ .torn := by rcases safe with rfl | rfl <;> simp
    refine ⟨h, ?_⟩
    simp only [step, commit, nt, ↓reduceIte]
    refine { I with le_next := ?_, frames := ?_, records := ?_, committed := ?_, wire := ?_,
                    lane := ?_ }
    · simp; omega
    · simp [e, List.range'_1_concat, en, I.frames]
    · simp [I.records]
    · exact Nat.le_succ_of_le I.committed
    · intro m x
      obtain ⟨a, b, c, d⟩ := I.wire m x
      exact ⟨a, Nat.lt_succ_of_lt b, c, d⟩
    · intro c q x
      obtain ⟨a, b, d⟩ := I.lane c q x
      exact ⟨a, by simp; omega, d⟩
  | finish => exact ⟨h, by simpa [step, finish, I.owed] using I⟩
  | send =>
    refine ⟨h, ?_⟩
    simp only [step, send]
    split
    case h_2 => exact I
    rename_i c idle head
    have hc : c = h ∧ h < w.store.next := by
      rw [I.frames, List.head?_range'] at head
      split at head
      · cases head
      · injection head with e; omega
    obtain ⟨rfl, lt⟩ := hc
    refine { I with wire := ?_, replies := ?_, lane := ?_ }
    · intro m x
      rcases List.mem_append.1 x with x | x
      · obtain ⟨a, n, b, _⟩ := I.wire m x
        refine ⟨a, n, Nat.lt_succ_of_lt b, fun c' q l e => ?_⟩
        injection l with _ l; omega
      · obtain rfl := List.mem_singleton.1 x
        refine ⟨Nat.le_refl _, lt, Nat.lt_succ_self _, fun c' q l _ => ?_⟩
        injection l
    · intro q reply x
      obtain ⟨a, b, _⟩ := I.replies q reply x
      refine ⟨Nat.lt_succ_of_lt a, b, fun c' l => ?_⟩
      injection l with _ l; omega
    · intro c' q l
      injection l with a b
      exact ⟨a.symm, lt, by simp [← b]⟩
  | run i commits =>
    refine ⟨h, ?_⟩
    simp only [step, run]
    cases hm : w.wire[i]? with
    | none => exact I
    | some m =>
      have mem : m ∈ w.wire := List.mem_of_getElem? hm
      obtain ⟨le, lt, lq, mine⟩ := I.wire m mem
      have s := I.spent
      have J := inv_receipts I m.counter m.call commits lt
      have ans := admit_answers w.receipts m.counter m.call commits (by omega)
      refine { J with wire := ?_, replies := ?_ }
      · exact fun x xm => J.wire x (List.mem_of_mem_eraseIdx xm)
      · intro q reply x
        rcases List.mem_append.1 x with x | x
        · exact J.replies q reply x
        · obtain ⟨rfl, rfl⟩ : q = m.request ∧
              reply = (admit w.receipts m.counter m.call commits).1 := by simpa using x
          refine ⟨lq, ans.1, fun c l => ?_⟩
          have c1 := mine c _ l rfl
          have c2 := (I.lane c _ l).1
          have e : m.counter = h := c1.trans c2
          exact ⟨fun x => e ▸ ans.2.1 x, fun x => e ▸ ans.2.2 x⟩
  | carry c commits =>
    refine ⟨h, ?_⟩
    simp only [step, carry]
    split
    · rename_i lt; exact inv_receipts I _ _ _ lt
    · exact I
  | hear i =>
    simp only [step, hear]
    cases hr : w.replies[i]? with
    | none => exact ⟨h, I⟩
    | some a =>
      obtain ⟨q, reply⟩ := a
      have mem : (q, reply) ∈ w.replies := List.mem_of_getElem? hr
      have J : Inv { w with replies := w.replies.eraseIdx i } h :=
        { I with replies := fun q r m => I.replies q r (List.mem_of_mem_eraseIdx m) }
      simp only
      cases hl : w.lane with
      | idle => simp only; exact ⟨h, hl ▸ J⟩
      | sent c q' =>
        simp only
        split
        case isFalse => exact ⟨h, hl ▸ J⟩
        rename_i same
        subst same
        obtain ⟨rfl, lt, _⟩ := I.lane c q hl
        obtain ⟨_, nb, ans⟩ := I.replies q reply mem
        have ans := ans c hl
        have ns : r ≠ .split := by rcases safe with rfl | rfl <;> simp
        have K : Inv { w with replies := w.replies.eraseIdx i, lane := .idle } c :=
          { J with wire := fun m x =>
                     ⟨(J.wire m x).1, (J.wire m x).2.1, (J.wire m x).2.2.1, by simp⟩,
                   replies := fun q r m => ⟨(J.replies q r m).1, (J.replies q r m).2.1, by simp⟩,
                   lane := by simp }
        cases reply with
        | behind => exact absurd rfl nb
        | applied => exact ⟨c + 1, inv_settled J true _ lt (ans.1 rfl)⟩
        | filed =>
          refine ⟨c + 1, ?_⟩
          simp only [settle, ns, ↓reduceIte]
          exact inv_settled J false _ lt (ans.2 rfl)
        | thrown =>
          refine ⟨c, ?_⟩
          rcases safe with rfl | rfl
          · exact { K with records := (refuse_fst _ _).trans K.records }
          · exact K
  | lose i =>
    exact ⟨h, { I with wire := fun m x => I.wire m (List.mem_of_mem_eraseIdx x) }⟩
  | crash =>
    refine ⟨h, { I with owed := rfl, wire := ?_, replies := by simp [step], lane := by simp [step] }⟩
    exact fun m x => ⟨(I.wire m x).1, (I.wire m x).2.1, (I.wire m x).2.2.1, by simp [step]⟩

theorem invariant {r : Rule} (safe : r = .design ∨ r = .forgetful) (es : List Event) :
    ∃ h, Inv (after r es) h := by
  suffices ∀ w h, Inv w h → ∃ h', Inv (es.foldl (step r) w) h' from this {} 0 inv_start
  induction es with
  | nil => exact fun w h I => ⟨h, I⟩
  | cons e es ih =>
    intro w h I
    obtain ⟨h', J⟩ := inv_step safe I e
    exact ih _ h' J

/-- Each committed write is queued, or its call was answered what the deployment keeps of it, and
its revision is kept exactly where that is a refusal. -/
theorem once {r : Rule} (safe : r = .design ∨ r = .forgetful) (es : List Event) :
    let w := after r es
    ∀ c < w.store.next,
      (c ∈ w.store.frames ∧ w.store.told[c]? = none ∧ c ∉ w.store.kept) ∨
      (c ∉ w.store.frames ∧ ∃ o, w.store.told[c]? = some o ∧ w.receipts[c]? = some o ∧
        (c ∈ w.store.kept ↔ o = false)) := by
  intro w c lt
  obtain ⟨h, I⟩ := invariant safe es
  have s := I.spent
  have n : h ≤ (after r es).store.next := I.le_next
  change c < (after r es).store.next at lt
  by_cases q : c < h
  · refine .inr ⟨fun f => ?_, ?_⟩
    · rw [I.frames] at f
      have := (List.mem_range'_1.1 f).1
      omega
    · have got : (after r es).receipts[c]? = some ((after r es).receipts[c]'(by omega)) :=
        List.getElem?_eq_getElem _
      refine ⟨_, ?_, got, ?_⟩
      · show (after r es).store.told[c]? = _
        rw [I.told, List.getElem?_take_of_lt q, got]
      · show c ∈ (after r es).store.kept ↔ _
        rw [I.kept, got]
        simp [q]
  · refine .inl ⟨I.frames ▸ List.mem_range'_1.2 ⟨by omega, by omega⟩, ?_, fun k => ?_⟩
    · show (after r es).store.told[c]? = none
      rw [I.told]
      exact List.getElem?_eq_none (by simp; omega)
    · exact q ((I.kept c).1 k).1

theorem no_behind {r : Rule} (safe : r = .design ∨ r = .forgetful) (es : List Event) :
    ∀ a ∈ (after r es).replies, a.2 ≠ .behind := by
  obtain ⟨_, I⟩ := invariant safe es
  exact fun a m => (I.replies a.1 a.2 m).2.1

/-! ## Cases -/

/-- A refusal, a reopen, its filing, then the next write. -/
theorem refused_then_next :
    let w := after .design
      [.commit 7, .commit 8, .send, .run 0 false, .hear 0, .crash, .send, .run 0 true, .hear 0,
       .send, .run 0 true, .hear 0]
    w.receipts = [false, true] ∧ w.store.told = [false, true] ∧ w.store.kept = [0] ∧
      w.store.rows = [1] ∧ w.store.frames = [] ∧ w.store.records = [] := by decide

/-- A carried copy commits between the refusal and its filing: the call answers applied, once. -/
theorem carried_first :
    let w := after .design
      [.commit 7, .send, .run 0 false, .hear 0, .carry 0 true, .send, .run 0 true, .hear 0]
    w.store.told = [true] ∧ w.store.kept = [] ∧ w.store.rows = [0] := by decide

/-- A copy after the filing changes nothing. -/
theorem carried_after :
    (after .design
      [.commit 7, .send, .run 0 false, .hear 0, .send, .run 0 true, .carry 0 true, .hear 0]).receipts =
      [false] := by decide

/-- The filing's answer lost to a crash: it goes again and is answered its receipt. -/
theorem lost_filing :
    let w := after .design
      [.commit 7, .send, .run 0 false, .hear 0, .send, .run 0 true, .crash, .send, .run 0 true,
       .hear 0]
    w.store.told = [false] ∧ w.receipts = [false] := by decide

theorem early_tells_both :
    let w := after .early
      [.commit 7, .send, .run 0 false, .hear 0, .carry 0 true, .send, .run 0 true, .hear 0]
    w.store.told = [false, true] ∧ w.receipts = [true] := by decide

theorem forgetful_runs_again :
    let w := after .forgetful [.commit 7, .send, .run 0 false, .hear 0, .send, .run 0 true, .hear 0]
    w.store.told = [true] := by decide

theorem torn_pushes_bare :
    (after .torn [.commit 7, .crash, .send]).wire.map (·.call) = [.push none] := by decide

theorem split_loses :
    let w := after .split
      [.commit 7, .send, .run 0 false, .hear 0, .send, .run 0 true, .hear 0, .crash]
    w.store.next = 1 ∧ w.store.frames = [] ∧ w.store.told = [] ∧ w.store.kept = [] := by decide

end Embedded.Pending
