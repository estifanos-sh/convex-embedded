import Embedded.Outbox
import Oracle.Admit
import Oracle.Held
import Oracle.Outbox
import Oracle.Outcome
import Oracle.Pages
import Oracle.Peer
import Oracle.Register
import Oracle.Staging
import Oracle.Tokens

/-!
# `lake exe oracle`: the models as oracles

`oracle <domain> gen <seed> <n>` prints a trace the seed names, `oracle <domain> check <trace>`
the canonical JSON lines (keys sorted) the domain's model gives for one; a port prints the same
lines for the same trace. The domains are `register` (`Oracle/Register.lean`), `staging`
(`Oracle/Staging.lean`), `held` (`Oracle/Held.lean`), `outbox` (`Oracle/Outbox.lean`),
`outcome` (`Oracle/Outcome.lean`), `pages` (`Oracle/Pages.lean`), `peer`
(`Oracle/Peer.lean`) and `admit` (`Oracle/Admit.lean`). `oracle tokens serve` is the token model
(`Oracle/Tokens.lean`), a whole-system oracle's reads streamed to it one command a line.
-/

open Lean

def usage : String :=
  "usage: oracle <register|staging|held|outbox|outcome|pages|peer|admit> gen <seed> <n> | oracle <register|staging|held|outbox|outcome|pages|peer|admit> check <trace.json>"

def domain : String → Option ((Nat → Nat → Json) × ((Json → IO Unit) → Json → ExceptT String IO Unit))
  | "register" => some (Oracle.Register.gen, Oracle.Register.check)
  | "staging" => some (Oracle.Staging.gen, Oracle.Staging.check)
  | "held" => some (Oracle.Held.gen, Oracle.Held.check)
  | "outbox" => some (Oracle.Outbox.gen, Oracle.Outbox.check)
  | "outcome" => some (Oracle.Outcome.gen, Oracle.Outcome.check)
  | "pages" => some (Oracle.Pages.gen, Oracle.Pages.check)
  | "peer" => some (Oracle.Peer.gen, Oracle.Peer.check)
  | "admit" => some (Oracle.Admit.gen, Oracle.Admit.check)
  | _ => none

def main (args : List String) : IO UInt32 := do
  match args with
  | ["tokens", "serve"] => Oracle.Tokens.serve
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
