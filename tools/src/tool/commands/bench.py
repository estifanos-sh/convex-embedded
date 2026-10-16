import contextlib
from dataclasses import dataclass
from enum import StrEnum
from functools import cached_property
import json
import os
from pathlib import Path
import random
import re
import shutil
import socket
import time
from typing import TYPE_CHECKING, Annotated, ClassVar
import uuid

import typer

from tool.bench.checks import Checks
from tool.bench.cost import Cost
from tool.bench.engine import Engine
from tool.bench.fields import Fields
from tool.bench.functions import Functions
from tool.bench.kinds import Kinds
from tool.bench.linear import Linear
from tool.bench.merge import Merge
from tool.bench.parity import Parity
from tool.bench.profile import Profile
from tool.bench.provenance import Provenance
from tool.bench.quiet import Monitor
from tool.bench.revisions import Revisions
from tool.bench.runs import Runs, Schedule
from tool.bench.target import Target
from tool.bench.traces import Traces
from tool.commands.build import Build
from tool.commands.dev import Dev
from tool.core.backend import Backend
from tool.core.checkout import Checkout
from tool.core.command import Command
from tool.core.deployments import Deployments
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
    HAND_ORACLE = "hand-oracle"
    LSM_ENGINE = "lsm-engine"
    TURSO = "turso"


class Host(StrEnum):
    """Where the race runs: browsers, or a Node process on the addon."""

    BROWSER = "browser"
    NODE = "node"


class Venue(StrEnum):
    """What a Node race runs beside: the store, a private local backend or the dev deployment."""

    DEVICE = "device"
    BACKEND = "backend"
    DEV = "dev"

    def check(self, host: Host) -> None:
        """Refuse a backend venue anywhere but the Node addon."""
        if self is not Venue.DEVICE and host is not Host.NODE:
            raise FailureError(what=f"tool bench --venue {self}", detail="it runs on --host node")


class Browser(StrEnum):
    CHROMIUM = "chromium"
    WEBKIT = "webkit"
    FIREFOX = "firefox"


