/-!
# A push's handler is handed what its client sent

The model of a collaborative field's judgment at a push: the handler runs once, on the arguments as
the client sent them, on the deployment as on the device, and no stored value is put into one. The
push's one crossing then judges what the handler left of the field and folds the record's ops onto
the head. The merge itself, convergence and the order of concurrent edits, is the engine's
(`Rebase`, `Rerank`, `Held`, `Chunks`), taken here as `Engine`: it folds ops onto a state, renders
a state, and diffs a whole-value write at the head, which renders what was written.

`sent` is the record's own render, its device's view moved by its ops: the argument where the field
has one, and for a restore the saved value (mutations/revisions.yaml, Patch), so a restore that
writes it merges its ops over what landed since and corrects nothing. Three outcomes follow from it, none reading the head to choose:

- written as sent: the ops apply as authored and merge with whatever landed since (`applied_merges`);
- left unwritten in a row the run kept: the ops are retracted (`retracted_writes_nothing`);
- any other value: the ops, then the correction diffed at the head, so the row holds what was
  written (`replaced_renders_written`), a value written back as the run read it among them
  (`written_back_keeps_row`), with no case of its own.

The answer says whether the run threw, and nothing of the field: no correction, no verdict, and no
bit for whether the run wrote what was sent (`answer_says_only_whether_it_threw`). So there is
nothing to entrust: no capability, no `stale` answer and no second run. Either of the others would
tell a caller of the head: a correction how much it held (`a_returned_correction_would_tell`), and
the bit, under a handler that writes back what it read, whether a guess is the stored value
(`a_bit_would_confirm_a_guess`). When the
device releases a record once answered is the device write path's to model.

Two devices that each first fill one empty field both land (`first_writers_both_land`).

A hosted or plain client's mutation has no record and no ops: its write of a field is diffed at the
head, which is what a push whose record has no ops for the field does with the same value, to the
same state (`hosted_is_a_push_without_ops`), and a push whose run replaced its argument renders what
the hosted write renders (`hosted_and_replaced_render_alike`).

## A declared copy

A schema may declare one field the plain form of another, and a handler writes both from one value.
Wherever a push's run writes the source, the copy is written from the source as the push stored it
(`mirrored_follows_the_source`), so the two never disagree, merged or not, and where nothing merged
that is the run's own write (`mirrored_without_a_merge`). Judged alone, the copy would take the
run's value and lose the merge (`a_copy_judged_alone_loses_the_merge`). A run that leaves the source
unwritten keeps its write of the copy (`mirrored_keeps_a_copy_written_alone`). The copy takes no op
of the record and compares nothing the client sent, so nothing forged reaches it and the answer is
the push's (`mirrored_answers_as_the_push`). A sealed source is not one the deployment renders, so
its copy is judged alone.
-/

namespace Embedded.Sent

structure Engine (S V O : Type) where
  render : S → V
  merge : S → O → S
  /-- A whole-value write of `w` over a state that renders `v`. -/
  diff : V → V → O
  written : ∀ s w, render (merge s (diff (render s) w)) = w

/-- A record of one field: its ops, and its argument as the client sent it. -/
structure Record (V O : Type) where
  ops : O
  sent : V

/-- What a run made of the field. -/
inductive Run (V : Type) where
  | threw
  | unwritten
  | wrote (value : V)
deriving DecidableEq, Repr

/-- A handler, of its argument and of what its own read of the row showed it. -/
abbrev Handler (V : Type) := V → V → Run V

/-- What a push answers of a field: nothing but whether the run committed. -/
inductive Answer where
  | refused
  | admitted
deriving DecidableEq, Repr

structure Field (S V : Type) where
  head : S
  row : V

variable {S V O : Type} [DecidableEq V]

/-- The head after a run that committed: the record's ops, then for another value than the one
sent the correction diffed there; for a field left unwritten, the head as it stood. -/
def folded (e : Engine S V O) (head : S) (r : Record V O) : Run V → S
  | .threw => head
  | .unwritten => head
  | .wrote value =>
    let merged := e.merge head r.ops
    if value = r.sent then merged else e.merge merged (e.diff (e.render merged) value)

/-- The push: the run, then the crossing's judgment and fold. A run that threw commits nothing. -/
def push (e : Engine S V O) (f : Field S V) (r : Record V O) (handler : Handler V) :
    Answer × Field S V :=
  match handler r.sent f.row with
  | .threw => (.refused, f)
  | .unwritten => (.admitted, f)
  | .wrote value =>
    let head := folded e f.head r (.wrote value)
    (.admitted, ⟨head, e.render head⟩)

