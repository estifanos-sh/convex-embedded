import Lean.Elab.Deriving.ToExpr
import Lean.Elab.ElabRules
import Lean.Meta.Eval

/-!
# A search the kernel checks in pieces

A model's claim about every run is proved from a set of states that is closed under its steps.
`reached` finds the set with compiled code, which nothing trusts; `closed_states` writes it into
the module as a literal and has the kernel check it closed in eight theorems, one a subtree. A
`decide +kernel` frees nothing until it ends, so a search run inside one theorem holds every term
of every step at once.
-/

namespace Embedded.Closed

open Lean Elab Term Meta

/-- States filed in a binary trie by the bits of a key. The key only spreads them: a state is
held where a leaf holds one equal to it. -/
inductive Filed (σ : Type) where
  | leaf (states : List σ)
  | node (even odd : Filed σ)
  deriving Lean.ToExpr

namespace Filed

variable {σ : Type}

def empty : Nat → Filed σ
  | 0 => .leaf []
  | depth + 1 => .node (empty depth) (empty depth)

def has [BEq σ] : Filed σ → Nat → σ → Bool
  | .leaf states, _, s => states.contains s
  | .node even odd, key, s =>
    match key % 2 with
    | 0 => has even (key / 2) s
    | _ => has odd (key / 2) s

def add : Filed σ → Nat → σ → Filed σ
  | .leaf states, _, s => .leaf (s :: states)
  | .node even odd, key, s =>
    match key % 2 with
    | 0 => .node (add even (key / 2) s) odd
    | _ => .node even (add odd (key / 2) s)

def all (p : σ → Bool) : Filed σ → Bool
  | .leaf states => states.all p
  | .node even odd => all p even && all p odd

def side (odd : Bool) : Filed σ → Filed σ
  | .leaf states => .leaf states
  | .node e o => cond odd o e

def size : Filed σ → Nat
  | .leaf states => states.length
  | .node even odd => size even + size odd

theorem all_sides (p : σ → Bool) (t : Filed σ) :
    t.all p = ((t.side false).all p && (t.side true).all p) := by
  cases t <;> simp [side, all]

theorem all_eighths {p : σ → Bool} {t : Filed σ}
    (h000 : (((t.side false).side false).side false).all p = true)
    (h001 : (((t.side false).side false).side true).all p = true)
    (h010 : (((t.side false).side true).side false).all p = true)
    (h011 : (((t.side false).side true).side true).all p = true)
    (h100 : (((t.side true).side false).side false).all p = true)
    (h101 : (((t.side true).side false).side true).all p = true)
    (h110 : (((t.side true).side true).side false).all p = true)
    (h111 : (((t.side true).side true).side true).all p = true) : t.all p = true := by
  rw [all_sides p t, all_sides p (t.side false), all_sides p (t.side true),
    all_sides p ((t.side false).side false), all_sides p ((t.side false).side true),
    all_sides p ((t.side true).side false), all_sides p ((t.side true).side true),
    h000, h001, h010, h011, h100, h101, h110, h111]
  rfl

theorem of_has [BEq σ] [LawfulBEq σ] {p : σ → Bool} {t : Filed σ} {key : Nat} {s : σ}
    (held : t.has key s = true) (every : t.all p = true) : p s = true := by
  induction t generalizing key with
  | leaf states =>
    simp only [has, all] at held every
    exact List.all_eq_true.mp every s (by simpa using held)
  | node even odd ihe iho =>
    simp only [all, Bool.and_eq_true] at every
    rcases Nat.mod_two_eq_zero_or_one key with bit | bit <;> simp only [has, bit] at held
    · exact ihe held every.1
    · exact iho held every.2

end Filed

variable {σ ε : Type} [BEq σ] (key : σ → Nat) (step : σ → ε → Option σ) (events : List ε)

private partial def search : List σ → Filed σ → Filed σ
  | [], seen => seen
  | frontier, seen =>
    let (next, seen) := (frontier.flatMap fun s => events.filterMap (step s)).foldl
      (fun (next, seen) t =>
        if seen.has (key t) t then (next, seen) else (t :: next, seen.add (key t) t))
      ([], seen)
    search next seen

/-- Every state reached from `s0` by `step` over `events`. -/
def reached (s0 : σ) : Filed σ :=
  search key step events [s0] ((Filed.empty 12).add (key s0) s0)

/-- `s` is `good`, and every step it takes lands on a state `t` holds. -/
def inside (good : σ → Bool) (t : Filed σ) (s : σ) : Bool :=
  good s && events.all fun e => (step s e).all fun u => t.has (key u) u

/-- Where `t` holds `s0` and is closed, every run from `s0` over `events` ends `good`. -/
theorem every_run [LawfulBEq σ] {good : σ → Bool} (t : Filed σ) (s0 : σ)
    (start : t.has (key s0) s0 = true) (closed : t.all (inside key step events good t) = true)
    (es : List ε) (within : ∀ e ∈ es, e ∈ events) (s : σ) (ran : es.foldlM step s0 = some s) :
    good s = true := by
  induction es generalizing s0 with
  | nil =>
    have here := Filed.of_has start closed
    simp only [inside, Bool.and_eq_true] at here
    simp only [List.foldlM_nil, pure, Option.some.injEq] at ran
    exact ran ▸ here.1
  | cons e es ih =>
    have here := Filed.of_has start closed
    simp only [inside, Bool.and_eq_true] at here
    have after := List.all_eq_true.mp here.2 e (within e (List.mem_cons_self ..))
    cases next : step s0 e with
    | none => simp [List.foldlM_cons, next] at ran
    | some u =>
      rw [next] at after
      exact ih u (by simpa using after) (fun e' mem => within e' (List.mem_cons_of_mem _ mem))
        (by simpa [List.foldlM_cons, next] using ran)

/-- The value of a term, computed by compiled code and written out as a literal. -/
elab "literal% " value:term : term => do
  let quoted ← elabTerm (← `(Lean.toExpr $value)) (some (mkConst ``Lean.Expr))
  synthesizeSyntheticMVarsNoPostponing
  unsafe evalExpr Expr (mkConst ``Lean.Expr) (← instantiateMVars quoted)

/-- `closed_states name : σ by key, step, events, good from s0` declares `name`, the states reached
from `s0`, and proves `name.closed`, that it is closed and every state in it `good`. -/
macro "closed_states " name:ident " : " type:term " by " key:term ", " step:term ", " events:term
    ", " good:term " from " s0:term : command => do
  let part (suffix : String) := mkIdentFrom name (name.getId.str suffix)
  let check ← `(Embedded.Closed.inside $key $step $events $good $name)
  let mut commands := #[← `(noncomputable def $name : Embedded.Closed.Filed $type :=
    literal% (Embedded.Closed.reached $key $step $events $s0))]
  let mut parts : Array Term := #[]
  for eighth in [0, 1, 2, 3, 4, 5, 6, 7] do
    let bit (weight : Nat) : MacroM Term := if eighth / weight % 2 = 0 then `(false) else `(true)
    let theorem_ := part s!"eighth{eighth}"
    commands := commands.push (← `(theorem $theorem_ :
        ((($name |>.side $(← bit 4)).side $(← bit 2)).side $(← bit 1)).all $check = true := by
      decide +kernel))
    parts := parts.push theorem_
  commands := commands.push (← `(theorem $(part "closed") : ($name).all $check = true :=
    Embedded.Closed.Filed.all_eighths $parts*))
  return ⟨mkNullNode commands⟩

end Embedded.Closed
