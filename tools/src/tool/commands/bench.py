from json import dumps, loads
from pathlib import Path
import re
import shutil
from typing import Annotated, ClassVar

import typer

from tool.commands.build import Build
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.outcome import Outcome
from tool.core.quiet import Quiet
from tool.size.report import Sizes
from tool.suite.linear import Linear
from tool.suite.vitest import Vitest
from tool.trace.profile import Profile


class Bench(Command):
    name = "bench"
    summary = "Run a benchmark suite; each suite owns its flags."
    panel = "Measure"
    verbs = ("run", "causal", "size", "fold_cost", "merge", "engine", "linear")
    examples = (
        ("tool bench run --smoke --layer memory", "a quick runtime pass, one layer"),
        ("tool bench causal --rounds 1", "one round of causal settlement"),
        ("tool bench size --compare old.json", "package sizes against a report"),
        ("tool bench linear --scales 10000", "store vs IndexedDB, per browser"),
    )
    MERGE_SMOKE = (
        ("merge", "engine", "engine/text_apply_linear/64", "--exact"),
        ("merge", "engine", "engine/text_apply_concurrent_reverse/1024", "--exact"),
        ("storage", "merge", "storage/merge/"),
    )
    SMOKE_TIMING = (
        "--sample-size",
        "10",
        "--warm-up-time",
        "0.01",
        "--measurement-time",
        "0.05",
        "--noplot",
    )
    TRACE_TOP = 25
    LINEAR_SUBJECTS = "embedded,embedded-dev,indexeddb,opfs-floor,lsm-engine"
    NODE_BENCH = (
        "--config",
        "tests/config/bench.ts",
        "--project",
        "bench",
        "--disableConsoleIntercept",
    )
    OUT: ClassVar[str] = "Where the report goes."

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        *,
        smoke: Annotated[bool, typer.Option("--smoke", help="A quick pass.")] = False,
        rows: Annotated[str | None, typer.Option(help="Rows per table.")] = None,
        iterations: Annotated[str | None, typer.Option(help="Measured iterations.")] = None,
        layer: Annotated[
            str | None,
            typer.Option(help="Layers, comma-separated: memory, native, ...", show_default="all"),
        ] = None,
        warmups: Annotated[str | None, typer.Option(help="Warm-up iterations.")] = None,
        out: Annotated[str | None, typer.Option(help=OUT)] = None,
    ) -> None:
        """Run the Node runtime suite, then its cold-start pass."""
        flags = self.flags(
            EMBEDDED_BENCH_SMOKE="1" if smoke else None,
            EMBEDDED_BENCH_ROWS=rows,
            EMBEDDED_BENCH_ITERATIONS=iterations,
            EMBEDDED_BENCH_LAYER=layer,
            EMBEDDED_BENCH_WARMUPS=warmups,
            EMBEDDED_BENCH_OUT=out,
        )
        workspace = self.workspace
        env = {**workspace.environment(), **flags}
        layers = (env.get("EMBEDDED_BENCH_LAYER") or "all").split(",")
        if any(each.strip() != "memory" for each in layers):
            Build(workspace, self.shell, self.output).native()
        written = env.get("EMBEDDED_BENCH_OUT")
        self.shell.run(
            workspace.vp,
            "test",
            "bench",
            *self.NODE_BENCH,
            *(["--outputJson", str(workspace.package / written)] if written else []),
            cwd=workspace.package,
            env=env,
            tty=True,
        )
        if written:
            env["EMBEDDED_BENCH_OUT"] = re.sub(r"(\.json)?$", ".cold.json", written, count=1)
        self.shell.run(
            workspace.vp,
            "test",
            "run",
            *self.NODE_BENCH,
            "tests/bench/runtime.ts",
            cwd=workspace.package,
            env=env,
            tty=True,
        )

    @Command.line
    def causal(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        *,
        rounds: Annotated[str | None, typer.Option(help="Rounds per depth.")] = None,
        depths: Annotated[str | None, typer.Option(help="Causal depths, comma-separated.")] = None,
        writers: Annotated[str | None, typer.Option(help="Concurrent writers.")] = None,
        operations: Annotated[str | None, typer.Option(help="Operations per writer.")] = None,
        budget_ms: Annotated[str | None, typer.Option(help="The settlement budget.")] = None,
        hard_limit_ms: Annotated[str | None, typer.Option(help="The hard limit.")] = None,
        seed_batch: Annotated[str | None, typer.Option(help="Seeds per batch.")] = None,
        target_ms: Annotated[str | None, typer.Option(help="The target time.")] = None,
        timeout_ms: Annotated[str | None, typer.Option(help="The per-round timeout.")] = None,
        out: Annotated[str | None, typer.Option(help=OUT)] = None,
    ) -> None:
        """Measure causal settlement against a deployment."""
        flags = self.flags(
            EMBEDDED_CAUSAL_BENCH_ROUNDS=rounds,
            EMBEDDED_CAUSAL_BENCH_DEPTHS=depths,
            EMBEDDED_CAUSAL_BENCH_WRITERS=writers,
            EMBEDDED_CAUSAL_BENCH_OPERATIONS=operations,
            EMBEDDED_CAUSAL_BENCH_BUDGET_MS=budget_ms,
            EMBEDDED_CAUSAL_BENCH_HARD_LIMIT_MS=hard_limit_ms,
            EMBEDDED_CAUSAL_BENCH_SEED_BATCH=seed_batch,
            EMBEDDED_CAUSAL_BENCH_TARGET_MS=target_ms,
            EMBEDDED_CAUSAL_BENCH_TIMEOUT_MS=timeout_ms,
            EMBEDDED_CAUSAL_BENCH_OUT=out,
        )
        env = {**self.workspace.environment(), "EMBEDDED_BENCH_CAUSAL": "1", **flags}
        self.shell.run(
            self.workspace.vp,
            "test",
            "run",
            "--config",
            "tests/vite.config.ts",
            "--project",
            "causal",
            "--disableConsoleIntercept",
            "tests/bench/causal.ts",
            cwd=self.workspace.package,
            env=env,
            tty=True,
        )

    @Command.line
    def size(
        self,
        *,
        out: Annotated[Path | None, typer.Option(help=OUT)] = None,
        compare: Annotated[Path | None, typer.Option(help="A previous JSON report.")] = None,
        json: Annotated[bool, typer.Option("--json", help="Print the report as JSON.")] = False,
        no_cargo: Annotated[
            bool,
            typer.Option("--no-cargo", help="Skip the cargo tree evidence."),
        ] = False,
    ) -> None:
        """Size every shipped artifact raw, gzip and brotli."""
        value = Sizes(self.workspace, self.shell).read(cargo=not no_cargo)
        text = dumps(value, indent=2) + "\n"
        if out:
            out.write_text(text)
        if json:
            self.output.result(text, end="")
            return
        previous = loads(compare.read_text()) if compare else None
        self.output.result(Sizes.render(value, previous, str(compare) if compare else None))

    @Command.line
    def fold_cost(
        self,
        *,
        full: Annotated[bool, typer.Option("--full", help="100k groups.")] = False,
    ) -> None:
        """Measure the fold byte model."""
        self.shell.run(
            self.workspace.bin("tsx"),
            "tests/bench/fold-cost.ts",
            cwd=self.workspace.package,
            env=self.flags(EMBEDDED_FOLD_COST_100K="1" if full else None),
            tty=True,
        )

    @Command.line
    def merge(self) -> None:
        """Run the Rust merge smoke: a few criterion benches at smoke timing."""
        for crate, bench, *filters in self.MERGE_SMOKE:
            self.shell.run(
                "cargo",
                "bench",
                "-p",
                crate,
                "--bench",
                bench,
                "--",
                *filters,
                *self.SMOKE_TIMING,
                tty=True,
            )

    @Command.line
    def engine(self) -> None:
        """Time the TypeScript engine on drawn histories of 5, 20 and 100 steps."""
        Build(self.workspace, self.shell, self.output).native("testkit")
        self.shell.run(
            self.workspace.bin("tsx"),
            "tests/bench/engine.ts",
            cwd=self.workspace.package,
            tty=True,
        )

    @Command.line
    def linear(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        *,
        scales: Annotated[
            str | None,
            typer.Option(help="Issue counts, comma-separated.", show_default="10000,100000"),
        ] = None,
        operations: Annotated[
            str | None,
            typer.Option(help="Reads and writes per workload.", show_default="200"),
        ] = None,
        batch: Annotated[
            str | None,
            typer.Option(help="Rows per load transaction.", show_default="500"),
        ] = None,
        subjects: Annotated[
            str | None,
            typer.Option(
                help=(
                    "embedded (its production build), embedded-dev (served by the dev server), "
                    "indexeddb, opfs-floor, lsm-engine."
                ),
                show_default="all",
            ),
        ] = None,
        browsers: Annotated[
            str,
            typer.Option(help="chromium, webkit, firefox; comma-separated."),
        ] = "chromium,webkit",
        out: Annotated[
            Path | None,
            typer.Option(help="Report prefix; each browser writes PREFIX.BROWSER.json."),
        ] = None,
        trace: Annotated[
            Path | None,
            typer.Option(help="A directory for one Chromium trace per workload."),
        ] = None,
    ) -> None:
        """Race the embedded store, IndexedDB and an OPFS floor on Linear data."""
        prefix = (out or self.workspace.scratch / "bench/linear").resolve()
        flags = self.flags(
            EMBEDDED_LINEAR_SCALES=scales,
            EMBEDDED_LINEAR_OPERATIONS=operations,
            EMBEDDED_LINEAR_BATCH=batch,
            EMBEDDED_LINEAR_SUBJECTS=subjects,
            EMBEDDED_LINEAR_OUT=str(prefix),
            EMBEDDED_LINEAR_TRACE=str(trace.resolve()) if trace else None,
        )
        names = browsers.split(",")
        record = prefix.with_name(f"{prefix.name}.quiet.json")
        record.unlink(missing_ok=True)
        self.measure(flags, names, traced=trace is not None, record=record)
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
        self.hush(quiet)
        if trace is not None:
            for path in sorted(trace.glob("*.json")):
                self.output.result(Profile.open(path).render(self.TRACE_TOP))

    @staticmethod
    def flags(**values: str | None) -> dict[str, str]:
        """Return the environment a suite reads its options from: the ones given."""
        return {name: value for name, value in values.items() if value is not None}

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

        A traced run builds the artifact with function names, so its profile can name them. The
        measurement holds the whole machine budget, so other lanes' work waits instead of skewing
        its wall-clock rows.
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
        if "lsm-engine" in flags.get("EMBEDDED_LINEAR_SUBJECTS", self.LINEAR_SUBJECTS):
            build.lsm()
        outcome = Outcome()
        with Budget.open(self.shell.env).exclusive(
            self.shell,
            "the Linear bench",
            record=record,
        ) as quiet:
            vitest = Vitest(workspace, quiet)
            for browser in browsers:
                lane = f"linear-{browser}"
                outcome += Vitest.evidenced(
                    lane,
                    vitest.run(lane, "--disableConsoleIntercept", env=flags),
                )
        outcome.raise_problems()
