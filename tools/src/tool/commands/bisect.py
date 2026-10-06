from dataclasses import asdict, dataclass
from enum import StrEnum
import json
import time
from typing import TYPE_CHECKING, Annotated

import typer

from tool.commands.validate import Validate
from tool.core.checkout import Checkout
from tool.core.choice import Choice
from tool.core.command import Command
from tool.core.error import InvalidError
from tool.core.table import Table

if TYPE_CHECKING:
    from pathlib import Path


class Probe(StrEnum):
    """A test step a bisection can judge a revision by."""

    UNIT = "unit"
    STORAGE = "storage"
    SERVER = "server"
    SURFACE = "surface"
    RUNTIME = "runtime"
    REMOTE = "remote"
    DEMO_UNIT = "demo-unit"
    DEMO = "demo"
    BROWSER = "browser"
    WEBKIT = "webkit"
    PAGED_CHROMIUM = "paged-chromium"
    PAGED_WEBKIT = "paged-webkit"
    SMOKE = "smoke"
    COST = "cost"
    EXPO_EXPORT = "expo-export"
    RUST = "rust"


@dataclass(frozen=True, slots=True)
class Trial:
    """One revision a bisection ran its lane at, and the verdict."""

    commit: str
    change: str
    title: str
    passed: bool
    failed: tuple[str, ...]
    report: str


class Bisect(Command):
    """`tool bisect`: find the first revision a lane fails at, building and deploying each one."""

    name = "bisect"
    reads = False
    summary = "Find the first revision between two at which a lane fails."
    panel = "Integrate"
    examples = (
        ("tool bisect main~8 main --lane demo", "the commit that broke the demo lane"),
        ("tool bisect abc def --lane runtime", "between two revisions, on the host"),
    )
    # The scratch workspace each revision is built and tested in.
    CHECKOUT = "bisect"

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        good: Annotated[str, typer.Argument(metavar="GOOD", help="A revision the lane passes at.")],
        bad: Annotated[str, typer.Argument(metavar="BAD", help="A later one it fails at.")],
        *,
        lane: Annotated[
            Probe,
            typer.Option(
                "--lane",
                click_type=Choice("lane", Probe),
                help="The test step that judges each revision.",
            ),
        ],
        cloud: Annotated[
            bool,
            typer.Option(
                "--cloud",
                help="Judge hosted lanes on the shared deployments under the lease instead.",
            ),
        ] = False,
        file: Annotated[
            list[str] | None,
            typer.Option(
                help="Judge by the test files matching this filter alone; repeatable.",
                show_default=False,
            ),
        ] = None,
        name: Annotated[
            str | None,
            typer.Option(
                help="Judge by the tests whose name matches alone.",
                show_default=False,
            ),
        ] = None,
    ) -> None:
        """Halve `good..bad` until one commit separates a pass from a failure.

        With `file` or `name`, a revision passes when the tests they name pass, so another failing
        test in the lane does not steer the bisection.
        """
        filters = (*(file or ()), *(("-t", name) if name else ()))
        if filters and lane not in Validate.FILTERED:
            raise InvalidError(
                what="--file and --name",
                expected=f"with a vitest lane ({', '.join(sorted(Validate.FILTERED))})",
                received=lane,
            )
        commits = self.range(good, bad)
        directory = self.workspace.scratch / "bisect" / time.strftime("%Y%m%d-%H%M%S")
        trials: list[Trial] = []
        low, high = -1, len(commits) - 1
        while high - low > 1:
            middle = (low + high) // 2
            self.output.progress(
                f"bisect: {high - low - 1} revisions left; trying {commits[middle][:12]}",
            )
            trial = self.trial(
                commits[middle],
                lane,
                directory / f"{len(trials) + 1}",
                cloud=cloud,
                filters=filters,
            )
            trials.append(trial)
            self.record(directory, trials)
            if trial.passed:
                low = middle
            else:
                high = middle
        first = commits[high]
        self.output.table(self.table(trials))
        title = self.one(first, "description.first_line()")
        self.output.result(f"first failing {lane}: {first[:12]} {title}; steps in {directory}")

    def range(self, good: str, bad: str) -> list[str]:
        """Return the commits after `good` up to `bad`, oldest first, which must be one line."""
        listed = self.shell.read(
            "jj",
            "log",
            "--no-graph",
            "--reversed",
            "-r",
            f"({good})..({bad})",
            "-T",
            'commit_id ++ "\\n"',
        ).split()
        if not listed or listed[-1] != self.one(bad, "commit_id"):
            raise InvalidError(what=f"{good}..{bad}", expected="a range ending at BAD")
        if self.one(f"({good})..({bad}) & merges()", "commit_id"):
            raise InvalidError(what=f"{good}..{bad}", expected="a line of commits, no merge")
        return listed

    def trial(
        self,
        commit: str,
        lane: str,
        out: Path,
        *,
        cloud: bool,
        filters: tuple[str, ...] = (),
    ) -> Trial:
        """Build what `lane` needs at `commit`, run it, and judge it.

        A hosted lane runs against a private backend deployed from `commit`, or under `cloud` on
        the shared deployments, deployed first under the lease.
        """
        checkout, shell = Checkout(self.workspace, self.shell, self.output).at(
            self.CHECKOUT,
            commit,
        )
        report = Validate(checkout, shell, self.output).hosted(
            {lane},
            f"bisect {lane}",
            commit[:12],
            out,
            cloud=cloud,
            refresh=True,
            filters=filters,
        )
        failed = tuple(step.name for step in report.steps if step.state == "failed")
        return Trial(
            commit,
            self.one(commit, "change_id.short(12)"),
            self.one(commit, "description.first_line()"),
            passed=report.ok,
            failed=failed,
            report=str(out / "report.json"),
        )

    @staticmethod
    def record(directory: Path, trials: list[Trial]) -> None:
        directory.mkdir(parents=True, exist_ok=True)
        steps = [asdict(trial) for trial in trials]
        (directory / "steps.json").write_text(json.dumps(steps, indent=2))

    @staticmethod
    def table(trials: list[Trial]) -> Table:
        rows = tuple(
            (
                (trial.change, "change"),
                ("✓ passed", "ok") if trial.passed else ("✕ failed", "fail"),
                (", ".join(trial.failed), "dim"),
                (trial.title, ""),
            )
            for trial in trials
        )
        return Table(("change", "verdict", "failed", "title"), rows, wide=3, fit=True)

    def one(self, revset: str, field: str) -> str:
        return self.shell.read("jj", "log", "--no-graph", "-r", revset, "-T", field).strip()
