/-!
# A later page whose source moved

One pagination of a device: the pages of one query under one set of arguments and one
`paginationOpts.id` that a scope of this session names. A page its application closes stays stored
(`docs/spec/sync/pages.yaml`, Held) but is out of the list from then (`leave`), and the pages of
another mount of the same query, minted another `id`, are never in it. A later page is sent a
deployment cursor, the one a page of its list stops at (`docs/spec/sync/remote.yaml`, Later). A
page that answers again with no journal (one whose run failed before its `paginate`,
`docs/spec/queries/pagination.yaml`, Journal) may stop at another cursor. The page sent the cursor
it left then starts where no page stops: the rows between the two are shown by neither page, or a
row by both. A pager that sends no `id` is one pagination across its views, so two of its views
open at once may hold a cursor for each other.

The rule (`docs/spec/sync/remote.yaml`, Strayed): an open later page, asked or held, stands only
while a page of its list stops at the cursor it was sent, or the last such page left. Once the last
such page stops at another cursor or at none (an answer elsewhere, the deployment's refusal, the
driver dropping it to read it again) or is itself refused by this rule, the later page is refused
as one no answer can place is (Orphaned). `settle` is the sweep that refuses every such page, and
each refusal lets go of the cursor the refused page stopped at, so the pages sent that cursor go in
the same turn.

An end here is a deployment cursor, never a row: a page whose last row is deleted answers the same
cursor with another stand, and nothing moved (`pinned`). A page sent a cursor does not hold that
cursor for another: two empty pages sent `2` and stopping at `2` would hold each other once the
page before them moved (`empties`).

`settled`: after a sweep no open page is without a holder of its cursor, however long the chain.
`sweep_unmet`: a page the sweep refuses wants a cursor no page holds, so nothing opens it again at
once. `cost`: a sweep refuses as many pages as its rounds visit, each once.

A page the deployment refuses, or the driver drops to read again, holds no cursor until it answers
again, and that answer has no journal to pin it. Its later pages are refused as it is (`failed`):
were they kept, that answer would find no cursor to compare with the one it stops at.

A page its application closes, or one its halves replace, moves nothing: the pages sent its cursor
keep standing, on its second half (`halves`) or `loose` of it (`pager`), until a page stops there
again. A stored page that left, or another mount's, holds no cursor: counted, it would keep a page
standing over the gap its own mount's page opened (`mounts`). `loose` is the model's
alone: the driver refuses only the pages sent the cursors a page just moved off, and `level` is
what asking "does any page hold my cursor" at every landing would do to a pager's page.

Three rules it is set against. Main's, which refuses nothing: the page sent `2` stays open as its
source moves to `1` (`kept`). Opening the page again in place, from where its source now stops:
the page after it is left behind (`behind`). And refusing only the page sent the cursor left: the
same history with the middle page refused and opened again leaves the third behind (`shallow`).
Under this rule the middle and the third page are refused together (`both`), a page still asked
among them (`asked`).

Left out: what a page lists, and the wait a later page begins in (`Later.lean`).
-/

namespace Embedded.Strayed

/-- An end is the deployment cursor a page stops at. -/
abbrev End := Nat

inductive Page where
  /-- Open: the cursor it was sent (none for a first page), whether the last page stopping there
  left, and the cursor it stops at, none while it is asked, refused by the deployment or dropped
  to be read again. -/
  | held (source : Option End) (loose : Bool) (stops : Option End)
  /-- Refused, wanting the cursor it was sent. -/
  | refused (want : End)
  deriving DecidableEq, Repr

namespace Page

def stands : Page → Bool
  | held .. => true
  | refused _ => false

/-- Stops at `e`, and was not itself sent `e`. -/
def holds (e : End) : Page → Bool
  | held s _ (some a) => decide (a = e) && decide (s ≠ some e)
  | _ => false

/-- An open later page no page of `ps` holds the cursor of, none having left. -/
def strays (ps : List Page) : Page → Bool
  | held (some e) false _ => !ps.any (holds e)
  | _ => false

