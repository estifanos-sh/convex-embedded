from argparse import Namespace
import os
import shutil
import subprocess
from typing import TYPE_CHECKING

import pytest

from tool.commands.stack import Stack
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

JJ = shutil.which("jj") or "jj"


class Repo:
    """A throwaway jj repository driven the way a lane drives its own."""

    def __init__(self, root: Path) -> None:
        self.root = root / "repo"
        self.root.mkdir()
        config = root / "jj.toml"
        config.write_text('[user]\nname = "Test"\nemail = "test@example.com"\n')
        self.env = {**os.environ, "JJ_CONFIG": str(config)}
        self.jj("git", "init")

    def jj(self, *args: str, cwd: Path | None = None) -> str:
        return subprocess.run(
            [JJ, "--color", "never", *args],
            cwd=cwd or self.root,
            env=self.env,
            capture_output=True,
            text=True,
            check=True,
        ).stdout

    def commit(self, name: str, parent: str = "root()") -> str:
        """Add a commit writing `name` on `parent`; return its change id."""
        self.jj("new", "--quiet", parent, "-m", name)
        (self.root / name).write_text(name)
        return self.field("@", "change_id")

    def workspace(self, name: str, parent: str) -> str:
        self.jj(
            "workspace",
            "add",
            "--quiet",
            "--name",
            name,
            str(self.root.parent / name),
            "-r",
            parent,
        )
        return self.field(f"{name}@", "change_id")

    def field(self, revset: str, name: str) -> str:
        return self.jj("log", "-r", revset, "--no-graph", "-T", name).strip()

    def parents(self, revset: str) -> list[str]:
        return self.jj(
            "log",
            "-r",
            revset,
            "--no-graph",
            "-T",
            'parents.map(|p| p.description().first_line()).join(" ")',
        ).split()

    def described(self, revset: str) -> list[str]:
        return self.jj(
            "log",
            "-r",
            revset,
            "--reversed",
            "--no-graph",
            "-T",
            'description.first_line() ++ "\\n"',
        ).splitlines()

    def stack(self, *revisions: str, onto: str) -> None:
        shell = Shell(self.root, self.env)
        command = Stack(Workspace(self.root), shell, Output())
        command.run(Namespace(revisions=list(revisions), onto=onto, workspace=None))


@pytest.fixture
def repo(tmp_path: Path) -> Repo:
    return Repo(tmp_path)


def test_a_line_no_other_work_shares_moves_whole_and_keeps_its_changes(
    repo: Repo,
    capsys: pytest.CaptureFixture[str],
) -> None:
    trunk = repo.commit("trunk")
    base = repo.commit("base", trunk)
    lane = repo.commit("lane", base)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)

    repo.stack(lane, onto=target)

    assert repo.described(f"{target}..{lane}") == ["base", "lane"]
    assert repo.parents(base) == ["target"]
    assert repo.field(f"{lane}", "change_id") == lane
    assert "builds on" not in capsys.readouterr().err


def test_a_shared_base_is_copied_and_another_workspace_is_left_where_it_was(
    repo: Repo,
    capsys: pytest.CaptureFixture[str],
) -> None:
    trunk = repo.commit("trunk")
    base = repo.commit("base", trunk)
    lane = repo.commit("lane", base)
    other = repo.commit("other", base)
    repo.workspace("w", other)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)
    untouched = {rev: repo.field(rev, "commit_id") for rev in (base, other, "w@")}

    repo.stack(lane, onto=target)

    assert {rev: repo.field(rev, "commit_id") for rev in untouched} == untouched
    assert repo.parents(base) == ["trunk"]
    assert repo.described(f"{target}..{lane}") == ["base", "lane"]
    assert repo.field(f"{target}..{lane} & {base}", "change_id") == ""
    assert repo.field(lane, "change_id") == lane
    assert "w@ builds on" in capsys.readouterr().err


