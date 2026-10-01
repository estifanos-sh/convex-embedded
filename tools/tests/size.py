import asyncio
import json
from typing import TYPE_CHECKING, Any

from hypothesis import given, settings
from hypothesis import strategies as st
from textual.widgets import DataTable

from tool.commands.size import Size
from tool.size.breakdown import Breakdown
from tool.size.delta import Delta
from tool.size.entry import Entry
from tool.size.native import Native
from tool.size.record import Record
from tool.size.report import Sizes
from tool.size.symbol import Symbol
from tool.theme.theme import Theme
from tool.tui.app import Tool
from tool.tui.drill import Drill
from tool.tui.size import Size as Screen

if TYPE_CHECKING:
    from pathlib import Path

CRATES = ("storage", "merge", "imbl", "core")
TYPES = ("u8", "storage::Row", "merge::Group<u64>", "(u32, &str)", "fn() -> u8", "[u8; 4]")
BODIES = (
    "core::ptr::drop_glue::<{}>",
    "<alloc::vec::Vec<{}>>::push",
    "<imbl::nodes::hamt::HamtNode<{}> as core::clone::Clone>::clone",
    "storage::field::read::<{}>::{{closure#0}}",
)
SYMBOL = st.builds(
    Symbol,
    st.builds(
        "{}::{}::f{}".format,
        st.sampled_from(CRATES),
        st.sampled_from(("store", "field", "engine")),
        st.integers(0, 40),
    ),
    st.integers(1, 2_000),
)


@given(st.sampled_from(BODIES), st.lists(st.sampled_from(TYPES), min_size=2, unique=True))
def test_every_copy_of_a_generic_body_groups_under_one_name(body: str, types: list[str]) -> None:
    names = {Symbol(body.format(kind), 1).generic for kind in types}
    assert len(names) == 1
    assert "<…>" in names.pop()


def test_a_qualified_path_keeps_its_brackets_and_its_trait() -> None:
    symbol = Symbol("<archery::ArcK as archery::Kind>::make_mut::<imbl::Node<u8>>::{closure#0}", 1)
    assert symbol.generic == "<archery::ArcK as archery::Kind>::make_mut::<…>::{closure#0}"


@given(st.lists(SYMBOL, max_size=60))
def test_a_breakdown_attributes_every_byte_once_at_each_grain(symbols: list[Symbol]) -> None:
    read = Breakdown(tuple(symbols)).read()
    total = sum(symbol.size for symbol in symbols)
    assert read["total"] == total
    assert sum(row["size"] for row in read["crates"]) == total
    assert sum(row["size"] for row in read["modules"]) == total
    assert {row["crate"] for row in read["modules"]} == {row["name"] for row in read["crates"]}
    listed = sorted(row["size"] for row in read["functions"])
    assert listed == sorted(s.size for s in symbols if s.size >= Breakdown.LISTED)
    for group in read["monomorphs"]:
        assert group["count"] > 1
        assert group["largest"] <= group["size"]


