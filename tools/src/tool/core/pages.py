from typing import TYPE_CHECKING, override

from typer.core import TyperGroup

from tool.core.help import Help

if TYPE_CHECKING:
    from typer._click import Context, HelpFormatter


class Pages(TyperGroup):
    """A command group whose help is drawn by `Help`, in place of Typer's boxed panels."""

    @override
    def format_help(self, ctx: Context, formatter: HelpFormatter) -> None:
        Help(self, ctx).show()
