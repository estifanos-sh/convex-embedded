/-!
# The rooms a change of one account's trust reaches

The model of what a device re-derives when the trust or the log of one account moves
(`docs/spec/sync/keys.yaml`, Trusted; `docs/spec/sync/peers.yaml`, Room), and of when an index
entry that names a room under an account can go.

A room is its current log and the logs it succeeded. A log keeps its members and who admitted each
account last, which a `Remove` leaves as it was. This account is `own`. `direct` is the accounts it vouches for by its own act, which nothing takes back.

Three indexes file a room under an account:

* `leans`: the rooms whose trust rests on the account, since it admitted this one there;
* `holds`: the rooms whose seat reads the account: a member's devices, or the admitter's pin;
* `admits`: the rooms that can vouch for the account through the one that admitted it there.

Today each entry is filed by an admission and none goes. The rule proven here: **an entry stands
while the room's current log has this account a member, and goes with its `Remove`**. An `admits`
entry needs the account it files under a member there too.

That holds for `admits` because a room vouches only while its current log has both members. A log
it succeeded says who admitted the account, and says it only until a log after it takes that account
out: by a `Remove`, or by being rooted without it (`heard`). What is admitted since counts
by the log that admitted it. `vouchedBefore` is the rule before it, under which a succeeded log
vouched alone, so a removal ended a vouch or not by whether the room had been rooted again
(`rerooted_kept`, `readded_kept`); now both end alike (`removal_ends`, `readded_rerooted`).

Not modelled: a `via` pin's basis, which only narrows what `admits` answers; the link pins, which
name one room each and are read off that room; and the keys a room's log rotates through.
-/

namespace Embedded
namespace Shared

structure Log where
  members : List Nat
  /-- (account, who admitted it), newest first. -/
  admitted : List (Nat × Nat)
  /-- The accounts it took out: those a `Remove` in it named, and the members of the log before it
  that it was rooted without. A later `Add` leaves them here. -/
  taken : List Nat
deriving DecidableEq, Repr

structure Room where
  current : Log
  prior : List Log
deriving DecidableEq, Repr

def Log.has (l : Log) (a : Nat) : Bool := l.members.contains a

/-- Who admitted `a` last, whether or not it is still a member. -/
def Log.admitter (l : Log) (a : Nat) : Option Nat := l.admitted.lookup a

def Room.chain (r : Room) : List Log := r.current :: r.prior

/-- What the device holds beside its rooms: the accounts it vouches for, and each account's state as
a seat reads it, its devices and whether another root superseded it. -/
structure Known where
  direct : Nat → Bool
  account : Nat → Nat

/-- A log that vouches for `a`: both are members, and an account vouched for by act admitted it. -/
def Log.vouches (k : Known) (own a : Nat) (l : Log) : Bool :=
  l.has own && l.has a &&
    match l.admitter a with
    | some x => x != a && k.direct x
    | none => false

/-- The log `x` roots after `stated`, the log before it at the length its `Succeeds` states, adding
`adds`: what it takes out are the members there it adds none of. -/
def Log.root (stated : Log) (x : Nat) (adds : List Nat) : Log :=
  ⟨x :: adds, (adds.map fun a => (a, x)) ++ [(x, x)],
    stated.members.filter fun a => !(x :: adds).contains a⟩

/-- `r` rooted again: the log it held, whole, is now one it succeeded. -/
def Room.root (r : Room) (stated : Log) (x : Nat) (adds : List Nat) : Room :=
  ⟨stated.root x adds, r.current :: r.prior⟩

/-- The logs of a chain, newest first, that still speak for `a`: each until one after it took `a`
out. -/
def heard (a : Nat) : List Log → List Log
  | [] => []
  | l :: rest => l :: if l.taken.contains a then [] else heard a rest

/-- Both are members now, and some log that still speaks for `a` vouches. -/
def Room.vouches (k : Known) (own a : Nat) (r : Room) : Bool :=
  r.current.has own && r.current.has a && (heard a r.chain).any (Log.vouches k own a)

/-- The rule before: any log of the chain vouches, whoever the current one names. -/
def Room.vouchedBefore (k : Known) (own a : Nat) (r : Room) : Bool :=
  r.chain.any (Log.vouches k own a)

