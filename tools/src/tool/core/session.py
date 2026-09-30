from contextlib import nullcontext
import os
import time
from typing import TYPE_CHECKING, Any

import typer

from tool.core.budget import COMMAND
from tool.core.change import Change
from tool.core.error import InvalidError, ToolError
from tool.core.outcome import Outcome
from tool.core.output import Output
from tool.core.screen import Screen
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from collections.abc import Mapping

    from tool.core.command import Command


class Session:
    """One `tool` invocation: its header, the command's run, its error panel and closing line."""

    # Exit statuses: a failed command, and one the user interrupted (128 + SIGINT).
    FAILED = 1
    INTERRUPTED = 130

    def __init__(self, argv: list[str], screen: Screen | None = None) -> None:
        self.label = " ".join(["tool", *argv])
        # Where the run draws: the terminal, or a TUI's feed.
        self.screen = screen

    def run(
        self,
        command: type[Command],
        verb: str,
        values: Mapping[str, Any],
        extra: tuple[str, ...],
    ) -> None:
        workspace = Workspace.open()
        output = Output(self.screen)
        started = time.monotonic()
        logs = None if os.environ.get("TOOL_VERBOSE") else workspace.scratch / "logs"
        shell = Shell(workspace.root, output=output, logs=logs).with_env({COMMAND: self.label})
        # The header names the jj change only on a terminal; off one it would spend a process on
        # a line nobody reads.
        if Screen.terminal(output.screen.err):
            output.header(self.label, workspace.root.name, Change.open(shell))
        try:
            self.refuse(command, extra)
            tree = Tree.open(workspace)
            with tree.read(shell, command.name) if command.reads else nullcontext(shell) as held:
                done = getattr(command(workspace, held, output, extra), verb)(**values)
            if isinstance(done, Outcome):
                done.raise_problems()
        except ToolError as error:
            output.close()
            output.error(command.name, error)
            output.closing(self.label, ok=False, seconds=time.monotonic() - started)
            raise typer.Exit(self.FAILED) from None
        except KeyboardInterrupt:
            output.close()
            raise typer.Exit(self.INTERRUPTED) from None
        output.close()
        if command.verdict:
            output.closing(self.label, ok=True, seconds=time.monotonic() - started)

    @staticmethod
    def refuse(command: type[Command], extra: tuple[str, ...]) -> None:
        """Refuse arguments a command that hands none on was given after `--`."""
        if extra and not command.passthrough:
            raise InvalidError(
                what=f"`tool {command.name}` arguments",
                expected="none after `--`",
                received=" ".join(extra),
            )
