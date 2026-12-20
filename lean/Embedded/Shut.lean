import Spec.storage.lifecycle.Shut

/-!
# An open after a clean close rewrites nothing

The model of `docs/spec/storage/lifecycle.yaml, Shut` over `docs/spec/storage/outbox.md,
Rewritten`: the current file of calls' frames as the platform's cache holds them, each on disk,
written and waiting for a sync (`dirty`), or `lost`, marked written by a sync that failed though
no disk holds it, which no later sync writes and only a rewrite makes dirty again. The header is
the machine's state as the cache holds it (`head`), where it lies, and the one the disk holds
(`was`).

A trace steps the file: a write appends a dirty frame once the header the disk holds is open; the
first write after an open that read it closed writes it open first (`flip`), which the order
before the write makes durable; a sync makes every dirty byte durable, or fails, losing them and
ending the instance; a close, once its last sync landed, writes the header closed at the file's
length; an open reopens the file the cache holds, rewriting every frame unless the header reads
closed at the file's length; a power cut keeps what the disk holds.

`shut_safe` is the ask: whenever the header reads closed, at any length, every frame is on disk
and the file is that long, so an open that skips the rewrite leaves no byte resting on a sync
that failed, and its length check always holds (`length_holds`).
-/

namespace Embedded.Shut
open Spec.storage.lifecycle.Shut (State Step)

inductive Lies where
  | disk
  | dirty
  | lost
  deriving DecidableEq

structure File where
  frames : List Lies
  head : State
  lies : Lies
  was : State
  live : Bool

/-- What a failed sync leaves of a dirty byte. -/
def Lies.fail : Lies → Lies
  | .dirty => .lost
  | l => l

/-- What a sync that landed leaves. -/
def Lies.land : Lies → Lies
  | .dirty => .disk
  | l => l

/-- What a rewrite leaves: a frame on disk is written again as it lay, which a power cut keeps
whichever way it tears, and one a failed sync lost is dirty again. -/
def Lies.again : Lies → Lies
  | .lost => .dirty
  | l => l

/-- Whether an open skips the rewrite: the header reads closed at the file's length. -/
def skips (f : File) : Bool :=
  match f.head with
  | .Closed n => decide (n = f.frames.length)
  | .Open => false

inductive Op : File → File → Prop where
  | write {f : File} : f.live → f.head = .Open → f.lies = .disk →
      Op f { f with frames := f.frames ++ [.dirty] }
  | flip {f : File} {n : Nat} : f.live → f.head = .Closed n → Step (.Closed n) .Write .Open →
      Op f { f with head := .Open, lies := .dirty }
  | sync {f : File} : f.live →
      Op f { f with
        frames := f.frames.map Lies.land
        lies := f.lies.land
        was := if f.lies = .dirty then f.head else f.was }
  | fail {f : File} : f.live →
      Op f { f with frames := f.frames.map Lies.fail, lies := f.lies.fail, live := false }
  | close {f : File} : f.live → (∀ l ∈ f.frames, l = .disk) → f.lies = .disk →
      Step f.head .Close (.Closed f.frames.length) →
      Op f { f with head := .Closed f.frames.length, lies := .dirty }
  | stop {f : File} : Op f { f with live := false }
  | reopen {f : File} : f.live = false →
      Op f (if skips f then { f with live := true }
        else { f with frames := f.frames.map Lies.again, live := true })
  | cut {f : File} (keep : Bool) :
      Op f { frames := f.frames.filter (· = .disk)
             head := (if keep then f.head else f.was)
             lies := .disk
             was := (if keep then f.head else f.was)
             live := false }

inductive Reach : File → Prop where
  | init : Reach ⟨[], .Open, .disk, .Open, true⟩
  | op {f g : File} : Reach f → Op f g → Reach g

/-- A closed header, in the cache or on disk, stands over frames all on disk, as many as it
names; a header that lies on disk is the disk's. -/
def Inv (f : File) : Prop :=
  (∀ n, f.head = .Closed n → (∀ l ∈ f.frames, l = .disk) ∧ n = f.frames.length) ∧
  (∀ n, f.was = .Closed n → (∀ l ∈ f.frames, l = .disk) ∧ n = f.frames.length) ∧
  (f.lies = .disk → f.was = f.head)

theorem map_disk {g : Lies → Lies} (hg : g .disk = .disk) {xs : List Lies}
    (h : ∀ l ∈ xs, l = .disk) : xs.map g = xs := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    have hx := h x (by simp)
    subst hx
    simp [hg, ih (fun l m => h l (List.mem_cons_of_mem _ m))]

