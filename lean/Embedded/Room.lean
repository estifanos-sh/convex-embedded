import Embedded.Register
import Embedded.Peer

/-!
# A room: a session between people, rooted in a space's keyring

The executable model of the room rules in `docs/spec/sync/peers.yaml` (Room, Projected, Fingers)
that do not need a frame's rank; `RoomOrder.lean` models Ranked, Checked and Placed,
`RoomSwitch.lean` the switch, the snapshot, Superseded and Leased, `RoomPin.lean` the keyrings'
pins, `RoomJoin.lean` the invites and `RoomRemove.lean` removal.

* **Catch-up** (`stream_inv`, `drained_whole`, `once_misses`): a write during a take reaches the
  far end (iroh-willow issue 33).
* **Admission** against an attacker writing log entries (`injected_refused`, `foreign_from_logs`,
  `directory_free`, `removed_dropped`).
* **Invites against a Dolev–Yao party** (`key_secret`, `forge_needs_key`,
  `deployment_cannot_invite`, `token_unlinked`, `log_reader_cannot_invite`).
* **Disclosure** (`crossing_allowed`, `projected_closed`, `stranger_nothing`, `stale_crosses`,
  `heard_withholds`): the frames that reach a member's end are the room's projection by the row's
  room as the deployment answered it or its author's own write set it, and a body among them
  crosses only by lease (`RoomSwitch.lean`, `lease_edit_exact`); an end that has not heard a
  `Remove` still crosses.
* **Fingers** (`successor_cycle`, `fingers_live`, `join_local`): Chord's fingers by hash place keep
  a room's links joined around a withholding coalition, and a join moves only the fingers of its gap.
* **No loss** (`retracted`, `forged_verdict_ignored`, `own_verdict_ignored`, `kept_grows`,
  `own_kept`).

Keys, roots, accounts, secrets and frames are small numbers.
-/

namespace Embedded
namespace Room

variable {V : Type}

/-! ## Catch-up: a write during a take reaches the far end -/

/-- One author's frames over one link: what the sender holds (turns, in order), what it queued
on the stream and the far end has not yet taken, and what the far end took past its vector. -/
structure Link where
  held : List Nat
  queue : List Nat
  got : List Nat
deriving DecidableEq, Repr

inductive Ev where
  | write (t : Nat)
  | deliver
deriving DecidableEq, Repr

/-- peers.yaml, Link: the take streams what the sender holds past the far end's vector `v`, then
each frame of the author as the sender places it. -/
def take (held : List Nat) (v : Nat) : Link := ⟨held, held.filter (fun x => decide (v < x)), []⟩

def Link.step (v : Nat) (l : Link) : Ev → Link
  | .write t => { l with held := l.held ++ [t], queue := l.queue ++ [t].filter (fun x => decide (v < x)) }
  | .deliver => match l.queue with
    | [] => l
    | x :: xs => { l with queue := xs, got := l.got ++ [x] }

def Link.run (v : Nat) (l : Link) (es : List Ev) : Link := es.foldl (Link.step v) l

def Link.Inv (v : Nat) (l : Link) : Prop := l.got ++ l.queue = l.held.filter (fun x => decide (v < x))

theorem take_inv (held : List Nat) (v : Nat) : (take held v).Inv v := by
  simp [take, Link.Inv]

theorem step_inv (v : Nat) (l : Link) (e : Ev) (h : l.Inv v) : (l.step v e).Inv v := by
  cases e with
  | write t =>
    simp only [Link.step, Link.Inv] at h ⊢
    rw [List.filter_append, ← h, List.append_assoc]
  | deliver =>
    simp only [Link.step]
    rcases hq : l.queue with _ | ⟨x, xs⟩
    · simpa [hq] using h
    · simp only [Link.Inv, hq] at h ⊢
      simpa [List.append_assoc] using h

