import contextlib
from dataclasses import dataclass
import json
import os
import threading
from typing import TYPE_CHECKING, override

from hypothesis import given, settings
from hypothesis import strategies as st
import pytest
from recorder import Recorder
from repo import Repo

from tool.commands.land import Land
from tool.commands.validate import Validate
from tool.core.budget import LEASE
from tool.core.copies import Copies
from tool.core.deployments import LEASED, Deployments
from tool.core.dist import HELD
from tool.core.error import FailureError, RefusalError, ToolError
from tool.core.output import Output
from tool.core.report import Report
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.report import Body
    from tool.core.shell import Arg, Env

# What a landing never runs: `tool main` runs these against main's head.
SLOW = {"deploy", "remote", "demo", "browser", "webkit", "cost", "smoke", "expo-export"}

# A wait on another thread; only a hang guard.
TOGETHER = 120.0


def _landing(tmp_path: Path, *paths: str) -> set[str]:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())
    return set(validate.landing(list(paths)))


@given(
    nested=st.booleans(),
    hosted=st.sampled_from([None, "local"]),
)
@settings(max_examples=20, deadline=None)
def test_a_deploy_wipes_both_deployments_first_and_only_under_the_lease(
    tmp_path_factory: pytest.TempPathFactory,
    nested: bool,  # noqa: FBT001
    hosted: str | None,
) -> None:
    tmp_path = tmp_path_factory.mktemp("landwipe")
    env = {**os.environ, "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget")}
    for name in (LEASED, LEASE, "MAKEFLAGS", HELD, Tree.HELD, "CONVEX_EMBEDDED_HOSTED"):
        env.pop(name, None)
    if hosted:
        env["CONVEX_EMBEDDED_HOSTED"] = hosted
    shell = Recorder(tmp_path, env, statuses=[0] * 8)
    deployments = Deployments.open(env)
    validate = Validate(Workspace(tmp_path), shell, Output())
    deploy = validate.closure({"deploy"})["deploy"]

    # The step takes the lease itself, or runs inside the landing's; a run against a private local
    # backend takes none, so its deploy must refuse before touching either deployment.
    with deployments.hold(shell, "land") if nested else contextlib.nullcontext(shell) as held:
        if hosted == "local":
            with pytest.raises(RefusalError, match="lease"):
                deploy(held)
            assert shell.calls == []
            return
        deploy(held)

    commands = [" ".join(args[1:]) for args, _ in shell.calls]
    wipes = [at for at, command in enumerate(commands) if "import --replace-all" in command]
    deploys = [at for at, command in enumerate(commands) if "dev --once" in command]
    assert deploys
    assert len(wipes) == len(deploys) * len(Deployments.COMPONENTS)
    assert max(wipes) < min(deploys)
    assert all(called[LEASED] == str(deployments.path) for _, called in shell.calls)


def test_a_graph_demo_step_never_wipes_the_deployment_its_hosted_neighbours_test_against(
    tmp_path: Path,
) -> None:
    env = {**os.environ, "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget")}
    for name in (LEASED, LEASE, "MAKEFLAGS", HELD, Tree.HELD, "CONVEX_EMBEDDED_HOSTED"):
        env.pop(name, None)
    shell = Recorder(tmp_path, env, statuses=[0] * 8)
    validate = Validate(Workspace(tmp_path), shell, Output())
    steps = validate.closure({"demo"})
    assert "demo" in steps
    assert "deploy" in Validate.NEEDS["demo"]

    # The browser and webkit steps need only what demo needs, so they run beside it: a wipe there
    # deletes the rows their hosted tests are reading. The deploy step demo waits on wipes first.
    with Deployments.open(env).hold(shell, "land") as leased:
        steps["demo"](leased)

    commands = [" ".join(args[1:]) for args, _ in shell.calls]
    assert not [command for command in commands if "import --replace-all" in command]


def test_a_python_only_landing_runs_the_python_gate_alone(tmp_path: Path) -> None:
    assert _landing(tmp_path, "tools/src/tool/commands/land.py") == {"py", "shape", "dead"}


def test_a_demo_only_landing_runs_the_demo_unit_lane_and_nothing_hosted(tmp_path: Path) -> None:
    steps = _landing(tmp_path, "demos/browser/vite/src/app.tsx")

    assert "demo-unit" in steps
    assert not steps & {*SLOW, "wasm", "unit", "affected", "py"}


def test_the_demo_step_bundles_after_the_dist_and_wasm_builds(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())
    steps = list(validate.closure({"demo"}))

    assert {"dist", "wasm", "deploy"} <= set(steps)
    assert steps.index("wasm") < steps.index("demo")
    assert steps.index("dist") < steps.index("demo")