def refuse (ps : List Page) : Page → Page
  | held (some e) false a => if ps.any (holds e) then held (some e) false a else refused e
  | p => p

/-- A page stopping at a cursor holds the pages sent it again. -/
def tie (ps : List Page) : Page → Page
  | held (some s) l a => held (some s) (l && !ps.any (holds s)) a
  | p => p

/-- The last page at a cursor leaving lets go of the pages sent it. -/
def loosen (ps : List Page) : Page → Page
  | held (some s) l a => held (some s) (l || !ps.any (holds s)) a
  | p => p

end Page

open Page

/-- One round refuses every stray; the cursors they stopped at are gone for the next. -/
def sweep : Nat → List Page → List Page
  | 0, ps => ps
  | n + 1, ps => if ps.any (strays ps) then sweep n (ps.map (refuse ps)) else ps

def settle (ps : List Page) : List Page := sweep ps.length ps

/-- Every open later page has a holder of its cursor, or was let go of. -/
def Met (ps : List Page) : Prop := ∀ p ∈ ps, strays ps p = false

instance : Decidable (Met ps) := inferInstanceAs (Decidable (∀ p ∈ ps, strays ps p = false))

/-- No refused page wants a cursor the list holds. -/
def Unmet (ps : List Page) : Prop := ∀ e, refused e ∈ ps → ps.any (holds e) = false

/-- `ps` with the pages a new holder ties. -/
def tied (ps : List Page) : List Page := ps.map (tie ps)

