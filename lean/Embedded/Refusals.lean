/-!
# What the deployment refused is one read: a place's refusals, newest first

The model of `docs/spec/mutations/revisions.yaml, Called, Refused` and `Kept` on one device. A
refusal keeps a revision of each row its call wrote, each at a place: its page, or a refused call's
own `revId` where it kept no row. One read pages a place's refusals newest first (`placed`), so
listing a refusal takes no id of its row. A place's card is the first of them, unless dismissed.

## Every refused call is listed once

No image of a row holds what was typed into a collaborative field, so a refusal keeps its call's
arguments on one of its rows' revisions, or alone. Each refused call is then listed once with its
own text, at its place, whatever else is refused and in whatever order the revisions were written,
by a refusal or by an emptying that replays them (`once`). Its premise is distinct mutation ids; the
table is keyed by `revId`, which is one a call and row, so the store is a list here. Two designs
before it hide one:

* `split` kept the arguments on a revision of no row, and an application listed that one only as
  its place's card: of two keystrokes in one block it lists one (`split_hides`). A device that
  kept such a revision lists it again with this read (`split_listed`).
* `named` keeps them on the row, listed by a card or by the history of a row some read returns.
  Alice types into two blocks of a page and another person deletes the first; both are refused, no
  read returns the deleted block, and what she typed there is listed nowhere (`named_hides`).

A page of the read costs the refusals it returns, at most the number asked (`page_reads`), and the
pages in turn are the list (`pages_all`).

## A refusal goes only by its removal

The deployment holds no refusal, so a run it refuses has no copy there to return to: the first run
that writes a refusal keeps the row as it found it, while any run that wrote it waits. Runs settle in
any order, a migration's cut refusing later ones first. A refused removal gives the row back
undismissed; a refused dismissal drops the mark where no later run waits; an applied run changes
nothing. A run writes nothing to a refusal already gone, nor dismisses one twice. A refusal is then
gone only where a removal of it waits or was applied (`gone_removed`), so once nothing waits, one
whose every removal was refused is held (`refused_held`). Two other settlements delete one:

* `early` acts at the settlement of a run no later one waits behind and lets go of the kept row, so
  an earlier run refused then finds none and takes the refusal as a row it made (`early_deletes`).
* `latest` acts once no run waits, by the outcome of the last to settle: a removal refused first and
  a dismissal applied after keep the removal's row (`latest_deletes`).

## A place's card is an index of its refusals

Home lists cards, so it cannot page refusals: past `m` of one place's it has read `m` and shown one
card (`every_reads`). Each place keeps one entry, its card (`noted`), and Home pages the entries,
two documents a card however many refusals stand behind it (`home_reads`, `home_two`). The entry is
written only by reading the place's first refusal again, in the transaction of every change there:
a refusal written, dismissed or removed, a settlement, and an emptying's replay. So it is the card
in every state (`noted_card`): it never names a refusal that is gone (`card_names`), and is missing
only where none is held or the newest is dismissed (`card_empty`). Two other designs hide a
refusal:

* `imaged` restores the entry from an image of its own. Two refusals are removed, the first removal
  applied and the second refused: the entry comes back naming the refusal that went, and the one
  held has no card (`imaged_hides`).
* `inherit` hands a removed refusal's dismissal to the next, so that it goes on covering it. The
  dismissal refused and the removal applied, the next is dismissed by no one (`inherit_hides`).

A refusal can be written with an older `createdAt` than one already dismissed, its clock having
stepped back. Under a dismissed first it would have no card (`late_hides`), so a refusal written
clears the dismissal of its place's first, and the place then has a card (`arrived_shows`). An
emptying's replay writes back refusals already kept, and clears none.

A refused removal gives back a refusal that can be newer than one written while it waited, so it
comes back undismissed: with the dismissal it had, the later one would have no card
(`marked_hides`, `returned_shows`).

