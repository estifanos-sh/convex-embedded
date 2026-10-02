from concurrent.futures import ThreadPoolExecutor
from enum import StrEnum
from typing import Annotated, ClassVar

import typer

from tool.contract.contract import Contract
from tool.core.budget import Budget
from tool.core.choice import Choice
from tool.core.citations import Citations
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.error import FailureError, ToolError
from tool.core.layout import Layout


class Gate(StrEnum):
    CONTRACT = "contract"
    SHAPE = "shape"
    TS = "ts"
    PY = "py"
    DEAD = "dead"
    RUST = "rust"


class Check(Command):
    name = "check"
    summary = "Run the static gates: contract, shape, ts, py, dead, rust."
    panel = "Check and test"
    examples = (
        ("tool check", "every gate, in order"),
        ("tool check dead rust", "only fallow, and rustfmt with clippy"),
    )
    WHAT: ClassVar[dict[Gate, str]] = {
        Gate.CONTRACT: "generated files match their sources",
        Gate.SHAPE: "ast-grep rules, test layout and the docs' cited tests",
        Gate.TS: "vp check: format, lint, types",
        Gate.PY: "ruff, ty and pytest",
        Gate.DEAD: "fallow: unused files, exports and types",
        Gate.RUST: "rustfmt and clippy",
    }
    GATES = "; ".join(f"{gate}: {what}" for gate, what in WHAT.items()) + ". None runs every gate."
    # The suite waits on jj's and git's disk syncs, not the CPU, so it runs wider than a slot.
    PYTEST_WORKERS = 8
    DEAD_CODE = (
        ("--unused-files", "--unused-exports", "--unused-types", "--boundary-violations"),
        ("--unused-files", "--unused-exports", "--production"),
        (
            "--unused-exports",
            "--include-entry-exports",
            "--production",
            "--type-aware",
            "--file",
            "demos/app/convex/embedded.generated.ts",
        ),
    )

    @Command.line
    def run(
        self,
        only: Annotated[
            list[Gate] | None,
            typer.Argument(
                metavar="GATE",
                click_type=Choice("gate", Gate),
                help=GATES,
                show_default=False,
            ),
        ] = None,
    ) -> None:
        """Run the gates side by side, one line each, and fail if any failed."""
        gates = [Gate(gate) for gate in dict.fromkeys(only or Gate)]
        width = max(map(len, gates))
        with ThreadPoolExecutor(len(gates)) as pool:
            running = [pool.submit(self.shown, gate, width) for gate in gates]
        failed = []
        for gate, run in zip(gates, running, strict=True):
            error = run.exception()
            if error is None:
                continue
            if not isinstance(error, ToolError):
                raise error
            # A command that failed already showed its log's end; any other refusal says why here.
            if not isinstance(error, FailureError):
                self.output.error(f"check {gate}", error)
            failed.append(gate)
        if failed:
            raise FailureError(what=f"the {', '.join(failed)} gate{'s' * (len(failed) > 1)}")

    def shown(self, gate: Gate, width: int) -> None:
        with self.output.grouped(f"{gate:<{width}}  {self.WHAT[gate]}") as grouped:
            Check(self.workspace, self.shell.showing(grouped), grouped).gate(gate)

    def gate(self, gate: Gate) -> None:
        match gate:
            case Gate.CONTRACT:
                self.contract()
            case Gate.SHAPE:
                self.shape()
            case Gate.TS:
                self.ts()
            case Gate.PY:
                self.py()
            case Gate.DEAD:
                self.dead()
            case Gate.RUST:
                self.rust()

    def contract(self) -> None:
        [generated] = Contract.derive(self.workspace, self.shell, None)
        generated.check(self.workspace)

    def shape(self) -> None:
        self.shell.run(self.workspace.vp, "run", "shape")
        if found := Layout.open(self.shell, self.workspace.root).check():
            # The first finding rides on the first line, which is all a step's summary shows.
            more = f" (and {len(found) - 1} more)" if len(found) > 1 else ""
            raise ToolError(
                f"test layout (AGENTS.md, Shape): {found[0]}{more}\n" + "\n".join(found[1:]),
            )
        if found := Citations.open(self.shell, self.workspace.root).check():
            more = f" (and {len(found) - 1} more)" if len(found) > 1 else ""
            raise ToolError(f"cited test: {found[0]}{more}\n" + "\n".join(found[1:]))

    def ts(self) -> None:
        self.vp()

    def vp(self) -> None:
        # The type check resolves the package's own entrypoints through dist/, so it reads it under
        # the same shared lock a test lane holds while a build rewrites it.
        with Dist.open(self.workspace).read(self.shell, "vp check") as reading:
            reading.run(self.workspace.vp, "check")

    def py(self) -> None:
        self.python()

    def python(self) -> None:
        self.shell.run("uv", "run", "ruff", "format", "--check", "tools")
        self.shell.run("uv", "run", "ruff", "check", "tools")
        self.shell.run("uv", "run", "ty", "check", "tools")
        self.shell.run("uv", "run", "pytest", "-q", "-n", str(self.PYTEST_WORKERS), "tools/tests")

    def dead(self) -> None:
        for flags in self.DEAD_CODE:
            self.shell.run(
                self.workspace.vp,
                "exec",
                "fallow",
                "dead-code",
                *flags,
                "--fail-on-issues",
            )

    def rust(self) -> None:
        self.fmt()
        self.clippy()

    def fmt(self) -> None:
        self.shell.run("cargo", "fmt", "--check")

    def clippy(self) -> None:
        # Its own target directory, so clippy never waits on cargo's lock behind a test build.
        shell = self.shell.with_env({"CARGO_TARGET_DIR": str(self.workspace.target_dir / "clippy")})
        with Budget.open(shell.env).jobserver.acquire(shell, "clippy") as built:
            for features in (("--all-features",), ()):
                built.run(
                    "cargo",
                    "clippy",
                    "--workspace",
                    "--all-targets",
                    *features,
                    "--locked",
                    "--",
                    "-D",
                    "warnings",
                )
