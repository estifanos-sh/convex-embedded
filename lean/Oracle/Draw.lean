/-!
# A seeded draw

A linear congruential draw, so a seed names one trace on every host and in every domain.
-/

namespace Oracle

def liftExcept {α : Type} (x : Except String α) : ExceptT String IO α := ExceptT.mk (pure x)

structure Draw where
  s : Nat

def Draw.next (d : Draw) (k : Nat) : Draw × Nat :=
  let s := (d.s * 6364136223846793005 + 1442695040888963407) % 18446744073709551616
  (⟨s⟩, (s / 65536) % (max k 1))

/-- `xs` in an order the draw picks. -/
def Draw.shuffle (d : Draw) (xs : List Nat) : Draw × List Nat := Id.run do
  let mut d := d
  let mut left := xs
  let mut out := #[]
  for _ in xs do
    let (d', i) := d.next left.length
    d := d'
    out := out.push (left.getD i 0)
    left := left.eraseIdx i
  return (d, out.toList)

end Oracle
