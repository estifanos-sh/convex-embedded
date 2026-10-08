from typing import TYPE_CHECKING, Annotated

import typer

from tool.commands.bisect import Bisect, Probe
from tool.commands.validate import Validate
from tool.core.budget import LANDING
from tool.core.checkout import Checkout
from tool.core.command import Command
from tool.core.error import FailureError

if TYPE_CHECKING:
    from pathlib import Path


class Main(Command):
    """`tool main`: every test step against main's head, bisecting failures from the last green."""

    name = "main"
    reads = False
    summary = "Certify main's head with every test step; bisect failures."
    panel = "Integrate"
    examples = (
        ("tool main", "main's head against private local backends"),
        ("tool main --cloud", "against the shared dev and fixture deployments"),
    )
    # The scratch workspace main's head is built and tested in; main itself never moves.
    CHECKOUT = "main"
    # A landing runs no test, so main runs them all: the Rust tests, every vitest lane, the demo,
    # the browser projects, and the packaged builds' own checks.
    STEPS = frozenset(
        {"rust", *Validate.LANES, "demo", *Validate.BROWSER, "smoke", "expo-export"},
    )

    @Command.line
    def run(
        self,
        *,
        cloud: Annotated[
            bool,
            typer.Option(
                "--cloud",
                help="Deploy to the shared dev and fixture deployments under the lease instead.",
            ),
        ] = False,
    ) -> None:
        """Run every test step at main's head; on failure bisect each failing step from green."""
        head = self.one("main", "commit_id")
        checkout, shell = Checkout(self.workspace, self.shell, self.output).at(self.CHECKOUT, head)
        # Certifying main is landing work: its steps take the budget's landing slots ahead of lanes.
        shell = shell.with_env({LANDING: "1"})
        out = self.workspace.scratch / "main" / head[:12]
        report = Validate(checkout, shell, self.output).hosted(
            set(self.STEPS),
            "main",
            head[:12],
            out,
            cloud=cloud,
        )
        if report.ok:
            self.green.parent.mkdir(parents=True, exist_ok=True)
            self.green.write_text(head)
            self.output.result(f"main is green at {head[:12]}")
            return
        failed = [step.name for step in report.steps if step.state == "failed"]
        green = self.green.read_text().strip() if self.green.is_file() else None
        if green and green != head:
            for step in failed:
                if step in {probe.value for probe in Probe}:
                    Bisect(self.workspace, self.shell.with_env({LANDING: "1"}), self.output).run(
                        green,
                        head,
                        lane=Probe(step),
                        cloud=cloud,
                    )
        else:
            self.output.warning("no earlier green main to bisect from")
        raise FailureError(
            what=f"main at {head[:12]}",
            detail=f"{', '.join(failed)} failed; see {report.directory / 'summary.txt'}",
        )

    @property
    def green(self) -> Path:
        """Where the last main every test step passed at is recorded."""
        return self.workspace.scratch / "main/green"

    def one(self, revset: str, field: str) -> str:
        return self.shell.read("jj", "log", "--no-graph", "-r", revset, "-T", field).strip()
