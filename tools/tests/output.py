import contextlib
import io
import re
from typing import TYPE_CHECKING

import pytest

from tool.core.error import MissingError
from tool.core.excerpt import Excerpt
from tool.core.meter import Meter
from tool.core.output import Output
from tool.core.report import Report, Step
from tool.core.screen import Screen
from tool.core.table import Table
from tool.core.tally import Tally
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from pathlib import Path


# What rich's Console reads from the process environment, beside the env a Screen is handed.
INHERITED = (
    "NO_COLOR",
    "FORCE_COLOR",
    "TERM",
    "COLORTERM",
    "COLUMNS",
    "LINES",
    "TTY_COMPATIBLE",
    "TTY_INTERACTIVE",
    "TOOL_VERBOSE",
)


@pytest.fixture(autouse=True)
def bare(monkeypatch: pytest.MonkeyPatch) -> None:
    for name in INHERITED:
        monkeypatch.delenv(name, raising=False)


class Terminal(io.StringIO):
    """A stream that says it is a terminal."""

    def isatty(self) -> bool:
        return True


def _plain(env: dict[str, str] | None = None) -> tuple[Output, io.StringIO, io.StringIO]:
    out, err = io.StringIO(), io.StringIO()
    return Output(Screen(env or {}, out=out, err=err)), out, err


def test_off_a_terminal_only_a_failed_step_is_shown() -> None:
    output, out, err = _plain()
    output.start("cargo rustc node").done(ok=True)
    output.start("vp test run").done(ok=False)

    [line] = err.getvalue().splitlines()
    assert line.startswith("✕ vp test run")
    assert out.getvalue() == ""


def test_a_step_line_says_how_the_work_went_and_how_long_it_took() -> None:
    output, out, err = _plain({"TOOL_VERBOSE": "1"})
    output.start("cargo rustc node").done(ok=True)
    failed = output.start("vp test run")
    failed.update("3 files · 12 tests · 1 failed")
    failed.done(ok=False)

    first, second = err.getvalue().splitlines()
    assert re.fullmatch(r"✓ cargo rustc node  \d+\.\ds", first)
    assert re.fullmatch(r"✕ vp test run  3 files · 12 tests · 1 failed  \d+\.\ds", second)
    assert out.getvalue() == ""


def test_a_group_that_passed_is_its_label_and_time_alone() -> None:
    output, _, err = _plain({"TOOL_VERBOSE": "1"})
    with output.grouped("py      ruff, ty and pytest") as grouped:
        grouped.start("uv run ruff").done(ok=True)
        grouped.start("uv run pytest").done(ok=True)

    [line] = err.getvalue().splitlines()
    assert re.fullmatch(r"✓ py      ruff, ty and pytest  \d+\.\ds", line)


def test_a_group_that_failed_names_the_command_that_failed() -> None:
    output, _, err = _plain()
    with contextlib.suppress(MissingError), output.grouped("rust  rustfmt and clippy") as grouped:
        grouped.start("cargo fmt").done(ok=False)
        raise MissingError(what="a formatted tree")

    [line] = err.getvalue().splitlines()
    assert re.fullmatch(r"✕ rust  rustfmt and clippy  cargo fmt failed  \d+\.\ds", line)


def test_a_wait_names_what_it_waits_for_when_it_starts_and_ends() -> None:
    output, _, err = _plain({"TOOL_VERBOSE": "1"})
    with output.wait("dist: generate waits for the test runs"):
        pass

    start, end = err.getvalue().splitlines()
    assert start == "⧗ dist: generate waits for the test runs"
    assert re.fullmatch(r"⧗ dist: generate waits for the test runs  \d+\.\ds", end)


def test_a_failure_block_leads_with_the_error_and_folds_the_rest(tmp_path: Path) -> None:
    log = tmp_path / "pnpm.log"
    warnings = [
        f"[WARN] Skip adding {name} to the default catalog because it already exists as ^1.0.{n}."
        " Please use `pnpm update` to update the catalogs."
        for n, name in enumerate(("ws", "vite", "@types/node", "oxc-parser"))
    ]
    noise = [f"{word} done" for word in "abcdefghijklmnopqrst"]
    lines = [*noise, *warnings, "[ERR_PNPM_UNUSED_PATCH] unused"]
    log.write_text("".join(f"{line}\n" for line in lines))
    output, out, err = _plain()
    output.excerpt("pnpm update", log, "pnpm update exited 1")

    first, error, *tail, footer = err.getvalue().splitlines()
    assert first == "✕ pnpm update"
    assert error == "  │ [ERR_PNPM_UNUSED_PATCH] unused"
    assert tail[-1] == (
        f"  │ {Glyph.TIMES}4 [WARN] Skip adding … to the default catalog because it already"
        " exists as … Please use `pnpm update` to update the catalogs."
    )
    assert len(tail) == Excerpt.TAIL
    assert footer == f"  13 more lines in {log}"
    assert out.getvalue() == ""


def test_a_failure_block_without_an_error_line_leads_with_the_exit(tmp_path: Path) -> None:
    log = tmp_path / "cargo.log"
    log.write_text("compiling\n")
    output, _, err = _plain()
    output.excerpt("cargo test", log, "cargo test exited 101")

    assert (
        err.getvalue() == f"✕ cargo test\n  │ cargo test exited 101\n  │ compiling\n  log  {log}\n"
    )


