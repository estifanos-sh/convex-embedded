import json
import os
from pathlib import Path
import subprocess
import sys
import time

import pytest

from tool.core.dist import HELD, Dist
from tool.core.error import RefusalError
from tool.core.shell import Shell
from tool.core.workspace import Workspace

HOLDER = Path(__file__).with_name("holder.py")
# A wait on a held lock takes at least `HELD_FOR`; a free one is taken well inside `PROMPT`.
HELD_FOR = 0.5
PROMPT = 5.0


def _holder(root: Path, kind: str, seconds: float) -> subprocess.Popen[str]:
    process = subprocess.Popen(
        [sys.executable, str(HOLDER), kind, str(seconds), str(root / f"{kind}.jsonl")],
        env={name: value for name, value in os.environ.items() if name != HELD},
        cwd=root,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert process.stdout is not None
    assert process.stdout.readline().strip() == "held"
    return process


def _spans(root: Path, kind: str) -> list[dict[str, float]]:
    return [json.loads(line) for line in (root / f"{kind}.jsonl").read_text().splitlines()]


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
    reader = _holder(checkout, "read", 1.0)
    shell = Shell(checkout, {name: v for name, v in os.environ.items() if name != HELD})
    started = time.monotonic()
    with Dist.open(Workspace(checkout)).write(shell, "generate") as writing:
        waited = time.monotonic() - started
        assert writing.env[HELD].startswith("write:")
    assert reader.wait(timeout=10) == 0
    assert waited > HELD_FOR
    assert time.time() >= _spans(checkout, "read")[0]["end"]


def test_test_runs_share_the_build_and_wait_for_a_rebuild(checkout: Path) -> None:
    shell = Shell(checkout, {name: v for name, v in os.environ.items() if name != HELD})
    dist = Dist.open(Workspace(checkout))
    reader = _holder(checkout, "read", 0.2)
    started = time.monotonic()
    with dist.read(shell, "vitest server"):
        assert time.monotonic() - started < PROMPT
    reader.wait(timeout=10)
    writer = _holder(checkout, "write", 1.0)
    started = time.monotonic()
    with dist.read(shell, "vitest server"):
        waited = time.monotonic() - started
    writer.wait(timeout=10)
    assert waited > HELD_FOR


def test_a_waiting_build_goes_before_a_test_run_that_asks_after_it(checkout: Path) -> None:
    first = _holder(checkout, "read", 1.0)
    build = subprocess.Popen(
        [sys.executable, str(HOLDER), "write", "0.5", str(checkout / "write.jsonl")],
        cwd=checkout,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert build.stderr is not None
    assert "waits" in build.stderr.readline()
    later = subprocess.Popen(
        [sys.executable, str(HOLDER), "read", "0", str(checkout / "later.jsonl")],
        cwd=checkout,
        stdout=subprocess.PIPE,
        text=True,
    )
    for process in (first, build, later):
        assert process.wait(timeout=20) == 0
    [written] = _spans(checkout, "write")
    [read] = _spans(checkout, "later")
    assert written["end"] <= read["start"]


def test_a_nested_step_runs_inside_the_lock_it_holds(checkout: Path) -> None:
    shell = Shell(checkout, {name: v for name, v in os.environ.items() if name != HELD})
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
