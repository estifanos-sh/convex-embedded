/-!
# A page's answer

What becomes of one held page's watch answer from the moment the deployment builds it until the
device has taken it up, held it, or read the page again: one state union (`State`) and one total
step (`step`), the machine the deployment's port (`packages/embedded/src/server/pages.ts`) and the
device's (`crates/remote/src/driver/pages.rs`) both are. The deployment builds a `rows` read's
answer from what its run found (`docs/spec/sync/pages.yaml`: Watch, Owed, Known; the answer
`split`, a refusal, `holds`, or rows with their part standing or whole); the device sees its
watch's latest answer against what the page holds (Watch: a watch naming another span is replaced,
one naming other rows waits for the read subscribed again unless its answer changes nothing; the
push fence, Applied; the open, which lands its pages or is watched again), fetches it and takes it
up (Watch, Owed, Untaken; `docs/spec/queries/watches.yaml`, StoreRefused); the store lands the
write, takes nothing of it, or refuses it (Untaken, StoreRefused).

An event a state does not take changes nothing and does nothing, as a stale answer the lane's
table of watches drops.

The theorems are what `docs/spec/sync/pages.yaml`, Watch and Untaken ask of it: an answer the device
fetches is taken up, held, or has the page watched or read again, never dropped
(`taken_kept`); an answer seen through a watch naming other rows is never held as the page's
(`drifted_rewatched`); a split re-runs the page (`split_reruns`); a write the store took nothing of
or refused leaves the page read again or watched, never taken (`untaken_reread`); and the
deployment answers `holds` exactly when its run found nothing to carry (`holds_same`). `step` is a
function, so the outcome is deterministic.
-/

namespace Embedded.Pages

/-- What a `rows` read's run found, in the order the deployment's facts decide: its tiling held
other than one read piece (Known; queries/pagination.yaml, Spent); its run was refused; the read
carried an owed count (Owed); its run ended past another row than the span's end; it carries
nothing the read does not name; it carries rows with its part standing; or its part moved. -/
inductive Read where
  | pieces
  | refused
  | owed
  | moved
  | same
  | rows
  | whole
deriving DecidableEq, Repr

/-- A rows answer's part: standing, or carried whole. -/
inductive Part where
  | stands
  | whole
deriving DecidableEq, Repr

/-- What the deployment answers a page's watch (Watch). -/
inductive Answer where
  | split
  | refused
  | holds
  | rows (p : Part)
deriving DecidableEq, Repr

/-- How a page's watch stands to the page when its latest answer is seen, in the order the device
decides (Watch): it names another span, part, owed count or bound; it names other rows and is the
open, or its answer is one it took; it holds no answer it has not taken; its answer came before
the newest push the session's results reach (Applied); it is the open, naming the page; it names
other rows; or it names the page's rows. -/
inductive Seen where
  | off
  | drifted
  | taken
  | fenced
  | opened
  | drifts
  | names
deriving DecidableEq, Repr

/-- Whether the watch an answer was fetched through names the page's rows. -/
inductive Rel where
  | drifts
  | names
deriving DecidableEq, Repr

/-- What a fetched answer names against the page, in the order the device compares
(watches.yaml, StoreRefused; Owed; Watch): the rows and part the store refused of the page; other
rows than those, the store having refused the page; what the page holds (for a refusal: a
refusal the page holds owed, reported again only for another reason); or anything else. -/
inductive Names where
  | refused
  | refusing
  | held
  | other
deriving DecidableEq, Repr

inductive Event where
  /-- The deployment runs the watch's `rows` read. -/
  | read (r : Read)
  /-- The device sees the watch's latest answer. -/
  | see (s : Seen)
  /-- The device fetched the answer `a`, naming `n` against the page. -/
  | take (a : Answer) (n : Names)
  /-- The fetched answer names rows its page's fingerprints cannot read. -/
  | desync
  /-- The session's results reach the push the page waits on. -/
  | reach
  /-- The page's watch is subscribed again naming what the page holds. -/
  | watch
  /-- The open's result lands as its pages' answers. -/
  | lands
  /-- The page's re-run answers. -/
  | ran
  /-- The store lands the page's write. -/
  | land
  /-- The store takes nothing of the write: the page it replaced is held again. -/
  | untake
  /-- The store refuses the page's write the first time: the page is cleared and read again. -/
  | discard
  /-- The store refuses the page's write again: it holds the refused rows. -/
  | refuse
