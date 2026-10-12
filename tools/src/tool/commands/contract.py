import json
from pathlib import Path
import sys
from typing import Annotated

import typer

from tool.contract.contract import Contract
from tool.contract.declaration import Declaration
from tool.core.command import Command
from tool.core.table import Table


class Contracts(Command):
    """`tool contract`: derive the identities, and write or check every generated output."""

    name = "contract"
    summary = "Derive contract identities; rewrite outputs that drifted."
    panel = "Build"
    examples = (
        ("tool contract", "rewrite what drifted"),
        ("tool contract --check", "fail on drift instead of writing"),
        ("tool contract --ids a.json b.json", "two declarations' identities"),
    )

    @Command.line
    def run(
        self,
        declarations: Annotated[
            list[Path] | None,
            typer.Argument(
                metavar="DECLARATION",
                exists=True,
                dir_okay=False,
                help=f"With --ids: JSON declarations to derive from (default {Declaration.PATH}).",
                show_default=False,
            ),
        ] = None,
        *,
        check: Annotated[bool, typer.Option(help="Fail on drift instead of writing.")] = False,
        ids: Annotated[
            bool,
            typer.Option(help="Print the identities as JSON on stdout and exit."),
        ] = False,
    ) -> None:
        if ids:
            contracts = Contract.open(
                self.workspace,
                self.shell.logged(Path("/dev/null")),
                declarations or None,
            )
            sys.stdout.write(f"{json.dumps([contract.ids for contract in contracts])}\n")
            return
        staged = [] if check else Contract.stage(self.workspace, self.shell)
        [contract] = Contract.open(self.workspace, self.shell)
        if check:
            contract.check(self.workspace, self.shell)
            rewritten: list[Path] = []
        else:
            rewritten = sorted({*staged, *contract.write(self.workspace, self.shell)})
        root = self.workspace.root
        # An identity's first 16 hex digits tell two apart; `--ids` prints them whole.
        rows = tuple(
            ((name, "label"), (f"{value[: len('sha256:') + 16]}…", "dim"))
            for name, value in contract.ids.items()
        )
        rows += (
            (
                ("outputs", "label"),
                ("unchanged", "ok")
                if not rewritten
                else (", ".join(str(path.relative_to(root)) for path in rewritten), "warn"),
            ),
        )
        self.output.table(Table(("", ""), rows))
