import time
from typing import Annotated

import typer

from tool.core.checkout import Checkout
from tool.core.command import Command
from tool.core.deployments import Deployments
from tool.core.screen import Screen
from tool.core.table import Table


class Dev(Command):
    """`tool dev`: the lease on the shared dev and fixture deployments, and a deploy under it."""

    name = "dev"
    reads = False
    summary = "Lease the shared dev deployments; deploy a revision."
    panel = "Integrate"
    verbs = ("status", "deploy", "wipe")
    examples = (
        ("tool dev status", "who holds the deployments, and for how long"),
        ("tool dev deploy main", "deploy main to dev and the fixture, under the lease"),
        ("tool dev wipe", "clear both deployments' documents, under the lease"),
    )
    # The scratch workspace a deploy of another revision builds in.
    CHECKOUT = "deploy"

    @Command.line
    def status(self) -> None:
        """Show who holds the lease on the shared deployments, and where they are."""
        deployments = Deployments.open(self.shell.env)
        holder = deployments.holder(self.shell)
        fixture = self.workspace.dotenv(self.workspace.package / "tests/fixture/.env.local")
        lease = ("free", "dim")
        if holder is not None:
            held = Screen.span(time.time() - holder.since)
            lease = (f"held by {holder.lane} `{holder.command}` (pid {holder.pid}, {held})", "warn")
        rows = (
            (("lease", "label"), lease),
            (("lock", "label"), (str(deployments.path), "dim")),
            (("dev", "label"), (self.workspace.deployment_url() or "none configured", "")),
            (
                ("fixture", "label"),
                (fixture.get("VITE_CONVEX_URL") or fixture.get("CONVEX_URL") or "none", ""),
            ),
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
        """Deploy a revision to the dev and fixture deployments, holding the lease."""
        checkout, shell = Checkout(self.workspace, self.shell, self.output).at(
            self.CHECKOUT,
            revision,
        )
        with Deployments.open(shell.env).hold(shell, "deploy") as leased:
            for cwd in (checkout.root, checkout.package / "tests/fixture"):
                leased.run(checkout.vp, "exec", "convex", "dev", "--once", cwd=cwd)
        self.output.result(f"deployed {revision} from {checkout.root}")

    @Command.line
    def wipe(self) -> None:
        """Clear the dev and fixture deployments' tables, holding the lease."""
        deployments = Deployments.open(self.shell.env)
        with deployments.hold(self.shell, "wipe") as leased:
            deployments.wipe(leased, self.workspace)
        self.output.result("wiped the dev and fixture deployments")
