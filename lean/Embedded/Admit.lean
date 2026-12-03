/-!
# A held record's admission

What becomes of one pushed record of held fields on the deployment from the moment its call reaches
it until it is answered or refused typed: one state union (`State`) and
one total step (`step`), the machine the deployment's port
(`packages/embedded/src/component/chunked/admit.ts`, performed by `server/heads.ts`) is. The device
decides no part of it: it sends a record once its field is keyed (`docs/spec/fields/log.yaml`,
Unlanded) and takes up the verdicts it is answered.

A record is prepared before its handler runs (`docs/spec/fields/log.yaml`: Prepared; past
the command bound, `docs/spec/fields/kinds.yaml, Commands`), one held field at a time: a field
whose kind is not held is an invariant, a restored pair is rejected
(`docs/spec/fields/merge.yaml, Versioned`), a field whose seed moved off the one the record was
keyed on drops its ops and runs at head (`docs/spec/fields/log.yaml, Unlanded`), and its ops are
checked on `S` (`Head.admit`): a raw row rejects
(`docs/spec/fields/log.yaml, Raw`), a char, item or node another author minted, a tie its writer's
does not spell, two writers under one tie, an index no writer holds, or a key `S` holds is an
invariant, and the fold's own refusal keeps its code (`docs/spec/runtime/limits/fields.yaml,
Depth`). Once it ran it is judged one field at a time: applied when it wrote `render(S + ops)`,
retracted when it kept what it read (`docs/spec/fields/log.yaml, Prepared`; `Embedded/Kept.lean`),
applied with a correction logged after it when it wrote `render(S + ops)` naming by their hosted ids
the rows its ops name by the ids their device minted (`docs/spec/fields/lineage.yaml, Respelled`),
replaced by a correction otherwise (`docs/spec/fields/merge.yaml, Turn`), and a field whose ops
were dropped is never applied: a handler that left it is retracted; a field of a record past an
earlier record's correction in its run whose ops `S` refuses when they are admitted again at its
judge is refused with the code that check refuses with, as preparing refuses it
(`docs/spec/fields/lineage.yaml, Respelled`); its answer names its
verdicts up to the last that is not applied (`docs/spec/fields/merge.yaml, Verdicts`). A record prepared ahead in a shared
run that did not run is prepared again from what it was prepared, and a refusal of a record
prepared ahead of its run is dropped: it is prepared again in its turn, on `S` as the records
before it left it.

An event a state does not take changes nothing and does nothing.

The theorems are what those rules ask of it: a raw row rejects and every authorship, tie or key
case is an invariant (`raw_rejected`, `foreign_invariant`); no record is refused for a moved seed
alone (`moved_unrefused`), and a field whose ops it dropped is never logged applied
(`unkeyed_unapplied`); a record is refused only through the effect that says so
(`refused_by_refuse`); a refusal is
answered or dropped, never left (`refused_resolves`); an answer omits only trailing applied
verdicts and ends at one that is not (`trim_applied`, `trim_last`); every field of a judged
record is logged (`judged_logged`), and one its handler kept is logged retracted, with no
correction (`kept_retracted`); one its handler respelled is corrected and logged applied
(`respelled_applied`); one whose ops `S` refuses again at its judge is answered refused, never
applied or retracted (`again_refused`). `step` is a function, so the outcome is deterministic.
-/

namespace Embedded.Admit

/-- A refusal's typed code (`docs/spec/errors/codes.yaml`): `EMBEDDED_INVARIANT`,
`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`. -/
inductive Code where
  | invariant
  | rejected
  | inadmissible
deriving DecidableEq, Repr

/-- A record's ops on one held field checked on `S`, in the order `Head.admit` decides: the row
holds a value its kind does not take; a span or an item another author minted; a place whose tie
is not its writer's; a placed key's chunk holding another writer under the pusher's tie; an index
no writer holds; an insert, put or node at a key `S` holds; the fold's own refusal; or taken. -/
inductive Check where
  | raw
  | span
  | item
  | untied
  | crowded
  | unnamed
  | held
  | fold (c : Code)
  | taken
deriving DecidableEq, Repr

/-- The code a check refuses with, none when it takes the record. -/
def Check.refusal : Check → Option Code
  | .raw => some .rejected
  | .span | .item | .untied | .crowded | .unnamed | .held => some .invariant
  | .fold c => some c
  | .taken => none

/-- Whether the call trusted its view read on a stale snapshot (Behind), which a refusal's cause
names. -/
inductive View where
  | current
  | stale
deriving DecidableEq, Repr

/-- How preparing a record finds it, before any field: every held field stands at what it was
prepared ahead; its commands pass the bound; or it is prepared fresh. -/
inductive Prep where
  | again
  | over
  | fresh
deriving DecidableEq, Repr

/-- How preparing finds one held field of the record: its kind is not held, its pair is restored,
its pair's seed is not the field's first state (a plain write moved the row before the field
started), or its ops checked on `S`. -/
inductive Fielded where
  | unheld
  | restored
  | moved
  | checked (c : Check) (v : View)
deriving DecidableEq, Repr

/-- What the record's run left of one held field: nothing apart from `render(S + ops)`, what it
read kept where that is not `render(S + ops)`, `render(S + ops)` naming by its hosted id a row the
ops name by the id its device minted, or another value. -/
inductive Wrote where
  | none
  | kept
  | respelled
  | other
deriving DecidableEq, Repr

/-- What the run left of a field whose ops were dropped: `render(S + ops)` is `render(S)`, so a
handler that wrote nothing apart from it kept what it read, and one that wrote anything else is
corrected. -/
def Wrote.unkeyed : Wrote → Wrote
  | .none => .kept
  | .respelled => .other
  | w => w

/-- Which check a refusal names, as its receipt's reason does. -/
inductive Cause where
  | commands
  | unheld
  | restored
  | admit (c : Check) (v : View)
deriving DecidableEq, Repr

/-- A held field's verdict once judged: applied as authored, its ops retracted, replaced by a
correction, or refused `c` where its ops admitted again at its judge are refused. -/
inductive Verdict where
  | applied
  | retracted
  | replaced
  | refused (c : Code)
deriving DecidableEq, Repr

inductive Event where
  /-- The call prepares the record. -/
  | prepare (p : Prep)
  /-- Preparing reaches one of its held fields. -/
  | field (f : Fielded)
  /-- Every held field of it took it. -/
  | ready
  /-- Its handler ran. -/
  | ran
  /-- It did not run (a handler threw, or the run ended before it). -/
  | unrun
  /-- Judging reaches one of its held fields. -/
  | wrote (w : Wrote)
  /-- Judging finds that field's ops, admitted again on `S` as an earlier record's correction
  left it, refused `c`. -/
  | again (c : Code)
  /-- That field's correction is minted. -/
  | corrected
  /-- Every held field of it is judged. -/
  | answer
  /-- The call refuses the record: its receipt. -/
  | reject
  /-- The call drops the refusal of a record prepared ahead of its run. -/
  | drop
deriving DecidableEq, Repr

inductive State where
  /-- Not prepared, or a refusal dropped. -/
  | arrived
  /-- Its held fields are being prepared. -/
  | preparing
  /-- Prepared: its handler is to run. -/
  | prepared
  /-- Prepared ahead, it did not run: `S` holds its ops. -/
  | ahead
  /-- Its handler ran; `vs` its fields judged so far. -/
  | judging (vs : List Verdict)
  /-- A correction is minted for its next field. -/
  | correcting (vs : List Verdict)
  /-- Answered, its verdicts `vs` (final). -/
  | judged (vs : List Verdict)
  /-- Refused `c` by `k`, until the call answers or drops it. -/
  | refused (c : Code) (k : Cause)
  /-- Its receipt refuses it (final). -/
  | rejected (c : Code) (k : Cause)
deriving DecidableEq, Repr

inductive Effect where
  /-- `S` stands without the records prepared ahead that did not run. -/
  | behind
  /-- `S` stands as it did before the record; the call has refused a held record. -/
  | refuse (c : Code) (k : Cause)
  /-- The field's ops, keyed on a seed it is not on, are dropped: `S` stands as it is, and the
  field's judge takes what its run left `unkeyed`. -/
  | unkeyed
  /-- The field's prepared values are held for its judge. -/
  | pend
  /-- The record's prepared values go to its run. -/
  | ready
  /-- What it was prepared ahead goes to its run again. -/
  | reuse
  /-- The field's record is logged with its verdict. -/
  | log (v : Verdict)
  /-- A correction from what the handler wrote. -/
  | correct
  /-- The record's answer names `vs`. -/
  | answer (vs : List Verdict)
  /-- The receipt refuses `c`, naming `k`: every held field answered refused. -/
  | reject (c : Code) (k : Cause)
deriving DecidableEq, Repr

/-- docs/spec/fields/merge.yaml, Verdicts: the verdicts up to the last that is not applied. -/
def trim (vs : List Verdict) : List Verdict :=
  (vs.reverse.dropWhile (· == .applied)).reverse

def refusing (c : Code) (k : Cause) : State × List Effect := (.refused c k, [.refuse c k])

/-- One held field as preparing finds it. -/
def fielded : Fielded → State × List Effect
  | .unheld => refusing .invariant .unheld
  | .restored => refusing .rejected .restored
  | .moved => (.preparing, [.unkeyed])
  | .checked c v =>
    match c.refusal with
    | some code => refusing code (.admit c v)
    | none => (.preparing, [.pend])

def step : State → Event → State × List Effect
  | .arrived, .prepare .fresh | .ahead, .prepare .fresh => (.preparing, [.behind])
  | .arrived, .prepare .over | .ahead, .prepare .over =>
    (.refused .inadmissible .commands, [.behind, .refuse .inadmissible .commands])
  | .ahead, .prepare .again => (.prepared, [.reuse])
  | .preparing, .field f => fielded f
  | .preparing, .ready => (.prepared, [.ready])
  | .prepared, .ran => (.judging [], [])
  | .prepared, .unrun => (.ahead, [])
  | .judging vs, .wrote .none => (.judging (vs ++ [.applied]), [.log .applied])
  | .judging vs, .wrote .kept => (.judging (vs ++ [.retracted]), [.log .retracted])
  | .judging vs, .wrote .respelled => (.judging (vs ++ [.applied]), [.correct, .log .applied])
  | .judging vs, .wrote .other => (.correcting vs, [.correct])
  | .judging vs, .again c => (.judging (vs ++ [.refused c]), [.log (.refused c)])
  | .correcting vs, .corrected => (.judging (vs ++ [.replaced]), [.log .replaced])
  | .judging vs, .answer => (.judged vs, [.answer (trim vs)])
  | .refused c k, .reject => (.rejected c k, [.reject c k])
  | .refused _ _, .drop => (.arrived, [])
  | s, _ => (s, [])

/-! ## Laws -/

theorem raw_rejected (v : View) : fielded (.checked .raw v) = refusing .rejected (.admit .raw v) :=
  rfl

/-- docs/spec/fields/log.yaml, Raw; Head.admit: authorship, ties and held keys are invariants. -/
theorem foreign_invariant (c : Check) (v : View)
    (h : c = .span ∨ c = .item ∨ c = .untied ∨ c = .crowded ∨ c = .unnamed ∨ c = .held) :
    fielded (.checked c v) = refusing .invariant (.admit c v) := by
  rcases h with rfl | rfl | rfl | rfl | rfl | rfl <;> rfl

theorem fielded_refused (f : Fielded) (c : Code) (k : Cause) (h : (fielded f).1 = .refused c k) :
    Effect.refuse c k ∈ (fielded f).2 := by
  cases f with
  | checked ch v =>
    cases ch <;> (try rename_i x; cases x) <;> simp [fielded, Check.refusal, refusing] at h ⊢ <;>
      rcases h with ⟨rfl, rfl⟩ <;> simp
  | _ => simp_all [fielded, refusing]

/-- A record is refused only through a `refuse` effect naming its code and cause. -/
theorem refused_by_refuse (s : State) (e : Event) (c : Code) (k : Cause)
    (h : ∀ c' k', s ≠ .refused c' k') (h' : (step s e).1 = .refused c k) :
    Effect.refuse c k ∈ (step s e).2 := by
  cases s <;> cases e <;> (try rename_i x; cases x) <;>
    first
    | (simp_all [step]; done)
    | exact fielded_refused _ c k h'
    | simp_all [step, fielded, refusing]

/-- docs/spec/fields/log.yaml, Unlanded: no record is refused for a moved seed alone. -/
theorem moved_unrefused (s : State) (c : Code) (k : Cause) (h : ∀ c' k', s ≠ .refused c' k') :
    (step s (.field .moved)).1 ≠ .refused c k := by
  cases s <;> simp_all [step, fielded]

/-- A field whose ops were dropped is never logged applied: a handler that left it is retracted,
one that wrote it is corrected. -/
theorem unkeyed_unapplied (vs : List Verdict) (w : Wrote) :
    Effect.log .applied ∉ (step (.judging vs) (.wrote w.unkeyed)).2 := by
  cases w <;> simp [step, Wrote.unkeyed]

/-- A refusal is answered by its receipt or dropped to be prepared again; nothing else moves it. -/
theorem refused_resolves (c : Code) (k : Cause) (e : Event) :
    (step (.refused c k) e).1 = .rejected c k ∨ (step (.refused c k) e).1 = .arrived ∨
      step (.refused c k) e = (.refused c k, []) := by
  cases e <;> simp [step]

theorem dropped (ws : List Verdict) :
    ∃ n, ws = List.replicate n .applied ++ ws.dropWhile (· == .applied) := by
  induction ws with
  | nil => exact ⟨0, rfl⟩
  | cons x xs ih =>
    cases x with
    | applied =>
      obtain ⟨n, hn⟩ := ih
      exact ⟨n + 1, by simp [List.replicate_succ]; exact hn⟩
    | retracted | replaced | refused _ => exact ⟨0, by simp⟩

theorem dropped_head (ws : List Verdict) (v : Verdict)
    (h : (ws.dropWhile (· == .applied)).head? = some v) : v ≠ .applied := by
  induction ws with
  | nil => simp at h
  | cons x xs ih =>
    cases x with
    | applied => exact ih (by simpa [List.dropWhile_cons] using h)
    | retracted | replaced | refused _ => simp at h; subst h; simp

/-- An answer omits only trailing applied verdicts. -/
theorem trim_applied (vs : List Verdict) :
    ∃ n, vs = trim vs ++ List.replicate n .applied := by
  obtain ⟨n, hn⟩ := dropped vs.reverse
  refine ⟨n, ?_⟩
  have := congrArg List.reverse hn
  simp only [List.reverse_reverse, List.reverse_append, List.reverse_replicate] at this
  simpa [trim] using this

/-- An answer that names any verdict ends at one that is not applied. -/
theorem trim_last (vs : List Verdict) (v : Verdict) (h : (trim vs).getLast? = some v) :
    v ≠ .applied := by
  simp only [trim, List.getLast?_reverse] at h
  exact dropped_head _ v h

/-- Every field a record is judged on is logged: a judge's step logs, corrects, or rolls back. -/
theorem judged_logged (vs : List Verdict) (w : Wrote) :
    (∃ v, Effect.log v ∈ (step (.judging vs) (.wrote w)).2) ∨
      (step (.judging vs) (.wrote w)).2 = [.correct] := by
  cases w <;> simp [step]

/-- docs/spec/fields/log.yaml, Prepared: a field its handler kept is logged retracted, uncorrected. -/
theorem kept_retracted (vs : List Verdict) :
    step (.judging vs) (.wrote .kept) = (.judging (vs ++ [.retracted]), [.log .retracted]) :=
  rfl

/-- docs/spec/fields/lineage.yaml, Respelled: a field its handler wrote as authored, naming the rows
the call found by their hosted ids, is corrected and logged applied. -/
theorem respelled_applied (vs : List Verdict) :
    step (.judging vs) (.wrote .respelled) =
      (.judging (vs ++ [.applied]), [.correct, .log .applied]) :=
  rfl

/-- docs/spec/fields/lineage.yaml, Respelled: a field whose ops `S` refuses when they are admitted
again at its judge is logged and answered refused with that code, as preparing refuses it: never
applied, and never retracted as if its handler kept what it read. -/
theorem again_refused (vs : List Verdict) (c : Code) :
    step (.judging vs) (.again c) = (.judging (vs ++ [.refused c]), [.log (.refused c)]) :=
  rfl

/-- A final record takes no event. -/
theorem final_rests (e : Event) (vs : List Verdict) (c : Code) (k : Cause) :
    step (.judged vs) e = (.judged vs, []) ∧ step (.rejected c k) e = (.rejected c k, []) := by
  cases e <;> (try rename_i x; cases x) <;> simp [step]

end Embedded.Admit
