/-!
# Pending placements joined to a head by name, and which of them a landing asks again

The model of the field layer's join (LDG-2699; docs/spec/fields/conflicts.yaml, Retracted, Cycle,
Framed; docs/spec/fields/held.yaml). A device keeps a head and its pending records apart. Every
pending put, drop and move keeps one answer, whether it took, and an item's place is read off the
last of its own that took, else off the head.

* `join_full`: with right answers, climbing those places gives the full fold of the records.
* `edits_own`: an edit inside an item is read by its name alone and never has an answer to keep.
* `marks_find`: after a landing, a refusal or a new rank, every kept answer that is now wrong is
  marked, and `Marked` at a rank reads only what stands below it.
* `loop_full`, `view_full`: asking the marked records again, or more, in rank order gives the full
  fold, and so does the view rendered from the answers then kept.
* `quiet`: a landing that leaves the base as the device had it marks nothing.

Beside standing and cycles a move's answer reads one thing, the floor a room's move left on its
item (`admits`). Not modelled: a record sent ahead of the item it names, a move
onto a key already taken (a move mints its key), and chunk splits, which move no item.
-/

namespace Embedded.Joined

abbrev Item := Nat

/-- `under` is the parent, the root for `none`; `frame` a room's rank for the move. -/
inductive Op where
  | put (x : Item) (under : Option Item)
  | drop (x : Item)
  | hang (x : Item) (under : Option Item) (frame : Option Nat)
  deriving DecidableEq, Repr

def Op.item : Op → Item
  | .put x _ | .drop x | .hang x _ _ => x

def Op.under : Op → Option Item
  | .put _ up | .hang _ up _ => up
  | .drop _ => none

/-! ## The full fold -/

/-- A standing item: the items above it, nearest first, and the floor on its place. -/
structure Seat where
  path : List Item
  floor : Option Nat
  deriving DecidableEq, Repr

abbrev Full := Item → Option Seat

/-- What stands above an item placed there. -/
def line (s : Full) : Option Item → Option (List Item)
  | none => some []
  | some p => (s p).map fun t => p :: t.path

def admits : Option Nat → Option Nat → Bool
  | some k, some f => f < k
  | _, _ => true

def raise : Option Nat → Option Nat → Option Nat
  | some k, _ => some k
  | none, f => f

def takes (s : Full) : Op → Bool
  | .put x up => (s x).isNone && (line s up).isSome
  | .drop x => (s x).isSome
  | .hang x up k =>
    match s x, line s up with
    | some t, some l => !l.contains x && admits k t.floor
    | _, _ => false

/-- The list through `x`. -/
def upto (x : Item) : List Item → List Item
  | [] => []
  | y :: l => if y = x then [y] else y :: upto x l

def apply (s : Full) : Op → Full
  | .put x up => fun i => if i = x then (line s up).map (⟨·, none⟩) else s i
  | .drop x => fun i => if i = x then none else (s i).filter fun t => !t.path.contains x
  | .hang x up k => fun i => (s i).map fun t =>
      if i = x then ⟨(line s up).getD [], raise k t.floor⟩
      else if x ∈ t.path then ⟨upto x t.path ++ (line s up).getD [], t.floor⟩ else t

structure World where
  base : Full
  tape : Nat → Option Op

/-- The full fold of every record below a rank. -/
def World.at (w : World) : Nat → Full
  | 0 => w.base
  | q + 1 =>
    match (w.tape q).filter (takes (w.at q)) with
    | some op => apply (w.at q) op
    | none => w.at q

/-- The record at a rank, where it took. -/
def World.did (w : World) (q : Nat) : Option Op :=
  (w.tape q).filter (takes (w.at q))

theorem at_did {w : World} {q op} (h : w.did q = some op) : w.at (q + 1) = apply (w.at q) op := by
  rw [World.did] at h; rw [World.at, h]

theorem at_void {w : World} {q} (h : w.did q = none) : w.at (q + 1) = w.at q := by
  rw [World.did] at h; rw [World.at, h]

theorem did_some {w : World} {q op} (h : w.did q = some op) :
    w.tape q = some op ∧ takes (w.at q) op = true := by
  rw [World.did, Option.filter_eq_some_iff] at h
  exact h

/-- Every path is its parent's with the parent before it, and none meets itself. -/
def Good (s : Full) : Prop :=
  ∀ i t, s i = some t → i ∉ t.path ∧ line s t.path.head? = some t.path

theorem Good.parent {s : Full} (g : Good s) {i t p} (h : s i = some t)
    (hp : t.path.head? = some p) :
    ∃ u, s p = some u ∧ t.path = p :: u.path := by
  have := (g i t h).2
  rw [hp] at this
  simp only [line, Option.map_eq_some_iff] at this
  obtain ⟨u, hu, e⟩ := this
  exact ⟨u, hu, e.symm⟩

theorem upto_head (x : Item) (l r : List Item) (h : x ∈ l) :
    (upto x l ++ r).head? = l.head? := by
  cases l with
  | nil => simp at h
  | cons y l => simp only [upto]; split <;> simp

theorem mem_upto {x y : Item} : ∀ {l : List Item}, y ∈ upto x l → y ∈ l := by
  intro l
  induction l with
  | nil => simp [upto]
  | cons z l ih => simp only [upto]; split <;> simp <;> grind

theorem line_item {s : Full} {up l} (h : line s up = some l) (p : Item) (hp : up = some p) :
    ∃ u, s p = some u ∧ l = p :: u.path := by
  subst hp
  simp only [line, Option.map_eq_some_iff] at h
  obtain ⟨u, hu, e⟩ := h
  exact ⟨u, hu, e.symm⟩

theorem line_head {s : Full} {up l} (h : line s up = some l) : l.head? = up := by
  cases up with
  | none => simp [line] at h; simp [← h]
  | some p => obtain ⟨u, _, rfl⟩ := line_item h p rfl; rfl

/-- In a good state an item's path holds the whole path of each item on it. -/
theorem Good.suffix {s : Full} (g : Good s) :
    ∀ (n : Nat) {i t}, s i = some t → t.path.length = n → ∀ c ∈ t.path,
      ∃ u, s c = some u ∧ (∀ d ∈ u.path, d ∈ t.path) ∧ u.path.length < t.path.length := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro i t h len c hc
    cases hp : t.path.head? with
    | none => simp [List.head?_eq_none_iff] at hp; simp [hp] at hc
    | some p =>
      obtain ⟨u, hu, e⟩ := g.parent h hp
      rw [e] at hc
      rcases List.mem_cons.mp hc with rfl | hc
      · exact ⟨u, hu, by simp [e]; grind, by simp [e]⟩
      · obtain ⟨z, hz, sub, short⟩ := ih u.path.length (by simp [← len, e]) hu rfl c hc
        refine ⟨z, hz, fun d m => ?_, by simp [e]; omega⟩
        rw [e]
        exact List.mem_cons_of_mem _ (sub d m)