/-- **Stream invariant.** Through any interleaving of writes and deliveries after a take, what
the far end took and what is in flight are exactly the sender's frames past the far end's
vector. -/
theorem stream_inv (v : Nat) : ∀ (es : List Ev) (l : Link), l.Inv v → (l.run v es).Inv v
  | [], _, h => h
  | e :: es, l, h => stream_inv v es (l.step v e) (step_inv v l e h)

/-- **Drained whole.** Once the stream holds nothing in flight, the far end holds every frame the
sender holds past its vector, those written during catch-up included. -/
theorem drained_whole (v : Nat) (held : List Nat) (es : List Ev)
    (hq : ((take held v).run v es).queue = []) :
    ((take held v).run v es).got = ((take held v).run v es).held.filter (fun x => decide (v < x)) := by
  have := stream_inv v es (take held v) (take_inv held v)
  simpa [Link.Inv, hq] using this

/-- A reconcile-once round: the take's snapshot, and nothing written after it. -/
def Link.stepOnce (l : Link) : Ev → Link
  | .write t => { l with held := l.held ++ [t] }
  | .deliver => match l.queue with
    | [] => l
    | x :: xs => { l with queue := xs, got := l.got ++ [x] }

/-- A write during the round is held by the sender and never reaches the far end, though the
round drains (iroh-willow issue 33). -/
theorem once_misses :
    let l := [Ev.deliver, .write 3, .deliver, .deliver].foldl Link.stepOnce (take [1, 2] 0)
    l.queue = [] ∧ 3 ∈ l.held ∧ 3 ∉ l.got ∧
    ((take [1, 2] 0).run 0 [Ev.deliver, .write 3, .deliver, .deliver]).got = [1, 2, 3] := by
  decide

/-! ## Admission: a room's keys come from verified logs only -/

/-- An account log entry: the add or remove of a device key, signed by `signer`. -/
inductive AEntry where
  | add (key signer : Nat)
  | remove (key signer : Nat)
deriving DecidableEq, Repr

def AEntry.signer : AEntry → Nat
  | .add _ s => s
  | .remove _ s => s

def AEntry.added : AEntry → Option Nat
  | .add k _ => some k
  | .remove _ _ => none

/-- One entry over the devices a log names: admitted only signed by a current device
(keys.yaml, Keyring, Strict). -/
def AEntry.apply (devs : List Nat) : AEntry → Option (List Nat)
  | .add k s => if s ∈ devs then some (k :: devs) else none
  | .remove k s => if s ∈ devs then some (devs.filter (· ≠ k)) else none

/-- A log read whole: none at an entry it refuses. -/
def run : List Nat → List AEntry → Option (List Nat)
  | devs, [] => some devs
  | devs, e :: es => (e.apply devs).bind (fun d => run d es)

/-- The devices of the verified prefix: an entry the log refuses ends what it admits
(keys.yaml, Split), never extends it. -/
def verified : List Nat → List AEntry → List Nat
  | devs, [] => devs
  | devs, e :: es => match e.apply devs with
    | some d => verified d es
    | none => devs

theorem run_append (devs : List Nat) (es : List AEntry) (e : AEntry) :
    run devs (es ++ [e]) = (run devs es).bind (fun d => e.apply d) := by
  induction es generalizing devs with
  | nil => simp [run]
  | cons x xs ih =>
    simp only [List.cons_append, run]
    cases h : x.apply devs with
    | none => simp
    | some d => simp [ih]

