import contextlib
from enum import StrEnum
import json
import os
from pathlib import Path
import re
import shutil
import time
from typing import TYPE_CHECKING, Annotated, ClassVar
import uuid

import typer

from tool.bench.functions import Functions
from tool.bench.linear import Linear
from tool.bench.merge import Merge
from tool.bench.profile import Profile
from tool.bench.revisions import Revisions
from tool.bench.traces import Traces
from tool.commands.build import Build
from tool.core.backend import Backend
from tool.core.command import Command
from tool.core.error import FailureError

if TYPE_CHECKING:
    from collections.abc import Iterator


class Race(StrEnum):
    """What `tool bench` races: stores on Linear data, or merge engines on editing traces."""

    LINEAR = "linear"
    MERGE = "merge"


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


class Venue(StrEnum):
    """What a Node race runs beside: the store alone, or a private local Convex backend."""

    DEVICE = "device"
    BACKEND = "backend"

    def check(self, host: Host) -> None:
        """Refuse a backend venue anywhere but the Node addon."""
        if self is Venue.BACKEND and host is not Host.NODE:
            raise FailureError(what="tool bench --venue backend", detail="it runs on --host node")


class Browser(StrEnum):
    CHROMIUM = "chromium"
    WEBKIT = "webkit"
    FIREFOX = "firefox"


