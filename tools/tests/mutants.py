from dataclasses import dataclass, field
import json
import os
import re
from typing import TYPE_CHECKING, override

import pytest
from repo import Repo

from tool.commands.mutants import Mutants
from tool.commands.validate import Validate
from tool.core.budget import Budget, Lease
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.meter import Meter
    from tool.core.shell import Arg, Env

# Two crates judge a survivor again: merge and storage.
CRATES = 2


@dataclass(frozen=True, slots=True)
class Recorder(Shell):
    """A shell that runs nothing: cargo-mutants answers each pass with the next scripted status."""

    statuses: list[int] = field(default_factory=list)
    calls: list[tuple[list[str], dict[str, str]]] = field(default_factory=list)
    held: list[int] = field(default_factory=list)
    listed: int = 2

    @override
    def read(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
    ) -> str:
        return json.dumps([{"name": str(each)} for each in range(self.listed)])

    @override
    def run(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
        tty: bool = False,
        meter: Meter | None = None,
    ) -> int:
        merged = self.merge(self.env, env or {})
        self.held.append(len(Budget.open(merged).holders()))
        self.calls.append(([str(arg) for arg in args], merged))
        missed = self.cwd / "target/mutants.out/missed.txt"
        missed.parent.mkdir(parents=True, exist_ok=True)
        missed.write_text("crates/merge/src/a.rs:1: replace a with b\n")
        return self.statuses.pop(0)

    @override
    def say(self, message: str) -> None: ...


@pytest.fixture
def env(tmp_path: Path) -> dict[str, str]:
    values = {
        **os.environ,
        "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget"),
        "CONVEX_EMBEDDED_BUDGET_SLOTS": "6",
        "CONVEX_EMBEDDED_BUDGET_CORES": "3",
    }
    for name in ("CONVEX_EMBEDDED_BUDGET_LEASE", "MAKEFLAGS", Tree.HELD):
        values.pop(name, None)
    return values


def _score(
    tmp_path: Path,
    env: dict[str, str],
    statuses: list[int],
    jobs: int | None = None,
    listed: int = 2,
) -> Recorder:
    shell = Recorder(tmp_path, env, statuses=statuses, listed=listed)
    Mutants(Workspace(tmp_path), shell, Output()).score(["-f", "crates/merge/src/a.rs"], [], jobs)
    return shell


def _profiles(shell: Recorder) -> list[str]:
    return [env["NEXTEST_PROFILE"] for _, env in shell.calls]


def test_mutants_hold_half_the_budget_by_default(tmp_path: Path, env: dict[str, str]) -> None:
    shell = _score(tmp_path, env, [0])
    assert shell.held == [3]
    assert Lease.decode(shell.calls[0][1]) == Lease(9)
    assert _score(tmp_path, env, [0], jobs=2).held == [2]


def test_an_in_place_pass_holds_the_tree_alone_and_copies_share_it(
    tmp_path: Path,
    env: dict[str, str],
) -> None:
    tree = Tree.open(Workspace(tmp_path)).path
    # Half of six slots of three cores is nine cores: three copies, so two mutants go in place.
    in_place = _score(tmp_path, env, [0])
    assert "--in-place" in in_place.calls[0][0]
    assert in_place.calls[0][1][Tree.HELD] == f"write:{tree}"
    copies = _score(tmp_path, env, [0], listed=4)
    assert "--in-place" not in copies.calls[0][0]
    assert copies.calls[0][1][Tree.HELD] == f"read:{tree}"


def test_the_cost_and_bench_binaries_judge_only_what_every_other_pass_missed(
    tmp_path: Path,
    env: dict[str, str],
) -> None:
    assert _profiles(_score(tmp_path, env, [0])) == ["mutants"]
    assert _profiles(_score(tmp_path, env, [2, 0])) == ["mutants", "mutants"]
    shell = _score(tmp_path, env, [2, 2, 0])
    assert _profiles(shell) == ["mutants", "mutants", "mutants-cost"]
    first, storage, cost = (args for args, _ in shell.calls)
    assert "--re" not in first
    assert "--test-package" not in first
    name = "crates/merge/src/a.rs:1: replace a with b"
    for later in (storage, cost):
        assert later[later.index("--re") + 1] == f"^{re.escape(name)}$"
        assert later.count("--test-package") == CRATES


def test_validation_holds_no_slot_between_its_steps(
    tmp_path: Path,
    env: dict[str, str],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    held: list[int] = []

    def probe(shell: Shell) -> None:
        held.append(len(Budget.open(shell.env).holders()))

    monkeypatch.setattr(Validate, "full", lambda _: {"probe": probe})
    shell = Shell(tmp_path, env)
    Validate(Workspace(tmp_path), shell, Output()).run(
        "t",
        only=["probe"],
        no_deploy=True,
        no_cache=True,
        out=tmp_path,
    )
    assert held == [0]


def test_a_lane_on_work_that_landed_as_a_copy_scores_only_its_own_commits(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    base = repo.commit("base")
    landed = repo.commit("landed", base)
    lane = repo.root.parent / "lane"
    repo.workspace("lane", landed)
    (lane / "own").write_text("own")
    repo.jj("commit", "--quiet", "-m", "own", cwd=lane)
    other = repo.commit("other", base)
    repo.jj("duplicate", "--quiet", "-r", landed, "--destination", other)
    repo.jj("new", "--quiet", f"description(exact:'landed\n') & {other}+")

    mutants = Mutants(Workspace(lane), Shell(lane, repo.env), Output())

    assert repo.jj("diff", "--name-only", *mutants.lane(), cwd=lane).split() == ["own"]
