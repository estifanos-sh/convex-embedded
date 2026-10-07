import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import threading
from typing import TYPE_CHECKING

from contender import Contender
import pytest

from tool.commands.budget import Status
from tool.core.budget import LANDING, Budget, Lease
from tool.core.deployments import Deployments
from tool.core.error import RefusalError
from tool.core.lock import Lock
from tool.core.quiet import Quiet
from tool.core.shell import Shell

if TYPE_CHECKING:
    from collections.abc import Iterator

SLOTS = 2
CORES = 3
TOKENS = 2
CONTENDERS = 6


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


def _contend(env: dict[str, str], kind: str, record: Path, limit: int) -> None:
    """Start more contenders than `limit`; at every moment at most `limit` hold, and all finish.

    Each is released only once the test has seen it hold, so the holds overlap as much as the
    budget allows, however loaded the machine is.
    """
    contenders = [Contender(env, kind, record) for _ in range(CONTENDERS)]
    holding: list[Contender] = []
    while contenders or holding:
        while len(holding) < min(limit, len(holding) + len(contenders)):
            first = Contender.next(contenders)
            contenders.remove(first)
            holding.append(first)
        assert not any(contender.holding for contender in contenders)
        holding.pop(0).release()


def test_a_test_resolves_the_budget_and_dev_lease_in_its_own_directory(
    private_budget: Path,
    tmp_path: Path,
) -> None:
    env = Shell(tmp_path).env
    budget = Budget.open(env)
    assert budget.directory == private_budget
    assert budget.jobserver.fifo.is_relative_to(private_budget)
    assert Deployments.open(env).path.is_relative_to(private_budget)
    assert not budget.directory.is_relative_to(Path.home() / ".cache")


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
    _contend(env, "slot", record, SLOTS)
    for line in record.read_text().splitlines():
        leased = json.loads(line)["env"]
        assert leased["CONVEX_EMBEDDED_BUDGET_LEASE"] == str(CORES)
        assert leased["NEXTEST_TEST_THREADS"] == str(CORES)


def test_a_killed_holder_frees_its_slot(env: dict[str, str], tmp_path: Path) -> None:
    budget = Budget.open(env)
    holders = [Contender(env, "slot", tmp_path / "never.jsonl").held() for _ in range(2)]
    assert sorted(h.pid for h in budget.holders(Shell(tmp_path, env))) == sorted(
        h.pid for h in holders
    )
    holders[0].kill()
    log = tmp_path / "log.txt"
    log.write_text("")
    with budget.acquire(Shell(tmp_path, env, log)) as leased:
        assert Lease.decode(leased.env) == Lease(CORES)
        assert {h.pid for h in budget.holders(Shell(tmp_path, env))} == {
            os.getpid(),
            holders[1].pid,
        }
    assert log.read_text() == "", "it waited for a slot the killed holder had freed"
    holders[1].kill()
    assert budget.holders(Shell(tmp_path, env)) == []