def _report(symbols: list[Symbol], artifact: int = 1_000) -> dict[str, Any]:
    data = Breakdown(tuple(symbols)).read()
    shipped = {"raw": artifact, "brotli": artifact // 3}
    return {"change": "abc", "wasm": {**data, "tool": "twiggy", "artifact": shipped}}


@given(st.lists(SYMBOL, max_size=30), st.lists(SYMBOL, max_size=30))
def test_movers_come_biggest_first_and_a_report_never_moves_against_itself(
    now: list[Symbol],
    then: list[Symbol],
) -> None:
    same = Delta(_report(now), _report(now)).read()["parts"]["wasm"]
    assert same["movers"] == []
    moved = Delta(_report(now, 1_200), _report(then)).read()["parts"]["wasm"]
    sizes = [abs(mover["delta"]) for mover in moved["movers"]]
    assert sizes == sorted(sizes, reverse=True)
    assert all(mover["delta"] == mover["after"] - mover["before"] for mover in moved["movers"])
    assert moved["totals"]["raw"] == [1_000, 1_200]


def test_a_marked_report_names_mains_bytes_on_every_row() -> None:
    now = _report([Symbol("storage::store::f", 300), Symbol("merge::engine::g", 500)])
    then = _report([Symbol("storage::store::f", 200)])
    marked = Delta(now, then).marked()["wasm"]
    assert {row["name"]: row["before"] for row in marked["crates"]} == {"storage": 200, "merge": 0}


def test_nm_sizes_a_macho_symbol_to_the_next_and_an_elf_symbol_by_its_size() -> None:
    macho = (
        "0000000000000100 t <storage::Store>::open\n"
        "0000000000000140 T _napi_init\n"
        "0000000000000150 t last\n"
    )
    assert Native.parse(macho) == (Symbol("<storage::Store>::open", 64), Symbol("napi_init", 16))
    elf = "0000000000000100 0000000000000020 t merge::apply::h0123456789abcdef\n"
    assert Native.parse(elf) == (Symbol("merge::apply", 32),)


def test_the_landing_line_names_the_move_since_main_last_shipped() -> None:
    now = {"raw": 3 * 1024 * 1024, "brotli": 1024 * 1024}
    line = Record.moved(
        now,
        {"change": "abcd1234", "raw": now["raw"] - 2048, "brotli": now["brotli"] + 512},
    )
    assert line == (
        "size: browser wasm 1.00 MiB brotli (-512 B), 3.00 MiB raw (+2.0 KiB) since main abcd1234"
    )
    assert Record.moved(now, None).endswith("main's first measurement")


def test_the_record_keeps_mains_report_and_what_it_shipped(tmp_path: Path) -> None:
    record = Record(tmp_path / "size")
    assert record.report is None
    report = _report([Symbol("storage::store::f", 300)])
    record.keep(report)
    assert record.report == report
    assert record.shipped == {"change": "abc", "raw": 1_000, "brotli": 333}


SAMPLE = [
    Symbol("storage::store::open", 4_000),
    Symbol("storage::store::small", 100),
    Symbol("storage::field::read", 2_000),
    Symbol("merge::engine::apply", 3_000),
]


def test_the_drill_descends_crate_module_function_and_counts_what_it_does_not_list() -> None:
    drill = Drill(_report(SAMPLE))
    assert [row.name for row in drill.rows()] == ["storage", "merge"]
    assert drill.open("storage")
    assert [(row.name, row.size) for row in drill.rows()] == [
        ("storage::store", 4_100),
        ("storage::field", 2_000),
    ]
    assert drill.open("storage::store")
    rows = drill.rows()
    assert sum(row.size for row in rows) == SAMPLE[0].size + SAMPLE[1].size
    assert rows[-1].name == f"1 functions under {Breakdown.LISTED} bytes"
    assert not drill.open(rows[0].name)
    assert drill.up()
    assert drill.up()
    assert not drill.up()
    drill.cycle("order")
    drill.cycle("order")
    assert [row.name for row in drill.rows()] == ["merge", "storage"]


def test_the_summary_reads_as_tables() -> None:
    report = Delta(_report(SAMPLE, 1_100), _report(SAMPLE[:2])).marked()
    report["delta"] = Delta(_report(SAMPLE, 1_100), _report(SAMPLE[:2])).read()
    titles = [table.title for table in Size.tables(report)]
    assert titles[0] == "Browser WASM"
    assert "Browser WASM: biggest movers since main abc" in titles
    head = Size.tables(report)[0].plain().splitlines()
    assert head[2].split()[-1] == "+100"


@given(
    st.lists(st.integers(0, 10**9), min_size=3, max_size=3),
    st.sampled_from(sorted(Sizes.TOTALS)),
)
@settings(max_examples=30, derandomize=True, database=None)
def test_the_package_payload_reads_as_one_row_per_kind(sizes: list[int], name: str) -> None:
    raw, gzip, brotli = sorted(sizes, reverse=True)
    entry = {"path": name, "raw": raw, "gzip": gzip, "brotli": brotli}
    report = {"package": {"exports": {}, "payload": {name: entry}}}
    payload = Size.tables(report)[-1]
    assert payload.title == "Package payload, by kind and profile"
    [row] = payload.rows
    assert [cell for cell, _ in row] == [
        name,
        Entry.human(raw),
        Entry.human(gzip),
        Entry.human(brotli),
    ]


def test_the_size_screen_opens_a_crate_and_backs_out_to_the_menu(tmp_path: Path) -> None:
    path = tmp_path / "report.json"
    path.write_text(json.dumps(_report(SAMPLE)))

    async def scenario() -> list[object]:
        app = Tool({}, poll=False)
        async with app.run_test(size=(120, 30)) as pilot:
            await app.push_screen(Screen(Theme(Theme.DARK), path))
            await pilot.pause()
            table = app.screen.query_one(DataTable)
            seen: list[object] = [table.row_count]
            await pilot.press("enter")
            await pilot.pause()
            seen.append(table.row_count)
            screen = app.screen
            assert isinstance(screen, Screen)
            seen.append(screen.drill.crumbs)
            await pilot.press("escape", "escape")
            await pilot.pause()
            seen.append(isinstance(app.screen, Screen))
            return seen

    assert asyncio.run(scenario()) == [2, 2, ("modules", "storage"), False]
