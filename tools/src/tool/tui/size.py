import json
from typing import TYPE_CHECKING, Any, ClassVar

from rich.console import Group
from rich.text import Text
from textual.binding import Binding
from textual.widgets import DataTable, Static

from tool.size.entry import Entry
from tool.theme.bar import Bar
from tool.theme.glyph import Glyph
from tool.tui.drill import Drill
from tool.tui.frame import Frame

if TYPE_CHECKING:
    from pathlib import Path

    from rich.console import RenderableType
    from textual.app import ComposeResult

    from tool.theme.theme import Theme
    from tool.tui.drill import Row


class Size(Frame):
    """The last `tool size` report: each artifact's code, from crate down to function.

    ⏎ opens a crate's modules and a module's functions, ⌫ goes back up; the bars share the
    largest row's scale, and the delta is against main's last report.
    """

    DEFAULT_CSS = """
    Size #summary { height: auto; }
    Size DataTable { background: $background; margin-top: 1; height: 1fr; }
    Size DataTable > .datatable--header { background: $background; color: $text-muted; }
    Size DataTable > .datatable--cursor { background: $raised; }
    """

    BINDINGS: ClassVar = [
        Binding("enter", "open", "open", key_display="⏎"),
        Binding("backspace,left,h", "up", "up", key_display="⌫"),
        Binding("s", "cycle('order')", "sort"),
        Binding("v", "cycle('view')", "view"),
        Binding("p", "cycle('part')", "artifact"),
        Binding("escape", "back", "menu"),
    ]
    BAR: ClassVar[int] = 24

    def __init__(self, theme: Theme, report: Path) -> None:
        super().__init__()
        self.look = theme
        self.path = report
        self.drill = Drill(self.load(report))
        self.shown: list[Row] = []

    @staticmethod
    def load(path: Path) -> dict[str, Any]:
        try:
            loaded = json.loads(path.read_text())
        except OSError, ValueError:
            return {}
        return loaded if isinstance(loaded, dict) else {}

    def body(self) -> ComposeResult:
        yield Static(id="summary")
        yield DataTable(id="rows", cursor_type="row", zebra_stripes=False)

    def on_mount(self) -> None:
        self.fill()
        self.query_one("#rows", DataTable).focus()

    def show(self, theme: Theme) -> None:
        self.look = theme
        self.fill()

    def fill(self) -> None:
        self.title_row(self.heading())
        self.query_one("#summary", Static).update(self.summary())
        self.say(f"report: {self.path}")
        table = self.query_one("#rows", DataTable)
        table.clear(columns=True)
        rows = self.shown = self.drill.rows()
        if not rows:
            return
        compared = any(row.before is not None for row in rows)
        table.add_column("bytes", key="bytes")
        table.add_column("share", key="share", width=self.BAR)
        if compared:
            table.add_column(f"since {self.drill.since}", key="delta")
        table.add_column("items", key="items")
        table.add_column(self.drill.crumbs[0], key="name")
        largest = max(row.size for row in rows) or 1
        total = max(self.drill.data.get("total", 0), 1)
        for row in rows:
            cells: list[RenderableType] = [
                Text(f"{row.size:,}", "value", justify="right"),
                self.bar(row.size, largest),
            ]
            if compared:
                cells.append(self.moved(row))
            cells.append(Text(f"{row.count:,}", "dim", justify="right"))
            name = Text(row.name, "label" if row.opens else "value")
            name.append(f"  {row.size / total:.1%}", "dim")
            cells.append(name)
            table.add_row(*cells, key=str(len(table.rows)))

    def heading(self) -> RenderableType:
        """Return the title and the artifact tabs, with the order the rows are sorted by."""
        drill = self.drill
        title = Text("Size", style="head")
        if not drill.parts:
            return title
        title.append("   ")
        for index, (_, name) in enumerate(drill.parts):
            title.append(f" {name} ", "chosen" if index == drill.part else "dim")
        title.append(f"    sorted by {Drill.ORDERS[drill.order]}", "dim")
        return title

    def summary(self) -> RenderableType:
        """Return the chosen artifact's sizes and the path the drill has opened."""
        drill = self.drill
        if not drill.parts:
            return Text(f"no size report at {self.path}: run `uv run tool size`", "dim")
        data = drill.data
        artifact = data["artifact"]
        line = Text()
        for kind in ("brotli", "raw"):
            if kind in artifact:
                line.append(Entry.human(artifact[kind]), "bold")
                line.append(f" {kind}   ", "subtle")
        line.append(f"{Entry.human(data['total'])} code in {data['count']:,} functions", "subtle")
        if drill.since:
            line.append(f"   against main {drill.since}", "dim")
        crumbs = Text()
        for index, crumb in enumerate(drill.crumbs):
            if index:
                crumbs.append(f"  {Glyph.CURSOR}  ", "dim")
            crumbs.append(crumb, "accent" if index == len(drill.crumbs) - 1 else "subtle")
        if drill.VIEWS[drill.view] == "code" and len(drill.path) < len(Drill.LEVELS) - 1:
            crumbs.append("    ⏎ opens one", "dim")
        return Group(line, crumbs)

    def bar(self, value: int, largest: int) -> Text:
        bar = Bar(value, largest, self.look.accent, self.look.palette.raised, width=self.BAR)
        console = self.app.console
        options = console.options.update(width=self.BAR)
        text = Text()
        for segment in console.render(bar, options):
            text.append(segment.text, segment.style)
        return text

    @staticmethod
    def moved(row: Row) -> Text:
        delta = row.delta
        style = "warn" if delta > 0 else "ok" if delta < 0 else "dim"
        return Text(f"{delta:+,}" if delta else "·", style, justify="right")

    def selected(self) -> str | None:
        table = self.query_one("#rows", DataTable)
        if not table.row_count:
            return None
        key, _ = table.coordinate_to_cell_key(table.cursor_coordinate)
        return None if key.value is None else self.shown[int(key.value)].name

    def on_data_table_row_selected(self, event: DataTable.RowSelected) -> None:
        key = event.row_key.value
        if key is not None and self.drill.open(self.shown[int(key)].name):
            self.fill()

    def action_open(self) -> None:
        name = self.selected()
        if name is not None and self.drill.open(name):
            self.fill()

    def action_up(self) -> None:
        if self.drill.up():
            self.fill()

    def action_cycle(self, what: str) -> None:
        self.drill.cycle(what)
        self.fill()

    def action_back(self) -> None:
        if not self.drill.up():
            self.dismiss()
            return
        self.fill()