theorem op_inv {f g : File} (i : Inv f) (o : Op f g) : Inv g := by
  obtain ⟨hd, wd, ld⟩ := i
  cases o with
  | write _ ho hl =>
    have hw := ld hl
    refine ⟨fun n e => by simp [ho] at e, fun n e => by simp [hw, ho] at e, fun _ => hw⟩
  | flip _ hc _ =>
    refine ⟨fun n e => by simp at e, fun n e => wd n e, fun e => by simp at e⟩
  | sync _ =>
    refine ⟨fun n e => ?_, fun n e => ?_, fun e => ?_⟩
    · have ⟨a, b⟩ := hd n e
      exact ⟨by rw [map_disk rfl a]; exact a, by simp [b]⟩
    · by_cases dl : f.lies = .dirty
      · simp only [dl, ite_true] at e
        have ⟨a, b⟩ := hd n e
        exact ⟨by rw [map_disk rfl a]; exact a, by simp [b]⟩
      · simp only [dl, ite_false] at e
        have ⟨a, b⟩ := wd n e
        exact ⟨by rw [map_disk rfl a]; exact a, by simp [b]⟩
    · cases h : f.lies <;> simp [Lies.land, h] at e ⊢
      exact ld h
  | fail _ =>
    refine ⟨fun n e => ?_, fun n e => ?_, fun e => ?_⟩
    · have ⟨a, b⟩ := hd n e
      exact ⟨by rw [map_disk rfl a]; exact a, by simp [b]⟩
    · have ⟨a, b⟩ := wd n e
      exact ⟨by rw [map_disk rfl a]; exact a, by simp [b]⟩
    · cases h : f.lies <;> simp [Lies.fail, h] at e
      exact ld h
  | close _ all hl _ =>
    refine ⟨fun n e => ?_, fun n e => wd n e, fun e => by simp at e⟩
    simp at e; subst e; exact ⟨all, rfl⟩
  | stop => exact ⟨hd, wd, ld⟩
  | reopen _ =>
    by_cases s : skips f
    · simp only [s, ite_true]; exact ⟨hd, wd, ld⟩
    · simp only [s, Bool.false_eq_true, ite_false]
      refine ⟨fun n e => ?_, fun n e => ?_, ld⟩
      · have e' : f.head = .Closed n := e
        have ⟨a, b⟩ := hd n e'
        simp [skips, e', b] at s
      · have ⟨a, b⟩ := wd n e
        exact ⟨by rw [map_disk rfl a]; exact a, by simp [b]⟩
  | cut keep =>
    have all : ∀ l ∈ f.frames.filter (· = .disk), l = .disk := by
      intro l m; simpa using (List.mem_filter.mp m).2
    have same : ∀ n, (∀ l ∈ f.frames, l = .disk) → n = f.frames.length →
        n = (f.frames.filter (· = .disk)).length := by
      intro n a b
      rw [List.filter_eq_self.mpr (by simpa using a)]; exact b
    refine ⟨fun n e => ⟨all, ?_⟩, fun n e => ⟨all, ?_⟩, fun _ => rfl⟩ <;>
    · cases keep
      · have ⟨a, b⟩ := wd n (by simpa using e); exact same n a b
      · have ⟨a, b⟩ := hd n (by simpa using e); exact same n a b

theorem reach_inv {f : File} (r : Reach f) : Inv f := by
  induction r with
  | init => exact ⟨fun n e => by simp at e, fun n e => by simp at e, fun _ => rfl⟩
  | op _ o ih => exact op_inv ih o

/-- Whenever the header reads closed, every frame is on disk: an open that skips the rewrite
leaves no byte resting on a sync that failed. -/
theorem shut_safe {f : File} (r : Reach f) {n : Nat} (h : f.head = .Closed n) :
    ∀ l ∈ f.frames, l = .disk :=
  ((reach_inv r).1 n h).1

/-- And the file is as long as the header says, so the open's length check never refuses one the
trace reaches. -/
theorem length_holds {f : File} (r : Reach f) {n : Nat} (h : f.head = .Closed n) :
    skips f = true := by
  simp [skips, h, ((reach_inv r).1 n h).2]

/-- A failed sync leaves no closed header over a lost byte: the open after it rewrites. -/
theorem lost_rewrites {f : File} (r : Reach f) (l : .lost ∈ f.frames) : skips f = false := by
  cases e : f.head with
  | Open => simp [skips, e]
  | Closed n => exact absurd (shut_safe r e .lost l) (by simp)

/-- The skip is reached: a write, its sync, a close and its sync, then an open, rewrites
nothing. -/
theorem clean_skips : ∃ f, Reach f ∧ f.frames = [.disk] ∧ skips f = true ∧ f.live = true := by
  let a : File := ⟨[], .Open, .disk, .Open, true⟩
  have r1 : Reach { a with frames := [.dirty] } := .op .init (.write rfl rfl rfl)
  have r2 := Reach.op r1 (.sync rfl)
  have r3 := Reach.op r2 (.close rfl (by simp [Lies.land]) rfl .Open_Close_Closed)
  have r4 := Reach.op r3 (.sync rfl)
  have r5 := Reach.op r4 .stop
  have r6 := Reach.op r5 (.reopen rfl)
  refine ⟨_, r6, ?_, ?_, ?_⟩ <;> simp [skips, Lies.land]

end Embedded.Shut
