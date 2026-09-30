from dataclasses import dataclass, field
from typing import TYPE_CHECKING, Literal

if TYPE_CHECKING:
    from tool.core.table import Cell, Table

type Kind = Literal["line", "status", "result", "table", "text", "block", "facts", "live", "exit"]


@dataclass(frozen=True, slots=True)
class Event:
    """One thing a running command drew, sent from its process to the TUI.

    `cells` carries a line, a status line's mark, label, note and time, or a block's title then its
    lines; `table` a table; `live` what the command's live region holds now (a task as a one-row
    table, the validate board whole); `code` the exit status.
    """

    kind: Kind
    cells: tuple[Cell, ...] = ()
    table: Table | None = None
    live: tuple[Table, ...] = field(default=())
    text: str = ""
    code: int = 0
