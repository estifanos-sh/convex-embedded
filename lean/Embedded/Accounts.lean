/-!
# Watches of several accounts over one socket

The model of `docs/spec/sync/auth/switch.yaml`, Paused and Ends, and `docs/spec/runtime/kernel.yaml`,
Admitted, for what a watch shows.

A provider views the store (`views`) while it was never set; once its token is read and names the
account of the store's partition; or once that read failed, the partition is signed in and is the one
the store held when its `opening` source, its page's first, was set (`Sourced`, `Source::opened`,
`Identity::guesses`). Calls are not modelled and keep
the admission gate. A watch keeps one copy, shown while its provider views and held otherwise
(`shown`). A move of the store drops every copy, ends the session and opens one that subscribes every
watched query again (`move`). One socket authenticates as some account (`auth`); the driver lands
nothing until the newest identity is answered, and an identity of another partition moves the store
(`recv`). The deployment's answer to an identity is every subscription under it. A watch opened with
no sibling copy takes the stored page offline, or where the driver holds its query answered. An
answer is the account it was computed under, 0 naming no one.

Proved over all runs:

- `copies_of_store` (**safety**): every copy, shown or held, is of the store's partition.
- `safe`: what a watch shows is of the store's partition, and its provider was never set, read that
  account, or failed to read an `opening` source set while the store held that account.
- `failed_safe`: in that last case the store held it at the provider's last `sign`.
- `strict`: a provider of an `again` source is shown only the account its token was read as.
- `due`, `quiescent_shows` (**liveness**): a watch without a copy has a message on its way or a
  device run owed; where none is left, every viewing watch shows.