/-- The row is the render of the head (fields/log.yaml, Rendered). -/
def Field.Rendered (e : Engine S V O) (f : Field S V) : Prop := f.row = e.render f.head

theorem push_keeps_rendered (e : Engine S V O) (f : Field S V) (r : Record V O)
    (handler : Handler V) (h : f.Rendered e) : (push e f r handler).2.Rendered e := by
  unfold push
  split
  · exact h
  · exact h
  · rfl

theorem applied_merges (e : Engine S V O) (f : Field S V) (r : Record V O) (handler : Handler V)
    (h : handler r.sent f.row = .wrote r.sent) :
    push e f r handler = (.admitted, ⟨e.merge f.head r.ops, e.render (e.merge f.head r.ops)⟩) := by
  simp [push, h, folded]

theorem retracted_writes_nothing (e : Engine S V O) (f : Field S V) (r : Record V O)
    (handler : Handler V) (h : handler r.sent f.row = .unwritten) :
    push e f r handler = (.admitted, f) := by
  simp [push, h]

theorem refused_writes_nothing (e : Engine S V O) (f : Field S V) (r : Record V O)
    (handler : Handler V) (h : handler r.sent f.row = .threw) :
    push e f r handler = (.refused, f) := by
  simp [push, h]

theorem replaced_renders_written (e : Engine S V O) (f : Field S V) (r : Record V O)
    (handler : Handler V) (value : V) (h : handler r.sent f.row = .wrote value)
    (other : value ≠ r.sent) : (push e f r handler).2.row = value := by
  simp only [push, h, folded, ite_eq_right other]
  exact e.written _ _

/-- A value written back as the run read it leaves the row as it stood, as Convex writes nothing
new for it. -/
theorem written_back_keeps_row (e : Engine S V O) (f : Field S V) (r : Record V O)
    (handler : Handler V) (h : handler r.sent f.row = .wrote f.row) (other : f.row ≠ r.sent) :
    (push e f r handler).2.row = f.row :=
  replaced_renders_written e f r handler f.row h other

/-- The answer turns on nothing but the throw, which the handler chooses as Convex's does. -/
theorem answer_says_only_whether_it_threw (e : Engine S V O) (f : Field S V) (r : Record V O)
    (handler : Handler V) :
    (push e f r handler).1 = if handler r.sent f.row = .threw then .refused else .admitted := by
  cases h : handler r.sent f.row <;> simp [push, h]

/-- Two heads on which a handler runs the same give one answer. -/
theorem answer_is_the_runs (e : Engine S V O) (f g : Field S V) (r : Record V O)
    (handler : Handler V) (same : handler r.sent f.row = handler r.sent g.row) :
    (push e f r handler).1 = (push e g r handler).1 := by
  cases h : handler r.sent f.row <;> simp [push, h, ← same]

/-- A write with no record: the value diffed at the head. -/
def hosted (e : Engine S V O) (head : S) (value : V) : S :=
  e.merge head (e.diff (e.render head) value)

omit [DecidableEq V] in
theorem hosted_renders_written (e : Engine S V O) (head : S) (value : V) :
    e.render (hosted e head value) = value :=
  e.written _ _

theorem hosted_is_a_push_without_ops (e : Engine S V O) (head : S) (r : Record V O) (value : V)
    (none : ∀ s, e.merge s r.ops = s) (other : value ≠ r.sent) :
    folded e head r (.wrote value) = hosted e head value := by
  simp [folded, hosted, other, none]

theorem hosted_and_replaced_render_alike (e : Engine S V O) (f : Field S V) (r : Record V O)
    (handler : Handler V) (value : V) (h : handler r.sent f.row = .wrote value)
    (other : value ≠ r.sent) :
    (push e f r handler).2.row = e.render (hosted e f.head value) := by
  rw [replaced_renders_written e f r handler value h other, hosted_renders_written]

/-- An engine whose diff removes what the state held, to count it. -/
def counted : Engine (List Nat) (List Nat) (Nat × List Nat) where
  render s := s
  merge s o := s.drop o.1 ++ o.2
  diff v w := (v.length, w)
  written := by simp

/-- A correction is diffed over the head, so returning it would tell the head's length. -/
theorem a_returned_correction_would_tell :
    counted.diff (counted.render [1]) [9] ≠ counted.diff (counted.render [1, 2]) [9] := by decide

