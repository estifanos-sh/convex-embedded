import time
from typing import TYPE_CHECKING, override

from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.screen import Screen
from tool.core.table import Table

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Status(Command):
    """`tool budget`: the jobserver builds draw from and the slots held right now."""

    name = "budget"
    summary = (
        "The machine budget every `tool` process shares: the jobserver builds draw from, and "
        "the slots held for test runs (by lane, command and pid)."
    )

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None: ...

    @override
    def run(self, args: Namespace) -> None:
        budget = Budget.open(self.shell.env)
        jobserver = budget.jobserver
        owner = jobserver.owner
        self.output.result(f"budget {budget.directory}")
        if owner is None:
            self.output.result(
                f"jobserver: not running; the next build starts it with {jobserver.tokens} tokens",
            )
        else:
            self.output.result(
                f"jobserver: {owner.tokens} tokens at {jobserver.fifo}, owned by pid {owner.pid}",
            )
        holders = {holder.slot: holder for holder in budget.holders()}
        now = time.time()
        rows = tuple(
            (
                (str(slot), "dim"),
                ("free", "dim"),
                ("", ""),
                ("", ""),
                ("", ""),
            )
            if (holder := holders.get(slot)) is None
            else (
                (str(slot), "bold"),
                (holder.lane, "hit"),
                (str(holder.pid), "dim"),
                (Screen.span(now - holder.since), ""),
                (holder.command, "bold"),
            )
            for slot in range(budget.slots)
        )
        self.output.table(
            Table(
                ("slot", "lane", "pid", "held", "command"),
                rows,
                title=f"slots: {len(holders)} of {budget.slots} held, {budget.cores} cores each",
                right=frozenset({0, 2, 3}),
            ),
        )
