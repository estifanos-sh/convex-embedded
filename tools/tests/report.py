import threading
from typing import TYPE_CHECKING

from tool.commands.validate import Validate
from tool.core.fingerprint import Fingerprint
from tool.core.outcome import Outcome
from tool.core.output import Output
from tool.core.report import Report
from tool.core.shell import Shell
from tool.core.verdicts import Verdicts

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.report import Body

# Independent steps meet at a barrier they can only pass together; the timeout is a hang guard.
TOGETHER = 120.0


def test_independent_steps_run_at_once(tmp_path: Path) -> None:
    barrier = threading.Barrier(2, timeout=TOGETHER)

    def meet(_shell: Shell) -> None:
        barrier.wait()

    report = Report.open("graph", tmp_path)
    report.run({"a": meet, "b": meet}, Shell(tmp_path, output=Output()))

    assert report.ok


def test_a_step_waits_for_what_it_needs(tmp_path: Path) -> None:
    order: list[str] = []

    def note(name: str) -> Body:
        return lambda _shell: order.append(name)

    report = Report.open("graph", tmp_path)
    report.run(
        {"late": note("late"), "first": note("first")},
        Shell(tmp_path, output=Output()),
        {"late": ("first",)},
    )

    assert order == ["first", "late"]
    assert [step.name for step in report.steps] == ["late", "first"]


def test_a_failed_need_fails_its_dependents_without_running_them(tmp_path: Path) -> None:
    ran: list[str] = []

    def fail(_shell: Shell) -> Outcome:
        return Outcome(problems=("broken",))

    def run(_shell: Shell) -> None:
        ran.append("after")

    report = Report.open("graph", tmp_path)
    report.run(
        {"build": fail, "after": run, "other": run},
        Shell(tmp_path, output=Output()),
        {"after": ("build",)},
    )

    assert ran == ["after"]
    after = next(step for step in report.steps if step.name == "after")
    assert not after.ok
    assert after.problems == ("needs build",)


def test_a_passed_step_is_skipped_until_its_inputs_change(tmp_path: Path) -> None:
    runs: list[str] = []
    inputs = {"step": "a"}

    def work(_shell: Shell) -> None:
        runs.append(inputs["step"])

    cache = (Verdicts(tmp_path / "cache"), inputs.get)
    for key in ("a", "a", "b"):
        inputs["step"] = key
        report = Report.open("cache", tmp_path / key)
        report.run({"step": work}, Shell(tmp_path, output=Output()), cache=cache)
        assert report.ok

    assert runs == ["a", "b"]


def test_a_failed_step_is_never_cached(tmp_path: Path) -> None:
    runs: list[int] = []

    def fail(_shell: Shell) -> Outcome:
        runs.append(1)
        return Outcome(problems=("broken",))

    cache = (Verdicts(tmp_path / "cache"), {"step": "same"}.get)
    for attempt in range(2):
        report = Report.open("cache", tmp_path / str(attempt))
        report.run({"step": fail}, Shell(tmp_path, output=Output()), cache=cache)

    assert runs == [1, 1]


def test_a_rotated_contract_id_leaves_the_rust_key_alone(tmp_path: Path) -> None:
    contract = tmp_path / "crates/storage/src/contract.rs"
    contract.parent.mkdir(parents=True)
    source = tmp_path / "crates/storage/src/lib.rs"

    def key() -> str:
        return Fingerprint(
            tmp_path,
            ("crates/storage/src/contract.rs", "crates/storage/src/lib.rs"),
        ).of(
            "crates/",
        )

    source.write_text("fn a() {}")
    contract.write_text('pub const STORE: &str = "sha256:aaaa";')
    before = key()
    contract.write_text('pub const STORE: &str = "sha256:bbbb";')
    assert key() == before
    source.write_text("fn b() {}")
    assert key() != before


def test_a_rotated_contract_id_changes_an_artifact_key(tmp_path: Path) -> None:
    contract = tmp_path / "crates/storage/src/contract.rs"
    contract.parent.mkdir(parents=True)
    fingerprint = Fingerprint(tmp_path, ("crates/storage/src/contract.rs",))

    contract.write_text('pub const STORE: &str = "sha256:aaaa";')
    before = fingerprint.of("crates/", masked=False)
    contract.write_text('pub const STORE: &str = "sha256:bbbb";')
    assert fingerprint.of("crates/", masked=False) != before


def test_a_refresh_runs_every_step_and_still_records_it(tmp_path: Path) -> None:
    runs: list[int] = []

    def work(_shell: Shell) -> None:
        runs.append(1)

    cache = (Verdicts(tmp_path / "cache"), {"step": "same"}.get)
    for attempt, refresh in enumerate((True, False)):
        report = Report.open("cache", tmp_path / str(attempt))
        report.run({"step": work}, Shell(tmp_path, output=Output()), cache=cache, refresh=refresh)

    assert runs == [1]


def test_a_crashing_step_fails_itself_and_the_run_goes_on(tmp_path: Path) -> None:
    ran: list[str] = []

    def crash(_shell: Shell) -> None:
        missing = "gone"
        raise FileNotFoundError(missing)

    def other(_shell: Shell) -> None:
        ran.append("other")

    report = Report.open("crash", tmp_path)
    report.run({"crash": crash, "other": other}, Shell(tmp_path, output=Output()))

    assert ran == ["other"]
    assert not report.ok
    crashed = next(step for step in report.steps if step.name == "crash")
    assert crashed.problems == ("FileNotFoundError: gone",)


def test_a_rust_test_change_leaves_a_whole_tree_key_alone(tmp_path: Path) -> None:
    test = tmp_path / "crates/storage/tests/store.rs"
    test.parent.mkdir(parents=True)
    source = tmp_path / "crates/storage/src/lib.rs"
    source.parent.mkdir(parents=True)
    fingerprint = Fingerprint(
        tmp_path,
        ("crates/storage/src/lib.rs", "crates/storage/tests/store.rs"),
    )
    unread = Validate.UNREAD

    source.write_text("fn a() {}")
    test.write_text("#[test] fn t() {}")
    before = fingerprint.of(without=unread)
    test.write_text("#[test] fn u() {}")
    assert fingerprint.of(without=unread) == before
    source.write_text("fn b() {}")
    assert fingerprint.of(without=unread) != before
