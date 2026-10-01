import asyncio
from enum import Enum
from pathlib import Path
import re
import string
from typing import TYPE_CHECKING

from hypothesis import HealthCheck, Phase, assume, given, settings
from hypothesis import strategies as st
import pytest
from rich.console import Console
from textual.widgets import Footer, Input, OptionList, RichLog, Static, Tabs

from tool.commands.validate import Step as Stage
from tool.commands.validate import Validate
from tool.core.board import Board
from tool.core.commands import Commands
from tool.core.output import Output
from tool.core.report import Step
from tool.core.screen import Screen
from tool.core.session import Session
from tool.theme.glyph import Glyph
from tool.theme.sparkline import Sparkline
from tool.theme.theme import Theme
from tool.tui.app import Tool
from tool.tui.banner import Banner
from tool.tui.catalog import Catalog
from tool.tui.control import Control
from tool.tui.editor import Editor
from tool.tui.event import Event
from tool.tui.field import Value
from tool.tui.form import Form
from tool.tui.frame import Frame
from tool.tui.gauge import Gauge
from tool.tui.job import Job
from tool.tui.launcher import Launcher
from tool.tui.machine import Machine
from tool.tui.menu import Menu
from tool.tui.notes import Notes
from tool.tui.paint import Paint
from tool.tui.picker import Picker
from tool.tui.results import Results
from tool.tui.run import Run
from tool.tui.runs import Runs
from tool.tui.size import Size

if TYPE_CHECKING:
    from textual.screen import Screen as Page
    from textual.widget import Widget

    from tool.core.command import Command
    from tool.tui.entry import Entry
    from tool.tui.field import Field

CATALOG = Catalog()
FORMS = tuple(CATALOG.form(entry, verb) for entry in CATALOG.entries for verb, _ in entry.verbs)
WORD = st.text(string.ascii_lowercase + string.digits + "_.", min_size=1, max_size=8).filter(
    lambda word: word.strip(".") != "",
)


def _value(field: Field) -> st.SearchStrategy[Value]:
    """Draw any value a field's control can hold, in the form's terms."""
    if field.kind == "text":
        number = st.integers(field.low or 0, 10_000).map(str)
        return st.none() | (number if field.integer else WORD)
    if field.kind == "words":
        low, high = (field.arity, field.arity) if field.arity else (0, 3)
        return st.lists(WORD, min_size=low, max_size=high).map(tuple)
    strategies: dict[str, st.SearchStrategy[Value]] = {
        "toggle": st.booleans(),
        "select": st.none() | st.sampled_from(field.choices or ("",)),
        "choices": st.lists(st.sampled_from(field.choices or ("",)), unique=True).map(
            lambda picked: tuple(choice for choice in field.choices if choice in picked),
        ),
    }
    return strategies[field.kind]


@st.composite
def _drawn(draw: st.DrawFn) -> tuple[Form, dict[str, Value]]:
    form = draw(st.sampled_from(FORMS))
    return form, {field.name: draw(_value(field)) for field in form.fields}


def _plain(value: object) -> object:
    """Say a parsed value in the form's terms: enum values, path strings, no empty lists."""
    if isinstance(value, Enum):
        return value.value
    if isinstance(value, Path):
        return str(value)
    if isinstance(value, (list, tuple)):
        return tuple(str(_plain(item)) for item in value) or None
    if value is None or isinstance(value, bool):
        return value
    return str(value)


@given(_drawn())
@settings(
    max_examples=300,
    derandomize=True,
    database=None,
    suppress_health_check=[HealthCheck.filter_too_much],
)
def test_a_form_spells_the_argv_typer_parses_back_to_its_values(
    drawn: tuple[Form, dict[str, Value]],
) -> None:
    form, values = drawn
    assume(not form.problems(values))
    parsed: list[tuple[dict[str, object], tuple[str, ...]]] = []

    def record(
        _: Session,
        command: type[Command],
        verb: str,
        given: dict[str, object],
        extra: tuple[str, ...],
    ) -> None:
        del command, verb
        parsed.append((given, extra))

    session = Session.run
    Session.run = record  # ty: ignore[invalid-assignment]
    try:
        code = Commands().run(form.argv(values), Screen({}))
    finally:
        Session.run = session
    assert code == 0, form.line(values)
    [(given, extra)] = parsed
    for field in form.fields:
        wanted = values[field.name]
        if field.name == form.EXTRA:
            assert extra == wanted
            continue
        expected = field.default if wanted in {None, ()} else wanted
        assert _plain(given[field.name]) == _plain(expected), (form.line(values), field.name)


