import asyncio
import json
from pathlib import Path

from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from rich.console import Console

from tool.chart.bars import Bars
from tool.chart.export import Export, Kind
from tool.chart.hue import Hue
from tool.chart.lines import Lines
from tool.chart.race import Race
from tool.suite.linear import Linear
from tool.theme.theme import Theme
from tool.tui.app import Tool
from tool.tui.results import Results

SUBJECTS = ("embedded", "lsm-engine", "indexeddb", "turso", "opfs-floor", "indexeddb-strict")
WORKLOADS = ("load", "first-list", "hydrate", "list", "point", "write", "stored-bytes")
BROWSERS = ("chromium", "webkit")
THEMES = (Theme(Theme.DARK), Theme(Theme.LIGHT))


@st.composite
def _report(draw: st.DrawFn) -> Linear:
    """Draw a report as the bench writes one: a row per scale, subject, workload and phase."""
    scales = draw(st.lists(st.sampled_from((1_000, 10_000, 100_000)), min_size=1, unique=True))
    subjects = draw(st.lists(st.sampled_from(SUBJECTS), min_size=1, unique=True))
    workloads = draw(st.lists(st.sampled_from(WORKLOADS), min_size=1, unique=True))
    rows = []
    for scale in scales:
        for subject in subjects:
            for workload in workloads:
                phases = ("once",) if workload in {"load", "write", "stored-bytes"} else ()
                for phase in phases or ("cold", "warm"):
                    ms = draw(st.floats(0, 1e7, allow_nan=False, allow_infinity=False))
                    rows.append(
                        {
                            "browser": "chromium",
                            "scale": scale,
                            "subject": subject,
                            "workload": workload,
                            "phase": phase,
                            "ops": 1,
                            "ms": ms,
                        },
                    )
    return Linear("chromium", tuple(rows), 1)


@given(_report())
@settings(max_examples=20, derandomize=True, database=None, deadline=None)
def test_every_bar_group_marks_its_fastest_contender_and_never_the_floor(report: Linear) -> None:
    for chart in Race(report).charts:
        if not isinstance(chart, Bars):
            continue
        for _, entries in chart.groups:
            best = Linear.best(dict(entries))
            contenders = {name: v for name, v in entries if name not in Linear.FLOORS}
            if len(contenders) < 2:  # noqa: PLR2004 -- a race needs two
                assert best is None
            else:
                assert best is not None
                assert best not in Linear.FLOORS
                assert contenders[best] == min(contenders.values())


@given(_report())
@settings(max_examples=20, derandomize=True, database=None, deadline=None)
def test_a_line_per_store_crosses_every_scale_and_no_variant_shares_a_colour(
    report: Linear,
) -> None:
    lines = [chart for chart in Race(report).charts if isinstance(chart, Lines)]
    assert bool(lines) == (len(report.scales) > 1 and any(lines))
    for chart in lines:
        assert chart.scales == tuple(report.scales)
        named = [subject for subject, _ in chart.series]
        assert not any(Hue.variant(subject) for subject in named)
        assert all(len(values) == len(chart.scales) for _, values in chart.series)
        colours = [Hue.css(subject) for subject in named]
        assert len(set(colours)) == len(colours)


@given(_report(), st.sampled_from(THEMES))
@settings(max_examples=20, derandomize=True, database=None, deadline=None)
def test_every_export_carries_every_chart(report: Linear, theme: Theme) -> None:
    export = Export((report,), theme)
    charts = Race(report).charts
    data = json.loads(export.text(Kind.JSON))
    [race] = data["races"]
    assert Linear.decode(race) == report
    assert [chart["title"] for chart in race["charts"]] == [chart.title for chart in charts]
    page = export.text(Kind.HTML)
    assert page.count('<svg class="chart"') == len(charts)
    for palette in (Theme.DARK, Theme.LIGHT):
        assert f"--background: {palette.background};" in page
    assert export.text(Kind.SVG).startswith("<svg")


@given(_report(), st.integers(40, 160))
@settings(max_examples=20, derandomize=True, database=None, deadline=None)
def test_the_terminal_charts_fit_the_width_they_are_given(report: Linear, width: int) -> None:
    console = Console(width=width, record=True, color_system=None)
    console.print(Race(report).plot(Theme(Theme.DARK), width))
    assert all(len(line) <= width for line in console.export_text().splitlines())


@given(report=_report())
@settings(
    max_examples=3,
    derandomize=True,
    database=None,
    deadline=None,
    suppress_health_check=[HealthCheck.function_scoped_fixture],
)
def test_the_results_screen_lists_every_report_and_exports_it_beside_itself(
    report: Linear,
    tmp_path: Path,
) -> None:
    for browser in BROWSERS:
        text = json.dumps({**report.encode(), "browser": browser})
        (tmp_path / f"linear.{browser}.json").write_text(text)
    (tmp_path / "linear.quiet.json").write_text("{}")

    async def scenario() -> int:
        app = Tool({}, poll=False, bench=tmp_path)
        async with app.run_test(size=(120, 40)) as pilot:
            await pilot.pause()
            await pilot.press("c")
            await pilot.pause()
            results = app.screen
            assert isinstance(results, Results)
            for key in ("s", "h", "d"):
                await pilot.press(key)
                await pilot.pause()
            return len(results.shelves)

    assert asyncio.run(scenario()) == len(BROWSERS)
    for kind in ("svg", "html", "charts.json"):
        [written] = tmp_path.glob(f"linear.*.{kind}")
        assert written.stat().st_size > 0
