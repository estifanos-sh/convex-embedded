import os
from pathlib import Path

from contender import Contender
import pytest

from tool.core.dist import HELD, Dist
from tool.core.error import RefusalError
from tool.core.shell import Shell
from tool.core.workspace import Workspace


def _env() -> dict[str, str]:
    return {name: value for name, value in os.environ.items() if name != HELD}


def _holder(root: Path, kind: str) -> Contender:
    return Contender(_env(), kind, root / f"{kind}.jsonl")


@pytest.fixture
def checkout(tmp_path: Path) -> Path:
    root = tmp_path / "lane"
    root.mkdir()
    return root


def test_each_checkout_keeps_its_logs_inside_and_its_scratch_outside(tmp_path: Path) -> None:
    one, two = Workspace(tmp_path / "one"), Workspace(tmp_path / "two")
    assert one.scratch == tmp_path / "one/target/tool"
    assert one.scratch.is_dir()
    with one.temporary("x-") as first, two.temporary("x-") as second:
        assert Path(first).parent != Path(second).parent
        for directory, workspace in ((first, one), (second, two)):
            assert Path(directory).is_dir()
            assert not Path(directory).is_relative_to(workspace.root)
            assert workspace.key in directory
    private = one.private("y-")
    assert private.parent == Path(first).parent
    private.rmdir()


def test_a_build_waits_for_a_running_test_run(checkout: Path) -> None:
    reader = _holder(checkout, "read").held()
    log = checkout / "log.txt"
    log.write_text("")
    held: list[str] = []

    def build() -> None:
        with Dist.open(Workspace(checkout)).write(
            Shell(checkout, _env(), log),
            "generate",
        ) as writing:
            held.append(writing.env[HELD])

    thread = Contender.thread(build)
    Contender.until(log.read_text, thread)
    assert "generate waits" in log.read_text()
    assert held == []
    reader.release()
    Contender.joined(thread)
    assert held[0].startswith("write:")


def test_test_runs_share_the_build_and_wait_for_a_rebuild(checkout: Path) -> None:
    log = checkout / "log.txt"
    log.write_text("")
    shell = Shell(checkout, _env(), log)
    dist = Dist.open(Workspace(checkout))
    reader = _holder(checkout, "read").held()
    with dist.read(shell, "vitest server"):
        assert log.read_text() == "", "a test run waited for another test run"
    reader.release()
    writer = _holder(checkout, "write").held()
    read: list[bool] = []

    def run() -> None:
        with dist.read(shell, "vitest server"):
            read.append(True)

    thread = Contender.thread(run)
    Contender.until(log.read_text, thread)
    assert read == []
    writer.release()
    Contender.joined(thread)
    assert read == [True]


def test_a_waiting_build_goes_before_a_test_run_that_asks_after_it(checkout: Path) -> None:
    first = _holder(checkout, "read").held()
    build = _holder(checkout, "write")
    assert "waits" in build.said()
    later = Contender(_env(), "read", checkout / "later.jsonl")
    assert "waits" in later.said()
    first.release()
    build.held()
    assert not later.holding
    build.release()
    later.held().release()


def test_a_nested_step_runs_inside_the_lock_it_holds(checkout: Path) -> None:
    shell = Shell(checkout, _env())
    dist = Dist.open(Workspace(checkout))
    with dist.write(shell, "build all") as writing:
        with dist.write(writing, "native build") as nested:
            assert nested is writing
        with dist.read(writing, "smoke") as nested:
            assert nested is writing
    with dist.read(shell, "vitest") as reading:
        with dist.read(reading, "vitest") as nested:
            assert nested is reading
        with pytest.raises(RefusalError), dist.write(reading, "generate"):
            pass


def test_another_checkouts_lock_is_not_this_ones(tmp_path: Path) -> None:
    one, two = Workspace(tmp_path / "one"), Workspace(tmp_path / "two")
    shell = Shell(tmp_path, {name: v for name, v in os.environ.items() if name != HELD})
    with Dist.open(one).read(shell, "vitest") as reading:
        assert Dist.open(two).held(reading) is None
        with Dist.open(two).write(reading, "generate") as writing:
            assert writing.env[HELD] == f"write:{Dist.open(two).path}"
