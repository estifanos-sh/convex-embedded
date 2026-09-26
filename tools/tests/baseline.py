from tool.size.baseline import Baseline

BASE = Baseline(crates={"storage": 100_000, "merge": 50_000}, functions={"storage::big": 20_000})


def test_growth_within_the_tolerance_passes() -> None:
    now = Baseline(crates={"storage": 101_000, "merge": 50_000}, functions={"storage::big": 20_300})
    assert BASE.problems(now) == []


def test_a_crate_growing_past_the_tolerance_fails() -> None:
    now = Baseline(crates={"storage": 103_000, "merge": 50_000}, functions={"storage::big": 20_000})
    assert BASE.problems(now) == ["crate storage: 103000 bytes, over 102000"]


def test_a_new_crate_fails() -> None:
    now = Baseline(crates={**BASE.crates, "regex": 4_000}, functions=BASE.functions)
    assert BASE.problems(now) == ["crate regex: 4000 bytes, over 0"]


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