/-- The rooms that vouch for `a`, among those `asked`. -/
def via (k : Known) (own a : Nat) (asked : List Room) : Bool := asked.any (Room.vouches k own a)

/-- What a device seats a room by: nothing when it is no member; else whether it trusts who admitted
it, that account's state, and each member's. -/
def seat (own : Nat) (trust : Nat → Bool) (account : Nat → Nat) (r : Room) :
    Option (Bool × Option Nat × List (Nat × Nat)) :=
  if r.current.has own then
    some (match r.current.admitter own with
          | some x => x == own || trust x
          | none => false,
      (r.current.admitter own).map account,
      r.current.members.map fun m => (m, account m))
  else none

/-! ## The indexes, as they are and as the rule keeps them -/

def leansAll (own a : Nat) (rs : List Room) : List Room :=
  rs.filter fun r => r.current.admitter own == some a

def leans (own a : Nat) (rs : List Room) : List Room :=
  rs.filter fun r => r.current.has own && r.current.admitter own == some a

def holds (own a : Nat) (rs : List Room) : List Room :=
  rs.filter fun r =>
    r.current.has own && (r.current.has a || r.current.admitter own == some a)

def admits (own a : Nat) (rs : List Room) : List Room :=
  rs.filter fun r => r.current.has own && r.current.has a

/-! ## No seat is missed -/

