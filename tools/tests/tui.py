import asyncio
from enum import Enum
from pathlib import Path
import string
from typing import TYPE_CHECKING

from hypothesis import HealthCheck, assume, given, settings
from hypothesis import strategies as st
from textual.widgets import OptionList, RichLog

from tool.core.board import Board
from tool.core.commands import Commands
from tool.core.output import Output
from tool.core.report import Step
from tool.core.screen import Screen
from tool.core.session import Session
from tool.tui.app import Tool
from tool.tui.catalog import Catalog
from tool.tui.control import Control
from tool.tui.editor import Editor
from tool.tui.event import Event
from tool.tui.field import Value
from tool.tui.form import Form
from tool.tui.job import Job
from tool.tui.paint import Paint
from tool.tui.run import Run

if TYPE_CHECKING:
    from tool.core.command import Command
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
        "choices": st.lists(st.sampled_from(field.choices or ("",)), unique=True).map(tuple),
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
