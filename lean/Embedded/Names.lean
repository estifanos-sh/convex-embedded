/-! docs/spec/sync/reclaim.yaml, Rotate, Owners; docs/spec/fields/ids.yaml, Named; docs/spec/fields/log.yaml, Rekeyed -/

namespace Embedded.Names

abbrev Writer := Nat

abbrev Item := Writer × Nat

inductive Who
  | own
  | slot (s : Nat)
  deriving DecidableEq, Repr

structure Ref where
  who : Who
  n : Nat
  deriving DecidableEq, Repr

structure Record where
  counter : Nat
  mints : List Nat
  ops : List Ref
  address : List Ref
  deriving DecidableEq, Repr

def mean (table : Nat → Option Writer) (owner : Writer) : Ref → Option Item
  | ⟨.own, n⟩ => some (owner, n)
  | ⟨.slot s, n⟩ => (table s).map (·, n)

def moved (through : Nat) (r : Record) : Bool := decide (through < r.counter)

def minted (through : Nat) (rs : List Record) (n : Nat) : Bool :=
  rs.any fun r => moved through r && r.mints.contains n

def image (a b : Writer) (through : Nat) (rs : List Record) : Item → Item
  | (w, n) => if w = a && minted through rs n then (b, n) else (w, n)

def owner (a b : Writer) (through : Nat) (r : Record) : Writer := if moved through r then b else a

namespace Today

def unname (index through : Nat) (rs : List Record) (r : Record) : Record :=
  if moved through r then
    { r with ops := r.ops.map fun x =>
        if x.who = .slot index && minted through rs x.n then ⟨.own, x.n⟩ else x }
  else r

def held (slot : Nat) (head : List Nat) (x : Ref) : Ref :=
  match x.who with
  | .own => if head.contains x.n then ⟨.slot slot, x.n⟩ else x
  | .slot _ => x

def rekey (slot through : Nat) (head : List Nat) (r : Record) : Record :=
  if moved through r then
    { r with ops := r.ops.map (held slot head), address := r.address.map (held slot head) }
  else r

end Today

def table : Nat → Option Writer := fun s => if s = 1 then some 10 else none

def edited : List Record :=
  [⟨1, [5], [⟨.slot 1, 5⟩], []⟩, ⟨2, [], [], [⟨.slot 1, 5⟩]⟩]

theorem row_edited :
    let after := edited.map (Today.rekey 1 0 [] ∘ Today.unname 1 0 edited)
    (after.map fun r => r.ops.map (mean table (owner 10 20 0 r))) = [[some (20, 5)], []] ∧
    (after.map fun r => r.address.map (mean table (owner 10 20 0 r))) = [[], [some (10, 5)]] ∧
    image 10 20 0 edited (10, 5) = (20, 5) := by
  decide

def answered : List Record :=
  [⟨1, [5], [⟨.own, 5⟩], []⟩, ⟨2, [], [], [⟨.own, 5⟩]⟩]

theorem row_answered :
    let after := answered.map (Today.rekey 1 1 [])
    (after.map fun r => r.address.map (mean table (owner 10 20 1 r))) = [[], [some (20, 5)]] ∧
    image 10 20 1 answered (10, 5) = (10, 5) := by
  decide

example :
    ((answered.map (Today.rekey 1 1 [5])).map fun r =>
      r.address.map (mean table (owner 10 20 1 r))) = [[], [some (10, 5)]] := by
  decide

namespace Slots

def Record.refs (r : Record) : List Ref := r.ops ++ r.address

def respell (sa through : Nat) (rs : List Record) (x : Ref) : Ref :=
  let s := match x.who with
    | .own => sa
    | .slot s => s
  if s = sa && minted through rs x.n then ⟨.own, x.n⟩ else ⟨.slot s, x.n⟩

def rekey (sa through : Nat) (rs : List Record) (r : Record) : Record :=
  if moved through r then
    { r with ops := r.ops.map (respell sa through rs),
             address := r.address.map (respell sa through rs) }
  else r

