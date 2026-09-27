import time
from typing import TYPE_CHECKING, ClassVar

from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.lock import Lock
from tool.core.screen import Screen
from tool.core.table import Table

if TYPE_CHECKING:
    from tool.core.budget import Holder


class Status(Command):
    """`tool budget`: the jobserver builds draw from, and who holds each slot and lock now."""

    name = "budget"
    reads = False
    summary = "Show who holds the machine budget: tokens, slots, locks."
    panel = "Measure"
    verdict = False
    examples = (
        ("tool budget", "what every lane holds right now"),
        ("tool budget | grep w-toolux", "one lane's holds"),
    )
    # Machine-wide locks beside the slots, by file, and what each serializes.
    LOCKS: ClassVar[tuple[tuple[str, str], ...]] = (("codegen.lock", "codegen"),)

    @Command.line
    def run(self) -> None:
        budget = Budget.open(self.shell.env)
        holders = budget.holders(self.shell)
        self.output.table(self.overview(budget, holders))
        if holders:
            self.output.result()
            self.output.table(self.holders(holders))

    def overview(self, budget: Budget, holders: list[Holder]) -> Table:
        jobserver = budget.jobserver
        owner = jobserver.owner
        served = (
            (f"{jobserver.tokens} tokens, idle (the next build starts it)", "dim")
            if owner is None
            else (f"{owner.tokens} tokens, served by pid {owner.pid}", "")
        )
        held = len(holders)
        free = budget.slots - held
        slots = (
            f"{held} of {budget.slots} held, {free} free, {budget.cores} cores each",
            "warn" if free == 0 else "",
        )
        rows = [
            (("budget", "label"), (str(budget.directory), "dim")),
            (("jobserver", "label"), served),
            (("slots", "label"), slots),
        ]
        for file, what in self.LOCKS:
            fields = Lock.holder(budget.directory / file)
            rows.append(
                (
                    (what, "label"),
                    ("free", "dim")
                    if fields is None
                    else (
                        f"held by {fields.get('lane', '?')} (pid {fields.get('pid', '?')})",
                        "warn",
                    ),
                ),
            )
        return Table(("", ""), tuple(rows))

    @staticmethod
    def holders(holders: list[Holder]) -> Table:
        """One row per process, with every slot it holds: a step can take several."""
        now = time.time()
        grouped: dict[int, list[Holder]] = {}
        for holder in holders:
            grouped.setdefault(holder.pid, []).append(holder)
        rows = tuple(
            (
                (first.lane, "hit"),
                (str(pid), "dim"),
                (",".join(str(holder.slot) for holder in held), "bold"),
                (Screen.span(now - first.since), ""),
                (first.command, ""),
            )
            for pid, held in sorted(grouped.items(), key=lambda item: item[1][0].since)
            for first in held[:1]
        )
        return Table(
            ("lane", "pid", "slots", "held", "command"),
            rows,
            right=frozenset({1, 3}),
            wide=4,
        )
