/-!
# A minted id's one hosted row, checked by its key

The model of `docs/spec/fields/lineage.yaml, Filed` and `docs/spec/fields/ids.yaml, Prefix` for
the deployment's `mints` table. A minted id is a table, its writer's prefix and a counter (`Key`).
Its insert files one `mints` row beside the hosted id the insert took, which every later lookup
reads (`lookup`, `Lineage.mint`'s `unique()`), so the table must hold at most one row a key
(`Nodup`), and a row once filed stays for good (`docs/spec/sync/retention.yaml, Lineage`).

`Insertions.insert` reads the claimed key and refuses the claim when a row is there (`claim`).

- That read alone keeps one row a key (`claim_nodup`, `record_nodup`), whoever owns the prefix:
  an eight-byte prefix has no one owner across roots, and two writers admitted under one prefix
  claiming one key file it once (`shared_prefix`). A filed row reads the same after every later
  claim (`claim_lookup`), and the claimed key reads its own hosted id (`claim_reads`).
- A settled counter's ordinary push files nothing, whatever it claims (`settled_files_nothing`):
  its kept receipt answers it under the same seed and claim digest, `reclaimed` under the same
  seed and another digest (`sequenced/replicas.ts`), `taken` under another seed
  (`docs/spec/sync/reclaim.yaml, Taken`), and a dropped receipt `acked`. A resend of the claim a
  counter settled, under its seed, answers what the first run took, whatever ids the retry's run
  would take (`push_resend`). A `replayed` push's seed-only match is left out. A retired writer files nothing
  (`retired_files_nothing`).
- Two devices naming each other's new rows: before the other's insert files, the lookup reads what
  it read before (`docs/spec/storage/ids.md, Behind` binds an id naming no row), and after both
  file, in either order, each id reads its own row (`cross_resolves`).

A record's claims can be checked with one index range per maximal run of consecutive counters
it claims under one table and prefix (`claimRuns`, `Tight`), in place of one point read a claim:
`by_table_and_prefix_and_counter` orders a prefix's rows of one table by counter, so a run's range
holds exactly its claimed keys.

- Ranges covering every claim decide exactly as the per-claim reads, to the same state, with the
  claims filed in the record's order (`runs_exact`, from `record_admits` and `record_files`).
- A range reads only claimed keys (`runs_read_claimed`), so a concurrent commit of a key the
  record leaves unclaimed is no conflict of it, and at most one row a claim (`runs_read_le`):
  sparse claims take a range each, however far apart (`sparse_tight`). A record's runs, each
  emitted once and no two holding one key (`Apart`), read at most one row a claim in all
  (`runs_read_total`).
- E5's first trace: copy B's moved record claims `P:0` and `P:2`, and copy A, rotated to another
  writer under the same prefix, files `P:1` before B commits. B's ranges `[0,0]` and `[2,2]` hold
  A's key in neither, where one span `[0,2]` holds it, and B files both (`copies_range_files`).
  E5's third trace: a writer of another root under the same eight-byte prefix claims a filed key;
  its range reads that row and refuses (`shared_range_refused`). Equal counters across tables: B's
  `P:0` of another table than A's files (`copies_cross_table`).

A high-water counter on the prefix owner's admission row, refusing a counter at or below the
greatest claimed, cannot replace the read (`claimHigh`):

- Two clean copies share a writer and its prefix (`docs/spec/sync/reclaim.yaml, Copies`). The
  deployment refuses copy A's record 0, so `P:0` files nothing, and admits A's record 1, filing
  `P:1`. Copy B's record 0 inserting `P:0` is answered `taken`, and B rotates, its moved record
  keeping `P:0` (Rotate). That id names no row, and the read files it (`copies_exact_files`); the
  high-water refuses it (`copies_high_refused`).
- Enabled on a deployment whose `mints` rows predate it, a high-water that starts empty admits a
  key a row already holds and files it twice (`unprimed_duplicates`).

-/

namespace Embedded.Mints

/-- A minted id: its table, its writer's prefix and its counter. -/
structure Key where
  table : Nat
  pre : Nat
  counter : Nat
deriving DecidableEq

/-- The root and identity a writer was admitted under. -/
structure Owner where
  root : Nat
  identity : Nat
deriving DecidableEq

/-- A replay's claimed insert: the id its device minted and the hosted id the run took. -/
structure Claim where
  key : Key
  hosted : Nat
deriving DecidableEq

structure State where
  mints : List (Key × Nat)
  /-- `#owns`: whether some writer of this root and identity was admitted under the prefix. -/
  owns : Owner → Nat → Bool

/-- `Lineage.mint`: the hosted id of the first `mints` row of a key. -/
def lookup (s : State) (k : Key) : Option Nat :=
  (s.mints.find? (fun e => e.1 = k)).map (·.2)

def Nodup (s : State) : Prop := (s.mints.map (·.1)).Nodup

def filed (s : State) (x : Claim) : State :=
  { s with mints := s.mints ++ [(x.key, x.hosted)] }

/-- `Insertions.insert`'s check of one claim from a writer of root and identity `o`. -/
def claim (o : Owner) (s : State) (x : Claim) : Option State :=
  if s.owns o x.key.pre = true ∧ lookup s x.key = none then some (filed s x) else none

/-- A record's claims, in the order its run took them; any refusal refuses the record. -/
def record (o : Owner) : State → List Claim → Option State
  | s, [] => some s
  | s, x :: xs => (claim o s x).bind (record o · xs)

theorem claim_some {o : Owner} {s s' : State} {x : Claim} (h : claim o s x = some s') :
    s.owns o x.key.pre = true ∧ lookup s x.key = none ∧ s' = filed s x := by
  unfold claim at h
  split at h
  · rename_i hc
    exact ⟨hc.1, hc.2, (Option.some.inj h).symm⟩
  · exact absurd h (by simp)

theorem claim_eq {o : Owner} {s : State} {x : Claim} (ho : s.owns o x.key.pre = true)
    (hl : lookup s x.key = none) : claim o s x = some (filed s x) := by
  unfold claim
  split
  · rfl
  · rename_i hn; exact absurd ⟨ho, hl⟩ hn

theorem lookup_none {s : State} {k : Key} (h : lookup s k = none) : ∀ e ∈ s.mints, e.1 ≠ k := by
  intro e he heq
  unfold lookup at h
  rw [Option.map_eq_none_iff, List.find?_eq_none] at h
  exact h e he (by simp [heq])

theorem claim_nodup {o : Owner} {s s' : State} {x : Claim} (hn : Nodup s)
    (h : claim o s x = some s') : Nodup s' := by
  obtain ⟨_, hl, rfl⟩ := claim_some h
  have hf := lookup_none hl
  unfold Nodup at hn ⊢
  simp only [filed, List.map_append, List.map_cons, List.map_nil]
  rw [List.nodup_append]
  refine ⟨hn, by simp, ?_⟩
  intro a ha b hb
  simp only [List.mem_singleton] at hb
  subst hb
  obtain ⟨e, he, rfl⟩ := List.mem_map.mp ha
  exact hf e he

theorem record_nodup {o : Owner} :
    ∀ {s s' : State} {xs : List Claim}, Nodup s → record o s xs = some s' → Nodup s'
  | s, s', [], hn, h => by simp [record] at h; subst h; exact hn
  | s, s', x :: xs, hn, h => by
    simp only [record] at h
    cases hc : claim o s x with
    | none => simp [hc] at h
    | some t =>
      simp [hc] at h
      exact record_nodup (claim_nodup hn hc) h

theorem lookup_other {s : State} {x : Claim} {k : Key} (hk : x.key ≠ k) :
    lookup (filed s x) k = lookup s k := by
  unfold lookup filed
  cases hf : s.mints.find? (fun e => e.1 = k) <;> simp [List.find?_append, hf, hk]

/-- A filed row reads the same after a later claim. -/
theorem claim_lookup {o : Owner} {s s' : State} {x : Claim} {k : Key} {v : Nat}
    (h : claim o s x = some s') (hk : lookup s k = some v) : lookup s' k = some v := by
  obtain ⟨_, hl, rfl⟩ := claim_some h
  have hx : x.key ≠ k := fun he => by rw [he] at hl; rw [hl] at hk; exact absurd hk (by simp)
  rw [lookup_other hx, hk]

/-- The claimed key reads its own hosted id. -/
theorem claim_reads {o : Owner} {s s' : State} {x : Claim} (h : claim o s x = some s') :
    lookup s' x.key = some x.hosted := by
  obtain ⟨_, hl, rfl⟩ := claim_some h
  unfold lookup at hl
  rw [Option.map_eq_none_iff] at hl
  simp [lookup, filed, List.find?_append, hl]

/-- Two writers admitted under one prefix, each of its own root, claiming one key: the first
files it, the second is refused, and the table keeps one row of it. -/
theorem shared_prefix {oa ob : Owner} {s s' : State} {a b : Claim} (hn : Nodup s)
    (hk : a.key = b.key) (h : claim oa s a = some s') :
    claim ob s' b = none ∧ Nodup s' := by
  refine ⟨?_, claim_nodup hn h⟩
  unfold claim
  rw [← hk, claim_reads h]
  simp

/-- Two devices' records, each naming the other's new row. -/
theorem cross_resolves {oa ob : Owner} {s : State} {a b : Claim}
    (hpa : s.owns oa a.key.pre = true) (hpb : s.owns ob b.key.pre = true) (hk : a.key ≠ b.key)
    (ha : lookup s a.key = none) (hb : lookup s b.key = none) :
    (claim oa s a = some (filed s a) ∧ lookup (filed s a) b.key = lookup s b.key ∧
      claim ob (filed s a) b = some (filed (filed s a) b) ∧
      lookup (filed (filed s a) b) a.key = some a.hosted ∧
      lookup (filed (filed s a) b) b.key = some b.hosted) ∧
    (claim ob s b = some (filed s b) ∧ lookup (filed s b) a.key = lookup s a.key ∧
      claim oa (filed s b) a = some (filed (filed s b) a) ∧
      lookup (filed (filed s b) a) a.key = some a.hosted ∧
      lookup (filed (filed s b) a) b.key = some b.hosted) := by
  have ca := claim_eq hpa ha
  have cb := claim_eq hpb hb
  have cb' : claim ob (filed s a) b = some (filed (filed s a) b) :=
    claim_eq (by simpa [filed] using hpb) (by rw [lookup_other hk, hb])
  have ca' : claim oa (filed s b) a = some (filed (filed s b) a) :=
    claim_eq (by simpa [filed] using hpa) (by rw [lookup_other (Ne.symm hk), ha])
  exact ⟨⟨ca, lookup_other hk, cb', claim_lookup cb' (claim_reads ca), claim_reads cb'⟩,
    ⟨cb, lookup_other (Ne.symm hk), ca', claim_reads ca', claim_lookup ca' (claim_reads cb)⟩⟩

/-- A writer's admission: the last counter it settled, if any (`readyThrough`), whether it is
retired, and each settled counter's receipt while it is kept: the seed it ran under, the digest of
the claim it ran (`sequenced/claim.ts`, `claimDigest`, over the record's inputs and none of its
run's outputs), and the hosted ids it took (none for a refused record). -/
structure Writer where
  last : Option Nat
  retired : Bool
  receipts : Nat → Option (Nat × Nat × List Nat)

def next (w : Writer) : Nat := match w.last with | none => 0 | some l => l + 1

inductive Answer where
  | receipt (taken : List Nat)
  | reclaimed
  | taken
  | acked
  | refused
  | outOfOrder

/-- An ordinary push (not `replayed`) of counter `n` under seed `seed`, whose claim digests to `d`,
with claims `xs` (`docs/spec/mutations/admission.yaml, Resend, Counter`;
`docs/spec/sync/reclaim.yaml, Taken`). A settled counter files nothing: its kept receipt answers
it under the same seed and digest, `reclaimed` under the same seed and another digest, `taken`
under another seed, and a dropped receipt answers `acked`. A retired writer files nothing. The
next counter runs its claims, and a refused claim files a receipt alone. -/
def push (o : Owner) (w : Writer) (s : State) (n seed d : Nat) (xs : List Claim) :
    Writer × State × Answer :=
  if n < next w then
    match w.receipts n with
    | some (sd, dg, a) =>
      (w, s, if sd = seed then (if dg = d then .receipt a else .reclaimed) else .taken)
    | none => (w, s, .acked)
  else if w.retired = true then (w, s, .refused)
  else if n = next w then
    let taken := match record o s xs with | some _ => xs.map (·.hosted) | none => []
    ({ w with last := some n,
               receipts := fun m => if m = n then some (seed, d, taken) else w.receipts m },
      (record o s xs).getD s, .receipt taken)
  else (w, s, .outOfOrder)

/-- A settled counter's push files nothing, whatever it claims. -/
theorem settled_files_nothing {o : Owner} {w : Writer} {s : State} {n seed d : Nat}
    {xs : List Claim} (hlt : n < next w) : (push o w s n seed d xs).2.1 = s := by
  simp only [push, hlt, ite_true]
  cases w.receipts n with
  | none => rfl
  | some p => rfl

/-- A resend of the claim a counter settled, under its seed, answers what the first run took,
whatever hosted ids the retry's run would take (`ys`), and files nothing. -/
theorem push_resend {o : Owner} {w : Writer} {s : State} {n seed d : Nat} {xs ys : List Claim}
    (hge : ¬ n < next w) (hr : w.retired = false) (he : n = next w) :
    let r := push o w s n seed d xs
    push o r.1 r.2.1 n seed d ys = (r.1, r.2.1, r.2.2) := by
  subst he
  simp [push, hr, next]

/-- A retired writer's push files nothing. -/
theorem retired_files_nothing {o : Owner} {w : Writer} {s : State} {n seed d : Nat}
    {xs : List Claim} (hr : w.retired = true) : (push o w s n seed d xs).2.1 = s := by
  by_cases hlt : n < next w
  · exact settled_files_nothing hlt
  · simp [push, hlt, hr]

/-- The state a record's claims leave once all file. -/
def filedAll (s : State) (xs : List Claim) : State :=
  { s with mints := s.mints ++ xs.map (fun x => (x.key, x.hosted)) }

theorem lookup_filed_none {s : State} {x : Claim} {k : Key} :
    lookup (filed s x) k = none ↔ lookup s k = none ∧ x.key ≠ k := by
  unfold lookup filed
  cases hf : s.mints.find? (fun e => e.1 = k) <;> simp [List.find?_append, hf]

/-- What the per-claim check admits: claims of owned prefixes, no key twice in the record, none a
filed row holds, filed in order. -/
theorem record_admits {o : Owner} :
    ∀ {s s' : State} {xs : List Claim}, record o s xs = some s' →
      (∀ x ∈ xs, s.owns o x.key.pre = true) ∧ (xs.map (·.key)).Nodup ∧
        (∀ x ∈ xs, lookup s x.key = none) ∧ s' = filedAll s xs
  | s, s', [], h => by simp [record] at h; subst h; simp [filedAll]
  | s, s', x :: xs, h => by
    simp only [record] at h
    cases hc : claim o s x with
    | none => simp [hc] at h
    | some t =>
      simp [hc] at h
      obtain ⟨ho, hl, rfl⟩ := claim_some hc
      obtain ⟨hos, hnd, hls, rfl⟩ := record_admits h
      refine ⟨?_, ?_, ?_, ?_⟩
      · intro y hy
        simp only [List.mem_cons] at hy
        rcases hy with rfl | hy
        · exact ho
        · simpa [filed] using hos y hy
      · simp only [List.map_cons, List.nodup_cons]
        refine ⟨?_, hnd⟩
        intro hm
        obtain ⟨y, hy, hyk⟩ := List.mem_map.mp hm
        exact (lookup_filed_none.mp (hls y hy)).2 hyk.symm
      · intro y hy
        simp only [List.mem_cons] at hy
        rcases hy with rfl | hy
        · exact hl
        · exact (lookup_filed_none.mp (hls y hy)).1
      · simp [filedAll, filed, List.append_assoc]

/-- The converse: such claims file, in order. -/
theorem record_files {o : Owner} :
    ∀ {s : State} {xs : List Claim}, (∀ x ∈ xs, s.owns o x.key.pre = true) →
      (xs.map (·.key)).Nodup → (∀ x ∈ xs, lookup s x.key = none) →
      record o s xs = some (filedAll s xs)
  | s, [], _, _, _ => by simp [record, filedAll]
  | s, x :: xs, hos, hnd, hls => by
    simp only [List.map_cons, List.nodup_cons] at hnd
    have hc := claim_eq (hos x (by simp)) (hls x (by simp))
    simp only [record, hc, Option.bind_some]
    rw [record_files (fun y hy => by simpa [filed] using hos y (by simp [hy])) hnd.2]
    · simp [filedAll, filed, List.append_assoc]
    · intro y hy
      refine lookup_filed_none.mpr ⟨hls y (by simp [hy]), ?_⟩
      intro hk
      exact hnd.1 (List.mem_map.mpr ⟨y, hy, hk.symm⟩)

/-- One index range of `by_table_and_prefix_and_counter`: table `t`, prefix `p`, counters `lo`
through `hi`. -/
structure Run where
  t : Nat
  p : Nat
  lo : Nat
  hi : Nat
deriving DecidableEq

def Run.holds (r : Run) (k : Key) : Bool :=
  k.table = r.t && k.pre = r.p && r.lo ≤ k.counter && k.counter ≤ r.hi

/-- The rows a range reads. -/
def Run.rows (r : Run) (s : State) : List (Key × Nat) := s.mints.filter fun e => r.holds e.1

/-- The ranges of a record: each a maximal run of consecutive counters the record claims under
one table and prefix, so every key a range holds is a claimed key. -/
def Tight (rs : List Run) (xs : List Claim) : Prop :=
  ∀ r ∈ rs, ∀ k, r.holds k = true → k ∈ xs.map (·.key)

/-- The range check of a whole record: its claims' prefixes owned, no key claimed twice, and no
row a range reads holding a claimed key; then every claim files, in the record's order. -/
def claimRuns (o : Owner) (s : State) (rs : List Run) (xs : List Claim) : Option State :=
  if (∀ x ∈ xs, s.owns o x.key.pre = true) ∧ (xs.map (·.key)).Nodup ∧
      (∀ r ∈ rs, ∀ e ∈ r.rows s, e.1 ∉ xs.map (·.key)) then
    some (filedAll s xs)
  else none

/-- Ranges covering every claim decide exactly as the per-claim reads, to the same state. -/
theorem runs_exact {o : Owner} {s : State} {rs : List Run} {xs : List Claim}
    (hc : ∀ x ∈ xs, ∃ r ∈ rs, r.holds x.key = true) : claimRuns o s rs xs = record o s xs := by
  unfold claimRuns
  split
  · rename_i h
    obtain ⟨hos, hnd, hr⟩ := h
    refine (record_files hos hnd ?_).symm
    intro x hx
    cases hl : lookup s x.key with
    | none => rfl
    | some v =>
      exfalso
      unfold lookup at hl
      cases hf : s.mints.find? (fun e => e.1 = x.key) with
      | none => simp [hf] at hl
      | some e =>
        have he := List.mem_of_find?_eq_some hf
        have hek : e.1 = x.key := by simpa using List.find?_some hf
        obtain ⟨r, hrs, hrk⟩ := hc x hx
        exact hr r hrs e (List.mem_filter.mpr ⟨he, by rw [hek]; exact hrk⟩)
          (List.mem_map.mpr ⟨x, hx, hek.symm⟩)
  · rename_i h
    cases hrec : record o s xs with
    | none => rfl
    | some s' =>
      exfalso
      obtain ⟨hos, hnd, hls, _⟩ := record_admits hrec
      apply h
      refine ⟨hos, hnd, ?_⟩
      intro r _ e he hm
      obtain ⟨y, hy, hyk⟩ := List.mem_map.mp hm
      exact lookup_none (hls y hy) e (List.mem_filter.mp he).1 hyk.symm

/-- A tight range reads only claimed keys: its read set, which a concurrent commit conflicts
with, holds no key the record leaves unclaimed. -/
theorem runs_read_claimed {s : State} {rs : List Run} {xs : List Claim} (ht : Tight rs xs) :
    ∀ r ∈ rs, ∀ e ∈ r.rows s, e.1 ∈ xs.map (·.key) :=
  fun r hr e he => ht r hr e.1 (List.mem_filter.mp he).2

/-- A tight range reads at most one row a claim. -/
theorem runs_read_le {s : State} {rs : List Run} {xs : List Claim} (hn : Nodup s)
    (ht : Tight rs xs) {r : Run} (hr : r ∈ rs) : (r.rows s).length ≤ xs.length := by
  have hnd : ((r.rows s).map (·.1)).Nodup :=
    (List.filter_sublist.map _).nodup hn
  have hsub : (r.rows s).map (·.1) ⊆ xs.map (·.key) := by
    intro k hk
    obtain ⟨e, he, rfl⟩ := List.mem_map.mp hk
    exact runs_read_claimed ht r hr e he
  have := hnd.length_le_of_subset hsub
  simpa using this

/-- E5's first trace: copy B's moved record claims `P:0` and `P:2` of table 1, and copy A, rotated
to another writer under the same prefix, files `P:1` before B commits. B's ranges are `[0,0]` and
`[2,2]`, which hold A's key in neither, so A's commit is no conflict of B's, and B files both;
one span `[0,2]` holds it. -/
def copiedRanged : State := ⟨[(⟨1, 7, 1⟩, 21)], fun _ _ => true⟩

def copiedRuns : List Run := [⟨1, 7, 0, 0⟩, ⟨1, 7, 2, 2⟩]

def copiedClaims : List Claim := [⟨⟨1, 7, 0⟩, 30⟩, ⟨⟨1, 7, 2⟩, 31⟩]

theorem copies_range_files :
    (∀ r ∈ copiedRuns, r.holds ⟨1, 7, 1⟩ = false) ∧ Run.holds ⟨1, 7, 0, 2⟩ ⟨1, 7, 1⟩ = true ∧
      claimRuns ⟨0, 0⟩ copiedRanged copiedRuns copiedClaims =
        some (filedAll copiedRanged copiedClaims) := by
  refine ⟨by decide, by decide, ?_⟩
  unfold claimRuns
  split
  · rfl
  · rename_i hn; exact absurd (by decide) hn

/-- Sparse claims, `P:0` and `P:2^40`, take one range each, which holds its claimed key alone. -/
theorem sparse_tight :
    Tight [⟨1, 7, 0, 0⟩, ⟨1, 7, 2^40, 2^40⟩] [⟨⟨1, 7, 0⟩, 30⟩, ⟨⟨1, 7, 2^40⟩, 31⟩] := by
  intro r hr k hk
  obtain ⟨table, pre, counter⟩ := k
  simp only [List.mem_cons, List.not_mem_nil, or_false] at hr
  rcases hr with rfl | rfl <;>
  · simp only [Run.holds, Bool.and_eq_true, decide_eq_true_eq] at hk
    obtain ⟨⟨⟨h1, h2⟩, h3⟩, h4⟩ := hk
    subst h1 h2
    have : counter = _ := Nat.le_antisymm h4 h3
    subst this
    simp

/-- Ranges no two of which hold one key: the runs of a record, each emitted once. -/
def Apart (rs : List Run) : Prop := rs.Pairwise fun a b => ∀ k, a.holds k = true → b.holds k = false

theorem rows_keys_nodup {s : State} (hn : Nodup s) (r : Run) : ((r.rows s).map (·.1)).Nodup :=
  (List.filter_sublist.map _).nodup hn

theorem runs_keys_nodup {s : State} (hn : Nodup s) :
    ∀ {rs : List Run}, Apart rs → ((rs.flatMap (·.rows s)).map (·.1)).Nodup
  | [], _ => by simp
  | r :: rs, ha => by
    unfold Apart at ha
    rw [List.pairwise_cons] at ha
    simp only [List.flatMap_cons, List.map_append]
    rw [List.nodup_append]
    refine ⟨rows_keys_nodup hn r, runs_keys_nodup hn ha.2, ?_⟩
    intro a ha' b hb heq
    subst heq
    obtain ⟨e, he, rfl⟩ := List.mem_map.mp ha'
    obtain ⟨f, hf, hfe⟩ := List.mem_map.mp hb
    obtain ⟨q, hq, hfq⟩ := List.mem_flatMap.mp hf
    have h1 := (List.mem_filter.mp he).2
    have h2 := (List.mem_filter.mp hfq).2
    rw [hfe] at h2
    rw [ha.1 q hq e.1 h1] at h2
    exact absurd h2 (by simp)

/-- A record's tight runs, each emitted once, read at most one row a claim in all. -/
theorem runs_read_total {s : State} {rs : List Run} {xs : List Claim} (hn : Nodup s)
    (ht : Tight rs xs) (ha : Apart rs) : (rs.flatMap (·.rows s)).length ≤ xs.length := by
  have hsub : (rs.flatMap (·.rows s)).map (·.1) ⊆ xs.map (·.key) := by
    intro k hk
    obtain ⟨e, he, rfl⟩ := List.mem_map.mp hk
    obtain ⟨r, hr, her⟩ := List.mem_flatMap.mp he
    exact runs_read_claimed ht r hr e her
  simpa using (runs_keys_nodup hn ha).length_le_of_subset hsub

/-- Equal counters across tables: copy A filed `P:0` of table 1, and copy B's moved record
claims `P:0` of table 2, which names no row; its range misses A's row and it files. -/
theorem copies_cross_table :
    claimRuns ⟨0, 0⟩ ⟨[(⟨1, 7, 0⟩, 21)], fun _ _ => true⟩ [⟨2, 7, 0, 0⟩] [⟨⟨2, 7, 0⟩, 30⟩] =
      some (filedAll ⟨[(⟨1, 7, 0⟩, 21)], fun _ _ => true⟩ [⟨⟨2, 7, 0⟩, 30⟩]) := by
  unfold claimRuns
  split
  · rfl
  · rename_i hn; exact absurd (by decide) hn

/-- E5's third trace: a writer of another root under the same eight-byte prefix claims a filed
key; its range reads that row and refuses. -/
theorem shared_range_refused :
    claimRuns ⟨1, 0⟩ ⟨[(⟨1, 7, 4⟩, 40)], fun _ _ => true⟩ [⟨1, 7, 4, 5⟩]
      [⟨⟨1, 7, 4⟩, 50⟩, ⟨⟨1, 7, 5⟩, 51⟩] = none := by
  unfold claimRuns
  split
  · rename_i hc; exact absurd hc (by decide)
  · rfl

/-- The high-water check: a claim must name a counter above the greatest its prefix filed. -/
def claimHigh (o : Owner) (high : Nat → Option Nat) (s : State) (x : Claim) :
    Option ((Nat → Option Nat) × State) :=
  let above := match high x.key.pre with | none => true | some m => decide (m < x.key.counter)
  if s.owns o x.key.pre = true ∧ above = true then
    some ((fun q => if q = x.key.pre then some x.key.counter else high q), filed s x)
  else none

/-- Copies A and B of one store share prefix 7. A's record 0 was refused, so `P:0` names no row;
A's record 1 filed `P:1`. -/
def copied : State := ⟨[(⟨0, 7, 1⟩, 21)], fun _ _ => true⟩

/-- B's moved record keeps `P:0`, which names no row: the read files it. -/
theorem copies_exact_files : ∃ s', claim ⟨0, 0⟩ copied ⟨⟨1, 7, 0⟩, 30⟩ = some s' := by
  exact ⟨_, rfl⟩

/-- The high-water A's `P:1` left refuses it. -/
theorem copies_high_refused :
    claimHigh ⟨0, 0⟩ (fun q => if q = 7 then some 1 else none) copied ⟨⟨1, 7, 0⟩, 30⟩ = none := by
  decide

/-- A high-water enabled without a backfill over existing rows admits a filed key again. -/
theorem unprimed_duplicates :
    ∃ h u, claimHigh ⟨0, 0⟩ (fun _ => none) copied ⟨⟨0, 7, 1⟩, 22⟩ = some (h, u) ∧ ¬ Nodup u := by
  refine ⟨_, _, rfl, ?_⟩
  simp [Nodup, filed, copied]

end Embedded.Mints