theorem rotation_keeps (table table' : Nat → Option Writer) (w : Writer) (x : Ref)
    (kept : ∀ s v, table s = some v → table' s = some v) (i : Item)
    (h : mean table w x = some i) : mean table' w x = some i := by
  cases x with
  | mk who n =>
    cases who with
    | own => exact h
    | slot s =>
      simp only [mean] at h ⊢
      cases hs : table s with
      | none => simp [hs] at h
      | some v => rw [hs] at h; rw [kept s v hs]; exact h

theorem respell_follows (table table' : Nat → Option Writer) (a b : Writer) (sa through : Nat)
    (rs : List Record) (x : Ref) (i : Item)
    (kept : ∀ s v, table s = some v → table' s = some v)
    (at_sa : table sa = some a) (one : ∀ s, table s = some a → s = sa)
    (h : mean table a x = some i) :
    mean table' b (respell sa through rs x) = some (image a b through rs i) := by
  cases x with
  | mk who n =>
    cases who with
    | own =>
      simp only [mean, Option.some.injEq] at h
      subst h
      simp only [respell, Bool.true_and, image, decide_true]
      by_cases m : minted through rs n = true
      · simp [m, mean]
      · simp only [m]
        simp [mean, kept sa a at_sa]
    | slot s =>
      simp only [mean] at h
      cases hs : table s with
      | none => simp [hs] at h
      | some v =>
        rw [hs] at h
        simp only [Option.map_some, Option.some.injEq] at h
        subst h
        simp only [respell, image]
        by_cases e : s = sa
        · subst e
          have va : v = a := by rw [at_sa] at hs; exact (Option.some.inj hs).symm
          subst va
          by_cases m : minted through rs n = true
          · simp [m, mean]
          · simp [m, mean, kept s v hs]
        · have ne : v ≠ a := fun va => e (one s (va ▸ hs))
          simp [e, ne, mean, kept s v hs]

private theorem refs_follow (table table' : Nat → Option Writer) (a b : Writer) (sa through : Nat)
    (rs : List Record) (l : List Ref)
    (kept : ∀ s v, table s = some v → table' s = some v)
    (at_sa : table sa = some a) (one : ∀ s, table s = some a → s = sa)
    (named : ∀ x ∈ l, ∃ i, mean table a x = some i) :
    (l.map (respell sa through rs)).map (mean table' b) =
      l.map fun x => (mean table a x).map (image a b through rs) := by
  rw [List.map_map]
  apply List.map_congr_left
  intro x hx
  obtain ⟨i, hi⟩ := named x hx
  simp only [Function.comp, hi, Option.map_some]
  exact respell_follows table table' a b sa through rs x i kept at_sa one hi

theorem rekey_follows (table table' : Nat → Option Writer) (a b : Writer) (sa through : Nat)
    (rs : List Record) (r : Record) (mv : moved through r = true)
    (kept : ∀ s v, table s = some v → table' s = some v)
    (at_sa : table sa = some a) (one : ∀ s, table s = some a → s = sa)
    (named : ∀ x ∈ Record.refs r, ∃ i, mean table a x = some i) :
    (Record.refs (rekey sa through rs r)).map (mean table' b) =
      (Record.refs r).map fun x => (mean table a x).map (image a b through rs) := by
  simp only [rekey, mv, ite_true, Record.refs, List.map_append]
  rw [refs_follow table table' a b sa through rs r.ops kept at_sa one
        (fun x hx => named x (List.mem_append_left _ hx)),
      refs_follow table table' a b sa through rs r.address kept at_sa one
        (fun x hx => named x (List.mem_append_right _ hx))]

def table' : Nat → Option Writer := fun s => if s = 2 then some 20 else table s

theorem rows_follow :
    ((edited.map (rekey 1 0 edited)).map fun r =>
      (Record.refs r).map (mean table' (owner 10 20 0 r))) = [[some (20, 5)], [some (20, 5)]] ∧
    ((answered.map (rekey 1 1 answered)).map fun r =>
      (Record.refs r).map (mean table' (owner 10 20 1 r))) = [[some (10, 5)], [some (10, 5)]] := by
  decide

end Slots

/-! docs/spec/fields/log.yaml, Rekeyed -/

namespace Keys

inductive Source
    | head
    | logged
    | own
  deriving DecidableEq, Repr

inductive Image
  | is (k : Nat)
  | gone
  deriving DecidableEq, Repr

def today (head' : List Nat) (aligned : Nat → Option Nat) (minted : Nat → Nat) :
    Source → Nat → Image
  | .head, k => (aligned k).elim .gone .is
  | .logged, k => if head'.contains k then .is k else .gone
  | .own, k => .is (minted k)

def image (aligned : Nat → Option Nat) (minted : Nat → Nat) : Source → Nat → Image
  | .head, k => (aligned k).elim .gone .is
  | .logged, k => .is k
  | .own, k => .is (minted k)

def delete (img : Nat → Image) (ks : List Nat) : List Nat :=
  ks.filterMap fun k => match img k with
    | .is k => some k
    | .gone => none

theorem pending_never_gone (aligned : Nat → Option Nat) (minted : Nat → Nat) (s : Source) (k : Nat)
    (pending : s ≠ .head) : image aligned minted s k ≠ .gone := by
  cases s with
  | head => exact absurd rfl pending
  | logged => simp [image]
  | own => simp [image]

theorem delete_kept (aligned : Nat → Option Nat) (minted : Nat → Nat) (s : Source) (ks : List Nat)
    (pending : s ≠ .head) : (delete (image aligned minted s) ks).length = ks.length := by
  induction ks with
  | nil => rfl
  | cons k ks ih =>
    have here := pending_never_gone aligned minted s k pending
    simp only [delete, List.filterMap_cons] at ih ⊢
    cases h : image aligned minted s k with
    | is k' => simp [ih]
    | gone => exact absurd h here

theorem row_delete :
    delete (today [] (fun _ => none) id .logged) [7, 8] = [] ∧
    delete (image (fun _ => none) id .logged) [7, 8] = [7, 8] := by
  decide

end Keys

end Embedded.Names
