from abc import ABC, abstractmethod
from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace

    from tool.core.outcome import Outcome
    from tool.core.output import Output
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Command(ABC):
    """A `tool` subcommand: the arguments it declares, and `run` over what was parsed."""

    name: ClassVar[str]
    summary: ClassVar[str]
    # A command that passes hands every argument it does not know to the tool it wraps.
    passthrough: ClassVar[bool] = False

    def __init__(self, workspace: Workspace, shell: Shell, output: Output) -> None:
        self.workspace = workspace
        self.shell = shell
        self.output = output

    @classmethod
    @abstractmethod
    def arguments(cls, parser: ArgumentParser) -> None: ...

    @abstractmethod
    def run(self, args: Namespace) -> Outcome | None: ...
