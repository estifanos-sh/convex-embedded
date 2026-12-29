/-!
# Standing: who is a member of an audience, judged where each entry stands

The executable model of `docs/spec/sync/keys.yaml` (Anchored, Generation, Recipient, Invited,
Added) as keys landing 4a states them. An audience log is folded against its members' account
logs. Every entry names the account whose device signed it and the length of that account's log
its signer held; an `Add` names the length of its member's log, and the entry `Anchor{seen}` the
lengths of the members' logs its signer read. An account's *place* is the greatest length of its
log the audience log names, and its recipient the newest generation of its log there. A `Key`
names no member and no length but its anchor.

* **Standing rests on standing** (`member_rests`, `invite_rests`): an entry counts while its
  signer's device is not dismissed between its anchor and its account's place, and its signer's
  account stood, on a counting entry, when it was ordered. So a member stands on a chain of
  counting entries back to the root, through `Add`s and `Invite`s alike, and nobody stands on a
  dismissed device's signature at any depth. A cleanup is no entry: it is the place moving.
* **Today's rule** (`Rule.direct`) voids only what the dismissed device signed. Its failing cases
  are probe w12's, which ran red on the code: `guests_guest_stays`, `invited_guest_stays`,
  `depth3_stays`, `minter_left_admits`; `Rule.closed` drops each (`*_dropped`), and keeps what an
  honest device or member admitted (`controls_stay`).
* **Closure is over entries, not accounts** (`account_closure_bypassed`): a fold that drops what
  the accounts now dropped admitted is passed by an intermediate account that removes itself.
  A standing therefore records the entry its signer stood on (`Tree`, explored equal to `replay`).
* **Two verifiers agree** (`judge_agrees`, `verify_agrees`, `status_agrees`): a verifier that holds
  less of the account logs answers `behind`, naming the log and the length, or exactly what a
  verifier holding more answers. It never refuses, and never admits, on what it has not read.
  Today's lookup by tip cannot say which (`today_short_is_forged`, `today_guess_refuses`).
* **Recipients are a function of the log** (`recipient_agrees`): a member's wrap is to the newest
  generation of its account log at its place. A `Key` therefore commits to nothing and files
  nothing: it is anchored at its signer's place, moves no place and no standing, and is judged by
  its signer alone in an audience of any size (`key_reads_its_signer`, `key_at_place`,
  `key_moves_nothing`, `key_wraps_all`, `asks_by_op`). A member whose recipient moved since its
  wrap is owed a generation (`stale`, `moved_owes_a_key`).
* **One rule, lent rows** (`suits_frame`, `ordered_never_refused`, `admitted_is_ordered`): a
  judgement over the rows an entry names is the judgement over the whole fold, so the
  deployment's component and a device run one rule, and what the component orders no device
  refuses. A component that counts a `Key`'s wraps where devices check its members orders a
  `Key` every device refuses (`count_only_orders`): the rule, as it stood before this one.
* **What the deployment keeps** (`Path.dead`, `counted`, `mark`, `cleanup_counts_nothing`): a
  standing is read through its path against the account logs, so a place's move writes nothing
  of a path and nothing of a member, and no cleanup is too large to order. The one count is the
  accounts whose last word admits them less those a device has marked fallen; only an entry that
  speaks of an account, or a mark of it, moves the count.
* **A `Key` larger than one mutation** (`Stage`, `death_ends_staging`, `move_ends_staging`,
  `ended_invite_ends_staging`): its wraps are filed ahead, each checked alone against its
  member's standing and recipient; an entry that kills, removes a wrapped member or moves a
  wrapped member's recipient ends the staging; the `Key` is ordered on a live staging of as many
  wraps as the count. An entry kills when a place it moves passes a dismissal (`died`), whatever
  the dismissed device signed: one read a place, and every death is covered.
* **Judged at its place** (`judged_at_place`, `dismissed_signs_nothing`, `place_mono`).
* **Re-admission** (`dropped_returns`, `chosen_stays`, `added_once`, `rowless_waits`,
  `late_row_lost`, `one_op_cannot_tell`, `fold_tells`, `honest_guest_returns`): a dropped account
  is owed an `Add` by any device that holds its row and a pin; a removed one is owed nothing.
* **The owed entry** (`owes_until_past`, `any_entry_pays`).
* **Succession** (`inherits`, `tail_remove_lost`, `tail_remove_owed`, `drop_crosses`): a successor's
  fold is the fold of the prefix it names, continued.
* **One key under two accounts** (`shadow_*`): what each reader answers when an account lists
  another's device.

Corrected after the first landing of 4a (`keys-4a/KeyGap.lean`, probe w13, the node count):

* **An admitted entry counts** (`admitted_counts`, `admitted_unvoided`, `own_place`,
  `dismissed_owes`): an entry names its signer's account once, by its anchor, so its own lengths
  never move its signer's place over a dismissal. `admitsLoose`, the rule as first landed,
  admits a dismissed device's `Key` that pays its account's debt (`key_gap`).
* **One door** (`held_cannot_tell`, `back_door_undoes`, `door_opens`, `named_opens_nothing`): a
  dropped account's row is owed the `Add` any row is owed, under that `Add`'s bar. A pin is an
  entry and counts while its signer is not dismissed. Trust is read as the device holds the
  logs, which only drops (`held_only_drops`, `as_held_stands`, `via_as_held`).
* **A path a standing** (`push_once`, `chain_grows`, `paths_answer`): a standing rests on the
  devices its admission came through, each once, so the fold's size follows who stands.

Corrected 2026-12-29, with the component half built:

* **An `Anchor` is judged on who stood before it** (`suits`, `anchor_signer_stood`,
  `guest_moves_the_place`, `own_device_freezes`; `admitsAfter` is the rule before). It says
  nothing but lengths, so a member whose standing rests on a dismissed device may state the
  dismissal, and drops by its own entry. Every other entry counts once its lengths have moved
  the places (`admitted_counts`).
* **A stretch divides** (`steps_agree`): a place moved by two anchors is where one leaves it.