class Bench(Command):
    name = "bench"
    summary = "Race the embedded store on Linear data, or the merge engine on editing traces."
    panel = "Measure"
    greedy = ("--scales", "--subjects", "--browsers", "--workloads", "--traces")
    examples = (
        ("tool bench --scales 1000 --browsers chromium", "a quick race, every subject"),
        ("tool bench --subjects embedded indexeddb", "two subjects, both browsers"),
        ("tool bench --host node --scales 1000", "the embedded store on the Node addon"),
        (
            "tool bench --host node --workloads load hydrate",
            "one Node process per workload, so each maxRSS is its own",
        ),
        (
            "tool bench --host node --venue backend --scales 200",
            "replication against a private local backend",
        ),
        (
            "tool bench --race merge",
            "editing traces through each merge engine, native and Chromium",
        ),
        (
            "tool bench --race merge --host node --traces sveltecomponent",
            "one trace, native only",
        ),
    )
    TRACE_TOP = 25
    # The workloads after load, in the order `Race.WORKLOADS` (bench/linear/measure.ts) runs them.
    WORKLOADS: ClassVar[tuple[str, ...]] = (
        "first-list",
        "hydrate",
        "list",
        "filter",
        "point",
        "detail",
        "write",
        "text",
        "items",
        "files",
    )
    # The workloads of the backend venue, in the order it runs them (bench/replication.ts).
    REPLICATION: ClassVar[tuple[str, ...]] = (
        "remote-edits",
        "remote-edits-hidden",
        "catch-up",
        "push",
        "push-refused",
    )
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
                    "Where to race: browsers, or Node processes running the embedded store on the "
                    "addon, one a workload so each maxRSS is that workload's (browsers and trace "
                    "apply to browsers only; embedded-heap names the addon counting its heap)."
                ),
            ),
        ] = Host.BROWSER,
        workloads: Annotated[
            list[str] | None,
            typer.Option(
                metavar="WORKLOAD...",
                help=(
                    "The workloads to measure after load: first-list, hydrate, list, filter, "
                    "point, detail, write, text, items, files; with --venue backend, "
                    "remote-edits, remote-edits-hidden, catch-up, push and push-refused."
                ),
                show_default="all",
            ),
        ] = None,
        race: Annotated[
            Race,
            typer.Option(
                help=(
                    "What to race: stores on Linear data, or merge engines on editing traces "
                    "(merge: our engine beside Diamond Types, Loro, Yjs and Automerge, natively "
                    "and then in each of --browsers, Chromium by default, unless --host node)."
                ),
            ),
        ] = Race.LINEAR,
        traces: Annotated[
            list[str] | None,
            typer.Option(
                metavar="TRACE...",
                help="The editing traces a merge race replays.",
                show_default="automerge-paper seph-blog1 rustcode sveltecomponent",
            ),
        ] = None,
        venue: Annotated[
            Venue,
            typer.Option(
                help=(
                    "What a Node race runs beside: the store alone (device), or a private local "
                    "Convex backend on free ports the bench's application is deployed to, which "
                    "the replication workloads measure against and which is stopped when they end "
                    "(backend; scales are notes, default 200)."
                ),
            ),
        ] = Venue.DEVICE,
    ) -> None:
        """Race the stores on Linear-shaped data in each browser, then show the reports."""
        if race is Race.MERGE:
            self.merge(
                (out or self.workspace.scratch / "bench/merge").resolve(),
                tuple(traces or Traces.DIGESTS),
                browsers=[] if host is Host.NODE else browsers or [Browser.CHROMIUM],
            )
            return
        prefix = (out or self.workspace.scratch / "bench/linear").resolve()
        venue.check(host)
        if host is Host.NODE:
            if trace is not None:
                raise FailureError(what="tool bench --host node", detail="traces are Chromium's")
            self.native(
                venue,
                prefix,
                operations=operations,
                batch=batch,
                scales=scales,
                workloads=workloads,
                heap=Subject.EMBEDDED_HEAP in (subjects or ()),
            )
            return
        flags = self.flags(
            EMBEDDED_LINEAR_SCALES=scales,
            EMBEDDED_LINEAR_OPERATIONS=operations,
            EMBEDDED_LINEAR_BATCH=batch,
            EMBEDDED_LINEAR_SUBJECTS=subjects,
            EMBEDDED_LINEAR_OUT=str(prefix),
            EMBEDDED_LINEAR_TRACE=str(trace.resolve()) if trace else None,
            EMBEDDED_LINEAR_WORKLOADS=workloads,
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

    def native(  # noqa: PLR0913 -- the options a Node race reads
        self,
        venue: Venue,
        prefix: Path,
        *,
        operations: int | None,
        batch: int | None,
        scales: list[int] | None,
        workloads: list[str] | None,
        heap: bool,
    ) -> None:
        """Race on the Node addon: the store alone, or replicating with a private backend."""
        if venue is Venue.BACKEND:
            self.backend(
                self.flags(EMBEDDED_LINEAR_OPERATIONS=operations, EMBEDDED_LINEAR_OUT=str(prefix)),
                prefix,
                scales=scales or [200],
                workloads=workloads,
                heap=heap,
            )
            return
        self.node(
            self.flags(
                EMBEDDED_LINEAR_OPERATIONS=operations,
                EMBEDDED_LINEAR_BATCH=batch,
                EMBEDDED_LINEAR_OUT=str(prefix),
            ),
            prefix,
            scales=scales or [10_000, 100_000],
            workloads=workloads,
            heap=heap,
        )

    def node(
        self,
        flags: dict[str, str],
        prefix: Path,
        *,
        scales: list[int],
        workloads: list[str] | None,
        heap: bool,
    ) -> None:
        """Race the embedded store in Node processes on the addon, then show the report.

        Each scale loads in a process of its own, then each workload runs in its own over the
        store the load left, so every row's `maxRss` is its phase's alone. The race is built as an
        application's server build is, through the embedded plugin (`bench/node.config.ts`), and
        loads the addon `tool build native` wrote, or with `heap` the one counting its heap.
        """
        workspace = self.workspace
        self.shell.run(workspace.vp, "pack", cwd=workspace.package)
        build = Build(workspace, self.shell, self.output)
        addon = build.native(heap=heap)
        self.shell.run(
            workspace.vp,
            "build",
            "--config",
            "bench/node.config.ts",
            cwd=workspace.package,
        )
        stores = workspace.scratch / "bench/linear-node"
        shutil.rmtree(stores, ignore_errors=True)
        stores.mkdir(parents=True)
        runner = workspace.package / "node_modules/.cache/linear-node-build/node.mjs"
        env = {
            **workspace.environment(),
            **flags,
            "CONVEX_EMBEDDED_NATIVE": str(addon),
            "EMBEDDED_LINEAR_STORES": str(stores),
            "EMBEDDED_LINEAR_RUN": uuid.uuid4().hex[:8],
            **({"EMBEDDED_LINEAR_HEAP": "1"} if heap else {}),
        }
        before = self.others()
        written: list[Path] = []
        for scale in scales:
            for phase in ("load", *(workloads or self.WORKLOADS)):
                self.shell.run(
                    "node",
                    str(runner),
                    cwd=workspace.package,
                    env={
                        **env,
                        "EMBEDDED_LINEAR_SCALES": str(scale),
                        "EMBEDDED_LINEAR_PHASE": phase,
                    },
                )
                written.append(prefix.with_name(f"{prefix.name}.node.{scale}.{phase}.json"))
        shutil.rmtree(stores, ignore_errors=True)
        rows = [row for path in written for row in self.rows(path)]
        prefix.with_name(f"{prefix.name}.node.json").write_text(
            json.dumps({"browser": "node", "rows": rows}, indent=2),
        )
        self.show(prefix, "node")
        self.quiet(before)

    def merge(self, prefix: Path, names: tuple[str, ...], *, browsers: list[Browser]) -> None:
        """Replay editing traces through each merge engine natively, then in each browser.

        The native race is one process linking every engine (`crates/race/examples/race.rs`); a
        browser race loads our engine's module and the engines' published packages
        (`bench/merge.ts`). Each writes PREFIX.HOST.json, shown as a table.
        """
        workspace = self.workspace
        traces = Traces.open(self.shell, workspace.scratch / "bench/traces", names)
        build = Build(workspace, self.shell, self.output)
        before = self.others()
        hosts = ["native"]
        self.shell.run(
            build.race_native(),
            prefix.with_name(f"{prefix.name}.native.json"),
            *traces.paths,
        )
        if browsers:
            build.race()
        for browser in browsers:
            self.shell.run(
                workspace.vp,
                "test",
                "run",
                "--config",
                "bench/vite.config.ts",
                "--project",
                f"merge-{browser}",
                "--disableConsoleIntercept",
                cwd=workspace.package,
                env={
                    **workspace.environment(),
                    "EMBEDDED_MERGE_TRACES": ",".join(str(path) for path in traces.paths),
                    "EMBEDDED_MERGE_OUT": str(prefix),
                },
            )
            hosts.append(browser.value)
        for host in hosts:
            report = Merge.open(prefix.with_name(f"{prefix.name}.{host}.json"))
            if report is None:
                raise FailureError(what=f"the {host} merge race", detail="it wrote no report")
            self.output.table(report.table())
        self.output.result()
        self.quiet(before)

    def backend(
        self,
        flags: dict[str, str],
        prefix: Path,
        *,
        scales: list[int],
        workloads: list[str] | None,
        heap: bool,
    ) -> None:
        """Measure replication against a private local backend, then show the report.

        The backend runs on free ports with a key of its own, never the shared dev deployment;
        the bench's application is deployed to it, each workload runs in a Node process of its
        own over notes of a run of its own, and the backend is stopped when they end.
        """
        names = workloads or list(self.REPLICATION)
        unknown = [name for name in names if name not in self.REPLICATION]
        if unknown:
            raise FailureError(
                what="tool bench --venue backend",
                detail=(
                    f"unknown workloads {', '.join(unknown)}; one of {', '.join(self.REPLICATION)}"
                ),
            )
        workspace = self.workspace
        self.shell.run(workspace.vp, "pack", cwd=workspace.package)
        addon = Build(workspace, self.shell, self.output).native(heap=heap)
        self.shell.run(
            workspace.vp,
            "build",
            "--config",
            "bench/node.config.ts",
            cwd=workspace.package,
        )
        stores = workspace.scratch / "bench/replication"
        shutil.rmtree(stores, ignore_errors=True)
        stores.mkdir(parents=True)
        before = self.others()
        functions = prefix.with_name(f"{prefix.name}.backend.functions.jsonl")
        with (
            Backend.open(workspace, self.shell, f"bench-{os.getpid()}") as backend,
            self.deployed(backend) as project,
            self.logged(backend, project, functions),
        ):
            env = {
                **workspace.environment(),
                **flags,
                "CONVEX_EMBEDDED_NATIVE": str(addon),
                "EMBEDDED_LINEAR_STORES": str(stores),
                "EMBEDDED_BENCH_URL": backend.url,
                **({"EMBEDDED_LINEAR_HEAP": "1"} if heap else {}),
            }
            written, windows, revisions = self.replicate(backend, env, prefix, scales, names)
        stats = Functions.open(functions, windows, revisions)
        prefix.with_name(f"{prefix.name}.backend.functions.json").write_text(
            json.dumps(stats.report(), indent=2),
        )
        shutil.rmtree(stores, ignore_errors=True)
        rows = [row for path in written for row in self.rows(path)]
        prefix.with_name(f"{prefix.name}.backend.json").write_text(
            json.dumps({"browser": "node", "rows": rows}, indent=2),
        )
        self.show(prefix, "backend")
        self.output.table(stats.table())
        self.quiet(before)

    def replicate(
        self,
        backend: Backend,
        env: dict[str, str],
        prefix: Path,
        scales: list[int],
        names: list[str],
    ) -> tuple[list[Path], list[tuple[str, float, float]], dict[str, dict[str, int]]]:
        """Run each workload at each scale; return their reports, timed parts and revisions."""
        workspace = self.workspace
        runner = workspace.package / "node_modules/.cache/linear-node-build/replication.mjs"
        written: list[Path] = []
        windows: list[tuple[str, float, float]] = []
        revisions: dict[str, dict[str, int]] = {}
        for scale in scales:
            for workload in names:
                counted = Revisions.read(backend.database)
                started = time.time()
                self.shell.run(
                    "node",
                    str(runner),
                    cwd=workspace.package,
                    env={
                        **env,
                        "EMBEDDED_LINEAR_SCALES": str(scale),
                        "EMBEDDED_LINEAR_PHASE": workload,
                    },
                )
                name = f"{scale} {workload}"
                report = prefix.with_name(f"{prefix.name}.backend.{scale}.{workload}.json")
                windows.append((name, *self.timed(report, (started, time.time()))))
                revisions[name] = Revisions.read(backend.database).since(counted)
                written.append(report)
        return written, windows, revisions

    @contextlib.contextmanager
    def logged(self, backend: Backend, project: Path, path: Path) -> Iterator[None]:
        """Stream every execution `backend` completes to `path`, as JSON lines, while open."""
        path.unlink(missing_ok=True)
        logs = self.shell.at(project).spawn(
            self.workspace.bin("convex"),
            "logs",
            "--jsonl",
            "--success",
            log=path,
            env=backend.env,
        )
        try:
            yield
        finally:
            # The CLI streams what the backend logged; the last runs' lines land meanwhile.
            time.sleep(Functions.SETTLE)
            logs.terminate()
            logs.wait()

    @contextlib.contextmanager
    def deployed(self, backend: Backend) -> Iterator[Path]:
        """Deploy the bench's application to `backend`, from a project of its own, held open.

        The bench's functions are no project's, so a throwaway one names their directory. It sits
        in the package's build cache, as the bench's builds do, so the Convex CLI bundles them with
        the package's own install, and it writes nothing into the checkout's tracked files. It
        stays while the race runs, the directory the CLI streams the backend's logs from.
        """
        workspace = self.workspace
        project = workspace.package / "node_modules/.cache/linear-backend-app"
        shutil.rmtree(project, ignore_errors=True)
        project.mkdir(parents=True)
        try:
            (project / "package.json").write_text(
                json.dumps({"private": True, "dependencies": {"convex": "*"}}),
            )
            functions = workspace.package / "bench/linear/convex"
            (project / "convex.json").write_text(
                json.dumps({"functions": str(functions.relative_to(project, walk_up=True))}),
            )
            self.shell.run(
                workspace.bin("convex"),
                "dev",
                "--once",
                "--typecheck",
                "disable",
                "--codegen",
                "disable",
                cwd=project,
                env=backend.env,
            )
            yield project
        finally:
            shutil.rmtree(project, ignore_errors=True)

    @staticmethod
    def timed(path: Path, ran: tuple[float, float]) -> tuple[float, float]:
        """Return a workload's timed part in epoch seconds, else its whole process (`ran`)."""
        try:
            first, last = json.loads(path.read_text())["timed"]
            return float(first), float(last)
        except OSError, KeyError, TypeError, ValueError:
            return ran

    @staticmethod
    def rows(path: Path) -> list[object]:
        """Return the rows one phase's process wrote, or none when it wrote no report."""
        report = Linear.open(path)
        return [] if report is None else list(report.rows)

    def show(self, prefix: Path, name: str) -> None:
        """Show the report the race in `name` wrote: its timings, then its memory."""
        report = Linear.open(prefix.with_name(f"{prefix.name}.{name}.json"))
        if report is None:
            raise FailureError(what=f"the {name} race", detail="it wrote no report")
        self.output.table(report.table())
        memory = report.memory()
        if memory is not None:
            self.output.table(memory)
        for refusal in report.refusals():
            self.output.result(f"refused on purpose: {refusal}")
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