/-- A handler that keeps a locked row's text, writing back what it read, and answers nothing. -/
def keeps : Handler (List Nat) := fun _ read => .wrote read

/-- Were the answer to say whether the run wrote what was sent, this handler's caller would learn
whether the value it sent is the one stored. -/
theorem a_bit_would_confirm_a_guess :
    decide (keeps [7] [7] = .wrote [7]) ≠ decide (keeps [7] [8] = .wrote [7]) := by decide

/-- A handler that writes its argument. -/
def stores : Handler (List Nat) := fun argument _ => .wrote argument

/-- Two devices each fill one empty field: the second's ops merge after the first's. -/
theorem first_writers_both_land :
    let one := push counted ⟨[], []⟩ ⟨(0, [1]), [1]⟩ stores
    let two := push counted one.2 ⟨(0, [2]), [2]⟩ stores
    one.1 = .admitted ∧ two.1 = .admitted ∧ two.2.row = [1, 2] := by decide

/-- A push of a source field and its declared copy, the plain form `plain` of the source: a run
that wrote the source writes the copy from the stored source, and one that left it unwritten keeps
its write `written` of the copy. A run that threw commits nothing. -/
def mirrored {T P Q : Type} (e : Engine S V O) (d : Engine T P Q) (plain : V → P)
    (f : Field S V) (r : Record V O) (handler : Handler V) (copy : T) (written : P) :
    Answer × Field S V × T :=
  match handler r.sent f.row with
  | .threw => (.refused, f, copy)
  | .unwritten => (.admitted, f, hosted d copy written)
  | .wrote _ =>
    let stored := (push e f r handler).2
    (.admitted, stored, hosted d copy (plain stored.row))

theorem mirrored_follows_the_source {T P Q : Type} (e : Engine S V O) (d : Engine T P Q)
    (plain : V → P) (f : Field S V) (r : Record V O) (handler : Handler V) (copy : T)
    (written : P) (value : V) (h : handler r.sent f.row = .wrote value) :
    d.render (mirrored e d plain f r handler copy written).2.2
      = plain (mirrored e d plain f r handler copy written).2.1.row := by
  simp only [mirrored, h]
  exact hosted_renders_written _ _ _

theorem mirrored_without_a_merge {T P Q : Type} (e : Engine S V O) (d : Engine T P Q)
    (plain : V → P) (f : Field S V) (r : Record V O) (handler : Handler V) (copy : T)
    (written : P) (value : V) (h : handler r.sent f.row = .wrote value)
    (same : (push e f r handler).2.row = value) (copied : written = plain value) :
    (mirrored e d plain f r handler copy written).2.2 = hosted d copy written := by
  simp [mirrored, h, same, copied]

theorem mirrored_keeps_a_copy_written_alone {T P Q : Type} (e : Engine S V O) (d : Engine T P Q)
    (plain : V → P) (f : Field S V) (r : Record V O) (handler : Handler V) (copy : T)
    (written : P) (h : handler r.sent f.row = .unwritten) :
    (mirrored e d plain f r handler copy written).2.2 = hosted d copy written := by
  simp [mirrored, h]

theorem mirrored_answers_as_the_push {T P Q : Type} (e : Engine S V O) (d : Engine T P Q)
    (plain : V → P) (f : Field S V) (r : Record V O) (handler : Handler V) (copy : T)
    (written : P) :
    (mirrored e d plain f r handler copy written).1 = (push e f r handler).1 := by
  cases h : handler r.sent f.row <;> simp [mirrored, push, h]

/-- Letters by identity: an edit removes some and adds others. -/
def letters : Engine (List Nat) (List Nat) (List Nat × List Nat) where
  render s := s
  merge s o := s.filter (fun x => !o.1.contains x) ++ o.2
  diff v w := (v, w)
  written s w := by simp

/-- Two devices each type one letter on the empty text: the source holds both, and the copy judged
alone holds only the second's. -/
theorem a_copy_judged_alone_loses_the_merge :
    (push letters ⟨[1], [1]⟩ ⟨([], [2]), [2]⟩ stores).2.row = [1, 2]
      ∧ hosted letters [1] [2] = [2]
      ∧ (mirrored letters letters id ⟨[1], [1]⟩ ⟨([], [2]), [2]⟩ stores [1] [2]).2.2 = [1, 2] := by
  decide

end Embedded.Sent
