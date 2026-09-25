import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time
from typing import TYPE_CHECKING

import pytest

from tool.core.budget import Budget, Lease
from tool.core.lock import Lock
from tool.core.shell import Shell

if TYPE_CHECKING:
    from collections.abc import Iterator

HOLDER = Path(__file__).with_name("holder.py")
SLOTS = 2
CORES = 3
TOKENS = 2
# A freed slot or token is taken well inside this; a wait on a held one takes at least `HELD`.
PROMPT = 5.0
HELD = 0.5


@pytest.fixture
def env(tmp_path: Path) -> Iterator[dict[str, str]]:
    values = {
        **os.environ,
        "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget"),
        "CONVEX_EMBEDDED_BUDGET_SLOTS": str(SLOTS),
        "CONVEX_EMBEDDED_BUDGET_CORES": str(CORES),
        "CONVEX_EMBEDDED_BUDGET_TOKENS": str(TOKENS),
    }
    for name in ("CONVEX_EMBEDDED_BUDGET_LEASE", "MAKEFLAGS"):
        values.pop(name, None)
    yield values
    owner = Budget.open(values).jobserver.owner
    if owner is not None:
        os.kill(owner.pid, signal.SIGTERM)


def _holder(env: dict[str, str], kind: str, seconds: float, record: Path) -> subprocess.Popen[str]:
    return subprocess.Popen(
        [sys.executable, str(HOLDER), kind, str(seconds), str(record)],
        env=env,
        cwd=record.parent,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )


def _held(process: subprocess.Popen[str]) -> None:
    assert process.stdout is not None
    assert process.stdout.readline().strip() == "held"


def _overlap(record: Path) -> int:
    intervals = [json.loads(line) for line in record.read_text().splitlines()]
    events = sorted(
        [(i["start"], 1) for i in intervals] + [(i["end"], -1) for i in intervals],
        key=lambda event: (event[0], event[1]),
    )
    peak = running = 0
    for _, step in events:
        running += step
        peak = max(peak, running)
    return peak


