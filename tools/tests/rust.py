from tool.suite.rust import Rust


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
