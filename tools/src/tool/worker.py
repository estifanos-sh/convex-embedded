from dataclasses import dataclass
from typing import TYPE_CHECKING

from tool.core.shell import Shell

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Process


@dataclass(frozen=True, slots=True)
class Worker:
    """One long-run process: which property it runs, on which seed, and where its output goes."""

    name: str
    log: Path
    process: Process

    @classmethod
    def open(
        cls,
        log: Path,
        name: str,
        argv: list[str],
        *,
        cwd: Path,
        env: dict[str, str],
    ) -> Worker:
        log.write_bytes(b"")
        process = Shell(cwd, env).spawn(*argv, log=log)
        return cls(f"{name} seed={env['HEGEL_SEED']}", log, process)
