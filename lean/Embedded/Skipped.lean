/-!
# Three marks on an admission row: every read a push skips would have found nothing

The model of the three marks the deployment keeps on a writer's admission row so that its
push skips three index reads that nearly always find nothing (`docs/spec/sync/peers.yaml,
Superseded`; `docs/spec/fields/ids.yaml, Prefix`; `docs/spec/mutations/admission.yaml, Amended`).
Each step is one Convex transaction: Convex runs them serializably, and a push reads its own
admission row, so a transaction that raises a mark on it and the push are ordered, never
interleaved.

Every mark is one past the greatest counter it covers, 0 where it covers none. No step lowers one.

- `claimed`: the writer's counters a `claims` row names. The claimant's push raises it on the
  claimed writer's row with the claim it files. A writer claimed before its row exists has nowhere
  to raise it, so creating the row primes it from the claims filed (`unprimed_misses`).
- `minted`: the counters filed in `mints` under the writer's prefix, whoever files them. A push that
  files under another writer's prefix, as a moved record's does, raises it on that writer's row
  (`foreign_misses`). One writer holds a prefix, for the deployment's life (`owner_kept`): `pre` is any function,
  two writers may share its value, and the second is admitted holding none (`shared_misses`). Its
  records that insert are refused and file no id (`shared_files_nothing`); its others run.
- `amendable`: the writer's own counters that logged a collaborative field. Only the writer's push raises
  it, so a fold still writes no admission row. A fold amends only a logged record, at or past the
  bound the row's retires reached.

A writer's first push files its ids and its log rows before it creates its row, so the row it
creates carries the marks of what its own transaction filed (`first_misses`).

`skip_claims`, `skip_mints` and `skip_amends`: after any steps, the read a mark gates and the read
itself answer the same. A mark only skips a read, and refuses nothing.
-/

namespace Embedded.Skipped

/-- A writer and one of its counters. -/
abbrev Dot := Nat × Nat

structure Row where
  claimed : Nat
  minted : Nat
  amendable : Nat
  /-- One past the counter through which no amend is left (`retiredAmends`). -/
  bound : Nat
deriving DecidableEq

structure State where
  row : Nat → Option Row
  /-- The writer whose row holds a prefix. A sealed, retired or hosted writer's row holds none. -/
  owner : Nat → Option Nat
  claims : List Dot
  /-- A prefix and a counter filed under it. -/
  mints : List Dot
  logged : List Dot
  amends : List Dot

def empty : State := ⟨fun _ => none, fun _ => none, [], [], [], []⟩

/-- One past the greatest counter `l` names of `w`. -/
def top (w : Nat) (l : List Dot) : Nat :=
  l.foldr (fun d t => if d.1 = w then max (d.2 + 1) t else t) 0

theorem lt_top (w c : Nat) (l : List Dot) (h : (w, c) ∈ l) : c < top w l := by
  induction l with
  | nil => simp at h
  | cons d l ih =>
    simp only [top, List.foldr_cons]
    rcases List.mem_cons.mp h with e | h
    · subst e
      simp only [ite_true]
      omega
    · have := ih h
      simp only [top] at this
      split <;> omega

/-- One past the greatest of `l`: the mark a transaction's own filings leave. -/
def cap (l : List Nat) : Nat := l.foldr (fun c t => max (c + 1) t) 0

theorem lt_cap (c : Nat) (l : List Nat) (h : c ∈ l) : c < cap l := by
  induction l with
  | nil => simp at h
  | cons d l ih =>
    simp only [cap, List.foldr_cons]
    rcases List.mem_cons.mp h with e | h
    · omega
    · have := ih h
      simp only [cap] at this
      omega

def State.add (s : State) (w : Nat) (r : Row) : State :=
  { s with row := fun x => if x = w then some r else s.row x }

def State.set (s : State) (w : Nat) (f : Row → Row) : State :=
  { s with row := fun x => if x = w then (s.row x).map f else s.row x }

