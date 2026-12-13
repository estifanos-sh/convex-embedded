import Spec.storage.lifecycle.Stepped
import Spec.storage.lifecycle.Owed

/-! `docs/spec/storage/lifecycle.yaml, Stepped, Owed`. A trace follows one input.
Nested reads contribute faults to the enclosing attempt. Only the outer exit
consumes the budget. Commit is the last fallible act. -/

namespace Embedded.Stepped
open Spec.storage.lifecycle
open Spec.storage.lifecycle.Stepped (State Input Step)

theorem sticky (h : Step .Unread i t) :
    (t = .Unread ∨ i = .Fail) ∧ i ≠ .Commit := by
  cases h <;> simp

def exit (s : State) (work : Input) : Input :=
  if s = .Unread then .Fail else work

theorem exit_error (s : State) (work : Input) :
    exit s work = .Fail ↔ s = .Unread ∨ work = .Fail := by
  cases s <;> simp [exit]

theorem retained (h : Owed.Step .Again i t) : t = .Again ∧ i = .Skip := by
  cases h <;> simp

inductive Outcome where
  | live (owed : Owed.State) (latch : State)
  | landed
  | dropped
  | ended

inductive Trace : Outcome → Nat → Nat → Prop where
  | fresh : Trace (.live .Fresh .Idle) 0 0
  | skip : Trace (.live o .Idle) f w → Owed.Step o .Skip p → Trace (.live p .Idle) f w
  | drop : Trace (.live o .Idle) f w → Trace .dropped f w
  | read : Trace (.live o s) f w → Step s i t → t ≠ .Idle → Trace (.live o t) f w
  | retry : Trace (.live o s) f w → Step s .Fail .Idle → Owed.Step o .Retry p →
      Trace (.live p .Idle) (f+1) w
  | stop : Trace (.live o s) f w → Step s .Fail .Idle → Trace .ended (f+1) w
  | done : Trace (.live o s) f w → Step s .Return .Idle → Trace .landed f w
  | commit : Trace (.live o s) f w → Step s .Commit .Idle → Trace .landed f (w+1)

def budget : Outcome → Nat
  | .live .Fresh _ => 2
  | .live .Again _ => 1
  | _ => 0

theorem bounded (h : Trace t f w) :
    f + budget t ≤ 2 ∧ (f = 2 → t = .ended) ∧ w ≤ 1 ∧ (w = 1 → t = .landed) := by
  induction h with
  | fresh => simp [budget]
  | skip _ move ih | retry _ _ move ih => cases move <;> simp_all [budget] <;> omega
  | _ => cases ‹Owed.State› <;> simp_all [budget] <;> omega

theorem twice_ends (h : Trace t f w) : f ≤ 2 ∧ (f = 2 → t = .ended) := by
  have b := bounded h
  exact ⟨by omega, b.2.1⟩

theorem lands_once (h : Trace t f w) : w ≤ 1 := (bounded h).2.2.1

end Embedded.Stepped
