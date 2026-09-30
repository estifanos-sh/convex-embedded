from typing import TYPE_CHECKING, ClassVar

from rich.text import Text
from textual.binding import Binding
from textual.containers import VerticalScroll
from textual.message import Message
from textual.screen import Screen
from textual.widgets import Footer, Static, Tab, Tabs

from tool.theme.glyph import Glyph
from tool.tui.banner import Banner
from tool.tui.catalog import Catalog
from tool.tui.control import Control

if TYPE_CHECKING:
    from collections.abc import Mapping

    from textual.app import ComposeResult

    from tool.tui.entry import Entry
    from tool.tui.field import Value
    from tool.tui.form import Form


class Editor(Screen):
    """A command's form: a tab per verb, a field per parameter, and the line they spell.

    The line is what runs: the same words the command line would parse.
    """

    DEFAULT_CSS = """
    Editor { background: $background; }
    Editor #title { padding: 1 2 0 2; height: auto; }
    Editor Tabs { margin: 1 2 0 2; width: auto; }
    Editor #fields { padding: 1 1 0 1; height: 1fr; }
    Editor #empty { color: $text-muted; padding: 0 3; }
    Editor #line {
        dock: bottom;
        height: auto;
        margin: 0 2 1 2;
        padding: 0 1;
        border: round $border;
    }
    Editor #line.ready { border: round $violet; }
    """

    BINDINGS: ClassVar = [
        Binding("ctrl+r", "launch", "run", priority=True),
        Binding("escape", "back", "menu"),
        Binding("tab", "app.focus_next", "next", show=False),
        Binding("shift+tab", "app.focus_previous", "back", show=False),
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
        yield VerticalScroll(id="fields")
        yield Static(id="line")
        yield Footer()

    async def on_mount(self) -> None:
        await self.build()

    async def build(self) -> None:
        fields = self.query_one("#fields", VerticalScroll)
        await fields.remove_children()
        controls = [Control(field, self.values[field.name]) for field in self.form.fields]
        if controls:
            await fields.mount_all(controls)
            controls[0].query_one("#edit").focus()
        else:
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
        await self.build()

    def on_control_changed(self, event: Control.Changed) -> None:
        self.values[event.edited.field.name] = event.edited.value
        self.spell()

    def spell(self) -> None:
        """Show the command line the fields spell, or what keeps them from spelling one."""
        line = self.query_one("#line", Static)
        problems = self.form.problems(self.values)
        text = Text.assemble((f"{Glyph.CURSOR} ", "pink"), (self.form.line(self.values), "bold"))
        for problem in problems:
            text.append(f"\n  {Glyph.FAIL} {problem}", "fail")
        line.update(text)
        line.set_class(not problems, "ready")

    def action_launch(self) -> None:
        if self.form.problems(self.values):
            self.notify("the form is not complete yet", severity="warning")
            return
        self.post_message(self.Launch(self.form.argv(self.values)))

    def action_back(self) -> None:
        self.dismiss()

    def on_input_submitted(self) -> None:
        self.action_launch()