Three cards come back where a person cleared one, and no refusal is lost: removing the dismissed
newest shows the next one's card (`uncovers`); a refused removal drops the dismissal its refusal
had, one applied while it waited among them (`dismissal_returns`); and of two dismissals of one
refusal, the second writes nothing, so the first refused undoes both (`dismissed_twice`).

The model leaves out a page of the read that changes as it is paged, the order Home pages entries
in, and an emptying while a run waits. The last is the one exception to `refused_held`: a removal
the outbox carries before the deployment answers is lost to a refusal after the emptying, so the
outbox may carry it only once applied.
-/

namespace Embedded.Refusals

/-- A revision; `call` is the refused call it holds, by its mutation id and what was typed. -/
structure Rev where
  revId : Nat
  at_ : Nat
  row : Option Nat
  place : Nat
  call : Option (Nat × Nat)
  deriving DecidableEq, Repr

/-- A row's revision as a refusal keeps it. -/
structure Wrote where
  revId : Nat
  row : Nat
  place : Nat
  deriving DecidableEq, Repr

/-- The rows a refused call kept: none, or the one that holds its arguments and the others. -/
inductive Kept where
  | none (revId : Nat)
  | rows (top : Wrote) (rest : List Wrote)
  deriving DecidableEq, Repr

structure Refused where
  id : Nat
  text : Nat
  at_ : Nat
  kept : Kept
  deriving DecidableEq, Repr

def Wrote.rev (w : Wrote) (at_ : Nat) (call : Option (Nat × Nat)) : Rev :=
  ⟨w.revId, at_, some w.row, w.place, call⟩

/-- The revision that holds a refused call: one of its rows', or its own. -/
def Refused.held (c : Refused) : Rev :=
  match c.kept with
  | .none revId => ⟨revId, c.at_, none, revId, some (c.id, c.text)⟩
  | .rows top _ => top.rev c.at_ (some (c.id, c.text))

/-- The revisions a refusal writes. -/
def Refused.revs (c : Refused) : List Rev :=
  match c.kept with
  | .none _ => [c.held]
  | .rows _ rest => c.held :: rest.map (·.rev c.at_ none)

/-- What a device keeps, in the order it was written. -/
def store (cs : List Refused) : List Rev := cs.flatMap (·.revs)

/-! ## The read -/

def newer (a b : Rev) : Bool := b.at_ < a.at_ || (b.at_ == a.at_ && b.revId ≤ a.revId)

def insert (a : Rev) : List Rev → List Rev
  | [] => [a]
  | b :: l => if newer a b then a :: b :: l else b :: insert a l

/-- Every refusal kept, newest first by `createdAt` and then `revId`. -/
def every (s : List Rev) : List Rev := s.foldr insert []

/-- One place's, in the same order. -/
def placed (s : List Rev) (place : Nat) : List Rev := (every s).filter (·.place == place)

def Rev.holds (id : Nat) (r : Rev) : Bool := r.call.any (·.1 == id)

theorem insert_perm (a : Rev) : ∀ l, (insert a l).Perm (a :: l)
  | [] => .refl _
  | b :: l => by
    unfold insert
    split
    · exact .refl _
    · exact ((insert_perm a l).cons b).trans (.swap a b l)

theorem every_perm : ∀ s, (every s).Perm s
  | [] => .refl _
  | a :: s => (insert_perm a (every s)).trans ((every_perm s).cons a)

theorem held_call (c : Refused) : c.held.call = some (c.id, c.text) := by
  unfold Refused.held; split <;> rfl

theorem revs_holds (c : Refused) (id : Nat) :
    c.revs.filter (·.holds id) = if c.id = id then [c.held] else [] := by
  have hh : c.held.holds id = (c.id == id) := by simp [Rev.holds, held_call]
  have hn : ∀ l : List Wrote, (l.map (·.rev c.at_ none)).filter (·.holds id) = [] := by
    intro l; simp [List.filter_eq_nil_iff, Wrote.rev, Rev.holds]
  unfold Refused.revs
  split <;> by_cases h : c.id = id <;> simp [hh, h, hn]

