/-!
# RoomHome: what a device tells a room's members of a row it moves

docs/spec/sync/peers.yaml, Projected and Departed. A device frames a write of a row only in the
row's home: the room of the deployment's copy, or, for a row the deployment has no copy of, the
room its own insert named. A move tells the home that the row left and tells no other room; from
then on the device tells no room of the row until the deployment answers where it stands.
-/

namespace Embedded.RoomHome

/-- What a device holds of a row: the room of the deployment's copy, the room its insert named, the
room its own writes last put it in, and whether it told the home that the row left. -/
structure Row where
  copy : Option Nat
  born : Option Nat
  here : Nat
  left : Bool

abbrev Device := Nat → Row

def home (r : Row) : Option Nat := r.copy.orElse fun _ => r.born

inductive Step where
  | insert (row room : Nat)
  | write (row : Nat)
  | move (row room : Nat)
  | answer (row room : Nat)

def Step.row : Step → Nat
  | .insert r _ | .write r | .move r _ | .answer r _ => r

/-- One frame's word of a row: its written fields, or that it left. -/
inductive Word where
  | fields
  | departs

structure Told where
  row : Nat
  room : Nat
  word : Word

def put (d : Device) (r : Nat) (x : Row) : Device := fun k => if k = r then x else d k

/-- The frames of one write of `r`: in its home, unless the home was told that it left. -/
def tell (d : Device) (r : Nat) (w : Word) : List Told :=
  if (d r).left then [] else ((home (d r)).map fun a => ⟨r, a, w⟩).toList

def step (d : Device) : Step → Device × List Told
  | .insert r a => (put d r ⟨none, some a, a, false⟩, [⟨r, a, .fields⟩])
  | .write r => (d, tell d r .fields)
  | .move r b =>
    if (d r).here = b then (d, tell d r .fields)
    else (put d r { d r with here := b, left := true }, tell d r .departs)
  | .answer r a => (put d r ⟨some a, none, a, false⟩, [])

def run (d : Device) : List Step → Device × List Told
  | [] => (d, [])
  | s :: ss => ((run (step d s).1 ss).1, (step d s).2 ++ (run (step d s).1 ss).2)

theorem tell_home {d : Device} {r : Nat} {w : Word} {t : Told} (h : t ∈ tell d r w) :
    home (d t.row) = some t.room := by
  unfold tell at h
  split at h
  · cases h
  · cases e : home (d r) with
    | none => simp [e] at h
    | some a => simp [e] at h; subst h; exact e

/-- No frame tells a room of a row the deployment did not put there: each names the room of the
deployment's copy or, where it has none, of the device's own insert. -/
theorem told_home (d : Device) (s : Step) {t : Told} (h : t ∈ (step d s).2) :
    home ((step d s).1 t.row) = some t.room := by
  cases s with
  | insert r a => simp [step] at h; subst h; simp [step, put, home]
  | write r => exact tell_home h
  | move r b =>
    by_cases e : (d r).here = b
    · simp only [step, e, ite_true] at h ⊢; exact tell_home h
    · simp only [step, e, ite_false] at h ⊢
      have k := tell_home h
      unfold put
      split
      · rename_i q; rw [q] at k; simpa [home] using k
      · exact k
  | answer r a => simp [step] at h

/-- Once a move told its home that the row left, no later write or move of it, on to another room
or back, tells any room of it until an insert or an answer of the deployment. -/
theorem left_silent (r : Nat) (ss : List Step) (d : Device) (h : (d r).left = true)
    (hs : ∀ s ∈ ss, s.row = r → (∃ q, s = .write q) ∨ ∃ q b, s = .move q b) :
    ∀ t ∈ (run d ss).2, t.row ≠ r := by
  induction ss generalizing d with
  | nil => intro t ht; cases ht
  | cons s ss ih =>
    intro t ht
    have keep : ((step d s).1 r).left = true := by
      by_cases e : s.row = r
      · rcases hs s (.head _) e with ⟨q, rfl⟩ | ⟨q, b, rfl⟩
        · exact h
        · simp only [step]; split
          · exact h
          · simp only [put]; split
            · rfl
            · exact h
      · cases s <;> simp only [Step.row] at e <;> simp only [step]
        · simp [put, Ne.symm e, h]
        · exact h
        · split
          · exact h
          · simp [put, Ne.symm e, h]
        · simp [put, Ne.symm e, h]
    rcases List.mem_append.mp ht with ht | ht
    · intro e
      by_cases k : s.row = r
      · rcases hs s (.head _) k with ⟨q, rfl⟩ | ⟨q, b, rfl⟩
        · simp only [Step.row] at k; subst k; simp [step, tell, h] at ht
        · simp only [Step.row] at k; subst k
          simp only [step] at ht
          split at ht <;> simp [tell, h] at ht
      · cases s with
        | insert q a => simp [step] at ht; subst ht; exact k e
        | write q => exact k (by simp only [Step.row]; exact (tell_row ht).symm.trans e)
        | move q b =>
          simp only [step] at ht
          split at ht <;> exact k (by simp only [Step.row]; exact (tell_row ht).symm.trans e)
        | answer q a => simp [step] at ht
    · exact ih _ keep (fun s m => hs s (.tail _ m)) t ht
where
  tell_row {d : Device} {q : Nat} {w : Word} {t : Told} (h : t ∈ tell d q w) : t.row = q := by
    unfold tell at h
    split at h
    · cases h
    · cases e : home (d q) with
      | none => simp [e] at h
      | some a => simp [e] at h; subst h; rfl

end Embedded.RoomHome