/-- **Injected refused.** Let `X` be the keys an attacker holds (the deployment holds no member's
device key). Over a log rooted in honest devices, where every entry an honest device signs adds
an honest key, no key of `X` is ever a verified device, whatever entries the attacker writes. -/
theorem injected_refused (X : Nat → Prop) : ∀ (devs : List Nat) (es : List AEntry),
    (∀ d ∈ devs, ¬ X d) → (∀ e ∈ es, ¬ X e.signer → ∀ k, e.added = some k → ¬ X k) →
    ∀ k ∈ verified devs es, ¬ X k
  | devs, [], hd, _ => hd
  | devs, e :: es, hd, he => by
    simp only [verified]
    cases e with
    | add k s =>
      by_cases hs : s ∈ devs
      · simp only [AEntry.apply, hs, ↓reduceIte]
        apply injected_refused X (k :: devs) es _ (fun x hx => he x (List.mem_cons_of_mem _ hx))
        intro d hdm
        rcases List.mem_cons.mp hdm with rfl | hdm
        · exact he (.add d s) (by simp) (hd s hs) d rfl
        · exact hd d hdm
      · simp only [AEntry.apply, hs, ↓reduceIte]; exact hd
    | remove k s =>
      by_cases hs : s ∈ devs
      · simp only [AEntry.apply, hs, ↓reduceIte]
        apply injected_refused X _ es _ (fun x hx => he x (List.mem_cons_of_mem _ hx))
        intro d hdm
        exact hd d (List.mem_filter.mp hdm).1
      · simp only [AEntry.apply, hs, ↓reduceIte]; exact hd

/-- **Removed dropped.** A `Remove` of a key signed by a current device leaves the key out of the
devices the log names. -/
theorem removed_dropped (devs : List Nat) (es : List AEntry) (d : List Nat) (k s : Nat)
    (hr : run devs es = some d) (hs : s ∈ d) :
    ∃ d', run devs (es ++ [.remove k s]) = some d' ∧ k ∉ d' := by
  refine ⟨d.filter (· ≠ k), ?_, ?_⟩
  · rw [run_append, hr]; simp [AEntry.apply, hs]
  · simp

/-- An end's logs: each account's verified devices from its root, and the room's member accounts
from the audience log the end verified. -/
structure Logs where
  root : Nat → Nat
  log : Nat → List AEntry
  members : List Nat

def Logs.devices (L : Logs) (a : Nat) : List Nat := verified [L.root a] (L.log a)

/-- The keys a room admits: the verified devices of its verified members. -/
def Logs.keys (L : Logs) : List Nat := L.members.flatMap L.devices

/-- The wanted set: the own principal's directory rows (Members, unchanged) and every held
room's keys. The directory is read for the own principal alone. -/
def wanted (dir : List Nat) (rooms : List Logs) : List Nat := dir ++ rooms.flatMap Logs.keys

/-- **Foreign from logs.** A wanted key no own directory row names is a verified device of a
verified member of a room the end holds: no deployment row admits it. -/
theorem foreign_from_logs (dir : List Nat) (rooms : List Logs) (k : Nat)
    (hk : k ∈ wanted dir rooms) (hn : k ∉ dir) :
    ∃ L ∈ rooms, ∃ a ∈ L.members, k ∈ verified [L.root a] (L.log a) := by
  simp only [wanted, List.mem_append, hn, false_or, List.mem_flatMap, Logs.keys,
    Logs.devices] at hk
  obtain ⟨L, hL, a, ha, hk⟩ := hk
  exact ⟨L, hL, a, ha, hk⟩

/-- **Directory free.** Which keys a room admits does not read the directory: any two
directories give the same keys past the own principal's. -/
theorem directory_free (d1 d2 : List Nat) (rooms : List Logs) :
    (wanted d1 rooms).drop d1.length = (wanted d2 rooms).drop d2.length := by
  simp [wanted]

/-! ## Invites against a Dolev–Yao party -/

/-- What a party may hold or build: an invite's private key, its public half, the token its minting
device registers (expanded from the seed, so not derivable from the public half: review 2, F6), and
a signature by a key over `(audience, account)`. -/
inductive Term where
  | key (k : Nat)
  | pub (k : Nat)
  | tok (k : Nat)
  | sig (k root acct : Nat)
deriving DecidableEq, Repr