theorem store_holds {cs : List Refused} (hd : (cs.map (·.id)).Nodup) {c : Refused}
    (hc : c ∈ cs) : (store cs).filter (·.holds c.id) = [c.held] := by
  induction cs with
  | nil => cases hc
  | cons d ds ih =>
    simp only [List.map_cons, List.nodup_cons] at hd
    have hs : store (d :: ds) = d.revs ++ store ds := rfl
    rw [hs, List.filter_append, revs_holds]
    rcases List.mem_cons.1 hc with rfl | hc
    · have : (store ds).filter (·.holds c.id) = [] := by
        rw [store, List.filter_flatMap]
        refine List.flatMap_eq_nil_iff.2 fun e he => ?_
        have : e.id ≠ c.id := fun h => hd.1 (h ▸ List.mem_map_of_mem he)
        simp [revs_holds, this]
      simp [this]
    · have : d.id ≠ c.id := fun h => hd.1 (h ▸ List.mem_map_of_mem hc)
      simp [this, ih hd.2 hc]

/-- Every refused call is listed by one revision at its place, with its own text, whatever order `s`
holds the revisions in. -/
theorem once {cs : List Refused} (hd : (cs.map (·.id)).Nodup) {s : List Rev}
    (hs : s.Perm (store cs)) {c : Refused} (hc : c ∈ cs) :
    (placed s c.held.place).filter (·.holds c.id) = [c.held] ∧
      c.held.call = some (c.id, c.text) := by
  have h : (every s).filter (·.holds c.id) = [c.held] := by
    have := ((every_perm s).trans hs).filter (·.holds c.id)
    rw [store_holds hd hc] at this
    exact List.perm_singleton.1 this
  refine ⟨?_, held_call c⟩
  have : (placed s c.held.place).filter (·.holds c.id) =
      ((every s).filter (·.holds c.id)).filter (·.place == c.held.place) := by
    simp [placed, List.filter_filter, Bool.and_comm]
  rw [this, h]
  simp

/-! ## Work: a page reads what it returns -/

/-- `k` pages of `n` of a list. -/
def pages (n : Nat) : Nat → List α → List (List α)
  | 0, _ => []
  | k + 1, l => l.take n :: pages n k (l.drop n)

theorem page_reads (n : Nat) : ∀ (k : Nat) (l : List α), ∀ p ∈ pages n k l, p.length ≤ n
  | 0, _, _, h => by simp [pages] at h
  | k + 1, l, p, h => by
    rcases List.mem_cons.1 h with rfl | h
    · simp; omega
    · exact page_reads n k _ p h

theorem pages_all (n : Nat) : ∀ (k : Nat) (l : List α), (pages n k l).flatten = l.take (n * k)
  | 0, l => by simp [pages]
  | k + 1, l => by
    rw [pages, List.flatten_cons, pages_all n k, Nat.mul_succ, Nat.add_comm, List.take_add]

/-! ## The designs that hide a call -/

/-- The older design's revisions, the call's of no row and keyed `revId`. -/
def Refused.split (c : Refused) (revId : Nat) : List Rev :=
  match c.kept with
  | .none _ => [c.held]
  | .rows top rest =>
    ⟨revId, c.at_, none, top.place, some (c.id, c.text)⟩ ::
      (top :: rest).map (·.rev c.at_ none)

/-- The revisions an application lists by its cards and the histories of the rows it can name:
those `rows` a read returns, and those a card shows. -/
def named (s : List Rev) (rows : List Nat) : List Rev :=
  let cards := s.filter fun r => (placed s r.place).head? == some r
  let known := rows ++ cards.filterMap (·.row)
  s.filter fun r => cards.contains r || r.row.any known.contains

