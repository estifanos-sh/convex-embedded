/-!
# A peer link's life

What becomes of one link of a session (`docs/spec/sync/peers.yaml`) from its dial or its accept
until it ends: one state union (`State`) and one total step (`step`), the machine the endpoint's
port (`crates/endpoint/src/peer.rs`, held by the endpoint through the handshake and by the core's
session from the link's open, `crates/kernel/src/session.rs`) is.

The endpoint decides the handshake (Gated, Dialed): a link whose far end proves no key, or
another than the one dialed, is refused `identity`; one on another schema negotiates the short
offer, which the acceptor refuses `schema` as its handshake completes and the dialer once its
handshake is confirmed; a resumed dial whose early bytes the far end discarded is lost; any other
opens. A dialer hears every end of its link; an acceptor hears none of a link it refused before
the link opened (Gated). The core's session takes the opened link (Members): a link no session
stands for, or the second link to a member that the greater key dialed, is closed; one to a key
no member holds is refused `identity`; one to a member the account log removed is counted and
refused `identity`; a member's is counted and sends `hello`. The link machine refuses `identity`
a `hello` whose chains differ from what this end holds (Chain) and a frame its author did not sign
(Signed), `limit` a message past the bound (`docs/spec/runtime/limits/`), closes a stream that does
not decode, refuses `identity` every link to a device the account log removed (Members), and is
let go of a link closed for another to its member, or when the session closes; each end the core
hears reports its refusal's reason, until a link opens, and uncounts a counted link.

An event a state does not take changes nothing and does nothing, as a link the endpoint gave its
end takes no more of it.

The theorems are what Gated, Members and Link ask of it: a link's end is given at most once
(`ended_once`); an acceptor gives no end of a link it refused before it opened (`acceptor_silent`);
only a member's admission sends `hello` (`hello_member`); every link the device refuses or closes
once it holds it is let go of in the same step, so frames waiting on it keep waiting and records
handed over it come back (`refused_parts`); every counted link that ends is uncounted
(`counted_uncounted`); and a dial that ends before its link opens frees its key, and only such a
step does (`dial_freed`, `undial_dialer`: Dialed). `step` is a function, so the outcome is deterministic.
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
no key, or another than the one dialed; the short offer, another schema; a resumed dial's early
bytes discarded; its early stream discarded with nothing written; proven. -/
inductive Connected where
  | unproven
  | short
  | discarded
  | rewound
  | proven
deriving DecidableEq, Repr

/-- What the core's session makes of an opened link, in the order it decides (Members): no
session stands for it, or another link to its member stands that this one yields to; its key is
no member's; its member is one the account log removed; a member's. -/
inductive Admit where
  | spare
  | stranger
  | exiled
  | member
deriving DecidableEq, Repr

/-- What a far end's `hello` names against this end (Chain): an author's chain this end holds
otherwise, or nothing it holds otherwise. -/
inductive Hello where
  | forked
  | held
deriving DecidableEq, Repr

/-- What the link machine refuses of a stream: a frame its author did not sign (Signed), a
message past the bound, bytes that do not decode. -/
inductive Fault where
  | forged
  | oversize
  | garbled
deriving DecidableEq, Repr

inductive Event where
  /-- The endpoint's handshake completed. -/
  | connected (c : Connected)
  /-- The dialer's handshake is confirmed. -/
  | confirmed
  /-- The core's session takes the opened link. -/
  | admit (a : Admit)
  /-- The far end's `hello` arrived. -/
  | hello (h : Hello)
  | fault (f : Fault)
  /-- The account log removed the link's device. -/
  | removed
  /-- Another link to its member opened, and this one yields to it. -/
  | supersede
  /-- The session closes. -/
  | shut
  /-- The link ended, and the endpoint gave its end. -/
  | ended (e : Ended)
deriving DecidableEq, Repr

inductive State where
  /-- Its handshake is in flight. -/
  | handshake (s : Side)
  /-- A dialer on the short offer, which refuses it once its handshake is confirmed. -/
  | withheld
  /-- The endpoint opened it; the core's session has not taken it. -/
  | opened (s : Side)
  /-- This end closed or refused it before the session counted it, or no longer counts it. -/
  | refusing
  /-- A member's, counted, its `hello` sent, the far end's not yet arrived. -/
  | linked
  /-- The far end's `hello` held. -/
  | greeted
  /-- Counted, and this end refused or closed it. -/
  | leaving
  /-- Its session closed. -/
  | orphan
  /-- Its end given. -/
  | ended
  /-- An acceptor's link refused before it opened, which gives no end. -/
  | dropped
deriving DecidableEq, Repr

inductive Effect where
  /-- The link closes under the refusal's code. -/
  | refuse (r : Refusal)
  /-- The link closes lost. -/
  | lose
  /-- The dialer's early stream is opened again. -/
  | rewind
  /-- The endpoint gives the link's open. -/
  | open
  /-- The endpoint gives the link's end. -/
  | ended (e : Ended)
  /-- The session reports the refusal's reason until a link opens. -/
  | report (r : Refusal)
  | close
  /-- The session counts the link among its member links, which clears its reported refusal. -/
  | count
  | uncount
  /-- The link machine takes the link: `hello` and what follows it. -/
  | hello
  /-- The far end's `hello` is held: the verdicts and undecided records go to it. -/
  | replay
  /-- The link machine lets go of the link: its waiting frames keep waiting, the records handed
  over it come back, and its close is noted. -/
  | part
  /-- The session's dial of the link's key is over: its key may be dialed again (Dialed). -/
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
  | s, .discarded => let (t, fx) := gone s .lost; (t, .lose :: fx)
  | s, .rewound => (.opened s, [.rewind, .open])
  | s, .proven => (.opened s, [.open])

/-- docs/spec/sync/peers.yaml, Members. -/
def admitted : Admit → State × List Effect
  | .spare => (.refusing, [.close])
  | .stranger => (.refusing, [.refuse .identity])
  | .exiled => (.leaving, [.count, .refuse .identity])
  | .member => (.linked, [.count, .hello])

def Fault.effect : Fault → Effect
  | .forged => .refuse .identity
  | .oversize => .refuse .limit
  | .garbled => .close

def step : State → Event → State × List Effect
  | .handshake s, .connected c => connected s c
  | .handshake s, .ended e => gone s e
  | .withheld, .confirmed =>
    (.ended, [.refuse .schema, .ended (.refused .schema), .report .schema, .undial])
  | .withheld, .ended e => gone .dialed e
  | .opened _, .admit a => admitted a
  | .opened _, .ended e => (.ended, .ended e :: e.report)
  | .linked, .hello .held | .greeted, .hello .held => (.greeted, [.replay])
  | .linked, .hello .forked | .greeted, .hello .forked => (.leaving, [.refuse .identity, .part])
  | .linked, .fault f | .greeted, .fault f => (.leaving, [f.effect, .part])
  | .linked, .removed | .greeted, .removed => (.leaving, [.refuse .identity, .part])
  | .linked, .supersede | .greeted, .supersede => (.refusing, [.uncount, .close, .part])
  | .leaving, .supersede => (.refusing, [.uncount, .close])
  | .linked, .shut | .greeted, .shut | .leaving, .shut => (.orphan, [.close])
  | .refusing, .shut => (.orphan, [])
  | .linked, .ended e | .greeted, .ended e => (.ended, .ended e :: e.report ++ [.uncount, .part])
  | .leaving, .ended e => (.ended, .ended e :: e.report ++ [.uncount])
  | .refusing, .ended e => (.ended, .ended e :: e.report)
  | .orphan, .ended e => (.ended, [.ended e])
  | s, _ => (s, [])

/-! ## Laws -/

def State.counted : State → Bool
  | .linked | .greeted | .leaving => true
  | _ => false

def Effect.isEnded : Effect → Bool
  | .ended _ => true
  | _ => false

/-- A step that gives the link's end leaves it where nothing gives another. -/
theorem ended_once (s : State) (e : Event) (h : ((step s e).2.any Effect.isEnded) = true) :
    (step s e).1 = .ended ∧ ∀ e', (step .ended e').2 = [] := by
  refine ⟨?_, fun e' => by cases e' <;> rfl⟩
  cases s <;> cases e <;> (try rename_i x; cases x) <;> (try rename_i x y; cases x <;> cases y) <;>
    (try rename_i x; cases x) <;>
    simp_all [step, connected, gone, admitted, Ended.report, Effect.isEnded, Fault.effect]