def test_a_share_waits_only_while_no_slot_is_free_and_says_so_once(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    holders = [Contender(env, "slot", tmp_path / "held.jsonl").held() for _ in range(SLOTS)]
    log = tmp_path / "log.txt"
    log.write_text("")
    seen: dict[str, object] = {}

    def share() -> None:
        with Budget.open(env).acquire(Shell(tmp_path, env, log), "mutants", slots=SLOTS) as leased:
            seen["lease"] = Lease.decode(leased.env)
            seen["holders"] = len(Budget.open(env).holders(Shell(tmp_path, env)))
            with Budget.open(env).acquire(leased) as nested:
                seen["nested"] = nested is leased

    thread = Contender.thread(share)
    Contender.until(log.read_text, thread)
    assert "lease" not in seen
    holders[0].release()
    Contender.joined(thread)
    assert seen == {"lease": Lease(CORES), "holders": SLOTS, "nested": True}
    said = log.read_text().splitlines()
    assert len(said) == 1
    assert said[0].startswith("budget: mutants waits for ")
    holders[1].release()


def test_builds_draw_from_one_jobserver(env: dict[str, str], tmp_path: Path) -> None:
    record = tmp_path / "builds.jsonl"
    _contend(env, "compile", record, TOKENS)
    fifo = Budget.open(env).jobserver.fifo
    for line in record.read_text().splitlines():
        built = json.loads(line)["env"]
        assert built["MAKEFLAGS"] == f"-j --jobserver-auth=fifo:{fifo}"
        assert "CARGO_BUILD_JOBS" not in built
        assert "CARGO_MAKEFLAGS" not in built


def test_a_killed_build_token_is_refilled(env: dict[str, str], tmp_path: Path) -> None:
    one = {**env, "CONVEX_EMBEDDED_BUDGET_TOKENS": "1"}
    Contender(one, "compile", tmp_path / "x.jsonl").held().kill()

    def build() -> None:
        with Budget.open(one).jobserver.acquire(Shell(tmp_path, one)):
            pass

    Contender.joined(Contender.thread(build))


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
        others = [Contender(wide, "slot", tmp_path / "others.jsonl").held() for _ in range(share)]
        assert len(budget.holders(Shell(tmp_path, env))) == 2 * share
        for other in others:
            other.release()
        assert len(budget.holders(Shell(tmp_path, env))) == share
    with budget.acquire(Shell(tmp_path, wide), "everything", slots=99) as leased:
        assert Lease.decode(leased.env) == Lease(2 * share * CORES)


def test_a_landing_takes_reserved_slots_while_lane_work_holds_every_shared_one(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    budget = Budget.open(env)
    lanes = [Contender(env, "slot", tmp_path / "lanes.jsonl").held() for _ in range(SLOTS)]
    log = tmp_path / "log.txt"
    log.write_text("")
    landing = {**env, LANDING: "1"}
    with budget.acquire(Shell(tmp_path, landing, log), "land", slots=budget.reserved) as leased:
        assert Lease.decode(leased.env) == Lease(budget.reserved * CORES)
        mine = {
            holder.slot
            for holder in budget.holders(Shell(tmp_path, env))
            if holder.pid == os.getpid()
        }
        assert mine == set(range(SLOTS, SLOTS + budget.reserved))
    assert log.read_text() == "", "the landing waited for lane work"
    for lane in lanes:
        lane.release()
    assert budget.candidates(env) == list(range(SLOTS))


def test_an_exclusive_hold_keeps_every_slot_and_token_from_other_work(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    budget = Budget.open(env)
    record = tmp_path / "others.jsonl"
    with budget.exclusive(Shell(tmp_path, env), "bench") as quiet:
        assert Lease.decode(quiet.env) == Lease(SLOTS * CORES)
        assert len(budget.holders(Shell(tmp_path, env))) == SLOTS
        with budget.acquire(quiet) as nested:
            assert nested is quiet
        others = [Contender(env, kind, record) for kind in ("slot", "compile")]
        for other in others:
            assert "waits" in other.said()
        assert not any(other.holding for other in others)
    for other in others:
        other.held().release()
    assert len(record.read_text().splitlines()) == len(others)


def test_an_exclusive_hold_waits_for_a_running_build_token(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    build = Contender(env, "compile", tmp_path / "build.jsonl").held()
    entered = threading.Event()

    def bench() -> None:
        with Budget.open(env).exclusive(Shell(tmp_path, env), "bench"):
            entered.set()

    thread = Contender.thread(bench)
    Contender.until(lambda: len(Budget.open(env).holders(Shell(tmp_path, env))) == SLOTS, thread)
    assert not entered.is_set()
    build.release()
    Contender.joined(thread)
    assert entered.is_set()


def test_an_exclusive_hold_refuses_while_a_build_keeps_a_token_past_its_patience(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    build = Contender(env, "compile", tmp_path / "build.jsonl").held()
    log = tmp_path / "log.txt"
    log.write_text("")
    entered: list[bool] = []
    with (
        pytest.raises(RefusalError, match=f"pid {build.pid}"),
        Budget.open(env).exclusive(Shell(tmp_path, env, log), "bench", patience=0.5),
    ):
        entered.append(True)
    assert entered == []
    said = log.read_text()
    assert "bench waits for 1 of 2 jobserver tokens" in said
    assert f"pid {build.pid}" in said
    build.release()
    assert len(Budget.open(env).holders(Shell(tmp_path, env))) == 0


def test_an_exclusive_hold_takes_back_every_token_a_killed_build_took(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    Contender(env, "compile", tmp_path / "killed.jsonl").held().kill()
    record = tmp_path / "quiet.json"
    with Budget.open(env).exclusive(Shell(tmp_path, env), "bench", record=record):
        pass
    quiet = Quiet.decode(record.read_text())
    assert quiet is not None
    assert (quiet.start, quiet.end) == (TOKENS, TOKENS)


def test_an_exclusive_hold_records_how_quiet_the_machine_was(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    record = tmp_path / "quiet.json"
    with Budget.open(env).exclusive(Shell(tmp_path, env), "bench", record=record):
        pass
    quiet = Quiet.decode(record.read_text())
    assert quiet is not None
    assert (quiet.tokens, quiet.start, quiet.end) == (TOKENS, TOKENS, TOKENS)
    assert all(str(os.getpid()) not in other for other in quiet.others)


def test_a_slot_names_the_process_holding_it_not_a_dead_one_its_file_records(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    """A slot's descriptor can outlive the process that took it, in a child that inherited it."""
    holder = Contender(env, "slot", tmp_path / "held.jsonl").held()
    shell = Shell(tmp_path, env)
    budget = Budget.open(env)
    [recorded] = budget.holders(shell)
    exited = subprocess.Popen([shutil.which("true") or "/usr/bin/true"])
    exited.wait()
    path = budget.directory / f"slot-{recorded.slot}.lock"
    path.write_text(json.dumps({"pid": exited.pid, "lane": "gone", "command": "old", "since": 1}))

    [seen] = budget.holders(shell)

    assert (seen.pid, seen.lane) == (holder.pid, "unknown holder")
    assert f"pid {exited.pid} exited" in seen.command
    holder.release()
    assert budget.holders(shell) == []


def test_a_share_takes_the_slots_free_and_runs_narrower_rather_than_wait_for_held_ones(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    holder = Contender(env, "slot", tmp_path / "held.jsonl").held()
    log = tmp_path / "log.txt"
    log.write_text("")
    with Budget.open(env).acquire(Shell(tmp_path, env, log), "mutants", slots=SLOTS) as leased:
        assert Lease.decode(leased.env) == Lease(CORES)
    assert log.read_text() == "", "it waited for a slot another step held"
    holder.release()


def test_no_step_waits_on_the_gate_while_a_slot_it_may_take_is_free(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    """Two validates' steps: one runs long on a slot, the other's wide step and a landing follow.

    A wide step once held `gate.lock` exclusively while it waited for the long step's slot, and
    every step behind it, a landing with free reserved slots among them, waited on the gate with
    no holder making progress for as long as the long step ran.
    """
    record = tmp_path / "held.jsonl"
    long = Contender(env, "slot", record).held()
    wide = Contender(env, "share", record).held()
    landing = Contender({**env, LANDING: "1"}, "slot", record).held()
    wide.release()
    after = Contender(env, "slot", record).held()
    for contender in (landing, after, long):
        contender.release()


def test_a_landing_takes_a_reserved_slot_while_an_exclusive_hold_collects_the_shared_ones(
    env: dict[str, str],
    tmp_path: Path,
) -> None:
    record = tmp_path / "held.jsonl"
    long = Contender(env, "slot", record).held()
    exclusive = Contender(env, "exclusive", record)
    assert "waits" in exclusive.said()
    budget = Budget.open(env)
    fields = Lock.holder(budget.gate)
    assert fields is not None
    assert (fields["pid"], fields["collecting"]) == (exclusive.pid, SLOTS)
    landing = Contender({**env, LANDING: "1"}, "slot", record).held()
    landing.release()
    long.release()
    exclusive.held().release()


def test_budget_names_the_gate_holder_and_who_waits_on_it() -> None:
    fields = {"pid": 7, "lane": "w-a", "command": "tool bench", "collecting": 2, "since": 100.0}
    text, style = Status.collector(fields, [7, 8, 9], 130.0)
    assert text == "held by w-a `tool bench` (pid 7, 30.0s) collecting 2 slots; waiting: 8, 9"
    assert style == "warn"
    assert Status.collector(None, [8], 130.0) == ("free", "dim")
    assert Status.collector({}, [8, 9], 130.0) == ("held, unnamed; open in: 8, 9", "warn")
