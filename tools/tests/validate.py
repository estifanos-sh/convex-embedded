import os
import re
from typing import TYPE_CHECKING

from contender import Contender
import pytest
from recorder import NAME, Recorder
from repo import Repo

from tool.commands.validate import Validate
from tool.core.error import FailureError
from tool.core.output import Output
from tool.core.report import Report
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path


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


def _lane(tmp_path: Path) -> tuple[Repo, dict[str, str]]:
    """Return a checkout whose change touches a merge source and its test, and a quiet budget."""
    repo = Repo(tmp_path)
    (repo.root / ".gitignore").write_text("target/\n")
    for path in ("crates/merge/src/a.rs", "crates/merge/tests/merge.rs"):
        (repo.root / path).parent.mkdir(parents=True, exist_ok=True)
        (repo.root / path).write_text("fn a() {}\n")
    env = {
        **repo.env,
        "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget"),
        "CONVEX_EMBEDDED_BUDGET_SLOTS": "6",
        "CONVEX_EMBEDDED_BUDGET_CORES": "3",
    }
    for name in ("CONVEX_EMBEDDED_BUDGET_LEASE", "MAKEFLAGS", Tree.HELD):
        env.pop(name, None)
    return repo, env


def _mutants(repo: Repo, shell: Recorder) -> Recorder:
    Validate(Workspace(repo.root), shell, Output()).mutants()
    return shell


def test_validate_rescores_only_the_survivors_after_a_test_only_change(tmp_path: Path) -> None:
    repo, env = _lane(tmp_path)
    with pytest.raises(FailureError):
        _mutants(repo, Recorder(repo.root, env, statuses=[2, 2, 2], listed=6))

    (repo.root / "crates/merge/tests/merge.rs").write_text("fn a() { assert!(true); }\n")
    again = _mutants(repo, Recorder(repo.root, env, statuses=[0], listed=6))

    assert [Recorder.examined(args) for args, _ in again.calls] == [[f"^{re.escape(NAME)}$"]]


def test_validate_scores_the_whole_change_after_a_source_change(tmp_path: Path) -> None:
    repo, env = _lane(tmp_path)
    with pytest.raises(FailureError):
        _mutants(repo, Recorder(repo.root, env, statuses=[2, 2, 2], listed=6))

    (repo.root / "crates/merge/tests/merge.rs").write_text("fn a() { assert!(true); }\n")
    (repo.root / "crates/merge/src/a.rs").write_text("fn a() { b(); }\n")
    again = _mutants(repo, Recorder(repo.root, env, statuses=[0], listed=6))

    assert [Recorder.examined(args) for args, _ in again.calls] == [[]]


def test_a_test_change_rekeys_the_mutants_step(tmp_path: Path) -> None:
    repo, env = _lane(tmp_path)
    validate = Validate(Workspace(repo.root), Shell(repo.root, env, output=Output()), Output())

    before = validate.key("mutants")
    assert before is not None
    (repo.root / "crates/merge/tests/merge.rs").write_text("fn b() {}\n")
    assert validate.key("mutants") != before