/-- When only `a`'s trust moves, every room whose seat changes is filed in `leans`. -/
theorem leans_enough {own a : Nat} {t t' : Nat → Bool} (acc : Nat → Nat)
    (only : ∀ x, x ≠ a → t x = t' x) {rs : List Room} {r : Room} (hr : r ∈ rs)
    (moved : seat own t acc r ≠ seat own t' acc r) : r ∈ leans own a rs := by
  unfold leans
  rw [List.mem_filter]
  refine ⟨hr, ?_⟩
  cases hm : r.current.has own with
  | false => simp [seat, hm] at moved
  | true =>
    cases hb : r.current.admitter own with
    | none => simp [seat, hm, hb] at moved
    | some x =>
      by_cases hx : x = a
      · simp [hx]
      · simp [seat, hm, hb, only x hx] at moved

/-- When only `a`'s state moves, every room whose seat changes is filed in `holds`. -/
theorem holds_enough {own a : Nat} {s s' : Nat → Nat} (t : Nat → Bool)
    (only : ∀ x, x ≠ a → s x = s' x) {rs : List Room} {r : Room} (hr : r ∈ rs)
    (moved : seat own t s r ≠ seat own t s' r) : r ∈ holds own a rs := by
  unfold holds
  rw [List.mem_filter]
  refine ⟨hr, ?_⟩
  cases hm : r.current.has own with
  | false => simp [seat, hm] at moved
  | true =>
    cases ha : r.current.has a with
    | true => simp
    | false =>
      by_cases hb : r.current.admitter own = some a
      · simp [hb]
      · exfalso
        apply moved
        have admitter : (r.current.admitter own).map s = (r.current.admitter own).map s' := by
          cases h : r.current.admitter own with
          | none => rfl
          | some x =>
            have : x ≠ a := fun e => hb (by rw [h, e])
            simp [only x this]
        have members : (r.current.members.map fun m => (m, s m)) =
            r.current.members.map fun m => (m, s' m) := by
          apply List.map_congr_left
          intro m hmem
          have : m ≠ a := by
            intro e
            subst e
            simp [Log.has, hmem] at ha
          simp [only m this]
        simp only [seat, hm, ite_true, admitter, members]

/-- Asking `admits` alone answers what asking every room does. -/
theorem admits_enough (k : Known) (own a : Nat) (rs : List Room) :
    via k own a (admits own a rs) = via k own a rs := by
  induction rs with
  | nil => rfl
  | cons r rest ih =>
    unfold via admits at *
    by_cases h : (r.current.has own && r.current.has a) = true
    · simp only [List.filter_cons, h, ite_true, List.any_cons, ih]
    · have none : r.vouches k own a = false := by
        simp only [Bool.not_eq_true] at h
        simp [Room.vouches, h]
      simp only [List.filter_cons, h, List.any_cons, none, Bool.false_or]
      simpa using ih

/-! ## An account this one vouches for by act

`trusts` is what a seat asks of the account that admitted this one. One vouched for by act is
trusted whatever a room says of it, so what rooms say of it need reach no seat. -/

def trusts (k : Known) (own : Nat) (rs : List Room) (a : Nat) : Bool :=
  k.direct a || via k own a rs

theorem settled {k : Known} {own a : Nat} (h : k.direct a = true) (rs rs' : List Room) :
    trusts k own rs a = trusts k own rs' a := by simp [trusts, h]

/-- So when rooms move and only what they say of `a` could change, `a` vouched for by act, every
seat stands: a removal of `a` elsewhere re-derives none of the rooms `a` admitted this one to. -/
theorem settled_seats {k : Known} {own a : Nat} (h : k.direct a = true) {rs rs' : List Room}
    (only : ∀ x, x ≠ a → trusts k own rs x = trusts k own rs' x) (r : Room) :
    seat own (trusts k own rs) k.account r = seat own (trusts k own rs') k.account r := by
  have same : trusts k own rs = trusts k own rs' := by
    funext x
    by_cases hx : x = a
    · subst hx
      exact settled h rs rs'
    · exact only x hx
  rw [same]

/-! ## What each keeps and visits -/

/-- The rooms this account is a member of now. -/
def joined (own : Nat) (rs : List Room) : List Room := rs.filter fun r => r.current.has own

theorem length_filter_le_of_imp {α : Type} {p q : α → Bool} (h : ∀ x, p x = true → q x = true)
    (l : List α) : (l.filter p).length ≤ (l.filter q).length := by
  induction l with
  | nil => simp
  | cons x rest ih =>
    simp only [List.filter_cons]
    cases hp : p x with
    | true => simp [h x hp, ih]
    | false => cases hq : q x <;> simp <;> omega

/-- A lookup visits at most the rooms this account is in, however many it left. -/
theorem leans_visits (own a : Nat) (rs : List Room) :
    (leans own a rs).length ≤ (joined own rs).length :=
  length_filter_le_of_imp (by intro r h; simp only [Bool.and_eq_true] at h; exact h.1) rs

theorem holds_visits (own a : Nat) (rs : List Room) :
    (holds own a rs).length ≤ (joined own rs).length :=
  length_filter_le_of_imp (by intro r h; simp only [Bool.and_eq_true] at h; exact h.1) rs

theorem admits_visits (own a : Nat) (rs : List Room) :
    (admits own a rs).length ≤ (joined own rs).length :=
  length_filter_le_of_imp (by intro r h; simp only [Bool.and_eq_true] at h; exact h.1) rs

/-- A room `x` rooted, admitted `own` to and removed it from, as its log keeps it. -/
def leftRoom (own x : Nat) : Room := ⟨⟨[x], [(own, x), (x, x)], [own]⟩, []⟩

/-- Today a vouch for `x` visits every room it ever admitted this account to. -/
theorem leansAll_grows (own x n : Nat) :
    (leansAll own x (List.replicate n (leftRoom own x))).length = n := by
  simp [leansAll, leftRoom, Log.admitter, List.lookup]

/-- Under the rule it visits none of them. -/
theorem leans_left (own x n : Nat) (h : own ≠ x) :
    leans own x (List.replicate n (leftRoom own x)) = [] := by
  simp [leans, leftRoom, Log.has, h]

/-! ## Kept in step

An entry is refiled as its room's log moves, from that room alone, so an added account is filed
again though its entry had gone. -/

inductive Op where
  | add (by_ a : Nat)
  | remove (a : Nat)
deriving DecidableEq, Repr

def Log.step (l : Log) : Op → Log
  | .add x a => ⟨a :: l.members.filter (· != a), (a, x) :: l.admitted, l.taken⟩
  | .remove a => ⟨l.members.filter (· != a), l.admitted, a :: l.taken⟩

/-- What `leans` files a room under: one account, or none. -/
def under (own : Nat) (l : Log) : Option Nat := if l.has own then l.admitter own else none

theorem under_iff (own a : Nat) (r : Room) (rs : List Room) (h : r ∈ rs) :
    r ∈ leans own a rs ↔ under own r.current = some a := by
  unfold leans under
  rw [List.mem_filter]
  cases hm : r.current.has own <;> simp [h]

theorem removed (own : Nat) (l : Log) : under own (l.step (.remove own)) = none := by
  simp [under, Log.step, Log.has]

/-- The `Remove` is the event that takes the seat: before it there is one, after it none, so the
step that drops the entry is the step that reports the seat gone. -/
theorem removal_unseats (own : Nat) (t : Nat → Bool) (acc : Nat → Nat) (r : Room)
    (h : r.current.has own = true) :
    (seat own t acc r).isSome = true ∧
      seat own t acc ⟨r.current.step (.remove own), r.prior⟩ = none := by
  constructor
  · simp [seat, h]
  · simp [seat, Log.step, Log.has]

/-- Once its seat is gone, nothing about another account brings it back. -/
theorem unseated (own : Nat) (t t' : Nat → Bool) (acc acc' : Nat → Nat) (r : Room)
    (h : r.current.has own = false) : seat own t acc r = seat own t' acc' r := by
  simp [seat, h]

/-- A removal of either account ends the room's vouch, whatever logs it succeeded. -/
theorem removal_ends (k : Known) (own a x : Nat) (r : Room) (h : x = own ∨ x = a) :
    Room.vouches k own a ⟨r.current.step (.remove x), r.prior⟩ = false := by
  rcases h with rfl | rfl <;> simp [Room.vouches, Log.step, Log.has]

/-- A member at the stated length that the new root adds none of is taken out. -/
theorem left_out {stated : Log} {x a : Nat} {adds : List Nat} (member : stated.has a = true)
    (out : (x :: adds).contains a = false) : (stated.root x adds).taken.contains a = true := by
  simp only [Log.has, List.contains_iff_mem] at member
  simp only [Log.root, List.contains_iff_mem, List.mem_filter]
  exact ⟨member, by rw [out]; rfl⟩

/-- An account added past the stated length is not, and its `Add` appended again on the new log
leaves it so. -/
theorem late_kept {stated : Log} {a : Nat} (x y : Nat) (adds : List Nat)
    (late : stated.has a = false) :
    (stated.root x adds).taken.contains a = false ∧
      ((stated.root x adds).step (.add y a)).taken.contains a = false := by
  have out : (stated.root x adds).taken.contains a = false := by
    rw [Bool.eq_false_iff]
    intro h
    simp only [Log.root, List.contains_iff_mem, List.mem_filter] at h
    simp [Log.has, h.1] at late
  exact ⟨out, out⟩

/-- An account a root left out, added again by one this account vouches for by no act, is vouched
for by no log the room succeeded. -/
theorem left_out_unvouched (k : Known) (own : Nat) {a x y : Nat} {r : Room} {stated : Log}
    {adds : List Nat} (member : stated.has a = true) (out : (x :: adds).contains a = false)
    (h : k.direct y = false) :
    Room.vouches k own a ⟨(r.root stated x adds).current.step (.add y a),
      (r.root stated x adds).prior⟩ = false := by
  have taken : ((stated.root x adds).step (.add y a)).taken.contains a = true := left_out member out
  have own' : Log.vouches k own a ((stated.root x adds).step (.add y a)) = false := by
    simp [Log.vouches, Log.step, Log.admitter, h]
  simp only [Room.vouches, Room.root, Room.chain, heard, taken, ite_true, List.any_cons,
    List.any_nil, own', Bool.or_false, Bool.and_false]

/-- Past a log that took `a` out, no older log is heard, however deep it lies. -/
theorem heard_stops {a : Nat} {l : Log} (h : l.taken.contains a = true) (newer older : List Log) :
    heard a (newer ++ l :: older) = heard a (newer ++ [l]) := by
  induction newer with
  | nil => simp only [List.nil_append, heard, h, ite_true]
  | cons x rest ih => simp only [List.cons_append, heard, ih]

/-- An account removed and added again is vouched for as in a room never rooted again, whoever
added it. -/
theorem readded_rerooted (k : Known) (own a x : Nat) (l : Log) (prior : List Log) :
    Room.vouches k own a ⟨(l.step (.remove a)).step (.add x a), prior⟩ =
      Room.vouches k own a ⟨(l.step (.remove a)).step (.add x a), []⟩ := by
  simp [Room.vouches, Room.chain, heard, Log.step]

/-- So when nobody this account vouches for by act added it, neither room vouches for it. -/
theorem readded_unvouched (k : Known) (own a x : Nat) (l : Log) (prior : List Log)
    (h : k.direct x = false) :
    Room.vouches k own a ⟨(l.step (.remove a)).step (.add x a), prior⟩ = false := by
  simp [Room.vouches, Room.chain, heard, Log.step, Log.vouches, Log.admitter, h]

theorem readded (own x : Nat) (l : Log) : under own (l.step (.add x own)) = some x := by
  simp [under, Log.step, Log.has, Log.admitter]

/-! ## Rules that lose a room

This account is 0, 1 is vouched for by act, 2 and 3 are members. -/

def known : Known := ⟨fun x => x == 1, fun _ => 0⟩

/-- 2 rooted a room, admitted this account and left it. -/
def orphaned : Room := ⟨⟨[0], [(0, 2), (2, 2)], [2]⟩, []⟩

/-- Filing a room under its members alone loses the one whose admitter left it: its seat still moves
with that account's trust and its state. -/
theorem admitter_left :
    orphaned.current.has 2 = false ∧
      seat 0 (fun _ => false) (fun _ => 0) orphaned ≠ seat 0 (· == 2) (fun _ => 0) orphaned ∧
      seat 0 (· == 2) (fun _ => 0) orphaned ≠ seat 0 (· == 2) (· * 7) orphaned := by decide

/-- 1 rooted a room and admitted this account and 2; 3 rooted it again with the same members. -/
def rerooted : Room :=
  ⟨⟨[3, 2, 1, 0], [(0, 3), (2, 3), (1, 3), (3, 3)], []⟩,
    [⟨[3, 2, 0, 1], [(3, 1), (2, 1), (0, 1), (1, 1)], []⟩]⟩

/-- `r` once its current log removed `a`. -/
def Room.without (r : Room) (a : Nat) : Room := ⟨r.current.step (.remove a), r.prior⟩

/-- The succeeded log carries the vouch to the log that succeeded it. -/
theorem rerooted_vouches : rerooted.vouches known 0 2 = true := by decide

/-- Before, the vouch outlived a removal of either only because the room had been rooted again. -/
theorem rerooted_kept :
    (rerooted.without 0).vouchedBefore known 0 2 = true ∧
      (rerooted.without 2).vouchedBefore known 0 2 = true ∧
      (Room.mk ⟨[2, 0, 1], [(2, 1), (0, 1), (1, 1)], []⟩ []).vouchedBefore known 0 2 = true ∧
      ((Room.mk ⟨[2, 0, 1], [(2, 1), (0, 1), (1, 1)], []⟩ []).without 0).vouchedBefore known 0 2 =
        false := by decide

/-- Asking only that both are members now lets the older log speak again once 4, vouched for by
nobody, adds back the account it removed. -/
theorem readded_kept :
    let r : Room := ⟨(rerooted.current.step (.remove 2)).step (.add 4 2), rerooted.prior⟩
    (r.current.has 0 && r.current.has 2 && r.vouchedBefore known 0 2) = true ∧
      r.vouches known 0 2 = false := by decide

/-- 1 rooted a room and admitted this account and 2; 3 rooted it again. -/
def before : Log := ⟨[3, 2, 0, 1], [(3, 1), (2, 1), (0, 1), (1, 1)], []⟩

/-- Rooted again without 2, which 4 adds later, the room vouches for 2 by no log, where asking only
that both are members now would hear the older one. -/
theorem rooted_without :
    let rooted := (Room.mk before []).root before 3 [1, 0]
    let r : Room := ⟨rooted.current.step (.add 4 2), rooted.prior⟩
    (r.current.has 0 && r.current.has 2 && r.vouchedBefore known 0 2) = true ∧
      r.vouches known 0 2 = false := by decide

/-- 1 added 2 past the length the new root states, and 4 appends that `Add` again on the new log:
the log that holds 1's own `Add` still vouches. -/
theorem reappended :
    let stated : Log := ⟨[3, 0, 1], [(3, 1), (0, 1), (1, 1)], []⟩
    let rooted := (Room.mk (stated.step (.add 1 2)) []).root stated 3 [1, 0]
    Room.vouches known 0 2 ⟨rooted.current.step (.add 4 2), rooted.prior⟩ = true := by decide

end Shared
end Embedded
