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
