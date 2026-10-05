from typing import TYPE_CHECKING

from tool.commands.bisect import Bisect, Probe
from tool.commands.validate import Validate
from tool.core.checkout import Checkout
from tool.core.command import Command
from tool.core.error import FailureError

if TYPE_CHECKING:
    from pathlib import Path


class Main(Command):
    """`tool main`: the slow suites against main's head, bisecting failures from the last green."""

    name = "main"
    reads = False
    summary = "Certify main's head with the slow suites; bisect failures."
    panel = "Integrate"
    examples = (("tool main", "certify main's head, or name the commit each failure began at"),)
    # The scratch workspace main's head is built and tested in; main itself never moves.
    CHECKOUT = "main"
    # What a landing leaves to main: everything deployed, hosted, in a browser or counted at
    # certification size, and the packaged builds' own checks.
    SLOW = ("deploy", "remote", "demo", *Validate.BROWSER, "cost", "smoke", "expo-export")

    @Command.line
    def run(self) -> None:
        """Run the slow suites at main's head; on failure bisect each failing step from green."""
        head = self.one("main", "commit_id")
        checkout, shell = Checkout(self.workspace, self.shell, self.output).at(self.CHECKOUT, head)
        validate = Validate(checkout, shell, self.output)
        report = validate.execute(
            validate.closure(set(self.SLOW)),
            Validate.NEEDS,
            "main",
            head[:12],
            self.workspace.scratch / "main" / head[:12],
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
                    Bisect(self.workspace, self.shell, self.output).run(
                        green,
                        head,
                        lane=Probe(step),
                    )
        else:
            self.output.warning("no earlier green main to bisect from")
        raise FailureError(
            what=f"main at {head[:12]}",
            detail=f"{', '.join(failed)} failed; see {report.directory / 'summary.txt'}",
        )

    @property
    def green(self) -> Path:
        """Where the last main every slow suite passed at is recorded."""
        return self.workspace.scratch / "main/green"

    def one(self, revset: str, field: str) -> str:
        return self.shell.read("jj", "log", "--no-graph", "-r", revset, "-T", field).strip()