deriving DecidableEq, Repr

inductive State where
  /-- Its watch stands, no answer to take. -/
  | watched
  /-- Its watch's latest answer has arrived, not yet seen. -/
  | answered
  /-- The answer is fetched through a watch that names the page's rows or not. -/
  | fetched (r : Rel)
  /-- Its answer waits on the push fence. -/
  | fenced
  /-- Its watch is to be subscribed again. -/
  | rewatch
  /-- Its open's answer is handed to the open's landing. -/
  | reopened
  /-- It is to be read again. -/
  | rerun
  /-- Its fetched answer could not be read: the store refuses its page. -/
  | desynced
  /-- An answer taken up: its write is queued (Untaken). -/
  | staged
deriving DecidableEq, Repr

/-- How a taken answer finds its page: standing, its part and what it says kept, or asked, its
answer replacing them. -/
inductive Kept where
  | standing
  | asked
deriving DecidableEq, Repr

inductive Effect where
  /-- The deployment answers the watch `a`. -/
  | answer (a : Answer)
  | rewatch
  /-- The page waits on the push fence. -/
  | fence
  | reopen
  /-- The page's store refusal is let go of. -/
  | unrefuse
  /-- Its follows' moves are let go of (fields/feeds.yaml, Tail). -/
  | unfollow
  /-- Its watch took the answer. -/
  | took
  /-- Its part is no longer live (queries/pagination.yaml, Complete). -/
  | lapse
  | rerun
  | desync
  /-- The watch answered what the page holds. -/
  | held
  /-- The watch answered what the store holds of its refused page. -/
  | stands
  /-- Its refusal is reported again, when its reason is another (Owed). -/
  | report
  /-- The page holds other rows than its watch names: watched again. -/
  | drift
  /-- The subscription's answer is settled. -/
  | settle
  | take (k : Kept)
  | watch
  | stage
  | stood
  | rehold
  | discard
  | refusing
deriving DecidableEq, Repr

/-- docs/spec/sync/pages.yaml, Watch, Owed, Known: an owed read, a moved end or other than one
read piece is `split`; nothing to carry is `holds`. -/
def Read.answer : Read → Answer
  | .pieces | .owed | .moved => .split
  | .refused => .refused
  | .same => .holds
  | .rows => .rows .stands
  | .whole => .rows .whole

def Part.kept : Part → Kept
  | .stands => .standing
  | .whole => .asked

/-- What a page whose watch names other rows also does once its answer is held. -/
def Rel.drift : Rel → List Effect
  | .drifts => [.drift]
  | .names => []

/-- docs/spec/sync/pages.yaml, Watch, Owed; docs/spec/queries/watches.yaml, StoreRefused: a split
reads the page again; an answer that changes nothing the page holds is held, through a watch
naming other rows only when it carries the rows (a bare `holds` waits for the read subscribed
again); a refused page's answer naming its refused rows stands, any other reads it again. -/
def taken : Rel → Answer → Names → State × List Effect
  | _, .split, _ => (.rerun, [.unfollow, .took, .lapse, .rerun])
  | .drifts, .holds, _ => (.rewatch, [.rewatch])
  | .names, .holds, _ => (.watched, [.unrefuse, .held, .settle])
  | r, .refused, .held => (.watched, [.unrefuse, .report, .held] ++ r.drift ++ [.settle])
  | _, .refused, _ => (.staged, [.unrefuse, .take .asked])
  | _, .rows _, .refused => (.watched, [.took, .stands, .settle])
  | _, .rows _, .refusing => (.rerun, [.unrefuse, .unfollow, .lapse, .rerun, .settle])
  | r, .rows _, .held => (.watched, [.held] ++ r.drift ++ [.settle])
  | _, .rows p, .other => (.staged, [.take p.kept])

