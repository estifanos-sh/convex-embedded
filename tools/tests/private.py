import contextlib
from typing import TYPE_CHECKING

from tool.commands.validate import Validate
from tool.core.backend import Backend
from tool.core.output import Output
from tool.core.report import Report
from tool.core.shell import Shell
from tool.core.workspace import Workspace
from tool.suite.private import Private

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

    import pytest

    from tool.core.report import Body


def test_hosted_lanes_run_on_private_backends_with_no_deploy_and_no_lease(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    started: list[Path] = []

    @contextlib.contextmanager
    def backend(_workspace: Workspace, _shell: Shell, name: str, app: Path) -> Iterator[Backend]:
        started.append(app)
        yield Backend(f"http://127.0.0.1:{len(started)}", f"key-{name}")

    seen: dict[str, object] = {}

    def execute(
        validate: Validate,
        chosen: dict[str, Body],
        needs: dict[str, tuple[str, ...]],
        *_: object,
        **__: object,
    ) -> Report:
        seen.update(steps=set(chosen), needs=needs, env=dict(validate.shell.env))
        return Report.open("probe", tmp_path / "report")

    monkeypatch.setattr(Backend, "open", backend)
    monkeypatch.setattr(Validate, "execute", execute)
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    validate.hosted({"remote", "demo", "webkit", "cost"}, "main", "probe", tmp_path)

    steps = seen["steps"]
    assert isinstance(steps, set)
    assert {"remote", "demo", "browser", "cost", "native", "wasm", "wasm-testkit"} <= steps
    assert not steps & {"deploy", "webkit"}
    assert sorted(path.name for path in started) == sorted(
        [(tmp_path / app).resolve().name for app in Private.APPS.values()],
    )
    env = seen["env"]
    assert isinstance(env, dict)
    assert env["CONVEX_EMBEDDED_HOSTED"] == "local"


def test_a_cloud_run_deploys_under_the_shared_deployments(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert "deploy" in validate.closure({"remote", "demo"})
