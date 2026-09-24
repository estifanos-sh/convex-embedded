import os
import secrets
from typing import TYPE_CHECKING, ClassVar, override

from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import FailureError
from tool.worker import Worker

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Laws(Command):
    """Hegel parity between the merge engines, and the Rust laws drawn from the same histories."""

    name = "laws"
    summary = (
        "Hegel parity between the TypeScript and Rust merge engines and the Rust laws: a "
        "fixed-seed pass, or --long with parallel workers on distinct seeds."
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

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("--long", action="store_true", help="parallel workers, random seeds")
        parser.add_argument(
            "--workers",
            type=int,
            default=max(1, (os.cpu_count() or cls.CORES_PER_WORKER) // cls.CORES_PER_WORKER),
            help="long: seeds",
        )
        parser.add_argument("--cases", type=int, default=cls.CASES, help="long: cases per worker")
        parser.add_argument(
            "--no-build",
            action="store_true",
            help="reuse the testkit native artifact",
        )

    @property
    def rust(self) -> list[str]:
        return ["cargo", "nextest", "run", *self.RUST, "--no-capture"]

    @property
    def typescript(self) -> list[str]:
        config = ("--config", "tests/vite.config.ts")
        return [self.workspace.vp, "test", "run", *config, "--project", "storage", *self.TESTS]

    @override
    def run(self, args: Namespace) -> None:
        if not args.no_build:
            Build(self.workspace, self.shell, self.output).native("testkit")
        if args.long:
            self.long(args.workers, args.cases)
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
        self.shell.say(f"long: {len(running)} workers from seed {base}, {cases} cases each")
        failed = [f"{worker.name}: {worker.log}" for worker in running if worker.process.wait()]
        if failed:
            raise FailureError(what="laws --long", detail="\n".join(["counterexample:", *failed]))
        self.shell.say(f"long: {len(running)} workers passed; logs in {root}")
