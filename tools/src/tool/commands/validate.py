import json
from pathlib import Path
import time
from typing import TYPE_CHECKING, override

from tool.commands.build import Build
from tool.commands.check import Check
from tool.commands.generate import Generate
from tool.commands.mutants import Mutants
from tool.commands.size import Size
from tool.commands.test import Test
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.error import InvalidError
from tool.core.outcome import Outcome
from tool.core.report import Report
from tool.core.tally import Tally
from tool.suite.rust import Rust

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace

    from tool.core.report import Body


class Validate(Command):
    name = "validate"
    LANES = ("unit", "storage", "server", "surface", "runtime", "remote", "demo-unit")
    STEPS = (
        "install",
        "generate",
        "contract",
        "fmt",
        "check",
        "dead",
        "clippy",
        "native",
        "wasm",
        "size",
        "deploy",
        "rust",
        *LANES,
        "browser",
        "smoke",
    )
    # The definition of done for a lane: what its change touches, judged by the same gates CI runs.
    CHANGED = ("contract", "check", "affected", "mutants")
    summary = (
        "The full suite in this checkout, step by step, with each step's output in its own log "
        "and one report (report.json, summary.txt) that reads nextest JUnit and vitest JSON. "
        f"Steps: {', '.join(STEPS)}. The deploy step pushes the root and fixture deployments. "
        "With --changed, a lane's definition of done instead: the contract check, vp check, the "
        "Rust tests the change affects, and cargo-mutants over the change."
    )

    @classmethod
    @override
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("name", nargs="?", help="the report's name (default: a timestamp)")
        parser.add_argument(
            "--out",
            type=Path,
            help="report directory (default: target/tool/validate/<name> in this checkout)",
        )
        parser.add_argument(
            "--changed",
            action="store_true",
            help="only what the working-copy change touches",
        )
        parser.add_argument("--no-deploy", action="store_true", help="skip the deploy step")
        parser.add_argument("--skip", nargs="+", default=[], metavar="STEP")
        parser.add_argument("--only", nargs="+", default=[], metavar="STEP")

    @override
    def run(self, args: Namespace) -> Outcome:
        bodies = self.changed() if args.changed else self.full()
        unknown = {*args.skip, *args.only} - bodies.keys()
        if unknown:
            expected = f"among {', '.join(bodies)}"
            raise InvalidError(what="steps", expected=expected, received=sorted(unknown))
        skipped = {*args.skip, *(["deploy"] if args.no_deploy else [])}
        chosen = {step: bodies[step] for step in args.only or bodies if step not in skipped}
        name = args.name or time.strftime("%Y%m%d-%H%M%S")
        scope = "validate --changed" if args.changed else "validate"
        directory = args.out or self.workspace.scratch / "validate" / name
        report = Report.open(f"{scope} {name}", directory)
        # Steps run one at a time, and each that runs tests takes its own slot, so validation
        # holds one slot while it tests and none while it builds or checks.
        report.run(chosen, self.shell)
        self.output.result(report.summary(), end="")
        self.output.result(f"report: {directory / 'report.json'}")
        return Outcome(
            problems=() if report.ok else (f"validation failed; see {directory / 'summary.txt'}",),
        )

    def full(self) -> dict[str, Body]:
        workspace = self.workspace
        bodies: dict[str, Body] = {
            "install": lambda shell: Validate(workspace, shell, self.output).install(),
            "generate": lambda shell: Generate(workspace, shell, self.output).write(),
            "contract": lambda shell: Check(workspace, shell, self.output).contract(),
            "fmt": lambda shell: Check(workspace, shell, self.output).fmt(),
            "check": lambda shell: Check(workspace, shell, self.output).vp(),
            "dead": lambda shell: Check(workspace, shell, self.output).dead(),
            "clippy": lambda shell: Check(workspace, shell, self.output).clippy(),
            "native": lambda shell: Validate(workspace, shell, self.output).native(),
            "wasm": lambda shell: Validate(workspace, shell, self.output).wasm(),
            "size": lambda shell: Validate(workspace, shell, self.output).size(),
            "deploy": lambda shell: Validate(workspace, shell, self.output).deploy(),
            "rust": lambda shell: Validate(workspace, shell, self.output).nextest(),
            **{lane: self.lane(lane) for lane in self.LANES},
            "browser": lambda shell: Test(workspace, shell, self.output).browser(),
            "smoke": lambda shell: Test(workspace, shell, self.output).smoke(),
        }
        return {step: bodies[step] for step in self.STEPS}

    def changed(self) -> dict[str, Body]:
        workspace = self.workspace
        return {
            "contract": lambda shell: Check(workspace, shell, self.output).contract(),
            "check": lambda shell: Check(workspace, shell, self.output).vp(),
            "affected": lambda shell: Validate(workspace, shell, self.output).affected(),
            "mutants": lambda shell: Mutants(workspace, shell, self.output).diff(),
        }

    def lane(self, name: str) -> Body:
        return lambda shell: Test(self.workspace, shell, self.output).lane(name)

    def install(self) -> None:
        self.shell.run("pnpm", "install")

    def wasm(self) -> None:
        Build(self.workspace, self.shell, self.output).wasm()

    def size(self) -> None:
        sizes = Size(self.workspace, self.shell, self.output)
        sizes.wasm(build=True)
        sizes.gate(accept=False)

    def deploy(self) -> None:
        self.shell.run(self.workspace.vp, "exec", "convex", "dev", "--once")
        self.shell.run(
            self.workspace.vp,
            "exec",
            "convex",
            "dev",
            "--once",
            cwd=self.workspace.package / "tests/fixture",
        )

    def native(self) -> None:
        shell = self.shell.with_env({"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16"})
        Build(self.workspace, shell, self.output).native("testkit")

    def affected(self) -> Outcome | None:
        selected = Rust(self.workspace, self.shell).affected()
        if selected is None:
            self.shell.say("No Rust crate changed in the working-copy change.")
            return None
        return self.nextest("-E", selected)

    def nextest(self, *selection: str) -> Outcome:
        with (
            Budget.open(self.shell.env).acquire(self.shell, "nextest") as leased,
            Budget.open(leased.env).jobserver.acquire(leased) as built,
        ):
            return Validate(self.workspace, built, self.output).junit(*selection)

    def junit(self, *selection: str) -> Outcome:
        """Run nextest's `ci` profile and read its JUnit report."""
        metadata = json.loads(
            self.shell.read("cargo", "metadata", "--format-version", "1", "--no-deps"),
        )
        junit = Path(metadata["target_directory"]) / "nextest/ci/junit.xml"
        junit.unlink(missing_ok=True)
        code = self.shell.run(
            "cargo",
            "nextest",
            "run",
            "--workspace",
            "--all-features",
            "--locked",
            "--profile",
            "ci",
            "--no-fail-fast",
            *selection,
            check=False,
        )
        tally = Tally.open(junit)
        if tally is None:
            return Outcome(
                problems=(f"nextest exited {code} and wrote no JUnit report at {junit}",),
            )
        return Outcome(tally, () if code == 0 else (f"nextest exited {code}",))
