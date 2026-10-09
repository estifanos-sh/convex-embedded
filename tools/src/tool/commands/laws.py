from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.commands.build import Build
from tool.core.command import Command

if TYPE_CHECKING:
    from pathlib import Path


class Laws(Command):
    """Hegel parity between the engines, the merge laws, and every scaling law.

    The scaling laws are `testkit::Scaling` in Rust and `tests/testkit/scaling.ts` in TypeScript.
    """

    name = "laws"
    summary = "Check merge, parity and scaling laws on Hegel draws."
    panel = "Check and test"
    examples = (("tool laws", "the fixed-seed pass"),)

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
    # Every scaling property's name ends so, in both languages.
    SCALING: ClassVar[str] = "as it scales"
    SCALING_RUST: ClassVar[tuple[str, ...]] = (
        "--workspace",
        "--all-features",
        "--locked",
        "-E",
        "test(/as_it_scales$/)",
    )
    SCALING_PROJECTS: ClassVar[tuple[str, ...]] = ("unit", "storage", "runtime", "server")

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

    def properties(self) -> tuple[tuple[list[str], Path], ...]:
        """Each property set by engine: its command and where it runs."""
        root, package = self.workspace.root, self.workspace.package
        return (
            (self.rust, root),
            (self.typescript, package),
            (self.rust_scaling, root),
            (self.typescript_scaling, package),
        )

    @Command.line
    def run(
        self,
        *,
        no_build: Annotated[
            bool,
            typer.Option("--no-build", help="Reuse the testkit native artifact."),
        ] = False,
    ) -> None:
        if not no_build:
            Build(self.workspace, self.shell, self.output).native("testkit")
        self.lane()

    def lane(self) -> None:
        """Run the fixed-seed pass, every property derandomized."""
        for argv, cwd in self.properties():
            self.shell.run(*argv, cwd=cwd)
