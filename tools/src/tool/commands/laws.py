import os
import secrets
from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import FailureError
from tool.core.table import Table
from tool.worker import Worker

if TYPE_CHECKING:
    from pathlib import Path


class Laws(Command):
    """Hegel parity between the engines, the merge laws, and every scaling law.

    The scaling laws are `testkit::Scaling` in Rust and `tests/testkit/scaling.ts` in TypeScript.
    """

    name = "laws"
    summary = "Check merge, parity and scaling laws on Hegel draws."
    panel = "Check and test"
    examples = (
        ("tool laws", "the fixed-seed pass"),
        ("tool laws --long", "parallel workers, random seeds"),
        ("tool laws --long --workers 8 --cases 50000", "a longer soak"),
        ("tool laws --long --scaling-cases 500", "search longer for quadratics"),
    )

    TESTS: ClassVar[tuple[str, ...]] = (
        "tests/storage/hegel-parity.ts",
        "tests/storage/hegel-closure.ts",
        "tests/storage/hegel-derivation.ts",
        "tests/storage/clock.ts",
        "tests/storage/envelopes.ts",
    )
    RUST: ClassVar[tuple[str, ...]] = (
        "-p",
        "merge",
        "--features",
        "testkit",
        "-E",
        "(binary(convergence) & test(/^drawn::/)) | test(/drawn/)",
    )
    # Every scaling property's name ends so, in both languages: its cases each run a path twice,
    # at a drawn shape and with one dimension multiplied, so a soak draws far fewer of them.
    SCALING: ClassVar[str] = "as it scales"
    SCALING_RUST: ClassVar[tuple[str, ...]] = (
        "--workspace",
        "--all-features",
        "--locked",
        "-E",
        "test(/as_it_scales$/)",
    )
    SCALING_PROJECTS: ClassVar[tuple[str, ...]] = ("unit", "storage", "runtime", "server")
    # One worker per six cores, each set of processes a Rust and a TypeScript property of each kind.
    CORES_PER_WORKER: ClassVar[int] = 6
    CASES: ClassVar[int] = 10_000
    SCALING_CASES: ClassVar[int] = 50
    SEEDS: ClassVar[int] = 2**31

    @property
    def rust(self) -> list[str]:
        return ["cargo", "nextest", "run", *self.RUST, "--no-capture"]

    @property
    def typescript(self) -> list[str]:
        config = ("--config", "tests/vite.config.ts")
        return [self.workspace.vp, "test", "run", *config, "--project", "storage", *self.TESTS]

    @property
    def rust_scaling(self) -> list[str]:
        return ["cargo", "nextest", "run", *self.SCALING_RUST]

    @property
    def typescript_scaling(self) -> list[str]:
        config = ("--config", "tests/vite.config.ts")
        projects = [arg for project in self.SCALING_PROJECTS for arg in ("--project", project)]
        return [
            self.workspace.vp,
            "test",
            "run",
            *config,
            *projects,
            "--testNamePattern",
            f"{self.SCALING}$",
        ]

    def properties(self) -> tuple[tuple[str, list[str], Path, bool], ...]:
        """Each property set by engine: its command, where it runs, and whether it scales."""
        root, package = self.workspace.root, self.workspace.package
        return (
            ("rust", self.rust, root, False),
            ("ts", self.typescript, package, False),
            ("rust-scaling", self.rust_scaling, root, True),
            ("ts-scaling", self.typescript_scaling, package, True),
        )

    @Command.line
    def run(
        self,
        *,
        long: Annotated[
            bool,
            typer.Option("--long", help="Parallel workers on random seeds instead of fixed ones."),
        ] = False,
        workers: Annotated[
            int,
            typer.Option(
                help="Seeds, each a Rust and a TypeScript worker.",
                rich_help_panel="--long",
                min=1,
            ),
        ] = max(1, (os.cpu_count() or CORES_PER_WORKER) // CORES_PER_WORKER),
        cases: Annotated[
            int,
            typer.Option(help="Cases per worker.", rich_help_panel="--long", min=1),
        ] = CASES,
        scaling_cases: Annotated[
            int,
            typer.Option(
                help="Cases per scaling law, each a path run twice.",
                rich_help_panel="--long",
                min=1,
            ),
        ] = SCALING_CASES,
        no_build: Annotated[
            bool,
            typer.Option("--no-build", help="Reuse the testkit native artifact."),
        ] = False,
    ) -> None:
        if not no_build:
            Build(self.workspace, self.shell, self.output).native("testkit")
        if long:
            self.long(workers, cases, scaling_cases)
        else:
            self.lane()

    def lane(self) -> None:
        """Run the fixed-seed pass, every property derandomized: the lane's laws."""
        for _, argv, cwd, _ in self.properties():
            self.shell.run(*argv, cwd=cwd)

    def long(self, workers: int, cases: int, scaling: int) -> None:
        """Run parallel workers on distinct seeds; each keeps its failures in a Hegel database."""
        # Build once up front, so the workers only run.
        self.shell.run("cargo", "nextest", "run", "--no-run", *self.RUST)
        self.shell.run("cargo", "nextest", "run", "--no-run", *self.SCALING_RUST)
        root = self.workspace.target_dir / "hegel"
        root.mkdir(parents=True, exist_ok=True)
        base = secrets.randbelow(self.SEEDS)
        running = [
            Worker.open(
                root / f"{name}-{base + index}.log",
                name,
                argv,
                cwd=cwd,
                env={
                    **self.shell.env,
                    "HEGEL_SOAK": "1",
                    "HEGEL_SEED": str(base + index),
                    "HEGEL_CASES": str(scaling if scales else cases),
                    "HEGEL_DB": str(root / "db"),
                },
            )
            for index in range(workers)
            for name, argv, cwd, scales in self.properties()
        ]
        with self.output.task(f"laws --long: {len(running)} workers, {cases:,} cases each") as task:
            codes = []
            for index, worker in enumerate(running):
                task.update(f"{index} of {len(running)} done")
                codes.append(worker.process.wait())
        self.output.table(self.workers(running, codes))
        failed = [
            f"{worker.name}: {worker.log}"
            for worker, code in zip(running, codes, strict=True)
            if code
        ]
        if failed:
            raise FailureError(what="laws --long", detail="\n".join(["counterexample:", *failed]))

    def workers(self, running: list[Worker], codes: list[int]) -> Table:
        """Each worker's seed and verdict; a failing one's log holds its shrunk counterexample."""
        root = self.workspace.root
        rows = tuple(
            (
                (worker.name.split()[0], "label"),
                (worker.name.split("seed=")[-1], "dim"),
                ("passed", "ok") if code == 0 else ("counterexample", "fail"),
                (
                    str(worker.log.relative_to(root))
                    if worker.log.is_relative_to(root)
                    else str(worker.log),
                    "dim",
                ),
            )
            for worker, code in zip(running, codes, strict=True)
        )
        return Table(("laws", "seed", "verdict", "log"), rows, right=frozenset({1}), wide=3)
