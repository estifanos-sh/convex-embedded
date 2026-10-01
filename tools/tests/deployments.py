import os
from typing import TYPE_CHECKING

from tool.core.deployments import Deployments
from tool.core.lock import Lock
from tool.core.output import Output
from tool.core.shell import Shell

if TYPE_CHECKING:
    from pathlib import Path


def _shell(tmp_path: Path, **env: str) -> Shell:
    environment = {**os.environ, "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget"), **env}
    environment.pop("CONVEX_EMBEDDED_DEV_LEASE", None)
    return Shell(tmp_path, {**environment, **env}, output=Output())


def test_a_held_lease_excludes_another_holder_and_names_who_holds_it(tmp_path: Path) -> None:
    shell = _shell(tmp_path, CONVEX_EMBEDDED_BUDGET_LANE="w-a")
    deployments = Deployments.open(shell.env)

    with deployments.hold(shell, "deploy"):
        assert Lock.open(deployments.path, block=False) is None
        holder = deployments.holder(shell)
        assert holder is not None
        assert holder.lane == "w-a"
        assert holder.pid == os.getpid()
    assert deployments.holder(shell) is None


def test_a_step_nested_in_a_leased_run_runs_inside_the_lease(tmp_path: Path) -> None:
    shell = _shell(tmp_path)
    deployments = Deployments.open(shell.env)

    with (
        deployments.hold(shell, "land") as leased,
        deployments.hold(leased, "deploy") as nested,
    ):
        assert nested is leased


def test_a_run_against_a_private_local_backend_takes_no_lease(tmp_path: Path) -> None:
    shell = _shell(tmp_path, CONVEX_EMBEDDED_HOSTED="local")
    deployments = Deployments.open(shell.env)

    with deployments.hold(shell, "test remote"):
        assert deployments.holder(shell) is None
