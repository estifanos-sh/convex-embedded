import Embedded.Room

/-!
# A room's order offline: Depth′, conviction and whole records

The executable model of `docs/spec/sync/peers.yaml` Depth and Forked as revision 3 states them
(the O10 verdict's Depth′ with O12's conviction). A room frame names its author's previous room
frame and its frontier, each by `(room author, room turn, digest)`; it states no depth. Its depth
is derived at every end from the frames it holds: one past the greatest depth of the frames it
names that the end holds undecided, a frame the end's answer decides counting none. An end takes a
frame once each frame it names is held or decided, and waits otherwise. Two frames of one author
at one turn are a fork, which convicts the author: none of its undecided frames places.

* **Depth′** (`depth_same`, `depth_bounded`, `named_above`, `named_above_any`): the depth is a function of
  the answer and the set of frames held, so two ends holding the same agree on every rank; no
  depth passes the number of frames held, so no member pins another's rank toward any bound; and a
  frame stands above every undecided frame it names, its author's own previous one among them,
  at every end.
* **Members agree** (`fork_agree`, `arrival_agree`, `exchange_agree`, `filter_agree`): two ends
  holding the same answer and the same frames, an equivocator's both branches among them, render
  the same value whatever the arrival order, over any answer (`Room.members_agree`).
* **Conviction** (`detects`, `received_detects`, `convicted_sticky`, `honest_unconvicted`,
  `convicted_unplaced`, `convicted_excluded`, `placed_unique`, `hello_detects`, `hello_quiet`,
  `frontier_detects`, `frontier_waits`, `dependent_held`, `head_kept`, `fork_heals`,
  `today_splits`, `unexchanged_split`).
* **Liveness** (`admit_takes`, `relay_live`): a reference is a wait, never a refusal, and an end
  takes every frame an honest relayer streams after what it names, whatever fork it holds.
* **Whole records** (`record_whole`): the offline view of every field is that field in one serial
  run of whole records in rank order, plain fields and held ops alike, so no row tears.

A frame's `id` stands for the 32-byte digest of its signed bytes: collision resistance is the
assumption that two frames an end holds with one id are one frame (`Inj`).
-/

set_option linter.unusedSectionVars false

namespace Embedded
namespace RoomOrder

open Room

variable {V : Type}

