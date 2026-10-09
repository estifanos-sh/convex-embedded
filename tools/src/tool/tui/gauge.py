from dataclasses import dataclass

from tool.core.change import Change
from tool.core.output import Output
from tool.core.screen import Screen
from tool.core.shell import Shell
from tool.core.workspace import Workspace


@dataclass(frozen=True, slots=True)
class Gauge:
    """The checkout and its jj change, as the TUI's banner shows them."""

    checkout: str = ""
    change: str = ""

    @classmethod
    def open(cls) -> Gauge:
        workspace = Workspace.open()
        shell = Shell(workspace.root, output=Output(Screen({})))
        return cls(checkout=workspace.root.name, change=Change.open(shell))
