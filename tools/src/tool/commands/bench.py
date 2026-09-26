from enum import StrEnum
import json
from pathlib import Path
import re
import shutil
from types import MappingProxyType
from typing import TYPE_CHECKING, override

from tool.commands.build import Build
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.error import InvalidError
from tool.core.outcome import Outcome
from tool.size.report import Sizes
from tool.suite.vitest import Vitest
from tool.trace.profile import Profile

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace
    from collections.abc import Sequence


class Suite(StrEnum):
    RUN = "run"
    CAUSAL = "causal"
    SIZE = "size"
    FOLD_COST = "fold-cost"
    MERGE = "merge"
    ENGINE = "engine"
    LINEAR = "linear"


class Bench(Command):
    name = "bench"
    summary = (
        "Benchmarks: the node runtime suite (run: --smoke, --rows, --iterations, --layer, --out, "
        "--warmups), causal settlement (causal: --rounds, --depths, --writers, --operations, "
        "--budget-ms, ...), the package size report (size: --out, --compare, --json, --no-cargo), "
        "the fold byte model (fold-cost: --full for 100k groups), the Rust merge smoke (merge), or "
        "the TypeScript engine applying drawn histories of 5, 20 and 100 steps (engine), or the "
        "Linear-shaped storage workloads on the embedded store, IndexedDB and a raw OPFS floor in "
        "each browser (linear: --scales, --operations, --batch, --subjects, --browsers, --out)."
    )
    # Each suite's flags, by destination, and the environment variable a value flag sets.
    FLAGS = MappingProxyType(
        {
            Suite.RUN: MappingProxyType(
                {
                    "smoke": "EMBEDDED_BENCH_SMOKE",
                    "rows": "EMBEDDED_BENCH_ROWS",
                    "iterations": "EMBEDDED_BENCH_ITERATIONS",
                    "layer": "EMBEDDED_BENCH_LAYER",
                    "out": "EMBEDDED_BENCH_OUT",
                    "warmups": "EMBEDDED_BENCH_WARMUPS",
                },
            ),
            Suite.CAUSAL: MappingProxyType(
                {
                    "depths": "EMBEDDED_CAUSAL_BENCH_DEPTHS",
                    "budget_ms": "EMBEDDED_CAUSAL_BENCH_BUDGET_MS",
                    "hard_limit_ms": "EMBEDDED_CAUSAL_BENCH_HARD_LIMIT_MS",
                    "operations": "EMBEDDED_CAUSAL_BENCH_OPERATIONS",
                    "out": "EMBEDDED_CAUSAL_BENCH_OUT",
                    "rounds": "EMBEDDED_CAUSAL_BENCH_ROUNDS",
                    "seed_batch": "EMBEDDED_CAUSAL_BENCH_SEED_BATCH",
                    "target_ms": "EMBEDDED_CAUSAL_BENCH_TARGET_MS",
                    "timeout_ms": "EMBEDDED_CAUSAL_BENCH_TIMEOUT_MS",
                    "writers": "EMBEDDED_CAUSAL_BENCH_WRITERS",
                },
            ),
            Suite.SIZE: MappingProxyType(dict.fromkeys(("out", "compare", "json", "no_cargo"), "")),
            Suite.FOLD_COST: MappingProxyType({"full": "EMBEDDED_FOLD_COST_100K"}),
            Suite.MERGE: MappingProxyType({}),
            Suite.ENGINE: MappingProxyType({}),
            Suite.LINEAR: MappingProxyType(
                {
                    "scales": "EMBEDDED_LINEAR_SCALES",
                    "operations": "EMBEDDED_LINEAR_OPERATIONS",
                    "batch": "EMBEDDED_LINEAR_BATCH",
                    "subjects": "EMBEDDED_LINEAR_SUBJECTS",
                    "out": "EMBEDDED_LINEAR_OUT",
                    "trace": "EMBEDDED_LINEAR_TRACE",
                    "browsers": "",
                },
            ),
        },
    )
    VALUES = (
        ("--rows", "run"),
        ("--iterations", "run"),
        ("--layer", "run"),
        ("--warmups", "run"),
        ("--out", "run, causal, size, linear: where the report goes"),
        ("--depths", "causal"),
        ("--budget-ms", "causal"),
        ("--hard-limit-ms", "causal"),
        ("--operations", "causal; linear: reads and writes per workload (default 200)"),
        ("--rounds", "causal"),
        ("--seed-batch", "causal"),
        ("--target-ms", "causal"),
        ("--timeout-ms", "causal"),
        ("--writers", "causal"),
        ("--scales", "linear: issue counts, comma-separated (default 10000,100000)"),
        ("--batch", "linear: rows per load transaction (default 500)"),
        (
            "--subjects",
            (
                "linear: embedded (its production build), embedded-dev (served by the dev server), "
                "indexeddb, opfs-floor, lsm-engine (default all)"
            ),
        ),
        ("--browsers", "linear: chromium, webkit, firefox (default chromium,webkit)"),
        ("--trace", "linear: a directory for one Chromium trace per workload"),
    )
    SWITCHES = (
        ("--smoke", "run: a quick pass"),
        ("--json", "size: print the report as JSON"),
        ("--no-cargo", "size: skip the cargo tree evidence"),
        ("--full", "fold-cost: 100k groups"),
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

    @classmethod
    @override
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("suite", nargs="?", default=Suite.RUN, type=Suite, choices=list(Suite))
        for flag, applies in cls.VALUES:
            parser.add_argument(flag, help=applies)
        parser.add_argument("--compare", type=Path, help="size: a previous JSON report")
        for flag, applies in cls.SWITCHES:
            parser.add_argument(flag, action="store_true", help=applies)

    @override
    def run(self, args: Namespace) -> None:
        flags = self.FLAGS[args.suite]
        stray = [
            name
            for suite in self.FLAGS.values()
            for name in suite
            if name not in flags and getattr(args, name) not in {None, False}
        ]
        if stray:
            listed = ", ".join(f"--{name.replace('_', '-')}" for name in sorted(set(stray)))
            raise InvalidError(
                what=f"bench {args.suite} flags",
                expected="its own",
                received=listed,
            )
        env = {
            variable: "1" if value is True else str(value)
            for name, variable in flags.items()
            if variable and (value := getattr(args, name)) not in {None, False}
        }
        match args.suite:
            case Suite.RUN:
                self.runtime(env)
            case Suite.CAUSAL:
                self.causal(env)
            case Suite.SIZE:
                self.sizes(args)
            case Suite.FOLD_COST:
                self.shell.run(
                    self.workspace.bin("tsx"),
                    "tests/bench/fold-cost.ts",
                    cwd=self.workspace.package,
                    env=env,
                )
            case Suite.ENGINE:
                Build(self.workspace, self.shell, self.output).native("testkit")
                self.shell.run(
                    self.workspace.bin("tsx"),
                    "tests/bench/engine.ts",
                    cwd=self.workspace.package,
                    env=env,
                )
            case Suite.LINEAR:
                self.linear(
                    env,
                    (args.browsers or "chromium,webkit").split(","),
                    names=args.trace is not None,
                )
            case Suite.MERGE:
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
                    )

    def runtime(self, flags: dict[str, str]) -> None:
        """Run the node runtime benchmarks, then the cold-start pass.

        Native layers build the addon first.
        """
        workspace = self.workspace
        env = {**workspace.environment(), **flags}
        layers = (env.get("EMBEDDED_BENCH_LAYER") or "all").split(",")
        if any(layer.strip() != "memory" for layer in layers):
            Build(workspace, self.shell, self.output).native()
        out = env.get("EMBEDDED_BENCH_OUT")
        self.shell.run(
            workspace.vp,
            "test",
            "bench",
            *self.NODE_BENCH,
            *(["--outputJson", str(workspace.package / out)] if out else []),
            cwd=workspace.package,
            env=env,
        )
        if out:
            env["EMBEDDED_BENCH_OUT"] = re.sub(r"(\.json)?$", ".cold.json", out, count=1)
        self.shell.run(
            workspace.vp,
            "test",
            "run",
            *self.NODE_BENCH,
            "tests/bench/runtime.ts",
            cwd=workspace.package,
            env=env,
        )

    def linear(self, flags: dict[str, str], browsers: Sequence[str], *, names: bool) -> None:
        """Run the Linear-shaped storage bench in each browser over the packed WASM artifact.

        A traced run builds the artifact with function names, so its profile can name them. The
        measurement holds the whole machine budget, so other lanes' work waits instead of skewing
        its wall-clock rows.
        """
        workspace = self.workspace
        with Dist.open(workspace).write(self.shell, "vp pack") as writing:
            writing.run(workspace.vp, "pack", cwd=workspace.package)
        build = Build(workspace, self.shell, self.output)
        artifact = build.wasm(names=names)
        if names:
            # The names build lands outside `dist`, so a traced run would otherwise profile
            # whatever module `dist` last held, without its names.
            with Dist.open(workspace).write(self.shell, "the names wasm"):
                served = workspace.package / "dist/wasm"
                served.mkdir(parents=True, exist_ok=True)
                for name in ("index.wasm", "memory.json"):
                    shutil.copyfile(artifact.parent / name, served / name)
        if "lsm-engine" in flags.get("EMBEDDED_LINEAR_SUBJECTS", self.LINEAR_SUBJECTS):
            build.lsm()
        for variable in ("EMBEDDED_LINEAR_OUT", "EMBEDDED_LINEAR_TRACE"):
            if path := flags.get(variable):
                flags = {**flags, variable: str(Path(path).resolve())}
        outcome = Outcome()
        with Budget.open(self.shell.env).exclusive(self.shell, "the Linear bench") as quiet:
            vitest = Vitest(workspace, quiet)
            for browser in browsers:
                lane = f"linear-{browser}"
                outcome += Vitest.evidenced(
                    lane,
                    vitest.run(lane, "--disableConsoleIntercept", env=flags),
                )
        outcome.raise_problems()
        if trace := flags.get("EMBEDDED_LINEAR_TRACE"):
            for path in sorted(Path(trace).glob("*.json")):
                self.output.result(Profile.open(path).render(self.TRACE_TOP))

    def causal(self, flags: dict[str, str]) -> None:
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
        )

    def sizes(self, args: Namespace) -> None:
        value = Sizes(self.workspace, self.shell).read(cargo=not args.no_cargo)
        if args.out:
            Path(args.out).write_text(json.dumps(value, indent=2) + "\n")
        if args.json:
            self.output.result(json.dumps(value, indent=2))
            return
        previous = json.loads(args.compare.read_text()) if args.compare else None
        self.output.result(
            Sizes.render(value, previous, str(args.compare) if args.compare else None),
        )
