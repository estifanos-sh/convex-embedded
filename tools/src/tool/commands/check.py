from enum import StrEnum
from typing import Annotated

import typer

from tool.contract.contract import Contract
from tool.core.budget import Budget
from tool.core.choice import Choice
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.error import ToolError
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
    GATES = (
        "contract: generated files match their sources; shape: ast-grep rules and test layout; "
        "ts: vp check; py: ruff, ty and pytest; dead: fallow; rust: rustfmt and clippy. "
        "None runs every gate."
    )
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
        for gate in only or Gate:
            self.gate(Gate(gate))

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
        [generated] = Contract.open(self.workspace, self.shell)
        generated.check(self.workspace)

    def shape(self) -> None:
        self.shell.run(self.workspace.vp, "run", "shape")
        if found := Layout.open(self.shell).check():
            raise ToolError("test layout (AGENTS.md, Shape):\n" + "\n".join(found))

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
        self.shell.run("uv", "run", "pytest", "-q", "tools/tests")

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