inductive Step
  /-- `w`'s first push: it files counters `ms` under its prefix, logs `ls`, then creates its row.
  Where another writer's row holds the prefix, `w`'s row holds none, and a record that inserts is
  refused, its row made all the same for the counter it spends. The refusal is a record's, so a
  push of several is `first w [] ls` with `ls` the counters of those it did not refuse. -/
  | first (w : Nat) (ms ls : List Nat)
  /-- `w`'s row is created on any other path, holding no prefix: a seal, a retirement, a fold. -/
  | create (w : Nat)
  /-- Another writer's push files a claim of `w`'s counter `c`. -/
  | claim (w c : Nat)
  /-- A push, `w`'s or another's, files counter `c` under `w`'s prefix. -/
  | mint (w c : Nat)
  /-- `w`'s push logs a collaborative field at counter `c`. -/
  | log (w c : Nat)
  /-- A fold amends `w`'s record `c`. -/
  | amend (w c : Nat)
  /-- `w`'s push or a collection step deletes the amends below `b`. -/
  | retire (w b : Nat)
  /-- A reset, a retention or a taken claim deletes any rows, never a mark. -/
  | drop (claims mints logged amends : Dot → Bool)

def State.step (pre : Nat → Nat) (s : State) : Step → State
  | .first w ms ls =>
    match s.row w, s.owner (pre w) with
    | none, none =>
      { s.add w ⟨top w s.claims, cap ms, cap ls, 0⟩ with
        owner := fun p => if p = pre w then some w else s.owner p
        mints := ms.map (pre w, ·) ++ s.mints
        logged := ls.map (w, ·) ++ s.logged }
    | none, some _ =>
      let ls := if ms = [] then ls else []
      { s.add w ⟨top w s.claims, 0, cap ls, 0⟩ with logged := ls.map (w, ·) ++ s.logged }
    | some _, _ => s
  | .create w =>
    match s.row w with
    | some _ => s
    | none => s.add w ⟨top w s.claims, 0, 0, 0⟩
  | .claim w c =>
    { s.set w (fun r => { r with claimed := max r.claimed (c + 1) }) with
      claims := (w, c) :: s.claims }
  | .mint w c =>
    if s.owner (pre w) = some w then
      { s.set w (fun r => { r with minted := max r.minted (c + 1) }) with
        mints := (pre w, c) :: s.mints }
    else s
  | .log w c =>
    match s.row w with
    | none => s
    | some _ =>
      { s.set w (fun r => { r with amendable := max r.amendable (c + 1) }) with
        logged := (w, c) :: s.logged }
  | .amend w c =>
    match s.row w with
    | none => s
    | some r =>
      if (w, c) ∈ s.logged ∧ r.bound ≤ c then { s with amends := (w, c) :: s.amends } else s
  | .retire w b =>
    { s.set w (fun r => { r with bound := max r.bound b }) with
      amends := s.amends.filter fun d => decide (d.1 = w → b ≤ d.2) }
  | .drop p q l a =>
    { s with
      claims := s.claims.filter p, mints := s.mints.filter q,
      logged := s.logged.filter l, amends := s.amends.filter a }

structure Inv (pre : Nat → Nat) (s : State) : Prop where
  owns : ∀ p w, s.owner p = some w → pre w = p ∧ ∃ r, s.row w = some r
  claims : ∀ w c r, (w, c) ∈ s.claims → s.row w = some r → c < r.claimed
  mints : ∀ p c, (p, c) ∈ s.mints → ∃ w r, s.owner p = some w ∧ s.row w = some r ∧ c < r.minted
  logged : ∀ w c, (w, c) ∈ s.logged → ∃ r, s.row w = some r ∧ c < r.amendable
  amends : ∀ w c, (w, c) ∈ s.amends → ∃ r, s.row w = some r ∧ c < r.amendable ∧ r.bound ≤ c

theorem empty_inv (pre : Nat → Nat) : Inv pre empty := by
  constructor <;> intros <;> simp_all [empty]

theorem add_row (s : State) (w x : Nat) (n r : Row) (e : s.row w = none) (h : s.row x = some r) :
    (s.add w n).row x = some r := by
  have : x ≠ w := by rintro rfl; simp [e] at h
  simp [State.add, this, h]

/-- A row changed by `f`, and what an earlier fact about it becomes. -/
theorem set_row (s : State) (w x : Nat) (f : Row → Row) (r : Row) (h : s.row x = some r) :
    (s.set w f).row x = some (if x = w then f r else r) := by
  by_cases e : x = w <;> simp [State.set, e, h] <;> simp_all