/-- Two keystrokes in block 7 of page 3. -/
def one : Refused := ⟨1, 10, 5, .rows ⟨100, 7, 3⟩ []⟩
def two : Refused := ⟨2, 20, 6, .rows ⟨101, 7, 3⟩ []⟩

theorem split_hides :
    (named (one.split 200 ++ two.split 201) [7]).filterMap (·.call) = [(2, 20)] := by decide

theorem split_listed :
    (placed (one.split 200 ++ two.split 201) 3).filterMap (·.call) = [(2, 20), (1, 10)] := by
  decide

/-- The second in block 8, and block 7 since deleted: no read returns it. -/
def other : Refused := ⟨2, 20, 6, .rows ⟨101, 8, 3⟩ []⟩

theorem named_hides :
    (named (store [one, other]) [8]).filterMap (·.call) = [(2, 20)] ∧
      (placed (store [one, other]) 3).filterMap (·.call) = [(2, 20), (1, 10)] := by decide

/-! ## A refusal as runs write it -/

inductive Row where
  | gone
  | held (dismissed : Bool)
  deriving DecidableEq, Repr

inductive Op where
  | dismiss
  | remove
  deriving DecidableEq, Repr

/-- The runs that wrote a refusal and wait, oldest first, and the row as the first one found it. -/
structure Wait where
  runs : List (Nat × Op)
  before : Row
  deriving DecidableEq, Repr

structure Cell where
  row : Row
  waiting : Option Wait
  deriving DecidableEq, Repr

def Cell.new : Cell := ⟨.held false, none⟩

def Cell.runs (c : Cell) : List (Nat × Op) := (c.waiting.map (·.runs)).getD []

def Cell.put (c : Cell) (run : Nat) (o : Op) (row : Row) : Cell :=
  ⟨row, some ⟨c.runs ++ [(run, o)], (c.waiting.map (·.before)).getD c.row⟩⟩

def Cell.write (c : Cell) (run : Nat) (o : Op) : Cell :=
  match c.row, o with
  | .held false, .dismiss => c.put run o (.held true)
  | .held _, .remove => c.put run o .gone
  | _, _ => c

/-- The row with its dismissal dropped. -/
def Row.back : Row → Row
  | .gone => .gone
  | .held _ => .held false

theorem Row.back_held {r : Row} (h : r ≠ .gone) : r.back ≠ .gone := by cases r <;> simp_all [back]

/-- The run `n` of those waiting: the runs before it, what it did, and the runs after it. -/
def split (n : Nat) : List (Nat × Op) → Option (List (Nat × Op) × Op × List (Nat × Op))
  | [] => none
  | e :: es =>
    if e.1 = n then some ([], e.2, es)
    else (split n es).map fun (pre, o, post) => (e :: pre, o, post)

theorem split_eq {n : Nat} : ∀ {l pre o post}, split n l = some (pre, o, post) →
    l = pre ++ (n, o) :: post
  | [], _, _, _, h => by simp [split] at h
  | e :: es, pre, o, post, h => by
    unfold split at h
    split at h
    · next he => simp at h; obtain ⟨rfl, rfl, rfl⟩ := h; simp [← he]
    · obtain ⟨⟨pre', o', post'⟩, hs, he⟩ := Option.map_eq_some_iff.1 h
      simp at he; obtain ⟨rfl, rfl, rfl⟩ := he
      simp [← split_eq hs]

/-- The row after a run's settlement: `last` where no later run waits. -/
def Row.settled (row before : Row) (o : Op) (applied last : Bool) : Row :=
  match applied, o with
  | true, _ => row
  | false, .remove => before.back
  | false, .dismiss => if last then row.back else row

def Cell.settle (c : Cell) (run : Nat) (applied : Bool) : Cell :=
  match c.waiting with
  | none => c
  | some w =>
    match split run w.runs with
    | none => c
    | some (pre, o, post) =>
      ⟨c.row.settled w.before o applied post.isEmpty,
        if (pre ++ post).isEmpty then none else some ⟨pre ++ post, w.before⟩⟩

