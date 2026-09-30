from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from typer._click import Command as Click


@dataclass(frozen=True, slots=True)
class Entry:
    """One command as the menu lists it: its name, group and summary, and its verbs' commands."""

    name: str
    panel: str
    summary: str
    passthrough: bool
    # Each verb's click command by its spelling; a command without verbs has one, named "".
    verbs: tuple[tuple[str, Click], ...]
    examples: tuple[tuple[str, str], ...] = ()