/-- What a party holding `K` derives: no constructor yields a private key, and a signature needs
its key (the ideal signature). -/
inductive Derives (K : List Term) : Term → Prop where
  | known {t : Term} : t ∈ K → Derives K t
  | pubOf {k : Nat} : Derives K (.key k) → Derives K (.pub k)
  | sign {k root acct : Nat} : Derives K (.key k) → Derives K (.sig k root acct)
  /-- The token HKDF expands from the invite's seed (`.key k` stands for the seed, which the key
  is expanded from too); nothing yields it from the public half (review 2, F6). -/
  | tokOf {k : Nat} : Derives K (.key k) → Derives K (.tok k)

/-- **Key secret.** A private key is derived only by holding it. -/
theorem key_secret {K : List Term} {k : Nat} (h : Derives K (.key k)) : Term.key k ∈ K := by
  cases h with
  | known h => exact h

/-- **Forge needs key.** A signature a party derives is one it holds, or it holds the key. -/
theorem forge_needs_key {K : List Term} {k r a : Nat} (h : Derives K (.sig k r a)) :
    Term.sig k r a ∈ K ∨ Term.key k ∈ K := by
  cases h with
  | known h => exact Or.inl h
  | sign h => exact Or.inr (key_secret h)

/-- A member device admits a join whose proof verifies under the invite's public half
(`Invite{pub}`) for the audience and the joining account. -/
def accepts (p root acct : Nat) (t : Term) : Bool := t == .sig p root acct

/-- **Deployment cannot invite.** The deployment holds the log's `Invite` (the public half), the
token and every proof filed with it, never the link: it derives no proof any member accepts for
an account no proof was filed for. -/
theorem deployment_cannot_invite (e root joiner a : Nat) (rest : List Term)
    (hr : ∀ t ∈ rest, (∀ k, t ≠ .key k) ∧ (∀ k r x, t = .sig k r x → k ≠ e))
    (hne : a ≠ joiner) (t : Term)
    (hd : Derives ([.pub e, .tok e, .sig e root joiner] ++ rest) t) :
    accepts e root a t = false := by
  unfold accepts
  cases t with
  | sig k r x =>
    by_cases hk : k = e
    · subst hk
      by_cases hrx : r = root ∧ x = a
      · obtain ⟨rfl, rfl⟩ := hrx
        rcases forge_needs_key hd with hm | hm
        · simp only [List.cons_append, List.mem_cons, Term.sig.injEq, reduceCtorEq, false_or,
            List.nil_append] at hm
          rcases hm with ⟨_, _, h⟩ | hm
          · exact absurd h hne
          · exact absurd rfl ((hr _ hm).2 k r x rfl)
        · simp only [List.cons_append, List.mem_cons, reduceCtorEq, false_or, List.nil_append] at hm
          exact absurd rfl ((hr _ hm).1 k)
      · rw [beq_eq_false_iff_ne]; intro h; injection h with _ h1 h2; exact hrx ⟨h1, h2⟩
    · simp [hk]
  | _ => rfl

/-- **Token unlinked.** A party holding an invite's public half, as every log reader and the
deployment do, derives no token of it: it cannot run the application's join by token, which only
the link's holder and the deployment the minting device registered it with hold (review 2, F6). -/
theorem token_unlinked (e : Nat) (K : List Term) (hk : Term.key e ∉ K) (ht : Term.tok e ∉ K) :
    ¬ Derives K (.tok e) := by
  intro h
  cases h with
  | known h => exact ht h
  | tokOf h => exact hk (key_secret h)

/-- **Log reader cannot invite.** A removed member, or anyone reading the log, holds the public
half alone: it derives no proof for any account. A removed member who kept the link holds the
key, and is stopped by `RoomJoin.remove_voids_older` instead. -/
theorem log_reader_cannot_invite (e root a : Nat) (t : Term) (hd : Derives [.pub e] t) :
    accepts e root a t = false := by
  unfold accepts
  cases t with
  | sig k r x =>
    rcases forge_needs_key hd with hm | hm <;> simp at hm
  | _ => rfl

/-! ## Disclosure: what crosses to another principal -/

