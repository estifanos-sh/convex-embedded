/-!
# A peer link's handshake

What becomes of one peer link (`docs/spec/sync/peers.yaml`) from its dial or its accept until it
opens or ends: one state union (`State`) and one total step (`step`), the machine the endpoint's
port (`crates/endpoint/src/peer.rs`) is.

The endpoint decides the handshake (Gated, Dialed): a link whose far end proves no key, or
another than the one dialed, is refused `identity`; one on another schema negotiates the short
offer, which the acceptor refuses `schema` as its handshake completes and the dialer once its
handshake is confirmed; any other opens, and the scopes take it (Room). A dialer hears every end
of its link; an acceptor hears none of a link it refused before the link opened (Gated).

An event a state does not take changes nothing and does nothing, as a link the endpoint gave its
end takes no more of it.

The theorems are what Gated and Dialed ask of it: a link's end is given at most once
(`ended_once`); an acceptor gives no end of a link it refused before it opened (`acceptor_silent`);
and a dial that ends before its link opens frees its key, and only such a step does (`dial_freed`,
`undial_dialer`). `step` is a function, so the outcome is deterministic.
-/

namespace Embedded.Peer

/-- Whether this end dialed the link or accepted it. -/
inductive Side where
  | dialed
  | accepted
deriving DecidableEq, Repr

/-- The reasons of `EMBEDDED_PEER_REFUSED` (Gated; errors/codes.yaml, PeerRefused). -/
inductive Refusal where
  | contract
  | schema
  | identity
  | limit
deriving DecidableEq, Repr

/-- Why a link ended: closed by either end, QUIC's idle deadline, refused, or lost. -/
inductive Ended where
  | closed
  | idle
  | refused (r : Refusal)
  | lost
deriving DecidableEq, Repr

/-- What the handshake proved as it completed, in the order the endpoint decides (Gated, Dialed):
no key, or another than the one dialed; the short offer, another schema; proven. -/
inductive Connected where
  | unproven
  | short
  | proven
deriving DecidableEq, Repr

inductive Event where
  /-- The endpoint's handshake completed. -/
  | connected (c : Connected)
  /-- The dialer's handshake is confirmed. -/
  | confirmed
  /-- The link ended, and the endpoint gave its end. -/
  | ended (e : Ended)
deriving DecidableEq, Repr

inductive State where
  /-- Its handshake is in flight. -/
  | handshake (s : Side)
  /-- A dialer on the short offer, which refuses it once its handshake is confirmed. -/
  | withheld
  /-- The endpoint opened it. -/
  | opened (s : Side)
  /-- Its end given. -/
  | ended
  /-- An acceptor's link refused before it opened, which gives no end. -/
  | dropped
deriving DecidableEq, Repr

inductive Effect where
  /-- The link closes under the refusal's code. -/
  | refuse (r : Refusal)
  /-- The endpoint gives the link's open. -/
  | open
  /-- The endpoint gives the link's end. -/
  | ended (e : Ended)
  /-- The refusal's reason, reported until a link opens. -/
  | report (r : Refusal)
  /-- The dial of the link's key is over: its key may be dialed again (Dialed). -/
  | undial
deriving DecidableEq, Repr

def Ended.report : Ended → List Effect
  | .refused r => [.report r]
  | _ => []

/-- What a link's end gives: a dialer's end always, and with it the end of its dial, an acceptor's
none before it opened (Gated, Dialed). -/
def gone : Side → Ended → State × List Effect
  | .dialed, e => (.ended, .ended e :: e.report ++ [.undial])
  | .accepted, _ => (.dropped, [])

/-- docs/spec/sync/peers.yaml, Gated, Dialed. -/
def connected : Side → Connected → State × List Effect
  | s, .unproven => let (t, fx) := gone s (.refused .identity); (t, .refuse .identity :: fx)
  | .dialed, .short => (.withheld, [])
  | .accepted, .short => (.dropped, [.refuse .schema])
  | s, .proven => (.opened s, [.open])

def step : State → Event → State × List Effect
  | .handshake s, .connected c => connected s c
  | .handshake s, .ended e => gone s e
  | .withheld, .confirmed =>
    (.ended, [.refuse .schema, .ended (.refused .schema), .report .schema, .undial])
  | .withheld, .ended e => gone .dialed e
  | .opened _, .ended e => (.ended, .ended e :: e.report)
  | s, _ => (s, [])

