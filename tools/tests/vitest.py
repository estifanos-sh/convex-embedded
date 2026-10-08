from tool.core.tally import Tally
from tool.suite.vitest import Vitest


def test_a_lane_whose_runner_failed_with_no_failing_test_does_not_pass() -> None:
    outcome = Vitest.evidenced("server", Tally(executed=139, errors=1))

    assert outcome.problems


def test_a_clean_run_passes() -> None:
    assert not Vitest.evidenced("server", Tally(executed=149)).problems


def test_a_change_to_the_shared_demo_app_runs_the_demo_unit_lane() -> None:
    for path in ("demos/app/lib/title.ts", "demos/app/convex/documents.ts"):
        assert "demo-unit" in Vitest.affected([path])


def test_no_change_selects_a_hosted_browser_or_counted_lane() -> None:
    for path in (
        "packages/embedded/src/component/merge/order.ts",
        "packages/embedded/src/runtime/client.ts",
        "packages/embedded/tests/server/plateau.ts",
        "packages/embedded/tests/browser/durability.ts",
        "crates/storage/src/store/core.rs",
        "pnpm-lock.yaml",
    ):
        assert set(Vitest.affected([path])) <= set(Vitest.ORDER)


def test_a_lane_that_wrote_no_report_says_how_its_process_ended() -> None:
    """A lane dying silently is named: the signal that killed it, and what a kill means."""
    for code in (-9, 137):
        [problem] = Vitest.evidenced("server", None, ended=code).problems
        assert "killed by signal 9, SIGKILL" in problem
        assert "out of memory" in problem
    [problem] = Vitest.evidenced("server", None, ended=-15).problems
    assert "signal 15, SIGTERM" in problem
    assert "memory" not in problem
    [problem] = Vitest.evidenced("server", None, ended=1).problems
    assert problem.endswith("vitest exited 1.")
    [problem] = Vitest.evidenced("server", None).problems
    assert problem.endswith("nothing shows it ran.")
