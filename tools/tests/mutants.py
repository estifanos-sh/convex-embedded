import os
import re
from typing import TYPE_CHECKING

import pytest
from recorder import NAME, SLOW, Recorder
from repo import Repo

from tool.commands.lane import Lane
from tool.commands.mutants import Mutants
from tool.commands.validate import Step, Validate
from tool.core.budget import Budget, Lease
from tool.core.error import FailureError
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

# Two crates judge a survivor again: merge and storage.
CRATES = 2
SCOPE = ["-f", "crates/merge/src/a.rs"]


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
    return _judge(Recorder(tmp_path, env, statuses=statuses, listed=listed), jobs)


def _judge(shell: Recorder, jobs: int | None = None, extra: list[str] | None = None) -> Recorder:
    mutants = Mutants(Workspace(shell.cwd), shell, Output())
    mutants.settle(mutants.score(SCOPE, extra or [], jobs))
    return shell


def _missed(shell: Recorder) -> Recorder:
    """Score what the last run in `shell`'s checkout missed, as `tool mutants --missed` does."""
    mutants = Mutants(Workspace(shell.cwd), shell, Output())
    mutants.settle(mutants.score(SCOPE, [], missed=mutants.survivors()))
    return shell


def _ran(tmp_path: Path, missed: list[str]) -> None:
    """Leave `mutants.out` as a finished run that missed `missed`."""
    out = tmp_path / "target/mutants.out"
    out.mkdir(parents=True)
    (out / "missed.txt").write_text("".join(f"{name}\n" for name in missed))
    (out / "caught.txt").write_text("crates/merge/src/a.rs:3:5: replace c with d\n")
    (out / "outcomes.json").write_text("{}")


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
    for later in (storage, cost):
        assert Recorder.examined(later) == [f"^{re.escape(NAME)}$"]
        assert later.count("--test-package") == CRATES


def test_a_timeout_beside_a_missed_mutant_still_carries_the_missed_one_on(
    tmp_path: Path,
    env: dict[str, str],
    capsys: pytest.CaptureFixture[str],
) -> None:
    # cargo-mutants exits 3 whenever a mutant timed out, even when others were missed.
    shell = _judge(
        Recorder(
            tmp_path,
            env,
            statuses=[3, 0],
            verdicts=[{"missed": [NAME], "timeout": [SLOW]}, {"caught": [NAME]}],
        ),
    )
    assert _profiles(shell) == ["mutants", "mutants"]
    assert Recorder.examined(shell.calls[1][0]) == [f"^{re.escape(NAME)}$"]
    assert f"timeout  {SLOW}" in capsys.readouterr().out


def test_a_mutant_every_pass_missed_fails_whatever_timed_out_beside_it(
    tmp_path: Path,
    env: dict[str, str],
    capsys: pytest.CaptureFixture[str],
) -> None:
    missed = {"missed": [NAME], "timeout": [SLOW]}
    with pytest.raises(FailureError):
        _judge(Recorder(tmp_path, env, statuses=[3, 3, 3], verdicts=[missed, missed, missed]))
    shown = capsys.readouterr().out
    assert f"missed  {NAME}" in shown
    assert f"timeout  {SLOW}" in shown


def test_only_timeouts_pass_and_are_listed(
    tmp_path: Path,
    env: dict[str, str],
    capsys: pytest.CaptureFixture[str],
) -> None:
    assert _profiles(_score(tmp_path, env, [3])) == ["mutants"]
    assert f"timeout  {NAME}" in capsys.readouterr().out


def test_a_status_cargo_mutants_gives_no_verdicts_with_fails(
    tmp_path: Path,
    env: dict[str, str],
) -> None:
    with pytest.raises(FailureError):
        _score(tmp_path, env, [1])


@pytest.mark.parametrize(
    "examine",
    [["--re", "merge"], ["--re=merge"], ["-F", "merge"], ["-Fmerge"]],
)
def test_later_passes_judge_exactly_the_survivors_despite_a_callers_filters(
    tmp_path: Path,
    env: dict[str, str],
    examine: list[str],
) -> None:
    exclude = ["--exclude-re", "replace visit"]
    shell = _judge(Recorder(tmp_path, env, statuses=[2, 0]), extra=[*examine, *exclude])
    first, later = (args for args, _ in shell.calls)
    assert (
        first[first.index("--exclude-re") - len(examine) : first.index("--exclude-re")] == examine
    )
    assert Recorder.examined(later) == [f"^{re.escape(NAME)}$"]
    assert not any(arg.startswith(("--re=", "-F")) for arg in later)
    assert later[later.index("--exclude-re") + 1] == "replace visit"