/-- A write of a frame to one row: its table and row, and the room the row's audience field names
three ways: as the deployment last answered it, as the author's own write set it (an insert, or a
move it made), and as a foreign member's advisory cell shows it. -/
structure Write where
  table : Nat
  row : Nat
  answered : Option Nat
  own : Option Nat
  advisory : Option Nat
deriving DecidableEq, Repr

/-- The room a row is projected to: the author's own write first, else the deployment's answer;
never a foreign advisory cell (peers.yaml, Projected). -/
def Write.room (w : Write) : Option Nat := w.own <|> w.answered

/-- The room `R` projection of a record's writes, the frame a room session carries. -/
def project (R : Nat) (f : List Write) : List Write := f.filter (fun w => w.room == some R)

/-- What a link to key `k` of another principal carries of one record: each room the end holds
whose verified devices hold `k` opens its session to `k` and carries its projection. -/
def crosses (rooms : List Nat) (keysOf : Nat → List Nat) (k : Nat) (f : List Write) :
    List Write :=
  rooms.flatMap (fun R => if k ∈ keysOf R then project R f else [])

/-- **Crossing allowed.** Every write crossing to a key of another principal is a write of the
record to a row whose room, as the deployment answered it or its author set it, is a room the end
holds whose verified devices name that key. -/
theorem crossing_allowed (rooms : List Nat) (keysOf : Nat → List Nat) (k : Nat)
    (f : List Write) (w : Write) (hw : w ∈ crosses rooms keysOf k f) :
    ∃ R ∈ rooms, k ∈ keysOf R ∧ w.room = some R ∧ w ∈ f := by
  simp only [crosses, List.mem_flatMap] at hw
  obtain ⟨R, hR, hw⟩ := hw
  by_cases hk : k ∈ keysOf R
  · simp only [hk, ↓reduceIte, project, List.mem_filter, beq_iff_eq] at hw
    exact ⟨R, hR, hk, hw.2, hw.1⟩
  · simp [hk] at hw

/-- **Projected closed.** A room session's relayer holds only its room's writes, so what it
forwards on along the room's tree is the projection again. -/
theorem projected_closed (R : Nat) (f : List Write) : project R (project R f) = project R f := by
  simp [project, List.filter_filter]

/-- A key no held room's devices name opens no room session: nothing crosses to it. -/
theorem stranger_nothing (rooms : List Nat) (keysOf : Nat → List Nat) (k : Nat) (f : List Write)
    (h : ∀ R ∈ rooms, k ∉ keysOf R) : crosses rooms keysOf k f = [] := by
  simp only [crosses, List.flatMap_eq_nil_iff]
  intro R hR; simp [h R hR]

/-- An end's keys for a room from the account log it read: the removed key goes only with the
`Remove` it heard. -/
def heardKeys (devs : List Nat) (heard : Bool) (removed : Nat) : List Nat :=
  if heard then devs.filter (· ≠ removed) else devs

/-- **Stale crosses.** An end that has not heard a member's `Remove` still crosses to it, the
stated limit; the `Remove` travels on every room stream (keyring tips at `hello`), so any link
to an end that heard it ends the window. -/
theorem stale_crosses (devs : List Nat) (k : Nat) (hk : k ∈ devs) (f : List Write) (R : Nat) :
    crosses [R] (fun _ => heardKeys devs false k) k f = project R f := by
  simp [crosses, heardKeys, hk]

/-- **Heard withholds.** Once the end heard the `Remove`, nothing crosses to the removed key. -/
theorem heard_withholds (devs : List Nat) (k : Nat) (f : List Write) (rooms : List Nat) :
    crosses rooms (fun _ => heardKeys devs true k) k f = [] :=
  stranger_nothing rooms _ k f (fun _ _ => by simp [heardKeys])

/-! ## Chord fingers: a room's links survive a withholder -/

