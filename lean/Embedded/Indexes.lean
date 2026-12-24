/-!
# Indexes: where a writer's dictionary index lives when the head holds the last writer

`lean/Embedded/Law.lean` keeps a field's last writer and its watermark in the head, and gives a
displaced writer a name document. It orders keys by a writer's tie and has no dictionary. The
product's chunks name each author by a small index (`docs/spec/sync/peers.yaml`, Indexed), minted
once a field and writer and resolved both ways, so this model adds it: the head's last writer
carries its index beside its watermark, and a displaced writer's name document carries both.

* **An index is given once.** A fold by the last writer takes its index from the head. A fold that
  takes the field over reads its own name document: there it finds the index an earlier takeover
  filed, and where there is none the writer is new and takes the next. No other writer's index
  moves, no two writers share one (`index_kept`, `indexed`, `one_writer`, `wf_step`).
* **A name document's index is never stale**, though its watermark is while its writer is the last
  (`filed_index`). So a reader of an index alone reads the name first and the head only where
  there is none, and a reader of a watermark reads the head first.
* **The law's "no push reads its own name" does not hold here, and costs no conflict.** A name is
  written only by a fold that takes the field from its writer, which writes the head too
  (`name_taken`), and every push that folds reads the head.
* **Costs**, beside the law's four documents read and three written: a steady writer nothing; a
  takeover one range, at most two documents and one write (`steady`, `takeover`). One document is
  the taker's own name, read where it returns. The other is the displaced writer's, which the
  database reads as it replaces it (`convex-backend`, `transaction.rs`, `patch_inner` and
  `replace_inner` call `get_inner`), where one was filed before.

Not modelled: the chunks that spell the indexes, a dead field's pass, which deletes every name
(`Law.lean`, `names_collected`), and a slice that folds several writers in one transaction, which
is these steps in turn with only the documents that end changed written. An outside write's author
is indexed by `adopt`, and is taken never to push.
-/

namespace Embedded.Indexes

abbrev Writer := Nat

/-- What a field holds of one writer: its index, and its watermark, one past the greatest of its
counters the field folded, 0 for none. -/
structure Entry where
  index : Nat
  through : Nat
deriving DecidableEq, Repr

/-- The head's last writer, and whether a name document stands for it, which says whether the
fold that displaces it inserts one or replaces it. -/
structure Last where
  writer : Writer
  entry : Entry
  filed : Bool
deriving DecidableEq, Repr

structure Field where
  next : Nat
  last : Option Last
  names : Writer → Option Entry

/-- An unstarted field: `next` is past the indexes its laying reserves. -/
def born (next : Nat) : Field := ⟨next, none, fun _ => none⟩

def set (names : Writer → Option Entry) (w : Writer) (e : Entry) : Writer → Option Entry :=
  fun v => if v = w then some e else names v

/-- Index ranges read, documents read and documents written of the names table. -/
structure Cost where
  ranges : Nat
  reads : Nat
  writes : Nat
deriving DecidableEq, Repr

/-- The name documents after the last writer is displaced: its entry moves out of the head. -/
def displaced (f : Field) : Writer → Option Entry :=
  match f.last with
  | some l => set f.names l.writer l.entry
  | none => f.names

/-- The field taken over by `w`: its own index from its name, or the next. -/
def taken (f : Field) (w : Writer) (n : Nat) : Field :=
  match f.names w with
  | some e => ⟨f.next, some ⟨w, ⟨e.index, n⟩, true⟩, displaced f⟩
  | none => ⟨f.next + 1, some ⟨w, ⟨f.next, n⟩, false⟩, displaced f⟩

/-- A fold by `w` that leaves its watermark at `n`. -/
def step (f : Field) (w : Writer) (n : Nat) : Field :=
  match f.last with
  | some l =>
    if l.writer = w then { f with last := some { l with entry := ⟨l.entry.index, n⟩ } }
    else taken f w n
  | none => taken f w n

/-- What that fold reads and writes of the names. The fold that starts a field reads none: no
name stands before the head does. -/
def cost (f : Field) (w : Writer) : Cost :=
  match f.last with
  | some l =>
    if l.writer = w then ⟨0, 0, 0⟩
    else ⟨1, (f.names w).isSome.toNat + l.filed.toNat, 1⟩
  | none => ⟨0, 0, 0⟩

