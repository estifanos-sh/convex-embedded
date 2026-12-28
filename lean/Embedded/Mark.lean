/-! docs/spec/storage/outbox.md, Rewritten -/

namespace Embedded.Mark

inductive Lies where
  | disk
  | dirty
  | lost
  deriving DecidableEq

structure File where
  frames : List Lies
  top : Nat
  synced : Nat
  live : Bool

def Lies.fail : Lies → Lies
  | .dirty => .lost
  | l => l

def Lies.land : Lies → Lies
  | .dirty => .disk
  | l => l

def Lies.again : Lies → Lies
  | .lost => .dirty
  | l => l

def rewritten (f : File) : List Lies :=
  f.frames.take f.top ++ (f.frames.drop f.top).map Lies.again

def opened (f : File) : File :=
  { f with
    frames := (rewritten f).map Lies.land
    synced := ((rewritten f).map Lies.land).length
    live := true }

inductive Op : File → File → Prop where
  | write {f : File} : f.live → Op f { f with frames := f.frames ++ [.dirty], top := f.synced }
  | sync {f : File} : f.live →
      Op f { f with frames := f.frames.map Lies.land, synced := f.frames.length }
  | fail {f : File} : f.live → Op f { f with frames := f.frames.map Lies.fail, live := false }
  | stop {f : File} : Op f { f with live := false }
  | reopen {f : File} : f.live = false → Op f (opened f)
  | unopened {f : File} : f.live = false →
      Op f { f with frames := (rewritten f).map Lies.fail }
  | cut {f : File} (k : Nat) : k ≤ f.top →
      Op f { frames := f.frames.takeWhile (· = .disk), top := k, synced := 0, live := false }

inductive Reach : File → Prop where
  | init : Reach ⟨[], 0, 0, true⟩
  | op {f g : File} : Reach f → Op f g → Reach g

def Inv (f : File) : Prop :=
  (∀ l ∈ f.frames.take f.top, l = .disk) ∧
  (f.live → (∀ l ∈ f.frames, l ≠ .lost) ∧ (∀ l ∈ f.frames.take f.synced, l = .disk) ∧
    f.synced ≤ f.frames.length)

theorem map_disk {g : Lies → Lies} (hg : g .disk = .disk) {xs : List Lies}
    (h : ∀ l ∈ xs, l = .disk) : ∀ l ∈ xs.map g, l = .disk := by
  intro l m
  obtain ⟨x, hx, rfl⟩ := List.mem_map.mp m
  rw [h x hx]; exact hg

theorem head_kept (f : File) : ∀ l ∈ (rewritten f).take f.top, l ∈ f.frames.take f.top := by
  intro l m
  unfold rewritten at m
  by_cases h : f.top ≤ f.frames.length
  · rwa [List.take_left' (by simp [h])] at m
  · rw [List.drop_eq_nil_of_le (by omega), List.map_nil, List.append_nil] at m
    exact List.mem_of_mem_take m

theorem opened_disk {f : File} (i : ∀ l ∈ f.frames.take f.top, l = .disk) :
    ∀ l ∈ (opened f).frames, l = .disk := by
  intro l m
  obtain ⟨x, hx, rfl⟩ := List.mem_map.mp m
  rcases List.mem_append.mp hx with hx | hx
  · rw [i x hx]; rfl
  · obtain ⟨y, _, rfl⟩ := List.mem_map.mp hx
    cases y <;> rfl

theorem op_inv {f g : File} (i : Inv f) (o : Op f g) : Inv g := by
  obtain ⟨head, held⟩ := i
  cases o with
  | write live =>
    have ⟨unlost, whole, long⟩ := held live
    have same : (f.frames ++ [Lies.dirty]).take f.synced = f.frames.take f.synced :=
      List.take_append_of_le_length long
    refine ⟨by simpa only [same] using whole, fun _ => ⟨?_, by simpa only [same] using whole, ?_⟩⟩
    · intro l m
      rcases List.mem_append.mp m with m | m
      · exact unlost l m
      · simp at m; simp [m]
    · simp; omega
  | sync live =>
    have ⟨unlost, _, _⟩ := held live
    have all : ∀ l ∈ f.frames.map Lies.land, l = .disk := by
      intro l m
      obtain ⟨x, hx, rfl⟩ := List.mem_map.mp m
      cases x with
      | disk => rfl
      | dirty => rfl
      | lost => exact absurd rfl (unlost _ hx)
    refine ⟨fun l m => all l (List.mem_of_mem_take m), fun _ => ⟨?_, ?_, by simp⟩⟩
    · intro l m; simp [all l m]
    · exact fun l m => all l (List.mem_of_mem_take m)
  | fail _ =>
    refine ⟨?_, fun e => by simp at e⟩
    simpa only [List.map_take] using map_disk (g := Lies.fail) rfl head
  | stop => exact ⟨head, fun e => by simp at e⟩
  | reopen _ =>
    have all := opened_disk head
    refine ⟨fun l m => all l (List.mem_of_mem_take m), fun _ => ⟨?_, ?_, Nat.le_refl _⟩⟩
    · intro l m; simp [all l m]
    · exact fun l m => all l (List.mem_of_mem_take m)
  | unopened dead =>
    refine ⟨?_, fun e => by simp [dead] at e⟩
    simpa only [List.map_take] using
      map_disk (g := Lies.fail) rfl (fun l m => head l (head_kept f l m))
  | cut k _ =>
    refine ⟨fun l m => ?_, fun e => by simp at e⟩
    have := List.all_takeWhile (p := (· = Lies.disk)) (l := f.frames)
    simpa using List.all_eq_true.mp this l (List.mem_of_mem_take m)

theorem reach_inv {f : File} (r : Reach f) : Inv f := by
  induction r with
  | init => exact ⟨by simp, fun _ => ⟨by simp, by simp, Nat.le_refl _⟩⟩
  | op _ o ih => exact op_inv ih o

theorem mark_safe {f : File} (r : Reach f) : ∀ l ∈ f.frames.take f.top, l = .disk :=
  (reach_inv r).1

theorem open_whole {f : File} (r : Reach f) : ∀ l ∈ (opened f).frames, l = .disk :=
  opened_disk (mark_safe r)

theorem lost_rewritten {f : File} (r : Reach f) {i : Nat} (h : f.frames[i]? = some .lost) :
    f.top ≤ i := by
  refine Nat.le_of_not_lt fun below => ?_
  have held : (f.frames.take f.top)[i]? = some .lost := by
    rw [List.getElem?_take_of_lt below]; exact h
  exact absurd (mark_safe r _ (List.mem_of_getElem? held)) (by decide)

theorem one_of_three :
    ∃ f, Reach f ∧ f.live = false ∧ f.frames = [.disk, .disk, .lost] ∧
      (f.frames.drop f.top).length = 1 ∧ (opened f).frames = [.disk, .disk, .disk] := by
  have r1 := Reach.op .init (.write rfl)
  have r2 := Reach.op r1 (.sync rfl)
  have r3 := Reach.op r2 (.write rfl)
  have r4 := Reach.op r3 (.sync rfl)
  have r5 := Reach.op r4 (.write rfl)
  have r6 := Reach.op r5 (.fail rfl)
  exact ⟨_, r6, rfl, rfl, rfl, rfl⟩

end Embedded.Mark
