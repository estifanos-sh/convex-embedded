"""A separate process that holds one budget lease, so the tests can contend across processes."""

from dataclasses import dataclass
import json
import os
from pathlib import Path
import sys
import time

from tool.core.budget import Budget
from tool.core.shell import Shell


@dataclass(frozen=True)
class Holder:
    kind: str
    seconds: float
    record: Path

    @classmethod
    def decode(cls, argv: list[str]) -> Holder | None:
        match argv:
            case [("compile" | "slot") as kind, seconds, record]:
                return cls(kind, float(seconds), Path(record))
            case _:
                return None

    def run(self) -> None:
        shell = Shell(Path.cwd(), dict(os.environ))
        budget = Budget.open(os.environ)
        acquire = budget.jobserver.acquire if self.kind == "compile" else budget.acquire
        with acquire(shell) as leased:
            started = time.time()
            shell.output.result("held")
            time.sleep(self.seconds)
            fields = {"start": started, "end": time.time(), "env": dict(leased.env)}
        with self.record.open("a") as out:
            out.write(json.dumps(fields) + "\n")


if __name__ == "__main__":
    holder = Holder.decode(sys.argv[1:])
    if holder is None:
        sys.exit("usage: holder.py compile|slot <seconds> <record>")
    holder.run()
