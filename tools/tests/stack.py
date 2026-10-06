from typing import TYPE_CHECKING

import pytest
from repo import Repo

from tool.commands.lane import Lane
from tool.commands.stack import Stack
from tool.core.error import RefusalError
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.table import Table
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path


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
    one = repo.lane("one", first)
    two = repo.lane("two", second)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)

    repo.stack("one", "two", onto=target)

    assert repo.described(f"{target}..two@") == ["first", "one", "second", "two"]
    assert repo.field(first, "change_id") == first
    assert repo.field("two@", "change_id") == two
    assert repo.field("one@", "change_id") == one


def test_a_lane_names_its_bookmark_not_the_empty_working_copy_left_on_main(repo: Repo) -> None:
    trunk = repo.commit("trunk")
    work = repo.commit("work", trunk)
    repo.jj("bookmark", "set", "rift/perf", "-r", work)
    target = repo.commit("target", trunk)
    parked = repo.workspace("perf", target)
    repo.jj("new", "--quiet", target)

    repo.stack("perf", onto=target)

    assert repo.parents(work) == ["target"]
    assert repo.field(work, "change_id") == work
    assert repo.field("perf@", "change_id") == parked
    assert repo.parents("perf@") == ["target"]


def test_a_stacked_lane_drops_the_base_bookmark_its_lane_recorded(repo: Repo) -> None:
    trunk = repo.commit("trunk")
    first = repo.commit("first", trunk)
    repo.lane("one", first)
    repo.jj("bookmark", "set", Lane.bookmark("one"), "-r", first)
    repo.jj("bookmark", "set", Lane.bookmark("other"), "-r", trunk)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)

    repo.stack("one", onto=target)

    assert repo.jj("bookmark", "list", "-T", 'name ++ "\\n"').split() == [Lane.bookmark("other")]


def test_a_lane_with_no_bookmark_and_an_empty_working_copy_is_refused(repo: Repo) -> None:
    trunk = repo.commit("trunk")
    repo.commit("work", trunk)
    repo.workspace("perf", trunk)
    before = repo.field("all()", "commit_id")

    with pytest.raises(RefusalError, match=r"rift/perf.*perf@|perf@.*rift/perf"):
        repo.stack("perf", onto=trunk)

    assert repo.field("all()", "commit_id") == before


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


def test_a_paragraph_long_title_is_cut_to_the_width_of_a_plain_table(
    repo: Repo,
    capsys: pytest.CaptureFixture[str],
) -> None:
    trunk = repo.commit("trunk")
    title = "lane: " + "a first line that runs on as a whole paragraph " * 4
    lane = repo.commit(title.strip(), trunk)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)

    repo.stack(lane, onto=target)

    [row] = [line for line in capsys.readouterr().out.splitlines() if "lane: a first" in line]
    assert len(row) == Table.WIDTH
    assert row.endswith("…")


def _copied(repo: Repo) -> tuple[str, str, str]:
    """Stack a lane whose base another workspace builds on; return trunk, target and the copy."""
    trunk = repo.commit("trunk")
    first = repo.commit("first", trunk)
    repo.workspace("other", first)
    target = repo.commit("target", trunk)
    repo.jj("new", "--quiet", target)
    repo.stack(first, onto=target)
    copy = repo.field(f'{target}+ & description(glob:"first*")', "change_id")
    return first, target, copy


def test_a_copy_amended_after_it_landed_is_still_recognised(
    repo: Repo,
    capsys: pytest.CaptureFixture[str],
) -> None:
    first, target, copy = _copied(repo)
    repo.jj("new", "--quiet", copy)
    (repo.root / "mutants.toml").write_text("exclude = []\n")
    repo.jj("squash", "--quiet")
    top = repo.field(f"heads({target}::)", "change_id")
    capsys.readouterr()

    repo.stack(first, onto=top)

    assert repo.described(f'{target}:: & description(glob:"first*")') == ["first"]
    assert "near match" not in capsys.readouterr().err


