/-!
# Removal: withholding, ordering, the re-key, the keyless cleanup and the relay

The executable model of `docs/spec/sync/keys.yaml` (Added, Generation, Anchored, Appended) and
`docs/spec/sync/peers.yaml` (Room, Admitted) as revision 7 states removal (the re-key waits for
the deployment's order; no provisional generation), R8 and L12.

* **Own keys alone** (`reaches_only`, `takes`, `no_wait`, `untold_relays`; owner, 2026-12-29,
  which ends the ruling of 2026-12-06 that a delete a peer told withholds at once): an end
  withholds an account its log removed, one a membership delete the deployment delivered it
  names, and one its own run removed, and no other. A frame names no delete and no message
  carries one, so a frame waits on its anchor's log alone and that wait ends by the log; a frame
  reaches an account only from an end that does not withhold it, and what an end wrote while it
  withheld can reach the account through an end told nothing, until the log orders the removal.
* **Withheld, ordered** (`ordered_withheld`; review 5, N7): a relayer streams the log to a
  frame's anchor before the frame, and crosses no frame to an account the log it holds removed.
  So in every reachable network, over any relay path and in any order, a removed account
  receives no frame written after the log its author held ordered the removal, save its own.
* **A withheld account is not held** (`Held.held_sound`, `release_whole`, `released_reaches`,
  `half_open`, `withheld_quiet`, `now_sees`, `learns_no_more`, `hold_needed`, `signer_faults`;
  owner, 2026-12-29): an end holds a room with a key only while its keys do not withhold the key's
  account. A withhold ends this end's side of a session and tells the far end nothing, so a session
  that stood stays half open: the far end keeps its side, nothing crosses in it either way, and
  none opens while the withhold stands. A release is a new hold, as its logs coming to seat a key
  is. A thing no seated key signed is skipped, and only a signature failing under a seated key
  refuses a link. As built (`Held.today_released_strands`, `today_released_silent`,
  `today_refuses`) a released withhold left its link silent and an honest link was refused
  `identity`.
* **A link of a key no room seats ends** (`Held.held_sound`, `removed_ends`, `end_needed`): where
  an end's log orders the far account's `Remove`, the end ends the link, whether it holds a session
  on it or none, and takes no link of that key again.
* **The re-key** (`removed_excluded`, `newest_opens`): the deployment orders a `Remove` and its
  `Key`, wrapped to the remaining members and naming the generation it replaces as its one `prev`;
  no coalition of removed accounts derives a generation keyed past its removal, whatever earlier
  generations each holds, and a member the newest `Key` wraps opens every earlier one.
* **Keyless cleanup** (`backdated_refused`, `invited_refused`, `r3_keyless_stands`).
* **The owed `Anchor{}`** (`anchor_owed`, `anchor_pays`, `busy_anchor_lost`, `unheld_room_lost`): the
  remover owes its removals an anchor until the room's log holds one past the newest, read from the
  two logs and kept in no row.
* **The owed `Remove`** (`owed_survives`; review 6, F6): every holder owes it, so no remover's
  conviction strands a held delete.
* **Scope** (review 6, N3): one log, never split, never re-adding an account, with every frame held
  at or below its holder's log (`Inv.anchor_le`), which Room's rule that an end relays no frame
  anchored past the log it holds keeps. A split is raised, never a proof
  (`RoomOrder.honest_count_unrefuted`); a re-added account is a new room author.
* **Unlisted** (`unlisted_while_removed`, `relisted`, `refused_once`).
-/

namespace Embedded
namespace RoomRemove

/-! ## Withholding

An end withholds an account by its own keys alone (owner, 2026-12-29): the log it holds orders the
account's removal, the deployment delivered it a delete of the account's membership row, or its
own run deleted that row. No peer's word makes an end withhold, a frame names no delete and no
message carries one, so a frame waits on its anchor's log and on nothing else. -/

/-- A room frame: its author's account, the frames it names (at most two, never waited on), and
its anchor, the length of the log of ordered removals its author held. -/
structure Frame where
  author : Nat
  refs : List Nat
  anchor : Nat

structure Net where
  /-- Every frame written, by id. -/
  frame : Nat → Frame
  written : List Nat
  /-- The frames each account's end holds. -/
  held : Nat → List Nat
  /-- The accounts each end's keys withhold apart from the log: those a membership delete the
  deployment delivered it names, and those its own run removed. -/
  told : Nat → List Nat
  /-- The deployment's ordered `Remove`s: the account each removed, in order. -/
  log : List Nat
  /-- How far each account's end holds that log. -/
  len : Nat → Nat

def upd {α : Type} (f : Nat → α) (k : Nat) (v : α) : Nat → α := fun k' => if k' = k then v else f k'

/-- The accounts an end withholds: those its keys were told of, and those the log it holds
removed. -/
def withholds (n : Net) (k : Nat) : Nat → Prop :=
  fun a => a ∈ n.told k ∨ a ∈ n.log.take (n.len k)

inductive Step : Net → Net → Prop where
  /-- An end writes a frame naming any frames, waiting on none, anchored at the log it holds. -/
  | write (n : Net) (k f : Nat) (refs : List Nat) (hf : f ∉ n.written) :
      Step n { n with frame := upd n.frame f ⟨k, refs, n.len k⟩,
                      written := f :: n.written, held := upd n.held k (f :: n.held k) }
  /-- An honest end relays a frame it holds to an account it does not withhold, having streamed it
  the log to the frame's anchor first; it asks nothing else of what the far end holds. -/
  | send (n : Net) (j k f : Nat) (hj : f ∈ n.held j) (hk : ¬ withholds n j k)
      (ha : (n.frame f).anchor ≤ n.len k) :
      Step n { n with held := upd n.held k (f :: n.held k) }
  /-- The deployment orders a `Remove`. -/
  | order (n : Net) (a : Nat) : Step n { n with log := n.log ++ [a] }
  /-- An end takes the log's next entry, from the deployment or a link. -/
  | learn (n : Net) (k : Nat) (h : n.len k < n.log.length) :
      Step n { n with len := upd n.len k (n.len k + 1) }
  /-- An end's keys come to hold a delete, the deployment's or its own run's, or stop holding
  one. -/
  | tell (n : Net) (k : Nat) (told : List Nat) : Step n { n with told := upd n.told k told }

inductive Reach : Net → Prop where
  | init : Reach ⟨fun _ => ⟨0, [], 0⟩, [], fun _ => [], fun _ => [], [], fun _ => 0⟩
  | step {n m : Net} : Reach n → Step n m → Reach m

structure Inv (n : Net) : Prop where
  held_written : ∀ k f, f ∈ n.held k → f ∈ n.written
  anchored : ∀ f, f ∈ n.written → (n.frame f).anchor ≤ n.log.length
  anchor_le : ∀ k f, f ∈ n.held k → (n.frame f).anchor ≤ n.len k
  len_le : ∀ k, n.len k ≤ n.log.length
  ordered : ∀ k f, f ∈ n.held k → k ∈ n.log.take (n.frame f).anchor → (n.frame f).author = k

theorem mem_held_upd {h : Nat → List Nat} {k k' f x : Nat} :
    x ∈ upd h k (f :: h k) k' ↔ (k' = k ∧ x = f) ∨ x ∈ h k' := by
  simp only [upd]
  by_cases hk : k' = k
  · subst hk; simp
  · simp [hk]

theorem frame_upd {fr : Nat → Frame} {f g : Nat} {v : Frame} :
    upd fr f v g = if g = f then v else fr g := rfl

theorem take_mono {l : List Nat} {m n a : Nat} (h : m ≤ n) (ha : a ∈ l.take m) : a ∈ l.take n := by
  have : l.take m = (l.take n).take m := by rw [List.take_take, Nat.min_eq_left h]
  rw [this] at ha
  exact List.mem_of_mem_take ha

theorem take_append_le {l : List Nat} {m a : Nat} (h : m ≤ l.length) :
    (l ++ [a]).take m = l.take m := List.take_append_of_le_length h

theorem reach_inv {n : Net} (h : Reach n) : Inv n := by
  induction h with
  | init => exact ⟨fun _ _ h => by simp at h, fun _ h => by simp at h, fun _ _ h => by simp at h,
      fun _ => Nat.le_refl _, fun _ _ h => by simp at h⟩
  | @step n m _ hs ih =>
    cases hs with
    | write k f refs hf =>
      have hold : ∀ k' g, g ∈ n.held k' → g ≠ f := fun k' g hg he =>
        hf (he ▸ ih.held_written _ _ hg)
      refine ⟨fun k' g hg => ?_, fun g hg => ?_, fun k' g hg => ?_, ih.len_le,
        fun k' g hg hk => ?_⟩
      · dsimp only at hg ⊢
        rcases mem_held_upd.mp hg with ⟨_, rfl⟩ | hg
        · exact List.mem_cons_self
        · exact List.mem_cons_of_mem _ (ih.held_written _ _ hg)
      · dsimp only at hg ⊢
        rw [frame_upd]
        rcases List.mem_cons.mp hg with rfl | hg
        · simp only [↓reduceIte]; exact ih.len_le k
        · have hne : g ≠ f := fun he => hf (he ▸ hg)
          simp only [hne, ↓reduceIte]; exact ih.anchored g hg
      · dsimp only at hg ⊢
        rw [frame_upd]
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp
        · simp only [hold _ _ hg, ↓reduceIte]; exact ih.anchor_le _ _ hg
      · dsimp only at hg hk ⊢
        rw [frame_upd] at hk ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp
        · simp only [hold _ _ hg, ↓reduceIte] at hk ⊢; exact ih.ordered _ _ hg hk
    | send j k f hj hk ha =>
      refine ⟨fun k' g hg => ?_, ih.anchored, fun k' g hg => ?_, ih.len_le,
        fun k' g hg hk' => ?_⟩
      · dsimp only at hg ⊢
        rcases mem_held_upd.mp hg with ⟨_, rfl⟩ | hg
        · exact ih.held_written _ _ hj
        · exact ih.held_written _ _ hg
      · dsimp only at hg ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact ha
        · exact ih.anchor_le _ _ hg
      · dsimp only at hg hk' ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact absurd (Or.inr (take_mono (ih.anchor_le _ _ hj) hk')) hk
        · exact ih.ordered _ _ hg hk'
    | order a =>
      refine ⟨ih.held_written, fun g hg => Nat.le_trans (ih.anchored g hg) (by simp),
        ih.anchor_le, fun k => Nat.le_trans (ih.len_le k) (by simp), fun k g hg hk => ?_⟩
      dsimp only at hg hk ⊢
      rw [take_append_le (Nat.le_trans (ih.anchor_le _ _ hg) (ih.len_le k))] at hk
      exact ih.ordered _ _ hg hk
    | learn k hl =>
      refine ⟨ih.held_written, ih.anchored, fun k' g hg => ?_, fun k' => ?_, ih.ordered⟩
      · dsimp only [upd]
        split
        · subst_vars; exact Nat.le_succ_of_le (ih.anchor_le _ _ hg)
        · exact ih.anchor_le _ _ hg
      · dsimp only [upd]
        split
        · subst_vars; exact hl
        · exact ih.len_le k'
    | tell k told =>
      exact ⟨ih.held_written, ih.anchored, ih.anchor_le, ih.len_le, ih.ordered⟩

