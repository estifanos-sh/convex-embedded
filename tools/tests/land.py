from typing import TYPE_CHECKING

from repo import Repo

from tool.commands.generate import Generate
from tool.commands.land import Land
from tool.commands.validate import Validate
from tool.core.output import Output
from tool.core.report import Report
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

    import pytest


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


def test_a_landed_lane_moves_main_and_leaves_no_bookmark_or_workspace(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    repo = Repo(tmp_path)
    repo.commit("base")
    repo.jj("bookmark", "set", "main", "-r", "@")
    repo.jj("new", "--quiet", "main")
    repo.lane("a", "main")
    repo.jj("bookmark", "set", "rift/a", "-r", "a@", cwd=tmp_path / "a")
    repo.jj("new", "--quiet", "a@", cwd=tmp_path / "a")
    monkeypatch.setenv("CONVEX_EMBEDDED_LANES", str(tmp_path))
    monkeypatch.setattr(Generate, "write", lambda _self: [])
    ran: list[set[str]] = []

    def execute(_self: Validate, chosen: dict[str, object], *_: object) -> Report:
        ran.append(set(chosen))
        return Report.open("land", tmp_path / "report")

    monkeypatch.setattr(Validate, "execute", execute)
    shell = Recording(repo.root, repo.env, output=Output())

    Land(Workspace(repo.root), shell, Output()).run(["a"])

    assert ran == [{"check"}]
    assert repo.described("main") == ["a"]
    assert repo.described("::visible_heads() ~ ::main ~ @") == []
    assert not repo.jj("bookmark", "list").strip().count("rift/a")
    assert "a" not in repo.jj("workspace", "list", "-T", 'name ++ "\\n"').split()
    assert not (tmp_path / "a").exists()


class Recording(Shell):
    """Runs jj; every other command (the install) is only recorded as run."""

    def run(self, *args: object, **_: object) -> int:
        if str(args[0]) == "jj":
            return Shell.run(self, *map(str, args))
        return 0