theorem set_row_inv (s : State) (w x : Nat) (f : Row → Row) (r : Row)
    (h : (s.set w f).row x = some r) : ∃ q, s.row x = some q ∧ r = if x = w then f q else q := by
  by_cases e : x = w
  · simp only [State.set, e, ite_true, Option.map_eq_some_iff] at h
    obtain ⟨q, hq, rfl⟩ := h
    exact ⟨q, e ▸ hq, by simp [e]⟩
  · simp only [State.set, e, ite_false] at h
    exact ⟨r, h, by simp [e]⟩

/-- A row changed by an `f` that lowers no mark keeps every fact that names a row. -/
theorem kept (s : State) (w x : Nat) (f : Row → Row) (P : Row → Prop)
    (hf : ∀ r, P r → P (f r)) (h : ∃ r, s.row x = some r ∧ P r) :
    ∃ r, (s.set w f).row x = some r ∧ P r := by
  obtain ⟨r, hr, p⟩ := h
  refine ⟨_, set_row s w x f r hr, ?_⟩
  split
  · exact hf r p
  · exact p

theorem kept_claims (s : State) (w : Nat) (f : Row → Row) (hf : ∀ r, (f r).claimed = r.claimed)
    (hc : ∀ x c r, (x, c) ∈ s.claims → s.row x = some r → c < r.claimed) :
    ∀ x c r, (x, c) ∈ s.claims → (s.set w f).row x = some r → c < r.claimed := by
  intro x c r hx hr
  obtain ⟨q, hq, rfl⟩ := set_row_inv s w x f r hr
  have := hc x c q hx hq
  split
  · rw [hf]; exact this
  · exact this