inductive Step : List Page → List Page → Prop where
  | first (e : End) : Step ps (tied (held none false (some e) :: ps))
  /-- A later page is asked, sent a cursor the list holds. -/
  | ask (e : End) (he : ps.any (holds e) = true) : Step ps (held (some e) false none :: ps)
  /-- A later page is asked alone, sent a cursor of the deployment's that no page holds. -/
  | alone (e : End) : Step ps (held (some e) true none :: ps)
  /-- A refused page is asked again once a page holds the cursor it wants. -/
  | again (e : End) (hp : ps.Perm (refused e :: rest)) (he : rest.any (holds e) = true) :
      Step ps (held (some e) false none :: rest)
  /-- An open page answers, at the cursor its journal pins or at another. -/
  | land (a' : End) (hp : ps.Perm (held s l a :: rest)) :
      Step ps (settle (tied (held s l (some a') :: rest)))
  /-- The deployment refuses an open page, or the driver drops it to read it again: it stays open
  and holds no cursor. -/
  | drop (hp : ps.Perm (held s l a :: rest)) : Step ps (settle (held s l none :: rest))
  /-- The application closes a query, or a page's halves replace it. -/
  | leave (hp : ps.Perm (p :: rest)) : Step ps (rest.map (loosen rest))

/-! ## The sweep -/

theorem strays_stands (h : strays qs p = true) : p.stands = true := by
  rcases p with ⟨_ | _, _ | _, _⟩ | _ <;> simp_all [strays, stands]

theorem paid (ps qs : List Page) :
    (ps.map (refuse qs)).countP stands + ps.countP (strays qs) = ps.countP stands := by
  induction ps with
  | nil => rfl
  | cons p ps ih =>
    rw [List.map_cons, List.countP_cons, List.countP_cons, List.countP_cons]
    have : (if (refuse qs p).stands = true then 1 else 0) +
        (if strays qs p = true then 1 else 0) = if p.stands = true then 1 else 0 := by
      rcases p with ⟨_ | e, _ | _, _⟩ | _ <;> try (simp [refuse, strays, stands]; done)
      cases he : qs.any (holds e) <;> simp [refuse, strays, stands, he]
    omega

/-- **After a sweep no open page is without a holder of its cursor.** -/
theorem sweep_met : ∀ (n : Nat) (ps : List Page), ps.countP stands ≤ n → Met (sweep n ps)
  | 0, ps, h => by
    intro p hp
    have hz : ps.countP stands = 0 := Nat.le_zero.mp h
    have hn := List.countP_eq_zero.mp hz p hp
    cases hs : strays ps p with
    | false => exact hs
    | true => exact absurd (strays_stands hs) hn
  | n + 1, ps, h => by
    unfold sweep
    split
    next ha =>
      apply sweep_met n
      have hp := paid ps ps
      have : 0 < ps.countP (strays ps) := by
        obtain ⟨p, hp, hs⟩ := List.any_eq_true.mp ha
        exact List.countP_pos_iff.mpr ⟨p, hp, hs⟩
      omega
    next ha =>
      intro p hp
      cases hs : strays ps p with
      | false => rfl
      | true => exact absurd (List.any_eq_true.mpr ⟨p, hp, hs⟩) ha

theorem settled (ps : List Page) : Met (settle ps) :=
  sweep_met ps.length ps (List.countP_le_length)

theorem holds_refuse {ps qs : List Page} {e : End}
    (h : (ps.map (refuse qs)).any (holds e) = true) : ps.any (holds e) = true := by
  obtain ⟨_, hq, he⟩ := List.any_eq_true.mp h
  obtain ⟨p, hp, rfl⟩ := List.mem_map.mp hq
  refine List.any_eq_true.mpr ⟨p, hp, ?_⟩
  rcases p with ⟨_ | s, _ | _, _⟩ | _ <;> try exact he
  cases hs : qs.any (holds s) <;> simp [refuse, hs, holds] at he ⊢
  exact he

theorem unmet_round (h : Unmet ps) : Unmet (ps.map (refuse ps)) := by
  intro e he
  cases hm : (ps.map (refuse ps)).any (holds e) with
  | false => rfl
  | true =>
    have held := holds_refuse hm
    obtain ⟨p, hp, hr⟩ := List.mem_map.mp he
    rcases p with ⟨_ | s, _ | _, _⟩ | w
    case refused => simp [refuse] at hr; rw [h e (hr ▸ hp)] at held; cases held
    case held.some.false =>
      cases hs : ps.any (holds s)
      · simp [refuse, hs] at hr; subst hr; rw [hs] at held; cases held
      · simp [refuse, hs] at hr
    all_goals simp [refuse] at hr

/-- **A page the sweep refuses wants a cursor no page holds.** -/
theorem sweep_unmet : ∀ (n : Nat) (ps : List Page), Unmet ps → Unmet (sweep n ps)
  | 0, _, h => h
  | n + 1, ps, h => by
    unfold sweep
    split
    · exact sweep_unmet n _ (unmet_round h)
    · exact h

/-- The strays each round of a sweep visits. -/
def visits : Nat → List Page → Nat
  | 0, _ => 0
  | n + 1, ps =>
    if ps.any (strays ps) then ps.countP (strays ps) + visits n (ps.map (refuse ps)) else 0

/-- **A sweep visits each page it refuses once.** -/
theorem cost : ∀ (n : Nat) (ps : List Page),
    visits n ps + (sweep n ps).countP stands = ps.countP stands
  | 0, _ => by simp [visits, sweep]
  | n + 1, ps => by
    unfold visits sweep
    split
    · have := cost n (ps.map (refuse ps))
      have := paid ps ps
      omega
    · simp

/-! ## Every reachable list -/

theorem holds_map {ps : List Page} {e : End} {f : Page → Page}
    (h : ∀ p, holds e (f p) = holds e p) : (ps.map f).any (holds e) = ps.any (holds e) := by
  induction ps with
  | nil => rfl
  | cons p ps ih => simp [List.any_cons, h, ih]

theorem holds_tie : holds e (tie qs p) = holds e p := by
  rcases p with ⟨_ | _, _, _ | _⟩ | _ <;> rfl

theorem holds_loosen : holds e (loosen qs p) = holds e p := by
  rcases p with ⟨_ | _, _, _ | _⟩ | _ <;> rfl

/-- A list whose pages not let go of each have a holder is met once its holders tie. -/
theorem met_tied {qs : List Page}
    (h : ∀ e a, held (some e) false a ∈ qs → qs.any (holds e) = true) : Met (tied qs) := by
  intro q hq
  obtain ⟨p, hp, rfl⟩ := List.mem_map.mp hq
  have hh : ∀ e, (tied qs).any (holds e) = qs.any (holds e) := fun e =>
    holds_map fun _ => holds_tie
  rcases p with ⟨_ | s, l, a⟩ | _ <;> try rfl
  cases hs : qs.any (holds s) with
  | true => cases l <;> simp [tie, strays, hh, hs]
  | false =>
    cases l with
    | true => simp [tie, strays, hs]
    | false => rw [h s a hp] at hs; cases hs

theorem met_holds (h : Met ps) (hp : held (some e) false a ∈ ps) : ps.any (holds e) = true := by
  have := h _ hp
  simpa [strays] using this

theorem met_cons (h : Met ps) (hq : ∀ e a, q = held (some e) false a → ps.any (holds e) = true) :
    ∀ e a, held (some e) false a ∈ q :: ps → (q :: ps).any (holds e) = true := by
  intro e a hm
  rw [List.any_cons]
  rcases List.mem_cons.mp hm with rfl | hm
  · simp [hq e a rfl]
  · simp [met_holds h hm]

theorem met_of {qs : List Page}
    (h : ∀ e a, held (some e) false a ∈ qs → qs.any (holds e) = true) : Met qs := by
  intro p hp
  rcases p with ⟨_ | s, _ | _, a⟩ | _ <;> try rfl
  simp [strays, h s a hp]

theorem holds_perm {ps qs : List Page} (h : ps.Perm qs) (e : End) :
    ps.any (holds e) = qs.any (holds e) := by
  rw [Bool.eq_iff_iff, List.any_eq_true, List.any_eq_true]
  exact ⟨fun ⟨x, hx, hh⟩ => ⟨x, h.mem_iff.mp hx, hh⟩, fun ⟨x, hx, hh⟩ => ⟨x, h.mem_iff.mpr hx, hh⟩⟩

theorem met_step (h : Met ps) (s : Step ps ps') : Met ps' := by
  cases s with
  | first e => exact met_tied (met_cons h (by intro _ _ hq; cases hq))
  | ask e he => exact met_of (met_cons h (by intro _ _ hq; cases hq; exact he))
  | alone e => exact met_of (met_cons h (by intro _ _ hq; cases hq))
  | again e hp' he =>
    rename_i rest
    have hr : Met rest := by
      intro q hq
      have := h q (hp'.mem_iff.mpr (List.mem_cons_of_mem _ hq))
      rcases q with ⟨_ | s, _ | _, _⟩ | _ <;> try rfl
      have hh : ps.any (holds s) = rest.any (holds s) := by
        rw [holds_perm hp' s, List.any_cons]; simp [holds]
      simpa [strays, hh] using this
    exact met_of (met_cons hr (by intro _ _ hq; cases hq; exact he))
  | land a' hp => exact settled _
  | drop hp => exact settled _
  | leave hp' =>
    rename_i p rest
    intro q hq
    obtain ⟨r, hr, rfl⟩ := List.mem_map.mp hq
    have hh : ∀ e, (rest.map (loosen rest)).any (holds e) = rest.any (holds e) := fun e =>
      holds_map fun _ => holds_loosen
    rcases r with ⟨_ | s, _ | _, _⟩ | _ <;> try rfl
    cases hs : rest.any (holds s) <;> simp [loosen, strays, hh, hs]

inductive Reach : List Page → Prop where
  | start : Reach []
  | step : Reach ps → Step ps ps' → Reach ps'

/-- **In every reachable list each open later page has a holder of its cursor, or its source
left.** -/
theorem met (h : Reach ps) : Met ps := by
  induction h with
  | start => intro p hp; cases hp
  | step _ s ih => exact met_step ih s

/-! ## The histories -/

/-- E7's history. Page 1 stops at 2, page 2 sent it stops at 4, page 3 sent that stops at 6. -/
def history : List Page :=
  [held none false (some 2), held (some 2) false (some 4), held (some 4) false (some 6)]

/-- The same list as page 1 answers again with no journal and stops at 1, before anything is
refused. -/
def strayed : List Page := held none false (some 1) :: history.tail

/-- **Main refuses nothing**: page 2 stays open, sent 2, with no page stopping there. -/
theorem kept : ¬ Met strayed := by decide

/-- **Both later pages are refused in the turn page 1 lands**, each wanting the cursor it was
sent. -/
theorem both : settle strayed = [held none false (some 1), refused 2, refused 4] := by decide

/-- Opening page 2 again in place, from where page 1 now stops: it lands at 3, and page 3 was
still sent 4. -/
theorem behind :
    ¬ Met [held none false (some 1), held (some 1) false (some 3), held (some 4) false (some 6)] := by
  decide

/-- Refusing only the page sent the cursor left: page 3 stays, and once page 1 stops at 2 again
page 2 opens from it and lands at 3, with page 3 still sent 4. -/
theorem shallow :
    strayed.map (refuse strayed) =
        [held none false (some 1), refused 2, held (some 4) false (some 6)] ∧
      ¬ Met [held none false (some 2), held (some 2) false (some 3),
        held (some 4) false (some 6)] := by decide

/-- Page 2 is still asked as page 1 moves: it is refused before its answer lands. -/
theorem asked :
    settle [held none false (some 1), held (some 2) false none] =
      [held none false (some 1), refused 2] := by decide

/-- The deployment refuses page 1, as a run that fails before its `paginate` is: it holds no
cursor, so both later pages are refused then, before its next answer can stop anywhere. -/
theorem failed :
    settle (held none false none :: history.tail) =
      [held none false none, refused 2, refused 4] := by decide

/-- Two empty pages sent 2 that stop at 2 do not hold each other once page 1 moves. -/
theorem empties :
    settle [held none false (some 1), held (some 2) false (some 2), held (some 2) false (some 2)] =
      [held none false (some 1), refused 2, refused 2] := by decide

/-- A pager: page 1 is closed as page 2 stands, and page 2 keeps standing, let go of; a first page
opened again at another cursor refuses nothing. -/
theorem pager :
    [held (some 2) false (some 4)].map (loosen [held (some 2) false (some 4)]) =
        [held (some 2) true (some 4)] ∧
      settle (tied [held none false (some 1), held (some 2) true (some 4)]) =
        [held none false (some 1), held (some 2) true (some 4)] := by decide

/-- Asked of every page at every landing, with no page let go of, "does a page hold my cursor"
refuses the pager's page 2 as an unrelated page lands. -/
theorem level :
    settle [held none false (some 7), held (some 2) false (some 4)] =
      [held none false (some 7), refused 2] := by decide

/-- A page stopping again at the cursor a let-go page was sent ties it, and moving on refuses
it. -/
theorem retied :
    tied [held none false (some 2), held (some 2) true (some 4)] =
        [held none false (some 2), held (some 2) false (some 4)] ∧
      settle [held none false (some 1), held (some 2) false (some 4)] =
        [held none false (some 1), refused 2] := by decide

/-- A page and its second half both stop at 2, and the page moves: the page sent 2 stands on the
half, a page of its own pagination. -/
theorem halves :
    settle [held none false (some 1), held none false (some 2), held (some 2) false (some 4)] =
      [held none false (some 1), held none false (some 2), held (some 2) false (some 4)] := by
  decide

/-- `halves` read as two mounts is the gap: mount 1's closed page still stops at 2 in the store as
mount 2's page 1 moves to 1, and counted it keeps mount 2's page sent 2 standing. Out of the list,
as `leave` puts it and another `id` always is, that page is refused. -/
theorem mounts :
    settle [held none false (some 1), held (some 2) false (some 4)] =
      [held none false (some 1), refused 2] := by decide

/-- A page that answers again at the cursor its journal pins, whatever row it now stands at,
refuses nothing. -/
theorem pinned : settle (tied history) = history := by decide

end Embedded.Strayed
