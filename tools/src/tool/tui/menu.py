from typing import TYPE_CHECKING, ClassVar

from rich.table import Table as Grid
from rich.text import Text
from textual.binding import Binding
from textual.message import Message
from textual.screen import Screen
from textual.widgets import Footer, Input, OptionList, Static
from textual.widgets.option_list import Option

from tool.theme.glyph import Glyph
from tool.tui.banner import Banner

if TYPE_CHECKING:
    from textual.app import ComposeResult

    from tool.tui.catalog import Catalog
    from tool.tui.entry import Entry


class Menu(Screen):
    """Every command in the help's groups, filtered as you type; ⏎ opens one's form."""

    DEFAULT_CSS = """
    Menu { background: $background; }
    Menu #search {
        margin: 1 2 0 2;
        border: round $border;
        background: $background;
        padding: 0 1;
    }
    Menu #search:focus { border: round $violet; background-tint: $foreground 0%; }
    Menu #commands {
        border: none;
        background: $background;
        padding: 0 1;
        margin: 1 1 0 1;
        height: 1fr;
    }
    Menu #commands > .option-list--option-disabled { color: $violet; text-style: bold; }
    Menu #commands > .option-list--option-highlighted { background: $raised; }
    Menu #commands:focus > .option-list--option-highlighted { background: $raised; }
    Menu #count { color: $text-muted; padding: 0 3; height: 1; }
    """

    BINDINGS: ClassVar = [
        Binding("down,j", "move(1)", "move", key_display="↑↓"),
        Binding("up,k", "move(-1)", "move", show=False),
        Binding("enter", "open", "open"),
        Binding("slash", "search", "filter"),
        Binding("escape", "clear", "clear", show=False),
    ]
    # Width of the name column: the longest command name and room for the cursor.
    NAME: ClassVar[int] = 12

    class Chosen(Message):
        """A command was chosen: the app opens its form."""

        def __init__(self, entry: Entry) -> None:
            super().__init__()
            self.entry = entry

    def __init__(self, catalog: Catalog) -> None:
        super().__init__()
        self.catalog = catalog
        self.cursor: str | None = None

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        yield Input(placeholder="⌕  filter commands", id="search")
        yield OptionList(id="commands")
        yield Static(id="count")
        yield Footer()

    def on_mount(self) -> None:
        self.fill("")
        self.query_one("#commands", OptionList).focus()

    def fill(self, query: str) -> None:
        listed = self.query_one("#commands", OptionList)
        listed.clear_options()
        found = self.catalog.search(query)
        count = self.query_one("#count", Static)
        if not found:
            listed.add_option(
                Option(
                    Text(f"  nothing matches “{query}” — try fewer letters", "dim"),
                    disabled=True,
                ),
            )
            count.update("")
            return
        if query.strip():
            listed.add_options(self.option(entry) for entry in found)
        else:
            for panel in self.catalog.panels:
                listed.add_option(Option(Text(f" {panel}"), disabled=True))
                listed.add_options(self.option(e) for e in found if e.panel == panel)
                listed.add_option(Option(Text(""), disabled=True))
        first = next(index for index, option in enumerate(listed.options) if not option.disabled)
        listed.highlighted = first
        self.mark(listed)
        count.update(f"{len(found)} of {len(self.catalog.entries)} commands")

    def option(self, entry: Entry, *, cursor: bool = False) -> Option:
        grid = Grid.grid(padding=(0, 2))
        grid.add_column(width=self.NAME + 2, no_wrap=True)
        grid.add_column(no_wrap=True, overflow="ellipsis")
        name = Text.assemble(
            (f"{Glyph.CURSOR} " if cursor else "  ", "pink"),
            (entry.name, "bold" if cursor else "label"),
        )
        grid.add_row(name, Text(entry.summary, style="subtle" if cursor else "dim"))
        return Option(grid, id=entry.name)

    def mark(self, listed: OptionList) -> None:
        """Move the cursor to the highlighted command."""
        index = listed.highlighted
        chosen = listed.options[index].id if index is not None else None
        entries = {entry.name: entry for entry in self.catalog.entries}
        for name in (self.cursor, chosen):
            if name in entries:
                listed.replace_option_prompt(
                    name,
                    self.option(entries[name], cursor=name == chosen).prompt,
                )
        self.cursor = chosen

    def on_option_list_option_highlighted(self, event: OptionList.OptionHighlighted) -> None:
        self.mark(event.option_list)

    def on_option_list_option_selected(self, event: OptionList.OptionSelected) -> None:
        self.open(event.option_id)

    def on_input_changed(self, event: Input.Changed) -> None:
        self.cursor = None
        self.fill(event.value)

    def on_input_submitted(self) -> None:
        self.query_one("#commands", OptionList).focus()

    def action_move(self, step: int) -> None:
        listed = self.query_one("#commands", OptionList)
        if step > 0:
            listed.action_cursor_down()
        else:
            listed.action_cursor_up()

    def action_search(self) -> None:
        self.query_one("#search", Input).focus()

    def action_clear(self) -> None:
        search = self.query_one("#search", Input)
        search.value = ""
        self.query_one("#commands", OptionList).focus()

    def action_open(self) -> None:
        listed = self.query_one("#commands", OptionList)
        if listed.highlighted is not None:
            self.open(listed.options[listed.highlighted].id)

    def open(self, name: str | None) -> None:
        entries = {entry.name: entry for entry in self.catalog.entries}
        if name in entries:
            self.post_message(self.Chosen(entries[name]))
