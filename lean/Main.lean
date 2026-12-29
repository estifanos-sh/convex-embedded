import Oracle.Cells
import Oracle.Outcome
import Oracle.Register
import Oracle.Staged
import Oracle.Standing
import Oracle.Tokens

/-!
# `lake exe oracle`: the models as oracles

`oracle <domain> gen <seed> <n>` prints a trace the seed names, `oracle <domain> check <trace>`
the canonical JSON lines (keys sorted) the domain's model gives for one; a port prints the same
lines for the same trace. The domains are `register` (`Oracle/Register.lean`), `outcome`
(`Oracle/Outcome.lean`), `standing` (`Oracle/Standing.lean`) and `staged` (`Oracle/Staged.lean`). `oracle tokens serve` is the token model
(`Oracle/Tokens.lean`), a whole-system oracle's reads streamed to it one command a line.
`oracle cells sweep` compares a view stood cell by cell with the whole fold (`Oracle/Cells.lean`).
-/

open Lean

def usage : String :=
  "usage: oracle <register|outcome|standing|staged> gen <seed> <n> | \
    oracle <register|outcome|standing|staged> check <trace.json> | oracle cells sweep"

def domain : String → Option ((Nat → Nat → Json) × ((Json → IO Unit) → Json → ExceptT String IO Unit))
  | "register" => some (Oracle.Register.gen, Oracle.Register.check)
  | "outcome" => some (Oracle.Outcome.gen, Oracle.Outcome.check)
  | "standing" => some (Oracle.Standing.gen, Oracle.Standing.check)
  | "staged" => some (Oracle.Staged.gen, Oracle.Staged.check)
  | _ => none

def main (args : List String) : IO UInt32 := do
  match args with
  | ["tokens", "serve"] => Oracle.Tokens.serve
  | ["cells", "sweep"] => Oracle.Cells.sweep
  | [d, "gen", seed, n] =>
    match domain d, seed.toNat?, n.toNat? with
    | some (gen, _), some s, some k => IO.println (gen s k).compress; return 0
    | _, _, _ => IO.eprintln usage; return 2
  | [d, "check", path] =>
    match domain d with
    | none => IO.eprintln usage; return 2
    | some (_, check) =>
      match Json.parse (← IO.FS.readFile path) with
      | .error e => IO.eprintln e; return 1
      | .ok trace =>
        let out ← IO.getStdout
        match ← (check (fun l => out.putStrLn l.compress) trace).run with
        | .ok () => return 0
        | .error e => IO.eprintln e; return 1
  | _ => IO.eprintln usage; return 2