theorem step_inv (pre : Nat → Nat) (s : State) (o : Step) (h : Inv pre s) :
    Inv pre (s.step pre o) := by
  obtain ⟨ho, hc, hm, hl, ha⟩ := h
  cases o with
  | first w ms ls =>
    simp only [State.step]
    split
    · rename_i e f
      refine ⟨?_, ?_, ?_, ?_, ?_⟩
      · intro p x hx
        simp only at hx
        split at hx
        · rename_i q
          obtain rfl : w = x := by simpa using hx
          exact ⟨q.symm, ⟨top w s.claims, cap ms, cap ls, 0⟩, by simp [State.add]⟩
        · obtain ⟨q, r, hr⟩ := ho p x hx
          exact ⟨q, r, add_row s w x _ r e hr⟩
      · intro x c r hx hr
        by_cases q : x = w
        · subst q
          obtain rfl : _ = r := by simpa [State.add] using hr
          exact lt_top _ _ _ hx
        · exact hc x c r hx (by simpa [State.add, q] using hr)
      · intro p c hx
        rcases List.mem_append.mp hx with hx | hx
        · obtain ⟨d, hd, q⟩ := List.mem_map.mp hx
          obtain ⟨rfl, rfl⟩ := Prod.mk.inj q
          exact ⟨w, ⟨top w s.claims, cap ms, cap ls, 0⟩, by simp, by simp [State.add], lt_cap _ _ hd⟩
        · obtain ⟨x, r, hx, hr, q⟩ := hm p c hx
          have : p ≠ pre w := by rintro rfl; simp [f] at hx
          exact ⟨x, r, by simp [this, hx], add_row s w x _ r e hr, q⟩
      · intro x c hx
        rcases List.mem_append.mp hx with hx | hx
        · obtain ⟨d, hd, q⟩ := List.mem_map.mp hx
          obtain ⟨rfl, rfl⟩ := Prod.mk.inj q
          exact ⟨⟨top w s.claims, cap ms, cap ls, 0⟩, by simp [State.add], lt_cap _ _ hd⟩
        · obtain ⟨r, hr, q⟩ := hl x c hx
          exact ⟨r, add_row s w x _ r e hr, q⟩
      · intro x c hx
        obtain ⟨r, hr, q⟩ := ha x c hx
        exact ⟨r, add_row s w x _ r e hr, q⟩
    · rename_i e f
      generalize (if ms = [] then ls else []) = ls
      refine ⟨?_, ?_, ?_, ?_, ?_⟩
      · intro p x hx
        obtain ⟨q, r, hr⟩ := ho p x hx
        exact ⟨q, r, add_row s w x _ r e hr⟩
      · intro x c r hx hr
        by_cases q : x = w
        · subst q
          obtain rfl : _ = r := by simpa [State.add] using hr
          exact lt_top _ _ _ hx
        · exact hc x c r hx (by simpa [State.add, q] using hr)
      · intro p c hx
        obtain ⟨x, r, hx, hr, q⟩ := hm p c hx
        exact ⟨x, r, hx, add_row s w x _ r e hr, q⟩
      · intro x c hx
        rcases List.mem_append.mp hx with hx | hx
        · obtain ⟨d, hd, q⟩ := List.mem_map.mp hx
          obtain ⟨rfl, rfl⟩ := Prod.mk.inj q
          exact ⟨⟨top w s.claims, 0, cap ls, 0⟩, by simp [State.add], lt_cap _ _ hd⟩
        · obtain ⟨r, hr, q⟩ := hl x c hx
          exact ⟨r, add_row s w x _ r e hr, q⟩
      · intro x c hx
        obtain ⟨r, hr, q⟩ := ha x c hx
        exact ⟨r, add_row s w x _ r e hr, q⟩
    · exact ⟨ho, hc, hm, hl, ha⟩
  | create w =>
    simp only [State.step]
    split
    · exact ⟨ho, hc, hm, hl, ha⟩
    · rename_i e
      refine ⟨?_, ?_, ?_, ?_, ?_⟩
      · intro p x hx
        obtain ⟨q, r, hr⟩ := ho p x hx
        exact ⟨q, r, add_row s w x _ r e hr⟩
      · intro x c r hx hr
        by_cases q : x = w
        · subst q
          obtain rfl : _ = r := by simpa [State.add] using hr
          exact lt_top _ _ _ hx
        · exact hc x c r hx (by simpa [State.add, q] using hr)
      · intro p c hx
        obtain ⟨x, r, hx, hr, q⟩ := hm p c hx
        exact ⟨x, r, hx, add_row s w x _ r e hr, q⟩
      · intro x c hx
        obtain ⟨r, hr, q⟩ := hl x c hx
        exact ⟨r, add_row s w x _ r e hr, q⟩
      · intro x c hx
        obtain ⟨r, hr, q⟩ := ha x c hx
        exact ⟨r, add_row s w x _ r e hr, q⟩
  | claim w c =>
    simp only [State.step]
    refine ⟨?_, ?_, ?_, ?_, ?_⟩
    · intro p x hx
      obtain ⟨q, r, hr⟩ := ho p x hx
      exact ⟨q, _, set_row s w x _ r hr⟩
    · intro x d r hx hr
      obtain ⟨q, hq, rfl⟩ := set_row_inv s w x _ r hr
      rcases List.mem_cons.mp hx with e | hx
      · obtain ⟨rfl, rfl⟩ := Prod.mk.inj e
        simp only [ite_true]
        omega
      · have := hc x d q hx hq
        split <;> (try simp only) <;> omega
    · intro p d hx
      obtain ⟨x, r, hx, hr, q⟩ := hm p d hx
      refine ⟨x, _, hx, set_row s w x _ r hr, ?_⟩
      split <;> (try simp only) <;> omega
    · intro x d hx
      exact kept s w x _ (fun r => d < r.amendable) (by intro _ h; exact h) (hl x d hx)
    · intro x d hx
      exact kept s w x _ (fun r => d < r.amendable ∧ r.bound ≤ d) (by intro _ h; exact h) (ha x d hx)
  | mint w c =>
    simp only [State.step]
    split
    · rename_i g
      refine ⟨?_, ?_, ?_, ?_, ?_⟩
      · intro p x hx
        obtain ⟨q, r, hr⟩ := ho p x hx
        exact ⟨q, _, set_row s w x _ r hr⟩
      · exact kept_claims s w _ (by intro _; rfl) hc
      · intro p d hx
        rcases List.mem_cons.mp hx with q | hx
        · obtain ⟨rfl, rfl⟩ := Prod.mk.inj q
          obtain ⟨_, r, hr⟩ := ho _ _ g
          refine ⟨w, _, g, set_row s w w _ r hr, ?_⟩
          simp only [ite_true]
          omega
        · obtain ⟨x, r, hx, hr, q⟩ := hm p d hx
          refine ⟨x, _, hx, set_row s w x _ r hr, ?_⟩
          split <;> (try simp only) <;> omega
      · intro x d hx
        exact kept s w x _ (fun r => d < r.amendable) (by intro _ h; exact h) (hl x d hx)
      · intro x d hx
        exact kept s w x _ (fun r => d < r.amendable ∧ r.bound ≤ d) (by intro _ h; exact h) (ha x d hx)
    · exact ⟨ho, hc, hm, hl, ha⟩
  | log w c =>
    simp only [State.step]
    split
    · exact ⟨ho, hc, hm, hl, ha⟩
    · rename_i r₀ e
      refine ⟨?_, ?_, ?_, ?_, ?_⟩
      · intro p x hx
        obtain ⟨q, r, hr⟩ := ho p x hx
        exact ⟨q, _, set_row s w x _ r hr⟩
      · exact kept_claims s w _ (by intro _; rfl) hc
      · intro p d hx
        obtain ⟨x, r, hx, hr, q⟩ := hm p d hx
        refine ⟨x, _, hx, set_row s w x _ r hr, ?_⟩
        split <;> (try simp only) <;> omega
      · intro x d hx
        rcases List.mem_cons.mp hx with q | hx
        · obtain ⟨rfl, rfl⟩ := Prod.mk.inj q
          refine ⟨_, set_row s x x _ r₀ e, ?_⟩
          simp only [ite_true]
          omega
        · exact kept s w x _ (fun r => d < r.amendable) (by intro _ h; simp only; omega) (hl x d hx)
      · intro x d hx
        exact kept s w x _ (fun r => d < r.amendable ∧ r.bound ≤ d)
          (by intro _ h; simp only; omega) (ha x d hx)
  | amend w c =>
    simp only [State.step]
    split
    · exact ⟨ho, hc, hm, hl, ha⟩
    · rename_i r₀ e
      split
      · rename_i g
        refine ⟨ho, hc, hm, hl, ?_⟩
        intro x d hx
        rcases List.mem_cons.mp hx with q | hx
        · obtain ⟨rfl, rfl⟩ := Prod.mk.inj q
          obtain ⟨r, hr, p⟩ := hl x d g.1
          have : r = r₀ := by simpa [e] using hr.symm
          subst this
          exact ⟨r, hr, p, g.2⟩
        · exact ha x d hx
      · exact ⟨ho, hc, hm, hl, ha⟩
  | retire w b =>
    simp only [State.step]
    refine ⟨?_, ?_, ?_, ?_, ?_⟩
    · intro p x hx
      obtain ⟨q, r, hr⟩ := ho p x hx
      exact ⟨q, _, set_row s w x _ r hr⟩
    · exact kept_claims s w _ (by intro _; rfl) hc
    · intro p d hx
      obtain ⟨x, r, hx, hr, q⟩ := hm p d hx
      refine ⟨x, _, hx, set_row s w x _ r hr, ?_⟩
      split <;> (try simp only) <;> omega
    · intro x d hx
      exact kept s w x _ (fun r => d < r.amendable) (by intro _ h; exact h) (hl x d hx)
    · intro x d hx
      obtain ⟨hx, g⟩ := List.mem_filter.mp hx
      have g : x = w → b ≤ d := of_decide_eq_true g
      obtain ⟨r, hr, p⟩ := ha x d hx
      refine ⟨_, set_row s w x _ r hr, ?_⟩
      split
      · rename_i q
        have := g q
        simp only
        omega
      · exact p
  | drop p q l a =>
    exact ⟨ho, fun x d r hx => hc x d r (List.mem_filter.mp hx).1,
      fun x d hx => hm x d (List.mem_filter.mp hx).1,
      fun x d hx => hl x d (List.mem_filter.mp hx).1,
      fun x d hx => ha x d (List.mem_filter.mp hx).1⟩