/-- docs/spec/sync/pages.yaml, Watch, Applied. -/
def seen : Seen → State × List Effect
  | .off | .drifted => (.rewatch, [.rewatch])
  | .taken => (.watched, [])
  | .fenced => (.fenced, [.fence])
  | .opened => (.reopened, [.reopen])
  | .drifts => (.fetched .drifts, [])
  | .names => (.fetched .names, [])

def step : State → Event → State × List Effect
  | .watched, .read r => (.answered, [.answer r.answer])
  | .answered, .see s => seen s
  | .fetched r, .take a n => taken r a n
  | .fetched .drifts, .desync => (.rewatch, [.rewatch])
  | .fetched .names, .desync => (.desynced, [.unfollow, .took, .lapse, .desync])
  | .fenced, .reach => (.answered, [])
  | .rewatch, .watch | .reopened, .watch => (.watched, [.watch])
  | .reopened, .lands | .rerun, .ran => (.staged, [.stage])
  | .staged, .land => (.watched, [.stood])
  | .staged, .untake => (.rerun, [.rehold, .lapse, .rerun])
  | .staged, .discard | .desynced, .discard => (.rerun, [.discard])
  | .staged, .refuse | .desynced, .refuse => (.watched, [.refusing])
  | s, _ => (s, [])

/-! ## Laws -/

theorem holds_same (r : Read) : r.answer = .holds ↔ r = .same := by
  cases r <;> simp [Read.answer]

/-- An answer the device fetches is taken up, held, or has its page watched or read again. -/
theorem taken_kept (r : Rel) (a : Answer) (n : Names) :
    (taken r a n).1 = .staged ∨ (taken r a n).1 = .watched ∨ (taken r a n).1 = .rewatch ∨
      (taken r a n).1 = .rerun := by
  cases r <;> cases a <;> (try rename_i p; cases p) <;> cases n <;> simp [taken]

/-- Held answers settle: every fetched answer the page holds settles its subscription. -/
theorem held_settles (r : Rel) (a : Answer) (n : Names) (h : (taken r a n).1 = .watched) :
    Effect.settle ∈ (taken r a n).2 := by
  cases r <;> cases a <;> (try rename_i p; cases p) <;> cases n <;> simp_all [taken, Rel.drift]

/-- A bare `holds` seen through a watch naming other rows is never held as the page's. -/
theorem drifted_rewatched (a : Answer) (n : Names) (h : a = .holds) :
    taken .drifts a n = (.rewatch, [.rewatch]) := by
  subst h; cases n <;> rfl

/-- A page held through a watch naming other rows is watched again. -/
theorem drift_watched (a : Answer) (n : Names) (h : Effect.held ∈ (taken .drifts a n).2) :
    Effect.drift ∈ (taken .drifts a n).2 := by
  cases a <;> (try rename_i p; cases p) <;> cases n <;> simp_all [taken, Rel.drift]

theorem split_reruns (r : Rel) (n : Names) : (taken r .split n).1 = .rerun := by
  cases r <;> cases n <;> rfl

/-- A write the store took nothing of or refused is never taken: its page is read again or
watched holding what the store holds. -/
theorem untaken_reread (e : Event) (h : e = .untake ∨ e = .discard ∨ e = .refuse) :
    (step .staged e).1 = .rerun ∨ (step .staged e).1 = .watched := by
  rcases h with rfl | rfl | rfl <;> simp [step]

/-- Only a fetched answer, an open's landing or a re-run stages a write. -/
theorem staged_by (s : State) (e : Event) (h : s ≠ .staged) (h' : (step s e).1 = .staged) :
    (∃ r a n, s = .fetched r ∧ e = .take a n) ∨ (s = .reopened ∧ e = .lands) ∨
      (s = .rerun ∧ e = .ran) := by
  cases s <;> cases e <;> (try rename_i x y; cases x <;> cases y) <;>
    (try rename_i x; cases x) <;> simp_all [step, seen, taken]

end Embedded.Pages