def test_a_landed_commit_with_more_and_regenerated_files_is_recognised(repo: Repo) -> None:
    trunk = repo.commit("trunk")
    first = repo.commit("first", trunk)
    (repo.root / "Cargo.lock").write_text("# lane\n")
    repo.workspace("other", first)
    target = repo.commit("target", trunk)
    landed = repo.commit("first", target)
    (repo.root / "Cargo.lock").write_text("# landed\n")
    (repo.root / "mutants.toml").write_text("exclude = []\n")
    repo.jj("new", "--quiet", landed)

    repo.stack(first, onto=landed)

    assert repo.described(f'{target}:: & description(glob:"first*")') == ["first"]


def test_a_landed_commit_with_the_title_and_another_patch_is_warned_about(
    repo: Repo,
    capsys: pytest.CaptureFixture[str],
) -> None:
    trunk = repo.commit("trunk")
    first = repo.commit("first", trunk)
    repo.workspace("other", first)
    target = repo.commit("target", trunk)
    landed = repo.commit("elsewhere", target)
    repo.jj("describe", "--quiet", "-r", landed, "-m", "first")
    repo.jj("new", "--quiet", landed)

    repo.stack(first, onto=landed)

    assert repo.described(f'{target}:: & description(glob:"first*")') == ["first", "first"]
    assert "near match" in capsys.readouterr().err


def test_abandoning_originals_skips_one_already_gone(repo: Repo) -> None:
    trunk = repo.commit("trunk")
    kept = repo.commit("kept", trunk)
    gone = repo.commit("gone", trunk)
    commits = [repo.field(rev, "commit_id") for rev in (kept, gone)]
    repo.jj("abandon", "--quiet", gone)
    command = Stack(Workspace(repo.root), Shell(repo.root, repo.env), Output())

    assert command.abandon(commits) == commits[:1]
    assert repo.described("all() ~ root() ~ @") == ["trunk"]


def test_a_generated_conflict_is_regenerated_by_the_stacked_tree_s_own_generator(
    repo: Repo,
    tmp_path: Path,
) -> None:
    contract = "crates/storage/src/contract.rs"
    generator = f'cp declared "{contract}"\necho generated >> "$CALLS"\n'

    def tree(parent: str, name: str, declared: str, generated: str) -> str:
        repo.jj("new", "--quiet", parent, "-m", name)
        (repo.root / "tools").mkdir(exist_ok=True)
        (repo.root / "tools/tool").write_text(generator)
        (repo.root / "declared").write_text(declared)
        (repo.root / contract).parent.mkdir(parents=True, exist_ok=True)
        (repo.root / contract).write_text(generated)
        return repo.field("@", "change_id")

    base = "pub const A: usize = 1;\n"
    trunk = tree("root()", "trunk", base, base)
    # The lane declares a constant its own generator writes; main's generator predates it.
    lane = tree(
        trunk,
        "lane",
        f"{base}pub const LANE: usize = 2;\n",
        f"{base}pub const LANE: usize = 2;\n",
    )
    target = tree(trunk, "target", base, "pub const A: usize = 1; // rotated\n")
    bin_ = tmp_path / "bin"
    bin_.mkdir()
    (bin_ / "uv").write_text('#!/bin/sh\nshift 2\nexec sh tools/tool "$@"\n')
    (bin_ / "uv").chmod(0o755)
    repo.env = {
        **repo.env,
        "PATH": f"{bin_}:{repo.env['PATH']}",
        "CALLS": str(tmp_path / "calls"),
    }
    repo.jj("new", "--quiet", target)

    repo.stack(lane, onto=target)

    assert (tmp_path / "calls").read_text().splitlines() == ["generated"]
    stacked = repo.jj("file", "show", "-r", lane, contract)
    assert stacked == f"{base}pub const LANE: usize = 2;\n"