/-- **Ordered withheld** (review 5, N7). In every reachable network, an account's end holds no
frame anchored past the log entry that removed it, save its own: a relayer streams the log to a
frame's anchor first and crosses nothing to an account its log removed. -/
theorem ordered_withheld {n : Net} (h : Reach n) {r f : Nat} (hf : f ∈ n.held r)
    (ho : r ∈ n.log.take (n.frame f).anchor) : (n.frame f).author = r :=
  (reach_inv h).ordered r f hf ho

/-- **Own keys alone.** A frame comes to an account's end only as its own write, or from an end
that holds it and does not withhold the account: one the deployment delivered no delete of the
account, whose own run made none, and whose log does not order the account's removal. -/
theorem reaches_only {n m : Net} (hs : Step n m) {k f : Nat} (hm : f ∈ m.held k)
    (hn : f ∉ n.held k) :
    (m.frame f).author = k ∨
      ∃ j, f ∈ n.held j ∧ k ∉ n.told j ∧ k ∉ n.log.take (n.len j) := by
  cases hs with
  | write k' f' refs hf =>
    dsimp only at hm ⊢
    rcases mem_held_upd.mp hm with ⟨rfl, rfl⟩ | hm
    · left; simp [frame_upd]
    · exact absurd hm hn
  | send j k' f' hj hk ha =>
    dsimp only at hm ⊢
    rcases mem_held_upd.mp hm with ⟨rfl, rfl⟩ | hm
    · exact Or.inr ⟨j, hj, fun h => hk (Or.inl h), fun h => hk (Or.inr h)⟩
    · exact absurd hm hn
  | order a => exact absurd hm hn
  | learn k' hl => exact absurd hm hn
  | tell k' told => exact absurd hm hn

