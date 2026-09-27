import os
from typing import TYPE_CHECKING

from contender import Contender
from repo import Repo

from tool.commands.validate import Validate
from tool.core.output import Output
from tool.core.report import Report
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

    import pytest


def test_a_lane_is_done_only_once_rustfmt_and_clippy_pass(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert {"fmt", "clippy"} <= validate.changed().keys()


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


def test_mutants_in_a_lanes_definition_of_done_starts_after_every_other_step(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    needs: dict[str, tuple[str, ...]] = {}

    def run(
        _report: Report,
        _bodies: object,
        _shell: Shell,
        graph: dict[str, tuple[str, ...]] | None = None,
        *_: object,
        **__: object,
    ) -> None:
        needs.update(graph or {})

    monkeypatch.setattr(Report, "run", run)
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())
    validate.run("t", changed=True, no_cache=True, out=tmp_path)

    assert set(needs.get("mutants", ())) == set(Validate.CHANGED) - {"mutants"}


def test_a_step_waits_while_a_mutants_pass_rewrites_the_tree(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    env = {name: value for name, value in os.environ.items() if name != Tree.HELD}
    ran: list[str] = []

    def probe(shell: Shell) -> None:
        ran.append(shell.env[Tree.HELD])

    monkeypatch.setattr(Validate, "full", lambda _: {"probe": probe})
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, env, output=Output()), Output())
    mutants = Contender(env, "mutate", tmp_path / "mutate.jsonl").held()

    def body() -> None:
        validate.run("t", only=["probe"], no_deploy=True, no_cache=True, out=tmp_path / "t")

    thread = Contender.thread(body)
    log = tmp_path / "t/probe.txt"
    Contender.until(lambda: log.exists() and "waits" in log.read_text(), thread)
    assert ran == []
    mutants.release()
    Contender.joined(thread)
    assert ran == [f"read:{Tree.open(Workspace(tmp_path)).path}"]
