/-!
# A merged render nests no deeper than the written values it merges

The model of `docs/spec/runtime/limits/fields.yaml, Depth` and `docs/spec/fields/log.yaml, Judged`
over the flat tree (`docs/spec/fields/kinds.yaml, Diff`): can two writes, each within Convex's 16
levels, fold into a render past them?

A fold renders a field by its kind (`crates/sequence/src/fold/field.rs`, `Render::container`), and
every value it renders stands at the path of the kind that placed it:

- a plain value (a map's plain key, a cell, a set's member, a list of values' item, a mark's
  value, a raw field) is rendered whole, as one row's written value held it at that path
  (kinds.yaml, Diff: "a plain value replaced whole"; fields/log.yaml, Raw);
- a text or a count renders a scalar, and an item's `_id` and a tree node's `parent` are scalars;
- an `e.object` renders an object only where a row's written value held one (kinds.yaml,
  Unwritten), each declared key by its kind at that key, every other key plain;
- a list or a tree renders an array only where a row's written value held one, each item by the
  item's kind among the items the written values there held. A tree is flat: a node and its
  `parent` stand in its one array however tall the tree, so a move changes a scalar, not a level.

`Render κ A r` is that law at one path of kind `κ`, where `A` is what each row's written value
held there. `bounded` proves a render nests no deeper than the deepest of them, and `subset` that
a fold of any of those rows, in any order and with any of a device's pending rows, does too. Every
written value passed Convex's document check where it was written
(`docs/spec/runtime/limits/documents.yaml, Document`: `stage_check` in
`crates/storage/src/store/run.rs` on a device, Convex's own on the deployment), so `within`: no
merge of written rows renders past Depth. A render past it is a record whose ops place a value no
checked write held.

The nested tree the flat tree replaced (11-25) is the counterexample this law rules out
(`nested_merges_deeper`): two moves, each one level deep in its own write, chain into two levels,
for a nested tree renders a node inside its parent. The flat tree renders the same moves at one
nesting (`flat_merges_level`).
-/

namespace Embedded.Depth

/-- A Convex value as `Value::nesting` counts it (`crates/value/src/value.rs`). -/
inductive Value where
  | scalar : Value
  | array : List Value → Value
  | object : List (String × Value) → Value
deriving Repr

mutual
/-- The levels of arrays and objects a value nests, as `Value::nesting`. -/
def nesting : Value → Nat
  | .scalar => 0
  | .array xs => 1 + deepest xs
  | .object fs => 1 + deepestOf fs

def deepest : List Value → Nat
  | [] => 0
  | x :: xs => max (nesting x) (deepest xs)

def deepestOf : List (String × Value) → Nat
  | [] => 0
  | (_, x) :: fs => max (nesting x) (deepestOf fs)
end

/-- A field's kind: `scalar` a text or a count, `plain` a value placed whole, `map` an `e.object`
with its declared nested kinds, `list` a list or a flat tree of items of one kind. A rich text is
`map [("text", scalar), ("marks", list (map []))]`, a set `list plain`. -/
inductive Kind where
  | scalar : Kind
  | plain : Kind
  | map : List (String × Kind) → Kind
  | list : Kind → Kind

/-- What the written values held at key `k` of their objects. -/
def under (k : String) : List Value → List Value
  | [] => []
  | .object fs :: as => (fs.filter (fun f => f.1 == k)).map Prod.snd ++ under k as
  | _ :: as => under k as

/-- What the written values held as items of their arrays. -/
def items : List Value → List Value
  | [] => []
  | .array xs :: as => xs ++ items as
  | _ :: as => items as

/-- `Render κ A r`: `r` is a render at a path of kind `κ` whose rows' written values held `A`
there (`crates/sequence/src/fold/field.rs`, `Render::container`). -/
inductive Render : Kind → List Value → Value → Prop
  | scalar {κ A} : Render κ A .scalar
  | plain {A v} : v ∈ A → Render .plain A v
  | map {ds A fs} :
      (∃ a ∈ A, ∃ gs, a = .object gs) →
      (∀ k v, (k, v) ∈ fs → ∀ κ, (k, κ) ∈ ds → Render κ (under k A) v) →
      (∀ k v, (k, v) ∈ fs → (∀ κ, (k, κ) ∉ ds) → v = .scalar ∨ v ∈ under k A) →
      Render (.map ds) A (.object fs)
  | list {κ A xs} :
      (∃ a ∈ A, ∃ ys, a = .array ys) →
      (∀ x ∈ xs, Render κ (items A) x) →
      Render (.list κ) A (.array xs)

theorem le_deepest {x : Value} : ∀ {xs : List Value}, x ∈ xs → nesting x ≤ deepest xs
  | _ :: _, .head _ => by simp only [deepest]; omega
  | _ :: _, .tail _ h => by have := le_deepest h; simp only [deepest]; omega

theorem deepest_le {m : Nat} : ∀ {xs : List Value}, (∀ x ∈ xs, nesting x ≤ m) → deepest xs ≤ m
  | [], _ => by simp [deepest]
  | x :: xs, h => by
    have hx := h x (.head _)
    have hs := deepest_le (xs := xs) (fun y hy => h y (.tail _ hy))
    simp only [deepest]; omega

theorem le_deepestOf {k : String} {v : Value} :
    ∀ {fs : List (String × Value)}, (k, v) ∈ fs → nesting v ≤ deepestOf fs
  | _ :: _, .head _ => by simp only [deepestOf]; omega
  | (_, _) :: _, .tail _ h => by have := le_deepestOf h; simp only [deepestOf]; omega

theorem deepestOf_le {m : Nat} :
    ∀ {fs : List (String × Value)}, (∀ k v, (k, v) ∈ fs → nesting v ≤ m) → deepestOf fs ≤ m
  | [], _ => by simp [deepestOf]
  | (k, x) :: fs, h => by
    have hx := h k x (.head _)
    have hs := deepestOf_le (fs := fs) (fun j y hy => h j y (.tail _ hy))
    simp only [deepestOf]; omega

/-- A value a written object held at a key nests a level inside the deepest written value. -/
theorem under_inside {k : String} {w : Value} :
    ∀ {A : List Value}, w ∈ under k A → nesting w + 1 ≤ deepest A
  | [], h => by simp [under] at h
  | a :: as, h => by
    cases a with
    | scalar =>
      have := under_inside (A := as) (by simpa [under] using h)
      simp only [deepest]; omega
    | array ys =>
      have := under_inside (A := as) (by simpa [under] using h)
      simp only [deepest]; omega
    | object gs =>
      simp only [under, List.mem_append, List.mem_map, List.mem_filter] at h
      rcases h with ⟨⟨j, y⟩, ⟨hm, _⟩, rfl⟩ | h
      · have := le_deepestOf hm
        simp only [deepest, nesting]; omega
      · have := under_inside h
        simp only [deepest]; omega

/-- An item a written array held nests a level inside the deepest written value. -/
theorem items_inside {w : Value} : ∀ {A : List Value}, w ∈ items A → nesting w + 1 ≤ deepest A
  | [], h => by simp [items] at h
  | a :: as, h => by
    cases a with
    | scalar =>
      have := items_inside (A := as) (by simpa [items] using h)
      simp only [deepest]; omega
    | object gs =>
      have := items_inside (A := as) (by simpa [items] using h)
      simp only [deepest]; omega
    | array ys =>
      simp only [items, List.mem_append] at h
      rcases h with h | h
      · have := le_deepest h
        simp only [deepest, nesting]; omega
      · have := items_inside h
        simp only [deepest]; omega

theorem container_deep {A : List Value} {a : Value} (ha : a ∈ A) (h : 1 ≤ nesting a) :
    1 ≤ deepest A := Nat.le_trans h (le_deepest ha)

/-- A render nests no deeper than the deepest value its rows wrote at its path. -/
theorem bounded {κ : Kind} {A : List Value} {r : Value} (h : Render κ A r) :
    nesting r ≤ deepest A := by
  induction h with
  | scalar => simp [nesting]
  | plain hv => exact le_deepest hv
  | @map ds A fs held _ plain ih =>
    obtain ⟨a, ha, gs, rfl⟩ := held
    have one := container_deep ha (by simp [nesting])
    have fields : deepestOf fs ≤ deepest A - 1 := by
      refine deepestOf_le (fun k v hkv => ?_)
      by_cases declared : ∃ κ, (k, κ) ∈ ds
      · obtain ⟨κ, hκ⟩ := declared
        have inner := ih k v hkv κ hκ
        have outer := deepest_le (m := deepest A - 1) (xs := under k A)
          (fun w hw => by have := under_inside hw; omega)
        omega
      · rcases plain k v hkv (fun κ hκ => declared ⟨κ, hκ⟩) with rfl | hv
        · simp [nesting]
        · have := under_inside hv; omega
    simp only [nesting]; omega
  | @list κ A xs held _ ih =>
    obtain ⟨a, ha, ys, rfl⟩ := held
    have one := container_deep ha (by simp [nesting])
    have each : deepest xs ≤ deepest A - 1 := by
      refine deepest_le (fun x hx => ?_)
      have inner := ih x hx
      have outer := deepest_le (m := deepest A - 1) (xs := items A)
        (fun w hw => by have := items_inside hw; omega)
      omega
    simp only [nesting]; omega

theorem deepest_mono {A B : List Value} (h : ∀ a ∈ A, a ∈ B) : deepest A ≤ deepest B :=
  deepest_le (fun a ha => le_deepest (h a ha))

/-- A fold of any of the rows, in any order, a device's pending rows among them, nests no deeper
than the deepest value all of them wrote. -/
theorem subset {κ : Kind} {A B : List Value} {r : Value} (h : Render κ A r)
    (sub : ∀ a ∈ A, a ∈ B) : nesting r ≤ deepest B :=
  Nat.le_trans (bounded h) (deepest_mono sub)

/-- Convex's 16 levels of document nesting (`value::Limits::DOCUMENT_NESTING`). -/
def bound : Nat := 16

/-- Where every written value at a field's level fits Depth, every render of its rows does. -/
theorem within {κ : Kind} {A B : List Value} {r b : Value} (level : Nat) (h : Render κ A r)
    (sub : ∀ a ∈ A, a ∈ B) (written : b ∈ B) (fits : ∀ b ∈ B, level + nesting b ≤ bound) :
    level + nesting r ≤ bound := by
  have hr := subset h sub
  have hb : deepest B ≤ bound - level := deepest_le (fun b hb => by have := fits b hb; omega)
  have := fits b written
  omega

/-! The nested tree's counterexample, and the flat tree's answer. Three nodes a, b and c, all
roots in the base. One writer moves b under a, another c under b: each write nests a child one
level under its parent, and their merge nests c under b under a. -/

/-- A nested tree's node holding its children. -/
def node (children : List Value) : Value := .object [("children", .array children)]

/-- The first write, the second, and their merge, as a nested tree renders them. -/
def nestedFirst : Value := .array [node [node []], node []]
def nestedSecond : Value := .array [node [], node [node []]]
def nestedMerged : Value := .array [node [node [node []]]]

theorem nested_merges_deeper :
    (nesting nestedFirst, nesting nestedSecond, nesting nestedMerged) = (5, 5, 7) := by decide

/-- A flat tree's node, `_id` and `parent` scalars beside its fields. -/
def flat (parented : Bool) : Value :=
  .object (("_id", .scalar) :: if parented then [("parent", .scalar)] else [])

def flatFirst : Value := .array [flat false, flat true, flat false]
def flatSecond : Value := .array [flat false, flat false, flat true]
def flatMerged : Value := .array [flat false, flat true, flat true]

theorem flat_merges_level :
    (nesting flatFirst, nesting flatSecond, nesting flatMerged) = (2, 2, 2) := by decide

/-- The flat merge is a render of the flat tree's kind over the two writes, so `bounded` holds it. -/
theorem flat_merged_renders :
    Render (.list (.map [])) [flatFirst, flatSecond] flatMerged := by
  refine .list ⟨flatFirst, .head _, _, rfl⟩ (fun x hx => ?_)
  have hx' : x = flat false ∨ x = flat true := by
    simp only [List.mem_cons, List.not_mem_nil, or_false] at hx
    rcases hx with h | h | h <;> simp [h]
  rcases hx' with rfl | rfl
  · refine .map ⟨flat false, by simp [items, flatFirst, flatSecond], _, rfl⟩
      (fun _ _ _ _ h => by simp at h) (fun k v hkv _ => ?_)
    left; simp at hkv; exact hkv.2
  · refine .map ⟨flat true, by simp [items, flatFirst, flatSecond], _, rfl⟩
      (fun _ _ _ _ h => by simp at h) (fun k v hkv _ => ?_)
    left; simp at hkv; rcases hkv with ⟨_, rfl⟩ | ⟨_, rfl⟩ <;> rfl

end Embedded.Depth
