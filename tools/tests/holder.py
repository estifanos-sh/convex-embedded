"""A separate process that holds one budget lease, so the tests can contend across processes."""

import json
import os
import sys
import time
from dataclasses import dataclass
from pathlib import Path

from tool.core.budget import Budget
from tool.core.shell import Shell


@dataclass(frozen=True)
class Holder:
    kind: str
    seconds: float
    record: Path

    @classmethod
    def decode(cls, argv: list[str]) -> Holder | None:
        if len(argv) != 3 or argv[0] not in ("compile", "slot"):
            return None
        return cls(argv[0], float(argv[1]), Path(argv[2]))

    def run(self) -> None:
        shell = Shell(Path.cwd(), dict(os.environ))
        budget = Budget.open(os.environ)
        acquire = budget.jobserver.acquire if self.kind == "compile" else budget.acquire
        with acquire(shell) as leased:
            started = time.time()
            print("held", flush=True)
            time.sleep(self.seconds)
            fields = {"start": started, "end": time.time(), "env": dict(leased.env)}
        with self.record.open("a") as out:
            out.write(json.dumps(fields) + "\n")


if __name__ == "__main__":
    holder = Holder.decode(sys.argv[1:])
    if holder is None:
        sys.exit("usage: holder.py compile|slot <seconds> <record>")
    holder.run()
