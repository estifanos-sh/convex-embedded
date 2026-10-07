import json
from typing import TYPE_CHECKING

import pytest
from repo import Repo

from tool.commands.bisect import Bisect, Probe, Trial
from tool.commands.main import Main
from tool.commands.validate import Validate
from tool.core.budget import LANDING
from tool.core.checkout import Checkout
from tool.core.error import InvalidError
from tool.core.output import Output
from tool.core.report import Report
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path


def test_bisection_finds_the_first_failing_commit_and_records_each_trial(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    repo = Repo(tmp_path)
    commits = []
    for name in "abcdefgh":
        repo.commit(name, "@" if commits else "root()")
        commits.append(repo.field("@", "commit_id"))
    broken = commits.index(repo.field('description(exact:"f\\n")', "commit_id"))
    tried: list[str] = []

    def trial(
        _self: Bisect,
        commit: str,
        lane: str,
        _out: Path,
        *,
        cloud: bool,
        filters: tuple[str, ...] = (),
    ) -> Trial:
        assert not cloud
        assert filters == ("tests/browser/signlater.ts", "-t", "keeps every field")
        tried.append(commit)
        assert lane == "demo"
        passed = commits.index(commit) < broken
        return Trial(commit, commit[:12], "", passed=passed, failed=(), report="")

    monkeypatch.setattr(Bisect, "trial", trial)
    bisect = Bisect(Workspace(repo.root), Shell(repo.root, repo.env, output=Output()), Output())

    bisect.run(
        commits[0],
        commits[-1],
        lane=Probe.DEMO,
        file=["tests/browser/signlater.ts"],
        name="keeps every field",
    )

    assert len(tried) <= (len(commits) - 1).bit_length()
    assert commits[broken] in tried
    [record] = (repo.root / "target/tool/bisect").glob("*/steps.json")
    assert [step["commit"] for step in json.loads(record.read_text())] == tried


def test_a_hosted_lane_is_judged_on_its_own_build_and_deploy(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert set(validate.closure({"demo"})) == {"demo", "dist", "wasm", "deploy"}
    assert set(validate.closure({"runtime"})) == {"runtime", "native"}


def test_a_test_filter_judges_only_a_vitest_lane(tmp_path: Path) -> None:
    bisect = Bisect(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    with pytest.raises(InvalidError, match="--file and --name"):
        bisect.run("a", "b", lane=Probe.RUST, name="anything")


def test_main_certifies_with_the_landing_slots_ahead_of_lane_work(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """`tool main` runs as a landing does: lane work holding every shared slot never delays it."""
    seen: list[str | None] = []
    workspace = Workspace(tmp_path)
    shell = Shell(tmp_path, {})

    def at(_checkout: Checkout, _name: str, _revision: str) -> tuple[Workspace, Shell]:
        return workspace, shell

    def hosted(validate: Validate, *_: object, **__: object) -> Report:
        seen.append(validate.shell.env.get(LANDING))
        return Report.open("main", tmp_path / "report")

    monkeypatch.setattr(Checkout, "at", at)
    monkeypatch.setattr(Validate, "hosted", hosted)
    monkeypatch.setattr(Main, "one", lambda *_: "0" * 40)
    Main(workspace, shell, Output()).run()
    assert seen == ["1"]
