from enum import StrEnum
import os
from pathlib import Path
import re
import shutil
from typing import Annotated, ClassVar

import typer

from tool.bench.linear import Linear
from tool.bench.profile import Profile
from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import FailureError


class Subject(StrEnum):
    """A store `tool bench` races."""

    EMBEDDED = "embedded"
    EMBEDDED_DEV = "embedded-dev"
    EMBEDDED_HEAP = "embedded-heap"
    INDEXEDDB = "indexeddb"
    OPFS_FLOOR = "opfs-floor"
    LSM_ENGINE = "lsm-engine"
    TURSO = "turso"


class Host(StrEnum):
    """Where the race runs: browsers, or a Node process on the addon."""

    BROWSER = "browser"
    NODE = "node"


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
        ("tool bench --scales 1000 --browsers chromium", "a quick race, every subject"),
        ("tool bench --subjects embedded indexeddb", "two subjects, both browsers"),
        ("tool bench --host node --scales 1000", "the embedded store on the Node addon"),
    )
    TRACE_TOP = 25
    # Work that skews a wall-clock race when another lane runs it beside the bench.
    HEAVY: ClassVar[re.Pattern[str]] = re.compile(
        r"(^|/)(cargo|rustc|wasm-opt)( |$)|vitest|playwright",
    )

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        *,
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
                    "server's, embedded-heap the production build counting its heap (built "
                    "with tool build wasm --heap), and turso is Turso's published browser build."
                ),
                show_default="all but embedded-heap",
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
        host: Annotated[
            Host,
            typer.Option(
                help=(
                    "Where to race: browsers, or a Node process running the embedded store on "
                    "the addon, whose memory table reads the process's (subjects, browsers and "
                    "trace apply to browsers only)."
                ),
            ),
        ] = Host.BROWSER,
    ) -> None:
        """Race the stores on Linear-shaped data in each browser, then show the reports."""
        prefix = (out or self.workspace.scratch / "bench/linear").resolve()
        if host is Host.NODE:
            if trace is not None:
                raise FailureError(what="tool bench --host node", detail="traces are Chromium's")
            self.node(
                self.flags(
                    EMBEDDED_LINEAR_SCALES=scales,
                    EMBEDDED_LINEAR_OPERATIONS=operations,
                    EMBEDDED_LINEAR_BATCH=batch,
                    EMBEDDED_LINEAR_OUT=str(prefix),
                ),
                prefix,
            )
            return
        flags = self.flags(
            EMBEDDED_LINEAR_SCALES=scales,
            EMBEDDED_LINEAR_OPERATIONS=operations,
            EMBEDDED_LINEAR_BATCH=batch,
            EMBEDDED_LINEAR_SUBJECTS=subjects,
            EMBEDDED_LINEAR_OUT=str(prefix),
            EMBEDDED_LINEAR_TRACE=str(trace.resolve()) if trace else None,
        )
        names = [browser.value for browser in browsers or (Browser.CHROMIUM, Browser.WEBKIT)]
        flags |= self.prepare(flags, traced=trace is not None)
        before = self.others()
        for browser in names:
            self.shell.run(
                self.workspace.vp,
                "test",
                "run",
                "--config",
                "bench/vite.config.ts",
                "--project",
                f"linear-{browser}",
                "--disableConsoleIntercept",
                cwd=self.workspace.package,
                env={**self.workspace.environment(), **flags},
            )
        for browser in names:
            self.show(prefix, browser)
        self.quiet(before)
        if trace is not None:
            for path in sorted(trace.glob("*.json")):
                self.output.result(Profile.open(path).render(self.TRACE_TOP))

    def node(self, flags: dict[str, str], prefix: Path) -> None:
        """Race the embedded store in a Node process on the addon, then show its report.

        The race is built as an application's server build is, through the embedded plugin
        (`bench/node.config.ts`), and loads the addon `tool build native` wrote.
        """
        workspace = self.workspace
        self.shell.run(workspace.vp, "pack", cwd=workspace.package)
        addon = Build(workspace, self.shell, self.output).native()
        self.shell.run(
            workspace.vp,
            "build",
            "--config",
            "bench/node.config.ts",
            cwd=workspace.package,
        )
        stores = workspace.scratch / "bench/linear-node"
        stores.mkdir(parents=True, exist_ok=True)
        before = self.others()
        self.shell.run(
            "node",
            str(workspace.package / "node_modules/.cache/linear-node-build/node.mjs"),
            cwd=workspace.package,
            env={
                **workspace.environment(),
                **flags,
                "CONVEX_EMBEDDED_NATIVE": str(addon),
                "EMBEDDED_LINEAR_STORES": str(stores),
            },
        )
        self.show(prefix, "node")
        self.quiet(before)

    def show(self, prefix: Path, name: str) -> None:
        """Show the report the race in `name` wrote: its timings, then its memory."""
        report = Linear.open(prefix.with_name(f"{prefix.name}.{name}.json"))
        if report is None:
            raise FailureError(what=f"the {name} race", detail="it wrote no report")
        self.output.table(report.table())
        memory = report.memory()
        if memory is not None:
            self.output.table(memory)
        self.output.result()

    def quiet(self, before: tuple[str, ...]) -> None:
        """Warn when heavy work ran beside the race, as it began (`before`) or as it ended."""
        others = tuple(dict.fromkeys((*before, *self.others())))
        if others:
            self.output.warning(
                "not quiet: other heavy work ran beside the race, so its timings are skewed: "
                + "; ".join(others),
            )

    @staticmethod
    def flags(**values: object) -> dict[str, str]:
        """Return the environment the race reads its options from: the ones given.

        A list is the comma-separated value the race splits.
        """
        return {
            name: ",".join(str(item) for item in value) if isinstance(value, list) else str(value)
            for name, value in values.items()
            if value is not None
        }

    def others(self) -> tuple[str, ...]:
        """Return the heavy processes running now outside this process's own tree."""
        listed = self.shell.read("ps", "-Ao", "pid=,ppid=,command=", check=False)
        parents: dict[int, int] = {}
        commands: dict[int, str] = {}
        for line in listed.splitlines():
            fields = line.split(None, 2)
            if len(fields) == 3 and fields[0].isdigit() and fields[1].isdigit():  # noqa: PLR2004
                parents[int(fields[0])] = int(fields[1])
                commands[int(fields[0])] = fields[2]
        ours = {os.getpid()}
        grown = True
        while grown:
            children = {pid for pid, parent in parents.items() if parent in ours} - ours
            ours |= children
            grown = bool(children)
        return tuple(
            f"{pid} {command[:160]}"
            for pid, command in sorted(commands.items())
            if pid not in ours and self.HEAVY.search(command)
        )

    def prepare(self, flags: dict[str, str], *, traced: bool) -> dict[str, str]:
        """Build what the race loads: the package, its WASM artifact, and the engine's module.

        A traced run builds the artifact with function names, so its profile can name them.
        Returns the environment naming what it built outside `dist`: the heap-counting module,
        when embedded-heap races.
        """
        workspace = self.workspace
        self.shell.run(workspace.vp, "pack", cwd=workspace.package)
        build = Build(workspace, self.shell, self.output)
        artifact = build.wasm(names=traced)
        if traced:
            # The names build lands outside `dist`, so a traced run would otherwise profile
            # whatever module `dist` last held, without its names.
            served = workspace.package / "dist/wasm"
            served.mkdir(parents=True, exist_ok=True)
            for name in ("index.wasm", "memory.json"):
                shutil.copyfile(artifact.parent / name, served / name)
        subjects = flags.get("EMBEDDED_LINEAR_SUBJECTS", Subject.LSM_ENGINE).split(",")
        if Subject.LSM_ENGINE in subjects:
            build.lsm()
        if Subject.EMBEDDED_HEAP not in subjects:
            return {}
        return {"EMBEDDED_LINEAR_HEAP": str(build.wasm(heap=True).parent)}
