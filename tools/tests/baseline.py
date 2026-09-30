from tool.size.baseline import Baseline
from tool.size.symbol import Symbol

BASE = Baseline(crates={"storage": 100_000, "merge": 50_000}, functions={"storage::big": 20_000})


def test_growth_within_the_tolerance_passes() -> None:
    now = Baseline(crates={"storage": 101_000, "merge": 50_000}, functions={"storage::big": 20_300})
    assert BASE.problems(now) == []


def test_a_crate_growing_past_the_tolerance_fails() -> None:
    now = Baseline(crates={"storage": 103_000, "merge": 50_000}, functions={"storage::big": 20_000})
    assert BASE.problems(now) == ["crate storage: 103000 bytes, over 102000"]


def test_a_new_crate_fails() -> None:
    now = Baseline(crates={**BASE.crates, "value": 1_000}, functions=BASE.functions)
    assert BASE.problems(now) == ["crate value: 1000 bytes, over 0"]


def test_a_function_newly_over_the_limit_fails() -> None:
    now = Baseline(crates=BASE.crates, functions={**BASE.functions, "merge::grown": 17_000})
    assert BASE.problems(now) == ["function over 16384 bytes: merge::grown (17000 bytes)"]


def test_a_shrink_ratchets_the_baseline_down() -> None:
    now = Baseline(crates={"storage": 90_000, "merge": 60_000}, functions={})
    assert BASE.ratchet(now) == Baseline(crates={"storage": 90_000, "merge": 50_000}, functions={})


def test_a_merge_keeps_both_sides_changes() -> None:
    base = Baseline(crates={"storage": 100, "lsm": 50, "old": 10}, functions={"f": 20_000})
    ours = Baseline(crates={"storage": 110, "lsm": 50, "old": 10}, functions={"f": 20_000})
    theirs = Baseline(crates={"storage": 100, "lsm": 45, "value": 7}, functions={"f": 21_000})
    merged = ours.merge(base, theirs)
    assert merged.crates == {"storage": 110, "lsm": 45, "value": 7}
    assert merged.functions == {"f": 21_000}


def test_a_merge_keeps_an_entry_one_side_removed_and_the_other_changed() -> None:
    base = Baseline(crates={"storage": 100})
    merged = Baseline(crates={"storage": 120}).merge(base, Baseline())
    assert merged.crates == {"storage": 120}


THIRD = Baseline(crates={"storage": 100_000}, external={"serde": 50_000, "core": 50_000})


def test_a_third_party_crate_is_judged_only_through_the_total() -> None:
    now = Baseline(crates={"storage": 100_000}, external={"serde": 53_000, "core": 49_000})
    assert THIRD.problems(now) == []


def test_a_total_growing_past_the_tolerance_fails() -> None:
    now = Baseline(crates={"storage": 100_000}, external={"serde": 55_000, "core": 50_000})
    assert THIRD.problems(now) == ["total: 205000 bytes, over 204000"]


def test_a_shrinking_total_passes_and_records_the_third_party_bytes() -> None:
    now = Baseline(crates={"storage": 90_000}, external={"serde": 58_000, "core": 50_000})
    assert THIRD.problems(now) == []
    assert THIRD.ratchet(now) == now


def test_a_growing_total_keeps_the_third_party_baseline() -> None:
    now = Baseline(crates={"storage": 100_000}, external={"serde": 51_000, "core": 50_000})
    assert THIRD.ratchet(now) == THIRD


def test_measuring_holds_our_crates_and_their_functions_apart() -> None:
    symbols = [
        Symbol("storage::big", 20_000),
        Symbol("storage::small", 100),
        Symbol("serde_json::de::huge", 30_000),
        Symbol("core::fmt::write", 500),
    ]
    now = Baseline.measure(symbols, frozenset({"storage", "merge"}))
    assert now == Baseline(
        crates={"storage": 20_100},
        functions={"storage::big": 20_000},
        external={"serde_json": 30_000, "core": 500},
    )


def test_a_rebase_takes_the_third_party_bytes_and_keeps_ours_gated() -> None:
    now = Baseline(crates={"storage": 150_000}, external={"serde": 60_000, "imbl": 1_000})
    rebased = THIRD.rebase(now)
    assert rebased == Baseline(crates={"storage": 100_000}, external=now.external)
    assert "crate storage: 150000 bytes, over 102000" in rebased.problems(now)
    assert THIRD.moves(now) == {
        "core": (50_000, 0),
        "imbl": (0, 1_000),
        "serde": (50_000, 60_000),
    }


def test_a_merge_combines_the_third_party_bytes_too() -> None:
    base = Baseline(external={"serde": 100})
    merged = Baseline(external={"serde": 90}).merge(base, Baseline(external={"serde": 120}))
    assert merged.external == {"serde": 110}
