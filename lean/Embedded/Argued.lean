/-!
# A field row's argument hand-off gated by the caller's capability

The model of the capability that gates the hand-off of a collaborative field's head value into a
run's declared argument (fields/log.yaml, Needed, Reads). A record's field row names a field and
the argument its run reads it as; the deployment reads the field's head and hands it into that
argument before the run (fields/log.yaml, Prepared), so a member whose field another writer moved
is handed the current head and rebases its edit over it (Reads, Hold). On the deployment today
nothing checks that the caller may read the field, so a record naming a field its caller cannot
read has that field's head handed into an argument its handler can store or throw: a cross-field
disclosure (principles.yaml, Authorization).

The gate serves two kinds of row, and sits before the read for each: a field-log row in
`Bases.authored` before the `based` read, and a held row in `Push.prepare`, per row, before `#open`
(`chunked/push.ts`) — `gone`, `restored`, `replaced` (rekey) and the render all follow `#open`,
which has no other caller. A held row's read feeds three channels, so a gate after it closes none:
`prepared.argued` hands the head into the argument (the same disclosure), `#stale` compares the head
with the argument as sent and answers `stale` or files (an equality oracle: a cap-less caller learns
whether a foreign field equals its guess, the value never handed), and the ops are judged against
the head (refusal codes and the rekey answer reveal its structure). The gate's decision reads only
the cap, never the head (`foreign_hides_head`), so it closes all three.

Two held-row subtleties (E1):

- **The own exemption is from the run's taken inserts, never the record's claim.** `#born` is filled
  from `#inserted`, which `crossing.ts` seeds from the record's claimed `inserts` before anything
  runs, so taking `own` from it lets the client name its own exemption. Exempt only ids a run in this
  push actually took; a row this record is about to insert has no head, so it needs no exemption.
