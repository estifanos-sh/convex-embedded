"""A separate process holding a budget lease, the dist lock, the tree or the dev lease.

It says `held` on stdout once it holds, and holds until its stdin closes. `hosted` takes the dev
lease, says `leased`, and takes a slot only once it reads a line; `inverted` takes a slot, then
the lease; `share` asks for every slot, and `exclusive` holds every slot and token.
"""

from dataclasses import dataclass
import json
import os
from pathlib import Path
import sys

from tool.core.budget import Budget
from tool.core.deployments import Deployments
from tool.core.dist import Dist
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace


@dataclass(frozen=True)
class Holder:
    kind: str
    record: Path

    @classmethod
    def decode(cls, argv: list[str]) -> Holder | None:
        match argv:
            case [
                (
                    "compile"
                    | "slot"
                    | "share"
                    | "exclusive"
                    | "read"
                    | "write"
                    | "mutate"
                    | "hosted"
                    | "inverted"
                ) as kind,
                record,
            ]:
                return cls(kind, Path(record))
            case _:
                return None

    def run(self) -> None:
        shell = Shell(Path.cwd(), dict(os.environ))
        if self.kind in {"hosted", "inverted"}:
            self.composed(shell)
            return
        budget = Budget.open(os.environ)
        dist = Dist.open(Workspace(Path.cwd()))
        match self.kind:
            case "compile":
                acquire = budget.jobserver.acquire(shell)
            case "slot":
                acquire = budget.acquire(shell)
            case "share":
                acquire = budget.acquire(shell, "a share", slots=budget.slots)
            case "exclusive":
                acquire = budget.exclusive(shell, "a measurement")
            case "read":
                acquire = dist.read(shell, "a test run")
            case "write":
                acquire = dist.write(shell, "a build")
            case _:
                acquire = Tree.open(Workspace(Path.cwd())).write(shell, "a mutants pass in place")
        with acquire as leased:
            shell.output.result("held")
            sys.stdin.read()
            fields = {"env": dict(leased.env)}
        with self.record.open("a") as out:
            out.write(json.dumps(fields) + "\n")

    def composed(self, shell: Shell) -> None:
        budget = Budget.open(os.environ)
        lease = Deployments.open(os.environ)
        if self.kind == "hosted":
            with lease.hold(shell, "a hosted run") as leased:
                shell.output.result("leased")
                sys.stdin.readline()
                with budget.acquire(leased, "a hosted step"):
                    shell.output.result("held")
                    sys.stdin.read()
            return
        with budget.acquire(shell, "a step") as leased, lease.hold(leased, "a hosted lane"):
            shell.output.result("held")
            sys.stdin.read()


if __name__ == "__main__":
    holder = Holder.decode(sys.argv[1:])
    if holder is None:
        sys.exit(
            "usage: holder.py "
            "compile|slot|share|exclusive|read|write|mutate|hosted|inverted <record>",
        )
    holder.run()
