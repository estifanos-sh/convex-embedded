from dataclasses import replace
import json
import os
import signal
from typing import TYPE_CHECKING, ClassVar

from tool.core.budget import Budget, Lease
from tool.core.dist import Dist
from tool.core.meter import Meter
from tool.core.outcome import Outcome
from tool.core.tally import Tally

if TYPE_CHECKING:
    from collections.abc import Iterable
    from pathlib import Path

    from tool.core.shell import Env, Shell
    from tool.core.workspace import Workspace


class Vitest:
    """The package's vitest projects, each run with a JSON report."""

    CONFIG = ("--config", "tests/vite.config.ts")
    # The lanes a change's paths can break, first matching prefix wins; a path in the package no
    # row names selects every node lane. These are the lanes a lane's definition of done and a
    # landing run: the hosted, browser and counted lanes run against main's head (`tool main`).
    NODE = ("unit", "storage", "runtime", "server", "surface")
    # The node lane that bundles the package, so it loads the WASM artifact too.
    SURFACE = "surface"
    ORDER = (*NODE, "demo-unit")
    AFFECTS: ClassVar[tuple[tuple[str, tuple[str, ...]], ...]] = (
        ("packages/embedded/tests/unit/", ("unit",)),
        ("packages/embedded/tests/storage/", ("storage",)),
        ("packages/embedded/tests/runtime/", ("runtime",)),
        ("packages/embedded/tests/server/", ("server",)),
        ("packages/embedded/tests/surface/", ("surface",)),
        ("packages/embedded/tests/browser/", ()),
        ("packages/embedded/tests/remote/", ()),
        ("packages/embedded/tests/fixture/", ()),
        ("packages/embedded/tests/bench/", ()),
        ("packages/embedded/tests/bun/", ()),
        ("packages/embedded/tests/node/", ()),
        ("packages/embedded/tests/", ORDER),
        ("packages/embedded/src/runtime/", ("runtime", "unit")),
        ("packages/embedded/src/storage/", ("storage", "unit", "runtime")),
        ("packages/embedded/src/server/", ("server", "runtime")),
        ("packages/embedded/src/component/", ("server",)),
        ("packages/embedded/src/browser/", ("unit",)),
        ("packages/embedded/src/merge/", ("unit", "server", "storage")),
        ("packages/embedded/src/bundler/", ("unit", "surface")),
        ("packages/embedded/", NODE),
        ("demos/browser/", ("demo-unit",)),
        ("demos/app/", ("demo-unit",)),
        ("crates/node/", ("storage", "runtime", "unit")),
        ("crates/binding/", ("storage", "runtime", "unit")),
        ("package.json", ORDER),
        ("pnpm-lock.yaml", ORDER),
        ("pnpm-workspace.yaml", ORDER),
    )

    # A shell reports a process a signal ended as 128 plus the signal's number.
    SIGNALED: ClassVar[int] = 128

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell
        # How the last run's vitest process ended, so a run that wrote no report says why.
        self.exit: int | None = None

    @classmethod
    def affected(cls, paths: Iterable[str]) -> tuple[str, ...]:
        """Return the lanes a change to `paths` can break, in `ORDER`."""
        lanes = {lane for path in paths for lane in cls.lanes(path)}
        return tuple(lane for lane in cls.ORDER if lane in lanes)

    @classmethod
    def lanes(cls, path: str) -> tuple[str, ...]:
        return next((lanes for prefix, lanes in cls.AFFECTS if path.startswith(prefix)), ())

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
        with (
            Dist.open(self.workspace).read(self.shell, what) as held,
            Budget.open(held.env).acquire(held, what, slots=slots) as reading,
        ):
            sized = any("maxWorkers" in arg for arg in extra)
            lease = Lease.decode(reading.env)
            workers = [] if sized or lease is None else [f"--maxWorkers={lease.cores}"]
            environment = {**self.workspace.environment(), **(env or {})}
            code = self.pass_(reading, project, report, (*workers, *extra), environment)
            tally = Tally.open(report)
            dropped = self.dropped(reading, project, report, extra) if code != 0 else ()
            if tally is not None and tally.failed == 0 and dropped:
                # A worker vitest could not start (the host was too busy to spawn it within its
                # fixed 60 s) leaves its files out of the report; they run once more on their own.
                self.shell.say(f"vitest {project}: rerunning {len(dropped)} unstarted files")
                again = reports / f"{project}.{os.getpid()}.again.json"
                code = self.pass_(reading, project, again, (*workers, *dropped), environment)
                rerun = Tally.open(again)
                tally = None if rerun is None else tally + rerun
                again.unlink(missing_ok=True)
        self.exit = code
        if tally is not None and code != 0 and tally.failed == 0:
            tally = replace(tally, errors=1)
        if report.exists():
            report.replace(reports / f"{project}.json")
        return tally

    def pass_(
        self,
        reading: Shell,
        project: str,
        report: Path,
        args: tuple[str, ...],
        env: Env,
    ) -> int:
        report.unlink(missing_ok=True)
        return reading.run(
            self.workspace.vp,
            "test",
            "run",
            *self.CONFIG,
            "--project",
            project,
            "--reporter=default",
            "--reporter=json",
            f"--outputFile.json={report}",
            *args,
            cwd=self.workspace.package,
            env=env,
            check=False,
            meter=Meter("vitest"),
        )

    def dropped(
        self,
        reading: Shell,
        project: str,
        report: Path,
        extra: tuple[str, ...],
    ) -> tuple[str, ...]:
        """Return the project's files the run's report holds no result for."""
        try:
            ran = {suite["name"] for suite in json.loads(report.read_text())["testResults"]}
        except OSError, ValueError, KeyError:
            return ()
        listing = report.with_suffix(".list.json")
        filters = [arg for arg in extra if not arg.startswith("-")]
        reading.run(
            self.workspace.vp,
            "test",
            "list",
            *self.CONFIG,
            "--project",
            project,
            "--filesOnly",
            f"--json={listing}",
            *filters,
            cwd=self.workspace.package,
            check=False,
        )
        try:
            listed = [entry["file"] for entry in json.loads(listing.read_text())]
        except OSError, ValueError, KeyError, TypeError:
            return ()
        finally:
            listing.unlink(missing_ok=True)
        return tuple(file for file in listed if file not in ran)

    @staticmethod
    def ended(code: int) -> str:
        """Say how a process that exited `code` ended, naming a signal and what a kill means.

        A signal comes as the negative number Python reports or as the shell's 128 + N.
        """
        signaled = code - Vitest.SIGNALED
        number = -code if code < 0 else signaled if 0 < signaled <= len(signal.Signals) else None
        if number is None:
            return f"exited {code}"
        try:
            name = signal.Signals(number).name
        except ValueError:
            name = f"signal {number}"
        cause = (
            " (the system kills a process so when it runs out of memory)"
            if number == signal.SIGKILL
            else ""
        )
        return f"was killed by signal {number}, {name}{cause}"

    @staticmethod
    def evidenced(
        lane: str,
        tally: Tally | None,
        *,
        skips: bool = False,
        ended: int | None = None,
    ) -> Outcome:
        """Judge a lane: it passes only by running a test, failing none, and skipping none.

        A lane that wrote no report names how its process ended, given `ended`.
        """
        if tally is None:
            how = "" if ended is None else f": vitest {Vitest.ended(ended)}"
            return Outcome(
                problems=(f"The {lane} lane wrote no JSON report, so nothing shows it ran{how}.",),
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
