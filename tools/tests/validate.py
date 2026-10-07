import json
import os
from pathlib import Path
import re
from typing import TYPE_CHECKING

from contender import Contender
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
import pytest
from recorder import NAME, Recorder
from repo import Repo

from tool.commands.test import Test as Lanes
from tool.commands.validate import Step, Validate
from tool.core.error import FailureError
from tool.core.outcome import Outcome
from tool.core.output import Output
from tool.core.report import Report
from tool.core.scoring import Scoring
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace
from tool.mutation.coverage import Coverage
from tool.mutation.typescript import Typescript
from tool.suite.vitest import Vitest

if TYPE_CHECKING:
    from collections.abc import Callable

    from tool.mutation.scope import Scope


def test_a_lane_is_done_only_once_rustfmt_and_clippy_pass(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert {"fmt", "clippy"} <= validate.changed().keys()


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

    assert "dead" in validate.changed((), [*others, added])


def test_a_rust_only_change_runs_no_dead_code_gate(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert "dead" not in validate.changed((), ["crates/merge/src/a.rs"])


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


def _planned(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    *changed: str,
) -> dict[str, tuple[str, ...]]:
    """Return the steps `validate --changed` plans for a change writing `changed`, with needs."""
    repo = Repo(tmp_path)
    for path in changed:
        (repo.root / path).parent.mkdir(parents=True, exist_ok=True)
        (repo.root / path).write_text("export {};\n")
    planned: dict[str, tuple[str, ...]] = {}

    def run(
        _report: Report,
        bodies: dict[str, object],
        _shell: Shell,
        graph: dict[str, tuple[str, ...]] | None = None,
        *_: object,
        **__: object,
    ) -> None:
        planned.update({step: tuple((graph or {}).get(step, ())) for step in bodies})

    monkeypatch.setattr(Report, "run", run)
    shell = Shell(repo.root, repo.env, output=Output())
    Validate(Workspace(repo.root), shell, Output()).run(
        "t",
        changed=True,
        no_cache=True,
        out=tmp_path / "report",
    )
    return planned


def test_mutants_in_a_lanes_definition_of_done_starts_after_every_other_step(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    planned = _planned(tmp_path, monkeypatch, "packages/embedded/src/runtime/client.ts")

    assert set(planned["mutants"]) == set(planned) - {"mutants"}


def test_a_runtime_change_runs_the_runtime_lane_on_the_native_build(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    planned = _planned(tmp_path, monkeypatch, "packages/embedded/src/runtime/client.ts")

    assert {"runtime", "unit"} <= planned.keys()
    assert planned["runtime"] == ("native",)
    assert "native" in planned


def test_a_rust_only_change_runs_no_typescript_lane(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    planned = _planned(tmp_path, monkeypatch, "crates/merge/src/a.rs", "crates/merge/tests/a.rs")

    assert not planned.keys() & {*Validate.LANES, "native", "wasm"}


def test_an_expo_demo_change_bundles_the_expo_demo(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    planned = _planned(tmp_path, monkeypatch, "demos/expo/metro.config.ts")

    assert planned["expo-export"] == ("generate", "dist")


def test_a_rust_only_change_bundles_no_expo_demo(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    assert "expo-export" not in _planned(tmp_path, monkeypatch, "crates/merge/src/a.rs")


def test_a_test_file_change_runs_its_own_lane(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    planned = _planned(tmp_path, monkeypatch, "packages/embedded/tests/server/push.ts")

    assert planned.keys() & set(Validate.LANES) == {"server"}


def test_a_hosted_lane_never_runs_in_a_lanes_definition_of_done(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    planned = _planned(
        tmp_path,
        monkeypatch,
        "packages/embedded/tests/remote/sync.ts",
        "packages/embedded/tests/browser/store.ts",
        "packages/embedded/src/lib/time.ts",
    )

    assert not planned.keys() & {"remote", "deploy", *Validate.BROWSER}


def test_validate_waits_while_a_mutants_pass_rewrites_the_tree(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    env = {name: value for name, value in os.environ.items() if name != Tree.HELD}
    ran: list[str] = []

    def probe(shell: Shell) -> None:
        ran.append(shell.env[Tree.HELD])

    monkeypatch.setattr(Validate, "full", lambda _: {"install": probe})
    log = tmp_path / "validate.txt"
    log.write_text("")
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, env, log), Output())
    mutants = Contender(env, "mutate", tmp_path / "mutate.jsonl").held()

    def body() -> None:
        validate.run("t", only=[Step.INSTALL], no_deploy=True, no_cache=True, out=tmp_path / "t")

    thread = Contender.thread(body)
    Contender.until(lambda: "waits" in log.read_text(), thread)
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


def test_the_cost_lane_never_runs_in_a_lanes_definition_of_done(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    planned = _planned(tmp_path, monkeypatch, "packages/embedded/src/component/merge/order.ts")

    assert "server" in planned
    assert "cost" not in planned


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

    assert "py" in validate.changed((), [*others, tool])
    assert "py" not in validate.changed((), others)


def test_validate_scores_the_typescript_change_and_then_only_its_survivors(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    repo = Repo(tmp_path)
    (repo.root / ".gitignore").write_text("target/\n")
    source = "packages/embedded/src/lib/a.ts"
    test = "packages/embedded/tests/unit/a.ts"
    for path in (source, test):
        (repo.root / path).parent.mkdir(parents=True, exist_ok=True)
        (repo.root / path).write_text("export const a = 1 < 2;\n")
    asked: list[tuple[tuple[str, ...], tuple[str, ...] | None]] = []

    def score(
        _: Typescript,
        scope: Scope,
        _jobs: int | None = None,
        *,
        missed: tuple[str, ...] | None = None,
    ) -> Scoring:
        asked.append((scope.paths, missed))
        return Scoring(("kept", "lost"), ("lost",))

    monkeypatch.setattr(Typescript, "score", score)
    validate = Validate(Workspace(repo.root), Shell(repo.root, repo.env, output=Output()), Output())
    with pytest.raises(FailureError):
        validate.mutants()
    (repo.root / test).write_text("export const a = 2 < 1;\n")
    with pytest.raises(FailureError):
        validate.mutants()
    (repo.root / source).write_text("export const a = 1 <= 2;\n")
    with pytest.raises(FailureError):
        validate.mutants()

    assert asked == [((source,), None), ((source,), ("lost",)), ((source,), None)]


def _bodies(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    *changed: str,
) -> tuple[dict[str, Callable[[Shell], object]], Shell]:
    """Return the step bodies `validate --changed` runs for a change writing `changed`."""
    repo = Repo(tmp_path)
    for path in changed:
        (repo.root / path).parent.mkdir(parents=True, exist_ok=True)
        (repo.root / path).write_text("export const a = 1;\n")
    bodies: dict[str, Callable[[Shell], object]] = {}

    def run(
        _report: Report,
        chosen: dict[str, Callable[[Shell], object]],
        *_: object,
        **__: object,
    ) -> None:
        bodies.update(chosen)

    monkeypatch.setattr(Report, "run", run)
    shell = Shell(repo.root, repo.env, output=Output())
    Validate(Workspace(repo.root), shell, Output()).run(
        "t",
        changed=True,
        no_cache=True,
        out=tmp_path / "r",
    )
    return bodies, shell


def test_a_node_lane_maps_coverage_for_the_mutants_step_when_it_scores_typescript(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    bodies, shell = _bodies(tmp_path, monkeypatch, "packages/embedded/src/lib/a.ts")
    seen: list[str | None] = []

    def lane(test: Lanes, _name: str, **_: object) -> Outcome:
        seen.append(test.shell.env.get(Coverage.ENV))
        (Path(test.shell.env[Coverage.ENV]) / "t.json").write_text(
            json.dumps({"test": "tests/unit/a.ts", "covered": {"src/lib/a.ts": [1]}}),
        )
        return Outcome()

    monkeypatch.setattr(Lanes, "lane", lane)
    monkeypatch.setattr(Coverage, "timed", staticmethod(lambda *_: {"tests/unit/a.ts": 2.0}))
    bodies["unit"](shell)
    workspace = Workspace(shell.cwd)
    key = Coverage.key(workspace, shell)
    assert seen == [str(workspace.scratch / Coverage.STORE / key / "unit")]

    def ran(*_: object, **__: object) -> None:
        pytest.fail("the mutants step ran a lane the lane step had mapped")

    monkeypatch.setattr(Vitest, "run", ran)
    mapped = Coverage.open(workspace, shell, ["unit"])
    assert mapped.lines == {"src/lib/a.ts": {1: ("tests/unit/a.ts",)}}
    assert mapped.durations == {"tests/unit/a.ts": 2.0}


def test_a_change_no_typescript_mutant_scores_runs_its_lanes_without_coverage(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    bodies, shell = _bodies(tmp_path, monkeypatch, "packages/embedded/tests/unit/a.ts")
    seen: list[str | None] = []

    def lane(test: Lanes, _name: str, **_: object) -> Outcome:
        seen.append(test.shell.env.get(Coverage.ENV))
        return Outcome()

    monkeypatch.setattr(Lanes, "lane", lane)
    bodies["unit"](shell)
    assert seen == [None]
