from typing import TYPE_CHECKING

from recorder import Recorder

from tool.core.workspace import Workspace
from tool.suite.rust import Rust

if TYPE_CHECKING:
    from pathlib import Path


def test_a_package_selection_becomes_a_filter_over_the_workspace_build() -> None:
    selected = Rust.select(["-p", "remote", "--test", "driver", "--package=merge"])

    assert selected == ["-E", "package(remote) | package(merge)", "--test", "driver"]


def test_a_package_selection_narrows_a_filterset_rather_than_widening_it() -> None:
    selected = Rust.select(["-p", "remote", "-E", "test(=rows::a_page_answer_counts_as_a_pull)"])

    assert selected == [
        "-E",
        "(package(remote)) & (test(=rows::a_page_answer_counts_as_a_pull))",
    ]


def test_every_filterset_is_one_union_under_the_package_selection() -> None:
    selected = Rust.select(
        ["--filterset", "test(a)", "-p", "merge", "--filterset=binary(tree)"],
    )

    assert selected == ["-E", "(package(merge)) & ((test(a)) | (binary(tree)))"]


def test_a_name_filter_after_a_package_stays_a_name_filter() -> None:
    selected = Rust.select(["-p", "remote", "a_page_answer_counts_as_a_pull"])

    assert selected == ["-E", "package(remote)", "a_page_answer_counts_as_a_pull"]


def test_the_changed_crates_narrow_a_package_selection_too() -> None:
    selected = Rust.select(["-p", "merge"], affected="rdeps(value)")

    assert selected == ["-E", "(rdeps(value)) & (package(merge))"]


def test_arguments_after_the_test_binary_separator_are_the_binary_s() -> None:
    selected = Rust.select(["-p", "merge", "--", "-E", "--exact"])

    assert selected == ["-E", "package(merge)", "--", "-E", "--exact"]


def test_the_cost_gates_run_under_nextest_in_release_and_take_its_filtersets(
    tmp_path: Path,
) -> None:
    """One runner: a filterset narrows the cost gates as it narrows every other test."""
    shell = Recorder(tmp_path, statuses=[0, 0])
    Rust(Workspace(tmp_path), shell).run(["-E", "test(marks)"], changed=False, cost=True)
    build, run = (args for args, _ in shell.calls)
    assert build[:5] == ["cargo", "nextest", "run", "--cargo-profile", "release"]
    assert "--no-run" in build
    assert run[run.index("-E") + 1] == f"({Rust.COST}) & (test(marks))"
