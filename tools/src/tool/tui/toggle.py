from typing import TYPE_CHECKING, ClassVar

from rich.text import Text
from textual.binding import Binding
from textual.message import Message
from textual.reactive import reactive
from textual.widget import Widget

from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from rich.console import RenderableType


class Toggle(Widget, can_focus=True):
    """A yes/no choice, Huh's confirm: both answers shown, the chosen one lit."""

    DEFAULT_CSS = """
    Toggle { height: 1; width: auto; }
    """

    BINDINGS: ClassVar = [
        Binding("space", "flip", "toggle"),
        Binding("y,left,h", "set(True)", "yes/no", key_display="y n ←→"),
        Binding("n,right,l", "set(False)", show=False),
    ]

    value: reactive[bool] = reactive(default=False)

    class Changed(Message):
        def __init__(self, toggle: Toggle) -> None:
            super().__init__()
            self.toggle = toggle

    def __init__(self, *, value: bool, id: str | None = None) -> None:  # noqa: A002 -- Textual's name
        super().__init__(id=id)
        self.set_reactive(Toggle.value, value)

    def render(self) -> RenderableType:
        lit = "cursor" if self.has_focus else "chosen"
        yes, no = (lit, "dim") if self.value else ("dim", lit)
        return Text.assemble(
            (f"{Glyph.HELD if self.value else Glyph.FREE} yes", yes),
            "    ",
            (f"{Glyph.FREE if self.value else Glyph.HELD} no", no),
        )

    def watch_value(self) -> None:
        self.post_message(self.Changed(self))

    def on_focus(self) -> None:
        self.refresh()

    def on_blur(self) -> None:
        self.refresh()

    def action_flip(self) -> None:
        self.value = not self.value

    def action_set(self, value: bool) -> None:  # noqa: FBT001 -- a binding's argument
        self.value = value
