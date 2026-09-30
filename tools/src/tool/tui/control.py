import shlex
from typing import TYPE_CHECKING, ClassVar

from rich.text import Text
from textual.binding import Binding
from textual.containers import Vertical
from textual.message import Message
from textual.widgets import Input, Label, Static

from tool.tui.picker import Picker
from tool.tui.toggle import Toggle

if TYPE_CHECKING:
    from textual.app import ComposeResult
    from textual.widget import Widget

    from tool.tui.field import Field, Value


class Control(Vertical):
    """One field of a form, Huh-style: a title, its help, and the control that edits it.

    A focused field has a violet bar at its left and a bright title; the rest stay dim. A text
    field takes what is typed at once; esc leaves its input for the field itself, where ↑/↓ and
    j/k move between fields again and ⏎ goes back in.
    """

    DEFAULT_CSS = """
    Control {
        height: auto;
        padding: 0 1 1 2;
        border-left: blank;
    }
    Control:focus-within { border-left: heavy $violet; }
    Control .title { color: $text-subtle; text-style: bold; }
    Control:focus-within .title { color: $text-strong; }
    Control .help { color: $text-muted; }
    Control .flag { color: $teal; }
    Control Input {
        border: round $border;
        background: $background;
        padding: 0 1;
        width: 1fr;
        max-width: 72;
    }
    Control Input:focus { border: round $violet; background-tint: $foreground 0%; }
    Control Input > .input--placeholder { color: $text-muted; }
    Control .problem { color: $error; height: auto; display: none; }
    Control.-bad .problem { display: block; }
    Control.-bad Input, Control.-bad Input:focus { border: round $error; }
    """

    BINDINGS: ClassVar = [
        Binding("escape", "leave", "done", key_display="esc"),
        Binding("enter", "enter", "edit", key_display="⏎"),
    ]

    class Changed(Message):
        def __init__(self, control: Control) -> None:
            super().__init__()
            self.edited = control

    def __init__(self, field: Field, value: Value) -> None:
        super().__init__()
        self.field = field
        self.initial = value
        self.can_focus = field.kind in {"text", "words"}

    def compose(self) -> ComposeResult:
        field = self.field
        spelling = " ".join(field.flags) if field.flags else f"<{field.metavar}>"
        title = Text.assemble((field.title, ""), ("  ", ""), (spelling, "teal"))
        if field.required:
            title.append("  required", "pink")
        yield Label(title, classes="title")
        if field.help:
            yield Static(field.help, classes="help", markup=False)
        yield self.control()
        yield Static("", classes="problem", markup=False)

    def fault(self, text: str) -> None:
        """Show what is wrong with the typed value under the field, or nothing."""
        self.set_class(bool(text), "-bad")
        self.query_one(".problem", Static).update(text)

    def control(self) -> Widget:
        builders = {
            "toggle": self.toggle,
            "select": self.select,
            "choices": self.select,
            "words": self.words,
            "text": self.text,
        }
        return builders[self.field.kind]()

    def toggle(self) -> Widget:
        return Toggle(value=bool(self.initial), id="edit")

    def select(self) -> Widget:
        return Picker(self.field, self.initial, id="edit")

    def words(self) -> Widget:
        field = self.field
        words = shlex.join(self.initial) if isinstance(self.initial, tuple) else ""
        return Input(
            words,
            placeholder=field.hint or f"{field.metavar} …",
            restrict=r"[0-9 ]*" if field.integer else None,
            valid_empty=True,
            id="edit",
        )

    def text(self) -> Widget:
        field, value = self.field, self.initial
        return Input(
            "" if value is None else str(value),
            placeholder=field.hint or field.metavar,
            restrict=r"-?[0-9]*" if field.integer else None,
            valid_empty=True,
            id="edit",
        )

    @property
    def edit(self) -> Widget:
        """The widget that edits the value, and the one the form focuses."""
        return self.query_one("#edit")

    @property
    def value(self) -> Value:
        edit = self.edit
        if isinstance(edit, Toggle | Picker):
            return edit.value
        if isinstance(edit, Input):
            return self.typed(edit.value)
        return self.field.default

    def typed(self, text: str) -> Value:
        """Return an input's text as its field's value: words split as a shell splits them."""
        if self.field.kind != "words":
            return text or None
        try:
            return tuple(shlex.split(text))
        except ValueError:
            return tuple(text.split())

    def on_toggle_changed(self) -> None:
        self.post_message(self.Changed(self))

    def on_picker_changed(self) -> None:
        self.post_message(self.Changed(self))

    def on_input_changed(self) -> None:
        self.post_message(self.Changed(self))

    def check_action(self, action: str, parameters: tuple[object, ...]) -> bool | None:
        del parameters
        match action:
            case "leave":
                return self.can_focus and self.edit.has_focus
            case "enter":
                return self.has_focus
        return True

    def action_leave(self) -> None:
        self.focus()

    def action_enter(self) -> None:
        self.edit.focus()
