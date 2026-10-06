from dataclasses import dataclass
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import FailureError
from tool.core.tally import Tally

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace
    from tool.mutation.copy import Copy
    from tool.mutation.mutant import Mutant


@dataclass(frozen=True, slots=True)
class Judge:
    """Judges mutants in one copy, one at a time, by the Node vitest lanes that cover them.

    A mutant `tsc` refuses is unviable and runs nothing. Otherwise the lanes run with the mutant
    written, and their JSON report decides: a failed test, or a run that failed without one (a
    file that no longer loads), catches it; a run that passes misses it; a run past its time is
    stopped and counted as a timeout, since it cannot be told from a mutant the tests caught by
    looping. A pass's `selection` narrows the lanes: named test files, `vitest related`, or none.
    """

    workspace: Workspace
    shell: Shell
    copy: Copy
    workers: int

    VERDICTS: ClassVar[tuple[str, ...]] = ("caught", "missed", "timeout", "unviable")
    CONFIG: ClassVar[tuple[str, ...]] = ("--config", "tests/vite.config.ts")

    def run(
        self,
        lanes: tuple[str, ...],
        report: Path,
        *,
        timeout: float,
        selection: tuple[str, ...] = ("run",),
    ) -> tuple[int | None, Tally | None]:
        """Run `lanes` in the copy as it stands: the exit code (`None` past `timeout`) and tally."""
        report.unlink(missing_ok=True)
        projects = [arg for lane in lanes for arg in ("--project", lane)]
        code = self.shell.bounded(
            self.workspace.vp,
            "test",
            *selection,
            *self.CONFIG,
            *projects,
            "--bail=1",
            "--passWithNoTests",
            f"--maxWorkers={self.workers}",
            "--reporter=json",
            f"--outputFile.json={report}",
            timeout=timeout,
            log=report.with_suffix(".log"),
            cwd=self.copy.package,
            env=self.workspace.environment(),
        )
        return code, Tally.open(report)

    def typed(self) -> bool:
        """Whether `tsc` accepts the copy as it stands."""
        checked = self.shell.capture(
            self.workspace.bin("tsc"),
            "--noEmit",
            "-p",
            "tsconfig.json",
            cwd=self.copy.package,
        )
        return checked.returncode == 0

    def judge(
        self,
        mutant: Mutant,
        lanes: tuple[str, ...],
        report: Path,
        *,
        timeout: float,
        selection: tuple[str, ...],
    ) -> str:
        with self.copy.mutated(mutant):
            if not self.typed():
                return "unviable"
            code, tally = self.run(lanes, report, timeout=timeout, selection=selection)
        if code is None:
            return "timeout"
        if tally is None or tally.failed > 0 or tally.errors > 0 or code != 0:
            return "caught"
        if tally.executed == 0:
            raise FailureError(
                what=f"judging {mutant.name}",
                detail=f"the run executed no test, so it judged nothing; see {report}",
            )
        return "missed"
