import sys

from tool.core.commands import Commands


def main(argv: list[str] | None = None) -> None:
    sys.exit(Commands().run(sys.argv[1:] if argv is None else argv))
