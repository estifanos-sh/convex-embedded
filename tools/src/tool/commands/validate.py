from enum import StrEnum
import json
from pathlib import Path
import re
import time
from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.commands.check import Check
from tool.core.command import Command
from tool.core.error import InvalidError
from tool.core.fingerprint import Fingerprint
from tool.core.outcome import Outcome
from tool.core.patch import Patch
from tool.core.report import Report
from tool.core.verdicts import Verdicts

if TYPE_CHECKING:
    from tool.core.report import Body


class Step(StrEnum):
    """A static gate `validate` can run."""

    CONTRACT = "contract"
    FMT = "fmt"
    CHECK = "check"
    SHAPE = "shape"
    PY = "py"
    DEAD = "dead"
    CLIPPY = "clippy"


class Validate(Command):
    name = "validate"
    STEPS = ("contract", "fmt", "check", "shape", "py", "dead", "clippy")
    # The tracked files a step's verdict depends on. Rust-only steps key on the Rust sources and the
    # tool; every other step keys on the whole tree.
    RUST: ClassVar[tuple[str, ...]] = (
        "crates/",
        "tools/",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain",
        ".config/",
    )
    INPUTS: ClassVar[dict[str, tuple[str, ...]]] = {
        **dict.fromkeys(("fmt", "clippy"), RUST),
        **dict.fromkeys(("contract", "check", "shape", "py", "dead"), ()),
    }
    # The gates a change's touched paths select, first match wins; any other path (docs,
    # configuration) is formatting `vp check` owns.
    GATES: ClassVar[tuple[tuple[re.Pattern[str], tuple[str, ...]], ...]] = (
        (re.compile(r"tools/"), ("py", "shape", "dead")),
        (
            re.compile(r"crates/|Cargo\.(toml|lock)$|rust-toolchain|\.config/"),
            ("contract", "fmt", "clippy", "shape"),
        ),
        (re.compile(r"\.ast-grep/|sgconfig\.yml$"), ("shape",)),
        (re.compile(r"docs/content/|packages/embedded/README\.md$"), ("check", "shape")),
        (re.compile(r"packages/embedded/src/"), ("contract", "check", "shape", "dead")),
        (
            re.compile(r"packages/|demos/|package\.json$|pnpm-|tsconfig|vite\.config"),
            ("check", "shape", "dead"),
        ),
        (re.compile(r""), ("check",)),
    )
    summary = "Run the static gates as one report; skip gates whose inputs passed."
    panel = "Check"
    greedy = ("--only", "--skip")
    examples = (
        ("tool validate", "every static gate"),
        ("tool validate --changed", "the gates the lane's change selects"),
        ("tool validate --only py dead", "two gates"),
    )

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        name: Annotated[
            str | None,
            typer.Argument(metavar="NAME", help="The report's name.", show_default="a timestamp"),
        ] = None,
        *,
        changed: Annotated[
            bool,
            typer.Option("--changed", help="Only the gates the working-copy change selects."),
        ] = False,
        only: Annotated[
            list[Step] | None,
            typer.Option(metavar="STEP...", help="Run only these gates.", show_default=False),
        ] = None,
        skip: Annotated[
            list[Step] | None,
            typer.Option(metavar="STEP...", help="Skip these gates.", show_default=False),
        ] = None,
        no_cache: Annotated[
            bool,
            typer.Option(
                "--no-cache",
                help="Run every gate, even one whose inputs passed before; verdicts still record.",
            ),
        ] = False,
        out: Annotated[
            Path | None,
            typer.Option(help="The report directory.", show_default="target/tool/validate/NAME"),
        ] = None,
        landing: Annotated[
            str | None,
            typer.Option(
                "--landing",
                metavar="REV",
                help="A landing's gates instead: what the diff from REV selects.",
                show_default=False,
            ),
        ] = None,
        plan: Annotated[
            bool,
            typer.Option("--plan", help="Print the chosen gates (JSON); run none."),
        ] = False,
        fail_fast: Annotated[
            bool,
            typer.Option("--fail-fast", help="Stop at the first failed gate; `--landing` does."),
        ] = False,
    ) -> Outcome:
        picked = [step.value for step in only or ()]
        dropped = [step.value for step in skip or ()]
        if changed:
            bodies = self.landing(Patch(self.workspace, self.shell, self.output).paths())
        elif landing is not None:
            bodies = self.landing(
                self.shell.read("jj", "diff", "--name-only", "--from", landing).split(),
            )
        else:
            bodies = self.gates()
        unknown = {*dropped, *picked} - bodies.keys()
        if unknown:
            expected = f"among {', '.join(bodies)}"
            raise InvalidError(what="steps", expected=expected, received=sorted(unknown))
        chosen = {step: bodies[step] for step in picked or bodies if step not in dropped}
        if plan:
            self.output.result(json.dumps({"steps": list(chosen)}))
            return Outcome()
        scope = "validate --changed" if changed else "land" if landing else "validate"
        stop = fail_fast or landing is not None
        report = self.execute(chosen, scope, name, out, refresh=no_cache, stop=stop)
        return Outcome(
            problems=()
            if report.ok
            else (f"validation failed; see {report.directory / 'summary.txt'}",),
        )

    def execute(  # noqa: PLR0913 -- a run's gates, its name and where it reports
        self,
        chosen: dict[str, Body],
        scope: str,
        name: str | None = None,
        out: Path | None = None,
        *,
        refresh: bool = False,
        stop: bool = False,
    ) -> Report:
        """Run `chosen`, cached, and show it; `stop` ends the run at the first failure."""
        name = name or time.strftime("%Y%m%d-%H%M%S")
        directory = out or self.workspace.scratch / "validate" / name
        report = Report.open(f"{scope} {name}", directory)
        cache = (Verdicts(self.workspace.scratch / "validate/cache"), self.key)
        report.run(chosen, self.shell, {}, cache, refresh=refresh, stop=stop)
        self.show(report)
        self.output.result(f"report: {directory / 'report.json'}")
        return report

    def show(self, report: Report) -> None:
        """Show the run's table, then a block for each gate that failed."""
        self.output.table(report.table())
        for step in report.steps:
            if step.state != "failed":
                continue
            log = None if step.log is None else Path(step.log)
            lines = [] if log is None else log.read_text(errors="replace").splitlines()
            self.output.failure(step.name, lines, log, list(Report.clip(step.problems, 5)))
        if report.cancelled:
            failed = [step.name for step in report.steps if step.state == "failed"]
            self.output.warning(
                f"stopped at the first failure ({', '.join(failed)}); "
                f"cancelled {', '.join(report.cancelled)}",
            )

    def key(self, step: str) -> str | None:
        """Fingerprint `step`'s inputs as they are now, or `None` for a step that always runs."""
        if step not in self.INPUTS:
            return None
        fingerprint = Fingerprint.open(self.shell, self.workspace.root)
        return fingerprint.of(*self.INPUTS[step], masked=True)

    def gates(self) -> dict[str, Body]:
        workspace = self.workspace
        return {
            "contract": lambda shell: Check(workspace, shell, self.output).contract(),
            "fmt": lambda shell: Check(workspace, shell, self.output).fmt(),
            "check": lambda shell: Check(workspace, shell, self.output).vp(),
            "shape": lambda shell: Check(workspace, shell, self.output).shape(),
            "py": lambda shell: Check(workspace, shell, self.output).py(),
            "dead": lambda shell: Check(workspace, shell, self.output).dead(),
            "clippy": lambda shell: Check(workspace, shell, self.output).clippy(),
        }

    def landing(self, paths: list[str]) -> dict[str, Body]:
        """Return the gates a diff touching `paths` selects, in `STEPS` order."""
        gates = (next(g for p, g in self.GATES if p.match(path)) for path in paths)
        wanted = {step for each in gates for step in each}
        return {step: body for step, body in self.gates().items() if step in wanted}
