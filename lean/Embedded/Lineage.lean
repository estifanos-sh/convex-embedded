/-!
# A writer lineage: frontiers and room vectors flat in writing opens

The executable model of `docs/spec/fields/merge.yaml` Frontier and Named, `docs/spec/sync/reclaim.yaml`
Fresh, and the room vectors, heads and decided-through rows of `docs/spec/sync/peers.yaml` Ranked,
Forked and Fingers, as revision 5 states them (review 4, B6; the owner's ruling amending L07).

Every writing open of a store takes a fresh writer (Fresh). A writer's ancestry names the writer it
succeeded and that writer's last counter its store held: the deployment files it at the writer's
first admitted push (peers.yaml, Moved; mutations/admission.yaml, Bound), and a room chain's first
frame carries it as its `prev`. A frontier entry `(w, n)` stands for `w` through `n` and for each
ancestor through the counter its successor filed, so a frontier, a room `hello` vector and a room's
decided-through rows hold an entry a lineage, never one a writer.

* `covers_sound`: a reader that folds a successor's row only once it folded its ancestors' rows
  through the filed counters (merge.yaml, Ready) has folded all an entry it holds stands for.
* `covers_trans`, `drop_covered`: dropping an entry another covers loses nothing.
* `opens_flat`: one entry stands for a store's writers over any number of opens.
* `restore_forks`: a restore beside its original leaves two lineages and two entries, each standing
  for the shared ancestor only through the counter its own store held: entries grow with stores.
-/

namespace Embedded
namespace Lineage

/-- A writer's filed ancestry: the writer it succeeded and that writer's last counter its store
held. -/
abbrev Anc := Nat → Option (Nat × Nat)

/-- What entry `(w, n)` stands for: `w` through `n`, and each ancestor through its filed counter. -/
inductive Covers (anc : Anc) : Nat × Nat → Nat × Nat → Prop
  | self {w n c : Nat} : c ≤ n → Covers anc (w, n) (w, c)
  | up {w n p k : Nat} {x : Nat × Nat} : anc w = some (p, k) → Covers anc (p, k) x →
      Covers anc (w, n) x

/-- What a reader folded: a writer's rows in counter order, and a successor's rows only once its
ancestor's rows through the filed counter folded (merge.yaml, Ready). -/
structure Folded (anc : Anc) (F : Nat × Nat → Prop) : Prop where
  down : ∀ w n c, F (w, n) → c ≤ n → F (w, c)
  ready : ∀ w n p k, F (w, n) → anc w = some (p, k) → F (p, k)

/-- **Covers sound.** A reader whose frontier holds `(w, n)` because it folded `w` through `n` has
folded everything the entry stands for: the lineage entry names nothing the reader lacks. -/
theorem covers_sound {anc : Anc} {F : Nat × Nat → Prop} (hF : Folded anc F) {e x : Nat × Nat}
    (h : Covers anc e x) (he : F e) : F x := by
  induction h with
  | self hc => exact hF.down _ _ _ he hc
  | up ha _ ih => exact ih (hF.ready _ _ _ _ he ha)

theorem covers_trans {anc : Anc} {e1 e2 x : Nat × Nat} (h1 : Covers anc e1 e2)
    (h2 : Covers anc e2 x) : Covers anc e1 x := by
  induction h1 with
  | @self w n c hc =>
    cases h2 with
    | self hc' => exact .self (Nat.le_trans hc' hc)
    | up ha h => exact .up ha h
  | up ha _ ih => exact .up ha (ih h2)

/-- **Drop covered.** An entry another entry of the frontier covers can leave it: everything the
frontier stood for, it still stands for. -/
theorem drop_covered {anc : Anc} {F : List (Nat × Nat)} {e e' : Nat × Nat} (he : e ∈ F)
    (hne : e ≠ e') (hc : Covers anc e e') (x : Nat × Nat) (hx : ∃ f ∈ F, Covers anc f x) :
    ∃ f ∈ F.filter (· ≠ e'), Covers anc f x := by
  obtain ⟨f, hf, hfx⟩ := hx
  by_cases hfe : f = e'
  · subst hfe
    exact ⟨e, List.mem_filter.2 ⟨he, by simp [hne]⟩, covers_trans hc hfx⟩
  · exact ⟨f, List.mem_filter.2 ⟨hf, by simp [hfe]⟩, hfx⟩

/-- A store's writers, newest first, each filed as succeeding the next at that one's last
counter. -/
def Linked (anc : Anc) : List (Nat × Nat) → Prop
  | [] => True
  | [_] => True
  | (w, _) :: (p, k) :: rest => anc w = some (p, k) ∧ Linked anc ((p, k) :: rest)

/-- **Opens flat.** However many times a store opened to write, its newest writer's entry stands for
every writer it had, each through its last counter: one entry a store, where revision 4 held one a
writing open (review 4, B6: about 11,000 a year in a ten-person document). -/
theorem opens_flat (anc : Anc) : ∀ (rest : List (Nat × Nat)) (w n : Nat),
    Linked anc ((w, n) :: rest) → ∀ e ∈ (w, n) :: rest, ∀ c ≤ e.2, Covers anc (w, n) (e.1, c)
  | [], w, n, _, e, he, c, hc => by
    simp only [List.mem_singleton] at he
    subst he
    exact .self hc
  | (p, k) :: rest, w, n, hl, e, he, c, hc => by
    obtain ⟨ha, hl'⟩ := hl
    rcases List.mem_cons.1 he with rfl | he
    · exact .self hc
    · exact .up ha (opens_flat anc rest p k hl' e he c hc)

/-- A restore of a store whose writer 1 had reached counter 3 at the backup: the original's next
open (writer 3) succeeds writer 1 at 7, the restored store's (writer 2) at 3. -/
def ancR : Anc := fun w => if w = 2 then some (1, 3) else if w = 3 then some (1, 7) else none

/-- **Restore forks.** The two copies are two lineages: the original's entry stands for writer 1
through 7, the restore's only through 3, so the frontier keeps both, never one a writer of either. -/
theorem restore_forks : Covers ancR (3, 0) (1, 7) ∧ Covers ancR (2, 0) (1, 3) ∧
    ¬ Covers ancR (2, 9) (1, 5) := by
  refine ⟨.up (by decide) (.self (Nat.le_refl _)), .up (by decide) (.self (Nat.le_refl _)), ?_⟩
  intro h
  cases h with
  | up ha h' =>
    simp only [ancR, ite_true, Option.some.injEq, Prod.mk.injEq] at ha
    obtain ⟨rfl, rfl⟩ := ha
    cases h' with
    | self hc => omega
    | up ha' _ => simp [ancR] at ha'

end Lineage
end Embedded
