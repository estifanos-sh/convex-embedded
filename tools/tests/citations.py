from tool.core.citations import Citations

RUST = "crates/storage/tests/durability/power.rs"
VITEST = "packages/embedded/tests/runtime/client.ts"
TREE = {
    RUST: "#[test]\nfn every_cut_reopens() {}\n",
    VITEST: 'it("close rejects with the failure that kept the runtime\n  from closing", run);\n',
}


def page(text: str) -> Citations:
    return Citations({**TREE, "docs/content/features/guarantees/+page.md": text})


def test_a_page_citing_tests_that_exist_passes() -> None:
    cited = page(
        f"`{RUST}::every_cut_reopens`, again as `power.rs` and `durability/power.rs`;\n"
        '`tests/runtime/client.ts` "close rejects with the failure that kept the\n'
        'runtime from closing", "close rejects ... closing"; an app\'s `convex/schema.ts`.',
    )
    assert cited.check() == []


def test_a_missing_file_function_or_title_fails() -> None:
    cited = page(
        "`tests/storage/inventory.ts`; "
        f"`{RUST}::a_removed_law`; "
        '`tests/runtime/client.ts` "close resolves" and "close rejects ... closing"',
    )
    assert [line.split(": ", 1)[1] for line in cited.check()] == [
        "`tests/storage/inventory.ts` names no tracked file",
        f"`{RUST}::a_removed_law` names no test function there",
        f'`{VITEST}` has no test "close resolves"',
    ]


def test_a_lone_function_continues_the_last_cited_file() -> None:
    cited = page(f"`{RUST}::every_cut_reopens`, `::gone`")
    assert [line.split(": ", 1)[1] for line in cited.check()] == [
        f"`{RUST}::gone` names no test function there",
    ]


def test_pages_outside_the_docs_are_not_read() -> None:
    cited = Citations({**TREE, "notes/draft.md": "`tests/storage/inventory.ts`"})
    assert cited.check() == []


def test_a_link_names_a_tracked_file_directory_or_docs_page() -> None:
    cited = page(
        "[ok](../../../../packages/embedded/tests/runtime) [page](/features/guarantees#limits) "
        "[gone](../../../../packages/embedded/tests/removed.ts) [web](https://convex.dev)",
    )
    assert [line.split(": ", 1)[1] for line in cited.check()] == [
        "link `../../../../packages/embedded/tests/removed.ts` names no tracked file or directory",
    ]


def test_a_sample_must_appear_verbatim_in_its_file() -> None:
    sample = "<!-- sample: {path} -->\n\n```rs\n{code}\n```\n"
    cited = page(
        sample.format(path=RUST, code="fn every_cut_reopens() {}")
        + sample.format(path=RUST, code="fn every_cut_reopens() { edited }"),
    )
    assert [line.split(": ", 1)[1] for line in cited.check()] == [
        f"a sample is not verbatim in `{RUST}`",
    ]