- **A no-argument write to an absent field holds no capability** (disclosure.yaml, Absent: it is
  written under none). Two devices each adding the first tag, or the first increment, to an absent
  optional field: the second holds no cap and the field now has a head. Refusing the whole call
  would drop its plain writes, where it should merge. Nothing was handed by that row (no argument),
  so a cap-less held row with no argument on a started field is answered the existing rekey
  (`Transport.REKEY`) before the head is read, not `EMBEDDED_REJECTED`: it reveals only that the
  field exists, a member gets a cap from a page and resends, and a stranger never does (its wait
  ends by Unshown's refusal). Conditional on the device's rekey path handling a field it never saw;
  if it does not, these rows stay ungated and the op-judgment codes are a residual.

`mutations/admission.yaml`, Based says "A record is never refused for them" (the cap and bound); that
rule changes with this gate, which refuses a record for a missing or foreign cap.

A design that hands only a value the caller's cap is minted over closes the disclosure but does not
converge: a current member saving a field another writer typed has a stale digest, so it renews
forever as the head keeps moving, and one unanswered push blocks every later write (principles.yaml,
NoLoss). So the head is handed to a cap-holder, and the application refuses one no longer entitled
(principles.yaml, Authorization: a mutation checks access again). The gate (coordinator and E1,
2026-12-24):

- **No verifying cap of the named field, and not the caller's own insert**: refuse
  `EMBEDDED_REJECTED` before the read; the device keeps the call as a rejected revision. A caller
  never disclosed the field (a cross-field attacker, or a member adding an optional field another
  writer started while it held the field absent, disclosure.yaml, Absent) never reaches the head.
  The deployment cannot tell the two apart, so the honest second filler of an empty optional field
  is refused and kept, as an upsert is (coordinator, 2026-12-24); the rule says so.
- **Verifying cap within the bound** (`disclosed === digest(head without the record's own ops)` and
  `headAt ≤ upTo`): the caller holds this value. Hand the head; the handler's own errors stand
  (principles.yaml, Convex).
- **A verifying cap past the bound, or the caller's own insert another writer has since written**
  (a split push): hand the head so a member still writing rebases, guarded — the run commits only
  where it wrote the named field from that argument, else the record is refused `EMBEDDED_REJECTED`
  committing nothing, and every error after the hand-off (in a record with any guarded row) is a
  plain `EMBEDDED_REJECTED` carrying no handler data and no `argued` digests. The commit rests on
  the application refusing a removed member's write (`appAllows`), stated in the spec and app docs.
- **No head**, or an own insert nobody wrote since (its own value): no cap needed.

So the head reaches a caller only as a value it holds (within the bound) or as one it wrote into
the named field as a member the application allows; a caller the application refuses, or one the
deployment refuses for no cap, never observes it.

The code takes the guarded path for every argument it hands a value other than the one sent, a
caller within the bound included, and reads `wroteNamed` as: a handler wrote the named field and
left it holding the handed value, in a row it kept (fields/log.yaml, Contained). Both are stricter
than `before`, so `before_discloses_only_entitled` still holds of it.

Two measurements the code must honour (E1):

1. The digest compares against the head **without the record's own ops** — for a field-log row the
   row value with other writers' unfolded log entries folded in (bases.ts, `#moved`, `through`) but
   not this record's edit, which is `render(S)`; comparing against the handed value `render(S + ops)`
   never matches a real edit, so every edit would take the guarded path.
2. The commit of a guarded row is only the named write-back (condition 1): a handler that returns
   quietly for a non-member (`return null`) but copied the argument into another field commits
   nothing, since it did not write the named field from that argument.
-/

namespace Embedded.Argued

/-- A capability as a disclosure mints it: the caller and field it was minted for, the digest of the
head it was shown (the head without the caller's own ops), and the bound past which it reads nothing. -/
structure Cap where
  identity : Nat
  field : Nat
  disclosed : Nat
  upTo : Nat
deriving DecidableEq, Repr

/-- A record's field row at the hand-off. `head` is the field's head without the record's own ops
(`render(S)`, absent when the field has none) at position `headAt`. `born` is the value the caller's
insert seeded, where `ownInsert`. `wroteNamed` is whether the run wrote the named field from that
argument. `appAllows` is whether the application's handler authorizes the write (principles.yaml,
Authorization). -/
structure Row where
  caller : Nat
  field : Nat
  head : Option Nat
  headAt : Nat
  born : Option Nat
  cap : Option Cap
  /-- The run in this push actually took this insert (`inserts.taken`), never the record's claimed
  `inserts`, which the client chooses. -/
  ownInsert : Bool
  /-- The row names an argument its run reads the field as (a declared hand-off). A row with no
  argument is a plain op write, nothing handed. -/
  hasArgument : Bool
  wroteNamed : Bool
  appAllows : Bool
deriving DecidableEq, Repr

/-- The cap verifies for this row's caller and field: a disclosure minted it for them. -/
def Row.verifyingCap (r : Row) : Bool :=
  match r.cap with
  | some c => c.identity = r.caller && c.field = r.field
  | none => false

/-- The caller holds the exact head within the bound: the cap verifies, its `disclosed` is the head
(without the record's own ops), and the head stands within `upTo` — the value digest beside the
position. -/
def Row.withinBound (r : Row) : Bool :=
  match r.cap, r.head with
  | some c, some v => c.identity = r.caller && c.field = r.field && c.disclosed = v && r.headAt ≤ c.upTo
  | _, _ => false

/-- The caller inserted the row and nothing has been written since: its head is the value it
seeded, checked by digest as a cap is. -/
def Row.ownFresh (r : Row) : Bool := r.ownInsert && (r.head = r.born)

/-- The hand-off and run takes the guarded path: a verifying cap past the bound, or the caller's own
insert another writer has since written (not fresh). -/
def Row.guarded (r : Row) : Bool := !r.ownFresh && !r.withinBound && (r.verifyingCap || r.ownInsert)

/-- What became of the record at the hand-off and run. -/
inductive Ran where
  /-- The field had no head: the run proceeds, nothing handed. -/
  | noHead
  /-- No cap and not own: refused before the read and kept as a rejected revision; the head was
  not read. -/
  | refusedBeforeRead
  /-- Own-fresh: the caller's own value stood. -/
  | handedOwn
  /-- Within the bound: the head, which the caller holds, was handed and committed. -/
  | handedHeld
  /-- Guarded, the run wrote the named field and the application allowed it: the head committed. -/
  | committedHead
  /-- Guarded, the run did not write the named field, or the application refused: a plain
  `EMBEDDED_REJECTED` carrying no handler data, committing nothing. -/
  | plainRefused
  /-- A cap-less held row with no argument on a field that has a value: answered the existing rekey
  before the head is read. It reveals one bit — that the field has a value — nothing of the value or
  its shape; a member re-pages and resends, a stranger never does. -/
  | rekeyed
  /-- A no-argument write (a tag add, an increment) by a caller that holds a cap or inserted the row:
  nothing is handed, so it proceeds as today and keeps the handler's own errors (principles.yaml,
  Convex). -/
  | proceeded
deriving DecidableEq, Repr

/-- Whether the field's head could reach the caller. -/
def Ran.observesHead : Ran → Bool
  | .handedHeld => true
  | .committedHead => true
  | _ => false

/-- The deployment today: the head is always handed, so a handler may commit it anywhere. -/
def today (r : Row) : Ran := if r.head = none then .noHead else .committedHead

/-- A post-run check: the head is handed and the run refused where the caller may not read it, but
the throw returned the head. -/
def after (r : Row) : Ran := today r

/-- The design. `head = none` means the field has no value at all; a never-edited inserted field is
unstarted but its value sits in the row (log.yaml, Born), so it has a head here and is gated (E1's
fix 1). A no-argument row hands nothing, so a cap-holder proceeds as today (E1's fix 2). -/
def before (r : Row) : Ran :=
  match r.head with
  | none => .noHead
  | some _ =>
    if r.hasArgument then
      if r.ownFresh then .handedOwn
      else if r.withinBound then .handedHeld
      else if r.verifyingCap || r.ownInsert then
        if r.wroteNamed && r.appAllows then .committedHead else .plainRefused
      else .refusedBeforeRead
    else
      if r.verifyingCap || r.ownInsert then .proceeded
      else .rekeyed

/-- A cross-field attacker, or a member adding an optional field another writer started: no cap, not
its own insert. It is refused before the read and kept, never reaching the head. -/
def foreign : Row where
  caller := 1; field := 7; head := some 42; headAt := 5; born := none; cap := none
  ownInsert := false; hasArgument := true; wroteNamed := true; appAllows := true

/-- A member removed since its last page: its cap verifies, but the application refuses its write. -/
def removed : Row where
  caller := 1; field := 7; head := some 99; headAt := 5; born := none
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }
  ownInsert := false; hasArgument := true; wroteNamed := true; appAllows := false

/-- A current member saving a field another writer typed: its cap verifies though its digest is
stale (a plain write moved the value within the position bound, feeds.yaml, Renewed), it wrote the
named field, and the application allows it. -/
def member : Row where
  caller := 1; field := 7; head := some 99; headAt := 5; born := none
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }
  ownInsert := false; hasArgument := true; wroteNamed := true; appAllows := true

