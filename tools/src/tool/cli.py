import argparse
import sys

from tool.commands import (
    bench,
    bindings,
    build,
    check,
    contract,
    demo,
    fuzz,
    integrate,
    lane,
    mutants,
    parity,
    release,
    rust,
    setup,
    test,
    validate,
)
from tool.commands.budget import Status
from tool.core.budget import COMMAND
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

COMMANDS = (
    setup,
    Status,
    contract.Command,
    bindings,
    build,
    check,
    test,
    rust,
    parity,
    fuzz,
    mutants,
    bench,
    demo,
    validate,
    integrate,
    lane,
    release.Command,
)


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(
        prog="tool", description="Builds, tests, validates and integrates convex-embedded."
    )
    commands = parser.add_subparsers(dest="command", required=True, metavar="<command>")
    for command in COMMANDS:
        command.register(commands)
    # Commands that set `passthrough` hand every argument they do not know to the tool they wrap.
    args, extra = parser.parse_known_args(argv)
    if extra and not getattr(args, "passthrough", False):
        parser.error(f"unrecognized arguments: {' '.join(extra)}")
    args.args = extra
    workspace = Workspace.open()
    try:
        label = " ".join(["tool", *(sys.argv[1:] if argv is None else argv)])
        shell = Shell(workspace.root).with_env({COMMAND: label})
        outcome = args.run(args, workspace, shell)
        if outcome is not None:
            outcome.raise_problems()
    except Failure as failure:
        print(f"tool {args.command}: {failure}", file=sys.stderr)
        sys.exit(1)
    except KeyboardInterrupt:
        sys.exit(130)