def test_a_crate_source_landing_runs_its_rust_tests_and_no_size_step(tmp_path: Path) -> None:
    steps = _landing(tmp_path, "crates/testkit/src/heap.rs")

    assert {"contract", "fmt", "clippy", "affected"} <= steps
    assert not steps & {*Validate.LANES, *Validate.BROWSER, "deploy", "mutants", "size", "wasm"}


@given(
    paths=st.lists(
        st.sampled_from(
            (
                "packages/embedded/src/component/pull.ts",
                "packages/embedded/src/runtime/client.ts",
                "packages/embedded/src/storage/store.ts",
                "packages/embedded/src/metro.ts",
                "packages/embedded/tests/browser/durability.ts",
                "packages/embedded/tests/remote/remote.ts",
                "packages/embedded/tests/server/plateau.ts",
                "packages/embedded/tests/bench/linear.ts",
                "packages/embedded/package.json",
                "crates/merge/src/engine.rs",
                "crates/storage/src/store/core.rs",
                "crates/binding/src/store.rs",
                "demos/app/convex/documents.ts",
                "demos/expo/app/index.tsx",
                "tools/src/tool/cli.py",
                "docs/content/a.md",
                "pnpm-lock.yaml",
            ),
        ),
        min_size=1,
        max_size=5,
    ),
)
@settings(max_examples=60, derandomize=True, database=None, deadline=None)
def test_a_landing_runs_only_fast_steps_whatever_it_touches(
    tmp_path_factory: pytest.TempPathFactory,
    paths: list[str],
) -> None:
    steps = _landing(tmp_path_factory.mktemp("fast"), *paths)

    assert not steps & SLOW
    assert ("wasm" in steps) == ("surface" in steps)


def test_a_runtime_landing_runs_the_node_lanes_it_can_break(tmp_path: Path) -> None:
    steps = _landing(tmp_path, "packages/embedded/src/runtime/client.ts")

    assert {"runtime", "unit", "native"} <= steps