/-! ## A refusal goes only by its removal -/

/-- One refusal and whether a removal of it was applied. -/
structure World where
  cell : Cell
  removed : Bool

inductive Step : World → World → Prop where
  | run (n : Nat) (o : Op) : Step w { w with cell := w.cell.write n o }
  /-- A refusal written at the place clears this one's dismissal. -/
  | clear (h : w.cell.row = .held true) :
      Step w { w with cell := { w.cell with row := .held false } }
  /-- Any waiting run settles. -/
  | settle (n : Nat) (applied : Bool) (h : split n w.cell.runs = some (pre, o, post)) :
      Step w ⟨w.cell.settle n applied, w.removed || (applied && o == .remove)⟩

inductive Reach : World → Prop where
  | start : Reach ⟨.new, false⟩
  | step : Reach w → Step w w' → Reach w'

structure Sound (w : World) : Prop where
  gone : w.cell.row = .gone → w.removed = true ∨ ∃ e ∈ w.cell.runs, e.2 = .remove
  before : ∀ x, w.cell.waiting = some x → x.before ≠ .gone

theorem Sound.step (s : Sound w) (h : Step w w') : Sound w' := by
  obtain ⟨⟨row, waiting⟩, removed⟩ := w
  obtain ⟨gone, before⟩ := s
  cases h with
  | run n o =>
    constructor <;> cases waiting <;> cases o <;> rcases row with _ | (_ | _) <;>
      simp_all [Cell.write, Cell.put, Cell.runs]
  | clear h => exact ⟨by simp, before⟩
  | settle n applied h =>
    rename_i pre o post
    cases waiting with
    | none => simp [Cell.runs, split] at h
    | some x =>
      simp only [Cell.runs, Option.map_some, Option.getD_some] at h
      have hb := before x rfl
      have hl := split_eq h
      simp only [Cell.settle, h]
      refine ⟨fun hg => ?_, fun y hy => ?_⟩
      · have keep : row = .gone → (applied && o == .remove) = false →
            removed = true ∨ ∃ e ∈ pre ++ post, e.2 = .remove := by
          intro hr ho
          rcases gone hr with hr' | ⟨e, he, hrem⟩
          · exact .inl hr'
          · simp only [Cell.runs, Option.map_some, Option.getD_some, hl, List.mem_append,
              List.mem_cons] at he
            rcases he with he | rfl | he
            · exact .inr ⟨e, List.mem_append_left _ he, hrem⟩
            · simp at hrem
              subst hrem
              cases applied
              · exact absurd (by simpa [Row.settled] using hg) (Row.back_held hb)
              · simp at ho
            · exact .inr ⟨e, List.mem_append_right _ he, hrem⟩
        by_cases ho : (applied && o == .remove) = true
        · exact .inl (by simp [ho])
        · simp only [Bool.not_eq_true] at ho
          have hr : row = .gone := by
            cases applied
            · cases o
              · simp only [Row.settled] at hg
                split at hg
                · cases row <;> simp_all [Row.back]
                · exact hg
              · exact absurd hg (Row.back_held hb)
            · exact hg
          rcases keep hr ho with h | ⟨e, he, hrem⟩
          · exact .inl (by simp [h])
          · refine .inr ⟨e, ?_, hrem⟩
            have hne : (pre ++ post).isEmpty = false := by
              cases hpp : pre ++ post
              · simp [hpp] at he
              · rfl
            simpa [Cell.runs, hne] using he
      · simp only at hy
        split at hy
        · simp at hy
        · simp at hy; subst hy; exact hb

theorem sound (h : Reach w) : Sound w := by
  induction h with
  | start => exact ⟨by simp [Cell.new], by simp [Cell.new]⟩
  | step _ s ih => exact ih.step s

/-- A refusal is gone only where its removal was applied or waits. -/
theorem gone_removed (h : Reach w) (hg : w.cell.row = .gone) :
    w.removed = true ∨ ∃ e ∈ w.cell.runs, e.2 = .remove :=
  (sound h).gone hg

/-- Once nothing waits, a refusal none of whose removals was applied is held. -/
theorem refused_held (h : Reach w) (hq : w.cell.waiting = none) (hr : w.removed = false) :
    w.cell.row ≠ .gone := by
  intro hg
  rcases gone_removed h hg with h | ⟨e, he, _⟩
  · simp [hr] at h
  · simp [Cell.runs, hq] at he

/-! ## The settlements that delete one -/

/-- A dismissal by run 1 and a removal by run 2, both waiting. -/
def both : Cell := (Cell.new.write 1 .dismiss).write 2 .remove

/-- Acts where no later run waits, and lets go of the kept row. With none, a refused run takes the
refusal as a row it made. -/
def Cell.early (c : Cell) (run : Nat) (applied : Bool) : Cell :=
  match c.waiting with
  | none => if applied then c else ⟨.gone, none⟩
  | some w =>
    match split run w.runs with
    | none => c
    | some (_, _, post) =>
      if post.isEmpty then ⟨if applied then c.row else w.before.back, none⟩ else c

/-- The removal cut at an upgrade, then the dismissal refused. -/
theorem early_deletes : ((both.early 2 false).early 1 false).row = .gone := by decide

/-- Acts once no run waits, by the last settlement's outcome. -/
def Cell.latest (c : Cell) (run : Nat) (applied : Bool) : Cell :=
  match c.waiting with
  | none => c
  | some w =>
    match split run w.runs with
    | none => c
    | some (pre, _, post) =>
      if (pre ++ post).isEmpty then ⟨if applied then c.row else w.before.back, none⟩
      else ⟨c.row, some ⟨pre ++ post, w.before⟩⟩

/-- The removal cut at an upgrade, then the dismissal applied. -/
theorem latest_deletes : ((both.latest 2 false).latest 1 true).row = .gone := by decide

/-- Every order and outcome of the two, the removal refused, holds the refusal. -/
theorem cut_held :
    ((both.settle 2 false).settle 1 false).row = .held false ∧
      ((both.settle 2 false).settle 1 true).row = .held false ∧
      ((both.settle 1 false).settle 2 false).row = .held false ∧
      ((both.settle 1 true).settle 2 false).row = .held false := by decide

/-! ## The card, read from the refusals held, newest first -/

/-- The newest refusal held, by its place in the list, unless it is dismissed. -/
def card : List Cell → Option Nat
  | [] => none
  | c :: cs =>
    match c.row with
    | .gone => (card cs).map (· + 1)
    | .held true => none
    | .held false => some 0

theorem card_names : ∀ {cs : List Cell} {n : Nat}, card cs = some n →
    ∃ c, cs[n]? = some c ∧ c.row = .held false ∧ ∀ m < n, ∀ d, cs[m]? = some d → d.row = .gone
  | [], _, h => by simp [card] at h
  | c :: cs, n, h => by
    unfold card at h
    split at h
    · next hc =>
      obtain ⟨m, hm, rfl⟩ := Option.map_eq_some_iff.1 h
      obtain ⟨d, hd, hr, hl⟩ := card_names hm
      refine ⟨d, by simpa using hd, hr, fun k hk e he => ?_⟩
      cases k with
      | zero => simp at he; exact he ▸ hc
      | succ k => exact hl k (by omega) e (by simpa using he)
    · simp at h
    · next hc => simp at h; subst h; exact ⟨c, by simp, hc, by simp⟩

/-- No card where every refusal is gone, or the newest held is dismissed. -/
theorem card_empty : ∀ {cs : List Cell}, card cs = none →
    (∀ c ∈ cs, c.row = .gone) ∨
      ∃ (n : Nat) (c : Cell), cs[n]? = some c ∧ c.row = .held true ∧
        ∀ m < n, ∀ d, cs[m]? = some d → d.row = .gone
  | [], _ => .inl (by simp)
  | c :: cs, h => by
    unfold card at h
    split at h
    · next hc =>
      rcases card_empty (Option.map_eq_none_iff.1 h) with h | ⟨n, d, hd, hr, hl⟩
      · exact .inl fun d hd => (List.mem_cons.1 hd).elim (· ▸ hc) (h d)
      · refine .inr ⟨n + 1, d, by simpa using hd, hr, fun k hk e he => ?_⟩
        cases k with
        | zero => simp at he; exact he ▸ hc
        | succ k => exact hl k (by omega) e (by simpa using he)
    · next hc => exact .inr ⟨0, c, by simp, hc, by simp⟩
    · simp at h

/-! ## The entry a place keeps -/

/-- The newest refusal held, its dismissal cleared. -/
def cleared : List Cell → List Cell
  | [] => []
  | c :: cs =>
    match c.row with
    | .gone => c :: cleared cs
    | .held _ => { c with row := .held false } :: cs

/-- A refusal written at the place, `n` newer ones before it. -/
def arrived (cs : List Cell) (n : Nat) : List Cell := cleared (cs.insertIdx n .new)

structure Place where
  cells : List Cell
  noted : Option Nat

/-- The entry read again from the refusals. -/
def Place.of (cs : List Cell) : Place := ⟨cs, card cs⟩

inductive Place.Step : Place → Place → Prop where
  | arrive (n : Nat) : Step p (.of (arrived p.cells n))
  | run (n run : Nat) (o : Op) : Step p (.of (p.cells.modify n (·.write run o)))
  /-- An emptying's replay writes the refusals back as the outbox carried them. -/
  | replay (cs : List Cell) : Step p (.of cs)
  | settle (run : Nat) (applied : Bool) : Step p (.of (p.cells.map (·.settle run applied)))

inductive Place.Reach : Place → Prop where
  | start : Reach (.of [])
  | step : Reach p → Step p p' → Reach p'

/-- In every state a place's entry is its card. -/
theorem noted_card {p : Place} (h : p.Reach) : p.noted = card p.cells := by
  cases h with
  | start => rfl
  | step _ s => cases s <;> rfl

theorem cleared_card : ∀ {cs : List Cell}, card (cleared cs) = none → ∀ c ∈ cs, c.row = .gone
  | [], _ => by simp
  | c :: cs, h => by
    unfold cleared at h
    split at h
    · next hc =>
      simp only [card, hc, Option.map_eq_none_iff] at h
      exact fun d hd => (List.mem_cons.1 hd).elim (· ▸ hc) (cleared_card h d)
    · simp [card] at h

/-- A place has a card once a refusal is written there, however old. -/
theorem arrived_shows {cs : List Cell} {n : Nat} (hn : n ≤ cs.length) :
    card (arrived cs n) ≠ none := by
  intro h
  have := cleared_card h .new ((List.mem_insertIdx hn).2 (.inl rfl))
  simp [Cell.new] at this

/-- A refusal written behind a dismissed one, nothing cleared. -/
theorem late_hides :
    card ([(Cell.new.write 1 .dismiss).settle 1 true].insertIdx 1 .new) = none := by decide

/-! ## Work: Home reads its cards -/

/-- The entries Home pages. -/
def entries (ps : List Place) : List Place := ps.filter (·.noted.isSome)

/-- The documents a page of entries reads: each entry, and the refusal it names. -/
def reads (page : List Place) : Nat := page.length + (page.filterMap (·.noted)).length

/-- Every entry is a card, and a page of `n` reads at most two documents a card. -/
theorem home_reads {ps : List Place} (h : ∀ p ∈ ps, p.Reach) (n k : Nat) :
    (∀ p ∈ entries ps, card p.cells ≠ none) ∧
      ∀ page ∈ pages n k (entries ps), reads page ≤ 2 * n := by
  refine ⟨fun p hp => ?_, fun page hp => ?_⟩
  · obtain ⟨hm, hs⟩ := List.mem_filter.1 hp
    rw [← noted_card (h p hm)]
    exact fun hn => by simp [hn] at hs
  · have := page_reads n k _ page hp
    have := List.length_filterMap_le (·.noted) page
    unfold reads
    omega

/-- Two places, one with `m + 1` refusals and one with one: Home reads four documents. -/
theorem home_two (m : Nat) :
    reads (entries [.of (List.replicate (m + 1) .new), .of [.new]]) = 4 := by
  simp [reads, entries, Place.of, card, Cell.new, List.replicate_succ]

/-- Paging refusals, the first `m` read are one place's where it holds `m` newer than the next's. -/
theorem every_reads (m p q : Nat) : ∀ x ∈ (List.replicate m p ++ [q]).take m, x = p := by
  intro x hx
  rw [List.take_append_of_le_length (by simp)] at hx
  exact List.eq_of_mem_replicate (List.mem_of_mem_take hx)

/-! ## The designs that hide one, on two refusals, `new` the newer -/

/-- The card as a row, with the image its first waiting writer kept. -/
structure Noted where
  names : Option Nat
  waiting : Option (Nat × Option Nat)
  deriving DecidableEq, Repr

def Noted.write (n : Noted) (run : Nat) (to : Option Nat) : Noted :=
  ⟨to, some (run, (n.waiting.map (·.2)).getD n.names)⟩

def Noted.settle (n : Noted) (run : Nat) (applied : Bool) : Noted :=
  match n.waiting with
  | some (last, before) => if last = run then ⟨if applied then n.names else before, none⟩ else n
  | none => n

/-- Run 1 removes the newer and is applied, run 2 removes the older and is refused. -/
theorem imaged_hides :
    let newer := ((Cell.new.write 1 .remove).settle 1 true).settle 2 false
    let older := ((Cell.new.write 2 .remove).settle 1 true).settle 2 false
    let noted : Noted :=
      ((((⟨some 0, none⟩ : Noted).write 1 (some 1)).write 2 none).settle 1 true).settle 2 false
    newer.row = .gone ∧ older.row = .held false ∧ noted.names = some 0 ∧
      card [newer, older] = some 1 := by decide

/-- Run 1 dismisses the newer and is refused, run 2 removes it and is applied: handed its mark, the
older shows no card though no dismissal was accepted; read alone, it does. -/
theorem inherit_hides :
    let newer := (((Cell.new.write 1 .dismiss).write 2 .remove).settle 1 false).settle 2 true
    let marked := ((Cell.new.write 2 .dismiss).settle 1 false).settle 2 true
    card [newer, marked] = none ∧ card [newer, Cell.new] = some 1 := by decide

/-- Dismissed, then removed, and an older one written while the removal waits: refused, the removal
would return the dismissed one over it. -/
theorem marked_hides : card [⟨.held true, none⟩, .new] = none := by decide

theorem returned_shows :
    card [((((Cell.new.write 1 .dismiss).settle 1 true).write 2 .remove).settle 2 false), .new] =
      some 0 := by decide

/-! ## The cards that come back -/

/-- The newest dismissed and then removed, both applied: the older one's card shows. -/
theorem uncovers :
    card [(((Cell.new.write 1 .dismiss).settle 1 true).write 2 .remove).settle 2 true, Cell.new] =
      some 1 := by decide

/-- A dismissal applied while a removal of the same refusal waits, then the removal refused: the
card is back, and the refusal held. -/
theorem dismissal_returns :
    card [(((Cell.new.write 1 .dismiss).write 2 .remove).settle 1 true).settle 2 false] =
      some 0 := by decide

/-- Dismissed twice, the first refused and the second applied. -/
theorem dismissed_twice :
    card [(((Cell.new.write 1 .dismiss).write 2 .dismiss).settle 1 false).settle 2 true] =
      some 0 := by decide

end Embedded.Refusals
