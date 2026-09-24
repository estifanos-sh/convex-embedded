import subprocess
from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Worker:
    """One long-run process: which property it runs, on which seed, and where its output goes."""

    name: str
    log: Path
    process: subprocess.Popen[bytes]

    @classmethod
    def open(
        cls, log: Path, name: str, argv: list[str], *, cwd: Path, env: dict[str, str]
    ) -> Worker:
        with log.open("wb") as out:
            process = subprocess.Popen(argv, cwd=cwd, env=env, stdout=out, stderr=subprocess.STDOUT)
        return cls(f"{name} seed={env['HEGEL_SEED']}", log, process)
