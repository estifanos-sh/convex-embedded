from pathlib import Path
import tempfile
from typing import TYPE_CHECKING

from tool.core.budget import Budget, Lease
from tool.core.outcome import Outcome
from tool.core.tally import Tally

if TYPE_CHECKING:
    from tool.core.shell import Env, Shell
    from tool.core.workspace import Workspace


class Vitest:
    """The package's vitest projects, each run with a JSON report."""

    CONFIG = ("--config", "tests/vite.config.ts")

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def run(self, project: str, *extra: str, env: Env | None = None) -> Tally | None:
        """Run one project; the tally is `None` when it wrote no report."""
        with (
            Budget.open(self.shell.env).acquire(self.shell, f"vitest {project}") as leased,
            tempfile.TemporaryDirectory(prefix=f"embedded-{project}-") as scratch,
        ):
            sized = any("maxWorkers" in arg for arg in extra)
            lease = Lease.decode(leased.env)
            report = Path(scratch) / f"{project}.json"
            leased.run(
                self.workspace.vp,
                "test",
                "run",
                *self.CONFIG,
                "--project",
                project,
                "--reporter=default",
                "--reporter=json",
                f"--outputFile.json={report}",
                *([] if sized or lease is None else [f"--maxWorkers={lease.cores}"]),
                *extra,
                cwd=self.workspace.package,
                env={**self.workspace.environment(), **(env or {})},
                check=False,
            )
            return Tally.open(report)

    @staticmethod
    def evidenced(lane: str, tally: Tally | None, *, skips: bool = False) -> Outcome:
        """Judge a lane: it passes only by running a test, failing none, and skipping none."""
        if tally is None:
            return Outcome(
                problems=(f"The {lane} lane wrote no JSON report, so nothing shows it ran.",),
            )
        if tally.executed == 0:
            return Outcome(tally, (f"The {lane} lane executed no tests.",))
        if tally.failed > 0:
            return Outcome(tally, (f"The {lane} lane reported {tally.failed} failing tests.",))
        if tally.skipped > 0 and not skips:
            return Outcome(tally, (f"The {lane} lane skipped or deferred {tally.skipped} tests.",))
        return Outcome(tally)
