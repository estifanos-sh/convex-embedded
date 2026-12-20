/-!
# A page's answer

What becomes of one held page's watch answer from the moment the deployment builds it until the
device has taken it up, held it, or read the page again: one state union (`State`) and one total
step (`step`), the machine the deployment's port (`packages/embedded/src/server/pages.ts`) and the
device's (`crates/remote/src/driver/pages.rs`) both are. The deployment builds a `rows` read's
answer from what its run found (`docs/spec/sync/pages.yaml`: Watch, Owed; the answer `split`, a
refusal, or the page's rows with its part); the device sees its watch's latest answer against what
the page holds (Watch: a watch naming another span is replaced; the push fence, Applied; the open,
which lands its pages or is watched again), fetches it, its part standing where the page holds
it, and takes it up (Watch, Owed, Untaken; `docs/spec/queries/watches.yaml`, StoreRefused); the
store lands the write, takes nothing of it, or refuses it (Untaken, StoreRefused).

An event a state does not take changes nothing and does nothing, as a stale answer the lane's
table of watches drops.

The theorems are what `docs/spec/sync/pages.yaml`, Watch and Untaken ask of it: an answer the device
fetches is taken up, held, or has the page read again, never dropped (`taken_kept`); a split
re-runs the page (`split_reruns`); and a write the store took nothing of or refused leaves the page
read again or watched, never taken (`untaken_reread`). `step` is a function, so the outcome is
deterministic.
-/

namespace Embedded.Pages

/-- What a `rows` read's run found, in the order the deployment's facts decide: its tiling held
other than one read piece (queries/pagination.yaml, Spent); its run was refused; the read carried
an owed count (Owed); its run ended past another row than the span's end; or its rows and part. -/
inductive Read where
  | pieces
  | refused
  | owed
  | moved
  | whole
deriving DecidableEq, Repr

/-- A rows answer's part as the device fetches it: one the page holds standing, or whole. -/
inductive Part where
  | stands
  | whole
deriving DecidableEq, Repr

/-- What the deployment answers a page's watch (Watch). -/
inductive Answer where
  | split
  | refused
  | rows (p : Part)
deriving DecidableEq, Repr

/-- How a page's watch stands to the page when its latest answer is seen, in the order the device
decides (Watch): it names another span, owed count or bound; it holds no answer it has not taken;
its answer came before the newest push the session's results reach (Applied); it is the open; or
it is the page's watch. -/
inductive Seen where
  | off
  | taken
  | fenced
  | opened
  | names
deriving DecidableEq, Repr

/-- What a fetched answer names against the page, in the order the device compares
(watches.yaml, StoreRefused; Owed; Watch): the rows and part the store refused of the page; other
rows than those, the store having refused the page; what the page holds (for a refusal: a
refusal the page holds owed, reported again only for another reason); or anything else. -/
inductive Names where
  | refused
  | refusal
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
  /-- The answer is fetched through the page's watch. -/
  | fetched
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
  | stood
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
  /-- The subscription's answer is settled. -/
  | settle
  | take (k : Kept)
  | watch
  | stage
  | stood
  | rehold
  | discard
  | refusal
deriving DecidableEq, Repr

/-- docs/spec/sync/pages.yaml, Watch, Owed: an owed read, a moved end or other than one
read piece is `split`. -/
def Read.answer : Read → Answer
  | .pieces | .owed | .moved => .split
  | .refused => .refused
  | .whole => .rows .whole

def Part.kept : Part → Kept
  | .stands => .stood
  | .whole => .asked

/-- docs/spec/sync/pages.yaml, Watch, Owed; docs/spec/queries/watches.yaml, StoreRefused: a split
reads the page again; an answer that changes nothing the page holds is held; a refused page's
answer naming its refused rows stands, any other reads it again. -/
def taken : Answer → Names → State × List Effect
  | .split, _ => (.rerun, [.unfollow, .took, .lapse, .rerun])
  | .refused, .held => (.watched, [.unrefuse, .report, .held, .settle])
  | .refused, _ => (.staged, [.unrefuse, .take .asked])
  | .rows _, .refused => (.watched, [.took, .stands, .settle])
  | .rows _, .refusal => (.rerun, [.unrefuse, .unfollow, .lapse, .rerun, .settle])
  | .rows _, .held => (.watched, [.held, .settle])
  | .rows p, .other => (.staged, [.take p.kept])

/-- docs/spec/sync/pages.yaml, Watch, Applied. -/
def seen : Seen → State × List Effect
  | .off => (.rewatch, [.rewatch])
  | .taken => (.watched, [])
  | .fenced => (.fenced, [.fence])
  | .opened => (.reopened, [.reopen])
  | .names => (.fetched, [])

def step : State → Event → State × List Effect
  | .watched, .read r => (.answered, [.answer r.answer])
  | .answered, .see s => seen s
  | .fetched, .take a n => taken a n
  | .fetched, .desync => (.desynced, [.unfollow, .took, .lapse, .desync])
  | .fenced, .reach => (.answered, [])
  | .rewatch, .watch | .reopened, .watch => (.watched, [.watch])
  | .reopened, .lands | .rerun, .ran => (.staged, [.stage])
  | .staged, .land => (.watched, [.stood])
  | .staged, .untake => (.rerun, [.rehold, .lapse, .rerun])
  | .staged, .discard | .desynced, .discard => (.rerun, [.discard])
  | .staged, .refuse | .desynced, .refuse => (.watched, [.refusal])
  | s, _ => (s, [])

/-! ## Laws -/

/-- An answer the device fetches is taken up, held, or has its page read again. -/
theorem taken_kept (a : Answer) (n : Names) :
    (taken a n).1 = .staged ∨ (taken a n).1 = .watched ∨ (taken a n).1 = .rerun := by
  cases a <;> (try rename_i p; cases p) <;> cases n <;> simp [taken]

/-- Held answers settle: every fetched answer the page holds settles its subscription. -/
theorem held_settles (a : Answer) (n : Names) (h : (taken a n).1 = .watched) :
    Effect.settle ∈ (taken a n).2 := by
  cases a <;> (try rename_i p; cases p) <;> cases n <;> simp_all [taken]

theorem split_reruns (n : Names) : (taken .split n).1 = .rerun := by
  cases n <;> rfl

/-- A write the store took nothing of or refused is never taken: its page is read again or
watched holding what the store holds. -/
theorem untaken_reread (e : Event) (h : e = .untake ∨ e = .discard ∨ e = .refuse) :
    (step .staged e).1 = .rerun ∨ (step .staged e).1 = .watched := by
  rcases h with rfl | rfl | rfl <;> simp [step]

/-- Only a fetched answer, an open's landing or a re-run stages a write. -/
theorem staged_by (s : State) (e : Event) (h : s ≠ .staged) (h' : (step s e).1 = .staged) :
    (∃ a n, s = .fetched ∧ e = .take a n) ∨ (s = .reopened ∧ e = .lands) ∨
      (s = .rerun ∧ e = .ran) := by
  cases s <;> cases e <;> (try rename_i x y; cases x <;> cases y) <;>
    (try rename_i x; cases x) <;> simp_all [step, seen, taken]

end Embedded.Pages