/-- A writer's index: its name's where one stands, and otherwise the head's where it is the last. -/
def index (f : Field) (w : Writer) : Option Nat :=
  match f.names w with
  | some e => some e.index
  | none => match f.last with
    | some l => if l.writer = w then some l.entry.index else none
    | none => none

/-- A writer's watermark: the head's where it is the last, and otherwise its name's. -/
def watermark (f : Field) (w : Writer) : Option Nat :=
  match f.last with
  | some l => if l.writer = w then some l.entry.through else (f.names w).map (·.through)
  | none => (f.names w).map (·.through)

/-- The author an outside write is adopted under, which never becomes the last writer: its name is
filed as its index is given (`component/chunked/fold.ts`, `#index`). -/
def adopt (f : Field) (a : Writer) : Field :=
  match index f a with
  | some _ => f
  | none => { f with next := f.next + 1, names := set f.names a ⟨f.next, 0⟩ }

structure Wf (f : Field) : Prop where
  /-- The head says whether its writer's name stands. -/
  filed : ∀ l, f.last = some l → l.filed = (f.names l.writer).isSome
  /-- A standing name of the last writer holds the head's index. -/
  same : ∀ l e, f.last = some l → f.names l.writer = some e → e.index = l.entry.index
  below : ∀ w i, index f w = some i → i < f.next
  one : ∀ v w i, index f v = some i → index f w = some i → v = w

theorem wf_born (n : Nat) : Wf (born n) := by
  constructor <;> simp [born, index]

/-- **A name's index is never stale**: read alone, with no head, it is the writer's index. -/
theorem filed_index (f : Field) (w : Writer) (e : Entry) (h : f.names w = some e) :
    index f w = some e.index := by
  simp [index, h]

theorem index_last (f : Field) (wf : Wf f) (l : Last) (h : f.last = some l) :
    index f l.writer = some l.entry.index := by
  unfold index
  cases hn : f.names l.writer with
  | none => simp [h]
  | some e => simp [wf.same l e h hn]

theorem index_displaced (f : Field) (wf : Wf f) (v : Writer) :
    (displaced f v).map (·.index) = index f v := by
  unfold displaced
  cases h : f.last with
  | none => cases hn : f.names v <;> simp [index, h, hn]
  | some l =>
    by_cases e : v = l.writer
    · subst e
      simp [set, index_last f wf l h]
    · cases hn : f.names v <;> simp [set, e, index, h, hn, Ne.symm e]

theorem displaced_own (f : Field) (w : Writer) (hne : ∀ l, f.last = some l → l.writer ≠ w) :
    displaced f w = f.names w := by
  unfold displaced
  cases h : f.last with
  | none => rfl
  | some l => simp [set, Ne.symm (hne l h)]

theorem index_taken (f : Field) (wf : Wf f) (w : Writer) (n : Nat) (v : Writer)
    (hne : ∀ l, f.last = some l → l.writer ≠ w) :
    index (taken f w n) v = if v = w then some ((index f w).getD f.next) else index f v := by
  have own := displaced_own f w hne
  have iw : index f w = (f.names w).map (·.index) := by rw [← index_displaced f wf w, own]
  by_cases ev : v = w
  · subst ev
    rw [iw]
    cases hn : f.names v <;> simp [taken, index, own, hn]
  · have d := index_displaced f wf v
    rw [ite_eq_right ev, ← d]
    cases hn : f.names w <;> cases hd : displaced f v <;>
      simp [taken, index, hn, hd, Ne.symm ev]

/-- What a fold leaves of every writer's index: the taker's own is as it was or the next, and
every other's is as it was. -/
theorem index_step (f : Field) (wf : Wf f) (w : Writer) (n : Nat) (v : Writer) :
    index (step f w n) v =
      if v = w then some ((index f w).getD f.next) else index f v := by
  unfold step
  cases h : f.last with
  | none => exact index_taken f wf w n v (by simp [h])
  | some l =>
    by_cases e : l.writer = w
    · subst e
      have il := index_last f wf l h
      by_cases ev : v = l.writer
      · subst ev
        cases hn : f.names l.writer with
        | none => simp [index, hn, h]
        | some x => simp [index, hn]
      · cases hn : f.names v <;> simp [index, hn, h, ev, Ne.symm ev]
    · simpa [e] using index_taken f wf w n v (by simpa [h] using e)

