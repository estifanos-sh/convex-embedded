/-!
# The vector search's first pass

What `docs/spec/search/vector.yaml`, Bound asks of the codes a vector index keeps: that the first
pass prunes only rows Exact would never answer.

A row's vector and the query are the normalized `f32` vectors Score reads, here exact rationals,
since every `f32` is one: the codes are made from the very vector the exact phase scores, which
it computes again from the row's `float64` array by the same narrowing and normalization. Three
facts make the pass sound:

- `centred`: over any centre `m` the cosine is `q · m + m · (v − m) + (q − m) · (v − m)`, so a
  code need only hold the vectors less the centre, which spend no scale on a direction every row
  shares;
- `quantized`: the centred product lies within the row's largest code error times the centred
  query's 1-norm plus the query's largest code error times the row's dequantized 1-norm of the
  scaled integer dot product of the codes (Hölder, term by term), whatever the codes are;
- `summed`: added `n` exact products in a rounding of unit `u` with `2 n u ≤ 1` errs by at most
  `2 n u` times their absolute sum, so widening by that encloses the computed sum;
- `pruned`: given bounds `l ≤ s ≤ u` on each row's computed score, a row whose upper bound is below
  a value at least `k` lower bounds reach has `k` rows with a strictly greater score, so the order's
  id tiebreak never reaches it and it is not among the first `k`.

`enclosed` composes the three from the codes to a row's `f32` bounds, with the products' absolute
sum bounded from the codes alone (`total_products`), and `decided` from every row's codes to the
prune decision. A rounding (`Round`) is a monotone function with a relative error bound on its
normal range. The groups that hold the codes stay dense through a row entering, leaving and
moving between groups (`entered`, `left`, `moved`).
-/

namespace Embedded.Vector

/-- The absolute value of a rational. -/
def abs (x : Rat) : Rat := if 0 ≤ x then x else -x

theorem abs_nonneg (x : Rat) : 0 ≤ abs x := by
  unfold abs; split <;> grind

theorem le_abs (x : Rat) : x ≤ abs x := by
  unfold abs; split <;> grind

theorem neg_le_abs (x : Rat) : -x ≤ abs x := by
  unfold abs; split <;> grind

theorem abs_le {x m : Rat} (h1 : x ≤ m) (h2 : -x ≤ m) : abs x ≤ m := by
  unfold abs; split <;> grind

theorem abs_add (a b : Rat) : abs (a + b) ≤ abs a + abs b := by
  have := le_abs a; have := le_abs b; have := neg_le_abs a; have := neg_le_abs b
  exact abs_le (by grind) (by grind)

/-- `|a b| ≤ |a| m` once `|b| ≤ m`. -/
theorem abs_mul_le (a b m : Rat) (hb : abs b ≤ m) : abs (a * b) ≤ abs a * m := by
  have hb1 : b ≤ m := Rat.le_trans (le_abs b) hb
  have hb2 : -b ≤ m := Rat.le_trans (neg_le_abs b) hb
  apply abs_le
  · by_cases ha : 0 ≤ a
    · have h1 : a * b ≤ a * m := Rat.mul_le_mul_of_nonneg_left hb1 ha
      have : abs a = a := by unfold abs; simp [ha]
      grind
    · have ha' : 0 ≤ -a := by grind
      have h2 : (-a) * (-b) ≤ (-a) * m := Rat.mul_le_mul_of_nonneg_left hb2 ha'
      have : abs a = -a := by unfold abs; simp [ha]
      grind
  · by_cases ha : 0 ≤ a
    · have h2 : a * (-b) ≤ a * m := Rat.mul_le_mul_of_nonneg_left hb2 ha
      have : abs a = a := by unfold abs; simp [ha]
      grind
    · have ha' : 0 ≤ -a := by grind
      have h1 : (-a) * b ≤ (-a) * m := Rat.mul_le_mul_of_nonneg_left hb1 ha'
      have : abs a = -a := by unfold abs; simp [ha]
      grind

