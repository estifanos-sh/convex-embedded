from argparse import ArgumentParser
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from argparse import Namespace

    from tool.core.command import Command


class Commands:
    """The subcommands `tool` dispatches, each declared by its `Command` class."""

    def __init__(self, description: str, *commands: type[Command]) -> None:
        self.parser = ArgumentParser(prog="tool", description=description)
        self.parsers = self.parser.add_subparsers(required=True, metavar="<command>")
        for command in commands:
            parser = self.parsers.add_parser(
                command.name,
                help=command.summary,
                description=command.summary,
            )
            parser.set_defaults(command=command)
            command.arguments(parser)

    def parse(self, argv: list[str]) -> Namespace:
        """Parse `argv`.

        A passthrough command's unknown arguments, and all after `--`, land in `args`.
        """
        split = argv.index("--") if "--" in argv else len(argv)
        args, extra = self.parser.parse_known_args(argv[:split])
        extra += argv[split + 1 :]
        if extra and not args.command.passthrough:
            self.parser.error(f"unrecognized arguments: {' '.join(extra)}")
        args.args = extra
        return args