/-- **An index is given once**: no fold moves an index a writer has. -/
theorem index_kept (f : Field) (wf : Wf f) (w v : Writer) (n i : Nat) (h : index f v = some i) :
    index (step f w n) v = some i := by
  rw [index_step f wf]
  split
  · next e => subst e; simp [h]
  · exact h

/-- A fold leaves its writer indexed. -/
theorem indexed (f : Field) (wf : Wf f) (w : Writer) (n : Nat) :
    (index (step f w n) w).isSome := by
  simp [index_step f wf]

theorem next_step (f : Field) (wf : Wf f) (w : Writer) (n : Nat) :
    (step f w n).next = if (index f w).isSome then f.next else f.next + 1 := by
  unfold step taken
  cases h : f.last with
  | none => cases hn : f.names w <;> simp [index, h, hn]
  | some l =>
    by_cases e : l.writer = w
    · subst e
      simp [index_last f wf l h]
    · cases hn : f.names w <;> simp [index, h, hn, e]

theorem wf_step (f : Field) (wf : Wf f) (w : Writer) (n : Nat) : Wf (step f w n) := by
  have own := displaced_own f w
  refine ⟨?_, ?_, ?_, ?_⟩
  · intro l hl
    unfold step taken at hl ⊢
    cases h : f.last with
    | none =>
      have o := own (by simp [h])
      cases hn : f.names w <;> simp only [h, hn, Option.some.injEq] at hl ⊢ <;> subst hl <;>
        simp [o, hn]
    | some x =>
      by_cases e : x.writer = w
      · simp only [h, e, ↓reduceIte, Option.some.injEq] at hl ⊢
        subst hl
        simpa [e] using wf.filed x h
      · have o := own (by simpa [h] using e)
        cases hn : f.names w <;> simp only [h, hn, e, ↓reduceIte, Option.some.injEq] at hl ⊢ <;>
          subst hl <;> simp [o, hn]
  · intro l x hl hx
    unfold step taken at hl hx
    cases h : f.last with
    | none =>
      have o := own (by simp [h])
      cases hn : f.names w <;> simp only [h, hn, Option.some.injEq] at hl hx <;> subst hl <;>
        simp [o, hn] at hx
      subst hx; rfl
    | some y =>
      by_cases e : y.writer = w
      · simp only [h, e, ↓reduceIte, Option.some.injEq] at hl hx
        subst hl
        exact wf.same y x h (by simpa [e] using hx)
      · have o := own (by simpa [h] using e)
        cases hn : f.names w <;> simp only [h, hn, e, ↓reduceIte, Option.some.injEq] at hl hx <;>
          subst hl <;> simp [o, hn] at hx
        subst hx; rfl
  · intro v i hi
    rw [index_step f wf] at hi
    rw [next_step f wf]
    split at hi
    · cases hw : index f w with
      | none => simp [hw] at hi ⊢; omega
      | some j =>
        have := wf.below w j hw
        simp [hw] at hi ⊢
        omega
    · have := wf.below v i hi
      split <;> omega
  · intro u v i hu hv
    rw [index_step f wf] at hu hv
    split at hu <;> split at hv
    · next a b => exact a.trans b.symm
    · next a b =>
      cases hw : index f w with
      | none =>
        have := wf.below v i hv
        simp [hw] at hu
        omega
      | some j =>
        simp [hw] at hu
        subst hu
        exact a.trans (wf.one w v j hw hv)
    · next a b =>
      cases hw : index f w with
      | none =>
        have := wf.below u i hu
        simp [hw] at hv
        omega
      | some j =>
        simp [hw] at hv
        subst hv
        exact (wf.one u w j hu hw).trans b.symm
    · exact wf.one u v i hu hv