def test_the_menu_lists_every_registered_command() -> None:
    async def scenario() -> set[str]:
        app = Tool({}, catalog=CATALOG, poll=False)
        async with app.run_test(size=(100, 60)) as pilot:
            await pilot.pause()
            listed = app.screen.query_one("#commands", OptionList)
            return {option.id for option in listed.options if option.id is not None}

    assert asyncio.run(scenario()) == set(Commands.COMMANDS)


def test_the_menu_filter_keeps_only_what_matches() -> None:
    async def scenario() -> list[str]:
        app = Tool({}, catalog=CATALOG, poll=False)
        async with app.run_test(size=(100, 40)) as pilot:
            await pilot.press("slash", *"valid")
            await pilot.pause()
            listed = app.screen.query_one("#commands", OptionList)
            return [option.id for option in listed.options if option.id is not None]

    found = asyncio.run(scenario())
    assert found[0] == "validate"


@given(_drawn())
@settings(max_examples=25, derandomize=True, database=None, deadline=None)
def test_a_form_round_trips_a_commands_typed_options(drawn: tuple[Form, dict[str, Value]]) -> None:
    form, values = drawn
    entry = next(entry for entry in CATALOG.entries if entry.name == form.path[0])
    verb = form.path[1] if len(form.path) > 1 else ""

    async def scenario() -> dict[str, Value]:
        app = Tool({}, catalog=CATALOG, poll=False)
        async with app.run_test(size=(100, 60)) as pilot:
            await app.push_screen(Editor(entry, verb, values))
            await pilot.pause()
            return {control.field.name: control.value for control in app.screen.query(Control)}

    shown = asyncio.run(scenario())
    for field in form.fields:
        wanted = values[field.name]
        expected = field.default if wanted in {None, ()} and field.kind == "select" else wanted
        assert shown[field.name] == (expected if expected is not None else None), field.name


def _job() -> Job:
    job = Job(["check", "py"])
    job.take(Event("status", (("✓", "ok"), ("uv run ruff", "label"), ("", "dim"), ("0.9s", "dim"))))
    job.take(Event("line", (("> ", "accent"), ("pytest found 318 tests", "subtle"))))
    job.take(
        Event("block", (("✕ uv run ty", "fail"), ("error: unresolved import", "")), text="log"),
    )
    board = Board(Output(Screen({})), {"contract": (), "clippy": ("contract",), "unit": ()})
    board.finish(Step("contract", ok=True, seconds=0.8, log=None, tally=None, problems=()))
    board.start("unit")
    job.take(Event("live", live=(board.table(),)))
    return job


def test_a_run_view_renders_a_fake_commands_output_lines() -> None:
    job = _job()

    async def scenario() -> tuple[str, str]:
        app = Tool({}, catalog=CATALOG, poll=False)
        async with app.run_test(size=(110, 40)) as pilot:
            await app.push_screen(Run(job))
            await pilot.pause()
            log = app.screen.query_one("#log", RichLog)
            lines = "\n".join(line.text for line in log.lines)
            live = app.screen.query_one("#live").render()
            return lines, str(live)

    lines, _ = asyncio.run(scenario())
    assert "uv run ruff" in lines
    assert "pytest found 318 tests" in lines
    assert "error: unresolved import" in lines
    assert job.running


def test_a_finished_job_says_how_it_ended() -> None:
    job = _job()
    job.take(Event("exit", code=1))
    assert not job.running
    assert job.live == ()
    assert "failed (1)" in Paint.state(job).plain


def _size() -> Entry:
    return next(entry for entry in CATALOG.entries if entry.name == "size")


def test_down_leaves_the_size_forms_part_select_for_the_next_field() -> None:
    async def scenario() -> tuple[str, str]:
        app = Tool({}, catalog=CATALOG, poll=False)
        async with app.run_test(size=(100, 30)) as pilot:
            await app.push_screen(Editor(_size()))
            await pilot.pause()
            before = app.screen.query_one("#fields").query(Control).first().field.name
            await pilot.press("down")
            await pilot.pause()
            focused = app.focused
            after = next(
                (
                    node.field.name
                    for node in (focused, *(focused.ancestors if focused else ()))
                    if isinstance(node, Control)
                ),
                "",
            )
            return before, after

    before, after = asyncio.run(scenario())
    assert before == "part"
    assert after == "no_build"