Not proved, explored (`explore`, `exploreRuns` and `exploreStaged` at the end, bounds stated
there): that the `Tree` and the `Path` folds equal `replay` on every admitted log; that nobody
becomes a member, gone or a live invite but by its own entry; that a fresh staging, the fallen
marked and the members' wraps filed, is ordered at every admitted log; that `died` covers every
new death; that entries one device's fold admits each alone are admitted as a run; that a `Key`
the deployment orders on a staging has one wrap to every member, each to its recipient at its
place. Not modelled: that a generation is owed after a `Remove` or a drop (the
rule is Generation's, unchanged); sealers' wraps; tips (an anchor is an account and a length, so a
forged tip under a held length is outside it), sealers, the `Key`'s cryptography
(`RoomRemove.removed_excluded`) and an audience's own generations, so that a re-key is owed when
a member's generation moves is not said here; trust and pins beyond `door`'s bar (`RoomPin`); a
split account log; a device that leaves by its own signature, which this model dismisses as any
other removal does.

Accounts, devices and invites are numbers. A log is a list, newest entry first.
-/

namespace Embedded
namespace RoomStanding

/-! ## Account logs -/

/-- What an account's own log orders: a device seated, a device dismissed, a reset that keeps one
device, a new generation of the account's key. Oldest first. -/
inductive AOp where
  | seat (d : Nat)
  | dismiss (d : Nat)
  | reset (keep : Nat)
  | rotate
deriving DecidableEq, Repr

def AOp.step (ds : List Nat) : AOp → List Nat
  | .seat d => if ds.contains d then ds else d :: ds
  | .dismiss d => ds.filter (· != d)
  | .reset keep => [keep]
  | .rotate => ds

/-- The devices a log holds after its first `n` entries. -/
def seated (log : List AOp) (n : Nat) (d : Nat) : Bool :=
  ((log.take n).foldl AOp.step []).contains d

def AOp.dismisses (d : Nat) : AOp → Bool
  | .dismiss x => x == d
  | .reset keep => keep != d
  | _ => false

def AOp.severs : AOp → Bool
  | .dismiss _ | .reset _ => true
  | _ => false

/-- Whether an entry in `[lo, hi)` dismisses `d`. -/
def dismissedIn (log : List AOp) (lo hi : Nat) (d : Nat) : Bool :=
  ((log.take hi).drop lo).any (AOp.dismisses d)

/-- The account's newest generation after its first `n` entries. -/
def gen (log : List AOp) (n : Nat) : Nat :=
  ((log.take n).filter (· == .rotate)).length

/-- A verifier's copy of the account logs: each cut where it has read to. -/
def trunc (logs : Nat → List AOp) (held : Nat → Nat) : Nat → List AOp :=
  fun a => (logs a).take (held a)

theorem take_take_le {α : Type} (l : List α) {n h : Nat} (hn : n ≤ h) :
    (l.take h).take n = l.take n := by
  rw [List.take_take, Nat.min_eq_left hn]

theorem seated_take (log : List AOp) {n h : Nat} (hn : n ≤ h) (d : Nat) :
    seated (log.take h) n d = seated log n d := by
  simp only [seated, take_take_le log hn]

theorem dismissedIn_take (log : List AOp) {hi h : Nat} (hn : hi ≤ h) (lo d : Nat) :
    dismissedIn (log.take h) lo hi d = dismissedIn log lo hi d := by
  simp only [dismissedIn, take_take_le log hn]

theorem gen_take (log : List AOp) {n h : Nat} (hn : n ≤ h) : gen (log.take h) n = gen log n := by
  simp only [gen, take_take_le log hn]

/-! ## Audience entries -/

inductive Op where
  | root
  /-- A member's device adds account `m`, having read `m`'s log to `seen`. -/
  | add (m seen : Nat)
  | remove (m : Nat)
  /-- An invite, named by its place in the log. -/
  | invite
  /-- The signer's account joins under invite `i`. -/
  | invited (i : Nat)
  /-- A fresh generation. It names no member: each is wrapped at its place. -/
  | key
  /-- The entry that says nothing but lengths: its own anchor, and the length of each member's
  log its signer read. -/
  | anchor (seen : List (Nat × Nat))
deriving DecidableEq, Repr

/-- An entry: the account it names, the device that signed it, the length of that account's log
the device held, and what it does. -/
structure Entry where
  account : Nat
  device : Nat
  len : Nat
  op : Op
deriving DecidableEq, Repr

/-- Every (account, length) an entry names: its own anchor first. -/
def Entry.lengths (e : Entry) : List (Nat × Nat) :=
  (e.account, e.len) :: match e.op with
    | .add m seen => [(m, seen)]
    | .anchor seen => seen
    | _ => []

def maxOf (a : Nat) : List (Nat × Nat) → Nat
  | [] => 0
  | p :: ps => if p.1 = a then max p.2 (maxOf a ps) else maxOf a ps

def spans : List Entry → List (Nat × Nat)
  | [] => []
  | e :: es => e.lengths ++ spans es

/-- **An account's place**: the greatest length of its log the audience log names. -/
def place (es : List Entry) (a : Nat) : Nat := maxOf a (spans es)

theorem maxOf_le {held : Nat → Nat} {ps : List (Nat × Nat)} (h : ∀ p ∈ ps, p.2 ≤ held p.1)
    (a : Nat) : maxOf a ps ≤ held a := by
  induction ps with
  | nil => exact Nat.zero_le _
  | cons p ps ih =>
    have hp := h p List.mem_cons_self
    have ih := ih fun q hq => h q (List.mem_cons_of_mem _ hq)
    simp only [maxOf]
    split
    · rename_i heq; subst heq; exact Nat.max_le.mpr ⟨hp, ih⟩
    · exact ih

theorem maxOf_append (a : Nat) (xs ys : List (Nat × Nat)) :
    maxOf a (xs ++ ys) = max (maxOf a xs) (maxOf a ys) := by
  induction xs with
  | nil => simp [maxOf]
  | cons p ps ih =>
    simp only [List.cons_append, maxOf]
    split
    · rw [ih, Nat.max_assoc]
    · exact ih

theorem le_maxOf {a : Nat} {ps : List (Nat × Nat)} {p : Nat × Nat} (hp : p ∈ ps) (ha : p.1 = a) :
    p.2 ≤ maxOf a ps := by
  induction ps with
  | nil => simp at hp
  | cons q qs ih =>
    simp only [maxOf]
    rcases List.mem_cons.mp hp with rfl | hq
    · simp only [ha, ↓reduceIte]; exact Nat.le_max_left _ _
    · split
      · exact Nat.le_trans (ih hq) (Nat.le_max_right _ _)
      · exact ih hq

/-- **A place only moves forward.** -/
theorem place_mono (e : Entry) (es : List Entry) (a : Nat) : place es a ≤ place (e :: es) a := by
  simp only [place, spans, maxOf_append]
  exact Nat.le_max_right _ _

theorem len_le_place (e : Entry) (es : List Entry) : e.len ≤ place (e :: es) e.account := by
  simp only [place, spans, maxOf_append]
  refine Nat.le_trans ?_ (Nat.le_max_left _ _)
  exact le_maxOf (p := (e.account, e.len)) (by simp [Entry.lengths]) rfl

/-! ## Who stands -/

inductive Rule where
  /-- Today's: an entry is void when the device that signed it is dismissed. -/
  | direct
  /-- 4a's: and when the entry its signer's account stood on is void. -/
  | closed
deriving DecidableEq, Repr

/-- An account in a room: a member; out because the entry that last spoke of it does not count,
and owed an `Add`; or out by a `Remove` that counts. -/
inductive Now where
  | member
  | dropped
  | gone
deriving DecidableEq, Repr

structure St where
  now : Nat → Option Now
  /-- The invites that count and are unspent. -/
  live : Nat → Bool

def St.set (st : St) (m : Nat) (n : Now) : St :=
  { st with now := fun x => if x = m then some n else st.now x }

/-- **Void**: the signer's device is dismissed between the entry's anchor and its account's
place. -/
def voided (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  dismissedIn (logs e.account) e.len (place es e.account) e.device

/-- Whether an entry counts, given who stood before it. The root always does; a join counts as
its invite does. -/
def counts (rule : Rule) (v : Entry → Bool) (st : St) (e : Entry) : Bool :=
  match e.op with
  | .root => true
  | .invited i => st.live i
  | _ => !v e && (rule == .direct || st.now e.account == some .member)

/-- One entry at index `at_`. The entry that last speaks of an account sets it: a counting
admission to `member`, a counting `Remove` to `gone`, either that does not count to `dropped`.
Any `Remove` ends every invite before it, and any join spends its invite. -/
def apply (rule : Rule) (v : Entry → Bool) (st : St) (at_ : Nat) (e : Entry) : St :=
  let c := counts rule v st e
  match e.op with
  | .root => st.set e.account .member
  | .add m _ => st.set m (if c then .member else .dropped)
  | .invited i =>
      { st.set e.account (if c then .member else .dropped) with
        live := fun x => x != i && st.live x }
  | .remove m => { st.set m (if c then .gone else .dropped) with live := fun _ => false }
  | .invite => { st with live := fun x => if x = at_ then c else st.live x }
  | .key | .anchor _ => st

def replayWith (rule : Rule) (v : Entry → Bool) : List Entry → St
  | [] => ⟨fun _ => none, fun _ => false⟩
  | e :: es => apply rule v (replayWith rule v es) es.length e

/-- **Who stands**: a function of the audience log and the account logs to each place. -/
def replay (rule : Rule) (logs : Nat → List AOp) (es : List Entry) : St :=
  replayWith rule (voided logs es) es

/-- **An entry names its signer's account once**, by its anchor. -/
def Entry.once (e : Entry) : Bool :=
  e.lengths.all fun p => p.1 != e.account || p.2 == e.len

/-- Whether an entry suits who stood before it (`was`) and who stands once the lengths it names
have moved the places (`st`). A `Key` asks only that its signer stands. An `Anchor` says nothing
but lengths, which every verifier reads in the logs it names: its signer is judged on who stood
before it, and whoever its lengths drop, its signer among them, drops; each member it names
stands after it and is not named short of its place. -/
def suits (was st : St) (es : List Entry) (e : Entry) : Bool :=
  let signs := st.now e.account == some .member
  match e.op with
  | .root => es.isEmpty
  | .add m seen => signs && st.now m != some .member && decide (place es m ≤ seen)
  | .remove m => signs && (st.now m).isSome && st.now m != some .gone
  | .invite => signs
  | .invited i => st.now e.account != some .member && st.live i
  | .key => signs && decide (e.len ≤ place es e.account)
  | .anchor seen =>
      was.now e.account == some .member &&
        seen.all (fun p => st.now p.1 == some .member && decide (place es p.1 ≤ p.2))

/-- 4a as it first landed: an entry is admitted when signed by a device of the named account at
its anchor, the anchor not behind that account's place, and suited to who stands once the lengths
it names have moved the places. It never asks whether the entry itself still counts once its own
lengths have moved its signer's place (`key_gap`). -/
def admitsLoose (rule : Rule) (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  seated (logs e.account) e.len e.device && decide (place es e.account ≤ e.len) &&
    suits (replay rule logs es) (replayWith rule (voided logs (e :: es)) es) es e

/-- 4a until 2026-12-29: an `Anchor`'s signer too was judged once its lengths had moved the
places, so no member a dismissal drops could state it (`guest_moves_the_place`,
`own_device_freezes`). -/
def admitsAfter (rule : Rule) (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  e.once && seated (logs e.account) e.len e.device && decide (place es e.account ≤ e.len) &&
    suits (replayWith rule (voided logs (e :: es)) es) (replayWith rule (voided logs (e :: es)) es)
      es e

/-- Whether an entry is admitted after `es`: it names its signer's account once, and is suited
as `admitsLoose` states. -/
def admits (rule : Rule) (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  e.once && admitsLoose rule logs es e

/-- **Judged at its place**: an admitted entry's signer was a device of the named account at its
anchor, and the anchor is not behind the account's place. -/
theorem judged_at_place {rule : Rule} {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : admits rule logs es e = true) :
    seated (logs e.account) e.len e.device = true ∧ place es e.account ≤ e.len := by
  simp only [admits, admitsLoose, Bool.and_eq_true, decide_eq_true_eq] at h
  exact h.2.1

/-- **A dismissed device signs nothing**: once the place is past a length at which the device is
not seated at any later length, no entry of it is admitted. -/
theorem dismissed_signs_nothing {rule : Rule} {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : ∀ n, place es e.account ≤ n → seated (logs e.account) n e.device = false) :
    admits rule logs es e = false := by
  cases hadm : admits rule logs es e with
  | false => rfl
  | true =>
    have := judged_at_place hadm
    rw [h _ this.2] at this
    exact absurd this.1 (by simp)

/-! ## An admitted entry counts

What `admitsLoose` lacked. A dismissed device anchors before its removal and names its own
account past it: the entry's own lengths move the place over the dismissal, the entry is void
the moment it is ordered, and it was admitted (`key_gap`). With its signer's account named once,
the place after an entry is its anchor, so nothing is dismissed between the two. -/

theorem maxOf_le_of {a n : Nat} {ps : List (Nat × Nat)} (h : ∀ p ∈ ps, p.1 = a → p.2 ≤ n) :
    maxOf a ps ≤ n := by
  induction ps with
  | nil => exact Nat.zero_le _
  | cons p ps ih =>
    have ih := ih fun q hq => h q (List.mem_cons_of_mem _ hq)
    simp only [maxOf]
    split
    · rename_i heq; exact Nat.max_le.mpr ⟨h p List.mem_cons_self heq, ih⟩
    · exact ih

/-- **After an admitted entry its signer's account stands at the anchor.** -/
theorem own_place {rule : Rule} {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : admits rule logs es e = true) : place (e :: es) e.account = e.len := by
  have hj := judged_at_place h
  simp only [admits, Bool.and_eq_true] at h
  have honce := h.1
  simp only [Entry.once, List.all_eq_true, Bool.or_eq_true, bne_iff_ne, ne_eq, beq_iff_eq] at honce
  apply Nat.le_antisymm
  · simp only [place, spans, maxOf_append]
    refine Nat.max_le.mpr ⟨maxOf_le_of ?_, hj.2⟩
    intro p hp ha
    rcases honce p hp with hne | heq
    · exact absurd ha hne
    · exact Nat.le_of_eq heq
  · exact len_le_place e es

theorem dismissedIn_empty (log : List AOp) (n d : Nat) : dismissedIn log n n d = false := by
  have : (log.take n).drop n = [] := List.drop_eq_nil_of_le (List.length_take_le n log)
  simp [dismissedIn, this]

/-- **No admitted entry is void where it stands.** -/
theorem admitted_unvoided {rule : Rule} {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : admits rule logs es e = true) : voided logs (e :: es) e = false := by
  simp only [voided, own_place h, dismissedIn_empty]

theorem closed_not_direct : (Rule.closed == Rule.direct) = false := by decide

/-- **An admitted entry that speaks counts**: once its own lengths have moved the places, its
signer's device is not dismissed and its signer's account stands, or it is the root, or a join
of a live invite. So what admits, removes, mints or makes a generation rests on no dismissed
device. -/
theorem admitted_counts {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : admits .closed logs es e = true) (ha : ∀ seen, e.op ≠ .anchor seen) :
    counts .closed (voided logs (e :: es)) (replayWith .closed (voided logs (e :: es)) es) e
      = true := by
  have hv := admitted_unvoided h
  simp only [admits, admitsLoose, suits, Bool.and_eq_true] at h
  obtain ⟨-, -, hm⟩ := h
  cases hop : e.op with
  | anchor seen => exact absurd hop (ha seen)
  | _ => simp only [hop, Bool.and_eq_true] at hm <;> simp [counts, hop, hv, hm, closed_not_direct]

/-- **An admitted `Anchor` is signed by a member's device that nothing dismissed**: its account
stood before it, and the device is not dismissed between the anchor and the place it leaves.
What it moves is read in the logs it names, by every verifier, whoever signed it. -/
theorem anchor_signer_stood {rule : Rule} {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    {seen : List (Nat × Nat)} (h : admits rule logs es e = true) (hop : e.op = .anchor seen) :
    (replay rule logs es).now e.account = some .member ∧ voided logs (e :: es) e = false := by
  refine ⟨?_, admitted_unvoided h⟩
  simp only [admits, admitsLoose, suits, hop, Bool.and_eq_true, beq_iff_eq] at h
  exact h.2.2.1

/-! ## A judgement reads what it names

What the deployment's component lends to judge an entry, and why a `Key` costs what a bare anchor
costs in an audience of any size. -/

/-- The accounts whose standing a judgement reads: its signer's and those it names. -/
def Entry.reads (e : Entry) : List Nat :=
  e.account :: match e.op with
    | .add m _ => [m]
    | .remove m => [m]
    | .anchor seen => seen.map (·.1)
    | _ => []

/-- The account logs a judgement reads: one a length it names. -/
def Entry.asks (e : Entry) : Nat := e.lengths.length

theorem asks_by_op (a d l m seen : Nat) (named : List (Nat × Nat)) :
    (⟨a, d, l, .key⟩ : Entry).asks = 1 ∧ (⟨a, d, l, .remove m⟩ : Entry).asks = 1 ∧
    (⟨a, d, l, .add m seen⟩ : Entry).asks = 2 ∧
    (⟨a, d, l, .anchor named⟩ : Entry).asks = named.length + 1 := by
  simp [Entry.asks, Entry.lengths]

theorem all_congr_mem {α : Type} {l : List α} {f g : α → Bool} (h : ∀ x ∈ l, f x = g x) :
    l.all f = l.all g := by
  induction l with
  | nil => rfl
  | cons x xs ih =>
    simp only [List.all_cons]
    rw [h x List.mem_cons_self, ih fun y hy => h y (List.mem_cons_of_mem _ hy)]

/-- **Lent rows suffice**: two folds that agree on the accounts an entry reads, and on the invite
it joins under, judge it alike. So a judgement over the rows an entry names is the judgement over
the whole fold. -/
theorem suits_frame {was was' st st' : St} {es : List Entry} {e : Entry}
    (hw : was.now e.account = was'.now e.account)
    (hn : ∀ a ∈ e.reads, st.now a = st'.now a)
    (hl : ∀ i, e.op = .invited i → st.live i = st'.live i) :
    suits was st es e = suits was' st' es e := by
  have ha := hn e.account (by simp [Entry.reads])
  unfold suits
  cases hop : e.op with
  | root => rfl
  | add m seen =>
    have hm := hn m (by simp [Entry.reads, hop])
    simp only [ha, hm]
  | remove m =>
    have hm := hn m (by simp [Entry.reads, hop])
    simp only [ha, hm]
  | invite => simp only [ha]
  | invited i => simp only [ha, hl i hop]
  | key => simp only [ha]
  | anchor seen =>
    simp only [hw]
    congr 1
    refine all_congr_mem fun p hp => ?_
    have hm := hn p.1 (by
      simp only [Entry.reads, hop]
      exact List.mem_cons_of_mem _ (List.mem_map_of_mem hp))
    rw [hm]

/-- **A `Key` reads its signer alone**: it is admitted exactly when its signer's bare anchor is
and that anchor is its account's place, whoever else the audience holds. -/
theorem key_reads_its_signer (rule : Rule) (logs : Nat → List AOp) (es : List Entry)
    (a d l : Nat) :
    admits rule logs es ⟨a, d, l, .key⟩ =
      (admits rule logs es ⟨a, d, l, .anchor []⟩ && decide (l ≤ place es a)) := by
  by_cases hl : l ≤ place es a
  · have hv : voided logs (⟨a, d, l, .key⟩ :: es) = voided logs es := by
      funext x
      have hp : place (⟨a, d, l, .key⟩ :: es) x.account = place es x.account := by
        simp only [place, spans, maxOf_append, Entry.lengths, maxOf]
        split
        · rename_i hx
          subst hx
          simp only [place] at hl
          omega
        · exact Nat.zero_max _
      simp only [voided, hp]
    simp [admits, admitsLoose, suits, Entry.once, Entry.lengths, replay, hv, hl, Bool.and_assoc]
  · simp [admits, admitsLoose, suits, hl]

/-- A `Key` is anchored at its account's place. -/
theorem key_at_place {rule : Rule} {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : admits rule logs es e = true) (hk : e.op = .key) : e.len = place es e.account := by
  have hj := (judged_at_place h).2
  simp only [admits, admitsLoose, suits, hk, Bool.and_eq_true, decide_eq_true_eq] at h
  exact Nat.le_antisymm h.2.2.2 hj

/-- **A `Key` changes no place and no standing**: it moves nobody's recipient, drops nobody, and
whoever stood before it is whom its wraps are owed to. -/
theorem key_moves_nothing {rule : Rule} {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : admits rule logs es e = true) (hk : e.op = .key) :
    (∀ a, place (e :: es) a = place es a) ∧ replay rule logs (e :: es) = replay rule logs es := by
  have hl := key_at_place h hk
  have hp : ∀ a, place (e :: es) a = place es a := by
    intro a
    simp only [place, spans, maxOf_append, Entry.lengths, hk, maxOf]
    split
    · rename_i ha
      subst ha
      simp only [place] at hl
      omega
    · exact Nat.zero_max _
  refine ⟨hp, ?_⟩
  have hv : voided logs (e :: es) = voided logs es := by
    funext x
    simp only [voided, hp]
  simp only [replay, replayWith, hv, apply, hk]

/-! ## Standing rests on standing -/

theorem set_now (st : St) (m x : Nat) (n : Now) :
    (st.set m n).now x = if x = m then some n else st.now x := rfl

theorem lift_split {es : List Entry} {P : Entry → List Entry → Prop} (e : Entry)
    (h : ∃ post e0 pre, es = post ++ e0 :: pre ∧ P e0 pre) :
    ∃ post e0 pre, e :: es = post ++ e0 :: pre ∧ P e0 pre := by
  obtain ⟨post, e0, pre, heq, hp⟩ := h
  exact ⟨e :: post, e0, pre, by simp [heq], hp⟩

/-- **A member rests on a counting entry.** Whoever stands was founded, added by an entry that is
not void and (closed) whose signer's account stood when it was ordered, or joined under an invite
that was live then. -/
theorem member_rests (rule : Rule) (v : Entry → Bool) (es : List Entry) (m : Nat)
    (h : (replayWith rule v es).now m = some .member) :
    ∃ post e pre, es = post ++ e :: pre ∧
      ((e.op = .root ∧ e.account = m) ∨
       (∃ seen, e.op = .add m seen ∧ v e = false ∧
          (rule = .closed → (replayWith rule v pre).now e.account = some .member)) ∨
       (∃ i, e.op = .invited i ∧ e.account = m ∧ (replayWith rule v pre).live i = true)) := by
  induction es with
  | nil => simp [replayWith] at h
  | cons e es ih =>
    have lift := fun h' => lift_split e (ih h')
    simp only [replayWith, apply] at h
    cases hop : e.op with
    | root =>
      simp only [hop, set_now] at h
      by_cases hm : m = e.account
      · exact ⟨[], e, es, rfl, Or.inl ⟨hop, hm.symm⟩⟩
      · simp only [hm, ↓reduceIte] at h; exact lift h
    | add x seen =>
      simp only [hop, set_now] at h
      by_cases hm : m = x
      · subst hm
        simp only [↓reduceIte] at h
        have hc : counts rule v (replayWith rule v es) e = true := by
          cases hcc : counts rule v (replayWith rule v es) e with
          | true => rfl
          | false => simp [hcc] at h
        simp only [counts, hop, Bool.and_eq_true, Bool.not_eq_true', Bool.or_eq_true,
          beq_iff_eq] at hc
        refine ⟨[], e, es, rfl, Or.inr (Or.inl ⟨seen, hop, hc.1, fun hr => ?_⟩)⟩
        rcases hc.2 with hd | hmem
        · rw [hr] at hd; exact absurd hd (by decide)
        · exact hmem
      · simp only [hm, ↓reduceIte] at h; exact lift h
    | remove x =>
      simp only [hop, set_now] at h
      by_cases hm : m = x
      · subst hm
        simp only [↓reduceIte] at h
        split at h <;> simp at h
      · simp only [hm, ↓reduceIte] at h; exact lift h
    | invite => simp only [hop] at h; exact lift h
    | invited i =>
      simp only [hop, set_now] at h
      by_cases hm : m = e.account
      · simp only [hm, ↓reduceIte] at h
        have hc : counts rule v (replayWith rule v es) e = true := by
          cases hcc : counts rule v (replayWith rule v es) e with
          | true => rfl
          | false => simp [hcc] at h
        simp only [counts, hop] at hc
        exact ⟨[], e, es, rfl, Or.inr (Or.inr ⟨i, hop, hm.symm, hc⟩)⟩
      · simp only [hm, ↓reduceIte] at h; exact lift h
    | key => simp only [hop] at h; exact lift h
    | anchor seen => simp only [hop] at h; exact lift h

/-- **A live invite rests on a counting `Invite`**: not void and (closed) minted by a device of an
account that stood when it was ordered. An invite whose minter's standing is void admits nobody,
and one whose minter left by a `Remove` is ended by that `Remove`. -/
theorem invite_rests (rule : Rule) (v : Entry → Bool) (es : List Entry) (i : Nat)
    (h : (replayWith rule v es).live i = true) :
    ∃ post e pre, es = post ++ e :: pre ∧ pre.length = i ∧ e.op = .invite ∧ v e = false ∧
      (rule = .closed → (replayWith rule v pre).now e.account = some .member) := by
  induction es with
  | nil => simp [replayWith] at h
  | cons e es ih =>
    have lift := fun h' => lift_split e (ih h')
    simp only [replayWith, apply] at h
    cases hop : e.op with
    | root => simp only [hop, St.set] at h; exact lift h
    | add x seen => simp only [hop, St.set] at h; exact lift h
    | remove x => simp [hop] at h
    | invite =>
      simp only [hop] at h
      by_cases hi : i = es.length
      · simp only [hi, ↓reduceIte, counts, hop, Bool.and_eq_true, Bool.not_eq_true',
          Bool.or_eq_true, beq_iff_eq] at h
        refine ⟨[], e, es, rfl, hi.symm, hop, h.1, fun hr => ?_⟩
        rcases h.2 with hd | hmem
        · rw [hr] at hd; exact absurd hd (by decide)
        · exact hmem
      · simp only [hi, ↓reduceIte] at h; exact lift h
    | invited j =>
      simp only [hop, Bool.and_eq_true] at h
      exact lift h.2
    | key => simp only [hop] at h; exact lift h
    | anchor seen => simp only [hop] at h; exact lift h

/-! ## Two verifiers -/

inductive Verdict where
  | ok
  /-- A wait, ended by reading the named log to the named length. -/
  | behind (account length : Nat)
  | refused
deriving DecidableEq, Repr

/-- The first length the log names that the verifier has not read. -/
def short (held : Nat → Nat) (es : List Entry) : Option (Nat × Nat) :=
  (spans es).find? fun p => held p.1 < p.2

theorem place_le_held {held : Nat → Nat} {es : List Entry} (h : short held es = none) (a : Nat) :
    place es a ≤ held a := by
  simp only [short, List.find?_eq_none, decide_eq_true_eq, Nat.not_lt] at h
  exact maxOf_le h a

theorem short_mono {h1 h2 : Nat → Nat} (hle : ∀ a, h1 a ≤ h2 a) {es : List Entry}
    (h : short h1 es = none) : short h2 es = none := by
  simp only [short, List.find?_eq_none, decide_eq_true_eq, Nat.not_lt] at h ⊢
  exact fun p hp => Nat.le_trans (h p hp) (hle p.1)

theorem voided_trunc {logs : Nat → List AOp} {held : Nat → Nat} {es : List Entry}
    (h : ∀ a, place es a ≤ held a) : voided (trunc logs held) es = voided logs es := by
  funext e
  simp only [voided, trunc, dismissedIn_take _ (h e.account)]

/-- A verifier judges an entry: it waits on the first length it has not read, and otherwise
judges on its own copy. -/
def judge (rule : Rule) (logs : Nat → List AOp) (held : Nat → Nat) (es : List Entry)
    (e : Entry) : Verdict :=
  match short held (e :: es) with
  | some (a, n) => .behind a n
  | none => if admits rule (trunc logs held) es e then .ok else .refused

theorem admits_trunc {rule : Rule} {logs : Nat → List AOp} {held : Nat → Nat} {es : List Entry}
    {e : Entry} (h : short held (e :: es) = none) :
    admits rule (trunc logs held) es e = admits rule logs es e := by
  have hp := place_le_held h
  have hp' : ∀ a, place es a ≤ held a := fun a => Nat.le_trans (place_mono e es a) (hp a)
  have hlen : e.len ≤ held e.account := Nat.le_trans (len_le_place e es) (hp e.account)
  simp only [admits, admitsLoose, replay, voided_trunc hp, voided_trunc hp']
  simp only [trunc, seated_take _ hlen]

/-- **`Behind` never splits.** A verifier holding less of the account logs waits, or answers
exactly what one holding more answers. -/
theorem judge_agrees (rule : Rule) (logs : Nat → List AOp) {h1 h2 : Nat → Nat}
    (hle : ∀ a, h1 a ≤ h2 a) (es : List Entry) (e : Entry) :
    (∃ a n, judge rule logs h1 es e = .behind a n) ∨
      judge rule logs h1 es e = judge rule logs h2 es e := by
  cases hs : short h1 (e :: es) with
  | some p => exact Or.inl ⟨p.1, p.2, by simp [judge, hs]⟩
  | none =>
    right
    simp only [judge, hs, short_mono hle hs, admits_trunc hs, admits_trunc (short_mono hle hs)]

/-- **What the component orders, no device refuses.** The deployment's component holds every
account log whole and a device a prefix of each: the device answers as the component did, or
waits for a read the component serves. -/
theorem ordered_never_refused (rule : Rule) (logs : Nat → List AOp) {held full : Nat → Nat}
    (hle : ∀ a, held a ≤ full a) (es : List Entry) (e : Entry)
    (h : judge rule logs full es e = .ok) :
    judge rule logs held es e = .ok ∨ ∃ a n, judge rule logs held es e = .behind a n := by
  rcases judge_agrees rule logs hle es e with hb | heq
  · exact Or.inr hb
  · exact Or.inl (heq.trans h)

/-- **What a device admits, the component orders.** -/
theorem admitted_is_ordered (rule : Rule) (logs : Nat → List AOp) {held full : Nat → Nat}
    (hle : ∀ a, held a ≤ full a) (es : List Entry) (e : Entry)
    (h : judge rule logs held es e = .ok) : judge rule logs full es e = .ok := by
  rcases judge_agrees rule logs hle es e with ⟨a, n, hb⟩ | heq
  · rw [hb] at h
    exact Verdict.noConfusion h
  · exact heq ▸ h

/-- A verifier reads a log: every entry in order, stopping at the first it does not admit. -/
def verify (rule : Rule) (logs : Nat → List AOp) (held : Nat → Nat) : List Entry → Verdict
  | [] => .ok
  | e :: es =>
    match verify rule logs held es with
    | .ok => judge rule logs held es e
    | r => r

theorem verify_agrees (rule : Rule) (logs : Nat → List AOp) {h1 h2 : Nat → Nat}
    (hle : ∀ a, h1 a ≤ h2 a) (es : List Entry) :
    (∃ a n, verify rule logs h1 es = .behind a n) ∨
      verify rule logs h1 es = verify rule logs h2 es := by
  induction es with
  | nil => exact Or.inr rfl
  | cons e es ih =>
    rcases ih with ⟨a, n, hb⟩ | heq
    · exact Or.inl ⟨a, n, by simp [verify, hb]⟩
    · simp only [verify, ← heq]
      cases hv : verify rule logs h1 es with
      | ok => exact judge_agrees rule logs hle es e
      | behind a n => exact Or.inl ⟨a, n, rfl⟩
      | refused => exact Or.inr rfl

/-- **Who stands is one answer**: a verifier that has read every length the log names holds the
standings of one that has read everything. -/
theorem status_agrees (rule : Rule) (logs : Nat → List AOp) {held : Nat → Nat} {es : List Entry}
    (h : short held es = none) : replay rule (trunc logs held) es = replay rule logs es := by
  simp only [replay, voided_trunc (place_le_held h)]

/-! ## Recipients -/

/-- **The recipient is read at the place**: the newest generation of the member's log at the
greatest length the audience log names. No entry states it, and no member keeps a second length
beside its place. -/
def recipient (logs : Nat → List AOp) (es : List Entry) (m : Nat) : Option Nat :=
  if place es m = 0 then none else some (gen (logs m) (place es m))

/-- **Recipients are a function of the log**: two verifiers that have read what the log names
wrap each member at one generation. -/
theorem recipient_agrees (logs : Nat → List AOp) {held : Nat → Nat} {es : List Entry}
    (h : short held es = none) (m : Nat) :
    recipient (trunc logs held) es m = recipient logs es m := by
  simp only [recipient, trunc, gen_take _ (place_le_held h m)]

def Entry.admitsAccount (e : Entry) (m : Nat) : Bool :=
  match e.op with
  | .root | .invited _ => e.account == m
  | .add x _ => x == m
  | _ => false

/-- The log as it stood when `m` was last wrapped: at the newest `Key`, or at `m`'s admission
after it. -/
def wrappedIn (m : Nat) : List Entry → List Entry
  | [] => []
  | e :: es => if e.op == .key || e.admitsAccount m then e :: es else wrappedIn m es

/-- The generation of its account `m`'s newest wrap was made to. -/
def wrapped (logs : Nat → List AOp) (es : List Entry) (m : Nat) : Option Nat :=
  recipient logs (wrappedIn m es) m

/-- **A generation is owed** to a member whose recipient has moved since it was wrapped. -/
def stale (logs : Nat → List AOp) (es : List Entry) (m : Nat) : Bool :=
  wrapped logs es m != recipient logs es m

/-- **A `Key` wraps every member at its place**, and writes nothing of any of them. -/
theorem key_wraps_all (logs : Nat → List AOp) (es : List Entry) (a d l m : Nat) :
    stale logs (⟨a, d, l, .key⟩ :: es) m = false := by
  simp [stale, wrapped, wrappedIn]

/-! ## What a `Key` used to carry

As 4a first landed, a `Key` filed the members whose length it moved and committed to every
member's: an unfiled member kept the length it was last filed at, and a verifier walked every
member to refuse a `Key` that left one behind its place. A component that checks the filed rows
and counts the wraps, and not the commitment, orders such a `Key`. -/

def filedSuits (st : St) (es : List Entry) (filed : List (Nat × Nat)) : Bool :=
  filed.all fun p => st.now p.1 == some .member && decide (place es p.1 ≤ p.2)

def members (st : St) (es : List Entry) : List Nat :=
  ((spans es).map (·.1)).eraseDups.filter fun m => st.now m == some .member

/-- The members such a `Key` left behind: standing, not filed, kept short of their place. -/
def behind (st : St) (es : List Entry) (kept : Nat → Nat) (filed : List (Nat × Nat)) : List Nat :=
  (members st es).filter fun m => !filed.any (·.1 == m) && decide (kept m < place es m)

/-- A device's judgement of such a `Key`, its signer standing. -/
def deviceBefore (st : St) (es : List Entry) (kept : Nat → Nat) (filed : List (Nat × Nat)) : Bool :=
  filedSuits st es filed && (behind st es kept filed).isEmpty

/-- The component's without the commitment: the filed rows, and one wrap a member. -/
def countOnly (st : St) (es : List Entry) (filed : List (Nat × Nat)) (wraps : Nat) : Bool :=
  filedSuits st es filed && wraps == (members st es).length

/-- Ann founds, adds B, and anchors past her rotation. Ann was last filed at 2, B at 1. -/
def moved : List Entry := [⟨0, 0, 4, .anchor []⟩, ⟨0, 0, 2, .add 5 1⟩, ⟨0, 0, 2, .root⟩]
def keptAt : Nat → Nat
  | 0 => 2
  | _ => 1

def world' : Nat → List AOp
  | 0 => [.seat 0, .seat 1, .dismiss 1, .rotate]
  | _ => [.seat 0]

/-- **The component orders what every device refuses**: B's `Key` files nobody and holds two
wraps. Under the rule here the same `Key` names nobody, is admitted by both, and wraps Ann at
the generation her place names. -/
theorem count_only_orders :
    countOnly (replay .closed world' moved) moved [] 2 = true ∧
    deviceBefore (replay .closed world' moved) moved keptAt [] = false ∧
    behind (replay .closed world' moved) moved keptAt [] = [0] ∧
    admits .closed world' moved ⟨5, 0, 1, .key⟩ = true ∧
    recipient world' (⟨5, 0, 1, .key⟩ :: moved) 0 = some 1 ∧
    stale world' (⟨5, 0, 1, .key⟩ :: moved) 0 = false := by decide

/-- **A moved recipient owes a generation**, which any member's `Key` pays for every member. -/
theorem moved_owes_a_key :
    stale world' [⟨0, 0, 4, .anchor []⟩, ⟨0, 0, 2, .key⟩, ⟨0, 0, 2, .add 5 1⟩, ⟨0, 0, 2, .root⟩] 0
      = true ∧
    stale world' [⟨0, 0, 4, .anchor []⟩, ⟨0, 0, 2, .key⟩, ⟨0, 0, 2, .add 5 1⟩, ⟨0, 0, 2, .root⟩] 5
      = false ∧
    stale world' [⟨5, 0, 1, .anchor [(0, 4)]⟩, ⟨0, 0, 2, .key⟩, ⟨0, 0, 2, .add 5 1⟩,
      ⟨0, 0, 2, .root⟩] 0 = true := by decide

/-! ## Probe w12: what a removed device's guest admitted

Ann is account 0. Her log seats device 0, seats device 1 (D2), dismisses D2 and rotates. Every
other account's log seats one device. G is 1, H is 2, I is 3, J is 4 and B is 5. -/

def world : Nat → List AOp
  | 0 => [.seat 0, .seat 1, .dismiss 1, .rotate]
  | _ => [.seat 0]

def root : Entry := ⟨0, 0, 2, .root⟩
/-- D2 adds G. -/
def addG : Entry := ⟨0, 1, 2, .add 1 1⟩
/-- Ann's device anchors past D2's dismissal: the place moves. -/
def past : Entry := ⟨0, 0, 4, .anchor []⟩

def status (rule : Rule) (es : List Entry) (m : Nat) : Option Now := (replay rule world es).now m

/-- **Added** (w12, red on the code): G is out, and H, whom G added, stays. -/
theorem guests_guest_stays :
    status .direct [past, ⟨1, 0, 1, .add 2 1⟩, addG, root] 1 = some .dropped ∧
    status .direct [past, ⟨1, 0, 1, .add 2 1⟩, addG, root] 2 = some .member := by decide

theorem guests_guest_dropped :
    status .closed [past, ⟨1, 0, 1, .add 2 1⟩, addG, root] 2 = some .dropped := by decide

/-- **Invited** and **InvitedThenAdded**: H joined under G's invite; G joined under D2's and added H. -/
theorem invited_guest_stays :
    status .direct [past, ⟨2, 0, 1, .invited 2⟩, ⟨1, 0, 1, .invite⟩, addG, root] 2 = some .member ∧
    status .closed [past, ⟨2, 0, 1, .invited 2⟩, ⟨1, 0, 1, .invite⟩, addG, root] 2 = some .dropped ∧
    status .direct [past, ⟨1, 0, 1, .add 2 1⟩, ⟨1, 0, 1, .invited 1⟩, ⟨0, 1, 2, .invite⟩, root] 2
      = some .member ∧
    status .closed [past, ⟨1, 0, 1, .add 2 1⟩, ⟨1, 0, 1, .invited 1⟩, ⟨0, 1, 2, .invite⟩, root] 2
      = some .dropped := by decide

/-- **Depth3**: I, whom H added. -/
theorem depth3_stays :
    status .direct [past, ⟨2, 0, 1, .add 3 1⟩, ⟨1, 0, 1, .add 2 1⟩, addG, root] 3 = some .member ∧
    status .closed [past, ⟨2, 0, 1, .add 3 1⟩, ⟨1, 0, 1, .add 2 1⟩, addG, root] 3 = some .dropped ∧
    status .closed [past, ⟨2, 0, 1, .add 3 1⟩, ⟨1, 0, 1, .add 2 1⟩, addG, root] 2 = some .dropped := by
  decide

/-- **Controls**: whom Ann's kept device added, and whom a member it added then added, stay. -/
theorem controls_stay :
    status .closed [past, ⟨0, 0, 2, .add 2 1⟩, addG, root] 2 = some .member ∧
    status .closed [past, ⟨5, 0, 1, .add 2 1⟩, ⟨0, 0, 2, .add 5 1⟩, addG, root] 2 = some .member ∧
    status .closed [past, ⟨5, 0, 1, .add 2 1⟩, ⟨0, 0, 2, .add 5 1⟩, addG, root] 5 = some .member := by
  decide

/-- **A minter that is out** (w12, keyless, red on the code): G's unused invite admits J after the
cleanup under today's rule, and nobody under the closed one. -/
theorem minter_left_admits :
    admits .direct world [past, ⟨1, 0, 1, .invite⟩, addG, root] ⟨4, 0, 1, .invited 2⟩ = true ∧
    admits .closed world [past, ⟨1, 0, 1, .invite⟩, addG, root] ⟨4, 0, 1, .invited 2⟩ = false := by
  decide

/-- A minter that left by a `Remove`: the `Remove` ends its unused invite under either rule, and
whoever had joined under it stays, for a choice takes one account. -/
theorem minter_removed :
    admits .closed world [⟨0, 0, 2, .remove 5⟩, ⟨5, 0, 1, .invite⟩, ⟨0, 0, 2, .add 5 1⟩, root]
      ⟨4, 0, 1, .invited 2⟩ = false ∧
    status .closed [⟨0, 0, 2, .remove 5⟩, ⟨2, 0, 1, .invited 2⟩, ⟨5, 0, 1, .invite⟩,
      ⟨0, 0, 2, .add 5 1⟩, root] 2 = some .member := by decide

/-- **An honest member cannot vouch twice**: while G's `Add` of H stands, Ann's kept device's
`Add` of H is refused, so H rests on G alone. -/
theorem second_add_refused :
    admits .closed world [⟨1, 0, 1, .add 2 1⟩, addG, root] ⟨0, 0, 2, .add 2 1⟩ = false := by decide

/-- **An honest guest's guest returns** in two entries, each by a device that holds the row and a
pin: G, then H, whom G or Ann's device may add once G stands. Until then H is `dropped`. -/
theorem honest_guest_returns :
    admits .closed world [past, ⟨1, 0, 1, .add 2 1⟩, addG, root] ⟨0, 0, 4, .add 2 1⟩ = true ∧
    admits .closed world [past, ⟨1, 0, 1, .add 2 1⟩, addG, root] ⟨0, 0, 4, .add 1 1⟩ = true ∧
    admits .closed world [⟨0, 0, 4, .add 1 1⟩, past, ⟨1, 0, 1, .add 2 1⟩, addG, root]
      ⟨1, 0, 1, .add 2 1⟩ = true ∧
    status .closed [⟨1, 0, 1, .add 2 1⟩, ⟨0, 0, 4, .add 1 1⟩, past, ⟨1, 0, 1, .add 2 1⟩, addG, root] 2
      = some .member := by decide

/-- An anchor that names a member is the same move: it is refused when its own lengths drop whom
it names, and each recipient is read at the place the log then names. -/
theorem anchor_leaves_out_dropped :
    admits .closed world [⟨1, 0, 1, .add 2 1⟩, addG, root] ⟨0, 0, 4, .anchor [(1, 1)]⟩ = false ∧
    admits .closed world [⟨1, 0, 1, .add 2 1⟩, addG, root] ⟨0, 0, 4, .anchor []⟩ = true ∧
    recipient world [past, ⟨1, 0, 1, .add 2 1⟩, addG, root] 0 = some 1 ∧
    recipient world [⟨1, 0, 1, .add 2 1⟩, addG, root] 0 = some 0 := by decide

/-! ## Closure is over entries, not accounts -/

/-- keys.md's first shape: an account's standing and who last wrote it. -/
structure Rec where
  account : Nat
  now : Now
  writer : Option (Nat × Nat × Nat)
deriving DecidableEq, Repr

def Rec.falls (logs : Nat → List AOp) (es : List Entry) (recs : List Rec) (r : Rec) : Bool :=
  match r.writer with
  | none => false
  | some (a, d, len) =>
    dismissedIn (logs a) len (place es a) d ||
      recs.any fun q => q.account == a && q.now == .dropped

def settle (logs : Nat → List AOp) (es : List Entry) : Nat → List Rec → List Rec
  | 0, recs => recs
  | fuel + 1, recs =>
    settle logs es fuel (recs.map fun r => if r.falls logs es recs then { r with now := .dropped } else r)

/-- The fold that drops what the accounts now dropped signed. `Add` and `Remove` only. -/
def byAccount (logs : Nat → List AOp) : List Entry → List Rec
  | [] => []
  | e :: es =>
    let recs := byAccount logs es
    let put := fun (m : Nat) (n : Now) (w : Option (Nat × Nat × Nat)) =>
      ⟨m, n, w⟩ :: recs.filter (·.account != m)
    let recs := match e.op with
      | .root => put e.account .member none
      | .add m _ => put m .member (some (e.account, e.device, e.len))
      | .remove m => put m .gone (some (e.account, e.device, e.len))
      | _ => recs
    settle logs (e :: es) recs.length recs

/-- **An account that removes itself hides what it admitted**: D2 adds G, G adds H, G leaves.
G's standing is then `gone` by its own device, which nothing dismissed, so a fold over accounts
keeps H; the entry H rests on, G's `Add` of it, rests on D2's void entry, and `replay` drops H. -/
theorem account_closure_bypassed :
    let es := [past, ⟨1, 0, 1, .remove 1⟩, ⟨1, 0, 1, .add 2 1⟩, addG, root]
    ((byAccount world es).find? (·.account == 2)).map (·.now) = some .member ∧
    status .closed es 2 = some .dropped ∧ status .closed es 1 = some .dropped := by decide

/-- The fold in the shape the code takes: every entry that speaks of an account or mints an
invite is a node that names the entry its signer's account stood on. A node is dead when its
signer's device is dismissed past its anchor, or the node it rests on is dead; a join rests on
its invite and is never dead by its own signer. Dead is never undone, so a place's move sweeps
the nodes under the entries it voids and no other. -/
structure Node where
  idx : Nat
  entry : Entry
  rests : Option Nat
deriving DecidableEq, Repr

structure Tree where
  nodes : List Node
  /-- The node that last spoke of each account. -/
  last : List (Nat × Nat)
  /-- Invites minted, unspent and before no `Remove`. -/
  open_ : List Nat
deriving DecidableEq, Repr

def Tree.lastOf (t : Tree) (a : Nat) : Option Nat := (t.last.find? (·.1 == a)).map (·.2)

def Tree.speak (t : Tree) (m idx : Nat) : List (Nat × Nat) := (m, idx) :: t.last.filter (·.1 != m)

def tree : List Entry → Tree
  | [] => ⟨[], [], []⟩
  | e :: es =>
    let t := tree es
    let at_ := es.length
    let node := fun (rests : Option Nat) => ⟨at_, e, rests⟩ :: t.nodes
    match e.op with
    | .root => ⟨node none, t.speak e.account at_, t.open_⟩
    | .add m _ => ⟨node (t.lastOf e.account), t.speak m at_, t.open_⟩
    | .remove m => ⟨node (t.lastOf e.account), t.speak m at_, []⟩
    | .invite => ⟨node (t.lastOf e.account), t.last, at_ :: t.open_⟩
    | .invited i => ⟨node (some i), t.speak e.account at_, t.open_.filter (· != i)⟩
    | .key | .anchor _ => t

/-- The dead nodes, oldest judged first. -/
def dead (logs : Nat → List AOp) (es : List Entry) : List Node → List Nat
  | [] => []
  | n :: older =>
    let below := dead logs es older
    let own := match n.entry.op with
      | .root | .invited _ => false
      | _ => voided logs es n.entry
    let rested := match n.entry.op, n.rests with
      | .root, _ => false
      | _, some r => below.contains r
      | _, none => true
    if own || rested then n.idx :: below else below

def Tree.now (logs : Nat → List AOp) (es : List Entry) (t : Tree) (m : Nat) : Option Now :=
  (t.lastOf m).bind fun idx => (t.nodes.find? (·.idx == idx)).map fun n =>
    if (dead logs es t.nodes).contains idx then .dropped
    else match n.entry.op with
      | .remove _ => .gone
      | _ => .member

def Tree.live (logs : Nat → List AOp) (es : List Entry) (t : Tree) (i : Nat) : Bool :=
  t.open_.contains i && !(dead logs es t.nodes).contains i

theorem tree_drops_the_bypass :
    let es := [past, ⟨1, 0, 1, .remove 1⟩, ⟨1, 0, 1, .add 2 1⟩, addG, root]
    (tree es).now world es 2 = some .dropped := by decide

/-! ## The fold whose size follows who stands

`Tree` keeps a node an entry, and a standing its chain of entries to the root, so two members
who add each other back grow it by a node an entry (`chain_grows`). What a standing needs of its
chain is less: the devices its admission came through, each with the anchor of its first
signature on the way. An account's anchors never move back, so a device's later signature on a
path it is already on dies exactly when its first does, and adds nothing. A `Path` holds each
device once, the fold of paths is a function of the audience log alone, and the account logs are
read only to ask whether a path is dead. -/

/-- The devices an admission came through: account, device, the anchor of its first signature. -/
abbrev Path := List (Nat × Nat × Nat)

def Path.on (p : Path) (a d : Nat) : Bool := p.any fun q => q.1 == a && q.2.1 == d

def Path.push (p : Path) (a d len : Nat) : Path := if p.on a d then p else (a, d, len) :: p

/-- **Dead**: a device on the path is dismissed between its anchor and its account's place. -/
def Path.dead (logs : Nat → List AOp) (es : List Entry) (p : Path) : Bool :=
  p.any fun q => dismissedIn (logs q.1) q.2.2 (place es q.1) q.2.1

/-- **A path holds a device once**, so it is no longer than the devices that ever signed. -/
theorem push_once {p : Path} (h : (p.map fun q => (q.1, q.2.1)).Nodup) (a d len : Nat) :
    ((p.push a d len).map fun q => (q.1, q.2.1)).Nodup := by
  unfold Path.push
  split
  · exact h
  · rename_i hon
    simp only [List.map_cons, List.nodup_cons]
    refine ⟨?_, h⟩
    intro hmem
    apply hon
    obtain ⟨q, hq, heq⟩ := List.mem_map.mp hmem
    simp only [Prod.mk.injEq] at heq
    simp only [Path.on, List.any_eq_true, Bool.and_eq_true, beq_iff_eq]
    exact ⟨q, hq, heq.1, heq.2⟩

structure Stand where
  /-- Each account spoken of: whether the last word admitted it, and what that word rests on. -/
  said : List (Nat × Bool × Path)
  /-- Invites minted and unspent, each with the path it rests on. A `Remove` ends those before it
  by its index and takes none away, so a path that holds only an ended invite is still kept. -/
  open_ : List (Nat × Path)
  /-- The index of the newest `Remove`: an invite minted before it is ended. -/
  cut : Nat
deriving DecidableEq, Repr

def Stand.of (s : Stand) (a : Nat) : Option (Bool × Path) := (s.said.find? (·.1 == a)).map (·.2)

def Stand.set (s : Stand) (m : Nat) (v : Bool × Path) : List (Nat × Bool × Path) :=
  (m, v) :: s.said.filter (·.1 != m)

def stand : List Entry → Stand
  | [] => ⟨[], [], 0⟩
  | e :: es =>
    let s := stand es
    let via : Path := match s.of e.account with
      | some v => v.2.push e.account e.device e.len
      | none => [(e.account, e.device, e.len)]
    match e.op with
    | .root => ⟨s.set e.account (true, []), s.open_, s.cut⟩
    | .add m _ => ⟨s.set m (true, via), s.open_, s.cut⟩
    | .remove m => ⟨s.set m (false, via), s.open_, es.length⟩
    | .invite => ⟨s.said, (es.length, via) :: s.open_, s.cut⟩
    | .invited i =>
      match s.open_.find? (·.1 == i) with
      | some v => ⟨s.set e.account (true, v.2), s.open_.filter (·.1 != i), s.cut⟩
      | none => s
    | .key | .anchor _ => s

def Stand.now (logs : Nat → List AOp) (es : List Entry) (s : Stand) (m : Nat) : Option Now :=
  (s.of m).map fun v => if v.2.dead logs es then .dropped else if v.1 then .member else .gone

def Stand.live (logs : Nat → List AOp) (es : List Entry) (s : Stand) (i : Nat) : Bool :=
  match s.open_.find? (·.1 == i) with
  | some v => decide (s.cut ≤ i) && !v.2.dead logs es
  | none => false

/-- The distinct paths a fold keeps: its nodes, were each path shared with its tails. -/
def Stand.paths (s : Stand) : List Path :=
  ((s.said.map (·.2.2)) ++ s.open_.map (·.2)).eraseDups

/-- Ann and B remove and add each other back, three times over. -/
def backAndForth : List Entry :=
  [⟨0, 0, 2, .add 5 1⟩, ⟨0, 0, 2, .remove 5⟩, ⟨5, 0, 1, .add 0 2⟩, ⟨5, 0, 1, .remove 0⟩,
   ⟨0, 0, 2, .add 5 1⟩, ⟨0, 0, 2, .remove 5⟩, ⟨5, 0, 1, .add 0 2⟩, ⟨5, 0, 1, .remove 0⟩,
   ⟨0, 0, 2, .add 5 1⟩, root]

/-- **A node an entry grows with the log**; a path does not: two members, two devices, and no
path longer than two however long they go on. -/
theorem chain_grows :
    (tree backAndForth).nodes.length = 10 ∧
    (tree (backAndForth.drop 4)).nodes.length = 6 ∧
    (stand backAndForth).paths.length = 1 ∧
    (stand (backAndForth.drop 4)).paths.length = 1 ∧
    (stand backAndForth).said.all (fun v => v.2.2.length ≤ 2) = true := by decide

/-- The form with one record an account, whose size is the accounts: each account's newest
admission, and by whom. -/
def newest : List Entry → List (Nat × Nat × Nat × Nat)
  | [] => []
  | e :: es =>
    match e.op with
    | .add m _ => (m, e.account, e.device, e.len) :: (newest es).filter (·.1 != m)
    | _ => newest es

/-- Dead by that form: the admitting device is dismissed, or its account's newest admission is
dead. -/
def newestDead (logs : Nat → List AOp) (es : List Entry) (rs : List (Nat × Nat × Nat × Nat)) :
    Nat → Nat → Bool
  | 0, _ => false
  | fuel + 1, m =>
    match rs.find? (·.1 == m) with
    | none => false
    | some r =>
      dismissedIn (logs r.2.1) r.2.2.2 (place es r.2.1) r.2.2.1 || newestDead logs es rs fuel r.2.1

/-- D2 adds G, G adds H, G leaves and H adds G back, then the cleanup. -/
def revouched : List Entry :=
  [past, ⟨2, 0, 1, .add 1 1⟩, ⟨1, 0, 1, .remove 1⟩, ⟨1, 0, 1, .add 2 1⟩, addG, root]

/-- **Why a standing keeps its path**: with one record an account, two guests who vouch for each
other again shed the dismissed device they came through, and both stay. A standing must hold the
devices it came through as they were when it was admitted; what it need not hold is a device
twice. -/
theorem newest_admission_launders :
    newestDead world revouched (newest revouched) 8 1 = false ∧
    newestDead world revouched (newest revouched) 8 2 = false ∧
    status .closed revouched 1 = some .dropped ∧ status .closed revouched 2 = some .dropped ∧
    (stand revouched).now world revouched 1 = some .dropped ∧
    (stand revouched).now world revouched 2 = some .dropped := by decide

/-- The paths answer w12 as `replay` does, the bypass among them. -/
theorem paths_answer :
    (stand [past, ⟨1, 0, 1, .add 2 1⟩, addG, root]).now world
      [past, ⟨1, 0, 1, .add 2 1⟩, addG, root] 2 = some .dropped ∧
    (stand [past, ⟨1, 0, 1, .remove 1⟩, ⟨1, 0, 1, .add 2 1⟩, addG, root]).now world
      [past, ⟨1, 0, 1, .remove 1⟩, ⟨1, 0, 1, .add 2 1⟩, addG, root] 2 = some .dropped ∧
    (stand [past, ⟨5, 0, 1, .add 2 1⟩, ⟨0, 0, 2, .add 5 1⟩, addG, root]).now world
      [past, ⟨5, 0, 1, .add 2 1⟩, ⟨0, 0, 2, .add 5 1⟩, addG, root] 2 = some .member := by decide

/-! ## Re-admission: the owed `Add` -/

/-- What one device holds of one dropped account: its membership row, and a pin of its root. -/
structure Seat where
  status : Now
  row : Bool
  pins : Bool
deriving DecidableEq, Repr

inductive Act where
  /-- A member's own write adds it. -/
  | add
  /-- A place moves past the device its standing rests on: no entry. -/
  | drop
  /-- Someone's `Remove`, of a member or of a dropped account. -/
  | remove
  | row
  | unrow
  | pin
  /-- The device's turn: the owed `Add`. -/
  | turn
deriving DecidableEq, Repr

def seat (s : Seat) : Act → Seat
  | .add => { s with status := .member }
  | .drop => if s.status = .member then { s with status := .dropped } else s
  | .remove => { s with status := .gone }
  | .row => { s with row := true }
  | .unrow => { s with row := false }
  | .pin => { s with pins := true }
  | .turn =>
      if s.status = .dropped ∧ s.row = true ∧ s.pins = true then { s with status := .member } else s

theorem gone_stays {s : Seat} (h : s.status = .gone) {a : Act} (ha : a ≠ .add) :
    (seat s a).status = .gone := by
  cases a <;> simp [seat, h] at ha ⊢

/-- **Removed by choice stays out**: after a `Remove`, no row, pin, drop or turn adds the account;
only a member's own write does. -/
theorem chosen_stays (s : Seat) (acts : List Act) (h : Act.add ∉ acts) :
    (acts.foldl seat (seat s .remove)).status = .gone := by
  suffices ∀ t : Seat, t.status = .gone → (acts.foldl seat t).status = .gone from this _ rfl
  induction acts with
  | nil => exact fun _ ht => ht
  | cons a acts ih =>
    intro t ht
    simp only [List.mem_cons, not_or] at h
    exact ih h.2 _ (gone_stays ht (Ne.symm h.1))

/-- **A dropped member comes back** with its row and a pin, however late they arrive. -/
theorem dropped_returns (s : Seat) (h : s.status = .dropped) :
    ([Act.row, .pin, .turn].foldl seat s).status = .member := by
  simp [seat, h]

/-- **One `Add` ends the debt for every device.** -/
theorem added_once (s : Seat) (h : s.status = .member) : seat s .turn = s := by
  simp [seat, h]

/-- **A row that never comes costs nothing.** -/
theorem rowless_waits (s : Seat) (h : s.status = .dropped) (hr : s.row = false) :
    seat s .turn = s := by
  simp [seat, h, hr]

/-- Today's rule: only the cleaning append adds, from the rows held then. -/
def once (s : Seat) : Act → Seat
  | .drop =>
      if s.status = .member ∧ ¬(s.row = true ∧ s.pins = true) then { s with status := .gone } else s
  | .turn => s
  | a => seat s a

/-- The replaced phone: the row lands after the cleanup, and the member is lost. -/
theorem late_row_lost :
    ([Act.drop, .row, .turn].foldl once ⟨.member, false, true⟩).status = .gone ∧
    ([Act.drop, .row, .turn].foldl seat ⟨.member, false, true⟩).status = .member := by
  decide

/-- A log in which a cleanup writes the op a choice writes. -/
def oneOp : Act → Act
  | .drop => .remove
  | a => a

/-- **One removal op cannot carry it**: nothing read from such a log answers both. -/
theorem one_op_cannot_tell (owes : List Act → Bool) :
    ¬(owes ([Act.drop].map oneOp) = true ∧ owes ([Act.remove].map oneOp) = false) := by
  have : [Act.drop].map oneOp = [Act.remove].map oneOp := by decide
  rw [this]
  intro h
  rw [h.1] at h
  exact Bool.noConfusion h.2

/-- **The fold tells them apart**, for a cleanup writes no op. Cleaned: owed. Chosen, before the
cleanup or after it: not owed. A `Remove` the dismissed device signed: owed, as the rows decide. -/
theorem fold_tells :
    status .closed [past, addG, root] 1 = some .dropped ∧
    status .closed [past, ⟨0, 0, 2, .remove 1⟩, addG, root] 1 = some .gone ∧
    status .closed [⟨0, 0, 4, .remove 1⟩, past, addG, root] 1 = some .gone ∧
    admits .closed world [past, addG, root] ⟨0, 0, 4, .remove 1⟩ = true ∧
    status .closed [past, ⟨0, 1, 2, .remove 5⟩, ⟨0, 0, 2, .add 5 1⟩, root] 5 = some .dropped := by
  decide

/-- A pin as an account log holds it: the device that signed it and the length it held. Today's
`Pin` keeps no signer, so a pin the dismissed device wrote stands (`crates/seal/src/log.rs`,
`Op::Pin`; read, not run), and with a row the deployment serves the owed `Add` returns the
account the cleanup dropped. Judged as any entry, it does not. -/
def pinStands (log : List AOp) (place d len : Nat) : Bool := !dismissedIn log len place d

theorem stolen_pin_readds :
    (seat ⟨.dropped, true, true⟩ .turn).status = .member ∧
    (seat ⟨.dropped, true, pinStands (world 0) 4 1 2⟩ .turn).status = .dropped ∧
    pinStands (world 0) 4 0 2 = true := by decide

/-! ## One door

What 4a first landed read "the root it pins" as the stored pin of a user, which may be the
directory's first answer, so a dropped account came back on a held row and the deployment's word
(probe w13: on `main` T stays out, on the branch one append names T again). An ordinary `Add`
asks more. There is one door: a dropped account is no member, and its row is owed the `Add` any
row is owed, under that `Add`'s bar. -/

/-- Where a device's belief that a root is a user's comes from. -/
inductive Pin where
  /-- The directory's first answer, kept: it says which root, and vouches for nothing. -/
  | named
  /-- A scan a device of the account signed into its log at index `at_`. -/
  | scanned (device at_ : Nat)
  /-- Met in another room, through a pinned member's entry that counts or does not. -/
  | via (counts : Bool)
deriving DecidableEq, Repr

/-- **A pin is an entry**: a scan counts while the device that signed it is not dismissed. -/
def Pin.counts (log : List AOp) : Pin → Bool
  | .named => false
  | .scanned d i => !dismissedIn log i log.length d
  | .via c => c

/-- What a device holds of one account in one room. -/
structure Holds where
  status : Option Now
  row : Bool
  pins : List Pin
deriving DecidableEq, Repr

/-- **The door**: the bar of every `Add` a device signs, of a dropped account as of a new one. -/
def door (log : List AOp) (h : Holds) : Bool :=
  h.status != some .member && h.status != some .gone && h.row && h.pins.any (Pin.counts log)

/-- 4a as first landed: a dropped account's held row and stored pin sufficed. -/
def backDoor (h : Holds) : Bool := h.status == some .dropped && h.row && !h.pins.isEmpty

/-- Probe w1's fay, whom the replaced phone added, and probe w13's T, whom the stolen phone
added, as the kept device holds them: dropped, the row held, the directory's answer. -/
def fay : Holds := ⟨some .dropped, true, [.named]⟩
def tia : Holds := ⟨some .dropped, true, [.named]⟩

/-- **Nothing the device holds tells them apart**: no rule over it returns fay and keeps T out.
Nor does a scan by the removed phone, which a thief's hand writes as the owner's did. -/
theorem held_cannot_tell (f : Holds → Bool) : ¬(f fay = true ∧ f tia = false) := by
  intro h
  have : fay = tia := rfl
  rw [this] at h
  rw [h.1] at h
  exact Bool.noConfusion h.2

/-- **The cleanup undone** (w13 on the branch), and shut. -/
theorem back_door_undoes : backDoor tia = true ∧ door (world 0) tia = false := by decide

/-- Who opens the door: a scan by a device the account still holds (w4), or a member met through
a counting entry (w5). Who does not: the directory, a scan the dismissed device signed (w13), a
via whose entry is void, a row that is not held (w8), an account removed by choice (w2, w3). -/
theorem door_opens :
    door (world 0) ⟨some .dropped, true, [.named, .scanned 0 3]⟩ = true ∧
    door (world 0) ⟨some .dropped, true, [.via true]⟩ = true ∧
    door (world 0) ⟨some .dropped, true, [.named, .scanned 1 1]⟩ = false ∧
    door (world 0) ⟨some .dropped, true, [.via false]⟩ = false ∧
    door (world 0) ⟨some .dropped, false, [.scanned 0 3]⟩ = false ∧
    door (world 0) ⟨some .gone, true, [.scanned 0 3]⟩ = false := by decide

theorem door_needs_a_pin {log : List AOp} {h : Holds} (hd : door log h = true) :
    ∃ p ∈ h.pins, p.counts log = true := by
  simp only [door, Bool.and_eq_true, List.any_eq_true] at hd
  exact hd.2

/-- **The directory opens nothing**, whatever else is held. -/
theorem named_opens_nothing {log : List AOp} {h : Holds} (hp : ∀ p ∈ h.pins, p = .named) :
    door log h = false := by
  cases hd : door log h with
  | false => rfl
  | true =>
    obtain ⟨p, hmem, hc⟩ := door_needs_a_pin hd
    rw [hp p hmem] at hc
    exact absurd hc (by simp [Pin.counts])

/-- **Trust is read as held.** A room's log is judged at its places, so that two verifiers
agree; what a device trusts it judges with everything it holds, its own account's log to its
tip first of all. -/
def asHeld (logs : Nat → List AOp) (held : Nat → Nat) (es : List Entry) : St :=
  replayWith .closed
    (fun e => dismissedIn (logs e.account) e.len (max (place es e.account) (held e.account)) e.device)
    es

/-- Another room D2 added T to, its cleanup not yet ordered: at its place T stands, and a `via`
read there would open the door of the room just cleaned. Read as Ann's device holds her log, T
does not stand, and the member her kept device added does. -/
theorem via_as_held :
    status .closed [⟨0, 1, 2, .add 3 1⟩, ⟨0, 0, 2, .add 5 1⟩, root] 3 = some .member ∧
    (asHeld world (fun _ => 4) [⟨0, 1, 2, .add 3 1⟩, ⟨0, 0, 2, .add 5 1⟩, root]).now 3
      = some .dropped ∧
    (asHeld world (fun _ => 4) [⟨0, 1, 2, .add 3 1⟩, ⟨0, 0, 2, .add 5 1⟩, root]).now 5
      = some .member := by decide

theorem set_mono {s s' : St} (h : ∀ m, s'.now m = some .member → s.now m = some .member)
    (a : Nat) {n n' : Now} (hn : n' = .member → n = .member) (m : Nat) :
    (s'.set a n').now m = some .member → (s.set a n).now m = some .member := by
  simp only [set_now]
  split
  · intro h'
    simp only [Option.some.injEq] at h'
    simp [hn h']
  · exact h m

theorem pick_mono {c c' : Bool} (hc : c' = true → c = true) :
    (if c' then Now.member else Now.dropped) = .member →
      (if c then Now.member else Now.dropped) = .member := by
  cases c' <;> cases c <;> simp_all

theorem pick_gone (c c' : Bool) :
    (if c' then Now.gone else Now.dropped) = .member →
      (if c then Now.gone else Now.dropped) = .member := by
  cases c' <;> simp

/-- **Reading as held only drops**: with more entries void, whoever stands stood, and whatever
invite is live was live. So a device that trusts as it holds trusts nobody the log does not
name. -/
theorem held_only_drops (v v' : Entry → Bool) (hv : ∀ e, v e = true → v' e = true)
    (es : List Entry) :
    (∀ m, (replayWith .closed v' es).now m = some .member →
      (replayWith .closed v es).now m = some .member) ∧
    (∀ i, (replayWith .closed v' es).live i = true → (replayWith .closed v es).live i = true) := by
  induction es with
  | nil => exact ⟨fun _ h => by simp [replayWith] at h, fun _ h => by simp [replayWith] at h⟩
  | cons e es ih =>
    obtain ⟨ihm, ihl⟩ := ih
    have hc : counts .closed v' (replayWith .closed v' es) e = true →
        counts .closed v (replayWith .closed v es) e = true := by
      unfold counts
      cases hop : e.op <;> simp only [closed_not_direct, Bool.false_or, Bool.and_eq_true,
        Bool.not_eq_true', beq_iff_eq] <;> first
        | exact fun _ => trivial
        | exact fun h => ihl _ h
        | exact fun h => ⟨by
            cases hve : v e with
            | false => rfl
            | true => rw [hv e hve] at h; exact absurd h.1 (by simp), ihm _ h.2⟩
    constructor
    · intro m
      simp only [replayWith, apply]
      cases hop : e.op with
      | root => exact set_mono ihm _ (fun h => h) m
      | add x seen => exact set_mono ihm _ (pick_mono hc) m
      | remove x => exact set_mono ihm _ (pick_gone _ _) m
      | invite => exact ihm m
      | invited j => exact set_mono ihm _ (pick_mono hc) m
      | key => exact ihm m
      | anchor seen => exact ihm m
    · intro i
      simp only [replayWith, apply]
      cases hop : e.op with
      | root => exact ihl i
      | add x seen => exact ihl i
      | remove x => exact id
      | invite =>
        show (if i = es.length then _ else _) = true → (if i = es.length then _ else _) = true
        split
        · exact hc
        · exact ihl i
      | invited j =>
        intro h
        simp only [Bool.and_eq_true] at h ⊢
        exact ⟨h.1, ihl i h.2⟩
      | key => exact ihl i
      | anchor seen => exact ihl i

theorem mem_drop_take {x : AOp} : ∀ {l : List AOp} {a k : Nat},
    x ∈ (l.take a).drop k → x ∈ l.drop k
  | [], _, _, h => by simp at h
  | _ :: _, 0, _, h => by simp at h
  | _ :: _, _ + 1, 0, h => by
    simp only [List.drop_zero] at h ⊢
    exact List.mem_of_mem_take h
  | _ :: l, a + 1, k + 1, h => by
    simp only [List.take_succ_cons, List.drop_succ_cons] at h ⊢
    exact mem_drop_take h

/-- So whoever stands as a device holds the logs stands in the log at its places. -/
theorem as_held_stands {logs : Nat → List AOp} {held : Nat → Nat} {es : List Entry} {m : Nat}
    (h : (asHeld logs held es).now m = some .member) :
    (replay .closed logs es).now m = some .member := by
  refine (held_only_drops (voided logs es) _ ?_ es).1 m h
  intro e he
  simp only [voided, dismissedIn, List.any_eq_true] at he ⊢
  obtain ⟨op, hmem, hd⟩ := he
  refine ⟨op, ?_, hd⟩
  have hle : place es e.account ≤ max (place es e.account) (held e.account) := Nat.le_max_left _ _
  rw [← take_take_le (logs e.account) hle] at hmem
  exact mem_drop_take hmem

/-! ## The owed entry -/

def dismissalFrom : List AOp → Nat → Nat
  | [], _ => 0
  | op :: rest, i => max (if op.severs then i + 1 else 0) (dismissalFrom rest (i + 1))

/-- One past the newest entry of an account's log that dismisses a device; 0 when none does. -/
def dismissal (log : List AOp) : Nat := dismissalFrom log 0

theorem lt_dismissalFrom {log : List AOp} {i j : Nat} {op : AOp} (hj : log[j]? = some op)
    (hd : op.severs = true) : i + j + 1 ≤ dismissalFrom log i := by
  induction log generalizing i j with
  | nil => simp at hj
  | cons x rest ih =>
    simp only [dismissalFrom]
    cases j with
    | zero =>
      simp only [List.getElem?_cons_zero, Option.some.injEq] at hj
      subst hj
      simp only [hd, ↓reduceIte]
      exact Nat.le_max_left _ _
    | succ j =>
      simp only [List.getElem?_cons_succ] at hj
      have := ih (i := i + 1) hj
      exact Nat.le_trans (by omega) (Nat.le_trans this (Nat.le_max_right _ _))

theorem dismisses_severs {op : AOp} {d : Nat} (h : op.dismisses d = true) :
    op.severs = true := by
  cases op <;> simp_all [AOp.dismisses, AOp.severs]

/-- **Read, never kept**: an account owes an audience an entry while its place there is short of
its newest dismissal. -/
def owes (logs : Nat → List AOp) (es : List Entry) (a : Nat) : Bool :=
  decide (place es a < dismissal (logs a))

/-- **Any entry pays**: whatever names the account's log past the dismissal, its own anchor or
another member's `Key`, leaves nothing owed. -/
theorem any_entry_pays (logs : Nat → List AOp) (es : List Entry) (e : Entry) (a : Nat)
    (h : ∃ p ∈ e.lengths, p.1 = a ∧ dismissal (logs a) ≤ p.2) : owes logs (e :: es) a = false := by
  obtain ⟨p, hp, ha, hd⟩ := h
  simp only [owes, decide_eq_false_iff_not, Nat.not_lt, place, spans, maxOf_append]
  exact Nat.le_trans hd (Nat.le_trans (le_maxOf hp ha) (Nat.le_max_left _ _))

theorem owes_until_past :
    owes world [addG, root] 0 = true ∧ owes world [past, addG, root] 0 = false ∧
    owes world [⟨5, 0, 1, .anchor [(0, 4)]⟩, ⟨0, 0, 2, .add 5 1⟩, root] 0 = false ∧
    owes world [⟨5, 0, 1, .key⟩, ⟨0, 0, 2, .add 5 1⟩, root] 0 = true := by
  decide

/-- **A dismissed device pays nothing**: an admitted entry of a device that its account dismisses
at or past the entry's anchor leaves that account owing. With `admitted_counts`, whatever ends
the debt rests on no dismissed device. -/
theorem dismissed_owes {rule : Rule} {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : admits rule logs es e = true) {j : Nat} {op : AOp} (hj : e.len ≤ j)
    (hop : (logs e.account)[j]? = some op) (hd : op.dismisses e.device = true) :
    owes logs (e :: es) e.account = true := by
  have := lt_dismissalFrom (i := 0) hop (dismisses_severs hd)
  simp only [owes, decide_eq_true_eq, own_place h, dismissal]
  omega

/-- **The gap** (`keys-4a/KeyGap.lean`): D2, dismissed at 3, anchors at 2 and names its own
account at 4. As first landed the model admits it, reads Ann's recipient at the generation D2
never held, and leaves nothing owed. The second entry names Ann past the dismissal and short of
the rotation, which a comparison of generations lets by. -/
theorem key_gap :
    admitsLoose .closed world [root] ⟨0, 1, 2, .anchor [(0, 4)]⟩ = true ∧
    owes world [⟨0, 1, 2, .anchor [(0, 4)]⟩, root] 0 = false ∧
    recipient world [⟨0, 1, 2, .anchor [(0, 4)]⟩, root] 0 = some 1 ∧
    admitsLoose .closed world [root] ⟨0, 1, 2, .anchor [(0, 3)]⟩ = true ∧
    gen (world 0) 3 = gen (world 0) 2 ∧
    owes world [⟨0, 1, 2, .anchor [(0, 3)]⟩, root] 0 = false := by decide

/-- Closed: D2 names its account nowhere but its anchor, and its `Key` there, admitted by every
verifier until the place moves, pays nothing and moves no recipient. -/
theorem key_gap_closed :
    admits .closed world [root] ⟨0, 1, 2, .anchor [(0, 4)]⟩ = false ∧
    admits .closed world [root] ⟨0, 1, 2, .anchor [(0, 3)]⟩ = false ∧
    admits .closed world [root] ⟨0, 1, 2, .key⟩ = true ∧
    owes world [⟨0, 1, 2, .key⟩, root] 0 = true ∧
    recipient world [⟨0, 1, 2, .key⟩, root] 0 = some 0 ∧
    admits .closed world [past, root] ⟨0, 0, 4, .key⟩ = true ∧
    admits .closed world [root] ⟨0, 0, 4, .key⟩ = false := by decide

/-- What a dismissed device still signs: anything, anchored before its removal, while its
account's place is short of it. Each such entry is admitted by every verifier, as two verifiers
must agree, and is void at the first entry that names the log past the removal: its `Add` drops,
its `Remove` drops (the member is owed its way back, never gone by a void hand), its `Invite`
admits nobody, and the account owes until an entry that counts is ordered. -/
theorem before_the_place_moves :
    admits .closed world [root] ⟨0, 1, 2, .add 5 1⟩ = true ∧
    status .closed [past, ⟨0, 1, 2, .add 5 1⟩, root] 5 = some .dropped ∧
    status .closed [past, ⟨0, 1, 2, .remove 5⟩, ⟨0, 0, 2, .add 5 1⟩, root] 5 = some .dropped ∧
    admits .closed world [past, ⟨0, 1, 2, .invite⟩, root] ⟨4, 0, 1, .invited 1⟩ = false ∧
    owes world [⟨0, 1, 2, .invite⟩, ⟨0, 1, 2, .add 5 1⟩, root] 0 = true ∧
    admits .closed world [past, root] ⟨0, 1, 2, .anchor []⟩ = false := by decide

/-! ## Succession -/

/-- A successor of `old` at its first `k` entries: that prefix, continued. -/
def successor (old : List Entry) (k : Nat) (new : List Entry) : List Entry :=
  new ++ old.drop (old.length - k)

/-- **A successor inherits**: before its own entries, who stands is who stood at the prefix. -/
theorem inherits (rule : Rule) (logs : Nat → List AOp) (old : List Entry) (k : Nat) :
    replay rule logs (successor old k []) = replay rule logs (old.drop (old.length - k)) := rfl

def before : List Entry := [⟨0, 0, 2, .remove 5⟩, ⟨0, 0, 2, .add 5 1⟩, root]

/-- **A `Remove` past the prefix is not inherited**, and a witness that verified it re-signs it. -/
theorem tail_remove_lost : status .closed (successor before 2 []) 5 = some .member := by decide

theorem tail_remove_owed :
    admits .closed world (successor before 2 []) ⟨0, 0, 2, .remove 5⟩ = true ∧
    status .closed (successor before 2 [⟨0, 0, 2, .remove 5⟩]) 5 = some .gone := by decide

/-- **The cleanup crosses a succession**: an inherited standing falls when the successor's own
entry moves the place, and what the dismissed device signed past the prefix is signed by nobody. -/
theorem drop_crosses :
    status .closed (successor [⟨1, 0, 1, .add 2 1⟩, addG, root] 3 [past]) 2 = some .dropped ∧
    admits .closed world (successor [⟨0, 1, 2, .add 3 1⟩, addG, root] 2 [past]) ⟨0, 1, 2, .add 3 1⟩
      = false ∧
    admits .closed world (successor [⟨0, 1, 2, .add 3 1⟩, addG, root] 2 [past]) ⟨0, 1, 4, .add 3 1⟩
      = false := by decide

/-! ## Today's lookup by tip

An anchor is a length and a tip, and its log is found by the tip. A verifier whose copy is
shorter finds no log, and is told whether to wait by whether its copy has reached the length the
deployment last answered for it (`crates/seal/src/log.rs`, `short`, `Log::anchors`, `Log::keyless`;
read, not run). -/

def todayJudge (rule : Rule) (logs : Nat → List AOp) (held answered : Nat → Nat) (es : List Entry)
    (e : Entry) : Verdict :=
  if e.len ≤ held e.account then judge rule logs held es e
  else if answered e.account ≤ held e.account then .refused
  else .behind e.account e.len

/-- **A guess refuses**: a verifier that read Ann's log to 3, as the deployment then answered,
refuses the entry anchored at 4 that a verifier at 4 admits. Named by its account, the same
anchor is a wait on that log at that length, and no answer of the deployment is asked. -/
theorem today_guess_refuses :
    todayJudge .closed world (fun _ => 3) (fun _ => 3) [addG, root] past = .refused ∧
    judge .closed world (fun _ => 4) [addG, root] past = .ok ∧
    judge .closed world (fun _ => 3) [addG, root] past = .behind 0 4 := by decide

/-- Before the unread log was a wait, short was forged (`ed24849c39`). -/
theorem today_short_is_forged :
    todayJudge .closed world (fun _ => 3) (fun _ => 0) [addG, root] past = .refused := by decide

/-! ## One key under two accounts

An account's log seats any key: no entry carries the seated device's own signature
(`crates/seal/src/log.rs`, `Op::Approved`, the `Kind::Link` add, `Op::Reset`). So Eve seats Ann's
device key in her own log. No audience entry moves by it, for an entry names its account and
only Ann's device signs with that key. What moves is the room's map from a key to its seat. -/

/-- A member as the room holds it: its root, its place, and its devices as (key, seat). In root
order. -/
structure Member where
  root : Nat
  place : Nat
  devices : List (Nat × Nat)

def seatsOf (ms : List Member) (key : Nat) : List (Nat × Nat) :=
  ms.flatMap fun m => (m.devices.filter (·.1 == key)).map fun d => (m.place, d.2)

/-- Landing 1: the later root wins, for every reader. -/
def lastWins (ms : List Member) (key : Nat) : Option (Nat × Nat) := (seatsOf ms key).getLast?

/-- Before it, the peers report and the homes ask took the earlier. -/
def firstWins (ms : List Member) (key : Nat) : Option (Nat × Nat) := (seatsOf ms key).head?

/-- 4a: a device reads its own seat under its own root. -/
def ownSeat (ms : List Member) (root key : Nat) : Option (Nat × Nat) :=
  seatsOf (ms.filter (·.root == root)) key |>.head?

/-- A far device names its seat, and the room checks the key that proved the link sits there. -/
def claims (ms : List Member) (seat : Nat × Nat) (key : Nat) : Bool := (seatsOf ms key).contains seat

/-- Ann, root 1, at place 1, holds key 7. Eve at place 2 holds key 9 and seats 7. -/
def ann : Member := ⟨1, 1, [(7, 1)]⟩
def eve (root : Nat) : Member := ⟨root, 2, [(9, 1), (7, 2)]⟩

/-- **Shadowed**: with Eve's root sorting later, Ann's device is Eve's to every reader, its own
`me` among them; sorting earlier it is Ann's. The attacker picks the root. Before landing 1 two
readers of one room disagreed. -/
theorem shadow_last :
    lastWins [ann, eve 2] 7 = some (2, 2) ∧ lastWins [eve 0, ann] 7 = some (1, 1) ∧
    firstWins [ann, eve 2] 7 = some (1, 1) := by decide

/-- What follows from the later root winning: a hold on Eve's place silences Ann's device, and a
hold on Ann's place does not. -/
theorem shadow_withheld :
    (lastWins [ann, eve 2] 7).map (·.1) = some 2 := by decide

/-- **Its own root**: the device's own seat does not depend on who else lists its key. -/
theorem shadow_own :
    ownSeat [ann, eve 2] 1 7 = some (1, 1) ∧ ownSeat [eve 0, ann] 1 7 = some (1, 1) := by decide

/-- **Named, then checked**: Ann's device names Ann's seat and is taken; Eve's own key cannot name
it; nothing is guessed, in either order of roots. -/
theorem shadow_claims :
    claims [ann, eve 2] (1, 1) 7 = true ∧ claims [eve 0, ann] (1, 1) 7 = true ∧
    claims [ann, eve 2] (1, 1) 9 = false := by decide

/-! ## What the deployment keeps of who stands

The deployment's component runs this fold over the rows an entry names (`suits_frame`). Nothing
that a judgement reads is written by an entry that does not name it: whether a path is dead,
and whether a staging is ended, are read. A place's move writes nothing of a path, of a member or
of a staging, so no entry is too large to order. The one count is the accounts whose last word
admits them, which only an entry that speaks of an account moves. -/

/-- The accounts whose last word admits them, whether or not that word still counts. -/
def Stand.admits (s : Stand) : List Nat := (s.said.filter (·.2.1)).map (·.1)

/-- **The one count the deployment keeps**, at every length of the log. -/
def admitted (es : List Entry) : Nat := (stand es).admits.length

/-- **Fallen**: admitted by its last word, on a path that is dead. No entry says so and no row
of the account changes when its path dies. -/
def Stand.fallen (logs : Nat → List AOp) (es : List Entry) (s : Stand) (m : Nat) : Bool :=
  match s.of m with
  | some (true, p) => p.dead logs es
  | _ => false

/-- The account an entry speaks of. -/
def Entry.speaksOf (e : Entry) : Option Nat :=
  match e.op with
  | .root | .invited _ => some e.account
  | .add m _ | .remove m => some m
  | _ => none

/-- An entry that adds, removes or invites: the fold writes its signer's device a node, unless the
path its account rests on holds that device already. -/
def Entry.signsNode (e : Entry) : Bool :=
  match e.op with
  | .add _ _ | .remove _ | .invite => true
  | _ => false

/-- The account ever had a node. A node is written once and neither rewritten nor counted by what
rests on it, so this stays true once no standing rests on it. -/
def hasNode (es : List Entry) (a : Nat) : Bool :=
  es.any fun e => e.signsNode && e.account == a

/-- Whether an entry in `[lo, hi)` dismisses a device seated as it is ordered: one that closes a
device's tenure. A `Reset` that keeps the only device seated closes none, so no node dies by it,
while the account still owes an entry past it (`dismissal`). -/
def closes (log : List AOp) (lo hi : Nat) : Bool :=
  (List.range hi).any fun i => decide (lo ≤ i) && ((log.take i).foldl AOp.step []).any fun d =>
    match log[i]? with | some op => op.dismisses d | none => false

/-- **An entry kills** when it moves the place of an account that ever had a node past a
dismissal: one read a place it moves, whatever the stretch holds and whatever the dismissed
device signed. An account with no node, a member that admitted nobody, kills nothing by any
length. -/
def died (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  e.lengths.any fun p =>
    hasNode es p.1 && closes (logs p.1) (place es p.1) p.2

/-- A path that was not dead is dead after the entry. `died` covers it (explored, counter
`covers`), and is also true where the dismissed device holds no path, or none that lived. -/
def diedNewly (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  (stand es).paths.any fun p => !p.dead logs es && p.dead logs (e :: es)

/-- The first `k` entries of a log. -/
def upTo (es : List Entry) (k : Nat) : List Entry := es.drop (es.length - k)

/-- **When a path fell**: the least length of the log at which it is dead. The fold keeps, for
an account a path runs through, the index of each entry that moved its place past a dismissal,
so this is one read a device on the path. -/
def fellFrom (logs : Nat → List AOp) (es : List Entry) (p : Path) : Option Nat :=
  (List.range (es.length + 1)).find? fun i => p.dead logs (upTo es i)

/-- The cleanup of w12 changes no count: G and H are fallen, and still admitted by their last
words. Ann's `Add` of H speaks of H and leaves the count where it was. -/
theorem cleanup_counts_nothing :
    let before := [⟨1, 0, 1, .add 2 1⟩, addG, root]
    admitted before = 3 ∧ admitted (past :: before) = 3 ∧
    died world before past = true ∧
    (stand (past :: before)).fallen world (past :: before) 1 = true ∧
    (stand (past :: before)).fallen world (past :: before) 2 = true ∧
    (stand (past :: before)).fallen world (past :: before) 0 = false ∧
    fellFrom world (past :: before) [(1, 0, 1), (0, 1, 2)] = some 4 ∧
    admitted (⟨0, 0, 4, .add 2 1⟩ :: past :: before) = 3 := by decide

/-- A member that admitted nobody kills nothing: B's log dismisses a device, and Ann names it
past the dismissal. Before the test asked for a path, every first reading of a log that ever
dismissed a device ended every staging. -/
def dismissedOnce : Nat → List AOp
  | 5 => [.seat 0, .seat 1, .dismiss 1]
  | _ => [.seat 0]

theorem plain_member_kills_nothing :
    died dismissedOnce [root] ⟨0, 0, 1, .add 5 3⟩ = false ∧
    died dismissedOnce [⟨0, 0, 1, .add 5 2⟩, ⟨0, 0, 1, .root⟩] ⟨0, 0, 1, .anchor [(5, 3)]⟩ = false ∧
    died world [addG, root] past = true := by decide

/-! ## A `Key` larger than one mutation

A staging holds one claim an account: a wrap, of a member that stands, to its recipient at its
place; or a mark, of an account its last word admits and whose path is dead. Each is checked
alone when it is filed, by reading that account. The `Key` is judged as any entry is, by its
signer alone, and ordered when its staging is live and its claims are as many as the log's
count.

A staging's end is read, never written. The log's head keeps one number, the index of the
newest entry that could make a claim false: one that kills, one that speaks of an account its
last word admitted, one that moves such an account's recipient, a `Key`. A staging opened before
that entry is ended. So no entry reads or writes a staging, however many are open. -/

/-- A staging: the log's length when it was opened, and its claims. -/
structure Stage where
  base : Nat
  wraps : List (Nat × Nat)
  marks : List Nat
deriving DecidableEq, Repr

def Stage.claims (s : Stage) (m : Nat) : Bool := s.wraps.any (·.1 == m) || s.marks.contains m

/-- Which enders the head's number honours; `whole` is the rule. -/
inductive Ends where
  | whole
  /-- A kill ends nothing. -/
  | noDeath
  /-- A recipient's move ends nothing. -/
  | noMove
  /-- An entry that speaks of an admitted account ends nothing. -/
  | noWord
deriving DecidableEq, Repr

/-- **An entry that could make a claim false.** It asks only of the accounts the entry names. -/
def shakes (ends : Ends) (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  (ends != .noDeath && died logs es e) ||
  (ends != .noWord && match e.speaksOf with
    | some m => (stand es).admits.contains m
    | none => false) ||
  (ends != .noMove && e.lengths.any fun p =>
    (stand es).admits.contains p.1 && recipient logs (e :: es) p.1 != recipient logs es p.1) ||
  e.op == .key

/-- The head's number: one past the index of the newest entry that shakes. -/
def shaken (ends : Ends) (logs : Nat → List AOp) : List Entry → Nat
  | [] => 0
  | e :: es => if shakes ends logs es e then es.length + 1 else shaken ends logs es

/-- **Live**: opened at or after the head's number. One comparison. -/
def Stage.live (ends : Ends) (logs : Nat → List AOp) (es : List Entry) (s : Stage) : Bool :=
  decide (shaken ends logs es ≤ s.base)

def Stage.file (ends : Ends) (logs : Nat → List AOp) (es : List Entry) (m g : Nat)
    (s : Stage) : Stage :=
  if s.live ends logs es && (replay .closed logs es).now m == some .member &&
      recipient logs es m == some g && !s.claims m then { s with wraps := (m, g) :: s.wraps }
  else s

def Stage.mark (ends : Ends) (logs : Nat → List AOp) (es : List Entry) (m : Nat)
    (s : Stage) : Stage :=
  if s.live ends logs es && (stand es).fallen logs es m && !s.claims m then
    { s with marks := m :: s.marks }
  else s

/-- The deployment orders a `Key` on a live staging whose claims are as many as its count. -/
def Stage.keys (ends : Ends) (logs : Nat → List AOp) (es : List Entry) (s : Stage) : Bool :=
  s.live ends logs es && s.wraps.length + s.marks.length == admitted es

/-- What a `Key`'s wraps must be: one to every member that stands, each to its recipient at its
place, and none to another. -/
def wrapsAll (logs : Nat → List AOp) (es : List Entry) (s : Stage) : Bool :=
  let st := replay .closed logs es
  (members st es).all (fun m => s.wraps.any (·.1 == m)) &&
    s.wraps.all fun w => st.now w.1 == some .member && recipient logs es w.1 == some w.2

/-- A staging opened at `es`. -/
def opened (es : List Entry) : Stage := ⟨es.length, [], []⟩

/-- Ann and G, whom D2 added, are wrapped; Ann anchors past D2's dismissal and adds H. -/
def staleDrop : List Entry := [⟨0, 0, 3, .add 2 1⟩, ⟨0, 0, 3, .anchor []⟩, addG, root]

/-- **A kill ends a staging.** Were it not to, the staging with a wrap to G, whom the cleanup
dropped, and none to H would be ordered once H's `Add` made the count match again. -/
theorem death_ends_staging :
    let filed := fun ends =>
      ((opened [addG, root]).file ends world [addG, root] 0 0).file ends world [addG, root] 1 0
    (filed .whole).wraps = [(1, 0), (0, 0)] ∧
    (filed .whole).keys .whole world [addG, root] = true ∧
    ((filed .noDeath).mark .noDeath world staleDrop 1).marks = [] ∧
    (filed .noDeath).live .noDeath world [⟨0, 0, 3, .anchor []⟩, addG, root] = true ∧
    wrapsAll world [⟨0, 0, 3, .anchor []⟩, addG, root] (filed .noDeath) = false ∧
    (filed .whole).live .whole world [⟨0, 0, 3, .anchor []⟩, addG, root] = false := by decide

/-- Ann's log rotates and dismisses nothing. -/
def turned : Nat → List AOp
  | 0 => [.seat 0, .rotate]
  | _ => [.seat 0]

/-- Ann and B are wrapped; B reads Ann's log past her rotation. -/
def staleMove : List Entry :=
  [⟨5, 0, 1, .anchor [(0, 2)]⟩, ⟨0, 0, 1, .add 5 1⟩, ⟨0, 0, 1, .root⟩]

/-- **A recipient's move ends a staging**, where no dismissal is passed and nothing dies. Without
it the `Key` is ordered with Ann wrapped at the generation before her rotation. -/
theorem move_ends_staging :
    let es := [⟨0, 0, 1, .add 5 1⟩, ⟨0, 0, 1, .root⟩]
    let filed := fun ends => ((opened es).file ends turned es 0 0).file ends turned es 5 0
    died turned es ⟨5, 0, 1, .anchor [(0, 2)]⟩ = false ∧
    (filed .noMove).keys .noMove turned staleMove = true ∧
    wrapsAll turned staleMove (filed .noMove) = false ∧
    recipient turned staleMove 0 = some 1 ∧
    (filed .whole).live .whole turned staleMove = false := by decide

/-- **A word ends a staging.** G is marked fallen; Ann adds G back by the door. Without the end
the `Key` is ordered with a mark where G's wrap is owed. -/
theorem word_ends_staging :
    let es := [past, addG, root]
    let back : Entry := ⟨0, 0, 4, .add 1 1⟩
    let filed := fun ends => ((opened es).file ends world es 0 1).mark ends world es 1
    (filed .whole).keys .whole world es = true ∧
    (filed .noWord).keys .noWord world (back :: es) = true ∧
    wrapsAll world (back :: es) (filed .noWord) = false ∧
    (filed .whole).live .whole world (back :: es) = false := by decide

/-- **An `Add` of a new account leaves a staging live**: the stager files the joiner's wrap and
its `Key` is ordered. -/
theorem add_leaves_live :
    let es := [root]
    let st := (opened es).file .whole world es 0 0
    let joined : Entry := ⟨0, 0, 2, .add 5 1⟩
    st.live .whole world (joined :: es) = true ∧
    st.keys .whole world (joined :: es) = false ∧
    (st.file .whole world (joined :: es) 5 0).keys .whole world (joined :: es) = true := by decide

/-- Ann's log in the drawn trace `ended-invite-node-dies` (`keys-4a/ended-invite.json`). -/
def drawn : Nat → List AOp
  | 0 => [.seat 0, .rotate, .seat 0, .seat 1, .dismiss 1]
  | _ => [.seat 0, .rotate, .seat 0]

/-- **A dismissal passed ends a staging, and the next is ordered.** D2 mints an invite, a
`Remove` ends it, and Ann's anchor passes D2's dismissal: the path held nothing but the ended
invite, the staging ends, and the same wrap filed again is ordered at once. -/
theorem ended_invite_ends_staging :
    let es := [⟨0, 0, 4, .remove 1⟩, ⟨0, 1, 4, .invite⟩, ⟨0, 0, 3, .add 1 3⟩, ⟨0, 0, 3, .root⟩]
    let clean : Entry := ⟨0, 0, 5, .anchor []⟩
    let filed := (opened es).file .whole drawn es 0 1
    filed.wraps = [(0, 1)] ∧
    (stand es).live drawn es 2 = false ∧
    died drawn es clean = true ∧
    filed.live .whole drawn (clean :: es) = false ∧
    admits .closed drawn (clean :: es) ⟨0, 0, 5, .key⟩ = true ∧
    ((opened (clean :: es)).file .whole drawn (clean :: es) 0 1).keys .whole drawn (clean :: es)
      = true ∧
    wrapsAll drawn (clean :: es) ((opened (clean :: es)).file .whole drawn (clean :: es) 0 1)
      = true := by decide

/-- A fresh staging at `es`: every fallen account marked, every member's wrap filed. -/
def refiled (logs : Nat → List AOp) (es : List Entry) (accounts : List Nat) : Stage :=
  let marked := accounts.foldl (fun s m => s.mark .whole logs es m) (opened es)
  accounts.foldl (fun s m => match recipient logs es m with
    | some g => s.file .whole logs es m g
    | none => s) marked

/-! ## A successor's count

Until a successor inherits (keys.md, landing 2), a log that succeeds another names its members
again: its creator's root, then an `Add` of each account, then its first `Key`. Which accounts
is a function of the prefix it names and of nothing a judge holds past it: an account **stood
at the prefix** when the fold of those entries, at the places they name, says it stands. As
built at `66bb0ffc7d` the deployment named an account by its last word alone and counted with
who stands in its whole log, so a cleanup past the prefix refused a true successor
(`cleanup_past_prefix`) and an account that fell before it could be named in place of a member
(`fallen_in_place_of_member`).

The rule: before its first `Key` a successor admits only `Add`s of accounts it has no word of,
each of an account that stood at the prefix. Its first `Key` is ordered when every account the
prefix's last words admit is accounted for by exactly one claim, each checked alone: carried (it
stood, and the successor adds it), left (a device of it signed the judge's log at or past the
prefix, and the successor does not add it), or fell (its path was dead at the prefix). -/

/-- Stood at the prefix, by the fold of the prefix. -/
def stoodAt (logs : Nat → List AOp) (old : List Entry) (k m : Nat) : Bool :=
  match (stand (upTo old k)).of m with
  | some (true, p) => !p.dead logs (upTo old k)
  | _ => false

def namedAt (old : List Entry) (k m : Nat) : Bool := (stand (upTo old k)).admits.contains m

def fellAt (logs : Nat → List AOp) (old : List Entry) (k m : Nat) : Bool :=
  (stand (upTo old k)).fallen logs (upTo old k) m

/-- A device of the account signed an entry of the judge's log at or past the prefix. -/
def signedPast (old : List Entry) (k m : Nat) : Bool :=
  (old.take (old.length - k)).any (·.account == m)

/-- What a successor claims of the prefix before its first `Key`. -/
structure Heal where
  /-- Its creator and the accounts its `Add`s name. -/
  carried : List Nat
  left : List Nat
  fell : List Nat
deriving DecidableEq, Repr

def Heal.ordered (logs : Nat → List AOp) (old : List Entry) (k : Nat) (h : Heal) : Bool :=
  h.carried.all (stoodAt logs old k) &&
  h.left.all (fun m => namedAt old k m && signedPast old k m) &&
  h.fell.all (fellAt logs old k) &&
  decide (h.carried ++ h.left ++ h.fell).Nodup &&
  h.carried.length + h.left.length + h.fell.length == admitted (upTo old k)

theorem set_keys (s : Stand) (m : Nat) (v : Bool × Path) (h : (s.said.map (·.1)).Nodup) :
    ((s.set m v).map (·.1)).Nodup := by
  simp only [Stand.set, List.map_cons, List.nodup_cons]
  refine ⟨?_, List.Nodup.sublist (List.Sublist.map _ List.filter_sublist) h⟩
  intro hmem
  obtain ⟨q, hq, heq⟩ := List.mem_map.mp hmem
  have := (List.mem_filter.mp hq).2
  simp only [bne_iff_ne, ne_eq] at this
  exact this heq

/-- The fold keeps one word an account. -/
theorem said_keys (es : List Entry) : ((stand es).said.map (·.1)).Nodup := by
  induction es with
  | nil => simp [stand]
  | cons e es ih =>
    simp only [stand]
    cases hop : e.op with
    | root => exact set_keys _ _ _ ih
    | add m seen => exact set_keys _ _ _ ih
    | remove m => exact set_keys _ _ _ ih
    | invite => exact ih
    | invited i =>
      simp only
      split
      · exact set_keys _ _ _ ih
      · exact ih
    | key => exact ih
    | anchor seen => exact ih

theorem admits_nodup (es : List Entry) : (stand es).admits.Nodup :=
  List.Nodup.sublist (List.Sublist.map _ List.filter_sublist) (said_keys es)

theorem of_mem {s : Stand} {m : Nat} {v : Bool × Path} (h : s.of m = some v) :
    (m, v) ∈ s.said := by
  simp only [Stand.of, Option.map_eq_some_iff] at h
  obtain ⟨q, hq, hv⟩ := h
  have hm := List.find?_some hq
  simp only [beq_iff_eq] at hm
  have hin := List.mem_of_find?_eq_some hq
  have : q = (m, v) := by
    cases q with
    | mk a b => simp only at hm hv; rw [hm, hv]
  exact this ▸ hin

theorem stood_named {logs : Nat → List AOp} {old : List Entry} {k m : Nat}
    (h : stoodAt logs old k m = true) : m ∈ (stand (upTo old k)).admits := by
  simp only [stoodAt] at h
  split at h
  · rename_i p hof
    simp only [Stand.admits, List.mem_map, List.mem_filter]
    exact ⟨(m, true, p), ⟨of_mem hof, rfl⟩, rfl⟩
  · exact absurd h (by simp)

theorem stood_not_fell {logs : Nat → List AOp} {old : List Entry} {k m : Nat}
    (h : stoodAt logs old k m = true) : fellAt logs old k m = false := by
  simp only [stoodAt] at h
  simp only [fellAt, Stand.fallen]
  cases hof : (stand (upTo old k)).of m with
  | none => rfl
  | some v =>
    obtain ⟨a, p⟩ := v
    cases a with
    | false => rfl
    | true =>
      simp only [hof, Bool.not_eq_true'] at h
      exact h

theorem fell_named {logs : Nat → List AOp} {old : List Entry} {k m : Nat}
    (h : fellAt logs old k m = true) : m ∈ (stand (upTo old k)).admits := by
  simp only [fellAt, Stand.fallen] at h
  split at h
  · rename_i p hof
    simp only [Stand.admits, List.mem_map, List.mem_filter]
    exact ⟨(m, true, p), ⟨of_mem hof, rfl⟩, rfl⟩
  · exact absurd h (by simp)

theorem nodup_subset_length : ∀ {xs ys : List Nat}, xs.Nodup → (∀ x ∈ xs, x ∈ ys) →
    xs.length ≤ ys.length
  | [], _, _, _ => Nat.zero_le _
  | x :: xs, ys, hn, hs => by
    have hx : x ∈ ys := hs x List.mem_cons_self
    have hn' := List.nodup_cons.mp hn
    have ih := nodup_subset_length (ys := ys.erase x) hn'.2 fun y hy => by
      have hne : y ≠ x := fun heq => hn'.1 (heq ▸ hy)
      exact (List.mem_erase_of_ne hne).mpr (hs y (List.mem_cons_of_mem _ hy))
    rw [List.length_erase_of_mem hx] at ih
    have := List.length_pos_of_mem hx
    simp only [List.length_cons]
    omega

/-- A list without repeats, inside another and no shorter, holds all of it. -/
theorem nodup_fills {xs ys : List Nat} (hn : xs.Nodup) (hs : ∀ x ∈ xs, x ∈ ys)
    (hl : ys.length ≤ xs.length) : ∀ y ∈ ys, y ∈ xs := by
  intro y hy
  apply Classical.byContradiction
  intro hno
  have := nodup_subset_length (ys := ys.erase y) hn fun x hx => by
    have hne : x ≠ y := fun heq => hno (heq ▸ hx)
    exact (List.mem_erase_of_ne hne).mpr (hs x hx)
  rw [List.length_erase_of_mem hy] at this
  have := List.length_pos_of_mem hy
  omega

/-- **A successor carries only who stood at the prefix.** -/
theorem carried_stood {logs : Nat → List AOp} {old : List Entry} {k : Nat} {h : Heal}
    (ho : h.ordered logs old k = true) : ∀ m ∈ h.carried, stoodAt logs old k m = true := by
  simp only [Heal.ordered, Bool.and_eq_true, List.all_eq_true] at ho
  exact ho.1.1.1.1

/-- **A successor leaves out nobody who stood at the prefix** but an account whose device signed
the judge's log at or past it. So a rerooting member cannot name a fallen account in a member's
place, nor drop a member without a claim the judge checks. -/
theorem none_omitted {logs : Nat → List AOp} {old : List Entry} {k : Nat} {h : Heal}
    (ho : h.ordered logs old k = true) {m : Nat} (hm : stoodAt logs old k m = true) :
    m ∈ h.carried ∨ (m ∈ h.left ∧ signedPast old k m = true) := by
  simp only [Heal.ordered, Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq,
    beq_iff_eq] at ho
  obtain ⟨⟨⟨⟨hc, hl⟩, hf⟩, hn⟩, hlen⟩ := ho
  have hsub : ∀ x ∈ h.carried ++ h.left ++ h.fell, x ∈ (stand (upTo old k)).admits := by
    intro x hx
    rcases List.mem_append.mp hx with hx | hx
    · rcases List.mem_append.mp hx with hx | hx
      · exact stood_named (hc x hx)
      · have := (hl x hx).1
        simpa [namedAt] using this
    · exact fell_named (hf x hx)
  have hfill := nodup_fills hn hsub (by simp only [List.length_append, admitted] at hlen ⊢; omega)
    m (stood_named hm)
  rcases List.mem_append.mp hfill with hx | hx
  · rcases List.mem_append.mp hx with hx | hx
    · exact Or.inl hx
    · exact Or.inr ⟨hx, (hl m hx).2⟩
  · have := hf m hx
    rw [stood_not_fell hm] at this
    exact absurd this (by simp)

/-- **The judgement reads the prefix**: two judges whose logs agree to the prefix answer alike
for a successor that leaves nobody out, whatever each holds past it. -/
theorem heal_reads_the_prefix (logs : Nat → List AOp) {old old' : List Entry} {k : Nat}
    (hp : upTo old k = upTo old' k) {h : Heal} (hl : h.left = []) :
    h.ordered logs old k = h.ordered logs old' k := by
  have hs : stoodAt logs old k = stoodAt logs old' k := by
    funext m
    simp only [stoodAt, hp]
  have hf : fellAt logs old k = fellAt logs old' k := by
    funext m
    simp only [fellAt, hp]
  simp only [Heal.ordered, hs, hf, hp, hl, List.all_nil]

/-- As built at `66bb0ffc7d`: an account is named by its last word alone, and the count is who
stands in the judge's whole log, read back for the accounts its tail speaks of. -/
def builtOrdered (logs : Nat → List AOp) (old : List Entry) (k : Nat) (carried : List Nat) : Bool :=
  let now := replay .closed logs old
  let tail := old.take (old.length - k)
  let touched := (tail.filterMap Entry.speaksOf).eraseDups
  let count := ((members now old).length + (touched.filter (namedAt old k)).length) -
    (touched.filter fun m => now.now m == some .member).length
  let left := ((tail.map (·.account)).eraseDups.filter fun m =>
    namedAt old k m && !carried.contains m).length
  carried.all (namedAt old k) && carried.length + left == count

/-- D2 adds G, G adds H, and Ann's kept device anchors past D2's dismissal. -/
def cleaned : List Entry := [past, ⟨1, 0, 1, .add 2 1⟩, addG, root]

/-- **A cleanup past the prefix**: a successor at the three entries before it carries Ann, G and
H, who stood there. As built it is refused, for the count is who stands now. A successor at the
whole log carries Ann and accounts for G and H as fallen. -/
theorem cleanup_past_prefix :
    builtOrdered world cleaned 3 [0, 1, 2] = false ∧
    Heal.ordered world cleaned 3 ⟨[0, 1, 2], [], []⟩ = true ∧
    Heal.ordered world cleaned 3 ⟨[0], [], [1, 2]⟩ = false ∧
    Heal.ordered world cleaned 4 ⟨[0], [], [1, 2]⟩ = true ∧
    Heal.ordered world cleaned 4 ⟨[0, 1, 2], [], []⟩ = false := by decide

/-- D2 adds T; Ann's kept device anchors past the dismissal and adds M and B. T is 3, M is 4. -/
def thieved : List Entry :=
  [⟨0, 0, 4, .add 5 1⟩, ⟨0, 0, 4, .add 4 1⟩, past, ⟨0, 1, 2, .add 3 1⟩, root]

/-- **A fallen account in a member's place** (security): M roots a successor that names T, whom
the cleanup dropped, and leaves B out. As built it is ordered: T's last word is an `Add`, and
three are named where three stand. By the rule T's `Add` is refused, a successor without B is
refused with T accounted for or not, and the one that carries Ann, M and B is ordered. The
successor's own fold would have admitted T on M's word. -/
theorem fallen_in_place_of_member :
    status .closed thieved 3 = some .dropped ∧ status .closed thieved 5 = some .member ∧
    builtOrdered world thieved 5 [4, 0, 3] = true ∧
    stoodAt world thieved 5 3 = false ∧
    Heal.ordered world thieved 5 ⟨[4, 0, 3], [], []⟩ = false ∧
    Heal.ordered world thieved 5 ⟨[4, 0], [], [3]⟩ = false ∧
    Heal.ordered world thieved 5 ⟨[4, 0], [5], [3]⟩ = false ∧
    Heal.ordered world thieved 5 ⟨[4, 0, 5], [], [3]⟩ = true ∧
    admits .closed world [⟨4, 0, 1, .root⟩] ⟨4, 0, 1, .add 3 1⟩ = true := by decide

/-- **Left out, by a claim the judge checks**: B's device signed the judge's log past the
prefix, so a successor at the four entries before B's may leave B out, and may carry it. -/
theorem signer_past_may_be_left :
    let old := ⟨5, 0, 1, .invite⟩ :: ⟨0, 0, 2, .add 5 1⟩ :: [root]
    Heal.ordered world old 2 ⟨[0], [5], []⟩ = true ∧
    Heal.ordered world old 2 ⟨[0, 5], [], []⟩ = true ∧
    Heal.ordered world old 2 ⟨[0], [], []⟩ = false ∧
    Heal.ordered world old 3 ⟨[0], [5], []⟩ = false := by decide

/-- What the deployment reads back, holding no fold of the prefix: the account's last word
before the prefix, the first at or past it, and when the path of the word between them fell.
That last is kept on the row of the entry that replaced the word. -/
def wordBefore : List Entry → Nat → Option Bool
  | [], _ => none
  | e :: es, m => if e.speaksOf == some m then some (e.op != .remove m) else wordBefore es m

/-- The index of the first entry at or past `k` that speaks of `m`. -/
def touchFrom (es : List Entry) (k m : Nat) : Option Nat :=
  ((List.range es.length).drop k).find? fun i => ((upTo es (i + 1)).head?.bind Entry.speaksOf) == some m

def fellBy (logs : Nat → List AOp) (es : List Entry) (upto : Nat) (m : Nat) : Option Nat :=
  match (stand (upTo es upto)).of m with
  | some (true, p) => fellFrom logs es p
  | _ => none

def readBack (logs : Nat → List AOp) (es : List Entry) (k m : Nat) : Bool :=
  wordBefore (upTo es k) m == some true &&
    match touchFrom es k m with
    | some t => match fellBy logs (upTo es (t + 1)) t m with
      | some f => decide (k < f)
      | none => true
    | none => match fellBy logs es es.length m with
      | some f => decide (k < f)
      | none => true

theorem read_back_cases :
    readBack world cleaned 3 1 = true ∧ readBack world cleaned 4 1 = false ∧
    readBack world thieved 5 3 = false ∧ readBack world thieved 2 3 = true ∧
    readBack world (⟨0, 0, 4, .add 1 1⟩ :: cleaned) 3 1 = true ∧
    readBack world (⟨0, 0, 4, .add 1 1⟩ :: cleaned) 4 1 = false ∧
    readBack world (⟨0, 0, 4, .add 1 1⟩ :: cleaned) 5 1 = true := by decide

/-! ## An `Anchor` is judged on who stood before it

Until 2026-12-29 an `Anchor`'s signer had to stand once its own lengths had moved the places. A
member whose standing rests on a device another log dismissed could then never name that log
past the dismissal, and waited for a member who does not rest on it; where none acts the wait
has no end, and meanwhile the dismissed device signs. -/

/-- **A guest moves the place.** D2 added G and Ann's log dismisses D2. G names Ann's log past
the dismissal: refused before, admitted now; G drops, Ann stands, D2 signs nothing more and G
signs nothing more. Before G's entry D2's `Add` is admitted by every verifier. -/
theorem guest_moves_the_place :
    let e : Entry := ⟨1, 0, 1, .anchor [(0, 4)]⟩
    admitsAfter .closed world [addG, root] e = false ∧
    admits .closed world [addG, root] e = true ∧
    admits .closed world [addG, root] ⟨0, 1, 2, .add 2 1⟩ = true ∧
    status .closed [e, addG, root] 1 = some .dropped ∧
    status .closed [e, addG, root] 0 = some .member ∧
    owes world [e, addG, root] 0 = false ∧
    admits .closed world [e, addG, root] ⟨0, 1, 2, .add 2 1⟩ = false ∧
    admits .closed world [e, addG, root] ⟨1, 0, 1, .key⟩ = false ∧
    admits .closed world [e, addG, root] ⟨0, 0, 4, .add 1 1⟩ = true := by decide

/-- Ann's log seats two devices and dismisses the first. -/
def replaced : Nat → List AOp
  | 0 => [.seat 0, .seat 1, .dismiss 0]
  | _ => [.seat 0]

/-- Ann founds and adds B from the device she later dismisses; B removes Ann and adds her back;
Ann removes B. Ann is the only member, and her standing rests on her own first device. -/
def alone : List Entry :=
  [⟨0, 0, 2, .remove 5⟩, ⟨5, 0, 1, .add 0 2⟩, ⟨5, 0, 1, .remove 0⟩, ⟨0, 0, 2, .add 5 1⟩,
    ⟨0, 0, 2, .root⟩]

/-- **Her own device froze her** under the rule before: nothing Ann's kept device signs is
admitted, in a room of one account, while the dismissed device's `Invite` and `Add` are. Now the
kept device's anchor is admitted: nobody stands, and the dismissed device signs nothing. -/
theorem own_device_freezes :
    let clean : Entry := ⟨0, 1, 3, .anchor []⟩
    (status .closed alone 0 = some .member ∧ status .closed alone 5 = some .gone) ∧
    (([.add 3 1, .add 5 1, .remove 0, .remove 5, .invite, .key, .anchor [], .anchor [(0, 3)]] :
      List Op).all fun op => !admitsAfter .closed replaced alone ⟨0, 1, 3, op⟩) = true ∧
    admits .closed replaced alone ⟨0, 0, 2, .invite⟩ = true ∧
    admits .closed replaced alone ⟨0, 0, 2, .add 3 1⟩ = true ∧
    admits .closed replaced alone clean = true ∧
    (replay .closed replaced (clean :: alone)).now 0 = some .dropped ∧
    (replay .closed replaced (clean :: alone)).now 5 = some .dropped ∧
    admits .closed replaced (clean :: alone) ⟨0, 0, 2, .invite⟩ = false ∧
    admits .closed replaced (clean :: alone) ⟨0, 1, 3, .invite⟩ = false ∧
    owes replaced (clean :: alone) 0 = false := by decide

/-- **A stretch divides.** An account's place moved by two anchors leaves who stands, and every
recipient, where one anchor leaves them. So the dismissals one entry crosses are its signer's to
bound, and no cleanup is too large to order. -/
theorem steps_agree (rule : Rule) (logs : Nat → List AOp) (es : List Entry) (a d d' l1 l2 : Nat)
    (h : l1 ≤ l2) :
    replay rule logs (⟨a, d, l2, .anchor []⟩ :: ⟨a, d', l1, .anchor []⟩ :: es) =
      replay rule logs (⟨a, d, l2, .anchor []⟩ :: es) ∧
    ∀ m, recipient logs (⟨a, d, l2, .anchor []⟩ :: ⟨a, d', l1, .anchor []⟩ :: es) m =
      recipient logs (⟨a, d, l2, .anchor []⟩ :: es) m := by
  have hp : ∀ x, place (⟨a, d, l2, .anchor []⟩ :: ⟨a, d', l1, .anchor []⟩ :: es) x =
      place (⟨a, d, l2, .anchor []⟩ :: es) x := by
    intro x
    simp only [place, spans, maxOf_append, Entry.lengths, maxOf]
    split <;> omega
  refine ⟨?_, fun m => by simp only [recipient, hp]⟩
  have hv : voided logs (⟨a, d, l2, .anchor []⟩ :: ⟨a, d', l1, .anchor []⟩ :: es) =
      voided logs (⟨a, d, l2, .anchor []⟩ :: es) := by
    funext x
    simp only [voided, hp]
  simp only [replay, replayWith, apply, hv]

/-! ## No path is longer than one mutation reads

Dead is read through the path, so a judgement costs the devices on the paths it reads, and an
`Add` of a fallen account reads two: its signer's and the one the account fell with. An entry
that would rest a member or an invite on a path longer than the reach is refused where it is
signed, by its signer's own fold. Otherwise one account admitted past what a mutation reads could
never be wrapped or marked, and no `Key` of its room would be ordered. A `Remove` is within any
reach: no judgement walks the path a removal rests on, and a member at the reach can still remove,
re-key and anchor. -/

/-- The path an entry's word or invite rests on. -/
def restsOn (es : List Entry) (e : Entry) : Path :=
  match (stand es).of e.account with
  | some v => v.2.push e.account e.device e.len
  | none => [(e.account, e.device, e.len)]

/-- **Within reach**: an `Add` and an `Invite` rest on at most `r` devices. -/
def within (r : Nat) (es : List Entry) (e : Entry) : Bool :=
  match e.op with
  | .add _ _ | .invite => decide ((restsOn es e).length ≤ r)
  | _ => true

/-- A log each of whose entries was within reach where it stands. -/
def reached (r : Nat) : List Entry → Bool
  | [] => true
  | e :: es => within r es e && reached r es

/-- Every admitting word, and every unspent invite, rests on at most `r` devices. -/
def Stand.shallow (r : Nat) (s : Stand) : Prop :=
  (∀ m p, (m, true, p) ∈ s.said → p.length ≤ r) ∧ (∀ i p, (i, p) ∈ s.open_ → p.length ≤ r)

theorem set_shallow {r : Nat} {s : Stand} (h : s.shallow r) (a : Nat) (v : Bool × Path)
    (hv : v.1 = true → v.2.length ≤ r) :
    ∀ m p, (m, true, p) ∈ s.set a v → p.length ≤ r := by
  intro m p hm
  simp only [Stand.set, List.mem_cons, List.mem_filter] at hm
  rcases hm with heq | hin
  · have h1 : v.1 = true := by
      have := congrArg (fun q : Nat × Bool × Path => q.2.1) heq
      exact this.symm
    have h2 : p = v.2 := by
      have := congrArg (fun q : Nat × Bool × Path => q.2.2) heq
      exact this
    rw [h2]
    exact hv h1
  · exact h.1 m p hin.1

/-- **The reach bounds every path a judgement walks**, in every log, whoever signed it. -/
theorem reach_bounds (r : Nat) : ∀ es : List Entry, reached r es = true → (stand es).shallow r
  | [], _ => ⟨fun _ _ h => by simp [stand] at h, fun _ _ h => by simp [stand] at h⟩
  | e :: es, h => by
    simp only [reached, Bool.and_eq_true] at h
    obtain ⟨hw, hr⟩ := h
    have ih := reach_bounds r es hr
    simp only [stand]
    cases hop : e.op with
    | root => exact ⟨set_shallow ih _ _ (fun _ => Nat.zero_le _), ih.2⟩
    | add m seen =>
      simp only [within, hop, decide_eq_true_eq] at hw
      exact ⟨set_shallow ih _ _ (fun _ => hw), ih.2⟩
    | remove m => exact ⟨set_shallow ih _ _ (fun hf => absurd hf (by simp)), ih.2⟩
    | invite =>
      simp only [within, hop, decide_eq_true_eq] at hw
      refine ⟨ih.1, ?_⟩
      intro i p hm
      simp only [List.mem_cons] at hm
      rcases hm with heq | hin
      · have : p = restsOn es e := congrArg Prod.snd heq
        rw [this]
        exact hw
      · exact ih.2 i p hin
    | invited i =>
      simp only
      split
      · rename_i v hfind
        have hv := ih.2 v.1 v.2 (List.mem_of_find?_eq_some hfind)
        refine ⟨set_shallow ih _ _ (fun _ => hv), ?_⟩
        intro j p hm
        exact ih.2 j p (List.mem_filter.mp hm).1
      · exact ih
    | key => exact ih
    | anchor seen => exact ih

/-- With a reach of one device: Ann's phone adds G; G may not add H nor mint an invite, and
still re-keys and removes. -/
theorem past_the_reach :
    within 1 [root] addG = true ∧
    within 1 [addG, root] ⟨1, 0, 1, .add 2 1⟩ = false ∧
    within 1 [addG, root] ⟨1, 0, 1, .invite⟩ = false ∧
    within 1 [addG, root] ⟨1, 0, 1, .key⟩ = true ∧
    within 1 [addG, root] ⟨1, 0, 1, .remove 0⟩ = true ∧
    reached 1 [⟨1, 0, 1, .remove 0⟩, addG, root] = true := by decide

/-! ## Explored, not proved

Every log the fold admits from the root, to the depth given, over Ann's two devices at the
lengths 2, 3 and 4 (before D2's dismissal, past it, and past the rotation), three more accounts of
one device each, and the ops `Add` (of each account), `Remove` (of each), `Invite`, `Invited`
(under every earlier index), `Key`, the bare anchor, and the anchor naming Ann at 2, 3 or 4 or G at
1. No sealer, one dismissal, one rotation. On each admitted extension `explore` counts where:

1. `tree`, a node an entry, and `replay` differ on an account's standing or an invite;
2. `stand`, a path a standing, and `replay` differ on either;
3. an account becomes a member by an entry that does not admit it;
4. an account becomes `gone` by an entry that is not its `Remove`;
5. an invite becomes live by an entry that is not its `Invite`;
6. the admitted entry does not count, or is an `Anchor` whose signer did not stand before it
   (proved 0 of `admits`: `admitted_counts`, `anchor_signer_stood`);
7. the entry's device is dismissed at or past its anchor and its account owes nothing after it
   (proved 0 of `admits`: `dismissed_owes`);
8. a path holds a device twice;
9. a fresh staging, every fallen account marked and every member's wrap filed, is not ordered or
   is not one wrap to every member at its place (`refiled`): no history keeps a room from a `Key`;
10. a path is newly dead and `died` is false (`covers`);
11. `died` is true and no path is newly dead (`spare`): a live staging would end that held
    nothing false, and is filed again;
12. at some prefix and account, what the deployment reads back (`readBack`) is not what the
    fold of the prefix says (`stoodAt`), or `stoodAt` is not `replay` of the prefix (`back`).

`loose` explores `admitsLoose`, where 6 and 7 are the gap.

`exploreRuns` takes every admitted log to the depth given and every two entries of one device at
one anchor that the log admits each alone, neither an `Anchor`, the first neither a `Key` nor a
`Remove` of its own account, and the second not speaking of the account the first speaks of, and
counts where the log does not admit the second after the first: what a device signs entry by
entry against the fold it holds, the deployment orders as a run. Without the exception for a
`Remove` of the signer's own account, 10,252 pairs at depth 2 are refused, and no other.

`exploreStaged` interleaves the entries with the filing of a wrap to each of the four accounts
at generation 0 or 1, the marking of each account, and a `Key` taken only when the staging
orders it and opening the next; an ended staging is opened again from nothing. It counts the
`Key`s ordered and, among them, those whose wraps are not one to every member at its place.

The counts of each run are in `designs/keys.md`.
-/

def signers : List (Nat × Nat × Nat) :=
  [(0, 0, 2), (0, 0, 3), (0, 0, 4), (0, 1, 2), (1, 0, 1), (2, 0, 1), (3, 0, 1)]

def opsAt (n : Nat) : List Op :=
  [.add 1 1, .add 2 1, .add 3 1, .add 0 4, .remove 0, .remove 1, .remove 2, .remove 3, .invite,
    .key, .anchor [], .anchor [(0, 2)], .anchor [(0, 3)], .anchor [(0, 4)], .anchor [(1, 1)]] ++
    (List.range n).map .invited

def nexts (rule : Rule) (loose : Bool) (es : List Entry) : List Entry :=
  (signers.flatMap fun s => (opsAt es.length).map fun op => ⟨s.1, s.2.1, s.2.2, op⟩).filter
    (if loose then admitsLoose rule world es else admits rule world es)

structure Found where
  logs : Nat
  tree : Nat
  path : Nat
  member : Nat
  gone : Nat
  live : Nat
  counts : Nat
  pays : Nat
  twice : Nat
  refile : Nat
  covers : Nat
  spare : Nat
  back : Nat
deriving Repr

def Found.add (a b : Found) : Found :=
  ⟨a.logs + b.logs, a.tree + b.tree, a.path + b.path, a.member + b.member, a.gone + b.gone,
    a.live + b.live, a.counts + b.counts, a.pays + b.pays, a.twice + b.twice,
    a.refile + b.refile, a.covers + b.covers, a.spare + b.spare, a.back + b.back⟩

def checked (rule : Rule) (es : List Entry) (e : Entry) : Found :=
  let es' := e :: es
  let was := replay rule world es
  let is := replay rule world es'
  let t := tree es'
  let s := stand es'
  let accounts := List.range 4
  let invites := List.range es'.length
  let bit := fun (b : Bool) => if b then 1 else 0
  let admitsOf := fun (m : Nat) => match e.op with
    | .add x _ => x == m
    | .invited _ => e.account == m
    | _ => false
  let nodup := fun (p : Path) => (p.map fun q => (q.1, q.2.1)).eraseDups.length == p.length
  let fresh := refiled world es' accounts
  { logs := 1
    tree := bit (rule == .closed &&
      (accounts.any (fun m => t.now world es' m != is.now m) ||
        invites.any (fun i => t.live world es' i != is.live i)))
    path := bit (rule == .closed &&
      (accounts.any (fun m => s.now world es' m != is.now m) ||
        invites.any (fun i => s.live world es' i != is.live i)))
    member := bit (accounts.any fun m =>
      is.now m == some .member && was.now m != some .member && !admitsOf m)
    gone := bit (accounts.any fun m =>
      is.now m == some .gone && was.now m != some .gone && e.op != .remove m)
    live := bit (invites.any fun i => is.live i && !was.live i && !(e.op == .invite && i == es.length))
    counts := bit (!(match e.op with
      | .anchor _ => was.now e.account == some .member && !voided world es' e
      | _ => counts rule (voided world es') (replayWith rule (voided world es') es) e))
    pays := bit (dismissedIn (world e.account) e.len (world e.account).length e.device &&
      !owes world es' e.account)
    twice := bit ((s.said.any fun v => !nodup v.2.2) || s.open_.any fun v => !nodup v.2)
    refile := bit (rule == .closed && !(fresh.keys .whole world es' && wrapsAll world es' fresh))
    covers := bit (diedNewly world es e && !died world es e)
    spare := bit (died world es e && !diedNewly world es e)
    back := bit (rule == .closed && (List.range (es'.length + 1)).any fun k =>
      accounts.any fun m =>
        readBack world es' k m != stoodAt world es' k m ||
          stoodAt world es' k m != ((replay .closed world (upTo es' k)).now m == some .member)) }

def zero : Found := ⟨0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0⟩

def explore (rule : Rule) (loose : Bool) : Nat → List Entry → Found
  | 0, _ => zero
  | depth + 1, es =>
    (nexts rule loose es).foldl
      (fun found e => (found.add (checked rule es e)).add (explore rule loose depth (e :: es))) zero

/-- The staged exploration's counts: states, `Key`s the deployment orders, and those among them
whose wraps are not one to every member at its place. -/
structure Staged where
  states : Nat
  keys : Nat
  bad : Nat
deriving Repr

def Staged.add (a b : Staged) : Staged := ⟨a.states + b.states, a.keys + b.keys, a.bad + b.bad⟩

/-- Every interleaving of admitted entries, filed wraps and marks to the depth given. A `Key` is
taken only when the staging orders it, and opens the next; a staging that is ended is opened
again from nothing. No step writes a staging but its own filing. -/
def exploreStaged (ends : Ends) : Nat → List Entry → Stage → Staged
  | 0, _, _ => ⟨0, 0, 0⟩
  | depth + 1, es, st =>
    let entries := (nexts .closed false es).foldl (fun (found : Staged) e =>
      if e.op == .key then
        if st.keys ends world es then
          (found.add ⟨1, 1, if wrapsAll world es st then 0 else 1⟩).add
            (exploreStaged ends depth (e :: es) (opened (e :: es)))
        else found
      else (found.add ⟨1, 0, 0⟩).add (exploreStaged ends depth (e :: es) st)) ⟨0, 0, 0⟩
    let fresh := if st.live ends world es then st else opened es
    let files := ((List.range 4).flatMap fun m => [(m, 0), (m, 1)]).foldl (fun (found : Staged) w =>
      let filed := fresh.file ends world es w.1 w.2
      if filed == fresh then found
      else (found.add ⟨1, 0, 0⟩).add (exploreStaged ends depth es filed)) ⟨0, 0, 0⟩
    let marks := (List.range 4).foldl (fun (found : Staged) m =>
      let next := fresh.mark ends world es m
      if next == fresh then found
      else (found.add ⟨1, 0, 0⟩).add (exploreStaged ends depth es next)) ⟨0, 0, 0⟩
    (entries.add files).add marks

/-- The pairs `exploreRuns` checks, and those the log does not admit in order. -/
structure Runs where
  pairs : Nat
  bad : Nat
deriving Repr

def Runs.add (a b : Runs) : Runs := ⟨a.pairs + b.pairs, a.bad + b.bad⟩

def Op.isAnchor : Op → Bool
  | .anchor _ => true
  | _ => false

def runsAt (es : List Entry) : Runs :=
  signers.foldl (fun (found : Runs) s =>
    let alone := ((opsAt es.length).map fun op => (⟨s.1, s.2.1, s.2.2, op⟩ : Entry)).filter fun e =>
      !e.op.isAnchor && admits .closed world es e
    alone.foldl (fun found e1 =>
      alone.foldl (fun (found : Runs) e2 =>
        if e1.op == .key || e1.op == .remove e1.account ||
            (e2.speaksOf.isSome && e2.speaksOf == e1.speaksOf) then found
        else found.add ⟨1, if admits .closed world (e1 :: es) e2 then 0 else 1⟩) found) found)
    ⟨0, 0⟩

def exploreRuns : Nat → List Entry → Runs
  | 0, es => runsAt es
  | depth + 1, es =>
    (nexts .closed false es).foldl (fun found e => found.add (exploreRuns depth (e :: es)))
      (runsAt es)

end RoomStanding
end Embedded