/-- **Nothing waits on what a frame names**: an end takes a frame from one that holds it and does
not withhold it as soon as it holds the log to the frame's anchor, whatever else it holds. -/
theorem takes {n : Net} {j k f : Nat} (hj : f ∈ n.held j) (hk : ¬ withholds n j k)
    (ha : (n.frame f).anchor ≤ n.len k) : ∃ m, Step n m ∧ f ∈ m.held k :=
  ⟨_, .send n j k f hj hk ha, mem_held_upd.mpr (Or.inl ⟨rfl, rfl⟩)⟩

/-- **No frame waits**: the one wait, on the anchor's log, is ended by the log's own entries. From
every reachable network, a frame an end holds reaches any account that end does not withhold. -/
theorem no_wait : ∀ (d : Nat) {n : Net}, Reach n → ∀ {j k f : Nat}, f ∈ n.held j →
    ¬ withholds n j k → (n.frame f).anchor - n.len k = d → ∃ m, Reach m ∧ f ∈ m.held k := by
  intro d
  induction d with
  | zero =>
    intro n h j k f hj hk hd
    obtain ⟨m, hs, hm⟩ := takes hj hk (Nat.le_of_sub_eq_zero hd)
    exact ⟨m, .step h hs, hm⟩
  | succ d ih =>
    intro n h j k f hj hk hd
    have inv := reach_inv h
    have hjk : j ≠ k := by
      intro he
      subst he
      have := inv.anchor_le _ _ hj
      omega
    have hlt : n.len k < n.log.length := by
      have h1 := inv.anchor_le _ _ hj
      have h2 := inv.len_le j
      omega
    refine ih (.step h (.learn n k hlt)) (j := j) (k := k) (f := f) hj ?_ ?_
    · intro hw
      apply hk
      simpa [withholds, upd, hjk] using hw
    · simp [upd]; omega

/-- **A release is the event**: where an end's keys stop withholding an account its log does not
remove, every frame it holds reaches that account, the frames it wrote and took while it withheld
among them. Nothing is kept for the wait: the end holds the room anew (`Held.release_whole`). -/
theorem released_reaches {n : Net} (h : Reach n) {j k f : Nat} (hj : f ∈ n.held j)
    (ho : k ∉ n.log.take (n.len j)) (told : List Nat) (ht : k ∉ told) :
    ∃ m, Reach m ∧ f ∈ m.held k := by
  refine no_wait _ (.step h (.tell n j told)) (j := j) (k := k) (f := f) hj ?_ rfl
  rintro (hw | hw)
  · exact ht (by simpa [upd] using hw)
  · exact ho hw

/-- **What answer A gives up.** A frame an end wrote while its keys withheld an account reaches
that account through an end whose keys were told nothing: here end 0 withholds account 2, writes
frame 0, and end 1 relays it. No rule run at end 1 can prevent it; the log's order ends it
(`ordered_withheld`). -/
theorem untold_relays :
    ∃ n, Reach n ∧ 2 ∈ n.told 0 ∧ (n.frame 0).author = 0 ∧ 0 ∈ n.held 2 := by
  let n0 : Net := ⟨fun _ => ⟨0, [], 0⟩, [], fun _ => [], fun _ => [], [], fun _ => 0⟩
  have r1 := Reach.step Reach.init (Step.tell n0 0 [2])
  have r2 := Reach.step r1 (Step.write _ 0 0 [] (by simp [n0]))
  have r3 := Reach.step r2 (Step.send _ 0 1 0 (by simp [upd]) (by simp [withholds, upd, n0])
    (by simp [upd, n0]))
  have r4 := Reach.step r3 (Step.send _ 1 2 0 (by simp [upd]) (by simp [withholds, upd, n0])
    (by simp [upd, n0]))
  exact ⟨_, r4, by simp [upd], by simp [upd], by simp [upd]⟩

/-! ## A session is a hold, and a withheld account is not held (F3, the released withhold)

One link between an end `b` and a device of account `x`. `b` writes a frame `F`; `x` brings a
frame `G` signed by a device `m` that `b`'s logs may not seat yet. Each end says `hello` once a
session and streams then what the far end lacks; after it, only what it newly takes. Each end has
its own side of a session, and `b`'s log may order `x`'s `Remove`, after which no room of `b`'s
seats `x`'s key.

As built (`today`), a session stands while the link does. An end that withholds the far account
says no `hello` and streams nothing, and when its keys stop withholding nothing says the `hello`
or streams what it skipped; a frame whose signer the logs do not seat refuses the link `identity`.
Now (`now`) an end holds a room with a key only while its keys do not withhold the key's account:
a withhold ends the end's own side, telling the far end nothing, and it holds anew when they stop or
when its logs come to seat a key, so each is a new session on both sides. -/

namespace Held

inductive Rule where
  | today
  | now
  deriving DecidableEq

inductive Ev where
  /-- The link opens, or ends and opens again. -/
  | link
  /-- `b`'s keys come to withhold `x`, and stop. -/
  | withhold
  | release
  /-- `b`'s logs come to seat `m`. -/
  | entry
  /-- `b` writes `F`; `x` comes to hold `G`. -/
  | write
  | brought
  /-- `b`'s log orders `x`'s `Remove`. -/
  | removed
  deriving DecidableEq

structure S where
  up : Bool := false
  withheld : Bool := false
  removed : Bool := false
  seated : Bool := false
  /-- `b`'s side of a session stands; `x`'s does, and `b` said its `hello` in it. -/
  held : Bool := false
  joined : Bool := false
  greeted : Bool := false
  f : Bool := false
  xf : Bool := false
  g : Bool := false
  bg : Bool := false
  /-- `F` crossed to `x` while `b` withheld it; the link was refused `identity`. -/
  leaked : Bool := false
  refused : Bool := false
  deriving DecidableEq, Repr

/-- A session opens under `now`: both say `hello` and each streams what the other lacks; `b` takes
`G` where its logs seat the signer and skips it where they do not. -/
def join (s : S) : S :=
  { s with held := true, joined := true, greeted := true, xf := s.xf || s.f,
           bg := s.bg || (s.g && s.seated), leaked := s.leaked || (s.f && s.withheld) }

/-- The link ends, and with it both sides. -/
def ended (s : S) : S := { s with up := false, held := false, joined := false, greeted := false }