theorem good_apply {s : Full} (g : Good s) {op} (h : takes s op = true) : Good (apply s op) := by
  cases op with
  | put x up =>
    simp only [takes, Bool.and_eq_true, Option.isNone_iff_eq_none, Option.isSome_iff_exists] at h
    obtain ⟨hx, l, hl⟩ := h
    have off : ∀ i t, s i = some t → x ∉ t.path := by
      intro i t hi m
      obtain ⟨u, hu, _⟩ := g.suffix _ hi rfl x m
      simp [hx] at hu
    have keep : ∀ v l', line s v = some l' → line (apply s (.put x up)) v = some l' := by
      intro v l' e
      cases v with
      | none => exact e
      | some p =>
        obtain ⟨u, hu, rfl⟩ := line_item e p rfl
        have : p ≠ x := by rintro rfl; simp [hx] at hu
        simp [line, apply, this, hu]
    intro i t hi
    simp only [apply] at hi
    split at hi
    · rename_i e
      subst e
      simp only [hl, Option.map_some, Option.some.injEq] at hi
      subst hi
      refine ⟨?_, ?_⟩
      · intro m
        cases up with
        | none => simp only [line, Option.some.injEq] at hl; rw [← hl] at m; cases m
        | some p =>
          obtain ⟨u, hu, rfl⟩ := line_item hl p rfl
          rcases List.mem_cons.mp m with rfl | m
          · simp [hx] at hu
          · exact off p u hu m
      · simp only [line_head hl]; exact keep _ _ hl
    · exact ⟨(g i t hi).1, keep _ _ (g i t hi).2⟩
  | drop x =>
    intro i t hi
    simp only [apply] at hi
    split at hi
    · simp at hi
    · rw [Option.filter_eq_some_iff] at hi
      obtain ⟨hi, hx⟩ := hi
      simp at hx
      refine ⟨(g i t hi).1, ?_⟩
      cases hp : t.path.head? with
      | none => simp [List.head?_eq_none_iff] at hp; simp [line, hp]
      | some p =>
        obtain ⟨u, hu, e⟩ := g.parent hi hp
        have : p ≠ x := by rintro rfl; simp [e] at hx
        have : x ∉ u.path := by intro m; simp [e, m] at hx
        simp [line, apply, Option.filter, *]
  | hang x up k =>
    simp only [takes] at h
    split at h
    · rename_i a l ha hl
      simp at h
      obtain ⟨hxl, _⟩ := h
      -- the target's own line is untouched, for `x` is not on it
      have tgt : line (apply s (.hang x up k)) up = some l := by
        cases up with
        | none => exact hl
        | some p =>
          obtain ⟨u, hu, rfl⟩ := line_item hl p rfl
          simp at hxl
          have : p ≠ x := fun e => hxl.1 e.symm
          simp [line, apply, hu, this, hxl.2]
      have own : apply s (.hang x up k) x = some ⟨l, raise k a.floor⟩ := by
        simp [apply, ha, hl]
      have lmem : ∀ d ∈ l, ∃ u, s d = some u ∧ x ∉ u.path := by
        intro d hd
        cases up with
        | none => simp only [line, Option.some.injEq] at hl; rw [← hl] at hd; cases hd
        | some p =>
          obtain ⟨u, hu, rfl⟩ := line_item hl p rfl
          rcases List.mem_cons.mp hd with rfl | hd
          · exact ⟨u, hu, by simp at hxl; exact hxl.2⟩
          · obtain ⟨z, hz, sub, _⟩ := g.suffix _ hu rfl d hd
            exact ⟨z, hz, fun m => by simp at hxl; exact hxl.2 (sub x m)⟩
      intro i t hi
      by_cases ix : i = x
      · subst ix
        rw [own] at hi
        cases hi
        exact ⟨hxl, by simp only [line_head hl]; exact tgt⟩
      · simp only [apply, ix, ite_false, hl, Option.getD_some, Option.map_eq_some_iff] at hi
        obtain ⟨b, hb, e⟩ := hi
        have gb := g i b hb
        split at e
        · rename_i on
          subst e
          refine ⟨?_, ?_⟩
          · simp only [List.mem_append, not_or]
            refine ⟨fun m => gb.1 (mem_upto m), fun m => ?_⟩
            obtain ⟨u, hu, off⟩ := lmem i m
            rw [hb] at hu
            cases hu
            exact off on
          · simp only [upto_head x b.path l on]
            cases hp : b.path.head? with
            | none => simp [List.head?_eq_none_iff] at hp; simp [hp] at on
            | some p =>
              obtain ⟨u, hu, eb⟩ := g.parent hb hp
              by_cases px : p = x
              · subst px
                simp [line, own, eb, upto]
              · have ux : x ∈ u.path := by
                  rw [eb] at on
                  rcases List.mem_cons.mp on with rfl | on
                  · exact absurd rfl px
                  · exact on
                have aim : (line s up).getD [] = l := by rw [hl]; rfl
                have at_p : apply s (.hang x up k) p = some ⟨upto x u.path ++ l, u.floor⟩ := by
                  simp only [apply, hu, px, ux, aim, Option.map_some, ite_true, ite_false]
                simp only [line, at_p, eb, upto, px, Option.map_some, ite_false, List.cons_append]
        · rename_i off
          subst e
          refine ⟨gb.1, ?_⟩
          cases hp : b.path.head? with
          | none => simp [List.head?_eq_none_iff] at hp; simp [line, hp]
          | some p =>
            obtain ⟨u, hu, eb⟩ := g.parent hb hp
            rw [eb] at off
            simp only [List.mem_cons, not_or] at off
            have : p ≠ x := fun e => off.1 e.symm
            simp [line, apply, hu, this, off.2, eb]
    · simp at h

theorem World.good {w : World} (g : Good w.base) : ∀ q, Good (w.at q)
  | 0 => by rw [World.at]; exact g
  | q + 1 => by
    cases h : w.did q with
    | none => rw [at_void h]; exact World.good g q
    | some op => rw [at_did h]; exact good_apply (World.good g q) (did_some h).2

/-! ## The join -/

/-- A place, naming its parent, the life of the parent it was given under, and its floor. -/
structure Spot where
  up : Option Item
  life : Nat
  floor : Option Nat

/-- Each item's last place, and its life: the rank after the put that began it, 0 for the head's. -/
structure Tree where
  spot : Item → Option Spot
  life : Item → Nat

def Tree.under (t : Tree) : Option Item → Nat
  | none => 0
  | some p => t.life p

/-- A record that took, laid over its own item alone. -/
def lay (r : Nat) (t : Tree) (op : Op) : Tree where
  spot i :=
    if i = op.item then
      match op with
      | .put _ up => some ⟨up, t.under up, none⟩
      | .drop _ => none
      | .hang _ up k => some ⟨up, t.under up, raise k ((t.spot i).bind (·.floor))⟩
    else t.spot i
  life i :=
    match op with
    | .put x _ => if i = x then r + 1 else t.life i
    | _ => t.life i

/-- The places after every record below a rank, by the answers kept. -/
def joined (base : Tree) (kept : Nat → Option Op) : Nat → Tree
  | 0 => base
  | q + 1 =>
    match kept q with
    | some op => lay q (joined base kept q) op
    | none => joined base kept q

/-- An item's place is read off its own records: those on other items change nothing of it. -/
theorem lay_own (r : Nat) (t : Tree) (op : Op) (i : Item) (h : i ≠ op.item) :
    (lay r t op).spot i = t.spot i ∧ (lay r t op).life i = t.life i := by
  cases op <;> simp_all [lay, Op.item]

inductive Climbs (t : Tree) : Item → List Item → Prop
  | top {i s} : t.spot i = some s → s.up = none → Climbs t i []
  | up {i s p l} : t.spot i = some s → s.up = some p → s.life = t.life p → Climbs t p l →
      Climbs t i (p :: l)

structure Agree (t : Tree) (s : Full) : Prop where
  climb : ∀ i l, Climbs t i l ↔ ∃ f, s i = some ⟨l, f⟩
  floor : ∀ i e, s i = some e → ∃ p, t.spot i = some p ∧ p.floor = e.floor

/-- No life is later than the rank reached. -/
def Young (q : Nat) (t : Tree) : Prop :=
  (∀ i, t.life i ≤ q) ∧ ∀ i p, t.spot i = some p → p.life ≤ q

theorem young_lay {q t op} (y : Young q t) : Young (q + 1) (lay q t op) := by
  have under : ∀ up, t.under up ≤ q := by
    intro up
    cases up with
    | none => exact Nat.zero_le _
    | some p => exact y.1 p
  refine ⟨?_, ?_⟩
  · intro i
    have := y.1 i
    cases op <;> simp only [lay] <;> (try split) <;> omega
  · intro i p h
    simp only [lay] at h
    split at h
    · cases op with
      | put x up => simp at h; rw [← h]; have := under up; simp; omega
      | drop x => simp at h
      | hang x up k => simp at h; rw [← h]; have := under up; simp; omega
    · have := y.2 i p h; omega

theorem climbs_one {t : Tree} {i l} (h : Climbs t i l) : ∀ {l'}, Climbs t i l' → l = l' := by
  induction h with
  | top hs hu =>
    intro l' h'
    cases h' with
    | top => rfl
    | up hs' hu' => rw [hs] at hs'; cases hs'; rw [hu] at hu'; cases hu'
  | up hs hu _ _ ih =>
    intro l' h'
    cases h' with
    | top hs' hu' => rw [hs] at hs'; cases hs'; rw [hu] at hu'; cases hu'
    | up hs' hu' _ hc' => rw [hs] at hs'; cases hs'; rw [hu] at hu'; cases hu'; rw [ih hc']

theorem Agree.line {t s} (a : Agree t s) {up l} (h : line s up = some l) :
    (up = none ∧ l = []) ∨ ∃ p u, up = some p ∧ l = p :: u ∧ Climbs t p u := by
  cases up with
  | none => simp [Joined.line] at h; exact .inl ⟨rfl, by simpa using h⟩
  | some p =>
    obtain ⟨u, hu, rfl⟩ := line_item h p rfl
    exact .inr ⟨p, u.path, rfl, rfl, (a.climb p u.path).mpr ⟨u.floor, hu⟩⟩

