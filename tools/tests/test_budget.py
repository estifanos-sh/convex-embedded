import json
import os
import signal
import subprocess
import sys
import textwrap
import time
from collections.abc import Iterator
from pathlib import Path

import pytest

from tool.core.budget import Budget, Lease
from tool.core.shell import Shell

HOLD = """
import json, os, sys, time
from pathlib import Path
from tool.core.budget import Budget
from tool.core.shell import Shell

shell = Shell(Path.cwd(), dict(os.environ))
budget = Budget.open(os.environ)
kind, seconds, record = sys.argv[1], float(sys.argv[2]), sys.argv[3]
acquire = budget.jobserver.acquire if kind == "compile" else budget.acquire
with acquire(shell) as leased:
    started = time.time()
    print("held", flush=True)
    time.sleep(seconds)
    ended = time.time()
    fields = {"start": started, "end": ended, "env": dict(leased.env)}
with open(record, "a") as out:
    out.write(json.dumps(fields) + "\\n")
"""


@pytest.fixture
def env(tmp_path: Path) -> Iterator[dict[str, str]]:
    values = {
        **os.environ,
        "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget"),
        "CONVEX_EMBEDDED_BUDGET_SLOTS": "2",
        "CONVEX_EMBEDDED_BUDGET_CORES": "3",
        "CONVEX_EMBEDDED_BUDGET_TOKENS": "2",
    }
    for name in ("CONVEX_EMBEDDED_BUDGET_LEASE", "MAKEFLAGS"):
        values.pop(name, None)
    yield values
    owner = Budget.open(values).jobserver.owner
    if owner is not None:
        os.kill(owner.pid, signal.SIGTERM)


def _holder(env: dict[str, str], kind: str, seconds: float, record: Path) -> subprocess.Popen[str]:
    return subprocess.Popen(
        [sys.executable, "-c", HOLD, kind, str(seconds), str(record)],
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
        {"CONVEX_EMBEDDED_BUDGET_DIR": str(directory), "CONVEX_EMBEDDED_BUDGET_SLOTS": "2"}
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
    assert _overlap(record) == 2
    for line in record.read_text().splitlines():
        leased = json.loads(line)["env"]
        assert leased["CONVEX_EMBEDDED_BUDGET_LEASE"] == "3"
        assert leased["NEXTEST_TEST_THREADS"] == "3"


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
        assert Lease.decode(leased.env) == Lease(3)
        assert time.monotonic() - started < 5
        assert {h.pid for h in budget.holders()} == {os.getpid(), holders[1].pid}
    holders[1].kill()
    holders[1].wait()
    assert budget.holders() == []


def test_whole_waits_for_every_slot_and_says_so_once(env: dict[str, str], tmp_path: Path) -> None:
    holder = _holder(env, "slot", 1.0, tmp_path / "one.jsonl")
    _held(holder)
    log = tmp_path / "log.txt"
    log.write_text("")
    started = time.monotonic()
    with Budget.open(env).acquire(Shell(tmp_path, env, log), "validate", whole=True) as leased:
        waited = time.monotonic() - started
        assert Lease.decode(leased.env) == Lease(6)
        assert len(Budget.open(env).holders()) == 2
        with Budget.open(env).acquire(leased) as nested:
            assert nested is leased
    holder.wait(timeout=10)
    assert waited > 0.5
    said = log.read_text().splitlines()
    assert len(said) == 1
    assert said[0].startswith("budget: validate waits for slot")
    assert f"(pid {holder.pid})" in said[0]


def test_builds_draw_from_one_jobserver(env: dict[str, str], tmp_path: Path) -> None:
    record = tmp_path / "builds.jsonl"
    processes = [_holder(env, "compile", 0.3, record) for _ in range(6)]
    for process in processes:
        assert process.wait(timeout=30) == 0, process.stderr and process.stderr.read()
    assert _overlap(record) == 2
    fifo = Budget.open(env).jobserver.fifo
    for line in record.read_text().splitlines():
        built = json.loads(line)["env"]
        assert built["MAKEFLAGS"] == f"-j --jobserver-auth=fifo:{fifo}"
        assert "CARGO_BUILD_JOBS" not in built
        assert "CARGO_MAKEFLAGS" not in built


def test_a_killed_build_token_is_refilled(env: dict[str, str], tmp_path: Path) -> None:
    budget = Budget.open({**env, "CONVEX_EMBEDDED_BUDGET_TOKENS": "1"})
    killed = _holder(
        {**env, "CONVEX_EMBEDDED_BUDGET_TOKENS": "1"}, "compile", 600, tmp_path / "x.jsonl"
    )
    _held(killed)
    killed.kill()
    killed.wait()
    started = time.monotonic()
    with budget.jobserver.acquire(Shell(tmp_path, env)):
        assert time.monotonic() - started < 5


def test_a_child_inherits_the_build_lock(env: dict[str, str], tmp_path: Path) -> None:
    """A build's descendants keep the owner from refilling while they may hold tokens."""
    budget = Budget.open(env)
    with budget.jobserver.acquire(Shell(tmp_path, env)) as built:
        child = subprocess.Popen(["sleep", "600"], pass_fds=built.keep, start_new_session=True)
    try:
        script = textwrap.dedent(
            """
            import fcntl, os, sys
            fd = os.open(sys.argv[1], os.O_RDWR)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                sys.exit(1)
            """
        )
        users = str(budget.directory / "users.lock")
        assert subprocess.run([sys.executable, "-c", script, users], check=False).returncode == 1
    finally:
        child.kill()
        child.wait()