def test_validation_holds_no_slot_between_its_steps(
    tmp_path: Path,
    env: dict[str, str],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    held: list[int] = []

    def probe(shell: Shell) -> None:
        held.append(len(Budget.open(shell.env).holders(shell)))

    monkeypatch.setattr(Validate, "full", lambda _: {"install": probe})
    shell = Shell(tmp_path, env)
    Validate(Workspace(tmp_path), shell, Output()).run(
        "t",
        only=[Step.INSTALL],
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


def _based(repo: Repo, base: str) -> tuple[Path, Mutants]:
    """Add a lane on `base` the way `tool lane` does, with one commit of its own."""
    lane = repo.root.parent / "lane"
    repo.workspace("lane", base)
    repo.jj("bookmark", "set", Lane.bookmark("lane"), "-r", base)
    (lane / "own").write_text("own")
    repo.jj("commit", "--quiet", "-m", "own", cwd=lane)
    return lane, Mutants(Workspace(lane), Shell(lane, repo.env), Output())


def test_a_lane_on_unlanded_work_scores_only_its_own_commit(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    main = repo.commit("main")
    first = repo.commit("first", main)
    second = repo.commit("second", first)
    repo.jj("new", "--quiet", main)
    lane, mutants = _based(repo, second)

    assert repo.jj("diff", "--name-only", *mutants.lane(), cwd=lane).split() == ["own"]


def test_a_lane_on_main_scores_from_main_as_its_fork_does(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    main = repo.commit("main")
    lane, mutants = _based(repo, main)
    repo.commit("later", main)

    assert mutants.lane() == ("--from", repo.field(main, "commit_id"))
    assert repo.jj("diff", "--name-only", *mutants.lane(), cwd=lane).split() == ["own"]


def test_a_rebased_lane_still_scores_only_its_own_commits(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    main = repo.commit("main")
    first = repo.commit("first", main)
    second = repo.commit("second", first)
    lane, mutants = _based(repo, second)
    later = repo.commit("later", main)
    repo.jj("rebase", "--quiet", "-s", first, "-d", later)
    repo.jj("workspace", "update-stale", "--quiet", cwd=lane)

    assert repo.parents(first) == ["later"]
    assert repo.jj("diff", "--name-only", *mutants.lane(), cwd=lane).split() == ["own"]


def test_a_base_no_longer_under_the_lane_falls_back_to_the_fork_and_says_so(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    repo = Repo(tmp_path)
    main = repo.commit("main")
    first = repo.commit("first", main)
    lane, mutants = _based(repo, first)
    repo.jj("rebase", "--quiet", "-s", "lane@-", "-d", main)
    repo.jj("workspace", "update-stale", "--quiet", cwd=lane)

    assert repo.jj("diff", "--name-only", *mutants.lane(), cwd=lane).split() == ["own"]
    assert "base/lane" in capsys.readouterr().err


def test_an_abandoned_base_falls_back_to_the_fork_and_says_so(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    repo = Repo(tmp_path)
    main = repo.commit("main")
    first = repo.commit("first", main)
    repo.jj("new", "--quiet", main)
    lane, mutants = _based(repo, first)
    repo.jj("abandon", "--quiet", first)
    repo.jj("workspace", "update-stale", "--quiet", cwd=lane)

    assert repo.jj("diff", "--name-only", *mutants.lane(), cwd=lane).split() == ["own"]
    assert "base/lane" in capsys.readouterr().err


def test_the_integration_checkout_scores_its_working_copy_and_says_nothing(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    repo = Repo(tmp_path)
    repo.commit("main")
    mutants = Mutants(Workspace(repo.root), Shell(repo.root, repo.env), Output())

    assert mutants.lane() == ()
    assert "base/" not in capsys.readouterr().err


def test_missed_scores_only_the_last_runs_missed_mutants_through_every_pass(
    tmp_path: Path,
    env: dict[str, str],
) -> None:
    _ran(tmp_path, [NAME])
    shell = _missed(Recorder(tmp_path, env, statuses=[2, 0], listed=6))
    first, storage = (args for args, _ in shell.calls)
    assert Recorder.examined(first) == [f"^{re.escape(NAME)}$"]
    assert "--in-place" in first
    assert Recorder.examined(storage) == [f"^{re.escape(NAME)}$"]
    assert storage.count("--test-package") == CRATES


def test_missed_without_an_earlier_run_scores_the_whole_scope(
    tmp_path: Path,
    env: dict[str, str],
) -> None:
    shell = _missed(Recorder(tmp_path, env, statuses=[0]))
    assert Recorder.examined(shell.calls[0][0]) == []
    assert any("No earlier mutants run" in said for said in shell.said)


def test_missed_scores_the_whole_scope_once_a_missed_mutant_left_it(
    tmp_path: Path,
    env: dict[str, str],
) -> None:
    gone = "crates/merge/src/a.rs:9:5: replace gone with nothing"
    _ran(tmp_path, [NAME, gone])
    shell = _missed(Recorder(tmp_path, env, statuses=[0]))
    assert Recorder.examined(shell.calls[0][0]) == []
    assert any(gone in said for said in shell.said)


def test_missed_after_a_run_that_missed_none_scores_nothing(
    tmp_path: Path,
    env: dict[str, str],
) -> None:
    _ran(tmp_path, [])
    assert _missed(Recorder(tmp_path, env)).calls == []