class Recorder(Tool):
    """The app with launching recorded instead of run: a form's tests start no process."""

    def __init__(self) -> None:
        super().__init__({}, catalog=CATALOG, poll=False)
        self.launched: list[list[str]] = []

    def on_editor_launch(self, message: Editor.Launch) -> None:
        message.prevent_default()
        self.launched.append(message.argv)


def _entry(form: Form) -> tuple[Entry, str]:
    entry = next(entry for entry in CATALOG.entries if entry.name == form.path[0])
    return entry, form.path[1] if len(form.path) > 1 else ""


# Keys a person presses on a form, bar esc (which leaves it) and the app's own letters.
KEYS = (
    "down", "up", "j", "k", "tab", "shift+tab", "left", "right", "h", "l", "space", "enter",
    "y", "n", "a", "1", "pagedown", "pageup", "home", "end",
)  # fmt: skip


@given(st.sampled_from(FORMS), st.lists(st.sampled_from(KEYS), max_size=30))
# Explaining a failure traces every line Textual runs, which takes minutes; shrinking suffices.
@settings(
    max_examples=15,
    derandomize=True,
    database=None,
    deadline=None,
    phases=(Phase.generate, Phase.shrink),
)
def test_no_key_sequence_traps_the_focus_on_a_form(form: Form, keys: list[str]) -> None:
    entry, verb = _entry(form)

    async def scenario() -> None:
        app = Recorder()
        async with app.run_test(size=(100, 24)) as pilot:
            await app.push_screen(Editor(entry, verb))
            await pilot.pause()
            editor = app.screen
            assert isinstance(editor, Editor)
            await pilot.press(*keys)
            await pilot.pause()
            assert editor.at >= 0, app.focused
            stop = editor.stops[editor.at]
            field = next((node for node in stop.ancestors if isinstance(node, Control)), None)
            if field is not None:
                view = editor.query_one("#fields").region
                assert view.y <= field.region.y < view.bottom, field.field.name
            shown = {control.field.name: control.value for control in editor.query(Control)}
            assert form.argv(editor.values) == form.argv(shown)
            launched = len(app.launched)
            await pilot.press("ctrl+r")
            await pilot.pause()
            if not form.problems(editor.values):
                assert app.launched[launched:] == [form.argv(editor.values)]
            pickers = [len(picker.options) for picker in editor.query(Picker)]
            presses = len(editor.stops) + max(pickers, default=0) + 1
            await pilot.press(*["down"] * presses)
            await pilot.pause()
            assert isinstance(app.focused, Launcher)
            await pilot.press(*["up"] * presses)
            await pilot.pause()
            assert editor.at == 0

    asyncio.run(scenario())


def test_a_selects_arrows_cycle_it_and_enter_opens_it_for_up_and_down() -> None:
    async def scenario() -> list[object]:
        app = Recorder()
        async with app.run_test(size=(100, 30)) as pilot:
            await app.push_screen(Editor(_size()))
            await pilot.pause()
            seen: list[object] = []
            picker = app.screen.query_one(Picker)
            await pilot.press("right")
            seen.append(picker.value)
            await pilot.press("enter", "down", "j")
            seen.extend((picker.opened, picker.value))
            await pilot.press("escape")
            await pilot.pause()
            seen.extend(
                (picker.opened, app.focused is picker, len(picker.render().plain.splitlines())),
            )
            await pilot.press("down")
            await pilot.pause()
            seen.extend((picker.render().plain, app.screen.query_one(Launcher).line))
            return seen

    assert asyncio.run(scenario()) == [
        "wasm", True, "native", False, True, 1, f"native   {Picker.CHOOSE}", "tool size native",
    ]  # fmt: skip


def test_enter_on_the_run_line_launches_what_it_spells() -> None:
    async def scenario() -> list[list[str]]:
        app = Recorder()
        async with app.run_test(size=(100, 30)) as pilot:
            await app.push_screen(Editor(_size()))
            await pilot.pause()
            await pilot.press("right", "end")
            await pilot.pause()
            assert isinstance(app.focused, Launcher)
            await pilot.press("enter")
            await pilot.pause()
            return app.launched

    assert asyncio.run(scenario()) == [["size", "wasm"]]


