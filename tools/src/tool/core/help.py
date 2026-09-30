from typing import TYPE_CHECKING, ClassVar

from rich.console import Group
from rich.padding import Padding
from rich.table import Table as Grid
from rich.text import Text

from tool.core.screen import Screen

if TYPE_CHECKING:
    from rich.console import RenderableType
    from typer._click import Command, Context, Parameter


class Help:
    """A help page in the theme's language: headings by weight, no panels, dim detail.

    It reads the click command Typer built from a `Command.line` signature, so the page, the
    parser and the TUI's form share one description of every parameter.
    """

    # The panel a command without one is listed under.
    OTHER: ClassVar[str] = "Commands"

    def __init__(self, command: Command, context: Context) -> None:
        self.command = command
        self.context = context

    def show(self) -> None:
        Screen().render(self.page())

    def page(self) -> RenderableType:
        parts: list[RenderableType] = [Text(), self.title(), Text(), self.usage()]
        sections = self.sections()
        width = max((name.cell_len for _, rows in sections for name, _ in rows), default=0)
        for heading, rows in sections:
            parts.extend((Text(), Text(f" {heading}", style="head"), self.rows(rows, width)))
        if self.command.epilog:
            epilog = Text.from_markup(self.command.epilog)
            parts.extend((Text(), Padding(epilog, (0, 0, 0, 1), expand=False)))
        parts.append(Text())
        return Group(*parts)

    def title(self) -> Text:
        path = self.context.command_path
        summary = self.command.help or ""
        return Text.assemble((f" {path}", "bold"), ("  ", ""), (summary, "subtle"))

    def usage(self) -> Text:
        pieces = self.command.collect_usage_pieces(self.context)
        words = " ".join(piece.lower() if piece.isupper() else piece for piece in pieces)
        return Text.assemble(
            (" Usage  ", "muted"),
            (self.context.command_path, "pink"),
            f" {words}",
        )

    def sections(self) -> list[tuple[str, list[tuple[Text, Text]]]]:
        sections: dict[str, list[tuple[Text, Text]]] = {}
        arguments = [param for param in self.command.params if param.param_type_name == "argument"]
        if arguments:
            sections["Arguments"] = [self.argument(param) for param in arguments]
        for name, command in getattr(self.command, "commands", {}).items():
            panel = getattr(command, "rich_help_panel", None) or self.OTHER
            summary = command.get_short_help_str(limit=120)
            sections.setdefault(panel, []).append((Text(name, style="pink"), Text(summary)))
        options = [
            self.option(param)
            for param in self.command.get_params(self.context)
            if param.param_type_name == "option" and not getattr(param, "hidden", False)
        ]
        if options:
            sections["Options"] = options
        return list(sections.items())

    def argument(self, param: Parameter) -> tuple[Text, Text]:
        metavar = param.make_metavar(self.context)
        return Text(metavar.lower(), style="teal"), Text(getattr(param, "help", None) or "")

    def option(self, param: Parameter) -> tuple[Text, Text]:
        flags = " ".join([*param.opts, *param.secondary_opts])
        name = Text(flags, style="teal")
        if not getattr(param, "is_flag", False):
            name.append(f" {param.make_metavar(self.context).lower()}", style="muted")
        text = Text(getattr(param, "help", None) or "")
        default = param.get_default(self.context)
        shown = getattr(param, "show_default", True) is not False
        if shown and default is not None and default is not False and default not in ((), []):
            value = getattr(default, "value", default)
            text.append(f"  default {value}", style="muted")
        return name, text

    @staticmethod
    def rows(rows: list[tuple[Text, Text]], width: int) -> RenderableType:
        """Lay out names and what they do, every section's names one width so they align."""
        grid = Grid.grid(padding=(0, 3, 0, 0))
        grid.add_column(no_wrap=True, min_width=width)
        grid.add_column(style="subtle")
        for name, text in rows:
            grid.add_row(name, text)
        return Padding(grid, (0, 0, 0, 3), expand=False)
