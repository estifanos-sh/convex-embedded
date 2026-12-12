import Embedded.Register

/-!
# A tree's moves below every floor

The model of `docs/spec/fields/conflicts.yaml`, Reflowed, Cycle, over the index `Register.lean`
folds (`tstep`): a tree's ops are one log in stamp order, and a move that closes a cycle, or names a
node or a parent that does not stand, is no work.

The question is what a fold may drop of the ops at or below the floor, which every later row has
seen (`docs/spec/fields/merge.yaml`, Floor, Purged). Two answers:

- A fold may take the covered prefix of the log for the index it left (`tfold_append`): a later
  op decides from the index it finds and from nothing else, so the prefix is its index, one entry
  for each node (`tfold_nodup`).
- A fold may not drop a covered op because a later covered op names the same node. A move another
  node's decision stood on is not superseded by the node's next move
  (`superseded_move_decides`), and a move is not superseded by the drop of its node
  (`superseded_by_drop_decides`).
-/

namespace Embedded.Covered

/-- Ops folded in order from the index `t`. -/
def from_ (t : Tree) (l : List TOp) : Tree := l.foldl tstep t

/-- The covered prefix `pre` of a log, taken for the index it left: the fold of the log is the
fold of its rest from that index. -/
theorem tfold_append (pre post : List TOp) : tfold (pre ++ post) = from_ (tfold pre) post := by
  simp [tfold, from_, List.foldl_append]

/-- A fold of any log over an index with one entry for each node holds one entry for each node. -/
theorem tstep_nodup (t : Tree) (o : TOp) (h : (t.map (·.1)).Nodup) :
    ((tstep t o).map (·.1)).Nodup := by
  cases o with
  | put x p =>
    simp only [tstep]
    split
    · rename_i hc
      have hn : t.lookup x = none := by
        have := (Bool.and_eq_true _ _).mp hc
        exact Option.isNone_iff_eq_none.mp this.2
      have hx : x ∉ t.map (·.1) := by
        intro hm
        obtain ⟨⟨y, q⟩, hq, hy⟩ := List.mem_map.mp hm
        have := List.lookup_eq_none_iff.mp hn (y, q) hq
        simp_all
      simp [List.nodup_cons, hx, h]
    · exact h
  | drop x =>
    simp only [tstep]
    split
    · exact (h.sublist ((List.filter_sublist).map _))
    · exact h
  | move x p was =>
    simp only [tstep]
    split
    · have : (t.map fun (y, q) => if y == x then (y, p) else (y, q)).map (·.1) = t.map (·.1) := by
        simp only [List.map_map]
        congr 1
        funext e
        simp only [Function.comp]
        split <;> simp_all
      rw [this]; exact h
    · exact h
  | mark x => simpa [tstep] using h

theorem from_nodup (l : List TOp) (t : Tree) (h : (t.map (·.1)).Nodup) :
    ((from_ t l).map (·.1)).Nodup := by
  induction l generalizing t with
  | nil => exact h
  | cons o l ih => exact ih _ (tstep_nodup t o h)

theorem tfold_nodup (l : List TOp) : ((tfold l).map (·.1)).Nodup :=
  from_nodup l [] (by simp)

/-- Nodes `1` and `2` stand; the log moves `1` under `2`, tries `2` under `1` (a cycle, so no
work), and moves `1` to the root. -/
def log : List TOp :=
  [.put 1 none, .put 2 none, .move 1 (some 2) none, .move 2 (some 1) none, .move 1 none none]

/-- The same log without the move that the last move supersedes. -/
def dropped : List TOp :=
  [.put 1 none, .put 2 none, .move 2 (some 1) none, .move 1 none none]

/-- The move of `1` under `2` is superseded by the move of `1` to the root, yet it decided the
move of `2` under `1`: without it that move is work, and `2` ends under `1`. -/
theorem superseded_move_decides : tfold log ≠ tfold dropped ∧
    (tfold log).lookup 2 = some none ∧ (tfold dropped).lookup 2 = some (some 1) := by
  decide

/-- A node dropped after a move, the move the drop supersedes: nodes `1` and `2`, `1` moved under
`2`, `2` under `1` is no work, then `1` dropped. -/
def dropped_node : List TOp :=
  [.put 1 none, .put 2 none, .move 1 (some 2) none, .move 2 (some 1) none, .drop 1]

def undropped : List TOp :=
  [.put 1 none, .put 2 none, .move 2 (some 1) none, .drop 1]

/-- The drop supersedes the move of `1`, yet the move decided that of `2`: without it `2` stands
under `1` and the drop takes it with its parent, no node stands. -/
theorem superseded_by_drop_decides :
    shown (tfold dropped_node) = [2] ∧ shown (tfold undropped) = [] := by
  decide

end Embedded.Covered
