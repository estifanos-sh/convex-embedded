import time
from typing import Annotated

import typer

from tool.core.checkout import Checkout
from tool.core.command import Command
from tool.core.deployments import Deployments
from tool.core.screen import Screen
from tool.core.table import Table


class Dev(Command):
    """`tool dev`: the lease on the shared dev deployment, and a deploy under it."""

    name = "dev"
    summary = "Lease the shared dev deployment; deploy a revision."
    panel = "Integrate"
    verbs = ("status", "deploy", "wipe")
    examples = (
        ("tool dev status", "who holds the deployment, and for how long"),
        ("tool dev deploy main", "deploy main to dev, under the lease"),
        ("tool dev wipe", "clear the deployment's documents, under the lease"),
    )
    # The scratch workspace a deploy of another revision builds in.
    CHECKOUT = "deploy"

    @Command.line
    def status(self) -> None:
        """Show who holds the lease on the shared deployment, and where it is."""
        deployments = Deployments.open(self.shell.env)
        holder = deployments.holder(self.shell)
        lease = ("free", "dim")
        if holder is not None:
            held = Screen.span(time.time() - holder.since)
            lease = (f"held by {holder.lane} `{holder.command}` (pid {holder.pid}, {held})", "warn")
        rows = (
            (("lease", "label"), lease),
            (("lock", "label"), (str(deployments.path), "dim")),
            (("dev", "label"), (self.workspace.deployment_url() or "none configured", "")),
        )
        self.output.table(Table(("", ""), rows))

    @Command.line
    def deploy(
        self,
        revision: Annotated[
            str,
            typer.Argument(metavar="REV", help="The revision to deploy.", show_default=False),
        ],
    ) -> None:
        """Deploy a revision to the dev deployment, holding the lease."""
        checkout, shell = Checkout(self.workspace, self.shell, self.output).at(
            self.CHECKOUT,
            revision,
        )
        with Deployments.open(shell.env).hold(shell, "deploy") as leased:
            leased.run(checkout.vp, "exec", "convex", "dev", "--once", cwd=checkout.root)
        self.output.result(f"deployed {revision} from {checkout.root}")

    @Command.line
    def wipe(self) -> None:
        """Clear the dev deployment's tables, holding the lease."""
        deployments = Deployments.open(self.shell.env)
        with deployments.hold(self.shell, "wipe") as leased:
            deployments.wipe(leased, self.workspace)
        self.output.result("wiped the dev deployment")
