from itertools import filterfalse
import json
from pathlib import Path
import re
import time
from typing import TYPE_CHECKING, ClassVar, override

from tool.commands.build import Build
from tool.commands.check import Check
from tool.commands.generate import Generate
from tool.commands.mutants import Mutants
from tool.commands.size import Size
from tool.commands.test import Test
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.error import InvalidError
from tool.core.fingerprint import Fingerprint
from tool.core.meter import Meter
from tool.core.outcome import Outcome
from tool.core.report import Report
from tool.core.tally import Tally
from tool.core.verdicts import Verdicts
from tool.suite.rust import Rust

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace

    from tool.core.report import Body


class Validate(Command):
    name = "validate"
    LANES = ("unit", "storage", "server", "surface", "runtime", "remote", "demo-unit")
    BROWSER = Test.BROWSER
    STEPS = (
        "install",
        "generate",
        "contract",
        "fmt",
        "check",
        "shape",
        "py",
        "dead",
        "clippy",
        "native",
        "wasm",
        "wasm-testkit",
        "size",
        "deploy",
        "rust",
        *LANES,
        *BROWSER,
        "smoke",
    )
    # The development loop: one host build and what it proves, cached like the full run. The WASM,
    # size, deploy, hosted and browser steps prove the other targets and run before main moves.
    TARGETS: ClassVar[frozenset[str]] = frozenset(
        {"wasm", "wasm-testkit", "size", "deploy", "remote", *BROWSER},
    )
    DEV: ClassVar[tuple[str, ...]] = tuple(filterfalse(TARGETS.__contains__, STEPS))
    # Steps whose certifications run smaller in the development loop, so a dev pass never stands in
    # for a full one.
    CERTIFIED: ClassVar[frozenset[str]] = frozenset({"server"})
    # What each step needs to have passed first; everything else runs at once.
    NEEDS: ClassVar[dict[str, tuple[str, ...]]] = {
        "generate": ("install",),
        **dict.fromkeys(
            ("contract", "fmt", "check", "shape", "py", "dead", "clippy"),
            ("generate",),
        ),
        **dict.fromkeys(("native", "wasm", "wasm-testkit", "deploy", "rust"), ("generate",)),
        "size": ("wasm",),
        **dict.fromkeys(LANES, ("native",)),
        "remote": ("native", "deploy"),
        # The surface lane checks the packaged WASM artifact too.
        "surface": ("native", "wasm"),
        **dict.fromkeys(BROWSER, ("wasm", "wasm-testkit", "deploy")),
        "smoke": ("native",),
    }
    # The tracked files a step's verdict depends on. Rust-only steps key on the Rust sources and the
    # tool; every other cached step keys on the whole tree. install, generate and deploy always run.
    RUST: ClassVar[tuple[str, ...]] = (
        "crates/",
        "tools/",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain",
        ".config/",
    )
    INPUTS: ClassVar[dict[str, tuple[str, ...]]] = {
        **dict.fromkeys(("rust", "clippy", "native"), RUST),
        **dict.fromkeys(
            ("wasm", "wasm-testkit"),
            (*RUST, "packages/embedded/package.json", "pnpm-lock.yaml"),
        ),
        **dict.fromkeys(
            ("contract", "fmt", "check", "shape", "py", "dead", "size", *LANES, *BROWSER, "smoke"),
            (),
        ),
    }
    # What a whole-tree step never reads: Rust tests, benches and fuzz targets reach no artifact.
    UNREAD: ClassVar[re.Pattern[str]] = re.compile(r"crates/(fuzz/|[^/]+/(tests|benches)/)")
    # Steps whose output compiles the generated contract IDs in, so a rotated ID rebuilds them.
    ARTIFACTS = frozenset({"native", "wasm", "wasm-testkit"})
    # The definition of done for a lane: what its change touches, judged by the same gates CI runs.
    CHANGED = ("contract", "check", "affected", "mutants")
    # The last lines of a failed step's log its failure block shows.
    TAIL = 15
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
        parser.add_argument(
            "--dev",
            action="store_true",
            help=f"the development loop, host only: {', '.join(cls.DEV)}",
        )
        parser.add_argument(
            "--no-cache",
            action="store_true",
            help="run every step, even one whose inputs are unchanged since it last passed "
            "(verdicts are still recorded)",
        )
        parser.add_argument("--skip", nargs="+", default=[], metavar="STEP")
        parser.add_argument("--only", nargs="+", default=[], metavar="STEP")

    @override
    def run(self, args: Namespace) -> Outcome:
        bodies = self.changed() if args.changed else self.full()
        unknown = {*args.skip, *args.only} - bodies.keys()
        if unknown:
            expected = f"among {', '.join(bodies)}"
            raise InvalidError(what="steps", expected=expected, received=sorted(unknown))
        skipped = {
            *args.skip,
            *(["deploy"] if args.no_deploy else []),
            *(step for step in self.STEPS if args.dev and step not in self.DEV),
        }
        chosen = {step: bodies[step] for step in args.only or bodies if step not in skipped}
        name = args.name or time.strftime("%Y%m%d-%H%M%S")
        scope = "validate --changed" if args.changed else "validate"
        directory = args.out or self.workspace.scratch / "validate" / name
        report = Report.open(f"{scope} {name}", directory)

        def key(step: str) -> str | None:
            fingerprint = self.key(step)
            scaled = args.dev and step in self.CERTIFIED
            return fingerprint if fingerprint is None or not scaled else f"{fingerprint}:dev"

        cache = None if args.changed else (Verdicts(self.workspace.scratch / "validate/cache"), key)
        # The development loop runs the limits certifications at a tenth of their size.
        shell = self.shell.with_env({"EMBEDDED_CERTIFY": "0"}) if args.dev else self.shell
        report.run(
            chosen,
            shell,
            {} if args.changed else self.NEEDS,
            cache,
            refresh=args.no_cache,
        )
        self.show(report)
        self.output.result(f"report: {directory / 'report.json'}")
        return Outcome(
            problems=() if report.ok else (f"validation failed; see {directory / 'summary.txt'}",),
        )

    def show(self, report: Report) -> None:
        """Show the run's table, then a block for each step that failed on its own."""
        self.output.table(report.table())
        for step in report.steps:
            if step.state != "failed":
                continue
            failures = () if step.tally is None else step.tally.failures
            body = [
                *Report.clip(step.problems, 5),
                *(f"- {failure}" for failure in Report.clip(failures, 20)),
            ]
            if step.log is not None:
                log = Path(step.log)
                tail = log.read_text(errors="replace").splitlines()[-self.TAIL :]
                body += ["", *tail] if tail else []
            self.output.failure(step.name, body, None if step.log is None else Path(step.log))

    def key(self, step: str) -> str | None:
        """Fingerprint `step`'s inputs as they are now, or `None` for a step that always runs."""
        if step not in self.INPUTS:
            return None
        fingerprint = Fingerprint.open(self.shell, self.workspace.root)
        inputs = self.INPUTS[step]
        return fingerprint.of(
            *inputs,
            masked=step not in self.ARTIFACTS,
            without=None if inputs else self.UNREAD,
        )

    def full(self) -> dict[str, Body]:
        workspace = self.workspace
        bodies: dict[str, Body] = {
            "install": lambda shell: Validate(workspace, shell, self.output).install(),
            "generate": lambda shell: Generate(workspace, shell, self.output).write(),
            "contract": lambda shell: Check(workspace, shell, self.output).contract(),
            "fmt": lambda shell: Check(workspace, shell, self.output).fmt(),
            "check": lambda shell: Check(workspace, shell, self.output).vp(),
            "shape": lambda shell: Check(workspace, shell, self.output).shape(),
            "py": lambda shell: Check(workspace, shell, self.output).py(),
            "dead": lambda shell: Check(workspace, shell, self.output).dead(),
            "clippy": lambda shell: Check(workspace, shell, self.output).clippy(),
            "native": lambda shell: Validate(workspace, shell, self.output).native(),
            "wasm": lambda shell: Validate(workspace, shell, self.output).wasm(),
            "wasm-testkit": lambda shell: Validate(workspace, shell, self.output).wasm(
                testkit=True,
            ),
            "size": lambda shell: Validate(workspace, shell, self.output).size(),
            "deploy": lambda shell: Validate(workspace, shell, self.output).deploy(),
            "rust": lambda shell: Validate(workspace, shell, self.output).nextest(),
            **{lane: self.lane(lane) for lane in self.LANES},
            **{name: self.project(name) for name in self.BROWSER},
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

    def project(self, name: str) -> Body:
        return lambda shell: Test(self.workspace, shell, self.output).project(name)

    def lane(self, name: str) -> Body:
        return lambda shell: Test(self.workspace, shell, self.output).lane(name)

    def install(self) -> None:
        self.shell.run("pnpm", "install")

    def wasm(self, *, testkit: bool = False) -> None:
        Build(self.workspace, self.shell, self.output).wasm(testkit=testkit)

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
            meter=Meter("nextest"),
        )
        tally = Tally.open(junit)
        if tally is None:
            return Outcome(
                problems=(f"nextest exited {code} and wrote no JUnit report at {junit}",),
            )
        return Outcome(tally, () if code == 0 else (f"nextest exited {code}",))
