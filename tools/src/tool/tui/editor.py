from typing import TYPE_CHECKING, ClassVar

from rich.text import Text
from textual.binding import Binding
from textual.containers import Vertical
from textual.message import Message
from textual.screen import Screen
from textual.widgets import Footer, Static, Tab, Tabs

from tool.tui.banner import Banner
from tool.tui.catalog import Catalog
from tool.tui.control import Control
from tool.tui.launcher import Launcher

if TYPE_CHECKING:
    from collections.abc import Mapping

    from textual.app import ComposeResult
    from textual.widget import Widget

    from tool.tui.entry import Entry
    from tool.tui.field import Value
    from tool.tui.form import Form


class Editor(Screen):
    """A command's form: a tab per verb, a field per parameter, and the line they spell.

    The line is what runs: the same words the command line would parse. It is the form's last
    field, as Huh's confirm button is. ↑/↓, j/k, tab and shift+tab move between fields on every
    kind of field, since each field's own keys leave them alone while it is closed; page up and
    down, home and end jump. A command with verbs opens on its tabs: ←/→ show each verb's form
    in place, and ↓ enters it.
    """

    DEFAULT_CSS = """
    Editor { background: $background; }
    Editor #title { padding: 1 2 0 2; height: auto; }
    Editor Tabs { margin: 1 2 0 2; width: auto; }
    Editor Tab { padding: 0 2; color: $text-muted; }
    Editor Tab:hover { color: $text-subtle; }
    Editor Tab.-active { background: $raised; color: $text-strong; text-style: bold; }
    Editor Tabs:focus Tab.-active { background: $violet; color: $background; }
    Editor Tabs Underline { display: none; }
    Editor #fields { padding: 1 1 0 1; height: 1fr; overflow-y: auto; }
    Editor #empty { color: $text-muted; padding: 0 3; }
    Editor #launch { margin: 0 2; }
    """

    BINDINGS: ClassVar = [
        Binding("ctrl+r", "launch", "run", priority=True),
        Binding("down,j", "move(1)", "field", key_display="↑↓"),
        Binding("up,k", "move(-1)", "field", show=False),
        Binding("enter", "move(1)", "next", show=False),
        Binding("tab", "cycle(1)", "next", show=False),
        Binding("shift+tab", "cycle(-1)", "back", show=False),
        Binding("pagedown", "move(5)", "page", show=False),
        Binding("pageup", "move(-5)", "page", show=False),
        Binding("home", "jump(0)", "first", show=False),
        Binding("end", "jump(-1)", "last", show=False),
        Binding("escape", "back", "menu"),
    ]

    class Launch(Message):
        """The form's line should run."""

        def __init__(self, argv: list[str]) -> None:
            super().__init__()
            self.argv = argv

    def __init__(
        self,
        entry: Entry,
        verb: str | None = None,
        values: Mapping[str, Value] | None = None,
    ) -> None:
        super().__init__()
        self.entry = entry
        self.verb = entry.verbs[0][0] if verb is None else verb
        self.form: Form = Catalog.form(entry, self.verb)
        self.values: dict[str, Value] = {**self.form.defaults, **(values or {})}

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        yield Static(
            Text.assemble((self.entry.name, "bold"), "  ", (self.entry.summary, "subtle")),
            id="title",
        )
        if self.verb:
            yield Tabs(
                *(Tab(verb, id=f"verb-{verb}") for verb, _ in self.entry.verbs),
                active=f"verb-{self.verb}",
            )
        yield Vertical(id="fields")
        yield Launcher(id="launch")
        yield Footer()

    async def on_mount(self) -> None:
        await self.build(enter=not self.verb)
        if self.verb:
            self.query_one(Tabs).focus()

    async def build(self, *, enter: bool) -> None:
        """Lay out the form's fields; `enter` puts the focus on the first."""
        fields = self.query_one("#fields", Vertical)
        await fields.remove_children()
        controls = [Control(field, self.values[field.name]) for field in self.form.fields]
        if controls:
            await fields.mount_all(controls)
            if enter:
                controls[0].edit.focus()
        else:
            if enter:
                self.query_one("#launch", Launcher).focus()
            await fields.mount(Static("Nothing to set: ctrl+r runs it as it is.", id="empty"))
        fields.styles.opacity = 0.0
        fields.styles.animate("opacity", 1.0, duration=0.15, easing="out_cubic")
        self.spell()

    async def on_tabs_tab_activated(self, event: Tabs.TabActivated) -> None:
        verb = (event.tab.id or "").removeprefix("verb-")
        if verb == self.verb:
            return
        self.verb = verb
        self.form = Catalog.form(self.entry, verb)
        self.values = self.form.defaults
        await self.build(enter=False)

    def on_control_changed(self, event: Control.Changed) -> None:
        self.values[event.edited.field.name] = event.edited.value
        self.spell()

    def spell(self) -> None:
        """Show the command line the fields spell, or what keeps them from spelling one."""
        launch = self.query_one("#launch", Launcher)
        launch.show(self.form.line(self.values), self.form.problems(self.values))
        for control in self.query(Control):
            field = control.field
            faults = self.form.faults(field, self.values.get(field.name, field.default))
            control.fault(faults[0] if faults and not field.required else "")

    @property
    def stops(self) -> list[Widget]:
        """Every field focus moves through, in order: the verb tabs, each field, the line."""
        stops: list[Widget] = list(self.query(Tabs))
        stops.extend(control.edit for control in self.query(Control))
        stops.append(self.query_one("#launch", Launcher))
        return stops

    @property
    def at(self) -> int:
        """Return which stop holds the focus: the one it is in, or whose field it is on."""
        stops = self.stops
        focused = self.focused
        for node in (focused, *(focused.ancestors if focused else ())):
            target = node.edit if isinstance(node, Control) else node
            for index, stop in enumerate(stops):
                if stop is target:
                    return index
        return -1

    def go(self, index: int) -> None:
        stop = self.stops[index]
        stop.focus()
        field = next((node for node in stop.ancestors if isinstance(node, Control)), stop)
        field.scroll_visible(animate=False)

    def action_move(self, step: int) -> None:
        last = len(self.stops) - 1
        self.go(min(max(self.at + step, 0), last) if self.at >= 0 else 0)

    def action_cycle(self, step: int) -> None:
        self.go((self.at + step) % len(self.stops))

    def action_jump(self, index: int) -> None:
        self.go(index)

    def action_launch(self) -> None:
        if self.form.problems(self.values):
            self.notify("the form is not complete yet", severity="warning")
            return
        self.post_message(self.Launch(self.form.argv(self.values)))

    def action_back(self) -> None:
        self.dismiss()

    def on_input_submitted(self, event: Message) -> None:
        event.stop()
        self.action_move(1)
