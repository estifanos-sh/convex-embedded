import io
import json
from pathlib import Path
from typing import TYPE_CHECKING, ClassVar

from tool.commands.budget import Status
from tool.commands.lane import Lane
from tool.commands.mutants import Mutants
from tool.commands.size import Size
from tool.commands.stack import Stack
from tool.core.budget import Holder
from tool.core.meter import Meter
from tool.core.output import Output
from tool.core.screen import Screen
from tool.core.shell import Shell
from tool.core.tally import Tally
from tool.core.workspace import Workspace
from tool.size.attribution import Attribution
from tool.suite.linear import Linear

if TYPE_CHECKING:
    from tool.core.table import Table


def _lines(table: Table) -> list[str]:
    return table.plain().splitlines()


def test_budget_shows_one_row_per_process_with_every_slot_it_holds_longest_first() -> None:
    holders = [
        Holder(0, 11, "w-a", "tool test rust", 100.0),
        Holder(2, 22, "w-b", "tool test server --file x", 50.0),
        Holder(3, 22, "w-b", "tool test server --file x", 50.0),
    ]
    header, first, second = _lines(Status.holders(holders))
    assert header.split() == ["lane", "pid", "slots", "held", "command"]
    assert first.split()[:3] == ["w-b", "22", "2,3"]
    assert first.endswith("tool test server --file x")
    assert second.split()[:3] == ["w-a", "11", "0"]


def test_a_lane_says_where_it_is_and_what_finishes_it(tmp_path: Path) -> None:
    lines = _lines(Lane.ready("toolux", tmp_path, "abcd1234 main", [Path(".env.local")]))
    assert lines[0].split() == ["lane", "toolux"]
    assert lines[1] == f"path  {tmp_path}"
    assert any("uv run tool validate --changed" in line for line in lines)
    assert lines[-1].strip().endswith("jj bookmark set rift/toolux -r @")


def test_a_test_run_totals_its_lanes_and_marks_a_missing_report() -> None:
    table = Tally.table(
        [
            ("unit", Tally(412, 0, 0)),
            ("server", Tally(1_200, 2, 1, ("a.ts > breaks",))),
            ("surface", None),
        ],
    )
    header, unit, server, surface, total = _lines(table)
    assert header.split() == ["lane", "tests", "failed", "skipped"]
    assert unit.split() == ["unit", "412", "0", "0"]
    assert server.split() == ["server", "1,200", "2", "1"]
    assert surface.split() == ["surface", "no", "report"]
    assert total.split() == ["total", "1,612", "2", "1"]


def test_a_lane_names_its_failing_tests_under_its_tally() -> None:
    err = io.StringIO()
    output = Output(Screen({}, out=io.StringIO(), err=err))
    failures = tuple(f"a.ts > case {index}" for index in range(Output.FAILURES + 2))
    output.tally("unit", Tally(20, len(failures), 0, failures))
    lines = err.getvalue().splitlines()
    assert lines[0] == f"✗ unit  20 run, {len(failures)} failed, 0 skipped"
    assert lines[1] == "    ✗ a.ts > case 0"
    assert lines[-1] == "    … 2 more in the lane's report"


def test_nextest_lines_count_the_run_its_failures_and_its_skips() -> None:
    meter = Meter("nextest")
    for line in (
        "        PASS [   0.01s] (  1/3) merge::convergence drawn::a",
        "        FAIL [   0.02s] (  2/3) storage::cost   reads::quadratic",
        "        PASS [   0.01s] (  3/3) merge::convergence drawn::b",
        "        FAIL [   0.02s] (  2/3) storage::cost reads::quadratic",
        "     Summary [   1.20s] 3 tests run: 2 passed, 1 failed, 4 skipped",
    ):
        meter.feed(line)
    assert meter.tally == Tally(3, 1, 4, ("storage::cost reads::quadratic",))