@dataclass(frozen=True, slots=True)
class Replicated:
    """What the backend venue's workloads left: reports, timed parts, revisions, red checks."""

    written: list[Path]
    windows: list[tuple[str, float, float]]
    revisions: dict[str, dict[str, int]]
    red: list[str]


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
        "hydrate",
        "list",
        "filter",
        "point",
        "detail",
        "write",
        "text",
        "items",
        "page",
        "files",
    )
    # The product checks (bench/checks.ts), each red until the rebuild's protocol carries it, and
    # beside them any `typists-N` or `typists-N-fields-F`.
    CHECKS: ClassVar[tuple[str, ...]] = (
        "converge",
        "head",
        "refuse",
        "split",
        "install",
        "fields",
        "drain",
        "drain-text",
        "late",
        "hosted",
        "hosted-read",
        "kinds",
        "revisions",
        "search",
        "files",
        "pins",
        "parts",
        "unread",
        "reclaim",
        "held",
        "collect",
        "typists-2",
        "typists-10",
        "typists-10-fields-5",
    )
    TYPISTS: ClassVar[re.Pattern[str]] = re.compile(r"typists-[1-9]\d*(-fields-[1-9]\d*)?")
    # The workloads of the backend venue, in the order it runs them (bench/replication.ts).
    REPLICATION: ClassVar[tuple[str, ...]] = (
        "remote-edits",
        "remote-edits-hidden",
        "catch-up",
        "push",
        "push-refused",
        "keystrokes",
        "text-catch-up",
        *CHECKS,
    )
    # The embedded-only field and file workloads, which a browser race runs once.
    FEATURES: ClassVar[frozenset[str]] = frozenset({"text", "items", "page", "files"})
    # The subjects a race runs when none is named: the stores it ranks, and the hand-coded oracle.
    SUBJECTS: ClassVar[tuple[Subject, ...]] = (
        Subject.EMBEDDED,
        Subject.INDEXEDDB,
        Subject.LSM_ENGINE,
        Subject.TURSO,
        Subject.HAND_ORACLE,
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
                    "server's and embedded-heap the production build counting its heap (built "
                    "with tool build wasm --heap), both diagnostics; turso is Turso's published "
                    "browser build; hand-oracle the hand-coded workload oracle, never ranked."
                ),
                show_default="embedded indexeddb lsm-engine turso hand-oracle",
            ),
        ] = None,
        trials: Annotated[
            int,
            typer.Option(
                min=1,
                help=(
                    "Browser trials: each runs every subject once more, in an order of its own; "
                    "tables show the median and the spread across trials."
                ),
            ),
        ] = 3,
        seed: Annotated[
            int | None,
            typer.Option(
                help="The seed the trials' subject orders are drawn from.",
                show_default="random",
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
                    "The workloads to measure after load: hydrate, list, filter, "
                    "point, detail, write, text, items, files; with --venue backend, "
                    "remote-edits, remote-edits-hidden, catch-up, push and push-refused, the "
                    "product checks (converge, head, refuse, split, install, fields, drain, "
                    "drain-text, late, hosted, hosted-read, kinds, search, files, pins, parts, "
                    "unread, reclaim, held, collect, typists-N, typists-N-fields-F)."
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
                    "(backend; scales are notes, default 200), or the shared cloud dev deployment, "
                    "under its lease, wiped, given the bench's application, then wiped and given "
                    "main's again (dev)."
                ),
            ),
        ] = Venue.DEVICE,
    ) -> None:
        """Race the stores on Linear-shaped data in each browser, then show the reports."""
        if race is Race.MERGE:
            self.merge(
                (out or self.workspace.scratch / "bench/merge").resolve(),
                tuple(traces or Traces.SOURCES),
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
        self.browsers(
            prefix,
            flags=self.flags(
                EMBEDDED_LINEAR_OPERATIONS=operations,
                EMBEDDED_LINEAR_BATCH=batch,
                EMBEDDED_LINEAR_TRACE=str(trace.resolve()) if trace else None,
                EMBEDDED_LINEAR_WORKLOADS=workloads,
            ),
            subjects=[subject.value for subject in subjects or self.SUBJECTS],
            names=[browser.value for browser in browsers or (Browser.CHROMIUM, Browser.WEBKIT)],
            schedule=Schedule.draw(
                [subject.value for subject in subjects or self.SUBJECTS],
                trials,
                random.SystemRandom().randrange(2**31) if seed is None else seed,
            ),
            scales=scales or [10_000, 100_000],
        )
        if trace is not None:
            for path in sorted(trace.glob("*.json")):
                self.output.result(Profile.open(path).render(self.TRACE_TOP))

    def browsers(  # noqa: PLR0913 -- what one browser race reads
        self,
        prefix: Path,
        *,
        flags: dict[str, str],
        subjects: list[str],
        names: list[str],
        schedule: Schedule,
        scales: list[int],
    ) -> None:
        """Race the subjects in each browser, every run in a browser process of its own.

        Each trial runs every subject once, in the trial's own order, at each scale in a fresh
        profile: one process opens it cold, loads it and runs the workloads, and a second reopens
        the store it left. A monitor samples the machine throughout each run, and a run that was
        not quiet is kept and marked invalid. Each browser's report is PREFIX.BROWSER.json.
        """
        flags |= self.prepare(subjects, traced="EMBEDDED_LINEAR_TRACE" in flags)
        provenance = Provenance.open(self.shell, self.workspace, flags)
        header = {
            "seed": schedule.seed,
            "orders": schedule.orders,
            "provenance": provenance.encode(),
        }
        for browser in names:
            runs = Runs(browser)
            for trial, order in enumerate(schedule.orders):
                for subject in order:
                    for scale in scales:
                        # The field and file workloads are unranked diagnostics that read none of
                        # the Linear data: they run once, in the first trial at the first scale.
                        once = trial == 0 and scale == scales[0]
                        self.pair(
                            runs,
                            flags | ({} if once else self.ranked(flags)),
                            (browser, trial, subject, scale),
                        )
                        flags["EMBEDDED_LINEAR_PREBUILT"] = "1"
            runs.write(prefix.with_name(f"{prefix.name}.{browser}.json"), header)
        failed = [failure for browser in names for failure in self.show(prefix, browser)]
        if failed:
            raise FailureError(what="the Linear bench", detail="\n".join(failed))

    def ranked(self, flags: dict[str, str]) -> dict[str, str]:
        """Return the workloads option without the field and file workloads."""
        named = flags.get("EMBEDDED_LINEAR_WORKLOADS")
        wanted = self.WORKLOADS if named is None else tuple(named.split(","))
        kept = [name for name in wanted if name not in self.FEATURES]
        return {"EMBEDDED_LINEAR_WORKLOADS": ",".join(kept) or "none"}

    def pair(self, runs: Runs, flags: dict[str, str], run: tuple[str, int, str, int]) -> None:
        """One subject at one scale: a cold run in a fresh profile, then its restart."""
        browser, trial, subject, scale = run
        identity = uuid.uuid4().hex[:8]
        # One port for both processes: the page's origin, and so its storage, is the port's.
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = str(probe.getsockname()[1])
        reports = self.workspace.scratch / "bench/runs"
        reports.mkdir(parents=True, exist_ok=True)
        with self.workspace.temporary(f"bench-{browser}-") as profile:
            for mode in ("run", "restart"):
                out = reports / f"{browser}.{trial}.{subject}.{scale}.{mode}"
                written = out.with_name(f"{out.name}.json")
                written.unlink(missing_ok=True)
                env = {
                    **self.workspace.environment(),
                    **flags,
                    "EMBEDDED_LINEAR_SUBJECTS": subject,
                    "EMBEDDED_LINEAR_SCALES": str(scale),
                    "EMBEDDED_LINEAR_MODE": mode,
                    "EMBEDDED_LINEAR_ID": identity,
                    "EMBEDDED_LINEAR_PROFILE": profile,
                    "EMBEDDED_LINEAR_PORT": port,
                    "EMBEDDED_LINEAR_OUT": str(out),
                }
                with Monitor(self.shell, ours=self.ours) as monitor:
                    code = self.vitest(f"linear-{browser}", env)
                runs.add(
                    written,
                    trial=trial,
                    subject=subject,
                    mode=mode,
                    verdict=monitor.verdict,
                    code=code,
                )
                if code != 0:
                    return

    def vitest(self, project: str, env: dict[str, str]) -> int:
        return self.shell.run(
            self.workspace.vp,
            "test",
            "run",
            "--config",
            "bench/vite.config.ts",
            "--project",
            project,
            "--disableConsoleIntercept",
            cwd=self.workspace.package,
            env=env,
            check=False,
        )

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
        if venue is not Venue.DEVICE:
            self.backend(
                self.flags(EMBEDDED_LINEAR_OPERATIONS=operations, EMBEDDED_LINEAR_OUT=str(prefix)),
                prefix,
                venue=venue,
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
            # Reads before writes, as `Race.WORKLOADS` orders them, so the oracle of each
            # process knows every write the store holds.
            wanted = [name for name in self.WORKLOADS if workloads is None or name in workloads]
            for phase in ("load", *wanted):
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
        reports = [report for path in written if (report := Linear.open(path)) is not None]
        prefix.with_name(f"{prefix.name}.node.json").write_text(
            json.dumps(
                {
                    "browser": "node",
                    "certificates": {
                        name: value
                        for report in reports
                        for name, value in report.certificates.items()
                    },
                    "rows": [row for report in reports for row in report.rows],
                    "checks": [check for report in reports for check in report.checks],
                },
                indent=2,
            ),
        )
        failed = self.show(prefix, "node")
        self.quiet(before)
        if failed:
            raise FailureError(what="the Node race", detail="\n".join(failed))

    # Histories the parity harness generates: (seed, events, writers), writers editing apart and
    # catching up with the head or each other at random, inserting into shared gaps.
    HISTORIES: ClassVar[tuple[tuple[int, int, int], ...]] = tuple(
        (seed, 1_000 + seed * 397 % 5_000, seed % 7 + 2) for seed in range(10, 50)
    )

    # The v2 engine's parity configurations (G14): (writers, in flight, whether the named traces
    # run too). Every configuration replays the generated histories; the traces, at most a few
    # hundred thousand records each, run at the in-flight depth the spike's gate 3 measured most.
    ENGINES: ClassVar[tuple[tuple[int, int, bool], ...]] = (
        (10, 8, True),
        (10, 1, False),
        (10, 64, False),
    )

    def merge(self, prefix: Path, names: tuple[str, ...], *, browsers: list[Browser]) -> None:
        """Replay editing traces through each merge engine natively, then in each browser.

        The native race is one process linking every engine (`crates/race/examples/race.rs`); a
        browser race loads our engine's module and the engines' published packages
        (`bench/merge.ts`). Each writes PREFIX.HOST.json, shown as a table. Between them the
        walker's two ports are held to one output (`Bench.parity`) and its replay cost on V8 is
        fitted (`Bench.cost`).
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
        runner = self.walker()
        self.parity(build.walker(), build.walker_wasm(), runner, traces, prefix)
        self.engine(build.walker(), build.walker_wasm(), runner, traces, prefix)
        self.kinds(build.kinds(), runner, prefix)
        self.shell.run("node", runner, "cost", prefix.with_name(f"{prefix.name}.cost.json"))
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
        cost = Cost.open(prefix.with_name(f"{prefix.name}.cost.json"))
        if cost is None:
            raise FailureError(what="the walker's cost calibration", detail="it wrote no report")
        self.output.table(cost.table())
        self.output.table(cost.bounds())
        self.output.result()
        self.quiet(before)

    def walker(self) -> Path:
        """Bundle the walker's TypeScript parity runner and cost calibration for Node."""
        workspace = self.workspace
        self.shell.run(
            workspace.vp,
            "build",
            "--config",
            "bench/walker.config.ts",
            cwd=workspace.package,
        )
        return workspace.package / "node_modules/.cache/walker-build/walker.mjs"

    def parity(
        self,
        harness: Path,
        wasm: Path,
        runner: Path,
        traces: Traces,
        prefix: Path,
    ) -> None:
        """Hold the walker's ports to one output, failing on any part.

        The ports are the Rust harness built natively and for WebAssembly (`wasm`, run under
        Node's WASI by `runner`) and the TypeScript one. On every trace, and as text and as a list
        on generated histories, each port replays from nothing and renders earlier versions from
        the head; the traces the ports part on are named.
        """
        histories = self.workspace.scratch / "bench/histories"
        histories.mkdir(parents=True, exist_ok=True)
        generated: list[Path] = []
        for seed, events, writers in self.HISTORIES:
            history = histories / f"seed-{seed}.json"
            if not history.exists():
                self.shell.run(harness, "generate", str(seed), str(events), str(writers), history)
            generated.append(history)
        runs = (
            ("text", (), (*traces.paths, *generated)),
            ("list", ("--list",), tuple(generated)),
        )
        failures: list[str] = []
        for mode, flags, paths in runs:
            rust = self.shell.read(harness, "replay", *flags, *paths)
            webassembly = self.shell.read(
                "node",
                "--no-warnings",
                runner,
                "wasi",
                wasm,
                "replay",
                *flags,
                *paths,
            )
            typescript = self.shell.read("node", runner, "replay", *flags, *paths)
            prefix.with_name(f"{prefix.name}.parity.{mode}.jsonl").write_text(
                rust + webassembly + typescript,
            )
            parity = Parity.decode(mode, rust, webassembly, typescript)
            self.output.table(parity.table(str(histories)))
            failures.extend(f"{mode} {trace}" for trace in parity.failures)
        if failures:
            raise FailureError(
                what="the walker's parity",
                detail=f"its ports part on {', '.join(failures)}",
            )

    def engine(
        self,
        harness: Path,
        wasm: Path,
        runner: Path,
        traces: Traces,
        prefix: Path,
    ) -> None:
        """Hold the v2 engine's ports to one output (G14), failing on any part.

        Each port types every trace and generated history as records of `writers` devices with
        `k` in flight (`Bench.ENGINES`), placed at the head and learned by every device, and prints
        the entries' canonical op digest, the text and view root, and whether every device
        converged; the traces they part on are named. Each configuration then types the generated
        histories into a rich text, marking spans as it goes (`v2 rich`).
        """
        histories = self.workspace.scratch / "bench/histories"
        generated = [histories / f"seed-{seed}.json" for seed, _, _ in self.HISTORIES]
        failures: list[str] = []
        runs = [
            (f"{writers} writers, {k} in flight", ("v2", str(writers), str(k)), named)
            for writers, k, named in self.ENGINES
        ] + [
            (f"rich, {writers} writers, {k} in flight", ("v2", "rich", str(writers), str(k)), False)
            for writers, k, _ in self.ENGINES
        ]
        for config, flags, named in runs:
            paths = (*traces.paths, *generated) if named else tuple(generated)
            rust = self.shell.read(harness, *flags, *paths)
            webassembly = self.shell.read(
                "node",
                "--no-warnings",
                runner,
                "wasi",
                wasm,
                *flags,
                *paths,
            )
            typescript = self.shell.read("node", runner, *flags, *paths)
            prefix.with_name(f"{prefix.name}.engine.{'.'.join(flags[1:])}.jsonl").write_text(
                rust + webassembly + typescript,
            )
            engine = Engine.decode(config, rust, webassembly, typescript)
            self.output.table(engine.table(str(histories)))
            failures.extend(f"{config}: {trace}" for trace in engine.failures)
        if failures:
            raise FailureError(
                what="the v2 engine's parity",
                detail=f"its ports part on {', '.join(failures)}",
            )

    def kinds(self, harness: Path, runner: Path, prefix: Path) -> None:
        """Hold model A's kinds ports to one trace over concurrent histories, failing on any part.

        The Rust harness writes each schema's histories (two to eight writers authoring, pushing
        and catching up at random, some pushes run by a handler that writes otherwise); both ports
        run them, and every line they print (record and entry bytes, roots) must match, and every
        device must converge on the deployment's root. Then both ports run every non-text history
        with the v2 field beside the deployment (`Fields`), line by line, its gates clean.
        """
        histories = self.workspace.scratch / "bench/kinds"
        histories.mkdir(parents=True, exist_ok=True)
        paths: list[Path] = []
        for schema in Kinds.SCHEMAS:
            for seed, steps, writers in Kinds.HISTORIES:
                history = histories / f"{schema}-{seed}.json"
                if not history.exists():
                    self.shell.run(
                        harness,
                        "script",
                        schema,
                        str(seed),
                        str(steps),
                        str(writers),
                        history,
                    )
                paths.append(history)
        rust = self.shell.read(harness, "run", *paths, check=False)
        typescript = self.shell.read("node", runner, "kinds", "run", *paths, check=False)
        prefix.with_name(f"{prefix.name}.kinds.txt").write_text(rust)
        kinds = Kinds.decode(rust, typescript)
        self.output.table(kinds.table())
        if kinds.failures:
            raise FailureError(
                what="model A's kinds parity",
                detail=f"its ports part or do not converge on {', '.join(kinds.failures)}",
            )
        held = [path for path in paths if path.name.rsplit("-", 1)[0] in Fields.SCHEMAS]
        rust = self.shell.read(harness, "v2", *held, check=False)
        typescript = self.shell.read("node", runner, "kinds", "v2", *held, check=False)
        prefix.with_name(f"{prefix.name}.fields.txt").write_text(rust)
        fields = Fields.decode(rust, typescript)
        self.output.table(fields.table())
        if fields.failures:
            raise FailureError(
                what="the v2 field's kinds parity",
                detail=f"its ports part or a gate fails on {', '.join(fields.failures)}",
            )

    def backend(  # noqa: PLR0913 -- the options a backend race reads
        self,
        flags: dict[str, str],
        prefix: Path,
        *,
        venue: Venue,
        scales: list[int],
        workloads: list[str] | None,
        heap: bool,
    ) -> None:
        """Measure replication against a backend, then show the report.

        The backend venue runs a private local backend on free ports with a key of its own, never
        the shared dev deployment; the dev venue runs on the shared one under its lease
        (`target`). The bench's application is deployed to it, and each workload runs in a Node
        process of its own over notes of a run of its own.
        """
        names = workloads or list(self.REPLICATION)
        unknown = [
            name
            for name in names
            if name not in self.REPLICATION and not self.TYPISTS.fullmatch(name)
        ]
        if unknown:
            raise FailureError(
                what="tool bench --venue backend",
                detail=(
                    f"unknown workloads {', '.join(unknown)}; one of {', '.join(self.REPLICATION)}"
                ),
            )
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
        stores = workspace.scratch / "bench/replication"
        shutil.rmtree(stores, ignore_errors=True)
        stores.mkdir(parents=True)
        before = self.others()
        functions = prefix.with_name(f"{prefix.name}.backend.functions.jsonl")
        with (
            self.target(venue) as target,
            self.deployed(target) as project,
            self.logged(target, project, functions),
        ):
            env = {
                **workspace.environment(),
                **flags,
                "CONVEX_EMBEDDED_NATIVE": str(addon),
                "EMBEDDED_LINEAR_STORES": str(stores),
                "EMBEDDED_BENCH_URL": target.url,
                **({"EMBEDDED_LINEAR_HEAP": "1"} if heap else {}),
            }
            ran = self.replicate(target, env, prefix, scales, names)
        shutil.rmtree(stores, ignore_errors=True)
        checks = self.report(prefix, ran, functions)
        self.quiet(before)
        if ran.red:
            raise FailureError(
                what="the product checks",
                detail=f"red: {', '.join(ran.red)}; " + "; ".join(checks.failures),
            )

    def report(self, prefix: Path, ran: Replicated, functions: Path) -> Checks:
        """Write and show what the backend venue's workloads measured; return the checks."""
        stats = Functions.open(functions, ran.windows, ran.revisions)
        prefix.with_name(f"{prefix.name}.backend.functions.json").write_text(
            json.dumps(stats.report(), indent=2),
        )
        rows = [row for path in ran.written for row in self.rows(path)]
        prefix.with_name(f"{prefix.name}.backend.json").write_text(
            json.dumps({"browser": "node", "rows": rows}, indent=2),
        )
        self.show(prefix, "backend")
        self.output.table(stats.table())
        for table in stats.health():
            if table.rows:
                self.output.table(table)
        checks = Checks.open(ran.written, stats)
        if checks.rows:
            self.output.table(checks.table())
        return checks

    @contextlib.contextmanager
    def target(self, venue: Venue) -> Iterator[Target]:
        """Hold what the workloads run against for as long as they run.

        The dev venue takes the shared deployment's lease, wipes it and yields it; on the way out
        it wipes it again and deploys `main` to it as `tool dev deploy main` does, so it leaves the
        deployment running what it holds by default. Its functions are the bench's while the race
        runs, which a deploy of a revision cannot give: they live in the bench's application, not
        the demo's the root `convex.json` names.
        """
        workspace = self.workspace
        if venue is Venue.BACKEND:
            with Backend.open(workspace, self.shell, f"bench-{os.getpid()}") as backend:
                yield Target(backend.url, backend.env, backend.database)
            return
        deployments = Deployments.open(self.shell.env)
        with deployments.hold(self.shell, "bench") as leased:
            deployment = workspace.environment().get("CONVEX_DEPLOYMENT", "")
            url = workspace.deployment_url()
            if not deployment or not url:
                raise FailureError(what="tool bench --venue dev", detail="no dev deployment set")
            deployments.wipe(leased, workspace)
            try:
                yield Target(url, {**leased.env, "CONVEX_DEPLOYMENT": deployment}, None)
            finally:
                deployments.wipe(leased, workspace)
                checkout, shell = Checkout(workspace, leased, self.output).at(Dev.CHECKOUT, "main")
                shell.run(checkout.vp, "exec", "convex", "dev", "--once", cwd=checkout.root)

    def replicate(
        self,
        target: Target,
        env: dict[str, str],
        prefix: Path,
        scales: list[int],
        names: list[str],
    ) -> Replicated:
        """Run each workload at each scale; return their reports, timed parts and revisions."""
        workspace = self.workspace
        build = workspace.package / "node_modules/.cache/linear-node-build"
        red: list[str] = []
        written: list[Path] = []
        windows: list[tuple[str, float, float]] = []
        revisions: dict[str, dict[str, int]] = {}
        for scale in scales:
            for workload in names:
                counted = None if target.database is None else Revisions.read(target.database)
                started = time.time()
                # The product checks (`bench/checks.ts`) run their own devices, and their red is a
                # counted result: the next workload still runs, and the race fails once every one
                # has.
                check = workload in self.CHECKS or bool(self.TYPISTS.fullmatch(workload))
                runner = build / (
                    "revisions.mjs"
                    if workload == "revisions"
                    else "checks.mjs"
                    if check
                    else "replication.mjs"
                )
                code = self.shell.run(
                    "node",
                    str(runner),
                    cwd=workspace.package,
                    env={
                        **env,
                        "EMBEDDED_LINEAR_SCALES": str(scale),
                        "EMBEDDED_LINEAR_PHASE": workload,
                    },
                    check=not check,
                )
                if code:
                    red.append(f"{scale} {workload}")
                name = f"{scale} {workload}"
                report = prefix.with_name(f"{prefix.name}.backend.{scale}.{workload}.json")
                windows.append((name, *self.timed(report, (started, time.time()))))
                if target.database is not None and counted is not None:
                    revisions[name] = Revisions.read(target.database).since(counted)
                written.append(report)
        return Replicated(written, windows, revisions, red)

    @contextlib.contextmanager
    def logged(self, target: Target, project: Path, path: Path) -> Iterator[None]:
        """Stream every execution `target` completes to `path`, as JSON lines, while open."""
        path.unlink(missing_ok=True)
        logs = self.shell.at(project).spawn(
            self.workspace.bin("convex"),
            "logs",
            "--jsonl",
            "--success",
            log=path,
            env=target.env,
        )
        try:
            yield
        finally:
            # The CLI streams what the backend logged; the last runs' lines land meanwhile.
            time.sleep(Functions.SETTLE)
            logs.terminate()
            logs.wait()

    @contextlib.contextmanager
    def deployed(self, target: Target) -> Iterator[Path]:
        """Deploy the bench's application to `target`, from a project of its own, held open.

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
                env=target.env,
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

    def show(self, prefix: Path, name: str) -> list[str]:
        """Show the report the race in `name` wrote; return each failed check and run."""
        report = Linear.open(prefix.with_name(f"{prefix.name}.{name}.json"))
        if report is None:
            raise FailureError(what=f"the {name} race", detail="it wrote no report")
        for table in report.tables():
            self.output.table(table)
        for refusal in report.refusals():
            self.output.result(f"refused on purpose: {refusal}")
        for noise in report.noise():
            self.output.warning(noise)
        self.output.result()
        return report.failures()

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

    @cached_property
    def ours(self) -> dict[int, str]:
        """Every process seen as the race's own in this command, by pid, with its executable.

        A browser's WebKit services outlive it a moment, so the next run's monitor, or the check
        as a race ends, would otherwise find them running outside the race.
        """
        return {}

    def others(self) -> tuple[str, ...]:
        """Return the heavy processes running now outside the race's own processes."""
        monitor = Monitor(self.shell, ours=self.ours)
        monitor.sample()
        return tuple(monitor.heavy)

    def prepare(self, subjects: list[str], *, traced: bool) -> dict[str, str]:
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
        # Every run of a race serves the production build the first one makes, its engine
        # module among it.
        build.lsm()
        if Subject.EMBEDDED_HEAP not in subjects:
            return {}
        return {"EMBEDDED_LINEAR_HEAP": str(build.wasm(heap=True).parent)}
