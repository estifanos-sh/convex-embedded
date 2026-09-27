from dataclasses import dataclass, field
import json
from typing import TYPE_CHECKING, override

from tool.commands.mutants import Mutants
from tool.core.budget import Budget
from tool.core.shell import Shell

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.meter import Meter
    from tool.core.shell import Arg, Env

NAME = "crates/merge/src/a.rs:1:5: replace a with b"
SLOW = "crates/merge/src/a.rs:2:5: replace b with loop {}"


@dataclass(frozen=True, slots=True)
class Recorder(Shell):
    """A shell that runs no cargo: cargo-mutants answers each pass with the next scripted status.

    Its listing names `NAME`, `SLOW`, then numbers, `listed` in all. Each pass writes the next
    scripted verdicts to `mutants.out`, or else `NAME` as missed on a status of 2 and as timed out
    on 3. Every other command it reads runs, so a test can drive a real jj repository.
    """

    statuses: list[int] = field(default_factory=list)
    verdicts: list[dict[str, list[str]]] = field(default_factory=list)
    calls: list[tuple[list[str], dict[str, str]]] = field(default_factory=list)
    held: list[int] = field(default_factory=list)
    said: list[str] = field(default_factory=list)
    listed: int = 2

    @override
    def read(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
    ) -> str:
        if [str(arg) for arg in args[:2]] != ["cargo", "mutants"]:
            return Shell.read(self, *args, cwd=cwd, env=env, check=check)
        names = [NAME, SLOW, *map(str, range(2, self.listed))][: self.listed]
        return json.dumps([{"name": name} for name in names])

    @override
    def run(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
        tty: bool = False,
        meter: Meter | None = None,
    ) -> int:
        merged = self.merge(self.env, env or {})
        self.held.append(len(Budget.open(merged).holders(self)))
        self.calls.append(([str(arg) for arg in args], merged))
        status = self.statuses.pop(0)
        default = {Mutants.SURVIVED: {"missed": [NAME]}, Mutants.TIMED_OUT: {"timeout": [NAME]}}
        verdicts = self.verdicts.pop(0) if self.verdicts else default.get(status, {})
        out = self.cwd / "target/mutants.out"
        out.mkdir(parents=True, exist_ok=True)
        for verdict in Mutants.VERDICTS:
            (out / f"{verdict}.txt").write_text(
                "".join(f"{name}\n" for name in verdicts.get(verdict, [])),
            )
        (out / "outcomes.json").write_text(json.dumps({"missed": len(verdicts.get("missed", []))}))
        return status

    @override
    def say(self, message: str) -> None:
        self.said.append(message)

    @staticmethod
    def examined(args: list[str]) -> list[str]:
        return [args[at + 1] for at, arg in enumerate(args) if arg == "--re"]
