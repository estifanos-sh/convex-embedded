import argparse
from collections.abc import Callable

from tool.core.report import Outcome
from tool.core.shell import Shell
from tool.core.workspace import Workspace

type Handler = Callable[[argparse.Namespace, Workspace, Shell], Outcome | None]
type Commands = argparse._SubParsersAction[argparse.ArgumentParser]


def command(commands: Commands, name: str, help: str, run: Handler) -> argparse.ArgumentParser:
    parser = commands.add_parser(name, help=help, description=help)
    parser.set_defaults(run=run)
    return parser