/-! ## Laws -/

def Effect.isEnded : Effect → Bool
  | .ended _ => true
  | _ => false

/-- A step that gives the link's end leaves it where nothing gives another. -/
theorem ended_once (s : State) (e : Event) (h : ((step s e).2.any Effect.isEnded) = true) :
    (step s e).1 = .ended ∧ ∀ e', (step .ended e').2 = [] := by
  refine ⟨?_, fun e' => by cases e' <;> rfl⟩
  cases s <;> cases e <;> (try rename_i x; cases x) <;> (try rename_i x y; cases x <;> cases y) <;>
    (try rename_i x; cases x) <;>
    simp_all [step, connected, gone, Ended.report, Effect.isEnded]

/-- An acceptor gives no end of a link it refused before the link opened (Gated). -/
theorem acceptor_silent (e : Event) :
    ((step (.handshake .accepted) e).2.any Effect.isEnded) = false := by
  cases e <;> (try rename_i x; cases x) <;> (try rename_i x; cases x) <;>
    simp [step, connected, gone, Effect.isEnded]

/-- A dialer whose handshake ends in any way, confirmed or not, frees its key for the next dial. -/
theorem dial_freed (s : State) (e : Event) (hs : s = .handshake .dialed ∨ s = .withheld)
    (h : (step s e).1 = .ended) : Effect.undial ∈ (step s e).2 := by
  rcases hs with rfl | rfl <;> cases e <;> (try rename_i x; cases x) <;>
    (try rename_i x; cases x) <;> simp_all [step, connected, gone, Ended.report]

/-- Only a dialer's handshake gives `undial`: an opened link already freed its key. -/
theorem undial_dialer (s : State) (e : Event) (h : Effect.undial ∈ (step s e).2) :
    s = .handshake .dialed ∨ s = .withheld := by
  cases s <;> cases e <;> (try rename_i x; cases x) <;> (try rename_i x y; cases x <;> cases y) <;>
    (try rename_i x; cases x) <;>
    simp_all [step, connected, gone, Ended.report]

/-! ## Tree

docs/spec/sync/peers.yaml, Tree: the link set's minimum spanning forest, recomputed whole
(`kruskal`) or kept as one link joins or leaves the set (`Forest.toggle`): a joining link that
closes a cycle replaces the heaviest tree link on it when it is lighter (the cycle rule), a
leaving tree link is replaced by the lightest set link across the cut it opens (the cut rule).
A note moves at most one link of the set, so a kept forest equal to the recomputed one before a
toggle is equal after it, over every link set of four members, every link and three weight
orders (`kept_kruskal`), and by induction over every sequence of notes from the empty set. The
weight order breaks ties by the link's ends, as the port's `(fnv, low, high)` does, so it is total
and the forest is unique.
-/

namespace Tree

/-- A link by its two members, the lesser first. -/
abbrev Edge := Nat × Nat

/-- The order of a link under a weight `w`: the weight first, then its ends (each below 100). -/
def rank (w : Edge → Nat) (e : Edge) : Nat := w e * 10000 + e.1 * 100 + e.2

def insertBy (k : Edge → Nat) (e : Edge) : List Edge → List Edge
  | [] => [e]
  | f :: fs => if k e ≤ k f then e :: f :: fs else f :: insertBy k e fs

def sortBy (k : Edge → Nat) : List Edge → List Edge
  | [] => []
  | e :: es => insertBy k e (sortBy k es)

/-- One round of the walk over `es`: each link with one end seen adds the other. -/
def grow (es : List Edge) (seen : List Nat) : List Nat :=
  es.foldl (fun s e =>
    if s.contains e.1 && !s.contains e.2 then e.2 :: s
    else if s.contains e.2 && !s.contains e.1 then e.1 :: s
    else s) seen

/-- The members `a` reaches over `es`, itself among them. -/
def reach (es : List Edge) (a : Nat) : List Nat := Nat.repeat (grow es) (es.length + 1) [a]

def connected (es : List Edge) (a b : Nat) : Bool := (reach es a).contains b

