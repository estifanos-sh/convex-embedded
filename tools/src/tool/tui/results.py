from typing import TYPE_CHECKING, ClassVar

from rich.table import Table as Grid
from rich.text import Text
from textual.binding import Binding
from textual.containers import Horizontal, VerticalScroll
from textual.screen import Screen
from textual.widgets import Footer, OptionList, Static
from textual.widgets.option_list import Option

from tool.chart.export import Export, Kind
from tool.chart.race import Race
from tool.tui.banner import Banner
from tool.tui.shelf import Shelf

if TYPE_CHECKING:
    from pathlib import Path

    from rich.console import RenderableType
    from textual.app import ComposeResult

    from tool.theme.theme import Theme


class Results(Screen):
    """Bench reports, charted: pick a report on the left and read its charts on the right.

    s, h and d export what is shown: an SVG screenshot of the screen, a styled HTML page, or the
    charts' data as JSON, each written beside the report.
    """

    DEFAULT_CSS = """
    Results { background: $background; }
    Results #title { padding: 1 2 0 2; height: auto; }
    Results #body { height: 1fr; margin-top: 1; }
    Results #reports {
        width: 30; border: none; background: $background; padding: 0 1; margin: 0 1;
    }
    Results #reports > .option-list--option-highlighted { background: $raised; }
    Results #reports:focus > .option-list--option-highlighted { background: $raised; }
    Results #page { height: 1fr; padding: 0 1; border-left: solid $border; }
    Results #page:focus { border-left: solid $violet; background-tint: $foreground 0%; }
    Results #charts { height: auto; }
    Results #status { color: $text-muted; padding: 0 2; height: 1; }
    """

    BINDINGS: ClassVar = [
        Binding("tab", "swap", "charts", show=False),
        Binding("j,down", "move(1)", "move", key_display="↑↓"),
        Binding("k,up", "move(-1)", "move", show=False),
        Binding("s", "export('svg')", "svg"),
        Binding("h", "export('html')", "html"),
        Binding("d", "export('json')", "json"),
        Binding("escape", "back", "menu"),
    ]

    def __init__(self, theme: Theme, folder: Path) -> None:
        super().__init__()
        self.look = theme
        self.folder = folder
        self.shelves = Shelf.open(folder)
        self.chosen = 0

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        yield Static(Text("Results", "head"), id="title")
        with Horizontal(id="body"):
            yield OptionList(*self.options(), id="reports")
            with VerticalScroll(id="page"):
                yield Static(id="charts")
        yield Static(id="status")
        yield Footer()

    def options(self) -> list[Option]:
        if not self.shelves:
            return [Option(Text("no reports yet", "dim"), disabled=True)]
        options = []
        for index, shelf in enumerate(self.shelves):
            grid = Grid.grid(expand=True)
            grid.add_column(ratio=1, no_wrap=True, overflow="ellipsis")
            grid.add_row(Text(shelf.report.browser, "label"))
            grid.add_row(Text(shelf.path.stem, "dim"))
            options.append(Option(grid, id=str(index)))
        return options

    def on_mount(self) -> None:
        self.query_one("#reports", OptionList).focus()
        self.say(
            f"{len(self.shelves)} reports in {self.folder}"
            if self.shelves
            else f"nothing in {self.folder} — `tool bench --smoke` writes one",
        )
        self.draw()

    def on_resize(self) -> None:
        self.draw()

    def show(self, theme: Theme) -> None:
        self.look = theme
        self.draw()

    def draw(self) -> None:
        self.query_one("#charts", Static).update(self.charts())

    def charts(self) -> RenderableType:
        if not self.shelves:
            return Text(
                "Run the race (`tool bench`, or `--smoke` for a quick one); its reports land in "
                "this list, a chart per workload, scale and subject.",
                "subtle",
            )
        width = max(self.query_one("#page", VerticalScroll).scrollable_content_region.width, 40)
        return Race(self.shelves[self.chosen].report).plot(self.look, width - 2)

    def on_option_list_option_highlighted(self, event: OptionList.OptionHighlighted) -> None:
        if event.option.id is not None:
            self.chosen = int(event.option.id)
            self.query_one("#page", VerticalScroll).scroll_home(animate=False)
            self.draw()

    def say(self, text: str) -> None:
        self.query_one("#status", Static).update(text)

    def action_swap(self) -> None:
        reports = self.query_one("#reports", OptionList)
        page = self.query_one("#page", VerticalScroll)
        (page if reports.has_focus else reports).focus()

    def action_move(self, step: int) -> None:
        reports = self.query_one("#reports", OptionList)
        if reports.has_focus:
            if step > 0:
                reports.action_cursor_down()
            else:
                reports.action_cursor_up()
        else:
            self.query_one("#page", VerticalScroll).scroll_relative(y=step, animate=False)

    def action_export(self, kind: str) -> None:
        if not self.shelves:
            self.notify("nothing to export: no report is listed", severity="warning")
            return
        chosen = Kind(kind)
        shelf = self.shelves[self.chosen]
        target = shelf.beside(chosen)
        if chosen is Kind.SVG:
            self.app.save_screenshot(filename=target.name, path=str(target.parent))
        else:
            Export((shelf.report,), self.look).write(chosen, target)
        self.say(f"{chosen.value} written to {target}")
        self.notify(f"{chosen.value}: {target}")

    def action_back(self) -> None:
        self.dismiss()
