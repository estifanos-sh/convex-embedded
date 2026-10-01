import contextlib
import os
from typing import TYPE_CHECKING

from contender import Contender
from hypothesis import given
from hypothesis import strategies as st
import pytest

from tool.core.budget import LEASE, Budget
from tool.core.deployments import Deployments
from tool.core.dist import HELD, Dist
from tool.core.error import RefusalError
from tool.core.lock import Lock
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace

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


@given(hosted=st.sampled_from([None, "local", "off"]), inside=st.booleans())
def test_a_wipe_outside_the_lease_is_refused_whatever_the_run_targets(
    tmp_path_factory: pytest.TempPathFactory,
    hosted: str | None,
    inside: bool,  # noqa: FBT001
) -> None:
    tmp_path = tmp_path_factory.mktemp("wipe")
    shell = _shell(tmp_path, **({"CONVEX_EMBEDDED_HOSTED": hosted} if hosted else {}))
    deployments = Deployments.open(shell.env)
    hold = deployments.hold(shell, "test demo") if inside else contextlib.nullcontext(shell)
    with hold as held:
        if deployments.held(held):
            return
        with pytest.raises(RefusalError, match="lease"):
            deployments.wipe(held, Workspace(tmp_path))


def _budget(tmp_path: Path) -> dict[str, str]:
    environment = {
        **os.environ,
        "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget"),
        "CONVEX_EMBEDDED_BUDGET_SLOTS": "1",
    }
    for name in ("CONVEX_EMBEDDED_DEV_LEASE", LEASE, "MAKEFLAGS", HELD, Tree.HELD):
        environment.pop(name, None)
    return environment


def test_a_lease_or_lock_asked_for_under_the_budget_is_refused(tmp_path: Path) -> None:
    env = _budget(tmp_path)
    shell = Shell(tmp_path, env, output=Output())
    budget = Budget.open(env)
    workspace = Workspace(tmp_path)
    token = shell.with_env({"MAKEFLAGS": f"-j --jobserver-auth=fifo:{budget.jobserver.fifo}"})
    with budget.acquire(shell, "a step") as slot:
        for held in (slot, token):
            with (
                pytest.raises(RefusalError, match="before the budget"),
                Deployments.open(env).hold(held, "a hosted lane"),
            ):
                pass
            with (
                pytest.raises(RefusalError, match="before the budget"),
                Dist.open(workspace).read(held, "a test run"),
            ):
                pass
            with (
                pytest.raises(RefusalError, match="before the budget"),
                Tree.open(workspace).read(held, "a check"),
            ):
                pass
    with (
        Deployments.open(env).hold(shell, "a hosted lane") as leased,
        Dist.open(workspace).read(leased, "a test run") as reading,
        budget.acquire(reading, "a step") as slot,
        Dist.open(workspace).read(slot, "a nested run") as nested,
    ):
        assert nested is slot


def test_two_processes_contending_for_the_lease_and_a_slot_never_deadlock(
    tmp_path: Path,
) -> None:
    env = _budget(tmp_path)
    hosted = Contender(env, "hosted", tmp_path / "hosted.jsonl").held("leased")
    inverted = Contender(env, "inverted", tmp_path / "inverted.jsonl")
    assert "before the budget" in inverted.refused()
    hosted.proceed()
    hosted.held()
    hosted.release()