/-- One coordinate: the query's normalized value and its code, the index's centre, the row's
normalized value and its code; the codes are of the values less the centre. -/
structure Term where
  q : Rat
  m : Rat
  cq : Rat
  v : Rat
  cv : Rat

/-- The exact cosine of the normalized vectors. -/
def dot : List Term → Rat
  | [] => 0
  | t :: ts => t.q * t.v + dot ts

/-- The exact product of the centred vectors. -/
def cdot : List Term → Rat
  | [] => 0
  | t :: ts => (t.q - t.m) * (t.v - t.m) + cdot ts

/-- The query's product with the centre, summed beside the codes. -/
def base : List Term → Rat
  | [] => 0
  | t :: ts => t.q * t.m + base ts

/-- The centre's product with the centred row, kept with the row. -/
def own : List Term → Rat
  | [] => 0
  | t :: ts => t.m * (t.v - t.m) + own ts

/-- The codes' integer dot product. -/
def codes : List Term → Rat
  | [] => 0
  | t :: ts => t.cq * t.cv + codes ts

/-- The centred query's 1-norm. -/
def spread : List Term → Rat
  | [] => 0
  | t :: ts => abs (t.q - t.m) + spread ts

/-- The query's 1-norm. -/
def query : List Term → Rat
  | [] => 0
  | t :: ts => abs t.q + query ts

/-- The query's and the centre's absolute products, summed. -/
def across : List Term → Rat
  | [] => 0
  | t :: ts => abs t.q * abs t.m + across ts

/-- The row code's 1-norm, which the row's scale makes its dequantized 1-norm. -/
def coded : List Term → Rat
  | [] => 0
  | t :: ts => abs t.cv + coded ts

/-- search/vector.yaml, Centre: the cosine splits over any centre into the query's product with
it, its product with the centred row and the centred vectors' product. -/
theorem centred (ts : List Term) : dot ts = base ts + own ts + cdot ts := by
  induction ts with
  | nil => simp only [dot, base, own, cdot]; grind
  | cons t ts ih => simp only [dot, base, own, cdot]; rw [ih]; grind

