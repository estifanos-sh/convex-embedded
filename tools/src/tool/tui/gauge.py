from dataclasses import dataclass, field
from typing import TYPE_CHECKING

from tool.commands.budget import Status
from tool.core.budget import Budget
from tool.core.change import Change
from tool.core.output import Output
from tool.core.screen import Screen
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from tool.core.budget import Holder
    from tool.core.table import Table


@dataclass(frozen=True, slots=True)
class Gauge:
    """The machine budget and the checkout as the TUI last read them."""

    checkout: str = ""
    change: str = ""
    slots: int = 0
    cores: int = 0
    tokens: int = 0
    # The pid serving the jobserver, or 0 while it is idle.
    owner: int = 0
    holders: tuple[Holder, ...] = ()
    builds: str = ""
    overview: Table | None = None
    table: Table | None = None
    # Slots held at each earlier reading, oldest first, for the header's sparkline.
    history: tuple[int, ...] = field(default=())

    HISTORY = 48

    @classmethod
    def open(cls, previous: Gauge | None = None) -> Gauge:
        """Read the budget now (and the checkout's change, once), keeping `previous`'s history."""
        workspace = Workspace.open()
        output = Output(Screen({}))
        shell = Shell(workspace.root, output=output)
        budget = Budget.open(shell.env)
        holders = budget.holders(shell)
        status = Status(workspace, shell, output)
        owner = budget.jobserver.owner
        history = (*(previous.history if previous else ()), len({h.slot for h in holders}))
        return cls(
            checkout=workspace.root.name,
            change=previous.change if previous and previous.change else Change.open(shell),
            slots=budget.slots,
            cores=budget.cores,
            tokens=owner.tokens if owner else budget.jobserver.tokens,
            owner=owner.pid if owner else 0,
            holders=tuple(holders),
            builds=budget.jobserver.builds,
            overview=status.overview(budget, holders),
            table=Status.holders(holders) if holders else None,
            history=history[-cls.HISTORY :],
        )

    @property
    def held(self) -> int:
        return len({holder.slot for holder in self.holders})