/-- The first account at or past `x` on the ring whose places, sorted ascending, are `ps`,
wrapping to the first: its index. -/
def atOrPast (ps : List Nat) (x : Nat) : Nat :=
  ((List.range ps.length).find? fun j => x ≤ ps.getD j 0).getD 0

/-- Account `i`'s Chord fingers in a hash space of `2^m` (peers.yaml, Fingers): its ring successor
and, for each bit `k < m`, the first account at or past its place plus `2^k`, never itself. -/
def chord (ps : List Nat) (m i : Nat) : List Nat :=
  (((i + 1) % ps.length) ::
    (List.range m).map fun k => atOrPast ps ((ps.getD i 0 + 2 ^ k) % 2 ^ m)).filter (· != i)

/-- A link is in the set while either end fingers the other. -/
def links (ps : List Nat) (m i : Nat) : List Nat :=
  (List.range ps.length).filter fun j =>
    j != i && ((chord ps m i).contains j || (chord ps m j).contains i)

/-- The successor links alone: a cycle through every account. -/
def succ (n i : Nat) : List Nat :=
  (List.range n).filter fun j => j != i && (j == (i + 1) % n || i == (j + 1) % n)

/-- The ends reached from `s` in `fuel` rounds, never through `cut`. -/
def reach (adj : Nat → List Nat) (cut : List Nat) : Nat → List Nat → List Nat
  | 0, r => r
  | f + 1, r => reach adj cut f (r ++ (r.flatMap adj).filter fun j => !cut.contains j && !r.contains j)

/-- Every end outside `cut` reaches every other. -/
def joined (n : Nat) (adj : Nat → List Nat) (cut : List Nat) : Bool :=
  (List.range n).all fun a => cut.contains a ||
    (List.range n).all fun b => cut.contains b || (reach adj cut n [a]).contains b

/-- Eight accounts at hash places in a space of `2^7`, unevenly spaced as digests fall. -/
def ring8 : List Nat := [3, 17, 22, 40, 41, 58, 90, 120]

/-- The places account `p`'s fingers land at. -/
def targets (ps : List Nat) (m p : Nat) : List Nat :=
  (chord ps m (ps.idxOf p)).map (ps.getD · 0)

/-- The ends of `before` whose fingers a change to `after` moved, by place. -/
def moved (before after : List Nat) (m : Nat) : List Nat :=
  before.filter fun p => targets before m p != targets after m p

def tree8 (i : Nat) : List Nat :=
  [(2 * i + 1), (2 * i + 2), (i - 1) / 2].filter fun j => j < 8 && j != i

/-- **Successor cycle.** On rings of two to nine accounts, the successor links alone keep every
pair of the rest joined whichever one account withholds: no single account cuts two honest ends
apart, whatever the places. -/
theorem successor_cycle :
    ((List.range 10).all fun n => (List.range n).all fun c => joined n (succ n) [c]) = true := by
  decide

