import time
from typing import TYPE_CHECKING

from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.lock import Lock
from tool.core.screen import Screen
from tool.core.table import Table

if TYPE_CHECKING:
    from collections.abc import Mapping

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
        held = sum(holder.slot < budget.slots for holder in holders)
        landing = len(holders) - held
        free = budget.slots - held
        shared = f"{held} of {budget.slots} held, {free} free, {budget.cores} cores each"
        slots = (
            f"{shared}; {landing} of {budget.reserved} landing slots held",
            "warn" if free == 0 else "",
        )
        rows = [
            (("budget", "label"), (str(budget.directory), "dim")),
            (("jobserver", "label"), served),
            (("slots", "label"), slots),
            (("gate", "label"), self.gate(budget)),
        ]
        return Table(("", ""), tuple(rows))

    def gate(self, budget: Budget) -> tuple[str, str]:
        fields = Lock.holder(budget.gate)
        if fields is None:
            return self.collector(None, [], time.time())
        opened = Lock.owners(self.shell, [budget.gate]).get(budget.gate.name, [])
        return self.collector(fields, sorted({pid for pid, _ in opened}), time.time())

    @staticmethod
    def collector(
        fields: Mapping[str, object] | None,
        opened: list[int],
        now: float,
    ) -> tuple[str, str]:
        """Who holds `gate.lock` exclusively while it collects every slot, and who waits on it."""
        if fields is None:
            return ("free", "dim")
        pid = fields.get("pid")
        if pid is None:
            # A holder that has not named itself yet, or one running a build that never does.
            return (f"held, unnamed; open in: {', '.join(map(str, opened)) or 'none'}", "warn")
        since = fields.get("since")
        held = Screen.span(now - since) if isinstance(since, (int, float)) else "?"
        waiting = ", ".join(str(each) for each in opened if each != pid) or "none"
        return (
            (
                f"held by {fields.get('lane', '?')} `{fields.get('command', '?')}` "
                f"(pid {pid}, {held}) collecting {fields.get('collecting', '?')} slots; "
                f"waiting: {waiting}"
            ),
            "warn",
        )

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
