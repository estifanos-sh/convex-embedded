from dataclasses import replace
import json
import os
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
    # row names selects every node lane. The node and binding crates are the addon the node lanes
    # load, and the storage engine is the browser lanes' store too.
    NODE = ("unit", "storage", "runtime", "server", "surface")
    BROWSER = ("browser", "webkit", "paged-chromium", "paged-webkit")
    # The lanes that run against the shared dev or fixture deployment, or need a browser: a
    # lane's definition of done never runs them, and a landing runs them only when a path
    # selects them.
    HOSTED = ("remote", "demo", *BROWSER)
    # The counted gates at certification sizes, too slow for a lane's definition of done: a
    # landing runs them when a path selects them, as the full run always does.
    LANDED = ("cost",)
    ORDER = (*NODE, "demo-unit", *LANDED, *HOSTED)
    # What the deployed component, a device's sync path or its store engine runs: the hosted demo
    # and remote lanes are the only tests of it against a real deployment, so a change here
    # selects every hosted lane on top of its row's.
    SYNC = (
        "packages/embedded/src/",
        "crates/merge/src/",
        "crates/storage/src/",
        "crates/remote/src/",
        "crates/lsm/src/",
        "crates/binding/",
    )
    AFFECTS: ClassVar[tuple[tuple[str, tuple[str, ...]], ...]] = (
        ("packages/embedded/tests/unit/", ("unit",)),
        ("packages/embedded/tests/storage/", ("storage",)),
        ("packages/embedded/tests/runtime/", ("runtime",)),
        ("packages/embedded/tests/server/plateau.ts", ("server", "cost")),
        ("packages/embedded/tests/server/hosted-cost.ts", ("server", "cost")),
        ("packages/embedded/tests/server/", ("server",)),
        ("packages/embedded/tests/surface/", ("surface",)),
        ("packages/embedded/tests/browser/demo", ("demo",)),
        ("packages/embedded/tests/browser/scroll.ts", ("demo",)),
        ("packages/embedded/tests/browser/search.ts", ("demo",)),
        ("packages/embedded/tests/browser/gauntlet.ts", ()),
        ("packages/embedded/tests/browser/paged", ("paged-chromium", "paged-webkit")),
        ("packages/embedded/tests/browser/", ("browser", "webkit")),
        ("packages/embedded/tests/remote/", ("remote",)),
        ("packages/embedded/tests/fixture/", ("remote",)),
        ("packages/embedded/tests/bench/", ()),
        ("packages/embedded/tests/bun/", ()),
        ("packages/embedded/tests/node/", ()),
        ("packages/embedded/tests/", ORDER),
        ("packages/embedded/src/runtime/", ("runtime", "unit", "remote", "browser", "webkit")),
        ("packages/embedded/src/storage/", ("storage", "unit", "runtime", *BROWSER)),
        ("packages/embedded/src/server/", ("server", "runtime", "remote")),
        ("packages/embedded/src/component/merge/", ("server", "remote", "cost")),
        ("packages/embedded/src/component/", ("server", "remote")),
        ("packages/embedded/src/browser/", ("unit", *BROWSER)),
        ("packages/embedded/src/merge/", ("unit", "server", "storage")),
        ("packages/embedded/src/bundler/", ("unit", "surface")),
        ("packages/embedded/", NODE),
        ("demos/browser/", ("demo-unit", "demo")),
        ("demos/app/", ("demo-unit", "demo")),
        ("crates/node/", ("storage", "runtime", "unit")),
        ("crates/binding/", ("storage", "runtime", "unit", *BROWSER)),
        ("crates/storage/src/", BROWSER),
        ("crates/lsm/src/", BROWSER),
        ("crates/remote/src/", ("remote", "browser", "webkit")),
        ("package.json", ORDER),
        ("pnpm-lock.yaml", ORDER),
        ("pnpm-workspace.yaml", ORDER),
    )

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    @classmethod
    def affected(cls, paths: Iterable[str]) -> tuple[str, ...]:
        """Return the lanes a change to `paths` can break, in `ORDER`."""
        lanes = {lane for path in paths for lane in cls.lanes(path)}
        return tuple(lane for lane in cls.ORDER if lane in lanes)

    @classmethod
    def lanes(cls, path: str) -> tuple[str, ...]:
        lanes = next((lanes for prefix, lanes in cls.AFFECTS if path.startswith(prefix)), ())
        return (*lanes, *cls.HOSTED) if path.startswith(cls.SYNC) else lanes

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