def step (rule : Rule) (s : S) : Ev → S
  | .link =>
    if s.removed then ended s
    else match rule with
    | .now =>
      if s.withheld then { s with up := true, held := false, joined := false, greeted := false }
      else join { s with up := true }
    | .today =>
      if s.withheld then
        { s with up := true, held := true, joined := true, greeted := false, refused := false }
      else if s.g && !s.seated then { ended s with refused := true }
      else { s with up := true, held := true, joined := true, greeted := true, refused := false,
                    xf := s.xf || s.f, bg := s.bg || s.g }
  | .withhold =>
    match rule with
    | .now => { s with withheld := true, held := false }
    | .today => { s with withheld := true }
  | .release =>
    match rule with
    | .now => if s.up then join { s with withheld := false } else { s with withheld := false }
    | .today => { s with withheld := false }
  | .entry =>
    match rule with
    | .now => if s.held then join { s with seated := true } else { s with seated := true }
    | .today => { s with seated := true }
  | .write =>
    if s.f then s
    else match rule with
      | .now => { s with f := true, xf := s.held }
      | .today => { s with f := true, xf := s.held && !s.withheld }
  | .brought =>
    if s.g then s
    else match rule with
      | .now => { s with g := true, bg := s.held && s.seated }
      | .today =>
        if s.held && s.greeted then
          if s.seated then { s with g := true, bg := true }
          else { ended s with g := true, refused := true }
        else { s with g := true }
  | .removed => { ended s with removed := true }

def run (rule : Rule) (events : List Ev) : S := events.foldl (step rule) {}

/-- **As built, a released withhold strands what it skipped**: `b` withheld `x` as the link
opened, wrote, and stopped withholding. Until the link ends and opens again, `x` never holds the
frame, whatever else happens. -/
def skipped (s : S) : Bool := s.up && !s.withheld && s.f && !s.xf && !s.greeted

theorem skipped_step_all : ∀ a b c d e f g h i j k l m : Bool,
    skipped ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩ = true →
      ∀ ev ∈ [Ev.release, .entry, .write, .brought],
        skipped (step .today ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩ ev) = true := by
  decide

theorem today_released_strands (es : List Ev) (hl : Ev.link ∉ es) (hw : Ev.withhold ∉ es)
    (hr : Ev.removed ∉ es) :
    skipped (es.foldl (step .today) (run .today [.withhold, .link, .write, .release])) = true := by
  suffices ∀ s, skipped s = true → skipped (es.foldl (step .today) s) = true from this _ (by decide)
  induction es with
  | nil => exact fun _ hs => hs
  | cons e es ih =>
    intro s hs
    have h1 : e ≠ .link := fun heq => hl (heq ▸ List.mem_cons_self)
    have h2 : e ≠ .withhold := fun heq => hw (heq ▸ List.mem_cons_self)
    have h3 : e ≠ .removed := fun heq => hr (heq ▸ List.mem_cons_self)
    refine ih (fun hm => hl (List.mem_cons_of_mem _ hm)) (fun hm => hw (List.mem_cons_of_mem _ hm))
      (fun hm => hr (List.mem_cons_of_mem _ hm)) _ ?_
    obtain ⟨a, b, c, d, e', f, g, h, i, j, k, l, m⟩ := s
    exact skipped_step_all a b c d e' f g h i j k l m hs e (by cases e <;> simp_all)

/-- **As built, the far end waits too**: `x` streams nothing before `b`'s `hello`, which a `b`
that withheld it as the link opened never says. -/
theorem today_released_silent :
    let s := run .today [.withhold, .link, .release, .entry, .brought]
    s.up = true ∧ s.withheld = false ∧ s.seated = true ∧ s.g = true ∧ s.bg = false := by decide

/-- **F3, as built**: a frame whose signer the logs do not seat yet refuses an honest link. -/
theorem today_refuses : (run .today [.link, .brought]).refused = true := by decide

/-- What holds now in every state. `b`'s side stands exactly while the link does and `b` does not
withhold `x`; `x`'s side stands wherever `b`'s does, and past it only where `b` withholds; no link
stands to a removed `x`; in `b`'s side each end holds what the other does, save a frame whose
signer is not seated; `x` sees no side without a `hello`; nothing crossed to a withheld account and
no link was refused for a signer. -/
def sound (s : S) : Bool :=
  !s.leaked && !s.refused && (s.held == (s.up && !s.withheld)) && (!s.held || s.joined)
    && (!s.joined || s.up) && (!s.joined || s.held || s.withheld) && (s.greeted == s.joined)
    && !(s.removed && s.up) && (!s.xf || s.f) && (!s.bg || (s.g && s.seated))
    && (!s.held || ((!s.f || s.xf) && (!(s.g && s.seated) || s.bg)))

/-- A step that leaves `b` withholding opens no side at `x` and crosses nothing either way. -/
def quiet (s t : S) : Bool :=
  !t.withheld || ((!t.joined || s.joined) && t.xf == s.xf && t.bg == s.bg)

def events : List Ev := [.link, .withhold, .release, .entry, .write, .brought, .removed]

theorem events_all (e : Ev) : e ∈ events := by cases e <;> simp [events]

theorem sound_step_all : ∀ a b c d e f g h i j k l m : Bool,
    sound ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩ = true →
      ∀ ev ∈ events,
        sound (step .now ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩ ev) = true ∧
          (c = true → (step .now ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩ ev).removed = true) ∧
          quiet ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩
            (step .now ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩ ev) = true := by
  decide

theorem step_sound (s : S) (h : sound s = true) (ev : Ev) :
    sound (step .now s ev) = true ∧ (s.removed = true → (step .now s ev).removed = true) ∧
      quiet s (step .now s ev) = true := by
  obtain ⟨a, b, c, d, e, f, g, h', i, j, k, l, m⟩ := s
  exact sound_step_all a b c d e f g h' i j k l m h ev (events_all ev)

/-- **Every wait ends at its event**: after any events, in any order and number, wherever the
link stands and `b` does not withhold `x`, `x` holds what `b` wrote and `b` holds what `x` brought
once its logs seat the signer; nothing crossed while `b` withheld, a session is half open only while
it withholds, and no link stands to a removed `x`. -/
theorem held_sound (es : List Ev) : sound (run .now es) = true := by
  suffices ∀ s, sound s = true → sound (es.foldl (step .now) s) = true from this _ (by decide)
  induction es with
  | nil => exact fun _ h => h
  | cons e es ih => exact fun s h => ih _ (step_sound s h e).1