def State.run (pre : Nat → Nat) (s : State) (os : List Step) : State := os.foldl (State.step pre) s

theorem run_inv (pre : Nat → Nat) (os : List Step) (s : State) (h : Inv pre s) :
    Inv pre (s.run pre os) := by
  induction os generalizing s with
  | nil => exact h
  | cons o os ih => exact ih _ (step_inv pre s o h)

/-! ## The reads, and each behind its mark -/

/-- The claims of `signer`'s record `c`: a frame's digest names the writer and counter that signed
it, a moved record's its predecessor's. -/
def claimsOf (s : State) (signer c : Nat) : List Dot := s.claims.filter (· = (signer, c))

/-- What `w`'s push reads for a frame `signer` signed: a moved record's always, its own at a counter
below the mark. -/
def claimsRead (s : State) (w signer c : Nat) (r : Row) : List Dot :=
  if signer = w ∧ r.claimed ≤ c then [] else claimsOf s signer c

/-- The ids filed under prefix `p` from `lo` up: what the overlap check of a run reads from. -/
def mintsFrom (s : State) (p lo : Nat) : List Dot :=
  s.mints.filter fun d => decide (d.1 = p ∧ lo ≤ d.2)

/-- What `w`'s push reads for a run from `lo` under prefix `p`: nothing at or past the mark where
`w`'s own row holds `p`. A writer's first push has no row to read a mark on, and reads; so does a
writer whose row holds no prefix, for the ids a moved record brings under a prefix it shares. -/
def mintsRead (s : State) (w p lo : Nat) (r : Row) : List Dot :=
  if s.owner p = some w ∧ r.minted ≤ lo then [] else mintsFrom s p lo