The source's mark is the event's, not derived here: a page reports `again` for every source once it
installed a second one or a token of it named a second account (`client.ts`, `switched`), and for one
it hands to a new link or leader after it was answered (`worker/port.ts`, `installation`; the
coordinator's `carry`, ahead of the watches).
`replayed_opening_sees`: a `sign` that hands an `opening` source on opens it anew, on whatever the
store then holds. A reopened core's journal replay does that, and so does a page resending an install
whose answer was lost.
`admit_before_drop_leaks`: judging the providers of a move before dropping the copies shows the old
partition's.

`views` is derived, so every change of a token or the store is judged at once; a provider renamed
back to the store's account views before the core's deployment answer. Assumed: the session ends
with the move, and every admission is of the account the provider names. Not modelled: closing a
watch, paging, writes and their overlay, `Late` and `Fetching` copies, the `Offline` gate's refusal,
a disconnect handing stored pages to loading watches, holder ranking, publications, and a reopen
beyond the `sign`s it replays.
-/

namespace Embedded.Accounts

/-- A provider's source. -/
inductive Tok where
  | unset
  | unread (account : Nat) (opened : Option Nat)
  | read (account : Nat) (opened : Option Nat)
  /-- The token fetch threw. -/
  | failed (opened : Option Nat)
  deriving DecidableEq, Repr

/-- The account the store held when an `opening` source was set; `none` for an `again` one. -/
def Tok.opened : Tok → Option Nat
  | .unset => none
  | .unread _ o | .read _ o | .failed o => o

structure Watch where
  provider : Nat
  /-- `none`: a device-only query. -/
  query : Option Nat
  copy : Option Nat := none
  /-- A device run is owed. -/
  owed : Bool := false
  deriving DecidableEq, Repr

inductive Msg where
  | auth (account : Nat)
  | add (q : Nat)
  deriving DecidableEq, Repr

inductive Frame where
  | answer (q account : Nat)
  /-- The identity's answer, with every subscription under it. -/
  | identity (account : Nat) (qs : List Nat)
  deriving DecidableEq, Repr

def Msg.isAuth : Msg → Bool
  | .auth _ => true
  | .add _ => false

def Frame.isIdentity : Frame → Bool
  | .identity .. => true
  | .answer .. => false

def Frame.account : Frame → Nat
  | .answer _ a => a
  | .identity a _ => a

def Frame.queries : Frame → List Nat
  | .answer q _ => [q]
  | .identity _ qs => qs

structure World where
  /-- The account of the store's partition; 0 is signed out. -/
  store : Nat := 0
  tok : Nat → Tok := fun _ => .unset
  online : Bool := true
  watches : List Watch := []
  /-- Each partition's stored pages. -/
  stored : Nat → Nat → Option Nat := fun _ _ => none
  /-- The driver's subscriptions. -/
  subs : List Nat := []
  /-- The queries answered in this session (`Subscription::Open`). -/
  answered : List Nat := []
  /-- Identities sent and not yet answered. -/
  waiting : Nat := 0
  toServer : List Msg := []
  /-- The deployment: the socket's account and its subscriptions. -/
  ident : Nat := 0
  served : List Nat := []
  toClient : List Frame := []

def views (w : World) (p : Nat) : Bool :=
  match w.tok p with
  | .unset => true
  | .unread .. => false
  | .read a _ => a == w.store
  | .failed o => w.store != 0 && o == some w.store

def shown (w : World) (x : Watch) : Option Nat := if views w x.provider then x.copy else none

inductive Event where
  /-- `set` or `clear`: the account is unread. A handover or restart hands `again` as it was. -/
  | sign (p a : Nat) (again : Bool := false)
  | name (p : Nat)
  | fail (p : Nat)
  /-- The link's refetch names an account (`Identity::linked`). -/
  | linked (p a : Nat)
  | opens (p : Nat) (q : Option Nat)
  /-- A waiting mutation rouses a dormant query. -/
  | wake (q : Nat)
  /-- The session authenticates: a holder, a token. -/
  | auth (account : Nat)
  | serve
  | recv
  /-- The store moves (a sign-out, another writer); `holder` authenticates the next session. -/
  | move (account holder : Nat)
  /-- A new socket in the same partition. -/
  | reconnect (holder : Nat)
  | connect (up : Bool)
  | run (x : Watch)
  deriving DecidableEq, Repr

def setTok (w : World) (p : Nat) (t : Tok) : World :=
  { w with tok := fun x => if x = p then t else w.tok x }

/-- What a view owes a watch: a device query's run, and offline a run where no copy is held. -/
def owes (w : World) (x : Watch) : Bool := x.query.isNone || (x.copy.isNone && !w.online)

/-- A token read or failed: a provider that now views is owed its runs. -/
def judge (w : World) (p : Nat) (t : Tok) : World :=
  let w := setTok w p t
  { w with watches := w.watches.map fun x =>
      if x.provider = p ∧ views w p then { x with owed := x.owed || owes w x } else x }

def queries (ws : List Watch) : List Nat := (ws.filterMap (·.query)).eraseDups

/-- The next session: its identity and every watched query. -/
def resession (w : World) (holder : Nat) : World :=
  { w with subs := queries w.watches, answered := [], waiting := 1,
           toServer := .auth holder :: (queries w.watches).map .add,
           served := [], toClient := [] }

/-- The copies go before any provider is judged against the new partition. -/
def move (w : World) (a holder : Nat) : World :=
  resession { w with
    store := a
    watches := w.watches.map fun x => { x with copy := none, owed := x.query.isNone || !w.online } }
    holder

def subscribe (w : World) (q : Nat) : World :=
  if q ∈ w.subs then w else { w with subs := w.subs ++ [q], toServer := w.toServer ++ [.add q] }

def sibling (w : World) (q : Nat) : Option Nat :=
  (w.watches.find? fun x => x.query == some q && x.copy.isSome).bind (·.copy)

def opened (w : World) (p : Nat) (q : Option Nat) : Watch :=
  let copy := q.bind fun q =>
    (sibling w q).or (if w.online ∧ q ∉ w.answered then none else w.stored w.store q)
  { provider := p, query := q, copy := copy, owed := copy.isNone && (q.isNone || !w.online) }

def opens (w : World) (p : Nat) (q : Option Nat) : World :=
  let w' := { w with watches := w.watches ++ [opened w p q] }
  match q with
  | some q => subscribe w' q
  | none => w'

/-- A landing: to every watch of its queries, admitted or not, and to the partition's pages. -/
def land (w : World) (qs : List Nat) (a : Nat) : World :=
  { w with
    answered := w.answered ++ qs
    watches := w.watches.map fun x =>
      if x.query.any (qs.contains ·) then { x with copy := some a } else x
    stored := fun s q => if s = w.store ∧ q ∈ qs then some a else w.stored s q }

def serve (w : World) : World :=
  match w.toServer with
  | [] => w
  | .add q :: ms =>
    { w with toServer := ms, served := w.served ++ [q],
             toClient := w.toClient ++ [.answer q w.ident] }
  | .auth a :: ms =>
    { w with toServer := ms, ident := a, toClient := w.toClient ++ [.identity a w.served] }

def recv (w : World) : World :=
  match w.toClient with
  | [] => w
  | .answer q a :: fs =>
    let w := { w with toClient := fs }
    if w.waiting = 0 then land w [q] a else w
  | .identity a qs :: fs =>
    let w := { w with toClient := fs, waiting := w.waiting - 1 }
    if w.waiting = 0 then
      if a = w.store then land w qs a else move w a a
    else w

def runs (w : World) (x y : Watch) : Watch :=
  if y = x ∧ y.owed then
    { y with owed := false, copy := if views w y.provider then some w.store else y.copy }
  else y

def step (w : World) : Event → World
  | .sign p a again => setTok w p (.unread a (if again then none else some w.store))
  | .name p => match w.tok p with
    | .unread a o => judge w p (.read a o)
    | _ => w
  | .fail p => match w.tok p with
    | .unread _ o => judge w p (.failed o)
    | _ => w
  | .linked p a => match w.tok p with
    | .unset => w
    | t => judge w p (.read a t.opened)
  | .opens p q => opens w p q
  | .wake q => subscribe w q
  | .auth a => { w with waiting := w.waiting + 1, toServer := w.toServer ++ [.auth a] }
  | .serve => serve w
  | .recv => recv w
  | .move a h => move w a h
  | .reconnect h => resession w h
  | .connect up => { w with online := up }
  | .run x => { w with watches := w.watches.map (runs w x) }

def run (es : List Event) : World := es.foldl step {}

theorem run_induction {P : World → Prop} (ok : Event → Prop) (h0 : P {})
    (hs : ∀ w e, ok e → P w → P (step w e)) (es : List Event) (hok : ∀ e ∈ es, ok e) :
    P (run es) := by
  suffices ∀ w, P w → P (es.foldl step w) from this _ h0
  induction es with
  | nil => exact fun _ h => h
  | cons e es ih =>
    intro w h
    exact ih (fun e he => hok e (List.mem_cons_of_mem _ he)) _ (hs w e (hok e List.mem_cons_self) h)

/-! ## Safety -/

/-- The frames from the newest identity on. -/
def tail : List Frame → List Frame
  | [] => []
  | f :: fs => if fs.any Frame.isIdentity then tail fs else f :: fs

theorem tail_answer (l : List Frame) (q a : Nat) :
    tail (l ++ [.answer q a]) = tail l ++ [.answer q a] := by
  induction l with
  | nil => rfl
  | cons f fs ih =>
    simp only [List.cons_append, tail, List.any_append, List.any_cons, Frame.isIdentity,
      List.any_nil, Bool.or_false]
    split <;> simp [ih]

theorem tail_identity (l : List Frame) (a : Nat) (qs : List Nat) :
    tail (l ++ [.identity a qs]) = [.identity a qs] := by
  induction l with
  | nil => rfl
  | cons f fs ih => simp [tail, Frame.isIdentity, ih]

theorem mem_tail_rest {f g : Frame} {fs : List Frame} (h : g ∈ tail fs) : g ∈ tail (f :: fs) := by
  simp only [tail]
  split
  · exact h
  · rename_i hn
    refine List.mem_cons_of_mem _ ?_
    cases fs with
    | nil => simp [tail] at h
    | cons x xs =>
      simp only [List.any_cons, Bool.or_eq_true, not_or] at hn
      simpa [tail, hn.2] using h

theorem any_of_countP {fs : List Frame} (h : fs.countP Frame.isIdentity = 0) :
    fs.any Frame.isIdentity = false := by
  simpa [List.countP_eq_zero, List.any_eq_false] using h

theorem countP_adds (l : List Nat) : (l.map Msg.add).countP Msg.isAuth = 0 := by
  simp [List.countP_eq_zero, Msg.isAuth]

structure Inv (w : World) : Prop where
  copies : ∀ x ∈ w.watches, ∀ a, x.copy = some a → a = w.store
  pages : ∀ s q a, w.stored s q = some a → a = s
  count : w.waiting = w.toServer.countP Msg.isAuth + w.toClient.countP Frame.isIdentity
  newest : w.toServer.countP Msg.isAuth = 0 → ∀ f ∈ tail w.toClient, f.account = w.ident
  settled : w.waiting = 0 → w.ident = w.store

/-- A step that leaves the channel, the pages and the partition alone. -/
theorem Inv.of_watches {w w' : World} (h : Inv w)
    (hc : ∀ x ∈ w'.watches, ∀ a, x.copy = some a → a = w.store)
    (e : w'.store = w.store ∧ w'.stored = w.stored ∧ w'.waiting = w.waiting ∧
      w'.toServer = w.toServer ∧ w'.toClient = w.toClient ∧ w'.ident = w.ident) : Inv w' := by
  obtain ⟨e1, e2, e3, e4, e5, e6⟩ := e
  exact ⟨e1 ▸ hc, e2 ▸ h.pages, by rw [e3, e4, e5]; exact h.count,
    by rw [e4, e5, e6]; exact h.newest, by rw [e3, e6, e1]; exact h.settled⟩

theorem Inv.resession {w : World} (hc : ∀ x ∈ w.watches, ∀ a, x.copy = some a → a = w.store)
    (hp : ∀ s q a, w.stored s q = some a → a = s) (h : Nat) : Inv (resession w h) := by
  have z := countP_adds (queries w.watches)
  refine ⟨hc, hp, ?_, ?_, ?_⟩ <;>
    simp [Accounts.resession, List.countP_cons, z, Msg.isAuth]

theorem Inv.move {w : World} (hp : ∀ s q a, w.stored s q = some a → a = s) (a holder : Nat) :
    Inv (move w a holder) := by
  unfold Accounts.move
  refine Inv.resession ?_ ?_ holder
  rotate_left
  · exact hp
  intro x hx
  obtain ⟨_, _, rfl⟩ := List.mem_map.mp hx
  simp

theorem Inv.land {w : World} (h : Inv w) (qs : List Nat) : Inv (land w qs w.store) := by
  refine ⟨?_, ?_, h.count, h.newest, h.settled⟩
  · intro x hx a ha
    obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx
    split at ha
    · exact (Option.some.inj ha).symm
    · exact h.copies y hy a ha
  · intro s q a ha
    simp only [Accounts.land] at ha
    split at ha
    · rename_i hs
      exact (Option.some.inj ha).symm.trans hs.1.symm
    · exact h.pages s q a ha

theorem Inv.judge {w : World} (h : Inv w) (p : Nat) (t : Tok) : Inv (judge w p t) := by
  refine h.of_watches ?_ ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩
  intro x hx b hb
  obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx
  exact h.copies y hy b (by split at hb <;> exact hb)

theorem Inv.subscribe {w : World} (h : Inv w) (q : Nat) : Inv (subscribe w q) := by
  unfold Accounts.subscribe
  split
  · exact h
  · exact ⟨h.copies, h.pages, by simpa [Msg.isAuth] using h.count,
      by simpa [Msg.isAuth] using h.newest, h.settled⟩

theorem opened_copy {w : World} (h : Inv w) (p : Nat) (q : Option Nat) (a : Nat)
    (ha : (opened w p q).copy = some a) : a = w.store := by
  obtain ⟨q, _, ha⟩ := Option.bind_eq_some_iff.mp ha
  rcases Option.or_eq_some_iff.mp ha with hs | ⟨_, hs⟩
  · obtain ⟨x, hx, hc⟩ := Option.bind_eq_some_iff.mp hs
    exact h.copies x (List.mem_of_find?_eq_some hx) a hc
  · split at hs
    · simp at hs
    · exact h.pages _ _ _ hs

theorem Inv.step {w : World} (h : Inv w) (e : Event) : Inv (step w e) := by
  cases e with
  | sign p a again => exact h.of_watches h.copies ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩
  | name p =>
    simp only [Accounts.step]
    split
    · exact h.judge _ _
    · exact h
  | fail p =>
    simp only [Accounts.step]
    split
    · exact h.judge _ _
    · exact h
  | linked p a =>
    simp only [Accounts.step]
    split
    · exact h
    · exact h.judge _ _
  | opens p q =>
    have h' : Inv { w with watches := w.watches ++ [opened w p q] } := by
      refine h.of_watches ?_ ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩
      intro x hx a ha
      rcases List.mem_append.mp hx with hx | hx
      · exact h.copies x hx a ha
      · rw [List.mem_singleton.mp hx] at ha
        exact opened_copy h p q a ha
    simp only [Accounts.step, Accounts.opens]
    split
    · exact h'.subscribe _
    · exact h'
  | wake q => exact h.subscribe q
  | auth a =>
    refine ⟨h.copies, h.pages, ?_, ?_, ?_⟩
    · have := h.count
      simp [Accounts.step, Msg.isAuth]; omega
    · simp [Accounts.step, Msg.isAuth]
    · simp [Accounts.step]
  | serve =>
    simp only [Accounts.step, Accounts.serve]
    split
    · exact h
    · rename_i q ms hm
      have hc := h.count
      have hn := h.newest
      rw [hm] at hc hn
      simp only [List.countP_cons, Msg.isAuth, Bool.false_eq_true, ite_false, Nat.add_zero] at hc hn
      refine ⟨h.copies, h.pages, ?_, ?_, h.settled⟩
      · simpa [Frame.isIdentity] using hc
      · intro h0 f hf
        rw [tail_answer] at hf
        rcases List.mem_append.mp hf with hf | hf
        · exact hn h0 f hf
        · rw [List.mem_singleton.mp hf]; rfl
    · rename_i a ms hm
      have hc := h.count
      rw [hm] at hc
      simp only [List.countP_cons, Msg.isAuth, ite_true] at hc
      refine ⟨h.copies, h.pages, ?_, ?_, ?_⟩
      · simp [Frame.isIdentity]; omega
      · intro _ f hf
        rw [tail_identity] at hf
        rw [List.mem_singleton.mp hf]; rfl
      · intro h0
        simp only at h0
        omega
  | recv =>
    simp only [Accounts.step, Accounts.recv]
    split
    · exact h
    · rename_i q a fs hm
      have hc := h.count
      have hn := h.newest
      rw [hm] at hc hn
      simp only [List.countP_cons, Frame.isIdentity, Bool.false_eq_true, ite_false,
        Nat.add_zero] at hc
      have h' : Inv { w with toClient := fs } :=
        ⟨h.copies, h.pages, hc, fun h0 f hf => hn h0 f (mem_tail_rest hf), h.settled⟩
      split
      · rename_i h0
        have h0 : w.waiting = 0 := h0
        have ha : a = w.store := by
          have hf : Frame.answer q a ∈ tail (.answer q a :: fs) := by
            simp [tail, any_of_countP (fs := fs) (by omega)]
          exact (hn (by omega) _ hf).trans (h.settled h0)
        rw [ha]
        exact h'.land [q]
      · exact h'
    · rename_i a qs fs hm
      have hc := h.count
      have hn := h.newest
      rw [hm] at hc hn
      simp only [List.countP_cons, Frame.isIdentity, ite_true] at hc
      split
      · rename_i h0
        split
        · rename_i ha
          have hi : w.ident = a := by
            have hf : Frame.identity a qs ∈ tail (.identity a qs :: fs) := by
              simp [tail, any_of_countP (fs := fs) (by omega)]
            exact (hn (by omega) _ hf).symm
          have h' : Inv { w with toClient := fs, waiting := w.waiting - 1 } :=
            ⟨h.copies, h.pages, by simp only; omega,
              fun h1 f hf => hn h1 f (mem_tail_rest hf), fun _ => hi.trans ha⟩
          have ha' : a = w.store := ha
          have := h'.land qs
          exact ha' ▸ this
        · exact Inv.move h.pages _ _
      · rename_i h0
        exact ⟨h.copies, h.pages, by simp only; omega,
          fun h1 f hf => hn h1 f (mem_tail_rest hf), fun h1 => absurd h1 h0⟩
  | move a holder => exact Inv.move h.pages a holder
  | reconnect holder => exact Inv.resession h.copies h.pages holder
  | connect up => exact h.of_watches h.copies ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩
  | run x =>
    refine h.of_watches ?_ ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩
    intro y hy a ha
    obtain ⟨z, hz, rfl⟩ := List.mem_map.mp hy
    unfold runs at ha
    split at ha
    · simp only at ha
      split at ha
      · exact (Option.some.inj ha).symm
      · exact h.copies z hz a ha
    · exact h.copies z hz a ha

theorem inv (es : List Event) : Inv (run es) :=
  run_induction (fun _ => True)
    ⟨by simp, by simp, rfl, by simp [tail], fun _ => rfl⟩
    (fun _ e _ h => h.step e) es (fun _ _ => trivial)

/-- **Safety**: every copy, shown or held, is of the store's partition. -/
theorem copies_of_store (es : List Event) :
    ∀ x ∈ (run es).watches, ∀ a, x.copy = some a → a = (run es).store :=
  (inv es).copies

/-- **Safety of what is shown**. -/
theorem safe (es : List Event) :
    ∀ x ∈ (run es).watches, ∀ t, shown (run es) x = some t →
      t = (run es).store ∧
      match (run es).tok x.provider with
      | .unset => True
      | .unread .. => False
      | .read a _ => a = (run es).store
      | .failed o => (run es).store ≠ 0 ∧ o = some (run es).store := by
  intro x hx t ht
  unfold shown at ht
  split at ht
  · rename_i hg
    refine ⟨copies_of_store es x hx t ht, ?_⟩
    unfold views at hg
    split at hg <;> rename_i e
    · trivial
    · simp at hg
    · simpa using hg
    · simpa using hg
  · simp at ht

/-- **A provider of an `again` source** is shown only the account its token was read as. -/
theorem strict (es : List Event) :
    ∀ x ∈ (run es).watches, ∀ t, shown (run es) x = some t →
      (run es).tok x.provider ≠ .unset → ((run es).tok x.provider).opened = none →
      t = (run es).store ∧ (run es).tok x.provider = .read t none := by
  intro x hx t ht hu ha
  obtain ⟨hs, h⟩ := safe es x hx t ht
  refine ⟨hs, ?_⟩
  split at h <;> rename_i e <;> rw [e] at ha hu
  · exact absurd rfl hu
  · exact h.elim
  · rw [e, h, hs]; exact congrArg _ ha
  · rw [h.2] at ha; cases ha

/-- Only a `sign` of the provider moves what its source opened on. -/
theorem opened_step (w : World) (e : Event) (p : Nat) (h : ∀ a g, e ≠ .sign p a g) :
    ((step w e).tok p).opened = (w.tok p).opened := by
  have judged : ∀ q t, t.opened = (w.tok q).opened →
      ((judge w q t).tok p).opened = (w.tok p).opened := fun q t ht => by
    simp only [judge, setTok]
    split
    · rename_i hq; rw [hq]; exact ht
    · rfl
  have hsub : ∀ (w' : World) q, (subscribe w' q).tok = w'.tok := fun w' q => by
    unfold subscribe; split <;> rfl
  cases e with
  | sign q a g =>
    have hn : p ≠ q := fun hq => h a g (hq ▸ rfl)
    simp [step, setTok, hn]
  | name q =>
    simp only [step]
    split
    · rename_i e; exact judged _ _ (by rw [e]; rfl)
    · rfl
  | fail q =>
    simp only [step]
    split
    · rename_i e; exact judged _ _ (by rw [e]; rfl)
    · rfl
  | linked q a =>
    simp only [step]
    split
    · rfl
    · exact judged _ _ rfl
  | opens q k =>
    simp only [step, opens]
    split <;> simp only [hsub]
  | wake k => simp only [step, hsub]
  | serve =>
    simp only [step, serve]
    split <;> rfl
  | recv =>
    simp only [step, recv]
    split
    · rfl
    · split <;> rfl
    · split
      · split <;> rfl
      · rfl
  | _ => rfl

/-- What a source opened on is what the store held at the provider's last `sign`. -/
theorem opened_at (es : List Event) (p s : Nat) (h : ((run es).tok p).opened = some s) :
    ∃ pre a post, es = pre ++ .sign p a false :: post ∧ (run pre).store = s ∧
      ∀ b g, Event.sign p b g ∉ post := by
  suffices ∀ r : List Event, ((run r.reverse).tok p).opened = some s →
      ∃ pre a post, r.reverse = pre ++ .sign p a false :: post ∧ (run pre).store = s ∧
        ∀ b g, Event.sign p b g ∉ post by
    simpa using this es.reverse (by simpa using h)
  intro r
  induction r with
  | nil => intro h; cases h
  | cons e r ih =>
    intro h
    rw [List.reverse_cons] at h ⊢
    have snoc : run (r.reverse ++ [e]) = step (run r.reverse) e := by simp [run]
    rw [snoc] at h
    by_cases he : ∃ a g, e = .sign p a g
    · obtain ⟨a, g, rfl⟩ := he
      cases g with
      | true => simp [step, setTok, Tok.opened] at h
      | false =>
        refine ⟨r.reverse, a, [], rfl, ?_, by simp⟩
        simpa [step, setTok, Tok.opened] using h
    · have hn : ∀ a g, e ≠ .sign p a g := fun a g x => he ⟨a, g, x⟩
      rw [opened_step _ _ _ hn] at h
      obtain ⟨pre, a, post, e1, e2, e3⟩ := ih h
      refine ⟨pre, a, post ++ [e], by simp [e1], e2, fun b g hm => ?_⟩
      rcases List.mem_append.mp hm with hm | hm
      · exact e3 b g hm
      · exact hn b g (List.mem_singleton.mp hm).symm

/-- **A failed read views only the account the store held when the source was set.** -/
theorem failed_safe (es : List Event) :
    ∀ x ∈ (run es).watches, ∀ t o, shown (run es) x = some t → (run es).tok x.provider = .failed o →
      t = (run es).store ∧ ∃ pre a post, es = pre ++ .sign x.provider a false :: post ∧
        (run pre).store = t ∧ ∀ b g, Event.sign x.provider b g ∉ post := by
  intro x hx t o ht ho
  obtain ⟨hs, h⟩ := safe es x hx t ht
  rw [ho] at h
  refine ⟨hs, opened_at es _ _ ?_⟩
  rw [ho, hs]
  exact h.2

/-! ## Liveness -/

/-- An answer for `q` is on its way to a driver that will land it. -/
def Due (w : World) (q : Nat) : Prop :=
  .add q ∈ w.toServer ∨ (w.toServer.countP Msg.isAuth ≠ 0 ∧ q ∈ w.served) ∨
    (w.toServer.countP Msg.isAuth = 0 ∧ ∃ f ∈ tail w.toClient, q ∈ f.queries)

structure Live (w : World) : Prop where
  held : ∀ q ∈ w.subs, (q ∈ w.answered ∧ (w.stored w.store q).isSome) ∨ Due w q
  due : ∀ x ∈ w.watches, ∀ q, x.query = some q → q ∈ w.subs ∧ (x.copy.isSome ∨ Due w q)
  heard : ∀ f ∈ w.toClient, ∀ q ∈ f.queries, q ∈ w.served
  device : ∀ x ∈ w.watches, x.query = none → views w x.provider → x.copy.isSome ∨ x.owed

theorem mem_queries {ws : List Watch} {q : Nat} : q ∈ queries ws ↔ ∃ x ∈ ws, x.query = some q := by
  simp [queries, List.mem_eraseDups, List.mem_filterMap]

theorem Live.resession {w : World}
    (hd : ∀ x ∈ w.watches, x.query = none → views w x.provider → x.copy.isSome ∨ x.owed)
    (h : Nat) : Live (resession w h) := by
  refine ⟨fun q hq => Or.inr (Or.inl (List.mem_cons_of_mem _ (List.mem_map_of_mem hq))),
    fun x hx q hq => ?_, by simp [Accounts.resession], hd⟩
  have : q ∈ queries w.watches := mem_queries.mpr ⟨x, hx, hq⟩
  exact ⟨this, Or.inr (Or.inl (by simp [Accounts.resession, this]))⟩

theorem Live.move (w : World) (a holder : Nat) : Live (move w a holder) := by
  refine Live.resession ?_ holder
  intro x hx hq _
  obtain ⟨y, _, rfl⟩ := List.mem_map.mp hx
  have hq : y.query = none := hq
  simp [hq]

/-- A step that keeps every watch's query and copy, the pages and the channel. -/
theorem Live.of_map {w w' : World} (h : Live w) (f : Watch → Watch) (hw : w'.watches = w.watches.map f)
    (hq : ∀ x, (f x).query = x.query) (hc : ∀ x, x.query.isSome → (f x).copy = x.copy)
    (hd : ∀ x ∈ w.watches, x.query = none → views w' (f x).provider →
      (f x).copy.isSome ∨ (f x).owed)
    (e : w'.subs = w.subs ∧ w'.toServer = w.toServer ∧ w'.toClient = w.toClient ∧
      w'.served = w.served ∧ w'.answered = w.answered ∧ w'.store = w.store ∧
      w'.stored = w.stored) : Live w' := by
  obtain ⟨e1, e2, e3, e4, e5, e6, e7⟩ := e
  have hdue : ∀ q, Due w q → Due w' q := fun q h => by unfold Due; rw [e2, e3, e4]; exact h
  refine ⟨fun q hm => ?_, fun x hx q hxq => ?_, by rw [e3, e4]; exact h.heard, fun x hx hn hg => ?_⟩
  · rw [e5, e6, e7]
    exact (h.held q (e1 ▸ hm)).imp id (hdue q)
  · obtain ⟨y, hy, rfl⟩ := List.mem_map.mp (hw ▸ hx)
    rw [hq] at hxq
    rw [e1, hc y (by simp [hxq])]
    exact ⟨(h.due y hy q hxq).1, (h.due y hy q hxq).2.imp id (hdue q)⟩
  · obtain ⟨y, hy, rfl⟩ := List.mem_map.mp (hw ▸ hx)
    exact hd y hy ((hq y).symm.trans hn) hg

theorem Live.judge {w : World} (h : Live w) (p : Nat) (t : Tok) : Live (judge w p t) := by
  refine h.of_map (fun x => if x.provider = p ∧ views (setTok w p t) p then
      { x with owed := x.owed || owes (setTok w p t) x } else x) rfl
    (fun x => by split <;> rfl) (fun x _ => by split <;> rfl) (fun x hx hn hg => ?_)
    ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
  split
  · exact Or.inr (by simp [owes, hn])
  · rename_i hne
    rw [ite_eq_right hne] at hg
    refine h.device x hx hn ?_
    by_cases e : x.provider = p
    · exact absurd ⟨e, e ▸ hg⟩ hne
    · simpa [views, Accounts.judge, setTok, e] using hg

theorem due_rest {w : World} {f : Frame} {fs : List Frame} (hm : w.toClient = f :: fs) {q : Nat}
    (h : Due w q) :
    Due { w with toClient := fs } q ∨
      (w.toServer.countP Msg.isAuth = 0 ∧ fs.countP Frame.isIdentity = 0 ∧ q ∈ f.queries) := by
  rcases h with h | h | ⟨h0, g, hg, hq⟩
  · exact Or.inl (Or.inl h)
  · exact Or.inl (Or.inr (Or.inl h))
  · rw [hm] at hg
    simp only [tail] at hg
    split at hg
    · exact Or.inl (Or.inr (Or.inr ⟨h0, g, hg, hq⟩))
    · rename_i hn
      have hz : fs.countP Frame.isIdentity = 0 := by
        simpa [List.countP_eq_zero, List.any_eq_false] using hn
      rcases List.mem_cons.mp hg with rfl | hg
      · exact Or.inr ⟨h0, hz, hq⟩
      · refine Or.inl (Or.inr (Or.inr ⟨h0, g, ?_, hq⟩))
        cases fs with
        | nil => simp at hg
        | cons x xs =>
          simp only [List.any_cons, Bool.or_eq_true, not_or] at hn
          simpa [tail, hn.2] using hg

/-- A landing keeps what was answered. -/
theorem land_held {w : World} {qs : List Nat} {a q : Nat}
    (h : q ∈ qs ∨ (q ∈ w.answered ∧ (w.stored w.store q).isSome)) :
    q ∈ (land w qs a).answered ∧ ((land w qs a).stored w.store q).isSome := by
  by_cases hq : q ∈ qs
  · exact ⟨List.mem_append_right _ hq, by simp [land, hq]⟩
  · obtain ⟨h1, h2⟩ := h.resolve_left hq
    exact ⟨List.mem_append_left _ h1, by simpa [land, hq] using h2⟩

/-- A frame that is consumed lands whatever it alone was bringing. -/
theorem Live.consume {w : World} (h : Live w) {f : Frame} {fs : List Frame}
    (hm : w.toClient = f :: fs) (n : Nat) (qs : List Nat) (a : Nat)
    (hl : w.toServer.countP Msg.isAuth = 0 → fs.countP Frame.isIdentity = 0 →
      ∀ q ∈ f.queries, q ∈ qs) : Live (Accounts.land { w with toClient := fs, waiting := n } qs a) := by
  have hq : ∀ x : Watch, (if x.query.any (qs.contains ·) then { x with copy := some a } else x).query
      = x.query := fun x => by split <;> rfl
  refine ⟨fun q hs => ?_, fun x hx q hxq => ?_,
    fun g hg => h.heard g (hm ▸ List.mem_cons_of_mem _ hg), fun x hx hn hg => ?_⟩
  · rcases h.held q hs with h2 | h2
    · exact Or.inl (land_held (w := { w with toClient := fs, waiting := n }) (Or.inr h2))
    · rcases due_rest hm h2 with h3 | ⟨h3, h4, h5⟩
      · exact Or.inr h3
      · exact Or.inl (land_held (w := { w with toClient := fs, waiting := n })
          (Or.inl (hl h3 h4 q h5)))
  · obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx
    rw [hq] at hxq
    obtain ⟨h1, h2⟩ := h.due y hy q hxq
    refine ⟨h1, ?_⟩
    split
    · exact Or.inl rfl
    · rename_i hc
      rcases h2 with h2 | h2
      · exact Or.inl h2
      · rcases due_rest hm h2 with h3 | ⟨h3, h4, h5⟩
        · exact Or.inr h3
        · exact absurd (by simp [hxq, hl h3 h4 q h5]) hc
  · obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hx
    split at hn
    · rename_i hc
      have hn : y.query = none := hn
      simp [hn] at hc
    · rename_i hc
      rw [ite_eq_right hc] at hg ⊢
      exact h.device y hy hn hg

/-- A frame discarded while a newer identity is outstanding. -/
theorem Live.discard {w : World} (h : Live w) {f : Frame} {fs : List Frame}
    (hm : w.toClient = f :: fs) (n : Nat)
    (hl : w.toServer.countP Msg.isAuth ≠ 0 ∨ fs.countP Frame.isIdentity ≠ 0) :
    Live { w with toClient := fs, waiting := n } := by
  have hdue : ∀ q, Due w q → Due { w with toClient := fs, waiting := n } q := fun q h2 => by
    rcases due_rest hm h2 with h3 | ⟨h3, h4, _⟩
    · exact h3
    · exact (hl.elim (· h3) (· h4)).elim
  exact ⟨fun q hq => (h.held q hq).imp id (hdue q),
    fun x hx q hxq => ⟨(h.due x hx q hxq).1, (h.due x hx q hxq).2.imp id (hdue q)⟩,
    fun g hg => h.heard g (hm ▸ List.mem_cons_of_mem _ hg), h.device⟩

theorem due_add {w : World} {q q' : Nat} (h : Due w q') :
    Due { w with subs := w.subs ++ [q], toServer := w.toServer ++ [.add q] } q' := by
  unfold Due at h ⊢
  simp only [List.mem_append, List.countP_append, List.countP_cons, List.countP_nil, Msg.isAuth,
    Bool.false_eq_true, ite_false, Nat.add_zero]
  exact h.imp Or.inl id

theorem Live.step {w : World} (hi : Inv w) (h : Live w) (e : Event) :
    Live (step w e) := by
  cases e with
  | sign p a again =>
    refine h.of_map (w' := setTok w p (.unread a (if again then none else some w.store))) id (List.map_id _).symm (fun _ => rfl)
      (fun _ _ => rfl) (fun x hx hn hg => h.device x hx hn ?_) ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
    by_cases e : x.provider = p
    · simp [views, setTok, e] at hg
    · simpa [views, setTok, e] using hg
  | name p =>
    simp only [Accounts.step]
    split
    · exact h.judge _ _
    · exact h
  | fail p =>
    simp only [Accounts.step]
    split
    · exact h.judge _ _
    · exact h
  | linked p a =>
    simp only [Accounts.step]
    split
    · exact h
    · exact h.judge _ _
  | wake q =>
    simp only [Accounts.step, subscribe]
    split
    · exact h
    · refine ⟨fun q' hq => ?_, fun x hx q' hxq => ?_, h.heard, h.device⟩
      · rcases List.mem_append.mp hq with hq | hq
        · exact (h.held q' hq).imp id due_add
        · rw [List.mem_singleton.mp hq]
          exact Or.inr (Or.inl (by simp))
      · obtain ⟨h1, h2⟩ := h.due x hx q' hxq
        exact ⟨List.mem_append_left _ h1, h2.imp id due_add⟩
  | opens p q =>
    have hdev : ∀ x ∈ w.watches ++ [opened w p q], x.query = none → views w x.provider →
        x.copy.isSome ∨ x.owed := by
      intro x hx hn hg
      rcases List.mem_append.mp hx with hx | hx
      · exact h.device x hx hn hg
      · rw [List.mem_singleton.mp hx] at hn ⊢
        have hn : q = none := hn
        simp [opened, hn]
    cases q with
    | none =>
      refine ⟨h.held, fun x hx q hxq => ?_, h.heard, hdev⟩
      · rcases List.mem_append.mp hx with hx | hx
        · exact h.due x hx q hxq
        · rw [List.mem_singleton.mp hx] at hxq; simp [opened] at hxq
    | some q =>
      simp only [Accounts.step, opens, subscribe]
      split
      · rename_i hs
        refine ⟨h.held, fun x hx q' hxq => ?_, h.heard, hdev⟩
        rcases List.mem_append.mp hx with hx | hx
        · exact h.due x hx q' hxq
        · rw [List.mem_singleton.mp hx] at hxq ⊢
          obtain rfl : q = q' := by simpa [opened] using hxq
          refine ⟨hs, ?_⟩
          cases hc : (opened w p (some q)).copy with
          | some _ => exact Or.inl rfl
          | none =>
            refine Or.inr ((h.held q hs).resolve_left fun ⟨ha, hp⟩ => ?_)
            have := (Option.or_eq_none_iff.mp hc).2
            simp only [ha, not_true_eq_false, and_false, ite_false] at this
            simp [this] at hp
      · refine ⟨fun q' hq => ?_, fun x hx q' hxq => ?_, h.heard, hdev⟩
        · rcases List.mem_append.mp hq with hq | hq
          · exact (h.held q' hq).imp id due_add
          · rw [List.mem_singleton.mp hq]
            exact Or.inr (Or.inl (by simp))
        · rcases List.mem_append.mp hx with hx | hx
          · obtain ⟨h1, h2⟩ := h.due x hx q' hxq
            exact ⟨List.mem_append_left _ h1, h2.imp id due_add⟩
          · rw [List.mem_singleton.mp hx] at hxq
            obtain rfl : q = q' := by simpa [opened] using hxq
            exact ⟨by simp, Or.inr (Or.inl (by simp))⟩
  | auth a =>
    suffices hdue : ∀ q, Due w q → Due (Accounts.step w (.auth a)) q from
      ⟨fun q hq => (h.held q hq).imp id (hdue q),
        fun x hx q hxq => ⟨(h.due x hx q hxq).1, (h.due x hx q hxq).2.imp id (hdue q)⟩,
        h.heard, h.device⟩
    intro q h2
    have hauth : (w.toServer ++ [Msg.auth a]).countP Msg.isAuth ≠ 0 := by simp [Msg.isAuth]
    rcases h2 with h2 | ⟨_, h2⟩ | ⟨_, f, hf, hq⟩
    · exact Or.inl (List.mem_append_left _ h2)
    · exact Or.inr (Or.inl ⟨hauth, h2⟩)
    · refine Or.inr (Or.inl ⟨hauth, h.heard f ?_ q hq⟩)
      clear hi h hauth
      revert hf
      show f ∈ tail w.toClient → f ∈ w.toClient
      generalize w.toClient = l
      induction l with
      | nil => exact id
      | cons g gs ih =>
        simp only [tail]
        split
        · exact fun hf => List.mem_cons_of_mem _ (ih hf)
        · exact id
  | serve =>
    simp only [Accounts.step, serve]
    split
    · exact h
    · rename_i q ms hm
      suffices hdue : ∀ q', Due w q' → Due
          { w with
            toServer := ms
            served := w.served ++ [q]
            toClient := w.toClient ++ [.answer q w.ident] } q' by
        refine ⟨fun q hq => (h.held q hq).imp id (hdue q),
          fun x hx q hxq => ⟨(h.due x hx q hxq).1, (h.due x hx q hxq).2.imp id (hdue q)⟩,
          ?_, h.device⟩
        intro f hf q' hq
        rcases List.mem_append.mp hf with hf | hf
        · exact List.mem_append_left _ (h.heard f hf q' hq)
        · rw [List.mem_singleton.mp hf] at hq
          exact List.mem_append_right _ hq
      · intro q' h2
        unfold Due at h2 ⊢
        rw [hm] at h2
        simp only [List.countP_cons, Msg.isAuth, Bool.false_eq_true, ite_false, Nat.add_zero,
          List.mem_cons, Msg.add.injEq] at h2 ⊢
        by_cases h0 : ms.countP Msg.isAuth = 0
        · rcases h2 with (rfl | h2) | ⟨h2, _⟩ | ⟨_, f, hf, hq⟩
          · exact Or.inr (Or.inr ⟨h0, .answer q' w.ident, by simp [tail_answer],
              by simp [Frame.queries]⟩)
          · exact Or.inl h2
          · exact absurd h0 h2
          · exact Or.inr (Or.inr ⟨h0, f, by rw [tail_answer]; exact List.mem_append_left _ hf, hq⟩)
        · rcases h2 with (rfl | h2) | ⟨_, h2⟩ | ⟨h2, _⟩
          · exact Or.inr (Or.inl ⟨h0, by simp⟩)
          · exact Or.inl h2
          · exact Or.inr (Or.inl ⟨h0, List.mem_append_left _ h2⟩)
          · exact absurd h2 h0
    · rename_i a ms hm
      suffices hdue : ∀ q', Due w q' → Due
          { w with
            toServer := ms
            ident := a
            toClient := w.toClient ++ [.identity a w.served] } q' by
        refine ⟨fun q hq => (h.held q hq).imp id (hdue q),
          fun x hx q hxq => ⟨(h.due x hx q hxq).1, (h.due x hx q hxq).2.imp id (hdue q)⟩,
          ?_, h.device⟩
        intro f hf q' hq
        rcases List.mem_append.mp hf with hf | hf
        · exact h.heard f hf q' hq
        · rw [List.mem_singleton.mp hf] at hq
          exact hq
      · intro q' h2
        unfold Due at h2 ⊢
        rw [hm] at h2
        simp only [List.countP_cons, Msg.isAuth, ite_true, List.mem_cons, reduceCtorEq,
          false_or] at h2 ⊢
        rcases h2 with h2 | ⟨_, h2⟩ | ⟨h2, _⟩
        · exact Or.inl h2
        · by_cases h0 : ms.countP Msg.isAuth = 0
          · exact Or.inr (Or.inr ⟨h0, .identity a w.served, by simp [tail_identity], h2⟩)
          · exact Or.inr (Or.inl ⟨h0, h2⟩)
        · exact h2.elim
  | recv =>
    simp only [Accounts.step, recv]
    split
    · exact h
    · rename_i q a fs hm
      have hc := hi.count
      rw [hm] at hc
      simp only [List.countP_cons, Frame.isIdentity, Bool.false_eq_true, ite_false,
        Nat.add_zero] at hc
      split
      · exact h.consume hm w.waiting [q] a (fun _ _ q' hq => hq)
      · rename_i h0
        have h0 : w.waiting ≠ 0 := h0
        exact h.discard hm w.waiting (by omega)
    · rename_i a qs fs hm
      have hc := hi.count
      rw [hm] at hc
      simp only [List.countP_cons, Frame.isIdentity, ite_true] at hc
      split
      · split
        · exact h.consume hm _ qs a (fun _ _ q' hq => hq)
        · exact Live.move _ _ _
      · rename_i h0
        exact h.discard hm _ (by omega)
  | move a holder => exact Live.move _ _ _
  | reconnect holder => exact Live.resession h.device holder
  | connect up =>
    exact h.of_map (w' := { w with online := up }) id (List.map_id _).symm (fun _ => rfl)
      (fun _ _ => rfl) (fun x hx hn hg => h.device x hx hn hg) ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
  | run x =>
    have hq : ∀ y, (runs w x y).query = y.query := fun y => by unfold runs; split <;> rfl
    refine ⟨h.held, fun y hy q hyq => ?_, h.heard, fun y hy hn hg => ?_⟩
    · obtain ⟨z, hz, rfl⟩ := List.mem_map.mp hy
      rw [hq] at hyq
      obtain ⟨h1, h2⟩ := h.due z hz q hyq
      refine ⟨h1, h2.imp (fun hc => ?_) id⟩
      unfold runs
      split
      · simp only
        split
        · rfl
        · exact hc
      · exact hc
    · obtain ⟨z, hz, rfl⟩ := List.mem_map.mp hy
      have hp : (runs w x z).provider = z.provider := by unfold runs; split <;> rfl
      rw [hp] at hg
      have hg : views w z.provider := hg
      unfold runs
      split
      · exact Or.inl (by simp)
      · exact h.device z hz ((hq z).symm.trans hn) hg

theorem live (es : List Event) : Live (run es) :=
  (run_induction (P := fun w => Inv w ∧ Live w) (fun _ => True)
    ⟨inv [], ⟨by simp, by simp, by simp, by simp⟩⟩
    (fun _ e _ h => ⟨h.1.step e, h.2.step h.1 e⟩) es (fun _ _ => trivial)).2

/-- **No watch waits for nothing**: without a copy, a hosted watch has a message on its way, and a
viewing device watch has a run owed. -/
theorem due (es : List Event) :
    ∀ x ∈ (run es).watches, x.copy = none →
      (∀ q, x.query = some q → (run es).toServer ≠ [] ∨ (run es).toClient ≠ []) ∧
      (x.query = none → views (run es) x.provider → x.owed) := by
  intro x hx hc
  refine ⟨fun q hq => ?_, fun hn hg => by simpa [hc] using (live es).device x hx hn hg⟩
  rcases ((live es).due x hx q hq).2 with h2 | h2 | ⟨h2, _⟩ | ⟨_, f, hf, _⟩
  · simp [hc] at h2
  · exact Or.inl (List.ne_nil_of_mem h2)
  · exact Or.inl fun e => by simp [e] at h2
  · exact Or.inr fun e => by simp [e, tail] at hf

theorem quiescent_shows (es : List Event)
    (hs : (run es).toServer = []) (hc : (run es).toClient = [])
    (ho : ∀ x ∈ (run es).watches, x.owed = false) :
    ∀ x ∈ (run es).watches, views (run es) x.provider → (shown (run es) x).isSome := by
  intro x hx hg
  unfold shown
  rw [ite_eq_left hg]
  cases e : x.copy with
  | some _ => rfl
  | none =>
    obtain ⟨h1, h2⟩ := due es x hx e
    cases hq : x.query with
    | some q => rcases h1 q hq with h1 | h1 <;> contradiction
    | none => exact absurd (ho x hx) (by simp [h2 hq hg])

/-! ## The traces of the old design -/

def view (es : List Event) : List (Option Nat) := (run es).watches.map (shown (run es))

/-- The deployment takes everything sent, and the driver everything answered. -/
def settle (n : Nat) : List Event := (List.replicate n [.serve, .recv]).flatten

/-- The store signed in as account `a`, by tab `p`. -/
def signed (p a : Nat) : List Event := [.sign p a, .name p, .auth a] ++ settle 4

/-- Tabs 1 (account 1, holding) and 2 (account 2) watch query 0. -/
def two : List Event :=
  signed 1 1 ++ [.sign 2 2, .name 2, .opens 1 (some 0), .opens 2 (some 0)] ++ settle 2

/-- `holder_switch_leaks`: an answer still on its way as tab 2 takes the socket lands for account 1
only. -/
theorem holder_switch_closed :
    view (two ++ [.opens 1 (some 7), .opens 2 (some 7), .serve, .recv, .auth 2]) =
      [some 1, none, some 1, none] ∧
    view (two ++ [.auth 2] ++ settle 4) = [none, some 2] := by decide

/-- `unread_lands`: an unread tab is not admitted, and reading it shows nothing of account 1. -/
theorem unread_closed :
    view (signed 1 1 ++ [.sign 2 2, .opens 1 (some 0), .opens 2 (some 0)] ++ settle 2) =
      [some 1, none] ∧
    view (signed 1 1 ++ [.sign 2 2, .opens 1 (some 0), .opens 2 (some 0)] ++ settle 2 ++
      [.name 2]) = [some 1, none] := by decide

/-- `unread_offline_stored`. -/
theorem unread_offline_closed :
    view (signed 1 1 ++ [.opens 1 (some 0)] ++ settle 2 ++
      [.connect false, .sign 3 2, .opens 3 (some 0), .name 3]) = [some 1, none] := by decide

/-- `holder_unread`: the socket takes an unread tab's token: account 1 sees nothing of account 2. -/
theorem holder_unread_closed :
    view (signed 1 1 ++ [.sign 2 2, .opens 1 (some 0)] ++ settle 2 ++ [.auth 2] ++ settle 3) =
      [none] := by decide

/-- `idle_keeps`: every tab signs out. -/
theorem idle_closed :
    view (two ++ [.sign 1 0, .name 1, .sign 2 0, .name 2, .move 0 0]) = [none, none] ∧
    view (two ++ [.sign 1 0, .name 1, .sign 2 0, .name 2, .move 0 0] ++ settle 3) =
      [some 0, some 0] := by decide

/-- `shared_transient`: the sibling's copy is held, not shown. -/
theorem shared_closed :
    view (two ++ [.sign 2 2, .name 2, .opens 2 (some 0)]) = [some 1, none, none] := by decide

/-- `committed_waits` and `woken_waits` of a watched query: the move asks every watch again. -/
theorem admitted_answered :
    view (two ++ [.wake 0, .auth 2] ++ settle 4) = [none, some 2] := by decide

/-- `sibling_waits`. -/
theorem sibling_closed :
    view (signed 1 1 ++ [.sign 2 1, .name 2, .opens 1 (some 0)] ++ settle 2 ++
      [.opens 2 (some 0)]) = [some 1, some 1] := by decide

/-- `local_dropped`: the run dropped while not admitted is owed again by admission. -/
theorem local_closed :
    let es := signed 1 1 ++ [.sign 2 2, .name 2, .opens 2 none,
      .run { provider := 2, query := none, owed := true }, .move 2 2]
    view (es ++ [.run { provider := 2, query := none, owed := true }]) = [some 2] := by decide

/-- `linked_leaks`: the link's refetch names account 2 for tab 1, offline. It keeps account 1's
copy held, and a watch it opens holds account 1's page. -/
theorem linked_closed :
    let es := signed 1 1 ++ [.opens 1 (some 0)] ++ settle 2 ++
      [.connect false, .linked 1 2, .opens 1 (some 0)]
    view es = [none, none] ∧ (run es).tok 1 = .read 2 (some 0) ∧ (run es).store = 1 := by
  decide

/-- `woken_waits_still`: the watch opened on a woken, answered query takes the stored page. -/
theorem woken_closed :
    view (signed 1 1 ++ [.wake 7] ++ settle 1 ++ [.opens 1 (some 7)]) = [some 1] := by decide

/-! ## A failed token read -/

/-- Offline, tab 3's first fetch throws: it sees account 1's rows, until the link names account 2. -/
theorem failed_sees :
    let es := signed 1 1 ++ [.opens 1 (some 0)] ++ settle 2 ++
      [.connect false, .sign 3 2, .opens 3 (some 0), .fail 3]
    view es = [some 1, some 1] ∧ view (es ++ [.linked 3 2]) = [some 1, none] := by decide

/-- `switched_failed_sees`: tab 1 read account 1, is set again, and the fetch throws. -/
theorem switched_failed_closed :
    view (signed 1 1 ++ [.opens 1 (some 0)] ++ settle 2 ++
      [.connect false, .sign 1 2 true, .fail 1]) = [none] := by decide

/-- Tab 3 is set to account 2, with or without a leader, and the next leader's provider 4 installs the
same source before its watch: it shows nothing. -/
def handover : List Event :=
  signed 1 1 ++ [.sign 3 1, .name 3, .opens 3 (some 0)] ++ settle 2 ++
    [.connect false, .sign 3 2 true, .fail 3]

theorem handover_closed :
    view (handover ++ [.sign 4 2 true, .fail 4, .opens 4 (some 0)]) = [none, none] := by decide

/-- Tab 3's first source refetches account 2's token. -/
def refetched : List Event :=
  signed 1 1 ++ [.sign 3 1, .name 3, .opens 3 (some 0)] ++ settle 2 ++ [.connect false, .linked 3 2]

/-- The page posts the request again, `again`: the next leader's provider 4 replays it. -/
theorem refetched_handover_closed :
    view (refetched ++ [.sign 4 2 true, .fail 4, .opens 4 (some 0)]) = [none, none] := by decide

/-- The store moves from the account tab 3's source opened on: it loads, and shows again only back on
that account. -/
def moved : List Event :=
  signed 1 1 ++ [.sign 3 1, .fail 3, .opens 3 (some 0)] ++ settle 2 ++ [.move 2 2] ++ settle 3

theorem moved_failed_closed :
    view moved = [none] ∧ view (moved ++ [.move 1 1] ++ settle 3) = [some 1] := by decide

/-! ## What the design does not close -/

/-- The same source handed on still `opening` shows account 2's rows. -/
theorem replayed_opening_sees : view (moved ++ [.sign 3 1, .fail 3]) = [some 2] := by decide

/-! ## Order the design depends on -/

/-- The partition written before the copies are dropped: tab 2 is admitted over account 1's held
copy. `Identity::sync` drops them (`Watches::emptied`) before `verify`. -/
theorem admit_before_drop_leaks :
    let w := { run two with store := 2 }
    w.watches.map (shown w) = [none, some 1] := by
  decide

end Embedded.Accounts