/-- **No two writers share an index**, so an index a chunk spells names one writer. -/
theorem one_writer (f : Field) (wf : Wf f) (v w : Writer) (i : Nat) (hv : index f v = some i)
    (hw : index f w = some i) : v = w :=
  wf.one v w i hv hw

/-- An adopted author's index is the next, and no other writer's moves. -/
theorem index_adopt (f : Field) (a v : Writer) :
    index (adopt f a) v = if v = a then some ((index f a).getD f.next) else index f v := by
  unfold adopt
  cases h : index f a with
  | some i =>
    by_cases e : v = a
    · subst e; simp [h]
    · simp [e]
  | none =>
    by_cases e : v = a
    · subst e; simp [index, set]
    · simp [index, set, e]

theorem wf_adopt (f : Field) (wf : Wf f) (a : Writer) (h : ∀ l, f.last = some l → l.writer ≠ a) :
    Wf (adopt f a) := by
  cases hi : index f a with
  | some i => simpa [adopt, hi] using wf
  | none =>
    refine ⟨?_, ?_, ?_, ?_⟩
    · intro l hl
      simp only [adopt, hi] at hl ⊢
      simpa [set, h l hl] using wf.filed l hl
    · intro l e hl he
      simp only [adopt, hi] at hl he
      exact wf.same l e hl (by simpa [set, h l hl] using he)
    · intro v i hv
      rw [index_adopt] at hv
      simp only [adopt, hi]
      split at hv
      · simp [hi] at hv; omega
      · have := wf.below v i hv; omega
    · intro u v i hu hv
      rw [index_adopt] at hu hv
      split at hu <;> split at hv
      · next a b => exact a.trans b.symm
      · have := wf.below v i hv; simp [hi] at hu; omega
      · have := wf.below u i hu; simp [hi] at hv; omega
      · exact wf.one u v i hu hv

/-! ## The watermark -/

/-- A fold sets its writer's watermark. -/
theorem watermark_own (f : Field) (w : Writer) (n : Nat) : watermark (step f w n) w = some n := by
  unfold step taken
  cases h : f.last with
  | none => cases hn : f.names w <;> simp [watermark]
  | some l =>
    by_cases e : l.writer = w
    · simp [watermark, e]
    · cases hn : f.names w <;> simp [watermark, e]

/-- A fold leaves every other writer's watermark as it was. -/
theorem watermark_kept (f : Field) (w v : Writer) (n : Nat) (hv : v ≠ w) :
    watermark (step f w n) v = watermark f v := by
  have hd : (displaced f v).map (·.through) = watermark f v := by
    unfold displaced watermark
    cases h : f.last with
    | none => rfl
    | some l =>
      by_cases e : v = l.writer
      · subst e; simp [set]
      · simp [set, e, Ne.symm e]
  unfold step taken
  cases h : f.last with
  | none => cases hn : f.names w <;> simpa [watermark, Ne.symm hv] using hd
  | some l =>
    by_cases e : l.writer = w
    · subst e; simp [watermark, h, Ne.symm hv]
    · cases hn : f.names w <;> simpa [watermark, e, Ne.symm hv] using hd

/-! ## Costs and conflicts -/

/-- The last writer's fold touches no name. -/
theorem steady (f : Field) (l : Last) (h : f.last = some l) : cost f l.writer = ⟨0, 0, 0⟩ := by
  simp [cost, h]

/-- Any fold touches at most one range, two documents and one write of the names. -/
theorem takeover (f : Field) (w : Writer) :
    (cost f w).ranges ≤ 1 ∧ (cost f w).reads ≤ 2 ∧ (cost f w).writes ≤ 1 := by
  unfold cost
  cases h : f.last with
  | none => simp
  | some l =>
    by_cases e : l.writer = w
    · simp [e]
    · have := Bool.toNat_le l.filed
      cases f.names w <;> simp [e] <;> omega