def test_a_text_field_takes_typing_and_enter_or_esc_hand_back_the_keys() -> None:
    async def scenario() -> tuple[object, ...]:
        app = Recorder()
        async with app.run_test(size=(100, 40)) as pilot:
            editor = Editor(_size())
            await app.push_screen(editor)
            await pilot.pause()
            out = next(control for control in editor.query(Control) if control.field.name == "out")
            editor.go(editor.stops.index(out.edit))
            await pilot.press(*"jk.json", "enter")
            await pilot.pause()
            after_enter = editor.stops[editor.at].parent
            name = after_enter.field.name if isinstance(after_enter, Control) else ""
            editor.go(editor.stops.index(out.edit))
            await pilot.press("escape")
            await pilot.pause()
            held = app.focused is out
            await pilot.press("j")
            await pilot.pause()
            return out.value, name, held, editor.at - editor.stops.index(out.edit)

    assert asyncio.run(scenario()) == ("jk.json", "compare", True, 1)


def _screens() -> tuple[Page, ...]:
    job = _job()
    look = Tool({}).look
    results = Results(look, Path("no/such/folder"))
    size = Size(look, Path("no/such/report.json"))
    notes = Notes(Path("no/such.md"))
    return (Editor(_size()), Run(job), Runs([job]), Machine(), results, size, notes)


@pytest.mark.parametrize("height", [12, 24, 60])
def test_every_screens_footer_is_whole_above_the_last_row(height: int) -> None:
    async def scenario() -> list[tuple[str, int, int]]:
        app = Recorder()
        seen = []
        async with app.run_test(size=(100, height)) as pilot:
            await pilot.pause()
            for screen in (None, *_screens()):
                if screen is not None:
                    await app.push_screen(screen)
                    await pilot.pause()
                footer = app.screen.query_one(Footer).region
                seen.append((type(app.screen).__name__, footer.height, footer.bottom))
                if isinstance(app.screen, Editor):
                    assert app.screen.query_one(Launcher).region.bottom <= footer.y
        return seen

    for name, rows, bottom in asyncio.run(scenario()):
        assert (rows, bottom) == (1, height - 1), name


def _scrolling(widget: Widget) -> bool:
    return widget.show_vertical_scrollbar or widget.show_horizontal_scrollbar


def test_no_screen_draws_a_scrollbar_while_its_content_fits() -> None:
    async def scenario() -> list[str]:
        app = Recorder()
        drawn = []
        async with app.run_test(size=(120, 70)) as pilot:
            await pilot.pause()
            for screen in (None, *_screens()):
                if screen is not None:
                    await app.push_screen(screen)
                    await pilot.pause()
                drawn.extend(
                    f"{type(app.screen).__name__} {widget!r}"
                    for widget in app.screen.query("*")
                    if _scrolling(widget)
                )
        return drawn

    assert asyncio.run(scenario()) == []


@pytest.mark.parametrize("history", [(), (0,), (0, 0, 0, 0)])
def test_the_header_draws_no_solid_block_for_an_empty_history(history: tuple[int, ...]) -> None:
    gauge = Gauge(checkout="w", change="abc x", slots=3, cores=4, tokens=8, history=history)
    console = Console(width=100, record=True)
    console.print(Banner.draw(gauge, Tool({}).look))
    assert "█" not in console.export_text()


def test_a_click_opens_a_select_and_a_click_picks_an_option() -> None:
    async def scenario() -> tuple[bool, object]:
        app = Recorder()
        async with app.run_test(size=(100, 30)) as pilot:
            await app.push_screen(Editor(_size()))
            await pilot.pause()
            picker = app.screen.query_one(Picker)
            await pilot.click(picker)
            await pilot.pause()
            opened = picker.opened
            await pilot.click(picker, offset=(2, 0))
            await pilot.pause()
            return opened, picker.value

    assert asyncio.run(scenario()) == (True, "wasm")


# A help that spells out a fixed set of values: those belong in an enum the form can offer.
LISTED = re.compile(r"comma-separated|\b(?:one|any) of\b|(?:\b[\w-]+, ){2,}(?:or |and )?[\w-]+\b")


def test_no_option_is_a_bare_string_whose_help_lists_fixed_values() -> None:
    bare = [
        f"{' '.join(form.path)} {field.name}: {field.help}"
        for form in FORMS
        for field in form.fields
        if field.kind in {"text", "words"} and not field.integer and LISTED.search(field.help)
    ]
    assert bare == []