def test_lanes_whose_stacks_resolve_land_as_one_batch_and_one_conflicting_with_main_is_passed(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
    repo, land = _landable(tmp_path, "exit 0\n")
    lines = [f"line {at}" for at in range(9)]
    (repo.root / "shared").write_text("\n".join(lines) + "\n")
    repo.jj("commit", "--quiet", "-m", "shared")
    repo.jj("bookmark", "set", "main", "-r", "@-")
    # Every lane edits the one shared file; `z` and `d` edit the same line of it.
    for lane, line in (("x", 8), ("y", 4), ("z", 0), ("d", 0), ("e", 2)):
        repo.lane(lane, "main")
        edited = list(lines)
        edited[line] = f"{lane} writes line {line}"
        (tmp_path / lane / "shared").write_text("\n".join(edited) + "\n")
        repo.jj("bookmark", "set", f"rift/{lane}", "-r", f"{lane}@", cwd=tmp_path / lane)

    with pytest.raises(FailureError, match="landing d failed: d refused, needs a rebase onto main"):
        land.run(["a", "x", "y", "z", "d", "e"])

    calls = (tmp_path / "calls").read_text().splitlines()
    assert "validate land-a-x-y-z --landing main" in calls
    assert "validate land-e --landing main" in calls
    landed = set(repo.described("::main"))
    assert {"a", "x", "y", "z", "e"} <= landed
    assert "d" not in landed


class Failing(Land):
    """A landing whose validation fails every batch holding lane `z`."""

    def validate(self, batch: list[str], *, full: bool) -> list[str]:
        if "z" in batch:
            raise FailureError(what=f"landing {' '.join(batch)}", detail="validation failed")
        return super().validate(batch, full=full)


def test_a_batch_that_fails_validation_is_reported_and_the_lanes_after_it_land(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
    repo, land = _landable(tmp_path, "exit 0\n")
    land = Failing(land.workspace, land.shell, land.output)
    lines = [f"line {at}" for at in range(9)]
    (repo.root / "shared").write_text("\n".join(lines) + "\n")
    (repo.root / "tools/gate").write_text("exit 0\n")
    repo.jj("commit", "--quiet", "-m", "shared")
    repo.jj("bookmark", "set", "main", "-r", "@-")
    # `z` and `d` edit the same line, so `d` starts a batch of its own after `z`'s.
    for lane, line in (("x", 8), ("z", 0), ("d", 0), ("e", 2)):
        repo.lane(lane, "main")
        edited = list(lines)
        edited[line] = f"{lane} writes line {line}"
        (tmp_path / lane / "shared").write_text("\n".join(edited) + "\n")
        repo.jj("bookmark", "set", f"rift/{lane}", "-r", f"{lane}@", cwd=tmp_path / lane)

    with pytest.raises(FailureError) as raised:
        land.run(["a", "x", "z", "d", "e"])

    assert (
        "landing a x z failed: a failed validation; x failed validation; z failed validation"
        in str(
            raised.value,
        )
    )
    landed = set(repo.described("::main"))
    assert {"d", "e"} <= landed
    assert not {"a", "x", "z"} & landed


# The landing's `uv run tool ...` runs the stacked checkout's own `tools/tool`: it generates
# nothing, plans the `py` gate, and runs that gate as `tools/gate`, which a lane can change.
# `FAIL_GENERATE` fails generation, and `FOREIGN` names a lane workspace whose agent starts
# a new change while the validation runs.
TOOL = """\
echo "$*" >> "$CALLS"
case "$1" in
generate) [ -z "$FAIL_GENERATE" ] ;;
validate)
  case "$*" in
  *--plan*) echo '{"steps": ["py"]}' ;;
  *)
    if [ -n "$FOREIGN" ]; then
      (cd "$FOREIGN" && JJ_OP_USERNAME=lane jj new --quiet -m later)
    fi
    if [ -n "$STRAND" ]; then
      # Another lane edits while the landing runs, and an operation rewrites what it and the
      # integration checkout stand on, leaving them stale.
      printf during > "$STRAND/during"
      if [ -n "$DELETE" ]; then rm "$STRAND/$DELETE"; fi
      cd "$STRAND"
      JJ_OP_USERNAME=lane jj --ignore-working-copy rebase --quiet -s "$STRANDED" -d 'root()'
      if [ -n "$STALE" ]; then
        JJ_OP_USERNAME=lane jj --ignore-working-copy describe --quiet -r default@ -m stale
      fi
      cd - > /dev/null
    fi
    sh tools/gate ;;
  esac ;;
esac
"""


def _landable(
    tmp_path: Path,
    gate: str,
    *,
    shared: bool = True,
    conflict: str | None = None,
    env: dict[str, str] | None = None,
) -> tuple[Repo, Land]:
    """Return a repo whose `main` gate fails, a lane `a` whose change writes `gate`, and a lane `b`.

    `a` holds `rift/a` and `base/a`; `shared` keeps its working copy on its work, so the stack
    copies it. `conflict` moves main past it: `both` writes the file `a` writes, `deleted`
    deletes the file `s` that `a` changes.
    """
    repo = Repo(tmp_path)
    repo.commit("base")
    # The landing lock lives in the checkout's `target/tool`, which the repository ignores.
    (repo.root / ".gitignore").write_text("target/\n")
    (repo.root / "tools").mkdir()
    (repo.root / "tools/tool").write_text(TOOL)
    (repo.root / "tools/gate").write_text("exit 1\n")
    (repo.root / "s").write_text("s")
    repo.jj("bookmark", "set", "main", "-r", "@")
    repo.jj("new", "--quiet", "main")
    repo.lane("a", "main")
    (tmp_path / "a/tools/gate").write_text(gate)
    if conflict == "deleted":
        (tmp_path / "a/s").write_text("a changes s")
    repo.jj("bookmark", "set", "rift/a", "-r", "a@", cwd=tmp_path / "a")
    repo.jj("bookmark", "set", "base/a", "-r", "main", cwd=tmp_path / "a")
    repo.jj("new", "--quiet", "a@" if shared else "main", cwd=tmp_path / "a")
    repo.lane("b", "main")
    repo.jj("bookmark", "set", "rift/b", "-r", "b@", cwd=tmp_path / "b")
    if conflict:
        repo.jj("new", "--quiet", "main", "-m", "main moves on")
        if conflict == "both":
            (repo.root / "a").write_text("main writes a")
        else:
            (repo.root / "s").unlink()
        repo.jj("bookmark", "set", "main", "-r", "@")
        repo.jj("new", "--quiet", "main")
    bin_ = tmp_path / "bin"
    bin_.mkdir()
    for name, script in (
        ("uv", 'shift 2\nexec sh tools/tool "$@"\n'),
        ("pnpm", '[ -z "$FAIL_INSTALL" ]\n'),
    ):
        (bin_ / name).write_text(f"#!/bin/sh\n{script}")
        (bin_ / name).chmod(0o755)
    repo.env = {
        **repo.env,
        "PATH": f"{bin_}:{repo.env['PATH']}",
        "CALLS": str(tmp_path / "calls"),
        **(env or {}),
    }
    return repo, Land(Workspace(repo.root), Shell(repo.root, repo.env, output=Output()), Output())


def _view(repo: Repo, beside: str = "none()") -> tuple[list[str], str, str]:
    """Return the repository's visible commits, bookmarks and working copies, `beside` aside."""
    commits = repo.jj("log", "-r", f"all() ~ ({beside})", "--no-graph", "-T", 'commit_id ++ "\\n"')
    copies = repo.jj(
        "log",
        "-r",
        f"working_copies() ~ ({beside})",
        "--no-graph",
        "-T",
        'working_copies ++ " " ++ commit_id ++ "\\n"',
    )
    return sorted(commits.split()), repo.jj("bookmark", "list"), copies


class Interrupted(Land):
    """A landing stopped by the person running it while it validates."""

    def validate(self, *_: object, **__: object) -> list[str]:
        raise KeyboardInterrupt


FAILURES = ("validate", "generate", "install", "interrupt", "both", "deleted")


@settings(max_examples=12, deadline=None, derandomize=True, database=None)
@given(
    failure=st.sampled_from(FAILURES),
    shared=st.booleans(),
    foreign=st.booleans(),
)
def test_a_failed_landing_leaves_the_repository_as_it_started(
    tmp_path_factory: pytest.TempPathFactory,
    failure: str,
    shared: bool,  # noqa: FBT001
    foreign: bool,  # noqa: FBT001
) -> None:
    tmp_path = tmp_path_factory.mktemp("land")
    foreign = foreign and failure == "validate"
    env = {
        "generate": {"FAIL_GENERATE": "1"},
        "install": {"FAIL_INSTALL": "1"},
        "validate": {"FOREIGN": str(tmp_path / "b")} if foreign else {},
    }.get(failure, {})
    conflict = failure if failure in {"both", "deleted"} else None
    repo, land = _landable(tmp_path, "exit 1\n", shared=shared, conflict=conflict, env=env)
    if failure == "interrupt":
        land = Interrupted(land.workspace, land.shell, land.output)
    beside = "b@ | rift/b" if foreign else "none()"
    before = _view(repo, beside)

    with pytest.raises((ToolError, KeyboardInterrupt)) as raised:
        land.run(["a"])

    assert _view(repo, beside) == before
    assert repo.field("@-", "commit_id") == repo.field("main", "commit_id")
    assert not repo.jj("diff", "--name-only", "-r", "@").strip()
    if foreign:
        assert repo.described("b@") == ["later"]
    if conflict == "both":
        assert "a conflicts with main by hand in a (2-sided conflict)" in str(raised.value)
    if conflict == "deleted":
        assert "s (deleted on one side, changed on the other)" in str(raised.value)
        assert "jj rebase -b rift/a -d main" in str(raised.value)


def test_a_landing_refuses_a_working_copy_holding_changes_and_names_them(
    tmp_path: Path,
) -> None:
    repo, land = _landable(tmp_path, "exit 0\n")
    (repo.root / "loose").write_text("loose")
    before = _view(repo)

    with pytest.raises(RefusalError, match="holds changes to loose"):
        land.run(["a"])

    assert _view(repo) == before


@settings(max_examples=4, deadline=None, derandomize=True, database=None)
@given(debris=st.sampled_from(["leftover", "stale"]))
def test_a_landing_starts_from_an_empty_change_on_main(
    tmp_path_factory: pytest.TempPathFactory,
    debris: str,
) -> None:
    tmp_path = tmp_path_factory.mktemp("start")
    repo, land = _landable(tmp_path, "exit 0\n")
    if debris == "leftover":
        repo.jj("new", "--quiet", "main", "-m", "leftover")
        repo.jj("new", "--quiet")
    else:
        repo.jj("abandon", "--quiet", "default@", cwd=tmp_path / "b")

    with pytest.MonkeyPatch.context() as patch:
        patch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
        land.run(["a"])

    assert repo.described("main") == ["a"]
    assert repo.parents("@") == ["a"]


def test_a_landed_lane_moves_main_and_leaves_no_bookmark_or_workspace(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
    repo, land = _landable(tmp_path, "exit 0\n")

    land.run(["a"])

    assert repo.described("main") == ["a"]
    assert repo.described("::visible_heads() ~ ::main ~ @ ~ ::b@") == []
    assert not repo.jj("bookmark", "list").strip().count("rift/a")
    assert "a" not in repo.jj("workspace", "list", "-T", 'name ++ "\\n"').split()
    assert not (tmp_path / "a").exists()


@settings(max_examples=8, deadline=None, derandomize=True, database=None)
@given(shared=st.booleans(), edit=st.sampled_from(["added", "changed", "unlanded"]))
def test_a_landing_keeps_a_lane_workspace_holding_work_main_lacks(
    tmp_path_factory: pytest.TempPathFactory,
    shared: bool,  # noqa: FBT001
    edit: str,
) -> None:
    tmp_path = tmp_path_factory.mktemp("dirty")
    repo, land = _landable(tmp_path, "exit 0\n", shared=shared)
    lane = tmp_path / "a"
    written = lane / ("s" if edit == "changed" else "notes")
    if edit == "unlanded":
        # Work the lane committed past what it landed: `@` stands on it, empty.
        repo.jj("new", "--quiet", "a@", "-m", "unlanded", cwd=lane)
        written.write_text("unlanded")
        repo.jj("new", "--quiet", cwd=lane)
    else:
        # The lane's agent writes after its last jj command, so no snapshot holds the edit yet.
        written.write_text("unrecorded")

    with pytest.MonkeyPatch.context() as patch:
        patch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
        land.run(["a"])

    assert repo.described("main") == ["a"]
    assert "a" in repo.jj("workspace", "list", "-T", 'name ++ "\\n"').split()
    assert written.read_text() == ("unlanded" if edit == "unlanded" else "unrecorded")
    if edit == "unlanded":
        # The original the stack copied stays under it too, beside the work it builds on.
        assert "unlanded" in repo.described("::a@ ~ ::main ~ empty()")
    else:
        recorded = repo.jj("diff", "--name-only", "-r", "a@", cwd=lane).split()
        assert written.name in recorded


@settings(max_examples=6, deadline=None, derandomize=True, database=None)
@given(edit=st.sampled_from(["added", "changed", "deleted"]), stale=st.booleans())
def test_a_landing_keeps_the_edits_of_a_lane_it_leaves_stale(
    tmp_path_factory: pytest.TempPathFactory,
    edit: str,
    stale: bool,  # noqa: FBT001
) -> None:
    tmp_path = tmp_path_factory.mktemp("strand")
    repo, land = _landable(tmp_path, "exit 0\n")
    # Lane `c` stands on a commit of its own; its agent writes before the landing and while it
    # runs, recording neither, and an operation during the landing rewrites that commit.
    stranded = repo.commit("stranded", "main")
    repo.jj("new", "--quiet", "main")
    repo.lane("c", stranded)
    lane = tmp_path / "c"
    # A deletion is made while the landing runs, after the lane's snapshot.
    before = lane / ("before" if edit == "added" else "c")
    if edit != "deleted":
        before.write_text("before")
    land = Land(
        land.workspace,
        Shell(
            repo.root,
            {
                **repo.env,
                "STRAND": str(lane),
                "STRANDED": stranded,
                **({"STALE": "1"} if stale else {}),
                **({"DELETE": "c"} if edit == "deleted" else {}),
            },
            output=Output(),
        ),
        Output(),
    )

    with pytest.MonkeyPatch.context() as patch:
        patch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
        land.run(["a"])

    assert repo.described("main") == ["a"]
    assert before.exists() == (edit != "deleted")
    if edit != "deleted":
        assert before.read_text() == "before"
    assert (lane / "during").read_text() == "during"
    recorded = repo.jj("diff", "--name-only", "-r", "c@", cwd=lane).split()
    held = repo.jj("file", "list", "-r", "c@", cwd=lane).split()
    assert (before.name in held) == (edit != "deleted")
    if edit != "deleted":
        assert before.name in recorded
    assert "during" in recorded
    assert "stale" not in repo.jj("status", cwd=lane).lower()


@settings(max_examples=8, deadline=None, derandomize=True, database=None)
@given(
    stands=st.sampled_from(["on", "above"]),
    added=st.lists(
        st.sampled_from(["late", "tests/late", "tests/fixture/late", "deep/er/late"]),
        min_size=1,
        max_size=3,
        unique=True,
    ),
)
def test_a_landing_never_deletes_or_reverts_a_path_the_lane_did_not_touch(
    tmp_path_factory: pytest.TempPathFactory,
    stands: str,
    added: list[str],
) -> None:
    tmp_path = tmp_path_factory.mktemp("untouched")
    repo, land = _landable(tmp_path, "exit 0\n", shared=stands == "above")
    lane = tmp_path / "a"
    if stands == "on":
        # The lane's working copy is its landed commit itself, so the landing rewrites it.
        repo.jj("edit", "--quiet", "rift/a", cwd=lane)
    # Main moves on after the lane's base, adding files the lane never saw.
    repo.jj("new", "--quiet", "main", "-m", "main adds files")
    for path in added:
        (repo.root / path).parent.mkdir(parents=True, exist_ok=True)
        (repo.root / path).write_text(path)
    repo.jj("bookmark", "set", "main", "-r", "@")
    repo.jj("new", "--quiet", "main")
    own = repo.jj("diff", "--name-only", "-r", "rift/a").split()

    with pytest.MonkeyPatch.context() as patch:
        patch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
        land.run(["a"])

    assert repo.described("main") == ["a"]
    held = repo.jj("file", "list", "-r", "main").split()
    assert all(path in held for path in added), held
    assert repo.jj("diff", "--name-only", "-r", "main").split() == own
    if lane.exists():
        touched = repo.jj("diff", "--name-only", "--from", "main", "--to", "a@", cwd=lane).split()
        assert not set(touched) & set(added), touched
        assert all((lane / path).read_text() == path for path in added)


class Intruding(Land):
    """A landing whose stacked tree moves a path its lanes never changed."""

    def paths(self, start: str, end: str) -> list[str]:
        return [*super().paths(start, end), "intruder"]


def test_a_landing_refuses_a_stack_that_touches_a_path_its_lanes_did_not(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
    repo, land = _landable(tmp_path, "exit 0\n")
    main = repo.field("main", "commit_id")

    with pytest.raises(ToolError, match="intruder"):
        Intruding(land.workspace, land.shell, land.output).run(["a"])

    assert repo.field("main", "commit_id") == main


def test_a_landing_judges_a_lane_by_the_gate_the_lane_itself_changed(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
    repo, land = _landable(tmp_path, "exit 0\n")

    land.run(["a"])

    assert (tmp_path / "calls").read_text().splitlines() == [
        "generate",
        "validate --landing main --plan",
        "validate land-a --landing main",
    ]
    assert repo.described("main") == ["a"]


def test_a_landing_deletes_the_bookmarks_of_lanes_main_already_holds(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
    repo, land = _landable(tmp_path, "exit 0\n")
    repo.jj("bookmark", "set", "rift/old", "-r", "main")
    repo.jj("bookmark", "set", "base/old", "-r", "main-")

    land.run(["a"])

    bookmarks = repo.jj("bookmark", "list")
    assert "rift/old" not in bookmarks
    assert "base/old" not in bookmarks
    assert "rift/b" in bookmarks


def test_a_lane_that_leaves_main_s_failing_gate_alone_does_not_land(tmp_path: Path) -> None:
    repo, land = _landable(tmp_path, "exit 1  # still failing\n")

    with pytest.raises(FailureError, match="landing a"):
        land.run(["a"])

    assert repo.described("main") == ["base"]


def test_a_landing_plan_names_its_steps_and_no_hosted_one(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    repo = Repo(tmp_path)
    repo.commit("base")
    repo.jj("bookmark", "set", "main", "-r", "@")
    repo.jj("new", "--quiet", "main")
    demo = repo.root / "demos/browser/vite/src/app.tsx"
    demo.parent.mkdir(parents=True)
    demo.write_text("")
    shell = Shell(repo.root, repo.env, output=Output())

    Validate(Workspace(repo.root), shell, Output()).run(landing="main", plan=True)

    plan = json.loads(capsys.readouterr().out)
    assert "demo-unit" in plan["steps"]
    assert not set(plan["steps"]) & SLOW


@st.composite
def _graphs(draw: st.DrawFn) -> tuple[list[str], dict[str, tuple[str, ...]], str]:
    """Draw a validate graph of `quick` and `slow` steps, each needing earlier ones, and one `fail`.

    A slow step ends only when the run cancels it, so the failing step needs nothing behind one.
    """
    count = draw(st.integers(2, 6))
    failing = draw(st.integers(0, count - 1))
    names: list[str] = []
    needs: dict[str, tuple[str, ...]] = {}
    free: list[str] = []
    for at in range(count):
        kind = "fail" if at == failing else draw(st.sampled_from(["quick", "slow"]))
        name = f"{kind}{at}"
        among = free if kind == "fail" else names
        wanted = tuple(draw(st.sets(st.sampled_from(among), max_size=2))) if among else ()
        if kind == "quick" and all(need in free for need in wanted):
            free.append(name)
        names.append(name)
        needs[name] = wanted
    return names, needs, names[failing]


def _step(name: str, pids: Path) -> Body:
    """Return a step that fails, passes, or runs until the run cancels it, by its name."""

    def run(shell: Shell) -> None:
        if name.startswith("fail"):
            shell.run("sh", "-c", "exit 3")
        elif name.startswith("slow"):
            # It never ends on its own: only the run's cancel ends it, with what it started.
            shell.run("sh", "-c", f'sleep 3600 & echo $$ $! >> "{pids}"; wait')
        else:
            shell.run("true")

    return run


@given(drawn=_graphs())
@settings(max_examples=25, deadline=None)
def test_a_landing_validation_stops_at_its_first_failed_step(
    tmp_path_factory: pytest.TempPathFactory,
    drawn: tuple[list[str], dict[str, tuple[str, ...]], str],
) -> None:
    names, needs, failing = drawn
    tmp_path = tmp_path_factory.mktemp("stop")
    pids = tmp_path / "pids"

    report = Report.open("stop", tmp_path)
    report.run(
        {name: _step(name, pids) for name in names},
        Shell(tmp_path, output=Output()),
        needs,
        stop=True,
    )

    steps = {step.name: step for step in report.steps}
    assert set(steps) == set(names)
    assert steps[failing].state == "failed"
    assert not report.ok
    for name, step in steps.items():
        if name != failing:
            assert step.state == ("ok" if step.ok else "cancelled")
        if name.startswith("slow"):
            assert step.state == "cancelled"
    # Nothing behind the failure, or behind a step only the cancel ends, ever started.
    blocked = {failing, *(name for name in names if name.startswith("slow"))}
    for name in names:
        if blocked & set(needs[name]):
            assert steps[name].log is None
            blocked.add(name)
    # Every process a cancelled step started is gone, its children with it.
    for pid in map(int, pids.read_text().split() if pids.exists() else ()):
        with pytest.raises(ProcessLookupError):
            os.kill(pid, 0)


@given(
    landings=st.integers(2, 4),
    pauses=st.lists(st.integers(0, 3), min_size=4, max_size=4),
)
@settings(max_examples=10, deadline=None)
def test_a_second_landing_never_overlaps_the_first(
    tmp_path_factory: pytest.TempPathFactory,
    landings: int,
    pauses: list[int],
) -> None:
    tmp_path = tmp_path_factory.mktemp("landlock")
    env = {**os.environ, "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget")}
    for name in (LEASED, LEASE, "MAKEFLAGS", HELD, Tree.HELD):
        env.pop(name, None)
    inside: list[str] = []
    overlaps: list[list[str]] = []
    guard = threading.Lock()
    started = threading.Barrier(landings, timeout=TOGETHER)

    def land(number: int) -> None:
        # Each landing opens the lock file itself, as a separate `tool land` process would.
        landing = Land(Workspace(tmp_path), Shell(tmp_path, env, output=Output()), Output())
        started.wait()
        with landing.hold(f"lane{number}"):
            with guard:
                inside.append(f"lane{number}")
                if len(inside) > 1:
                    overlaps.append(list(inside))
            assert f"lane{number}" in landing.holder()
            # A pause lets a waiting landing try the lock while this one holds it.
            for _ in range(pauses[number]):
                threading.Event().wait(0.01)
            with guard:
                inside.remove(f"lane{number}")

    threads = [threading.Thread(target=land, args=(n,)) for n in range(landings)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(TOGETHER)

    assert not any(thread.is_alive() for thread in threads)
    assert overlaps == []
    assert inside == []


class Moved(Land):
    """A landing during whose validation something else moves main."""

    how = "advance"

    def validate(self, batch: list[str], *, full: bool) -> list[str]:
        steps = super().validate(batch, full=full)
        # Another process, not this landing: its operations are not the landing's to roll back.
        other = Shell(
            self.shell.cwd,
            {**self.shell.env, "JJ_OP_USERNAME": "other"},
            output=Output(),
        )
        if self.how == "advance":
            other.run("jj", "new", "--quiet", "--no-edit", "main", "-m", "landed elsewhere")
            other.run(
                "jj",
                "bookmark",
                "set",
                "--quiet",
                "main",
                "-r",
                'children(main) & description(substring:"landed elsewhere")',
            )
        else:
            other.run("jj", "describe", "--quiet", "main", "-m", "main rewritten")
        return steps


@settings(max_examples=2, deadline=None, derandomize=True, database=None)
@given(how=st.sampled_from(["advance", "rewrite"]))
def test_a_landing_refuses_to_move_a_main_that_moved_under_it(
    tmp_path_factory: pytest.TempPathFactory,
    how: str,
) -> None:
    tmp_path = tmp_path_factory.mktemp("cas")
    repo, land = _landable(tmp_path, "exit 0\n")
    moved = Moved(land.workspace, land.shell, land.output)
    moved.how = how

    with pytest.raises(RefusalError, match="main moved"):
        moved.run(["a"])

    expected = "landed elsewhere" if how == "advance" else "main rewritten"
    assert repo.described("main") == [expected]
    assert "a" not in repo.described("::main")


@dataclass(frozen=True, slots=True)
class Racing(Shell):
    """A shell under which a lane runs jj the moment the rollback has read the operation log."""

    lane: Path | None = None

    @override
    def read(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
    ) -> str:
        out = Shell.read(self, *args, cwd=cwd, env=env, check=check)
        listing = [str(arg) for arg in args]
        if self.lane is not None and listing[-5:-3] == ["op", "log"] and "-n" not in listing:
            Shell(self.lane, {**self.env, "JJ_OP_USERNAME": "lane"}).run(
                "jj",
                "new",
                "--quiet",
                "-m",
                "raced",
            )
        return out


def test_a_rollback_keeps_a_lane_s_operation_that_lands_while_it_undoes(tmp_path: Path) -> None:
    """A lane's operation between the rollback reading the log and undoing it survives it."""
    repo, land = _landable(tmp_path, "exit 1\n")
    racing = Racing(repo.root, repo.env, output=Output(), lane=tmp_path / "b")
    land = Land(land.workspace, racing, Output())

    with pytest.raises(ToolError):
        land.run(["a"])

    assert repo.described("b@") == ["raced"]
    assert repo.field("@-", "commit_id") == repo.field("main", "commit_id")


def test_a_stale_lane_is_carried_only_its_own_edits_never_what_its_checkouts_wrote(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A lane checks a commit out itself, then an operation elsewhere rewinds it, leaving it stale.

    The files its own checkout wrote are that checkout's, not edits: the update brings the
    workspace to what the rewind left, and only a file the agent wrote past its last checkout,
    never an ignored one, is carried across.
    """
    repo = Repo(tmp_path)
    repo.commit("f")
    (repo.root / ".gitignore").write_text("__pycache__/\n")
    repo.jj("bookmark", "set", "main", "-r", "@")
    other = repo.commit("g", "main")
    (repo.root / "f").write_text("main moved f")
    repo.jj("new", "--quiet", "main")
    repo.lane("c", "main")
    lane = tmp_path / "c"
    before = repo.jj("--ignore-working-copy", "op", "log", "--no-graph", "-n", "1", "-T", "id")
    # The lane's own checkout writes `f` and `g` as `other` holds them.
    repo.jj("new", "--quiet", other, cwd=lane)
    (lane / "__pycache__").mkdir()
    (lane / "__pycache__/x.pyc").write_bytes(b"\x00compiled")
    (lane / "mine").write_text("the agent's own edit")
    # An operation elsewhere rewinds the repository past the lane's checkout.
    repo.jj("--ignore-working-copy", "op", "restore", before.strip())
    warned: list[str] = []
    monkeypatch.setattr(Output, "warning", lambda _self, line: warned.append(line))
    output = Output()

    # Every file counts as written since the snapshot: what is carried is decided by content alone.
    Copies(Shell(repo.root, repo.env, output=output), output).carry("c", lane, 0.0)

    assert (lane / "f").read_text() == "f"
    assert not (lane / "g").exists()
    assert (lane / "mine").read_text() == "the agent's own edit"
    [said] = [line for line in warned if "carrying" in line]
    assert "f" not in said.split("carrying ", 1)[1].split(", ")
    assert "__pycache__" not in said
    assert "stale" not in repo.jj("status", cwd=lane).lower()


def test_a_lane_main_already_holds_is_reported_landed_and_the_rest_land(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A lane landed earlier, its bookmark cleaned up, never refuses a run that names it again."""
    repo, land = _landable(tmp_path, "exit 0\n")
    # `x` landed earlier: its bookmark is gone and its working copy stands empty on main.
    repo.workspace("x", "main")
    said: list[str] = []
    monkeypatch.setattr(Output, "result", lambda _self, text="": said.append(str(text)))
    land = Land(land.workspace, land.shell, Output())

    land.run(["x", "a"])

    assert "x: already landed" in said
    assert "a: landed" in said
