import json
from typing import TYPE_CHECKING

import pytest
from repo import Repo

from tool.commands.land import Land
from tool.commands.validate import Validate
from tool.core.error import FailureError
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path


def _landing(tmp_path: Path, *paths: str) -> set[str]:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())
    return set(validate.landing(list(paths)))


def test_a_python_only_landing_runs_the_python_gate_alone(tmp_path: Path) -> None:
    assert _landing(tmp_path, "tools/src/tool/commands/land.py") == {"py", "shape"}


def test_a_demo_only_landing_runs_the_demo_lanes_on_what_they_load(tmp_path: Path) -> None:
    steps = _landing(tmp_path, "demos/browser/vite/src/app.tsx")

    assert {"demo-unit", "demo", "wasm", "deploy"} <= steps
    assert not steps & {"unit", "server", "remote", "browser", "affected", "py"}


def test_the_demo_step_bundles_only_after_the_dist_build(tmp_path: Path) -> None:
    steps = _landing(tmp_path, "demos/app/convex/documents.ts")

    assert "dist" in steps
    assert "dist" in Validate.NEEDS["demo"]


def test_the_demo_step_closure_builds_the_wasm_it_bundles_first(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())
    steps = list(validate.closure({"demo"}))

    assert {"dist", "wasm", "deploy"} <= set(steps)
    assert "wasm" in Validate.NEEDS["demo"]
    assert steps.index("wasm") < steps.index("demo")


def test_a_browser_test_landing_runs_its_browser_projects_and_no_node_lane(
    tmp_path: Path,
) -> None:
    steps = _landing(tmp_path, "packages/embedded/tests/browser/durability.ts")

    assert {"browser", "webkit", "wasm", "wasm-testkit", "deploy"} <= steps
    assert not steps & {*Validate.LANES, "native", "smoke", "demo"}


def test_a_crate_source_landing_runs_its_rust_tests_and_the_size_gate(tmp_path: Path) -> None:
    steps = _landing(tmp_path, "crates/merge/src/field.rs")

    assert {"contract", "fmt", "clippy", "affected", "size", "wasm"} <= steps
    assert not steps & {*Validate.LANES, *Validate.BROWSER, "deploy", "mutants"}


def test_a_runtime_landing_runs_the_hosted_lanes_it_can_break(tmp_path: Path) -> None:
    steps = _landing(tmp_path, "packages/embedded/src/runtime/client.ts")

    assert {"runtime", "unit", "remote", "browser", "native", "deploy", "smoke"} <= steps


def test_lanes_touching_no_common_file_land_as_one_batch(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit("base")
    repo.jj("bookmark", "set", "main", "-r", "@")
    for name in ("a", "b", "c"):
        repo.lane(name, "main")
    (tmp_path / "c" / "a").write_text("c writes a too")
    repo.jj("status", cwd=tmp_path / "c")
    land = Land(Workspace(repo.root), Shell(repo.root, repo.env, output=Output()), Output())

    assert land.batches(["a", "b", "c"]) == [["a", "b"], ["c"]]


# The landing's `uv run tool ...` runs the stacked checkout's own `tools/tool`: it generates
# nothing, plans the `py` gate, and runs that gate as `tools/gate`, which a lane can change.
TOOL = """\
echo "$*" >> "$CALLS"
case "$1" in
generate) ;;
validate)
  case "$*" in
  *--plan*) echo '{"steps": ["py"], "lease": false}' ;;
  *) sh tools/gate ;;
  esac ;;
esac
"""


def _landable(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, gate: str) -> tuple[Repo, Land]:
    """Return a repo whose `main` gate fails and a lane `a` whose change writes `gate`."""
    repo = Repo(tmp_path)
    repo.commit("base")
    (repo.root / "tools").mkdir()
    (repo.root / "tools/tool").write_text(TOOL)
    (repo.root / "tools/gate").write_text("exit 1\n")
    repo.jj("bookmark", "set", "main", "-r", "@")
    repo.jj("new", "--quiet", "main")
    repo.lane("a", "main")
    (tmp_path / "a/tools/gate").write_text(gate)
    repo.jj("bookmark", "set", "rift/a", "-r", "a@", cwd=tmp_path / "a")
    repo.jj("new", "--quiet", "a@", cwd=tmp_path / "a")
    bin_ = tmp_path / "bin"
    bin_.mkdir()
    for name, script in (("uv", 'shift 2\nexec sh tools/tool "$@"\n'), ("pnpm", "")):
        (bin_ / name).write_text(f"#!/bin/sh\n{script}")
        (bin_ / name).chmod(0o755)
    repo.env = {**repo.env, "PATH": f"{bin_}:{repo.env['PATH']}", "CALLS": str(tmp_path / "calls")}
    monkeypatch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
    return repo, Land(Workspace(repo.root), Shell(repo.root, repo.env, output=Output()), Output())


def test_a_landed_lane_moves_main_and_leaves_no_bookmark_or_workspace(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    repo, land = _landable(tmp_path, monkeypatch, "exit 0\n")

    land.run(["a"])

    assert repo.described("main") == ["a"]
    assert repo.described("::visible_heads() ~ ::main ~ @") == []
    assert not repo.jj("bookmark", "list").strip().count("rift/a")
    assert "a" not in repo.jj("workspace", "list", "-T", 'name ++ "\\n"').split()
    assert not (tmp_path / "a").exists()


def test_a_landing_judges_a_lane_by_the_gate_the_lane_itself_changed(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    repo, land = _landable(tmp_path, monkeypatch, "exit 0\n")

    land.run(["a"])

    assert (tmp_path / "calls").read_text().splitlines() == [
        "generate",
        "validate --landing main --plan",
        "validate land-a --landing main",
    ]
    assert repo.described("main") == ["a"]


def test_a_lane_that_leaves_main_s_failing_gate_alone_does_not_land(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    repo, land = _landable(tmp_path, monkeypatch, "exit 1  # still failing\n")

    with pytest.raises(FailureError, match="landing a"):
        land.run(["a"])

    assert repo.described("main") == ["base"]


def test_a_landing_plan_names_its_steps_and_whether_they_need_the_lease(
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
    assert {"demo", "deploy"} <= set(plan["steps"])
    assert plan["lease"] is True
