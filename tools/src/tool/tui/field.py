from dataclasses import dataclass
from typing import Literal

# How a parameter is edited: a flag is a toggle, a choice a select (several choices a multi-select),
# anything else text, and a list of anything else words split like a shell's.
type Kind = Literal["toggle", "select", "choices", "text", "words"]
type Value = bool | str | tuple[str, ...] | None


@dataclass(frozen=True, slots=True)
class Field:
    """One parameter of a command line, as a form edits it.

    It is read from the click parameter Typer built from a `Command.line` signature.
    """

    name: str
    title: str
    help: str
    kind: Kind
    # An option's spellings; none for a positional argument.
    flags: tuple[str, ...] = ()
    # A flag's spelling that turns it off (`--no-cache` beside `--cache`), if it has one.
    off: tuple[str, ...] = ()
    choices: tuple[str, ...] = ()
    default: Value = None
    required: bool = False
    # How many words a fixed-size value takes (`--merge BASE LEFT RIGHT OUT`); 0 for any number.
    arity: int = 0
    integer: bool = False
    # The least whole number an integer field takes, if it has a floor.
    low: int | None = None
    # Whether a path it names must already exist.
    exists: bool = False
    # Whether a path it names must be a file, not a directory.
    file: bool = False
    # What an untouched field stands for, shown as its placeholder: the default the command
    # applies when the option is left out.
    hint: str = ""
    metavar: str = ""

    @property
    def positional(self) -> bool:
        return not self.flags

    @property
    def empty(self) -> Value:
        """The value that says nothing: what an untouched field holds when it has no default."""
        match self.kind:
            case "toggle":
                return False
            case "choices" | "words":
                return ()
            case _:
                return None