/-- A room frame as an end holds it once its signature verified: its room author, its room turn,
its id, the frames it names (its previous room frame and its frontier, each `(author, turn, id)`),
the ids its rows wait on to place (a field-log row's frontier, fields/merge.yaml, Ready), and its
one write to the modelled cell. -/
structure Frame (V : Type) where
  author : Nat
  seq : Nat
  id : Nat
  heads : List (Nat × Nat × Nat)
  deps : List Nat
  act : Act V
  src : Nat
deriving DecidableEq, Repr

/-- The deployment's answer as an end last landed it: the cell's committed ops, and the frames it
decides, through an author's decided-through marker or the switch (`RoomSwitch`). -/
structure Base (V : Type) where
  effs : List (Eff V)
  dec : Nat → Bool

def maxL (l : List Nat) : Nat := l.foldl max 0

theorem maxL_ge_acc : ∀ (l : List Nat) (a : Nat), a ≤ l.foldl max a
  | [], _ => Nat.le_refl _
  | x :: xs, a => Nat.le_trans (Nat.le_max_left a x) (maxL_ge_acc xs (max a x))

theorem le_maxL_acc : ∀ (l : List Nat) (a x : Nat), x ∈ l → x ≤ l.foldl max a
  | [], _, _, h => by simp at h
  | y :: ys, a, x, h => by
    rcases List.mem_cons.mp h with rfl | h
    · exact Nat.le_trans (Nat.le_max_right a x) (maxL_ge_acc ys _)
    · exact le_maxL_acc ys _ x h

theorem le_maxL {l : List Nat} {x : Nat} (h : x ∈ l) : x ≤ maxL l := le_maxL_acc l 0 x h

theorem maxL_le_acc : ∀ (l : List Nat) (a n : Nat), a ≤ n → (∀ x ∈ l, x ≤ n) → l.foldl max a ≤ n
  | [], _, _, ha, _ => ha
  | y :: ys, a, n, ha, h =>
    maxL_le_acc ys _ n (Nat.max_le.mpr ⟨ha, h y (by simp)⟩) (fun x hx => h x (by simp [hx]))

theorem maxL_le {l : List Nat} {n : Nat} (h : ∀ x ∈ l, x ≤ n) : maxL l ≤ n :=
  maxL_le_acc l 0 n (Nat.zero_le _) h

/-- The frame an end holds under an id. -/
def look (S : List (Frame V)) (i : Nat) : Option (Frame V) := S.find? (fun g => g.id == i)

/-- Depth′ with `n` steps of naming: a frame the answer decides, or none the end holds, is none;
a held undecided frame is one past the greatest of the frames it names. -/
def dep (dec : Nat → Bool) (S : List (Frame V)) : Nat → Nat → Nat
  | 0, _ => 0
  | n + 1, i => if dec i then 0 else
    match look S i with
    | none => 0
    | some f => 1 + maxL (f.heads.map fun e => dep dec S n e.2.2)

/-- A frame's depth at an end: as many steps of naming as frames held. -/
def depth (dec : Nat → Bool) (S : List (Frame V)) (f : Frame V) : Nat := dep dec S S.length f.id

/-- The room rank `(depth′, room author, room turn)`. -/
def Frame.rankIn (dec : Nat → Bool) (S : List (Frame V)) (f : Frame V) : Rank :=
  ⟨depth dec S f, f.author, f.seq⟩

def Frame.opIn (dec : Nat → Bool) (S : List (Frame V)) (f : Frame V) : Room.Op V :=
  ⟨f.author, Frame.rankIn dec S f, f.act, f.src⟩

def Same (S T : List (Frame V)) : Prop := ∀ f, f ∈ S ↔ f ∈ T

/-- Collision resistance: two frames held with one id are one frame. -/
def Inj (S : List (Frame V)) : Prop := ∀ f ∈ S, ∀ g ∈ S, f.id = g.id → f = g

theorem any_same {S T : List (Frame V)} (h : Same S T) (p : Frame V → Bool) :
    S.any p = T.any p := by
  apply Bool.eq_iff_iff.mpr
  simp only [List.any_eq_true]
  exact ⟨fun ⟨x, hx, hp⟩ => ⟨x, (h x).1 hx, hp⟩, fun ⟨x, hx, hp⟩ => ⟨x, (h x).2 hx, hp⟩⟩

theorem look_some {S : List (Frame V)} {i : Nat} {f : Frame V} (h : look S i = some f) :
    f ∈ S ∧ f.id = i := by
  have := List.find?_some h
  exact ⟨List.mem_of_find?_eq_some h, by simpa using this⟩

theorem look_of_mem {S : List (Frame V)} (hj : Inj S) {f : Frame V} (hf : f ∈ S) :
    look S f.id = some f := by
  cases hl : look S f.id with
  | none =>
    have := List.find?_eq_none.mp hl f hf
    simp at this
  | some g =>
    obtain ⟨hg, hid⟩ := look_some hl
    rw [hj g hg f hf hid]

theorem look_same {S T : List (Frame V)} (hs : Inj S) (ht : Inj T) (h : Same S T) (i : Nat) :
    look S i = look T i := by
  cases hl : look S i with
  | none =>
    cases hl' : look T i with
    | none => rfl
    | some g =>
      obtain ⟨hg, rfl⟩ := look_some hl'
      rw [look_of_mem hs ((h g).2 hg)] at hl
      cases hl
  | some f =>
    obtain ⟨hf, rfl⟩ := look_some hl
    exact (look_of_mem ht ((h f).1 hf)).symm

theorem dep_same {S T : List (Frame V)} (hs : Inj S) (ht : Inj T) (h : Same S T)
    (dec : Nat → Bool) : ∀ n i, dep dec S n i = dep dec T n i
  | 0, _ => rfl
  | n + 1, i => by
    simp only [dep, look_same hs ht h i]
    cases look T i with
    | none => rfl
    | some f => simp only [dep_same hs ht h dec n]

/-- **Depth same.** Two ends holding the same frames and the same answer derive every frame's
depth alike, whatever order they took the frames in: no rank is any end's own word. -/
theorem depth_same {S T : List (Frame V)} (hs : Inj S) (ht : Inj T) (hn : S.Nodup) (hm : T.Nodup)
    (h : Same S T) (dec : Nat → Bool) (f : Frame V) : depth dec S f = depth dec T f := by
  have hp : S.Perm T := (List.perm_ext_iff_of_nodup hn hm).2 h
  unfold depth
  rw [hp.length_eq, dep_same hs ht h]

theorem dep_le (dec : Nat → Bool) (S : List (Frame V)) : ∀ n i, dep dec S n i ≤ n
  | 0, _ => Nat.le_refl _
  | n + 1, i => by
    simp only [dep]
    split
    · exact Nat.zero_le _
    · split
      · exact Nat.zero_le _
      · rename_i f _
        have : maxL (f.heads.map fun e => dep dec S n e.2.2) ≤ n := maxL_le (fun x hx => by
          obtain ⟨e, _, rfl⟩ := List.mem_map.mp hx
          exact dep_le dec S n _)
        omega

/-- **Depth bounded.** No depth an end derives passes the number of frames it holds: a member
that wants another's rank at a bound must send that many signed frames first, and a frame stating
anything states nothing an end reads. -/
theorem depth_bounded (dec : Nat → Bool) (S : List (Frame V)) (f : Frame V) :
    depth dec S f ≤ S.length := dep_le dec S _ _

/-! ## Taking a frame: a reference is a wait -/

/-- An end holds what a frame names: the frame itself, or a reference it knows met (`known`): a
frame its answer decides, or one whose signed header, without its body, a take sent because this
end's vector shows it decided. A header meets a reference and places nothing; it decides nothing,
so a body that arrives after it places as any does, and a relayer that sends a header for a frame
this end needs undecided withholds that body and no more. -/
def holds (known : Nat → Bool) (S : List (Frame V)) (e : Nat × Nat × Nat) : Bool :=
  known e.2.2 || S.any fun g => g.author == e.1 && g.seq == e.2.1 && g.id == e.2.2

/-- An end keeps a frame once, by its id. -/
def recv (S : List (Frame V)) (f : Frame V) : List (Frame V) :=
  if S.any (fun g => g.id == f.id) then S else S ++ [f]

/-- An end takes a frame once it holds every frame the frame names, and waits otherwise: no
reference refuses it (peers.yaml, Depth). -/
def admit (known : Nat → Bool) (S : List (Frame V)) (f : Frame V) : List (Frame V) :=
  if f.heads.all (holds known S) then recv S f else S

/-- Taken in order: each frame held names only frames decided, held before it, or not held at all
(met by a header alone). Frames name each other by digest, so the frames an end holds always have
such an order, whatever order they arrived in (`named_above_any`). -/
def Taken (dec : Nat → Bool) (S : List (Frame V)) : Prop :=
  ∀ k (hk : k < S.length), ∀ e ∈ S[k].heads,
    dec e.2.2 = true ∨ (∃ j, ∃ hj : j < k, S[j].id = e.2.2) ∨ look S e.2.2 = none

/-- Ids held are distinct. -/
def Ids (S : List (Frame V)) : Prop :=
  ∀ j k (hj : j < S.length) (hk : k < S.length), S[j].id = S[k].id → j = k

theorem dep_dec (dec : Nat → Bool) (S : List (Frame V)) (i : Nat) (h : dec i = true) :
    ∀ n, dep dec S n i = 0
  | 0 => rfl
  | n + 1 => by simp [dep, h]

theorem dep_none (dec : Nat → Bool) (S : List (Frame V)) (i : Nat) (h : look S i = none) :
    ∀ n, dep dec S n i = 0
  | 0 => rfl
  | n + 1 => by simp only [dep, h]; split <;> rfl

theorem look_at (S : List (Frame V)) (hi : Ids S) (k : Nat) (hk : k < S.length) :
    look S S[k].id = some S[k] :=
  List.find?_eq_some_iff_getElem.mpr
    ⟨by simp, k, hk, rfl, fun j hj => by
      cases he : (S[j].id == S[k].id) with
      | false => rfl
      | true =>
        have := hi j k (by omega) hk (by simpa using he)
        omega⟩

theorem stable (dec : Nat → Bool) (S : List (Frame V)) (ht : Taken dec S) (hi : Ids S) :
    ∀ k (hk : k < S.length) n, k + 1 ≤ n → dep dec S n S[k].id = dep dec S (k + 1) S[k].id := by
  intro k
  induction k using Nat.strongRecOn with
  | ind k ih =>
    intro hk n hn
    obtain ⟨m, rfl⟩ : ∃ m, n = m + 1 := ⟨n - 1, by omega⟩
    simp only [dep, look_at S hi k hk]
    split
    · rfl
    · congr 2
      apply List.map_congr_left
      intro e he
      rcases ht k hk e he with hd | ⟨j, hj, hje⟩ | hn
      · rw [dep_dec dec S _ hd, dep_dec dec S _ hd]
      · rw [← hje]
        have h1 := ih j hj (by omega) m (by omega)
        have h2 := ih j hj (by omega) k (by omega)
        rw [h1, h2]
      · rw [dep_none dec S _ hn, dep_none dec S _ hn]

/-- **Named above.** At every end, a frame stands above every undecided frame it names: a write
made after placing another member's outranks it, at every end and in every arrival order
(`Room.members_agree`), the end having derived both depths from the frames themselves. -/
theorem named_above (dec : Nat → Bool) (S : List (Frame V)) (ht : Taken dec S) (hi : Ids S)
    (k : Nat) (hk : k < S.length) (j : Nat) (hj : j < k) (e : Nat × Nat × Nat)
    (he : e ∈ S[k].heads) (hje : S[j].id = e.2.2) (hdk : dec S[k].id = false) :
    depth dec S S[j] < depth dec S S[k] := by
  unfold depth
  rw [stable dec S ht hi k hk _ (by omega), stable dec S ht hi j (by omega) _ (by omega)]
  have hk' : dep dec S (k + 1) S[k].id =
      1 + maxL (S[k].heads.map fun e => dep dec S k e.2.2) := by
    simp only [dep, look_at S hi k hk, hdk]; rfl
  rw [hk']
  have hm : dep dec S k e.2.2 ∈ S[k].heads.map fun e => dep dec S k e.2.2 :=
    List.mem_map.mpr ⟨e, he, rfl⟩
  have := le_maxL hm
  rw [← hje, stable dec S ht hi j (by omega) k (by omega)] at this
  omega

theorem ids_of {S : List (Frame V)} (hn : S.Nodup) (hj : Inj S) : Ids S := by
  intro j k hj' hk he
  have := hj S[j] (List.getElem_mem _) S[k] (List.getElem_mem _) he
  exact (List.Nodup.getElem_inj hn).mp this

/-- **Named above, any arrival.** An end holding frames in any order stands a frame above every
undecided frame it names that it holds: the frames have a causal order, digests making a cycle a
collision, and the depth is the same in every order (`depth_same`). -/
theorem named_above_any (dec : Nat → Bool) (S T : List (Frame V)) (hs : S.Nodup) (hjs : Inj S)
    (ht : T.Nodup) (hjt : Inj T) (h : Same S T) (hT : Taken dec T)
    (f g : Frame V) (hf : f ∈ S) (hg : g ∈ S) (e : Nat × Nat × Nat) (he : e ∈ f.heads)
    (hge : g.id = e.2.2) (hdf : dec f.id = false) :
    depth dec S g < depth dec S f := by
  rw [depth_same hjs hjt hs ht h, depth_same hjs hjt hs ht h]
  have hi := ids_of ht hjt
  obtain ⟨k, hk, rfl⟩ := List.mem_iff_getElem.1 ((h f).1 hf)
  obtain ⟨j, hj, rfl⟩ := List.mem_iff_getElem.1 ((h g).1 hg)
  rcases hT k hk e he with hd | ⟨j', hj', hje⟩ | hn
  · have h0 : depth dec T T[j] = 0 := by
      unfold depth; rw [hge]; exact dep_dec dec T _ hd _
    have h1 : 1 ≤ depth dec T T[k] := by
      unfold depth
      obtain ⟨m, hm⟩ : ∃ m, T.length = m + 1 := ⟨T.length - 1, by omega⟩
      rw [hm]
      simp only [dep, look_at T hi k hk, hdf]
      simp
    omega
  · have : j' = j := hi j' j (by omega) hj (by rw [hje, hge])
    subst this
    exact named_above dec T hT hi k hk j' hj' e he hje hdf
  · rw [← hge, look_of_mem hjt (List.getElem_mem _)] at hn
    cases hn

/-! ## Conviction: a filter in front of the rank fold -/

variable [DecidableEq V]

/-- An author is convicted in a set of frames holding two different frames of it at one turn. -/
def convicted (S : List (Frame V)) (a : Nat) : Bool :=
  S.any fun f => S.any fun g => f.author == a && g.author == a && f.seq == g.seq && f != g

theorem convicted_iff (S : List (Frame V)) (a : Nat) :
    convicted S a = true ↔
      ∃ f ∈ S, ∃ g ∈ S, f.author = a ∧ g.author = a ∧ f.seq = g.seq ∧ f ≠ g := by
  simp [convicted, List.any_eq_true, Bool.and_eq_true, beq_iff_eq, bne_iff_ne, and_assoc]

/-- A frame places when its author is not convicted and every frame its rows wait on places,
within `n` steps of waiting. -/
def okF (S : List (Frame V)) : Nat → Frame V → Bool
  | 0, _ => false
  | n + 1, f => !convicted S f.author && f.deps.all (fun d => S.any (fun g => g.id == d && okF S n g))

/-- The frames an end places of those it holds: undecided by its answer, of an author it has not
convicted, and with every row they wait on placed. -/
def placed (dec : Nat → Bool) (S : List (Frame V)) : List (Frame V) :=
  S.filter fun f => !dec f.id && okF S S.length f

/-- The room cell as an end renders it offline: the frames it places, ranked by Depth′, folded in
the order it holds them over the answer with its floor read as none (`Room.roomBase`). -/
def view (R : Nat) (B : Base V) (S : List (Frame V)) : Slot V :=
  fold (((placed B.dec S).map (Frame.opIn B.dec S)).map (Op.inRoom R)) (roomBase (fold B.effs {}))

theorem convicted_same {S T : List (Frame V)} (h : Same S T) (a : Nat) :
    convicted S a = convicted T a := by
  unfold convicted
  rw [any_same h]
  congr 1
  funext f
  rw [any_same h]

theorem okF_same {S T : List (Frame V)} (h : Same S T) (n : Nat) : okF S n = okF T n := by
  induction n with
  | zero => funext f; rfl
  | succ n ih =>
    funext f
    simp only [okF, convicted_same h, ih, any_same h]

theorem placed_perm {S T : List (Frame V)} (hs : S.Nodup) (ht : T.Nodup) (h : Same S T)
    (dec : Nat → Bool) : (placed dec S).Perm (placed dec T) := by
  have hp : S.Perm T := (List.perm_ext_iff_of_nodup hs ht).2 h
  unfold placed
  rw [hp.length_eq, okF_same h]
  exact hp.filter _

theorem mem_of_placed {dec : Nat → Bool} {S : List (Frame V)} {f : Frame V}
    (hf : f ∈ placed dec S) : f ∈ S :=
  (List.mem_filter.1 hf).1

theorem placed_ok {dec : Nat → Bool} {S : List (Frame V)} {f : Frame V} (hf : f ∈ placed dec S) :
    convicted S f.author = false := by
  have hk := (List.mem_filter.1 hf).2
  simp only [Bool.and_eq_true, Bool.not_eq_true'] at hk
  have hk := hk.2
  cases hn : S.length with
  | zero => rw [hn] at hk; simp [okF] at hk
  | succ n =>
    rw [hn] at hk
    simp only [okF, Bool.and_eq_true, Bool.not_eq_true'] at hk
    exact hk.1

/-- Two frames an end places never tie: a tie is one author at one turn, which convicts it. -/
theorem placed_ranks {dec : Nat → Bool} {S : List (Frame V)} (hs : S.Nodup) :
    (((placed dec S).map (Frame.opIn dec S)).map Op.peff).Pairwise (fun a b => a.r ≠ b.r) := by
  rw [List.map_map, List.pairwise_map]
  have hn : (placed dec S).Nodup := List.Pairwise.filter _ hs
  apply hn.imp_of_mem
  intro f g hf hg hne heq
  simp only [Function.comp, Frame.opIn, Op.peff, Frame.rankIn, Rank.mk.injEq] at heq
  have hc : convicted S f.author = true :=
    (convicted_iff _ _).2 ⟨f, mem_of_placed hf, g, mem_of_placed hg, rfl, heq.2.1.symm, heq.2.2, hne⟩
  rw [placed_ok hf] at hc
  cases hc

theorem rbs_iff : ∀ (l : List (PEff V)), RBS l ↔ l.Pairwise (fun x e => ¬ (e.r < x.r ∧ x.clash e))
  | [] => by simp [RBS]
  | x :: xs => by simp [RBS, List.pairwise_cons, rbs_iff xs]

theorem rbs_placed {dec : Nat → Bool} {S : List (Frame V)}
    (h : RBS ((S.map (Frame.opIn dec S)).map Op.peff)) :
    RBS (((placed dec S).map (Frame.opIn dec S)).map Op.peff) := by
  rw [rbs_iff] at h ⊢
  exact h.sublist ((List.filter_sublist.map _).map _)

/-- **Fork agree.** Two offline ends holding the same answer and the same frames, an
equivocator's both branches among them, render the same value whatever order each holds them in,
over any answer: conviction filters both alike, and Depth′ ranks both alike (`RBS` is the causal
placement `admit` gives). -/
theorem fork_agree (R : Nat) (B : Base V) (S T : List (Frame V)) (hs : S.Nodup) (ht : T.Nodup)
    (hjs : Inj S) (hjt : Inj T) (h : Same S T)
    (rS : RBS ((S.map (Frame.opIn B.dec S)).map Op.peff))
    (rT : RBS ((T.map (Frame.opIn B.dec T)).map Op.peff)) :
    view R B S = view R B T := by
  have hop : ∀ f, Frame.opIn B.dec S f = Frame.opIn B.dec T f := by
    intro f
    simp [Frame.opIn, Frame.rankIn, depth_same hjs hjt hs ht h B.dec f]
  have hmap : (placed B.dec T).map (Frame.opIn B.dec T) = (placed B.dec T).map (Frame.opIn B.dec S) :=
    List.map_congr_left (fun f _ => (hop f).symm)
  unfold view
  rw [hmap]
  apply members_agree R B.effs
  · exact (placed_perm hs ht h B.dec).map _
  · rw [← hmap]; exact placed_ranks ht
  · exact rbs_placed rS
  · rw [← hmap]; exact rbs_placed rT

/-! ## Arrival: an end keeps a frame once -/

def recvF (h : List (Frame V)) (f : Frame V) : List (Frame V) := if f ∈ h then h else h ++ [f]

/-- What an end holds after frames arrive in the order `fs`, each verified and kept once. -/
def hold (fs : List (Frame V)) : List (Frame V) := fs.foldl recvF []

theorem foldl_spec : ∀ (fs : List (Frame V)) (h : List (Frame V)), h.Nodup →
    (fs.foldl recvF h).Nodup ∧ ∀ x, x ∈ fs.foldl recvF h ↔ x ∈ h ∨ x ∈ fs
  | [], h, hn => ⟨hn, fun x => by simp⟩
  | f :: fs, h, hn => by
    have hr : (recvF h f).Nodup ∧ ∀ x, x ∈ recvF h f ↔ x ∈ h ∨ x = f := by
      unfold recvF
      split
      · rename_i hf
        exact ⟨hn, fun x => ⟨Or.inl, fun hx => hx.elim id (fun e => e ▸ hf)⟩⟩
      · rename_i hf
        refine ⟨?_, fun x => by simp⟩
        rw [List.nodup_append]
        exact ⟨hn, by simp, fun a ha b hb => by
          simp only [List.mem_singleton] at hb; subst hb; exact fun he => hf (he ▸ ha)⟩
    obtain ⟨hn'', hm'⟩ := foldl_spec fs (recvF h f) hr.1
    refine ⟨hn'', fun x => ?_⟩
    simp only [List.foldl_cons, hm', hr.2, List.mem_cons]
    constructor
    · rintro ((hx | hx) | hx)
      · exact Or.inl hx
      · exact Or.inr (Or.inl hx)
      · exact Or.inr (Or.inr hx)
    · rintro (hx | hx | hx)
      · exact Or.inl (Or.inl hx)
      · exact Or.inl (Or.inr hx)
      · exact Or.inr hx

theorem hold_nodup (fs : List (Frame V)) : (hold fs).Nodup := (foldl_spec fs [] List.nodup_nil).1

theorem mem_hold (fs : List (Frame V)) (x : Frame V) : x ∈ hold fs ↔ x ∈ fs := by
  have := (foldl_spec fs [] List.nodup_nil).2 x
  simpa [hold] using this

theorem inj_hold {fs : List (Frame V)} (h : Inj fs) : Inj (hold fs) :=
  fun f hf g hg => h f ((mem_hold fs f).1 hf) g ((mem_hold fs g).1 hg)

/-- **Arrival agree.** Two ends that received the same frames, in any orders and any number of
times each, render the same value. -/
theorem arrival_agree (R : Nat) (B : Base V) (A C : List (Frame V)) (h : ∀ f, f ∈ A ↔ f ∈ C)
    (hjA : Inj A) (hjC : Inj C)
    (rA : RBS (((hold A).map (Frame.opIn B.dec (hold A))).map Op.peff))
    (rC : RBS (((hold C).map (Frame.opIn B.dec (hold C))).map Op.peff)) :
    view R B (hold A) = view R B (hold C) :=
  fork_agree R B _ _ (hold_nodup A) (hold_nodup C) (inj_hold hjA) (inj_hold hjC)
    (fun f => by rw [mem_hold, mem_hold]; exact h f) rA rC

/-- **Exchange agree.** One end received `A` and then another end's `C`; the other received `C`
and then `A`. Once they have exchanged, they render the same value, whatever the equivocator sent
each. -/
theorem exchange_agree (R : Nat) (B : Base V) (A C : List (Frame V)) (hj : Inj (A ++ C))
    (rAC : RBS (((hold (A ++ C)).map (Frame.opIn B.dec (hold (A ++ C)))).map Op.peff))
    (rCA : RBS (((hold (C ++ A)).map (Frame.opIn B.dec (hold (C ++ A)))).map Op.peff)) :
    view R B (hold (A ++ C)) = view R B (hold (C ++ A)) :=
  arrival_agree R B _ _ (fun f => by simp only [List.mem_append]; exact Or.comm) hj
    (fun f hf g hg => hj f (by simp only [List.mem_append] at hf ⊢; exact hf.symm)
      g (by simp only [List.mem_append] at hg ⊢; exact hg.symm)) rAC rCA

/-- **Filter agree.** Whatever an end's placement rule renders from the frames it places, so
long as it renders a set alike in every order, two ends holding the same frames render alike once
conviction filters them. -/
theorem filter_agree {α : Type} (render : List (Frame V) → α)
    (hr : ∀ A C : List (Frame V), A.Perm C → render A = render C)
    (dec : Nat → Bool) (S T : List (Frame V)) (hs : S.Nodup) (ht : T.Nodup) (h : Same S T) :
    render (placed dec S) = render (placed dec T) :=
  hr _ _ (placed_perm hs ht h dec)

/-! ## Detection, and no false conviction -/

/-- **Detects.** An end holding two different frames of one author at one turn convicts it. -/
theorem detects {S : List (Frame V)} {x y : Frame V} (hx : x ∈ S) (hy : y ∈ S)
    (ha : x.author = y.author) (hq : x.seq = y.seq) (hne : x ≠ y) : convicted S x.author = true :=
  (convicted_iff _ _).2 ⟨x, hx, y, hy, rfl, ha.symm, hq, hne⟩

/-- **Received detects.** An end that receives both branches, in any order and with anything
between, convicts their author. -/
theorem received_detects (fs : List (Frame V)) {x y : Frame V} (hx : x ∈ fs) (hy : y ∈ fs)
    (ha : x.author = y.author) (hq : x.seq = y.seq) (hne : x ≠ y) :
    convicted (hold fs) x.author = true :=
  detects ((mem_hold fs x).2 hx) ((mem_hold fs y).2 hy) ha hq hne

/-- **Convicted sticky.** A conviction never lapses as an end takes more frames. -/
theorem convicted_sticky {S T : List (Frame V)} (hsub : ∀ f ∈ S, f ∈ T) (a : Nat)
    (h : convicted S a = true) : convicted T a = true := by
  obtain ⟨f, hf, g, hg, r⟩ := (convicted_iff _ _).1 h
  exact (convicted_iff _ _).2 ⟨f, hsub f hf, g, hsub g hg, r⟩

/-- An author is honest in what was signed when it signed one frame at each turn. -/
def Honest (sent : List (Frame V)) (a : Nat) : Prop :=
  ∀ f ∈ sent, ∀ g ∈ sent, f.author = a → g.author = a → f.seq = g.seq → f = g

/-- **Honest unconvicted.** An end holds only frames their authors signed (`Room.forge_needs_key`),
so an honest author is convicted nowhere, whatever the other members send. A store's cut takes
back no room frame sent, since one is sent only once its commit is durable, so a power cut makes
no fork. -/
theorem honest_unconvicted (sent S : List (Frame V)) (a : Nat) (hsub : ∀ f ∈ S, f ∈ sent)
    (hon : Honest sent a) : convicted S a = false := by
  cases hc : convicted S a with
  | false => rfl
  | true =>
    obtain ⟨f, hf, g, hg, hfa, hga, hq, hne⟩ := (convicted_iff _ _).1 hc
    exact absurd (hon f (hsub f hf) g (hsub g hg) hfa hga hq) hne

/-- **Convicted unplaced.** No frame of a convicted author places: neither branch, nor anything
before or after the fork that is still undecided. -/
theorem convicted_unplaced {dec : Nat → Bool} {S : List (Frame V)} {f : Frame V}
    (hc : convicted S f.author = true) : f ∉ placed dec S := fun hf => by
  rw [placed_ok hf] at hc; cases hc

/-- A room's members as an end reads them: the devices its verified logs name, less every device
a fork it holds convicts. -/
def members (logs : List Nat) (S : List (Frame V)) : List Nat := logs.filter (fun d => !convicted S d)

/-- **Convicted excluded.** A convicted device is no member at an end holding its fork, with no
deployment and no log entry, and two ends holding the same frames read the same members. -/
theorem convicted_excluded (logs : List Nat) (S T : List (Frame V)) (d : Nat)
    (hc : convicted S d = true) (h : Same S T) :
    d ∉ members logs S ∧ members logs S = members logs T := by
  refine ⟨fun hd => ?_, ?_⟩
  · have := (List.mem_filter.1 hd).2
    rw [hc] at this; cases this
  · unfold members
    congr 1
    funext x
    rw [convicted_same h]

/-- Under any placement rule the frames placed hold one frame an author and turn at most. -/
theorem placed_unique {dec : Nat → Bool} {S : List (Frame V)} {f g : Frame V}
    (hf : f ∈ placed dec S) (hg : g ∈ placed dec S)
    (ha : f.author = g.author) (hq : f.seq = g.seq) : f = g := by
  by_cases hne : f = g
  · exact hne
  · have hc := detects (mem_of_placed hf) (mem_of_placed hg) ha hq hne
    rw [placed_ok hf] at hc
    cases hc

/-! ## Hello: one chain compared at the shorter turn finds the fork -/

/-- The chain of a branch (an author's bodies in turn order) through turn `t`: a 32-byte digest,
collision resistant, modelled as the prefix it digests. -/
def chain (b : List Nat) (t : Nat) : List Nat := b.take (t + 1)

/-- The header an author signs at turn `t`: the turn, the chain before it and the body. -/
def hdr (b : List Nat) (t : Nat) : Nat × List Nat × Option Nat := (t, b.take t, b[t]?)

theorem take_min_prefix (a b : List Nat)
    (h : a.take (min a.length b.length) = b.take (min a.length b.length)) :
    a <+: b ∨ b <+: a := by
  by_cases hl : a.length ≤ b.length
  · left
    rw [Nat.min_eq_left hl, List.take_length] at h
    rw [List.prefix_iff_eq_take]
    exact h
  · right
    rw [Nat.min_eq_right (by omega), List.take_length] at h
    rw [List.prefix_iff_eq_take]
    exact h.symm

/-- **Hello detects.** Two ends whose branches of an author are not one a prefix of the other
compare the author's chain at the shorter end's turn and find it differs, and the two headers
signed at that turn differ: one message carries the proof. -/
theorem hello_detects (a b : List Nat) (ha : a ≠ []) (hb : b ≠ [])
    (hn : ¬ (a <+: b ∨ b <+: a)) :
    chain a (min a.length b.length - 1) ≠ chain b (min a.length b.length - 1) ∧
      hdr a (min a.length b.length - 1) ≠ hdr b (min a.length b.length - 1) := by
  have hpa : 0 < a.length := List.length_pos_iff.2 ha
  have hpb : 0 < b.length := List.length_pos_iff.2 hb
  have hm : min a.length b.length - 1 + 1 = min a.length b.length := by omega
  refine ⟨fun hc => hn (take_min_prefix a b ?_), fun hh => hn (take_min_prefix a b ?_)⟩
  · unfold chain at hc; rw [hm] at hc; exact hc
  · simp only [hdr, Prod.mk.injEq] at hh
    rw [← hm, List.take_add_one, List.take_add_one, hh.2.1, hh.2.2]

/-- **Hello quiet.** Ends whose branches are one a prefix of the other compare equal chains: an
end behind is never taken for a fork. -/
theorem hello_quiet (a b : List Nat) (hp : a <+: b ∨ b <+: a) (t : Nat)
    (ht : t + 1 ≤ min a.length b.length) : chain a t = chain b t := by
  unfold chain
  rcases hp with ⟨c, rfl⟩ | ⟨c, rfl⟩
  · rw [List.take_append_of_le_length (by omega)]
  · rw [List.take_append_of_le_length (by omega)]

/-! ## Frontier: a frame commits to the branch its author placed -/

/-- **Frontier detects.** An end holding `x` that takes a frame whose frontier names another
undecided frame of `x`'s author at `x`'s turn holds both branches, so it convicts: a relayer, the
equivocator itself among them, cannot carry a frame between two ends without the branch the
frame's author placed. -/
theorem frontier_detects {dec : Nat → Bool} {S : List (Frame V)} {x f : Frame V} (hx : x ∈ S)
    (c : Nat) (hc : x.id ≠ c) (hdc : dec c = false) (hh : (x.author, x.seq, c) ∈ f.heads)
    (ht : f.heads.all (holds dec S) = true) : convicted S x.author = true := by
  have hg := List.all_eq_true.1 ht _ hh
  simp only [holds, hdc, Bool.false_or, List.any_eq_true, Bool.and_eq_true, beq_iff_eq] at hg
  obtain ⟨g, hg, ⟨hga, hgs⟩, hgi⟩ := hg
  exact detects hx hg hga.symm hgs.symm (fun he => hc (he ▸ hgi))

/-- **Frontier waits.** A frame naming a frame the end neither holds nor finds decided is not
taken: an equivocator that withholds its other branch withholds the frame that names it too. -/
theorem frontier_waits (dec : Nat → Bool) (S : List (Frame V)) (f : Frame V) (e : Nat × Nat × Nat)
    (he : e ∈ f.heads) (hl : holds dec S e = false) : admit dec S f = S := by
  unfold admit
  have : f.heads.all (holds dec S) = false := by
    rw [Bool.eq_false_iff]
    intro ha
    rw [List.all_eq_true.1 ha e he] at hl
    cases hl
  simp [this]

/-! ## Liveness: a reference is a wait, never a refusal -/

theorem holds_mono {dec : Nat → Bool} {A B : List (Frame V)} (hs : ∀ g ∈ A, g ∈ B)
    (e : Nat × Nat × Nat) (h : holds dec A e = true) : holds dec B e = true := by
  simp only [holds, Bool.or_eq_true, List.any_eq_true] at h ⊢
  rcases h with h | ⟨g, hg, hp⟩
  · exact Or.inl h
  · exact Or.inr ⟨g, hs g hg, hp⟩

/-- A frame keeps its place once, by its id; with ids collision resistant, a frame whose id an
end holds is that frame. -/
theorem recv_mem (S : List (Frame V)) (f : Frame V) (hj : ∀ g ∈ S, g.id = f.id → g = f) :
    f ∈ recv S f ∧ ∀ g ∈ S, g ∈ recv S f := by
  unfold recv
  split
  · rename_i hany
    obtain ⟨g, hg, hid⟩ := List.any_eq_true.1 hany
    have := hj g hg (by simpa using hid)
    subst this
    exact ⟨hg, fun _ h => h⟩
  · exact ⟨by simp, fun g hg => by simp [hg]⟩

/-- **Admit takes.** A frame whose references the end holds is taken, whatever else the end
holds: the other branch of a fork it names, or a fork of its own author, refuses nothing. -/
theorem admit_takes (dec : Nat → Bool) (S : List (Frame V)) (f : Frame V)
    (h : f.heads.all (holds dec S) = true) (hj : ∀ g ∈ S, g.id = f.id → g = f) :
    f ∈ admit dec S f ∧ ∀ g ∈ S, g ∈ admit dec S f := by
  unfold admit
  simp only [h, ite_true]
  exact recv_mem S f hj

/-- A stream an honest relayer sends: each frame after every frame it names that the far end may
lack, a decided one as its signed header (`S` is what the far end held as the stream began). -/
def Ordered (dec : Nat → Bool) (S : List (Frame V)) : List (Frame V) → Prop
  | [] => True
  | f :: fs => f.heads.all (holds dec S) = true ∧ Ordered dec (f :: S) fs

theorem ordered_mono {dec : Nat → Bool} : ∀ (fs : List (Frame V)) (A B : List (Frame V)),
    (∀ g ∈ A, g ∈ B) → Ordered dec A fs → Ordered dec B fs
  | [], _, _, _, _ => trivial
  | f :: fs, A, B, hs, ⟨hf, ho⟩ => by
    refine ⟨List.all_eq_true.2 fun e he => holds_mono hs e (List.all_eq_true.1 hf e he), ?_⟩
    exact ordered_mono fs (f :: A) (f :: B)
      (fun g hg => by
        rcases List.mem_cons.1 hg with rfl | hg
        · exact List.mem_cons_self
        · exact List.mem_cons_of_mem _ (hs g hg)) ho

/-- **Relay live.** An end that receives an honest relayer's ordered stream takes every frame of
it, whatever it held before, the other branch of any fork among them: so a frame an honest author
sends is taken at every end a path of honest relayers reaches, each relaying it after what it
names (peers.yaml, Depth, Forked). -/
theorem relay_live (dec : Nat → Bool) : ∀ (fs : List (Frame V)) (S : List (Frame V)),
    Ordered dec S fs → Inj (S ++ fs) →
    (∀ g ∈ S, g ∈ fs.foldl (admit dec) S) ∧ ∀ f ∈ fs, f ∈ fs.foldl (admit dec) S
  | [], S, _, _ => ⟨fun g hg => hg, fun f hf => by simp at hf⟩
  | f :: fs, S, ⟨hf, ho⟩, hj => by
    have hjf : ∀ g ∈ S, g.id = f.id → g = f := fun g hg he =>
      hj g (List.mem_append_left _ hg) f (by simp) he
    obtain ⟨hin, hkeep⟩ := admit_takes dec S f hf hjf
    have ho' : Ordered dec (admit dec S f) fs :=
      ordered_mono fs (f :: S) (admit dec S f)
        (fun g hg => by
          rcases List.mem_cons.1 hg with rfl | hg
          · exact hin
          · exact hkeep g hg) ho
    have hsub : ∀ g ∈ admit dec S f, g ∈ S ∨ g = f := by
      intro g hg
      unfold admit recv at hg
      by_cases h1 : f.heads.all (holds dec S) = true
      · simp only [h1, ite_true] at hg
        by_cases h2 : (S.any fun g => g.id == f.id) = true
        · simp only [h2, ite_true] at hg; exact Or.inl hg
        · simp only [h2] at hg
          simp only [Bool.false_eq_true, ite_false, List.mem_append, List.mem_singleton] at hg
          exact hg
      · simp only [h1, Bool.false_eq_true, ite_false] at hg; exact Or.inl hg
    have hj' : Inj (admit dec S f ++ fs) := by
      intro x hx y hy
      apply hj
      · rcases List.mem_append.1 hx with hx | hx
        · rcases hsub x hx with hx | rfl
          · exact List.mem_append_left _ hx
          · simp
        · simp [hx]
      · rcases List.mem_append.1 hy with hy | hy
        · rcases hsub y hy with hy | rfl
          · exact List.mem_append_left _ hy
          · simp
        · simp [hy]
    obtain ⟨hk, ht⟩ := relay_live dec fs (admit dec S f) ho' hj'
    refine ⟨fun g hg => hk g (hkeep g hg), fun g hg => ?_⟩
    rcases List.mem_cons.1 hg with rfl | hg
    · exact hk g hin
    · exact ht g hg

/-! ## Today, the cure, and the limits -/

/-- Revision 2's rule: an end takes the first frame it sees at an author's turn and drops a
second. -/
def recvFirst (h : List (Frame V)) (f : Frame V) : List (Frame V) :=
  if h.any (fun g => g.author == f.author && g.seq == f.seq) then h else h ++ [f]

def viewToday (R : Nat) (B : Base V) (fs : List (Frame V)) : Slot V :=
  let S := fs.foldl recvFirst []
  fold ((S.map (Frame.opIn B.dec S)).map (Op.inRoom R)) (roomBase (fold B.effs {}))

def b0 : Base Nat := ⟨[], fun _ => false⟩

/-- The equivocator `9` signs `x` and `x'` at its turn 0; an honest member `1` writes `w`. -/
def x : Frame Nat := ⟨9, 0, 100, [], [], .reset (.val 1), 1⟩
def x' : Frame Nat := ⟨9, 0, 101, [], [], .reset (.val 2), 2⟩
def w : Frame Nat := ⟨1, 0, 200, [], [], .reset (.val 3), 3⟩

/-- **Today splits.** Two ends that each received both branches, in two orders, render different
values under revision 2's first-taken rule. -/
theorem today_splits : viewToday 7 b0 [x, w, x'] ≠ viewToday 7 b0 [x', w, x] := by decide

/-- **Fork heals.** Under conviction the same two ends render one value, the honest member's, and
neither branch. -/
theorem fork_heals :
    view 7 b0 (hold [x, w, x']) = view 7 b0 (hold [x', w, x]) ∧
      (view 7 b0 (hold [x', w, x])).content = .val 3 := by
  decide

/-- **Unexchanged split.** Two ends that each hold one branch and never exchanged a frame that
names the other render different values: no rule run at an end can decide from what never
reached it. -/
theorem unexchanged_split : view 7 b0 (hold [x, w]) ≠ view 7 b0 (hold [x', w]) := by decide

/-- A frame of the honest member `2` whose rows wait on `x`'s (a field-log row naming `x`'s). -/
def d : Frame Nat := ⟨2, 0, 300, [(9, 0, 100)], [100], .reset (.val 4), 4⟩

/-- A frame of member `2` that names `x` in its frontier alone, its rows waiting on nothing. -/
def k : Frame Nat := ⟨2, 0, 301, [(9, 0, 100)], [], .reset (.val 5), 5⟩

/-- **Dependent held.** A frame whose rows wait on a convicted author's is held out, at every end
alike, until the deployment answers it; before the conviction it places. -/
theorem dependent_held : d ∈ placed b0.dec (hold [x, d]) ∧ d ∉ placed b0.dec (hold [x, d, x']) := by
  decide

/-- **Head kept.** A frame that names a convicted author's frame in its frontier only still
places, above it by Depth′, and the conviction moves no honest rank. -/
theorem head_kept : k ∈ placed b0.dec (hold [x, k, x']) ∧
    (view 7 b0 (hold [x, k, x'])).content = .val 5 ∧
    depth b0.dec (hold [x, k, x']) x < depth b0.dec (hold [x, k, x']) k := by
  decide

/-- A frame that names a frame the answer decides counts it as none: Bob's write over Ana's
decided one ranks at depth 1, needing nothing of her history. -/
theorem decided_none :
    depth (fun i => i == 100) (hold [k]) k = 1 ∧ admit (fun i => i == 100) [] k = [k] := by
  decide

/-! ## Whole records -/

/-- A record as a room places it offline: its rank key (its frame's `(depth′, room author, room
turn)` under any injective lexicographic encoding) and its writes in op order, each a field and an
act: plain fields and held ops alike (peers.yaml, Placed, as revision 3 amends it). -/
structure Rec (V : Type) where
  key : Nat
  ops : List (Nat × Act V)
  src : Nat

def ix {α : Type} : List α → Nat → List (Nat × α)
  | [], _ => []
  | a :: l, n => (n, a) :: ix l (n + 1)

theorem ix_ge {α : Type} : ∀ (l : List α) (n : Nat), ∀ p ∈ ix l n, n ≤ p.1
  | [], _, p, h => by simp [ix] at h
  | a :: l, n, p, h => by
    simp only [ix, List.mem_cons] at h
    rcases h with rfl | h
    · exact Nat.le_refl _
    · exact Nat.le_of_succ_le (ix_ge l (n + 1) p h)

theorem ix_sorted {α : Type} : ∀ (l : List α) (n : Nat), (ix l n).Pairwise (fun p q => p.1 < q.1)
  | [], _ => List.Pairwise.nil
  | a :: l, n => by
    simp only [ix, List.pairwise_cons]
    exact ⟨fun p hp => ix_ge l (n + 1) p hp, ix_sorted l (n + 1)⟩

/-- A record's ops at one field, ranked `(key, op index)`. -/
def Rec.at (c : Nat) (r : Rec V) : List (PEff V) :=
  (ix r.ops 0).filterMap fun p => if p.2.1 = c then some ⟨⟨r.key, 0, p.1⟩, p.2.2, r.src⟩ else none

theorem at_key {c : Nat} {r : Rec V} {e : PEff V} (h : e ∈ r.at c) : e.r.L = r.key := by
  simp only [Rec.at, List.mem_filterMap] at h
  obtain ⟨p, _, hp⟩ := h
  split at hp
  · cases hp; rfl
  · cases hp

theorem at_sorted (c : Nat) (r : Rec V) : (r.at c).Pairwise (fun a b => a.r < b.r) := by
  unfold Rec.at
  rw [List.pairwise_filterMap]
  apply (ix_sorted r.ops 0).imp
  intro p q hpq a ha b hb
  split at ha
  · split at hb
    · simp only [Option.some.injEq] at ha hb
      subst ha hb
      exact Or.inr ⟨rfl, Or.inr ⟨rfl, hpq⟩⟩
    · cases hb
  · cases ha

/-- **Record whole.** Records whose keys rise in a list `recs` (the rank order Depth′ gives,
`placed_ranks` making it total), placed at a field in any arrival order that keeps a reset after
every sum below it, render that field as the serial run of the whole records in rank order does:
every field of a row is one serial run's, so a record shows in every field it wrote or in none
(review S4: no `{review, ana}`). -/
theorem record_whole (R : Nat) (s : Slot V) (recs : List (Rec V))
    (hk : recs.Pairwise (fun a b => a.key < b.key)) (c : Nat) (A : List (PEff V))
    (hp : A.Perm (recs.flatMap (Rec.at c))) (hA : RBS A) :
    fold (effs (roomTag R) A) (roomBase s) =
      fold (effs (roomTag R) (recs.flatMap (Rec.at c))) (roomBase s) := by
  have hs : (recs.flatMap (Rec.at c)).Pairwise (fun a b => a.r < b.r) := by
    rw [List.pairwise_flatMap]
    refine ⟨fun r _ => at_sorted c r, hk.imp fun {a b} hab x hx y hy => ?_⟩
    exact Or.inl (by rw [at_key hx, at_key hy]; exact hab)
  have hd : A.Pairwise (fun a b => a.r ≠ b.r) :=
    hp.symm.pairwise (hs.imp fun h => Rank.lt_irrefl _ ∘ fun e => e ▸ h) (fun h => Ne.symm h)
  rw [rank_order (roomTag R) _ (roomBase_mine _ _) A hA]
  rw [eq_of_perm_sorted ((perm_rsort A).trans hp) (strict_rsort A hd) hs]

end RoomOrder
end Embedded