/-- A guarded caller whose handler returned without writing the named field from the argument
(condition 1): it commits nothing, even though the application allowed the call. -/
def quiet : Row where
  caller := 1; field := 7; head := some 99; headAt := 5; born := none
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }
  ownInsert := false; hasArgument := true; wroteNamed := false; appAllows := true

/-- An honest member whose cap is minted over the head within the bound: it holds the exact value. -/
def honest : Row where
  caller := 1; field := 7; head := some 42; headAt := 5; born := none
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }
  ownInsert := false; hasArgument := true; wroteNamed := true; appAllows := true

/-- A row this run inserted that another writer has since written (a split push): own, but not fresh
(the head is not the born value). It takes the guarded path, not a refusal (condition 4b). -/
def split : Row where
  caller := 1; field := 7; head := some 99; headAt := 5; born := some 42; cap := none
  ownInsert := true; hasArgument := true; wroteNamed := true; appAllows := true

/-- A field with no head. -/
def absent : Row where
  caller := 1; field := 7; head := none; headAt := 0; born := none; cap := none
  ownInsert := false; hasArgument := false; wroteNamed := false; appAllows := false

/-- Two devices each add the first tag to an absent optional field: the second holds no cap, the
field now has a head, and its row carries no argument (a plain op write). -/
def concurrentAdd : Row where
  caller := 1; field := 7; head := some 42; headAt := 5; born := none; cap := none
  ownInsert := false; hasArgument := false; wroteNamed := true; appAllows := true

