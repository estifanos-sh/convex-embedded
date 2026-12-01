import Embedded.Remint

/-!
# A record taken between peers: one record at an author's counter on every member

The executable model of `docs/spec/sync/reclaim.yaml, Peered`, beside
`docs/spec/sync/reclaim.yaml, Taken` (`Embedded.Remint`). An author frames its records to the
other members of a session before the deployment runs them. A power cut can take back a record
the author framed (`storage/durability.md, Commit`), and the author's next record takes its
counter again; a rotation (`sync/reclaim.Rotate`) moves the author's records to a fresh writer,
whose counters start again at 0. Either way a member can be handed two records at one counter
of one author.

A record a frame carries is its writer and its Lamport stamp (`sync/peers.Stamp`): a record's
frame takes its stamp once, at its first send, and two records of one writer at one counter are
framed apart, the later past the earlier's stamp or under another writer, so the three
together name it. A member places a
frame at a counter it holds nothing at; at a counter it holds a record at, the arriving one
stands only above the held one, by stamp then writer, and the held one leaves pending as a
released record does (`sync/peers.Released`). Placement is then a join: every member holds one
record at a counter whatever order and however often the frames reach it (`place_comm`,
`place_idem`, `orders`). A member never runs a record: the deployment runs what the author
pushes, once (`Embedded.Remint.lost_then_once`), and a placed record leaves pending once its
author's status decides its counter, the landing's head showing what ran there (`released`).
-/

namespace Embedded.PeerRemint

/-- A frame: the counter its author's record took, the writer it went under, its stamp. -/
structure Frame where
  counter : Nat
  writer : Nat
  stamp : Nat
deriving DecidableEq, Repr

/-- The order two records at one counter stand in: by stamp, then writer. -/
def Frame.above (f g : Frame) : Bool :=
  g.stamp < f.stamp || (g.stamp == f.stamp && g.writer < f.writer)

/-- A member's placed records, one slot per counter of one author. -/
abbrev Member := List (Option Frame)

def empty (n : Nat) : Member := List.replicate n none

/-- `f` placed: at a free counter it stands; over a held one it stands only above it. -/
def place (m : Member) (f : Frame) : Member :=
  match m[f.counter]? with
  | some (some held) => if f.above held then m.set f.counter (some f) else m
  | _ => m.set f.counter (some f)

def places (m : Member) (fs : List Frame) : Member := fs.foldl place m

/-- Its author's status decided its counters through `through`: those leave pending. -/
def release (m : Member) (through : Nat) : Member :=
  m.mapIdx fun i f => if i ≤ through then none else f

/-- Every frame over two counters, two writers and three stamps. -/
def frames : List Frame :=
  (List.range 2).flatMap fun c => (List.range 2).flatMap fun w =>
    (List.range 3).map fun s => ⟨c, w, s⟩

/-! ## Laws -/

set_option maxRecDepth 100000 in
/-- Two frames reach a member in either order alike. -/
theorem place_comm :
    ∀ f ∈ frames, ∀ g ∈ frames, places (empty 2) [f, g] = places (empty 2) [g, f] := by
  decide +kernel

set_option maxRecDepth 100000 in
/-- A frame placed again places nothing. -/
theorem place_idem :
    ∀ f ∈ frames, ∀ g ∈ frames, places (empty 2) [f, g, f] = places (empty 2) [f, g] ∧
      places (empty 2) [f, f] = places (empty 2) [f] := by
  decide +kernel

set_option maxRecDepth 100000 in
/-- Three frames reach two members in two orders, and both hold one record at each counter. -/
theorem orders :
    ∀ f ∈ frames, ∀ g ∈ frames, ∀ h ∈ frames,
      places (empty 2) [f, g, h] = places (empty 2) [h, g, f] ∧
        places (empty 2) [f, g, h] = places (empty 2) [g, h, f] := by
  decide +kernel

/-- The owner's scenario between peers: the author frames `W` at counter 0 (stamp 1), a cut
takes it back, and `W′` takes the counter (stamp 2); the deployment answers `W′` `taken`, which
the rotation moves to a fresh writer at counter 0, its frame's stamp kept. -/
def W : Frame := ⟨0, 0, 1⟩
def W' : Frame := ⟨0, 0, 2⟩
def moved : Frame := ⟨0, 1, 2⟩

/-- Every member holds one record at the counter whichever of the three reached it first, and
none once the author's status decides it: what ran there, `W` and `W′` once each
(`Embedded.Remint.lost_runs_once`), is the landing's. -/
theorem released :
    places (empty 1) [W, W', moved] = [some moved] ∧
      places (empty 1) [moved, W', W] = [some moved] ∧
      places (empty 1) [W', W] = [some W'] ∧
      release (places (empty 1) [W, W']) 0 = [none] ∧
      (Embedded.Remint.run true Embedded.Remint.start
        (Embedded.Remint.lost ++ [.push, .push])).log = [Embedded.Remint.W, Embedded.Remint.W'] := by
  decide

end Embedded.PeerRemint
