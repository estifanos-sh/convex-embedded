import shlex
from typing import TYPE_CHECKING, ClassVar

from rich.text import Text
from textual.containers import Vertical
from textual.message import Message
from textual.widgets import Input, Label, OptionList, SelectionList, Static
from textual.widgets.option_list import Option
from textual.widgets.selection_list import Selection

from tool.tui.toggle import Toggle

if TYPE_CHECKING:
    from textual.app import ComposeResult
    from textual.widget import Widget

    from tool.tui.field import Field, Value


class Control(Vertical):
    """One field of a form, Huh-style: a title, its help, and the control that edits it.

    A focused field has a violet bar at its left and a bright title; the rest stay dim. A select
    is a list with a cursor, whose highlighted choice is the value.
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
    Control OptionList:focus, Control SelectionList:focus {
        border: none;
        background-tint: $foreground 0%;
    }
    Control SelectionList > .selection-list--button {
        background: $background;
        color: $border;
    }
    Control SelectionList > .selection-list--button-selected {
        background: $background;
        color: $pink;
    }
    Control SelectionList > .selection-list--button-highlighted { background: $raised; }
    Control SelectionList > .selection-list--button-selected-highlighted {
        background: $raised;
        color: $pink;
    }
    Control Input:focus { border: round $violet; background-tint: $foreground 0%; }
    Control OptionList, Control SelectionList {
        border: none;
        background: $background;
        height: auto;
        max-height: 10;
        padding: 0;
    }
    """

    # The choice that leaves a select at its default.
    DEFAULT: ClassVar[str] = "\0default"

    class Changed(Message):
        def __init__(self, control: Control) -> None:
            super().__init__()
            self.edited = control

    def __init__(self, field: Field, value: Value) -> None:
        super().__init__()
        self.field = field
        self.initial = value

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

    def control(self) -> Widget:
        builders = {
            "toggle": self.toggle,
            "select": self.select,
            "choices": self.choices,
            "words": self.words,
            "text": self.text,
        }
        return builders[self.field.kind]()

    def toggle(self) -> Widget:
        return Toggle(value=bool(self.initial), id="edit")

    def select(self) -> Widget:
        field = self.field
        shown = f"  {field.default}" if field.default else "  none"
        default = Text.assemble(("default", "dim"), (shown, "dim"))
        options = [Option(default, id=self.DEFAULT)]
        options.extend(Option(choice, id=choice) for choice in field.choices)
        return OptionList(*options, id="edit")

    def choices(self) -> Widget:
        picked = set(self.initial) if isinstance(self.initial, tuple) else set()
        return SelectionList[str](
            *(Selection(choice, choice, choice in picked) for choice in self.field.choices),
            id="edit",
        )

    def words(self) -> Widget:
        words = shlex.join(self.initial) if isinstance(self.initial, tuple) else ""
        return Input(words, placeholder=f"{self.field.metavar} …", id="edit")

    def text(self) -> Widget:
        field, value = self.field, self.initial
        return Input(
            "" if value is None else str(value),
            placeholder=str(field.default or field.metavar),
            type="integer" if field.integer else "text",
            id="edit",
        )

    def on_mount(self) -> None:
        edit = self.query_one("#edit")
        if isinstance(edit, OptionList):
            value = self.initial
            edit.highlighted = (
                self.field.choices.index(value) + 1 if value in self.field.choices else 0
            )

    @property
    def value(self) -> Value:
        edit = self.query_one("#edit")
        if isinstance(edit, Toggle):
            return edit.value
        if isinstance(edit, OptionList):
            index = edit.highlighted or 0
            return self.field.choices[index - 1] if index else self.field.default
        if isinstance(edit, SelectionList):
            chosen = set(edit.selected)
            return tuple(choice for choice in self.field.choices if choice in chosen)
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

    def on_option_list_option_highlighted(self) -> None:
        self.post_message(self.Changed(self))

    def on_selection_list_selected_changed(self) -> None:
        self.post_message(self.Changed(self))

    def on_input_changed(self) -> None:
        self.post_message(self.Changed(self))
