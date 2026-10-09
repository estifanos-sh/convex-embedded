import os
from pathlib import Path

from contender import Contender
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
import pytest
from repo import Repo

from tool.commands.validate import Step, Validate
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace


def test_a_rust_change_runs_rustfmt_and_clippy(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert {"fmt", "clippy"} <= validate.landing(["crates/merge/src/a.rs"]).keys()


@given(
    root=st.sampled_from(("packages/embedded/src", "packages/embedded/tests/unit", "demos/app")),
    words=st.lists(st.from_regex(r"[a-z]{1,8}", fullmatch=True), min_size=1, max_size=3),
    others=st.lists(st.sampled_from(("crates/merge/src/a.rs", "docs/content/a.md", "README.md"))),
)
@settings(
    max_examples=30,
    derandomize=True,
    database=None,
    deadline=None,
    suppress_health_check=[HealthCheck.function_scoped_fixture],
)
def test_a_change_adding_a_typescript_file_runs_the_dead_code_gate(
    tmp_path: Path,
    root: str,
    words: list[str],
    others: list[str],
) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())
    added = "/".join((root, *words)) + ".ts"

    assert "dead" in validate.landing([*others, added])


def test_a_rust_only_change_runs_no_dead_code_gate(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert "dead" not in validate.landing(["crates/merge/src/a.rs"])


def test_a_rust_test_change_rekeys_rustfmt(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    test = repo.root / "crates/storage/tests/store.rs"
    test.parent.mkdir(parents=True)
    test.write_text("#[test] fn t() {}")
    validate = Validate(Workspace(repo.root), Shell(repo.root, repo.env, output=Output()), Output())

    before = validate.key("fmt")
    test.write_text("#[test]   fn t() {}")
    assert validate.key("fmt") != before


def test_a_rust_test_change_rekeys_the_shape_step(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    test = repo.root / "crates/storage/tests/store.rs"
    test.parent.mkdir(parents=True)
    test.write_text("#[test] fn t() {}")
    validate = Validate(Workspace(repo.root), Shell(repo.root, repo.env, output=Output()), Output())

    before = validate.key("shape")
    (repo.root / "crates/storage/tests/store_tests.rs").write_text("#[test] fn u() {}")
    assert validate.key("shape") != before


def test_validate_waits_while_a_mutants_pass_rewrites_the_tree(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    env = {name: value for name, value in os.environ.items() if name != Tree.HELD}
    ran: list[str] = []

    def probe(shell: Shell) -> None:
        ran.append(shell.env[Tree.HELD])

    monkeypatch.setattr(Validate, "gates", lambda _: {"contract": probe})
    log = tmp_path / "validate.txt"
    log.write_text("")
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, env, log), Output())
    mutants = Contender(env, "mutate", tmp_path / "mutate.jsonl").held()

    def body() -> None:
        validate.run("t", only=[Step.CONTRACT], no_cache=True, out=tmp_path / "t")

    thread = Contender.thread(body)
    Contender.until(lambda: "waits" in log.read_text(), thread)
    assert ran == []
    mutants.release()
    Contender.joined(thread)
    assert ran == [f"read:{Tree.open(Workspace(tmp_path)).path}"]


@given(
    tool=st.from_regex(r"tools/(src/tool|tests)/[a-z]{1,8}\.py", fullmatch=True),
    others=st.lists(st.sampled_from(("crates/merge/src/a.rs", "AGENTS.md")), max_size=2),
)
@settings(max_examples=20, derandomize=True, database=None, deadline=None)
def test_a_change_to_the_tool_runs_the_python_gate(
    tmp_path_factory: pytest.TempPathFactory,
    tool: str,
    others: list[str],
) -> None:
    tmp_path = tmp_path_factory.mktemp("tool")
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert "py" in validate.landing([*others, tool])
    assert "py" not in validate.landing(others)