def test_every_validate_step_is_a_choice() -> None:
    chosen = {step.value for step in Stage}
    assert chosen >= set(Validate.STEPS)
    assert chosen >= {step for step in Validate.CHANGED if step != "affected"} | {"affected"}


def _invalid(field: Field) -> st.SearchStrategy[str]:
    if field.exists:
        return st.just("no/such/path.json")
    below = () if not field.low else (str(field.low - 1),)
    return st.sampled_from(("x", "1.5", "1e3", "ten", *below))


type Checked = tuple[Form, Field]

CHECKED = tuple(
    (form, field) for form in FORMS for field in form.fields if field.integer or field.exists
)


@given(st.sampled_from(CHECKED), st.data())
@settings(max_examples=60, derandomize=True, database=None)
def test_every_form_refuses_invalid_input_before_it_runs(
    checked: Checked,
    data: st.DataObject,
) -> None:
    form, field = checked
    bad = data.draw(_invalid(field))
    value: Value = (bad,) if field.kind == "words" else bad
    values = {**form.defaults, field.name: value}
    assert form.problems(values), form.line(values)

    ran: list[object] = []
    session = Session.run
    Session.run = lambda *_: ran.append(1)  # ty: ignore[invalid-assignment]
    try:
        code = Commands().run(form.argv(values), Screen({}))
    finally:
        Session.run = session
    assert code != 0, form.line(values)
    assert ran == []


# Most keys a whole path from the menu to a run may take: a verb and a flag, or a form of steps.
SHORT, LONG = 15, 30


def _open(name: str) -> tuple[str, ...]:
    """Return the keys that open `name`'s form from the menu: filter by it, then open it."""
    return ("slash", *name, "enter", "enter")


def _walk(keys: tuple[str, ...]) -> tuple[list[list[str]], bool]:
    """Press `keys` from the menu; return what launched and whether esc leads back to it.

    One esc leaves a text field for the field itself, so two always reach the menu.
    """

    async def scenario() -> tuple[list[list[str]], bool]:
        app = Recorder()
        async with app.run_test(size=(110, 40)) as pilot:
            await pilot.pause()
            for key in keys:
                await pilot.press(key)
                await pilot.pause()
            for _ in range(2):
                if not isinstance(app.screen, Menu):
                    await pilot.press("escape")
                    await pilot.pause()
            return app.launched, isinstance(app.screen, Menu)

    return asyncio.run(scenario())


def test_the_keyboard_reaches_a_verb_fills_a_field_and_runs_it() -> None:
    keys = (*_open("release"), "right", "down", "2", "ctrl+r")
    assert len(keys) <= SHORT
    assert _walk(keys) == ([["release", "prepare", "--version", "2"]], True)


def test_the_keyboard_sets_a_flag_and_runs_the_bench() -> None:
    keys = (*_open("bench"), "y", "ctrl+r")
    assert len(keys) <= SHORT
    assert _walk(keys) == ([["bench", "--smoke"]], True)


def test_the_keyboard_toggles_changed_picks_steps_and_runs_validate() -> None:
    steps = ("down", "down", "space", *["down"] * 6, "space", "enter")
    keys = (*_open("validate"), "down", "y", "down", "down", "down", "enter", *steps, "ctrl+r")
    assert len(keys) <= LONG
    assert _walk(keys) == (
        [["validate", "--changed", "--only", "contract", "--only", "clippy"]],
        True,
    )


def test_arrows_on_the_verb_tabs_show_each_form_without_entering_it() -> None:
    async def scenario() -> list[tuple[str, bool]]:
        app = Recorder()
        async with app.run_test(size=(110, 40)) as pilot:
            await app.push_screen(Editor(next(e for e in CATALOG.entries if e.name == "release")))
            await pilot.pause()
            seen = []
            for key in ("right", "right", "left", "down"):
                await pilot.press(key)
                await pilot.pause()
                editor = app.screen
                assert isinstance(editor, Editor)
                seen.append((editor.verb, isinstance(app.focused, Tabs)))
            return seen

    assert asyncio.run(scenario()) == [
        ("prepare", True),
        ("platforms", True),
        ("prepare", True),
        ("prepare", False),
    ]


def test_a_form_holding_a_number_below_its_floor_does_not_run() -> None:
    keys = (*_open("bench"), "down", "down", "0", "ctrl+r")
    assert _walk(keys) == ([], True)