/-- An acceptor gives no end of a link it refused before the link opened (Gated). -/
theorem acceptor_silent (e : Event) :
    ((step (.handshake .accepted) e).2.any Effect.isEnded) = false := by
  cases e <;> (try rename_i x; cases x) <;> (try rename_i x; cases x) <;>
    simp [step, connected, gone, Effect.isEnded]

/-- Only a member's admission sends `hello`. -/
theorem hello_member (s : State) (e : Event) (h : Effect.hello ∈ (step s e).2) :
    e = .admit .member := by
  cases s <;> cases e <;> (try rename_i x; cases x) <;> (try rename_i x y; cases x <;> cases y) <;>
    (try rename_i x; cases x) <;>
    simp_all [step, connected, gone, admitted, Ended.report, Fault.effect]

/-- A link the device holds and refuses, closes or yields is let go of in the same step: none is
refused and kept (Link: its waiting frames keep waiting). -/
theorem refused_parts (s : State) (e : Event) (hs : s = .linked ∨ s = .greeted)
    (h : (step s e).1 = .leaving ∨ (step s e).1 = .refusing ∨ (step s e).1 = .ended) :
    Effect.part ∈ (step s e).2 := by
  rcases hs with rfl | rfl <;> cases e <;> (try rename_i x; cases x) <;>
    (try rename_i x; cases x) <;> simp_all [step, Ended.report, Fault.effect]

/-- Every counted link that stops being counted, its session still open, is uncounted. -/
theorem counted_uncounted (s : State) (e : Event) (hs : s.counted = true)
    (h : (step s e).1.counted = false) (h' : (step s e).1 ≠ .orphan) :
    Effect.uncount ∈ (step s e).2 := by
  cases s <;> simp [State.counted] at hs <;> cases e <;> (try rename_i x; cases x) <;>
    (try rename_i x; cases x) <;> simp_all [step, State.counted, Ended.report, Fault.effect]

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
    simp_all [step, connected, gone, admitted, Ended.report, Fault.effect]

end Embedded.Peer
