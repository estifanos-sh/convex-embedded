from tool.suite.rust import Rust


def test_a_package_selection_becomes_a_filter_over_the_workspace_build() -> None:
    rest, names = Rust.packages(["-p", "remote", "--test", "driver", "--package=merge"])

    assert rest == ["--test", "driver"]
    assert names == ["remote", "merge"]
