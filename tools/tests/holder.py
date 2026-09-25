"""A separate process that holds a budget lease or the dist lock, to contend across processes."""

from dataclasses import dataclass
import json
import os
from pathlib import Path
import sys
import time

from tool.core.budget import Budget
from tool.core.dist import Dist
from tool.core.shell import Shell
from tool.core.workspace import Workspace


@dataclass(frozen=True)
class Holder:
    kind: str
    seconds: float
    record: Path

    @classmethod
    def decode(cls, argv: list[str]) -> Holder | None:
        match argv:
            case [("compile" | "slot" | "read" | "write") as kind, seconds, record]:
                return cls(kind, float(seconds), Path(record))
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
            case _:
                acquire = dist.write(shell, "a build")
        with acquire as leased:
            started = time.time()
            shell.output.result("held")
            time.sleep(self.seconds)
            fields = {"start": started, "end": time.time(), "env": dict(leased.env)}
        with self.record.open("a") as out:
            out.write(json.dumps(fields) + "\n")


if __name__ == "__main__":
    holder = Holder.decode(sys.argv[1:])
    if holder is None:
        sys.exit("usage: holder.py compile|slot|read|write <seconds> <record>")
    holder.run()
