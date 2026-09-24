import argparse
import os
import random
import subprocess
from dataclasses import dataclass
from pathlib import Path

from tool.commands import build
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace


@dataclass(frozen=True)
class Worker:
    """One soak process: which property it runs, on which seed, and where its output goes."""

    name: str
    log: Path
    process: subprocess.Popen[bytes]

    @classmethod
    def open(
        cls, log: Path, name: str, argv: list[str], *, cwd: Path, env: dict[str, str]
    ) -> Worker:
        with log.open("wb") as out:
            process = subprocess.Popen(argv, cwd=cwd, env=env, stdout=out, stderr=subprocess.STDOUT)
        return cls(f"{name} seed={env['HEGEL_SEED']}", log, process)


@dataclass(frozen=True)
class Parity:
    """Hegel parity between the merge engines, and the Rust laws drawn from the same histories."""

    workspace: Workspace
    shell: Shell

    TESTS = (
        "tests/storage/hegel-parity.ts",
        "tests/storage/hegel-closure.ts",
        "tests/storage/hegel-derivation.ts",
        "tests/storage/envelopes.ts",
    )
    RUST = (
        "-p",
        "merge",
        "--features",
        "testkit",
        "-E",
        "binary(hegel_convergence) | test(/drawn/)",
    )

    @property
    def rust(self) -> list[str]:
        return ["cargo", "nextest", "run", *self.RUST, "--no-capture"]

    @property
    def typescript(self) -> list[str]:
        config = ("--config", "tests/vite.config.ts")
        return [self.workspace.vp, "test", "run", *config, "--project", "storage", *self.TESTS]

    def run(self, args: argparse.Namespace) -> None:
        if not args.no_build:
            build.native(self.workspace, self.shell, "testkit")
        if args.soak:
            self.soak(args.workers, args.cases)
        else:
            self.lane()

    def lane(self) -> None:
        """The fixed-seed pass: both properties derandomized, the lane's definition of parity."""
        self.shell.run(*self.rust)
        self.shell.run(*self.typescript, cwd=self.workspace.package)

    def soak(self, workers: int, cases: int) -> None:
        """Parallel workers on distinct seeds; each keeps its failures in a Hegel database."""
        # Build once up front, so the workers only run.
        self.shell.run("cargo", "nextest", "run", "--no-run", *self.RUST)
        root = self.workspace.target_dir / "hegel"
        root.mkdir(parents=True, exist_ok=True)
        base = random.randrange(2**31)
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
                }
            ]
            for name, argv, cwd in (
                ("rust", self.rust, self.workspace.root),
                ("ts", self.typescript, self.workspace.package),
            )
        ]
        self.shell.say(f"soak: {len(running)} workers from seed {base}, {cases} cases each")
        failed = [f"{worker.name}: {worker.log}" for worker in running if worker.process.wait()]
        if failed:
            raise Failure("parity soak found a counterexample:\n" + "\n".join(failed))
        self.shell.say(f"soak: {len(running)} workers passed; logs in {root}")

    @classmethod
    def handle(cls, args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
        cls(workspace, shell).run(args)

    @classmethod
    def register(cls, commands: Commands) -> None:
        parser = command(
            commands,
            "parity",
            "Hegel parity between the TypeScript and Rust merge engines and the Rust laws: a "
            "fixed-seed pass, or --soak with parallel workers on distinct seeds.",
            cls.handle,
        )
        parser.add_argument("--soak", action="store_true", help="parallel workers, random seeds")
        parser.add_argument(
            "--workers", type=int, default=max(1, (os.cpu_count() or 6) // 6), help="soak seeds"
        )
        parser.add_argument("--cases", type=int, default=10_000, help="soak: cases per worker")
        parser.add_argument(
            "--no-build", action="store_true", help="reuse the testkit native artifact"
        )


register = Parity.register