def test_a_typed_error_is_one_plain_line_off_a_terminal() -> None:
    output, _, err = _plain()
    output.error("build", MissingError(what="wasm-opt", fix="run `vp install`"))

    assert err.getvalue() == "✕ tool build: missing wasm-opt; run `vp install`\n"


def test_the_validate_summary_is_a_plain_table(tmp_path: Path) -> None:
    report = Report("validate dev", tmp_path)
    report.steps += [
        Step("install", ok=True, seconds=0.2, log=None, tally=None, problems=()),
        Step("rust", ok=True, seconds=67.3, log=None, tally=Tally(783, 0, 38), problems=()),
        Step("check", ok=True, seconds=41.0, log=None, tally=None, problems=(), cached=True),
        Step(
            "unit",
            ok=False,
            seconds=12.5,
            log="unit.txt",
            tally=Tally(40, 1, 0),
            problems=("The unit lane reported 1 failing tests.",),
        ),
        Step("smoke", ok=False, seconds=0.0, log=None, tally=None, problems=("needs unit",)),
    ]
    output, out, _ = _plain()
    output.table(report.table())

    assert out.getvalue().splitlines() == [
        "validate dev: failed",
        "   step     state    time  tests                          detail",
        "✓  install  ok       0.2s",
        "✓  rust     ok      1m07s  783 run, 0 failed, 38 skipped",
        "○  check    hit     41.0s",
        (
            "✕  unit     failed  12.5s  40 run, 1 failed, 0 skipped    "
            "The unit lane reported 1 failing tests."
        ),
        "·  smoke    needs                                         needs unit",
        "2 ok · 1 hit · 1 failed · 1 needs · 823 tests",
    ]


def test_no_color_draws_plain_text_on_a_terminal() -> None:
    colored_err, plain_err = Terminal(), Terminal()
    colored = Screen({}, out=Terminal(), err=colored_err)
    plain = Screen({"NO_COLOR": "1"}, out=Terminal(), err=plain_err)

    assert colored.fancy
    assert colored.animated
    assert not plain.fancy
    assert not plain.animated
    for screen in (colored, plain):
        Output(screen).warning("slot 2 is held")
    assert "\x1b[" in colored_err.getvalue()
    assert plain_err.getvalue() == "! slot 2 is held\n"


def test_verbose_keeps_color_and_drops_the_live_region() -> None:
    screen = Screen({"TOOL_VERBOSE": "1"}, out=Terminal(), err=Terminal())
    assert screen.fancy
    assert not screen.animated


def test_a_meter_counts_what_the_runners_say() -> None:
    vitest = Meter("vitest")
    for line in (
        " ✓ |unit| tests/unit/tabs.ts (6 tests) 18505ms",
        " \u276f |browser (chromium)| tests/browser/coordination.ts (10 tests | 1 failed) 54811ms",
        "stdout | tests/unit/tabs.ts > a log line",
    ):
        vitest.feed(line)
    nextest = Meter("nextest")
    for line in (
        "    Starting 783 tests across 42 binaries (38 tests skipped)",
        "        PASS [   0.016s] (  1/783) binding::codec laws::round_trip",
        "        FAIL [  45.389s] (  2/783) storage::durability power::cut",
        "        FAIL [  45.389s] (  2/783) storage::durability power::cut",
    ):
        nextest.feed(line)

    assert vitest.text == "2 files · 16 tests · 1 failed"
    assert nextest.text == "2/783 tests · 1 failed"


def test_off_a_terminal_a_step_line_reads_like_a_task_line() -> None:
    output, _, err = _plain()
    for step in (
        Step("check", ok=True, seconds=2.5, log=None, tally=None, problems=()),
        Step("contract", ok=True, seconds=6.3, log=None, tally=None, problems=(), cached=True),
        Step("affected", ok=True, seconds=206.0, log=None, tally=Tally(512, 0, 0), problems=()),
        Step("smoke", ok=False, seconds=0.0, log=None, tally=None, problems=("needs unit",)),
    ):
        output.screen.line(*step.line_cells(8))

    assert err.getvalue().splitlines() == [
        "✓ check     2.5s",
        "○ contract  unchanged since it passed  6.3s",
        "✓ affected  512 run, 0 failed, 0 skipped  3m26s",
        "· smoke     needs unit",
    ]


def test_a_fitted_plain_table_cuts_its_wide_column_to_the_width() -> None:
    table = Table(
        ("change", "title"),
        ((("qpuywkyu", ""), ("word " * 40, "")), (("uqyqouoz", ""), ("short", ""))),
        wide=1,
        fit=True,
    )

    assert table.plain().splitlines() == [
        "change    title",
        "qpuywkyu  " + ("word " * 13)[:61] + "…",
        "uqyqouoz  short",
    ]


def test_a_plain_table_keeps_a_wide_column_whole_unless_it_fits() -> None:
    table = Table(("log",), ((("target/tool/logs/" + "x" * 100, ""),),), wide=0)

    assert table.plain().splitlines()[1] == "target/tool/logs/" + "x" * 100