/-- Kruskal's: the links in order, each kept that joins two parts. -/
def kruskal (w : Edge → Nat) (set : List Edge) : List Edge :=
  (sortBy (rank w) set).foldl (fun t e => if connected t e.1 e.2 then t else e :: t) []

/-- The lightest of `es`, the first under the order. -/
def least (w : Edge → Nat) (es : List Edge) : Option Edge := (sortBy (rank w) es).head?

/-- The heaviest of `es`. -/
def most (w : Edge → Nat) (es : List Edge) : Option Edge := (sortBy (rank w) es).getLast?

structure Forest where
  set : List Edge
  tree : List Edge

/-- The cycle rule: `e` joins the set; across two parts it joins the tree, else it replaces the
heaviest tree link on its path when it is lighter. -/
def Forest.insert (w : Edge → Nat) (f : Forest) (e : Edge) : Forest :=
  let set := e :: f.set
  if !connected f.tree e.1 e.2 then ⟨set, e :: f.tree⟩
  else
    let path := f.tree.filter (fun g => !connected (f.tree.erase g) e.1 e.2)
    match most w path with
    | some g => if rank w e < rank w g then ⟨set, e :: f.tree.erase g⟩ else ⟨set, f.tree⟩
    | none => ⟨set, f.tree⟩

/-- The cut rule: `e` leaves the set; a tree link is replaced by the lightest set link with one end
on its first end's side of the cut. -/
def Forest.remove (w : Edge → Nat) (f : Forest) (e : Edge) : Forest :=
  let set := f.set.erase e
  if !f.tree.contains e then ⟨set, f.tree⟩
  else
    let tree := f.tree.erase e
    let side := reach tree e.1
    match least w (set.filter (fun g => side.contains g.1 != side.contains g.2)) with
    | some g => ⟨set, g :: tree⟩
    | none => ⟨set, tree⟩

/-- One note moves link `e` into or out of the set. -/
def Forest.toggle (w : Edge → Nat) (f : Forest) (e : Edge) : Forest :=
  if f.set.contains e then f.remove w e else f.insert w e

def flip (set : List Edge) (e : Edge) : List Edge :=
  if set.contains e then set.erase e else e :: set

def same (xs ys : List Edge) : Bool :=
  xs.length == ys.length && xs.all ys.contains && ys.all xs.contains

def subsets : List Edge → List (List Edge)
  | [] => [[]]
  | e :: es => let rest := subsets es; rest ++ rest.map (e :: ·)

/-- Every link among four members. -/
def links : List Edge := [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]

/-- Three weight orders: the ends' order, its reverse, and a scramble. -/
def weights : List (Edge → Nat) :=
  [fun _ => 0, fun e => 10 - e.1 - e.2 * 2, fun e => (e.1 * 7 + e.2 * 13) % 5]

/-- A kept forest stays the recomputed one through any note. -/
theorem kept_kruskal :
    weights.all (fun w => (subsets links).all (fun s => links.all (fun e =>
      same (Forest.toggle w ⟨s, kruskal w s⟩ e).tree (kruskal w (flip s e))))) = true := by
  decide

/-- The member next to `a` toward `b` on the forest `t`: the neighbour from which `b` is reached
without crossing back. -/
def toward (t : List Edge) (a b : Nat) : Option Nat :=
  (t.filterMap (fun e => if e.1 == a then some e.2 else if e.2 == a then some e.1 else none)).find?
    (fun n => n == b || connected (t.erase (min a n, max a n)) n b)

/-- One walk from `a`: each member it reaches with the neighbour of `a` its path leaves by. -/
def hops (t : List Edge) (a : Nat) : List (Nat × Nat) :=
  let first := t.filterMap (fun e => if e.1 == a then some e.2 else if e.2 == a then some e.1 else none)
  first.foldl (fun out n =>
    out ++ ((reach (t.erase (min a n, max a n)) n).map (fun m => (m, n)))) []

def forests : List (List Edge) := (subsets links).filter (fun s => same (kruskal (fun _ => 0) s) s)

/-- One walk from an end gives each member's first hop, as a walk toward each does. -/
theorem hops_toward :
    forests.all (fun t => [0, 1, 2, 3].all (fun a => [0, 1, 2, 3].all (fun b =>
      b == a || toward t a b == ((hops t a).find? (·.1 == b)).map (·.2)))) = true := by
  decide

end Tree

end Embedded.Peer