/-- **Fingers live.** On eight accounts at hash places, Chord's fingers keep every pair of honest
ends joined whichever two accounts withhold, where the successor cycle alone is cut by two and
the forest it replaces (revision 2's Sparse) by one; no end holds more than seven links, about
`2·log₂ n`. With the
witness's steps on each session event, any coalition is routed around within as many events as
accounts. -/
theorem fingers_live :
    ((List.range 8).all fun a => (List.range 8).all fun b => joined 8 (links ring8 7) [a, b]) = true ∧
      ((List.range 8).all fun i => (links ring8 7 i).length ≤ 7) = true ∧
      joined 8 (succ 8) [1, 5] = false ∧ joined 8 tree8 [1] = false := by
  decide

/-- **Local refinger.** An account joining at place 30, between 22 and 40, moves the fingers of
the account before it and of the ends whose place plus some `2^k` falls in the gap `(22, 30]` it
opens (17 by 8, 90 by 64, 120 by 32, modulo `2^7`) alone, never every end's, as fingers at ring
offsets did; its leaving moves the same ends back, its own among them. -/
theorem join_local :
    moved ring8 [3, 17, 22, 30, 40, 41, 58, 90, 120] 7 = [17, 22, 90, 120] ∧
      moved [3, 17, 22, 30, 40, 41, 58, 90, 120] ring8 7 = [17, 22, 30, 90, 120] := by
  decide

/-! ## No loss: a foreign cell refused goes, its author keeps it -/

/-- A cell a placed frame shows over the deployment's last answer: its record (author, counter),
its field and value. -/
structure Cell where
  record : Nat × Nat
  field : Nat
  val : Nat
  /-- Placed from a frame of another principal's author. -/
  foreign : Bool
deriving DecidableEq, Repr

/-- A member's device: its key, the deployment's last answer, the foreign cells it shows, and the
rejected revisions of its own records it keeps (mutations/revisions.yaml, Archive). -/
structure Dev where
  me : Nat
  base : Nat → Nat
  cells : List Cell
  kept : List (Nat × Nat)

inductive DEv where
  /-- A frame's cell placed; a frame of its own the device already shows as its own write. -/
  | place (c : Cell)
  /-- The deployment's answer to the device's own push of a record. -/
  | answered (r : Nat × Nat) (accepted : Bool)
  /-- A link's `rejected` verdict of a record, signed by `signer` (peers.yaml, Released). -/
  | verdict (r : Nat × Nat) (signer : Nat)

def Dev.step (d : Dev) : DEv → Dev
  | .place c => if c.record.1 = d.me then d else { d with cells := d.cells ++ [c] }
  | .answered r ok =>
    if r.1 = d.me ∧ ok = false then { d with kept := d.kept ++ [r] } else d
  | .verdict r s =>
    if r.1 ≠ d.me ∧ s = r.1 then { d with cells := d.cells.filter (fun c => c.record ≠ r) } else d

/-- **Retracted.** The author's signed verdict `rejected` leaves no cell of the record on another
member, so no field renders it. -/
theorem retracted (d : Dev) (r : Nat × Nat) (h : r.1 ≠ d.me) :
    ∀ c ∈ (d.step (.verdict r r.1)).cells, c.record ≠ r := by
  intro c hc
  simp only [Dev.step, h, ne_eq, not_false_eq_true, and_self, ↓reduceIte, List.mem_filter,
    decide_eq_true_eq] at hc
  exact hc.2

/-- A verdict no author signed changes nothing: no member takes back another's write. -/
theorem forged_verdict_ignored (d : Dev) (r : Nat × Nat) (s : Nat) (h : s ≠ r.1) :
    d.step (.verdict r s) = d := by
  simp [Dev.step, h]

/-- A link's verdict of the device's own record changes nothing: its own deployment decides it. -/
theorem own_verdict_ignored (d : Dev) (r : Nat × Nat) (s : Nat) (h : r.1 = d.me) :
    d.step (.verdict r s) = d := by
  simp [Dev.step, h]

/-- **Kept grows.** No event takes a kept rejected revision away. -/
theorem kept_grows (d : Dev) (e : DEv) : ∀ r ∈ d.kept, r ∈ (d.step e).kept := by
  intro r hr
  cases e <;> simp only [Dev.step] <;> split <;> simp [hr]

/-- **Own kept.** The deployment's refusal of the device's own record is kept as a rejected
revision on that device, and stays through every later event. -/
theorem own_kept (d : Dev) (r : Nat × Nat) (h : r.1 = d.me) (es : List DEv) :
    r ∈ (es.foldl Dev.step (d.step (.answered r false))).kept := by
  have h0 : r ∈ (d.step (.answered r false)).kept := by simp [Dev.step, h]
  suffices ∀ (es : List DEv) (d' : Dev), r ∈ d'.kept → r ∈ (es.foldl Dev.step d').kept from
    this es _ h0
  intro es
  induction es with
  | nil => intro d' h'; exact h'
  | cons e es ih => intro d' h'; exact ih _ (kept_grows d' e r h')

end Room
end Embedded