theorem release_all : ∀ a b c d e f g h i j k l m : Bool,
    sound ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩ = true →
      let s := step .now ⟨a, b, c, d, e, f, g, h, i, j, k, l, m⟩ .release
      (!s.up || (s.held && s.joined && (!s.f || s.xf) && (!(s.g && s.seated) || s.bg)))
        = true := by
  decide

/-- **A release ends the wait**: after any events, the moment `b`'s keys stop withholding `x` on
a standing link both sides stand, `x` holds what `b` wrote while it withheld, and `b` holds what
`x` brought where its logs seat the signer. -/
theorem release_whole (es : List Ev) :
    let s := step .now (run .now es) .release
    (!s.up || (s.held && s.joined && (!s.f || s.xf) && (!(s.g && s.seated) || s.bg))) = true := by
  have h := held_sound es
  generalize run .now es = s at h ⊢
  obtain ⟨a, b, c, d, e, f, g, h', i, j, k, l, m⟩ := s
  exact release_all a b c d e f g h' i j k l m h

/-- A withhold over a standing session leaves it half open: `b`'s side ends and `x`'s stands. -/
theorem half_open :
    let s := run .now [.link, .withhold]
    s.up = true ∧ s.held = false ∧ s.joined = true := by decide

/-- **Nothing is said in a half-open session**: from every reachable state, a step that leaves `b`
withholding opens no side at `x`, gives `x` nothing `b` wrote and `b` nothing `x` brought. -/
theorem withheld_quiet (es : List Ev) (e : Ev) :
    quiet (run .now es) (step .now (run .now es) e) = true :=
  (step_sound _ (held_sound es) e).2.2

