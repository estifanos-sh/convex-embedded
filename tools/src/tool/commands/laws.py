import os
import secrets
from typing import Annotated, ClassVar

import typer

from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import FailureError
from tool.core.table import Table
from tool.worker import Worker


class Laws(Command):
    """Hegel parity between the merge engines, and the Rust laws drawn from the same histories."""

    name = "laws"
    summary = "Check merge laws and engine parity on Hegel-drawn histories."
    panel = "Check and test"
    examples = (
        ("tool laws", "the fixed-seed pass"),
        ("tool laws --long", "parallel workers, random seeds"),
        ("tool laws --long --workers 8 --cases 50000", "a longer soak"),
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
    # One worker per six cores, each pair of processes a Rust and a TypeScript property.
    CORES_PER_WORKER: ClassVar[int] = 6
    CASES: ClassVar[int] = 10_000
    SEEDS: ClassVar[int] = 2**31

    @property
    def rust(self) -> list[str]:
        return ["cargo", "nextest", "run", *self.RUST, "--no-capture"]

    @property
    def typescript(self) -> list[str]:
        config = ("--config", "tests/vite.config.ts")
        return [self.workspace.vp, "test", "run", *config, "--project", "storage", *self.TESTS]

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
        no_build: Annotated[
            bool,
            typer.Option("--no-build", help="Reuse the testkit native artifact."),
        ] = False,
    ) -> None:
        if not no_build:
            Build(self.workspace, self.shell, self.output).native("testkit")
        if long:
            self.long(workers, cases)
        else:
            self.lane()

    def lane(self) -> None:
        """Run the fixed-seed pass, both properties derandomized: the lane's parity."""
        self.shell.run(*self.rust)
        self.shell.run(*self.typescript, cwd=self.workspace.package)

    def long(self, workers: int, cases: int) -> None:
        """Run parallel workers on distinct seeds; each keeps its failures in a Hegel database."""
        # Build once up front, so the workers only run.
        self.shell.run("cargo", "nextest", "run", "--no-run", *self.RUST)
        root = self.workspace.target_dir / "hegel"
        root.mkdir(parents=True, exist_ok=True)
        base = secrets.randbelow(self.SEEDS)
        running = [
            Worker.open(root / f"{name}-{base + index}.log", name, argv, cwd=cwd, env=env)
            for index in range(workers)
            for env in [
                {
                    **self.shell.env,
                    "HEGEL_SOAK": "1",
                    "HEGEL_SEED": str(base + index),
                    "HEGEL_CASES": str(cases),
                    "HEGEL_DB": str(root / "db"),
                },
            ]
            for name, argv, cwd in (
                ("rust", self.rust, self.workspace.root),
                ("ts", self.typescript, self.workspace.package),
            )
        ]
        with self.output.task(f"laws --long: {len(running)} workers, {cases:,} cases each") as task:
            codes = []
            for index, worker in enumerate(running):
                task.update(f"{index} of {len(running)} done")
                codes.append(worker.process.wait())
        self.output.table(self.workers(running, codes, base))
        failed = [
            f"{worker.name}: {worker.log}"
            for worker, code in zip(running, codes, strict=True)
            if code
        ]
        if failed:
            raise FailureError(what="laws --long", detail="\n".join(["counterexample:", *failed]))

    def workers(self, running: list[Worker], codes: list[int], base: int) -> Table:
        """Each worker's seed and verdict; a failing one's log holds its shrunk counterexample."""
        root = self.workspace.root
        rows = tuple(
            (
                (worker.name.split()[0], "label"),
                (str(base + index // 2), "dim"),
                ("passed", "ok") if code == 0 else ("counterexample", "fail"),
                (
                    str(worker.log.relative_to(root))
                    if worker.log.is_relative_to(root)
                    else str(worker.log),
                    "dim",
                ),
            )
            for index, (worker, code) in enumerate(zip(running, codes, strict=True))
        )
        return Table(("engine", "seed", "verdict", "log"), rows, right=frozenset({1}), wide=3)