/-- search/vector.yaml, Bound: the centred vectors' exact product lies within the codes' bound of
their scaled dot product, for any codes, any scales and the largest errors they leave. -/
theorem quantized (ts : List Term) (sq sv mq mv : Rat) (hsv : 0 ≤ sv)
    (hq : ∀ t ∈ ts, abs (t.q - t.m - sq * t.cq) ≤ mq)
    (hv : ∀ t ∈ ts, abs (t.v - t.m - sv * t.cv) ≤ mv) :
    abs (cdot ts - sq * sv * codes ts) ≤ mv * spread ts + mq * (sv * coded ts) := by
  induction ts with
  | nil => simp only [cdot, codes, spread, coded]; exact abs_le (by grind) (by grind)
  | cons t ts ih =>
    have ih := ih (fun x hx => hq x (by simp [hx])) (fun x hx => hv x (by simp [hx]))
    have h1 := abs_mul_le (t.q - t.m) (t.v - t.m - sv * t.cv) mv (hv t (by simp))
    have hsv' : abs sv = sv := by unfold abs; simp [hsv]
    have h2 := abs_mul_le sv (t.q - t.m - sq * t.cq) mq (hq t (by simp))
    rw [hsv'] at h2
    have h3 := abs_mul_le t.cv (sv * (t.q - t.m - sq * t.cq)) (sv * mq) h2
    have hsplit : cdot (t :: ts) - sq * sv * codes (t :: ts)
        = (t.q - t.m) * (t.v - t.m - sv * t.cv) + t.cv * (sv * (t.q - t.m - sq * t.cq))
          + (cdot ts - sq * sv * codes ts) := by
      simp only [cdot, codes]; grind
    rw [hsplit]
    have ha := abs_add ((t.q - t.m) * (t.v - t.m - sv * t.cv) + t.cv * (sv * (t.q - t.m - sq * t.cq)))
      (cdot ts - sq * sv * codes ts)
    have hb := abs_add ((t.q - t.m) * (t.v - t.m - sv * t.cv)) (t.cv * (sv * (t.q - t.m - sq * t.cq)))
    have hr : mv * spread (t :: ts) + mq * (sv * coded (t :: ts))
        = abs (t.q - t.m) * mv + abs t.cv * (sv * mq) + (mv * spread ts + mq * (sv * coded ts)) := by
      simp only [spread, coded]; grind
    rw [hr]
    grind

/-- A rounding: monotone everywhere, and within `u` of its result relative to that result on the
values it rounds without underflow or overflow (`ranged`), as round-to-nearest in binary floating
point is on its normal range. The store's `f64` sums of exact `f32` products stay there: each
partial sum is zero or a multiple of `2^-298` below `2^268`. -/
structure Round where
  rnd : Rat → Rat
  u : Rat
  ranged : Rat → Prop
  nonneg : 0 ≤ u
  near : ∀ x, ranged x → abs (rnd x - x) ≤ u * abs (rnd x)
  mono : ∀ x y, x ≤ y → rnd x ≤ rnd y

/-- Every sum the summation rounds lies in the rounding's range. -/
def Ranged (r : Round) : Rat → List Rat → Prop
  | _, [] => True
  | acc, p :: ps => r.ranged (acc + p) ∧ Ranged r (r.rnd (acc + p)) ps

/-- The exact sum. -/
def sum : List Rat → Rat
  | [] => 0
  | p :: ps => p + sum ps

/-- The sum of the absolute values. -/
def total : List Rat → Rat
  | [] => 0
  | p :: ps => abs p + total ps

/-- The sum in index order, each partial sum rounded. -/
def added (r : Round) : Rat → List Rat → Rat
  | acc, [] => acc
  | acc, p :: ps => added r (r.rnd (acc + p)) ps

theorem total_nonneg (ps : List Rat) : 0 ≤ total ps := by
  induction ps with
  | nil => simp [total]
  | cons p ps ih => simp only [total]; have := abs_nonneg p; grind

theorem nonpos_of_mul {x c : Rat} (hc : 0 < c) (h : x * c ≤ 0) : x ≤ 0 := by
  by_cases hx : x ≤ 0
  · exact hx
  · have : 0 < x * c := Rat.mul_pos (by grind) hc
    grind

theorem added_from (r : Round) (P : Rat) (hP : 0 ≤ P) :
    ∀ (ps : List Rat) (acc t : Rat) (k : Nat),
      Ranged r acc ps →
      abs (acc - t) ≤ 2 * k * r.u * P →
      abs t + total ps ≤ P →
      2 * (k + ps.length) * r.u ≤ 1 →
      abs (added r acc ps - (t + sum ps)) ≤ 2 * (k + ps.length) * r.u * P := by
  intro ps
  induction ps with
  | nil =>
    intro acc t k _ h _ _
    simp only [added, sum, List.length_nil]
    have e1 : t + 0 = t := by grind
    have e2 : ((k : Rat) + ((0 : Nat) : Rat)) = k := by simp; grind
    rw [e1, e2]; exact h
  | cons p ps ih =>
    intro acc t k hr h htot hlen
    simp only [Ranged] at hr
    simp only [added, sum, List.length_cons]
    have hlen' : 2 * ((k + 1 : Nat) + ps.length) * r.u ≤ 1 := by
      have : ((k + 1 : Nat) : Rat) + ps.length = (k : Rat) + (ps.length + 1 : Nat) := by
        push_cast; grind
      rw [this]; exact hlen
    have htot' : abs (t + p) + total ps ≤ P := by
      have := abs_add t p; simp only [total] at htot; grind
    -- one step: the error after rounding `acc + p`
    let a := r.rnd (acc + p)
    let E := abs (a - (t + p))
    have hnear := r.near (acc + p) hr.1
    have hsplit : a - (t + p) = (r.rnd (acc + p) - (acc + p)) + (acc - t) := by grind
    have hE : E ≤ abs (r.rnd (acc + p) - (acc + p)) + abs (acc - t) := by
      show abs (a - (t + p)) ≤ _; rw [hsplit]; exact abs_add _ _
    have hta : abs a ≤ abs (t + p) + E := by
      have h1 := abs_add (t + p) (a - (t + p))
      have : t + p + (a - (t + p)) = a := by grind
      rw [this] at h1; exact h1
    have htp : abs (t + p) ≤ P := by have := abs_nonneg (0 : Rat); have := total_nonneg ps; grind
    have hua : r.u * abs a ≤ r.u * (P + E) :=
      Rat.mul_le_mul_of_nonneg_left (by grind) r.nonneg
    have hstep : 2 * (k + 1 : Nat) * r.u ≤ 1 := by
      have h0 : (0 : Rat) ≤ 2 * (ps.length : Rat) * r.u :=
        Rat.mul_nonneg (by have : (0 : Rat) ≤ (ps.length : Rat) := Rat.natCast_nonneg; grind) r.nonneg
      grind
    have hw : 2 * ((k + 1 : Nat) : Rat) * r.u * (r.u * P) ≤ 1 * (r.u * P) :=
      Rat.mul_le_mul_of_nonneg_right hstep (Rat.mul_nonneg r.nonneg hP)
    have hc : (0 : Rat) < 1 - r.u := by
      have : (0 : Rat) ≤ (k : Rat) := Rat.natCast_nonneg
      have : (0 : Rat) ≤ (k : Rat) * r.u := Rat.mul_nonneg this r.nonneg
      push_cast at hstep; grind
    have hnew : abs (a - (t + p)) ≤ 2 * ((k + 1 : Nat) : Rat) * r.u * P := by
      have key : (E - 2 * ((k + 1 : Nat) : Rat) * r.u * P) * (1 - r.u) ≤ 0 := by
        push_cast at hw ⊢; grind
      have := nonpos_of_mul hc key
      show E ≤ _; grind
    have := ih a (t + p) (k + 1) hr.2 hnew htot' hlen'
    have e1 : t + (p + sum ps) = t + p + sum ps := by grind
    rw [e1]
    have e2 : ((k + 1 : Nat) : Rat) + ps.length = (k : Rat) + (ps.length + 1 : Nat) := by
      push_cast; grind
    rw [e2] at this; exact this

/-- search/vector.yaml, Bound: `n` exact products summed in index order in a rounding of unit `u`,
`2 n u ≤ 1`, err by at most `2 n u` times their absolute sum. -/
theorem summed (r : Round) (ps : List Rat) (P : Rat) (hr : Ranged r 0 ps)
    (hP : total ps ≤ P) (hn : 2 * ps.length * r.u ≤ 1) :
    abs (added r 0 ps - sum ps) ≤ 2 * ps.length * r.u * P := by
  have hP0 : 0 ≤ P := Rat.le_trans (total_nonneg ps) hP
  have h0 : ((0 : Nat) : Rat) + ps.length = ps.length := by simp; grind
  have := added_from r P hP0 ps 0 0 0 hr (by simp [abs]; grind) (by simp [abs]; grind)
    (by rw [h0]; exact hn)
  rw [h0] at this
  have e : (0 : Rat) + sum ps = sum ps := by grind
  rw [e] at this; exact this

/-- A row's number, its computed score and its bounds. -/
structure Row where
  number : Nat
  l : Rat
  s : Rat
  u : Rat

theorem filter_length_le {α} (p q : α → Bool) (xs : List α) (h : ∀ x ∈ xs, p x → q x) :
    (xs.filter p).length ≤ (xs.filter q).length := by
  induction xs with
  | nil => simp
  | cons x xs ih =>
    have ih := ih (fun y hy => h y (by simp [hy]))
    by_cases hp : p x
    · have hq := h x (by simp) hp
      simp [hp, hq]; exact ih
    · by_cases hq : q x
      · simp [hp, hq]; omega
      · simp [hp, hq]; exact ih

/-- search/vector.yaml, Bound: among rows taken once by number, a row whose upper bound is below a
value `k` lower bounds reach has `k` distinct rows scoring strictly above it, so Order places it
after them whatever the ids, and Exact's first `k` never hold it. -/
theorem pruned (rows : List Row) (j : Row) (τ : Rat) (k : Nat)
    (hd : (rows.map Row.number).Nodup)
    (hb : ∀ i ∈ rows, i.l ≤ i.s) (hj : j.s ≤ j.u)
    (hk : k ≤ (rows.filter (fun i => decide (τ ≤ i.l))).length)
    (hout : j.u < τ) :
    k ≤ (rows.filter (fun i => decide (j.s < i.s))).length ∧
      ((rows.filter (fun i => decide (j.s < i.s))).map Row.number).Nodup := by
  constructor
  · have := filter_length_le (fun i => decide (τ ≤ i.l)) (fun i => decide (j.s < i.s)) rows
      (fun i hi hp => by have := hb i hi; simp at hp ⊢; grind)
    omega
  · exact List.Nodup.sublist (List.Sublist.map _ List.filter_sublist) hd

/-- The products the exact pass sums. -/
def products (ts : List Term) : List Rat := ts.map (fun t => t.q * t.v)

theorem sum_products (ts : List Term) : sum (products ts) = dot ts := by
  induction ts with
  | nil => simp [products, sum, dot]
  | cons t ts ih => simp only [products, List.map_cons, sum, dot] at *; rw [ih]

/-- The products' absolute sum, from the codes alone: the query's and the centre's absolute
products, plus the query's largest absolute element times the row's dequantized 1-norm, plus the
row's error times the query's 1-norm. -/
theorem total_products (ts : List Term) (sv mv qmax : Rat) (hsv : 0 ≤ sv)
    (hmax : ∀ t ∈ ts, abs t.q ≤ qmax)
    (hv : ∀ t ∈ ts, abs (t.v - t.m - sv * t.cv) ≤ mv) :
    total (products ts) ≤ across ts + qmax * (sv * coded ts) + mv * query ts := by
  induction ts with
  | nil => simp only [products, List.map_nil, total, across, coded, query]; grind
  | cons t ts ih =>
    have ih := ih (fun x hx => hmax x (by simp [hx])) (fun x hx => hv x (by simp [hx]))
    simp only [products, List.map_cons, total, across, coded, query] at *
    have hsv' : abs sv = sv := by unfold abs; simp [hsv]
    have h1 := abs_mul_le t.q t.v (abs t.v) (Rat.le_refl)
    have h2 := abs_mul_le sv t.cv (abs t.cv) (Rat.le_refl)
    rw [hsv'] at h2
    have h3 := abs_add (sv * t.cv) (t.v - t.m - sv * t.cv)
    have e : sv * t.cv + (t.v - t.m - sv * t.cv) = t.v - t.m := by grind
    rw [e] at h3
    have h4 := abs_add t.m (t.v - t.m)
    have e' : t.m + (t.v - t.m) = t.v := by grind
    rw [e'] at h4
    have hvt := hv t (by simp)
    have hqv : abs t.v ≤ abs t.m + (sv * abs t.cv + mv) := by grind
    have h5 : abs t.q * abs t.v ≤ abs t.q * (abs t.m + (sv * abs t.cv + mv)) :=
      Rat.mul_le_mul_of_nonneg_left hqv (abs_nonneg _)
    have hc : 0 ≤ sv * abs t.cv := Rat.mul_nonneg hsv (abs_nonneg _)
    have h6 : abs t.q * (sv * abs t.cv) ≤ qmax * (sv * abs t.cv) :=
      Rat.mul_le_mul_of_nonneg_right (hmax t (by simp)) hc
    have e2 : abs t.q * (abs t.m + (sv * abs t.cv + mv))
        = abs t.q * abs t.m + abs t.q * (sv * abs t.cv) + mv * abs t.q := by
      grind
    have e3 : abs t.q * abs t.m + across ts + qmax * (sv * (abs t.cv + coded ts))
          + mv * (abs t.q + query ts)
        = abs t.q * abs t.m + qmax * (sv * abs t.cv) + mv * abs t.q
          + (across ts + qmax * (sv * coded ts) + mv * query ts) := by
      grind
    rw [e3]
    grind

/-- search/vector.yaml, Bound: bounds computed from the codes alone, `l ≤ b + o + c - B - E` and
`b' + o' + c + B + E ≤ u` for intervals `[b, b']` and `[o, o']` holding the query's product with
the centre and the row's own, the codes' scaled dot product `c`, their error `B` and the sum's
error `E` over the products' absolute sum the codes bound, enclose the score once all are rounded
to `f32` by one monotone rounding. -/
theorem enclosed (r64 r32 : Round) (ts : List Term) (sq sv mq mv qmax bl bu ol ou l u : Rat)
    (hsv : 0 ≤ sv)
    (hq : ∀ t ∈ ts, abs (t.q - t.m - sq * t.cq) ≤ mq)
    (hv : ∀ t ∈ ts, abs (t.v - t.m - sv * t.cv) ≤ mv)
    (hmax : ∀ t ∈ ts, abs t.q ≤ qmax)
    (hb : bl ≤ base ts ∧ base ts ≤ bu)
    (ho : ol ≤ own ts ∧ own ts ≤ ou)
    (hr : Ranged r64 0 (products ts))
    (hn : 2 * (products ts).length * r64.u ≤ 1)
    (hl : l ≤ bl + ol + sq * sv * codes ts - (mv * spread ts + mq * (sv * coded ts))
      - 2 * (products ts).length * r64.u * (across ts + qmax * (sv * coded ts) + mv * query ts))
    (hu : bu + ou + sq * sv * codes ts + (mv * spread ts + mq * (sv * coded ts))
      + 2 * (products ts).length * r64.u * (across ts + qmax * (sv * coded ts) + mv * query ts)
      ≤ u) :
    r32.rnd l ≤ r32.rnd (added r64 0 (products ts)) ∧
      r32.rnd (added r64 0 (products ts)) ≤ r32.rnd u := by
  have hB := quantized ts sq sv mq mv hsv hq hv
  have hE := summed r64 (products ts) _ hr (total_products ts sv mv qmax hsv hmax hv) hn
  rw [sum_products] at hE
  have hC := centred ts
  have a1 := le_abs (cdot ts - sq * sv * codes ts)
  have a2 := neg_le_abs (cdot ts - sq * sv * codes ts)
  have a3 := le_abs (added r64 0 (products ts) - dot ts)
  have a4 := neg_le_abs (added r64 0 (products ts) - dot ts)
  exact ⟨r32.mono _ _ (by grind), r32.mono _ _ (by grind)⟩

/-- What the first pass knows of a row: its codes, scales and errors, the intervals beside them,
the bounds it computed from them, and the score the exact pass computes. -/
structure Coded where
  number : Nat
  ts : List Term
  sq : Rat
  sv : Rat
  mq : Rat
  mv : Rat
  qmax : Rat
  bl : Rat
  bu : Rat
  ol : Rat
  ou : Rat
  l : Rat
  u : Rat

/-- The row a coded row decides: its bounds and score rounded to `f32`. -/
def Coded.row (r64 r32 : Round) (c : Coded) : Row :=
  ⟨c.number, r32.rnd c.l, r32.rnd (added r64 0 (products c.ts)), r32.rnd c.u⟩

/-- The hypotheses `enclosed` needs of a coded row. -/
def Coded.sound (r64 : Round) (c : Coded) : Prop :=
  0 ≤ c.sv ∧
  (∀ t ∈ c.ts, abs (t.q - t.m - c.sq * t.cq) ≤ c.mq) ∧
  (∀ t ∈ c.ts, abs (t.v - t.m - c.sv * t.cv) ≤ c.mv) ∧
  (∀ t ∈ c.ts, abs t.q ≤ c.qmax) ∧
  (c.bl ≤ base c.ts ∧ base c.ts ≤ c.bu) ∧
  (c.ol ≤ own c.ts ∧ own c.ts ≤ c.ou) ∧
  Ranged r64 0 (products c.ts) ∧
  2 * (products c.ts).length * r64.u ≤ 1 ∧
  c.l ≤ c.bl + c.ol + c.sq * c.sv * codes c.ts - (c.mv * spread c.ts + c.mq * (c.sv * coded c.ts))
    - 2 * (products c.ts).length * r64.u
      * (across c.ts + c.qmax * (c.sv * coded c.ts) + c.mv * query c.ts) ∧
  c.bu + c.ou + c.sq * c.sv * codes c.ts + (c.mv * spread c.ts + c.mq * (c.sv * coded c.ts))
    + 2 * (products c.ts).length * r64.u
      * (across c.ts + c.qmax * (c.sv * coded c.ts) + c.mv * query c.ts) ≤ c.u

/-- search/vector.yaml, Bound: from codes to the prune decision. Rows taken once by number, each
bounded soundly from its codes; a row whose rounded upper bound is below, by numeric `<`, a value
`k` rounded lower bounds reach has `k` distinct rows whose computed scores are strictly greater. -/
theorem decided (r64 r32 : Round) (cs : List Coded) (j : Coded) (τ : Rat) (k : Nat)
    (hd : (cs.map Coded.number).Nodup)
    (hs : ∀ c ∈ cs, c.sound r64) (hj : j.sound r64)
    (hk : k ≤ ((cs.map (Coded.row r64 r32)).filter (fun i => decide (τ ≤ i.l))).length)
    (hout : (j.row r64 r32).u < τ) :
    k ≤ ((cs.map (Coded.row r64 r32)).filter (fun i => decide ((j.row r64 r32).s < i.s))).length := by
  have encl : ∀ c : Coded, c.sound r64 → (c.row r64 r32).l ≤ (c.row r64 r32).s ∧
      (c.row r64 r32).s ≤ (c.row r64 r32).u := by
    intro c ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10⟩
    exact enclosed r64 r32 c.ts c.sq c.sv c.mq c.mv c.qmax c.bl c.bu c.ol c.ou c.l c.u
      h1 h2 h3 h4 h5 h6 h7 h8 h9 h10
  have hd' : ((cs.map (Coded.row r64 r32)).map Row.number).Nodup := by
    rw [List.map_map]; exact hd
  have hb : ∀ i ∈ cs.map (Coded.row r64 r32), i.l ≤ i.s := by
    intro i hi
    obtain ⟨c, hc, rfl⟩ := List.mem_map.mp hi
    exact (encl c (hs c hc)).1
  exact (pruned _ (j.row r64 r32) τ k hd' hb (encl j hj).2 hk hout).1

/-! ## The packed groups

A group is a dense run of slots `0..count` (`holds` the number each holds) beside the rows' records
(`slot` each row's slot in it), storage/layout.md, Vectors. -/

/-- One group and the slots its rows' records name. -/
structure Group where
  count : Nat
  holds : Nat → Nat
  slot : Nat → Option Nat

/-- Every slot below `count` holds a row whose record names it, and every record names a slot
below `count` holding its row: each live row has exactly one slot, and the slots hold exactly
the live rows. -/
def Group.Dense (g : Group) : Prop :=
  (∀ i, i < g.count → g.slot (g.holds i) = some i) ∧
  (∀ n s, g.slot n = some s → s < g.count ∧ g.holds s = n)

/-- A row entering takes slot `count`. -/
def Group.enter (g : Group) (n : Nat) : Group where
  count := g.count + 1
  holds := fun i => if i = g.count then n else g.holds i
  slot := fun m => if m = n then some g.count else g.slot m

/-- A row leaving gives its slot the last one's row. -/
def Group.leave (g : Group) (n s : Nat) : Group where
  count := g.count - 1
  holds := fun i => if i = s then g.holds (g.count - 1) else g.holds i
  slot := fun m => if m = n then none else if m = g.holds (g.count - 1) then some s else g.slot m

theorem entered (g : Group) (n : Nat) (hg : g.Dense) (hn : g.slot n = none) :
    (g.enter n).Dense := by
  obtain ⟨h1, h2⟩ := hg
  constructor
  · intro i hi
    simp only [Group.enter] at hi ⊢
    by_cases e : i = g.count
    · simp [e]
    · have hi' : i < g.count := by omega
      have := h1 i hi'
      have hne : g.holds i ≠ n := by intro h; rw [h] at this; simp_all
      simp [e, hne, this]
  · intro m s hs
    simp only [Group.enter] at hs ⊢
    by_cases e : m = n
    · subst e; simp at hs; subst hs; simp
    · simp [e] at hs
      have := h2 m s hs
      have hne : s ≠ g.count := by omega
      simp [hne, this]; omega

theorem left (g : Group) (n s : Nat) (hg : g.Dense) (hs : g.slot n = some s) :
    (g.leave n s).Dense ∧ (g.leave n s).slot n = none := by
  obtain ⟨h1, h2⟩ := hg
  have ⟨hsc, hat⟩ := h2 n s hs
  have hlast := h1 (g.count - 1) (by omega)
  refine ⟨⟨?_, ?_⟩, by simp [Group.leave]⟩
  · intro i hi
    simp only [Group.leave] at hi ⊢
    by_cases e : i = s
    · subst e
      have hne : g.holds (g.count - 1) ≠ n := by
        intro h; rw [h] at hlast; rw [hs] at hlast; simp at hlast; omega
      simp [hne]
    · have hi1 := h1 i (by omega)
      have hne : g.holds i ≠ n := by
        intro h; rw [h] at hi1; rw [hs] at hi1; simp at hi1; exact e hi1.symm
      have hne2 : g.holds i ≠ g.holds (g.count - 1) := by
        intro h; rw [h] at hi1; rw [hlast] at hi1; simp at hi1; omega
      simp [e, hne, hne2, hi1]
  · intro m t ht
    simp only [Group.leave] at ht ⊢
    by_cases e : m = n
    · simp [e] at ht
    · by_cases e2 : m = g.holds (g.count - 1)
      · simp [e2] at ht
        obtain ⟨_, rfl⟩ := ht
        have : s ≠ g.count - 1 := by
          intro h; rw [h] at hat; exact e (e2.trans hat)
        refine ⟨by omega, ?_⟩; simp [e2]
      · simp [e, e2] at ht
        have ⟨htc, hta⟩ := h2 m t ht
        have hts : t ≠ s := by intro h; subst h; exact e (hta.symm.trans hat)
        have htl : t ≠ g.count - 1 := by intro h; subst h; exact e2 hta.symm
        refine ⟨by omega, ?_⟩; simp [hts, hta]

/-- storage/layout.md, Vectors: a filter field's value changing leaves the old group and enters
the new one, each staying dense; the row's commit holds both moves, so a crash leaves either
both groups as they were or both as they became (storage/lsm.yaml, Transacted). -/
theorem moved (old new : Group) (n s : Nat) (ho : old.Dense) (hn : new.Dense)
    (hs : old.slot n = some s) (hnone : new.slot n = none) :
    (old.leave n s).Dense ∧ (new.enter n).Dense ∧ (old.leave n s).slot n = none ∧
      (new.enter n).slot n = some new.count := by
  have ⟨a, b⟩ := left old n s ho hs
  exact ⟨a, entered new n hn hnone, b, by simp [Group.enter]⟩

end Embedded.Vector