def test_mutants_show_what_each_pass_judged() -> None:
    judged = [
        ("own crate", {"caught": ["a", "b"], "missed": ["c"], "timeout": [], "unviable": ["d"]}),
        ("merge + storage", {"caught": [], "missed": ["c"], "timeout": [], "unviable": []}),
    ]
    header, first, second = _lines(Mutants.table(judged))
    assert header.split() == ["judged", "by", "mutants", "caught", "missed", "timeout", "unviable"]
    assert first.split() == ["own", "crate", "4", "2", "1", "0", "1"]
    assert second.split() == ["merge", "+", "storage", "1", "0", "1", "0", "0"]


def test_a_stack_names_each_commits_fate(tmp_path: Path) -> None:
    stack = Stack(Workspace(tmp_path), Shell(tmp_path), Output())
    stack.fates += [
        ("aaaaaaaaaaaa", "moved", "", "first lane commit"),
        ("bbbbbbbbbbbb", "copied", "as cccccccc; work builds on it", "shared base"),
        ("dddddddddddd", "conflict", "src/a.ts", "second lane commit"),
    ]
    header, moved, copied, conflict = _lines(stack.table())
    assert header.split() == ["change", "fate", "title"]
    assert moved.split() == ["aaaaaaaa", "↷", "moved", "first", "lane", "commit"]
    assert "⧉ copied" in copied
    assert "as cccccccc" in copied
    assert conflict.split()[:4] == ["dddddddd", "✗", "conflict", "src/a.ts"]


def test_the_linear_bench_marks_the_fastest_contender_never_the_floor(tmp_path: Path) -> None:
    rows = [
        {"scale": 10_000, "subject": subject, "workload": "read", "phase": "warm", "ms": ms}
        for subject, ms in (("embedded", 12.5), ("indexeddb", 30.0), ("opfs-floor", 2.0))
    ]
    path = tmp_path / "linear.chromium.json"
    path.write_text(json.dumps({"browser": "chromium", "seed": 1, "rows": rows}))
    report = Linear.open(path)
    assert report is not None
    table = report.table()
    [row] = table.rows
    assert list(row[3:]) == [("12.5 *", "best"), ("30.0  ", ""), ("2.0  ", "dim")]
    title, header, line = table.plain().splitlines()
    assert "chromium" in title
    assert header.split() == ["scale", "workload", "phase", "embedded", "indexeddb", "opfs-floor"]
    assert line.split() == ["10,000", "read", "warm", "12.5", "*", "30.0", "2.0"]
    assert Linear.open(tmp_path / "missing.json") is None


def test_the_size_report_reads_as_tables() -> None:
    shipped = {"raw": 3_000_000, "gzip": 1_400_000, "brotli": 1_000_000}
    table = Size.shipped(shipped, {"raw": 2_900_000, "gzip": 1_400_000, "brotli": 990_000})
    title, header, raw, _, brotli = table.plain().splitlines()
    assert title == "Browser WASM"
    assert header.split() == ["shipped", "change"]
    assert raw.split()[:3] == ["raw", "2.86", "MiB"]
    assert "+" in brotli
    crates = Size.rows("by crate", [{"name": "storage", "size": 1_044_228, "count": 900}])
    assert crates.plain().splitlines()[-1].split() == ["1,044,228", "900", "storage"]


class Twiggy(Shell):
    """A shell whose every `read` is a twiggy listing, kept in `reads`."""

    reads: ClassVar[list[tuple[object, ...]]] = []

    def read(self, *args: object, **_: object) -> str:
        Twiggy.reads.append(args)
        return json.dumps([{"name": "merge::State::apply::h0123", "shallow_size": 40}])


def test_the_report_the_crate_table_and_the_gate_read_twiggy_once(tmp_path: Path) -> None:
    attribution = Attribution(Twiggy(tmp_path), tmp_path)
    names = tmp_path / "names.wasm"
    first = attribution.symbols(names)
    again = attribution.symbols(names)
    assert first is again
    assert len(Twiggy.reads) == 1