/-- **A name is written only by a fold that takes the field from its writer**, which writes the
head as well. So a push that reads its own name reads no document whose write it would not have
met at the head. -/
theorem name_taken (f : Field) (w v : Writer) (n : Nat) (h : (step f w n).names v ≠ f.names v) :
    v ≠ w ∧ f.last.map (·.writer) = some v ∧ (step f w n).last.map (·.writer) = some w := by
  unfold step taken at h ⊢
  cases hl : f.last with
  | none => cases hn : f.names w <;> simp [hl, hn, displaced] at h
  | some l =>
    by_cases e : l.writer = w
    · simp [hl, e] at h
    · by_cases ev : v = l.writer
      · subst ev
        cases hn : f.names w <;> simp [e]
      · cases hn : f.names w <;> simp [hl, hn, e, displaced, set, ev] at h

/-! ## Histories -/

/-- A field run through folds, each a writer and its counter: each writer's index after its own
fold, and the fold's cost of the names. -/
def history (f : Field) : List (Writer × Nat) → List (Option Nat × Cost)
  | [] => []
  | (w, n) :: rest => (index (step f w n) w, cost f w) :: history (step f w n) rest

/-- **A1, B1, A2** (review of the law, E5), A2 authored before A learned its index: A returns under
index 5, the one it was given, read from the name B's fold filed. The third takeover meets both
names filed. -/
theorem returns :
    history (born 5) [(1, 1), (1, 2), (2, 1), (1, 3), (2, 2), (1, 4)] =
      [(some 5, ⟨0, 0, 0⟩), (some 5, ⟨0, 0, 0⟩), (some 6, ⟨1, 0, 1⟩), (some 5, ⟨1, 1, 1⟩),
        (some 6, ⟨1, 2, 1⟩), (some 5, ⟨1, 2, 1⟩)] := by
  decide

/-- The law's own port, read literally: a taker reads no name of its own, so one the head does not
hold takes the next index. -/
def unread (f : Field) (w : Writer) (n : Nat) : Field :=
  match f.last with
  | some l =>
    if l.writer = w then { f with last := some { l with entry := ⟨l.entry.index, n⟩ } }
    else ⟨f.next + 1, some ⟨w, ⟨f.next, n⟩, false⟩, displaced f⟩
  | none => ⟨f.next + 1, some ⟨w, ⟨f.next, n⟩, false⟩, displaced f⟩

/-- **Without that read a returning writer has two indexes**: A's characters stand in the chunks
under 5, and its next are given 7. -/
theorem unread_splits :
    let one := unread (born 5) 1 1
    let back := unread (unread one 2 1) 1 2
    one.last.map (·.entry.index) = some 5 ∧ back.last.map (·.entry.index) = some 7 := by
  decide

/-- The names a head of the latest `k` writers costs, counted and not proved: it reads its own name
where it is not one of them, and files the longest unused where they are more than `k`. `held` is
the head's writers, the latest first, and `filed` the writers a name stands for. -/
def latest (k : Nat) : List Writer → List Writer → List Writer → List Cost
  | _, _, [] => []
  | held, filed, w :: rest =>
    let others := held.filter (· ≠ w)
    let known := held.contains w
    let out := if others.length < k then [] else others.drop (k - 1)
    let read := if known || held.isEmpty then 0 else 1
    ⟨read, (if known then 0 else (filed.contains w).toNat) + (out.filter filed.contains).length,
        out.length⟩ ::
      latest k (w :: others.take (k - 1)) (filed ++ out) rest

/-- **Two or three people taking turns**, the seventh fold on, each fold's ranges, documents read
and writes of the names, by how many writers the head holds. -/
theorem turns :
    (latest 1 [] [] [1, 2, 1, 2, 1, 2, 1, 2]).drop 6 = [⟨1, 2, 1⟩, ⟨1, 2, 1⟩] ∧
      (latest 2 [] [] [1, 2, 1, 2, 1, 2, 1, 2]).drop 6 = [⟨0, 0, 0⟩, ⟨0, 0, 0⟩] ∧
      (latest 2 [] [] [1, 2, 3, 1, 2, 3, 1, 2]).drop 6 = [⟨1, 2, 1⟩, ⟨1, 2, 1⟩] := by
  decide

/-- One writer held is the design above. -/
theorem latest_one :
    latest 1 [] [] [1, 1, 2, 1, 2, 1] =
      (history (born 5) [(1, 1), (1, 2), (2, 1), (1, 3), (2, 2), (1, 4)]).map (·.2) := by
  decide

end Embedded.Indexes