def test_the_header_sparkline_is_a_dim_baseline_until_the_history_moves() -> None:
    theme = Theme(Theme.DARK)
    for flat in ((), (0,), (3,) * 20):
        spark = Banner.spark(flat, theme)
        assert spark.plain == Glyph.LEVELS[0] * Banner.SPARK
    moved = Banner.spark((0, 3, 1, 0), theme).plain
    assert len(moved) == Banner.SPARK
    assert max(moved, key=Glyph.LEVELS.index) == Glyph.LEVELS[Banner.PEAK]
    assert Sparkline((2, 2, 2), theme.cool).levels(8) == [0, 0, 0]


def _form() -> tuple[Tool, Editor]:
    return Recorder(), Editor(next(e for e in CATALOG.entries if e.name == "bench"))


def test_an_empty_number_field_stays_neutral_and_a_bad_one_says_why() -> None:
    async def scenario() -> list[tuple[bool, bool, str]]:
        app, editor = _form()
        async with app.run_test(size=(110, 50)) as pilot:
            await app.push_screen(editor)
            await pilot.pause()
            rows = next(c for c in editor.query(Control) if c.field.name == "operations")
            seen = []
            for keys in ((), ("minus",), ("backspace",)):
                editor.go(editor.stops.index(rows.edit))
                await pilot.press(*keys, "down")
                await pilot.pause()
                edit = rows.edit
                problem = rows.query_one(".problem", Static)
                seen.append(
                    (rows.has_class("-bad"), edit.has_class("-invalid"), str(problem.render())),
                )
            return seen

    assert asyncio.run(scenario()) == [
        (False, False, ""),
        (True, False, "Operations cannot start with -"),
        (False, False, ""),
    ]


def test_every_kind_of_input_has_one_height_and_left_edge() -> None:
    async def scenario() -> tuple[set[int], set[int], set[int]]:
        app, editor = _form()
        async with app.run_test(size=(110, 80)) as pilot:
            await app.push_screen(editor)
            await pilot.pause()
            await pilot.press("down")
            await pilot.pause()
            inputs = [c.edit for c in editor.query(Control) if isinstance(c.edit, Input)]
            kinds = {(c.field.kind, c.field.integer) for c in editor.query(Control)}
            assert {("text", True), ("words", True), ("text", False)} <= kinds
            titles = {c.query_one(".title").region.x for c in editor.query(Control)}
            return (
                {edit.region.height for edit in inputs},
                {edit.region.x for edit in inputs},
                titles,
            )

    heights, edges, titles = asyncio.run(scenario())
    assert len(heights) == 1
    assert len(edges) == 1
    assert len(titles) == 1


def test_a_collapsed_multi_select_says_its_default_and_how_to_open_it() -> None:
    async def scenario() -> str:
        app, editor = _form()
        async with app.run_test(size=(110, 50)) as pilot:
            await app.push_screen(editor)
            await pilot.pause()
            return editor.query_one(Picker).render().plain

    assert asyncio.run(scenario()) == f"all (default)   {Picker.CHOOSE}"


def test_every_screen_is_one_frame_with_one_left_edge_gutter_and_title_row() -> None:
    async def scenario() -> list[tuple[str, tuple[int, ...], tuple[int, ...], int]]:
        app = Recorder()
        seen = []
        async with app.run_test(size=(110, 40)) as pilot:
            await pilot.pause()
            for screen in (None, *_screens()):
                if screen is not None:
                    await app.push_screen(screen)
                    await pilot.pause()
                page = app.screen
                assert isinstance(page, Frame), type(page).__name__
                parts = [page.query_one(f"#{part}") for part in ("title", "body", "actions")]
                seen.append(
                    (
                        type(page).__name__,
                        tuple(part.region.x for part in parts),
                        tuple(part.region.right for part in parts),
                        parts[0].region.y,
                    ),
                )
        return seen

    seen = asyncio.run(scenario())
    assert {name for name, *_ in seen} == {
        "Menu",
        "Editor",
        "Run",
        "Runs",
        "Machine",
        "Results",
        "Size",
        "Notes",
    }
    for name, lefts, rights, title in seen:
        assert set(lefts) == {Frame.GUTTER}, name
        assert set(rights) == {110 - Frame.GUTTER}, name
        assert title == 1 + Frame.GAP, name
