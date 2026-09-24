import json
from pathlib import Path
import sys
from typing import TYPE_CHECKING, override

from tool.contract.contract import Contract
from tool.contract.declaration import Declaration
from tool.core.command import Command

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Contracts(Command):
    """`tool contract`: derive the identities, and write or check every generated output."""

    name = "contract"
    summary = (
        f"Derive the contract identities from {Declaration.PATH}, the compilers' view of each "
        "boundary and the drawn set's frames, and write every generated output."
    )

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("--check", action="store_true", help="fail on drift instead of writing")
        parser.add_argument(
            "--ids",
            nargs="*",
            type=Path,
            metavar="DECLARATION",
            help=(
                "print the identities each declaration, a JSON file, yields (default "
                f"{Declaration.PATH}) as JSON and exit"
            ),
        )

    @override
    def run(self, args: Namespace) -> None:
        if args.ids is not None:
            contracts = Contract.open(
                self.workspace,
                self.shell.logged(Path("/dev/null")),
                args.ids or None,
            )
            sys.stdout.write(f"{json.dumps([contract.ids for contract in contracts])}\n")
            return
        [contract] = Contract.open(self.workspace, self.shell)
        if args.check:
            contract.check(self.workspace)
        else:
            contract.write(self.workspace, self.shell)