/-- A current member's tag add or increment, no argument, its cap past the bound as soon as another
writer touched the field: nothing is handed, so it proceeds as today, not the guarded branch. -/
def tagAdd : Row where
  caller := 1; field := 7; head := some 99; headAt := 5; born := none
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }
  ownInsert := false; hasArgument := false; wroteNamed := true; appAllows := true

/-- Today commits the head of a field its caller never held: a disclosure. -/
theorem today_discloses : ¬ foreign.verifyingCap ∧ (today foreign).observesHead :=
  ⟨by decide, by decide⟩

/-- A post-run refusal still returns the head through the error. -/
theorem after_discloses : ¬ foreign.verifyingCap ∧ (after foreign).observesHead := ⟨by decide, by decide⟩

/-- A caller with no cap of a field it did not insert is refused before the read and observes
nothing of the head: the cross-field attack is closed. The honest second filler of an empty optional
field is refused and kept, as an upsert is (condition 4a, coordinator's ruling). -/
theorem foreign_refused : before foreign = .refusedBeforeRead ∧ ¬ (before foreign).observesHead :=
  ⟨by decide, by decide⟩

/-- A removed member, its cap verifying, is handed the head but the application refuses its write, so
a plain refusal answers and it observes nothing — no handler data, no commit. -/
theorem removed_silent : before removed = .plainRefused ∧ ¬ (before removed).observesHead :=
  ⟨by decide, by decide⟩

/-- A guarded caller whose handler did not write the named field from the argument commits nothing,
even if the application allowed it: a quiet `return null` with a copy elsewhere leaks nothing
(condition 1). -/
theorem quiet_commits_nothing : before quiet = .plainRefused ∧ ¬ (before quiet).observesHead :=
  ⟨by decide, by decide⟩

/-- A current member saving over another writer, its digest stale though its position is within the
bound, takes the guarded path (the digest, not the position, decides it), and its save commits: the
convergence the digest-only design lacked (principles.yaml, NoLoss). -/
theorem member_converges :
    member.verifyingCap ∧ member.withinBound = false ∧ before member = .committedHead :=
  ⟨by decide, by decide, by decide⟩

/-- An honest member within the bound holds the exact value and commits, relying on no application
check. -/
theorem honest_within : honest.withinBound ∧ before honest = .handedHeld := ⟨by decide, by decide⟩

/-- A row the run inserted that another writer has since written takes the guarded path, not a
refusal or a sent-argument hand-off (condition 4b). -/
theorem split_guarded : split.guarded ∧ before split = .committedHead := ⟨by decide, by decide⟩

/-- A field with no head is handed nothing, needing no cap. -/
theorem absent_ok : before absent = .noHead := by decide

/-- An honest concurrent add of an optional field, no cap and no argument, is answered the rekey,
not a refusal, so its plain writes merge (coordinator, 2026-12-24), and it observes nothing of the
head. -/
theorem concurrent_add_rekeys :
    before concurrentAdd = .rekeyed ∧ ¬ (before concurrentAdd).observesHead := ⟨by decide, by decide⟩

/-- A current member's no-argument tag add, its cap past the bound, proceeds as today and is not
refused (E1's fix 2): nothing is handed by a row with no argument. -/
theorem tag_add_proceeds : before tagAdd = .proceeded := by decide

/-- The gate's refusal of a cap-less, non-own caller does not depend on the head: for any head
value the outcome is the same, so the caller learns nothing of the head — not its value, and not
whether it equals a guess (the held-row `#stale` equality oracle E1 found). The read that would feed
every channel never runs. -/
theorem foreign_hides_head (u v : Nat) :
    before { foreign with head := some u } = before { foreign with head := some v } := by
  unfold before Row.ownFresh Row.withinBound Row.verifyingCap
  simp [foreign]

/-- The disclosure is closed: the head could reach the caller only within the bound (a value it
holds) or as a guarded member who wrote the named field and whom the application allowed. A caller
with no cap, or one the application refuses, never observes the head. -/
theorem before_discloses_only_entitled {r : Row} (h : (before r).observesHead) :
    r.withinBound ∨ (r.wroteNamed ∧ r.appAllows) := by
  have hc : before r = .handedHeld ∨ before r = .committedHead := by
    cases hb : before r with
    | handedHeld => exact Or.inl rfl
    | committedHead => exact Or.inr rfl
    | _ => rw [hb] at h; exact absurd h (by simp [Ran.observesHead])
  unfold before at hc
  split at hc
  · rcases hc with h1 | h1 <;> exact absurd h1 (by simp)
  · split at hc
    · split at hc
      · rcases hc with h1 | h1 <;> exact absurd h1 (by simp)
      · split at hc
        · next hw => exact Or.inl hw
        · split at hc
          · split at hc
            · next ha => exact Or.inr ((Bool.and_eq_true _ _).mp ha)
            · rcases hc with h1 | h1 <;> exact absurd h1 (by simp)
          · rcases hc with h1 | h1 <;> exact absurd h1 (by simp)
    · split at hc
      · rcases hc with h1 | h1 <;> exact absurd h1 (by simp)
      · rcases hc with h1 | h1 <;> exact absurd h1 (by simp)

/-- What a run made of the named field, as a function of the value it was handed. -/
inductive Run where
  | threw (error : Nat)
  | unwritten
  | wrote
deriving DecidableEq, Repr

inductive Answer where
  | threw (error : Nat)
  | committed
  | wrote (value : Nat)
  | refused
deriving DecidableEq, Repr

/-- A run that stands: handed `value`, with no comparison of it. -/
def stands (run : Run) (value : Nat) : Answer :=
  match run with
  | .threw error => .threw error
  | .unwritten => .committed
  | .wrote => .wrote value

/-- A record's first push, its argument `sent` and the field's head `head` (fields/log.yaml,
Contained): handed nothing, it runs on `sent` alone, and only a write of the field where the head
differs is answered `stale` (`none`), to be sent again prepared. -/
def first (run : Nat → Run) (sent head : Nat) : Option Answer :=
  match run sent with
  | .wrote => if sent = head then some (.wrote head) else none
  | other => some (stands other sent)

/-- The answer of its prepared push: the run as sent first, which stands unless it writes the field;
only then the run handed the head, refused unless it writes it too. -/
def answered (run : Nat → Run) (sent head : Nat) : Answer :=
  match run sent with
  | .wrote =>
    match run head with
    | .wrote => .wrote head
    | _ => .refused
  | other => stands other sent

/-- The values a prepared push's handler runs on, in order: a caller reads how many there were in
how long its answer takes, and on a development deployment in what it logs. -/
def runs (run : Nat → Run) (sent head : Nat) : List Nat :=
  [sent, if run sent = .wrote then head else sent]

/-- A handler that writes the named field for no value, an application refusing a removed member by
a throw among them, answers a first push the same whatever the head, after one run. -/
theorem first_hides_head (run : Nat → Run) (h : ∀ value, run value ≠ .wrote) (guess u v : Nat) :
    first run guess u = first run guess v := by
  unfold first
  split
  · next w => exact absurd w (h guess)
  · rfl

/-- And a prepared one the same: its caller cannot test a guess of the field by choosing the
argument. -/
theorem refusing_hides_head (run : Nat → Run) (h : ∀ value, run value ≠ .wrote) (guess u v : Nat) :
    answered run guess u = answered run guess v := by
  unfold answered
  split
  · next w => exact absurd w (h guess)
  · rfl

/-- Nor do a prepared push's runs turn on the head, so neither does the time its answer takes. -/
theorem runs_hide_head (run : Nat → Run) (h : ∀ value, run value ≠ .wrote) (guess u v : Nat) :
    runs run guess u = runs run guess v := by
  simp [runs, h guess]

end Embedded.Argued
