import sys

from tool.core.commands import Commands


def main() -> None:
    sys.exit(Commands().run(sys.argv[1:]))
