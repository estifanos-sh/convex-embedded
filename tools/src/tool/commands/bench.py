from contextlib import nullcontext
from enum import StrEnum
from json import dumps, loads
from pathlib import Path
import shutil
from typing import Annotated, ClassVar

import typer

from tool.chart.export import Export, Kind
from tool.commands.build import Build
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.error import MissingError
from tool.core.outcome import Outcome
from tool.core.quiet import Quiet
from tool.suite.linear import Linear
from tool.suite.vitest import Vitest
from tool.theme.theme import Theme
from tool.trace.profile import Profile


class Subject(StrEnum):
    """A store `tool bench` races."""

    EMBEDDED = "embedded"
    EMBEDDED_DEV = "embedded-dev"
    INDEXEDDB = "indexeddb"
    OPFS_FLOOR = "opfs-floor"
    LSM_ENGINE = "lsm-engine"
    TURSO = "turso"


class Browser(StrEnum):
    CHROMIUM = "chromium"
    WEBKIT = "webkit"
    FIREFOX = "firefox"


class Bench(Command):
    name = "bench"
    summary = "Race the embedded store against browser stores on Linear data."
    panel = "Measure"
    greedy = ("--scales", "--subjects", "--browsers")
    examples = (
        ("tool bench --smoke --browsers chromium", "a quick race, every subject"),
        ("tool bench --subjects embedded indexeddb", "two subjects, both browsers"),
        ("tool bench --export html", "the last race as a chart page"),
    )
    TRACE_TOP = 25
    # What `--smoke` races: a scale and an operation count that finish in a minute or two.
    SMOKE: ClassVar[tuple[int, int]] = (1_000, 20)

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        *,
        smoke: Annotated[
            bool,
            typer.Option("--smoke", help="A quick race: 1,000 issues, 20 operations."),
        ] = False,
        scales: Annotated[
            list[int] | None,
            typer.Option(metavar="N...", min=1, help="Issue counts.", show_default="10000 100000"),
        ] = None,
        operations: Annotated[
            int | None,
            typer.Option(min=1, help="Reads and writes per workload.", show_default="200"),
        ] = None,
        batch: Annotated[
            int | None,
            typer.Option(min=1, help="Rows per load transaction.", show_default="500"),
        ] = None,
        subjects: Annotated[
            list[Subject] | None,
            typer.Option(
                metavar="SUBJECT...",
                help=(
                    "The stores to race: embedded is its production build, embedded-dev the dev "
                    "server's, and turso is Turso's published browser build."
                ),
                show_default="all",
            ),
        ] = None,
        browsers: Annotated[
            list[Browser] | None,
            typer.Option(
                metavar="BROWSER...",
                help="The browsers to race them in.",
                show_default="chromium webkit",
            ),
        ] = None,
        out: Annotated[
            Path | None,
            typer.Option(help="Report prefix; each browser writes PREFIX.BROWSER.json."),
        ] = None,
        trace: Annotated[
            Path | None,
            typer.Option(help="A directory for one Chromium trace per workload."),
        ] = None,
        export: Annotated[
            Kind | None,
            typer.Option(
                help=(
                    "Chart the reports already at the prefix instead of racing: SVG, a styled "
                    "HTML page, or JSON, written beside them as PREFIX.KIND."
                ),
                show_default=False,
            ),
        ] = None,
    ) -> None:
        """Race the stores on Linear-shaped data in each browser, then chart the reports."""
        prefix = (out or self.workspace.scratch / "bench/linear").resolve()
        if export is not None:
            self.export(prefix, export)
            return
        if smoke:
            scales = scales or [self.SMOKE[0]]
            operations = operations or self.SMOKE[1]
        flags = self.flags(
            EMBEDDED_LINEAR_SCALES=scales,
            EMBEDDED_LINEAR_OPERATIONS=operations,
            EMBEDDED_LINEAR_BATCH=batch,
            EMBEDDED_LINEAR_SUBJECTS=subjects,
            EMBEDDED_LINEAR_OUT=str(prefix),
            EMBEDDED_LINEAR_TRACE=str(trace.resolve()) if trace else None,
        )
        names = [browser.value for browser in browsers or (Browser.CHROMIUM, Browser.WEBKIT)]
        record = prefix.with_name(f"{prefix.name}.quiet.json")
        record.unlink(missing_ok=True)
        self.measure(flags, names, traced=trace is not None, record=None if smoke else record)
        quiet = Quiet.decode(record.read_text()) if record.exists() else None
        for browser in names:
            path = prefix.with_name(f"{prefix.name}.{browser}.json")
            report = Linear.open(path)
            if report is not None:
                if quiet is not None:
                    path.write_text(
                        dumps({**loads(path.read_text()), "quiet": loads(quiet.encode())}),
                    )
                self.output.table(report.table())
                self.output.result()
        if smoke:
            self.output.result("a smoke race: it held one slot, so its timings measure nothing")
        else:
            self.hush(quiet)
        if trace is not None:
            for path in sorted(trace.glob("*.json")):
                self.output.result(Profile.open(path).render(self.TRACE_TOP))

    def export(self, prefix: Path, kind: Kind) -> None:
        """Write the charts of every browser's report at `prefix` as one `kind` file."""
        reports = tuple(
            report
            for path in sorted(prefix.parent.glob(f"{prefix.name}.*.json"))
            if (report := Linear.open(path)) is not None
        )
        if not reports:
            raise MissingError(what=f"a bench report at {prefix}.*.json", fix="run `tool bench`")
        written = Export(reports, Theme.open(self.shell.env)).write(
            kind,
            prefix.with_name(f"{prefix.name}.{kind.value}"),
        )
        self.output.result(f"{kind.value}: {written}")

    @staticmethod
    def flags(**values: object) -> dict[str, str]:
        """Return the environment a suite reads its options from: the ones given.

        A list is the comma-separated value the suite splits.
        """
        return {
            name: ",".join(str(item) for item in value) if isinstance(value, list) else str(value)
            for name, value in values.items()
            if value is not None
        }

    def hush(self, quiet: Quiet | None) -> None:
        """Say whether the machine was quiet while the bench measured."""
        if quiet is None:
            self.output.warning("the bench ran inside a budget lease; its quiet is not recorded")
        elif quiet.quiet:
            self.output.result(
                f"quiet: every one of {quiet.tokens} jobserver tokens held throughout",
            )
        else:
            self.output.warning(
                f"not quiet: {quiet.start} then {quiet.end} of {quiet.tokens} jobserver tokens "
                f"held; outside the budget: {'; '.join(quiet.others) or 'nothing seen'}",
            )

    def measure(
        self,
        flags: dict[str, str],
        browsers: list[str],
        *,
        traced: bool,
        record: Path | None = None,
    ) -> None:
        """Run the Linear-shaped storage bench in each browser over the packed WASM artifact.

        A traced run builds the artifact with function names, so its profile can name them. A
        measurement (`record` given) holds the whole machine budget, so other lanes' work waits
        instead of skewing its wall-clock rows; a smoke race only shows the race runs, so it holds
        the one slot each browser's lane takes.
        """
        workspace = self.workspace
        with Dist.open(workspace).write(self.shell, "vp pack") as writing:
            writing.run(workspace.vp, "pack", cwd=workspace.package)
        build = Build(workspace, self.shell, self.output)
        artifact = build.wasm(names=traced)
        if traced:
            # The names build lands outside `dist`, so a traced run would otherwise profile
            # whatever module `dist` last held, without its names.
            with Dist.open(workspace).write(self.shell, "the names wasm"):
                served = workspace.package / "dist/wasm"
                served.mkdir(parents=True, exist_ok=True)
                for name in ("index.wasm", "memory.json"):
                    shutil.copyfile(artifact.parent / name, served / name)
        subjects = flags.get("EMBEDDED_LINEAR_SUBJECTS", Subject.LSM_ENGINE).split(",")
        if Subject.LSM_ENGINE in subjects:
            build.lsm()
        outcome = Outcome()
        with Dist.open(workspace).read(self.shell, "the Linear bench") as reading:
            held = (
                Budget.open(reading.env).exclusive(reading, "the Linear bench", record=record)
                if record is not None
                else nullcontext(reading)
            )
            with held as quiet:
                vitest = Vitest(workspace, quiet)
                for browser in browsers:
                    lane = f"linear-{browser}"
                    outcome += Vitest.evidenced(
                        lane,
                        vitest.run(lane, "--disableConsoleIntercept", env=flags),
                    )
        outcome.raise_problems()