def amendsOf (s : State) (w : Nat) : List Dot := s.amends.filter fun d => decide (d.1 = w)

def amendsRead (s : State) (w : Nat) (r : Row) : List Dot :=
  if r.amendable ≤ r.bound then [] else amendsOf s w

theorem skip_claims (pre : Nat → Nat) (os : List Step) (w signer c : Nat) (r : Row)
    (hr : (empty.run pre os).row w = some r) :
    claimsRead (empty.run pre os) w signer c r = claimsOf (empty.run pre os) signer c := by
  have h := run_inv pre os empty (empty_inv pre)
  unfold claimsRead
  split
  · rename_i g
    obtain ⟨rfl, g⟩ := g
    refine (List.filter_eq_nil_iff.mpr ?_).symm
    intro d hd q
    have q : d = (signer, c) := by simpa using q
    subst q
    have := h.claims _ _ r hd hr
    omega
  · rfl

theorem skip_mints (pre : Nat → Nat) (os : List Step) (w p lo : Nat) (r : Row)
    (hr : (empty.run pre os).row w = some r) :
    mintsRead (empty.run pre os) w p lo r = mintsFrom (empty.run pre os) p lo := by
  have h := run_inv pre os empty (empty_inv pre)
  unfold mintsRead
  split
  · rename_i g
    obtain ⟨hp, g⟩ := g
    refine (List.filter_eq_nil_iff.mpr ?_).symm
    rintro ⟨x, d⟩ hd q
    obtain ⟨rfl, q⟩ : x = p ∧ lo ≤ d := by simpa using q
    obtain ⟨w', r', hw, hr', p⟩ := h.mints _ _ hd
    obtain rfl : w = w' := by simpa [hp] using hw
    obtain rfl : r = r' := by simpa [hr] using hr'
    omega
  · rfl

theorem skip_amends (pre : Nat → Nat) (os : List Step) (w : Nat) (r : Row)
    (hr : (empty.run pre os).row w = some r) :
    amendsRead (empty.run pre os) w r = amendsOf (empty.run pre os) w := by
  have h := run_inv pre os empty (empty_inv pre)
  unfold amendsRead
  split
  · refine (List.filter_eq_nil_iff.mpr ?_).symm
    rintro ⟨x, d⟩ hd q
    obtain rfl : x = w := by simpa using q
    obtain ⟨r', hr', p⟩ := h.amends _ _ hd
    have : r' = r := by simpa [hr] using hr'.symm
    subst this
    omega
  · rfl

/-! ## What each rule is for -/

/-- Created with its mark at nothing, a row skips a claim filed before it existed. -/
theorem unprimed_misses :
    let s := empty.step id (.claim 1 5)
    let bare : Row := ⟨0, 0, 0, 0⟩
    claimsRead s 1 1 5 bare = [] ∧ claimsOf s 1 5 = [(1, 5)] := by
  decide

/-- An id filed under writer 1's prefix by another's push that leaves writer 1's mark alone is
missed by writer 1's next push, which would then file the id twice. -/
theorem foreign_misses :
    let s := empty.step id (.first 1 [] [])
    let filed := { s with mints := (1, 7) :: s.mints }
    let row : Row := ⟨0, 0, 0, 0⟩
    mintsRead filed 1 1 7 row = [] ∧ mintsFrom filed 1 7 = [(1, 7)] := by
  decide

