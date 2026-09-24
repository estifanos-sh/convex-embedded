from tool.core.layout import Layout


def tree(*paths: str) -> Layout:
    return Layout(paths, pending=frozenset())


def test_a_domain_binary_with_one_word_modules_passes() -> None:
    layout = tree(
        "crates/merge/src/engine.rs",
        "crates/merge/tests/convergence.rs",
        "crates/merge/tests/convergence/drawn.rs",
        "crates/merge/tests/support/mod.rs",
        "packages/embedded/tests/unit/clock.ts",
        "packages/embedded/tests/testkit/scratch.setup.ts",
        "packages/embedded/tests/fixture/convex/_generated/api.d.ts",
    )
    assert layout.check() == []


def test_a_test_file_under_src_fails() -> None:
    layout = tree("crates/merge/src/engine/tree_tests.rs", "crates/node/src/tests.rs")
    assert layout.check() == [
        "crates/merge/src/engine/tree_tests.rs: a test file under src/",
        "crates/node/src/tests.rs: a test file under src/",
    ]


def test_underscores_hyphens_and_tool_names_fail() -> None:
    layout = tree(
        "crates/merge/tests/hegel_convergence.rs",
        "crates/merge/tests/text/late_insert.rs",
        "crates/storage/tests/proptest/key.rs",
        "packages/embedded/tests/storage/hegel.ts",
        "packages/embedded/tests/unit/query-cursor2.ts",
    )
    broken = [line.split(":")[0] for line in layout.check()]
    assert broken == [
        "crates/merge/tests/hegel_convergence.rs",
        "crates/merge/tests/text/late_insert.rs",
        "crates/storage/tests/proptest/key.rs",
        "packages/embedded/tests/storage/hegel.ts",
        "packages/embedded/tests/unit/query-cursor2.ts",
    ]


def test_a_pending_path_that_was_fixed_must_leave_the_list() -> None:
    layout = Layout(
        ("packages/embedded/tests/unit/cursor.ts",),
        pending=frozenset({"packages/embedded/tests/unit/query-cursor.ts"}),
    )
    [line] = layout.check()
    assert line.startswith("packages/embedded/tests/unit/query-cursor.ts: listed as pending")
