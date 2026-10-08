from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from collections.abc import Callable

    from tool.core.output import Output
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Command:
    """A `tool` subcommand: a class whose `run`, or each of its `verbs`, is a command line.

    Typer reads the parameters of a method `Command.line` marks, so their annotations resolve at
    runtime; ruff keeps the imports they name out of type-checking blocks for that decorator.
    """

    name: ClassVar[str]
    # One line: what `tool --help` lists, and what the command's own help opens with.
    summary: ClassVar[str]
    # The group `tool --help` lists the command under.
    panel: ClassVar[str]
    # `(command line, what it does)` pairs, shown at the foot of the command's help.
    examples: ClassVar[tuple[tuple[str, str], ...]] = ()
    # A command that passes hands every argument it does not know, and all after `--`, to the tool
    # it wraps, as `extra`.
    passthrough: ClassVar[bool] = False
    # Methods registered as subcommands (`tool release pack`) in place of `run`.
    verbs: ClassVar[tuple[str, ...]] = ()
    # Options that take every word after them up to the next option (`--only a b`), as
    # argparse's `nargs="+"` did; Typer repeats the option once per value.
    greedy: ClassVar[tuple[str, ...]] = ()
    # Whether a run that went well ends with a passed line; a query (`tool budget`) is its answer.
    verdict: ClassVar[bool] = True
    # Whether the run reads the checkout's sources, so it holds the tree shared (`core/tree.py`)
    # and never overlaps an in-place mutants pass. `validate` holds it for its graph's checkout and
    # `mutants` takes it itself; a query never waits for it.
    reads: ClassVar[bool] = True

    def __init__(
        self,
        workspace: Workspace,
        shell: Shell,
        output: Output,
        extra: tuple[str, ...] = (),
    ) -> None:
        self.workspace = workspace
        self.shell = shell
        self.output = output
        self.extra = extra

    @staticmethod
    def line[F: Callable[..., object]](method: F) -> F:
        """Mark a method whose signature is a command line."""
        return method