/-- The read gated on the prefix `w`'s name hashes to, not on the prefix its row holds. -/
def mintsReadNamed (pre : Nat → Nat) (s : State) (w p lo : Nat) (r : Row) : List Dot :=
  if p = pre w ∧ r.minted ≤ lo then [] else mintsFrom s p lo

/-- Writers 1 and 2 share prefix 0. Writer 2's row holds none and marks nothing, so gated on its
name's prefix a moved record's push would miss the id writer 1 filed; gated on what its row holds,
it finds it. -/
theorem shared_misses :
    let pre := fun _ : Nat => 0
    let s := empty.run pre [.first 1 [7] [], .first 2 [] []]
    s.row 2 = some ⟨0, 0, 0, 0⟩ ∧ mintsReadNamed pre s 2 0 7 ⟨0, 0, 0, 0⟩ = [] ∧
      mintsRead s 2 0 7 ⟨0, 0, 0, 0⟩ = [(0, 7)] := by
  decide

/-- A prefix's holder never changes. -/
theorem owner_kept (pre : Nat → Nat) (s : State) (o : Step) (p v : Nat)
    (h : s.owner p = some v) : (s.step pre o).owner p = some v := by
  cases o with
  | first w ms ls =>
    simp only [State.step]
    split
    · rename_i f
      have : p ≠ pre w := by rintro rfl; simp [f] at h
      simp [this, h]
    · exact h
    · exact h
  | create w => simp only [State.step]; split <;> exact h
  | claim w c => exact h
  | mint w c => simp only [State.step]; split <;> exact h
  | log w c => simp only [State.step]; split <;> exact h
  | amend w c =>
    simp only [State.step]
    split
    · exact h
    · split <;> exact h
  | retire w b => exact h
  | drop p q l a => exact h

/-- A second writer of a prefix files no id under it, by its first push or, whatever steps come
between, by any later one. -/
theorem shared_files_nothing (pre : Nat → Nat) (s : State) (v w : Nat) (hv : v ≠ w)
    (h : s.owner (pre w) = some v) (os : List Step) :
    (∀ ms ls, (s.step pre (.first w ms ls)).mints = s.mints) ∧
      ∀ c, (s.run pre os).step pre (.mint w c) = s.run pre os := by
  constructor
  · intro ms ls
    simp only [State.step, h]
    cases s.row w <;> rfl
  · intro c
    have k : (s.run pre os).owner (pre w) = some v := by
      induction os generalizing s with
      | nil => exact h
      | cons o os ih => exact ih _ (owner_kept pre s o _ v h)
    simp [State.step, k, hv]

/-- It is admitted all the same, and its record that inserts nothing logs and is marked. -/
theorem shared_admits :
    let pre := fun _ : Nat => 0
    let s := empty.run pre [.first 1 [7] [], .first 2 [] [0], .amend 2 0]
    (s.row 2).map (·.amendable) = some 1 ∧ amendsOf s 2 = [(2, 0)] ∧ s.owner 0 = some 1 := by
  decide

/-- A first push that files id 0 and creates its row with no mark is missed by the writer's second
push, which claims the id again; so is the amend of a record it logged. -/
theorem first_misses :
    let s := empty.step id (.first 1 [0] [0]) |>.step id (.amend 1 0)
    let bare : Row := ⟨0, 0, 0, 0⟩
    mintsRead s 1 1 0 bare = [] ∧ mintsFrom s 1 0 = [(1, 0)] ∧
      amendsRead s 1 bare = [] ∧ amendsOf s 1 = [(1, 0)] := by
  decide

/-- A reset clears `admissions.logged` with the log it counted. A mark cleared with it would skip an
amend the fold filed before. -/
theorem scrubbed_misses :
    let s := empty.run id [.first 1 [] [3], .amend 1 3,
      .drop (fun _ => true) (fun _ => true) (fun _ => false) (fun _ => true)]
    let scrubbed : Row := ⟨0, 0, 0, 0⟩
    amendsRead s 1 scrubbed = [] ∧ amendsOf s 1 = [(1, 3)] := by
  decide

end Embedded.Skipped
