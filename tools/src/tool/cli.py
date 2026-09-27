import os
import sys
import time

from tool.commands.bench import Bench
from tool.commands.budget import Status
from tool.commands.build import Build
from tool.commands.check import Check
from tool.commands.contract import Contracts
from tool.commands.demo import Demo
from tool.commands.fuzz import Fuzz
from tool.commands.generate import Generate
from tool.commands.lane import Lane
from tool.commands.laws import Laws
from tool.commands.mutants import Mutants
from tool.commands.release import Release
from tool.commands.setup import Setup
from tool.commands.size import Size
from tool.commands.stack import Stack
from tool.commands.test import Test
from tool.commands.update import Update
from tool.commands.validate import Validate
from tool.core.budget import COMMAND
from tool.core.change import Change
from tool.core.commands import Commands
from tool.core.error import ToolError
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace


def main(argv: list[str] | None = None) -> None:
    commands = Commands(
        "Builds, tests, validates and integrates convex-embedded.",
        Setup,
        Status,
        Contracts,
        Generate,
        Build,
        Check,
        Test,
        Laws,
        Fuzz,
        Mutants,
        Bench,
        Size,
        Demo,
        Validate,
        Stack,
        Lane,
        Release,
        Update,
    )
    argv = sys.argv[1:] if argv is None else argv
    args = commands.parse(argv)
    workspace = Workspace.open()
    output = Output()
    started = time.monotonic()
    label = " ".join(["tool", *argv])
    logs = None if os.environ.get("TOOL_VERBOSE") else workspace.scratch / "logs"
    shell = Shell(workspace.root, output=output, logs=logs).with_env({COMMAND: label})
    output.header(label, workspace.root.name, Change.open(shell))
    try:
        outcome = args.command(workspace, shell, output).run(args)
        if outcome is not None:
            outcome.raise_problems()
    except ToolError as error:
        output.close()
        output.error(args.command.name, error)
        output.closing(label, ok=False, seconds=time.monotonic() - started)
        sys.exit(1)
    except KeyboardInterrupt:
        output.close()
        sys.exit(130)
    output.close()
    output.closing(label, ok=True, seconds=time.monotonic() - started)