def test_settings_come_from_env_then_config_file(tmp_path: Path) -> None:
    directory = tmp_path / "budget"
    directory.mkdir()
    (directory / "config.toml").write_text("slots = 4\ncores = 5\ntokens = 7\n")
    budget = Budget.open({"CONVEX_EMBEDDED_BUDGET_DIR": str(directory)})
    assert (budget.slots, budget.cores, budget.jobserver.tokens) == (4, 5, 7)
    budget = Budget.open(
        {"CONVEX_EMBEDDED_BUDGET_DIR": str(directory), "CONVEX_EMBEDDED_BUDGET_SLOTS": "2"},
    )
    assert (budget.slots, budget.cores) == (2, 5)
    (directory / "config.toml").unlink()
    budget = Budget.open({"CONVEX_EMBEDDED_BUDGET_DIR": str(directory)})
    machine = os.cpu_count() or 1
    assert (budget.slots, budget.cores, budget.jobserver.tokens) == (
        3,
        max(1, machine // 3),
        machine,
    )


def test_contending_processes_never_exceed_the_slots(env: dict[str, str], tmp_path: Path) -> None:
    record = tmp_path / "slots.jsonl"
    processes = [_holder(env, "slot", 0.3, record) for _ in range(6)]
    for process in processes:
        assert process.wait(timeout=30) == 0, process.stderr and process.stderr.read()
    assert _overlap(record) == SLOTS
    for line in record.read_text().splitlines():
        leased = json.loads(line)["env"]
        assert leased["CONVEX_EMBEDDED_BUDGET_LEASE"] == str(CORES)
        assert leased["NEXTEST_TEST_THREADS"] == str(CORES)


def test_a_killed_holder_frees_its_slot(env: dict[str, str], tmp_path: Path) -> None:
    budget = Budget.open(env)
    holders = [_holder(env, "slot", 600, tmp_path / "never.jsonl") for _ in range(2)]
    for holder in holders:
        _held(holder)
    assert sorted(h.pid for h in budget.holders()) == sorted(p.pid for p in holders)
    holders[0].kill()
    holders[0].wait()
    started = time.monotonic()
    with budget.acquire(Shell(tmp_path, env)) as leased:
        assert Lease.decode(leased.env) == Lease(CORES)
        assert time.monotonic() - started < PROMPT
        assert {h.pid for h in budget.holders()} == {os.getpid(), holders[1].pid}
    holders[1].kill()
    holders[1].wait()
    assert budget.holders() == []


def test_a_share_waits_for_its_slots_and_says_so_once(env: dict[str, str], tmp_path: Path) -> None:
    holder = _holder(env, "slot", 1.0, tmp_path / "one.jsonl")
    _held(holder)
    log = tmp_path / "log.txt"
    log.write_text("")
    started = time.monotonic()
    with Budget.open(env).acquire(Shell(tmp_path, env, log), "mutants", slots=SLOTS) as leased:
        waited = time.monotonic() - started
        assert Lease.decode(leased.env) == Lease(CORES * SLOTS)
        assert len(Budget.open(env).holders()) == SLOTS
        with Budget.open(env).acquire(leased) as nested:
            assert nested is leased
    holder.wait(timeout=10)
    assert waited > HELD
    said = log.read_text().splitlines()
    assert len(said) == 1
    assert said[0].startswith("budget: mutants waits for slot")
    assert f"(pid {holder.pid})" in said[0]


def test_builds_draw_from_one_jobserver(env: dict[str, str], tmp_path: Path) -> None:
    record = tmp_path / "builds.jsonl"
    processes = [_holder(env, "compile", 0.3, record) for _ in range(6)]
    for process in processes:
        assert process.wait(timeout=30) == 0, process.stderr and process.stderr.read()
    assert _overlap(record) == TOKENS
    fifo = Budget.open(env).jobserver.fifo
    for line in record.read_text().splitlines():
        built = json.loads(line)["env"]
        assert built["MAKEFLAGS"] == f"-j --jobserver-auth=fifo:{fifo}"
        assert "CARGO_BUILD_JOBS" not in built
        assert "CARGO_MAKEFLAGS" not in built


def test_a_killed_build_token_is_refilled(env: dict[str, str], tmp_path: Path) -> None:
    budget = Budget.open({**env, "CONVEX_EMBEDDED_BUDGET_TOKENS": "1"})
    killed = _holder(
        {**env, "CONVEX_EMBEDDED_BUDGET_TOKENS": "1"},
        "compile",
        600,
        tmp_path / "x.jsonl",
    )
    _held(killed)
    killed.kill()
    killed.wait()
    started = time.monotonic()
    with budget.jobserver.acquire(Shell(tmp_path, env)):
        assert time.monotonic() - started < PROMPT


def test_a_child_inherits_the_build_lock(env: dict[str, str], tmp_path: Path) -> None:
    """A build's descendants keep the owner from refilling while they may hold tokens."""
    budget = Budget.open(env)
    with budget.jobserver.acquire(Shell(tmp_path, env)) as built:
        child = subprocess.Popen(
            [shutil.which("sleep") or "/bin/sleep", "600"],
            pass_fds=built.keep,
            start_new_session=True,
        )
    try:
        probe = Lock.open(budget.directory / "users.lock", block=False)
        if probe is not None:
            probe.close()
        assert probe is None
    finally:
        child.kill()
        child.wait()


def test_a_share_leaves_the_other_slots_to_other_lanes(env: dict[str, str], tmp_path: Path) -> None:
    share = 2
    wide = {**env, "CONVEX_EMBEDDED_BUDGET_SLOTS": str(2 * share)}
    budget = Budget.open(wide)
    with budget.acquire(Shell(tmp_path, wide), "mutants", slots=share) as leased:
        assert Lease.decode(leased.env) == Lease(share * CORES)
        started = time.monotonic()
        others = [_holder(wide, "slot", 0.1, tmp_path / "others.jsonl") for _ in range(share)]
        for other in others:
            assert other.wait(timeout=30) == 0
        assert time.monotonic() - started < PROMPT
        assert len(budget.holders()) == share
    with budget.acquire(Shell(tmp_path, wide), "everything", slots=99) as leased:
        assert Lease.decode(leased.env) == Lease(2 * share * CORES)


def test_an_exclusive_hold_keeps_every_slot_and_token_from_other_work(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    budget = Budget.open(env)
    record = tmp_path / "others.jsonl"
    with budget.exclusive(Shell(tmp_path, env), "bench") as quiet:
        assert Lease.decode(quiet.env) == Lease(SLOTS * CORES)
        assert len(budget.holders()) == SLOTS
        with budget.acquire(quiet) as nested:
            assert nested is quiet
        others = [_holder(env, kind, 0.1, record) for kind in ("slot", "compile")]
        time.sleep(HELD)
        released = time.time()
        assert not record.exists()
    for other in others:
        assert other.wait(timeout=30) == 0, other.stderr and other.stderr.read()
    starts = [json.loads(line)["start"] for line in record.read_text().splitlines()]
    assert len(starts) == len(others)
    assert min(starts) >= released


def test_an_exclusive_hold_waits_for_a_running_build_token(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    build = _holder(env, "compile", 1.0, tmp_path / "build.jsonl")
    _held(build)
    started = time.monotonic()
    with Budget.open(env).exclusive(Shell(tmp_path, env), "bench"):
        waited = time.monotonic() - started
    assert build.wait(timeout=10) == 0
    assert waited > HELD


def test_an_exclusive_hold_goes_on_without_a_token_a_killed_build_took(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    killed = _holder(env, "compile", 600, tmp_path / "killed.jsonl")
    _held(killed)
    killed.kill()
    killed.wait()
    log = tmp_path / "log.txt"
    log.write_text("")
    started = time.monotonic()
    with Budget.open(env).exclusive(Shell(tmp_path, env, log), "bench", patience=HELD):
        assert time.monotonic() - started < PROMPT
