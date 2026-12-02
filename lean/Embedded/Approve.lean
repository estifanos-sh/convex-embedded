/-!
# A device approved by the request its screen shows

The executable model of `docs/spec/sync/keys.yaml, Approved`. A new device `N`, signed in and
locked, shows a request: its key, the first bytes of the root of the account its user's log
roots, and a secret only its seed and that root derive (`Texts`, `Separated`). An unlocked device
`D` of an account reads the request by its camera and appends `Approved{member, proof}`, the proof
a MAC under the request's secret of the root and the member. Two claims:

* `D` adds only the key it read, and only for its own account: a request naming another root is
  refused and writes nothing (`adds_read`, `prefix_refused`, `own_refused`).
* `N` takes a generation only from a proof its own screen's secret makes: an `Approved` of its
  key that a party without that secret signed, in any log, under any root, leaves it locked
  (`forged_locked`), and the honest approval unlocks it (`approved_unlocks`).

Keys, roots and secrets are small numbers; a secret is the pair of the seed and root it is
expanded from, and a proof the triple a MAC binds, so a proof is made only from its secret
(the ideal MAC and HKDF).
-/

namespace Embedded.Approve

/-- A device's seed; its key is the seed itself in this model. -/
abbrev Seed := Nat
abbrev Root := Nat

/-- docs/spec/sync/keys.yaml, Texts: the request a locked device shows. -/
structure Request where
  key : Nat
  named : Root
  secret : Seed × Root
deriving DecidableEq, Repr

/-- The secret `seed` expands under `root` (`Separated`). -/
def secret (seed : Seed) (root : Root) : Seed × Root := (seed, root)

/-- The request `seed` shows while its user's log roots `root`. -/
def shown (seed : Seed) (root : Root) : Request := ⟨seed, root, secret seed root⟩

/-- An `Approved` entry: the member added and the proof. -/
structure Approved where
  member : Nat
  proof : (Seed × Root) × Root × Nat
deriving DecidableEq, Repr

/-- The MAC under `s` of the root and the member. -/
def mac (s : Seed × Root) (root : Root) (member : Nat) : (Seed × Root) × Root × Nat :=
  (s, root, member)

/-- What `D`'s act writes: nothing (refused, or the member already a device), or one entry. -/
inductive Written where
  | refused
  | already
  | appended (entry : Approved)
deriving DecidableEq, Repr

/-- `D`, a device `own` of the account rooted at `root` whose devices are `devices`, given the
request `r` its camera read (`Approved`). -/
def approve (root : Root) (own : Nat) (devices : List Nat) (r : Request) : Written :=
  if r.named ≠ root ∨ r.key = own then .refused
  else if r.key ∈ devices then .already
  else .appended ⟨r.key, mac r.secret root r.key⟩

/-- `N`, of seed `seed`, takes the generation an `Approved` in the log rooted at `root` wraps it
only when the entry names its key and the proof is the one its own secret for that root makes. -/
def takes (seed : Seed) (root : Root) (e : Approved) : Bool :=
  e.member == seed && e.proof == mac (secret seed root) root seed

/-- Every entry a party holding the secrets `known` can write, of members and roots below `n`. -/
def forgeable (known : List (Seed × Root)) (n : Nat) : List Approved :=
  known.flatMap fun s => (List.range n).flatMap fun root =>
    (List.range n).map fun member => ⟨member, mac s root member⟩

def small : List Nat := List.range 3

/-! ## Laws -/

/-- `D` adds only the key it read. -/
theorem adds_read :
    ∀ root ∈ small, ∀ own ∈ small, ∀ seed ∈ small, ∀ at_ ∈ small,
      (match approve root own [] (shown seed at_) with
        | .appended e => e.member == seed
        | _ => true) = true := by
  decide +kernel

/-- A request naming another root is refused and writes nothing. -/
theorem prefix_refused :
    ∀ root ∈ small, ∀ own ∈ small, ∀ seed ∈ small, ∀ at_ ∈ small,
      at_ ≠ root → approve root own [] (shown seed at_) = .refused := by
  decide +kernel

/-- A device's own request on itself is refused. -/
theorem own_refused :
    ∀ root ∈ small, ∀ own ∈ small, approve root own [] (shown own root) = .refused := by
  decide +kernel

/-- An already-added member writes nothing. -/
theorem added_once :
    ∀ root ∈ small, ∀ own ∈ small, ∀ seed ∈ small,
      seed ≠ own → approve root own [seed] (shown seed root) = .already := by
  decide +kernel

/-- The honest approval: `D` of the root `N`'s user's log roots reads `N`'s request, and `N`
takes the generation it wraps. -/
theorem approved_unlocks :
    ∀ root ∈ small, ∀ own ∈ small, ∀ seed ∈ small, seed ≠ own →
      (match approve root own [] (shown seed root) with
        | .appended e => takes seed root e
        | _ => false) = true := by
  decide +kernel

set_option maxRecDepth 100000 in
/-- A forged root (A4): a deployment holding every secret but `N`'s own for the root it shows
writes no `Approved` `N` takes, under that root or any other, so `N` stays locked. -/
theorem forged_locked :
    ∀ seed ∈ small, ∀ root ∈ small,
      ∀ e ∈ forgeable ((small.flatMap fun s => small.map fun r => (s, r)).filter
          (· ≠ secret seed root)) 3,
        takes seed root e = false := by
  decide +kernel

/-- A photographed request (A5) gives a secret that proves an approval for `N`'s real root
alone: an entry made under it in a log of any other root is not taken. -/
theorem photo_root_bound :
    ∀ seed ∈ small, ∀ root ∈ small, ∀ other ∈ small, other ≠ root →
      ∀ e ∈ forgeable [secret seed root] 3, takes seed other e = false := by
  decide +kernel

end Embedded.Approve
