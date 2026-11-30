/-!
# A held field born in the device's own push (`docs/spec/fields/log.yaml, Unlanded`)

One held field of one row, as the deployment holds it (`Field`): no row yet, a row the field never
started on, or a field started from the seed of its row's value (`docs/spec/fields/merge.yaml,
Born`: a pure function of the value, `seed`). A device record of the field carries the value whose
seed it was keyed on, the digest its pair names, and its ops (`Rec`). The push judges each record
in its transaction (`judge`, `Head.moved` in `packages/embedded/src/component/chunked/head.ts`):
the field's first state is the seed of that value, and its ops apply where it stands; otherwise
its ops are dropped and it runs at head (`Embedded/Admit.lean`, `moved_unrefused`). Between two of
the device's calls, outside writes move the row or start the field (`Outside`); inside one call
nothing does, for no other transaction reads a row the call inserted before it commits
(`docs/spec/fields/log.yaml, Born`), so a call is its records judged in turn (`call`).

The question this settles: which of a device's records of a field whose row it inserted may go
before any chunk answer of the field, keyed on the seed of the value it inserted. Those the call
carrying the insert carries after it: the deployment's first state is then the seed of the value
the insert stored, so each applies on the state it was keyed on (`born_applied`), and where the
deployment's run of the insert stored another value each runs at head, its ops never applied to a
value they were not keyed on (`born_moved`), as it would after waiting, the field holding records
an answer of that value re-seeds none of. A record the insert's call does not carry may meet a
plain write and another writer's start between the calls (`later_head`), where the answer it waits
for re-keys it onto the log and it applies (`later_rekeyed`): it waits as every record does. In
every case a record applies only on the state it was keyed on (`applied_keyed`).
-/

namespace Embedded.Burst

/-- What the deployment holds of the field: no row; a row the field never started on, holding
`row`; or the field started from the seed of `first`, standing at `s`. -/
inductive Field (V σ : Type) where
  | absent
  | unstarted (row : V)
  | started (first : V) (s : σ)
deriving DecidableEq, Repr

/-- A device record of the field: the value whose seed it was keyed on, and its ops. -/
structure Rec (V σ : Type) where
  key : V
  op : σ → σ

/-- How the push answers a record of the field: its ops applied where they were keyed; dropped,
run at head (`docs/spec/fields/merge.yaml, Head`); or refused, its row absent. -/
inductive Verdict where
  | applied
  | head
  | refused
deriving DecidableEq, Repr

/-- A write the device's calls do not carry: a plain write of the row, or another writer's record,
which starts the field from the row's value or logs past it. -/
inductive Outside (V σ : Type) where
  | plain (v : V)
  | other (op : σ → σ)

variable {V σ : Type} [DecidableEq V] (seed : V → σ)

/-- One record judged in the push's transaction. -/
def judge : Field V σ → Rec V σ → Field V σ × Verdict
  | .absent, _ => (.absent, .refused)
  | .unstarted row, r =>
    if r.key = row then (.started row (r.op (seed row)), .applied)
    else (.started row (seed row), .head)
  | .started first s, r =>
    if r.key = first then (.started first (r.op s), .applied) else (.started first s, .head)

/-- An outside write between two calls. A plain write of a started field moves the row alone,
which this field's records do not read. -/
def outside : Field V σ → Outside V σ → Field V σ
  | .unstarted _, .plain v => .unstarted v
  | .unstarted row, .other op => .started row (op (seed row))
  | .started first s, .other op => .started first (op s)
  | f, _ => f

/-- One call's records judged in turn, in one transaction. -/
def call : Field V σ → List (Rec V σ) → Field V σ × List Verdict
  | f, [] => (f, [])
  | f, r :: rs =>
    let q := judge seed f r
    let p := call q.1 rs
    (p.1, q.2 :: p.2)

/-- The ops of `rs` applied in turn from `s`. -/
def ops (rs : List (Rec V σ)) (s : σ) : σ := rs.foldl (fun s r => r.op s) s

/-- A record applies only on the state it was keyed on: the row's value unstarted, or the field
started from that value. -/
theorem applied_keyed (f : Field V σ) (r : Rec V σ) (h : (judge seed f r).2 = .applied) :
    f = .unstarted r.key ∨ ∃ s, f = .started r.key s := by
  cases f with
  | absent => simp [judge] at h
  | unstarted row =>
    by_cases hk : r.key = row
    · exact .inl (by rw [hk])
    · simp [judge, hk] at h
  | started first s =>
    by_cases hk : r.key = first
    · exact .inr ⟨s, by rw [hk]⟩
    · simp [judge, hk] at h

theorem started_applied (v : V) (rs : List (Rec V σ)) (h : ∀ r ∈ rs, r.key = v) :
    ∀ s, call seed (.started v s) rs = (.started v (ops rs s), rs.map fun _ => .applied) := by
  induction rs with
  | nil => intro s; rfl
  | cons r rs ih =>
    intro s
    have hr : r.key = v := h r (by simp)
    have hs := ih (fun r' hr' => h r' (by simp [hr']))
    simp [call, judge, hr, hs, ops]

/-- The records the insert's call carries after it, each keyed on the seed of the value the
device inserted, `v`: where the deployment's insert stored `v`, each applies on the field's first
state, the seed of `v`, and the field stands at their ops in turn on it. -/
theorem born_applied (v : V) (r : Rec V σ) (rs : List (Rec V σ)) (h : ∀ r' ∈ r :: rs, r'.key = v) :
    call seed (.unstarted v) (r :: rs) =
      (.started v (ops (r :: rs) (seed v)), (r :: rs).map fun _ => .applied) := by
  have hr : r.key = v := h r (by simp)
  have hs := started_applied seed v rs (fun r' hr' => h r' (by simp [hr'])) (r.op (seed v))
  simp [call, judge, hr, hs, ops]

theorem started_head (v w : V) (rs : List (Rec V σ)) (h : ∀ r ∈ rs, r.key = v) (hw : v ≠ w) :
    ∀ s, call seed (.started w s) rs = (.started w s, rs.map fun _ => .head) := by
  induction rs with
  | nil => intro s; rfl
  | cons r rs ih =>
    intro s
    have hr : r.key ≠ w := by rw [h r (by simp)]; exact hw
    have hs := ih (fun r' hr' => h r' (by simp [hr']))
    simp [call, judge, hr, hs]

/-- Where the deployment's run of the insert stored another value `w`, every record the call
carries runs at head, its ops dropped, and the field stands at the seed of `w`. -/
theorem born_moved (v w : V) (r : Rec V σ) (rs : List (Rec V σ)) (h : ∀ r' ∈ r :: rs, r'.key = v)
    (hw : v ≠ w) :
    call seed (.unstarted w) (r :: rs) = (.started w (seed w), (r :: rs).map fun _ => .head) := by
  have hr : r.key ≠ w := by rw [h r (by simp)]; exact hw
  have hs := started_head seed v w rs (fun r' hr' => h r' (by simp [hr'])) hw (seed w)
  simp [call, judge, hr, hs]

/-- The insert stored `1`; between its call and the next, a plain write moves the row to `2` and
another writer starts the field from it. -/
def moved : Field Nat Nat :=
  outside id (outside id (.unstarted 1) (.plain 2)) (.other (· + 10))

/-- A record keyed on the seed of `1` that the insert's call did not carry, sent with no answer,
runs at head. -/
theorem later_head : (judge id moved ⟨1, (· + 1)⟩).2 = .head := by decide

/-- The started answer it waits for names the field born from `2`; keyed again on it, the same ops
apply after the other writer's. -/
theorem later_rekeyed : judge id moved ⟨2, (· + 1)⟩ = (.started 2 13, .applied) := by decide

end Embedded.Burst
