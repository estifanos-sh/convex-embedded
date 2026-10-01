from typing import TYPE_CHECKING, ClassVar

from rich.text import Text
from textual.actions import SkipAction
from textual.binding import Binding
from textual.events import Click  # noqa: TC002 -- Textual reads a handler's annotation at runtime
from textual.message import Message
from textual.widget import Widget

from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from tool.tui.field import Field, Value


class Picker(Widget, can_focus=True):
    """A select, or a multi-select, Huh-style: collapsed until it is opened.

    Blurred, it is one line: its value. Focused, it lays its options in a row with the cursor on
    the value, which ←/→ move. ⏎ or space opens it into a column that ↑/↓ walk; ⏎ or esc closes
    it. Closed, ↑/↓ are not its keys, so they move between the form's fields; open, ↑ on the first
    option and ↓ on the last are not either, so no field ever keeps the focus.
    """

    DEFAULT_CSS = """
    Picker { height: auto; width: 1fr; }
    """

    BINDINGS: ClassVar = [
        Binding("left,h", "cycle(-1)", "change", key_display="←→"),
        Binding("right,l", "cycle(1)", "change", show=False),
        Binding("enter,space", "expand", "open", key_display="⏎"),
        Binding("up,k", "step(-1)", "choose", show=False),
        Binding("down,j", "step(1)", "choose", key_display="↑↓"),
        Binding("space", "mark", "toggle"),
        Binding("enter,escape", "collapse", "close", key_display="⏎"),
    ]
    # The collapsed picker's reminder of how it opens.
    CHOOSE: ClassVar[str] = "⏎ choose"
    # Options an open picker shows at once; the column scrolls to keep the cursor inside.
    WINDOW: ClassVar[int] = 8

    class Changed(Message):
        def __init__(self, picker: Picker) -> None:
            super().__init__()
            self.picker = picker

    def __init__(self, field: Field, value: Value, *, id: str | None = None) -> None:  # noqa: A002 -- Textual's name
        super().__init__(id=id)
        self.field = field
        self.many = field.kind == "choices"
        default = field.default
        if self.many or default in field.choices:
            self.options: tuple[Value, ...] = field.choices
        else:
            self.options = (default, *field.choices)
        picked = set(value) if isinstance(value, tuple) else set()
        self.chosen = {index for index, option in enumerate(self.options) if option in picked}
        shown = value if value in self.options else default
        self.index = self.options.index(shown) if shown in self.options else 0
        self.cursor = self.index
        self.opened = False
        # The first option an open column shows.
        self.first = 0

    @property
    def value(self) -> Value:
        if self.many:
            return tuple(
                str(option) for index, option in enumerate(self.options) if index in self.chosen
            )
        return self.options[self.index] if self.options else self.field.default

    def label(self, option: Value) -> str:
        shown = "none" if option is None else str(option)
        return f"{shown} (default)" if not self.many and option == self.field.default else shown

    def render(self) -> Text:
        if self.opened:
            return self.column()
        if self.has_focus:
            return self.row()
        if self.many:
            picked = [self.label(self.options[index]) for index in sorted(self.chosen)]
            hint = self.field.hint
            shown = (
                Text(", ".join(picked), "value")
                if picked
                else Text(f"{hint} (default)" if hint else "none", "value" if hint else "dim")
            )
        else:
            shown = Text(self.label(self.value), "value")
        return shown.append(f"   {self.CHOOSE}", "dim")

    def row(self) -> Text:
        text = Text()
        for index, option in enumerate(self.options):
            if index:
                text.append("  ")
            if self.many:
                mark = Glyph.HELD if index in self.chosen else Glyph.FREE
                text.append(f"{mark} {self.label(option)}", "pink" if index in self.chosen else "")
            elif index == self.index:
                text.append(f"{Glyph.CURSOR} {self.label(option)}", "cursor")
            else:
                text.append(self.label(option), "dim")
        return text

    def column(self) -> Text:
        first = min(max(self.cursor - self.WINDOW // 2, 0), max(len(self.options) - self.WINDOW, 0))
        self.first = first
        shown = range(first, min(first + self.WINDOW, len(self.options)))
        lines = []
        if first:
            lines.append(Text(f"  ↑ {first} more", "muted"))
        for index in shown:
            line = Text()
            line.append(f"{Glyph.CURSOR} " if index == self.cursor else "  ", "pink")
            picked = index in self.chosen if self.many else index == self.index
            if self.many:
                line.append(f"{Glyph.HELD if picked else Glyph.FREE} ", "pink" if picked else "dim")
            style = "cursor" if index == self.cursor else "chosen" if picked else "subtle"
            line.append(self.label(self.options[index]), style)
            lines.append(line)
        rest = len(self.options) - shown.stop
        if rest > 0:
            lines.append(Text(f"  ↓ {rest} more", "muted"))
        return Text("\n").join(lines)

    def check_action(self, action: str, parameters: tuple[object, ...]) -> bool | None:
        del parameters
        allowed = {
            "cycle": not self.many and not self.opened,
            "expand": not self.opened,
            "collapse": self.opened,
            "mark": self.many and self.opened,
            "step": self.opened,
        }
        return allowed.get(action, True)

    def action_cycle(self, step: int) -> None:
        if self.options:
            self.choose((self.index + step) % len(self.options))

    def action_expand(self) -> None:
        if not self.many:
            self.cursor = self.index
        self.show(opened=True)

    def action_collapse(self) -> None:
        self.show(opened=False)

    def action_step(self, step: int) -> None:
        if not 0 <= self.cursor + step < len(self.options):
            raise SkipAction
        self.cursor += step
        if not self.many:
            self.choose(self.cursor)
        self.refresh(layout=True)

    def action_mark(self) -> None:
        self.chosen ^= {self.cursor}
        self.post_message(self.Changed(self))
        self.refresh()

    def choose(self, index: int) -> None:
        self.index = self.cursor = index
        self.post_message(self.Changed(self))
        self.refresh(layout=True)

    def show(self, *, opened: bool) -> None:
        self.opened = opened
        self.refresh(layout=True)
        self.refresh_bindings()

    def on_click(self, event: Click) -> None:
        if not self.opened:
            self.action_expand()
            return
        index = self.first + event.y - (1 if self.first else 0)
        if 0 <= index < len(self.options):
            self.cursor = index
            if self.many:
                self.action_mark()
            else:
                self.choose(index)

    def on_focus(self) -> None:
        self.refresh(layout=True)
        self.refresh_bindings()

    def on_blur(self) -> None:
        self.show(opened=False)