def test_work_on_top_of_the_named_revision_is_neither_carried_nor_stranded(
    repo: Repo,
    capsys: pytest.CaptureFixture[str],
) -> None:
    trunk = repo.commit("trunk")
    named = repo.commit("named", trunk)
    above = repo.commit("above", named)
    repo.workspace("w", above)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)
    untouched = {rev: repo.field(rev, "commit_id") for rev in (named, above, "w@")}

    repo.stack(named, onto=target)

    assert {rev: repo.field(rev, "commit_id") for rev in untouched} == untouched
    assert repo.described(f"{target}+ ~ @") == ["named"]
    assert repo.parents(named) == ["trunk"]
    assert "w@ builds on" in capsys.readouterr().err


def test_lanes_stack_in_order_and_a_lane_workspace_moves_with_its_change(repo: Repo) -> None:
    trunk = repo.commit("trunk")
    first = repo.commit("first", trunk)
    second = repo.commit("second", trunk)
    repo.workspace("one", first)
    repo.workspace("two", second)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)

    repo.stack("one", "two", onto=target)

    assert repo.described(f"{target}..two@") == ["first", "", "second", ""]
    assert repo.field(first, "change_id") == first
    assert repo.field(second, "change_id") == second


def test_a_revision_already_on_the_destination_moves_nothing(repo: Repo) -> None:
    trunk = repo.commit("trunk")
    lane = repo.commit("lane", trunk)
    before = repo.field("all()", "commit_id")

    repo.stack(lane, onto=trunk)

    assert repo.field("all()", "commit_id") == before


def test_a_second_stack_of_a_lane_reuses_the_copies_the_first_one_made(
    repo: Repo,
    capsys: pytest.CaptureFixture[str],
) -> None:
    trunk = repo.commit("trunk")
    first = repo.commit("first", trunk)
    second = repo.commit("second", first)
    lane = repo.workspace("lane", second)
    repo.jj("describe", "--quiet", "-m", "third", cwd=repo.root.parent / "lane")
    (repo.root.parent / "lane" / "third").write_text("third")
    repo.jj("status", cwd=repo.root.parent / "lane")
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)

    repo.stack(second, onto=target)
    assert "lane@ builds on" in capsys.readouterr().err
    top = repo.field(f"heads({target}:: ~ @)", "commit_id")
    assert repo.described(f"{target}..{top}") == ["first", "second"]

    repo.stack("lane", onto=top)

    assert repo.described(f"{target}..lane@") == ["first", "second", "third"]
    assert repo.field(f"{target}..lane@ & empty()", "commit_id") == ""
    assert repo.field("lane@", "change_id") == lane
    assert repo.described("all() ~ ::lane@ ~ ::@") == []
    assert repo.described('description(glob:"first*") | description(glob:"second*")') == [
        "first",
        "second",
    ]


def test_a_moved_top_is_named_by_its_change_so_a_later_rewrite_keeps_it_current(
    repo: Repo,
) -> None:
    trunk = repo.commit("trunk")
    base = repo.commit("base", trunk)
    lane = repo.commit("lane", base)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)
    command = Stack(Workspace(repo.root), Shell(repo.root, repo.env), Output())

    top = command.move(command.commit(lane), command.commit(target))
    repo.jj("describe", "--quiet", "-r", base, "-m", "base, amended")

    assert repo.described(f"{target}..({top})") == ["base, amended", "lane"]


def test_a_restack_onto_the_same_destination_reuses_the_copies_above_it(repo: Repo) -> None:
    trunk = repo.commit("trunk")
    first = repo.commit("first", trunk)
    second = repo.commit("second", first)
    repo.workspace("lane", second)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)

    repo.stack(second, onto=target)
    copies = repo.field('description(glob:"second*")', "commit_id")
    repo.stack(second, onto=target)

    assert repo.field('description(glob:"second*")', "commit_id") == copies
    assert repo.described(f'description(glob:"first*") & {target}::') == ["first"]
