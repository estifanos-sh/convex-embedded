/-!
# A session not yet attached reads the store from the first failed attempt of its socket

The replication ladder derives a watch's reach from the host's network report, whether the session
is attached, whether its link is renewing (sync/driver.yaml, Dial), whether its socket holds now, and
the failed attempts in a row since it last held (docs/spec/runtime/dispatch.yaml, Reach). A watch
reads the deployment's copy while reach is online and the store otherwise.

`twice` is the ladder before this rule: a session not yet attached stays reachable until its second
failed attempt in a row, the count Convex's status reports an error at, so its first answer waits
on the reconnect clock (`twice_waits`). `once` is the rule: a session not yet attached holds no live
answer to keep, so the first failed attempt of its socket, its link not renewing, the event that
says the deployment is out of reach, releases the store (`once_releases`), as an attached session
whose link is not renewing is released at its socket's loss under both (`attached_alike`). Under
both, a renewing link reads the copy whatever has failed (`renewing_copy`), as a renewal is no
failed attempt; a session not yet attached that nothing has said is out of reach reads the copy
(`unsaid_copy`); and a host that reports the network down reads the store at once (`down_store`).

The model leaves out the status, which counts failures as Convex does under both rules, a client
that could not start, which moves a fault rather than its socket's count, a pull diagnostic and a
terminal failure, which fail every watch alike.
-/

namespace Embedded.Unattached

structure Link where
  /-- The host reports the network up. -/
  up : Bool
  /-- The current session is attached. -/
  attached : Bool
  /-- The link is renewing its token (sync/driver.yaml, Dial). -/
  renewing : Bool
  /-- Its socket holds now. -/
  holds : Bool
  /-- Failed attempts of its socket in a row since it last held. -/
  failed : Nat
  deriving DecidableEq, Repr

inductive Rule where
  | twice
  | once
  deriving DecidableEq, Repr

/-- Whether a watch reads the store. -/
def store : Rule → Link → Bool
  | _, ⟨false, _, _, _, _⟩ => true
  | _, ⟨true, _, _, true, _⟩ => false
  | _, ⟨true, _, true, false, _⟩ => false
  | _, ⟨true, true, false, false, _⟩ => true
  | .twice, ⟨true, false, false, false, failed⟩ => decide (2 ≤ failed)
  | .once, ⟨true, false, false, false, failed⟩ => decide (1 ≤ failed)

theorem twice_waits : store .twice ⟨true, false, false, false, 1⟩ = false := rfl

theorem once_releases (l : Link) (hu : l.up = true) (hr : l.renewing = false)
    (hh : l.holds = false) (hf : 1 ≤ l.failed) : store .once l = true := by
  rcases l with ⟨up, attached, renewing, holds, failed⟩
  subst hu hr hh
  cases attached <;> simp_all [store]

theorem attached_alike (r : Rule) (failed : Nat) :
    store r ⟨true, true, false, false, failed⟩ = true := by
  cases r <;> rfl

theorem renewing_copy (r : Rule) (attached holds : Bool) (failed : Nat) :
    store r ⟨true, attached, true, holds, failed⟩ = false := by
  cases r <;> cases attached <;> cases holds <;> rfl

theorem unsaid_copy (r : Rule) : store r ⟨true, false, false, false, 0⟩ = false := by
  cases r <;> rfl

theorem down_store (r : Rule) (attached renewing holds : Bool) (failed : Nat) :
    store r ⟨false, attached, renewing, holds, failed⟩ = true := by
  cases r <;> rfl

end Embedded.Unattached