/-- A place given under a target that stands climbs to the target's line. -/
theorem climbs_new {t t' : Tree} {s : Full} (a : Agree t s) {up l} (h : line s up = some l)
    {x : Item} {f} (spot : t'.spot x = some ⟨up, t.under up, f⟩)
    (life : ∀ p, up = some p → t'.life p = t.life p)
    (keep : ∀ p u, up = some p → Climbs t p u → Climbs t' p u) : Climbs t' x l := by
  rcases a.line h with ⟨rfl, rfl⟩ | ⟨p, u, rfl, rfl, c⟩
  · exact .top spot rfl
  · exact .up spot rfl (by simp [Tree.under, life p rfl]) (keep p u rfl c)

theorem agree_lay {t s op} {q : Nat} (a : Agree t s) (y : Young q t)
    (h : takes s op = true) : Agree (lay q t op) (apply s op) := by
  cases op with
  | put x up =>
    simp only [takes, Bool.and_eq_true, Option.isNone_iff_eq_none, Option.isSome_iff_exists] at h
    obtain ⟨hx, l, hl⟩ := h
    have none_x : ∀ u, ¬ Climbs t x u := by
      intro u c; obtain ⟨f, e⟩ := (a.climb x u).mp c; simp [hx] at e
    have up_ne : ∀ p, up = some p → p ≠ x := by
      rintro p e rfl; obtain ⟨u, hu, _⟩ := line_item hl p e; simp [hx] at hu
    have keep : ∀ {i u}, Climbs t i u → Climbs (lay q t (.put x up)) i u := by
      intro i u c
      induction c with
      | @top i s' hs hu =>
        have : i ≠ x := by rintro rfl; exact none_x _ (.top hs hu)
        exact .top (by simpa [lay, Op.item, this] using hs) hu
      | @up i s' p u hs hu hl' c ih =>
        have : i ≠ x := by rintro rfl; exact none_x _ (.up hs hu hl' c)
        have px : p ≠ x := by rintro rfl; exact none_x _ c
        exact .up (by simpa [lay, Op.item, this] using hs) hu (by simpa [lay, px] using hl') ih
    have back : ∀ {i u}, Climbs (lay q t (.put x up)) i u → i ≠ x → Climbs t i u := by
      intro i u c
      induction c with
      | @top i s' hs hu => intro ix; exact .top (by simpa [lay, Op.item, ix] using hs) hu
      | @up i s' p u hs hu hl' c ih =>
        intro ix
        have hs' : t.spot i = some s' := by simpa [lay, Op.item, ix] using hs
        have px : p ≠ x := by
          rintro rfl
          have := y.2 i s' hs'
          simp [lay] at hl'
          omega
        exact .up hs' hu (by simpa [lay, px] using hl') (ih px)
    have own : Climbs (lay q t (.put x up)) x l :=
      climbs_new a hl (f := none) (by simp [lay, Op.item])
        (fun p e => by simp [lay, up_ne p e]) (fun p u _ c => keep c)
    refine ⟨?_, ?_⟩
    · intro i u
      by_cases ix : i = x
      · subst ix
        simp only [apply, ite_true, hl, Option.map_some, Option.some.injEq, Seat.mk.injEq]
        exact ⟨fun c => ⟨none, climbs_one own c, rfl⟩, fun ⟨_, e, _⟩ => e ▸ own⟩
      · simp only [apply, ix, ite_false]
        rw [← a.climb i u]
        exact ⟨fun c => back c ix, keep⟩
    · intro i e he
      by_cases ix : i = x
      · subst ix
        simp [apply, hl] at he
        exact ⟨⟨up, t.under up, none⟩, by simp [lay, Op.item], by simp [← he]⟩
      · simp only [apply, ix, ite_false] at he
        obtain ⟨p, hp, hf⟩ := a.floor i e he
        exact ⟨p, by simpa [lay, Op.item, ix] using hp, hf⟩
  | drop x =>
    have keep : ∀ {i u}, Climbs t i u → i ≠ x → x ∉ u → Climbs (lay q t (.drop x)) i u := by
      intro i u c
      induction c with
      | @top i s' hs hu => intro ix _; exact .top (by simpa [lay, Op.item, ix] using hs) hu
      | @up i s' p u hs hu hl' c ih =>
        intro ix off
        simp only [List.mem_cons, not_or] at off
        exact .up (by simpa [lay, Op.item, ix] using hs) hu (by simpa [lay] using hl')
          (ih (fun e => off.1 e.symm) off.2)
    have back : ∀ {i u}, Climbs (lay q t (.drop x)) i u → Climbs t i u ∧ i ≠ x ∧ x ∉ u := by
      intro i u c
      induction c with
      | @top i s' hs hu =>
        have ix : i ≠ x := by rintro rfl; simp [lay, Op.item] at hs
        exact ⟨.top (by simpa [lay, Op.item, ix] using hs) hu, ix, by simp⟩
      | @up i s' p u hs hu hl' c ih =>
        have ix : i ≠ x := by rintro rfl; simp [lay, Op.item] at hs
        refine ⟨.up (by simpa [lay, Op.item, ix] using hs) hu (by simpa [lay] using hl') ih.1, ix,
          ?_⟩
        simp only [List.mem_cons, not_or]
        exact ⟨fun e => ih.2.1 e.symm, ih.2.2⟩
    refine ⟨?_, ?_⟩
    · intro i u
      by_cases ix : i = x
      · subst ix
        simp only [apply, ite_true]
        exact ⟨fun c => absurd rfl (back c).2.1, fun ⟨_, e⟩ => by simp at e⟩
      · simp only [apply, ix, ite_false]
        constructor
        · intro c
          obtain ⟨c, _, off⟩ := back c
          obtain ⟨f, e⟩ := (a.climb i u).mp c
          exact ⟨f, by simp [e, Option.filter, off]⟩
        · rintro ⟨f, e⟩
          rw [Option.filter_eq_some_iff] at e
          exact keep ((a.climb i u).mpr ⟨f, e.1⟩) ix (by simpa using e.2)
    · intro i e he
      by_cases ix : i = x
      · simp [apply, ix] at he
      · simp only [apply, ix, ite_false] at he
        rw [Option.filter_eq_some_iff] at he
        obtain ⟨p, hp, hf⟩ := a.floor i e he.1
        exact ⟨p, by simpa [lay, Op.item, ix] using hp, hf⟩
  | hang x up k =>
    simp only [takes] at h
    split at h
    · rename_i b l hb hl
      simp at h
      obtain ⟨hxl, _⟩ := h
      have keep : ∀ {i u}, Climbs t i u → i ≠ x → x ∉ u → Climbs (lay q t (.hang x up k)) i u := by
        intro i u c
        induction c with
        | @top i s' hs hu => intro ix _; exact .top (by simpa [lay, Op.item, ix] using hs) hu
        | @up i s' p u hs hu hl' c ih =>
          intro ix off
          simp only [List.mem_cons, not_or] at off
          exact .up (by simpa [lay, Op.item, ix] using hs) hu (by simpa [lay] using hl')
            (ih (fun e => off.1 e.symm) off.2)
      have own : Climbs (lay q t (.hang x up k)) x l := by
        refine climbs_new a hl (f := raise k ((t.spot x).bind (·.floor)))
          (by simp [lay, Op.item]) (fun p _ => by simp [lay]) ?_
        intro p u e c
        subst e
        obtain ⟨v, hv, rfl⟩ := line_item hl p rfl
        have : u = v.path := climbs_one c ((a.climb p v.path).mpr ⟨v.floor, hv⟩)
        subst this
        simp only [List.mem_cons, not_or] at hxl
        exact keep c (fun e => hxl.1 e.symm) hxl.2
      -- a climb through `x` is its own way to `x`, then the new line
      have through : ∀ {i u}, Climbs t i u → i ≠ x → x ∈ u →
          Climbs (lay q t (.hang x up k)) i (upto x u ++ l) := by
        intro i u c
        induction c with
        | top => intro _ m; simp at m
        | @up i s' p u hs hu hl' c ih =>
          intro ix m
          have hs' : (lay q t (.hang x up k)).spot i = some s' := by
            simpa [lay, Op.item, ix] using hs
          have hl'' : s'.life = (lay q t (.hang x up k)).life p := by simpa [lay] using hl'
          by_cases px : p = x
          · subst px
            simp only [upto, ite_true, List.cons_append, List.nil_append]
            exact .up hs' hu hl'' own
          · have : x ∈ u := by
              rcases List.mem_cons.mp m with e | m
              · exact absurd e.symm px
              · exact m
            simp only [upto, px, ite_false, List.cons_append]
            exact .up hs' hu hl'' (ih px this)
      -- what climbs now stood before: `x` stands, and every other place is as it was
      have stood : ∀ {i u}, Climbs (lay q t (.hang x up k)) i u → ∃ e, s i = some e := by
        intro i u c
        induction c with
        | @top i s' hs hu =>
          by_cases ix : i = x
          · exact ⟨b, ix ▸ hb⟩
          · obtain ⟨f, e⟩ := (a.climb i []).mp (.top (by simpa [lay, Op.item, ix] using hs) hu)
            exact ⟨_, e⟩
        | @up i s' p u hs hu hl' c ih =>
          by_cases ix : i = x
          · exact ⟨b, ix ▸ hb⟩
          · obtain ⟨e, he⟩ := ih
            obtain ⟨f, e'⟩ := (a.climb i (p :: e.path)).mp
              (.up (by simpa [lay, Op.item, ix] using hs) hu (by simpa [lay] using hl')
                ((a.climb p e.path).mpr ⟨e.floor, he⟩))
            exact ⟨_, e'⟩
      have now : ∀ i e, s i = some e → Climbs (lay q t (.hang x up k)) i
          (if i = x then l else if x ∈ e.path then upto x e.path ++ l else e.path) := by
        intro i e he
        have c := (a.climb i e.path).mpr ⟨e.floor, he⟩
        by_cases ix : i = x
        · simp only [ix, ite_true]; exact own
        · simp only [ix, ite_false]
          split
          · rename_i m; exact through c ix m
          · rename_i m; exact keep c ix m
      have val : ∀ i e, s i = some e → apply s (.hang x up k) i = some
          ⟨if i = x then l else if x ∈ e.path then upto x e.path ++ l else e.path,
            if i = x then raise k e.floor else e.floor⟩ := by
        intro i e he
        simp only [apply, he, hl, Option.map_some, Option.getD_some]
        by_cases ix : i = x <;> simp only [ix, ite_true, ite_false]
        split <;> rfl
      refine ⟨?_, ?_⟩
      · intro i u
        constructor
        · intro c
          obtain ⟨e, he⟩ := stood c
          rw [val i e he, climbs_one c (now i e he)]
          exact ⟨_, rfl⟩
        · rintro ⟨f, e'⟩
          cases he : s i with
          | none => simp [apply, he] at e'
          | some e =>
            rw [val i e he] at e'
            simp only [Option.some.injEq, Seat.mk.injEq] at e'
            rw [← e'.1]
            exact now i e he
      · intro i e' he'
        cases he : s i with
        | none => simp [apply, he] at he'
        | some e =>
          rw [val i e he] at he'
          simp only [Option.some.injEq] at he'
          obtain ⟨p, hp, hf⟩ := a.floor i e he
          by_cases ix : i = x
          · subst ix
            refine ⟨⟨up, t.under up, raise k ((t.spot i).bind (·.floor))⟩,
              by simp [lay, Op.item], ?_⟩
            simp [← he', hp, hf]
          · exact ⟨p, by simpa [lay, Op.item, ix] using hp, by simp [← he', ix, hf]⟩
    · simp at h

/-- A head's places: each standing item under its parent, in the first life. -/
def placed (s : Full) : Tree where
  spot i := (s i).map fun t => ⟨t.path.head?, 0, t.floor⟩
  life _ := 0

theorem agree_placed {s : Full} (g : Good s) : Agree (placed s) s ∧ Young 0 (placed s) := by
  have down : ∀ (n : Nat) {i t}, s i = some t → t.path.length = n → Climbs (placed s) i t.path := by
    intro n
    induction n with
    | zero =>
      intro i t h len
      rw [List.length_eq_zero_iff.mp len]
      exact .top (s := ⟨none, 0, t.floor⟩)
        (by simp [placed, h, List.length_eq_zero_iff.mp len]) rfl
    | succ n ih =>
      intro i t h len
      cases hp : t.path.head? with
      | none => simp [List.head?_eq_none_iff] at hp; simp [hp] at len
      | some p =>
        obtain ⟨u, hu, e⟩ := g.parent h hp
        rw [e]
        exact .up (s := ⟨some p, 0, t.floor⟩) (by simp [placed, h, hp]) rfl rfl
          (ih hu (by simpa [e] using len))
  refine ⟨⟨fun i l => ⟨fun c => ?_, fun ⟨f, e⟩ => down _ e rfl⟩, ?_⟩, fun _ => Nat.le_refl _, ?_⟩
  · have stands : ∃ t, s i = some t := by
      cases c with
      | top h => simp only [placed, Option.map_eq_some_iff] at h; exact ⟨_, h.choose_spec.1⟩
      | up h => simp only [placed, Option.map_eq_some_iff] at h; exact ⟨_, h.choose_spec.1⟩
    obtain ⟨t, h⟩ := stands
    exact ⟨t.floor, by rw [climbs_one c (down _ h rfl), h]⟩
  · intro i e h
    exact ⟨⟨e.path.head?, 0, e.floor⟩, by simp [placed, h], rfl⟩
  · intro i p h
    simp only [placed, Option.map_eq_some_iff] at h
    obtain ⟨_, _, rfl⟩ := h
    exact Nat.le_refl _

/-- The join equals the full fold: with right answers kept, climbing the places the head and the
last records that took give is the full fold of every record, at every rank. -/
theorem join_full (w : World) (t : Tree) (a : Agree t w.base) (y : Young 0 t) :
    ∀ q, Agree (joined t w.did q) (w.at q) ∧ Young q (joined t w.did q) := by
  intro q
  induction q with
  | zero => rw [World.at]; exact ⟨a, y⟩
  | succ q ih =>
    cases h : w.did q with
    | none =>
      rw [at_void h]
      simp only [joined, h]
      exact ⟨ih.1, fun i => Nat.le_succ_of_le (ih.2.1 i),
        fun i p e => Nat.le_succ_of_le (ih.2.2 i p e)⟩
    | some op =>
      rw [at_did h]
      simp only [joined, h]
      exact ⟨agree_lay ih.1 ih.2 (did_some h).2, young_lay ih.2⟩

/-! ## Edits inside an item -/

section Edits

variable {C : Type} (w : World) (first : Item → C) (given : Nat → C)
  (edits : Nat → Option (Item × (C → C)))

/-- The full fold of contents: a put gives them, an edit changes them where its item stands, and
an item that falls loses them. -/
def contents : Nat → Item → Option C
  | 0, i => if (w.base i).isSome then some (first i) else none
  | q + 1, i =>
    let was := if w.did q = some (.put i (((w.did q).map Op.under).getD none)) then some (given q)
      else if (w.at (q + 1) i).isSome then contents q i else none
    match edits q with
    | some (x, f) => if i = x then was.map f else was
    | none => was

/-- The join's: an item's own puts that took and the edits naming it, whatever became of it. -/
def own (q : Nat) (i : Item) : C :=
  match q with
  | 0 => first i
  | q + 1 =>
    let was := if w.did q = some (.put i (((w.did q).map Op.under).getD none)) then given q
      else own q i
    match edits q with
    | some (x, f) => if i = x then f was else was
    | none => was

theorem stood_before {w : World} {q i} (now : (w.at (q + 1) i).isSome)
    (h : ∀ up, w.did q ≠ some (.put i up)) : (w.at q i).isSome := by
  cases e : w.did q with
  | none => rwa [at_void e] at now
  | some op =>
    rw [at_did e] at now
    cases op with
    | put x up =>
      have : i ≠ x := by rintro rfl; exact h up e
      simpa [apply, this] using now
    | drop x =>
      simp only [apply] at now
      split at now
      · simp at now
      · obtain ⟨t, ht⟩ := Option.isSome_iff_exists.mp now
        rw [Option.filter_eq_some_iff] at ht
        simp [ht.1]
    | hang x up k => simpa [apply] using now

/-- No edit has a question to ask: where an item stands, what it holds is read off its own name. -/
theorem edits_own : ∀ q i, (w.at q i).isSome →
    contents w first given edits q i = some (own w first given edits q i) := by
  intro q
  induction q with
  | zero => intro i h; rw [World.at] at h; simp [contents, own, h]
  | succ q ih =>
    intro i h
    simp only [contents, own, h, ite_true]
    have was : (if w.did q = some (.put i (((w.did q).map Op.under).getD none)) then some (given q)
        else contents w first given edits q i)
        = some (if w.did q = some (.put i (((w.did q).map Op.under).getD none)) then given q
          else own w first given edits q i) := by
      split
      · rfl
      · rename_i n
        refine ih i (stood_before h ?_)
        intro up e
        exact n (by simp [e, Op.under])
    rw [was]
    cases edits q with
    | none => rfl
    | some e => simp only []; split <;> simp

end Edits

/-! ## What a change marks

`v` is the device before: the base under its pending records and the records with right answers.
`w` is after: a landed base, records refused (gone from the tape) or added. -/

section Marks

variable (v w : World)

/-- One item placed under another by either base or any record, whether it took or not. -/
inductive Near : Item → Item → Prop
  | before {i p t} : v.base i = some t → t.path.head? = some p → Near i p
  | after {i p t} : w.base i = some t → t.path.head? = some p → Near i p
  | was {q op p} : v.tape q = some op → op.under = some p → Near op.item p
  | is {q op p} : w.tape q = some op → op.under = some p → Near op.item p

/-- The walk down's reach from `c`, or the walk up's from `i`. -/
inductive Under : Item → Item → Prop
  | here {i} : Under i i
  | up {i p c} : Near v w i p → Under p c → Under i c

def parent (s : Full) (i : Item) : Option Item := (s i).bind (·.path.head?)

mutual
/-- `c` changed whether it stands, for the ranks from `s` on: the walk down marks all under it. -/
inductive Fell : Nat → Item → Prop
  | base {c} : (v.base c).isSome ≠ (w.base c).isSome → Fell 0 c
  | put {q c up} : v.did q ≠ w.did q → (v.did q = some (.put c up) ∨ w.did q = some (.put c up)) →
      Fell (q + 1) c
  | drop {q c} : v.did q ≠ w.did q → (v.did q = some (.drop c) ∨ w.did q = some (.drop c)) →
      Fell (q + 1) c
  /-- A move is walked down only from a delete above it after which it is asked, and differs. -/
  | check {s q c p x} : Hung s c p → s ≤ q → Under v w p x → w.tape q = some (.drop x) →
      (v.at (q + 1) c).isSome ≠ (w.at (q + 1) c).isSome → Fell (q + 1) c
/-- `c` stands elsewhere for the ranks from `s` on, `p` its parent before or after. -/
inductive Hung : Nat → Item → Item → Prop
  | base {c p} : parent v.base c ≠ parent w.base c →
      (parent v.base c = some p ∨ parent w.base c = some p) → Hung 0 c p
  | move {q c up k p} : v.did q ≠ w.did q →
      (v.did q = some (.hang c up k) ∨ w.did q = some (.hang c up k)) →
      (up = some p ∨ parent (w.at q) c = some p) → Hung (q + 1) c p
end

/-- The record at `q` is asked again. Every reason stands at or below `q`. -/
inductive Marked (q : Nat) : Prop
  | new : v.tape q = none → Marked q
  | fell {s c op i} : Fell v w s c → s ≤ q → w.tape q = some op →
      (i = op.item ∨ op.under = some i) → Under v w i c → Marked q
  | ring {s c p m up k} : Hung v w s c p → s ≤ q → w.tape q = some (.hang m up k) →
      Under v w p m → Marked q
  | landed {m up k} : w.tape q = some (.hang m up (some k)) →
      (v.base m).map (·.floor) ≠ (w.base m).map (·.floor) → Marked q
  | floor {s op m up k} : w.tape q = some (.hang m up (some k)) → s < q → v.did s ≠ w.did s →
      (v.did s = some op ∨ w.did s = some op) → op.item = m → Marked q

variable {v w}

theorem Under.trans {i p c} (h : Under v w i p) (h' : Under v w p c) : Under v w i c := by
  induction h with
  | here => exact h'
  | up n _ ih => exact .up n (ih h')

/-- The parent of an item a record does not name stays as it was, and its floor. -/
theorem apply_other {s : Full} {op : Op} {i t} (h : apply s op i = some t) (ne : i ≠ op.item) :
    ∃ u, s i = some u ∧ u.path.head? = t.path.head? ∧ u.floor = t.floor := by
  cases op with
  | put x up => simp only [Op.item] at ne; simp [apply, ne] at h; exact ⟨t, h, rfl, rfl⟩
  | drop x =>
    simp only [Op.item] at ne
    simp only [apply, ne, ite_false, Option.filter_eq_some_iff] at h
    exact ⟨t, h.1, rfl, rfl⟩
  | hang x up k =>
    simp only [Op.item] at ne
    simp only [apply, ne, ite_false, Option.map_eq_some_iff] at h
    obtain ⟨u, hu, e⟩ := h
    refine ⟨u, hu, ?_⟩
    split at e
    · rename_i m; subst e; exact ⟨(upto_head x _ _ m).symm, rfl⟩
    · subst e; exact ⟨rfl, rfl⟩

/-- A record that took names the new parent of its own item. -/
theorem apply_own {s : Full} {op : Op} {t} (took : takes s op = true)
    (h : apply s op op.item = some t) : t.path.head? = op.under := by
  cases op with
  | put x up =>
    simp only [takes, Bool.and_eq_true, Option.isSome_iff_exists] at took
    obtain ⟨_, l, hl⟩ := took
    simp [apply, Op.item, hl] at h
    simp [← h, line_head hl, Op.under]
  | drop x => simp [apply, Op.item] at h
  | hang x up k =>
    simp only [takes] at took
    split at took
    · rename_i a l ha hl
      simp [apply, Op.item, ha, hl] at h
      simp [← h, line_head hl, Op.under]
    · simp at took

theorem near_at {u : World} (side : u = v ∨ u = w) :
    ∀ q {i t p}, u.at q i = some t → t.path.head? = some p → Near v w i p := by
  intro q
  induction q with
  | zero =>
    intro i t p h hp
    rw [World.at] at h
    rcases side with rfl | rfl
    · exact .before h hp
    · exact .after h hp
  | succ q ih =>
    intro i t p h hp
    cases e : u.did q with
    | none => rw [at_void e] at h; exact ih h hp
    | some op =>
      rw [at_did e] at h
      by_cases own : i = op.item
      · subst own
        have := apply_own (did_some e).2 h
        rw [hp] at this
        rcases side with rfl | rfl
        · exact .was (did_some e).1 this.symm
        · exact .is (did_some e).1 this.symm
      · obtain ⟨b, hb, hh, _⟩ := apply_other h own
        exact ih hb (hh.trans hp)

theorem under_at {u : World} (side : u = v ∨ u = w) (g : Good u.base) (q : Nat) :
    ∀ (n : Nat) {i t}, u.at q i = some t → t.path.length = n → ∀ c ∈ t.path, Under v w i c := by
  intro n
  induction n with
  | zero => intro i t _ len c hc; simp [List.length_eq_zero_iff.mp len] at hc
  | succ n ih =>
    intro i t h len c hc
    cases hp : t.path.head? with
    | none => simp [List.head?_eq_none_iff] at hp; simp [hp] at hc
    | some p =>
      obtain ⟨b, hb, e⟩ := (World.good g q).parent h hp
      have near := near_at side q h hp
      rw [e] at hc
      rcases List.mem_cons.mp hc with rfl | hc
      · exact .up near .here
      · exact .up near (ih hb (by simpa [e] using len) c hc)

/-- Where two states differ on whether `x` is above `y`, an item at or above `y` in both has
another parent, and they differ there too. -/
theorem parts {s t : Full} (gs : Good s) (gt : Good t) (x : Item) :
    ∀ (n : Nat) {y a b}, s y = some a → t y = some b → a.path.length = n → y ≠ x → x ∈ a.path →
      x ∉ b.path → ∃ c a' b', (c = y ∨ c ∈ a.path) ∧ s c = some a' ∧ t c = some b' ∧ c ≠ x ∧
        a'.path.head? ≠ b'.path.head? ∧ x ∈ a'.path ∧ x ∉ b'.path := by
  intro n
  induction n with
  | zero => intro y a b _ _ len _ m _; simp [List.length_eq_zero_iff.mp len] at m
  | succ n ih =>
    intro y a b ha hb len yx on off
    by_cases same : a.path.head? = b.path.head?
    · cases hp : a.path.head? with
      | none => simp [List.head?_eq_none_iff] at hp; simp [hp] at on
      | some p =>
        obtain ⟨a₁, ha₁, ea⟩ := gs.parent ha hp
        obtain ⟨b₁, hb₁, eb⟩ := gt.parent hb (same ▸ hp)
        rw [eb] at off
        simp only [List.mem_cons, not_or] at off
        have on' : x ∈ a₁.path := by
          rw [ea] at on
          rcases List.mem_cons.mp on with e | m
          · exact absurd e off.1
          · exact m
        obtain ⟨c, a', b', mem, rest⟩ :=
          ih ha₁ hb₁ (by simpa [ea] using len) (fun e => off.1 e.symm) on' off.2
        refine ⟨c, a', b', .inr ?_, rest⟩
        rw [ea]
        rcases mem with rfl | m
        · exact List.mem_cons_self ..
        · exact List.mem_cons_of_mem _ m
    · exact ⟨y, a, b, .inl rfl, ha, hb, yx, same, on, off⟩

variable (v w) in
/-- Something at or above `y` changed whether it stands, at or below `q`. -/
def Sunk (q : Nat) (y : Item) : Prop := ∃ s d, s ≤ q ∧ Under v w y d ∧ Fell v w s d

theorem Sunk.later {q y} (h : Sunk v w q y) : Sunk v w (q + 1) y := by
  obtain ⟨s, d, le, u, f⟩ := h; exact ⟨s, d, Nat.le_succ_of_le le, u, f⟩

theorem Sunk.below {q y c} (u : Under v w y c) (h : Sunk v w q c) : Sunk v w q y := by
  obtain ⟨s, d, le, u', f⟩ := h; exact ⟨s, d, le, u.trans u', f⟩

variable (v w) in
/-- The walk up from `p` was made for `c`, or `c` sank. -/
def Walked (q : Nat) (c p : Item) : Prop := (∃ s, s ≤ q ∧ Hung v w s c p) ∨ Sunk v w q c

theorem Walked.later {q c p} (h : Walked v w q c p) : Walked v w (q + 1) c p := by
  rcases h with ⟨s, le, h⟩ | h
  · exact .inl ⟨s, Nat.le_succ_of_le le, h⟩
  · exact .inr h.later

variable (v w) in
/-- A rank names one record. -/
def Names : Prop := ∀ q a b, v.tape q = some a → w.tape q = some b → a = b

theorem did_same (n : Names v w) {q a b} (ha : v.did q = some a) (hb : w.did q = some b) : a = b :=
  n q a b (did_some ha).1 (did_some hb).1

/-- `at (q+1)` at an item no record that took at `q` names. -/
theorem at_other {u : World} {q i t} (h : u.at (q + 1) i = some t)
    (ne : ∀ op, u.did q = some op → i ≠ op.item) :
    ∃ b, u.at q i = some b ∧ b.path.head? = t.path.head? ∧ b.floor = t.floor := by
  cases e : u.did q with
  | none => rw [at_void e] at h; exact ⟨t, h, rfl, rfl⟩
  | some op => rw [at_did e] at h; exact apply_other h (ne op e)

/-- A move that took: its item stood, and stands under the target. -/
theorem hang_stood {s : Full} {x up k} (h : takes s (.hang x up k) = true) :
    ∃ t, s x = some t ∧ ∃ l, line s up = some l ∧ x ∉ l ∧ admits k t.floor = true := by
  simp only [takes] at h
  split at h
  · rename_i a l ha hl; simp at h; exact ⟨a, ha, l, hl, h.1, h.2⟩
  · simp at h

/-- An item that stands in both under two parents was walked up from both. -/
theorem hung_find (n : Names v w) : ∀ q {c a b}, v.at q c = some a → w.at q c = some b →
    a.path.head? ≠ b.path.head? → ∀ p, (a.path.head? = some p ∨ b.path.head? = some p) →
      Walked v w q c p := by
  intro q
  induction q with
  | zero =>
    intro c a b ha hb ne p hp
    rw [World.at] at ha hb
    refine .inl ⟨0, Nat.le_refl _, .base ?_ ?_⟩ <;> simp only [parent, ha, hb, Option.bind_some]
    · exact ne
    · exact hp
  | succ q ih =>
    intro c a b ha hb ne p hp
    -- neither record that took names `c`
    by_cases va : ∃ op, v.did q = some op ∧ c = op.item
    · obtain ⟨op, hv, rfl⟩ := va
      have ha' := ha
      rw [at_did hv] at ha
      have ea := apply_own (did_some hv).2 ha
      cases hw : w.did q with
      | some op' =>
        cases did_same n hv hw
        rw [at_did hw] at hb
        exact absurd (ea.trans (apply_own (did_some hw).2 hb).symm) ne
      | none =>
        have flip : v.did q ≠ w.did q := by rw [hv, hw]; simp
        cases op with
        | put x up => exact .inr ⟨q + 1, x, Nat.le_refl _, .here, .put flip (.inl hv)⟩
        | drop x => simp [apply, Op.item] at ha
        | hang x up k =>
          rw [at_void hw] at hb
          refine .inl ⟨q + 1, Nat.le_refl _, .move flip (.inl hv) ?_⟩
          rcases hp with hp | hp
          · exact .inl (by rw [← hp, ea]; rfl)
          · refine .inr ?_
            rw [parent, hb]
            exact hp
    · have va' : ∀ op, v.did q = some op → c ≠ op.item := fun op h e => va ⟨op, h, e⟩
      obtain ⟨a₀, ha₀, eha, _⟩ := at_other ha va'
      by_cases wb : ∃ op, w.did q = some op ∧ c = op.item
      · obtain ⟨op, hw, rfl⟩ := wb
        have hv : v.did q = none := by
          cases hv : v.did q with
          | none => rfl
          | some op' => cases did_same n hv hw; exact absurd rfl (va' _ hv)
        have flip : v.did q ≠ w.did q := by rw [hv, hw]; simp
        rw [at_did hw] at hb
        have eb := apply_own (did_some hw).2 hb
        cases op with
        | put x up => exact .inr ⟨q + 1, x, Nat.le_refl _, .here, .put flip (.inr hw)⟩
        | drop x => simp [apply, Op.item] at hb
        | hang x up k =>
          obtain ⟨b₀, hb₀, _⟩ := hang_stood (did_some hw).2
          have own : ∀ p, (up = some p ∨ b₀.path.head? = some p) → Walked v w (q + 1) x p := by
            intro p h
            refine .inl ⟨q + 1, Nat.le_refl _, .move flip (.inr hw) ?_⟩
            simpa only [parent, hb₀, Option.bind_some] using h
          rcases hp with hp | hp
          · by_cases same : a₀.path.head? = b₀.path.head?
            · exact own p (.inr (by rw [← same, eha, hp]))
            · exact (ih ha₀ hb₀ same p (.inl (eha.trans hp))).later
          · exact own p (.inl (by rw [← hp, eb]; rfl))
      · have wb' : ∀ op, w.did q = some op → c ≠ op.item := fun op h e => wb ⟨op, h, e⟩
        obtain ⟨b₀, hb₀, ehb, _⟩ := at_other hb wb'
        refine (ih ha₀ hb₀ (by rw [eha, ehb]; exact ne) p ?_).later
        rw [eha, ehb]
        exact hp

/-- A record that took changes whether an item stands only where it puts or drops it, or drops
one above it. -/
theorem stands_apply {s : Full} {op : Op} {i} (took : takes s op = true)
    (h : (apply s op i).isSome ≠ (s i).isSome) :
    (∃ up, op = .put i up) ∨ op = .drop i ∨ ∃ x t, op = .drop x ∧ s i = some t ∧ x ∈ t.path := by
  cases op with
  | put x up =>
    by_cases ix : i = x
    · exact .inl ⟨up, by rw [ix]⟩
    · simp [apply, ix] at h
  | drop x =>
    by_cases ix : i = x
    · exact .inr (.inl (by rw [ix]))
    · refine .inr (.inr ⟨x, ?_⟩)
      simp only [apply, ix, ite_false] at h
      cases e : s i with
      | none => simp [e] at h
      | some t =>
        refine ⟨t, rfl, rfl, ?_⟩
        refine Classical.byContradiction fun off => ?_
        simp [e, Option.filter, off] at h
  | hang x up k => simp [apply] at h

/-- Every item that stands in one and not the other has a fallen one at or above it. -/
theorem fell_find (gv : Good v.base) (gw : Good w.base) (n : Names v w) :
    ∀ q {y}, (v.at q y).isSome ≠ (w.at q y).isSome → Sunk v w q y := by
  intro q
  induction q with
  | zero =>
    intro y h
    rw [World.at, World.at] at h
    exact ⟨0, y, Nat.le_refl _, .here, .base h⟩
  | succ q ih =>
    intro y h
    by_cases before : (v.at q y).isSome = (w.at q y).isSome
    · -- one record that took made the difference
      have lone : ∀ {u op}, (u = v ∨ u = w) → Good u.base → v.did q ≠ w.did q →
          (v.did q = some op ∨ w.did q = some op) → u.did q = some op →
          (u.at (q + 1) y).isSome ≠ (u.at q y).isSome → Sunk v w (q + 1) y := by
        intro u op side g flip who hu ne
        rw [at_did hu] at ne
        rcases stands_apply (did_some hu).2 ne with ⟨up, rfl⟩ | rfl | ⟨x, t, rfl, ht, m⟩
        · exact ⟨q + 1, y, Nat.le_refl _, .here, .put flip who⟩
        · exact ⟨q + 1, y, Nat.le_refl _, .here, .drop flip who⟩
        · exact ⟨q + 1, x, Nat.le_refl _, under_at side g q _ ht rfl x m, .drop flip who⟩
      cases hv : v.did q with
      | none =>
        cases hw : w.did q with
        | none => rw [at_void hv, at_void hw] at h; exact absurd before h
        | some op =>
          refine lone (.inr rfl) gw (by rw [hv, hw]; simp) (.inr hw) hw ?_
          rw [at_void hv] at h
          rw [← before]
          exact h.symm
      | some op =>
        cases hw : w.did q with
        | none =>
          refine lone (.inl rfl) gv (by rw [hv, hw]; simp) (.inl hv) hv ?_
          rw [at_void hw] at h
          rw [before]
          exact h
        | some op' =>
          cases did_same n hv hw
          -- the same record took in both: a drop of an item above `y` in one alone
          have both : ∀ {s t : Full} {a b x}, Good s → Good t → op = .drop x →
              s y = some a → t y = some b → x ∈ a.path → x ∉ b.path → y ≠ x →
              (∀ c, (c = y ∨ c ∈ a.path) → Under v w y c) →
              (∀ {c a' b'}, s c = some a' → t c = some b' → a'.path.head? ≠ b'.path.head? →
                ∀ p, a'.path.head? = some p → Walked v w q c p ∧
                  (∀ x ∈ a'.path, Under v w p x)) →
              (∀ {c a' b'}, s c = some a' → t c = some b' → c ≠ x → x ∈ a'.path → x ∉ b'.path →
                (v.at (q + 1) c).isSome ≠ (w.at (q + 1) c).isSome) →
              Sunk v w (q + 1) y := by
            intro s t a b x gs gt e ha hb on off yx reach walk differ
            obtain ⟨c, a', b', mem, ha', hb', cx, ne, on', off'⟩ :=
              parts gs gt x _ ha hb rfl yx on off
            cases hp : a'.path.head? with
            | none => simp [List.head?_eq_none_iff] at hp; simp [hp] at on'
            | some p =>
              obtain ⟨walked, above⟩ := walk ha' hb' ne p hp
              rcases walked with ⟨s', le, hung⟩ | sunk
              · exact ⟨q + 1, c, Nat.le_refl _, reach c mem,
                  .check hung le (above x on') (e ▸ (did_some hw).1)
                    (differ ha' hb' cx on' off')⟩
              · exact (Sunk.below (reach c mem) sunk).later
          have gone : ∀ {s : Full} {c a x}, s c = some a → x ∈ a.path →
              (apply s (.drop x) c).isSome = false := by
            intro s c a x hc m; simp only [apply]; split <;> simp [hc, Option.filter, m]
          have kept : ∀ {s : Full} {c a x}, s c = some a → c ≠ x → x ∉ a.path →
              (apply s (.drop x) c).isSome = true := by
            intro s c a x hc cx m; simp [apply, cx, hc, Option.filter, m]
          have reach : ∀ {u : World} {a}, (u = v ∨ u = w) → Good u.base → u.at q y = some a →
              ∀ c, (c = y ∨ c ∈ a.path) → Under v w y c := by
            intro u a side g ha c mem
            rcases mem with rfl | m
            · exact .here
            · exact under_at side g q _ ha rfl c m
          have above : ∀ {u : World} {c a p}, (u = v ∨ u = w) → Good u.base → u.at q c = some a →
              a.path.head? = some p → ∀ x ∈ a.path, Under v w p x := by
            intro u c a p side g ha hp x m
            obtain ⟨z, hz, e⟩ := (World.good g q).parent ha hp
            rw [e] at m
            rcases List.mem_cons.mp m with rfl | m
            · exact .here
            · exact under_at side g q _ hz rfl x m
          rw [at_did hv, at_did hw] at h
          have tv := (did_some hv).2
          have tw := (did_some hw).2
          by_cases dv : (apply (v.at q) op y).isSome = (v.at q y).isSome
          · have dw : (apply (w.at q) op y).isSome ≠ (w.at q y).isSome := by
              intro e; exact h (dv.trans (before.trans e.symm))
            rcases stands_apply tw dw with ⟨up, rfl⟩ | rfl | ⟨x, b, rfl, hb, m⟩
            · simp only [takes, Bool.and_eq_true] at tv tw
              simp [apply, tv.2, tw.2] at h
            · simp [apply] at h
            · obtain ⟨a, ha⟩ : ∃ a, v.at q y = some a := by
                rw [← Option.isSome_iff_exists, before, hb]; rfl
              have yx : y ≠ x := by rintro rfl; exact ((World.good gw q) _ _ hb).1 m
              have off : x ∉ a.path := by intro m'; rw [gone ha m', ha] at dv; simp at dv
              refine both (World.good gw q) (World.good gv q) rfl hb ha m off yx
                (reach (.inr rfl) gw hb) ?_ ?_
              · intro c a' b' ha' hb' ne p hp
                exact ⟨hung_find n q hb' ha' ne.symm p (.inr hp), above (.inr rfl) gw ha' hp⟩
              · intro c a' b' ha' hb' cx on' off'
                rw [at_did hv, at_did hw, gone ha' on', kept hb' cx off']; simp
          · rcases stands_apply tv dv with ⟨up, rfl⟩ | rfl | ⟨x, a, rfl, ha, m⟩
            · simp only [takes, Bool.and_eq_true] at tv tw
              simp [apply, tv.2, tw.2] at h
            · simp [apply] at h
            · obtain ⟨b, hb⟩ : ∃ b, w.at q y = some b := by
                rw [← Option.isSome_iff_exists, ← before, ha]; rfl
              have yx : y ≠ x := by rintro rfl; exact ((World.good gv q) _ _ ha).1 m
              have off : x ∉ b.path := by
                intro m'; exact h (by rw [gone ha m, gone hb m'])
              refine both (World.good gv q) (World.good gw q) rfl ha hb m off yx
                (reach (.inl rfl) gv ha) ?_ ?_
              · intro c a' b' ha' hb' ne p hp
                exact ⟨hung_find n q ha' hb' ne p (.inl hp), above (.inl rfl) gv ha' hp⟩
              · intro c a' b' ha' hb' cx on' off'
                rw [at_did hv, at_did hw, gone ha' on', kept hb' cx off']; simp
    · exact (ih before).later

variable (v w) in
/-- What may have moved the floor on `c`. -/
def Floored (q : Nat) (c : Item) : Prop :=
  (v.base c).map (·.floor) ≠ (w.base c).map (·.floor) ∨
    (∃ s op, s < q ∧ v.did s ≠ w.did s ∧ (v.did s = some op ∨ w.did s = some op) ∧ op.item = c)

/-- An item that stands in both on two floors had one of its own records change its answer. -/
theorem floor_find : ∀ q {c a b}, v.at q c = some a → w.at q c = some b →
    a.floor ≠ b.floor → Floored v w q c := by
  intro q
  induction q with
  | zero =>
    intro c a b ha hb ne
    rw [World.at] at ha hb
    exact .inl (by simpa [ha, hb] using ne)
  | succ q ih =>
    intro c a b ha hb ne
    have later : Floored v w q c → Floored v w (q + 1) c := by
      rintro (h | ⟨s, op, lt, rest⟩)
      · exact .inl h
      · exact .inr ⟨s, op, Nat.lt_succ_of_lt lt, rest⟩
    by_cases flip : v.did q = w.did q
    · cases hv : v.did q with
      | none =>
        rw [at_void hv] at ha
        rw [at_void (flip ▸ hv)] at hb
        exact later (ih ha hb ne)
      | some op =>
        have hw : w.did q = some op := flip ▸ hv
        rw [at_did hv] at ha
        rw [at_did hw] at hb
        by_cases own : c = op.item
        · subst own
          cases op with
          | put x up =>
            simp only [apply, Op.item, ite_true, Option.map_eq_some_iff] at ha hb
            obtain ⟨_, _, rfl⟩ := ha
            obtain ⟨_, _, rfl⟩ := hb
            exact absurd rfl ne
          | drop x => simp [apply, Op.item] at ha
          | hang x up k =>
            simp only [apply, Op.item, ite_true, Option.map_eq_some_iff] at ha hb
            obtain ⟨a₀, ha₀, rfl⟩ := ha
            obtain ⟨b₀, hb₀, rfl⟩ := hb
            cases k with
            | some k => exact absurd rfl ne
            | none => exact later (ih ha₀ hb₀ ne)
        · obtain ⟨a₀, ha₀, _, fa⟩ := apply_other ha own
          obtain ⟨b₀, hb₀, _, fb⟩ := apply_other hb own
          exact later (ih ha₀ hb₀ (by rw [fa, fb]; exact ne))
    · by_cases own : ∃ op, (v.did q = some op ∨ w.did q = some op) ∧ op.item = c
      · obtain ⟨op, who, e⟩ := own
        exact .inr ⟨q, op, Nat.lt_succ_self _, flip, who, e⟩
      · obtain ⟨a₀, ha₀, _, fa⟩ := at_other ha fun op h e => own ⟨op, .inl h, e.symm⟩
        obtain ⟨b₀, hb₀, _, fb⟩ := at_other hb fun op h e => own ⟨op, .inr h, e.symm⟩
        exact later (ih ha₀ hb₀ (by rw [fa, fb]; exact ne))

/-- The marking finds every answer the change made wrong. -/
theorem marks_find (gv : Good v.base) (gw : Good w.base) (n : Names v w) {q op}
    (hv : v.tape q = some op) (hw : w.tape q = some op)
    (wrong : takes (v.at q) op ≠ takes (w.at q) op) : Marked v w q := by
  have fallen : ∀ {i}, (i = op.item ∨ op.under = some i) →
      (v.at q i).isSome ≠ (w.at q i).isSome → Marked v w q := by
    intro i names ne
    obtain ⟨s, d, le, u, f⟩ := fell_find gv gw n q ne
    exact .fell f le hw names u
  by_cases item : (v.at q op.item).isSome = (w.at q op.item).isSome
  · by_cases target : (line (v.at q) op.under).isSome = (line (w.at q) op.under).isSome
    · cases op with
      | put x up =>
        simp only [Op.item, Op.under] at item target
        simp only [takes, target] at wrong
        rw [← Option.not_isSome, ← Option.not_isSome, item] at wrong
        exact absurd rfl wrong
      | drop x => exact absurd item wrong
      | hang x up k =>
        simp only [Op.item, Op.under] at item target
        simp only [takes] at wrong
        cases ha : v.at q x with
        | none =>
          have hb : w.at q x = none := by
            rw [ha] at item; simpa using item.symm
          simp [ha, hb] at wrong
        | some a =>
          obtain ⟨b, hb⟩ : ∃ b, w.at q x = some b := by
            rw [← Option.isSome_iff_exists, ← item, ha]; rfl
          cases hl : line (v.at q) up with
          | none =>
            have hm : line (w.at q) up = none := by rw [hl] at target; simpa using target.symm
            simp [ha, hb, hl, hm] at wrong
          | some l =>
            obtain ⟨m, hm⟩ : ∃ m, line (w.at q) up = some m := by
              rw [← Option.isSome_iff_exists, ← target, hl]; rfl
            simp only [ha, hb, hl, hm] at wrong
            by_cases ring : x ∈ l ↔ x ∈ m
            · have ne : a.floor ≠ b.floor := by
                intro e
                apply wrong
                simp [e, ring]
              cases k with
              | none => simp [admits, ring] at wrong
              | some k =>
                rcases floor_find q ha hb ne with h | ⟨s, op, lt, flip, who, e⟩
                · exact .landed hw h
                · exact .floor hw lt flip who e
            · cases up with
              | none =>
                simp only [line, Option.some.injEq] at hl hm
                exact absurd (by rw [← hl, ← hm]) ring
              | some y =>
                obtain ⟨a₁, ha₁, rfl⟩ := line_item hl y rfl
                obtain ⟨b₁, hb₁, rfl⟩ := line_item hm y rfl
                by_cases yx : x = y
                · exact absurd (by simp [yx]) ring
                · simp only [List.mem_cons, yx, false_or] at ring
                  -- the item whose parent differs below `x`
                  have close : ∀ {c a' b' p u}, (u = v ∨ u = w) → Good u.base →
                      v.at q c = some a' → w.at q c = some b' →
                      a'.path.head? ≠ b'.path.head? →
                      (a'.path.head? = some p ∨ b'.path.head? = some p) →
                      Under v w y c → Under v w p x → Marked v w q := by
                    intro c a' b' p u _ _ ha' hb' ne hp reach above
                    rcases hung_find n q ha' hb' ne p hp with ⟨s, le, hung⟩ | sunk
                    · exact .ring hung le hw above
                    · obtain ⟨s, d, le, under, f⟩ := Sunk.below reach sunk
                      exact .fell f le hw (.inr rfl) under
                  have above : ∀ {u : World} {c a p}, (u = v ∨ u = w) → Good u.base →
                      u.at q c = some a → a.path.head? = some p → x ∈ a.path → Under v w p x := by
                    intro u c a p side g ha hp m
                    obtain ⟨z, hz, e⟩ := (World.good g q).parent ha hp
                    rw [e] at m
                    rcases List.mem_cons.mp m with rfl | m
                    · exact .here
                    · exact under_at side g q _ hz rfl x m
                  have reach : ∀ {u : World} {a c}, (u = v ∨ u = w) → Good u.base →
                      u.at q y = some a → (c = y ∨ c ∈ a.path) → Under v w y c := by
                    intro u a c side g ha mem
                    rcases mem with rfl | m
                    · exact .here
                    · exact under_at side g q _ ha rfl c m
                  have some_head : ∀ {l : List Item}, x ∈ l → ∃ p, l.head? = some p := by
                    intro l m; cases l with
                    | nil => simp at m
                    | cons p l => exact ⟨p, rfl⟩
                  by_cases on : x ∈ a₁.path
                  · have off : x ∉ b₁.path := fun m => ring ⟨fun _ => m, fun _ => on⟩
                    obtain ⟨c, a', b', mem, ha', hb', _, ne, on', _⟩ := parts (World.good gv q)
                      (World.good gw q) x _ ha₁ hb₁ rfl (fun e => yx e.symm) on off
                    obtain ⟨p, hp⟩ := some_head on'
                    exact close (.inl rfl) gv ha' hb' ne (.inl hp) (reach (.inl rfl) gv ha₁ mem)
                      (above (.inl rfl) gv ha' hp on')
                  · have off : x ∈ b₁.path := Classical.byContradiction fun m =>
                      ring ⟨fun h => absurd h on, fun h => absurd h m⟩
                    obtain ⟨c, b', a', mem, hb', ha', _, ne, on', _⟩ := parts (World.good gw q)
                      (World.good gv q) x _ hb₁ ha₁ rfl (fun e => yx e.symm) off on
                    obtain ⟨p, hp⟩ := some_head on'
                    exact close (.inr rfl) gw ha' hb' ne.symm (.inr hp)
                      (reach (.inr rfl) gw hb₁ mem) (above (.inr rfl) gw hb' hp on')
    · cases hu : op.under with
      | none => simp [hu, line] at target
      | some p => exact fallen (.inr hu) (by simpa [hu, line] using target)
  · exact fallen (.inl rfl) item

/-! ## The loop -/

open Classical in
/-- A record's answer after its turn: asked again where marked, else the one kept. -/
noncomputable def answer (v w : World) (mark : Nat → Prop) (s : Full) (q : Nat) : Option Op :=
  (w.tape q).filter fun op => if mark q then takes s op else (v.did q).isSome

/-- The loop over the records in rank order. -/
noncomputable def loop (v w : World) (mark : Nat → Prop) : Nat → Full
  | 0 => w.base
  | q + 1 =>
    match answer v w mark (loop v w mark q) q with
    | some op => apply (loop v w mark q) op
    | none => loop v w mark q

variable {mark : Nat → Prop}

theorem answer_right (gv : Good v.base) (gw : Good w.base) (n : Names v w)
    (more : ∀ q, Marked v w q → mark q) (q : Nat) : answer v w mark (w.at q) q = w.did q := by
  rw [World.did, answer]
  cases hw : w.tape q with
  | none => rfl
  | some op =>
    by_cases m : mark q
    · simp [m]
    · have hv : v.tape q = some op := by
        cases hv : v.tape q with
        | none => exact absurd (more q (.new hv)) m
        | some op' => rw [n q op' op hv hw]
      have same : takes (v.at q) op = takes (w.at q) op :=
        Classical.byContradiction fun ne => m (more q (marks_find gv gw n hv hw ne))
      have kept : (v.did q).isSome = takes (w.at q) op := by
        rw [World.did, hv, ← same]
        cases h : takes (v.at q) op <;> simp [Option.filter, h]
      simp [m, Option.filter, kept]

/-- Asking only what is marked, or more, gives the full fold of the records left over the new
base. -/
theorem loop_full (gv : Good v.base) (gw : Good w.base) (n : Names v w)
    (more : ∀ q, Marked v w q → mark q) : ∀ q, loop v w mark q = w.at q := by
  intro q
  induction q with
  | zero => rfl
  | succ q ih =>
    rw [loop, ih, answer_right gv gw n more q, World.at, World.did]

/-- What the device renders after a change, from the new head's places and the answers it holds,
is the full fold of its records over that head. -/
theorem view_full (gv : Good v.base) (gw : Good w.base) (n : Names v w)
    (more : ∀ q, Marked v w q → mark q) (q : Nat) (i : Item) (l : List Item) :
    Climbs (joined (placed w.base) (fun r => answer v w mark (loop v w mark r) r) q) i l ↔
      ∃ f, w.at q i = some ⟨l, f⟩ := by
  have e : (fun r => answer v w mark (loop v w mark r) r) = w.did := by
    funext r
    rw [loop_full gv gw n more r, answer_right gv gw n more r]
  rw [e]
  exact (join_full w _ (agree_placed gw).1 (agree_placed gw).2 q).1.climb i l

/-- A landing that leaves the base as the device had it, and every record, asks nothing. -/
theorem quiet (base : v.base = w.base) (tape : v.tape = w.tape) {q op} (h : w.tape q = some op) :
    ¬ Marked v w q := by
  have e : v = w := by cases v; cases w; simp_all
  subst e
  have none : (∀ s c, ¬ Fell v v s c) ∧ (∀ s c p, ¬ Hung v v s c p) := by
    have hung : ∀ s c p, ¬ Hung v v s c p := by
      intro s c p h
      cases h with
      | base ne => exact ne rfl
      | move ne => exact ne rfl
    refine ⟨?_, hung⟩
    intro s c f
    cases f with
    | base ne => exact ne rfl
    | put ne => exact ne rfl
    | drop ne => exact ne rfl
    | check hu => exact hung _ _ _ hu
  intro m
  cases m with
  | new hn => rw [h] at hn; cases hn
  | fell f => exact none.1 _ _ f
  | ring f => exact none.2 _ _ _ f
  | landed _ ne => exact ne rfl
  | floor _ _ ne => exact ne rfl

end Marks

/-! ## What fails without each part -/

section Fails

def seats (l : List (Item × List Item)) : Full := fun i =>
  (l.find? (·.1 = i)).map fun e => ⟨e.2, none⟩

def tape (l : List (Option Op)) : Nat → Option Op := fun q => (l[q]?).join

/-- A folder is dropped and put again: its child is gone, though its place still names the folder
and the folder stands. Only the life the place names tells. -/
def again : World := ⟨seats [(1, []), (2, [1])], tape [some (.drop 1), some (.put 1 none)]⟩

example : again.at 2 1 = some ⟨[], none⟩ ∧ again.at 2 2 = none := by decide
example : ((joined (placed again.base) again.did 2).spot 2).map (fun p => (p.up, p.life)) =
      some (some 1, 0) ∧ (joined (placed again.base) again.did 2).life 1 = 2 := by decide

/-- Two of an item's moves refused in one answer: it ends where it was, yet the move between them,
which it blocked, now takes. Each refusal marks from its own rank, never both by where they end. -/
def refuser : World := ⟨seats [(1, []), (2, [])],
  tape [some (.hang 1 (some 2) none), some (.hang 2 (some 1) none), some (.hang 1 none none)]⟩
def refused : World := { refuser with tape := tape [none, some (.hang 2 (some 1) none), none] }

example : (refuser.at 3 1).map (·.path) = (refused.at 3 1).map (·.path) ∧
    refuser.did 1 = none ∧ refused.did 1 = some (.hang 2 (some 1) none) := by decide

/-- Another writer moves an item under a folder our pending delete drops. The item stands in both
heads and nothing is above it to walk up to; its own later move no longer takes. Only the check
after the delete tells. -/
def apart : World := ⟨seats [(1, []), (2, []), (3, [])],
  tape [some (.drop 1), some (.hang 3 (some 2) none)]⟩
def beneath : World := { apart with base := seats [(1, []), (2, []), (3, [1])] }

example : (apart.base 3).isSome = (beneath.base 3).isSome ∧
    apart.did 1 = some (.hang 3 (some 2) none) ∧ beneath.did 1 = none := by decide

/-- A room's move leaves a floor: once it is refused, an earlier-ranked one of the room takes. -/
def raised : World := ⟨seats [(1, []), (2, [])],
  tape [some (.hang 1 none (some 5)), some (.hang 1 (some 2) (some 4))]⟩
def lowered : World := { raised with tape := tape [none, some (.hang 1 (some 2) (some 4))] }

example : raised.did 1 = none ∧ lowered.did 1 = some (.hang 1 (some 2) (some 4)) := by decide

end Fails

end Embedded.Joined
