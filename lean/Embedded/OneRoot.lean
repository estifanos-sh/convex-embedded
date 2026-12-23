/-!
# One account root

A user has one account root for life (`docs/spec/sync/keys.yaml, Trusted`), replaced only by a
deliberate start-over (`docs/spec/sync/keys.yaml, Unlock`). Today two first devices of one new user
each sign a root once `find` answers none, and the deployment's `keyrings:append` admits an
account root whatever roots its user already holds, so both are admitted and the user holds two
disjoint accounts (the `core founded` row's Twice; `today_two`).

Proposed: the append admits a root in its own transaction, keyed by the user's stable principal,
as a compare-and-set. A request names, as an unsigned argument, the root it replaces: none for a
first root, the user's current root for a start-over. It is admitted only when that names the
user's current root, and refused otherwise. A request whose root, its whole signed entry's digest,
is any root ever admitted for the user is answered as its admission was, admitting nothing: a
device whose answer was lost resends the very bytes, for it stores the root's key material before
its first append (`docs/spec/sync/keys.yaml, Recovery`), so a crash after the admission resends the
same root. The `replaces` argument is unsigned, so any authenticated session of the user may start
over and lock the user's other devices out: today's start-over authority, a denial of service, not
a disclosure.

A start-over is two kinds of state with two lifetimes. The invite it files a join under is the
token's: its escrow, once the deployment delivers it, is delivered once and kept with the token
(`docs/spec/sync/keys.yaml, Invited`). Which root the start-over replaces is the device's one
attempt (`Attempt`): none, or replacing a named root under a named token, stored with fresh key
material before its append (`redraw`). Only the user's deliberate start-over sets it, so a device
whose first root was refused stays a locked device of the existing account and never starts over by
itself, which would decide the race backwards. A retry of the same invite against the root the
device now shows replaces the attempt alone and leaves the token's escrow as delivered. An answer
belongs to the request it answers (`Inflight`): a refusal ends the attempt only while the attempt
still names the root that request named, so the refusal of a stale request never ends the retry
that superseded it.

What is proved: every user's admitted roots form one chain from a single first root, each later
root naming the one it replaced (`chain_inv`), so at most one first root is ever admitted
(`one_first`); a resend admits nothing and is answered as admitted (`resend_inert`); with the key
material stored before the append, a stored root stays stored across crashes, save the device's
own start-over (`stored_stays`), so a device whose root was admitted and whose answer was lost is
answered as admitted when it resends (`lost_answers`), and one that heard its root admitted is
answered so on every resend (`stored_answers`); a delivered escrow stays delivered across every act
(`escrow_stays`); the answer to a request naming another root than the attempt's leaves the
attempt as it is (`refusal_scoped`) and is never heard (`stale_unheard`); and a start-over whose
attempt names the user's current root is admitted when the device sends and hears the answer, and
files its invite's join once that escrow is delivered (`retry_admitted`). And the traces (`root_traces`): of two racing first roots one
is admitted and the other refused, and the refused loser's resends stay refused with the winner
current; a resend after a lost answer is answered as admitted; a start-over crashed between its
redraw and its append resends its fresh root, admitted while the root it names is current and
refused where another device started over first; a resend of the replaced root after a start-over
is answered as admitted and leaves the start-over's root current; and a start-over whose request
waits while another device starts over and its invite's escrow lands, retried against the new root
before the stale request is refused, roots and files its join (`retry_files`). Four
counterexamples justify the conditions: keyed by the token's subject, a session id under Convex
Auth, the two racing first roots are both admitted (`subject_two`); with the key material drawn
again after a crash, a device whose root was admitted resends other bytes and is refused, locked
out of its own account (`unstored_lockout`); with the retry replacing the token's join, the escrow
delivered before it is lost and never delivered again, so the join is never filed (`join_stuck`);
and with any refusal ending the attempt, the stale request's refusal ends the retry, whose resend
then names no root and is refused (`unscoped_lost`).

Every field an answer writes is scoped, so no answer reaches state it does not own. `adm` is the
deployment's, written by the append's own compare-and-set. `inflight` is cleared for the answering
device alone. `heard` and `attempt` are written only while the request names the root the attempt
names (`heard` also only while it appends the root the device stores), and the attempt carries its
token, so a stale request's answer reaches neither (`stale_unheard`, `refusal_scoped`). The attempt
is settled without the stored-root check `heard` adds: a stale request naming the live retry's `old`
is refused only once `old` is no longer the tip, which no root becomes again, so the live retry is
then refused too or already admitted and clearing the attempt costs nothing. `send` reads
`heard`, so a stale refusal never stops a retry's send. `escrow`, `handed` and `filed` are the
token's and no answer writes them (`escrow_stays`).
-/

namespace Embedded.OneRoot

/-- What the deployment answers an append of a root. -/
inductive Answer where
  | admitted
  | refused
  deriving DecidableEq, Repr

/-- Whether the append is keyed by the stable principal or by the token's subject, the session. -/
inductive Key where
  | principal
  | subject
  deriving DecidableEq, Repr

/-- Whether a device stores a root's key material before its first append, or draws it again
after a crash. -/
inductive Keep where
  | stored
  | drawn
  deriving DecidableEq, Repr

/-- Whether a retry replaces the device's attempt alone, or the token's whole join with it. -/
inductive Retry where
  | attempt
  | join
  deriving DecidableEq, Repr

/-- Whether a refusal ends the attempt only while it names the refused request's root, or always. -/
inductive Scope where
  | named
  | any
  deriving DecidableEq, Repr

structure Design where
  key : Key
  keep : Keep
  retry : Retry
  scope : Scope
  deriving DecidableEq, Repr

/-- A device's one start-over attempt (`docs/spec/sync/keys.yaml, Unlock`). A later start-over
replaces it, and only it: each invite's escrow is the token's own fact (`S.escrow`, `S.handed`), so
an earlier invite's escrow survives, and `file` files every such join once the device's one stored
root is admitted. The latest attempt wins; no earlier invite is lost. -/
inductive Attempt where
  | none
  /-- Replacing root `old`, filing the join of invite `token`. -/
  | over (token old : Nat)
  deriving DecidableEq, Repr

/-- The root an attempt names as replaced, none for none. -/
def Attempt.names : Attempt → Option Nat
  | .none => Option.none
  | .over _ old => some old

/-- Every device belongs to user 0, each its own session. -/
structure S where
  /-- The roots admitted under each key, in admission order, each with the root it replaced. -/
  adm : Nat → List (Nat × Option Nat)
  /-- The root each device stores, none before it draws one. -/
  stored : Nat → Option Nat
  /-- The last answer each device heard for the root it stores and the root its attempt names. -/
  heard : Nat → Option Answer
  /-- Each device's one start-over attempt, stored with its root before its append. -/
  attempt : Nat → Attempt
  /-- Each device's request in flight: the root it appends and the root it names as replaced. -/
  inflight : Nat → Option (Nat × Option Nat)
  /-- Whether each invite token's escrow was delivered, kept with the token's join. -/
  escrow : Nat → Bool
  /-- Whether the deployment handed each token's escrow, which it hands once. -/
  handed : Nat → Bool
  /-- Whether each token's join was filed. -/
  filed : Nat → Bool

def S.init : S := ⟨fun _ => [], fun _ => none, fun _ => none, fun _ => .none, fun _ => none,
  fun _ => false, fun _ => false, fun _ => false⟩

/-- The current root of a chain that started from `p`. -/
def tip : Option Nat → List (Nat × Option Nat) → Option Nat
  | p, [] => p
  | _, (r, _) :: rest => tip (some r) rest

/-- A chain from `p`: each root names the one before it, the first naming `p`. -/
def chained : Option Nat → List (Nat × Option Nat) → Prop
  | _, [] => True
  | p, (r, rep) :: rest => rep = p ∧ chained (some r) rest

def keyOf (d : Design) (dev : Nat) : Nat :=
  match d.key with
  | .principal => 0
  | .subject => dev

/-- The append's own transaction: what it admits under key `k`, and its answer. -/
def append (l : List (Nat × Option Nat)) (r : Nat) (rep : Option Nat) :
    List (Nat × Option Nat) × Answer :=
  if r ∈ l.map Prod.fst then (l, .admitted)
  else if rep = tip none l then (l ++ [(r, rep)], .admitted)
  else (l, .refused)

def set {α : Type} (f : Nat → α) (k : Nat) (v : α) : Nat → α :=
  fun j => if j = k then v else f j

inductive Act where
  /-- Device `dev` draws root `r`'s key material, if it holds none. -/
  | draw (dev r : Nat)
  /-- The user's deliberate start-over, or its retry, on device `dev` by the invite `token`
  (`docs/spec/sync/keys.yaml, Unlock`): key material for root `r` and the attempt replacing `old`,
  the tip the device shows as the user starts over (a stale `old` is refused at the append), both
  stored before its append, replacing what the device stored. Nothing else sets an attempt: a
  device whose first root was refused stays a locked device of the existing account, never starting
  over by itself. -/
  | redraw (dev r token old : Nat)
  /-- Device `dev` appends the root it stores, naming the root its attempt replaces; a device that
  heard its stored root refused sends nothing (`docs/spec/sync/keys.yaml, Unlock`). -/
  | send (dev : Nat)
  /-- The deployment runs device `dev`'s request in flight; its answer lost when `lost`. The device
  hears it, and settles its attempt by it, only while the request names the root its attempt names
  and appends the root it stores: a stale request's answer changes nothing the device acts on. -/
  | answer (dev : Nat) (lost : Bool)
  /-- The deployment delivers invite `token`'s escrow, which it hands once. -/
  | deliver (token : Nat)
  /-- Device `dev` files the join of invite `token`: once its escrow is delivered and the root the
  device stores is admitted. -/
  | file (dev token : Nat)
  /-- Device `dev`'s process ends, and its request in flight with it: under `drawn`, its key
  material and attempt go too. -/
  | crash (dev : Nat)

/-- The attempt left after a request naming `rep` is answered `a`. -/
def settled (d : Design) (at_ : Attempt) (rep : Option Nat) : Answer → Attempt
  | .admitted => at_
  | .refused =>
    match d.scope with
    | .named => if at_.names = rep then .none else at_
    | .any => .none

def step (d : Design) (s : S) : Act → S
  | .draw dev r =>
    match s.stored dev with
    | some _ => s
    | none => { s with stored := set s.stored dev (some r) }
  | .redraw dev r token old =>
    { s with stored := set s.stored dev (some r),
             attempt := set s.attempt dev (.over token old),
             heard := set s.heard dev none,
             escrow := match d.retry with
               | .attempt => s.escrow
               | .join => set s.escrow token false }
  | .send dev =>
    match s.stored dev with
    | none => s
    | some r =>
      if s.heard dev = some .refused then s
      else { s with inflight := set s.inflight dev (some (r, (s.attempt dev).names)) }
  | .answer dev lost =>
    match s.inflight dev with
    | none => s
    | some (r, rep) =>
      let k := keyOf d dev
      let (l, a) := append (s.adm k) r rep
      { s with adm := set s.adm k l, inflight := set s.inflight dev none,
               heard := if lost = false ∧ s.stored dev = some r ∧ (s.attempt dev).names = rep then
                   set s.heard dev (some a)
                 else s.heard,
               attempt := if lost then s.attempt
                 else set s.attempt dev (settled d (s.attempt dev) rep a) }
  | .deliver token =>
    if s.handed token then s
    else { s with escrow := set s.escrow token true, handed := set s.handed token true }
  | .file dev token =>
    match s.stored dev with
    | none => s
    | some r =>
      if s.escrow token = true ∧ r ∈ (s.adm (keyOf d dev)).map Prod.fst then
        { s with filed := set s.filed token true }
      else s
  | .crash dev =>
    match d.keep with
    | .stored => { s with heard := set s.heard dev none, inflight := set s.inflight dev none }
    | .drawn => { s with stored := set s.stored dev none, heard := set s.heard dev none,
                         inflight := set s.inflight dev none,
                         attempt := set s.attempt dev .none }

def trace (d : Design) (acts : List Act) : S := acts.foldl (step d) S.init

def proposed : Design := ⟨.principal, .stored, .attempt, .named⟩


theorem chained_append (p : Option Nat) (l : List (Nat × Option Nat)) (r : Nat) :
    chained p l → chained p (l ++ [(r, tip p l)]) := by
  induction l generalizing p with
  | nil => intro _; exact ⟨rfl, trivial⟩
  | cons e rest ih =>
    obtain ⟨r', rep⟩ := e
    intro ⟨h, hr⟩
    exact ⟨h, ih (some r') hr⟩

theorem append_chained {l : List (Nat × Option Nat)} {r : Nat} {rep : Option Nat}
    (h : chained none l) : chained none (append l r rep).1 := by
  unfold append
  split
  · exact h
  · split
    · rename_i e; rw [e]; exact chained_append none l r h
    · exact h

/-- Every act keeps every key's admitted roots one chain from a single first root. -/
theorem chained_step (d : Design) (s : S) (a : Act) (h : ∀ k, chained none (s.adm k)) :
    ∀ k, chained none ((step d s a).adm k) := by
  intro k
  cases a with
  | draw dev r => simp only [step]; split <;> exact h k
  | redraw dev r token old => exact h k
  | send dev => simp only [step]; split <;> (try split) <;> exact h k
  | deliver token => simp only [step]; split <;> exact h k
  | file dev token => simp only [step]; split <;> (try split) <;> exact h k
  | crash dev => simp only [step]; split <;> exact h k
  | answer dev lost =>
    simp only [step]
    split
    · exact h k
    · simp only [set]
      split
      · rename_i e; subst e; exact append_chained (h _)
      · exact h k

/-- Every key's admitted roots form one chain from a single first root. -/
theorem chain_inv (d : Design) (acts : List Act) : ∀ k, chained none ((trace d acts).adm k) := by
  unfold trace
  suffices ∀ s : S, (∀ k, chained none (s.adm k)) →
      ∀ k, chained none ((acts.foldl (step d) s).adm k) from this _ (fun _ => trivial)
  induction acts with
  | nil => exact fun _ h => h
  | cons a rest ih => exact fun s h => ih _ (chained_step d s a h)

theorem chained_some_firsts {x : Nat} {l : List (Nat × Option Nat)} (h : chained (some x) l) :
    l.filter (fun e => e.2 = none) = [] := by
  induction l generalizing x with
  | nil => rfl
  | cons e rest ih =>
    obtain ⟨r, rep⟩ := e
    obtain ⟨hr, hrest⟩ := h
    subst hr
    simp [ih hrest]

/-- At most one first root is ever admitted under a key: under the principal, per user. -/
theorem one_first (d : Design) (acts : List Act) (k : Nat) :
    (((trace d acts).adm k).filter (fun e => e.2 = none)).length ≤ 1 := by
  have h := chain_inv d acts k
  generalize (trace d acts).adm k = l at h
  cases l with
  | nil => simp
  | cons e rest =>
    obtain ⟨r, rep⟩ := e
    obtain ⟨hr, hrest⟩ := h
    subst hr
    simp [chained_some_firsts hrest]

/-- A resend of a root ever admitted admits nothing and is answered as admitted. -/
theorem resend_inert {l : List (Nat × Option Nat)} {r : Nat} {rep : Option Nat}
    (h : r ∈ l.map Prod.fst) : append l r rep = (l, .admitted) := by
  simp [append, h]

theorem mem_append_fst {l : List (Nat × Option Nat)} {x r : Nat} {rep : Option Nat}
    (h : x ∈ l.map Prod.fst) : x ∈ (append l r rep).1.map Prod.fst := by
  unfold append
  split
  · exact h
  · split
    · simp only [List.map_append, List.mem_append]; exact Or.inl h
    · exact h

theorem append_admitted (l : List (Nat × Option Nat)) (r : Nat) (rep : Option Nat)
    (h : (append l r rep).2 = .admitted) : r ∈ (append l r rep).1.map Prod.fst := by
  unfold append at h ⊢
  by_cases m : r ∈ l.map Prod.fst
  · simp [m]
  · by_cases e : rep = tip none l
    · simp [m, e]
    · simp [m, e] at h


/-- What the proposed design keeps for each device: a device that heard anything stores a root,
and one that heard its root admitted holds a root its key admitted. -/
structure Kept (s : S) : Prop where
  stored : ∀ dev a, s.heard dev = some a → s.stored dev ≠ none
  admitted : ∀ dev r, s.stored dev = some r → s.heard dev = some .admitted →
    r ∈ (s.adm (keyOf proposed dev)).map Prod.fst

theorem kept_init : Kept S.init := ⟨fun _ _ h => by simp [S.init] at h,
  fun _ _ h => by simp [S.init] at h⟩

theorem admitted_mono {s : S} (k : Nat) (l : List (Nat × Option Nat))
    (sub : ∀ x, x ∈ (s.adm k).map Prod.fst → x ∈ l.map Prod.fst) (j : Nat) {x : Nat}
    (h : x ∈ (s.adm j).map Prod.fst) : x ∈ (set s.adm k l j).map Prod.fst := by
  simp only [set]
  split
  · rename_i e; subst e; exact sub x h
  · exact h

/-- An act that changes no admitted root, stored root or heard answer keeps `Kept`. -/
theorem kept_same {s t : S} (h : Kept s) (ha : t.adm = s.adm) (hs : t.stored = s.stored)
    (hh : t.heard = s.heard) : Kept t :=
  ⟨fun dev a e => by rw [hs]; rw [hh] at e; exact h.stored dev a e,
   fun dev r e f => by rw [ha]; rw [hs] at e; rw [hh] at f; exact h.admitted dev r e f⟩

theorem kept_step (s : S) (a : Act) (h : Kept s) : Kept (step proposed s a) := by
  cases a with
  | draw dev r =>
    simp only [step]
    split
    · exact h
    · rename_i none_
      refine ⟨fun dev' a hh => ?_, fun dev' r' hs ha => ?_⟩
      · simp only [set]
        split
        · simp
        · exact h.stored dev' a hh
      · simp only [set] at hs
        split at hs
        · rename_i e; subst e
          exact absurd none_ (h.stored dev' _ ha)
        · exact h.admitted dev' r' hs ha
  | redraw dev r token old =>
    refine ⟨fun dev' a hh => ?_, fun dev' r' hs ha => ?_⟩
    · simp only [step, set] at hh ⊢
      split at hh
      · simp at hh
      · rename_i e; simp only [e, ↓reduceIte]; exact h.stored dev' a hh
    · simp only [step, set] at hs ha
      split at ha
      · simp at ha
      · rename_i e; simp only [e, ↓reduceIte] at hs; exact h.admitted dev' r' hs ha
  | send dev =>
    simp only [step]
    split
    · exact h
    · split
      · exact h
      · exact kept_same h rfl rfl rfl
  | deliver token =>
    simp only [step]
    split
    · exact h
    · exact kept_same h rfl rfl rfl
  | file dev token =>
    simp only [step]
    split
    · exact h
    · split
      · exact kept_same h rfl rfl rfl
      · exact h
  | crash dev =>
    refine ⟨fun dev' a hh => ?_, fun dev' r' hs ha => ?_⟩
    · simp only [step, proposed, set] at hh ⊢
      split at hh
      · simp at hh
      · exact h.stored dev' a hh
    · simp only [step, proposed, set] at hs ha
      split at ha
      · simp at ha
      · exact h.admitted dev' r' hs ha
  | answer dev lost =>
    simp only [step]
    split
    · exact h
    · rename_i r rep hi
      have k0 : keyOf proposed dev = 0 := rfl
      have sub : ∀ x, x ∈ (s.adm (keyOf proposed dev)).map Prod.fst →
          x ∈ (append (s.adm (keyOf proposed dev)) r rep).1.map Prod.fst :=
        fun _ m => mem_append_fst m
      refine ⟨fun dev' a hh => ?_, fun dev' r' hs ha => ?_⟩
      · simp only at hh ⊢
        split at hh
        · rename_i c
          simp only [set] at hh
          split at hh
          · rename_i e; subst e; rw [c.2.1]; simp
          · exact h.stored dev' a hh
        · exact h.stored dev' a hh
      · simp only at hs ha ⊢
        split at ha
        · rename_i c
          simp only [set] at ha
          split at ha
          · rename_i e; subst e
            rw [hs] at c
            obtain ⟨_, rr, _⟩ := c
            cases rr
            simp only [Option.some.injEq] at ha
            rw [k0]; simp only [set, ite_true]
            rw [k0] at ha
            exact append_admitted _ _ _ ha
          · exact admitted_mono _ _ sub _ (h.admitted dev' r' hs ha)
        · exact admitted_mono _ _ sub _ (h.admitted dev' r' hs ha)

theorem kept_trace (acts : List Act) : Kept (trace proposed acts) := by
  unfold trace
  suffices ∀ s, Kept s → Kept (acts.foldl (step proposed) s) from this _ kept_init
  induction acts with
  | nil => exact fun _ h => h
  | cons a rest ih => exact fun s h => ih _ (kept_step s a h)

/-- With the root's key material stored before its first append, a device whose root was admitted
is answered as admitted on every resend, whatever crashes and lost answers came between: it never
locks itself out of its own account. -/
theorem stored_answers (acts : List Act) (dev : Nat) (r : Nat)
    (hs : (trace proposed acts).stored dev = some r)
    (ha : (trace proposed acts).heard dev = some .admitted) :
    (step proposed (step proposed (trace proposed acts) (.send dev)) (.answer dev false)).heard dev
      = some .admitted := by
  have m := (kept_trace acts).admitted dev r hs ha
  simp [step, hs, ha, set, resend_inert m]

/-- The device a deliberate start-over redraws, if `a` is one. -/
def Act.redraws : Act → Option Nat
  | .redraw dev _ _ _ => some dev
  | _ => none

/-- Under the proposed design a stored root stays stored across every act, crashes included, save
the device's own deliberate start-over, which stores its fresh root before its append. -/
theorem stored_stays (s : S) (a : Act) {dev r : Nat} (h : s.stored dev = some r)
    (o : a.redraws ≠ some dev) : (step proposed s a).stored dev = some r := by
  cases a with
  | redraw d' r' token old =>
    simp only [step, set]
    split
    · rename_i e; subst e; simp [Act.redraws] at o
    · exact h
  | draw d' r' =>
    simp only [step]
    split
    · exact h
    · rename_i n; simp only [set]; split
      · rename_i e; subst e; simp [h] at n
      · exact h
  | send d' => simp only [step]; split <;> (try split) <;> exact h
  | answer d' lost => simp only [step]; split <;> exact h
  | deliver token => simp only [step]; split <;> exact h
  | file d' token => simp only [step]; split <;> (try split) <;> exact h
  | crash d' => exact h

/-- A device whose root was admitted and its answer lost, its root still stored, is answered as
admitted when it resends, admitting nothing. -/
theorem lost_answers (s : S) (dev : Nat) (r : Nat)
    (hs : s.stored dev = some r) (m : r ∈ (s.adm (keyOf proposed dev)).map Prod.fst)
    (hh : s.heard dev ≠ some .refused) :
    (step proposed (step proposed s (.send dev)) (.answer dev false)).heard dev = some .admitted ∧
    (step proposed (step proposed s (.send dev)) (.answer dev false)).adm = s.adm := by
  refine ⟨by simp [step, hs, hh, set, resend_inert m], ?_⟩
  funext j
  simp only [step, hs, hh, ite_false, set, ite_true, resend_inert m]
  split
  · rename_i e; subst e; rfl
  · rfl

/-- Under the proposed design a delivered escrow stays delivered across every act, a retry of its
invite included: it is the token's, never the attempt's. -/
theorem escrow_stays (s : S) (a : Act) {t : Nat} (h : s.escrow t = true) :
    (step proposed s a).escrow t = true := by
  cases a with
  | redraw dev r token old => exact h
  | deliver token =>
    simp only [step]
    split
    · exact h
    · simp only [set]; split <;> simp [h]
  | draw dev r => simp only [step]; split <;> exact h
  | send dev => simp only [step]; split <;> (try split) <;> exact h
  | answer dev lost => simp only [step]; split <;> exact h
  | file dev token => simp only [step]; split <;> (try split) <;> exact h
  | crash dev => exact h

/-- Under the proposed design the answer to a request naming another root than the device's
attempt names leaves the attempt as it is: a stale request's refusal never ends the retry that
superseded it. -/
theorem refusal_scoped (s : S) (dev r : Nat) (rep : Option Nat) (lost : Bool)
    (hi : s.inflight dev = some (r, rep)) (n : (s.attempt dev).names ≠ rep) :
    (step proposed s (.answer dev lost)).attempt dev = s.attempt dev := by
  simp only [step, hi]
  cases lost
  · generalize append (s.adm (keyOf proposed dev)) r rep = p
    obtain ⟨l, a⟩ := p
    cases a <;> simp [settled, proposed, set, n]
  · rfl


/-- Under every design the answer to a request naming another root than the device's attempt
names leaves what the device heard as it is: a stale request's answer is never heard. -/
theorem stale_unheard (d : Design) (s : S) (dev r : Nat) (rep : Option Nat) (lost : Bool)
    (hi : s.inflight dev = some (r, rep)) (n : (s.attempt dev).names ≠ rep) :
    (step d s (.answer dev lost)).heard dev = s.heard dev := by
  simp [step, hi, n]

theorem append_tip {l : List (Nat × Option Nat)} {r : Nat} {rep : Option Nat}
    (h : rep = tip none l) : (append l r rep).2 = .admitted := by
  unfold append
  split
  · rfl
  · simp

/-- Under the proposed design a start-over whose attempt names the user's current root, its
fresh root stored and not heard refused, is admitted when the device sends and the answer is not
lost: its root is admitted and heard so, and once its invite's escrow is delivered the device files
its join. -/
theorem retry_admitted (s : S) (dev t old r : Nat) (hs : s.stored dev = some r)
    (ha : s.attempt dev = .over t old) (ht : tip none (s.adm 0) = some old)
    (hh : s.heard dev ≠ some .refused) :
    (step proposed (step proposed s (.send dev)) (.answer dev false)).heard dev
      = some .admitted ∧
    r ∈ ((step proposed (step proposed s (.send dev)) (.answer dev false)).adm 0).map Prod.fst ∧
    ((step proposed (step proposed s (.send dev)) (.answer dev false)).escrow t = true →
      (step proposed (step proposed (step proposed s (.send dev)) (.answer dev false))
        (.file dev t)).filed t = true) := by
  have k0 : keyOf proposed dev = 0 := rfl
  have adm : (append (s.adm 0) r (some old)).2 = .admitted := append_tip ht.symm
  have mem := append_admitted (s.adm 0) r (some old) adm
  have hm : r ∈ ((step proposed (step proposed s (.send dev)) (.answer dev false)).adm 0).map
      Prod.fst := by
    simp only [step, hs, hh, ha, Attempt.names, set, ite_false, ite_true, k0]
    exact mem
  refine ⟨?_, hm, fun he => ?_⟩
  · simp only [step, hs, hh, ha, Attempt.names, set, ite_false, ite_true, k0]
    rw [adm]; simp [set]
  · have hs' : (step proposed (step proposed s (.send dev)) (.answer dev false)).stored dev
        = some r := by
      simp only [step, hs, hh, ite_false, set, ite_true]
    simp only [step.eq_def (s := step proposed (step proposed s (.send dev)) (.answer dev false)),
      hs', he, k0, hm, and_self, ite_true, set]


/-- Today: the append admits a root whatever roots its user holds, so two first roots are both
admitted, and the user holds two accounts (the `core founded` row's Twice). -/
def today (l : List (Nat × Option Nat)) (r : Nat) : List (Nat × Option Nat) :=
  if r ∈ l.map Prod.fst then l else l ++ [(r, none)]

theorem today_two : today (today [] 1) 2 = [(1, none), (2, none)] := by decide

/-- Device `dev` appends and hears its answer, lost when `lost`. -/
def sent (dev : Nat) (lost : Bool) : List Act := [.send dev, .answer dev lost]

/-- E4's trace (round 4 on `rift/one-root`): device 0 roots the account (1); device 1 starts the
user over by invite 7, replacing 1, its request waiting; device 2 starts over by invite 8 and roots
6; invite 7's escrow lands; the user retries invite 7 on device 1 against 6, the root it now shows,
before its stale request is refused; device 1 roots 5 replacing 6 and files the join of invite 7.
`extra` is acts after the retry's root, before the filing. -/
def retried (extra : List Act) : List Act :=
  [.draw 0 1] ++ sent 0 false ++
  [.redraw 1 5 7 1, .send 1, .redraw 2 6 8 1] ++ sent 2 false ++
  [.deliver 7, .redraw 1 5 7 6, .answer 1 false] ++ sent 1 false ++ extra ++ [.file 1 7]

theorem root_traces :
    -- two racing first roots: one admitted, the other refused
    (trace proposed ([.draw 0 1, .draw 1 2] ++ sent 0 false ++ sent 1 false)).adm 0
      = [(1, none)] ∧
    (trace proposed ([.draw 0 1, .draw 1 2] ++ sent 0 false ++ sent 1 false)).heard 1
      = some .refused ∧
    -- the refused loser waits: its resends are refused, and the winner stays current
    (trace proposed ([.draw 0 1, .draw 1 2] ++ sent 0 false ++ sent 1 false ++ [.crash 1] ++
      sent 1 false)).heard 1 = some .refused ∧
    tip none ((trace proposed ([.draw 0 1, .draw 1 2] ++ sent 0 false ++ sent 1 false ++
      [.crash 1] ++ sent 1 false)).adm 0) = some 1 ∧
    -- a resend after a lost answer: answered as admitted, admitting nothing
    (trace proposed ([.draw 0 1] ++ sent 0 true ++ [.crash 0] ++ sent 0 false)).heard 0
      = some .admitted ∧
    (trace proposed ([.draw 0 1] ++ sent 0 true ++ [.crash 0] ++ sent 0 false)).adm 0
      = [(1, none)] ∧
    -- a start-over crashed between its redraw and its append resends its fresh root naming the
    -- old one: admitted while that is current
    (trace proposed ([.draw 0 1] ++ sent 0 false ++ [.redraw 0 2 9 1, .crash 0] ++
      sent 0 false)).adm 0 = [(1, none), (2, some 1)] ∧
    (trace proposed ([.draw 0 1] ++ sent 0 false ++ [.redraw 0 2 9 1, .crash 0] ++
      sent 0 false)).heard 0 = some .admitted ∧
    -- refused where another device started over first
    (trace proposed ([.draw 0 1] ++ sent 0 false ++ [.redraw 0 2 9 1, .redraw 1 3 8 1] ++
      sent 1 false ++ [.crash 0] ++ sent 0 false)).heard 0 = some .refused ∧
    tip none ((trace proposed ([.draw 0 1] ++ sent 0 false ++ [.redraw 0 2 9 1, .redraw 1 3 8 1] ++
      sent 1 false ++ [.crash 0] ++ sent 0 false)).adm 0) = some 3 ∧
    -- the replaced root resent after a start-over: answered as admitted, the new root current
    (trace proposed ([.draw 0 1] ++ sent 0 true ++ [.redraw 1 2 8 1] ++ sent 1 false ++
      sent 0 false)).heard 0 = some .admitted ∧
    tip none ((trace proposed ([.draw 0 1] ++ sent 0 true ++ [.redraw 1 2 8 1] ++ sent 1 false ++
      sent 0 false)).adm 0) = some 2 := by
  decide

/-- E4's trace under the proposed design: the stale request's refusal leaves the retry, the retry
roots 5 replacing 6, and the join of invite 7 files with the escrow delivered before the retry. -/
theorem retry_files :
    (trace proposed (retried [])).adm 0 = [(1, none), (6, some 1), (5, some 6)] ∧
    (trace proposed (retried [])).heard 1 = some .admitted ∧
    (trace proposed (retried [])).filed 7 = true := by
  decide

/-- Keyed by the token's subject, a session under Convex Auth, two first devices are two keys,
and both first roots are admitted. -/
theorem subject_two :
    (trace ⟨.subject, .stored, .attempt, .named⟩
      ([.draw 0 1, .draw 1 2] ++ sent 0 false ++ sent 1 false)).adm 0 = [(1, none)] ∧
    (trace ⟨.subject, .stored, .attempt, .named⟩
      ([.draw 0 1, .draw 1 2] ++ sent 0 false ++ sent 1 false)).adm 1 = [(2, none)] := by
  decide

/-- With the key material drawn again after a crash, a device whose first root was admitted and
its answer lost resends other bytes, which are refused: it is locked out of its own account. -/
theorem unstored_lockout :
    (trace ⟨.principal, .drawn, .attempt, .named⟩
      ([.draw 0 1] ++ sent 0 true ++ [.crash 0, .draw 0 3] ++ sent 0 false)).heard 0
      = some .refused ∧
    (trace ⟨.principal, .drawn, .attempt, .named⟩
      ([.draw 0 1] ++ sent 0 true ++ [.crash 0, .draw 0 3] ++ sent 0 false)).adm 0
      = [(1, none)] := by
  decide

/-- With the retry replacing invite 7's whole join, the escrow delivered before it is lost, and
the deployment, which hands it once, delivers it no more: the retry roots, but its join never
files (E4, round 4 on `rift/one-root`). -/
theorem join_stuck :
    (trace ⟨.principal, .stored, .join, .named⟩ (retried [.deliver 7])).adm 0
      = [(1, none), (6, some 1), (5, some 6)] ∧
    (trace ⟨.principal, .stored, .join, .named⟩ (retried [.deliver 7])).escrow 7 = false ∧
    (trace ⟨.principal, .stored, .join, .named⟩ (retried [.deliver 7])).filed 7 = false := by
  decide

/-- With any refusal ending the attempt, the stale request's refusal ends the retry, whose resend
then names no root and is refused: the user's retry is lost (E4, round 3 on `rift/one-root`). -/
theorem unscoped_lost :
    (trace ⟨.principal, .stored, .attempt, .any⟩ (retried [])).heard 1 = some .refused ∧
    (trace ⟨.principal, .stored, .attempt, .any⟩ (retried [])).adm 0
      = [(1, none), (6, some 1)] ∧
    (trace ⟨.principal, .stored, .attempt, .any⟩ (retried [])).filed 7 = false := by
  decide

end Embedded.OneRoot
