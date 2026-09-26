from dataclasses import replace
import os
from typing import TYPE_CHECKING

from tool.core.budget import Budget, Lease
from tool.core.dist import Dist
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

    def run(
        self,
        project: str,
        *extra: str,
        env: Env | None = None,
        slots: int = 1,
    ) -> Tally | None:
        """Run one project; the tally is `None` when it wrote no report.

        The report is kept as `target/tool/vitest/<project>.json` in this checkout.
        """
        what = f"vitest {project}"
        reports = self.workspace.scratch / "vitest"
        reports.mkdir(exist_ok=True)
        report = reports / f"{project}.{os.getpid()}.json"
        report.unlink(missing_ok=True)
        with (
            Budget.open(self.shell.env).acquire(self.shell, what, slots=slots) as leased,
            Dist.open(self.workspace).read(leased, what) as reading,
        ):
            sized = any("maxWorkers" in arg for arg in extra)
            lease = Lease.decode(reading.env)
            code = reading.run(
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
        tally = Tally.open(report)
        if tally is not None and code != 0 and tally.failed == 0:
            tally = replace(tally, errors=1)
        if report.exists():
            report.replace(reports / f"{project}.json")
        return tally

    @staticmethod
    def evidenced(lane: str, tally: Tally | None, *, skips: bool = False) -> Outcome:
        """Judge a lane: it passes only by running a test, failing none, and skipping none."""
        if tally is None:
            return Outcome(
                problems=(f"The {lane} lane wrote no JSON report, so nothing shows it ran.",),
            )
        problem = (
            f"The {lane} lane executed no tests."
            if tally.executed == 0
            else f"The {lane} lane reported {tally.failed} failing tests."
            if tally.failed > 0
            else f"The {lane} lane exited failing with no failing test; its log names the error."
            if tally.errors > 0
            else f"The {lane} lane skipped or deferred {tally.skipped} tests."
            if tally.skipped > 0 and not skips
            else None
        )
        return Outcome(tally, () if problem is None else (problem,))