/-- **A removal ends the link for good**: whatever came before the `Remove` and whatever follows
it, the link does not stand again. -/
theorem removed_ends (es es' : List Ev) : (run .now (es ++ Ev.removed :: es')).up = false := by
  have stays : ∀ (es' : List Ev) (s : S), sound s = true → s.removed = true →
      (es'.foldl (step .now) s).up = false := by
    intro es'
    induction es' with
    | nil =>
      intro s h hr
      obtain ⟨up, withheld, removed, seated, held, joined, greeted, f, xf, g, bg, leaked,
        refused⟩ := s
      revert h hr
      cases up <;> cases removed <;> simp [sound]
    | cons e es' ih =>
      exact fun s h hr => ih _ (step_sound s h e).1 ((step_sound s h e).2.1 hr)
  simp only [run, List.foldl_append, List.foldl_cons]
  exact stays es' _ (step_sound _ (held_sound es) .removed).1 rfl

/-- The two traces main strands (`today_released_strands`, `today_released_silent`), now. -/
theorem released_ends :
    (run .now [.withhold, .link, .write, .release]).xf = true ∧
    (run .now [.withhold, .link, .release, .entry, .brought]).bg = true := by decide

/-- What the far end sees of the room on a standing link: nothing, a session in which `b` said no
`hello`, or a session. -/
inductive Seen where
  | nothing
  | silent
  | session
  deriving DecidableEq

def far (s : S) : Seen :=
  if !s.joined then .nothing else if s.greeted then .session else .silent

/-- As built a withheld end sees a session with no `hello`, which nothing else shows it. -/
theorem today_shows : far (run .today [.withhold, .link]) = .silent := by decide

/-- **No silent session**, after any events: what the far end sees is its own side, never one
without a `hello`. A withheld end's side is one that stood when the withhold came
(`withheld_quiet`). -/
theorem now_sees (es : List Ev) :
    far (run .now es) = if (run .now es).joined then .session else .nothing := by
  have h := held_sound es
  generalize run .now es = s at h ⊢
  obtain ⟨up, withheld, removed, seated, held, joined, greeted, f, xf, g, bg, leaked,
    refused⟩ := s
  revert h
  cases joined <;> cases greeted <;> simp [sound, far]

/-- What an end shows a key of a room: whether it seats the room with the key, and whether its
keys withhold the key's account. -/
def shown (rule : Rule) (seats withheld : Bool) : Seen :=
  match rule, seats, withheld with
  | _, false, _ => .nothing
  | _, true, false => .session
  | .today, true, true => .silent
  | .now, true, true => .nothing

/-- **A withheld end learns nothing it did not learn as built**: what a new link shows it now is a
function of what it showed then, and being withheld shows as not being seated does. -/
theorem learns_no_more (seats withheld : Bool) :
    shown .now seats withheld =
      (match shown .today seats withheld with | .silent => .nothing | seen => seen) ∧
    shown .now true true = shown .now false withheld := by
  cases seats <;> cases withheld <;> simp [shown]

/-- The hold anew at the signer's entry is needed: without it a frame skipped before the entry is
never told again. -/
def entryOnly (s : S) : Ev → S
  | .entry => { s with seated := true }
  | e => step .now s e

theorem hold_needed :
    let s := [Ev.link, .brought, .entry].foldl entryOnly {}
    s.held = true ∧ s.seated = true ∧ s.g = true ∧ s.bg = false := by decide

/-- The ending is needed: where the `Remove` takes the sides alone, a link of a key no room seats
stands, as it does when a withhold took the session first and left the removal nothing to end. -/
def unended (s : S) : Ev → S
  | .removed => { ended s with up := s.up, removed := true }
  | e => step .now s e

theorem end_needed :
    let s := [Ev.link, .withhold, .removed].foldl unended {}
    s.up = true ∧ s.removed = true ∧ s.held = false := by decide

/-- What an end's logs say of a signer, and what it does with a thing the signer signed. -/
inductive Signer where
  | seated
  | unseated
  deriving DecidableEq

inductive Took where
  | taken
  /-- Not taken; the link stands, and the far end tells it again at the next hold. -/
  | skipped
  /-- The link is refused `identity`. -/
  | fault
  deriving DecidableEq

def took (signer : Signer) (valid : Bool) : Took :=
  match signer, valid with
  | .seated, true => .taken
  | .seated, false => .fault
  | .unseated, _ => .skipped

/-- **F3**: a link is refused only for a signature that fails under a key the logs seat. -/
theorem signer_faults (signer : Signer) (valid : Bool) :
    took signer valid = .fault ↔ signer = .seated ∧ valid = false := by
  cases signer <;> cases valid <;> simp [took]

end Held

/-! ## The re-key at the deployment's order -/

/-- The terms of a removal's keys: an account's own secret, an ordered `Key`'s generation, its wrap
to an account, and its one `prev`, the generation it replaces sealed under it. -/
inductive K where
  | acct (a : Nat)
  | key (g : Nat)
  | wrapK (a g : Nat)
  | prevK (g g' : Nat)
deriving DecidableEq

inductive Derives (C : List K) : K → Prop where
  | known {t : K} : t ∈ C → Derives C t
  | openK {a g : Nat} : Derives C (.wrapK a g) → Derives C (.acct a) → Derives C (.key g)
  | chain {g g' : Nat} : Derives C (.prevK g g') → Derives C (.key g) → Derives C (.key g')

/-- **Removed excluded.** Any set `R` of accounts, holding every wrap and `prev` anyone was sent,
derives only generations in `G`: those wrapped to one of them and every one those link back to. So
a generation the deployment keyed past their removal, wrapped to the remaining members alone and
linking back only to earlier ones, is out of their reach, however many of them pool what they hold
(review 4, B5; review 5, N9: the ordered `Key`s and their `prev` in the context). -/
theorem removed_excluded {C : List K} {R : Nat → Prop} (G : Nat → Prop) {q : Nat}
    (hacct : ∀ a, K.acct a ∈ C → R a) (hG0 : ∀ a g, R a → K.wrapK a g ∈ C → G g)
    (hGc : ∀ g g', G g → K.prevK g g' ∈ C → G g') (hq : ¬ G q)
    (hsec : ∀ g, K.key g ∉ C) : ¬ Derives C (.key q) := by
  have key : ∀ t, Derives C t → (∀ g, t = .key g → G g) ∧ (∀ a, t = .acct a → R a) := by
    intro t h
    induction h with
    | known h => exact ⟨fun g he => absurd (he ▸ h) (hsec g), fun a he => hacct a (he ▸ h)⟩
    | @openK a g hwk _ _ ih2 =>
      refine ⟨fun g' he => ?_, by simp⟩
      cases he
      cases hwk with
      | known h => exact hG0 a g (ih2.2 a rfl) h
    | @chain g g' hp _ _ ih2 =>
      refine ⟨fun g'' he => ?_, by simp⟩
      cases he
      cases hp with
      | known h => exact hGc g _ (ih2.1 g rfl) h
  intro h
  exact hq ((key _ h).1 q rfl)

/-- Generations reachable from `g` through the `prev` links the ordered `Key`s carry. -/
inductive Chain (C : List K) : Nat → Nat → Prop where
  | refl (g : Nat) : Chain C g g
  | step {g g' g'' : Nat} : K.prevK g g' ∈ C → Chain C g' g'' → Chain C g g''

theorem chain_trans {C : List K} {a b c : Nat} (h1 : Chain C a b) (h2 : Chain C b c) :
    Chain C a c := by
  induction h1 with
  | refl => exact h2
  | step hp _ ih => exact .step hp (ih h2)

/-- **Newest opens.** A member the newest ordered `Key` wraps opens every generation it links back
to: one wrap of the newest opens the whole history, as before L08. -/
theorem newest_opens {C : List K} {a g g' : Nat} (hw : K.wrapK a g ∈ C) (ha : K.acct a ∈ C)
    (hc : Chain C g g') : Derives C (.key g') := by
  have hk : Derives C (.key g) := .openK (.known hw) (.known ha)
  clear hw ha
  induction hc with
  | refl => exact hk
  | step hp _ ih => exact ih (.chain (.known hp) hk)

/-! ## The keyless cleanup (R8) -/

/-- An entry of a keyless audience's log: its author device and what it does. -/
inductive E where
  | root (d : Nat)
  | add (d x : Nat)
  /-- Account `x`'s `Invited`, signed by its device `d` under an `Invite` device `i` signed. -/
  | invited (d i x : Nat)
  /-- The remover's anchor of removed device `r`, appended in the act that removes it. -/
  | anchor (d r : Nat)
  | key (d : Nat)
deriving DecidableEq, Repr

def E.author : E → Nat
  | .root d | .add d _ | .invited d _ _ | .anchor d _ | .key d => d

/-- The devices an entry stands on: its author, and for an `Invited` its `Invite`'s signer. -/
def E.rests : E → List Nat
  | .invited d i _ => [d, i]
  | e => [e.author]

/-- Revision 4: an entry stands unless an anchor in the log names a device it stands on; the cleanup
covers every entry past the root, wherever the deployment ordered it. -/
def stands (L : List E) (e : E) : Bool :=
  (match e with | .root _ => true | _ => false) || !L.any (fun f => match f with
    | .anchor _ r => e.rests.contains r | _ => false)

/-- Revision 3: a removed device's entries are voided past the first `Key` after its removal. -/
def stands3 (L : List E) (r : Nat) (i : Nat) : Bool :=
  match L[i]? with
  | none => false
  | some e => e.author != r || !((L.take i).any fun f => match f with | .key _ => true | _ => false)

/-- **Backdated refused** (R8). Once the remover's anchor is in a keyless audience, no entry of
the removed device past the root stands, in any position the deployment places it: a backdated
`Add` included. -/
theorem backdated_refused (L : List E) (d r x : Nat) (h : E.anchor d r ∈ L) :
    stands L (.add r x) = false := by
  simp only [stands, E.rests, E.author, Bool.false_or, Bool.not_eq_false', List.any_eq_true]
  exact ⟨_, h, by simp⟩

/-- **No invite outlives its signer** (R8). The same anchor voids an `Invited` under an `Invite`
the removed device signed, whoever joined, and an `Invited` the removed device itself signed. -/
theorem invited_refused (L : List E) (d r x other : Nat) (h : E.anchor d r ∈ L) :
    stands L (.invited other r x) = false ∧ stands L (.invited r other x) = false := by
  constructor <;>
  · simp only [stands, E.rests, Bool.false_or, Bool.not_eq_false', List.any_eq_true]
    exact ⟨_, h, by simp⟩

/-- **Order-free** (R8). Whether an entry stands depends on which entries the log holds, not on
their order: a deployment that reorders or rolls back a keyless log changes no verdict on a
prefix it serves whole. -/
theorem stands_perm {L L' : List E} (hp : List.Perm L L') (e : E) : stands L e = stands L' e := by
  simp only [stands, hp.any_eq]

/-- **Revision 3 left it standing.** Under revision 3's rule a keyless audience holds no `Key`,
so a thief's `Add` the deployment places after the removal stands; revision 4 refuses it. -/
theorem r3_keyless_stands :
    stands3 [.root 1, .anchor 1 2, .add 2 9] 2 2 = true ∧
    stands [.root 1, .anchor 1 2, .add 2 9] (.add 2 9) = false := by
  decide

/-! ## The owed `Anchor{}` -/

/-- One remover and one keyless room: the account log's length, the places of the removals this
device's entries made in it, newest first, the anchor in flight, the longest anchor the room's log
holds, which covers every removal placed before it, and the debt row only the rules replaced kept. -/
structure Debt where
  len : Nat
  removed : List Nat
  flight : Option Nat
  covered : Nat
  row : Bool

/-- **The debt is read, never kept**: the newest removal is not covered. -/
def owed (s : Debt) : Bool :=
  match s.removed with
  | [] => false
  | r :: _ => decide (s.covered ≤ r)

inductive Ev where
  /-- The account log orders a removal of this device's: a `Remove`, or a `Reset` that keeps it. -/
  | remove
  /-- Another entry takes the account log's tip. -/
  | other
  /-- A turn of the device: an anchor is signed where one is owed and none is in flight. -/
  | sign
  /-- The room's log orders the anchor in flight. -/
  | landed
  /-- The anchor in flight is refused or forgotten. -/
  | lost

def debt (s : Debt) : Ev → Debt
  | .remove => { s with len := s.len + 1, removed := s.len :: s.removed }
  | .other => { s with len := s.len + 1 }
  | .sign => if owed s && s.flight.isNone then { s with flight := some s.len } else s
  | .landed =>
      match s.flight with
      | some a => { s with flight := none, covered := max s.covered a }
      | none => s
  | .lost => { s with flight := none }

def Debt.init : Debt := ⟨0, [], none, 0, false⟩

structure Sound (s : Debt) : Prop where
  covered_le : s.covered ≤ s.len
  flight_le : ∀ a, s.flight = some a → a ≤ s.len
  below : ∀ r ∈ s.removed, r < s.len
  newest : ∀ r rest, s.removed = r :: rest → ∀ q ∈ rest, q < r

theorem debt_sound {s : Debt} (h : Sound s) (e : Ev) : Sound (debt s e) := by
  obtain ⟨hc, hf, hb, hn⟩ := h
  cases e with
  | remove =>
    refine ⟨Nat.le_succ_of_le hc, fun a ha => Nat.le_succ_of_le (hf a ha), fun r hr => ?_,
      fun r rest heq q hq => ?_⟩
    · rcases List.mem_cons.mp hr with rfl | hr
      · exact Nat.lt_succ_self _
      · exact Nat.lt_succ_of_lt (hb r hr)
    · simp only [debt, List.cons.injEq] at heq
      obtain ⟨rfl, rfl⟩ := heq
      exact hb q hq
  | other =>
    exact ⟨Nat.le_succ_of_le hc, fun a ha => Nat.le_succ_of_le (hf a ha),
      fun r hr => Nat.lt_succ_of_lt (hb r hr), hn⟩
  | sign =>
    simp only [debt]
    split
    · refine ⟨hc, fun a ha => ?_, hb, hn⟩
      simp at ha
      exact Nat.le_of_eq ha.symm
    · exact ⟨hc, hf, hb, hn⟩
  | landed =>
    simp only [debt]
    split
    · rename_i a ha
      exact ⟨Nat.max_le.mpr ⟨hc, hf a ha⟩, by simp, hb, hn⟩
    · exact ⟨hc, hf, hb, hn⟩
  | lost => exact ⟨hc, by simp [debt], hb, hn⟩

theorem debt_reached (es : List Ev) : Sound (es.foldl debt Debt.init) := by
  suffices ∀ s, Sound s → Sound (es.foldl debt s) from
    this _ ⟨Nat.le_refl _, by simp [Debt.init], by simp [Debt.init], by simp [Debt.init]⟩
  induction es with
  | nil => exact fun _ h => h
  | cons e es ih => exact fun _ h => ih _ (debt_sound h e)

/-- **No removal is forgotten.** A device that owes nothing has every removal covered, after any
events, whenever it first reads the room. -/
theorem anchor_owed (es : List Ev) (h : owed (es.foldl debt Debt.init) = false) :
    ∀ r ∈ (es.foldl debt Debt.init).removed, r < (es.foldl debt Debt.init).covered := by
  have hs := debt_reached es
  generalize es.foldl debt Debt.init = s at h hs ⊢
  intro r hr
  cases hl : s.removed with
  | nil => simp [hl] at hr
  | cons q rest =>
    simp [owed, hl] at h
    rw [hl] at hr
    rcases List.mem_cons.mp hr with rfl | hr
    · exact h
    · exact Nat.lt_trans (hs.newest q rest hl r hr) h

/-- **One anchor pays every removal before it**: with none in flight, a turn and the anchor's landing
leave nothing owed. -/
theorem anchor_pays {s : Debt} (h : Sound s) (hf : s.flight = none) :
    owed (debt (debt s .sign) .landed) = false := by
  cases ho : owed s with
  | false => simp [debt, ho, hf]
  | true =>
    have hm : max s.covered s.len = s.len := Nat.max_eq_right h.covered_le
    simp only [debt, ho, hf, Option.isNone_none, Bool.and_self, ite_true, hm]
    cases hl : s.removed with
    | nil => simp [owed]
    | cons r rest =>
      have := h.below r (by simp [hl])
      simp [owed]
      omega

/-- The rules this replaces: a row taken as the removal was made, for a room `held` then, and dropped
by the turn that signs or finds an append in flight. -/
def rowed (held : Bool) (s : Debt) : Ev → Debt
  | .remove => { debt s .remove with row := held }
  | .sign =>
      if s.row then { s with flight := some (s.flight.getD s.len), row := false } else s
  | e => debt s e

/-- A second removal while the first anchor flies is never covered. -/
theorem busy_anchor_lost :
    let s := [Ev.remove, .sign, .remove, .sign, .landed].foldl (rowed true) Debt.init
    owed s = true ∧ s.row = false := by
  decide

/-- A room first read after the removal has no row. -/
theorem unheld_room_lost :
    let s := [Ev.remove].foldl (rowed false) Debt.init
    owed s = true ∧ s.row = false := by
  decide

/-! ## The relay's directory (L12, R1) -/

/-- The component's seats and directory rows, and the relay's live connections. -/
structure Dir where
  /-- `some joined` for a seated key. -/
  seat : Nat → Option Bool
  rows : List Nat
  conns : List Nat

inductive DStep : Dir → Dir → Prop where
  /-- An `Add` seats a key and lists nothing: the device writes its own row. -/
  | add (s : Dir) (k : Nat) : DStep s ⟨upd s.seat k (some true), s.rows, s.conns⟩
  /-- A `Remove` keeps the seat as `joined: false` and deletes the row in the same transaction;
  the relay's subscription to `listed(k)` fires and disconnects it. -/
  | remove (s : Dir) (k : Nat) :
      DStep s ⟨upd s.seat k (some false), s.rows.filter (· != k), s.conns.filter (· != k)⟩
  /-- A device's directory write, refused `EMBEDDED_PEER_REFUSED` for an unseated key. -/
  | write (s : Dir) (k : Nat) (h : s.seat k = some true) : DStep s ⟨s.seat, k :: s.rows, s.conns⟩
  /-- The relay's `on_connect` admits a key `listed(k)` answers true for. -/
  | connect (s : Dir) (k : Nat) (h : k ∈ s.rows) : DStep s ⟨s.seat, s.rows, k :: s.conns⟩

inductive DReach : Dir → Prop where
  | init : DReach ⟨fun _ => none, [], []⟩
  | step {s t : Dir} : DReach s → DStep s t → DReach t

/-- **Listed only while seated, connected only while listed** (L12). In every reachable state
under any serial order of the component's transactions, a listed key holds a joined seat and a
relay connection belongs to a listed key: a `Remove` cuts the device off the relay in the event
that commits it. -/
theorem listed_seated {s : Dir} (h : DReach s) :
    (∀ k ∈ s.rows, s.seat k = some true) ∧ ∀ k ∈ s.conns, k ∈ s.rows := by
  induction h with
  | init => simp
  | @step s t _ hs ih =>
    obtain ⟨h1, h2⟩ := ih
    cases hs with
    | add k =>
      refine ⟨fun k' hk => ?_, h2⟩
      simp only [upd]
      split
      · rfl
      · exact h1 k' hk
    | remove k =>
      refine ⟨fun k' hk => ?_, fun k' hk => ?_⟩
      · simp only [List.mem_filter, bne_iff_ne, ne_eq] at hk
        simp only [upd, hk.2, ↓reduceIte]; exact h1 k' hk.1
      · simp only [List.mem_filter, bne_iff_ne, ne_eq] at hk ⊢
        exact ⟨h2 k' hk.1, hk.2⟩
    | write k hk =>
      refine ⟨fun k' hk' => ?_, fun k' hc => List.mem_cons_of_mem _ (h2 k' hc)⟩
      rcases List.mem_cons.mp hk' with rfl | hk'
      · exact hk
      · exact h1 k' hk'
    | connect k hk =>
      refine ⟨h1, fun k' hc => ?_⟩
      rcases List.mem_cons.mp hc with rfl | hc
      · exact hk
      · exact h2 k' hc

/-- **Unlisted while removed** (R1). After a key's `Remove`, no step but an `Add` of that key
seats it, and none lists or connects it before. -/
theorem unlisted_while_removed {s t : Dir} (hs : DStep s t) {k : Nat}
    (hseat : s.seat k ≠ some true) (hrow : k ∉ s.rows) (hc : k ∉ s.conns)
    (hn : ∀ k', t ≠ ⟨upd s.seat k' (some true), s.rows, s.conns⟩ ∨ k' ≠ k) :
    t.seat k ≠ some true ∧ k ∉ t.rows ∧ k ∉ t.conns := by
  cases hs with
  | add k' =>
    rcases hn k' with h | h
    · exact absurd rfl h
    · refine ⟨?_, hrow, hc⟩
      simp only [upd, Ne.symm h, ↓reduceIte]; exact hseat
  | remove k' =>
    refine ⟨?_, ?_, ?_⟩
    · simp only [upd]; split <;> simp_all
    · simp only [List.mem_filter, not_and]; exact fun h => absurd h hrow
    · simp only [List.mem_filter, not_and]; exact fun h => absurd h hc
  | write k' h =>
    refine ⟨hseat, ?_, hc⟩
    simp only [List.mem_cons, not_or]
    exact ⟨fun he => hseat (he ▸ h), hrow⟩
  | connect k' h =>
    refine ⟨hseat, hrow, ?_⟩
    simp only [List.mem_cons, not_or]
    exact ⟨fun he => hrow (he ▸ h), hc⟩

/-- Whether a device whose log last added it at `added` writes the row the directory lacks:
`refused` is the `Add` its last refused write was made under, none while no refusal stands. -/
def relists (refused : Option Nat) (added : Nat) : Bool := refused != some added

/-- **Relisted** (L12). From any state, whatever refusal the device holds from before it, a later
`Add` of the key (`before < again`, its place in the log) has the device write its row, which the
component takes, and the relay admits it. -/
theorem relisted (s : Dir) (k before again : Nat) (later : before < again) :
    relists (some before) again = true ∧
      ∃ t u v, DStep s t ∧ DStep t u ∧ DStep u v ∧
        v.seat k = some true ∧ k ∈ v.rows ∧ k ∈ v.conns := by
  refine ⟨by simp [relists]; omega, _, _, _, .add s k, .write _ k (by simp [upd]),
    .connect _ k List.mem_cons_self, by simp [upd], List.mem_cons_self, List.mem_cons_self⟩

/-- **Refused once.** While the log adds the device no later, the refusal stands and it writes no
row again: its `Remove` moves the seat and not the `Add`. -/
theorem refused_once (added : Nat) : relists (some added) added = false := by simp [relists]

/-! ## The owed `Remove` (review 6, F6)

Every device holding a membership delete its log does not order owes the user's `Remove`, as
Inherited
owes one for an `Add` ordered after a held delete, the component keeping the first. So a remover
convicted or removed before it appended strands nothing: the hold ends once any holder its account
keeps appends. -/

/-- The devices that owe a held delete's `Remove`: every holder its account has not removed. -/
def owers (holders : List Nat) (gone : Nat → Bool) : List Nat := holders.filter (fun h => !gone h)

/-- The log orders the `Remove` once an owing device appended it. -/
def owedOrdered (holders : List Nat) (gone appends : Nat → Bool) : Bool :=
  (owers holders gone).any appends

/-- **Owed survives its remover.** Whichever holders leave, one that stays and appends orders the
`Remove`. -/
theorem owed_survives (holders : List Nat) (gone appends : Nat → Bool) (h : Nat) (hh : h ∈ holders)
    (hg : gone h = false) (ha : appends h = true) : owedOrdered holders gone appends = true :=
  List.any_eq_true.2 ⟨h, List.mem_filter.2 ⟨hh, by simp [hg]⟩, ha⟩

end RoomRemove
end Embedded
