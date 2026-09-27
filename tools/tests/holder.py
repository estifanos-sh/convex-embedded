"""A separate process holding a budget lease, the dist lock or the tree, to contend with.

It says `held` on stdout once it holds, and holds until its stdin closes.
"""

from dataclasses import dataclass
import json
import os
from pathlib import Path
import sys

from tool.core.budget import Budget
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
            case [("compile" | "slot" | "read" | "write" | "mutate") as kind, record]:
                return cls(kind, Path(record))
            case _:
                return None

    def run(self) -> None:
        shell = Shell(Path.cwd(), dict(os.environ))
        budget = Budget.open(os.environ)
        dist = Dist.open(Workspace(Path.cwd()))
        match self.kind:
            case "compile":
                acquire = budget.jobserver.acquire(shell)
            case "slot":
                acquire = budget.acquire(shell)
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


if __name__ == "__main__":
    holder = Holder.decode(sys.argv[1:])
    if holder is None:
        sys.exit("usage: holder.py compile|slot|read|write|mutate <record>")
    holder.run()
